//! What's New (`nami-gui --whats-new`): release notes shown once at the first login into a new
//! version, via nami-whats-new.service. Notes are built into nami; nothing is fetched. Skipped at
//! the very first login and while the system hasn't restarted into nami's version.

use gpui::prelude::*;
use gpui::{div, rgb, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Window};

use crate::look::{button, px, text, Stop};
use crate::ui::color;

/// Notes are None when empty.
pub fn notes() -> Option<(String, Option<String>)> {
    #[derive(serde::Deserialize)]
    struct Said {
        version: String,
        notes: Option<String>,
    }
    let said: Said = crate::nami::json(&["self-update", "--notes", "--json"]).ok()?;
    Some((said.version, said.notes.filter(|n| !n.trim().is_empty())))
}

/// This version and the notes of each release since `seen`, the newest first.
fn notes_after(seen: Option<&str>) -> Option<(String, Vec<(String, String)>)> {
    #[derive(serde::Deserialize)]
    struct Release {
        version: String,
        notes: String,
    }
    #[derive(serde::Deserialize)]
    struct Said {
        version: String,
        releases: Vec<Release>,
    }
    if let Some(seen) = seen
        && let Ok(said) = crate::nami::json::<Said>(&["self-update", "--notes", "--json", "--since", seen])
        && !said.releases.is_empty()
    {
        return Some((said.version, said.releases.into_iter().map(|r| (r.version, r.notes)).collect()));
    }
    notes().map(|(v, n)| (v.clone(), n.map(|n| (v, n)).into_iter().collect()))
}

fn seen() -> Option<String> {
    std::fs::read_to_string(seen_file()).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

fn state_dir() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| home.join(".local/state")).join("nami")
}

/// Holds the version last shown or marked seen.
fn seen_file() -> std::path::PathBuf {
    state_dir().join("whats-new-seen")
}

fn remember(version: &str) {
    let _ = std::fs::create_dir_all(state_dir());
    let _ = std::fs::write(seen_file(), format!("{version}\n"));
}

#[derive(Debug, PartialEq)]
enum Due {
    Show,
    Remember,
    Nothing,
}

/// `started`: the booted version (/run/nami-update/started). `welcomed`: the welcome was shown.
fn due_of(version: &str, has_notes: bool, seen: Option<&str>, welcomed: bool, started: Option<&str>) -> Due {
    if started.is_some_and(|s| s != version) {
        return Due::Nothing;
    }
    if seen == Some(version) {
        return Due::Nothing;
    }
    // First login or no notes: just mark seen.
    if !welcomed || !has_notes {
        return Due::Remember;
    }
    Due::Show
}

/// ExecCondition: exit 1 makes systemd skip the service rather than fail. Runs before
/// nami-welcome.service, so at first login `welcomed` doesn't exist yet.
pub fn command(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("--whats-new-due") {
        return false;
    }
    let Some((version, notes)) = notes() else { std::process::exit(1) };
    // Notes for nami alone (no namiOS part) aren't shown here.
    let notes = notes.filter(|n| !sections(n).is_empty());
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let seen = seen();
    let started = read("/run/nami-update/started".into());
    let welcomed = state_dir().join("welcomed").exists();
    match due_of(&version, notes.is_some(), seen.as_deref(), welcomed, started.as_deref()) {
        Due::Show => std::process::exit(0),
        Due::Remember => {
            remember(&version);
            std::process::exit(1)
        }
        Due::Nothing => std::process::exit(1),
    }
}

/// `heading` is None for text before the first heading.
#[derive(Debug, PartialEq)]
pub struct Section {
    pub heading: Option<String>,
    pub lines: Vec<Line>,
}

#[derive(Debug, PartialEq)]
pub enum Line {
    Said(String),
    Point(String),
}

/// Intro first, then the `## namiOS` and `## namiOS: …` sections (prefix stripped); nami's own
/// sections are left out. `**` and backticks stripped; Markdown isn't rendered.
pub fn sections(notes: &str) -> Vec<Section> {
    let plain = |t: &str| t.replace("**", "").replace('`', "");
    let mut all: Vec<Section> = vec![Section { heading: None, lines: Vec::new() }];
    for l in notes.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(h) = l.strip_prefix("## ").or_else(|| l.strip_prefix("### ")) {
            all.push(Section { heading: Some(plain(h)), lines: Vec::new() });
        } else if let Some(h) = l.strip_prefix("# ") {
            let _ = h;
        } else if let Some(p) = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) {
            all.last_mut().unwrap().lines.push(Line::Point(plain(p)));
        } else {
            all.last_mut().unwrap().lines.push(Line::Said(plain(l)));
        }
    }
    all.retain(|s| !s.lines.is_empty());
    let ours = |s: &Section| s.heading.as_deref().is_some_and(|h| h.starts_with("namiOS"));
    let (first, rest): (Vec<Section>, Vec<Section>) = all.into_iter().partition(|s| s.heading.is_none());
    let mut namios: Vec<Section> = rest.into_iter().filter(ours).collect();
    for s in &mut namios {
        if let Some(h) = s.heading.as_mut() {
            if let Some(after) = h.strip_prefix("namiOS:").map(str::trim).filter(|a| !a.is_empty()) {
                let mut c = after.chars();
                *h = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
            }
        }
        // A plain "namiOS" heading says nothing in namiOS's own window.
        if s.heading.as_deref().map(str::trim) == Some("namiOS") {
            s.heading = None;
        }
    }
    first.into_iter().chain(namios).collect()
}

pub struct WhatsNew {
    version: String,
    /// Each release's, the newest first: several when some were skipped.
    releases: Vec<(String, Vec<Section>)>,
    /// The notes come from `nami self-update --notes`, read off the UI thread.
    loading: bool,
    /// The window's title has the version.
    titled: bool,
    focus: FocusHandle,
}

impl WhatsNew {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let (version, notes) = cx.background_executor().spawn(async { notes_after(seen().as_deref()).unwrap_or_default() }).await;
            // Mark seen up front, so it isn't shown again however it's closed.
            if !version.is_empty() {
                remember(&version);
            }
            let _ = this.update(cx, |w, cx| {
                w.releases = notes.into_iter().map(|(v, n)| (v, sections(&n))).filter(|(_, s)| !s.is_empty()).collect();
                w.version = version;
                w.loading = false;
                cx.notify();
            });
        })
        .detach();
        WhatsNew { version: String::new(), releases: Vec::new(), loading: true, titled: false, focus: cx.focus_handle() }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    pub fn title(&self) -> String {
        if self.version.is_empty() { "What's New in namiOS".into() } else { format!("What's New in namiOS {}", self.version) }
    }
}

fn line(l: &Line) -> Div {
    match l {
        Line::Said(t) => div().text_size(px(text::BODY)).line_height(px(21.)).child(t.clone()),
        Line::Point(t) => div()
            .flex()
            .gap(px(10.))
            .text_size(px(text::BODY))
            .line_height(px(21.))
            .child(div().flex_none().text_color(rgb(color::muted())).child("•"))
            .child(div().flex_1().min_w_0().child(t.clone())),
    }
}

impl Render for WhatsNew {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The version comes with the notes, after the window opens: its title then too.
        if !self.loading && !self.titled {
            self.titled = true;
            window.set_window_title(&self.title());
        }
        let mut body = div().flex().flex_col().gap(px(20.)).px(px(36.)).pb(px(24.));
        if self.loading {
            body = body.child(crate::motion::looking("whats-new-looking", "Loading…"));
        } else if self.releases.is_empty() {
            body = body.child(div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child("This version came without release notes."));
        }
        for (at, (version, sections)) in self.releases.iter().enumerate() {
            // One release: the window's title has its version.
            if self.releases.len() > 1 {
                let top = if at == 0 { div() } else { div().pt(px(20.)).border_t_1().border_color(rgb(color::line())) };
                body = body.child(top.text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(format!("namiOS {version}")));
            }
            for (i, s) in sections.iter().enumerate() {
                let mut part = div().flex().flex_col().gap(px(8.));
                match &s.heading {
                    Some(h) => part = part.child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(h.clone())),
                    None if i == 0 => {
                        body = body.child(div().text_size(px(text::BODY + 1.)).line_height(px(23.)).text_color(rgb(color::muted())).children(s.lines.iter().map(|l| match l {
                            Line::Said(t) | Line::Point(t) => div().child(t.clone()),
                        })));
                        continue;
                    }
                    None => {}
                }
                body = body.child(part.children(s.lines.iter().map(line)));
            }
        }
        let go_on = button("whats-new-continue", "Continue", true, true).stop(cx).on_click(cx.listener(|_, _, window, _| window.remove_window()));
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(|_: &crate::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::FocusPrev, window, cx| window.focus_prev(cx))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, _| {
                let on_window = this.focus.is_focused(window);
                match e.keystroke.key.as_str() {
                    "escape" => window.remove_window(),
                    "enter" if on_window => window.remove_window(),
                    _ => {}
                }
            }))
            .bg(rgb(color::panel()))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .px(px(36.))
                    .pt(px(30.))
                    .pb(px(18.))
                    .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child("namiOS was updated"))
                    .child(div().text_size(px(text::DIALOG)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(self.title())),
            )
            .child(div().id("whats-new-notes").flex_1().min_h_0().overflow_y_scroll().child(body))
            .child(div().flex_none().h(px(1.)).bg(rgb(color::line())))
            .child(div().flex_none().flex().justify_end().px(px(crate::look::shape::GUTTER)).py(px(14.)).child(go_on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_for_each_version_and_never_at_the_first_login() {
        assert_eq!(due_of("0.23.0", true, Some("0.22.11"), true, Some("0.23.0")), Due::Show);
        assert_eq!(due_of("0.23.0", true, Some("0.23.0"), true, Some("0.23.0")), Due::Nothing);
        // No seen file: shown.
        assert_eq!(due_of("0.23.0", true, None, true, None), Due::Show);
        assert_eq!(due_of("0.23.0", true, None, false, Some("0.23.0")), Due::Remember);
        assert_eq!(due_of("0.23.0", false, Some("0.22.11"), true, None), Due::Remember);
        assert_eq!(due_of("0.23.0", true, Some("0.22.11"), true, Some("0.22.11")), Due::Nothing);
    }

    #[test]
    fn notes_as_sections_namios_first() {
        let notes = "namiOS has a new look.\n\n## Installing\n- On Fedora **Atomic**.\n\n## namiOS: the menu bar\n- The menu bar is clear.\n- Right-click the `Dock`.\n\n## namiOS: Settings\nCalmer.\n";
        let s = sections(notes);
        let heads: Vec<Option<&str>> = s.iter().map(|s| s.heading.as_deref()).collect();
        // nami's own section (Installing) is left out.
        assert_eq!(heads, vec![None, Some("The menu bar"), Some("Settings")]);
        assert_eq!(s[0].lines, vec![Line::Said("namiOS has a new look.".into())]);
        assert_eq!(s[1].lines, vec![Line::Point("The menu bar is clear.".into()), Line::Point("Right-click the Dock.".into())]);
        assert_eq!(sections(""), vec![]);
        let s = sections("Intro.\n\n## namiOS\n- One.\n\n## nami\n- CLI.\n");
        assert_eq!(s.iter().map(|s| s.heading.clone()).collect::<Vec<_>>(), vec![None, None]);
        assert_eq!(s[1].lines, vec![Line::Point("One.".into())]);
    }

    #[test]
    fn the_release_notes_read_as_sections() {
        // Every real release note in docs/releases parses.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/releases");
        let mut n = 0;
        for f in std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "md")) {
            let s = sections(&std::fs::read_to_string(f.path()).unwrap());
            assert!(!s.is_empty(), "{}", f.path().display());
            n += 1;
        }
        assert!(n > 0);
    }
}
