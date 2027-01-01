//! System Monitor window: sidebar with processes, processor, memory, disk and network, and a
//! detail view; processes grouped by app.

use crate::look::Type as _;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use crate::look::Press;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, PathBuilder, Rgba, Stateful, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowOptions,
    canvas, div, img, point, rgb, rgba, size,
};
use crate::look::px;

use crate::icons::glyph;
use crate::tip::Tip;
use crate::input::TextInput;
use crate::look::color;
use crate::look::text;

const SECONDS: usize = 60;

#[derive(Clone)]
struct Process {
    pid: i32,
    parent: i32,
    name: String,
    command: String,
    user: String,
    processor: f32,
    memory_mb: u64,
    mine: bool,
}

#[derive(Clone)]
struct Group {
    name: String,
    icon: Option<PathBuf>,
    is_app: bool,
    user: String,
    pids: Vec<i32>,
    mine: bool,
    command: String,
    line: String,
    processor: f32,
    memory_mb: u64,
}

#[derive(Clone, Default)]
struct Sample {
    cores: Vec<u32>,
    processor: u32,
    speed_ghz: f32,
    threads: u64,
    memory_used: u64,
    memory_cached: u64,
    memory_free: u64,
    memory_total: u64,
    swap_used: u64,
    swap_total: u64,
    read: u64,
    written: u64,
    read_all: u64,
    written_all: u64,
    down: u64,
    up: u64,
    down_all: u64,
    up_all: u64,
    link: String,
    disk_used: u64,
    disk_total: u64,
    temperature: Option<f32>,
    uptime: u64,
}

#[derive(Default)]
struct Counters {
    processes: HashMap<i32, u64>,
    cores: Vec<(u64, u64)>,
    whole: (u64, u64),
    disk: (u64, u64),
    net: (u64, u64),
    at: Option<Instant>,
    users: HashMap<u32, String>,
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn user_name(uid: u32, known: &mut HashMap<u32, String>) -> String {
    known
        .entry(uid)
        .or_insert_with(|| {
            let passwd = unsafe { libc::getpwuid(uid) };
            if passwd.is_null() {
                uid.to_string()
            } else {
                unsafe { std::ffi::CStr::from_ptr((*passwd).pw_name) }.to_string_lossy().into_owned()
            }
        })
        .clone()
}

/// No path, leading `.`, or Nix `-wrapped` suffix.
pub(crate) fn plain_name(comm: &str, command: &str) -> String {
    let cut = comm.len() >= 15;
    let comm = comm.trim_start_matches('.');
    let base = command.split(['\0', ' ']).next().unwrap_or("").rsplit('/').next().unwrap_or("").trim_start_matches('.').trim_end_matches(':');
    // comm is truncated at 15 chars.
    let name = if cut && base.get(..4).is_some_and(|b| comm.starts_with(b)) { base } else { comm };
    name.trim_end_matches("-wrapped").trim_end_matches("-wrappe").to_string()
}

fn sample(was: &mut Counters) -> (Vec<Process>, Sample) {
    let now = Instant::now();
    let seconds = was.at.map_or(1., |at| now.duration_since(at).as_secs_f64().max(0.1));
    was.at = Some(now);
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64 * seconds;
    let (me, page_kb) = (unsafe { libc::getuid() }, (unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64) / 1024);
    let mut list = Vec::new();
    let mut seen = HashMap::new();
    let mut s = Sample::default();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else { continue };
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        let (Some(user_time), Some(system_time), Some(pages)) = (fields.get(11), fields.get(12), fields.get(21)) else { continue };
        s.threads += fields.get(17).and_then(|t| t.parse::<u64>().ok()).unwrap_or(1);
        let used = user_time.parse::<u64>().unwrap_or(0) + system_time.parse::<u64>().unwrap_or(0);
        let pages = pages.parse::<u64>().unwrap_or(0);
        // Kernel threads have no resident pages.
        if pages == 0 {
            continue;
        }
        seen.insert(pid, used);
        let processor = was.processes.get(&pid).map_or(0., |before| used.saturating_sub(*before) as f64 * 100. / ticks) as f32;
        let Ok(meta) = entry.metadata() else { continue };
        let uid = std::os::unix::fs::MetadataExt::uid(&meta);
        let command = std::fs::read_to_string(entry.path().join("cmdline")).unwrap_or_default();
        list.push(Process {
            pid,
            parent: fields.get(1).and_then(|p| p.parse().ok()).unwrap_or(0),
            name: plain_name(&stat[open + 1..close], &command),
            command: command.replace('\0', " ").trim().to_string(),
            user: user_name(uid, &mut was.users),
            processor,
            memory_mb: pages * page_kb / 1024,
            mine: uid == me,
        });
    }
    was.processes = seen;

    let cpu = read("/proc/stat");
    let busy_of = |line: &str| -> (u64, u64) {
        let f: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        (f.iter().sum(), f.get(3).unwrap_or(&0) + f.get(4).unwrap_or(&0))
    };
    let percent = |now: (u64, u64), then: (u64, u64)| -> u32 {
        let (total, idle) = (now.0.saturating_sub(then.0), now.1.saturating_sub(then.1));
        if total == 0 { 0 } else { (100 * total.saturating_sub(idle) / total) as u32 }
    };
    let lines: Vec<&str> = cpu.lines().filter(|l| l.starts_with("cpu")).collect();
    if let Some(first) = lines.first() {
        let whole = busy_of(first);
        s.processor = percent(whole, was.whole);
        was.whole = whole;
    }
    let cores: Vec<(u64, u64)> = lines.iter().skip(1).map(|l| busy_of(l)).collect();
    s.cores = cores.iter().enumerate().map(|(i, now)| percent(*now, was.cores.get(i).copied().unwrap_or_default())).collect();
    was.cores = cores;
    let speeds: Vec<f32> = read("/proc/cpuinfo").lines().filter(|l| l.starts_with("cpu MHz")).filter_map(|l| l.split(':').nth(1)?.trim().parse().ok()).collect();
    if !speeds.is_empty() {
        s.speed_ghz = speeds.iter().sum::<f32>() / speeds.len() as f32 / 1000.;
    }

    let memory = read("/proc/meminfo");
    let kb = |key: &str| memory.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024;
    s.memory_total = kb("MemTotal");
    s.memory_used = s.memory_total.saturating_sub(kb("MemAvailable"));
    s.memory_free = kb("MemFree");
    s.memory_cached = s.memory_total.saturating_sub(s.memory_used).saturating_sub(s.memory_free);
    s.swap_total = kb("SwapTotal");
    s.swap_used = s.swap_total.saturating_sub(kb("SwapFree"));

    let whole_disk = |name: &str| {
        let digits = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
        name.strip_prefix("sd").or_else(|| name.strip_prefix("vd")).is_some_and(|t| t.len() == 1)
            || name.strip_prefix("mmcblk").is_some_and(digits)
            || name.strip_prefix("nvme").and_then(|t| t.split_once('n')).is_some_and(|(a, b)| digits(a) && digits(b))
    };
    let mut disk = (0, 0);
    for line in read("/proc/diskstats").lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() > 9 && whole_disk(f[2]) {
            disk.0 += f[5].parse::<u64>().unwrap_or(0) * 512;
            disk.1 += f[9].parse::<u64>().unwrap_or(0) * 512;
        }
    }
    let mut net = (0, 0);
    let mut busiest = 0;
    for line in read("/proc/net/dev").lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        let f: Vec<&str> = rest.split_whitespace().collect();
        if name.trim() != "lo" && f.len() > 8 {
            let (down, up) = (f[0].parse::<u64>().unwrap_or(0), f[8].parse::<u64>().unwrap_or(0));
            net.0 += down;
            net.1 += up;
            if down + up >= busiest {
                busiest = down + up;
                s.link = name.trim().to_string();
            }
        }
    }
    let rate = |now: u64, then: u64| if then == 0 { 0 } else { (now.saturating_sub(then) as f64 / seconds) as u64 };
    (s.read, s.written) = (rate(disk.0, was.disk.0), rate(disk.1, was.disk.1));
    (s.down, s.up) = (rate(net.0, was.net.0), rate(net.1, was.net.1));
    (s.read_all, s.written_all, s.down_all, s.up_all) = (disk.0, disk.1, net.0, net.1);
    was.disk = disk;
    was.net = net;

    let mut fs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c"/".as_ptr(), &mut fs) } == 0 {
        s.disk_total = fs.f_blocks as u64 * fs.f_frsize as u64;
        s.disk_used = s.disk_total.saturating_sub(fs.f_bavail as u64 * fs.f_frsize as u64);
    }
    s.temperature = processor_temperature();
    s.uptime = read("/proc/uptime").split('.').next().and_then(|t| t.parse().ok()).unwrap_or(0);
    (list, s)
}

fn bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1e12 { format!("{:.1} TB", n / 1e12) } else if n >= 1e9 { format!("{:.1} GB", n / 1e9) } else if n >= 1e6 { format!("{:.1} MB", n / 1e6) } else if n >= 1e3 { format!("{:.0} KB", n / 1e3) } else { format!("{n:.0} B") }
}

fn alpha(colour: u32, a: u32) -> Rgba {
    rgba((colour << 8) | a)
}

/// Scaled to `top`, or 115% of the maximum value.
pub(crate) fn chart(series: Vec<(Vec<f32>, u32)>, top: Option<f32>, grid: bool) -> impl IntoElement {
    let most = series.iter().flat_map(|(s, _)| s.iter().copied()).fold(0., f32::max);
    let top = top.unwrap_or(most.max(1e5) * 1.15);
    let (line, ground) = (color::line(), color::field_line());
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            use gpui::px;
            let (x0, y0): (f32, f32) = (bounds.origin.x.into(), bounds.origin.y.into());
            let (w, h): (f32, f32) = (bounds.size.width.into(), bounds.size.height.into());
            if grid {
                for i in 0..=4 {
                    let y = y0 + h * i as f32 / 4.;
                    let mut b = PathBuilder::stroke(px(1.));
                    b.move_to(point(px(x0), px(y)));
                    b.line_to(point(px(x0 + w), px(y)));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, rgb(line));
                    }
                }
            } else {
                // A baseline so a chart only starting to fill doesn't look like a stray mark.
                let mut b = PathBuilder::stroke(px(1.));
                b.move_to(point(px(x0), px(y0 + h - 0.5)));
                b.line_to(point(px(x0 + w), px(y0 + h - 0.5)));
                if let Ok(path) = b.build() {
                    window.paint_path(path, rgb(ground));
                }
            }
            for (values, colour) in &series {
                if values.len() < 2 {
                    continue;
                }
                let at = |i: usize, v: f32| -> (f32, f32) {
                    let from_right = (values.len() - 1 - i) as f32;
                    (x0 + w - from_right * w / (SECONDS - 1) as f32, y0 + h - (v / top).clamp(0., 1.) * (h - 2.) - 1.)
                };
                let points: Vec<(f32, f32)> = values.iter().enumerate().map(|(i, v)| at(i, *v)).collect();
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
                    window.paint_path(path, alpha(*colour, 0x2a));
                }
                let mut stroke = PathBuilder::stroke(px(1.75));
                stroke.move_to(point(px(points[0].0), px(points[0].1)));
                trace(&mut stroke);
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, rgb(*colour));
                }
            }
        },
    )
    .size_full()
}

fn second_colour() -> u32 {
    if color::DARK.load(std::sync::atomic::Ordering::Relaxed) { 0x5a72a3 } else { 0x9aabc6 }
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    User,
    Processor,
    Memory,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Processes,
    Processor,
    Memory,
    Disk,
    Network,
}

pub struct Monitor {
    part: Part,
    list: Vec<Process>,
    sort: Sort,
    backwards: bool,
    busy: HashMap<(String, String), f32>,
    order: Vec<(String, String)>,
    /// By name, so selection survives processes coming and going.
    selected: Option<String>,
    asking: Option<i32>,
    search: Entity<TextInput>,
    focus: FocusHandle,
    glass: Option<bool>,
    /// These processes are the apps; descendants are grouped under them.
    windows: HashMap<i32, (String, Option<PathBuf>)>,
    apps: crate::apps::Apps,
    now: Sample,
    processor: VecDeque<f32>,
    cores: Vec<VecDeque<f32>>,
    memory: VecDeque<f32>,
    read: VecDeque<f32>,
    written: VecDeque<f32>,
    down: VecDeque<f32>,
    up: VecDeque<f32>,
}

#[derive(Default)]
struct Open(Option<WindowHandle<Monitor>>);
impl Global for Open {}

pub fn open(cx: &mut App) {
    let there = cx.default_global::<Open>().0;
    if let Some(window) = there {
        if window.update(cx, |_, window, _| window.activate_window()).is_ok() {
            return;
        }
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(gpui::Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(680.))))),
        titlebar: Some(gpui::TitlebarOptions { title: Some("System Monitor".into()), ..Default::default() }),
        app_id: Some("nami-monitor".into()),
        window_min_size: Some(size(px(760.), px(480.))),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        let search = cx.new(|cx| TextInput::new(cx, "Search", "", false));
        cx.new(|cx: &mut Context<Monitor>| {
            cx.observe(&search, |_, _, cx| cx.notify()).detach();
            let now_settings = cx.global::<crate::settings::Now>().0.clone();
            cx.observe(&now_settings, |_, _, cx| cx.notify()).detach();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.spawn(async move |this, cx| {
                let mut was = Counters::default();
                loop {
                    let (list, now, windows, kept) = cx.background_executor().spawn(async move {
                        let (list, now) = sample(&mut was);
                        (list, now, crate::niri::windows(), was)
                    }).await;
                    was = kept;
                    if this.update(cx, |this, cx| {
                        crate::look::follow_floating(&windows, "nami-monitor");
                        this.windows = crate::niri::pids_of(&windows).into_iter().map(|(pid, id)| {
                            let app = this.apps.find(&id);
                            (pid, (app.as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or(id), app.and_then(|a| a.icon.clone())))
                        }).collect();
                        this.take(list, now, cx);
                    }).is_err() {
                        return;
                    }
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
            })
            .detach();
            Monitor { part: Part::Processes, list: Vec::new(), sort: Sort::Processor, backwards: false, busy: HashMap::new(), order: Vec::new(), selected: None, asking: None, search, focus, glass: None, windows: HashMap::new(), apps: crate::apps::Apps::default(), now: Sample::default(), processor: VecDeque::new(), cores: Vec::new(), memory: VecDeque::new(), read: VecDeque::new(), written: VecDeque::new(), down: VecDeque::new(), up: VecDeque::new() }
        })
    });
    cx.set_global(Open(opened.ok()));
}

fn push(history: &mut VecDeque<f32>, value: f32) {
    if history.len() == SECONDS {
        history.pop_front();
    }
    history.push_back(value);
}

/// An item moves up only when it beats the one above by `margin`, so rows don't swap every second.
pub(crate) fn settled<T>(list: &mut Vec<T>, was: &[(String, String)], key: impl Fn(&T) -> (String, String), value: impl Fn(&T) -> f32, margin: impl Fn(f32) -> f32) {
    let place: HashMap<(String, String), usize> = was.iter().enumerate().map(|(i, k)| (k.clone(), i)).collect();
    list.sort_by(|a, b| {
        let (at_a, at_b) = (place.get(&key(a)).copied().unwrap_or(usize::MAX), place.get(&key(b)).copied().unwrap_or(usize::MAX));
        at_a.cmp(&at_b).then(value(b).total_cmp(&value(a)))
    });
    for i in 1..list.len() {
        let mut j = i;
        while j > 0 && value(&list[j]) > value(&list[j - 1]) + margin(value(&list[j - 1])) {
            list.swap(j, j - 1);
            j -= 1;
        }
    }
}

fn values(history: &VecDeque<f32>) -> Vec<f32> {
    history.iter().copied().collect()
}

fn stat(label: &str, value: String) -> Div {
    div().flex().flex_col().gap(px(2.)).min_w(px(92.)).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(label.to_string())).child(div().text_size(px(text::SECTION)).font_weight(FontWeight::MEDIUM).child(value))
}

fn legend(colour: u32, label: &str) -> Div {
    legend_of(rgb(colour), label)
}

fn legend_of(colour: Rgba, label: &str) -> Div {
    div().flex().items_center().gap(px(6.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(div().size(px(8.)).rounded_full().border_1().border_color(rgb(color::line())).bg(colour)).child(label.to_string())
}

impl Monitor {
    fn take(&mut self, list: Vec<Process>, now: Sample, cx: &mut Context<Self>) {
        push(&mut self.processor, now.processor as f32);
        self.cores.resize(now.cores.len(), VecDeque::new());
        for (history, value) in self.cores.iter_mut().zip(&now.cores) {
            push(history, *value as f32);
        }
        push(&mut self.memory, if now.memory_total == 0 { 0. } else { now.memory_used as f32 * 100. / now.memory_total as f32 });
        push(&mut self.read, now.read as f32);
        push(&mut self.written, now.written as f32);
        push(&mut self.down, now.down as f32);
        push(&mut self.up, now.up as f32);
        self.list = list;
        self.now = now;
        let mut groups = self.grouped();
        let mut busy = HashMap::new();
        for g in &mut groups {
            let key = (g.name.clone(), g.user.clone());
            g.processor = self.busy.get(&key).map_or(g.processor, |was| was + (g.processor - was) * 0.4);
            busy.insert(key, g.processor);
        }
        self.busy = busy;
        let key = |g: &Group| (g.name.clone(), g.user.clone());
        match self.sort {
            Sort::Processor => settled(&mut groups, &self.order, key, |g| g.processor, |_| 3.),
            Sort::Memory => settled(&mut groups, &self.order, key, |g| g.memory_mb as f32, |was| (was * 0.05).max(8.)),
            _ => {}
        }
        self.order = groups.iter().map(key).collect();
        cx.notify();
    }

    fn groups(&self, cx: &App) -> Vec<Group> {
        let query = self.search.read(cx).content.to_lowercase();
        let mut groups = self.grouped();
        for g in &mut groups {
            if let Some(busy) = self.busy.get(&(g.name.clone(), g.user.clone())) {
                g.processor = *busy;
            }
        }
        groups.retain(|g| query.is_empty() || g.name.to_lowercase().contains(&query) || g.command.to_lowercase().contains(&query) || g.user.to_lowercase() == query);
        let place: HashMap<&(String, String), usize> = self.order.iter().enumerate().map(|(i, k)| (k, i)).collect();
        let held = |g: &Group| place.get(&(g.name.clone(), g.user.clone())).copied().unwrap_or(usize::MAX);
        match self.sort {
            Sort::Name => groups.sort_by_key(|g| g.name.to_lowercase()),
            Sort::User => groups.sort_by_key(|g| (g.user.clone(), g.name.to_lowercase())),
            Sort::Processor => groups.sort_by(|a, b| held(a).cmp(&held(b)).then(b.processor.total_cmp(&a.processor)).then(b.memory_mb.cmp(&a.memory_mb))),
            Sort::Memory => groups.sort_by(|a, b| held(a).cmp(&held(b)).then(b.memory_mb.cmp(&a.memory_mb))),
        }
        if self.backwards {
            groups.reverse();
        }
        groups
    }

    fn grouped(&self) -> Vec<Group> {
        let parents: HashMap<i32, i32> = self.list.iter().map(|p| (p.pid, p.parent)).collect();
        // Nearest ancestor owning a window (max 32 levels).
        let window_of = |mut pid: i32| {
            for _ in 0..32 {
                if let Some(app) = self.windows.get(&pid) {
                    return Some(app);
                }
                pid = *parents.get(&pid)?;
            }
            None
        };
        let mut groups: Vec<Group> = Vec::new();
        for p in &self.list {
            let app = window_of(p.pid);
            let name = app.map_or(p.name.as_str(), |a| a.0.as_str());
            match groups.iter_mut().find(|g| g.name == name && g.user == p.user) {
                Some(g) => {
                    g.pids.push(p.pid);
                    g.processor += p.processor;
                    g.memory_mb += p.memory_mb;
                }
                None => groups.push(Group { name: name.to_string(), icon: app.and_then(|a| a.1.clone()), is_app: app.is_some(), user: p.user.clone(), pids: vec![p.pid], mine: p.mine, command: p.name.clone(), line: p.command.clone(), processor: p.processor, memory_mb: p.memory_mb }),
            }
        }
        groups
    }

    fn end(&mut self, signal: i32, cx: &mut Context<Self>) {
        if self.asking == Some(signal) {
            let selected = self.selected.clone();
            for g in self.groups(cx).into_iter().filter(|g| Some(&g.name) == selected.as_ref() && g.mine) {
                for pid in g.pids {
                    unsafe { libc::kill(pid, signal) };
                }
            }
            self.asking = None;
            self.selected = None;
        } else {
            self.asking = Some(signal);
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        match k.key.as_str() {
            "escape" if self.asking.is_some() => self.asking = None,
            "escape" if self.selected.is_some() => self.selected = None,
            "escape" => window.remove_window(),
            "w" | "q" if k.modifiers.control || k.modifiers.platform => window.remove_window(),
            "f" if k.modifiers.control => {
                self.part = Part::Processes;
                window.focus(&gpui::Focusable::focus_handle(self.search.read(cx), cx), cx);
            }
            "down" | "up" if self.part == Part::Processes => {
                let names: Vec<String> = {
                    let groups = self.groups(cx);
                    let (apps, rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(|g| g.is_app);
                    apps.into_iter().chain(rest).map(|g| g.name).collect()
                };
                let at = self.selected.as_ref().and_then(|s| names.iter().position(|n| n == s));
                let next = match (at, k.key.as_str()) {
                    (None, _) => 0,
                    (Some(i), "down") => (i + 1).min(names.len().saturating_sub(1)),
                    (Some(i), _) => i.saturating_sub(1),
                };
                self.selected = names.get(next).cloned();
                self.asking = None;
            }
            "delete" if self.selected.is_some() => self.end(libc::SIGTERM, cx),
            _ => return,
        }
        cx.notify();
    }

    fn nav(&self, id: &'static str, icon: &'static str, label: &'static str, value: String, part: Part, history: Option<(Vec<f32>, Option<f32>)>, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.part == part;
        div()
            .id(id)
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(12.))
            .py(px(10.))
            .rounded(crate::look::round(crate::look::shape::CONTROL))
            .cursor_pointer()
            .press_row()
            .when(on, |d| d.bg(color::picked_pill()))
            .when(!on, |d| d.hover(|s| s.bg(color::hover_pill())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.part = part;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(glyph(icon, 16., if on { color::text() } else { color::side_muted() }))
                    .child(div().flex_1().font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).child(label))
                    .child(div().text_size(px(text::META)).text_color(rgb(color::side_muted())).child(value)),
            )
            .when_some(history, |d, (values, top)| d.child(div().h(px(26.)).w_full().child(chart(vec![(values, color::fill())], top, false))))
    }

    fn heading(&self, id: &'static str, label: &'static str, sort: Sort, width: Option<f32>, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.sort == sort;
        div()
            .id(id)
            .tip(format!("Sort by {}", label.to_lowercase()))
            .when_some(width, |d, w| d.w(px(w)).flex_none().flex().justify_end())
            .when(width.is_none(), |d| d.flex_1())
            .cursor_pointer()
            .press()
            .text_size(px(text::META))
            .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
            .text_color(rgb(if on { color::text() } else { color::muted() }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.sort == sort {
                    this.backwards = !this.backwards;
                } else {
                    this.sort = sort;
                    this.backwards = false;
                    this.order.clear();
                }
                cx.notify();
            }))
            .child(format!("{label}{}", if on { if self.backwards { " ↑" } else { " ↓" } } else { "" }))
    }

    fn row(&self, g: &Group, cx: &mut Context<Self>) -> AnyElement {
        let on = self.selected.as_deref() == Some(g.name.as_str());
        let name = g.name.clone();
        let share = (g.processor / self.now.cores.len().max(1) as f32 / 100.).clamp(0., 1.);
        let icon: AnyElement = match &g.icon {
            Some(path) => img(crate::pictures::sharp(path, 22.)).size(px(22.)).into_any_element(),
            None => div().size(px(22.)).flex().items_center().justify_center().rounded(crate::look::round(6.)).bg(rgb(color::soft())).text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).child(g.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()).into_any_element(),
        };
        div()
            .id(gpui::ElementId::Name(format!("row-{}-{}", g.name, g.user).into()))
            .h(px(38.))
            .mx(px(10.))
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .rounded(crate::look::round(9.))
            .cursor_pointer()
            .press_row()
            .when(on, |d| d.bg(rgb(color::line())))
            .when(!on, |d| d.hover(|s| s.bg(rgb(color::soft()))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(name.clone());
                this.asking = None;
                cx.notify();
            }))
            .child(icon)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .child(div().min_w_0().child(crate::tip::cut(g.name.clone())))
                    .when(g.pids.len() > 1, |d| d.child(div().flex_none().text_size(px(text::CAPTION)).text_color(rgb(color::faint())).child(format!("{}", g.pids.len())))),
            )
            .child(div().w(px(80.)).flex_none().text_right().text_color(rgb(color::muted())).child(crate::tip::cut(g.user.clone())))
            .child(
                div()
                    .w(px(110.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    // Keyed by program so it follows the row when reordered.
                    .child(div().w(px(46.)).h(px(4.)).rounded_full().bg(rgb(color::soft())).child(crate::motion::fill(gpui::ElementId::Name(format!("share-{}-{}", g.name, g.user).into()), share, div().h_full().rounded_full().bg(rgb(color::fill())))))
                    .child(div().w(px(46.)).text_right().child(format!("{:.0}%", g.processor))),
            )
            .child(div().w(px(84.)).flex_none().text_right().child(if g.memory_mb >= 1000 { format!("{:.1} GB", g.memory_mb as f32 / 1000.) } else { format!("{} MB", g.memory_mb) }))
            .into_any_element()
    }

    fn processes(&mut self, cx: &mut Context<Self>) -> Div {
        let groups = self.groups(cx);
        let (apps, background): (Vec<Group>, Vec<Group>) = groups.iter().cloned().partition(|g| g.is_app);
        let chosen = self.selected.as_ref().and_then(|s| groups.iter().find(|g| &g.name == s)).cloned();
        let label = |text: &str| div().px(px(20.)).pt(px(14.)).pb(px(4.)).text_size(px(text::META)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child(text.to_string());
        let app_rows: Vec<AnyElement> = apps.iter().map(|g| self.row(g, cx)).collect();
        let other_rows: Vec<AnyElement> = background.iter().take(300).map(|g| self.row(g, cx)).collect();
        let total = groups.len();
        let asking = self.asking;
        let button = |id: &'static str, text: String, armed: bool, signal: i32, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px(px(14.))
                .py(px(6.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .cursor_pointer()
                .press()
                .font_weight(FontWeight::MEDIUM)
                .when(armed, |d| d.bg(rgb(color::bad())).text_color(rgb(color::on_text())))
                .when(!armed, |d| d.bg(rgb(color::soft())).hover(|s| s.bg(rgb(color::line()))))
                .on_click(cx.listener(move |this, _, _, cx| this.end(signal, cx)))
                .tip(if signal == libc::SIGKILL { "Quit immediately. Unsaved changes will be lost." } else { "Ask the process to quit normally." })
                .child(text)
        };
        let actions = chosen.as_ref().map(|g| {
            let many = g.pids.len() > 1;
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(56.))
                .px(px(20.))
                .border_t_1()
                .border_color(rgb(color::line()))
                .child(div().flex().flex_col().flex_1().min_w_0().child(div().font_weight(FontWeight::MEDIUM).child(crate::tip::cut(g.name.clone()))).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(if many { format!("{} processes", g.pids.len()) } else { if g.line.is_empty() { format!("Process {}, owned by {}", g.pids.first().copied().unwrap_or(0), g.user) } else { g.line.clone() } }))))
                .when(g.mine, |d| {
                    d.child(button("end", if asking == Some(libc::SIGTERM) { "Quit Process?".to_string() } else { "Quit".to_string() }, asking == Some(libc::SIGTERM), libc::SIGTERM, cx))
                        .child(button("force", if asking == Some(libc::SIGKILL) { "Force Quit?".to_string() } else { "Force Quit".to_string() }, asking == Some(libc::SIGKILL), libc::SIGKILL, cx))
                })
                .when(!g.mine, |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(format!("Owned by {}. Can't be ended here.", g.user))))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(10.))
                    .px(px(20.))
                    .pb(px(6.))
                    .border_b_1()
                    .border_color(rgb(color::line()))
                    .child(div().w(px(32.)).flex_none())
                    .child(self.heading("sort-name", "Name", Sort::Name, None, cx))
                    .child(self.heading("sort-user", "User", Sort::User, Some(80.), cx))
                    .child(self.heading("sort-processor", "Processor", Sort::Processor, Some(110.), cx))
                    .child(self.heading("sort-memory", "Memory", Sort::Memory, Some(84.), cx)),
            )
            .child(
                div()
                    .id("processes")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(10.))
                    .when(!app_rows.is_empty(), |d| d.child(label("Apps")).children(app_rows))
                    .when(!other_rows.is_empty(), |d| d.child(label("Background Processes")).children(other_rows))
                    .when(self.list.is_empty(), |d| d.flex_1().items_center().justify_center().child(crate::motion::looking("monitor-looking", "Loading…")))
                    .when(total == 0 && !self.list.is_empty(), |d| d.flex_1().items_center().justify_center().gap(px(8.)).text_color(rgb(color::muted())).child(glyph("apps", 22., color::faint())).child("No Matching Processes")),
            )
            .children(actions)
    }

    fn detail(&self, title: &str, big: String, chart_of: Vec<(Vec<f32>, u32)>, top: Option<f32>, scale: String, keys: Vec<Div>, rest: Vec<AnyElement>) -> Stateful<Div> {
        div()
            .id("detail")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(18.))
            .px(px(crate::look::shape::GUTTER))
            .pb(px(24.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_end()
                    .justify_between()
                    .child(div().flex().flex_col().child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(title.to_string())).child(div().display(38.).child(big)))
                    .child(div().flex().gap(px(14.)).pb(px(8.)).children(keys)),
            )
            .child(
                crate::look::card()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(6.)).p(px(16.))
                    .child(div().h(px(210.)).w_full().child(chart(chart_of, top, true)))
                    .child(div().flex().justify_between().text_size(px(text::CAPTION)).text_color(rgb(color::faint())).child("A minute ago").child(scale).child("Now")),
            )
            .children(rest)
    }

    fn page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let n = self.now.clone();
        let stats = |items: Vec<Div>| crate::look::card().p(px(16.)).flex().flex_none().flex_wrap().gap_x(px(30.)).gap_y(px(14.)).children(items).into_any_element();
        match self.part {
            Part::Processes => self.processes(cx).into_any_element(),
            Part::Processor => {
                let (d, h, m) = (n.uptime / 86400, n.uptime % 86400 / 3600, n.uptime % 3600 / 60);
                let up = if d > 0 { format!("{d} d {h} h") } else { format!("{h} h {m} min") };
                let mut items = vec![stat("Speed", format!("{:.2} GHz", n.speed_ghz)), stat("Cores", n.cores.len().to_string()), stat("Processes", self.list.len().to_string()), stat("Threads", n.threads.to_string()), stat("Uptime", up)];
                if let Some(t) = n.temperature {
                    items.push(stat("Temperature", format!("{t:.0} °C")));
                }
                let core_cards = div().flex().flex_none().flex_wrap().gap(px(8.)).children(self.cores.iter().enumerate().map(|(i, history)| {
                    div()
                        .w(px(149.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .p(px(10.))
                        .rounded(crate::look::round(crate::look::shape::CONTROL))
                        .bg(rgb(color::soft()))
                        .child(div().flex().justify_between().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(format!("Core {}", i + 1)).child(format!("{:.0}%", history.back().copied().unwrap_or(0.))))
                        .child(div().h(px(34.)).w_full().child(chart(vec![(values(history), color::fill())], Some(100.), false)))
                }));
                self.detail("Processor", format!("{}%", n.processor), vec![(values(&self.processor), color::fill())], Some(100.), "Scale: 100%".to_string(), Vec::new(), vec![stats(items), core_cards.into_any_element()]).into_any_element()
            }
            Part::Memory => {
                let total = n.memory_total.max(1) as f32;
                let bar = div()
                    .flex()
                    .flex_none()
                    .h(px(10.))
                    .w_full()
                    .gap(px(2.))
                    .rounded_full()
                    .overflow_hidden()
                    .child(crate::motion::fill("memory-used", n.memory_used as f32 / total, div().h_full().bg(rgb(color::fill()))))
                    .child(crate::motion::fill("memory-cached", n.memory_cached as f32 / total, div().h_full().bg(alpha(color::fill(), 0x60))))
                    .child(div().h_full().flex_1().bg(rgb(color::soft())));
                let keys = div().flex().flex_none().gap(px(16.)).child(legend(color::fill(), "In use")).child(legend_of(alpha(color::fill(), 0x60), "Cached")).child(legend_of(rgb(color::soft()), "Free"));
                let mut items = vec![stat("In use", bytes(n.memory_used)), stat("Cached", bytes(n.memory_cached)), stat("Free", bytes(n.memory_free)), stat("Total", bytes(n.memory_total))];
                if n.swap_total > 0 {
                    items.push(stat("Swap Used", format!("{} of {}", bytes(n.swap_used), bytes(n.swap_total))));
                }
                self.detail("Memory", bytes(n.memory_used), vec![(values(&self.memory), color::fill())], Some(100.), "Scale: total memory".to_string(), Vec::new(), vec![bar.into_any_element(), keys.into_any_element(), stats(items)]).into_any_element()
            }
            Part::Disk => {
                let used = n.disk_used as f32 / n.disk_total.max(1) as f32;
                let bar = div().flex_none().h(px(10.)).w_full().rounded_full().overflow_hidden().bg(rgb(color::soft())).child(crate::motion::fill("disk-used", used, div().h_full().rounded_full().bg(rgb(if used > 0.9 { color::bad() } else { color::fill() }))));
                let items = vec![stat("Reading", format!("{}/s", bytes(n.read))), stat("Writing", format!("{}/s", bytes(n.written))), stat("Used", bytes(n.disk_used)), stat("Free", bytes(n.disk_total.saturating_sub(n.disk_used))), stat("Total read", bytes(n.read_all)), stat("Total written", bytes(n.written_all))];
                let most = self.read.iter().chain(&self.written).copied().fold(1e5, f32::max) * 1.15;
                self.detail("Disk", format!("{}/s", bytes(n.read + n.written)), vec![(values(&self.read), color::fill()), (values(&self.written), second_colour())], Some(most), format!("Scale: {}/s", bytes(most as u64)), vec![legend(color::fill(), "Reading"), legend(second_colour(), "Writing")], vec![bar.into_any_element(), stats(items)]).into_any_element()
            }
            Part::Network => {
                let items = vec![stat("Down", format!("{}/s", bytes(n.down))), stat("Up", format!("{}/s", bytes(n.up))), stat("Total received", bytes(n.down_all)), stat("Total sent", bytes(n.up_all)), stat("Connection", if n.link.is_empty() { "Not Connected".to_string() } else { n.link.clone() })];
                let most = self.down.iter().chain(&self.up).copied().fold(1e5, f32::max) * 1.15;
                self.detail("Network", format!("{}/s", bytes(n.down + n.up)), vec![(values(&self.down), color::fill()), (values(&self.up), second_colour())], Some(most), format!("Scale: {}/s", bytes(most as u64)), vec![legend(color::fill(), "Down"), legend(second_colour(), "Up")], vec![stats(items)]).into_any_element()
            }
        }
    }
}

/// Deliberately not the hottest sensor, which is often Wi-Fi or the board.
pub(crate) fn processor_temperature() -> Option<f32> {
    let degrees = |path: std::path::PathBuf| std::fs::read_to_string(path).ok()?.trim().parse::<f32>().ok().map(|t| t / 1000.);
    for hwmon in std::fs::read_dir("/sys/class/hwmon").into_iter().flatten().flatten().map(|h| h.path()) {
        let name = std::fs::read_to_string(hwmon.join("name")).unwrap_or_default();
        // AMD: Tctl (what fan control uses). Intel: Package id 0.
        let wanted: &[&str] = match name.trim() {
            "k10temp" | "zenpower" => &["Tctl", "Tdie"],
            "coretemp" => &["Package id 0"],
            _ => continue,
        };
        for i in 1..=8 {
            let label = std::fs::read_to_string(hwmon.join(format!("temp{i}_label"))).unwrap_or_default();
            if wanted.contains(&label.trim()) {
                if let Some(t) = degrees(hwmon.join(format!("temp{i}_input"))) {
                    return Some(t);
                }
            }
        }
    }
    std::fs::read_dir("/sys/class/thermal").into_iter().flatten().flatten().map(|z| z.path()).find(|z| std::fs::read_to_string(z.join("type")).is_ok_and(|t| t.trim() == "x86_pkg_temp")).and_then(|z| degrees(z.join("temp")))
}

fn dragged(_: &gpui::MouseDownEvent, window: &mut Window, _: &mut App) {
    window.start_window_move();
}

impl Render for Monitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // niri blurs app windows only with "Frosted glass in apps" on.
        let glass = crate::look::vibrant() && cx.global::<crate::settings::Now>().0.read(cx).apps_glass.on();
        if self.glass != Some(glass) {
            self.glass = Some(glass);
            window.set_background_appearance(if glass { WindowBackgroundAppearance::Transparent } else { WindowBackgroundAppearance::Opaque });
        }
        let n = self.now.clone();
        let memory_percent = if n.memory_total == 0 { 0 } else { n.memory_used * 100 / n.memory_total };
        let side_fill = crate::look::sidebar_fill(glass);
        let processes = self.list.len();
        let sidebar = div()
            .w(px(250.))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .px(px(10.))
            .pb(px(12.))
            .bg(side_fill)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(52.))
                    .px(px(4.))
                    .on_mouse_down(MouseButton::Left, dragged)
                    .child(crate::look::window_buttons(window.is_maximized(), window.is_window_active()))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("System Monitor")),
            )
            .child(self.nav("nav-processes", "apps", "Processes", processes.to_string(), Part::Processes, None, cx))
            .child(div().h(px(6.)))
            .child(self.nav("nav-processor", "cpu", "Processor", format!("{}%", n.processor), Part::Processor, Some((values(&self.processor), Some(100.))), cx))
            .child(self.nav("nav-memory", "memory", "Memory", format!("{memory_percent}%"), Part::Memory, Some((values(&self.memory), Some(100.))), cx))
            .child(self.nav("nav-disk", "disk", "Disk", format!("{}/s", bytes(n.read + n.written)), Part::Disk, Some(({ let mut v = values(&self.read); for (a, b) in v.iter_mut().zip(&self.written) { *a += b; } v }, None)), cx))
            .child(self.nav("nav-network", "network", "Network", format!("{}/s", bytes(n.down + n.up)), Part::Network, Some(({ let mut v = values(&self.down); for (a, b) in v.iter_mut().zip(&self.up) { *a += b; } v }, None)), cx));
        let top = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .h(px(if self.part == Part::Processes { 52. } else { 24. }))
            .px(px(20.))
            .on_mouse_down(MouseButton::Left, dragged)
            .when(self.part == Part::Processes, |d| d.justify_between().child(div().type_size(text::TITLE - 4.).font_weight(FontWeight::SEMIBOLD).child("Processes")).child(div().w(px(220.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(self.search.clone())));
        let body = self.page(cx);
        div()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child(sidebar)
            .child(div().flex_1().min_w_0().h_full().flex().flex_col().bg(rgb(color::panel())).child(top).child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::settled;

    fn key(name: &&str) -> (String, String) {
        (name.to_string(), String::new())
    }

    fn order(list: &[&str]) -> Vec<(String, String)> {
        list.iter().map(key).collect()
    }

    #[test]
    fn about_the_same_keeps_its_place() {
        let values = |name: &&str| match *name { "a" => 10., "b" => 11., "c" => 0.5, _ => 2. };
        let mut list = vec!["c", "b", "a", "d"];
        settled(&mut list, &order(&["a", "b", "c", "d"]), key, values, |_| 3.);
        assert_eq!(list, ["a", "b", "c", "d"]);
    }

    #[test]
    fn clearly_past_moves_up_past_all_it_beats() {
        let values = |name: &&str| match *name { "a" => 5., "b" => 4., "c" => 50., _ => 0. };
        let mut list = vec!["a", "b", "c"];
        settled(&mut list, &order(&["a", "b", "c"]), key, values, |_| 3.);
        assert_eq!(list, ["c", "a", "b"]);
    }

    #[test]
    fn with_no_order_yet_most_first() {
        let values = |name: &&str| match *name { "a" => 1., "b" => 40., _ => 20. };
        let mut list = vec!["a", "b", "c"];
        settled(&mut list, &[], key, values, |_| 3.);
        assert_eq!(list, ["b", "c", "a"]);
    }
}
