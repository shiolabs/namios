//! The new-display prompt: asks what it should show, then runs `/etc/namios/screens <choice>`.

use gpui::prelude::*;
use crate::look::Press;
use gpui::{App, Context, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div, rgb, rgba};
use crate::look::px;

use crate::look::color;
use crate::look::text;
use crate::surface;

pub const CHOICES: [(&str, &str, &str); 4] = [
    ("mirror", "Mirror", "Both displays show the same thing."),
    ("extend", "Extend", "Use both displays as one desktop."),
    ("external", "External Display Only", "The built-in display turns off."),
    ("internal", "Built-in Display Only", "The external display turns off."),
];

pub struct Asking {
    question: String,
    selected: usize,
    focus: FocusHandle,
}

#[derive(Default)]
struct Open(Option<WindowHandle<Asking>>);
impl Global for Open {}

pub fn ask(question: &str, cx: &mut App) {
    let question = question.to_string();
    if let Some(window) = cx.default_global::<Open>().0.clone() {
        let q = question.clone();
        if window.update(cx, |this, _, cx| { this.question = q; cx.notify(); }).is_ok() {
            return;
        }
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = crate::surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_all("screens", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_all(window, cx);
        cx.new(|cx: &mut Context<Asking>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Asking { question, selected: 0, focus }
        })
    });
    crate::surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(Open(opened.ok()));
}

impl Asking {
    fn choose(&self, index: usize, window: &mut Window) {
        crate::bounded::go(std::process::Command::new("/etc/namios/screens").arg(CHOICES[index].0));
        window.remove_window();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            // A held-Esc repeat that just closed something else would close this too.
            "escape" if event.is_held => {}
            "escape" => window.remove_window(),
            "enter" => self.choose(self.selected, window),
            "down" | "right" | "tab" => {
                self.selected = (self.selected + 1) % CHOICES.len();
                cx.notify();
            }
            "up" | "left" => {
                self.selected = (self.selected + CHOICES.len() - 1) % CHOICES.len();
                cx.notify();
            }
            _ => {}
        }
    }
}

fn picture(index: usize, on: bool) -> gpui::Div {
    let (ink, off) = (if on { color::fill() } else { color::muted() }, color::line());
    let screen = |w: f32, lit: bool, mark: bool| {
        div().w(px(w)).h(px(w * 0.62)).flex().items_center().justify_center().rounded(crate::look::round(4.)).border_2().border_color(rgb(if lit { ink } else { off })).when(lit, |d| d.bg(gpui::rgba((ink << 8) | 0x30))).when(mark, |d| d.child(div().size(px(9.)).rounded(crate::look::round(2.)).bg(rgb(ink))))
    };
    let (a, b): (gpui::Div, gpui::Div) = match index {
        0 => (screen(46., true, true), screen(46., true, true)),
        1 => (screen(46., true, true), screen(46., true, false)),
        2 => (screen(46., false, false), screen(46., true, true)),
        _ => (screen(46., true, true), screen(46., false, false)),
    };
    div().flex().items_center().justify_center().gap(px(5.)).h(px(44.)).child(a).child(b)
}

impl Render for Asking {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tiles = CHOICES.iter().enumerate().map(|(i, (_, name, about))| {
            let on = i == self.selected;
            div()
                .id(i)
                .w(px(164.))
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(16.))
                .rounded(crate::look::round(crate::look::shape::CARD))
                .cursor_pointer()
                .press_row()
                .when(on, |d| d.bg(rgb(color::soft())))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.selected != i {
                        this.selected = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, _| this.choose(i, window)))
                .child(picture(i, on))
                .child(div().pt(px(6.)).font_weight(FontWeight::SEMIBOLD).child(*name))
                .child(div().text_size(px(text::META)).text_center().text_color(rgb(color::muted())).child(*about))
        });
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(crate::surface::DIM))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(
                crate::surface::panel("panel", cx)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(12.))
                    .child(div().px(px(10.)).pt(px(8.)).text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(self.question.clone()))
                    .child(div().flex().children(tiles)),
            )
    }
}
