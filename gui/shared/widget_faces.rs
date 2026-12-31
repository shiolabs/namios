//! Renders each desktop widget from a `Data` snapshot: live on the desktop, `sample()` in Settings.
// Included by both nami-gui and nami-desktop; each uses only part of it.
#![allow(dead_code)]

use crate::look::Type as _;
use std::f32::consts::PI;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Div, ElementId, FontFeatures, FontWeight, MouseButton, ObjectFit, PathBuilder, Rgba, SharedString, StyledImage, canvas, div, img, point, relative, rgb, rgba};

use crate::icons::glyph;
use crate::look::{color, px, shape, text};
use crate::widget_layout::{Item, Kind, Size};

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Weather {
    pub place: String,
    pub now: i32,
    pub code: u64,
    pub day: bool,
    pub high: i32,
    pub low: i32,
    /// Hour label, WMO code, temperature, is day.
    pub hours: Vec<(String, u64, i32, bool)>,
    /// Weekday, WMO code, high, low.
    pub days: Vec<(String, u64, i32, i32)>,
    /// Set when showing cached data while offline.
    pub stale: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum WeatherNow {
    Waiting,
    Here(Weather),
    Offline,
}

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Playing {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub going: bool,
    pub art: Option<PathBuf>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Charge {
    pub name: String,
    pub icon: &'static str,
    pub percent: u32,
    pub charging: bool,
    pub art: Option<(u16, crate::pods_art::Part)>,
    pub address: String,
}

impl Charge {
    pub fn new(name: impl Into<String>, icon: &'static str, percent: u32, charging: bool) -> Charge {
        Charge { name: name.into(), icon, percent, charging, art: None, address: String::new() }
    }
}

pub fn pods_charges(p: &crate::pods::Pods) -> Vec<Charge> {
    use crate::pods::Buds;
    use crate::pods_art::Part;
    let kind = p.kind();
    let glyph = crate::pods::glyph(&kind);
    let one = |name: String, part: Part, c: crate::pods::Charge| Charge { name, icon: glyph, percent: c.percent, charging: c.charging, art: Some((p.model, part)), address: p.address.clone() };
    let mut all = Vec::new();
    if let Some(c) = p.single {
        all.push(one(p.name.clone(), Part::Left, c));
        return all;
    }
    match crate::pods::buds(p.left, p.right) {
        Buds::Together(c) => all.push(one(p.name.clone(), Part::Left, c)),
        Buds::Apart { left, right } => {
            all.extend(left.map(|c| one("Left".into(), Part::Left, c)));
            all.extend(right.map(|c| one("Right".into(), Part::Right, c)));
        }
    }
    all.extend(p.case.map(|c| one("Case".into(), Part::Case, c)));
    all
}

#[derive(Clone, PartialEq, Debug)]
pub enum Picture {
    Glyph(&'static str),
    File(PathBuf),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub name: String,
    pub picture: Picture,
}

#[derive(Clone, PartialEq, Debug)]
pub struct City {
    pub name: String,
    pub time: String,
    pub hour: u32,
    pub minute: u32,
    pub apart: String,
}

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Data {
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub time: String,
    pub weekday: String,
    pub date: String,
    pub here: String,
    /// Month is 0-based.
    pub year: i32,
    pub month: u32,
    pub today: u32,
    pub cities: Vec<City>,
    pub events: Vec<(String, String)>,
    pub weather: Option<WeatherNow>,
    pub fahrenheit: bool,
    pub processor: u32,
    pub memory: u32,
    pub memory_said: String,
    pub disk: u32,
    pub disk_said: String,
    /// Roughly the last minute, 0 to 100, oldest first.
    pub processor_history: Vec<f32>,
    pub memory_history: Vec<f32>,
    pub charges: Vec<Charge>,
    pub playing: Option<Playing>,
    pub photo: Option<PathBuf>,
    pub note: String,
    pub places: Vec<Place>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    PlayPause,
    Next,
    Previous,
    Place(usize),
}

pub type Act = Rc<dyn Fn(Do, &mut App)>;

/// `quiet` when windows cover the widget; accent colours turn grey.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Look {
    pub quiet: bool,
}

impl Look {
    /// The only own colour widgets use.
    fn today(self) -> u32 {
        if self.quiet { color::muted() } else { color::today() }
    }
    fn ink(self) -> u32 {
        if self.quiet { color::muted() } else { color::fill() }
    }
    fn label(self) -> u32 {
        color::muted()
    }
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn numbers() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

fn label(text: impl Into<SharedString>) -> Div {
    div().text_size(px(text::META)).line_height(px(16.)).text_color(rgb(color::muted())).truncate().child(text.into())
}

fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(text::CALLOUT)).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD).truncate().child(text.into())
}

fn big(text: impl Into<SharedString>, size: f32) -> Div {
    div().type_size(size).font_weight(FontWeight::MEDIUM).font_features(numbers()).child(text.into())
}

fn clock_text(time: &str, size: f32) -> Div {
    match time.rsplit_once(' ').filter(|(_, half)| matches!(*half, "AM" | "PM" | "am" | "pm")) {
        Some((digits, half)) => div().flex().items_baseline().gap(px(4.)).whitespace_nowrap().child(big(digits.to_string(), size)).child(div().text_size(px(size * 0.4)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child(half.to_string())),
        None => big(time.to_string(), size).whitespace_nowrap(),
    }
}

fn empty(icon: &'static str, line: &str) -> Div {
    div().size_full().flex().flex_col().items_center().justify_center().gap(px(8.)).px(px(6.)).child(glyph(icon, 26., color::faint())).child(div().text_size(px(text::META)).line_height(px(16.)).text_color(rgb(color::muted())).text_center().child(line.to_string()))
}

pub fn frame(size: Size, fill: Rgba) -> Div {
    let (w, h) = size.pixels();
    div()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .relative()
        .overflow_hidden()
        .rounded(crate::look::round(RADIUS))
        .bg(fill)
        .border_1()
        .border_color(crate::look::line_or(if crate::look::desktop_lens().is_some() { crate::look::glass_line() } else { rgba((color::card_line() << 8) | 0xb0) }))
        .shadow(crate::look::material(crate::look::Depth::Panel))
        .text_color(rgb(color::text()))
        .font_family(crate::look::font())
}

pub const RADIUS: f32 = 22.;

/// `key` makes element ids unique per widget.
pub fn face(key: usize, item: &Item, d: &Data, look: Look, act: Act) -> AnyElement {
    let inside = || div().size_full().p(px(16.)).flex().flex_col();
    match item.kind {
        Kind::Clock => clock(key, item.size, d, look, inside()).into_any_element(),
        Kind::Calendar => calendar(item.size, d, look, inside()).into_any_element(),
        Kind::Weather => weather(item.size, d, look, inside()).into_any_element(),
        Kind::System => system(item.size, d, look, inside()).into_any_element(),
        Kind::Battery => battery(item.size, d, look, inside()).into_any_element(),
        Kind::Playing => playing(key, item.size, d, look, act, inside()).into_any_element(),
        Kind::Photos => photos(item.size, d, look).into_any_element(),
        Kind::Note => note(item.size, d, look, inside()).into_any_element(),
        Kind::Places => places(key, item.size, d, look, act, inside()).into_any_element(),
        // Drawn from what it says (component_widget.rs); here, where nothing runs, its name.
        Kind::Component(_) => empty(item.kind.icon(), item.kind.name()).into_any_element(),
    }
}

// The clock.

fn analog(hour: u32, minute: u32, size: f32, look: Look) -> impl IntoElement {
    let (ink, tick, faint, accent, ground) = (color::text(), color::muted(), color::faint(), look.ink(), color::soft());
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            use gpui::px;
            let (x0, y0): (f32, f32) = (bounds.origin.x.into(), bounds.origin.y.into());
            let r: f32 = f32::from(bounds.size.width.min(bounds.size.height)) / 2.;
            let (cx, cy) = (x0 + f32::from(bounds.size.width) / 2., y0 + f32::from(bounds.size.height) / 2.);
            let at = |angle: f32, length: f32| (cx + angle.sin() * length, cy - angle.cos() * length);
            let mut b = PathBuilder::fill();
            b.move_to(point(px(cx - r), px(cy)));
            b.arc_to(point(px(r), px(r)), px(0.), false, true, point(px(cx + r), px(cy)));
            b.arc_to(point(px(r), px(r)), px(0.), false, true, point(px(cx - r), px(cy)));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, rgb(ground));
            }
            for i in 0..60 {
                let angle = i as f32 * PI / 30.;
                let (long, colour, width) = if i % 15 == 0 { (0.16, tick, 2.) } else if i % 5 == 0 { (0.11, tick, 1.5) } else { (0.05, faint, 1.) };
                if i % 5 != 0 && r < 50. {
                    continue;
                }
                let (a, b2) = (at(angle, r * 0.9), at(angle, r * (0.9 - long)));
                let mut s = PathBuilder::stroke(px(width));
                s.move_to(point(px(a.0), px(a.1)));
                s.line_to(point(px(b2.0), px(b2.1)));
                if let Ok(path) = s.build() {
                    window.paint_path(path, rgb(colour));
                }
            }
            let hand = |window: &mut gpui::Window, angle: f32, length: f32, width: f32, colour: u32| {
                let w = width / 2.;
                let (tip, tail) = (at(angle, length), at(angle + PI, w * 2.));
                let (nx, ny) = (angle.cos() * w, angle.sin() * w);
                let mut b = PathBuilder::fill();
                b.move_to(point(px(tail.0 + nx), px(tail.1 + ny)));
                b.line_to(point(px(tip.0 + nx), px(tip.1 + ny)));
                b.arc_to(point(px(w), px(w)), px(0.), false, false, point(px(tip.0 - nx), px(tip.1 - ny)));
                b.line_to(point(px(tail.0 - nx), px(tail.1 - ny)));
                b.arc_to(point(px(w), px(w)), px(0.), false, false, point(px(tail.0 + nx), px(tail.1 + ny)));
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, rgb(colour));
                }
            };
            let minutes = (hour % 12) as f32 * 60. + minute as f32;
            hand(window, minutes / 720. * 2. * PI, r * 0.5, (r * 0.075).max(3.), ink);
            hand(window, minute as f32 / 60. * 2. * PI, r * 0.76, (r * 0.05).max(2.), ink);
            let dot = (r * 0.06).max(2.5);
            let mut b = PathBuilder::fill();
            b.move_to(point(px(cx - dot), px(cy)));
            b.arc_to(point(px(dot), px(dot)), px(0.), false, true, point(px(cx + dot), px(cy)));
            b.arc_to(point(px(dot), px(dot)), px(0.), false, true, point(px(cx - dot), px(cy)));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, rgb(accent));
            }
        },
    )
    .size(px(size))
    .flex_none()
}

fn clock(_key: usize, size: Size, d: &Data, look: Look, inside: Div) -> Div {
    match size {
        Size::Small => inside.items_center().justify_center().gap(px(6.)).child(analog(d.hour, d.minute, 110., look)).child(label(d.here.clone())),
        _ if d.cities.is_empty() => inside
            .flex_row()
            .items_center()
            .gap(px(20.))
            .child(analog(d.hour, d.minute, 132., look))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(clock_text(&d.time, 40.)).child(title(d.weekday.clone())).child(label(format!("{} · {}", d.date, d.here)))),
        _ => inside
            .flex_row()
            .gap(px(16.))
            .child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(div().flex().flex_col().gap(px(2.)).child(label(d.here.clone())).child(clock_text(&d.time, 34.)))
                    .child(div().flex().flex_col().child(title(d.weekday.clone())).child(label(d.date.clone()))),
            )
            .child(div().w(px(1.)).h_full().bg(rgb(color::line())))
            .child(div().flex_1().min_w_0().flex().flex_col().justify_around().children(d.cities.iter().take(3).map(|c| {
                div()
                    .flex()
                    .flex_col()
                    .child(div().flex().items_baseline().justify_between().gap(px(8.)).child(div().flex_1().min_w_0().child(title(c.name.clone()))).child(div().flex_none().text_size(px(text::SECTION)).font_weight(FontWeight::MEDIUM).font_features(numbers()).child(c.time.clone())))
                    .child(label(c.apart.clone()))
            }))),
    }
}

// The calendar.

fn days_in(year: i32, month: u32) -> u32 {
    match month {
        1 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        1 => 28,
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}

/// Monday = 0; month 0-based.
fn first_weekday(year: i32, month: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 2 { year - 1 } else { year };
    let sunday_first = (y + y / 4 - y / 100 + y / 400 + T[month as usize % 12] + 1).rem_euclid(7);
    ((sunday_first + 6) % 7) as u32
}

pub fn month_weeks(year: i32, month: u32) -> Vec<[Option<u32>; 7]> {
    let (first, n) = (first_weekday(year, month), days_in(year, month));
    let mut weeks = Vec::new();
    let mut day = 1i32 - first as i32;
    while day <= n as i32 {
        let mut week = [None; 7];
        for slot in week.iter_mut() {
            if day >= 1 && day <= n as i32 {
                *slot = Some(day as u32);
            }
            day += 1;
        }
        weeks.push(week);
    }
    weeks
}

fn month_grid(d: &Data, look: Look, cell: f32, text: f32, tall: f32) -> Div {
    let weekend = |i: usize| i >= 5;
    let weeks = month_weeks(d.year, d.month);
    let row = (cell * 0.86).min(tall / weeks.len().max(1) as f32 - 1.);
    // Today's circle fits two digits whatever the row height, possibly reaching into the gaps.
    let round = (cell * 0.74).min(row + 4.).max(text * 1.75);
    div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .child(div().flex().children(["M", "T", "W", "T", "F", "S", "S"].into_iter().enumerate().map(move |(i, l)| {
            div().w(px(cell)).flex().justify_center().text_size(px(text - 2.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(if weekend(i) { color::faint() } else { color::muted() })).child(l)
        })))
        .children(weeks.into_iter().map(move |week| {
            div().flex().children(week.into_iter().enumerate().map(|(i, day)| {
                let today = day == Some(d.today);
                div()
                    .w(px(cell))
                    .h(px(row))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(round))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .text_size(px(text))
                            .font_features(numbers())
                            .when(weekend(i), |c| c.text_color(rgb(color::muted())))
                            .when(today, |c| c.bg(rgb(look.today())).text_color(rgb(if look.quiet { color::on_text() } else { color::on_today() })).font_weight(FontWeight::SEMIBOLD))
                            .children(day.map(|n| n.to_string())),
                    )
            }))
        }))
}

fn events(d: &Data, n: usize, look: Look) -> Div {
    let list = div().flex().flex_col().gap(px(6.));
    if d.events.is_empty() {
        return list.child(label("No upcoming events"));
    }
    list.children(d.events.iter().take(n).map(|(when, what)| {
        div()
            .flex()
            .gap(px(8.))
            .child(div().w(px(3.)).flex_none().rounded_full().bg(rgb(look.label())))
            .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_size(px(text::CALLOUT)).line_height(px(17.)).font_weight(FontWeight::MEDIUM).truncate().child(what.clone())).child(label(when.clone())))
    }))
}

fn calendar(size: Size, d: &Data, look: Look, inside: Div) -> Div {
    let day = || div().flex().flex_col().child(div().text_size(px(text::CALLOUT)).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(look.label())).child(d.weekday.clone())).child(big(d.today.to_string(), 44.));
    match size {
        Size::Small if !d.events.is_empty() => inside.justify_between().child(day()).child(events(d, 1, look)),
        Size::Small => inside.p(px(12.)).gap(px(4.)).child(div().px(px(3.)).flex().justify_between().child(div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(look.label())).child(MONTHS[d.month as usize % 12])).child(label(d.weekday.clone()))).child(month_grid(d, look, 20., 10., 104.)),
        Size::Medium => inside
            .flex_row()
            .gap(px(14.))
            .child(div().w(px(118.)).flex_none().flex().flex_col().justify_between().child(day()).child(events(d, 1, look)))
            .child(div().flex_1().flex().flex_col().gap(px(2.)).child(div().text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(look.label())).child(MONTHS[d.month as usize % 12])).child(month_grid(d, look, 26., 11., 98.))),
        Size::Large => inside
            .gap(px(10.))
            .child(div().flex().items_baseline().justify_between().child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(MONTHS[d.month as usize % 12])).child(label(d.year.to_string())))
            .child(month_grid(d, look, 44., 13., 200.))
            .child(div().h(px(1.)).bg(rgb(color::line())))
            .child(events(d, 2, look)),
    }
}

// The weather.

pub fn weather_icon(code: u64, day: bool) -> &'static str {
    match code {
        0 | 1 if day => "sun",
        0 | 1 => "moon",
        2 if day => "cloud-sun",
        2 | 3 => "cloud",
        45 | 48 => "cloud-fog",
        71..=77 | 85 | 86 => "snow",
        95.. => "storm",
        _ => "rain",
    }
}

pub fn weather_words(code: u64) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61 | 80 => "Light rain",
        63 | 81 => "Rain",
        65 | 82 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 | 85 => "Light snow",
        73 | 75 | 86 => "Snow",
        77 => "Snow grains",
        95.. => "Thunderstorm",
        _ => "Rain",
    }
}

fn weather(size: Size, d: &Data, look: Look, inside: Div) -> Div {
    let w = match &d.weather {
        None => return inside.child(empty("cloud-sun", "Weather isn't available yet.")),
        Some(WeatherNow::Waiting) => return inside.child(empty("cloud-sun", "Loading weather…")),
        Some(WeatherNow::Offline) => return inside.child(empty("cloud", "Connect to the internet to see the weather.")),
        Some(WeatherNow::Here(w)) => w,
    };
    let icon = |code: u64, day: bool, size: f32| glyph(weather_icon(code, day), size, if look.quiet { color::muted() } else { color::text() });
    let place = div().flex().items_center().gap(px(4.)).child(title(w.place.clone())).when(w.stale.is_none(), |d| d.child(glyph("location", 11., color::muted())));
    let now = div().flex().flex_col().child(place).child(big(format!("{}°", w.now), 44.).font_weight(FontWeight::NORMAL));
    let about = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(icon(w.code, w.day, 20.))
        .child(div().text_size(px(text::CALLOUT)).line_height(px(17.)).font_weight(FontWeight::MEDIUM).truncate().child(weather_words(w.code)))
        .child(label(w.stale.clone().unwrap_or_else(|| format!("H {}°  L {}°", w.high, w.low))));
    let hours = |n: usize| {
        div().flex().justify_between().children(w.hours.iter().take(n).enumerate().map(|(i, (hour, code, t, day))| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.))
                .child(div().text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).font_features(numbers()).child(if i == 0 { "Now".to_string() } else { hour.clone() }))
                .child(icon(*code, *day, 18.))
                .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).font_features(numbers()).child(format!("{t}°")))
        }))
    };
    match size {
        Size::Small => inside.justify_between().child(now).child(about),
        Size::Medium => inside
            .justify_between()
            .child(div().flex().justify_between().items_start().child(now).child(div().items_end().flex().flex_col().gap(px(2.)).child(icon(w.code, w.day, 20.)).child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(weather_words(w.code))).child(label(w.stale.clone().unwrap_or_else(|| format!("H {}°  L {}°", w.high, w.low))))))
            .child(hours(6)),
        Size::Large => {
            let (lowest, highest) = w.days.iter().fold((i32::MAX, i32::MIN), |(lo, hi), (_, _, h, l)| (lo.min(*l), hi.max(*h)));
            let range = (highest - lowest).max(1) as f32;
            inside
                .gap(px(14.))
                .child(div().flex().justify_between().items_start().child(now).child(div().items_end().flex().flex_col().gap(px(2.)).child(icon(w.code, w.day, 20.)).child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(weather_words(w.code))).child(label(w.stale.clone().unwrap_or_else(|| format!("H {}°  L {}°", w.high, w.low))))))
                .child(hours(6))
                .child(div().h(px(1.)).bg(rgb(color::line())))
                .child(div().flex().flex_col().gap(px(7.)).children(w.days.iter().take(5).enumerate().map(|(i, (day, code, high, low))| {
                    let (from, to) = ((*low - lowest) as f32 / range, (*high - lowest) as f32 / range);
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_size(px(text::CALLOUT))
                        .font_features(numbers())
                        .child(div().w(px(48.)).font_weight(FontWeight::MEDIUM).child(if i == 0 { "Today".to_string() } else { day.clone() }))
                        .child(div().w(px(24.)).child(icon(*code, true, 17.)))
                        .child(div().w(px(32.)).text_color(rgb(color::muted())).child(format!("{low}°")))
                        .child(div().flex_1().h(px(5.)).rounded_full().bg(rgb(color::soft())).relative().child(div().absolute().top_0().h_full().rounded_full().bg(rgb(look.ink())).left(relative(from)).w(relative((to - from).max(0.06)))))
                        .child(div().w(px(32.)).flex().justify_end().child(format!("{high}°")))
                })))
        }
    }
}

// System load.

fn spark(values: Vec<f32>, tone: u32) -> impl IntoElement {
    let ground = color::line();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            use gpui::px;
            let (x0, y0): (f32, f32) = (bounds.origin.x.into(), bounds.origin.y.into());
            let (w, h): (f32, f32) = (bounds.size.width.into(), bounds.size.height.into());
            let mut b = PathBuilder::stroke(px(1.));
            b.move_to(point(px(x0), px(y0 + h - 0.5)));
            b.line_to(point(px(x0 + w), px(y0 + h - 0.5)));
            if let Ok(path) = b.build() {
                window.paint_path(path, rgb(ground));
            }
            if values.len() < 2 {
                return;
            }
            const KEPT: f32 = 60.;
            let n = values.len();
            let points: Vec<(f32, f32)> = values.iter().enumerate().map(|(i, v)| (x0 + w - (n - 1 - i) as f32 * w / (KEPT - 1.), y0 + h - (v / 100.).clamp(0., 1.) * (h - 2.) - 1.)).collect();
            let trace = |b: &mut PathBuilder| {
                for pair in points.windows(2) {
                    let middle = ((pair[0].0 + pair[1].0) / 2., (pair[0].1 + pair[1].1) / 2.);
                    b.curve_to(point(px(middle.0), px(middle.1)), point(px(pair[0].0), px(pair[0].1)));
                }
                if let Some(last) = points.last() {
                    b.line_to(point(px(last.0), px(last.1)));
                }
            };
            let mut fill = PathBuilder::fill();
            fill.move_to(point(px(points[0].0), px(y0 + h)));
            fill.line_to(point(px(points[0].0), px(points[0].1)));
            trace(&mut fill);
            fill.line_to(point(px(x0 + w), px(y0 + h)));
            fill.close();
            if let Ok(path) = fill.build() {
                window.paint_path(path, rgba((tone << 8) | 0x2a));
            }
            let mut stroke = PathBuilder::stroke(px(1.75));
            stroke.move_to(point(px(points[0].0), px(points[0].1)));
            trace(&mut stroke);
            if let Ok(path) = stroke.build() {
                window.paint_path(path, rgb(tone));
            }
        },
    )
    .w_full()
    .h_full()
}

fn meter(percent: u32, tone: u32) -> Div {
    div().h(px(5.)).w_full().rounded_full().bg(rgb(color::soft())).child(div().h_full().rounded_full().bg(rgb(tone)).w(relative(percent.min(100) as f32 / 100.)))
}

fn system(size: Size, d: &Data, look: Look, inside: Div) -> Div {
    let tone = look.ink();
    match size {
        Size::Small => inside
            .justify_between()
            .child(div().flex().flex_col().child(label("Processor")).child(big(format!("{}%", d.processor), 32.)))
            .child(div().h(px(30.)).child(spark(d.processor_history.clone(), tone)))
            .child(div().flex().flex_col().gap(px(5.)).children([("Memory", d.memory), ("Disk", d.disk)].map(|(l, p)| div().flex().flex_col().gap(px(3.)).child(div().flex().justify_between().child(label(l)).child(div().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).font_features(numbers()).child(format!("{p}%")))).child(meter(p, tone))))),
        _ => {
            let column = |name: &str, percent: u32, said: String, chart: AnyElement| {
                div().flex_1().min_w_0().flex().flex_col().justify_between().child(div().flex().flex_col().child(label(name.to_string())).child(big(format!("{percent}%"), 28.))).child(div().h(px(40.)).flex().items_end().child(chart)).child(label(said))
            };
            inside
                .flex_row()
                .gap(px(16.))
                .child(column("Processor", d.processor, "Last minute".into(), spark(d.processor_history.clone(), tone).into_any_element()))
                .child(column("Memory", d.memory, d.memory_said.clone(), spark(d.memory_history.clone(), tone).into_any_element()))
                .child(column("Disk", d.disk, d.disk_said.clone(), div().w_full().pb(px(4.)).child(meter(d.disk, tone)).into_any_element()))
        }
    }
}

// Batteries.

fn ring(c: &Charge, size: f32, tone: u32) -> impl IntoElement {
    let percent = c.percent;
    let inner = match c.art {
        Some((model, part)) => crate::pods_art::picture(&crate::pods::model(model), part, size * 0.52, color::text(), None).into_any_element(),
        None => glyph(c.icon, size * 0.36, color::text()).into_any_element(),
    };
    let track = color::soft();
    div()
        .size(px(size))
        .flex_none()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    use gpui::px;
                    let width = f32::from(bounds.size.width);
                    let r = width / 2. - 3.;
                    let (cx, cy) = (f32::from(bounds.origin.x) + width / 2., f32::from(bounds.origin.y) + width / 2.);
                    let at = |a: f32| point(px(cx + a.sin() * r), px(cy - a.cos() * r));
                    let mut b = PathBuilder::stroke(px(5.));
                    b.move_to(at(0.));
                    b.arc_to(point(px(r), px(r)), px(0.), false, true, at(PI));
                    b.arc_to(point(px(r), px(r)), px(0.), false, true, at(0.));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, rgb(track));
                    }
                    let part = (percent.min(100) as f32 / 100.).max(0.01) * 2. * PI;
                    let mut b = PathBuilder::stroke(px(5.));
                    b.move_to(at(0.));
                    b.arc_to(point(px(r), px(r)), px(0.), part > PI, true, at(part.min(2. * PI - 0.001)));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, rgb(tone));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(inner)
}

fn percent_of(c: &Charge, size: f32) -> Div {
    div().flex().items_center().gap(px(2.)).text_size(px(size)).font_weight(FontWeight::MEDIUM).font_features(numbers()).when(c.charging, |d| d.child(glyph("zap", size * 0.8, color::good()))).child(format!("{}%", c.percent))
}

/// Green while charging, red at 10% or below.
fn battery(size: Size, d: &Data, look: Look, inside: Div) -> Div {
    let tone = |c: &Charge| if c.charging { color::good() } else if c.percent <= 10 { color::bad() } else { look.ink() };
    if d.charges.is_empty() {
        return inside.child(empty("battery", "No batteries found. Connected devices appear here."));
    }
    match size {
        Size::Small if d.charges.len() >= 3 => inside.justify_center().child(
            div().flex().flex_wrap().justify_center().gap(px(14.)).children(d.charges.iter().take(4).map(|c| ring(c, 56., tone(c)))),
        ),
        Size::Small => {
            let main = &d.charges[0];
            inside
                .justify_between()
                .child(div().flex().justify_between().items_start().child(ring(main, 60., tone(main))).children(d.charges.get(1).map(|c| ring(c, 36., tone(c)))))
                .child(div().flex().flex_col().child(big(format!("{}%", main.percent), 30.)).child(label(if main.charging { format!("{} · Charging", main.name) } else { main.name.clone() })))
        }
        Size::Medium => inside.flex_row().items_center().justify_around().children(d.charges.iter().take(4).map(|c| {
            div().flex().flex_col().items_center().gap(px(8.)).child(ring(c, 62., tone(c))).child(percent_of(c, text::BODY))
        })),
        Size::Large => inside.gap(px(4.)).children(d.charges.iter().take(6).map(|c| {
            div()
                .h(px(50.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(ring(c, 44., tone(c)))
                .child(div().flex_1().min_w_0().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).truncate().child(c.name.clone()))
                .child(percent_of(c, text::BODY))
        })),
    }
}

// What's playing.

fn control(id: ElementId, icon: &'static str, size: f32, filled: bool, what: Do, act: Act) -> impl IntoElement {
    div()
        .id(id)
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .when(filled, |d| d.bg(rgb(color::fill())))
        .when(!filled, |d| d.hover(|s| s.bg(color::hover_pill())))
        .active(|s| s.opacity(0.7))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            act(what, cx)
        })
        .child(glyph(icon, size * 0.42, if filled { color::on_text() } else { color::text() }))
}

fn art(p: &Playing, size: f32, look: Look) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .rounded(crate::look::round(if size > 80. { shape::CARD } else { shape::CONTROL }))
        .overflow_hidden()
        .bg(rgb(color::soft()))
        .flex()
        .items_center()
        .justify_center()
        .child(match &p.art {
            Some(file) => img(file.clone()).size_full().object_fit(ObjectFit::Cover).grayscale(look.quiet).into_any_element(),
            None => glyph("music", size * 0.4, color::muted()).into_any_element(),
        })
}

fn playing(key: usize, size: Size, d: &Data, look: Look, act: Act, inside: Div) -> Div {
    let Some(p) = &d.playing else { return inside.child(empty("music", "Not Playing")) };
    let id = |what: &str| ElementId::Name(format!("widget-{key}-{what}").into());
    let words = div().flex().flex_col().min_w_0().child(div().text_size(px(text::BODY)).line_height(px(18.)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(p.title.clone())).child(label(p.artist.clone()));
    let pause = if p.going { "pause" } else { "play" };
    match size {
        Size::Small => inside
            .justify_between()
            .child(div().flex().justify_between().items_start().child(art(p, 56., look)).child(label(p.app.clone())))
            .child(words)
            .child(div().flex().gap(px(4.)).child(control(id("previous"), "previous", 30., false, Do::Previous, act.clone())).child(control(id("pause"), pause, 30., true, Do::PlayPause, act.clone())).child(control(id("next"), "next", 30., false, Do::Next, act))),
        _ => inside
            .flex_row()
            .gap(px(16.))
            .child(art(p, 132., look))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(div().flex().flex_col().gap(px(4.)).child(label(p.app.clone())).child(words))
                    .child(div().flex().items_center().gap(px(8.)).child(control(id("previous"), "previous", 34., false, Do::Previous, act.clone())).child(control(id("pause"), pause, 40., true, Do::PlayPause, act.clone())).child(control(id("next"), "next", 34., false, Do::Next, act))),
            ),
    }
}

// Photos.

fn photos(_size: Size, d: &Data, look: Look) -> Div {
    match &d.photo {
        Some(file) => div().size_full().child(img(file.clone()).size_full().rounded(crate::look::round(RADIUS - 1.)).object_fit(ObjectFit::Cover).grayscale(look.quiet)),
        None => div().size_full().p(px(16.)).child(empty("image", "Photos from your Pictures folder appear here.")),
    }
}

// The note.

fn note(size: Size, d: &Data, look: Look, inside: Div) -> Div {
    let lines = match size {
        Size::Small => 5,
        Size::Medium => 5,
        Size::Large => 15,
    };
    let text = d.note.trim();
    inside
        .gap(px(6.))
        .child(div().flex().items_center().gap(px(6.)).child(glyph("sticky-note", 14., look.label())).child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(look.label())).child("Note")))
        .child(if text.is_empty() {
            label("Click to add a note.").into_any_element()
        } else {
            div().text_size(px(text::BODY)).line_height(px(19.)).max_h(px(19. * lines as f32)).overflow_hidden().line_clamp(lines).child(text.to_string()).into_any_element()
        })
}

// Favourites.

fn places(key: usize, size: Size, d: &Data, _look: Look, act: Act, inside: Div) -> Div {
    let (columns, rows) = match size {
        Size::Small => (2, 2),
        Size::Medium => (4, 2),
        Size::Large => (4, 4),
    };
    let n = columns * rows;
    inside.p(px(12.)).child(
        div().size_full().flex().flex_wrap().content_start().children(d.places.iter().take(n).enumerate().map(|(i, place)| {
            let act = act.clone();
            div()
                .id(ElementId::Name(format!("widget-{key}-place-{i}").into()))
                .w(relative(1. / columns as f32))
                .h(relative(1. / rows as f32))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .rounded(crate::look::round(shape::CONTROL))
                .cursor_pointer()
                .hover(|s| s.bg(color::hover_pill()))
                .active(|s| s.opacity(0.7))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    act(Do::Place(i), cx)
                })
                .child(match &place.picture {
                    Picture::Glyph(name) => div().size(px(38.)).flex().items_center().justify_center().rounded(crate::look::round(shape::CONTROL)).bg(gpui::rgba((color::text() << 8) | 0x0f)).child(glyph(name, 19., color::text())).into_any_element(),
                    Picture::File(file) => img(file.clone()).size(px(38.)).into_any_element(),
                })
                .child(div().max_w_full().px(px(4.)).text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).truncate().child(place.name.clone()))
        })),
    )
}

pub fn sample(hour: u32, minute: u32, year: i32, month: u32, today: u32, weekday: &str) -> Data {
    let spark = |base: f32| (0..60).map(|i| (base + 14. * ((i as f32) / 6.).sin() + 6. * ((i as f32) / 2.3).cos()).clamp(2., 98.)).collect::<Vec<f32>>();
    Data {
        hour,
        minute,
        time: format!("{hour:02}:{minute:02}"),
        weekday: weekday.to_string(),
        date: format!("{today} {}", MONTHS[month as usize % 12]),
        here: "Here".into(),
        year,
        month,
        today,
        cities: vec![
            City { name: "Tokyo".into(), time: format!("{:02}:{minute:02}", (hour + 8) % 24), hour: (hour + 8) % 24, minute, apart: "+8 hrs".into() },
            City { name: "New York".into(), time: format!("{:02}:{minute:02}", (hour + 18) % 24), hour: (hour + 18) % 24, minute, apart: "−6 hrs".into() },
        ],
        events: vec![("Today 14:00".into(), "Lunch with Sam".into()), ("Tomorrow 9:30".into(), "Dentist".into())],
        weather: Some(WeatherNow::Here(Weather {
            place: "Your place".into(),
            now: 14,
            code: 2,
            day: true,
            high: 16,
            low: 8,
            hours: (0..6).map(|i| (format!("{:02}", (hour + i) % 24), [2, 2, 3, 61, 3, 1][i as usize], 14 - i as i32 / 2, true)).collect(),
            days: ["Mon", "Tue", "Wed", "Thu", "Fri"].iter().enumerate().map(|(i, d)| (d.to_string(), [2, 61, 3, 0, 1][i], 16 - i as i32 % 3, 8 - i as i32 % 2)).collect(),
            stale: None,
        })),
        fahrenheit: false,
        processor: 12,
        memory: 41,
        memory_said: "3.3 of 8 GB".into(),
        disk: 63,
        disk_said: "47 GB free".into(),
        processor_history: spark(18.),
        memory_history: spark(41.).iter().map(|v| 35. + v / 10.).collect(),
        charges: [Charge::new("This computer", "battery", 82, false)]
            .into_iter()
            .chain(pods_charges(&crate::pods::Pods { name: "AirPods Pro".into(), model: 0x2014, connected: true, left: Some(crate::pods::Charge { percent: 94, charging: false }), right: Some(crate::pods::Charge { percent: 96, charging: false }), case: Some(crate::pods::Charge { percent: 47, charging: true }), ..crate::pods::Pods::default() }))
            .chain([Charge::new("MX Master 4 M", "mouse", 60, false)])
            .collect(),
        playing: Some(Playing { title: "A song you like".into(), artist: "An artist".into(), app: "Music".into(), going: true, art: None }),
        photo: None,
        note: "Call the plumber.\nBuy milk and bread.".into(),
        places: ["Home", "Documents", "Downloads", "Pictures"].iter().map(|n| Place { name: n.to_string(), picture: Picture::Glyph(if *n == "Home" { "home" } else { "folder" }) }).collect(),
        ..Data::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_starts_on_its_weekday() {
        let nov = month_weeks(2026, 10);
        assert_eq!(nov[0], [None, None, None, None, None, None, Some(1)]);
        assert_eq!(nov.last().unwrap()[0], Some(30));
        let feb = month_weeks(2027, 1);
        assert_eq!(feb.len(), 4);
        assert_eq!(feb[0][0], Some(1));
    }

    #[test]
    fn airpods_in_the_batteries_as_on_their_card() {
        use crate::pods::{Charge as C, Pods};
        use crate::pods_art::Part;
        let c = |percent| Some(C { percent, charging: false });
        let pods = Pods { name: "Ada's AirPods Pro".into(), model: 0x2014, connected: true, left: c(90), right: c(92), ..Pods::default() };
        let one = pods_charges(&pods);
        assert_eq!(one.iter().map(|c| (c.name.as_str(), c.percent, c.art)).collect::<Vec<_>>(), [("Ada's AirPods Pro", 90, Some((0x2014, Part::Left)))]);
        let apart = pods_charges(&Pods { right: c(40), case: c(70), ..pods.clone() });
        assert_eq!(apart.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Left", "Right", "Case"]);
        assert_eq!(apart[2].art, Some((0x2014, Part::Case)));
        assert_eq!(apart[0].icon, "airpods-pro");
        let max = pods_charges(&Pods { model: 0x200A, single: c(55), left: None, right: None, ..pods });
        assert_eq!((max.len(), max[0].icon), (1, "headphones"));
    }

    #[test]
    fn night_and_day() {
        assert_eq!(weather_icon(0, true), "sun");
        assert_eq!(weather_icon(0, false), "moon");
        assert_eq!(weather_icon(2, true), "cloud-sun");
        assert_eq!(weather_words(63), "Rain");
    }
}
