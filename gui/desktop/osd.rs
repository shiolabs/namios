//! On-screen level for the volume, brightness and keyboard-backlight keys: in the island when
//! the bar is visible, else a pill at the bottom. Presses are queued and applied in order off
//! the UI thread: a held key repeats faster than wpctl answers.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{AnimationExt, AnyElement, App, Bounds, Context, FontWeight, Global, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, relative, rgb, size};
use crate::look::px;

use crate::icons::glyph;
use crate::levels;
use crate::look::color;
use crate::{bounded, surface};

const WIDTH: f32 = 264.;
const HEIGHT: f32 = 54.;
/// Room for the shadow; takes no pointer input.
const MARGIN: f32 = crate::look::POPUP_SHADOW_REACH;
const UP: f32 = 72.;
const SETTLE: f32 = 4.;
const SHOWN_FOR: Duration = Duration::from_millis(1500);
/// For a `show` preview (screenshots).
const HELD_FOR: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Sound,
    Brightness,
    Keyboard,
}

/// When `muted`, the fill is dimmed at the level unmuting restores.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub kind: Kind,
    pub icon: &'static str,
    pub name: String,
    pub percent: u32,
    pub muted: bool,
}

impl Shown {
    /// How much of its track is filled, 0 to 1.
    pub fn along(&self) -> f32 {
        crate::sound::along(self.percent, if self.kind == Kind::Sound { crate::sound::most() } else { 100 }) / 100.
    }

    pub fn said(&self) -> String {
        let what = match self.kind {
            Kind::Sound => "Volume",
            Kind::Brightness => "Brightness",
            Kind::Keyboard => "Keyboard brightness",
        };
        if self.muted { format!("{what} muted, {}", self.name) } else { format!("{what} {}%, {}", self.percent, self.name) }
    }
}

pub struct Level {
    shown: Shown,
    leaving: bool,
}

#[derive(Default)]
struct Open {
    window: Option<WindowHandle<Level>>,
    until: Option<Instant>,
}
impl Global for Open {}

fn show(shown: Shown, lasts: Duration, cx: &mut App) {
    let until = Instant::now() + lasts;
    cx.default_global::<Open>().until = Some(until);
    let window = cx.global::<Open>().window;
    let reused = window.is_some_and(|w| {
        w.update(cx, |level, _, cx| {
            if level.shown != shown || level.leaving {
                level.shown = shown.clone();
                level.leaving = false;
                cx.notify();
            }
        })
        .is_ok()
    });
    if !reused {
        let Some(display) = surface::display_in_use(cx) else { return };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(display.bounds().origin, size(px(WIDTH + 2. * MARGIN), px(HEIGHT + 2. * MARGIN))))),
            titlebar: None,
            focus: false,
            show: true,
            is_movable: false,
            display_id: Some(display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("nami-desktop".into()),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "nami-desktop:level".into(),
                layer: Layer::Overlay,
                anchor: Anchor::BOTTOM,
                margin: Some((px(0.), px(0.), px(UP - MARGIN), px(0.))),
                keyboard_interactivity: KeyboardInteractivity::None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = cx
            .open_window(options, |window, cx| {
                surface::follow_theme(window, cx);
                cx.new(|_| Level { shown, leaving: false })
            })
            .ok();
        cx.default_global::<Open>().window = opened;
    }
    // Each press starts a timer, but only the latest `until` acts.
    cx.spawn(async move |cx| {
        cx.background_executor().timer(lasts + Duration::from_millis(50)).await;
        let over = |cx: &mut App| cx.default_global::<Open>().until.is_some_and(|u| u <= Instant::now());
        let fading = cx.update(|cx| {
            let window = cx.default_global::<Open>().window.filter(|_| over(cx))?;
            if cx.reduce_motion() {
                cx.default_global::<Open>().window = None;
                let _ = window.update(cx, |_, window, _| window.remove_window());
                return None;
            }
            window
                .update(cx, |level, _, cx| {
                    level.leaving = true;
                    cx.notify();
                })
                .ok()
        });
        if fading.is_none() {
            return;
        }
        cx.background_executor().timer(crate::motion::ms(crate::motion::GONE_AFTER)).await;
        let _ = cx.update(|cx| {
            if over(cx) {
                if let Some(window) = cx.default_global::<Open>().window.take() {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
            }
        });
    })
    .detach();
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    Step { kind: Kind, up: bool, steps: u32 },
    Toggle(Kind),
    /// From `nami desktop volume`; shown without a pop.
    SetSound { percent: Option<u32>, muted: Option<bool> },
    Preview(Kind, u32, bool),
}

struct Pending {
    presses: Vec<Press>,
    going: bool,
}
static PENDING: Mutex<Pending> = Mutex::new(Pending { presses: Vec::new(), going: false });

/// `sound|brightness|keyboard up|down|...`; trailing `fine` is a quarter step; `show` only displays.
pub fn press(what: &str, cx: &mut App) {
    let words: Vec<&str> = what.split_whitespace().collect();
    let steps = if words.get(2) == Some(&"fine") { levels::FINE } else { levels::STEPS };
    let kind_of = |w: &str| match w {
        "sound" => Some(Kind::Sound),
        "brightness" => Some(Kind::Brightness),
        "keyboard" => Some(Kind::Keyboard),
        _ => None,
    };
    let press = match words.as_slice() {
        ["show", kind, percent, rest @ ..] => match (kind_of(kind), percent.parse::<u32>()) {
            (Some(kind), Ok(p)) => Press::Preview(kind, p.min(if kind == Kind::Sound { crate::sound::most() } else { 100 }), rest.first() == Some(&"muted")),
            _ => return,
        },
        [kind, how, ..] => match (kind_of(kind), *how) {
            (Some(kind), "up") => Press::Step { kind, up: true, steps },
            (Some(kind), "down") => Press::Step { kind, up: false, steps },
            (Some(Kind::Sound), "mute") | (Some(Kind::Keyboard), "toggle") => Press::Toggle(kind_of(kind).unwrap_or(Kind::Sound)),
            _ => return,
        },
        _ => return,
    };
    queue(press, cx);
}

pub fn sound_set(percent: Option<u32>, muted: Option<bool>, cx: &mut App) {
    queue(Press::SetSound { percent, muted }, cx);
}

fn queue(press: Press, cx: &mut App) {
    let start = {
        let Ok(mut pending) = PENDING.lock() else { return };
        pending.presses.push(press);
        !std::mem::replace(&mut pending.going, true)
    };
    if start {
        cx.spawn(async move |cx| {
            loop {
                let presses = {
                    let Ok(mut pending) = PENDING.lock() else { return };
                    if pending.presses.is_empty() {
                        pending.going = false;
                        return;
                    }
                    std::mem::take(&mut pending.presses)
                };
                let island = cx.update(|cx| crate::island::takes_levels(cx));
                let done = cx.background_executor().spawn(async move { apply(&presses, island) }).await;
                let _ = cx.update(|cx| shown(done, island, cx));
            }
        })
        .detach();
    }
}

struct Done {
    shown: Option<Shown>,
    pop: bool,
    full: bool,
    pods: Option<[u8; 6]>,
    held: bool,
}

/// Blocking. Returns what to show for the last press.
fn apply(presses: &[Press], island: bool) -> Done {
    let mut done = Done { shown: None, pop: false, full: false, pods: None, held: false };
    let mut sound: Option<(f32, bool)> = None;
    let mut sound_from: Option<(f32, bool)> = None;
    let mut popped = false;
    for press in presses {
        match *press {
            Press::Step { kind: Kind::Sound, up, steps } => {
                let Some((level, muted)) = sound.or_else(sound_now) else { continue };
                sound_from.get_or_insert((level, muted));
                // Above the most (set elsewhere), up leaves the level unchanged.
                let most = crate::sound::most() as f32 / 100.;
                let to = if up && level > most { level } else { levels::step_to(level, up, steps, most) };
                sound = Some((to, muted && !up));
                popped = true;
            }
            Press::Toggle(Kind::Sound) => {
                let Some((level, muted)) = sound.or_else(sound_now) else { continue };
                sound_from.get_or_insert((level, muted));
                sound = Some((level, !muted));
            }
            Press::SetSound { percent, muted } => {
                let Some((level, was)) = sound.or_else(sound_now) else { continue };
                sound_from.get_or_insert((level, was));
                let level = percent.map_or(level, |p| p.min(crate::sound::most()) as f32 / 100.);
                sound = Some((level, muted.unwrap_or(if percent.is_some() { false } else { was })));
                popped = false;
            }
            Press::Step { kind: Kind::Brightness, up, steps } => {
                done.shown = crate::controls::step_brightness(up, steps).map(|(name, percent)| Shown { kind: Kind::Brightness, icon: levels::sun_glyph(percent), name, percent, muted: false });
            }
            Press::Step { kind: Kind::Keyboard, up, steps } => done.shown = keyboard(Some((up, steps))),
            Press::Toggle(_) => done.shown = keyboard(None),
            Press::Preview(kind, percent, muted) => {
                let icon = match kind {
                    Kind::Sound => levels::sound_glyph(percent, muted),
                    Kind::Brightness => levels::sun_glyph(percent),
                    Kind::Keyboard => levels::keyboard_glyph(percent),
                };
                let name = match kind {
                    Kind::Sound => crate::sound::default_output_name().unwrap_or_else(|| "Sound".into()),
                    Kind::Brightness => crate::screen_light::read(&crate::niri::screens()).first().map_or_else(|| "Display".into(), |l| l.name.clone()),
                    Kind::Keyboard => "Keyboard".into(),
                };
                done.shown = Some(Shown { kind, icon, name, percent, muted });
                done.held = true;
            }
        }
    }
    if let (Some((level, muted)), Some((was, was_muted))) = (sound, sound_from) {
        let wpctl = |args: &[&str]| bounded::text("wpctl", args, Duration::from_secs(2));
        if (level - was).abs() > 1e-4 {
            wpctl(&["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{level:.4}")]);
        }
        if muted != was_muted {
            wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", if muted { "1" } else { "0" }]);
        }
        crate::sound::keep();
        crate::system::sound_changed();
        let percent = (level.max(0.) * 100.).round() as u32;
        let name = crate::sound::default_output_name().unwrap_or_else(|| "Sound".into());
        done.shown = Some(Shown { kind: Kind::Sound, icon: levels::sound_glyph(percent, muted), name, percent, muted });
        done.pop = popped && !muted;
        if crate::system::PODS_CONNECTED.load(Ordering::Relaxed) {
            let said = bounded::text("wpctl", &["inspect", "@DEFAULT_AUDIO_SINK@"], Duration::from_secs(2));
            done.pods = crate::pods::bluez_address_in(&said).and_then(|a| crate::system::address_bytes(&a));
        }
    }
    done.full = island && crate::niri::full_screen_now();
    done
}

/// None when wpctl doesn't answer within 2 s, so the key never steps from 0.
fn sound_now() -> Option<(f32, bool)> {
    let line = bounded::text("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], Duration::from_secs(2));
    let level = line.split_whitespace().nth(1).and_then(|v| v.parse::<f32>().ok())?;
    Some((level, line.contains("[MUTED]")))
}

/// `None` toggles. brightnessctl goes through logind; the sysfs file is root-only.
fn keyboard(step: Option<(bool, u32)>) -> Option<Shown> {
    static BEFORE: AtomicU32 = AtomicU32::new(0);
    let (name, now, max) = keyboard_light()?;
    let to = match step {
        Some((up, steps)) => levels::keyboard_step(now, max, up, steps),
        None if now > 0 => {
            BEFORE.store(now, Ordering::Relaxed);
            0
        }
        None => match BEFORE.load(Ordering::Relaxed) {
            0 => levels::keyboard_step(0, max, true, levels::STEPS).max(max / 2),
            b => b.min(max),
        },
    };
    if to != now {
        bounded::text("brightnessctl", &["-q", "-d", &name, "set", &to.to_string()], Duration::from_secs(2));
    }
    let percent = crate::screen_light::percent_of(to, max);
    Some(Shown { kind: Kind::Keyboard, icon: levels::keyboard_glyph(percent), name: "Keyboard".into(), percent, muted: false })
}

fn keyboard_light() -> Option<(String, u32, u32)> {
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok()?.trim().parse::<u32>().ok();
    let mut found: Vec<_> = std::fs::read_dir("/sys/class/leds").ok()?.flatten().filter(|e| e.file_name().to_string_lossy().contains("kbd_backlight")).collect();
    found.sort_by_key(|e| e.file_name());
    found.into_iter().find_map(|e| {
        let max = read(&e.path().join("max_brightness")).filter(|m| *m > 0)?;
        Some((e.file_name().to_string_lossy().into_owned(), read(&e.path().join("brightness"))?, max))
    })
}

/// Pops at most every 90 ms while a key repeats.
static LAST_POP: Mutex<Option<Instant>> = Mutex::new(None);

fn shown(done: Done, island: bool, cx: &mut App) {
    let Some(mut shown) = done.shown else { return };
    if done.pop {
        let due = LAST_POP.lock().map(|mut last| {
            let due = last.is_none_or(|l| l.elapsed() >= Duration::from_millis(90));
            if due {
                *last = Some(Instant::now());
            }
            due
        });
        if due.unwrap_or(true) {
            crate::sounds::play_unmuted(crate::sounds::Effect::Volume, cx);
        }
    }
    if shown.kind == Kind::Sound && !shown.muted {
        if let Some(pods) = crate::airpods::glyph_on(done.pods, cx) {
            shown.icon = pods;
        }
    }
    let lasts = if done.held { HELD_FOR } else { SHOWN_FOR };
    if crate::component_screen::drawn_by(|s| s.level, cx).is_some() {
        note(&shown, "component");
        return tell(&shown, lasts, cx);
    }
    note(&shown, if island && !done.full { "island" } else { "bottom" });
    if island && !done.full {
        crate::island::level(shown, lasts + Duration::from_millis(100), cx);
    } else {
        show(shown, lasts, cx);
    }
}

/// For the component that draws it, until `lasts` after the last press.
fn tell(shown: &Shown, lasts: Duration, cx: &mut App) {
    let kind = match shown.kind {
        Kind::Sound => "volume",
        Kind::Brightness => "brightness",
        Kind::Keyboard => "keyboard",
    };
    // (A component has no picture of the earphones in use.)
    let symbol = if crate::component_tree::ICONS.contains(&shown.icon) { shown.icon } else { "headphones" };
    let now = serde_json::json!({ "kind": kind, "name": shown.name, "percent": shown.percent, "muted": shown.muted, "symbol": symbol });
    crate::component_desktop::set("level.now", now.to_string());
    cx.default_global::<Open>().until = Some(Instant::now() + lasts);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(lasts + Duration::from_millis(50)).await;
        let _ = cx.update(|cx| {
            if cx.default_global::<Open>().until.is_some_and(|u| u <= Instant::now()) {
                crate::component_desktop::set("level.now", String::new());
            }
        });
    })
    .detach();
}

/// For tests/vm-quick.sh: `$XDG_RUNTIME_DIR/nami-desktop-level`.
fn note(shown: &Shown, place: &str) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let said = format!("icon={} percent={} muted={} in={} name={}\n", shown.icon, shown.percent, if shown.muted { "yes" } else { "no" }, place, shown.name);
    let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-level"), said);
}

/// A track's colours.
#[derive(Clone, Copy, PartialEq)]
pub enum On {
    /// The accent, or grey for brightness.
    Panel,
    /// The menu bar's text colour: there's no panel between the level and the wallpaper.
    Bar,
}

/// One segment per step, `level` 0..1, spring-animated.
pub fn track(id: &'static str, level: f32, muted: bool, kind: Kind, on: On, height: f32, gap: f32) -> AnyElement {
    let sound = kind == Kind::Sound;
    let fill = match on {
        On::Bar => color::text(),
        On::Panel if sound => color::accent_fill(),
        On::Panel => color::level_fill(),
    };
    let empty: gpui::Hsla = if on == On::Bar { gpui::rgba((fill << 8) | 0x38).into() } else { color::level_track().into() };
    let fill = if muted { gpui::rgba((fill << 8) | if on == On::Bar { 0x80 } else { 0x4d }) } else { rgb(fill) };
    // One for each press of the key.
    let steps = (if sound { levels::STEPS * crate::sound::most() / 100 } else { levels::STEPS }) as usize;
    div()
        .flex_1()
        .h(px(height))
        .flex()
        .gap(px(gap))
        .with_spring(id, crate::motion::spring(crate::motion::BRIEF).to(level.clamp(0., 1.)), move |el, v| {
            el.children((0..steps).map(|i| {
                let part = (v * steps as f32 - i as f32).clamp(0., 1.);
                let segment = div().flex_1().h_full().overflow_hidden().bg(empty);
                let segment = match i {
                    0 => segment.rounded_l(crate::look::round(height / 2.)).rounded_r(crate::look::round(0.5)),
                    i if i == steps - 1 => segment.rounded_r(crate::look::round(height / 2.)).rounded_l(crate::look::round(0.5)),
                    _ => segment.rounded(crate::look::round(0.5)),
                };
                segment.child(div().h_full().w(relative(part)).bg(fill))
            }))
        })
        .into_any_element()
}

impl Render for Level {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let level = self.shown.along();
        // Solid, the surface takes no pointer input at all.
        if !surface::glass(cx) {
            window.set_input_region(Some(&[]));
        }
        let pill = surface::panel_round("level", HEIGHT / 2., cx)
            .shadow(crate::look::material(crate::look::Depth::Chip))
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .gap(px(14.))
            .pl(px(20.))
            .pr(px(24.))
            .child(glyph(self.shown.icon, 20., color::text()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().h(px(17.)).line_height(px(17.)).text_size(px(crate::look::text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::text())).truncate().child(self.shown.name.clone()))
                    .child(div().flex().child(track("level-fill", level, self.shown.muted, self.shown.kind, On::Panel, 6., 1.))),
            );
        // A press during fade-out reverses it with its current velocity.
        let settle = if crate::motion::reduced() { 0. } else { SETTLE };
        let shown = if self.leaving { 0f32 } else { 1f32 };
        div()
            .size_full()
            .relative()
            .p(px(MARGIN))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child(pill)
            .with_spring("level-shown", crate::motion::spring(crate::motion::BRIEF).to(shown).from(0f32), move |el, t| el.opacity(t.clamp(0., 1.)).top(px(settle * (1. - t))))
    }
}
