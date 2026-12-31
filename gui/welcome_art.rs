//! The welcome's animated illustrations: the opening mark, window layouts, workspace switching,
//! the Dock hiding and Window Keys. Loops of a few seconds; a still frame under Reduce motion.

use gpui::prelude::*;
use gpui::{div, rgb, rgba, Animation, AnimationExt, AnyElement, Div, ElementId, FontWeight};

use crate::look::{px, text};
use crate::ui::color;

/// False under Reduce motion or with Animations off.
pub fn moving(cx: &gpui::App) -> bool {
    crate::motion::moves(cx)
}

/// `t` runs 0..1 over `period` ms; when `!moves`, draws `draw(still)`.
pub fn looped(id: impl Into<ElementId>, period: u64, moves: bool, still: f32, draw: impl Fn(f32) -> Div + 'static) -> AnyElement {
    if !moves {
        return draw(still).into_any_element();
    }
    div().with_animation(id, Animation::new(crate::motion::ms(period)).repeat(), move |el, t| el.child(draw(t))).into_any_element()
}

/// Clamped to 0..1, smoothstep.
pub fn along(t: f32, a: f32, b: f32) -> f32 {
    let p = ((t - a) / (b - a)).clamp(0., 1.);
    p * p * (3. - 2. * p)
}

/// Deep slate, to match the wallpaper.
fn ground() -> u32 {
    if color::DARK.load(std::sync::atomic::Ordering::Relaxed) { 0x26314a } else { 0x5b6f93 }
}

/// `front` (focused) is drawn slightly stronger.
pub fn window(w: f32, h: f32, front: bool) -> Div {
    let dots = div().h(px(9.)).flex().gap(px(3.)).px(px(5.)).items_center().children((0..3).map(|_| div().size(px(4.)).rounded_full().bg(rgb(color::faint()))));
    let line = |w: f32| div().h(px(4.)).w(px(w)).rounded(crate::look::round(2.)).bg(rgb(color::line()));
    div()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(5.))
        .overflow_hidden()
        .rounded(crate::look::round(5.))
        .bg(rgb(color::panel()))
        .border_1()
        .border_color(rgb(if front { color::text() } else { color::field_line() }))
        .when(front, |d| d.shadow(crate::look::soft_shadow()))
        .pt(px(3.))
        .child(dots)
        .child(div().flex().flex_col().gap(px(5.)).px(px(7.)).child(line((w * 0.55).min(80.))).child(line((w * 0.4).min(60.))).child(line((w * 0.48).min(70.))))
}

fn screen(w: f32, h: f32) -> Div {
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .overflow_hidden()
        .rounded(crate::look::round(crate::look::shape::ROW))
        .bg(rgb(ground()))
        .border_1()
        .border_color(rgb(color::field_line()))
        .child(div().absolute().top_0().left_0().right_0().h(px(6.)).bg(rgba(0xffffff40)))
}

fn dock(n: usize, upright: bool) -> Div {
    let d = div().flex().gap(px(3.)).p(px(3.)).rounded(crate::look::round(4.)).bg(rgba(0xffffffb0)).children((0..n).map(|_| div().size(px(7.)).rounded(crate::look::round(2.)).bg(rgb(0x7d8aa3))));
    if upright { d.flex_col() } else { d }
}

/// `way` is "floating", "tiling" or "scrolling".
pub fn windows(way: &'static str, moves: bool) -> AnyElement {
    let (w, h) = (176., 112.);
    match way {
        "floating" => looped(("ways", 0usize), 4200, moves, 0.0, move |t| {
            let there = along(t, 0.12, 0.42) - along(t, 0.58, 0.88);
            let (x, y) = (66. - 20. * there, 30. - 10. * there);
            screen(w, h)
                .child(div().absolute().left(px(12.)).top(px(14.)).child(window(92., 60., false)))
                .child(div().absolute().left(px(x)).top(px(y)).child(window(96., 62., true)))
                .child(div().absolute().left(px(x + 40.)).top(px(y + 2.)).child(crate::icons::glyph("pointer", 12., 0x18181b)))
                .child(div().absolute().bottom(px(4.)).left_0().right_0().flex().justify_center().child(dock(5, false)))
        }),
        "tiling" => looped(("ways", 1usize), 5200, moves, 0.6, move |t| {
            let second = along(t, 0.18, 0.32) * (1. - along(t, 0.86, 0.98));
            let third = along(t, 0.5, 0.64) * (1. - along(t, 0.86, 0.98));
            let (inner_w, inner_h, gap) = (w - 12., h - 18., 4.);
            let left = inner_w - (inner_w / 2. + gap / 2.) * second;
            let right = inner_w - left - gap * second;
            let top = inner_h - (inner_h / 2. + gap / 2.) * third;
            screen(w, h)
                .child(div().absolute().left(px(6.)).top(px(12.)).child(window(left.max(1.), inner_h, second < 0.5)))
                .when(second > 0.01, |s| {
                    s.child(div().absolute().left(px(6. + left + gap)).top(px(12.)).opacity(second).child(window(right.max(1.), top.max(1.), second >= 0.5 && third < 0.5)))
                        .when(third > 0.01, |s| s.child(div().absolute().left(px(6. + left + gap)).top(px(12. + top + gap)).opacity(third).child(window(right.max(1.), (inner_h - top - gap).max(1.), third >= 0.5))))
                })
        }),
        _ => looped(("ways", 2usize), 5600, moves, 0.0, move |t| {
            let (col, gap) = (78., 6.);
            let at = along(t, 0.15, 0.3) + along(t, 0.45, 0.6) - 2. * along(t, 0.78, 0.95);
            let shift = (w - col) / 2. - (col + gap) * (at + 0.5);
            let front = (at.round() as i32 + 1).clamp(0, 3) as usize;
            screen(w, h).child(div().absolute().top(px(14.)).left(px(shift)).flex().gap(px(gap)).children((0..4).map(|i| window(col, h - 22., i == front))))
        }),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Going {
    Sideways,
    UpAndDown,
}

/// 0 first, 1 next.
fn workspace_at(t: f32) -> f32 {
    along(t, 0.16, 0.36) - along(t, 0.62, 0.82)
}

/// (direction: 1 next, -1 back, 0 resting; progress).
fn going(t: f32) -> (f32, f32) {
    if (0.12..0.4).contains(&t) {
        (1., ((t - 0.12) / 0.28).clamp(0., 1.))
    } else if (0.58..0.86).contains(&t) {
        (-1., ((t - 0.58) / 0.28).clamp(0., 1.))
    } else {
        (0., 0.)
    }
}

pub const WORKSPACES: u64 = 5200;

pub fn workspaces_screen(way: Going, t: f32) -> Div {
    let (w, h) = (260., 160.);
    let at = workspace_at(t);
    let first = || div().size_full().relative().child(div().absolute().left(px(16.)).top(px(22.)).child(window(120., 90., false))).child(div().absolute().left(px(110.)).top(px(36.)).child(window(130., 96., true)));
    let second = || div().size_full().relative().child(div().absolute().left(px(30.)).top(px(18.)).child(window(200., 122., true)));
    let strip = match way {
        Going::Sideways => div().absolute().top_0().left(px(-w * at)).w(px(w * 2.)).h(px(h)).flex().child(div().w(px(w)).h(px(h)).child(first())).child(div().w(px(w)).h(px(h)).child(second())),
        Going::UpAndDown => div().absolute().left_0().top(px(-h * at)).w(px(w)).h(px(h * 2.)).flex().flex_col().child(div().w(px(w)).h(px(h)).child(first())).child(div().w(px(w)).h(px(h)).child(second())),
    };
    let pill = div().absolute().top(px(1.)).left(px(8.)).flex().gap(px(3.)).children((0..2).map(move |i| {
        let lit = if i == 0 { 1. - at } else { at };
        div().h(px(4.)).w(px(4. + 6. * lit)).rounded(crate::look::round(2.)).bg(gpui::Rgba { a: 0.45 + 0.55 * lit, ..gpui::rgb(0xffffff) })
    }));
    screen(w, h).child(strip).child(pill)
}

/// Natural scrolling: the content follows the fingers.
pub fn trackpad(way: Going, fingers: u8, t: f32) -> Div {
    let (w, h) = (164., 110.);
    let (dir, p) = going(t);
    let seen = if dir == 0. { 0. } else { (p / 0.15).min(1.) * ((1. - p) / 0.15).min(1.) };
    // Left or up goes to the next workspace.
    let reach = 34.;
    let at = dir * reach * (1. - 2. * crate::motion::ease_out()(p).min(1.));
    let (dx, dy) = match way {
        Going::Sideways => (at, 0.),
        Going::UpAndDown => (0., at),
    };
    let n = fingers.max(1) as f32;
    let spread = 20.;
    let dots = (0..fingers).map(move |i| {
        let x = w / 2. - spread * (n - 1.) / 2. + spread * i as f32 - 8. + dx;
        let y = h / 2. - 8. + dy + if i == 0 || i + 1 == fingers { 4. } else { 0. };
        div().absolute().left(px(x)).top(px(y)).size(px(16.)).rounded_full().bg(rgb(color::text())).opacity(0.28 * seen)
    });
    div().relative().w(px(w)).h(px(h)).flex_none().rounded(crate::look::round(12.)).bg(rgb(color::panel())).border_1().border_color(rgb(color::field_line())).shadow(crate::look::soft_shadow()).children(dots)
}

/// `lit` is 0..1.
pub fn keycap(name: &str, lit: f32) -> Div {
    div()
        .min_w(px(30.))
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::look::round(6.))
        .border_1()
        .border_b(px(2.))
        .border_color(crate::motion::mix(color::field_line(), color::text(), lit))
        .bg(rgb(color::panel()))
        .text_size(px(text::META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(crate::motion::mix(color::muted(), color::text(), lit))
        .child(name.to_string())
}

pub fn mouse(t: f32) -> Div {
    let (dir, p) = going(t);
    let held = if dir == 0. { 0. } else { (p / 0.12).min(1.) * ((1. - p) / 0.12).min(1.) };
    let roll = if dir == 0. { 0. } else { dir * p * 18. };
    let wheel = div().relative().w(px(8.)).h(px(20.)).rounded(crate::look::round(4.)).overflow_hidden().bg(rgb(color::soft())).border_1().border_color(rgb(color::field_line())).children((0..3).map(move |i| {
        let y = (i as f32 * 7. + roll).rem_euclid(21.) - 2.;
        div().absolute().left(px(1.5)).top(px(y)).w(px(3.)).h(px(1.5)).bg(rgb(color::muted()))
    }));
    let body = div()
        .relative()
        .w(px(58.))
        .h(px(88.))
        .flex_none()
        .rounded_t(crate::look::round(29.))
        .rounded_b(crate::look::round(26.))
        .bg(rgb(color::panel()))
        .border_1()
        .border_color(rgb(color::field_line()))
        .shadow(crate::look::soft_shadow())
        .child(div().absolute().top_0().left(px(28.)).w(px(1.)).h(px(32.)).bg(rgb(color::line())))
        .child(div().absolute().top(px(10.)).left(px(24.)).child(wheel));
    div().flex().items_center().gap(px(14.)).child(keycap("Super", held)).child(div().text_size(px(text::BODY)).text_color(rgb(color::faint())).child("+")).child(body)
}

pub fn keys(next: &[String], before: &[String], t: f32) -> Div {
    let (dir, p) = going(t);
    let lit = |d: f32| if dir == d { (p / 0.12).min(1.) * ((1. - p) / 0.12).min(1.) } else { 0. };
    let row = |caps: &[String], lit: f32| div().flex().gap(px(5.)).children(caps.iter().map(move |c| keycap(c, lit)));
    div().flex().flex_col().items_center().gap(px(12.)).child(row(next, lit(1.))).child(row(before, lit(-1.)))
}

pub fn dock_screen(on: bool, position: &str, hide: bool, t: f32) -> Div {
    let (w, h) = (280., 168.);
    let gone = if hide { along(t, 0.2, 0.32) - along(t, 0.62, 0.74) } else { 0. };
    let s = screen(w, h).child(div().absolute().left(px(54.)).top(px(26.)).child(window(150., 104., true)));
    if !on {
        return s;
    }
    let out = 30. * gone;
    match position {
        "left" => s.child(div().absolute().left(px(4. - out)).top_0().bottom_0().flex().items_center().opacity(1. - gone).child(dock(5, true))),
        "right" => s.child(div().absolute().right(px(4. - out)).top_0().bottom_0().flex().items_center().opacity(1. - gone).child(dock(5, true))),
        _ => s.child(div().absolute().bottom(px(5. - out)).left_0().right_0().flex().justify_center().opacity(1. - gone).child(dock(6, false))),
    }
}

/// The change, a rest, then back.
pub const WINDOW_KEYS: u64 = 4000;
/// Fraction of the loop (280 ms).
const QUICK: f32 = 0.07;
/// Still frame: the change applied.
pub const WINDOW_KEYS_STILL: f32 = 0.45;

fn quick(t: f32, at: f32) -> f32 {
    crate::motion::ease_out()(((t - at) / QUICK).clamp(0., 1.))
}

#[derive(Clone, Copy)]
struct Place {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Place {
    fn to(self, b: Place, p: f32) -> Place {
        let m = |a: f32, b: f32| a + (b - a) * p;
        Place { x: m(self.x, b.x), y: m(self.y, b.y), w: m(self.w, b.w), h: m(self.h, b.h) }
    }
}

/// `tiling` shows a split screen, else a scrolling row. `other` shows the shortcut's variant.
pub fn window_keys_screen(lesson: crate::namios::window_keys::Lesson, tiling: bool, other: bool, t: f32) -> Div {
    use crate::namios::window_keys::Lesson;
    let (w, h) = (220., 140.);
    let (x0, y0, gap) = (8., 14., 5.);
    let (iw, ih) = (w - 2. * x0, h - y0 - 8.);
    let col = |x: f32, frac: f32| Place { x, y: y0, w: iw * frac - gap / 2., h: ih };
    let half = (iw - gap) / 2.;
    let left = |frac: f32| Place { x: x0, y: y0, w: iw * frac - gap / 2., h: ih };
    let right_top = |frac: f32| Place { x: x0 + iw * frac + gap / 2., y: y0, w: iw * (1. - frac) - gap / 2., h: (ih - gap) / 2. };
    let right_bottom = |frac: f32| Place { x: x0 + iw * frac + gap / 2., y: y0 + (ih + gap) / 2., w: iw * (1. - frac) - gap / 2., h: (ih - gap) / 2. };
    let right = |frac: f32| Place { x: x0 + iw * frac + gap / 2., y: y0, w: iw * (1. - frac) - gap / 2., h: ih };
    let lifted = Place { x: x0 + iw * 0.3, y: y0 + ih * 0.16, w: iw * 0.46, h: ih * 0.62 };
    let screen_all = Place { x: 0., y: 0., w, h };
    let p = quick(t, 0.04) - quick(t, 0.55);
    // Drawn in order, last on top.
    let windows: Vec<(Place, bool)> = match (lesson, tiling) {
        (Lesson::Go, false) => {
            let f = quick(t, 0.04) + quick(t, 0.28) - quick(t, 0.55) - quick(t, 0.78);
            let scroll = (f - 1.).max(0.) * (half + gap);
            let front = f.round() as usize;
            (0..4).map(|i| (Place { x: x0 + i as f32 * (half + gap) - scroll, ..col(0., 0.5) }, i == front)).collect()
        }
        (Lesson::Go, true) => {
            let f = (quick(t, 0.04) + quick(t, 0.28) - quick(t, 0.55) - quick(t, 0.78)).round() as usize;
            vec![(left(0.5), f == 0), (right_top(0.5), f == 1), (right_bottom(0.5), f == 2)]
        }
        (Lesson::Move, false) => {
            let (a, b, c) = (col(x0, 0.5), col(x0 + half + gap, 0.5), col(x0 + 2. * (half + gap), 0.5));
            vec![(b.to(a, p), false), (c, false), (a.to(b, p), true)]
        }
        (Lesson::Move, true) => vec![(right_top(0.5).to(left(0.5), p), false), (right_bottom(0.5), false), (left(0.5).to(right_top(0.5), p), true)],
        (Lesson::Full, _) if other || tiling => {
            let rest: Vec<(Place, bool)> = if tiling { vec![(right_top(0.5), false), (right_bottom(0.5), false)] } else { vec![(col(x0 + half + gap, 0.5), false)] };
            rest.into_iter().chain([(left(0.5).to(screen_all, p), true)]).collect()
        }
        (Lesson::Full, _) => {
            let a = col(x0, 0.5).to(col(x0, 1.), p);
            let b = Place { x: a.x + a.w + gap, ..col(0., 0.5) };
            vec![(a, true), (b, false)]
        }
        (Lesson::Width, _) => {
            let (one, two) = if other || tiling { (0.62, 0.38) } else { (2. / 3., 1. / 3.) };
            let frac = 0.5 + (one - 0.5) * quick(t, 0.04) + (two - one) * quick(t, 0.3) + (0.5 - two) * quick(t, 0.56);
            if tiling {
                vec![(left(frac), true), (right_top(frac), false), (right_bottom(frac), false)]
            } else {
                let a = col(x0, frac);
                vec![(a, true), (Place { x: a.x + a.w + gap, ..col(0., 0.5) }, false)]
            }
        }
        (Lesson::Stack, _) => {
            let (a, b, c) = (col(x0, 0.5), col(x0 + half + gap, 0.5), col(x0 + 2. * (half + gap), 0.5));
            let top = Place { h: (ih - gap) / 2., ..a };
            let bottom = Place { y: y0 + (ih + gap) / 2., h: (ih - gap) / 2., ..a };
            vec![(a.to(top, p), false), (c.to(b, p), false), (b.to(bottom, p), true)]
        }
        (Lesson::Float, false) => {
            let (a, b, c) = (col(x0, 0.5), col(x0 + half + gap, 0.5), col(x0 + 2. * (half + gap), 0.5));
            vec![(a, false), (c.to(b, p), false), (b.to(lifted, p), true)]
        }
        (Lesson::Float, true) => vec![(left(0.5), false), (right_bottom(0.5).to(right(0.5), p), false), (right_top(0.5).to(lifted, p), true)],
    };
    windows.into_iter().fold(screen(w, h), |s, (at, front)| s.child(div().absolute().left(px(at.x)).top(px(at.y)).child(window(at.w.max(1.), at.h.max(1.), front))))
}

/// Played once; without motion, drawn in its final state.
pub fn hello(size: f32, moves: bool) -> AnyElement {
    let room = size * 2.4;
    let draw = move |t: f32| {
        let ease = crate::motion::ease_out();
        let ring = ease(((t - 0.0) / 0.3).clamp(0., 1.));
        let square = ease(((t - 0.18) / 0.3).clamp(0., 1.));
        let wave = ((t - 0.4) / 0.6).clamp(0., 1.);
        let s = size * (0.92 + 0.08 * ring);
        let line = (0.42 * size.sqrt()).max(1.);
        let inner = size * 0.3125;
        let home = size * 0.2375 - line;
        let from = (s - inner) / 2. - line;
        let at = from + (home - from) * square;
        let mark = div()
            .absolute()
            .left(px((room - s) / 2.))
            .top(px((room - s) / 2.))
            .size(px(s))
            .rounded(px(s * 0.28))
            .border(px(line))
            .border_color(rgb(color::text()))
            .opacity(ring)
            .child(div().absolute().right(px(at)).bottom(px(at)).size(px(inner)).rounded(px(size * 0.0875)).bg(rgb(color::text())).opacity(square));
        let waves = (0..2).map(move |i| {
            let w = ((wave - i as f32 * 0.25) / 0.75).clamp(0., 1.);
            let r = size + (room - size) * crate::motion::ease_out()(w);
            div()
                .absolute()
                .left(px((room - r) / 2.))
                .top(px((room - r) / 2.))
                .size(px(r))
                .rounded(px(r * 0.28))
                .border(px(1.5))
                .border_color(rgb(color::text()))
                .opacity(if w <= 0. || w >= 1. { 0. } else { 0.5 * (1. - w) })
        });
        div().relative().size(px(room)).children(waves).child(mark)
    };
    if !moves {
        return draw(1.).into_any_element();
    }
    div().with_animation("hello-mark", Animation::new(crate::motion::ms(2400)), move |el, t| el.child(draw(t))).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loops_come_back_to_where_they_started() {
        assert_eq!(workspace_at(0.), 0.);
        assert_eq!(workspace_at(0.5), 1.);
        assert_eq!(workspace_at(1.), 0.);
        assert_eq!(going(0.05), (0., 0.));
        assert_eq!(going(0.2).0, 1.);
        assert_eq!(going(0.7).0, -1.);
        assert!((along(0.5, 0., 1.) - 0.5).abs() < 1e-6);
        assert_eq!(along(-1., 0., 1.), 0.);
        assert_eq!(along(2., 0., 1.), 1.);
        // Each change takes at most 300 ms and is undone by the loop's end.
        assert!(QUICK * WINDOW_KEYS as f32 <= 300.);
        let there = |t: f32| quick(t, 0.04) - quick(t, 0.55);
        assert_eq!((there(0.), there(WINDOW_KEYS_STILL), there(1.)), (0., 1., 0.));
        let row = |t: f32| quick(t, 0.04) + quick(t, 0.28) - quick(t, 0.55) - quick(t, 0.78);
        assert_eq!((row(0.), row(WINDOW_KEYS_STILL), row(1.)), (0., 2., 0.));
    }
}
