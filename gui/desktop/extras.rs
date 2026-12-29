//! External data fetched on a background thread: weather from Open-Meteo (only when shown) and user plugins.

use std::collections::HashMap;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::prelude::*;
use gpui::{App, Entity};

use crate::plugin_files::{self, Job};
use crate::settings::Settings;

#[derive(Clone, PartialEq, Default)]
pub struct Weather {
    pub place: String,
    pub now: i32,
    pub code: u64,
    pub day: bool,
    /// Weekday, code, highest, lowest.
    pub days: Vec<(String, u64, i32, i32)>,
    /// Hour ("14"), code, temperature, is-day.
    pub hours: Vec<(String, u64, i32, bool)>,
    /// Unix seconds.
    pub at: i64,
    /// From the cache because the fetch failed.
    pub stale: bool,
}

#[derive(Clone, PartialEq)]
pub struct BarLine {
    pub id: String,
    pub icon: String,
    pub text: String,
    pub click: String,
    /// A press opens the plugin's panel.
    pub panel: bool,
}

#[derive(Clone, PartialEq)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub text: String,
}

#[derive(Default)]
pub struct Extras {
    pub weather: Option<Weather>,
    /// Offline and no usable cache.
    pub weather_failed: bool,
    pub bar: Vec<BarLine>,
    pub cards: Vec<Card>,
}

pub struct Shared(pub Entity<Extras>);
impl gpui::Global for Shared {}

enum Heard {
    Weather(Option<Weather>, bool),
    Bar(Vec<BarLine>),
    Cards(Vec<Card>),
    /// The plugin's name, a title and a text.
    Notify(String, String, String),
    /// The plugins that are on have changed.
    Plugins(Vec<plugin_files::Plugin>),
    /// What a plugin's widget shows.
    Widget(String, crate::plugin_desk::Said),
}

/// Weather as (fahrenheit, place) when wanted, and enabled plugin ids.
#[derive(Clone, Default, PartialEq)]
pub struct Wanted {
    pub weather: Option<(bool, String)>,
    pub plugins: Vec<String>,
    /// The ones with a widget on the desktop, while the desktop is seen.
    pub widgets: Vec<String>,
}

pub struct Asked(pub Arc<Mutex<Wanted>>);
impl gpui::Global for Asked {}

/// The bar's lines of plugins with `run`: what each last said, and when it's asked again. Each
/// time is a short run; between them nothing runs, a countdown is drawn here.
#[derive(Default)]
struct Line {
    said: Option<crate::plugin_tree::BarLine>,
    /// None: at once.
    due: Option<Instant>,
    running: Option<crate::plugin_run::Running>,
    counted: Option<i64>,
    /// When its line last had all it shows.
    good: Option<Instant>,
    /// Its widget: when a run last said it, last had all of it, and when its own `at` comes.
    widget: Option<Instant>,
    widget_good: Option<Instant>,
    next: Option<i64>,
    /// What its widget was told in place of a view.
    asks: bool,
    /// Its panel or page is open and says its line: not asked until then.
    held: Option<Instant>,
}

static LINES: Mutex<Option<HashMap<String, Line>>> = Mutex::new(None);

fn line_of(id: &str, change: impl FnOnce(&mut Line)) {
    if let Ok(mut lines) = LINES.lock() {
        change(lines.get_or_insert_default().entry(id.to_string()).or_default());
    }
}

/// What a run says of the widget; none when the last good one stays, as the bar's line does.
fn widget_said(id: &str, nodes: Vec<crate::plugin_tree::Node>, is: crate::plugin_run::Is) -> Option<crate::plugin_desk::Said> {
    let mut out = None;
    line_of(id, |l| {
        l.widget = Some(Instant::now());
        l.next = is.next;
        if is.failed && l.widget_good.is_some_and(|at| at.elapsed() < Duration::from_secs(600)) {
            return;
        }
        l.widget_good = if is.failed { None } else { l.widget };
        out = Some(crate::plugin_desk::Said::View(nodes));
    });
    out
}

/// When a plugin is run next: at its `every`, at once when its widget is seen again and is older
/// than that, and at the end of what it waits for.
fn is_due(line: &Line, widget: bool, every: u64, ended: bool) -> bool {
    let old = |at: Option<Instant>| at.is_none_or(|at| at.elapsed() >= Duration::from_secs(every));
    ended || line.due.is_none_or(|at| Instant::now() >= at) || widget && old(line.widget)
}

/// Its panel or Settings page is open; or has closed, and its state may have changed. (Held for a
/// day at most, if Settings never says so.)
pub fn plugin_open(id: &str, open: bool) {
    line_of(id, |l| {
        l.held = open.then(|| Instant::now() + Duration::from_secs(86400));
        l.due = None;
    });
}

/// What a plugin's open panel says for the bar, so nothing is started for it.
pub fn bar_said(id: &str, said: crate::plugin_tree::BarLine) {
    line_of(id, |l| {
        l.due = Some(Instant::now() + Duration::from_secs(said.every));
        // A failed answer leaves the last good line up for ten minutes.
        if said.failed && l.good.is_some_and(|at| at.elapsed() < Duration::from_secs(600)) {
            return;
        }
        if !said.failed {
            l.good = Some(Instant::now());
        }
        l.said = Some(said);
        l.counted = None;
    });
}

/// One run says both the bar's line and the widget, when the plugin has both and the widget is seen.
fn program_line(plugin: &plugin_files::Plugin, widget: bool, say: &mpsc::UnboundedSender<Heard>) -> Option<BarLine> {
    let program = plugin.program.as_ref()?;
    let (access, every) = (&program.access, program.program.every.max(crate::plugin_tree::SOONEST));
    let mut out = None;
    // Two at a time: ten at once, as at login, each with a request, leave their memory behind.
    let busy = LINES.lock().ok().and_then(|l| Some(l.as_ref()?.iter().filter(|(id, l)| **id != plugin.id && l.running.as_ref().is_some_and(|r| !r.ended())).count())).unwrap_or(0) >= 2;
    line_of(&plugin.id, |line| {
        let now = seconds_now();
        if line.running.as_ref().is_some_and(|r| r.ended()) {
            line.running = None;
            // What the run's threads used goes back; malloc keeps it otherwise.
            // SAFETY: glibc's own, from any thread.
            unsafe { libc::malloc_trim(0) };
        }
        // An update that asks for more isn't run: its name is shown, and its panel asks.
        let allowed = plugin_files::is_allowed(&plugin.id, access);
        if !allowed {
            (line.running, line.said, line.due, line.widget) = (None, None, None, None);
            if widget && !line.asks {
                let _ = say.unbounded_send(Heard::Widget(plugin.id.clone(), crate::plugin_desk::Said::Asks));
            }
        }
        line.asks = !allowed && widget;
        // A countdown at its end: asked at once, once.
        let ended = line.said.as_ref().and_then(|s| s.until).into_iter().chain(line.next.filter(|_| widget)).filter(|t| *t <= now && line.counted != Some(*t)).min();
        if line.running.is_none() && !busy && line.held.is_none_or(|t| t <= Instant::now()) && is_due(line, widget, every, ended.is_some()) && allowed {
            line.counted = ended.or(line.counted);
            line.due = Some(Instant::now() + Duration::from_secs(line.said.as_ref().map_or(every, |s| s.every)));
            let (id, name, say) = (plugin.id.clone(), plugin.name.clone(), say.clone());
            let heard = Arc::new(move |h: crate::plugin_run::Heard| match h {
                // From its own thread, after this lock is let go.
                crate::plugin_run::Heard::Bar(said) => bar_said(&id, said),
                crate::plugin_run::Heard::View(nodes, is) => {
                    if let Some(said) = widget_said(&id, nodes, is) {
                        let _ = say.unbounded_send(Heard::Widget(id.clone(), said));
                    }
                }
                crate::plugin_run::Heard::Notify(title, text) => drop(say.unbounded_send(Heard::Notify(name.clone(), title, text))),
                crate::plugin_run::Heard::Wrong(why) => {
                    eprintln!("nami-desktop: the plugin {id}: {why}");
                    line_of(&id, |l| {
                        // (Asked again as rarely as the bar is after a mistake.)
                        l.widget = Some(Instant::now());
                        l.widget_good = None;
                        l.due = Some(Instant::now() + Duration::from_secs(300));
                        l.said = Some(crate::plugin_tree::BarLine { text: "—".into(), icon: "plug".into(), every: 300, until: None, failed: false });
                    });
                    let _ = say.unbounded_send(Heard::Widget(id.clone(), crate::plugin_desk::Said::Wrong(why)));
                }
                _ => {}
            });
            match crate::plugin_run::start(plugin, if widget { crate::plugin_run::Place::WidgetOnce } else { crate::plugin_run::Place::Bar }, None, &[], heard) {
                Ok(r) => line.running = Some(r),
                Err(why) => eprintln!("nami-desktop: the plugin {}: {why}", plugin.id),
            }
        }
        if !program.bar || line.said.as_ref().is_some_and(|s| s.is_hidden()) {
            return;
        }
        // Until it has said something, or while it isn't allowed: its name, to open it by.
        out = Some(match &line.said {
            Some(said) => BarLine { id: plugin.id.clone(), icon: said.icon.clone(), text: said.shown(now), click: String::new(), panel: true },
            None => BarLine { id: plugin.id.clone(), icon: "plug".into(), text: plugin.name.chars().take(40).collect(), click: String::new(), panel: true },
        });
    });
    out
}

/// WMO weather code.
pub fn weather_icon(code: u64) -> &'static str {
    match code {
        0 | 1 => "sun",
        2 | 3 | 45 | 48 => "cloud",
        71..=77 | 85 | 86 => "snow",
        95.. => "storm",
        _ => "rain",
    }
}

fn get(url: &str) -> Option<serde_json::Value> {
    let text = crate::net::get(url).timeout(Duration::from_secs(20)).call().ok()?.into_string().ok()?;
    serde_json::from_str(&text).ok()
}

fn weekday(date: &str) -> String {
    let mut parts = date.split('-').filter_map(|p| p.parse::<i32>().ok());
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else { return String::new() };
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    let Some(month) = T.get((m - 1).max(0) as usize) else { return String::new() };
    let day = (y + y / 4 - y / 100 + y / 400 + month + d).rem_euclid(7);
    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][day as usize].to_string()
}

fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn weather_file() -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".cache/nami/weather.json"))
}

fn seconds_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub fn weather_of(name: &str, said: &serde_json::Value, at: i64, stale: bool) -> Option<Weather> {
    let daily = &said["daily"];
    let days = daily["time"].as_array()?.iter().enumerate().filter_map(|(i, date)| {
        Some((weekday(date.as_str()?), daily["weather_code"][i].as_u64()?, daily["temperature_2m_max"][i].as_f64()?.round() as i32, daily["temperature_2m_min"][i].as_f64()?.round() as i32))
    }).collect();
    let hourly = &said["hourly"];
    let hours = hourly["time"].as_array().into_iter().flatten().enumerate().filter_map(|(i, time)| {
        let hour = time.as_str()?.split('T').nth(1)?.split(':').next()?.to_string();
        Some((hour, hourly["weather_code"][i].as_u64()?, hourly["temperature_2m"][i].as_f64()?.round() as i32, hourly["is_day"][i].as_u64() != Some(0)))
    }).collect();
    let current = &said["current"];
    Some(Weather { place: name.to_string(), now: current["temperature_2m"].as_f64()?.round() as i32, code: current["weather_code"].as_u64()?, day: current["is_day"].as_u64() != Some(0), days, hours, at, stale })
}

fn weather(fahrenheit: bool, place: &str) -> Option<Weather> {
    let asked = serde_json::json!([fahrenheit, place]);
    let fetched = (|| {
        let (north, east, name) = if place.is_empty() {
            let (n, e) = crate::running::whereabouts()?;
            let link = std::fs::read_link("/etc/localtime").ok()?;
            (n, e, link.file_name()?.to_string_lossy().replace('_', " "))
        } else {
            let found = get(&format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=1", encoded(place)))?;
            let first = &found["results"][0];
            (first["latitude"].as_f64()?, first["longitude"].as_f64()?, first["name"].as_str()?.to_string())
        };
        let unit = if fahrenheit { "&temperature_unit=fahrenheit" } else { "" };
        let said = get(&format!("https://api.open-meteo.com/v1/forecast?latitude={north:.2}&longitude={east:.2}&current=temperature_2m,weather_code,is_day&hourly=temperature_2m,weather_code,is_day&forecast_hours=6&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=5{unit}"))?;
        Some((name, said))
    })();
    match fetched {
        Some((name, said)) => {
            let at = seconds_now();
            if let Some(file) = weather_file() {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&file, serde_json::json!({"asked": asked, "name": name, "said": said, "at": at}).to_string());
            }
            weather_of(&name, &said, at, false)
        }
        // Offline: the cache if for the same request and under 24 h old.
        None => {
            let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(weather_file()?).ok()?).ok()?;
            let at = kept["at"].as_i64()?;
            if kept["asked"] != asked || seconds_now() - at >= 24 * 3600 {
                return None;
            }
            weather_of(kept["name"].as_str()?, &kept["said"], at, true)
        }
    }
}

/// Trimmed stdout; runs in the plugin's folder with a 10 s timeout.
fn run(job: &Job, dir: &std::path::Path) -> String {
    let out = Command::new("timeout").args(["10", "sh", "-c", &job.run]).current_dir(dir).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// A click's shell line, run from the plugin's folder as `run` is.
fn click_in(click: &str, dir: &std::path::Path) -> String {
    if click.is_empty() {
        return String::new();
    }
    format!("cd '{}' && {click}", dir.to_string_lossy().replace('\'', "'\\''"))
}

pub fn start(cx: &mut App) {
    let wanted = Arc::new(Mutex::new(Wanted::default()));
    cx.set_global(Asked(wanted.clone()));
    let extras = cx.new(|_| Extras::default());
    cx.set_global(Shared(extras.clone()));
    cx.set_global(crate::plugin_view::Outside { notify: |p, title, text, cx| crate::notifications::post(&p.name, title, text, None, cx), bar: |p, line, _| bar_said(&p.id, line), open: |id, open, _| plugin_open(id, open) });
    let state = cx.global::<crate::state::Shared>().0.clone();
    cx.observe(&state, |_, cx| look_at_desktop(cx)).detach();
    let (say, mut heard) = mpsc::unbounded();
    std::thread::spawn(move || {
        let mut weather_at: Option<(Instant, Option<(bool, String)>)> = None;
        let mut due: HashMap<(String, bool), Instant> = HashMap::new();
        let mut bar: HashMap<String, BarLine> = HashMap::new();
        let mut cards: HashMap<String, Card> = HashMap::new();
        // The files, read again every 5 seconds or when others are on, not each second.
        let mut read: (Option<Instant>, Vec<String>, Vec<plugin_files::Plugin>) = Default::default();
        let mut gone = HashMap::new();
        let mut told: Vec<plugin_files::Plugin> = Vec::new();
        loop {
            let now = wanted.lock().map(|w| w.clone()).unwrap_or_default();
            // Every 30 min or on a new request; retry a failure after 5 min.
            let stale = weather_at.as_ref().is_none_or(|(at, asked)| *asked != now.weather || at.elapsed() >= Duration::from_secs(1800));
            if stale {
                let told = now.weather.as_ref().and_then(|(f, place)| weather(*f, place));
                let wait = if told.as_ref().is_some_and(|w| !w.stale) || now.weather.is_none() { 0 } else { 1500 };
                let at = Instant::now().checked_sub(Duration::from_secs(wait)).unwrap_or_else(Instant::now);
                weather_at = Some((at, now.weather.clone()));
                if say.unbounded_send(Heard::Weather(told, now.weather.is_some())).is_err() {
                    return;
                }
            }
            if read.1 != now.plugins || read.0.is_none_or(|at| at.elapsed() >= Duration::from_secs(5)) {
                read = (Some(Instant::now()), now.plugins.clone(), plugin_files::all().into_iter().filter(|p| p.on(&now.plugins)).collect());
                plugin_files::forget_removed(&mut gone);
                if told != read.2 {
                    told = read.2.clone();
                    if say.unbounded_send(Heard::Plugins(told.clone())).is_err() {
                        return;
                    }
                }
            }
            let on = &read.2;
            if let Some(lines) = LINES.lock().ok().as_mut().and_then(|l| l.as_mut()) {
                lines.retain(|id, _| on.iter().any(|p| p.id == *id));
            }
            let before = (bar.len(), cards.len());
            bar.retain(|id, _| on.iter().any(|p| p.id == *id && (p.bar.is_some() || p.program.as_ref().is_some_and(|p| p.bar))));
            cards.retain(|id, _| on.iter().any(|p| p.id == *id && p.widget.is_some()));
            let mut changed = before != (bar.len(), cards.len());
            for plugin in on {
                let widget = now.widgets.contains(&plugin.id) && plugin.program.as_ref().is_some_and(|p| p.widget.is_some());
                if (widget || plugin.program.as_ref().is_some_and(|p| p.bar)) && let Some(line) = program_line(plugin, widget, &say) {
                    changed |= bar.insert(plugin.id.clone(), line.clone()).as_ref() != Some(&line);
                }
                if let Some(job) = &plugin.bar {
                    let key = (plugin.id.clone(), true);
                    if due.get(&key).is_none_or(|at| Instant::now() >= *at) {
                        due.insert(key, Instant::now() + Duration::from_secs(job.every));
                        let text: String = run(job, &plugin.dir).lines().next().unwrap_or("").chars().take(40).collect();
                        let line = BarLine { id: plugin.id.clone(), icon: job.icon.clone(), text, click: click_in(&job.click, &plugin.dir), panel: false };
                        changed |= bar.insert(plugin.id.clone(), line.clone()).as_ref() != Some(&line);
                    }
                }
                if let Some(job) = &plugin.widget {
                    let key = (plugin.id.clone(), false);
                    if due.get(&key).is_none_or(|at| Instant::now() >= *at) {
                        due.insert(key, Instant::now() + Duration::from_secs(job.every));
                        let card = Card { id: plugin.id.clone(), title: plugin.name.clone(), text: run(job, &plugin.dir).lines().take(12).collect::<Vec<_>>().join("\n") };
                        changed |= cards.insert(plugin.id.clone(), card.clone()).as_ref() != Some(&card);
                    }
                }
            }
            if changed {
                let mut lines: Vec<BarLine> = bar.values().cloned().collect();
                lines.sort_by(|a, b| a.id.cmp(&b.id));
                let mut shown: Vec<Card> = cards.values().cloned().collect();
                shown.sort_by(|a, b| a.id.cmp(&b.id));
                if say.unbounded_send(Heard::Bar(lines)).is_err() || say.unbounded_send(Heard::Cards(shown)).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    cx.spawn(async move |cx| {
        while let Some(said) = heard.next().await {
            let said = match said {
                Heard::Notify(app, title, text) => {
                    let _ = cx.update(|cx| crate::notifications::post(&app, title, text, None, cx));
                    continue;
                }
                Heard::Plugins(all) => {
                    let _ = cx.update(|cx| {
                        crate::widget_layout::know(&all);
                        crate::plugin_desk::are(all, cx);
                    });
                    continue;
                }
                Heard::Widget(id, said) => {
                    let _ = cx.update(|cx| crate::plugin_desk::said(&id, said, cx));
                    continue;
                }
                said => said,
            };
            extras.update(cx, |e, cx| {
                match said {
                    Heard::Notify(..) | Heard::Plugins(_) | Heard::Widget(..) => {}
                    Heard::Weather(w, asked) => {
                        e.weather_failed = asked && w.is_none();
                        e.weather = w;
                    }
                    Heard::Bar(b) => e.bar = b,
                    Heard::Cards(c) => e.cards = c,
                }
                cx.notify();
            });
        }
    })
    .detach();
}

pub fn follow(s: &Settings, cx: &App) {
    if let Ok(mut wanted) = cx.global::<Asked>().0.lock() {
        let shown = s.weather || s.widgets.layout.items.iter().any(|i| i.kind == crate::widget_layout::Kind::Weather);
        *wanted = Wanted { weather: shown.then(|| (s.weather_fahrenheit, s.weather_place.clone())), plugins: s.plugins.clone(), widgets: std::mem::take(&mut wanted.widgets) };
    }
    look_at_desktop(cx);
}

/// A plugin's widget runs only while it's on the desktop and the desktop is seen.
fn look_at_desktop(cx: &App) {
    let widgets = if crate::widgets::seen(cx) { crate::widgets::plugins_placed(cx) } else { Vec::new() };
    if let Ok(mut wanted) = cx.global::<Asked>().0.lock() {
        wanted.widgets = widgets;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_runs_from_the_plugins_folder() {
        let dir = std::env::temp_dir().join(format!("nami plugin's {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = std::process::Command::new("sh").args(["-c", &click_in("pwd -P", &dir)]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), dir.canonicalize().unwrap().to_string_lossy());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(click_in("", &dir), "");
    }

    #[test]
    fn a_widget_runs_at_its_every_and_shares_the_bars_run() {
        let ago = |s| Some(Instant::now().checked_sub(Duration::from_secs(s)).unwrap());
        let later = Some(Instant::now() + Duration::from_secs(50));
        // Just run for the bar alone: the widget, seen now, has nothing yet.
        assert!(!is_due(&Line { due: later, ..Default::default() }, false, 60, false));
        assert!(is_due(&Line { due: later, ..Default::default() }, true, 60, false));
        // Run for both: neither is due.
        assert!(!is_due(&Line { due: later, widget: ago(10), ..Default::default() }, true, 60, false));
        // Seen again after a while.
        assert!(is_due(&Line { due: later, widget: ago(61), ..Default::default() }, true, 60, false));
        // What it waits for has come.
        assert!(is_due(&Line { due: later, widget: ago(1), ..Default::default() }, true, 60, true));
    }

    #[test]
    fn a_widget_keeps_what_it_had_for_ten_minutes() {
        let is = |failed| crate::plugin_run::Is { failed, ..Default::default() };
        let id = "test-keeps";
        assert!(widget_said(id, Vec::new(), is(true)).is_some(), "nothing before it: the failure is shown");
        assert!(widget_said(id, Vec::new(), is(false)).is_some());
        assert!(widget_said(id, Vec::new(), is(true)).is_none());
        line_of(id, |l| l.widget_good = Some(Instant::now().checked_sub(Duration::from_secs(601)).unwrap()));
        assert!(widget_said(id, Vec::new(), is(true)).is_some());
    }
}
