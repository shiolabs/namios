//! Components on a surface of their own: in place of namiOS's Dock (`dock`), and anywhere on the
//! screen (`screen`). One run of each is shown on every screen, and takes the pointer only where it
//! draws something. namiOS's own Dock is there until the one in its place is allowed what it asks for
//! and has something to show, and again if that stops.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, Bounds, Context, DisplayId, Entity, Global, PlatformDisplay, Pixels, Size, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, size};

use crate::component_files::{self, Component};
use crate::component_run::Place;
use crate::component_view::ComponentView;
use crate::lang::component::program::Standing;
use crate::look::{color, px, text};
use crate::settings::Position;

/// Between a Dock and the edge of the screen, as namiOS's.
const EDGE: f32 = 8.;
/// What a surface opens at. It grows to what's drawn.
const FIRST: f32 = 200.;
/// How often a surface asks for the size it needs.
const ASKED: u8 = 20;
/// How long a login waits for one before namiOS's Dock is shown.
const WAIT: Duration = Duration::from_secs(2);

struct One {
    component: Component,
    place: Place,
    view: Entity<ComponentView>,
    since: Instant,
    windows: HashMap<(DisplayId, Position), WindowHandle<Surface>>,
    /// What a Dock at the edge takes of the screen, as last drawn.
    deep: Rc<Cell<f32>>,
    said: bool,
    /// A draft, which is seen over the windows.
    over: bool,
}

impl One {
    fn standing(&self) -> Standing {
        let p = self.component.program.as_ref().map(|p| &p.program);
        p.map(|p| if self.place == Place::Dock { p.dock_at.clone() } else { p.screen_at.clone() }).unwrap_or_default()
    }

    fn close(&mut self, cx: &mut App) {
        for (_, window) in self.windows.drain() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

#[derive(Default)]
struct All {
    known: bool,
    /// One being built, shown in the place of the component it's a version of, over the windows.
    draft: Option<Draft>,
    /// The others, as they were read.
    read: Vec<Component>,
    are: Vec<One>,
    /// One of them draws the notifications.
    notes: bool,
    /// One of them stands in place of the island.
    island: bool,
}
impl Global for All {}

type Draft = (Component, Option<String>, Option<crate::component_run::Trial>);

/// Shows this one of Build's, or none.
pub fn draft(draft: Option<Draft>, cx: &mut App) {
    let all = cx.default_global::<All>();
    if draft.is_none() && all.draft.is_none() {
        return;
    }
    all.draft = draft;
    let read = all.read.clone();
    are(&read, cx);
}

/// The components that are on, as they were read. Of the Docks, the first stands.
pub fn are(components: &[Component], cx: &mut App) {
    let draft = cx.default_global::<All>().draft.clone();
    let read = components.to_vec();
    let of = draft.as_ref().and_then(|d| d.1.clone());
    let with: Vec<Component> = draft.iter().map(|d| d.0.clone()).chain(read.iter().filter(|c| Some(&c.id) != of.as_ref()).cloned()).collect();
    let components = &with[..];
    let shows = |c: &&Component, dock: bool| c.program.as_ref().is_some_and(|p| if dock { p.dock } else { p.screen });
    let wanted = components.iter().find(|c| shows(c, true)).map(|c| (c, Place::Dock)).into_iter().chain(components.iter().filter(|c| shows(c, false) && (!locks(c) || draft.as_ref().is_some_and(|d| d.0 == **c))).map(|c| (c, Place::Screen)));
    let mut had = std::mem::take(&mut cx.default_global::<All>().are);
    let mut now = Vec::new();
    for (component, place) in wanted {
        now.push(match had.iter().position(|o| o.place == place && o.component == *component) {
            Some(i) => had.swap_remove(i),
            None => {
                let of = draft.as_ref().filter(|d| d.0 == *component);
                let trial = of.and_then(|d| d.2.clone());
                let view = cx.new(|cx| ComponentView::new(component.clone(), place, trial, Vec::new(), cx));
                One { over: of.is_some(), component: component.clone(), place, view, since: Instant::now(), windows: HashMap::new(), deep: Default::default(), said: false }
            }
        });
    }
    had.iter_mut().for_each(|o| o.close(cx));
    let before = cx.default_global::<All>();
    let (notes, island) = (before.notes, before.island);
    *cx.default_global::<All>() = All { known: true, are: now, draft, read, notes, island };
}

/// The lock screen's own process has it (login/lock_component.rs).
fn locks(c: &Component) -> bool {
    c.program.as_ref().is_some_and(|p| p.program.screen_at.lock)
}

/// At login they're read at once, so that namiOS's own Dock and bar aren't shown first.
fn know(listed: &[String], cx: &mut App) {
    if !cx.default_global::<All>().known {
        let all: Vec<Component> = component_files::all().into_iter().filter(|c| c.on(listed)).collect();
        are(&all, cx);
    }
}

/// Opened again, after the bar: what's opened first is nearest the edge.
pub fn after_the_bar(cx: &mut App) {
    let mut all = std::mem::take(&mut cx.default_global::<All>().are);
    all.iter_mut().for_each(|o| o.close(cx));
    cx.default_global::<All>().are = all;
}

/// The component whose view opens in place of Control Center: the first that's on.
pub fn control_center(cx: &mut App) -> Option<String> {
    let listed = cx.global::<crate::settings::Now>().0.read(cx).components.clone();
    know(&listed, cx);
    cx.global::<All>().read.iter().find(|c| c.program.as_ref().is_some_and(|p| p.control_center)).map(|c| c.id.clone())
}

/// Whether one stands in place of namiOS's bar, or is about to.
pub fn in_place_of_the_bar(listed: &[String], cx: &mut App) -> bool {
    know(listed, cx);
    cx.global::<All>().are.iter().filter(|o| o.standing().bar).any(|o| {
        let v = o.view.read(cx);
        v.stands() || v.loading() && o.since.elapsed() < WAIT
    })
}

/// Whether one draws the notifications in place of namiOS's banners. (While it draws none, too.)
pub fn in_place_of_notifications(cx: &App) -> bool {
    cx.try_global::<All>().is_some_and(|a| a.notes)
}

/// Whether one stands in place of the island and the bar's clock.
pub fn in_place_of_the_island(cx: &App) -> bool {
    cx.try_global::<All>().is_some_and(|a| a.island)
}

/// The one that draws what namiOS opens itself, with a window as large as the screen and the keyboard
/// (Search, the window switcher, All Apps, the calendar), or the level.
pub fn drawn_by(which: impl Fn(&Standing) -> bool, cx: &App) -> Option<Drawn> {
    // (A draft is on the screen, with an example.)
    let one = cx.try_global::<All>()?.are.iter().find(|o| !o.over && which(&o.standing()) && o.view.read(cx).runs())?;
    Some(Drawn { view: one.view.clone(), standing: one.standing() })
}

/// The one that draws this panel, by its word in `replaces`.
pub fn panel_by(panel: &str, cx: &App) -> Option<Drawn> {
    drawn_by(|s| s.panel == panel, cx)
}

pub struct Drawn {
    view: Entity<ComponentView>,
    standing: Standing,
}

impl Drawn {
    /// Where it stands on a surface as large as the screen, which takes the pointer only where it's drawn.
    /// `covers`: the surface is over the bar too.
    pub fn placed(self, covers: bool, cx: &App) -> gpui::Div {
        let (x, y) = (self.standing.x as f32, self.standing.y as f32);
        let has = |side: &str| self.standing.at.split('-').any(|w| w == side);
        let solid = self.view.read(cx).solid.clone();
        solid.borrow_mut().clear();
        let glass = crate::surface::glass(cx);
        let measured = canvas(
            move |_, window, _| {
                let k = crate::look::scale();
                let region = pointed(std::mem::take(&mut *solid.borrow_mut()), k);
                // (Without glass nothing below catches a press outside it, so the whole surface does.)
                window.set_input_region(glass.then_some(&region));
            },
            |_, _, _, _| {},
        );
        let bar = if covers { crate::bar::HEIGHT } else { 0. };
        // A press in it isn't one outside, which closes what it draws.
        let its = div().on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()).relative().flex_none().left(px(x)).top(px(y)).child(self.view).child(measured.absolute().top_0().left_0().size_full());
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .map(|d| if crate::bar::at_bottom() { d.pb(px(bar)) } else { d.pt(px(bar)) })
            .map(|d| if has("left") { d.justify_start() } else if has("right") { d.justify_end() } else { d.justify_center() })
            .map(|d| if has("top") { d.items_start() } else if has("bottom") { d.items_end() } else { d.items_center() })
            .font_family(crate::look::font())
            .text_size(px(text::BODY))
            .text_color(gpui::rgb(color::text()))
            .child(its)
    }
}

/// Their surfaces, on each screen; whether one stands in place of namiOS's Dock.
pub fn on(position: Position, listed: &[String], cx: &mut App) -> bool {
    know(listed, cx);
    let mut all = std::mem::take(&mut cx.default_global::<All>().are);
    let displays = cx.displays();
    let (mut docked, mut noted, mut islanded) = (false, false, false);
    for one in &mut all {
        one.view.update(cx, |v, cx| v.look_again(cx));
        let (stands, loading, trouble) = {
            let v = one.view.read(cx);
            (if one.standing().arrives() { v.runs() } else { v.stands() }, v.loading(), v.trouble().map(|t| t.1.to_string()))
        };
        if let Some(why) = trouble && !std::mem::replace(&mut one.said, true) {
            let name = &one.component.name;
            eprintln!("component {}: {why}", one.component.id);
            let panel = crate::component_panels::name(&one.standing().panel).map(|n| format!("{n} is namiOS's own until it's turned on again."));
            let what = if let Some(said) = &panel { said } else if one.place == Place::Dock && one.standing().bar { "The Dock and the bar are namiOS's own until it's turned on again." } else if one.place == Place::Dock { "The Dock is namiOS's own until it's turned on again." } else if one.standing().bar { "The bar is namiOS's own until it's turned on again." } else if one.standing().notifications { "Notifications are namiOS's own until it's turned on again." } else if one.standing().search { "Search is namiOS's own until it's turned on again." } else if one.standing().island { "The Island is namiOS's own until it's turned on again." } else if one.standing().switcher { "The window switcher is namiOS's own until it's turned on again." } else { "Turn it on again in Settings." };
            crate::notifications::post(name, format!("{name} stopped"), what.into(), None, cx);
        }
        if one.place == Place::Dock {
            docked = stands || loading && one.since.elapsed() < WAIT;
        }
        islanded |= one.standing().island && !one.over && (stands || loading && one.since.elapsed() < WAIT);
        if !stands || one.standing().called() && !one.over {
            one.close(cx);
            continue;
        }
        // Notifications and the level are on one screen, the one in use, and stay there while they show.
        let mut displays = displays.clone();
        if one.standing().arrives() {
            // (A draft shows an example.)
            noted |= !one.over && one.standing().notifications;
            let busy = one.view.read(cx).stands().then(|| one.windows.keys().next().map(|k| k.0)).flatten().filter(|id| displays.iter().any(|d| d.id() == *id));
            if let Some(id) = busy.or_else(|| crate::surface::display_in_use(cx).map(|d| d.id())) {
                displays.retain(|d| d.id() == id);
            }
        }
        one.windows.retain(|(id, at), window| {
            let keep = *at == position && displays.iter().any(|d| d.id() == *id) && crate::alive(*window, cx);
            if !keep {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            keep
        });
        for display in &displays {
            let key = (display.id(), position);
            if !one.windows.contains_key(&key) && let Some(window) = open(one, position, display.as_ref(), cx) {
                one.windows.insert(key, window);
            }
        }
    }
    let now = cx.default_global::<All>();
    now.are = all;
    let island = std::mem::replace(&mut now.island, islanded) != islanded;
    if island {
        cx.refresh_windows();
        crate::look_again();
    }
    let now = cx.default_global::<All>();
    if std::mem::replace(&mut now.notes, noted) != noted {
        crate::notifications::drawn_by_another(cx);
    }
    docked
}

/// What a Dock takes of the screen; None: there's none but namiOS's.
pub fn reserved(cx: &App) -> Option<f32> {
    cx.try_global::<All>()?.are.iter().find(|o| o.place == Place::Dock && !o.windows.is_empty()).map(|o| o.deep.get())
}

/// Where a surface is held, and how far from there: top, right, bottom, left.
fn held(s: &Standing) -> (Anchor, [f32; 4]) {
    let (x, y) = (s.x as f32, s.y as f32);
    let (mut anchor, mut margin) = (Anchor::empty(), [0.; 4]);
    for (side, of, i, by) in [("top", Anchor::TOP, 0, y), ("right", Anchor::RIGHT, 1, -x), ("bottom", Anchor::BOTTOM, 2, -y), ("left", Anchor::LEFT, 3, x)] {
        if s.at.split('-').any(|w| w == side) {
            anchor |= of;
            margin[i] = by;
        }
    }
    if s.stretch {
        anchor |= if ["top", "bottom"].contains(&s.at.as_str()) { Anchor::LEFT | Anchor::RIGHT } else { Anchor::TOP | Anchor::BOTTOM };
    }
    (anchor, margin)
}

/// Without those inside another: niri frosts by the outline of each, and a button's in a panel's is none.
/// Where a surface takes the pointer. niri frosts what is under it there, up to an empty rectangle
/// (desktop/niri/35): behind it are the boxes that only take the pointer, with nothing drawn.
fn pointed(all: Vec<crate::component_view::Solid>, k: f32) -> Vec<Bounds<Pixels>> {
    let of = |filled: bool| outermost(all.iter().filter(|s| s.filled == filled).map(|s| (s.bounds, s.radius)).collect());
    let (drawn, clear) = (of(true), of(false));
    let mut region: Vec<Bounds<Pixels>> = drawn.into_iter().flat_map(|(b, radius)| crate::surface::rounded(b, radius.min(f32::from(b.size.width.min(b.size.height)) / k / 2.))).collect();
    if !clear.is_empty() {
        region.push(Bounds::default());
        region.extend(clear.into_iter().map(|(b, _)| b));
    }
    region
}

fn outermost(all: Vec<(Bounds<Pixels>, f32)>) -> Vec<(Bounds<Pixels>, f32)> {
    let within = |a: &Bounds<Pixels>, b: &Bounds<Pixels>| a.origin.x >= b.origin.x && a.origin.y >= b.origin.y && a.right() <= b.right() && a.bottom() <= b.bottom();
    // (Of two the same, the first.)
    all.iter().enumerate().filter(|(i, (a, _))| !all.iter().enumerate().any(|(j, (b, _))| i != &j && within(a, b) && (!within(b, a) || j < *i))).map(|(_, one)| *one).collect()
}

struct Surface {
    view: Entity<ComponentView>,
    place: Place,
    position: Position,
    standing: Standing,
    deep: Rc<Cell<f32>>,
    /// The size of what it last drew, and how often it asked for that without having it.
    told: Rc<Cell<((f32, f32), u8)>>,
    focus: gpui::FocusHandle,
    keys: bool,
}

fn open(one: &One, position: Position, display: &dyn PlatformDisplay, cx: &mut App) -> Option<WindowHandle<Surface>> {
    let screen = display.bounds();
    let (mut standing, place, view, deep) = (one.standing(), one.place, one.view.clone(), one.deep.clone());
    if standing.island && crate::bar::at_bottom() {
        standing.at = standing.at.replace("top", "bottom");
        standing.y = -standing.y;
    }
    let edge = standing.at.is_empty();
    let (anchor, margin) = match position {
        _ if !edge => held(&standing),
        Position::Bottom => (Anchor::BOTTOM, [0.; 4]),
        Position::Left => (Anchor::LEFT, [0.; 4]),
        Position::Right => (Anchor::RIGHT, [0.; 4]),
    };
    let [top, right, bottom, left] = margin.map(px);
    let first = match (standing.stretch, standing.at.as_str()) {
        (false, _) => size(px(FIRST), px(FIRST)),
        (true, "top" | "bottom") => size(screen.size.width, px(FIRST)),
        _ => size(px(FIRST), screen.size.height),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, first))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:component".into(),
            layer: if standing.arrives() { Layer::Overlay } else if standing.over || one.over { Layer::Top } else { Layer::Bottom },
            anchor,
            // (Clear of the bar, but of nothing it keeps clear itself.)
            // (The island's is in the bar.)
            exclusive_zone: Some(px(if edge || standing.reserve { deep.get() } else if standing.island { -1. } else { 0. })),
            margin: Some((top, right, bottom, left)),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    crate::surface::said(
        "a component's surface",
        cx.open_window(options, |window, cx| {
            crate::surface::follow_theme(window, cx);
            cx.new(|cx: &mut Context<Surface>| {
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                Surface { view, place, position, standing, deep, told: Default::default(), focus: cx.focus_handle(), keys: false }
            })
        }),
    )
    .ok()
}

impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let edge = self.standing.at.is_empty();
        // Not held at a side, how far it's moved is room on the other side of it.
        let aside = |on: bool, by: f64| if on { by as f32 } else { 0. };
        let (across, down) = (!self.standing.at.contains("left") && !self.standing.at.contains("right"), !self.standing.at.contains("top") && !self.standing.at.contains("bottom"));
        let (x, y) = if edge { (0., 0.) } else { (aside(across, self.standing.x), aside(down, self.standing.y)) };
        let (reserve, deep, told, upright, solid, most) = (self.standing.reserve, self.deep.clone(), self.told.clone(), if edge { self.position != Position::Bottom } else { ["left", "right"].contains(&self.standing.at.as_str()) }, self.view.read(cx).solid.clone(), window.display(cx).map(|d| d.bounds().size));
        let of_bar = self.standing.bar;
        let along = self.standing.stretch.then(|| ["top", "bottom"].contains(&self.standing.at.as_str()));
        solid.borrow_mut().clear();
        let measured = canvas(
            move |bounds, window, _| {
                let k = crate::look::scale();
                // (What nothing in it fills or presses is passed by.)
                let region = pointed(std::mem::take(&mut *solid.borrow_mut()), k);
                window.set_input_region(Some(&region));
                let (w, h) = (f32::from(bounds.size.width) / k + 2. * x.abs(), f32::from(bounds.size.height) / k + 2. * y.abs());
                let (w, h) = if edge { if upright { (w + EDGE, h) } else { (w, h + EDGE) } } else { (w, h) };
                let now = (w.ceil().max(1.), h.ceil().max(1.));
                let has = window.viewport_size();
                let fits: Size<Pixels> = size(px(now.0), px(now.1));
                let fits = most.map_or(fits, |m| size(fits.width.min(m.width), fits.height.min(m.height)));
                // (Niri says how long the edge is.)
                let fits = match along { Some(true) => size(has.width, fits.height), Some(false) => size(fits.width, has.height), None => fits };
                let (last, asked) = told.get();
                let asked = if last == now { asked } else { 0 };
                // What it has is what counts: niri's answer to the size it opened at comes after the first
                // drawing, and undoes a size asked for then. (A few times: niri may have a reason.)
                let off = (fits.width - has.width).abs() > gpui::px(1.) || (fits.height - has.height).abs() > gpui::px(1.);
                if off && asked < ASKED {
                    window.resize(fits);
                }
                told.set((now, if off { asked.saturating_add(1) } else { 0 }));
                if last != now {
                    if edge || reserve {
                        let takes = if upright { now.0 } else { now.1 };
                        deep.set(takes);
                        window.set_exclusive_zone(px(takes));
                    }
                }
                let drawn = if of_bar { &crate::BAR_DRAWN } else { &crate::start::DOCK_DRAWN };
                drawn.store(true, std::sync::atomic::Ordering::Relaxed);
            },
            |_, _, _, _| {},
        );
        let held = |over: bool, cx: &mut App| {
            if let Some(notes) = cx.try_global::<crate::notifications::Shared>().map(|n| n.0.clone()) {
                notes.update(cx, |n, _| n.hold(over));
            }
        };
        let its = div().id("its").when(self.standing.notifications && self.view.read(cx).stands(), |d| {
            d.on_mouse_move(move |_, _, cx| held(true, cx)).on_hover(move |over, _, cx| if !*over { held(false, cx) })
        }).relative().flex_none().when(along == Some(true), |d| d.w_full()).when(along == Some(false), |d| d.h_full()).left(px(x)).top(px(y)).child(self.view.clone()).child(measured.absolute().top_0().left_0().size_full());
        // The keyboard is its own only while it has a key for something, and after a press on it.
        let keys = self.view.read(cx).has_keys() && !self.standing.called();
        if keys != std::mem::replace(&mut self.keys, keys) {
            window.set_keyboard_interactivity(if keys { KeyboardInteractivity::OnDemand } else { KeyboardInteractivity::None });
            if keys {
                window.focus(&self.focus, cx);
            }
        }
        let its = its.when(keys, |d| {
            let view = self.view.clone();
            d.track_focus(&self.focus).on_key_down(move |e: &gpui::KeyDownEvent, _, cx| {
                if !e.keystroke.modifiers.modified() && view.update(cx, |v, cx| v.key(e.keystroke.key.as_str(), cx)) {
                    cx.stop_propagation();
                }
            })
        });
        let all = div().size_full().flex().items_center().justify_center().font_family(crate::look::font()).text_size(px(text::BODY)).text_color(gpui::rgb(color::text()));
        match self.position {
            _ if self.place != Place::Dock || !edge => all,
            Position::Bottom => all.items_start(),
            Position::Left => all.justify_end(),
            Position::Right => all.justify_start(),
        }
        .child(its)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_in_a_panel_is_the_panels() {
        let b = |x: f32, w: f32| (Bounds::new(gpui::point(gpui::px(x), gpui::px(0.)), size(gpui::px(w), gpui::px(10.))), 4.);
        let solid = |s: (Bounds<Pixels>, f32), filled| crate::component_view::Solid { bounds: s.0, radius: 0., filled };
        let region = pointed(vec![solid(b(0., 80.), false), solid(b(0., 40.), true), solid(b(5., 10.), true)], 1.);
        assert_eq!(region.last(), Some(&b(0., 80.).0));
        assert!(region[region.len() - 2].is_empty() && region[..region.len() - 2].iter().all(|r| !r.is_empty() && r.right() <= b(0., 40.).0.right()));
        assert!(pointed(vec![solid(b(0., 40.), true)], 1.).iter().all(|r| !r.is_empty()));
        assert_eq!(outermost(vec![b(5., 10.), b(0., 40.), b(0., 40.), b(35., 10.)]), [b(0., 40.), b(35., 10.)]);
    }

    #[test]
    fn it_is_held_where_it_stands() {
        let at = |at: &str| held(&Standing { at: at.into(), x: -20., y: 30., ..Default::default() });
        assert_eq!(at("bottom-right"), (Anchor::BOTTOM | Anchor::RIGHT, [0., 20., -30., 0.]));
        assert_eq!(at("top"), (Anchor::TOP, [30., 0., 0., 0.]));
        assert_eq!(held(&Standing { at: "top".into(), stretch: true, ..Default::default() }).0, Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        assert_eq!(at("center"), (Anchor::empty(), [0.; 4]));
    }
}
