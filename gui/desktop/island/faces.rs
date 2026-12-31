//! Island content on the bar: the clock, side elements for ongoing activities,
//! the centre that briefly replaces the clock, and the peek line.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{AnyElement, FontWeight, ObjectFit, div, img, rgb};

use super::{Clock, Face, audio::BANDS};
use crate::icons::glyph;
use crate::look::{color, px, text};

/// Matches the bar's icons.
pub const ICON: f32 = 15.;

/// So counters don't change the island's width.
pub fn figures<E: Styled>(el: E) -> E {
    el.font_features(gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
}

pub fn clock_view(clock: &Clock, ink: u32) -> gpui::Div {
    figures(div())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(ink))
        .child(clock.time.clone())
        .when_some(clock.date.clone(), |d, date| d.child(div().opacity(0.62).font_weight(FontWeight::NORMAL).child(date)))
        .when_some(clock.weather.clone(), |d, (icon, temperature)| d.child(div().flex().items_center().gap(px(5.)).font_weight(FontWeight::NORMAL).child(glyph(icon, 15., ink)).child(temperature)))
}

pub fn art(file: Option<&PathBuf>, size: f32, round: f32) -> gpui::Div {
    cover(file, size, round, color::island_raised(), color::island_muted())
}

fn bar_art(file: Option<&PathBuf>, size: f32, round: f32) -> gpui::Div {
    cover(file, size, round, color::line(), color::muted())
}

fn cover(file: Option<&PathBuf>, size: f32, round: f32, ground: u32, note: u32) -> gpui::Div {
    div().size(px(size)).flex_none().rounded(crate::look::round(round)).overflow_hidden().bg(rgb(ground)).flex().items_center().justify_center().child(match file {
        Some(file) => img(file.clone()).size_full().rounded(crate::look::round(round)).object_fit(ObjectFit::Cover).into_any_element(),
        None => glyph("music", size * 0.6, note).into_any_element(),
    })
}

/// Each bar is at least 1.6x its width tall so it never reads as dots.
pub fn visualiser(levels: &[f32; BANDS], bars: usize, width: f32, gap: f32, max: f32, tint: u32) -> gpui::Div {
    let row = div().h(px(max)).flex().flex_none().items_center().gap(px(gap));
    row.children((0..bars).map(|i| {
        let band = if bars >= BANDS { i } else { i * (BANDS - 1) / (bars - 1).max(1) };
        let v = levels[band.min(BANDS - 1)].clamp(0., 1.).powf(1.6);
        div().w(px(width)).h(px((width * 1.6).max(max * (0.3 + 0.7 * v)))).rounded_full().bg(rgb(tint))
    }))
}

/// Static: an animated dot would redraw the island every frame.
pub fn recording_dot() -> AnyElement {
    div().size(px(8.)).flex_none().rounded_full().bg(rgb(color::bad())).into_any_element()
}

fn picture(p: &crate::notifications::Picture, size: f32) -> AnyElement {
    use crate::notifications::Picture;
    let el = match p {
        Picture::File(path) => img(crate::pictures::sharp(path, size)).size_full().into_any_element(),
        Picture::Pixels(image) => img(image.clone()).size_full().into_any_element(),
    };
    div().size(px(size)).flex_none().rounded(crate::look::round(4.)).overflow_hidden().child(el).into_any_element()
}

/// Minutes rounded up.
pub fn short_left(secs: u64) -> String {
    if secs >= 60 { format!("{}m", secs.div_ceil(60)) } else { format!("{secs}s") }
}

pub fn soon_said(minutes: i64) -> String {
    if minutes <= 0 { "now".into() } else { format!("in {minutes} min") }
}

pub fn soon_line(what: &str, minutes: i64) -> String {
    if minutes <= 0 { format!("Now: {what}") } else { format!("{what} {}", soon_said(minutes)) }
}

/// Stops propagation so the press doesn't reach the island.
pub fn join_button(id: &'static str, link: String, on_card: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(if on_card { 24. } else { 18. }))
        .px(px(if on_card { 12. } else { 8. }))
        .flex()
        .items_center()
        .rounded_full()
        .bg(rgb(color::default_fill()))
        .hover(|s| s.opacity(0.88))
        .cursor_pointer()
        .text_size(px(text::META))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color::on_default()))
        .role(gpui::Role::Button)
        .aria_label("Join Meeting")
        .child("Join")
        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            super::join(&link);
            if on_card {
                super::card::collapse(cx);
            }
        })
}

/// Glyphs use the bar's ink: a muted one would vanish over a busy wallpaper.
pub fn sides(face: &Face, levels: &[f32; BANDS]) -> (Option<AnyElement>, Option<AnyElement>) {
    let ink = color::text();
    let icon = |name: &'static str, tint: u32| glyph(name, ICON, tint).into_any_element();
    let number = |s: String, tint: u32| figures(div()).text_color(rgb(tint)).child(s).into_any_element();
    match face {
        Face::Recording(s) => (
            Some(recording_dot()),
            Some(div().flex().flex_none().items_center().gap(px(8.)).child(number(super::clock_of(*s), ink)).child(stop_mark(ink)).into_any_element()),
        ),
        Face::Component { run, name, line } => {
            let time = line.time(crate::extras::seconds_now());
            let text = if line.text.is_empty() { name } else { &line.text };
            // With a time, the text is what the pointer brings.
            let said = match time {
                Some(time) => number(time, ink),
                None => div().max_w(px(220.)).truncate().text_color(rgb(ink)).child(text.clone()).into_any_element(),
            };
            let buttons = line.buttons.iter().enumerate().map(|(i, b)| component_button(*run, i, b, ink));
            (
                Some(icon(if line.icon.is_empty() { "plug" } else { icon_of(&line.icon) }, ink)),
                Some(div().flex().flex_none().items_center().gap(px(8.)).child(said).children(buttons).into_any_element()),
            )
        }
        Face::Timer { left, paused: false } => (Some(icon("clock", ink)), Some(number(super::clock_of(*left), ink))),
        Face::Timer { left, paused: true } => (Some(icon("pause", color::muted())), Some(number(super::clock_of(*left), color::muted()))),
        Face::Soon { what, minutes, link, .. } => (
            Some(icon("calendar", ink)),
            Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(div().max_w(px(220.)).truncate().text_color(rgb(ink)).child(soon_line(what, *minutes)))
                    .when_some(link.clone(), |d, link| d.child(join_button("island-join", link, false)))
                    .into_any_element(),
            ),
        ),
        Face::PodsLow(p) => (Some(icon("airpods-pro", ink)), Some(number(format!("{p}%"), color::bad()))),
        Face::Setup(s) => match s.state.as_str() {
            "failed" => (Some(icon("download", color::bad())), Some(div().text_color(rgb(color::bad())).child("Try Again").into_any_element())),
            "waiting" => (Some(icon("wifi-off", color::muted())), Some(div().text_color(rgb(color::muted())).child("Waiting").into_any_element())),
            _ => (Some(icon("download", ink)), Some(number(format!("{}%", s.percent), ink))),
        },
        Face::Playing { art: file, going, .. } => {
            let still = [0.12; BANDS];
            (Some(bar_art(file.as_ref(), 18., 4.).into_any_element()), Some(visualiser(if *going { levels } else { &still }, 5, 2., 2., 13., ink).into_any_element()))
        }
        _ => (None, None),
    }
}

/// One of `ICONS`, which are all it can name.
fn icon_of(name: &str) -> &'static str {
    crate::component_tree::ICONS.iter().find(|i| **i == name).copied().unwrap_or("plug")
}

fn component_button(run: u32, i: usize, b: &crate::component_tree::IslandButton, ink: u32) -> AnyElement {
    let (id, at) = (b.id.clone(), ["island-button-1", "island-button-2"][i.min(1)]);
    let button = div().id(at).flex_none().flex().items_center().justify_center().role(gpui::Role::Button).aria_label(b.title.clone()).child(crate::look::placed(at));
    let button = if b.icon.is_empty() {
        button.h(px(18.)).px(px(8.)).rounded_full().bg(rgb(color::default_fill())).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::on_default())).child(b.title.clone())
    } else {
        button.size(px(ICON)).child(glyph(icon_of(&b.icon), ICON - 2., ink))
    };
    button
        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            super::components::pressed(run, Some(&id), cx);
        })
        .into_any_element()
}

fn stop_mark(ink: u32) -> AnyElement {
    div().size(px(ICON)).flex_none().rounded_full().border_1().border_color(rgb(ink)).flex().items_center().justify_center().child(div().size(px(5.)).rounded(crate::look::round(1.)).bg(rgb(ink))).into_any_element()
}

pub fn peek(face: &Face) -> Option<AnyElement> {
    let quiet = color::muted();
    let line = div().flex().flex_none().items_center().gap(px(6.)).text_size(px(text::META));
    let main = |t: String, most: f32| div().max_w(px(most)).truncate().font_weight(FontWeight::MEDIUM).text_color(rgb(color::text())).child(t);
    let soft = |t: String, most: f32| div().max_w(px(most)).truncate().text_color(rgb(quiet)).child(t);
    Some(
        match face {
            Face::Playing { title, artist, .. } if !title.is_empty() => line.child(main(title.clone(), 260.)).when(!artist.is_empty(), |d| d.child(soft(artist.clone(), 160.))),
            Face::Timer { paused, .. } => line.child(main(if *paused { "Timer Paused".into() } else { "Timer".into() }, 200.)).child(soft("Click for More".into(), 160.)),
            Face::Recording(_) => line.child(main("Recording Screen".into(), 200.)).child(soft("Click to Stop".into(), 160.)),
            Face::Component { name, line: l, .. } => line.child(main(if l.text.is_empty() { name.clone() } else { l.text.clone() }, 200.)).when(!l.text.is_empty(), |d| d.child(soft(name.clone(), 160.))),
            Face::Soon { what, about, .. } => line.child(main(what.clone(), 260.)).when(!about.is_empty(), |d| d.child(soft(about.clone(), 220.))),
            Face::PodsLow(_) => line.child(main("AirPods Battery Low".into(), 200.)).child(soft("Click for More".into(), 160.)),
            Face::Setup(s) => line.child(main(if s.state == "failed" { "Setup Incomplete".into() } else { "Setting Up Your Computer".into() }, 220.)).child(soft(s.said().into(), 180.)),
            _ => return None,
        }
        .into_any_element(),
    )
}

pub fn centre(face: &Face) -> Option<AnyElement> {
    let on = color::text();
    let quiet = color::muted();
    let row = div().flex().flex_none().items_center().gap(px(7.)).font_weight(FontWeight::MEDIUM).text_color(rgb(on));
    let soft = |text: String| figures(div()).text_color(rgb(quiet)).font_weight(FontWeight::NORMAL).child(text);
    let icon = |name: &'static str| glyph(name, ICON, on);
    Some(
        match face {
            Face::Level(l) => row
                .child(icon(l.icon))
                .child(div().max_w(px(180.)).truncate().child(l.name.clone()))
                .child(div().ml(px(3.)).w(px(112.)).flex().child(crate::osd::track("island-level", l.along(), l.muted, l.kind, crate::osd::On::Bar, 4., 1.))),
            Face::Note { app, summary, picture: p } => row
                .child(match p {
                    Some(p) => picture(p, 18.),
                    None => icon("bell").into_any_element(),
                })
                .child(div().max_w(px(140.)).truncate().child(app.clone()))
                .child(div().max_w(px(300.)).truncate().text_color(rgb(quiet)).font_weight(FontWeight::NORMAL).child(summary.clone())),
            Face::Bluetooth { name, icon: i, battery } => row
                .child(icon(i))
                .child(div().max_w(px(200.)).truncate().child(name.clone()))
                .child(soft("Connected".into()))
                .when_some(*battery, |d, b| d.child(figures(div()).ml(px(6.)).flex().items_center().gap(px(5.)).font_weight(FontWeight::NORMAL).child(crate::airpods::ring(Some(crate::pods::Charge { percent: b, charging: false }), 15., 1., crate::airpods::Ink::bar())).child(format!("{b}%")))),
            Face::AirPods { name, charge, glyph: g } => row
                .min_w(px(280.))
                .justify_between()
                .gap(px(18.))
                .child(div().flex().items_center().gap(px(8.)).child(glyph(g, 18., on)).child(div().max_w(px(200.)).truncate().child(name.clone())))
                .child(match charge {
                    Some(c) => figures(div()).flex().items_center().gap(px(5.)).font_weight(FontWeight::NORMAL).child(crate::airpods::ring(Some(*c), 15., 1., crate::airpods::Ink::bar())).child(format!("{}%", c.percent)),
                    None => soft("Connected".into()),
                }),
            Face::Shot => row.child(icon("camera")).child("Screenshot").child(soft("Copied".into())),
            Face::Charging { percent, until_full } => row
                .child(icon("battery-charging"))
                .child("Charging")
                .child(figures(div()).font_weight(FontWeight::NORMAL).child(format!("{percent}%")))
                .when_some(until_full.clone(), |d, t| d.child(soft(format!("{t} until full")))),
            Face::Focus { on: is_on, sleep } => row
                .child(icon(if *sleep { "bed" } else { "moon" }))
                .child(if *sleep { "Sleep" } else { "Do Not Disturb" })
                .child(soft(if *is_on { "On".into() } else { "Off".into() })),
            Face::Done => row.child(icon("clock")).child("Timer Done"),
            Face::SetUp { ok: true } => row.child(icon("check")).child("Your Computer Is Ready").child(soft("Apps Installed".into())),
            Face::SetUp { ok: false } => row.child(glyph("download", ICON, color::bad())).child("Setup Incomplete").child(soft("Click to Try Again".into())),
            Face::Kept { count, name } => row
                .child(icon("inbox"))
                .child("On the Shelf")
                .child(div().max_w(px(180.)).truncate().text_color(rgb(quiet)).font_weight(FontWeight::NORMAL).child(if *count == 1 { name.clone() } else { format!("{count} files") })),
            _ => return None,
        }
        .into_any_element(),
    )
}

/// Scaled by `k` (0..1) so it grows with the bubble instead of being clipped.
pub fn bubble_inside(face: &Face, k: f32) -> AnyElement {
    let k = k.clamp(0.01, 1.);
    match face {
        Face::Playing { art: file, .. } => div().size(px(18. * k)).rounded_full().overflow_hidden().flex().items_center().justify_center().child(match file {
            // The parent's rounding doesn't clip images.
            Some(file) => img(file.clone()).size_full().rounded_full().object_fit(ObjectFit::Cover).into_any_element(),
            None => glyph("music", 11. * k, color::text()).into_any_element(),
        }).into_any_element(),
        Face::Recording(_) => div().size(px(8. * k)).flex_none().rounded_full().bg(rgb(color::bad())).into_any_element(),
        Face::Component { line, .. } => glyph(if line.icon.is_empty() { "plug" } else { icon_of(&line.icon) }, 12. * k, color::text()).into_any_element(),
        Face::Timer { left, paused } => figures(div()).text_size(px(10. * k)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(if *paused { color::muted() } else { color::text() })).child(short_left(*left)).into_any_element(),
        Face::Soon { .. } => glyph("calendar", 12. * k, color::text()).into_any_element(),
        Face::PodsLow(_) => glyph("airpods-pro", 13. * k, color::bad()).into_any_element(),
        Face::Setup(s) => glyph("download", 12. * k, if s.state == "failed" { color::bad() } else { color::text() }).into_any_element(),
        _ => div().into_any_element(),
    }
}

pub fn said_of(face: &Face) -> String {
    match face {
        Face::Clock => "Clock. Click for Calendar and more.".into(),
        Face::Level(l) => l.said(),
        Face::Shot => "Screenshot taken".into(),
        Face::Charging { percent, until_full } => format!("Charging, {percent}%{}", until_full.as_ref().map_or(String::new(), |t| format!(", {t} until full"))),
        Face::Focus { on, sleep } => format!("{} {}", if *sleep { "Sleep" } else { "Do Not Disturb" }, if *on { "on" } else { "off" }),
        Face::Note { app, summary, .. } => format!("{app}: {summary}"),
        Face::Done => "Timer done".into(),
        Face::Bluetooth { name, battery, .. } => format!("{name} connected{}", battery.map_or(String::new(), |b| format!(", battery {b}%"))),
        Face::Kept { count, .. } => format!("{count} on the shelf"),
        Face::AirPods { name, charge, .. } => format!("{name} connected{}", charge.map_or(String::new(), |c| format!(", battery {}%{}", c.percent, if c.charging { ", charging" } else { "" }))),
        Face::PodsLow(p) => format!("AirPods battery low, {p}%"),
        Face::Setup(s) if s.state == "failed" => "Setup incomplete. Click to try again.".into(),
        Face::Setup(s) => format!("Setting up your computer, {}. {}", if s.state == "waiting" { "waiting for a network".to_string() } else { format!("{}%", s.percent) }, s.said()),
        Face::SetUp { ok: true } => "Your computer is ready".into(),
        Face::SetUp { ok: false } => "Setup incomplete. Click to try again.".into(),
        Face::Recording(s) => format!("Recording, {}. Click to stop.", super::clock_of(*s)),
        Face::Component { name, line, .. } => {
            let time = line.time(crate::extras::seconds_now()).map_or(String::new(), |t| format!(", {t}"));
            if line.text.is_empty() { format!("{name}{time}") } else { format!("{name}: {}{time}", line.text) }
        }
        Face::Timer { left, paused } => format!("Timer{}, {} remaining", if *paused { " paused" } else { "" }, super::clock_of(*left)),
        Face::Soon { what, minutes, link, .. } => format!("{}{}", if *minutes <= 0 { format!("Now: {what}") } else { format!("{what}, {}", soon_said(*minutes)) }, if link.is_some() { ". Join available." } else { "" }),
        Face::Playing { title, artist, going, .. } => format!("{} {title}, {artist}", if *going { "Playing" } else { "Paused" }),
    }
}
