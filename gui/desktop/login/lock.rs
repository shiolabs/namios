//! The lock screen (`nami-desktop lock-screen`), styled like the login screen. Started by the
//! session (power.rs), which restarts it if it exits without unlocking; niri stays locked
//! meanwhile (ext-session-lock).

use crate::look::Type as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{Context, Entity, Focusable, FontWeight, KeyDownEvent, MouseMoveEvent, Window, div, rgb};

use super::face::{self, Status, Tone};
use super::pam::{self, Checked};
use crate::component_view::ComponentView;
use crate::input::TextInput;
use crate::look::px;
use crate::look::text;

const NAMESPACE: &str = "nami-lock";

fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_default()
}

/// `NAMI_LOCK_PREVIEW=1`, debug builds only.
fn preview() -> bool {
    cfg!(debug_assertions) && std::env::var_os("NAMI_LOCK_PREVIEW").is_some_and(|v| v == "1")
}

/// From getpwuid, not $USER, which the caller could set.
fn own_login() -> String {
    let passwd = unsafe { libc::getpwuid(libc::getuid()) };
    if passwd.is_null() {
        return String::new();
    }
    let name = unsafe { (*passwd).pw_name };
    if name.is_null() {
        return String::new();
    }
    unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned()
}

pub fn run() {
    // niri won't screenshot a locked session, so preview doesn't lock.
    if !preview() {
        gpui_linux::lock_session_in(NAMESPACE);
    }
    super::application(|cx| {
        let lock = cx.new(Lock::new);
        // (After the first frame: reading it holds up no lock.)
        let with = lock.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(1)).await;
            with.update(cx, |l, cx| {
                l.component = super::lock_component::open(cx);
                if let Some(c) = &l.component {
                    cx.observe(c, |_, _, cx| cx.notify()).detach();
                    super::lock_component::status(&l.status);
                    super::lock_component::notes(&l.notes, &l.note_mode);
                }
                l.looked = true;
                cx.notify();
            });
        })
        .detach();
        let opening = lock.clone();
        cx.spawn(async move |cx| {
            let mut open: Vec<(gpui::DisplayId, gpui::WindowHandle<Screen>)> = Vec::new();
            let mut said_locked = false;
            loop {
                let _ = cx.update(|cx| {
                    // A display waking from sleep keeps its id but loses its surface; niri shows red without one.
                    let displays = cx.displays();
                    open.retain(|(id, window)| {
                        let keep = displays.iter().any(|d| d.id() == *id) && crate::alive(*window, cx);
                        if !keep {
                            let _ = window.update(cx, |_, window, _| window.remove_window());
                        }
                        keep
                    });
                    let first = cx.primary_display().or_else(|| displays.first().cloned());
                    for display in displays {
                        if open.iter().any(|(id, _)| *id == display.id()) {
                            continue;
                        }
                        let asks = first.as_ref().is_some_and(|f| f.id() == display.id());
                        let l = opening.clone();
                        let options = super::over_screen(NAMESPACE, display.as_ref(), true);
                        match cx.open_window(options, |window, cx| cx.new(|cx| Screen::new(l, asks, window, cx))) {
                            Ok(window) => open.push((display.id(), window)),
                            Err(e) => eprintln!("nami-desktop lock-screen: {e:#}"),
                        }
                    }
                });
                match if preview() { gpui_linux::SessionLock::Waiting } else { gpui_linux::session_lock() } {
                    // `nami-desktop lock` waits for this before suspending.
                    gpui_linux::SessionLock::Locked if !said_locked => {
                        said_locked = true;
                        let _ = std::fs::write(runtime().join("nami-lock-shown"), "");
                    }
                    // Refused (another locker holds it) or ended without our unlock.
                    gpui_linux::SessionLock::Finished if !opening.update(cx, |l, _| l.leaving.is_some()) => {
                        eprintln!("nami-desktop lock-screen: niri wouldn't lock the session");
                        std::process::exit(1);
                    }
                    _ => {}
                }
                cx.background_executor().timer(Duration::from_millis(if said_locked { 500 } else { 20 })).await;
            }
        })
        .detach();
        // Battery and network every 30 s; layouts each second while awake; no other work while locked.
        let watching = lock.clone();
        cx.spawn(async move |cx| {
            let mut n = 0u32;
            let mut notes_at = None;
            loop {
                let (was, mode, since, awake) = watching.update(cx, |l, _| (l.status.clone(), l.note_mode.clone(), l.locked_at, l.awake.is_some()));
                let all = n % 30 == 0;
                let notes_now = notes_file().and_then(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
                let notes_due = mode != "hide" && (n == 0 || notes_now != notes_at);
                notes_at = notes_now;
                n += 1;
                if !all && !awake && !notes_due {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    continue;
                }
                let (status, notes) = crate::bounded::apart(move || {
                    let status = if all {
                        Status::now()
                    } else if awake {
                        let mut s = was.clone();
                        s.read_layouts();
                        s
                    } else {
                        was
                    };
                    if all || awake {
                        super::lock_component::sound();
                    }
                    (status, notes_due.then(|| notes_since(since)))
                })
                .await
                .unwrap_or_default();
                let _ = watching.update(cx, |l, cx| {
                    if l.status != status {
                        l.status = status;
                        super::lock_component::status(&l.status);
                        cx.notify();
                    }
                    if let Some(notes) = notes.filter(|n| *n != l.notes) {
                        l.notes = notes;
                        super::lock_component::notes(&l.notes, &l.note_mode);
                        cx.notify();
                    }
                });
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    });
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub app: String,
    pub summary: String,
    pub body: String,
    pub at: i64,
}

fn notes_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state/nami/notifications.json"))
}

/// Newest first.
fn notes_since(since: i64) -> Vec<Note> {
    let Some(file) = notes_file() else { return Vec::new() };
    let all: serde_json::Value = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    all.as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["at"].as_i64().unwrap_or(0) >= since)
        .map(|n| Note { app: n["app"].as_str().unwrap_or("").into(), summary: n["summary"].as_str().unwrap_or("").into(), body: n["body"].as_str().unwrap_or("").into(), at: n["at"].as_i64().unwrap_or(0) })
        .collect()
}

pub struct Lock {
    login: String,
    name: String,
    picture: Option<PathBuf>,
    hint: String,
    wall: PathBuf,
    tone: Tone,
    still: bool,
    hours: String,
    /// `NAMI_LOCK_NOTIFICATIONS`: "show", "app" (default) or "hide".
    note_mode: String,
    locked_at: i64,
    notes: Vec<Note>,
    status: Status,
    /// Cleared after 45 s so a hung check allows retrying.
    trying: Option<Instant>,
    failed: bool,
    tries: u32,
    said: String,
    shook: Option<Instant>,
    finger: bool,
    finger_said: String,
    /// Cleared after 20 s idle.
    awake: Option<Instant>,
    /// A partial password is cleared after 30 s.
    typed_at: Instant,
    leaving: Option<Instant>,
    fields: Vec<Entity<TextInput>>,
    /// Drawn in place of the clock and the notifications, while it stands.
    component: Option<Entity<ComponentView>>,
    looked: bool,
}

/// How long the wallpaper is alone for a component's first view, before namiOS's own clock.
const WAIT: Duration = Duration::from_millis(1500);

impl Lock {
    fn new(cx: &mut Context<Self>) -> Self {
        let env = |n: &str| std::env::var(n).unwrap_or_default();
        let login = own_login();
        let mut name = {
            let mut c = login.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        };
        // From passwd in-process: a `getent` run here would delay the lock's first frame.
        let gecos = unsafe {
            let p = libc::getpwuid(libc::getuid());
            if p.is_null() || (*p).pw_gecos.is_null() { String::new() } else { std::ffi::CStr::from_ptr((*p).pw_gecos).to_string_lossy().into_owned() }
        };
        if let Some(gecos) = Some(gecos.split(',').next().unwrap_or("").trim().to_string()).filter(|g| !g.is_empty()) {
            name = gecos;
        }
        let picture = [PathBuf::from("/var/lib/AccountsService/icons").join(&login), PathBuf::from(env("HOME")).join(".face")].into_iter().find(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0));
        let wall = std::env::var("NAMI_WALLPAPER").ok().filter(|w| !w.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(crate::wall::default()));
        let who = login.clone();
        cx.spawn(async move |this, cx| {
            let (hint, finger) = crate::bounded::apart(move || {
                let uid = unsafe { libc::getuid() };
                let found = crate::bounded::output(std::process::Command::new("busctl").args(["call", "org.freedesktop.Accounts", "/org/freedesktop/Accounts", "org.freedesktop.Accounts", "FindUserByName", "s", &who]), Duration::from_secs(3)).is_some_and(|o| o.status.success());
                let hint = if found {
                    let said = crate::bounded::text("busctl", &["--json=short", "get-property", "org.freedesktop.Accounts", &format!("/org/freedesktop/Accounts/User{uid}"), "org.freedesktop.Accounts.User", "PasswordHint"], Duration::from_secs(3));
                    serde_json::from_str::<serde_json::Value>(&said).ok().and_then(|v| v["data"].as_str().map(|s| s.trim().to_string())).unwrap_or_default()
                } else {
                    String::new()
                };
                let enrolled = crate::bounded::text("fprintd-list", &[&who], Duration::from_secs(5)).lines().any(|l| l.trim_start().starts_with("- #"));
                (hint, enrolled)
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |l, cx| {
                l.hint = hint;
                if finger {
                    l.finger = true;
                    l.ask_finger(cx);
                }
                cx.notify();
            });
        })
        .detach();
        // Checked each second so the clock is right right after resume.
        cx.spawn(async move |this, cx| {
            let mut minute = None;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let tm = crate::system::local_now();
                let now = Some((tm.tm_yday, tm.tm_hour, tm.tm_min));
                let ticked = std::mem::replace(&mut minute, now) != now;
                let going = this.update(cx, |l, cx| {
                    let empty = l.fields.iter().all(|f| f.read(cx).content.is_empty());
                    let mut changed = ticked;
                    if l.trying.is_none() && !empty && l.typed_at.elapsed() > Duration::from_secs(30) {
                        for f in l.fields.clone() {
                            f.update(cx, |i, cx| i.set(cx, ""));
                        }
                        changed = true;
                    }
                    if l.awake.is_some_and(|t| t.elapsed() > Duration::from_secs(20)) && empty && l.trying.is_none() && !l.failed {
                        l.awake = None;
                        changed = true;
                    }
                    if l.trying.is_some_and(|t| t.elapsed() > Duration::from_secs(45)) {
                        l.trying = None;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if going.is_err() {
                    return;
                }
            }
        })
        .detach();
        Lock {
            login,
            name,
            picture,
            hint: String::new(),
            wall,
            tone: Tone { light: env("NAMI_LOOK") == "light" },
            still: env("NAMI_STILL") == "1",
            hours: env("NAMI_CLOCK"),
            note_mode: std::env::var("NAMI_LOCK_NOTIFICATIONS").ok().filter(|m| !m.is_empty()).unwrap_or_else(|| "app".into()),
            locked_at: env("NAMI_LOCKED_AT").parse().unwrap_or(0),
            notes: Vec::new(),
            status: Status::default(),
            trying: None,
            failed: false,
            tries: 0,
            said: String::new(),
            shook: None,
            finger: false,
            finger_said: String::new(),
            awake: None,
            typed_at: Instant::now(),
            leaving: None,
            fields: Vec::new(),
            component: None,
            looked: false,
        }
    }

    fn wake(&mut self) {
        if self.leaving.is_none() {
            self.awake = Some(Instant::now());
        }
    }

    fn try_it(&mut self, typed: String, cx: &mut Context<Self>) {
        if self.trying.is_some() || self.leaving.is_some() || typed.is_empty() {
            return;
        }
        let started = Instant::now();
        self.trying = Some(started);
        self.failed = false;
        self.said.clear();
        let login = self.login.clone();
        cx.spawn(async move |this, cx| {
            let checked = crate::bounded::apart(move || pam::check("namios-lock", &login, &typed)).await.unwrap_or(Checked::Broken);
            let _ = this.update(cx, |l, cx| {
                // This check already timed out.
                if l.trying != Some(started) {
                    return;
                }
                l.trying = None;
                match checked {
                    Checked::Yes => l.unlock(cx),
                    no => {
                        l.failed = true;
                        l.tries += 1;
                        l.said = match no {
                            Checked::No(Some(said)) => said,
                            Checked::Broken => "The password couldn't be checked. Try again.".into(),
                            _ => String::new(),
                        };
                        if !l.still {
                            l.shook = Some(Instant::now());
                        }
                        for f in l.fields.clone() {
                            f.update(cx, |i, cx| i.set(cx, ""));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Three fast failures in a row (under 1.5 s) turn fingerprint off as missing or broken.
    fn ask_finger(&mut self, cx: &mut Context<Self>) {
        let login = self.login.clone();
        cx.spawn(async move |this, cx| {
            let mut quick = 0;
            loop {
                let since = Instant::now();
                let who = login.clone();
                let checked = crate::bounded::apart(move || pam::check("namios-lock-finger", &who, "")).await.unwrap_or(Checked::Broken);
                let going = this.update(cx, |l, cx| {
                    if l.leaving.is_some() {
                        return false;
                    }
                    match checked {
                        Checked::Yes => {
                            l.unlock(cx);
                            return false;
                        }
                        Checked::No(Some(said)) => {
                            l.finger_said = said;
                            l.wake();
                        }
                        // What the reader said last time is stale now.
                        _ => l.finger_said.clear(),
                    }
                    cx.notify();
                    true
                });
                if !going.unwrap_or(false) {
                    return;
                }
                // Three in a row: a slow attempt (a finger tried) starts the count again.
                if since.elapsed() >= Duration::from_millis(1500) {
                    quick = 0;
                } else {
                    quick += 1;
                    if quick >= 3 {
                        let _ = this.update(cx, |l, cx| {
                            l.finger = false;
                            cx.notify();
                        });
                        return;
                    }
                }
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
        })
        .detach();
    }

    fn unlock(&mut self, cx: &mut Context<Self>) {
        if self.leaving.is_some() {
            return;
        }
        self.leaving = Some(Instant::now());
        let after = crate::motion::ms(if self.still { 150 } else { 220 });
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(after).await;
            if preview() {
                let _ = cx.update(|cx| cx.quit());
                return;
            }
            gpui_linux::unlock_session();
            // Without nami-unlocked, nami-desktop treats the exit as a crash and locks again.
            let _ = std::fs::remove_file(runtime().join("nami-lock-shown"));
            let _ = std::fs::write(runtime().join("nami-unlocked"), "");
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
        cx.notify();
    }

    fn state(&self) -> String {
        format!("awake={}\ntrying={}\nfailed={}\ntries={}\nleaving={}\nfinger={}\nnotes={}\n", self.awake.is_some(), self.trying.is_some(), self.failed, self.tries, self.leaving.is_some(), self.finger, self.notes.len())
    }
}

pub struct Screen {
    lock: Entity<Lock>,
    asks: bool,
    password: Entity<TextInput>,
    wall: Option<(String, face::Wall)>,
    loading: bool,
    came: Instant,
    /// Moving more than 12 px from it counts as activity.
    pointer_from: Option<gpui::Point<gpui::Pixels>>,
    pad: crate::keyboard::Pad,
}

impl Screen {
    fn new(lock: Entity<Lock>, asks: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&lock, |_, _, cx| cx.notify()).detach();
        let password = cx.new(|cx| {
            let mut input = TextInput::new(cx, "", "", true);
            input.pill = true;
            input
        });
        cx.observe(&password, |this, input, cx| {
            let empty = input.read(cx).content.is_empty();
            this.lock.update(cx, |l, cx| {
                if !empty {
                    l.failed = false;
                    l.said.clear();
                    l.typed_at = Instant::now();
                    l.wake();
                }
                cx.notify();
            });
        })
        .detach();
        lock.update(cx, |l, _| l.fields.push(password.clone()));
        window.focus(&password.focus_handle(cx), cx);
        Screen { lock, asks, password, wall: None, loading: false, came: Instant::now(), pointer_from: None, pad: crate::keyboard::Pad::new(cx) }
    }

    fn want_wall(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (size, scale) = (window.viewport_size(), window.scale_factor());
        let (w, h) = ((f32::from(size.width) * scale).round() as u32, (f32::from(size.height) * scale).round() as u32);
        let key = format!("{w}x{h}");
        if self.loading || self.wall.as_ref().is_some_and(|(k, _)| *k == key) || w == 0 {
            return;
        }
        self.loading = true;
        let path = self.lock.read(cx).wall.clone();
        let making = cx.background_executor().spawn(async move { face::wall(&path, w, h).or_else(|| face::wall(std::path::Path::new(crate::wall::default()), w, h)) });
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

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.password.read(cx).content.to_string();
        self.lock.update(cx, |l, cx| {
            l.wake();
            match event.keystroke.key.as_str() {
                "enter" => l.try_it(typed, cx),
                "escape" => {
                    for f in l.fields.clone() {
                        f.update(cx, |i, cx| i.set(cx, ""));
                    }
                    l.awake = None;
                }
                "tab" => {
                    if event.keystroke.modifiers.shift { window.focus_prev(cx) } else { window.focus_next(cx) }
                }
                _ => {}
            }
            cx.notify();
        });
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.want_wall(window, cx);
        let free = self.lock.read(cx).leaving.is_none() && self.lock.read(cx).trying.is_none();
        if free && window.focused(cx).is_none() {
            window.focus(&self.password.focus_handle(cx), cx);
        }
        let l = self.lock.read(cx);
        let tone = l.tone;
        crate::look::color::DARK.store(!tone.light, std::sync::atomic::Ordering::Relaxed);
        if self.asks {
            super::say_state("nami-lock", &l.state());
        }
        let came = face::eased(self.came, crate::motion::ms(300));
        let went = l.leaving.map(|t| face::eased(t, crate::motion::ms(220))).unwrap_or(0.);
        let shake = face::shaken(l.shook);
        let awake = l.awake.is_some() || !self.password.read(cx).content.is_empty() || l.failed || l.trying.is_some();
        let field = l.awake.map(|t| face::eased(t, crate::motion::ms(180))).unwrap_or(if awake { 1. } else { 0. });
        if came < 1. || l.leaving.is_some() || shake.is_some() || (awake && field < 1.) {
            window.request_animation_frame();
        }
        // The on-screen keyboard, once there's a password to type; the rest is above it.
        let pad = if awake && (self.asks || self.password.focus_handle(cx).contains_focused(window, cx)) { self.pad.high(window) } else { 0. };
        let height = f32::from(window.viewport_size().height) - f32::from(px(pad));
        let soft = if l.still { 1. } else { 1. - went };
        let caps = window.capslock().on;
        let focused = self.password.focus_handle(cx).contains_focused(window, cx);

        let said = if l.failed {
            if !l.said.is_empty() {
                l.said.clone()
            } else if caps {
                "Incorrect password. Caps Lock is on.".into()
            } else {
                "Incorrect password. Try again.".into()
            }
        } else if caps {
            "Caps Lock is on.".into()
        } else if l.finger {
            if l.finger_said.is_empty() { "Touch the fingerprint reader or enter your password.".into() } else { l.finger_said.clone() }
        } else {
            String::new()
        };
        let hint = (l.tries >= 3 && !l.hint.is_empty()).then_some(l.hint.as_str());
        let me = self.lock.clone();
        let input = self.password.clone();
        let pill = face::password_pill(&self.password, focused, caps, l.trying.is_some(), if l.trying.is_some() { "Checking…" } else { "Password" }, "Unlock", shake, tone, move |_, cx| {
            let typed = input.read(cx).content.to_string();
            me.update(cx, |l, cx| l.try_it(typed, cx));
        }, cx);

        let notes = (pad == 0. && l.note_mode != "hide" && !l.notes.is_empty()).then(|| {
            let show = l.note_mode == "show";
            let more = l.notes.len().saturating_sub(3);
            div()
                .w(px(360.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(l.notes.iter().take(3).map(|n| {
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(crate::look::round(crate::look::shape::CARD))
                        .bg(tone.field())
                        .border_1()
                        .border_color(tone.line())
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .text_size(px(text::CALLOUT))
                        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(if n.app.is_empty() { "Notification".to_string() } else { n.app.clone() }))
                        .when(show || !n.app.is_empty(), |d| d.child(div().truncate().text_color(rgb(tone.muted())).when(show, |d| d.font_weight(FontWeight::MEDIUM)).child(if show { n.summary.clone() } else { "Notification".into() })))
                        .when(show && !n.body.is_empty(), |d| d.child(div().text_color(rgb(tone.muted())).line_clamp(2).child(n.body.clone())))
                }))
                .when(more > 0, |d| d.child(div().w_full().text_center().text_size(px(text::META)).text_color(rgb(tone.muted())).child(format!("{more} more"))))
        });

        // What a component draws, where its `screen` block says; else the clock, once it's known there's none.
        let drawn = l.component.as_ref().filter(|c| c.read(cx).stands()).cloned();
        let at = drawn.as_ref().and_then(|c| c.read(cx).program_at()).unwrap_or_default();
        let coming = self.came.elapsed() < WAIT && (!l.looked || l.component.as_ref().is_some_and(|c| c.read(cx).loading()));
        let place = |at: &str| {
            let has = |side: &str| at.split('-').any(|w| w == side);
            div().absolute().top_0().left_0().size_full().flex()
                .map(|d| if has("left") { d.justify_start() } else if has("right") { d.justify_end() } else { d.justify_center() })
                .map(|d| if has("top") { d.items_start() } else if has("bottom") { d.items_end() } else { d.items_center() })
        };
        let field_at = if at.password.is_empty() { "bottom" } else { &at.password };

        let lock = self.lock.clone();
        let lock_for_moves = self.lock.clone();
        let ui = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom(px(pad))
            .opacity(1. - went)
            .when(drawn.is_none() && !coming, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px((height * 0.08).round()))
                        .left_0()
                        .right_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(face::clock(tone, &l.hours))
                        .when_some(notes, |d, notes| d.child(div().h(px(28.))).child(notes)),
                )
            })
            .when_some(drawn, |d, c| d.child(place(&at.at).child(div().relative().flex_none().left(px(at.x as f32)).top(px(at.y as f32)).text_size(px(text::BODY)).child(c))))
            .when(self.asks || focused, |d| {
                d.child(
                    place(field_at).px(px((height * 0.1).round())).py(px((height * 0.1).round())).child(div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(face::avatar(&l.name, l.picture.as_deref(), 76., tone))
                        .child(div().h(px(12.)))
                        .child(div().max_w(px(360.)).truncate().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(l.name.clone()))
                        .child(div().h(px(14.)))
                        .child(div().opacity(field).child(pill))
                        .child(div().h(px(12.)))
                        .child(face::under(&said, l.failed, hint, tone))),
                )
            })
            .child(face::corner(&l.status, tone, |_, _| crate::niri::next_layout()));

        div()
            .id("lock")
            .size_full()
            .relative()
            .font_family(crate::look::font())
            .text_color(rgb(tone.text()))
            .bg(rgb(face::SLATE))
            .child(self.pad.heard())
            .on_key_down(cx.listener(Self::key))
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            // Ignore the first position reported when the surface appears.
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let from = *this.pointer_from.get_or_insert(e.position);
                if f32::from((e.position.x - from.x).abs() + (e.position.y - from.y).abs()) > 12. {
                    lock_for_moves.update(cx, |l, cx| {
                        if l.awake.is_none() {
                            l.wake();
                            cx.notify();
                        }
                    });
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                lock.update(cx, |l, _| l.wake());
                window.focus(&this.password.focus_handle(cx), cx);
            }))
            .child(div().absolute().top_0().left_0().size_full().opacity(came).child(face::backdrop(self.wall.as_ref().map(|(_, w)| w), soft, tone, tone.dim() * (1. - went))).child(ui))
            .when(pad > 0., |d| d.child(self.pad.drawn(1. - went)))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn whose_lock_screen_is_the_systems_word() {
        let login = super::own_login();
        assert!(!login.is_empty());
        let me = unsafe { std::ffi::CStr::from_ptr((*libc::getpwuid(libc::getuid())).pw_name) }.to_string_lossy().into_owned();
        assert_eq!(login, me);
        if !cfg!(debug_assertions) {
            assert!(!super::preview());
        }
    }
}
