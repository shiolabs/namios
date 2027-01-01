//! Building blocks for desktop windows: layer-shell surfaces, panels with their
//! open/close animation and outside-click catcher, and small panel controls.

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{AnyWindowHandle, App, Bounds, Context, FocusHandle, MouseButton, Pixels, PlatformDisplay, Rgba, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, rgb, rgba};
use std::cell::Cell;
use std::rc::Rc;

use crate::motion::{Arrival, Opening};
use crate::niri;
use crate::look::text;

/// Reads `color-scheme` directly: gpui says light until the portal answers, seconds late at login.
pub fn follow_theme(window: &mut Window, _cx: &mut App) {
    fn apply(window: &mut Window, ask: bool) {
        crate::pictures::screen_scale(window.scale_factor());
        let dark = dark_in(window, ask);
        crate::look::color::DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
        crate::component_desktop::set("appearance.dark", dark.to_string());
        crate::settings::tell_gtk3();
        crate::settings::retell_niri();
        window.refresh();
    }
    apply(window, false);
    // Re-read once for all windows, see `scheme_dark`.
    window.observe_window_appearance(|window, _| apply(window, true)).detach();
}

/// Whether it's dark, as every window here has it.
pub fn dark_in(window: &Window, ask: bool) -> bool {
    scheme_dark(ask).unwrap_or_else(|| matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark))
}

/// Re-read on `ask` unless read in the last 300 ms (every window hears the same change).
static KNOWN: std::sync::Mutex<Option<(std::time::Instant, Option<bool>)>> = std::sync::Mutex::new(None);

fn scheme_dark(ask: bool) -> Option<bool> {
    use std::time::{Duration, Instant};
    let mut known = KNOWN.lock().ok()?;
    match *known {
        Some((at, dark)) if !ask || at.elapsed() < Duration::from_millis(300) => dark,
        _ => {
            let said = crate::bounded::text("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"], Duration::from_millis(800));
            let dark = scheme_said_dark(&said);
            *known = Some((Instant::now(), dark));
            dark
        }
    }
}

/// Without a window to hear it: reads the scheme again, and says whether it changed.
pub fn scheme_again() -> bool {
    let was = crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let Some(dark) = scheme_dark(true) else { return false };
    crate::look::color::DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
    crate::component_desktop::set("appearance.dark", dark.to_string());
    was != dark
}

/// dconf lags a moment behind a scheme we just set.
pub fn scheme_is(dark: bool) {
    if let Ok(mut known) = KNOWN.lock() {
        *known = Some((std::time::Instant::now(), Some(dark)));
    }
}

fn scheme_said_dark(said: &str) -> Option<bool> {
    match said.trim().trim_matches('\'') {
        "prefer-dark" => Some(true),
        "prefer-light" | "default" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn the_colour_scheme_read() {
    assert_eq!(scheme_said_dark("'prefer-dark'\n"), Some(true));
    assert_eq!(scheme_said_dark("'default'\n"), Some(false));
    assert_eq!(scheme_said_dark("'prefer-light'"), Some(false));
    assert_eq!(scheme_said_dark(""), None);
}

/// From the output name: gpui's scaled positions don't match niri's.
pub fn output_id(name: &str) -> uuid::Uuid {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, name.as_bytes())
}

pub fn display_in_use(cx: &App) -> Option<Rc<dyn PlatformDisplay>> {
    let displays = cx.displays();
    let id = niri::focused_output().map(|name| output_id(&name));
    displays.iter().find(|d| d.uuid().ok() == id && id.is_some()).or(displays.first()).cloned()
}

pub fn said<T>(what: &str, opened: gpui::Result<T>) -> gpui::Result<T> {
    if let Err(e) = &opened {
        eprintln!("nami-desktop: couldn't open {what}: {e:#}");
    }
    opened
}

/// Exclusive keyboard; the caller closes it on Escape or an outside click.
pub fn over_screen(namespace: &str, display: &dyn PlatformDisplay) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(beside_keyboard(display))),
        titlebar: None,
        focus: true,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: format!("nami-desktop:{namespace}"),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Also over the bar and dock, so modal dimming leaves no edge undimmed. Not over the on-screen
/// keyboard, which types into it: then it takes the room the keyboard leaves.
pub fn over_all(namespace: &str, display: &dyn PlatformDisplay) -> WindowOptions {
    let mut options = over_screen(namespace, display);
    if let WindowKind::LayerShell(shell) = &mut options.kind {
        shell.exclusive_zone = (!crate::keyboard::shown()).then_some(gpui::px(-1.));
    }
    options
}

/// The screen, without the on-screen keyboard's part of it.
fn beside_keyboard(display: &dyn PlatformDisplay) -> gpui::Bounds<gpui::Pixels> {
    let mut all = display.bounds();
    if crate::keyboard::shown() {
        all.size.height -= crate::keyboard::high(all.size.width);
    }
    all
}

/// The windows of `over_screen`, each with whether it's over the bar too, for the on-screen
/// keyboard to take its room from.
#[derive(Default)]
struct OverScreen(Vec<(gpui::AnyWindowHandle, bool)>);
impl gpui::Global for OverScreen {}

/// In a window of `over_all`, as it opens: it follows the theme, and stays clear of the on-screen
/// keyboard, which can come and go while it's open.
pub fn opened_over_all(window: &mut Window, cx: &mut App) {
    follow_theme(window, cx);
    cx.default_global::<OverScreen>().0.push((window.window_handle(), true));
}

/// The same in a window of `over_screen`.
pub fn opened_over_screen(window: &mut Window, cx: &mut App) {
    follow_theme(window, cx);
    cx.default_global::<OverScreen>().0.push((window.window_handle(), false));
}

/// The on-screen keyboard came or went.
pub fn keyboard_changed(cx: &mut App) {
    cx.defer(|cx| {
        let shown = crate::keyboard::shown();
        let mut windows = std::mem::take(&mut cx.default_global::<OverScreen>().0);
        windows.retain(|(w, over_bar)| {
            let told = w.update(cx, |_, window, cx| {
                if *over_bar {
                    window.set_exclusive_zone(gpui::px(if shown { 0. } else { -1. }));
                }
                // (Their size is ours to say.)
                if let Some(display) = window.display(cx) {
                    window.resize(beside_keyboard(display.as_ref()).size);
                }
            });
            told.is_ok()
        });
        cx.default_global::<OverScreen>().0.append(&mut windows);
    });
}

pub const DIM: u32 = 0x00000047;

/// Where along a panel `width` wide and `right` from the screen's right edge what opened it is, 0
/// to 1: it grows from there and goes back there. `x` as the pointer has it, the rest unscaled.
pub fn grows_from(x: Option<f32>, screen: f32, right: f32, width: f32, otherwise: f32) -> f32 {
    let scale = crate::look::scale();
    x.map_or(otherwise, |x| ((x / scale - (screen / scale - right - width)) / width).clamp(0., 1.))
}

pub const RADIUS: f32 = crate::look::shape::PANEL;

/// A panel that's opened from the bar: at its edge, this far from it.
pub fn by_the_bar(d: gpui::Div, margin: f32) -> gpui::Div {
    let margin = crate::look::px(margin);
    if crate::bar::at_bottom() { d.items_end().pb(margin) } else { d.items_start().pt(margin) }
}

/// With glass on, only the panel takes the pointer. Clicks inside don't propagate.
pub fn panel(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    panel_round(id, RADIUS, cx)
}

/// The blur region follows `radius`.
pub fn panel_round(id: &'static str, radius: f32, cx: &App) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .children(glass_region(radius, cx))
        .rounded(crate::look::round(radius))
        .border_1()
        .border_color(crate::look::glass_line())
        .bg(panel_fill(cx))
        .shadow(crate::look::material(crate::look::Depth::Panel))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Frame scales intact while content is revealed; reversible mid-animation.
/// Clicks fall through while closing.
pub struct Grown {
    pub opening: Opening,
    /// `None` before the first frame.
    tall: Rc<Cell<Option<f32>>>,
    /// Made click-through while closing.
    pub outside: Option<WindowHandle<Outside>>,
    /// Released while closing.
    keys: Keys,
}

impl Grown {
    /// `clicked`: opened by a click (else by a key).
    pub fn new(clicked: bool, cx: &App) -> Grown {
        // Keys open instantly.
        Grown::as_it(Arrival::of(clicked, cx))
    }

    /// A menu's: it fades and doesn't grow, as every menu in an app does.
    pub fn menu(clicked: bool, cx: &App) -> Grown {
        Grown::as_it(if clicked && !cx.reduce_motion() { Arrival::Fades } else { Arrival::AtOnce })
    }

    fn as_it(how: Arrival) -> Grown {
        Grown { opening: Opening::new(how), tall: Rc::new(Cell::new(None)), outside: None, keys: Keys::default() }
    }

    pub fn leaving(&self) -> bool {
        self.opening.leaving()
    }

    /// Removes the window at once if opened by a key.
    pub fn leave(&mut self, window: &mut Window, cx: &mut App) {
        if self.opening.leaving() {
            return;
        }
        if self.opening.leave() {
            window.remove_window();
            return;
        }
        step_aside(self.outside, true, cx);
        window.set_input_region(Some(&[]));
        self.keys.follow(true, window, cx);
        window.refresh();
    }

    pub fn come_back(&mut self, window: &mut Window, cx: &mut App) {
        if !self.opening.leaving() {
            return;
        }
        self.opening.come_back();
        step_aside(self.outside, false, cx);
        if !glass(cx) {
            window.set_input_region(None);
        }
        self.keys.follow(false, window, cx);
        window.refresh();
    }

    /// `from`: opener's position along the panel (0..1); `align`: parent's (0, 0.5, 1).
    /// Removes the window once fully closed.
    #[allow(clippy::too_many_arguments)]
    pub fn panel(&mut self, frame: gpui::Stateful<gpui::Div>, content: gpui::Div, width: f32, from: f32, align: f32, depth: crate::look::Depth, window: &mut Window) -> gpui::AnyElement {
        use crate::look::px;
        let shown = self.opening.step();
        if shown.gone {
            window.remove_window();
            return div().into_any_element();
        }
        if shown.moving {
            window.request_animation_frame();
        }
        let p = shown.open;
        let grows = self.opening.grows();
        // Growing, it's solid from the middle on: longer, its text is read through what's behind.
        let seen = if grows { (p * 2.).min(1.) } else { p };
        // With blur, the blur shows at once, so start at half opacity.
        let (wide, tall, rise) = if grows { (0.94 + 0.06 * p, 0.90 + 0.10 * p, if crate::bar::at_bottom() { 4. } else { -4. } * (1. - p)) } else { (1., 1., 0.) };

        let w = width * wide;
        let measured = self.tall.clone();
        let content = content
            .flex_none()
            .w(px(width))
            .ml(px(-(width - w) * from))
            .relative()
            .child(canvas(move |bounds, _, _| measured.set(Some(f32::from(bounds.size.height))), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        let height = self.tall.get().filter(|_| tall < 1.).map(|h| gpui::px(h * tall));
        // Closing drops the blur at once, so fade fully out.
        (if grows { crate::look::materialize(frame, seen, depth) } else { crate::look::fade(frame, p, depth) })
            .when(self.opening.leaving(), |d| d.opacity(seen))
            .w(px(w))
            .when_some(height, |d, h| d.h(h))
            .flex()
            .flex_col()
            .overflow_hidden()
            .left(px((from - align) * (width - w)))
            .top(px(rise))
            .child(content)
            // Click-through regardless of the blur region.
            .when(self.opening.leaving(), |d| d.child(canvas(|_, _, _| (), |_, _, window, _| window.set_input_region(Some(&[]))).absolute().size_0()))
            .into_any_element()
    }
}

/// Released when closing starts so late keys reach the window below; re-taken on reopen.
#[derive(Default)]
pub struct Keys {
    gone: bool,
    /// Restored on reopen.
    focused: Option<FocusHandle>,
}

impl Keys {
    pub fn follow(&mut self, leaving: bool, window: &mut Window, cx: &mut App) {
        let Some(keys) = keys_now(leaving, !self.gone) else { return };
        window.set_keyboard_interactivity(keys);
        self.gone = leaving;
        if leaving {
            // So no control reacts to keys meanwhile.
            self.focused = window.focused(cx);
            window.blur(cx);
        } else if let Some(focused) = self.focused.take() {
            window.focus(&focused, cx);
        }
    }
}

/// `None` mode on close, `Exclusive` on reopen, else no change.
pub fn keys_now(leaving: bool, has: bool) -> Option<KeyboardInteractivity> {
    match (leaving, has) {
        (true, true) => Some(KeyboardInteractivity::None),
        (false, false) => Some(KeyboardInteractivity::Exclusive),
        _ => None,
    }
}

pub trait Grows: gpui::Render + 'static {
    fn grown(&mut self) -> &mut Grown;
}

/// Closes it, or reverses a close in progress. Returns whether it existed.
pub fn turn_again<T: Grows>(open: Option<WindowHandle<T>>, cx: &mut App) -> bool {
    let Some(open) = open else { return false };
    open.update(cx, |this, window, cx| {
        let grown = this.grown();
        if grown.leaving() {
            grown.come_back(window, cx);
        } else {
            grown.leave(window, cx);
        }
    })
    .is_ok()
}

/// Opening one bar panel closes the previous: the bar isn't "outside".
pub fn caught_by<T: Grows>(outside: Option<WindowHandle<Outside>>, opened: Option<WindowHandle<T>>, cx: &mut App) {
    let leave = opened.map(|w| {
        Rc::new(move |cx: &mut App| {
            let _ = w.update(cx, |this, window, cx| this.grown().leave(window, cx));
        }) as Rc<dyn Fn(&mut App)>
    });
    if let (Some(w), Some(leave)) = (opened, leave.clone()) {
        let w: AnyWindowHandle = w.into();
        if let Some((was, leave_was)) = cx.default_global::<BarPanel>().0.replace((w, leave)) {
            if was != w {
                leave_was(cx);
            }
        }
    }
    caught_then(outside, opened.map(Into::into), leave, cx);
}

#[derive(Default)]
struct BarPanel(Option<(AnyWindowHandle, Rc<dyn Fn(&mut App)>)>);
impl gpui::Global for BarPanel {}

/// For large centred sheets: deeper shadow.
pub fn sheet_round(id: &'static str, radius: f32, cx: &App) -> gpui::Stateful<gpui::Div> {
    panel_round(id, radius, cx).shadow(crate::look::material(crate::look::Depth::Sheet))
}

/// Height and corner radius.
pub const SMALL: f32 = 28.;
pub const SMALL_RADIUS: f32 = crate::look::shape::ROW;

/// `on_click` also fires on Enter.
pub fn small_button(id: impl Into<gpui::ElementId>, what: impl Into<gpui::SharedString>, cx: &App) -> gpui::Stateful<gpui::Div> {
    use crate::look::Stop;
    small_look(id, what).stop(cx)
}

/// Without Tab handling, for callers that manage focus.
pub fn icon_button_look(id: impl Into<gpui::ElementId>, icon: &str, what: impl Into<gpui::SharedString>) -> gpui::Stateful<gpui::Div> {
    use crate::look::{color, px};
    use crate::tip::Tip;
    let what = what.into();
    small_look(id, what.clone()).w(px(SMALL)).child(crate::icons::glyph(icon, 16., color::text())).tip(what)
}

/// Works on glass and solid alike.
pub fn well(alpha: u32) -> Rgba {
    rgba((crate::look::color::text() << 8) | alpha)
}

fn small_look(id: impl Into<gpui::ElementId>, what: impl Into<gpui::SharedString>) -> gpui::Stateful<gpui::Div> {
    small_shape(id, what).hover(|s| s.bg(well(0x14)))
}

/// Without what the pointer changes, which an element takes only once.
fn small_shape(id: impl Into<gpui::ElementId>, what: impl Into<gpui::SharedString>) -> gpui::Stateful<gpui::Div> {
    use crate::look::px;
    div()
        .id(id)
        .h(px(SMALL))
        .min_w(px(SMALL))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(crate::look::round(SMALL_RADIUS))
        .cursor_pointer()
        .active(|s| s.bg(well(0x26)))
        .role(gpui::Role::Button)
        .aria_label(what)
}

/// `what`: accessible label and tooltip.
pub fn icon_button(id: impl Into<gpui::ElementId>, icon: &str, what: impl Into<gpui::SharedString>, cx: &App) -> gpui::Stateful<gpui::Div> {
    use crate::look::Stop;
    icon_button_look(id, icon, what).stop(cx)
}

pub fn word_button(id: impl Into<gpui::ElementId>, label: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    use crate::look::{Stop as _, color, px};
    small_shape(id, label)
        .stop(cx)
        .px(px(10.))
        .text_size(px(text::META))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(color::muted()))
        .hover(|s| s.bg(well(0x14)).text_color(rgb(color::text())))
        .child(label)
}

/// Centred at its tallest so the field stays put as it grows.
pub fn middle_top(window: &Window, height: f32) -> Pixels {
    use crate::look::px;
    ((window.viewport_size().height - px(height)) / 2.).max(px(24.))
}

/// Returns whether the key was one of them.
pub fn along(event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
    match (event.keystroke.key.as_str(), event.keystroke.modifiers.shift) {
        ("tab", false) | ("down", _) => window.focus_next(cx),
        ("tab", true) | ("up", _) => window.focus_prev(cx),
        _ => return false,
    }
    true
}

pub fn glass(cx: &App) -> bool {
    cx.global::<crate::settings::Now>().0.read(cx).material().on()
}

pub fn panel_fill(_cx: &App) -> Rgba {
    crate::look::frosted(crate::look::color::panel(), crate::look::Pane::Panel)
}

/// With Glass, nearly clear: niri's glass (desktop/niri/24) refracts its edges.
pub fn dock_fill(cx: &App) -> Rgba {
    let now = cx.global::<crate::settings::Now>().0.read(cx);
    if !now.lens.on() {
        return panel_fill(cx);
    }
    let dark = crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    gpui::rgba((crate::look::color::panel() << 8) | now.lens.clear(dark))
}

pub fn dock_border(_cx: &App) -> Rgba {
    crate::look::glass_line()
}

/// With Glass, as clear as the Dock: put text on it via `words_ground`.
pub fn module_ground() -> Rgba {
    crate::look::frosted(crate::look::color::controls_ground(), crate::look::Pane::Controls)
}

/// With Glass, adds a soft backing so text stays legible.
pub fn words_ground(el: impl IntoElement) -> gpui::Div {
    div().when_some(crate::look::words_ground(), |d, fill| d.rounded(crate::look::px(crate::look::shape::MODULE)).bg(fill)).child(el)
}

/// Roughly concentric with modules inset by `MODULES_IN`.
pub fn module_panel(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    panel_round(id, crate::look::shape::CONTROLS, cx).bg(module_ground())
}

pub const MODULES_IN: f32 = 10.;

/// Height, content, focus and click are the caller's.
pub fn list_row(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    use crate::look::{Press, color, px};
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.bg(color::row_hover()))
}

pub fn section(title: impl Into<gpui::SharedString>) -> gpui::Div {
    use crate::look::{color, px};
    let title = title.into();
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(10.))
        .text_size(px(text::META))
        .text_color(rgb(color::muted()))
        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
}

pub fn foot() -> gpui::Div {
    use crate::look::{color, px};
    div().flex().flex_col().pt(px(6.)).border_t_1().border_color(color::hairline())
}

/// Focusable with Tab.
pub fn foot_row(id: &'static str, label: impl Into<gpui::SharedString>, keys: Option<String>, cx: &App) -> gpui::Stateful<gpui::Div> {
    use crate::look::{Stop, color, px};
    let label = label.into();
    list_row(id)
        .h(px(32.))
        .justify_between()
        .text_color(rgb(color::text()))
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .stop(cx)
        .child(label)
        .when_some(keys, |d, keys| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(keys)))
}

/// Display only; the parent handles the press.
pub fn switch(id: impl Into<gpui::SharedString>, on: bool) -> gpui::Div {
    crate::look::switch_drawn(id.into(), on, well(0x2e))
}

/// niri blurs where a surface accepts input, so this is both input and blur region.
pub fn rounded(bounds: Bounds<Pixels>, radius: f32) -> Vec<Bounds<Pixels>> {
    crate::look::rounded_region(bounds, radius)
}

/// Call with `.relative()`.
pub fn glass_region(radius: f32, cx: &App) -> Option<impl IntoElement> {
    glass(cx).then(|| canvas(move |bounds, window, _| window.set_input_region(Some(&rounded(bounds, crate::look::corner(radius)))), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
}

/// Under a blurred panel, which only takes input where it is.
pub struct Outside {
    panel: Option<AnyWindowHandle>,
    /// Run on an outside click instead of closing the panel.
    instead: Option<Rc<dyn Fn(&mut App)>>,
}

/// Opened before the panel so it's below. `None` without blur: the panel covers the screen.
pub fn catch_outside(display: &dyn PlatformDisplay, cx: &mut App) -> Option<WindowHandle<Outside>> {
    if !glass(cx) {
        return None;
    }
    catch_outside_always(display, cx)
}

/// For panels only as big as their content.
pub fn catch_outside_always(display: &dyn PlatformDisplay, cx: &mut App) -> Option<WindowHandle<Outside>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(display.bounds())),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:outside".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, |_, cx| cx.new(|_| Outside { panel: None, instead: None })).ok()
}

pub fn step_aside(outside: Option<WindowHandle<Outside>>, aside: bool, cx: &mut App) {
    if let Some(outside) = outside {
        let _ = outside.update(cx, |_, window, _| window.set_input_region(if aside { Some(&[]) } else { None }));
    }
}

pub fn caught(outside: Option<WindowHandle<Outside>>, panel: Option<AnyWindowHandle>, cx: &mut App) {
    caught_then(outside, panel, None, cx);
}

/// The panel then manages the catcher.
pub fn caught_then(outside: Option<WindowHandle<Outside>>, panel: Option<AnyWindowHandle>, instead: Option<Rc<dyn Fn(&mut App)>>, cx: &mut App) {
    let Some(outside) = outside else { return };
    let _ = outside.update(cx, |this, window, cx| {
        this.panel = panel;
        this.instead = instead;
        let Some(panel) = panel else {
            window.remove_window();
            return;
        };
        cx.spawn_in(window, async move |_, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                let there = cx.update(|_, cx| panel.update(cx, |_, _, _| ()).is_ok()).unwrap_or(false);
                if !there {
                    let _ = cx.update(|window, _| window.remove_window());
                    return;
                }
            }
        })
        .detach();
    });
}

impl Render for Outside {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
            if let Some(instead) = this.instead.clone() {
                instead(cx);
                return;
            }
            if let Some(panel) = this.panel {
                let _ = panel.update(cx, |_, window, _| window.remove_window());
            }
            window.remove_window();
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{Arrival, Opening};

    fn has(opening: &Opening, has: &mut bool) -> Option<KeyboardInteractivity> {
        let change = keys_now(opening.leaving(), *has);
        if let Some(keys) = change {
            *has = keys != KeyboardInteractivity::None;
        }
        change
    }

    #[test]
    fn a_panel_lets_go_of_the_keys_as_it_goes() {
        let mut opening = Opening::new(Arrival::Grows);
        let mut keys = true;
        assert_eq!(has(&opening, &mut keys), None);
        opening.step_by(0.1);
        assert!(!opening.leave());
        assert!(opening.step_by(0.016).open > 0.5);
        assert_eq!(has(&opening, &mut keys), Some(KeyboardInteractivity::None));
        opening.step_by(0.016);
        assert_eq!(has(&opening, &mut keys), None);
        assert!(!keys);
    }

    #[test]
    fn opened_again_as_it_goes_it_has_them_back() {
        let mut opening = Opening::new(Arrival::Grows);
        let mut keys = true;
        opening.step_by(0.3);
        opening.leave();
        opening.step_by(0.05);
        assert_eq!(has(&opening, &mut keys), Some(KeyboardInteractivity::None));
        opening.come_back();
        assert_eq!(has(&opening, &mut keys), Some(KeyboardInteractivity::Exclusive));
        assert_eq!(has(&opening, &mut keys), None);
        assert!(keys);
        opening.leave();
        assert_eq!(has(&opening, &mut keys), Some(KeyboardInteractivity::None));
    }

    #[test]
    fn with_reduce_motion_too() {
        let mut opening = Opening::new(Arrival::Fades);
        let mut keys = true;
        opening.step_by(0.2);
        opening.leave();
        assert_eq!(has(&opening, &mut keys), Some(KeyboardInteractivity::None));
    }
}
