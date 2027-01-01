//! Settings choices shown as picture tiles, drawn in namiOS's colours.

use gpui::prelude::*;
use gpui::{Div, ElementId, FontWeight, Rgba, div, rgb, rgba};

use crate::look::{Press, Stop, px, text};
use crate::ui::color;
use crate::Shell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Art {
    Windows,
    Appearance,
    Dock,
    Gaps,
    Bar,
    BarPlace,
    Text,
    Pointer,
    Warmth,
    Keys,
}

/// By path in the setup file.
const PICTURED: &[(&[&str], Art)] = &[
    (&["namios", "appearance", "look"], Art::Appearance),
    (&["namios", "dock", "position"], Art::Dock),
    (&["namios", "windows", "gaps"], Art::Gaps),
    (&["namios", "bar", "style"], Art::Bar),
    (&["namios", "bar", "position"], Art::BarPlace),
    (&["namios", "appearance", "text-size"], Art::Text),
    (&["namios", "appearance", "cursor"], Art::Pointer),
    (&["namios", "night", "warmth"], Art::Warmth),
    (&["namios", "keyboard", "keys"], Art::Keys),
];

pub fn art_for(path: &[&str]) -> Option<Art> {
    PICTURED.iter().find(|(p, _)| *p == path).map(|(_, art)| *art)
}

fn size_of(art: Art) -> (f32, f32) {
    match art {
        Art::Gaps => (68., 44.),
        Art::Bar => (96., 52.),
        Art::Text | Art::Pointer => (60., 44.),
        Art::Keys => (92., 44.),
        _ => (84., 54.),
    }
}

/// `name` keeps element ids unique; `said` is read by screen readers before each choice.
pub fn tiles(name: &str, said: &str, art: Art, choices: &[(&'static str, &'static str)], current: &str, pick: impl Fn(&mut Shell, &'static str, &mut gpui::Context<Shell>) + Clone + 'static, cx: &mut gpui::Context<Shell>) -> Div {
    let (w, h) = size_of(art);
    drawn(name, said, w, choices, current, |value| picture(art, value, w, h).into_any_element(), pick, cx)
}

/// The same with pictures; its ground until one is there.
pub fn pictured(name: &str, said: &str, choices: &[(&'static str, &'static str)], current: &str, picture: impl Fn(&str) -> Option<std::sync::Arc<gpui::RenderImage>>, pick: impl Fn(&mut Shell, &'static str, &mut gpui::Context<Shell>) + Clone + 'static, cx: &mut gpui::Context<Shell>) -> Div {
    let round = crate::look::round(crate::look::shape::ROW);
    let tile = |value: &str| div().w(px(84.)).h(px(53.)).rounded(round).bg(color::push()).when_some(picture(value), |d, p| d.child(gpui::img(p).size_full().rounded(round).object_fit(gpui::ObjectFit::Cover))).into_any_element();
    drawn(name, said, 84., choices, current, tile, pick, cx)
}

#[allow(clippy::too_many_arguments)]
pub fn drawn(name: &str, said: &str, w: f32, choices: &[(&'static str, &'static str)], current: &str, draw: impl Fn(&str) -> gpui::AnyElement, pick: impl Fn(&mut Shell, &'static str, &mut gpui::Context<Shell>) + Clone + 'static, cx: &mut gpui::Context<Shell>) -> Div {
    div().flex().flex_wrap().justify_end().gap(px(12.)).children(choices.iter().map(|&(value, label)| {
        let on = value == current;
        let pick = pick.clone();
        div()
            .id(ElementId::Name(format!("{name}-{value}").into()))
            .w(px(w + 4.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .press()
            .role(gpui::Role::RadioButton)
            .aria_label(format!("{said}: {label}"))
            .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
            .stop(cx)
            .on_click(cx.listener(move |this, _, _, cx| pick(this, value, cx)))
            .child(ringed(on, draw(value)))
            .child(caption(label, on))
    }))
}

/// Same width picked or not, so nothing shifts.
pub fn ringed(on: bool, picture: impl IntoElement) -> Div {
    div()
        .p(px(2.))
        .rounded(crate::look::round(crate::look::shape::ROW + 2.))
        .border_2()
        .border_color(if on { rgb(color::accent_fill()) } else { rgba(0) })
        // Faint edge so a light picture keeps its outline on a light page.
        .child(div().relative().rounded(crate::look::round(crate::look::shape::ROW)).overflow_hidden().child(picture).child(div().absolute().top_0().left_0().size_full().rounded(crate::look::round(crate::look::shape::ROW)).border_1().border_color(color::hairline())))
}

pub fn caption(label: impl Into<gpui::SharedString>, on: bool) -> Div {
    div().max_w_full().truncate().text_size(px(text::META)).when(on, |d| d.font_weight(FontWeight::SEMIBOLD)).text_color(rgb(if on { color::text() } else { color::muted() })).child(label.into())
}

#[derive(Clone, Copy)]
struct Ink {
    desk: u32,
    window: u32,
    edge: Rgba,
    title: u32,
    bar: u32,
    mark: u32,
}

impl Ink {
    fn now() -> Ink {
        let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
        Ink::of(dark)
    }

    fn of(dark: bool) -> Ink {
        if dark {
            Ink { desk: 0x3a3f4a, window: 0x1e2330, edge: rgba(0xffffff1f), title: 0x2a3040, bar: 0x191d26, mark: 0x9aa2b2 }
        } else {
            Ink { desk: 0xd3d6dc, window: 0xffffff, edge: rgba(0x18181b1f), title: 0xe4e4e7, bar: 0xf4f5f7, mark: 0x71717a }
        }
    }
}

fn at(x: f32, y: f32, w: f32, h: f32) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}

fn window(ink: Ink, x: f32, y: f32, w: f32, h: f32) -> Div {
    let round = if w < 20. || h < 14. { 2. } else { 3. };
    at(x, y, w, h)
        .rounded(crate::look::round(round))
        .overflow_hidden()
        .bg(rgb(ink.window))
        .border_1()
        .border_color(ink.edge)
        .child(div().w_full().h(px(5.)).bg(rgb(ink.title)))
        .when(w >= 20. && h >= 16., |d| d.child(div().mt(px(4.)).ml(px(4.)).w(px((w * 0.45).min(22.))).h(px(2.)).rounded(crate::look::round(1.)).bg(rgb(ink.title))))
}

fn lifted() -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow { color: rgba(0x0000002e).into(), offset: gpui::point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.), inset: false }]
}

fn screen(ink: Ink, w: f32, h: f32) -> Div {
    div().relative().w(px(w)).h(px(h)).rounded(crate::look::round(crate::look::shape::ROW)).overflow_hidden().bg(rgb(ink.desk))
}

fn picture(art: Art, value: &str, w: f32, h: f32) -> Div {
    let ink = Ink::now();
    match art {
        Art::Windows => {
            let s = screen(ink, w, h);
            match value {
                "scrolling" => s.child(window(ink, -16., 6., 28., h - 12.)).child(window(ink, 16., 6., 46., h - 12.)).child(window(ink, 66., 6., 40., h - 12.)),
                "tiling" => {
                    let (m, g) = (5., 3.);
                    let (half, top) = ((w - 2. * m - g) / 2., (h - 2. * m - g) / 2.);
                    let quarter = (half - g) / 2.;
                    s.child(window(ink, m, m, half, h - 2. * m))
                        .child(window(ink, m + half + g, m, half, top))
                        .child(window(ink, m + half + g, m + top + g, quarter, top))
                        .child(window(ink, m + half + g + quarter + g, m + top + g, quarter, top))
                }
                _ => s.child(window(ink, 8., 7., 44., 28.)).child(window(ink, 30., 18., 46., 30.).shadow(lifted())),
            }
        }
        Art::Appearance => {
            let scene = |ink: Ink| {
                screen(ink, w, h)
                    // gpui clips children square, so corner children are rounded themselves.
                    .child(at(0., 0., w, 6.).rounded_t(crate::look::round(crate::look::shape::ROW)).bg(rgb(ink.bar)).child(at(4., 2., 8., 2.).rounded(crate::look::round(1.)).bg(rgb(ink.mark))))
                    .child(window(ink, 10., 13., 42., 30.))
                    .child(window(ink, 34., 22., 40., 26.))
            };
            match value {
                "light" => scene(Ink::of(false)),
                "dark" => scene(Ink::of(true)),
                _ => div().relative().w(px(w)).h(px(h)).child(scene(Ink::of(false))).child(at(w / 2., 0., w / 2., h).overflow_hidden().child(div().absolute().left(px(-w / 2.)).top_0().child(scene(Ink::of(true))))),
            }
        }
        Art::Dock => {
            let s = screen(ink, w, h).child(window(ink, 20., 11., 44., 30.));
            let dock = |x: f32, y: f32, across: bool| {
                let (dw, dh) = if across { (36., 8.) } else { (8., 32.) };
                at(x, y, dw, dh).rounded(crate::look::round(3.)).bg(rgb(ink.window)).border_1().border_color(ink.edge).flex().when(!across, |d| d.flex_col()).items_center().justify_center().gap(px(2.)).children((0..4).map(|_| div().size(px(4.)).rounded(crate::look::round(1.)).bg(rgb(ink.mark))))
            };
            match value {
                "left" => s.child(dock(3., (h - 32.) / 2., false)),
                "right" => s.child(dock(w - 11., (h - 32.) / 2., false)),
                _ => s.child(dock((w - 36.) / 2., h - 11., true)),
            }
        }
        Art::Gaps => {
            let g = match value {
                "none" => 0.,
                "small" => 2.,
                "large" => 7.,
                _ => 4.,
            };
            let half = (w - 3. * g) / 2.;
            // Without gaps, windows touch the screen corners.
            let corner = |d: Div, left: bool| if g > 0. { d } else if left { d.rounded_l(crate::look::round(crate::look::shape::ROW)) } else { d.rounded_r(crate::look::round(crate::look::shape::ROW)) };
            screen(ink, w, h).child(corner(window(ink, g, g, half, h - 2. * g), true)).child(corner(window(ink, 2. * g + half, g, half, h - 2. * g), false))
        }
        Art::Text => {
            let size = match value { "small" => 12., "large" => 19., "larger" => 24., _ => 15. };
            paper(w, h).text_size(px(size)).font_weight(FontWeight::MEDIUM).child("Aa")
        }
        Art::Pointer => {
            let size = match value { "large" => 20., "larger" => 26., "largest" => 32., _ => 14. };
            paper(w, h).child(crate::icons::glyph("pointer", size, color::text()))
        }
        // The same screen, with the light it has at night.
        Art::Warmth => {
            let light = match value { "slight" => 0xffb45a2e, "warm" => 0xff8a1e80, _ => 0xffa03c57 };
            let ink = Ink::of(false);
            screen(ink, w, h).child(window(ink, 12., 9., w - 24., h - 18.)).child(at(0., 0., w, h).rounded(crate::look::round(crate::look::shape::ROW)).bg(rgba(light)))
        }
        Art::Keys => {
            let key = |name: &'static str| div().h(px(22.)).px(px(6.)).flex().items_center().rounded(crate::look::round(5.)).bg(rgb(color::panel())).border_1().border_color(color::hairline()).shadow(lifted()).text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).child(name);
            div().w(px(w)).h(px(h)).rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push()).flex().items_center().justify_center().gap(px(4.)).child(key(if value == "mac" { "Super" } else { "Ctrl" })).child(key("C"))
        }
        Art::BarPlace => {
            let y = if value == "bottom" { h - 8. } else { 0. };
            screen(ink, w, h)
                .child(window(ink, 14., if value == "bottom" { 8. } else { 16. }, w - 28., h - 24.))
                .child(at(0., y, w, 8.).map(|d| if value == "bottom" { d.rounded_b(crate::look::round(crate::look::shape::ROW)) } else { d.rounded_t(crate::look::round(crate::look::shape::ROW)) }).bg(rgb(color::accent_fill())))
        }
        Art::Bar => {
            let clear = value != "solid";
            let wall = div().relative().w(px(w)).h(px(h)).rounded(crate::look::round(crate::look::shape::ROW)).overflow_hidden().bg(gpui::linear_gradient(180., gpui::linear_color_stop(rgb(0x7d93b8), 0.), gpui::linear_color_stop(rgb(0x2a3650), 1.)));
            let (words, ground) = if clear { (0xffffff, None) } else { (color::text(), Some(color::panel())) };
            let item = |x: f32, w: f32| at(x, 4., w, 3.).rounded(crate::look::round(1.5)).bg(rgb(words));
            wall.when_some(ground, |d, ground| d.child(at(0., 0., w, 11.).rounded_t(crate::look::round(crate::look::shape::ROW)).bg(rgb(ground)).border_b_1().border_color(color::hairline())))
                .child(item(5., 3.))
                .child(item(11., 14.))
                .child(item(w / 2. - 7., 14.))
                .child(item(w - 26., 4.))
                .child(item(w - 19., 4.))
                .child(item(w - 12., 7.))
                // Always clear: with a window right under it.
                .child(if value == "always-clear" { window(ink, 4., 13., w - 8., h - 17.) } else { window(ink, 14., 20., 50., 40.) })
        }
    }
}

fn paper(w: f32, h: f32) -> Div {
    div().w(px(w)).h(px(h)).rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push()).flex().items_center().justify_center()
}

/// A screen with its corners marked: those that do something in the accent. (Top left, top right, bottom left, bottom right.)
pub fn corners(wall: Option<std::sync::Arc<gpui::RenderImage>>, used: [bool; 4]) -> Div {
    let (w, h, round) = (198., 124., crate::look::round(crate::look::shape::ROW));
    let mark = |i: usize| {
        let d = div().absolute().size(px(14.)).rounded_full().border_2().border_color(rgb(0xffffff)).bg(if used[i] { rgb(color::accent_fill()) } else { rgba(0x00000040) });
        let d = if i < 2 { d.top(px(6.)) } else { d.bottom(px(6.)) };
        if i % 2 == 0 { d.left(px(6.)) } else { d.right(px(6.)) }
    };
    div().relative().flex_none().w(px(w)).h(px(h)).rounded(round).bg(rgb(Ink::now().desk))
        .when_some(wall, |d, p| d.child(gpui::img(p).absolute().top_0().left_0().size_full().rounded(round).object_fit(gpui::ObjectFit::Cover)))
        .children((0..4).map(mark))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictured_rows_are_found_by_where_they_are_kept() {
        assert_eq!(art_for(&["namios", "bar", "style"]), Some(Art::Bar));
        assert_eq!(art_for(&["namios", "appearance", "look"]), Some(Art::Appearance));
        assert_eq!(art_for(&["namios", "appearance", "glass"]), None);
    }
}
