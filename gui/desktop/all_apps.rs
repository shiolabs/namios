//! All Apps: a centred overlay with a search field, tabs (All, folders, kinds) and a grid of apps.
//!
//! Kinds come from each desktop entry's Categories; folders from `namios: all-apps: folders:`
//! (app_folders.rs). With glass, a click outside lands on the catcher window beneath.

use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, FontWeight, Global, ImgResourceLoader, KeyDownEvent, MouseButton, MouseDownEvent, Point, RenderImage, Resource, ScrollHandle, SharedString, Subscription, TextRun, Window, WindowHandle, div, img, rgb, size,
};

use crate::app_folders::{self, Folder};
use crate::apps::{self, Entry};
use crate::icons;
use crate::input::TextInput;
use crate::look::{color, px, text};
use crate::menu;
use crate::motion;

/// By screen size; each is prerendered for every app (`apps::DRAWN_AT`).
pub const ICONS: [f32; 3] = [44., 48., 52.];
const SPACING: f32 = 26.;
const TILE_GAP: f32 = 1.;
const RADIUS: f32 = crate::look::shape::FLOATING;
const PAD: f32 = 12.;
const FIELD_TOP: f32 = 14.;
const FIELD_HEIGHT: f32 = 32.;
const TABS_TOP: f32 = 10.;
const TAB_HEIGHT: f32 = 24.;
const HEADER: f32 = FIELD_TOP + FIELD_HEIGHT + TABS_TOP + TAB_HEIGHT + 8.;
const HEAD: f32 = 26.;
const AFTER: f32 = 6.;
const ABOVE: f32 = 6.;
const LABEL_GAP: f32 = 4.;
const BELOW: f32 = 6.;
/// Every row reserves room for them so rows are even.
const NAME_LINES: usize = 2;
const NAME_INSET: f32 = 1.;
const RISE: f32 = 10.;
const RECENTS: &str = "Recents";
/// Minimum `apps::find` score to show when better matches exist.
const GOOD: u32 = 60;
const MOST_FOUND: usize = 42;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Social,
    Web,
    Productivity,
    Creativity,
    Entertainment,
    Games,
    Reading,
    Developer,
    Utilities,
    Other,
}

impl Kind {
    const ALL: [Kind; 10] = [Kind::Social, Kind::Web, Kind::Productivity, Kind::Creativity, Kind::Entertainment, Kind::Games, Kind::Reading, Kind::Developer, Kind::Utilities, Kind::Other];

    fn name(self) -> &'static str {
        match self {
            Kind::Social => "Social",
            Kind::Web => "Web",
            Kind::Productivity => "Productivity",
            Kind::Creativity => "Creativity",
            Kind::Entertainment => "Entertainment",
            Kind::Games => "Games",
            Kind::Reading => "Reading",
            Kind::Developer => "Developer Tools",
            Kind::Utilities => "Utilities",
            Kind::Other => "Other",
        }
    }
}

/// Most specific first: Game wins over anything; Network, Utility and System come last.
const KINDS: [(&[&str], Kind); 11] = [
    (&["Game"], Kind::Games),
    (&["Chat", "InstantMessaging", "IRCClient", "VideoConference", "Telephony", "Email"], Kind::Social),
    (&["WebBrowser", "FileTransfer", "P2P"], Kind::Web),
    (&["TerminalEmulator", "FileManager", "Calculator", "Archiving", "Compression", "Monitor", "Accessibility", "PackageManager", "DiskBurning", "FileTools", "Scanning", "HardwareSettings", "Printing", "Security", "RemoteAccess", "Settings", "Clock"], Kind::Utilities),
    (&["Development", "IDE", "Debugger", "RevisionControl", "GUIDesigner", "Profiling", "WebDevelopment"], Kind::Developer),
    (&["Office", "Finance", "Calendar", "ContactManagement", "ProjectManagement", "WordProcessor", "Spreadsheet", "Presentation", "TextEditor"], Kind::Productivity),
    (&["Graphics", "2DGraphics", "3DGraphics", "RasterGraphics", "VectorGraphics", "Photography", "Publishing", "AudioVideoEditing", "Midi", "Mixer", "Sequencer"], Kind::Creativity),
    (&["AudioVideo", "Audio", "Video", "Player", "Music", "TV", "Recorder"], Kind::Entertainment),
    (&["Education", "Science", "News", "Feed", "Literature", "Dictionary", "Maps", "Geography", "Documentation", "Viewer"], Kind::Reading),
    (&["Network", "Utility", "System", "Core"], Kind::Utilities),
    (&["Amusement"], Kind::Games),
];

fn kind_of(categories: &[String]) -> Kind {
    let has = |words: &[&str]| categories.iter().any(|c| words.iter().any(|w| c.eq_ignore_ascii_case(w)));
    KINDS.iter().find(|(words, _)| has(words)).map_or(Kind::Other, |(_, kind)| *kind)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    All,
    Folder(usize),
    Kind(Kind),
}

/// Untitled for search results.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    title: Option<String>,
    folder: Option<usize>,
    apps: Vec<usize>,
}

/// Folders with no installed app and empty kinds get no tab.
fn tabs(all: &[Entry], folders: &[Folder]) -> Vec<Tab> {
    let ids: Vec<String> = all.iter().map(|e| e.id.clone()).collect();
    let mut tabs = vec![Tab::All];
    tabs.extend(folders.iter().enumerate().filter(|(_, f)| !app_folders::members(f, &ids).is_empty()).map(|(f, _)| Tab::Folder(f)));
    let foldered = in_folders(&ids, folders);
    tabs.extend(Kind::ALL.into_iter().filter(|k| all.iter().enumerate().any(|(i, e)| !foldered[i] && kind_of(&e.categories) == *k)).map(Tab::Kind));
    tabs
}

fn in_folders(ids: &[String], folders: &[Folder]) -> Vec<bool> {
    let mut foldered = vec![false; ids.len()];
    for f in folders {
        for i in app_folders::members(f, ids) {
            foldered[i] = true;
        }
    }
    foldered
}

/// Under All: one Recents row (most used first), then folders, then kinds.
fn groups(all: &[Entry], folders: &[Folder], recent: &[usize], tab: Tab, cols: usize) -> Vec<Group> {
    let ids: Vec<String> = all.iter().map(|e| e.id.clone()).collect();
    let foldered = in_folders(&ids, folders);
    let folder = |f: usize| folders.get(f).map(|folder| Group { title: Some(folder.name.clone()), folder: Some(f), apps: app_folders::members(folder, &ids) });
    let kind = |k: Kind| Group { title: Some(k.name().to_string()), folder: None, apps: (0..all.len()).filter(|i| !foldered[*i] && kind_of(&all[*i].categories) == k).collect() };
    let mut out = Vec::new();
    match tab {
        Tab::All => {
            let recent: Vec<usize> = recent.iter().copied().filter(|i| *i < all.len()).take(cols.max(1)).collect();
            if !recent.is_empty() {
                out.push(Group { title: Some(RECENTS.to_string()), folder: None, apps: recent });
            }
            out.extend((0..folders.len()).filter_map(folder));
            out.extend(Kind::ALL.into_iter().map(kind));
        }
        Tab::Folder(f) => out.extend(folder(f)),
        Tab::Kind(k) => out.push(kind(k)),
    }
    out.retain(|g| !g.apps.is_empty());
    out
}

/// Strong matches (`GOOD` or better) if any, else the weaker ones; at most `most`.
fn results(found: Vec<(u32, usize)>, most: usize) -> Vec<usize> {
    let good: Vec<usize> = found.iter().filter(|(score, _)| *score >= GOOD).map(|(_, i)| *i).collect();
    let mut shown = if good.is_empty() { found.into_iter().map(|(_, i)| i).collect() } else { good };
    shown.truncate(most.max(1));
    shown
}

/// For a `sw` × `sh` screen in points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sheet {
    icon: f32,
    label: f32,
    line: f32,
    cell_w: f32,
    cell_h: f32,
    cols: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Sheet {
    fn of(sw: f32, sh: f32) -> Sheet {
        let icon = if sw >= 1700. && sh >= 1000. {
            ICONS[2]
        } else if sw >= 1000. && sh >= 700. {
            ICONS[1]
        } else {
            ICONS[0]
        };
        let label = text::CAPTION;
        let line = (label * 1.2).round();
        let cell_w = icon + SPACING;
        let cell_h = ABOVE + icon + LABEL_GAP + NAME_LINES as f32 * line + BELOW;
        // At most seven columns, so apps aren't lost in a wide panel.
        let cols = (((sw - 64. - 2. * PAD) / cell_w).floor().max(0.) as usize).clamp(3, 7);
        let w = (cols as f32 * cell_w + 2. * PAD).min(sw - 16.);
        let h = (sh * 0.72).round().clamp(320., 660.).min(sh - 32.).max(HEADER + cell_h);
        Sheet { icon, label, line, cell_w, cell_h, cols, x: ((sw - w) / 2.).round(), y: ((sh - h) / 2.).round().max(0.), w, h }
    }

    fn body(&self) -> f32 {
        self.h - HEADER
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Laid {
    heads: Vec<(String, f32)>,
    tiles: Vec<(usize, usize, f32, f32)>,
    rows: Vec<(usize, usize)>,
    height: f32,
}

fn lay_out(groups: &[Group], cols: usize, cell_w: f32, cell_h: f32) -> Laid {
    let cols = cols.max(1);
    let mut laid = Laid::default();
    let mut y = 0.;
    for (g, group) in groups.iter().enumerate() {
        if let Some(title) = &group.title {
            laid.heads.push((title.clone(), y));
            y += HEAD;
        }
        for row in group.apps.chunks(cols) {
            laid.rows.push((laid.tiles.len(), row.len()));
            for (col, i) in row.iter().enumerate() {
                laid.tiles.push((*i, g, PAD + col as f32 * cell_w, y));
            }
            y += cell_h;
        }
        y += AFTER;
    }
    laid.height = y;
    laid
}

/// Left/right wrap into adjacent rows; up/down keep the column, stopping at the ends.
fn step(rows: &[(usize, usize)], at: Option<usize>, key: &str) -> Option<usize> {
    let count = rows.last().map_or(0, |(first, n)| first + n);
    if count == 0 {
        return None;
    }
    let Some(at) = at.filter(|a| *a < count) else { return Some(0) };
    let row = rows.iter().position(|(first, n)| at >= *first && at < first + n)?;
    let col = at - rows[row].0;
    let to_row = |r: usize| rows[r].0 + col.min(rows[r].1 - 1);
    Some(match key {
        "right" => (at + 1).min(count - 1),
        "left" => at.saturating_sub(1),
        "down" if row + 1 < rows.len() => to_row(row + 1),
        "up" if row > 0 => to_row(row - 1),
        _ => at,
    })
}

/// Moves as little as possible.
fn reveal(at: f32, view: f32, top: f32, bottom: f32) -> f32 {
    if top < at {
        top
    } else if bottom > at + view {
        bottom - view
    } else {
        at
    }
}

/// One line if possible, else two broken at words; only the second is ellipsized.
fn name_lines(name: &str, fits: impl Fn(&str) -> bool) -> Vec<String> {
    let name = name.trim();
    if fits(name) {
        return vec![name.to_string()];
    }
    let words: Vec<&str> = name.split_whitespace().collect();
    let (first, rest) = match (1..words.len()).rev().find(|&n| fits(&words[..n].join(" "))) {
        Some(n) => (words[..n].join(" "), words[n..].join(" ")),
        None => {
            let chars: Vec<char> = name.chars().collect();
            let n = (1..chars.len()).rev().find(|&n| fits(&chars[..n].iter().collect::<String>())).unwrap_or(1);
            (chars[..n].iter().collect(), chars[n..].iter().collect::<String>().trim().to_string())
        }
    };
    if rest.is_empty() {
        return vec![first];
    }
    vec![first, cut_to_fit(&rest, &fits)]
}

/// Keeps at least one letter before the "…".
fn cut_to_fit(name: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(name) {
        return name.to_string();
    }
    let chars: Vec<char> = name.chars().collect();
    let cut = |n: usize| format!("{}…", chars[..n].iter().collect::<String>().trim_end());
    let (mut lo, mut hi) = (1, chars.len().saturating_sub(1).max(1));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&cut(mid)) { lo = mid } else { hi = mid - 1 }
    }
    cut(lo)
}

fn by_name(all: &mut [Entry]) {
    all.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
}

/// Only loaded images are drawn: gpui draws an unloaded one as nothing, which would flicker.
#[derive(Clone, Default)]
struct Pic {
    file: Option<Arc<Path>>,
    want: Option<Arc<Path>>,
    shown: Option<Arc<RenderImage>>,
    sharp: bool,
    /// Neither image could be read: draw the initial letter.
    bad: bool,
}

impl Pic {
    fn of(file: Option<&Path>, icon: f32) -> Pic {
        let want = file.map(|f| Arc::from(crate::pictures::sharp(f, icon).as_path()));
        Pic { file: file.map(Arc::from), want, ..Pic::default() }
    }

    /// Requests the image if not loaded (redraws on load) and falls back to the file meanwhile.
    fn ready(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let (Some(file), Some(want)) = (self.file.clone(), self.want.clone()) else { return true };
        if self.sharp || self.bad {
            return true;
        }
        match window.use_asset::<ImgResourceLoader>(&Resource::Path(want.clone()), cx) {
            Some(Ok(image)) => {
                (self.shown, self.sharp) = (Some(image), true);
                return true;
            }
            Some(Err(_)) if want != file => self.want = Some(file.clone()),
            Some(Err(_)) => {
                self.bad = self.shown.is_none();
                return true;
            }
            None => {}
        }
        if self.shown.is_none() && self.want.as_ref() != Some(&file) {
            if let Some(Ok(image)) = window.use_asset::<ImgResourceLoader>(&Resource::Path(file), cx) {
                self.shown = Some(image);
            }
        }
        false
    }
}

pub struct AllApps {
    search: Entity<TextInput>,
    all: Vec<Entry>,
    labels: Vec<Vec<SharedString>>,
    pics: Vec<Pic>,
    /// Cell size, scale, prerender generation.
    labels_for: Option<(f32, f32, u64)>,
    pics_for: Option<(f32, u64, u64)>,
    pics_ready: bool,
    generation: u64,
    folders: Vec<Folder>,
    tabs: Vec<Tab>,
    tab: Tab,
    groups: Vec<Group>,
    query: String,
    picked: Option<usize>,
    scroll: ScrollHandle,
    tabs_scroll: ScrollHandle,
    sheet: Sheet,
    laid: Laid,
    there: motion::Opening,
    going: bool,
    /// Glass only; a click there closes the panel.
    outside: Option<WindowHandle<crate::surface::Outside>>,
    /// These get Remove….
    from_flathub: Vec<String>,
    /// Last state written for tests/vm-quick.sh (`note`).
    said: String,
    said_places: String,
    _keys: Subscription,
    keyboard: crate::surface::Keys,
}

#[derive(Default)]
struct Open(Option<WindowHandle<AllApps>>);
impl Global for Open {}

/// The one after or before, and round at the ends.
fn beside(all: usize, at: Option<usize>, on: bool) -> Option<usize> {
    match at {
        _ if all == 0 => None,
        None => Some(if on { 0 } else { all - 1 }),
        Some(at) => Some((at + if on { 1 } else { all - 1 }) % all),
    }
}

/// Folders as last written, until the file reflects them.
static KEPT: Mutex<Option<app_folders::Kept>> = Mutex::new(None);

fn sheet_on(display: &dyn gpui::PlatformDisplay) -> Sheet {
    let (width, height) = crate::screen::of(display);
    let scale = crate::look::scale();
    Sheet::of(width / scale, height / scale)
}

/// Preloads icons so they appear with the panel instead of one by one.
fn warm_for(all: &[Entry], icon: f32, cx: &mut App) {
    for file in all.iter().filter_map(|e| e.icon.as_ref()) {
        crate::pictures::ahead(file, &[icon]);
        let _ = cx.fetch_asset::<ImgResourceLoader>(&Resource::Path(Arc::from(crate::pictures::sharp(file, icon).as_path())));
    }
}

pub fn warm(cx: &mut App) {
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    let icon = sheet_on(display.as_ref()).icon;
    warm_for(&apps::known(), icon, cx);
}

/// Also reverses a close in progress.
pub fn toggle(cx: &mut App) {
    if let Some(window) = cx.default_global::<Open>().0 {
        let there = window.update(cx, |this, window, cx| {
            if this.going {
                this.come_back(window, cx);
            } else {
                this.go(false, window, cx);
            }
        });
        if there.is_ok() {
            return;
        }
    }
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    let sheet = sheet_on(display.as_ref());
    let mut all = apps::known();
    by_name(&mut all);
    warm_for(&all, sheet.icon, cx);
    let outside = crate::surface::catch_outside(display.as_ref(), cx);
    let options = crate::surface::over_all("all-apps", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::opened_over_all(window, cx);
        let search = cx.new(|cx| {
            let mut field = TextInput::new(cx, "Search Apps", "", false);
            field.bare = true;
            field
        });
        window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx), cx);
        let me = window.window_handle();
        cx.new(|cx: &mut Context<AllApps>| {
            cx.observe(&search, |this, _, cx| this.look(cx)).detach();
            // Intercept arrows and Tab before the field's caret gets them.
            let weak = cx.entity().downgrade();
            let keys = cx.intercept_keystrokes(move |event, window, cx| {
                let key = event.keystroke.key.as_str();
                let m = event.keystroke.modifiers;
                if window.window_handle() != me {
                    return;
                }
                let tab = key == "tab" && !m.control && !m.alt && !m.platform;
                if !tab && (m.modified() || !matches!(key, "left" | "right" | "up" | "down")) {
                    return;
                }
                let key = key.to_string();
                let taken = weak.update(cx, |this, cx| {
                    if this.going {
                        return true;
                    }
                    if tab {
                        this.next_tab(if m.shift { -1 } else { 1 }, cx);
                    } else {
                        this.arrow(&key, cx);
                    }
                    true
                });
                if taken.unwrap_or(false) {
                    cx.stop_propagation();
                }
            });
            let from_flathub = flathub_listed();
            let file = cx.try_global::<crate::settings::Now>().map(|n| n.0.read(cx).app_folders.clone()).unwrap_or_default();
            let folders = KEPT.lock().map(|mut k| app_folders::Kept::now(&mut k, &file)).unwrap_or(file);
            let mut this = AllApps {
                search,
                all,
                labels: Vec::new(),
                pics: Vec::new(),
                labels_for: None,
                pics_for: None,
                pics_ready: false,
                generation: 0,
                folders,
                tabs: Vec::new(),
                tab: Tab::All,
                groups: Vec::new(),
                query: String::new(),
                picked: None,
                scroll: ScrollHandle::new(),
                tabs_scroll: ScrollHandle::new(),
                sheet,
                laid: Laid::default(),
                there: motion::Opening::new(motion::Arrival::of(true, cx)),
                going: false,
                outside,
                from_flathub,
                said: String::new(),
                said_places: String::new(),
                _keys: keys,
                keyboard: crate::surface::Keys::default(),
            };
            this.arrange(cx);
            let looks = apps::looks();
            apps::look_again();
            cx.spawn(async move |this, cx| {
                for _ in 0..100 {
                    cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                    if apps::looks() > looks {
                        break;
                    }
                }
                let mut now = apps::known();
                by_name(&mut now);
                let _ = this.update(cx, |this, cx| {
                    let ids = |all: &[Entry]| all.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
                    if ids(&now) != ids(&this.all) {
                        this.all = now;
                        this.generation += 1;
                        this.arrange(cx);
                    }
                });
            })
            .detach();
            this
        })
    });
    let opened = crate::surface::said("All Apps", opened).ok();
    let instead: Option<Rc<dyn Fn(&mut App)>> = opened.map(|handle| {
        Rc::new(move |cx: &mut App| {
            let _ = handle.update(cx, |this, window, cx| this.go(false, window, cx));
        }) as Rc<dyn Fn(&mut App)>
    });
    crate::surface::caught_then(outside, opened.map(Into::into), instead, cx);
    cx.set_global(Open(opened));
}

/// `flathub:<app id>` entries in the user's file.
fn flathub_listed() -> Vec<String> {
    let file = crate::nami::user_file();
    flathub_in(&std::fs::read_to_string(file).unwrap_or_default())
}

fn flathub_in(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']' | '{' | '}'))
        .filter_map(|w| w.strip_prefix("flathub:"))
        .map(|id| id.trim_end_matches(':').to_string())
        .filter(|id| !id.is_empty())
        .collect()
}

/// A component's press on an app; false when All Apps isn't open.
pub fn open_told(id: &str, cx: &mut App) -> bool {
    let Some(open) = cx.default_global::<Open>().0 else { return false };
    open.update(cx, |this, window, cx| {
        let at = this.all.iter().position(|a| a.id == id).filter(|_| !this.going);
        at.map(|i| this.open_app(i, window, cx)).is_some()
    })
    .unwrap_or(false)
}

impl AllApps {
    /// For the component that draws it.
    fn tell(&self) {
        let shown = self.groups.iter().flat_map(|g| g.apps.iter().map(|i| (g.title.as_deref().unwrap_or_default(), *i)));
        let found: Vec<serde_json::Value> = shown
            .enumerate()
            .filter_map(|(at, (group, i))| {
                let e = self.all.get(i)?;
                Some(serde_json::json!({ "id": e.id, "name": e.name, "icon": format!("app:{}", e.id), "group": group, "selected": self.picked == Some(at) }))
            })
            .collect();
        crate::component_desktop::set("apps.typed", self.query.clone());
        crate::component_desktop::set("apps.found", serde_json::Value::from(found).to_string());
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).content.trim().to_string();
        if query != self.query {
            self.query = query;
            if !self.query.is_empty() {
                self.tab = Tab::All;
            }
            self.arrange(cx);
        }
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        self.tabs = tabs(&self.all, &self.folders);
        if !self.tabs.contains(&self.tab) {
            self.tab = Tab::All;
        }
        if self.query.is_empty() {
            let recent = apps::recent(&self.all);
            self.groups = groups(&self.all, &self.folders, &recent, self.tab, self.sheet.cols);
            self.picked = None;
        } else {
            let found = results(apps::find(&self.all, &self.query), MOST_FOUND);
            self.picked = (!found.is_empty()).then_some(0);
            self.groups = if found.is_empty() { Vec::new() } else { vec![Group { title: None, folder: None, apps: found }] };
        }
        self.laid = lay_out(&self.groups, self.sheet.cols, self.sheet.cell_w, self.sheet.cell_h);
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        if let Some(n) = self.tabs.iter().position(|t| *t == tab) {
            self.tabs_scroll.scroll_to_item(n);
        }
        if self.query.is_empty() {
            self.arrange(cx);
        } else {
            // Clearing the field triggers `arrange`.
            self.search.update(cx, |s, cx| s.set(cx, ""));
            self.query.clear();
            self.arrange(cx);
        }
    }

    fn next_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.tabs.len().max(1) as isize;
        let at = self.tabs.iter().position(|t| *t == self.tab).unwrap_or(0) as isize;
        let to = self.tabs.get((at + by).rem_euclid(n) as usize).copied().unwrap_or(Tab::All);
        self.show_tab(to, cx);
    }

    fn tab_name(&self, tab: Tab) -> String {
        match tab {
            Tab::All => "All".to_string(),
            Tab::Folder(f) => self.folders.get(f).map_or_else(String::new, |f| f.name.clone()),
            Tab::Kind(k) => k.name().to_string(),
        }
    }

    fn arrow(&mut self, key: &str, cx: &mut Context<Self>) {
        if crate::component_screen::drawn_by(|s| s.all_apps, cx).is_some() {
            // (How many it has in a row is its own.)
            self.picked = beside(self.laid.tiles.len(), self.picked, matches!(key, "right" | "down"));
            return cx.notify();
        }
        self.picked = step(&self.laid.rows, self.picked, key);
        if let Some(at) = self.picked {
            self.keep_in_view(at);
        }
        cx.notify();
    }

    fn keep_in_view(&self, at: usize) {
        let Some((_, g, _, y)) = self.laid.tiles.get(at).copied() else { return };
        let first_row = self.laid.tiles.iter().position(|t| t.1 == g).is_some_and(|first| self.laid.tiles[first].3 == y);
        let top = if first_row && self.groups.get(g).is_some_and(|g| g.title.is_some()) { y - HEAD } else { y };
        let scale = crate::look::scale();
        let now = -f32::from(self.scroll.offset().y) / scale;
        let to = reveal(now, self.sheet.body(), top, y + self.sheet.cell_h);
        if to != now {
            self.scroll.set_offset(Point::new(gpui::px(0.), gpui::px(-to * scale)));
        }
    }

    fn page(&mut self, by: f32, cx: &mut Context<Self>) {
        let scale = crate::look::scale();
        let most = (self.laid.height - self.sheet.body()).max(0.);
        let now = -f32::from(self.scroll.offset().y) / scale;
        let to = (now + by * (self.sheet.body() - self.sheet.cell_h)).clamp(0., most);
        self.scroll.set_offset(Point::new(gpui::px(0.), gpui::px(-to * scale)));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.going {
            return;
        }
        let key = event.keystroke.key.as_str();
        // The Escape that closed the previous overlay is never released here and would repeat.
        if event.is_held && matches!(key, "escape" | "enter") {
            return;
        }
        match key {
            "escape" if !self.query.is_empty() => self.search.update(cx, |s, cx| s.set(cx, "")),
            "escape" => self.go(false, window, cx),
            "enter" => {
                if let Some(at) = self.picked {
                    self.launch(at, window, cx);
                }
            }
            "pagedown" => self.page(1., cx),
            "pageup" => self.page(-1., cx),
            _ => {}
        }
    }

    fn launch(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((i, ..)) = self.laid.tiles.get(at).copied() else { return };
        self.picked = Some(at);
        self.open_app(i, window, cx);
    }

    fn open_app(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.all.get(i).cloned() else { return };
        let windows: Vec<(u64, String)> = cx.try_global::<crate::state::Shared>().map(|s| s.0.read(cx).windows.iter().map(|w| (w.id, w.app_id.clone())).collect()).unwrap_or_default();
        let mut known = apps::Apps::default();
        let open = windows.iter().find(|(_, app_id)| app_id.eq_ignore_ascii_case(&entry.id) || known.find(app_id).is_some_and(|a| a.id.eq_ignore_ascii_case(&entry.id)));
        match open {
            Some((id, _)) => {
                crate::niri::focus_window(*id);
                apps::note_used(&entry.id);
            }
            None => apps::start(&entry),
        }
        self.go(true, window, cx);
    }

    /// Blur and input region go at once, so what's behind takes clicks during the fade.
    fn go(&mut self, at_once: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.going {
            return;
        }
        self.going = true;
        if at_once {
            window.remove_window();
            return;
        }
        self.there.leave();
        window.set_input_region(Some(&[]));
        crate::surface::step_aside(self.outside, true, cx);
        self.keyboard.follow(true, window, cx);
        window.refresh();
        cx.notify();
    }

    fn come_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.there.come_back();
        self.going = false;
        window.set_input_region(None);
        crate::surface::step_aside(self.outside, false, cx);
        self.keyboard.follow(false, window, cx);
        window.refresh();
        cx.notify();
    }

    /// Kept in `KEPT` until the file reflects them.
    fn folders_changed(&mut self, cx: &mut Context<Self>) {
        let file = cx.try_global::<crate::settings::Now>().map(|n| n.0.read(cx).app_folders.clone()).unwrap_or_default();
        if let Ok(mut kept) = KEPT.lock() {
            // A write still pending: compare with what the file held before it.
            let was = match kept.take() {
                Some(k) if k.wrote != file => k.was,
                _ => file,
            };
            *kept = Some(app_folders::Kept { was, wrote: self.folders.clone() });
        }
        if self.folders.is_empty() {
            crate::settings::unset(&["namios", "all-apps", "folders"]);
        } else {
            crate::settings::set(&["namios", "all-apps", "folders"], app_folders::to_json(&self.folders));
        }
        self.arrange(cx);
    }

    fn app_menu(&mut self, at: usize, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        const OPEN: i32 = 1;
        const KEEP: i32 = 2;
        const REMOVE: i32 = 3;
        const OUT: i32 = 4;
        let Some((i, g, ..)) = self.laid.tiles.get(at).copied() else { return };
        let Some(entry) = self.all.get(i).cloned() else { return };
        self.picked = Some(at);
        cx.notify();
        let in_folder = self.groups.get(g).and_then(|g| g.folder).is_some();
        let pinned_now = cx.global::<crate::settings::Now>().0.read(cx).dock.pinned.clone();
        let pinned = pinned_now.iter().any(|p| p.eq_ignore_ascii_case(&entry.id));
        let mut entries = vec![menu::Entry::new(OPEN, "Open"), menu::Entry::new(KEEP, if pinned { "Remove from Dock" } else { "Keep in Dock" })];
        if in_folder {
            entries.push(menu::Entry::new(OUT, "Remove from Folder"));
        }
        if entry.flatpak && self.from_flathub.iter().any(|f| f.eq_ignore_ascii_case(&entry.id)) {
            entries.push(menu::Entry::line());
            entries.push(menu::Entry::new(REMOVE, "Remove…"));
        }
        let Some(me) = window.window_handle().downcast::<AllApps>() else { return };
        let id = entry.id.clone();
        let anchor = Bounds::new(event.position, size(gpui::px(1.), gpui::px(1.)));
        menu::open(window.window_handle(), anchor, menu::Place::Below, entries, Rc::new(move |chosen, cx| match chosen {
            OPEN => {
                let _ = me.update(cx, |this, window, cx| {
                    if !this.going {
                        this.open_app(i, window, cx);
                    }
                });
            }
            OUT => {
                let _ = me.update(cx, |this, _, cx| {
                    let ids: Vec<String> = this.all.iter().map(|e| e.id.clone()).collect();
                    let known = |a: &str| ids.iter().any(|i| i.eq_ignore_ascii_case(a));
                    app_folders::remove(&mut this.folders, &id, &known);
                    this.folders_changed(cx);
                });
            }
            KEEP => {
                let mut list = pinned_now.clone();
                if pinned {
                    list.retain(|p| !p.eq_ignore_ascii_case(&id));
                } else {
                    list.push(id.clone());
                }
                crate::settings::set(&["namios", "dock", "pinned"], serde_json::json!(list));
            }
            // Settings' Remove confirms first.
            REMOVE => {
                crate::niri::open_settings(&format!("app:flathub:{id}"));
                let _ = me.update(cx, |this, window, cx| this.go(true, window, cx));
            }
            _ => {}
        }), cx);
    }

    /// State for tests/vm-quick.sh in `$XDG_RUNTIME_DIR/nami-desktop-all-apps` (and `…-places`).
    fn note(&mut self) {
        let s = self.sheet;
        let id = |i: usize| self.all.get(i).map_or_else(String::new, |e| e.id.clone());
        let word = |t: String| t.replace(' ', "_");
        let picked = self.picked.and_then(|at| self.laid.tiles.get(at)).map_or("none".to_string(), |t| id(t.0));
        let first = self.laid.tiles.first().map_or("none".to_string(), |t| id(t.0));
        let mut distinct: Vec<usize> = self.laid.tiles.iter().map(|t| t.0).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let scrolled = -f32::from(self.scroll.offset().y) / crate::look::scale();
        let middle = |x: f32, y: f32| ((s.x + x + s.cell_w / 2.).round(), (s.y + HEADER + y - scrolled + ABOVE + s.icon / 2.).round());
        let (fx, fy) = self.laid.tiles.first().map_or((0., 0.), |t| middle(t.2, t.3));
        let tabs: Vec<String> = self.tabs.iter().map(|t| word(self.tab_name(*t))).collect();
        let said = format!(
            "tab={} tabs={} shown={} first={first} picked={picked} going={} first_at={fx},{fy} folders={}\n",
            word(self.tab_name(self.tab)),
            tabs.join(","),
            distinct.len(),
            self.going,
            self.folders.len()
        );
        let mut places = String::new();
        let mut seen = std::collections::HashSet::new();
        for (i, _, x, y) in &self.laid.tiles {
            let in_view = *y + s.cell_h > scrolled && *y < scrolled + s.body();
            if in_view && seen.insert(*i) {
                let (mx, my) = middle(*x, *y);
                places.push_str(&format!("{} {mx} {my}\n", id(*i)));
            }
        }
        if said != self.said || places != self.said_places {
            if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
                let dir = std::path::Path::new(&dir);
                let _ = std::fs::write(dir.join("nami-desktop-all-apps-places"), &places);
                let _ = std::fs::write(dir.join("nami-desktop-all-apps"), &said);
            }
            self.said = said;
            self.said_places = places;
        }
    }

    /// Rebuilt only on geometry, prerender or app list change; requests all icons so scrolling shows no gaps.
    fn prepare(&mut self, window: &mut Window, cx: &mut App) {
        let s = self.sheet;
        let room = s.cell_w - 2. * TILE_GAP - 2. * NAME_INSET;
        let labels_for = (room, crate::look::scale(), self.generation);
        if self.labels_for != Some(labels_for) {
            let font = gpui::Font { weight: FontWeight::NORMAL, ..gpui::font(crate::look::font()) };
            let wide = |t: &str| {
                let run = TextRun { len: t.len(), font: font.clone(), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
                f32::from(window.text_system().shape_line(SharedString::from(t.to_string()), px(s.label), &[run], None).width) / crate::look::scale()
            };
            self.labels = self.all.iter().map(|e| name_lines(&e.name, |t| wide(t) <= room).into_iter().map(SharedString::from).collect()).collect();
            self.labels_for = Some(labels_for);
        }
        let pics_for = (s.icon, crate::pictures::made(), self.generation);
        if self.pics_for != Some(pics_for) {
            let same = self.pics_for.is_some_and(|(icon, _, generation)| icon == s.icon && generation == self.generation);
            let old = std::mem::take(&mut self.pics);
            self.pics = self.all.iter().enumerate().map(|(i, e)| {
                let mut pic = Pic::of(e.icon.as_deref(), s.icon);
                // Keep the old image until the better one has loaded.
                if let Some(was) = old.get(i).filter(|_| same) {
                    pic.shown = was.shown.clone();
                    pic.sharp = was.sharp && was.want == pic.want;
                    pic.bad = was.bad;
                }
                pic
            }).collect();
            self.pics_for = Some(pics_for);
            self.pics_ready = false;
        }
        if !self.pics_ready {
            let mut ready = true;
            for pic in &mut self.pics {
                ready &= pic.ready(window, cx);
            }
            self.pics_ready = ready;
        }
    }

    fn picture(&self, i: usize) -> AnyElement {
        let size = self.sheet.icon;
        match self.pics.get(i) {
            Some(Pic { shown: Some(image), .. }) => img(image.clone()).size_full().into_any_element(),
            Some(Pic { file: Some(_), bad: false, .. }) => div().into_any_element(),
            _ => icons::letter_tile(&self.all[i].name, size).size_full().rounded(px(size * 0.24)).into_any_element(),
        }
    }

    fn tile(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let s = self.sheet;
        let (i, _, x, y) = self.laid.tiles[at];
        let picked = self.picked == Some(at);
        div()
            .id(("all-apps-app", at))
            .absolute()
            .left(px(x + TILE_GAP))
            .top(px(y))
            .w(px(s.cell_w - 2. * TILE_GAP))
            .h(px(s.cell_h))
            .rounded(crate::look::round(crate::look::shape::CONTROL))
            .cursor_pointer()
            .when(picked, |d| d.bg(color::row_picked()))
            .when(!picked, |d| d.hover(|h| h.bg(color::row_hover())))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(self.all[i].name.clone()))
            .child(div().absolute().top(px(ABOVE)).left(px((s.cell_w - 2. * TILE_GAP - s.icon) / 2.)).size(px(s.icon)).child(self.picture(i)))
            .child(
                div()
                    .absolute()
                    .left(px(NAME_INSET))
                    .right(px(NAME_INSET))
                    .top(px(ABOVE + s.icon + LABEL_GAP))
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_size(px(s.label))
                    .line_height(px(s.line))
                    .font_weight(FontWeight::NORMAL)
                    .children(self.labels.get(i).into_iter().flatten().map(|l| div().h(px(s.line)).whitespace_nowrap().child(l.clone()))),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.going {
                    this.launch(at, window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if !this.going {
                    this.app_menu(at, e, window, cx);
                }
            }))
            .into_any_element()
    }

    fn tab_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div().id("all-apps-tabs").flex().flex_none().items_center().gap(px(2.)).h(px(TAB_HEIGHT)).overflow_x_scroll().track_scroll(&self.tabs_scroll);
        for (n, tab) in self.tabs.iter().copied().enumerate() {
            let on = tab == self.tab && self.query.is_empty();
            row = row.child(
                div()
                    .id(("all-apps-tab", n))
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(TAB_HEIGHT))
                    .px(px(10.))
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(text::META))
                    .font_weight(FontWeight::MEDIUM)
                    .role(gpui::Role::Tab)
                    .when(on, |d| d.bg(rgb(color::accent_fill())).text_color(rgb(color::on_accent())))
                    .when(!on, |d| d.text_color(rgb(color::muted())).hover(|h| h.bg(color::row_hover()).text_color(rgb(color::text()))))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.show_tab(tab, cx)))
                    .child(self.tab_name(tab)),
            );
        }
        row.into_any_element()
    }
}

impl Render for AllApps {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.there.step();
        if shown.gone {
            window.remove_window();
            return div().into_any_element();
        }
        if let Some(drawn) = crate::component_screen::drawn_by(|s| s.all_apps, cx) {
            if self.going {
                window.remove_window();
                return div().into_any_element();
            }
            self.tell();
            return div()
                .size_full()
                .relative()
                .on_key_down(cx.listener(Self::key))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.go(true, window, cx)))
                // What's typed goes through the field, with its keys, its paste and its input method.
                .child(div().absolute().top_0().left_0().w(px(300.)).h(px(FIELD_HEIGHT)).opacity(0.).child(self.search.clone()))
                .child(drawn.placed(true, cx))
                .into_any_element();
        }
        if shown.moving {
            window.request_animation_frame();
        }
        let there = shown.open;
        let screen = window.viewport_size();
        let scale = crate::look::scale();
        let sheet = Sheet::of(f32::from(screen.width) / scale, f32::from(screen.height) / scale);
        if sheet != self.sheet {
            let cols_changed = sheet.cols != self.sheet.cols;
            self.sheet = sheet;
            if cols_changed {
                self.arrange(cx);
            } else {
                self.laid = lay_out(&self.groups, sheet.cols, sheet.cell_w, sheet.cell_h);
            }
        }
        self.prepare(window, cx);
        self.note();
        let s = self.sheet;
        let glass = crate::surface::glass(cx);
        let rise = if self.there.grows() { RISE * (1. - there) } else { 0. };

        let field = div()
            .id("all-apps-field")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(FIELD_HEIGHT))
            .px(px(10.))
            .rounded_full()
            .border_1()
            .border_color(color::module_line())
            .bg(color::steadied(crate::surface::well(0x12)))
            .shadow(crate::look::module_edge())
            .child(icons::glyph("search", 14., color::muted()))
            .child(div().flex_1().min_w_0().child(self.search.clone()));

        let tiles: Vec<AnyElement> = (0..self.laid.tiles.len()).map(|at| self.tile(at, cx)).collect();
        let heads = self.laid.heads.iter().map(|(title, y)| {
            div()
                .absolute()
                .left(px(PAD + ((s.cell_w - s.icon) / 2.).floor()))
                .top(px(*y))
                .h(px(HEAD))
                .flex()
                .items_end()
                .pb(px(4.))
                .text_size(px(text::CALLOUT))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.clone())
        });

        let empty = self.laid.tiles.is_empty().then(|| {
            let typed = self.query.clone();
            let find = typed.clone();
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .pb(px(32.))
                .text_color(rgb(color::muted()))
                .child(icons::glyph("apps", 32., color::faint()))
                .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::MEDIUM).text_color(rgb(color::text())).child(if typed.is_empty() { "No Apps".to_string() } else { format!("No Results for “{typed}”") }))
                .when(!typed.is_empty(), |d| {
                    d.child(
                        crate::surface::word_button("find-to-install", "Find Apps to Install…", cx)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, _| {
                                crate::niri::open_settings(&format!("find:{find}"));
                                window.remove_window();
                            }),
                    )
                })
        });

        let list = div()
            .id("all-apps-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().relative().w_full().h(px(self.laid.height)).children(heads).children(tiles));

        let panel = div()
            .id("all-apps-panel")
            .absolute()
            .left(px(s.x))
            .top(px(s.y + rise))
            .w(px(s.w))
            .h(px(s.h))
            .flex()
            .flex_col()
            .overflow_hidden()
            .opacity(there)
            // With glass, only the panel takes input and gets blurred; while closing, nothing does.
            .when(!self.going, |d| d.children(crate::surface::glass_region(RADIUS, cx)))
            .rounded(crate::look::round(RADIUS))
            .border_1()
            .border_color(crate::look::glass_line())
            .bg(crate::surface::panel_fill(cx))
            .shadow(crate::look::material(crate::look::Depth::Sheet))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .h(px(HEADER))
                    .px(px(PAD))
                    .pt(px(FIELD_TOP))
                    .gap(px(TABS_TOP))
                    .child(field)
                    .child(self.tab_row(cx)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .children(empty)
                    .children(crate::look::scroll_edge(&self.scroll, crate::look::Edge::Top, crate::surface::panel_fill(cx)))
                    .children(crate::look::scroll_edge(&self.scroll, crate::look::Edge::Bottom, crate::surface::panel_fill(cx)).map(|d| d.rounded_b(crate::look::round(RADIUS))))
                    .children(crate::look::scroll_indicator("all-apps", &self.scroll, window)),
            );

        div()
            .id("all-apps")
            .size_full()
            .relative()
            .font_family(crate::look::font())
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .on_key_down(cx.listener(Self::key))
            // Without glass the surface covers the screen, so outside clicks land here.
            .when(!glass, |d| d.on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.go(false, window, cx))))
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, categories: &str) -> Entry {
        let mut e = apps::test_entry(name, "");
        e.categories = categories.split(';').filter(|c| !c.is_empty()).map(String::from).collect();
        e
    }

    fn cats(s: &str) -> Vec<String> {
        s.split(';').filter(|c| !c.is_empty()).map(String::from).collect()
    }

    #[test]
    fn a_handful_of_kinds_from_what_the_entry_says() {
        let kinds = [
            ("Network;WebBrowser", Kind::Web),
            ("GNOME;GTK;Utility;Calculator;", Kind::Utilities),
            ("GNOME;GTK;Office;Calendar;Core;", Kind::Productivity),
            ("GNOME;GTK;Utility;TextEditor;", Kind::Productivity),
            ("GNOME;GTK;Graphics;2DGraphics;RasterGraphics;Viewer;", Kind::Creativity),
            ("GNOME;GTK;Office;Viewer;Graphics;2DGraphics;VectorGraphics;", Kind::Productivity),
            ("AudioVideo;Video;Player;GNOME;GTK;", Kind::Entertainment),
            ("GNOME;GTK;Music;Audio;AudioVideo;", Kind::Entertainment),
            ("System;TerminalEmulator;", Kind::Utilities),
            ("GNOME;GTK;Utility;Core;FileManager;", Kind::Utilities),
            ("GNOME;GTK;Graphics;Scanning;", Kind::Utilities),
            ("System;Settings;PackageManager;", Kind::Utilities),
            ("Education;Science;Math", Kind::Reading),
            ("Development;GTK;", Kind::Developer),
            ("Network;InstantMessaging;Chat;", Kind::Social),
            ("Network;Email;", Kind::Social),
            ("AudioVideo;AudioVideoEditing;", Kind::Creativity),
            ("Office;Finance;", Kind::Productivity),
        ];
        for (said, kind) in kinds {
            assert_eq!(kind_of(&cats(said)), kind, "{said}");
        }
        assert_eq!(kind_of(&cats("Network;FileTransfer;Game;")), Kind::Games);
        assert_eq!(kind_of(&cats("education;game")), Kind::Games);
        assert_eq!(kind_of(&cats("GTK;GNOME;X-Something;")), Kind::Other);
        assert_eq!(kind_of(&[]), Kind::Other);
    }

    fn all() -> Vec<Entry> {
        let mut all = vec![
            app("Firefox", "Network;WebBrowser;"),
            app("Calculator", "Utility;Calculator;"),
            app("Calendar", "GNOME;Office;Calendar;"),
            app("Mines", "Game;LogicGame;"),
            app("Chess", "Game;BoardGame;"),
            app("Files", "Utility;FileManager;"),
            app("Odd One", ""),
        ];
        by_name(&mut all);
        all
    }

    fn names(all: &[Entry], g: &Group) -> Vec<String> {
        g.apps.iter().map(|i| all[*i].name.clone()).collect()
    }

    #[test]
    fn grouped_by_kind_by_name_and_only_the_kinds_there_are() {
        let all = all();
        let shown = groups(&all, &[], &[], Tab::All, 7);
        let titles: Vec<_> = shown.iter().map(|g| g.title.clone().unwrap()).collect();
        assert_eq!(titles, ["Web", "Productivity", "Games", "Utilities", "Other"]);
        assert_eq!(names(&all, &shown[0]), ["Firefox"]);
        assert_eq!(names(&all, &shown[2]), ["Chess", "Mines"]);
        assert_eq!(names(&all, &shown[3]), ["Calculator", "Files"]);
        assert_eq!(tabs(&all, &[]), vec![Tab::All, Tab::Kind(Kind::Web), Tab::Kind(Kind::Productivity), Tab::Kind(Kind::Games), Tab::Kind(Kind::Utilities), Tab::Kind(Kind::Other)]);
        let games = groups(&all, &[], &[], Tab::Kind(Kind::Games), 7);
        assert_eq!(games.len(), 1);
        assert_eq!(names(&all, &games[0]), ["Chess", "Mines"]);
    }

    #[test]
    fn recents_first_a_row_of_them_at_most() {
        let all = all();
        let used: Vec<usize> = ["Files", "Mines", "Firefox", "Calculator"].iter().map(|n| all.iter().position(|e| e.name == *n).unwrap()).collect();
        let shown = groups(&all, &[], &used, Tab::All, 3);
        assert_eq!(shown[0].title.as_deref(), Some(RECENTS));
        assert_eq!(names(&all, &shown[0]), ["Files", "Mines", "Firefox"]);
        assert!(names(&all, &shown[3]).contains(&"Mines".to_string()));
        assert_ne!(groups(&all, &[], &[], Tab::All, 3)[0].title.as_deref(), Some(RECENTS));
        assert!(groups(&all, &[], &used, Tab::Kind(Kind::Games), 3).iter().all(|g| g.title.as_deref() != Some(RECENTS)));
        assert_eq!(groups(&all, &[], &[99, used[0]], Tab::All, 3)[0].apps, vec![used[0]]);
    }

    #[test]
    fn folders_are_groups_of_their_own() {
        let all = all();
        let folders = vec![Folder { name: "Play".into(), apps: vec!["mines".into(), "chess".into(), "gone".into()] }];
        let shown = groups(&all, &folders, &[], Tab::All, 7);
        assert_eq!(shown[0].title.as_deref(), Some("Play"));
        assert_eq!(shown[0].folder, Some(0));
        assert_eq!(names(&all, &shown[0]), ["Mines", "Chess"]);
        assert!(shown.iter().all(|g| g.title.as_deref() != Some("Games")));
        assert_eq!(tabs(&all, &folders)[..2], [Tab::All, Tab::Folder(0)]);
        let gone = vec![Folder { name: "Gone".into(), apps: vec!["x".into()] }];
        assert!(!tabs(&all, &gone).contains(&Tab::Folder(0)));
        assert!(groups(&all, &gone, &[], Tab::All, 7).iter().all(|g| g.folder.is_none()));
    }

    #[test]
    fn what_fits_well_first_and_only_it() {
        let all = vec![apps::test_entry("Text Editor", ""), apps::test_entry("Notes", "text;writing;"), apps::test_entry("Calculator", ""), apps::test_entry("Terminal", "")];
        let found = results(apps::find(&all, "text"), MOST_FOUND);
        assert_eq!(found[..2], [0, 1]);
        assert!(!found.contains(&2));
        assert_eq!(results(apps::find(&all, "calculatr"), MOST_FOUND).first(), Some(&2));
        assert_eq!(results((0..100).map(|i| (100, i)).collect(), 7).len(), 7);
        assert_eq!(results(vec![(100, 3), (20, 1), (60, 2)], 10), vec![3, 2]);
    }

    #[test]
    fn the_panel_in_the_middle_of_any_screen() {
        for (w, h) in [(1280., 800.), (1920., 1080.), (2560., 1440.), (1024., 600.), (800., 600.), (3840., 2160.)] {
            let s = Sheet::of(w, h);
            assert!(s.x >= 0. && s.x + s.w <= w && s.y >= 0. && s.y + s.h <= h, "{w}×{h}: {s:?}");
            assert!((s.x + s.w / 2. - w / 2.).abs() <= 1. && (s.y + s.h / 2. - h / 2.).abs() <= 1., "{w}×{h}: {s:?}");
            assert!((3..=7).contains(&s.cols) && s.body() >= s.cell_h, "{w}×{h}: {s:?}");
            assert!(PAD * 2. + s.cols as f32 * s.cell_w <= s.w + 0.5 && s.w < w, "{w}×{h}: {s:?}");
        }
        assert_eq!(Sheet::of(1920., 1080.).cols, 7);
        let mac = Sheet::of(1440., 900.);
        assert!(mac.cols == 7 && (520. ..=560.).contains(&mac.w) && (84. ..=94.).contains(&mac.cell_h) && mac.icon == 48. && mac.label == 11., "{mac:?}");
        assert_eq!(mac.cell_h, ABOVE + mac.icon + LABEL_GAP + 2. * mac.line + BELOW);
        assert_eq!(Sheet::of(2560., 1440.).icon, ICONS[2]);
        assert_eq!(Sheet::of(800., 600.).icon, ICONS[0]);
    }

    #[test]
    fn laid_out_a_row_at_a_time_under_each_name() {
        let groups = vec![Group { title: Some("A".into()), folder: None, apps: vec![0, 1, 2, 3, 4] }, Group { title: Some("B".into()), folder: None, apps: vec![5] }];
        let laid = lay_out(&groups, 3, 100., 90.);
        assert_eq!(laid.heads, vec![("A".to_string(), 0.), ("B".to_string(), HEAD + 2. * 90. + AFTER)]);
        assert_eq!(laid.rows, vec![(0, 3), (3, 2), (5, 1)]);
        assert_eq!(laid.tiles[4], (4, 0, PAD + 100., HEAD + 90.));
        assert_eq!(laid.tiles[5], (5, 1, PAD, 2. * HEAD + 2. * 90. + AFTER));
        assert_eq!(laid.height, 2. * HEAD + 3. * 90. + 2. * AFTER);
    }

    #[test]
    fn the_arrows_go_along_and_down_the_rows() {
        let rows = [(0, 3), (3, 2), (5, 3)];
        assert_eq!(step(&rows, None, "down"), Some(0));
        assert_eq!(step(&rows, Some(2), "right"), Some(3));
        assert_eq!(step(&rows, Some(3), "left"), Some(2));
        assert_eq!(step(&rows, Some(2), "down"), Some(4));
        assert_eq!(step(&rows, Some(4), "down"), Some(6));
        assert_eq!(step(&rows, Some(6), "up"), Some(4));
        assert_eq!(step(&rows, Some(1), "up"), Some(1));
        assert_eq!(step(&rows, Some(7), "down"), Some(7));
        assert_eq!(step(&rows, Some(7), "right"), Some(7));
        assert_eq!(step(&[], None, "right"), None);
    }

    #[test]
    fn the_one_picked_scrolled_into_view_as_little_as_it_can() {
        assert_eq!(reveal(0., 400., 100., 200.), 0.);
        assert_eq!(reveal(0., 400., 350., 450.), 50.);
        assert_eq!(reveal(300., 400., 100., 200.), 100.);
    }

    #[test]
    fn a_name_cut_by_its_letters() {
        let fits = |t: &str| t.chars().count() <= 10;
        assert_eq!(cut_to_fit("Files", fits), "Files");
        assert_eq!(cut_to_fit("Visual Studio Code", fits), "Visual St…");
        assert_eq!(cut_to_fit("Hello World Again", |t: &str| t.chars().count() <= 7), "Hello…");
        assert_eq!(cut_to_fit("Calculator", |_: &str| false), "C…");
    }

    #[test]
    fn a_name_over_two_lines_between_its_words() {
        let fits = |t: &str| t.chars().count() <= 12;
        assert_eq!(name_lines("Files", fits), ["Files"]);
        assert_eq!(name_lines("Text Editor", fits), ["Text Editor"]);
        for (name, last) in [("LibreOffice Writer", "Writer"), ("LibreOffice Calc", "Calc"), ("LibreOffice Impress", "Impress"), ("LibreOffice Base", "Base")] {
            assert_eq!(name_lines(name, fits), ["LibreOffice", last]);
        }
        assert_eq!(name_lines("VLC media player", fits), ["VLC media", "player"]);
        assert_eq!(name_lines("Document Viewer", fits), ["Document", "Viewer"]);
        assert_eq!(name_lines("GNU Image Manipulation Program", fits), ["GNU Image", "Manipulatio…"]);
        assert_eq!(name_lines("Visual Studio Code Insiders", fits), ["Visual", "Studio Code…"]);
        assert_eq!(name_lines("Extraordinarily", fits), ["Extraordinar", "ily"]);
        assert!(name_lines("A Rather Long Name For An App", fits).iter().all(|l| fits(l)));
    }

    #[test]
    fn a_component_goes_through_them_in_order() {
        assert_eq!((beside(3, None, true), beside(3, None, false)), (Some(0), Some(2)));
        assert_eq!((beside(3, Some(2), true), beside(3, Some(0), false)), (Some(0), Some(2)));
        assert_eq!(beside(0, Some(1), true), None);
    }

    #[test]
    fn by_name_as_a_person_reads_them() {
        let mut all = vec![apps::test_entry("files", ""), apps::test_entry("Calculator", ""), apps::test_entry("Btop", "")];
        by_name(&mut all);
        assert_eq!(all.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Btop", "Calculator", "files"]);
    }

    #[test]
    fn an_apps_from_flathub_by_its_id() {
        let words = "packages:\n  - firefox\n  - \"flathub:org.gnome.Characters\"\n  - flathub:com.github.tchx84.Flatseal: 1.0\n";
        assert_eq!(flathub_in(words), ["org.gnome.Characters", "com.github.tchx84.Flatseal"]);
    }
}
