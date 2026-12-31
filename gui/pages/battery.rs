//! Battery & Power's battery cards: health, charge history, and apps that used the most.
//! App use is CPU time on battery, since Linux can't measure per-app power.

use gpui::prelude::*;
use gpui::{div, rgb, Context, Div, ElementId, FontWeight};

use crate::battery::{self, Bar, Draw, Health, Sample};
use crate::look::{px, text, Stop};
use crate::ui::{color, setting_card as card, setting_row as row};
use crate::Shell;

#[derive(Clone, Default)]
pub struct Story {
    pub health: Option<Health>,
    pub draw: Option<Draw>,
    samples: Vec<Sample>,
    apps: Vec<(String, f32)>,
    now: i64,
    /// Seconds.
    offset: i64,
}

/// Re-read at most once a minute; upower is queried over D-Bus.
static HISTORY: std::sync::Mutex<Option<(std::time::Instant, Vec<Sample>)>> = std::sync::Mutex::new(None);

/// A battery's own draw value jumps, so recent readings are averaged.
static DRAWN: std::sync::Mutex<Vec<(std::time::Instant, Draw)>> = std::sync::Mutex::new(Vec::new());

const DRAWN_FOR: std::time::Duration = std::time::Duration::from_secs(18);

/// A change in charging state, no reading, or a gap longer than `DRAWN_FOR` starts over.
fn smoothed(kept: &mut Vec<(std::time::Instant, Draw)>, at: std::time::Instant, now: Option<Draw>) -> Option<Draw> {
    let Some(now) = now else {
        kept.clear();
        return None;
    };
    kept.retain(|(t, d)| d.charging == now.charging && at.saturating_duration_since(*t) < DRAWN_FOR);
    kept.push((at, now));
    let watts = kept.iter().map(|(_, d)| d.watts).sum::<f64>() / kept.len() as f64;
    Some(Draw { watts, charging: now.charging })
}

impl Story {
    pub fn read() -> Story {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let samples = {
            let kept = HISTORY.lock().ok().and_then(|h| h.as_ref().filter(|(at, _)| at.elapsed().as_secs() < 60).map(|(_, s)| s.clone()));
            kept.unwrap_or_else(|| {
                let fresh = battery::history();
                if let Ok(mut h) = HISTORY.lock() {
                    *h = Some((std::time::Instant::now(), fresh.clone()));
                }
                fresh
            })
        };
        let offset = crate::clock::local(now).tm_gmtoff;
        let draw = DRAWN.lock().ok().and_then(|mut kept| smoothed(&mut kept, std::time::Instant::now(), battery::draw()));
        Story { health: battery::health(), draw, samples, apps: battery::app_use(now), now, offset }
    }
}

const CHART: f32 = 120.;

/// Bar chart with `scale` at the top and gridlines labelled on the right.
fn plot(bars: Vec<(Option<f32>, bool)>, scale: f32, unit: &str, under: Vec<String>) -> Div {
    let grid = |at: f32, label: String| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(CHART * (1. - at) - 0.5))
            .h(px(1.))
            .bg(rgb(color::line()))
            .child(div().absolute().right(px(-40.)).top(px(-7.)).w(px(36.)).text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(label))
    };
    let columns = div().absolute().left_0().right_0().top_0().bottom_0().flex().items_end().gap(px(2.)).children(bars.into_iter().map(|(v, charging)| {
        let h = v.map_or(0., |v| (v / scale).clamp(0., 1.) * CHART);
        div().flex_1().h_full().flex().items_end().child(
            div()
                .w_full()
                .h(px(if v.is_some() { h.max(2.) } else { 0. }))
                .rounded_t(crate::look::round(3.))
                .bg(rgb(if charging { color::accent_fill() } else { color::faint() })),
        )
    }));
    let labels = div().flex().justify_between().mr(px(40.)).children(under.into_iter().map(|l| div().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(l)));
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .relative()
                .h(px(CHART))
                .mr(px(40.))
                .child(grid(1., format!("{scale:.0}{unit}")))
                .child(grid(0.5, format!("{:.0}{unit}", scale / 2.)))
                .child(grid(0., format!("0{unit}")))
                .child(columns),
        )
        .child(labels)
}

fn hour_label(at: i64) -> String {
    let tm = crate::clock::local(at);
    format!("{:02}:00", tm.tm_hour)
}

fn day_label(at: i64) -> String {
    let tm = crate::clock::local(at);
    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][tm.tm_wday.rem_euclid(7) as usize].to_string()
}

pub fn cards(g: &Shell, story: &Story, cx: &mut Context<Shell>) -> Vec<Div> {
    let days = g.os.settings.battery_days;
    let pick = |id: &'static str, label: &'static str, on: bool, to: bool| {
        crate::look::segment(ElementId::Name(id.into()), label, on)
            .role(gpui::Role::RadioButton)
            .aria_label(label)
            .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
            .stop(cx)
            .on_click(cx.listener(move |g, _, _, cx| {
                g.os.settings.battery_days = to;
                cx.notify();
            }))
    };
    let choice = crate::look::segments().child(pick("battery-24h", "Last 24 Hours", !days, false)).child(pick("battery-10d", "Last 10 Days", days, true));
    let (title, chart, charged) = if days {
        let used = battery::used_by_day(&story.samples, story.now, story.offset, 10);
        let top = used.iter().flatten().fold(100f32, |a, b| a.max(*b));
        let scale = (top / 50.).ceil() * 50.;
        let labels = (0..10).rev().step_by(3).map(|d| day_label(story.now - d * 86400)).collect();
        let any = used.iter().any(Option::is_some);
        ("Battery Used", any.then(|| plot(used.into_iter().map(|u| (u, false)).collect(), scale, "%", labels)), false)
    } else {
        let bars = battery::last_day(&story.samples, story.now);
        let any = bars.iter().any(|b| b.percent.is_some());
        let charged = bars.iter().any(|b| b.charging && b.percent.is_some());
        let labels = [24, 18, 12, 6].into_iter().map(|h| hour_label(story.now - h * 3600)).chain(["Now".to_string()]).collect();
        let chart = any.then(|| plot(bars.into_iter().map(|Bar { percent, charging }| (percent, charging)).collect(), 100., "%", labels));
        ("Battery Level", chart, charged)
    };
    let key = charged.then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(text::META))
            .text_color(rgb(color::muted()))
            .child(div().size(px(8.)).rounded(crate::look::round(2.)).bg(rgb(color::accent_fill())))
            .child("Charging")
    });
    let foot = days.then(|| div().text_size(px(text::META)).text_color(rgb(color::muted())).child("How much of a full charge was used each day."));
    let body = match chart {
        Some(c) => c,
        None => div().h(px(60.)).flex().items_center().justify_center().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("The chart fills in as you use this computer."),
    };
    let level = crate::look::group().child(
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(crate::look::shape::MODULE_INSET))
            .child(div().flex().items_center().justify_between().child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(title)).child(choice))
            .child(body)
            .children(key)
            .children(foot),
    );
    let mut out = vec![level];
    if !story.apps.is_empty() {
        let shown: Vec<&(String, f32)> = story.apps.iter().take(5).collect();
        let n = shown.len();
        let rows = shown
            .into_iter()
            .enumerate()
            .map(|(i, (name, share))| row(name, "", div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(format!("{share:.0}%")).into_any_element(), i + 1 == n))
            .collect();
        out.push(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(card("Apps Using the Most Energy", rows))
                .child(crate::look::footnote("In the last 24 hours on battery, by each app's share of processor time. Linux can't measure each app's own power use.")),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn what_it_draws_smoothed() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let using = |watts: f64| Some(Draw { watts, charging: false });
        let mut kept = Vec::new();
        assert_eq!(smoothed(&mut kept, at(0), using(6.)), using(6.));
        assert_eq!(smoothed(&mut kept, at(4), using(10.)), using(8.));
        assert_eq!(smoothed(&mut kept, at(8), using(8.)), using(8.));
        assert_eq!(smoothed(&mut kept, at(20), using(12.)), using(10.));
        assert_eq!(smoothed(&mut kept, at(24), Some(Draw { watts: 45., charging: true })), Some(Draw { watts: 45., charging: true }));
        assert_eq!(smoothed(&mut kept, at(28), None), None);
        assert!(kept.is_empty());
        smoothed(&mut kept, at(30), using(20.));
        assert_eq!(smoothed(&mut kept, at(90), using(5.)), using(5.));
    }
}
