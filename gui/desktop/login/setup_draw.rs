//! Drawing helpers for first-start setup: colours following the picked look, plus its widgets.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use gpui::prelude::*;
use gpui::{Div, ElementId, Entity, Focusable, FontWeight, RenderImage, Rgba, Window, div, img, linear_color_stop, linear_gradient, rgb, rgba};

use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Press, Stop, px, text};

// Set by `Setup::render` from the choices made in setup.
pub static DARK: AtomicBool = AtomicBool::new(false);
pub static ACCENT: AtomicUsize = AtomicUsize::new(0);
/// Reduce transparency or Increase contrast.
pub static SOLID: AtomicBool = AtomicBool::new(false);

pub fn dark() -> bool {
    DARK.load(Ordering::Relaxed)
}
pub fn ink() -> u32 {
    if dark() { 0xf7f8f8 } else { 0x1b2232 }
}
pub fn muted() -> u32 {
    if dark() { 0xc5cbd6 } else { 0x434e66 }
}
pub fn faint() -> u32 {
    if dark() { 0x9ba3b3 } else { 0x657089 }
}
pub fn field() -> Rgba {
    if dark() { rgba(0x141a26a6) } else { rgba(0xffffffb8) }
}
pub fn line() -> Rgba {
    if dark() { rgba(0xffffff24) } else { rgba(0x1b22322e) }
}
pub fn strong() -> Rgba {
    if dark() { rgba(0xffffff4d) } else { rgba(0x1b223270) }
}
/// Grey, never the accent: the accent marks on/selected.
pub fn lit() -> Rgba {
    if dark() { rgba(0xffffff14) } else { rgba(0x1b223214) }
}
pub fn soft() -> Rgba {
    if dark() { rgba(0xffffff1a) } else { rgba(0x1b22321a) }
}
pub fn bad() -> u32 {
    if dark() { 0xe08a8a } else { 0xb3261e }
}
pub fn good() -> u32 {
    if dark() { 0x9cc4a4 } else { 0x2e7d4f }
}
/// Black, white in dark, as every button of namiOS; the accent once one is picked.
pub fn fill() -> u32 {
    let (id, _, light, on_dark) = crate::themes::ACCENTS[ACCENT.load(Ordering::Relaxed).min(crate::themes::ACCENTS.len() - 1)];
    let (light, on_dark) = if id == crate::themes::DEFAULT_ACCENT { (0x18181b, 0xf2f3f6) } else { (light, on_dark) };
    if dark() { on_dark } else { light }
}
pub fn on_fill() -> u32 {
    if dark() { 0x08090a } else { 0xffffff }
}

/// Uses the alpha `glass` gives desktop panels; opaque when `SOLID`.
pub fn panel_fill(glass: crate::look::Glass) -> Rgba {
    let tint = if dark() { 0x1c2130 } else { 0xf4f5f8 };
    let glass = if SOLID.load(Ordering::Relaxed) { crate::look::Glass::Off } else { glass };
    rgba((tint << 8) | glass.alpha(crate::look::Pane::Panel, dark()))
}

pub fn label(text: &'static str) -> Div {
    div().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(muted())).child(text)
}

pub fn key_cap(text: &'static str) -> Div {
    div().h(px(20.)).min_w(px(20.)).px(px(5.)).flex().items_center().justify_center().rounded(crate::look::round(5.)).bg(soft()).border_1().border_color(line()).text_size(px(text::CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(muted())).child(text)
}

pub fn boxed(input: &Entity<TextInput>, wrong: bool, window: &Window, cx: &gpui::App) -> Div {
    let focused = input.focus_handle(cx).contains_focused(window, cx);
    let caps = focused && input.read(cx).is_masked() && window.capslock().on;
    div()
        .w_full()
        .h(px(36.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(crate::look::round(crate::look::shape::CONTROL - 2.))
        .bg(field())
        .border_1()
        .border_color(if wrong { rgb(bad()).into() } else if focused { strong() } else { line() })
        .text_size(px(text::BODY))
        .child(div().flex_1().min_w_0().child(input.clone()))
        .when(caps, |d| d.child(div().flex_none().child(glyph("caps-lock", 15., muted()))))
}

pub fn button(id: &'static str, label: &'static str, primary: bool, cx: &gpui::App) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .min_w(px(104.))
        .h(px(34.))
        .px(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::look::round(crate::look::shape::CONTROL - 2.))
        .cursor_pointer()
        .press()
        .text_size(px(text::BODY))
        .font_weight(if primary { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .role(gpui::Role::Button)
        .aria_label(label)
        .when(primary, |d| d.bg(rgb(fill())).text_color(rgb(on_fill())).hover(|s| s.opacity(0.9)))
        .when(!primary, |d| d.bg(soft()).text_color(rgb(ink())).hover(|s| s.bg(lit())))
        .child(label)
        .stop(cx)
}

pub fn quiet(id: &'static str, icon: &'static str, label: &'static str, cx: &gpui::App) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(34.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(7.))
        .rounded(crate::look::round(crate::look::shape::CONTROL - 2.))
        .cursor_pointer()
        .press()
        .text_size(px(text::CALLOUT))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(muted()))
        .hover(|s| s.bg(lit()).text_color(rgb(ink())))
        .role(gpui::Role::Button)
        .aria_label(label)
        .child(glyph(icon, 16., muted()))
        .child(label)
        .stop(cx)
}

pub fn switch(on: bool) -> Div {
    div()
        .w(px(36.))
        .h(px(21.))
        .flex_none()
        .p(px(2.))
        .flex()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .bg(if on { rgb(fill()).into() } else { strong() })
        .child(div().size(px(17.)).rounded_full().bg(rgb(0xffffff)).shadow(crate::look::knob_shadow()))
}

pub fn row(id: impl Into<ElementId>, here: bool) -> gpui::Stateful<Div> {
    div().id(id).h(px(32.)).px(px(10.)).flex().items_center().gap(px(10.)).rounded(crate::look::round(6.)).cursor_pointer().when(here, |d| d.bg(lit()))
}

/// `shown` is 0..1.
pub fn progress_bar(width: f32, shown: f32) -> Div {
    let filled = (width * shown).max(6.);
    let t = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 1600) as f32 / 1600.;
    let light = -70. + (width + 70.) * t;
    let half = |from: u32, to: u32| linear_gradient(90., linear_color_stop(rgba(from), 0.), linear_color_stop(rgba(to), 1.));
    div().w(px(width)).h(px(6.)).rounded(crate::look::round(3.)).bg(line()).child(
        div()
            .relative()
            .w(px(filled))
            .h_full()
            .rounded(crate::look::round(3.))
            .bg(rgb(fill()))
            .overflow_hidden()
            .child(div().absolute().top_0().left(px(light)).w(px(35.)).h_full().bg(half(0xffffff00, 0xffffff99)))
            .child(div().absolute().top_0().left(px(light + 35.)).w(px(35.)).h_full().bg(half(0xffffff99, 0xffffff00))),
    )
}

pub fn picture_tile(id: impl Into<ElementId>, name: &'static str, on: bool, picture: Div) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(7.))
        .cursor_pointer()
        .press()
        .role(gpui::Role::RadioButton)
        .aria_label(name)
        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
        .child(div().w_full().h(px(78.)).p(px(3.)).rounded(crate::look::round(11.)).border_2().border_color(if on { rgb(fill()).into() } else { rgba(0) }).child(div().size_full().rounded(crate::look::round(8.)).overflow_hidden().border_1().border_color(line()).child(picture)))
        .child(div().text_size(px(text::CALLOUT)).font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).text_color(rgb(if on { ink() } else { muted() })).child(name))
}

pub fn appearance_picture(id: &str) -> Div {
    let screen = |dark: bool| {
        let bar = if dark { rgba(0x191d26e6) } else { rgba(0xffffffeb) };
        let page = if dark { 0x191d26 } else { 0xffffff };
        let lines = if dark { 0x3a4152 } else { 0xe4e4e7 };
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(linear_gradient(160., linear_color_stop(rgb(0x5d6f91), 0.), linear_color_stop(rgb(0x2a3650), 1.)))
            .child(div().absolute().left(px(8.)).right(px(8.)).top(px(6.)).h(px(7.)).rounded(crate::look::round(3.)).bg(bar))
            .child(
                div().absolute().left(px(22.)).right(px(22.)).top(px(20.)).bottom(px(0.)).rounded_t(crate::look::round(4.)).bg(rgb(page)).p(px(8.)).flex().flex_col().gap(px(5.)).children(
                    [0.45f32, 0.7, 0.35].map(|f| div().h(px(4.)).w(gpui::relative(f)).rounded(crate::look::round(2.)).bg(rgb(lines))),
                ),
            )
    };
    match id {
        "dark" => screen(true),
        "auto" => div().size_full().relative().child(screen(false)).child(div().absolute().top_0().right_0().bottom_0().w(gpui::relative(0.5)).overflow_hidden().child(div().absolute().top_0().right_0().bottom_0().w(px(400.)).child(screen(true)))),
        _ => screen(false),
    }
}

pub fn windows_picture(id: &str) -> Div {
    let ground = div().size_full().relative().overflow_hidden().bg(linear_gradient(160., linear_color_stop(rgb(0x5d6f91), 0.), linear_color_stop(rgb(0x2a3650), 1.)));
    let window = |l: f32, t: f32, w: f32, h: f32, front: bool| {
        div()
            .absolute()
            .left(px(l))
            .top(px(t))
            .w(px(w))
            .h(px(h))
            .rounded(crate::look::round(4.))
            .bg(rgb(if dark() { 0x2a3040 } else { 0xffffff }))
            .border_1()
            .border_color(if front { rgba(0xffffffcc) } else { rgba(0xffffff40) })
            .when(!front, |d| d.opacity(0.75))
            .child(div().mt(px(4.)).ml(px(5.)).flex().gap(px(2.)).children((0..3).map(|_| div().size(px(3.)).rounded_full().bg(rgb(0x9ba3b3)))))
    };
    match id {
        "tiling" => ground.child(window(6., 6., 62., 60., true)).child(window(72., 6., 54., 28., false)).child(window(72., 38., 54., 28., false)),
        "scrolling" => ground.child(window(-26., 8., 44., 58., false)).child(window(24., 8., 56., 58., true)).child(window(86., 8., 52., 58., false)),
        _ => ground
            .child(window(10., 6., 66., 44., false))
            .child(window(48., 18., 70., 44., true))
            .child(div().absolute().bottom(px(4.)).left(px(40.)).right(px(40.)).h(px(9.)).rounded(crate::look::round(3.)).bg(rgba(0xffffff59)).border_1().border_color(rgba(0xffffff40))),
    }
}

/// No accent colour: that's reserved for the primary button.
pub fn segments(id: &'static str, choices: Vec<(&'static str, &'static str)>, picked: &str, on_pick: impl Fn(&'static str, &mut Window, &mut gpui::App) + Clone + 'static) -> gpui::Stateful<Div> {
    let raised = if dark() { rgba(0xffffff33) } else { rgba(0xffffffff) };
    div().id(id).w_full().flex().p(px(3.)).gap(px(2.)).rounded_full().bg(soft()).children(choices.into_iter().map(|(word, name)| {
        let on = word == picked;
        let on_pick = on_pick.clone();
        div()
            .id(ElementId::Name(format!("{id}-{word}").into()))
            .flex_1()
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .press()
            .text_size(px(text::CALLOUT))
            .role(gpui::Role::RadioButton)
            .aria_label(name)
            .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
            .when(on, |d| d.bg(raised).shadow(crate::look::knob_shadow()).text_color(rgb(ink())).font_weight(FontWeight::SEMIBOLD))
            .when(!on, |d| d.text_color(rgb(muted())).hover(|s| s.bg(lit())))
            .child(name)
            .on_click(move |_, window, cx| on_pick(word, window, cx))
    }))
}

pub fn face(name: &str, picture: Option<Arc<RenderImage>>, size: f32) -> Div {
    let round = div().size(px(size)).flex_none().rounded_full().overflow_hidden();
    match picture {
        Some(p) => round.child(img(p).size_full().rounded_full()),
        None => round.flex().items_center().justify_center().bg(strong()).text_color(rgb(0xffffff)).text_size(px(size * 0.42)).font_weight(FontWeight::SEMIBOLD).child(name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default()),
    }
}

pub fn page_icon(icon: &'static str) -> Div {
    div().size(px(56.)).flex_none().flex().items_center().justify_center().rounded_full().bg(soft()).child(glyph(icon, 28., ink()))
}
