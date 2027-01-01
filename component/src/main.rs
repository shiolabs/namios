//! nami-component: one component's program, for as long as it's shown. namiOS (`component_run`) reads and
//! checks its file, and gives it that and its state on stdin; it sends back what to show. It opens no file and
//! reaches nothing: seal.rs. What a component may reach, namiOS fetches or runs for it and answers.
//!
//! JSON, a line each. In: `start`, then `event`, `query`, `set`, `again` and `answer`. Out: `view`, `bar`, `island`, `state`,
//! `notify`, `open`, `copy`, `fetch`, `command`, `wrong`. Only namiOS and this speak it.

mod engine;
mod functions;
#[path = "../../../nami/src/lang/component/program.rs"]
#[allow(dead_code)] // (The checker's half.)
mod program;
mod seal;
mod value;
mod when;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

use engine::Engine;
use serde_json::{Value, json};

struct Pipe {
    had: Vec<u8>,
    /// Events that came while something waited for its answer.
    later: VecDeque<Value>,
}

impl Pipe {
    /// The next line, or None at `until`. The end of stdin ends the program: namiOS is done with it.
    fn line(&mut self, until: Option<Instant>) -> Option<Value> {
        loop {
            if let Some(end) = self.had.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.had.drain(..=end).collect();
                return Some(serde_json::from_slice(&line).unwrap_or_default());
            }
            let wait = until.map_or(-1, |t| t.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128) as i32);
            let mut fd = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
            // SAFETY: one pollfd, which outlives the call.
            if unsafe { libc::poll(&mut fd, 1, wait) } == 0 {
                return None;
            }
            let mut buf = [0u8; 16384];
            match std::io::stdin().read(&mut buf) {
                Ok(n) if n > 0 => self.had.extend_from_slice(&buf[..n]),
                _ => std::process::exit(0),
            }
        }
    }
}

fn send(v: Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{v}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// How often what counts time is computed again while it's shown.
const TICK: Duration = Duration::from_secs(20);

/// The time is in whole seconds, rounded down: a tenth after it, the minute has begun.
fn to_the_minute(now: f64) -> f64 {
    60. - now.rem_euclid(60.) + 0.1
}

struct Shown {
    engine: Engine,
    pipe: RefCell<Pipe>,
    state: Option<Value>,
    bar: Option<Value>,
    /// What it shows in the island, when that's where it is.
    island: Option<Value>,
    view: Option<Value>,
    done: u64,
    asked: Cell<u64>,
}

fn main() {
    let begin = || -> Result<(), String> {
        // SAFETY: nothing else runs yet. The zone is read now, as no file can be later.
        unsafe {
            if std::env::var_os("TZ").is_none() {
                std::env::set_var("TZ", ":/etc/localtime");
            }
            let mut t: libc::tm = std::mem::zeroed();
            libc::localtime_r(&0, &mut t);
        }
        seal::all()
    };
    if let Err(why) = begin() {
        return send(json!({ "wrong": format!("It couldn't be sealed off, so it isn't run: {why}") }));
    }
    let mut pipe = Pipe { had: Vec::new(), later: VecDeque::new() };
    let mut start = pipe.line(None).unwrap_or_default();
    let mut program: program::Program = match serde_json::from_value(start["program"].take()) {
        Ok(p) => p,
        Err(e) => return send(json!({ "wrong": format!("Its program can't be read: {e}") })),
    };
    let (is_bar, is_island) = (start["place"] == "bar", start["place"] == "island");
    if start["place"] == "widget" {
        program.view = std::mem::take(&mut program.widget);
    }
    if start["place"] == "tile" {
        program.view = std::mem::take(&mut program.tile);
    }
    if start["place"] == "screen" {
        program.view = std::mem::take(&mut program.screen);
    }
    if start["place"] == "dock" {
        program.view = std::mem::take(&mut program.dock);
    }
    if start["place"] == "launcher" {
        program.view = std::mem::take(&mut program.launcher);
    }
    when::TWELVE.store(start["twelve"] == true, std::sync::atomic::Ordering::Relaxed);
    let engine = Engine::new(program, &start["state"], start["at"].as_f64());
    let mut s = Shown { engine, pipe: RefCell::new(pipe), state: Some(start["state"].take()), bar: None, island: is_island.then_some(Value::Null), view: None, done: 0, asked: Cell::new(0) };
    s.does(|e, ask| e.start(ask));
    s.say(is_bar, true);
    if start["stay"] == true {
        s.stay(is_bar);
    }
}

fn wrong(why: String) -> ! {
    send(json!({ "wrong": why }));
    std::process::exit(0)
}

impl Shown {
    /// Something in the engine that may ask namiOS; events that come meanwhile wait.
    fn does(&mut self, what: impl FnOnce(&mut Engine, engine::Ask) -> Result<(), String>) {
        let (pipe, asked) = (&self.pipe, &self.asked);
        let mut ask = |mut request: Value| {
            asked.set(asked.get() + 1);
            let id = asked.get();
            if let Some(m) = request.as_object_mut().and_then(|m| m.values_mut().next()) {
                m["id"] = id.into();
            }
            send(request);
            loop {
                let Some(line) = pipe.borrow_mut().line(None) else { continue };
                if line["answer"] == id {
                    return line;
                }
                if line.get("answer").is_none() {
                    pipe.borrow_mut().later.push_back(line);
                }
            }
        };
        if let Err(why) = what(&mut self.engine, &mut ask) {
            wrong(why);
        }
    }

    /// What has changed: notifications, state, the bar's line, the view. (`always`: it answers an event.)
    fn say(&mut self, is_bar: bool, always: bool) {
        for note in self.engine.notes() {
            send(json!({ "notify": note }));
        }
        self.engine.outs().into_iter().for_each(send);
        let state = self.engine.state();
        if state.is_some() && state != self.state {
            send(json!({ "state": state }));
            self.state = state;
        }
        if let Some(was) = &self.island {
            let now = self.engine.island();
            if always || *was != now {
                send(json!({ "island": now, "done": self.done }));
            }
            // Nothing more to show: it's over until its package asks again.
            if now.is_null() {
                std::process::exit(0);
            }
            self.island = Some(now);
            return;
        }
        if !is_bar {
            let view = self.engine.view().unwrap_or_else(|why| wrong(why));
            if always || self.view.as_ref() != Some(&view) {
                send(json!({ "view": view, "done": self.done, "failed": self.engine.troubled(), "next": self.engine.next().map(|t| t as i64) }));
                self.view = Some(view);
            }
        }
        let bar = self.engine.bar(is_bar);
        if bar.is_some() && bar != self.bar {
            send(json!({ "bar": bar }));
            self.bar = bar;
        }
    }

    fn stay(mut self, is_bar: bool) {
        let every = Duration::from_secs(self.engine.every());
        let mut again = Instant::now() + every;
        loop {
            let next = self.engine.next().map(|t| Duration::from_secs_f64((t - self.engine.now()).clamp(0., 86400.)));
            let tick = if self.engine.is_told() { Duration::from_secs(86400) } else { TICK };
            again = if tick > TICK { again.max(Instant::now() + tick) } else { again.min(Instant::now() + every) };
            // (A clock changes with the minute, as every other one on the screen.)
            let minute = if self.engine.is_told() { tick } else { Duration::from_secs_f64(to_the_minute(self.engine.now())) };
            let until = again.min(Instant::now() + next.map_or(tick, |n| n.min(tick)).min(minute));
            let queued = self.pipe.borrow_mut().later.pop_front();
            let line = queued.or_else(|| self.pipe.borrow_mut().line(Some(until)));
            match &line {
                Some(l) if l["query"].is_string() => {
                    self.done = l["n"].as_u64().unwrap_or(self.done);
                    self.does(|e, ask| e.typed(l["query"].as_str().unwrap_or(""), ask));
                }
                // What a command gives its view as it goes on (`nami desktop show --live`).
                Some(l) if l["set"].is_object() => {
                    self.done = l["n"].as_u64().unwrap_or(self.done);
                    self.does(|e, ask| e.set(&l["set"], ask));
                }
                Some(l) if l["again"].is_string() => self.does(|e, ask| e.told(l["again"].as_str().unwrap_or(""), ask)),
                // Its package says something has changed.
                Some(l) if l["again"] == true => self.does(|e, ask| e.again(ask).and_then(|()| e.tick(ask))),
                Some(l) if l["twelve"].is_boolean() => {
                    when::TWELVE.store(l["twelve"] == true, std::sync::atomic::Ordering::Relaxed);
                    self.does(|e, ask| e.tick(ask));
                }
                Some(l) => {
                    self.done = l["n"].as_u64().unwrap_or(self.done);
                    self.does(|e, ask| e.event(l["event"].as_str().unwrap_or(""), &l["value"], ask));
                }
                None if again <= Instant::now() => {
                    self.does(|e, ask| e.again(ask).and_then(|()| e.tick(ask)));
                    again = Instant::now() + every;
                }
                None => self.does(|e, ask| e.tick(ask)),
            }
            self.say(is_bar, line.is_some());
        }
    }
}

#[cfg(test)]
mod minute_tests {
    #[test]
    fn a_clock_turns_with_the_minute() {
        assert_eq!(super::to_the_minute(59.), 1.1);
        assert_eq!(super::to_the_minute(120.), 60.1);
    }
}
