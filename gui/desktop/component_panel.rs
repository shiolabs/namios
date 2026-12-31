//! The panel under a component's item in the bar: its name and its view (`component_view`). The component
//! starts as it opens and stops as it closes.

use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div, rgb};

use crate::look::{color, px, text};
use crate::component_files::{self, Component};
use crate::component_run::Place;
use crate::component_view::{self, ComponentView};
use crate::surface;

pub const WIDTH: f32 = 340.;
const MARGIN: f32 = 8.;

struct Panel {
    view: Option<Entity<ComponentView>>,
    focus: FocusHandle,
    grown: surface::Grown,
    right: f32,
    shown: Option<Shown>,
}

/// One a command shows (`nami desktop show`): who it's from, and where its answer goes.
#[derive(Clone)]
struct Shown {
    from: String,
    /// The file, if it could stay as a component.
    keeps: Option<String>,
    kept: bool,
    reply: std::rc::Rc<std::cell::RefCell<Option<std::os::unix::net::UnixStream>>>,
}

impl Shown {
    fn says(&self, answer: serde_json::Value) {
        if let Some(to) = self.reply.borrow_mut().take() {
            crate::api::send(to, serde_json::json!({ "ok": answer }));
        }
    }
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
    let Some(component) = component_files::all().into_iter().find(|p| p.id == id && p.program.as_ref().is_some_and(|p| p.panel())) else { return };
    open(component, x, clicked, Vec::new(), None, cx);
}

/// Something shared with a component: its panel, wherever else it's shown, with that in its lines.
pub fn share(component: Component, given: Vec<(String, String)>, cx: &mut App) {
    if let Some((window, _)) = cx.default_global::<Open>().0.take() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    open(component, None, false, given, None, cx);
}

/// What a command shows, until it's answered or closed, or the command ends.
pub fn show(text: &str, pictures: component_files::Pictures, from: &str, reply: std::os::unix::net::UnixStream, cx: &mut App) {
    let (component, keeps) = match component_files::shown(text, pictures) {
        Ok(p) => p,
        Err(why) => {
            let mut said = crate::api::error("invalid_file", why);
            said["error"]["hint"] = "Nothing was shown. `nami component functions` lists what a view can call.".into();
            return crate::api::send(reply, said);
        }
    };
    // One open panel isn't taken away from under the pointer for another command's.
    let was = cx.default_global::<Open>().0.clone().filter(|(_, id)| id.starts_with(".shown-"));
    if was.is_some_and(|(w, _)| w.update(cx, |_, _, _| ()).is_ok()) {
        return crate::api::send(reply, crate::api::error("conflict", "Something else is shown now."));
    }
    if let Some((window, _)) = cx.default_global::<Open>().0.take() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    let id = component.id.clone();
    let gone = reply.try_clone();
    let shown = Shown { from: from.chars().filter(|c| !c.is_control()).take(40).collect(), keeps: keeps.then(|| text.to_string()), kept: false, reply: std::rc::Rc::new(std::cell::RefCell::new(Some(reply))) };
    open(component, None, false, Vec::new(), Some(shown.clone()), cx);
    if cx.default_global::<Open>().0.is_none() {
        return shown.says(serde_json::json!({ "answer": null }));
    }
    // The command sends nothing more: reading ends as it does.
    let Ok(mut gone) = gone else { return };
    let (say, mut heard) = futures::channel::mpsc::unbounded::<()>();
    std::thread::spawn(move || {
        let _ = gone.set_read_timeout(None);
        let _ = std::io::Read::read(&mut gone, &mut [0u8; 1]);
        let _ = say.unbounded_send(());
    });
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        heard.next().await;
        let _ = cx.update(|cx| leave(&id, cx));
    })
    .detach();
}

/// Closes the one with this name, if it's the one that's open.
fn leave(id: &str, cx: &mut App) {
    if let Some((window, _)) = cx.default_global::<Open>().0.clone().filter(|(_, was)| was == id) {
        let _ = window.update(cx, |panel, window, cx| panel.grown.leave(window, cx));
    }
}

fn open(component: Component, x: Option<f32>, clicked: bool, given: Vec<(String, String)>, shown_by: Option<Shown>, cx: &mut App) {
    let id = component.id.clone();
    let Some(display) = surface::display_in_use(cx) else { return };
    let right = crate::screen::right_under(crate::screen::of(display.as_ref()).0, x, WIDTH, MARGIN, crate::look::scale());
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("component", display.as_ref());
    let view = if let Some(s) = shown_by.clone() {
        let id = id.clone();
        cx.new(|cx| {
            let mut v = ComponentView::new(component, Place::Panel, None, Vec::new(), cx);
            v.reply = Some(std::rc::Rc::new(move |answer, cx| {
                s.says(serde_json::json!({ "answer": answer }));
                // (It's told from the view, which the panel holds.)
                let id = id.clone();
                cx.defer(move |cx| leave(&id, cx));
            }));
            v
        })
    } else if given.is_empty() { component_view::open(component, Place::Panel, cx) } else { component_view::open_with(component, Place::Panel, given, cx) };
    let shown = view.clone();
    let opened = cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        cx.new(|cx: &mut Context<Panel>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.observe(&shown, |_, _, cx| cx.notify()).detach();
            cx.on_release(|p: &mut Panel, cx| {
                let Some(view) = p.view.take() else { return };
                match p.shown.take() {
                    // Nothing of it is kept, what was typed neither.
                    Some(s) => {
                        s.says(serde_json::json!({ "answer": null }));
                        let _ = std::fs::remove_dir_all(crate::component_run::data_folder(&view.read(cx).component.id));
                    }
                    None => component_view::close(view, cx),
                }
            })
            .detach();
            let mut grown = surface::Grown::new(clicked, cx);
            grown.outside = outside;
            Panel { view: Some(shown), focus, grown, right, shown: shown_by }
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
            // (Escape closes the panel, whatever is in it.)
            key if self.view.as_ref().is_some_and(|v| v.update(cx, |v, cx| v.key(key, cx))) => {}
            _ => {
                surface::along(event, window, cx);
            }
        }
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.view.clone() else { return div().into_any_element() };
        let component = view.read(cx).component.clone();
        let settings = component.program.as_ref().is_some_and(|p| p.settings).then(|| {
            let id = component.id.clone();
            surface::icon_button("component-settings", "settings", "Settings", cx).on_click(cx.listener(move |this, _, window, cx| {
                this.grown.leave(window, cx);
                crate::niri::open_settings(&format!("component:{id}"));
            }))
        });
        let tallest = f32::from(window.viewport_size().height) / crate::look::scale() - 90.;
        let shown_name = component.name.to_string();
        let shown_pictures = component.program.as_ref().map(|p| p.pictures.clone()).unwrap_or_default();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(surface::MODULES_IN))
            .child(surface::words_ground(div().flex().items_center().justify_between().h(px(surface::SMALL)).px(px(4.)).text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(div().min_w_0().child(crate::tip::cut(component.name))).children(settings)))
            .child(div().id("component-view").max_h(px(tallest)).overflow_y_scroll().child(view))
            .children(self.shown.as_ref().map(|s| {
                let keep = s.keeps.clone().map(|text| {
                    let (name, pictures) = (shown_name.clone(), shown_pictures.clone());
                    surface::word_button("component-keep", if s.kept { "Kept" } else { "Keep" }, cx).when(!s.kept, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            let Some(s) = this.shown.as_mut() else { return };
                            match component_files::keep(&name, &text, &pictures) {
                                Ok(id) => {
                                    let mut on = cx.global::<crate::settings::Now>().0.read(cx).components.clone();
                                    on.push(id);
                                    crate::settings::set(&["namios", "components"], serde_json::json!(on));
                                    s.kept = true;
                                }
                                Err(e) => eprintln!("nami-desktop: {name} couldn't be kept: {e}"),
                            }
                            cx.notify();
                        }))
                    })
                });
                div().flex().items_center().justify_between().min_h(px(surface::SMALL)).px(px(4.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(format!("Shown by {}", s.from))).children(keep)
            }));
        let frame = surface::module_panel("component", cx);
        let panel = self.grown.panel(frame, content, WIDTH, 0.5, 1., crate::look::Depth::Panel, window);
        div()
            .size_full()
            .flex()
            .justify_end()
            .map(|d| surface::by_the_bar(d, MARGIN))
            .pr(px(self.right))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(panel)
            .into_any_element()
    }
}
