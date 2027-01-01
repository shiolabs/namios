//! The app switcher (Alt+Tab or Super+Tab, held): apps by recent use, then window titles.
//! No thumbnails: niri only captures windows as screenshots, which overwrite the clipboard.
//! niri keeps Tab while a modifier is held, so the first press comes via its key binding;
//! once open, the panel inhibits niri's shortcuts to get later keys and the release.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use crate::look::Press;
use gpui::{
    App, Context, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, Keystroke, KeystrokeEvent, ModifiersChangedEvent, MouseButton, Subscription, Window, WindowHandle, div, img,
    rgb,
};

use crate::look::{color, px, text};
use crate::state::State;
use crate::{niri, surface};

/// A quick Alt+Tab never shows it.
const SHOW_AFTER: Duration = Duration::from_millis(110);
const TILE: f32 = 100.;
const ICON: f32 = 72.;
const GAP: f32 = 6.;
const PADDING: f32 = 14.;
/// Fraction of the tile size.
const PLATE: f32 = 0.16;
/// Nearly concentric with the plate's.
const RADIUS: f32 = crate::look::shape::CONTROLS;
const TITLES: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub id: u64,
    pub title: String,
    pub minimized: bool,
    pub pid: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub app_id: String,
    pub windows: Vec<Win>,
}

impl Choice {
    /// Most recently used visible window, else the most recently used.
    fn usual(&self) -> usize {
        self.windows.iter().position(|w| !w.minimized).unwrap_or(0)
    }

    fn all_minimized(&self) -> bool {
        self.windows.iter().all(|w| w.minimized)
    }
}

pub fn choices(state: &State) -> Vec<Choice> {
    let mut windows: Vec<&crate::state::AppWindow> = state.windows.iter().collect();
    windows.sort_by(|a, b| {
        let focused = |w: &crate::state::AppWindow| Some(w.id) == state.focused;
        focused(b).cmp(&focused(a)).then(b.used.total_cmp(&a.used)).then(b.id.cmp(&a.id))
    });
    let mut out: Vec<Choice> = Vec::new();
    for w in windows {
        let win = Win { id: w.id, title: w.title.clone(), minimized: w.minimized, pid: w.pid };
        // Grouped as the Dock groups them: Settings' Apps window is Apps, Quick Look is Files.
        let app = crate::apps::part_of(&w.app_id).unwrap_or_else(|| crate::apps::app_of_window(&w.app_id, &w.title)).to_string();
        match out.iter_mut().find(|c| c.app_id == app) {
            Some(choice) => choice.windows.push(win),
            None => out.push(Choice { app_id: app, windows: vec![win] }),
        }
    }
    out
}

/// Filled off the UI thread.
type Known = HashMap<String, (String, Option<PathBuf>)>;
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

fn known(app_id: &str) -> Option<(String, Option<PathBuf>)> {
    KNOWN.lock().ok()?.as_ref()?.get(app_id).cloned()
}

fn look_for(ids: Vec<String>) {
    for id in ids {
        let found = crate::apps::Apps::look(&id).map_or_else(|| (pretty(&id), None), |a| (if a.name.is_empty() { pretty(&id) } else { a.name }, a.icon));
        // Smaller tiles use the nearest larger image.
        if let Some(icon) = &found.1 {
            crate::pictures::ahead(icon, &[ICON]);
        }
        if let Ok(mut k) = KNOWN.lock() {
            k.get_or_insert_with(HashMap::new).insert(id, found);
        }
    }
}

/// Only for windows whose pid is unique to them.
fn look_inside(choices: &[Choice]) -> HashMap<u64, Inside> {
    let all: Vec<i32> = choices.iter().flat_map(|c| &c.windows).filter_map(|w| w.pid).collect();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    choices
        .iter()
        .filter(|c| c.windows.len() > 1)
        .flat_map(|c| &c.windows)
        .filter_map(|w| {
            let pid = w.pid.filter(|p| all.iter().filter(|q| *q == p).count() == 1)?;
            Some((w.id, inside(Path::new("/proc"), pid, &home)?))
        })
        .collect()
}

/// A terminal whose foreground process is one of these is idle.
const SHELLS: [&str; 10] = ["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "nu", "xonsh", "elvish"];

#[derive(Clone, Debug, Default, PartialEq)]
struct Inside {
    program: Option<String>,
    folder: Option<String>,
}

impl Inside {
    /// Omits what the title already says.
    fn beside(&self, title: &str) -> Option<String> {
        let words: Vec<&str> = title.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_').collect();
        let program = self.program.as_deref().filter(|p| !words.contains(p));
        let folder = self.folder.as_deref().filter(|f| !title.contains(f));
        match (program, folder) {
            (Some(p), Some(f)) => Some(format!("{p} in {f}")),
            (p, f) => p.or(f).map(str::to_string),
        }
    }
}

/// Terminals start their shell as a session leader on its own tty; with several (tabs)
/// there's no telling which shows, so `None`.
fn inside(proc: &Path, pid: i32, home: &Path) -> Option<Inside> {
    let tasks = std::fs::read_dir(proc.join(format!("{pid}/task"))).ok()?;
    let children: Vec<i32> = tasks
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok())
        .flat_map(|c| c.split_whitespace().filter_map(|p| p.parse().ok()).collect::<Vec<i32>>())
        .collect();
    let mut leaders = children.into_iter().filter(|&c| stat(proc, c).is_some_and(|s| s.session == c && s.tty != 0));
    let leader = leaders.next()?;
    if leaders.next().is_some() {
        return None;
    }
    // The tty's foreground process group.
    let front = stat(proc, leader).map(|s| s.front).filter(|&f| f > 0 && proc.join(f.to_string()).exists()).unwrap_or(leader);
    let place = std::fs::read_link(proc.join(format!("{front}/cwd"))).or_else(|_| std::fs::read_link(proc.join(format!("{leader}/cwd")))).ok().map(|p| folder(&p, home));
    let program = program(proc, front).filter(|p| front != leader || !SHELLS.contains(&p.as_str()));
    Some(Inside { program, folder: place }).filter(|i| *i != Inside::default())
}

struct Stat {
    session: i32,
    tty: i32,
    /// `tpgid`.
    front: i32,
}

fn stat(proc: &Path, pid: i32) -> Option<Stat> {
    let line = std::fs::read_to_string(proc.join(format!("{pid}/stat"))).ok()?;
    // Split after the `)` closing the comm, which may contain anything.
    let f: Vec<&str> = line.rsplit_once(')')?.1.split_whitespace().collect();
    Some(Stat { session: f.get(3)?.parse().ok()?, tty: f.get(4)?.parse().ok()?, front: f.get(5)?.parse().ok()? })
}

/// `/nix/store/…/.claude-wrapped` gives "claude", `-zsh` gives "zsh".
fn program(proc: &Path, pid: i32) -> Option<String> {
    let line = std::fs::read(proc.join(format!("{pid}/cmdline"))).ok()?;
    let first = line.split(|b| *b == 0).next().filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned());
    let first = first.or_else(|| std::fs::read_to_string(proc.join(format!("{pid}/comm"))).ok().map(|c| c.trim_end().to_string()))?;
    let name = first.rsplit('/').next()?.trim_start_matches(['-', '.']);
    let name = name.strip_suffix("-wrapped").unwrap_or(name);
    Some(name.to_string()).filter(|n| !n.is_empty())
}

/// Under home as `~`; last two parts when deep.
fn folder(path: &Path, home: &Path) -> String {
    let shown = match path.strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() && rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    };
    let parts: Vec<&str> = shown.split('/').collect();
    if parts.len() > 4 { format!("…/{}", parts[parts.len() - 2..].join("/")) } else { shown }
}

/// For apps without a desktop entry.
pub fn pretty(app_id: &str) -> String {
    let last = app_id.rsplit('.').next().unwrap_or(app_id);
    let mut c = last.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => "Window".into(),
    }
}

pub struct Switcher {
    choices: Vec<Choice>,
    selected: usize,
    /// If not its default one.
    window: Option<usize>,
    inside: HashMap<u64, Inside>,
    focus: FocusHandle,
    opened: Instant,
    shown: bool,
    /// Hover only selects after it moves from there.
    pointer: Option<gpui::Point<gpui::Pixels>>,
    moved: bool,
    done: bool,
    /// Diagnostics for `note`.
    last_key: String,
    own_way: u32,
    noted: String,
    keys: Option<Subscription>,
}

impl Drop for Switcher {
    fn drop(&mut self) {
        for closed in ["switcher.apps", "switcher.windows"] {
            crate::component_desktop::set(closed, "[]".into());
        }
    }
}

/// A component's press on an app or a window of it.
pub fn open_told(id: &str, cx: &mut App) {
    let Some(open) = cx.default_global::<Open>().0 else { return };
    let _ = open.update(cx, |this, window, cx| {
        if let Some(i) = this.choices.iter().position(|c| c.app_id == id) {
            this.select(i);
        } else if let Some(w) = this.choices.get(this.selected).and_then(|c| c.windows.iter().position(|w| w.id.to_string() == id)) {
            this.window = Some(w);
        } else {
            return;
        }
        this.finish(true, window, cx);
    });
}

#[derive(Default)]
struct Open(Option<WindowHandle<Switcher>>);
impl Global for Open {}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Next,
    Back,
    NextWindow,
    WindowBack,
}

impl Step {
    /// A single app with several windows: Tab steps its windows.
    fn among(self, choices: &[Choice]) -> Step {
        match self {
            Step::Next if choices.len() == 1 && choices[0].windows.len() > 1 => Step::NextWindow,
            Step::Back if choices.len() == 1 && choices[0].windows.len() > 1 => Step::WindowBack,
            step => step,
        }
    }

    pub fn of(words: &str) -> Step {
        match words {
            "back" => Step::Back,
            "windows" => Step::NextWindow,
            "windows back" => Step::WindowBack,
            _ => Step::Next,
        }
    }
}

/// Call before the first window opens. Inhibits niri's shortcuts while open,
/// including Super+Down and Super+Tab.
pub fn start() {
    #[cfg(target_os = "linux")]
    gpui_linux::inhibit_shortcuts_in("nami-desktop:switcher");
}

pub fn press(step: Step, state: &Entity<State>, cx: &mut App) {
    if let Some(open) = cx.default_global::<Open>().0 {
        if open.update(cx, |this, _, cx| this.step(step, cx)).is_ok() {
            return;
        }
    }
    let choices = choices(state.read(cx));
    if choices.is_empty() {
        return;
    }
    let missing: Vec<String> = choices.iter().map(|c| c.app_id.clone()).filter(|id| known(id).is_none()).collect();
    let focused = state.read(cx).focused;
    let display = display_of(state, cx);
    let Some(display) = display else { return };
    let options = surface::over_screen("switcher", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        // Frosted glass blurs the input region; empty it until the panel shows, or Tab blurs the screen.
        if surface::glass(cx) {
            window.set_input_region(Some(&[]));
        }
        cx.new(|cx: &mut Context<Switcher>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            // The focused app is first, so Next starts at the second.
            let in_use = focused.is_some_and(|f| choices[0].windows.iter().any(|w| w.id == f));
            let mut this = Switcher { selected: 0, window: None, inside: HashMap::new(), focus, opened: Instant::now(), shown: false, pointer: None, moved: false, done: false, last_key: String::new(), own_way: 0, noted: String::new(), keys: None, choices };
            match step.among(&this.choices) {
                Step::Next => this.selected = usize::from(in_use && this.choices.len() > 1),
                Step::Back => this.selected = this.choices.len() - 1,
                Step::NextWindow | Step::WindowBack => this.step(step, cx),
            }
            let several: Vec<Choice> = this.choices.iter().filter(|c| c.windows.len() > 1).cloned().collect();
            if !missing.is_empty() || !several.is_empty() {
                cx.spawn(async move |this, cx| {
                    let inside = cx.background_executor().spawn(async move {
                        look_for(missing);
                        look_inside(&several)
                    });
                    let inside = inside.await;
                    let _ = this.update(cx, |this, cx| {
                        this.inside = inside;
                        cx.notify();
                    });
                })
                .detach();
            }
            cx.spawn_in(window, async move |this, cx| watch(this, cx).await).detach();
            this
        })
    });
    let handle = surface::said("the switcher", opened).ok();
    if let Some(handle) = handle {
        let keys = cx.intercept_keystrokes(move |event, window, cx| take_key(handle, event, window, cx));
        let _ = handle.update(cx, |this, _, _| this.keys = Some(keys));
    }
    cx.set_global(Open(handle));
}

/// Panel focus alone missed keys on real hardware (never in a VM).
fn take_key(handle: WindowHandle<Switcher>, event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let keystroke = &event.keystroke;
    // A lone modifier release also arrives as a keystroke.
    if matches!(keystroke.key.as_str(), "" | "alt" | "shift" | "control" | "platform" | "function") {
        return;
    }
    let here = window.window_handle() == handle.into();
    if here {
        if let Some(Some(this)) = window.root::<Switcher>() {
            this.update(cx, |this, cx| this.key(keystroke, "panel", window, cx));
        }
    } else {
        let _ = handle.update(cx, |this, window, cx| this.key(keystroke, "elsewhere", window, cx));
        cx.stop_propagation();
    }
}

fn display_of(state: &Entity<State>, cx: &App) -> Option<std::rc::Rc<dyn gpui::PlatformDisplay>> {
    let s = state.read(cx);
    let output = s.focused_window().and_then(|w| s.workspaces.iter().find(|ws| Some(ws.id) == w.workspace)).map(|ws| surface::output_id(&ws.output));
    let displays = cx.displays();
    match output.and_then(|id| displays.iter().find(|d| d.uuid().ok() == Some(id)).cloned()) {
        Some(d) => Some(d),
        None => surface::display_in_use(cx),
    }
}

/// Modifier state arrives with keyboard focus, so an earlier release is still detected.
async fn watch(switcher: gpui::WeakEntity<Switcher>, cx: &mut gpui::AsyncWindowContext) {
    loop {
        cx.background_executor().timer(Duration::from_millis(30)).await;
        let going = switcher.update_in(cx, |this, window, cx| {
            if this.done {
                return false;
            }
            let held = window.modifiers();
            if window.is_window_active() && !held.alt && !held.platform {
                this.finish(true, window, cx);
                return false;
            }
            // E.g. under the lock screen.
            if !window.is_window_active() && this.opened.elapsed() > Duration::from_secs(2) {
                this.finish(false, window, cx);
                return false;
            }
            if window.is_window_active() && !this.focus.is_focused(window) {
                window.focus(&this.focus, cx);
            }
            if this.said(window) != this.noted {
                cx.notify();
            }
            if !this.shown && this.opened.elapsed() >= SHOW_AFTER {
                this.shown = true;
                cx.notify();
            }
            true
        });
        if !matches!(going, Ok(true)) {
            return;
        }
    }
}

impl Switcher {
    fn step(&mut self, step: Step, cx: &mut Context<Self>) {
        let n = self.choices.len();
        let step = step.among(&self.choices);
        // So a hand resting on the mouse doesn't re-select the tile under it.
        self.pointer = None;
        self.moved = false;
        match step {
            Step::Next => self.select((self.selected + 1) % n),
            Step::Back => self.select((self.selected + n - 1) % n),
            Step::NextWindow | Step::WindowBack => {
                let windows = self.choices[self.selected].windows.len();
                let at = self.window.unwrap_or_else(|| self.choices[self.selected].usual());
                self.window = Some(if step == Step::NextWindow { (at + 1) % windows } else { (at + windows - 1) % windows });
            }
        }
        cx.notify();
    }

    fn moved(&mut self, e: &gpui::MouseMoveEvent) -> bool {
        let first = *self.pointer.get_or_insert(e.position);
        let (dx, dy) = (f32::from(e.position.x - first.x), f32::from(e.position.y - first.y));
        self.moved |= dx * dx + dy * dy > 16.;
        self.moved
    }

    fn select(&mut self, i: usize) {
        if i != self.selected {
            self.selected = i;
            self.window = None;
        }
    }

    fn chosen(&self) -> Option<u64> {
        let choice = self.choices.get(self.selected)?;
        choice.windows.get(self.window.unwrap_or_else(|| choice.usual())).map(|w| w.id)
    }

    fn finish(&mut self, go: bool, window: &mut Window, _cx: &mut Context<Self>) {
        if self.done {
            return;
        }
        self.done = true;
        note(None);
        let chosen = self.chosen();
        window.remove_window();
        if let Some(id) = chosen.filter(|_| go) {
            niri::focus_window(id);
        }
    }

    /// `via` names the window that received it.
    fn key(&mut self, keystroke: &Keystroke, via: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shift = keystroke.modifiers.shift;
        self.last_key = format!("{}@{via}", keystroke.unparse());
        match keystroke.key.as_str() {
            "escape" => self.finish(false, window, cx),
            "enter" | "space" => self.finish(true, window, cx),
            "tab" => self.step(if shift { Step::Back } else { Step::Next }, cx),
            "right" => self.step(Step::Next, cx),
            "left" => self.step(Step::Back, cx),
            "`" if shift => self.step(Step::WindowBack, cx),
            "~" | "up" => self.step(Step::WindowBack, cx),
            "`" | "down" => self.step(Step::NextWindow, cx),
            _ => cx.notify(),
        }
    }
}

/// Logged by namiOS's patched gpui (gui/vendor/gpui-pre-linux).
fn keys_lost() -> usize {
    std::env::var_os("XDG_RUNTIME_DIR").and_then(|d| std::fs::read_to_string(Path::new(&d).join("nami-desktop-keys-lost")).ok()).map_or(0, |t| t.lines().count())
}

/// For tests/vm-quick.sh and debugging lost keys. `None` removes the file.
fn note(said: Option<&str>) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let file = Path::new(&dir).join("nami-desktop-switcher");
    let _ = match said {
        Some(text) => std::fs::write(&file, text),
        None => std::fs::remove_file(&file),
    };
}

impl Switcher {
    /// For a component that draws it (`switcher.apps`).
    fn tell(&self) {
        let name = |c: &Choice| known(&c.app_id).map_or_else(|| pretty(&c.app_id), |k| k.0);
        let apps: Vec<serde_json::Value> = self.choices.iter().enumerate().map(|(i, c)| serde_json::json!({ "id": c.app_id, "name": name(c), "icon": format!("app:{}", c.app_id), "windows": c.windows.len(), "minimized": c.all_minimized(), "selected": i == self.selected })).collect();
        let windows: Vec<serde_json::Value> = self.choices.get(self.selected).map(|c| {
            let picked = self.window.unwrap_or_else(|| c.usual());
            c.windows.iter().enumerate().map(|(i, w)| serde_json::json!({ "id": w.id.to_string(), "title": if w.title.is_empty() { name(c) } else { w.title.clone() }, "minimized": w.minimized, "selected": i == picked })).collect()
        }).unwrap_or_default();
        crate::component_desktop::set("switcher.apps", serde_json::Value::from(apps).to_string());
        crate::component_desktop::set("switcher.windows", serde_json::Value::from(windows).to_string());
    }

    fn said(&self, window: &Window) -> String {
        let app = self.choices.get(self.selected).map_or("", |c| c.app_id.as_str());
        let picked = self.window.map_or("usual".to_string(), |w| w.to_string());
        format!(
            "app={app} window={picked} shown={} keyboard={} focused={} key={} own-way={} lost={}\n",
            self.shown as u8,
            window.is_window_active() as u8,
            self.focus.is_focused(window) as u8,
            self.last_key,
            self.own_way,
            keys_lost()
        )
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.done {
            let said = self.said(window);
            if said != self.noted {
                note(Some(&said));
                self.noted = said;
            }
        }
        let root = div()
            .id("switcher")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            // Only counted; `take_key` handles every key.
            .on_key_down(cx.listener(|this, _: &KeyDownEvent, _, cx| {
                this.own_way += 1;
                cx.notify();
            }))
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, window, cx| {
                if !e.modifiers.alt && !e.modifiers.platform {
                    this.finish(true, window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.finish(false, window, cx)))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font());
        // (Told at once, so that it's drawn by the time it's shown.)
        let drawn = crate::component_screen::drawn_by(|s| s.switcher, cx).filter(|_| !self.done);
        if drawn.is_some() {
            self.tell();
        }
        if !self.shown {
            return root;
        }
        if let Some(drawn) = drawn {
            return root.child(drawn.placed(false, cx));
        }

        let n = self.choices.len() as f32;
        let room = f32::from(window.viewport_size().width) / crate::look::scale() - 96.;
        let tile = ((room - PADDING * 2.) / n - GAP).clamp(52., TILE);
        let icon = tile * ICON / TILE;
        let plate = color::row_picked();
        // The raw file until the display-size render is ready.
        let pictures: Vec<Option<PathBuf>> = self.choices.iter().map(|c| known(&c.app_id).and_then(|(_, p)| p).map(|p| crate::dock::picture(&p, icon, icon, icon, window, cx))).collect();

        let tiles = self.choices.iter().enumerate().map(|(i, choice)| {
            let (tile_name, _) = known(&choice.app_id).unwrap_or_else(|| (pretty(&choice.app_id), None));
            let picture = pictures.get(i).cloned().flatten();
            let on = i == self.selected;
            div()
                .id(("app", i))
                .role(gpui::Role::Button)
                .aria_label(tile_name.clone())
                .size(px(tile))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(tile * PLATE))
                .cursor_pointer()
                .press()
                .when(on, |d| d.bg(plate))
                .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                    if this.moved(e) && this.selected != i {
                        this.select(i);
                        cx.notify();
                    }
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select(i);
                    this.finish(true, window, cx);
                }))
                .child(
                    div()
                        .size(px(icon))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(choice.all_minimized(), |d| d.opacity(0.55))
                        .child(match picture {
                            Some(path) => img(path).size_full().into_any_element(),
                            None => crate::icons::letter_tile(&tile_name, icon * 0.84).into_any_element(),
                        }),
                )
        });

        let choice = &self.choices[self.selected];
        let (name, _) = known(&choice.app_id).unwrap_or_else(|| (pretty(&choice.app_id), None));
        let picked = self.window.unwrap_or_else(|| choice.usual());
        let list = choice.windows.len() > 1 || choice.all_minimized();
        // Before stepping, only the default window has the dot.
        let stepped = self.window.is_some();
        let first = picked.saturating_sub(TITLES - 1);
        let titles = choice.windows.iter().enumerate().skip(first).take(TITLES).map(|(w, win)| {
            let on = w == picked;
            let lit = on && stepped;
            let (words, quiet, faint) = (color::text(), color::muted(), color::faint());
            let mut about = self.inside.get(&win.id).and_then(|i| i.beside(&win.title));
            let title = match win.title.as_str() {
                "" => about.take().unwrap_or_else(|| name.clone()),
                t => t.to_string(),
            };
            div()
                .id(("window", w))
                .min_h(px(30.))
                .py(px(6.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .cursor_pointer()
                .press_row()
                .when(lit, |d| d.bg(color::row_picked()))
                .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                    if this.moved(e) && this.window != Some(w) {
                        this.window = Some(w);
                        cx.notify();
                    }
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.window = Some(w);
                    this.finish(true, window, cx);
                }))
                .child(div().flex_none().size(px(6.)).rounded_full().when(on, |d| d.bg(rgb(color::text()))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(div().truncate().text_size(px(text::CALLOUT)).text_color(rgb(if on { words } else { quiet })).child(title))
                        .when_some(about, |d, a| d.child(div().truncate().text_size(px(text::CAPTION)).text_color(rgb(if on { quiet } else { faint })).child(a))),
                )
                .when(win.minimized, |d| d.child(div().flex_none().text_size(px(text::CAPTION)).text_color(rgb(faint)).child("Minimized")))
        });
        let more = choice.windows.len().saturating_sub(first + TITLES);
        let hint = (choice.windows.len() > 1).then_some(if stepped { "↑ ↓ to choose a window. Release to switch." } else { "↓ to show windows" });
        let single_title = choice.windows.first().map(|w| w.title.clone()).filter(|t| !list && !t.is_empty() && *t != name);

        let row_width = (tile + GAP) * n - GAP + PADDING * 2.;
        let width = row_width.max(if list { 420. } else { 300. });
        let inner = width - PADDING * 2.;
        let label_width = inner.min(220.);
        let under = (inner - (row_width - PADDING * 2.)) / 2. + self.selected as f32 * (tile + GAP) + tile / 2.;
        let label_left = (under - label_width / 2.).clamp(0., inner - label_width);
        root.child(
            surface::panel_round("panel", RADIUS, cx)
                .w(px(width))
                .flex()
                .flex_col()
                .items_center()
                .p(px(PADDING))
                .gap(px(10.))
                .child(div().flex().flex_none().gap(px(GAP)).children(tiles))
                .child(
                    div().w_full().child(
                        div()
                            .ml(px(label_left))
                            .w(px(label_width))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(2.))
                            .pb(px(2.))
                            .child(div().max_w_full().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(name.clone())))
                            .when_some(single_title, |d, t| d.child(div().max_w_full().px(px(8.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(t)))),
                    ),
                )
                .when(list, |d| {
                    d.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .pt(px(8.))
                            .border_t_1()
                            .border_color(color::hairline())
                            .children(titles)
                            .when(more > 0, |d| d.child(div().px(px(10.)).pt(px(2.)).text_size(px(text::CAPTION)).text_color(rgb(color::faint())).child(format!("and {more} more"))))
                            .when_some(hint, |d, h| d.child(div().w_full().flex().justify_center().pt(px(6.)).text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(h))),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppWindow;

    fn window(id: u64, app: &str, used: f64, minimized: bool) -> AppWindow {
        AppWindow { id, app_id: app.into(), title: format!("{app} {id}"), used, minimized, workspace: Some(1), pid: None, floating: true, hidden: false, tile: Default::default() }
    }

    #[test]
    fn apps_by_when_they_were_used_the_focused_one_first() {
        let state = State { windows: vec![window(1, "files", 10., false), window(2, "term", 30., false), window(3, "web", 20., false), window(4, "term", 5., true)], focused: Some(1), ..Default::default() };
        let c = choices(&state);
        let apps: Vec<&str> = c.iter().map(|c| c.app_id.as_str()).collect();
        assert_eq!(apps, ["files", "term", "web"]);
        assert_eq!(c[1].windows.iter().map(|w| w.id).collect::<Vec<_>>(), [2, 4]);
    }

    #[test]
    fn a_minimized_window_comes_back_when_its_app_has_no_other() {
        let state = State { windows: vec![window(1, "files", 30., true), window(2, "files", 10., false), window(3, "web", 20., true)], ..Default::default() };
        let c = choices(&state);
        // The visible window, though the other was used more recently.
        assert_eq!(c.iter().find(|c| c.app_id == "files").unwrap().usual(), 1);
        let web = c.iter().find(|c| c.app_id == "web").unwrap();
        assert!(web.all_minimized());
        assert_eq!(web.windows[web.usual()].id, 3);
    }

    #[test]
    fn names_for_apps_without_an_entry() {
        assert_eq!(pretty("org.gnome.Nautilus"), "Nautilus");
        assert_eq!(pretty("ghostty"), "Ghostty");
        assert_eq!(pretty(""), "Window");
    }

    #[test]
    fn what_each_press_says() {
        assert_eq!(Step::of(""), Step::Next);
        assert_eq!(Step::of("back"), Step::Back);
        assert_eq!(Step::of("windows"), Step::NextWindow);
        assert_eq!(Step::of("windows back"), Step::WindowBack);
    }

    /// A fake /proc: a terminal (pid 100) with its shells and their foreground processes.
    fn terminal(name: &str, shells: &[(i32, &str, i32)]) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("nami-switcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (proc, home) = (root.join("proc"), root.join("home"));
        std::fs::create_dir_all(home.join("dev/nami")).unwrap();
        std::fs::create_dir_all(proc.join("100/task/100")).unwrap();
        let children: Vec<String> = shells.iter().map(|s| s.0.to_string()).chain(["300".into()]).collect();
        std::fs::write(proc.join("100/task/100/children"), children.join(" ")).unwrap();
        // Not a session leader on a tty: a helper process.
        std::fs::create_dir_all(proc.join("300")).unwrap();
        std::fs::write(proc.join("300/stat"), "300 (gtk helper) S 100 100 100 0 -1 0").unwrap();
        for &(pid, run, front) in shells {
            std::fs::create_dir_all(proc.join(pid.to_string())).unwrap();
            std::fs::write(proc.join(format!("{pid}/stat")), format!("{pid} (zsh) S 100 {pid} {pid} 34816 {front} 0")).unwrap();
            std::fs::write(proc.join(format!("{pid}/cmdline")), "-zsh\0").unwrap();
            std::os::unix::fs::symlink(&home, proc.join(format!("{pid}/cwd"))).unwrap();
            if front != pid {
                std::fs::create_dir_all(proc.join(front.to_string())).unwrap();
                std::fs::write(proc.join(format!("{front}/cmdline")), format!("{run}\0--resume\0")).unwrap();
                std::os::unix::fs::symlink(home.join("dev/nami"), proc.join(format!("{front}/cwd"))).unwrap();
            }
        }
        (proc, home)
    }

    #[test]
    fn what_runs_in_a_terminal_and_where() {
        let (proc, home) = terminal("running", &[(200, "/nix/store/x-claude/bin/.claude-wrapped", 400)]);
        let running = inside(&proc, 100, &home).unwrap();
        assert_eq!(running.beside("✳ wcm").as_deref(), Some("claude in ~/dev/nami"));
        assert_eq!(running.beside("claude").as_deref(), Some("~/dev/nami"));
        assert_eq!(running.beside("claude: ~/dev/nami"), None);
        assert_eq!(running.beside("").as_deref(), Some("claude in ~/dev/nami"));
        let (proc, home) = terminal("waiting", &[(200, "", 200)]);
        assert_eq!(inside(&proc, 100, &home), Some(Inside { program: None, folder: Some("~".into()) }));
        let (proc, home) = terminal("tabs", &[(200, "", 200), (201, "", 201)]);
        assert_eq!(inside(&proc, 100, &home), None);
        assert_eq!(inside(&proc, 999, &home), None);
    }

    #[test]
    fn folders_as_theyre_shown() {
        let home = Path::new("/home/ada");
        assert_eq!(folder(Path::new("/home/ada"), home), "~");
        assert_eq!(folder(Path::new("/home/ada/dev/nami"), home), "~/dev/nami");
        assert_eq!(folder(Path::new("/home/ada/dev/nami/gui/src"), home), "…/gui/src");
        assert_eq!(folder(Path::new("/etc"), home), "/etc");
        assert_eq!(folder(Path::new("/home/adam"), home), "/home/adam");
    }

    #[test]
    fn one_apps_windows_by_tab() {
        let win = |id| Win { id, title: String::new(), minimized: false, pid: None };
        let one = vec![Choice { app_id: "ghostty".into(), windows: vec![win(3), win(2)] }];
        assert_eq!(Step::Next.among(&one), Step::NextWindow);
        assert_eq!(Step::Back.among(&one), Step::WindowBack);
        let alone = vec![Choice { app_id: "ghostty".into(), windows: vec![win(3)] }];
        assert_eq!(Step::Next.among(&alone), Step::Next);
        let two = vec![one[0].clone(), Choice { app_id: "firefox".into(), windows: vec![win(5)] }];
        assert_eq!(Step::Next.among(&two), Step::Next);
    }
}
