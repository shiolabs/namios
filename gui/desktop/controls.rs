//! Control Center and the bar's network, sound, Focus and battery menus (single views of it).
//! Modules on one grid; a switch's icon toggles it, the rest of the tile opens its detail view.
//! State is read from system tools in the background while open.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use crate::look::Press;
use gpui::{
    AnimationExt, App, Context, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Window,
    WindowHandle, div, relative, rgb,
};
use crate::look::px;

use crate::component_run::Place;
use crate::component_view::{self, ComponentView};
use crate::control_tiles::{Band, Cell as Stood, Size, bands, high};
use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Stop, color, module, module_title, text};
use crate::surface::well;
use crate::tip::Tip;
use crate::{niri, power, surface, wifi};

#[path = "controls_edit.rs"]
mod edit;

const WIDTH: f32 = 380.;
const MENU_WIDTH: f32 = 320.;
const FOCUS_WIDTH: f32 = 360.;
const MARGIN: f32 = 8.;
const PADDING: f32 = 12.;
/// Smaller than a menu's padding since modules have their own.
const CC_PADDING: f32 = surface::MODULES_IN;
const GAP: f32 = 10.;
/// `EDGE` is its hairline.
const INSET: f32 = crate::look::shape::MODULE_INSET;
const EDGE: f32 = 1.;
const KNOB: f32 = 30.;
const LINE: f32 = 40.;
const LINE_GAP: f32 = 4.;
/// Two stacked beside the three-row connectivity module match its height.
const SMALL_TILE: f32 = (3. * LINE + 2. * LINE_GAP + 2. * INSET + 2. * EDGE - GAP) / 2.;
/// Two of those, with what's between them.
const LARGE_TILE: f32 = 2. * SMALL_TILE + GAP;
const TITLE_ROW: f32 = 24.;
const ROW_ICON: f32 = 26.;
use crate::ui::{GLYPH_ROOM, TRACK};
/// The round button after the sound's slider, and the room before it.
const OUTPUT: f32 = 28.;
const OUTPUT_GAP: f32 = 8.;
const HEAD: f32 = 26.;
const LIST_ROW: f32 = 36.;
/// A value just set here wins over reads, which may predate the change.
const SET_HERE: Duration = Duration::from_millis(1500);

#[derive(Clone, Default, PartialEq)]
pub struct Level {
    pub percent: u32,
    pub muted: bool,
}

/// Not a NetworkManager connection id.
const TAILSCALE: &str = "tailscale";

#[derive(Clone, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub on: bool,
    pub strength: u32,
    pub locked: bool,
    /// 802.1X: a name and password.
    pub enterprise: bool,
}

#[derive(Clone, Default, PartialEq)]
pub struct Now {
    pub sound: Level,
    pub mic: Level,
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    /// DDC monitors as last found (`screen_light` probes them off-thread).
    pub lights: Vec<crate::screen_light::Level>,
    pub screens: Vec<crate::screen_light::Output>,
    pub wired: Option<String>,
    /// Name, and whether a cable is plugged in. None if there's no port.
    pub cable: Option<(String, bool)>,
    pub networking_off: bool,
    pub wifi_there: bool,
    pub wifi_on: bool,
    pub wifi_name: Option<String>,
    pub networks: Vec<Device>,
    pub known: Vec<String>,
    pub bluetooth_there: bool,
    pub bluetooth_on: bool,
    pub paired: Vec<Device>,
    pub dark: bool,
    pub battery: Option<crate::battery::Now>,
    pub hungry: Vec<String>,
    /// Read only while the battery menu is open.
    pub modes: Vec<String>,
    pub mode: String,
    /// Percent, from `/etc/namios/cpu-limit status`; None where it can't be limited.
    pub limit: Option<u32>,
    pub vpns: Vec<Device>,
    pub awake: bool,
    /// Whether the screen turns with the computer; None outside tablet mode.
    pub turns: Option<bool>,
    /// Whether the on-screen keyboard is shown; None without a touchscreen or tablet mode.
    pub keyboard: Option<bool>,
    /// None when the switch isn't available.
    pub windows: Option<&'static str>,
    pub receiving: Option<crate::receiving::Mode>,
}

fn run(program: &str, args: &[&str]) -> String {
    // bluetoothctl waits forever when its service isn't running.
    crate::bounded::text(program, args, Duration::from_secs(2))
}

/// NetworkManager's made-up "Wired connection 1" is just Ethernet to a person.
fn wired_name(name: &str) -> String {
    if name.is_empty() || name.starts_with("Wired connection") { "Ethernet".into() } else { name.to_string() }
}

/// Debug builds with `NAMI_DESKTOP_DEMO`: shows a fictional computer for screenshots, changes nothing.
pub(crate) fn demo() -> bool {
    cfg!(debug_assertions) && std::env::var_os("NAMI_DESKTOP_DEMO").is_some()
}

fn demo_now() -> Now {
    use crate::screen_light::{Level as Light, Output, Way};
    let device = |name: &str, on: bool| Device { id: name.to_string(), name: name.to_string(), on, strength: 0, locked: false, enterprise: false };
    let network = |name: &str, on: bool, strength: u32, locked: bool| Device { id: name.to_string(), name: name.to_string(), on, strength, locked, enterprise: false };
    Now {
        sound: Level { percent: 45, muted: false },
        mic: Level { percent: 70, muted: false },
        outputs: vec![device("Speakers", true), device("DELL U2722DE", false)],
        inputs: vec![device("Built-in Microphone", true)],
        lights: vec![Light { screen: "eDP-1".into(), name: "Built-in Display".into(), percent: 70, way: Way::Backlight }],
        screens: vec![Output { name: "eDP-1".into(), about: String::new(), on: true }, Output { name: "HDMI-A-1".into(), about: String::new(), on: true }],
        cable: None,
        wifi_there: true,
        wifi_on: true,
        wifi_name: Some("Lovelace Home".into()),
        networks: vec![network("Lovelace Home", true, 86, true), network("Analytical Engine", false, 64, true), network("Babbage Café", false, 42, false), network("Library Guest", false, 20, true)],
        known: vec!["Lovelace Home".into()],
        bluetooth_there: true,
        bluetooth_on: true,
        paired: vec![device("Magic Keyboard", true), device("MX Master 3S", false)],
        dark: crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed),
        battery: Some(crate::battery::Now { percent: 82, status: "Discharging".into(), hours: Some(5.5) }),
        modes: vec!["power-saver".into(), "balanced".into(), "performance".into()],
        mode: "balanced".into(),
        vpns: vec![device("Work", false)],
        windows: Some("scrolling"),
        receiving: Some(crate::receiving::Mode::Off),
        ..Now::default()
    }
}

fn demo_playing() -> Option<crate::island::Playing> {
    demo().then(|| crate::island::Playing { title: "Clair de lune".into(), artist: "Claude Debussy".into(), app: "Music".into(), art: None, going: true, length: Some(300.) })
}

fn demo_phones() -> Option<crate::phone::Status> {
    demo().then(|| crate::phone::Status {
        phones: vec![crate::phone::Phone { id: "pixel".into(), name: "Ada's Pixel".into(), kind: "phone".into(), paired: true, connected: true, battery: Some(76), charging: false, pairing: None, can_ring: true, can_share: true }],
        ..crate::phone::Status::default()
    })
}

/// Reaped so it doesn't become a zombie; no-op in demo mode.
fn go(program: &str, args: &[&str]) {
    if demo() {
        return;
    }
    crate::bounded::go(std::process::Command::new(program).args(args));
    if program == "wpctl" {
        crate::system::sound_changed();
    }
}

fn play_through(id: String) {
    if demo() {
        return;
    }
    std::thread::spawn(move || {
        crate::sound::choose(&id);
        crate::system::sound_changed();
    });
}

/// Screen brightness has its own queue (`screen_light::set`).
#[derive(Default)]
struct Asked {
    sound: Option<u32>,
    mic: Option<u32>,
    going: bool,
}
static ASKED: std::sync::Mutex<Asked> = std::sync::Mutex::new(Asked { sound: None, mic: None, going: false });

pub fn set_sound(percent: u32) {
    ask_level(Some(percent), None);
}

pub fn mute_sound(on: bool) {
    go("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", if on { "1" } else { "0" }]);
}

/// Skips intermediate values however fast the slider is dragged.
fn ask_level(sound: Option<u32>, mic: Option<u32>) {
    if demo() {
        return;
    }
    let Ok(mut asked) = ASKED.lock() else { return };
    asked.sound = sound.or(asked.sound);
    asked.mic = mic.or(asked.mic);
    if asked.going {
        return;
    }
    asked.going = true;
    std::thread::spawn(|| {
        loop {
            let (sound, mic) = {
                let Ok(mut asked) = ASKED.lock() else { return };
                if asked.sound.is_none() && asked.mic.is_none() {
                    asked.going = false;
                    return;
                }
                (asked.sound.take(), asked.mic.take())
            };
            if let Some(percent) = sound {
                run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{percent}%")]);
                run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]);
                crate::sound::keep();
            }
            if let Some(percent) = mic {
                run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SOURCE@", &format!("{percent}%")]);
                run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "0"]);
            }
        }
    });
}

fn join_bluetooth(device: &str) -> bool {
    if demo() {
        return true;
    }
    std::process::Command::new("timeout").args(["20", "bluetoothctl", "connect", device]).output().is_ok_and(|o| o.status.success())
}

/// `steps` per full range. Steps the backlight, else DDC monitors from their last level. Returns name and level.
pub fn step_brightness(up: bool, steps: u32) -> Option<(String, u32)> {
    use crate::screen_light::Way;
    let screens = niri::screens();
    let lights = crate::screen_light::read(&screens);
    if lights.is_empty() {
        let (_, now) = crate::screen_light::backlight_in(&run("brightnessctl", &["-m", "-c", "backlight"]))?;
        let to = crate::levels::percent(crate::levels::step(now as f32 / 100., up, steps)).max(1);
        run("brightnessctl", &["-q", "-c", "backlight", "set", &format!("{to}%")]);
        return Some(("Display".into(), to));
    }
    let stepped = crate::screen_light::stepped(&lights_in_use(), up, steps);
    let shown = stepped.first().map(|l| (l.name.clone(), l.percent));
    for level in stepped {
        // Backlights apply at once so the next step starts from them.
        if level.way == Way::Backlight {
            crate::screen_light::apply(&level);
        } else {
            crate::screen_light::set(level);
        }
    }
    shown
}

/// Whether there is any and it's on, and the paired devices with whether each is connected.
pub fn bluetooth_now() -> (bool, bool, Vec<(String, bool)>) {
    let shown = run("bluetoothctl", &["show"]);
    let there = shown.contains("Controller");
    if !shown.contains("Powered: yes") {
        return (there, false, Vec::new());
    }
    let connected = run("bluetoothctl", &["devices", "Connected"]);
    let paired = run("bluetoothctl", &["devices", "Paired"]);
    (there, true, paired.lines().filter_map(|l| {
        let mut f = l.splitn(3, ' ').skip(1);
        let id = f.next()?;
        Some((f.next()?.to_string(), connected.contains(id)))
    }).collect())
}

/// Whether there is any and it's on, and the network it's on.
pub fn wifi_now() -> (bool, bool, Option<String>) {
    let on = run("nmcli", &["-t", "-f", "NETWORKING,WIFI", "general", "status"]).trim() == "enabled:enabled";
    let all: Vec<Vec<String>> = run("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"]).lines().map(wifi::fields).filter(|f| f.len() >= 3 && f[0] == "wifi").collect();
    let line = all.iter().find(|f| f[1] == "connected");
    (!all.is_empty(), on && !all.is_empty(), line.filter(|_| on).map(|f| f[2].clone()))
}

pub fn turn_wifi(on: bool) {
    if on && run("nmcli", &["networking"]).trim() == "disabled" {
        run("nmcli", &["networking", "on"]);
    }
    run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]);
}

pub fn turn_bluetooth(on: bool) {
    if on {
        run("rfkill", &["unblock", "bluetooth"]);
    }
    crate::bounded::text("bluetoothctl", &["power", if on { "on" } else { "off" }], Duration::from_secs(8));
}

/// The levels the brightness keys change: the built-in screen's, else the one in use, else all.
fn lights_in_use() -> Vec<crate::screen_light::Level> {
    let lights = crate::screen_light::read(&niri::screens());
    let backlit: Vec<_> = lights.iter().filter(|l| l.way == crate::screen_light::Way::Backlight).cloned().collect();
    let in_use = niri::focused_output_now();
    let mine: Vec<_> = lights.iter().filter(|l| Some(&l.screen) == in_use.as_ref()).cloned().collect();
    if !backlit.is_empty() { backlit } else if mine.is_empty() { lights } else { mine }
}

pub fn brightness_now() -> Option<u32> {
    lights_in_use().first().map(|l| l.percent)
}

pub fn set_brightness(percent: u32) {
    std::thread::spawn(move || {
        for level in lights_in_use() {
            crate::screen_light::set(crate::screen_light::Level { percent, ..level });
        }
    });
}

pub fn screens_changed() {
    std::thread::spawn(|| {
        crate::screen_light::forget();
        crate::screen_light::look(&niri::screens());
    });
}

pub fn sound_level() -> Level {
    level("@DEFAULT_AUDIO_SINK@")
}

fn level(of: &str) -> Level {
    let line = run("wpctl", &["get-volume", of]);
    Level { percent: line.split_whitespace().nth(1).and_then(|v| v.parse::<f64>().ok()).map_or(0, |v| (v * 100.).round() as u32), muted: line.contains("[MUTED]") }
}

/// Also used by `nami desktop output`.
pub fn devices_in(status: &str, section: &str) -> Vec<Device> {
    let found = devices(status, section);
    if section == "Sinks:" { named(found, crate::sound::outputs()) } else { found }
}

fn named(mut outputs: Vec<Device>, (names, offers): (std::collections::HashMap<u32, String>, Vec<(String, String)>)) -> Vec<Device> {
    for d in &mut outputs {
        if let Some(name) = d.id.parse::<u32>().ok().and_then(|i| names.get(&i)) {
            d.name = name.clone();
        }
    }
    outputs.extend(offers.into_iter().map(|(id, name)| Device { id, name, ..Default::default() }));
    outputs
}

/// Line format: `*   47. A name [vol: 0.40]`.
fn devices(status: &str, section: &str) -> Vec<Device> {
    // The "Audio" heading line, not the word inside a device name.
    let audio = status.split_once("\nAudio\n").map_or("", |(_, rest)| rest);
    let lines = audio.lines().skip_while(|l| !l.contains(section)).skip(1);
    lines
        .take_while(|l| l.trim_start_matches(['│', ' ']).chars().next().is_some_and(|c| c == '*' || c.is_ascii_digit()))
        .filter_map(|l| {
            let l = l.trim_start_matches(['│', ' ']);
            let on = l.starts_with('*');
            let (id, rest) = l.trim_start_matches(['*', ' ']).split_once('.')?;
            // HDMI/DisplayPort outputs take the monitor's name from the brackets; others drop the " Analog Stereo" suffix.
            let mut parts = rest.split('[');
            let name = parts.next()?.trim();
            let screen = parts.map(|p| p.trim().trim_end_matches(']').trim()).find(|p| !p.is_empty() && !p.starts_with("vol:"));
            let name = match screen {
                Some(screen) if name.contains("HDMI") || name.contains("DisplayPort") => screen.to_string(),
                _ => name.trim_end_matches(" Analog Stereo").trim_end_matches(" Digital Stereo").to_string(),
            };
            Some(Device { id: id.trim().to_string(), name, on, strength: 0, locked: false, enterprise: false })
        })
        .collect()
}

/// Shown at once on open; while closed, `freshen` keeps it current.
static LAST: std::sync::Mutex<Option<Now>> = std::sync::Mutex::new(None);
static FRESHENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn last() -> Now {
    LAST.lock().ok().and_then(|l| l.clone()).unwrap_or_default()
}

fn keep(now: &Now) {
    if let Ok(mut l) = LAST.lock() {
        *l = Some(now.clone());
    }
}

/// Also probes monitors once, which takes seconds.
pub fn preload() {
    std::thread::spawn(|| {
        let mut now = read();
        // Power modes are slow; read them so the battery menu opens with them.
        if now.battery.is_some() {
            power_modes(&mut now);
        }
        keep(&now);
        // So brightness sliders appear on first open (up to 30 s).
        let screens = niri::screens();
        if crate::screen_light::monitors(&screens).is_none() {
            crate::screen_light::look(&screens);
        }
        let mut waited = 0;
        while crate::screen_light::looking() && waited < 60 {
            std::thread::sleep(Duration::from_millis(500));
            waited += 1;
        }
        let mut now = last();
        now.lights = crate::screen_light::read(&screens);
        keep(&now);
    });
}

/// Repeats every 800 ms until three quiet rounds: NetworkManager reports a dropped link up for a moment.
pub fn freshen() {
    use std::sync::atomic::Ordering;
    AGAIN.store(true, Ordering::Relaxed);
    if FRESHENING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        let mut quiet = 0;
        while quiet < 3 {
            if AGAIN.swap(false, Ordering::Relaxed) {
                quiet = 0;
            } else {
                quiet += 1;
            }
            let mut now = last();
            quick(&mut now);
            keep(&now);
            std::thread::sleep(Duration::from_millis(800));
        }
        FRESHENING.store(false, Ordering::Relaxed);
        if AGAIN.load(Ordering::Relaxed) {
            freshen();
        }
    });
}

static AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn read() -> Now {
    let mut now = Now::default();
    quick(&mut now);
    slow(&mut now);
    now
}

fn quick(now: &mut Now) {
    if demo() {
        *now = demo_now();
        return;
    }
    (now.sound, now.mic) = (level("@DEFAULT_AUDIO_SINK@"), level("@DEFAULT_AUDIO_SOURCE@"));
    let status = run("wpctl", &["status"]);
    let (outputs, inputs) = crate::sound::outputs_and_inputs();
    now.outputs = named(devices(&status, "Sinks:"), outputs);
    now.inputs = inputs.into_iter().map(|(id, name, on)| Device { id, name, on, ..Default::default() }).collect();
    let screens = niri::screens();
    now.lights = crate::screen_light::read(&screens);
    now.screens = screens;
    now.awake = crate::running::awake();
    now.turns = turns();
    now.keyboard = keyboard();
    (now.wired, now.cable, now.wifi_there, now.wifi_name) = (None, None, false, None);
    now.networking_off = run("nmcli", &["networking"]).trim() == "disabled";
    for line in run("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION,DEVICE", "device"]).lines() {
        let f = wifi::fields(line);
        let Some([kind, state, connection, device]) = f.get(..4) else { continue };
        let connected = state == "connected";
        match kind.as_str() {
            "ethernet" => {
                if now.cable.as_ref().is_none_or(|(_, plugged)| !plugged) {
                    now.cable = Some((device.clone(), !state.starts_with("unavailable")));
                }
                if connected {
                    now.wired = Some(connection.clone());
                }
            }
            "wifi" => {
                now.wifi_there = true;
                if connected {
                    now.wifi_name = Some(connection.clone());
                }
            }
            _ => {}
        }
    }
    // NetworkManager briefly still reports the connection after `networking off`.
    if now.networking_off {
        (now.wired, now.wifi_name) = (None, None);
    }
    now.dark = run("dconf", &["read", "/org/gnome/desktop/interface/color-scheme"]).contains("dark");
    // Can change from Settings or its shortcut.
    now.windows = crate::look::windows_switch().map(|_| crate::look::windows_mode());
    now.battery = crate::battery::now();
    now.hungry = crate::energy::hungry();
    if MODES_WANTED.load(std::sync::atomic::Ordering::Relaxed) {
        power_modes(now);
    }
}

/// `status` reports the limit; as root it also sets it.
const LIMIT: &str = "/etc/namios/cpu-limit";

static MODES_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Empty if power-profiles-daemon isn't running.
fn power_modes(now: &mut Now) {
    now.mode = run("powerprofilesctl", &["get"]).trim().to_string();
    now.modes = if now.mode.is_empty() { Vec::new() } else { run("powerprofilesctl", &["list"]).lines().filter_map(|l| l.trim().trim_start_matches("* ").strip_suffix(':').map(str::to_string)).collect() };
    now.modes.sort_by_key(|m| ["power-saver", "balanced", "performance"].iter().position(|o| o == m).unwrap_or(3));
}

pub fn mode_name(mode: &str) -> &str {
    match mode {
        "power-saver" => "Low Power",
        "balanced" => "Balanced",
        "performance" => "Performance",
        other => other,
    }
}

/// As last scanned, the one in use first.
fn networks_now() -> Vec<Device> {
    let (mut all, mut seen) = (Vec::new(), std::collections::HashSet::new());
    for line in run("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "no"]).lines() {
        // nmcli escapes colons in names.
        let f = wifi::fields(line);
        if f.len() >= 4 && !f[1].is_empty() && seen.insert(f[1].clone()) {
            all.push(Device { id: f[1].clone(), name: f[1].clone(), on: f[0] == "*", strength: f[2].parse().unwrap_or(0), locked: !f[3].is_empty(), enterprise: wifi::enterprise(&f[3]) });
        }
    }
    all.sort_by_key(|n| (!n.on, 100 - n.strength.min(100)));
    all
}

/// From `nmcli -t -f NAME,UUID,TYPE,ACTIVE connection show`.
fn vpns_in(said: &str) -> Vec<Device> {
    said.lines()
        .filter_map(|line| {
            let f = wifi::fields(line);
            let [name, id, kind, active] = f.get(..4)? else { return None };
            matches!(kind.as_str(), "vpn" | "wireguard").then(|| Device { id: id.clone(), name: name.clone(), on: active == "yes", strength: 0, locked: false, enterprise: false })
        })
        .collect()
}

/// bluetoothctl can block. Wi-Fi uses the last scan; rescans only while the list is shown.
fn slow(now: &mut Now) {
    if demo() {
        return;
    }
    let receiving = crate::receiving::read();
    now.receiving = receiving.there.then_some(receiving.mode);
    now.vpns = vpns_in(&run("nmcli", &["-t", "-f", "NAME,UUID,TYPE,ACTIVE", "connection", "show"]));
    if let Some(t) = crate::tailscale::read().filter(|t| t.signed_in()) {
        now.vpns.push(Device { id: TAILSCALE.to_string(), name: "Tailscale".to_string(), on: t.running(), strength: 0, locked: false, enterprise: false });
    }
    power_modes(now);
    now.limit = std::path::Path::new(LIMIT).exists().then(|| run(LIMIT, &["status"]).trim().parse().ok()).flatten();
    (now.wifi_on, now.networks, now.known) = (false, Vec::new(), Vec::new());
    if now.wifi_there {
        now.wifi_on = run("nmcli", &["radio", "wifi"]).trim() == "enabled";
        now.networks = networks_now();
        now.known = wifi::known();
    }
    let shown = run("bluetoothctl", &["show"]);
    // No answer means the service is busy, not gone: keep the previous state so the tile doesn't flicker.
    if shown.trim().is_empty() && now.bluetooth_there {
        return;
    }
    now.bluetooth_there = shown.contains("Controller");
    now.bluetooth_on = shown.contains("Powered: yes");
    now.paired = Vec::new();
    if now.bluetooth_on {
        let connected = run("bluetoothctl", &["devices", "Connected"]);
        now.paired = run("bluetoothctl", &["devices", "Paired"])
            .lines()
            .filter_map(|l| {
                let mut f = l.splitn(3, ' ');
                f.next()?;
                let id = f.next()?.to_string();
                Some(Device { on: connected.contains(&id), id, name: f.next()?.to_string(), strength: 0, locked: false, enterprise: false })
            })
            .collect();
    }
}

/// Writes `$XDG_RUNTIME_DIR/nami-desktop-controls` for tests/vm-quick.sh, on change.
fn note(now: &Now, menu: Menu, wanted: &Wanted) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let said = format!(
        "menu={} sound={} muted={} mic={} mic-muted={} wired={} wifi={} bluetooth={} battery={} mode={} hungry={} outputs={} cable={} lights={} tiles={}\n",
        match menu {
            Menu::All => "controls",
            Menu::Network => "network",
            Menu::Sound => "sound",
            Menu::Focus => "focus",
            Menu::Battery => "battery",
        },
        now.sound.percent,
        now.sound.muted as u8,
        now.mic.percent,
        now.mic.muted as u8,
        now.wired.as_deref().unwrap_or("none").replace(' ', "_"),
        now.wifi_name.as_deref().unwrap_or("none").replace(' ', "_"),
        if now.bluetooth_there { "there" } else { "none" },
        now.battery.as_ref().map_or("none".to_string(), |b| format!("{},{}", b.percent, b.said().replace(' ', "_"))),
        if now.mode.is_empty() { "none" } else { &now.mode },
        if now.hungry.is_empty() { "none".to_string() } else { now.hungry.join(",") },
        now.outputs.len(),
        match &now.cable {
            None => "none",
            Some((_, false)) => "unplugged",
            Some(_) if now.wired.is_some() => "connected",
            Some(_) => "plugged",
        },
        if now.lights.is_empty() { "none".to_string() } else { now.lights.iter().map(|l| format!("{}:{}", l.screen, l.percent)).collect::<Vec<_>>().join(",") },
        standing(now, false, false, wanted).iter().map(Stands::word).collect::<Vec<_>>().join(","),
    );
    let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-controls"), said);
}

#[derive(Clone, Copy, PartialEq)]
pub enum Menu {
    All,
    Network,
    Sound,
    Focus,
    Battery,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum View {
    Main,
    Wifi,
    Network,
    Bluetooth,
    Receiving,
    Windows,
    Sound,
    Mic,
    Focus,
    Night,
    Power,
    Screens,
    Vpn,
    Timer,
    Access,
    AirPods,
    /// A component's view, behind its tile (`behind`).
    Component,
    /// Choices from `power::choices`.
    Leave,
}

/// Items without hardware, and extras that don't apply, are hidden.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tile {
    Wifi,
    Network,
    Bluetooth,
    /// Needs Wi-Fi and Bluetooth.
    Receiving,
    Focus,
    Microphone,
    Brightness,
    Dark,
    Night,
    Windows,
    Sound,
    AirPods,
    Media,
    KeepAwake,
    Power,
    Capture,
    Screens,
    Rotation,
    Keyboard,
    Vpn,
    Timer,
    Accessibility,
}

/// The tiles as the file has them, and what they depend on.
#[derive(Clone, Default, PartialEq, Debug)]
struct Wanted {
    tiles: Vec<crate::control_tiles::Tile>,
    /// Components with a tile, and the size each starts with.
    components: Vec<(String, Size)>,
    timers: bool,
}

impl Wanted {
    fn of(s: &crate::settings::Settings, cx: &App) -> Wanted {
        let components = crate::component_desk::tiles(cx).iter().filter_map(|c| Some((c.id.clone(), c.program.as_ref()?.tile?))).collect();
        Wanted { tiles: s.controls.clone(), components, timers: s.bar.live.on && s.bar.live.timer }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum What {
    Ours(Tile),
    Component(String),
}

/// A tile on this computer, by its name in the file.
#[derive(Clone, PartialEq, Debug)]
struct Stands {
    name: String,
    what: What,
    size: Size,
}

impl Tile {
    /// `tiles=` in the tests/vm-quick.sh output.
    fn word(self) -> &'static str {
        match self {
            Tile::Wifi => "wifi",
            Tile::Network => "network",
            Tile::Bluetooth => "bluetooth",
            Tile::Receiving => "receiving",
            Tile::Focus => "focus",
            Tile::Microphone => "mic",
            Tile::Brightness => "brightness",
            Tile::Dark => "dark",
            Tile::Night => "night",
            Tile::Windows => "windows",
            Tile::Sound => "sound",
            Tile::AirPods => "airpods",
            Tile::Media => "media",
            Tile::KeepAwake => "awake",
            Tile::Power => "power",
            Tile::Capture => "capture",
            Tile::Screens => "screens",
            Tile::Rotation => "rotation",
            Tile::Keyboard => "keyboard",
            Tile::Vpn => "vpn",
            Tile::Timer => "timer",
            Tile::Accessibility => "accessibility",
        }
    }

    /// Screen reader name.
    fn name(self) -> &'static str {
        match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Network => "Network",
            Tile::Bluetooth => "Bluetooth",
            Tile::Receiving => "Receiving",
            Tile::Focus => "Do Not Disturb",
            Tile::Microphone => "Microphone",
            Tile::Brightness => "Display",
            Tile::Dark => "Dark",
            Tile::Night => "Night Light",
            Tile::Windows => "Windows",
            Tile::Sound => "Sound",
            Tile::AirPods => "AirPods",
            Tile::Media => "Now Playing",
            Tile::KeepAwake => "Keep Awake",
            Tile::Power => "Energy",
            Tile::Capture => "Screenshot",
            Tile::Screens => "Screens",
            Tile::Rotation => "Rotation",
            Tile::Keyboard => "Keyboard",
            Tile::Vpn => "VPN",
            Tile::Timer => "Timer",
            Tile::Accessibility => "Accessibility",
        }
    }

    /// By its name in the file. Ethernet is where there's no Wi-Fi.
    fn of(word: &str, now: &Now) -> Option<Tile> {
        Some(match word {
            "wifi" if now.wifi_there => Tile::Wifi,
            "wifi" => Tile::Network,
            "bluetooth" => Tile::Bluetooth,
            "receiving" => Tile::Receiving,
            "focus" => Tile::Focus,
            "microphone" => Tile::Microphone,
            "brightness" => Tile::Brightness,
            "sound" => Tile::Sound,
            "airpods" => Tile::AirPods,
            "media" => Tile::Media,
            "dark" => Tile::Dark,
            "night-light" => Tile::Night,
            "windows" => Tile::Windows,
            "keep-awake" => Tile::KeepAwake,
            "power" => Tile::Power,
            "capture" => Tile::Capture,
            "screens" => Tile::Screens,
            "rotation" => Tile::Rotation,
            "keyboard" => Tile::Keyboard,
            "vpn" => Tile::Vpn,
            "timer" => Tile::Timer,
            "accessibility" => Tile::Accessibility,
            _ => return None,
        })
    }

    /// Whether this computer has it. `playing`: media present, paused or not; `pods`: AirPods connected.
    fn is_there(self, now: &Now, playing: bool, pods: bool, timers: bool) -> bool {
        match self {
            Tile::Wifi => now.wifi_there,
            // Shown with networking off so it can be turned back on.
            Tile::Network => now.cable.is_some() || now.networking_off,
            Tile::Bluetooth => now.bluetooth_there,
            Tile::Receiving => now.receiving.is_some(),
            Tile::Microphone => !now.inputs.is_empty(),
            Tile::Brightness => !now.lights.is_empty(),
            Tile::AirPods => pods,
            Tile::Media => playing,
            Tile::Windows => now.windows.is_some(),
            Tile::Power => now.limit.is_some() || !now.modes.is_empty(),
            Tile::Screens => now.screens.len() > 1,
            Tile::Rotation => now.turns.is_some(),
            Tile::Keyboard => now.keyboard.is_some(),
            Tile::Vpn => !now.vpns.is_empty(),
            Tile::Timer => timers,
            Tile::Focus | Tile::Sound | Tile::Dark | Tile::Night | Tile::KeepAwake | Tile::Capture | Tile::Accessibility => true,
        }
    }

    fn connects(self) -> bool {
        matches!(self, Tile::Wifi | Tile::Network | Tile::Bluetooth | Tile::Receiving)
    }

    /// VPN only with more than one to choose from.
    fn detail(self, now: &Now) -> Option<View> {
        match self {
            Tile::Wifi => Some(View::Wifi),
            Tile::Network => Some(View::Network),
            Tile::Bluetooth => Some(View::Bluetooth),
            Tile::Receiving => Some(View::Receiving),
            Tile::Focus => Some(View::Focus),
            Tile::Microphone => Some(View::Mic),
            Tile::Sound => Some(View::Sound),
            Tile::AirPods => Some(View::AirPods),
            Tile::Night => Some(View::Night),
            Tile::Windows => Some(View::Windows),
            Tile::Power => Some(View::Power),
            Tile::Screens => Some(View::Screens),
            Tile::Vpn => (now.vpns.len() > 1).then_some(View::Vpn),
            Tile::Timer => Some(View::Timer),
            Tile::Accessibility => Some(View::Access),
            _ => None,
        }
    }

    /// Focus returns there on Back.
    fn more_id(self) -> &'static str {
        match self {
            Tile::Wifi => "wifi-more",
            Tile::Network => "network-more",
            Tile::Bluetooth => "bluetooth-more",
            Tile::Receiving => "receiving-more",
            Tile::Focus => "focus-more",
            Tile::Microphone => "mic-more",
            Tile::Sound => "sound-more",
            Tile::AirPods => "airpods-more",
            Tile::Night => "night-more",
            Tile::Power => "power-more",
            Tile::Screens => "screens-more",
            Tile::Vpn => "vpn-more",
            Tile::Timer => "timer-more",
            Tile::Accessibility => "access-more",
            Tile::Brightness => "brightness",
            Tile::Dark => "dark",
            Tile::Windows => "windows-more",
            Tile::Media => "media",
            Tile::KeepAwake => "awake",
            Tile::Rotation => "rotation",
            Tile::Keyboard => "keyboard",
            Tile::Capture => "capture",
        }
    }
}

impl Stands {
    fn word(&self) -> &str {
        match &self.what {
            What::Ours(tile) => tile.word(),
            What::Component(id) => id,
        }
    }
}

fn tile_of(view: View) -> Option<Tile> {
    match view {
        View::Wifi => Some(Tile::Wifi),
        View::Network => Some(Tile::Network),
        View::Bluetooth => Some(Tile::Bluetooth),
        View::Receiving => Some(Tile::Receiving),
        View::Sound => Some(Tile::Sound),
        View::AirPods => Some(Tile::AirPods),
        View::Mic => Some(Tile::Microphone),
        View::Focus => Some(Tile::Focus),
        View::Night => Some(Tile::Night),
        View::Windows => Some(Tile::Windows),
        View::Power => Some(Tile::Power),
        View::Screens => Some(Tile::Screens),
        View::Vpn => Some(Tile::Vpn),
        View::Timer => Some(Tile::Timer),
        View::Access => Some(Tile::Accessibility),
        View::Main | View::Component | View::Leave => None,
    }
}

/// What stands in Control Center, in its order, which is the keyboard's too.
fn standing(now: &Now, playing: bool, pods: bool, wanted: &Wanted) -> Vec<Stands> {
    let ids: Vec<String> = wanted.components.iter().map(|(id, _)| id.clone()).collect();
    crate::control_tiles::named(&wanted.tiles, &ids)
        .into_iter()
        .filter_map(|t| {
            let (what, first) = match Tile::of(&t.name, now) {
                Some(tile) => (tile.is_there(now, playing, pods, wanted.timers).then_some(What::Ours(tile))?, Size::Small),
                // (One that's off, or gone, leaves its line for when it's back.)
                None => (What::Component(t.name.clone()), wanted.components.iter().find(|(id, _)| *id == t.name)?.1),
            };
            Some(Stands { size: t.size_or(first), name: t.name, what })
        })
        .collect()
}

fn bands_of(all: &[Stands]) -> Vec<Band> {
    bands(&all.iter().map(|t| (t.size, matches!(t.what, What::Ours(tile) if tile.connects()))).collect::<Vec<_>>())
}

/// Cancel the password prompt first, then leave a detail view, then close.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Esc {
    Password,
    Back,
    Close,
}

fn escape(menu: Menu, view: View, asking: bool) -> Esc {
    if asking {
        Esc::Password
    } else if menu == Menu::All && view != View::Main {
        Esc::Back
    } else {
        Esc::Close
    }
}

/// Full name, not the login.
pub(crate) fn who() -> (String, Option<std::path::PathBuf>) {
    if demo() {
        return ("Ada Lovelace".into(), None);
    }
    let login = std::env::var("USER").unwrap_or_default();
    let passwd = unsafe { libc::getpwuid(libc::getuid()) };
    let gecos = if passwd.is_null() || unsafe { (*passwd).pw_gecos }.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr((*passwd).pw_gecos) }.to_string_lossy().into_owned() };
    let home = std::env::var("HOME").unwrap_or_default();
    let picture = [std::path::PathBuf::from("/var/lib/AccountsService/icons").join(&login), std::path::PathBuf::from(home).join(".face")].into_iter().find(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0));
    (crate::polkit::name_from_gecos(&gecos, &login), picture)
}

pub struct Controls {
    now: Now,
    menu: Menu,
    grown: surface::Grown,
    from_x: Option<f32>,
    right: f32,
    view: View,
    focus: FocusHandle,
    asking: Option<String>,
    /// The password's field was drawn last.
    asked: bool,
    password: Entity<TextInput>,
    /// An 802.1X network asks a name too, and a domain to check its certificate.
    asking_enterprise: bool,
    identity: Entity<TextInput>,
    domain: Entity<TextInput>,
    /// The network being joined, and the one that last failed.
    joining: Option<String>,
    failed: Option<String>,
    wrong_password: bool,
    /// The fill's end stays under the pointer where it was grabbed.
    dragging: Option<(Slider, crate::motion::Track)>,
    /// Percent, animated; the `bool` marks springy motion.
    shown: Vec<(Slider, crate::motion::Sprung, bool)>,
    frame: Option<Instant>,
    set_at: Option<Instant>,
    scrolled: f32,
    screen_width: f32,
    /// `warmth`: 0 least warm, 100 warmest.
    night: String,
    warmth: u32,
    /// "off", "hours" or "always".
    quiet_power: String,
    wanted: Wanted,
    timer: Option<u64>,
    main_scroll: gpui::ScrollHandle,
    screen_height: f32,
    /// Shown until the settings catch up.
    a11y: Vec<(&'static str, bool)>,
    rows: gpui::ScrollHandle,
    apps: crate::apps::Apps,
    who: (String, Option<std::path::PathBuf>),
    playing: Option<crate::island::Playing>,
    /// Screen pixels; `tall` springs the panel height to it.
    measured: Rc<Cell<Option<f32>>>,
    tall: Option<crate::motion::Sprung>,
    /// 0 to 1; `forward` slides in from the right.
    turn: crate::motion::Sprung,
    forward: bool,
    /// Replayed each time they come into view; `rings_in` is where they were last frame.
    rings: crate::motion::Sprung,
    rings_in: Option<View>,
    choosing: power::Choosing,
    /// Components' tiles, while this is open.
    tiles: Vec<(String, Entity<ComponentView>)>,
    /// The component whose view is shown.
    behind: Option<Entity<ComponentView>>,
    /// Edit Controls.
    edit: Option<edit::Edit>,
    /// Each wide tile's height, as it was last drawn.
    heights: Rc<std::cell::RefCell<std::collections::HashMap<String, f32>>>,
    pods_there: Cell<bool>,
}

#[derive(Default)]
struct Open(Option<(WindowHandle<Controls>, Menu)>);
impl Global for Open {}

pub fn toggle(cx: &mut App, arrive: bool) {
    toggle_from(None, arrive, cx);
}

/// `x`: where in the bar it was pressed.
pub fn toggle_from(x: Option<f32>, arrive: bool, cx: &mut App) {
    if let Some(id) = crate::component_screen::control_center(cx) {
        return crate::component_panel::toggle(&id, x, arrive, cx);
    }
    open_as(Menu::All, x, arrive, cx);
    if let (Some(view), Some((window, _))) = (demo_view(), cx.default_global::<Open>().0) {
        let _ = window.update(cx, |this, window, cx| this.open_detail(view, window, cx));
    }
}

/// Demo mode: `NAMI_DESKTOP_DEMO` set to a view name opens at that view.
fn demo_view() -> Option<View> {
    let word = demo().then(|| std::env::var("NAMI_DESKTOP_DEMO").ok()).flatten()?;
    [View::Wifi, View::Network, View::Bluetooth, View::Receiving, View::Sound, View::Mic, View::Focus, View::Night, View::Power, View::Screens, View::Vpn, View::Timer, View::Access, View::AirPods, View::Windows, View::Leave].into_iter().find(|v| format!("{v:?}").eq_ignore_ascii_case(&word))
}

/// Settings' button: open and being edited, whatever it was before.
pub fn edit_tiles(cx: &mut App) {
    if crate::component_screen::control_center(cx).is_some() {
        return toggle(cx, false);
    }
    let there = |cx: &mut App| cx.default_global::<Open>().0.and_then(|(w, menu)| (menu == Menu::All && w.update(cx, |this, _, _| !this.grown.leaving()).unwrap_or(false)).then_some(w));
    if there(cx).is_none() {
        open_as(Menu::All, None, false, cx);
    }
    if let Some(window) = there(cx) {
        let _ = window.update(cx, |this, window, cx| {
            if this.edit.is_none() {
                this.view = View::Main;
                this.begin_edit(window, cx);
            }
        });
    }
}

pub fn receiving(cx: &mut App) {
    open_as(Menu::All, None, false, cx);
    if let Some((window, _)) = cx.default_global::<Open>().0 {
        let _ = window.update(cx, |this, window, cx| this.open_detail(View::Receiving, window, cx));
    }
}

/// `x` in screen coordinates; closes any other open menu.
pub fn menu(which: Menu, x: Option<f32>, arrive: bool, cx: &mut App) {
    open_as(which, x, arrive, cx);
}

fn open_as(menu: Menu, x: Option<f32>, arrive: bool, cx: &mut App) {
    let open = cx.default_global::<Open>().0.take();
    if let Some((window, was)) = open {
        // Same menu: toggle it, reversing mid-animation if closing.
        let turned = window.update(cx, |this, window, cx| {
            if was != menu {
                window.remove_window();
                return false;
            }
            if this.grown.leaving() {
                this.grown.come_back(window, cx);
            } else {
                this.grown.leave(window, cx);
            }
            true
        });
        if matches!(turned, Ok(true)) {
            cx.set_global(Open(Some((window, menu))));
            return;
        }
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    // Recomputed on each render from the surface's actual size.
    let (screen_width, screen_height) = crate::screen::of(display.as_ref());
    let right = right_of(menu, x, screen_width);
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("controls", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_screen(window, cx);
        MODES_WANTED.store(menu == Menu::Battery, std::sync::atomic::Ordering::Relaxed);
        cx.new(|cx: &mut Context<Controls>| {
            let focus = cx.focus_handle();
            let notes = cx.global::<crate::notifications::Shared>().0.clone();
            cx.observe(&notes, |_, _, cx| cx.notify()).detach();
            // Notified only on change, not on each island frame.
            if let Some(island) = crate::island::entity(cx) {
                cx.observe(&island, |this: &mut Controls, _, cx| {
                    let (playing, timer) = (demo_playing().or_else(|| crate::island::playing(cx)), crate::island::timer_left(cx));
                    if this.playing != playing || this.timer != timer {
                        (this.playing, this.timer) = (playing, timer);
                        cx.notify();
                    }
                })
                .detach();
            }
            if let Some(pods) = crate::airpods::entity(cx) {
                cx.observe(&pods, |_, _, cx| cx.notify()).detach();
            }
            let capture = cx.global::<crate::capture::Shared>().0.clone();
            cx.observe(&capture, |_, _, cx| cx.notify()).detach();
            // The monitor's own buttons may have changed it.
            crate::screen_light::refresh();
            // Values just set here take precedence for a moment (`SET_HERE`).
            let settings = cx.global::<crate::settings::Now>().0.clone();
            cx.observe(&settings, |this: &mut Controls, settings, cx| {
                let s = settings.read(cx);
                let tiles = this.arranged_just_now().then(|| std::mem::take(&mut this.wanted.tiles));
                this.wanted = Wanted::of(s, cx);
                if let Some(tiles) = tiles {
                    this.wanted.tiles = tiles;
                }
                this.a11y.clear();
                if this.dragging.is_none() && this.set_at.is_none_or(|at| at.elapsed() > SET_HERE) {
                    (this.night, this.warmth, this.quiet_power) = (s.night.clone(), warmth_along(s.night_warmth), s.power.quiet.clone());
                }
                cx.notify();
            })
            .detach();
            window.focus(&focus, cx);
            if let Some(panel) = menu.panel() {
                crate::component_desktop::panel(panel, true);
            }
            cx.on_release(|this: &mut Controls, cx| {
                if let Some(panel) = this.menu.panel() {
                    crate::component_desktop::panel(panel, false);
                }
                for view in std::mem::take(&mut this.tiles).into_iter().map(|t| t.1).chain(this.behind.take()) {
                    component_view::close(view, cx);
                }
            })
            .detach();
            // Every 2 s: quick and slow values separately. Wi-Fi rescan every fifth round while listed.
            cx.spawn(async move |this, cx| {
                let mut ticks = 0u32;
                let mut now = last();
                loop {
                    let mut showing_wifi = false;
                    for part in [quick as fn(&mut Now), slow] {
                        let mut reading = now.clone();
                        now = cx.background_executor().spawn(async move { part(&mut reading); reading }).await;
                        keep(&now);
                        let shown = now.clone();
                        let Ok(wifi) = this.update(cx, |this, cx| {
                            let settled = this.dragging.is_none() && this.set_at.is_none_or(|at| at.elapsed() > SET_HERE);
                            if this.now != shown && settled {
                                note(&shown, this.menu, &this.wanted);
                                this.now = shown;
                                cx.notify();
                            }
                            this.view == View::Wifi || this.menu == Menu::Network
                        }) else { return };
                        showing_wifi = wifi;
                    }
                    if showing_wifi && ticks % 5 == 0 {
                        std::thread::spawn(|| crate::bounded::text("nmcli", &["device", "wifi", "rescan"], Duration::from_secs(30)));
                    }
                    ticks += 1;
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                }
            }).detach();
            let settings = cx.global::<crate::settings::Now>().0.read(cx);
            let (night, warmth, quiet_power, wanted) = (settings.night.clone(), warmth_along(settings.night_warmth), settings.power.quiet.clone(), Wanted::of(settings, cx));
            remember(&NIGHT_WAS, &night);
            remember(&QUIET_WAS, &quiet_power);
            let mut now = last();
            now.awake = crate::running::awake();
            now.turns = turns();
            now.keyboard = keyboard();
            if menu == Menu::Battery {
                now.battery = crate::battery::now();
                now.hungry = crate::energy::hungry();
            }
            note(&now, menu, &wanted);
            let mut grown = surface::Grown::new(arrive, cx);
            grown.outside = outside;
            Controls { now, menu, grown, from_x: x, right, view: View::Main, focus, asking: None, asked: false, password: cx.new(|cx| TextInput::new(cx, "Password", "", true)), asking_enterprise: false, identity: cx.new(|cx| TextInput::new(cx, "Name", "", false)), domain: cx.new(|cx| TextInput::new(cx, "Domain (optional)", "", false)), joining: None, failed: None, wrong_password: false, dragging: None, shown: Vec::new(), frame: None, set_at: None, scrolled: 0., screen_width, night, warmth, quiet_power, wanted, timer: crate::island::timer_left(cx), main_scroll: gpui::ScrollHandle::new(), screen_height, a11y: Vec::new(), rows: gpui::ScrollHandle::new(), apps: Default::default(), who: who(), playing: demo_playing().or_else(|| crate::island::playing(cx)), measured: Rc::new(Cell::new(None)), tall: None, turn: crate::motion::Sprung::at(1.), forward: true, rings: crate::motion::Sprung::at(0.), rings_in: None, choosing: power::Choosing::default(), tiles: Vec::new(), behind: None, edit: None, heights: Default::default(), pods_there: Cell::new(false) }
        })
    });
    let opened = opened.ok();
    surface::caught_by(outside, opened, cx);
    cx.set_global(Open(opened.map(|w| (w, menu))));
}

/// Logical units; `screen` in gpui pixels. A menu is centred under `x` as far as the screen allows.
fn right_of(menu: Menu, x: Option<f32>, screen: f32) -> f32 {
    let width = match menu {
        Menu::All => return MARGIN,
        Menu::Focus => FOCUS_WIDTH,
        _ => MENU_WIDTH,
    };
    crate::screen::right_under(screen, x, width, MARGIN, crate::look::scale())
}

impl power::Chooses for Controls {
    fn choosing(&mut self) -> &mut power::Choosing {
        &mut self.choosing
    }
}

impl surface::Grows for Controls {
    fn grown(&mut self) -> &mut surface::Grown {
        &mut self.grown
    }
}

/// Brightness is an index into `Now::lights`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slider {
    Sound,
    Mic,
    Light(usize),
    Warmth,
}

impl Slider {
    /// Also its keyboard focus stop.
    fn id(self) -> gpui::SharedString {
        match self {
            Slider::Sound => "sound".into(),
            Slider::Mic => "mic-level".into(),
            Slider::Light(i) => format!("brightness-{i}").into(),
            Slider::Warmth => "warmth".into(),
        }
    }

    /// What its end stands for, in percent.
    fn most(self) -> u32 {
        if self == Slider::Sound { crate::sound::most() } else { 100 }
    }

    /// 1% for backlights (0 can turn the screen black); 0 for monitors.
    fn floor(self, now: &Now) -> u32 {
        match self {
            Slider::Light(i) => now.lights.get(i).map_or(0, |l| u32::from(l.way == crate::screen_light::Way::Backlight)),
            _ => 0,
        }
    }
}

/// Logical units. `shown` goes beyond 0–100 while pulled past an end; the fill never hides the glyph.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Drawn {
    before: f32,
    after: f32,
    fill: f32,
    knob: f32,
}

fn drawn(shown: f32, travel: f32) -> Drawn {
    let travel = travel.max(0.);
    let part = shown.clamp(0., 100.) / 100.;
    let (before, after) = ((-shown).max(0.) / 100. * travel, (shown - 100.).max(0.) / 100. * travel);
    let fill = GLYPH_ROOM + TRACK + part * (travel + before + after);
    Drawn { before, after, fill, knob: fill - before - TRACK }
}

fn warmth_along(kelvin: u32) -> u32 {
    use crate::settings::{LEAST_WARM, WARMEST};
    ((LEAST_WARM - kelvin.clamp(WARMEST, LEAST_WARM)) * 100 + (LEAST_WARM - WARMEST) / 2) / (LEAST_WARM - WARMEST)
}

fn kelvin_at(along: u32) -> u32 {
    use crate::settings::{LEAST_WARM, WARMEST};
    // Finer steps aren't visible with wlsunset.
    (LEAST_WARM - along.min(100) * (LEAST_WARM - WARMEST) / 100) / 50 * 50
}

/// Cross-fades the screen on change; the first call and repeats apply directly.
pub fn set_dark(dark: bool) {
    use std::sync::atomic::{AtomicU8, Ordering};
    // 0 = not set yet, 1 = light, 2 = dark.
    static SET: AtomicU8 = AtomicU8::new(0);
    let now = if dark { 2 } else { 1 };
    let was = SET.swap(now, Ordering::Relaxed);
    let write = move || {
        // Before dconf reports it.
        crate::surface::scheme_is(dark);
        go("dconf", &["write", "/org/gnome/desktop/interface/color-scheme", if dark { "'prefer-dark'" } else { "'default'" }]);
        go("dconf", &["write", "/org/gnome/desktop/interface/gtk-theme", if dark { "'adw-gtk3-dark'" } else { "'adw-gtk3'" }]);
    };
    if was != 0 && was != now {
        // Apps follow the portal within a frame or two of dconf.
        niri::cross_fade_then(CROSS_FADE_WAIT, write);
    } else {
        write();
    }
}

const CROSS_FADE_WAIT: u16 = 180;

impl Menu {
    /// Its word in a component's `replaces`. Control Center has a place of its own.
    fn panel(self) -> Option<&'static str> {
        match self {
            Menu::All => None,
            Menu::Network => Some("network"),
            Menu::Sound => Some("sound"),
            Menu::Focus => Some("do-not-disturb"),
            Menu::Battery => Some("battery"),
        }
    }
}

/// What's beside a network that is being joined, or couldn't be.
struct Joining<'a> {
    now: Option<&'a str>,
    failed: Option<&'a str>,
    password: bool,
}

fn networks_told(all: &[Device], j: &Joining) -> serde_json::Value {
    all.iter().map(|n| {
        let joining = j.now == Some(n.name.as_str());
        let trouble = (!joining && j.failed == Some(n.name.as_str())).then_some(if j.password { "Incorrect Password" } else { "Couldn't Connect" });
        serde_json::json!({ "id": n.id, "name": n.name, "strength": n.strength.min(100), "secured": n.locked, "connected": n.on, "joining": joining, "trouble": trouble })
    }).collect()
}

fn devices_told(all: &[Device], symbol: fn(&str) -> &'static str) -> serde_json::Value {
    all.iter().map(|d| serde_json::json!({ "id": d.id, "name": d.name, "symbol": symbol(&d.name), "selected": d.on })).collect()
}

fn modes_told(modes: &[String], now: &str) -> serde_json::Value {
    modes.iter().map(|m| serde_json::json!({ "id": m, "name": mode_name(m), "selected": m == now })).collect()
}

fn apps_told(ids: &[String], known: &mut crate::apps::Apps) -> serde_json::Value {
    ids.iter().map(|id| {
        let name = known.find(id).map_or_else(|| id.clone(), |a| a.name.clone());
        serde_json::json!({ "id": id, "name": name, "icon": format!("app:{id}") })
    }).collect()
}

/// Read for the components that want it while no panel is open. `of`: wifi, sound or battery.
pub fn tell_read(of: &str) {
    // (The panel tells its own.)
    if crate::component_desktop::is_open(if of == "wifi" { "network" } else { of }) {
        return;
    }
    let mut now = if demo() { demo_now() } else { Now::default() };
    let set = crate::component_desktop::set;
    match of {
        "wifi" => {
            if !demo() && run("nmcli", &["radio", "wifi"]).trim() == "enabled" {
                now.networks = networks_now();
            }
            set("wifi.networks", networks_told(&now.networks, &Joining { now: None, failed: None, password: false }).to_string());
        }
        "sound" => {
            if !demo() {
                let status = run("wpctl", &["status"]);
                (now.outputs, now.inputs) = (devices_in(&status, "Sinks:"), devices(&status, "Sources:"));
            }
            set("sound.outputs", devices_told(&now.outputs, output_glyph).to_string());
            set("sound.inputs", devices_told(&now.inputs, |_| "mic").to_string());
        }
        _ => {
            if !demo() {
                power_modes(&mut now);
                now.battery = crate::battery::now();
                now.hungry = crate::energy::hungry();
            }
            set("battery.modes", modes_told(&now.modes, &now.mode).to_string());
            set("battery.status", now.battery.map(|b| b.said()).unwrap_or_default());
            set("battery.apps", apps_told(&now.hungry, &mut Default::default()).to_string());
        }
    }
}

/// A component's press. One on a network is the network panel's, which asks for a password.
pub fn told(what: &str, arg: &str, at: (Option<f32>, bool), cx: &mut App) {
    let open = |cx: &mut App| cx.default_global::<Open>().0;
    match what {
        "wifi.join" => {
            if !matches!(open(cx), Some((w, Menu::Network)) if w.update(cx, |this, _, _| !this.grown.leaving()).unwrap_or(false)) {
                open_as(Menu::Network, at.0, at.1, cx);
            }
            let Some((window, _)) = open(cx) else { return };
            let _ = window.update(cx, |this, window, cx| {
                if let Some(n) = this.now.networks.iter().find(|n| n.id == arg).cloned() {
                    this.press_network(n, window, cx);
                }
            });
        }
        "battery.choose-mode" if ["power-saver", "balanced", "performance"].contains(&arg) => {
            match open(cx) {
                Some((window, _)) => drop(window.update(cx, |this, _, cx| this.set_mode(arg, cx))),
                None => go("powerprofilesctl", &["set", arg]),
            }
        }
        // (A node's number or a card's offer: nothing else goes to a program.)
        "sound.choose" if arg.bytes().all(|b| b.is_ascii_digit()) || arg.starts_with("card:") => play_through(arg.to_string()),
        _ => {}
    }
}

impl Controls {
    /// For the component that draws it.
    fn tell(&mut self, cx: &App) {
        let set = crate::component_desktop::set;
        match self.menu {
            Menu::Network => {
                let networks: &[Device] = if self.now.wifi_on { &self.now.networks } else { &[] };
                set("wifi.networks", networks_told(networks, &Joining { now: self.joining.as_deref(), failed: self.failed.as_deref(), password: self.wrong_password }).to_string());
                set("wifi.available", self.now.wifi_there.to_string());
                set("wifi.on", self.now.wifi_on.to_string());
                set("wifi.network", self.now.wifi_name.clone().unwrap_or_default());
            }
            Menu::Sound => {
                set("sound.outputs", devices_told(&self.now.outputs, output_glyph).to_string());
                set("sound.inputs", devices_told(&self.now.inputs, |_| "mic").to_string());
                if demo() {
                    set("sound.level", self.now.sound.percent.to_string());
                }
            }
            Menu::Battery => {
                set("battery.modes", modes_told(&self.now.modes, &self.now.mode).to_string());
                set("battery.status", self.now.battery.as_ref().map(|b| b.said()).unwrap_or_default());
                set("battery.apps", apps_told(&self.now.hungry, &mut self.apps).to_string());
                if demo() {
                    set("battery.level", self.now.battery.as_ref().map(|b| b.percent.to_string()).unwrap_or_default());
                }
            }
            Menu::Focus => set("notifications.modes", crate::focus::told(cx.global::<crate::settings::Now>().0.read(cx)).to_string()),
            Menu::All => {}
        }
    }

    /// Joins it, asks for its password, or leaves the one that's in use.
    fn press_network(&mut self, network: Device, window: &mut Window, cx: &mut Context<Self>) {
        if self.joining.is_some() {
            return;
        }
        if network.on {
            if !demo() {
                std::thread::spawn(wifi::leave);
            }
            self.set_here(cx);
        } else if network.locked && !self.now.known.contains(&network.name) {
            self.asking = Some(network.name.clone());
            self.asking_enterprise = network.enterprise;
            self.failed = None;
            self.wrong_password = false;
            let handle = gpui::Focusable::focus_handle(if network.enterprise { self.identity.read(cx) } else { self.password.read(cx) }, cx);
            window.focus(&handle, cx);
            cx.notify();
        } else {
            self.join(network.name, None, window, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Focus has been released while closing.
        if self.grown.leaving() {
            return;
        }
        // A held Esc that closed something else would close this too.
        if event.keystroke.key == "escape" && event.is_held {
            return;
        }
        let typing = [&self.password, &self.identity, &self.domain].iter().any(|f| gpui::Focusable::focus_handle(f.read(cx), cx).is_focused(window));
        let leave = self.view == View::Leave;
        match event.keystroke.key.as_str() {
            "escape" if self.edit.is_some() => self.escape_edit(window, cx),
            "escape" if leave && power::escape(&self.choosing) == power::Esc::Cancel => power::cancel(self, window, cx),
            "escape" => match escape(self.menu, self.view, self.asking.is_some()) {
                Esc::Password => self.cancel_asking(window, cx),
                Esc::Back => self.back(window, cx),
                Esc::Close => self.grown.leave(window, cx),
            },
            "enter" => self.connect_asked(window, cx),
            // Sliders handle their own arrows; in the password field they move the cursor.
            "left" if !typing => window.focus_prev(cx),
            "right" if !typing => window.focus_next(cx),
            key if leave && power::letter(key).is_some() => {
                if let Some(action) = power::letter(key) {
                    power::press(self, action, window, cx);
                }
            }
            _ => {
                surface::along(event, window, cx);
            }
        }
    }

    fn open_detail(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(view, true, cx);
        // The focused element went with the old view.
        window.focus(&self.focus, cx);
    }

    /// Refocuses the tile it came from when using the keyboard.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = tile_of(self.view);
        let left = self.view == View::Leave;
        self.asking = None;
        self.failed = None;
        self.choosing = power::Choosing::default();
        self.leave_component(cx);
        self.turn_to(View::Main, false, cx);
        match from {
            Some(tile) if window.last_input_was_keyboard() => crate::look::focus_stop(tile.more_id(), window, cx),
            None if left && window.last_input_was_keyboard() => crate::look::focus_stop("power", window, cx),
            _ => window.focus(&self.focus, cx),
        }
    }

    fn turn_to(&mut self, view: View, forward: bool, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        self.view = view;
        self.forward = forward;
        self.turn = crate::motion::Sprung::at(0.);
        self.turn.aim(1.);
        self.frame = None;
        cx.notify();
    }

    fn cancel_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = None;
        self.failed = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn connect_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.password.read(cx).content.to_string();
        let identity = self.identity.read(cx).content.trim().to_string();
        if password.is_empty() || (self.asking_enterprise && identity.is_empty()) {
            return;
        }
        if let Some(network) = self.asking.take() {
            // So Escape still arrives here.
            window.focus(&self.focus, cx);
            self.password.update(cx, |p, cx| p.set(cx, ""));
            let sign_in = self.asking_enterprise.then(|| (identity, self.domain.read(cx).content.trim().to_string()));
            self.join_with(network, Some(password), sign_in, window, cx);
        }
    }

    /// Asks again on a wrong password; notifies if the panel has closed meanwhile.
    fn join(&mut self, network: String, password: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.join_with(network, password, None, window, cx)
    }

    /// `sign_in`: an 802.1X network's name and domain.
    fn join_with(&mut self, network: String, password: Option<String>, sign_in: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        self.joining = Some(network.clone());
        self.failed = None;
        self.wrong_password = false;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let name = network.clone();
            let joined = if demo() {
                Ok(())
            } else {
                cx.background_executor()
                    .spawn(async move {
                        match (&sign_in, &password) {
                            (Some((identity, domain)), Some(password)) => wifi::join_enterprise(&name, &wifi::SignIn { identity, password, domain: Some(domain.as_str()) }),
                            _ => wifi::join(&name, password.as_deref()),
                        }
                    })
                    .await
            };
            let shown = this.update_in(cx, |this, window, cx| {
                this.joining = None;
                if let Err(why) = joined {
                    this.failed = Some(network.clone());
                    this.wrong_password = why == wifi::Refused::Password;
                    if this.wrong_password {
                        this.asking = Some(network.clone());
                        let handle = gpui::Focusable::focus_handle(if this.asking_enterprise && this.identity.read(cx).content.is_empty() { this.identity.read(cx) } else { this.password.read(cx) }, cx);
                        window.focus(&handle, cx);
                    }
                }
                cx.notify();
            });
            if let (Err(why), Err(_)) = (joined, shown) {
                go("notify-send", &["-a", "Wi-Fi", "-i", "network-wireless", "--", "Wi-Fi", &why.say(&network)]);
            }
        })
        .detach();
    }

    fn pair_up(&mut self, id: String, cx: &mut Context<Self>) {
        self.joining = Some(id.clone());
        self.failed = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let device = id.clone();
            let joined = cx.background_executor().spawn(async move { join_bluetooth(&device) }).await;
            let _ = this.update(cx, |this, cx| {
                this.joining = None;
                this.failed = (!joined).then_some(id);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads in the next `SET_HERE` won't overwrite it.
    fn set_here(&mut self, cx: &mut Context<Self>) {
        self.set_at = Some(Instant::now());
        note(&self.now, self.menu, &self.wanted);
        cx.notify();
    }

    /// Regardless of mute.
    fn raw(&self, slider: Slider) -> u32 {
        match slider {
            Slider::Sound => self.now.sound.percent,
            Slider::Mic => self.now.mic.percent,
            Slider::Light(i) => self.now.lights.get(i).map_or(0, |l| l.percent),
            Slider::Warmth => self.warmth,
        }
    }

    /// 0 when muted.
    fn level(&self, slider: Slider) -> u32 {
        match slider {
            Slider::Sound if self.now.sound.muted => 0,
            Slider::Mic if self.now.mic.muted => 0,
            _ => self.raw(slider),
        }
    }

    /// Its level as a place on the slider, 0 to 100.
    fn along(&self, slider: Slider) -> f32 {
        crate::sound::along(self.level(slider), slider.most())
    }

    fn drawn_at(&self, slider: Slider) -> f32 {
        self.shown.iter().find(|s| s.0 == slider).map_or(self.along(slider), |s| s.1.now)
    }

    fn spring_of(&mut self, slider: Slider) -> &mut (Slider, crate::motion::Sprung, bool) {
        let at = match self.shown.iter().position(|s| s.0 == slider) {
            Some(at) => at,
            None => {
                let level = self.along(slider);
                self.shown.push((slider, crate::motion::Sprung::at(level), false));
                self.shown.len() - 1
            }
        };
        &mut self.shown[at]
    }

    /// No feedback sound; only the volume keys play one.
    fn set_level(&mut self, slider: Slider, percent: u32, cx: &mut Context<Self>) {
        match slider {
            Slider::Sound => {
                self.now.sound.percent = percent;
                self.now.sound.muted = false;
                ask_level(Some(percent), None);
            }
            Slider::Mic => {
                self.now.mic.percent = percent;
                self.now.mic.muted = false;
                ask_level(None, Some(percent));
            }
            Slider::Light(i) => {
                let floor = slider.floor(&self.now);
                if let Some(light) = self.now.lights.get_mut(i) {
                    light.percent = percent.max(floor);
                    // `screen_light` applies only the latest value on its own thread.
                    if !demo() {
                        crate::screen_light::set(light.clone());
                    }
                }
            }
            // Saved on release: wlsunset restarts on each change.
            Slider::Warmth => self.warmth = percent,
        }
        self.set_here(cx);
    }

    fn keep_warmth(&self) {
        crate::settings::set(&["namios", "night", "warmth"], serde_json::json!(kelvin_at(self.warmth)));
    }

    /// Logical screen x: the knob centre at 0%, and its distance to 100%.
    fn track(&self, slider: Slider) -> (f32, f32) {
        let inset = if self.menu == Menu::All { INSET + EDGE } else { 0. };
        let room = self.padding() + inset;
        let left = self.screen_width / crate::look::scale() - self.right - self.width() + room;
        let button = if self.menu == Menu::All && slider == Slider::Sound { OUTPUT + OUTPUT_GAP } else { 0. };
        (left + GLYPH_ROOM + TRACK / 2., self.width() - room * 2. - button - GLYPH_ROOM - TRACK)
    }

    /// `x` in gpui pixels. On the knob it's held; elsewhere the level jumps there.
    fn press_slider(&mut self, slider: Slider, x: f32, cx: &mut Context<Self>) {
        let (left, width) = self.track(slider);
        let at = x / crate::look::scale() - left;
        let end = self.drawn_at(slider).clamp(0., 100.) / 100. * width;
        let grabbed = if (at - end).abs() <= TRACK / 2. + 1. { end } else { at };
        self.dragging = Some((slider, crate::motion::Track::along(at, grabbed)));
        self.slide(x, cx);
    }

    /// Past an end the slider stretches with increasing resistance.
    fn slide(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(slider) = self.dragging.as_ref().map(|d| d.0) else { return };
        let (left, width) = self.track(slider);
        let Some((_, track)) = &mut self.dragging else { return };
        let Some(end) = track.moved(x / crate::look::scale() - left, 0.) else { return };
        let raw = end / width.max(1.) * 100.;
        self.spring_of(slider).1.hold(crate::motion::banded(raw, 0., 100., 25.));
        // The screen never goes fully dark.
        let percent = crate::sound::percent_along(raw, slider.most()).max(slider.floor(&self.now));
        if percent != self.level(slider) {
            self.set_level(slider, percent, cx);
        } else {
            cx.notify();
        }
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some((slider, track)) = self.dragging.take() else { return };
        let (_, width) = self.track(slider);
        let spring = self.spring_of(slider);
        let at = spring.1.now;
        let to = at.clamp(0., 100.);
        spring.2 = at != to;
        spring.1.throw(at, if spring.2 { track.speed() / width.max(1.) * 100. } else { 0. }, to);
        self.frame = None;
        match slider {
            Slider::Sound => {
                let percent = self.now.sound.percent;
                self.set_level(Slider::Sound, percent, cx);
            }
            Slider::Warmth => self.keep_warmth(),
            _ => {}
        }
        cx.notify();
    }

    /// Returns whether anything is still moving.
    fn step_all(&mut self, cx: &App) -> bool {
        let t = Instant::now();
        let dt = self.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
        self.frame = Some(t);
        let moves = crate::motion::moves(cx);
        let mut moving = false;
        for slider in [Slider::Sound, Slider::Mic, Slider::Warmth].into_iter().chain((0..self.now.lights.len()).map(Slider::Light)) {
            self.spring_of(slider);
        }
        let dragged = self.dragging.as_ref().map(|(s, _)| *s);
        let levels: Vec<f32> = self.shown.iter().map(|s| self.along(s.0)).collect();
        for ((slider, shown, springy), level) in self.shown.iter_mut().zip(levels) {
            if dragged == Some(*slider) {
                continue;
            }
            shown.aim(level);
            if cx.reduce_motion() {
                shown.snap();
            }
            let spring = if crate::motion::reduced() {
                crate::motion::QUIET
            } else if *springy {
                crate::motion::THROWN
            } else {
                crate::motion::GLIDE
            };
            if shown.step(spring, dt) {
                moving = true;
            } else {
                *springy = false;
            }
        }
        if cx.reduce_motion() {
            self.turn.snap();
        } else if crate::motion::reduced() {
            self.turn.now = (self.turn.now + dt / crate::motion::ms(crate::motion::FADE_IN).as_secs_f32().max(1e-3)).min(1.);
            if self.turn.now >= 1. {
                self.turn.snap();
            } else {
                moving = true;
            }
        } else if self.turn.step_within(crate::motion::OPEN, dt, 0.002) {
            moving = true;
        }
        // Rings fill from empty each time they come into view.
        let rings_in = self.rings_in_sight(cx);
        if rings_in.is_some() && rings_in != self.rings_in {
            self.rings = crate::motion::Sprung::at(0.);
            self.rings.aim(1.);
        }
        self.rings_in = rings_in;
        if !moves {
            self.rings.snap();
        } else if rings_in.is_some() && self.rings.step_within(crate::motion::GLIDE, dt, 0.002) {
            moving = true;
        }
        // Set directly the first time, then on the spring.
        if let Some(h) = self.measured.get() {
            let tall = self.tall.get_or_insert(crate::motion::Sprung::at(h));
            tall.aim(h);
            if !moves {
                tall.snap();
            } else if tall.step(crate::motion::OPEN, dt) {
                moving = true;
            }
        }
        moving
    }

    fn rings_in_sight(&self, cx: &App) -> Option<View> {
        let pods = crate::airpods::connected(cx)?;
        if self.menu != Menu::All || crate::pods::module(&pods).rings.is_empty() {
            return None;
        }
        match self.view {
            View::Main => standing(&self.now, self.playing.is_some(), true, &self.wanted).iter().any(|t| t.what == What::Ours(Tile::AirPods)).then_some(View::Main),
            View::AirPods => Some(View::AirPods),
            _ => None,
        }
    }

    fn padding(&self) -> f32 {
        if self.menu == Menu::All { CC_PADDING } else { PADDING }
    }

    fn width(&self) -> f32 {
        match self.menu {
            Menu::All => WIDTH,
            // Wider, to fit each choice's end time.
            Menu::Focus => FOCUS_WIDTH,
            _ => MENU_WIDTH,
        }
    }

    fn step(&mut self, slider: Slider, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let now = self.raw(slider);
        let floor = slider.floor(&self.now);
        match event.keystroke.key.as_str() {
            "left" => self.set_level(slider, now.saturating_sub(5).max(floor), cx),
            "right" => self.set_level(slider, (now + 5).min(slider.most()), cx),
            _ => return,
        }
        if slider == Slider::Warmth {
            self.keep_warmth();
        }
        cx.stop_propagation();
    }

    /// One 5% step per 40 px scrolled.
    fn wheel(&mut self, slider: Slider, by: f32, cx: &mut Context<Self>) {
        self.scrolled += by;
        let at = self.raw(slider) as i32;
        let mut percent = at;
        while self.scrolled.abs() >= 40. {
            percent += if self.scrolled > 0. { 5 } else { -5 };
            self.scrolled -= 40. * self.scrolled.signum();
        }
        if percent != at {
            self.set_level(slider, (percent.clamp(slider.floor(&self.now) as i32, slider.most() as i32)) as u32, cx);
            if slider == Slider::Warmth {
                self.keep_warmth();
            }
        }
    }

    /// A thick bar filled white with a knob, its glyph on the fill (in a design with other sliders:
    /// filled in the accent, with that design's ends and handle); pressing the sound or mic glyph toggles mute. `name` is the accessible name.
    fn slider(&self, slider: Slider, name: String, icon: &'static str, press_icon: Option<fn(&mut Self, &mut Context<Self>)>, cx: &mut Context<Self>) -> impl IntoElement {
        let percent = self.level(slider);
        let shown = self.drawn_at(slider);
        let Drawn { before, after, fill, knob } = drawn(shown, self.track(slider).1);
        let id = slider.id();
        let kind = crate::look::kit().sliders;
        let own = kind == crate::look::Sliders::Knob;
        let (ink, paint) = if own { (color::level_ink(), color::level_knob()) } else { (color::on_accent(), color::accent_fill()) };
        let ends = if own { px(TRACK / 2.) } else { crate::look::ends(TRACK) };
        let icon_part = div().id(gpui::ElementId::NamedInteger(id.clone(), 2)).absolute().top_0().left(px(-before)).h_full().w(px(GLYPH_ROOM)).flex().items_center().justify_center().rounded_full().child(glyph(icon, 14., ink));
        let icon_part = match press_icon {
            Some(press) => {
                let muted = if slider == Slider::Mic { self.now.mic.muted } else { self.now.sound.muted };
                let said = if muted { "Unmute" } else { "Mute" };
                icon_part
                    .cursor_pointer()
                    .press()
                    .role(gpui::Role::Button)
                    .aria_label(said)
                    .tip(said)
                    .stop(cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| press(this, cx)))
            }
            None => icon_part,
        };
        let value = if slider == Slider::Warmth { warmth_said(percent).to_string() } else { format!("{percent}%") };
        div()
            .id(gpui::ElementId::NamedInteger(id, 1))
            .relative()
            .h(px(TRACK))
            .w_full()
            .flex_none()
            .cursor_pointer()
            .touch_drags()
            .rounded_full()
            .role(gpui::Role::Slider)
            .aria_label(name)
            .aria_numeric_value(f64::from(percent))
            .aria_value(value)
            .stop(cx)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| this.step(slider, e, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.press_slider(slider, f32::from(e.position.x), cx)))
            .on_scroll_wheel(cx.listener(move |this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.wheel(slider, f32::from(e.delta.pixel_delta(window.line_height()).y), cx);
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-before))
                    .right(px(-after))
                    .rounded(ends)
                    .overflow_hidden()
                    .bg(color::level_track())
                    // gpui clips to the track's box, not its rounded ends.
                    .child(div().h_full().w(px(fill)).rounded(ends).bg(rgb(paint)))
                    // (In light, the white fill's edge on a white card.)
                    .when(own, |d| d.child(div().absolute().top_0().left_0().size_full().rounded_full().border_1().border_color(color::hairline()))),
            )
            // Where 100% is, under the knob.
            .when(slider.most() > 100, |el| el.child(crate::ui::level_mark(GLYPH_ROOM + TRACK / 2. + self.track(slider).1 * 100. / slider.most() as f32)))
            // A sibling, not a child, so its shadow isn't clipped.
            .when(own, |d| d.child(div().absolute().top_0().left(px(knob)).size(px(TRACK)).rounded_full().bg(rgb(color::level_knob())).shadow(crate::look::knob_shadow())))
            .when(kind == crate::look::Sliders::Thick, |d| d.child(div().absolute().top(px(5.)).bottom(px(5.)).left(px(knob + TRACK - 9.)).w(px(3.)).rounded(px(1.5)).bg(rgb(ink))))
            .child(icon_part)
            .when(slider == Slider::Sound, |d| d.child(crate::look::placed("controls-sound")))
    }

    /// `press` toggles via the round button, and via the whole tile when there's no detail to open.
    #[allow(clippy::too_many_arguments)]
    fn line(&self, tile: Tile, icon: &'static str, title: &str, said: String, on: bool, press: Option<Box<dyn Fn(&mut Self, &mut Context<Self>)>>, cx: &mut Context<Self>) -> gpui::AnyElement {
        let detail = tile.detail(&self.now);
        let knob = div()
            .id((tile.word(), 1usize))
            .relative()
            .size(px(KNOB))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(color::round_off())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded_full()
                    .bg(rgb(color::accent_fill()))
                    .with_spring((tile.word(), 3usize), crate::motion::spring(crate::motion::SNAP).to(if on { 1f32 } else { 0f32 }), |el, t| el.opacity(t.clamp(0., 1.))),
            )
            .child(glyph(icon, 16., if on { color::on_accent() } else { color::text() }))
            .when(tile == Tile::Focus, |d| d.child(crate::look::placed("controls-focus")));
        let press: Option<std::rc::Rc<dyn Fn(&mut Self, &mut Context<Self>)>> = press.map(Into::into);
        // Under the button, out to the tile's edges. The button is what the keyboard and a screen
        // reader use.
        let whole = press.clone().filter(|_| detail.is_none()).map(|press| {
            let (down, side) = ((SMALL_TILE - LINE) / 2., INSET + EDGE);
            div()
                .id((tile.word(), 5usize))
                .absolute()
                .top(px(-down))
                .bottom(px(-down))
                .left(px(-side))
                .right(px(-side))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| press(this, cx)))
        });
        let knob = match press {
            Some(press) => knob
                // (Or the tile under it would be pressed too, and switch it back.)
                .occlude()
                .cursor_pointer()
                .press()
                .role(gpui::Role::Switch)
                .aria_label(title.to_string())
                .aria_description(said.clone())
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .stop(cx)
                .tip(format!("{} {title}", if on { "Turn Off" } else { "Turn On" }))
                .on_click(cx.listener(move |this, _, _, cx| press(this, cx)))
                .into_any_element(),
            None => knob.into_any_element(),
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            // (A monospaced font is a fifth wider.)
            .child(div().text_size(px(if title.len() > 12 && crate::look::font().ends_with("Mono") { text::CAPTION } else { text::CALLOUT })).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(title.to_string())))
            .child(div().text_size(px(text::META)).line_height(px(15.)).text_color(rgb(color::muted())).child(crate::tip::cut(said.clone())));
        let body_id: gpui::ElementId = if detail.is_some() { tile.more_id().into() } else { (tile.word(), 4usize).into() };
        let body = div().id(body_id).flex_1().min_w_0().h_full().flex().items_center().gap(px(4.)).pl(px(2.)).pr(px(4.)).rounded(crate::look::round(crate::look::shape::ROW)).child(words);
        let body = body.when(tile == Tile::Focus, |d| d.relative().child(crate::look::placed("controls-focus-more")));
        let body = match detail {
            Some(view) => body
                .cursor_pointer()
                .press_row()
                .role(gpui::Role::Button)
                .aria_label(format!("{title} Options"))
                .aria_description(said)
                .stop(cx)
                // No chevron, so "Do Not Disturb" fits unshortened.
                .on_click(cx.listener(move |this, _, window, cx| this.open_detail(view, window, cx)))
                .into_any_element(),
            None => body.into_any_element(),
        };
        div().relative().flex().items_center().gap(px(6.)).h(px(LINE)).flex_none().children(whole).child(knob).child(body).into_any_element()
    }

    fn tile_line(&self, tile: Tile, cx: &mut Context<Self>) -> gpui::AnyElement {
        let now = &self.now;
        match tile {
            Tile::Wifi => {
                let said = if now.networking_off {
                    "Networking Off".to_string()
                } else if !now.wifi_on {
                    "Off".to_string()
                } else {
                    now.wifi_name.clone().unwrap_or_else(|| if now.wired.is_some() { "Using Ethernet".into() } else { "Not Connected".into() })
                };
                let on = now.wifi_on && !now.networking_off;
                self.line(tile, if on { "wifi" } else { "wifi-off" }, "Wi-Fi", said, on, Some(Box::new(Self::toggle_wifi)), cx)
            }
            Tile::Network => {
                let said = match (&now.wired, &now.cable) {
                    _ if now.networking_off => "Networking Off".to_string(),
                    (Some(name), _) => wired_name(name),
                    (None, Some((_, false))) => "Cable Unplugged".to_string(),
                    _ => "Not Connected".to_string(),
                };
                self.line(tile, "network", "Network", said, now.wired.is_some(), None, cx)
            }
            Tile::Bluetooth => {
                let said = if !now.bluetooth_on { "Off".to_string() } else { now.paired.iter().find(|d| d.on).map_or("On".to_string(), |d| d.name.clone()) };
                self.line(tile, "bluetooth", "Bluetooth", said, now.bluetooth_on, Some(Box::new(Self::toggle_bluetooth)), cx)
            }
            Tile::Receiving => {
                let mode = now.receiving.unwrap_or_default();
                self.line(tile, "nearby", "Receiving", mode.said(crate::receiving::now()), mode.on(), Some(Box::new(Self::toggle_receiving)), cx)
            }
            Tile::Focus => {
                let focus = cx.global::<crate::notifications::Shared>().0.read(cx).focus;
                let clock = cx.global::<crate::settings::Now>().0.read(cx).bar.clock.clone();
                let (title, said) = match focus {
                    Some(f) => {
                        let (name, until) = crate::focus::said(&f, &clock);
                        (name, until.unwrap_or_else(|| "On".into()))
                    }
                    None => ("Do Not Disturb".to_string(), "Off".to_string()),
                };
                let icon = if focus.is_some_and(|f| f.kind == crate::focus::Kind::Sleep) { "bed" } else { "moon" };
                self.line(tile, icon, &title, said, focus.is_some(), Some(Box::new(|_, cx| crate::focus::toggle(cx))), cx)
            }
            Tile::Microphone => {
                let device = now.inputs.iter().find(|d| d.on).map(|d| d.name.clone()).filter(|n| !n.starts_with("Built-in"));
                let said = if now.mic.muted { "Muted".to_string() } else { device.unwrap_or_else(|| "On".into()) };
                self.line(tile, if now.mic.muted { "mic-off" } else { "mic" }, "Microphone", said, !now.mic.muted, Some(Box::new(Self::toggle_mic)), cx)
            }
            Tile::Dark => {
                let on = now.dark;
                self.line(tile, "contrast", "Dark", if on { "On" } else { "Off" }.to_string(), on, Some(Box::new(move |this, cx| {
                    set_dark(!on);
                    crate::settings::set(&["namios", "appearance", "look"], serde_json::json!(if on { "light" } else { "dark" }));
                    this.now.dark = !on;
                    this.set_here(cx);
                })), cx)
            }
            Tile::Night => {
                let focus = cx.global::<crate::notifications::Shared>().0.read(cx).focus;
                let sleeping = focus.is_some_and(|f| f.kind == crate::focus::Kind::Sleep);
                let said = match self.night.as_str() {
                    _ if sleeping => "On for Sleep",
                    "sunset" => "Sunset to Sunrise",
                    "always" => "Always",
                    _ => "Off",
                };
                // Back on in its previous mode (`NIGHT_WAS`), so pressing doesn't lose a schedule.
                self.line(tile, "sun-moon", "Night Light", said.to_string(), self.night != "off" || sleeping, Some(Box::new(|this, cx| {
                    let next = if this.night == "off" { was_on(&NIGHT_WAS, "always") } else { "off".to_string() };
                    this.set_night(&next, cx);
                })), cx)
            }
            Tile::KeepAwake => {
                let on = now.awake;
                let said = if on { "Until turned off" } else { "Off" };
                self.line(tile, if on { "eye" } else { "eye-off" }, "Keep Awake", said.to_string(), on, Some(Box::new(move |this, cx| {
                    if !demo() {
                        crate::running::set_awake(!on);
                    }
                    this.now.awake = !on;
                    this.set_here(cx);
                })), cx)
            }
            Tile::Power => {
                let (on, said) = self.power_now(cx);
                let press: Box<dyn Fn(&mut Self, &mut Context<Self>)> = if self.now.limit.is_some() {
                    Box::new(move |this, cx| {
                        let next = if on { "off".to_string() } else { was_on(&QUIET_WAS, "always") };
                        this.set_quiet(&next, cx);
                    })
                } else {
                    // No CPU limit available: toggle power-saver.
                    Box::new(move |this, cx| this.set_mode(if on { "balanced" } else { "power-saver" }, cx))
                };
                self.line(tile, "leaf", "Energy", said, on, Some(press), cx)
            }
            Tile::Screens => {
                let mirrored = mirroring();
                let said = if mirrored { "Mirrored".to_string() } else { format!("{} screens", now.screens.len()) };
                self.line(tile, "monitor", "Screens", said, mirrored, Some(Box::new(move |this, cx| {
                    go("/etc/namios/screens", &[if mirrored { "extend" } else { "mirror" }]);
                    this.set_here(cx);
                })), cx)
            }
            Tile::Rotation => {
                let turns = now.turns == Some(true);
                self.line(tile, "screen-turn", "Rotation", if turns { "Automatic" } else { "Locked" }.to_string(), turns, Some(Box::new(move |this, cx| {
                    go("/etc/namios/screens", &["rotate", if turns { "lock" } else { "free" }]);
                    this.now.turns = Some(!turns);
                    this.set_here(cx);
                })), cx)
            }
            Tile::Keyboard => {
                let shown = crate::keyboard::shown();
                self.line(tile, "keyboard", "Keyboard", if shown { "On screen" } else { "Off" }.to_string(), shown, Some(Box::new(move |this, cx| {
                    crate::keyboard::toggle(cx);
                    this.now.keyboard = keyboard();
                    this.set_here(cx);
                })), cx)
            }
            Tile::Vpn => {
                let up: Vec<Device> = now.vpns.iter().filter(|v| v.on).cloned().collect();
                let said = match up.as_slice() {
                    [] => "Not Connected".to_string(),
                    [one] => one.name.clone(),
                    more => format!("{} connected", more.len()),
                };
                let first = now.vpns.first().cloned();
                self.line(tile, "shield", "VPN", said, !up.is_empty(), Some(Box::new(move |this, cx| {
                    // When on, disconnect every active VPN; when off, connect the first.
                    if up.is_empty() {
                        if let Some(v) = &first {
                            this.vpn(v, true, cx);
                        }
                    } else {
                        for v in &up {
                            this.vpn(v, false, cx);
                        }
                    }
                })), cx)
            }
            Tile::Timer => {
                let said = self.timer.map_or("Off".to_string(), |left| format!("{} left", crate::island::clock_of(left)));
                let press: Option<Box<dyn Fn(&mut Self, &mut Context<Self>)>> = self.timer.map(|_| -> Box<dyn Fn(&mut Self, &mut Context<Self>)> {
                    Box::new(|this, cx| {
                        crate::island::stop_timer(cx);
                        this.timer = None;
                        this.set_here(cx);
                    })
                });
                self.line(tile, "clock", "Timer", said, self.timer.is_some(), press, cx)
            }
            Tile::Accessibility => {
                let on: Vec<&str> = self.access(cx).into_iter().filter(|(_, _, on)| *on).map(|(_, name, _)| name).collect();
                let said = match on.as_slice() {
                    [] => "Off".to_string(),
                    [one] => one.to_string(),
                    more => format!("{} on", more.len()),
                };
                self.line(tile, "accessibility", "Accessibility", said, !on.is_empty(), None, cx)
            }
            Tile::Windows => {
                let mode = now.windows.unwrap_or("scrolling");
                let (_, label, icon) = crate::look::WINDOWS_MODES.iter().copied().find(|(m, _, _)| *m == mode).unwrap_or(crate::look::WINDOWS_MODES[0]);
                self.line(tile, icon, "Windows", label.to_string(), false, None, cx)
            }
            Tile::Brightness | Tile::Sound | Tile::AirPods | Tile::Media | Tile::Capture => div().into_any_element(),
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (name, picture) = self.who.clone();
        let face = match picture {
            Some(file) => div().size(px(HEAD)).flex_none().rounded_full().overflow_hidden().child(gpui::img(file).size_full().object_fit(gpui::ObjectFit::Cover)),
            None => div().size(px(HEAD)).flex_none().rounded_full().bg(color::round_off()).text_color(rgb(color::text())).text_size(px(text::META)).flex().items_center().justify_center().font_weight(FontWeight::SEMIBOLD).child(crate::polkit::initial(&name)),
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .h(px(HEAD + 4.))
            .px(px(4.))
            .child(div().flex().flex_1().min_w_0().items_center().gap(px(8.)).child(face).child(div().child(crate::tip::cut(name))))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(6.))
                    .child(head_button("lock", "lock", "Lock", cx).on_click(|_, window, _| {
                        window.remove_window();
                        power::lock();
                    }))
                    .child(head_button("power", "power", "Power", cx).on_click(cx.listener(|this, _, window, cx| {
                        this.choosing = power::Choosing::default();
                        this.open_detail(View::Leave, window, cx);
                    })))
                    .child(head_button("settings", "settings", "Settings", cx).on_click(|_, window, _| {
                        window.remove_window();
                        niri::open_settings("");
                    })),
            )
    }

    fn sound_card(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let now = &self.now;
        let sound_icon = self.sound_icon(cx);
        let output = now.outputs.iter().find(|d| d.on).map_or_else(|| if now.outputs.is_empty() { "No Output".to_string() } else { String::new() }, |d| d.name.clone());
        let tip = if output.is_empty() { "Output".to_string() } else { format!("Playing on {output}") };
        let more = div()
            .id(Tile::Sound.more_id())
            .size(px(OUTPUT))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .bg(color::round_off())
            .press_row()
            .role(gpui::Role::Button)
            .aria_label("Sound Output")
            .aria_description(output)
            .tip(tip)
            .stop(cx)
            .on_click(cx.listener(|this, _, window, cx| this.open_detail(View::Sound, window, cx)))
            .child(glyph("speaker", 14., color::text()));
        let slider = self.slider(Slider::Sound, "Sound".into(), sound_icon, Some(Self::toggle_sound), cx);
        wide_module("cc-sound", "Sound")
            .child(title_row("Sound", None))
            .child(div().flex().items_center().gap(px(OUTPUT_GAP)).child(div().flex_1().min_w_0().child(slider)).child(more))
    }

    fn airpods(&self, cx: &App) -> Option<crate::pods::Pods> {
        let connected: Vec<crate::pods::Pods> = crate::airpods::entity(cx)?.read(cx).all.iter().filter(|p| p.connected).cloned().collect();
        pods_of(self.now.outputs.iter().find(|d| d.on)?, &connected)
    }

    /// One battery ring for both buds while equal.
    fn airpods_card(&self, pods: &crate::pods::Pods, cx: &mut Context<Self>) -> gpui::Div {
        let kind = pods.kind();
        let shown = crate::pods::module(pods);
        let art = match kind.shape {
            crate::pods::Shape::OverEar => div().flex_none().child(glyph("headphones", 18., color::text())),
            _ => div().flex().flex_none().items_end().gap(px(1.)).child(crate::pods_art::bud(true, &kind, 22., color::text())).child(crate::pods_art::bud(false, &kind, 22., color::text())),
        };
        let battery = crate::pods::battery_said(pods);
        let head = div()
            .id(Tile::AirPods.more_id())
            .h(px(30.))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(2.))
            .pr(px(4.))
            .rounded(crate::look::round(crate::look::shape::ROW))
            .cursor_pointer()
            .press_row()
            .role(gpui::Role::Button)
            .aria_label(format!("{} Options", pods.name))
            .aria_description(battery)
            .tip("AirPods Settings")
            .stop(cx)
            .on_click(cx.listener(|this, _, window, cx| this.open_detail(View::AirPods, window, cx)))
            .child(art)
            .child(div().flex_1().min_w_0().child(module_title(pods.name.clone())))
            .child(glyph("chevron", 14., color::muted()));
        let rings = (!shown.rings.is_empty()).then(|| div().flex().justify_around().pt(px(2.)).children(shown.rings.iter().map(|(ring, c)| pods_battery(*ring, *c, self.rings.now))));
        let segments = (!shown.noise.is_empty()).then(|| self.noise_segments(pods, shown.noise, cx));
        let conversation = shown.conversation.then(|| {
            let (address, on) = (pods.address.clone(), pods.conversation.unwrap_or(true));
            div()
                .id("airpods-conversation")
                .h(px(32.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .pl(px(2.))
                .pr(px(2.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .cursor_pointer()
                .press_row()
                .role(gpui::Role::Switch)
                .aria_label("Lower Volume When You Speak")
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .stop(cx)
                .on_click(cx.listener(move |_, _, _, cx| crate::airpods::set_conversation(&address, !on, cx)))
                .child(div().text_size(px(text::CALLOUT)).child("Lower Volume When You Speak"))
                .child(surface::switch("airpods-conversation-switch", on))
        });
        module().gap(px(8.)).child(head).children(rings).children(segments).children(conversation)
    }

    /// Follows changes made on the stem.
    fn noise_segments(&self, pods: &crate::pods::Pods, modes: &'static [crate::pods::Noise], cx: &mut Context<Self>) -> gpui::Div {
        let segments = modes.iter().map(|mode| {
            let (mode, address) = (*mode, pods.address.clone());
            let on = pods.noise == Some(mode);
            round_choice(format!("airpods-noise-{}", mode.word()), mode.icon(), mode.short(), on)
                .aria_label(crate::pods::noise_said(mode, on))
                .tip(mode.said())
                .stop(cx)
                .on_click(cx.listener(move |_, _, _, cx| crate::airpods::set_noise(&address, mode, cx)))
        });
        div().flex().gap(px(4.)).children(segments)
    }

    fn airpods_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let Some(pods) = crate::airpods::connected(cx) else {
            let top = self.top("AirPods", None, true, cx);
            return div().flex().flex_col().gap(px(8.)).child(top).child(self.body_of(Vec::new(), "Not Connected", ("Bluetooth Settings", "bluetooth"), cx));
        };
        let top = self.top(&pods.name, None, true, cx);
        let shown = crate::pods::module(&pods);
        let rings = (!shown.rings.is_empty()).then(|| div().flex().justify_around().py(px(6.)).children(shown.rings.iter().map(|(ring, c)| pods_battery(*ring, *c, self.rings.now))));
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        if !shown.noise.is_empty() {
            rows.push(surface::section("Noise Control").pt(px(4.)).into_any_element());
            for (i, mode) in shown.noise.iter().enumerate() {
                let (mode, address) = (*mode, pods.address.clone());
                let on = pods.noise == Some(mode);
                rows.push(self.device_row(420 + i, mode.icon(), mode.said().to_string(), on, div(), move |_, _, cx| crate::airpods::set_noise(&address, mode, cx), cx));
            }
        }
        rows.push(surface::section("Settings").pt(px(6.)).into_any_element());
        if shown.conversation {
            let (address, on) = (pods.address.clone(), pods.conversation.unwrap_or(true));
            rows.push(self.switch_row(430, "Lower Volume When You Speak", on, move |_, cx| crate::airpods::set_conversation(&address, !on, cx), cx));
        }
        // A just-pressed value wins until the settings update.
        let pause = self.a11y.iter().find(|(k, _)| *k == "ear-detection").map_or_else(|| cx.global::<crate::settings::Now>().0.read(cx).airpods.pause, |(_, on)| *on);
        rows.push(self.switch_row(431, "Automatic Ear Detection", pause, move |this, cx| {
            crate::settings::set(&["namios", "airpods", "ear-detection"], serde_json::json!(!pause));
            this.a11y.retain(|(k, _)| *k != "ear-detection");
            this.a11y.push(("ear-detection", !pause));
            this.set_here(cx);
        }, cx));
        let address = pods.address.clone();
        rows.push(self.row(432, "Disconnect".into(), false, div(), move |this, _, cx| {
            go("bluetoothctl", &["disconnect", &address]);
            this.set_here(cx);
        }, cx).into_any_element());
        div().flex().flex_col().gap(px(8.)).child(top).children(rings).child(div().flex().flex_col().gap(px(2.)).children(rows)).child(to_settings(("Bluetooth Settings", "bluetooth"), cx))
    }

    /// Control Center uses `airpods_card` instead.
    fn airpods_part(&mut self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let pods = self.airpods(cx)?;
        let kind = pods.kind();
        let ink = crate::airpods::Ink::bar();
        let battery = |name: &str, c: Option<crate::pods::Charge>| {
            let said = if name.is_empty() { String::new() } else { format!("{name} ") };
            c.map(|c| div().flex().items_center().gap(px(6.)).child(crate::airpods::ring(Some(c), 14., 1., ink)).child(format!("{said}{}%", c.percent)))
        };
        let batteries: Vec<gpui::Div> = [battery("L", pods.left), battery("R", pods.right), battery("", pods.single), battery("Case", pods.case)].into_iter().flatten().collect();
        let modes = crate::pods::noise_of(&kind, pods.noise);
        let rows: Vec<gpui::AnyElement> = modes
            .iter()
            .enumerate()
            .map(|(i, mode)| {
                let (mode, address) = (*mode, pods.address.clone());
                let on = pods.noise == Some(mode);
                let right = div().when(on, |r| r.child(glyph("check", 14., color::text())));
                self.row(400 + i, mode.said().to_string(), on, right, move |_, _, cx| crate::airpods::set_noise(&address, mode, cx), cx).into_any_element()
            })
            .collect();
        let conversation = kind.conversation.then(|| {
            let (address, on) = (pods.address.clone(), pods.conversation.unwrap_or(true));
            self.switch_row(410, "Lower Volume When You Speak", on, move |_, cx| crate::airpods::set_conversation(&address, !on, cx), cx)
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(surface::section(pods.name.clone()).pt(px(4.)))
                .when(!batteries.is_empty(), |d| d.child(div().h(px(28.)).px(px(10.)).flex().items_center().gap(px(14.)).text_size(px(text::META)).text_color(rgb(color::muted())).children(batteries)))
                .when(!rows.is_empty(), |d| d.child(surface::section("Noise Control").pt(px(6.))).children(rows))
                .children(conversation),
        )
    }

    /// None if nothing can be dimmed.
    fn display_card(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let lights = &self.now.lights;
        if lights.is_empty() {
            return None;
        }
        let mut d = wide_module("cc-display", "Display");
        for (i, light) in lights.iter().enumerate() {
            let (heading, name) = if lights.len() > 1 { (light.name.clone(), format!("Brightness, {}", light.name)) } else { ("Display".to_string(), "Brightness".to_string()) };
            d = d.child(title_row(heading, None)).child(self.slider(Slider::Light(i), name, crate::levels::sun_glyph(light.percent), None, cx));
        }
        Some(d)
    }

    /// Runs off the UI thread; on failure the next read restores the actual mode.
    fn set_windows(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        let Some(script) = crate::look::windows_switch() else { return };
        if self.now.windows == Some(mode) {
            return;
        }
        self.now.windows = Some(mode);
        self.set_here(cx);
        if demo() {
            return;
        }
        std::thread::spawn(move || {
            if let Err(e) = crate::look::switch_windows(&script, mode) {
                eprintln!("nami-desktop: couldn't switch windows to {mode}: {}", e.trim());
            }
        });
    }

    fn media_card(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let playing = self.playing.clone()?;
        // `said` labels tooltip and screen reader; `what` is the playerctl command.
        let control = |id: &'static str, icon: &'static str, size: f32, said: &'static str, what: &'static str| glyph_button(id, icon, size, said, cx).on_click(move |_, _, _| go("playerctl", &[what]));
        let cover = div().size(px(44.)).flex_none().rounded(crate::look::round(crate::look::shape::ROW)).overflow_hidden().bg(color::round_off()).flex().items_center().justify_center().child(match playing.art.clone() {
            Some(file) => gpui::img(file).size_full().object_fit(gpui::ObjectFit::Cover).into_any_element(),
            None => glyph("music", 20., color::muted()).into_any_element(),
        });
        let by = [playing.artist.clone(), playing.app.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        Some(
            module()
                .id("cc-media")
                .role(gpui::Role::Group)
                .aria_label("Now Playing")
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(cover)
                .child(div().flex().flex_col().flex_1().min_w_0().child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(playing.title.clone()))).when(!by.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(by)))))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .child(control("music-before", "previous", 17., "Previous", "previous"))
                        .child(control("music-go", if playing.going { "pause" } else { "play" }, 20., if playing.going { "Pause" } else { "Play" }, "play-pause"))
                        .child(control("music-after", "next", 17., "Next", "next")),
                ),
        )
    }

    /// Each closes Control Center first so it isn't captured.
    fn capture_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let recording = cx.global::<crate::capture::Shared>().0.read(cx).recording.is_some();
        let tools: &[(&'static str, &'static str, &'static str, &'static str)] = if recording {
            &[("capture-stop", "stop", "Stop Recording", "stop")]
        } else {
            &[("capture-screen", "camera", "Screenshot of Entire Screen", "screen"), ("capture-area", "area", "Screenshot of Selected Area", "area"), ("capture-text", "scan-text", "Extract Text", "text"), ("capture-record", "record-screen", "Record Entire Screen", "record")]
        };
        let buttons = tools.iter().map(|&(id, icon, said, what)| {
            round_button(id, icon, said, recording, cx).on_click(cx.listener(move |_, _, window, cx| {
                window.remove_window();
                // Wait until the panel is off the screen.
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    let _ = cx.update(|cx| crate::capture::take(what, cx));
                })
                .detach();
            }))
        });
        module()
            .justify_between()
            .child(div().pl(px(2.)).text_size(px(text::CALLOUT)).line_height(px(15.)).font_weight(FontWeight::SEMIBOLD).child(if recording { "Recording" } else { "Screenshot" }))
            .child(div().flex().gap(px(6.)).children(buttons))
    }

    /// The components' tiles that stand here run; any other is let go.
    fn follow_components(&mut self, all: &[Stands], cx: &mut Context<Self>) {
        let wanted: Vec<(&str, Size)> = all.iter().filter_map(|t| if let What::Component(id) = &t.what { Some((id.as_str(), t.size)) } else { None }).collect();
        let (keep, gone) = std::mem::take(&mut self.tiles).into_iter().partition(|(id, _)| wanted.iter().any(|w| w.0 == id));
        self.tiles = keep;
        for (_, view) in gone {
            component_view::close(view, cx);
        }
        for (id, size) in wanted {
            let had = self.tiles.iter().find(|t| t.0 == id).map(|t| t.1.clone());
            let view = had.or_else(|| {
                let component = crate::component_desk::tiles(cx).iter().find(|c| c.id == id)?.clone();
                let view = component_view::open(component, Place::Tile, cx);
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                self.tiles.push((id.to_string(), view.clone()));
                Some(view)
            });
            if let Some(view) = view {
                view.update(cx, |v, _| v.size = size);
            }
        }
    }

    fn open_component(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(component) = crate::component_desk::tiles(cx).iter().find(|c| c.id == id).cloned() else { return };
        self.leave_component(cx);
        let view = component_view::open(component, Place::Panel, cx);
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        self.behind = Some(view);
        self.open_detail(View::Component, window, cx);
    }

    fn leave_component(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.behind.take() {
            component_view::close(view, cx);
            // (Allowed there, its tile runs too.)
            for (_, view) in &self.tiles {
                view.update(cx, |v, cx| v.look_again(cx));
            }
        }
    }

    /// The whole of it opens its view, when there is one or it has to be allowed first.
    fn component_tile(&self, id: &str, size: Size, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let Some(view) = self.tiles.iter().find(|t| t.0 == id).map(|t| t.1.clone()) else { return module().id(id.to_string()) };
        let v = view.read(cx);
        let opens = v.needs_a_hand() || v.component.program.as_ref().is_some_and(|p| !p.program.view.is_empty());
        let (bare, name) = (v.to_the_edge(), v.component.name.clone());
        let d = component_view::tile::framed(size, bare).id(gpui::ElementId::Name(format!("cc-{id}").into())).aria_label(name).child(view);
        let id = id.to_string();
        if !opens {
            return d.role(gpui::Role::Group);
        }
        d.cursor_pointer().role(gpui::Role::Button).press_row().stop(cx).on_click(cx.listener(move |this, _, window, cx| this.open_component(&id, window, cx)))
    }

    fn small_module(&self, tile: Tile, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let d = match tile {
            Tile::Capture => self.capture_card(cx),
            _ => module().justify_center().child(self.tile_line(tile, cx)),
        };
        d.id(gpui::ElementId::Name(format!("cc-{}", tile.word()).into())).min_h(px(SMALL_TILE)).role(gpui::Role::Group).aria_label(tile.name())
    }

    /// A small one as wide as all of Control Center has what's chosen most at its right.
    fn wider_module(&self, tile: Tile, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        if tile == Tile::Capture {
            return self.small_module(tile, cx);
        }
        let quick = self.quick(tile, cx);
        module()
            .id(gpui::ElementId::Name(format!("cc-{}", tile.word()).into()))
            .h(px(SMALL_TILE))
            .role(gpui::Role::Group)
            .aria_label(tile.name())
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(self.tile_line(tile, cx)))
            .child(div().flex().flex_none().gap(px(6.)).children(quick))
    }

    fn quick(&self, tile: Tile, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let word = |id: &'static str, label: &'static str, said: &'static str, cx: &App| {
            div().id(id).h(px(OUTPUT)).px(px(12.)).flex().flex_none().items_center().rounded_full().bg(color::round_off()).text_size(px(text::META)).font_weight(FontWeight::MEDIUM).cursor_pointer().occlude().press().role(gpui::Role::Button).aria_label(said).stop(cx).child(label)
        };
        match tile {
            Tile::Windows => {
                let now = self.now.windows.unwrap_or("scrolling");
                crate::look::WINDOWS_MODES.iter().map(|&(mode, label, icon)| round_button(mode, icon, label, mode == now, cx).occlude().on_click(cx.listener(move |this, _, _, cx| this.set_windows(mode, cx))).into_any_element()).collect()
            }
            Tile::Focus if cx.global::<crate::notifications::Shared>().0.read(cx).focus.is_none() => {
                use crate::focus::Choice;
                [("focus-hour", "1 hour", "Do Not Disturb for 1 hour", Choice::Hour), ("focus-tomorrow", "Until tomorrow", "Do Not Disturb until tomorrow morning", Choice::Tomorrow)]
                    .into_iter()
                    .map(|(id, label, said, choice)| word(id, label, said, cx).on_click(cx.listener(move |this, _, _, cx| {
                        crate::focus::set(Some(choice), cx);
                        this.set_here(cx);
                    })).into_any_element())
                    .collect()
            }
            Tile::Timer if self.timer.is_some() => vec![word("timer-more-time", "+1 min", "Add 1 Minute", cx).on_click(cx.listener(|this, _, _, cx| {
                crate::island::more_time(60, cx);
                this.set_here(cx);
            })).into_any_element()],
            Tile::Timer => [("timer-5", "5 min", "Start a timer of 5 minutes", 300), ("timer-15", "15 min", "Start a timer of 15 minutes", 900), ("timer-30", "30 min", "Start a timer of 30 minutes", 1800)]
                .into_iter()
                .map(|(id, label, said, secs)| word(id, label, said, cx).on_click(cx.listener(move |this, _, _, cx| {
                    crate::island::start_timer(secs, cx);
                    this.timer = Some(secs);
                    this.set_here(cx);
                })).into_any_element())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// One of any size, as wide as where it's put.
    fn module_of(&self, t: &Stands, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let none = || div().id("none");
        let d = match &t.what {
            What::Component(id) => self.component_tile(id, t.size, cx),
            What::Ours(Tile::Brightness) => self.display_card(cx).unwrap_or_else(none),
            What::Ours(Tile::Sound) => self.sound_card(cx),
            What::Ours(Tile::AirPods) => crate::airpods::connected(cx).map_or_else(none, |p| self.airpods_card(&p, cx).id("cc-airpods")),
            What::Ours(Tile::Media) => self.media_card(cx).unwrap_or_else(none),
            What::Ours(tile) if t.size == Size::Medium => self.wider_module(*tile, cx),
            What::Ours(tile) => self.small_module(*tile, cx),
        };
        if t.size != Size::Medium {
            return d;
        }
        let (heights, name) = (self.heights.clone(), t.name.clone());
        d.relative().child(gpui::canvas(move |b, _, _| { heights.borrow_mut().insert(name.clone(), f32::from(b.size.height) / crate::look::scale()); }, |_, _, _, _| {}).absolute().top_0().left_0().size_full())
    }

    fn cards_room(&self) -> f32 {
        (self.screen_height / crate::look::scale() * 0.8 - CC_PADDING * 2. - MARGIN - HEAD - 4. - GAP).max(200.)
    }

    /// Three connections share one module, as tall as two small ones.
    fn shared_module(&self, all: &[Stands], three: [usize; 3], cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let lines: Vec<_> = three.iter().filter_map(|i| if let What::Ours(tile) = all[*i].what { Some(self.tile_line(tile, cx)) } else { None }).collect();
        module().id("cc-connect").role(gpui::Role::Group).aria_label("Connectivity").h(px(LARGE_TILE)).justify_center().gap(px(LINE_GAP)).children(lines)
    }

    fn band(&self, band: &Band, all: &[Stands], cx: &mut Context<Self>) -> gpui::AnyElement {
        let columns = match band {
            Band::Wide(i) => return self.module_of(&all[*i], cx).into_any_element(),
            Band::Columns(columns) => columns,
        };
        let most = high(&columns[0]).max(high(&columns[1]));
        let beside_three = columns.iter().flatten().any(|c| matches!(c, Stood::Shared(_)));
        let column = |cells: &[Stood], cx: &mut Context<Self>| {
            // (One beside the connections with none under it is as tall as they are.)
            let tall = beside_three && cells.len() == 1 && high(cells) < most;
            // (Each in its own box: a module's padding would make a lone one wider than half.)
            div().flex_1().min_w_0().flex().flex_col().gap(px(GAP)).children(cells.iter().map(|c| match c {
                Stood::One(i) => div().w_full().flex().flex_col().when(tall, |d| d.h(px(LARGE_TILE))).child(self.module_of(&all[*i], cx).flex_1()).into_any_element(),
                Stood::Shared(three) => self.shared_module(all, *three, cx).into_any_element(),
            }).collect::<Vec<_>>())
        };
        div().flex().gap(px(GAP)).child(column(&columns[0], cx)).child(column(&columns[1], cx)).into_any_element()
    }

    fn standing(&self, cx: &App) -> Vec<Stands> {
        standing(&self.now, self.playing.is_some(), crate::airpods::connected(cx).is_some(), &self.wanted)
    }

    fn main(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let all = self.standing(cx);
        self.follow_components(&all, cx);
        let cards: Vec<_> = bands_of(&all).iter().map(|b| self.band(b, &all, cx)).collect();
        let cards = div().flex().flex_col().gap(px(GAP)).children(cards).child(surface::words_ground(surface::foot().child(surface::foot_row("edit-controls", "Edit Controls", None, cx).on_click(cx.listener(|this, _, window, cx| this.begin_edit(window, cx)))).child(keyboard_shortcuts(cx))));
        // Tab scrolls the focused item into view.
        let room = self.cards_room();
        crate::look::set_scroller(self.main_scroll.clone());
        div().flex().flex_col().gap(px(GAP)).child(surface::words_ground(self.header(cx))).child(div().id("cc-cards").mr(px(-crate::look::shadow_room())).pr(px(crate::look::shadow_room())).pb(px(crate::look::shadow_room())).max_h(px(room)).overflow_y_scroll().track_scroll(&self.main_scroll).child(cards))
    }

    /// Content is measured at layout and revealed as the frame grows.
    fn turning(&self, body: gpui::Div, moves: bool) -> gpui::Div {
        let t = self.turn.now.clamp(0., 1.);
        let shift = if crate::motion::reduced() { 0. } else { (1. - t) * 16. * if self.forward { 1. } else { -1. } };
        let measured = self.measured.clone();
        let content = body.flex_none().relative().left(px(shift)).opacity(t).child(
            gpui::canvas(
                move |bounds, window, _| {
                    let h = f32::from(bounds.size.height);
                    if measured.get() != Some(h) {
                        measured.set(Some(h));
                        // This frame is already laid out; refresh so the next one uses the measurement.
                        window.on_next_frame(|window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        let shadow = crate::look::shadow_room().max(CC_PADDING);
        div().flex().flex_col().mr(px(-shadow)).pr(px(shadow)).ml(px(-CC_PADDING)).pl(px(CC_PADDING)).overflow_hidden().when_some(self.tall.filter(|_| moves), |d, tall| d.h(gpui::px(tall.now))).child(content)
    }

    fn toggle_sound(&mut self, cx: &mut Context<Self>) {
        go("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
        self.now.sound.muted = !self.now.sound.muted;
        self.set_here(cx);
    }

    fn toggle_wifi(&mut self, cx: &mut Context<Self>) {
        if self.now.networking_off {
            go("nmcli", &["networking", "on"]);
            self.now.networking_off = false;
            self.set_here(cx);
            return;
        }
        self.now.wifi_on = !self.now.wifi_on;
        go("nmcli", &["radio", "wifi", if self.now.wifi_on { "on" } else { "off" }]);
        self.set_here(cx);
    }

    /// Permanent "Everyone" is set in Settings.
    fn toggle_receiving(&mut self, cx: &mut Context<Self>) {
        let next = if self.now.receiving.is_some_and(crate::receiving::Mode::on) { crate::receiving::Mode::Off } else { crate::receiving::for_a_while() };
        self.set_receiving(next, cx);
    }

    fn set_receiving(&mut self, mode: crate::receiving::Mode, cx: &mut Context<Self>) {
        self.now.receiving = Some(mode);
        if !demo() {
            std::thread::spawn(move || crate::receiving::set(mode));
        }
        self.set_here(cx);
    }

    fn receiving_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        use crate::receiving::Mode;
        let mode = self.now.receiving.unwrap_or_default();
        let top = self.top("Receiving", Some((mode.on(), Self::toggle_receiving)), true, cx);
        let mut choices = vec![(Mode::Off, "Off".to_string()), (crate::receiving::for_a_while(), "Everyone for 10 Minutes".to_string())];
        if mode == Mode::Everyone {
            choices.push((Mode::Everyone, "Everyone".to_string()));
        }
        let rows: Vec<gpui::AnyElement> = choices
            .into_iter()
            .enumerate()
            .map(|(i, (choice, label))| {
                let on = std::mem::discriminant(&choice) == std::mem::discriminant(&mode);
                let right = div().when(on, |d| d.when_some(match mode {
                    Mode::Until(until) => Some(mode.said(crate::receiving::now())).filter(|_| until > 0),
                    _ => None,
                }, |d, left| d.child(left)).child(glyph("check", 14., color::text())));
                self.row(400 + i, label, on, right, move |this, _, cx| {
                    // Choosing it again restarts its 10 minutes.
                    let choice = if matches!(choice, Mode::Until(_)) { crate::receiving::for_a_while() } else { choice };
                    this.set_receiving(choice, cx);
                }, cx).into_any_element()
            })
            .collect();
        let name = if demo() { "Ada's Laptop".to_string() } else { crate::receiving::name() };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(top)
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
            .child(aside(format!("Phones and computers nearby with LocalSend can send files to \u{201c}{name}\u{201d}. Files go to Downloads.")))
            .child(to_settings(("Sharing Settings", "sharing"), cx))
    }

    fn toggle_bluetooth(&mut self, cx: &mut Context<Self>) {
        self.now.bluetooth_on = !self.now.bluetooth_on;
        let on = self.now.bluetooth_on;
        if on && !demo() {
            // Blocked by a radio switch (rfkill), it's unblocked first; a failure is said, not kept quiet.
            cx.spawn(async move |this, cx| {
                let done = cx
                    .background_executor()
                    .spawn(async {
                        let _ = run("rfkill", &["unblock", "bluetooth"]);
                        crate::bounded::text("bluetoothctl", &["power", "on"], Duration::from_secs(8)).contains("succeeded")
                    })
                    .await;
                if !done {
                    let _ = this.update(cx, |this, cx| {
                        this.now.bluetooth_on = false;
                        cx.notify();
                    });
                    go("notify-send", &["-a", "Bluetooth", "-i", "bluetooth", "--", "Bluetooth", "Bluetooth couldn't be turned on."]);
                }
            })
            .detach();
        } else {
            go("bluetoothctl", &["power", if on { "on" } else { "off" }]);
        }
        self.set_here(cx);
    }

    /// Back is left out in a standalone menu.
    fn top(&mut self, title: &str, switch: Option<(bool, fn(&mut Self, &mut Context<Self>))>, back: bool, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(28.))
            .when(!back, |d| d.child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_string())))
            .when(back, |d| d.child(
                div()
                    .id("back")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h_full()
                    .pr(px(8.))
                    .cursor_pointer()
                    .press_row()
                    .rounded(crate::look::round(crate::look::shape::ROW))
                    .role(gpui::Role::Button)
                    .aria_label(format!("Back from {title}"))
                    .stop(cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
                    .child(glyph("back", 16., color::text()))
                    .child(title.to_string()),
            ))
            .when_some(switch, |d, (on, press)| {
                d.child(
                    div()
                        .id("switch")
                        .flex_none()
                        .rounded_full()
                        .cursor_pointer()
                        .press()
                        .role(gpui::Role::Switch)
                        .aria_label(title.to_string())
                        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                        .stop(cx)
                        .on_click(cx.listener(move |this, _, _, cx| press(this, cx)))
                        .child(surface::switch("switch", on)),
                )
            })
    }

    fn row(&mut self, id: usize, name: String, on: bool, right: gpui::Div, press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> impl IntoElement {
        surface::list_row(id)
            .h(px(LIST_ROW))
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .when(on, |d| d.aria_description("Selected"))
            .stop_in(&self.rows, cx)
            .on_click(cx.listener(move |this, _, window, cx| press(this, window, cx)))
            .child(div().flex_1().min_w_0().when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(crate::tip::cut(name)))
            .child(div().flex_none().text_size(px(text::META)).text_color(rgb(color::muted())).child(right.flex().items_center().gap(px(8.))))
    }

    /// Accent-coloured while connected or in use; no checkmark.
    #[allow(clippy::too_many_arguments)]
    fn device_row(&mut self, id: usize, icon: &'static str, name: String, on: bool, right: gpui::Div, press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> gpui::AnyElement {
        let round = div()
            .size(px(ROW_ICON))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(if on { rgb(color::accent_fill()) } else { color::round_off() })
            .child(glyph(icon, 14., if on { color::on_accent() } else { color::text() }));
        surface::list_row(id)
            .h(px(LIST_ROW))
            .pl(px(6.))
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .when(on, |d| d.aria_description("Connected"))
            .stop_in(&self.rows, cx)
            .on_click(cx.listener(move |this, _, window, cx| press(this, window, cx)))
            .child(round)
            .child(div().flex_1().min_w_0().when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(crate::tip::cut(name)))
            .child(div().flex_none().text_size(px(text::META)).text_color(rgb(color::muted())).child(right.flex().items_center().gap(px(6.))))
            .into_any_element()
    }

    fn body_of(&mut self, rows: Vec<gpui::AnyElement>, empty: &str, settings: (&'static str, &'static str), cx: &App) -> gpui::Div {
        div().flex().flex_col().gap(px(8.)).child(self.list_of(rows, empty, 88.)).child(to_settings(settings, cx))
    }

    fn list_of(&mut self, rows: Vec<gpui::AnyElement>, empty: &str, empty_height: f32) -> gpui::AnyElement {
        if rows.is_empty() {
            // Delayed so a quick answer never flashes it.
            let said = if empty == "Searching for networks…" { crate::motion::looking("cc-looking", "Searching for networks…") } else { div().child(empty.to_string()).into_any_element() };
            div().h(px(empty_height)).px(px(16.)).flex().items_center().justify_center().text_center().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(said).into_any_element()
        } else {
            div().id("rows").flex().flex_col().gap(px(2.)).max_h(px(320.)).overflow_y_scroll().track_scroll(&self.rows).children(rows).into_any_element()
        }
    }

    fn wifi_rows(&mut self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let networks = if self.now.wifi_on { self.now.networks.clone() } else { Vec::new() };
        networks.into_iter().enumerate().map(|(i, n)| {
            let joining = self.joining.as_deref() == Some(n.name.as_str());
            let failed = self.failed.as_deref() == Some(n.name.as_str());
            let right = div()
                .when(joining, |d| d.child("Connecting…"))
                .when(failed && !joining, |d| d.text_color(rgb(color::bad())).child(if self.wrong_password { "Incorrect Password" } else { "Couldn't Connect" }))
                .when(n.locked, |d| d.child(glyph("lock", 12., color::muted())))
                .child(crate::look::signal_bars(n.strength));
            let network = n.clone();
            self.device_row(i, "wifi", n.name.clone(), n.on, right, move |this, window, cx| this.press_network(network.clone(), window, cx), cx)
        }).collect()
    }

    fn password_asked(&mut self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let network = self.asking.clone()?;
        let enterprise = self.asking_enterprise;
        let ask = if enterprise { format!("Enter your name and password for “{network}”.") } else { format!("Enter the password for “{network}”.") };
        let unchecked = enterprise && self.domain.read(cx).content.trim().is_empty();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(if self.wrong_password {
                    div().text_size(px(text::META)).text_color(rgb(color::bad())).child(format!("Incorrect password for “{network}”. Try again."))
                } else {
                    div().text_size(px(text::META)).text_color(rgb(color::muted())).child(ask)
                })
                .when(enterprise, |d| d.child(self.identity.clone()))
                .child(self.password.clone())
                .when(enterprise, |d| d.child(self.domain.clone()))
                .when(unchecked, |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(wifi::UNCHECKED)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(crate::look::push_button("wifi-cancel", "Cancel", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| this.cancel_asking(window, cx))))
                        .child(crate::look::push_button("wifi-join", "Join", true, true).stop(cx).on_click(cx.listener(|this, _, window, cx| this.connect_asked(window, cx)))),
                ),
        )
    }

    fn network_menu(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let now = self.now.clone();
        let heading = |title: &str| surface::section(title.to_string()).pt(px(4.));
        let mut col = div().flex().flex_col().gap(px(8.));
        if now.networking_off {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(10.))
                    .h(px(40.))
                    .child(div().flex_1().min_w_0().child("Networking Off"))
                    .child(surface::word_button("network-on", "Turn On", cx).on_click(cx.listener(|this, _, _, cx| {
                        go("nmcli", &["networking", "on"]);
                        this.now.networking_off = false;
                        this.set_here(cx);
                    }))),
            );
        } else {
            if now.wifi_there {
                let on = now.wifi_on;
                col = col.child(self.top("Wi-Fi", Some((on, Self::toggle_wifi)), false, cx));
                col = col.children(self.password_asked(cx));
                let rows = self.wifi_rows(cx);
                col = col.child(self.list_of(rows, if on { "Searching for networks…" } else { "Wi-Fi Off" }, 56.));
            }
            if let Some((device, plugged)) = now.cable.clone() {
                let connected = now.wired.clone();
                let right = match (&connected, plugged) {
                    (Some(_), _) => div().child("Connected"),
                    (None, false) => div().child("Cable Unplugged"),
                    (None, true) => div().child("Connect"),
                };
                let row = self.device_row(500, "network", connected.as_deref().map_or_else(|| "Ethernet".into(), wired_name), connected.is_some(), right, move |this, _, cx| {
                    if connected.is_none() && plugged {
                        go("nmcli", &["device", "connect", &device]);
                        this.set_here(cx);
                    }
                }, cx);
                col = col.child(heading("Ethernet")).child(row);
            }
        }
        if !now.networking_off && !now.wifi_there && now.cable.is_none() {
            col = col.child(self.list_of(Vec::new(), "This computer has no Wi-Fi or Ethernet port.", 56.));
        }
        col.child(to_settings(("Network Settings", "network"), cx))
    }

    fn sound_menu(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let now = self.now.clone();
        let sound_icon = self.sound_icon(cx);
        let rows = self.output_rows(now.outputs, cx);
        let inputs = self.input_rows(600, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().h(px(28.)).flex().items_center().font_weight(FontWeight::SEMIBOLD).child("Sound"))
            .child(self.slider(Slider::Sound, "Sound".into(), sound_icon, Some(Self::toggle_sound), cx))
            .child(surface::section("Output").pt(px(4.)))
            .child(self.list_of(rows, "No Output Devices", 56.))
            .when(!inputs.is_empty(), |d| d.child(surface::section("Microphone").pt(px(4.))).child(div().flex().flex_col().gap(px(2.)).children(inputs)))
            .children(self.airpods_part(cx))
            .child(to_settings(("Sound Settings", "sound"), cx))
    }
}

fn aside(said: impl Into<gpui::SharedString>) -> gpui::Div {
    div().px(px(10.)).text_size(px(text::META)).line_height(px(16.)).text_color(rgb(color::muted())).child(said.into())
}

/// `name` is its accessible name.
fn wide_module(id: &'static str, name: &'static str) -> gpui::Stateful<gpui::Div> {
    module().id(id).gap(px(8.)).role(gpui::Role::Group).aria_label(name)
}

fn title_row(title: impl Into<gpui::SharedString>, right: Option<gpui::AnyElement>) -> gpui::Div {
    div().h(px(TITLE_ROW)).flex().flex_none().items_center().justify_between().gap(px(10.)).pl(px(2.)).min_w_0().child(module_title(title)).children(right)
}

/// Guessed from the name: asking BlueZ for each device's class is slow.
fn device_glyph(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if has(&["keyboard"]) {
        "keyboard"
    } else if has(&["mouse", "trackpad", "mx master", "mx anywhere", "trackball"]) {
        "mouse"
    } else if has(&["airpods", "buds", "headphone", "headset", "beats", "bose", "wh-", "wf-"]) {
        "headphones"
    } else if has(&["phone", "pixel", "galaxy"]) {
        "phone"
    } else if has(&["speaker", "soundlink", "sonos", "jbl", "boom"]) {
        "speaker"
    } else if has(&["controller", "gamepad", "dualsense", "xbox"]) {
        "gamepad"
    } else {
        "bluetooth"
    }
}

fn output_glyph(name: &str) -> &'static str {
    match device_glyph(name) {
        "headphones" => "headphones",
        _ => "speaker",
    }
}

/// By name (PipeWire uses the BlueZ alias), or the only pair if the output is called AirPods.
fn pods_of(output: &Device, connected: &[crate::pods::Pods]) -> Option<crate::pods::Pods> {
    connected.iter().find(|p| p.name == output.name).or_else(|| (output.name.contains("AirPods") && connected.len() == 1).then(|| &connected[0])).cloned()
}

/// `along` is the fill animation progress (0 to 1).
fn pods_battery(ring: crate::pods::Ring, c: crate::pods::Charge, along: f32) -> gpui::Stateful<gpui::Div> {
    let words = if crate::pods::is_low(c) { color::bad() } else { color::text() };
    crate::pods_art::battery(Some(c), ring.said(), 34., along, crate::airpods::Ink::bar(), words, color::muted())
        .id(gpui::ElementId::Name(format!("airpods-ring-{}", ring.said()).into()))
        .role(gpui::Role::Meter)
        .aria_label(format!("{}, {}%{}", ring.said(), c.percent, if c.charging { ", charging" } else { "" }))
}

fn round_choice(id: String, icon: &str, name: &str, on: bool) -> gpui::Stateful<gpui::Div> {
    let knob = div()
        .relative()
        .size(px(KNOB))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color::round_off())
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded_full()
                .bg(rgb(color::accent_fill()))
                .with_spring(gpui::ElementId::Name(format!("{id}-on").into()), crate::motion::spring(crate::motion::SNAP).to(if on { 1f32 } else { 0f32 }), |el, t| el.opacity(t.clamp(0., 1.))),
        )
        .child(glyph(icon, 16., if on { color::on_accent() } else { color::text() }));
    let name = div()
        .w_full()
        .text_center()
        .text_size(px(text::META))
        .line_height(px(15.))
        .text_color(rgb(if on { color::text() } else { color::muted() }))
        .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
        .child(crate::tip::cut(name.to_string()));
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .py(px(4.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .cursor_pointer()
        .press()
        .role(gpui::Role::RadioButton)
        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
        .child(knob)
        .child(name)
}

fn round_button(id: &'static str, icon: &'static str, said: &'static str, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(KNOB))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(if on { rgb(color::accent_fill()).into() } else { color::round_off() })
        .cursor_pointer()
        .press()
        .role(gpui::Role::Button)
        .aria_label(said)
        .tip(said)
        .stop(cx)
        .child(glyph(icon, 16., if on { color::on_accent() } else { color::text() }))
}

fn head_button(id: impl Into<gpui::ElementId>, icon: &'static str, said: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(HEAD))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(well(0x12))
        .hover(|s| s.bg(color::round_off()))
        .cursor_pointer()
        .press()
        .role(gpui::Role::Button)
        .aria_label(said)
        .tip(said)
        .stop(cx)
        .child(glyph(icon, 14., color::text()))
}

fn glyph_button(id: &'static str, icon: &'static str, size: f32, said: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(32.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .hover(|s| s.bg(well(0x14)))
        .cursor_pointer()
        .press_row()
        .role(gpui::Role::Button)
        .aria_label(said)
        .tip(said)
        .stop(cx)
        .child(glyph(icon, size, color::text()))
}

fn to_settings(settings: (&'static str, &'static str), cx: &App) -> gpui::Div {
    let (label, part) = settings;
    // The "…" marks that it opens a window.
    surface::foot().child(surface::foot_row("to-settings", format!("{label}…"), None, cx).on_click(move |_, window, _| {
        window.remove_window();
        niri::open_settings(part);
    }))
}

fn keyboard_shortcuts(cx: &App) -> gpui::Stateful<gpui::Div> {
    surface::foot_row("to-keys", "Keyboard Shortcuts", crate::app_menu::key_for_desktop("keys"), cx).on_click(|_, window, cx| {
        window.remove_window();
        cx.defer(|cx| crate::keys::toggle(None, cx));
    })
}

impl Controls {
    fn wifi(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        if self.now.networking_off {
            let top = self.top("Wi-Fi", None, true, cx);
            return div().flex().flex_col().gap(px(8.)).child(top).child(self.network_menu(cx));
        }
        let on = self.now.wifi_on;
        let top = self.top("Wi-Fi", Some((on, Self::toggle_wifi)), true, cx);
        let rows = self.wifi_rows(cx);
        let asking = self.password_asked(cx);
        let body = self.body_of(rows, if on { "Searching for networks…" } else { "Wi-Fi Off" }, ("Wi-Fi Settings", "network"), cx);
        div().flex().flex_col().gap(px(8.)).child(top).children(asking).child(body)
    }

    fn bluetooth(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let on = self.now.bluetooth_on;
        let top = self.top("Bluetooth", Some((on, Self::toggle_bluetooth)), true, cx);
        let paired = if on { self.now.paired.clone() } else { Vec::new() };
        let rows = paired.into_iter().enumerate().map(|(i, d)| {
            let joining = self.joining.as_deref() == Some(d.id.as_str());
            let failed = self.failed.as_deref() == Some(d.id.as_str());
            let right = div()
                .when(joining, |r| r.child("Connecting…"))
                .when(failed && !joining, |r| r.text_color(rgb(color::bad())).child("Couldn't Connect"));
            let (id, connected) = (d.id.clone(), d.on);
            self.device_row(i, device_glyph(&d.name), d.name.clone(), d.on, right, move |this, _, cx| {
                if connected {
                    go("bluetoothctl", &["disconnect", &id]);
                    this.set_here(cx);
                } else if this.joining.is_none() {
                    this.pair_up(id.clone(), cx);
                }
            }, cx)
        }).collect::<Vec<_>>();
        let mut rows = rows;
        rows.extend(self.phone_rows(cx));
        let body = self.body_of(rows, if on { "No Paired Devices" } else { "Bluetooth Off" }, ("Bluetooth Settings", "bluetooth"), cx);
        div().flex().flex_col().gap(px(8.)).child(top).child(body)
    }

    /// From KDE Connect (`phones`).
    fn phone_rows(&mut self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let Some(status) = demo_phones().or_else(|| crate::phones::status(cx)) else { return Vec::new() };
        let mut rows = Vec::new();
        for (i, p) in status.phones.iter().filter(|p| p.paired).enumerate() {
            let ring = (p.connected && p.can_ring).then(|| {
                let id = p.id.clone();
                head_button(gpui::ElementId::NamedInteger("ring-phone".into(), i as u64), "bell", "Ring My Phone", cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        crate::phones::told(&format!("ring {id}"), cx);
                    }))
            });
            let right = match (p.connected, crate::phone::battery_said(p)) {
                (true, Some(b)) => div().child(glyph(if p.charging { "battery-charging" } else { "battery" }, 16., color::muted())).child(b),
                (true, None) => div(),
                (false, _) => div().child("Not Connected"),
            }
            .children(ring);
            rows.push(self.device_row(600 + i, "phone", p.name.clone(), p.connected, right, |_, window, _| {
                window.remove_window();
                crate::niri::open_settings("phone");
            }, cx));
        }
        rows
    }

    fn output_rows(&mut self, list: Vec<Device>, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let connected: Vec<crate::pods::Pods> = crate::airpods::entity(cx).map(|p| p.read(cx).all.iter().filter(|p| p.connected).cloned().collect()).unwrap_or_default();
        list.into_iter().enumerate().map(|(i, d)| {
            let pods = pods_of(&d, &connected);
            let battery = pods.as_ref().and_then(crate::pods::Pods::lowest).map(|c| div().flex().items_center().gap(px(4.)).child(crate::airpods::ring(Some(c), 13., 1., crate::airpods::Ink::bar())).child(format!("{}%", c.percent)));
            let right = div().children(battery);
            let id = d.id.clone();
            let icon = pods.map_or_else(|| output_glyph(&d.name), |p| crate::pods::glyph(&p.kind()));
            self.device_row(i, icon, d.name.clone(), d.on, right, move |this, _, cx| {
                play_through(id.clone());
                this.set_here(cx);
            }, cx)
        }).collect()
    }

    fn sound_icon(&self, cx: &App) -> &'static str {
        let (percent, muted) = (self.now.sound.percent, self.now.sound.muted);
        if muted || percent == 0 {
            crate::levels::sound_glyph(percent, muted)
        } else {
            self.airpods(cx).map_or_else(|| crate::levels::sound_glyph(percent, false), |p| crate::pods::glyph(&p.kind()))
        }
    }

    fn devices_of(&mut self, title: &str, none: &str, list: Vec<Device>, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top(title, None, true, cx);
        let rows = self.output_rows(list, cx);
        let body = self.body_of(rows, none, ("Sound Settings", "sound"), cx);
        div().flex().flex_col().gap(px(8.)).child(top).child(body)
    }
}

impl Controls {
    /// Pressing the active one again turns focus off.
    fn focus_rows(&mut self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let focus = cx.global::<crate::notifications::Shared>().0.read(cx).focus;
        let clock = cx.global::<crate::settings::Now>().0.read(cx).bar.clock.clone();
        crate::focus::offered(focus, crate::focus::seconds_now(), &clock).into_iter().enumerate().map(|(i, o)| {
            let (choice, on) = (o.choice, o.on);
            let right = div().child(o.until).when(on, |d| d.child(glyph("check", 14., color::text())));
            let row = self.row(100 + i, o.name.to_string(), on, right, move |this, _, cx| {
                crate::focus::set((!on).then_some(choice), cx);
                this.set_here(cx);
            }, cx);
            div().relative().child(row).child(crate::look::placed(choice.place())).into_any_element()
        }).collect()
    }

    fn focus_body(&mut self, back: bool, cx: &mut Context<Self>) -> gpui::Div {
        let hours = cx.global::<crate::notifications::Shared>().0.read(cx).focus.filter(|f| f.hours);
        let clock = cx.global::<crate::settings::Now>().0.read(cx).bar.clock.clone();
        let top = self.top("Do Not Disturb", None, back, cx);
        let rows = self.focus_rows(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(top)
            .when_some(hours, |d, f| {
                let until = f.until.map(|at| format!(" until {}", crate::focus::time_of(at, &clock))).unwrap_or_default();
                d.child(aside(format!("Do Not Disturb is scheduled{until}.")))
            })
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
            .child(aside("Notifications arrive silently. Sleep also makes the screen warmer."))
            .child(to_settings(("Notification Settings", "notifications"), cx))
    }

    fn battery_menu(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let now = self.now.clone();
        let heading = |title: &str| surface::section(title.to_string()).pt(px(4.));
        let mut col = div().flex().flex_col().gap(px(8.));
        let Some(battery) = now.battery.clone() else {
            return col.child(self.top("Battery", None, false, cx)).child(self.list_of(Vec::new(), "This computer has no battery.", 56.)).child(to_settings(("Power Settings", "power"), cx));
        };
        col = col.child(
            div()
                .flex()
                .flex_col()
                .child(div().h(px(28.)).flex().items_center().justify_between().font_weight(FontWeight::SEMIBOLD).child("Battery").child(format!("{}%", battery.percent)))
                .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(battery.said()))
                // Neutral level colour: charge is not an on/off state.
                .child(
                    div().mt(px(8.)).h(px(6.)).rounded_full().bg(color::level_track()).child(
                        div().h_full().rounded_full().w(relative(battery.percent.min(100) as f32 / 100.)).bg(rgb(if battery.percent <= 15 && battery.status == "Discharging" { color::bad() } else { color::level_fill() })),
                    ),
                ),
        );
        if !now.modes.is_empty() {
            let rows: Vec<gpui::AnyElement> = now.modes.iter().enumerate().map(|(i, mode)| {
                let on = *mode == now.mode;
                let right = div().when(on, |d| d.child(glyph("check", 14., color::text())));
                let value = mode.clone();
                self.row(200 + i, mode_name(mode).to_string(), on, right, move |this, _, cx| {
                    go("powerprofilesctl", &["set", &value]);
                    this.now.mode = value.clone();
                    this.set_here(cx);
                }, cx).into_any_element()
            }).collect();
            col = col.child(heading("Power Mode")).child(div().flex().flex_col().gap(px(2.)).children(rows));
        }
        col = col.child(heading("Using Significant Energy"));
        let hungry: Vec<gpui::AnyElement> = now.hungry.iter().map(|id| {
            let app = self.apps.find(id);
            let name = app.as_ref().map_or_else(|| id.clone(), |a| a.name.clone());
            let icon = app.as_ref().and_then(|a| a.icon.clone());
            div()
                .h(px(32.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .child(match icon {
                    Some(path) => gpui::img(crate::pictures::sharp(&path, 20.)).size(px(20.)).flex_none().into_any_element(),
                    None => glyph("apps", 16., color::muted()).into_any_element(),
                })
                .child(div().flex_1().min_w_0().child(crate::tip::cut(name)))
                .into_any_element()
        }).collect();
        col = if hungry.is_empty() {
            col.child(div().px(px(10.)).h(px(28.)).flex().items_center().text_color(rgb(color::muted())).child("None"))
        } else {
            col.child(div().flex().flex_col().children(hungry))
        };
        col.child(to_settings(("Battery Settings", "power"), cx))
    }
}

/// So turning one off and on from its tile restores its schedule.
static NIGHT_WAS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static QUIET_WAS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn remember(was: &std::sync::Mutex<String>, now: &str) {
    if now != "off" && !now.is_empty() {
        if let Ok(mut was) = was.lock() {
            *was = now.to_string();
        }
    }
}

fn was_on(was: &std::sync::Mutex<String>, otherwise: &str) -> String {
    was.lock().ok().map(|w| w.clone()).filter(|w| !w.is_empty()).unwrap_or_else(|| otherwise.to_string())
}

fn windows_said(mode: &str) -> &'static str {
    match mode {
        "tiling" => "Split the screen for each new window",
        "floating" => "Place windows freely, overlapping",
        _ => "Place windows side by side in a row",
    }
}

fn warmth_said(along: u32) -> &'static str {
    match along {
        0..=34 => "A little warmer",
        35..=65 => "Warmer",
        _ => "Much warmer",
    }
}

/// namios-screens leaves a marker while mirroring.
fn mirroring() -> bool {
    std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| std::path::Path::new(&dir).join("nami-screens/mirror").exists())
}

/// Where namios-screens keeps that it turns the screen (tablet mode), and that it's locked.
fn turns() -> Option<bool> {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from)?;
    let state = std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from).or_else(|| Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".local/state")))?;
    let locked = state.join("nami/screens-rotation-locked");
    run.join("nami-screens/rotating").exists().then(|| !locked.exists())
}

fn keyboard() -> Option<bool> {
    crate::keyboard::there().then(crate::keyboard::shown)
}

fn has(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

const TIMERS: [(u64, &str); 7] = [(60, "1 minute"), (180, "3 minutes"), (300, "5 minutes"), (600, "10 minutes"), (900, "15 minutes"), (1800, "30 minutes"), (3600, "1 hour")];

impl Controls {
    fn set_night(&mut self, when: &str, cx: &mut Context<Self>) {
        remember(&NIGHT_WAS, &self.night);
        crate::settings::set(&["namios", "night", "when"], serde_json::json!(when));
        self.night = when.to_string();
        self.set_here(cx);
    }

    /// `running` applies it within a second.
    fn set_quiet(&mut self, when: &str, cx: &mut Context<Self>) {
        remember(&QUIET_WAS, &self.quiet_power);
        crate::settings::set(&["namios", "power", "quiet", "when"], serde_json::json!(when));
        self.quiet_power = when.to_string();
        self.set_here(cx);
    }

    fn set_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        go("powerprofilesctl", &["set", mode]);
        self.now.mode = mode.to_string();
        self.set_here(cx);
    }

    /// Without a CPU limit, whether power-saver mode is on.
    fn power_now(&self, cx: &App) -> (bool, String) {
        let power = &cx.global::<crate::settings::Now>().0.read(cx).power;
        let mode = if self.now.mode.is_empty() { None } else { Some(mode_name(&self.now.mode).to_string()) };
        if self.now.limit.is_none() {
            return (self.now.mode == "power-saver", mode.unwrap_or_default());
        }
        let on = match self.quiet_power.as_str() {
            "always" => true,
            "hours" => crate::running::within(crate::running::minute_of_day(), power.quiet_from, power.quiet_until),
            _ => false,
        };
        (on, if on { format!("Processor at {}%", power.quiet_percent) } else { mode.unwrap_or_else(|| "Full speed".into()) })
    }

    fn vpn(&mut self, vpn: &Device, up: bool, cx: &mut Context<Self>) {
        if demo() {
        } else if vpn.id == TAILSCALE {
            std::thread::spawn(move || crate::tailscale::set_running(up));
        } else {
            go("nmcli", &["connection", if up { "up" } else { "down" }, "uuid", &vpn.id]);
        }
        if let Some(v) = self.now.vpns.iter_mut().find(|v| v.id == vpn.id) {
            v.on = up;
        }
        self.set_here(cx);
    }

    /// (settings key, label, on). The screen reader appears only once Orca is added.
    fn access(&self, cx: &App) -> Vec<(&'static str, &'static str, bool)> {
        let s = cx.global::<crate::settings::Now>().0.read(cx);
        let mut list = vec![("reduce-motion", "Reduce Motion", s.reduce_motion), ("text-size", "Larger Text", s.scale > 1.)];
        if has("orca") {
            list.push(("screen-reader", "Screen Reader", s.screen_reader));
        }
        list.into_iter().map(|(key, name, on)| (key, name, self.a11y.iter().find(|(k, _)| *k == key).map_or(on, |(_, on)| *on))).collect()
    }

    fn set_access(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        match key {
            "reduce-motion" => crate::settings::set(&["namios", "appearance", "reduce-motion"], serde_json::json!(on)),
            "text-size" => crate::settings::set(&["namios", "appearance", "text-size"], serde_json::json!(if on { "large" } else { "medium" })),
            _ => crate::settings::set(&["namios", "accessibility", "screen-reader"], serde_json::json!(on)),
        }
        self.a11y.retain(|(k, _)| *k != key);
        self.a11y.push((key, on));
        self.set_here(cx);
    }

    fn switch_row(&mut self, id: usize, name: &str, on: bool, press: impl Fn(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> gpui::AnyElement {
        surface::list_row(id)
            .h(px(LIST_ROW))
            .role(gpui::Role::Switch)
            .aria_label(name.to_string())
            .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
            .stop_in(&self.rows, cx)
            .on_click(cx.listener(move |this, _, _, cx| press(this, cx)))
            .child(div().flex_1().min_w_0().child(crate::tip::cut(name.to_string())))
            .child(surface::switch(format!("switch-{id}"), on))
            .into_any_element()
    }

    fn night_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top("Night Light", None, true, cx);
        let sleeping = cx.global::<crate::notifications::Shared>().0.read(cx).focus.is_some_and(|f| f.kind == crate::focus::Kind::Sleep);
        let now = self.night.clone();
        let rows: Vec<gpui::AnyElement> = [("off", "Off"), ("sunset", "Sunset to Sunrise"), ("always", "Always")]
            .into_iter()
            .enumerate()
            .map(|(i, (when, label))| {
                let on = now == when;
                let right = div().when(on, |d| d.child(glyph("check", 14., color::text())));
                self.row(300 + i, label.to_string(), on, right, move |this, _, cx| this.set_night(when, cx), cx).into_any_element()
            })
            .collect();
        let said = div().pr(px(2.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(warmth_said(self.warmth)).into_any_element();
        let warmth = wide_module("cc-warmth", "Warmth").child(title_row("Warmth", Some(said))).child(self.slider(Slider::Warmth, "Warmth".into(), "sun-moon", None, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(top)
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
            .child(warmth)
            .when(sleeping, |d| d.child(aside("During Sleep, Night Light stays on until morning.")))
            .child(to_settings(("Display Settings", "displays"), cx))
    }

    fn mic_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top("Microphone", None, true, cx);
        let icon = if self.now.mic.muted { "mic-off" } else { "mic" };
        let level = wide_module("cc-input-level", "Input Level").child(title_row("Input Level", None)).child(self.slider(Slider::Mic, "Input Level".into(), icon, Some(Self::toggle_mic), cx));
        let rows = self.input_rows(0, cx);
        let body = self.body_of(rows, "No Microphones", ("Sound Settings", "sound"), cx);
        div().flex().flex_col().gap(px(8.)).child(top).child(level).child(body)
    }

    /// `first`: the rows' ids, where another list is beside it.
    fn input_rows(&mut self, first: usize, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        self.now.inputs.clone().into_iter().enumerate().map(|(i, d)| {
            let id = d.id.clone();
            self.device_row(first + i, "mic", d.name.clone(), d.on, div(), move |this, _, cx| {
                go("wpctl", &["set-default", &id]);
                this.set_here(cx);
            }, cx)
        }).collect()
    }

    fn toggle_mic(&mut self, cx: &mut Context<Self>) {
        go("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"]);
        self.now.mic.muted = !self.now.mic.muted;
        self.set_here(cx);
    }

    fn power_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let heading = |title: &str| surface::section(title.to_string()).pt(px(4.));
        let top = self.top("Energy", None, true, cx);
        let (from, until, percent) = {
            let p = &cx.global::<crate::settings::Now>().0.read(cx).power;
            (p.quiet_from, p.quiet_until, p.quiet_percent)
        };
        let clock = |m: u32| format!("{:02}:{:02}", m / 60, m % 60);
        let mut col = div().flex().flex_col().gap(px(8.)).child(top);
        if self.now.limit.is_some() {
            let now = self.quiet_power.clone();
            let hours = format!("From {} to {}", clock(from), clock(until));
            let rows: Vec<gpui::AnyElement> = [("off", "Full speed".to_string()), ("always", format!("Limited to {percent}%")), ("hours", hours)]
                .into_iter()
                .enumerate()
                .map(|(i, (when, label))| {
                    let on = now == when;
                    let right = div().when(on, |d| d.child(glyph("check", 14., color::text())));
                    self.row(310 + i, label, on, right, move |this, _, cx| this.set_quiet(when, cx), cx).into_any_element()
                })
                .collect();
            col = col.child(heading("Processor")).child(div().flex().flex_col().gap(px(2.)).children(rows)).child(aside("A limited processor is quieter and uses less power, but is slower."));
        }
        if !self.now.modes.is_empty() {
            let (modes, mode) = (self.now.modes.clone(), self.now.mode.clone());
            let rows: Vec<gpui::AnyElement> = modes.iter().enumerate().map(|(i, m)| {
                let on = *m == mode;
                let right = div().when(on, |d| d.child(glyph("check", 14., color::text())));
                let value = m.clone();
                self.row(320 + i, mode_name(m).to_string(), on, right, move |this, _, cx| this.set_mode(&value, cx), cx).into_any_element()
            }).collect();
            col = col.child(heading("Power Mode")).child(div().flex().flex_col().gap(px(2.)).children(rows));
        }
        col.child(to_settings(("Power Settings", "power"), cx))
    }

    /// Applied by namios-screens.
    fn screens_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top("Screens", None, true, cx);
        let mirrored = mirroring();
        let all_on = self.now.screens.iter().all(|s| s.on);
        let chosen = |what: &str| if mirrored { what == "mirror" } else { what == "extend" && all_on };
        let rows: Vec<gpui::AnyElement> = crate::screens_ask::CHOICES.iter().enumerate().map(|(i, &(what, name, _))| {
            let on = chosen(what);
            let right = div().when(on, |d| d.child(glyph("check", 14., color::text())));
            self.row(330 + i, name.to_string(), on, right, move |this, _, cx| {
                go("/etc/namios/screens", &[what]);
                this.set_here(cx);
            }, cx).into_any_element()
        }).collect();
        let about = crate::screens_ask::CHOICES.iter().find(|(what, _, _)| chosen(what)).map(|(_, _, about)| aside(*about));
        div().flex().flex_col().gap(px(8.)).child(top).child(div().flex().flex_col().gap(px(2.)).children(rows)).children(about).child(to_settings(("Display Settings", "displays"), cx))
    }

    fn windows_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top("Windows", None, true, cx);
        let now = self.now.windows.unwrap_or("scrolling");
        let rows: Vec<gpui::AnyElement> = crate::look::WINDOWS_MODES.iter().enumerate().map(|(i, &(mode, label, icon))| {
            self.device_row(390 + i, icon, label.to_string(), mode == now, div(), move |this, _, cx| this.set_windows(mode, cx), cx)
        }).collect();
        div().flex().flex_col().gap(px(8.)).child(top).child(div().flex().flex_col().gap(px(2.)).children(rows)).child(aside(format!("{}.", windows_said(now)))).child(to_settings(("Desktop & Dock Settings", "dock"), cx))
    }

    fn vpn_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top("VPN", None, true, cx);
        let rows: Vec<gpui::AnyElement> = self.now.vpns.clone().into_iter().enumerate().map(|(i, v)| {
            let (on, name) = (v.on, v.name.clone());
            self.switch_row(340 + i, &name, on, move |this, cx| this.vpn(&v, !on, cx), cx)
        }).collect();
        let body = self.body_of(rows, "No VPNs", ("Network Settings", "network"), cx);
        div().flex().flex_col().gap(px(8.)).child(top).child(body)
    }

    fn timer_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top("Timer", None, true, cx);
        let rows: Vec<gpui::AnyElement> = match self.timer {
            Some(_) => vec![
                self.row(350, "Add 1 Minute".to_string(), false, div(), |this, _, cx| {
                    crate::island::more_time(60, cx);
                    this.set_here(cx);
                }, cx).into_any_element(),
                self.row(351, "Stop".to_string(), false, div(), |this, window, cx| {
                    crate::island::stop_timer(cx);
                    this.timer = None;
                    this.back(window, cx);
                }, cx).into_any_element(),
            ],
            None => TIMERS.iter().enumerate().map(|(i, &(secs, label))| {
                self.row(360 + i, label.to_string(), false, div(), move |this, window, cx| {
                    crate::island::start_timer(secs, cx);
                    this.timer = Some(secs);
                    this.back(window, cx);
                }, cx).into_any_element()
            }).collect(),
        };
        let said = match self.timer {
            Some(left) => format!("{} remaining. The countdown shows in the menu bar.", crate::island::clock_of(left)),
            None => "Counts down next to the clock. Plays a sound when done.".to_string(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(top)
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
            .child(aside(said))
    }

    fn access_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let top = self.top("Accessibility", None, true, cx);
        let mut rows: Vec<gpui::AnyElement> = self.access(cx).into_iter().enumerate().map(|(i, (key, name, on))| self.switch_row(370 + i, name, on, move |this, cx| this.set_access(key, !on, cx), cx)).collect();
        // Zoom's state isn't readable, so it's a button.
        rows.push(self.row(379, "Zoom".to_string(), false, div().child("Super+Alt+8"), |_, window, _| {
            window.remove_window();
            niri::act(serde_json::json!({"ZoomToggle": {}}));
        }, cx).into_any_element());
        div().flex().flex_col().gap(px(8.)).child(top).child(div().flex().flex_col().gap(px(2.)).children(rows)).child(to_settings(("Accessibility Settings", "accessibility"), cx))
    }
}

impl Render for Controls {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.screen_width, self.screen_height) = (f32::from(window.viewport_size().width), f32::from(window.viewport_size().height));
        self.right = right_of(self.menu, self.from_x, self.screen_width);
        if self.step_all(cx) {
            window.request_animation_frame();
        }
        if let Some(panel) = self.menu.panel().filter(|_| self.asking.is_none()) && let Some(drawn) = crate::component_screen::panel_by(panel, cx) {
            if self.grown.leaving() {
                window.remove_window();
            }
            self.tell(cx);
            // (After the password, the focus is on a field that isn't drawn.)
            if std::mem::take(&mut self.asked) {
                window.focus(&self.focus, cx);
            }
            return div()
                .size_full()
                .relative()
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::key))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
                .child(drawn.placed(false, cx))
                .into_any_element();
        }
        self.asked = self.asking.is_some();
        let body = match (self.menu, self.view) {
            (Menu::Network, _) => self.network_menu(cx),
            (Menu::Sound, _) => self.sound_menu(cx),
            (Menu::Focus, _) => self.focus_body(false, cx),
            (Menu::Battery, _) => self.battery_menu(cx),
            (_, View::Focus) => self.focus_body(true, cx),
            (_, View::Main) if self.edit.is_some() => self.editor(window, cx),
            (_, View::Main) => self.main(cx),
            (_, View::Wifi) => self.wifi(cx),
            (_, View::Network) => {
                let top = self.top("Network", None, true, cx);
                div().flex().flex_col().gap(px(8.)).child(top).child(self.network_menu(cx))
            }
            (_, View::Bluetooth) => self.bluetooth(cx),
            (_, View::Receiving) => self.receiving_view(cx),
            (_, View::Sound) => {
                let list = self.now.outputs.clone();
                self.devices_of("Output", "No Output Devices", list, cx)
            }
            (_, View::AirPods) => self.airpods_view(cx),
            (_, View::Mic) => self.mic_view(cx),
            (_, View::Night) => self.night_view(cx),
            (_, View::Power) => self.power_view(cx),
            (_, View::Screens) => self.screens_view(cx),
            (_, View::Vpn) => self.vpn_view(cx),
            (_, View::Timer) => self.timer_view(cx),
            (_, View::Access) => self.access_view(cx),
            (_, View::Windows) => self.windows_view(cx),
            (_, View::Component) => {
                let name = self.behind.as_ref().map(|v| v.read(cx).component.name.clone()).unwrap_or_default();
                let top = self.top(&name, None, true, cx);
                div().flex().flex_col().gap(px(8.)).child(top).children(self.behind.clone())
            }
            (_, View::Leave) => {
                let top = self.top("Power", None, true, cx);
                let name = self.who.0.clone();
                div().flex().flex_col().gap(px(8.)).child(top).child(power::choices(self.choosing, &name, cx))
            }
        };
        // With Glass, the detail gets its own ground, keeping the glass around it clear.
        let body = if self.menu == Menu::All && self.view != View::Main { surface::words_ground(body).m(px(-4.)).p(px(4.)) } else { body };
        let body = if self.menu == Menu::All { self.turning(body, crate::motion::moves(cx)) } else { body };
        let width = self.width();
        let from = surface::grows_from(self.from_x, self.screen_width, self.right, width, 0.95);
        let frame = if self.menu == Menu::All {
            surface::module_panel("controls", cx)
        } else {
            surface::panel("controls", cx)
        };
        let panel = self.grown.panel(frame, div().p(px(self.padding())).child(body), width, from, 1., crate::look::Depth::Panel, window);
        div()
            .size_full()
            .flex()
            .justify_end()
            .map(|d| surface::by_the_bar(d, MARGIN))
            .pr(px(self.right))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| this.slide(f32::from(e.position.x), cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .children(self.edit.is_some().then(|| self.gallery(cx)))
            .child(self.beside(panel, cx))
            .children(self.in_hand(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Device, Esc, GLYPH_ROOM, MARGIN, MENU_WIDTH, Menu, Now, Size, Stands, TRACK, Tile, View, Wanted, What, devices, drawn, escape, kelvin_at, standing, tile_of, vpns_in, warmth_along, windows_said};
    use crate::screen_light::{Level, Output, Way};

    #[test]
    fn a_screens_sound_is_named_for_the_screen() {
        let status = "Audio\n ├─ Sinks:\n │      54. Ryzen HD Audio Controller Analog Stereo [vol: 0.80]\n │  *   66. Radeon High Definition Audio Controller Digital Stereo (HDMI 2) [DELL U2722DE] [vol: 0.31]\n │  \n ├─ Sources:\n";
        let found = devices(&format!("\n{status}"), "Sinks:");
        let names: Vec<_> = found.iter().map(|d| (d.name.as_str(), d.on)).collect();
        assert_eq!(names, [("Ryzen HD Audio Controller", false), ("DELL U2722DE", true)]);
    }

    fn device(name: &str, on: bool) -> Device {
        Device { id: name.to_string(), name: name.to_string(), on, strength: 0, locked: false, enterprise: false }
    }

    fn screen(name: &str) -> Output {
        Output { name: name.into(), about: String::new(), on: true }
    }

    fn light(screen: &str, way: Way) -> Level {
        Level { screen: screen.into(), name: screen.into(), percent: 60, way }
    }

    fn laptop() -> Now {
        Now { wifi_there: true, bluetooth_there: true, lights: vec![light("eDP-1", Way::Backlight)], screens: vec![screen("eDP-1")], inputs: vec![device("Built-in microphone", true)], outputs: vec![device("Speakers", true)], ..Now::default() }
    }

    fn mini_pc() -> Now {
        Now {
            cable: Some(("enp3s0".into(), true)),
            wired: Some("Wired connection 1".into()),
            lights: vec![light("HDMI-A-1", Way::Monitor { bus: 4, max: 100 })],
            screens: vec![screen("HDMI-A-1")],
            outputs: vec![device("DELL U2722DE", true)],
            modes: vec!["power-saver".into(), "balanced".into(), "performance".into()],
            mode: "performance".into(),
            limit: Some(100),
            ..Now::default()
        }
    }

    fn as_they_start() -> Wanted {
        Wanted { tiles: crate::control_tiles::start(), components: Vec::new(), timers: true }
    }

    fn words(now: &Now, playing: bool, pods: bool, wanted: &Wanted) -> String {
        standing(now, playing, pods, wanted).iter().map(Stands::word).collect::<Vec<_>>().join(" ")
    }

    fn listed(said: serde_json::Value) -> Wanted {
        Wanted { tiles: crate::control_tiles::read(&said), components: vec![("desk-lamp".into(), Size::Small), ("habits".into(), Size::Large)], timers: true }
    }

    #[test]
    fn a_laptop_has_it_all() {
        assert_eq!(words(&laptop(), true, true, &as_they_start()), "wifi bluetooth focus mic brightness sound airpods media dark night awake capture timer");
        let namios = Now { windows: Some("tiling"), receiving: Some(Default::default()), limit: Some(100), ..laptop() };
        assert_eq!(words(&namios, false, false, &as_they_start()), "wifi bluetooth receiving focus mic brightness sound dark night windows awake power capture timer");
        // A monitor it dims over its cable has brightness.
        assert_eq!(words(&mini_pc(), false, false, &as_they_start()), "network focus brightness sound dark night awake power capture timer");
    }

    #[test]
    fn what_the_computer_hasnt_got_isnt_there() {
        let has = |now: Now, word: &str| words(&now, false, false, &listed(serde_json::json!(["wifi", "power", "screens", "vpn", "rotation", "keyboard", "windows"]))).split(' ').any(|w| w == word);
        assert!(!has(Now::default(), "network") && !has(Now::default(), "wifi"));
        assert!(has(Now { networking_off: true, ..Now::default() }, "network"));
        assert!(has(Now { wifi_there: true, cable: Some(("enp3s0".into(), true)), ..Now::default() }, "wifi"));
        assert!(!has(Now::default(), "power"));
        assert!(has(Now { modes: vec!["balanced".into()], ..Now::default() }, "power") && has(Now { limit: Some(100), ..Now::default() }, "power"));
        assert!(!has(laptop(), "screens"));
        assert!(has(Now { screens: vec![screen("eDP-1"), Output { on: false, ..screen("HDMI-A-1") }], ..laptop() }, "screens"));
        assert!(!has(laptop(), "vpn") && has(Now { vpns: vec![device("Work", false)], ..laptop() }, "vpn"));
        assert!(!has(laptop(), "rotation") && has(Now { turns: Some(false), ..laptop() }, "rotation"));
        assert!(!has(laptop(), "keyboard") && has(Now { keyboard: Some(false), ..laptop() }, "keyboard"));
        assert!(!has(laptop(), "windows") && has(Now { windows: Some("tiling"), ..laptop() }, "windows"));
        assert!(!words(&laptop(), false, false, &Wanted { timers: false, ..as_they_start() }).contains("timer"));
    }

    #[test]
    fn a_list_is_what_stands_there() {
        let all = listed(serde_json::json!(["sound", "desk-lamp", { "wifi": "medium" }, "gone", { "habits": "medium" }, "dark"]));
        let got = standing(&laptop(), false, false, &all);
        assert_eq!(got.iter().map(|t| (t.name.as_str(), t.size)).collect::<Vec<_>>(), [("sound", Size::Medium), ("desk-lamp", Size::Small), ("wifi", Size::Medium), ("habits", Size::Medium), ("dark", Size::Small)]);
        assert_eq!(got[1].what, What::Component("desk-lamp".into()));
        // No line names them: they stand where `components` does, in the size they start with.
        let got = standing(&laptop(), false, false, &listed(serde_json::json!(["dark", "components"])));
        assert_eq!(got.iter().map(|t| (t.name.as_str(), t.size)).collect::<Vec<_>>(), [("dark", Size::Small), ("desk-lamp", Size::Small), ("habits", Size::Large)]);
        assert!(standing(&laptop(), true, true, &listed(serde_json::json!([]))).is_empty());
    }

    #[test]
    fn three_connections_share_one() {
        use crate::control_tiles::{Band, Cell};
        let of = |now: &Now| super::bands_of(&standing(now, false, false, &as_they_start())).into_iter().next();
        let three = Now { receiving: Some(Default::default()), ..laptop() };
        assert_eq!(of(&three), Some(Band::Columns([vec![Cell::Shared([0, 1, 2])], vec![Cell::One(3), Cell::One(4)]])));
        assert_eq!(of(&laptop()), Some(Band::Columns([vec![Cell::One(0), Cell::One(2)], vec![Cell::One(1), Cell::One(3)]])));
    }

    #[test]
    fn the_grid_is_one_grid() {
        use super::{EDGE, GAP, INSET, LINE, LINE_GAP, SMALL_TILE};
        assert_eq!(2. * SMALL_TILE + GAP, 3. * LINE + 2. * LINE_GAP + 2. * (INSET + EDGE));
        // `nami check` has the same.
        let checked: Vec<(&str, Vec<&str>)> = crate::control_words::TILES.iter().map(|(n, s)| (*n, s.to_vec())).collect();
        assert_eq!(crate::control_tiles::OURS.iter().map(|o| (o.word, o.sizes.iter().map(|s| s.word()).collect::<Vec<_>>())).collect::<Vec<_>>(), checked);
        assert!(crate::control_tiles::OURS.iter().all(|o| gpui::AssetSource::load(&crate::icons::Assets, &format!("icons/{}.svg", o.icon)).is_ok_and(|i| i.is_some())));
        assert!(SMALL_TILE >= LINE + 2. * (INSET + EDGE));
        assert_eq!(crate::component_view::tile::HIGH, [SMALL_TILE, super::LARGE_TILE]);
    }

    #[test]
    fn a_devices_icon_by_its_name() {
        use super::{device_glyph, output_glyph};
        assert_eq!(device_glyph("Magic Keyboard"), "keyboard");
        assert_eq!(device_glyph("MX Master 3S"), "mouse");
        assert_eq!(device_glyph("Ada's AirPods Pro"), "headphones");
        assert_eq!(device_glyph("WH-1000XM5"), "headphones");
        assert_eq!(device_glyph("Ada's Pixel"), "phone");
        assert_eq!(device_glyph("JBL Flip 6"), "speaker");
        assert_eq!(device_glyph("DualSense Wireless Controller"), "gamepad");
        assert_eq!(device_glyph("Thing"), "bluetooth");
        assert_eq!(output_glyph("Sony WH-1000XM5"), "headphones");
        assert_eq!(output_glyph("DELL U2722DE"), "speaker");
        assert_eq!(output_glyph("Magic Keyboard"), "speaker");
    }

    #[test]
    fn airpods_have_a_view() {
        assert_eq!(Tile::AirPods.detail(&laptop()), Some(View::AirPods));
        assert_eq!(tile_of(View::AirPods), Some(Tile::AirPods));
        assert_eq!(escape(Menu::All, View::AirPods, false), Esc::Back);
        assert_eq!(Tile::Windows.detail(&laptop()), Some(View::Windows));
        let said: Vec<_> = crate::look::WINDOWS_MODES.iter().map(|(m, _, _)| windows_said(m)).collect();
        assert_eq!(said, ["Place windows side by side in a row", "Split the screen for each new window", "Place windows freely, overlapping"]);
    }

    #[test]
    fn what_opens_a_detail() {
        let mut now = laptop();
        assert_eq!(Tile::Wifi.detail(&now), Some(View::Wifi));
        assert_eq!(Tile::Bluetooth.detail(&now), Some(View::Bluetooth));
        assert_eq!(Tile::Focus.detail(&now), Some(View::Focus));
        assert_eq!(Tile::Sound.detail(&now), Some(View::Sound));
        assert_eq!(Tile::Microphone.detail(&now), Some(View::Mic));
        assert_eq!(Tile::Night.detail(&now), Some(View::Night));
        assert_eq!(Tile::Dark.detail(&now), None);
        assert_eq!(Tile::KeepAwake.detail(&now), None);
        assert_eq!(Tile::Capture.detail(&now), None);
        now.vpns = vec![device("Work", false)];
        assert_eq!(Tile::Vpn.detail(&now), None);
        now.vpns.push(device("Home", false));
        assert_eq!(Tile::Vpn.detail(&now), Some(View::Vpn));
        for tile in [Tile::Wifi, Tile::Network, Tile::Bluetooth, Tile::Focus, Tile::Microphone, Tile::Sound, Tile::Night, Tile::Windows, Tile::Power, Tile::Screens, Tile::Vpn, Tile::Timer, Tile::Accessibility] {
            let view = tile.detail(&now).unwrap();
            assert_eq!(tile_of(view), Some(tile), "{tile:?}");
            assert!(tile.more_id().ends_with("-more"));
        }
        assert_eq!(tile_of(View::Main), None);
    }

    #[test]
    fn esc_steps_back_before_it_closes() {
        assert_eq!(escape(Menu::All, View::Wifi, true), Esc::Password);
        assert_eq!(escape(Menu::Network, View::Main, true), Esc::Password);
        for view in [View::Wifi, View::Network, View::Bluetooth, View::Sound, View::Mic, View::Focus, View::Night, View::Windows, View::Power, View::Screens, View::Vpn, View::Timer, View::Access] {
            assert_eq!(escape(Menu::All, view, false), Esc::Back);
        }
        assert_eq!(escape(Menu::All, View::Main, false), Esc::Close);
        for menu in [Menu::Network, Menu::Sound, Menu::Focus, Menu::Battery] {
            assert_eq!(escape(menu, View::Main, false), Esc::Close);
        }
    }

    #[test]
    fn a_components_networks_and_devices() {
        use super::{Joining, devices_told, modes_told, networks_told, output_glyph};
        let all = [Device { strength: 88, locked: true, ..device("Home", true) }, device("Studio", false), device("Library", false)];
        let told = networks_told(&all, &Joining { now: Some("Studio"), failed: Some("Library"), password: true });
        assert_eq!((told[0]["connected"].as_bool(), told[0]["secured"].as_bool(), told[0]["strength"].as_u64()), (Some(true), Some(true), Some(88)));
        assert_eq!((told[1]["joining"].as_bool(), told[1]["trouble"].as_str(), told[2]["trouble"].as_str()), (Some(true), None, Some("Incorrect Password")));
        // Each symbol is one a component can draw.
        for name in ["WH-1000XM5 Headphones", "Built-in Speakers", "Studio Display"] {
            let told = devices_told(&[device(name, false)], output_glyph);
            assert!(crate::component_tree::ICONS.contains(&told[0]["symbol"].as_str().unwrap()), "{name}");
        }
        let modes = modes_told(&["power-saver".into(), "balanced".into()], "balanced");
        assert_eq!((modes[0]["name"].as_str(), modes[1]["selected"].as_bool()), (Some("Low Power"), Some(true)));
    }

    #[test]
    fn vpns_as_networkmanager_lists_them() {
        let said = "Wired connection 1:5f1c:802-3-ethernet:yes\nWork\\: Office:9a2b:vpn:no\nwg0:77aa:wireguard:yes\nHome:1234:802-11-wireless:no\n";
        let found: Vec<_> = vpns_in(said).into_iter().map(|v| (v.name, v.id, v.on)).collect();
        assert_eq!(found, [("Work: Office".to_string(), "9a2b".to_string(), false), ("wg0".to_string(), "77aa".to_string(), true)]);
        assert!(vpns_in("").is_empty());
    }

    #[test]
    fn the_nights_warmth_along_its_slider() {
        assert_eq!((warmth_along(5000), warmth_along(4500), warmth_along(3700), warmth_along(3000), warmth_along(2500)), (0, 20, 52, 80, 100));
        assert_eq!((kelvin_at(0), kelvin_at(52), kelvin_at(100), kelvin_at(250)), (5000, 3700, 2500, 2500));
        assert_eq!((warmth_along(9000), warmth_along(1000)), (0, 100));
    }

    #[test]
    fn menus_under_their_icon() {
        let menu_right = |screen, x, width| crate::screen::right_under(screen, Some(x), width, MARGIN, 1.);
        assert_eq!(menu_right(1280., 640., MENU_WIDTH), 640. - MENU_WIDTH / 2.);
        assert_eq!(menu_right(1280., 1270., MENU_WIDTH), MARGIN);
        assert_eq!(menu_right(1280., 10., MENU_WIDTH), 1280. - MENU_WIDTH - MARGIN);
        assert_eq!(menu_right(300., 150., MENU_WIDTH), MARGIN);
    }

    #[test]
    fn a_sliders_knob_is_where_its_pressed() {
        let travel = 300. - GLYPH_ROOM - TRACK;
        let low = drawn(0., travel);
        assert_eq!((low.fill, low.knob, low.before, low.after), (GLYPH_ROOM + TRACK, GLYPH_ROOM, 0., 0.));
        let high = drawn(100., travel);
        assert_eq!((high.fill, high.knob + TRACK), (300., 300.));
        for percent in [10., 37., 50., 90.] {
            let d = drawn(percent, travel);
            assert!((d.knob - (GLYPH_ROOM + percent / 100. * travel)).abs() < 1e-3, "{percent}");
            assert!(d.fill >= GLYPH_ROOM + TRACK && d.fill <= 300.);
        }
        let under = drawn(-10., travel);
        assert!(under.before > 0. && under.after == 0. && under.fill == GLYPH_ROOM + TRACK && under.knob < GLYPH_ROOM);
        let over = drawn(110., travel);
        assert!(over.after > 0. && (over.fill - (300. + over.after)).abs() < 1e-3 && over.knob + TRACK > 300.);
    }

    #[test]
    fn signal_as_bars() {
        assert_eq!(crate::look::bars(0), 1);
        assert_eq!(crate::look::bars(30), 1);
        assert_eq!(crate::look::bars(31), 2);
        assert_eq!(crate::look::bars(55), 3);
        assert_eq!(crate::look::bars(80), 4);
        assert_eq!(crate::look::bars(100), 4);
    }

    #[test]
    fn airpods_among_where_the_sound_plays() {
        use super::{Device, pods_of};
        let out = |name: &str| Device { id: "1".into(), name: name.into(), on: true, strength: 0, locked: false, enterprise: false };
        let pods = |name: &str| crate::pods::Pods { name: name.into(), connected: true, model: 0x2014, ..crate::pods::Pods::default() };
        let one = [pods("Ada's AirPods Pro")];
        assert_eq!(pods_of(&out("Ada's AirPods Pro"), &one).map(|p| p.name), Some("Ada's AirPods Pro".into()));
        assert_eq!(pods_of(&out("AirPods Pro"), &one).map(|p| crate::pods::glyph(&p.kind())), Some("airpods-pro"));
        assert_eq!(pods_of(&out("Speakers"), &one), None);
        let two = [pods("Ada's AirPods Pro"), pods("Grace's AirPods")];
        assert_eq!(pods_of(&out("AirPods"), &two), None);
        assert_eq!(pods_of(&out("Grace's AirPods"), &two).map(|p| p.name), Some("Grace's AirPods".into()));
        assert_eq!(pods_of(&out("Ada's AirPods Pro"), &[]), None);
    }
}
