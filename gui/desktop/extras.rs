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
}

/// Weather as (fahrenheit, place) when wanted, and enabled plugin ids.
#[derive(Clone, Default, PartialEq)]
pub struct Wanted {
    pub weather: Option<(bool, String)>,
    pub plugins: Vec<String>,
}

pub struct Asked(pub Arc<Mutex<Wanted>>);
impl gpui::Global for Asked {}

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
    let (say, mut heard) = mpsc::unbounded();
    std::thread::spawn(move || {
        let mut weather_at: Option<(Instant, Option<(bool, String)>)> = None;
        let mut due: HashMap<(String, bool), Instant> = HashMap::new();
        let mut bar: HashMap<String, BarLine> = HashMap::new();
        let mut cards: HashMap<String, Card> = HashMap::new();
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
            let plugins = if now.plugins.is_empty() { Vec::new() } else { plugin_files::all() };
            let on: Vec<_> = plugins.iter().filter(|p| now.plugins.contains(&p.id)).collect();
            let before = (bar.len(), cards.len());
            bar.retain(|id, _| on.iter().any(|p| p.id == *id && p.bar.is_some()));
            cards.retain(|id, _| on.iter().any(|p| p.id == *id && p.widget.is_some()));
            let mut changed = before != (bar.len(), cards.len());
            for plugin in &on {
                if let Some(job) = &plugin.bar {
                    let key = (plugin.id.clone(), true);
                    if due.get(&key).is_none_or(|at| Instant::now() >= *at) {
                        due.insert(key, Instant::now() + Duration::from_secs(job.every));
                        let text: String = run(job, &plugin.dir).lines().next().unwrap_or("").chars().take(40).collect();
                        let line = BarLine { id: plugin.id.clone(), icon: job.icon.clone(), text, click: click_in(&job.click, &plugin.dir) };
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
            extras.update(cx, |e, cx| {
                match said {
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
        *wanted = Wanted { weather: shown.then(|| (s.weather_fahrenheit, s.weather_place.clone())), plugins: s.plugins.clone() };
    }
}

#[cfg(test)]
mod tests {
    use super::click_in;

    #[test]
    fn a_click_runs_from_the_plugins_folder() {
        let dir = std::env::temp_dir().join(format!("nami plugin's {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = std::process::Command::new("sh").args(["-c", &click_in("pwd -P", &dir)]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), dir.canonicalize().unwrap().to_string_lossy());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(click_in("", &dir), "");
    }
}
