//! Sound page controls besides the volumes: balance, microphone meter, alert sound.
//! Balance lives in `namios.sound.balance`; the desktop reapplies it on volume change.

use crate::namios::OsPage;
use gpui::prelude::*;
use gpui::{AnyElement, Bounds, Context, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, canvas, div, relative, rgb};
use serde_json::json;

use super::setup;
use crate::look::{Stop, px, text};
use crate::ui::{self, color};
use crate::Shell;

/// -1 (left) to 1 (right).
pub fn balance(g: &Shell) -> f32 {
    g.os.settings.balance_dragged.unwrap_or_else(|| g.user["namios"]["sound"]["balance"].as_f64().map_or(0., |b| b.clamp(-1., 1.) as f32))
}

/// Coalesces to the latest value while dragging.
fn set_balance(value: f32) {
    static TO: std::sync::OnceLock<std::sync::mpsc::Sender<f32>> = std::sync::OnceLock::new();
    let to = TO.get_or_init(|| {
        let (to, from) = std::sync::mpsc::channel::<f32>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = from.recv() {
                for more in from.try_iter() {
                    latest = more;
                }
                crate::sound::want(latest);
                crate::sound::apply(latest);
            }
        });
        to
    });
    let _ = to.send(value);
}

fn at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    let b = ui::percent_in(bounds, x, 0.) as f32 / 50. - 1.;
    if b.abs() < 0.06 { 0. } else { (b * 100.).round() / 100. }
}

/// Centre (0) unsets the key.
fn keep(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(value) = g.os.settings.balance_dragged.take() else { return };
    setup::set_now(g, json!(["namios", "sound", "balance"]), if value == 0. { serde_json::Value::Null } else { json!(value) }, cx);
}

pub fn balance_control(g: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let value = balance(g);
    let shell = cx.entity();
    let where_ = (value + 1.) / 2.;
    let track = div()
        .id("balance")
        .stop(cx)
        .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
            let by = match e.keystroke.key.as_str() {
                "left" | "down" => -0.1,
                "right" | "up" => 0.1,
                _ => return,
            };
            let to = ((balance(this) + by).clamp(-1., 1.) * 10.).round() / 10.;
            this.os.settings.balance_dragged = Some(to);
            set_balance(to);
            keep(this, cx);
            cx.stop_propagation();
        }))
        // (As long as the volume's line over it.)
        .w(px(ui::TRACK_LONG - ui::GLYPH_ROOM))
        .h(px(ui::TRACK))
        .relative()
        .cursor_pointer()
        .touch_drags()
        // A position, not an amount, so no fill.
        .child(ui::slider_line(0., color::accent_fill()).left_0().right_0())
        .child(
            div().absolute().top_0().h_full().left(px(ui::KNOB / 2.)).right(px(ui::KNOB / 2.))
                .child(div().absolute().top_0().left(relative(0.5)).child(ui::level_mark(0.)))
                .child(div().absolute().top_0().left(relative(where_)).child(ui::slider_knob(0.))),
        )
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let down = shell.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && bounds.contains(&e.position) {
                    window.prevent_default();
                    down.update(cx, |g, cx| {
                        let to = at(bounds, e.position.x);
                        g.os.settings.balance_dragged = Some(to);
                        set_balance(to);
                        cx.notify();
                    });
                }
            });
            let moving = shell.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.dragging() && moving.read(cx).os.settings.balance_dragged.is_some() {
                    moving.update(cx, |g, cx| {
                        let to = at(bounds, e.position.x);
                        g.os.settings.balance_dragged = Some(to);
                        set_balance(to);
                        cx.notify();
                    });
                }
            });
            let up = shell.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && up.read(cx).os.settings.balance_dragged.is_some() {
                    up.update(cx, keep);
                }
            });
        }).absolute().size_full());
    let side = |text: &'static str| div().w(px(38.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(text);
    div().flex().items_center().gap(px(10.)).child(side("Left")).child(track).child(side("Right").flex().justify_end()).into_any_element()
}

pub fn level_meter(g: &Shell) -> AnyElement {
    let level = g.os.settings.listening.as_ref().map_or(0., |l| l.now());
    let steps = 16;
    let lit = (level * steps as f32).round() as usize;
    div()
        .flex()
        .gap(px(3.))
        .children((0..steps).map(|i| div().w(px(9.)).h(px(12.)).rounded(crate::look::round(2.)).bg(if i < lit { rgb(if i >= steps - 2 { color::deep() } else { color::accent_fill() }) } else { color::level_track() })))
        .into_any_element()
}

/// Stops by itself once the Sound page is left.
pub fn listen(g: &mut Shell, on: bool, cx: &mut Context<Shell>) {
    if !on {
        g.os.settings.listening = None;
        return;
    }
    if g.os.settings.listening.is_some() {
        return;
    }
    g.os.settings.listening = crate::sound::Listening::start();
    if g.os.settings.listening.is_none() {
        return;
    }
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
            let going = this.update(cx, |g, cx| {
                let here = g.page == crate::Page::Os(OsPage::Settings) && g.os.settings_part == super::preferences::Part::Sound;
                if !here {
                    g.os.settings.listening = None;
                    return false;
                }
                cx.notify();
                g.os.settings.listening.is_some()
            });
            if !going.unwrap_or(false) {
                return;
            }
        }
    })
    .detach();
}

pub fn alert_control(g: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let now = g.user["namios"]["sound"]["alert"].as_str().unwrap_or("message").to_string();
    let choices = crate::sound::ALERTS.iter().map(|(name, label)| (name.to_string(), label.to_string())).collect();
    super::preferences::choice_popup("alert-choice".into(), "Alert sound", choices, &now, |this, name, cx| {
        let file = crate::sound::alert_sound(Some(&name));
        crate::bounded::go(std::process::Command::new("pw-play").arg(file).stderr(std::process::Stdio::null()));
        setup::set_now(this, json!(["namios", "sound", "alert"]), json!(name), cx);
    }, cx)
    .into_any_element()
}
