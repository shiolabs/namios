//! The client against an agent that's a script (acp_agent.py), and what it decides.

use super::*;
use std::process::{Command, Stdio};

const AGENT: &str = include_str!("acp_agent.py");

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let dir = std::env::temp_dir().join(format!("nami-acp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("draft")).unwrap();
        std::fs::write(dir.join("agent.py"), AGENT).unwrap();
        Place(std::fs::canonicalize(dir).unwrap())
    }

    fn draft(&self) -> PathBuf {
        self.0.join("draft")
    }

    /// The script, as `how`, and all it says from there.
    fn talk(&self, how: &str, before: Option<&str>) -> Option<(Talk, Receiver<Said>)> {
        let mut c = Command::new(crate::component_run::which("python3").or_else(|| {
            eprintln!("skipped: no python3");
            None
        })?);
        c.arg("-I").arg(self.0.join("agent.py")).arg(how).current_dir(self.draft());
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let (say, hear) = channel();
        Some((start(c, self.draft(), before.map(str::to_string), (), move |s| drop(say.send(s))).unwrap(), hear))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn prompt(text: &str) -> Ask {
    Ask::Prompt(Prompt { again: text.into(), whole: format!("TASK {text}") })
}

/// All it says up to the end of a request.
fn heard(hear: &Receiver<Said>) -> (Vec<Said>, Result<String, Fail>) {
    let mut all = Vec::new();
    loop {
        match hear.recv_timeout(Duration::from_secs(20)).expect("an end") {
            Said::Ended(how) => return (all, how),
            s => all.push(s),
        }
    }
}

fn did(all: &[Said]) -> Vec<&str> {
    all.iter().filter_map(|s| if let Said::Doing(d) = s { Some(d.as_str()) } else { None }).collect()
}

#[test]
fn a_whole_conversation_and_a_follow_up() {
    let place = Place::new("whole");
    let Some((talk, hear)) = place.talk("good", None) else { return };
    assert!(talk.ask(prompt("a clock")));
    let (all, how) = heard(&hear);
    assert_eq!(all[0], Said::Session("s1".into()));
    assert_eq!(did(&all), ["Writing style.nami…", "Writing style.nami…", "Checking…"]);
    // (What it said before its tools isn't its last word; two paragraphs: the last.)
    assert_eq!(how.unwrap(), "A clock for: TASK a clock");
    assert_eq!(std::fs::read_to_string(place.draft().join("style.nami")).unwrap(), "style \"One\" {}\n");
    // The same conversation: only what's wanted now.
    assert!(talk.ask(prompt("larger")));
    let (all, how) = heard(&hear);
    assert!(!all.iter().any(|s| matches!(s, Said::Session(_))));
    assert_eq!(how.unwrap(), "A clock for: larger");
}

#[test]
fn a_conversation_from_before_goes_on_or_a_new_one_is_told_all() {
    let place = Place::new("before");
    for (how, before, expected) in [("resume", "s1", "larger"), ("load", "s1", "larger"), ("load", "gone", "TASK larger"), ("good", "s1", "TASK larger")] {
        let Some((talk, hear)) = place.talk(how, Some(before)) else { return };
        talk.ask(prompt("larger"));
        let (all, said) = heard(&hear);
        assert_eq!(said.unwrap(), format!("A clock for: {expected}"), "{how} {before}");
        // (What's read out again isn't being done.)
        assert!(!did(&all).contains(&"Writing old.nami…"), "{all:?}");
    }
}

#[test]
fn stop_cancels_and_the_agent_stays() {
    let place = Place::new("stop");
    let Some((talk, hear)) = place.talk("slow", None) else { return };
    talk.ask(prompt("a clock"));
    while !matches!(hear.recv_timeout(Duration::from_secs(20)).unwrap(), Said::Doing(_)) {}
    talk.ask(Ask::Stop);
    assert_eq!(heard(&hear).1, Err(Fail::Stopped));
    talk.ask(prompt("quick"));
    assert_eq!(heard(&hear).1.unwrap(), "A clock for: quick");
}

#[test]
fn one_that_doesnt_stop_is_ended() {
    let place = Place::new("deaf");
    let Some((talk, hear)) = place.talk("deaf", None) else { return };
    talk.ask(prompt("a clock"));
    while !matches!(hear.recv_timeout(Duration::from_secs(20)).unwrap(), Said::Doing(_)) {}
    let at = Instant::now();
    talk.ask(Ask::Stop);
    assert_eq!(heard(&hear).1, Err(Fail::Stopped));
    assert!(at.elapsed() < STOP + Duration::from_secs(5));
}

#[test]
fn what_it_asks_for_is_answered_without_the_person() {
    let place = Place::new("asks");
    let Some((talk, hear)) = place.talk("asks", None) else { return };
    talk.ask(prompt("a clock"));
    let said = heard(&hear).1.unwrap();
    // In the draft, a check, a file outside, another command, outside by the client, by a link, in the draft.
    assert_eq!(said, "yes yes no no refused refused written");
    assert!(!place.0.join("outside").exists() && !place.0.join("escaped").exists());
    assert_eq!(std::fs::read_to_string(place.draft().join("sub/face.nami")).unwrap(), "x");
}

#[test]
fn signing_in() {
    let place = Place::new("sign");
    let Some((talk, hear)) = place.talk("locked", None) else { return };
    talk.ask(prompt("a clock"));
    let Err(Fail::SignIn(why, methods)) = heard(&hear).1 else { panic!() };
    assert_eq!(why, "Not signed in");
    assert_eq!(methods.iter().map(|m| (m.id.as_str(), m.terminal.is_some())).collect::<Vec<_>>(), [("web", false), ("term", true)]);
    talk.ask(Ask::SignIn("web".into()));
    assert_eq!(hear.recv_timeout(Duration::from_secs(20)).unwrap(), Said::SignedIn(Ok(())));
    talk.ask(prompt("a clock"));
    assert_eq!(heard(&hear).1.unwrap(), "A clock for: TASK a clock");
    // One that starts a conversation, but says it has no account.
    let Some((talk, hear)) = place.talk("status", None) else { return };
    talk.ask(prompt("a clock"));
    assert!(matches!(heard(&hear).1, Err(Fail::SignIn(_, m)) if m.len() == 2));
}

#[test]
fn one_that_ends_midway_or_never_starts() {
    let place = Place::new("crash");
    let Some((talk, hear)) = place.talk("crash", None) else { return };
    talk.ask(prompt("a clock"));
    let Err(Fail::Other(why)) = heard(&hear).1 else { panic!() };
    assert_eq!(why, "It ended with error 3.\nout of luck");
    for _ in 0..100 {
        if !talk.ask(prompt("again")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!talk.ask(prompt("again")));
    let Some((talk, hear)) = place.talk("new-version", None) else { return };
    talk.ask(prompt("a clock"));
    assert!(matches!(heard(&hear).1, Err(Fail::Other(w)) if w.contains("version 1")));
    assert!(start(Command::new("/nowhere/agent"), place.draft(), None, (), |_| {}).is_err());
}

#[test]
fn what_is_allowed() {
    let place = Place::new("allowed");
    let dir = place.draft();
    std::fs::write(dir.join("a.nami"), "").unwrap();
    std::os::unix::fs::symlink("/etc", dir.join("etc")).unwrap();
    let file = |kind: &str, f: &str| allowed(&json!({ "kind": kind, "locations": [{ "path": f }] }), &dir);
    let inside = dir.join("new/b.nami").display().to_string();
    assert!(file("edit", &inside) && file("edit", "a.nami") && file("read", &inside) && file("delete", "a.nami"));
    for out in ["/etc/passwd", "../x", "etc/passwd", "", "/home/ada/.bashrc"] {
        assert!(!file("edit", out) || out.is_empty(), "{out}");
    }
    assert!(!file("read", "/etc/passwd") && !file("fetch", &inside) && !file("other", &inside));
    // No file said: no.
    assert!(!allowed(&json!({ "kind": "edit", "title": "Edit style.nami" }), &dir));
    // One of two is outside.
    assert!(!allowed(&json!({ "kind": "edit", "locations": [{ "path": inside }], "content": [{ "type": "diff", "path": "/etc/x", "newText": "" }] }), &dir));
    let run = |c: Value| allowed(&json!({ "kind": "execute", "rawInput": { "command": c } }), &dir);
    for good in ["nami check style.nami", "nami component check .", "nami component functions", "nami component preview . --both --screenshot preview.png", "nami check style.nami && nami component check ."] {
        assert!(run(good.into()), "{good}");
    }
    assert!(run(format!("cd {} && nami check .", dir.display()).into()));
    assert!(run(json!(["bash", "-lc", "nami check style.nami"])) && run(json!(["nami", "check", "style.nami"])));
    for bad in ["", "nami apply", "nami component new x", "nami check; rm -rf ~", "nami check $(id)", "nami check `id`", "nami check x | sh", "nami check > /x", "nami check\nid", "cd / && nami check .", "nami component preview . --screenshot /home/ada/x.png", "nami component preview . --screenshot ../x.png", "nami component preview . --screenshot=/x.png", "rm a", "nami check a & id", "nami check 'a"] {
        assert!(!run(bad.into()), "{bad}");
    }
    // (A command is judged by itself, whatever it's called.)
    assert!(!allowed(&json!({ "kind": "read", "locations": [{ "path": inside }], "rawInput": { "command": "id" } }), &dir));
    assert!(!run(json!(["bash", "-c", "nami check .", "x"])));
}

#[test]
fn the_option_for_once_is_taken() {
    let options = json!([{ "optionId": "a", "kind": "allow_always" }, { "optionId": "b", "kind": "allow_once" }, { "optionId": "c", "kind": "reject_once" }]);
    assert_eq!(outcome(true, &options)["optionId"], "b");
    assert_eq!(outcome(false, &options)["optionId"], "c");
    assert_eq!(outcome(false, &json!([{ "optionId": "a", "kind": "allow_once" }]))["outcome"], "cancelled");
}

#[test]
fn methods_of_real_agents() {
    // Codex's, Claude Code's, Qwen Code's and Copilot's, as they say them.
    let m = methods(&json!([
        { "id": "api-key", "name": "API Key", "_meta": { "api-key": { "provider": "openai" } } },
        { "id": "chat-gpt", "name": "ChatGPT" },
        { "id": "claude-ai-login", "name": "Claude Subscription", "type": "terminal", "args": ["--cli", "auth", "login"], "env": { "A": "1", "LD_PRELOAD": "x", "PATH": "x", "https_proxy": "x" } },
        { "id": "openai", "name": "Use OpenAI API key", "_meta": { "type": "terminal", "args": ["--auth-type=openai"] } },
        { "id": "copilot-login", "name": "Log in", "_meta": { "terminal-auth": { "command": "/nix/store/node", "args": ["index.js", "login"] } } },
        { "id": "later", "name": "Later", "type": "something-new" }
    ]));
    assert_eq!(m.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["chat-gpt", "claude-ai-login", "openai", "copilot-login"]);
    assert_eq!(m[1].terminal.as_ref().unwrap().env, [("A".to_string(), "1".to_string())]);
    assert_eq!(m[3].terminal.as_ref().unwrap().command.as_deref(), Some("/nix/store/node"));
}

#[test]
fn a_file_is_read_by_its_lines_and_never_through_a_link() {
    let place = Place::new("files");
    let dir = place.draft();
    std::fs::write(dir.join("a"), "1\n2\n3\n4\n").unwrap();
    std::fs::write(place.0.join("secret"), "s").unwrap();
    std::os::unix::fs::symlink(place.0.join("secret"), dir.join("l")).unwrap();
    std::os::unix::fs::symlink(&place.0, dir.join("up")).unwrap();
    let read = |p: &Path, more: Value| { let mut q = json!({ "path": p }); q.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); read_file(&dir, &q) };
    assert_eq!(read(&dir.join("a"), json!({ "line": 2, "limit": 2 })).unwrap()["content"], "2\n3\n");
    for p in ["l", "up/secret", "../secret", "."] {
        assert!(read(&dir.join(p), json!({})).is_err(), "{p}");
        assert!(write_file(&dir, &json!({ "path": dir.join(p), "content": "x" })).is_err(), "{p}");
    }
    assert_eq!(std::fs::read_to_string(place.0.join("secret")).unwrap(), "s");
}
