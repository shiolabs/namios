//! An AI agent as the Agent Client Protocol has it (agentclientprotocol.com, version 1): JSON-RPC,
//! a message to a line, over the agent's standard input and output. Any agent that speaks it is
//! one to this; nothing here is of one company's.
//!
//! It runs confined (`agent_box`), whatever it asks for. What it asks permission for is answered
//! here, with no question to the person: writing in the draft and nami's tools for what's drafted
//! are allowed, the rest is refused.
//!
//! (Written here: the protocol's Rust crate is for both sides of every version, asynchronous, with
//! its macros and a dozen crates under it. This needs eight of its messages.)

use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long an agent may take to answer that it's there.
const START: Duration = Duration::from_secs(90);
/// After Stop, how long until it's ended.
const STOP: Duration = Duration::from_secs(5);
/// Signing in waits for the person.
const SIGN_IN: Duration = Duration::from_secs(600);
/// A file it asks for or writes.
const FILE: u64 = 4 << 20;
/// A line of its.
const LINE: u64 = 32 << 20;

/// A way to sign in that the agent has.
#[derive(Clone, PartialEq, Debug)]
pub struct Method {
    pub id: String,
    pub name: String,
    pub terminal: Option<Terminal>,
}

/// How to sign in, in a terminal.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Terminal {
    /// None: the agent's own.
    pub command: Option<String>,
    /// After it.
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Why a request ended with nothing.
#[derive(Clone, PartialEq, Debug)]
pub enum Fail {
    /// The person stopped it.
    Stopped,
    /// It has no account to use; what it says, and how to sign in.
    SignIn(String, Vec<Method>),
    /// Anything else, as the person is told.
    Other(String),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Said {
    /// Its name for this conversation, to go on with after it ended.
    Session(String),
    Doing(String),
    /// Signed in, by a method with no terminal.
    SignedIn(Result<(), String>),
    Ended(Result<String, Fail>),
}

pub enum Ask {
    Prompt(Prompt),
    /// Only its conversation, with nothing asked yet (the tests of real agents).
    #[cfg(test)]
    Open,
    SignIn(String),
    Stop,
}

/// What's wanted, as it's put to an agent that has the conversation, and to one that hasn't.
pub struct Prompt {
    pub again: String,
    pub whole: String,
}

/// A conversation: what's asked goes in, what comes of it out of `say`. The agent ends with this.
pub struct Talk {
    asks: Sender<Heard>,
    /// Its process group.
    group: i32,
    /// Closed once it has ended and what was around it is put away.
    over: Receiver<()>,
}

enum Heard {
    Line(Value),
    Ask(Ask),
    /// Its output closed.
    Gone,
}

impl Talk {
    /// Whether it's still there to hear it.
    pub fn ask(&self, ask: Ask) -> bool {
        self.asks.send(Heard::Ask(ask)).is_ok()
    }
}

impl Drop for Talk {
    fn drop(&mut self) {
        // SAFETY: a signal to the group this started. (bubblewrap's end is the end of all in it.)
        unsafe { libc::kill(-self.group, libc::SIGTERM) };
        // (The draft is moved or deleted next.)
        let _ = self.over.recv_timeout(Duration::from_secs(1));
    }
}

/// Starts `command` (its output piped, a process group of its own) for the draft in `dir`.
/// `session`: a conversation to go on with, if it can. `around` is let go of after its end.
pub fn start(mut command: std::process::Command, dir: PathBuf, session: Option<String>, around: impl Send + 'static, say: impl Fn(Said) + Send + 'static) -> std::io::Result<Talk> {
    let (asks, heard) = channel();
    let (to, started, over) = (asks.clone(), channel(), channel::<()>());
    // (bubblewrap ends with the thread that started it: that one stays till the agent's end.)
    std::thread::Builder::new().name("agent".into()).spawn(move || {
        let _over = over.0;
        let _around = around;
        let mut child = match command.spawn() {
            Ok(c) => c,
            Err(e) => return drop(started.0.send(Err(e))),
        };
        let _ = started.0.send(Ok(child.id() as i32));
        drop(started.0);
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
        let last = child.stderr.take().map(|e| std::thread::spawn(move || last_words(e)));
        std::thread::spawn(move || read(stdout, &to));
        let mut a = Agent { child, stdin, heard, say: Box::new(say), dir, id: 0, session: None, methods: Vec::new(), status: false, tools: HashMap::new(), words: String::new(), silent: false, stopped: None, waiting: Vec::new() };
        let over = a.run(session);
        let Agent { mut child, stdin, say, .. } = a;
        drop(stdin);
        // SAFETY: as in Talk's drop.
        unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM) };
        let _ = child.wait();
        if let Some(why) = over {
            let words = last.and_then(|l| l.join().ok()).unwrap_or_default();
            say(Said::Ended(Err(match why {
                Fail::Other(w) if !words.is_empty() => Fail::Other(format!("{w}\n{words}")),
                why => why,
            })));
        }
    })?;
    let group = started.1.recv().map_err(|_| std::io::Error::other("it ended at once"))??;
    Ok(Talk { asks, group, over: over.1 })
}

fn read(from: impl Read, to: &Sender<Heard>) {
    let mut from = std::io::BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        match from.by_ref().take(LINE).read_until(b'\n', &mut line) {
            Ok(n) if n > 0 && (n as u64) < LINE => {}
            _ => return drop(to.send(Heard::Gone)),
        }
        // (Some print a line of their own.)
        if let Ok(v) = serde_json::from_slice::<Value>(&line) && v.is_object() && to.send(Heard::Line(v)).is_err() {
            return;
        }
    }
}

/// The end of what it printed beside the protocol, for when it ends without a word.
fn last_words(mut from: impl Read) -> String {
    let (mut buf, mut kept) = ([0u8; 4096], Vec::new());
    while let Ok(n) = from.read(&mut buf) {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(&buf[..n]);
        kept.drain(..kept.len().saturating_sub(600));
    }
    let text = String::from_utf8_lossy(&kept);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join("\n")
}

/// What the protocol's errors say by their number.
const SIGN_IN_FIRST: i64 = -32000;

enum No {
    /// It answered with an error.
    Error(i64, String),
    /// It's gone, or has been ended.
    Gone(Fail),
}

struct Agent {
    child: Child,
    stdin: ChildStdin,
    heard: Receiver<Heard>,
    say: Box<dyn Fn(Said) + Send>,
    dir: PathBuf,
    id: u64,
    session: Option<String>,
    methods: Vec<Method>,
    /// It tells whether it's signed in.
    status: bool,
    /// What's known of each tool it uses: its kind, files and input come a part at a time.
    tools: HashMap<String, Value>,
    /// Its last words, since its last use of a tool.
    words: String,
    /// A conversation from before is being read out again.
    silent: bool,
    /// The person pressed Stop: when it's ended if it doesn't.
    stopped: Option<Instant>,
    waiting: Vec<Ask>,
}

impl Agent {
    /// Until it's let go of (none), or why it ended.
    fn run(&mut self, before: Option<String>) -> Option<Fail> {
        let can = match self.hello() {
            Ok(c) => c,
            Err(f) => return Some(f),
        };
        loop {
            let ask = match self.waiting.pop() {
                Some(a) => a,
                None => match self.heard.recv() {
                    Ok(Heard::Ask(a)) => a,
                    Ok(Heard::Line(v)) => {
                        self.hear(&v);
                        continue;
                    }
                    // (Between two requests: the next one starts it again.)
                    Ok(Heard::Gone) | Err(_) => return None,
                },
            };
            let how = match ask {
                Ask::Stop => continue,
                Ask::SignIn(method) => {
                    let done = match self.call("authenticate", json!({ "methodId": method }), SIGN_IN) {
                        Ok(_) => Ok(()),
                        Err(No::Error(_, why)) | Err(No::Gone(Fail::Other(why))) => Err(why),
                        Err(No::Gone(_)) => Err(String::new()),
                    };
                    (self.say)(Said::SignedIn(done));
                    continue;
                }
                #[cfg(test)]
                Ask::Open => self.open(&can, None).map(|_| String::new()),
                Ask::Prompt(p) => self.prompt(&p, &can, before.as_deref()),
            };
            match how {
                Ok(said) => (self.say)(Said::Ended(Ok(said))),
                Err(No::Error(_, why)) => (self.say)(Said::Ended(Err(Fail::Other(why)))),
                Err(No::Gone(f @ Fail::SignIn(..))) => (self.say)(Said::Ended(Err(f))),
                // (Stopped, as it was asked to: it's there for the next request.)
                Err(No::Gone(Fail::Stopped)) if self.stopped.take().is_some_and(|by| Instant::now() < by) => (self.say)(Said::Ended(Err(Fail::Stopped))),
                Err(No::Gone(f)) => return Some(f),
            }
        }
    }

    fn hello(&mut self) -> Result<Value, Fail> {
        let hello = json!({
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": true, "writeTextFile": true }, "terminal": false, "auth": { "terminal": true }, "_meta": { "terminal-auth": true } },
            "clientInfo": { "name": "namios-settings", "title": "namiOS Settings", "version": env!("CARGO_PKG_VERSION") },
        });
        let v = self.call("initialize", hello, START).map_err(|e| match e {
            No::Error(_, why) => Fail::Other(why),
            No::Gone(f) => f,
        })?;
        if v["protocolVersion"] != 1 {
            return Err(Fail::Other("It doesn't speak version 1 of the Agent Client Protocol.".into()));
        }
        self.methods = methods(&v["authMethods"]);
        let can = v["agentCapabilities"].clone();
        self.status = can["auth"]["status"].is_object();
        Ok(can)
    }

    fn prompt(&mut self, p: &Prompt, can: &Value, before: Option<&str>) -> Result<String, No> {
        self.stopped = None;
        let goes_on = match &self.session {
            Some(_) => true,
            None => self.open(can, before)?,
        };
        self.words.clear();
        self.tools.clear();
        let session = self.session.clone().unwrap_or_default();
        let text = if goes_on { &p.again } else { &p.whole };
        let v = self.call("session/prompt", json!({ "sessionId": session, "prompt": [{ "type": "text", "text": text }] }), Duration::MAX).map_err(|e| self.or_sign_in(e, false))?;
        match v["stopReason"].as_str().unwrap_or_default() {
            "cancelled" => Err(No::Gone(Fail::Stopped)),
            "refusal" => Err(No::Error(0, or(last_part(&self.words), "It declined the request."))),
            "max_tokens" | "max_turn_requests" => Err(No::Error(0, "It reached its limit before it finished.".into())),
            _ => Ok(last_part(&self.words)),
        }
    }

    /// Its conversation: the one from before if it can (true), or a new one.
    fn open(&mut self, can: &Value, before: Option<&str>) -> Result<bool, No> {
        if self.status {
            let v = self.call("auth/status", json!({}), START);
            if v.is_ok_and(|v| v["state"] == "unauthenticated") && !self.methods.is_empty() {
                return Err(No::Gone(Fail::SignIn(String::new(), self.methods.clone())));
            }
        }
        let dir = self.dir.clone();
        let about = |session: Option<&str>| {
            let mut a = json!({ "cwd": dir, "mcpServers": [] });
            if let Some(s) = session {
                a["sessionId"] = s.into();
            }
            a
        };
        if let Some(s) = before {
            let how = if can["sessionCapabilities"]["resume"].is_object() { Some("session/resume") } else { (can["loadSession"] == true).then_some("session/load") };
            if let Some(how) = how {
                let a = about(Some(s));
                self.silent = true;
                let v = self.call(how, a, START);
                self.silent = false;
                match v {
                    Ok(_) => {
                        self.session = Some(s.into());
                        return Ok(true);
                    }
                    // (It hasn't it any more: a new one.)
                    Err(No::Error(code, _)) if code != SIGN_IN_FIRST => {}
                    Err(e) => return Err(self.or_sign_in(e, true)),
                }
            }
        }
        let a = about(None);
        let v = self.call("session/new", a, START).map_err(|e| self.or_sign_in(e, true))?;
        let s = v["sessionId"].as_str().filter(|s| !s.is_empty()).ok_or(No::Error(0, "It started no conversation.".into()))?;
        self.session = Some(s.into());
        (self.say)(Said::Session(s.into()));
        Ok(false)
    }

    /// An error that signing in may be the answer to. `opening`: one that can't start a
    /// conversation isn't always numbered as it should be.
    fn or_sign_in(&self, e: No, opening: bool) -> No {
        match e {
            No::Error(code, why) if code == SIGN_IN_FIRST || opening && !self.methods.is_empty() => No::Gone(Fail::SignIn(why, self.methods.clone())),
            e => e,
        }
    }

    fn send(&mut self, v: &Value) -> bool {
        // (Its own thread reads what it says, so it can't be that both wait to write.)
        self.stdin.write_all(format!("{v}\n").as_bytes()).and_then(|_| self.stdin.flush()).is_ok()
    }

    /// Asks, and hears all it says until the answer.
    fn call(&mut self, method: &str, params: Value, wait: Duration) -> Result<Value, No> {
        self.id += 1;
        let id = self.id;
        if !self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })) {
            return Err(No::Gone(self.gone()));
        }
        let until = Instant::now().checked_add(wait);
        loop {
            let by = [until, self.stopped].into_iter().flatten().min();
            let heard = match by {
                Some(by) => self.heard.recv_timeout(by.saturating_duration_since(Instant::now())),
                None => self.heard.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match heard {
                Ok(Heard::Line(v)) if v.get("method").is_none() && v["id"] == id => {
                    return match v.get("error") {
                        // (Some tell of a stop as an error.)
                        Some(_) if self.stopped.is_some() => Err(No::Gone(Fail::Stopped)),
                        Some(e) => Err(No::Error(e["code"].as_i64().unwrap_or_default(), said_of(e))),
                        None => Ok(v["result"].clone()),
                    };
                }
                Ok(Heard::Line(v)) => self.hear(&v),
                Ok(Heard::Ask(Ask::Stop)) => {
                    self.stopped = Some(Instant::now() + STOP);
                    match self.session.clone().filter(|_| method == "session/prompt") {
                        Some(s) => drop(self.send(&json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": s } }))),
                        // (Nothing to cancel yet: it's ended.)
                        None => self.stopped = Some(Instant::now()),
                    }
                }
                Ok(Heard::Ask(a)) => self.waiting.insert(0, a),
                Ok(Heard::Gone) => return Err(No::Gone(self.gone())),
                Err(RecvTimeoutError::Timeout) if self.stopped.is_some() => return Err(No::Gone(Fail::Stopped)),
                Err(RecvTimeoutError::Timeout) => return Err(No::Gone(Fail::Other(format!("It didn't answer in {} seconds.", wait.as_secs())))),
                // (Let go of.)
                Err(RecvTimeoutError::Disconnected) => return Err(No::Gone(Fail::Stopped)),
            }
        }
    }

    fn gone(&mut self) -> Fail {
        if self.stopped.is_some() {
            return Fail::Stopped;
        }
        let code = (0..20).find_map(|_| match self.child.try_wait() {
            Ok(Some(s)) => s.code(),
            _ => {
                std::thread::sleep(Duration::from_millis(50));
                None
            }
        });
        Fail::Other(match code {
            Some(c) if c != 0 => format!("It ended with error {c}."),
            _ => "It ended before it finished.".into(),
        })
    }

    /// What it says or asks by itself.
    fn hear(&mut self, v: &Value) {
        let (method, p) = (v["method"].as_str().unwrap_or_default(), &v["params"]);
        let Some(id) = v.get("id").filter(|i| !i.is_null()) else {
            if method == "session/update" && !self.silent && p["sessionId"].as_str() == self.session.as_deref() {
                self.update(&p["update"]);
            }
            return;
        };
        if method.is_empty() {
            return;
        }
        let ours = p["sessionId"].as_str() == self.session.as_deref();
        let answer = match method {
            "session/request_permission" => {
                let tool = self.tool(&p["toolCall"]);
                Ok(json!({ "outcome": if self.stopped.is_some() || !ours { json!({ "outcome": "cancelled" }) } else { outcome(allowed(&tool, &self.dir), &p["options"]) } }))
            }
            "fs/read_text_file" if ours => read_file(&self.dir, p),
            "fs/write_text_file" if ours => {
                let done = write_file(&self.dir, p);
                if done.is_ok() {
                    (self.say)(Said::Doing(format!("Writing {}…", file_of(p["path"].as_str().unwrap_or_default()))));
                }
                done
            }
            _ => Err((-32601, format!("{method} isn't supported"))),
        };
        self.send(&match answer {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, why)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": why } }),
        });
    }

    /// What's known of a tool's use, with what's now said of it.
    fn tool(&mut self, now: &Value) -> Value {
        let Some(id) = now["toolCallId"].as_str() else { return now.clone() };
        let known = self.tools.entry(id.into()).or_insert_with(|| json!({}));
        for (k, v) in now.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()) {
            known[k.as_str()] = v.clone();
        }
        known.clone()
    }

    fn update(&mut self, u: &Value) {
        match u["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                let text = u["content"]["text"].as_str().unwrap_or_default();
                if self.words.len() < 100_000 {
                    self.words.push_str(text);
                }
            }
            "tool_call" | "tool_call_update" => {
                if u["sessionUpdate"] == "tool_call" {
                    self.words.clear();
                }
                let tool = self.tool(u);
                if !matches!(tool["status"].as_str(), Some("completed" | "failed")) {
                    (self.say)(Said::Doing(doing(&tool)));
                }
            }
            "agent_thought_chunk" => (self.say)(Said::Doing("Thinking…".into())),
            _ => {}
        }
    }
}

fn or(said: String, else_: &str) -> String {
    if said.is_empty() { else_.into() } else { said }
}

fn said_of(e: &Value) -> String {
    let message = e["message"].as_str().unwrap_or("It answered with an error.");
    let more = e["data"].as_str().or(e["data"]["message"].as_str()).or(e["data"]["details"].as_str()).unwrap_or_default();
    let all = if more.is_empty() || message.contains(more) { message.to_string() } else if message == "Internal error" { more.to_string() } else { format!("{message}: {more}") };
    all.chars().take(600).collect()
}

/// The sentence it ends with: its last paragraph, a line of the page at most.
fn last_part(words: &str) -> String {
    let last = words.trim().rsplit("\n\n").next().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    if last.chars().count() <= 240 { last } else { format!("{}…", last.chars().take(239).collect::<String>().trim_end()) }
}

/// Those that can be used here: in a terminal, or by the agent itself. (One that wants a key or an
/// address sent with it says so under `_meta`, and isn't.)
pub fn methods(from: &Value) -> Vec<Method> {
    let words = |v: &Value| v.as_array().into_iter().flatten().filter_map(|a| Some(a.as_str()?.to_string())).collect();
    from.as_array().into_iter().flatten().filter_map(|m| {
        let (id, name, meta) = (m["id"].as_str()?, m["name"].as_str()?, &m["_meta"]);
        // (`_meta` is where it was until it was part of the protocol: as it is now, or a whole command.)
        let (now, whole) = ([m, meta].into_iter().find(|v| v["type"] == "terminal"), &meta["terminal-auth"]);
        let env = |t: &Value| t["env"].as_object().into_iter().flatten().filter(|(k, _)| harmless(k)).filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
        let terminal = match (now, whole["command"].as_str()) {
            (Some(t), _) => Some(Terminal { command: None, args: words(&t["args"]), env: env(t) }),
            (None, Some(c)) => Some(Terminal { command: Some(c.into()), args: words(&whole["args"]), env: env(whole) }),
            _ => None,
        };
        let other = m["type"].as_str().is_some_and(|t| !matches!(t, "agent" | "terminal")) || terminal.is_none() && (meta.get("api-key").is_some() || meta.get("gateway").is_some());
        (!other).then(|| Method { id: id.into(), name: name.chars().take(60).collect(), terminal })
    }).collect()
}

/// A variable that changes only the agent, not what is run or whom it trusts.
fn harmless(name: &str) -> bool {
    !name.starts_with("LD_") && !name.to_ascii_lowercase().ends_with("_proxy") && !matches!(name, "PATH" | "HOME" | "NODE_OPTIONS" | "PYTHONPATH" | "PYTHONSTARTUP" | "BASH_ENV" | "ENV" | "SHELL" | "BROWSER" | "SSL_CERT_FILE" | "SSL_CERT_DIR" | "NODE_EXTRA_CA_CERTS")
}

fn file_of(path: &str) -> String {
    Path::new(path).file_name().and_then(|f| f.to_str()).unwrap_or("a file").into()
}

/// Every file a tool's use names.
fn files(tool: &Value) -> Vec<String> {
    let input = &tool["rawInput"];
    let said = tool["locations"].as_array().into_iter().flatten().map(|l| &l["path"])
        .chain(tool["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "diff").map(|c| &c["path"]))
        .chain(["file_path", "filePath", "absolute_path", "path", "notebook_path"].map(|k| &input[k]));
    let mut all: Vec<String> = said.filter_map(|p| Some(p.as_str()?.to_string())).collect();
    // (Codex's are the keys of `changes`.)
    all.extend(input["changes"].as_object().into_iter().flatten().map(|(k, _)| k.clone()));
    all.dedup();
    all
}

/// The command a tool runs, as it's written: text for a shell, or its words.
fn command(tool: &Value) -> Option<String> {
    let c = ["command", "cmd"].iter().map(|k| &tool["rawInput"][*k]).find(|c| !c.is_null())?;
    if let Some(s) = c.as_str() {
        return Some(s.into());
    }
    let words: Vec<&str> = c.as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?;
    match words.as_slice() {
        [shell, flags, text] if matches!(file_of(shell).as_str(), "sh" | "bash" | "zsh" | "fish") && matches!(*flags, "-c" | "-lc") => Some(text.to_string()),
        words if words.iter().all(|w| !w.contains(char::is_whitespace)) => Some(words.join(" ")),
        _ => None,
    }
}

/// What's shown of it while it goes on.
pub fn doing(tool: &Value) -> String {
    let file = files(tool).first().map_or("a file".into(), |f| file_of(f));
    let run = command(tool).unwrap_or_default();
    match tool["kind"].as_str().unwrap_or_default() {
        "edit" | "delete" | "move" => format!("Writing {file}…"),
        "read" if file.ends_with(".png") => "Looking at the picture…".into(),
        _ if run.contains("component check") || run.contains("nami check") => "Checking…".into(),
        _ if run.contains("component preview") => "Drawing a picture…".into(),
        "execute" if !run.is_empty() => "Running a command…".into(),
        "think" => "Thinking…".into(),
        "read" | "search" | "fetch" => "Reading…".into(),
        _ => "Working…".into(),
    }
}

/// Whether what a tool is about to do needs no more than a draft does.
pub fn allowed(tool: &Value, dir: &Path) -> bool {
    let files = files(tool);
    let within = |roots: &[&Path]| !files.is_empty() && files.iter().all(|f| roots.iter().any(|r| is_in(f, dir, r)));
    match tool["kind"].as_str().unwrap_or_default() {
        // (Its command says what it does, whatever kind it says it is.)
        _ if command(tool).is_some() => command(tool).is_some_and(|c| is_ours(&c, dir)),
        "edit" | "delete" | "move" => within(&[dir]),
        "read" | "search" => within(&[dir, Path::new("/nix/store"), Path::new(crate::agent_box::GUIDE)]),
        "think" => true,
        _ => false,
    }
}

/// Whether `file`, as written from `dir`, is in `root`, links in it followed.
fn is_in(file: &str, dir: &Path, root: &Path) -> bool {
    let path = dir.join(file);
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    // (One that's yet to be written is where its folder is.)
    let Some(there) = path.ancestors().find(|p| p.symlink_metadata().is_ok()) else { return false };
    let (Ok(real), Ok(root)) = (std::fs::canonicalize(there), std::fs::canonicalize(root)) else { return path.starts_with(root) };
    real.starts_with(root)
}

/// nami's commands for what's drafted, alone or one after another: nothing a shell would do more with.
fn is_ours(command: &str, dir: &Path) -> bool {
    const OURS: [&[&str]; 8] = [&["search"], &["info"], &["versions"], &["options"], &["check"], &["component", "check"], &["component", "preview"], &["component", "functions"]];
    !command.trim().is_empty() && command.split("&&").all(|one| {
        if one.contains(|c: char| ";|&$`<>(){}\\\n\r*?#!~".contains(c)) {
            return false;
        }
        let Some(words) = crate::ai_agents::words(one) else { return false };
        match words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["cd", to] => is_in(to, dir, dir),
// (No argument names a file elsewhere, nor does `--screenshot=...`.)
            ["nami", rest @ ..] => OURS.iter().any(|o| rest.starts_with(o)) && rest.iter().all(|w| is_in(if w.starts_with('-') { w.split_once('=').map_or("", |v| v.1) } else { w }, dir, dir)),
            _ => false,
        }
    })
}

/// The option that says so, for this once. An agent that has none is told it's cancelled.
fn outcome(yes: bool, options: &Value) -> Value {
    let kinds: &[&str] = if yes { &["allow_once", "allow_always"] } else { &["reject_once", "reject_always"] };
    let one = kinds.iter().find_map(|k| options.as_array()?.iter().find(|o| o["kind"] == *k)?["optionId"].as_str());
    one.map_or_else(|| json!({ "outcome": "cancelled" }), |id| json!({ "outcome": "selected", "optionId": id }))
}

type Answer = Result<Value, (i64, String)>;

/// The parts of a path under the draft's folder.
fn under(dir: &Path, path: &str) -> Option<Vec<std::ffi::CString>> {
    let rest = Path::new(path).strip_prefix(dir).ok()?;
    let parts: Option<Vec<_>> = rest.components().map(|c| match c {
        Component::Normal(n) => std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(n)).ok(),
        _ => None,
    }).collect();
    parts.filter(|p| !p.is_empty())
}

/// A file in the draft's folder, each folder to it opened from the one before and none through a
/// link: what the agent may change there meanwhile can't lead out of it.
fn open_in(dir: &Path, path: &str, write: bool) -> std::io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let not = || std::io::Error::new(std::io::ErrorKind::PermissionDenied, "only files in the draft's folder can be read and written");
    let parts = under(dir, path).ok_or_else(not)?;
    let (last, folders) = parts.split_last().ok_or_else(not)?;
    let open = |at: i32, name: &std::ffi::CStr, flags: i32| {
        // SAFETY: a name that ends with its zero; the descriptor is owned at once.
        let fd = unsafe { libc::openat(at, name.as_ptr(), flags | libc::O_CLOEXEC | libc::O_NOFOLLOW, 0o644) };
        // SAFETY: just opened, and no one else's.
        if fd < 0 { Err(std::io::Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(fd) }) }
    };
    let mut at: OwnedFd = std::fs::File::open(dir)?.into();
    for f in folders {
        if write {
            // SAFETY: as above; one that's there already is opened next.
            unsafe { libc::mkdirat(at.as_raw_fd(), f.as_ptr(), 0o755) };
        }
        at = open(at.as_raw_fd(), f, libc::O_RDONLY | libc::O_DIRECTORY)?;
    }
    // (Not waiting for a pipe's other end.)
    let file: std::fs::File = open(at.as_raw_fd(), last, libc::O_NONBLOCK | if write { libc::O_WRONLY | libc::O_CREAT } else { libc::O_RDONLY })?.into();
    if !file.metadata()?.is_file() { Err(not()) } else { Ok(file) }
}

fn read_file(dir: &Path, p: &Value) -> Answer {
    let path = p["path"].as_str().unwrap_or_default();
    let mut text = String::new();
    open_in(dir, path, false).and_then(|f| f.take(FILE).read_to_string(&mut text)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => (-32002, format!("{path}: not there")),
        _ => (-32602, format!("{path}: {e}")),
    })?;
    let (line, limit) = (p["line"].as_u64().unwrap_or(1).max(1) as usize, p["limit"].as_u64().map(|l| l as usize));
    if line > 1 || limit.is_some() {
        text = text.split_inclusive('\n').skip(line - 1).take(limit.unwrap_or(usize::MAX)).collect();
    }
    Ok(json!({ "content": text }))
}

fn write_file(dir: &Path, p: &Value) -> Answer {
    let (path, text) = (p["path"].as_str().unwrap_or_default(), p["content"].as_str().ok_or((-32602, "no content".to_string()))?);
    if text.len() as u64 > FILE {
        return Err((-32602, format!("{path}: larger than {} MB", FILE >> 20)));
    }
    open_in(dir, path, true).and_then(|mut f| {
        f.set_len(0)?;
        f.write_all(text.as_bytes())
    }).map_err(|e| (-32602, format!("{path}: {e}")))?;
    Ok(json!({}))
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;
