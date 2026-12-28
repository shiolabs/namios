//! System readings for the bar and panels, sampled on a background thread (`sampling`).

use std::ffi::CStr;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::bounded;

/// In the locale's format ("8:57 AM", "Sun 1 Nov").
pub fn now(clock: &str, seconds: bool) -> (String, String) {
    let tm = local_now();
    (clock_of(&tm, clock, seconds), strftime(dated(c"%a %-d %b", c"%a %b %-d"), &tm))
}

/// Month before day for a locale ("en_US.UTF-8") whose country writes dates so.
fn month_first_in(locale: &str) -> bool {
    const MONTH_FIRST: [&str; 11] = ["US", "PH", "FM", "MH", "PW", "AS", "GU", "MP", "PR", "UM", "VI"];
    let base = locale.split(['.', '@']).next().unwrap_or("");
    base == "en_CA" || base.split_once('_').is_some_and(|(_, c)| MONTH_FIRST.contains(&c))
}

/// `day_first` ("%-d %b"), or `month_first` ("%b %-d") where the locale (LC_ALL, LC_TIME, LANG) wants it.
pub fn dated(day_first: &'static CStr, month_first: &'static CStr) -> &'static CStr {
    static FIRST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let month = *FIRST.get_or_init(|| month_first_in(&["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default()));
    if month { month_first } else { day_first }
}

pub use crate::clock::{local, local_now};

/// `clock`: "12", "24", or anything else for the locale default.
pub fn clock_of(tm: &libc::tm, clock: &str, seconds: bool) -> String {
    let twelve = unsafe {
        let format = libc::nl_langinfo(libc::T_FMT);
        !format.is_null() && CStr::from_ptr(format).to_str().is_ok_and(|f| f.contains("%r") || f.contains("%I") || f.contains("%l") || f.contains("%p"))
    };
    let twelve = match clock {
        "12" => true,
        "24" => false,
        _ => twelve,
    };
    let format = match (twelve, seconds) {
        (true, false) => c"%-I:%M %p",
        (true, true) => c"%-I:%M:%S %p",
        (false, false) => c"%H:%M",
        (false, true) => c"%H:%M:%S",
    };
    strftime(format, tm)
}

pub fn strftime(format: &CStr, tm: &libc::tm) -> String {
    let mut buffer = [0u8; 64];
    let n = unsafe { libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), tm) };
    String::from_utf8_lossy(&buffer[..n]).into_owned()
}

#[derive(Default)]
pub struct Busy {
    idle: u64,
    total: u64,
}

impl Busy {
    pub fn processor(&mut self) -> u32 {
        let stat = fs::read_to_string("/proc/stat").unwrap_or_default();
        let fields: Vec<u64> = stat.lines().next().unwrap_or("").split_whitespace().skip(1).filter_map(|f| f.parse().ok()).collect();
        let total: u64 = fields.iter().sum();
        let idle = fields.get(3).copied().unwrap_or(0) + fields.get(4).copied().unwrap_or(0);
        let (d_total, d_idle) = (total.saturating_sub(self.total), idle.saturating_sub(self.idle));
        (self.total, self.idle) = (total, idle);
        if d_total == 0 { 0 } else { (100 * d_total.saturating_sub(d_idle) / d_total) as u32 }
    }
}

/// Percent (MemTotal − MemAvailable).
pub fn memory() -> u32 {
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |name: &str| info.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok());
    match (field("MemTotal:"), field("MemAvailable:")) {
        (Some(total), Some(free)) if total > 0 => (100 * total.saturating_sub(free) / total) as u32,
        _ => 0,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Battery {
    pub percent: u32,
    pub charging: bool,
}

pub fn battery() -> Option<Battery> {
    let dir = crate::battery::own()?;
    let percent = fs::read_to_string(dir.join("capacity")).ok()?.trim().parse().ok()?;
    let charging = fs::read_to_string(dir.join("status")).is_ok_and(|s| matches!(s.trim(), "Charging" | "Full"));
    Some(Battery { percent, charging })
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Online {
    #[default]
    No,
    Wired,
    Wireless,
}

/// Needs a default route: a cable or Wi-Fi radio stays up while disconnected.
pub fn online() -> Online {
    let routes = default_routes(&fs::read_to_string("/proc/net/route").unwrap_or_default(), &fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default());
    let mut found = Online::No;
    for entry in fs::read_dir("/sys/class/net").into_iter().flatten().flatten() {
        let dir = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "lo" || !routes.contains(&name) || !fs::read_to_string(dir.join("operstate")).is_ok_and(|s| s.trim() == "up") {
            continue;
        }
        if dir.join("wireless").exists() {
            return Online::Wireless;
        }
        if dir.join("device").exists() {
            found = Online::Wired;
        }
    }
    found
}

/// Excludes the unreachable IPv6 route via `lo`.
fn default_routes(v4: &str, v6: &str) -> Vec<String> {
    let mut devices = Vec::new();
    for line in v4.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if let [device, "00000000", _, _, _, _, _, "00000000", ..] = f[..] {
            devices.push(device.to_string());
        }
    }
    for line in v6.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 10 && f[0].bytes().all(|b| b == b'0') && f[1] == "00" && f[9] != "lo" {
            devices.push(f[9].to_string());
        }
    }
    devices
}

#[derive(Clone, Copy, PartialEq)]
pub struct Sound {
    pub percent: u32,
    pub muted: bool,
    /// Looked up only while AirPods are connected.
    pub bluez: Option<[u8; 6]>,
}

pub static PODS_CONNECTED: AtomicBool = AtomicBool::new(false);

/// `None` without a sound device.
pub fn sound() -> Option<Sound> {
    let line = bounded::text("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], Duration::from_secs(2));
    let level: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    let bluez = if PODS_CONNECTED.load(Ordering::Relaxed) { sink_address() } else { None };
    Some(Sound { percent: (level * 100.).round() as u32, muted: line.contains("[MUTED]"), bluez })
}

pub fn sink_address() -> Option<[u8; 6]> {
    address_bytes(&crate::pods::bluez_address_in(&bounded::text("wpctl", &["inspect", "@DEFAULT_AUDIO_SINK@"], Duration::from_secs(2)))?)
}

pub fn address_bytes(said: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = said.split(':').map(|p| u8::from_str_radix(p, 16).ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

pub fn address_said(bytes: [u8; 6]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// Capped at 100%, or 150% with over-amplification.
pub fn change_sound(by: i32) {
    let step = format!("{}%{}", by.abs(), if by > 0 { "+" } else { "-" });
    let most = format!("{:.1}", crate::sound::most() as f32 / 100.);
    std::thread::spawn(move || {
        bounded::output(std::process::Command::new("wpctl").args(["set-volume", "-l", &most, "@DEFAULT_AUDIO_SINK@", &step]), std::time::Duration::from_secs(2));
        crate::sound::keep();
        sound_changed();
    });
}

#[derive(Clone, Default, PartialEq)]
pub struct Capture {
    pub microphone: Vec<String>,
    pub camera: Vec<String>,
    pub viewers: Vec<String>,
}

impl Capture {
    pub fn any(&self) -> bool {
        !self.microphone.is_empty() || !self.camera.is_empty()
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Sample {
    pub processor: u32,
    pub memory: u32,
    pub battery: Option<Battery>,
    pub online: Online,
    pub sound: Option<Sound>,
    pub capture: Capture,
    /// update-notify's `state`.
    pub update: bool,
}

/// Each poll spawns `wpctl`; with pw-mon running, only a fallback.
const SOUND_EVERY: u32 = 5;
const SOUND_HEARD_EVERY: u32 = 60;
static SOUND_ASKED: AtomicBool = AtomicBool::new(false);
static SOUND_HEARD: AtomicBool = AtomicBool::new(false);
static CAPTURE_ASKED: AtomicBool = AtomicBool::new(true);
/// When pw-mon events aren't received.
const CAPTURE_EVERY: u32 = 10;

/// Within the second.
pub fn sound_changed() {
    SOUND_ASKED.store(true, Ordering::Relaxed);
}

fn hear_sound() {
    use std::io::BufRead;
    use std::os::unix::process::CommandExt;
    std::thread::spawn(|| {
        loop {
            let mut command = std::process::Command::new("pw-mon");
            command.args(["--no-colors", "--hide-props", "--hide-params"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
            unsafe { command.pre_exec(|| { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM); Ok(()) }) };
            if let Ok(mut child) = command.spawn() {
                if let Some(out) = child.stdout.take() {
                    SOUND_HEARD.store(true, Ordering::Relaxed);
                    // Clients ignored: they come and go, including each `wpctl` call.
                    let mut what = false;
                    for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        let line = line.trim();
                        if matches!(line, "added:" | "changed:" | "removed:") {
                            what = true;
                        } else if what && line.starts_with("type:") {
                            what = false;
                            if line.contains("Interface:Node") || line.contains("Interface:Metadata") || line.contains("Interface:Device") {
                                SOUND_ASKED.store(true, Ordering::Relaxed);
                            }
                            if line.contains("Interface:Node") {
                                CAPTURE_ASKED.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            SOUND_HEARD.store(false, Ordering::Relaxed);
            // Retry after 30 s, polling meanwhile.
            std::thread::sleep(Duration::from_secs(30));
        }
    });
}

/// Battery and sound reads can be slow.
pub fn sampling() -> Arc<Mutex<Sample>> {
    let shared = Arc::new(Mutex::new(Sample::default()));
    let filling = shared.clone();
    hear_sound();
    hear_cameras();
    std::thread::spawn(move || {
        let mut busy = Busy::default();
        let mut now = Sample::default();
        let mut second = 0u32;
        let (mut streams_looking, mut cameras_open) = (Vec::new(), Vec::new());
        let mut said_capture = Capture::default();
        let (mut freshen_due, mut freshened) = (false, 0u32);
        loop {
            now.processor = busy.processor();
            now.memory = memory();
            // So meter panels open with history drawn.
            crate::meters::remember(now.processor, now.memory);
            let was = (now.online, now.sound);
            now.online = online();
            if second % 5 == 0 {
                now.battery = battery();
            }
            if second % 10 == 0 {
                now.update = crate::nami::os_versions().1.is_some();
            }
            let every = if SOUND_HEARD.load(Ordering::Relaxed) { SOUND_HEARD_EVERY } else { SOUND_EVERY };
            let asked = SOUND_ASKED.swap(false, Ordering::Relaxed);
            if second % every == 0 || asked {
                now.sound = sound();
            }
            // So Control Center opens current; at most every 3 seconds.
            freshen_due |= asked || (now.online, now.sound) != was;
            if freshen_due && second.wrapping_sub(freshened) >= 3 {
                (freshen_due, freshened) = (false, second);
                crate::controls::freshen();
            }
            // PipeWire streams, plus apps holding a camera open.
            let heard = SOUND_HEARD.load(Ordering::Relaxed);
            if CAPTURE_ASKED.swap(false, Ordering::Relaxed) || (!heard && second % CAPTURE_EVERY == 0) {
                (now.capture.microphone, streams_looking) = capturing();
            }
            // On inotify events, or every 5 s without inotify (60 s as a fallback).
            if CAMERA_ASKED.swap(false, Ordering::Relaxed) || second % (if CAMERAS_HEARD.load(Ordering::Relaxed) { 60 } else { 5 }) == 0 {
                cameras_open = cameras_in_use();
            }
            let mut camera = streams_looking.clone();
            for app in &cameras_open {
                if !camera.contains(app) {
                    camera.push(app.clone());
                }
            }
            now.capture.camera = camera;
            now.capture.viewers = viewers();
            if now.capture != said_capture {
                said_capture.clone_from(&now.capture);
                tell_in_use(&said_capture);
            }
            second = second.wrapping_add(1);
            if let Ok(mut shared) = filling.lock() {
                shared.clone_from(&now);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    shared
}

/// Excludes monitors of the output (recordings of playback, level meters).
pub fn capturing() -> (Vec<String>, Vec<String>) {
    let said = bounded::text("pw-dump", &["--no-colors"], Duration::from_secs(3));
    capturing_in(&said)
}

fn capturing_in(said: &str) -> (Vec<String>, Vec<String>) {
    let all: serde_json::Value = serde_json::from_str(said).unwrap_or_default();
    let (mut microphone, mut camera) = (Vec::new(), Vec::new());
    for object in all.as_array().into_iter().flatten() {
        let info = &object["info"];
        let props = &info["props"];
        let word = |k: &str| props[k].as_str().unwrap_or("");
        // PipeWire gives a string or bool.
        let of_the_sound_out = word("stream.capture.sink") == "true" || props["stream.capture.sink"] == true;
        if object["type"] != "PipeWire:Interface:Node" || info["state"] != "running" || of_the_sound_out {
            continue;
        }
        let list = match word("media.class") {
            "Stream/Input/Audio" => &mut microphone,
            "Stream/Input/Video" => &mut camera,
            _ => continue,
        };
        let name = [word("application.name"), word("application.process.binary"), word("node.name")].into_iter().find(|n| !n.is_empty()).unwrap_or("An app");
        let name = app_name(name);
        if !list.contains(&name) {
            list.push(name);
        }
    }
    (microphone, camera)
}

/// One line per app in `$XDG_RUNTIME_DIR/nami-in-use`; no file when none.
fn tell_in_use(capture: &Capture) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let file = std::path::Path::new(&dir).join("nami-in-use");
    if !capture.any() {
        let _ = fs::remove_file(file);
        return;
    }
    let lines: String = capture.microphone.iter().map(|a| format!("microphone\t{a}\n")).chain(capture.camera.iter().map(|a| format!("camera\t{a}\n"))).collect();
    let _ = fs::write(file, lines);
}

/// From namios-screen-sharing's screen-sharing service; one address per line.
fn viewers() -> Vec<String> {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return Vec::new() };
    fs::read_to_string(std::path::Path::new(&dir).join("nami-screen-sharing")).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| l.trim_start_matches("::ffff:").to_string()).collect()
}

/// Strips `.` prefix and `-wrapped`.
fn app_name(name: &str) -> String {
    let name = name.trim_start_matches('.').trim_end_matches("-wrapped");
    let mut letters = name.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

static CAMERA_ASKED: AtomicBool = AtomicBool::new(true);
static CAMERAS_HEARD: AtomicBool = AtomicBool::new(false);

/// So camera use is re-checked on change instead of scanning every process's fds.
fn hear_cameras() {
    use std::os::unix::ffi::OsStrExt;
    std::thread::spawn(|| {
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let watch = |path: &std::path::Path, what: u32| match std::ffi::CString::new(path.as_os_str().as_bytes()) {
            Ok(path) => unsafe { libc::inotify_add_watch(fd, path.as_ptr(), what) },
            Err(_) => -1,
        };
        let camera = |name: &[u8]| name.starts_with(b"video");
        let using = libc::IN_OPEN | libc::IN_CLOSE_WRITE | libc::IN_CLOSE_NOWRITE;
        let dev = watch(std::path::Path::new("/dev"), libc::IN_CREATE | libc::IN_DELETE);
        if dev < 0 {
            unsafe { libc::close(fd) };
            return;
        }
        for entry in fs::read_dir("/dev").into_iter().flatten().flatten() {
            if camera(entry.file_name().as_bytes()) {
                watch(&entry.path(), using);
            }
        }
        CAMERAS_HEARD.store(true, Ordering::Relaxed);
        CAMERA_ASKED.store(true, Ordering::Relaxed);
        let mut said = [0u8; 4096];
        loop {
            let n = unsafe { libc::read(fd, said.as_mut_ptr().cast(), said.len()) };
            if n <= 0 {
                break;
            }
            for (wd, mask, name) in inotify_events(&said[..n as usize]) {
                if wd != dev {
                    CAMERA_ASKED.store(true, Ordering::Relaxed);
                } else if camera(name) {
                    if mask & libc::IN_CREATE != 0 {
                        watch(&std::path::Path::new("/dev").join(std::ffi::OsStr::from_bytes(name)), using);
                    }
                    CAMERA_ASKED.store(true, Ordering::Relaxed);
                }
            }
        }
        CAMERAS_HEARD.store(false, Ordering::Relaxed);
        unsafe { libc::close(fd) };
    });
}

/// The name is empty for a watch on a file itself.
fn inotify_events(said: &[u8]) -> Vec<(i32, u32, &[u8])> {
    let mut events = Vec::new();
    let mut at = 0;
    while at + 16 <= said.len() {
        let word = |i: usize| u32::from_ne_bytes([said[at + i], said[at + i + 1], said[at + i + 2], said[at + i + 3]]);
        let (wd, mask, len) = (word(0) as i32, word(4), word(12) as usize);
        let name = said.get(at + 16..at + 16 + len).unwrap_or_default();
        events.push((wd, mask, &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())]));
        at += 16 + len;
    }
    events
}

/// Most apps open cameras directly, not through PipeWire.
fn cameras_in_use() -> Vec<String> {
    let cameras: Vec<std::path::PathBuf> = fs::read_dir("/dev").into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("video"))).collect();
    if cameras.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !entry.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        // Other users' processes are unreadable anyway.
        let Ok(fds) = fs::read_dir(entry.path().join("fd")) else { continue };
        if fds.flatten().any(|fd| fs::read_link(fd.path()).is_ok_and(|to| cameras.contains(&to))) {
            let name = app_name(fs::read_to_string(entry.path().join("comm")).unwrap_or_default().trim());
            if !name.is_empty() && !found.contains(&name) {
                found.push(name);
            }
        }
    }
    found
}

pub fn say(title: &str, body: &str) {
    eprintln!("nami-desktop: {title}: {body}");
    bounded::go(std::process::Command::new("notify-send").args(["-a", "Desktop", "-i", "dialog-warning", "--", title, body]).stderr(std::process::Stdio::null()));
}

#[cfg(test)]
mod tests {

    #[test]
    fn dates_in_the_order_the_locale_writes_them() {
        assert!(super::month_first_in("en_US.UTF-8"));
        assert!(super::month_first_in("en_CA.UTF-8"));
        assert!(!super::month_first_in("en_GB.UTF-8"));
        assert!(!super::month_first_in("fr_CA.UTF-8"));
        assert!(!super::month_first_in("da_DK.UTF-8"));
        assert!(!super::month_first_in("C.UTF-8"));
    }
    use super::*;

    #[test]
    fn inotify_says_what_and_where() {
        let mut said = Vec::new();
        for (wd, mask, name) in [(1i32, libc::IN_CREATE, &b"video0"[..]), (2, libc::IN_OPEN, b"")] {
            let len = if name.is_empty() { 0 } else { 16 };
            said.extend(wd.to_ne_bytes());
            said.extend(mask.to_ne_bytes());
            said.extend(0u32.to_ne_bytes());
            said.extend((len as u32).to_ne_bytes());
            let mut padded = name.to_vec();
            padded.resize(len, 0);
            said.extend(padded);
        }
        assert_eq!(inotify_events(&said), vec![(1, libc::IN_CREATE, &b"video0"[..]), (2, libc::IN_OPEN, &b""[..])]);
    }

    #[test]
    fn a_bluetooth_address_there_and_back() {
        assert_eq!(address_bytes("12:34:56:78:9A:BC"), Some([0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]));
        assert_eq!(address_said([0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]), "12:34:56:78:9A:BC");
        assert_eq!(address_bytes("2C:76:00"), None);
        assert_eq!(address_bytes("speakers"), None);
    }

    #[test]
    fn online_is_a_default_route_out() {
        let v4 = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
                  enp1s0\t00000000\t0202000A\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
                  enp1s0\t0002000A\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n\
                  wlan0\t0000A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        let v6 = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000001 00000000 00000003 wlp2s0\n\
                  00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200200       lo\n\
                  fe800000000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001 enp1s0\n";
        assert_eq!(default_routes(v4, v6), vec!["enp1s0".to_string(), "wlp2s0".to_string()]);
        assert!(default_routes("Iface\tDestination\n", "fe800000000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001 enp1s0\n").is_empty());
    }

    #[test]
    fn capturing_is_running_streams_in_not_what_is_played() {
        let said = r#"[
          {"id": 40, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "application.name": "pw-record"}}},
          {"id": 41, "type": "PipeWire:Interface:Node", "info": {"state": "idle", "props": {"media.class": "Stream/Input/Audio", "application.name": "Firefox"}}},
          {"id": 42, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "application.name": "Meter", "stream.capture.sink": "true"}}},
          {"id": 47, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "application.name": "namiOS", "stream.capture.sink": true}}},
          {"id": 43, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "application.name": "Music"}}},
          {"id": 44, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Video", "application.process.binary": ".zoom-wrapped"}}},
          {"id": 45, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "application.name": "pw-record"}}},
          {"id": 46, "type": "PipeWire:Interface:Client", "info": {"props": {}}}
        ]"#;
        assert_eq!(capturing_in(said), (vec!["Pw-record".to_string()], vec!["Zoom".to_string()]));
        assert_eq!(capturing_in(""), (vec![], vec![]));
    }
}
