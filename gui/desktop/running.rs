//! Background helpers driven by the settings: swayidle, cliphist, wlsunset, logind inhibitors,
//! low battery, quiet-hours CPU limit, drive automount and sunrise/sunset appearance. Runs on
//! its own thread, woken by settings changes and kernel uevents.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::bounded;
use crate::newer;
use crate::settings::Settings;

#[derive(Default)]
struct Held {
    line: Vec<String>,
    child: Option<Child>,
    started: Option<Instant>,
    not_before: Option<Instant>,
    said: bool,
}

fn what_goes(program: &str) -> &'static str {
    match program {
        "swayidle" => "The screen won't lock or turn off automatically.",
        "wl-paste" => "Clipboard history won't be saved.",
        "wlsunset" => "Night Light won't make the screen warmer.",
        "systemd-inhibit" => "The computer may go to sleep automatically.",
        _ => "",
    }
}

impl Held {
    fn keep(&mut self, line: Vec<String>) {
        // Never spawned counts as stopped: the program may be installed later.
        let stopped = self.child.as_mut().map_or(!self.line.is_empty(), |c| !matches!(c.try_wait(), Ok(None)));
        let changed = line != self.line;
        if !changed && !stopped {
            return;
        }
        if changed {
            (self.not_before, self.said) = (None, false);
        } else {
            if self.started.is_some_and(|at| at.elapsed() < Duration::from_secs(10)) && self.not_before.is_none() {
                self.not_before = Some(Instant::now() + Duration::from_secs(60));
                if !self.said {
                    self.said = true;
                    let program = self.line.first().map_or("", String::as_str);
                    crate::system::say(&format!("{program} keeps quitting"), what_goes(program));
                }
            }
            if self.not_before.is_some_and(|at| Instant::now() < at) {
                return;
            }
            self.not_before = None;
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.line = line;
        if let Some((program, args)) = self.line.split_first() {
            self.started = Some(Instant::now());
            match Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(child) => self.child = Some(child),
                Err(e) if !self.said => {
                    self.said = true;
                    crate::system::say(&format!("Couldn't start {program}"), &format!("{e}. {}", what_goes(program)));
                }
                Err(_) => {}
            }
        }
    }
}

pub fn minute_of_day() -> u32 {
    let tm = crate::system::local_now();
    (tm.tm_hour * 60 + tm.tm_min) as u32
}

/// Minutes of the day; the range may wrap past midnight.
pub fn within(now: u32, from: u32, until: u32) -> bool {
    if from <= until { (from..until).contains(&now) } else { now >= from || now < until }
}

fn sun_times(north: f64, east: f64) -> Option<(u32, u32)> {
    let tm = crate::system::local_now();
    let offset = tm.tm_gmtoff as f64 / 60.;
    sun_on(tm.tm_yday as f64 + 1., north, east, offset)
}

/// Local minutes, `offset` in minutes (NOAA approximation). `None` during polar day or night.
fn sun_on(day: f64, north: f64, east: f64, offset: f64) -> Option<(u32, u32)> {
    let year = 2. * std::f64::consts::PI / 365. * (day - 1.);
    let equation = 229.18 * (0.000075 + 0.001868 * year.cos() - 0.032077 * year.sin() - 0.014615 * (2. * year).cos() - 0.040849 * (2. * year).sin());
    let tilt = 0.006918 - 0.399912 * year.cos() + 0.070257 * year.sin() - 0.006758 * (2. * year).cos() + 0.000907 * (2. * year).sin() - 0.002697 * (3. * year).cos() + 0.00148 * (3. * year).sin();
    let lat = north.to_radians();
    let cos_hour = (90.833_f64.to_radians().cos() - lat.sin() * tilt.sin()) / (lat.cos() * tilt.cos());
    if !(-1.0..=1.0).contains(&cos_hour) {
        return None;
    }
    let hour = cos_hour.acos().to_degrees();
    let at = |angle: f64| (720. - 4. * (east + angle) - equation + offset).rem_euclid(1440.) as u32;
    Some((at(hour), at(-hour)))
}

pub(crate) fn quiet_percent(p: &crate::settings::Power, now: u32) -> u32 {
    let inside = within(now, p.quiet_from, p.quiet_until);
    match p.quiet.as_str() {
        "always" => p.quiet_percent,
        "hours" if inside => p.quiet_percent,
        _ => 100,
    }
}

#[derive(Default)]
pub struct Running {
    started: bool,
    away: Held,
    copied: Held,
    night: Held,
    lid: Held,
    awake: Held,
    /// Closed with no other screen. `None` until checked, so starting up docked isn't closing it.
    lid_dark: Option<bool>,
    /// So an ejected drive isn't mounted again while still present.
    drives: std::collections::HashSet<String>,
    partitions_at: Option<Instant>,
    lsblk_at: Option<Instant>,
    partitions: String,
    drives_soon: u32,
    sun_dark: Option<bool>,
    processor: Option<u32>,
    warned: u32,
    saver_from: Option<String>,
    emptied: bool,
}

/// In the runtime dir: survives a desktop restart, not a new login.
fn awake_marker() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, std::path::PathBuf::from).join("nami-keep-awake")
}

pub fn awake() -> bool {
    awake_marker().exists()
}

pub fn set_awake(on: bool) {
    if on {
        let _ = std::fs::write(awake_marker(), "");
    } else {
        let _ = std::fs::remove_file(awake_marker());
    }
    wake();
}

/// Keep awake: no timeouts, but it still locks on request and before sleep.
/// (`nami-desktop lock` runs the lock screen the desktop has, whichever package's.)
fn away_line(s: &Settings, awake: bool) -> Vec<String> {
    let power = &s.power;
    let (screen, sleep) = if awake {
        (None, None)
    } else if crate::battery::on_battery() {
        (power.battery_screen_off, power.battery_sleep)
    } else {
        (power.screen_off, power.sleep)
    };
    let mut line = vec!["swayidle".to_string(), "-w".to_string()];
    let mut when = |minutes: Option<u64>, what: &str| {
        if let Some(minutes) = minutes {
            line.extend(["timeout".to_string(), (minutes * 60).to_string(), what.to_string()]);
        }
    };
    when(if power.lock_with_screen { screen } else { None }, "nami-desktop lock");
    when(screen, "niri msg action power-off-monitors");
    when(sleep, "systemctl suspend");
    // An update's desktop takes this one's place while nobody's looking (newer.rs), before it locks.
    let quiet = screen.map_or(newer::QUIET, |m| newer::QUIET.min(m * 30));
    if crate::roles::others_shell().is_none() {
        line.splice(2..2, ["timeout".to_string(), quiet.to_string(), "nami-desktop newer".to_string()]);
    }
    // Only with an idlehint does swayidle follow logind's idle inhibitors (systemd-inhibit
    // --what=idle, as an installation holds one): without it, it ignores them.
    if !awake {
        line.extend(["idlehint".to_string(), "600".to_string()]);
    }
    line.extend(["lock".to_string(), "nami-desktop lock".to_string()]);
    if power.lock_on_sleep {
        line.extend(["before-sleep".to_string(), "nami-desktop lock".to_string()]);
    }
    line
}

fn copied_line(s: &Settings) -> Vec<String> {
    // (The history is our shell's, as is what shows it.)
    if s.clipboard_items == 0 || crate::roles::others_shell().is_some() {
        return Vec::new();
    }
    ["wl-paste", "--watch", "cliphist", "-max-items", &s.clipboard_items.to_string(), "store"].map(String::from).to_vec()
}

/// From zone.tab (e.g. +5540+01235).
pub fn whereabouts() -> Option<(f64, f64)> {
    // Called every second: re-read only when /etc/localtime changes.
    static KNOWN: std::sync::Mutex<Option<(std::path::PathBuf, Option<(f64, f64)>)>> = std::sync::Mutex::new(None);
    let link = std::fs::read_link("/etc/localtime").ok()?;
    let mut known = KNOWN.lock().ok()?;
    if known.as_ref().is_none_or(|k| k.0 != link) {
        *known = Some((link.clone(), look_up_whereabouts(&link.to_string_lossy())));
    }
    known.as_ref().and_then(|k| k.1)
}

fn look_up_whereabouts(link: &str) -> Option<(f64, f64)> {
    let zone = link.split("zoneinfo/").nth(1)?.to_string();
    let dirs = std::env::var("TZDIR").into_iter().chain(["/etc/zoneinfo".to_string(), "/usr/share/zoneinfo".to_string()]);
    let tab = dirs.filter_map(|d| std::fs::read_to_string(format!("{d}/zone.tab")).ok()).next()?;
    let at = tab.lines().filter(|l| !l.starts_with('#')).find(|l| l.split('\t').nth(2) == Some(&zone))?.split('\t').nth(1)?.to_string();
    let split = at.get(1..)?.find(['+', '-'])? + 1;
    let degrees = |part: &str, digits: usize| -> Option<f64> {
        let sign = if part.starts_with('-') { -1. } else { 1. };
        let whole: f64 = part.get(1..1 + digits)?.parse().ok()?;
        let minutes: f64 = part.get(1 + digits..3 + digits)?.parse().ok()?;
        Some(sign * (whole + minutes / 60.))
    };
    Some((degrees(&at[..split], 2)?, degrees(&at[split..], 3)?))
}

fn night_line(s: &Settings) -> Vec<String> {
    let warm = s.night_warmth;
    let when = if crate::focus::sleeping(s) { "always" } else { s.night.as_str() };
    let line: Vec<String> = match when {
        "always" => ["wlsunset", "-t", &warm.to_string(), "-T", &(warm + 1).to_string(), "-S", "00:00", "-s", "23:59"].map(String::from).to_vec(),
        "sunset" => match whereabouts() {
            Some((north, east)) => ["wlsunset", "-l", &north.to_string(), "-L", &east.to_string(), "-t", &warm.to_string()].map(String::from).to_vec(),
            None => ["wlsunset", "-S", "07:00", "-s", "20:00", "-t", &warm.to_string()].map(String::from).to_vec(),
        },
        _ => Vec::new(),
    };
    line
}

/// Returns whether to switch to power-saver, and the systemctl verb to run at 3% or below.
fn low_battery(percent: u32, saver: bool, always: bool, critical: &str) -> (bool, Option<&'static str>) {
    let how = match critical {
        "off" => Some("poweroff"),
        "nothing" => None,
        _ => Some("suspend"),
    };
    (always || (saver && percent < 20), how.filter(|_| percent <= 3))
}

fn battery_warning(percent: u32, warned: u32) -> Option<(u32, &'static str)> {
    let (at, urgency) = [(5, "critical"), (15, "normal")].into_iter().find(|(at, _)| percent <= *at)?;
    (warned == 0 || warned > at).then_some((at, urgency))
}

impl Running {
    fn battery(&mut self, s: &Settings) {
        let Some(battery) = crate::system::battery() else { return };
        // Plugged in but held (e.g. at 80%): nothing to warn about.
        if battery.charging || !crate::battery::on_battery() {
            self.warned = 0;
            self.emptied = false;
            if let Some(mode) = self.saver_from.take() {
                bounded::go(Command::new("powerprofilesctl").args(["set", &mode]));
            }
            return;
        }
        let (saver, critical) = low_battery(battery.percent, s.low_battery_saver, s.battery_saver, &s.critical_battery);
        if saver && self.saver_from.is_none() {
            let now = bounded::text("powerprofilesctl", &["get"], Duration::from_secs(2)).trim().to_string();
            if !now.is_empty() && now != "power-saver" {
                bounded::go(Command::new("powerprofilesctl").args(["set", "power-saver"]));
                self.saver_from = Some(now);
            }
        }
        if let Some(how) = critical.filter(|_| !self.emptied) {
            self.emptied = true;
            bounded::go(Command::new("systemctl").arg(how));
        }
        if let Some((at, urgency)) = battery_warning(battery.percent, self.warned) {
            self.warned = at;
            bounded::go(Command::new("notify-send").args(["-a", "Battery", "-i", "battery-low", "-u", urgency, "--", "Low Battery", &format!("{}% remaining. Connect to power soon.", battery.percent)]));
        }
    }

    /// `drive`: the kernel reported a block device change.
    fn keep(&mut self, s: &Settings, drive: bool) {
        if !self.started {
            self.started = true;
            let me = unsafe { libc::getuid() }.to_string();
            let leave = |how: &str, what: &str| bounded::text("pkill", &["-u", &me, how, what], Duration::from_secs(2));
            leave("-x", "swayidle");
            leave("-x", "wlsunset");
            leave("-f", "^wl-paste --watch cliphist");
            leave("-f", "^systemd-inhibit --what=handle-lid-switch --who=namiOS");
            leave("-f", "^systemd-inhibit --what=idle --who=namiOS");
        }
        let awake = awake();
        self.away.keep(away_line(s, awake));
        self.awake.keep(if awake { ["systemd-inhibit", "--what=idle", "--who=namiOS", "--why=Keep awake is on", "--mode=block", "sleep", "infinity"].map(String::from).to_vec() } else { Vec::new() });
        self.copied.keep(copied_line(s));
        self.night.keep(night_line(s));
        self.battery(s);
        self.lid(s);
        self.quiet(s);
        self.drives(drive);
        self.sun(s);
    }

    fn every(&self, s: Option<&Settings>, heard: bool) -> Duration {
        let lid = s.is_some_and(|s| s.lid != "sleep") && self.lid.child.is_some();
        if lid || crate::power::guarding() || !heard {
            Duration::from_secs(1)
        } else if self.drives_soon > 0 {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(5)
        }
    }

    fn sun(&mut self, s: &Settings) {
        if s.look.as_deref() != Some("auto") {
            self.sun_dark = None;
            return;
        }
        let (rise, set) = whereabouts().and_then(|(north, east)| sun_times(north, east)).unwrap_or((7 * 60, 19 * 60));
        let dark = !within(minute_of_day(), rise, set);
        if self.sun_dark != Some(dark) {
            self.sun_dark = Some(dark);
            crate::controls::set_dark(dark);
        }
    }

    /// lsblk is a process per call, so it runs only after a block uevent or a /proc/partitions
    /// change, plus a few follow-ups while a new drive shows its filesystem.
    fn drives(&mut self, told: bool) {
        let heard = UEVENTS.load(Ordering::Relaxed);
        let since = |at: Option<Instant>| at.map_or(Duration::MAX, |at| at.elapsed());
        if told || !heard || since(self.partitions_at) >= Duration::from_secs(60) {
            self.partitions_at = Some(Instant::now());
            let partitions = std::fs::read_to_string("/proc/partitions").unwrap_or_default();
            if told || partitions != self.partitions {
                self.partitions = partitions;
                self.drives_soon = 5;
            }
        }
        let now_and_then = !heard && since(self.lsblk_at) >= Duration::from_secs(30);
        if self.drives_soon == 0 && !now_and_then && self.lsblk_at.is_some() {
            return;
        }
        if since(self.lsblk_at) < Duration::from_secs(2) {
            return;
        }
        self.lsblk_at = Some(Instant::now());
        self.drives_soon = self.drives_soon.saturating_sub(1);
        let out = bounded::output(Command::new("lsblk").args(["-J", "-o", "PATH,HOTPLUG,RM,FSTYPE,MOUNTPOINT,LABEL,TYPE"]), Duration::from_secs(5));
        let Some(said) = out.map(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap_or_default()) else { return };
        // The bool: encrypted and still locked (Files asks for its password).
        fn each(list: &serde_json::Value, found: &mut Vec<(String, String, bool)>, there: &mut Vec<String>) {
            for d in list.as_array().into_iter().flatten() {
                let flag = |k: &str| d[k].as_bool().unwrap_or(false) || d[k].as_str() == Some("1");
                there.extend(d["path"].as_str().map(str::to_string));
                let locked = d["fstype"] == "crypto_LUKS" && d["children"].as_array().is_none_or(|c| c.is_empty());
                if (flag("hotplug") || flag("rm")) && d["fstype"].is_string() && d["fstype"] != "swap" && (d["fstype"] != "crypto_LUKS" || locked) && d["mountpoint"].is_null() {
                    if let Some(path) = d["path"].as_str() {
                        found.push((path.to_string(), d["label"].as_str().unwrap_or("A drive").to_string(), locked));
                    }
                }
                each(&d["children"], found, there);
            }
        }
        let (mut found, mut there) = (Vec::new(), Vec::new());
        each(&said["blockdevices"], &mut found, &mut there);
        // No lsblk output: assume nothing removed.
        if said["blockdevices"].is_array() {
            self.drives.retain(|d| there.contains(d));
        }
        for (path, label, locked) in found {
            if self.drives.insert(path.clone()) {
                std::thread::spawn(move || {
                    let tell = |said: &str| {
                        bounded::go(Command::new("notify-send").args(["-a", "Files", "-i", "drive-removable-media", "--", &label, said]));
                    };
                    // Never silent: a locked drive and one that won't open are said too.
                    if locked {
                        return tell("This drive is encrypted. Open it in Files to enter its password.");
                    }
                    let mounted = bounded::output(Command::new("udisksctl").args(["mount", "--no-user-interaction", "-b", &path]), Duration::from_secs(60)).is_some_and(|o| o.status.success());
                    tell(if mounted { "Ready to use in Files." } else { "This drive couldn't be opened. Its format may not be supported." });
                });
            }
        }
    }

    fn quiet(&mut self, s: &Settings) {
        let wanted = quiet_percent(&s.power, minute_of_day());
        let was = match self.processor {
            Some(was) => was,
            None => bounded::text("/etc/namios/cpu-limit", &["status"], Duration::from_secs(2)).trim().parse().unwrap_or(100),
        };
        self.processor = Some(wanted);
        if wanted != was {
            // Off this thread: polkit may ask for a password.
            std::thread::spawn(move || {
                bounded::text("/run/wrappers/bin/pkexec", &["/etc/namios/cpu-limit", &wanted.to_string()], Duration::from_secs(120));
            });
        }
    }

    fn lid(&mut self, s: &Settings) {
        let lids: Vec<_> = std::fs::read_dir("/proc/acpi/button/lid").into_iter().flatten().flatten().map(|l| l.path().join("state")).collect();
        let mine = s.lid != "sleep" && !lids.is_empty();
        self.lid.keep(if mine { ["systemd-inhibit", "--what=handle-lid-switch", "--who=namiOS", "--why=The lid is set in Settings", "--mode=block", "sleep", "infinity"].map(String::from).to_vec() } else { Vec::new() });
        let closed = lids.iter().any(|l| std::fs::read_to_string(l).is_ok_and(|t| t.contains("closed")));
        // With another screen only this one turns off; logind ignores a docked lid itself.
        let dark = closed && !another_screen();
        if mine && s.lid == "screen" && self.lid_dark == Some(!dark) {
            if dark && s.power.lock_with_screen {
                crate::power::lock();
            }
            // Opening the lid isn't input, so niri wouldn't power the screen on by itself.
            let action = if dark { "power-off-monitors" } else { "power-on-monitors" };
            std::thread::spawn(move || bounded::text("niri", &["msg", "action", action], Duration::from_secs(2)));
        }
        self.lid_dark = Some(dark);
    }
}

pub fn another_screen() -> bool {
    std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().any(|c| {
        external(&c.file_name().to_string_lossy()) && std::fs::read_to_string(c.path().join("status")).is_ok_and(|t| t.trim() == "connected")
    })
}

fn external(connector: &str) -> bool {
    let Some((card, socket)) = connector.split_once('-') else { return false };
    card.starts_with("card") && !["eDP", "LVDS", "DSI", "Writeback"].iter().any(|own| socket.starts_with(own))
}

static FOLLOWING: Mutex<Option<Settings>> = Mutex::new(None);

pub fn follow(s: &Settings) {
    if let Ok(mut following) = FOLLOWING.lock() {
        *following = Some(s.clone());
    }
    wake();
}

static WAKE: (Mutex<bool>, std::sync::Condvar) = (Mutex::new(false), std::sync::Condvar::new());
static DRIVE: AtomicBool = AtomicBool::new(false);
static UEVENTS: AtomicBool = AtomicBool::new(false);

pub fn wake() {
    if let Ok(mut woken) = WAKE.0.lock() {
        *woken = true;
        WAKE.1.notify_one();
    }
}

fn sleep(wait: Duration) {
    let Ok(woken) = WAKE.0.lock() else { return std::thread::sleep(wait) };
    if let Ok((mut woken, _)) = WAKE.1.wait_timeout_while(woken, wait, |woken| !*woken) {
        *woken = false;
    }
}

/// Kernel uevents are readable by any user, so changes are handled without polling.
fn hear_kernel() {
    std::thread::spawn(|| {
        let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::NETLINK_KOBJECT_UEVENT) };
        if fd < 0 {
            return;
        }
        let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        address.nl_groups = 1;
        if unsafe { libc::bind(fd, (&raw const address).cast(), std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t) } != 0 {
            unsafe { libc::close(fd) };
            return;
        }
        UEVENTS.store(true, Ordering::Relaxed);
        let mut said = vec![0u8; 16 * 1024];
        loop {
            let n = unsafe { libc::recv(fd, said.as_mut_ptr().cast(), said.len(), 0) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                // ENOBUFS: events were dropped, so check anyway.
                DRIVE.store(true, Ordering::Relaxed);
                wake();
                continue;
            }
            match uevent_of(&said[..n as usize]) {
                Some(Uevent::Drive) => {
                    DRIVE.store(true, Ordering::Relaxed);
                    wake();
                }
                Some(Uevent::Power) => wake(),
                None => {}
            }
        }
    });
}

#[derive(Debug, PartialEq)]
enum Uevent {
    Drive,
    Power,
}

fn uevent_of(said: &[u8]) -> Option<Uevent> {
    said.split(|b| *b == 0).find_map(|field| match field {
        b"SUBSYSTEM=block" => Some(Uevent::Drive),
        b"SUBSYSTEM=power_supply" => Some(Uevent::Power),
        _ => None,
    })
}

pub fn start() {
    hear_kernel();
    std::thread::spawn(|| {
        let mut running = Running::default();
        crate::power::find_lock();
        crate::power::guard_sleep();
        loop {
            let now = FOLLOWING.lock().ok().and_then(|f| f.clone());
            if let Some(now) = &now {
                running.keep(now, DRIVE.swap(false, Ordering::Relaxed));
            }
            crate::power::keep_locked();
            sleep(running.every(now.as_ref(), UEVENTS.load(Ordering::Relaxed)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Uevent, away_line, battery_warning, external, low_battery, sun_on, uevent_of, within};

    #[test]
    fn the_kernel_says_a_drive_or_the_plug() {
        assert_eq!(uevent_of(b"add@/devices/pci0000:00/usb1/1-1/block/sdb\0ACTION=add\0SUBSYSTEM=block\0DEVNAME=sdb\0"), Some(Uevent::Drive));
        assert_eq!(uevent_of(b"change@/devices/LNXSYSTM:00/ACPI0003:00/power_supply/AC\0ACTION=change\0SUBSYSTEM=power_supply\0"), Some(Uevent::Power));
        assert_eq!(uevent_of(b"change@/devices/virtual/net/wlan0\0ACTION=change\0SUBSYSTEM=net\0"), None);
        assert_eq!(uevent_of(b"add@/x\0SUBSYSTEM=blockish\0"), None);
    }

    #[test]
    fn as_it_starts_closing_the_lid_sleeps_and_it_wakes_locked() {
        let s = crate::settings::of_text("").unwrap();
        assert_eq!(s.lid, "sleep");
        assert!(away_line(&s, false).join(" ").contains("before-sleep nami-desktop lock"));
    }

    #[test]
    fn another_screen_is_one_of_its_own() {
        assert!(external("card1-HDMI-A-1") && external("card0-DP-2") && external("card1-Virtual-1"));
        assert!(!external("card1-eDP-1") && !external("card0-LVDS-1") && !external("card0-DSI-1") && !external("card0-Writeback-1"));
        assert!(!external("card1") && !external("renderD128") && !external("version"));
    }

    #[test]
    fn kept_awake_nothing_goes_off_by_itself() {
        let mut s = crate::settings::of_text("").unwrap();
        (s.power.screen_off, s.power.sleep) = (Some(10), Some(30));
        (s.power.battery_screen_off, s.power.battery_sleep) = (Some(10), Some(30));
        let line = away_line(&s, false).join(" ");
        assert!(line.contains("timeout 600 nami-desktop lock") && line.contains("timeout 1800 systemctl suspend"), "{line}");
        assert!(line.contains(" idlehint 600"), "follows logind's idle inhibitors: {line}");
        let line = away_line(&s, true).join(" ");
        assert!(line.contains("timeout 180 nami-desktop newer") && line.matches("timeout").count() == 1, "{line}");
        assert!(line.contains("lock nami-desktop lock") && line.contains("before-sleep nami-desktop lock"), "{line}");
    }

    #[test]
    fn a_low_battery_saves_and_a_nearly_empty_one_sleeps() {
        assert_eq!(low_battery(50, true, false, "sleep"), (false, None));
        assert_eq!(low_battery(19, true, false, "sleep"), (true, None));
        assert_eq!(low_battery(19, false, false, "sleep"), (false, None));
        assert_eq!(low_battery(3, true, false, "sleep"), (true, Some("suspend")));
        assert_eq!(low_battery(2, true, false, "off"), (true, Some("poweroff")));
        assert_eq!(low_battery(1, true, false, "nothing"), (true, None));
        assert_eq!(low_battery(90, false, true, "sleep"), (true, None));
    }

    #[test]
    fn the_battery_warns_once_at_each_step() {
        assert_eq!(battery_warning(50, 0), None);
        assert_eq!(battery_warning(15, 0).map(|w| w.0), Some(15));
        assert_eq!(battery_warning(12, 15), None);
        assert_eq!(battery_warning(5, 15).map(|w| w.0), Some(5));
        assert_eq!(battery_warning(4, 5), None);
        assert_eq!(battery_warning(3, 0).map(|w| w.0), Some(5));
    }

    #[test]
    fn hours_over_midnight() {
        assert!(within(23 * 60, 22 * 60, 7 * 60));
        assert!(within(60, 22 * 60, 7 * 60));
        assert!(!within(12 * 60, 22 * 60, 7 * 60));
        assert!(within(12 * 60, 9 * 60, 17 * 60));
    }

    #[test]
    fn the_sun() {
        // New York, 21 June (UTC-4): sunrise about 5:25, sunset about 20:30.
        let (rise, set) = sun_on(172., 40.71, -74.0, -240.).unwrap();
        assert!((rise as i32 - 325).abs() < 10, "{rise}");
        assert!((set as i32 - 1230).abs() < 10, "{set}");
        assert!(sun_on(172., 69.65, 18.96, 120.).is_none());
    }
}
