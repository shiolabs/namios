//! Keyboard navigation of the bar (`nami-desktop menu-bar`). The bar takes no keys, so a thin
//! surface covers it while this mode is active.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, BorderStyle, Bounds, Context, FocusHandle, Global, KeyDownEvent, MouseButton, Pixels, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, outline, size};

use crate::look::{color, px};

/// The action gets its x position on screen, so a menu can open under it.
#[derive(Clone)]
pub struct Item {
    pub name: gpui::SharedString,
    pub bounds: Bounds<Pixels>,
    pub press: Rc<dyn Fn(f32, &mut App)>,
}

thread_local! {
    /// Per output, in order along the bar.
    static ITEMS: RefCell<HashMap<String, Vec<Item>>> = RefCell::new(HashMap::new());
}

pub fn start(output: &str) {
    ITEMS.with(|items| items.borrow_mut().insert(output.to_string(), Vec::new()));
}

pub fn drawn(output: &str, item: Item) {
    ITEMS.with(|items| {
        let mut items = items.borrow_mut();
        let list = items.entry(output.to_string()).or_default();
        list.retain(|i| !(i.name == item.name && i.bounds.origin == item.bounds.origin));
        list.push(item);
        list.sort_by(|a, b| a.bounds.left().partial_cmp(&b.bounds.left()).unwrap_or(std::cmp::Ordering::Equal));
    });
}

pub fn mark(output: String, name: impl Into<gpui::SharedString>, press: Rc<dyn Fn(f32, &mut App)>) -> impl IntoElement {
    let name = name.into();
    canvas(move |bounds, _, _| drawn(&output, Item { name, bounds, press: press.clone() }), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

fn items_of(output: &str) -> Vec<Item> {
    ITEMS.with(|items| {
        let items = items.borrow();
        items.get(output).cloned().filter(|l| !l.is_empty()).or_else(|| items.values().find(|l| !l.is_empty()).cloned()).unwrap_or_default()
    })
}

pub struct BarKeys {
    output: String,
    at: usize,
    focus: FocusHandle,
}

#[derive(Default)]
struct Open(Option<WindowHandle<BarKeys>>);
impl Global for Open {}

/// For tests/vm-quick.sh, in `$XDG_RUNTIME_DIR/nami-desktop-bar-keys`.
fn note(said: &str) {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-bar-keys"), format!("{said}\n"));
    }
}

pub fn toggle(cx: &mut App) {
    if let Some(window) = cx.default_global::<Open>().0.take() {
        if window.update(cx, |_, window, _| window.remove_window()).is_ok() {
            return;
        }
    }
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    let output = crate::niri::focused_output().unwrap_or_default();
    if items_of(&output).is_empty() {
        return;
    }
    let screen = display.bounds();
    let outside = crate::surface::catch_outside_always(display.as_ref(), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(screen.origin, size(screen.size.width, px(crate::bar::HEIGHT))))),
        titlebar: None,
        focus: true,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:bar-keys".into(),
            layer: Layer::Overlay,
            anchor: crate::bar::anchor(),
            exclusive_zone: Some(px(-1.)),
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            ..Default::default()
        }),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let keys = BarKeys { output, at: 0, focus };
            keys.say();
            keys
        })
    });
    crate::surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(Open(opened.ok()));
}

impl Drop for BarKeys {
    fn drop(&mut self) {
        note("on=none");
    }
}

impl BarKeys {
    fn say(&self) {
        let items = items_of(&self.output);
        note(&format!("on={}", items.get(self.at).map_or("none", |i| i.name.as_ref())));
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let items = items_of(&self.output);
        let n = items.len();
        if n == 0 {
            window.remove_window();
            return;
        }
        let shift = e.keystroke.modifiers.shift;
        match e.keystroke.key.as_str() {
            "right" => self.at = (self.at + 1) % n,
            "left" => self.at = (self.at + n - 1) % n,
            "tab" if shift => self.at = (self.at + n - 1) % n,
            "tab" => self.at = (self.at + 1) % n,
            "home" => self.at = 0,
            "end" => self.at = n - 1,
            "enter" | "space" | "down" | "kp_enter" => {
                let item = items[self.at.min(n - 1)].clone();
                // What it opened takes the keyboard now.
                window.remove_window();
                let x = f32::from(item.bounds.left());
                cx.defer(move |cx| (item.press)(x, cx));
                return;
            }
            "escape" => {
                window.remove_window();
                return;
            }
            _ => return,
        }
        self.say();
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for BarKeys {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = items_of(&self.output);
        let ring = items.get(self.at).map(|i| i.bounds);
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
            .on_mouse_down(MouseButton::Right, |_, window, _| window.remove_window())
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let Some(at) = ring else { return };
                        let ring_at = at.dilate(gpui::px(2.));
                        window.paint_quad(outline(ring_at, color::ring(), BorderStyle::Solid).border_widths(gpui::px(2.)).corner_radii(px(9.)));
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}
