//! The expanded island: a black card below the clock, opened on a spring (`motion::Opening`).
//! Tabs: Media, Calendar, Shelf, Timer; a sideways swipe skips a track or switches tab (`skip`).
//! Its surface is sized to the card's maximum so a drag out of it leaves the surface;
//! a full-screen surface behind catches outside clicks.

use crate::look::Type as _;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, Context, DisplayId, ExternalDragPayload, ExternalPaths, FileDragPaths, FocusHandle, FontWeight, KeyDownEvent, MouseButton, ObjectFit, Pixels, ScrollWheelEvent, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, img, point, relative, rgb, rgba, size,
};

use super::audio::{self, BANDS};
use super::compact::BAR;
use super::skip::{Skip, Swiped};
use super::{Island, faces};
use crate::icons::glyph;
use crate::tip::Tip;
use crate::look::Stop;
use crate::look::{color, px, shape, text};
use crate::motion::{self, Sprung};

/// Includes the shadow.
const WIDTH: f32 = 600.;
const HEIGHT: f32 = 320.;
const CARD: f32 = 480.;
const TOP: f32 = BAR + 6.;
const ROUND: f32 = 24.;
const SIDE: f32 = 20.;
const ART: f32 = 92.;
const BOTTOM: f32 = 18.;
const TAB_IN: u64 = 160;
/// Minutes.
const LENGTHS: [u64; 6] = [1, 3, 5, 10, 15, 30];
/// How tall it is as it leaves the island, and how far it comes down from the bar's edge.
const FROM_TALL: f32 = 28.;
const DROP: f32 = 6.;
/// Between these its contents fade in.
const INK: (f32, f32) = (0.6, 0.96);
/// How far a tab's contents slide in, from the side the tab is on.
const TAB_SLIDE: f32 = 14.;

/// The card's outline (x, y, width, height) in its surface, `grown` 0 to 1: out of the island's edge at the
/// bar, as wide as the island is there, to the whole card.
fn outline(grown: f32, island: f32, tall: f32, low: bool) -> [f32; 4] {
    let between = |from: f32, to: f32| from + (to - from) * grown;
    // The width goes ahead of the height, so what's in it is never cut off at the sides.
    let from = island.clamp(FROM_TALL, CARD);
    let w = from + (CARD - from) * (1. - (1. - grown).powi(3));
    let h = between(FROM_TALL.min(tall), tall);
    let gap = between(TOP - DROP, TOP);
    [(WIDTH - w) / 2., if low { HEIGHT - gap - h } else { gap }, w, h]
}

/// `at` between `from` and `to` as 0 to 1, soft at both ends.
fn part(at: f32, from: f32, to: f32) -> f32 {
    let t = ((at - from) / (to - from)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Media,
    Calendar,
    Shelf,
    Timer,
}

impl Tab {
    pub fn of(word: &str) -> Option<Tab> {
        Some(match word {
            "media" | "music" | "playing" => Tab::Media,
            "calendar" => Tab::Calendar,
            "shelf" | "files" => Tab::Shelf,
            "timer" => Tab::Timer,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Tab::Media => "media",
            Tab::Calendar => "calendar",
            Tab::Shelf => "shelf",
            Tab::Timer => "timer",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tab::Media => "music",
            Tab::Calendar => "calendar",
            Tab::Shelf => "inbox",
            Tab::Timer => "clock",
        }
    }

    fn said(self) -> &'static str {
        match self {
            Tab::Media => "Now Playing",
            Tab::Calendar => "Calendar",
            Tab::Shelf => "Shelf",
            Tab::Timer => "Timer",
        }
    }

    /// Until its content has been measured.
    fn height(self) -> f32 {
        match self {
            Tab::Media => 232.,
            Tab::Calendar => 214.,
            Tab::Shelf => 200.,
            Tab::Timer => 182.,
        }
    }
}

pub struct Card {
    focus: FocusHandle,
    tab: Tab,
    shown_tab: Tab,
    tab_since: Instant,
    /// 1 when the tab is to the right of the last one, -1 to the left.
    tab_from: f32,
    h: Sprung,
    body_h: Rc<Cell<f32>>,
    opening: motion::Opening,
    /// Hidden after a drag out; the surface lingers so the drag continues.
    away: bool,
    opened: Instant,
    frame: Option<Instant>,
    /// Seconds, and when read; extrapolated while playing.
    position: Option<(f64, Instant)>,
    track: Rc<Cell<Bounds<Pixels>>>,
    skip: Skip,
    vis: [f32; BANDS],
    outside: Option<WindowHandle<crate::surface::Outside>>,
    device: Option<String>,
    region: Option<[f32; 4]>,
    wants_ticks: bool,
    ticking: bool,
    /// Keyboard grab released while closing (`surface::Keys`).
    me: Option<WindowHandle<Card>>,
    keys: crate::surface::Keys,
}

fn island(cx: &App) -> Option<gpui::Entity<Island>> {
    super::shared(cx)
}

/// None if closed or closing.
pub fn open_tab(cx: &App) -> Option<Tab> {
    let handle = island(cx)?.read(cx).card?;
    handle.read(cx).ok().filter(|c| !c.away).map(|c| c.tab)
}

fn tabs() -> [Tab; 4] {
    [Tab::Media, Tab::Calendar, Tab::Shelf, Tab::Timer]
}

/// Toggles closed if that tab is already open.
pub fn open(tab: Tab, display: Option<DisplayId>, cx: &mut App) {
    let Some(island) = island(cx) else { return };
    if let Some(handle) = island.read(cx).card {
        let again = handle
            .update(cx, |card, _, cx| {
                if card.tab == tab && !card.opening.leaving() {
                    card.close(cx);
                } else {
                    card.tab = tab;
                    card.come_back(cx);
                }
            })
            .is_ok();
        if again {
            return;
        }
    }
    let displays = cx.displays();
    let Some(display) = display.and_then(|id| displays.iter().find(|d| d.id() == id).cloned()).or_else(|| crate::surface::display_in_use(cx)) else { return };
    let outside = crate::surface::catch_outside_always(display.as_ref(), cx);
    let screen = display.bounds();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size(px(WIDTH), px(HEIGHT))))),
        titlebar: None,
        focus: true,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:island".into(),
            layer: Layer::Overlay,
            anchor: if crate::bar::at_bottom() { Anchor::BOTTOM } else { Anchor::TOP },
            exclusive_zone: Some(gpui::px(-1.)),
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            ..Default::default()
        }),
        ..Default::default()
    };
    let watched = island.clone();
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        window.set_input_region(Some(&[]));
        let me = window.window_handle().downcast::<Card>();
        cx.new(|cx: &mut Context<Card>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.observe(&watched, |_, _, cx| cx.notify()).detach();
            let capture = cx.global::<crate::capture::Shared>().0.clone();
            cx.observe(&capture, |_, _, cx| cx.notify()).detach();
            let state = cx.global::<crate::state::Shared>().0.clone();
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            cx.spawn_in(window, async move |this, cx| {
                let mut n = 0;
                loop {
                    if n % 5 == 0 {
                        let said = cx.background_executor().spawn(async { crate::bounded::text("playerctl", &["position"], Duration::from_secs(2)) }).await;
                        let at = said.trim().parse::<f64>().ok();
                        #[cfg(debug_assertions)]
                        let at = at.or_else(|| crate::look_only().then(super::look::position).flatten());
                        let _ = this.update(cx, |this, _| this.position = at.map(|p| (p, Instant::now())));
                    }
                    if n == 0 {
                        let device = cx.background_executor().spawn(async { super::output_name() }).await;
                        let _ = this.update(cx, |this, _| this.device = device);
                    }
                    n += 1;
                    let go = this.update(cx, |this, cx| {
                        if this.tab == Tab::Media {
                            cx.notify();
                        }
                        !this.away
                    });
                    if !matches!(go, Ok(true)) {
                        break;
                    }
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
            })
            .detach();
            Card {
                focus,
                tab,
                shown_tab: tab,
                tab_since: Instant::now() - Duration::from_secs(1),
                tab_from: 0.,
                h: Sprung::at(tab.height()),
                body_h: Rc::new(Cell::new(0.)),
                opening: motion::Opening::new(motion::Arrival::of(true, cx)),
                away: false,
                opened: Instant::now(),
                frame: None,
                position: None,
                track: Rc::new(Cell::new(Bounds::default())),
                skip: Skip::new(24.),
                vis: [0.; BANDS],
                outside: None,
                device: None,
                region: None,
                wants_ticks: false,
                ticking: false,
                me,
                keys: crate::surface::Keys::default(),
            }
        })
    });
    let opened = opened.ok();
    crate::surface::caught_then(outside, opened.map(|w| w.into()), Some(Rc::new(collapse)), cx);
    if let Some(card) = opened {
        let _ = card.update(cx, |card, _, _| card.outside = outside);
    }
    island.update(cx, |i, cx| {
        i.card = opened;
        cx.notify();
    });
}

pub fn collapse(cx: &mut App) {
    let Some(handle) = island(cx).and_then(|i| i.read(cx).card) else { return };
    let _ = handle.update(cx, |card, _, cx| card.close(cx));
}

fn gone(cx: &mut App) {
    if let Some(island) = island(cx) {
        island.update(cx, |i, cx| {
            i.card = None;
            cx.notify();
        });
    }
}

#[derive(Clone)]
struct Dragged {
    file: PathBuf,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let name = self.file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        div()
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(crate::look::round(shape::CONTROL))
            .bg(rgb(color::island()))
            .text_color(rgb(color::on_island()))
            .text_size(px(text::META))
            .font_family(crate::look::font())
            .child(glyph(if self.file.is_dir() { "folder" } else { "file" }, 14., color::on_island()))
            .child(div().max_w(px(180.)).child(crate::tip::cut(name)))
    }
}

fn picture_like(file: &std::path::Path) -> bool {
    let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg")
}

fn button(id: &'static str, label: &'static str, cx: &gpui::App) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(crate::look::round(shape::ROW))
        .bg(rgb(color::island_raised()))
        .hover(|s| s.bg(rgb(color::island_pressed())))
        .active(|s| s.bg(rgb(color::island_track())))
        .cursor_pointer()
        .text_size(px(text::META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(color::on_island()))
        .role(gpui::Role::Button)
        .aria_label(label)
        .stop(cx)
        .child(label)
}

fn control(id: &'static str, icon: &'static str, what: &'static str, big: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let s = if big { 44. } else { 40. };
    let said = match what { "previous" => "Previous", "next" => "Next", _ if icon == "pause" => "Pause", _ => "Play" };
    div()
        .id(id)
        .size(px(s))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .when(big, |d| d.bg(rgb(color::on_island())).hover(|s| s.bg(rgb(0xffffff))).active(|s| s.opacity(0.85)))
        .when(!big, |d| d.hover(|s| s.bg(rgb(color::island_raised()))).active(|s| s.bg(rgb(color::island_pressed()))))
        .role(gpui::Role::Button)
        .aria_label(said)
        .tip(said)
        .stop(cx)
        .child(glyph(icon, if big { 20. } else { 22. }, if big { color::island() } else { color::on_island() }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, _| super::player(what))
}

impl Card {
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.opening.leaving() {
            return;
        }
        self.opening.leave();
        // So the first step doesn't jump.
        self.frame = None;
        // Let outside clicks through; the catcher returns if reopened.
        crate::surface::step_aside(self.outside, true, cx);
        self.keys_follow(cx);
        cx.notify();
    }

    fn come_back(&mut self, cx: &mut Context<Self>) {
        self.opening.come_back();
        self.frame = None;
        crate::surface::step_aside(self.outside, false, cx);
        self.keys_follow(cx);
        cx.notify();
    }

    /// Deferred: the caller may be running inside this window, which can't be updated until it returns.
    fn keys_follow(&self, cx: &mut Context<Self>) {
        let Some(me) = self.me else { return };
        cx.defer(move |cx| {
            let _ = me.update(cx, |card, window, cx| {
                let leaving = card.opening.leaving() || card.away;
                card.keys.follow(leaving, window, cx);
            });
        });
    }

    /// Hides at once so the drop lands underneath; the surface stays 30 s, since removing it would end the drag.
    fn away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.away = true;
        if let Some(outside) = self.outside.take() {
            let _ = outside.update(cx, |_, window, _| window.remove_window());
        }
        window.set_input_region(Some(&[]));
        self.keys.follow(true, window, cx);
        cx.defer(gone);
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(Duration::from_secs(30)).await;
            let _ = cx.update(|window, _| window.remove_window());
        })
        .detach();
        cx.notify();
    }

    fn along(&mut self, by: i32, cx: &mut Context<Self>) {
        let all = tabs();
        let at = all.iter().position(|t| *t == self.tab).unwrap_or(0) as i32;
        self.tab = all[(at + by).rem_euclid(all.len() as i32) as usize];
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.leaving() || self.away {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.close(cx),
            "left" => self.along(-1, cx),
            "right" => self.along(1, cx),
            // When a button has Tab focus, Space belongs to it.
            "space" if self.tab == Tab::Media && self.focus.is_focused(window) => super::player("play-pause"),
            _ => {
                crate::surface::along(event, window, cx);
            }
        }
    }

    fn scrolled(&mut self, e: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        super::skip::scrolled(self, e, window, cx, |this| &mut this.skip, Self::swiped);
    }

    fn swiped(&mut self, swiped: Swiped, cx: &mut Context<Self>) {
        match swiped {
            Swiped::Skip(on) if self.tab == Tab::Media => super::player(if on { "next" } else { "previous" }),
            Swiped::Skip(on) => self.along(if on { 1 } else { -1 }, cx),
            Swiped::Down => self.close(cx),
            Swiped::Moved | Swiped::Nothing => {}
        }
        self.frame = None;
        cx.notify();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let go = this.update(cx, |this, cx| {
                    if this.wants_ticks {
                        cx.notify();
                        true
                    } else {
                        this.ticking = false;
                        false
                    }
                });
                if !matches!(go, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn now_at(&self, going: bool) -> Option<f64> {
        self.position.map(|(p, at)| if going { p + at.elapsed().as_secs_f64() } else { p })
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.away {
            return div().into_any_element();
        }
        let scale = crate::look::scale();
        let Some(now) = super::now(cx) else { return div().into_any_element() };
        let geometry = super::geometry(cx);
        let reduce = !motion::moves(cx);
        let t = Instant::now();
        let dt = self.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
        self.frame = Some(t);
        let all = tabs();
        let tab = self.tab;
        if tab != self.shown_tab {
            let place = |t: Tab| all.iter().position(|a| *a == t).unwrap_or(0);
            self.tab_from = if place(tab) > place(self.shown_tab) { 1. } else { -1. };
            self.shown_tab = tab;
            self.tab_since = t;
            self.body_h.set(0.);
        }
        let tab_in = if reduce { 1. } else { super::compact::faded(self.tab_since, 0, TAB_IN) };

        let shown = self.opening.step();
        if shown.gone {
            cx.defer(gone);
            window.remove_window();
            return div().into_any_element();
        }
        let open = shown.open;
        let mut moving = shown.moving;
        let body = self.body_h.get();
        self.h.aim(if body > 0. { BAR + 10. + body + BOTTOM } else { tab.height() });
        if reduce {
            self.h.snap();
        }
        moving |= self.h.step(motion::ISLAND, dt);
        self.skip.size = CARD - 2. * SIDE;
        moving |= self.skip.step(dt, !reduce);
        let grown = if self.opening.grows() { open } else { 1. };
        let [x0, top, w, h] = outline(grown, geometry.resting.get(), self.h.now.max(1.), crate::bar::at_bottom());
        // Growing, the card is there at once and its contents when there's room for them.
        let (solid, inked) = if self.opening.grows() { (part(open, 0., 0.2), part(open, INK.0, INK.1)) } else { (open, 1.) };

        super::note_shown(super::shown_open(&now, geometry.resting.get().round() as i32, tab));

        let region = [x0, top, w, h];
        if self.region.is_none_or(|was| was.iter().zip(region).any(|(a, b)| (a - b).abs() > 0.5)) {
            self.region = Some(region);
            window.set_input_region(Some(&[Bounds::new(point(gpui::px(x0 * scale), gpui::px(top * scale)), size(gpui::px(w * scale), gpui::px(h * scale)))]));
        }

        // The visualiser runs only while the Media tab is shown.
        let island = super::shared(cx).map(|i| i.read(cx));
        let playing = island.and_then(|i| i.showing_playing().cloned());
        let going = playing.as_ref().is_some_and(|p| p.going);
        let tint = now.colour.unwrap_or(color::island_muted());
        self.wants_ticks = going && tab == Tab::Media && !self.opening.leaving();
        if self.wants_ticks {
            let (bands, heard) = audio::bands();
            let aim = if heard { bands } else { audio::made_up(self.opened.elapsed().as_secs_f32()) };
            for (v, a) in self.vis.iter_mut().zip(aim) {
                *v += (a - *v) * if a > *v { 0.55 } else { 0.2 };
            }
            self.tick(cx);
        }
        moving |= tab_in < 1.;
        if moving {
            window.request_animation_frame();
        }

        let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
        let mut shadow = crate::look::black_card_shadow();
        if going && now.colour.is_some() {
            shadow.push(BoxShadow { color: rgba((tint << 8) | 0x40).into(), offset: point(gpui::px(0.), px(4.)), blur_radius: px(22.), spread_radius: px(1.), inset: false });
        }

        let mut layers: Vec<AnyElement> = Vec::new();
        let tab_row = div()
            .absolute()
            .top_0()
            .left(px(SIDE - 6.))
            .h(px(BAR + 4.))
            .flex()
            .items_center()
            .gap(px(2.))
            .children(all.iter().map(|t| {
                let t = *t;
                let on = t == tab;
                div()
                    .id(("island-tab", t as usize))
                    .h(px(24.))
                    .w(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(crate::look::round(shape::ROW))
                    .cursor_pointer()
                    .when(on, |d| d.bg(rgb(color::island_raised())))
                    .when(!on, |d| d.hover(|s| s.bg(rgba((color::island_raised() << 8) | 0x99))))
                    .role(gpui::Role::Tab)
                    .aria_label(t.said())
                    .tip(t.said())
                    .stop(cx)
                    .child(glyph(t.icon(), 14., if on { color::on_island() } else { color::island_muted() }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = t;
                        cx.notify();
                    }))
            }));
        layers.push(tab_row.into_any_element());
        layers.push(div().absolute().top_0().left_0().w(px(CARD)).h(px(BAR + 4.)).flex().items_center().justify_center().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::island_muted())).child(tab.said()).into_any_element());
        layers.push(
            div()
                .id("island-settings")
                .absolute()
                .top(px(5.))
                .right(px(SIDE - 6.))
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::look::round(shape::ROW))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(color::island_raised())))
                .active(|s| s.bg(rgb(color::island_pressed())))
                .role(gpui::Role::Button)
                .aria_label("Live Updates Settings")
                .tip("Live Updates Settings")
                .stop(cx)
                .child(glyph("settings", 14., color::island_muted()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| {
                    crate::niri::open_settings("menu-bar");
                    this.close(cx);
                }))
                .into_any_element(),
        );
        let body = match tab {
            Tab::Media => self.media(playing.as_ref(), tint, cx),
            Tab::Calendar => self.calendar(cx),
            Tab::Shelf => self.shelf(cx),
            Tab::Timer => self.timer(cx),
        };
        let measured = self.body_h.clone();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let h = f32::from(bounds.size.height) / crate::look::scale();
                if (measured.get() - h).abs() > 0.5 {
                    measured.set(h);
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        layers.push(div().absolute().top(px(BAR + 10.)).left(px(SIDE + self.skip.aside.now + self.tab_from * TAB_SLIDE * (1. - tab_in))).w(px(CARD - 2. * SIDE)).opacity(tab_in).child(body).child(measure).into_any_element());

        // Anchored top centre at full size, so it grows with the card.
        let inside = div().absolute().top_0().left(px((w - CARD) / 2.)).w(px(CARD)).h(px(self.h.now.max(1.))).opacity(inked).children(layers);
        let card = div()
            .id("island-card")
            .absolute()
            .top(px(top))
            .left(px(x0))
            .w(px(w))
            .h(px(h))
            .opacity(solid)
            .overflow_hidden()
            .rounded(crate::look::round(ROUND.min(h / 2.)))
            .bg(rgb(color::island()))
            // Separates it from a black wallpaper.
            .when(dark, |d| d.border_1().border_color(rgba(0xffffff14)))
            .shadow(shadow)
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::on_island()))
            .font_family(crate::look::font())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(cx.listener(Self::scrolled))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(rgb(color::island_raised())))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                super::keep(paths.paths().to_vec(), cx);
                this.tab = Tab::Shelf;
                cx.notify();
            }))
            .child(inside);

        div().size_full().relative().track_focus(&self.focus).on_key_down(cx.listener(Self::key)).child(card).into_any_element()
    }
}

impl Card {
    fn media(&self, playing: Option<&super::Playing>, tint: u32, cx: &mut Context<Self>) -> AnyElement {
        let quiet = color::island_muted();
        let Some(p) = playing else {
            return div()
                .h(px(170.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(glyph("music", 24., quiet))
                .child(div().font_weight(FontWeight::MEDIUM).child("Not Playing"))
                .child(div().text_size(px(text::META)).text_color(rgb(quiet)).child("Music, videos and podcasts appear here while they play."))
                .into_any_element();
        };
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .pt(px(6.))
            .child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(p.title.clone())))
            .when(!p.artist.is_empty(), |d| d.child(div().text_size(px(text::SECTION)).text_color(rgb(quiet)).child(crate::tip::cut(p.artist.clone()))))
            .when(!p.app.is_empty(), |d| d.child(div().text_size(px(text::CAPTION)).text_color(rgb(color::island_faint())).child(crate::tip::cut(p.app.clone()))));
        let still = [0.12; BANDS];
        let top = div()
            .h(px(ART))
            .flex()
            .gap(px(14.))
            .child(faces::art(p.art.as_ref(), ART, 18.))
            .child(words)
            .child(div().pt(px(8.)).child(faces::visualiser(if p.going { &self.vis } else { &still }, BANDS, 4., 3., 28., tint)));
        let at = self.now_at(p.going);
        let scrub = p.length.map(|length| {
            let at = at.unwrap_or(0.).clamp(0., length);
            let track = self.track.clone();
            let seen = self.track.clone();
            faces::figures(div())
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(text::CAPTION))
                .text_color(rgb(quiet))
                .child(div().w(px(34.)).child(super::clock_of(at as u64)))
                .child(
                    div()
                        .id("island-scrub")
                        .flex_1()
                        .py(px(6.))
                        .cursor_pointer()
                        .role(gpui::Role::Slider)
                        .aria_label("Playback Position")
                        .stop(cx)
                        .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                            let by = match e.keystroke.key.as_str() {
                                "left" => -10.,
                                "right" => 10.,
                                _ => return,
                            };
                            cx.stop_propagation();
                            let going = super::playing(cx).is_some_and(|p| p.going);
                            let to = (this.now_at(going).unwrap_or(0.) + by).clamp(0., length);
                            crate::bounded::go(std::process::Command::new("playerctl").args(["position", &format!("{to:.1}")]));
                            this.position = Some((to, Instant::now()));
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let b = track.get();
                            let w = f32::from(b.size.width);
                            if w <= 0. {
                                return;
                            }
                            let part = ((f32::from(e.position.x) - f32::from(b.origin.x)) / w).clamp(0., 1.) as f64;
                            let to = part * length;
                            crate::bounded::go(std::process::Command::new("playerctl").args(["position", &format!("{to:.1}")]));
                            this.position = Some((to, Instant::now()));
                            cx.notify();
                        }))
                        .child(
                            div()
                                .relative()
                                .h(px(3.))
                                .rounded_full()
                                .bg(rgb(color::island_track()))
                                .child(div().h_full().rounded_full().bg(rgb(color::on_island())).w(relative((at / length).clamp(0., 1.) as f32)))
                                .child(canvas(move |b, _, _| seen.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full()),
                        ),
                )
                .child(div().w(px(38.)).flex().justify_end().child(format!("-{}", super::clock_of((length - at).max(0.) as u64))))
        });
        let device = self.device.clone();
        let controls = div()
            .flex()
            .items_center()
            .child(
                div().flex_1().min_w_0().pr(px(14.)).flex().items_center().gap(px(6.)).text_size(px(text::CAPTION)).text_color(rgb(quiet)).when_some(device, |d, name| d.child(div().flex_none().child(glyph("volume", 13., quiet))).child(div().flex_1().min_w_0().overflow_hidden().child(crate::tip::cut(name)))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.))
                    .child(control("island-previous", "previous", "previous", false, cx))
                    .child(control("island-play", if p.going { "pause" } else { "play" }, "play-pause", true, cx))
                    .child(control("island-next", "next", "next", false, cx)),
            )
            .child(div().flex_1());
        div().flex().flex_col().gap(px(10.)).child(top).children(scrub).child(controls).into_any_element()
    }

    fn calendar(&self, cx: &mut Context<Self>) -> AnyElement {
        let quiet = color::island_muted();
        let tm = crate::system::local_now();
        let weekday = crate::system::strftime(c"%A", &tm).to_uppercase();
        let month = crate::system::strftime(c"%B %Y", &tm);
        let events = island(cx).map(|i| i.read(cx).events.clone()).unwrap_or_default();
        let nowish = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        // Zero-length events count up to 30 min past; at most 3.
        let next: Vec<_> = events.into_iter().filter(|e| e.ends > nowish || e.starts >= nowish - 30 * 60).take(3).collect();
        let list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .child(div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(quiet)).child("Up Next"))
            .when(next.is_empty(), |d| {
                d.child(div().text_color(rgb(quiet)).child("No upcoming events.")).child(
                    div().flex().child(button("island-accounts", "Add Account…", cx).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, _, _, cx| {
                        this.close(cx);
                        crate::niri::open_settings("accounts");
                    }))),
                )
            })
            .children(next.iter().enumerate().map(|(i, e)| {
                let going = !e.all_day && e.starts <= nowish && e.ends > nowish;
                let when = if going { "Now".to_string() } else if e.day == "Today" { e.when.clone() } else { format!("{}, {}", e.day, e.when) };
                let place = e.place.lines().next().unwrap_or("").trim().to_string();
                let when = if place.is_empty() || place.starts_with("https://") { when } else { format!("{when} · {place}") };
                let join = e.link.clone().filter(|_| !e.all_day && e.starts - nowish < 12 * 3600);
                div()
                    .id(("island-event", i))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_none().size(px(8.)).rounded_full().bg(rgb(e.colour.unwrap_or(color::island_muted()))))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::MEDIUM).child(crate::tip::cut(e.what.clone())))
                            .child(div().text_size(px(text::CAPTION)).text_color(rgb(quiet)).child(crate::tip::cut(when))),
                    )
                    .when_some(join, |d, link| {
                        d.child(faces::join_button(["island-card-join-0", "island-card-join-1", "island-card-join-2"][i.min(2)], link, true))
                    })
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(
                        div()
                            .w(px(120.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(text::CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(quiet)).child(weekday))
                            .child(div().display(44.).child(tm.tm_mday.to_string()))
                            .child(div().text_size(px(text::META)).text_color(rgb(quiet)).child(month)),
                    )
                    .child(div().w(px(1.)).h(px(100.)).bg(rgb(color::island_track())))
                    .child(list),
            )
            .child(
                div().flex().justify_end().child(button("island-month", "Open Calendar", cx).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, _, _, cx| {
                    this.close(cx);
                    crate::calendar::toggle(cx, true);
                }))),
            )
            .into_any_element()
    }

    fn shelf(&self, cx: &mut Context<Self>) -> AnyElement {
        let quiet = color::island_muted();
        let kept = island(cx).map(|i| i.read(cx).shelf.clone()).unwrap_or_default();
        if kept.is_empty() {
            return div()
                .h(px(132.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(crate::look::round(shape::MODULE))
                .border_1()
                .border_dashed()
                .border_color(rgb(color::island_track()))
                .child(glyph("inbox", 22., quiet))
                .child(div().font_weight(FontWeight::MEDIUM).child("Drop Files Here"))
                .child(div().text_size(px(text::META)).text_color(rgb(quiet)).child("Files stay on the shelf for a day. Drag them out to use them."))
                .into_any_element();
        }
        let tiles = kept.iter().enumerate().map(|(i, file)| {
            let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let thumb: AnyElement = if picture_like(file) {
                div().size(px(48.)).rounded(crate::look::round(shape::CONTROL)).overflow_hidden().child(img(file.clone()).size_full().rounded(crate::look::round(shape::CONTROL)).object_fit(ObjectFit::Cover)).into_any_element()
            } else {
                div().size(px(48.)).rounded(crate::look::round(shape::CONTROL)).bg(rgb(color::island_raised())).flex().items_center().justify_center().child(glyph(if file.is_dir() { "folder" } else { "file" }, 22., color::on_island())).into_any_element()
            };
            let forget = file.clone();
            div()
                .id(("island-kept", i))
                .group("kept")
                .relative()
                .w(px(78.))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .p(px(6.))
                .rounded(crate::look::round(12.))
                .cursor_grab()
                .hover(|s| s.bg(rgb(color::island_raised())))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_drag(Dragged { file: file.clone() }, |d, _, _, cx| cx.new(|_| d.clone()))
                .external_drag_payload(|d: &Dragged, _, cx| {
                    cx.defer(|cx| {
                        if let Some(handle) = island(cx).and_then(|i| i.read(cx).card) {
                            let _ = handle.update(cx, |card, window, cx| card.away(window, cx));
                        }
                    });
                    Some(ExternalDragPayload::Files(FileDragPaths::new([(d.file.clone(), false)])))
                })
                .child(thumb)
                .child(div().w_full().text_size(px(text::CAPTION)).text_center().child(crate::tip::cut(name)))
                .child(
                    div()
                        .id(("island-forget", i))
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(color::island_track()))
                        .invisible()
                        .group_hover("kept", |s| s.visible())
                        .cursor_pointer()
                        .role(gpui::Role::Button)
                        .aria_label("Remove from Shelf")
                        .tip("Remove from Shelf")
                        .child(glyph("close", 10., color::on_island()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| super::forget(forget.clone(), cx)),
                )
        });
        let count = kept.len();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().id("island-shelf").h(px(100.)).flex().gap(px(6.)).overflow_x_scroll().children(tiles))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(text::META)).text_color(rgb(quiet)).child(format!("{count} {}, kept for a day", if count == 1 { "file" } else { "files" })))
                    .child(div().flex().gap(px(8.)).child(button("island-share", "Share\u{2026}", cx).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(move |this, _, _, cx| {
                        this.close(cx);
                        crate::share_sheet::show(kept.iter().map(|p| p.to_string_lossy().into_owned()).collect(), crate::share_apps::Gets::CopyInDownloads, cx);
                    })))
                    .child(button("island-clear", "Clear", cx).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(|_, _, cx| super::forget_all(cx)))),
            )
            .into_any_element()
    }

    fn timer(&self, cx: &mut Context<Self>) -> AnyElement {
        let quiet = color::island_muted();
        let going = island(cx).and_then(|i| {
            let i = i.read(cx);
            let t = i.timer.as_ref()?;
            Some((i.timer_left()?, t.length, t.paused.is_some()))
        });
        let Some((left, length, paused)) = going else {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(quiet)).child("Start a Timer"))
                .child(div().flex().gap(px(8.)).children(LENGTHS.iter().map(|m| {
                    let m = *m;
                    div()
                        .id(("timer-start", m as usize))
                        .flex_1()
                        .h(px(52.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .rounded(crate::look::round(shape::CONTROL))
                        .bg(rgb(color::island_raised()))
                        .hover(|s| s.bg(rgb(color::island_pressed())))
                        .active(|s| s.bg(rgb(color::island_track())))
                        .cursor_pointer()
                        .role(gpui::Role::Button)
                        .aria_label(format!("Timer for {}", super::length_said(m * 60)))
                        .stop(cx)
                        .child(faces::figures(div()).type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(m.to_string()))
                        .child(div().text_size(px(text::CAPTION)).text_color(rgb(quiet)).child(if m == 1 { "minute" } else { "minutes" }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| super::start_timer(m * 60, cx))
                })))
                .into_any_element();
        };
        let part = (1. - left as f32 / length.max(1) as f32).clamp(0., 1.);
        let said = if paused { "Paused".to_string() } else { format!("Timer for {}", super::length_said(length)) };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .child(faces::figures(div()).display(38.).when(paused, |d| d.text_color(rgb(quiet))).child(super::clock_of(left)))
                    .child(div().pb(px(6.)).text_color(rgb(quiet)).child(said)),
            )
            .child(div().h(px(4.)).rounded_full().bg(rgb(color::island_track())).overflow_hidden().child(div().h_full().rounded_full().bg(rgb(if paused { quiet } else { color::on_island() })).w(relative(part))))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("timer-more", "Add 1 Minute", cx).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(|_, _, cx| super::more_time(60, cx)))
                    .child(button("timer-pause", if paused { "Resume" } else { "Pause" }, cx).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(move |_, _, cx| super::pause_timer(!paused, cx)))
                    .child(button("timer-stop", "Stop", cx).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(|_, _, cx| super::stop_timer(cx))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_grows_out_of_the_island_and_ends_as_the_card() {
        for low in [false, true] {
            let from = outline(0., 210., 232., low);
            assert_eq!((from[2], from[3]), (210., FROM_TALL));
            let to = outline(1., 210., 232., low);
            assert_eq!((to[2], to[3]), (CARD, 232.));
            // Its edge at the bar stays outside the bar all the way, so the clock is never covered.
            for step in 0..=20 {
                let [x, y, w, h] = outline(step as f32 / 20., 210., 232., low);
                let edge = if low { HEIGHT - y - h } else { y };
                assert!(edge >= BAR - 0.01 && edge <= TOP + 0.01, "{low} {step} {edge}");
                assert!((x + w / 2. - WIDTH / 2.).abs() < 0.01);
            }
        }
        // An island not measured yet, or wider than the card.
        assert_eq!(outline(0., 0., 232., false)[2], FROM_TALL);
        assert_eq!(outline(0., 900., 232., false)[2], CARD);
    }

    #[test]
    fn its_contents_come_after_it_and_are_whole_before_it_settles() {
        assert_eq!((part(0.2, 0., 0.2), part(INK.0, INK.0, INK.1), part(0.97, INK.0, INK.1)), (1., 0., 1.));
        // As they start to show, no more than their margin is outside the card.
        assert!((CARD - outline(INK.0, 150., 232., false)[2]) / 2. <= SIDE - 6.);
    }
}
