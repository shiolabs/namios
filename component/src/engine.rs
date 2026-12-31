//! Runs a component's checked program: its data as a spreadsheet's cells, its view and its bar's line
//! from them, and what a click does. Every loop is over a list it has, with a limit on them all.
//!
//! What a host or a package's program says is asked of namiOS (`Ask`), by the function's name:
//! which command that is, only namiOS knows.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use serde_json::{Map, Value, json};

use crate::functions;
use crate::program::{BarItem, Call, Element, Expr, Item, Line, Part, Path, Program, Shape, Source, Step};
use crate::value::{self, Val, failed};

/// Most items a `for` shows, and most turns of all of them together in one view.
const SHOWN: usize = 100;
const TURNS: usize = 10_000;
const VALUES: usize = 120;

pub type Ask<'a> = &'a mut dyn FnMut(Value) -> Value;

/// The names a `for` and a `change` have beside `data`'s.
type Own = Rc<Vec<(String, Val)>>;

/// What an event does.
#[derive(Clone)]
enum Does {
    Control { sets: Option<String>, number: bool, steps: Vec<Step>, own: Own },
    Again,
}

pub struct Engine {
    program: Program,
    values: HashMap<String, Val>,
    /// What each line reads.
    reads: Vec<BTreeSet<String>>,
    does: HashMap<String, Does>,
    notes: Vec<Value>,
    /// Pages to open, text to copy.
    outs: Vec<Value>,
    /// What a click failed with, until the next.
    said: Option<String>,
    /// The time it is, when it stands still (a trial's).
    at: Option<f64>,
    turns: usize,
    /// Something in the last view couldn't be had.
    troubled: bool,
    /// Which element of the file is being read, and for which item of a list: what a shape that
    /// moves is known by from one view to the next.
    spot: String,
}

fn reads_of(source: &Source) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut one = |e: &Expr| match e {
        Expr::Path(p) => drop(out.insert(p[0].clone())),
        Expr::Text(parts) => parts.iter().for_each(|p| if let Part::Path(p) = p { out.insert(p[0].clone()); }),
        _ => {}
    };
    match source {
        Source::Plain(_) => {}
        Source::Value(e) => one(e),
        Source::Call(c) => c.args.iter().for_each(one),
    }
    out
}

fn plain(v: &Value) -> Val {
    match v {
        Value::Null => Val::Missing,
        Value::Bool(b) => Val::YesNo(*b),
        Value::Number(n) => Val::Number(n.as_f64().unwrap_or(0.)),
        Value::String(s) => Val::text(s),
        Value::Array(l) => Val::List(Rc::new(l.iter().map(plain).collect())),
        Value::Object(m) => Val::Block(Rc::new(m.iter().map(|(k, v)| (k.clone(), plain(v))).collect())),
    }
}

/// Text in an address: a value can't add a part or a question to it.
fn encoded(t: &str) -> String {
    t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn is_outside(name: &str) -> bool {
    name != "fetch.image" && (name.starts_with("fetch.") || crate::program::std_function(name).is_none())
}

impl Engine {
    pub fn new(program: Program, state: &Value, at: Option<f64>) -> Engine {
        let reads = program.data.iter().map(|l| reads_of(&l.source)).collect();
        let values = program.data.iter().filter_map(|l| {
            let Source::Plain(first) = &l.source else { return None };
            // One kept by another version of the component, in another shape, isn't used.
            let kept = state.get(&l.name).and_then(|v| if v.is_null() { Some(Val::Missing) } else if matches!(l.shape, Shape::Any) { Some(plain(v)) } else { value::read(v, &l.shape, "").ok() });
            Some((l.name.clone(), kept.unwrap_or_else(|| plain(first))))
        }).collect();
        Engine { program, values, reads, does: HashMap::new(), notes: Vec::new(), outs: Vec::new(), said: None, at, turns: 0, troubled: false, spot: String::new() }
    }

    pub fn now(&self) -> f64 {
        self.at.unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64()).floor())
    }

    pub fn every(&self) -> u64 {
        self.program.every
    }

    /// Everything it shows is told to it as it changes, and nothing counts time: until then there's
    /// nothing to wake up for.
    pub fn is_told(&self) -> bool {
        self.program.data.iter().all(|l| {
            let plain = matches!(l.shape, Shape::Text | Shape::Number | Shape::YesNo | Shape::Bytes);
            let told = match &l.source {
                Source::Call(c) => !functions::is_clock(&c.function) && (!is_outside(&c.function) || self.program.functions.get(&c.function).is_some_and(|f| f.watch)),
                _ => true,
            };
            plain && told && !matches!(self.values.get(&l.name), Some(Val::Failed(_)))
        })
    }

    /// The next time an `at` waits for, by its clock.
    pub fn next(&self) -> Option<f64> {
        self.program.at.iter().filter_map(|(n, _)| match self.values.get(n) { Some(Val::Time(t)) => Some(*t), _ => None }).min_by(f64::total_cmp)
    }

    pub fn state(&self) -> Option<Value> {
        let all: Map<String, Value> = self.program.data.iter().filter(|l| matches!(l.source, Source::Plain(_))).map(|l| (l.name.clone(), self.values.get(&l.name).map_or(Value::Null, Val::json))).collect();
        (!all.is_empty()).then(|| all.into())
    }

    pub fn outs(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.outs)
    }

    /// What's typed in Search.
    pub fn typed(&mut self, text: &str, ask: Ask) -> Result<(), String> {
        self.said = None;
        self.act(vec![(self.program.query.clone(), Val::text(text))], &[], Own::default(), ask)
    }

    pub fn notes(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.notes)
    }

    fn path(&self, path: &Path, own: &Own) -> Val {
        let first = own.iter().rev().find(|(n, _)| *n == path[0]).map(|(_, v)| v).or_else(|| self.values.get(&path[0])).cloned().unwrap_or(Val::Missing);
        path[1..].iter().fold(first, |v, f| v.field(f))
    }

    fn text(&self, parts: &[Part], own: &Own, address: bool) -> Val {
        let mut out = String::new();
        for p in parts {
            match p {
                Part::Text(t) => out.push_str(t),
                Part::Path(p) => {
                    let v = self.path(p, own);
                    if matches!(v, Val::Failed(_)) {
                        return v;
                    }
                    let said = if address { Some(encoded(&v.argument())).filter(|t| !t.is_empty()) } else { v.shown(self.now()) };
                    let Some(said) = said else { return Val::Missing };
                    out.push_str(&said);
                }
            }
            if out.len() > 100_000 {
                return failed("A text got longer than 100 KB.");
            }
        }
        Val::text(out)
    }

    fn expr(&self, e: &Expr, own: &Own) -> Val {
        match e {
            Expr::Text(parts) => self.text(parts, own, false),
            Expr::Number(n) => Val::Number(*n),
            Expr::YesNo(b) => Val::YesNo(*b),
            Expr::Nothing | Expr::Field(_) => Val::Missing,
            Expr::Path(p) => self.path(p, own),
        }
    }

    fn source(&self, s: &Source, own: &Own, ask: Option<Ask>) -> Result<Val, String> {
        Ok(match s {
            Source::Plain(v) => plain(v),
            Source::Value(e) => self.expr(e, own),
            Source::Call(c) => self.call(c, own, ask)?,
        })
    }

    /// Err: something no component that's right does, such as asking for what a trial hasn't recorded.
    fn call(&self, c: &Call, own: &Own, ask: Option<Ask>) -> Result<Val, String> {
        let address = c.function.starts_with("fetch.");
        let args: Vec<Val> = c.args.iter().map(|a| match a { Expr::Text(parts) if address => self.text(parts, own, true), a => self.expr(a, own) }).collect();
        if !is_outside(&c.function) {
            let fields: Vec<&str> = c.args.iter().map(|a| if let Expr::Field(f) = a { f.as_str() } else { "" }).collect();
            return Ok(functions::call(&c.function, &args, &fields, self.now()));
        }
        if let Some(v) = args.iter().find(|a| matches!(a, Val::Failed(_))).or(args.iter().find(|a| **a == Val::Missing)) {
            return Ok(v.clone());
        }
        let Some(ask) = ask else { return Ok(Val::Missing) };
        let said = if address { ask(json!({ "fetch": { "url": args[0].argument() } })) } else { ask(json!({ "command": { "function": c.function, "args": args.iter().map(Val::argument).collect::<Vec<_>>() } })) };
        if let Some(why) = said["refused"].as_str() {
            return Err(why.into());
        }
        if let Some(why) = said["problem"].as_str() {
            return Ok(failed(why));
        }
        if address {
            let (body, host) = (said["body"].as_str().unwrap_or(""), args[0].argument().split('/').nth(2).unwrap_or("").to_string());
            if c.function == "fetch.text" {
                return Ok(Val::text(body));
            }
            let v = serde_json::from_str(body).map_err(|_| "it isn't JSON".to_string()).and_then(|v| value::read(&v, &c.shape, ""));
            return Ok(v.unwrap_or_else(|why| failed(format!("{host} answered in another form: {why}."))));
        }
        if said["code"].as_i64() != Some(0) {
            let why = said["err"].as_str().unwrap_or("").lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(200).collect::<String>();
            return Ok(failed(if why.is_empty() { format!("{} failed.", c.function) } else { why }));
        }
        if c.shape == Shape::Nothing || said["none"] == true {
            return Ok(Val::Missing);
        }
        Ok(value::printed(said["out"].as_str().unwrap_or(""), &c.shape).unwrap_or_else(|why| failed(format!("{} printed something else: {why}.", c.function))))
    }

    /// Computes the lines `first` names and what depends on them, as far as anything changes.
    fn compute(&mut self, first: &dyn Fn(&Line, &Val) -> bool, changed: &[String], ask: Ask) -> Result<(), String> {
        let mut new: BTreeSet<String> = changed.iter().cloned().collect();
        let own = Own::default();
        for i in 0..self.program.data.len() {
            let line = &self.program.data[i];
            if matches!(line.source, Source::Plain(_)) {
                continue;
            }
            let was = self.values.get(&line.name).cloned();
            if !first(line, was.as_ref().unwrap_or(&Val::Missing)) && self.reads[i].is_disjoint(&new) {
                continue;
            }
            let v = self.source(&line.source, &own, Some(ask))?;
            if was.as_ref() != Some(&v) {
                new.insert(line.name.clone());
                self.values.insert(line.name.clone(), v);
            }
        }
        Ok(())
    }

    pub fn start(&mut self, ask: Ask) -> Result<(), String> {
        self.compute(&|_, _| true, &[], ask)?;
        self.due(ask)
    }

    /// Everything from outside again.
    pub fn again(&mut self, ask: Ask) -> Result<(), String> {
        self.compute(&|l, _| matches!(&l.source, Source::Call(c) if is_outside(&c.function) || functions::is_clock(&c.function)), &[], ask)
    }

    /// One of its functions that watch has said something new.
    pub fn told(&mut self, function: &str, ask: Ask) -> Result<(), String> {
        self.compute(&|l, _| matches!(&l.source, Source::Call(c) if c.function == function), &[], ask)?;
        self.due(ask)
    }

    /// The clock has moved on.
    pub fn tick(&mut self, ask: Ask) -> Result<(), String> {
        self.compute(&|l, _| matches!(&l.source, Source::Call(c) if functions::is_clock(&c.function)), &[], ask)?;
        self.due(ask)
    }

    /// Does what's at a time that has come. The time is none then, unless that sets it again.
    fn due(&mut self, ask: Ask) -> Result<(), String> {
        for _ in 0..10 {
            let now = self.now();
            let Some((name, steps)) = self.program.at.iter().find(|(n, _)| matches!(self.values.get(n), Some(Val::Time(t)) if *t <= now)).cloned() else { return Ok(()) };
            self.act(vec![(name, Val::Missing)], &steps, Own::default(), ask)?;
        }
        Ok(())
    }

    pub fn event(&mut self, id: &str, v: &Value, ask: Ask) -> Result<(), String> {
        self.said = None;
        match self.does.get(id).cloned() {
            None => Ok(()),
            Some(Does::Again) => self.compute(&|_, was| matches!(was, Val::Failed(_)), &[], ask),
            Some(Does::Control { sets, number, steps, own }) => {
                let v = match (plain(v), number) {
                    (Val::Text(t), true) if t.trim().is_empty() => Val::Missing,
                    // What isn't a number yet leaves the one there is.
                    (Val::Text(t), true) => match t.trim().replace(',', ".").parse::<f64>() {
                        Ok(n) if n.is_finite() => Val::Number(n),
                        _ => return Ok(()),
                    },
                    (v, _) => v,
                };
                let mut own = (*own).clone();
                own.push((if matches!(v, Val::Block(_)) { "input" } else { "value" }.into(), v.clone()));
                self.act(sets.map(|s| (s, v)).into_iter().collect(), &steps, Rc::new(own), ask)
            }
        }
    }

    /// New values for its state, from outside. A name it doesn't have is left out.
    pub fn set(&mut self, new: &Value, ask: Ask) -> Result<(), String> {
        let is_state = |name: &str| self.program.data.iter().any(|l| l.name == name && matches!(l.source, Source::Plain(_)));
        let sets = new.as_object().into_iter().flatten().filter(|(name, _)| is_state(name)).map(|(name, v)| (name.clone(), plain(v))).collect();
        self.act(sets, &[], Rc::default(), ask)
    }

    /// Does the steps, reading every value as it was before them, and computes what follows.
    fn act(&mut self, sets: Vec<(String, Val)>, steps: &[Step], own: Own, ask: Ask) -> Result<(), String> {
        let mut new: BTreeMap<String, Val> = sets.into_iter().collect();
        let mut asked = BTreeSet::new();
        self.said = self.steps(steps, &own, &mut new, &mut asked, ask)?.err();
        let changed: Vec<String> = new.into_iter().filter_map(|(k, v)| (self.values.insert(k.clone(), v.clone()) != Some(v)).then_some(k)).collect();
        self.compute(&|l, _| matches!(&l.source, Source::Call(c) if c.function.split_once('.').is_some_and(|(m, _)| asked.contains(m))), &changed, ask)
    }

    fn steps(&mut self, steps: &[Step], own: &Own, new: &mut BTreeMap<String, Val>, asked: &mut BTreeSet<String>, ask: Ask) -> Result<Result<(), String>, String> {
        for s in steps {
            match s {
                Step::Set(name, source) => match self.source(source, own, None)? {
                    Val::Failed(why) => return Ok(Err(why.to_string())),
                    v => drop(new.insert(name.clone(), v)),
                },
                Step::If { when, then, other } => {
                    let done = self.steps(if self.path(when, own).is_there() { then } else { other }, own, new, asked, ask)?;
                    if done.is_err() {
                        return Ok(done);
                    }
                }
                Step::Call(c) if c.function == "notifications.send" => {
                    let said = |i: usize| c.args.get(i).and_then(|a| self.expr(a, own).shown(self.now())).unwrap_or_default();
                    let note = json!({ "title": said(0), "text": said(1) });
                    self.notes.push(note);
                }
                Step::Call(c) if crate::program::BY_A_PRESS.contains(&c.function.as_str()) => {
                    // (Nothing there yet: nothing done.)
                    if let Some(t) = c.args.first().and_then(|a| self.expr(a, own).shown(self.now())).filter(|t| !t.is_empty()) {
                        self.outs.push(match c.function.as_str() {
                            "link.open" => json!({ "open": t }),
                            "answer.send" => json!({ "reply": t }),
                            _ => json!({ "copy": t }),
                        });
                    }
                }
                Step::Call(c) => {
                    asked.insert(c.function.split('.').next().unwrap_or_default().to_string());
                    if let Val::Failed(why) = self.call(c, own, Some(ask))? {
                        return Ok(Err(why.to_string()));
                    }
                }
            }
        }
        Ok(Ok(()))
    }

    pub fn troubled(&self) -> bool {
        self.troubled
    }

    pub fn view(&mut self) -> Result<Value, String> {
        (self.turns, self.troubled) = (0, false);
        self.spot.clear();
        self.does.clear();
        let view = std::mem::take(&mut self.program.view);
        let (mut out, mut bad) = (Vec::new(), Vec::new());
        let done = self.items(&view, &Own::default(), "", &mut out, &mut bad);
        self.program.view = view;
        done?;
        self.troubles(bad, "", &mut out);
        if let Some(why) = &self.said {
            out.insert(0, json!({ "is": "text", "text": why }));
        }
        Ok(out.into())
    }

    /// Why something isn't shown, once each, and a button to ask again.
    fn troubles(&mut self, mut bad: Vec<Rc<str>>, within: &str, out: &mut Vec<Value>) {
        bad.dedup();
        if bad.is_empty() {
            return;
        }
        self.troubled = true;
        out.extend(bad.iter().take(3).map(|why| json!({ "is": "text", "text": **why })));
        let id = self.id("Try Again", within, Does::Again);
        out.push(json!({ "is": "button", "label": "Try Again", "id": id }));
    }

    /// Its title, with its section's or its item's before it when that's taken.
    fn id(&mut self, title: &str, within: &str, does: Does) -> String {
        let mut id = if within.is_empty() || within == title { title.to_string() } else { format!("{within} > {title}") };
        for n in 2.. {
            if !self.does.contains_key(&id) {
                break;
            }
            id = format!("{} {n}", if within.is_empty() || within == title { title.to_string() } else { format!("{within} > {title}") });
        }
        self.does.insert(id.clone(), does);
        id
    }

    fn items(&mut self, items: &[Item], own: &Own, within: &str, out: &mut Vec<Value>, bad: &mut Vec<Rc<str>>) -> Result<(), String> {
        let before = self.spot.len();
        for (n, i) in items.iter().enumerate() {
            self.spot.truncate(before);
            self.spot.push_str(&format!("/{n}"));
            match i {
                Item::Is(c) => self.element(c, own, within, out, bad)?,
                Item::If { when, then, other } => match self.path(when, own) {
                    Val::Failed(why) => bad.push(why),
                    v => {
                        self.spot.push(if v.is_there() { 'y' } else { 'n' });
                        self.items(if v.is_there() { then } else { other }, own, within, out, bad)?;
                    }
                },
                Item::For { name, list, data, items, empty } => {
                    let list = match self.path(list, own) {
                        Val::List(l) => l,
                        Val::Failed(why) => {
                            bad.push(why);
                            continue;
                        }
                        _ => continue,
                    };
                    if list.is_empty() {
                        let said = empty.as_ref().and_then(|e| self.expr(e, own).shown(self.now()));
                        out.extend(said.map(|t| json!({ "is": "text", "text": t })));
                    }
                    let (spot, mut had) = (self.spot.len(), BTreeSet::new());
                    for (n, one) in list.iter().take(SHOWN).enumerate() {
                        // By its id where it has one: it's the same one in another place of the list.
                        let id = match one {
                            Val::Block(b) => ["id", "key", "name", "title"].iter().find_map(|f| b.iter().find(|(k, _)| k.as_str() == *f)?.1.shown(0.)),
                            v => v.shown(0.),
                        };
                        let id = id.filter(|id| id.len() <= 200 && had.insert(id.clone())).unwrap_or_else(|| format!("#{n}"));
                        self.spot.truncate(spot);
                        self.spot.push_str(&format!(":{id}"));
                        self.turns += 1;
                        if self.turns > TURNS {
                            return Err(format!("The view goes through more than {TURNS} items. Show the first ones: list.first."));
                        }
                        let mut inner = (**own).clone();
                        inner.push((name.clone(), one.clone()));
                        for l in data {
                            let v = self.source(&l.source, &Rc::new(inner.clone()), None)?;
                            inner.push((l.name.clone(), v));
                        }
                        // What a control in it is called by: the item's first text.
                        let called = match one {
                            Val::Block(b) => b.iter().find_map(|(k, v)| match v { Val::Text(t) if ["name", "title", "label"].contains(&k.as_str()) => Some(t.to_string()), _ => None }),
                            v => v.shown(0.),
                        };
                        self.items(items, &Rc::new(inner), called.as_deref().unwrap_or(within), out, bad)?;
                    }
                }
            }
        }
        self.spot.truncate(before);
        Ok(())
    }

    fn element(&mut self, c: &Element, own: &Own, within: &str, out: &mut Vec<Value>, bad: &mut Vec<Rc<str>>) -> Result<(), String> {
        let now = self.now();
        let title = c.title.as_ref().map(|t| self.expr(t, own));
        let value = c.value.as_ref().map(|v| self.expr(v, own));
        for v in title.iter().chain(&value) {
            if let Val::Failed(why) = v {
                bad.push(why.clone());
                return Ok(());
            }
        }
        let none = title == Some(Val::Missing);
        let title = title.map(|t| t.shown(now).unwrap_or_else(|| "–".into()));
        let mut v = Map::new();
        let is = c.kind.replace('-', "_");
        v.insert("is".into(), is.clone().into());
        if c.kind == "section" {
            let (title, mut items, mut bad) = (title.unwrap_or_default(), Vec::new(), Vec::new());
            // (A second section by the same title has its controls told apart by it too.)
            let called = if own.is_empty() { "" } else { &title };
            self.items(&c.items, own, called, &mut items, &mut bad)?;
            self.troubles(bad, &title, &mut items);
            if items.is_empty() {
                return Ok(());
            }
            if let Some(n) = c.fields.get("note").and_then(|n| self.expr(n, own).shown(now)) {
                v.insert("note".into(), n.into());
            }
            v.extend([("title".into(), title.into()), ("items".into(), items.into())]);
            out.push(v.into());
            return Ok(());
        }
        if c.kind == "image.show" {
            let field = |f: &str| c.fields.get(f).and_then(|e| self.expr(e, own).shown(now)).unwrap_or_default();
            // (A name with something missing in it is no picture's.)
            let missing = none || matches!(&c.title, Some(Expr::Text(p)) if p.iter().any(|p| matches!(p, Part::Path(p) if self.path(p, own).shown(now).is_none())));
            if !missing && let Some(from) = title {
                out.push(json!({ "is": "image", "from": from, "about": field("about"), "size": field("size") }));
            }
            return Ok(());
        }
        if let Some(of) = c.kind.strip_prefix("input.") {
            let title = title.unwrap_or_default();
            if of == "line" {
                out.push(json!(["", ""]));
            } else if !title.is_empty() {
                let id = self.id(&title, within, Does::Control { sets: None, number: false, steps: c.steps.clone().unwrap_or_default(), own: own.clone() });
                out.push(json!([id, title]));
            }
            return Ok(());
        }
        if let (Some(shape), Some(fields)) = (c.kind.strip_prefix("shape."), crate::program::fields(&c.kind)) {
            // (Nothing there yet: no picture or text, and a ring at 0.)
            if none && shape != "ring" {
                return Ok(());
            }
            let mut look = Map::new();
            let mut whens = Vec::new();
            for w in &c.whens {
                match self.path(&w.when, own) {
                    Val::Failed(why) => bad.push(why),
                    v => whens.push(if v.is_there() { &w.then } else { &w.other }),
                }
            }
            for (name, is) in fields {
                let Some(one) = whens.iter().rev().find_map(|w| w.get(name)).or(c.fields.get(name)).map(|e| self.expr(e, own)) else { continue };
                let said = match is {
                    crate::program::Drawn::YesNo => matches!(one, Val::YesNo(_)).then(|| one.json()),
                    crate::program::Drawn::Number(least, most) => one.number().map(|n| json!(n.clamp(least, most))),
                    _ => one.shown(now).map(Value::from),
                };
                look.extend(said.map(|s| (name.to_string(), s)));
            }
            let moves = (!c.on.is_empty() || look.keys().any(|k| k.contains('.') || k == "scroll")).then(|| self.spot.clone());
            let mut items = Vec::new();
            self.items(&c.items, own, within, &mut items, bad)?;
            let mut v = json!({ "is": "shape", "shape": shape, "look": look, "items": items, "text": title.unwrap_or_default(), "value": value.as_ref().and_then(|v| v.number()).unwrap_or(0.) });
            if shape == "line" && let Some(Val::List(l)) = &value {
                v["values"] = l[l.len().saturating_sub(120)..].iter().filter_map(Val::number).filter(|n| n.is_finite()).collect::<Vec<_>>().into();
            }
            if let Some(key) = moves {
                v["key"] = key.into();
            }
            let called = v["look"]["about"].as_str().map(String::from).unwrap_or_else(|| if within.is_empty() { "box".into() } else { within.to_string() });
            for (on, steps) in &c.on {
                let does = Does::Control { sets: None, number: false, steps: steps.clone(), own: own.clone() };
                v["on"][on] = self.id(&format!("{called} {on}"), if called == within { "" } else { within }, does).into();
            }
            if !c.menu.is_empty() {
                let mut menu = Vec::new();
                self.items(&c.menu, own, &called, &mut menu, bad)?;
                v["menu"] = menu.into();
            }
            if c.steps.is_some() {
                v["id"] = self.id(&called, within, Does::Control { sets: None, number: false, steps: c.steps.clone().unwrap_or_default(), own: own.clone() }).into();
            }
            out.push(v);
            return Ok(());
        }
        if let Some(how) = c.kind.strip_prefix("layout.") {
            let mut items = Vec::new();
            self.items(&c.items, own, within, &mut items, bad)?;
            if !items.is_empty() {
                let radius = value.and_then(|v| v.number()).unwrap_or(0.);
                let across = radius.max(1.) as u64;
                out.push(json!({ "is": how, "items": items }));
                if how == "circle" && let Some(Value::Object(circle)) = out.last_mut() {
                    circle.insert("radius".into(), json!(radius));
                    for (field, e) in &c.fields {
                        circle.extend(self.expr(e, own).number().map(|n| (field.clone(), json!(n))));
                    }
                }
                if how == "grid" && let Some(Value::Object(grid)) = out.last_mut() {
                    grid.insert("across".into(), across.into());
                }
            }
            return Ok(());
        }
        let title = title.unwrap_or_default();
        for (k, e) in c.fields.iter().filter(|(k, _)| c.kind != "chart" || *k == "unit") {
            let one = self.expr(e, own);
            // What's beside it is left out when there's none, and never the reason it isn't shown.
            let said = match &one {
                // (Bytes of bytes, or a duration of one.)
                one if ["min", "max", "step"].contains(&k.as_str()) => one.number().map(Value::from),
                Val::YesNo(_) | Val::Number(_) if !["detail", "title", "unit", "placeholder", "icon"].contains(&k.as_str()) => Some(one.json()),
                one => one.shown(now).map(Value::from),
            };
            v.extend(said.map(|s| (k.clone(), s)));
        }
        if c.steps.is_some() || c.sets.is_some() {
            let number = c.sets.as_ref().is_some_and(|s| self.program.data.iter().any(|l| l.name == *s && l.shape == Shape::Number));
            let id = self.id(&title, within, Does::Control { sets: c.sets.clone(), number, steps: c.steps.clone().unwrap_or_default(), own: own.clone() });
            v.insert("id".into(), id.into());
        }
        let value = value.unwrap_or(Val::Missing);
        v.insert(match c.kind.as_str() { "button" => "label", "text" => "text", _ => "title" }.into(), title.into());
        match c.kind.as_str() {
            "row" if c.value.is_some() => drop(v.insert("value".into(), value.shown(now).unwrap_or_else(|| "–".into()).into())),
            "switch" => drop(v.insert("on".into(), (value == Val::YesNo(true)).into())),
            "text-field" => drop(v.insert("value".into(), value.shown(now).unwrap_or_default().into())),
            "slider" | "progress" => {
                let min = v.get("min").and_then(Value::as_f64).unwrap_or(0.);
                v.insert("value".into(), json!(value.number().unwrap_or(min).max(min)));
            }
            "choice" => {
                let picked = value.argument();
                let mut options: Vec<(String, String)> = c.options.clone();
                if let Some(p) = &c.options_of {
                    match self.path(p, own) {
                        Val::List(l) => options = l.iter().take(100).map(|o| (o.argument(), o.shown(now).unwrap_or_default())).collect(),
                        Val::Failed(why) => bad.push(why),
                        _ => {}
                    }
                }
                // One set elsewhere is shown too, by itself.
                if !picked.is_empty() && !options.iter().any(|o| o.0 == picked) {
                    options.push((picked.clone(), picked.clone()));
                }
                if options.is_empty() {
                    return Ok(());
                }
                v.extend([("options".into(), options.into_iter().map(|(v, l)| json!([v, l])).collect()), ("value".into(), picked.into())]);
            }
            "chart" => {
                let field = |f: &str| match c.fields.get(f) { Some(Expr::Field(n)) => Some(n.clone()), _ => None };
                let of = |item: &Val, f: &str| field(f).map_or_else(|| item.clone(), |n| item.field(&n));
                let list = match value { Val::List(l) => l, _ => Rc::default() };
                let points: Vec<&Val> = list.iter().filter(|i| of(i, "y").number().is_some()).take(VALUES).collect();
                let most = points.iter().filter_map(|i| of(i, "y").number()).fold(0., |a: f64, b| a.max(b.abs()));
                // Bytes and durations in the unit the largest is read in.
                let (by, unit) = match points.first().map(|i| of(i, "y")) {
                    Some(Val::Bytes(_)) => value::byte_unit(most),
                    Some(Val::Duration(_)) if most >= 7200. => (3600., "h"),
                    Some(Val::Duration(_)) => (60., "min"),
                    _ => (1., ""),
                };
                v.insert("values".into(), points.iter().filter_map(|i| of(i, "y").number()).map(|n| json!(((n / by) * 100.).round() / 100.)).collect());
                if field("x").is_some() {
                    v.insert("labels".into(), {
                        // Times under a chart: clocks for a day of them, else dates.
                        let at: Vec<Val> = points.iter().map(|i| of(i, "x")).collect();
                        let ends = at.iter().filter_map(|v| if let Val::Time(t) = v { Some(*t) } else { None });
                        let day = ends.clone().fold(f64::MIN, f64::max) - ends.fold(f64::MAX, f64::min) <= 129_600.;
                        at.iter().map(|v| Value::from(if let Val::Time(t) = v { crate::when::label(*t as i64, day) } else { v.shown(now).unwrap_or_default() })).collect()
                    });
                }
                if !unit.is_empty() {
                    v.insert("unit".into(), unit.into());
                }
                v.extend(field("kind").map(|k| ("kind".to_string(), Value::from(k))));
            }
            _ => {}
        }
        out.push(v.into());
        Ok(())
    }

    /// What the island shows and what a press there does, or null for nothing: then it's over.
    pub fn island(&mut self) -> Value {
        fn go(e: &mut Engine, items: &[BarItem], out: &mut Map<String, Value>, buttons: &mut Vec<Value>) {
            let own = Own::default();
            for i in items {
                match i {
                    BarItem::Icon(i) => drop(out.insert("icon".into(), i.as_str().into())),
                    BarItem::Text(t) => out.extend(e.expr(t, &own).shown(e.now()).map(|t| ("text".into(), t.into()))),
                    BarItem::Countdown(p) => if let Val::Time(t) = e.path(p, &own) { out.insert("countdown_to".into(), json!(t as i64)); },
                    BarItem::Elapsed(p) => if let Val::Time(t) = e.path(p, &own) { out.insert("elapsed_from".into(), json!(t as i64)); },
                    BarItem::Click(steps) => {
                        let id = e.id("click", "", Does::Control { sets: None, number: false, steps: steps.clone(), own: own.clone() });
                        out.insert("click".into(), id.into());
                    }
                    BarItem::Button { title, icon, steps } => {
                        let title = e.expr(title, &own).shown(e.now()).unwrap_or_default();
                        let id = e.id(&title, "", Does::Control { sets: None, number: false, steps: steps.clone(), own: own.clone() });
                        buttons.push(json!({ "id": id, "title": title, "icon": icon }));
                    }
                    BarItem::If { when, then, other } => {
                        let items = if e.path(when, &own).is_there() { then } else { other };
                        go(e, items, out, buttons);
                    }
                }
            }
        }
        self.does.clear();
        let island = std::mem::take(&mut self.program.island);
        let (mut out, mut buttons) = (Map::new(), Vec::new());
        go(self, &island, &mut out, &mut buttons);
        self.program.island = island;
        // Buttons alone say nothing.
        if !["icon", "text", "countdown_to", "elapsed_from"].iter().any(|k| out.get(*k).is_some_and(|v| v != "")) {
            return Value::Null;
        }
        out.insert("buttons".into(), buttons.into());
        out.into()
    }

    /// `presses`: it keeps running, so its item can take one.
    pub fn bar(&mut self, presses: bool) -> Option<Value> {
        fn go(e: &mut Engine, presses: bool, items: &[BarItem], out: &mut Map<String, Value>) {
            let own = Own::default();
            for i in items {
                match i {
                    BarItem::Icon(i) => drop(out.insert("icon".into(), i.as_str().into())),
                    BarItem::Text(t) => {
                        let v = e.expr(t, &own);
                        if matches!(v, Val::Failed(_)) {
                            out.insert("failed".into(), true.into());
                        }
                        out.extend(v.shown(e.now()).map(|t| ("text".into(), t.into())));
                    }
                    BarItem::Countdown(p) => if let Val::Time(t) = e.path(p, &own) { out.insert("countdown_to".into(), json!(t as i64)); },
                    BarItem::If { when, then, other } => {
                        let items = if e.path(when, &own).is_there() { then } else { other };
                        go(e, presses, items, out);
                    }
                    BarItem::Click(steps) if presses => {
                        let id = e.id("click", "", Does::Control { sets: None, number: false, steps: steps.clone(), own: own.clone() });
                        out.insert("click".into(), id.into());
                    }
                    BarItem::Elapsed(_) | BarItem::Click(_) | BarItem::Button { .. } => {}
                }
            }
        }
        if self.program.bar.is_empty() {
            return None;
        }
        if presses {
            self.does.clear();
        }
        let mut out = Map::new();
        let bar = std::mem::take(&mut self.program.bar);
        go(self, presses, &bar, &mut out);
        self.program.bar = bar;
        out.insert("every".into(), self.program.every.into());
        Some(out.into())
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
