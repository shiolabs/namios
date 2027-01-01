//! The dock: pinned and running apps on one edge of each screen, Trash last.
//! Icons magnify under the pointer, out of the background; files dropped on an app open in it, on the Trash they are trashed.

use std::rc::Rc;
use std::time::Instant;

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt, App, Bounds, Context, CursorStyle, DragMoveEvent, ElementId, Entity, ExternalPaths, FontWeight, MouseButton, MouseMoveEvent, PlatformDisplay, Pixels, Point, TouchDragEvent, TouchPhase,
    Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, img, point, pulsating_between, rgb, size,
};
use crate::look::px;

use crate::apps::{self, Apps};
use crate::icons::glyph;
use crate::look::color;
use crate::look::text;
use crate::settings::{self, Position, Settings};
use crate::state::State;
use crate::{menu, niri, trash};

const PADDING: f32 = 6.;
const GAP: f32 = 4.;
const EDGE: f32 = 8.;
const LABEL: f32 = 34.;
const LABEL_BESIDE: f32 = 190.;
/// Includes the gap after it.
const SEPARATOR: f32 = 13.;
const RADIUS: f32 = crate::look::shape::FLOATING;
const DOT: f32 = 4.;
/// Seconds; mostly settled after about three.
const GROWING: f32 = 0.05;
const COMING: f32 = 0.06;
const LINGER: std::time::Duration = std::time::Duration::from_millis(500);
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(100);

pub struct Dock {
    state: Entity<State>,
    settings: Entity<Settings>,
    screen: gpui::Size<Pixels>,
    apps: Apps,
    /// Kept after leaving while magnification settles.
    pointer: Option<f32>,
    grown: f32,
    growing: bool,
    /// 0 hidden, 1 shown.
    out: f32,
    stepped: Option<Instant>,
    reserving: f32,
    hovered: Option<usize>,
    /// Label stays hidden until the pointer moves after the menu closes.
    unnamed: Option<usize>,
    named: Option<String>,
    dragged: Option<String>,
    /// The app files are held over. Its window comes forward after `HELD_OVER`.
    held_over: Option<String>,
    order: Option<Vec<String>>,
    /// Their indicator pulses until a window appears.
    launching: Vec<(String, Instant)>,
    trash_full: bool,
    noted_full: Option<bool>,
    left_at: Option<Instant>,
    looking_again: bool,
    carried: bool,
    landed: bool,
    resizing: Option<Resize>,
    depth: f32,
    /// When hiding, `edge` is the strip surface that reveals it.
    display: gpui::DisplayId,
    position: Position,
    edge: Option<WindowHandle<Edge>>,
    edge_opening: bool,
    edge_region: Vec<(f32, f32, f32, f32)>,
    /// `EDGE_STRIP`, or `TOUCH_STRIP` on a computer with a touchscreen.
    strip: f32,
    /// A finger's swipe brought it, with this window in use: it stays until a touch elsewhere, or
    /// until another window is.
    swiped: Option<Option<u64>>,
    elsewhere: Option<WindowHandle<Elsewhere>>,
    /// The background and the icons on it, which a menu opens clear of.
    shelf: Bounds<Pixels>,
    behind: Option<WindowHandle<Shelf>>,
}

#[derive(Clone, Copy)]
struct Resize {
    from: f32,
    size: f32,
    moved: bool,
}

/// No preview: the dock itself resizes.
struct Resizing;

struct Unseen;

impl Render for Unseen {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

const EDGE_STRIP: f32 = 2.;
/// With a touchscreen: a finger that comes in from the edge is first seen a little inside it.
const TOUCH_STRIP: f32 = 6.;
/// How far from where it began a finger brings the dock.
const SWIPE: f32 = 16.;

/// Invisible strip along a hiding dock's edge; pointer events on it count as on the dock.
pub struct Edge {
    dock: gpui::WeakEntity<Dock>,
    position: Position,
}

/// Under everything else while a finger's swipe has the dock out: a touch or a press on it puts the
/// dock back.
pub struct Elsewhere {
    dock: gpui::WeakEntity<Dock>,
}

impl Elsewhere {
    fn open(dock: gpui::WeakEntity<Dock>, display: &dyn PlatformDisplay, not: Bounds<Pixels>, cx: &mut App) -> Option<WindowHandle<Elsewhere>> {
        let screen = display.bounds();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(screen)),
            titlebar: None,
            focus: false,
            show: true,
            is_movable: false,
            display_id: Some(display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("nami-desktop".into()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "nami-desktop:dock-elsewhere".into(),
                layer: Layer::Top,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                // Over the bar's room too.
                exclusive_zone: Some(gpui::px(-1.)),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            window.set_input_region(Some(&around(screen.size, not)));
            cx.new(|_| Elsewhere { dock })
        }).ok()
    }
}

/// The screen but `not`.
fn around(screen: gpui::Size<Pixels>, not: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let (left, top, right, bottom) = (not.left(), not.top(), not.right(), not.bottom());
    let none = gpui::px(0.);
    [
        Bounds::new(point(none, none), size(screen.width, top)),
        Bounds::new(point(none, bottom), size(screen.width, screen.height - bottom)),
        Bounds::new(point(none, top), size(left, bottom - top)),
        Bounds::new(point(right, top), size(screen.width - right, bottom - top)),
    ]
    .into_iter()
    .filter(|b| b.size.width > none && b.size.height > none)
    .collect()
}

impl Render for Elsewhere {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let dock = self.dock.clone();
        let back: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
            let _ = dock.update(cx, |dock, cx| dock.put_back(cx));
        });
        let dragged = back.clone();
        div().id("dock-elsewhere").size_full().on_any_mouse_down({ let back = back.clone(); move |_, _, cx| back(cx) }).child(
            canvas(|_, _, _| (), move |_, _, window, _| {
                window.on_mouse_event(move |e: &TouchDragEvent, phase, window, cx| {
                    if phase.bubble() && e.phase == TouchPhase::Started {
                        window.prevent_default();
                        dragged(cx);
                    }
                });
            })
            .size_full(),
        )
    }
}

/// Whether a finger from `from` to `to` came away from the dock's edge.
fn swiped(position: Position, from: Point<Pixels>, to: Point<Pixels>) -> bool {
    let away = match position {
        Position::Bottom => from.y - to.y,
        Position::Left => to.x - from.x,
        Position::Right => from.x - to.x,
    };
    f32::from(away) / crate::look::scale() >= SWIPE
}

/// Whether the computer has a touchscreen: an input device of the kind a finger points on directly
/// (INPUT_PROP_DIRECT), as the kernel lists them.
fn has_touchscreen(devices: &str) -> bool {
    devices.lines().filter_map(|l| l.strip_prefix("B: PROP=")).any(|p| u64::from_str_radix(p.trim(), 16).is_ok_and(|p| p & 2 != 0))
}

impl Edge {
    fn open(dock: gpui::WeakEntity<Dock>, display: &dyn PlatformDisplay, position: Position, cx: &mut App) -> Option<WindowHandle<Edge>> {
        let screen = display.bounds();
        let (anchor, size_of) = match position {
            Position::Bottom => (Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT, size(screen.size.width, px(EDGE))),
            Position::Left => (Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM, size(px(EDGE), screen.size.height)),
            Position::Right => (Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM, size(px(EDGE), screen.size.height)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size_of))),
            titlebar: None,
            focus: false,
            show: true,
            is_movable: false,
            display_id: Some(display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("nami-desktop".into()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                // Own namespace so niri doesn't blur behind it.
                namespace: "nami-desktop:dock-edge".into(),
                layer: Layer::Top,
                anchor,
                exclusive_zone: Some(gpui::px(0.)),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.open_window(options, |_, cx| cx.new(|_| Edge { dock, position })).ok()
    }
}

/// While shown, also covers the gap under the dock so the pointer there still counts.
fn strip_region(position: Position, length: f32, strip: f32, out: Option<(f32, f32)>) -> Vec<(f32, f32, f32, f32)> {
    let line = match position {
        Position::Bottom => (0., EDGE - strip, length, strip),
        Position::Left => (0., 0., strip, length),
        Position::Right => (EDGE - strip, 0., strip, length),
    };
    let under = out.map(|(at, total)| if position == Position::Bottom { (at, 0., total, EDGE) } else { (0., at, EDGE, total) });
    std::iter::once(line).chain(under).collect()
}

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (on, off, swipe, position) = (self.dock.clone(), self.dock.clone(), self.dock.clone(), self.position);
        div()
            .id("dock-edge")
            .size_full()
            // File drags arrive as pointer motion too, so they reveal the dock.
            .on_mouse_move(move |e: &MouseMoveEvent, window, cx| {
                let far = from_edge(e.position, window.viewport_size(), position);
                let _ = on.update(cx, |dock, cx| {
                    // (The strip a finger needs is wider than the pointer's.)
                    if dock.out == 0. && far > EDGE_STRIP {
                        return;
                    }
                    let s = dock.settings.read(cx).dock.clone();
                    dock.pointer = Some(dock.along(e.position, &s));
                    dock.hover(true, cx);
                    cx.notify();
                });
            })
            .on_hover(move |over: &bool, _, cx| {
                if !*over {
                    let _ = off.update(cx, |dock, cx| dock.hover(false, cx));
                }
            })
            // (Wherever the finger is by then: it leaves the strip at once.)
            .child(
                canvas(|_, _, _| (), move |_, _, window, _| {
                    window.on_mouse_event(move |e: &TouchDragEvent, phase, window, cx| {
                        if !phase.bubble() {
                            return;
                        }
                        if e.phase == TouchPhase::Started {
                            window.prevent_default();
                        }
                        if swiped(position, e.start_position, e.position) {
                            let _ = swipe.update(cx, |dock, cx| dock.bring(cx));
                        }
                    });
                })
                .size_full(),
            )
    }
}

/// The Dock's background, on a surface of its own under the icons': niri blurs where a surface
/// takes the pointer, and a magnified icon stands out of the background.
pub struct Shelf {
    position: Position,
    /// Its start and length along the edge, its thickness, and how far it has slid out.
    at: (f32, f32, f32, f32),
    opacity: f32,
    /// The length of the icons' surface: a bar on top leaves it less than this one's.
    length: f32,
    gone: bool,
}

impl Shelf {
    fn open(display: &dyn PlatformDisplay, position: Position, cx: &mut App) -> Option<WindowHandle<Shelf>> {
        let screen = display.bounds();
        // (With room for a bar at the bottom, which it stands above.)
        let deep = px(settings::DOCK_LARGEST + PADDING * 2. + EDGE + crate::bar::HEIGHT);
        let (anchor, size_of) = match position {
            Position::Bottom => (Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT, size(screen.size.width, deep)),
            Position::Left => (Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM, size(deep, screen.size.height)),
            Position::Right => (Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM, size(deep, screen.size.height)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size_of))),
            titlebar: None,
            focus: false,
            show: true,
            is_movable: false,
            display_id: Some(display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("nami-desktop".into()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "nami-desktop:dock".into(),
                layer: Layer::Top,
                anchor,
                // At the screen's edge, whatever room the icons' surface keeps free.
                exclusive_zone: Some(gpui::px(-1.)),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            crate::surface::follow_theme(window, cx);
            cx.new(|_| Shelf { position, at: (0., 0., 0., 0.), opacity: 1., length: 0., gone: true })
        })
        .ok()
    }
}

/// Where the background is on its surface, `across` by `along`: at the edge, slid out by `aside`.
/// `bar`: what a bar at that edge takes.
fn shelf_bounds(position: Position, (at, long, thick, aside): (f32, f32, f32, f32), across: f32, before: f32, bar: f32) -> (f32, f32, f32, f32) {
    match position {
        Position::Bottom => (before + at, across - bar - EDGE - thick + aside, long, thick),
        Position::Left => (EDGE - aside, before + at, thick, long),
        Position::Right => (across - EDGE - thick + aside, before + at, thick, long),
    }
}

impl Render for Shelf {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = window.viewport_size();
        let (wide, tall) = (f32::from(all.width) / crate::look::scale(), f32::from(all.height) / crate::look::scale());
        let (across, own) = if self.position == Position::Bottom { (tall, wide) } else { (wide, tall) };
        let low = crate::bar::at_bottom();
        let (x, y, w, h) = shelf_bounds(self.position, self.at, across, if low { 0. } else { own - self.length }, if low { crate::bar::HEIGHT } else { 0. });
        let bounds = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let region = if self.gone { Vec::new() } else { crate::surface::rounded(bounds, RADIUS) };
        window.set_input_region(Some(&region));
        div().size_full().when(!self.gone, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    // No drop shadow: the surface ends a few pixels below and would clip it.
                    .rounded(crate::look::round(RADIUS))
                    .border_1()
                    .border_color(crate::surface::dock_border(cx))
                    .bg(crate::surface::dock_fill(cx))
                    .shadow(crate::look::dock_edge())
                    .when(self.opacity < 1., |d| d.opacity(self.opacity)),
            )
        })
    }
}

/// Where the icons' surface takes the pointer: the background with the gap under it, and each
/// icon that stands out of it, with half the gap to the next. `sizes`: All Apps, apps, Trash.
/// (start, off the edge, length, depth), along the edge and away from it.
fn icons_region(at: f32, total: f32, thick: f32, sizes: &[f32]) -> Vec<(f32, f32, f32, f32)> {
    let mut out = vec![(at, 0., total, EDGE + thick)];
    let mut x = at + PADDING;
    for (i, size) in sizes.iter().enumerate() {
        if i + 1 == sizes.len() {
            x += SEPARATOR;
        }
        let over = PADDING + size - thick;
        if over > 0. {
            out.push((x - GAP / 2., EDGE + thick, size + GAP, over));
        }
        x += size + GAP;
    }
    out
}

struct Item {
    id: String,
    name: String,
    icon: Option<std::path::PathBuf>,
    pinned: bool,
    windows: Vec<(u64, String)>,
    opens_files: bool,
}

/// Unmagnified tile centres (All Apps, apps, Trash) and the total length.
fn middles(apps: usize, size: f32) -> (Vec<f32>, f32) {
    let slot = size + GAP;
    let mut at: Vec<f32> = (0..=apps).map(|i| slot * i as f32 + size / 2.).collect();
    at.push(slot * (apps + 1) as f32 + SEPARATOR + size / 2.);
    (at, slot * (apps + 2) as f32 - GAP + SEPARATOR)
}

/// Fixed at the largest icon size: resizing the surface mid-drag desyncs pointer coordinates and the drag runs away.
fn depth(s: &settings::Dock) -> f32 {
    let label = if s.position == Position::Bottom { LABEL } else { LABEL_BESIDE };
    settings::DOCK_LARGEST * s.magnification + PADDING * 2. + EDGE + label
}

pub fn reserved(s: &settings::Dock) -> f32 {
    if s.hide { 0. } else { s.size + PADDING * 2. + EDGE }
}

pub fn open(state: Entity<State>, settings_now: Entity<Settings>, display: &dyn PlatformDisplay, cx: &mut App) -> Option<WindowHandle<Dock>> {
    let s = settings_now.read(cx).dock.clone();
    let screen = display.bounds();
    let (anchor, size_of) = match s.position {
        Position::Bottom => (Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT, size(screen.size.width, px(depth(&s)))),
        Position::Left => (Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM, size(px(depth(&s)), screen.size.height)),
        Position::Right => (Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM, size(px(depth(&s)), screen.size.height)),
    };
    // Opened first, so it's under the icons.
    let behind = Shelf::open(display, s.position, cx)?;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size_of))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            // (Not blurred: `settings::STAYING` has only the background's.)
            namespace: "nami-desktop:icons".into(),
            layer: Layer::Top,
            anchor,
            exclusive_zone: Some(px(reserved(&s))),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let screen_size = screen.size;
    let display_id = display.id();
    cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        cx.new(|cx: &mut Context<Dock>| {
            // Redraw only when windows change.
            let mut seen = state.read(cx).windows_key();
            cx.observe(&state, move |_, state, cx| {
                let now = state.read(cx).windows_key();
                if now != seen {
                    seen = now;
                    cx.notify();
                }
            })
            .detach();
            cx.observe(&settings_now, |_, _, cx| cx.notify()).detach();
            cx.on_release(|dock: &mut Dock, cx| {
                if let Some(edge) = dock.edge.take() {
                    let _ = edge.update(cx, |_, window, _| window.remove_window());
                }
                if let Some(behind) = dock.behind.take() {
                    let _ = behind.update(cx, |_, window, _| window.remove_window());
                }
            })
            .detach();
            // inotify, plus a periodic check for a folder created already full.
            cx.spawn(async move |this, cx| {
                use futures::StreamExt as _;
                let mut seen = None;
                let mut changes = trash::changes();
                loop {
                    let now = cx.background_executor().spawn(async { trash::stamp() }).await;
                    if now != seen || seen.is_none() {
                        seen = now;
                        let full = cx.background_executor().spawn(async { trash::full() }).await;
                        let Ok(_) = this.update(cx, |dock: &mut Dock, cx| {
                            if dock.trash_full != full {
                                dock.trash_full = full;
                                cx.notify();
                            }
                        }) else { break };
                    }
                    let _ = futures::future::select(cx.background_executor().timer(trash::LOOK_EVERY), changes.next()).await;
                }
            })
            .detach();
            Dock {
                state,
                settings: settings_now,
                screen: screen_size,
                apps: Apps::default(),
                pointer: None,
                grown: 0.,
                growing: false,
                out: if s.hide { 0. } else { 1. },
                stepped: None,
                reserving: reserved(&s),
                hovered: None,
                unnamed: None,
                named: None,
                dragged: None,
                held_over: None,
                order: None,
                launching: Vec::new(),
                trash_full: trash::full(),
                noted_full: None,
                left_at: None,
                looking_again: false,
                carried: false,
                landed: false,
                resizing: None,
                depth: depth(&s),
                display: display_id,
                position: s.position,
                edge: None,
                edge_opening: false,
                edge_region: Vec::new(),
                strip: EDGE_STRIP,
                swiped: None,
                elsewhere: None,
                shelf: Bounds::default(),
                behind: Some(behind),
            }
        })
    })
    .ok()
}

/// `windows`: (id, app id, title).
fn items_of(pinned: &[String], windows: &[(u64, String, String)], known: &mut Apps) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for id in pinned.iter().filter(|id| !apps::kept_off(id)) {
        let app = known.find(id);
        items.push(Item {
            id: id.clone(),
            name: app.as_ref().map_or_else(|| id.clone(), |a| a.name.clone()),
            icon: app.as_ref().and_then(|a| a.icon.clone()),
            pinned: true,
            windows: Vec::new(),
            opens_files: app.is_some_and(|a| a.opens_files),
        });
    }
    // Skip helper windows of another app (Files' Quick Look).
    for (window, app_id, title) in windows.iter().filter(|w| apps::part_of(&w.1).is_none()) {
        let app_id = &apps::app_of_window(app_id, title).to_string();
        let app = known.find(app_id);
        let id = app.as_ref().map_or_else(|| app_id.clone(), |a| a.id.clone());
        match items.iter_mut().find(|i| i.id.eq_ignore_ascii_case(&id) || i.id.eq_ignore_ascii_case(app_id)) {
            Some(item) => item.windows.push((*window, title.clone())),
            None => items.push(Item {
                id,
                name: app.as_ref().map_or_else(|| app_id.clone(), |a| a.name.clone()),
                icon: app.as_ref().and_then(|a| a.icon.clone()),
                pinned: false,
                windows: vec![(*window, title.clone())],
                opens_files: app.is_some_and(|a| a.opens_files),
            }),
        }
    }
    items
}

fn windows_of(state: &State) -> Vec<(u64, String, String)> {
    state.windows.iter().map(|w| (w.id, w.app_id.clone(), w.title.clone())).collect()
}

/// For components: `dock.apps`.
pub fn told(pinned: &[String], state: &State, known: &mut Apps) -> serde_json::Value {
    items_of(pinned, &windows_of(state), known).into_iter().map(|i| serde_json::json!({
        "id": i.id, "name": i.name, "icon": format!("app:{}", i.id), "windows": i.windows.len(), "open": !i.windows.is_empty(), "pinned": i.pinned,
        "focused": i.windows.iter().any(|w| state.focused == Some(w.0)),
    })).collect()
}

/// As a press on its icon does.
pub fn open_app(id: &str, state: &State) {
    let items = items_of(&[], &windows_of(state), &mut Apps::default());
    let windows: Vec<u64> = items.iter().filter(|i| i.id == id).flat_map(|i| i.windows.iter().map(|w| w.0)).collect();
    press(id, &windows, state.focused);
}

/// `nami-desktop dock`: `id<TAB>name<TAB>x<TAB>y` per tile (unmagnified centre), for scripts and tests.
pub fn say(width: f32, height: f32) -> Vec<String> {
    let s = settings::read().dock;
    let windows: Vec<(u64, String, String)> = niri::windows()
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| Some((w["id"].as_u64()?, w["app_id"].as_str().unwrap_or("").to_string(), w["title"].as_str().unwrap_or("").to_string())))
        .collect();
    let items = items_of(&s.pinned, &windows, &mut Apps::default());
    let (at, long) = middles(items.len(), s.size);
    let start = (width - long) / 2.;
    let y = height - EDGE - PADDING - s.size / 2.;
    let names = [("all-apps", "All Apps")].into_iter().chain(items.iter().map(|i| (i.id.as_str(), i.name.as_str()))).chain([("trash", "Trash")]);
    names.zip(at).map(|((id, name), x)| format!("{id}\t{name}\t{}\t{}", (start + x).round(), y.round())).collect()
}

impl Dock {
    fn items(&mut self, cx: &App) -> Vec<Item> {
        let s = self.settings.read(cx).dock.clone();
        if self.dragged.is_none() && self.order.as_ref() == Some(&s.pinned) {
            self.order = None;
        }
        let state = self.state.read(cx);
        let windows: Vec<(u64, String, String)> = state.windows.iter().map(|w| (w.id, w.app_id.clone(), w.title.clone())).collect();
        items_of(self.order.as_ref().unwrap_or(&s.pinned), &windows, &mut self.apps)
    }

    fn along(&self, position: Point<Pixels>, s: &settings::Dock) -> f32 {
        (if s.position == Position::Bottom { f32::from(position.x) } else { f32::from(position.y) }) / crate::look::scale()
    }

    fn hover(&mut self, over: bool, cx: &mut Context<Self>) {
        if !over {
            self.unnamed = None;
        }
        if over == self.growing {
            return;
        }
        self.growing = over;
        self.left_at = if over { None } else { Some(Instant::now()) };
        if !over {
            self.hovered = None;
        }
        cx.notify();
    }

    /// By a finger's swipe from its edge.
    fn bring(&mut self, cx: &mut Context<Self>) {
        if self.swiped.is_some() || self.out > 0. {
            return;
        }
        self.pointer = None;
        self.swiped = Some(self.state.read(cx).focused);
        cx.notify();
    }

    fn put_back(&mut self, cx: &mut Context<Self>) {
        if self.swiped.take().is_none() {
            return;
        }
        if let Some(elsewhere) = self.elsewhere.take() {
            cx.defer(move |cx| {
                let _ = elsewhere.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
    }

    /// Once it's out, where it rests is known: the rest of the screen puts it back.
    fn watch_elsewhere(&mut self, cx: &mut Context<Self>) {
        if self.swiped.is_none() || self.out < 1. || self.elsewhere.is_some() {
            return;
        }
        let (me, display, position, shelf) = (cx.entity().downgrade(), self.display, self.position, self.shelf);
        cx.defer(move |cx| {
            let Some(d) = cx.find_display(display) else { return };
            let screen = d.bounds().size;
            // Its background and the strip beside it, from the dock's own surface to the screen's.
            let edge = px(EDGE);
            let not = match position {
                Position::Bottom => Bounds::new(point(shelf.left(), screen.height - shelf.size.height - edge), size(shelf.size.width, shelf.size.height + edge)),
                Position::Left => Bounds::new(point(gpui::px(0.), shelf.top()), size(shelf.size.width + edge, shelf.size.height)),
                Position::Right => Bounds::new(point(screen.width - shelf.size.width - edge, shelf.top()), size(shelf.size.width + edge, shelf.size.height)),
            };
            let opened = Elsewhere::open(me.clone(), d.as_ref(), not, cx);
            let kept = me.update(cx, |dock, _| {
                let wanted = dock.swiped.is_some() && dock.elsewhere.is_none();
                if wanted {
                    dock.elsewhere = opened;
                }
                wanted
            });
            if let (Some(w), Ok(false) | Err(_)) = (opened, kept) {
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
        });
    }

    /// A separate surface because niri blurs behind the dock's input region, so a dock sliver would show as a line.
    fn follow_edge(&mut self, hide: bool, cx: &mut Context<Self>) {
        if hide == self.edge.is_some() || self.edge_opening {
            return;
        }
        if hide {
            self.strip = if std::fs::read_to_string("/proc/bus/input/devices").is_ok_and(|d| has_touchscreen(&d)) { TOUCH_STRIP } else { EDGE_STRIP };
            self.edge_opening = true;
            let (me, display, position) = (cx.entity().downgrade(), self.display, self.position);
            cx.defer(move |cx| {
                let edge = cx.find_display(display).and_then(|d| Edge::open(me.clone(), d.as_ref(), position, cx));
                let _ = me.update(cx, |dock, cx| {
                    dock.edge = edge;
                    dock.edge_opening = false;
                    dock.edge_region.clear();
                    cx.notify();
                });
            });
        } else if let Some(edge) = self.edge.take() {
            cx.defer(move |cx| {
                let _ = edge.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// Files dragged over the app `id`'s icon (`over`) or somewhere else. Held there, its window
    /// comes forward, so they can be dropped in it.
    fn files_over(&mut self, id: &str, windows: &[u64], over: bool, cx: &mut Context<Self>) {
        let held = self.held_over.as_deref() == Some(id);
        if !over {
            if held {
                self.held_over = None;
            }
            return;
        }
        if held || windows.is_empty() {
            return;
        }
        self.held_over = Some(id.to_string());
        let (id, windows) = (id.to_string(), windows.to_vec());
        cx.spawn(async move |this, cx| {
            let mut raised = false;
            loop {
                cx.background_executor().timer(HELD_OVER).await;
                // Away from the dock there are no more moves to hear of.
                let still = this.update(cx, |this, cx| {
                    let still = this.held_over.as_deref() == Some(id.as_str());
                    if still && !cx.has_active_drag() {
                        this.held_over = None;
                        return false;
                    }
                    if still && !raised {
                        let focused = this.state.read(cx).focused;
                        if !focused.is_some_and(|f| windows.contains(&f)) {
                            niri::focus_window(windows[0]);
                        }
                    }
                    still
                });
                raised = true;
                if !still.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// On the dock's inner edge so the menu doesn't cover the dock.
    fn menu_at(&self, pointer: Point<Pixels>) -> Point<Pixels> {
        let shelf = self.shelf;
        match self.position {
            Position::Bottom => point(pointer.x, shelf.origin.y),
            Position::Left => point(shelf.origin.x + shelf.size.width, pointer.y),
            Position::Right => point(shelf.origin.x, pointer.y),
        }
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        if self.looking_again {
            return;
        }
        self.looking_again = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOOK_AGAIN).await;
            let _ = this.update(cx, |dock: &mut Dock, cx| {
                dock.looking_again = false;
                cx.notify();
            });
        })
        .detach();
    }
}

/// When hiding: shown while hovered, `held` (menu, drag), and for `LINGER` after leaving.
fn shows(hide: bool, on_it: bool, held: bool, since_left: Option<std::time::Duration>) -> bool {
    !hide || on_it || held || since_left.is_some_and(|d| d < LINGER)
}

/// Logical pixels; stays stable if the surface resizes.
fn from_edge(at: Point<Pixels>, surface: gpui::Size<Pixels>, position: Position) -> f32 {
    let off = match position {
        Position::Bottom => surface.height - at.y,
        Position::Left => at.x,
        Position::Right => surface.width - at.x,
    };
    f32::from(off) / crate::look::scale()
}

fn resized(r: Resize, now: f32) -> f32 {
    (r.size + now - r.from).round().clamp(settings::DOCK_SMALLEST, settings::DOCK_LARGEST)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Change {
    Hide(bool),
    Magnify(bool),
    Place(Position),
    Settings,
}

const TURN_HIDING: i32 = 1;
const TURN_MAGNIFICATION: i32 = 2;
const ON_LEFT: i32 = 3;
const ON_BOTTOM: i32 = 4;
const ON_RIGHT: i32 = 5;
const DOCK_SETTINGS: i32 = 6;

/// Magnification can't be turned on with animations off.
fn dock_entries(s: &settings::Dock, can_magnify: bool) -> Vec<menu::Entry> {
    let magnifies = s.magnification > 1.;
    let at = |id: i32, label: &str, here: Position| menu::Entry::new(id, label).ticked(s.position == here);
    vec![
        menu::Entry::new(TURN_HIDING, if s.hide { "Turn Hiding Off" } else { "Turn Hiding On" }),
        menu::Entry::new(TURN_MAGNIFICATION, if magnifies { "Turn Magnification Off" } else { "Turn Magnification On" }).enabled(magnifies || can_magnify),
        menu::Entry::line(),
        menu::Entry::new(0, "Position on Screen").more(vec![at(ON_LEFT, "Left", Position::Left), at(ON_BOTTOM, "Bottom", Position::Bottom), at(ON_RIGHT, "Right", Position::Right)]),
        menu::Entry::line(),
        menu::Entry::new(DOCK_SETTINGS, "Dock Settings…"),
    ]
}

fn dock_change(chosen: i32, s: &settings::Dock) -> Option<Change> {
    Some(match chosen {
        TURN_HIDING => Change::Hide(!s.hide),
        TURN_MAGNIFICATION => Change::Magnify(s.magnification <= 1.),
        ON_LEFT => Change::Place(Position::Left),
        ON_BOTTOM => Change::Place(Position::Bottom),
        ON_RIGHT => Change::Place(Position::Right),
        DOCK_SETTINGS => Change::Settings,
        _ => return None,
    })
}

fn position_word(p: Position) -> &'static str {
    match p {
        Position::Bottom => "bottom",
        Position::Left => "left",
        Position::Right => "right",
    }
}

/// Applies to every screen's dock now and writes the user's file.
fn change(settings_now: &Entity<Settings>, c: Change, cx: &mut App) {
    let (key, value) = match c {
        Change::Settings => {
            niri::open_settings("dock");
            return;
        }
        Change::Hide(on) => ("hide", serde_json::json!(on)),
        Change::Magnify(on) => ("magnification", serde_json::json!(if on { "small" } else { "off" })),
        Change::Place(p) => ("position", serde_json::json!(position_word(p))),
    };
    settings_now.update(cx, |s, cx| {
        match c {
            Change::Hide(on) => s.dock.hide = on,
            Change::Magnify(on) => s.dock.magnification = if on { 1.4 } else { 1. },
            Change::Place(p) => s.dock.position = p,
            Change::Settings => {}
        }
        cx.notify();
    });
    settings::set(&["namios", "dock", key], value);
    if matches!(c, Change::Place(_)) {
        crate::look_again();
    }
}

fn dock_menu(settings_now: Entity<Settings>, position: Point<Pixels>, place: menu::Place, window: &mut Window, cx: &mut App) {
    let (s, still) = {
        let now = settings_now.read(cx);
        (now.dock.clone(), now.still)
    };
    let anchor = Bounds::new(position, size(px(1.), px(1.)));
    menu::open(window.window_handle(), anchor, place, dock_entries(&s, !still), Rc::new(move |chosen, cx| {
        let s = settings_now.read(cx).dock.clone();
        if let Some(c) = dock_change(chosen, &s) {
            change(&settings_now, c, cx);
        }
    }), cx);
}

/// For tests/vm-quick.sh.
fn note(named: Option<&str>, trash_full: bool) {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let trash = if trash_full { "full" } else { "empty" };
        let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-dock"), format!("name={} trash={trash}\n", named.unwrap_or("none")));
    }
}

/// Snaps when within 0.004.
fn towards(from: f32, to: f32, seconds: f32, over: f32) -> f32 {
    let next = from + (to - from) * (1. - (-seconds / over).exp());
    if (to - next).abs() < 0.004 { to } else { next }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Moving {
    Moves,
    /// Reduce motion: instant magnification, show/hide fades in place.
    Fades,
    Still,
}

fn stepped(now: (f32, f32), to: (f32, f32), seconds: f32, moving: Moving) -> (f32, f32) {
    match moving {
        Moving::Moves => (towards(now.0, to.0, seconds, GROWING), towards(now.1, to.1, seconds, COMING)),
        Moving::Fades => {
            let length = crate::motion::ms(if to.1 > now.1 { crate::motion::FADE_IN } else { crate::motion::FADE_OUT }).as_secs_f32().max(1e-3);
            let by = seconds / length;
            (to.0, if to.1 > now.1 { (now.1 + by).min(to.1) } else { (now.1 - by).max(to.1) })
        }
        Moving::Still => to,
    }
}

/// How long files are held over an icon before its window comes forward.
const HELD_OVER: std::time::Duration = std::time::Duration::from_millis(600);

fn press(item_id: &str, windows: &[u64], focused: Option<u64>) {
    if windows.is_empty() {
        apps::start_id(item_id);
        return;
    }
    let next = focused.and_then(|f| windows.iter().position(|w| *w == f)).map_or(0, |at| (at + 1) % windows.len());
    niri::focus_window(windows[next]);
}

/// A solid chip: a blurred one would need an input region, keeping the dock magnified.
fn name_tag(name: String, this_size: f32, position: Position) -> gpui::AnyElement {
    let label = crate::look::chip(false)
        .absolute()
        .px(px(10.))
        .py(px(4.))
        .text_size(px(text::META))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(cut_short(name));
    match position {
        Position::Bottom => div().absolute().bottom(px(this_size + PADDING + 6.)).left_0().w_full().flex().justify_center().child(label.relative().flex_none()).into_any_element(),
        Position::Left => label.left(px(this_size + PADDING + 6.)).top(px(this_size / 2. - 12.)).into_any_element(),
        Position::Right => label.right(px(this_size + PADDING + 6.)).top(px(this_size / 2. - 12.)).into_any_element(),
    }
}

/// Done on the string: a layout ellipsis would shrink the tag to the dock's narrow column.
fn cut_short(name: String) -> String {
    const MOST: usize = 48;
    if name.chars().count() <= MOST {
        return name;
    }
    format!("{}…", name.chars().take(MOST - 1).collect::<String>().trim_end())
}

/// Only the resting and largest sizes: a new image per size would draw as nothing until loaded and flicker.
pub(crate) fn picture(path: &std::path::Path, rest: f32, largest: f32, this_size: f32, window: &mut Window, cx: &mut App) -> std::path::PathBuf {
    let (at_rest, grown) = (crate::pictures::sharp(path, rest), crate::pictures::sharp(path, largest));
    let (want, other) = if this_size > rest + 0.5 { (grown, at_rest) } else { (at_rest, grown) };
    let mut loaded = |p: &std::path::Path| window.use_asset::<gpui::ImgResourceLoader>(&gpui::Resource::Path(p.into()), cx).is_some();
    // Source file only while neither is ready, so it can be released (`pictures::forget_replaced`).
    let (want_ok, other_ok) = (loaded(&want), loaded(&other));
    if want_ok {
        want
    } else if other_ok {
        other
    } else if loaded(path) {
        path.to_path_buf()
    } else {
        want
    }
}

fn all_apps_icon(size: f32, icons: &[std::path::PathBuf]) -> gpui::AnyElement {
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let (ground, empty) = if dark { (0x3a4256, 0x525b70) } else { (0xdfe3ea, 0xc6ccd7) };
    let inset = size * 0.1;
    let face = size - 2. * inset;
    let pad = face * 0.09;
    let gap = face * 0.06;
    let cell = (face - 2. * pad - gap) / 2.;
    let mini = |k: usize| -> gpui::AnyElement {
        match icons.get(k) {
            Some(path) => img(path.clone()).size(px(cell)).into_any_element(),
            None => div().size(px(cell)).rounded(px(cell * 0.24)).bg(rgb(empty)).into_any_element(),
        }
    };
    let row = |r: usize| div().flex().gap(px(gap)).child(mini(r * 2)).child(mini(r * 2 + 1));
    div()
        .size_full()
        .p(px(inset))
        .child(div().size_full().rounded(px(face * 0.24)).bg(rgb(ground)).flex().flex_col().justify_center().items_center().gap(px(gap)).child(row(0)).child(row(1)))
        .into_any_element()
}

fn trash_menu(full: bool, position: Point<Pixels>, place: menu::Place, window: &mut Window, cx: &mut App) {
    const OPEN: i32 = 1;
    const EMPTY: i32 = 2;
    let entries = vec![
        menu::Entry { label: "Open".into(), enabled: true, separator: false, ticked: false, children: Vec::new(), keys: None, id: OPEN },
        menu::Entry { label: String::new(), enabled: false, separator: true, ticked: false, children: Vec::new(), keys: None, id: 0 },
        menu::Entry { label: "Empty Trash".into(), enabled: full, separator: false, ticked: false, children: Vec::new(), keys: None, id: EMPTY },
    ];
    let anchor = Bounds::new(position, size(px(1.), px(1.)));
    menu::open(window.window_handle(), anchor, place, entries, Rc::new(move |chosen, _| match chosen {
        OPEN => trash::open(),
        EMPTY => trash::empty(),
        _ => {}
    }), cx);
}

fn app_menu(item: &Item, position: Point<Pixels>, place: menu::Place, pinned_now: Vec<String>, window: &mut Window, cx: &mut App) {
    const NEW: i32 = 1;
    const KEEP: i32 = 2;
    const QUIT: i32 = 3;
    const FIRST: i32 = 100;
    let plain = |id: i32, label: String| menu::Entry { label, enabled: true, separator: false, ticked: false, children: Vec::new(), keys: None, id };
    let mut entries: Vec<menu::Entry> = item.windows.iter().enumerate().map(|(i, (_, title))| plain(FIRST + i as i32, title.clone())).collect();
    if !entries.is_empty() {
        entries.push(menu::Entry { label: String::new(), enabled: false, separator: true, ticked: false, children: Vec::new(), keys: None, id: 0 });
    }
    if item.windows.is_empty() {
        entries.push(plain(NEW, "Open".into()));
    } else if !apps::single_window(&item.id) {
        entries.push(plain(NEW, "New Window".into()));
    }
    entries.push(plain(KEEP, if item.pinned { "Remove from Dock".into() } else { "Keep in Dock".into() }));
    if !item.windows.is_empty() {
        entries.push(menu::Entry::line());
        entries.push(plain(QUIT, "Quit".into()));
    }
    let id = item.id.clone();
    let pinned = item.pinned;
    let windows: Vec<u64> = item.windows.iter().map(|w| w.0).collect();
    let anchor = Bounds::new(position, size(px(1.), px(1.)));
    menu::open(window.window_handle(), anchor, place, entries, Rc::new(move |chosen, _| match chosen {
        NEW => apps::start_id(&id),
        KEEP => {
            let mut list = pinned_now.clone();
            if pinned {
                list.retain(|p| p != &id);
            } else {
                list.push(id.clone());
            }
            settings::set(&["namios", "dock", "pinned"], serde_json::json!(list));
        }
        QUIT => windows.iter().for_each(|w| niri::close_window(*w)),
        n if n >= FIRST => {
            if let Some(w) = windows.get((n - FIRST) as usize) {
                niri::focus_window(*w);
            }
        }
        _ => {}
    }), cx);
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.settings.read(cx).dock.clone();
        let items = self.items(cx);
        // A window appeared, or 10 s passed.
        self.launching.retain(|(id, at)| at.elapsed() < std::time::Duration::from_secs(10) && !items.iter().any(|i| i.id == *id && !i.windows.is_empty()));
        crate::mark("a dock's apps found");
        crate::start::DOCK_DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
        let focused = self.state.read(cx).focused;
        // Capped at 50 ms.
        let now = Instant::now();
        let seconds = self.stepped.map_or(1. / 60., |at| now.duration_since(at).as_secs_f32().min(0.05));
        let dragging = cx.has_active_drag();
        if self.resizing.is_some_and(|r| r.moved && !dragging) {
            self.resizing = None;
            settings::set(&["namios", "dock", "size"], serde_json::json!(s.size as i64));
        }
        let resizing = self.resizing.is_some_and(|r| r.moved);
        // File drag ended: pointer left unless the files were dropped on the dock.
        let carried = dragging && !resizing;
        if self.carried && !carried && !self.landed {
            self.growing = false;
            self.hovered = None;
            self.left_at = Some(now);
        }
        (self.carried, self.landed) = (carried, self.landed && carried);
        // A hold counts as the pointer leaving when it ends.
        let held = menu::any_open() || dragging;
        if held && !self.growing {
            self.left_at = Some(now);
        }
        // An app opened from it, or another window chosen; and it's not hiding any more.
        if self.swiped.is_some_and(|with| with != focused || !s.hide) {
            self.put_back(cx);
        }
        let showing = shows(s.hide, self.growing || self.swiped.is_some(), held, self.left_at.map(|at| now.duration_since(at)));
        if s.hide && showing && !self.growing {
            self.look_again(cx);
        }
        self.follow_edge(s.hide, cx);
        let (to_grown, to_out) = (if self.growing && !resizing { 1. } else { 0. }, if showing { 1. } else { 0. });
        let moving = if cx.reduce_motion() { Moving::Still } else if crate::motion::reduced() { Moving::Fades } else { Moving::Moves };
        (self.grown, self.out) = stepped((self.grown, self.out), (to_grown, to_out), seconds, moving);
        if self.grown != to_grown || self.out != to_out {
            self.stepped = Some(now);
            window.request_animation_frame();
        } else {
            self.stepped = None;
        }
        let vertical = s.position != Position::Bottom;
        // The screen's scale can change.
        self.screen = window.viewport_size();
        let drawn_at = crate::look::scale();
        let length = f32::from(if vertical { self.screen.height } else { self.screen.width }) / drawn_at;
        let wanted_depth = depth(&s);
        if (wanted_depth - self.depth).abs() >= 0.5 {
            self.depth = wanted_depth;
            window.resize(if vertical { size(px(wanted_depth), self.screen.height) } else { size(self.screen.width, px(wanted_depth)) });
        }
        // Use the surface's actual size, not the requested one.
        let surface_depth = f32::from(if vertical { self.screen.width } else { self.screen.height }) / drawn_at;
        // Resting positions, so icons don't move away from the pointer.
        let apps = items.len();
        let (middle, rest) = middles(apps, s.size);
        let start = (length - rest) / 2.;
        let reach = s.size * 3.;
        let scale = |i: usize| -> f32 {
            let Some(pointer) = self.pointer.filter(|_| !resizing) else { return 1. };
            let d = (start + middle[i] - pointer) / reach;
            if d.abs() >= 1. {
                return 1.;
            }
            let c = (d * std::f32::consts::FRAC_PI_2).cos();
            1. + (s.magnification - 1.) * c * c * self.grown
        };
        let sizes: Vec<f32> = (0..apps + 2).map(|i| s.size * scale(i)).collect();
        let total: f32 = sizes.iter().sum::<f32>() + GAP * (apps + 1) as f32 + SEPARATOR + PADDING * 2.;
        let tallest = sizes.iter().copied().fold(s.size, f32::max) + PADDING * 2.;

        let away = self.out == 0.;
        let aside = if moving == Moving::Fades { 0. } else { (1. - self.out) * (tallest + EDGE + 4.) };
        // Exclusive zone only after a divider drag ends.
        if reserved(&s) != self.reserving && !resizing {
            self.reserving = reserved(&s);
            window.set_exclusive_zone(px(self.reserving));
        }

        let at = (length - total) / 2.;
        let thick = s.size + PADDING * 2.;
        self.shelf = match s.position {
            Position::Bottom => Bounds::new(point(px(at), px(surface_depth - EDGE - tallest + aside)), size(px(total), px(tallest))),
            Position::Left => Bounds::new(point(px(EDGE - aside), px(at)), size(px(tallest), px(total))),
            Position::Right => Bounds::new(point(px(surface_depth - EDGE - tallest + aside), px(at)), size(px(tallest), px(total))),
        };
        self.watch_elsewhere(cx);
        // Only the icons grow: the background keeps its thickness, and they stand out of it.
        let region: Vec<Bounds<Pixels>> = if away { Vec::new() } else { icons_region(at, total, thick, &sizes) }
            .into_iter()
            .map(|(x, off, long, deep)| match s.position {
                Position::Bottom => Bounds::new(point(px(x), px(surface_depth - off - deep + aside)), size(px(long), px(deep))),
                Position::Left => Bounds::new(point(px(off - aside), px(x)), size(px(deep), px(long))),
                Position::Right => Bounds::new(point(px(surface_depth - off - deep + aside), px(x)), size(px(deep), px(long))),
            })
            .collect();
        window.set_input_region(Some(&region));
        if let Some(behind) = self.behind {
            let (now, opacity) = ((at, total, thick, aside), if moving == Moving::Fades { self.out } else { 1. });
            cx.defer(move |cx| {
                let _ = behind.update(cx, |shelf, _, cx| {
                    if (shelf.at, shelf.opacity, shelf.length, shelf.gone) != (now, opacity, length, away) {
                        (shelf.at, shelf.opacity, shelf.length, shelf.gone) = (now, opacity, length, away);
                        cx.notify();
                    }
                });
            });
        }
        let strip = strip_region(s.position, length, self.strip, (!away).then_some((at, total)));
        if let Some(edge) = self.edge.filter(|_| strip != self.edge_region) {
            self.edge_region = strip.clone();
            cx.defer(move |cx| {
                let _ = edge.update(cx, |_, window, _| {
                    let region: Vec<Bounds<Pixels>> = strip.iter().map(|&(x, y, w, h)| Bounds::new(point(px(x), px(y)), size(px(w), px(h)))).collect();
                    window.set_input_region(Some(&region));
                });
            });
        }

        let pinned_now = s.pinned.clone();
        let place = match s.position {
            Position::Bottom => menu::Place::Above,
            Position::Left => menu::Place::RightOf,
            Position::Right => menu::Place::LeftOf,
        };
        // gpui keeps the last hover after the pointer leaves. Here `apps` is the Trash, `apps + 1` All Apps.
        let named = self.hovered.filter(|i| self.growing && self.unnamed != Some(*i)).and_then(|i| if i == apps { Some("Trash".to_string()) } else if i == apps + 1 { Some("All Apps".to_string()) } else { items.get(i).map(|item| item.name.clone()) });
        if named != self.named || self.noted_full != Some(self.trash_full) {
            note(named.as_deref(), self.trash_full);
            self.named = named;
            self.noted_full = Some(self.trash_full);
        }
        let reduced = cx.reduce_motion();
        let largest = s.size * s.magnification.max(1.);
        let minis: Vec<std::path::PathBuf> = items.iter().filter_map(|i| i.icon.clone()).take(4).collect();
        let rows: Vec<_> = items.into_iter().enumerate().map(|(i, item)| {
            let this_size = sizes[i + 1];
            let running = !item.windows.is_empty();
            let windows: Vec<u64> = item.windows.iter().map(|w| w.0).collect();
            let id = item.id.clone();
            let held = item.id.clone();
            let (springs, spring_to) = (item.id.clone(), windows.clone());
            let name = item.name.clone();
            let letter_of = item.name.clone();
            let icon = item.icon.clone();
            let pinned_now = pinned_now.clone();
            let line = || {
                let line = div().absolute().size(px(DOT)).rounded_full().bg(rgb(color::muted()));
                match s.position {
                    Position::Bottom => line.bottom(px(-DOT - 1.)).left(px((this_size - DOT) / 2.)),
                    Position::Left => line.left(px(-DOT - 1.)).top(px((this_size - DOT) / 2.)),
                    Position::Right => line.right(px(-DOT - 1.)).top(px((this_size - DOT) / 2.)),
                }
            };
            let starting = !running && self.launching.iter().any(|(l, _)| *l == item.id);
            let breathing = ElementId::Name(format!("starting-{}", item.id).into());
            let (opens_files, opening) = (item.opens_files, item.id.clone());
            div()
                .id(("dock", i))
                .relative()
                .size(px(this_size))
                .flex_none()
                .cursor_pointer()
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        if this.unnamed != Some(i) {
                            this.unnamed = None;
                        }
                        this.hovered = Some(i);
                    }
                    // Not cleared on leave: the label stays in the gap between icons.
                    cx.notify();
                }))
                .active(|s| s.opacity(0.8))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if windows.is_empty() {
                        this.launching.retain(|(l, _)| *l != id);
                        this.launching.push((id.clone(), Instant::now()));
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
                            let _ = this.update(cx, |_, cx| cx.notify());
                        })
                        .detach();
                        cx.notify();
                    }
                    press(&id, &windows, focused);
                }))
                .on_mouse_down(MouseButton::Left, {
                    let (held, is_pinned) = (held.clone(), item.pinned);
                    cx.listener(move |this, _, _, _| {
                        if is_pinned {
                            this.dragged = Some(held.clone());
                        }
                    })
                })
                .on_mouse_move({
                    let over = held.clone();
                    let all = pinned_now.clone();
                    cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                        let Some(dragged) = this.dragged.clone().filter(|d| *d != over && e.dragging()) else { return };
                        let mut list = this.order.clone().unwrap_or_else(|| all.clone());
                        if let (Some(a), Some(b)) = (list.iter().position(|p| *p == dragged), list.iter().position(|p| *p == over)) {
                            let moved = list.remove(a);
                            list.insert(b, moved);
                            this.order = Some(list);
                            cx.notify();
                        }
                    })
                })
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.unnamed = Some(i);
                    cx.notify();
                    app_menu(&item, this.menu_at(e.position), place, pinned_now.clone(), window, cx);
                }))
                .child(match icon {
                    Some(path) => img(picture(&path, s.size, largest, this_size, window, cx)).size_full().into_any_element(),
                    None => div().size_full().flex().items_center().justify_center().child(crate::icons::letter_tile(&letter_of, this_size * 0.84)).into_any_element(),
                })
                .when(running && s.open_apps, |d| d.child(line()))
                .when(starting, |d| {
                    if reduced {
                        d.child(line())
                    } else {
                        d.child(line().with_animation(breathing.clone(), Animation::new(crate::motion::ms(1000)).repeat().with_easing(pulsating_between(0.25, 1.)), |el, t| el.opacity(t)))
                    }
                })
                .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<ExternalPaths>, _, cx| this.files_over(&springs, &spring_to, e.bounds.contains(&e.event.position), cx)))
                .when(opens_files, |d| {
                    d.drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(color::row_picked()).rounded(px(this_size * 0.22)))
                        .on_drop(move |paths: &ExternalPaths, _, _| apps::open_with_id(&opening, paths.paths().to_vec()))
                })
                .when(self.hovered == Some(i) && self.named.is_some(), |d| d.child(name_tag(name, this_size, s.position)))
                .into_any_element()
        }).collect();
        let mut rows = rows;
        // Separator doubles as a resize handle.
        let separator = div()
            .id("dock-divider")
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor(if vertical { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &gpui::MouseDownEvent, window, cx| {
                let s = this.settings.read(cx).dock.clone();
                this.resizing = Some(Resize { from: from_edge(e.position, window.viewport_size(), s.position), size: s.size, moved: false });
            }))
            .on_drag(Resizing, |_, _, _, cx| cx.new(|_| Unseen))
            .on_drag_move::<Resizing>(cx.listener(|this, e: &DragMoveEvent<Resizing>, window, cx| {
                let Some(r) = this.resizing.as_mut() else { return };
                r.moved = true;
                let r = *r;
                let s = this.settings.read(cx).dock.clone();
                let to = resized(r, from_edge(e.event.position, window.viewport_size(), s.position));
                if to != s.size {
                    // The file is written on release.
                    this.settings.update(cx, |now, cx| {
                        now.dock.size = to;
                        cx.notify();
                    });
                }
                cx.notify();
            }));
        let mark = div().bg(color::hairline());
        rows.push(match s.position {
            Position::Bottom => separator.w(px(SEPARATOR - GAP)).h(px(s.size)).child(mark.w(px(1.)).h(px(s.size * 0.8))),
            _ => separator.h(px(SEPARATOR - GAP)).w(px(s.size)).child(mark.h(px(1.)).w(px(s.size * 0.8))),
        }.into_any_element());
        let trash_size = sizes[apps + 1];
        let full = self.trash_full;
        rows.push(
            div()
                .id("dock-trash")
                .relative()
                .size(px(trash_size))
                .flex_none()
                .cursor_pointer()
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        if this.unnamed != Some(apps) {
                            this.unnamed = None;
                        }
                        this.hovered = Some(apps);
                    }
                    cx.notify();
                }))
                .active(|s| s.opacity(0.8))
                .on_click(|_, _, _| trash::open())
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.unnamed = Some(apps);
                    cx.notify();
                    trash_menu(full, this.menu_at(e.position), place, window, cx);
                }))
                .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(color::row_picked()).rounded(px(trash_size * 0.22)))
                .on_drop(|paths: &ExternalPaths, _, cx| {
                    crate::sounds::play(crate::sounds::Effect::Trash, cx);
                    trash::put(paths.paths().to_vec());
                })
                .child(match trash::icon(full) {
                    Some(path) => img(picture(&path, s.size, largest, trash_size, window, cx)).size_full().into_any_element(),
                    None => div().size_full().flex().items_center().justify_center().child(glyph("trash", trash_size * 0.6, color::muted())).into_any_element(),
                })
                .when(self.hovered == Some(apps) && self.named.is_some(), |d| d.child(name_tag("Trash".into(), trash_size, s.position)))
                .into_any_element(),
        );

        let all_size = sizes[0];
        let all = apps + 1;
        rows.insert(
            0,
            div()
                .id("dock-all-apps")
                .relative()
                .size(px(all_size))
                .flex_none()
                .cursor_pointer()
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        this.unnamed = None;
                        this.hovered = Some(all);
                    }
                    cx.notify();
                }))
                .active(|s| s.opacity(0.8))
                .on_click(|_, _, cx| crate::all_apps::toggle(cx))
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child({
                    let shown: Vec<std::path::PathBuf> = minis.iter().map(|p| picture(p, all_size * 0.34, all_size * 0.34, all_size * 0.34, window, cx)).collect();
                    all_apps_icon(all_size, &shown)
                })
                .when(self.hovered == Some(all) && self.named.is_some(), |d| d.child(name_tag("All Apps".into(), all_size, s.position)))
                .into_any_element(),
        );

        let bar = div()
            .flex()
            .flex_none()
            .gap(px(GAP))
            .p(px(PADDING))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .when(moving == Moving::Fades && self.out < 1., |d| d.opacity(self.out))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                this.hovered = None;
                cx.notify();
                dock_menu(this.settings.clone(), this.menu_at(e.position), place, window, cx);
            }))
            .children(rows);
        let bar = match s.position {
            Position::Bottom => bar.flex_row().items_end().mb(px(EDGE)).relative().top(px(aside)),
            Position::Left => bar.flex_col().items_start().ml(px(EDGE)).relative().left(px(-aside)),
            Position::Right => bar.flex_col().items_end().mr(px(EDGE)).relative().left(px(aside)),
        };
        let root = div()
            .id("dock-surface")
            .size_full()
            // niri doesn't close menus for clicks on our own surfaces.
            .capture_any_mouse_down(|_, _, cx| menu::close_all(cx))
            .flex()
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.landed = this.carried;
                this.dragged = None;
                if let Some(order) = this.order.take() {
                    settings::set(&["namios", "dock", "pinned"], serde_json::json!(order));
                    this.order = Some(order);
                    cx.notify();
                }
            }))
            // Only on real motion: gpui may report hover at the last position after leaving.
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !*over {
                    this.hover(false, cx);
                }
            }))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if this.unnamed.is_some() && !menu::any_open() {
                    this.unnamed = None;
                }
                let s = this.settings.read(cx).dock.clone();
                this.pointer = Some(this.along(e.position, &s));
                this.hover(true, cx);
                cx.notify();
            }));
        let root = match s.position {
            Position::Bottom => root.flex_col().justify_end().items_center(),
            Position::Left => root.flex_row().justify_start().items_center(),
            Position::Right => root.flex_row().justify_end().items_center(),
        };
        root.when(!away, |d| d.child(bar))
    }
}

#[cfg(test)]
mod tests {
    use super::{cut_short, towards};
    use crate::settings::{self, Position};

    fn dock(hide: bool, magnification: f32, position: Position) -> settings::Dock {
        settings::Dock { on: true, size: 36., magnification, position, hide, open_apps: true, pinned: Vec::new() }
    }

    #[test]
    fn a_swipe_from_its_edge_brings_it() {
        use super::{SWIPE, around, has_touchscreen, swiped};
        use gpui::{Bounds, point, px, size};
        let at = |x: f32, y: f32| point(px(x), px(y));
        assert!(swiped(Position::Bottom, at(600., 5.), at(600., 5. - SWIPE)) && !swiped(Position::Bottom, at(600., 5.), at(700., 0.)));
        assert!(swiped(Position::Left, at(2., 300.), at(2. + SWIPE, 300.)) && swiped(Position::Right, at(6., 300.), at(6. - SWIPE, 300.)));
        assert!(!swiped(Position::Left, at(2., 300.), at(2., 100.)), "along the edge");
        // The rest of the screen, and nothing of the dock.
        let (screen, dock) = (size(px(1280.), px(800.)), Bounds::new(at(400., 740.), size(px(480.), px(60.))));
        let rest = around(screen, dock);
        assert_eq!(rest.len(), 3, "nothing under a dock at the screen's edge");
        assert!(rest.iter().all(|b| !b.intersects(&dock)));
        let area = |b: &Bounds<gpui::Pixels>| f32::from(b.size.width) * f32::from(b.size.height);
        assert_eq!(rest.iter().map(area).sum::<f32>() + area(&dock), 1280. * 800.);
        assert!(has_touchscreen("N: Name=\"Touch\"\nB: PROP=2\n") && !has_touchscreen("N: Name=\"Touchpad\"\nB: PROP=5\nB: PROP=0\n"));
    }

    #[test]
    fn its_menu_says_what_it_will_do_and_ticks_where_it_is() {
        use super::{Change, dock_change, dock_entries};
        let s = dock(false, 1., Position::Bottom);
        let entries = dock_entries(&s, true);
        let labels: Vec<&str> = entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Turn Hiding On", "Turn Magnification On", "", "Position on Screen", "", "Dock Settings…"]);
        assert!(entries[2].separator && entries[4].separator);
        let at: Vec<(&str, bool)> = entries[3].children.iter().map(|e| (e.label.as_str(), e.ticked)).collect();
        assert_eq!(at, [("Left", false), ("Bottom", true), ("Right", false)]);
        let picked: Vec<Option<Change>> = [entries[0].id, entries[1].id, entries[3].children[0].id, entries[3].children[2].id, entries[5].id].iter().map(|id| dock_change(*id, &s)).collect();
        assert_eq!(picked, [Some(Change::Hide(true)), Some(Change::Magnify(true)), Some(Change::Place(Position::Left)), Some(Change::Place(Position::Right)), Some(Change::Settings)]);
        assert_eq!(dock_change(0, &s), None);

        let s = dock(true, 1.4, Position::Left);
        let entries = dock_entries(&s, true);
        assert_eq!((entries[0].label.as_str(), entries[1].label.as_str()), ("Turn Hiding Off", "Turn Magnification Off"));
        assert_eq!(entries[3].children.iter().map(|e| e.ticked).collect::<Vec<_>>(), [true, false, false]);
        assert_eq!((dock_change(entries[0].id, &s), dock_change(entries[1].id, &s)), (Some(Change::Hide(false)), Some(Change::Magnify(false))));
        assert!(!dock_entries(&dock(false, 1., Position::Bottom), false)[1].enabled);
        assert!(dock_entries(&s, false)[1].enabled);
    }

    #[test]
    fn hiding_it_comes_out_at_the_edge_and_lingers_after() {
        use super::{LINGER, shows};
        use std::time::Duration;
        assert!(shows(false, false, false, None));
        assert!(!shows(true, false, false, None));
        assert!(shows(true, true, false, None));
        assert!(shows(true, false, false, Some(Duration::from_millis(200))));
        assert!(!shows(true, false, false, Some(LINGER)));
        assert!(!shows(true, false, false, Some(Duration::from_secs(3))));
        assert!(shows(true, false, true, Some(Duration::from_secs(3))));
    }

    #[test]
    fn hiding_the_edge_takes_the_pointer_along_it_and_under_the_dock_while_out() {
        use super::{EDGE, EDGE_STRIP, strip_region};
        assert_eq!(strip_region(Position::Bottom, 1280., EDGE_STRIP, None), [(0., EDGE - EDGE_STRIP, 1280., EDGE_STRIP)]);
        assert_eq!(strip_region(Position::Left, 800., EDGE_STRIP, None), [(0., 0., EDGE_STRIP, 800.)]);
        assert_eq!(strip_region(Position::Right, 800., EDGE_STRIP, None), [(EDGE - EDGE_STRIP, 0., EDGE_STRIP, 800.)]);
        assert_eq!(strip_region(Position::Bottom, 1280., EDGE_STRIP, Some((500., 280.)))[1], (500., 0., 280., EDGE));
        assert_eq!(strip_region(Position::Right, 800., EDGE_STRIP, Some((300., 200.)))[1], (0., 300., EDGE, 200.));
    }

    #[test]
    fn the_background_keeps_its_thickness_and_the_icons_stand_out() {
        use super::{EDGE, GAP, PADDING, SEPARATOR, icons_region, shelf_bounds};
        let thick = 36. + PADDING * 2.;
        // At rest the pointer counts on the background and the gap under it alone.
        assert_eq!(icons_region(100., 300., thick, &[36., 36., 36.]), [(100., 0., 300., EDGE + thick)]);
        // One grown to 50 stands 8 out of it (6 of the 14 are the padding).
        let grown = icons_region(100., 300., thick, &[36., 50., 36.]);
        assert_eq!(grown[1..], [(100. + PADDING + 36. + GAP - GAP / 2., EDGE + thick, 50. + GAP, 50. - 36. - PADDING)]);
        // The Trash is past the divider.
        let trash = icons_region(0., 300., thick, &[36., 36., 50.]);
        assert_eq!(trash[1].0, PADDING + 2. * (36. + GAP) + SEPARATOR - GAP / 2.);
        assert_eq!(shelf_bounds(Position::Bottom, (100., 300., thick, 0.), 116., 0., 0.), (100., 116. - EDGE - thick, 300., thick));
        // Above a bar at the bottom.
        assert_eq!(shelf_bounds(Position::Bottom, (100., 300., thick, 0.), 116., 0., 30.).1, 116. - 30. - EDGE - thick);
        // Beside, a bar on top leaves the icons' surface 30 less.
        assert_eq!(shelf_bounds(Position::Left, (100., 300., thick, 0.), 116., 30., 0.), (EDGE, 130., thick, 300.));
        assert_eq!(shelf_bounds(Position::Right, (100., 300., thick, 20.), 116., 30., 0.), (116. - EDGE - thick + 20., 130., thick, 300.));
    }

    #[test]
    fn its_divider_dragged_makes_it_larger_or_smaller() {
        use super::{Resize, from_edge, resized};
        use gpui::{point, px, size};
        let r = Resize { from: 50., size: 36., moved: true };
        assert_eq!(resized(r, 50.), 36.);
        assert_eq!(resized(r, 62.4), 48.);
        assert_eq!(resized(r, 40.), 26.);
        assert_eq!(resized(r, 400.), 96.);
        assert_eq!(resized(r, -100.), 24.);
        let surface = size(px(1000.), px(120.));
        assert_eq!(from_edge(point(px(500.), px(100.)), surface, Position::Bottom), 20. / crate::look::scale());
        assert_eq!(from_edge(point(px(30.), px(100.)), surface, Position::Left), 30. / crate::look::scale());
        assert_eq!(from_edge(point(px(970.), px(100.)), surface, Position::Right), 30. / crate::look::scale());
    }

    #[test]
    fn a_name_tag_says_the_name_and_cuts_only_a_long_one() {
        assert_eq!(cut_short("Firefox".into()), "Firefox");
        let long = cut_short("A".repeat(80));
        assert_eq!(long.chars().count(), 48);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn settles_exactly_and_goes_by_the_time_gone() {
        let mut at = 0.;
        for _ in 0..60 {
            at = towards(at, 1., 1. / 60., 0.05);
        }
        assert_eq!(at, 1.);
        // Frame-rate independent.
        let two = towards(towards(0., 1., 0.01, 0.05), 1., 0.01, 0.05);
        assert!((two - towards(0., 1., 0.02, 0.05)).abs() < 0.001);
    }

    #[test]
    fn with_reduce_motion_it_fades_where_it_is() {
        use super::{Moving, stepped};
        let (grown, out) = stepped((0., 0.), (1., 1.), 0.09, Moving::Fades);
        assert_eq!(grown, 1.);
        assert!((out - 0.5).abs() < 0.01);
        let (_, back) = stepped((1., out), (0., 0.), 0.03, Moving::Fades);
        assert!((back - 0.3).abs() < 0.01);
        assert_eq!(stepped((1., 0.1), (0., 0.), 0.2, Moving::Fades), (0., 0.));
        assert_eq!(stepped((0., 0.), (1., 1.), 1. / 60., Moving::Still), (1., 1.));
        let (g, o) = stepped((0., 0.), (1., 1.), 1. / 60., Moving::Moves);
        assert!(g > 0. && g < 1. && o > 0. && o < 1.);
    }
}
