//! Settings › Agent: which AI agent it is, what agents may do without asking, what they ask for,
//! and what they changed.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, div, rgb};
use serde::Deserialize;

use crate::icons::glyph;
use crate::look::{Stop as _, px, text};
use crate::pages::{history, requests};
use crate::shell::Page;
use crate::ui::{color, pill, said_switch, setting_card as card, setting_row as row, switch};
use crate::{Problem, Shell};

/// What agents may do without asking, by its word in agents.nami.
const MAY: [(&str, &str, &str); 4] = [("install", "Install Apps", "bag"), ("remove", "Remove Apps", "trash"), ("settings", "Change Settings", "controls"), ("files", "Change Files", "folder")];

const SKIP: &str = "dangerously-skip-permissions";

/// As many changes as the page lists; History has them all.
const SHOWN: usize = 6;

/// `nami agents show --json`.
#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Rules {
    allow: Vec<String>,
    requests: bool,
    dangerously_skip_permissions: bool,
}

#[derive(Clone, Deserialize)]
struct Made {
    #[serde(flatten)]
    step: crate::nami::Step,
    #[serde(default)]
    by: Option<By>,
}

#[derive(Clone, Deserialize)]
struct By {
    agent: Option<String>,
    why: Option<String>,
}

/// A change an agent made.
#[derive(Clone)]
pub struct Change {
    step: crate::nami::Step,
    agent: String,
    why: Option<String>,
    /// The computer's, not the person's own.
    system: bool,
    /// The last one made there: it can be undone alone.
    last: bool,
}

#[derive(Default, Clone)]
pub struct Status {
    pub rules: Rules,
    changes: Vec<Change>,
}

/// Runs nami: call it off the UI thread.
pub fn read() -> Status {
    std::thread::scope(|s| {
        let rules = s.spawn(|| crate::nami::json(&["agents", "show", "--json"]).unwrap_or_default());
        // (The computer's is an administrator's to undo.)
        let system = s.spawn(|| if crate::nami::is_admin() { of_agents(crate::nami::json(&["history", "--system", "--json"]).unwrap_or_default(), true) } else { Vec::new() });
        let mut changes = of_agents(crate::nami::json(&["history", "--user", "--json"]).unwrap_or_default(), false);
        changes.extend(system.join().unwrap_or_default());
        changes.sort_by_key(|c| std::cmp::Reverse(c.step.created));
        Status { rules: rules.join().unwrap_or_default(), changes }
    })
}

/// What agents made of a history's changes. Only those up to the one in use are the computer's now.
fn of_agents(all: Vec<Made>, system: bool) -> Vec<Change> {
    let now = all.iter().find(|m| m.step.current).map(|m| m.step.generation);
    let first = all.iter().map(|m| m.step.generation).min();
    all.into_iter().filter(|m| now.is_none_or(|n| m.step.generation <= n)).filter_map(|m| {
        let by = m.by?;
        let last = m.step.current && Some(m.step.generation) != first;
        Some(Change { agent: by.agent?, why: by.why, system, last, step: m.step })
    }).collect()
}

/// An agent's name as people know it: `claude-code` is Claude Code.
fn name_of(agent: &str) -> String {
    let same = |w: &str| agent == w || agent.strip_prefix(w).is_some_and(|r| r.starts_with(['-', ' ']));
    crate::ai_agents::KNOWN.iter().find(|k| k.name.eq_ignore_ascii_case(agent) || same(k.word)).map_or_else(|| agent.to_string(), |k| k.name.to_string())
}

fn set(what: &'static [&'static str], on: bool, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let (done, status) = cx.background_executor().spawn(async move { (crate::nami::set_agents(what, on), read()) }).await;
        let _ = this.update(cx, |g, cx| {
            if let Err(e) = done {
                g.problem = Some(Problem::of("Couldn't change what agents can do.", &e));
            }
            g.os.settings.live.agents = status;
            requests::look(cx);
            cx.notify();
        });
    })
    .detach();
}

/// One kind of change: its icon, a switch and its name.
fn may(rules: &Rules, (word, name, icon): (&'static str, &'static str, &'static str), cx: &mut Context<Shell>) -> Div {
    let what: &'static [&'static str] = match word {
        "install" => &["allow", "install"],
        "remove" => &["allow", "remove"],
        "settings" => &["allow", "settings"],
        _ => &["allow", "files"],
    };
    let (on, all) = (rules.allow.iter().any(|a| a == word), rules.dangerously_skip_permissions);
    // (With permissions skipped everything is allowed, whatever this says.)
    let turn = said_switch(switch(ElementId::Name(format!("agents-{word}").into()), on || all), name, on || all).when(all, |s| s.opacity(0.45)).when(!all, |s| s.stop(cx).on_click(cx.listener(move |_, _, _, cx| set(what, !on, cx))));
    crate::look::group().min_w_0().h(px(100.)).p(px(14.)).flex().flex_col().justify_between()
        .child(div().flex().items_start().justify_between().child(glyph(icon, 20., color::text())).child(turn))
        .child(div().truncate().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(name))
}

fn part(name: &'static str, what: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(6.)).child(crate::look::group_heading(name)).child(what)
}

/// An icon, what it is, who and when, and a button.
fn line(icon: &'static str, title: String, under: String, button: Option<AnyElement>, last: bool) -> Div {
    crate::look::group_row(last).gap(px(12.))
        .child(div().size(px(32.)).flex_none().rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push()).flex().items_center().justify_center().child(glyph(icon, 16., color::muted())))
        .child(div().flex_1().min_w_0()
            .child(div().truncate().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(title))
            .child(div().truncate().text_size(px(text::META)).text_color(rgb(color::muted())).child(under)))
        .children(button)
}

fn asked(g: &Shell, cx: &mut Context<Shell>) -> Div {
    let on = g.os.settings.live.agents.rules.requests;
    let turn = said_switch(switch("agents-requests".into(), on), "Requests", on).stop(cx).on_click(cx.listener(move |_, _, _, cx| set(&["requests"], !on, cx)));
    let waiting: Vec<_> = g.requests.list.as_ref().and_then(|l| l.as_ref().ok()).into_iter().flatten().map(|r| (r.id.clone(), r.by.clone(), r.reason.clone())).collect();
    let mut rows = vec![row("Ask to change this computer", "You approve each change.", turn.into_any_element(), waiting.is_empty())];
    let n = waiting.len();
    rows.extend(waiting.into_iter().enumerate().map(|(i, (id, by, reason))| {
        let review = pill(ElementId::Name(format!("agents-review-{id}").into()), "Review", false).stop(cx).on_click(cx.listener(|g, _, window, cx| g.go(Page::Requests, window, cx)));
        line("inbox", reason, name_of(&by), Some(review.into_any_element()), i + 1 == n)
    }));
    card("Requests", rows)
}

fn changes(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let list: Vec<Change> = g.os.settings.live.agents.changes.iter().take(SHOWN).cloned().collect();
    let running = g.run.as_ref().is_some_and(|r| r.finished.is_none());
    let n = list.len();
    let rows: Vec<Div> = list.into_iter().enumerate().map(|(i, c)| {
        let (mut title, _) = history::step_title(&c.step, |a| g.app_name(a));
        if c.system && title == "Changed your setup" {
            title = "Changed this computer's setup".into();
        }
        let under = [Some(name_of(&c.agent)), Some(requests::when(c.step.created)).filter(|w| !w.is_empty()), c.why.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let undo = c.last.then(|| {
            let system = c.system;
            pill(ElementId::Name(format!("agents-undo-{system}-{}", c.step.generation).into()), "Undo", false).when(running, |b| b.opacity(0.45)).when(!running, |b| {
                b.stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                    g.start("Undoing the last change", vec![(vec!["undo".into(), if system { "--system" } else { "--user" }.into()], None)], cx)
                }))
            }).into_any_element()
        });
        line(history::glyph_of(&c.step), title, under, undo, i + 1 == n)
    }).collect();
    (n > 0).then(|| card("Changes by agents", rows))
}

pub fn page(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    super::studio::prepare(g, cx);
    let rules = g.os.settings.live.agents.rules.clone();
    let tiles = div().grid().grid_cols(4).gap(px(12.)).children(MAY.map(|m| may(&rules, m, cx)));
    // (The computer's rules: an administrator's to change.)
    let skip = g.admin().then(|| {
        let on = rules.dangerously_skip_permissions;
        let turn = said_switch(switch("agents-skip".into(), on), "Dangerously skip permissions", on).stop(cx).on_click(cx.listener(move |_, _, _, cx| set(&[SKIP], !on, cx)));
        card("", vec![row("Dangerously skip permissions", "Agents change this computer without asking and without your password. Any program you run can then do the same.", turn.into_any_element(), true)])
    });
    body.child(super::studio::anything(g, cx)).child(part("Allowed without asking", tiles)).child(asked(g, cx)).children(changes(g, cx)).children(skip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(text: &str) -> Vec<Made> {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn what_agents_made_and_what_can_be_undone() {
        let step = |n: u64, current: bool, by: &str| format!(r#"{{"generation": {n}, "date": "", "created": {n}, "current": {current}, "added": [], "removed": [], "changed": [], "files": 1, "by": {by}}}"#);
        let all = |now: u64| made(&format!("[{}]", [(4, r#"{"agent": "claude-code", "person": "ada", "why": "You asked"}"#), (3, r#"{"person": "ada"}"#), (2, r#"{"agent": "codex"}"#), (1, r#"{"agent": "codex"}"#)].map(|(n, by)| step(n, n == now, by)).join(",")));
        let said = |now| of_agents(all(now), false).iter().map(|c| (c.step.generation, name_of(&c.agent), c.last)).collect::<Vec<_>>();
        assert_eq!(said(4), [(4, "Claude Code".into(), true), (2, "Codex".into(), false), (1, "Codex".into(), false)]);
        // Gone back from: not the computer's now. Of the first there's nothing to go back to.
        assert_eq!(said(3), [(2, "Codex".into(), false), (1, "Codex".into(), false)]);
        assert_eq!(said(1), [(1, "Codex".into(), false)]);
        // A change from before there was `by`.
        assert!(of_agents(made(r#"[{"generation": 1, "date": "", "current": true, "added": [], "removed": [], "changed": [], "files": 0}]"#), true).is_empty());
    }

    #[test]
    fn every_known_agent_has_its_logo() {
        let without: Vec<_> = crate::ai_agents::KNOWN.iter().filter(|k| crate::icons::agent_mark(k.word, 24., 0).is_none()).map(|k| k.word).collect();
        assert!(without.is_empty(), "{without:?}");
    }

    #[test]
    fn an_agent_by_its_name() {
        assert_eq!(["claude-code", "claude", "Claude Code", "gemini-cli", "my-agent", "pilot"].map(name_of), ["Claude Code", "Claude Code", "Claude Code", "Gemini CLI", "my-agent", "pilot"].map(String::from));
    }
}
