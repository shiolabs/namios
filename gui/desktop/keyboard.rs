//! The on-screen keyboard: at the bottom of the screen, and of the lock screen, in tablet mode.
//!
//! niri types each key as a keyboard's (`type-key`), so the layout in use, Super's shortcuts and the
//! password field have it the same way. Its letters are the layout's (`keys_board`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, Bounds, Context, Entity, Global, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Role, TouchEvent, TouchId, TouchPhase, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, rgb, size};

use crate::keys_board::{self as board, Cap, Face, Mod, Said};
use crate::look::{color, px};
use crate::surface;

/// Key widths across.
const WIDE: f32 = 15.5;
const ROWS: f32 = 5.;
const GAP: f32 = 6.;
const EDGE: f32 = 8.;
const TALLEST: f32 = 56.;
const WIDEST: f32 = 1180.;
/// The key that puts it away: none of evdev's.
const AWAY: u32 = 1000;
const CAPS: u32 = 58;
const REPEATS_AFTER: Duration = Duration::from_millis(450);
const REPEATS: Duration = Duration::from_millis(45);
const TWICE: Duration = Duration::from_millis(350);

/// Rows of it, in key widths: Escape and Delete among the letters' rows, no F keys.
fn caps(iso: bool) -> Vec<Cap> {
    let mut caps = Vec::new();
    let mut row = |y: f32, keys: Vec<(u32, f32)>| {
        let mut x = 0.;
        for (code, w) in keys {
            caps.push(Cap { code, x, y, w, h: 1. });
            x += w;
        }
    };
    let along = |from: u32, to: u32| (from..=to).map(|c| (c, 1.));
    row(0., [(1, 1.), (41, 1.)].into_iter().chain(along(2, 13)).chain([(14, 1.5)]).collect());
    row(1., [(15, 1.5)].into_iter().chain(along(16, 27)).chain(if iso { vec![(111, 2.)] } else { vec![(43, 1.), (111, 1.)] }).collect());
    row(2., [(CAPS, 1.75)].into_iter().chain(along(30, 40)).chain(if iso { vec![(43, 1.), (28, 1.75)] } else { vec![(28, 2.75)] }).collect());
    row(3., if iso { vec![(42, 1.25), (86, 1.)] } else { vec![(42, 2.25)] }.into_iter().chain(along(44, 53)).chain([(54, 1.25), (103, 1.), (AWAY, 1.)]).collect());
    row(4., vec![(29, 1.25), (125, 1.25), (56, 1.25), (57, 7.5), (100, 1.25), (105, 1.), (108, 1.), (106, 1.)]);
    caps
}

fn holds(code: u32) -> bool {
    matches!(code, 42 | 54 | 29 | 125 | 56 | 100)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Finger {
    Touch(TouchId),
    Mouse,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// For the next key.
    Once,
    Locked,
}

/// What's down, and what the next key goes with. A modifier pressed holds for one key, twice until
/// it's pressed again, and with a finger on it for as long as that's there.
#[derive(Default)]
struct Keys {
    fingers: HashMap<Finger, u32>,
    mods: HashMap<u32, Held>,
    /// Modifiers with a finger on them that a key has gone with.
    used: Vec<u32>,
    pressed: Option<(u32, Instant)>,
    caps: bool,
}

impl Keys {
    /// Both Shifts are one.
    fn one(code: u32) -> u32 {
        if code == 54 { 42 } else { code }
    }

    fn shift(&self) -> bool {
        self.mods.contains_key(&42)
    }

    /// The key to type, and what with. `letter`: Caps Lock is for those alone.
    fn down(&mut self, finger: Finger, code: u32, letter: bool, now: Instant) -> Option<(u32, Vec<u32>)> {
        self.fingers.insert(finger, code);
        let last = self.pressed.replace((code, now));
        if code == CAPS {
            self.caps = !self.caps;
            return None;
        }
        if holds(code) {
            let code = Keys::one(code);
            self.used.retain(|c| *c != code);
            let twice = last.is_some_and(|(c, at)| Keys::one(c) == code && now.duration_since(at) < TWICE);
            match self.mods.get(&code) {
                None => self.mods.insert(code, Held::Once),
                Some(Held::Once) if twice => self.mods.insert(code, Held::Locked),
                Some(_) => self.mods.remove(&code),
            };
            return None;
        }
        let with = self.with(letter);
        let under: Vec<u32> = self.fingers.values().filter(|c| holds(**c)).map(|c| Keys::one(*c)).collect();
        self.mods.retain(|c, h| *h == Held::Locked || under.contains(c));
        self.used.extend(under);
        Some((code, with))
    }

    fn with(&self, letter: bool) -> Vec<u32> {
        let mut with: Vec<u32> = self.mods.keys().copied().collect();
        if letter && self.caps {
            // (Shift with it is the small letter.)
            if self.shift() { with.retain(|c| *c != 42) } else { with.push(42) }
        }
        with.sort_unstable();
        with
    }

    fn up(&mut self, finger: Finger) {
        let Some(code) = self.fingers.remove(&finger).map(Keys::one) else { return };
        if self.used.contains(&code) {
            self.used.retain(|c| *c != code);
            self.mods.remove(&code);
        }
    }
}

fn is_letter(code: u32, said: &[Said]) -> bool {
    said.iter().find(|s| s.code == code).map_or(matches!(code, 16..=25 | 30..=38 | 44..=50), |s| s.text.chars().next().is_some_and(char::is_alphabetic))
}

/// What the key types now.
fn legend(face: &Face, code: u32, said: &[Said], shift: bool, caps: bool) -> String {
    let letter = is_letter(code, said);
    let types = said.iter().find(|s| s.code == code).map_or_else(|| face.label.to_lowercase(), |s| s.text.clone());
    if letter {
        return if shift != caps { types.to_uppercase() } else { types };
    }
    if shift && !face.shifted[0].trim().is_empty() { face.shifted[0].clone() } else { face.label.clone() }
}

fn keymap() -> (String, Vec<Said>) {
    #[cfg(target_os = "linux")]
    return gpui_linux::keyboard_keys().map(|(name, keys)| (name, keys.into_iter().map(|k| Said { code: k.code, name: k.name, text: k.text, shifted: k.shifted }).collect())).unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    Default::default()
}

/// Whether the computer is held as a tablet: namios-screens notes it for as long.
pub fn tablet() -> bool {
    std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| std::path::Path::new(&dir).join("nami-screens/tablet").exists())
}

/// Whether there's a use for it: Control Center's Keyboard is there then.
pub fn there() -> bool {
    tablet() || touchscreen()
}

fn touchscreen() -> bool {
    let Ok(devices) = std::fs::read_dir("/run/udev/data") else { return false };
    devices.flatten().filter(|d| d.file_name().to_string_lossy().starts_with("c13:")).any(|d| std::fs::read_to_string(d.path()).is_ok_and(|said| said.lines().any(|l| l == "E:ID_INPUT_TOUCHSCREEN=1")))
}

pub struct Keyboard {
    keys: Keys,
    places: Rc<RefCell<Vec<(u32, Bounds<Pixels>)>>>,
    away: Rc<dyn Fn(&mut App)>,
}

impl Keyboard {
    pub fn new(away: impl Fn(&mut App) + 'static) -> Keyboard {
        Keyboard { keys: Keys::default(), places: Rc::default(), away: Rc::new(away) }
    }

    /// Its keys' height and its own, on a screen this wide.
    pub fn heights(wide: f32) -> (f32, f32) {
        let key = ((wide.min(WIDEST) - 2. * EDGE) / WIDE * 0.92).clamp(34., TALLEST);
        (key, key * ROWS + 2. * EDGE)
    }

    fn down(&mut self, finger: Finger, at: gpui::Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(code) = self.places.borrow().iter().find(|(_, b)| b.contains(&at)).map(|(c, _)| *c) else { return false };
        if code == AWAY {
            self.keys = Keys::default();
            (self.away.clone())(cx);
            return true;
        }
        let letter = is_letter(code, &keymap().1);
        if let Some((code, with)) = self.keys.down(finger, code, letter, Instant::now()) {
            crate::niri::type_key(code, &with);
            self.repeat(finger, code, with, cx);
        }
        cx.notify();
        true
    }

    /// While the finger's on it.
    fn repeat(&self, finger: Finger, code: u32, with: Vec<u32>, cx: &mut Context<Self>) {
        let Some((_, at)) = self.keys.pressed else { return };
        cx.spawn(async move |this, cx| {
            let mut wait = REPEATS_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                wait = REPEATS;
                let still = this.read_with(cx, |k, _| k.keys.fingers.get(&finger) == Some(&code) && k.keys.pressed == Some((code, at)));
                if !still.unwrap_or(false) {
                    return;
                }
                crate::niri::type_key(code, &with);
            }
        })
        .detach();
    }

    fn up(&mut self, finger: Finger, cx: &mut Context<Self>) {
        self.keys.up(finger);
        cx.notify();
    }
}

impl Render for Keyboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = f32::from(window.viewport_size().width) / crate::look::scale();
        let (high, all) = Keyboard::heights(wide);
        let unit = (wide.min(WIDEST) - 2. * EDGE) / WIDE;
        let (layout, said) = keymap();
        let (shift, caps_on) = (self.keys.shift(), self.keys.caps);
        self.places.borrow_mut().clear();
        let keys = caps(board::iso(&layout)).into_iter().filter_map(|cap| {
            let face = if cap.code == AWAY { None } else { Some(board::face(cap.code, &said)?) };
            let down = self.keys.fingers.values().any(|c| *c == cap.code);
            let held = self.keys.mods.get(&Keys::one(cap.code)).copied();
            let lit = held.is_some() || (cap.code == CAPS && caps_on);
            let modifier = face.as_ref().is_none_or(|f| f.modifier.is_some() || f.label.chars().count() > 1);
            let name = match (&face, cap.code) {
                (None, _) => "Hide Keyboard".to_string(),
                (_, 57) => "Space".to_string(),
                (Some(f), code) => legend(f, code, &said, shift, caps_on),
            };
            let places = self.places.clone();
            let code = cap.code;
            Some(
                div()
                    .absolute()
                    .left(px(EDGE + cap.x * unit + GAP / 2.))
                    .top(px(EDGE + cap.y * high + GAP / 2.))
                    .w(px(cap.w * unit - GAP))
                    .h(px(high - GAP))
                    .id(("key", code as usize))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .rounded(gpui::px(crate::look::corner(8.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(if modifier { 13. } else { 20. }))
                    .map(|d| match (lit, down) {
                        (true, _) => d.bg(rgb(color::fill())).text_color(rgb(color::on_text())),
                        (_, true) => d.bg(rgb(color::line())),
                        _ if modifier => d.bg(rgb(color::soft())),
                        _ => d.bg(rgb(color::tile())),
                    })
                    .border_1()
                    .border_color(rgb(color::line()))
                    .when(held == Some(Held::Locked), |d| d.underline())
                    .map(|d| if face.is_none() { d.child(crate::icons::glyph("chevron-down", 20., color::text())) } else if code == 57 { d } else { d.child(name) })
                    // (Where a finger that lands is told by.)
                    .child(canvas(move |bounds, _, _| places.borrow_mut().push((code, bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()),
            )
        });
        let keys: Vec<_> = keys.collect();
        let me = cx.entity();
        let heard = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let touched = me.clone();
                window.on_mouse_event(move |e: &TouchEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble {
                        return;
                    }
                    let finger = Finger::Touch(e.id);
                    let taken = touched.update(cx, |k, cx| match e.phase {
                        TouchPhase::Started => k.down(finger, e.position, cx),
                        _ if !k.keys.fingers.contains_key(&finger) => false,
                        TouchPhase::Moved => true,
                        _ => {
                            k.up(finger, cx);
                            true
                        }
                    });
                    if taken {
                        window.prevent_default();
                    }
                });
                let let_go = me.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, _, _, cx| {
                    if e.button == MouseButton::Left {
                        let_go.update(cx, |k, cx| if k.keys.fingers.contains_key(&Finger::Mouse) { k.up(Finger::Mouse, cx) });
                    }
                });
            },
        );
        div().w_full().flex().justify_center().text_color(rgb(color::text())).font_family(crate::look::font()).child(
            div()
                .relative()
                .w(px(wide.min(WIDEST)))
                .h(px(all))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    // (A field over it, the lock screen's, keeps the keys.)
                    window.prevent_default();
                    cx.stop_propagation();
                    this.down(Finger::Mouse, e.position, cx);
                }))
                .children(keys)
                .child(heard.absolute().top_0().left_0().size_full()),
        )
    }
}

/// The one within the login and lock screens, which no other window is over: there in tablet mode,
/// and from the first touch.
pub struct Pad {
    keyboard: Entity<Keyboard>,
    said: Rc<Cell<Option<bool>>>,
}

impl Pad {
    pub fn new(cx: &mut App) -> Pad {
        let said = Rc::new(Cell::new(None));
        let away = said.clone();
        let keyboard = cx.new(|_| {
            Keyboard::new(move |cx| {
                away.set(Some(false));
                cx.refresh_windows();
            })
        });
        Pad { keyboard, said }
    }

    /// How much of the screen it takes, in `look::px`.
    pub fn high(&self, window: &Window) -> f32 {
        if !self.said.get().unwrap_or_else(tablet) {
            return 0.;
        }
        Keyboard::heights(f32::from(window.viewport_size().width) / crate::look::scale()).1
    }

    /// To draw before everything else: what takes a finger itself is asked first.
    pub fn heard(&self) -> impl IntoElement {
        let said = self.said.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &TouchEvent, phase, window, _| {
                    if phase == gpui::DispatchPhase::Bubble && e.phase == TouchPhase::Started && !window.default_prevented() && said.get() != Some(true) {
                        said.set(Some(true));
                        window.refresh();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    pub fn drawn(&self, opacity: f32) -> impl IntoElement {
        div().opacity(opacity).absolute().bottom_0().left_0().right_0().bg(rgb(color::controls_ground())).child(self.keyboard.clone())
    }
}

/// Its own window, at the bottom, with the others clear of it.
struct Shelf {
    keyboard: Entity<Keyboard>,
    asked: Option<f32>,
}

impl Render for Shelf {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The screen turned: as wide as it is now.
        if let Some(wide) = window.display(cx).map(|d| f32::from(d.bounds().size.width)) {
            if self.asked != Some(wide) {
                self.asked = Some(wide);
                let high = Keyboard::heights(wide / crate::look::scale()).1;
                window.resize(size(gpui::px(wide), px(high)));
                window.set_exclusive_zone(px(high));
            }
        }
        div().size_full().bg(rgb(color::controls_ground())).border_t_1().border_color(rgb(color::line())).child(self.keyboard.clone())
    }
}

#[derive(Default)]
struct Open(Option<WindowHandle<Shelf>>);
impl Global for Open {}

static SHOWN: AtomicBool = AtomicBool::new(false);

pub fn shown() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

/// How high it is on a screen this wide.
pub fn high(wide: Pixels) -> Pixels {
    px(Keyboard::heights(f32::from(wide) / crate::look::scale()).1)
}

/// In tablet mode it comes with a text field and goes with it.
#[derive(Default)]
struct Follows {
    #[cfg(target_os = "linux")]
    listening: Option<crate::text_focus::Listening>,
    /// Which word of a field's was the last.
    last: u64,
    /// A field brought it, not a person.
    brought: bool,
}
impl Global for Follows {}

/// A form's next field comes right after the one before goes.
const LINGERS: Duration = Duration::from_millis(250);

#[cfg(target_os = "linux")]
pub fn tablet_mode(on: bool, cx: &mut App) {
    use futures::StreamExt;
    if !on {
        cx.default_global::<Follows>().listening = None;
        return hide(cx);
    }
    if cx.default_global::<Follows>().listening.is_some() {
        return;
    }
    let (listening, mut said) = match crate::text_focus::listen() {
        Ok(heard) => heard,
        Err(why) => return eprintln!("nami-desktop: the on-screen keyboard can't see text fields: {why:#}"),
    };
    cx.default_global::<Follows>().listening = Some(listening);
    cx.spawn(async move |cx| {
        while let Some(on) = said.next().await {
            cx.update(|cx| field(on, cx));
        }
    })
    .detach();
}

#[cfg(not(target_os = "linux"))]
pub fn tablet_mode(_: bool, _: &mut App) {}

fn field(on: bool, cx: &mut App) {
    let follows = cx.default_global::<Follows>();
    follows.last += 1;
    let word = follows.last;
    if on {
        // (The lock screen has its own.)
        if !shown() && !crate::power::locked() {
            show(cx);
            cx.default_global::<Follows>().brought = true;
        }
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(LINGERS).await;
        cx.update(|cx| {
            let follows = cx.default_global::<Follows>();
            if follows.last == word && follows.brought {
                hide(cx);
            }
        });
    })
    .detach();
}

pub fn toggle(cx: &mut App) {
    if shown() { hide(cx) } else { show(cx) }
}

pub fn hide(cx: &mut App) {
    SHOWN.store(false, Ordering::Relaxed);
    if let Some(window) = cx.default_global::<Open>().0.take() {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.remove_window());
            // (Control Center says whether it's shown.)
            cx.refresh_windows();
        });
        surface::keyboard_changed(cx);
    }
}

pub fn show(cx: &mut App) {
    if shown() {
        return;
    }
    cx.default_global::<Follows>().brought = false;
    let Some(display) = surface::display_in_use(cx) else { return };
    let screen = display.bounds();
    let high = high(screen.size.width);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size(screen.size.width, high)))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:keyboard".into(),
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(high),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        let keyboard = cx.new(|_| Keyboard::new(hide));
        cx.new(|_| Shelf { keyboard, asked: None })
    });
    let opened = surface::said("the on-screen keyboard", opened).ok();
    SHOWN.store(opened.is_some(), Ordering::Relaxed);
    cx.set_global(Open(opened));
    surface::keyboard_changed(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Finger = Finger::Mouse;
    const TWO: Finger = Finger::Touch(TouchId(2));

    fn tap(k: &mut Keys, code: u32, now: Instant) -> Option<(u32, Vec<u32>)> {
        let typed = k.down(ONE, code, matches!(code, 30..=38), now);
        k.up(ONE);
        typed
    }

    #[test]
    fn every_row_is_as_wide() {
        for iso in [false, true] {
            let caps = caps(iso);
            for y in 0..5 {
                let wide: f32 = caps.iter().filter(|c| c.y == y as f32).map(|c| c.w).sum();
                assert_eq!(wide, WIDE, "row {y}, iso {iso}");
            }
            assert!(caps.iter().all(|c| c.code == AWAY || board::face(c.code, &[]).is_some()));
        }
        let (key, all) = Keyboard::heights(1280.);
        assert_eq!((key, all), (56., 296.));
        assert!(Keyboard::heights(600.).0 < 40.);
    }

    #[test]
    fn a_modifier_holds_for_one_key_or_until_pressed_again() {
        let (mut k, now) = (Keys::default(), Instant::now());
        assert_eq!(tap(&mut k, 42, now), None);
        assert_eq!(tap(&mut k, 30, now), Some((30, vec![42])));
        assert_eq!(tap(&mut k, 30, now), Some((30, vec![])));
        // Super, Shift and S.
        tap(&mut k, 125, now);
        tap(&mut k, 54, now);
        assert_eq!(tap(&mut k, 31, now), Some((31, vec![42, 125])));
        // Twice: it stays.
        tap(&mut k, 29, now);
        tap(&mut k, 29, now + TWICE / 2);
        assert_eq!(tap(&mut k, 46, now), Some((46, vec![29])));
        assert_eq!(tap(&mut k, 47, now), Some((47, vec![29])));
        tap(&mut k, 29, now + TWICE * 3);
        assert_eq!(tap(&mut k, 47, now), Some((47, vec![])));
        // Pressed again later: not for the next key after all.
        tap(&mut k, 56, now);
        tap(&mut k, 56, now + TWICE * 2);
        assert_eq!(tap(&mut k, 47, now), Some((47, vec![])));
    }

    #[test]
    fn a_finger_on_shift_holds_it() {
        let (mut k, now) = (Keys::default(), Instant::now());
        k.down(TWO, 42, false, now);
        assert_eq!(tap(&mut k, 30, now), Some((30, vec![42])));
        assert_eq!(tap(&mut k, 31, now), Some((31, vec![42])));
        k.up(TWO);
        assert_eq!(tap(&mut k, 30, now), Some((30, vec![])));
    }

    #[test]
    fn caps_lock_is_for_letters() {
        let (mut k, now) = (Keys::default(), Instant::now());
        tap(&mut k, CAPS, now);
        assert_eq!(tap(&mut k, 30, now), Some((30, vec![42])));
        assert_eq!(tap(&mut k, 2, now), Some((2, vec![])));
        tap(&mut k, 42, now);
        assert_eq!(tap(&mut k, 30, now), Some((30, vec![])));
    }

    #[test]
    fn a_key_says_what_it_types() {
        let said = [Said { code: 39, name: "ae".into(), text: "æ".into(), shifted: ["Æ".into(), "AE".into()] }, Said { code: 3, name: "2".into(), text: "2".into(), shifted: ["\"".into(), "quotedbl".into()] }];
        let says = |code: u32, shift, caps| legend(&board::face(code, &said).unwrap(), code, &said, shift, caps);
        assert_eq!((says(39, false, false), says(39, true, false), says(39, false, true), says(39, true, true)), ("æ".into(), "Æ".into(), "Æ".into(), "æ".into()));
        assert_eq!((says(3, false, true), says(3, true, false)), ("2".into(), "\"".into()));
        assert_eq!((says(30, false, false), says(28, false, false)), ("a".into(), "Enter".into()));
    }
}
