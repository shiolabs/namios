//! The compact island: its own layer surface over the top centre of the bar, input region on the island only.
//! Width follows a critically damped spring (`motion::ISLAND`), so a change mid-animation retargets;
//! the bar's reserved room follows.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, Context, DisplayId, ExternalPaths, MouseButton, Pixels, PlatformDisplay, ScrollWheelEvent, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, point, rgb, size};

use super::audio::{self, BANDS};
use super::skip::{Skip, Swiped};
use super::{Face, Live, faces};
use crate::look::{color, px, text};
use crate::motion::{self, Sprung};

/// Includes room for the peek popover below.
pub const WIDTH: f32 = 760.;
pub const HEIGHT: f32 = 120.;
pub const BAR: f32 = crate::bar::HEIGHT;
/// Where the bar is in the window: the peek popover is on its other side.
pub fn top() -> f32 {
    if crate::bar::at_bottom() { HEIGHT - BAR } else { 0. }
}
pub const PAD: f32 = 10.;
const REST_PAD: f32 = 8.;
const GAP: f32 = 10.;
const BUBBLE: f32 = 22.;
/// Ms: fade-in delay, fade-in, fade-out.
const IN_AFTER: u64 = 50;
const IN: u64 = 220;
const OUT: u64 = 130;

#[derive(Default)]
struct Measures {
    clock: Rc<Cell<f32>>,
    lead: Rc<Cell<f32>>,
    trail: Rc<Cell<f32>>,
    centre: Rc<Cell<f32>>,
}

pub struct Compact {
    display: DisplayId,
    /// Refreshed each render when the screen can be looked up.
    screen_width: f32,
    w: Sprung,
    bubble: Sprung,
    /// Until then the springs snap.
    ready: bool,
    face: Face,
    key: Option<u8>,
    since: Instant,
    /// The outgoing face, when it started leaving, and its resting width.
    leaving: Option<(Face, Instant, f32)>,
    beside: Option<(Live, Face)>,
    hovered: bool,
    hover_since: Instant,
    skip: Skip,
    measures: Measures,
    frame: Option<Instant>,
    vis: [f32; BANDS],
    began: Instant,
    region: Option<[f32; 4]>,
    wants_ticks: bool,
    ticking: bool,
    heard: bool,
}

pub fn open(display: &dyn PlatformDisplay, cx: &mut App) -> Option<WindowHandle<Compact>> {
    let screen = display.bounds();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size(px(WIDTH), px(HEIGHT))))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:island-top".into(),
            layer: Layer::Top,
            anchor: if crate::bar::at_bottom() { Anchor::BOTTOM } else { Anchor::TOP },
            // -1: ignore the bar's exclusive zone and sit over it.
            exclusive_zone: Some(gpui::px(-1.)),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = display.id();
    let screen_width = crate::screen::of(display).0;
    cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        window.set_input_region(Some(&[]));
        cx.new(|cx| {
            let island = cx.global::<super::Shared>().0.clone();
            cx.observe(&island, |_, _, cx| cx.notify()).detach();
            let state = cx.global::<crate::state::Shared>().0.clone();
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            let settings = cx.global::<crate::settings::Now>().0.clone();
            cx.observe(&settings, |_, _, cx| cx.notify()).detach();
            let extras = cx.global::<crate::extras::Shared>().0.clone();
            cx.observe(&extras, |_, _, cx| cx.notify()).detach();
            let capture = cx.global::<crate::capture::Shared>().0.clone();
            cx.observe(&capture, |_, _, cx| cx.notify()).detach();
            let now = Instant::now();
            Compact {
                display: id,
                screen_width,
                w: Sprung::default(),
                bubble: Sprung::default(),
                ready: false,
                face: Face::Clock,
                key: None,
                since: now - Duration::from_secs(5),
                leaving: None,
                beside: None,
                hovered: false,
                hover_since: now - Duration::from_secs(5),
                skip: Skip::new(-18.),
                measures: Measures::default(),
                frame: None,
                vis: [0.; BANDS],
                began: now,
                region: None,
                wants_ticks: false,
                ticking: false,
                heard: false,
            }
        })
    })
    .ok()
}

/// Stores the parent's width in `into` and requests a frame when it changes.
pub fn measuring(into: Rc<Cell<f32>>) -> impl IntoElement {
    canvas(
        move |bounds: Bounds<Pixels>, window, _| {
            let w = f32::from(bounds.size.width) / crate::look::scale();
            if (into.get() - w).abs() > 0.5 {
                into.set(w);
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn measured(el: AnyElement, into: &Rc<Cell<f32>>) -> AnyElement {
    div().relative().flex().flex_none().items_center().child(el).child(measuring(into.clone())).into_any_element()
}

/// Eased-out, 0 to 1.
pub fn faded(since: Instant, after: u64, length: u64) -> f32 {
    let at = since.elapsed().as_secs_f32();
    let (after, length) = (motion::ms(after).as_secs_f32(), motion::ms(length).as_secs_f32().max(1e-3));
    motion::ease_out()(((at - after) / length).clamp(0., 1.))
}

struct Parts {
    clock: bool,
    lead: Option<AnyElement>,
    trail: Option<AnyElement>,
    centre: Option<AnyElement>,
    peek: Option<AnyElement>,
}

fn parts_of(face: &Face, vis: &[f32; BANDS], privacy: Option<bool>) -> Parts {
    let live = !matches!(face, Face::Clock);
    if face.around() {
        let (lead, trail) = faces::sides(face, vis);
        // Camera green, microphone orange.
        let dot = privacy.map(|camera| div().size(px(6.)).flex_none().rounded_full().bg(rgb(if camera { color::good() } else { color::listening() })));
        let trail = match (trail, dot) {
            (Some(t), Some(d)) => Some(div().flex().flex_none().items_center().gap(px(8.)).child(t).child(d).into_any_element()),
            (t, d) => t.or(d.map(|d| d.into_any_element())),
        };
        Parts { clock: true, lead, trail, centre: None, peek: if live { faces::peek(face) } else { None } }
    } else {
        Parts { clock: false, lead: None, trail: None, centre: faces::centre(face), peek: None }
    }
}

impl Compact {
    /// Every 33 ms while the visualiser needs it; other motion uses animation frames.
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

    fn scrolled(&mut self, e: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        super::skip::scrolled(self, e, window, cx, |this| &mut this.skip, Self::swiped);
    }

    fn swiped(&mut self, swiped: Swiped, cx: &mut Context<Self>) {
        match swiped {
            Swiped::Skip(on) => super::swipe(on, cx),
            Swiped::Down => super::expand(None, Some(self.display), cx),
            Swiped::Moved | Swiped::Nothing => {}
        }
        self.frame = None;
        cx.notify();
    }
}

impl Render for Compact {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = crate::look::scale();
        let _clear = crate::bar::drawing(crate::bar::drawn_on(self.display));
        let Some(now) = super::now(cx) else { return div().into_any_element() };
        let geometry = super::geometry(cx);
        let island = cx.global::<super::Shared>().0.clone();
        let card = super::card::open_tab(cx);
        let clock = super::clock(cx);
        let capture = cx.global::<crate::state::Shared>().0.read(cx).capture.clone();
        let privacy = capture.any().then(|| !capture.camera.is_empty());
        let reduce = !motion::moves(cx);
        let t = Instant::now();
        let dt = self.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
        self.frame = Some(t);

        let face = now.face.clone();
        let key = face.key();
        if self.key != Some(key) {
            if self.key.is_some() && self.ready {
                self.leaving = Some((self.face.clone(), t, super::geometry(cx).resting.get()));
                self.since = t;
            }
            self.key = Some(key);
            // Until the new face is measured, keep the target width rather than the old face's.
            for m in [&self.measures.lead, &self.measures.trail, &self.measures.centre] {
                m.set(0.);
            }
        }
        self.face = face.clone();
        if self.leaving.as_ref().is_some_and(|(_, at, _)| at.elapsed() > motion::ms(OUT + 20)) {
            self.leaving = None;
        }
        if let Some(b) = now.beside.clone() {
            self.beside = Some(b);
        }

        // Fast attack, slow release.
        let playing = matches!(face, Face::Playing { going: true, .. });
        if playing {
            let (bands, heard) = audio::bands();
            self.heard = heard;
            let aim = if heard { bands } else { audio::made_up(self.began.elapsed().as_secs_f32()) };
            for (v, a) in self.vis.iter_mut().zip(aim) {
                *v += (a - *v) * if a > *v { 0.55 } else { 0.2 };
            }
        }
        self.wants_ticks = playing;
        if playing {
            self.tick(cx);
        }

        let m = &self.measures;
        let live = !matches!(face, Face::Clock);
        let parts = parts_of(&face, &self.vis, privacy);
        let wing = if parts.lead.is_some() || parts.trail.is_some() { m.lead.get().max(m.trail.get()) } else { 0. };
        // gpui keeps the last pointer position after it leaves.
        let hovered = self.hovered && window.is_window_hovered();
        #[cfg(debug_assertions)]
        let hovered = super::look::hover().unwrap_or(hovered);
        let hovered = hovered && card.is_none();
        let peeking = hovered && parts.peek.is_some();
        let around = |pad: f32| m.clock.get() + if wing > 0. { 2. * (wing + GAP) } else { 0. } + 2. * pad;
        let resting = if !live {
            around(REST_PAD)
        } else if face.around() {
            around(PAD)
        } else {
            m.centre.get() + 2. * PAD + 4.
        };
        let known = m.clock.get() > 0.
            && if face.around() { (parts.lead.is_none() || m.lead.get() > 0.) && (parts.trail.is_none() || m.trail.get() > 0.) } else { m.centre.get() > 0. };
        let resting = if known { resting } else { geometry.resting.get().max(resting) };
        self.w.aim(resting);
        self.bubble.aim(if now.beside.is_some() { 1. } else { 0. });
        if !self.ready || reduce {
            self.w.snap();
            self.bubble.snap();
            self.ready = known;
        }
        let mut moving = false;
        moving |= self.w.step(motion::ISLAND, dt);
        moving |= self.bubble.step(motion::ISLAND, dt);
        let w = self.w.now.max(0.);
        self.skip.size = w.max(1.);
        moving |= self.skip.step(dt, motion::moves(cx));
        let aside = self.skip.aside.now;
        geometry.resting.set(resting);
        if known && (geometry.room.get() - resting).abs() > 0.5 {
            geometry.room.set(resting);
            let island = island.clone();
            cx.defer(move |cx| island.update(cx, |_, cx| cx.notify()));
        }
        let dot = match privacy {
            Some(true) => " dot=camera",
            Some(false) => " dot=microphone",
            None => "",
        };
        let width = if known { resting.round() as i32 } else { 0 };
        super::note_shown(match card {
            Some(tab) => super::shown_open(&now, width, tab),
            None => format!(
                "face={} second={} width={width}{dot}{}{}{}",
                face.word(),
                now.beside.as_ref().map_or("none", |(_, f)| f.word()),
                if matches!(&face, Face::Soon { link: Some(_), .. }) { " join" } else { "" },
                if peeking { " peek" } else { "" },
                if !playing { "" } else if self.heard { " vis=heard" } else { " vis=made" }
            ),
        });

        let coming = faded(self.since, IN_AFTER, IN);
        let going = self.leaving.as_ref().map_or(0., |(_, at, _)| 1. - faded(*at, 0, OUT));
        let peek_in = if peeking { faded(self.hover_since, 300, 160) } else { 0. };
        let rise = if reduce { 0. } else { 3. };
        moving |= coming < 1. || self.leaving.is_some() || (peeking && peek_in < 1.);
        if moving {
            window.request_animation_frame();
        }

        let x0 = (WIDTH - w) / 2.;

        let bubble_size = BUBBLE * self.bubble.now.clamp(0., 1.);
        let (low, top) = (crate::bar::at_bottom(), top());
        let region = [x0, top, w + if bubble_size > 1. { 6. + bubble_size } else { 0. }, BAR];
        if self.region.is_none_or(|was| was.iter().zip(region).any(|(a, b)| (a - b).abs() > 0.5)) {
            self.region = Some(region);
            let b = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(gpui::px(x * scale), gpui::px(y * scale)), size(gpui::px(w * scale), gpui::px(h * scale)));
            window.set_input_region(Some(&[b(x0, top, w, BAR), b(x0 + w + 6., top + (BAR - BUBBLE) / 2., bubble_size, bubble_size)]));
        }

        // Each part in a full-width box so the island doesn't squeeze it.
        let old = self.leaving.as_ref().map(|(f, _, _)| parts_of(f, &self.vis, privacy));
        let old_rest = self.leaving.as_ref().map_or(resting, |(_, _, r)| *r);
        let clock_o = match (parts.clock, old.as_ref().map(|o| o.clock)) {
            (true, Some(false)) => coming,
            (true, _) => 1.,
            (false, Some(true)) => going,
            (false, _) => 0.,
        };
        let lift = |o: f32| px(if reduce { 0. } else { 3. * (1. - o) });
        let wide = || div().absolute().top_0().w(px(WIDTH)).h(px(BAR)).flex().items_center();
        // Side elements sit at their final position: the widening edge uncovers them instead of sliding them.
        let lead = |el: AnyElement, o: f32, rest: f32| wide().left(px(PAD + (w - rest) / 2.)).opacity(o).top(lift(o)).child(el);
        let trail = |el: AnyElement, o: f32, rest: f32| wide().right(px(PAD + (w - rest) / 2.)).justify_end().opacity(o).top(lift(o)).child(el);
        let middle = |el: AnyElement, o: f32| div().absolute().top(lift(o)).left(px((w - WIDTH) / 2.)).w(px(WIDTH)).h(px(BAR)).flex().items_center().justify_center().opacity(o).child(el);
        let mut layers: Vec<AnyElement> = Vec::new();
        layers.push(middle(measured(faces::clock_view(&clock, color::text()).into_any_element(), &m.clock), clock_o).into_any_element());
        let new_o = if old.is_some() { coming } else { 1. };
        if let Some(el) = parts.lead {
            layers.push(lead(measured(el, &m.lead), new_o, resting).into_any_element());
        } else {
            m.lead.set(0.);
        }
        if let Some(el) = parts.trail {
            layers.push(trail(measured(el, &m.trail), new_o, resting).into_any_element());
        } else {
            m.trail.set(0.);
        }
        if let Some(el) = parts.centre {
            layers.push(middle(measured(el, &m.centre), new_o).into_any_element());
        }
        if let Some(old) = old {
            layers.extend(old.lead.map(|el| lead(el, going, old_rest).into_any_element()));
            layers.extend(old.trail.map(|el| trail(el, going, old_rest).into_any_element()));
            layers.extend(old.centre.map(|el| middle(el, going).into_any_element()));
        }

        // After the pointer rests 300 ms.
        let peek = parts.peek.filter(|_| peeking && peek_in > 0.01).map(|el| {
            div()
                .absolute()
                .top(px(if low { top - 32. + rise * (1. - peek_in) } else { BAR + 4. - rise * (1. - peek_in) }))
                .left_0()
                .w(px(WIDTH))
                .flex()
                .justify_center()
                .opacity(peek_in)
                .child(
                    div()
                        .h(px(28.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(crate::look::round(crate::look::shape::ROW))
                        .border_1()
                        .border_color(rgb(color::line()))
                        .bg(rgb(color::panel()))
                        .shadow(crate::look::lifted_shadow())
                        .font_family(crate::look::font())
                        .child(el),
                )
        });

        let first = now.first;
        // With fractional scale or a change since opening, an island menu would be misplaced otherwise.
        if let Some((width, _)) = crate::screen::of_id(self.display, cx) {
            self.screen_width = width;
        }
        let screen_left = (self.screen_width - WIDTH * scale) / 2.;
        let display = self.display;
        let lit = hovered || card.is_some();
        let body = div()
            .id("island")
            .absolute()
            .top(px(top))
            .left(px(x0))
            .w(px(w))
            .h(px(BAR))
            .overflow_hidden()
            .cursor_pointer()
            .role(gpui::Role::Button)
            .aria_label(faces::said_of(&face))
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .when(lit, |d| d.child(div().absolute().top(px((BAR - 24.) / 2.)).left_0().w_full().h(px(24.)).rounded(crate::look::round(crate::look::shape::ROW)).bg(crate::bar::lit())))
            .child(div().absolute().top_0().left(px(aside)).w(px(w)).h(px(BAR)).children(layers))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.hovered != *hovered {
                    this.hovered = *hovered;
                    this.hover_since = Instant::now();
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                cx.stop_propagation();
                super::pressed(first, screen_left + f32::from(e.position.x), Some(display), cx);
            })
            .on_mouse_down(MouseButton::Right, |e, window, cx| {
                cx.stop_propagation();
                super::menu(e.position, window, cx);
            })
            .on_scroll_wheel(cx.listener(Self::scrolled))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(crate::bar::lit()))
            .on_drop(|paths: &ExternalPaths, _, cx| super::keep(paths.paths().to_vec(), cx));

        let bubble = (bubble_size > 0.5).then(|| {
            let kind = now.beside.as_ref().or(self.beside.as_ref()).map(|(k, _)| *k);
            let inside = now.beside.as_ref().or(self.beside.as_ref()).map(|(_, f)| faces::bubble_inside(f, bubble_size / BUBBLE));
            div()
                .id("island-bubble")
                .absolute()
                .top(px(top + (BAR - bubble_size) / 2.))
                .left(px(x0 + w + 6.))
                .size(px(bubble_size))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .overflow_hidden()
                .bg(crate::bar::lit())
                .opacity(self.bubble.now.clamp(0., 1.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(color::line())))
                .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                    cx.stop_propagation();
                    super::pressed(kind, screen_left + f32::from(e.position.x), Some(display), cx);
                })
                .children(inside)
        });
        if now.beside.is_none() && self.bubble.settled() {
            self.beside = None;
        }

        div().size_full().relative().child(body).children(bubble).children(peek).into_any_element()
    }
}
