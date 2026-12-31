//! The island: the clock in the centre of the bar plus live updates beside it.
//! Brief moments replace the clock for a few seconds; a click opens a black card below it.
//! Priority (`arrange`): newest moment, then ongoing activities; the next one sits in a bubble.
//! Submodules: `compact` (surface), `card`, `faces`, `audio`, `colour`, `sources`, `shelf`, `skip`.
//! Idle cost: no redraws unless something live is changing.

mod audio;
mod card;
mod colour;
mod compact;
mod faces;
#[cfg(debug_assertions)]
mod look;
mod components;
mod shelf;
mod skip;
mod sources;
pub mod told;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Bounds, Entity, Global, Pixels, Window};

pub use card::Tab;
pub use compact::Compact;

use crate::look::px;
use crate::notifications::Picture;
use crate::widget_data::Event;

const SHOT_FOR: Duration = Duration::from_millis(1800);
const CHARGING_FOR: Duration = Duration::from_millis(3000);
const FOCUS_FOR: Duration = Duration::from_millis(2200);
const NOTE_FOR: Duration = Duration::from_millis(3600);
const DONE_FOR: Duration = Duration::from_millis(5000);
const BLUETOOTH_FOR: Duration = Duration::from_millis(3500);
const AIRPODS_FOR: Duration = Duration::from_millis(3000);
const KEPT_FOR: Duration = Duration::from_millis(2200);
const PAUSED_FOR: Duration = Duration::from_secs(120);
/// Then "Now" for `NOW_FOR` seconds, or until it ends if sooner.
const SOON: i64 = 5 * 60;
const NOW_FOR: i64 = 5 * 60;

/// From playerctl (any MPRIS player).
#[derive(Clone, PartialEq, Debug)]
pub struct Playing {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub art: Option<PathBuf>,
    pub going: bool,
    /// Seconds.
    pub length: Option<f64>,
}

#[derive(Clone)]
pub enum Face {
    Clock,
    Level(crate::osd::Shown),
    Shot,
    Charging { percent: u32, until_full: Option<String> },
    Focus { on: bool, sleep: bool },
    Note { app: String, summary: String, picture: Option<Picture> },
    Done,
    Bluetooth { name: String, icon: &'static str, battery: Option<u32> },
    /// The lower bud's battery; shown wider.
    AirPods { name: String, charge: Option<crate::pods::Charge>, glyph: &'static str },
    Kept { count: usize, name: String },
    /// Elapsed seconds.
    Recording(u64),
    /// A component's, by the time it is shown.
    Component { run: u32, name: String, line: crate::component_tree::IslandLine },
    Timer { left: u64, paused: bool },
    /// `minutes` 0 means started; `about` is "10:00–10:30 · Room 4".
    Soon { what: String, minutes: i64, about: String, link: Option<String> },
    Playing { art: Option<PathBuf>, going: bool, title: String, artist: String },
    PodsLow(u32),
    /// nami-seed.service.
    Setup(Seeding),
    SetUp { ok: bool },
}

/// From /run/nami-seed/status.
#[derive(Clone, PartialEq, Debug)]
pub struct Seeding {
    /// "working", "waiting" (for a network) or "failed".
    pub state: String,
    pub percent: u32,
    /// "download", "install" or "".
    pub detail: String,
}

impl Seeding {
    pub fn said(&self) -> &'static str {
        match (self.state.as_str(), self.detail.as_str()) {
            ("failed", _) => "Click to Try Again",
            ("waiting", _) => "Waiting for a Network",
            (_, "download") => "Downloading Apps",
            (_, "install") => "Installing Apps",
            _ => "Getting Ready",
        }
    }
}

impl Face {
    /// Ignores data; a change triggers the cross-fade.
    fn key(&self) -> u8 {
        match self {
            Face::Clock => 0,
            Face::Level(_) => 1,
            Face::Shot => 2,
            Face::Charging { .. } => 3,
            Face::Focus { .. } => 4,
            Face::Note { .. } => 5,
            Face::Done => 6,
            Face::Recording(_) => 7,
            Face::Timer { .. } => 8,
            Face::Playing { .. } => 9,
            Face::Bluetooth { .. } => 10,
            Face::Kept { .. } => 11,
            Face::Soon { .. } => 12,
            Face::AirPods { .. } => 13,
            Face::PodsLow(_) => 14,
            Face::Setup(_) => 15,
            Face::SetUp { .. } => 16,
            Face::Component { .. } => 17,
        }
    }

    /// For tests/vm-quick.sh.
    fn word(&self) -> &'static str {
        match self {
            Face::Clock => "clock",
            Face::Level(_) => "level",
            Face::Shot => "shot",
            Face::Charging { .. } => "charging",
            Face::Focus { .. } => "focus",
            Face::Note { .. } => "note",
            Face::Done => "done",
            Face::Recording(_) => "recording",
            Face::Timer { .. } => "timer",
            Face::Playing { .. } => "playing",
            Face::Bluetooth { .. } => "bluetooth",
            Face::Kept { .. } => "kept",
            Face::Soon { .. } => "soon",
            Face::AirPods { .. } => "airpods",
            Face::PodsLow(_) => "airpods-low",
            Face::Setup(_) => "setup",
            Face::SetUp { .. } => "set-up",
            Face::Component { .. } => "component",
        }
    }

    /// The clock stays, with content on either side.
    fn around(&self) -> bool {
        matches!(self, Face::Clock | Face::Recording(_) | Face::Component { .. } | Face::Timer { .. } | Face::Soon { .. } | Face::Playing { .. } | Face::PodsLow(_) | Face::Setup(_))
    }
}

/// Priority order.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Live {
    Moment,
    Setup,
    Component(u32),
    Recording,
    Timer,
    Soon,
    Playing,
    Pods,
}

/// Returns (island, bubble); the swiped-to `front` moves to the head.
pub fn arrange(moment: bool, lasting: &[Live], front: Option<Live>) -> (Option<Live>, Option<Live>) {
    let mut lasting: Vec<Live> = lasting.to_vec();
    if let Some(i) = front.and_then(|f| lasting.iter().position(|l| *l == f)) {
        let chosen = lasting.remove(i);
        lasting.insert(0, chosen);
    }
    if moment { (Some(Live::Moment), lasting.first().copied()) } else { (lasting.first().copied(), lasting.get(1).copied()) }
}

/// "timer 5 min", "5m timer", "timer 1:30"…; 1 s to 24 h; a bare number means minutes.
pub fn timer_of(said: &str) -> Option<u64> {
    let lower = said.trim().to_lowercase();
    let rest = lower.strip_prefix("timer").or_else(|| lower.strip_suffix("timer"))?.trim();
    let rest = rest.strip_prefix("for ").unwrap_or(rest).trim();
    let secs = if let Some((m, s)) = rest.split_once(':') {
        m.trim().parse::<u64>().ok()? * 60 + s.trim().parse::<u64>().ok().filter(|s| *s < 60)?
    } else {
        let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        let n: f64 = number.parse().ok()?;
        let by = match rest[number.len()..].trim() {
            "" | "m" | "min" | "mins" | "minute" | "minutes" => 60.,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.,
            _ => return None,
        };
        (n * by).round() as u64
    };
    (1..=24 * 3600).contains(&secs).then_some(secs)
}

pub fn clock_of(secs: u64) -> String {
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60) } else { format!("{}:{:02}", secs / 60, secs % 60) }
}

pub fn length_said(secs: u64) -> String {
    let plural = |n: u64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => plural(s, "second"),
        (0, m, 0) => plural(m, "minute"),
        (0, m, s) if m < 2 => plural(m * 60 + s, "second"),
        (0, m, _) => plural(m, "minute"),
        (h, 0, _) => plural(h, "hour"),
        (h, m, _) => format!("{} {}", plural(h, "hour"), plural(m, "minute")),
    }
}

/// Minutes until start (0: started). Zero-length events show for 1 minute.
pub fn soon_of(events: &[Event], now: i64) -> Option<(Event, i64)> {
    events
        .iter()
        .filter(|e| !e.all_day)
        .find(|e| {
            let after = if e.ends > e.starts { (e.ends - e.starts).min(NOW_FOR) } else { 60 };
            e.starts - now <= SOON && now - e.starts < after
        })
        .map(|e| (e.clone(), ((e.starts - now).max(0) + 59) / 60))
}

struct Timer {
    ends: Instant,
    length: u64,
    paused: Option<Duration>,
}

impl Timer {
    fn left(&self) -> Duration {
        self.paused.unwrap_or_else(|| self.ends.saturating_duration_since(Instant::now()))
    }
}

pub struct Island {
    /// Expiry and a sequence number.
    moment: Option<(Face, Instant, u64)>,
    told: u64,
    playing: Option<Playing>,
    paused_at: Option<Instant>,
    timer: Option<Timer>,
    events: Vec<Event>,
    soon: Option<(Event, i64)>,
    /// Do Not Disturb: upcoming events show only in the card.
    quiet: bool,
    front: Option<Live>,
    started: Instant,
    card: Option<gpui::WindowHandle<card::Card>>,
    /// 0xrrggbb.
    colour: Option<(PathBuf, Option<u32>)>,
    shelf: Vec<PathBuf>,
    pods_low: Option<u32>,
    setup: Option<Seeding>,
    components: Vec<components::Shown>,
}

pub struct Shared(pub Entity<Island>);
impl Global for Shared {}

/// Shared with the bar, which leaves `room` free in its centre.
#[derive(Default)]
pub struct Geometry {
    pub resting: Cell<f32>,
    pub room: Cell<f32>,
}

struct Shape(Rc<Geometry>);
impl Global for Shape {}

fn geometry(cx: &App) -> Rc<Geometry> {
    cx.try_global::<Shape>().map(|s| s.0.clone()).unwrap_or_default()
}

fn live(cx: &App) -> crate::settings::Live {
    cx.global::<crate::settings::Now>().0.read(cx).bar.live.clone()
}

pub fn start(cx: &mut App) {
    shelf::sweep();
    let island = cx.new(|_| Island {
        components: Vec::new(),
        moment: None,
        told: 0,
        playing: None,
        paused_at: None,
        timer: None,
        events: Vec::new(),
        soon: None,
        quiet: false,
        front: None,
        started: Instant::now(),
        card: None,
        colour: None,
        shelf: shelf::kept(),
        pods_low: None,
        setup: None,
    });
    cx.set_global(Shared(island.clone()));
    cx.set_global(Shape(Rc::new(Geometry::default())));
    if let Some(notes) = cx.try_global::<crate::notifications::Shared>().map(|n| n.0.clone()) {
        let following = island.clone();
        cx.observe(&notes, move |notes, cx| {
            let quiet = notes.read(cx).quiet;
            following.update(cx, |i, cx| {
                if i.quiet != quiet {
                    i.quiet = quiet;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    // Pushed by playerctl --follow, not polled.
    let (said, mut heard) = futures::channel::mpsc::unbounded::<Option<Playing>>();
    std::thread::spawn(move || follow_player(said));
    let following = island.clone();
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(now) = heard.next().await {
            let art = now.as_ref().and_then(|p| p.art.clone());
            let wants_colour = following.update(cx, |island, cx| {
                let was_going = island.playing.as_ref().is_some_and(|p| p.going);
                match &now {
                    Some(p) if !p.going && (was_going || island.paused_at.is_none()) => island.paused_at = Some(Instant::now()),
                    Some(p) if p.going => island.paused_at = None,
                    _ => {}
                }
                if now.is_none() {
                    island.paused_at = None;
                }
                island.playing = now;
                cx.notify();
                art.clone().filter(|a| island.colour.as_ref().is_none_or(|(of, _)| of != a))
            });
            if let Some(art) = wants_colour {
                let found = cx.background_executor().spawn({
                    let art = art.clone();
                    async move { colour::of(&art) }
                }).await;
                following.update(cx, |island, cx| {
                    island.colour = Some((art, found));
                    cx.notify();
                });
            }
            let island = following.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(PAUSED_FOR + Duration::from_millis(100)).await;
                island.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    })
    .detach();
    sources::start(island, cx);
}

/// Restarts it when it exits.
pub fn follow_player(said: futures::channel::mpsc::UnboundedSender<Option<Playing>>) {
    use std::io::BufRead;
    const FORMAT: &str = "{{status}}\t{{title}}\t{{artist}}\t{{playerName}}\t{{mpris:artUrl}}\t{{mpris:length}}";
    loop {
        let mut command = std::process::Command::new("playerctl");
        command.args(["--follow", "metadata", "--format", FORMAT]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        // PR_SET_PDEATHSIG: playerctl exits with the desktop.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let child = command.spawn();
        let Ok(mut child) = child else {
            std::thread::sleep(Duration::from_secs(300));
            continue;
        };
        if let Some(out) = child.stdout.take() {
            for line in std::io::BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if said.unbounded_send(playing_of(&line)).is_err() {
                    let _ = child.kill();
                    return;
                }
            }
        }
        let _ = child.wait();
        let _ = said.unbounded_send(None);
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// None when stopped or untitled.
pub fn playing_of(line: &str) -> Option<Playing> {
    let mut parts = line.trim_end_matches(['\n', '\r']).split('\t');
    let (status, title) = (parts.next()?, parts.next()?);
    if title.is_empty() || status == "Stopped" || status.is_empty() {
        return None;
    }
    let (artist, app, art, length) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut name: String = app.split('.').next().unwrap_or(app).to_string();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    Some(Playing {
        title: title.to_string(),
        artist: artist.to_string(),
        app: name,
        art: if art.is_empty() { None } else { crate::widget_data::art_file(art) },
        going: status == "Playing",
        length: length.trim().parse::<f64>().ok().filter(|l| *l > 0.).map(|us| us / 1e6),
    })
}

fn shared(cx: &App) -> Option<Entity<Island>> {
    cx.try_global::<Shared>().map(|s| s.0.clone())
}

/// The newest replaces older ones; an open card stays open.
fn moment(face: Face, lasts: Duration, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    let id = island.update(cx, |i, cx| {
        i.told += 1;
        i.moment = Some((face, Instant::now() + lasts, i.told));
        cx.notify();
        i.told
    });
    cx.spawn(async move |cx| {
        cx.background_executor().timer(lasts).await;
        island.update(cx, |i, cx| {
            if i.moment.as_ref().is_some_and(|m| m.2 == id) {
                i.moment = None;
                cx.notify();
            }
        });
    })
    .detach();
}

/// osd.rs then shows its own only when the bar is hidden.
pub fn takes_levels(cx: &App) -> bool {
    let live = live(cx);
    live.on && live.levels && shared(cx).is_some()
}

/// `lasts` roughly matches osd.rs.
pub fn level(shown: crate::osd::Shown, lasts: Duration, cx: &mut App) {
    moment(Face::Level(shown), lasts, cx);
}

/// Only the user's own (under $HOME, or copied), not scripted ones saved elsewhere.
pub fn shot(path: Option<&str>, cx: &mut App) {
    let live = live(cx);
    let home = std::env::var("HOME").unwrap_or_default();
    let theirs = path.is_none_or(|p| !home.is_empty() && p.starts_with(&home));
    if live.on && live.screenshots && theirs {
        moment(Face::Shot, SHOT_FOR, cx);
    }
}

/// Right after plugging in the rate is unreliable; `battery::say_time` drops it then.
pub fn charging(percent: u32, cx: &mut App) {
    let live = live(cx);
    if live.on && live.charging {
        let until_full = crate::battery::now().filter(|b| b.status == "Charging").and_then(|b| b.hours).and_then(crate::battery::say_time);
        moment(Face::Charging { percent, until_full }, CHARGING_FOR, cx);
    }
}

/// Skipped in the first 5 s, while the state is restored.
pub fn focus(on: bool, sleep: bool, cx: &mut App) {
    let live = live(cx);
    if live.on && live.focus && shared(cx).is_some_and(|i| i.read(cx).started.elapsed() > Duration::from_secs(5)) {
        moment(Face::Focus { on, sleep }, FOCUS_FOR, cx);
    }
}

pub fn note(app: String, summary: String, picture: Option<Picture>, cx: &mut App) {
    let live = live(cx);
    if live.on && live.notifications {
        moment(Face::Note { app, summary, picture }, NOTE_FOR, cx);
    }
}

/// `path` is BlueZ's object path. Skipped for AirPods (`airpods`).
pub fn bluetooth(path: &str, name: String, icon: &'static str, battery: Option<u32>, cx: &mut App) {
    let live = live(cx);
    if live.on && live.bluetooth && !crate::airpods::knows(path, cx) {
        moment(Face::Bluetooth { name, icon, battery }, BLUETOOTH_FOR, cx);
    }
}

pub fn airpods(name: String, charge: Option<crate::pods::Charge>, glyph: &'static str, cx: &mut App) {
    let live = live(cx);
    if live.on && live.bluetooth {
        moment(Face::AirPods { name, charge, glyph }, AIRPODS_FOR, cx);
    }
}

pub fn pods_low(low: Option<u32>, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    island.update(cx, |i, cx| {
        if i.pods_low != low {
            i.pods_low = low;
            cx.notify();
        }
    });
}

/// `ended` also shows a moment.
pub fn seeding(now: Option<Seeding>, ended: Option<bool>, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    island.update(cx, |i, cx| {
        if i.setup != now {
            i.setup = now;
            cx.notify();
        }
    });
    if let Some(ok) = ended {
        moment(Face::SetUp { ok }, NOTE_FOR, cx);
    }
}

fn keep(paths: Vec<PathBuf>, cx: &mut App) {
    if paths.is_empty() {
        return;
    }
    let Some(island) = shared(cx) else { return };
    let name = paths[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let count = paths.len();
    cx.spawn(async move |cx| {
        cx.background_executor().spawn(async move { shelf::keep(&paths) }).await;
        let _ = cx.update(|cx| {
            island.update(cx, |i, cx| {
                i.shelf = shelf::kept();
                cx.notify();
            });
            if card::open_tab(cx).is_none() {
                moment(Face::Kept { count, name }, KEPT_FOR, cx);
            }
        });
    })
    .detach();
}

fn forget(path: PathBuf, cx: &mut App) {
    shelf::forget(&path);
    if let Some(island) = shared(cx) {
        island.update(cx, |i, cx| {
            i.shelf = shelf::kept();
            cx.notify();
        });
    }
}

fn forget_all(cx: &mut App) {
    let kept = shared(cx).map(|i| i.read(cx).shelf.clone()).unwrap_or_default();
    for path in kept {
        forget(path, cx);
    }
}

/// Replaces any running one.
pub fn start_timer(secs: u64, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    island.update(cx, |i, cx| {
        i.timer = Some(Timer { ends: Instant::now() + Duration::from_secs(secs), length: secs, paused: None });
        cx.notify();
    });
    tick_timer(island, cx);
}

pub fn more_time(by: u64, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    island.update(cx, |i, cx| {
        if let Some(t) = &mut i.timer {
            t.ends += Duration::from_secs(by);
            t.paused = t.paused.map(|p| p + Duration::from_secs(by));
            t.length += by;
            cx.notify();
        }
    });
}

pub fn pause_timer(pause: bool, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    let resumed = island.update(cx, |i, cx| {
        let Some(t) = &mut i.timer else { return false };
        match (pause, t.paused) {
            (true, None) => t.paused = Some(t.left()),
            (false, Some(left)) => {
                t.ends = Instant::now() + left;
                t.paused = None;
            }
            _ => return false,
        }
        cx.notify();
        !pause
    });
    if resumed {
        tick_timer(island, cx);
    }
}

fn timer_paused(cx: &App) -> bool {
    shared(cx).is_some_and(|i| i.read(cx).timer.as_ref().is_some_and(|t| t.paused.is_some()))
}

pub fn stop_timer(cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    island.update(cx, |i, cx| {
        i.timer = None;
        cx.notify();
    });
}

/// A length, `stop`, `more`, `pause`, `resume`.
pub fn told(what: &str, cx: &mut App) {
    match what.trim() {
        "stop" | "off" | "cancel" => stop_timer(cx),
        "more" => more_time(60, cx),
        "pause" => pause_timer(true, cx),
        "resume" => pause_timer(false, cx),
        other => {
            if let Some(secs) = timer_of(&format!("timer {other}")) {
                start_timer(secs, cx);
            }
        }
    }
}

/// `nami-desktop island …`, for VM tests and scripts.
pub fn told_island(what: &str, cx: &mut App) {
    let mut words = what.split_whitespace();
    match words.next() {
        Some("open") => {
            let tab = words.next().and_then(Tab::of);
            expand(tab, None, cx);
        }
        Some("close") => card::collapse(cx),
        Some("show") => components::show(words.next().unwrap_or(""), cx),
        Some("swipe") => swipe(words.next() != Some("left"), cx),
        Some("bluetooth") => {
            let battery = words.next().and_then(|b| b.parse().ok());
            let name = words.collect::<Vec<_>>().join(" ");
            bluetooth("", if name.is_empty() { "Headphones".into() } else { name }, "headphones", battery, cx);
        }
        Some("airpods") => {
            // A trailing "+" means charging.
            let said = words.next().unwrap_or("-");
            let charge = said.trim_end_matches('+').parse().ok().map(|percent| crate::pods::Charge { percent, charging: said.ends_with('+') });
            let name = words.collect::<Vec<_>>().join(" ");
            airpods(if name.is_empty() { "AirPods Pro".into() } else { name }, charge, "airpods-pro", cx);
        }
        Some("keep") => keep(words.map(PathBuf::from).collect(), cx),
        #[cfg(debug_assertions)]
        Some("look") if crate::look_only() => look::told(&words.collect::<Vec<_>>(), cx),
        _ => {}
    }
}

/// At zero, plays the chime and shows Done.
fn tick_timer(island: Entity<Island>, cx: &mut App) {
    static TICKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if TICKING.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            let left = island.read_with(cx, |i, _| i.timer.as_ref().filter(|t| t.paused.is_none()).map(|t| t.left()));
            let Some(left) = left else { break };
            if left.is_zero() {
                let _ = cx.update(|cx| {
                    island.update(cx, |i, _| i.timer = None);
                    crate::sounds::play(crate::sounds::Effect::Timer, cx);
                    moment(Face::Done, DONE_FOR, cx);
                });
                break;
            }
            let to_next = Duration::from_nanos((left.as_nanos() % 1_000_000_000) as u64);
            cx.background_executor().timer(if to_next.is_zero() { Duration::from_secs(1) } else { to_next + Duration::from_millis(5) }).await;
            island.update(cx, |_, cx| cx.notify());
        }
        TICKING.store(false, std::sync::atomic::Ordering::Relaxed);
    })
    .detach();
}

/// For Control Center, instead of querying playerctl.
pub fn playing(cx: &App) -> Option<Playing> {
    shared(cx).and_then(|island| island.read(cx).playing.clone())
}

pub fn timer_left(cx: &App) -> Option<u64> {
    shared(cx)?.read(cx).timer_left()
}

pub fn entity(cx: &App) -> Option<Entity<Island>> {
    shared(cx)
}

impl Island {
    fn showing_playing(&self) -> Option<&Playing> {
        self.playing.as_ref().filter(|p| p.going || self.paused_at.is_none_or(|at| at.elapsed() < PAUSED_FOR))
    }

    fn timer_left(&self) -> Option<u64> {
        self.timer.as_ref().map(|t| t.left().as_secs_f64().ceil() as u64)
    }

    fn face_of(&self, kind: Live, recording: Option<u64>) -> Face {
        match kind {
            Live::Moment => self.moment.as_ref().map_or(Face::Clock, |m| m.0.clone()),
            Live::Recording => Face::Recording(recording.unwrap_or(0)),
            Live::Component(run) => self.components.iter().find(|p| p.run == run).and_then(|p| Some(Face::Component { run, name: p.name.clone(), line: p.line.clone()? })).unwrap_or(Face::Clock),
            Live::Timer => Face::Timer { left: self.timer_left().unwrap_or(0), paused: self.timer.as_ref().is_some_and(|t| t.paused.is_some()) },
            Live::Soon => self.soon.as_ref().map_or(Face::Clock, |(e, minutes)| Face::Soon { what: e.what.clone(), minutes: *minutes, about: crate::widget_data::about(e), link: e.link.clone() }),
            Live::Pods => Face::PodsLow(self.pods_low.unwrap_or(0)),
            Live::Setup => self.setup.clone().map_or(Face::Clock, Face::Setup),
            Live::Playing => {
                let p = self.showing_playing();
                Face::Playing {
                    art: p.and_then(|p| p.art.clone()),
                    going: p.is_some_and(|p| p.going),
                    title: p.map_or(String::new(), |p| p.title.clone()),
                    artist: p.map_or(String::new(), |p| p.artist.clone()),
                }
            }
        }
    }

    fn lasting(&self, live: &crate::settings::Live, recording: Option<u64>) -> Vec<Live> {
        // Always shown: setup happens once, and a component is shown as something was asked for.
        let first = self.setup.as_ref().map(|_| Live::Setup).into_iter().chain(self.components.iter().filter(|p| p.line.is_some()).map(|p| Live::Component(p.run)));
        let ours = [
            (recording.is_some() && live.recording, Live::Recording),
            (self.timer.is_some() && live.timer, Live::Timer),
            (self.soon.is_some() && live.calendar && !self.quiet, Live::Soon),
            (self.showing_playing().is_some() && live.playing, Live::Playing),
            (self.pods_low.is_some() && live.bluetooth, Live::Pods),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, l)| l);
        first.chain(ours).collect()
    }

    fn arranged(&self, live: &crate::settings::Live, recording: Option<u64>) -> (Option<Live>, Option<Live>) {
        let moment = self.moment.as_ref().is_some_and(|m| m.1 > Instant::now());
        arrange(moment, &self.lasting(live, recording), self.front)
    }

    fn art_colour(&self) -> Option<u32> {
        let art = self.showing_playing()?.art.as_ref()?;
        self.colour.as_ref().filter(|(of, _)| of == art).and_then(|(_, c)| *c)
    }
}

struct Now {
    face: Face,
    beside: Option<(Live, Face)>,
    first: Option<Live>,
    colour: Option<u32>,
}

fn recording(cx: &App) -> Option<u64> {
    let seconds = cx.global::<crate::capture::Shared>().0.read(cx).recording.as_ref().map(|r| r.seconds());
    #[cfg(debug_assertions)]
    let seconds = seconds.or_else(look::recording);
    seconds
}

fn now(cx: &App) -> Option<Now> {
    let entity = shared(cx)?;
    let live = live(cx);
    let recording = recording(cx);
    let island = entity.read(cx);
    let (first, second) = island.arranged(&live, recording);
    let face = first.map_or(Face::Clock, |k| island.face_of(k, recording));
    let beside = second.map(|k| (k, island.face_of(k, recording)));
    Some(Now { face, beside, first, colour: island.art_colour() })
}

/// If media is the only one, skips track instead.
fn swipe(on: bool, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    let live = live(cx);
    let recording = recording(cx);
    let (lasting, first) = {
        let i = island.read(cx);
        let lasting = i.lasting(&live, recording);
        (lasting.clone(), i.arranged(&live, recording).0)
    };
    if lasting.len() > 1 {
        let at = first.and_then(|f| lasting.iter().position(|l| *l == f)).unwrap_or(0);
        let next = if on { (at + 1) % lasting.len() } else { (at + lasting.len() - 1) % lasting.len() };
        island.update(cx, |i, cx| {
            i.front = Some(lasting[next]);
            cx.notify();
        });
    } else if lasting.first() == Some(&Live::Playing) {
        player(if on { "next" } else { "previous" });
    }
}

/// Runs pw-dump, so call it off the UI thread.
pub fn output_name() -> Option<String> {
    crate::sound::default_output_name()
}

pub fn join(link: &str) {
    crate::bounded::go(std::process::Command::new("xdg-open").arg(link).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()));
}

fn player(what: &str) {
    crate::bounded::go(std::process::Command::new("playerctl").arg(what));
}

/// Logical pixels.
pub fn room(cx: &App) -> f32 {
    geometry(cx).room.get()
}

pub fn open_compact(display: &dyn gpui::PlatformDisplay, cx: &mut App) -> Option<gpui::WindowHandle<Compact>> {
    compact::open(display, cx)
}

/// Toggles closed if that tab is already open.
pub fn expand(tab: Option<Tab>, display: Option<gpui::DisplayId>, cx: &mut App) {
    let tab = tab.unwrap_or_else(|| match now(cx).and_then(|n| n.first) {
        Some(Live::Timer) => Tab::Timer,
        Some(Live::Soon) => Tab::Calendar,
        Some(Live::Playing) => Tab::Media,
        _ if shared(cx).is_some_and(|i| i.read(cx).showing_playing().is_some()) => Tab::Media,
        _ => Tab::Calendar,
    });
    card::open(tab, display, cx);
}

fn shown_open(now: &Now, width: i32, tab: Tab) -> String {
    format!("face={} second={} width={width} card={}", now.face.word(), now.beside.as_ref().map_or("none", |(_, f)| f.word()), tab.word())
}

/// `$XDG_RUNTIME_DIR/nami-desktop-island` for tests/vm-quick.sh; writes only on change.
fn note_shown(said: String) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let Ok(mut last) = LAST.lock() else { return };
    if *last == said {
        return;
    }
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-island"), format!("{said}\n"));
    *last = said;
}

#[derive(Clone)]
pub struct Clock {
    pub time: String,
    pub date: Option<String>,
    pub weather: Option<(&'static str, String)>,
}

fn clock(cx: &App) -> Clock {
    let shown = cx.global::<crate::settings::Now>().0.read(cx).bar.date;
    let state = cx.global::<crate::state::Shared>().0.read(cx);
    let symbol = if cx.global::<crate::settings::Now>().0.read(cx).weather_fahrenheit { "°F" } else { "°C" };
    let weather = cx.global::<crate::extras::Shared>().0.read(cx).weather.as_ref().map(|w| (crate::extras::weather_icon(w.code), format!("{}{symbol}", w.now)));
    Clock { time: state.time.clone(), date: shown.then(|| state.date.clone()), weather }
}

fn menu(at: gpui::Point<Pixels>, window: &mut Window, cx: &mut App) {
    use crate::menu::Entry;
    let line = |label: &str, id: i32| Entry { label: label.to_string(), enabled: true, separator: false, ticked: false, children: Vec::new(), keys: None, id };
    let live = live(cx);
    let running = shared(cx).is_some_and(|i| i.read(cx).timer.is_some());
    let mut list = Vec::new();
    if live.on && live.timer {
        if running {
            list.push(if timer_paused(cx) { line("Resume Timer", 5) } else { line("Pause Timer", 4) });
            list.push(line("Add 1 Minute", 2));
            list.push(line("Stop Timer", 1));
        } else {
            let minutes = [(1, "Timer for 1 Minute"), (3, "Timer for 3 Minutes"), (5, "Timer for 5 Minutes"), (10, "Timer for 10 Minutes"), (25, "Timer for 25 Minutes")];
            list.push(Entry { children: minutes.iter().map(|(m, label)| line(label, 100 + m)).collect(), ..line("Timer", 0) });
        }
        list.push(Entry { separator: true, ..line("", 0) });
    }
    list.push(line("Live Updates Settings…", 3));
    let anchor = crate::bar::beside(at.x, compact::top());
    crate::menu::open(window.window_handle(), anchor, crate::bar::side(), list, Rc::new(|id, cx: &mut App| match id {
        1 => stop_timer(cx),
        2 => more_time(60, cx),
        3 => crate::niri::open_settings("menu-bar"),
        4 => pause_timer(true, cx),
        5 => pause_timer(false, cx),
        n if n > 100 => start_timer((n - 100) as u64 * 60, cx),
        _ => {}
    }), cx);
}

fn pressed(kind: Option<Live>, x: f32, display: Option<gpui::DisplayId>, cx: &mut App) {
    let Some(island) = shared(cx) else { return };
    match kind {
        // (The clock's: a calendar in place of namiOS's is what it opens.)
        None if crate::component_screen::drawn_by(|s| s.calendar, cx).is_some() => crate::calendar::toggle(cx, true),
        None => expand(None, display, cx),
        Some(Live::Recording) => crate::capture::stop(cx),
        Some(Live::Component(run)) => if !components::pressed(run, None, cx) {
            expand(None, display, cx);
        },
        Some(Live::Timer) => expand(Some(Tab::Timer), display, cx),
        Some(Live::Soon) => expand(Some(Tab::Calendar), display, cx),
        Some(Live::Playing) => expand(Some(Tab::Media), display, cx),
        Some(Live::Pods) => crate::airpods::show_card(cx),
        Some(Live::Setup) => {
            let state = island.read(cx).setup.as_ref().map(|s| s.state.clone()).unwrap_or_default();
            match state.as_str() {
                // namios-greeter's polkit rule lets an admin start the service.
                "failed" => {
                    island.update(cx, |i, cx| {
                        if let Some(s) = i.setup.as_mut() {
                            (s.state, s.detail) = ("working".into(), String::new());
                        }
                        cx.notify();
                    });
                    crate::bounded::go(std::process::Command::new("systemctl").args(["start", "--no-block", "nami-seed.service"]));
                }
                "waiting" => crate::controls::toggle(cx, true),
                _ => {}
            }
        }
        Some(Live::Moment) => {
            let face = island.read(cx).moment.as_ref().map(|m| m.0.clone());
            island.update(cx, |i, cx| {
                i.moment = None;
                cx.notify();
            });
            match face {
                Some(Face::Level(l)) if l.kind == crate::osd::Kind::Sound => crate::controls::menu(crate::controls::Menu::Sound, Some(x), true, cx),
                Some(Face::Level(_)) => crate::controls::toggle(cx, true),
                Some(Face::Charging { .. }) => crate::controls::menu(crate::controls::Menu::Battery, Some(x), true, cx),
                Some(Face::Focus { .. }) => crate::controls::menu(crate::controls::Menu::Focus, Some(x), true, cx),
                Some(Face::Note { .. }) => crate::notifications::toggle_list(cx, true),
                Some(Face::Bluetooth { .. }) => crate::controls::toggle(cx, true),
                Some(Face::AirPods { .. }) => crate::airpods::show_card(cx),
                Some(Face::Kept { .. }) => expand(Some(Tab::Shelf), display, cx),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moment_first_then_recording_timer_soon_playing() {
        use Live::*;
        assert_eq!(arrange(false, &[], None), (None, None));
        assert_eq!(arrange(false, &[Playing], None), (Some(Playing), None));
        assert_eq!(arrange(true, &[Playing], None), (Some(Moment), Some(Playing)));
        assert_eq!(arrange(false, &[Recording, Playing], None), (Some(Recording), Some(Playing)));
        assert_eq!(arrange(false, &[Recording, Timer, Playing], None), (Some(Recording), Some(Timer)));
        assert_eq!(arrange(true, &[Recording, Timer, Playing], None), (Some(Moment), Some(Recording)));
        assert_eq!(arrange(false, &[Timer, Soon, Playing], None), (Some(Timer), Some(Soon)));
        assert_eq!(arrange(false, &[Timer, Playing], Some(Playing)), (Some(Playing), Some(Timer)));
        assert_eq!(arrange(true, &[Timer, Playing], Some(Playing)), (Some(Moment), Some(Playing)));
        assert_eq!(arrange(false, &[Timer, Playing], Some(Recording)), (Some(Timer), Some(Playing)));
    }

    #[test]
    fn a_paused_timer_keeps_what_was_left() {
        let going = Timer { ends: Instant::now() + Duration::from_secs(90), length: 120, paused: None };
        assert!((89..=90).contains(&going.left().as_secs()));
        let paused = Timer { ends: Instant::now(), length: 120, paused: Some(Duration::from_secs(42)) };
        assert_eq!(paused.left(), Duration::from_secs(42));
    }

    #[test]
    fn timers_as_people_type_them() {
        assert_eq!(timer_of("timer 5 min"), Some(300));
        assert_eq!(timer_of("Timer 5m"), Some(300));
        assert_eq!(timer_of("timer 5"), Some(300));
        assert_eq!(timer_of("5 minutes timer"), Some(300));
        assert_eq!(timer_of("timer 90 s"), Some(90));
        assert_eq!(timer_of("timer 1:30"), Some(90));
        assert_eq!(timer_of("timer for 1 hour"), Some(3600));
        assert_eq!(timer_of("timer 2.5 min"), Some(150));
        assert_eq!(timer_of("timer"), None);
        assert_eq!(timer_of("timer 0"), None);
        assert_eq!(timer_of("sleep timer"), None);
        assert_eq!(timer_of("timer 5 apples"), None);
        assert_eq!(timer_of("timer 1:75"), None);
    }

    #[test]
    fn times_said() {
        assert_eq!(clock_of(65), "1:05");
        assert_eq!(clock_of(3723), "1:02:03");
        assert_eq!(length_said(300), "5 minutes");
        assert_eq!(length_said(60), "1 minute");
        assert_eq!(length_said(90), "90 seconds");
        assert_eq!(length_said(5400), "1 hour 30 minutes");
        assert_eq!(faces::short_left(61), "2m");
        assert_eq!(faces::short_left(45), "45s");
    }

    #[test]
    fn playerctl_lines() {
        let p = playing_of("Playing\tA Tone\tThe Testers\tmpv\t\t125000000").unwrap();
        assert_eq!((p.title.as_str(), p.artist.as_str(), p.app.as_str(), p.going, p.length), ("A Tone", "The Testers", "Mpv", true, Some(125.)));
        assert!(!playing_of("Paused\tA Tone\t\tfirefox.instance_1\t\t").unwrap().going);
        assert_eq!(playing_of("Paused\tA Tone\t\tfirefox.instance_1\t\t").unwrap().app, "Firefox");
        assert!(playing_of("").is_none());
        assert!(playing_of("Stopped\tA Tone\t\t\t\t").is_none());
        assert!(playing_of("Playing\t\t\t\t\t").is_none());
    }

    fn event(starts: i64, ends: i64, all_day: bool) -> Event {
        Event { starts, ends, all_day, when: String::new(), day: String::new(), what: format!("at {starts}"), colour: None, place: String::new(), link: None }
    }

    #[test]
    fn calendar_five_minutes_before_and_a_minute_after() {
        let events = [event(1000, 1000, true), event(1200, 1200, false), event(5000, 5000, false)];
        assert_eq!(soon_of(&events, 1000).map(|(e, m)| (e.starts, m)), Some((1200, 4)));
        assert!(soon_of(&events, 899).is_none());
        assert_eq!(soon_of(&events, 900).map(|(_, m)| m), Some(5));
        assert_eq!(soon_of(&events, 1200).map(|(_, m)| m), Some(0));
        assert_eq!(soon_of(&events, 1250).map(|(_, m)| m), Some(0));
        assert!(soon_of(&events, 1300).is_none());
        assert!(soon_of(&events, 600).is_none());
        assert!(soon_of(&[event(1000, 87400, true)], 900).is_none());
    }

    #[test]
    fn calendar_now_for_five_minutes_or_until_it_ends() {
        let meeting = [event(1200, 1200 + 3600, false)];
        assert_eq!(soon_of(&meeting, 1200 + 4 * 60).map(|(_, m)| m), Some(0));
        assert!(soon_of(&meeting, 1200 + 5 * 60).is_none());
        let short = [event(1200, 1320, false)];
        assert_eq!(soon_of(&short, 1300).map(|(_, m)| m), Some(0));
        assert!(soon_of(&short, 1320).is_none());
        let both = [event(1200, 4800, false), event(1500, 4800, false)];
        assert_eq!(soon_of(&both, 1400).map(|(e, _)| e.starts), Some(1200));
        assert_eq!(soon_of(&both, 1501).map(|(e, m)| (e.starts, m)), Some((1500, 0)));
    }
}
