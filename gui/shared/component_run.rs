//! A component while it's shown: nami-component (namios/component) running its program, spoken to over two
//! pipes, stopped when it isn't shown. For the bar's line it's started, says it and ends.
//!
//! nami-component seals itself off before it's given a byte of the component (its seal.rs): the kernel
//! ends it if it opens a file, a socket or another program, and its memory has a hard limit. So
//! what it needs is done here for it, if its file says so: its program and its state are read
//! and kept, a package's function is run (`command`, in `component_box`), a host is asked (`fetch`).
//!
//! Nothing it sends is trusted: a line, lines a second, what's in one (`component_tree`) and how long
//! an answer takes have limits; over one it's stopped and the reason is shown in its place.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::component_files::Component;
use crate::component_tree::{self, BarLine, Node};

/// A line longer than this isn't read to its end.
const LINE: usize = 256 * 1024;
/// More than this many lines in a second, or this much on stderr, is a program out of hand.
const LINES_A_SECOND: usize = 200;
const STDERR: usize = 1024 * 1024;
const ANSWER: Duration = Duration::from_secs(10);
const COMMAND: Duration = Duration::from_secs(30);
const FETCH: Duration = Duration::from_secs(15);
const PRINTED: usize = 200 * 1024;
const FETCHED: u64 = 1024 * 1024;
pub const PICTURE: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Place {
    /// The bar's line: one run.
    Bar,
    /// The panel under it.
    Panel,
    Settings,
    /// Its results in Search, while that's open.
    Launcher,
    /// In place of namiOS's Dock.
    Dock,
    /// Anywhere on the screen.
    Screen,
    /// Beside the clock, until it has nothing more to show.
    Island,
    /// On the desktop, for as long as it's used; a single run says what it shows until the next.
    Widget,
    WidgetOnce,
    /// In Control Center, while that's open.
    Tile,
}

impl Place {
    fn stays(self) -> bool {
        !matches!(self, Place::Bar | Place::WidgetOnce)
    }

    fn word(self) -> &'static str {
        match self {
            Place::Bar => "bar",
            Place::Panel => "panel",
            Place::Settings => "settings",
            Place::Dock => "dock",
            Place::Screen => "screen",
            Place::Island => "island",
            Place::Launcher => "launcher",
            Place::Widget | Place::WidgetOnce => "widget",
            Place::Tile => "tile",
        }
    }
}

/// What a view is of.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Is {
    /// The number of the last event it knows of.
    pub done: u64,
    /// Something in it couldn't be had now.
    pub failed: bool,
    /// When an `at` of the component's comes.
    pub next: Option<i64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Heard {
    /// The answer of a view that was shown (`nami desktop show`).
    Reply(String),
    View(Vec<Node>, Is),
    Bar(BarLine),
    Island(Option<component_tree::IslandLine>),
    Notify(String, String),
    /// Stopped, or something it can't do.
    Wrong(String),
    /// For `check` and `preview`: what it did outside the sandbox.
    Did(String),
}

/// What a run uses instead of the person's own (`preview`, `check`).
#[derive(Clone, Default)]
pub struct Trial {
    /// Its data folder.
    pub data: PathBuf,
    /// Ask hosts for real where there's no recorded answer.
    pub live: bool,
    /// The time it is there, always the same, in UTC (test/now); None: the time now.
    pub at: Option<i64>,
    pub functions: Functions,
}

/// What a package's function answers with in a trial.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Functions {
    /// Only what's in test/run.json: no program of the component's is run (`preview`).
    #[default]
    Recorded,
    /// That, else its program in the sandbox, with test/bin's in place of the computer's commands.
    RecordedFirst,
    /// Its program, where it can run so.
    RunFirst,
}

type Tell = Arc<dyn Fn(Heard) + Send + Sync>;

struct Shared {
    stdin: Mutex<Option<std::process::ChildStdin>>,
    /// Since when an answer is waited for; not while it waits for one of ours.
    asked: Mutex<Option<Instant>>,
    /// Told when `asked` starts, or at the end: what waits for a late answer sleeps until then.
    asks: std::sync::Condvar,
    /// The functions that watch, by name, for as long as it runs.
    watched: Mutex<std::collections::HashMap<String, Arc<Watched>>>,
    ours: std::sync::atomic::AtomicUsize,
    ended: AtomicBool,
    child: Mutex<Child>,
    pid: u32,
    /// Its folder, for its state.
    data: PathBuf,
    /// The panel it draws.
    panel: String,
    tell: Tell,
}

impl Shared {
    /// Stopped by us, saying why (once).
    fn stop(&self, why: Option<String>) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
        }
        self.over();
        if let Some(why) = why {
            (self.tell)(Heard::Wrong(why));
        }
    }

    /// It has ended, however it did: what ran for it ends too.
    fn over(&self) {
        // (Under its lock, so that one about to sleep hears it.)
        drop(self.asked.lock());
        self.asks.notify_all();
        for (_, w) in self.watched.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default() {
            w.stop();
        }
    }

    /// An answer is waited for from now, if one wasn't already.
    fn asks(&self) {
        if let Ok(mut asked) = self.asked.lock() {
            asked.get_or_insert_with(Instant::now);
        }
        self.asks.notify_all();
    }

    fn write(&self, line: &Value) {
        if let Ok(mut stdin) = self.stdin.lock() {
            if let Some(s) = stdin.as_mut() {
                // (Non-blocking: a program that doesn't read can't hold us.)
                if s.write_all(format!("{line}\n").as_bytes()).is_err() {
                    *stdin = None;
                }
            }
        }
    }
}

/// A component that's running. Dropped, it's stopped.
pub struct Running {
    shared: Arc<Shared>,
    sent: u64,
}

impl Running {
    /// What a person did; its number, which the view that knows of it has.
    pub fn event(&mut self, id: &str, value: &Value) -> u64 {
        self.sent += 1;
        // Whole numbers without ".0", as a person writes them.
        let value = match value.as_f64() {
            Some(f) if value.is_f64() && f.fract() == 0. && f.abs() < 9e15 => json!(f as i64),
            _ => value.clone(),
        };
        self.shared.asks();
        self.shared.write(&json!({"event": id, "value": value, "n": self.sent}));
        self.sent
    }

    /// What's typed in Search; the number its answer has.
    pub fn query(&mut self, text: &str) -> u64 {
        self.sent += 1;
        self.shared.asks();
        self.shared.write(&json!({ "query": text, "n": self.sent }));
        self.sent
    }

    /// New values for its state, from the command that shows it.
    pub fn set(&mut self, values: &Value) {
        self.sent += 1;
        self.shared.asks();
        self.shared.write(&json!({ "set": values, "n": self.sent }));
    }

    /// What it shows may have changed: it asks its package again.
    pub fn again(&self) {
        self.shared.write(&json!({ "again": true }));
    }

    /// The number of the last event.
    pub fn sent(&self) -> u64 {
        self.sent
    }

    pub fn ended(&self) -> bool {
        self.shared.ended.load(Ordering::SeqCst)
    }

    /// Of the outermost process, for measuring.
    pub fn pid(&self) -> u32 {
        self.shared.pid
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shared.stop(None);
    }
}

/// On its standard input: an argument has a limit, and shows in the list of processes.
fn copy(text: String) {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return };
    std::thread::spawn(move || {
        if let Some(mut to) = child.stdin.take() {
            let _ = std::io::Write::write_all(&mut to, text.as_bytes());
        }
        let _ = child.wait();
    });
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn data_folder(id: &str) -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".local/share"));
    moved(data.join("nami/component-data"), "plugin-data").join(id)
}

/// `folder`, with what was in it under its name before 0.52.
pub fn moved(folder: PathBuf, before: &str) -> PathBuf {
    let old = folder.with_file_name(before);
    if !folder.exists() && old.is_dir() {
        let _ = std::fs::rename(old, &folder);
    }
    folder
}

pub fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).chain(["/run/current-system/sw/bin".into(), "/run/wrappers/bin".into()]).map(|d| d.join(program)).find(|f| std::fs::metadata(f).is_ok_and(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0))
}

/// Beside this program, else as installed.
fn helper() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(built) = std::env::current_exe().ok().and_then(|e| e.ancestors().skip(1).flat_map(|d| [d.join("nami-component"), d.join("release/nami-component")]).find(|f| f.is_file())) {
        return Some(built);
    }
    std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("nami-component"))).filter(|f| f.is_file()).or_else(|| which("nami-component"))
}

static TWELVE: AtomicBool = AtomicBool::new(false);
static ALL: Mutex<Vec<std::sync::Weak<Shared>>> = Mutex::new(Vec::new());

/// Whether a clock has 12 hours: as `namios.bar.clock` says, or else as the language has it.
pub fn twelve(clock: Option<&str>) -> bool {
    match clock {
        Some("12") => true,
        Some("24") => false,
        // SAFETY: a string of the C library's, read at once.
        _ => unsafe {
            let format = libc::nl_langinfo(libc::T_FMT);
            !format.is_null() && std::ffi::CStr::from_ptr(format).to_str().is_ok_and(|f| ["%r", "%I", "%l", "%p"].iter().any(|p| f.contains(p)))
        },
    }
}

/// Components write times as the bar does, those that run too.
pub fn follow_clock(clock: Option<&str>) {
    let to = twelve(clock);
    if TWELVE.swap(to, Ordering::SeqCst) == to {
        return;
    }
    for s in ALL.lock().map(|all| all.iter().filter_map(std::sync::Weak::upgrade).collect::<Vec<_>>()).unwrap_or_default() {
        s.write(&json!({ "twelve": to }));
    }
}

/// Starts it; what it says goes to `tell`, from another thread, never faster than its limits.
/// `given`: values of lines in data, instead of those kept (what's shared with it).
pub fn start(component: &Component, place: Place, trial: Option<Trial>, given: &[(String, String)], tell: Tell) -> Result<Running, String> {
    let Some(program) = component.program.clone() else { return Err("it has no view".into()) };
    let data = trial.as_ref().map_or_else(|| data_folder(&component.id), |t| t.data.clone());
    let mut state: Value = std::fs::read_to_string(data.join("state.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if !given.is_empty() && !state.is_object() {
        state = json!({});
    }
    for (name, value) in given {
        state[name] = value.as_str().into();
    }
    let mut c = Command::new(helper().ok_or("nami-component isn't installed, and components run only in it")?);
    c.env_clear();
    if trial.as_ref().is_some_and(|t| t.at.is_some()) {
        c.env("TZ", "UTC0");
    }
    let mut child = c.current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("it couldn't be started: {e}"))?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    if let Some(s) = &stdin {
        use std::os::fd::AsRawFd;
        // SAFETY: our end of its pipe.
        unsafe { libc::fcntl(s.as_raw_fd(), libc::F_SETFL, libc::fcntl(s.as_raw_fd(), libc::F_GETFL) | libc::O_NONBLOCK) };
    }
    let shared = Arc::new(Shared { stdin: Mutex::new(stdin), asked: Mutex::new(Some(Instant::now())), asks: Default::default(), watched: Default::default(), ours: Default::default(), ended: AtomicBool::new(false), pid: child.id(), child: Mutex::new(child), data, panel: if place == Place::Screen { program.program.screen_at.panel.clone() } else { String::new() }, tell });
    let start = json!({ "place": place.word(), "stay": place.stays() || place == Place::Bar && program.program.watches(), "program": program.program, "state": state, "at": trial.as_ref().and_then(|t| t.at), "twelve": trial.as_ref().is_none_or(|t| t.at.is_none()) && TWELVE.load(Ordering::SeqCst) });
    if let Ok(mut all) = ALL.lock() {
        all.retain(|s| s.strong_count() > 0);
        all.push(Arc::downgrade(&shared));
    }
    let words = Arc::new(Mutex::new(Vec::<u8>::new()));
    let said_err = {
        let (shared, words) = (shared.clone(), words.clone());
        small_thread(move || read_stderr(stderr, &shared, &words))
    };
    {
        let (shared, may) = (shared.clone(), Arc::new(May { dir: component.dir.clone(), hosts: program.access.network, functions: program.program.functions, trial }));
        small_thread(move || {
            // From here, as it may be more than its pipe holds.
            shared.write_all(&start);
            let any = read_stdout(stdout, &shared, &may);
            watch_end(&shared, any, place, said_err, &words);
        });
    }
    {
        // Asleep while nothing is waited for: a bar item runs all day.
        let shared = shared.clone();
        small_thread(move || {
            let Ok(mut asked) = shared.asked.lock() else { return };
            while !shared.ended.load(Ordering::SeqCst) {
                let left = asked.map(|at| (at + ANSWER).saturating_duration_since(Instant::now()));
                if left.is_some_and(|l| l.is_zero()) && shared.ours.load(Ordering::SeqCst) == 0 {
                    drop(asked);
                    return shared.stop(Some(format!("It didn't answer in {} seconds.", ANSWER.as_secs())));
                }
                asked = match left {
                    Some(left) => match shared.asks.wait_timeout(asked, left.max(Duration::from_millis(500))) {
                        Ok((a, _)) => a,
                        Err(_) => return,
                    },
                    None => match shared.asks.wait(asked) {
                        Ok(a) => a,
                        Err(_) => return,
                    },
                };
            }
        });
    }
    Ok(Running { shared, sent: 0 })
}

/// With a small stack: a component's threads are only pipes.
fn small_thread(work: impl FnOnce() + Send + 'static) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name("component".into()).stack_size(256 * 1024).spawn(work).ok()
}

fn read_stderr(from: Option<std::process::ChildStderr>, shared: &Shared, words: &Mutex<Vec<u8>>) {
    let Some(mut from) = from else { return };
    let (mut buf, mut all) = ([0u8; 4096], 0);
    while let Ok(n) = from.read(&mut buf) {
        if n == 0 {
            return;
        }
        all += n;
        if let Ok(mut w) = words.lock() {
            w.extend_from_slice(&buf[..n]);
            let over = w.len().saturating_sub(4096);
            w.drain(..over);
        }
        if all > STDERR {
            return shared.stop(Some("It printed more than 1 MB of messages.".into()));
        }
    }
}

/// Its lines, each checked. Whether any was good.
fn read_stdout(from: Option<std::process::ChildStdout>, shared: &Arc<Shared>, may: &Arc<May>) -> bool {
    let Some(mut from) = from else { return false };
    let (mut buf, mut line, mut any) = ([0u8; 16384], Vec::new(), false);
    let mut lately: VecDeque<Instant> = VecDeque::new();
    while let Ok(n) = from.read(&mut buf) {
        if n == 0 || shared.ended.load(Ordering::SeqCst) {
            break;
        }
        for part in buf[..n].split_inclusive(|b| *b == b'\n') {
            line.extend_from_slice(part);
            if line.len() > LINE {
                shared.stop(Some(format!("It sent more than {} KB in one line.", LINE / 1024)));
                return any;
            }
            if !line.ends_with(b"\n") {
                continue;
            }
            let now = Instant::now();
            lately.retain(|at| now.duration_since(*at) < Duration::from_secs(1));
            lately.push_back(now);
            if lately.len() > LINES_A_SECOND {
                shared.stop(Some(format!("It sent more than {LINES_A_SECOND} lines in a second.")));
                return any;
            }
            let said = std::mem::take(&mut line);
            if let Err(why) = one_line(&said, shared, may) {
                shared.stop(Some(why));
                return any;
            }
            any = true;
        }
    }
    any
}

fn one_line(line: &[u8], shared: &Arc<Shared>, may: &Arc<May>) -> Result<(), String> {
    let said: Value = serde_json::from_slice(line).map_err(|e| format!("It sent a line that isn't JSON: {} ({e})", String::from_utf8_lossy(line).trim().chars().take(60).collect::<String>()))?;
    let Some((what, v)) = said.as_object().and_then(|m| m.iter().find(|(k, _)| !["done", "failed", "next"].contains(&k.as_str()))) else { return Err("It sent a line with nothing in it.".into()) };
    let done = said["done"].as_u64().unwrap_or(0);
    let answered = || {
        if let Ok(mut asked) = shared.asked.lock() {
            *asked = None;
        }
    };
    match what.as_str() {
        "view" => {
            answered();
            (shared.tell)(Heard::View(component_tree::view(v)?, Is { done, failed: said["failed"] == true, next: said["next"].as_i64() }));
        }
        "bar" => {
            answered();
            (shared.tell)(Heard::Bar(component_tree::bar(v)?));
        }
        "island" => {
            answered();
            (shared.tell)(Heard::Island(component_tree::island(v)?));
        }
        "wrong" => return Err(v.as_str().unwrap_or("").chars().take(600).collect()),
        "state" => {
            // Whole or not at all: a file half written would lose it.
            let part = shared.data.join(format!("state.json.{}", shared.pid));
            let kept = std::fs::create_dir_all(&shared.data).and_then(|()| std::fs::write(&part, v.to_string())).and_then(|()| std::fs::rename(&part, shared.data.join("state.json")));
            if let Err(e) = kept {
                eprintln!("nami: a component's state in {} couldn't be kept: {e}", shared.data.display());
            }
        }
        // Of a press (the checker lets nothing else do these).
        "open" => {
            let url = v.as_str().unwrap_or("");
            if !url.starts_with("https://") || url.contains(char::is_whitespace) || url.contains(char::is_control) {
                (shared.tell)(Heard::Notify("Page Not Opened".into(), "Its address isn't an https:// one.".into()));
            } else if may.trial.is_some() {
                (shared.tell)(Heard::Did(format!("open: {url}")));
            } else {
                crate::bounded::go(std::process::Command::new("xdg-open").arg(url));
            }
        }
        "reply" => {
            let text: String = v.as_str().unwrap_or("").chars().take(100_000).collect();
            (shared.tell)(if may.trial.is_some() { Heard::Did(format!("answer: {text}")) } else { Heard::Reply(text) });
        }
        "copy" => {
            let text: String = v.as_str().unwrap_or("").chars().take(100_000).collect();
            if may.trial.is_some() {
                (shared.tell)(Heard::Did(format!("copy: {text}")));
            } else {
                copy(text);
            }
        }
        "notify" => (shared.tell)(Heard::Notify(v["title"].as_str().unwrap_or("").chars().take(100).collect(), v["text"].as_str().unwrap_or("").chars().take(300).collect())),
        "command" | "fetch" => {
            // One at a time is enough; a few are let through.
            if shared.ours.fetch_add(1, Ordering::SeqCst) >= 4 {
                return Err("It asked for more than 4 commands or requests at once.".into());
            }
            let (shared, v, may, fetch) = (shared.clone(), v.clone(), may.clone(), what == "fetch");
            small_thread(move || {
                let said = if fetch { fetched(&v, &may, &shared.tell) } else { commanded(&v, &may, &shared) };
                let mut said = said.unwrap_or_else(|why| why);
                said["answer"] = v["id"].clone();
                if let Ok(mut asked) = shared.asked.lock() {
                    *asked = asked.map(|_| Instant::now());
                }
                shared.ours.fetch_sub(1, Ordering::SeqCst);
                shared.write_all(&said);
            });
        }
        other => return Err(format!("It sent {other:?}, which namiOS doesn't know.")),
    }
    Ok(())
}

impl Shared {
    /// An answer can be larger than the pipe: written in parts, for as long as it reads.
    fn write_all(&self, line: &Value) {
        let text = format!("{line}\n");
        let (mut rest, begun) = (text.as_bytes(), Instant::now());
        let Ok(mut stdin) = self.stdin.lock() else { return };
        while !rest.is_empty() && begun.elapsed() < ANSWER && !self.ended.load(Ordering::SeqCst) {
            let Some(s) = stdin.as_mut() else { return };
            match s.write(rest) {
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(2)),
                Err(_) => return,
            }
        }
    }
}

fn refused(why: String) -> Value {
    json!({ "refused": why })
}

/// What it may ask for, from its file and never from what it sends.
struct May {
    dir: PathBuf,
    hosts: Vec<String>,
    functions: std::collections::BTreeMap<String, crate::lang::component::program::Function>,
    trial: Option<Trial>,
}

impl crate::component_desktop::Told for Shared {
    fn told(&self, function: &str) -> bool {
        let there = !self.ended.load(Ordering::SeqCst);
        if there {
            self.write(&json!({ "again": function }));
        }
        there
    }

    fn panel(&self) -> &str {
        &self.panel
    }
}

/// One of the desktop's own: a value or an action, with no program run for it.
fn desktops(name: &str, args: &[String], function: &crate::lang::component::program::Function, may: &May, shared: &Arc<Shared>) -> Result<Value, Value> {
    use crate::component_desktop as desktop;
    let said = |out: String| Ok(json!({ "code": 0, "out": out, "err": "" }));
    let Some(what) = crate::lang::component::program::desktop_function(&function.desktop) else { return Err(refused(format!("The desktop has no {}.", function.desktop))) };
    if may.trial.is_some() {
        (shared.tell)(Heard::Did(format!("desktop: {}", what.name)));
        return Ok(recorded_run(&may.dir, name, &[])?.unwrap_or_else(|| json!({ "code": 0, "out": what.example, "err": "" })));
    }
    let none = || json!({ "problem": format!("{name} is only known on namiOS's desktop.") });
    if what.gives.is_none() {
        return if desktop::act(what.name, args) { said(String::new()) } else { Err(none()) };
    }
    let by: std::sync::Weak<dyn desktop::Told> = Arc::downgrade(&(shared.clone() as Arc<dyn desktop::Told>));
    match desktop::value(what.name, name, by) {
        // (No battery: none, not a failure.)
        Some(v) if v.is_empty() && what.optional => Ok(json!({ "code": 0, "none": true })),
        Some(v) => said(v),
        None => Err(none()),
    }
}

fn commanded(v: &Value, may: &May, shared: &Arc<Shared>) -> Result<Value, Value> {
    let name = v["function"].as_str().unwrap_or("");
    let args: Vec<String> = v["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
    let Some(function) = may.functions.get(name).filter(|f| f.takes.len() == args.len()) else { return Err(refused(format!("It has no function {name}."))) };
    if !function.desktop.is_empty() {
        return desktops(name, &args, function, may, shared);
    }
    if args.iter().any(|a| a.contains('\0')) {
        return Err(refused(format!("{name}: a value has a zero byte in it")));
    }
    let problem = |why: String| json!({ "problem": why });
    let (stand_ins, trial_home) = (may.dir.join("test/bin"), may.dir.join("test/home"));
    if let Some(trial) = &may.trial {
        (shared.tell)(Heard::Did(format!("run: {name} {}", args.join(" ")).trim_end().to_string()));
        // Nothing of the computer's is touched in a trial.
        let cant = cant_run(&may.dir, name, function);
        if trial.functions != Functions::RunFirst || cant.is_some() {
            if let Some(said) = recorded_run(&may.dir, name, &args)? {
                return Ok(said);
            }
            if trial.functions == Functions::Recorded {
                // (One that gives nothing has nothing to record.)
                return if function.returns.is_none() { Ok(json!({ "code": 0, "out": "", "err": "" })) } else { Err(refused(format!("There's no recorded answer of {name}, and a preview runs none of the component's programs. Put what it prints in test/run.json: {{\"{name}\": \"...\"}}."))) };
            }
        }
        if let Some(why) = cant {
            return Err(refused(why));
        }
    }
    let own = home();
    let home = if may.trial.is_some() && trial_home.is_dir() { &trial_home } else { &own };
    let asked = crate::component_box::Asked { component: &may.dir, data: &shared.data.join("files"), function, args: &args, stand_ins: may.trial.is_some().then_some(&*stand_ins), home, bus: None };
    if function.watch {
        return watched(name, || crate::component_box::command(&asked), shared).map_err(problem);
    }
    let mut c = crate::component_box::command(&asked).map_err(problem)?;
    let Some(out) = crate::bounded::output(&mut c.command, COMMAND) else { return Err(problem(format!("{name} didn't end in {} seconds.", COMMAND.as_secs()))) };
    let text = |b: &[u8], most: usize| String::from_utf8_lossy(&b[..b.len().min(most)]).into_owned();
    if out.stdout.len() > PRINTED {
        return Err(problem(format!("{name} printed more than {} KB.", PRINTED / 1024)));
    }
    Ok(json!({ "code": out.status.code().unwrap_or(-1), "out": text(&out.stdout, PRINTED), "err": text(&out.stderr, 4096) }))
}

/// `https://host[:port]/...` as its scheme and host.
/// A function that watches: its program, and what it said last.
struct Watched {
    said: Mutex<Watching>,
    news: std::sync::Condvar,
}

#[derive(Default)]
struct Watching {
    line: Option<String>,
    /// Its process group, while it runs.
    pid: Option<i32>,
    /// It has ended or was stopped; with why, if it said so before its first line.
    over: Option<String>,
}

impl Watched {
    fn stop(&self) {
        if let Ok(mut said) = self.said.lock() {
            said.over.get_or_insert_default();
            // SAFETY: its own group, not yet waited for: `pid` is taken before that.
            if let Some(pid) = said.pid.take() {
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
        }
        self.news.notify_all();
    }

    fn over(&self, why: String) {
        if let Ok(mut said) = self.said.lock() {
            said.over.get_or_insert(why);
        }
        self.news.notify_all();
    }
}

/// What a function that watches said last; the first time, its program is started. It runs until
/// the component ends. One that has ended by itself is started again the next time it's asked.
fn watched(name: &str, ready: impl FnOnce() -> Result<crate::component_box::Ready, String>, shared: &Arc<Shared>) -> Result<Value, String> {
    let watched = {
        let Ok(mut all) = shared.watched.lock() else { return Err(format!("{name} can't be started.")) };
        match all.get(name).filter(|w| w.said.lock().is_ok_and(|s| s.over.is_none())) {
            Some(w) => w.clone(),
            None => {
                let ready = ready()?;
                let new = Arc::new(Watched { said: Default::default(), news: Default::default() });
                all.insert(name.to_string(), new.clone());
                let (w, shared, name) = (new.clone(), Arc::downgrade(shared), name.to_string());
                // (Started from the thread that reads it: bwrap ends with the thread that started it.)
                small_thread(move || watch(&w, ready, &shared, &name));
                new
            }
        }
    };
    if shared.ended.load(Ordering::SeqCst) {
        watched.stop();
    }
    let Ok(said) = watched.said.lock() else { return Err(format!("{name} can't be read.")) };
    let Ok((said, _)) = watched.news.wait_timeout_while(said, COMMAND, |s| s.line.is_none() && s.over.is_none()) else { return Err(format!("{name} can't be read.")) };
    match (&said.line, &said.over) {
        (Some(line), _) => Ok(json!({ "code": 0, "out": line, "err": "" })),
        (None, Some(why)) => Ok(json!({ "code": 1, "out": "", "err": why })),
        (None, None) => {
            drop(said);
            watched.stop();
            Err(format!("{name} said nothing in {} seconds.", COMMAND.as_secs()))
        }
    }
}

/// How often a component is told of something new at most; of what came in between, the last counts.
const NEWS: Duration = Duration::from_millis(100);

/// Reads a program that watches, a line for each change, until it ends or is stopped.
fn watch(watched: &Watched, mut ready: crate::component_box::Ready, shared: &std::sync::Weak<Shared>, name: &str) {
    use std::os::unix::process::CommandExt;
    let mut child = match ready.command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn() {
        Ok(c) => c,
        Err(e) => return watched.over(format!("{name} couldn't be started: {e}")),
    };
    let stopped = watched.said.lock().is_ok_and(|mut s| {
        s.pid = Some(child.id() as i32);
        s.over.is_some()
    });
    if stopped {
        watched.stop();
    }
    // The end of what it says went wrong, read as it comes: a full pipe would hold it.
    let words = Arc::new(Mutex::new(Vec::<u8>::new()));
    let reads = child.stderr.take().and_then(|mut from| {
        let words = words.clone();
        small_thread(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                if let Ok(mut w) = words.lock() {
                    w.extend_from_slice(&buf[..n]);
                    let over = w.len().saturating_sub(4096);
                    w.drain(..over);
                }
            }
        })
    });
    let (mut buf, mut had) = (vec![0u8; 16384], Vec::new());
    if let Some(mut from) = child.stdout.take() {
        while let Ok(n @ 1..) = from.read(&mut buf) {
            had.extend_from_slice(&buf[..n]);
            if had.len() > PRINTED {
                watched.over(format!("{name} printed more than {} KB in one line.", PRINTED / 1024));
                break;
            }
            // Of several lines the last whole one.
            let Some(end) = had.iter().rposition(|b| *b == b'\n') else { continue };
            let from_here = had[..end].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            let line = String::from_utf8_lossy(&had[from_here..end]).into_owned();
            had.drain(..=end);
            let (first, new) = match watched.said.lock() {
                Ok(mut s) => {
                    let (first, new) = (s.line.is_none(), s.line.as_ref() != Some(&line));
                    s.line = Some(line);
                    (first, new)
                }
                Err(_) => break,
            };
            watched.news.notify_all();
            if new && !first {
                let Some(shared) = shared.upgrade() else { break };
                shared.write(&json!({ "again": name }));
                drop(shared);
                std::thread::sleep(NEWS);
            }
        }
    }
    // Its group, before it's waited for and its number is free.
    if let Ok(mut s) = watched.said.lock() {
        if let Some(pid) = s.pid.take() {
            // SAFETY: as in `stop`.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
    let _ = child.wait();
    if let Some(r) = reads {
        let _ = r.join();
    }
    watched.over(words.lock().map(|w| String::from_utf8_lossy(&w).trim().to_string()).unwrap_or_default());
}

fn host_of(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty() && !host.contains(['@', '\\', ' '])).then_some((scheme, host))
}

/// A host on this computer or its own network, which a name in the public DNS mustn't lead to.
fn is_near(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]),
        std::net::IpAddr::V6(a) => a.to_ipv4_mapped().is_some_and(|v4| is_near(v4.into())) || a.is_loopback() || a.is_unspecified() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// localhost, an address, or a name with no dot or .local: said to be near, so it may be.
fn said_near(name: &str) -> bool {
    !name.contains('.') || name.ends_with(".local") || name.ends_with(".lan") || name.parse::<std::net::IpAddr>().is_ok()
}

fn fetched(v: &Value, may: &May, tell: &Tell) -> Result<Value, Value> {
    let trial = &may.trial;
    let url = v["url"].as_str().unwrap_or("").to_string();
    if trial.is_some() {
        tell(Heard::Did(format!("fetch: {url}")));
    }
    let instead = |url: &str, host: &str| {
        if trial.is_none() {
            return Ok(None);
        }
        if let Some(found) = recorded(&may.dir, url)? {
            return Ok(Some(found));
        }
        if !trial.as_ref().is_some_and(|t| t.live) {
            return Err(refused(format!("fetch({url:?}): there's no recorded answer for it. Put one in test/fetch.json, {{\"{url}\": <what it answers>}} (the start of a URL is enough), or preview with --live to ask {host}.")));
        }
        Ok(None)
    };
    match asked(url, &may.hosts, "application/json, */*", FETCHED, &instead)? {
        Got::Instead(v) => Ok(v),
        Got::Answer(status, body) => Ok(json!({ "status": status, "body": String::from_utf8_lossy(&body) })),
    }
}

/// The bytes of a picture at an address, under the same rules as what a component fetches.
pub fn picture(url: &str, hosts: &[String]) -> Result<Vec<u8>, String> {
    match asked(url.into(), hosts, "image/png, image/jpeg, image/webp", PICTURE, &|_, _| Ok(None)) {
        Ok(Got::Answer(_, body)) => Ok(body),
        Ok(Got::Instead(_)) => Err("it has no picture".into()),
        Err(e) => Err(e.as_object().and_then(|o| o.values().next()).and_then(Value::as_str).unwrap_or("it can't be had").to_string()),
    }
}

enum Got {
    /// What a trial has recorded.
    Instead(Value),
    Answer(u16, Vec<u8>),
}

fn asked(mut url: String, hosts: &[String], accept: &str, most: u64, instead: &dyn Fn(&str, &str) -> Result<Option<Value>, Value>) -> Result<Got, Value> {
    // One for all of them: each new one reads the certificates again. No connection is kept.
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let agent = AGENT.get_or_init(|| ureq::Agent::config_builder().proxy(None).max_redirects(0).max_idle_connections(0).http_status_as_error(false).timeout_global(Some(FETCH)).user_agent("nami-component").build().new_agent());
    for _ in 0..4 {
        let Some((scheme, host)) = host_of(&url) else { return Err(refused(format!("fetch({url:?}): it isn't a URL such as https://api.example.com/path"))) };
        if !hosts.iter().any(|h| h == host) {
            return Err(refused(format!("fetch: {host} isn't a host its file names.")));
        }
        let name = host.split(':').next().unwrap_or(host).to_string();
        if scheme != "https" && !(scheme == "http" && said_near(&name)) {
            return Err(refused(format!("fetch({url:?}): use https://")));
        }
        if let Some(found) = instead(&url, host)? {
            return Ok(Got::Instead(found));
        }
        let problem = |why: String| json!({ "problem": why });
        // Asked of its address only: a public name that leads into this network isn't followed.
        if !said_near(&name) {
            let port = if scheme == "http" { 80 } else { 443 };
            let addresses = std::net::ToSocketAddrs::to_socket_addrs(&(name.as_str(), port)).map_err(|_| problem(format!("{host} can't be reached.")))?;
            if addresses.into_iter().any(|a| is_near(a.ip())) {
                return Err(problem(format!("{host} leads to an address in this network, so it isn't asked.")));
            }
        }
        let request = ureq::http::Request::builder().method("GET").uri(url.as_str()).header("accept", accept).body(String::new()).map_err(|e| refused(format!("fetch({url:?}): {e}")))?;
        let answer = agent.run(request).map_err(|e| problem(if matches!(e, ureq::Error::Timeout(_)) { format!("{host} didn't answer in {} seconds.", FETCH.as_secs()) } else { format!("{host} can't be reached.") }))?;
        let status = answer.status().as_u16();
        if (300..400).contains(&status) {
            let to = answer.headers().get("location").and_then(|l| l.to_str().ok()).unwrap_or("");
            url = if to.starts_with('/') { format!("{scheme}://{host}{to}") } else { to.to_string() };
            continue;
        }
        if status >= 400 {
            return Err(problem(format!("{host} answered with error {status}.")));
        }
        let mut body = Vec::new();
        std::io::Read::take(answer.into_body().into_reader(), most + 1).read_to_end(&mut body).map_err(|_| problem(format!("{host} stopped answering.")))?;
        if body.len() as u64 > most {
            return Err(problem(format!("{host} answered with more than {} MB.", most / 1024 / 1024)));
        }
        return Ok(Got::Answer(status, body));
    }
    Err(json!({ "problem": "It was sent on to another address too many times." }))
}

/// Why a trial can't run a function's program: it has nothing to stand in for the computer's.
pub fn cant_run(dir: &Path, name: &str, function: &crate::lang::component::program::Function) -> Option<String> {
    let or = format!("or what {name} prints in test/run.json: {{\"{name}\": \"...\"}}.");
    if let Some(c) = function.commands.iter().find(|c| !crate::component_box::reaches(c).is_empty() && !dir.join("test/bin").join(c).is_file()) {
        return Some(format!("{name} runs {c}, which reaches this computer. Put a script that stands in for it in test/bin/{c}, {or}"));
    }
    (!function.files.is_empty() && !dir.join("test/home").is_dir()).then(|| format!("{name} reads a folder of the person's. Put an example of one in test/home, which is ~ here, {or}"))
}

/// The most a file of test data can be.
pub const TEST_FILE: u64 = 1024 * 1024;

/// A file in the component's test folder; not one that leads out of it.
fn test_file(dir: &Path, name: &str) -> Option<String> {
    let file = std::fs::canonicalize(dir.join("test").join(name)).ok()?;
    let ours = file.starts_with(std::fs::canonicalize(dir).ok()?) && std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= TEST_FILE);
    if ours { std::fs::read_to_string(file).ok() } else { None }
}

/// What a function prints, by its name in test/run.json, or by its name and what it's given
/// (`"networks.encrypt a true"`): text as it prints it, or a list or block by its shape. A failure is
/// `{"code": 1, "err": "..."}`.
fn recorded_run(dir: &Path, name: &str, args: &[String]) -> Result<Option<Value>, Value> {
    let Some(text) = test_file(dir, "run.json") else { return Ok(None) };
    let all: Value = serde_json::from_str(&text).map_err(|e| refused(format!("test/run.json isn't JSON: {e}")))?;
    let Some(one) = all.get(format!("{name} {}", args.join(" "))).or_else(|| all.get(name)) else { return Ok(None) };
    Ok(Some(match one {
        Value::String(out) => json!({ "code": 0, "out": out, "err": "" }),
        Value::Object(o) if o.contains_key("code") => json!({ "code": o["code"], "out": "", "err": o.get("err").and_then(Value::as_str).unwrap_or("") }),
        other => json!({ "code": 0, "out": other.to_string(), "err": "" }),
    }))
}

/// The recorded answer whose URL is the longest start of this one, in the component's test/fetch.json.
fn recorded(dir: &Path, url: &str) -> Result<Option<Value>, Value> {
    let Some(text) = test_file(dir, "fetch.json") else { return Ok(None) };
    let all: Value = serde_json::from_str(&text).map_err(|e| refused(format!("test/fetch.json isn't JSON: {e}")))?;
    let best = all.as_object().into_iter().flatten().filter(|(k, _)| url.starts_with(k.as_str())).max_by_key(|(k, _)| k.len());
    Ok(best.map(|(_, v)| json!({ "status": 200, "body": v.as_str().map_or_else(|| v.to_string(), String::from) })))
}

/// Once its output has ended: why, if we didn't end it.
fn watch_end(shared: &Shared, any: bool, place: Place, stderr: Option<std::thread::JoinHandle<()>>, words: &Mutex<Vec<u8>>) {
    // Never waited for with its lock held: one that has only closed its stdout is ended.
    let mut status = None;
    for turn in 0..40 {
        let Ok(mut child) = shared.child.lock() else { return };
        if turn == 39 {
            let _ = child.kill();
            status = child.wait().ok();
            break;
        }
        match child.try_wait() {
            Ok(None) => {}
            done => {
                status = done.ok().flatten();
                break;
            }
        }
        drop(child);
        std::thread::sleep(Duration::from_millis(5));
    }
    if let Some(t) = stderr {
        let _ = t.join();
    }
    if shared.ended.swap(true, Ordering::SeqCst) {
        return;
    }
    shared.over();
    use std::os::unix::process::ExitStatusExt;
    let words = words.lock().map(|w| String::from_utf8_lossy(&w).trim().to_string()).unwrap_or_default();
    let why = match status.and_then(|s| s.signal()) {
        Some(libc::SIGSYS) => "It was stopped: it did something a component can't.".to_string(),
        Some(libc::SIGXCPU) => "It used more than 2 minutes of processor time.".into(),
        Some(_) if words.contains("memory allocation") => "It used more than 32 MB of memory.".into(),
        Some(n) => format!("It was stopped by signal {n}."),
        None if any && (!place.stays() || place == Place::Island) => return,
        None => "It ended by itself.".into(),
    };
    if !words.is_empty() {
        eprintln!("nami: a component ended: {words}");
    }
    (shared.tell)(Heard::Wrong(why));
}

#[cfg(test)]
#[path = "component_run_tests.rs"]
mod tests;
