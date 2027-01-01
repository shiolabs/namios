//! The AI agent, chosen in Settings › Agent: which one it is (`namios.agent`), chosen when
//! it's first needed, installed and signed in to from there, and the conversation with it. What
//! the person wrote stays in the field until the agent has it, and is back there if it fails. It
//! goes to no agent but the one they chose.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, Entity, FontWeight, div, px as raw, rgb};
use serde_json::json;

use super::setup::set_now;
use crate::acp::{self, Ask, Fail, Method, Prompt, Said, Talk, Terminal};
use crate::agent_box::{self, Agent, Around, Wanted};
use crate::ai_agents::KNOWN;
use crate::input::TextInput;
use crate::jobs::State;
use crate::look::{Press as _, Stop as _, px, text};
use crate::ui::{color, pill, setting_card as card};
use crate::{Problem, Shell};

const KEY: &[&str] = &["namios", "agent"];
const POLL: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct With {
    talk: Option<(String, Talk)>,
    /// A request is being worked on.
    pub busy: bool,
    run: u64,
    /// The conversation about this draft, and whose it is.
    session: Option<(String, String)>,
    /// The request the agent has.
    sent: Option<String>,
    open: Option<Open>,
    /// The chooser was opened by Design: the request goes on once there's an agent.
    go: bool,
    /// The command of one that isn't in the table.
    other: Option<Entity<TextInput>>,
}

/// What's open in place.
#[derive(Clone, PartialEq, Debug)]
enum Open {
    /// Which one. With what's said over it: the chosen one isn't there.
    Choose(Option<String>),
    /// Being installed, or why that failed.
    Install(Agent, Option<String>),
    SignIn { agent: Agent, why: String, methods: Vec<Method>, going: bool },
}

impl With {
    /// Stops the request; the agent stays for the next one.
    pub fn stop(&mut self) -> bool {
        self.busy && self.talk.as_ref().is_some_and(|(_, t)| t.ask(Ask::Stop))
    }

    /// The draft is done with, and the conversation.
    pub fn end(&mut self) {
        self.run += 1;
        self.busy = false;
        self.talk = None;
        self.session = None;
        self.sent = None;
    }
}

pub fn chosen(g: &Shell) -> Option<Agent> {
    Agent::of(g.user["namios"]["agent"].as_str()?)
}

pub fn prepare(g: &mut Shell, cx: &mut Context<Shell>) {
    if g.os.studio.with.other.is_none() {
        g.os.studio.with.other = Some(cx.new(|cx| TextInput::new(cx, "my-agent --acp", "", false)));
    }
}

/// Whether there's an agent for a request; else what's needed is open.
pub fn ready(g: &mut Shell, cx: &mut Context<Shell>) -> bool {
    let needs = match chosen(g) {
        None => None,
        Some(a) if a.program().is_none() => Some(format!("{} isn't installed.", a.name)),
        Some(_) => return true,
    };
    open(g, Open::Choose(needs), cx);
    false
}

/// Puts a request to the agent. Whether it has it.
pub fn ask(g: &mut Shell, want: String, prompt: Prompt, dir: &Path, cx: &mut Context<Shell>) -> bool {
    let Some(agent) = chosen(g) else { return false };
    let w = &mut g.os.studio.with;
    if let Some((_, talk)) = w.talk.as_ref().filter(|(said, _)| *said == agent.said) {
        if talk.ask(Ask::Prompt(Prompt { again: prompt.again.clone(), whole: prompt.whole.clone() })) {
            (w.busy, w.open, w.sent) = (true, None, Some(want));
            return true;
        }
    }
    w.talk = None;
    w.run += 1;
    let run = w.run;
    let before = w.session.as_ref().filter(|(said, _)| *said == agent.said).map(|(_, id)| id.clone());
    let talk = begin(&agent, dir, before, None, run, cx);
    let w = &mut g.os.studio.with;
    match talk {
        Ok(talk) => {
            talk.ask(Ask::Prompt(prompt));
            w.talk = Some((agent.said.clone(), talk));
            (w.busy, w.open, w.sent) = (true, None, Some(want));
            true
        }
        Err(why) => {
            g.problem = Some(Problem::of(format!("{} didn't start.", agent.name), why));
            cx.notify();
            false
        }
    }
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| "HOME isn't set.".into())
}

/// The agent, started in its sandbox; what it says is heard as the page's.
fn begin(agent: &Agent, dir: &Path, before: Option<String>, signing: Option<&mut PathBuf>, run: u64, cx: &mut Context<Shell>) -> Result<Talk, String> {
    let signs = signing.is_some();
    let (command, around) = agent_box::command(&Wanted { agent, draft: dir, home: &home()?, signing: signs.then_some((&agent.command[..], &[])), terminal: false })?;
    if let Some(at) = signing {
        *at = around.asked_to_open();
    }
    let (say, mut hear) = futures::channel::mpsc::unbounded();
    // (As the draft's folder is in there: with no link in it.)
    let dir = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    let talk = acp::start(command, dir, before, around, move |s| drop(say.unbounded_send(s))).map_err(|e| e.to_string())?;
    let agent = agent.clone();
    cx.spawn(async move |this, cx| {
        while let Some(s) = hear.next().await {
            if this.update(cx, |g, cx| hear_one(g, &agent, s, run, cx)).is_err() {
                return;
            }
        }
    })
    .detach();
    Ok(talk)
}

fn hear_one(g: &mut Shell, agent: &Agent, said: Said, run: u64, cx: &mut Context<Shell>) {
    let field = super::studio::field(g);
    let s = &mut g.os.studio;
    let w = &mut s.with;
    // (The last words of one that's let go of.)
    if w.run != run || w.talk.is_none() {
        return;
    }
    match said {
        Said::Session(id) => w.session = Some((agent.said.clone(), id)),
        Said::Doing(what) => {
            if w.busy {
                s.doing = what;
            }
        }
        Said::SignedIn(how) => {
            w.talk = None;
            match how {
                Ok(()) => return again(g, cx),
                Err(why) => signing_failed(g, why),
            }
        }
        Said::Ended(how) => {
            w.busy = false;
            s.doing.clear();
            let sent = w.sent.take();
            match how {
                Ok(said) => s.doing = said,
                Err(why) => {
                    // Back where it was written, unless something else is there by now.
                    if let (Some(field), Some(sent)) = (field, sent) {
                        field.update(cx, |f, cx| if f.content.trim().is_empty() { f.set(cx, &sent) });
                    }
                    match why {
                        Fail::Stopped => {}
                        Fail::SignIn(why, methods) => {
                            s.with.talk = None;
                            let methods = ways(agent, methods);
                            if methods.is_empty() {
                                g.problem = Some(Problem::of(format!("{} couldn't finish.", agent.name), why));
                            } else {
                                s.with.go = true;
                                s.with.open = Some(Open::SignIn { agent: agent.clone(), why, methods, going: false });
                            }
                        }
                        Fail::Other(why) => {
                            s.with.talk = None;
                            g.problem = Some(Problem::of(format!("{} couldn't finish.", agent.name), why));
                        }
                    }
                }
            }
            super::studio::look(g, cx);
        }
    }
    cx.notify();
}

/// How to sign in: its methods, or its own command where those only name that.
fn ways(agent: &Agent, methods: Vec<Method>) -> Vec<Method> {
    match agent.setup.split_first() {
        Some((program, args)) => vec![Method { id: "setup".into(), name: "Sign In in Terminal".into(), terminal: Some(Terminal { command: Some(program.clone()), args: args.to_vec(), env: Vec::new() }) }],
        None => methods,
    }
}

fn open(g: &mut Shell, what: Open, cx: &mut Context<Shell>) {
    g.os.studio.with.go = true;
    g.os.studio.with.open = Some(what);
    cx.notify();
}

/// There's an agent now: the request goes to it, if that's what this was for.
fn again(g: &mut Shell, cx: &mut Context<Shell>) {
    g.os.studio.with.open = None;
    if std::mem::take(&mut g.os.studio.with.go) {
        super::studio::ask(g, cx);
    }
    cx.notify();
}

fn choose(g: &mut Shell, said: &str, cx: &mut Context<Shell>) {
    let Some(agent) = Agent::of(said) else { return };
    if g.user["namios"]["agent"].as_str() != Some(said) {
        // (A conversation is one agent's.)
        if g.os.studio.with.busy {
            g.os.studio.with.stop();
        }
        let go = g.os.studio.with.go;
        g.os.studio.with.end();
        g.os.studio.with.go = go;
        set_now(g, json!(KEY), json!(said), cx);
    }
    if agent.program().is_some() {
        return again(g, cx);
    }
    let Some(package) = agent.package else {
        g.os.studio.with.open = Some(Open::Choose(Some(format!("{} isn't there.", agent.command[0]))));
        return cx.notify();
    };
    g.jobs.retain(|j| j.attr != package || !matches!(j.state, State::Failed(_) | State::Done));
    g.install_asked(package, false, cx);
    g.os.studio.with.open = Some(Open::Install(agent.clone(), None));
    let this_one = Open::Install(agent.clone(), None);
    every(cx, move |g, cx| {
        if g.os.studio.with.open.as_ref() != Some(&this_one) {
            return false;
        }
        match g.job(package).map(|j| (&j.state, j.reason())) {
            Some((State::Waiting | State::Going, _)) => true,
            Some((State::Failed(why), reason)) => {
                let why = reason.map_or_else(|| crate::installs::last_lines(why), |r| r.to_string());
                g.os.studio.with.open = Some(Open::Install(agent.clone(), Some(why)));
                cx.notify();
                false
            }
            _ if agent.program().is_some() => {
                again(g, cx);
                false
            }
            _ => {
                g.os.studio.with.open = Some(Open::Install(agent.clone(), Some(format!("{} has no command {}.", package, agent.command[0]))));
                cx.notify();
                false
            }
        }
    });
    cx.notify();
}

/// Looks now and then, until it says no.
fn every(cx: &mut Context<Shell>, mut look: impl FnMut(&mut Shell, &mut Context<Shell>) -> bool + 'static) {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            if !this.update(cx, |g, cx| look(g, cx)).unwrap_or(false) {
                return;
            }
        }
    })
    .detach();
}

fn signing_failed(g: &mut Shell, why: String) {
    if let Some(Open::SignIn { going, why: shown, .. }) = &mut g.os.studio.with.open {
        *going = false;
        *shown = if why.is_empty() { "It wasn't finished.".into() } else { why };
    }
}

fn sign_in(g: &mut Shell, method: &Method, cx: &mut Context<Shell>) {
    let Some(Open::SignIn { agent, going, why, .. }) = &mut g.os.studio.with.open else { return };
    (*going, *why) = (true, String::new());
    let agent = agent.clone();
    let done = match &method.terminal {
        None => by_itself(g, &agent, &method.id, cx),
        Some(t) => in_terminal(&agent, t).map(|around| {
            let mut opened = false;
            every(cx, move |g, cx| {
                if !matches!(&g.os.studio.with.open, Some(Open::SignIn { agent: a, going: true, .. }) if *a == agent) {
                    return false;
                }
                open_page(&around.asked_to_open(), &mut opened);
                match std::fs::read_to_string(around.ended()).ok().filter(|t| t.ends_with('\n')) {
                    None => true,
                    Some(code) => {
                        if code.trim() == "0" { again(g, cx) } else { signing_failed(g, String::new()) }
                        cx.notify();
                        false
                    }
                }
            });
        }),
    };
    if let Err(why) = done {
        signing_failed(g, why);
    }
    cx.notify();
}

/// The agent signs in itself: with a page it wants opened, as a rule.
fn by_itself(g: &mut Shell, agent: &Agent, method: &str, cx: &mut Context<Shell>) -> Result<(), String> {
    g.os.studio.with.talk = None;
    g.os.studio.with.run += 1;
    let run = g.os.studio.with.run;
    let dir = empty()?;
    let mut page = PathBuf::new();
    let talk = begin(agent, &dir, None, Some(&mut page), run, cx)?;
    talk.ask(Ask::SignIn(method.into()));
    g.os.studio.with.talk = Some((agent.said.clone(), talk));
    let (said, mut opened) = (agent.said.clone(), false);
    every(cx, move |g, _| {
        open_page(&page, &mut opened);
        !opened && matches!(&g.os.studio.with.open, Some(Open::SignIn { agent, going: true, .. }) if agent.said == said)
    });
    Ok(())
}

fn open_page(asked: &Path, opened: &mut bool) {
    if *opened || std::fs::metadata(asked).is_ok_and(|m| m.len() > 100_000) {
        return;
    }
    if let Some(page) = std::fs::read_to_string(asked).ok().as_deref().and_then(agent_box::page) {
        *opened = true;
        crate::bounded::go(std::process::Command::new("xdg-open").arg(page));
    }
}

/// Where it signs in: no draft is needed for that.
fn empty() -> Result<PathBuf, String> {
    let at = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("namios-agent-sign-in");
    std::fs::create_dir_all(&at).map_err(|e| e.to_string())?;
    Ok(at)
}

/// A terminal with the agent's command to sign in, in the sandbox it will run in.
fn in_terminal(agent: &Agent, t: &Terminal) -> Result<Around, String> {
    let home = home()?;
    let words: Vec<String> = match &t.command {
        Some(c) => std::iter::once(c).chain(&t.args).cloned().collect(),
        None => agent.command.iter().chain(&t.args).cloned().collect(),
    };
    let (command, around) = agent_box::command(&Wanted { agent, draft: &empty()?, home: &home, signing: Some((&words, &t.env)), terminal: true })?;
    crate::launch::in_terminal(&home, &agent_box::told(&command, &around))?;
    Ok(around)
}

fn quiet(said: impl Into<gpui::SharedString>) -> Div {
    div().text_size(px(text::META)).text_color(rgb(color::muted())).child(said.into())
}

fn tile(id: String, logo: Option<gpui::Svg>, name: &str, under: &'static str, on: bool, cx: &mut Context<Shell>, press: impl Fn(&mut Shell, &mut Context<Shell>) + 'static) -> Div {
    let face = div()
        .h(px(if logo.is_some() { 92. } else { 64. }))
        .px(raw(4.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .bg(color::push())
        .children(logo.map(|l| div().pb(px(5.)).child(l)))
        .child(div().max_w_full().truncate().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(name.to_string()))
        .children((!under.is_empty()).then(|| quiet(under)));
    div().min_w_0().child(
        div().id(ElementId::Name(id.into())).cursor_pointer().press()
            .role(gpui::Role::RadioButton)
            .aria_label(if under.is_empty() { format!("AI agent: {name}") } else { format!("AI agent: {name}, {under}") })
            .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
            .stop(cx)
            .on_click(cx.listener(move |g, _, _, cx| press(g, cx)))
            .child(super::choice_art::ringed(on, face)),
    )
}

/// The agents, those that are here first, and one given as its command.
fn choices(g: &Shell, cx: &mut Context<Shell>) -> Div {
    let now = g.user["namios"]["agent"].as_str().map(str::to_string);
    let (here, not): (Vec<_>, Vec<_>) = KNOWN.iter().map(|k| (k, Agent::known(k).program().is_some())).partition(|(_, here)| *here);
    let mut tiles: Vec<Div> = Vec::new();
    let other = now.clone().filter(|n| crate::ai_agents::known(n).is_none());
    if let Some(agent) = other.as_deref().and_then(Agent::of) {
        let said = agent.said.clone();
        tiles.push(tile("agent-own".into(), Some(crate::icons::glyph("terminal", 24., color::text())), &agent.name, "", true, cx, move |g, cx| choose(g, &said, cx)));
    }
    for (k, here) in here.into_iter().chain(not) {
        tiles.push(tile(format!("agent-{}", k.word), crate::icons::agent_mark(k.word, 24., color::text()), k.name, if here { "" } else { "Install" }, now.as_deref() == Some(k.word), cx, |g, cx| choose(g, k.word, cx)));
    }
    let field = g.os.studio.with.other.clone();
    let typed = div().flex().items_center().gap(px(8.))
        .child(div().text_size(px(text::CALLOUT)).child("Other command"))
        .child(div().flex_1().min_w_0().children(field.clone()))
        .child(pill("agent-other".into(), "Use", false).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
            let said = field.as_ref().map(|f| f.read(cx).content.trim().to_string()).unwrap_or_default();
            match crate::ai_agents::problem(&said, |_| None) {
                _ if said.is_empty() => {}
                // (A word alone is a command too, where it's the person's own.)
                Some(_) if Agent::of(&said).is_none_or(|a| a.program().is_none()) => g.os.studio.with.open = Some(Open::Choose(Some(format!("{said} isn't there.")))),
                Some(_) => {
                    let path = Agent::of(&said).and_then(|a| a.program()).map(|p| p.display().to_string()).unwrap_or(said);
                    choose(g, &path, cx)
                }
                None => choose(g, &said, cx),
            }
            cx.notify();
        })));
    div().flex().flex_col().gap(px(12.)).child(div().grid().grid_cols(4).gap_x(px(12.)).gap_y(px(8.)).children(tiles)).child(typed)
}

fn close(cx: &mut Context<Shell>) -> impl IntoElement {
    pill("agent-close".into(), "Cancel", false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
        let w = &mut g.os.studio.with;
        if !w.busy && matches!(w.open, Some(Open::SignIn { .. })) {
            w.talk = None;
        }
        (w.open, w.go) = (None, false);
        cx.notify();
    }))
}

/// What's needed before the request can go: under the field, or in the row's card.
pub fn needed(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let title = |said: String| div().flex_1().min_w_0().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(said);
    let head = |said: String, cx: &mut Context<Shell>| div().flex().items_center().gap(px(8.)).child(title(said)).child(close(cx));
    let out = div().flex().flex_col().gap(px(12.));
    Some(match g.os.studio.with.open.clone()? {
        Open::Choose(why) => out.child(head(why.unwrap_or_else(|| "Choose an AI agent".into()), cx)).child(choices(g, cx)),
        Open::Install(agent, None) => out.child(head(format!("Installing {}…", agent.name), cx)),
        Open::Install(agent, Some(why)) => {
            let said = agent.said.clone();
            out.child(div().flex().items_center().gap(px(8.)).child(title(format!("{} couldn't be installed.", agent.name)))
                .child(pill("agent-again".into(), "Try Again", false).stop(cx).on_click(cx.listener(move |g, _, _, cx| choose(g, &said, cx))))
                .child(pill("agent-another".into(), "Choose Another", false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                    g.os.studio.with.open = Some(Open::Choose(None));
                    cx.notify();
                })))
                .child(close(cx))).child(quiet(why))
        }
        Open::SignIn { agent, why, methods, going } => {
            let ways = methods.into_iter().enumerate().map(|(i, m)| pill(ElementId::Name(format!("agent-sign-in-{i}").into()), m.name.clone(), false).stop(cx).on_click(cx.listener(move |g, _, _, cx| sign_in(g, &m, cx)))).collect::<Vec<_>>();
            let under = if going { "Waiting for you to sign in…".to_string() } else { why };
            out.child(head(format!("Sign in to {}", agent.name), cx)).children((!under.is_empty()).then(|| quiet(under))).child(div().flex().flex_wrap().gap(px(8.)).children(ways))
        }
    })
}

/// Under the field, when Design needs an agent first.
pub fn in_place(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    g.os.studio.with.go.then(|| needed(g, cx)).flatten().map(|n| card("", vec![n.p(px(crate::look::shape::MODULE_INSET))]))
}

/// Which agent it is, and another: in the field's corner.
pub fn picker(g: &Shell, cx: &mut Context<Shell>) -> gpui::Stateful<Div> {
    let label = chosen(g).map_or("Choose an agent".to_string(), |a| a.name);
    div().id("agent-change").flex().items_center().gap(px(4.)).cursor_pointer().press()
        .role(gpui::Role::Button).aria_label(format!("AI agent: {label}"))
        .text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted()))
        .stop(cx)
        .on_click(cx.listener(|g, _, _, cx| {
            let w = &mut g.os.studio.with;
            w.open = if w.open.is_some() { None } else { Some(Open::Choose(None)) };
            w.go = false;
            cx.notify();
        }))
        .children(chosen(g).and_then(|a| crate::icons::agent_mark(&a.said, 15., color::muted())).map(|l| div().pr(px(2.)).child(l)))
        .child(label)
        .child(crate::icons::glyph("chevron-down", 14., color::muted()))
}

/// For a picture of the page: the chooser as Design opens it, or signing in.
#[cfg(feature = "component-preview")]
pub fn picture(g: &mut Shell, what: &str, cx: &mut Context<Shell>) {
    if let Some(changes) = what.strip_prefix("asked:") {
        return super::studio::picture(g, changes, cx);
    }
    let what = match what {
        "sign-in" => {
            let m = |id: &str, name: &str| Method { id: id.into(), name: name.into(), terminal: None };
            Open::SignIn { agent: Agent::of("gemini").expect("in the table"), why: String::new(), methods: vec![m("a", "Log in with Google"), m("b", "Vertex AI")], going: false }
        }
        "missing" => Open::Choose(Some("Codex isn't installed.".into())),
        _ => Open::Choose(None),
    };
    open(g, what, cx);
}
