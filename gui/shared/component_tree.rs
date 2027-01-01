//! What a component with `run` can show: elements by name, each with the fields it has. A component
//! says what's shown; `component_view` draws it. Anything else in a view is an error that says
//! what's allowed, and nothing here is a colour, a font, a size or an animation.

use std::sync::Arc;

use serde_json::{Map, Value};

/// Most of anything in one view, so a huge one costs neither the bar nor Settings.
pub const MOST_ELEMENTS: usize = 400;
pub const MOST_IMAGES: usize = 48;
pub const MOST_VALUES: usize = 120;
pub const MOST_TEXT: usize = 1000;
pub const MOST_OPTIONS: usize = 100;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    Number,
    Bool,
    Icon,
    /// Value and label, each.
    Options,
    Numbers,
    Texts,
    /// One of these words.
    Word(&'static [&'static str]),
    Items,
    Rows,
    Look,
}

impl Kind {
    pub fn said(self) -> String {
        match self {
            Kind::Text => "text".into(),
            Kind::Number => "a number".into(),
            Kind::Bool => "true or false".into(),
            Kind::Icon => "an icon's name".into(),
            Kind::Options => "a list of options".into(),
            Kind::Numbers => "a list of numbers".into(),
            Kind::Texts => "a list of text".into(),
            Kind::Word(words) => format!("one of: {}", words.join(", ")),
            Kind::Items => "a list of elements".into(),
            Kind::Rows => "a list of rows".into(),
            Kind::Look => "how it looks".into(),
        }
    }
}

pub struct Spec {
    pub name: &'static str,
    /// The field its first, unnamed value is.
    pub titled: &'static str,
    /// Name, kind, required.
    pub fields: &'static [(&'static str, Kind, bool)],
    /// The handler it has, and whether it must.
    pub event: Option<(&'static str, bool)>,
}

use Kind::*;
pub const ELEMENTS: &[Spec] = &[
    Spec { name: "section", titled: "title", fields: &[("title", Text, false), ("items", Items, false), ("note", Text, false)], event: None },
    Spec { name: "row", titled: "title", fields: &[("title", Text, true), ("detail", Text, false), ("value", Text, false), ("icon", Icon, false)], event: Some(("click", false)) },
    Spec { name: "switch", titled: "title", fields: &[("title", Text, true), ("on", Bool, true), ("detail", Text, false)], event: Some(("change", true)) },
    Spec { name: "choice", titled: "title", fields: &[("title", Text, true), ("options", Options, true), ("value", Text, true), ("detail", Text, false)], event: Some(("change", true)) },
    Spec { name: "button", titled: "label", fields: &[("label", Text, true), ("title", Text, false), ("detail", Text, false), ("main", Bool, false)], event: Some(("click", true)) },
    Spec { name: "text", titled: "text", fields: &[("text", Text, true), ("headline", Bool, false)], event: None },
    Spec { name: "text_field", titled: "title", fields: &[("title", Text, true), ("value", Text, true), ("placeholder", Text, false), ("detail", Text, false)], event: Some(("change", true)) },
    Spec { name: "slider", titled: "title", fields: &[("title", Text, true), ("value", Number, true), ("min", Number, false), ("max", Number, false), ("step", Number, false), ("unit", Text, false), ("detail", Text, false)], event: Some(("change", true)) },
    Spec { name: "progress", titled: "title", fields: &[("title", Text, true), ("value", Number, true), ("max", Number, false), ("detail", Text, false)], event: None },
    Spec { name: "list", titled: "", fields: &[("items", Rows, false), ("empty", Text, true)], event: None },
    // (ui's layout and image.)
    Spec { name: "image", titled: "", fields: &[("from", Text, true), ("about", Text, false), ("size", Word(&["", "small", "medium"]), false)], event: None },
    Spec { name: "columns", titled: "", fields: &[("items", Items, true)], event: None },
    Spec { name: "circle", titled: "", fields: &[("items", Items, true), ("radius", Number, true), ("from", Number, false), ("to", Number, false), ("item", Number, false)], event: None },
    Spec { name: "layers", titled: "", fields: &[("items", Items, true)], event: None },
    Spec { name: "stack", titled: "", fields: &[("items", Items, true)], event: None },
    Spec { name: "grid", titled: "", fields: &[("items", Items, true), ("across", Number, true)], event: None },
    // (ui's shape: `program::DRAWN` has the fields of each.)
    Spec { name: "shape", titled: "text", fields: &[("shape", Text, true), ("text", Text, false), ("value", Number, false), ("look", Look, false), ("items", Items, false), ("key", Text, false), ("values", Numbers, false), ("on", Look, false), ("menu", Options, false)], event: Some(("click", false)) },
    Spec { name: "chart", titled: "title", fields: &[("title", Text, true), ("values", Numbers, true), ("labels", Texts, false), ("kind", Word(&["bars", "line"]), false), ("unit", Text, false)], event: None },
];

/// The icons a component can name, of the window's own (icons.rs).
pub const ICONS: &[&str] = &[
    "apple", "at-sign", "battery", "bell", "bluetooth", "calculator", "calendar", "camera", "car", "check", "chevron-left", "chevron-right", "clipboard", "clock", "cloud", "cloud-sun", "code", "compass", "computer", "contrast", "cpu", "disk", "download", "eye", "file", "flag", "folder", "gamepad", "headphones", "heart", "history", "home", "image", "info", "keyboard", "keyboard-light-0", "keyboard-light-1", "keyboard-light-2", "keyboard-light-3", "leaf", "lightbulb", "location", "lock", "log-out", "memory", "mic", "moon", "mouse", "music", "nearby", "network", "next", "package", "pause", "people", "phone", "play", "plug", "power", "previous", "printer", "privacy", "rain", "restart", "search", "server", "settings", "smile", "snow", "speaker", "star", "sticky-note", "stop", "storm", "sun", "sun-0", "sun-1", "sun-2", "sun-3", "sync", "terminal", "text", "trash", "trophy", "unlock", "updates", "video", "volume", "volume-0", "volume-1", "volume-2", "volume-3", "volume-muted", "wifi", "window", "zap",
];

#[derive(Clone, PartialEq, Debug)]
pub enum How {
    Columns,
    Stack,
    /// So many in a row.
    Grid(usize),
    /// On top of each other.
    Layers,
    /// Degrees from the top, clockwise; `item`: about how large one is.
    Circle { radius: f32, from: f32, to: f32, item: f32 },
}

#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    Layout { how: How, items: Arc<Vec<Node>> },
    Shape(Box<Shape>),
    /// A file in the component's folder, or an address.
    Image { from: String, about: String, size: String },
    Section { title: String, items: Arc<Vec<Node>>, note: String },
    Row(Row),
    Switch { id: String, title: String, detail: String, on: bool },
    Choice { id: String, title: String, detail: String, options: Vec<(String, String)>, picked: String },
    Button { id: String, label: String, title: String, detail: String, main: bool },
    Text { text: String, headline: bool },
    TextField { id: String, title: String, detail: String, value: String, placeholder: String },
    Slider { id: String, title: String, detail: String, value: f64, min: f64, max: f64, step: f64, unit: String },
    Progress { title: String, detail: String, value: f64, max: f64 },
    List { items: Vec<Row>, empty: String },
    Chart { title: String, values: Vec<f64>, labels: Vec<String>, line: bool, unit: String },
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Shape {
    pub is: String,
    /// None: it isn't pressed.
    pub id: Option<String>,
    pub text: String,
    pub value: f64,
    /// A line's.
    pub values: Vec<f64>,
    pub look: Map<String, Value>,
    pub items: Arc<Vec<Node>>,
    /// What one that moves is known by from one view to the next; "" for the rest.
    pub key: String,
    /// What's told to the component, by what happens: `hover`, `key escape`.
    pub on: std::collections::BTreeMap<String, String>,
    /// Its menu: what each choice tells, and its title. A line has neither.
    pub menu: Vec<(String, String)>,
    /// It isn't in the view any more, and is on its way out.
    pub leaving: bool,
}

impl Shape {
    pub fn number(&self, field: &str) -> Option<f32> {
        self.look.get(field).and_then(Value::as_f64).map(|n| n as f32)
    }

    pub fn is(&self, field: &str) -> bool {
        self.look.get(field).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn word(&self, field: &str) -> &str {
        self.look.get(field).and_then(Value::as_str).unwrap_or("")
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    /// None: it isn't pressed.
    pub id: Option<String>,
    pub title: String,
    pub detail: String,
    pub value: String,
    pub icon: String,
}

/// The bar's line, and in how many seconds to ask for it again.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct BarLine {
    /// Its text couldn't be had now: no network, say.
    pub failed: bool,
    pub text: String,
    pub icon: String,
    pub every: u64,
    /// Unix seconds namiOS counts down to, with nothing running; then the component is asked again.
    pub until: Option<i64>,
    /// What a press on it is, to the component that's running; "": a press opens its panel.
    pub click: String,
}

/// Each time starts the component.
pub const SOONEST: u64 = 30;

fn spec(name: &str) -> Option<&'static Spec> {
    ELEMENTS.iter().find(|s| s.name == name)
}

/// "Switch has: title, on, detail, change."
pub fn has(spec: &Spec) -> String {
    // The unnamed first value and what's inside aren't written as fields.
    let names: Vec<&str> = spec.fields.iter().map(|f| f.0).filter(|f| *f != "items" && *f != spec.titled).chain(spec.event.map(|e| e.0)).collect();
    let first = match spec.titled { "" => "", "text" => "its text first, then ", _ => "its title first, then " };
    format!("{} has {first}{}.", spec.name, names.join(", "))
}

fn is_look(field: &str) -> bool {
    ["color", "colour", "font", "size", "style", "width", "height", "background", "padding", "margin", "bold", "weight", "animation", "theme", "align", "css", "radius", "border"].iter().any(|w| field.contains(w))
}

fn nearest(word: &str, of: &[&'static str]) -> Vec<&'static str> {
    of.iter().filter(|o| o.contains(word) || word.contains(*o) || o.bytes().zip(word.bytes()).take_while(|(a, b)| a == b).count() >= 3).take(4).copied().collect()
}

struct Reading {
    count: usize,
    images: usize,
    mains: usize,
    ids: Vec<String>,
}

/// A view from what a component sent, or what's wrong in it and where.
pub fn view(v: &Value) -> Result<Vec<Node>, String> {
    let Some(items) = v.as_array() else { return Err("the view isn't a list of elements".into()) };
    let mut r = Reading { count: 0, images: 0, mains: 0, ids: Vec::new() };
    let nodes = items.iter().map(|i| node(i, "", &mut r)).collect::<Result<Vec<_>, _>>()?;
    if r.mains > 1 {
        return Err("a view has one button with main at most, for what it's opened to do".into());
    }
    Ok(nodes)
}

fn text_of(m: &Map<String, Value>, k: &str) -> String {
    m.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn node(v: &Value, within: &str, r: &mut Reading) -> Result<Node, String> {
    let place = |name: &str| if within.is_empty() { name.to_string() } else { format!("{within} > {name}") };
    let Some(m) = v.as_object() else { return Err(format!("{}: {} isn't an element", if within.is_empty() { "the view" } else { within }, short(v))) };
    let name = m.get("is").and_then(Value::as_str).unwrap_or("");
    let Some(spec) = spec(name) else {
        let all: Vec<&str> = ELEMENTS.iter().map(|s| s.name).collect();
        return Err(format!("{}: there's no element {name:?}. The elements are: {}.", if within.is_empty() { "the view" } else { within }, all.join(", ")));
    };
    let titled = m.get("title").or(m.get("label")).and_then(Value::as_str).unwrap_or("");
    let at = place(&if titled.is_empty() { name.to_string() } else { format!("{name} {titled:?}") });
    r.count += 1;
    if r.count > MOST_ELEMENTS {
        return Err(format!("{at}: a view has at most {MOST_ELEMENTS} elements. Show the first ones."));
    }
    for (k, _) in m.iter().filter(|(k, _)| !["is", "id"].contains(&k.as_str())) {
        if spec.fields.iter().any(|f| f.0 == k) {
            continue;
        }
        let why = if is_look(k) { " namiOS draws every element itself, so a component can't set its look." } else { "" };
        return Err(format!("{at}: no field {k:?}.{why} {}", has(spec)));
    }
    for (field, kind, required) in spec.fields {
        match m.get(*field) {
            None | Some(Value::Null) if *required => return Err(format!("{at}: {field} is missing. It's {}.", kind.said())),
            None | Some(Value::Null) => {}
            Some(v) => fits(v, *kind).map_err(|why| format!("{at}: {field} {why}"))?,
        }
    }
    let id = match (spec.event, text_of(m, "id")) {
        (Some((event, true)), id) if id.is_empty() => return Err(format!("{at}: {event} is missing. It's the function to run.")),
        (_, id) => id,
    };
    if !id.is_empty() {
        if r.ids.contains(&id) {
            return Err(format!("{at}: the id {id:?} is used twice"));
        }
        r.ids.push(id.clone());
    }
    let (t, number) = (|k: &str| text_of(m, k), |k: &str, or: f64| m.get(k).and_then(Value::as_f64).unwrap_or(or));
    let flag = |k: &str| m.get(k).and_then(Value::as_bool).unwrap_or(false);
    let array = |k: &str| m.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(match name {
        "section" => {
            if !within.is_empty() {
                return Err(format!("{at}: a section can't be in a {}. Put it beside.", within.split(' ').next().unwrap_or("section")));
            }
            Node::Section { title: t("title"), items: Arc::new(array("items").iter().map(|i| node(i, &at, r)).collect::<Result<_, _>>()?), note: t("note") }
        }
        "image" => {
            r.images += 1;
            if r.images > MOST_IMAGES {
                return Err(format!("{at}: a view has at most {MOST_IMAGES} pictures. Show the first ones."));
            }
            Node::Image { from: t("from"), about: t("about"), size: t("size") }
        }
        "shape" => {
            let look = m.get("look").and_then(Value::as_object).cloned().unwrap_or_default();
            let (is, said) = (t("shape"), t("text"));
            for (field, how) in crate::lang::component::program::fields(&format!("shape.{is}")).unwrap_or_default() {
                // (One from data, which the checker hasn't seen.)
                if how == crate::lang::component::program::Drawn::Color && look.get(field).and_then(Value::as_str).is_some_and(|c| !crate::lang::component::program::is_color(c)) {
                    return Err(format!("{at}: {field} is {}, which isn't a color", look[field]));
                }
            }
            if is == "icon" {
                fits(&said.clone().into(), Icon).map_err(|why| format!("{at}: {why}"))?;
            }
            if is == "image" {
                r.images += 1;
                if r.images > MOST_IMAGES {
                    return Err(format!("{at}: a view has at most {MOST_IMAGES} pictures. Show the first ones."));
                }
            }
            let on = m.get("on").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
            let menu = array("menu").iter().filter_map(|o| Some((o.get(0)?.as_str()?.to_string(), o.get(1)?.as_str()?.to_string()))).collect();
            Node::Shape(Box::new(Shape { is, id: (!id.is_empty()).then_some(id), text: said, value: number("value", 0.), values: array("values").iter().filter_map(Value::as_f64).collect(), look, items: Arc::new(array("items").iter().map(|i| node(i, &at, r)).collect::<Result<_, _>>()?), key: t("key"), on, menu, leaving: false }))
        }
        "columns" | "stack" | "grid" | "circle" | "layers" => {
            if within.matches(" > ").count() >= 14 {
                return Err(format!("{at}: layouts this deep aren't shown"));
            }
            let how = match name { "columns" => How::Columns, "stack" => How::Stack, "layers" => How::Layers, "circle" => How::Circle { radius: number("radius", 0.).clamp(0., 2000.) as f32, from: number("from", 0.) as f32, to: number("to", 360.) as f32, item: number("item", 56.).clamp(0., 1000.) as f32 }, _ => How::Grid((number("across", 2.) as usize).clamp(2, 6)) };
            Node::Layout { how, items: Arc::new(array("items").iter().map(|i| node(i, &at, r)).collect::<Result<_, _>>()?) }
        }
        "row" => Node::Row(Row { id: (!id.is_empty()).then_some(id), title: t("title"), detail: t("detail"), value: t("value"), icon: t("icon") }),
        "switch" => Node::Switch { id, title: t("title"), detail: t("detail"), on: flag("on") },
        "choice" => {
            let options: Vec<(String, String)> = array("options").iter().map(|o| match o {
                Value::Array(pair) => (pair[0].as_str().unwrap_or("").to_string(), pair[1].as_str().unwrap_or("").to_string()),
                one => (one.as_str().unwrap_or("").to_string(), one.as_str().unwrap_or("").to_string()),
            }).collect();
            let picked = t("value");
            if options.is_empty() {
                return Err(format!("{at}: options is empty. Leave the choice out, or show a text that says why there's nothing to pick."));
            }
            if !picked.is_empty() && !options.iter().any(|(v, _)| *v == picked) {
                return Err(format!("{at}: value is {picked:?}, which isn't one of its options: {}.", options.iter().take(8).map(|(v, _)| v.as_str()).collect::<Vec<_>>().join(", ")));
            }
            Node::Choice { id, title: t("title"), detail: t("detail"), options, picked }
        }
        "button" => {
            r.mains += flag("main") as usize;
            Node::Button { id, label: t("label"), title: t("title"), detail: t("detail"), main: flag("main") }
        }
        "text" => Node::Text { text: t("text"), headline: flag("headline") },
        "text_field" => Node::TextField { id, title: t("title"), detail: t("detail"), value: t("value"), placeholder: t("placeholder") },
        "slider" => {
            let (min, max, step) = (number("min", 0.), number("max", 100.), number("step", 1.));
            if min >= max || step <= 0. {
                return Err(format!("{at}: min ({min}) has to be under max ({max}), and step over 0"));
            }
            Node::Slider { id, title: t("title"), detail: t("detail"), value: number("value", min).clamp(min, max), min, max, step, unit: t("unit") }
        }
        "progress" => {
            let (value, max) = (number("value", 0.), number("max", 100.));
            if max <= 0. || value < 0. {
                return Err(format!("{at}: value is {value} of max {max}. It's 0 to max, and max is 100 if not said."));
            }
            Node::Progress { title: t("title"), detail: t("detail"), value: value.min(max), max }
        }
        "list" => {
            let mut rows = Vec::new();
            for i in array("items") {
                match node(&i, &at, r)? {
                    Node::Row(row) => rows.push(row),
                    _ => return Err(format!("{at}: a list has only rows. Put other elements in the section.")),
                }
            }
            Node::List { items: rows, empty: t("empty") }
        }
        _ => {
            let (values, labels): (Vec<f64>, Vec<String>) = (array("values").iter().filter_map(Value::as_f64).collect(), array("labels").iter().filter_map(|l| l.as_str().map(String::from)).collect());
            if !labels.is_empty() && labels.len() != values.len() {
                return Err(format!("{at}: {} labels for {} values. Give one label to each value, or none.", labels.len(), values.len()));
            }
            Node::Chart { title: t("title"), values, labels, line: t("kind") == "line", unit: t("unit") }
        }
    })
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 40 { format!("{}…", s.chars().take(40).collect::<String>()) } else { s }
}

/// Whether a value is of a field's kind, else what it is.
fn fits(v: &Value, kind: Kind) -> Result<(), String> {
    let ok = match kind {
        Text => match v.as_str() {
            Some(s) if s.chars().count() > MOST_TEXT => return Err(format!("is {} characters. The most is {MOST_TEXT}.", s.chars().count())),
            s => s.is_some(),
        },
        Number => v.as_f64().is_some_and(f64::is_finite),
        Bool => v.is_boolean(),
        Icon => {
            let name = v.as_str().unwrap_or("");
            if !name.is_empty() && !ICONS.contains(&name) {
                let near = nearest(name, ICONS);
                return Err(if near.is_empty() { format!("{name:?} isn't one of the icons. They are: {}.", ICONS.join(", ")) } else { format!("{name:?} isn't one of the icons. Near it: {}.", near.join(", ")) });
            }
            v.is_string()
        }
        Options => match v.as_array() {
            Some(list) if list.len() > MOST_OPTIONS => return Err(format!("has {} options. The most is {MOST_OPTIONS}.", list.len())),
            Some(list) => list.iter().all(|o| o.is_string() || o.as_array().is_some_and(|p| p.len() == 2 && p.iter().all(Value::is_string))),
            None => false,
        },
        Numbers => match v.as_array() {
            Some(list) if list.len() > MOST_VALUES => return Err(format!("has {} values. The most is {MOST_VALUES}.", list.len())),
            Some(list) => list.iter().all(|n| n.as_f64().is_some_and(f64::is_finite)),
            None => false,
        },
        Texts => v.as_array().is_some_and(|l| l.iter().all(Value::is_string)),
        Word(words) => v.as_str().is_some_and(|w| words.contains(&w)),
        Items | Rows => v.is_array(),
        Look => v.is_object(),
    };
    if ok { Ok(()) } else { Err(format!("is {}. It has to be {}.", short(v), kind.said())) }
}

pub fn bar(v: &Value) -> Result<BarLine, String> {
    let Some(m) = v.as_object() else { return Err("bar: it isn't a table".into()) };
    for (k, v) in m {
        match k.as_str() {
            "text" => fits(v, Text),
            "click" => fits(v, Text),
            "icon" => fits(v, Icon),
            "every" => fits(v, Number),
            "countdown_to" if v.is_null() => Ok(()),
            "countdown_to" => fits(v, Number),
            "failed" if v.is_boolean() => Ok(()),
            _ => return Err(format!("bar: no field {k:?}. It has: text, icon, every, countdown_to.")),
        }
        .map_err(|why| format!("bar: {k} {why}"))?;
    }
    let every = m.get("every").and_then(Value::as_f64).unwrap_or(60.);
    if every < SOONEST as f64 {
        return Err(format!("bar: every is {every}. The least is {SOONEST} seconds, as each one starts the component. For a countdown, give countdown_to: namiOS counts it down."));
    }
    Ok(BarLine { click: text_of(m, "click"), text: text_of(m, "text").chars().take(40).collect(), icon: text_of(m, "icon"), failed: m.get("failed") == Some(&Value::Bool(true)), every: (every as u64).min(86400), until: m.get("countdown_to").and_then(Value::as_f64).map(|t| t as i64) })
}

/// What a component has in the island.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct IslandLine {
    pub icon: String,
    pub text: String,
    /// Unix seconds: the time left until one, or since one. namiOS counts, not the component.
    pub until: Option<i64>,
    pub since: Option<i64>,
    /// The event of a press on it.
    pub click: Option<String>,
    pub buttons: Vec<IslandButton>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct IslandButton {
    pub id: String,
    pub title: String,
    /// Shown in place of the title.
    pub icon: String,
}

/// None: nothing, so it's over.
pub fn island(v: &Value) -> Result<Option<IslandLine>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let Some(m) = v.as_object() else { return Err("island: it isn't a table".into()) };
    let mut out = IslandLine::default();
    let short = |v: &Value| v.as_str().unwrap_or("").chars().take(40).collect::<String>();
    for (k, v) in m {
        let fit = match k.as_str() {
            "icon" => fits(v, Icon).map(|()| out.icon = short(v)),
            "text" => fits(v, Text).map(|()| out.text = short(v)),
            "countdown_to" => fits(v, Number).map(|()| out.until = v.as_i64()),
            "elapsed_from" => fits(v, Number).map(|()| out.since = v.as_i64()),
            "click" => fits(v, Text).map(|()| out.click = v.as_str().map(String::from)),
            "buttons" => {
                for b in v.as_array().into_iter().flatten().take(2) {
                    let icon = &b["icon"];
                    if icon != "" {
                        fits(icon, Icon).map_err(|why| format!("island: a button's icon {why}"))?;
                    }
                    out.buttons.push(IslandButton { id: b["id"].as_str().unwrap_or("").into(), title: short(&b["title"]), icon: short(icon) });
                }
                Ok(())
            }
            _ => return Err(format!("island: no field {k:?}")),
        };
        fit.map_err(|why| format!("island: {k} {why}"))?;
    }
    Ok(Some(out))
}

fn clock_of(secs: i64) -> String {
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60) } else { format!("{}:{:02}", secs / 60, secs % 60) }
}

impl IslandLine {
    pub fn ticks(&self) -> bool {
        self.until.is_some() || self.since.is_some()
    }

    /// The time it shows at `now`.
    pub fn time(&self, now: i64) -> Option<String> {
        self.until.map(|t| t - now).or(self.since.map(|t| now - t)).map(|s| clock_of(s.max(0)))
    }
}

impl BarLine {
    /// Neither an icon, a text nor a countdown: an `if` in `bar` said no, and the item is hidden.
    pub fn is_hidden(&self) -> bool {
        self.text.is_empty() && self.icon.is_empty() && self.until.is_none()
    }

    /// What the bar shows now: the text, and what's left until `until` (24:59, 1:02:03).
    pub fn shown(&self, now: i64) -> String {
        let Some(left) = self.until.map(|t| (t - now).max(0)) else { return self.text.clone() };
        let clock = clock_of(left);
        if self.text.is_empty() { clock } else { format!("{} {clock}", self.text) }
    }
}

/// What a person can do in a view: ids, the element, and its value now.
pub fn events(nodes: &[Node]) -> Vec<(String, &'static str, Value)> {
    let row = |r: &Row| r.id.clone().map(|id| (id, "row", Value::Null));
    nodes.iter().flat_map(|n| match n {
        Node::Section { items, .. } | Node::Layout { items, .. } => events(items),
        Node::Shape(s) => s.id.iter().chain(s.menu.iter().map(|m| &m.0).filter(|id| !id.is_empty())).map(|id| (id.clone(), "button", Value::Null)).chain(s.on.iter().map(|(k, id)| (id.clone(), if k.starts_with("key ") { "button" } else { "gesture" }, Value::Null))).chain(events(&s.items)).collect(),
        Node::Row(r) => row(r).into_iter().collect(),
        Node::List { items, .. } => items.iter().filter_map(row).collect(),
        Node::Switch { id, on, .. } => vec![(id.clone(), "switch", (*on).into())],
        Node::Choice { id, picked, .. } => vec![(id.clone(), "choice", picked.as_str().into())],
        Node::Button { id, .. } => vec![(id.clone(), "button", Value::Null)],
        Node::TextField { id, value, .. } => vec![(id.clone(), "text_field", value.as_str().into())],
        Node::Slider { id, value, .. } => vec![(id.clone(), "slider", (*value).into())],
        _ => Vec::new(),
    }).collect()
}

/// A value to send for an event, from words (`--event tls=true`): what its element takes, else what's wrong.
pub fn event_value(nodes: &[Node], id: &str, said: Option<&str>) -> Result<Value, String> {
    fn find<'a>(nodes: &'a [Node], id: &str) -> Option<&'a Node> {
        nodes.iter().find_map(|n| match n {
            Node::Section { items, .. } | Node::Layout { items, .. } => find(items, id),
            Node::Shape(s) => find(&s.items, id),
            Node::Switch { id: i, .. } | Node::Choice { id: i, .. } | Node::Button { id: i, .. } | Node::TextField { id: i, .. } | Node::Slider { id: i, .. } => (i == id).then_some(n),
            _ => None,
        })
    }
    let all = events(nodes);
    let Some((_, kind, _)) = all.iter().find(|(i, ..)| i == id) else {
        let ids: Vec<&str> = all.iter().map(|e| e.0.as_str()).collect();
        return Err(format!("nothing in the view is named {id:?} now. {}", if ids.is_empty() { "The view has nothing to press.".to_string() } else { format!("These are: {}.", ids.join(", ")) }));
    };
    match (find(nodes, id), said) {
        (_, None) if matches!(*kind, "button" | "row") => Ok(Value::Null),
        (_, Some(_)) if matches!(*kind, "button" | "row") => Err(format!("{id} is a {kind}, which takes no value: --event {id}")),
        // (`--event "Files drop=item:web"`)
        (_, Some(s)) if *kind == "gesture" => Ok(Value::Object(s.split(',').filter_map(|p| p.split_once(':')).map(|(k, v)| (k.trim().to_string(), serde_json::from_str(v.trim()).unwrap_or_else(|_| v.trim().into()))).collect())),
        (_, None) if *kind == "gesture" => Err(format!("{id} takes what input has in its steps: --event \"{id}=dx:12,done:true\"")),
        (_, None) => Err(format!("{id} is a {kind}, which takes a value: --event {id}=...")),
        (Some(Node::Switch { .. }), Some(s)) => s.parse::<bool>().map(Value::from).map_err(|_| format!("{id} is a switch: --event {id}=true or {id}=false")),
        (Some(Node::Slider { min, max, .. }), Some(s)) => s.parse::<f64>().ok().filter(|v| v >= min && v <= max).map(Value::from).ok_or(format!("{id} is a slider from {min} to {max}")),
        (Some(Node::Choice { options, .. }), Some(s)) => options.iter().find(|(v, l)| v == s || l == s).map(|(v, _)| v.as_str().into()).ok_or(format!("{id} has no option {s:?}. It has: {}.", options.iter().map(|o| o.0.as_str()).collect::<Vec<_>>().join(", "))),
        (_, Some(s)) => Ok(s.into()),
    }
}

/// Where a view's pictures are from, each once.
pub fn images(nodes: &[Node]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in nodes {
        match n {
            Node::Section { items, .. } | Node::Layout { items, .. } => out.extend(images(items)),
            Node::Image { from, .. } => out.push(from.clone()),
            Node::Shape(s) => {
                out.extend((s.is == "image").then(|| s.text.clone()));
                out.extend(images(&s.items));
            }
            _ => {}
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Every text in a view, with where it is: `check` reads them.
pub fn texts(nodes: &[Node]) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();
    for n in nodes {
        match n {
            Node::Section { title, items, note } => {
                out.extend([("section title", title.clone()), ("section note", note.clone())]);
                out.extend(texts(items));
            }
            Node::Layout { items, .. } => out.extend(texts(items)),
            Node::Image { about, .. } => out.push(("image about", about.clone())),
            Node::Shape(s) => {
                if s.is == "text" {
                    out.push(("text", s.text.clone()));
                }
                out.extend(texts(&s.items));
            }
            Node::Row(r) => out.extend([("row title", r.title.clone()), ("row detail", r.detail.clone())]),
            Node::List { items, empty } => {
                out.push(("list empty", empty.clone()));
                out.extend(items.iter().flat_map(|r| [("row title", r.title.clone()), ("row detail", r.detail.clone())]));
            }
            Node::Switch { title, detail, .. } | Node::Choice { title, detail, .. } | Node::TextField { title, detail, .. } | Node::Slider { title, detail, .. } | Node::Progress { title, detail, .. } => out.extend([("title", title.clone()), ("detail", detail.clone())]),
            Node::Button { label, title, detail, .. } => out.extend([("button label", label.clone()), ("title", title.clone()), ("detail", detail.clone())]),
            Node::Text { text, .. } => out.push(("text", text.clone())),
            Node::Chart { title, .. } => out.push(("title", title.clone())),
        }
    }
    out.retain(|(_, t)| !t.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_view_as_it_is_sent() {
        let v = json!([{"is": "section", "title": "DNS", "items": [
            {"is": "switch", "id": "encrypted", "title": "Encrypted", "on": true},
            {"is": "choice", "id": "provider", "title": "Provider", "options": ["Quad9", ["cf", "Cloudflare"]], "value": "cf"},
            {"is": "button", "id": "test", "label": "Test"},
            {"is": "list", "items": [{"is": "row", "title": "a"}], "empty": "None."}]}]);
        let nodes = view(&v).unwrap();
        assert_eq!(events(&nodes).iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["encrypted", "provider", "test"]);
        assert_eq!(event_value(&nodes, "encrypted", Some("false")), Ok(json!(false)));
        assert_eq!(event_value(&nodes, "provider", Some("Cloudflare")), Ok(json!("cf")));
        assert!(event_value(&nodes, "tls", Some("true")).unwrap_err().contains("encrypted, provider, test"));
    }

    #[test]
    fn a_look_of_its_own_is_an_error_that_says_what_is_allowed() {
        let said = |v: Value| view(&v).unwrap_err();
        let e = said(json!([{"is": "section", "title": "DNS", "items": [{"is": "switch", "id": "x", "title": "Encrypted", "on": true, "color": "red"}]}]));
        assert_eq!(e, "section \"DNS\" > switch \"Encrypted\": no field \"color\". namiOS draws every element itself, so a component can't set its look. switch has its title first, then on, detail, change.");
        assert!(said(json!([{"is": "Grid"}])).contains("The elements are: section, row,"));
        assert!(said(json!([{"is": "switch", "title": "A", "on": "yes", "id": "a"}])).contains("on is \"yes\". It has to be true or false."));
        assert!(said(json!([{"is": "switch", "title": "A", "on": true}])).contains("change is missing"));
        assert!(said(json!([{"is": "choice", "id": "c", "title": "A", "options": ["a"], "value": "b"}])).contains("isn't one of its options: a."));
        assert!(said(json!([{"is": "row", "title": "A", "icon": "clocks"}])).contains("Near it: clock"));
        assert!(said(json!({"a": 1})).contains("isn't a list"));
    }

    #[test]
    fn what_is_in_a_box_is_found() {
        let v = json!([{"is": "shape", "shape": "box", "id": "Files", "look": {}, "items": [
            {"is": "shape", "shape": "image", "text": "app:files", "look": {}},
            {"is": "shape", "shape": "text", "text": "Files", "look": {}},
            {"is": "switch", "title": "On", "on": false, "id": "On"},
        ]}]);
        let nodes = view(&v).unwrap();
        assert_eq!(images(&nodes), ["app:files"]);
        assert_eq!(events(&nodes).iter().map(|e| (e.0.as_str(), e.1)).collect::<Vec<_>>(), [("Files", "button"), ("On", "switch")]);
        assert_eq!(texts(&nodes)[0], ("text", "Files".to_string()));
        assert!(view(&json!([{"is": "shape", "shape": "box", "look": {"fill": "pretty"}}])).unwrap_err().contains("isn't a color"));
    }

    #[test]
    fn a_huge_view_is_refused() {
        let many: Vec<Value> = (0..5000).map(|i| json!({"is": "row", "title": i.to_string()})).collect();
        assert!(view(&many.into()).unwrap_err().contains("at most 400 elements"));
        assert!(view(&json!([{"is": "text", "text": "a".repeat(5000)}])).unwrap_err().contains("The most is 1000"));
        assert!(view(&json!([{"is": "chart", "title": "a", "values": vec![1; 500]}])).unwrap_err().contains("The most is 120"));
        // As deep as it's let: a Section isn't in a Section.
        assert!(view(&json!([{"is": "section", "title": "a", "items": [{"is": "section", "title": "b", "items": []}]}])).is_err());
    }

    #[test]
    fn the_bars_line() {
        assert_eq!(bar(&json!({"text": "8 min", "icon": "clock"})), Ok(BarLine { click: "".into(), text: "8 min".into(), icon: "clock".into(), every: 60, until: None, failed: false }));
        assert!(bar(&json!({"text": "8 min", "every": 1})).unwrap_err().contains("The least is 30 seconds"));
        let line = bar(&json!({"text": "Focus", "countdown_to": 1500})).unwrap();
        assert_eq!((line.shown(1), line.shown(1500), line.shown(9999)), ("Focus 24:59".into(), "Focus 0:00".into(), "Focus 0:00".into()));
    }
}
