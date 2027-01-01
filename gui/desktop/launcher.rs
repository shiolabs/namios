//! The launcher (Super+Space, "Search"): apps, Settings, commands, windows, calculations,
//! files, web search and installable packages as you type, grouped in a fixed order with the
//! best match's group moved up. Late results fill room reserved below, so nothing above moves.
//! Actions menu: launcher_actions.rs; file preview: launcher_preview.rs.
//! NAMI_LAUNCHER_TIMES=1 logs timings.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use crate::look::Press;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div,
    img, rgb, rgba,
};
use crate::look::px;

use crate::apps::{self, Entry};
use crate::input::TextInput;
use crate::look::color;
use crate::look::text;
use crate::store::{self, Going, Package};
use crate::{calc, icons};

#[path = "launcher_preview.rs"]
mod preview;
#[path = "launcher_settings.rs"]
mod found_settings;
#[path = "launcher_actions.rs"]
mod actions;
use actions::{Act, Does, Facts};
#[path = "launcher_components.rs"]
mod components;

const WIDTH: f32 = 720.;
const HEIGHT: f32 = 600.;
/// Fixed so layout is known before drawing.
const ROW: f32 = 40.;
const HEADING: f32 = 30.;
const TILES: f32 = 84.;
const ANSWER: f32 = 140.;
const FIELD: f32 = 56.;
const FOOTER: f32 = 42.;
const RADIUS: f32 = crate::look::shape::CARD;
const ROW_RADIUS: f32 = crate::look::shape::ROW;
const LIST_TOP: f32 = 4.;
const LIST_SIDE: f32 = 8.;
const LIST_BOTTOM: f32 = 8.;
const LIST_BESIDE: f32 = 430.;
const PANE_LEAST: f32 = 360.;
const PREVIEW_PICTURE: f32 = 170.;
const PREVIEW_PIXELS: u32 = 560;
const MENU_WIDTH: f32 = 300.;
const MENU_ROW: f32 = 34.;
const ROOM: f32 = HEIGHT - FIELD - FOOTER - 2. - LIST_TOP - LIST_BOTTOM - 2.;
const FAVOURITES: usize = 6;
const RECENT_FILES: usize = 3;
const TO_INSTALL: usize = 5;
const TO_INSTALL_BESIDE: usize = 2;
/// Best local score at or above which installables collapse to one row.
const GOOD_FIT: u32 = 70;
const MOST_APPS: usize = 3;
const MOST_WINDOWS: usize = 3;
const MOST_SETTINGS: usize = 3;
const MOST_COMMANDS: usize = 3;
const MOST_FILES: usize = 4;
/// Reserved so files arrive later without moving anything.
const LEAST_FILES: usize = 2;
/// Only after closing by an outside click or Super+Space, not Escape or opening something.
const KEEP_TYPED: Duration = Duration::from_secs(30);

const PAGES: &[(&str, &str, &str, &str)] = &[
    ("Appearance", "contrast", "appearance", "wallpaper theme dark light accent colour color blur frosted glass liquid lens transparency night font"),
    ("Desktop", "blocks", "desktop", "components styles style design studio extensions"),
    ("Wi-Fi & Network", "wifi", "network", "wifi internet wireless ethernet vpn"),
    ("Bluetooth", "bluetooth", "bluetooth", "headphones pair"),
    ("Windows & Dock", "window", "dock", "scrolling tiling tile floating float magnify windows widgets hot corners"),
    ("Menu Bar", "menu-bar", "menubar", "clock weather battery"),
    ("Notifications", "bell", "notifications", "do not disturb quiet"),
    ("Sound", "volume", "sound", "audio speakers microphone"),
    ("Battery & Power", "battery", "power", "sleep battery lid screen off lock quiet hours processor energy"),
    ("Displays", "monitor", "displays", "screen resolution scale monitor rotate mirror arrange night"),
    ("Accessibility", "accessibility", "accessibility", "larger text contrast zoom pointer motion focus screen reader orca"),
    ("Keyboard & Mouse", "keyboard", "keyboard", "repeat layout language mouse trackpad touchpad scroll tap pointer"),
    ("Date & Time", "clock", "datetime", "time zone timezone clock 24-hour"),
    ("Storage", "disk", "storage", "disk space free full clean"),
    ("Shortcuts", "command", "shortcuts", "keys hotkeys clipboard screenshots"),
    ("Startup Apps", "startup", "startup", "login autostart"),
    ("Default Apps", "default-apps", "default-apps", "browser mail open with"),
    ("Printers", "printer", "printers", "print"),
    ("Privacy & Security", "privacy", "privacy", "security firewall password lock encryption camera microphone location permissions"),
    ("Sharing", "screen-share", "sharing", "screen sharing vnc remote receiving airdrop localsend"),
    ("Phone", "phone", "phone", "iphone android kde connect"),
    ("General", "settings", "general", "about computer name language overview"),
    ("Terminal", "terminal", "terminal", "shell bash zsh fish aliases variables"),
];

const ACTIONS_ALSO: &[(&str, usize)] = &[("lockscreen", 0), ("suspend", 1), ("signout", 2), ("reboot", 3), ("poweroff", 4), ("turnoff", 4)];

fn action_name(which: usize) -> &'static str {
    if which == 0 { "Lock Screen" } else { crate::power::ACTIONS[which].0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Toggle {
    Quiet,
    Dark,
    Wifi,
    Bluetooth,
    Trash,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Cmd {
    Clipboard,
    Layout,
    Screenshot,
}

const COMMANDS: &[(Cmd, &str, &str)] = &[
    (Cmd::Clipboard, "clipboard history", "clipboard copied copy paste pasted"),
    (Cmd::Layout, "window layout", "layout tiling tile floating float scrolling"),
    (Cmd::Screenshot, "take screenshot", "screenshot screenshots capture print snip"),
];

fn page_fit(page: &(&str, &str, &str, &str), query: &str) -> Option<u32> {
    let name = page.0.to_lowercase();
    let long = query.chars().count();
    let about = |test: &dyn Fn(&str) -> bool| page.3.split(' ').any(test);
    if name == query || name.split(' ').next() == Some(query) {
        Some(100)
    } else if long >= 2 && (name.starts_with(query) || about(&|w| w == query)) {
        Some(85)
    } else if long >= 2 && name.split(' ').any(|w| w.starts_with(query)) {
        Some(75)
    } else if long >= 3 && about(&|w| w.starts_with(query)) {
        Some(55)
    } else if long >= 3 && name.contains(query) {
        Some(45)
    } else {
        None
    }
}

/// Needs three letters and ranks below apps with that prefix, so "r" + Enter can't restart.
fn action_fit(which: usize, query: &str) -> Option<u32> {
    let name = crate::power::ACTIONS[which].0.to_lowercase();
    let (joined, typed) = (name.replace(' ', ""), query.replace(' ', ""));
    let also = || ACTIONS_ALSO.iter().filter(|a| a.1 == which);
    if joined == typed || also().any(|a| a.0 == typed) {
        Some(100)
    } else if typed.chars().count() < 3 {
        None
    } else if joined.starts_with(&typed) || name.split(' ').any(|w| w.starts_with(&typed)) {
        Some(75)
    } else if also().any(|a| a.0.starts_with(&typed)) {
        Some(70)
    } else {
        None
    }
}

const TOGGLES: &[(Toggle, &str, &str, &str)] = &[
    (Toggle::Quiet, "do not disturb", "dnd quiet silence silent hush focus", ""),
    (Toggle::Dark, "dark light", "", "theme mode look"),
    // Only by category words, so their Settings pages match by name first.
    (Toggle::Wifi, "", "", "wifi wi-fi wireless wlan airplane"),
    (Toggle::Bluetooth, "", "", "bluetooth"),
    (Toggle::Trash, "empty trash", "bin wastebasket", ""),
];

/// Name or synonym ranks above its Settings page ("dark"); a category word below ("theme").
fn toggle_fit(toggle: &(Toggle, &str, &str, &str), query: &str) -> Option<u32> {
    let typed = query.replace(' ', "");
    if typed.chars().count() < 3 {
        return None;
    }
    let joined = toggle.1.replace(' ', "");
    let words = || toggle.1.split(' ').filter(|w| w.len() >= 4).chain(toggle.2.split(' ')).filter(|w| !w.is_empty());
    let kind = || toggle.3.split(' ').filter(|w| !w.is_empty());
    if joined == typed || words().any(|w| w == typed) {
        Some(90)
    } else if joined.starts_with(&typed) || words().any(|w| w.starts_with(&typed)) {
        Some(75)
    } else if kind().any(|w| w == typed) {
        Some(70)
    } else if kind().any(|w| w.starts_with(&typed)) {
        Some(50)
    } else {
        None
    }
}

fn command_fit(command: &(Cmd, &str, &str), query: &str) -> Option<u32> {
    toggle_fit(&(Toggle::Quiet, command.1, command.2, ""), query)
}

/// By title ("nami" for a terminal in ~/dev/nami); by app name only when choosing among windows.
fn window_fit(title: &str, app: &str, query: &str, many: bool) -> Option<u32> {
    let title = title.to_lowercase();
    if query.chars().count() < 2 {
        None
    } else if title.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(query)) {
        Some(75)
    } else if query.chars().count() >= 3 && title.contains(query) {
        Some(50)
    } else if many && app.to_lowercase().split_whitespace().any(|w| w.starts_with(query)) {
        Some(40)
    } else {
        None
    }
}

/// Recent use from here gives a small boost that never overtakes a clearly better match.
fn ranked(all: &[Entry], query: &str, used: &HashMap<String, f64>, here: &dyn Fn(Toggle) -> bool) -> Vec<(u32, Row)> {
    let lower = query.trim().to_lowercase();
    let mut found: Vec<(u32, Row)> = Vec::new();
    if lower.is_empty() {
        return found;
    }
    found.extend(crate::power::ACTIONS.iter().enumerate().filter(|(i, _)| crate::power::offered(*i)).filter_map(|(i, a)| Some((action_fit(i, &lower)?, Row::Action(a.0, a.1, i)))));
    found.extend(TOGGLES.iter().filter(|t| here(t.0)).filter_map(|t| Some((toggle_fit(t, &lower)?, Row::Toggle(t.0)))));
    found.extend(COMMANDS.iter().filter_map(|c| Some((command_fit(c, &lower)?, Row::Command(c.0)))));
    let mut pages: Vec<(u32, Row)> = PAGES.iter().filter_map(|p| Some((page_fit(p, &lower)?, Row::Page(p.0, p.1, p.2)))).collect();
    pages.sort_by_key(|p| std::cmp::Reverse(p.0));
    pages.truncate(3);
    // A setting with its page's own name is left to the page.
    let named = |f: &found_settings::Found| pages.iter().any(|p| matches!(p.1, Row::Page(name, ..) if name.eq_ignore_ascii_case(f.said().0)));
    let own = |f: &found_settings::Found| f.setting().is_some_and(|s| s.path == ["namios", "notifications", "quiet"]);
    let settings: Vec<(u32, Row)> = found_settings::found(&lower).into_iter().filter(|f| !named(&f.1) && !own(&f.1)).take(MOST_SETTINGS).map(|(score, f)| (score, Row::Setting(f))).collect();
    found.extend(pages);
    found.extend(settings);
    found.extend(apps::find(all, query).into_iter().take(12).map(|(score, i)| {
        let weight = used.get(&all[i].id).copied().unwrap_or(0.);
        let boost = if score >= 60 { (weight * 1.5).round().min(6.) as u32 } else { 0 };
        ((score + boost).min(99.max(score)), Row::App(i))
    }));
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    App(usize),
    Tile(usize),
    Window(u64),
    Sum(String, Option<String>),
    Timer(u64),
    Suggestion(String),
    Page(&'static str, &'static str, &'static str),
    Action(&'static str, &'static str, usize),
    Toggle(Toggle),
    Command(Cmd),
    Setting(found_settings::Found),
    File(String),
    Web(String, String, &'static str),
    Heading(&'static str),
    Component(components::Result),
    Package(Package),
    /// Count of more results, and whether this is the only install row.
    More(usize, bool),
}

impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Heading(_) => HEADING,
            Row::Tile(_) => TILES,
            Row::Sum(..) => ANSWER,
            _ => ROW,
        }
    }
}

/// `least`: rows reserved whether or not they've arrived.
#[derive(Default)]
struct Section {
    heading: Option<&'static str>,
    rows: Vec<Row>,
    kept: Vec<Row>,
    least: usize,
}

impl Section {
    fn under(heading: &'static str, rows: Vec<Row>) -> Section {
        Section { heading: Some(heading), rows, ..Default::default() }
    }

    fn lines(&self) -> Vec<Row> {
        let heading = self.heading.filter(|_| !self.rows.is_empty() || !self.kept.is_empty()).map(Row::Heading);
        heading.into_iter().chain(self.rows.iter().cloned()).chain(self.kept.iter().cloned()).collect()
    }

    fn kept_room(&self) -> f32 {
        let always: f32 = self.kept.iter().map(Row::height).sum();
        let heading = if self.heading.is_some() && (always > 0. || self.least > 0) { HEADING } else { 0. };
        heading + always + self.least as f32 * ROW
    }
}

fn height(rows: &[Row]) -> f32 {
    let tiles = rows.iter().any(|r| matches!(r, Row::Tile(_)));
    rows.iter().filter(|r| !matches!(r, Row::Tile(_))).map(Row::height).sum::<f32>() + if tiles { TILES } else { 0. }
}

/// Each section reserves room for those below, so late arrivals never move rows above.
fn fit(sections: Vec<Section>, room: f32) -> Vec<Row> {
    let below: Vec<f32> = (0..sections.len()).map(|i| sections[i + 1..].iter().map(Section::kept_room).sum()).collect();
    let mut used = 0.;
    let mut out = Vec::new();
    for (i, mut section) in sections.into_iter().enumerate() {
        let left = room - used - below[i];
        while !section.rows.is_empty() && height(&section.lines()) > left {
            if section.rows.iter().all(|r| matches!(r, Row::Tile(_))) {
                break;
            }
            section.rows.pop();
        }
        let lines = section.lines();
        used += height(&lines);
        out.extend(lines);
    }
    out
}

fn lead_with(sections: &mut Vec<Section>, best: &Row) {
    let found_at_once = ["Apps", "Windows", "Settings", "Commands"];
    let at = sections.iter().position(|s| s.heading.is_some_and(|h| found_at_once.contains(&h)) && s.rows.first() == Some(best));
    let first = sections.iter().position(|s| s.heading.is_some_and(|h| found_at_once.contains(&h)));
    if let (Some(at), Some(first)) = (at, first)
        && at > first
    {
        let section = sections.remove(at);
        sections.insert(first, section);
    }
}

fn first_pick(rows: &[Row]) -> usize {
    rows.iter().position(|r| !matches!(r, Row::Heading(_))).unwrap_or(0)
}

fn sources(p: &Package) -> Vec<(String, crate::nami::Origin)> {
    if p.same.len() > 1 {
        p.same.iter().map(|a| (a.clone(), crate::nami::origin_of(a))).collect()
    } else {
        vec![(p.attr.clone(), p.origin)]
    }
}

/// At most `limit` rows; `None` gives only the "Find apps" row.
fn install_sections(packages: &[Package], all: &[Entry], limit: Option<usize>) -> Vec<Section> {
    let here = |p: &Package| p.entries.iter().chain(std::iter::once(&p.attr)).any(|id| all.iter().any(|e| e.id.eq_ignore_ascii_case(id)));
    // A package installing from here stays listed until it's in the menus.
    let mut shown: Vec<&Package> = packages.iter().filter(|p| !here(p)).collect();
    shown.sort_by_key(|p| (p.aur(), !p.app));
    if shown.is_empty() {
        return Vec::new();
    }
    let Some(limit) = limit else { return vec![Section::under("Install", vec![Row::More(shown.len(), true)])] };
    if limit >= 3 {
        if let Some(at) = shown.iter().position(|p| p.aur()).filter(|at| *at >= limit) {
            let best = shown.remove(at);
            shown.insert(limit - 1, best);
        }
    }
    let left = shown.len().saturating_sub(limit);
    shown.truncate(limit);
    let mut sections: Vec<Section> = [(Some(true), "Install"), (Some(false), "Command-Line Tools"), (None, "From the AUR")]
        .into_iter()
        .map(|(app, heading)| Section::under(heading, shown.iter().filter(|p| if p.aur() { app.is_none() } else { app == Some(p.app) }).map(|p| Row::Package((*p).clone())).collect()))
        .filter(|s| !s.rows.is_empty())
        .collect();
    if let Some(last) = sections.last_mut() {
        last.kept.push(Row::More(left, false));
    }
    sections
}

fn next_group(rows: &[Row], selected: usize, down: bool) -> Option<usize> {
    let starts: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Heading(_))).map(|(i, _)| i + 1).filter(|i| *i < rows.len()).collect();
    let here = starts.iter().rposition(|s| *s <= selected);
    let at = match (down, here) {
        (true, Some(h)) => starts.get(h + 1).or(starts.first()),
        (true, None) => starts.first(),
        (false, Some(h)) if selected > starts[h] => starts.get(h),
        (false, Some(h)) => h.checked_sub(1).and_then(|p| starts.get(p)).or(starts.last()),
        (false, None) => starts.last(),
    };
    at.copied().filter(|a| *a != selected)
}

fn file_kind(path: &str) -> &'static str {
    if std::path::Path::new(path).is_dir() {
        return "Folder";
    }
    let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "heic" | "heif" | "avif" | "bmp" | "tif" | "tiff" => "Image",
        "pdf" | "epub" | "odt" | "doc" | "docx" | "rtf" | "txt" | "md" | "ods" | "xls" | "xlsx" | "odp" | "ppt" | "pptx" => "Document",
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi" | "ogv" => "Video",
        "mp3" | "flac" | "ogg" | "oga" | "wav" | "m4a" | "opus" => "Audio",
        _ => "File",
    }
}

fn picked() -> gpui::Rgba {
    rgba((color::accent() << 8) | if color::DARK.load(std::sync::atomic::Ordering::Relaxed) { 0x3d } else { 0x29 })
}

fn chip(keys: &str, lit: bool) -> gpui::Div {
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let fill = if lit { rgba((color::accent() << 8) | 0x2e) } else { crate::surface::well(if dark { 0x1a } else { 0x12 }) };
    div()
        .flex_none()
        .h(px(18.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(crate::look::round(4.))
        .bg(fill)
        .text_size(px(text::CAPTION))
        .text_color(rgb(if lit { color::text() } else { color::muted() }))
        .child(keys.replace('+', " "))
}

/// In Mac mode Ctrl+letter shows as Super.
fn keys_said(keys: &str, cx: &App) -> String {
    let mac = cx.try_global::<crate::settings::Now>().is_some_and(|now| now.0.read(cx).mac_keys);
    mac_keys_said(keys, mac)
}

fn mac_keys_said(keys: &str, mac: bool) -> String {
    match keys.strip_prefix("Ctrl ") {
        Some(letter) if mac && letter.len() == 1 => format!("Super {letter}"),
        _ => keys.to_string(),
    }
}

#[derive(Clone)]
struct Win {
    id: u64,
    app_id: String,
    title: String,
    minimized: bool,
    used: f64,
}

struct Menu {
    filter: Entity<TextInput>,
    lit: usize,
    with: Option<Vec<(String, String)>>,
    /// Keys its fade-in animation.
    count: u64,
}

pub struct Launcher {
    search: Entity<TextInput>,
    all: Vec<Entry>,
    rows: Vec<Row>,
    suggestions: Vec<String>,
    files: Vec<String>,
    recent_files: Vec<String>,
    recent_at: HashMap<String, i64>,
    opened: Vec<String>,
    windows: Vec<Win>,
    app_of: HashMap<String, Option<String>>,
    packages: Vec<Package>,
    flathub: Vec<Package>,
    aur: Vec<Package>,
    components: components::Components,
    /// So only answers to the current query are applied.
    asked: u64,
    selected: usize,
    /// The user moved the selection: keep it as results arrive.
    moved: bool,
    asking: Option<usize>,
    last_query: String,
    /// Don't restore the query next time.
    done: bool,
    previews: HashMap<String, Option<preview::About>>,
    found: gpui::ScrollHandle,
    ctrl: bool,
    used: HashMap<String, f64>,
    /// `None`: no hardware. Cached from last time, then refreshed.
    around: Around,
    file_now: Option<serde_yaml::Value>,
    turned: HashMap<usize, bool>,
    /// Until the file is reread.
    favourites: Option<Vec<String>>,
    pinned: Option<Vec<String>>,
    source: HashMap<String, String>,
    menu: Option<Menu>,
    menus: u64,
    typed_at: Option<Instant>,
    copied: bool,
}

#[derive(Clone, Copy, Default)]
struct Around {
    wifi: Option<bool>,
    bluetooth: Option<bool>,
    trash: bool,
}

fn timing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("NAMI_LAUNCHER_TIMES").is_some())
}

#[derive(Default)]
struct Open(Option<WindowHandle<Launcher>>);
impl Global for Open {}

static TYPED: Mutex<Option<(String, Instant)>> = Mutex::new(None);
static RECENT: Mutex<Vec<(String, i64)>> = Mutex::new(Vec::new());
static APP_OF: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
static AROUND: Mutex<Option<Around>> = Mutex::new(None);

impl Drop for Launcher {
    fn drop(&mut self) {
        crate::component_desktop::set("search.results", "[]".into());
        crate::component_desktop::set("search.text", String::new());
        if let Ok(mut typed) = TYPED.lock() {
            *typed = (!self.done && !self.last_query.is_empty()).then(|| (self.last_query.clone(), Instant::now()));
        }
    }
}

/// A component's press on a result.
pub fn open_told(id: &str, cx: &mut App) {
    let Some(open) = cx.default_global::<Open>().0 else { return };
    let _ = open.update(cx, |this, window, cx| {
        if let Some(i) = this.rows.iter().position(|r| told_id(r) == id) {
            this.start(i, window, cx);
        }
    });
}

/// The same for a row as long as it's the same, wherever it has moved to.
fn told_id(row: &Row) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    format!("{row:?}").hash(&mut hash);
    format!("{:x}", hash.finish())
}

pub fn toggle(cx: &mut App) {
    let open = cx.default_global::<Open>().0.take();
    if let Some(window) = open {
        if window.update(cx, |_, window, _| window.remove_window()).is_ok() {
            return;
        }
    }
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    let outside = crate::surface::catch_outside(display.as_ref(), cx);
    let options = crate::surface::over_all("launcher", display.as_ref());
    let kept = TYPED.lock().ok().and_then(|t| t.clone()).filter(|(_, at)| at.elapsed() < KEEP_TYPED).map(|(text, _)| text).unwrap_or_default();
    // (A component doesn't show that what was kept is selected.)
    let kept = if crate::component_screen::drawn_by(|s| s.search, cx).is_some() { String::new() } else { kept };
    let windows: Vec<Win> = cx.try_global::<crate::state::Shared>().map(|s| s.0.read(cx).windows.iter().map(|w| Win { id: w.id, app_id: w.app_id.clone(), title: w.title.clone(), minimized: w.minimized, used: w.used }).collect()).unwrap_or_default();
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::opened_over_all(window, cx);
        let search = cx.new(|cx| {
            let mut field = TextInput::new(cx, "Search apps, files, settings and commands", &kept, false);
            field.plain = true;
            field.pick_all(cx);
            field
        });
        window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx), cx);
        cx.new(|cx: &mut Context<Launcher>| {
            cx.observe(&search, |this, _, cx| this.look(cx)).detach();
            let looks = apps::looks();
            let app_of = APP_OF.lock().ok().and_then(|a| a.clone()).unwrap_or_default();
            let recent: Vec<(String, i64)> = RECENT.lock().map(|r| r.clone()).unwrap_or_default();
            let around = AROUND.lock().ok().and_then(|a| *a).unwrap_or_default();
            crate::file_index::start();
            let mut launcher = Launcher {
                search,
                all: {
                    apps::look_again();
                    apps::known()
                },
                rows: Vec::new(),
                suggestions: Vec::new(),
                files: Vec::new(),
                recent_files: recent.iter().map(|r| r.0.clone()).collect(),
                recent_at: recent.into_iter().collect(),
                opened: Vec::new(),
                windows,
                app_of,
                packages: Vec::new(),
                flathub: Vec::new(),
                aur: Vec::new(),
                components: components::Components::default(),
                asked: 0,
                selected: 0,
                moved: false,
                asking: None,
                last_query: String::new(),
                done: false,
                previews: HashMap::new(),
                found: gpui::ScrollHandle::new(),
                ctrl: false,
                used: apps::weights(),
                around,
                file_now: None,
                turned: HashMap::new(),
                favourites: None,
                pinned: None,
                source: HashMap::new(),
                menu: None,
                menus: 0,
                typed_at: None,
                copied: false,
            };
            launcher.look(cx);
            launcher.look_around(cx);
            let mut net = crate::online::changes();
            cx.spawn(async move |this, cx| {
                use futures::StreamExt;
                while net.next().await.is_some() {
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                for _ in 0..100 {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    if apps::looks() > looks {
                        break;
                    }
                }
                let now = apps::known();
                let _ = this.update(cx, |this, cx| {
                    let ids = |all: &[Entry]| all.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
                    if ids(&now) != ids(&this.all) {
                        this.all = now;
                        let query = this.query(cx);
                        this.arrange(&query, cx);
                        cx.notify();
                    }
                });
            })
            .detach();
            launcher
        })
    });
    crate::surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(Open(crate::surface::said("the launcher", opened).ok()));
}

fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Never for anything that might be a URL.
fn google_suggests(query: &str) -> Vec<String> {
    let url = format!("https://suggestqueries.google.com/complete/search?client=firefox&q={}", encoded(query));
    let answer = crate::net::get(&url).timeout(Duration::from_secs(3)).call().ok().and_then(|r| r.into_string().ok()).unwrap_or_default();
    let said: serde_json::Value = serde_json::from_str(&answer).unwrap_or_default();
    said[1].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).filter(|s| !s.eq_ignore_ascii_case(query)).take(4).collect()
}

fn files_saying(words: &str) -> Vec<String> {
    let Some(home) = std::env::var_os("HOME") else { return Vec::new() };
    let home = home.to_string_lossy().into_owned();
    indexed_files(words).into_iter().filter(|path| path.strip_prefix(&home).is_some_and(|rest| rest.starts_with('/') && !rest.contains("/."))).collect()
}

/// Keeps results from a shorter query until the new ones arrive.
fn name_has(path: &str, query: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| name.contains(w))
}

/// Empty if LocalSearch isn't installed.
fn indexed_files(words: &str) -> Vec<String> {
    let out = std::process::Command::new("timeout")
        .args(["1", "localsearch", "search", "--limit", "8", "--"])
        .args(words.split_whitespace())
        .output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.split_whitespace().filter_map(|w| w.strip_prefix("file://")).map(unescape_uri).filter(|p| std::path::Path::new(p).exists()).collect()
}

/// From GTK's recently-used.xbel; only under `home` and not hidden.
fn opened_lately_at(xbel: &str, home: &str) -> Vec<(String, i64)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[at..].split('"').next()?.to_string())
    };
    let mut found: Vec<(String, String)> = xbel
        .split("<bookmark ")
        .skip(1)
        .filter_map(|b| {
            let tag = format!(" {}", b.split('>').next()?);
            let path = unescape_uri(attr(&tag, "href")?.strip_prefix("file://")?);
            let when = attr(&tag, "visited").or_else(|| attr(&tag, "modified")).unwrap_or_default();
            Some((when, path))
        })
        .filter(|(_, p)| p.strip_prefix(home).is_some_and(|rest| rest.starts_with('/') && !rest.contains("/.")))
        .collect();
    // ISO 8601 times sort correctly as text.
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<(String, i64)> = Vec::new();
    for (when, path) in found {
        if !out.iter().any(|(p, _)| *p == path) {
            out.push((path, actions::seconds_of(&when).unwrap_or(0)));
        }
    }
    out
}

#[cfg(test)]
fn opened_lately(xbel: &str, home: &str) -> Vec<String> {
    opened_lately_at(xbel, home).into_iter().map(|(p, _)| p).collect()
}

fn look_at_around() -> Around {
    let run = |program: &str, args: &[&str]| crate::bounded::text(program, args, Duration::from_secs(2));
    let wifi = run("nmcli", &["-t", "-f", "TYPE", "device"]).lines().any(|l| l.trim() == "wifi").then(|| run("nmcli", &["radio", "wifi"]).trim() == "enabled");
    let shown = run("bluetoothctl", &["show"]);
    let bluetooth = shown.contains("Controller").then(|| shown.contains("Powered: yes"));
    Around { wifi, bluetooth, trash: crate::trash::full() }
}

fn unescape_uri(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn may_ask_catalog(query: &str) -> bool {
    query.chars().count() >= store::LETTERS && !query.contains(['/', '.', '@', '*', '?', '=', '+']) && calc::work_out(query).is_none()
}

fn wants_files(query: &str) -> bool {
    query.chars().count() >= 2 && !query.contains(['/', '*', '?', '[']) && calc::work_out(query).is_none() && crate::island::timer_of(query).is_none()
}

fn may_ask_google(query: &str) -> bool {
    query.chars().count() >= 2 && !query.contains(['.', '/', '@'])
}

fn packages_in(file: &serde_yaml::Value) -> Vec<String> {
    file["packages"]
        .as_sequence()
        .into_iter()
        .flatten()
        .filter_map(|p| match p {
            serde_yaml::Value::String(s) => Some(s.clone()),
            serde_yaml::Value::Mapping(m) => m.get("package").or_else(|| m.get("name")).and_then(|v| v.as_str()).map(String::from).or_else(|| (m.len() == 1).then(|| m.keys().next()?.as_str().map(String::from)).flatten()),
            _ => None,
        })
        .collect()
}

fn store_folder_of(id: &str) -> Option<String> {
    let file = apps::data_dirs().into_iter().map(|d| d.join("applications").join(format!("{id}.desktop"))).find(|f| f.exists())?;
    let real = std::fs::canonicalize(file).ok()?;
    let rest = real.to_str()?.strip_prefix("/nix/store/")?;
    Some(rest.split('/').next()?.to_string())
}

pub fn app_icon(entry: &Entry, size: f32) -> AnyElement {
    div().size(px(size)).flex().flex_none().items_center().justify_center().child(match &entry.icon {
        Some(path) => img(crate::pictures::sharp(path, size)).size(px(size)).into_any_element(),
        None => icons::glyph("apps", size * 0.72, color::muted()).into_any_element(),
    }).into_any_element()
}

fn openers_of(path: &str) -> Vec<String> {
    let info = crate::bounded::text("gio", &["info", "-a", "standard::content-type", path], Duration::from_secs(2));
    let Some(kind) = info.lines().find_map(|l| l.trim().strip_prefix("standard::content-type:")).map(str::trim) else { return Vec::new() };
    let said = crate::bounded::text("gio", &["mime", kind], Duration::from_secs(2));
    let mut ids: Vec<String> = Vec::new();
    for word in said.split_whitespace() {
        if let Some(id) = word.strip_suffix(".desktop") {
            if !ids.iter().any(|i| i == id) {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

impl Launcher {
    fn query(&self, cx: &App) -> String {
        self.search.read(cx).content.trim().to_string()
    }

    /// No-op if only the field's focus or caret changed.
    fn look(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let changed = self.rows.is_empty() || self.last_query != query;
        if !changed {
            return;
        }
        self.last_query = query.clone();
        self.asking = None;
        self.suggestions.clear();
        self.files.retain(|p| name_has(p, &query));
        self.asked += 1;
        self.typed_at = Some(Instant::now());
        self.copied = false;
        // Cached results at once, fresh ones once typing pauses. Never blocks typing.
        let ask = may_ask_catalog(&query);
        let now = |from| if ask { store::known(from, &query).unwrap_or_else(|| store::nearly(from, &query)) } else { Vec::new() };
        self.packages = now(store::From::Catalog);
        self.flathub = now(store::From::Flathub);
        self.aur = now(store::From::Aur);
        let unknown = store::From::here().into_iter().filter(|f| store::known(*f, &query).is_none()).collect::<Vec<_>>();
        if ask && !unknown.is_empty() {
            let (asked, q) = (self.asked, query.clone());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                for from in unknown {
                    if this.update(cx, |this, _| this.asked != asked).unwrap_or(true) {
                        return;
                    }
                    let words = q.clone();
                    let found = cx.background_executor().spawn(async move { store::search(from, &words) }).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.asked == asked {
                            match from {
                                store::From::Catalog => this.packages = found,
                                store::From::Flathub => this.flathub = found,
                                store::From::Aur => this.aur = found,
                            }
                            this.arrange(&q, cx);
                        }
                    });
                }
            })
            .detach();
        }
        if wants_files(&query) {
            let (asked, q, opened) = (self.asked, query.clone(), self.opened.clone());
            let typed = Instant::now();
            cx.spawn(async move |this, cx| {
                let words = q.clone();
                let (named, took) = cx.background_executor().spawn(async move { crate::file_index::find(&words, &opened, MOST_FILES) }).await;
                let named: Vec<String> = named.into_iter().map(|f| f.path).collect();
                let still = this
                    .update(cx, |this, cx| {
                        if this.asked != asked {
                            return false;
                        }
                        if timing() {
                            eprintln!("launcher: “{q}”: {} files by name in {:.1} ms (index {:.1} ms)", named.len(), typed.elapsed().as_secs_f64() * 1000., took.as_secs_f64() * 1000.);
                        }
                        if this.files != named {
                            this.files = named;
                            this.arrange(&q, cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !still || q.chars().count() < 3 {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(180)).await;
                if this.update(cx, |this, _| this.asked != asked).unwrap_or(true) {
                    return;
                }
                let words = q.clone();
                let saying = cx.background_executor().spawn(async move { files_saying(&words) }).await;
                let _ = this.update(cx, |this, cx| {
                    let more: Vec<String> = saying.into_iter().filter(|p| !this.files.contains(p)).collect();
                    if this.asked == asked && !more.is_empty() && this.files.len() < MOST_FILES {
                        this.files.extend(more);
                        this.files.truncate(MOST_FILES);
                        this.arrange(&q, cx);
                    }
                });
            })
            .detach();
        } else {
            self.files.clear();
        }
        self.selected = 0;
        self.moved = false;
        self.ask_components(&query, cx);
        self.arrange(&query, cx);
        let wanted = cx.global::<crate::settings::Now>().0.read(cx).launcher_suggestions;
        if wanted && may_ask_google(&query) {
            let asked = self.asked;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                if this.update(cx, |this, _| this.asked != asked).unwrap_or(true) {
                    return;
                }
                let q = query.clone();
                let said = cx.background_executor().spawn(async move { google_suggests(&q) }).await;
                let _ = this.update(cx, |this, cx| {
                    if this.asked == asked {
                        this.suggestions = said;
                        this.arrange(&query, cx);
                    }
                });
            })
            .detach();
        }
    }

    /// Off the UI thread; last time's values show meanwhile.
    fn look_around(&mut self, cx: &mut Context<Self>) {
        let unknown: Vec<String> = self.windows.iter().map(|w| w.app_id.clone()).filter(|id| !self.app_of.contains_key(id)).collect();
        cx.spawn(async move |this, cx| {
            let (opened, apps, file) = cx
                .background_executor()
                .spawn(async move {
                    let home = std::env::var("HOME").unwrap_or_default();
                    let xbel = std::fs::read_to_string(format!("{home}/.local/share/recently-used.xbel")).unwrap_or_default();
                    let opened: Vec<(String, i64)> = opened_lately_at(&xbel, &home).into_iter().take(50).collect();
                    let apps: Vec<(String, Option<String>)> = unknown.into_iter().map(|id| (id.clone(), apps::Apps::look(&id).map(|a| a.id))).collect();
                    (opened, apps, found_settings::read_file())
                })
                .await;
            let files: Vec<(String, i64)> = opened.iter().filter(|p| std::path::Path::new(&p.0).exists()).take(RECENT_FILES).cloned().collect();
            if let Ok(mut recent) = RECENT.lock() {
                recent.clone_from(&files);
            }
            let _ = this.update(cx, |this, cx| {
                let paths: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
                let changed = this.recent_files != paths || !apps.is_empty();
                this.recent_files = paths;
                this.recent_at = files.into_iter().collect();
                this.opened = opened.into_iter().map(|o| o.0).collect();
                this.file_now = Some(file);
                this.app_of.extend(apps);
                if let Ok(mut known) = APP_OF.lock() {
                    *known = Some(this.app_of.clone());
                }
                if changed {
                    let query = this.query(cx);
                    this.arrange(&query, cx);
                }
            });
            // Radio tools can be slow (Bluetooth most): run separately.
            let around = cx.background_executor().spawn(async move { look_at_around() }).await;
            if let Ok(mut known) = AROUND.lock() {
                *known = Some(around);
            }
            let _ = this.update(cx, |this, cx| {
                let was = (this.around.wifi.is_some(), this.around.bluetooth.is_some(), this.around.trash);
                this.around = around;
                if was != (around.wifi.is_some(), around.bluetooth.is_some(), around.trash) {
                    let query = this.query(cx);
                    this.arrange(&query, cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn entry_of(&self, app_id: &str) -> Option<usize> {
        let id = self.app_of.get(app_id).cloned().flatten();
        self.all.iter().position(|e| id.as_ref().is_some_and(|id| *id == e.id) || e.id.eq_ignore_ascii_case(app_id))
    }

    fn window_of(&self, entry: usize) -> Option<u64> {
        let mut theirs: Vec<&Win> = self.windows.iter().filter(|w| self.entry_of(&w.app_id) == Some(entry)).collect();
        theirs.sort_by(|a, b| a.minimized.cmp(&b.minimized).then(b.used.total_cmp(&a.used)));
        theirs.first().map(|w| w.id)
    }

    fn windows_count(&self, entry: usize) -> usize {
        self.windows.iter().filter(|w| self.entry_of(&w.app_id) == Some(entry)).count()
    }

    fn app_name(&self, w: &Win) -> String {
        self.entry_of(&w.app_id).map_or_else(|| crate::switcher::pretty(&w.app_id), |i| self.all[i].name.clone())
    }

    fn favourite_ids(&self, cx: &App) -> Vec<String> {
        self.favourites.clone().unwrap_or_else(|| cx.global::<crate::settings::Now>().0.read(cx).launcher_favourites.clone())
    }

    fn pinned_ids(&self, cx: &App) -> Vec<String> {
        self.pinned.clone().unwrap_or_else(|| cx.global::<crate::settings::Now>().0.read(cx).dock.pinned.clone())
    }

    fn windows_for(&self, query: &str) -> Vec<Row> {
        let lower = query.to_lowercase();
        let mut found: Vec<(u32, f64, u64)> = self
            .windows
            .iter()
            .filter_map(|w| {
                let many = self.windows.iter().filter(|o| o.app_id == w.app_id).count() > 1;
                Some((window_fit(&w.title, &self.app_name(w), &lower, many)?, w.used, w.id))
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
        found.into_iter().take(MOST_WINDOWS).map(|f| Row::Window(f.2)).collect()
    }

    fn start_page(&self, cx: &App) -> Vec<Section> {
        let own: Vec<usize> = self.favourite_ids(cx).iter().filter_map(|id| self.all.iter().position(|e| e.id.eq_ignore_ascii_case(id))).collect();
        let chosen = !own.is_empty();
        let mut picks = if chosen { own } else { apps::recent(&self.all) };
        // Nothing used yet (a fresh install): the Dock's apps, not called "Frequently Used".
        let used = chosen || !picks.is_empty();
        if !chosen {
            for id in &self.pinned_ids(cx) {
                if let Some(i) = self.all.iter().position(|e| e.id == *id) && !picks.contains(&i) {
                    picks.push(i);
                }
            }
        }
        picks.truncate(FAVOURITES);
        let commands = vec![Row::Command(Cmd::Clipboard), Row::Command(Cmd::Layout), Row::Action(crate::power::ACTIONS[0].0, crate::power::ACTIONS[0].1, 0)];
        vec![
            Section::under(if chosen { "Favourites" } else if used { "Frequently Used" } else { "Apps" }, picks.into_iter().map(Row::Tile).collect()),
            Section::under("Recent Files", self.recent_files.iter().take(RECENT_FILES).cloned().map(Row::File).collect()),
            Section::under("Commands", commands),
        ]
    }

    fn here(&self, toggle: Toggle) -> bool {
        match toggle {
            Toggle::Wifi => self.around.wifi.is_some(),
            Toggle::Bluetooth => self.around.bluetooth.is_some(),
            Toggle::Trash => self.around.trash,
            Toggle::Quiet | Toggle::Dark => true,
        }
    }

    fn found(&self, query: &str) -> Vec<Section> {
        let sum = calc::work_out(query);
        let timer = crate::island::timer_of(query);
        let is_sum = sum.is_some() || timer.is_some();
        let is_calc = sum.is_some();
        let ranked = ranked(&self.all, query, &self.used, &|t| self.here(t));
        let best = ranked.first().map_or(0, |r| r.0);
        let answer = match (sum, timer) {
            (_, Some(secs)) => Some(Row::Timer(secs)),
            (Some((value, hex)), _) => Some(Row::Sum(value, hex)),
            (None, None) => None,
        };
        let windows = self.windows_for(query);
        let limit = if ranked.is_empty() && windows.is_empty() && !is_sum {
            Some(TO_INSTALL)
        } else if is_sum || best >= GOOD_FIT {
            None
        } else {
            Some(TO_INSTALL_BESIDE)
        };
        let of = |kind: fn(&Row) -> bool, most: usize| ranked.iter().map(|r| &r.1).filter(|r| kind(r)).take(most).cloned().collect::<Vec<_>>();
        let mut sections = vec![
            Section { heading: Some(if timer.is_some() { "Timer" } else { "Answer" }), kept: answer.into_iter().collect(), ..Default::default() },
            Section::under("Apps", of(|r| matches!(r, Row::App(_)), MOST_APPS)),
            Section::under("Windows", windows),
            Section::under("Settings", of(|r| matches!(r, Row::Page(..) | Row::Setting(_)), MOST_SETTINGS)),
            Section::under("Commands", of(|r| matches!(r, Row::Action(..) | Row::Toggle(_) | Row::Command(_)), MOST_COMMANDS)),
            Section { heading: Some("Files"), rows: self.files.iter().take(MOST_FILES).cloned().map(Row::File).collect(), least: if wants_files(query) { LEAST_FILES } else { 0 }, ..Default::default() },
        ];
        sections.push(Section::under("Components", self.components.results().into_iter().map(Row::Component).collect()));
        if let Some(first) = ranked.first() {
            lead_with(&mut sections, &first.1);
        }
        let named: Vec<String> = self.packages.iter().chain(&self.flathub).map(|p| p.attr.to_lowercase()).collect();
        let aur = self.aur.iter().filter(|p| !named.contains(&p.name.to_lowercase()));
        let mut to_install: Vec<Package> = crate::nami::one_each(self.packages.iter().chain(&self.flathub).chain(aur).cloned().collect(), |p| (p.attr.as_str(), p.same.as_slice()));
        // A command named exactly as typed goes first among installables.
        if let Some(at) = to_install.iter().position(|p| !p.app && !p.flathub && !p.aur() && p.attr.eq_ignore_ascii_case(query) && !self.all.iter().any(|e| e.id.eq_ignore_ascii_case(&p.attr))) {
            let exact = to_install.remove(at);
            sections.push(Section::under("Command-Line Tools", vec![Row::Package(exact)]));
        }
        sections.extend(install_sections(&to_install, &self.all, limit));
        let search = (!is_sum || is_calc).then(|| Row::Web(format!("Search the Web for “{query}”"), format!("https://www.google.com/search?q={}", encoded(query)), "search"));
        sections.push(Section { heading: Some("Web"), rows: self.suggestions.iter().take(3).cloned().map(Row::Suggestion).collect(), kept: search.into_iter().collect(), least: 0 });
        sections
    }

    fn arrange(&mut self, query: &str, cx: &mut Context<Self>) {
        let sections = if query.is_empty() { self.start_page(cx) } else { self.found(query) };
        let rows = fit(sections, ROOM);
        let picked = self.rows.get(self.selected).cloned().filter(|_| self.moved);
        self.rows = rows;
        self.selected = picked.and_then(|p| self.rows.iter().position(|r| *r == p)).unwrap_or_else(|| first_pick(&self.rows)).min(self.rows.len().saturating_sub(1));
        let lower = query.to_lowercase();
        let whole = match self.rows.iter().find(|r| !matches!(r, Row::Heading(_))) {
            Some(Row::App(i)) => Some(self.all[*i].name.clone()),
            Some(Row::Page(name, ..)) => Some(name.to_string()),
            Some(Row::Action(_, _, which)) => Some(action_name(*which).to_string()),
            Some(Row::Command(c)) => Some(actions::command_said(*c).0.to_string()),
            Some(Row::Setting(f)) => Some(f.said().0.to_string()),
            _ => None,
        }
        .filter(|n| n.to_lowercase().starts_with(&lower))
        .or_else(|| self.suggestions.first().filter(|s| s.to_lowercase().starts_with(&lower)).cloned());
        let hint = whole.filter(|_| !query.is_empty()).map(|w| w.chars().skip(query.chars().count()).collect::<String>()).unwrap_or_default();
        self.search.update(cx, |s, cx| s.set_hint(&hint, cx));
        self.look_at_picked(cx);
        cx.notify();
    }

    fn look_at_picked(&mut self, cx: &mut Context<Self>) {
        let Some(Row::File(path)) = self.rows.get(self.selected) else { return };
        if self.previews.contains_key(path) {
            return;
        }
        let path = path.clone();
        self.previews.insert(path.clone(), None);
        cx.spawn(async move |this, cx| {
            let at = path.clone();
            let about = cx.background_executor().spawn(async move { preview::about(&at, PREVIEW_PIXELS) }).await;
            let _ = this.update(cx, |this, cx| {
                this.previews.insert(path, Some(about));
                cx.notify();
            });
        })
        .detach();
    }

    fn chosen(&self, p: &Package) -> Package {
        match self.source.get(&p.attr) {
            Some(address) if *address != p.attr => p.from(address),
            _ => p.clone(),
        }
    }

    fn start(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index).cloned() else { return };
        if let Row::Action(_, _, which) = row
            && crate::power::ACTIONS[which].3
            && self.asking != Some(which)
        {
            self.asking = Some(which);
            self.selected = index;
            self.moved = true;
            cx.notify();
            return;
        }
        match row {
            Row::App(i) | Row::Tile(i) => match self.window_of(i) {
                Some(id) => {
                    crate::niri::focus_window(id);
                    apps::note_used(&self.all[i].id);
                }
                None => apps::start(&self.all[i]),
            },
            Row::Window(id) => crate::niri::focus_window(id),
            Row::Sum(value, _) => {
                let plain = value.replace(',', "");
                crate::bounded::go(std::process::Command::new("wl-copy").arg("--").arg(plain));
            }
            Row::Timer(secs) => crate::island::start_timer(secs, cx),
            Row::Page(_, _, name) => crate::niri::open_settings(name),
            Row::Action(_, _, which) => crate::power::run(which),
            Row::Toggle(toggle) => flip(toggle, self.around, cx),
            Row::Command(Cmd::Clipboard) => cx.defer(|cx| crate::clipboard::toggle(None, false, cx)),
            Row::Command(Cmd::Layout) => {
                crate::bounded::go(std::process::Command::new("/etc/namios/windows").arg("toggle"));
            }
            Row::Command(Cmd::Screenshot) => {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(150));
                    crate::niri::act(serde_json::json!({"Screenshot": {"show_pointer": false, "path": null}}));
                });
            }
            Row::Setting(found) => found.open(),
            Row::File(path) => open_address(&path),
            Row::Suggestion(text) => open_address(&format!("https://www.google.com/search?q={}", encoded(&text))),
            Row::Web(_, address, _) => open_address(&address),
            Row::Heading(_) => return,
            Row::Component(result) => if !self.press_result(&result, cx) {
                return;
            },
            Row::More(..) => crate::niri::open_settings(&format!("find:{}", self.query(cx))),
            Row::Package(package) => {
                let package = self.chosen(&package);
                let mut asked = false;
                match store::going(&package.attr) {
                    Some(Going::Done) => store::open(&package),
                    Some(Going::Waiting | Going::Installing) => {}
                    // Offline: don't start an install that would fail part way.
                    None | Some(Going::Failed(_)) if crate::online::offline() => return,
                    None | Some(Going::Failed(_)) => {
                        store::install(&package);
                        asked = true;
                    }
                }
                // Asked: Search closes, so the app's page (its Install, for the person to click)
                // isn't left behind it.
                if store::going(&package.attr) != Some(Going::Done) && !asked {
                    return;
                }
            }
        }
        self.done = true;
        window.remove_window();
    }

    fn start_other(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Row::Setting(found)) = self.rows.get(index) {
            let found = *found;
            self.turn(found, cx);
            return;
        }
        match self.rows.get(index) {
            Some(Row::App(i) | Row::Tile(i)) if self.window_of(*i).is_some() => apps::start(&self.all[*i]),
            Some(Row::File(path)) => show_in_files(path),
            Some(Row::Package(p)) if !p.app && !p.flathub && !p.aur() && !crate::online::offline() => {
                let nami = std::env::var("NAMI").unwrap_or_else(|_| "nami".into());
                if run_in_terminal(&[nami, "try".into(), "--package".into(), p.attr.clone()]).is_err() {
                    return;
                }
            }
            _ => return,
        }
        self.done = true;
        window.remove_window();
    }

    fn reveal(&mut self, index: usize, window: &mut Window) {
        let Some(Row::File(path)) = self.rows.get(index) else { return };
        show_in_files(path);
        self.done = true;
        window.remove_window();
    }

    fn switch_of(&self, found: found_settings::Found) -> Option<bool> {
        let found_settings::Found::Row(i) = found else { return None };
        self.turned.get(&i).copied().or_else(|| found_settings::is_on(found.setting()?, self.file_now.as_ref()?))
    }

    fn turn(&mut self, found: found_settings::Found, cx: &mut Context<Self>) {
        let (found_settings::Found::Row(i), Some(on), Some(setting)) = (found, self.switch_of(found), found.setting()) else { return };
        found_settings::turn(setting, !on);
        self.turned.insert(i, !on);
        cx.notify();
    }

    fn copy_of(&self, row: &Row, cx: &App) -> Option<String> {
        Some(match row {
            Row::App(i) | Row::Tile(i) => self.all[*i].name.clone(),
            Row::File(path) => path.clone(),
            Row::Sum(value, _) => value.replace(',', ""),
            Row::Window(id) => self.windows.iter().find(|w| w.id == *id)?.title.clone(),
            Row::Page(name, ..) => name.to_string(),
            Row::Action(_, _, which) => action_name(*which).to_string(),
            Row::Command(c) => actions::command_said(*c).0.to_string(),
            Row::Setting(found) => found.said().0.to_string(),
            Row::Toggle(toggle) => toggle_label(*toggle, self.around, cx).0,
            Row::Suggestion(text) => text.clone(),
            Row::Component(r) => r.row.title.clone(),
            Row::Web(_, address, _) => address.clone(),
            Row::Package(p) => p.name.clone(),
            Row::Timer(_) | Row::More(..) | Row::Heading(_) => return None,
        })
    }

    fn facts(&self, row: &Row, cx: &App) -> Facts {
        let mut f = Facts { typed: self.query(cx), offline: crate::online::offline(), ..Default::default() };
        match row {
            Row::App(i) | Row::Tile(i) => {
                let entry = &self.all[*i];
                f.name = entry.name.clone();
                f.running = self.window_of(*i).is_some();
                f.pinned = self.pinned_ids(cx).iter().any(|p| p.eq_ignore_ascii_case(&entry.id));
                f.favourite = self.favourite_ids(cx).iter().any(|p| p.eq_ignore_ascii_case(&entry.id));
            }
            Row::Window(id) => f.name = self.windows.iter().find(|w| w.id == *id).map(|w| w.title.clone()).unwrap_or_default(),
            Row::File(path) => {
                f.name = path.rsplit('/').next().unwrap_or(path).to_string();
                f.folder = std::path::Path::new(path).is_dir();
            }
            Row::Action(_, _, which) => f.name = action_name(*which).to_string(),
            Row::Toggle(t) => f.name = toggle_label(*t, self.around, cx).0,
            Row::Command(c) => f.name = actions::command_said(*c).0.to_string(),
            Row::Setting(found) => {
                f.name = found.said().0.to_string();
                f.on = self.switch_of(*found);
            }
            Row::Package(p) => {
                let p = self.chosen(p);
                f.name = p.name.clone();
                f.going = store::going(&p.attr);
                f.runs_once = !p.app && !p.flathub && !p.aur();
                f.sources = sources(&p).into_iter().filter(|(a, _)| *a != p.attr).map(|(a, o)| (a, o.name())).collect();
            }
            _ => {}
        }
        f
    }

    fn package_of_app(&self, i: usize) -> Option<String> {
        let entry = &self.all[i];
        let packages = packages_in(self.file_now.as_ref()?);
        let folder = (!entry.flatpak).then(|| store_folder_of(&entry.id)).flatten();
        actions::package_of(&entry.id, entry.flatpak, folder.as_deref(), &packages)
    }

    fn actions(&self, cx: &App) -> Vec<Act> {
        let Some(row) = self.rows.get(self.selected) else { return Vec::new() };
        let typed = self.menu.as_ref().map(|m| m.filter.read(cx).content.to_string()).unwrap_or_default();
        if let Some(with) = self.menu.as_ref().and_then(|m| m.with.clone()) {
            let all = with.into_iter().map(|(id, name)| Act { label: name, keys: None, does: Does::OpenWithApp(id), danger: false, apart: false }).collect();
            return actions::filtered(all, &typed);
        }
        let mut f = self.facts(row, cx);
        if let Row::App(i) | Row::Tile(i) = row {
            f.package = self.package_of_app(*i);
        }
        actions::filtered(actions::actions_of(row, &f), &typed)
    }

    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.get(self.selected).is_none_or(|r| matches!(r, Row::Heading(_))) {
            return;
        }
        let filter = cx.new(|cx| {
            let mut field = TextInput::new(cx, "Search actions…", "", false);
            field.small = true;
            field
        });
        cx.observe(&filter, |this, _, cx| {
            if let Some(menu) = this.menu.as_mut() {
                menu.lit = 0;
            }
            cx.notify();
        })
        .detach();
        window.focus(&gpui::Focusable::focus_handle(filter.read(cx), cx), cx);
        self.menus += 1;
        self.menu = Some(Menu { filter, lit: 0, with: None, count: self.menus });
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        window.focus(&gpui::Focusable::focus_handle(self.search.read(cx), cx), cx);
        cx.notify();
    }

    fn run(&mut self, does: Does, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(self.selected).cloned() else { return };
        let close_menu = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if this.menu.is_some() {
                this.close_menu(window, cx);
            }
        };
        match does {
            Does::Main => {
                close_menu(self, window, cx);
                self.start(self.selected, window, cx);
            }
            Does::Other => {
                close_menu(self, window, cx);
                self.start_other(self.selected, window, cx);
            }
            Does::Copy => {
                if let Some(text) = self.copy_of(&row, cx) {
                    crate::bounded::go(std::process::Command::new("wl-copy").arg("--").arg(text));
                    self.copied = true;
                }
                close_menu(self, window, cx);
            }
            Does::CopyText(text) => {
                crate::bounded::go(std::process::Command::new("wl-copy").arg("--").arg(text));
                self.copied = true;
                close_menu(self, window, cx);
            }
            Does::Dock(keep) | Does::Favourite(keep) => {
                let (Row::App(i) | Row::Tile(i)) = row else { return };
                let id = self.all[i].id.clone();
                if matches!(does, Does::Dock(_)) {
                    let list = actions::favourites_with(&self.pinned_ids(cx), &id, keep);
                    crate::settings::set(&["namios", "dock", "pinned"], serde_json::json!(list));
                    self.pinned = Some(list);
                } else {
                    let list = actions::favourites_with(&self.favourite_ids(cx), &id, keep);
                    if list.is_empty() {
                        crate::settings::unset(&["namios", "launcher", "favourites"]);
                    } else {
                        crate::settings::set(&["namios", "launcher", "favourites"], serde_json::json!(list));
                    }
                    self.favourites = Some(list);
                    let query = self.query(cx);
                    if query.is_empty() {
                        self.moved = false;
                        self.arrange(&query, cx);
                        if let Some(at) = self.rows.iter().position(|r| matches!(r, Row::Tile(t) if *t == i)) {
                            self.go(at, cx);
                        }
                    }
                }
                close_menu(self, window, cx);
            }
            Does::ShowInApps => {
                let page = match &row {
                    Row::App(i) | Row::Tile(i) => self.package_of_app(*i).map(|p| actions::app_page(&p)).unwrap_or_else(|| format!("find:{}", self.all[*i].name)),
                    Row::Package(p) => format!("app:{}", self.chosen(p).attr),
                    _ => format!("find:{}", self.query(cx)),
                };
                crate::niri::open_settings(&page);
                self.done = true;
                window.remove_window();
            }
            Does::Quit => {
                let (Row::App(i) | Row::Tile(i)) = row else { return };
                let theirs: Vec<u64> = self.windows.iter().filter(|w| self.entry_of(&w.app_id) == Some(i)).map(|w| w.id).collect();
                theirs.iter().for_each(|w| crate::niri::close_window(*w));
                self.done = true;
                window.remove_window();
            }
            Does::Remove(package) => {
                crate::niri::open_settings(&format!("remove:{}", package.strip_prefix("nixpkgs:").unwrap_or(&package)));
                self.done = true;
                window.remove_window();
            }
            Does::OpenWith => {
                let Row::File(path) = row else { return };
                cx.spawn(async move |this, cx| {
                    let ids = cx.background_executor().spawn(async move { openers_of(&path) }).await;
                    let _ = this.update(cx, |this, cx| {
                        let with: Vec<(String, String)> = ids.iter().filter_map(|id| this.all.iter().find(|e| e.id.eq_ignore_ascii_case(id)).map(|e| (e.id.clone(), e.name.clone()))).collect();
                        if let Some(menu) = this.menu.as_mut() {
                            menu.with = Some(with);
                            menu.lit = 0;
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Does::OpenWithApp(id) => {
                let Row::File(path) = row else { return };
                apps::open_with_id(&id, vec![std::path::PathBuf::from(path)]);
                self.done = true;
                window.remove_window();
            }
            Does::Trash => {
                let Row::File(path) = row else { return };
                crate::bounded::go(std::process::Command::new("gio").arg("trash").arg("--").arg(&path));
                self.files.retain(|f| *f != path);
                self.recent_files.retain(|f| *f != path);
                close_menu(self, window, cx);
                let query = self.query(cx);
                self.arrange(&query, cx);
            }
            Does::CloseWindow => {
                let Row::Window(id) = row else { return };
                crate::niri::close_window(id);
                self.windows.retain(|w| w.id != id);
                close_menu(self, window, cx);
                let query = self.query(cx);
                self.arrange(&query, cx);
            }
            Does::InstallFrom(address) => {
                let Row::Package(p) = row else { return };
                close_menu(self, window, cx);
                self.source.insert(p.attr.clone(), address);
                self.start(self.selected, window, cx);
            }
        }
        cx.notify();
    }

    fn group_step(&self, down: bool) -> Option<usize> {
        next_group(&self.rows, self.selected, down)
    }

    /// For a component that draws it (`search.results`).
    fn tell(&self, query: &str, cx: &App) {
        let mut group = "";
        let mut all = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            if let Row::Heading(text) = row {
                group = text;
                continue;
            }
            let app = match row {
                Row::App(e) | Row::Tile(e) => Some(self.all[*e].id.clone()),
                Row::Window(id) => self.windows.iter().find(|w| w.id == *id).map(|w| w.app_id.clone()),
                _ => None,
            };
            let mut one = serde_json::json!({
                "id": told_id(row),
                "name": self.name_of(row, cx),
                "about": self.about_of(row, query, cx),
                "kind": self.kind_of(row, query).unwrap_or_default(),
                "group": group,
                "symbol": self.symbol(row, cx),
                "selected": i == self.selected,
            });
            if let Some(app) = app {
                one["icon"] = format!("app:{app}").into();
            }
            all.push(one);
        }
        crate::component_desktop::set("search.text", query.to_string());
        crate::component_desktop::set("search.results", serde_json::Value::from(all).to_string());
    }

    /// One of the icons a component has.
    fn symbol(&self, row: &Row, cx: &App) -> &'static str {
        let named = match row {
            Row::App(_) | Row::Tile(_) | Row::Window(_) => "window",
            Row::File(path) => match file_kind(path) { "Folder" => "folder", "Image" => "image", _ => "file" },
            Row::Action(_, glyph, _) | Row::Page(_, glyph, _) => glyph,
            Row::Toggle(t) => toggle_label(*t, self.around, cx).1,
            Row::Command(c) => actions::command_said(*c).2,
            Row::Setting(found) => found.glyph(),
            Row::Timer(_) => "clock",
            Row::Component(r) => r.row.icon.as_str(),
            Row::More(..) | Row::Package(_) => "package",
            Row::Sum(..) => "calculator",
            _ => "search",
        };
        crate::component_tree::ICONS.iter().find(|i| **i == named).copied().unwrap_or(match row {
            Row::Component(_) => "plug",
            Row::Page(..) | Row::Setting(_) => "settings",
            _ => "zap",
        })
    }

    /// The favourites row counts as one row (Left/Right move within it).
    fn step(&self, down: bool) -> Option<usize> {
        let tile = |at: usize| matches!(self.rows.get(at), Some(Row::Tile(_)));
        let mut at = self.selected;
        loop {
            at = if down { at + 1 } else { at.checked_sub(1)? };
            match self.rows.get(at)? {
                Row::Heading(_) => continue,
                Row::Tile(_) if tile(self.selected) => continue,
                Row::Tile(_) => {
                    while at > 0 && tile(at - 1) {
                        at -= 1;
                    }
                    return Some(at);
                }
                _ => return Some(at),
            }
        }
    }

    fn nth(&self, n: usize) -> Option<usize> {
        self.rows.iter().enumerate().filter(|(_, r)| !matches!(r, Row::Heading(_))).nth(n).map(|(i, _)| i)
    }

    fn go(&mut self, index: usize, cx: &mut Context<Self>) {
        self.copied = false;
        self.selected = index;
        self.moved = true;
        self.asking = None;
        self.look_at_picked(cx);
        cx.notify();
    }

    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let count = self.actions(cx).len();
        let Some(menu) = self.menu.as_mut() else { return };
        match key {
            "escape" if !event.is_held => self.close_menu(window, cx),
            "k" if event.keystroke.modifiers.control || event.keystroke.modifiers.platform => self.close_menu(window, cx),
            "down" if menu.lit + 1 < count => {
                menu.lit += 1;
                cx.notify();
            }
            "up" if menu.lit > 0 => {
                menu.lit -= 1;
                cx.notify();
            }
            "enter" if !event.is_held => {
                let lit = menu.lit;
                if let Some(act) = self.actions(cx).into_iter().nth(lit) {
                    self.run(act.does, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.menu_key(event, window, cx);
            return;
        }
        let (key, control) = (event.keystroke.key.as_str(), event.keystroke.modifiers.control);
        let command = event.keystroke.modifiers.platform;
        // An Escape that closed another panel is never released here, so its repeats arrive here.
        if event.is_held && matches!(key, "escape" | "enter") {
            return;
        }
        let (next, before) = (self.step(true), self.step(false));
        let on_tile = matches!(self.rows.get(self.selected), Some(Row::Tile(_)));
        // A component has the favourites as it likes: each is a step, in both directions.
        let drawn = crate::component_screen::drawn_by(|s| s.search, cx).is_some();
        let empty = self.query(cx).is_empty();
        let beside = |down: bool| {
            let mut at = self.selected;
            loop {
                at = if down { at + 1 } else { at.checked_sub(1)? };
                if !matches!(self.rows.get(at)?, Row::Heading(_)) {
                    return Some(at);
                }
            }
        };
        if drawn && !control && !command {
            let to = match key {
                "down" => beside(true),
                "up" => beside(false),
                "right" if empty => beside(true),
                "left" if empty => beside(false),
                _ => None,
            };
            if let Some(at) = to {
                self.go(at, cx);
                return;
            }
        }
        let along = |at: Option<usize>| at.filter(|a| matches!(self.rows.get(*a), Some(Row::Tile(_))));
        match key {
            "escape" if self.asking.is_some() => {
                self.asking = None;
                cx.notify();
            }
            "escape" if !self.query(cx).is_empty() => self.search.update(cx, |s, cx| s.set(cx, "")),
            "escape" => {
                self.done = true;
                window.remove_window();
            }
            "enter" if command => self.reveal(self.selected, window),
            "enter" if control => self.start_other(self.selected, window, cx),
            "enter" => self.start(self.selected, window, cx),
            "k" if control || command => if !drawn { self.open_menu(window, cx) },
            "tab" => {
                if let Some(at) = self.group_step(!event.keystroke.modifiers.shift) {
                    self.go(at, cx);
                }
            }
            "c" if (control || command) && !self.search.read(cx).has_selection() => {
                if let Some(text) = self.rows.get(self.selected).and_then(|r| self.copy_of(r, cx)) {
                    crate::bounded::go(std::process::Command::new("wl-copy").arg("--").arg(text));
                    self.copied = true;
                    cx.notify();
                    cx.stop_propagation();
                }
            }
            "down" if next.is_some() => self.go(next.unwrap_or_default(), cx),
            "up" if before.is_some() => self.go(before.unwrap_or_default(), cx),
            "right" if on_tile && along(Some(self.selected + 1)).is_some() => self.go(self.selected + 1, cx),
            "left" if on_tile && along(self.selected.checked_sub(1)).is_some() => self.go(self.selected - 1, cx),
            "n" if control && next.is_some() => self.go(next.unwrap_or_default(), cx),
            "p" if control && before.is_some() => self.go(before.unwrap_or_default(), cx),
            // Ctrl only: Super+number switches workspaces.
            digit if control && digit.len() == 1 && ("1"..="9").contains(&digit) => {
                if let Some(at) = self.nth(digit.parse::<usize>().unwrap_or(1) - 1) {
                    self.start(at, window, cx);
                }
            }
            letter if (control || command) && letter.len() == 1 && letter.chars().all(|c| c.is_ascii_alphabetic()) => {
                let said = format!("Ctrl {}", letter.to_uppercase());
                if let Some(act) = self.actions(cx).into_iter().find(|a| a.keys == Some(said.as_str())) {
                    cx.stop_propagation();
                    self.run(act.does, window, cx);
                }
            }
            _ => {}
        }
    }

    fn icon(&self, row: &Row, cx: &App) -> AnyElement {
        let quiet = color::muted();
        let plain = |glyph: &str| div().size(px(24.)).flex().flex_none().items_center().justify_center().child(icons::glyph(glyph, 18., quiet)).into_any_element();
        let tile = |glyph: &str| div().size(px(24.)).flex().flex_none().items_center().justify_center().rounded(crate::look::round(6.)).bg(rgb(color::accent_fill())).child(icons::glyph(glyph, 14., color::on_accent())).into_any_element();
        match row {
            Row::App(i) | Row::Tile(i) => app_icon(&self.all[*i], 24.),
            Row::Window(id) => match self.windows.iter().find(|w| w.id == *id).and_then(|w| self.entry_of(&w.app_id)) {
                Some(i) => app_icon(&self.all[i], 24.),
                None => plain("window"),
            },
            Row::File(path) => {
                let soft = |glyph: &str, fill: gpui::Rgba| div().size(px(24.)).flex().flex_none().items_center().justify_center().rounded(crate::look::round(5.)).bg(fill).child(icons::glyph(glyph, 16., color::accent())).into_any_element();
                match file_kind(path) {
                    "Folder" => div().size(px(24.)).flex().flex_none().items_center().justify_center().child(icons::glyph("folder", 22., color::accent())).into_any_element(),
                    "Image" => soft("image", rgba((color::accent() << 8) | 0x38)),
                    _ => soft("text", crate::surface::well(0x14)),
                }
            }
            Row::Action(_, glyph, _) => tile(glyph),
            Row::Toggle(t) => tile(toggle_label(*t, self.around, cx).1),
            Row::Command(c) => tile(actions::command_said(*c).2),
            Row::Page(_, glyph, _) => plain(glyph),
            Row::Setting(found) => plain(found.glyph()),
            Row::Timer(_) => plain("clock"),
            Row::Suggestion(_) | Row::Web(..) => plain("search"),
            Row::Component(r) => plain(crate::component_tree::ICONS.iter().find(|i| **i == r.row.icon).unwrap_or(&"plug")),
            Row::More(..) => plain("bag"),
            Row::Package(p) => match &p.icon {
                Some(path) => div().size(px(24.)).flex().flex_none().child(img(crate::pictures::sharp(path, 24.)).size(px(24.))).into_any_element(),
                None => div().size(px(24.)).flex().flex_none().items_center().justify_center().rounded(crate::look::round(6.)).border_1().border_dashed().border_color(rgb(color::faint())).child(icons::glyph("plus", 12., quiet)).into_any_element(),
            },
            Row::Sum(..) | Row::Heading(_) => plain("calculator"),
        }
    }
}

impl Launcher {
    fn name_of(&self, row: &Row, cx: &App) -> String {
        match row {
            Row::App(i) | Row::Tile(i) => self.all[*i].name.clone(),
            Row::Window(id) => self.windows.iter().find(|w| w.id == *id).map(|w| if w.title.is_empty() { self.app_name(w) } else { w.title.clone() }).unwrap_or_default(),
            Row::File(path) => path.rsplit('/').next().unwrap_or(path).to_string(),
            Row::Sum(value, _) => value.clone(),
            Row::Timer(secs) => format!("Timer for {}", crate::island::length_said(*secs)),
            Row::Suggestion(text) => text.clone(),
            Row::Component(r) => r.row.title.clone(),
            Row::Page(name, ..) => name.to_string(),
            Row::Action(_, _, which) if self.asking == Some(*which) => format!("{}?", action_name(*which)),
            Row::Action(_, _, which) => action_name(*which).to_string(),
            Row::Toggle(t) => toggle_label(*t, self.around, cx).0,
            Row::Command(c) => actions::command_said(*c).0.to_string(),
            Row::Setting(found) => found.said().0.to_string(),
            Row::Web(label, ..) => label.clone(),
            Row::Package(p) => p.name.clone(),
            Row::More(1, true) => "1 app or tool".into(),
            Row::More(n, true) => format!("{n} apps and tools"),
            Row::More(0, false) => "More in Apps…".into(),
            Row::More(n, false) => format!("{n} more in Apps…"),
            Row::Heading(text) => text.to_string(),
        }
    }

    fn about_of(&self, row: &Row, query: &str, cx: &App) -> String {
        match row {
            Row::App(i) | Row::Tile(i) => match self.windows_count(*i) {
                0 => self.all[*i].about.clone(),
                1 => "1 window open".into(),
                n => format!("{n} windows open"),
            },
            Row::Window(id) => self.windows.iter().find(|w| w.id == *id).map(|w| if w.minimized { format!("{} · Minimized", self.app_name(w)) } else { self.app_name(w) }).unwrap_or_default(),
            Row::File(path) => {
                let home = std::env::var("HOME").unwrap_or_default();
                let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
                let folder = folder.replacen(&home, "~", 1);
                let lower = file.to_lowercase();
                let inside = !query.is_empty() && !query.to_lowercase().split_whitespace().all(|w| lower.contains(w));
                if inside { format!("Contains “{query}” · {folder}") } else { folder }
            }
            Row::Timer(_) => "Counts down in the menu bar".into(),
            Row::Action(..) if matches!(row, Row::Action(_, _, w) if self.asking == Some(*w)) => "Open apps will quit. Press Enter again to confirm.".into(),
            Row::Toggle(t) => toggle_label(*t, self.around, cx).2.to_string(),
            Row::Command(c) => actions::command_said(*c).1.to_string(),
            Row::Setting(found) => {
                let state = match self.switch_of(*found) {
                    Some(on) => Some(if on { "On".to_string() } else { "Off".to_string() }),
                    None => found.setting().zip(self.file_now.as_ref()).and_then(|(s, file)| found_settings::value_said(s, file)),
                };
                match state {
                    Some(state) => format!("{} · {state}", found.place()),
                    None => found.place(),
                }
            }
            Row::Package(p) => p.line.clone(),
            Row::Component(r) => [r.row.value.as_str(), &r.row.detail].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" · "),
            Row::More(_, true) => format!("Matching “{query}” in Apps"),
            _ => String::new(),
        }
    }

    fn kind_of(&self, row: &Row, query: &str) -> Option<String> {
        Some(match row {
            Row::App(_) | Row::Tile(_) => "App".into(),
            Row::Window(_) => "Window".into(),
            Row::File(path) => match self.recent_at.get(path).filter(|t| query.is_empty() && **t > 0) {
                Some(then) => actions::ago(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64), *then),
                None => file_kind(path).into(),
            },
            Row::Page(..) | Row::Setting(_) => "Setting".into(),
            Row::Action(..) | Row::Toggle(_) | Row::Command(_) => "Command".into(),
            Row::Suggestion(_) | Row::Web(..) => "Web".into(),
            Row::Component(r) => r.name.clone(),
            Row::Timer(_) => "Timer".into(),
            _ => return None,
        })
    }

    fn global_key(row: &Row) -> Option<String> {
        matches!(row, Row::Command(_) | Row::Toggle(_) | Row::Action(..)).then(|| crate::app_menu::key_for_action(|a| actions::is_bound_to(row, a))).flatten()
    }

    fn install_hint(&self, i: usize, package: &Package) -> AnyElement {
        let p = self.chosen(package);
        let quiet = color::muted();
        let busy = |label: &str, turning: bool| {
            div().flex().flex_none().items_center().gap(px(6.)).text_size(px(text::META)).text_color(rgb(quiet))
                .child(crate::motion::spinner(gpui::ElementId::NamedInteger("installing".into(), i as u64), 12., color::text(), turning))
                .child(label.to_string())
                .into_any_element()
        };
        let plain = |label: String, tone: u32| div().flex_none().text_size(px(text::META)).text_color(rgb(tone)).child(label).into_any_element();
        match store::going(&p.attr) {
            Some(Going::Waiting) => busy("Waiting…", false),
            Some(Going::Installing) => busy("Installing…", true),
            Some(Going::Done) => plain("Installed".into(), quiet),
            None | Some(Going::Failed(_)) if crate::online::offline() => plain(crate::online::now().short().unwrap_or_default().to_string(), color::faint()),
            Some(Going::Failed(_)) => plain("Couldn't Install".into(), color::bad()),
            None => plain(p.origin.name().to_string(), quiet),
        }
    }

    fn heading(i: usize, text: &'static str) -> gpui::Stateful<gpui::Div> {
        div().id(i).flex_none().h(px(HEADING)).flex().items_end().px(px(10.)).pb(px(4.)).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child(text)
    }

    fn line(&self, i: usize, row: &Row, query: &str, width: f32, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        if let Row::Heading(text) = row {
            return Self::heading(i, text);
        }
        let on = i == self.selected;
        let number = self.rows[..i].iter().filter(|r| !matches!(r, Row::Heading(_))).count();
        let numbered = self.ctrl && number < 9;
        let kind: Option<AnyElement> = match row {
            _ if numbered => Some(chip(&format!("Ctrl {}", number + 1), false).into_any_element()),
            Row::Package(p) => Some(self.install_hint(i, p)),
            _ => self.kind_of(row, query).map(|k| div().flex_none().text_size(px(text::META)).text_color(rgb(color::muted())).child(k).into_any_element()),
        };
        let about = self.about_of(row, query, cx);
        div()
            .id(i)
            .h(px(ROW))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(10.))
            .rounded(crate::look::round(ROW_RADIUS))
            .cursor_pointer()
            .press()
            .when(on, |d| d.bg(picked()))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.selected != i {
                    this.go(i, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.start(i, window, cx)))
            .child(self.icon(row, cx))
            .child(div().flex_none().max_w(px(width * 0.55)).min_w_0().flex().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(crate::tip::cut(self.name_of(row, cx))))
            .child(div().flex_1().min_w_0().flex().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).when(!about.is_empty(), |d| d.child(crate::tip::cut(about))))
            .when_some(Self::global_key(row), |d, k| d.child(chip(&k, false)))
            .children(kind)
    }

    fn tile(&self, i: usize, entry: usize, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let on = i == self.selected;
        let app = &self.all[entry];
        div()
            .id(i)
            .w(px(width))
            .h(px(TILES))
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .px(px(4.))
            .rounded(crate::look::round(crate::look::shape::CONTROL))
            .cursor_pointer()
            .press()
            .when(on, |d| d.bg(picked()))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.selected != i {
                    this.go(i, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.start(i, window, cx)))
            .child(app_icon(app, 40.))
            .child(div().w_full().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_center().truncate().child(app.name.clone()))
            .into_any_element()
    }

    fn answer_card(&self, i: usize, value: &str, query: &str, cx: &mut Context<Self>) -> AnyElement {
        let on = i == self.selected;
        let card = calc::card(query).unwrap_or(calc::Card { asked: query.to_string(), asked_in: None, answer: value.to_string(), answer_in: None });
        let side = |figure: String, unit: Option<String>| {
            let long = figure.chars().count();
            let size = if long <= 10 { 34. } else if long <= 14 { 26. } else { 20. };
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .child(div().max_w_full().font_family("Geist Mono").text_size(px(size)).line_height(px(size * 1.2)).font_weight(FontWeight::MEDIUM).truncate().child(figure))
                .when_some(unit, |d, u| d.child(div().flex_none().text_size(px(text::META)).text_color(rgb(color::muted())).bg(crate::surface::well(0x0f)).rounded(crate::look::round(10.)).px(px(10.)).py(px(2.)).child(u)))
        };
        div()
            .id(i)
            .mx(px(2.))
            .h(px(ANSWER))
            .flex()
            .flex_none()
            .items_center()
            .rounded(crate::look::round(crate::look::shape::CONTROL))
            .bg(if on { picked() } else { crate::surface::well(0x0a) })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.start(i, window, cx)))
            .child(side(card.asked, card.asked_in))
            .child(div().w(px(48.)).flex_none().flex().justify_center().child(icons::glyph("arrow", 24., color::muted())))
            .child(side(card.answer, card.answer_in))
            .into_any_element()
    }

    fn pane(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.rows.get(self.selected)? {
            Row::Package(p) => Some(self.install_pane(p, cx)),
            Row::File(path) => {
                let about = self.previews.get(path)?.clone()?;
                matches!(about.shown, preview::Shown::Picture(_) | preview::Shown::Lines(_)).then(|| self.file_pane(path, about))
            }
            _ => None,
        }
    }

    fn pane_width() -> f32 {
        WIDTH - LIST_BESIDE - 1. - 2.
    }

    fn install_pane(&self, p: &Package, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.chosen(p);
        let quiet = color::muted();
        let picture = match &p.icon {
            Some(path) => img(crate::pictures::sharp(path, 52.)).size(px(52.)).into_any_element(),
            None => div().size(px(52.)).flex().items_center().justify_center().rounded(crate::look::round(12.)).bg(crate::surface::well(0x0f)).child(icons::glyph(if p.app { "apps" } else { "terminal" }, 26., quiet)).into_any_element(),
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(div().flex_none().child(picture))
            .child(div().flex().flex_col().gap(px(3.)).min_w_0().child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(p.name.clone())).when(!p.line.is_empty(), |d| d.child(div().text_size(px(text::CALLOUT)).text_color(rgb(quiet)).line_clamp(3).child(p.line.clone()))));
        let all = sources(p);
        let picker = (all.len() > 1).then(|| {
            let pills = all.into_iter().enumerate().map(|(n, (address, origin))| {
                let on = address == chosen.attr;
                let attr = p.attr.clone();
                div()
                    .id(("launcher-source", n))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(crate::look::round(7.))
                    .text_size(px(text::META))
                    .cursor_pointer()
                    .when(on, |d| d.bg(rgb(color::accent_fill())).text_color(rgb(color::on_accent())).font_weight(FontWeight::MEDIUM))
                    .when(!on, |d| d.bg(crate::surface::well(0x12)).text_color(rgb(color::text())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.source.insert(attr.clone(), address.clone());
                        cx.notify();
                    }))
                    .child(origin.name())
            });
            div().flex().flex_col().gap(px(6.)).child(div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(quiet)).child("Source")).child(div().flex().flex_wrap().gap(px(6.)).children(pills))
        });
        let mut facts: Vec<(&str, String)> = Vec::new();
        if !chosen.version.is_empty() {
            facts.push(("Version", chosen.version.clone()));
        }
        if let Some(license) = &chosen.license {
            facts.push(("Licence", license.clone()));
        }
        if picker.is_none() {
            facts.push(("Source", chosen.origin.name().to_string()));
        }
        facts.push(("For", "Just Me".into()));
        let facts = div().flex().flex_col().gap(px(8.)).text_size(px(text::CALLOUT)).children(facts.into_iter().map(|(label, value)| {
            div().flex().child(div().w(px(70.)).flex_none().text_color(rgb(quiet)).child(label)).child(div().flex_1().min_w_0().line_clamp(2).child(value))
        }));
        let written = chosen.attr.clone();
        let line = if chosen.aur() { format!("Built on this computer. Adds {written} to your user.nami. You can undo it in History.") } else { format!("Adds {written} to your user.nami. You can undo it in History.") };
        div()
            .id("install-pane")
            .w(px(Self::pane_width()))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(22.))
            .py(px(20.))
            .overflow_hidden()
            .child(head)
            .children(picker)
            .child(facts)
            .child(div().text_size(px(text::META)).text_color(rgb(quiet)).line_height(px(18.)).child(line))
            .into_any_element()
    }

    fn file_pane(&self, path: &str, about: preview::About) -> AnyElement {
        let inner = Self::pane_width() - 40.;
        let home = std::env::var("HOME").unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        let folder = path.rsplit_once('/').map_or(String::new(), |(f, _)| f.replacen(&home, "~", 1));
        let shown = match &about.shown {
            preview::Shown::Picture(picture) => img(picture.clone()).size_full().rounded(crate::look::round(crate::look::shape::CONTROL)).object_fit(gpui::ObjectFit::Contain).into_any_element(),
            preview::Shown::Lines(lines) => div()
                .size_full()
                .p(px(10.))
                .flex()
                .flex_col()
                .font_family("Geist Mono")
                .text_size(px(text::CAPTION))
                .line_height(px(15.))
                .text_color(rgb(color::text()))
                .children(lines.iter().map(|l| div().whitespace_nowrap().overflow_hidden().child(if l.is_empty() { " ".to_string() } else { l.clone() })))
                .into_any_element(),
            preview::Shown::Icon => icons::glyph(about.glyph, 56., color::muted()).into_any_element(),
        };
        let stage = div().w(px(inner)).h(px(PREVIEW_PICTURE)).flex().flex_none().items_center().justify_center().rounded(crate::look::round(crate::look::shape::CONTROL)).bg(crate::surface::well(0x0f)).overflow_hidden().child(shown);
        let mut facts = vec![("Where", folder)];
        facts.extend(about.facts.iter().map(|(l, v)| (*l, v.clone())));
        div()
            .id("preview")
            .w(px(Self::pane_width()))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(20.))
            .overflow_hidden()
            .child(stage)
            .child(div().flex().flex_col().gap(px(2.)).w(px(inner)).child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(name)).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(about.kind.clone())))
            .child(div().flex().flex_col().gap(px(6.)).w(px(inner)).text_size(px(text::META)).children(facts.into_iter().map(|(label, value)| {
                div().flex().gap(px(10.)).child(div().w(px(70.)).flex_none().text_color(rgb(color::muted())).child(label.to_string())).child(div().flex_1().min_w_0().line_clamp(3).child(value))
            })))
            .into_any_element()
    }

    fn footer(&self, cx: &App) -> gpui::Div {
        let row = self.rows.get(self.selected).filter(|r| !matches!(r, Row::Heading(_)));
        let facts = row.map(|r| self.facts(r, cx));
        let typed = !self.query(cx).is_empty();
        let status = match row {
            _ if self.copied => "Copied".to_string(),
            _ if !typed => "Arrows move · Tab goes to the next group".to_string(),
            Some(Row::Package(p)) => match store::going(&self.chosen(p).attr) {
                Some(Going::Waiting) => "Waiting to install".into(),
                Some(Going::Installing) => "Installing…".into(),
                Some(Going::Done) => "Installed".into(),
                _ if crate::online::offline() => crate::online::now().short().unwrap_or_default().to_string(),
                Some(Going::Failed(_)) => "Couldn't install".into(),
                None => "Not installed".into(),
            },
            Some(Row::Sum(..)) => "Also: 15% of 80, 3 ft in cm, 72f".to_string(),
            _ => results_said(&self.rows),
        };
        let enter = row.zip(facts.as_ref()).and_then(|(r, f)| actions::enter_said(r, f));
        let open = self.menu.is_some();
        div()
            .flex()
            .flex_none()
            .h(px(FOOTER))
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .border_t_1()
            .border_color(color::hairline())
            .text_size(px(text::META))
            .text_color(rgb(color::muted()))
            .child(div().flex_1().min_w_0().flex().child(crate::tip::cut(status)))
            .when_some(enter, |d, e| {
                d.child(div().flex_none().max_w(px(280.)).flex().text_color(rgb(color::text())).font_weight(FontWeight::MEDIUM).child(crate::tip::cut(e)))
                    .child(chip("Enter", false))
                    .child(div().flex_none().w(px(1.)).h(px(16.)).bg(color::hairline()))
            })
            .child(div().flex_none().when(open, |d| d.text_color(rgb(color::text())).font_weight(FontWeight::MEDIUM)).child("Actions"))
            .child(chip(&keys_said("Ctrl K", cx), open))
    }

    fn menu_height(&self, cx: &App) -> f32 {
        let acts = self.actions(cx);
        let lines = acts.iter().filter(|a| a.apart).count() as f32;
        30. + acts.len().max(1) as f32 * MENU_ROW + lines * 9. + 6. + 1. + 36. + 2.
    }

    fn menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let acts = self.actions(cx);
        let title = if menu.with.is_some() { "Open With".to_string() } else { self.rows.get(self.selected).map(|r| self.name_of(r, cx)).unwrap_or_default() };
        let mut lines: Vec<AnyElement> = Vec::new();
        for (n, a) in acts.iter().enumerate() {
            if a.apart && n > 0 {
                lines.push(div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(color::hairline()).into_any_element());
            }
            let does = a.does.clone();
            lines.push(
                div()
                    .id(("launcher-action", n))
                    .h(px(MENU_ROW))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .rounded(crate::look::round(7.))
                    .text_size(px(text::CALLOUT))
                    .cursor_pointer()
                    .when(n == menu.lit, |d| d.bg(picked()))
                    .when(a.danger, |d| d.text_color(rgb(color::bad())))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(menu) = this.menu.as_mut()
                            && menu.lit != n
                        {
                            menu.lit = n;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.run(does.clone(), window, cx)))
                    .child(div().flex_1().min_w_0().flex().when(n == 0, |d| d.font_weight(FontWeight::MEDIUM)).child(crate::tip::cut(a.label.clone())))
                    .when_some(a.keys, |d, k| d.child(chip(&keys_said(k, cx), false)))
                    .into_any_element(),
            );
        }
        if lines.is_empty() {
            lines.push(div().h(px(MENU_ROW)).flex().items_center().px(px(8.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(if menu.with.is_some() { "No Apps" } else { "No Actions" }).into_any_element());
        }
        let panel = div()
            .id("launcher-actions")
            .absolute()
            .right(px(10.))
            .bottom(px(FOOTER + 8.))
            .w(px(MENU_WIDTH))
            .flex()
            .flex_col()
            .rounded(crate::look::round(crate::look::shape::MENU))
            .border_1()
            .border_color(color::hairline())
            .bg(rgb(color::panel()))
            .shadow(crate::look::material(crate::look::Depth::Panel))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().pt(px(10.)).px(px(14.)).pb(px(4.)).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child(crate::tip::cut(title)))
            .child(div().px(px(6.)).pb(px(6.)).flex().flex_col().children(lines))
            .child(div().h(px(1.)).bg(color::hairline()))
            .child(div().h(px(36.)).flex().items_center().px(px(10.)).text_size(px(text::CALLOUT)).child(menu.filter.clone()));
        Some(if crate::motion::reduced() {
            panel.into_any_element()
        } else {
            panel
                .with_animation(gpui::ElementId::NamedInteger("launcher-actions-in".into(), menu.count), Animation::new(crate::motion::ms(crate::motion::PANEL_IN)).with_easing(crate::motion::ease_out()), |el, t| el.opacity(t).bottom(px(FOOTER + 8. - 4. * (1. - t))))
                .into_any_element()
        })
    }
}

fn results_said(rows: &[Row]) -> String {
    let only_beyond = rows.iter().all(|r| matches!(r, Row::Web(..) | Row::More(..) | Row::Heading(_)));
    match rows.iter().filter(|r| !matches!(r, Row::Heading(_))).count() {
        _ if only_beyond => "No results".into(),
        1 => "1 result".into(),
        n => format!("{n} results"),
    }
}

/// The terminal waits for Enter after the command so the output can be read.
fn run_in_terminal(command: &[String]) -> std::io::Result<()> {
    let terminal = std::env::var("TERMINAL").ok().filter(|t| !t.is_empty() && !t.ends_with("ghostty")).unwrap_or_else(|| "ghostty".into());
    let script = r#""$@"; printf '\n(Press Enter to close)'; read -r _"#;
    let mut cmd = std::process::Command::new(terminal);
    cmd.args(["-e", "sh", "-c", script, "sh"]).args(command);
    if let Some(home) = std::env::var_os("HOME") {
        cmd.current_dir(home);
    }
    crate::bounded::go(&mut cmd).then_some(()).ok_or_else(|| std::io::Error::other("no terminal"))
}

/// Manually, not just via quiet hours.
fn dnd_on(cx: &App) -> bool {
    cx.global::<crate::notifications::Shared>().0.read(cx).focus.is_some_and(|f| !f.hours)
}

fn toggle_label(toggle: Toggle, around: Around, cx: &App) -> (String, &'static str, &'static str) {
    match toggle {
        Toggle::Wifi if around.wifi == Some(true) => ("Turn Wi-Fi Off".into(), "wifi", "Wi-Fi"),
        Toggle::Wifi => ("Turn Wi-Fi On".into(), "wifi", "Wi-Fi"),
        Toggle::Bluetooth if around.bluetooth == Some(true) => ("Turn Bluetooth Off".into(), "bluetooth", "Bluetooth"),
        Toggle::Bluetooth => ("Turn Bluetooth On".into(), "bluetooth", "Bluetooth"),
        Toggle::Trash => ("Empty Trash".into(), "trash", "Files asks first"),
        Toggle::Quiet if dnd_on(cx) => ("Turn Off Do Not Disturb".into(), "moon", "Notifications"),
        Toggle::Quiet => ("Turn On Do Not Disturb".into(), "moon", "Notifications"),
        Toggle::Dark if color::DARK.load(std::sync::atomic::Ordering::Relaxed) => ("Switch to Light Mode".into(), "sun", "Appearance"),
        Toggle::Dark => ("Switch to Dark Mode".into(), "moon", "Appearance"),
    }
}

fn flip(toggle: Toggle, around: Around, cx: &mut App) {
    let run = |program: &str, args: &[&str]| {
        crate::bounded::go(std::process::Command::new(program).args(args));
    };
    match toggle {
        Toggle::Wifi => run("nmcli", &["radio", "wifi", if around.wifi == Some(true) { "off" } else { "on" }]),
        Toggle::Bluetooth => run("bluetoothctl", &["power", if around.bluetooth == Some(true) { "off" } else { "on" }]),
        Toggle::Trash => crate::trash::empty(),
        Toggle::Quiet => crate::focus::toggle(cx),
        Toggle::Dark => {
            let dark = !color::DARK.load(std::sync::atomic::Ordering::Relaxed);
            crate::controls::set_dark(dark);
            crate::settings::set(&["namios", "appearance", "look"], serde_json::json!(if dark { "dark" } else { "light" }));
        }
    }
}

fn open_address(address: &str) {
    crate::bounded::go(std::process::Command::new("xdg-open").arg(address));
}

pub fn show_in_files(path: &str) {
    let path = path.to_string();
    std::thread::spawn(move || {
        let address: String = path.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let asked = crate::bounded::output(
            std::process::Command::new("gdbus").args(["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1", "--method", "org.freedesktop.FileManager1.ShowItems"]).arg(format!("['file://{address}']")).arg(""),
            Duration::from_secs(5),
        );
        if !asked.is_some_and(|o| o.status.success()) {
            open_address(std::path::Path::new(&path).parent().map_or("/", |p| p.to_str().unwrap_or("/")));
        }
    });
}

/// Drives the launcher for screenshots (`nami-desktop launcher look <what>`, debug builds).
pub fn look_told(said: &str, cx: &mut App) {
    let Some(window) = cx.try_global::<Open>().and_then(|o| o.0) else { return };
    let said = said.to_string();
    let _ = window.update(cx, |this, window, cx| match said.split_once(' ').unwrap_or((said.as_str(), "")) {
        ("type", text) => this.search.update(cx, |s, cx| s.set(cx, text)),
        ("down", _) => {
            if let Some(at) = this.step(true) {
                this.go(at, cx);
            }
        }
        ("tab", _) => {
            if let Some(at) = this.group_step(true) {
                this.go(at, cx);
            }
        }
        ("actions", _) => this.open_menu(window, cx),
        _ => {}
    });
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.query(cx);
        if let Some(at) = self.typed_at.take().filter(|_| timing()) {
            let (built, q, rows) = (at.elapsed(), query.clone(), self.rows.len());
            window.on_next_frame(move |_, _| eprintln!("launcher: “{q}”: {rows} lines built in {:.1} ms, drawn in {:.1} ms", built.as_secs_f64() * 1000., at.elapsed().as_secs_f64() * 1000.));
        }
        if let Some(drawn) = crate::component_screen::drawn_by(|s| s.search, cx) {
            self.tell(&query, cx);
            return div()
                .size_full()
                .relative()
                .bg(rgba(crate::surface::DIM))
                .on_key_down(cx.listener(Self::key))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
                // What's typed goes through the field, with its keys, its paste and its input method.
                .child(div().absolute().top_0().left_0().w(px(300.)).h(px(FIELD)).opacity(0.).child(self.search.clone()))
                .child(drawn.placed(true, cx))
                .into_any_element();
        }
        let screen = window.viewport_size();
        let tall = HEIGHT.min(f32::from(screen.height) / crate::look::scale() - 48.).max(160.);
        let pane = self.pane(cx);
        let list_width = if pane.is_some() { LIST_BESIDE } else { WIDTH - 2. };
        let inner = list_width - 2. * LIST_SIDE;
        // Whole pixels: images at fractional sizes render blurry.
        let tile_width = ((inner - 4. - 6. * (FAVOURITES as f32 - 1.)) / FAVOURITES as f32).floor();
        let mut lines: Vec<AnyElement> = Vec::new();
        let mut i = 0;
        while i < self.rows.len() {
            if matches!(self.rows[i], Row::Tile(_)) {
                let mut tiles = Vec::new();
                while let Some(Row::Tile(entry)) = self.rows.get(i) {
                    tiles.push(self.tile(i, *entry, tile_width, cx));
                    i += 1;
                }
                lines.push(div().flex().flex_none().h(px(TILES)).gap(px(6.)).px(px(2.)).children(tiles).into_any_element());
                continue;
            }
            let row = self.rows[i].clone();
            lines.push(match &row {
                Row::Sum(value, _) => self.answer_card(i, value, &query, cx),
                _ => self.line(i, &row, &query, list_width, cx).into_any_element(),
            });
            i += 1;
        }
        let typed = !query.trim().is_empty();
        // Apps to install are results too: "No results" only when there's nothing but the web.
        let only_beyond = typed && self.rows.iter().all(|r| matches!(r, Row::Web(..) | Row::More(..) | Row::Heading(_)));
        if only_beyond && !self.rows.is_empty() {
            lines.insert(
                0,
                div().flex().flex_none().items_center().gap(px(8.)).h(px(34.)).px(px(10.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(icons::glyph("search", 16., color::faint())).child(crate::tip::cut(format!("No results for “{}”", query.trim()))).into_any_element(),
            );
        }
        let list = div()
            .id("found")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(list_width))
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.found)
            .pt(px(LIST_TOP))
            .px(px(LIST_SIDE))
            .pb(px(LIST_BOTTOM))
            .children(lines)
            .when(self.rows.is_empty(), |d| d.h(px(80.)).items_center().justify_center().text_color(rgb(color::muted())).child("Search apps, files, settings and commands"));
        let least = self.menu.as_ref().map(|_| (FIELD + self.menu_height(cx) + FOOTER + 16.).min(tall));
        let menu = self.menu_view(cx);
        let footer = self.footer(cx);
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .bg(rgba(crate::surface::DIM))
            .on_key_down(cx.listener(Self::key))
            .on_modifiers_changed(cx.listener(|this, e: &gpui::ModifiersChangedEvent, _, cx| {
                if this.ctrl != e.modifiers.control {
                    this.ctrl = e.modifiers.control;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child(
                crate::surface::sheet_round("panel", RADIUS, cx)
                    .relative()
                    .mt(crate::surface::middle_top(window, tall))
                    .w(px(WIDTH))
                    .max_h(px(tall))
                    .when_some(least, |d, least| d.min_h(px(least)))
                    .flex()
                    .flex_col()
                    .child(div().flex().flex_none().h(px(FIELD)).items_center().gap(px(12.)).px(px(18.)).border_b_1().border_color(color::hairline()).child(icons::glyph("search", 18., color::muted())).child(div().flex_1().min_w_0().child(self.search.clone())))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_shrink(1.)
                            .min_h_0()
                            .when(pane.is_some(), |d| d.min_h(px(PANE_LEAST.min(tall - FIELD - FOOTER - 4.))))
                            .child(div().relative().flex().flex_none().min_h_0().child(list).children(crate::look::scroll_edge(&self.found, crate::look::Edge::Top, crate::surface::panel_fill(cx))))
                            .when_some(pane, |d, pane| d.child(div().flex_none().w(px(1.)).bg(color::hairline())).child(pane)),
                    )
                    .child(footer)
                    .children(menu),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::test_entry;

    fn all() -> Vec<Entry> {
        vec![test_entry("Remmina", ""), test_entry("Sound Recorder", ""), test_entry("Settings", "sound;display;"), test_entry("Logs", ""), test_entry("Firefox", ""), test_entry("Sleep Timer", "")]
    }

    fn ranked_here(all: &[Entry], query: &str) -> Vec<(u32, Row)> {
        ranked(all, query, &HashMap::new(), &|_| true)
    }

    fn top(query: &str) -> String {
        let all = all();
        match ranked_here(&all, query).first().map(|r| &r.1) {
            Some(Row::App(i)) => all[*i].name.clone(),
            Some(Row::Page(name, ..)) => format!("page {name}"),
            Some(Row::Action(name, ..)) => format!("do {name}"),
            Some(Row::Toggle(t)) => format!("turn {t:?}"),
            Some(Row::Command(c)) => format!("command {c:?}"),
            Some(Row::Setting(f)) => format!("setting {}", f.said().0),
            _ => "nothing".to_string(),
        }
    }

    #[test]
    fn a_letter_or_two_does_nothing_to_the_computer() {
        for query in ["r", "re", "s", "sh", "sl", "l", "lo", "p", "po", "do", "da", "cl", "wi"] {
            assert!(!ranked_here(&all(), query).iter().any(|r| matches!(r.1, Row::Action(..) | Row::Toggle(_) | Row::Command(_))), "{query}");
        }
        assert_eq!(top("re"), "Remmina");
        assert_eq!(top("log"), "Logs");
    }

    #[test]
    fn what_it_is_called_is_what_is_meant() {
        assert_eq!(top("sound"), "page Sound");
        assert_eq!(top("sou"), "Sound Recorder");
        assert_eq!(top("displays"), "page Displays");
        assert_eq!(top("disp"), "page Displays");
        assert_eq!(top("wifi"), "page Wi-Fi & Network");
        assert_eq!(top("wi-fi"), "page Wi-Fi & Network");
        assert_eq!(top("mouse"), "page Keyboard & Mouse");
        assert_eq!(top("timezone"), "page Date & Time");
        assert_eq!(top("storage"), "page Storage");
        assert_eq!(top("settings"), "Settings");
        assert_eq!(top("fir"), "Firefox");
        assert_eq!(top("restart"), "do Restart");
        assert_eq!(top("reboot"), "do Restart");
        assert_eq!(top("shutdown"), "do Shut Down");
        assert_eq!(top("shut down"), "do Shut Down");
        assert_eq!(top("logout"), "do Log Out");
        assert_eq!(top("suspend"), "do Sleep");
        assert_eq!(top("sleep"), "do Sleep");
        assert_eq!(top("lock"), "do Lock");
        assert_eq!(top("lock screen"), "do Lock");
        assert_eq!(top("dark"), "turn Dark");
        assert_eq!(top("light"), "turn Dark");
        assert_eq!(top("dnd"), "turn Quiet");
        assert_eq!(top("do not"), "turn Quiet");
        assert_eq!(top("disturb"), "turn Quiet");
        assert_eq!(top("quiet"), "turn Quiet");
        assert_eq!(top("notifications"), "page Notifications");
        assert_eq!(top("theme"), "page Appearance");
        assert_eq!(top("clipboard"), "command Clipboard");
        assert_eq!(top("screenshot"), "command Screenshot");
        assert_eq!(top("take screenshot"), "command Screenshot");
        assert_eq!(top("window layout"), "command Layout");
        assert_eq!(top("tiling"), "command Layout");
    }

    #[test]
    fn a_window_by_its_title() {
        assert_eq!(window_fit("~/dev/nami: claude", "Ghostty", "nami", false), Some(75));
        assert_eq!(window_fit("Budget 2026.ods", "LibreOffice Calc", "dget", false), Some(50));
        assert_eq!(window_fit("~", "Ghostty", "gho", false), None);
        assert_eq!(window_fit("~", "Ghostty", "gho", true), Some(40));
        assert_eq!(window_fit("Nami", "Ghostty", "t", false), None);
    }

    fn package(attr: &str, app: bool) -> Package {
        Package { attr: attr.into(), name: attr.into(), line: String::new(), icon: None, app, entries: vec![attr.into()], flathub: false, origin: crate::nami::Origin::Nixpkgs, tags: Vec::new(), same: Vec::new(), version: String::new(), license: None }
    }

    fn names(sections: Vec<Section>) -> Vec<String> {
        sections.iter().flat_map(Section::lines).map(|r| match r {
            Row::Heading(h) => format!("# {h}"),
            Row::Package(p) => p.attr.clone(),
            Row::More(n, one) => format!("more {n}{}", if one { " only" } else { "" }),
            _ => "?".into(),
        }).collect()
    }

    #[test]
    fn what_is_to_install_is_what_is_not_here() {
        let all = all();
        let found = vec![package("ripgrep", false), package("firefox", true), package("geogebra", true), package("xterm", true)];
        assert_eq!(names(install_sections(&found, &all, Some(TO_INSTALL))), ["# Install", "geogebra", "xterm", "# Command-Line Tools", "ripgrep", "more 0"]);
        let flatseal = Package { flathub: true, entries: vec!["com.github.tchx84.Flatseal".into()], ..package("flathub:com.github.tchx84.Flatseal", true) };
        let rows: Vec<Row> = install_sections(&[package("ripgrep", false), package("geogebra", true), flatseal], &all, Some(TO_INSTALL)).iter().flat_map(Section::lines).collect();
        let order: Vec<String> = rows.iter().filter_map(|r| if let Row::Package(p) = r { Some(p.attr.clone()) } else { None }).collect();
        assert_eq!(order, ["geogebra", "flathub:com.github.tchx84.Flatseal", "ripgrep"]);
        let many: Vec<Package> = (0..9).map(|n| package(&format!("app{n}"), true)).collect();
        assert_eq!(names(install_sections(&many, &all, Some(TO_INSTALL))).len(), 1 + TO_INSTALL + 1);
        assert_eq!(names(install_sections(&many, &all, Some(TO_INSTALL_BESIDE))), ["# Install", "app0", "app1", "more 7"]);
        assert_eq!(names(install_sections(&many, &all, None)), ["# Install", "more 9 only"]);
        assert!(install_sections(&[], &all, Some(TO_INSTALL)).is_empty());
        let aur = |n: &str| Package { origin: crate::nami::Origin::Aur, name: n.into(), ..package(&format!("aur:{n}"), false) };
        let with_aur: Vec<Package> = many.iter().take(6).cloned().chain([aur("spotifast-bin"), aur("spotify-adblock")]).collect();
        assert_eq!(names(install_sections(&with_aur, &all, Some(TO_INSTALL))), ["# Install", "app0", "app1", "app2", "app3", "# From the AUR", "aur:spotifast-bin", "more 3"]);
        assert_eq!(names(install_sections(&with_aur, &all, Some(TO_INSTALL_BESIDE))), ["# Install", "app0", "app1", "more 6"]);
        let few = [package("ripgrep", false), aur("ripgrep-git"), package("geogebra", true)];
        assert_eq!(names(install_sections(&few, &all, Some(TO_INSTALL))), ["# Install", "geogebra", "# Command-Line Tools", "ripgrep", "# From the AUR", "aur:ripgrep-git", "more 0"]);
    }

    #[test]
    fn a_program_from_more_than_one_source_is_one_line_with_each_source() {
        let all = all();
        let program: Vec<String> = ["spotify", "flathub:com.spotify.Client", "aur:spotify"].map(String::from).to_vec();
        let spotify = Package { same: program.clone(), version: "1.2".into(), license: Some("Unfree".into()), ..package("spotify", true) };
        let flathub = Package { flathub: true, origin: crate::nami::Origin::Flathub, same: program.clone(), ..package("flathub:com.spotify.Client", true) };
        let aur = |n: &str, same: &[String]| Package { origin: crate::nami::Origin::Aur, name: n.into(), same: same.to_vec(), ..package(&format!("aur:{n}"), false) };
        let found = vec![spotify.clone(), package("spotify-player", false), package("spotifyd", false), flathub, aur("spotify", &program), aur("spotify-git", &[]), aur("spotify-soloist-bin", &[])];
        let one = crate::nami::one_each(found, |p| (p.attr.as_str(), p.same.as_slice()));
        assert_eq!(names(install_sections(&one, &all, Some(TO_INSTALL))), ["# Install", "spotify", "# Command-Line Tools", "spotify-player", "spotifyd", "# From the AUR", "aur:spotify-git", "aur:spotify-soloist-bin", "more 0"]);
        let marks = |p: &Package| sources(p).into_iter().map(|(_, o)| o.name()).collect::<Vec<_>>();
        assert_eq!(marks(&one[0]), ["nixpkgs", "Flathub", "AUR"]);
        assert_eq!(marks(&one[1]), ["nixpkgs"]);
        let picked = one[0].from("aur:spotify");
        assert_eq!((picked.attr.as_str(), picked.aur(), picked.tags.clone(), picked.entries.is_empty(), picked.version.as_str(), picked.license.clone()), ("aur:spotify", true, Vec::<String>::new(), true, "", None));
        let picked = one[0].from("flathub:com.spotify.Client");
        assert_eq!((picked.flathub, picked.entries.clone(), picked.app), (true, vec!["com.spotify.Client".to_string()], true));
        assert_eq!(one[0].from("spotify"), one[0]);
        // Menu: Install, then each other source, then the Apps page.
        let f = Facts { name: "spotify".into(), sources: vec![("flathub:com.spotify.Client".into(), "Flathub"), ("aur:spotify".into(), "AUR")], ..Default::default() };
        let said: Vec<String> = actions::actions_of(&Row::Package(one[0].clone()), &f).into_iter().map(|a| a.label).collect();
        assert_eq!(said, ["Install spotify", "Install from Flathub", "Install from AUR", "Show in Apps"]);
    }

    #[test]
    fn every_line_fits_and_what_comes_later_gives_way() {
        let files = |n: usize| (0..n).map(|i| Row::File(format!("/f{i}"))).collect::<Vec<_>>();
        let apps = |n: usize| (0..n).map(Row::App).collect::<Vec<_>>();
        let sections = |f: usize| {
            vec![
                Section::under("Apps", apps(4)),
                Section::under("Files", files(f)),
                Section { heading: Some("Web"), kept: vec![Row::Web("Search".into(), String::new(), "search")], ..Default::default() },
            ]
        };
        let few = fit(sections(0), ROOM);
        let many = fit(sections(14), ROOM);
        assert!(height(&many) <= ROOM);
        // Apps stay as before files arrived: files gave way, not apps.
        assert_eq!(few[..5], many[..5]);
        assert!(matches!(many.last(), Some(Row::Web(..))));
        assert!(many.iter().any(|r| matches!(r, Row::File(_))));
        // A heading stays with the last of its rows.
        let squeezed = fit(sections(12), HEADING + ROW);
        assert_eq!(squeezed, [Row::Heading("Web"), Row::Web("Search".into(), String::new(), "search")]);
    }

    #[test]
    fn lines_are_forty_pixels_and_the_panel_holds_them() {
        assert_eq!(height(&[Row::Heading("Apps"), Row::App(0), Row::App(1)]), HEADING + 2. * 40.);
        // The favourites row counts as one row, however many apps.
        let start = [Row::Heading("Favourites"), Row::Tile(0), Row::Tile(1), Row::Tile(2), Row::Tile(3), Row::Tile(4), Row::Tile(5)];
        assert_eq!(height(&start), HEADING + TILES);
        assert_eq!(height(&[Row::Heading("Answer"), Row::Sum("437".into(), None)]), HEADING + ANSWER);
        // Max panel height: field, rows, footer, hairlines and border.
        assert_eq!(FIELD + 1. + LIST_TOP + ROOM + LIST_BOTTOM + 1. + FOOTER + 2., HEIGHT);
        // The empty-query page fits: six favourites, three files, three commands.
        let page = vec![
            Section::under("Favourites", (0..6).map(Row::Tile).collect()),
            Section::under("Recent Files", (0..3).map(|i| Row::File(format!("/f{i}"))).collect()),
            Section::under("Commands", vec![Row::Command(Cmd::Clipboard), Row::Command(Cmd::Layout), Row::Action("Lock", "lock", 0)]),
        ];
        let rows = fit(page, ROOM);
        assert_eq!(rows.len(), 1 + 6 + 1 + 3 + 1 + 3);
        assert_eq!(height(&rows), 3. * HEADING + TILES + 6. * ROW);
    }

    #[test]
    fn tab_goes_from_group_to_group() {
        let rows = vec![Row::Heading("Apps"), Row::App(0), Row::Heading("Settings"), Row::App(1), Row::App(2), Row::Heading("Web"), Row::Web(String::new(), String::new(), "search")];
        assert_eq!(next_group(&rows, 1, true), Some(3));
        assert_eq!(next_group(&rows, 4, true), Some(6));
        assert_eq!(next_group(&rows, 6, true), Some(1));
        assert_eq!(next_group(&rows, 4, false), Some(3));
        assert_eq!(next_group(&rows, 3, false), Some(1));
        assert_eq!(next_group(&rows, 1, false), Some(6));
    }

    #[test]
    fn the_best_fit_leads_and_is_picked() {
        // "bluetooth": the page matches best, so its group leads although Apps normally comes first.
        let mut sections = vec![
            Section { heading: Some("Answer"), ..Default::default() },
            Section::under("Apps", vec![Row::App(0)]),
            Section::under("Windows", Vec::new()),
            Section::under("Settings", vec![Row::Page("Bluetooth", "bluetooth", "bluetooth")]),
            Section::under("Commands", vec![Row::Toggle(Toggle::Bluetooth)]),
            Section { heading: Some("Files"), least: LEAST_FILES, ..Default::default() },
        ];
        lead_with(&mut sections, &Row::Page("Bluetooth", "bluetooth", "bluetooth"));
        let order: Vec<&str> = sections.iter().filter_map(|s| s.heading).collect();
        assert_eq!(order, ["Answer", "Settings", "Apps", "Windows", "Commands", "Files"]);
        let rows = fit(sections, ROOM);
        assert_eq!(rows[first_pick(&rows)], Row::Page("Bluetooth", "bluetooth", "bluetooth"));
        // A calculation: its card comes first, selected.
        let sum = vec![
            Section { heading: Some("Answer"), kept: vec![Row::Sum("437".into(), Some("0x1B5".into()))], ..Default::default() },
            Section::under("Apps", Vec::new()),
            Section { heading: Some("Web"), kept: vec![Row::Web("Search the Web for “23*19”".into(), String::new(), "search")], ..Default::default() },
        ];
        let rows = fit(sum, ROOM);
        assert_eq!(rows[..2], [Row::Heading("Answer"), Row::Sum("437".into(), Some("0x1B5".into()))]);
        assert_eq!(first_pick(&rows), 1);
    }

    #[test]
    fn room_is_kept_for_files_so_nothing_moves_when_they_come() {
        let sections = |files: usize| {
            vec![
                Section::under("Apps", (0..4).map(Row::App).collect()),
                Section::under("Settings", (0..4).map(|i| Row::Page("p", "p", if i == 0 { "a" } else { "b" })).collect()),
                Section::under("Commands", vec![Row::Command(Cmd::Layout), Row::Command(Cmd::Screenshot)]),
                Section { heading: Some("Files"), rows: (0..files).map(|i| Row::File(format!("/f{i}"))).collect(), least: LEAST_FILES, ..Default::default() },
                Section { heading: Some("Web"), kept: vec![Row::Web(String::new(), String::new(), "search")], ..Default::default() },
            ]
        };
        let before = fit(sections(0), ROOM);
        let after = fit(sections(5), ROOM);
        let at = before.iter().position(|r| *r == Row::Heading("Web")).unwrap();
        assert_eq!(before[..at], after[..at]);
        assert!(after.iter().filter(|r| matches!(r, Row::File(_))).count() >= LEAST_FILES);
        assert!(height(&after) <= ROOM, "{}", height(&after));
        assert!(matches!(after.last(), Some(Row::Web(..))));
    }

    #[test]
    fn the_footer_says_what_enter_does() {
        let said = |row: Row, f: Facts| actions::enter_said(&row, &f);
        let app = |running: bool| Facts { name: "Firefox".into(), running, ..Default::default() };
        assert_eq!(said(Row::App(0), app(false)).as_deref(), Some("Open App"));
        assert_eq!(said(Row::App(0), app(true)).as_deref(), Some("Go to Firefox"));
        assert_eq!(said(Row::Tile(0), app(false)).as_deref(), Some("Open Firefox"));
        assert_eq!(said(Row::File("/h/a.txt".into()), Facts::default()).as_deref(), Some("Open File"));
        assert_eq!(said(Row::File("/h".into()), Facts { folder: true, ..Default::default() }).as_deref(), Some("Open Folder"));
        assert_eq!(said(Row::Sum("165.42".into(), None), Facts::default()).as_deref(), Some("Copy 165.42"));
        assert_eq!(said(Row::Window(1), Facts::default()).as_deref(), Some("Go to Window"));
        assert_eq!(said(Row::Command(Cmd::Screenshot), Facts { name: "Take Screenshot".into(), ..Default::default() }).as_deref(), Some("Take Screenshot"));
        assert_eq!(said(Row::Page("Sound", "volume", "sound"), Facts::default()).as_deref(), Some("Open in Settings"));
        assert_eq!(said(Row::Web(String::new(), String::new(), "search"), Facts::default()).as_deref(), Some("Search the Web"));
        let krita = |going: Option<Going>, offline: bool| Facts { name: "Krita".into(), going, offline, ..Default::default() };
        assert_eq!(said(Row::Package(package("krita", true)), krita(None, false)).as_deref(), Some("Install Krita"));
        assert_eq!(said(Row::Package(package("krita", true)), krita(Some(Going::Installing), false)), None);
        assert_eq!(said(Row::Package(package("krita", true)), krita(Some(Going::Done), false)).as_deref(), Some("Open Krita"));
        assert_eq!(said(Row::Package(package("krita", true)), krita(None, true)), None);
        assert_eq!(said(Row::Package(package("krita", true)), krita(Some(Going::Failed(String::new())), false)).as_deref(), Some("Try Again"));
        assert_eq!(said(Row::More(3, true), Facts::default()).as_deref(), Some("Show in Apps"));
        assert_eq!(results_said(&[Row::Heading("Apps"), Row::App(0), Row::App(1)]), "2 results");
        assert_eq!(results_said(&[Row::Heading("Apps"), Row::App(0)]), "1 result");
        assert_eq!(results_said(&[Row::Heading("Web"), Row::Web(String::new(), String::new(), "search")]), "No results");
    }

    #[test]
    fn each_kind_has_its_actions() {
        let labels = |row: Row, f: Facts| actions::actions_of(&row, &f).into_iter().map(|a| (a.label, a.keys.unwrap_or(""))).collect::<Vec<_>>();
        let firefox = Facts { name: "Firefox".into(), running: true, package: Some("firefox".into()), ..Default::default() };
        assert_eq!(
            labels(Row::App(0), firefox),
            [("Go to Firefox".into(), "Enter"), ("New Window".into(), "Ctrl Enter"), ("Keep in Dock".into(), "Ctrl D"), ("Add to Favourites".into(), "Ctrl F"), ("Show in Apps".into(), "Ctrl I"), ("Quit".into(), "Ctrl Q"), ("Remove Firefox…".into(), "")]
        );
        // Not running, pinned, favourite, not in the user's file: no Quit or Remove.
        let zed = Facts { name: "Zed".into(), pinned: true, favourite: true, ..Default::default() };
        assert_eq!(labels(Row::Tile(0), zed).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Open", "Remove from Dock", "Remove from Favourites", "Show in Apps"]);
        let remove = actions::actions_of(&Row::App(0), &Facts { name: "Krita".into(), package: Some("nixpkgs:krita".into()), ..Default::default() });
        assert!(remove.last().is_some_and(|a| a.danger && a.does == Does::Remove("nixpkgs:krita".into())));
        assert_eq!(labels(Row::File("/h/a.png".into()), Facts::default()).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Open", "Show in Files", "Copy Path", "Open With…", "Move to Trash"]);
        assert_eq!(labels(Row::Sum("4".into(), None), Facts { typed: "2+2".into(), ..Default::default() }).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Copy", "Copy Expression"]);
        assert_eq!(actions::actions_of(&Row::Sum("4".into(), None), &Facts { typed: "2+2".into(), ..Default::default() })[1].does, Does::CopyText("2+2".into()));
        assert_eq!(labels(Row::Web(String::new(), String::new(), "search"), Facts::default()).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Open in Browser", "Copy"]);
        assert_eq!(labels(Row::Command(Cmd::Layout), Facts { name: "Window Layout".into(), ..Default::default() }), [("Window Layout".into(), "Enter")]);
        assert_eq!(labels(Row::Page("Sound", "volume", "sound"), Facts::default()), [("Open in Settings".into(), "Enter")]);
        // A switch setting can be toggled from here.
        let f = Facts { on: Some(true), ..Default::default() };
        assert_eq!(labels(Row::Setting(found_settings::Found::Row(0)), f).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Open in Settings", "Turn Off"]);
        // A command-line tool can also run once; while it installs, no Install.
        let rg = Facts { name: "ripgrep".into(), runs_once: true, ..Default::default() };
        assert_eq!(labels(Row::Package(package("ripgrep", false)), rg.clone()).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Install ripgrep", "Run Once in Terminal", "Show in Apps"]);
        assert_eq!(labels(Row::Package(package("ripgrep", false)), Facts { going: Some(Going::Installing), ..rg }).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Show in Apps"]);
        // The menu field keeps actions containing each word.
        let all = actions::actions_of(&Row::File("/h/a".into()), &Facts::default());
        assert_eq!(actions::filtered(all, "show fi").into_iter().map(|a| a.label).collect::<Vec<_>>(), ["Show in Files"]);
    }

    #[test]
    fn favourites_are_the_persons_own_list() {
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(actions::favourites_with(&list(&["firefox", "zed"]), "obsidian", true), list(&["firefox", "zed", "obsidian"]));
        assert_eq!(actions::favourites_with(&list(&["firefox", "zed"]), "Firefox", false), list(&["zed"]));
        // Re-adding moves it to the end, once.
        assert_eq!(actions::favourites_with(&list(&["firefox", "zed"]), "firefox", true), list(&["zed", "firefox"]));
        // From the file: each once, empty entries skipped.
        let file: serde_yaml::Value = serde_yaml::from_str("namios:\n  launcher:\n    favourites: [firefox, com.mitchellh.ghostty, firefox, '']\n").unwrap();
        assert_eq!(crate::settings::favourites_of(&file["namios"]["launcher"]["favourites"]), list(&["firefox", "com.mitchellh.ghostty"]));
        assert!(crate::settings::favourites_of(&serde_yaml::Value::Null).is_empty());
    }

    #[test]
    fn an_app_is_removed_by_its_package_in_the_persons_file() {
        let packages: Vec<String> = ["git", "nixpkgs:krita", "flathub:org.gimp.GIMP", "aur:spotify"].map(String::from).to_vec();
        assert_eq!(actions::package_of("org.kde.krita", false, Some("0123abcd-krita-5.2.1"), &packages).as_deref(), Some("nixpkgs:krita"));
        assert_eq!(actions::package_of("org.gimp.GIMP", true, None, &packages).as_deref(), Some("flathub:org.gimp.GIMP"));
        // System apps (no user package) or non-store apps: can't be removed here.
        assert_eq!(actions::package_of("firefox", false, Some("0123abcd-firefox-140.0"), &packages), None);
        assert_eq!(actions::package_of("org.kde.krita", false, None, &packages), None);
        assert_eq!(actions::package_of("git-gui", false, Some("0123abcd-git-2.50.1"), &packages).as_deref(), Some("git"));
        assert_eq!(actions::app_page("nixpkgs:krita"), "app:krita");
        let file: serde_yaml::Value = serde_yaml::from_str("packages:\n  - git\n  - nixpkgs:krita\n  - flathub:org.gimp.GIMP:\n      branch: stable\n").unwrap();
        assert_eq!(packages_in(&file), ["git", "nixpkgs:krita", "flathub:org.gimp.GIMP"]);
    }

    #[test]
    fn a_file_opened_lately_says_when() {
        assert_eq!(actions::seconds_of("1970-01-02T00:00:00Z"), Some(86400));
        assert_eq!(actions::seconds_of("2026-12-14T09:30:00.123456Z"), Some(1_797_240_600));
        assert_eq!(actions::seconds_of("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(actions::seconds_of("nonsense"), None);
        let now = 1_797_240_600;
        assert_eq!(actions::ago(now, now - 20), "Just now");
        assert_eq!(actions::ago(now, now - 20 * 60), "20 min ago");
        assert_eq!(actions::ago(now, now - 3600), "1 h ago");
        assert_eq!(actions::ago(now, now - 30 * 3600), "Yesterday");
        assert_eq!(actions::ago(now, now - 3 * 86400), "3 days ago");
    }

    #[test]
    fn a_macs_keys_say_super() {
        assert_eq!(mac_keys_said("Ctrl K", true), "Super K");
        assert_eq!(mac_keys_said("Ctrl K", false), "Ctrl K");
        assert_eq!(mac_keys_said("Ctrl Enter", true), "Ctrl Enter");
    }

    #[test]
    fn a_commands_key_is_its_own() {
        assert!(actions::is_bound_to(&Row::Command(Cmd::Clipboard), r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "clipboard"])"#));
        assert!(actions::is_bound_to(&Row::Command(Cmd::Layout), r#"Spawn(["/etc/namios/windows", "toggle"])"#));
        assert!(actions::is_bound_to(&Row::Command(Cmd::Screenshot), "Screenshot(true, None)"));
        assert!(!actions::is_bound_to(&Row::Command(Cmd::Screenshot), "ScreenshotScreen(true, true, None)"));
        assert!(actions::is_bound_to(&Row::Action("Lock", "lock", 0), r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "lock"])"#));
        assert!(!actions::is_bound_to(&Row::Action("Sleep", "moon", 1), r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "lock"])"#));
    }

    #[test]
    fn the_catalog_is_asked_for_words_only() {
        assert!(!may_ask_catalog("ge"));
        assert!(may_ask_catalog("geo"));
        assert!(!may_ask_catalog("2+2"));
        assert!(!may_ask_catalog("~/Doc"));
        assert!(!may_ask_catalog("example.com"));
    }

    #[test]
    fn files_opened_lately_latest_first() {
        let xbel = r#"<?xml version="1.0"?>
<xbel version="1.0">
  <bookmark href="file:///home/u/Documents/Old%20notes.txt" added="2026-01-01T10:00:00Z" modified="2026-01-01T10:00:00Z" visited="2026-01-01T10:00:00Z">
  </bookmark>
  <bookmark href="file:///home/u/Pictures/cat.png" added="2026-02-01T10:00:00Z" modified="2026-03-01T10:00:00Z" visited="2026-03-02T10:00:00Z"></bookmark>
  <bookmark href="file:///home/u/.config/secret" visited="2026-04-01T10:00:00Z"></bookmark>
  <bookmark href="file:///etc/hosts" visited="2026-04-01T10:00:00Z"></bookmark>
  <bookmark href="https://example.com/" visited="2026-04-01T10:00:00Z"></bookmark>
</xbel>"#;
        assert_eq!(opened_lately(xbel, "/home/u"), ["/home/u/Pictures/cat.png", "/home/u/Documents/Old notes.txt"]);
        assert_eq!(opened_lately_at(xbel, "/home/u")[0].1, actions::seconds_of("2026-03-02T10:00:00Z").unwrap());
        assert!(opened_lately("", "/home/u").is_empty());
    }
}
