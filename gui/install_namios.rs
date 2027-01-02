//! Install namiOS (`nami-gui --install-namios`), run in the ISO's live session (live.rs);
//! needs no network. Opens by itself (`--ask`) with Try or Install, then Where (next to
//! Windows or erase), You (account; session's language, keyboard, zone, Wi-Fi), Encrypt
//! (LUKS2) and Install (`nami install-to` as root). A drop-in system.nami is passed on
//! with `--seed`; the first person is made at first start (seed.rs).

use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{AnyElement, Context, DispatchPhase, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window, canvas, div, rgb};

use crate::input::TextInput;
use crate::look::{Press as _, Stop as _, button, choice, color, destructive_button, px, text, Type as _};
use crate::nami::{self, Event, InstallDisk, InstallDisks, Room};
use crate::setup_words::{language_name, login_of};

/// live.rs's DROP_IN.
const DROP_IN: &str = "/run/nami-live/drop-in";
const GB: f64 = 1e9;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Ask,
    Where,
    You,
    Encrypt,
    Install,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pick {
    Language,
    Keyboard,
    Zone,
}

struct DropIn {
    /// NAMIOS, Ventoy.
    from: String,
    /// People with their own file there; the first is offered.
    logins: Vec<String>,
    /// system.nami, or the config repo address from `source`.
    what: String,
}

pub struct InstallNamios {
    page: Page,
    focus: FocusHandle,
    drop_in: Option<DropIn>,
    disks: Option<Result<InstallDisks, String>>,
    picked: Option<String>,
    keep_windows: bool,
    /// Bytes.
    share: u64,
    sliding: bool,
    /// Confirmed by name.
    confirming: bool,
    name: Entity<TextInput>,
    login: Entity<TextInput>,
    /// The account name derived from the name; it follows until typed over.
    login_made: String,
    password: Entity<TextInput>,
    again: Entity<TextInput>,
    /// Asked at every start.
    encrypt: bool,
    disk_password: Entity<TextInput>,
    disk_again: Entity<TextInput>,
    language: String,
    keyboard: String,
    zone: String,
    /// `timezone: auto` on the new computer; `zone` until then.
    zone_auto: bool,
    wifi: Option<String>,
    has_wifi: bool,
    /// Languages, keyboards (code, name) and time zones.
    choices: Option<[Vec<(String, String)>; 3]>,
    changing: Option<Pick>,
    find: Entity<TextInput>,
    problem: String,
    step: (String, Option<u64>),
    since: Instant,
    finished: Option<Result<(), String>>,
    /// A failure's own words, under Show Details.
    details: bool,
    secure_boot: bool,
}

/// For `nami first-person`: `auto` plus `timezone-now`, or the zone picked.
fn timezone_said(person: &mut serde_json::Value, auto: bool, zone: &str) {
    if auto {
        person["timezone"] = "auto".into();
        person["timezone-now"] = zone.into();
    } else {
        person["timezone"] = zone.into();
    }
}

/// The session's look for `nami first-person`: only keys and values it accepts (anything else
/// would make it refuse the person), and only what's set.
fn session_look(file: &serde_yaml::Value, windows: &str) -> serde_json::Value {
    let word = |path: &[&str], words: &[&str]| path.iter().try_fold(file, |v, k| v.get(*k)).and_then(|v| v.as_str()).filter(|w| words.contains(w)).map(str::to_string);
    let accents: Vec<&str> = crate::themes::ACCENTS.iter().map(|a| a.0).collect();
    let mut look = serde_json::Map::new();
    let mut put = |key: &str, v: Option<serde_json::Value>| {
        if let Some(v) = v {
            look.insert(key.into(), v);
        }
    };
    put("appearance", word(&["namios", "appearance", "look"], &["light", "dark", "auto"]).map(Into::into));
    put("accent", word(&["namios", "appearance", "accent"], &accents).map(Into::into));
    put("glass", word(&["namios", "appearance", "glass"], &["off", "subtle", "medium", "strong"]).map(Into::into));
    put("keys", word(&["namios", "keyboard", "keys"], &["mac", "linux"]).map(Into::into));
    let own = |w: &&str| w.strip_prefix("/etc/backgrounds/").is_some_and(|n| !n.is_empty() && !n.starts_with('.') && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    put("wallpaper", file["namios"]["appearance"]["wallpaper"].as_str().filter(own).map(Into::into));
    put("dock", file["namios"]["dock"]["on"].as_bool().map(Into::into));
    put("windows", ["floating", "tiling", "scrolling"].contains(&windows).then(|| windows.into()));
    serde_json::Value::Object(look)
}

fn gb(b: u64) -> String {
    format!("{:.0} GB", b as f64 / GB)
}

fn muted(t: impl Into<String>) -> Div {
    div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(t.into())
}

fn problem(t: impl Into<String>) -> Div {
    div().p(px(12.)).rounded(crate::look::round(crate::look::shape::CONTROL)).bg(rgb(color::bad_soft())).text_color(rgb(color::bad())).text_size(px(text::CALLOUT)).child(t.into())
}

/// As Settings left them.
fn now() -> (String, String, String) {
    let locale = std::fs::read_to_string("/etc/locale.conf").unwrap_or_default();
    let language = locale.lines().find_map(|l| l.strip_prefix("LANG=")).map(|v| v.trim_matches('"').to_string()).unwrap_or_else(|| "en_US.UTF-8".into());
    let keys = std::fs::read_to_string("/etc/X11/xorg.conf.d/00-keyboard.conf").unwrap_or_default();
    let keyboard = keys.lines().find(|l| l.contains("XkbLayout")).and_then(|l| l.split('"').nth(3)).unwrap_or("us").to_string();
    let zone = std::fs::read_link("/etc/localtime").ok().map(|p| p.to_string_lossy().rsplit_once("zoneinfo/").map(|(_, z)| z.to_string()).unwrap_or_default()).filter(|z| !z.is_empty()).unwrap_or_else(|| "UTC".into());
    (language, keyboard, zone)
}

/// And whether the session has Wi-Fi at all.
fn wifi_now() -> (Option<String>, bool) {
    let devices = crate::bounded::text("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"], Duration::from_secs(5));
    let mut has = false;
    for l in devices.lines() {
        let f: Vec<&str> = l.splitn(3, ':').collect();
        if f.first() == Some(&"wifi") {
            has = true;
            if f.get(1) == Some(&"connected") {
                return (f.get(2).map(|s| s.to_string()), true);
            }
        }
    }
    (None, has)
}

/// UTF-8 languages, keyboards and zones, as /etc/namios/greeter/choices.sh lists them.
fn load_choices() -> [Vec<(String, String)>; 3] {
    let said = crate::bounded::text("sh", &["/etc/namios/greeter/choices.sh"], Duration::from_secs(20));
    let (mut languages, mut keyboards, mut zones): (Vec<(String, String)>, Vec<(String, String)>, Vec<(String, String)>) = Default::default();
    for l in said.lines() {
        match l.split('\t').collect::<Vec<_>>()[..] {
            ["language", code, ..] if code.to_lowercase().replace('-', "").contains("utf8") => languages.push((code.to_string(), language_name(code))),
            ["keyboard", code, name, ..] => keyboards.push((code.to_string(), name.to_string())),
            ["zone", zone, ..] if !zones.iter().any(|(z, _)| z == zone) => zones.push((zone.to_string(), zone.replace('_', " "))),
            _ => {}
        }
    }
    languages.sort_by(|a, b| a.1.cmp(&b.1));
    keyboards.sort_by(|a, b| a.1.cmp(&b.1));
    zones.sort();
    if !zones.iter().any(|(z, _)| z == "UTC") {
        zones.insert(0, ("UTC".into(), "UTC".into()));
    }
    [languages, keyboards, zones]
}

fn drop_in() -> Option<DropIn> {
    let dir = std::path::Path::new(DROP_IN);
    let source = std::fs::read_to_string(dir.join("source")).ok().and_then(|s| s.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string));
    let what = match source {
        _ if crate::nami::existing(dir.join("system.nami")).is_file() => crate::nami::existing(dir.join("system.nami")).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        Some(s) => s,
        // Only a personal file: installed as theirs; the computer is plain namiOS.
        None if crate::nami::existing(dir.join("user.nami")).is_file() => String::new(),
        None => return None,
    };
    let from = std::fs::read_to_string(dir.join("from")).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut logins: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| crate::nami::existing(e.path().join("user.nami")).is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    logins.sort();
    if what.is_empty() && logins.is_empty() && !crate::nami::existing(dir.join("user.nami")).is_file() {
        return None;
    }
    Some(DropIn { from, logins, what })
}

impl InstallNamios {
    pub fn new(ask: bool, cx: &mut Context<Self>) -> Self {
        let field = |cx: &mut Context<Self>, hint: &str, masked: bool| {
            let f = cx.new(|cx| TextInput::new(cx, hint, "", masked));
            cx.observe(&f, |_, _, cx| cx.notify()).detach();
            f
        };
        let name = field(cx, "Full Name", false);
        let login = field(cx, "Account Name", false);
        cx.observe(&name, |this, name, cx| {
            let made = login_of(&name.read(cx).content);
            let now = this.login.read(cx).content.to_string();
            if now == this.login_made && made != now {
                this.login_made = made.clone();
                this.login.update(cx, |i, cx| i.set(cx, &made));
            }
        })
        .detach();
        let find = field(cx, "Search", false);
        let (language, keyboard, zone) = now();
        let drop_in = drop_in();
        // Offer the login from the drive's personal file.
        let offered = drop_in.as_ref().and_then(|d| d.logins.first().cloned()).unwrap_or_default();
        if !offered.is_empty() {
            login.update(cx, |i, cx| i.set(cx, &offered));
        }
        let mut s = InstallNamios {
            page: if ask { Page::Ask } else { Page::Where },
            focus: cx.focus_handle(),
            drop_in,
            disks: None,
            picked: None,
            keep_windows: true,
            share: 0,
            sliding: false,
            confirming: false,
            name,
            login,
            login_made: String::new(),
            password: field(cx, "Password", true),
            again: field(cx, "Verify", true),
            encrypt: false,
            disk_password: field(cx, "Disk password", true),
            disk_again: field(cx, "Verify", true),
            language,
            keyboard,
            zone,
            zone_auto: true,
            wifi: None,
            has_wifi: false,
            choices: None,
            changing: None,
            find,
            problem: String::new(),
            step: (String::new(), None),
            since: Instant::now(),
            finished: None,
            details: false,
            secure_boot: secure_boot_on(),
        };
        if s.page == Page::Where {
            s.look_at_disks(cx);
        }

        cx.spawn(async move |this, cx| {
            let found = crate::bounded::apart(|| (load_choices(), wifi_now())).await;
            let _ = this.update(cx, |this, cx| {
                if let Some((choices, (wifi, has))) = found {
                    this.choices = Some(choices);
                    (this.wifi, this.has_wifi) = (wifi, has);
                }
                cx.notify();
            });
        })
        .detach();
        s
    }

    pub fn focus(&self, window: &mut Window, cx: &mut gpui::App) {
        window.focus(&self.focus, cx);
    }

    /// As root, off the window's thread.
    fn look_at_disks(&mut self, cx: &mut Context<Self>) {
        self.disks = None;
        cx.spawn(async move |this, cx| {
            let found = crate::bounded::apart(nami::install_disks_as_root).await.unwrap_or_else(|| Err("It stopped.".into()));
            let _ = this.update(cx, |this, cx| {
                if let Ok(list) = &found {
                    // Prefer a disk with room next to Windows, else the first that fits.
                    let first = list.disks.iter().find(|d| d.windows == "windows" && room(d).is_some()).or_else(|| list.disks.iter().find(|d| d.fits));
                    if let Some(d) = first {
                        this.pick(d.clone());
                    }
                }
                this.disks = Some(found);
                cx.notify();
            });
        })
        .detach();
    }

    fn pick(&mut self, d: InstallDisk) {
        self.picked = Some(d.device.clone());
        self.keep_windows = room(&d).is_some();
        if let Some(r) = room(&d) {
            let (least, most) = share_range(self.needs(), r.most);
            self.share = r.default.clamp(least, most);
        }
        self.confirming = false;
    }

    /// Between Install and its end; the window won't close meanwhile.
    pub fn installing(&self) -> bool {
        self.page == Page::Install && self.finished.is_none()
    }

    fn needs(&self) -> u64 {
        self.disks.as_ref().and_then(|d| d.as_ref().ok()).map_or(0, |d| d.needs)
    }

    fn picked_disk(&self) -> Option<InstallDisk> {
        self.disks.as_ref()?.as_ref().ok()?.disks.iter().find(|d| Some(&d.device) == self.picked.as_ref()).cloned()
    }

    fn beside(&self) -> bool {
        self.picked_disk().is_some_and(|d| room(&d).is_some()) && self.keep_windows
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if page == Page::Where && self.disks.is_none() {
            self.look_at_disks(cx);
        }
        self.page = page;
        self.problem.clear();
        self.confirming = false;
        self.changing = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Erasing asks first.
    fn where_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.beside() {
            self.go(Page::You, window, cx);
        } else {
            self.confirming = true;
            crate::look::focus_stop("cancel-erase", window, cx);
            cx.notify();
        }
    }

    /// Closes what's open first.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changing.is_some() {
            self.changing = None;
        } else if self.confirming {
            self.confirming = false;
        } else {
            match self.page {
                Page::You => return self.go(Page::Where, window, cx),
                Page::Encrypt => return self.go(Page::You, window, cx),
                Page::Where => return self.go(Page::Ask, window, cx),
                Page::Ask => return window.remove_window(),
                Page::Install => {}
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Empty: fine.
    fn account_problem(&self, cx: &Context<Self>) -> String {
        let text = |i: &Entity<TextInput>| i.read(cx).content.to_string();
        let (name, login, password, again) = (text(&self.name).trim().to_string(), text(&self.login).trim().to_string(), text(&self.password), text(&self.again));
        if name.is_empty() {
            "Enter your name.".into()
        } else if let Some(why) = crate::setup_words::login_problem(&login, &["namios"]) {
            why.into()
        } else if password.is_empty() {
            "Enter a password.".into()
        } else if password != again {
            "The passwords don't match.".into()
        } else {
            String::new()
        }
    }

    fn you_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let problem = self.account_problem(cx);
        if problem.is_empty() {
            self.go(Page::Encrypt, window, cx);
        } else {
            self.problem = problem;
            cx.notify();
        }
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let text = |i: &Entity<TextInput>| i.read(cx).content.to_string();
        let (name, login, password, again) = (text(&self.name).trim().to_string(), text(&self.login).trim().to_string(), text(&self.password), text(&self.again));
        let (disk_password, disk_again) = (text(&self.disk_password), text(&self.disk_again));
        self.problem = if self.encrypt && disk_password.chars().count() < 8 {
            "The disk password must have at least 8 characters.".into()
        } else if self.encrypt && disk_password != disk_again {
            "The disk passwords don't match.".into()
        } else if name.is_empty() {
            "Enter your name.".into()
        } else if let Some(why) = crate::setup_words::login_problem(&login, &["namios"]) {
            why.into()
        } else if password.is_empty() {
            "Enter a password.".into()
        } else if password != again {
            "The passwords don't match.".into()
        } else {
            String::new()
        };
        cx.notify();
        let Some(disk) = self.picked_disk() else { return };
        if !self.problem.is_empty() {
            return;
        }
        // Named after them ("ada-laptop"), as first-start setup names it, not "namios".
        let laptop = std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("BAT"));
        let hostname = crate::setup_words::computer_name(&login, laptop);
        let mut person = serde_json::json!({ "login": login, "name": name, "password": password, "language": self.language, "keyboard": self.keyboard, "hostname": hostname });
        timezone_said(&mut person, self.zone_auto, &self.zone);
        let look = session_look(&crate::nami::yaml(&std::fs::read_to_string(crate::nami::user_file()).unwrap_or_default()).unwrap_or(serde_yaml::Value::Null), crate::look::windows_mode());
        if look.as_object().is_some_and(|l| !l.is_empty()) {
            person["look"] = look;
        }
        // install-to removes it before anything is kept; never written to disk.
        if self.encrypt {
            person["disk-password"] = disk_password.into();
        }
        let share = self.beside().then(|| {
            let (least, most) = self.picked_disk().as_ref().and_then(room).map_or((0, u64::MAX), |r| share_range(self.needs(), r.most));
            self.share.clamp(least, most)
        });
        let seed = self.drop_in.as_ref().map(|_| DROP_IN);
        self.page = Page::Install;
        self.step = ("partition".into(), None);
        self.since = Instant::now();
        self.finished = None;
        let mut rx = nami::install_namios(&disk.device, share, &person, seed);
        let awake = screen_stays_on();
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                let gone = this
                    .update(cx, |this, cx| {
                        match ev {
                            Event::Step { step, percent, .. } if step != "done" => this.step = (step, percent),
                            Event::Step { .. } => {}
                            Event::Finished(end) => this.finished = Some(end),
                        }
                        cx.notify();
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
            // (cat ends with its input, and the inhibitor with it.)
            if let Some(mut held) = awake {
                drop(held.stdin.take());
                let _ = crate::bounded::apart(move || held.wait()).await;
            }
        })
        .detach();
    }
}

/// An idle inhibitor until its input closes, so also if this program ends. (logind's: swayidle
/// follows it with the idlehint desktop/running.rs gives it.) With the screen off nothing is
/// drawn, and a long installation looks stopped.
fn screen_stays_on() -> Option<std::process::Child> {
    use std::process::Stdio;
    let mut c = std::process::Command::new("systemd-inhibit");
    c.args(["--what=idle", "--who=Install namiOS", "--why=namiOS is being installed", "--mode=block", "cat"]);
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

/// Named for tests/lib/place.sh.
fn at(b: gpui::Stateful<Div>, name: &'static str) -> gpui::Stateful<Div> {
    b.relative().child(crate::look::placed(name))
}

/// The share's range in whole MB: install-to gets `--size …M`, rounded up, and refuses less than
/// it needs or more than the most.
fn share_range(need: u64, most: u64) -> (u64, u64) {
    const MB: u64 = 1_000_000;
    let top = most / MB * MB;
    (need.div_ceil(MB).saturating_mul(MB).min(top), top)
}

/// A failure in one plain sentence, and what became of Windows (next to it only); `step` is
/// where it stopped. install-to's own words go under Show Details.
fn failure(raw: &str, step: &str, beside: bool) -> (&'static str, Option<&'static str>) {
    let has = |w: &str| raw.to_lowercase().contains(&w.to_lowercase());
    let what = if has("dismissed") || has("not authorized") {
        "Installing was cancelled."
    } else if has("bitlocker") {
        "Windows' disk is encrypted with BitLocker, so namiOS can't make room next to it."
    } else if has("hibernated") || has("fast startup") || has("disk check") || has("can't be changed safely") {
        "Windows didn't shut down fully. Start Windows, then hold Shift while you choose Shut Down."
    } else if has("efi partition") && has("full") {
        "Windows' startup partition is full."
    } else if has("not enough room") || has("doesn't fit") || has("too small") {
        "There isn't enough space on this disk."
    } else if has("in use") {
        "The disk is in use."
    } else if has("copying") || has("input/output error") || has("i/o error") {
        "Copying namiOS to the disk failed. The disk or the drive namiOS started from may be faulty."
    } else {
        "Something went wrong while installing."
    };
    let windows = beside.then(|| {
        if has("nothing was changed") || step.is_empty() {
            "Windows and its files weren't changed."
        } else if step == "partition" {
            "Windows' files weren't changed, but its part of the disk may have been made smaller."
        } else {
            "Windows' files weren't changed. Its part of the disk was made smaller."
        }
    });
    (what, windows)
}

/// The firmware's SecureBoot variable: 4 bytes of attributes, then 1 when it's on.
fn secure_boot_on() -> bool {
    std::fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c").is_ok_and(|b| b.get(4) == Some(&1))
}

fn room(d: &InstallDisk) -> Option<Room> {
    d.next_to_windows.clone().filter(|r| r.problem.is_none() && r.most > 0)
}

impl InstallNamios {
    fn tile(&self, id: &'static str, icon: &'static str, title: &str, about: String, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .p(px(24.))
            .rounded(crate::look::round(crate::look::shape::MODULE))
            .border_1()
            .border_color(rgb(color::line()))
            .bg(rgb(color::panel()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(color::soft())))
            .press_row()
            .stop(cx)
            .relative()
            .child(crate::look::placed(id))
            .child(div().size(px(64.)).rounded(crate::look::round(16.)).bg(rgb(color::soft())).flex().items_center().justify_center().child(crate::icons::glyph(icon, 30., color::text())))
            .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
            .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).text_center().child(about))
    }

    fn ask_page(&self, cx: &mut Context<Self>) -> Div {
        let install_about = match &self.drop_in {
            Some(d) if !d.what.is_empty() && !d.from.is_empty() => format!("Install the computer from {} on {}.", d.what, d.from),
            Some(d) if !d.what.is_empty() => format!("Install the computer from {}.", d.what),
            _ => "Put namiOS on this computer's disk. It takes about 10 minutes.".to_string(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .flex_1()
            .justify_center()
            .child(div().flex().flex_col().items_center().gap(px(6.)).child(div().type_size(text::DIALOG).font_weight(FontWeight::SEMIBOLD).child("Welcome to namiOS")).child(muted("Try namiOS first, or install it on this computer.")))
            .child(
                div()
                    .flex()
                    .gap(px(16.))
                    .child(self.tile("install-try", "computer", "Try namiOS", "Use namiOS without changing this computer. Nothing you do is kept after you shut down.".into(), cx).on_click(cx.listener(|_, _, window, _| window.remove_window())))
                    .child(self.tile("install-go", "disk", "Install namiOS", install_about, cx).on_click(cx.listener(|this, _, window, cx| this.go(Page::Where, window, cx)))),
            )
            .child(div().flex().justify_center().child(muted("You can install namiOS later from the Dock.")))
    }

    /// Windows' part and namiOS's, with a handle between.
    fn split(&self, d: &InstallDisk, r: &Room, cx: &mut Context<Self>) -> AnyElement {
        let (least, most) = share_range(self.needs(), r.most);
        let total = d.bytes.max(1);
        let ours = self.share.clamp(least, most);
        let part = (ours as f32 / total as f32).clamp(0.08, 0.92);
        let me = cx.entity();
        let set = move |this: &mut InstallNamios, bounds: gpui::Bounds<gpui::Pixels>, x: gpui::Pixels| {
            let along = (f32::from(x - bounds.left()) / f32::from(bounds.size.width)).clamp(0., 1.);
            this.share = (((1. - along) as f64 * total as f64) as u64).clamp(least, most);
        };
        let bar = div()
            .id("split")
            .touch_drags()
            .relative()
            .child(crate::look::placed("install-split"))
            .h(px(56.))
            .w_full()
            .flex()
            .rounded(crate::look::round(crate::look::shape::CONTROL))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(color::line()))
            .role(gpui::Role::Slider)
            .aria_label("Space for namiOS")
            .aria_value(gb(ours))
            .stop(cx)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                let by = 5_000_000_000i64;
                let to = match e.keystroke.key.as_str() {
                    "left" | "down" => this.share as i64 + by,
                    "right" | "up" => this.share as i64 - by,
                    _ => return,
                };
                this.share = (to.max(0) as u64).clamp(least, most);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(div().h_full().flex_1().bg(rgb(color::soft())).px(px(12.)).flex().flex_col().justify_center().child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child("Windows")).child(muted(gb(total.saturating_sub(ours)))))
            .child(div().h_full().w(gpui::relative(part)).bg(rgb(color::fill())).text_color(rgb(color::on_text())).px(px(12.)).flex().flex_col().justify_center().child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child("namiOS")).child(div().text_size(px(text::CALLOUT)).child(gb(ours))))
            .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let down = me.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && bounds.contains(&e.position) {
                        down.update(cx, |this, cx| {
                            this.sliding = true;
                            set(this, bounds, e.position.x);
                            cx.notify();
                        });
                    }
                });
                let moving = me.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && e.dragging() && moving.read(cx).sliding {
                        moving.update(cx, |this, cx| {
                            set(this, bounds, e.position.x);
                            cx.notify();
                        });
                    }
                });
                let up = me.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && up.read(cx).sliding {
                        up.update(cx, |this, _| this.sliding = false);
                    }
                });
            }).absolute().size_full());
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pl(px(28.))
            .child(bar)
            .child(muted(format!("Drag to choose how much space namiOS gets: from {} to {}. Windows keeps the rest. Your files in Windows don't change.", gb(least), gb(most))))
            .into_any_element()
    }

    fn where_page(&self, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap(px(12.)).flex_1().min_h(px(0.));
        let list = match &self.disks {
            None => return body.child(muted("Looking at this computer's disks…")),
            Some(Err(e)) => {
                return body.child(problem(format!("Couldn't look at this computer's disks. {e}"))).child(div().flex().child(button("disks-again", "Try Again", false, true).stop(cx).on_click(cx.listener(|this, _, _, cx| this.look_at_disks(cx)))));
            }
            Some(Ok(l)) => l.clone(),
        };
        if list.disks.is_empty() {
            return body.child(muted("There's no disk to install namiOS on. The drive namiOS started from can't be used."));
        }
        let picked = self.picked_disk();
        if self.confirming {
            if let Some(d) = &picked {
                let windows = if d.windows == "none" { "" } else { " Windows and its files are erased too." };
                // Erase confirmation sheet, naming the disk.
                let sheet = div()
                    .w(px(440.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(22.))
                    .rounded(crate::look::round(crate::look::shape::MODULE))
                    .border_1()
                    .border_color(rgb(color::line()))
                    .bg(rgb(color::panel()))
                    .shadow(crate::look::module_edge())
                    .child(crate::icons::glyph("disk", 28., color::text()))
                    .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(format!("Erase “{}”?", if d.model.is_empty() { &d.device } else { &d.model })))
                    .child(muted(format!("Everything on this disk ({}, {}) will be permanently erased. namiOS is installed on it.{windows}", d.device, gb(d.bytes))))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(button("cancel-erase", "Cancel", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| {
                                this.confirming = false;
                                window.focus(&this.focus, cx);
                                cx.notify();
                            })))
                            .child(at(destructive_button("install-erase", "Erase"), "install-erase").stop(cx).on_click(cx.listener(|this, _, window, cx| this.go(Page::You, window, cx)))),
                    );
                return body.items_center().justify_center().child(sheet);
            }
        }
        if list.disks.len() > 1 {
            for (i, d) in list.disks.iter().enumerate() {
                let can = d.fits || room(d).is_some();
                let about = match d.windows.as_str() {
                    "windows" | "old" => format!("{} · {} · Windows is on it", d.device, gb(d.bytes)),
                    _ if !d.fits => format!("{} · {} · Too small: namiOS needs {}", d.device, gb(d.bytes), gb(list.needs)),
                    _ => format!("{} · {}", d.device, gb(d.bytes)),
                };
                let title = if d.model.is_empty() { "Disk".to_string() } else { d.model.clone() };
                let disk = d.clone();
                let card = choice(("disk", i), title, about, self.picked.as_ref() == Some(&d.device));
                body = body.child(if can { card.stop(cx).on_click(cx.listener(move |this, _, _, cx| { this.pick(disk.clone()); cx.notify(); })) } else { card.opacity(0.5) });
            }
        }
        let Some(d) = picked else { return body.child(self.where_footer(false, cx)) };
        let windows_room = d.next_to_windows.clone();
        if d.windows == "windows" {
            let usable = room(&d);
            let beside_about = match (&usable, &windows_room) {
                (Some(_), _) => "Keep Windows. Each time the computer starts, choose namiOS or Windows.".to_string(),
                (None, Some(Room { problem: Some(p), .. })) => p.clone(),
                _ => "There's no room next to Windows on this disk.".to_string(),
            };
            let beside = at(choice("next-to-windows", "Next to Windows", beside_about, self.beside()), "install-beside");
            body = body.child(if usable.is_some() { beside.stop(cx).on_click(cx.listener(|this, _, _, cx| { this.keep_windows = true; cx.notify(); })) } else { beside.opacity(0.6) });
            if let (Some(r), true) = (usable, self.beside()) {
                body = body.child(self.split(&d, &r, cx));
            }
            let erase = at(choice("erase-disk", "Erase This Disk", format!("Erase Windows and everything else on {}, and use all of it for namiOS.", gb(d.bytes)), !self.beside()), "install-whole");
            body = body.child(erase.stop(cx).on_click(cx.listener(|this, _, _, cx| { this.keep_windows = false; cx.notify(); })));
        } else if list.disks.len() == 1 {
            let title = if d.model.is_empty() { "Disk".to_string() } else { d.model.clone() };
            body = body.child(choice("only-disk", title, format!("{} · {}", d.device, gb(d.bytes)), true));
            if !d.fits {
                body = body.child(problem(format!("This disk is too small: namiOS needs {}.", gb(list.needs))));
            }
        }
        // Windows the older way (MBR): only erasing works, and the person is told why.
        if d.windows == "old" {
            body = body.child(problem("Windows is on this disk, set up the older way (MBR). namiOS can be installed next to Windows only on newer (GPT) disks, so installing here erases Windows."));
        }
        let ready = self.beside() || d.fits;
        body.child(div().flex_1()).child(self.where_footer(ready, cx))
    }

    fn where_footer(&self, ready: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(button("where-back", "Back", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| this.go(Page::Ask, window, cx))))
            .child(at(button("install-continue", "Continue", true, ready), "install-continue").when(ready, |b| b.stop(cx).on_click(cx.listener(|this, _, window, cx| this.where_done(window, cx)))))
    }

    fn line(&self, id: &'static str, what: &str, value: String, change: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(color::line()))
            .child(div().w(px(110.)).flex_none().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(what.to_string()))
            .child(div().flex_1().min_w_0().text_size(px(text::BODY)).child(value))
            .child(at(button(id, "Change", false, true), id).stop(cx).on_click(cx.listener(move |this, _, window, cx| change(this, window, cx))))
    }

    /// On unless turned off or a zone is picked.
    fn zone_auto_line(&self, cx: &mut Context<Self>) -> Div {
        let on = self.zone_auto;
        let what = "Set time zone automatically";
        let toggle = crate::ui::said_switch(crate::ui::switch("install-zone-auto".into(), on), what, on)
            .relative()
            .child(crate::look::placed("install-zone-auto"))
            .stop(cx)
            .on_click(cx.listener(|this, _, _, cx| {
                this.zone_auto = !this.zone_auto;
                cx.notify();
            }));
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(color::line()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().text_size(px(text::BODY)).child(what)).child(muted("Looked up from the computer's internet address.")))
            .child(toggle)
    }

    fn named(&self, pick: Pick, value: &str) -> String {
        let i = pick as usize;
        self.choices.as_ref().and_then(|c| c[i].iter().find(|(id, _)| id == value).map(|(_, n)| n.clone())).unwrap_or_else(|| if pick == Pick::Language { language_name(value) } else { value.replace('_', " ") })
    }

    fn you_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if let Some(pick) = self.changing {
            return self.picker(pick, window, cx);
        }
        let label = |t: &str| div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(t.to_string());
        let row = |a: Div, b: Div| div().flex().gap(px(12.)).child(a.flex_1().min_w_0()).child(b.flex_1().min_w_0());
        let field = |l: &str, f: &Entity<TextInput>, name: &'static str| div().flex().flex_col().gap(px(4.)).child(label(l)).child(div().relative().child(f.clone()).child(crate::look::placed(name)));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .flex_1()
            .min_h(px(0.))
            .child(row(field("Full Name", &self.name, "install-name"), field("Account Name", &self.login, "install-login")))
            .child(row(field("Password", &self.password, "install-password"), field("Verify", &self.again, "install-again")))
            .child(div().h(px(4.)))
            .child(self.line("install-change-language", "Language", self.named(Pick::Language, &self.language), |this, w, cx| this.open_picker(Pick::Language, w, cx), cx))
            .child(self.line("install-change-keyboard", "Keyboard", self.named(Pick::Keyboard, &self.keyboard), |this, w, cx| this.open_picker(Pick::Keyboard, w, cx), cx))
            .child(self.line("install-change-zone", "Time Zone", self.named(Pick::Zone, &self.zone), |this, w, cx| this.open_picker(Pick::Zone, w, cx), cx))
            .child(self.zone_auto_line(cx));
        if self.has_wifi {
            let said = self.wifi.clone().unwrap_or_else(|| "Not connected".into());
            body = body.child(self.line("install-change-wifi", "Wi-Fi", said, |_, _, _| {
                let _ = std::process::Command::new("nami-gui").args(["--page", "network"]).spawn();
            }, cx));
        }
        if let Some(d) = self.drop_in.as_ref().filter(|d| !d.what.is_empty()) {
            let from = if d.from.is_empty() { String::new() } else { format!(" on {}", d.from) };
            body = body.child(muted(format!("namiOS installs the computer from {}{from}. Its apps that aren't on this drive are downloaded once the computer is connected to the internet.", d.what)));
        }
        if !self.problem.is_empty() {
            body = body.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child(self.problem.clone()));
        }
        let what = match self.picked_disk() {
            Some(d) if self.beside() => format!("namiOS gets {} next to Windows on {}.", gb(self.share), if d.model.is_empty() { d.device } else { d.model }),
            Some(d) => format!("Everything on {} will be erased.", if d.model.is_empty() { d.device } else { d.model }),
            None => String::new(),
        };
        body.child(div().flex_1()).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().child(muted(what)))
                .child(button("you-back", "Back", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| this.go(Page::Where, window, cx))))
                .child(at(button("install-you-continue", "Continue", true, true), "install-you-continue").stop(cx).on_click(cx.listener(|this, _, window, cx| this.you_done(window, cx)))),
        )
    }

    fn encrypt_page(&self, cx: &mut Context<Self>) -> Div {
        let label = |t: &str| div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(t.to_string());
        let field = |l: &str, f: &Entity<TextInput>, name: &'static str| div().flex().flex_col().gap(px(4.)).flex_1().min_w_0().child(label(l)).child(div().relative().child(f.clone()).child(crate::look::placed(name)));
        let beside = self.beside();
        let what = if beside { "Encrypt namiOS's part of the disk" } else { "Encrypt the disk" };
        let on = self.encrypt;
        let toggle = crate::ui::said_switch(crate::ui::switch("install-encrypt".into(), on), what, on)
            .relative()
            .child(crate::look::placed("install-encrypt"))
            .stop(cx)
            .on_click(cx.listener(|this, _, window, cx| {
                this.encrypt = !this.encrypt;
                this.problem.clear();
                if this.encrypt {
                    let f = gpui::Focusable::focus_handle(this.disk_password.read(cx), cx);
                    window.focus(&f, cx);
                }
                cx.notify();
            }));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .flex_1()
            .min_h(px(0.))
            .child(muted(if beside {
                "Encryption keeps your files safe if the computer is lost or stolen. Windows' part of the disk doesn't change."
            } else {
                "Encryption keeps your files safe if the computer is lost or stolen."
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .p(px(14.))
                    .rounded(crate::look::round(crate::look::shape::CONTROL))
                    .bg(rgb(color::soft()))
                    .child(div().size(px(36.)).flex_none().rounded(crate::look::round(10.)).bg(rgb(color::panel())).flex().items_center().justify_center().child(crate::icons::glyph("lock", 18., color::text())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(what))
                            .child(muted("The computer asks for the disk password each time it starts.")),
                    )
                    .child(toggle),
            );
        if on {
            body = body
                .child(div().flex().gap(px(12.)).child(field("Disk Password", &self.disk_password, "install-disk-password")).child(field("Verify", &self.disk_again, "install-disk-again")))
                .child(muted("If you forget this password, your files can't be recovered. Keep it somewhere safe."));
        }
        if !self.problem.is_empty() {
            body = body.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child(self.problem.clone()));
        }
        let note = match self.picked_disk() {
            Some(d) if beside => format!("namiOS gets {} next to Windows on {}.", gb(self.share), if d.model.is_empty() { d.device } else { d.model }),
            Some(d) => format!("Everything on {} will be erased.", if d.model.is_empty() { d.device } else { d.model }),
            None => String::new(),
        };
        body.child(div().flex_1()).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().child(muted(note)))
                .child(button("encrypt-back", "Back", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| this.go(Page::You, window, cx))))
                .child(at(button("install-now", "Install", true, true), "install-now").stop(cx).on_click(cx.listener(|this, _, _, cx| this.install(cx)))),
        )
    }

    fn open_picker(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.changing = Some(pick);
        self.find.update(cx, |i, cx| i.set(cx, ""));
        let focus = gpui::Focusable::focus_handle(self.find.read(cx), cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn picker(&self, pick: Pick, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, now) = match pick {
            Pick::Language => ("Language", &self.language),
            Pick::Keyboard => ("Keyboard", &self.keyboard),
            Pick::Zone => ("Time Zone", &self.zone),
        };
        let typed = self.find.read(cx).content.to_lowercase();
        let all = self.choices.as_ref().map(|c| c[pick as usize].clone()).unwrap_or_default();
        let shown: Vec<(String, String)> = all.into_iter().filter(|(id, name)| typed.is_empty() || name.to_lowercase().contains(&typed) || id.to_lowercase().contains(&typed)).take(200).collect();
        let mut list = div().id("picker-list").flex().flex_col().flex_1().min_h(px(0.)).overflow_y_scroll().rounded(crate::look::round(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::line()));
        if self.choices.is_none() {
            list = list.child(div().p(px(12.)).child(muted("Loading…")));
        }
        for (i, (id, name)) in shown.into_iter().enumerate() {
            let on = &id == now;
            list = list.child(
                div()
                    .id(("pick", i))
                    .px(px(12.))
                    .py(px(8.))
                    .flex()
                    .gap(px(8.))
                    .text_size(px(text::BODY))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(color::soft())))
                    .when(on, |d| d.bg(rgb(color::soft())).font_weight(FontWeight::MEDIUM))
                    .child(div().flex_1().child(name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        match pick {
                            Pick::Language => this.language = id.clone(),
                            Pick::Keyboard => this.keyboard = id.clone(),
                            Pick::Zone => {
                                this.zone = id.clone();
                                this.zone_auto = false;
                            }
                        }
                        this.changing = None;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .flex_1()
            .min_h(px(0.))
            .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(self.find.clone())
            .child(list)
            .child(div().flex().justify_end().child(button("picker-done", "Cancel", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| {
                this.changing = None;
                window.focus(&this.focus, cx);
                cx.notify();
            }))))
    }

    fn install_page(&self, cx: &mut Context<Self>) -> Div {
        let (step, percent) = &self.step;
        let mut body = div().flex().flex_col().gap(px(14.)).flex_1();
        match &self.finished {
            Some(Ok(())) => {
                let line = if self.beside() {
                    "Restart the computer, and remove the drive namiOS started from. Each time the computer starts, choose namiOS or Windows; namiOS starts by itself after a few seconds."
                } else {
                    "Restart the computer, and remove the drive namiOS started from. Then log in with your password."
                };
                body = body
                    .child(crate::motion::bar("installing", Some(1.), 8., color::accent_fill()))
                    .child(muted(line))
                    .when(self.secure_boot, |b| b.child(muted("If Secure Boot is on, a blue screen appears once to enroll namiOS's key. Choose Enroll key from disk, then nami-key.cer, Continue and Yes.")))
                    .child(div().flex_1())
                    .child(div().flex().justify_end().child(at(button("install-restart", "Restart", true, true), "install-restart").stop(cx).on_click(|_, _, _| {
                        let _ = std::process::Command::new("systemctl").arg("reboot").spawn();
                    })));
            }
            Some(Err(why)) => {
                let beside = self.beside();
                let (what, windows) = failure(why, &step, beside);
                let after = if beside { "You can try again, or keep trying namiOS." } else { "The disk may be partly written. You can try again, or keep trying namiOS." };
                let shown = self.details;
                body = body
                    .child(problem(what))
                    .children(windows.map(muted))
                    .child(muted(after))
                    .when(shown, |b| b.child(div().id("install-details").max_h(px(140.)).overflow_y_scroll().text_size(px(text::META)).text_color(rgb(color::muted())).font_family("Geist Mono").child(why.clone())))
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(button("install-details-toggle", if shown { "Hide Details" } else { "Show Details" }, false, true).stop(cx).on_click(cx.listener(|this, _, _, cx| {
                                this.details = !this.details;
                                cx.notify();
                            })))
                            .child(button("install-back", "Back", false, true).stop(cx).on_click(cx.listener(|this, _, window, cx| {
                                this.finished = None;
                                this.details = false;
                                this.disks = None;
                                this.go(Page::Where, window, cx);
                            }))),
                    );
            }
            None => {
                let (what, part) = match step.as_str() {
                    "partition" if self.beside() => ("Making room next to Windows…", None),
                    "partition" => ("Preparing the disk…", None),
                    "copy" => ("Copying namiOS to the disk…", percent.map(|p| p as f32 / 100.)),
                    _ => ("Installing…", None),
                };
                let left = match part.filter(|p| *p > 0.03) {
                    Some(p) => {
                        let s = self.since.elapsed().as_secs_f32() / p * (1. - p);
                        if s > 90. { format!("About {} minutes left.", (s / 60.).round()) } else { "Less than two minutes left.".into() }
                    }
                    None => "This takes a few minutes.".into(),
                };
                body = body
                    .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(what))
                    .child(crate::motion::bar("installing", part, 8., color::accent_fill()))
                    .child(muted(left))
                    .child(muted("Keep the computer on, and the drive namiOS started from plugged in, until it's finished."));
            }
        }
        body
    }
}

impl gpui::Focusable for InstallNamios {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for InstallNamios {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, line) = match self.page {
            Page::Ask => ("", ""),
            Page::Where => ("Where do you want to install namiOS?", "Step 1 of 4"),
            Page::You => ("Create your account", "Step 2 of 4"),
            Page::Encrypt => ("Encrypt the disk?", "Step 3 of 4"),
            // Once it ends, the heading says how it went.
            Page::Install => match &self.finished {
                Some(Ok(())) => ("namiOS is installed", ""),
                Some(Err(_)) => ("namiOS couldn't be installed", ""),
                None => ("Installing namiOS", "Step 4 of 4"),
            },
        };
        let body = match self.page {
            Page::Ask => self.ask_page(cx),
            Page::Where => self.where_page(cx),
            Page::You => self.you_page(window, cx),
            Page::Encrypt => self.encrypt_page(cx),
            Page::Install => self.install_page(cx),
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_action(|_: &crate::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::FocusPrev, window, cx| window.focus_prev(cx))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let plain = !e.keystroke.modifiers.modified();
                match e.keystroke.key.as_str() {
                    "escape" => this.back(window, cx),
                    // Enter is Continue; never Erase or Install, which ask for a click.
                    "enter" if plain && !this.confirming && this.changing.is_none() => match this.page {
                        Page::Where if this.beside() || this.picked_disk().is_some_and(|d| d.fits) => this.where_done(window, cx),
                        Page::You => this.you_done(window, cx),
                        _ => {}
                    },
                    _ => {}
                }
            }))
            .bg(rgb(color::panel()))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .when(self.page != Page::Ask, |d| {
                d.child(div().flex().items_center().gap(px(12.)).child(crate::icons::glyph("mark", 28., color::text())).child(div().flex().flex_col().child(div().type_size(text::DIALOG).font_weight(FontWeight::SEMIBOLD).child(title)).child(muted(line))))
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{failure, session_look, share_range, timezone_said};

    #[test]
    fn a_failed_install_says_what_went_wrong_plainly() {
        let (what, windows) = failure("Error: C: (/dev/nvme0n1p3) is encrypted with BitLocker, so nami can't make room on it. Nothing was changed.", "partition", true);
        assert!(what.contains("BitLocker"));
        assert_eq!(windows, Some("Windows and its files weren't changed."));
        let (what, windows) = failure("rsync: write failed: Input/output error (5)\ncopying failed", "copy", true);
        assert!(what.starts_with("Copying namiOS"));
        assert_eq!(windows, Some("Windows' files weren't changed. Its part of the disk was made smaller."));
        assert_eq!(failure("Error: Request dismissed", "partition", false), ("Installing was cancelled.", None));
        assert_eq!(failure("odd", "copy", false).0, "Something went wrong while installing.");
    }

    #[test]
    fn the_share_is_whole_megabytes_install_to_takes() {
        // install-to needs 29_123_456_789 bytes: the least sent is 29_124M, never 29_123M.
        assert_eq!(share_range(29_123_456_789, 80_000_999_999), (29_124_000_000, 80_000_000_000));
        assert_eq!(share_range(5_000_000, 9_000_000), (5_000_000, 9_000_000));
        // Within a MB of the most: never above it.
        assert_eq!(share_range(9_999_999, 9_999_999), (9_000_000, 9_000_000));
    }

    #[test]
    fn the_time_zone_is_found_by_itself_unless_one_is_picked() {
        let mut person = serde_json::json!({ "login": "ada" });
        timezone_said(&mut person, true, "Europe/Copenhagen");
        assert_eq!(person, serde_json::json!({ "login": "ada", "timezone": "auto", "timezone-now": "Europe/Copenhagen" }));
        let mut person = serde_json::json!({ "login": "ada" });
        timezone_said(&mut person, false, "America/New_York");
        assert_eq!(person, serde_json::json!({ "login": "ada", "timezone": "America/New_York" }));
    }

    #[test]
    fn the_sessions_look_goes_with_them() {
        let file: serde_yaml::Value = serde_yaml::from_str("namios:\n  appearance:\n    look: dark\n    accent: teal\n    glass: medium\n    wallpaper: /etc/backgrounds/saturn.jpg\n  keyboard:\n    keys: mac\n  dock:\n    on: true\n").unwrap();
        assert_eq!(session_look(&file, "floating"), serde_json::json!({"appearance": "dark", "accent": "teal", "glass": "medium", "keys": "mac", "wallpaper": "/etc/backgrounds/saturn.jpg", "dock": true, "windows": "floating"}));
        // Values it won't take: a personal picture (not on the new computer), an unknown word.
        let theirs: serde_yaml::Value = serde_yaml::from_str("namios:\n  appearance:\n    look: sepia\n    wallpaper: /home/namios/Pictures/me.jpg\n").unwrap();
        assert_eq!(session_look(&theirs, "sideways"), serde_json::json!({}));
    }
}
