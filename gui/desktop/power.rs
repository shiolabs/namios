//! Power actions (sleep, restart, shut down, lock, log out) as a Control Center detail or a
//! standalone panel. Also owns the lock screen process and locks before sleep via a logind
//! delay inhibitor.

use gpui::prelude::*;
use crate::look::{Press, Stop};
use gpui::{AnimationExt, App, Context, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div, rgb};
use crate::look::px;

use crate::icons::glyph;
use crate::look::color;
use crate::look::text;
use crate::{bounded, niri, surface};

/// Name, icon, shortcut letter, asks first. Earlier Version doesn't ask: Settings' sheet does.
pub const ACTIONS: [(&str, &str, &str, bool); 6] = [
    ("Lock", "lock", "l", false),
    ("Sleep", "moon", "s", false),
    ("Log Out", "log-out", "x", true),
    ("Restart", "restart", "r", true),
    ("Shut Down", "power", "p", true),
    ("Restart to an Earlier Version", "history", "e", false),
];

const EARLIER: usize = 5;

/// Only on namiOS and to an admin: the versions are system-wide.
pub fn earlier_offered() -> bool {
    static IT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IT.get_or_init(|| crate::look::on_namios() && crate::nami::is_admin())
}

pub fn offered(action: usize) -> bool {
    action != EARLIER || earlier_offered()
}

const LOCK_SCREEN: &str = "lock-screen";

/// Found running at startup too: it outlives a restarting desktop.
enum Guarding {
    Started(std::process::Child),
    Found(u32),
}

impl Guarding {
    fn running(&mut self) -> bool {
        match self {
            Guarding::Started(child) => matches!(child.try_wait(), Ok(None)),
            Guarding::Found(pid) => lock_screen_pids().contains(pid),
        }
    }
}

static LOCK: std::sync::Mutex<Option<Guarding>> = std::sync::Mutex::new(None);

fn runtime() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_default()
}

fn unlocked_mark() -> std::path::PathBuf {
    runtime().join("nami-unlocked")
}

/// Holds niri's socket path: a restarted niri has a new socket and isn't locked.
fn locked_mark() -> std::path::PathBuf {
    runtime().join("nami-locked")
}

fn shown_mark() -> std::path::PathBuf {
    runtime().join("nami-lock-shown")
}

/// Just under namiOS's InhibitDelayMaxSec=10, so logind never gives up first.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(9500);

/// So a following suspend wakes locked. Returns whether it locked in time.
pub fn wait_locked() -> bool {
    wait_locked_for(LOCK_WAIT)
}

/// Together with `DARKENING` it must fit within logind's delay limit.
const SLEEP_LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(5500);
#[cfg(test)]
const DARKENING: std::time::Duration = std::time::Duration::from_secs(4);

fn wait_locked_for(wait: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    loop {
        if shown_mark().exists() && !lock_screen_pids().is_empty() {
            return true;
        }
        if std::time::Instant::now() > until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

pub fn locked() -> bool {
    shown_mark().exists() && !lock_screen_pids().is_empty()
}

fn this_niri() -> String {
    std::env::var("NIRI_SOCKET").unwrap_or_default()
}

fn lock_screen_pids() -> Vec<u32> {
    use std::os::unix::fs::MetadataExt;
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            if entry.metadata().ok().map(|m| m.uid()) != me {
                return None;
            }
            let line = std::fs::read(entry.path().join("cmdline")).ok()?;
            let words: Vec<&[u8]> = line.split(|b| *b == 0).collect();
            let ours = words.first().is_some_and(|w| w.ends_with(b"nami-desktop"));
            let state = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            let ended = state.rsplit_once(')').is_some_and(|(_, rest)| rest.trim_start().starts_with(['Z', 'X']));
            (ours && words.get(1) == Some(&LOCK_SCREEN.as_bytes()) && !ended).then_some(pid)
        })
        .collect()
}

/// `plain`: the last one ended without being unlocked, so without the component it may have had.
fn start_lock(plain: bool) -> Option<Guarding> {
    let _ = std::fs::remove_file(unlocked_mark());
    let _ = std::fs::remove_file(shown_mark());
    let _ = std::fs::write(locked_mark(), this_niri());
    let settings = crate::settings::read();
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    // Named nami-desktop so `lock_screen_pids` finds it.
    let me = std::env::current_exe().ok().filter(|p| p.exists()).unwrap_or_else(|| "nami-desktop".into());
    std::process::Command::new(me)
        .arg(LOCK_SCREEN)
        .env("NAMI_WALLPAPER", crate::wall::shown(&settings.wallpaper))
        .env("NAMI_LOCK_NOTIFICATIONS", &settings.power.lock_notes)
        .env("NAMI_LOCKED_AT", now.to_string())
        .env("NAMI_LOCK_PLAIN", if plain { "1" } else { "0" })
        .env("NAMI_CLOCK", &settings.bar.clock)
        .env("NAMI_STILL", if settings.still { "1" } else { "0" })
        .env("NAMI_LOOK", if crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed) { "dark" } else { "light" })
        .spawn()
        .ok()
        .map(Guarding::Started)
}

/// Another package's lock screen, by the command it gives; it looks after itself.
fn lock_with(command: &str) {
    if !hinted_locked() {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", command]).stdin(std::process::Stdio::null());
        use std::os::unix::process::CommandExt;
        // Its own group: one that stays until it's unlocked outlives this.
        c.process_group(0);
        match c.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(e) => return crate::system::say("The screen couldn't be locked", &format!("{command}: {e}")),
        }
    }
    // For who waits on this before sleep. (Not every lock screen tells logind it's up.)
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    while !hinted_locked() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn hinted_locked() -> bool {
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_else(|_| "auto".into());
    bounded::text("loginctl", &["show-session", &id, "-p", "LockedHint", "--value"], std::time::Duration::from_secs(1)).trim() == "yes"
}

pub fn lock() {
    if let Some(command) = crate::roles::others_lock() {
        return lock_with(command);
    }
    let Ok(mut held) = LOCK.lock() else { return };
    if !held.as_mut().is_some_and(Guarding::running) {
        *held = start_lock(false);
    }
    crate::running::wake();
}

pub fn guarding() -> bool {
    LOCK.lock().is_ok_and(|held| held.is_some())
}

/// If the previous one died without unlocking (same niri), starts a new one.
pub fn find_lock() {
    if crate::roles::others_lock().is_some() {
        return;
    }
    let Ok(mut held) = LOCK.lock() else { return };
    if let Some(pid) = lock_screen_pids().first() {
        *held = Some(Guarding::Found(*pid));
    } else if std::fs::read_to_string(locked_mark()).is_ok_and(|niri| niri == this_niri()) && std::fs::remove_file(unlocked_mark()).is_err() {
        *held = start_lock(true);
    } else {
        let _ = std::fs::remove_file(locked_mark());
    }
}

/// Restarts a lock screen that exits without the unlocked marker: else niri stays red-locked.
pub fn keep_locked() {
    let Ok(mut held) = LOCK.lock() else { return };
    let Some(guarding) = held.as_mut() else { return };
    if !guarding.running() {
        *held = if std::fs::remove_file(unlocked_mark()).is_ok() {
            let _ = std::fs::remove_file(locked_mark());
            let _ = std::fs::remove_file(shown_mark());
            None
        } else {
            start_lock(true)
        };
    }
}

/// Holds a logind delay inhibitor on its own thread; on PrepareForSleep locks and waits for
/// the lock to be drawn. swayidle's before-sleep also locks, so its restarts leave no gap.
pub fn guard_sleep() {
    std::thread::spawn(|| loop {
        if let Err(e) = guard_sleep_once() {
            eprintln!("nami-desktop: watching for sleep: {e}");
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
    });
}

fn guard_sleep_once() -> zbus::Result<()> {
    let conn = zbus::blocking::Connection::system()?;
    let login = zbus::blocking::Proxy::new(&conn, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
    // Subscribe first so a suspend in between isn't missed.
    let coming = login.receive_signal("PrepareForSleep")?;
    let take = || login.call::<_, _, zbus::zvariant::OwnedFd>("Inhibit", &("sleep", "namiOS", "Locking the screen first", "delay"));
    let mut held = Some(take()?);
    for said in coming {
        let going: bool = said.body().deserialize()?;
        if going {
            if crate::settings::read().power.lock_on_sleep {
                lock();
                if crate::roles::others_lock().is_none() && !wait_locked_for(SLEEP_LOCK_WAIT) {
                    // Not drawn in time: blank the screens so the computer never wakes showing the desktop.
                    eprintln!("nami-desktop: going to sleep before the screen was locked: the screens are off");
                    crate::niri::ask(&serde_json::json!({ "Action": { "PowerOffMonitors": {} } }));
                }
            }
            held = None;
        } else if held.is_none() {
            std::thread::spawn(light_after_wake);
            held = Some(take()?);
        }
    }
    Ok(())
}

/// niri keeps screens it powered off dark until input, and opening the lid isn't input.
/// Skipped with the lid closed and for namios-sleep's own battery-check wake.
fn light_after_wake() {
    let lid_closed = std::fs::read_dir("/proc/acpi/button/lid").into_iter().flatten().flatten().any(|l| std::fs::read_to_string(l.path().join("state")).is_ok_and(|t| t.contains("closed")));
    if lid_closed && !crate::running::another_screen() {
        return;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        match std::fs::read_to_string(WOKE).ok().and_then(|t| own_wake(&t, now)) {
            Some(true) => return,
            Some(false) => break,
            None if std::time::Instant::now() > until => break,
            None => std::thread::sleep(std::time::Duration::from_millis(25)),
        }
    }
    crate::niri::act(serde_json::json!({"PowerOnMonitors": {}}));
}

/// "<1 if its own alarm, else 0> <unix seconds>".
const WOKE: &str = "/run/namios/sleep/woke";

/// `None` if the file is from an earlier wake (more than 15 s off).
fn own_wake(text: &str, now: u64) -> Option<bool> {
    let mut words = text.split_whitespace();
    let alarm = words.next()?;
    let at: u64 = words.next()?.parse().ok()?;
    (now.abs_diff(at) <= 15).then_some(alarm == "1")
}

pub fn run(action: usize) {
    match action {
        0 => lock(),
        1 => {
            bounded::go(std::process::Command::new("systemctl").arg("suspend"));
        }
        2 => {
            // The quiet-hours CPU limit is per user. Off the UI thread: polkit may ask for a password.
            std::thread::spawn(|| {
                bounded::text("/run/wrappers/bin/pkexec", &["/etc/namios/cpu-limit", "100"], std::time::Duration::from_secs(5));
                niri::quit();
            });
        }
        3 => {
            bounded::go(std::process::Command::new("systemctl").arg("reboot"));
        }
        EARLIER => niri::open_settings("start-earlier"),
        _ => {
            bounded::go(std::process::Command::new("systemctl").arg("poweroff"));
        }
    }
}

const RESTART: usize = 3;

const ORDER: [usize; 6] = [1, 3, EARLIER, 4, 0, 2];
const PARTED_BEFORE: usize = 0;

const WIDTH: f32 = 300.;
const MARGIN: f32 = 8.;
const PADDING: f32 = 10.;
const ROW: f32 = 36.;

const GO: &str = "power-go";

fn row_id(action: usize) -> gpui::SharedString {
    format!("power-choice-{action}").into()
}

pub fn label(action: usize, name: &str) -> String {
    match action {
        0 => "Lock Screen".into(),
        1 => "Sleep".into(),
        2 if name.is_empty() => "Log Out…".into(),
        2 => format!("Log Out {name}…"),
        3 => "Restart…".into(),
        EARLIER => "Restart to an Earlier Version…".into(),
        _ => "Shut Down…".into(),
    }
}

/// (question, explanation, button label).
pub fn question(action: usize) -> (&'static str, &'static str, &'static str) {
    match action {
        2 => ("Log out now?", "Open apps will quit and the login screen will appear.", "Log Out"),
        3 => ("Restart now?", "Open apps will quit and the computer will restart.", "Restart"),
        _ => ("Shut down now?", "Open apps will quit and the computer will turn off.", "Shut Down"),
    }
}

pub fn shown(name: &str) -> Vec<(usize, String)> {
    shown_for(name, earlier_offered())
}

pub fn shown_for(name: &str, earlier: bool) -> Vec<(usize, String)> {
    ORDER.iter().filter(|&&a| a != EARLIER || earlier).map(|&a| (a, label(a, name))).collect()
}

pub fn letter(key: &str) -> Option<usize> {
    letter_for(key, earlier_offered())
}

fn letter_for(key: &str, earlier: bool) -> Option<usize> {
    ACTIONS.iter().position(|a| a.2 == key).filter(|&a| a != EARLIER || earlier)
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Choosing {
    pub asking: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Then {
    Asks,
    Runs,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Esc {
    Cancel,
    Close,
}

impl Choosing {
    /// Pressing an asking action again confirms; any other question is dismissed.
    pub fn press(&mut self, action: usize) -> Then {
        if ACTIONS[action].3 && self.asking != Some(action) {
            self.asking = Some(action);
            Then::Asks
        } else {
            self.asking = None;
            Then::Runs
        }
    }

    pub fn cancel(&mut self) -> Option<usize> {
        self.asking.take()
    }
}

pub fn escape(choosing: &Choosing) -> Esc {
    if choosing.asking.is_some() { Esc::Cancel } else { Esc::Close }
}

pub trait Chooses: 'static {
    fn choosing(&mut self) -> &mut Choosing;
}

pub fn press<T: Chooses>(this: &mut T, action: usize, window: &mut Window, cx: &mut Context<T>) {
    match this.choosing().press(action) {
        Then::Asks => {
            crate::look::focus_stop(GO, window, cx);
            cx.notify();
        }
        Then::Runs => {
            window.remove_window();
            run(action);
        }
    }
}

pub fn cancel<T: Chooses>(this: &mut T, window: &mut Window, cx: &mut Context<T>) {
    if let Some(was) = this.choosing().cancel() {
        crate::look::focus_stop(row_id(was), window, cx);
        cx.notify();
    }
}

/// In the Control Center: on a card of their own, as its other groups.
pub fn choices<T: Chooses>(choosing: Choosing, name: &str, cx: &mut Context<T>) -> gpui::Div {
    listed(crate::look::module().p(px(6.)), choosing, name, cx)
}

fn listed<T: Chooses>(list: gpui::Div, choosing: Choosing, name: &str, cx: &mut Context<T>) -> gpui::Div {
    let mut list = list.gap(px(2.));
    for (action, label) in shown(name) {
        if action == PARTED_BEFORE {
            list = list.child(div().mx(px(10.)).my(px(3.)).h(px(1.)).bg(color::hairline()));
        }
        list = list.child(if choosing.asking == Some(action) { asked(action, cx) } else { choice(action, label, cx).into_any_element() });
    }
    list
}

fn choice<T: Chooses>(action: usize, label: String, cx: &mut Context<T>) -> gpui::Stateful<gpui::Div> {
    let (spoken, icon, _, asks) = ACTIONS[action];
    div()
        .id(row_id(action))
        .h(px(ROW))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.bg(color::row_hover()))
        .role(gpui::Role::Button)
        .aria_label(label.trim_end_matches('…').to_string())
        .when(asks, |d| d.aria_description(format!("{spoken}, asks for confirmation")))
        .stop(cx)
        .on_click(cx.listener(move |this, _, window, cx| press(this, action, window, cx)))
        .child(div().w(px(18.)).flex().flex_none().justify_center().child(glyph(icon, 16., color::text())))
        .child(div().flex_1().min_w_0().child(crate::tip::cut(label)))
}

fn asked<T: Chooses>(action: usize, cx: &mut Context<T>) -> gpui::AnyElement {
    let (asks, then, does) = question(action);
    let icon = ACTIONS[action].1;
    let button = |id: &'static str, label: &'static str, strong: bool, cx: &mut Context<T>| {
        div()
            .id(id)
            .h(px(28.))
            .px(px(14.))
            .flex()
            .flex_none()
            .items_center()
            .rounded_full()
            .text_size(px(text::CALLOUT))
            .font_weight(FontWeight::MEDIUM)
            .bg(if strong { rgb(color::default_fill()) } else { color::round_off() })
            .text_color(rgb(if strong { color::on_default() } else { color::text() }))
            .cursor_pointer()
            .press()
            .role(gpui::Role::Button)
            .aria_label(label)
            .stop(cx)
            .child(label)
    };
    let rises = !crate::motion::reduced();
    div()
        .id(gpui::SharedString::from(format!("power-asking-{action}")))
        .relative()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(10.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .bg(color::row_hover())
        .role(gpui::Role::Group)
        .aria_label(asks)
        .aria_description(then)
        .child(div().flex().items_center().gap(px(10.)).child(div().w(px(18.)).flex().flex_none().justify_center().child(glyph(icon, 16., color::text()))).child(div().font_weight(FontWeight::SEMIBOLD).child(asks)))
        .child(div().pl(px(28.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(then))
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .pt(px(6.))
                .child(button("power-cancel", "Cancel", false, cx).aria_description(format!("Don't {}", does.to_lowercase())).on_click(cx.listener(|this, _, window, cx| cancel(this, window, cx))))
                .child(button(GO, does, true, cx).aria_description(then).on_click(cx.listener(move |this, _, window, cx| press(this, action, window, cx)))),
        )
        .with_animation(
            gpui::SharedString::from(format!("power-asked-{action}")),
            gpui::Animation::new(crate::motion::ms(crate::motion::ENTER)).with_easing(crate::motion::ease_out()),
            move |el, t| el.opacity(t).when(rises, |d| d.top(px(-4. * (1. - t)))),
        )
        .into_any_element()
}

/// As `session.choices` has them, in the order of `ACTIONS`.
const IDS: [&str; 6] = ["lock", "sleep", "log-out", "restart", "shut-down", "earlier"];

/// For components. (What asks is asked by namiOS, in this panel: `choose`.)
pub fn tell() {
    let all: serde_json::Value = shown(&crate::controls::who().0).into_iter().map(|(a, label)| serde_json::json!({ "id": IDS[a], "name": label.trim_end_matches('…'), "symbol": ACTIONS[a].1, "asks": ACTIONS[a].3 })).collect();
    crate::component_desktop::set("session.choices", all.to_string());
}

/// A component's press on one of them. Never done without the question, whoever draws the panel.
pub fn choose(id: &str, cx: &mut App) {
    let Some(action) = IDS.iter().position(|i| *i == id).filter(|a| offered(*a)) else { return };
    if ACTIONS[action].3 {
        return ask(action, cx);
    }
    if let Some(open) = cx.default_global::<Open>().0 {
        let _ = open.update(cx, |_, window, _| window.remove_window());
    }
    run(action);
}

pub struct Power {
    choosing: Choosing,
    /// The question was drawn last.
    asked: bool,
    name: String,
    focus: FocusHandle,
    grown: surface::Grown,
}

impl Chooses for Power {
    fn choosing(&mut self) -> &mut Choosing {
        &mut self.choosing
    }
}

impl surface::Grows for Power {
    fn grown(&mut self) -> &mut surface::Grown {
        &mut self.grown
    }
}

#[derive(Default)]
struct Open(Option<WindowHandle<Power>>);
impl Global for Open {}

pub fn toggle(cx: &mut App) {
    let open = cx.default_global::<Open>().0;
    if surface::turn_again(open, cx) {
        return;
    }
    show(None, cx);
}

pub fn ask_restart(cx: &mut App) {
    ask(RESTART, cx);
}

fn ask(action: usize, cx: &mut App) {
    let open = cx.default_global::<Open>().0;
    let asked = open.is_some_and(|w| {
        w.update(cx, |this, window, cx| {
            if this.grown.leaving() {
                this.grown.come_back(window, cx);
            }
            this.choosing.asking = Some(action);
            crate::look::focus_stop(GO, window, cx);
            cx.notify();
        })
        .is_ok()
    });
    if !asked {
        show(Some(action), cx);
    }
}

fn show(asking: Option<usize>, cx: &mut App) {
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("power", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_screen(window, cx);
        cx.new(|cx: &mut Context<Power>| {
            let focus = cx.focus_handle();
            if asking.is_some() {
                crate::look::focus_stop(GO, window, cx);
            } else {
                window.focus(&focus, cx);
            }
            crate::component_desktop::panel("power", true);
            cx.on_release(|_, _| crate::component_desktop::panel("power", false)).detach();
            let mut grown = surface::Grown::new(false, cx);
            grown.outside = outside;
            Power { choosing: Choosing { asking }, asked: false, name: crate::controls::who().0, focus, grown }
        })
    });
    let opened = opened.ok();
    surface::caught_by(outside, opened, cx);
    cx.set_global(Open(opened));
}

impl Power {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.grown.leaving() {
            return;
        }
        match event.keystroke.key.as_str() {
            // A held-Esc repeat that just closed something else would close this too.
            "escape" if event.is_held => {}
            "escape" => match escape(&self.choosing) {
                Esc::Cancel => cancel(self, window, cx),
                Esc::Close => self.grown.leave(window, cx),
            },
            "left" => window.focus_prev(cx),
            "right" => window.focus_next(cx),
            key => match letter(key) {
                Some(action) => press(self, action, window, cx),
                None => {
                    surface::along(event, window, cx);
                }
            },
        }
    }
}

impl Render for Power {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (The question is always namiOS's.)
        if self.choosing.asking.is_none() && let Some(drawn) = crate::component_screen::panel_by("power", cx) {
            if self.grown.leaving() {
                window.remove_window();
            }
            tell();
            // (After the question, the focus is on a row that isn't drawn.)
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
        self.asked = self.choosing.asking.is_some();
        let name = self.name.clone();
        let content = listed(div().flex().flex_col().p(px(PADDING)), self.choosing, &name, cx);
        let frame = surface::panel_round("power", crate::look::shape::CONTROLS, cx);
        let panel = self.grown.panel(frame, content, WIDTH, 0.95, 1., crate::look::Depth::Panel, window);
        div()
            .size_full()
            .flex()
            .justify_end()
            .map(|d| surface::by_the_bar(d, MARGIN))
            .pr(px(MARGIN))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ACTIONS, Choosing, EARLIER, Esc, Then, escape, label, letter, letter_for, own_wake, question, shown_for};

    #[test]
    fn sleep_waits_for_the_lock_and_the_dark_within_loginds_time() {
        // Past InhibitDelayMaxSec=10 logind sleeps regardless.
        assert!(super::SLEEP_LOCK_WAIT + super::DARKENING < std::time::Duration::from_secs(10));
    }

    #[test]
    fn a_wake_of_namios_sleeps_own_leaves_the_screen_dark() {
        assert_eq!(own_wake("1 1000\n", 1002), Some(true));
        assert_eq!(own_wake("0 1000\n", 1001), Some(false));
        assert_eq!(own_wake("1 1000\n", 1100), None);
        assert_eq!(own_wake("", 1000), None);
        assert_eq!(own_wake("1 soon", 1000), None);
    }

    #[test]
    fn the_choices_in_a_macs_order() {
        let names: Vec<String> = shown_for("Ada Lovelace", false).into_iter().map(|(_, l)| l).collect();
        assert_eq!(names, ["Sleep", "Restart…", "Shut Down…", "Lock Screen", "Log Out Ada Lovelace…"]);
        let names: Vec<String> = shown_for("Ada Lovelace", true).into_iter().map(|(_, l)| l).collect();
        assert_eq!(names, ["Sleep", "Restart…", "Restart to an Earlier Version…", "Shut Down…", "Lock Screen", "Log Out Ada Lovelace…"]);
        let mut actions: Vec<usize> = shown_for("", true).into_iter().map(|(a, _)| a).collect();
        actions.sort();
        assert_eq!(actions, [0, 1, 2, 3, 4, 5]);
        assert_eq!(label(2, ""), "Log Out…");
    }

    #[test]
    fn a_components_choices_are_these() {
        for (id, (name, ..)) in super::IDS.iter().zip(ACTIONS) {
            assert!(name.to_lowercase().replace(' ', "-").contains(id), "{id}: {name}");
        }
        assert!(ACTIONS.iter().all(|a| crate::component_tree::ICONS.contains(&a.1)));
        // What a component can't do without the question.
        let asks: Vec<&str> = super::IDS.iter().zip(ACTIONS).filter(|(_, a)| a.3).map(|(id, _)| *id).collect();
        assert_eq!(asks, ["log-out", "restart", "shut-down"]);
    }

    #[test]
    fn what_asks_says_so() {
        for (action, (name, ..)) in ACTIONS.iter().enumerate() {
            assert_eq!(label(action, "Ada").ends_with('…'), ACTIONS[action].3 || action == EARLIER, "{name}");
        }
        assert_eq!(question(3), ("Restart now?", "Open apps will quit and the computer will restart.", "Restart"));
        assert_eq!(question(4).2, "Shut Down");
        assert_eq!(question(2).2, "Log Out");
    }

    #[test]
    fn sleep_and_lock_at_once_the_rest_ask_first() {
        let mut c = Choosing::default();
        assert_eq!(c.press(1), Then::Runs);
        assert_eq!(c.press(0), Then::Runs);
        assert_eq!(c.press(EARLIER), Then::Runs);
        assert_eq!(c.asking, None);
        for action in [2, 3, 4] {
            let mut c = Choosing::default();
            assert_eq!(c.press(action), Then::Asks);
            assert_eq!(c.asking, Some(action));
            assert_eq!(c.press(action), Then::Runs);
            assert_eq!(c.asking, None);
        }
    }

    #[test]
    fn another_choice_while_one_asks() {
        let mut c = Choosing { asking: Some(3) };
        assert_eq!(c.press(4), Then::Asks);
        assert_eq!(c.asking, Some(4));
        assert_eq!(c.press(1), Then::Runs);
        assert_eq!(c.asking, None);
    }

    #[test]
    fn esc_cancels_the_question_before_it_closes() {
        let mut c = Choosing::default();
        assert_eq!(escape(&c), Esc::Close);
        c.press(3);
        assert_eq!(escape(&c), Esc::Cancel);
        assert_eq!(c.cancel(), Some(3));
        assert_eq!(escape(&c), Esc::Close);
        assert_eq!(c.cancel(), None);
    }

    #[test]
    fn the_old_letters_still_choose() {
        assert_eq!(letter("l"), Some(0));
        assert_eq!(letter("s"), Some(1));
        assert_eq!(letter("x"), Some(2));
        assert_eq!(letter("r"), Some(3));
        assert_eq!(letter("p"), Some(4));
        assert_eq!(letter("q"), None);
        assert_eq!(letter_for("e", true), Some(EARLIER));
        assert_eq!(letter_for("e", false), None);
        assert_eq!(letter_for("r", false), Some(3));
    }
}

