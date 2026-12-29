//! The panel under a plugin's item in the bar: its name and its view (`plugin_view`). The plugin
//! starts as it opens and stops as it closes.

use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div, rgb};

use crate::look::{color, px, text};
use crate::plugin_files::{self, Plugin};
use crate::plugin_run::Place;
use crate::plugin_view::{self, PluginView};
use crate::surface;

pub const WIDTH: f32 = 340.;
const MARGIN: f32 = 8.;

struct Panel {
    view: Option<Entity<PluginView>>,
    focus: FocusHandle,
    grown: surface::Grown,
    right: f32,
}

impl surface::Grows for Panel {
    fn grown(&mut self) -> &mut surface::Grown {
        &mut self.grown
    }
}

#[derive(Default)]
struct Open(Option<(WindowHandle<Panel>, String)>);
impl Global for Open {}

/// `x`: the press, which it's centred under.
pub fn toggle(id: &str, x: Option<f32>, clicked: bool, cx: &mut App) {
    if let Some((window, was)) = cx.default_global::<Open>().0.take() {
        if was == id && surface::turn_again(Some(window), cx) {
            cx.set_global(Open(Some((window, was))));
            return;
        }
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    let Some(plugin) = plugin_files::all().into_iter().find(|p| p.id == id && p.program.as_ref().is_some_and(|p| p.bar)) else { return };
    open(plugin, x, clicked, Vec::new(), cx);
}

/// Something shared with a plugin: its panel, wherever else it's shown, with that in its lines.
pub fn share(plugin: Plugin, given: Vec<(String, String)>, cx: &mut App) {
    if let Some((window, _)) = cx.default_global::<Open>().0.take() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    open(plugin, None, false, given, cx);
}

fn open(plugin: Plugin, x: Option<f32>, clicked: bool, given: Vec<(String, String)>, cx: &mut App) {
    let id = plugin.id.clone();
    let Some(display) = surface::display_in_use(cx) else { return };
    let right = crate::screen::right_under(crate::screen::of(display.as_ref()).0, x, WIDTH, MARGIN, crate::look::scale());
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("plugin", display.as_ref());
    let view = if given.is_empty() { plugin_view::open(plugin, Place::Panel, cx) } else { plugin_view::open_with(plugin, Place::Panel, given, cx) };
    let shown = view.clone();
    let opened = cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        cx.new(|cx: &mut Context<Panel>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.observe(&shown, |_, _, cx| cx.notify()).detach();
            cx.on_release(|p: &mut Panel, cx| {
                if let Some(view) = p.view.take() {
                    plugin_view::close(view, cx);
                }
            })
            .detach();
            let mut grown = surface::Grown::new(clicked, cx);
            grown.outside = outside;
            Panel { view: Some(shown), focus, grown, right }
        })
    });
    let opened = opened.ok();
    surface::caught_by(outside, opened, cx);
    cx.set_global(Open(opened.map(|w| (w, id))));
}

impl Panel {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.grown.leaving() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" if !event.is_held => self.grown.leave(window, cx),
            _ => {
                surface::along(event, window, cx);
            }
        }
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.view.clone() else { return div().into_any_element() };
        let plugin = view.read(cx).plugin.clone();
        let settings = plugin.program.as_ref().is_some_and(|p| p.settings).then(|| {
            let id = plugin.id.clone();
            surface::icon_button("plugin-settings", "settings", "Settings", cx).on_click(cx.listener(move |this, _, window, cx| {
                this.grown.leave(window, cx);
                crate::niri::open_settings(&format!("plugin:{id}"));
            }))
        });
        let tallest = f32::from(window.viewport_size().height) / crate::look::scale() - 90.;
        let content = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(surface::MODULES_IN))
            .child(surface::words_ground(div().flex().items_center().justify_between().h(px(surface::SMALL)).px(px(4.)).text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(div().min_w_0().child(crate::tip::cut(plugin.name))).children(settings)))
            .child(div().id("plugin-view").max_h(px(tallest)).overflow_y_scroll().child(view));
        let frame = surface::module_panel("plugin", cx);
        let panel = self.grown.panel(frame, content, WIDTH, 0.5, 1., crate::look::Depth::Panel, window);
        div()
            .size_full()
            .flex()
            .justify_end()
            .items_start()
            .pr(px(self.right))
            .pt(px(MARGIN))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family("Geist")
            .child(panel)
            .into_any_element()
    }
}
