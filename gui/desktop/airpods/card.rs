//! The AirPods card: a black panel at the bottom of the screen with drawings of buds and case,
//! battery rings, and Connect or noise control.
//! Takes keyboard focus only once clicked; closes itself after `STAYS` unless the pointer was on it.

use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, Bounds, BoxShadow, Context, ElementId, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, point, rgb, rgba, size};

use super::{AirPods, Pairing};
use crate::icons::glyph;
use crate::look::{Stop, color, px, text};
use crate::motion::{self, Sprung};
use crate::pods::{Buds, Charge, Noise, Shape};
use crate::pods_art::{self as drawn, Ink, Part};
use crate::tip::Tip;

/// Includes room for the shadow.
const WIDTH: f32 = 470.;
const HEIGHT: f32 = 436.;
const CARD_W: f32 = 390.;
const CARD_H: f32 = 356.;
const BELOW: f32 = 28.;
const ROUND: f32 = 36.;
const RISE: f32 = 36.;
const FROM_WIDE: f32 = 0.94;
const RING: f32 = 40.;
const BUD: f32 = 88.;
const CASE_WIDE: f32 = 70.;
const CASE_TALL: f32 = 82.;
const HEADPHONES: f32 = 88.;
const STAYS: Duration = Duration::from_secs(12);

struct Opened(Option<WindowHandle<Card>>);
impl Global for Opened {}

fn opened(cx: &App) -> Option<WindowHandle<Card>> {
    cx.try_global::<Opened>().and_then(|o| o.0)
}

pub struct Card {
    focus: FocusHandle,
    /// `None` for unpaired AirPods nearby.
    address: Option<String>,
    opening: motion::Opening,
    fill: Sprung,
    frame: Option<Instant>,
    opened: Instant,
    touched: bool,
    /// Cleared on connect or after 20 s.
    connecting: Option<Instant>,
    region: Option<[f32; 4]>,
}

/// `None` for unpaired AirPods nearby; switches an open card to `address`.
pub fn open(address: Option<String>, cx: &mut App) {
    if let Some(handle) = opened(cx) {
        let again = handle
            .update(cx, |card, _, cx| {
                if address.is_some() {
                    card.address = address.clone();
                }
                if card.opening.leaving() {
                    card.opening.come_back();
                    card.frame = None;
                }
                cx.notify();
            })
            .is_ok();
        if again {
            return;
        }
    }
    let Some(pods) = super::shared(cx) else { return };
    let Some(display) = crate::surface::display_in_use(cx) else { return };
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
            namespace: "nami-desktop:airpods".into(),
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM,
            exclusive_zone: Some(gpui::px(-1.)),
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        ..Default::default()
    };
    let handle = cx
        .open_window(options, |window, cx| {
            crate::surface::follow_theme(window, cx);
            window.set_input_region(Some(&[]));
            cx.new(|cx: &mut Context<Card>| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                cx.observe(&pods, |_, _, cx| cx.notify()).detach();
                cx.spawn_in(window, async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        let go = this.update(cx, |card, cx| {
                            if !card.opening.leaving() && card.done_by_itself(cx) {
                                card.put_away(cx);
                            }
                            cx.notify();
                            !card.opening.leaving()
                        });
                        if !matches!(go, Ok(true)) {
                            break;
                        }
                    }
                })
                .detach();
                let mut fill = Sprung::at(0.);
                fill.aim(1.);
                Card { focus, address, opening: motion::Opening::new(motion::Arrival::of(true, cx)), fill, frame: None, opened: Instant::now(), touched: false, connecting: None, region: None }
            })
        })
        .ok();
    cx.set_global(Opened(handle));
}

pub fn close(cx: &mut App) {
    if let Some(handle) = opened(cx) {
        let _ = handle.update(cx, |card, _, cx| card.close(cx));
    }
}

pub fn paired(address: String, cx: &mut App) {
    if let Some(handle) = opened(cx) {
        let _ = handle.update(cx, |card, _, cx| {
            card.address = Some(address);
            card.opened = Instant::now();
            cx.notify();
        });
    }
}

/// Gaps filled from nearby advertisements.
struct Shown {
    name: String,
    model: crate::pods::Model,
    paired: bool,
    connected: bool,
    left: Option<Charge>,
    right: Option<Charge>,
    case: Option<Charge>,
    single: Option<Charge>,
    noise: Option<Noise>,
    pairing: Pairing,
}

fn shown(p: &AirPods, address: Option<&str>) -> Shown {
    let pods = address.and_then(|a| p.all.iter().find(|p| p.address == a));
    let near = p.nearby().filter(|n| pods.is_none_or(|pods| pods.model == n.ad.model || pods.model == 0));
    let model = crate::pods::model(pods.map(|p| p.model).filter(|m| *m != 0).or(near.map(|n| n.ad.model)).unwrap_or(0));
    let from_ad = |of: fn(&super::ads::Ad) -> Option<Charge>| near.and_then(|n| of(&n.ad));
    Shown {
        name: pods.map_or_else(|| model.name.to_string(), |p| p.name.clone()),
        model,
        paired: pods.is_some(),
        connected: pods.is_some_and(|p| p.connected),
        left: pods.and_then(|p| p.left).or(from_ad(|a| a.left)),
        right: pods.and_then(|p| p.right).or(from_ad(|a| a.right)),
        case: pods.and_then(|p| p.case).or(from_ad(|a| a.case)),
        single: pods.and_then(|p| p.single),
        noise: pods.and_then(|p| p.noise),
        pairing: p.pairing.clone(),
    }
}

impl Card {
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.opening.leaving() {
            return;
        }
        self.opening.leave();
        self.frame = None;
        cx.notify();
    }

    fn put_away(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
    }

    /// Never while pairing or after the pointer touched the card.
    fn done_by_itself(&self, cx: &App) -> bool {
        let Some(p) = super::shared(cx) else { return true };
        let p = p.read(cx);
        let now = shown(p, self.address.as_deref());
        if now.pairing == Pairing::Looking || self.touched {
            return false;
        }
        let quiet = p.nearby().is_none();
        (now.connected && self.opened.elapsed() > STAYS) || (!now.connected && quiet && self.opened.elapsed() > STAYS)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.put_away(cx),
            _ => {
                crate::surface::along(event, window, cx);
            }
        }
    }

    fn press(&mut self, cx: &mut Context<Self>) {
        let Some(p) = super::shared(cx) else { return };
        let now = shown(p.read(cx), self.address.as_deref());
        self.touched = true;
        match (&self.address, now.connected) {
            (_, true) => self.put_away(cx),
            (Some(address), false) => {
                self.connecting = Some(Instant::now());
                super::connect(address, cx);
            }
            (None, false) => cx.defer(super::pair),
        }
        cx.notify();
    }

    fn actions(&self, now: &Shown, cx: &mut Context<Self>) -> gpui::Div {
        let modes = crate::pods::noise_of(&now.model, now.noise);
        let segments = (!modes.is_empty()).then(|| {
            div().flex().flex_none().p(px(3.)).gap(px(2.)).rounded_full().bg(rgb(color::island_raised())).children(modes.iter().map(|mode| {
                let (mode, on) = (*mode, now.noise == Some(*mode));
                div()
                    .id(ElementId::Name(format!("airpods-noise-{}", mode.word()).into()))
                    .w(px(46.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(on, |d| d.bg(rgb(color::on_island())))
                    .when(!on, |d| d.cursor_pointer().hover(|s| s.bg(rgb(color::island_pressed()))).active(|s| s.opacity(0.75)))
                    .role(gpui::Role::RadioButton)
                    .aria_label(mode.said())
                    .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                    .tip(mode.said())
                    .stop(cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.touched = true;
                        if let Some(address) = this.address.clone() {
                            super::set_noise(&address, mode, cx);
                        }
                        cx.notify();
                    }))
                    .child(glyph(mode.icon(), 17., if on { color::island() } else { color::on_island() }))
            }))
        });
        let settings = div()
            .id("airpods-settings")
            .h(px(40.))
            .px(px(18.))
            .flex()
            .flex_none()
            .items_center()
            .rounded_full()
            .bg(rgb(color::island_raised()))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(|s| s.bg(rgb(color::island_pressed())))
            .active(|s| s.opacity(0.75))
            .role(gpui::Role::Button)
            .aria_label("Settings")
            .stop(cx)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.touched = true;
                crate::niri::open_settings("bluetooth");
                this.put_away(cx);
            }))
            .child("Settings…");
        div().h(px(44.)).w_full().flex().items_center().gap(px(10.)).children(segments).child(div().flex_1()).child(settings)
    }
}

fn part(picture: gpui::Div, charge: Option<Charge>, name: &str, along: f32) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .child(div().h(px(BUD)).flex().items_end().justify_center().child(picture))
        .child(div().mt(px(14.)).child(drawn::ring(charge, RING, along, Ink::black())))
        .child(div().mt(px(6.)).text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::MEDIUM).text_color(rgb(color::on_island())).child(charge.map_or("–".to_string(), |c| format!("{}%", c.percent))))
        .when(!name.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::island_muted())).child(name.to_string())))
}

/// One bud while both match; the case only once its battery is known.
fn pictures(now: &Shown, along: f32) -> gpui::Div {
    let row = div().flex().items_start().justify_center();
    if now.model.shape == Shape::OverEar {
        return row.child(part(drawn::headphones(HEADPHONES, color::on_island()), now.single.or(now.left).or(now.right), "", along));
    }
    let lit = now.case.filter(|c| c.charging).map(|_| color::island_good());
    let case_tall = if drawn::look(&now.model) == drawn::Look::Stem { CASE_TALL } else { CASE_WIDE };
    let case = now.case.map(|c| part(drawn::picture(&now.model, Part::Case, case_tall, color::on_island(), lit), Some(c), "", along));
    let buds: Vec<gpui::Div> = match crate::pods::buds(now.left, now.right) {
        Buds::Together(c) => vec![part(drawn::bud(true, &now.model, BUD, color::on_island()), Some(c), "", along)],
        Buds::Apart { left, right } => {
            let neither = left.is_none() && right.is_none();
            [(true, left, "Left"), (false, right, "Right")].into_iter().filter(|(_, c, _)| c.is_some() || neither).map(|(is_left, c, name)| part(drawn::bud(is_left, &now.model, BUD, color::on_island()), c, name, along)).collect()
        }
    };
    let gap = if buds.len() + usize::from(case.is_some()) <= 2 { 52. } else { 26. };
    row.gap(px(gap)).children(buds).children(case)
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = crate::look::scale();
        let Some(pods) = super::shared(cx) else { return div().into_any_element() };
        let now = shown(pods.read(cx), self.address.as_deref());
        let t = Instant::now();
        let dt = self.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
        self.frame = Some(t);
        let shown_now = self.opening.step();
        if shown_now.gone {
            cx.defer(|cx| cx.set_global(Opened(None)));
            window.remove_window();
            return div().into_any_element();
        }
        let open = shown_now.open;
        let mut moving = shown_now.moving;
        if !motion::moves(cx) {
            self.fill.snap();
        }
        moving |= self.fill.step(motion::GLIDE, dt);
        if moving {
            window.request_animation_frame();
        }
        if now.connected {
            self.connecting = None;
        }
        if self.connecting.is_some_and(|at| at.elapsed() > Duration::from_secs(20)) {
            self.connecting = None;
        }

        let grows = self.opening.grows();
        let w = CARD_W * if grows { FROM_WIDE + (1. - FROM_WIDE) * open } else { 1. };
        let rise = if grows { (1. - open) * RISE } else { 0. };
        let x0 = (WIDTH - w) / 2.;
        let y0 = HEIGHT - BELOW - CARD_H + rise;
        let region = [x0, y0, w, CARD_H];
        if self.region.is_none_or(|was| was.iter().zip(region).any(|(a, b)| (a - b).abs() > 0.5)) {
            self.region = Some(region);
            window.set_input_region(Some(&[Bounds::new(point(gpui::px(x0 * scale), gpui::px(y0 * scale)), size(gpui::px(w * scale), gpui::px(CARD_H * scale)))]));
        }

        let quiet = color::island_muted();
        let status = match &now.pairing {
            Pairing::Looking if !now.paired => Some("Hold the button on the back of the case until the light flashes white."),
            Pairing::Failed(_) if !now.paired => Some("Pairing failed. Hold the button on the back of the case, then try again."),
            _ if now.connected => None,
            _ if self.connecting.is_some() => Some("Connecting…"),
            _ if now.paired => Some("Not Connected"),
            _ => Some("Not Paired"),
        };
        let busy = (now.pairing == Pairing::Looking && !now.paired) || self.connecting.is_some();
        let bottom = if now.connected {
            self.actions(&now, cx)
        } else {
            let label = match (&now.pairing, now.paired) {
                (Pairing::Failed(_), false) => "Try Again",
                _ if busy => "Connecting…",
                _ => "Connect",
            };
            div().w_full().child(
                div()
                    .id("airpods-button")
                    .h(px(46.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(rgb(color::on_island()))
                    .text_color(rgb(color::island()))
                    .when(!busy, |d| d.cursor_pointer().hover(|s| s.opacity(0.88)).active(|s| s.opacity(0.75)))
                    .when(busy, |d| d.opacity(0.6))
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .stop(cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !busy {
                            this.press(cx);
                        }
                    }))
                    .child(label),
            )
        };
        let close = div()
            .id("airpods-close")
            .absolute()
            .top(px(18.))
            .right(px(18.))
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(color::island_raised()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(color::island_pressed())))
            .role(gpui::Role::Button)
            .aria_label("Close")
            .stop(cx)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.touched = true;
                this.put_away(cx);
            }))
            .child(glyph("close", 15., quiet));
        let inside = div()
            .absolute()
            .top_0()
            .left(px((w - CARD_W) / 2.))
            .w(px(CARD_W))
            .h(px(CARD_H))
            .px(px(24.))
            .pt(px(24.))
            .pb(px(22.))
            .flex()
            .flex_col()
            .items_center()
            .child(div().max_w(px(CARD_W - 110.)).text_size(px(22.)).font_family(crate::look::headings()).font_weight(FontWeight::BOLD).child(crate::tip::cut(now.name.clone())))
            .child(div().mt(px(4.)).h(px(34.)).text_size(px(text::META)).text_color(rgb(quiet)).text_center().children(status))
            .child(div().flex_1().flex().items_center().justify_center().child(pictures(&now, self.fill.now)))
            .child(bottom);
        let card = div()
            .id("airpods-card")
            .absolute()
            .top(px(y0))
            .left(px(x0))
            .w(px(w))
            .h(px(CARD_H))
            .opacity(open)
            .overflow_hidden()
            .rounded(crate::look::round(ROUND))
            .bg(rgb(color::island()))
            .when(color::DARK.load(std::sync::atomic::Ordering::Relaxed), |d| d.border_1().border_color(rgba(0xffffff14)))
            .shadow(vec![BoxShadow { color: rgba(0x00000059).into(), offset: point(gpui::px(0.), px(12.)), blur_radius: px(32.), spread_radius: px(0.), inset: false }])
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::on_island()))
            .font_family(crate::look::font())
            .role(gpui::Role::Dialog)
            .aria_label(now.name.clone())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    this.touched = true;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(inside)
            .child(close);
        div().size_full().relative().track_focus(&self.focus).on_key_down(cx.listener(Self::key)).child(card).into_any_element()
    }
}

