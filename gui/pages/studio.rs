//! Settings › Appearance's studio: a small desktop that shows the look as it is, the designs to
//! start from, the parts a design is made of, and an agent that writes one, or a component. What
//! the agent writes is a draft in a folder of its own: seen here and on the desktop as it's saved
//! (`draft` on the desktop's socket), then kept or discarded.

use std::io::{BufRead, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, Entity, FontWeight, div, relative, rgb, rgba};
use serde_json::{Value, json};

use super::choice_art::{caption, drawn, ringed};
use super::component_tool::{Scratch, trial_time};
use super::setup::set_now;
use crate::component_files::{self, Component, From};
use crate::component_run::{Functions, Place, Trial};
use crate::component_view::ComponentView;
use crate::designs::{self, Design, Line, Shadow, Surface};
use crate::look::{Buttons, Fields, Lists, Motion, Sliders, Spacing, Switches};
use crate::input::TextInput;
use crate::look::{Press as _, Stop as _, px, text};
use crate::themes::{self, Theme};
use crate::ui::{color, pill, push_button, setting_card as card, setting_row as row};
use crate::{Problem, Shell};

const DESIGN: &[&str] = &["namios", "appearance", "design"];
/// How often a draft's files are looked at.
const LOOK: Duration = Duration::from_millis(300);
/// Asked for with a press, to start from.
const IDEAS: [(&str, &str); 4] = [
    ("Warm paper", "A calm look like warm paper: cream surfaces, fine brown lines, titles in a serif"),
    ("Night terminal", "A dark look like a terminal: square corners, a monospaced font, green as the accent"),
    ("Large clock", "A large thin clock in the middle of the screen, with the day under it"),
    ("Round Dock", "A Dock on a quarter circle in the bottom right corner"),
];
/// The fonts namiOS has, by the name shown.
const FONTS: &[(&str, &str)] = &[("Geist", "Geist"), ("Inter", "Inter"), ("Figtree", "Figtree"), ("Hanken Grotesk", "Hanken"), ("Roboto", "Roboto"), ("Barlow", "Barlow"), ("Bricolage Grotesque", "Bricolage"), ("Jost", "Jost"), ("Nunito", "Nunito"), ("Work Sans", "Work Sans"), ("Geist Mono", "Mono")];
const TITLES: &[(&str, &str)] = &[("Geist", "Geist"), ("Inter", "Inter"), ("Figtree", "Figtree"), ("Roboto", "Roboto"), ("Barlow", "Barlow"), ("Bricolage Grotesque", "Bricolage"), ("Jost", "Jost"), ("Nunito", "Nunito"), ("Work Sans", "Work Sans"), ("Geist Mono", "Mono"), ("Source Serif 4", "Serif")];
const CORNERS: &[(&str, &str)] = &[("0", "Square"), ("0.5", "Small"), ("1", "Medium"), ("1.4", "Large"), ("1.8", "Round")];

/// What an agent is told with what's wanted.
const TASK: &str = r##"You change how a namiOS desktop looks. Write files in this folder only; the person sees them on their desktop each time one is saved, so write early, then improve. Decide from what they want which files it takes:

1. A look (surfaces, lines, corners, fonts, controls, colors): design.nami.

design "Name" {
	surface solid      // glass, clear or solid
	line fine          // none, fine or strong
	shadow soft        // none, soft, deep or hard
	corners 1          // 0 (square) to 2
	font "Inter"       // Geist, Inter, Figtree, Hanken Grotesk, Roboto, Barlow, Bricolage Grotesque, Jost, Nunito, Work Sans, Geist Mono, or an installed font
	headings "Inter"   // the same, or Source Serif 4
	buttons soft       // soft, tonal, outlined or plain
	switches compact   // compact, wide, outlined or square
	sliders knob       // knob, thick, bar or thin
	fields boxed       // boxed, filled or line
	lists grouped      // grouped, separate or plain
	spacing normal     // compact, normal or roomy
	motion calm        // none, calm or springy
	colors {
		light {
			text "#18181b"
			muted "#66666f"
			panel "#ffffff"
			ground "#fafafa"
			soft "#f4f4f5"
			line "#e4e4e7"
			fill "#18181b"      // the accent
			on-text "#ffffff"   // on the accent
		}
		dark {
			// the same eight
		}
	}
}

When only the colors change, write theme.nami instead: theme "Name", with light and dark as in colors.

`fill` is what is selected or pressed, and `on-text` the text on it. `nami check design.nami` and `nami check theme.nami` find no problem before you finish: they also say where text has less contrast than 4.5:1. Look at both pictures of `nami component preview . --design design.nami --both --screenshot preview.png` (with `--theme theme.nami` when there is one).

2. A part of the desktop (a clock, a Dock, a bar, a widget): component.nami, with the namios-components skill. `nami component functions` lists what it can use. Before you finish, `nami component check .` passes, says no `design:` line you can't explain, and you have looked at both pictures of `nami component preview . --both --screenshot preview.png`, against the skill's Design rules.

Finish with one short sentence that says what you made. What the person wants:

"##;

/// A part of the desktop, as the preview has it.
#[derive(Clone, PartialEq, Debug)]
enum Piece {
    Bar,
    Dock,
    ControlCenter,
    /// As they arrive.
    Notifications,
    Search,
    Switcher,
    AllApps,
    Calendar,
    /// After a volume or brightness key.
    Level,
    LockScreen,
    /// The bar's middle, with what goes on.
    Island,
    /// By its place among the items.
    Widget(usize),
    /// One that stands on the screen, by its folder.
    Component(String),
}

/// A component on the desktop, as it's drawn in the preview.
struct Standing {
    component: Component,
    piece: Piece,
    view: Entity<ComponentView>,
    _data: Scratch,
}

#[derive(Default)]
pub struct Studio {
    /// More Designs is open.
    more: bool,
    picked: Option<Piece>,
    /// Those that stand on the screen, as they're drawn in the preview.
    standing: Vec<Standing>,
    standing_of: Option<Vec<Component>>,
    /// The screen's size.
    screen: (f32, f32),
    want: Option<Entity<TextInput>>,
    draft: Option<Draft>,
    agent: Option<Agent>,
    /// The agent's conversation about this draft, which the next request goes on with.
    session: Option<String>,
    runs: u64,
    doing: String,
    /// The wallpaper, by its name and whether the desktop is dark.
    wall: Option<Arc<gpui::RenderImage>>,
    wall_of: Option<(String, bool)>,
}

struct Agent {
    /// Its process group.
    group: i32,
    run: u64,
}

struct Draft {
    dir: PathBuf,
    /// The component it's a new version of.
    of: Option<Component>,
    component: Option<Component>,
    face: Option<(Entity<ComponentView>, Scratch)>,
    design: Option<Design>,
    theme: Option<Theme>,
    wrong: Vec<String>,
    stamps: [Option<SystemTime>; 3],
    /// The desktop shows the draft for as long as this is open.
    shown: Option<UnixStream>,
}

impl Draft {
    fn is_empty(&self) -> bool {
        self.component.is_none() && self.design.is_none() && self.theme.is_none()
    }
}

impl Studio {
    fn stop(&mut self) {
        if let Some(a) = self.agent.take() {
            // SAFETY: a signal to the group this started.
            unsafe { libc::kill(-a.group, libc::SIGTERM) };
        }
    }

    fn discard(&mut self) {
        self.stop();
        if let Some(d) = self.draft.take() {
            let _ = std::fs::remove_dir_all(&d.dir);
        }
        self.session = None;
        self.doing.clear();
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.discard();
    }
}

enum Heard {
    Session(String),
    Doing(String),
    Ended(Result<String, String>),
}

/// One line of the agent's, as Claude Code writes them with `--output-format stream-json`.
fn heard(line: &str) -> Vec<Heard> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    let mut out = Vec::new();
    if let Some(s) = v["session_id"].as_str().filter(|_| v["type"] == "system") {
        out.push(Heard::Session(s.to_string()));
    }
    if v["type"] == "result" {
        let said = v["result"].as_str().unwrap_or_default().trim().to_string();
        out.push(Heard::Ended(if v["is_error"] == true { Err(if said.is_empty() { "It ended with an error.".into() } else { said }) } else { Ok(said) }));
    }
    for part in v["message"]["content"].as_array().into_iter().flatten().filter(|p| v["type"] == "assistant" && p["type"] == "tool_use") {
        let file = part["input"]["file_path"].as_str().and_then(|f| Path::new(f).file_name()?.to_str()).unwrap_or("a file");
        let command = part["input"]["command"].as_str().unwrap_or_default();
        out.push(Heard::Doing(match part["name"].as_str().unwrap_or_default() {
            "Write" | "Edit" | "MultiEdit" => format!("Writing {file}…"),
            "Read" if file.ends_with(".png") => "Looking at the picture…".into(),
            "Bash" if command.contains("component check") || command.contains("nami check") => "Checking…".into(),
            "Bash" if command.contains("component preview") => "Drawing a picture…".into(),
            _ => "Reading…".into(),
        }));
    }
    out
}

/// The person's agent, which may write in the draft's folder and run nami's tools for what's drafted.
fn agent(dir: &Path, session: Option<&str>) -> std::process::Command {
    let mut c = std::process::Command::new("claude");
    c.args(["-p", "--output-format", "stream-json", "--verbose", "--permission-mode", "acceptEdits"]);
    c.args(["--allowedTools", "Skill,Read,Edit,Write,Glob,Grep,Bash(nami check:*),Bash(nami component check:*),Bash(nami component preview:*),Bash(nami component functions:*)"]);
    if let Some(s) = session {
        c.args(["--resume", s]);
    }
    c.current_dir(dir).env("NAMI_AGENT", "claude-code").env("NAMI_NONINTERACTIVE", "1");
    c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).process_group(0);
    c
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        // (A package's are links into nami's store.)
        let (at, to) = (e.path(), to.join(e.file_name()));
        if at.is_dir() { copy(&at, &to)? } else { std::fs::write(&to, std::fs::read(&at)?)? }
    }
    Ok(())
}

/// A file's or folder's name from what it's called.
fn word(name: &str) -> String {
    let w: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let w = w.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if w.is_empty() || crate::bar_items::is_item(&w) { format!("my-{w}").trim_end_matches('-').to_string() } else { w }
}

/// `name`, or with a number when that's taken.
fn free(name: &str, taken: impl Fn(&str) -> bool) -> std::io::Result<String> {
    (1..100).map(|n| if n == 1 { name.to_string() } else { format!("{name}-{n}") }).find(|id| !taken(id)).ok_or_else(|| std::io::Error::other("there are a hundred of that name"))
}

/// Puts a draft's component among the person's; its name there. The version it replaces is kept
/// beside the drafts.
fn place(draft: &Path, name: &str, of: Option<&Component>, own: &Path, before: &Path) -> std::io::Result<String> {
    std::fs::create_dir_all(own)?;
    let id = match of.filter(|c| c.from == From::Own) {
        Some(c) => {
            std::fs::create_dir_all(before)?;
            let when = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            std::fs::rename(own.join(&c.id), before.join(format!("{}-{when}", c.id)))?;
            c.id.clone()
        }
        None => free(&word(name), |id| own.join(id).symlink_metadata().is_ok())?,
    };
    for left in ["design.nami", "theme.nami"].map(|f| draft.join(f)) {
        let _ = std::fs::remove_file(left);
    }
    for picture in std::fs::read_dir(draft)?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("preview") && e.path().extension().is_some_and(|x| x == "png")) {
        let _ = std::fs::remove_file(picture.path());
    }
    std::fs::rename(draft, own.join(&id))?;
    Ok(id)
}

fn drafts() -> PathBuf {
    component_files::own_folder().with_file_name("drafts")
}

/// Drafts of a Settings that was stopped, a week after they were last written to.
fn sweep(drafts: &Path, but: &Path) {
    for old in std::fs::read_dir(drafts).into_iter().flatten().flatten().filter(|e| e.path() != but) {
        let name = old.file_name().to_string_lossy().into_owned();
        let running = name.split('-').next().is_some_and(|pid| pid.parse::<u32>().is_err() || Path::new("/proc").join(pid).exists());
        let week = old.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|e| e > Duration::from_secs(7 * 86400)));
        if week && !running {
            let _ = std::fs::remove_dir_all(old.path());
        }
    }
}

/// What Settings itself is drawn with, after a draft or a design's file changed.
fn show_look(g: &mut Shell, cx: &mut Context<Shell>) {
    let draft = g.os.studio.draft.as_ref();
    designs::draft(draft.and_then(|d| d.design.clone()));
    themes::draft(draft.and_then(|d| d.theme.as_ref()));
    crate::follow_look(&g.user, cx);
    cx.refresh_windows();
}

/// Starts a draft: a new one, or a new version of a component.
pub fn start(g: &mut Shell, of: Option<Component>, cx: &mut Context<Shell>) {
    g.os.studio.discard();
    let s = &mut g.os.studio;
    s.runs += 1;
    let dir = drafts().join(format!("{}-{}", std::process::id(), s.runs));
    sweep(&drafts(), &dir);
    let made = match &of {
        Some(c) => copy(&c.dir, &dir),
        None => std::fs::create_dir_all(&dir),
    };
    if let Err(e) = made {
        g.problem = Some(Problem::of("Couldn't start a draft.", format!("{}: {e}", dir.display())));
        return cx.notify();
    }
    s.draft = Some(Draft { dir: dir.clone(), of, component: None, face: None, design: None, theme: None, wrong: Vec::new(), stamps: [None; 3], shown: None });
    look(g, cx);
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(LOOK).await;
            let goes_on = this.update(cx, |g, cx| {
                let here = g.os.studio.draft.as_ref().is_some_and(|d| d.dir == dir);
                if here {
                    look(g, cx);
                }
                here
            });
            if !goes_on.unwrap_or(false) {
                return;
            }
        }
    })
    .detach();
    cx.notify();
}

/// Reads the draft again once a file of it has changed. One with a mistake leaves the last good one.
fn look(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(d) = &mut g.os.studio.draft else { return };
    let files = [component_files::file_in(&d.dir), d.dir.join("design.nami"), d.dir.join("theme.nami")];
    let stamps = [0, 1, 2].map(|i| std::fs::metadata(&files[i]).and_then(|m| m.modified()).ok());
    if stamps == d.stamps {
        return;
    }
    let component_changed = stamps[0] != d.stamps[0];
    d.stamps = stamps;
    d.wrong.clear();
    let read = |i: usize| std::fs::read_to_string(&files[i]).ok();
    let (design, theme) = (read(1), read(2));
    if stamps[0].is_some() {
        if let Some(c) = component_files::read_saying(d.dir.clone(), From::Own, &mut d.wrong) {
            d.component = Some(c);
        }
    }
    if let Some(t) = &design {
        match designs::from_text("draft", t) {
            Some(x) => d.design = Some(x),
            None => d.wrong.push("design.nami isn't a design yet.".into()),
        }
    }
    if let Some(t) = &theme {
        match themes::from_text("draft", t) {
            Some(x) => d.theme = Some(x),
            None => d.wrong.push("theme.nami isn't a theme yet: light and dark take all eight colors.".into()),
        }
    }
    if component_changed {
        d.face = d.component.clone().and_then(|c| {
            let place = super::component_gallery::drawn_as(&c)?.0;
            let (at, data) = (trial_time(&c.dir).ok()?, Scratch::pictured(&c.dir).ok()?);
            let trial = Trial { data: data.path().to_path_buf(), live: false, at, functions: Functions::Recorded };
            let view = cx.new(|cx| ComponentView::pictured(c, place, trial, cx));
            view.update(cx, |v, _| v.small = false);
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            Some((view, data))
        });
    }
    if !d.is_empty() {
        // (The connection before is closed after: the desktop goes from one version to the next.)
        d.shown = on_the_desktop(&json!({ "do": "draft", "dir": d.component.as_ref().map(|_| &d.dir), "of": d.of.as_ref().map(|c| &c.id), "design": design, "theme": theme }));
    }
    show_look(g, cx);
    cx.notify();
}

fn on_the_desktop(asks: &Value) -> Option<UnixStream> {
    let socket = Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?).join("nami-desktop.sock");
    let mut s = UnixStream::connect(socket).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    s.write_all(format!("{asks}\n").as_bytes()).ok()?;
    Some(s)
}

fn ask(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(field) = g.os.studio.want.clone() else { return };
    let want = field.read(cx).content.trim().to_string();
    if want.is_empty() || g.os.studio.agent.is_some() {
        return;
    }
    if g.os.studio.draft.is_none() {
        start(g, None, cx);
    }
    let Some(dir) = g.os.studio.draft.as_ref().map(|d| d.dir.clone()) else { return };
    let said = match (g.os.studio.session.is_some(), g.os.studio.picked.as_ref().and_then(|p| instead_of(g, p))) {
        (true, _) => want,
        (false, None) => format!("{TASK}{want}"),
        (false, Some(piece)) => format!("{TASK}{want}\n\n{piece}"),
    };
    let mut child = match agent(&dir, g.os.studio.session.as_deref()).spawn() {
        Ok(c) => c,
        Err(e) => {
            g.problem = Some(if e.kind() == std::io::ErrorKind::NotFound {
                Problem::of("Claude Code isn't installed.", format!("Any agent or editor can write the draft: design.nami, theme.nami or component.nami in {}. It's shown as it's saved.", dir.display()))
            } else {
                Problem::of("Claude Code didn't start.", e.to_string())
            });
            return cx.notify();
        }
    };
    let s = &mut g.os.studio;
    s.runs += 1;
    let run = s.runs;
    s.agent = Some(Agent { group: child.id() as i32, run });
    s.doing = "Starting…".into();
    field.update(cx, |w, cx| w.set(cx, ""));
    let (say, mut hear) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        if let Some(mut to) = child.stdin.take() {
            let _ = to.write_all(said.as_bytes());
        }
        let mut ended = false;
        for line in child.stdout.take().into_iter().flat_map(|o| std::io::BufReader::new(o).lines()).map_while(Result::ok) {
            for h in heard(&line) {
                ended |= matches!(h, Heard::Ended(_));
                let _ = say.unbounded_send(h);
            }
        }
        let _ = child.wait();
        if !ended {
            let _ = say.unbounded_send(Heard::Ended(Err("It ended without an answer. In a terminal, claude says why.".into())));
        }
    });
    cx.spawn(async move |this, cx| {
        while let Some(h) = hear.next().await {
            if this.update(cx, |g, cx| hear_one(g, h, run, cx)).is_err() {
                return;
            }
        }
    })
    .detach();
    cx.notify();
}

/// What the agent is told about the part that's picked. A component there is changed as a draft of it.
fn instead_of(g: &Shell, piece: &Piece) -> Option<String> {
    if g.os.studio.draft.as_ref().is_some_and(|d| d.of.is_some()) {
        return None;
    }
    Some(match piece {
        Piece::Bar => "It is for the menu bar: a component in its place, with `places { screen }` and a `screen` block that has `at top`, `stretch true`, `reserve true` and `replaces bar`.".into(),
        Piece::Dock => "It is for the Dock: a component in its place, with `places { dock }` and a `dock` block.".into(),
        Piece::ControlCenter => "It is for Control Center: a component in its place, with `places { control-center }` and a `view`.".into(),
        Piece::Notifications => "It is for the notifications as they arrive: a component in place of the banners, with `places { screen }`, `notifications.new` in `data`, and a `screen` block that has `at top-right` (or another place) and `replaces notifications`.".into(),
        Piece::Search => "It is for Search (`Super+Space`): a component in its place, with `places { screen }`, `search.text` and `search.results` in `data`, and a `screen` block that has `at center` (or another place) and `replaces search`.".into(),
        Piece::LockScreen => "It is for the lock screen: a component in place of its clock and notifications, with `places { screen }` and a `screen` block that has `at` a place, `replaces lock-screen` and `password` with the place of the password field, which namiOS draws.".into(),
        Piece::AllApps => "It is for All Apps: a component in its place, with `places { screen }`, `apps.typed` and `apps.found` in `data`, and a `screen` block that has `at center` (or another place) and `replaces all-apps`.".into(),
        Piece::Calendar => "It is for the calendar that opens from the clock in the menu bar: a component in its place, with `places { screen }`, `calendar.month`, `calendar.weekdays`, `calendar.days` and `calendar.events` in `data`, and a `screen` block that has `at top` (or another place) and `replaces calendar`.".into(),
        Piece::Level => "It is for the volume and brightness level, shown after a key changes it: a component in its place, with `places { screen }`, `level.now` in `data`, and a `screen` block that has `at bottom` (or another place) and `replaces level`.".into(),
        Piece::Island => "It is for the Island, in the middle of the menu bar: a component in its place, with `places { screen }`, `island.activities` in `data`, and a `screen` block that has `at top` and `replaces island`. It shows the time when nothing goes on.".into(),
        Piece::Switcher => "It is for the window switcher (`Super+Tab`): a component in its place, with `places { screen }`, `switcher.apps` and `switcher.windows` in `data`, and a `screen` block that has `at center` (or another place) and `replaces switcher`.".into(),
        Piece::Widget(_) => "It is for a widget on the desktop: a component with `places { widget }` and a `widget` block.".into(),
        Piece::Component(_) => return None,
    })
}

fn hear_one(g: &mut Shell, h: Heard, run: u64, cx: &mut Context<Shell>) {
    let s = &mut g.os.studio;
    // (A stopped one's last words.)
    if s.agent.as_ref().is_none_or(|a| a.run != run) {
        return;
    }
    match h {
        Heard::Session(id) => s.session = Some(id),
        Heard::Doing(what) => s.doing = what,
        Heard::Ended(how) => {
            s.agent = None;
            match how {
                Ok(said) => s.doing = said,
                Err(why) => {
                    s.doing.clear();
                    g.problem = Some(Problem::of("Claude Code couldn't finish.", why));
                }
            }
            look(g, cx);
        }
    }
    cx.notify();
}

/// What was drafted is the person's now, and in use. A component is on with the access the page lists.
fn keep(g: &mut Shell, cx: &mut Context<Shell>) {
    g.os.studio.stop();
    g.os.studio.picked = None;
    let Some(d) = g.os.studio.draft.as_ref().filter(|d| !d.is_empty() && d.wrong.is_empty()) else { return };
    let kept = (|| -> std::io::Result<_> {
        let design = d.design.as_ref().map(|x| own_design(x, None)).transpose()?;
        let theme = match (&d.theme, std::fs::read_to_string(d.dir.join("theme.nami"))) {
            (Some(t), Ok(text)) => {
                let folder = themes::own_folder();
                std::fs::create_dir_all(&folder)?;
                let id = free(&word(&t.name), |id| themes::all().iter().any(|t| t.id == id))?;
                std::fs::write(folder.join(format!("{id}.nami")), text)?;
                Some(id)
            }
            _ => None,
        };
        let component = match &d.component {
            Some(c) => {
                let access = c.program.as_ref().map(|p| p.access.clone()).unwrap_or_default();
                let _ = std::fs::remove_dir_all(d.dir.join(".trial"));
                let id = place(&d.dir, &c.name, d.of.as_ref(), &component_files::own_folder(), &drafts().with_file_name("components-before"))?;
                component_files::allow(&id, &access)?;
                Some(id)
            }
            None => None,
        };
        Ok((design, theme, component, d.of.as_ref().map(|c| c.id.clone())))
    })();
    match kept {
        Ok((design, theme, component, of)) => {
            if let Some(id) = design {
                set_now(g, json!(DESIGN), json!(id), cx);
            }
            if let Some(id) = theme {
                // A theme brings its own accent.
                set_now(g, json!(["namios", "appearance", "accent"]), Value::Null, cx);
                set_now(g, json!(["namios", "appearance", "theme"]), json!(id), cx);
            }
            if let Some(id) = component {
                let mut on = crate::settings_index::components_on(&g.user["namios"]);
                on.retain(|o| Some(o) != of.as_ref() && *o != id);
                // (Of several Docks, the first stands.)
                on.insert(0, id);
                set_now(g, json!(["namios", "components"]), json!(on), cx);
            }
            g.os.studio.discard();
            read_again(g, cx);
        }
        Err(e) => g.problem = Some(Problem::of("Couldn't keep the draft.", e.to_string())),
    }
    cx.notify();
}

/// The files, after one was written.
fn read_again(g: &mut Shell, cx: &mut Context<Shell>) {
    g.os.settings.live.designs = designs::all();
    g.os.settings.live.themes = themes::all();
    g.os.settings.live.components = component_files::all();
    show_look(g, cx);
}

/// Writes a design among the person's: over the one with this name, or as a new one.
fn own_design(design: &Design, id: Option<&str>) -> std::io::Result<String> {
    let folder = designs::own_folder();
    std::fs::create_dir_all(&folder)?;
    let id = match id {
        Some(id) => id.to_string(),
        None => {
            let all = designs::all();
            free(&word(&design.name), |id| all.iter().any(|d| d.id == id) || folder.join(format!("{id}.nami")).symlink_metadata().is_ok())?
        }
    };
    // (Whole or not at all: the desktop reads it when it changes.)
    let new = folder.join(format!(".{id}.new"));
    std::fs::write(&new, design.text())?;
    std::fs::rename(new, folder.join(format!("{id}.nami")))?;
    Ok(id)
}

/// Whether its file is the person's to change: not one of namiOS's, nor a link to a package's.
fn is_own(design: &Design) -> bool {
    !design.built_in() && designs::own_folder().join(format!("{}.nami", design.id)).symlink_metadata().is_ok_and(|m| m.is_file())
}

fn picked(g: &Shell) -> Design {
    designs::of(g.user["namios"]["appearance"]["design"].as_str())
}

/// Changes a part of the design in use. One of namiOS's stays as it is: the change goes in a copy.
fn change(g: &mut Shell, part: impl FnOnce(&mut Design), cx: &mut Context<Shell>) {
    let mut design = picked(g);
    let was = design.clone();
    part(&mut design);
    if design == was {
        return;
    }
    // A draft's own file.
    if let Some(d) = g.os.studio.draft.as_ref().filter(|d| d.design.is_some()) {
        if let Err(e) = std::fs::write(d.dir.join("design.nami"), design.text()) {
            g.problem = Some(Problem::of("Couldn't change the draft.", e.to_string()));
        }
        return look(g, cx);
    }
    let own = is_own(&design);
    if !own {
        design.name = format!("My {}", design.name.trim_start_matches("My "));
    }
    match own_design(&design, own.then_some(design.id.as_str())) {
        Ok(id) => {
            if !own {
                set_now(g, json!(DESIGN), json!(id), cx);
            }
            read_again(g, cx);
        }
        Err(e) => g.problem = Some(Problem::of("Couldn't change the design.", e.to_string())),
    }
    cx.notify();
}

/// To the Trash, from where it can come back.
fn remove(g: &mut Shell, id: String, cx: &mut Context<Shell>) {
    let file = designs::own_folder().join(format!("{id}.nami"));
    let done = std::process::Command::new("gio").arg("trash").arg(&file).status();
    if !done.is_ok_and(|s| s.success()) {
        g.problem = Some(Problem::of("Couldn't delete the design.", format!("{} couldn't be moved to the Trash.", file.display())));
        return cx.notify();
    }
    set_now(g, json!(DESIGN), Value::Null, cx);
    read_again(g, cx);
    cx.notify();
}

/// The components that stand on the screen, drawn as a trial of each.
fn standing(g: &mut Shell, cx: &mut Context<Shell>) {
    let on = crate::settings_index::components_on(&g.user["namios"]);
    let now: Vec<Component> = g.os.settings.live.components.iter().filter(|c| c.on(&on) && c.program.as_ref().is_some_and(|p| p.screen || p.dock || p.control_center)).cloned().collect();
    if g.os.studio.standing_of.as_ref() == Some(&now) {
        return;
    }
    g.os.studio.standing_of = Some(now.clone());
    g.os.studio.standing.clear();
    cx.spawn(async move |this, cx| {
        let list = now.clone();
        let read = crate::bounded::apart(move || list.into_iter().flat_map(|c| fills(&c).into_iter().map(move |p| (c.clone(), p))).filter_map(|(c, p)| Some((trial_time(&c.dir).ok()?, Scratch::pictured(&c.dir).ok()?, c, p))).collect::<Vec<_>>());
        let Some(read) = read.await else { return };
        let _ = this.update(cx, |g, cx| {
            if g.os.studio.standing_of.as_ref() != Some(&now) {
                return;
            }
            for (at, data, component, (piece, place)) in read {
                let trial = Trial { data: data.path().to_path_buf(), live: false, at, functions: Functions::Recorded };
                let view = cx.new(|cx| ComponentView::pictured(component.clone(), place, trial, cx));
                match place {
                    Place::Dock => view.update(cx, |v, _| v.at_most(240.)),
                    Place::Screen => view.update(cx, |v, _| v.at_most(150.)),
                    _ => {}
                }
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                g.os.studio.standing.push(Standing { component, piece, view, _data: data });
            }
            cx.notify();
        });
    })
    .detach();
}

/// Before the page is drawn.
pub fn prepare(g: &mut Shell, cx: &mut Context<Shell>) {
    standing(g, cx);
    let s = &mut g.os.studio;
    s.screen = cx.primary_display().map(|d| d.bounds().size).map(|b| (b.width.as_f32(), b.height.as_f32())).filter(|(w, h)| *w >= 640. && *h >= 400.).unwrap_or((1440., 900.));
    if s.want.is_none() {
        s.want = Some(cx.new(|cx| TextInput::new(cx, "Describe a look, or a part to build", "", false)));
    }
    let of = super::preferences::overview_wallpaper();
    let this_one = Some((of.clone(), color::DARK.load(std::sync::atomic::Ordering::Relaxed)));
    if s.wall_of == this_one {
        return;
    }
    s.wall_of = this_one.clone();
    cx.spawn(async move |this, cx| {
        let read = crate::bounded::apart(move || crate::wall::preview(Path::new(&of), 1520, 640));
        if let Some(wall) = read.await {
            let _ = this.update(cx, |g, cx| {
                if g.os.studio.wall_of == this_one {
                    g.os.studio.wall = wall;
                }
                cx.notify();
            });
        }
    })
    .detach();
}

/// A surface, as the design makes one, over the wallpaper. It can't be frosted in a picture: glass
/// is see-through.
fn surface(design: &Design, w: f32, h: f32, round: f32) -> Div {
    let fill = rgba((color::panel() << 8) | match design.surface {
        // (Its own shadow would be seen through it.)
        _ if design.shadow == Shadow::Hard => 0xff,
        Surface::Glass => 0xc8,
        Surface::Clear => 0x70,
        Surface::Solid => 0xff,
    });
    div().w(px(w)).h(px(h)).flex_none().flex().rounded(px(design.round(round, None))).bg(fill).when(design.line != Line::None, |d| d.border_1().border_color(design.edge())).shadow(design.shadow())
}

fn ink(design: &Design, w: f32, h: f32, c: gpui::Rgba) -> Div {
    div().w(px(w)).h(px(h)).flex_none().rounded(px(design.round(h / 2., None))).bg(c)
}

fn faint() -> gpui::Rgba {
    rgba((color::muted() << 8) | 0x60)
}

fn wallpaper(d: Div, wall: Option<Arc<gpui::RenderImage>>, round: gpui::Pixels) -> Div {
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    d.relative().rounded(round).overflow_hidden().bg(rgb(if dark { 0x3a4a6b } else { 0xb9c6de }))
        .when_some(wall, |d, p| d.child(gpui::img(p).absolute().top_0().left_0().size_full().rounded(round).object_fit(gpui::ObjectFit::Cover)))
}

/// A design in one picture: a card with its letters, over a circle that glass lets through and a
/// solid surface hides. On a flat ground: next to each other, only what differs is seen.
fn emblem(design: &Design, h: f32, letters: bool, circled: bool) -> Div {
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let (w, tall, across) = (h * 0.98, h * 0.6, h * 0.56);
    let card = surface(design, w, tall, h * 0.17).items_center().justify_center()
        .when(letters, |d| d.child(div().font_family(design.headings.clone()).font_weight(FontWeight::SEMIBOLD).text_size(px(h * 0.29)).line_height(px(h * 0.36)).text_color(rgb(color::text())).child("Aa")));
    let circle = div().absolute().left(px(-across * 0.36)).top(px(-across * 0.3)).size(px(across)).rounded_full().bg(rgb(color::accent_fill()));
    div().w_full().h(px(h)).flex().items_center().justify_center().overflow_hidden().rounded(crate::look::round(crate::look::shape::ROW)).bg(rgb(if dark { 0x343a48 } else { 0xe3e6ec }))
        .child(div().relative().when(circled, |d| d.child(circle)).child(card))
}

/// A design as its own small page: its letters, and its switch, slider and button on a card.
fn specimen(design: &Design, h: f32) -> Div {
    let _as = designs::as_if(design);
    let id = |what: &str| format!("specimen-{what}-{}", design.id);
    let line = h * 0.5;
    div().w_full().h(px(h)).flex().flex_col().justify_center().p(px(8.)).overflow_hidden().rounded(crate::look::round(crate::look::shape::ROW)).bg(rgb(color::grouped())).child(
        crate::look::card().flex().flex_col().justify_center().gap(px(8.)).px(px(10.)).py(px(10.)).size_full()
            .child(div().flex().items_center().justify_between()
                .child(div().font_family(design.headings.clone()).font_weight(FontWeight::SEMIBOLD).text_size(px(text::DIALOG)).line_height(px(24.)).text_color(rgb(color::text())).child("Aa"))
                .child(crate::ui::switch_look(id("switch"), true)))
            .child(crate::ui::level(ElementId::Name(id("level").into()), 60., 0.).w_full().min_w(px(line))),
    )
}

/// The parts of the desktop a component fills, and as what it's drawn there.
fn fills(c: &Component) -> Vec<(Piece, Place)> {
    let Some(p) = &c.program else { return Vec::new() };
    let mut all = Vec::new();
    if p.dock {
        all.push((if p.program.dock_at.bar { Piece::Bar } else { Piece::Dock }, Place::Dock));
    }
    if p.screen {
        all.push((if p.program.screen_at.bar { Piece::Bar } else if p.program.screen_at.notifications { Piece::Notifications } else if p.program.screen_at.search { Piece::Search } else if p.program.screen_at.switcher { Piece::Switcher } else if p.program.screen_at.all_apps { Piece::AllApps } else if p.program.screen_at.calendar { Piece::Calendar } else if p.program.screen_at.level { Piece::Level } else if p.program.screen_at.lock { Piece::LockScreen } else if p.program.screen_at.island { Piece::Island } else { Piece::Component(c.id.clone()) }, Place::Screen));
    }
    if p.control_center {
        all.push((Piece::ControlCenter, Place::Panel));
    }
    all
}

/// A part that can be picked: a ring round it under the pointer, and while it's picked.
fn piece(g: &Shell, is: Piece, name: String, round: f32, drawn: impl IntoElement, cx: &mut Context<Shell>) -> gpui::Stateful<Div> {
    let on = g.os.studio.picked.as_ref() == Some(&is);
    let key = format!("piece-{is:?}");
    let ring = div().absolute().top(px(-4.)).left(px(-4.)).right(px(-4.)).bottom(px(-4.)).rounded(px(round + 4.)).border_2().border_color(rgb(color::accent_fill()));
    div().id(ElementId::Name(key.clone().into())).group(key.clone()).relative().flex_none().cursor_pointer()
        .role(gpui::Role::Button).aria_label(name).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
        .stop(cx)
        .on_click(cx.listener(move |g, _, _, cx| {
            let s = &mut g.os.studio;
            s.picked = if s.picked.as_ref() == Some(&is) { None } else { Some(is.clone()) };
            cx.notify();
        }))
        .child(drawn)
        .child(if on { ring } else { ring.opacity(0.).group_hover(key, |r| r.opacity(0.5)) })
}

/// Where a `STANDS` word puts something in a box: right under the bar or at an edge.
fn stood(at: &str) -> Div {
    let d = div().absolute().top_0().left_0().size_full().flex();
    let d = match at {
        a if a.ends_with("left") => d.justify_start(),
        a if a.ends_with("right") => d.justify_end(),
        _ => d.justify_center(),
    };
    match at {
        a if a.starts_with("top") => d.items_start(),
        a if a.starts_with("bottom") || a.is_empty() => d.items_end(),
        _ => d.items_center(),
    }
}

/// The desktop as it is, in the screen's proportions: its bar, Dock, widgets, Control Center and
/// the components that stand on it. With a component drafted, that in the middle.
fn board(g: &Shell, design: &Design, wall: Option<Arc<gpui::RenderImage>>, face: Option<gpui::AnyElement>, cx: &mut Context<Shell>) -> Div {
    let (sw, sh) = g.os.studio.screen;
    let namios = &g.user["namios"];
    let said = |size: f32, c: u32, words: &'static str| div().font_family(design.font.clone()).text_size(px(size)).line_height(relative(1.3)).text_color(rgb(c)).child(words);
    let filled = |p: &Piece| g.os.studio.standing.iter().find(|s| s.piece == *p);
    let mut all: Vec<gpui::AnyElement> = Vec::new();
    // Widgets are under the rest.
    // (Under the bar, which is 30 high.)
    let room = sh - 30.;
    let low = namios["bar"]["position"] == "bottom" && filled(&Piece::Bar).is_none();
    let grid = crate::widget_layout::grid_of(sw, room);
    let widgets = &namios["widgets"];
    let layout = crate::widget_layout::read(widgets);
    let (items, places) = crate::widget_layout::here(&layout.items, grid, crate::widget_layout::on_the_right(widgets));
    for (i, (item, at)) in items.iter().zip(places).enumerate() {
        let Some(at) = at else { continue };
        let ((x, y), (w, h)) = (crate::widget_layout::origin(at), item.size.pixels());
        let glyph = crate::icons::glyph(item.kind.icon(), 18., color::muted());
        let drawn = surface(design, 10., 10., 9.).size_full().items_center().justify_center().child(glyph);
        let one = piece(g, Piece::Widget(i), item.kind.name().to_string(), design.round(9., None), drawn, cx);
        all.push(one.absolute().left(relative((x + crate::widget_layout::pad(sw, room)) / sw)).top(relative((y + if low { 0. } else { 30. }) / sh)).w(relative(w / sw)).h(relative(h / sh)).into_any_element());
    }
    for Standing { component: c, view, .. } in g.os.studio.standing.iter().filter(|s| matches!(s.piece, Piece::Component(_))) {
        let at = c.program.as_ref().map(|p| p.program.screen_at.clone()).unwrap_or_default();
        let one = piece(g, Piece::Component(c.id.clone()), c.name.clone(), 8., view.clone(), cx);
        all.push(stood(&at.at).p(px(12.)).child(one.left(px(at.x as f32 * 600. / sw)).top(px(at.y as f32 * 600. / sw))).into_any_element());
    }
    // Control Center, open: the look on a panel with something in it.
    let module = |name: &'static str, on: bool| {
        div().w(px(82.)).h(px(40.)).flex().items_center().gap(px(8.)).px(px(8.)).rounded(px(design.round(11., None))).bg(rgba((color::tile() << 8) | if design.surface == Surface::Solid { 0xff } else { 0x90 }))
            .when(design.line != Line::None, |d| d.border_1().border_color(design.edge()))
            .child(div().size(px(18.)).flex_none().rounded_full().bg(if on { rgb(color::accent_fill()) } else { color::round_off() }))
            .child(said(text::CAPTION, color::text(), name).font_weight(FontWeight::MEDIUM))
    };
    let pair = |a: Div, b: Div| div().flex().gap(px(8.)).child(a).child(b);
    let (ends, paint) = if design.kit.sliders == Sliders::Knob { (px(6.), color::level_knob()) } else { (crate::look::ends(12.), color::accent_fill()) };
    let level = div().w(px(172.)).h(px(12.)).rounded(ends).bg(color::level_track()).child(div().h_full().w(px(104.)).rounded(ends).bg(rgb(paint)));
    let control = surface(design, 192., 158., 16.).flex_col().p(px(10.)).gap(px(8.)).when(design.surface == Surface::Solid, |d| d.bg(rgb(color::soft())))
        .child(pair(module("Wi-Fi", true), module("Focus", false)))
        .child(pair(module("Dark", false), module("Timer", false)))
        .child(div().flex_1())
        .child(said(text::CAPTION, color::text(), "Sound").font_weight(FontWeight::MEDIUM))
        .child(level)
        .into_any_element();
    // One in its place, as wide as that.
    let control = match filled(&Piece::ControlCenter) {
        Some(s) => surface(design, 192., 158., 16.).h_auto().max_h(px(230.)).overflow_hidden().flex_col()
            // (The view has its own padding, 16.)
            .child(div().px(px(16.)).pt(px(12.)).mb(px(-6.)).font_family(design.font.clone()).text_size(px(text::CAPTION)).text_color(rgb(color::muted())).font_weight(FontWeight::MEDIUM).child(s.component.name.clone()))
            .child(s.view.clone())
            .into_any_element(),
        None => control,
    };
    let drafting = face.is_some();
    // A window, where there's nothing else to see the letters on.
    if items.is_empty() && !drafting && g.os.studio.standing.iter().all(|s| !matches!(s.piece, Piece::Component(_))) {
        let window = surface(design, 250., 150., 16.).flex_col().p(px(16.)).gap(px(8.))
            .child(div().font_family(design.headings.clone()).font_weight(FontWeight::SEMIBOLD).text_size(px(text::DIALOG)).line_height(px(26.)).text_color(rgb(color::text())).child("Good morning"))
            .child(said(text::CALLOUT, color::muted(), "Wednesday, 8° and clear"))
            .child(div().flex_1())
            .child(div().flex().justify_end().gap(px(8.))
                .child(div().h(px(24.)).px(px(12.)).flex().items_center().rounded(px(design.round(8., None))).bg(color::round_off()).child(said(text::META, color::text(), "Later")))
                .child(div().h(px(24.)).px(px(12.)).flex().items_center().rounded(px(design.round(8., None))).bg(rgb(color::fill())).child(said(text::META, color::on_text(), "Open"))));
        all.push(div().absolute().left(relative(0.12)).top(relative(0.28)).child(window).into_any_element());
    }
    match face {
        Some(f) => all.push(stood("center").child(f).into_any_element()),
        None => all.push(div().absolute().map(|d| if low { d.bottom(px(32.)) } else { d.top(px(32.)) }).right(px(8.)).child(piece(g, Piece::ControlCenter, "Control Center".into(), design.round(16., None), control, cx)).into_any_element()),
    }
    // A notification: beside Control Center, or where the component in its place has it.
    if !drafting {
        let (at, drawn) = match filled(&Piece::Notifications) {
            Some(s) => (s.component.program.as_ref().map(|p| p.program.screen_at.at.clone()).unwrap_or_default(), s.view.clone().into_any_element()),
            None => {
                let banner = surface(design, 178., 42., 12.).items_center().gap(px(8.)).px(px(10.))
                    .child(div().size(px(22.)).flex_none().rounded(px(6.)).bg(rgb(0xef4444)))
                    .child(div().flex().flex_col().child(said(text::CAPTION, color::text(), "Design review").font_weight(FontWeight::SEMIBOLD)).child(said(text::CAPTION, color::muted(), "In 10 minutes")));
                ("top-right".to_string(), banner.into_any_element())
            }
        };
        let beside = at == "top-right";
        all.push(stood(&at).p(px(10.)).when(at.starts_with("top") && !low, |d| d.pt(px(32.))).when(beside && !low, |d| d.pr(px(208.)))
            // (Above the bar and the Dock, when those are down there.)
            .when(at.starts_with("bottom"), |d| d.pb(px(10. + if low { 24. } else { 0. } + if namios["dock"]["on"] == true && namios["dock"]["position"].as_str().is_none_or(|p| p == "bottom") { 44. } else { 0. }))).child(piece(g, Piece::Notifications, "Notifications".into(), design.round(12., None), drawn, cx)).into_any_element());
    }
    // The bar, and the Dock where it is.
    match filled(&Piece::Bar) {
        Some(Standing { component: c, view, .. }) => {
            let at = c.program.as_ref().map(|p| if p.dock { p.program.dock_at.at.clone() } else { p.program.screen_at.at.clone() }).unwrap_or_default();
            all.push(stood(&at).p(px(6.)).child(piece(g, Piece::Bar, "Menu Bar".into(), 6., view.clone(), cx)).into_any_element());
        }
        None => {
            let bar = div().w_full().h(px(24.)).px(px(12.)).flex().items_center().justify_between()
                .child(ink(design, 22., 7., rgb(color::text())))
                .child(said(text::CAPTION, color::text(), "10:24").font_weight(FontWeight::SEMIBOLD))
                .child(div().flex().gap(px(6.)).children((0..3).map(|_| div().size(px(7.)).rounded_full().bg(rgb(color::text())))));
            all.push(div().absolute().map(|d| if low { d.bottom(px(4.)) } else { d.top(px(4.)) }).left(px(6.)).right(px(6.)).child(piece(g, Piece::Bar, "Menu Bar".into(), 6., bar, cx)).into_any_element());
        }
    }
    match filled(&Piece::Dock) {
        Some(Standing { component: c, view, .. }) => {
            let at = c.program.as_ref().map(|p| p.program.dock_at.at.clone()).unwrap_or_default();
            all.push(stood(&at).p(px(10.)).child(piece(g, Piece::Dock, "Dock".into(), 12., view.clone(), cx)).into_any_element());
        }
        None if namios["dock"]["on"] == true => {
            let side = namios["dock"]["position"].as_str().unwrap_or("bottom");
            let across = side == "bottom";
            let icons = [0x3b82f6, 0xf59e0b, 0x10b981, 0xef4444, 0x8b5cf6];
            let (long, thick) = (5. * 26. + 4. * 6. + 14., 38.);
            let dock = if across { surface(design, long, thick, 13.) } else { surface(design, thick, long, 13.).flex_col() }.items_center().justify_center().gap(px(6.)).children(icons.map(|c| div().size(px(26.)).flex_none().rounded(px(7.)).bg(rgb(c))));
            all.push(stood(side).p(px(8.)).when(low && across, |d| d.pb(px(34.))).child(piece(g, Piece::Dock, "Dock".into(), design.round(13., None), dock, cx)).into_any_element());
        }
        None => {}
    }
    // What a key opens, while it's picked: over the rest, where it opens.
    let opened = g.os.studio.picked.clone().filter(|p| !drafting && opened_by_a_key(p));
    if let Some(is) = opened {
        let (at, drawn) = match filled(&is) {
            Some(s) => (s.component.program.as_ref().map(|p| p.program.screen_at.at.clone()).unwrap_or_default(), s.view.clone().into_any_element()),
            None if is == Piece::Search => {
                let line = |w: f32, on: bool| div().h(px(22.)).px(px(8.)).flex().items_center().gap(px(8.)).rounded(px(design.round(7., None))).when(on, |d| d.bg(color::row_picked()))
                    .child(div().size(px(12.)).rounded(px(4.)).bg(rgb(color::accent_fill()))).child(ink(design, w, 5., rgb(color::muted())));
                let panel = surface(design, 260., 128., 14.).flex_col().p(px(8.)).gap(px(4.))
                    .child(div().h(px(28.)).px(px(8.)).flex().items_center().gap(px(8.)).child(crate::icons::glyph("search", 14., color::muted())).child(said(text::CALLOUT, color::muted(), "Search")))
                    .child(line(90., true)).child(line(120., false)).child(line(70., false));
                ("center".to_string(), panel.into_any_element())
            }
            None if is == Piece::AllApps => {
                let tile = |c: u32| div().size(px(26.)).rounded(px(design.round(7., None))).bg(rgb(c));
                let row = |of: [u32; 5]| div().flex().gap(px(14.)).children(of.map(tile));
                let panel = surface(design, 230., 138., 16.).flex_col().items_center().p(px(12.)).gap(px(12.))
                    .child(div().w(px(110.)).h(px(18.)).rounded_full().bg(color::level_track()))
                    .child(row([0x3b82f6, 0xf59e0b, 0x10b981, 0x6366f1, 0xef4444])).child(row([0x14b8a6, 0x64748b, 0xec4899, 0x0ea5e9, 0x84cc16]));
                ("center".to_string(), panel.into_any_element())
            }
            None if is == Piece::Calendar => {
                let day = |n: usize| div().size(px(15.)).flex().items_center().justify_center().rounded_full().when(n == 17, |d| d.bg(rgb(color::today()))).child(div().size(px(4.)).rounded_full().bg(rgb(if n == 17 { color::on_today() } else { color::muted() })));
                let panel = surface(design, 137., 118., 14.).flex_col().p(px(10.)).gap(px(6.)).child(ink(design, 52., 5., rgb(color::text())))
                    .child(div().flex().flex_col().gap(px(1.)).children((0..5).map(|w| div().flex().gap(px(1.)).children((0..7).map(|d| day(w * 7 + d))))));
                ("top".to_string(), panel.into_any_element())
            }
            None if is == Piece::Level => {
                let pill = surface(design, 170., 34., 17.).items_center().px(px(14.)).gap(px(10.)).child(crate::icons::glyph("volume", 14., color::text()))
                    .child(div().flex_1().h(px(5.)).rounded_full().overflow_hidden().bg(color::level_track()).child(div().h_full().w(px(70.)).bg(rgb(color::accent_fill()))));
                ("bottom".to_string(), pill.into_any_element())
            }
            None if is == Piece::Island => {
                let white = rgb(0xffffff);
                let row = div().flex().items_center().w(px(150.)).h(px(34.)).px(px(12.)).gap(px(8.)).rounded(px(17.)).bg(rgb(0x000000)).text_color(white)
                    .child(crate::icons::glyph("music", 14., 0xffffff)).child(div().flex_1().h(px(5.)).rounded_full().bg(rgba(0xffffff66))).child(div().text_size(px(text::CAPTION)).child("4:32"));
                ("top".to_string(), row.into_any_element())
            }
            None if is == Piece::LockScreen => {
                let white = rgb(0xffffff);
                let own = div().flex().flex_col().items_center().gap(px(8.)).text_color(white)
                    .child(div().text_size(px(40.)).child("9:41"))
                    .child(div().size(px(30.)).rounded_full().bg(rgb(color::accent_fill())))
                    .child(div().w(px(110.)).h(px(18.)).rounded_full().bg(rgba(0xffffff40)));
                ("center".to_string(), own.into_any_element())
            }
            None => {
                let tile = |c: u32, on: bool| div().size(px(46.)).flex().items_center().justify_center().rounded(px(design.round(10., None))).when(on, |d| d.bg(color::row_picked())).child(div().size(px(32.)).rounded(px(9.)).bg(rgb(c)));
                let row = surface(design, 172., 66., 14.).items_center().justify_center().gap(px(6.)).child(tile(0x3b82f6, false)).child(tile(0xf59e0b, true)).child(tile(0x10b981, false));
                ("center".to_string(), row.into_any_element())
            }
        };
        let name = OPENED.iter().find(|o| o.0 == is).map_or("", |o| o.1);
        all.push(div().absolute().top_0().left_0().size_full().bg(rgba(0x00000030)).into_any_element());
        all.push(stood(&at).p(px(32.)).child(piece(g, is, name.into(), design.round(14., None), drawn, cx)).into_any_element());
    }
    let mut whole = wallpaper(div().w_full(), wall, crate::look::round(crate::look::shape::MODULE)).children(all);
    whole.style().aspect_ratio = Some((sw / sh).max(1.4));
    whole
}

/// What's on the desktop only while it's called for.
const OPENED: [(Piece, &str); 7] = [
    (Piece::Island, "Island"),
    (Piece::Search, "Search"),
    (Piece::Switcher, "Window Switcher"),
    (Piece::AllApps, "All Apps"),
    (Piece::Calendar, "Calendar"),
    (Piece::Level, "Volume"),
    (Piece::LockScreen, "Lock Screen"),
];

fn opened_by_a_key(is: &Piece) -> bool {
    OPENED.iter().any(|o| o.0 == *is)
}

/// What the picked part is, and what can be done with it.
fn about_piece(g: &Shell, is: &Piece, cx: &mut Context<Shell>) -> Option<Div> {
    let s = &g.os.studio;
    let namios = &g.user["namios"];
    let on = crate::settings_index::components_on(namios);
    let listed = |id: &str| g.os.settings.live.components.iter().find(|c| c.id == id).cloned();
    let (name, by) = match is {
        Piece::Bar => ("Menu Bar".to_string(), s.standing.iter().find(|c| c.piece == Piece::Bar).map(|c| c.component.clone())),
        Piece::Dock => ("Dock".into(), s.standing.iter().find(|c| c.piece == Piece::Dock).map(|c| c.component.clone())),
        Piece::Notifications => ("Notifications".into(), s.standing.iter().find(|c| c.piece == Piece::Notifications).map(|c| c.component.clone())),
        Piece::Search => ("Search".into(), s.standing.iter().find(|c| c.piece == Piece::Search).map(|c| c.component.clone())),
        Piece::Switcher => ("Window Switcher".into(), s.standing.iter().find(|c| c.piece == Piece::Switcher).map(|c| c.component.clone())),
        Piece::AllApps | Piece::Calendar | Piece::Level | Piece::LockScreen | Piece::Island => (OPENED.iter().find(|o| o.0 == *is).map_or("", |o| o.1).to_string(), s.standing.iter().find(|c| c.piece == *is).map(|c| c.component.clone())),
        Piece::ControlCenter => ("Control Center".into(), g.os.settings.live.components.iter().find(|c| c.on(&on) && c.program.as_ref().is_some_and(|p| p.control_center)).cloned()),
        Piece::Widget(i) => {
            let kind = crate::widget_layout::read(&namios["widgets"]).items.get(*i)?.kind;
            (kind.name().to_string(), kind.component().and_then(listed))
        }
        Piece::Component(id) => {
            let c = listed(id)?;
            (c.name.clone(), Some(c))
        }
    };
    let from = match &by {
        Some(c) if c.name != name => c.name.clone(),
        Some(_) => "Component".into(),
        None => "namiOS".into(),
    };
    let part = match is {
        Piece::Bar if by.is_none() => Some(super::preferences::Part::MenuBar),
        Piece::Dock if by.is_none() => Some(super::preferences::Part::Dock),
        Piece::Notifications => Some(super::preferences::Part::Notifications),
        _ => None,
    };
    let settings = part.map(|p| pill("piece-settings".into(), "Settings…", false).stop(cx).on_click(cx.listener(move |g, _, _, cx| super::preferences::open(g, p, cx))));
    let edit = matches!(is, Piece::Widget(_)).then(|| pill("piece-widgets".into(), "Edit Widgets…", false).stop(cx).on_click(cx.listener(|_, _, _, _| super::component::tell_desktop("widgets edit\n".into()))));
    let off = by.clone().filter(|_| !matches!(is, Piece::Widget(_))).map(|c| {
        let word = if matches!(is, Piece::Component(_)) { "Turn Off" } else { "Use namiOS's" };
        pill("piece-off".into(), word, false).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
            let on: Vec<String> = crate::settings_index::components_on(&g.user["namios"]).into_iter().filter(|o| *o != c.id).collect();
            g.os.studio.picked = None;
            set_now(g, json!(["namios", "components"]), json!(on), cx);
        }))
    });
    let build = pill("piece-build".into(), if by.is_some() { "Change…" } else { "Build Your Own" }, false).stop(cx).on_click(cx.listener(move |g, _, window, cx| {
        if let Some(c) = by.clone() {
            start(g, Some(c), cx);
        }
        if let Some(w) = g.os.studio.want.clone() {
            window.focus(&gpui::Focusable::focus_handle(w.read(cx), cx), cx);
        }
        cx.notify();
    }));
    Some(div().flex().items_center().gap(px(8.))
        .child(div().flex_1().min_w_0().flex().items_center().gap(px(8.)).child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(name)).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(from)))
        .children(settings).children(edit).children(off).child(build))
}

/// The preview, and under it the field for the agent with what it's doing.
fn preview(g: &Shell, design: &Design, cx: &mut Context<Shell>) -> Div {
    let s = &g.os.studio;
    let wall = s.wall.clone().or_else(|| g.os.settings.previews.get(&super::preferences::overview_wallpaper()).cloned());
    let face = s.draft.as_ref().and_then(|d| Some((d.component.as_ref()?, d.face.as_ref()?))).map(|(c, (view, _))| super::component_gallery::framed(c, view.clone()));
    let running = s.agent.is_some();
    let go = if running {
        pill("studio-stop".into(), "Stop", false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
            g.os.studio.stop();
            g.os.studio.doing.clear();
            cx.notify();
        }))
    } else {
        pill("studio-ask".into(), if s.draft.is_some() { "Change" } else { "Design" }, false).stop(cx).on_click(cx.listener(|g, _, _, cx| ask(g, cx)))
    };
    let field = div().flex().items_center().gap(px(8.))
        .child(div().id("studio-want").flex_1().min_w_0().on_key_down(cx.listener(|g, e: &gpui::KeyDownEvent, _, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | "kp_enter") && !e.is_held {
                ask(g, cx);
            }
        })).children(s.want.clone()))
        .child(go);
    let quiet = |s: String| div().text_size(px(text::META)).text_color(rgb(color::muted())).child(s);
    let under = match &s.draft {
        Some(d) => {
            let access = d.component.as_ref().and_then(|c| c.program.as_ref()).map(|p| p.access.said()).unwrap_or_default();
            let name = d.component.as_ref().map(|c| &c.name).or(d.design.as_ref().map(|x| &x.name)).or(d.theme.as_ref().map(|x| &x.name)).cloned().unwrap_or("New draft".into());
            let ready = !running && !d.is_empty() && d.wrong.is_empty();
            // (While it's being written, a mistake is only half a file.)
            let state = if !s.doing.is_empty() { s.doing.clone() } else { d.wrong.first().filter(|_| !running).cloned().unwrap_or_default() };
            div().flex().flex_col().gap(px(8.))
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(name))).when(!state.is_empty(), |b| b.child(quiet(state))))
                    .child(pill("studio-discard".into(), "Discard", false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                        g.os.studio.discard();
                        show_look(g, cx);
                        cx.notify();
                    })))
                    .children(ready.then(|| push_button("studio-keep", "Keep", true, true).stop(cx).on_click(cx.listener(|g, _, _, cx| keep(g, cx))))))
                .children(access.into_iter().map(quiet))
        }
        None => div().flex().flex_wrap().gap(px(8.)).children(IDEAS.iter().enumerate().map(|(i, (name, _))| {
            pill(ElementId::Name(format!("studio-idea-{i}").into()), *name, false).stop(cx).on_click(cx.listener(move |g, _, window, cx| {
                if let Some(w) = g.os.studio.want.clone() {
                    w.update(cx, |w, cx| w.set(cx, IDEAS[i].1));
                    window.focus(&gpui::Focusable::focus_handle(w.read(cx), cx), cx);
                }
                cx.notify();
            }))
        })),
    };
    let picked = s.picked.clone().filter(|_| s.draft.is_none()).and_then(|p| about_piece(g, &p, cx));
    // Search and the switcher are only there while a key opens them.
    let drafting = s.draft.is_some();
    let called = (!drafting).then(|| div().flex().flex_wrap().justify_center().gap(px(8.)).children(OPENED.map(|(is, name)| {
        let on = s.picked.as_ref() == Some(&is);
        pill(ElementId::Name(format!("studio-{name}").into()), name, on).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
            let s = &mut g.os.studio;
            s.picked = if s.picked.as_ref() == Some(&is) { None } else { Some(is.clone()) };
            cx.notify();
        }))
    })));
    // (With a part picked, the ideas for others are out of the way.)
    let ideas = picked.is_none().then_some(under);
    div().flex().flex_col().gap(px(12.)).child(board(g, design, wall, face, cx)).children(called).children(picked).child(field).children(ideas)
}

fn templates(g: &Shell, now: &Design, cx: &mut Context<Shell>) -> Div {
    let chosen = g.user["namios"]["appearance"]["design"].as_str().unwrap_or(designs::DEFAULT);
    // (The person's own first: the one just made is in sight.)
    let designs = &g.os.settings.live.designs;
    let more = g.os.studio.more;
    let first = |d: &&Design| designs::FIRST.contains(&d.id.as_str());
    // (The one in use is in sight, whichever it is.)
    let shown = designs.iter().filter(|d| !d.built_in())
        .chain(designs::FIRST.iter().filter_map(|id| designs.iter().find(|d| d.id == *id)))
        .chain(designs.iter().filter(|d| d.built_in() && !first(d) && (more || d.id == chosen)));
    let tiles = shown.map(|design| {
        let (id, on, brings) = (design.id.clone(), design.id == chosen, design.colors.is_some());
        div()
            .id(ElementId::Name(format!("design-{id}").into()))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .cursor_pointer()
            .press()
            .role(gpui::Role::RadioButton)
            .aria_label(format!("Design: {}", design.name))
            .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
            .stop(cx)
            .on_click(cx.listener(move |g, _, _, cx| {
                // Its colors come with it; High Contrast stays.
                let look = &g.user["namios"]["appearance"];
                let had: Vec<&str> = ["theme", "accent"].into_iter().filter(|k| brings && !look[*k].is_null() && look["theme"].as_str() != Some(themes::HIGH_CONTRAST)).collect();
                for key in had {
                    set_now(g, json!(["namios", "appearance", key]), Value::Null, cx);
                }
                // (namiOS's own is what there is without the line.)
                set_now(g, json!(DESIGN), if id == designs::DEFAULT { Value::Null } else { json!(id.clone()) }, cx);
                show_look(g, cx);
            }))
            .child(ringed(on, specimen(design, 96.)))
            .child(div().flex().justify_center().child(caption(design.name.clone(), on)))
    }).collect::<Vec<_>>();
    let id = now.id.clone();
    let delete = (g.os.studio.draft.is_none() && is_own(now)).then(|| div().flex().child(pill("design-delete".into(), format!("Delete {}", now.name), false).stop(cx).on_click(cx.listener(move |g, _, _, cx| remove(g, id.clone(), cx)))));
    let open = pill("design-more".into(), if more { "Fewer Designs" } else { "More Designs" }, false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
        g.os.studio.more = !g.os.studio.more;
        cx.notify();
    }));
    card("Templates", vec![div().flex().flex_col().gap(px(12.)).p(px(crate::look::shape::MODULE_INSET)).child(div().grid().grid_cols(5).gap_x(px(12.)).gap_y(px(14.)).children(tiles)).child(div().flex().justify_center().gap(px(8.)).child(open).children(delete))])
}

/// What a design is made of, each part drawn as it would be with the rest as it is.
fn blocks(now: &Design, cx: &mut Context<Shell>) -> Div {
    let one = |part: fn(&mut Design, &str), circled: bool| {
        let now = now.clone();
        move |value: &str| {
            let mut d = now.clone();
            part(&mut d, value);
            div().w(px(64.)).child(emblem(&d, 44., false, circled)).into_any_element()
        }
    };
    let letters = |value: &str| {
        div().w(px(64.)).h(px(44.)).flex().items_center().justify_center().rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push()).font_family(value.to_string()).font_weight(FontWeight::SEMIBOLD).text_size(px(text::DIALOG)).text_color(rgb(color::text())).child("Aa").into_any_element()
    };
    let near = CORNERS.iter().min_by(|a, b| (a.0.parse::<f32>().unwrap_or(1.) - now.corners).abs().total_cmp(&(b.0.parse::<f32>().unwrap_or(1.) - now.corners).abs())).map_or("1", |c| c.0);
    let surface_now = match now.surface { Surface::Glass => "glass", Surface::Clear => "clear", Surface::Solid => "solid" };
    let line_now = match now.line { Line::None => "none", Line::Fine => "fine", Line::Strong => "strong" };
    let shadow_now = match now.shadow { Shadow::None => "none", Shadow::Soft => "soft", Shadow::Deep => "deep", Shadow::Hard => "hard" };
    fn to_surface(d: &mut Design, v: &str) { d.surface = match v { "clear" => Surface::Clear, "solid" => Surface::Solid, _ => Surface::Glass } }
    fn to_line(d: &mut Design, v: &str) { d.line = match v { "none" => Line::None, "strong" => Line::Strong, _ => Line::Fine } }
    fn to_shadow(d: &mut Design, v: &str) { d.shadow = match v { "none" => Shadow::None, "deep" => Shadow::Deep, "hard" => Shadow::Hard, _ => Shadow::Soft } }
    fn to_corners(d: &mut Design, v: &str) { d.corners = v.parse().unwrap_or(1.) }
    fn to_font(d: &mut Design, v: &str) { d.font = v.into() }
    fn to_titles(d: &mut Design, v: &str) { d.headings = v.into() }
    fn to_buttons(d: &mut Design, v: &str) { d.kit.buttons = Buttons::of(v).unwrap_or_default() }
    fn to_switches(d: &mut Design, v: &str) { d.kit.switches = Switches::of(v).unwrap_or_default() }
    fn to_sliders(d: &mut Design, v: &str) { d.kit.sliders = Sliders::of(v).unwrap_or_default() }
    fn to_fields(d: &mut Design, v: &str) { d.kit.fields = Fields::of(v).unwrap_or_default() }
    fn to_lists(d: &mut Design, v: &str) { d.kit.lists = Lists::of(v).unwrap_or_default() }
    fn to_spacing(d: &mut Design, v: &str) { d.kit.spacing = Spacing::of(v).unwrap_or_default() }
    fn to_motion(d: &mut Design, v: &str) { d.kit.motion = Motion::of(v).unwrap_or_default() }
    // A control as it is with that word, in the colors in use.
    let control = |part: fn(&mut Design, &str), of: fn(&str) -> gpui::AnyElement| {
        let now = now.clone();
        move |value: &str| {
            let had = crate::look::kit();
            let mut d = now.clone();
            part(&mut d, value);
            crate::look::set_kit(d.kit);
            let drawn = of(value);
            crate::look::set_kit(had);
            div().w(px(76.)).h(px(44.)).flex().items_center().justify_center().rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push()).child(drawn).into_any_element()
        }
    };
    fn words(label: &'static str, all: &'static [(&'static str, &'static str)], now: &str, part: fn(&mut Design, &str), last: bool, cx: &mut Context<Shell>) -> Div {
        let segments = crate::look::segments().children(all.iter().map(|(value, name)| {
            let on = *value == now;
            crate::look::segment(ElementId::Name(format!("block-{label}-{value}").into()), *name, on)
                .role(gpui::Role::RadioButton)
                .aria_label(format!("{label}: {name}"))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .stop(cx)
                .on_click(cx.listener(move |g, _, _, cx| change(g, |d| part(d, value), cx)))
        }));
        row(label, "", segments.into_any_element(), last)
    }
    let picks = |part: fn(&mut Design, &str)| move |g: &mut Shell, v: &'static str, cx: &mut Context<Shell>| change(g, |d| part(d, v), cx);
    card("Building Blocks", vec![
        row("Surface", "", drawn("surface", "Surface", 64., &[("glass", "Glass"), ("clear", "Clear"), ("solid", "Solid")], surface_now, one(to_surface, true), picks(to_surface), cx).into_any_element(), false),
        row("Line", "", drawn("line", "Line", 64., &[("none", "None"), ("fine", "Fine"), ("strong", "Strong")], line_now, one(to_line, false), picks(to_line), cx).into_any_element(), false),
        row("Shadow", "", drawn("shadow", "Shadow", 64., &[("none", "None"), ("soft", "Soft"), ("deep", "Deep"), ("hard", "Hard")], shadow_now, one(to_shadow, false), picks(to_shadow), cx).into_any_element(), false),
        row("Corners", "", drawn("corners", "Corners", 64., CORNERS, near, one(to_corners, false), picks(to_corners), cx).into_any_element(), false),
        row("Text", "", drawn("font", "Text font", 64., FONTS, &now.font, letters, picks(to_font), cx).into_any_element(), false),
        row("Titles", "", drawn("titles", "Title font", 64., TITLES, &now.headings, letters, picks(to_titles), cx).into_any_element(), false),
        row("Buttons", "", drawn("buttons", "Buttons", 76., &[("soft", "Soft"), ("tonal", "Tonal"), ("outlined", "Outlined"), ("plain", "Plain")], now.kit.buttons.word(), control(to_buttons, |_| push_button("block-button", "Edit", false, true).into_any_element()), picks(to_buttons), cx).into_any_element(), false),
        row("Switches", "", drawn("switches", "Switches", 76., &[("compact", "Compact"), ("wide", "Wide"), ("outlined", "Outlined"), ("square", "Square")], now.kit.switches.word(), control(to_switches, |v| crate::ui::switch_look(format!("block-switch-{v}"), true).into_any_element()), picks(to_switches), cx).into_any_element(), false),
        row("Sliders", "", drawn("sliders", "Sliders", 76., &[("knob", "Knob"), ("thick", "Thick"), ("bar", "Bar"), ("thin", "Thin")], now.kit.sliders.word(), control(to_sliders, |v| crate::ui::level(ElementId::Name(format!("block-slider-{v}").into()), 60., 0.).w(px(56.)).into_any_element()), picks(to_sliders), cx).into_any_element(), false),
        words("Fields", &[("boxed", "Boxed"), ("filled", "Filled"), ("line", "Line")], now.kit.fields.word(), to_fields, false, cx),
        words("Lists", &[("grouped", "Grouped"), ("separate", "Separate"), ("plain", "Plain")], now.kit.lists.word(), to_lists, false, cx),
        words("Spacing", &[("compact", "Compact"), ("normal", "Normal"), ("roomy", "Roomy")], now.kit.spacing.word(), to_spacing, false, cx),
        words("Motion", &[("none", "None"), ("calm", "Calm"), ("springy", "Springy")], now.kit.motion.word(), to_motion, true, cx),
    ])
}

/// The preview, the templates and the building blocks.
pub fn render(g: &Shell, cx: &mut Context<Shell>) -> [Div; 3] {
    let now = picked(g);
    [preview(g, &now, cx), templates(g, &now, cx), blocks(&now, cx)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agents_lines_are_heard() {
        let one = |l: &str| heard(l).pop();
        assert!(matches!(one(r#"{"type":"system","subtype":"init","session_id":"a1"}"#), Some(Heard::Session(s)) if s == "a1"));
        assert!(matches!(one(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/x/design.nami"}}]}}"#), Some(Heard::Doing(s)) if s == "Writing design.nami…"));
        assert!(matches!(one(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"nami check design.nami"}}]}}"#), Some(Heard::Doing(s)) if s == "Checking…"));
        assert!(matches!(one(r#"{"type":"result","is_error":false,"result":"A clock."}"#), Some(Heard::Ended(Ok(s))) if s == "A clock."));
        assert!(matches!(one(r#"{"type":"result","is_error":true}"#), Some(Heard::Ended(Err(_)))));
        assert!(heard("not json").is_empty());
    }

    #[test]
    fn the_task_shows_a_design_that_reads() {
        let of = |from: &str| { let t = &TASK[TASK.find(from).unwrap()..]; t[..t.find("\n}\n").unwrap() + 3].to_string() };
        let t = of("design \"Name\"");
        let light = &t[t.find("\t\tlight").unwrap()..t.find("\t\tdark").unwrap()];
        let d = designs::from_text("x", &format!("{}{}\t}}\n}}\n", &t[..t.find("\t\tdark").unwrap()], light.replace("light", "dark"))).unwrap();
        assert!(d.colors.is_some());
        assert_eq!((d.surface, d.font.as_str()), (Surface::Solid, "Inter"));
    }

    #[test]
    fn a_draft_takes_its_place_and_the_version_before_is_kept() {
        let dir = std::env::temp_dir().join(format!("nami-studio-{}", std::process::id()));
        let (own, before) = (dir.join("components"), dir.join("before"));
        let draft = |text: &str| {
            let d = dir.join("draft");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("component.nami"), text).unwrap();
            std::fs::write(d.join("preview-dark.png"), "").unwrap();
            d
        };
        assert_eq!(place(&draft("one"), "Big Clock!", None, &own, &before).unwrap(), "big-clock");
        assert!(!own.join("big-clock/preview-dark.png").exists());
        assert_eq!(place(&draft("two"), "Big Clock!", None, &own, &before).unwrap(), "big-clock-2");
        let of = Component { id: "big-clock".into(), name: "Big Clock!".into(), about: String::new(), dir: own.join("big-clock"), program: None, from: From::Own };
        assert_eq!(place(&draft("three"), "Another Name", Some(&of), &own, &before).unwrap(), "big-clock");
        assert_eq!(std::fs::read_to_string(own.join("big-clock/component.nami")).unwrap(), "three");
        let kept = std::fs::read_dir(&before).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read_to_string(kept.join("component.nami")).unwrap(), "one");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
