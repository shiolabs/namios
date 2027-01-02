//! The login screen: clock, user and password field (or a user list), power buttons, corner
//! status. Every display shows the clock; only the primary one takes input. With no users it
//! runs first-start setup.

use crate::look::Type as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use crate::look::Press;
use gpui::{App, Context, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent, Window, div, rgb};

use super::face::{self, BootMark, Status, Tone};
use super::greetd::{Greetd, Refused};
use super::setup::Setup;
use super::{About, Copied, Person};
use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Stop, px, text};

const REMEMBERS: &str = "/var/lib/namios-greeter";

/// The live ISO's passwordless user; logging out logs straight back in.
const LIVE_LOGIN: &str = "namios";

fn live() -> bool {
    std::fs::read_to_string("/proc/cmdline").is_ok_and(|c| c.split_whitespace().any(|a| a.starts_with("tray.live=")))
}

fn back_to_trying() -> Result<(), Refused> {
    let mut greetd = Greetd::connect()?;
    greetd.log_in(LIVE_LOGIN, "")?;
    greetd.start(&["/run/current-system/sw/bin/niri-session".into()], &["XDG_SESSION_TYPE=wayland".into()])
}

pub fn run() {
    if live() {
        match back_to_trying() {
            Ok(()) => return,
            Err(e) => eprintln!("namiOS's session from its ISO didn't start again: {e:?}"),
        }
    }
    super::application(|cx| {
        let greeter = cx.new(Greeter::new);
        let reading = greeter.clone();
        cx.spawn(async move |cx| {
            let about = crate::bounded::apart(|| {
                crate::bounded::text("systemctl", &["start", "--no-ask-password", "namios-greeter-walls.service"], Duration::from_secs(10));
                super::about_read(crate::bounded::output(std::process::Command::new("sh").arg("/etc/namios/greeter/about.sh"), Duration::from_secs(20)))
            })
            .await
            .flatten();
            let _ = reading.update(cx, |g, cx| g.known(about, cx));
        })
        .detach();
        // Battery and network every 30 s, layouts and wallpaper copies every 5 s.
        let watching = greeter.clone();
        cx.spawn(async move |cx| {
            let mut n = 0u32;
            loop {
                let all = n % 30 == 0;
                let walls = n % 5 == 0;
                if !walls {
                    n += 1;
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    continue;
                }
                let was = watching.update(cx, |g, _| g.status.clone());
                let (status, copied) = crate::bounded::apart(move || {
                    let status = if all {
                        Status::now()
                    } else {
                        let mut s = was;
                        s.read_layouts();
                        s
                    };
                    (status, walls.then(super::copied))
                })
                .await
                .unwrap_or_default();
                let _ = watching.update(cx, |g, cx| {
                    if g.status != status {
                        g.status = status;
                        cx.notify();
                    }
                    if let Some(copied) = copied.filter(|c| *c != g.copied) {
                        g.copied = copied;
                        cx.notify();
                    }
                });
                n += 1;
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            let mut open: Vec<gpui::DisplayId> = Vec::new();
            loop {
                let _ = cx.update(|cx| {
                    let displays = cx.displays();
                    let first = cx.primary_display().or_else(|| displays.first().cloned());
                    for display in displays {
                        if open.contains(&display.id()) {
                            continue;
                        }
                        let asks = first.as_ref().is_some_and(|f| f.id() == display.id());
                        let g = greeter.clone();
                        let options = super::over_screen("nami-greeter", display.as_ref(), asks);
                        if cx.open_window(options, |window, cx| cx.new(|cx| Screen::new(g, asks, window, cx))).is_ok() {
                            open.push(display.id());
                        }
                    }
                });
                // Poll fast until the first window opens.
                let wait = if open.is_empty() { 20 } else { 1000 };
                cx.background_executor().timer(Duration::from_millis(wait)).await;
            }
        })
        .detach();
    });
}

/// A password that expired, and the new one once it's been typed.
struct Renewal {
    login: String,
    old: String,
    new: Option<String>,
}

/// `nami new-password`, as root through nami's daemon. Err: why not, in words.
fn renew(login: &str, old: &str, new: &str) -> Result<(), String> {
    let said = serde_json::json!({ "login": login, "password": old, "new": new });
    let out = crate::bounded::told(std::process::Command::new("/nami/bin/nami").arg("new-password"), &format!("{said}\n"), Duration::from_secs(60)).ok_or("Couldn't change the password. Try again.")?;
    if out.status.success() {
        return Ok(());
    }
    let no = String::from_utf8_lossy(&out.stderr);
    eprintln!("nami-greeter: the password wasn't changed: {}", no.trim());
    // ("error: You must choose a longer password": PAM's own words.)
    let why = no.lines().find_map(|l| l.split_once("You must ").map(|(_, rest)| format!("You must {}.", rest.trim().trim_end_matches('.'))));
    Err(why.unwrap_or_else(|| "That password can't be used. Choose another.".into()))
}

pub struct Greeter {
    pub about: Option<About>,
    /// None shows the user list.
    person: Option<usize>,
    at: usize,
    session: usize,
    busy: bool,
    /// `Some(None)` is a wrong password, `Some(Some(msg))` another error.
    failed: Option<Option<String>>,
    tries: u32,
    shook: Option<Instant>,
    /// The password expired: the field asks for a new one, twice.
    renewal: Option<Renewal>,
    pub status: Status,
    copied: HashMap<String, Copied>,
    pub password: Entity<TextInput>,
    pub list: FocusHandle,
    pub setup: Option<Entity<Setup>>,
    /// Used when the user list couldn't be read.
    name: Option<Entity<TextInput>>,
    changed: Instant,
    known_at: Option<Instant>,
    /// Fades back to the boot screen the session starts from (niri's hold-at-start).
    leaving: Option<Instant>,
}

const EXPIRED: &str = "Your password has expired. Choose a new one.";

const LEAVING: Duration = Duration::from_millis(250);

impl Greeter {
    fn new(cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| {
            let mut input = TextInput::new(cx, "", "", true);
            input.pill = true;
            input
        });
        cx.observe(&password, |g, _, cx| {
            if g.failed.is_some() && !g.password.read(cx).content.is_empty() {
                g.failed = None;
            }
            cx.notify();
        })
        .detach();
        Greeter { about: None, person: None, at: 0, session: 0, busy: false, failed: None, tries: 0, shook: None, renewal: None, status: Status::default(), copied: HashMap::new(), password, list: cx.focus_handle(), setup: None, name: None, changed: Instant::now(), known_at: None, leaving: None }
    }

    /// `about` is None when about.sh didn't finish successfully.
    fn known(&mut self, about: Option<About>, cx: &mut Context<Self>) {
        // A slow or failed read shows name and password fields, never setup.
        let first_start = super::first_start(about.as_ref());
        let read = about.is_some();
        let about = about.unwrap_or_default();
        self.session = about.desktops.iter().position(|d| d.id == about.first).unwrap_or(0);
        let last = about.people.iter().position(|p| p.login == about.last);
        self.person = if about.people.len() == 1 { Some(0) } else { last };
        self.at = last.unwrap_or(0);
        if first_start {
            let host = about.host.clone();
            let me = cx.entity();
            self.setup = Some(cx.new(|cx| Setup::new(host, me, cx)));
        } else if !read {
            let name = cx.new(|cx| {
                let mut input = TextInput::new(cx, "", "", false);
                input.pill = true;
                input
            });
            cx.observe(&name, |_, _, cx| cx.notify()).detach();
            self.name = Some(name);
        }
        self.about = Some(about);
        if let Some(p) = self.person {
            self.pick_session(p);
        }
        self.known_at = Some(Instant::now());
        self.changed = Instant::now();
        cx.notify();
    }

    pub fn first_person(&mut self, person: Person, cx: &mut Context<Self>) {
        if let Some(about) = self.about.as_mut() {
            about.people = vec![person];
        }
        self.person = Some(0);
        cx.notify();
    }

    pub fn who(&self) -> Option<&Person> {
        self.person.and_then(|p| self.about.as_ref()?.people.get(p))
    }

    fn people(&self) -> &[Person] {
        self.about.as_ref().map(|a| a.people.as_slice()).unwrap_or(&[])
    }

    fn look(&self) -> (Tone, bool) {
        let Some(who) = self.who() else { return (Tone::default(), false) };
        match self.copied.get(&who.login) {
            Some(c) => (Tone { light: c.light }, c.still),
            None => (Tone { light: who.light }, who.still),
        }
    }

    fn design(&self) -> Option<&str> {
        self.copied.get(&self.who()?.login)?.design.as_deref()
    }

    fn wall(&self) -> (PathBuf, u64) {
        let (tone, _) = self.look();
        let own = self.who().and_then(|who| match self.copied.get(&who.login) {
            Some(c) => Some((Path::new(super::WALLS).join(format!("{}.png", who.login)), c.at)),
            None => who.wall.clone().map(|w| (w, 0)),
        });
        own.unwrap_or_else(|| (PathBuf::from(crate::wall::shown_for(crate::wall::default(), !tone.light)), 0))
    }

    fn pick_session(&mut self, person: usize) {
        let Some(about) = &self.about else { return };
        if let Some(at) = about.people.get(person).and_then(|p| about.desktops.iter().position(|d| d.id == p.desktop)) {
            self.session = at;
        }
    }

    fn pick(&mut self, person: usize, window: &mut Window, cx: &mut Context<Self>) {
        if person >= self.people().len() {
            return;
        }
        self.person = Some(person);
        self.at = person;
        self.failed = None;
        self.renewal = None;
        self.tries = 0;
        self.pick_session(person);
        self.password.update(cx, |i, cx| i.set(cx, ""));
        window.focus(&self.password.focus_handle(cx), cx);
        self.changed = Instant::now();
        cx.notify();
    }

    fn unpick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.people().len() < 2 || self.busy {
            return;
        }
        self.person = None;
        self.failed = None;
        self.renewal = None;
        self.password.update(cx, |i, cx| i.set(cx, ""));
        window.focus(&self.list, cx);
        self.changed = Instant::now();
        cx.notify();
    }

    pub fn log_in(&mut self, cx: &mut Context<Self>) {
        let typed = self.password.read(cx).content.to_string();
        if self.busy || typed.is_empty() {
            return;
        }
        let login = match &self.name {
            Some(name) => name.read(cx).content.trim().to_string(),
            None => match self.who() {
                Some(who) => who.login.clone(),
                None => return,
            },
        };
        if login.is_empty() {
            return;
        }
        let desktop = self.about.as_ref().and_then(|a| a.desktops.get(self.session).cloned());
        if self.renewal.is_some() {
            return self.new_password(typed, desktop, cx);
        }
        self.log_in_as(login, typed, desktop, cx);
    }

    /// The new password, then the same again; then it's theirs, and they're logged in with it.
    fn new_password(&mut self, typed: String, desktop: Option<super::Desktop>, cx: &mut Context<Self>) {
        let Some(r) = self.renewal.as_mut() else { return };
        self.password.update(cx, |i, cx| i.set(cx, ""));
        self.failed = None;
        let no = match r.new.take() {
            None if typed == r.old => Some("That's the password that expired. Choose another."),
            None => {
                r.new = Some(typed);
                return cx.notify();
            }
            Some(new) if new != typed => Some("The passwords don't match. Choose the new one again."),
            Some(_) => None,
        };
        if let Some(why) = no {
            self.failed = Some(Some(why.into()));
            return cx.notify();
        }
        self.busy = true;
        cx.notify();
        let (login, old) = (r.login.clone(), r.old.clone());
        cx.spawn(async move |this, cx| {
            let (who, new) = (login.clone(), typed.clone());
            let went = crate::bounded::apart(move || renew(&who, &old, &new)).await.unwrap_or_else(|| Err("Couldn't change the password. Try again.".into()));
            let _ = this.update(cx, |g, cx| match went {
                Ok(()) => {
                    g.renewal = None;
                    g.log_in_as(login, typed, desktop, cx);
                }
                Err(why) => {
                    g.busy = false;
                    g.failed = Some(Some(why));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What the password field asks for.
    fn asks_for(&self) -> &'static str {
        match (&self.renewal, self.busy) {
            (_, true) => "Logging in…",
            (None, _) => "Password",
            (Some(Renewal { new: None, .. }), _) => "New password",
            (Some(_), _) => "New password again",
        }
    }

    pub fn log_in_as(&mut self, login: String, password: String, desktop: Option<super::Desktop>, cx: &mut Context<Self>) {
        self.busy = true;
        self.failed = None;
        cx.notify();
        let typed = (login.clone(), password.clone());
        cx.spawn(async move |this, cx| {
            let went = crate::bounded::apart(move || {
                let mut greetd = Greetd::connect()?;
                greetd.log_in(&login, &password)?;
                let _ = std::fs::write(Path::new(REMEMBERS).join("last"), &login);
                let _ = std::fs::write(Path::new(REMEMBERS).join(format!("{login}.session")), desktop.as_ref().map(|d| d.id.as_str()).unwrap_or(""));
                let exec = desktop.map(|d| d.exec).filter(|e| !e.trim().is_empty()).unwrap_or_else(|| "niri-session".into());
                greetd.start(&exec.split_whitespace().map(str::to_string).collect::<Vec<_>>(), &["XDG_SESSION_TYPE=wayland".into()])
            })
            .await
            .unwrap_or_else(|| Err(Refused::Broken("it stopped".into())));
            let _ = this.update(cx, |g, cx| match went {
                // Quitting lets greetd start the session.
                Ok(()) => {
                    super::say_state("nami-greeter", "face=in\n");
                    g.leaving = Some(Instant::now());
                    cx.notify();
                    let wait = if cx.reduce_motion() { Duration::ZERO } else { LEAVING };
                    cx.spawn(async move |_, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = cx.update(|cx| cx.quit());
                    })
                    .detach();
                }
                Err(Refused::Expired) => {
                    g.busy = false;
                    g.renewal = Some(Renewal { login: typed.0, old: typed.1, new: None });
                    g.password.update(cx, |i, cx| i.set(cx, ""));
                    cx.notify();
                }
                Err(why) => {
                    g.busy = false;
                    g.tries += 1;
                    g.failed = Some(match why {
                        Refused::Wrong | Refused::Expired => None,
                        Refused::Broken(why) => {
                            eprintln!("nami-greeter: couldn't log in: {why}");
                            Some("Couldn't log in. Try again, or restart the computer.".into())
                        }
                    });
                    if !g.look().1 {
                        g.shook = Some(Instant::now());
                    }
                    g.password.update(cx, |i, cx| i.set(cx, ""));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if self.setup.is_some() || self.about.is_none() {
            return;
        }
        let n = self.people().len();
        if let Some(name) = self.name.clone() {
            match key {
                "tab" => {
                    if event.keystroke.modifiers.shift { window.focus_prev(cx) } else { window.focus_next(cx) }
                }
                "enter" if name.focus_handle(cx).is_focused(window) => window.focus(&self.password.focus_handle(cx), cx),
                "enter" if self.password.focus_handle(cx).is_focused(window) => self.log_in(cx),
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match (key, self.person) {
            ("tab", _) => {
                if event.keystroke.modifiers.shift { window.focus_prev(cx) } else { window.focus_next(cx) }
            }
            ("left" | "up", None) if self.list.is_focused(window) => self.at = self.at.saturating_sub(1),
            ("right" | "down", None) if self.list.is_focused(window) => self.at = (self.at + 1).min(n.saturating_sub(1)),
            ("enter", None) if self.list.is_focused(window) => self.pick(self.at, window, cx),
            ("enter", Some(_)) if self.password.focus_handle(cx).is_focused(window) => self.log_in(cx),
            // Back to the password there is; the one after goes to the list.
            ("escape", Some(_)) if self.renewal.is_some() && !self.busy => {
                self.renewal = None;
                self.failed = None;
                self.password.update(cx, |i, cx| i.set(cx, ""));
            }
            ("escape", Some(_)) => self.unpick(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn state(&self, cx: &App) -> String {
        let face = if self.setup.is_some() {
            "setup"
        } else if self.about.is_none() {
            "starting"
        } else if self.name.is_some() {
            "name"
        } else if self.person.is_some() {
            "password"
        } else {
            "list"
        };
        let who = self.who().map(|p| p.login.as_str()).unwrap_or("");
        let at = self.people().get(self.at).map(|p| p.login.as_str()).unwrap_or("");
        let session = self.about.as_ref().and_then(|a| a.desktops.get(self.session)).map(|d| d.id.as_str()).unwrap_or("");
        let failed = match &self.failed {
            None => "no",
            Some(None) => "wrong",
            Some(Some(_)) => "broken",
        };
        let revealed = self.password.read(cx).revealed();
        format!("face={face}\nperson={who}\nat={at}\nsession={session}\nbusy={}\nfailed={failed}\ntries={}\nrevealed={revealed}\nasks={}\n", self.busy, self.tries, self.asks_for())
    }
}

pub struct Screen {
    greeter: Entity<Greeter>,
    /// Only the primary display takes input.
    asks: bool,
    boot: Option<BootMark>,
    wall: Option<(String, face::Wall)>,
    loading: Option<String>,
    shown_at: Option<Instant>,
    /// The one on now, by whose turn it is to log in.
    design: Option<Option<String>>,
    pad: crate::keyboard::Pad,
}

impl Screen {
    fn new(greeter: Entity<Greeter>, asks: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&greeter, |_, _, cx| cx.notify()).detach();
        let (size, scale) = (window.viewport_size(), window.scale_factor());
        let boot = BootMark::read((f32::from(size.width) * scale).round() as u32, (f32::from(size.height) * scale).round() as u32);
        // Checks every second so the clock is right right after resume.
        cx.spawn(async move |this, cx| {
            let mut minute = None;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let tm = crate::system::local_now();
                let now = Some((tm.tm_yday, tm.tm_hour, tm.tm_min));
                let ticked = std::mem::replace(&mut minute, now) != now;
                if this.update(cx, |_, cx| if ticked { cx.notify() }).is_err() {
                    return;
                }
            }
        })
        .detach();
        Screen { greeter, asks, boot, wall: None, loading: None, shown_at: None, design: None, pad: crate::keyboard::Pad::new(cx) }
    }

    fn want_wall(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (path, at) = self.greeter.read(cx).wall();
        let (size, scale) = (window.viewport_size(), window.scale_factor());
        let (w, h) = ((f32::from(size.width) * scale).round() as u32, (f32::from(size.height) * scale).round() as u32);
        let key = format!("{}@{at}@{w}x{h}", path.display());
        if self.wall.as_ref().is_some_and(|(k, _)| *k == key) || self.loading.as_deref() == Some(key.as_str()) {
            return;
        }
        self.loading = Some(key.clone());
        let making = cx.background_executor().spawn(async move {
            face::wall(&path, w, h).or_else(|| face::wall(Path::new(crate::wall::default()), w, h))
        });
        cx.spawn(async move |this, cx| {
            let made = making.await;
            let _ = this.update(cx, |this, cx| {
                if this.loading.as_deref() == Some(key.as_str()) {
                    this.loading = None;
                    if let Some(made) = made {
                        this.wall = Some((key, made));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.want_wall(window, cx);
        let g = self.greeter.read(cx);
        let (tone, still) = g.look();
        crate::look::color::DARK.store(!tone.light, std::sync::atomic::Ordering::Relaxed);
        if self.design.as_ref().is_none_or(|d| d.as_deref() != g.design()) {
            let design = g.design().map(String::from);
            crate::themes::apply(None, None, design.as_deref());
            crate::designs::apply(design.as_deref());
            self.design = Some(design);
        }
        let known = g.about.is_some();
        let ready = known && (self.wall.is_some() || g.known_at.is_some_and(|t| t.elapsed() > Duration::from_millis(1500)));
        if ready && self.shown_at.is_none() {
            self.shown_at = Some(Instant::now());
            // Release niri's hold on the boot logo; this fades in over it.
            crate::niri::act(serde_json::json!({ "RevealScreen": {} }));
        }
        let gone = g.leaving.map(|t| face::eased(t, LEAVING)).unwrap_or(0.);
        let came = self.shown_at.map(|t| face::eased(t, crate::motion::ms(300))).unwrap_or(0.) * (1. - gone);
        let mark = (0.92 * (1. - self.shown_at.map(|t| face::in_out(t, Duration::ZERO, crate::motion::ms(450))).unwrap_or(0.))).max(0.92 * gone);
        let changed = face::eased(g.changed, crate::motion::ms(crate::motion::ENTER));
        let shake = face::shaken(g.shook);
        if came < 1. || mark > 0. || changed < 1. || shake.is_some() || !ready || g.leaving.is_some() {
            window.request_animation_frame();
        }
        if self.asks {
            super::say_state("nami-greeter", &g.state(cx));
        }
        // The on-screen keyboard, with the rest above it.
        let pad = if self.asks { self.pad.high(window) } else { 0. };
        let height = f32::from(window.viewport_size().height) - f32::from(px(pad));
        let setup = g.setup.clone().filter(|_| self.asks);

        let mut root = div()
            .id("greeter")
            .size_full()
            .relative()
            .font_family(crate::look::font())
            .text_color(rgb(tone.text()))
            .bg(rgb(face::BOOT))
            .child(self.pad.heard())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.greeter.update(cx, |g, cx| g.key(e, window, cx))));

        if let Some(setup) = setup {
            root = root.child(div().absolute().top_0().left_0().right_0().bottom(px(pad)).opacity(came).child(setup));
        } else if known {
            let content = div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom(px(pad))
                .opacity(came)
                .child(div().absolute().top(px((height * 0.08).round())).left_0().right_0().flex().justify_center().child(face::clock(tone, "")))
                .child(face::corner(&g.status, tone, |_, _| {
                    crate::niri::next_layout();
                }))
                .when(self.asks, |d| d.child(self.middle(tone, still, changed, shake, height, window, cx)).child(power_row(tone, cx)));
            root = root.child(div().absolute().top_0().left_0().size_full().opacity(came).child(face::backdrop(self.wall.as_ref().map(|(_, w)| w), 1., tone, tone.dim()))).child(content);
        }
        root = root.when(pad > 0., |d| d.child(self.pad.drawn(came)));
        // When the compositor asks for the next frame, this one was shown.
        let painted = self.asks && came > 0. && !super::DRAWN.load(std::sync::atomic::Ordering::Relaxed);
        root.when_some(self.boot.as_ref().filter(|_| mark > 0.), |d, boot| d.child(boot.drawn(window.scale_factor(), mark)))
            .when(painted, |d| d.child(gpui::canvas(|_, _, _| (), |_, _, window, _| window.on_next_frame(|window, _| {
                if !super::DRAWN.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    window.refresh();
                }
            })).absolute().size_0()))
    }
}

impl Screen {
    #[allow(clippy::too_many_arguments)]
    fn middle(&self, tone: Tone, still: bool, changed: f32, shake: Option<f32>, height: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, picked, list, password, name) = {
            let g = self.greeter.read(cx);
            (g.busy, g.who().is_some(), g.list.clone(), g.password.focus_handle(cx), g.name.as_ref().map(|n| n.focus_handle(cx)))
        };
        if !busy && window.focused(cx).is_none() {
            window.focus(name.as_ref().unwrap_or(if picked { &password } else { &list }), cx);
        }
        let g = self.greeter.read(cx);
        let rise = if still { 0. } else { 6. * (1. - changed) };
        let place = |d: gpui::Div, from_bottom: f32| d.absolute().left_0().right_0().bottom(px((height * from_bottom).round() - rise)).flex().flex_col().items_center().opacity(changed);
        if let Some(name) = g.name.clone() {
            // User list unavailable.
            let caps = window.capslock().on;
            let said = match (&g.failed, caps) {
                (Some(Some(why)), _) => why.clone(),
                (Some(None), _) => "Incorrect name or password. Try again.".into(),
                (None, true) => "Caps Lock is on.".into(),
                (None, false) if g.renewal.is_some() => EXPIRED.into(),
                (None, false) => String::new(),
            };
            let to_password = g.password.focus_handle(cx);
            let named = face::password_pill(&name, name.focus_handle(cx).contains_focused(window, cx), false, g.busy, "Name", "Next", None, tone, move |window, cx| window.focus(&to_password, cx), cx);
            let me = self.greeter.clone();
            let pill = face::password_pill(&g.password, password.contains_focused(window, cx), caps, g.busy, g.asks_for(), "Log In", shake, tone, move |_, cx| me.update(cx, |g, cx| g.log_in(cx)), cx);
            return place(div(), 0.16).w_full().child(named).child(div().h(px(10.))).child(pill).child(div().h(px(12.))).child(face::under(&said, g.failed.is_some(), None, tone));
        }
        let Some(who) = g.who().cloned() else {
            let at = g.at;
            let people = g.people().to_vec();
            let row = div().track_focus(&g.list).flex().gap(px(28.)).children(people.into_iter().enumerate().map(|(n, p)| {
                let lit = n == at;
                div()
                    .id(("person", n))
                    .w(px(112.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .press()
                    .child(
                        div()
                            .size(px(92.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_2()
                            .border_color(if lit { tone.strong() } else { gpui::rgba(0) })
                            .child(face::avatar(&p.name, p.picture.as_deref(), 84., tone)),
                    )
                    .child(div().w_full().text_center().truncate().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(p.name.clone()))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.greeter.update(cx, |g, cx| {
                                g.at = n;
                                cx.notify();
                            });
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.greeter.update(cx, |g, cx| g.pick(n, window, cx))))
            }));
            return place(div(), 0.2).child(row);
        };

        let focused = password.contains_focused(window, cx);
        let caps = window.capslock().on;
        let said = match (&g.failed, caps) {
            (Some(Some(why)), _) => why.clone(),
            (Some(None), true) => "Incorrect password. Caps Lock is on.".into(),
            (Some(None), false) => "Incorrect password. Try again.".into(),
            (None, true) => "Caps Lock is on.".into(),
            (None, false) if g.renewal.is_some() => EXPIRED.into(),
            (None, false) => String::new(),
        };
        let hint = (g.tries >= 3 && !who.hint.is_empty()).then_some(who.hint.as_str());
        let me = self.greeter.clone();
        let pill = face::password_pill(&g.password, focused, caps, g.busy, g.asks_for(), "Log In", shake, tone, move |_, cx| me.update(cx, |g, cx| g.log_in(cx)), cx);
        let desktops = g.about.as_ref().map(|a| a.desktops.clone()).unwrap_or_default();
        let session = g.session;
        let several = g.people().len() > 1;
        let chip = |id: gpui::ElementId, picked: bool| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded(crate::look::ends(26.))
                .border_1()
                .cursor_pointer()
                .press()
                .text_size(px(text::META))
                .font_weight(FontWeight::MEDIUM)
                .when(picked, |d| d.bg(tone.field()).border_color(tone.strong()).text_color(rgb(tone.text())))
                .when(!picked, |d| d.border_color(tone.line()).text_color(rgb(tone.muted())).hover(move |s| s.bg(tone.field())))
        };
        place(div(), 0.16)
            .w_full()
            .child(face::avatar(&who.name, who.picture.as_deref(), 84., tone))
            .child(div().h(px(12.)))
            .child(div().max_w(px(360.)).truncate().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(who.name.clone()))
            .child(div().h(px(14.)))
            .child(pill)
            .child(div().h(px(12.)))
            .child(face::under(&said, g.failed.is_some(), hint, tone))
            .when(desktops.len() > 1, |d| {
                d.child(div().flex().gap(px(6.)).children(desktops.iter().enumerate().map(|(n, desktop)| {
                    chip(("desktop", n).into(), n == session).child(desktop.name.clone()).stop(cx).on_click(cx.listener(move |this, _, window, cx| {
                        this.greeter.update(cx, |g, cx| {
                            g.session = n;
                            window.focus(&g.password.focus_handle(cx), cx);
                            cx.notify();
                        })
                    }))
                })))
                .child(div().h(px(10.)))
            })
            .when(several, |d| {
                d.child(
                    chip("switch".into(), false)
                        .border_color(gpui::rgba(0))
                        .child(glyph("back", 14., tone.muted()))
                        .child("Switch User")
                        .stop(cx)
                        .on_click(cx.listener(|this, _, window, cx| this.greeter.update(cx, |g, cx| g.unpick(window, cx)))),
                )
            })
    }
}

fn power_row(tone: Tone, cx: &mut Context<Screen>) -> impl IntoElement {
    let button = |id: &'static str, icon: &'static str, label: &'static str, action: &'static str| {
        div()
            .id(id)
            .w(px(64.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .press()
            .rounded(crate::look::round(10.))
            .group(id)
            .child(
                div()
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(crate::look::ends(34.))
                    .bg(tone.field())
                    .border_1()
                    .border_color(tone.line())
                    .group_hover(id, move |s| s.bg(tone.strong()))
                    .child(glyph(icon, 17., tone.text())),
            )
            .child(div().text_size(px(text::CAPTION)).font_weight(FontWeight::MEDIUM).text_color(rgb(tone.muted())).child(label))
            .stop(cx)
            .on_click(move |_, _, _| {
                crate::bounded::go(std::process::Command::new("systemctl").arg(action));
            })
    };
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(28.))
        .flex()
        .justify_center()
        .gap(px(26.))
        .child(button("sleep", "moon", "Sleep", "suspend"))
        .child(button("restart", "restart", "Restart", "reboot"))
        .child(button("shut-down", "power", "Shut Down", "poweroff"))
}
