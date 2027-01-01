//! The changes to user.nami and system.nami an agent prepared (changes.json in its draft), as the
//! person sees them before anything is changed: read, tried on a copy of the file, and checked.

use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

use gpui::prelude::*;
use gpui::{Context, Div, FontWeight, div, rgb};
use serde_json::Value;

use crate::Shell;
use crate::file_diff::{FileDiff, Mark};
use crate::look::{Stop as _, px, text};
use crate::pages::history;
use crate::ui::{color, pill};

pub const FILE: &str = "changes.json";
/// The person's file as it is, for the agent to read.
pub const NOW: &str = "now.nami";

const MOST: usize = 200;

/// Edits as `nami config json` takes them: one file's.
#[derive(Clone)]
pub struct Side {
    pub system: bool,
    pub edits: Value,
    diff: FileDiff,
}

#[derive(Clone, Default)]
pub struct Prepared {
    pub sides: Vec<Side>,
    /// The apps that come or go, as they're shown.
    apps: Vec<(Mark, crate::nami::Found)>,
    /// The person's desktop with the changes made, when they change how it looks.
    pub desktop: Option<std::sync::Arc<Desktop>>,
}

impl Prepared {
    pub fn is_empty(&self) -> bool {
        self.sides.is_empty()
    }

    pub fn edits(&self, system: bool) -> Option<Value> {
        self.sides.iter().find(|s| s.system == system).map(|s| s.edits.clone())
    }

    fn count(&self) -> usize {
        self.sides.iter().flat_map(|s| &s.diff.sections).map(|s| s.rows.len()).sum()
    }
}

/// What's in changes.json: `user` and `system`, each a list of edits; or the list alone, for user.nami.
fn edits_of(text: &str) -> Result<[Value; 2], String> {
    let all: Value = serde_json::from_str(text).map_err(|e| format!("{FILE} can't be read: {e}"))?;
    let (user, system) = match &all {
        Value::Array(_) => (all.clone(), Value::Null),
        Value::Object(o) if o.keys().all(|k| k == "user" || k == "system") => (all["user"].clone(), all["system"].clone()),
        _ => return Err(format!("{FILE} takes user and system.")),
    };
    let one = |v: Value| -> Result<Value, String> {
        let list = match v {
            Value::Null => Vec::new(),
            Value::Array(l) => l,
            _ => return Err(format!("{FILE}: user and system are lists of edits.")),
        };
        let good = |e: &Value| e.as_object().filter(|o| o.len() == 1).and_then(|o| o.iter().next()).is_some_and(|(k, b)| {
            ["set", "unset", "add", "remove", "replace"].contains(&k.as_str()) && b["path"].as_array().is_some_and(|p| !p.is_empty() && p.iter().all(Value::is_string))
        });
        if list.len() > MOST || !list.iter().all(good) {
            return Err(format!("{FILE}: an edit isn't one nami makes."));
        }
        Ok(Value::Array(list))
    };
    Ok([one(user)?, one(system)?])
}

/// The person's file for the agent: without passwords and secrets, nor what an environment
/// variable holds whose name says it's a key.
pub fn for_agent(text: &str) -> String {
    let key = |w: &str| { let w = w.trim_matches(['"', ':', '-']).to_ascii_uppercase(); ["TOKEN", "KEY", "SECRET", "PASS", "CREDENTIALS"].iter().any(|e| w.ends_with(e)) };
    crate::redact::without_secrets(text).lines().map(|l| {
        let words = l.trim_start();
        match words.split_once(char::is_whitespace) {
            Some((w, v)) if key(w) && !v.trim().is_empty() && v.trim() != "{" => format!("{}{w} <secret>\n", &l[..l.len() - words.len()]),
            _ => format!("{l}\n"),
        }
    }).collect()
}

/// Tried on copies of the files: what would change, or why it can't. Runs nami: call it off the
/// UI thread.
pub fn read(text: &str, user: &Path, system: &Path, admin: bool) -> Result<Prepared, String> {
    let [mine, computers] = edits_of(text)?;
    let mut out = Prepared::default();
    let scratch = Scratch::new()?;
    let mut then = None;
    for (edits, file, is_system) in [(mine, user, false), (computers, system, true)] {
        if edits.as_array().is_none_or(Vec::is_empty) {
            continue;
        }
        if is_system && !admin {
            return Err("It changes this computer for everyone, which only an administrator can do.".into());
        }
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("user.nami");
        let before = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let copy = scratch.0.join(name);
        std::fs::write(&copy, &before).map_err(|e| e.to_string())?;
        let done = crate::bounded::told(crate::nami::nami().args(["config", "json", "-", "--file"]).arg(&copy), &edits.to_string(), std::time::Duration::from_secs(30)).ok_or("nami didn't answer")?;
        if !done.status.success() {
            return Err(crate::nami::said(&done.stderr));
        }
        let after = std::fs::read_to_string(&copy).map_err(|e| e.to_string())?;
        let base = file.parent().unwrap_or(Path::new("/"));
        // (What was wrong before isn't the agent's.)
        let was: Vec<String> = crate::nami::check(&before, name, base)?.into_iter().map(|p| p.message).collect();
        if let Some(p) = crate::nami::check(&after, name, base)?.into_iter().find(|p| p.severity == "error" && !was.contains(&p.message)) {
            return Err(p.said());
        }
        if !is_system {
            then = Some(after.clone());
        }
        let diff = crate::file_diff::file(name, &before, &after, "now", "then");
        if let Some(why) = &diff.unreadable {
            return Err(why.clone());
        }
        if !diff.raw.is_empty() {
            out.sides.push(Side { system: is_system, edits, diff });
        }
    }
    let attrs: Vec<(Mark, String)> = out.sides.iter().flat_map(|s| &s.diff.sections).filter(|s| is_apps(s)).flat_map(|s| &s.rows).filter(|r| r.item && r.path.len() == 2 && r.mark != Mark::Changed).map(|r| (r.mark, r.path[1].clone())).collect();
    let found = crate::nami::names(&attrs.iter().map(|a| a.1.clone()).collect::<Vec<_>>());
    out.apps = attrs.into_iter().filter_map(|(mark, attr)| Some((mark, found.iter().find(|f| f.attr == attr)?.clone()))).collect();
    let seen = |r: &crate::file_diff::Row| r.path.len() > 1 && r.path[0] == "namios" && ["appearance", "bar", "dock", "widgets", "components", "plugins"].contains(&r.path[1].as_str());
    if out.sides.iter().filter(|s| !s.system).flat_map(|s| &s.diff.sections).flat_map(|s| &s.rows).any(seen) {
        out.desktop = then.and_then(|t| Desktop::read(&t)).map(Into::into);
    }
    Ok(out)
}

/// A desktop that isn't the one in use: what user.nami's `namios` would be, and its wallpaper.
pub struct Desktop {
    /// The whole user.nami, for the desktop itself to show.
    pub text: String,
    pub namios: Value,
    pub dark: bool,
    pub wall: Option<std::sync::Arc<gpui::RenderImage>>,
}

impl Desktop {
    fn read(text: &str) -> Option<Desktop> {
        let namios = serde_json::to_value(crate::nami::yaml(text).ok()?).ok()?["namios"].clone();
        let look = &namios["appearance"];
        let dark = match look["look"].as_str() {
            Some("light") => false,
            Some("dark") => true,
            _ => super::preferences::is_dark(),
        };
        let said = look["wallpaper"].as_str().map(crate::wall::named).unwrap_or_else(|| crate::wall::of_design(&crate::designs::of(crate::designs::named(look))));
        let (picture, own) = crate::wall::plain(&said);
        let wall = crate::wall::with_effect(&crate::wall::shown_for(picture, dark), look["wallpaper-effect"].as_str().or(own));
        Some(Desktop { text: text.into(), dark, wall: crate::wall::preview(Path::new(&wall), 1520, 640), namios })
    }

    pub fn design(&self) -> crate::designs::Design {
        crate::designs::of(crate::designs::named(&self.namios["appearance"]))
    }

    /// Everything drawn while it's held is drawn as it would be there.
    fn worn(&self) -> Worn {
        let look = &self.namios["appearance"];
        let had = Worn { dark: color::DARK.load(Relaxed), high: color::HIGH_CONTRAST.load(Relaxed), scale: crate::look::scale(), _design: crate::designs::as_if(&self.design()) };
        color::DARK.store(self.dark, Relaxed);
        crate::themes::apply(look["theme"].as_str(), look["accent"].as_str(), crate::designs::named(look));
        crate::look::set_scale(crate::look::scale_of(look["text-size"].as_str()));
        had
    }

    /// What `draw` makes, in that look: made, laid out and painted so, with the views in it.
    pub fn drawn(self: &std::sync::Arc<Self>, draw: impl FnOnce() -> Div) -> InLook {
        let _worn = self.worn();
        InLook(self.clone(), draw().into_any_element())
    }
}

/// The look there was, back when it's dropped. (Its design and colors are put back by `_design`.)
struct Worn {
    dark: bool,
    high: bool,
    scale: f32,
    _design: crate::designs::AsIf,
}

impl Drop for Worn {
    fn drop(&mut self) {
        color::DARK.store(self.dark, Relaxed);
        color::HIGH_CONTRAST.store(self.high, Relaxed);
        crate::look::set_scale(self.scale);
    }
}

pub struct InLook(std::sync::Arc<Desktop>, gpui::AnyElement);

impl IntoElement for InLook {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for InLook {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&gpui::GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut gpui::Window, cx: &mut gpui::App) -> (gpui::LayoutId, ()) {
        let _worn = self.0.worn();
        (self.1.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&gpui::GlobalElementId>, _: Option<&gpui::InspectorElementId>, _: gpui::Bounds<gpui::Pixels>, _: &mut (), window: &mut gpui::Window, cx: &mut gpui::App) {
        let _worn = self.0.worn();
        self.1.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&gpui::GlobalElementId>, _: Option<&gpui::InspectorElementId>, _: gpui::Bounds<gpui::Pixels>, _: &mut (), _: &mut (), window: &mut gpui::Window, cx: &mut gpui::App) {
        let _worn = self.0.worn();
        self.1.paint(window, cx);
    }
}

fn is_apps(s: &crate::file_diff::Section) -> bool {
    s.key.first().is_some_and(|k| k == "packages")
}

/// A folder of its own, gone with it.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let at = std::env::var_os("XDG_RUNTIME_DIR").map(Into::into).unwrap_or_else(std::env::temp_dir).join(format!("nami-prepared-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&at).map_err(|e| format!("{}: {e}", at.display()))?;
        Ok(Scratch(at))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A change in two: what it is, and what it will be.
fn in_short(g: &Shell, s: &crate::file_diff::Section, r: &crate::file_diff::Row) -> (String, String) {
    let at: Vec<&str> = r.path.iter().map(String::as_str).collect();
    let Some(to) = r.to.as_deref().filter(|_| r.mark != Mark::Removed) else { return (history::row_text(g, s, r), "Remove".into()) };
    if r.item {
        return (history::row_text(g, s, r), "Add".into());
    }
    let first_up = |w: &str| w.chars().next().map(|c| c.to_uppercase().collect::<String>() + &w[c.len_utf8()..]).unwrap_or_default();
    match at[..] {
        ["namios", "appearance", "accent"] => return ("Accent".into(), crate::themes::ACCENTS.iter().find(|a| a.0 == to).map_or(to, |a| a.1).into()),
        ["namios", "appearance", "style"] => return ("Style".into(), crate::designs::of(Some(to)).name),
        ["namios", "appearance", "theme"] => return ("Theme".into(), first_up(to)),
        ["namios", "appearance", "wallpaper"] => return ("Wallpaper".into(), first_up(&Path::new(to).file_stem().unwrap_or_default().to_string_lossy().replace(['-', '_'], " "))),
        _ => {}
    }
    if let Some((label, then)) = super::preferences::in_words(&r.path, to) {
        return (label.into(), first_up(&then));
    }
    // (As in history, in two: the name, and what it is now.)
    let said = history::row_text(g, s, &crate::file_diff::Row { mark: Mark::Added, from: None, ..r.clone() });
    said.split_once(": ").map_or((said.clone(), "Set".into()), |(a, b)| (a.into(), b.into()))
}

/// The apps with their icons, the rest in words, and the files' lines when asked for.
pub fn shown(g: &Shell, p: &Prepared, lines: bool, cx: &mut Context<Shell>) -> Div {
    let quiet = |s: &str| div().text_size(px(text::META)).text_color(rgb(color::muted())).child(s.to_string());
    let tiles = p.apps.iter().map(|(mark, f)| {
        div().min_w_0().p(px(14.)).flex().items_center().gap(px(12.)).rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push())
            .child(crate::ui::app_icon(f, 44.))
            .child(div().flex_1().min_w_0().child(div().truncate().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(f.title.clone().unwrap_or_else(|| g.app_name(&f.attr)))).child(quiet(if *mark == Mark::Added { "Install" } else { "Remove" })))
    }).collect::<Vec<_>>();
    let drawn = |r: &crate::file_diff::Row| r.item && r.path.len() == 2 && p.apps.iter().any(|(m, f)| *m == r.mark && f.attr == r.path[1]);
    let rest = p.sides.iter().flat_map(|side| side.diff.sections.iter().flat_map(move |s| s.rows.iter().map(move |r| (side.system, s, r)))).filter(|(_, s, r)| !(is_apps(s) && drawn(r))).map(|(system, s, r)| {
        let (name, then) = in_short(g, s, r);
        let whose = if system { " for everyone" } else { "" };
        div().min_w_0().flex().items_baseline().gap(px(10.))
            .child(div().flex_1().min_w_0().truncate().text_size(px(text::META)).text_color(rgb(color::muted())).child(format!("{name}{whose}")))
            .child(div().flex_none().max_w(px(190.)).truncate().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(then))
    }).collect::<Vec<_>>();
    let n = p.count();
    let foot = div().flex().items_center().gap(px(8.)).child(div().flex_1().child(quiet(&if n == 1 { "1 change".to_string() } else { format!("{n} changes") })))
        .child(pill("prepared-lines".into(), if lines { "Hide File" } else { "Show File" }, false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
            g.os.studio.lines ^= true;
            cx.notify();
        })));
    let files = lines.then(|| p.sides.iter().map(|s| {
        let raw: Vec<&str> = s.diff.raw.lines().filter(|l| !l.starts_with("---") && !l.starts_with("+++") && !l.starts_with("@@")).collect();
        div().flex().flex_col().gap(px(4.)).child(quiet(&s.diff.file)).child(history::raw_lines(&raw.join("\n")))
    }).collect::<Vec<_>>());
    div().flex().flex_col().gap(px(10.))
        .when(!tiles.is_empty(), |d| d.child(crate::fit::grid(200., 10., 3).children(tiles)))
        .when(!rest.is_empty(), |d| d.child(div().py(px(4.)).child(crate::fit::grid(230., 28., 2).gap_y(px(10.)).children(rest))))
        .child(foot)
        .children(files.into_iter().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_are_lists_of_what_nami_makes() {
        let add = r#"{"add": {"path": ["packages"], "value": "blender"}}"#;
        let [user, system] = edits_of(&format!("[{add}]")).unwrap();
        assert_eq!((user.as_array().unwrap().len(), system.as_array().unwrap().len()), (1, 0));
        let [user, system] = edits_of(&format!(r#"{{"system": [{add}, {add}]}}"#)).unwrap();
        assert_eq!((user.as_array().unwrap().len(), system.as_array().unwrap().len()), (0, 2));
        for bad in ["", "3", r#"{"root": []}"#, r#"{"user": "x"}"#, r#"[{"run": {"path": ["a"]}}]"#, r#"[{"set": {"path": []}}]"#, r#"[{"set": {"path": ["a"]}, "add": {"path": ["a"]}}]"#, r#"[{"set": {"path": [1]}}]"#] {
            assert!(edits_of(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_desktop_as_it_would_be() {
        let d = Desktop::read("user ada {\n\tnamios {\n\t\tappearance {\n\t\t\tlook \"light\"\n\t\t\tstyle \"paper\"\n\t\t\taccent \"teal\"\n\t\t\ttext-size \"large\"\n\t\t}\n\t\tbar {\n\t\t\tposition \"bottom\"\n\t\t}\n\t}\n}\n").unwrap();
        assert!(!d.dark && d.design().id == "paper" && d.namios["bar"]["position"] == "bottom");
    }

    #[test]
    fn an_agent_reads_no_secrets() {
        let said = for_agent("user ada {\n\tenvironment {\n\t\tEDITOR \"nvim\"\n\t\tGITHUB_TOKEN \"ghp_1\"\n\t\tOPENAI_API_KEY \"sk-2\"\n\t}\n\tpassword \"hunter\"\n\tmail secret \"age1\"\n}\n");
        assert!(said.contains("EDITOR \"nvim\"") && said.contains("GITHUB_TOKEN <secret>"), "{said}");
        for hidden in ["ghp_1", "sk-2", "hunter", "age1"] {
            assert!(!said.contains(hidden), "{hidden} in {said}");
        }
    }
}
