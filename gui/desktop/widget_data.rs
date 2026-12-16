//! Data for desktop widgets that nothing else tracks, gathered on a background thread
//! only for widgets currently placed, each at its own interval.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::prelude::*;
use gpui::{App, Entity};

use crate::bounded;
use crate::widget_faces::{Charge, City, Playing};
use crate::widget_layout::{Kind, Size};

#[derive(Clone, Default, PartialEq)]
pub struct Live {
    pub playing: Option<Playing>,
    /// Not the computer's.
    pub devices: Vec<Charge>,
    pub disk: u32,
    pub disk_said: String,
    pub memory_said: String,
    pub processor_history: Vec<f32>,
    pub memory_history: Vec<f32>,
    pub photos: Vec<(Size, PathBuf)>,
    /// For opening it.
    pub photo_original: Option<PathBuf>,
    pub places: Vec<(String, crate::widget_faces::Place)>,
    pub note: String,
    pub events: Vec<(String, String)>,
    pub cities: Vec<City>,
}

#[derive(Clone, Default, PartialEq)]
pub struct Wanted {
    pub kinds: Vec<Kind>,
    pub photo_sizes: Vec<Size>,
    pub cities: Vec<String>,
    pub places: Vec<String>,
}

pub struct Shared(pub Entity<Live>, pub Arc<Mutex<Wanted>>);

/// The gallery offers Batteries only when some device has one.
pub static GALLERY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
impl gpui::Global for Shared {}

/// Plain text in ~/Documents, where the user would look for it.
pub fn note_file() -> PathBuf {
    home().join("Documents/Note.txt")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn playing() -> Option<Playing> {
    let said = bounded::text("playerctl", &["metadata", "--format", "{{status}}\t{{title}}\t{{artist}}\t{{playerName}}\t{{mpris:artUrl}}"], Duration::from_secs(2));
    let mut parts = said.trim_end_matches('\n').split('\t');
    let (status, title) = (parts.next()?, parts.next()?);
    if title.is_empty() || status == "Stopped" {
        return None;
    }
    let (artist, app, art) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut name: String = app.split('.').next().unwrap_or(app).to_string();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    Some(Playing { title: title.to_string(), artist: artist.to_string(), app: name, going: status == "Playing", art: art_file(art) })
}

/// https URLs are downloaded once (max 4 MiB) into ~/.cache/nami/art.
pub fn art_file(url: &str) -> Option<PathBuf> {
    if let Some(path) = url.strip_prefix("file://") {
        let path = PathBuf::from(path.replace("%20", " "));
        return path.exists().then_some(path);
    }
    if !url.starts_with("https://") {
        return None;
    }
    let mut hash = DefaultHasher::new();
    url.hash(&mut hash);
    let file = home().join(format!(".cache/nami/art/{:x}", hash.finish()));
    if file.exists() {
        return Some(file);
    }
    let mut bytes = Vec::new();
    let response = crate::net::get(url).timeout(Duration::from_secs(5)).call().ok()?;
    std::io::Read::read_to_end(&mut response.into_reader().take(4 << 20), &mut bytes).ok()?;
    std::fs::create_dir_all(file.parent()?).ok()?;
    std::fs::write(&file, bytes).ok()?;
    Some(file)
}

use std::io::Read as _;

/// Excludes the computer's own battery.
fn devices() -> Vec<Charge> {
    let said = bounded::text("upower", &["--dump"], Duration::from_secs(3));
    let mut found = Vec::new();
    for block in said.split("\n\n") {
        if !block.starts_with("Device:") || block.contains("DisplayDevice") || block.contains("power supply:         yes") {
            continue;
        }
        let field = |name: &str| block.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_string()));
        let Some(percent) = field("percentage:").and_then(|p| p.trim_end_matches('%').split(['.', ',']).next()?.parse::<u32>().ok()) else { continue };
        let kind = block.lines().nth(1).map(str::trim).unwrap_or("");
        let icon = match kind {
            "mouse" | "touchpad" => "mouse",
            "keyboard" => "keyboard",
            "headset" | "headphones" | "audio" => "headphones",
            "gaming-input" => "gamepad",
            "phone" | "tablet" => "phone",
            "line-power" => continue,
            _ => "battery",
        };
        let name = field("model:").filter(|m| !m.is_empty()).unwrap_or_else(|| "A device".into());
        let charging = field("state:").is_some_and(|s| s == "charging" || s == "fully-charged");
            // /org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF
        let address = field("native-path:").and_then(|p| p.rsplit("dev_").next().filter(|_| p.contains("/dev_")).map(|a| a.replace('_', ":"))).unwrap_or_default();
        found.push(Charge { address, ..Charge::new(name, icon, percent, charging) });
    }
    found
}

/// Percent used, and "N GB free".
fn disk() -> (u32, String) {
    let Ok(path) = std::ffi::CString::new(home().to_string_lossy().as_bytes()) else { return (0, String::new()) };
    let mut fs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut fs) } != 0 {
        return (0, String::new());
    }
    let total = fs.f_blocks as u64 * fs.f_frsize as u64;
    let free = fs.f_bavail as u64 * fs.f_frsize as u64;
    let used = if total == 0 { 0 } else { (100 * total.saturating_sub(free) / total) as u32 };
    (used, format!("{} free", gigabytes(free)))
}

fn gigabytes(n: u64) -> String {
    let g = n as f64 / 1e9;
    if g >= 100. { format!("{g:.0} GB") } else if g >= 1. { format!("{g:.1} GB") } else { format!("{:.0} MB", n as f64 / 1e6) }
}

fn memory_said() -> String {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |name: &str| info.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024;
    let (total, free) = (field("MemTotal:"), field("MemAvailable:"));
    format!("{:.1} of {:.0} GB", total.saturating_sub(free) as f64 / 1e9, total as f64 / 1e9)
}

/// Up to 3 folders deep, at most 4000.
fn pictures() -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![(home().join("Pictures"), 0)];
    while let Some((dir, depth)) = folders.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() && depth < 3 {
                folders.push((path, depth + 1));
            } else if [".jpg", ".jpeg", ".png", ".webp"].iter().any(|e| name.ends_with(e)) && found.len() < 4000 {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// At twice its size (×UI scale), cached in ~/.cache/nami/widget-photos.
fn photo_for(path: &Path, size: Size) -> Option<PathBuf> {
    let mut hash = DefaultHasher::new();
    (path, modified(path), size.word()).hash(&mut hash);
    let file = home().join(format!(".cache/nami/widget-photos/{:x}.jpg", hash.finish()));
    if file.exists() {
        return Some(file);
    }
    let (w, h) = size.pixels();
    let scale = 2. * crate::look::scale();
    let picture = image::open(path).ok()?.resize_to_fill((w * scale) as u32, (h * scale) as u32, image::imageops::FilterType::Triangle);
    std::fs::create_dir_all(file.parent()?).ok()?;
    let partial = file.with_extension("new");
    picture.to_rgb8().save_with_format(&partial, image::ImageFormat::Jpeg).ok()?;
    std::fs::rename(&partial, &file).ok()?;
    Some(file)
}

fn city(zone: &str, here_offset: i32, twelve: bool) -> Option<City> {
    let format = if twelve { "+%-I:%M %p\t%H\t%M\t%z\t%j" } else { "+%H:%M\t%H\t%M\t%z\t%j" };
    let out = bounded::output(Command::new("date").arg(format).env("TZ", zone), Duration::from_secs(2))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut parts = said.split('\t');
    let time = parts.next()?.to_string();
    let hour = parts.next()?.parse().ok()?;
    let minute = parts.next()?.parse().ok()?;
    let z = parts.next()?;
    let sign = if z.starts_with('-') { -1 } else { 1 };
    let offset = sign * (z.get(1..3)?.parse::<i32>().ok()? * 60 + z.get(3..5)?.parse::<i32>().ok()?);
    let day_there: i32 = parts.next()?.trim_start_matches('0').parse().unwrap_or(0);
    let day_here: i32 = crate::system::local_now().tm_yday + 1;
    let diff = offset - here_offset;
    let hours = diff as f32 / 60.;
    let apart = if diff == 0 { "Same time".to_string() } else if hours.fract() == 0. { format!("{}{} hrs", if diff > 0 { "+" } else { "−" }, hours.abs() as i32) } else { format!("{}{:.1} hrs", if diff > 0 { "+" } else { "−" }, hours.abs()) };
    let when = match day_there - day_here {
        0 => "Today",
        1 | -364 | -365 => "Tomorrow",
        _ => "Yesterday",
    };
    let name = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ");
    Some(City { name, time, hour, minute, apart: format!("{when}, {apart}") })
}

fn here_offset() -> i32 {
    (crate::system::local_now().tm_gmtoff / 60) as i32
}

fn twelve_hours() -> bool {
    crate::system::clock_of(&crate::system::local_now(), "auto", false).ends_with('M')
}

/// Soonest first, as (day and time, title).
fn events() -> Vec<(String, String)> {
    crate::eds::events()
        .into_iter()
        .filter(|e| e.all_day || e.starts >= now_secs() - 60)
        .take(5)
        .map(|e| (if e.all_day { format!("{}, all day", e.day) } else { format!("{} {}", e.day, e.when) }, e.what))
        .collect()
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn day_said(date: (i32, i32, i32), today: (i32, i32, i32), tomorrow: (i32, i32, i32)) -> String {
    if date == today { "Today".to_string() } else if date == tomorrow { "Tomorrow".to_string() } else { format!("{} {}", date.2, ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(date.1 - 1).clamp(0, 11) as usize]) }
}

/// Read when EDS isn't available.
pub fn calendar_file() -> PathBuf {
    home().join(".local/share/evolution/calendar/system/calendar.ics")
}

#[derive(Clone, PartialEq, Debug)]
pub struct Event {
    /// Seconds since the Unix epoch.
    pub starts: i64,
    pub ends: i64,
    pub all_day: bool,
    /// "09:30", or "All day".
    pub when: String,
    /// "Today", "Tomorrow", "12 Nov".
    pub day: String,
    pub what: String,
    /// 0xrrggbb.
    pub colour: Option<u32>,
    pub place: String,
    pub link: Option<String>,
}

pub fn time_said(minutes: i32, twelve: bool) -> String {
    if twelve { format!("{}:{:02} {}", (minutes / 60 + 11) % 12 + 1, minutes % 60, if minutes < 12 * 60 { "AM" } else { "PM" }) } else { format!("{:02}:{:02}", minutes / 60, minutes % 60) }
}

/// "10:00–10:30 · Room 4".
pub fn about(e: &Event) -> String {
    let at = |t: i64| {
        let tm = crate::system::local(t);
        time_said(tm.tm_hour * 60 + tm.tm_min, twelve_hours())
    };
    let when = if e.all_day { "All day".to_string() } else if e.ends > e.starts { format!("{}–{}", at(e.starts), at(e.ends)) } else { at(e.starts) };
    let place = e.place.lines().next().unwrap_or("").trim();
    if place.is_empty() || place.starts_with("https://") { when } else { format!("{when} · {place}") }
}

/// Day is "Today" while it's in progress.
pub fn event_of(f: &crate::ical::Found, colour: Option<u32>, now: i64) -> Event {
    let ymd = |t: i64| {
        let tm = crate::system::local(t as libc::time_t);
        (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
    };
    let today = ymd(now);
    let tomorrow = {
        let mut tm = crate::system::local(now as libc::time_t);
        tm.tm_mday += 1;
        tm.tm_hour = 12;
        ymd(unsafe { libc::mktime(&mut tm) } as i64)
    };
    let tm = crate::system::local(f.start as libc::time_t);
    let when = if f.all_day { "All day".to_string() } else { time_said(tm.tm_hour * 60 + tm.tm_min, twelve_hours()) };
    let day = if f.start < now && f.end > now { "Today".to_string() } else { day_said(ymd(f.start), today, tomorrow) };
    Event { starts: f.start, ends: f.end, all_day: f.all_day, when, day, what: f.what.clone(), colour, place: f.place.clone(), link: f.link.clone() }
}

pub fn start(cx: &mut App) {
    let wanted = Arc::new(Mutex::new(Wanted::default()));
    let live = cx.new(|_| Live::default());
    cx.set_global(Shared(live.clone(), wanted.clone()));
    let (say, mut heard) = mpsc::unbounded::<Live>();
    std::thread::spawn(move || {
        let mut now = Live::default();
        let mut said = Live::default();
        let mut busy = crate::system::Busy::default();
        let mut second: u64 = 0;
        let mut pictures_at: Option<Instant> = None;
        let mut pictures_found: Vec<PathBuf> = Vec::new();
        let mut note_at: Option<SystemTime> = None;
        let mut last_asked = Wanted::default();
        let mut gallery_was = false;
        loop {
            let asked = wanted.lock().map(|w| w.clone()).unwrap_or_default();
            let fresh = asked != last_asked;
            last_asked.clone_from(&asked);
            let wants = |k: Kind| asked.kinds.contains(&k);
            if wants(Kind::System) {
                if fresh || second % 2 == 0 {
                    let push = |list: &mut Vec<f32>, v: u32| {
                        list.push(v as f32);
                        if list.len() > 60 {
                            list.remove(0);
                        }
                    };
                    push(&mut now.processor_history, busy.processor());
                    push(&mut now.memory_history, crate::system::memory());
                }
                if fresh || second % 10 == 0 {
                    now.memory_said = memory_said();
                }
                if fresh || second % 30 == 0 {
                    (now.disk, now.disk_said) = disk();
                }
            } else if !now.processor_history.is_empty() {
                (now.processor_history, now.memory_history) = (Vec::new(), Vec::new());
            }
            if wants(Kind::Playing) && (fresh || second % 2 == 0) {
                now.playing = playing();
            }
            let gallery = GALLERY.load(std::sync::atomic::Ordering::Relaxed);
            if (wants(Kind::Battery) || gallery) && (fresh || second % 30 == 0 || (gallery && !gallery_was)) {
                now.devices = devices();
            }
            gallery_was = gallery;
            if wants(Kind::Note) {
                let at = modified(&note_file());
                if at != note_at || (fresh || second % 30 == 0) {
                    note_at = at;
                    now.note = std::fs::read_to_string(note_file()).unwrap_or_default().chars().take(2000).collect();
                }
            }
            if wants(Kind::Calendar) && (fresh || second % 60 == 0) {
                now.events = events();
            }
            if wants(Kind::Clock) && (fresh || second % 15 == 0) {
                let (offset, twelve) = (here_offset(), twelve_hours());
                now.cities = asked.cities.iter().take(3).filter_map(|z| city(z, offset, twelve)).collect();
            }
            if wants(Kind::Places) && ((fresh || second % 60 == 0) || now.places.len() != asked.places.len()) {
                now.places = asked.places.iter().filter_map(|e| Some((e.clone(), crate::widgets::place_for(e)?))).collect();
                // Keep missing entries as placeholders, or they'd be looked up every second.
                for e in &asked.places {
                    if !now.places.iter().any(|(k, _)| k == e) {
                        now.places.push((e.clone(), crate::widget_faces::Place { name: String::new(), picture: crate::widget_faces::Picture::Glyph("") }));
                    }
                }
            }
            if wants(Kind::Photos) {
                // Rescan every 10 minutes; a new pick every 15, in a hash-shuffled order.
                if fresh || pictures_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(600)) {
                    pictures_at = Some(Instant::now());
                    pictures_found = pictures();
                }
                if fresh || second % 15 == 0 || now.photos.len() != asked.photo_sizes.len() {
                    let quarter = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 900);
                    (now.photos, now.photo_original) = if pictures_found.is_empty() {
                        (Vec::new(), None)
                    } else {
                        let mut hash = DefaultHasher::new();
                        quarter.hash(&mut hash);
                        let pick = &pictures_found[(hash.finish() % pictures_found.len() as u64) as usize];
                        (asked.photo_sizes.iter().filter_map(|s| Some((*s, photo_for(pick, *s)?))).collect(), Some(pick.clone()))
                    };
                }
            }
            if now != said {
                said = now.clone();
                if say.unbounded_send(now.clone()).is_err() {
                    return;
                }
            }
            second += 1;
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    cx.spawn(async move |cx| {
        while let Some(now) = heard.next().await {
            live.update(cx, |live, cx| {
                *live = now;
                cx.notify();
            });
        }
    })
    .detach();
}

pub fn follow(layout: &crate::widget_layout::Layout, cx: &App) {
    let mut kinds: Vec<Kind> = layout.items.iter().map(|i| i.kind).collect();
    kinds.dedup();
    let mut photo_sizes: Vec<Size> = layout.items.iter().filter(|i| i.kind == Kind::Photos).map(|i| i.size).collect();
    photo_sizes.dedup();
    let mut places: Vec<String> = layout.items.iter().filter(|i| i.kind == Kind::Places).flat_map(|i| if i.extra.is_empty() { crate::widgets::PLACES.map(String::from).to_vec() } else { i.extra.clone() }).collect();
    places.dedup();
    if let Ok(mut wanted) = cx.global::<Shared>().1.lock() {
        *wanted = Wanted { kinds, photo_sizes, cities: layout.cities.clone(), places };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_day() {
        assert_eq!(time_said(9 * 60 + 5, false), "09:05");
        assert_eq!(time_said(13 * 60 + 30, true), "1:30 PM");
        assert_eq!(time_said(0, true), "12:00 AM");
        assert_eq!(day_said((2026, 12, 9), (2026, 12, 9), (2026, 12, 10)), "Today");
        assert_eq!(day_said((2026, 11, 12), (2026, 12, 9), (2026, 12, 10)), "12 Nov");
    }
}
