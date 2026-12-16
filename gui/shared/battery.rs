//! The computer's battery from /sys/class/power_supply: charge, draw, health, history, app use.
//! Scope "Device" supplies (mice, headsets) are ignored so a desktop isn't "on battery".

use std::path::{Path, PathBuf};

const SUPPLIES: &str = "/sys/class/power_supply";

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default().trim().to_string()
}

/// Sorted so BAT0 comes before BAT1.
fn supplies(root: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|s| s.path()).filter(|s| read(s, "scope") != "Device").collect();
    all.sort();
    all
}

fn own_in(root: &Path) -> Option<PathBuf> {
    supplies(root).into_iter().find(|s| read(s, "type") == "Battery")
}

fn on_battery_in(root: &Path) -> bool {
    let all = supplies(root);
    all.iter().any(|s| read(s, "type") == "Battery") && !all.iter().any(|s| matches!(read(s, "type").as_str(), "Mains" | "USB") && read(s, "online") == "1")
}

/// Debug builds honour `NAMI_SUPPLIES`, to fake a battery for screenshots.
fn supplies_root() -> PathBuf {
    match std::env::var_os("NAMI_SUPPLIES").filter(|_| cfg!(debug_assertions)) {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(SUPPLIES),
    }
}

pub fn own() -> Option<PathBuf> {
    own_in(&supplies_root())
}

pub fn on_battery() -> bool {
    on_battery_in(&supplies_root())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub percent: u32,
    pub status: String,
    pub hours: Option<f64>,
}

pub fn now() -> Option<Now> {
    now_in(&own()?)
}

fn now_in(dir: &Path) -> Option<Now> {
    let number = |name: &str| read(dir, name).parse::<f64>().ok();
    let pair = |a: &str, b: &str| number(a).or_else(|| number(b));
    let (now, full, rate) = (pair("energy_now", "charge_now"), pair("energy_full", "charge_full"), pair("power_now", "current_now").map(f64::abs).filter(|r| *r > 0.));
    let percent = number("capacity").or_else(|| Some(now? * 100. / full.filter(|f| *f > 0.)?))?.round().clamp(0., 100.) as u32;
    let status = read(dir, "status");
    let seconds = |name: &str| number(name).filter(|s| *s > 0.).map(|s| s / 3600.);
    let hours = match status.as_str() {
        "Charging" => seconds("time_to_full_now").or_else(|| Some((full? - now?).max(0.) / rate?)),
        "Discharging" => seconds("time_to_empty_now").or_else(|| seconds("time_to_empty_avg")).or_else(|| Some(now? / rate?)),
        _ => None,
    };
    Some(Now { percent, status, hours })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    pub watts: f64,
    pub charging: bool,
}

/// `None` when none is charging or discharging, or no rate is reported.
pub fn draw() -> Option<Draw> {
    draw_in(&supplies_root())
}

fn draw_in(root: &Path) -> Option<Draw> {
    // power_now (µW) or current_now (µA) × voltage_now (µV); some firmware reports negatives.
    let each: Vec<(String, f64)> = supplies(root)
        .into_iter()
        .filter(|s| read(s, "type") == "Battery")
        .filter_map(|s| {
            let number = |name: &str| read(&s, name).parse::<f64>().ok();
            let watts = number("power_now").map(|p| p.abs() / 1e6).filter(|w| *w > 0.).or_else(|| Some(number("current_now")?.abs() * number("voltage_now")?.abs() / 1e12))?;
            Some((read(&s, "status"), watts))
        })
        .collect();
    // With two batteries, one may be idle.
    let charging = !each.iter().any(|(s, _)| s == "Discharging");
    let want = if charging { "Charging" } else { "Discharging" };
    let watts: f64 = each.iter().filter(|(s, _)| s == want).map(|(_, w)| w).sum();
    // Zero or above any laptop charger's output: not a real reading.
    (watts >= 0.05 && watts < 500.).then_some(Draw { watts, charging })
}

impl Draw {
    /// U+2212 minus; one decimal below 10 W.
    pub fn said(&self) -> String {
        let w = if self.watts < 9.95 { format!("{:.1} W", self.watts) } else { format!("{:.0} W", self.watts) };
        format!("{}{w}", if self.charging { '+' } else { '\u{2212}' })
    }
}

/// `None` for 0 or over 48 h: the rate is unreliable right after plugging in or out.
pub fn say_time(hours: f64) -> Option<String> {
    let minutes = (hours * 60.).round() as u32;
    if minutes == 0 || minutes > 48 * 60 {
        return None;
    }
    Some(match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    })
}

impl Now {
    pub fn said(&self) -> String {
        let time = self.hours.and_then(say_time);
        match self.status.as_str() {
            "Charging" => time.map_or("Charging".to_string(), |t| format!("Charging, {t} until full")),
            "Full" => "Fully charged".to_string(),
            "Discharging" => time.map_or("On battery".to_string(), |t| format!("On battery, about {t} left")),
            "Not charging" => "Plugged in, not charging".to_string(),
            _ => "Plugged in".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Health {
    /// Wh from energy_*, or mAh when only charge_* exists.
    pub full: f64,
    pub design: f64,
    pub unit: &'static str,
    pub percent: u32,
    pub cycles: Option<u32>,
    pub service: bool,
}

pub fn health() -> Option<Health> {
    health_in(&own()?)
}

fn health_in(dir: &Path) -> Option<Health> {
    let number = |name: &str| read(dir, name).parse::<f64>().ok().filter(|n| *n > 0.);
    let (full, design, unit) = match (number("energy_full"), number("energy_full_design")) {
        (Some(f), Some(d)) => (f / 1e6, d / 1e6, "Wh"),
        _ => (number("charge_full")? / 1e3, number("charge_full_design")? / 1e3, "mAh"),
    };
    // The kernel's test battery reports 0.1 mAh.
    if design < if unit == "Wh" { 1. } else { 10. } {
        return None;
    }
    let percent = (full * 100. / design).round().clamp(0., 100.) as u32;
    let cycles = number("cycle_count").map(|c| c as u32);
    let failing = matches!(read(dir, "health").as_str(), "Dead" | "Overheat" | "Over voltage" | "Unspecified failure" | "Over current" | "Calibration required");
    Some(Health { full, design, unit, percent, cycles, service: percent < 80 || failing })
}

impl Health {
    pub fn condition(&self) -> &'static str {
        if self.service { "Service Recommended" } else { "Normal" }
    }

    pub fn said(&self) -> String {
        match self.unit {
            "Wh" => format!("{:.1} Wh of {:.1} Wh when new", self.full, self.design),
            _ => format!("{:.0} mAh of {:.0} mAh when new", self.full, self.design),
        }
    }
}

// Charge history in ~/.local/state/nami/battery-history, merged with upower's (about a week).

pub const KEPT: i64 = 10 * 86400;
pub const EVERY: i64 = 600;
/// A longer gap means off, asleep or logged out: nothing drawn or counted across it.
const GAP: i64 = 3 * 3600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Doing {
    Charging,
    Discharging,
    Plugged,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub at: i64,
    pub percent: f32,
    pub doing: Doing,
}

fn state_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/state")).join("nami")
}

pub fn history_file() -> PathBuf {
    state_dir().join("battery-history")
}

pub fn apps_file() -> PathBuf {
    state_dir().join("battery-apps")
}

impl Doing {
    fn of_sysfs(status: &str) -> Doing {
        match status {
            "Charging" => Doing::Charging,
            "Discharging" => Doing::Discharging,
            _ => Doing::Plugged,
        }
    }

    fn letter(self) -> char {
        match self {
            Doing::Charging => 'c',
            Doing::Discharging => 'd',
            Doing::Plugged => 'p',
        }
    }

    fn of_letter(l: &str) -> Option<Doing> {
        Some(match l {
            "c" => Doing::Charging,
            "d" => Doing::Discharging,
            "p" => Doing::Plugged,
            _ => return None,
        })
    }
}

pub fn sample(at: i64) -> Option<Sample> {
    let now = now()?;
    Some(Sample { at, percent: now.percent as f32, doing: Doing::of_sysfs(&now.status) })
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `last` is the last written sample, kept by the caller.
pub fn record(last: &mut Option<Sample>) {
    let at = now_secs();
    let Some(s) = sample(at) else { return };
    if last.is_some_and(|l| at - l.at < EVERY && l.doing == s.doing) {
        return;
    }
    record_in(&history_file(), s);
    *last = Some(s);
}

fn record_in(file: &Path, s: Sample) {
    use std::io::Write;
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Prune once the file exceeds 64 KiB.
    if std::fs::metadata(file).is_ok_and(|m| m.len() > 64 * 1024) {
        let kept: String = read_history(file).into_iter().filter(|o| s.at - o.at <= KEPT).map(|o| line_of(&o)).collect();
        let _ = std::fs::write(file, kept);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = f.write_all(line_of(&s).as_bytes());
    }
}

fn line_of(s: &Sample) -> String {
    format!("{} {:.0} {}\n", s.at, s.percent, s.doing.letter())
}

pub fn read_history(file: &Path) -> Vec<Sample> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some(Sample { at: w.next()?.parse().ok()?, percent: w.next()?.parse().ok()?, doing: Doing::of_letter(w.next()?)? })
        })
        .collect()
}

/// Via D-Bus `GetHistory`: upower's files are root-only.
pub fn upower_history(span: i64) -> Vec<Sample> {
    let Some(name) = own().and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string())) else { return Vec::new() };
    let path = format!("/org/freedesktop/UPower/devices/battery_{name}");
    let out = std::process::Command::new("busctl")
        .args(["--system", "--json=short", "call", "org.freedesktop.UPower", &path, "org.freedesktop.UPower.Device", "GetHistory", "suu", "charge", &span.to_string(), "0"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    out.ok().filter(|o| o.status.success()).map(|o| upower_said(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// upower states: 1 charging, 2 discharging, 3 empty, 4 full, 5/6 pending charge/discharge.
fn upower_said(json: &str) -> Vec<Sample> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    v["data"][0]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let at = e[0].as_i64()?;
            let percent = e[1].as_f64()? as f32;
            let doing = match e[2].as_u64()? {
                1 => Doing::Charging,
                2 | 3 | 6 => Doing::Discharging,
                4 | 5 => Doing::Plugged,
                _ => return None,
            };
            (at > 0 && (0. ..=100.).contains(&percent)).then_some(Sample { at, percent, doing })
        })
        .collect()
}

/// Of readings within 60 s, the later one is kept.
pub fn merged(mut all: Vec<Sample>, more: Vec<Sample>) -> Vec<Sample> {
    all.extend(more);
    all.sort_by_key(|s| s.at);
    let mut out: Vec<Sample> = Vec::with_capacity(all.len());
    for s in all {
        match out.last_mut() {
            Some(l) if s.at - l.at < 60 => *l = s,
            _ => out.push(s),
        }
    }
    out
}

pub fn history() -> Vec<Sample> {
    let now = now_secs();
    merged(read_history(&history_file()), upower_history(KEPT)).into_iter().filter(|s| now - s.at <= KEPT).collect()
}

/// `percent` is `None` with no reading (off or asleep).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub percent: Option<f32>,
    pub charging: bool,
}

pub fn last_day(samples: &[Sample], now: i64) -> Vec<Bar> {
    let n = 48;
    let step = 1800;
    (0..n)
        .map(|i| {
            let end = now - (n - 1 - i) * step;
            let start = end - step;
            let within: Vec<&Sample> = samples.iter().filter(|s| s.at > start && s.at <= end).collect();
            let before = samples.iter().filter(|s| s.at <= start && start - s.at < GAP).next_back();
            let percent = within.last().or(before.as_ref()).map(|s| s.percent);
            let charging = within.iter().any(|s| s.doing == Doing::Charging) || (within.is_empty() && before.is_some_and(|s| s.doing == Doing::Charging));
            Bar { percent, charging }
        })
        .collect()
}

/// Percent of a full battery, may exceed 100. `offset`: local UTC offset in seconds.
pub fn used_by_day(samples: &[Sample], now: i64, offset: i64, days: i64) -> Vec<Option<f32>> {
    let day = |t: i64| (t + offset).div_euclid(86400);
    let today = day(now);
    let mut used = vec![None::<f32>; days as usize];
    for s in samples {
        let d = today - day(s.at);
        if (0..days).contains(&d) {
            used[(days - 1 - d) as usize].get_or_insert(0.);
        }
    }
    for w in samples.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b.at - a.at > GAP || a.doing != Doing::Discharging || b.percent >= a.percent {
            continue;
        }
        let d = today - day(b.at);
        if (0..days).contains(&d) {
            *used[(days - 1 - d) as usize].get_or_insert(0.) += a.percent - b.percent;
        }
    }
    used
}

// Per-app energy on battery: no per-process power reading exists, so CPU time is the proxy.
// Stored in ~/.local/state/nami/battery-apps as `<hour> <seconds> <name>` lines, 24 h kept.

pub fn add_app_use(used: &[(String, f32)], at: i64) {
    add_app_use_in(&apps_file(), used, at)
}

fn add_app_use_in(file: &Path, used: &[(String, f32)], at: i64) {
    let hour = at - at.rem_euclid(3600);
    let mut all = read_app_use(file);
    all.retain(|(h, _, _)| at - h < 86400);
    for (name, secs) in used.iter().filter(|(_, s)| *s > 0.) {
        match all.iter_mut().find(|(h, n, _)| *h == hour && n == name) {
            Some((_, _, s)) => *s += secs,
            None => all.push((hour, name.clone(), *secs)),
        }
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text: String = all.iter().map(|(h, n, s)| format!("{h} {s:.1} {n}\n")).collect();
    let _ = std::fs::write(file, text);
}

fn read_app_use(file: &Path) -> Vec<(i64, String, f32)> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut w = l.splitn(3, ' ');
            let hour: i64 = w.next()?.parse().ok()?;
            let secs: f32 = w.next()?.parse().ok()?;
            let name = w.next()?.trim().to_string();
            (!name.is_empty()).then_some((hour, name, secs))
        })
        .collect()
}

pub fn app_use(now: i64) -> Vec<(String, f32)> {
    app_use_in(&apps_file(), now)
}

fn app_use_in(file: &Path, now: i64) -> Vec<(String, f32)> {
    let mut by: Vec<(String, f32)> = Vec::new();
    for (_, n, s) in read_app_use(file).into_iter().filter(|(h, _, _)| now - h < 86400) {
        match by.iter_mut().find(|(m, _)| *m == n) {
            Some((_, t)) => *t += s,
            None => by.push((n, s)),
        }
    }
    let total: f32 = by.iter().map(|(_, s)| s).sum();
    if total <= 0. {
        return Vec::new();
    }
    by.sort_by(|a, b| b.1.total_cmp(&a.1));
    by.into_iter().map(|(n, s)| (n, s * 100. / total)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_it_has() {
        let root = std::env::temp_dir().join(format!("nami-battery-now-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        supply(&root, "BAT0", &[("type", "Battery"), ("status", "Discharging"), ("capacity", "50"), ("energy_now", "25000000"), ("energy_full", "50000000"), ("power_now", "10000000")]);
        let now = now_in(&root.join("BAT0")).unwrap();
        assert_eq!((now.percent, now.said()), (50, "On battery, about 2 h 30 min left".to_string()));
        supply(&root, "BAT0", &[("status", "Charging")]);
        assert_eq!(now_in(&root.join("BAT0")).unwrap().said(), "Charging, 2 h 30 min until full");
        supply(&root, "test_battery", &[("type", "Battery"), ("status", "Discharging"), ("capacity", "80"), ("time_to_empty_avg", "3600")]);
        assert_eq!(now_in(&root.join("test_battery")).unwrap().said(), "On battery, about 1 h left");
        supply(&root, "test_battery", &[("status", "Full")]);
        assert_eq!(now_in(&root.join("test_battery")).unwrap().said(), "Fully charged");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn supply(root: &Path, name: &str, lines: &[(&str, &str)]) {
        std::fs::create_dir_all(root.join(name)).unwrap();
        for (file, text) in lines {
            std::fs::write(root.join(name).join(file), format!("{text}\n")).unwrap();
        }
    }

    #[test]
    fn what_it_draws() {
        let root = std::env::temp_dir().join(format!("nami-battery-draw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let draw = |root: &Path| draw_in(root).map(|d| d.said());
        supply(&root, "BAT0", &[("type", "Battery"), ("status", "Discharging"), ("power_now", "7412000")]);
        assert_eq!(draw(&root).as_deref(), Some("\u{2212}7.4 W"));
        supply(&root, "BAT0", &[("status", "Charging"), ("power_now", "45300000")]);
        assert_eq!(draw(&root).as_deref(), Some("+45 W"));
        supply(&root, "BAT0", &[("status", "Full")]);
        assert_eq!(draw(&root), None);
        supply(&root, "BAT0", &[("status", "Discharging"), ("power_now", "0")]);
        assert_eq!(draw(&root), None);
        std::fs::remove_file(root.join("BAT0/power_now")).unwrap();
        supply(&root, "BAT0", &[("current_now", "-650000"), ("voltage_now", "11400000")]);
        assert_eq!(draw(&root).as_deref(), Some("\u{2212}7.4 W"));
        supply(&root, "BAT1", &[("type", "Battery"), ("status", "Discharging"), ("power_now", "-3000000")]);
        assert_eq!(draw(&root).as_deref(), Some("\u{2212}10 W"));
        supply(&root, "BAT1", &[("status", "Unknown")]);
        assert_eq!(draw(&root).as_deref(), Some("\u{2212}7.4 W"));
        supply(&root, "hidpp_battery_0", &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging"), ("power_now", "5000000")]);
        assert_eq!(draw(&root).as_deref(), Some("\u{2212}7.4 W"));
        assert_eq!(Draw { watts: 9.94, charging: false }.said(), "\u{2212}9.9 W");
        assert_eq!(Draw { watts: 9.96, charging: false }.said(), "\u{2212}10 W");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn health_as_a_mac_says_it() {
        let root = std::env::temp_dir().join(format!("nami-battery-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        supply(&root, "BAT0", &[("type", "Battery"), ("energy_full", "40000000"), ("energy_full_design", "50000000"), ("cycle_count", "312")]);
        let h = health_in(&root.join("BAT0")).unwrap();
        assert_eq!((h.percent, h.cycles, h.condition(), h.said().as_str()), (80, Some(312), "Normal", "40.0 Wh of 50.0 Wh when new"));
        supply(&root, "BAT0", &[("energy_full", "39000000")]);
        assert_eq!(health_in(&root.join("BAT0")).unwrap().condition(), "Service Recommended");
        supply(&root, "BAT1", &[("type", "Battery"), ("charge_full", "4000000"), ("charge_full_design", "3800000"), ("cycle_count", "0")]);
        let h = health_in(&root.join("BAT1")).unwrap();
        assert_eq!((h.percent, h.cycles, h.said().as_str()), (100, None, "4000 mAh of 3800 mAh when new"));
        supply(&root, "BAT1", &[("health", "Dead")]);
        assert!(health_in(&root.join("BAT1")).unwrap().service);
        supply(&root, "BAT3", &[("type", "Battery"), ("charge_full", "100"), ("charge_full_design", "100")]);
        assert_eq!(health_in(&root.join("BAT3")), None);
        supply(&root, "BAT2", &[("type", "Battery"), ("capacity", "50")]);
        assert_eq!(health_in(&root.join("BAT2")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn at(at: i64, percent: f32, doing: Doing) -> Sample {
        Sample { at, percent, doing }
    }

    #[test]
    fn the_charge_written_down_and_read_back() {
        let file = std::env::temp_dir().join(format!("nami-battery-history-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        record_in(&file, at(1000, 80., Doing::Discharging));
        record_in(&file, at(1600, 78.4, Doing::Charging));
        assert_eq!(read_history(&file), vec![at(1000, 80., Doing::Discharging), at(1600, 78., Doing::Charging)]);
        let _ = std::fs::remove_file(&file);
        let said = r#"{"type":"a(udu)","data":[[[1700000000,55.0,2],[1700000600,60.5,1],[1700001200,100.0,4],[0,1.0,2],[1700001800,5.0,9]]]}"#;
        assert_eq!(upower_said(said), vec![at(1700000000, 55., Doing::Discharging), at(1700000600, 60.5, Doing::Charging), at(1700001200, 100., Doing::Plugged)]);
        let both = merged(vec![at(100, 50., Doing::Discharging), at(700, 45., Doing::Discharging)], vec![at(130, 50., Doing::Discharging), at(400, 48., Doing::Discharging)]);
        assert_eq!(both.iter().map(|s| s.at).collect::<Vec<_>>(), vec![130, 400, 700]);
    }

    #[test]
    fn the_last_day_in_half_hours() {
        let now = 100 * 86400;
        let samples = [at(now - 3 * 3600, 90., Doing::Discharging), at(now - 2 * 3600, 70., Doing::Discharging), at(now - 1800 + 60, 60., Doing::Charging), at(now - 10, 65., Doing::Charging)];
        let bars = last_day(&samples, now);
        assert_eq!(bars.len(), 48);
        assert_eq!(bars[0], Bar { percent: None, charging: false });
        assert_eq!(bars[42].percent, Some(90.));
        assert_eq!(bars[43].percent, Some(70.));
        assert_eq!(bars[44].percent, Some(70.));
        assert_eq!(bars[46], Bar { percent: Some(70.), charging: false });
        assert_eq!(bars[47], Bar { percent: Some(65.), charging: true });
    }

    #[test]
    fn what_each_day_used() {
        let d = 86400;
        let now = 100 * d + 12 * 3600;
        let samples = [
            at(98 * d + 3600, 100., Doing::Discharging),
            at(98 * d + 2 * 3600, 70., Doing::Discharging),
            at(98 * d + 3 * 3600, 40., Doing::Charging),
            at(98 * d + 4 * 3600, 90., Doing::Discharging),
            at(99 * d + 10 * 3600, 60., Doing::Discharging),
            at(100 * d + 3600, 55., Doing::Discharging),
        ];
        let used = used_by_day(&samples, now, 0, 10);
        assert_eq!(used.len(), 10);
        assert_eq!(used[7], Some(60.));
        assert_eq!(used[8], Some(0.));
        assert_eq!(used[9], Some(0.));
        assert_eq!(used[0], None);
    }

    #[test]
    fn apps_by_their_share_of_a_day_on_battery() {
        let file = std::env::temp_dir().join(format!("nami-battery-apps-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let now = 1_000_000;
        add_app_use_in(&file, &[("Firefox".into(), 30.), ("Visual Studio Code".into(), 10.)], now - 2 * 86400);
        add_app_use_in(&file, &[("Firefox".into(), 30.), ("Visual Studio Code".into(), 10.)], now - 7200);
        add_app_use_in(&file, &[("Firefox".into(), 30.), ("Files".into(), 0.)], now);
        assert_eq!(read_app_use(&file).len(), 3);
        assert_eq!(app_use_in(&file, now), vec![("Firefox".to_string(), 600. / 7.), ("Visual Studio Code".to_string(), 100. / 7.)]);
        let _ = std::fs::remove_file(&file);
        assert_eq!(app_use_in(&file, now), vec![]);
    }

    #[test]
    fn a_mouse_is_not_the_computers_battery() {
        let root = std::env::temp_dir().join(format!("nami-battery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        supply(&root, "hidpp_battery_0", &[("type", "Battery"), ("scope", "Device"), ("capacity", "10")]);
        assert_eq!(own_in(&root), None);
        assert!(!on_battery_in(&root));
        supply(&root, "BAT0", &[("type", "Battery"), ("capacity", "50")]);
        assert_eq!(own_in(&root), Some(root.join("BAT0")));
        assert!(on_battery_in(&root));
        supply(&root, "AC", &[("type", "Mains"), ("online", "0")]);
        assert!(on_battery_in(&root));
        supply(&root, "AC", &[("type", "Mains"), ("online", "1")]);
        assert!(!on_battery_in(&root));
        let _ = std::fs::remove_dir_all(&root);
    }
}
