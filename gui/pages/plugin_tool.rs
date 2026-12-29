//! `nami plugin new|check|preview`: to write a plugin and see it without a desktop. It runs as
//! namiOS runs it, sealed off and checked by the same code, with a data folder of its own, and
//! with what's in its `test` folder in place of commands and hosts: run.json and bin, fetch.json, home, now.
//!
//! A plugin to share is a package: packages/<name>/package.nami, which puts its folder `plugin`
//! in ~/.local/share/nami/plugins/<name>.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::plugin_files::{self, From, Plugin};
use crate::widget_layout::Size;
use crate::plugin_view;
use crate::plugin_run::{self, Functions, Heard, Place, Running, Trial};
use crate::plugin_tree::{self, BarLine, Node};

const NEW: &str = r#"from std import time

plugin "NAME" {
	about "One sentence on what it shows."
	places {
		bar
		settings
	}
	data {
		minutes 25
		length time.minutes minutes
		ends time.now
		done time.after "25m"
	}
	view {
		section "Example" {
			slider "Length" minutes {
				min 5
				max 60
				step 5
				unit "min"
			}
			row "Now" ends
			row "Length" length
			row "In 25 minutes" done
		}
	}
	bar {
		icon "clock"
		text "{minutes} min"
	}
}
"#;

const NEW_BAR: &str = "\tbar {\n\t\ticon \"clock\"\n\t\ttext \"{minutes} min\"\n\t}\n";
const NEW_WIDGET: &str = "\twidget {\n\t\tsize small\n\t\ttext \"In 25 minutes\"\n\t\ttext done {\n\t\t\theadline true\n\t\t}\n\t}\n";

/// The package that installs it.
fn package_file(id: &str, about: &str) -> String {
    format!("// {about}\npackage {id} {{\n\tfiles {{\n\t\t{}{id} {{\n\t\t\tsource ./plugin\n\t\t}}\n\t}}\n}}\n", PLUGINS)
}

const PLUGINS: &str = "~/.local/share/nami/plugins/";

const USAGE: &str = "nami plugin new <name>       A package with a plugin: package.nami and plugin/plugin.nami.
  --widget                   For the desktop, in place of the bar
nami plugin check [folder]   Read it, run it everywhere it shows, use every control, say what's wrong
nami plugin preview [folder] Show it as text, or as a picture
  --screenshot <file.png>    Draw it into a picture
  --light, --dark, --both    How it's drawn (light if not said). Both: file-light.png and file-dark.png
  --place <bar|widget|settings>  The bar with its panel, the widget, or the page in Settings (if not
                             said, the widget, else the bar, else Settings)
  --event \"<title>=<value>\"  Use a control first. Again for another. A button or row: --event \"<title>\"
  --state <file.json>        Start with this state
  --live                     Ask hosts for real where test/fetch.json has no answer
  --json                     Its places and access, as JSON in place of the view's text
nami plugin functions        What std has
The folder is the package's or the plugin's. A preview touches nothing of the computer's, and runs no
program of the plugin's. In the plugin's test folder: fetch.json has what hosts answer, run.json what
functions print, and now the time it is (UTC). For check, bin has a script for each command, home is ~.";

pub fn command(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("plugin") {
        return false;
    }
    let done = match args.get(1).map(String::as_str) {
        Some("new") => new(&args[2..]),
        Some("check") => check(&args[2..]),
        Some("functions") => {
            crate::lang::plugin::program::STD.iter().for_each(|f| println!("{}", f.says));
            Ok(())
        }
        // For namiOS itself: a sample tree (testdata/plugins), with no plugin behind it.
        Some("draw") => draw_sample(&args[2..]),
        Some("preview") => preview(&args[2..]),
        _ => Err(USAGE.into()),
    };
    if let Err(why) = done {
        eprintln!("{why}");
        std::process::exit(1);
    }
    std::process::exit(0)
}

/// The top of the repo this folder is in.
fn repo_top(here: &Path) -> Option<&Path> {
    here.ancestors().find(|d| d.join(".git").exists())
}

fn new(args: &[String]) -> Result<(), String> {
    let widget = args.iter().any(|a| a == "--widget");
    let args: Vec<&String> = args.iter().filter(|a| *a != "--widget").collect();
    let [name] = args[..] else { return Err("nami plugin new takes a name: nami plugin new \"Next departures\"".into()) };
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let made = new_in(&here, name, widget)?;
    let shown = made.strip_prefix(&here).unwrap_or(&made).display().to_string();
    println!("Made {shown}/package.nami and {shown}/plugin/plugin.nami. Next: nami plugin check {shown}");
    Ok(())
}

/// In packages/ of the repo this is in, else here.
fn new_in(here: &Path, name: &str, widget: bool) -> Result<PathBuf, String> {
    let id: String = name.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if id.is_empty() || name.contains(['"', '\\', '\n']) {
        return Err(format!("{name:?} can't be a plugin's name"));
    }
    let packages = repo_top(here).map(|t| t.join("packages")).filter(|p| p.is_dir());
    let dir = packages.unwrap_or_else(|| here.to_path_buf()).join(&id);
    if dir.exists() {
        return Err(format!("{} is there already", dir.display()));
    }
    let write = |to: &str, text: &str| std::fs::write(dir.join(to), text).map_err(|e| format!("{}: {e}", dir.join(to).display()));
    std::fs::create_dir_all(dir.join("plugin")).map_err(|e| format!("{}: {e}", dir.display()))?;
    write("package.nami", &package_file(&id, "One sentence on what it shows."))?;
    write("plugin/plugin.nami", &if widget { NEW.replace("\t\tbar\n\t\tsettings", "\t\twidget\n\t\tsettings").replace(NEW_BAR, NEW_WIDGET) } else { NEW.to_string() }.replace("NAME", name))?;
    Ok(dir)
}

/// A plugin's folder, and its package's if it's in one: either may be given.
fn folders(dir: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    let dir = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let is = |d: &Path, f: &str| d.join(f).is_file();
    if is(&dir, "plugin.nami") {
        let package = dir.parent().filter(|p| dir.ends_with("plugin") && is(p, "package.nami")).map(Path::to_path_buf);
        return Ok((dir, package));
    }
    if is(&dir, "package.nami") && is(&dir.join("plugin"), "plugin.nami") {
        return Ok((dir.join("plugin"), Some(dir)));
    }
    Err(format!("{}: there's no plugin.nami here, and no plugin/plugin.nami with a package.nami beside it", dir.display()))
}

/// The plugin in a folder and its package's folder, or everything wrong in its file.
fn read(dir: &Path) -> Result<(Plugin, Option<PathBuf>), String> {
    let (dir, package) = folders(dir)?;
    let mut wrong = Vec::new();
    let plugin = plugin_files::read_saying(dir, From::Own, &mut wrong);
    if !wrong.is_empty() {
        return Err(wrong.iter().map(|w| format!("plugin.nami:{w}")).collect::<Vec<_>>().join("\n"));
    }
    let mut plugin = plugin.filter(|p| p.program.is_some()).ok_or("plugin.nami: this is a plugin of the earlier sort, with bar { run } or widget { run }. check and preview are for one with a view.")?;
    if let Some(name) = package.as_ref().and_then(|p| p.file_name()?.to_str()) {
        plugin.id = name.to_string();
    }
    Ok((plugin, package))
}

/// The most a package with a plugin can be, all its files together.
const PACKAGE: u64 = 5 * 1024 * 1024;

/// What keeps it from being published, though it may run here.
fn unpublishable(package: &Path, plugin: &Plugin) -> Vec<String> {
    let mut wrong = Vec::new();
    let id = &plugin.id;
    // Its package puts it where namiOS looks, under its own name.
    let text = std::fs::read_to_string(package.join("package.nami")).unwrap_or_default();
    match crate::nami::yaml(&text) {
        Err(e) => wrong.push(format!("package.nami: {e}")),
        Ok(v) => {
            let source = v["files"][format!("{PLUGINS}{id}").as_str()]["source"].as_str().map(|s| package.join(s));
            if source.and_then(|s| s.canonicalize().ok()).as_deref() != Some(&plugin.dir) {
                wrong.push(format!("package.nami doesn't install this plugin. It needs, in package {id}:\n\tfiles {{\n\t\t{PLUGINS}{id} {{\n\t\t\tsource ./plugin\n\t\t}}\n\t}}"));
            }
        }
    }
    // Files as they are, none too big.
    let (mut left, mut all) = (vec![package.to_path_buf()], 0);
    while let Some(dir) = left.pop() {
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (path, Ok(kind)) = (f.path(), f.file_type()) else { continue };
            let said = path.strip_prefix(package).unwrap_or(&path).display().to_string();
            let len = f.metadata().map_or(0, |m| m.len());
            if kind.is_dir() {
                left.push(path);
            } else if !kind.is_file() {
                wrong.push(format!("{said} is {}. A published package has only files and folders", if kind.is_symlink() { "a link" } else { "not a file" }));
            } else if len > plugin_run::TEST_FILE {
                wrong.push(format!("{said} is {} KB. A file can be {} KB", len / 1024, plugin_run::TEST_FILE / 1024));
            }
            all += len;
        }
    }
    if all > PACKAGE {
        wrong.push(format!("the package is {} KB. It can be {} KB", all / 1024, PACKAGE / 1024));
    }
    let program = plugin.program.clone().unwrap_or_default().program;
    // Its picture in the store is made from what's recorded.
    let recorded = |f: &str| -> Vec<String> {
        let all: Option<Value> = std::fs::read_to_string(plugin.dir.join("test").join(f)).ok().and_then(|t| serde_json::from_str(&t).ok());
        all.as_ref().and_then(Value::as_object).into_iter().flat_map(|m| m.keys().cloned()).collect()
    };
    let (fetched, ran) = (recorded("fetch.json"), recorded("run.json"));
    for h in &program.hosts {
        let name = h.split(':').next().unwrap_or(h);
        if ["example.com", "example.org", "example.net"].iter().any(|e| name == *e || name.ends_with(&format!(".{e}"))) {
            wrong.push(format!("{h} is an example. Name the host that has the data"));
        } else if !fetched.iter().any(|k| k.split_once("://").is_some_and(|(_, rest)| rest.split(['/', '?']).next() == Some(h))) {
            wrong.push(format!("test/fetch.json has no answer of {h}. Record one: its picture in the store is made from it"));
        }
    }
    for (name, f) in &program.functions {
        if f.returns.is_some() && !ran.iter().any(|k| k == name || k.strip_prefix(name.as_str()).is_some_and(|r| r.starts_with(' '))) {
            wrong.push(format!("test/run.json has no answer of {name}. Record what it prints: the picture in the store is made from it"));
        }
        let run = f.run.first().map(|r| plugin.dir.join(&f.folder).join(r));
        if run.is_some_and(|r| std::fs::metadata(r).is_ok_and(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 == 0)) {
            wrong.push(format!("{name}: its program {} isn't executable. chmod +x it", f.run[0]));
        }
    }
    wrong
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(state: Option<&str>) -> Result<Scratch, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("nami-plugin-trial-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if let Some(state) = state {
            std::fs::write(dir.join("state.json"), state).map_err(|e| e.to_string())?;
        }
        Ok(Scratch(dir))
    }

    fn state(&self) -> Option<String> {
        std::fs::read_to_string(self.0.join("state.json")).ok()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The time it is in a trial without test/now: noon on Monday 5 January 2026.
const AT: i64 = 1767614400;

/// The time it is there: test/now's, in UTC if it doesn't say; else always the same, so the same
/// plugin gives the same picture. With hosts asked for real, the time now.
fn at(dir: &Path, live: bool) -> Result<Option<i64>, String> {
    let Ok(said) = std::fs::read_to_string(dir.join("test/now")) else { return Ok((!live).then_some(AT)) };
    let out = std::process::Command::new("date").env("TZ", "UTC0").args(["-d", said.trim(), "+%s"]).output().ok().filter(|o| o.status.success());
    let at = out.and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().ok()).ok_or_else(|| format!("test/now is {:?}. It has to be a time, such as 2026-12-27T14:05:00.", said.trim()))?;
    Ok(Some(at))
}

/// One run, heard here: for `check`, and what `preview` writes.
struct Run {
    running: Running,
    heard: mpsc::Receiver<Heard>,
    nodes: Vec<Node>,
    bar: Option<BarLine>,
    did: Vec<String>,
}

impl Run {
    fn start(plugin: &Plugin, place: Place, data: &Path, live: bool, functions: Functions) -> Result<Run, String> {
        let (tx, heard) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let running = plugin_run::start(plugin, place, Some(Trial { data: data.to_path_buf(), live, at: at(&plugin.dir, live)?, functions }), &[], Arc::new(move |h| {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(h);
            }
        }))?;
        let mut run = Run { running, heard, nodes: Vec::new(), bar: None, did: Vec::new() };
        run.until(0)?;
        if place == Place::Bar {
            return Ok(run);
        }
        // Shown first as it was, when it has a state; then refreshed.
        std::thread::sleep(Duration::from_millis(30));
        run.settle()?;
        Ok(run)
    }

    fn take(&mut self, h: Heard) -> Result<Option<u64>, String> {
        Ok(match h {
            Heard::View(nodes, plugin_run::Is { done: n, .. }) => {
                self.nodes = nodes;
                Some(n)
            }
            Heard::Wrong(why) => return Err(why),
            Heard::Bar(line) => {
                self.bar = Some(line);
                None
            }
            Heard::Did(what) => {
                self.did.push(what);
                None
            }
            Heard::Notify(title, text) => {
                self.did.push(format!("notify: {title}{}{text}", if text.is_empty() { "" } else { ": " }));
                None
            }
        })
    }

    /// Until it has shown what it does with event n (for the bar: until its line).
    fn until(&mut self, n: u64) -> Result<(), String> {
        let begun = Instant::now();
        loop {
            let h = self.heard.recv_timeout(Duration::from_secs(60).saturating_sub(begun.elapsed())).map_err(|_| "It ended without a view.".to_string())?;
            let bar = matches!(h, Heard::Bar(_));
            if self.take(h)?.is_some_and(|had| had >= n) || bar && self.nodes.is_empty() {
                return Ok(());
            }
        }
    }

    /// What else it has said by now: its bar line comes after its view.
    fn settle(&mut self) -> Result<(), String> {
        while let Ok(h) = self.heard.recv_timeout(Duration::from_millis(20)) {
            self.take(h)?;
        }
        Ok(())
    }

    fn event(&mut self, id: &str, value: &Value) -> Result<(), String> {
        let n = self.running.event(id, value);
        self.until(n)?;
        self.settle()
    }
}

/// An event as it's written: its value is after the = that ends a title in the view.
fn event_of(nodes: &[Node], said: &str) -> Result<(String, Value), String> {
    let all = plugin_tree::events(nodes);
    let id = all.iter().map(|e| e.0.as_str()).filter(|id| said == *id || said.strip_prefix(id).is_some_and(|r| r.starts_with('='))).max_by_key(|id| id.len());
    let (id, value) = match id {
        Some(id) => (id, said[id.len()..].strip_prefix('=')),
        None => said.split_once('=').map_or((said, None), |(id, v)| (id, Some(v))),
    };
    plugin_tree::event_value(nodes, id, value).map(|v| (id.to_string(), v))
}

/// A view in words, for one who can't see the picture.
fn outline(nodes: &[Node], deep: usize, out: &mut String) {
    use std::fmt::Write;
    let pad = "  ".repeat(deep);
    let more = |d: &str| if d.is_empty() { String::new() } else { format!("  ({d})") };
    let row = |r: &plugin_tree::Row| format!("row {:?} {}{}{}", r.title, r.value, more(&r.detail), if r.id.is_some() { " >" } else { "" });
    for n in nodes {
        let line = match n {
            Node::Section { title, items, note } => {
                let _ = writeln!(out, "{pad}section {title:?}");
                outline(items, deep + 1, out);
                if note.is_empty() { continue } else { format!("  note: {note}") }
            }
            Node::Row(r) => row(r),
            Node::List { items, empty } if items.is_empty() => format!("list, empty: {empty}"),
            Node::List { items, .. } => items.iter().map(row).collect::<Vec<_>>().join(&format!("\n{pad}")),
            Node::Switch { title, on, detail, .. } => format!("switch {title:?} {}{}", if *on { "on" } else { "off" }, more(detail)),
            Node::Choice { title, options, picked, .. } => format!("choice {title:?} {picked:?} of {}", options.iter().map(|o| o.1.as_str()).collect::<Vec<_>>().join(", ")),
            Node::Button { label, main, .. } => format!("button {label:?}{}", if *main { " main" } else { "" }),
            Node::Text { text, headline } => format!("text{} {text:?}", if *headline { " headline" } else { "" }),
            Node::TextField { title, value, .. } => format!("text-field {title:?} {value:?}"),
            Node::Slider { title, value, min, max, unit, .. } => format!("slider {title:?} {value} {unit} ({min} to {max})"),
            Node::Progress { title, value, max, detail } => format!("progress {title:?} {value} of {max}{}", more(detail)),
            Node::Chart { title, values, line, .. } => format!("chart {title:?} {} {}", values.len(), if *line { "values, line" } else { "bars" }),
        };
        let _ = writeln!(out, "{pad}{line}");
    }
}

/// Wording that isn't namiOS's.
fn wording(at: &str, t: &str) -> Option<String> {
    let lower = t.to_lowercase();
    let said = |why: &str| Some(format!("{at} {t:?}: {why}"));
    if t.contains('!') {
        return said("no exclamation marks");
    }
    if t.chars().any(|c| matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0xFE0F)) {
        return said("no emoji. A row has icon");
    }
    if let Some(w) = ["awesome", "amazing", "powerful", "seamless", "beautiful", "effortless", "simply", "oops", "please", "easily", "supercharge", "blazing"].iter().find(|w| lower.split(|c: char| !c.is_alphabetic()).any(|x| x == **w)) {
        return said(&format!("without {w:?}: say what it is or does"));
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    // "DNS" and "Wi-Fi" are fine: two capitalised plain words after the first aren't.
    if at.contains("title") && words.len() >= 3 && words[1..].iter().all(|w| { let mut c = w.chars(); c.next().is_some_and(char::is_uppercase) && c.clone().next().is_some() && c.all(char::is_lowercase) }) {
        return said("in sentence case: only the first word and names have a capital");
    }
    None
}

fn check(args: &[String]) -> Result<(), String> {
    let (plugin, package) = read(Path::new(args.first().map_or(".", String::as_str)))?;
    let program = plugin.program.clone().unwrap_or_default();
    let (mut wrong, mut notes) = (Vec::<String>::new(), program.notes.clone());
    let add = |list: &mut Vec<String>, what: String| if !list.contains(&what) { list.push(what) };
    let places = [(program.bar, Place::Bar), (program.bar, Place::Panel), (program.widget.is_some(), Place::Widget), (program.settings, Place::Settings)].into_iter().filter(|p| p.0).map(|p| p.1);
    let mut used = 0;
    for place in places {
        let data = Scratch::new(None)?;
        let run = match Run::start(&plugin, place, &data.0, false, Functions::RecordedFirst) {
            Ok(run) => run,
            Err(why) => {
                add(&mut wrong, why);
                continue;
            }
        };
        for (at, t) in plugin_tree::texts(&run.nodes) {
            if let Some(why) = wording(at, &t) {
                add(&mut wrong, why);
            }
        }
        failures(&run.nodes).into_iter().for_each(|why| add(&mut wrong, format!("it shows a failure: {why}")));
        if place == Place::Widget {
            let size = program.widget.unwrap_or(Size::Medium);
            let (left, cut) = plugin_view::widget::fits(&run.nodes, size);
            left.into_iter().for_each(|why| add(&mut wrong, format!("the {} widget: {why}. Show less, such as the first ones with list.first{}", size.word(), if size == Size::Large { "." } else { ", or take a larger size." })));
            if let [one, ..] = cut.as_slice() {
                add(&mut notes, format!("the {} widget cuts {} titles short, such as {one:?}", size.word(), cut.len()));
            }
        }
        for n in &run.nodes {
            if let Node::Section { title, .. } = n && *title == plugin.name {
                add(&mut notes, format!("the section {title:?} has the plugin's own name, which is above it already. Leave its title out: section {{ ... }}"));
            }
        }
        // Each control alone, from the start.
        for (id, kind, value) in plugin_tree::events(&run.nodes) {
            let give = match kind {
                "switch" => Value::from(!value.as_bool().unwrap_or(false)),
                "choice" => other_option(&run.nodes, &id).unwrap_or(value),
                _ => value,
            };
            let data = Scratch::new(None)?;
            let tried = Run::start(&plugin, place, &data.0, false, Functions::RecordedFirst).and_then(|mut r| {
                let had = failures(&r.nodes);
                r.event(&id, &give)?;
                if let Some(why) = failures(&r.nodes).into_iter().find(|w| !had.contains(w)) {
                    return Err(format!("it shows a failure: {why}"));
                }
                // Text that isn't what it hopes for.
                if kind == "text_field" {
                    for odd in ["", "abc"] {
                        r.event(&id, &odd.into())?;
                    }
                }
                Ok(())
            });
            used += 1;
            // (The same for each item of a list is said once.)
            if let Err(why) = tried && !wrong.iter().any(|w| w.starts_with(&why)) {
                wrong.push(format!("{why} (after {kind} {id:?})"));
            }
        }
    }
    // What it shows is from what's recorded; here its programs run, as far as they can.
    let recorded: Value = std::fs::read_to_string(plugin.dir.join("test/run.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let has = |name: &str| recorded.as_object().into_iter().flatten().any(|(k, _)| k.split(' ').next() == Some(name));
    let (cant, can): (Vec<&String>, Vec<&String>) = program.program.functions.iter().filter(|(n, _)| has(n)).map(|(n, f)| (n, plugin_run::cant_run(&plugin.dir, n, f).is_some())).fold((Vec::new(), Vec::new()), |(mut cant, mut can), (n, no)| { if no { cant.push(n) } else { can.push(n) } (cant, can) });
    if !can.is_empty() {
        let place = if program.bar { Place::Panel } else if program.settings { Place::Settings } else { Place::Widget };
        let data = Scratch::new(None)?;
        match Run::start(&plugin, place, &data.0, false, Functions::RunFirst) {
            Ok(run) => failures(&run.nodes).into_iter().for_each(|why| add(&mut wrong, format!("with its programs run, it shows a failure: {why}"))),
            Err(why) => add(&mut wrong, format!("with its programs run: {why}")),
        }
    }
    if !cant.is_empty() {
        let (names, its, it) = (cant.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", "), if cant.len() == 1 { "its program" } else { "their programs" }, if cant.len() == 1 { "it" } else { "they" });
        notes.push(format!("{names} answered from test/run.json, so {its} never ran here. With a script in test/bin for each command, and test/home for the person's files, {it} would."));
    }
    match &package {
        Some(package) => unpublishable(package, &plugin).into_iter().for_each(|why| add(&mut wrong, why)),
        None => notes.push("this is a plugin without a package. To publish it, it needs one: nami plugin new makes a package with a plugin.".into()),
    }
    notes.iter().for_each(|n| println!("note: {n}"));
    if wrong.is_empty() {
        let controls = match used { 0 => String::new(), 1 => ", and its control works".into(), n => format!(", and its {n} controls work") };
        println!("{} runs where it shows{controls}. Next, look at it: nami plugin preview --screenshot out.png", plugin.name);
        return Ok(());
    }
    Err(wrong.join("\n"))
}

/// What it shows in place of something that failed: the words before Try Again.
fn failures(nodes: &[Node]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        match n {
            Node::Section { items, .. } => out.extend(failures(items)),
            Node::Button { label, .. } if label == "Try Again" => out.extend(nodes[..i].iter().rev().find_map(|n| match n { Node::Text { text, .. } => Some(text.clone()), _ => None })),
            _ => {}
        }
    }
    out
}

fn other_option(nodes: &[Node], id: &str) -> Option<Value> {
    nodes.iter().find_map(|n| match n {
        Node::Section { items, .. } => other_option(items, id),
        Node::Choice { id: i, options, picked, .. } if i == id => options.iter().find(|o| o.0 != *picked).map(|o| o.0.as_str().into()),
        _ => None,
    })
}

fn preview(args: &[String]) -> Result<(), String> {
    let (mut dir, mut shot, mut looks, mut place, mut events, mut state, mut live, mut json) = (".".to_string(), None, vec![false], None, Vec::new(), None, false, false);
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().cloned().ok_or(format!("{a} takes a value\n{USAGE}"));
        match a.as_str() {
            "--screenshot" => shot = Some(PathBuf::from(value()?)),
            "--light" => looks = vec![false],
            "--dark" => looks = vec![true],
            "--both" => looks = vec![false, true],
            "--json" => json = true,
            "--live" => live = true,
            "--event" => events.push(value()?),
            "--state" => state = Some(value().and_then(|f| std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}")))?),
            "--place" => place = Some(match value()?.as_str() {
                "bar" | "panel" => Place::Panel,
                "settings" => Place::Settings,
                "widget" => Place::Widget,
                other => return Err(format!("--place {other}: it's bar, widget or settings")),
            }),
            other if other.starts_with('-') => return Err(format!("no option {other}\n{USAGE}")),
            other => dir = other.to_string(),
        }
    }
    let (plugin, _) = read(Path::new(&dir))?;
    let program = plugin.program.clone().unwrap_or_default();
    let place = place.unwrap_or(if program.widget.is_some() { Place::Widget } else if program.bar { Place::Panel } else { Place::Settings });
    if place == Place::Panel && !program.bar || place == Place::Settings && !program.settings || place == Place::Widget && program.widget.is_none() {
        return Err("plugin.nami: places doesn't have that place".into());
    }
    let data = Scratch::new(state.as_deref())?;
    let mut run = Run::start(&plugin, place, &data.0, live, Functions::Recorded)?;
    let mut sent = Vec::new();
    for said in &events {
        let (id, value) = event_of(&run.nodes, said)?;
        run.event(&id, &value)?;
        sent.push((id, value));
    }
    if !json {
        if let Some(bar) = &run.bar {
            println!("bar: {}{}", if bar.icon.is_empty() { String::new() } else { format!("[{}] ", bar.icon) }, bar.shown(clock(&plugin, live)?));
        }
        let mut said = String::new();
        outline(&run.nodes, 0, &mut said);
        print!("{said}");
        run.did.iter().for_each(|d| println!("{d}"));
        if let Some(state) = data.state() {
            println!("state: {state}");
        }
    }
    let bar = run.bar.clone();
    drop(run);
    let mut pictures = serde_json::Map::new();
    for dark in looks.iter().copied().filter(|_| shot.is_some()) {
        let mut to = shot.clone().unwrap_or_default();
        let look = if dark { "dark" } else { "light" };
        if looks.len() > 1 {
            to.set_file_name(format!("{}-{look}.png", to.file_stem().unwrap_or_default().to_string_lossy()));
        }
        picture::draw(plugin.clone(), place, picture::What::Runs { data: Scratch::new(state.as_deref())?, live, events: sent.clone() }, bar.clone(), dark, &to)?;
        if !json {
            println!("{}", to.display());
        }
        pictures.insert(look.into(), to.display().to_string().into());
    }
    if json {
        println!("{}", described(&plugin, pictures.into()));
    }
    Ok(())
}

/// What the store says of it. `access.said` is what the person is asked to allow, a line each.
fn described(plugin: &Plugin, pictures: Value) -> Value {
    let p = plugin.program.clone().unwrap_or_default();
    let places: Vec<&str> = [(p.bar, "bar"), (p.widget.is_some(), "widget"), (p.settings, "settings")].into_iter().filter(|p| p.0).map(|p| p.1).collect();
    serde_json::json!({
        "id": plugin.id, "name": plugin.name, "about": plugin.about, "places": places, "size": p.widget.map(Size::word), "every": p.program.every,
        "access": {
            "hosts": p.access.network,
            "commands": p.access.commands.iter().map(|c| serde_json::json!({ "name": c, "can": plugin_files::command_can(c) })).collect::<Vec<_>>(),
            "files": p.access.files,
            "said": p.access.said(),
        },
        "pictures": pictures,
    })
}

/// The time it is in its trial.
fn clock(plugin: &Plugin, live: bool) -> Result<i64, String> {
    Ok(at(&plugin.dir, live)?.unwrap_or_else(now))
}

fn draw_sample(args: &[String]) -> Result<(), String> {
    let [tree, out, rest @ ..] = args else { return Err("nami-gui plugin draw <tree.json> <out.png> [--dark] [--settings]".into()) };
    let text = std::fs::read_to_string(tree).map_err(|e| format!("{tree}: {e}"))?;
    let nodes = plugin_tree::view(&serde_json::from_str(&text).map_err(|e| e.to_string())?)?;
    let name = Path::new(tree).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let has = |a: &str| rest.iter().any(|r| r == a);
    let plugin = Plugin { id: name.clone(), name: name[..1].to_uppercase() + &name[1..], about: String::new(), dir: PathBuf::new(), bar: None, widget: None, program: None, from: From::Own };
    let bar = BarLine { icon: "plug".into(), text: plugin.name.clone(), every: 60, until: None, failed: false };
    picture::draw(plugin, if has("--settings") { Place::Settings } else { Place::Panel }, picture::What::Sample(nodes), Some(bar), has("--dark"), Path::new(out))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(not(feature = "plugin-preview"))]
#[allow(dead_code)]
mod picture {
    use super::*;
    pub enum What {
        Runs { data: Scratch, live: bool, events: Vec<(String, Value)> },
        Sample(Vec<Node>),
    }
    pub fn draw(_: Plugin, _: Place, _: What, _: Option<BarLine>, _: bool, _: &Path) -> Result<(), String> {
        Err("This nami-gui is built without pictures (the plugin-preview feature).".into())
    }
}

/// Drawn by the same view as in the bar and Settings, in a window that's only a picture.
#[cfg(feature = "plugin-preview")]
mod picture {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::prelude::*;
    use gpui::{App, Entity, FontWeight, HeadlessAppContext, Pixels, Window, canvas, div, rgb, size};

    use super::*;
    use crate::look::{color, px, text};
    use crate::plugin_view::PluginView;

    const PANEL: f32 = 340.;
    const PAGE: f32 = 640.;
    /// Around a widget.
    const ROUND: f32 = 28.;

    struct Frame {
        view: Entity<PluginView>,
        bar: Option<BarLine>,
        place: Place,
        dark: bool,
        now: i64,
        /// How far down it goes, in the window's pixels.
        end: Rc<Cell<f32>>,
    }

    impl Render for Frame {
        fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let name = self.view.read(cx).plugin.name.clone();
            let end = self.end.clone();
            let measured = canvas(|_, _, _| {}, move |b: gpui::Bounds<Pixels>, _, _, _| end.set(f32::from(b.bottom()))).absolute().size_full();
            let base = div().size_full().font_family("Geist").text_size(px(text::BODY)).text_color(rgb(color::text()));
            if self.place == Place::Widget {
                // On the desktop's grey, as large as it is there.
                let size = self.view.read(cx).plugin.program.as_ref().and_then(|p| p.widget).unwrap_or(Size::Medium);
                let fill = crate::look::frosted(color::panel(), crate::look::Pane::Widget);
                return base.bg(rgb(if self.dark { 0x2b303b } else { 0xd5d8de })).child(div().relative().child(measured).p(px(ROUND)).child(crate::widget_faces::frame(size, fill).child(self.view.clone())));
            }
            if self.place == Place::Settings {
                let page = div().relative().child(measured).flex().flex_col().gap(px(14.)).p(px(24.)).child(div().text_size(px(text::TITLE)).font_weight(FontWeight::SEMIBOLD).child(name)).child(self.view.clone());
                return base.bg(rgb(color::grouped())).child(page);
            }
            // The bar's item and the panel under it, as plugin_panel.rs draws them, on a plain ground.
            let line = self.bar.clone().map(|b| div().flex().items_center().gap(px(6.)).h(px(24.)).px(px(8.)).when(!b.icon.is_empty(), |d| d.child(crate::icons::glyph(&b.icon, 15., color::text()))).child(b.shown(self.now)));
            let panel = div()
                .w(px(PANEL)).flex().flex_col().gap(px(8.)).p(px(10.))
                .rounded(px(crate::look::shape::CONTROLS)).border_1().border_color(color::hairline()).bg(rgb(color::controls_ground()))
                .child(div().flex().items_center().h(px(28.)).px(px(4.)).font_weight(FontWeight::SEMIBOLD).child(name))
                .child(self.view.clone());
            base.bg(rgb(color::controls_ground()))
                .child(div().relative().child(measured).flex().flex_col().items_center().gap(px(8.)).pb(px(24.))
                    .child(div().w_full().h(px(30.)).flex().items_center().justify_center().bg(rgb(color::panel())).children(line))
                    .child(panel))
        }
    }

    pub enum What {
        /// The plugin itself, after these events.
        Runs { data: Scratch, live: bool, events: Vec<(String, Value)> },
        Sample(Vec<Node>),
    }

    pub fn draw(plugin: Plugin, place: Place, what: What, bar: Option<BarLine>, dark: bool, to: &Path) -> Result<(), String> {
        color::DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
        let fonts = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Geist"));
        let mut cx = HeadlessAppContext::with_platform(fonts, Arc::new(crate::icons::Assets), gpui_platform::current_headless_renderer);
        cx.allow_parking();
        cx.update(|cx: &mut App| {
            crate::look::set_type();
            let fonts = [&include_bytes!("../../../nami/gui/fonts/Geist-Regular.ttf")[..], include_bytes!("../../../nami/gui/fonts/Geist-Medium.ttf"), include_bytes!("../../../nami/gui/fonts/Geist-SemiBold.ttf"), include_bytes!("../../../nami/gui/fonts/Geist-Bold.ttf"), include_bytes!("../../../nami/gui/fonts/GeistMono-Regular.otf")];
            cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect()).map_err(|e| e.to_string())
        })?;
        let end = Rc::new(Cell::new(0.));
        let wide = match place {
            Place::Settings => PAGE,
            Place::Widget => plugin.program.as_ref().and_then(|p| p.widget).unwrap_or(Size::Medium).pixels().0 + 2. * ROUND,
            _ => PANEL + 80.,
        };
        let now = match &what {
            What::Runs { live, .. } => super::clock(&plugin, *live)?,
            What::Sample(_) => super::now(),
        };
        let (view, events) = match &what {
            What::Runs { data, live, events } => {
                let trial = Trial { data: data.0.clone(), live: *live, at: super::at(&plugin.dir, *live)?, functions: Functions::Recorded };
                (cx.update(|cx| cx.new(|cx| PluginView::new(plugin, place, Some(trial), Vec::new(), cx))), events.as_slice())
            }
            What::Sample(nodes) => (cx.update(|cx| cx.new(|cx| PluginView::sample(plugin, nodes.clone(), cx))), &[][..]),
        };
        let shown = view.clone();
        let window = cx
            .open_window(size(px(wide), px(1600.)), |_, cx| {
                cx.new(|cx| {
                    cx.observe(&shown, |_, _, cx| cx.notify()).detach();
                    Frame { view: shown, bar, place, dark, now, end: end.clone() }
                })
            })
            .map_err(|e| e.to_string())?;
        // It runs in its own process: heard from as it speaks, not on this window's clock.
        let wait = |cx: &mut HeadlessAppContext, n: u64| -> Result<(), String> {
            let begun = Instant::now();
            loop {
                cx.run_until_parked();
                let ready = cx.update(|cx| {
                    let v = view.read(cx);
                    v.trouble().is_some() || !v.loading() && v.done >= n
                });
                if ready {
                    break;
                }
                if begun.elapsed() > Duration::from_secs(60) {
                    return Err("It didn't show anything in 60 seconds.".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(60));
            cx.run_until_parked();
            Ok(())
        };
        wait(&mut cx, 0)?;
        for (id, value) in events {
            let n = cx.update(|cx| view.update(cx, |v, cx| v.send(id, value.clone(), cx)));
            wait(&mut cx, n)?;
        }
        // What moves as it changes (a switch, a bar) is at its end.
        for _ in 0..8 {
            cx.advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| { window.refresh(); window.draw(cx).clear(cx) }).map_err(|e| e.to_string())?;
        }
        let picture = cx.capture_screenshot(window.into()).map_err(|e| format!("it couldn't be drawn: {e}"))?;
        let scale = picture.width() as f32 / wide / crate::look::scale();
        let tall = ((end.get() * scale) as u32).clamp(1, picture.height());
        let cut = image::imageops::crop_imm(&picture, 0, 0, picture.width(), tall).to_image();
        cut.save(to).map_err(|e| format!("{}: {e}", to.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_trees_are_views() {
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../namios/gui/testdata/plugins")).unwrap() {
            let f = f.unwrap().path();
            let nodes = plugin_tree::view(&serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap());
            assert!(nodes.is_ok_and(|n| !n.is_empty()), "{}", f.display());
        }
    }

    #[test]
    fn wording_that_isnt_namioss() {
        let bad = |at: &str, t: &str| wording(at, t).is_some();
        assert!(bad("text", "Done!") && bad("title", "Next Bus Departures") && bad("text", "Please wait") && bad("text", "Sun \u{2600}"));
        assert!(!bad("title", "Next departures") && !bad("title", "DNS over TLS") && !bad("row title", "University Hospital") && !bad("text", "4 °C"));
    }

    #[test]
    fn an_event_with_an_equals_sign_in_its_title() {
        let nodes = plugin_tree::view(&serde_json::json!([{"is": "switch", "id": "a=b", "title": "a=b", "on": false}])).unwrap();
        assert_eq!(event_of(&nodes, "a=b=true"), Ok(("a=b".into(), true.into())));
        assert!(event_of(&nodes, "c=true").unwrap_err().contains("a=b"));
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("nami-plugin-tool-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir.canonicalize().unwrap())
    }

    #[test]
    fn a_new_one_is_a_package_to_publish() {
        let dir = scratch("new");
        // In a repo with packages/, there; else here.
        assert_eq!(new_in(&dir.0, "Next departures", false).unwrap(), dir.0.join("next-departures"));
        std::fs::create_dir_all(dir.0.join("repo/.git")).unwrap();
        std::fs::create_dir_all(dir.0.join("repo/packages")).unwrap();
        std::fs::create_dir_all(dir.0.join("repo/a/b")).unwrap();
        let made = new_in(&dir.0.join("repo/a/b"), "Next departures", true).unwrap();
        assert_eq!(made, dir.0.join("repo/packages/next-departures"));
        assert!(new_in(&dir.0.join("repo"), "Next departures", false).unwrap_err().contains("is there already"));
        // The package's folder or the plugin's: the same plugin, by the package's name.
        for at in [made.clone(), made.join("plugin")] {
            let (plugin, package) = read(&at).unwrap();
            assert_eq!((plugin.id.as_str(), package.as_deref()), ("next-departures", Some(&*made)));
            assert_eq!(unpublishable(&made, &plugin), Vec::<String>::new());
        }
        assert!(folders(&dir.0).unwrap_err().contains("no plugin.nami here"));
    }

    #[test]
    fn what_a_published_one_cant_have() {
        let dir = scratch("publish");
        let made = new_in(&dir.0, "Net", false).unwrap();
        let write = |at: &str, text: &str| {
            std::fs::create_dir_all(made.join(at).parent().unwrap()).unwrap();
            std::fs::write(made.join(at), text).unwrap();
        };
        let wrong = || unpublishable(&made, &read(&made).unwrap().0).join("\n");
        write("plugin/functions/net/package.nami", "package net {\n\tfunctions {\n\t\tall {\n\t\t\trun \"./all\"\n\t\t\treturns list text\n\t\t}\n\t}\n}\n");
        write("plugin/functions/net/all", "#!/bin/sh\necho a\n");
        let plugin = |host: &str| write("plugin/plugin.nami", &format!("from std import fetch\nfrom ./functions import net\nplugin \"Net\" {{\nplaces {{\nsettings\n}}\ndata {{\nn fetch.json \"https://{host}/x\" number\nall net.all\n}}\nview {{\nrow \"N\" n\nfor a in all {{\nrow a\n}}\n}}\n}}\n"));
        plugin("api.example.com");
        assert!(wrong().contains("api.example.com is an example"), "{}", wrong());
        plugin("api.open-meteo.com");
        let said = wrong();
        assert!(said.contains("test/fetch.json has no answer of api.open-meteo.com") && said.contains("test/run.json has no answer of net.all") && said.contains("./all isn't executable"), "{said}");
        write("plugin/test/fetch.json", r#"{"https://api.open-meteo.com/x": 1}"#);
        write("plugin/test/run.json", r#"{"net.all": ["a"]}"#);
        std::fs::set_permissions(made.join("plugin/functions/net/all"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(wrong(), "");
        // A link, and a file that's too big.
        std::os::unix::fs::symlink("/etc", made.join("plugin/etc")).unwrap();
        write("plugin/test/big", &"x".repeat(1025 * 1024));
        let said = wrong();
        assert!(said.contains("plugin/etc is a link") && said.contains("plugin/test/big is 1025 KB. A file can be 1024 KB"), "{said}");
        // A package that puts it elsewhere.
        write("package.nami", &package_file("other", "Something else."));
        assert!(wrong().contains("package.nami doesn't install this plugin"));
    }

    #[test]
    fn what_the_store_is_told() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../namios/examples/plugins/dns"));
        let v = described(&read(&dir).unwrap().0, serde_json::json!({}));
        assert_eq!((&v["places"], &v["access"]["hosts"], &v["access"]["files"]), (&serde_json::json!(["settings"]), &serde_json::json!([]), &serde_json::json!(false)));
        assert_eq!(v["access"]["commands"], serde_json::json!([{ "name": "nmcli", "can": "it can change all network settings of this computer, and read saved Wi-Fi passwords." }]));
    }
}
