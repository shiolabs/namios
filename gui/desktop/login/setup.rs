//! First-start setup, shown by the greeter when there are no users: one decision per page,
//! fully keyboard-operable, F5 opens Accessibility. Finishing runs `nami first-person` as root
//! via nami's daemon, then a welcome animation and login. The Installer's seed
//! (/run/nami-seed/setup) preselects values.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::look::Type as _;
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent, RenderImage, ScrollWheelEvent, Window, div, rgb, rgba};

use super::bluetooth::{self, Ctl, Device, Heard, Listener};
use super::face;
use super::greeter::Greeter;
use super::setup_draw::{self as draw, bad, dark, faint, field, good, ink, line, lit, muted, soft, strong};
use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Press, Stop, px, text};
use crate::setup_words::{computer_name, hostname_is_fine, keyboard_for, language_name, login_is_fine, login_of};

/// The height shrinks on small screens.
const WIDTH: f32 = 560.;
const HEIGHT: f32 = 640.;
const INSIDE: f32 = 420.;

/// Wifi only without a wired connection; Access only via F5 or its button.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Language,
    Keyboard,
    Access,
    Wifi,
    Zone,
    Account,
    Look,
    Work,
}

impl Step {
    /// For the state file read by tests/vm-quick.sh.
    fn word(self) -> &'static str {
        match self {
            Step::Language => "language",
            Step::Keyboard => "keyboard",
            Step::Access => "accessibility",
            Step::Wifi => "wifi",
            Step::Zone => "timezone",
            Step::Account => "account",
            Step::Look => "look",
            Step::Work => "windows",
        }
    }
}

const LANGUAGES: usize = 0;
const KEYBOARDS: usize = 1;
const ZONES: usize = 2;

/// (icon, name, description)
const ACCESS: [(&str, &str, &str); 5] = [
    ("volume", "Screen Reader", "Reads aloud what's on screen and what you type."),
    ("text", "Larger Text", "Makes text larger in apps and on the desktop."),
    ("contrast", "Increase Contrast", "Uses black and white with one accent colour."),
    ("windows-floating", "Reduce Motion", "Windows and panels fade instead of sliding."),
    ("eye", "Reduce Transparency", "Makes the menu bar, Dock and panels solid."),
];
const SCREEN_READER: usize = 0;
const LARGER: usize = 1;
const CONTRAST: usize = 2;
const MOTION: usize = 3;
const SOLID: usize = 4;

const PICTURES: [&str; 6] = ["earthrise", "blue-marble", "saturn", "sunrise", "greenland", "clouds"];

#[derive(Clone)]
struct Answers {
    login: String,
    name: String,
    password: String,
    hint: String,
    hostname: String,
    language: String,
    keyboard: String,
    /// A zone name, or `auto` (then `zone_now` is the current best guess).
    timezone: String,
    zone_now: String,
    look: Look,
    access: [bool; 5],
    picture: Option<String>,
}

/// Uses Settings' value names.
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub appearance: &'static str,
    pub accent: &'static str,
    pub glass: crate::look::Glass,
    pub lens: crate::look::Lens,
    pub windows: &'static str,
    pub mac: bool,
}

impl Default for Look {
    fn default() -> Look {
        // What the welcome picks for new users.
        Look { appearance: crate::themes::DEFAULT_APPEARANCE, accent: crate::themes::DEFAULT_ACCENT, glass: crate::look::Glass::Subtle, lens: crate::look::Lens::Off, windows: "floating", mac: true }
    }
}

const APPEARANCES: [(&str, &str); 3] = [("light", "Light"), ("dark", "Dark"), ("auto", "Auto")];
const WINDOWS: [(&str, &str); 3] = [("floating", "Floating"), ("tiling", "Tiling"), ("scrolling", "Scrolling")];

impl Look {
    /// `auto` is dark from 19:00 to 07:00: setup doesn't know sunrise and sunset.
    pub fn dark(&self) -> bool {
        match self.appearance {
            "dark" => true,
            "auto" => {
                let hour = crate::system::local(unsafe { libc::time(std::ptr::null_mut()) }).tm_hour;
                !(7..19).contains(&hour)
            }
            _ => false,
        }
    }

    /// Seed lines are `key\tvalue`; unknown values are ignored.
    pub fn offered(mut self, lines: &str) -> Look {
        for (k, v) in lines.lines().filter_map(|l| l.split_once('\t')) {
            match k {
                "appearance" => self.appearance = APPEARANCES.iter().map(|a| a.0).find(|a| *a == v).unwrap_or(self.appearance),
                "accent" => self.accent = crate::themes::ACCENTS.iter().map(|a| a.0).find(|a| *a == v).unwrap_or(self.accent),
                "glass" => self.glass = crate::look::Glass::of_word(v).unwrap_or(self.glass),
                "lens" => self.lens = crate::look::Lens::of_word(v).unwrap_or(self.lens),
                "keys" => self.mac = v != "linux",
                _ => {}
            }
        }
        self
    }

    fn json(&self, access: &[bool; 5]) -> serde_json::Value {
        let mut look = serde_json::json!({ "appearance": self.appearance, "accent": self.accent, "glass": self.glass.word(), "lens": self.lens.word(), "keys": if self.mac { "mac" } else { "linux" } });
        let on = |i: usize| access.get(i).copied().unwrap_or(false);
        if on(LARGER) {
            look["text-size"] = "large".into();
        }
        if on(CONTRAST) {
            look["theme"] = crate::themes::HIGH_CONTRAST.into();
        }
        for (i, key) in [(MOTION, "reduce-motion"), (SOLID, "reduce-transparency"), (SCREEN_READER, "screen-reader")] {
            if on(i) {
                look[key] = true.into();
            }
        }
        look
    }

    fn accent_at(&self) -> usize {
        crate::themes::ACCENTS.iter().position(|a| a.0 == self.accent).unwrap_or(0)
    }
}

#[derive(Clone, PartialEq, Debug)]
struct Net {
    ssid: String,
    signal: u32,
    secure: bool,
    /// 802.1X: a name and password.
    enterprise: bool,
}

/// `wanted`: no wired connection and a Wi-Fi device exists.
#[derive(Default)]
struct Wifi {
    wanted: bool,
    wired: bool,
    networks: Vec<Net>,
    /// None means Enter continues to the next page.
    at: Option<usize>,
    asking: Option<String>,
    joining: Option<String>,
    connected: Option<String>,
    note: String,
    looking: bool,
}

struct Bt {
    ctl: Option<Ctl>,
    listener: Listener,
    devices: Vec<Device>,
    current: usize,
    pairing: Option<String>,
    code: String,
    note: String,
    none: bool,
}

#[derive(Default)]
struct Zone {
    auto: bool,
    found: Option<String>,
    finding: bool,
}

pub struct Setup {
    greeter: Entity<Greeter>,
    focus: FocusHandle,
    step: Step,
    access_from: Option<Step>,
    languages: Vec<(String, String)>,
    keyboards: Vec<(String, String)>,
    zones: Vec<(String, String)>,
    /// For guessing the zone from the language.
    zone_of: HashMap<String, String>,
    language: String,
    layout: String,
    keyboard_picked: bool,
    zone: String,
    zone_picked: bool,
    timezone: Zone,
    view: usize,
    find: Entity<TextInput>,
    try_keys: Entity<TextInput>,
    access: [bool; 5],
    access_rows: [FocusHandle; 5],
    auto_row: FocusHandle,
    look: Look,
    /// appearance, accent, windows, keys
    rows: [FocusHandle; 4],
    wifi: Wifi,
    wifi_password: Entity<TextInput>,
    /// An 802.1X network's name and domain.
    wifi_identity: Entity<TextInput>,
    wifi_domain: Entity<TextInput>,
    offered: String,
    name: Entity<TextInput>,
    login: Entity<TextInput>,
    password: Entity<TextInput>,
    again: Entity<TextInput>,
    hint: Entity<TextInput>,
    /// `host_said`: a real name (seed, or not the image's generic `namios`), kept over one from the login.
    host: String,
    host_said: bool,
    laptop: bool,
    /// `picture` is 1-based; 0 is the initial.
    pictures: Vec<(String, Arc<RenderImage>)>,
    picture: usize,
    picture_row: FocusHandle,
    /// Once the user edits the login, it stops following the name.
    login_made: String,
    problem: String,
    error: String,
    // `progress` is parsed from output; `shown` is the bar, never behind it, creeping between.
    busy: bool,
    says: String,
    progress: f32,
    shown: f32,
    fetch_total: u32,
    fetch_done: u32,
    last_line: String,
    first: Option<Answers>,
    welcome: Option<Instant>,
    bt: Option<Bt>,
    wall: Option<(String, face::Wall)>,
    loading: bool,
    /// Any input skips the F5 announcement; `spoke`: it was played.
    touched: bool,
    spoke: bool,
}

impl Setup {
    pub fn new(host: String, greeter: Entity<Greeter>, cx: &mut Context<Self>) -> Self {
        let field = |cx: &mut Context<Self>, hint: &str, text: &str, secret: bool| {
            let input = cx.new(|cx| {
                let mut i = TextInput::new(cx, hint, text, secret);
                i.bare = true;
                i
            });
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            input
        };
        let find = field(cx, "Search", "", false);
        cx.observe(&find, |this, _, cx| {
            this.view = 0;
            this.reveal(cx);
        })
        .detach();
        let try_keys = field(cx, "Type here to try your keyboard", "", false);
        let name = field(cx, "Ada Lovelace", "", false);
        let login = field(cx, "ada", "", false);
        cx.observe(&name, |this, name, cx| {
            let made = login_of(&name.read(cx).content);
            let now = this.login.read(cx).content.to_string();
            if now == this.login_made && made != now {
                this.login_made = made.clone();
                this.login.update(cx, |i, cx| i.set(cx, &made));
            }
        })
        .detach();
        let password = field(cx, "Required", "", true);
        let again = field(cx, "Required", "", true);
        let hint = field(cx, "Optional", "", false);
        let offered = std::fs::read_to_string("/run/nami-seed/setup").unwrap_or_default();
        let said = |key: &str| offered.lines().find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('\t'))).map(str::to_string);
        let (host, host_said) = match said("hostname") {
            Some(h) => (h, true),
            // `namios` is the generic image name.
            None => (host.clone(), !host.is_empty() && host != "namios"),
        };
        let laptop = std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("BAT"));
        let wifi_password = field(cx, "Password", "", true);
        let wifi_identity = field(cx, "Name", "", false);
        let wifi_domain = field(cx, "Domain (optional), e.g. example.edu", "", false);
        cx.observe(&wifi_domain, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            let devices = crate::bounded::apart(|| crate::bounded::text("nmcli", &["-t", "-f", "TYPE,STATE", "device"], Duration::from_secs(10))).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.wifi.wanted = wifi_wanted(&devices);
                this.wifi.wired = wired(&devices);
                if !this.zone_picked {
                    this.timezone.auto = this.online();
                }
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let choices = crate::bounded::apart(|| crate::bounded::text("sh", &["/etc/namios/greeter/choices.sh"], Duration::from_secs(20))).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.choices(&choices);
                this.reveal(cx);
                cx.notify();
            });
        })
        .detach();
        // After 6 s idle on the first page, announce once how to start the screen reader.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                if this.touched || this.spoke || this.step != Step::Language || this.bt.is_some() {
                    return;
                }
                this.spoke = true;
                crate::bounded::go(Command::new("sh").args(["-c", SAY_F5]));
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async {
                    PICTURES
                        .iter()
                        .filter_map(|name| {
                            let file = format!("/etc/backgrounds/{name}.jpg");
                            let square = crate::wall::exactly(Path::new(&file), 128, 128)?;
                            Some((file, face::picture(square)))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pictures = made;
                cx.notify();
            });
        })
        .detach();
        Setup {
            greeter,
            focus: cx.focus_handle(),
            step: Step::Language,
            access_from: None,
            languages: Vec::new(),
            keyboards: Vec::new(),
            zones: Vec::new(),
            zone_of: HashMap::new(),
            language: "en_US.UTF-8".into(),
            layout: "us".into(),
            keyboard_picked: false,
            zone: "UTC".into(),
            zone_picked: false,
            timezone: Zone::default(),
            view: 0,
            find,
            try_keys,
            access: [false; 5],
            access_rows: [(); 5].map(|_| cx.focus_handle().tab_stop(true)),
            auto_row: cx.focus_handle().tab_stop(true),
            look: Look::default().offered(&offered),
            rows: [(); 4].map(|_| cx.focus_handle().tab_stop(true)),
            wifi: Wifi::default(),
            wifi_password,
            wifi_identity,
            wifi_domain,
            name,
            login,
            password,
            again,
            hint,
            host,
            host_said,
            laptop,
            pictures: Vec::new(),
            picture: 0,
            picture_row: cx.focus_handle().tab_stop(true),
            login_made: String::new(),
            problem: String::new(),
            error: String::new(),
            busy: false,
            says: String::new(),
            progress: 0.,
            shown: 0.,
            fetch_total: 0,
            fetch_done: 0,
            last_line: String::new(),
            first: None,
            welcome: None,
            bt: None,
            wall: None,
            loading: false,
            touched: false,
            spoke: false,
            offered: String::new(),
        }
        .offer(offered)
    }

    fn offer(mut self, offered: String) -> Self {
        for (k, v) in offered.lines().filter_map(|l| l.split_once('\t')) {
            match k {
                "language" => self.language = v.to_string(),
                "keyboard" => {
                    crate::bounded::go(Command::new("sh").args(["/etc/namios/greeter/keyboard.sh", v]));
                    self.layout = v.to_string();
                    self.keyboard_picked = true;
                }
                "timezone" => {
                    self.zone = v.to_string();
                    self.zone_picked = true;
                }
                _ => {}
            }
        }
        self.offered = offered;
        self
    }

    /// `computer` or `source` in the seed, to apply once online.
    fn seeded(&self) -> bool {
        self.offered.lines().any(|l| l.starts_with("computer\t") || l.starts_with("source\t"))
    }

    fn online(&self) -> bool {
        self.wifi.wired || self.wifi.connected.is_some()
    }

    fn choices(&mut self, text: &str) {
        let (mut languages, mut keyboards, mut zones, mut now) = (Vec::new(), Vec::new(), Vec::new(), String::new());
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["language", code, ..] if code.to_lowercase().replace('-', "").contains("utf8") => languages.push((code.to_string(), language_name(code))),
                ["keyboard", code, name, ..] => keyboards.push((code.to_string(), name.to_string())),
                ["zone", zone, country, ..] => {
                    if !zones.iter().any(|(z, _): &(String, String)| z == zone) {
                        zones.push((zone.to_string(), zone.replace('_', " ")));
                    }
                    self.zone_of.entry(country.to_string()).or_insert_with(|| zone.to_string());
                }
                ["now", zone, ..] if !zone.is_empty() => now = zone.to_string(),
                _ => {}
            }
        }
        languages.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        keyboards.sort_by(|a, b| a.1.cmp(&b.1));
        zones.sort();
        if !zones.iter().any(|(z, _)| z == "UTC") {
            zones.insert(0, ("UTC".into(), "UTC".into()));
        }
        // Fall back to choices.sh's list when zone.tab isn't available.
        let named = crate::setup_words::zones();
        if !named.is_empty() {
            zones = named.into_iter().map(|(zone, label, _)| (zone, label)).collect();
            self.zone_of.extend(crate::setup_words::country_zones());
        }
        (self.languages, self.keyboards, self.zones) = (languages, keyboards, zones);
        // UTC is a new install's default: guess from the language instead.
        if self.zone_picked {
        } else if !now.is_empty() && now != "UTC" {
            self.zone = now;
        } else {
            self.from_language();
        }
    }

    /// Unless picked explicitly.
    fn from_language(&mut self) {
        if !self.keyboard_picked {
            let layouts: Vec<String> = self.keyboards.iter().map(|(id, _)| id.clone()).collect();
            let layout = keyboard_for(&self.language, &layouts);
            if layout != self.layout {
                crate::bounded::go(Command::new("sh").args(["/etc/namios/greeter/keyboard.sh", &layout]));
                self.layout = layout;
            }
        }
        if self.zone_picked {
            return;
        }
        let country = self.language.split('.').next().unwrap_or("").split('_').nth(1).unwrap_or("").to_uppercase();
        if let Some(zone) = self.zone_of.get(&country) {
            self.zone = zone.clone();
        }
    }

    fn items(&self, list: usize) -> &[(String, String)] {
        match list {
            LANGUAGES => &self.languages,
            KEYBOARDS => &self.keyboards,
            _ => &self.zones,
        }
    }

    fn value(&self, list: usize) -> &str {
        match list {
            LANGUAGES => &self.language,
            KEYBOARDS => &self.layout,
            _ => &self.zone,
        }
    }

    fn list(&self) -> Option<usize> {
        match self.step {
            Step::Language => Some(LANGUAGES),
            Step::Keyboard => Some(KEYBOARDS),
            Step::Zone if !self.timezone.auto => Some(ZONES),
            _ => None,
        }
    }

    fn rows_of(list: usize) -> usize {
        match list {
            LANGUAGES => 8,
            KEYBOARDS => 6,
            _ => 7,
        }
    }

    fn hits(&self, list: usize, cx: &gpui::App) -> Vec<(String, String)> {
        let typed = self.find.read(cx).content.trim().to_lowercase();
        self.items(list).iter().filter(|(id, name)| typed.is_empty() || name.to_lowercase().contains(&typed) || id.to_lowercase().contains(&typed)).cloned().collect()
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.list() else { return };
        let hits = self.hits(list, cx);
        let rows = Self::rows_of(list);
        if let Some(i) = hits.iter().position(|(id, _)| id == self.value(list)) {
            if i < self.view || i >= self.view + rows {
                self.view = i.saturating_sub(rows / 2);
            }
        }
        self.view = self.view.min(hits.len().saturating_sub(rows));
        cx.notify();
    }

    /// Keyboard layouts apply immediately.
    fn pick(&mut self, list: usize, id: String) {
        match list {
            LANGUAGES => {
                self.language = id;
                self.from_language();
            }
            KEYBOARDS => {
                crate::bounded::go(Command::new("sh").args(["/etc/namios/greeter/keyboard.sh", &id]));
                self.layout = id;
                self.keyboard_picked = true;
            }
            _ => {
                self.zone = id;
                self.zone_picked = true;
            }
        }
    }

    fn along(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(list) = self.list() else { return };
        let hits = self.hits(list, cx);
        if hits.is_empty() {
            return;
        }
        let at = hits.iter().position(|(id, _)| id == self.value(list));
        let to = match at {
            Some(i) => (i as isize + by).clamp(0, hits.len() as isize - 1) as usize,
            None => 0,
        };
        self.pick(list, hits[to].0.clone());
        self.reveal(cx);
    }

    fn steps(&self) -> Vec<Step> {
        // Accessibility opens via F5 or its button and returns.
        let mut all = vec![Step::Language, Step::Keyboard];
        if self.wifi.wanted {
            all.push(Step::Wifi);
        }
        all.extend([Step::Zone, Step::Account, Step::Look, Step::Work]);
        all
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step == Step::Access
            && let Some(from) = self.access_from.take()
        {
            self.go(from, window, cx);
            return;
        }
        if self.step == Step::Account && !self.account_fine(cx) {
            cx.notify();
            return;
        }
        if self.step == Step::Work {
            self.finish(cx);
            return;
        }
        let steps = self.steps();
        let at = steps.iter().position(|s| *s == self.step).unwrap_or(0);
        if let Some(to) = steps.get(at + 1).copied() {
            self.go(to, window, cx);
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step == Step::Access
            && let Some(from) = self.access_from.take()
        {
            self.go(from, window, cx);
            return;
        }
        let steps = self.steps();
        let at = steps.iter().position(|s| *s == self.step).unwrap_or(0);
        if at > 0 {
            self.problem.clear();
            self.go(steps[at - 1], window, cx);
        }
    }

    fn open_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step != Step::Access {
            self.access_from = Some(self.step);
            self.go(Step::Access, window, cx);
        }
    }

    fn go(&mut self, to: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.step = to;
        self.find.update(cx, |i, cx| i.set(cx, ""));
        self.view = 0;
        match to {
            Step::Account => window.focus(&self.name.focus_handle(cx), cx),
            Step::Look => window.focus(&self.rows[0], cx),
            Step::Work => window.focus(&self.rows[2], cx),
            Step::Access => window.focus(&self.access_rows[0], cx),
            Step::Wifi => {
                window.focus(&self.focus, cx);
                self.wifi_look(cx);
            }
            Step::Zone => {
                window.focus(&self.focus, cx);
                self.find_zone(cx);
            }
            _ => window.focus(&self.focus, cx),
        }
        self.reveal(cx);
        cx.notify();
    }

    /// From the public IP (ipapi.co, then ipinfo.io); only zones in the list are accepted.
    fn find_zone(&mut self, cx: &mut Context<Self>) {
        if !self.timezone.auto || self.timezone.finding || self.timezone.found.is_some() || !self.online() {
            return;
        }
        self.timezone.finding = true;
        cx.spawn(async move |this, cx| {
            let found = crate::bounded::apart(|| {
                ["https://ipapi.co/timezone", "https://ipinfo.io/timezone"].iter().find_map(|url| {
                    let z = crate::bounded::text("curl", &["-fsS", "--max-time", "8", url], Duration::from_secs(10)).trim().to_string();
                    (!z.is_empty() && !z.contains("..") && z.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c))).then_some(z)
                })
            })
            .await
            .flatten();
            let _ = this.update(cx, |this, cx| {
                this.timezone.finding = false;
                this.timezone.found = found.filter(|z| this.zones.iter().any(|(id, _)| id == z));
                cx.notify();
            });
        })
        .detach();
    }

    fn zone_now(&self) -> String {
        if self.timezone.auto { self.timezone.found.clone().unwrap_or_else(|| self.zone.clone()) } else { self.zone.clone() }
    }

    fn toggle_auto(&mut self, cx: &mut Context<Self>) {
        self.timezone.auto = !self.timezone.auto && self.online();
        if !self.timezone.auto {
            if let Some(found) = self.timezone.found.clone() {
                self.zone = found;
            }
        }
        self.find_zone(cx);
        self.reveal(cx);
        cx.notify();
    }

    fn toggle_access(&mut self, i: usize, cx: &mut Context<Self>) {
        // The screen reader is downloaded during setup, so it needs a network.
        if i == SCREEN_READER && !self.access[i] && !self.online() && !self.wifi.wanted {
            return;
        }
        self.access[i] = !self.access[i];
        cx.notify();
    }

    fn look_step(&mut self, row: usize, by: isize) {
        let along = |n: usize, at: usize| (at as isize + by).clamp(0, n as isize - 1) as usize;
        let l = &mut self.look;
        match row {
            0 => l.appearance = APPEARANCES[along(3, APPEARANCES.iter().position(|a| a.0 == l.appearance).unwrap_or(0))].0,
            1 => l.accent = crate::themes::ACCENTS[along(crate::themes::ACCENTS.len(), l.accent_at())].0,
            2 => l.windows = WINDOWS[along(3, WINDOWS.iter().position(|w| w.0 == l.windows).unwrap_or(0))].0,
            _ => l.mac = by < 0,
        }
    }

    /// Rescans every 8 s while the Wi-Fi page is shown.
    fn wifi_look(&mut self, cx: &mut Context<Self>) {
        if self.wifi.looking {
            return;
        }
        self.wifi.looking = true;
        cx.spawn(async move |this, cx| {
            let mut rescan = true;
            loop {
                let args: &[&str] = &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", if rescan { "yes" } else { "auto" }];
                let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
                let list = crate::bounded::apart(move || crate::bounded::text("nmcli", &args.iter().map(String::as_str).collect::<Vec<_>>(), Duration::from_secs(30))).await.unwrap_or_default();
                rescan = false;
                let going = this.update(cx, |this, cx| {
                    let (networks, on) = networks_of(&list);
                    let was = this.wifi.at.and_then(|i| this.wifi.networks.get(i)).map(|n| n.ssid.clone());
                    this.wifi.at = was.and_then(|w| networks.iter().position(|n| n.ssid == w));
                    this.wifi.networks = networks;
                    if this.wifi.joining.is_none() {
                        this.wifi.connected = on;
                    }
                    cx.notify();
                    this.step == Step::Wifi
                });
                if !going.unwrap_or(false) {
                    let _ = this.update(cx, |this, _| this.wifi.looking = false);
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(8)).await;
            }
        })
        .detach();
    }

    fn wifi_pick(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(net) = self.wifi.networks.get(i).cloned() else { return };
        self.wifi.at = Some(i);
        if self.wifi.joining.is_some() || self.wifi.connected.as_deref() == Some(&net.ssid) {
            return;
        }
        if net.secure && crate::wifi::known().iter().all(|k| *k != net.ssid) {
            self.wifi.asking = Some(net.ssid);
            self.wifi.note.clear();
            self.wifi_password.update(cx, |i, cx| i.set(cx, ""));
            window.focus(&if net.enterprise { &self.wifi_identity } else { &self.wifi_password }.focus_handle(cx), cx);
            cx.notify();
            return;
        }
        self.wifi_join(net.ssid, None, cx);
    }

    fn wifi_join(&mut self, ssid: String, password: Option<String>, cx: &mut Context<Self>) {
        self.wifi_join_as(ssid, password, None, cx)
    }

    /// `sign_in`: an 802.1X network's name and domain.
    fn wifi_join_as(&mut self, ssid: String, password: Option<String>, sign_in: Option<(String, String)>, cx: &mut Context<Self>) {
        self.wifi.joining = Some(ssid.clone());
        self.wifi.note.clear();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let name = ssid.clone();
            let done = crate::bounded::apart(move || match (&sign_in, &password) {
                (Some((identity, domain)), Some(password)) => crate::wifi::join_enterprise(&name, &crate::wifi::SignIn { identity, password, domain: Some(domain.as_str()) }),
                _ => crate::wifi::join(&name, password.as_deref()),
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.wifi.joining = None;
                match done {
                    Some(Ok(())) => {
                        this.wifi.connected = Some(ssid.clone());
                        this.wifi.asking = None;
                        this.wifi.note = format!("Connected to {ssid}.");
                        if !this.zone_picked {
                            this.timezone.auto = true;
                        }
                    }
                    Some(Err(why)) => this.wifi.note = why.say(&ssid),
                    None => this.wifi.note = crate::wifi::Refused::Other.say(&ssid),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn asking_enterprise(&self) -> bool {
        self.wifi.asking.as_ref().is_some_and(|ssid| self.wifi.networks.iter().any(|n| n.ssid == *ssid && n.enterprise))
    }

    fn wifi_join_typed(&mut self, cx: &mut Context<Self>) {
        let typed = self.wifi_password.read(cx).content.to_string();
        let identity = self.wifi_identity.read(cx).content.trim().to_string();
        let enterprise = self.asking_enterprise();
        if let (Some(ssid), false) = (self.wifi.asking.clone(), typed.is_empty() || (enterprise && identity.is_empty())) {
            let sign_in = enterprise.then(|| (identity, self.wifi_domain.read(cx).content.trim().to_string()));
            self.wifi_join_as(ssid, Some(typed), sign_in, cx);
        }
    }

    fn hostname(&self, login: &str) -> String {
        if self.host_said { self.host.clone() } else { computer_name(login, self.laptop) }
    }

    /// Empty when valid.
    fn account_problem(&self, cx: &gpui::App) -> String {
        let text = |i: &Entity<TextInput>| i.read(cx).content.to_string();
        let (name, login, password, again, hint) = (text(&self.name).trim().to_string(), text(&self.login).trim().to_string(), text(&self.password), text(&self.again), text(&self.hint));
        if name.is_empty() {
            "Enter your name.".into()
        } else if let Some(why) = crate::setup_words::login_problem(&login, &[]) {
            why.into()
        } else if password.is_empty() {
            "Enter a password.".into()
        } else if password != again {
            "The passwords don't match.".into()
        } else if !hint.trim().is_empty() && hint.to_lowercase().contains(&password.to_lowercase()) {
            "The hint can't contain your password.".into()
        } else if hint.chars().count() > 120 {
            "The hint is too long.".into()
        } else if !hostname_is_fine(&self.hostname(&login)) {
            "This computer's name can't be used. Change it later in Settings.".into()
        } else {
            String::new()
        }
    }

    fn account_fine(&mut self, cx: &gpui::App) -> bool {
        self.problem = self.account_problem(cx);
        self.problem.is_empty()
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if !self.account_fine(cx) {
            self.step = Step::Account;
            cx.notify();
            return;
        }
        let text = |i: &Entity<TextInput>| i.read(cx).content.to_string();
        let login = text(&self.login).trim().to_string();
        let answers = Answers {
            hostname: self.hostname(&login),
            login,
            name: text(&self.name).trim().to_string(),
            password: text(&self.password),
            hint: text(&self.hint).trim().to_string(),
            language: self.language.clone(),
            keyboard: self.layout.clone(),
            timezone: if self.timezone.auto { "auto".into() } else { self.zone.clone() },
            zone_now: self.zone_now(),
            look: self.look.clone(),
            access: self.access,
            picture: self.picture.checked_sub(1).and_then(|i| self.pictures.get(i)).map(|(file, _)| file.clone()),
        };
        self.start(answers, cx);
    }

    fn start(&mut self, answers: Answers, cx: &mut Context<Self>) {
        self.busy = true;
        self.first = Some(answers.clone());
        self.says = "Creating your account".into();
        (self.progress, self.shown, self.fetch_total, self.fetch_done) = (0.03, 0.02, 0, 0);
        self.error.clear();
        self.last_line.clear();
        let (tell, heard) = mpsc::channel::<Result<String, bool>>();
        std::thread::spawn(move || {
            // nami first-person picks it up here.
            let picture = answers.picture.as_deref().and_then(|file| crate::wall::exactly(Path::new(file), 256, 256)).is_some_and(|square| square.save_with_format(Path::new(PICTURES_AT).join(format!("{}.png", answers.login)), image::ImageFormat::Png).is_ok());
            let mut said = serde_json::json!({ "login": answers.login, "name": answers.name, "password": answers.password, "hostname": answers.hostname, "language": answers.language, "keyboard": answers.keyboard, "timezone": answers.timezone, "look": answers.look.json(&answers.access) });
            if answers.timezone == "auto" && !answers.zone_now.is_empty() {
                said["timezone-now"] = answers.zone_now.clone().into();
            }
            if !answers.hint.is_empty() {
                said["hint"] = answers.hint.clone().into();
            }
            if picture {
                said["picture"] = true.into();
            }
            let child = Command::new("/nami/bin/nami").arg("first-person").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
            let Ok(mut child) = child else {
                let _ = tell.send(Err(false));
                return;
            };
            if let Some(mut stdin) = child.stdin.take() {
                let _ = writeln!(stdin, "{said}");
            }
            let readers: Vec<_> = [child.stdout.take().map(|o| Box::new(o) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|e| Box::new(e) as Box<dyn std::io::Read + Send>)]
                .into_iter()
                .flatten()
                .map(|out| {
                    let tell = tell.clone();
                    std::thread::spawn(move || {
                        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                            let _ = tell.send(Ok(line));
                        }
                    })
                })
                .collect();
            for r in readers {
                let _ = r.join();
            }
            let ok = child.wait().is_ok_and(|s| s.success());
            let _ = tell.send(Err(ok));
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let mut ended = None;
                while let Ok(said) = heard.try_recv() {
                    match said {
                        Ok(line) => {
                            let _ = this.update(cx, |this, _| this.heard(&line));
                        }
                        Err(ok) => ended = Some(ok),
                    }
                }
                let going = this.update(cx, |this, cx| {
                    // Between reports, creep towards a cap so the bar keeps moving.
                    let cap = (this.progress + 0.18).min(0.94);
                    this.shown = this.shown.max(this.progress);
                    if this.shown < cap {
                        this.shown += (cap - this.shown) * 0.006;
                    }
                    if let Some(ok) = ended {
                        this.ended(ok, cx);
                    }
                    cx.notify();
                    ended.is_none()
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Downloads make up most of the progress.
    fn heard(&mut self, line: &str) {
        heard_into(&mut self.progress, &mut self.says, &mut self.fetch_total, &mut self.fetch_done, &mut self.last_line, line);
    }

    fn ended(&mut self, ok: bool, cx: &mut Context<Self>) {
        let Some(first) = self.first.clone() else { return };
        if !ok {
            if !self.last_line.is_empty() {
                eprintln!("nami-setup: setting up didn't work: {}", self.last_line);
            }
            self.error = "Setup couldn't be completed. Try again, or restart and start over.".into();
            self.busy = false;
            self.step = Step::Work;
            self.first = None;
            return;
        }
        // Read by namios-shell and by the welcome in their session.
        let dark = first.look.dark();
        let looks = Path::new(PICTURES_AT);
        let _ = std::fs::write(looks.join(&first.login), if dark { "dark" } else { "light" });
        let _ = std::fs::write(looks.join(format!("{}.windows", first.login)), first.look.windows);
        let person = super::Person { login: first.login.clone(), name: if first.name.is_empty() { first.login.clone() } else { first.name.clone() }, light: !dark, ..Default::default() };
        self.greeter.update(cx, |g, cx| g.first_person(person, cx));
        self.welcome = Some(Instant::now());
        let started = self.welcome;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::motion::ms(WELCOME_ENDS)).await;
            let _ = this.update(cx, |this, cx| {
                if this.welcome != started {
                    return;
                }
                let desktop = this.greeter.read(cx).about.as_ref().and_then(|a| a.desktops.iter().find(|d| d.id == a.first).or(a.desktops.first()).cloned());
                let (login, password) = (first.login.clone(), first.password.clone());
                this.greeter.update(cx, |g, cx| g.log_in_as(login, password, desktop, cx));
            });
        })
        .detach();
    }

    fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        [&self.find, &self.try_keys, &self.name, &self.login, &self.password, &self.again, &self.hint, &self.wifi_password, &self.wifi_identity, &self.wifi_domain].iter().any(|i| i.focus_handle(cx).contains_focused(window, cx))
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        self.touched = true;
        if self.busy || self.welcome.is_some() {
            return;
        }
        if let Some(bt) = self.bt.as_mut() {
            match key {
                "up" => bt.current = bt.current.saturating_sub(1),
                "down" => bt.current = (bt.current + 1).min(bt.devices.len().saturating_sub(1)),
                "enter" => self.pair(),
                "escape" => self.bt_hide(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "f5" {
            self.open_access(window, cx);
            cx.stop_propagation();
            return;
        }
        let typing = self.typing(window, cx);
        if key == "tab" {
            if shift { window.focus_prev(cx) } else { window.focus_next(cx) }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.list().is_some() && !self.try_keys.focus_handle(cx).contains_focused(window, cx) {
            let searching = self.find.focus_handle(cx).contains_focused(window, cx);
            let plain = !event.keystroke.modifiers.control && !event.keystroke.modifiers.alt && !event.keystroke.modifiers.platform;
            match key {
                "up" | "down" | "pageup" | "pagedown" => {
                    let rows = self.list().map(Self::rows_of).unwrap_or(1) as isize;
                    let by = match key {
                        "up" => -1,
                        "down" => 1,
                        "pageup" => -rows,
                        _ => rows,
                    };
                    self.along(by, cx);
                }
                "escape" if searching && !self.find.read(cx).content.is_empty() => {
                    self.find.update(cx, |i, cx| i.set(cx, ""));
                    window.focus(&self.focus, cx);
                }
                "b" if self.step == Step::Language && !searching && plain => self.bt_show(window, cx),
                _ if !searching && !typing && plain && event.keystroke.key_char.as_ref().is_some_and(|c| c.chars().count() == 1 && !c.chars().all(char::is_whitespace)) => {
                    let typed = event.keystroke.key_char.clone().unwrap_or_default();
                    self.find.update(cx, |i, cx| i.set(cx, &typed));
                    window.focus(&self.find.focus_handle(cx), cx);
                }
                _ => return self.key_on(key, typing, window, cx),
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Space toggles via gpui's click on the focused element.
        if let Some(row) = self.access_rows.iter().position(|r| r.is_focused(window)) {
            match key {
                "up" if row > 0 => window.focus(&self.access_rows[row - 1], cx),
                "down" if row + 1 < 5 => window.focus(&self.access_rows[row + 1], cx),
                _ => return self.key_on(key, typing, window, cx),
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.picture_row.is_focused(window) && matches!(key, "left" | "right") {
            let n = self.pictures.len() + 1;
            self.picture = if key == "left" { self.picture.saturating_sub(1) } else { (self.picture + 1).min(n - 1) };
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(row) = self.rows.iter().position(|r| r.is_focused(window))
            && matches!(key, "left" | "right")
        {
            self.look_step(row, if key == "left" { -1 } else { 1 });
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.step == Step::Wifi && ![&self.wifi_password, &self.wifi_identity, &self.wifi_domain].iter().any(|f| f.focus_handle(cx).contains_focused(window, cx)) {
            let n = self.wifi.networks.len();
            match key {
                "up" => self.wifi.at = self.wifi.at.map(|a| a.saturating_sub(1)).or(n.checked_sub(1)),
                "down" => self.wifi.at = Some(self.wifi.at.map_or(0, |a| a + 1).min(n.saturating_sub(1))).filter(|_| n > 0),
                "enter" => match self.wifi.at {
                    Some(i) if self.wifi.connected.as_ref() != self.wifi.networks.get(i).map(|n| &n.ssid) => self.wifi_pick(i, window, cx),
                    _ => self.next(window, cx),
                },
                _ => return self.key_on(key, typing, window, cx),
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.step == Step::Language && key == "b" && !typing {
            self.bt_show(window, cx);
            cx.stop_propagation();
            return;
        }
        self.key_on(key, typing, window, cx)
    }

    fn key_on(&mut self, key: &str, typing: bool, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "enter" if self.step == Step::Wifi && [&self.wifi_password, &self.wifi_identity, &self.wifi_domain].iter().any(|f| f.focus_handle(cx).contains_focused(window, cx)) => self.wifi_join_typed(cx),
            "escape" if self.step == Step::Wifi && self.wifi.asking.is_some() => {
                self.wifi.asking = None;
                window.focus(&self.focus, cx);
            }
            "enter" if self.step == Step::Account && typing => {
                let order = [&self.name, &self.login, &self.password, &self.again, &self.hint];
                match order.iter().position(|i| i.focus_handle(cx).contains_focused(window, cx)) {
                    Some(n) if n + 1 < order.len() => {
                        let next = order[n + 1].focus_handle(cx);
                        window.focus(&next, cx);
                    }
                    _ => self.next(window, cx),
                }
            }
            "enter" => self.next(window, cx),
            "escape" => self.back(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn bt_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bt.is_some() {
            return;
        }
        self.bt = Some(Bt { ctl: Ctl::start(), listener: Listener::default(), devices: Vec::new(), current: 0, pairing: None, code: String::new(), note: String::new(), none: false });
        window.focus(&self.focus, cx);
        cx.spawn(async move |this, cx| {
            let mut n = 0u32;
            loop {
                let open = this.update(cx, |this, cx| {
                    let Some(bt) = this.bt.as_mut() else { return false };
                    let chunks: Vec<String> = bt.ctl.as_ref().map(|c| c.heard.try_iter().collect()).unwrap_or_default();
                    let mut look = false;
                    for chunk in chunks {
                        let (heard, answer) = bt.listener.hear(&chunk, bt.pairing.is_some());
                        if let (Some(answer), Some(ctl)) = (answer, bt.ctl.as_mut()) {
                            ctl.say(&answer);
                        }
                        for h in heard {
                            look |= this_heard(bt, h);
                        }
                    }
                    cx.notify();
                    look
                });
                let Ok(look) = open else { return };
                if this.update(cx, |this, _| this.bt.is_none()).unwrap_or(true) {
                    return;
                }
                if look || n % 25 == 0 {
                    let (devices, none) = crate::bounded::apart(bluetooth::look).await.unwrap_or_default();
                    let _ = this.update(cx, |this, cx| {
                        if let Some(bt) = this.bt.as_mut() {
                            let was = bt.devices.get(bt.current).map(|d| d.mac.clone());
                            bt.current = was.and_then(|m| devices.iter().position(|d| d.mac == m)).unwrap_or(0).min(devices.len().saturating_sub(1));
                            bt.devices = devices;
                            bt.none |= none;
                        }
                        cx.notify();
                    });
                }
                n += 1;
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
        })
        .detach();
        cx.notify();
    }

    fn bt_hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ctl) = self.bt.take().and_then(|b| b.ctl) {
            ctl.stop();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn pair(&mut self) {
        let Some(bt) = self.bt.as_mut() else { return };
        let Some(d) = bt.devices.get(bt.current).cloned() else { return };
        if bt.pairing.is_some() || d.connected {
            return;
        }
        let Some(ctl) = bt.ctl.as_mut() else { return };
        bt.note.clear();
        bt.code.clear();
        bt.pairing = Some(d.mac.clone());
        ctl.say(&format!("{} {}\n", if d.paired { "connect" } else { "pair" }, d.mac));
    }
}

/// pico2wave at 60% via PipeWire, falling back to ALSA.
const SAY_F5: &str = r#"f=${XDG_RUNTIME_DIR:-/tmp}/nami-setup-says.wav; pico2wave -l en-US -w "$f" "To use the screen reader, press F5." && { pw-play --volume 0.6 "$f" 2>/dev/null || aplay -q "$f"; }; rm -f "$f""#;

/// nami first-person's PICTURES.
const PICTURES_AT: &str = "/var/lib/namios-greeter-look";

/// Returns whether to refresh the device list.
fn this_heard(bt: &mut Bt, heard: Heard) -> bool {
    match heard {
        Heard::NoController => bt.none = true,
        Heard::Changed => return true,
        Heard::Paired => {
            if let (Some(mac), Some(ctl)) = (bt.pairing.clone(), bt.ctl.as_mut()) {
                ctl.say(&format!("trust {mac}\nconnect {mac}\n"));
            }
        }
        Heard::Connected => {
            bt.note = "Connected.".into();
            bt.pairing = None;
            bt.code.clear();
            return true;
        }
        Heard::Failed => {
            bt.note = "Couldn't connect. Make sure the device is in pairing mode, then press Enter to try again.".into();
            bt.pairing = None;
            bt.code.clear();
        }
        Heard::Passkey(code) => bt.code = code,
    }
    false
}

/// In ms: bar fill, text fade, logo and ring, hold, then fade-out while the wallpaper unblurs.
const WELCOME_ENDS: u64 = 450 + 200 + 200 + 1300 + 1200 - 100 + 1000;
/// ms offsets.
const WELCOMED_AT: u64 = 850;
const LEAVING_AT: u64 = 850 + 1300 + 1200 - 100;

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.want_wall(window, cx);
        let dark = self.look.dark();
        draw::DARK.store(dark, Ordering::Relaxed);
        draw::ACCENT.store(self.look.accent_at(), Ordering::Relaxed);
        draw::SOLID.store(self.access[SOLID] || self.access[CONTRAST], Ordering::Relaxed);
        crate::look::color::DARK.store(dark, Ordering::Relaxed);
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let ms = |n: u64| crate::motion::ms(n);
        let w = self.welcome;
        let since = |at: u64| w.map(|t| t.elapsed().saturating_sub(ms(at)));
        let part = |at: u64, length: u64| since(at).map(|e| (e.as_secs_f32() / ms(length).as_secs_f32()).clamp(0., 1.)).unwrap_or(0.);
        let out = crate::motion::ease_out();
        let welcomed = w.is_some_and(|t| t.elapsed() >= ms(WELCOMED_AT));
        let bar_full = out(part(0, 450));
        let shown = self.shown + (1. - self.shown) * bar_full;
        let words = if welcomed { out(part(WELCOMED_AT, 450)) } else { 1. - part(650, 200) };
        let lift = if welcomed { 12. * (1. - out(part(WELCOMED_AT, 600))) } else { 0. };
        // Ease-out-back: the logo overshoots slightly.
        let grow = {
            let t = part(WELCOMED_AT, 750);
            let (c1, c3) = (1.70158, 2.70158);
            if welcomed { 1. + c3 * (t - 1.).powi(3) + c1 * (t - 1.).powi(2) } else { 0. }
        };
        let mark_size = 26. + (36. - 26.) * grow;
        let ring = out(part(WELCOMED_AT, 1300));
        let leaving = crate::motion::ease_in_out()(part(LEAVING_AT, 800));
        let soft_wall = 1. - crate::motion::ease_in_out()(part(LEAVING_AT, 1000));
        if w.is_some() || self.busy || self.timezone.finding {
            window.request_animation_frame();
        }
        let bt_open = self.bt.is_some();
        let busy = self.busy || w.is_some();
        let first_name = self.name.read(cx).content.split_whitespace().next().unwrap_or("").to_string();
        let (title, about) = if welcomed {
            ("You're All Set".to_string(), format!("Welcome, {first_name}."))
        } else if busy {
            ("Setting Up Your Computer".into(), if self.says.is_empty() { "Getting ready".into() } else { self.says.clone() })
        } else if bt_open {
            ("Connect a Mouse or Keyboard".into(), "Put the device in pairing mode. Usually, you hold the button underneath until a light blinks.".into())
        } else {
            self.words()
        };
        self.say_state(dark, welcomed, bt_open);

        let mark = div()
            .relative()
            .size(px(56.))
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(mark_size * 1.5)).flex_none().flex().items_center().justify_center().child(glyph("mark", mark_size * 1.5, ink())))
            .when(ring > 0. && ring < 1., |d| {
                let across = 56. + 128. * ring;
                d.child(div().absolute().left(px(28. - across / 2.)).top(px(28. - across / 2.)).size(px(across)).rounded_full().border_2().border_color(rgba((ink() << 8) | ((0.5 * (1. - ring) * 255.) as u32))))
            });
        let top = if busy || bt_open || self.step == Step::Language {
            if bt_open { draw::page_icon("bluetooth").into_any_element() } else { mark.into_any_element() }
        } else {
            match self.step {
                Step::Keyboard => draw::page_icon("keyboard").into_any_element(),
                Step::Access => draw::page_icon("accessibility").into_any_element(),
                Step::Wifi => draw::page_icon("wifi").into_any_element(),
                Step::Zone => draw::page_icon("clock").into_any_element(),
                Step::Account => draw::face(&self.name.read(cx).content, self.picture_now(), 56.).into_any_element(),
                Step::Look => draw::page_icon("sun-moon").into_any_element(),
                _ => draw::page_icon("windows-floating").into_any_element(),
            }
        };
        let heading = div()
            .relative()
            .top(px(lift))
            .opacity(words)
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(div().type_size(text::TITLE).font_weight(FontWeight::SEMIBOLD).text_color(rgb(ink())).child(title))
            .child(div().max_w(px(INSIDE)).text_center().text_size(px(text::BODY)).line_height(px(20.)).text_color(rgb(muted())).child(about));

        let body: gpui::AnyElement = if busy {
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .pt(px(14.))
                .opacity(if w.is_some() { 1. - part(650, 200) } else { 1. })
                .child(draw::progress_bar(INSIDE - 60., shown))
                .child(div().max_w(px(INSIDE - 40.)).text_center().text_size(px(text::META)).line_height(px(17.)).text_color(rgb(faint())).child("Your choices are being saved to your settings files. This can take a few minutes."))
                .into_any_element()
        } else if bt_open {
            self.bt_panel().into_any_element()
        } else {
            match self.step {
                Step::Language => self.list_page(LANGUAGES, window, cx).into_any_element(),
                Step::Keyboard => self.keyboard_page(window, cx).into_any_element(),
                Step::Access => self.access_page(window, cx).into_any_element(),
                Step::Wifi => self.wifi_page(window, cx).into_any_element(),
                Step::Zone => self.zone_page(window, cx).into_any_element(),
                Step::Account => self.account_page(window, cx).into_any_element(),
                Step::Look => self.look_page(window, cx).into_any_element(),
                Step::Work => self.work_page(window, cx).into_any_element(),
            }
        };

        let height = (f32::from(window.viewport_size().height) - 80.).clamp(480., HEIGHT);
        let panel = div()
            .w(px(WIDTH))
            .when(!busy, |d| d.h(px(height)))
            .when(busy, |d| d.pb(px(38.)))
            .flex()
            .flex_col()
            .rounded(crate::look::round(crate::look::shape::CARD + 8.))
            .bg(draw::panel_fill(self.look.lens.material(self.look.glass)))
            .border_1()
            .border_color(line())
            .shadow(crate::look::soft_shadow())
            .overflow_hidden()
            .child(div().flex_none().pt(px(34.)).px(px(40.)).flex().flex_col().items_center().gap(px(16.)).child(top).child(heading))
            .child(div().when(!busy, |d| d.flex_1().min_h_0()).px(px((WIDTH - INSIDE) / 2.)).pt(px(22.)).flex().flex_col().child(body))
            .when(w.is_none() && !self.busy, |d| d.child(self.foot(bt_open, cx)));

        div()
            .id("setup")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .font_family(crate::look::font())
            .text_color(rgb(ink()))
            .on_key_down(cx.listener(Self::key))
            .on_any_mouse_down(cx.listener(|this, _, _, _| this.touched = true))
            .child(face::backdrop(self.wall.as_ref().map(|(_, w)| w), soft_wall, face::Tone { light: !dark }, 0.5 * face::Tone { light: !dark }.dim()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .opacity(1. - leaving)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(panel)
                    .when(!self.busy && w.is_none(), |d| d.child(self.power(cx))),
            )
    }
}

impl Setup {
    fn words(&self) -> (String, String) {
        let (title, about) = match self.step {
            Step::Language => ("Welcome to namiOS", "Choose your language.".to_string()),
            Step::Keyboard => ("Choose Your Keyboard", "Choose the layout that matches your keyboard, then type below to try it.".into()),
            Step::Access => ("Accessibility", "Turn on features that make namiOS easier to see and use. You can change these anytime in Settings.".into()),
            Step::Wifi => ("Connect to Wi-Fi", if self.seeded() { "Choose a network so namiOS can finish setting up your apps.".into() } else { "Choose a network so namiOS can get apps and updates.".into() }),
            Step::Zone if self.timezone.auto => ("Time Zone", "namiOS sets your time zone automatically using your internet address.".into()),
            Step::Zone => ("Time Zone", "Choose the time zone you're in.".into()),
            Step::Account => ("Create Your Account", "You'll use this account to log in, add apps and change settings.".into()),
            Step::Look => ("Choose Your Look", "Auto switches between light and dark during the day. You can change this later in Settings.".into()),
            Step::Work => ("Windows and Shortcuts", "Choose how windows open and which key runs shortcuts. You can change these later in Settings.".into()),
        };
        (title.to_string(), about)
    }

    fn say_state(&self, dark: bool, welcomed: bool, bt_open: bool) {
        let l = &self.look;
        let access: Vec<&str> = ["screen-reader", "larger-text", "contrast", "reduce-motion", "reduce-transparency"].into_iter().zip(self.access).filter(|(_, on)| *on).map(|(w, _)| w).collect();
        super::say_state(
            "nami-greeter",
            &format!(
                "face=setup\npage={}\nbluetooth={bt_open}\nbusy={}\nwelcome={welcomed}\ndark={dark}\nappearance={}\naccent={}\nglass={}\nwindows={}\nkeys={}\nwifi={}\nseed={}\nlens={}\nlanguage={}\nkeyboard={}\ntimezone={}\nauto={}\naccess={}\npicture={}\nspoke={}\n",
                self.step.word(),
                self.busy,
                l.appearance,
                l.accent,
                l.glass.word(),
                l.windows,
                if l.mac { "mac" } else { "linux" },
                self.wifi.wanted,
                self.seeded() || !self.offered.is_empty(),
                l.lens.word(),
                self.language,
                self.layout,
                self.zone_now(),
                self.timezone.auto,
                access.join(","),
                self.picture,
                self.spoke,
            ),
        );
    }

    fn picture_now(&self) -> Option<Arc<RenderImage>> {
        self.picture.checked_sub(1).and_then(|i| self.pictures.get(i)).map(|(_, p)| p.clone())
    }

    fn want_wall(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (size, scale) = (window.viewport_size(), window.scale_factor());
        let (w, h) = ((f32::from(size.width) * scale).round() as u32, (f32::from(size.height) * scale).round() as u32);
        let key = format!("{w}x{h}");
        if self.loading || self.wall.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        self.loading = true;
        let making = cx.background_executor().spawn(async move { face::wall(Path::new(crate::wall::default()), w, h) });
        cx.spawn(async move |this, cx| {
            let made = making.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.wall = made.map(|m| (key, m));
                cx.notify();
            });
        })
        .detach();
    }

    /// Always present in the same place.
    fn foot(&self, bt_open: bool, cx: &mut Context<Self>) -> Div {
        let foot = div().flex_none().h(px(66.)).px(px(26.)).flex().items_center().justify_between().border_t_1().border_color(line());
        if bt_open {
            return foot
                .child(div().flex().items_center().gap(px(6.)).text_size(px(text::META)).text_color(rgb(faint())).child(draw::key_cap("↑")).child(draw::key_cap("↓")).child(div().mr(px(8.)).child("Select")).child(draw::key_cap("Enter")).child("Connect"))
                .child(draw::button("done", "Done", true, cx).on_click(cx.listener(|this, _, window, cx| this.bt_hide(window, cx))));
        }
        let left = if self.step == Step::Language {
            div()
                .flex()
                .gap(px(4.))
                .child(draw::quiet("accessibility", "accessibility", "Accessibility", cx).child(draw::key_cap("F5")).on_click(cx.listener(|this, _, window, cx| this.open_access(window, cx))))
                .child(draw::quiet("bluetooth", "bluetooth", "Bluetooth", cx).on_click(cx.listener(|this, _, window, cx| this.bt_show(window, cx))))
        } else {
            div().child(draw::button("back", "Back", false, cx).on_click(cx.listener(|this, _, window, cx| this.back(window, cx))))
        };
        let continue_as = match self.step {
            Step::Access if self.access_from.is_some() => "Done",
            Step::Access if !self.access.contains(&true) => "Not Now",
            Step::Wifi if self.wifi.asking.is_some() => "Join",
            Step::Wifi if self.wifi.connected.is_none() => "Not Now",
            Step::Work => "Set Up",
            _ => "Continue",
        };
        let quiet = matches!(continue_as, "Not Now");
        let go = draw::button("continue", continue_as, !quiet, cx).on_click(cx.listener(move |this, _, window, cx| {
            if this.step == Step::Wifi && this.wifi.asking.is_some() {
                this.wifi_join_typed(cx);
            } else {
                this.next(window, cx);
            }
        }));
        let right = div().flex().gap(px(8.)).when(self.step == Step::Wifi && self.wifi.asking.is_some(), |d| {
            d.child(draw::button("not-now", "Not Now", false, cx).on_click(cx.listener(|this, _, window, cx| {
                this.wifi.asking = None;
                this.next(window, cx);
            })))
        });
        foot.child(left).child(right.child(go))
    }

    fn list_view(&self, list: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let hits = self.hits(list, cx);
        let rows = Self::rows_of(list);
        let value = self.value(list).to_string();
        let first = self.view.min(hits.len().saturating_sub(rows));
        let typed = self.find.read(cx).content.trim().to_string();
        let searching = self.find.focus_handle(cx).contains_focused(window, cx);
        let search = div()
            .h(px(32.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(crate::look::round(7.))
            .bg(soft())
            .border_1()
            .border_color(if searching { strong() } else { rgba(0) })
            .text_size(px(text::CALLOUT))
            .child(glyph("search", 14., faint()))
            .child(div().flex_1().min_w_0().child(self.find.clone()));
        let none = hits.is_empty().then(|| div().h(px(32.)).px(px(10.)).flex().items_center().text_size(px(text::CALLOUT)).text_color(rgb(muted())).child(div().truncate().child(if self.items(list).is_empty() { "Loading…".to_string() } else { format!("No Results for “{typed}”") })));
        let id_of = |i: usize| ElementId::NamedInteger(format!("list-{list}").into(), i as u64);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(search)
            .child(
                div()
                    .id(("rows", list))
                    .h(px(rows as f32 * 32. + 10.))
                    .p(px(4.))
                    .rounded(crate::look::round(10.))
                    .bg(field())
                    .border_1()
                    .border_color(line())
                    .flex()
                    .flex_col()
                    .role(gpui::Role::List)
                    .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, window, cx| {
                        let dy = f32::from(e.delta.pixel_delta(window.line_height()).y);
                        if dy.abs() >= 1. {
                            let n = this.hits(list, cx).len();
                            this.view = if dy < 0. { this.view + 1 } else { this.view.saturating_sub(1) }.min(n.saturating_sub(Self::rows_of(list)));
                            cx.notify();
                        }
                    }))
                    .children(hits.into_iter().enumerate().skip(first).take(rows).map(|(i, (id, name))| {
                        let picked = id == value;
                        draw::row(id_of(i), picked)
                            .press()
                            .hover(|s| s.bg(lit()))
                            .role(gpui::Role::ListItem)
                            .aria_label(name.clone())
                            .aria_toggled(if picked { gpui::Toggled::True } else { gpui::Toggled::False })
                            .text_size(px(text::BODY))
                            .text_color(rgb(if picked { ink() } else { muted() }))
                            .when(picked, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .when(picked, |d| d.child(glyph("check", 16., ink())))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick(list, id.clone());
                                cx.notify();
                            }))
                    }))
                    .children(none),
            )
    }

    fn list_page(&self, list: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        div().w_full().child(self.list_view(list, window, cx))
    }

    fn keyboard_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        div().w_full().flex().flex_col().gap(px(14.)).child(self.list_view(KEYBOARDS, window, cx)).child(draw::boxed(&self.try_keys, false, window, cx))
    }

    fn access_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let keys = window.last_input_was_keyboard();
        let offline = !self.online();
        div().w_full().flex().flex_col().rounded(crate::look::round(10.)).bg(field()).border_1().border_color(line()).p(px(4.)).children(ACCESS.iter().enumerate().map(|(i, (icon, name, about))| {
            let on = self.access[i];
            let ring = keys && self.access_rows[i].is_focused(window);
            let about = if i == SCREEN_READER {
                if offline && !self.wifi.wanted {
                    "Requires an internet connection. You can add it later in Settings.".to_string()
                } else if offline {
                    format!("{about} Downloads about 0.7 GB once you join a Wi-Fi network.")
                } else {
                    format!("{about} Downloads about 0.7 GB.")
                }
            } else {
                about.to_string()
            };
            let can = !(i == SCREEN_READER && offline && !self.wifi.wanted);
            div()
                .id(("access", i))
                .track_focus(&self.access_rows[i])
                .min_h(px(54.))
                .px(px(12.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(crate::look::round(7.))
                .border_1()
                .border_color(if ring { strong() } else { rgba(0) })
                .when(can, |d| d.cursor_pointer().hover(|s| s.bg(lit())))
                .when(!can, |d| d.opacity(0.55))
                .role(gpui::Role::Switch)
                .aria_label(*name)
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .child(div().size(px(30.)).flex_none().flex().items_center().justify_center().rounded(crate::look::round(8.)).bg(soft()).child(glyph(icon, 17., ink())))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(*name)).child(div().text_size(px(text::META)).line_height(px(16.)).text_color(rgb(muted())).child(about)))
                .child(draw::switch(on))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_access(i, cx)))
        }))
    }

    fn wifi_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let wifi = &self.wifi;
        let enterprise = self.asking_enterprise();
        let unchecked = self.wifi_domain.read(cx).content.trim().is_empty();
        const ROWS: usize = 6;
        let first = wifi.at.unwrap_or(0).saturating_sub(ROWS - 1).min(wifi.networks.len().saturating_sub(ROWS));
        let list = div()
            .id("networks")
            .w_full()
            .p(px(4.))
            .rounded(crate::look::round(10.))
            .bg(field())
            .border_1()
            .border_color(line())
            .flex()
            .flex_col()
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, window, cx| {
                let dy = f32::from(e.delta.pixel_delta(window.line_height()).y);
                if dy.abs() >= 1. {
                    let n = this.wifi.networks.len();
                    this.wifi.at = Some(if dy < 0. { this.wifi.at.map_or(0, |a| a + 1) } else { this.wifi.at.unwrap_or(0).saturating_sub(1) }.min(n.saturating_sub(1))).filter(|_| n > 0);
                    cx.notify();
                }
            }))
            .when(wifi.networks.is_empty(), |d| d.h(px(46.)).items_center().justify_center().child(div().text_size(px(text::CALLOUT)).text_color(rgb(muted())).child("Looking for networks…")))
            .children(wifi.networks.iter().enumerate().skip(first).take(ROWS).map(|(i, n)| {
                let on = wifi.connected.as_deref() == Some(n.ssid.as_str());
                let joining = wifi.joining.as_deref() == Some(n.ssid.as_str());
                draw::row(("network", i), wifi.at == Some(i))
                    .h(px(38.))
                    .press()
                    .child(div().opacity(if n.signal >= 60 { 1. } else if n.signal >= 35 { 0.75 } else { 0.5 }).child(glyph("wifi", 16., ink())))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(text::BODY)).when(on, |d| d.font_weight(FontWeight::SEMIBOLD)).child(n.ssid.clone()))
                    .when(joining, |d| d.child(div().text_size(px(text::META)).text_color(rgb(muted())).child("Connecting…")))
                    .when(on && !joining, |d| d.child(glyph("check", 16., good())))
                    .when(n.secure && !on && !joining, |d| d.child(glyph("lock", 14., faint())))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.wifi.at = Some(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.wifi_pick(i, window, cx)))
            }));
        let bad_note = !wifi.note.is_empty() && !wifi.note.starts_with("Connected");
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(list)
            .when_some(wifi.asking.clone().filter(|_| !enterprise), |d, ssid| d.child(div().h(px(4.))).child(div().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(muted())).child(format!("Password for “{ssid}”"))).child(draw::boxed(&self.wifi_password, bad_note, window, cx)))
            // 802.1X: a name, the password, and the domain whose certificate is trusted.
            .when_some(wifi.asking.clone().filter(|_| enterprise), |d, ssid| {
                d.child(div().h(px(4.)))
                    .child(div().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(muted())).child(format!("Name and password for “{ssid}”")))
                    .child(draw::boxed(&self.wifi_identity, false, window, cx))
                    .child(draw::boxed(&self.wifi_password, bad_note, window, cx))
                    .child(draw::boxed(&self.wifi_domain, false, window, cx))
                    .when(unchecked, |d| d.child(div().text_size(px(text::META)).text_color(rgb(muted())).child(crate::wifi::UNCHECKED)))
            })
            .when(!wifi.note.is_empty(), |d| d.child(div().w_full().text_center().text_size(px(text::CALLOUT)).text_color(rgb(if bad_note { bad() } else { good() })).child(wifi.note.clone())))
    }

    fn zone_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let keys = window.last_input_was_keyboard() && self.auto_row.is_focused(window);
        let online = self.online();
        let auto = self.timezone.auto;
        let switch_row = div()
            .id("auto")
            .track_focus(&self.auto_row)
            .px(px(14.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(crate::look::round(10.))
            .bg(field())
            .border_1()
            .border_color(if keys { strong() } else { line() })
            .cursor_pointer()
            .role(gpui::Role::Switch)
            .aria_label("Set time zone automatically")
            .aria_toggled(if auto { gpui::Toggled::True } else { gpui::Toggled::False })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child("Set time zone automatically"))
                    .child(div().text_size(px(text::META)).line_height(px(16.)).text_color(rgb(muted())).child("Uses this computer's internet address. Nothing else is sent.")),
            )
            .child(draw::switch(auto))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_auto(cx)));
        let page = div().w_full().flex().flex_col().gap(px(14.));
        let page = if online { page.child(switch_row) } else { page };
        if auto {
            let named = |z: &str| self.zones.iter().find(|(id, _)| id == z).map(|(_, n)| n.clone()).unwrap_or_else(|| z.replace('_', " "));
            let (zone, said) = match (&self.timezone.found, self.timezone.finding) {
                (Some(z), _) => (named(z), "Found from your internet address."),
                (None, true) => (named(&self.zone), "Finding your time zone…"),
                (None, false) => (named(&self.zone), "Based on your language. namiOS checks again once you're set up."),
            };
            page.child(
                div()
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(crate::look::round(10.))
                    .bg(soft())
                    .child(glyph("location", 18., muted()))
                    .child(div().flex_1().flex().flex_col().gap(px(1.)).child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(zone)).child(div().text_size(px(text::META)).text_color(rgb(muted())).child(said))),
            )
        } else {
            page.child(self.list_view(ZONES, window, cx))
        }
    }

    fn account_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let keys = window.last_input_was_keyboard() && self.picture_row.is_focused(window);
        let name = self.name.read(cx).content.to_string();
        let mismatch = {
            let again = self.again.read(cx).content.clone();
            !again.is_empty() && again != self.password.read(cx).content
        };
        let said = if !self.problem.is_empty() { self.problem.clone() } else { self.error.clone() };
        let pair = |a: Div, b: Div| div().w_full().flex().gap(px(12.)).child(a.flex_1()).child(b.flex_1());
        fn at(l: &'static str, input: &Entity<TextInput>, wrong: bool, window: &Window, cx: &gpui::App) -> Div {
            div().flex().flex_col().gap(px(5.)).child(draw::label(l)).child(draw::boxed(input, wrong, window, cx))
        }
        let pictures = div()
            .id("pictures")
            .track_focus(&self.picture_row)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .p(px(4.))
            .rounded(crate::look::round(24.))
            .border_1()
            .border_color(if keys { strong() } else { rgba(0) })
            .role(gpui::Role::RadioGroup)
            .aria_label("Picture")
            .children((0..=self.pictures.len()).map(|i| {
                let on = self.picture == i;
                let picture = i.checked_sub(1).and_then(|n| self.pictures.get(n)).map(|(_, p)| p.clone());
                div()
                    .id(("picture", i))
                    .p(px(2.))
                    .rounded_full()
                    .border_2()
                    .border_color(if on { rgb(draw::fill()).into() } else { rgba(0) })
                    .cursor_pointer()
                    .press()
                    .role(gpui::Role::RadioButton)
                    .aria_label(if i == 0 { "Initial".to_string() } else { format!("Picture {i}") })
                    .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                    .child(draw::face(&name, picture, 32.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.picture = i;
                        cx.notify();
                    }))
            }));
        let login = self.login.read(cx).content.trim().to_string();
        let computer = if login_is_fine(&login) { format!("This computer will be named “{}”.", self.hostname(&login)) } else { String::new() };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().justify_center().child(pictures))
            .child(pair(at("Full Name", &self.name, false, window, cx), at("Account Name", &self.login, false, window, cx)))
            .child(pair(at("Password", &self.password, false, window, cx), at("Verify", &self.again, mismatch, window, cx)))
            .child(at("Password Hint", &self.hint, false, window, cx))
            .child(div().text_size(px(text::META)).text_color(rgb(if said.is_empty() { faint() } else { bad() })).child(if said.is_empty() { computer } else { said }))
    }

    fn look_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let keys = window.last_input_was_keyboard();
        let ring = |n: usize| keys && self.rows[n].is_focused(window);
        let l = &self.look;
        let appearance = div()
            .id("appearance")
            .track_focus(&self.rows[0])
            .flex()
            .gap(px(14.))
            .p(px(6.))
            .rounded(crate::look::round(14.))
            .border_1()
            .border_color(if ring(0) { strong() } else { rgba(0) })
            .role(gpui::Role::RadioGroup)
            .aria_label("Appearance")
            .children(APPEARANCES.map(|(id, name)| {
                draw::picture_tile(ElementId::Name(format!("look-{id}").into()), name, l.appearance == id, draw::appearance_picture(id)).on_click(cx.listener(move |this, _, _, cx| {
                    this.look.appearance = id;
                    cx.notify();
                }))
            }));
        let accents = div()
            .id("accents")
            .track_focus(&self.rows[1])
            .flex()
            .justify_between()
            .px(px(8.))
            .py(px(6.))
            .rounded_full()
            .border_1()
            .border_color(if ring(1) { strong() } else { rgba(0) })
            .role(gpui::Role::RadioGroup)
            .aria_label("Accent Colour")
            .children(crate::themes::ACCENTS.iter().map(|(id, name, light, on_dark)| {
                let (id, on) = (*id, l.accent == *id);
                div()
                    .id(ElementId::Name(format!("accent-{id}").into()))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .press()
                    .border_2()
                    .border_color(if on { rgb(ink()).into() } else { rgba(0) })
                    .role(gpui::Role::RadioButton)
                    .aria_label(name.to_string())
                    .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                    .child(div().size(px(20.)).rounded_full().bg(rgb(if dark() { *on_dark } else { *light })))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.look.accent = id;
                        cx.notify();
                    }))
            }));
        div().w_full().flex().flex_col().gap(px(8.)).child(appearance).child(div().h(px(10.))).child(draw::label("Accent Colour")).child(accents)
    }

    fn work_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let keys = window.last_input_was_keyboard();
        let ring = |n: usize| keys && self.rows[n].is_focused(window);
        let l = &self.look;
        let windows = div()
            .id("windows")
            .track_focus(&self.rows[2])
            .flex()
            .gap(px(14.))
            .p(px(6.))
            .rounded(crate::look::round(14.))
            .border_1()
            .border_color(if ring(2) { strong() } else { rgba(0) })
            .role(gpui::Role::RadioGroup)
            .aria_label("Windows")
            .children(WINDOWS.map(|(id, name)| {
                draw::picture_tile(ElementId::Name(format!("windows-{id}").into()), name, l.windows == id, draw::windows_picture(id)).on_click(cx.listener(move |this, _, _, cx| {
                    this.look.windows = id;
                    cx.notify();
                }))
            }));
        let windows_said = match l.windows {
            "tiling" => "Windows share the screen, each new one taking half of another's space.",
            "scrolling" => "Windows open side by side in a row you scroll through.",
            _ => "Windows go anywhere, with your apps in the Dock.",
        };
        let me = cx.entity().downgrade();
        let keys_row = div()
            .id("keys")
            .track_focus(&self.rows[3])
            .p(px(3.))
            .rounded_full()
            .border_1()
            .border_color(if ring(3) { strong() } else { rgba(0) })
            .child(draw::segments("keys", vec![("mac", "Mac Keys"), ("linux", "Linux Keys")], if l.mac { "mac" } else { "linux" }, move |word, _, cx| {
                let _ = me.update(cx, |this, cx| {
                    this.look.mac = word == "mac";
                    cx.notify();
                });
            }));
        let keys_said = if l.mac { "Super+C copies. Super+Q quits." } else { "Ctrl+C copies. Super controls the desktop." };
        let said = |t: &'static str| div().px(px(6.)).text_size(px(text::META)).text_color(rgb(faint())).child(t);
        let error = (!self.error.is_empty()).then(|| div().text_size(px(text::CALLOUT)).text_color(rgb(bad())).child(self.error.clone()));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(windows)
            .child(said(windows_said))
            .child(div().h(px(12.)))
            .child(draw::label("Keyboard Shortcuts"))
            .child(keys_row)
            .child(said(keys_said))
            .children(error)
    }

    fn bt_panel(&self) -> Div {
        let Some(bt) = self.bt.as_ref() else { return div() };
        let list = div()
            .w_full()
            .p(px(4.))
            .rounded(crate::look::round(10.))
            .bg(field())
            .border_1()
            .border_color(line())
            .flex()
            .flex_col()
            .when(bt.devices.is_empty(), |d| {
                // Steady when there's no Bluetooth controller.
                let t = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 1400) as f32 / 1400.;
                let breath = if bt.none { 1. } else { 0.625 + 0.375 * (t * std::f32::consts::TAU).cos() };
                d.h(px(46.)).items_center().justify_center().child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(div().size(px(7.)).rounded_full().bg(rgb(if bt.none { bad() } else { muted() })).opacity(breath))
                        .child(div().text_size(px(text::CALLOUT)).text_color(rgb(muted())).child(if bt.none { "This computer has no Bluetooth" } else { "Searching…" })),
                )
            })
            .children(bt.devices.iter().enumerate().map(|(i, d)| {
                let (icon, kind, _) = bluetooth::kind(&d.icon);
                let pairing = bt.pairing.as_deref() == Some(d.mac.as_str());
                let status = if pairing { "Connecting…" } else if d.connected { "Connected" } else if d.paired { "Paired" } else { "" };
                div()
                    .id(("device", i))
                    .h(px(46.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(crate::look::round(7.))
                    .when(i == bt.current, |d| d.bg(lit()))
                    .child(glyph(icon, 20., ink()))
                    .child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(d.name.clone())).when(!kind.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(faint())).child(kind))))
                    .child(div().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(if d.connected && !pairing { good() } else { muted() })).child(status))
            }));
        let spaced: String = bt.code.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(list)
            .when(!bt.code.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .py(px(12.))
                        .rounded(crate::look::round(10.))
                        .bg(soft())
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(4.))
                        .child(div().text_size(px(text::CALLOUT)).text_color(rgb(muted())).child("Type this code on the device, then press Enter."))
                        .child(div().type_size(26.).font_weight(FontWeight::SEMIBOLD).child(spaced)),
                )
            })
            .when(!bt.note.is_empty(), |d| d.child(div().w_full().text_center().text_size(px(text::CALLOUT)).text_color(rgb(if bt.note.starts_with("Connected") { good() } else { muted() })).child(bt.note.clone())))
    }

    /// Drawn on the wallpaper, so always light.
    fn power(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let one = |id: &'static str, icon: &'static str, label: &'static str, action: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(6.))
                .py(px(4.))
                .rounded(crate::look::round(6.))
                .cursor_pointer()
                .press()
                .text_size(px(text::CALLOUT))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(0xd5dbe5))
                .hover(|s| s.text_color(rgb(0xf7f8f8)))
                .child(glyph(icon, 16., 0xd5dbe5))
                .child(label)
                .stop(cx)
                .on_click(move |_, _, _| {
                    crate::bounded::go(Command::new("systemctl").arg(action));
                })
        };
        div().absolute().left_0().right_0().bottom(px(22.)).flex().justify_center().gap(px(22.)).child(one("restart", "restart", "Restart", "reboot")).child(one("shut-down", "power", "Shut Down", "poweroff"))
    }
}

/// Input: `nmcli -t -f TYPE,STATE device`.
fn wifi_wanted(devices: &str) -> bool {
    !wired(devices) && devices.lines().map(crate::wifi::fields).any(|f| f.first().is_some_and(|t| t == "wifi"))
}

fn wired(devices: &str) -> bool {
    devices.lines().map(crate::wifi::fields).any(|f| f.len() >= 2 && f[0] == "ethernet" && f[1] == "connected")
}

/// One entry per SSID (its strongest signal), strongest first, plus the connected SSID.
fn networks_of(list: &str) -> (Vec<Net>, Option<String>) {
    let mut out: Vec<Net> = Vec::new();
    let mut on = None;
    for f in list.lines().map(crate::wifi::fields) {
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let signal = f[2].parse().unwrap_or(0);
        if f[0] == "*" {
            on = Some(f[1].clone());
        }
        let secure = !f[3].is_empty() && f[3] != "--";
        match out.iter_mut().find(|n| n.ssid == f[1]) {
            Some(n) => n.signal = n.signal.max(signal),
            None => out.push(Net { ssid: f[1].clone(), signal, secure, enterprise: crate::wifi::enterprise(&f[3]) }),
        }
    }
    out.sort_by(|a, b| b.signal.cmp(&a.signal));
    (out, on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_name_from_a_name() {
        assert_eq!(login_of("Ada Lovelace"), "ada");
        assert_eq!(login_of("  Søren Kierkegaard"), "sren");
        assert_eq!(login_of("Émile Zola"), "emile");
        assert_eq!(login_of("4chan"), "");
        assert!(login_is_fine("test") && !login_is_fine("root") && !login_is_fine("Ada") && !login_is_fine("1a"));
        assert!(hostname_is_fine("namios") && hostname_is_fine("my-laptop") && !hostname_is_fine("-x") && !hostname_is_fine("a b"));
    }

    #[test]
    fn a_languages_name_when_the_computer_doesnt_say() {
        // Without glibc locale data.
        let name = language_name("xx_YY.UTF-8");
        assert_eq!(name, "xx (YY)");
        assert!(language_name("da_DK.UTF-8").to_lowercase().starts_with("dansk"));
    }

    #[test]
    fn wifi_only_without_a_cable() {
        assert!(wifi_wanted("wifi:disconnected\nloopback:connected (externally)\n"));
        assert!(!wifi_wanted("ethernet:connected\nwifi:disconnected\n"));
        assert!(!wifi_wanted("ethernet:unavailable\n"));
        assert!(wired("ethernet:connected\nwifi:disconnected\n") && !wired("ethernet:unavailable\nwifi:connected\n"));
        let (nets, on) = networks_of(" :Cafe\\:Open:40:\n*:Home:80:WPA2\n :Home:60:WPA2\n : :10:\n :Hidden::WPA2\n");
        assert_eq!(on.as_deref(), Some("Home"));
        assert_eq!(nets.iter().map(|n| (n.ssid.as_str(), n.signal, n.secure)).collect::<Vec<_>>(), [("Home", 80, true), ("Cafe:Open", 40, false), (" ", 10, false), ("Hidden", 0, true)]);
    }

    #[test]
    fn the_look_as_the_seed_offers_it() {
        let l = Look::default().offered("seed\tyes\nappearance\tlight\naccent\tteal\nglass\tstrong\nlens\tmedium\nkeys\tlinux\nhostname\tbox\n");
        assert_eq!((l.appearance, l.accent, l.glass.word(), l.lens.word(), l.mac), ("light", "teal", "strong", "medium", false));
        assert_eq!(l.json(&[false; 5]), serde_json::json!({ "appearance": "light", "accent": "teal", "glass": "strong", "lens": "medium", "keys": "linux" }));
        let l = Look::default().offered("appearance\tpurple\naccent\tneon\nglass\tthick\n");
        assert_eq!(l, Look::default());
        assert_eq!(Look::default().appearance, "dark");
        assert!(Look::default().dark() && !Look { appearance: "light", ..Look::default() }.dark());
    }

    #[test]
    fn accessibility_as_nami_first_person_takes_it() {
        let mut on = [false; 5];
        on[SCREEN_READER] = true;
        on[LARGER] = true;
        on[CONTRAST] = true;
        on[MOTION] = true;
        let j = Look::default().json(&on);
        assert_eq!((j["screen-reader"].as_bool(), j["reduce-motion"].as_bool(), j["text-size"].as_str(), j["theme"].as_str()), (Some(true), Some(true), Some("large"), Some("high-contrast")));
        assert!(j.get("reduce-transparency").is_none());
    }

    #[test]
    fn the_bar_follows_what_nami_says() {
        let mut s = Steps::default();
        s.hear("updated system.nami");
        assert_eq!(s.says, "Saving your settings");
        s.hear("fetching 2 paths");
        let before = s.progress;
        s.hear("  0123456789abcdefghijklmnopqrstuv-firefox-140");
        assert!(s.progress > before && s.says == "Getting your apps ready");
        s.hear("  0123456789abcdefghijklmnopqrstuv-thunderbird-140");
        assert_eq!(s.says, "Putting it all together");
        s.hear("adding the screen reader");
        assert_eq!(s.says, "Adding the screen reader");
        s.hear("ready: namios");
        assert!((s.progress - 0.95).abs() < 0.001);
    }

    #[derive(Default)]
    struct Steps {
        progress: f32,
        says: String,
        total: u32,
        done: u32,
        last: String,
    }

    impl Steps {
        fn hear(&mut self, line: &str) {
            heard_into(&mut self.progress, &mut self.says, &mut self.total, &mut self.done, &mut self.last, line);
        }
    }
}

/// Path lines (`  <hash>-name`) count towards the announced fetch total.
fn heard_into(progress: &mut f32, says: &mut String, total: &mut u32, done: &mut u32, last: &mut String, line: &str) {
    if line.trim().is_empty() {
        return;
    }
    let at = |progress: &mut f32, p: f32| *progress = progress.max(p.min(0.95));
    let path = line.strip_prefix("  ").is_some_and(|r| r.len() > 33 && r.as_bytes()[32] == b'-' && r[..32].bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()));
    if path {
        *done += 1;
        if *total > 0 {
            at(progress, 0.12 + 0.6 * (*done as f32 / *total as f32).min(1.));
        }
        if *done >= *total {
            *says = "Putting it all together".into();
        }
        return;
    }
    *last = line.trim().to_string();
    if line.starts_with("updated ") {
        *says = "Saving your settings".into();
        at(progress, 0.06);
    } else if line.starts_with("getting ") && line.contains(" packages") {
        *says = "Getting your apps ready".into();
        at(progress, 0.1);
    } else if let Some(n) = line.strip_prefix("fetching ").and_then(|r| r.split(' ').next()).and_then(|n| n.parse::<u32>().ok()) {
        *total += n;
        *says = "Getting your apps ready".into();
        at(progress, 0.12);
    } else if ["building", "unpacking", "compressing"].iter().any(|w| line.starts_with(w)) {
        *says = "Putting it all together".into();
        at(progress, 0.15);
    } else if line.starts_with("adding the screen reader") {
        *says = "Adding the screen reader".into();
        at(progress, 0.8);
    } else if line.starts_with("ready: ") {
        *says = "Ready".into();
        at(progress, 0.95);
    } else {
        let p = *progress + 0.01;
        at(progress, p);
    }
}
