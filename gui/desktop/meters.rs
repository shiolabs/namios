//! Panels opened from the bar's processor and memory meters: graph, details and top
//! processes. History comes from the bar's samples (`remember`); everything else is read
//! every second only while a panel is open.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, SharedString, Window, WindowHandle, div, rgb, rgba};

use crate::icons::glyph;
use crate::look::{Press, Stop, color, module, px, text};
use crate::tip::Tip;
use crate::{monitor, niri, surface};
use crate::surface::well;

const WIDTH: f32 = 320.;
const MARGIN: f32 = 8.;
const PADDING: f32 = surface::MODULES_IN;
const GAP: f32 = 10.;
/// So list text lines up with titles.
const LIST_INSET: f32 = 4.;
const SECONDS: usize = 60;
const TOP: usize = 5;
/// Fixed so the list doesn't shift as entries change.
const ROW: f32 = 34.;
const GRAPH: f32 = 56.;
/// At most.
const QUITTING: Duration = Duration::from_secs(5);
/// The settings file may not be updated yet.
const PICKED_HERE: Duration = Duration::from_secs(3);

/// Never offered for quitting.
const ESSENTIAL: &[&str] = &["niri", "systemd", "dbus-daemon", "dbus-broker", "dbus-broker-launch", "pipewire", "pipewire-pulse", "wireplumber", "Xwayland", "xwayland-satellite", "nami-desktop", "gnome-keyring-daemon", "xdg-desktop-portal", "polkit-agent-helper-1"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Meter {
    Processor,
    Memory,
}

struct History {
    processor: VecDeque<f32>,
    memory: VecDeque<f32>,
}

static HISTORY: Mutex<History> = Mutex::new(History { processor: VecDeque::new(), memory: VecDeque::new() });

/// Always, so a panel opens with the last minute already filled in.
pub fn remember(processor: u32, memory: u32) {
    if let Ok(mut history) = HISTORY.lock() {
        push(&mut history.processor, processor as f32);
        push(&mut history.memory, memory as f32);
    }
}

/// Both, as JSON lists.
pub fn remembered() -> (String, String) {
    let list = |h: &VecDeque<f32>| serde_json::json!(h.iter().map(|v| v.round() as u32).collect::<Vec<_>>()).to_string();
    HISTORY.lock().map(|h| (list(&h.processor), list(&h.memory))).unwrap_or_else(|_| ("[]".into(), "[]".into()))
}

fn push(history: &mut VecDeque<f32>, value: f32) {
    while history.len() >= SECONDS {
        history.pop_front();
    }
    history.push_back(value);
}

fn last_minute(which: Meter) -> Vec<f32> {
    HISTORY.lock().map(|h| (if which == Meter::Processor { &h.processor } else { &h.memory }).iter().copied().collect()).unwrap_or_default()
}

fn read_file(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Aggregate first, then each core. iowait counts as idle; guest time is already in user.
fn processor_counters(stat: &str) -> Vec<(u64, u64)> {
    stat.lines()
        .filter(|l| l.starts_with("cpu"))
        .map(|l| {
            let f: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
            (f.iter().take(8).sum(), f.get(3).copied().unwrap_or(0) + f.get(4).copied().unwrap_or(0))
        })
        .collect()
}

fn busy(now: (u64, u64), then: (u64, u64)) -> f32 {
    let (all, idle) = (now.0.saturating_sub(then.0), now.1.saturating_sub(then.1));
    if all == 0 { 0. } else { all.saturating_sub(idle) as f32 * 100. / all as f32 }
}

/// In bytes.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Memory {
    total: u64,
    available: u64,
    free: u64,
    swap_total: u64,
    swap_free: u64,
}

impl Memory {
    fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
    fn cached(&self) -> u64 {
        self.available.saturating_sub(self.free)
    }
    fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

fn memory_of(meminfo: &str) -> Memory {
    let kb = |key: &str| meminfo.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024;
    // Kernels without MemAvailable.
    let available = if meminfo.contains("MemAvailable:") { kb("MemAvailable") } else { kb("MemFree") + kb("Cached") };
    Memory { total: kb("MemTotal"), available, free: kb("MemFree"), swap_total: kb("SwapTotal"), swap_free: kb("SwapFree") }
}

fn compressed(swaps: &str) -> bool {
    let devices: Vec<&str> = swaps.lines().skip(1).filter_map(|l| l.split_whitespace().next()).collect();
    !devices.is_empty() && devices.iter().all(|d| d.starts_with("/dev/zram"))
}

/// avg10 from /proc/pressure/memory.
fn stalled(pressure: &str) -> Option<(f32, f32)> {
    let avg10 = |kind: &str| pressure.lines().find(|l| l.starts_with(kind))?.split_whitespace().find_map(|f| f.strip_prefix("avg10="))?.parse::<f32>().ok();
    Some((avg10("some")?, avg10("full").unwrap_or(0.)))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pressure {
    Plenty,
    Filling,
    Full,
    Swapping,
}

impl Pressure {
    fn word(self) -> &'static str {
        match self {
            Pressure::Plenty => "Plenty free",
            Pressure::Filling => "Filling up",
            Pressure::Full => "Full",
            Pressure::Swapping => "Full, using swap",
        }
    }

    fn colour(self) -> u32 {
        match self {
            Pressure::Plenty => color::good(),
            Pressure::Filling => color::accent(),
            Pressure::Full | Pressure::Swapping => color::bad(),
        }
    }
}

/// By available memory and PSI stalls, not "used": cache is reclaimable. Swap counts only while stalling.
fn pressure(m: &Memory, stalled: Option<(f32, f32)>) -> Pressure {
    let left = if m.total == 0 { 1. } else { m.available as f32 / m.total as f32 };
    let (some, full) = stalled.unwrap_or((0., 0.));
    let waiting = full >= 1. || some >= 10.;
    if (waiting || left < 0.05) && m.swap_used() > 0 && (waiting || some >= 1.) {
        Pressure::Swapping
    } else if waiting || left < 0.05 {
        Pressure::Full
    } else if left < 0.2 || some >= 1. {
        Pressure::Filling
    } else {
        Pressure::Plenty
    }
}

/// comm is between the first `(` and the last `)`: it may contain both.
fn of_stat(stat: &str) -> Option<(String, i32, u64, u64)> {
    let (open, close) = (stat.find('(')?, stat.rfind(')')?);
    let f: Vec<&str> = stat.get(close + 1..)?.split_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok());
    Some((stat.get(open + 1..close)?.to_string(), f.get(1)?.parse().ok()?, n(11)? + n(12)?, n(21)?))
}

/// `ticks` is one core's ticks in the interval. 0 on pid reuse.
fn share(now: u64, then: Option<u64>, ticks: f64, cores: usize) -> f32 {
    then.map_or(0., |then| (now.saturating_sub(then) as f64 * 100. / ticks.max(1.) / cores.max(1) as f64) as f32).min(100.)
}

fn ghz_of(cpuinfo: &str) -> Option<f32> {
    let speeds: Vec<f32> = cpuinfo.lines().filter(|l| l.starts_with("cpu MHz")).filter_map(|l| l.split(':').nth(1)?.trim().parse().ok()).collect();
    (!speeds.is_empty()).then(|| speeds.iter().sum::<f32>() / speeds.len() as f32 / 1000.)
}

/// Falls back to cpufreq when cpuinfo has none (ARM).
fn ghz() -> Option<f32> {
    ghz_of(&read_file("/proc/cpuinfo")).or_else(|| {
        let speeds: Vec<f32> = std::fs::read_dir("/sys/devices/system/cpu").into_iter().flatten().flatten().filter_map(|c| std::fs::read_to_string(c.path().join("cpufreq/scaling_cur_freq")).ok()?.trim().parse().ok()).collect();
        (!speeds.is_empty()).then(|| speeds.iter().sum::<f32>() / speeds.len() as f32 / 1e6)
    })
}

#[derive(Clone, Debug, PartialEq)]
struct Process {
    pid: i32,
    parent: i32,
    name: String,
    uid: u32,
    memory: u64,
}

#[derive(Default)]
struct Was {
    cores: Vec<(u64, u64)>,
    ticks: HashMap<i32, u64>,
    at: Option<Instant>,
    names: HashMap<i32, (String, String)>,
}

/// Read off the UI thread.
#[derive(Default)]
struct Reading {
    cores: Vec<f32>,
    ghz: Option<f32>,
    temperature: Option<f32>,
    memory: Memory,
    compressed: bool,
    stalled: Option<(f32, f32)>,
    processes: Vec<Process>,
    shares: HashMap<i32, f32>,
    /// The desktop and its ancestors; never offered for quitting.
    kept: Vec<i32>,
    me: u32,
    timed: bool,
}

fn read(which: Meter, was: &mut Was) -> Reading {
    let mut r = Reading { me: unsafe { libc::getuid() }, ..Default::default() };
    let now = Instant::now();
    let seconds = was.at.map(|at| now.duration_since(at).as_secs_f64().max(0.05));
    was.at = Some(now);
    r.timed = seconds.is_some();
    let counters = processor_counters(&read_file("/proc/stat"));
    let cores = counters.len().saturating_sub(1).max(1);
    if which == Meter::Processor {
        r.cores = counters.iter().enumerate().skip(1).map(|(i, c)| was.cores.get(i).map_or(0., |then| busy(*c, *then))).collect();
        r.ghz = ghz();
        r.temperature = monitor::processor_temperature();
    }
    was.cores = counters;
    r.memory = memory_of(&read_file("/proc/meminfo"));
    if which == Meter::Memory {
        r.compressed = compressed(&read_file("/proc/swaps"));
        r.stalled = stalled(&read_file("/proc/pressure/memory"));
    }
    let tick = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
    let mut ticks = HashMap::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        let Some((comm, parent, used, pages)) = std::fs::read_to_string(entry.path().join("stat")).ok().as_deref().and_then(of_stat) else { continue };
        // Kernel threads have no resident pages.
        if pages == 0 {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        // comm is truncated to 15 chars.
        let name = match was.names.get(&pid) {
            Some((short, name)) if *short == comm => name.clone(),
            _ => {
                let command = if comm.len() >= 15 { std::fs::read_to_string(entry.path().join("cmdline")).unwrap_or_default() } else { String::new() };
                let name = monitor::plain_name(&comm, &command);
                was.names.insert(pid, (comm, name.clone()));
                name
            }
        };
        ticks.insert(pid, used);
        if let Some(seconds) = seconds {
            r.shares.insert(pid, share(used, was.ticks.get(&pid).copied(), tick * seconds, cores));
        }
        r.processes.push(Process { pid, parent, name, uid: std::os::unix::fs::MetadataExt::uid(&meta), memory: pages * page });
    }
    was.names.retain(|pid, _| ticks.contains_key(pid));
    was.ticks = ticks;
    r.kept = lineage(std::process::id() as i32, &r.processes);
    r
}

fn lineage(pid: i32, list: &[Process]) -> Vec<i32> {
    let parents: HashMap<i32, i32> = list.iter().map(|p| (p.pid, p.parent)).collect();
    let mut line = vec![pid];
    let mut at = pid;
    while let Some(&parent) = parents.get(&at) {
        if parent <= 0 || line.contains(&parent) {
            break;
        }
        line.push(parent);
        at = parent;
    }
    line
}

#[derive(Clone, Debug, PartialEq)]
struct Group {
    key: String,
    name: String,
    app: Option<String>,
    icon: Option<PathBuf>,
    pids: Vec<i32>,
    mine: bool,
    kept: bool,
    /// Percent of total CPU.
    processor: f32,
    memory: u64,
}

impl Group {
    fn may_quit(&self) -> bool {
        self.mine && !self.kept
    }
}

fn grouped(list: &[Process], shares: &HashMap<i32, f32>, windows: &HashMap<i32, String>, me: u32, kept: &[i32]) -> Vec<Group> {
    let parents: HashMap<i32, i32> = list.iter().map(|p| (p.pid, p.parent)).collect();
    let app_of = |mut pid: i32| {
        for _ in 0..32 {
            if let Some(app) = windows.get(&pid) {
                return Some(app.clone());
            }
            pid = *parents.get(&pid)?;
        }
        None
    };
    let mut groups: Vec<Group> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for p in list {
        let app = app_of(p.pid);
        let key = match &app {
            Some(app) => format!("app:{app}"),
            None => format!("{}:{}", p.name, p.uid),
        };
        let i = *at.entry(key.clone()).or_insert_with(|| {
            groups.push(Group { key, name: app.clone().unwrap_or_else(|| p.name.clone()), app: app.clone(), icon: None, pids: Vec::new(), mine: true, kept: false, processor: 0., memory: 0 });
            groups.len() - 1
        });
        let g = &mut groups[i];
        g.pids.push(p.pid);
        g.processor += shares.get(&p.pid).copied().unwrap_or(0.);
        g.memory += p.memory;
        g.mine &= p.uid == me;
        g.kept |= kept.contains(&p.pid) || (app.is_none() && ESSENTIAL.contains(&p.name.as_str()));
    }
    groups
}

/// Returns all groups, so the order carries to the next call.
fn ranked(mut groups: Vec<Group>, order: &[(String, String)], by: Meter) -> Vec<Group> {
    let key = |g: &Group| (g.key.clone(), String::new());
    match by {
        Meter::Processor => monitor::settled(&mut groups, order, key, |g| g.processor, |_| 1.),
        Meter::Memory => monitor::settled(&mut groups, order, key, |g| g.memory as f32, |was| (was * 0.05).max(8e6)),
    }
    groups
}

fn percent_said(p: f32) -> String {
    if p < 0.05 {
        "0%".into()
    } else if p < 10. {
        format!("{p:.1}%")
    } else {
        format!("{p:.0}%")
    }
}

/// Binary units labelled GB/MB: RAM sold as 16 GB is 16 GiB.
fn size(bytes: u64) -> String {
    let gb = bytes as f64 / (1u64 << 30) as f64;
    if gb >= 1. { format!("{gb:.1} GB") } else { format!("{:.0} MB", bytes as f64 / (1u64 << 20) as f64) }
}

fn size_whole(bytes: u64) -> String {
    let gb = bytes as f64 / (1u64 << 30) as f64;
    if gb >= 1. { format!("{} GB", gb.round() as u64) } else { size(bytes) }
}

fn clock(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

fn alpha(colour: u32, a: u32) -> gpui::Rgba {
    rgba((colour << 8) | a)
}

pub struct Meters {
    which: Meter,
    grown: surface::Grown,
    focus: FocusHandle,
    from_x: Option<f32>,
    right: f32,
    screen_width: f32,
    now: Reading,
    top: Vec<Group>,
    busy: HashMap<String, f32>,
    order: Vec<(String, String)>,
    asking: Option<(String, bool)>,
    quitting: HashMap<String, Instant>,
    apps: crate::apps::Apps,
    picked: Option<(&'static str, Instant)>,
}

#[derive(Default)]
struct Open(Option<(WindowHandle<Meters>, Meter)>);
impl Global for Open {}

impl surface::Grows for Meters {
    fn grown(&mut self) -> &mut surface::Grown {
        &mut self.grown
    }
}

/// Closes the other meter's panel.
pub fn toggle(which: Meter, x: Option<f32>, arrive: bool, cx: &mut App) {
    let open = cx.default_global::<Open>().0.take();
    if let Some((window, was)) = open {
        let turned = window.update(cx, |this, window, cx| {
            if was != which {
                window.remove_window();
                return false;
            }
            let grown = surface::Grows::grown(this);
            if grown.leaving() {
                grown.come_back(window, cx);
            } else {
                grown.leave(window, cx);
            }
            true
        });
        if matches!(turned, Ok(true)) {
            cx.set_global(Open(Some((window, which))));
            return;
        }
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let screen_width = crate::screen::of(display.as_ref()).0;
    let right = crate::screen::right_under(screen_width, x, WIDTH, MARGIN, crate::look::scale());
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("meters", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_screen(window, cx);
        cx.new(|cx: &mut Context<Meters>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let settings = cx.global::<crate::settings::Now>().0.clone();
            cx.observe(&settings, |_, _, cx| cx.notify()).detach();
            // First sample after 300 ms to get a CPU delta.
            cx.spawn(async move |this, cx| {
                let mut was = Was::default();
                let mut wait = Duration::from_millis(300);
                loop {
                    let (reading, kept) = cx.background_executor().spawn(async move {
                        let reading = read(which, &mut was);
                        (reading, was)
                    }).await;
                    was = kept;
                    if this.update(cx, |this, cx| this.take(reading, cx)).is_err() {
                        return;
                    }
                    cx.background_executor().timer(wait).await;
                    wait = Duration::from_secs(1);
                }
            })
            .detach();
            let mut grown = surface::Grown::new(arrive, cx);
            grown.outside = outside;
            let now = Reading { memory: memory_of(&read_file("/proc/meminfo")), cores: vec![0.; processor_counters(&read_file("/proc/stat")).len().saturating_sub(1)], ..Default::default() };
            Meters { which, grown, focus, from_x: x, right, screen_width, now, top: Vec::new(), busy: HashMap::new(), order: Vec::new(), asking: None, quitting: HashMap::new(), apps: Default::default(), picked: None }
        })
    });
    let opened = opened.ok();
    surface::caught_by(outside, opened, cx);
    cx.set_global(Open(opened.map(|w| (w, which))));
}

impl Meters {
    fn take(&mut self, reading: Reading, cx: &mut Context<Self>) {
        // The desktop's own windows (System Monitor) aren't apps to quit.
        let windows: HashMap<i32, String> = cx.global::<crate::state::Shared>().0.read(cx).windows.iter().filter_map(|w| Some((w.pid?, w.app_id.clone()))).filter(|(pid, _)| !reading.kept.contains(pid)).collect();
        let mut groups = grouped(&reading.processes, &reading.shares, &windows, reading.me, &reading.kept);
        let mut busy = HashMap::new();
        for g in &mut groups {
            g.processor = self.busy.get(&g.key).map_or(g.processor, |was| was + (g.processor - was) * 0.5);
            busy.insert(g.key.clone(), g.processor);
        }
        self.busy = busy;
        let mut groups = ranked(groups, &self.order, self.which);
        self.order = groups.iter().map(|g| (g.key.clone(), String::new())).collect();
        // CPU shares need a previous sample.
        groups.truncate(if self.which == Meter::Processor && !reading.timed { 0 } else { TOP });
        for g in &mut groups {
            if let Some(app) = g.app.as_deref().and_then(|id| self.apps.find(id)) {
                if !app.name.is_empty() {
                    g.name = app.name.clone();
                }
                g.icon = app.icon.clone();
            }
        }
        self.quitting.retain(|key, at| at.elapsed() < QUITTING && groups.iter().any(|g| &g.key == key));
        if self.asking.as_ref().is_some_and(|(key, _)| !groups.iter().any(|g| &g.key == key)) {
            self.asking = None;
        }
        self.top = groups;
        self.now = reading;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.grown.leaving() {
            return;
        }
        match event.keystroke.key.as_str() {
            // Esc auto-repeat would close this right after closing something else.
            "escape" if event.is_held => {}
            "escape" if self.asking.is_some() => self.cancel(window, cx),
            "escape" => self.grown.leave(window, cx),
            "left" => window.focus_prev(cx),
            "right" => window.focus_next(cx),
            _ => {
                surface::along(event, window, cx);
            }
        }
    }

    fn ask(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = Some((key, false));
        crate::look::focus_stop("quit-it", window, cx);
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((key, _)) = self.asking.take() {
            crate::look::focus_stop(gpui::ElementId::Name(format!("row-{key}").into()), window, cx);
        }
        cx.notify();
    }

    /// Only the user's own, non-session processes.
    fn quit(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _)) = self.asking.take() else { return };
        if let Some(g) = self.top.iter().find(|g| g.key == key && g.may_quit()) {
            for pid in &g.pids {
                unsafe { libc::kill(*pid, if force { libc::SIGKILL } else { libc::SIGTERM }) };
            }
            self.quitting.insert(key.clone(), Instant::now());
        }
        crate::look::focus_stop(gpui::ElementId::Name(format!("row-{key}").into()), window, cx);
        cx.notify();
    }

    fn force(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.asking {
            Some((_, true)) => self.quit(true, window, cx),
            Some((_, sure)) => {
                *sure = true;
                crate::look::focus_stop("force-quit", window, cx);
                cx.notify();
            }
            None => {}
        }
    }

    fn limit(&self, cx: &App) -> (&'static str, crate::settings::Power) {
        let power = cx.global::<crate::settings::Now>().0.read(cx).power.clone();
        let when = match self.picked {
            Some((when, at)) if at.elapsed() < PICKED_HERE => when,
            _ => match power.quiet.as_str() {
                "always" => "always",
                "hours" => "hours",
                _ => "off",
            },
        };
        (when, power)
    }

    fn pick_limit(&mut self, when: &'static str, cx: &mut Context<Self>) {
        crate::settings::set(&["namios", "power", "quiet", "when"], serde_json::json!(when));
        self.picked = Some((when, Instant::now()));
        cx.notify();
    }

    fn top_line(title: &'static str, value: String, about: String) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .child(div().h(px(24.)).flex().items_center().justify_between().font_weight(FontWeight::SEMIBOLD).child(title).child(value))
            .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(about)))
    }

    fn graph(&self, what: &str) -> AnyElement {
        let values = last_minute(self.which);
        let (low, high) = values.iter().fold((f32::MAX, 0f32), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let said = if values.is_empty() { format!("{what} over the last minute, no data yet") } else { format!("{what} over the last minute, {low:.0}% to {high:.0}%") };
        div()
            .id("graph")
            .role(gpui::Role::Image)
            .aria_label(said)
            .h(px(GRAPH))
            .w_full()
            .child(monitor::chart(vec![(values, color::fill())], Some(100.), false))
            .into_any_element()
    }

    fn cores(&self) -> AnyElement {
        let cores = &self.now.cores;
        let said = cores.iter().map(|c| format!("{c:.0}%")).collect::<Vec<_>>().join(", ");
        div()
            .id("cores")
            .role(gpui::Role::Image)
            .aria_label(format!("Usage per core, {said}"))
            .h(px(18.))
            .flex()
            .items_end()
            .gap(px(if cores.len() > 24 { 1. } else { 2. }))
            .children(cores.iter().enumerate().map(|(i, c)| {
                div().flex_1().h_full().flex().flex_col().justify_end().rounded(crate::look::round(2.)).bg(well(0x14)).overflow_hidden().child(crate::motion::fill_up(gpui::ElementId::NamedInteger("core".into(), i as u64), c / 100., div().w_full().bg(rgb(color::fill()))))
            }))
            .into_any_element()
    }

    fn heading(title: &str, right: Option<String>) -> gpui::Div {
        surface::section(title.to_string()).h(px(24.)).when_some(right, |d, r| d.child(r))
    }

    fn list(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let rows: Vec<AnyElement> = self.top.clone().into_iter().map(|g| self.row(g, cx)).collect();
        // Fixed height so nothing below moves.
        let list = div().flex().flex_col().h(px(ROW * TOP as f32));
        if rows.is_empty() {
            list.items_center().justify_center().text_color(rgb(color::muted())).child(crate::motion::looking("meters-looking", "Loading…"))
        } else {
            list.children(rows)
        }
    }

    fn row(&mut self, g: Group, cx: &mut Context<Self>) -> AnyElement {
        let value = match self.which {
            Meter::Processor => percent_said(g.processor),
            Meter::Memory => size(g.memory),
        };
        let icon: AnyElement = match &g.icon {
            Some(path) => gpui::img(crate::pictures::sharp(path, 20.)).size(px(20.)).flex_none().into_any_element(),
            None => div().size(px(20.)).flex_none().flex().items_center().justify_center().rounded(crate::look::round(5.)).bg(well(0x14)).text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).child(g.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()).into_any_element(),
        };
        let line = || div().h(px(ROW)).flex().flex_none().items_center().gap(px(10.)).px(px(10.)).rounded(crate::look::round(crate::look::shape::ROW));
        let asking = self.asking.as_ref().filter(|(key, _)| *key == g.key).map(|(_, sure)| *sure);
        if let Some(sure) = asking {
            let said = if sure { format!("Force quit {}?", g.name) } else { format!("Quit {}?", g.name) };
            return line()
                .bg(well(0x0b))
                .pr(px(3.))
                .gap(px(6.))
                .child(icon)
                .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(crate::tip::cut(said)))
                .child(
                    surface::small_button("force-quit", "Force Quit", cx)
                        .px(px(8.))
                        .text_size(px(text::META))
                        .font_weight(FontWeight::MEDIUM)
                        .when(sure, |d| d.bg(rgb(color::bad())).text_color(rgb(color::on_bad())).hover(|s| s.opacity(0.85)).active(|s| s.opacity(0.7)))
                        .when(!sure, |d| d.text_color(rgb(color::muted())).hover(|s| s.bg(well(0x14)).text_color(rgb(color::text()))))
                        .tip(if sure { "Unsaved changes will be lost." } else { "Quit immediately, even if it's not responding." })
                        .on_click(cx.listener(|this, _, window, cx| this.force(window, cx)))
                        .child("Force Quit"),
                )
                .when(!sure, |d| {
                    d.child(
                        surface::small_button("quit-it", format!("Quit {}", g.name), cx)
                            .px(px(10.))
                            .text_size(px(text::META))
                            .font_weight(FontWeight::MEDIUM)
                            .bg(rgb(color::default_fill()))
                            .text_color(rgb(color::on_default()))
                            .hover(|s| s.opacity(0.85))
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(|this, _, window, cx| this.quit(false, window, cx)))
                            .child("Quit"),
                    )
                })
                .child(surface::icon_button("dont-quit", "close", "Cancel", cx).on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))))
                .into_any_element();
        }
        let quitting = self.quitting.contains_key(&g.key);
        let what = match self.which {
            Meter::Processor => format!("{}, using {value} of the processor", g.name),
            Meter::Memory => format!("{}, using {value} of memory", g.name),
        };
        let row = line()
            .id(gpui::ElementId::Name(format!("row-{}", g.key).into()))
            .group("meter-row")
            .child(icon)
            .child(div().flex_1().min_w_0().when(quitting, |d| d.text_color(rgb(color::muted()))).child(crate::tip::cut(if quitting { format!("Quitting {}…", g.name) } else { g.name.clone() })))
            .child(div().flex_none().text_color(rgb(color::muted())).child(value));
        if !g.may_quit() || quitting {
            return row.role(gpui::Role::ListItem).aria_label(what).into_any_element();
        }
        let key = g.key.clone();
        row.cursor_pointer()
            .press_row()
            .hover(|s| s.bg(color::row_hover()))
            .role(gpui::Role::Button)
            .aria_label(what)
            .aria_description(format!("Click to quit {}", g.name))
            .stop(cx)
            .tip(format!("Quit {}…", g.name))
            .on_click(cx.listener(move |this, _, window, cx| this.ask(key.clone(), window, cx)))
            .child(div().flex_none().opacity(0.).group_hover("meter-row", |s| s.opacity(1.)).child(glyph("close", 14., color::muted())))
            .into_any_element()
    }

    fn limits(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let (when, power) = self.limit(cx);
        let limited = crate::running::quiet_percent(&crate::settings::Power { quiet: when.to_string(), ..power.clone() }, crate::running::minute_of_day()) < 100;
        let now = if limited { format!("Now limited to {}%", power.quiet_percent) } else { "Now at full speed".to_string() };
        let choices = [
            ("off", "Full speed".to_string()),
            ("always", format!("Limited to {}%", power.quiet_percent)),
            ("hours", format!("Limited {}–{}", clock(power.quiet_from), clock(power.quiet_until))),
        ];
        let rows = choices.into_iter().enumerate().map(|(i, (value, label))| {
            let on = value == when;
            surface::list_row(("limit", i))
                .h(px(30.))
                .role(gpui::Role::RadioButton)
                .aria_label(format!("Processor: {label}"))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .stop(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.pick_limit(value, cx)))
                .child(div().flex_1().min_w_0().when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(crate::tip::cut(label)))
                .when(on, |d| d.child(glyph("check", 14., color::text())))
        });
        module().p(px(LIST_INSET)).gap(px(2.)).child(Self::heading("Limit", Some(now))).children(rows)
    }

    fn foot(&self, cx: &mut Context<Self>) -> gpui::Div {
        let line = |id: &'static str, label: &'static str, keys: Option<String>| surface::foot_row(id, label, keys, cx);
        surface::foot()
            .child(line("open-monitor", "Open System Monitor", crate::app_menu::key_for_desktop("processes")).on_click(|_, window, cx| {
                window.remove_window();
                monitor::open(cx);
            }))
            .when(self.which == Meter::Processor, |d| {
                d.child(line("to-settings", "Power Settings…", None).on_click(|_, window, _| {
                    window.remove_window();
                    niri::open_settings("power");
                }))
            })
    }

    fn processor(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let busy = cx.global::<crate::state::Shared>().0.read(cx).processor;
        let now = &self.now;
        let mut about = Vec::new();
        if !now.cores.is_empty() {
            about.push(format!("{} cores", now.cores.len()));
        }
        if let Some(ghz) = now.ghz {
            about.push(format!("{ghz:.1} GHz"));
        }
        if let Some(t) = now.temperature {
            about.push(format!("{t:.0} °C"));
        }
        let graph = module().gap(px(8.)).child(Self::top_line("Processor", format!("{busy}%"), about.join(" · "))).child(self.graph("Processor")).child(self.cores());
        let heading = Self::heading("Top Apps", None);
        let list = self.list(cx);
        let limits = self.limits(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(graph)
            .child(limits)
            .child(module().p(px(LIST_INSET)).gap(px(2.)).child(heading).child(list))
            .child(surface::words_ground(self.foot(cx)))
    }

    fn memory(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let m = self.now.memory;
        let known = m.total > 0;
        let feel = pressure(&m, self.now.stalled);
        let part = |n: u64| if known { (n as f32 / m.total as f32).clamp(0., 1.) } else { 0. };
        let (used, cached) = (part(m.used()), part(m.cached()));
        let bar = div()
            .id("memory-bar")
            .role(gpui::Role::Meter)
            .aria_label(format!("Memory: {} of {} in use", size(m.used()), size_whole(m.total)))
            .aria_numeric_value(f64::from((used * 100.).round()))
            .h(px(8.))
            .w_full()
            .flex()
            .rounded_full()
            .overflow_hidden()
            .bg(well(0x14))
            .child(crate::motion::fill("memory-used", used, div().h_full().bg(rgb(color::fill()))))
            .child(crate::motion::fill("memory-cached", cached, div().h_full().bg(alpha(color::fill(), 0x59))));
        let dot = |colour: gpui::Rgba, label: String| div().flex().items_center().gap(px(6.)).child(div().size(px(7.)).rounded_full().bg(colour)).child(label);
        let legend = div()
            .flex()
            .gap(px(12.))
            .text_size(px(text::META))
            .text_color(rgb(color::muted()))
            .child(dot(rgb(color::fill()), format!("Used {}", size(m.used()))))
            .child(dot(alpha(color::fill(), 0x59), format!("Cached {}", size(m.cached()))))
            .child(dot(well(0x14), format!("Free {}", size(m.free))));
        let swap = if m.swap_total == 0 {
            "None".to_string()
        } else {
            let of = format!("{} of {}", size(m.swap_used()), size(m.swap_total));
            if self.now.compressed { format!("{of}, compressed in memory") } else { of }
        };
        let heading = Self::heading("Top Apps", None);
        let list = self.list(cx);
        let about = div().flex().items_center().gap(px(6.)).child(div().size(px(7.)).rounded_full().bg(rgb(feel.colour()))).child(feel.word());
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(
                module()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().h(px(24.)).flex().items_center().justify_between().font_weight(FontWeight::SEMIBOLD).child("Memory").when(known, |d| d.child(format!("{} of {}", size(m.used()), size_whole(m.total)))))
                            .child(div().id("pressure").role(gpui::Role::Label).aria_label(format!("Memory: {}", feel.word())).text_size(px(text::META)).text_color(rgb(color::muted())).child(about)),
                    )
                    .child(div().flex().flex_col().gap(px(6.)).child(bar).child(legend))
                    .child(self.graph("Memory"))
                    .child(div().flex().items_center().justify_between().text_size(px(text::META)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child("Swap")).child(div().text_color(rgb(color::muted())).child(crate::tip::cut(swap)))),
            )
            .child(module().p(px(LIST_INSET)).gap(px(2.)).child(heading).child(list))
            .child(surface::words_ground(self.foot(cx)))
    }
}

impl Render for Meters {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.screen_width = f32::from(window.viewport_size().width);
        let body = match self.which {
            Meter::Processor => self.processor(cx),
            Meter::Memory => self.memory(cx),
        };
        let scale = crate::look::scale();
        self.right = crate::screen::right_under(self.screen_width, self.from_x, WIDTH, MARGIN, scale);
        let from = surface::grows_from(self.from_x, self.screen_width, self.right, WIDTH, 0.5);
        let name = if self.which == Meter::Processor { "Processor" } else { "Memory" };
        let panel = self.grown.panel(surface::module_panel("meters", cx).role(gpui::Role::Dialog).aria_label(name), div().p(px(PADDING)).child(body), WIDTH, from, 1., crate::look::Depth::Panel, window);
        div()
            .size_full()
            .flex()
            .justify_end()
            .map(|d| surface::by_the_bar(d, MARGIN))
            .pr(px(self.right))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child(panel)
    }
}

pub fn said(which: Meter, percent: u32) -> SharedString {
    match which {
        Meter::Processor => format!("Processor, {percent}% busy"),
        Meter::Memory => format!("Memory, {percent}% in use"),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT: &str = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 60 0 20 400 20 0 0 0 0 0\ncpu1 40 0 30 400 30 0 0 0 0 0\nintr 12345\nctxt 999\n";
    const STAT_LATER: &str = "cpu  200 0 100 850 50 0 0 0 0 0\ncpu0 160 0 20 400 20 0 0 0 0 0\ncpu1 40 0 80 450 30 0 0 0 0 0\n";

    #[test]
    fn the_processor_as_proc_stat_has_it() {
        let then = processor_counters(STAT);
        assert_eq!(then.len(), 3, "the whole, then each core");
        assert_eq!(then[0], (1000, 850));
        let now = processor_counters(STAT_LATER);
        assert!((busy(now[0], then[0]) - 75.).abs() < 0.01);
        assert!((busy(now[1], then[1]) - 100.).abs() < 0.01);
        assert!((busy(now[2], then[2]) - 50.).abs() < 0.01);
        assert_eq!(busy(now[0], now[0]), 0.);
    }

    #[test]
    fn a_guests_time_isnt_counted_twice() {
        let [whole] = processor_counters("cpu  10 0 0 80 10 0 0 0 40 40\n")[..] else { panic!() };
        assert_eq!(whole, (100, 90));
    }

    const MEMINFO: &str = "MemTotal:       16303868 kB\nMemFree:         2097152 kB\nMemAvailable:    6291456 kB\nBuffers:          123456 kB\nCached:          4000000 kB\nSwapTotal:       8388608 kB\nSwapFree:        7340032 kB\n";

    #[test]
    fn the_memory_as_proc_meminfo_has_it() {
        let m = memory_of(MEMINFO);
        assert_eq!(m.total, 16303868 * 1024);
        assert_eq!(m.used(), (16303868 - 6291456) * 1024);
        assert_eq!(m.cached(), (6291456 - 2097152) * 1024);
        assert_eq!(m.swap_used(), 1024 * 1024 * 1024);
        assert_eq!(size(m.swap_used()), "1.0 GB");
        assert_eq!(size_whole(m.total), "16 GB");
        assert_eq!(memory_of(""), Memory::default());
    }

    #[test]
    fn swap_compressed_in_memory() {
        assert!(compressed("Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/zram0                              partition\t8388604\t\t0\t\t100\n"));
        assert!(!compressed("Filename Type Size Used Priority\n/swapfile file 8388604 0 -2\n/dev/zram0 partition 8388604 0 100\n"));
        assert!(!compressed("Filename Type Size Used Priority\n"));
    }

    #[test]
    fn waiting_for_memory() {
        let psi = "some avg10=12.50 avg60=3.00 avg300=1.00 total=123\nfull avg10=0.40 avg60=0.10 avg300=0.00 total=45\n";
        assert_eq!(stalled(psi), Some((12.5, 0.4)));
        assert_eq!(stalled(""), None);
    }

    fn memory(total_gb: u64, available_gb: u64, swap_used_gb: u64) -> Memory {
        let gb = 1u64 << 30;
        Memory { total: total_gb * gb, available: available_gb * gb, free: available_gb * gb / 2, swap_total: 8 * gb, swap_free: (8 - swap_used_gb) * gb }
    }

    #[test]
    fn how_full_in_plain_words() {
        assert_eq!(pressure(&memory(16, 10, 0), Some((0., 0.))).word(), "Plenty free");
        assert_eq!(pressure(&memory(16, 2, 0), None).word(), "Filling up");
        assert_eq!(pressure(&memory(16, 10, 0), Some((2., 0.))).word(), "Filling up");
        assert_eq!(pressure(&memory(100, 4, 0), None).word(), "Full");
        assert_eq!(pressure(&memory(16, 1, 2), Some((25., 3.))).word(), "Full, using swap");
        assert_eq!(pressure(&memory(16, 10, 2), Some((0., 0.))).word(), "Plenty free");
        assert_eq!(pressure(&Memory::default(), None), Pressure::Plenty);
    }

    #[test]
    fn a_process_as_its_stat_has_it() {
        let stat = "4242 (Web Content) R) S 4200 4242 4242 0 -1 4194560 100 0 0 0 1500 250 0 0 20 0 30 0 12345 2000000000 51200 18446744073709551615";
        assert_eq!(of_stat(stat), Some(("Web Content) R".to_string(), 4200, 1750, 51200)));
        assert_eq!(of_stat("4242 (cut short"), None);
        assert_eq!(of_stat(""), None);
    }

    #[test]
    fn a_processes_share_between_looks() {
        // 100 ticks/s over 1 s on 4 cores: 200 ticks is 50%.
        assert!((share(1200, Some(1000), 100., 4) - 50.).abs() < 0.01);
        assert_eq!(share(1200, None, 100., 4), 0.);
        assert_eq!(share(10, Some(1000), 100., 4), 0.);
        assert_eq!(percent_said(0.01), "0%");
        assert_eq!(percent_said(3.24), "3.2%");
        assert_eq!(percent_said(42.6), "43%");
    }

    #[test]
    fn how_fast() {
        let info = "processor\t: 0\ncpu MHz\t\t: 3000.000\nprocessor\t: 1\ncpu MHz\t\t: 4000.000\n";
        assert!((ghz_of(info).unwrap() - 3.5).abs() < 0.001);
        assert_eq!(ghz_of("processor : 0\nBogoMIPS : 50.00\n"), None);
    }

    fn process(pid: i32, parent: i32, name: &str, uid: u32, mb: u64) -> Process {
        Process { pid, parent, name: name.into(), uid, memory: mb << 20 }
    }

    #[test]
    fn by_app_or_program() {
        let list = vec![
            process(1, 0, "systemd", 0, 10),
            process(10, 1, "niri", 1000, 200),
            process(20, 10, "nami-desktop", 1000, 150),
            process(30, 10, "firefox", 1000, 400),
            process(31, 30, "Web Content", 1000, 300),
            process(40, 10, "cargo", 1000, 100),
            process(41, 40, "rustc", 1000, 900),
            process(42, 40, "rustc", 1000, 800),
        ];
        let shares: HashMap<i32, f32> = [(30, 5.), (31, 20.), (41, 30.), (42, 10.)].into();
        let windows: HashMap<i32, String> = [(30, "firefox".to_string())].into();
        let kept = lineage(20, &list);
        assert_eq!(kept, vec![20, 10, 1]);
        let groups = grouped(&list, &shares, &windows, 1000, &kept);
        let find = |key: &str| groups.iter().find(|g| g.key == key).unwrap().clone();
        let firefox = find("app:firefox");
        assert_eq!((firefox.pids.clone(), firefox.processor, firefox.memory), (vec![30, 31], 25., 700 << 20));
        assert!(firefox.may_quit());
        let rustc = find("rustc:1000");
        assert_eq!((rustc.pids.len(), rustc.processor), (2, 40.));
        assert!(rustc.may_quit());
        assert!(!find("niri:1000").may_quit());
        assert!(!find("nami-desktop:1000").may_quit());
        assert!(!find("systemd:0").may_quit());
    }

    fn group(key: &str, processor: f32, mb: u64) -> Group {
        Group { key: key.into(), name: key.into(), app: None, icon: None, pids: vec![1], mine: true, kept: false, processor, memory: mb << 20 }
    }

    #[test]
    fn the_most_first_holding_still() {
        let first = ranked(vec![group("a", 2., 100), group("b", 30., 50), group("c", 10., 900)], &[], Meter::Processor);
        assert_eq!(first.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), ["b", "c", "a"]);
        let order: Vec<(String, String)> = first.iter().map(|g| (g.key.clone(), String::new())).collect();
        let again = ranked(vec![group("a", 2., 100), group("b", 10.5, 50), group("c", 11., 900)], &order, Meter::Processor);
        assert_eq!(again.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), ["b", "c", "a"]);
        let past = ranked(vec![group("a", 40., 100), group("b", 10.5, 50), group("c", 11., 900)], &order, Meter::Processor);
        assert_eq!(past[0].key, "a");
        let memory = ranked(vec![group("a", 2., 100), group("b", 30., 50), group("c", 10., 900)], &[], Meter::Memory);
        assert_eq!(memory[0].key, "c");
    }

    #[test]
    fn a_minute_and_no_more() {
        let mut history = VecDeque::new();
        for i in 0..100 {
            push(&mut history, i as f32);
        }
        assert_eq!(history.len(), SECONDS);
        assert_eq!(history.front(), Some(&40.));
        assert_eq!(history.back(), Some(&99.));
    }

    #[test]
    fn the_hours_as_a_clock_says_them() {
        assert_eq!(clock(22 * 60), "22:00");
        assert_eq!(clock(7 * 60 + 5), "07:05");
    }
}
