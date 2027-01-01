//! The welcome tour (`nami-gui --welcome`): one topic per page, each with a small animation.
//! Choices are written to user.nami as Settings writes them, so the desktop updates live.
//! Pages chosen at first-start setup (login/setup.rs) are skipped. On Try the Keys and Window Keys
//! the welcome holds niri's shortcuts; Try the Keys is shown once (~/.local/state/nami/keys-tried).
//! `--how` shows only the How namiOS Works pages.

use std::collections::HashMap;
use std::sync::Arc;

use crate::look::Type as _;
use gpui::prelude::*;
use crate::look::Press;
use gpui::{div, rgb, Animation, AnimationExt, AnyElement, Context, Div, ElementId, FocusHandle, FontWeight, KeyDownEvent, RenderImage, SharedString, Window};
use crate::look::px;

use crate::look::Stop;
use crate::look::text;
use crate::look::button;
use crate::ui::color;
use crate::namios::try_keys::{self, Row, What};
use crate::namios::window_keys::{self, Lesson, Taught};
use crate::namios::welcome_art::{self as art, Going};

pub struct Welcome {
    page: usize,
    /// 1 forward, -1 back, 0 initially.
    dir: f32,
    from_stick: bool,
    focus: FocusHandle,
    /// "light", "dark" or "auto".
    look: String,
    accent: String,
    /// Wallpaper path without effect.
    wallpaper: String,
    glass: &'static str,
    /// As Settings' values.
    lens: &'static str,
    text_size: &'static str,
    dock_on: bool,
    dock_position: String,
    dock_hide: bool,
    /// Picked here; the bool is whether it's applied yet.
    mode: &'static str,
    mode_set: bool,
    /// Mac: Super as Command, else Linux.
    mac: bool,
    swap: bool,
    chosen: bool,
    /// `--how`, from Settings.
    how: bool,
    way: Way,
    swipes: crate::settings_index::Swipes,
    /// Previews arrive as they finish rendering.
    walls: Vec<String>,
    previews: HashMap<String, Arc<RenderImage>>,
    /// Try the Keys state; `generation` tags the latest niri query.
    keys_tried: bool,
    try_rows: Vec<Row>,
    ticked: Vec<What>,
    last_try: Option<What>,
    holding: bool,
    asking: u32,
    /// Window Keys state; a counter bumped per press restarts the animation.
    lessons: Vec<Taught>,
    learned: Vec<Lesson>,
    lesson: Lesson,
    lesson_turn: usize,
    last_learned: Option<Lesson>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Hello,
    Windows,
    Keys,
    Workspaces,
    Appearance,
    Wallpaper,
    Dock,
    WindowKeys,
    TryKeys,
    Files,
    Undo,
    Anywhere,
    /// Settings first.
    Finish,
    Install,
}

impl Page {
    fn how(self) -> bool {
        matches!(self, Page::Files | Page::Undo | Page::Anywhere)
    }

    /// Read by tests/vm-quick.sh and tests/iso.sh.
    fn word(self) -> &'static str {
        match self {
            Page::Hello => "hello",
            Page::Windows => "windows",
            Page::Keys => "keys",
            Page::Workspaces => "workspaces",
            Page::Appearance => "appearance",
            Page::Wallpaper => "wallpaper",
            Page::Dock => "dock",
            Page::WindowKeys => "window-keys",
            Page::TryKeys => "try-keys",
            Page::Files => "files",
            Page::Undo => "undo",
            Page::Anywhere => "anywhere",
            Page::Finish => "finish",
            Page::Install => "install",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Trackpad,
    Mouse,
    Keyboard,
}

/// `chosen`: picked at first-start setup. `arranged`: Tiling or Scrolling. `tried`: Try the Keys done.
fn pages_of(how: bool, chosen: bool, windows: bool, arranged: bool, tried: bool, from_stick: bool) -> Vec<Page> {
    if how {
        return vec![Page::Files, Page::Undo, Page::Anywhere];
    }
    let mut all = vec![Page::Hello];
    if windows {
        all.push(Page::Windows);
    }
    if !chosen {
        all.push(Page::Keys);
    }
    if windows {
        all.push(Page::Workspaces);
        if arranged {
            all.push(Page::WindowKeys);
        }
    }
    if !chosen {
        all.push(Page::Appearance);
    }
    all.extend([Page::Wallpaper, Page::Dock]);
    if !tried {
        all.push(Page::TryKeys);
    }
    // From the USB drive, Try It or Install It is the end: "You're All Set" before it would mislead.
    all.push(if from_stick { Page::Install } else { Page::Finish });
    all
}

impl Welcome {
    pub fn new(from_stick: bool, first_login: bool, how: bool, cx: &mut Context<Self>) -> Self {
        let now = crate::look::windows_mode();
        let file = own_file();
        let swap = file["namios"]["keyboard"]["swap-alt-super"].as_bool() == Some(true);
        let chosen = chosen_at_setup();
        // New systems start in Scrolling, but the welcome preselects Floating, applied once the
        // Windows page is left forward or a choice is clicked. Reopened from Settings, keeps the layout.
        let new_computer = first_login || from_stick;
        let mut mode = if now == "scrolling" && new_computer && chosen.is_none() && crate::namios::pages::setup::windows_switch().is_some() { "floating" } else { now };
        // The layout is per-session: apply the setup choice at first login.
        if let (true, Some(mode_chosen)) = (first_login, chosen.as_deref()) {
            if let (Some(script), Some(chosen_mode)) = (crate::namios::pages::setup::windows_switch(), ["floating", "tiling", "scrolling"].into_iter().find(|m| *m == mode_chosen)) {
                mode = chosen_mode;
                if chosen_mode != now {
                    std::thread::spawn(move || crate::namios::pages::setup::run_switch(&script, chosen_mode));
                }
            }
        }
        let chosen = chosen.is_some();
        // New users default to Mac key mode, also when setup chose only a layout or look.
        let mac = match file["namios"]["keyboard"]["keys"].as_str() {
            Some(keys) => keys == "mac",
            None if first_login => {
                set_mine(&["namios", "keyboard", "keys"], "mac");
                true
            }
            None => false,
        };
        let try_rows = try_keys::rows(None, mac, mode == "floating");
        let lessons = window_keys::lessons(None, mac, window_keys::Layout::of(mode));
        let look = &file["namios"]["appearance"];
        let wallpaper = crate::wall::named(look["wallpaper"].as_str().unwrap_or(crate::wall::default()));
        // As in Settings.
        let mut walls = crate::namios::pages::preferences::wallpapers(&wallpaper);
        walls.sort_by_key(|w| w != crate::wall::OWN);
        let trackpad = crate::namios::pages::preferences::has_trackpad();
        let mut w = Welcome {
            page: 0,
            dir: 0.,
            from_stick,
            focus: cx.focus_handle(),
            look: look_now(),
            accent: crate::themes::accent_or_default(look["accent"].as_str()).to_string(),
            wallpaper,
            glass: crate::look::Glass::chosen(look["glass"].as_str(), look["blur"].as_str()).word(),
            lens: word_of(look["lens"].as_str(), LEVELS, "off"),
            text_size: word_of(look["text-size"].as_str(), TEXT_SIZES, "medium"),
            dock_on: false,
            dock_position: "bottom".into(),
            dock_hide: false,
            mode,
            mode_set: mode == now,
            mac,
            swap,
            chosen,
            how,
            way: if trackpad { Way::Trackpad } else { Way::Mouse },
            swipes: swipes_of(&file),
            walls,
            previews: HashMap::new(),
            keys_tried: keys_tried_before(),
            try_rows,
            ticked: Vec::new(),
            last_try: None,
            holding: false,
            asking: 0,
            lessons,
            learned: Vec::new(),
            lesson: Lesson::Go,
            lesson_turn: 0,
            last_learned: None,
        };
        w.read_dock(&file);
        w.make_previews(cx);
        // Seen once it's up (nami-welcome.service checks), so a failed start shows it again.
        if first_login {
            if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
                let dir = std::path::Path::new(&home).join(".local/state/nami");
                let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("welcomed"), ""));
            }
        }
        w
    }

    /// `--at workspaces`, optionally with an input method (`--at workspaces:keyboard`).
    pub fn open_at(&mut self, at: &str) {
        let (word, way) = at.split_once(':').unwrap_or((at, ""));
        if let Some(i) = self.pages().iter().position(|p| p.word() == word) {
            self.page = i;
        }
        match way {
            "trackpad" => self.way = Way::Trackpad,
            "mouse" => self.way = Way::Mouse,
            "keyboard" => self.way = Way::Keyboard,
            _ => {}
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    fn pages(&self) -> Vec<Page> {
        pages_of(self.how, self.chosen, crate::namios::pages::setup::windows_switch().is_some(), self.mode != "floating", self.keys_tried, self.from_stick)
    }

    fn turn(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let pages = self.pages();
        if by > 0 && pages.get(self.page) == Some(&Page::Windows) && !self.mode_set {
            self.set_mode(self.mode, cx);
        }
        let to = self.page as isize + by;
        if to >= self.pages().len() as isize {
            self.close(window);
        } else if to >= 0 {
            self.go(to as usize, window, cx);
        }
        cx.notify();
    }

    fn go(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        // Jumping past Windows (page dots) applies the preselected layout, as Continue does.
        if !self.mode_set && self.pages().iter().position(|p| *p == Page::Windows).is_some_and(|at| at >= self.page && to > at) {
            self.set_mode(self.mode, cx);
        }
        self.dir = if to > self.page { 1. } else { -1. };
        self.page = to;
        // Switching to Floating may have turned the Dock on.
        if self.pages().get(to) == Some(&Page::Dock) {
            self.read_dock(&own_file());
        }
        // The control that had focus on the previous page is gone.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Before Install namiOS; applies the layout if not yet done.
    fn skip_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pages = self.pages();
        match pages.iter().position(|p| matches!(p, Page::Finish | Page::Install)) {
            Some(finish) if !self.how => {
                if !self.mode_set && pages.iter().position(|p| *p == Page::Windows).is_some_and(|at| at >= self.page) {
                    self.set_mode(self.mode, cx);
                }
                self.go(finish, window, cx);
            }
            _ => self.close(window),
        }
    }

    /// Closed early (Esc, close button, Super+Q): the preselected layout still applies, or a new
    /// computer stays in Scrolling with no Dock.
    pub fn settle(&mut self) {
        if !self.mode_set {
            self.mode_set = true;
            if let Some(script) = crate::namios::pages::setup::windows_switch() {
                crate::namios::pages::setup::run_switch(&script, self.mode);
            }
        }
    }

    fn close(&mut self, window: &mut Window) {
        self.settle();
        window.remove_window();
    }

    fn read_dock(&mut self, file: &serde_yaml::Value) {
        let dock = &file["namios"]["dock"];
        self.dock_on = dock["on"].as_bool().unwrap_or(false);
        self.dock_position = dock["position"].as_str().filter(|p| ["left", "bottom", "right"].contains(p)).unwrap_or("bottom").to_string();
        self.dock_hide = dock["hide"].as_bool().unwrap_or(false);
    }

    /// Previews cached on disk by Settings take ~1 ms each; others ~200 ms.
    fn make_previews(&self, cx: &mut Context<Self>) {
        let walls = self.walls.clone();
        let size = crate::namios::pages::preferences::PREVIEW;
        cx.spawn(async move |this, cx| {
            for wall in walls {
                let path = wall.clone();
                let picture = cx.background_executor().spawn(async move { crate::wall::preview(std::path::Path::new(&path), size.0, size.1) }).await;
                let gone = this.update(cx, |w, cx| {
                    if let Some(picture) = picture {
                        w.previews.insert(wall, picture);
                        cx.notify();
                    }
                });
                if gone.is_err() {
                    return;
                }
            }
        })
        .detach();
    }
}

fn swipes_of(file: &serde_yaml::Value) -> crate::settings_index::Swipes {
    let pad = &file["namios"]["trackpad"];
    crate::settings_index::trackpad_swipes(pad["swipe-workspaces"].as_str(), pad["mission-control"].as_str(), pad["three-finger-drag"].as_bool() == Some(true))
}

/// Stored at /var/lib/namios-greeter-look/<user>.windows; Some means look and keys were chosen too.
fn chosen_at_setup() -> Option<String> {
    let me = std::env::var("USER").ok().filter(|u| !u.is_empty() && !u.contains('/'))?;
    std::fs::read_to_string(format!("/var/lib/namios-greeter-look/{me}.windows")).ok().map(|m| m.trim().to_string())
}

/// Nothing persists there (a `nami usb` drive does).
fn live() -> bool {
    std::fs::read_to_string("/proc/cmdline").is_ok_and(|l| live_in(&l))
}

/// It has a `tray.live=` parameter (namios/src/iso.rs).
fn live_in(cmdline: &str) -> bool {
    cmdline.split_whitespace().any(|w| w.starts_with("tray.live="))
}

fn keys_tried_file() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| std::path::Path::new(&h).join(".local/state/nami/keys-tried"))
}

fn keys_tried_before() -> bool {
    keys_tried_file().is_some_and(|f| f.exists())
}

fn mark_keys_tried() {
    if let Some(file) = keys_tried_file() {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, "");
    }
}

/// Else GNOME's color-scheme (setup may have set dark).
fn look_now() -> String {
    let text = std::fs::read_to_string(crate::nami::user_file()).unwrap_or_default();
    crate::nami::yaml(&text).ok().and_then(|u| u["namios"]["appearance"]["look"].as_str().map(str::to_string)).unwrap_or_else(|| {
        let scheme = crate::bounded::text("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"], std::time::Duration::from_secs(2));
        if scheme.contains("dark") { "dark" } else { "light" }.into()
    })
}

/// Edits run one at a time on a worker thread: concurrent ones would overwrite each other.
fn set_mine(path: &'static [&'static str], value: impl Into<serde_json::Value>) {
    static TOLD: std::sync::OnceLock<std::sync::Mutex<std::sync::mpsc::Sender<serde_json::Value>>> = std::sync::OnceLock::new();
    let value = value.into();
    // A value equal to the "without" default is unset rather than written.
    let op = if crate::settings_index::without(path, &value) { serde_json::json!({ "unset": { "path": path } }) } else { serde_json::json!({ "set": { "path": path, "value": value } }) };
    let told = TOLD.get_or_init(|| {
        let (send, asked) = std::sync::mpsc::channel::<serde_json::Value>();
        std::thread::spawn(move || {
            for op in asked {
                let _ = crate::nami::edit(&crate::nami::user_file(), op);
            }
        });
        std::sync::Mutex::new(send)
    });
    if let Ok(told) = told.lock() {
        let _ = told.send(op);
    }
}

/// Null if unreadable.
fn own_file() -> serde_yaml::Value {
    crate::nami::yaml(&std::fs::read_to_string(crate::nami::user_file()).unwrap_or_default()).unwrap_or(serde_yaml::Value::Null)
}

impl Welcome {
    fn pick_keys(&mut self, mac: bool, cx: &mut Context<Self>) {
        self.mac = mac;
        set_mine(&["namios", "keyboard", "keys"], if mac { "mac" } else { "linux" });
        cx.notify();
    }

    /// A new key mode takes a moment to reach niri: retries up to 10 times, 500 ms apart.
    fn ask_keys(&mut self, cx: &mut Context<Self>) {
        self.asking += 1;
        let turn = self.asking;
        cx.spawn(async move |this, cx| {
            for _ in 0..10 {
                let said = crate::bounded::apart(crate::shortcuts::bound).await.flatten();
                let again = this
                    .update(cx, |w, cx| {
                        if w.asking != turn {
                            return false;
                        }
                        match said {
                            Some((binds, mac)) if mac == w.mac => {
                                w.try_rows = try_keys::rows(Some(&binds), w.mac, w.mode == "floating");
                                w.lessons = window_keys::lessons(Some(&binds), w.mac, window_keys::Layout::of(w.mode));
                                cx.notify();
                                false
                            }
                            Some(_) => true,
                            None => false,
                        }
                    })
                    .unwrap_or(false);
                if !again {
                    return;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            }
        })
        .detach();
    }

    /// Close and quit do nothing, as they'd close the welcome.
    fn tried(&mut self, what: What, cx: &mut Context<Self>) {
        if !self.ticked.contains(&what) {
            self.ticked.push(what);
        }
        self.last_try = Some(what);
        let open = match what {
            What::Search => Some("launcher"),
            What::All => Some("keys"),
            _ => None,
        };
        if let Some(open) = open {
            let _ = std::process::Command::new("nami-desktop").arg(open).spawn();
        }
        if self.try_rows.iter().all(|r| self.ticked.contains(&r.what)) {
            mark_keys_tried();
        }
        cx.notify();
    }

    fn try_picture(&self) -> Div {
        let reduced = crate::motion::reduced();
        let rows = self.try_rows.iter().enumerate().map(|(i, row)| {
            let done = self.ticked.contains(&row.what);
            let tick = div().size(px(18.)).flex_none().flex().items_center().justify_center();
            let tick = if done {
                let mark = div().size(px(18.)).flex_none().overflow_hidden().rounded_full().bg(rgb(color::accent_fill())).flex().items_center().justify_center().child(crate::icons::glyph("check", 12., color::on_accent()));
                if reduced {
                    tick.child(mark).into_any_element()
                } else {
                    tick.child(mark.with_animation(ElementId::Name(format!("tick-{}", row.what.name()).into()), Animation::new(crate::motion::ms(TICK)).with_easing(crate::motion::ease_out()), |el, t| el.size(px(10. + 8. * t)).opacity(0.4 + 0.6 * t))).into_any_element()
                }
            } else {
                tick.child(div().size(px(18.)).rounded_full().border_1().border_color(rgb(color::field_line()))).into_any_element()
            };
            let caps = row.caps().into_iter().map(move |c| keycap(c, done));
            div()
                .id(ElementId::Name(format!("try-{}", row.what.name()).into()))
                .h(px(36.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(10.))
                .when(i > 0, |d| d.border_t_1().border_color(rgb(color::line())))
                .role(gpui::Role::Row)
                .aria_label(format!("{}, {}{}", row.what.name(), row.key, if done { ", tried" } else { "" }))
                .child(tick)
                .child(div().flex_1().text_size(px(text::CALLOUT)).when(done, |d| d.font_weight(FontWeight::MEDIUM)).child(row.what.name()))
                .child(div().flex().gap(px(4.)).children(caps))
        });
        picture_ground().child(div().w(px(400.)).flex().flex_col().overflow_hidden().rounded(crate::look::round(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::field_line())).bg(rgb(color::panel())).shadow(crate::look::soft_shadow()).children(rows))
    }

    fn try_said(&self) -> String {
        let Some(what) = self.last_try else { return "Welcome stays open while you try them.".into() };
        match what {
            What::Search => "Press Esc to close Search.".into(),
            What::All => "Press Esc to close the list.".into(),
            What::Close => "Closes the front window. Welcome stays open for now.".into(),
            What::Quit => "Quits the front app. Welcome stays open for now.".into(),
            What::Switch => {
                let caps = self.try_rows.iter().find(|r| r.what == What::Switch).map(Row::caps).unwrap_or_default();
                match caps.split_last() {
                    Some((key, held)) if !held.is_empty() => format!("Keep holding {} and press {key} again to choose an app.", held.join(" and ")),
                    _ => "Goes to the app you used last.".into(),
                }
            }
        }
    }

    /// Windows don't move: niri's keys are held.
    fn learn(&mut self, lesson: Lesson, cx: &mut Context<Self>) {
        if !self.learned.contains(&lesson) {
            self.learned.push(lesson);
        }
        self.last_learned = Some(lesson);
        self.show_lesson(lesson, cx);
    }

    fn show_lesson(&mut self, lesson: Lesson, cx: &mut Context<Self>) {
        self.lesson = lesson;
        self.lesson_turn += 1;
        cx.notify();
    }

    fn window_keys_picture(&self, cx: &mut Context<Self>) -> Div {
        let reduced = crate::motion::reduced();
        let moves = art::moving(cx);
        let tiling = self.mode == "tiling";
        let shown = self.lessons.iter().find(|t| t.lesson == self.lesson).or(self.lessons.first());
        let screen = shown.map(|t| {
            let (lesson, other) = (t.lesson, t.name == "Fill the Screen" || t.lesson == Lesson::Width && t.shown.len() > 1);
            art::looped(("window-keys", self.lesson_turn * 8 + lesson as usize), art::WINDOW_KEYS, moves, art::WINDOW_KEYS_STILL, move |t| art::window_keys_screen(lesson, tiling, other, t))
        });
        let shown_lesson = shown.map(|t| t.lesson);
        let rows = self.lessons.iter().enumerate().map(|(i, taught)| {
            let done = self.learned.contains(&taught.lesson);
            let on = shown_lesson == Some(taught.lesson);
            let tick = div().size(px(16.)).flex_none().flex().items_center().justify_center();
            let tick = if done {
                let mark = div().size(px(16.)).flex_none().overflow_hidden().rounded_full().bg(rgb(color::accent_fill())).flex().items_center().justify_center().child(crate::icons::glyph("check", 12., color::on_accent()));
                if reduced {
                    tick.child(mark).into_any_element()
                } else {
                    tick.child(mark.with_animation(ElementId::Name(format!("learned-{}", taught.lesson.word()).into()), Animation::new(crate::motion::ms(TICK)).with_easing(crate::motion::ease_out()), |el, t| el.size(px(9. + 7. * t)).opacity(0.4 + 0.6 * t))).into_any_element()
                }
            } else {
                tick.child(div().size(px(16.)).rounded_full().border_1().border_color(rgb(color::field_line()))).into_any_element()
            };
            let lesson = taught.lesson;
            div()
                .id(ElementId::Name(format!("window-key-{}", lesson.word()).into()))
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .press_row()
                .when(i > 0, |d| d.border_t_1().border_color(rgb(color::line())))
                .when(on, |d| d.bg(rgb(color::soft())))
                .role(gpui::Role::Button)
                .aria_label(format!("{}, {}{}", taught.name, taught.said(), if done { ", tried" } else { "" }))
                .child(tick)
                .child(div().flex_1().text_size(px(text::CALLOUT)).when(done || on, |d| d.font_weight(FontWeight::MEDIUM)).child(taught.name))
                .child(div().flex().gap(px(3.)).children(taught.caps().into_iter().map(move |c| keycap(c, done))))
                .stop(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.show_lesson(lesson, cx)))
        });
        let list = div().w(px(372.)).flex().flex_col().overflow_hidden().rounded(crate::look::round(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::field_line())).bg(rgb(color::panel())).shadow(crate::look::soft_shadow()).children(rows);
        picture_ground().gap(px(24.)).children(screen).child(list)
    }

    fn window_keys_said(&self) -> String {
        match self.lessons.iter().find(|t| t.lesson == self.lesson) {
            Some(t) if self.last_learned == Some(t.lesson) => t.about.clone(),
            Some(t) => format!("{}: {}", t.said(), t.about),
            None => String::new(),
        }
    }

    fn swap_keys(&mut self, cx: &mut Context<Self>) {
        self.swap = !self.swap;
        set_mine(&["namios", "keyboard", "swap-alt-super"], self.swap);
        cx.notify();
    }

    /// Super in Mac mode (beside space when Alt and Super are swapped), Ctrl in Linux mode.
    fn keys_picture(&self) -> Div {
        let cap = |name: &'static str, w: f32, lit: bool| {
            div()
                .w(px(w))
                .h(px(46.))
                .flex()
                .items_end()
                .p(px(8.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .border(px(if lit { 2. } else { 1. }))
                .border_b(px(if lit { 3. } else { 2. }))
                .border_color(rgb(if lit { color::text() } else { color::field_line() }))
                .bg(rgb(color::panel()))
                .text_size(px(text::META))
                .font_weight(if lit { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .text_color(rgb(if lit { color::text() } else { color::muted() }))
                .child(name)
        };
        let (beside, after) = if self.swap { ("Super", "Alt") } else { ("Alt", "Super") };
        let row = div()
            .flex()
            .gap(px(6.))
            .child(cap("Ctrl", 62., !self.mac))
            .child(cap(after, 62., self.mac && after == "Super"))
            .child(cap(beside, 62., self.mac && beside == "Super"))
            .child(cap("", 230., false))
            .child(cap("C", 46., true));
        let said = if self.mac { "Super+C copies." } else { "Ctrl+C copies." };
        picture_ground().child(div().flex().flex_col().items_center().gap(px(16.)).child(row).child(aside(said)))
    }

    fn set_look(&mut self, look: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.look = look.to_string();
        set_mine(&["namios", "appearance", "look"], look);
        // The desktop's notification arrives later.
        if look != "auto" {
            color::DARK.store(look == "dark", std::sync::atomic::Ordering::Relaxed);
            window.refresh();
        }
        cx.notify();
    }

    fn set_accent(&mut self, accent: &'static str, cx: &mut Context<Self>) {
        self.accent = accent.to_string();
        set_mine(&["namios", "appearance", "accent"], accent);
        {
            let look = &own_file()["namios"]["appearance"];
            crate::themes::apply(look["theme"].as_str(), Some(accent), crate::designs::named(look));
        }
        cx.notify();
    }

    fn set_wallpaper(&mut self, wall: String, cx: &mut Context<Self>) {
        self.wallpaper = wall.clone();
        set_mine(&["namios", "appearance", "wallpaper"], wall);
        cx.notify();
    }

    fn set_glass(&mut self, glass: &'static str, cx: &mut Context<Self>) {
        self.glass = glass;
        set_mine(crate::settings_index::GLASS, glass);
        cx.notify();
    }

    fn set_lens(&mut self, lens: &'static str, cx: &mut Context<Self>) {
        self.lens = lens;
        set_mine(&["namios", "appearance", "lens"], lens);
        cx.notify();
    }

    fn set_text_size(&mut self, size: &'static str, cx: &mut Context<Self>) {
        self.text_size = size;
        set_mine(&["namios", "appearance", "text-size"], size);
        cx.notify();
    }

    fn set_dock(&mut self, on: Option<bool>, position: Option<&'static str>, hide: Option<bool>, cx: &mut Context<Self>) {
        if let Some(on) = on {
            self.dock_on = on;
            set_mine(&["namios", "dock", "on"], on);
        }
        if let Some(position) = position {
            self.dock_position = position.to_string();
            set_mine(&["namios", "dock", "position"], position);
        }
        if let Some(hide) = hide {
            self.dock_hide = hide;
            set_mine(&["namios", "dock", "hide"], hide);
        }
        cx.notify();
    }

    /// Same switch script as Settings and Super+Shift+T; Floating turns the Dock on.
    fn set_mode(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        self.mode = mode;
        self.mode_set = true;
        self.try_rows = try_keys::rows(None, self.mac, mode == "floating");
        self.lessons = window_keys::lessons(None, self.mac, window_keys::Layout::of(mode));
        let Some(script) = crate::namios::pages::setup::windows_switch() else { return };
        cx.spawn(async move |this, cx| {
            cx.background_executor().spawn(async move { crate::namios::pages::setup::run_switch(&script, mode) }).await;
            let _ = this.update(cx, |w, cx| {
                w.read_dock(&own_file());
                cx.notify();
            });
        })
        .detach();
    }

    fn look_picture(&self) -> Div {
        let wall = self.previews.get(&self.wallpaper).cloned();
        let (w, h) = (330., 118.);
        let frost = frost_of(self.glass);
        let rim = rim_of(self.lens);
        let pane = |el: Div| {
            el.bg(gpui::Rgba { a: frost, ..rgb(color::panel()) })
                .border_1()
                .border_color(gpui::Rgba { a: rim, ..rgb(0xffffff) })
                .when(rim > 0., |d| d.shadow(crate::look::lit_edge()))
        };
        let words = text_px(self.text_size);
        let window = div()
            .absolute()
            .left(px(22.))
            .top(px(18.))
            .w(px(160.))
            .h(px(76.))
            .rounded(crate::look::round(7.))
            .bg(rgb(color::panel()))
            .border_1()
            .border_color(rgb(color::field_line()))
            .shadow(crate::look::soft_shadow())
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().text_size(px(words)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::text())).child("Ada's Notes"))
            .child(div().text_size(px(words - 2.)).text_color(rgb(color::muted())).child("Today"))
            .child(div().mt_auto().h(px(16.)).w(px(54.)).rounded(crate::look::round(5.)).bg(rgb(color::default_fill())));
        let panel = pane(div().absolute().right(px(18.)).top(px(18.)).w(px(106.)).h(px(66.)).rounded(crate::look::round(10.)).p(px(9.)).flex().flex_col().gap(px(6.)))
            .child(div().flex().gap(px(6.)).child(div().size(px(22.)).rounded_full().bg(rgb(color::accent_fill()))).child(div().size(px(22.)).rounded_full().bg(rgb(color::soft()))).child(div().size(px(22.)).rounded_full().bg(rgb(color::soft()))))
            .child(div().h(px(6.)).w(px(80.)).rounded(crate::look::round(3.)).bg(rgb(color::line())))
            .child(div().h(px(6.)).w(px(60.)).rounded(crate::look::round(3.)).bg(rgb(color::line())));
        let dock = pane(div().absolute().bottom(px(5.)).left(px(105.)).w(px(120.)).h(px(20.)).rounded(crate::look::round(7.)).flex().items_center().justify_center().gap(px(5.)))
            .children((0..5).map(|_| div().size(px(11.)).rounded(crate::look::round(3.)).bg(rgb(0x7d8aa3))));
        let ground = div()
            .relative()
            .w(px(w))
            .h(px(h))
            .flex_none()
            .overflow_hidden()
            .rounded(crate::look::round(crate::look::shape::CONTROL))
            .bg(rgb(0x5b6f93))
            .border_1()
            .border_color(rgb(color::field_line()))
            .when_some(wall, |d, p| d.child(gpui::img(p).absolute().top_0().left_0().size_full().object_fit(gpui::ObjectFit::Cover)))
            .child(div().absolute().top_0().left_0().right_0().h(px(9.)).bg(gpui::rgba(0x00000033)))
            .child(window)
            .child(panel)
            .child(dock);
        picture_ground().h(px(APPEARANCE_PICTURE)).child(ground)
    }

    fn look_row(&self, name: &'static str, tiles: impl IntoIterator<Item = AnyElement>) -> Div {
        div()
            .w(px(560.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().w(px(112.)).flex_none().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(name))
            .child(div().flex().gap(px(6.)).children(tiles))
    }

    fn look_rows(&self, cx: &mut Context<Self>) -> Div {
        let wall = self.previews.get(&self.wallpaper).cloned();
        let ground = move || {
            div().relative().w(px(48.)).h(px(28.)).overflow_hidden().rounded(crate::look::round(5.)).bg(rgb(0x5b6f93)).when_some(wall.clone(), |d, p| d.child(gpui::img(p).absolute().top_0().left_0().size_full().object_fit(gpui::ObjectFit::Cover)))
        };
        let looks = [("light", "Light"), ("dark", "Dark"), ("auto", "Auto")].map(|(id, name)| {
            let (paper, ink) = match id {
                "light" => (0xffffffu32, 0x45577au32),
                "dark" => (0x27272a, 0xc9d2e3),
                _ => (0xffffff, 0x45577a),
            };
            let picture = ground().child(div().absolute().left(px(6.)).top(px(5.)).w(px(36.)).h(px(18.)).rounded(crate::look::round(3.)).bg(rgb(paper)).p(px(4.)).child(div().h(px(3.)).w(px(20.)).rounded(crate::look::round(2.)).bg(rgb(ink))))
                .when(id == "auto", |d| d.child(div().absolute().left(px(24.)).top(px(5.)).w(px(18.)).h(px(18.)).rounded_r(crate::look::round(3.)).bg(rgb(0x27272a))));
            let on = self.look == id;
            mini(("look", id), picture, name, on).relative().child(crate::look::placed(match id { "light" => "welcome-light", "dark" => "welcome-dark", _ => "welcome-auto" })).stop(cx).on_click(cx.listener(move |this, _, window, cx| this.set_look(id, window, cx))).into_any_element()
        });
        let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
        let dots = crate::themes::ACCENTS.iter().map(|(id, name, light, on_dark)| {
            let id = *id;
            let on = self.accent == id;
            div()
                .id(ElementId::Name(format!("accent-{id}").into()))
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .press()
                .border_2()
                .border_color(if on { rgb(color::text()) } else { gpui::rgba(0) })
                .role(gpui::Role::RadioButton)
                .aria_label(format!("Accent colour: {name}"))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .child(div().size(px(20.)).rounded_full().bg(rgb(if dark { *on_dark } else { *light })))
                .stop(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.set_accent(id, cx)))
                .into_any_element()
        });
        let strip = |frost: f32, rim: f32| {
            ground().child(
                div()
                    .absolute()
                    .left(px(6.))
                    .right(px(6.))
                    .top(px(7.))
                    .h(px(14.))
                    .rounded(crate::look::round(5.))
                    .bg(gpui::Rgba { a: frost, ..rgb(color::panel()) })
                    .border_1()
                    .border_color(gpui::Rgba { a: rim, ..rgb(0xffffff) }),
            )
        };
        let frosted = LEVELS.iter().map(|(id, name)| {
            let id = *id;
            let on = self.glass == id;
            mini(("glass", id), strip(frost_of(id), 0.), name, on).stop(cx).on_click(cx.listener(move |this, _, _, cx| this.set_glass(id, cx))).into_any_element()
        });
        let lens = LEVELS.iter().map(|(id, name)| {
            let id = *id;
            let on = self.lens == id;
            mini(("lens", id), strip(frost_of(self.glass).min(0.75), rim_of(id)), name, on).stop(cx).on_click(cx.listener(move |this, _, _, cx| this.set_lens(id, cx))).into_any_element()
        });
        let sizes = TEXT_SIZES.iter().map(|(id, name)| {
            let id = *id;
            let on = self.text_size == id;
            let picture = div().w(px(48.)).h(px(28.)).rounded(crate::look::round(5.)).bg(rgb(color::soft())).flex().items_center().justify_center().child(div().text_size(px(text_px(id) + 3.)).font_weight(FontWeight::MEDIUM).child("Aa"));
            mini(("text", id), picture, name, on).stop(cx).on_click(cx.listener(move |this, _, _, cx| this.set_text_size(id, cx))).into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.look_row("Appearance", looks))
            .child(self.look_row("Accent colour", dots))
            .child(self.look_row("Frosted glass", frosted))
            .child(self.look_row("Glass", lens))
            .child(self.look_row("Text size", sizes))
    }

    /// Only the picked one animates.
    fn windows_picture(&self, cx: &mut Context<Self>) -> Div {
        let moves = art::moving(cx);
        let choices: [(&'static str, &'static str, &'static str); 3] = [("floating", "Floating", "Free, with a Dock"), ("tiling", "Tiling", "Side by side"), ("scrolling", "Scrolling", "A row that scrolls")];
        let tiles = choices.into_iter().map(|(mode, name, about)| {
            let on = self.mode == mode;
            let picture = div().child(art::windows(mode, moves && on));
            pick_tile(("mode", mode), picture, name, Some(about), on)
                // Named so tests/vm-quick.sh can click it.
                .relative()
                .child(crate::look::placed(match mode { "floating" => "welcome-floating", "tiling" => "welcome-tiling", _ => "welcome-scrolling" }))
                .stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                this.set_mode(mode, cx);
                cx.notify();
            }))
        });
        picture_ground().gap(px(12.)).children(tiles)
    }

    fn workspaces_picture(&self, cx: &mut Context<Self>) -> Div {
        let going = if self.mode == "floating" { Going::Sideways } else { Going::UpAndDown };
        let fingers = self.workspace_fingers();
        let way = self.way;
        let (next, before) = self.workspace_keys();
        let moves = art::moving(cx);
        let id = ("workspaces", way as usize);
        picture_ground().child(art::looped(id, art::WORKSPACES, moves, 0.26, move |t| {
            let device: AnyElement = match way {
                Way::Trackpad => art::trackpad(going, fingers.unwrap_or(4), t).into_any_element(),
                Way::Mouse => art::mouse(t).into_any_element(),
                Way::Keyboard => art::keys(&next, &before, t).into_any_element(),
            };
            div().flex().items_center().gap(px(44.)).child(art::workspaces_screen(going, t)).child(div().w(px(200.)).flex().justify_center().child(device))
        }))
    }

    /// Four when three-finger drag is on; None when off.
    fn workspace_fingers(&self) -> Option<u8> {
        self.swipes.workspaces_in(self.mode == "floating")
    }

    fn workspace_keys(&self) -> (Vec<String>, Vec<String>) {
        let caps = |keys: &[&str]| keys.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        if self.mac && self.mode == "floating" {
            (caps(&["Ctrl", "→"]), caps(&["Ctrl", "←"]))
        } else {
            (caps(&["Super", "Page Down"]), caps(&["Super", "Page Up"]))
        }
    }

    fn workspace_rows(&self) -> Vec<(&'static str, String)> {
        let count = |n: u8| if n == 3 { "three" } else { "four" };
        let floating = self.mode == "floating";
        let overview = crate::shortcuts::ALL.iter().find(|s| s.key == "overview").map(|s| crate::shortcuts::said(s.usual(self.mac))).unwrap_or_default();
        match self.way {
            Way::Trackpad => {
                let switch = match self.workspace_fingers() {
                    Some(n) if floating => format!("Swipe left or right with {} fingers", count(n)),
                    Some(n) => format!("Swipe up or down with {} fingers", count(n)),
                    None => "Off in Trackpad settings".to_string(),
                };
                let mut rows = vec![("Switch workspaces", switch)];
                // Tiling/Scrolling: no swipe-up count, it would collide with workspace swipes.
                let up = self.swipes.overview_in(floating);
                if let [n] = up[..] {
                    rows.push(("All Windows", format!("Swipe up with {} fingers", count(n))));
                } else if let [a, b] = up[..] {
                    rows.push(("All Windows", format!("Swipe up with {} or {} fingers", count(a), count(b))));
                } else if self.swipes.overview.is_some() {
                    rows.push(("All Windows", format!("Press {overview}")));
                }
                rows
            }
            Way::Mouse => vec![("Switch workspaces", "Hold Super and scroll".to_string()), ("All Windows", format!("Press {overview}, then click a workspace"))],
            Way::Keyboard => {
                let (next, before) = self.workspace_keys();
                let number = if self.mac { "Super+Ctrl+1, 2, 3…" } else { "Super+1, 2, 3…" };
                vec![("Next or previous", format!("{} or {}", next.join("+"), before.last().cloned().unwrap_or_default())), ("Go to a workspace", number.to_string()), ("All Windows", overview)]
            }
        }
    }

    fn wallpaper_picture(&self, cx: &mut Context<Self>) -> Div {
        let tiles = self.walls.iter().take(12).map(|wall| {
            let on = *wall == self.wallpaper;
            let name = crate::namios::pages::preferences::wall_name(wall);
            let value = wall.clone();
            let picture = self.previews.get(wall).cloned();
            div()
                .id(ElementId::Name(format!("wall-{wall}").into()))
                .p(px(3.))
                .rounded(crate::look::round(crate::look::shape::ROW + 3.))
                .border_2()
                .border_color(if on { rgb(color::accent()) } else { gpui::rgba(0) })
                .cursor_pointer()
                .press()
                .role(gpui::Role::RadioButton)
                .aria_label(format!("Wallpaper: {name}"))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .child(div().w(px(92.)).h(px(56.)).overflow_hidden().rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push()).when_some(picture, |d, p| d.child(gpui::img(p).size_full().object_fit(gpui::ObjectFit::Cover))))
                .stop(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.set_wallpaper(value.clone(), cx)))
        });
        picture_ground().child(div().w(px(640.)).flex().flex_wrap().justify_center().gap(px(4.)).children(tiles))
    }

    fn dock_picture(&self, cx: &mut Context<Self>) -> Div {
        let (on, position, hide) = (self.dock_on, self.dock_position.clone(), self.dock_hide);
        let moves = art::moving(cx) && on && hide;
        picture_ground().child(art::looped(("dock", on as usize * 4 + hide as usize * 2 + (position == "left") as usize), 4200, moves, 0., move |t| art::dock_screen(on, &position, hide, t)))
    }

    fn picture(&self, page: Page, cx: &mut Context<Self>) -> AnyElement {
        match page {
            Page::Hello => picture_ground().child(art::hello(84., art::moving(cx))).into_any_element(),
            Page::Windows => self.windows_picture(cx).into_any_element(),
            Page::Keys => self.keys_picture().into_any_element(),
            Page::Workspaces => self.workspaces_picture(cx).into_any_element(),
            Page::Appearance => self.look_picture().into_any_element(),
            Page::Wallpaper => self.wallpaper_picture(cx).into_any_element(),
            Page::Dock => self.dock_picture(cx).into_any_element(),
            Page::WindowKeys => self.window_keys_picture(cx).into_any_element(),
            Page::TryKeys => self.try_picture().into_any_element(),
            Page::Files | Page::Undo | Page::Anywhere => self.how_picture(page).into_any_element(),
            Page::Finish => {
                let open_page = |page: &'static str| move |_: &gpui::ClickEvent, _: &mut Window, _: &mut gpui::App| open_with(&["--page", page]);
                let tiles = vec![
                    tile("start-settings", "settings", "Settings", "Everything set up here".into()).stop(cx).on_click(|_, _, _| open("")),
                    tile("start-how", "info", "How namiOS Works", "Your setup is a file".into()).stop(cx).on_click(|_, _, _| open_with(&["--welcome", "--how"])),
                    tile("start-apps", "bag", "Apps", apps_said(crate::nami::catalog_count())).stop(cx).on_click(|_, _, _| open("--apps")),
                    tile("start-search", "search", "Search", "Super+Space finds anything".into()).stop(cx).on_click(|_, _, _| {
                        let _ = std::process::Command::new("nami-desktop").arg("launcher").spawn();
                    }),
                    tile("start-backups", "backups", "Backups", "Every hour, to a disk".into()).stop(cx).on_click(open_page("backups")),
                ];
                let tiles = tiles.into_iter().chain(has_network().then(|| tile("start-phone", "phone", "Your Phone", "Notifications and files".into()).stop(cx).on_click(open_page("phone")))).collect::<Vec<_>>();
                picture_ground().child(div().w(px(640.)).flex().flex_wrap().justify_center().gap(px(10.)).children(tiles)).into_any_element()
            }
            Page::Install => picture_ground()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(26.))
                        .child(div().w(px(44.)).h(px(84.)).rounded(crate::look::round(crate::look::shape::ROW)).border_2().border_color(rgb(color::text())).flex().justify_center().pt(px(10.)).child(div().w(px(20.)).h(px(10.)).rounded(crate::look::round(2.)).bg(rgb(color::text()))))
                        .child(div().text_size(px(26.)).text_color(rgb(color::muted())).child("→"))
                        .child(div().flex().flex_col().items_center().child(div().w(px(170.)).h(px(110.)).rounded(crate::look::round(crate::look::shape::ROW)).border_2().border_color(rgb(color::text())).flex().items_center().justify_center().child(mark(40.))).child(div().w(px(200.)).h(px(10.)).rounded(crate::look::round(4.)).bg(rgb(color::text())))),
                )
                .into_any_element(),
        }
    }

    fn how_picture(&self, page: Page) -> Div {
        let ground = picture_ground();
        match page {
            Page::Files => {
                let look = if self.look == "auto" { "auto" } else if self.look == "light" { "light" } else { "dark" };
                let file = file_card(
                    "user.nami",
                    vec![file_line(0, "packages", "", false), file_line(1, "- firefox", "", true), file_line(0, "namios", "", false), file_line(1, "appearance", "", false), file_line(2, "look", look, true)],
                );
                let added = div().px(px(8.)).h(px(22.)).flex().items_center().gap(px(4.)).rounded_full().bg(rgb(color::soft())).text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(crate::icons::glyph("check", 12., color::muted())).child("Added");
                // Aligned with lines 2 and 5.
                let controls = div()
                    .relative()
                    .w(px(250.))
                    .h(px(150.))
                    .child(div().absolute().top(px(30. + 6. + 22. - 9.)).left_0().flex().items_center().child(control("Firefox", added)).child(writes()))
                    .child(div().absolute().top(px(30. + 6. + 4. * 22. - 9.)).left_0().flex().items_center().child(control("Appearance", look_segments(if look == "auto" { "" } else { look }))).child(writes()));
                ground.child(div().flex().items_start().child(controls).child(file))
            }
            Page::Undo => ground.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(40.))
                    .child(div().flex().flex_col().w(px(260.)).child(step("Now", "Added GIMP", true, false)).child(step("Yesterday", "Turned on Dark appearance", false, false)).child(step("Monday", "Updated namiOS", false, true)))
                    .child(
                        div()
                            .w(px(190.))
                            .flex()
                            .flex_col()
                            .rounded(crate::look::round(crate::look::shape::CONTROL))
                            .border_1()
                            .border_color(rgb(color::field_line()))
                            .bg(rgb(color::panel()))
                            .overflow_hidden()
                            .child(div().h(px(28.)).px(px(12.)).flex().items_center().text_size(px(text::CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child("As the computer starts"))
                            .children([("namiOS, newest", true), ("namiOS, the one before", false), ("namiOS, earlier", false)].map(|(name, on)| {
                                div().h(px(28.)).px(px(12.)).flex().items_center().gap(px(8.)).border_t_1().border_color(rgb(color::line())).text_size(px(text::META)).when(on, |d| d.bg(rgb(color::soft())).font_weight(FontWeight::MEDIUM)).child(name)
                            })),
                    ),
            ),
            _ => ground.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.))
                    .child(computer(150.))
                    .child(div().flex().items_center().gap(px(8.)).child(div().w(px(26.)).h(px(1.)).bg(rgb(color::field_line()))).child(div().size(px(46.)).flex().items_center().justify_center().rounded(crate::look::round(10.)).border_1().border_color(rgb(color::field_line())).bg(rgb(color::panel())).shadow(crate::look::soft_shadow()).child(crate::icons::glyph("file", 22., color::text()))).child(div().w(px(26.)).h(px(1.)).bg(rgb(color::field_line()))))
                    .child(computer(150.)),
            ),
        }
    }

    fn words(&self, page: Page, cx: &mut Context<Self>) -> Div {
        let col = div().flex().flex_col().items_center().gap(px(10.));
        let n = self.pages().iter().filter(|p| p.how()).position(|p| *p == page).map(|i| i + 1);
        let col = match n {
            Some(n) => col.child(eyebrow(n)),
            None => col,
        };
        match page {
            Page::Hello => {
                let stick = if live() { "Running without installing. Nothing here is kept unless you install namiOS." } else { "Running from a USB drive. Changes are saved on the drive." };
                col.child(title("Welcome to namiOS"))
                    .child(line("Set up how it works and looks. It takes a minute."))
                    .when(self.from_stick, |d| d.child(div().mt(px(6.)).px(px(10.)).py(px(4.)).rounded(crate::look::round(6.)).bg(rgb(color::soft())).text_size(px(text::META)).text_color(rgb(color::muted())).child(stick)))
            }
            Page::Windows => col.child(title("Window Layout")).child(line(format!("Choose how windows open and move. You can switch anytime with {}.", if self.mac { "Super+Alt+W" } else { "Super+Shift+T" }))),
            Page::Keys => {
                let way = |id: &'static str, name: &'static str, about: &'static str, on: bool| {
                    div()
                        .id(id)
                        .w(px(280.))
                        .h(px(76.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(crate::look::round(crate::look::shape::CONTROL))
                        .border(px(if on { 2. } else { 1. }))
                        .border_color(rgb(if on { color::accent() } else { color::field_line() }))
                        .bg(rgb(color::panel()))
                        .cursor_pointer()
                        .press_row()
                        .role(gpui::Role::RadioButton)
                        .aria_label(format!("Keys: {name}"))
                        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                        .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_size(px(text::META)).line_height(px(17.)).text_color(rgb(color::muted())).child(about))
                };
                let swap = div()
                    .id("swap")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .press()
                    .role(gpui::Role::CheckBox)
                    .aria_label("Swap Alt and Super")
                    .aria_toggled(if self.swap { gpui::Toggled::True } else { gpui::Toggled::False })
                    .text_size(px(text::CALLOUT))
                    .child(div().size(px(16.)).flex().items_center().justify_center().rounded(crate::look::round(4.)).border_1().border_color(rgb(color::field_line())).when(self.swap, |d| d.bg(rgb(color::accent_fill())).border_color(rgb(color::accent_fill())).child(crate::icons::glyph("check", 12., color::on_accent()))))
                    .child("Swap Alt and Super, if Alt is next to the space bar")
                    .stop(cx)
                    .on_click(cx.listener(|this, _, _, cx| this.swap_keys(cx)));
                col.child(title("Your Keyboard"))
                    .child(line("Choose how keyboard shortcuts work."))
                    .child(
                        div()
                            .mt(px(4.))
                            .flex()
                            .gap(px(12.))
                            .child(way("keys-mac", "Mac Keys", "Super+C copies. Super+Q quits.", self.mac).stop(cx).on_click(cx.listener(|this, _, _, cx| this.pick_keys(true, cx))))
                            .child(way("keys-linux", "Linux Keys", "Ctrl+C copies. Super controls the desktop.", !self.mac).stop(cx).on_click(cx.listener(|this, _, _, cx| this.pick_keys(false, cx)))),
                    )
                    .child(div().mt(px(4.)).child(swap))
            }
            Page::Workspaces => {
                let ways = crate::look::segments().children([(Way::Trackpad, "Trackpad", "trackpad"), (Way::Mouse, "Mouse", "mouse"), (Way::Keyboard, "Keyboard", "keyboard")].map(|(way, name, id)| {
                    let on = self.way == way;
                    crate::look::segment(ElementId::Name(format!("way-{id}").into()), name, on)
                        .role(gpui::Role::RadioButton)
                        .aria_label(format!("Show how with a {}", name.to_lowercase()))
                        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                        .stop(cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.way = way;
                            cx.notify();
                        }))
                }));
                let rows = self.workspace_rows();
                let n = rows.len();
                let rows = rows.into_iter().enumerate().map(|(i, (what, how))| {
                    div()
                        .h(px(30.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .when(i + 1 < n, |d| d.border_b_1().border_color(rgb(color::line())))
                        .text_size(px(text::CALLOUT))
                        .child(div().text_color(rgb(color::muted())).child(what))
                        .child(div().font_weight(FontWeight::MEDIUM).child(how))
                });
                col.child(title("Workspaces"))
                    .child(line("Keep different tasks on their own screens."))
                    .child(div().mt(px(2.)).child(ways))
                    .child(div().w(px(440.)).flex().flex_col().rounded(crate::look::round(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::line())).bg(rgb(color::panel())).children(rows))
            }
            Page::Appearance => col.child(title("Appearance")).child(div().mt(px(2.)).child(self.look_rows(cx))),
            Page::Wallpaper => col.child(title("Wallpaper")).child(line("Choose a picture for your desktop.")),
            Page::Dock => {
                let on = self.dock_on;
                let row = |last: bool| div().h(px(40.)).px(px(12.)).flex().items_center().justify_between().gap(px(16.)).when(!last, |d| d.border_b_1().border_color(rgb(color::line()))).text_size(px(text::CALLOUT));
                let switch = |id: &'static str, label: &'static str, value: bool| div().id(id).cursor_pointer().role(gpui::Role::Switch).aria_label(label).aria_toggled(if value { gpui::Toggled::True } else { gpui::Toggled::False }).child(crate::ui::switch_look(id, value));
                let positions = crate::look::segments().children([("left", "Left"), ("bottom", "Bottom"), ("right", "Right")].map(|(id, name)| {
                    let picked = self.dock_position == id;
                    crate::look::segment(ElementId::Name(format!("dock-{id}").into()), name, picked)
                        .role(gpui::Role::RadioButton)
                        .aria_label(format!("Dock position: {name}"))
                        .aria_toggled(if picked { gpui::Toggled::True } else { gpui::Toggled::False })
                        .stop(cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_dock(None, Some(id), None, cx)))
                }));
                let card = div()
                    .w(px(400.))
                    .flex()
                    .flex_col()
                    .rounded(crate::look::round(crate::look::shape::CONTROL))
                    .border_1()
                    .border_color(rgb(color::line()))
                    .bg(rgb(color::panel()))
                    .child(row(false).child("Show Dock").child(switch("dock-on", "Show Dock", on).stop(cx).on_click(cx.listener(move |this, _, _, cx| this.set_dock(Some(!on), None, None, cx)))))
                    .child(row(false).when(!on, |d| d.opacity(0.45)).child("Position on screen").child(positions))
                    .child(row(true).when(!on, |d| d.opacity(0.45)).child("Hide automatically").child(switch("dock-hide", "Hide the Dock automatically", self.dock_hide).stop(cx).on_click(cx.listener(|this, _, _, cx| {
                        let hide = !this.dock_hide;
                        this.set_dock(None, None, Some(hide), cx)
                    }))));
                col.child(title("Dock")).child(line("Keep your apps one click away.")).child(div().mt(px(2.)).child(card))
            }
            Page::WindowKeys => {
                let done = !self.lessons.is_empty() && self.lessons.iter().all(|t| self.learned.contains(&t.lesson));
                let way = if self.mode == "tiling" { "Tiling" } else { "Scrolling" };
                col.child(title("Window Keys"))
                    .child(line(if done { "You've tried them all. All window keys are in Settings › Keyboard & Mouse › Shortcuts.".to_string() } else { format!("Arrange windows in {way} with the keyboard. Press each key to try it.") }))
                    .child(aside(self.window_keys_said()))
            }
            Page::TryKeys => {
                let done = !self.try_rows.is_empty() && self.try_rows.iter().all(|r| self.ticked.contains(&r.what));
                col.child(title("Try the Keys")).child(line(if done { "You've tried them all." } else { "Press each shortcut to try it." })).child(aside(self.try_said()))
            }
            Page::Files => col
                .child(title("Your Setup Is a File"))
                .child(line("Your apps and settings are written in a plain text file, and the computer's in another. When you add an app or change a setting, namiOS writes it there for you."))
                .child(aside("Yours is ~/.config/nami/user.nami. The computer's is /etc/nami/system.nami.")),
            Page::Undo => col
                .child(title("Nothing Breaks for Good"))
                .child(line("Every change is kept in History, so you can go back. Updates arrive as a whole new version next to the one you have. If it doesn't start, the one before starts instead."))
                .child(div().mt(px(2.)).child(button("open-history", "Open History", false, true).stop(cx).on_click(|_, _, _| open_with(&["--page", "history"]))))
                .child(aside("To start an earlier version yourself, hold Space as the computer starts.")),
            Page::Anywhere => col
                .child(title("Take Your Setup Anywhere"))
                .child(line("Because your setup is a file, another computer can be set up the same way: copy the file to it. Your documents are kept apart. Keep them safe with Backups."))
                .child(aside("You can read this again in Settings › General › About.")),
            Page::Finish => col.child(title("You're All Set")).child(line("Change any of this in Settings. Welcome is there too, in General › About.")),
            Page::Install => col
                .child(title("Try It or Install It"))
                .child(line("Keep trying namiOS, or install it alongside Windows or on the whole disk. Nothing on this PC changes until you install."))
                .child(aside("What you chose here comes with it."))
                .child(div().mt(px(6.)).child(button("install", "Install namiOS…", true, true).relative().child(crate::look::placed("welcome-install")).stop(cx).on_click(cx.listener(|this, _, window, _| {
                    open("--install-namios");
                    this.close(window);
                })))),
        }
    }
}

/// Fixed when the window opens; solid when Frosted glass is Off, Reduce transparency or high contrast.
pub fn glass() -> bool {
    static GLASS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GLASS.get_or_init(|| {
        crate::look::set_glass(crate::glass_of(&crate::own_file()));
        crate::look::vibrant()
    })
}

const PICTURE: f32 = 248.;
const APPEARANCE_PICTURE: f32 = 136.;

/// (value, Settings label).
const LEVELS: &[(&str, &str)] = &[("off", "Off"), ("subtle", "Subtle"), ("medium", "Medium"), ("strong", "Strong")];
const TEXT_SIZES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large"), ("larger", "Larger")];

fn word_of(said: Option<&str>, words: &'static [(&'static str, &'static str)], usual: &'static str) -> &'static str {
    words.iter().map(|(w, _)| *w).find(|w| Some(*w) == said).unwrap_or(usual)
}

fn frost_of(glass: &str) -> f32 {
    match glass {
        "subtle" => 0.8,
        "medium" => 0.62,
        "strong" => 0.46,
        _ => 1.,
    }
}

fn rim_of(lens: &str) -> f32 {
    match lens {
        "subtle" => 0.45,
        "medium" => 0.7,
        "strong" => 0.95,
        _ => 0.,
    }
}

fn text_px(size: &str) -> f32 {
    match size {
        "small" => 10.,
        "large" => 13.,
        "larger" => 15.,
        _ => 11.5,
    }
}

fn mini(id: (&'static str, &'static str), picture: Div, name: &'static str, on: bool) -> gpui::Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(format!("{}-{}", id.0, id.1).into()))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(3.))
        .cursor_pointer()
        .press()
        .role(gpui::Role::RadioButton)
        .aria_label(format!("{}: {name}", match id.0 {
            "look" => "Appearance",
            "glass" => "Frosted glass",
            "lens" => "Glass",
            _ => "Text size",
        }))
        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
        .child(div().p(px(2.)).rounded(crate::look::round(7.)).border_2().border_color(if on { rgb(color::accent()) } else { gpui::rgba(0) }).child(picture))
        .child(div().text_size(px(text::CAPTION)).when(on, |d| d.font_weight(FontWeight::SEMIBOLD)).text_color(rgb(if on { color::text() } else { color::muted() })).child(name))
}

fn picture_ground() -> Div {
    div().h(px(PICTURE)).flex_none().flex().items_center().justify_center().overflow_hidden()
}

fn pick_tile(id: (&'static str, &'static str), picture: Div, name: &'static str, about: Option<&'static str>, on: bool) -> gpui::Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(format!("{}-{}", id.0, id.1).into()))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .p(px(8.))
        .rounded(crate::look::round(crate::look::shape::CARD))
        .cursor_pointer()
        .press_row()
        .border_2()
        .border_color(if on { rgb(color::accent()) } else { gpui::rgba(0) })
        .hover(|s| s.bg(color::hover_pill()))
        .role(gpui::Role::RadioButton)
        .aria_label(match about {
            Some(about) => format!("{name}: {about}"),
            None => name.to_string(),
        })
        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
        .child(picture)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(div().text_size(px(text::CALLOUT)).font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).child(name))
                .when_some(about, |d, about| d.child(div().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(about))),
        )
}

/// `""` opens Settings.
pub fn open(arg: &str) {
    open_with(&[arg]);
}

pub fn open_with(args: &[&str]) {
    let Ok(me) = std::env::current_exe() else { return };
    let args: Vec<&str> = args.iter().copied().filter(|a| !a.is_empty()).collect();
    // Started by a unit (the ISO's namios-install.service), a child dies with the welcome's
    // unit: a scope of its own outlives it.
    if std::env::var_os("INVOCATION_ID").is_some() {
        let scoped = std::process::Command::new("systemd-run").args(["--user", "--scope", "--collect", "--quiet", "--"]).arg(&me).args(&args).spawn();
        if scoped.is_ok() {
            return;
        }
    }
    let _ = std::process::Command::new(me).args(&args).spawn();
}

/// Stroke 0.42 * sqrt(size), as in the bar, wallpaper and boot screen.
fn mark(size: f32) -> Div {
    let line = (0.42 * size.sqrt()).max(1.);
    div()
        .size(px(size))
        .rounded(px(size * 0.28))
        .border(px(line))
        .border_color(rgb(color::text()))
        .flex()
        .items_end()
        .justify_end()
        .p(px(size * 0.2375 - line))
        .child(div().size(px(size * 0.3125)).rounded(px(size * 0.0875)).bg(rgb(color::text())))
}

fn arrive(id: impl Into<ElementId>, dir: f32, delay: u64, el: Div) -> AnyElement {
    use crate::motion;
    let wait = delay as f32 / (delay + motion::SLIDE) as f32;
    // Reduce motion: fade only.
    let dir = if motion::reduced() { 0. } else { dir };
    let ease = motion::ease_out();
    el.relative()
        .with_animation(id, Animation::new(motion::ms(delay + motion::SLIDE)).with_easing(move |t| ease(((t - wait) / (1. - wait)).clamp(0., 1.))), move |el, t| el.opacity(t).left(px(24. * dir * (1. - t))))
        .into_any_element()
}

fn file_line(indent: usize, key: &str, value: &str, lit: bool) -> Div {
    let item = key.starts_with("- ");
    div()
        .h(px(22.))
        .pl(px(12. + 14. * indent as f32))
        .pr(px(12.))
        .flex()
        .items_center()
        .font_family("Geist Mono")
        .text_size(px(text::META))
        .when(lit, |d| d.bg(color::accent_wash()))
        .child(div().text_color(rgb(if item { color::text() } else { color::code_inner_key() })).child(if item || value.is_empty() && key.is_empty() { key.to_string() } else { format!("{key}:") }))
        .when(!value.is_empty(), |d| d.child(div().ml(px(6.)).text_color(rgb(color::code_string())).child(value.to_string())))
}

fn file_card(name: &str, lines: Vec<Div>) -> Div {
    div()
        .w(px(232.))
        .flex_none()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(crate::look::round(crate::look::shape::CONTROL))
        .border_1()
        .border_color(rgb(color::field_line()))
        .bg(rgb(color::panel()))
        .shadow(crate::look::soft_shadow())
        .child(
            div()
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(7.))
                .border_b_1()
                .border_color(rgb(color::line()))
                .child(crate::icons::glyph("file", 14., color::muted()))
                .child(div().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).child(name.to_string())),
        )
        .child(div().py(px(6.)).flex().flex_col().children(lines))
}

fn control(name: &str, value: Div) -> Div {
    div()
        .w(px(206.))
        .h(px(40.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(crate::look::round(crate::look::shape::CONTROL))
        .border_1()
        .border_color(rgb(color::field_line()))
        .bg(rgb(color::panel()))
        .shadow(crate::look::soft_shadow())
        .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(name.to_string()))
        .child(value)
}

fn look_segments(look: &str) -> Div {
    div().flex().p(px(2.)).gap(px(2.)).rounded_full().bg(rgb(color::soft())).children([("light", "Light"), ("dark", "Dark")].map(|(id, name)| {
        let on = look == id;
        div().px(px(8.)).h(px(20.)).flex().items_center().rounded_full().text_size(px(text::CAPTION)).when(on, |d| d.bg(rgb(color::panel())).shadow(crate::look::knob_shadow()).font_weight(FontWeight::SEMIBOLD)).when(!on, |d| d.text_color(rgb(color::muted()))).child(name)
    }))
}

fn writes() -> Div {
    div().w(px(44.)).flex().items_center().child(div().flex_1().h(px(1.)).bg(rgb(color::field_line()))).child(crate::icons::glyph("chevron", 12., color::faint()))
}

fn step(when: &str, what: &str, now: bool, last: bool) -> Div {
    div()
        .flex()
        .gap(px(14.))
        .child(
            div()
                .w(px(14.))
                .flex()
                .flex_col()
                .items_center()
                .child(div().mt(px(4.)).size(px(12.)).rounded_full().border_2().border_color(rgb(color::text())).when(now, |d| d.bg(rgb(color::text()))))
                .when(!last, |d| d.child(div().w(px(2.)).h(px(30.)).bg(rgb(color::field_line())))),
        )
        .child(div().flex().flex_col().child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(what.to_string())).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(when.to_string())))
        .when(!now, |d| d.child(div().ml_auto().px(px(8.)).h(px(22.)).flex().items_center().rounded(crate::look::round(crate::look::shape::SMALL)).border_1().border_color(rgb(color::line())).bg(rgb(color::panel())).text_size(px(text::CAPTION)).child("Go Back")))
}

fn computer(size: f32) -> Div {
    let w = size;
    let h = size * 0.64;
    div()
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .w(px(w))
                .h(px(h))
                .p(px(4.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .border_2()
                .border_color(rgb(color::text()))
                .child(
                    div()
                        .size_full()
                        .relative()
                        .rounded(crate::look::round(3.))
                        .overflow_hidden()
                        .bg(rgb(0x45577a))
                        .child(div().absolute().top_0().left_0().right_0().h(px(5.)).bg(gpui::rgba(0xffffff66)))
                        .child(div().absolute().left(px(w * 0.18)).top(px(h * 0.22)).w(px(w * 0.42)).h(px(h * 0.42)).rounded(crate::look::round(2.)).bg(rgb(0xffffff)))
                        .child(div().absolute().bottom(px(3.)).left(px(w * 0.3)).right(px(w * 0.3)).h(px(5.)).rounded(crate::look::round(2.)).bg(gpui::rgba(0xffffff80))),
                ),
        )
        .child(div().w(px(w * 0.3)).h(px(5.)).rounded_b(crate::look::round(2.)).bg(rgb(color::text())))
}

fn tile(id: &'static str, icon: &'static str, name: &'static str, about: String) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .w(px(196.))
        .h(px(76.))
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .rounded(crate::look::round(crate::look::shape::CARD))
        .border_1()
        .border_color(rgb(color::line()))
        .bg(rgb(color::panel()))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.bg(color::hover_pill()))
        .role(gpui::Role::Button)
        .aria_label(format!("{name}: {about}"))
        .child(div().flex().items_center().gap(px(8.)).child(crate::icons::glyph(icon, 17., color::text())).child(div().flex_1().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(name)))
        .child(div().text_size(px(text::META)).line_height(px(16.)).text_color(rgb(color::muted())).child(about))
}

const TICK: u64 = 180;

fn keycap(name: String, lit: bool) -> Div {
    div()
        .min_w(px(26.))
        .h(px(22.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::look::round(5.))
        .border_1()
        .border_b(px(2.))
        .border_color(rgb(color::field_line()))
        .bg(rgb(color::panel()))
        .text_size(px(text::CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if lit { color::text() } else { color::muted() }))
        .child(name)
}

fn title(t: &str) -> Div {
    div().type_size(text::DIALOG).font_weight(FontWeight::SEMIBOLD).text_center().child(t.to_string())
}

fn line(t: impl Into<SharedString>) -> Div {
    div().max_w(px(560.)).text_center().text_size(px(text::BODY)).line_height(px(21.)).text_color(rgb(color::muted())).child(t.into())
}

fn aside(t: impl Into<SharedString>) -> Div {
    div().max_w(px(560.)).text_center().text_size(px(text::META)).line_height(px(17.)).text_color(rgb(color::faint())).child(t.into())
}

/// No number without a real count.
fn apps_said(count: Option<u32>) -> String {
    match count.and_then(crate::nami::count_said) {
        Some(said) => format!("{said} apps and tools"),
        None => "Apps and command-line tools".into(),
    }
}

fn has_network() -> bool {
    std::fs::read_dir("/sys/class/net").into_iter().flatten().flatten().any(|e| {
        let name = e.file_name();
        name != "lo" && !e.path().join("bridge").exists() && !name.to_string_lossy().starts_with("virbr") && !name.to_string_lossy().starts_with("docker") && !name.to_string_lossy().starts_with("veth")
    })
}

/// For tests/vm-quick.sh and tests/iso.sh.
fn say_state(state: &str) {
    thread_local! { static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
    if LAST.with(|l| *l.borrow() == state) {
        return;
    }
    LAST.with(|l| *l.borrow_mut() = state.to_string());
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let _ = std::fs::write(std::path::Path::new(&dir).join("nami-welcome-state"), state);
    }
}

fn eyebrow(n: usize) -> Div {
    div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::faint())).child(format!("How namiOS Works · {n} of 3"))
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pages = self.pages();
        let page = pages[self.page.min(pages.len() - 1)];
        // Hold niri's shortcuts on Try the Keys and Window Keys so presses arrive here.
        let trying = page == Page::TryKeys;
        let learning = page == Page::WindowKeys;
        if (trying || learning) != self.holding {
            self.holding = trying || learning;
            window.hold_shortcuts(self.holding);
            if self.holding {
                self.try_rows = try_keys::rows(None, self.mac, self.mode == "floating");
                self.lessons = window_keys::lessons(None, self.mac, window_keys::Layout::of(self.mode));
                self.ask_keys(cx);
            } else if pages.iter().position(|p| *p == Page::TryKeys).is_some_and(|at| self.page > at) {
                mark_keys_tried();
            }
        }
        let tried = if trying { format!("try={}\ntried={}\n", self.try_rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>().join(" "), self.ticked.iter().map(|w| w.name().to_lowercase().replace(' ', "-")).collect::<Vec<_>>().join(" ")) } else { String::new() };
        let tried = if learning { format!("window-keys={}\nlearned={}\n", self.lessons.iter().map(|t| format!("{}:{}", t.lesson.word(), t.keys.join(","))).collect::<Vec<_>>().join(" "), self.learned.iter().map(|l| l.word()).collect::<Vec<_>>().join(" ")) } else { tried };
        say_state(&format!("page={}\nactive={}\nname={}\n{tried}", self.page, window.is_window_active(), page.word()));
        let last = self.page + 1 >= pages.len();
        let mut dots = div().flex().gap(px(6.));
        for i in 0..pages.len() {
            dots = dots.child(
                div()
                    .id(("dot", i))
                    .h(px(6.))
                    .rounded(crate::look::round(3.))
                    .cursor_pointer()
                    .press()
                    .on_click(cx.listener(move |this, _, window, cx| this.go(i, window, cx)))
                    .with_spring(("dot-size", i), crate::motion::spring(crate::motion::SNAP).to(if i == self.page { 1f32 } else { 0f32 }), |el, t| {
                        el.w(px(6. + 12. * t)).bg(crate::motion::mix(color::field_line(), color::text(), t))
                    }),
            );
        }
        let finish = pages.iter().position(|p| matches!(p, Page::Finish | Page::Install)).unwrap_or(pages.len());
        // Every page before Finish: skip_tour applies the layout if it isn't yet.
        let skippable = !last && self.page < finish;
        let skip = div()
            .id("skip")
            .w(px(160.))
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::muted()))
            .when(skippable, |d| {
                d.cursor_pointer()
                    .press()
                    .hover(|s| s.text_color(rgb(color::text())))
                    .child(if self.how { "Close" } else { "Skip Tour" })
                    .stop(cx)
                    .on_click(cx.listener(|this, _, window, cx| this.skip_tour(window, cx)))
            });
        let back = button("back", "Back", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| this.turn(-1, window, cx)));
        // On the ISO's Install page, Next is the secondary "Try namiOS".
        let label = match () {
            _ if page == Page::Install => "Try namiOS",
            _ if last && self.how => "Done",
            _ if last => "Get Started",
            _ if self.page == 0 => "Continue",
            _ => "Next",
        };
        let next = button("next", label, page != Page::Install, true).stop(cx).on_click(cx.listener(|this, _, window, cx| this.turn(1, window, cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(|_: &crate::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::FocusPrev, window, cx| window.focus_prev(cx))
            // Capture phase: Super+Tab must not move focus first.
            .capture_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                if !trying && !learning {
                    return;
                }
                // gpui drops Shift from symbol keys: read it from the window.
                let m = &e.keystroke.modifiers;
                let held = try_keys::Mods { super_: m.platform, ctrl: m.control, shift: m.shift || window.modifiers().shift, alt: m.alt };
                // By what the key has on this layout, or as gpui names it.
                #[cfg(target_os = "linux")]
                let own = gpui_linux::key_pressed().map(|k| crate::shortcuts::dead(&k.name).map_or(k.text, str::to_string)).filter(|k| !k.trim().is_empty());
                #[cfg(not(target_os = "linux"))]
                let own: Option<String> = None;
                let keys = [own.unwrap_or_default(), e.keystroke.key.clone()];
                if learning {
                    if let Some(lesson) = keys.iter().find_map(|k| window_keys::pressed(&this.lessons, k, held)) {
                        if !e.is_held {
                            this.learn(lesson, cx);
                        }
                        cx.stop_propagation();
                    } else if m.platform {
                        cx.stop_propagation();
                    }
                    return;
                }
                if let Some(what) = keys.iter().find_map(|k| try_keys::pressed(&this.try_rows, k, held, this.mac)) {
                    if !e.is_held {
                        this.tried(what, cx);
                    }
                    cx.stop_propagation();
                } else if m.platform {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                // Enter and Space belong to a focused control; arrows still turn pages.
                let on_page = this.focus.is_focused(window);
                let m = &e.keystroke.modifiers;
                let plain = !m.platform && !m.control && !m.alt;
                match e.keystroke.key.as_str() {
                    "enter" if on_page && plain => this.turn(1, window, cx),
                    "right" if plain => this.turn(1, window, cx),
                    "left" if plain => this.turn(-1, window, cx),
                    // Not on Try the Keys (Esc closes Search there), nor on key repeat.
                    "escape" if !trying && !e.is_held => this.close(window),
                    _ => {}
                }
            }))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(div().h(px(if page == Page::Appearance { APPEARANCE_PICTURE } else { PICTURE })).flex_none().relative().overflow_hidden().bg(crate::look::sidebar_fill(glass())).child(arrive(("welcome-picture", self.page), self.dir, 0, div().child(self.picture(page, cx)))))
            .child(div().flex_1().bg(rgb(color::panel())).flex().flex_col().items_center().px(px(40.)).pt(px(22.)).child(arrive(("welcome-words", self.page), self.dir, 40, self.words(page, cx))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(rgb(color::panel()))
                    .px(px(crate::look::shape::GUTTER))
                    .py(px(16.))
                    .child(skip)
                    .child(dots)
                    .child(div().w(px(220.)).flex().justify_end().gap(px(8.)).when(self.page > 0, |d| d.child(back)).child(next)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_isos_tour_has_every_page_and_ends_with_installing() {
        let iso = pages_of(false, false, true, false, false, true);
        assert_eq!(iso, [Page::Hello, Page::Windows, Page::Keys, Page::Workspaces, Page::Appearance, Page::Wallpaper, Page::Dock, Page::TryKeys, Page::Install]);
        // tests/iso.sh expects eight pages before Install.
        assert_eq!(iso.len(), 9);
        assert_eq!(iso.iter().map(|p| p.word()).collect::<Vec<_>>().last(), Some(&"install"));
    }

    #[test]
    fn window_keys_only_with_tiling_or_scrolling() {
        assert!(!pages_of(false, false, true, false, false, true).contains(&Page::WindowKeys));
        assert!(!pages_of(false, true, true, false, false, false).contains(&Page::WindowKeys));
        let picked = pages_of(false, false, true, true, false, true);
        assert_eq!(picked, [Page::Hello, Page::Windows, Page::Keys, Page::Workspaces, Page::WindowKeys, Page::Appearance, Page::Wallpaper, Page::Dock, Page::TryKeys, Page::Install]);
        assert_eq!(pages_of(false, true, true, true, true, false), [Page::Hello, Page::Windows, Page::Workspaces, Page::WindowKeys, Page::Wallpaper, Page::Dock, Page::Finish]);
        assert_eq!(Page::WindowKeys.word(), "window-keys");
        assert_eq!(window_keys::Layout::of("tiling"), window_keys::Layout::Tiling);
        assert_eq!(window_keys::Layout::of("scrolling"), window_keys::Layout::Scrolling);
    }

    #[test]
    fn add_apps_says_the_catalog_counted() {
        assert_eq!(apps_said(Some(146_202)), "146,202 apps and tools");
        assert_eq!(apps_said(Some(87_731)), "87,731 apps and tools");
        assert_eq!(apps_said(None), "Apps and command-line tools");
        assert_eq!(apps_said(Some(12)), "Apps and command-line tools");
    }

    #[test]
    fn the_looks_words_are_settings_own() {
        assert_eq!(word_of(Some("strong"), LEVELS, "off"), "strong");
        assert_eq!(word_of(Some("liquid"), LEVELS, "off"), "off");
        assert_eq!(word_of(None, TEXT_SIZES, "medium"), "medium");
        // Must match Settings' choices exactly.
        for (path, words) in [(&["namios", "appearance", "glass"][..], LEVELS), (&["namios", "appearance", "lens"][..], LEVELS), (&["namios", "appearance", "text-size"][..], TEXT_SIZES)] {
            let s = crate::settings_index::SETTINGS.iter().find(|s| s.path == path).unwrap();
            let crate::settings_index::Kind::Choice(theirs, _) = s.kind else { panic!("{path:?}") };
            assert_eq!(theirs, words, "{path:?}");
        }
    }

    #[test]
    fn the_isos_session_says_nothing_stays() {
        // The ISO's boot entry has `tray.live=LABEL=…`, never the bare flag.
        assert!(live_in("tray.system=/nami/os/system-1 tray.live=LABEL=NAMIOS_0_26_3 systemd.gpt_auto=0 quiet splash"));
        assert!(!live_in("tray.system=/nami/os/system-1 quiet splash"));
    }

    #[test]
    fn set_up_at_the_first_start_the_look_and_keys_arent_asked_again() {
        let after_setup = pages_of(false, true, true, false, false, false);
        assert_eq!(after_setup, [Page::Hello, Page::Windows, Page::Workspaces, Page::Wallpaper, Page::Dock, Page::TryKeys, Page::Finish]);
        assert!(!pages_of(false, true, true, false, true, false).contains(&Page::TryKeys));
        assert!(!pages_of(false, false, false, true, false, false).iter().any(|p| matches!(p, Page::Windows | Page::Workspaces | Page::WindowKeys)));
        assert_eq!(pages_of(true, false, true, true, false, true), [Page::Files, Page::Undo, Page::Anywhere]);
    }
}
