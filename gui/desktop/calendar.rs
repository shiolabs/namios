//! Month calendar panel under the bar's clock: a six-week grid with event dots,
//! the picked day's events and weather.

use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, Task, Window, WindowHandle, div, rgb};
use crate::look::px;

use crate::icons::glyph;
use crate::look::color;
use crate::look::text;
use crate::surface;
use crate::widget_data::Event;

pub struct Calendar {
    focus: FocusHandle,
    /// January is 0.
    year: i32,
    month: i32,
    /// Accumulates towards switching months.
    scrolled: f32,
    grown: surface::Grown,
    picked: (i32, i32, i32),
    events: Vec<Event>,
    heard: Option<Task<()>>,
}

impl surface::Grows for Calendar {
    fn grown(&mut self) -> &mut surface::Grown {
        &mut self.grown
    }
}

#[derive(Default)]
struct Open(Option<WindowHandle<Calendar>>);
impl Global for Open {}

const CELL: f32 = 32.;
const MONTH_INSET: f32 = 8.;
const WIDTH: f32 = CELL * 7. + 2. * (MONTH_INSET + 1. + surface::MODULES_IN) + 2.;

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn today() -> (i32, i32, i32) {
    let tm = crate::system::local_now();
    (tm.tm_year + 1900, tm.tm_mon, tm.tm_mday)
}

fn days_in(year: i32, month: i32) -> i32 {
    match month {
        1 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        1 => 28,
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}

/// The week's first day for a locale ("en_US.UTF-8"), Monday 0: Sunday (6) or Saturday (5)
/// where CLDR says so for its country, else Monday.
fn week_starts(locale: &str) -> i32 {
    const SUNDAY: [&str; 50] = ["AG", "AS", "BD", "BR", "BS", "BT", "BW", "BZ", "CA", "CN", "CO", "DM", "DO", "ET", "GT", "GU", "HK", "HN", "ID", "IL", "IN", "JM", "JP", "KE", "KH", "KR", "LA", "MH", "MM", "MO", "MT", "MX", "MZ", "NI", "NP", "PA", "PE", "PH", "PK", "PR", "PT", "PY", "SA", "SG", "SV", "TH", "TT", "TW", "US", "ZA"];
    const SATURDAY: [&str; 15] = ["AE", "AF", "BH", "DJ", "DZ", "EG", "IQ", "IR", "JO", "KW", "LY", "OM", "QA", "SD", "SY"];
    let country = locale.split(['.', '@']).next().unwrap_or("").split_once('_').map_or("", |(_, c)| c);
    if SUNDAY.contains(&country) {
        6
    } else if SATURDAY.contains(&country) {
        5
    } else {
        0
    }
}

/// From LC_ALL, LC_TIME or LANG, as the clock's format is.
fn week_start() -> i32 {
    let locale = ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default();
    week_starts(&locale)
}

/// Monday is 0.
fn first_weekday(year: i32, month: i32) -> i32 {
    // Sakamoto's algorithm.
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 2 { year - 1 } else { year };
    let sunday_first = (y + y / 4 - y / 100 + y / 400 + T[month as usize] + 1) % 7;
    (sunday_first + 6) % 7
}

/// Midnight, or the first existing time when DST skips it. Out-of-range days roll over (mktime).
fn day_starts(year: i32, month: i32, day: i32) -> i64 {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_isdst) = (year - 1900, month, day, -1);
    unsafe { libc::mktime(&mut tm) as i64 }
}

/// Zero-length events count at their start time.
fn on(e: &Event, (from, to): (i64, i64)) -> bool {
    e.starts < to && e.ends.max(e.starts + 1) > from
}

/// At most three, in first-event order; `None` is drawn grey.
fn dots(events: &[Event], day: (i64, i64)) -> Vec<Option<u32>> {
    let mut out: Vec<Option<u32>> = Vec::new();
    for e in events.iter().filter(|e| on(e, day)) {
        if !out.contains(&e.colour) {
            out.push(e.colour);
        }
    }
    out.truncate(3);
    out
}

fn weeks(year: i32, month: i32) -> Vec<(i32, i32, i32)> {
    weeks_from(year, month, week_start())
}

/// Six weeks from `start` (Monday 0) on or before the 1st.
fn weeks_from(year: i32, month: i32, start: i32) -> Vec<(i32, i32, i32)> {
    let shifted = |by: i32| {
        let months = year * 12 + month + by;
        (months.div_euclid(12), months.rem_euclid(12))
    };
    let blanks = (first_weekday(year, month) - start).rem_euclid(7);
    let (before_year, before) = shifted(-1);
    let (after_year, after) = shifted(1);
    let last_before = days_in(before_year, before);
    let this = days_in(year, month);
    (0..42)
        .map(|i| {
            let day = i - blanks + 1;
            if day < 1 {
                (before_year, before, last_before + day)
            } else if day > this {
                (after_year, after, day - this)
            } else {
                (year, month, day)
            }
        })
        .collect()
}

pub fn toggle(cx: &mut App, arrive: bool) {
    let open = cx.default_global::<Open>().0;
    if surface::turn_again(open, cx) {
        return;
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = crate::surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("calendar", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_screen(window, cx);
        cx.new(|cx: &mut Context<Calendar>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let today = today();
            let mut grown = surface::Grown::new(arrive, cx);
            grown.outside = outside;
            let mut calendar = Calendar { focus, year: today.0, month: today.1, scrolled: 0., grown, picked: today, events: Vec::new(), heard: None };
            calendar.hear(cx);
            calendar
        })
    });
    let opened = opened.ok();
    surface::caught_by(outside, opened, cx);
    cx.set_global(Open(opened));
}

/// A component's press: `calendar.move`, `calendar.pick` or `calendar.today`.
pub fn told(what: &str, arg: &str, cx: &mut App) {
    let Some(open) = cx.default_global::<Open>().0 else { return };
    let _ = open.update(cx, |this, _, cx| match what {
        "calendar.move" => this.along(arg.parse::<f64>().map_or(0, |n| n.clamp(-1200., 1200.) as i32), cx),
        "calendar.today" => this.to_today(cx),
        _ => {
            if let Some(date) = weeks(this.year, this.month).into_iter().find(|d| id(*d) == arg) {
                this.pick(date, cx);
            }
        }
    });
}

/// A day as `calendar.pick` has it, 2026-12-30.
fn id((year, month, day): (i32, i32, i32)) -> String {
    format!("{year}-{:02}-{day:02}", month + 1)
}

fn weekdays() -> impl Iterator<Item = &'static str> {
    let start = week_start() as usize;
    (0..7).map(move |i| ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"][(start + i) % 7])
}

impl Calendar {
    fn pick(&mut self, date: (i32, i32, i32), cx: &mut Context<Self>) {
        if date.1 != self.month {
            let by = if (date.0, date.1) < (self.year, self.month) { -1 } else { 1 };
            self.along(by, cx);
        }
        self.picked = date;
        cx.notify();
    }

    /// The picked day's.
    fn listed(&self) -> Vec<Event> {
        let picked = self.picked;
        let span = (day_starts(picked.0, picked.1, picked.2), day_starts(picked.0, picked.1, picked.2 + 1));
        let mut listed: Vec<Event> = self.events.iter().filter(|e| on(e, span)).cloned().collect();
        listed.sort_by_key(|e| (!e.all_day, e.starts));
        listed
    }

    /// For the component that draws it.
    fn tell(&self) {
        use serde_json::{Value, json};
        let today = today();
        let days: Vec<Value> = weeks(self.year, self.month)
            .into_iter()
            .map(|d| {
                let span = (day_starts(d.0, d.1, d.2), day_starts(d.0, d.1, d.2 + 1));
                json!({ "id": id(d), "day": d.2, "inside": d.1 == self.month, "today": d == today, "picked": d == self.picked, "events": self.events.iter().filter(|e| on(e, span)).count() })
            })
            .collect();
        let events: Vec<Value> = self.listed().iter().enumerate().map(|(i, e)| json!({ "id": i.to_string(), "title": e.what, "time": e.when, "place": Some(&e.place).filter(|p| !p.is_empty()) })).collect();
        let set = crate::component_desktop::set;
        set("calendar.month", format!("{} {}", MONTHS[self.month as usize], self.year));
        set("calendar.weekdays", Value::from_iter(weekdays()).to_string());
        set("calendar.days", Value::from(days).to_string());
        set("calendar.events", Value::from(events).to_string());
    }

    fn along(&mut self, by: i32, cx: &mut Context<Self>) {
        let months = self.year * 12 + self.month + by;
        (self.year, self.month) = (months.div_euclid(12), months.rem_euclid(12));
        let today = today();
        self.picked = if (self.year, self.month) == (today.0, today.1) { today } else { (self.year, self.month, 1) };
        self.hear(cx);
        cx.notify();
    }

    fn to_today(&mut self, cx: &mut Context<Self>) {
        let today = today();
        (self.year, self.month, self.picked) = (today.0, today.1, today);
        self.hear(cx);
        cx.notify();
    }

    fn hear(&mut self, cx: &mut Context<Self>) {
        let days = weeks(self.year, self.month);
        let (first, last) = (days[0], days[days.len() - 1]);
        let mut heard = crate::eds::month(day_starts(first.0, first.1, first.2), day_starts(last.0, last.1, last.2 + 1));
        self.heard = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(events) = heard.next().await {
                let told = this.update(cx, |c, cx| {
                    c.events = events;
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        }));
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Focus has been released while closing.
        if self.grown.leaving() {
            return;
        }
        match event.keystroke.key.as_str() {
            // A held Esc that closed something else would close this too.
            "escape" if event.is_held => {}
            "escape" => self.grown.leave(window, cx),
            "left" | "pageup" => self.along(-1, cx),
            "right" | "pagedown" => self.along(1, cx),
            "home" => self.to_today(cx),
            _ => {
                surface::along(event, window, cx);
            }
        }
    }
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(drawn) = crate::component_screen::drawn_by(|s| s.calendar, cx) {
            if self.grown.leaving() {
                window.remove_window();
                return div().into_any_element();
            }
            self.tell();
            return div()
                .size_full()
                .relative()
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::key))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
                .child(drawn.placed(false, cx))
                .into_any_element();
        }
        let arrow = |id: &'static str, icon: &'static str, by: i32, cx: &mut Context<Self>| {
            let what = if by < 0 { "Previous Month" } else { "Next Month" };
            crate::surface::icon_button(id, icon, what, cx).on_click(cx.listener(move |this, _, _, cx| this.along(by, cx)))
        };
        let cell = || div().size(px(CELL)).flex().items_center().justify_center();
        let today_is = today();
        let elsewhere = (self.year, self.month) != (today_is.0, today_is.1);
        let said = crate::system::strftime(crate::system::dated(c"%A %-d %B", c"%A, %B %-d"), &crate::system::local_now());
        let symbol = if cx.global::<crate::settings::Now>().0.read(cx).weather_fahrenheit { "°F" } else { "°C" };
        let weather = cx.global::<crate::extras::Shared>().0.read(cx).weather.clone().map(|w| (w, symbol));
        let picked = self.picked;
        let mut dotted: Vec<i32> = Vec::new();
        let days: Vec<_> = weeks(self.year, self.month)
            .into_iter()
            .enumerate()
            .map(|(i, date)| {
                let (is_today, ours, weekend) = (date == today_is, date.1 == self.month, i % 7 >= 5);
                let is_picked = date == picked && !is_today;
                let span = (day_starts(date.0, date.1, date.2), day_starts(date.0, date.1, date.2 + 1));
                let dots = dots(&self.events, span);
                if ours && !dots.is_empty() {
                    dotted.push(date.2);
                }
                let dot_colour = move |c: Option<u32>| if is_today { color::on_today() } else { c.unwrap_or(color::muted()) };
                cell()
                    .id(("day", i))
                    .relative()
                    .rounded_full()
                    .cursor_pointer()
                    .when(!ours, |d| d.text_color(rgb(color::day_outside())))
                    .when(ours && weekend, |d| d.text_color(rgb(color::muted())))
                    .when(is_today, |d| d.bg(rgb(color::today())).text_color(rgb(color::on_today())).font_weight(FontWeight::SEMIBOLD))
                    .when(is_picked, |d| d.bg(surface::well(0x1c)).font_weight(FontWeight::SEMIBOLD))
                    .when(!is_today && !is_picked, |d| d.hover(|s| s.bg(surface::well(0x0f))))
                    .child(date.2.to_string())
                    .when(!dots.is_empty(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(3.))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .gap(px(2.))
                                .children(dots.into_iter().map(|c| div().size(px(4.)).rounded_full().bg(rgb(dot_colour(c))).when(!ours, |d| d.opacity(0.5)))),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick(date, cx);
                    }))
            })
            .collect();
        let listed = self.listed();
        let now = crate::eds::now_secs();
        let rows: Vec<_> = listed
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let join = e.link.clone().filter(|_| !e.all_day && e.ends.max(e.starts + 30 * 60) > now);
                div()
                    .id(("event", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(32.))
                    .px(px(6.))
                    .child(div().flex_none().w(px(3.)).h(px(26.)).rounded_full().bg(rgb(e.colour.unwrap_or(color::muted()))))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::MEDIUM).child(crate::tip::cut(e.what.clone())))
                            .child(div().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(crate::tip::cut(crate::widget_data::about(e)))),
                    )
                    .when_some(join, |d, link| {
                        d.child(surface::word_button(("join", i), "Join", cx).on_click(cx.listener(move |this, _, window, cx| {
                            crate::island::join(&link);
                            this.grown.leave(window, cx);
                        })))
                    })
            })
            .collect();
        let none = rows.is_empty();
        note_shown(format!(
            "month={}-{:02} dots={} picked={} listed={} join={}",
            self.year,
            self.month + 1,
            dotted.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(","),
            picked.2,
            listed.iter().map(|e| e.what.as_str()).collect::<Vec<_>>().join("|"),
            listed.iter().filter(|e| e.link.is_some() && !e.all_day && e.ends.max(e.starts + 30 * 60) > now).count()
        ));
        div()
            .size_full()
            .flex()
            .justify_center()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.scrolled += f32::from(e.delta.pixel_delta(window.line_height()).y);
                while this.scrolled.abs() >= 40. {
                    this.along(if this.scrolled > 0. { -1 } else { 1 }, cx);
                    this.scrolled -= 40. * this.scrolled.signum();
                }
            }))
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child({
                let content = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(surface::MODULES_IN))
                    .child(surface::words_ground(
                        div()
                            .id("today")
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(surface::SMALL))
                            .px(px(4.))
                            .text_size(px(text::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(div().min_w_0().child(crate::tip::cut(said)))
                            .when(elsewhere, |d| {
                                d.child(surface::word_button("to-today", "Today", cx).on_click(cx.listener(|this, _, _, cx| this.to_today(cx))))
                            }),
                    ))
                    .child(
                        crate::look::module()
                            .p(px(MONTH_INSET))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .pl(px(6.))
                                    .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::SEMIBOLD).child(format!("{} {}", MONTHS[self.month as usize], self.year)))
                                    .child(div().flex().child(arrow("before", "back", -1, cx)).child(arrow("after", "chevron", 1, cx))),
                            )
                            .child(div().flex().text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).children(weekdays().map(|d| cell().h(px(22.)).child(d))))
                            .child(div().flex().flex_wrap().children(days)),
                    )
                    .child(
                        crate::look::module()
                            .p(px(4.))
                            .gap(px(2.))
                            .when(none, |d| d.child(div().h(px(32.)).flex().items_center().justify_center().text_color(rgb(color::muted())).child("No Events")))
                            .children(rows),
                    )
                    .when_some(weather, |d, (w, symbol)| {
                        d.child(
                            crate::look::module()
                                .gap(px(8.))
                                .child(div().flex().items_center().gap(px(8.)).child(glyph(crate::extras::weather_icon(w.code), 18., color::text())).child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{}{symbol}", w.now))).child(div().text_color(rgb(color::muted())).child(crate::tip::cut(w.place.clone()))))
                                .child(div().flex().justify_between().children(w.days.iter().map(|(day, code, high, low)| {
                                    div().flex().flex_col().items_center().gap(px(2.)).text_size(px(text::CAPTION)).child(day.clone()).child(glyph(crate::extras::weather_icon(*code), 16., color::muted())).child(div().flex().gap(px(4.)).font_weight(FontWeight::MEDIUM).child(format!("{high}°")).child(div().font_weight(FontWeight::NORMAL).text_color(rgb(color::muted())).child(format!("{low}°"))))
                                }))),
                        )
                    });
                let frame = surface::module_panel("panel", cx).map(|d| if crate::bar::at_bottom() { d.mb(px(6.)).self_end() } else { d.mt(px(6.)).self_start() });
                self.grown.panel(frame, content, WIDTH, 0.5, 0.5, crate::look::Depth::Panel, window)
            })
            .into_any_element()
    }
}

/// Writes `$XDG_RUNTIME_DIR/nami-desktop-calendar` for tests/vm-quick.sh, only on change.
fn note_shown(said: String) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let Ok(mut last) = LAST.lock() else { return };
    if *last == said {
        return;
    }
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-calendar"), format!("{said}\n"));
    *last = said;
}

#[cfg(test)]
mod tests {
    use super::{Event, days_in, dots, on, weeks_from};

    #[test]
    fn the_week_starts_as_the_locale_says() {
        assert_eq!(super::week_starts("en_US.UTF-8"), 6);
        assert_eq!(super::week_starts("da_DK.UTF-8"), 0);
        assert_eq!(super::week_starts("en_GB.UTF-8"), 0);
        assert_eq!(super::week_starts("ar_EG.UTF-8"), 5);
        assert_eq!(super::week_starts("C"), 0);
        // December 2026 starts on a Tuesday: from Sunday, two days of November first.
        assert_eq!(super::weeks_from(2026, 11, 6)[0], (2026, 10, 29));
        assert_eq!(super::week_starts(""), 0);
    }

    fn event(starts: i64, ends: i64, colour: Option<u32>) -> Event {
        Event { starts, ends, all_day: false, when: String::new(), day: String::new(), what: "x".into(), colour, place: String::new(), link: None }
    }

    #[test]
    fn what_is_on_a_day() {
        let day = (1000, 2000);
        assert!(on(&event(1200, 1300, None), day));
        assert!(on(&event(500, 1001, None), day));
        assert!(on(&event(500, 5000, None), day));
        assert!(on(&event(1000, 1000, None), day));
        assert!(!on(&event(0, 1000, None), day));
        assert!(!on(&event(2000, 2600, None), day));
    }

    #[test]
    fn a_dot_for_each_calendar_three_at_most() {
        let day = (1000, 2000);
        let events = [
            event(1100, 1200, Some(0xff0000)),
            event(1150, 1250, Some(0xff0000)),
            event(1300, 1400, None),
            event(1500, 1600, Some(0x00ff00)),
            event(1700, 1800, Some(0x0000ff)),
            event(3000, 3100, Some(0x123456)),
        ];
        assert_eq!(dots(&events, day), vec![Some(0xff0000), None, Some(0x00ff00)]);
        assert_eq!(dots(&events, (5000, 6000)), Vec::<Option<u32>>::new());
    }

    #[test]
    fn six_weeks_from_monday_with_the_month_in_order() {
        let days = weeks_from(2026, 10, 0);
        assert_eq!(days.len(), 42);
        assert_eq!(days[0], (2026, 9, 26));
        assert_eq!(days[6], (2026, 10, 1));
        assert_eq!(days[35], (2026, 10, 30));
        assert_eq!(days[36], (2026, 11, 1));
    }

    #[test]
    fn across_the_year() {
        assert_eq!(weeks_from(2027, 0, 0)[0], (2026, 11, 28));
        assert_eq!(days_in(2024, 1), 29);
        assert_eq!(weeks_from(2024, 1, 0).iter().filter(|d| d.1 == 1).count(), 29);
    }
}
