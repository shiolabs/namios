//! Displays' per-screen brightness: backlight via brightnessctl, monitors via DDC/CI
//! (ddcutil, i2c group). Detection and setting live in `screen_light`.

use gpui::prelude::*;
use gpui::{AnyElement, Bounds, Context, DispatchPhase, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, canvas, div, rgb};

use super::displays::Screen;
use crate::Shell;
use crate::look::{Stop, px, text};
use crate::screen_light::{self, Output};
use crate::ui::color;

pub use crate::screen_light::{Level, Way};

fn outputs(screens: &[Screen]) -> Vec<Output> {
    screens.iter().map(|s| Output { name: s.name.clone(), about: s.about.clone(), on: s.on }).collect()
}

/// Backlight read live; monitors as last seen, re-probed in the background if screens changed.
pub fn read(screens: &[Screen]) -> Vec<Level> {
    screen_light::read(&outputs(screens))
}

/// Re-probes monitors next time; their own buttons may have changed them.
pub fn forget() {
    screen_light::forget();
}

/// During fast drags only the latest level per screen is set.
fn set(level: Level) {
    screen_light::set(level);
}

/// `nami-gui --brightness [screen percent]`, for tests.
pub fn command(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("--brightness") {
        return false;
    }
    let screens = outputs(&super::displays::read());
    screen_light::look(&screens);
    if let (Some(screen), Some(percent)) = (args.get(1), args.get(2).and_then(|p| p.parse::<u32>().ok())) {
        if let Some(mut level) = screen_light::read(&screens).into_iter().find(|l| l.screen == *screen) {
            level.percent = percent.min(100);
            screen_light::apply(&level);
        }
    }
    let levels = screen_light::read(&screens);
    if levels.is_empty() {
        println!("none");
    }
    for l in levels {
        let way = match l.way {
            Way::Backlight => "backlight".to_string(),
            Way::Monitor { bus, .. } => format!("monitor {bus}"),
        };
        println!("{} {} {way}", l.screen, l.percent);
    }
    true
}

fn slide(g: &mut Shell, screen: &str, percent: u32, cx: &mut Context<Shell>) {
    g.os.settings.slid = Some(std::time::Instant::now());
    let Some(level) = g.os.settings.live.brightness.iter_mut().find(|l| l.screen == screen) else { return };
    let floor = if level.way == Way::Backlight { 1 } else { 0 };
    level.percent = percent.clamp(floor, 100);
    set(level.clone());
    cx.notify();
}

fn at(bounds: Bounds<Pixels>, x: Pixels) -> u32 {
    crate::ui::percent_in(bounds, x, crate::ui::GLYPH_ROOM)
}

/// Shared with Control Center.
pub fn control(level: &Level, cx: &mut Context<Shell>) -> AnyElement {
    let percent = level.percent.min(100);
    let shell = cx.entity();
    let sliding = format!("brightness-{}", level.screen);
    let (keyed, hooked) = (level.screen.clone(), level.screen.clone());
    let bar = crate::ui::level(ElementId::Name(sliding.clone().into()), percent as f32, crate::ui::GLYPH_ROOM)
        .role(gpui::Role::Slider)
        .aria_label("Brightness")
        .aria_numeric_value(f64::from(percent))
        .stop(cx)
        .on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, _, cx| {
            let by = match e.keystroke.key.as_str() {
                "left" | "down" => -5,
                "right" | "up" => 5,
                _ => return,
            };
            let now = this.os.settings.live.brightness.iter().find(|l| l.screen == keyed).map_or(0, |l| l.percent as i32);
            slide(this, &keyed, (now + by).clamp(0, 100) as u32, cx);
            cx.stop_propagation();
        }))
        .child(crate::look::placed("brightness"))
        .child(crate::ui::level_glyph("sun"))
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let (down, screen, held) = (shell.clone(), hooked.clone(), sliding.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && bounds.contains(&e.position) {
                    window.prevent_default();
                    down.update(cx, |g, cx| {
                        g.os.settings.sliding = Some(held.clone());
                        slide(g, &screen, at(bounds, e.position.x), cx);
                    });
                }
            });
            let (moving, screen, held) = (shell.clone(), hooked.clone(), sliding.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.dragging() && moving.read(cx).os.settings.sliding.as_deref() == Some(held.as_str()) {
                    moving.update(cx, |g, cx| slide(g, &screen, at(bounds, e.position.x), cx));
                }
            });
            let (up, held) = (shell.clone(), sliding.clone());
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && up.read(cx).os.settings.sliding.as_deref() == Some(held.as_str()) {
                    up.update(cx, |g, _| g.os.settings.sliding = None);
                }
            });
        }).absolute().size_full());
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(bar)
        .child(div().w(px(38.)).flex().justify_end().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(format!("{percent}%")))
        .into_any_element()
}
