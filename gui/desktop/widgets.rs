//! Desktop widgets on the wallpaper layer, snapped to a grid; Edit Widgets raises them
//! above windows with a gallery. Placement lives in user.nami (`namios: widgets: items:`).

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use crate::look::Press;
use gpui::{Animation, AnimationExt, AnyElement, App, Bounds, Context, ElementId, FocusHandle, FontWeight, Global, MouseButton, PlatformDisplay, Point, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, point, rgb, rgba, size};

use crate::extras::Shared as Extras;
use crate::icons::glyph;
use crate::motion::{self, Sprung};
use crate::tip::Tip;
use crate::look::{Stop, color, px, shape, text};
use crate::settings::Now;
use crate::state::State;
use crate::widget_data;
use crate::widget_faces::{self as faces, Data, Do, Look, Picture, Place, WeatherNow};
use crate::widget_layout::{self as layout, Item, KINDS, Kind, Size};

pub struct Widgets {
    state: Entity<State>,
    /// To check whether windows cover it.
    output: Option<uuid::Uuid>,
    /// Above windows (Edit Widgets).
    editing: bool,
    drag: Option<Drag>,
    dropped: Option<Dropped>,
    focus: FocusHandle,
}

use gpui::Entity;

#[derive(Clone)]
struct Drag {
    index: usize,
    grab: Point<f32>,
    start: Point<f32>,
    now: Point<f32>,
    moved: bool,
    /// For the release velocity.
    track: (motion::Track, motion::Track),
    /// So the drop target catches up once the pointer rests.
    looking_again: bool,
}

impl Drag {
    fn at(&self) -> (f32, f32) {
        (self.now.x - self.grab.x, self.now.y - self.grab.y)
    }

    fn speed(&self) -> (f32, f32) {
        (self.track.0.speed(), self.track.1.speed())
    }
}

/// Per ms: slow set-downs land in place, flicks carry a cell or two.
const THROWN_DECELERATION: f32 = 0.99;

/// `speed`: points/s. The cell nearest its projected resting point.
fn landing(at: (f32, f32), speed: (f32, f32), pad: f32, size: Size, grid: (i32, i32)) -> (i32, i32) {
    let on = |v: f32| motion::project(v, THROWN_DECELERATION);
    layout::nearest(at.0 + on(speed.0) - pad, at.1 + on(speed.1), size, grid)
}

/// Separate x/y springs; `n` gives each drop's fade a unique id.
struct Dropped {
    index: usize,
    x: Sprung,
    y: Sprung,
    thrown: bool,
    n: u64,
    frame: Option<Instant>,
}

/// Shown until read back from the user's file.
#[derive(Default)]
struct Pending(Option<Vec<Item>>);
impl Global for Pending {}

/// One per screen.
#[derive(Default)]
struct Editing(Vec<WindowHandle<Widgets>>);
impl Global for Editing {}

static DROPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn open(state: Entity<State>, display: &dyn PlatformDisplay, editing: bool, cx: &mut App) -> Option<WindowHandle<Widgets>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(display.bounds())),
        titlebar: None,
        focus: editing,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: if editing { "nami-desktop:widgets-edit".into() } else { "nami-desktop:widgets".into() },
            layer: if editing { Layer::Top } else { Layer::Bottom },
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            keyboard_interactivity: if editing { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None },
            ..Default::default()
        }),
        ..Default::default()
    };
    let output = display.uuid().ok();
    crate::surface::said(
        "the widgets",
        cx.open_window(options, |window, cx| {
            crate::surface::follow_theme(window, cx);
            let (now, extras, live) = (cx.global::<Now>().0.clone(), cx.global::<Extras>().0.clone(), cx.global::<widget_data::Shared>().0.clone());
            cx.new(|cx| {
                cx.observe(&state, |_, _, cx| cx.notify()).detach();
                cx.observe(&now, |_, _, cx| {
                    let read = cx.global::<Now>().0.read(cx).widgets.layout.items.clone();
                    let pending = &mut cx.default_global::<Pending>().0;
                    if pending.as_ref().is_some_and(|p| *p == read) {
                        *pending = None;
                    }
                    cx.notify()
                })
                .detach();
                cx.observe(&extras, |_, _, cx| cx.notify()).detach();
                cx.observe(&live, |_, _, cx| cx.notify()).detach();
                if let Some(pods) = crate::airpods::entity(cx) {
                    cx.observe(&pods, |_, _, cx| cx.notify()).detach();
                }
                let focus = cx.focus_handle();
                if editing {
                    window.focus(&focus, cx);
                }
                Widgets { state, output, editing, drag: None, dropped: None, focus }
            })
        }),
    )
    .ok()
}

pub fn edit(on: bool, cx: &mut App) {
    // The gallery offers Batteries only when a device has one.
    crate::widget_data::GALLERY.store(on, std::sync::atomic::Ordering::Relaxed);
    let was = std::mem::take(&mut cx.default_global::<Editing>().0);
    // Called from inside a window being closed, which can't update itself: defer.
    cx.defer(move |cx| {
        for window in was {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    });
    if on {
        let state = cx.global::<crate::state::Shared>().0.clone();
        let opened: Vec<_> = cx.displays().iter().filter_map(|d| open(state.clone(), d.as_ref(), true, cx)).collect();
        cx.default_global::<Editing>().0 = opened;
    }
    cx.refresh_windows();
}

pub fn editing(cx: &App) -> bool {
    cx.try_global::<Editing>().is_some_and(|e| !e.0.is_empty())
}

fn current_items(cx: &App) -> Vec<Item> {
    cx.try_global::<Pending>().and_then(|p| p.0.clone()).unwrap_or_else(|| cx.global::<Now>().0.read(cx).widgets.layout.items.clone())
}

fn save(items: Vec<Item>, cx: &mut App) {
    // The `items` list replaces the legacy per-widget switches.
    let legacy = cx.global::<Now>().0.read(cx).widgets.legacy;
    if legacy {
        for old in ["clock", "month", "weather", "system", "corner"] {
            crate::settings::unset(&["namios", "widgets", old]);
        }
    }
    crate::settings::set(&["namios", "widgets", "items"], layout::items_value(&items));
    cx.default_global::<Pending>().0 = Some(items);
    cx.refresh_windows();
}

pub fn add(kind: Kind, size: Size, cx: &mut App) {
    let mut now = current_items(cx);
    now.push(Item::new(kind, size));
    save(now, cx);
}

fn remove(index: usize, cx: &mut App) {
    let mut now = current_items(cx);
    if index < now.len() {
        now.remove(index);
        save(now, cx);
    }
}

fn resize(index: usize, to: Size, cx: &mut App) {
    let mut now = current_items(cx);
    if let Some(item) = now.get_mut(index) {
        item.size = to;
        save(now, cx);
    }
}

/// The chosen text size.
fn scale() -> f32 {
    crate::look::scale()
}

fn pointer(p: Point<gpui::Pixels>) -> Point<f32> {
    point(f32::from(p.x) / scale(), f32::from(p.y) / scale())
}

/// "Europe/Copenhagen" gives "Copenhagen".
fn here() -> String {
    std::fs::read_link("/etc/localtime").ok().and_then(|l| l.file_name().map(|n| n.to_string_lossy().replace('_', " "))).unwrap_or_default()
}

pub const PLACES: [&str; 8] = ["~", "~/Documents", "~/Downloads", "~/Pictures", "~/Music", "~/Videos", "firefox", "org.gnome.TextEditor"];

fn places_of(item: &Item) -> Vec<String> {
    if item.extra.is_empty() { PLACES.map(String::from).to_vec() } else { item.extra.clone() }
}

/// `None` means it's an app id.
fn place_path(entry: &str) -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    if entry == "~" {
        return Some(home);
    }
    if let Some(rest) = entry.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    entry.starts_with('/').then(|| std::path::PathBuf::from(entry))
}

pub fn place_for(entry: &str) -> Option<Place> {
    if let Some(path) = place_path(entry) {
        if !path.is_dir() {
            return None;
        }
        let name = if entry == "~" { "Home".to_string() } else { path.file_name()?.to_string_lossy().into_owned() };
        let icon = match name.as_str() {
            "Home" => "home",
            "Pictures" => "image",
            "Music" => "music",
            "Videos" => "video",
            "Downloads" => "download",
            "Documents" => "text",
            _ => "folder",
        };
        return Some(Place { name, picture: Picture::Glyph(icon) });
    }
    let app = crate::apps::Apps::look(entry)?;
    Some(Place { name: app.name.clone(), picture: app.icon.clone().map_or(Picture::Glyph("apps"), Picture::File) })
}

/// `x`: where it was pressed, for what opens under the bar.
fn open_for(item: &Item, x: f32, cx: &mut App) {
    let has = |id: &str| crate::apps::Apps::look(id).is_some();
    match item.kind {
        Kind::Clock => {
            if has("org.gnome.clocks") { crate::apps::start_id("org.gnome.clocks") } else { crate::niri::open_settings("datetime") }
        }
        Kind::Calendar => {
            if has("org.gnome.Calendar") { crate::apps::start_id("org.gnome.Calendar") } else { crate::calendar::toggle(cx, false) }
        }
        Kind::Weather => {
            if has("org.gnome.Weather") {
                crate::apps::start_id("org.gnome.Weather")
            } else {
                let place = cx.global::<Extras>().0.read(cx).weather.as_ref().map(|w| w.place.clone()).unwrap_or_default();
                let address = format!("https://www.yr.no/en/search?q={}", place.replace(' ', "+"));
                crate::bounded::go(std::process::Command::new("xdg-open").arg(address));
            }
        }
        Kind::System => crate::monitor::open(cx),
        Kind::Battery => crate::niri::open_settings("power"),
        Kind::Playing => {
            let app = cx.global::<widget_data::Shared>().0.read(cx).playing.as_ref().map(|p| p.app.to_lowercase()).unwrap_or_default();
            let state = cx.global::<crate::state::Shared>().0.read(cx);
            if let Some(w) = state.windows.iter().find(|w| !app.is_empty() && w.app_id.to_lowercase().contains(&app)) {
                crate::niri::focus_window(w.id);
            }
        }
        Kind::Photos => {
            if let Some(original) = cx.global::<widget_data::Shared>().0.read(cx).photo_original.clone() {
                crate::bounded::go(std::process::Command::new("xdg-open").arg(original));
            } else if let Some(home) = std::env::var_os("HOME") {
                crate::bounded::go(std::process::Command::new("xdg-open").arg(std::path::Path::new(&home).join("Pictures")));
            }
        }
        Kind::Note => {
            let file = widget_data::note_file();
            if !file.exists() {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&file, "");
            }
            crate::bounded::go(std::process::Command::new("xdg-open").arg(file));
        }
        Kind::Places => {}
        Kind::Plugin(_) => crate::plugin_desk::open_for(item.kind, x, cx),
    }
}

fn act(item: &Item, what: Do, _cx: &mut App) {
    let player = |what: &str| crate::bounded::go(std::process::Command::new("playerctl").arg(what));
    match what {
        Do::PlayPause => {
            player("play-pause");
        }
        Do::Next => {
            player("next");
        }
        Do::Previous => {
            player("previous");
        }
        Do::Place(i) => {
            let Some(entry) = places_of(item).get(i).cloned() else { return };
            match place_path(&entry) {
                Some(path) => crate::bounded::go(std::process::Command::new("xdg-open").arg(path)),
                None => {
                    crate::apps::start_id(&entry);
                    true
                }
            };
        }
    };
}

/// Whether the desktop is seen on any screen: a workspace shown with no window on it. (Or the
/// widgets are raised, to arrange them.)
pub fn seen(cx: &App) -> bool {
    let state = cx.global::<crate::state::Shared>().0.read(cx);
    editing(cx) || state.workspaces.iter().filter(|w| w.active).any(|w| !state.windows.iter().any(|x| !x.minimized && !x.hidden && x.workspace == Some(w.id)))
}

/// The plugins with a widget placed.
pub fn plugins_placed(cx: &App) -> Vec<String> {
    let mut all: Vec<String> = current_items(cx).iter().filter_map(|i| i.kind.plugin().map(String::from)).collect();
    all.sort();
    all.dedup();
    all
}

impl Widgets {
    fn covered(&self, cx: &App) -> bool {
        let state = self.state.read(cx);
        let mine = |output: &str| self.output.is_none() || Some(crate::surface::output_id(output)) == self.output;
        let in_view: Vec<u64> = state.workspaces.iter().filter(|w| w.active && mine(&w.output)).map(|w| w.id).collect();
        state.windows.iter().any(|w| !w.minimized && !w.hidden && w.workspace.is_some_and(|id| in_view.contains(&id)))
    }

    fn data(&self, items: &[Item], cx: &App) -> Data {
        let settings = cx.global::<Now>().0.read(cx);
        let state = self.state.read(cx);
        let extras = cx.global::<Extras>().0.read(cx);
        let live = cx.global::<widget_data::Shared>().0.read(cx);
        let tm = crate::system::local_now();
        let mut d = Data {
            hour: tm.tm_hour as u32,
            minute: tm.tm_min as u32,
            second: tm.tm_sec as u32,
            time: crate::system::clock_of(&tm, &settings.bar.clock, false),
            weekday: crate::system::strftime(c"%A", &tm),
            date: crate::system::strftime(crate::system::dated(c"%-d %B", c"%B %-d"), &tm),
            here: here(),
            year: tm.tm_year + 1900,
            month: tm.tm_mon as u32,
            today: tm.tm_mday as u32,
            cities: live.cities.clone(),
            events: live.events.clone(),
            fahrenheit: settings.weather_fahrenheit,
            processor: live.processor_history.last().map_or(state.processor, |p| *p as u32),
            memory: live.memory_history.last().map_or(state.memory, |m| *m as u32),
            memory_said: live.memory_said.clone(),
            disk: live.disk,
            disk_said: live.disk_said.clone(),
            processor_history: live.processor_history.clone(),
            memory_history: live.memory_history.clone(),
            playing: live.playing.clone(),
            note: live.note.clone(),
            ..Data::default()
        };
        d.weather = Some(match &extras.weather {
            Some(w) => {
                let (high, low) = w.days.first().map_or((w.now, w.now), |(_, _, h, l)| (*h, *l));
                let stale = w.stale.then(|| format!("Updated {}", crate::system::clock_of(&crate::system::local(w.at), &settings.bar.clock, false)));
                WeatherNow::Here(faces::Weather { place: w.place.clone(), now: w.now, code: w.code, day: w.day, high, low, hours: w.hours.clone(), days: w.days.clone(), stale })
            }
            None if extras.weather_failed => WeatherNow::Offline,
            None => WeatherNow::Waiting,
        });
        if let Some(b) = state.battery {
            d.charges.push(faces::Charge::new("This computer", if b.charging { "battery-charging" } else { "battery" }, b.percent, b.charging));
        }
        // UPower reports AirPods as one battery, if at all.
        let pods: Vec<crate::pods::Pods> = crate::airpods::entity(cx).map(|p| p.read(cx).all.iter().filter(|p| p.connected).cloned().collect()).unwrap_or_default();
        for p in &pods {
            d.charges.extend(faces::pods_charges(p));
        }
        d.charges.extend(live.devices.iter().filter(|c| !pods.iter().any(|p| p.address.eq_ignore_ascii_case(&c.address))).cloned());
        for p in crate::phones::status(cx).into_iter().flat_map(|s| s.phones).filter(|p| p.paired && p.connected) {
            if let Some(b) = p.battery {
                d.charges.push(faces::Charge::new(&p.name, "phone", u32::from(b), p.charging));
            }
        }
        let _ = items;
        d
    }
}

fn menu_entry(id: i32, label: &str, ticked: bool) -> crate::menu::Entry {
    crate::menu::Entry { label: label.into(), enabled: true, separator: false, ticked, children: Vec::new(), keys: None, id }
}

const EDIT: i32 = 100;
const REMOVE: i32 = 101;

impl Render for Widgets {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = current_items(cx);
        let editing_elsewhere = !self.editing && editing(cx);
        let viewport = window.viewport_size();
        let grid = layout::grid_of(f32::from(viewport.width) / scale(), f32::from(viewport.height) / scale());
        let pad = layout::pad(f32::from(viewport.width) / scale(), f32::from(viewport.height) / scale());
        let origin = |at: (i32, i32)| {
            let (x, y) = layout::origin(at);
            (x + pad, y)
        };
        let right = cx.global::<Now>().0.read(cx).widgets.right;
        let tint = cx.global::<Now>().0.read(cx).widgets.layout.tint;
        let (items, places) = layout::here(&listed, grid, right);
        let quiet = tint && !self.editing && self.drag.is_none() && self.covered(cx);
        let look = Look { quiet };
        let mut data = self.data(&items, cx);
        let batteries = !data.charges.is_empty();
        let live = cx.global::<widget_data::Shared>().0.read(cx).clone();
        // Higher opacity without blur, lower when dimmed.
        let fill = crate::look::frosted(color::panel(), if quiet { crate::look::Pane::QuietWidget } else { crate::look::Pane::Widget });

        let mut rects: Vec<Option<(f32, f32, Size)>> = Vec::new();
        for (i, (item, at)) in items.iter().zip(&places).enumerate() {
            let Some(at) = at else {
                rects.push(None);
                continue;
            };
            let (x, y) = origin(*at);
            let held = self.drag.as_ref().filter(|d| d.index == i && d.moved).map(Drag::at);
            let (x, y) = held.unwrap_or((x, y));
            rects.push(Some((x, y, item.size)));
        }
        let mut taken: Vec<(i32, i32, i32, i32)> = items.iter().zip(&places).filter_map(|(i, p)| Some(i.rect((*p)?))).collect();
        let mut plugin_cards = Vec::new();
        for card in cx.global::<Extras>().0.read(cx).cards.iter().filter(|c| !c.text.is_empty()) {
            if let Some(at) = layout::free_place(Size::Medium, &taken, grid, None, right) {
                taken.push((at.0, at.1, 4, 2));
                let (x, y) = origin(at);
                rects.push(Some((x, y, Size::Medium)));
                plugin_cards.push((x, y, card.clone()));
            }
        }

        // Only widgets take the pointer; when editing, everything.
        if self.editing {
            window.set_input_region(None);
        } else if editing_elsewhere {
            window.set_input_region(Some(&[]));
        } else {
            let mut region = Vec::new();
            for (x, y, s) in rects.iter().flatten() {
                let (w, h) = s.pixels();
                let k = scale();
                region.extend(crate::surface::rounded(Bounds::new(point(gpui::px(x * k), gpui::px(y * k)), size(gpui::px(w * k), gpui::px(h * k))), faces::RADIUS));
            }
            window.set_input_region(Some(&region));
        }

        let target = self.drag.as_ref().filter(|d| d.moved).and_then(|d| {
            let item = items.get(d.index)?;
            Some((landing(d.at(), d.speed(), pad, item.size, grid), item.size))
        });
        let t = Instant::now();
        let mut moving = false;

        let mut cards: Vec<AnyElement> = Vec::new();
        if let Some(((c, r), s)) = target {
            let (x, y) = origin((c, r));
            let (w, h) = s.pixels();
            cards.push(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded(px(faces::RADIUS)).bg(rgba(0xffffff1f)).border_2().border_color(rgba(0xffffff66)).into_any_element());
        }
        if !editing_elsewhere {
            for (i, item) in items.iter().enumerate() {
                let Some((x, y, s)) = rects[i] else { continue };
                if item.kind == Kind::Photos {
                    data.photo = live.photos.iter().find(|(size, _)| *size == s).map(|(_, f)| f.clone());
                }
                if item.kind == Kind::Places {
                    data.places = places_of(item).iter().filter_map(|e| live.places.iter().find(|(k, _)| k == e).map(|(_, p)| p.clone())).collect();
                }
                let held = self.drag.as_ref().is_some_and(|d| d.index == i && d.moved);
                // A re-grab mid-way picks up from where it is.
                let mut fade = None;
                let (x, y) = match self.dropped.as_mut().filter(|d| d.index == i && !held) {
                    Some(d) if motion::moves(cx) => {
                        let dt = d.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
                        d.frame = Some(t);
                        let spring = if d.thrown { motion::THROWN } else { motion::OPEN };
                        d.x.aim(x);
                        d.y.aim(y);
                        moving |= d.x.step(spring, dt) | d.y.step(spring, dt);
                        (d.x.now, d.y.now)
                    }
                    Some(d) => {
                        fade = motion::reduced().then_some(d.n);
                        (x, y)
                    }
                    None => (x, y),
                };
                let item_for_act = item.clone();
                let actor: faces::Act = Rc::new(move |what, cx| act(&item_for_act, what, cx));
                let face = match item.kind.plugin().and_then(|id| crate::plugin_desk::face(id, quiet, self.editing, cx)) {
                    Some(view) => view.into_any_element(),
                    None => faces::face(i, item, &data, look, actor),
                };
                let card = faces::frame(s, fill).child(face);
                let item_for_menu = item.clone();
                let handle = window.window_handle();
                let mut wrapper = div()
                    .id(ElementId::Name(format!("widget-{i}").into()))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .when(held, |d| d.opacity(0.92))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            let p = pointer(e.position);
                            cx.stop_propagation();
                            let track = (motion::Track::along(p.x, x), motion::Track::along(p.y, y));
                            this.drag = Some(Drag { index: i, grab: point(p.x - x, p.y - y), start: p, now: p, moved: false, track, looking_again: false });
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(MouseButton::Right, move |e, _, cx| {
                        cx.stop_propagation();
                        let anchor = Bounds::new(e.position, size(gpui::px(1.), gpui::px(1.)));
                        let current = item_for_menu.size;
                        // (A plugin's has the one size.)
                        let sizes = item_for_menu.kind.sizes();
                        let mut entries: Vec<crate::menu::Entry> = sizes.iter().enumerate().filter(|_| sizes.len() > 1).map(|(n, s)| menu_entry(n as i32, s.name(), *s == current)).collect();
                        if !entries.is_empty() { entries.push(crate::menu::Entry { label: String::new(), enabled: false, separator: true, ticked: false, children: Vec::new(), keys: None, id: 0 }); }
                        entries.push(menu_entry(EDIT, "Edit Widgets…", false));
                        entries.push(menu_entry(REMOVE, "Remove Widget", false));
                        crate::menu::open(handle, anchor, crate::menu::Place::Below, entries, Rc::new(move |chosen, cx| match chosen {
                            EDIT => edit(true, cx),
                            REMOVE => remove(i, cx),
                            n if (n as usize) < sizes.len() => resize(i, sizes[n as usize], cx),
                            _ => {}
                        }), cx);
                    })
                    .child(card);
                if self.editing {
                    wrapper = wrapper.child(
                        div()
                            .id(ElementId::Name(format!("widget-remove-{i}").into()))
                            .absolute()
                            .top(px(-8.))
                            .left(px(-8.))
                            .size(px(24.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(color::panel()))
                            .border_1()
                            .border_color(rgb(color::line()))
                            .shadow(crate::look::soft_shadow())
                            .cursor_pointer()
                            .press()
                            .hover(|s| s.bg(rgb(color::soft())))
                            .role(gpui::Role::Button)
                            .aria_label("Remove Widget")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| remove(i, cx))
                            .tip("Remove Widget")
                            .child(glyph("minus", 14., color::text())),
                    );
                }
                cards.push(match fade {
                    Some(n) => motion::fade_in(ElementId::Name(format!("drop-{i}-{n}").into()), wrapper),
                    None => wrapper.into_any_element(),
                });
            }
        }
        if moving {
            window.request_animation_frame();
        } else if motion::moves(cx) && self.dropped.as_ref().is_some_and(|d| d.x.settled() && d.y.settled()) {
            self.dropped = None;
        }

        if !editing_elsewhere {
            for (x, y, card) in plugin_cards {
                cards.push(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .child(
                            faces::frame(Size::Medium, fill).child(
                                div()
                                    .size_full()
                                    .p(px(16.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(if quiet { color::muted() } else { color::text() })).child(card.title.clone()))
                                    .children(card.text.lines().take(6).map(|l| div().text_size(px(text::META)).line_height(px(16.)).child(crate::tip::cut(l.to_string())))),
                            ),
                        )
                        .into_any_element(),
                );
            }
        }
        let editing = self.editing;
        let root = div()
            .id("widgets")
            .size_full()
            .relative()
            .font_family("Geist")
            .text_color(rgb(color::text()))
            .track_focus(&self.focus)
            .on_key_down(|e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" || e.keystroke.key == "enter" {
                    edit(false, cx);
                }
            })
            .when(editing, |d| {
                d.bg(rgba(0x0000004d)).on_mouse_down(MouseButton::Left, |_, _, cx| {
                    edit(false, cx);
                })
            })
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if let Some(d) = this.drag.as_mut() {
                    d.now = pointer(e.position);
                    d.track.0.moved(d.now.x, 0.);
                    d.track.1.moved(d.now.y, 0.);
                    if !d.moved && ((d.now.x - d.start.x).powi(2) + (d.now.y - d.start.y).powi(2)) > 16. {
                        d.moved = true;
                    }
                    if d.moved {
                        // Redraw 120 ms later so the target settles under a resting pointer.
                        if !d.looking_again {
                            d.looking_again = true;
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(Duration::from_millis(120)).await;
                                let _ = this.update(cx, |this, cx| {
                                    if let Some(d) = this.drag.as_mut() {
                                        d.looking_again = false;
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _: &gpui::MouseUpEvent, window, cx| {
                    let Some(d) = this.drag.take() else { return };
                    let items = current_items(cx);
                    let Some(item) = items.get(d.index).cloned() else { return };
                    if d.moved {
                        let viewport = window.viewport_size();
                        let grid = layout::grid_of(f32::from(viewport.width) / scale(), f32::from(viewport.height) / scale());
                        let pad = layout::pad(f32::from(viewport.width) / scale(), f32::from(viewport.height) / scale());
                        let right = cx.global::<Now>().0.read(cx).widgets.right;
                        let (items, places) = layout::here(&items, grid, right);
                        let item = &items[d.index];
                        let (from, speed) = (d.at(), d.speed());
                        let to = landing(from, speed, pad, item.size, grid);
                        let (x, y) = layout::origin(to);
                        let (mut sx, mut sy) = (Sprung::default(), Sprung::default());
                        sx.throw(from.0, speed.0, x + pad);
                        sy.throw(from.1, speed.1, y);
                        let n = DROPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let thrown = speed.0.hypot(speed.1) > 200.;
                        this.dropped = Some(Dropped { index: d.index, x: sx, y: sy, thrown, n, frame: None });
                        save(layout::moved(&items, &places, d.index, to, grid), cx);
                    } else if !editing {
                        open_for(&item, d.start.x * scale(), cx);
                    }
                    cx.notify();
                }),
            )
            .children(cards)
            .when(editing, |d| d.child(gallery_coming(batteries, cx)));
        let id = ElementId::Name(format!("quiet-{quiet}").into());
        root.with_animation(id, Animation::new(crate::motion::ms(250)).with_easing(crate::motion::ease_out()), move |el, t| el.opacity(if quiet { 1. - 0.18 * t } else { 0.82 + 0.18 * t }))
    }
}

/// Tiles are added small; right-click for other sizes.
fn gallery_coming(batteries: bool, cx: &mut Context<Widgets>) -> gpui::AnyElement {
    use crate::motion;
    if motion::reduced() {
        return motion::fade_in("gallery-in", gallery(batteries, cx));
    }
    gallery(batteries, cx)
        .with_animation("gallery-in", gpui::Animation::new(motion::ms(motion::ENTER)).with_easing(motion::ease_out()), |el, t| el.opacity(t).bottom(px(16. - 12. * (1. - t))))
        .into_any_element()
}

fn gallery(batteries: bool, cx: &mut Context<Widgets>) -> gpui::Div {
    let tile = |kind: Kind, cx: &mut Context<Widgets>| {
        div()
            .id(ElementId::Name(format!("add-{}", kind.word()).into()))
            .w(px(108.))
            .h(px(92.))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .rounded(px(shape::CARD))
            .bg(rgb(color::soft()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(color::line())))
            .press()
            .stop(cx)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| add(kind, kind.sizes()[0], cx))
            .when(matches!(kind, Kind::Clock), |d| d.child(crate::look::placed("widgets-add-clock")))
            .child(div().size(px(36.)).flex().items_center().justify_center().rounded(px(shape::CONTROL)).bg(crate::surface::well(0x0f)).child(glyph(kind.icon(), 18., color::text())))
            .child(div().max_w_full().px(px(6.)).text_size(px(text::META)).font_weight(FontWeight::MEDIUM).child(crate::tip::cut(kind.name())))
    };
    let tiles: Vec<_> = KINDS.into_iter().chain(layout::plugin_kinds()).filter(|k| k.offered(batteries)).map(|k| tile(k, cx)).collect();
    div()
        .absolute()
        .bottom(px(16.))
        .left(px(16.))
        .right(px(16.))
        .flex()
        .justify_center()
        .child(
            div()
                .id("gallery")
                .max_w(px(1180.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(16.))
                .rounded(px(shape::FLOATING))
                .bg(rgb(color::panel()))
                .border_1()
                .border_color(rgb(color::line()))
                .shadow(crate::look::lifted_shadow())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().flex().flex_col().child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Add Widgets")).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("Click a widget to add it. Drag to move a widget, or right-click to change its size.")))
                        .child(crate::look::button("widgets-done", "Done", true, true).stop(cx).child(crate::look::placed("widgets-done")).on_click(|_, _, cx| edit(false, cx))),
                )
                .child(div().id("gallery-tiles").flex().gap(px(10.)).overflow_x_scroll().children(tiles)),
        )
}

#[cfg(test)]
mod tests {
    use super::landing;
    use crate::widget_layout::{Size, nearest, origin};

    #[test]
    fn a_widget_thrown_lands_where_it_was_going() {
        let grid = (12, 8);
        let at = origin((3, 2));
        assert_eq!(landing(at, (0., 0.), 0., Size::Small, grid), (3, 2));
        assert_eq!(landing(at, (0., 0.), 0., Size::Small, grid), nearest(at.0, at.1, Size::Small, grid));
        assert_eq!(landing(at, (150., -150.), 0., Size::Small, grid), (3, 2));
        assert_eq!(landing(at, (1000., 0.), 0., Size::Small, grid), (4, 2));
        assert_eq!(landing(at, (0., 2000.), 0., Size::Small, grid), (3, 4));
        assert_eq!(landing(at, (-50000., 50000.), 0., Size::Large, grid), (0, 4));
    }
}
