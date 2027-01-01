//! The top bar on each screen: nami mark, workspaces, frontmost app, clock, meters and status items.
//! Clear style: each part and item picks light or dark text from the wallpaper under it, with
//! the least shade that reaches WCAG contrast; it fades to solid while a window touches the bar,
//! unless it's always clear.

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use crate::look::Press;
use gpui::{
    AnimationExt, App, Bounds, Context, Entity, FontWeight, MouseButton, PlatformDisplay, ScrollWheelEvent, Window, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, div, img, rgb, size,
};
use crate::look::px;

use crate::apps::Apps;
use crate::icons::glyph;
use crate::look::color;
use crate::look::text;
use crate::menu;
use crate::tip::Tip;
use crate::tray_items::{Do, MenuEntry, Picture};
use crate::niri;
use crate::state::{Asking, State};
use crate::system::{self, Online};

pub const HEIGHT: f32 = 30.;

static BOTTOM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The edge it's at (`position`): what opens from it opens away from that edge.
pub fn at_bottom() -> bool {
    BOTTOM.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether it was at the other.
pub fn put_at_bottom(bottom: bool) -> bool {
    BOTTOM.swap(bottom, std::sync::atomic::Ordering::Relaxed) != bottom
}

/// What it takes of the top of the screen.
pub fn top_room() -> f32 {
    if at_bottom() { 0. } else { HEIGHT }
}

pub fn anchor() -> Anchor {
    Anchor::LEFT | Anchor::RIGHT | if at_bottom() { Anchor::BOTTOM } else { Anchor::TOP }
}

pub struct Bar {
    state: Entity<State>,
    output: String,
    asked_output: Option<std::time::Instant>,
    id: Option<uuid::Uuid>,
    apps: Apps,
    /// Towards the next workspace or volume step.
    scrolled: f32,
    name_left: std::rc::Rc<std::cell::Cell<f32>>,
    /// Logical size tells whether a window touches the bar.
    display: gpui::DisplayId,
    screen: (f32, f32),
    fade: Fade,
    /// Kept while fading to solid.
    last_clear: Option<[PartLook; 3]>,
    spans: std::rc::Rc<std::cell::Cell<Spans>>,
    places: Places,
}

/// Fractions of the screen width, by name.
type Places = std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, (f32, f32)>>>;

pub fn open(state: Entity<State>, display: &dyn PlatformDisplay, cx: &mut App) -> Option<WindowHandle<Bar>> {
    let screen = display.bounds();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size(screen.size.width, px(HEIGHT))))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:bar".into(),
            layer: Layer::Top,
            anchor: anchor(),
            exclusive_zone: Some(px(HEIGHT)),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = display.uuid().ok();
    let display_id = display.id();
    cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        let notes = cx.global::<crate::notifications::Shared>().0.clone();
        cx.new(|cx| {
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            cx.observe(&notes, |_, _, cx| cx.notify()).detach();
            let settings_now = cx.global::<crate::settings::Now>().0.clone();
            cx.observe(&settings_now, |_, _, cx| {
                // Tooltip key bindings may have changed with the key mode.
                crate::app_menu::ask_again();
                cx.notify()
            })
            .detach();
            let extras = cx.global::<crate::extras::Shared>().0.clone();
            cx.observe(&extras, |_, _, cx| cx.notify()).detach();
            let capture = cx.global::<crate::capture::Shared>().0.clone();
            cx.observe(&capture, |_, _, cx| cx.notify()).detach();
            let island = cx.global::<crate::island::Shared>().0.clone();
            cx.observe(&island, |_, _, cx| cx.notify()).detach();
            Bar { state, output: String::new(), asked_output: None, id, apps: Apps::default(), scrolled: 0., name_left: Default::default(), display: display_id, screen: (f32::from(screen.size.width), f32::from(screen.size.height)), fade: Fade::settled(false), last_clear: None, spans: std::rc::Rc::new(std::cell::Cell::new(SPANS)), places: Default::default() }
        })
    })
    .ok()
}

thread_local! {
    /// Clear bars get translucent hover highlights.
    static CLEAR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Per display; the island matches the middle part. `None` is solid.
    static DRAWN: std::cell::RefCell<Vec<(gpui::DisplayId, Option<[PartLook; 3]>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// While held, elements use light-theme (`Some(true)`), dark-theme, or desktop colours (`None`).
pub struct Clear {
    _as_if: Option<crate::look::color::AsIf>,
    was: bool,
}

pub fn drawing(clear: Option<bool>) -> Clear {
    Clear { _as_if: clear.map(|light| crate::look::color::as_if_dark(!light)), was: CLEAR.replace(clear.is_some()) }
}

impl Drop for Clear {
    fn drop(&mut self) {
        CLEAR.set(self.was);
    }
}

pub fn lit() -> gpui::Rgba {
    if CLEAR.get() { gpui::rgba((color::text() << 8) | 0x24) } else { rgb(color::soft()) }
}

/// Used by the island.
pub fn drawn_on(display: gpui::DisplayId) -> Option<bool> {
    DRAWN.with_borrow(|d| d.iter().find(|(at, _)| *at == display).and_then(|(_, clear)| clear.map(|c| c[1].dark_words)))
}

/// `shade` at the top: positive lightens, negative darkens; zero at the bottom.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PartLook {
    pub dark_words: bool,
    pub shade: f32,
}

/// 1 to 21.
fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn srgb(luminance: f32) -> f32 {
    if luminance <= 0.0031308 { luminance * 12.92 } else { 1.055 * luminance.powf(1. / 2.4) - 0.055 }
}
fn luminance_of(value: f32) -> f32 {
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

fn luminance(colour: u32) -> f32 {
    let channel = |shift: u32| crate::wallpaper::linear(((colour >> shift) & 0xff) as u8);
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

/// Capped at a faint tint: busy image areas get the better text colour, not a milky band.
const MOST_SHADE: f32 = 0.12;
const LEAST_SHADE: f32 = 0.04;
/// From the top.
const WORDS_IN_SHADE: f32 = 0.45;

/// Against the worst case of `under` (mean ± spread). `Err` holds the contrast at `MOST_SHADE`.
fn shade_for(under: crate::wallpaper::Under, word: f32, dark: bool, needed: f32) -> Result<f32, f32> {
    let (mean, spread) = (under.luminance(), under.spread());
    let worst = if dark { (mean - spread).max(0.) } else { (mean + spread).min(1.) };
    // Blended in sRGB, as the compositor does.
    let shaded = |amount: f32| {
        let v = srgb(worst);
        luminance_of(if dark { v + (1. - v) * amount } else { v * (1. - amount) })
    };
    if contrast(word, shaded(LEAST_SHADE)) >= needed {
        return Ok(LEAST_SHADE);
    }
    let most = contrast(word, shaded(MOST_SHADE));
    if most < needed {
        return Err(most);
    }
    let (mut lo, mut hi) = (LEAST_SHADE, MOST_SHADE);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.;
        if contrast(word, shaded(mid)) >= needed { hi = mid } else { lo = mid }
    }
    Ok(hi)
}

fn with_shade(dark_words: bool, at_words: f32) -> PartLook {
    let top = (at_words / (1. - WORDS_IN_SHADE)).min(1.);
    PartLook { dark_words, shade: if dark_words { top } else { -top } }
}

/// Whichever text needs less shade to reach `needed` (4.5:1 text, 3:1 icons); if neither works,
/// the one that gets closer.
fn look_of(under: crate::wallpaper::Under, words: [f32; 2], needed: f32) -> PartLook {
    let mean = under.luminance();
    let (light, dark) = (shade_for(under, words[0], false, needed), shade_for(under, words[1], true, needed));
    let dark_words = match (light, dark) {
        (Ok(l), Ok(d)) if l <= LEAST_SHADE && d <= LEAST_SHADE => contrast(words[1], mean) > contrast(words[0], mean),
        (Ok(l), Ok(d)) => d < l,
        (Ok(_), Err(_)) => false,
        (Err(_), Ok(_)) => true,
        // (Close to even, light: a wallpaper on the border of both doesn't change it back and forth.)
        (Err(l), Err(d)) => d > l * 1.2,
    };
    with_shade(dark_words, (if dark_words { dark } else { light }).unwrap_or(MOST_SHADE))
}

/// The part's colour if it reaches contrast, so parts stay uniform; else its own best look.
fn item_look(under: crate::wallpaper::Under, words: [f32; 2], needed: f32, part: PartLook) -> PartLook {
    let own = look_of(under, words, needed);
    if own.dark_words == part.dark_words {
        return own;
    }
    match shade_for(under, words[usize::from(part.dark_words)], part.dark_words, needed) {
        Ok(at) if at <= LEAST_SHADE => with_shade(part.dark_words, at),
        _ => own,
    }
}

/// `None` (solid) when clear isn't picked or a window touches the bar.
fn clear_now(picked: bool, window_up: bool, looks: impl FnOnce() -> [PartLook; 3]) -> Option<[PartLook; 3]> {
    (picked && !window_up).then(looks)
}

type Mark = ((f32, f32), f32);

/// Interpolated between neighbouring items.
fn shade_along(marks: &[Mark], x: f32) -> f32 {
    if let Some(&(_, shade)) = marks.iter().find(|((from, to), _)| (*from..=*to).contains(&x)) {
        return shade;
    }
    let before = marks.iter().filter(|((_, to), _)| *to < x).max_by(|a, b| a.0.1.total_cmp(&b.0.1));
    let after = marks.iter().filter(|((from, _), _)| *from > x).min_by(|a, b| a.0.0.total_cmp(&b.0.0));
    match (before, after) {
        (Some(&((_, from), a)), Some(&((to, _), b))) => {
            let t = if to > from { (x - from) / (to - from) } else { 0.5 };
            a + (b - a) * t
        }
        (Some(&(_, shade)), None) | (None, Some(&(_, shade))) => shade,
        (None, None) => 0.,
    }
}

fn part_marks(looks: [PartLook; 3], spans: Spans) -> Vec<Mark> {
    (0..3).map(|i| (spans[i], looks[i].shade)).collect()
}

/// In strips, so neighbouring shades blend without a seam.
const SHADE_EVEN: usize = 2;

fn shade_strips(marks: &[Mark]) -> Vec<f32> {
    const IN_EACH: usize = 4;
    let fine: Vec<f32> = (0..SHADE_STRIPS * IN_EACH).map(|i| shade_along(marks, (i as f32 + 0.5) / (SHADE_STRIPS * IN_EACH) as f32)).collect();
    (0..SHADE_STRIPS)
        .map(|i| {
            let from = i.saturating_sub(SHADE_EVEN) * IN_EACH;
            let to = ((i + SHADE_EVEN + 1) * IN_EACH).min(fine.len());
            fine[from..to].iter().sum::<f32>() / (to - from) as f32
        })
        .collect()
}

/// Left, middle (clock) and right, as fractions of the width.
type Spans = [(f32, f32); 3];

/// Estimates until first drawn.
const SPANS: Spans = [(0., 0.3), (0.42, 0.58), (0.7, 1.)];

/// Redraws if it moved (a longer title).
fn measured(spans: std::rc::Rc<std::cell::Cell<Spans>>, part: usize, end: bool, width: f32) -> impl IntoElement {
    gpui::canvas(
        move |bounds, window, _| {
            let x = f32::from(if end { bounds.right() } else { bounds.left() }) / width.max(1.);
            let mut now = spans.get();
            let at = if end { &mut now[part].1 } else { &mut now[part].0 };
            if (*at - x).abs() > 0.004 {
                *at = x;
                spans.set(now);
                // (A refresh asked for while this frame is drawn is dropped.)
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Place it in a `relative` parent of the item.
fn placed(places: Places, key: String, width: f32) -> impl IntoElement {
    gpui::canvas(
        move |bounds, window, _| {
            let at = (f32::from(bounds.left()) / width.max(1.), f32::from(bounds.right()) / width.max(1.));
            let was = places.borrow().get(&key).copied();
            if was.is_none_or(|w| (w.0 - at.0).abs() > 0.002 || (w.1 - at.1).abs() > 0.002) {
                places.borrow_mut().insert(key.clone(), at);
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn inked<E>(_ink: Clear, build: impl FnOnce() -> E) -> E {
    build()
}

fn shade(amount: f32) -> gpui::Background {
    let colour = if amount > 0. { 0xffffff00 } else { 0x00000000 };
    let alpha = (amount.abs().min(1.) * 255.) as u32;
    gpui::linear_gradient(180., gpui::linear_color_stop(gpui::rgba(colour | alpha), 0.), gpui::linear_color_stop(gpui::rgba(colour), 1.))
}

const SHADE_STRIPS: usize = 64;

#[derive(Clone, Copy)]
struct Fade {
    solid: bool,
    from: f32,
    at: std::time::Instant,
}

impl Fade {
    fn settled(solid: bool) -> Fade {
        Fade { solid, from: f32::from(u8::from(solid)), at: std::time::Instant::now() - std::time::Duration::from_secs(1) }
    }

    /// 0 clear, 1 solid.
    fn now(&self, at: std::time::Instant) -> f32 {
        let t = (at.saturating_duration_since(self.at).as_secs_f32() / crate::motion::ms(crate::motion::ENTER).as_secs_f32()).clamp(0., 1.);
        let to = f32::from(u8::from(self.solid));
        self.from + (to - self.from) * crate::motion::ease_out()(t)
    }

    fn towards(&mut self, solid: bool, moves: bool) {
        if solid == self.solid {
            return;
        }
        let now = std::time::Instant::now();
        *self = if moves { Fade { solid, from: self.now(now), at: now } } else { Fade::settled(solid) };
    }
}

fn press(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(24.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .cursor_pointer()
        .press_row()
        .relative()
        .hover(|s| s.bg(lit()))
}

fn entries(menu: &[MenuEntry]) -> Vec<menu::Entry> {
    menu.iter().map(|e| menu::Entry { label: e.label.clone(), enabled: e.enabled, separator: e.separator, ticked: e.ticked, children: entries(&e.children), keys: None, id: e.id }).collect()
}

/// For tests/vm-quick.sh, in `$XDG_RUNTIME_DIR/nami-desktop-bar-shows`.
fn note_shows(said: String) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let Ok(mut last) = LAST.lock() else { return };
    if *last == said {
        return;
    }
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-bar-shows"), format!("{said}\n"));
    *last = said;
}

/// For tests/vm-quick.sh, in `$XDG_RUNTIME_DIR/nami-desktop-app-name` (`x y name`).
fn note_name(name: &str, bounds: Bounds<gpui::Pixels>) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let middle = bounds.center();
    let said = format!("{} {} {}\n", f32::from(middle.x).round(), f32::from(middle.y).round(), name.replace(' ', "_"));
    let Ok(mut last) = LAST.lock() else { return };
    if *last == said {
        return;
    }
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-app-name"), &said);
    *last = said;
}

fn under(position: gpui::Point<gpui::Pixels>) -> Bounds<gpui::Pixels> {
    beside(position.x, 0.)
}

/// What a menu of something in the bar is opened from, with `side`. `top`: the bar's, in its window.
pub fn beside(x: gpui::Pixels, top: f32) -> Bounds<gpui::Pixels> {
    Bounds::new(gpui::point(x, px(top + if at_bottom() { 7. } else { HEIGHT - 4. })), size(px(1.), px(1.)))
}

pub fn side() -> menu::Place {
    if at_bottom() { menu::Place::Above } else { menu::Place::Below }
}

/// Its code if picked in Settings, else niri's name.
pub fn layout_name(picked: &[String], names: &[String], now: usize) -> String {
    match picked.get(now).filter(|_| picked.len() == names.len()) {
        Some(code) => code.split('(').next().unwrap_or(code).to_uppercase(),
        None => names.get(now).map_or(String::new(), |n| n.chars().take(2).collect::<String>().to_uppercase()),
    }
}

impl Bar {
    fn scroll(&mut self, by: gpui::Pixels, step: impl Fn(bool)) {
        self.scrolled += f32::from(by);
        while self.scrolled.abs() >= 40. {
            step(self.scrolled > 0.);
            self.scrolled -= 40. * self.scrolled.signum();
        }
    }
}

impl Render for Bar {
    fn render(&mut self, surface: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::mark("a bar drawn");
        crate::BAR_DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
        if self.output.is_empty() && self.asked_output.is_none_or(|at| at.elapsed().as_secs() >= 5) {
            self.asked_output = Some(std::time::Instant::now());
            if let Some(name) = niri::outputs().into_iter().find(|name| Some(crate::surface::output_id(name)) == self.id) {
                self.output = name;
            }
        }
        // The bar's own width: gpui's size is wrong at fractional scales like 1.5.
        let display = cx.displays().into_iter().find(|d| d.id() == self.display).map(|d| (f32::from(d.bounds().size.width), f32::from(d.bounds().size.height)));
        self.screen = crate::screen::now(f32::from(surface.viewport_size().width), display, self.screen);
        crate::bar_keys::start(&self.output);
        let out = self.output.clone();
        let mark_key = move |name: gpui::SharedString, press: std::rc::Rc<dyn Fn(f32, &mut App)>| crate::bar_keys::mark(out.clone(), name, press);
        let keyed = |name: &'static str, press| mark_key(name.into(), press);
        let shown = cx.global::<crate::settings::Now>().0.read(cx).bar.clone();
        // Record the screen size so window checks use niri's geometry.
        if !self.output.is_empty() {
            crate::screen::note(&self.output, self.screen);
        }
        let up = !shown.always_clear && !self.output.is_empty() && self.state.read(cx).up_to_bar(&self.output, (f64::from(self.screen.0), f64::from(self.screen.1)));
        let words = [true, false].map(|dark| {
            let _as_if = crate::look::color::as_if_dark(dark);
            luminance(color::text())
        });
        let wall = crate::wallpaper::under_bar_now();
        let right_has_words = {
            let state = self.state.read(cx);
            shown.side_of("app") == 2 || (shown.battery_percent && state.battery.is_some()) || state.capture.any() || !cx.global::<crate::extras::Shared>().0.read(cx).bar.is_empty()
        };
        let spans = self.spans.get();
        let on_wall = |i: usize| crate::wallpaper::under_span(&wall, spans[i].0, spans[i].1);
        let clear = clear_now(shown.clear, up, || [look_of(on_wall(0), words, 4.5), look_of(on_wall(1), words, 4.5), look_of(on_wall(2), words, if right_has_words { 4.5 } else { 3. })]);
        self.fade.towards(shown.clear && clear.is_none(), crate::motion::moves(cx));
        let solid = if shown.clear { self.fade.now(std::time::Instant::now()) } else { 1. };
        if solid > 0. && solid < 1. {
            surface.request_animation_frame();
        }
        if clear.is_some() {
            self.last_clear = clear;
        }
        // Text colours switch halfway through the fade.
        let looks = clear.or(self.last_clear).filter(|_| shown.clear);
        let drawn = looks.filter(|_| solid < 0.5);
        let display = self.display;
        if DRAWN.with_borrow_mut(|d| {
            let was = d.iter().position(|(at, _)| *at == display).map(|i| std::mem::replace(&mut d[i].1, drawn));
            if was.is_none() {
                d.push((display, drawn));
            }
            was != Some(drawn)
        }) {
            cx.defer(|cx| cx.refresh_windows());
        }
        let state = self.state.read(cx);
        let part = |i: usize| drawn.map(|c| c[i].dark_words);
        // Until drawn, an item uses its part's look.
        let places = self.places.borrow().clone();
        let marks: std::cell::RefCell<Vec<Mark>> = Default::default();
        let marked = std::cell::Cell::new([false; 3]);
        let ink = |key: &str, i: usize, needed: f32| {
            let look = looks.and_then(|looks| {
                let at = *places.get(key)?;
                let look = item_look(crate::wallpaper::under_span(&wall, at.0, at.1), words, needed, looks[i]);
                marks.borrow_mut().push((at, look.shade));
                let mut now = marked.get();
                now[i] = true;
                marked.set(now);
                Some(look)
            });
            drawing(drawn.map(|c| look.map_or(c[i].dark_words, |l| l.dark_words)))
        };
        let (place_in, width) = (self.places.clone(), self.screen.0);
        let place = |key: &str| placed(place_in.clone(), key.to_string(), width);
        // Captured now, as the pill animates.
        let (faint, fill) = inked(ink("workspaces", shown.side_of("workspaces"), 3.), || (color::faint(), color::fill()));
        let workspaces: Vec<_> = state.workspaces.iter().filter(|w| self.output.is_empty() || w.output == self.output).map(|w| {
            let id = w.id;
            div()
                .id(("workspace", id))
                .h(px(24.))
                .px(px(3.))
                .flex()
                .items_center()
                .cursor_pointer()
                .role(gpui::Role::Button)
                .aria_label(format!("Workspace {}", w.index))
                .aria_selected(w.active)
                .on_mouse_down(MouseButton::Left, move |_, _, _| niri::focus_workspace(id))
                // Follows niri's workspace switch spring.
                .child(
                    div()
                        .h(px(10.))
                        .rounded(crate::look::round(crate::look::shape::SMALL))
                        .with_spring("pill", crate::motion::spring(crate::motion::WORKSPACE).to(if w.active { 1f32 } else { 0f32 }), move |el, t| {
                            el.w(px(18. + 10. * t)).bg(crate::motion::mix(faint, fill, t))
                        }),
                )
        }).collect();

        let mut app_named = String::new();
        let front = crate::app_menu::front_of(state, &mut self.apps);
        let window = {
            let title = front.as_ref().and_then(|f| {
                let w = state.front_window()?;
                // Drop a trailing " - <app name>"; the bar already shows it.
                let title = [" - ", " — ", " – "].iter().find_map(|sep| w.title.strip_suffix(&format!("{sep}{}", f.name))).unwrap_or(&w.title).to_string();
                Some(title).filter(|t| !t.is_empty() && *t != f.name)
            });
            let name = front.as_ref().map_or_else(|| "namiOS".to_string(), |f| f.name.clone());
            if front.is_some() {
                app_named = name.replace(' ', "_");
            }
            let icon = front.as_ref().and_then(|f| f.icon.clone());
            let left_was = self.name_left.clone();
            let (front_right, left_right) = (front.clone(), self.name_left.clone());
            let (front_keys, left_keys) = (front.clone(), self.name_left.clone());
            let left_now = self.name_left.clone();
            let said = name.clone();
            div()
                .flex()
                .min_w_0()
                .relative()
                .items_center()
                .gap(px(4.))
                .pl(px(4.))
                .child(inked(ink("app-name", shown.side_of("app"), 4.5), || {
                    press("app-name")
                        .relative()
                        .text_color(rgb(color::text()))
                        .child(place("app-name"))
                        .gap(px(8.))
                        .font_weight(FontWeight::MEDIUM)
                        .role(gpui::Role::Button)
                        .aria_label(format!("{name} menu"))
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| crate::app_menu::toggle(front.clone(), left_was.get(), true, cx))
                        .on_mouse_down(MouseButton::Right, {
                            let (front, left) = (front_right, left_right);
                            move |_, _, cx| crate::app_menu::toggle(front.clone(), left.get(), true, cx)
                        })
                        .child(keyed("app-name", {
                            let (front, left) = (front_keys, left_keys);
                            std::rc::Rc::new(move |_, cx: &mut App| crate::app_menu::toggle(front.clone(), left.get(), false, cx))
                        }))
                        .when_some(icon, |d, icon| d.child(img(crate::pictures::sharp(&icon, 16.)).size(px(16.)).flex_none()))
                        .max_w(px(240.))
                        .child(crate::tip::cut(name))
                        // While the press is held, the bar keeps the pointer grab and forwards moves to the menu.
                        .child(
                            gpui::canvas(
                                move |bounds, _, _| {
                                    left_now.set(f32::from(bounds.origin.x));
                                    crate::app_menu::NAME_LEFT.store(f32::from(bounds.origin.x) as u32, std::sync::atomic::Ordering::Relaxed);
                                    note_name(&said, bounds);
                                },
                                |_, _, window, _| {
                                    let below = |at: gpui::Point<gpui::Pixels>| gpui::point(at.x, at.y - px(top_room()));
                                    window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _, cx| {
                                        if phase == gpui::DispatchPhase::Bubble {
                                            crate::app_menu::dragged(below(e.position), cx);
                                        }
                                    });
                                    window.on_mouse_event(move |e: &gpui::MouseUpEvent, phase, _, cx| {
                                        if phase == gpui::DispatchPhase::Bubble {
                                            crate::app_menu::let_go(below(e.position), cx);
                                        }
                                    });
                                },
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        )
                }))
                .when_some(title, |d, title| d.child(inked(ink("title", shown.side_of("app"), 4.5), || div().relative().min_w_0().pl(px(4.)).text_color(rgb(color::muted())).child(crate::tip::cut(title)).child(place("title")))))
        };
        let mark = inked(ink("mark", shown.side_of("menu"), 3.), || press("mark").child(place("mark")).child(keyed("mark", std::rc::Rc::new(|_: f32, cx: &mut App| crate::all_apps::toggle(cx)))).role(gpui::Role::Button).aria_label("All Apps").tip_keys("All Apps", crate::app_menu::key_for_desktop("all-apps")).on_mouse_down(MouseButton::Left, |_, _, cx| crate::all_apps::toggle(cx)).on_mouse_down(MouseButton::Right, |_, _, cx| crate::all_apps::toggle(cx)).child(glyph("mark", 17., color::text())));
        let items = state.tray.iter().map(|item| {
            let key = format!("tray-{}", item.key);
            let _ink = ink(&key, shown.side_of("tray"), 3.);
            let left = item.clone();
            let right = item.clone();
            let open_menu = |item: &crate::tray_items::Item, position, window: &mut Window, cx: &mut App| {
                let key = item.key.clone();
                menu::open(window.window_handle(), under(position), side(), entries(&item.menu), std::rc::Rc::new(move |id, cx: &mut App| {
                    let _ = cx.global::<Asking>().0.send(Do::MenuClicked(key.clone(), id));
                }), cx);
            };
            div()
                .id(gpui::ElementId::Name(item.key.clone().into()))
                .h(px(24.))
                .px(px(6.))
                .flex()
                .flex_none()
                .items_center()
                .rounded(crate::look::round(crate::look::shape::ROW))
                .cursor_pointer()
                .press_row()
                .hover(|s| s.bg(lit()))
                .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                    if left.is_menu && !left.menu.is_empty() {
                        open_menu(&left, e.position, window, cx);
                    } else {
                        let _ = cx.global::<Asking>().0.send(Do::Activate(left.key.clone()));
                    }
                })
                .on_mouse_down(MouseButton::Right, move |e, window, cx| open_menu(&right, e.position, window, cx))
                .relative()
                .child(place(&key))
                .child(keyed("tray-item", {
                    let key = item.key.clone();
                    std::rc::Rc::new(move |_, cx: &mut App| {
                        let _ = cx.global::<Asking>().0.send(Do::Activate(key.clone()));
                    })
                }))
                .role(gpui::Role::Button)
                .aria_label(item.title.clone())
                .tip(item.title.clone())
                .child(match &item.picture {
                    Some(Picture::File(path)) => img(crate::pictures::sharp(path, 16.)).size(px(16.)).into_any_element(),
                    Some(Picture::Pixels(image)) => img(image.clone()).size(px(16.)).into_any_element(),
                    None => glyph("apps", 15., color::muted()).into_any_element(),
                })
        });

        let battery = state.battery.map(|b| {
            let _ink = ink("battery", shown.side_of("battery"), if shown.battery_percent { 4.5 } else { 3. });
            let text = color::text();
            press("battery").text_color(rgb(text)).child(place("battery")).child(keyed("battery", std::rc::Rc::new(|x: f32, cx: &mut App| crate::controls::menu(crate::controls::Menu::Battery, Some(x), false, cx))))
                .role(gpui::Role::Button)
                .aria_label(format!("Battery, {}%", b.percent))
                .on_mouse_down(MouseButton::Left, |e, _, cx| crate::controls::menu(crate::controls::Menu::Battery, Some(f32::from(e.position.x)), true, cx)).on_mouse_down(MouseButton::Right, |e, _, cx| crate::controls::menu(crate::controls::Menu::Battery, Some(f32::from(e.position.x)), true, cx))
                .tip(if b.charging { format!("Battery, {}%, charging", b.percent) } else { format!("Battery, {}%", b.percent) })
                .child(glyph(if b.charging { "battery-charging" } else { "battery" }, 15., text))
                .when(shown.battery_percent, |d| d.child(format!("{}%", b.percent)))
        });
        let sound = state.sound;
        let sound_glyph = sound.and_then(|s| crate::airpods::glyph_on(s.bluez, cx));
        let unread = cx.global::<crate::notifications::Shared>().0.read(cx).unread;
        let hushed = cx.global::<crate::notifications::Shared>().0.read(cx).quiet;
        let focus = cx.global::<crate::notifications::Shared>().0.read(cx).focus;
        let focus_said = match focus.map(|f| f.kind) {
            Some(crate::focus::Kind::Sleep) => "sleep",
            Some(_) => "dnd",
            None => "off",
        };
        let moon = focus.map(|f| {
            let sleep = f.kind == crate::focus::Kind::Sleep;
            let _ink = ink("focus", shown.side_of("focus"), 3.);
            let text = color::text();
            press("focus").text_color(rgb(text)).child(place("focus")).child(crate::look::placed("bar-focus")).child(keyed("focus", std::rc::Rc::new(|x: f32, cx: &mut App| crate::controls::menu(crate::controls::Menu::Focus, Some(x), false, cx))))
                .role(gpui::Role::Button)
                .aria_label(if sleep { "Sleep is on" } else { "Do Not Disturb is on" })
                .on_mouse_down(MouseButton::Left, |e, _, cx| crate::controls::menu(crate::controls::Menu::Focus, Some(f32::from(e.position.x)), true, cx)).on_mouse_down(MouseButton::Right, |e, _, cx| crate::controls::menu(crate::controls::Menu::Focus, Some(f32::from(e.position.x)), true, cx))
                .tip_keys(if sleep { "Sleep is on" } else { "Do Not Disturb is on" }, crate::app_menu::key_for_desktop("focus"))
                .child(glyph(if sleep { "bed" } else { "moon" }, 14., text))
        });
        let online = match state.online {
            Online::Wireless => "wifi",
            Online::Wired => "network",
            Online::No => "wifi-off",
        };

        note_shows(format!("processor={} memory={} bell={} network={online} sound={} controls=1 app={app_named} focus={focus_said} battery={}", shown.processor as u8, shown.memory as u8, if hushed { "quiet" } else { "bell" }, sound.is_some() as u8, state.battery.map_or("none".to_string(), |b| b.percent.to_string())));

        let weather = {
            let symbol = if cx.global::<crate::settings::Now>().0.read(cx).weather_fahrenheit { "°F" } else { "°C" };
            cx.global::<crate::extras::Shared>().0.read(cx).weather.as_ref().map(|w| (crate::extras::weather_icon(w.code), format!("{}{symbol}", w.now)))
        };
        let component_lines: Vec<(String, gpui::AnyElement)> = cx.global::<crate::extras::Shared>().0.read(cx).bar.iter().filter(|l| !l.text.is_empty() || l.panel || !l.press.is_empty()).map(|line| {
            let does: std::rc::Rc<dyn Fn(f32, bool, &mut App)> = {
                let (press, panel, id) = (line.press.clone(), line.panel, line.id.clone());
                std::rc::Rc::new(move |x, mouse, cx| {
                    if panel {
                        crate::component_panel::toggle(&id, Some(x), mouse, cx);
                    } else if !press.is_empty() {
                        crate::extras::pressed(&id, &press, x, mouse);
                    }
                })
            };
            let can = line.panel || !line.press.is_empty();
            let key = format!("component-{}", line.id);
            let _ink = ink(&key, shown.side_of(&line.id), 4.5);
            let text = color::text();
            let shown = div()
                .id(gpui::ElementId::Name(key.clone().into()))
                .relative()
                .child(place(&key))
                .text_color(rgb(text))
                .h(px(24.))
                .px(px(8.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .when(can, |d| {
                    let by_key = does.clone();
                    d.child(mark_key(key.clone().into(), std::rc::Rc::new(move |x: f32, cx: &mut App| by_key(x, false, cx))))
                        .cursor_pointer().press_row().hover(|s| s.bg(lit()))
                        .role(gpui::Role::Button)
                        .aria_label(if line.text.is_empty() { line.name.clone() } else { format!("{}, {}", line.name, line.text) })
                        .tip(line.name.clone())
                        .on_click(move |e, _, cx| does(f32::from(e.position().x), true, cx))
                })
                .when(!line.icon.is_empty(), |d| d.child(glyph(&line.icon, 15., text)))
                .max_w(px(240.))
                .child(crate::tip::cut(line.text.clone()));
            (line.id.clone(), shown.into_any_element())
        }).collect();

        // Recording and capture indicators move to the island while it's active.
        let live = shown.live.clone();
        let recording = cx.global::<crate::capture::Shared>().0.read(cx).recording.as_ref().map(|r| r.seconds()).filter(|_| !(live.on && live.recording)).map(|s| {
            let _ink = ink("recording", 2, 4.5);
            let text = color::text();
            press("recording")
                .text_color(rgb(text))
                .child(place("recording"))
                .gap(px(7.))
                .font_weight(FontWeight::MEDIUM)
                .on_mouse_down(MouseButton::Left, |_, _, cx| crate::capture::stop(cx)).on_mouse_down(MouseButton::Right, |_, _, cx| crate::capture::stop(cx))
                .tip_keys("Stop Recording", crate::app_menu::key_for_desktop("record"))
                .child(div().size(px(8.)).rounded_full().bg(rgb(color::bad())))
                .child(div().min_w(px(30.)).child(format!("{}:{:02}", s / 60, s % 60)))
                .child(glyph("stop", 12., text))
        });

        let capture = state.capture.clone();
        let in_use = (capture.any() && !live.on).then(|| {
            let camera = !capture.camera.is_empty();
            let said = if camera { "Camera in use" } else { "Microphone in use" };
            let _ink = ink("in-use", 2, 3.);
            press("in-use")
                .child(place("in-use"))
                .px(px(7.))
                .role(gpui::Role::Button)
                .aria_label(said)
                .tip(said)
                .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                    let line = |label: String| menu::Entry { label, enabled: false, separator: false, ticked: false, children: Vec::new(), keys: None, id: 0 };
                    let mut list: Vec<menu::Entry> = capture.camera.iter().map(|app| line(format!("Camera: {app}"))).collect();
                    list.extend(capture.microphone.iter().map(|app| line(format!("Microphone: {app}"))));
                    list.push(menu::Entry { separator: true, ..line(String::new()) });
                    list.push(menu::Entry { enabled: true, id: 1, ..line("Privacy & Security…".to_string()) });
                    menu::open(window.window_handle(), under(e.position), side(), list, std::rc::Rc::new(|id, _| {
                        if id == 1 {
                            niri::open_settings("privacy");
                        }
                    }), cx);
                })
                .child(div().size(px(7.)).rounded_full().bg(rgb(if camera { color::good() } else { color::listening() })))
        });

        let viewers = state.capture.viewers.clone();
        let sharing = (!viewers.is_empty()).then(|| {
            let said = if viewers.len() == 1 { "Screen Sharing: 1 connection".to_string() } else { format!("Screen Sharing: {} connections", viewers.len()) };
            let _ink = ink("sharing", 2, 3.);
            press("sharing")
                .child(place("sharing"))
                .role(gpui::Role::Button)
                .aria_label(said.clone())
                .tip(said.clone())
                .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                    let line = |label: String| menu::Entry { label, enabled: false, separator: false, ticked: false, children: Vec::new(), keys: None, id: 0 };
                    let mut list = vec![line(said.clone())];
                    list.extend(viewers.iter().map(|a| line(format!("Connected from {a}"))));
                    list.push(menu::Entry { separator: true, ..line(String::new()) });
                    list.push(menu::Entry { enabled: true, id: 1, ..line(if viewers.len() == 1 { "Disconnect".to_string() } else { "Disconnect All".to_string() }) });
                    list.push(menu::Entry { enabled: true, id: 2, ..line("Sharing Settings…".to_string()) });
                    menu::open(window.window_handle(), under(e.position), side(), list, std::rc::Rc::new(|id, _| match id {
                        1 => niri::spawn("/etc/namios/screen-sharing disconnect"),
                        2 => niri::open_settings("sharing"),
                        _ => {}
                    }), cx);
                })
                .child(glyph("screen-share", 15., color::accent()))
        });

        // Every item that's in the bar now, by its name; the lists say where.
        let mut made: std::collections::HashMap<String, Vec<gpui::AnyElement>> = Default::default();
        let mut put = |name: &str, item: gpui::AnyElement| made.entry(name.to_string()).or_default().push(item);
        put("menu", mark.into_any_element());
        put("workspaces", div()
            .id("workspaces")
            .relative()
            .child(place("workspaces"))
            .flex()
            .flex_none()
            .items_center()
            .pl(px(4.))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, window, _| {
                this.scroll(e.delta.pixel_delta(window.line_height()).y, |up| niri::focus_workspace_along(up));
            }))
            .children(workspaces)
            .into_any_element());
        put("app", window.into_any_element());
        items.for_each(|item| put("tray", item.into_any_element()));
        for (id, line) in component_lines {
            put(if shown.names(&id) { &id } else { crate::bar_items::COMPONENTS }, line);
        }
        if shown.clipboard {
            put("clipboard", inked(ink("clipboard", shown.side_of("clipboard"), 3.), || press("clipboard").text_color(rgb(color::text())).child(place("clipboard")).child(keyed("clipboard", std::rc::Rc::new(|x: f32, cx: &mut App| crate::clipboard::toggle(Some(x), false, cx)))).role(gpui::Role::Button).aria_label("Clipboard").tip_keys("Clipboard", crate::app_menu::key_for_desktop("clipboard")).on_mouse_down(MouseButton::Left, |e, _, cx| crate::clipboard::toggle(Some(f32::from(e.position.x)), true, cx)).on_mouse_down(MouseButton::Right, |e, _, cx| crate::clipboard::toggle(Some(f32::from(e.position.x)), true, cx)).child(glyph("clipboard", 15., color::text()))).into_any_element());
        }
        moon.into_iter().for_each(|m| put("focus", m.into_any_element()));
        if state.update {
            put("update", inked(ink("update", shown.side_of("update"), 3.), || press("update").child(place("update")).role(gpui::Role::Button).aria_label("Restart to Finish Updating").tip("Restart to Finish Updating").on_mouse_down(MouseButton::Left, |_, _, _| niri::open_settings("updates")).child(glyph("update", 15., color::text()))).into_any_element());
        }
        put("notifications", inked(ink("notifications", shown.side_of("notifications"), 3.), || {
                press("notifications").child(place("notifications")).child(keyed("notifications", std::rc::Rc::new(|_: f32, cx: &mut App| crate::notifications::toggle_list(cx, false))))
                    .relative()
                    .role(gpui::Role::Button)
                    .aria_label(if hushed { "Notifications, Do Not Disturb is on" } else { "Notifications" })
                    .tip_keys(if hushed { "Notifications, Do Not Disturb is on" } else { "Notifications" }, crate::app_menu::key_for_desktop("notifications"))
                    .on_mouse_down(MouseButton::Left, |e, _, cx| crate::notifications::toggle_list_from(Some(f32::from(e.position.x)), true, cx)).on_mouse_down(MouseButton::Right, |e, _, cx| crate::notifications::toggle_list_from(Some(f32::from(e.position.x)), true, cx))
                    .child(glyph("bell", 15., color::text()))
                    .when(unread && !hushed, |d| d.child(div().absolute().top(px(4.)).right(px(6.)).size(px(6.)).rounded_full().bg(rgb(color::accent()))))
            }).into_any_element());
        battery.into_iter().for_each(|b| put("battery", b.into_any_element()));
        put("network", inked(ink("network", shown.side_of("network"), 3.), || {
                press("network").child(place("network")).child(keyed("network", std::rc::Rc::new(|x: f32, cx: &mut App| crate::controls::menu(crate::controls::Menu::Network, Some(x), false, cx))))
                    .role(gpui::Role::Button)
                    .aria_label("Network")
                    .tip(match online { "wifi" => "Wi-Fi", "network" => "Ethernet", _ => "Not Connected" })
                    .on_mouse_down(MouseButton::Left, |e, _, cx| crate::controls::menu(crate::controls::Menu::Network, Some(f32::from(e.position.x)), true, cx)).on_mouse_down(MouseButton::Right, |e, _, cx| crate::controls::menu(crate::controls::Menu::Network, Some(f32::from(e.position.x)), true, cx))
                    .child(glyph(online, 15., color::text()))
            }).into_any_element());
        if let Some(s) = sound {
            let _ink = ink("sound", shown.side_of("sound"), 3.);
            let item = press("sound").child(place("sound")).child(keyed("sound", std::rc::Rc::new(|x: f32, cx: &mut App| crate::controls::menu(crate::controls::Menu::Sound, Some(x), false, cx))))
                        .role(gpui::Role::Button)
                        .aria_label("Sound")
                        .tip(if s.muted { "Muted".to_string() } else { format!("Volume {}%", s.percent) })
                        .on_mouse_down(MouseButton::Left, |e, _, cx| crate::controls::menu(crate::controls::Menu::Sound, Some(f32::from(e.position.x)), true, cx)).on_mouse_down(MouseButton::Right, |e, _, cx| crate::controls::menu(crate::controls::Menu::Sound, Some(f32::from(e.position.x)), true, cx))
                        .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, window, _| {
                            this.scroll(e.delta.pixel_delta(window.line_height()).y, |up| system::change_sound(if up { 3 } else { -3 }));
                        }))
                        .child(glyph(sound_glyph.filter(|_| !s.muted && s.percent > 0).unwrap_or_else(|| crate::levels::sound_glyph(s.percent, s.muted)), 15., color::text()));
            put("sound", item.into_any_element());
        }
        put("controls", inked(ink("controls", shown.side_of("controls"), 3.), || {
                press("controls").child(place("controls")).child(crate::look::placed("bar-controls")).child(keyed("controls", std::rc::Rc::new(|_: f32, cx: &mut App| crate::controls::toggle(cx, false))))
                    .role(gpui::Role::Button)
                    .aria_label("Control Center")
                    .tip_keys("Control Center", crate::app_menu::key_for_desktop("controls"))
                    .on_mouse_down(MouseButton::Left, |e, _, cx| crate::controls::toggle_from(Some(f32::from(e.position.x)), true, cx)).on_mouse_down(MouseButton::Right, |e, _, cx| crate::controls::toggle_from(Some(f32::from(e.position.x)), true, cx))
                    .child(glyph("controls", 15., color::text()))
            }).into_any_element());
        // These say that something listens, watches or records: before the lists, whatever they name.
        let always: Vec<gpui::AnyElement> = in_use.into_iter().chain(sharing).chain(recording).map(IntoElement::into_any_element).collect();
        let middle_part = drawing(part(1));
        let text = color::text();
        let muted = color::muted();
        let middle = (shown.names("clock") && !crate::component_screen::in_place_of_the_island(cx)).then(|| {
            let clock = crate::island::Clock { time: state.time.clone(), date: shown.date.then(|| state.date.clone()), weather: weather.clone() };
            // The island's surface draws the clock over this and grows from it.
            if live.on {
                div().flex_none().h_full().w(px(crate::island::room(cx))).into_any_element()
            } else {
                press("clock").child(keyed("clock", std::rc::Rc::new(|_: f32, cx: &mut App| crate::calendar::toggle(cx, false))))
                    .gap(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| crate::calendar::toggle(cx, true)).on_mouse_down(MouseButton::Right, |_, _, cx| crate::calendar::toggle(cx, true))
                    .child(clock.time)
                    .when_some(clock.date, |d, date| d.child(div().text_color(rgb(muted)).font_weight(FontWeight::NORMAL).child(date)))
                    .when_some(clock.weather, |d, (icon, temperature)| d.child(div().flex().items_center().gap(px(5.)).font_weight(FontWeight::NORMAL).child(glyph(icon, 15., text)).child(temperature)))
                    .into_any_element()
            }
        });
        drop(middle_part);
        middle.into_iter().for_each(|clock| put("clock", clock));
        let mut listed = |side: usize| -> Vec<gpui::AnyElement> { shown.sides[side].iter().filter_map(|name| made.remove(name)).flatten().collect() };
        let [left, middle, right] = [listed(0), listed(1), listed(2)];
        let [left_text, middle_text, right_text] = [0, 1, 2].map(|i| {
            let _part = drawing(part(i));
            color::text()
        });
        let done = marked.get();
        let mut marks = marks.into_inner();
        if let Some(looks) = looks {
            marks.extend(part_marks(looks, spans).into_iter().enumerate().filter(|(i, _)| !done[*i]).map(|(_, mark)| mark));
        }

        div()
            .size_full()
            .relative()
            // niri doesn't send this program's own clicks to its menus.
            .capture_any_mouse_down(|_, _, cx| menu::close_all(cx))
            .flex()
            .items_center()
            .justify_between()
            .px(px(6.))
            .map(|d| match (shown.clear, looks) {
                // niri doesn't blur behind a clear bar, so a touching window fades in a solid panel.
                (true, Some(_)) => d
                    .when(solid > 0., |d| d.bg(gpui::rgba((color::panel() << 8) | (solid * 255.) as u32)))
                    .when(solid < 1., |d| d.child(div().absolute().top_0().left_0().size_full().flex().children(shade_strips(&marks).into_iter().map(|amount| div().flex_1().h_full().bg(shade(amount * (1. - solid))))))),
                (true, None) => d.bg(rgb(color::panel())),
                (false, _) => d.bg(crate::look::frosted(color::panel(), crate::look::Pane::Bar)),
            })
            .text_size(px(text::CALLOUT))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .pr(px(16.))
                    .items_center()
                    .text_color(rgb(left_text))
                    .child(div().flex().min_w_0().relative().items_center().children(left).child(measured(self.spans.clone(), 0, true, self.screen.0))),
            )
            .child(div().flex_none().h_full().relative().flex().items_center().text_color(rgb(middle_text)).children(middle).child(measured(self.spans.clone(), 1, false, self.screen.0)).child(measured(self.spans.clone(), 1, true, self.screen.0)))
            .child(div().flex().flex_1().min_w_0().justify_end().text_color(rgb(right_text)).child(
                div().flex().min_w_0().relative().items_center().child(measured(self.spans.clone(), 2, false, self.screen.0)).children(always).children(right),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpaper::Under;

    fn words() -> [f32; 2] {
        [luminance(0xf2f3f6), luminance(0x18181b)]
    }

    fn reached(look: PartLook, luminance: f32) -> f32 {
        let at_words = look.shade.abs() * (1. - WORDS_IN_SHADE);
        let v = srgb(luminance);
        let shaded = luminance_of(if look.dark_words { v + (1. - v) * at_words } else { v * (1. - at_words) });
        contrast(words()[usize::from(look.dark_words)], shaded)
    }

    fn under(luminance: f32, spread: f32) -> Under {
        Under { luminance: (luminance * 255.).round() as u8, spread: (spread * 255.).round() as u8 }
    }

    #[test]
    fn clear_unless_a_window_is_up_to_it() {
        let looks = [look_of(under(0.01, 0.), words(), 4.5); 3];
        assert_eq!(clear_now(true, false, || looks), Some(looks));
        assert_eq!(clear_now(true, true, || looks), None);
        assert_eq!(clear_now(false, false, || looks), None);
    }

    #[test]
    fn the_words_with_more_contrast_and_as_much_shade_as_they_need() {
        let night = look_of(under(0.005, 0.), words(), 4.5);
        assert!(!night.dark_words && night.shade.abs() < 0.1, "{night:?}");
        let sky = look_of(under(0.8, 0.02), words(), 4.5);
        assert!(sky.dark_words && sky.shade > 0., "{sky:?}");
        assert!(look_of(under(0.21, 0.), words(), 4.5).dark_words);
        assert!(!look_of(under(0.15, 0.), words(), 4.5).dark_words);
        for l in 0..=100 {
            let l = l as f32 / 100.;
            assert!(reached(look_of(under(l, 0.), words(), 4.5), l) >= 4.45, "{l}");
            assert!(reached(look_of(under(l, 0.), words(), 3.), l) >= 2.95, "{l}");
        }
        assert!(look_of(under(0.18, 0.), words(), 3.).shade.abs() < look_of(under(0.18, 0.), words(), 4.5).shade.abs());
        let (calm, busy) = (look_of(under(0.12, 0.), words(), 4.5), look_of(under(0.12, 0.15), words(), 4.5));
        assert!(busy.shade.abs() > calm.shade.abs(), "{calm:?} {busy:?}");
        assert!(reached(busy, 0.27) >= 3.5, "{busy:?}");
    }

    const CEILING: f32 = MOST_SHADE / (1. - WORDS_IN_SHADE);

    #[test]
    fn never_a_band_of_shade() {
        assert!(CEILING <= 0.25, "{CEILING}");
        for l in 0..=50 {
            for spread in 0..=25 {
                let (l, spread) = (l as f32 / 50., spread as f32 / 50.);
                for needed in [3., 4.5] {
                    let look = look_of(under(l, spread), words(), needed);
                    assert!(look.shade.abs() <= CEILING + 1e-4, "{l} {spread} {look:?}");
                }
            }
        }
    }

    /// Bright sky left of `at`, nearly black space to the right.
    fn sky_then_space(at: usize) -> [Under; crate::wallpaper::STRIPS] {
        std::array::from_fn(|i| if i < at { under(0.7, 0.04) } else { under(0.01, 0.01) })
    }

    #[test]
    fn a_part_over_light_and_dark_has_each_thing_in_what_reads_under_it() {
        let strips = sky_then_space(24);
        let span = |from: f32, to: f32| crate::wallpaper::under_span(&strips, from, to);
        let part = look_of(span(0.66, 1.), words(), 4.5);
        assert!(part.shade.abs() <= CEILING + 1e-4, "{part:?}");
        for (from, to) in [(0.66, 0.68), (0.70, 0.72), (0.73, 0.745)] {
            let look = item_look(span(from, to), words(), 3., part);
            assert!(look.dark_words, "{from} {look:?}");
            assert!(look.shade.abs() <= LEAST_SHADE / (1. - WORDS_IN_SHADE) + 1e-4, "{from} {look:?}");
        }
        for (from, to) in [(0.76, 0.78), (0.85, 0.87), (0.97, 0.99)] {
            let look = item_look(span(from, to), words(), 3., part);
            assert!(!look.dark_words, "{from} {look:?}");
            assert!(look.shade.abs() <= LEAST_SHADE / (1. - WORDS_IN_SHADE) + 1e-4, "{from} {look:?}");
        }
    }

    /// `wallpaper::under_bar` on the Endeavour photo, 2880x1800 at 2x.
    fn endeavour() -> [Under; crate::wallpaper::STRIPS] {
        const MEASURED: [(u8, u8); crate::wallpaper::STRIPS] = [
            (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (1, 0), (3, 1), (6, 2), (13, 3), (22, 4), (35, 5),
            (53, 7), (77, 9), (105, 9), (130, 8), (151, 6), (169, 8), (205, 17), (242, 7), (251, 1), (249, 3), (206, 41), (36, 41), (23, 11), (2, 2), (0, 0), (0, 0),
        ];
        MEASURED.map(|(luminance, spread)| Under { luminance, spread })
    }

    #[test]
    fn endeavour_s_space_on_the_right_has_light_icons() {
        let strips = endeavour();
        let width = 1440.;
        let icons = [("clipboard", 1281., 1312.), ("network", 1344., 1374.), ("sound", 1374., 1404.), ("controls", 1405., 1436.)];
        let part = look_of(crate::wallpaper::under_span(&strips, 1270. / width, 1.), words(), 3.);
        for (name, from, to) in icons {
            let under = crate::wallpaper::under_span(&strips, from / width, to / width);
            let look = item_look(under, words(), 3., part);
            assert!(!look.dark_words, "{name} {under:?} {look:?}");
            assert!(reached(look, under.luminance()) >= 3., "{name} {under:?} {look:?}");
        }
        // With the stale open-time width the same icons land over the glow: wrong colour.
        for (name, from, to) in &icons[1..] {
            let under = crate::wallpaper::under_span(&strips, from / 1920., to / 1920.);
            assert!(item_look(under, words(), 3., part).dark_words, "{name} {under:?}");
        }
        for x in (0..1410).step_by(5) {
            let under = crate::wallpaper::under_span(&strips, x as f32 / width, (x + 30) as f32 / width);
            let look = item_look(under, words(), 3., part);
            assert!(reached(look, under.luminance()) >= 3., "{x} {under:?} {look:?}");
        }
    }

    /// The clock on this photo, on the border of both, as the date and the weather widen it.
    #[test]
    fn the_clock_keeps_its_colour_whatever_its_width() {
        let strips = endeavour();
        for half in 2..=12 {
            let half = half as f32 / 100.;
            for off in [-0.01, 0., 0.01] {
                let look = look_of(crate::wallpaper::under_span(&strips, 0.5 - half + off, 0.5 + half + off), words(), 4.5);
                assert!(!look.dark_words, "{half} {off} {look:?}");
            }
        }
    }

    #[test]
    fn things_keep_their_part_colour_where_it_reads() {
        let grey = under(0.19, 0.);
        for dark_words in [true, false] {
            let part = PartLook { dark_words, shade: 0. };
            assert_eq!(item_look(grey, words(), 3., part).dark_words, dark_words);
        }
        assert!(!item_look(under(0.01, 0.), words(), 3., PartLook { dark_words: true, shade: 0.3 }).dark_words);
    }

    #[test]
    fn the_shade_goes_from_dark_to_light_without_a_line() {
        let looks = [look_of(under(0.12, 0.1), words(), 4.5), look_of(under(0.01, 0.), words(), 4.5), look_of(under(0.6, 0.3), words(), 4.5)];
        let steps = shade_strips(&part_marks(looks, SPANS));
        assert!(steps[0] < 0. && steps[SHADE_STRIPS - 1] > 0., "{steps:?}");
        assert!(steps.windows(2).all(|w| (w[1] - w[0]).abs() < 0.04), "{steps:?}");
        let marks = [((0.70, 0.72), CEILING), ((0.72, 0.74), 0.), ((0.74, 0.76), -CEILING)];
        let steps = shade_strips(&marks);
        assert!(steps.windows(2).all(|w| (w[1] - w[0]).abs() < CEILING / 2.), "{steps:?}");
    }

    #[test]
    fn each_thing_is_shaded_all_along_it() {
        let looks = [look_of(under(0.005, 0.), words(), 4.5), look_of(under(0.18, 0.), words(), 4.5), look_of(under(0.8, 0.), words(), 4.5)];
        let marks = part_marks(looks, [(0., 0.4), (0.45, 0.55), (0.8, 1.)]);
        assert_eq!(shade_along(&marks, 0.39), looks[0].shade);
        assert_eq!(shade_along(&marks, 0.5), looks[1].shade);
        assert_eq!(shade_along(&marks, 0.85), looks[2].shade);
        let between = shade_along(&marks, 0.675);
        assert!((between - (looks[1].shade + looks[2].shade) / 2.).abs() < 1e-4, "{between}");
        assert_eq!(shade_along(&[], 0.5), 0.);
    }

    #[test]
    fn clear_and_solid_fade_into_each_other() {
        let mut fade = Fade::settled(false);
        let now = std::time::Instant::now();
        assert_eq!(fade.now(now), 0.);
        fade.towards(true, true);
        let start = fade.at;
        let half = fade.now(start + crate::motion::ms(crate::motion::ENTER / 2));
        assert!(half > 0.6 && half < 1., "{half}");
        assert_eq!(fade.now(start + crate::motion::ms(crate::motion::ENTER)), 1.);
        let mut fade = Fade { solid: true, from: 0., at: now - crate::motion::ms(crate::motion::ENTER) };
        fade.towards(false, true);
        assert!(fade.now(fade.at) > 0.99);
        let mut still = Fade::settled(false);
        still.towards(true, false);
        assert_eq!(still.now(std::time::Instant::now()), 1.);
    }
}
