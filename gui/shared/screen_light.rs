//! Per-display brightness: backlight via brightnessctl, external monitors via DDC/CI (ddcutil).
//! DDC is slow (detect takes seconds, writes 0.1–0.2 s): monitors are detected once and again
//! only when outputs change; writes go through one queue keeping the latest value per display.
// nami-gui and nami-desktop each use only part of this module.
#![allow(dead_code)]

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const BACKLIGHTS: &str = "/sys/class/backlight";
const VCP: &str = "10";
pub const GAP: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub name: String,
    pub about: String,
    pub on: bool,
}

/// From niri's socket or `niri msg -j outputs`, sorted by name.
pub fn outputs_in(said: &serde_json::Value) -> Vec<Output> {
    let mut out: Vec<Output> = said
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, o)| Output {
            name: name.clone(),
            about: [&o["make"], &o["model"]].iter().filter_map(|v| v.as_str()).filter(|v| *v != "Unknown").collect::<Vec<_>>().join(" "),
            on: o["logical"].is_object(),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Backlight,
    Monitor { bus: u32, max: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub screen: String,
    pub name: String,
    pub percent: u32,
    pub way: Way,
}

pub fn name_of(output: &Output) -> String {
    if built_in(&output.name) {
        "Built-in Display".to_string()
    } else if output.about.is_empty() {
        output.name.clone()
    } else {
        output.about.clone()
    }
}

pub fn backlight_in(said: &str) -> Option<(String, u32)> {
    let f: Vec<&str> = said.lines().next()?.split(',').collect();
    (f.get(1) == Some(&"backlight")).then_some(())?;
    Some((f.first()?.to_string(), f.get(3)?.trim_end_matches('%').parse().ok()?))
}

pub fn built_in(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|b| name.starts_with(b))
}

/// From its sysfs `device` link, else the first enabled built-in output; `None` if that's off.
pub fn backlight_screen(root: &Path, name: &str, screens: &[Output]) -> Option<String> {
    let on = |n: &str| screens.iter().any(|s| s.on && s.name == n);
    let device = std::fs::read_link(root.join(name).join("device")).ok();
    let socket = device.as_ref().and_then(|d| d.file_name()).and_then(|d| d.to_str()).and_then(connector);
    if let Some(socket) = socket.filter(|s| screens.iter().any(|x| x.name == *s)) {
        return on(&socket).then_some(socket);
    }
    screens.iter().find(|s| s.on && built_in(&s.name)).map(|s| s.name.clone())
}

pub fn connector(drm: &str) -> Option<String> {
    let (card, rest) = drm.split_once('-')?;
    let number = card.strip_prefix("card")?;
    (!number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty()).then(|| rest.to_string())
}

/// "Invalid display" entries (no DDC response) are skipped.
pub fn monitors_in(said: &str) -> Vec<(u32, Option<String>)> {
    said.split("\n\n").filter(|d| d.trim_start().starts_with("Display ")).filter_map(|d| {
        let value = |key: &dyn Fn(&str) -> bool| d.lines().find_map(|l| l.split_once(':').filter(|(k, _)| key(k.trim())).map(|(_, v)| v.trim().to_string()));
        let bus = value(&|k| k == "I2C bus")?.rsplit("i2c-").next()?.parse().ok()?;
        let socket = value(&|k| k.starts_with("DRM") && k.ends_with("connector")).and_then(|c| connector(&c));
        Some((bus, socket))
    }).collect()
}

pub fn vcp_in(said: &str) -> Option<(u32, u32)> {
    let f: Vec<&str> = said.split_whitespace().collect();
    match f.as_slice() {
        ["VCP", feature, "C", now, max, ..] if feature.eq_ignore_ascii_case(VCP) => Some((now.parse().ok()?, max.parse().ok().filter(|m| *m > 0)?)),
        _ => None,
    }
}

pub fn percent_of(now: u32, max: u32) -> u32 {
    ((now * 100 + max / 2) / max.max(1)).min(100)
}

pub fn value_of(percent: u32, max: u32) -> u32 {
    (percent.min(100) * max + 50) / 100
}

/// One monitor without a connector pairs with the one unmatched external output, if unique.
pub fn monitor_screens(found: &[(u32, Option<String>)], screens: &[Output]) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = found.iter().filter_map(|(bus, s)| s.as_ref().filter(|s| screens.iter().any(|x| x.name == **s)).map(|s| (*bus, s.clone()))).collect();
    let others: Vec<&Output> = screens.iter().filter(|s| !built_in(&s.name) && !out.iter().any(|o| o.1 == s.name)).collect();
    let unsaid: Vec<u32> = found.iter().filter(|(_, s)| s.is_none()).map(|(b, _)| *b).collect();
    if let ([bus], [screen]) = (unsaid.as_slice(), others.as_slice()) {
        out.push((*bus, screen.name.clone()));
    }
    out
}

fn run(program: &str, args: &[&str], seconds: u64) -> String {
    crate::bounded::text(program, args, Duration::from_secs(seconds))
}

struct Found {
    screens: Vec<String>,
    levels: Vec<Level>,
}
static FOUND: Mutex<Option<Found>> = Mutex::new(None);
static LOOKING: AtomicBool = AtomicBool::new(false);
/// Bumped whenever monitor data changes, so UIs know to re-read.
static CHANGED: AtomicU64 = AtomicU64::new(0);

pub fn changed() -> u64 {
    CHANGED.load(Ordering::Relaxed)
}

fn names(screens: &[Output]) -> Vec<String> {
    screens.iter().filter(|s| s.on).map(|s| s.name.clone()).collect()
}

pub fn looking() -> bool {
    LOOKING.load(Ordering::SeqCst)
}

/// Takes seconds: run off the UI thread. Only one detection runs at a time.
pub fn look(screens: &[Output]) {
    if LOOKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let on: Vec<Output> = screens.iter().filter(|s| s.on).cloned().collect();
    let found = monitor_screens(&monitors_in(&run("ddcutil", &["detect", "--terse"], 20)), &on);
    let levels = found.into_iter().filter_map(|(bus, screen)| {
        let (now, max) = vcp_in(&run("ddcutil", &["--bus", &bus.to_string(), "getvcp", VCP, "--brief"], 5))?;
        let name = on.iter().find(|o| o.name == screen).map_or_else(|| screen.clone(), name_of);
        Some(Level { screen, name, percent: percent_of(now, max), way: Way::Monitor { bus, max } })
    }).collect();
    if let Ok(mut f) = FOUND.lock() {
        *f = Some(Found { screens: names(screens), levels });
    }
    CHANGED.fetch_add(1, Ordering::Relaxed);
    LOOKING.store(false, Ordering::SeqCst);
}

pub fn monitors(screens: &[Output]) -> Option<Vec<Level>> {
    let f = FOUND.lock().ok()?;
    f.as_ref().filter(|f| f.screens == names(screens)).map(|f| f.levels.clone())
}

/// Never blocks on DDC; starts a detection if the cache is for other outputs.
pub fn read(screens: &[Output]) -> Vec<Level> {
    let mut out = Vec::new();
    if let Some((name, percent)) = backlight_in(&run("brightnessctl", &["-m", "-c", "backlight"], 2)) {
        if let Some(screen) = backlight_screen(Path::new(BACKLIGHTS), &name, screens) {
            let name = screens.iter().find(|o| o.name == screen).map_or_else(|| "Built-in Display".to_string(), name_of);
            out.push(Level { screen, name, percent, way: Way::Backlight });
        }
    }
    match monitors(screens) {
        Some(levels) => {
            // Backlight wins over DDC, like the keys.
            let lit: Vec<String> = out.iter().map(|o| o.screen.clone()).collect();
            out.extend(levels.into_iter().filter(|l| !lit.contains(&l.screen)));
        }
        None if !looking() => {
            let screens = screens.to_vec();
            std::thread::spawn(move || look(&screens));
        }
        None => {}
    }
    out
}

/// A monitor's own buttons may have changed it.
pub fn forget() {
    if let Ok(mut f) = FOUND.lock() {
        *f = None;
    }
}

/// Skipped while detecting or writing.
pub fn refresh() {
    let Some(levels) = FOUND.lock().ok().and_then(|f| f.as_ref().map(|f| f.levels.clone())) else { return };
    if levels.is_empty() || looking() || WRITES.lock().is_ok_and(|w| w.going) {
        return;
    }
    std::thread::spawn(move || read_back(&levels));
}

fn read_back(levels: &[Level]) {
    let mut any = false;
    for level in levels {
        let Way::Monitor { bus, .. } = level.way else { continue };
        let Some((now, full)) = vcp_in(&run("ddcutil", &["--bus", &bus.to_string(), "getvcp", VCP, "--brief"], 5)) else { continue };
        if let Ok(mut f) = FOUND.lock() {
            if let Some(l) = f.as_mut().and_then(|f| f.levels.iter_mut().find(|l| l.screen == level.screen)) {
                l.percent = percent_of(now, full);
                l.way = Way::Monitor { bus, max: full };
                any = true;
            }
        }
    }
    if any {
        CHANGED.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Writes {
    pending: Vec<Level>,
    going: bool,
}

impl Writes {
    pub const fn new() -> Self {
        Writes { pending: Vec::new(), going: false }
    }

    /// Returns true if no writer is running, so the caller must start one.
    pub fn ask(&mut self, level: Level) -> bool {
        self.pending.retain(|l| l.screen != level.screen);
        self.pending.push(level);
        !std::mem::replace(&mut self.going, true)
    }

    pub fn next(&mut self) -> Option<Level> {
        (!self.pending.is_empty()).then(|| self.pending.remove(0))
    }

    /// False if something arrived meanwhile.
    pub fn finish(&mut self) -> bool {
        if self.pending.is_empty() {
            self.going = false;
        }
        !self.going
    }
}

static WRITES: Mutex<Writes> = Mutex::new(Writes::new());

pub fn set(level: Level) {
    if let Ok(mut f) = FOUND.lock() {
        if let Some(l) = f.as_mut().and_then(|f| f.levels.iter_mut().find(|l| l.screen == level.screen)) {
            l.percent = level.percent;
        }
    }
    let start = WRITES.lock().is_ok_and(|mut w| w.ask(level));
    if !start {
        return;
    }
    std::thread::spawn(|| {
        let mut set: Vec<Level> = Vec::new();
        loop {
            let next = WRITES.lock().ok().and_then(|mut w| w.next());
            match next {
                Some(level) => {
                    let at = Instant::now();
                    apply(&level);
                    if matches!(level.way, Way::Monitor { .. }) {
                        set.retain(|l| l.screen != level.screen);
                        set.push(level);
                        std::thread::sleep(GAP.saturating_sub(at.elapsed()));
                    }
                }
                None => {
                    // Read back while still marked busy, so no write interleaves.
                    read_back(&std::mem::take(&mut set));
                    if WRITES.lock().map_or(true, |mut w| w.finish()) {
                        return;
                    }
                }
            }
        }
    });
}

pub fn apply(level: &Level) {
    match level.way {
        // Minimum 1: a backlight at 0 is a black screen.
        Way::Backlight => {
            run("brightnessctl", &["-q", "-c", "backlight", "--min-value=1", "set", &format!("{}%", level.percent)], 2);
        }
        Way::Monitor { bus, max } => {
            run("ddcutil", &["--bus", &bus.to_string(), "--noverify", "setvcp", VCP, &value_of(level.percent, max).to_string()], 5);
        }
    }
}

/// Backlights never go below 1%.
pub fn stepped(levels: &[Level], up: bool, steps: u32) -> Vec<Level> {
    levels
        .iter()
        .map(|l| {
            let floor = if l.way == Way::Backlight { 1 } else { 0 };
            Level { percent: crate::levels::percent(crate::levels::step(l.percent as f32 / 100., up, steps)).max(floor), ..l.clone() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(name: &str, on: bool) -> Output {
        Output { name: name.into(), on, ..Default::default() }
    }

    fn monitor(screen: &str, percent: u32) -> Level {
        Level { screen: screen.into(), name: screen.into(), percent, way: Way::Monitor { bus: 4, max: 100 } }
    }

    #[test]
    fn a_backlight_as_brightnessctl_says() {
        assert_eq!(backlight_in("intel_backlight,backlight,1200,50%,2400\n"), Some(("intel_backlight".into(), 50)));
        assert_eq!(backlight_in("input2::capslock,leds,0,0%,1\n"), None);
        assert_eq!(backlight_in("Failed to read any devices of class 'backlight'.\n"), None);
        assert_eq!(backlight_in(""), None);
    }

    #[test]
    fn a_backlight_is_its_own_screens() {
        let root = std::env::temp_dir().join(format!("nami-backlight-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("intel_backlight")).unwrap();
        std::fs::create_dir_all(root.join("acpi_video0")).unwrap();
        std::os::unix::fs::symlink("../../card1-eDP-2", root.join("intel_backlight/device")).unwrap();
        std::os::unix::fs::symlink("../../../0000:00:02.0", root.join("acpi_video0/device")).unwrap();
        let screens = [screen("DP-1", true), screen("eDP-1", true), screen("eDP-2", true)];
        assert_eq!(backlight_screen(&root, "intel_backlight", &screens), Some("eDP-2".into()));
        assert_eq!(backlight_screen(&root, "acpi_video0", &screens), Some("eDP-1".into()));
        assert_eq!(backlight_screen(&root, "acpi_video0", &[screen("DP-1", true)]), None);
        assert_eq!(backlight_screen(&root, "intel_backlight", &[screen("DP-1", true), screen("eDP-2", false)]), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_monitors_that_answer() {
        let said = "Display 1\n   I2C bus:  /dev/i2c-5\n   DRM_connector:           card1-DP-1\n   Monitor:                 DEL:DELL U2720Q:ABC\n\n\
                    Invalid display\n   I2C bus:  /dev/i2c-7\n   DRM_connector:           card1-HDMI-A-1\n   Monitor:                 GSM:LG TV:\n\n\
                    Display 2\n   I2C bus:  /dev/i2c-9\n   DRM connector:           card0-DP-3\n";
        assert_eq!(monitors_in(said), vec![(5, Some("DP-1".into())), (9, Some("DP-3".into()))]);
        assert_eq!(monitors_in("No displays found.\n"), vec![]);
        let dell = "Display 1\n   I2C bus:          /dev/i2c-4\n   DRM connector:    card1-HDMI-A-1\n   drm_connector_id: 103\n   Monitor:          DEL:DELL U2722DE:3CBBCH3\n\n";
        assert_eq!(monitors_in(dell), vec![(4, Some("HDMI-A-1".into()))]);
        let found = monitors_in("Display 1\n   I2C bus:             /dev/i2c-4\n   Monitor:             DEL:DELL P2419H:XYZ\n");
        assert_eq!(found, vec![(4, None)]);
        assert_eq!(monitor_screens(&found, &[screen("eDP-1", true), screen("HDMI-A-1", true)]), vec![(4, "HDMI-A-1".to_string())]);
        assert_eq!(monitor_screens(&found, &[screen("eDP-1", true), screen("HDMI-A-1", true), screen("DP-2", true)]), vec![]);
        assert_eq!(monitor_screens(&[(5, Some("DP-9".into()))], &[screen("DP-1", true)]), vec![]);
    }

    #[test]
    fn a_monitors_brightness() {
        assert_eq!(vcp_in("VCP 10 C 50 100\n"), Some((50, 100)));
        assert_eq!(vcp_in("VCP 10 C 30 255"), Some((30, 255)));
        assert_eq!(vcp_in("VCP 10 ERR\n"), None);
        assert_eq!(vcp_in("VCP 10 C 30 0"), None);
        assert_eq!(vcp_in(""), None);
        assert_eq!((connector("card0-eDP-1"), connector("card12-HDMI-A-2"), connector("DP-1"), connector("card-x")), (Some("eDP-1".into()), Some("HDMI-A-2".into()), None, None));
        assert_eq!((percent_of(30, 255), percent_of(100, 100), percent_of(0, 100)), (12, 100, 0));
        assert_eq!((value_of(12, 255), value_of(100, 100), value_of(150, 100)), (31, 100, 100));
    }

    #[test]
    fn screens_as_niri_says_them() {
        let said: serde_json::Value = serde_json::from_str(r#"{"HDMI-A-1": {"make": "Dell Inc.", "model": "DELL U2722DE", "logical": {"x": 0}}, "eDP-1": {"make": "Unknown", "model": "Unknown", "logical": null}}"#).unwrap();
        let out = outputs_in(&said);
        assert_eq!(out, vec![Output { name: "HDMI-A-1".into(), about: "Dell Inc. DELL U2722DE".into(), on: true }, Output { name: "eDP-1".into(), about: String::new(), on: false }]);
        assert_eq!(name_of(&out[0]), "Dell Inc. DELL U2722DE");
        assert_eq!(name_of(&out[1]), "Built-in Display");
        assert_eq!(name_of(&screen("DP-2", true)), "DP-2");
    }

    #[test]
    fn writes_only_the_latest_one_at_a_time() {
        let mut w = Writes::new();
        assert!(w.ask(monitor("HDMI-A-1", 10)));
        assert!(!w.ask(monitor("HDMI-A-1", 20)));
        assert!(!w.ask(monitor("DP-1", 50)));
        assert!(!w.ask(monitor("HDMI-A-1", 30)));
        assert_eq!(w.next().map(|l| (l.screen, l.percent)), Some(("DP-1".into(), 50)));
        assert!(!w.ask(monitor("HDMI-A-1", 40)));
        assert_eq!(w.next().map(|l| (l.screen, l.percent)), Some(("HDMI-A-1".into(), 40)));
        assert_eq!(w.next(), None);
        assert!(!w.ask(monitor("HDMI-A-1", 45)));
        assert!(!w.finish());
        assert_eq!(w.next().map(|l| l.percent), Some(45));
        assert!(w.finish());
        assert!(w.ask(monitor("HDMI-A-1", 60)));
    }

    #[test]
    fn the_keys_step_each_screen() {
        let lit = [Level { screen: "eDP-1".into(), name: "Built-in Display".into(), percent: 3, way: Way::Backlight }, monitor("DP-1", 98)];
        let down: Vec<u32> = stepped(&lit, false, 16).iter().map(|l| l.percent).collect();
        let up: Vec<u32> = stepped(&lit, true, 16).iter().map(|l| l.percent).collect();
        // A monitor's 0 is dim, not off, so it may reach 0.
        assert_eq!((down, up), (vec![1, 94], vec![6, 100]));
        let fine: Vec<u32> = stepped(&lit, true, 64).iter().map(|l| l.percent).collect();
        assert_eq!(fine, vec![5, 100]);
    }
}
