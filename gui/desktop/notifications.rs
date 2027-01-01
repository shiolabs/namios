//! Notification server (org.freedesktop.Notifications): corner cards that expire into the
//! bell's list, grouped by app. Corner cards spring in and out and can be swiped away.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Entity, FontWeight, Global, MouseButton, RenderImage, SharedString, TextRun, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, font, img, point, rgb, size,
};
use crate::look::px;
use zbus::blocking::Connection;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;

use crate::look::{Stop, color, text};
use crate::motion::{self, Sprung};
use crate::icons;

const PATH: &str = "/org/freedesktop/Notifications";
const NAME: &str = "org.freedesktop.Notifications";
const WIDTH: f32 = 380.;
const MARGIN: f32 = 8.;
const SHOWN: usize = 4;
const SHADOW: f32 = 24.;
const LINE: f32 = 20.;
const SMALL_LINE: f32 = 16.;
const PADDING: f32 = 12.;
const PICTURE: f32 = 40.;
const BUTTONS: f32 = 38.;
const EMPTY: f32 = 132.;
/// Distance, or projected throw distance.
const SWIPED: f32 = 140.;
/// After the pointer leaves it.
const HELD: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub enum Picture {
    File(PathBuf),
    Pixels(Arc<RenderImage>),
}

#[derive(Clone)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    /// (key, label); "default" is invoked by clicking the card.
    pub actions: Vec<(String, String)>,
    pub picture: Option<Picture>,
    pub critical: bool,
    /// The `desktop-entry` hint: which app a click with no action opens.
    entry: Option<String>,
    /// None: list only.
    until: Option<Instant>,
    transient: bool,
    /// Unix seconds; 0 if unknown.
    at: i64,
}

/// No app sends it.
const LIST_ONLY: i32 = i32::MIN;

enum Heard {
    Notify(Box<Note>, i32),
    Close(u32),
}

enum Say {
    Closed(u32, u32),
    Action(u32, String),
    Keep(String),
}

struct Server {
    next: AtomicU32,
    heard: mpsc::UnboundedSender<Heard>,
}

/// The body markup the spec allows (b, i, u, a, img, br) is taken out; any other `<` is text,
/// as in "a < b" from an app that sends plain text.
fn plain(text: &str) -> String {
    const TAGS: [&str; 6] = ["b", "i", "u", "a", "img", "br"];
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name: String = after.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
        match after.find('>') {
            Some(close) if TAGS.contains(&name.as_str()) => rest = &after[close + 1..],
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Signals are trusted only from the real service's unique name, never from spoofing senders.
#[derive(Default)]
pub struct ServerName(Option<String>);

impl ServerName {
    /// On a mismatch, looks the owner up again: the service may have restarted.
    pub fn sent(&mut self, sender: Option<&str>, look_up: impl FnOnce() -> Option<String>) -> bool {
        let Some(sender) = sender else { return false };
        if self.0.as_deref() == Some(sender) {
            return true;
        }
        self.0 = look_up();
        self.0.as_deref() == Some(sender)
    }
}

pub fn server_owner(conn: &Connection) -> Option<String> {
    let name = zbus::names::BusName::try_from(NAME).ok()?;
    zbus::blocking::fdo::DBusProxy::new(conn).ok()?.get_name_owner(name).ok().map(|o| o.to_string())
}

const PICTURE_MOST: usize = 1024;
/// The oldest are dropped first.
const KEPT_MOST: usize = 200;

fn picture_of_hint(value: &OwnedValue) -> Option<Picture> {
    let (w, h, stride, alpha, _, channels, pixels) = <(i32, i32, i32, bool, i32, i32, Vec<u8>)>::try_from(value.try_clone().ok()?).ok()?;
    let (w, h, bgra) = bgra_of(w, h, stride, alpha, channels, &pixels)?;
    let buffer = image::RgbaImage::from_raw(w, h, bgra)?;
    Some(Picture::Pixels(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))))
}

/// None unless the size, channels, stride and row bytes are all valid.
fn bgra_of(w: i32, h: i32, stride: i32, alpha: bool, channels: i32, pixels: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h, stride, channels) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?, usize::try_from(stride).ok()?, usize::try_from(channels).ok()?);
    if w == 0 || h == 0 || w > PICTURE_MOST || h > PICTURE_MOST || !matches!(channels, 3 | 4) || (alpha && channels < 4) {
        return None;
    }
    let row_len = w.checked_mul(channels)?;
    let needed = stride.checked_mul(h - 1)?.checked_add(row_len)?;
    if stride < row_len || pixels.len() < needed {
        return None;
    }
    let mut bgra = Vec::with_capacity(w.checked_mul(h)?.checked_mul(4)?);
    for y in 0..h {
        let row = &pixels[y * stride..y * stride + row_len];
        for p in row.chunks_exact(channels) {
            bgra.extend_from_slice(&[p[2], p[1], p[0], if alpha { p[3] } else { 255 }]);
        }
    }
    Some((w as u32, h as u32, bgra))
}

fn icon_named(name: &str) -> Option<Picture> {
    let name = name.strip_prefix("file://").unwrap_or(name);
    crate::apps::tray_icon(name, "").map(Picture::File)
}

/// The screenshot niri tells of: its file is the image-path hint since niri 26.12, the icon before.
fn shot_of(icon: &str, hints: &HashMap<String, OwnedValue>) -> Option<String> {
    let hint = hints.get("image-path").and_then(|v| <&str>::try_from(v).ok());
    hint.into_iter().chain([icon]).find_map(|f| f.strip_prefix("file://")).map(crate::capture::unescape)
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&str> {
        vec!["actions", "body", "body-markup", "icon-static", "persistence"]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(&self, app_name: &str, replaces_id: u32, app_icon: &str, summary: &str, body: &str, actions: Vec<String>, hints: HashMap<String, OwnedValue>, expire_timeout: i32) -> u32 {
        let id = if replaces_id != 0 { replaces_id } else { self.next.fetch_add(1, Ordering::Relaxed) };
        let wanted = crate::settings::read();
        if wanted.notifications_off.iter().any(|a| a.eq_ignore_ascii_case(app_name)) {
            return id;
        }
        // niri's screenshot already shows a corner preview: list only, silently.
        let shot = if app_name == "niri" { shot_of(app_icon, &hints) } else { None };
        if shot.as_deref().is_some_and(|p| crate::api::quiet_shot(Some(p))) {
            return id;
        }
        let in_list_only = shot.is_some_and(|p| crate::capture::shown_instead(&p, &wanted)) || hints.get("x-nami-list-only").and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
        let text = |key: &str| hints.get(key).and_then(|v| <&str>::try_from(v).ok()).map(str::to_string);
        let picture = hints.get("image-data").or_else(|| hints.get("image_data")).and_then(picture_of_hint)
            .or_else(|| text("image-path").or_else(|| text("image_path")).and_then(|p| icon_named(&p)))
            .or_else(|| (!app_icon.is_empty()).then(|| icon_named(app_icon)).flatten())
            .or_else(|| text("desktop-entry").and_then(|d| icon_named(&d)))
            .or_else(|| icon_named(&app_name.to_lowercase()));
        let urgency = hints.get("urgency").and_then(|v| u8::try_from(v).ok()).unwrap_or(1);
        let note = Note {
            id,
            app: app_name.to_string(),
            // The summary is never markup.
            summary: summary.to_string(),
            body: plain(body).split_whitespace().collect::<Vec<_>>().join(" "),
            actions: actions.chunks_exact(2).map(|a| (a[0].clone(), a[1].clone())).collect(),
            picture,
            critical: urgency == 2,
            entry: text("desktop-entry"),
            until: None,
            // Keep niri's transient screenshot notifications: the corner preview goes away.
            transient: !in_list_only && hints.get("transient").and_then(|v| bool::try_from(v).ok()).unwrap_or(false),
            at: seconds_now(),
        };
        // No sound for replacements (progress, next track) or `suppress-sound`.
        let hushed = crate::focus::current(&wanted).is_some();
        let new = replaces_id == 0 && !hints.get("suppress-sound").and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
        if new && !note.transient && !in_list_only && wanted.play_effects && wanted.sound_effects && !hushed {
            crate::sounds::play_file(crate::sounds::Effect::Alert, wanted.alert.clone());
        }
        let _ = self.heard.unbounded_send(Heard::Notify(Box::new(note), if in_list_only { LIST_ONLY } else { expire_timeout }));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.heard.unbounded_send(Heard::Close(id));
    }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("nami-desktop", "nami", "1", "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;
}

/// Returns incoming notifications, a sender for the desktop's own, and outgoing signals.
fn serve() -> (mpsc::UnboundedReceiver<Heard>, mpsc::UnboundedSender<Heard>, Sender<Say>) {
    let (heard, receive) = mpsc::unbounded();
    let ours = heard.clone();
    let (say, said) = channel();
    std::thread::spawn(move || {
        let run = || -> zbus::Result<()> {
            let conn = zbus::blocking::connection::Builder::session()?.serve_at(PATH, Server { next: AtomicU32::new(1), heard })?.build()?;
            conn.request_name_with_flags(NAME, zbus::fdo::RequestNameFlags::ReplaceExisting.into())?;
            for what in said {
                let said = match what {
                    Say::Keep(text) => {
                        write_kept(&text);
                        Ok(())
                    }
                    Say::Closed(id, reason) => conn.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(id, reason)),
                    Say::Action(id, key) => conn.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, key.as_str())),
                };
                if let Err(e) = said {
                    eprintln!("nami-desktop: couldn't say what happened to a notification: {e}");
                }
            }
            Ok(())
        };
        if let Err(e) = run() {
            eprintln!("nami-desktop: no notifications: {e}");
        }
    });
    (receive, ours, say)
}

pub struct Notes {
    pub list: Vec<Note>,
    pub unread: bool,
    pub quiet: bool,
    /// Also sets `quiet`.
    pub focus: Option<crate::focus::Focus>,
    say: Sender<Say>,
    corner: Option<WindowHandle<Corner>>,
    /// Pointer over the corner: cards don't expire.
    held: bool,
    opened: HashSet<String>,
}

pub struct Shared(pub Entity<Notes>);
impl Global for Shared {}

fn kept_file() -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".local/state/nami/notifications.json"))
}

/// Actions aren't restored: the app that offered them is gone.
fn kept() -> Vec<Note> {
    let text = kept_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let list: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let word = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    list.as_array().into_iter().flatten().enumerate().map(|(i, n)| Note {
        id: u32::MAX - i as u32,
        app: word(n, "app"),
        summary: word(n, "summary"),
        body: word(n, "body"),
        actions: Vec::new(),
        picture: n["icon"].as_str().map(|p| Picture::File(p.into())),
        critical: false,
        entry: None,
        until: None,
        transient: false,
        at: n["at"].as_i64().unwrap_or(0),
    }).collect()
}

fn kept_text(list: &[Note]) -> String {
    // Action buttons only mean something while the app waits.
    let notes: Vec<serde_json::Value> = list.iter().filter(|n| !n.transient && n.actions.iter().all(|(k, _)| k == "default")).take(100).map(|n| {
        let icon = match &n.picture {
            Some(Picture::File(path)) => path.to_str(),
            _ => None,
        };
        serde_json::json!({"app": n.app, "summary": n.summary, "body": n.body, "at": n.at, "icon": icon})
    }).collect();
    serde_json::Value::from(notes).to_string()
}

fn write_kept(text: &str) {
    let Some(file) = kept_file() else { return };
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(&file));
    let _ = std::fs::write(file, text);
}

fn seconds_now() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) }
}

fn when(at: i64, now: i64, clock: &str) -> String {
    if at <= 0 {
        return String::new();
    }
    let ago = now - at;
    if ago < 60 {
        return "now".into();
    }
    if ago < 3600 {
        return format!("{} min", ago / 60);
    }
    let day = |t: i64| (t + crate::system::local(t).tm_gmtoff).div_euclid(86400);
    let tm = crate::system::local(at);
    match day(now) - day(at) {
        0 => crate::system::clock_of(&tm, clock, false),
        1 => "Yesterday".into(),
        2..=6 => crate::system::strftime(c"%A", &tm),
        _ => crate::system::strftime(crate::system::dated(c"%-d %b", c"%b %-d"), &tm),
    }
}

fn by_app(list: &[Note]) -> Vec<(String, Vec<&Note>)> {
    let mut groups: Vec<(String, Vec<&Note>)> = Vec::new();
    for note in list {
        match groups.iter_mut().find(|(app, _)| *app == note.app) {
            Some((_, notes)) => notes.push(note),
            None => groups.push((note.app.clone(), vec![note])),
        }
    }
    groups
}

struct Ours(mpsc::UnboundedSender<Heard>);
impl Global for Ours {}

/// Handled like an app's, including Focus rules and the per-app off switch.
pub fn post(app: &str, summary: String, body: String, picture: Option<PathBuf>, cx: &mut App) {
    static NEXT: AtomicU32 = AtomicU32::new(0x7000_0000);
    let Some(ours) = cx.try_global::<Ours>().map(|o| o.0.clone()) else { return };
    let wanted = crate::settings::read();
    if wanted.notifications_off.iter().any(|a| a.eq_ignore_ascii_case(app)) {
        return;
    }
    if wanted.play_effects && wanted.sound_effects && crate::focus::current(&wanted).is_none() {
        crate::sounds::play_file(crate::sounds::Effect::Alert, wanted.alert.clone());
    }
    let note = Note { id: NEXT.fetch_add(1, Ordering::Relaxed), app: app.to_string(), summary, body, actions: Vec::new(), picture: picture.map(Picture::File), critical: false, entry: None, until: None, transient: false, at: seconds_now() };
    let _ = ours.unbounded_send(Heard::Notify(Box::new(note), -1));
}

pub fn start(cx: &mut App) {
    let (mut heard, ours, say) = serve();
    cx.set_global(Ours(ours));
    let notes = cx.new(|_| Notes { list: kept(), unread: false, quiet: false, focus: None, say, corner: None, held: false, opened: HashSet::new() });
    cx.set_global(Shared(notes.clone()));
    let hearing = notes.clone();
    // A new notification may expire sooner.
    let (poke, mut poked) = futures::channel::mpsc::unbounded::<()>();
    cx.spawn(async move |cx| {
        while let Some(what) = heard.next().await {
            let peek = match &what {
                Heard::Notify(note, timeout) if *timeout != LIST_ONLY && !note.transient => Some((note.app.clone(), note.summary.clone(), note.picture.clone(), note.critical)),
                _ => None,
            };
            let _ = cx.update(|cx| {
                hearing.update(cx, |notes, cx| notes.heard(what, cx));
                if let Some((app, summary, picture, critical)) = peek
                    && (critical || !hearing.read(cx).quiet)
                {
                    crate::island::note(app, summary, picture, cx);
                }
                sync_corner(&hearing, cx);
            });
            let _ = poke.unbounded_send(());
        }
    })
    .detach();
    // Sleep until the next deadline (max 60 s), not polling.
    let ageing = notes;
    cx.spawn(async move |cx| {
        let mut hearing = true;
        loop {
            let next = cx.update(|cx| ageing.read(cx).list.iter().filter_map(|n| n.until).min());
            let wait = next.map_or(Duration::from_secs(60), |at| at.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(50), Duration::from_secs(60)));
            let timer = cx.background_executor().timer(wait);
            if hearing {
                if let futures::future::Either::Right((None, _)) = futures::future::select(std::pin::pin!(timer), poked.next()).await {
                    hearing = false;
                }
            } else {
                timer.await;
            }
            let _ = cx.update(|cx| {
                ageing.update(cx, |notes, cx| notes.age(cx));
                sync_corner(&ageing, cx);
            });
        }
    })
    .detach();
}

impl Notes {
    fn heard(&mut self, what: Heard, cx: &mut Context<Self>) {
        let usual = cx.global::<crate::settings::Now>().0.read(cx).seconds;
        match what {
            Heard::Notify(note, timeout) => {
                let mut note = *note;
                let wait = match timeout {
                    0 => None,
                    t if t > 0 => Some(Duration::from_millis(t as u64)),
                    _ => (!note.critical).then_some(Duration::from_secs(usual)),
                };
                // A None `wait` lasts until dismissed.
                note.until = if timeout == LIST_ONLY || (self.quiet && !note.critical) { None } else { Some(wait.map_or_else(far_off, |w| Instant::now() + w)) };
                self.unread |= !note.transient;
                match self.list.iter_mut().find(|n| n.id == note.id) {
                    Some(old) => *old = note,
                    None => self.list.insert(0, note),
                }
                // Reason 3: closed by the server.
                for gone in self.list.drain(KEPT_MOST.min(self.list.len())..) {
                    let _ = self.say.send(Say::Closed(gone.id, 3));
                }
            }
            Heard::Close(id) => {
                self.list.retain(|n| n.id != id);
                let _ = self.say.send(Say::Closed(id, 3));
            }
        }
        self.keep();
        cx.notify();
    }

    fn keep(&self) {
        let _ = self.say.send(Say::Keep(kept_text(&self.list)));
    }

    fn age(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let mut changed = false;
        let say = self.say.clone();
        let held = self.held;
        self.list.retain_mut(|n| {
            if held {
                n.until = n.until.map(|until| until.max(now + HELD));
            }
            if n.until.is_some_and(|until| until <= now) {
                n.until = None;
                changed = true;
                if n.transient {
                    let _ = say.send(Say::Closed(n.id, 1));
                    return false;
                }
            }
            true
        });
        if changed {
            cx.notify();
        }
    }

    /// For components, newest first: all, or those shown as they arrive.
    pub fn told(&self, new: bool) -> serde_json::Value {
        let all: Vec<&Note> = if new { self.showing() } else { self.list.iter().collect() };
        all.into_iter().map(|n| {
            let icon = match &n.picture {
                Some(Picture::File(path)) if path.is_file() => Some(format!("note:{}", path.display())),
                _ => n.entry.as_deref().map(|e| format!("app:{}", e.trim_end_matches(".desktop"))),
            };
            let buttons: Vec<_> = n.actions.iter().filter(|(k, _)| k != "default").map(|(k, l)| serde_json::json!({ "key": k, "label": l })).collect();
            serde_json::json!({ "id": n.id.to_string(), "app": n.app, "title": n.summary, "text": n.body, "urgent": n.critical, "buttons": buttons, "time": Some(n.at).filter(|at| *at > 0), "icon": icon })
        }).collect()
    }

    pub fn pictures(&self) -> Vec<PathBuf> {
        self.list.iter().filter_map(|n| match &n.picture { Some(Picture::File(p)) => Some(p.clone()), _ => None }).collect()
    }

    /// As a press on its banner.
    pub fn open(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(n) = self.list.iter().find(|n| n.id == id) else { return };
        if n.actions.iter().any(|(k, _)| k == "default") { self.act(id, "default".into(), cx) } else { self.open_app(id, cx) }
    }

    /// One of its own buttons.
    pub fn press(&mut self, id: u32, key: &str, cx: &mut Context<Self>) {
        if self.list.iter().any(|n| n.id == id && n.actions.iter().any(|(k, _)| k == key)) {
            self.act(id, key.into(), cx);
        }
    }

    /// The pointer is over them: none goes while it is.
    pub fn hold(&mut self, over: bool) {
        self.held = over;
    }

    pub fn dismiss(&mut self, id: u32, cx: &mut Context<Self>) {
        if !self.list.iter().any(|n| n.id == id) {
            return;
        }
        self.list.retain(|n| n.id != id);
        self.keep();
        let _ = self.say.send(Say::Closed(id, 2));
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        for n in self.list.drain(..) {
            let _ = self.say.send(Say::Closed(n.id, 2));
        }
        self.keep();
        cx.notify();
    }

    fn clear_app(&mut self, app: &str, cx: &mut Context<Self>) {
        let say = self.say.clone();
        self.list.retain(|n| {
            if n.app == app {
                let _ = say.send(Say::Closed(n.id, 2));
            }
            n.app != app
        });
        self.opened.remove(app);
        self.keep();
        cx.notify();
    }

    /// A click on a notification with no default action opens its app (the Dock's way: its
    /// window if there is one), then dismisses it.
    fn open_app(&mut self, id: u32, cx: &mut Context<Self>) {
        if let Some(note) = self.list.iter().find(|n| n.id == id) {
            let (entry, app) = (note.entry.clone(), note.app.clone());
            std::thread::spawn(move || open_app_of(entry.as_deref(), &app));
        }
        self.dismiss(id, cx);
    }

    fn act(&mut self, id: u32, key: String, cx: &mut Context<Self>) {
        let _ = self.say.send(Say::Action(id, key));
        self.dismiss(id, cx);
    }

    fn showing(&self) -> Vec<&Note> {
        self.list.iter().filter(|n| n.until.is_some()).take(SHOWN).collect()
    }
}

/// The app by its desktop entry, else by its name; off the UI thread (reads every .desktop file).
fn open_app_of(entry: Option<&str>, app: &str) {
    let entry = entry.map(|e| e.trim_end_matches(".desktop").to_string());
    let all = crate::apps::all();
    let found = all
        .iter()
        .find(|e| entry.as_deref().is_some_and(|d| e.id.trim_end_matches(".desktop").eq_ignore_ascii_case(d)))
        .or_else(|| (!app.is_empty()).then(|| all.iter().find(|e| e.name.eq_ignore_ascii_case(app) || e.id.trim_end_matches(".desktop").eq_ignore_ascii_case(app))).flatten());
    let Some(found) = found else { return };
    let id = found.id.trim_end_matches(".desktop").to_lowercase();
    let windows = crate::niri::windows();
    let open = windows.as_array().into_iter().flatten().find(|w| w["app_id"].as_str().is_some_and(|a| a.to_lowercase() == id)).and_then(|w| w["id"].as_u64());
    match open {
        Some(w) => crate::niri::focus_window(w),
        None => crate::apps::start(found),
    }
}

/// For tests/vm-quick.sh; the corner window persists while empty, so its existence isn't a signal.
fn note_corner(showing: usize) {
    static SAID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
    if SAID.swap(showing, std::sync::atomic::Ordering::Relaxed) == showing {
        return;
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-corner"), format!("showing={showing}\n"));
    }
}

fn far_off() -> Instant {
    Instant::now() + Duration::from_secs(60 * 60 * 24 * 365)
}

/// Never shorter than the picture.
fn card_height(body_lines: u32, buttons: bool) -> f32 {
    let lines = (SMALL_LINE + LINE * (1 + body_lines) as f32).max(PICTURE);
    PADDING * 2. + 2. + lines + if buttons { BUTTONS } else { 0. }
}

fn body_lines(note: &Note, window: &Window) -> u32 {
    if note.body.is_empty() {
        return 0;
    }
    let run = TextRun { len: note.body.len(), font: font(crate::look::font()), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
    let wide = f32::from(window.text_system().shape_line(SharedString::from(note.body.clone()), px(text::BODY), &[run], None).width) / crate::look::scale();
    if wide > WIDTH - PADDING * 2. - 2. - PICTURE - 10. { 2 } else { 1 }
}

struct Popup {
    note: Note,
    /// 0 = off-screen, 1 = in place; a reversal continues from the current position.
    along: Sprung,
    leaving: bool,
    aside: Sprung,
    /// Can't come back.
    thrown: bool,
}

impl Popup {
    fn gone(&self) -> bool {
        self.leaving && self.along.settled() && self.along.now <= 0.
    }
}

fn reconcile(popups: &mut Vec<Popup>, showing: &[&Note]) {
    for popup in popups.iter_mut() {
        match showing.iter().find(|n| n.id == popup.note.id) {
            Some(note) if !popup.thrown => {
                popup.note = (*note).clone();
                popup.leaving = false;
                popup.along.aim(1.);
            }
            _ => {
                popup.leaving = true;
                popup.along.aim(0.);
            }
        }
    }
    popups.retain(|p| !p.gone());
    for (i, note) in showing.iter().enumerate().rev() {
        if !popups.iter().any(|p| p.note.id == note.id) {
            let before = showing.get(i + 1).and_then(|next| popups.iter().position(|p| p.note.id == next.id)).unwrap_or(popups.len());
            // Starting from rest looked like lag.
            let mut along = Sprung::at(0.);
            along.throw(0., ARRIVING, 1.);
            popups.insert(before, Popup { note: (*note).clone(), along, leaving: false, aside: Sprung::at(0.), thrown: false });
        }
    }
}

/// `motion::OPEN`'s natural frequency, so it settles without overshoot.
const ARRIVING: f32 = 2. * std::f32::consts::PI / 0.35;

/// A component began to draw them, or stopped.
pub fn drawn_by_another(cx: &mut App) {
    let Some(notes) = cx.try_global::<Shared>().map(|n| n.0.clone()) else { return };
    notes.update(cx, |n, cx| {
        n.held = false;
        cx.notify();
    });
    sync_corner(&notes, cx);
}

/// Stays open while empty: opening a surface takes a moment.
fn sync_corner(notes: &Entity<Notes>, cx: &mut App) {
    note_corner(notes.read(cx).showing().len());
    if notes.read(cx).showing().is_empty() || crate::component_screen::in_place_of_notifications(cx) {
        return;
    }
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    if let Some(window) = notes.read(cx).corner {
        let on = window.update(cx, |_, window, cx| window.display(cx).map(|d| d.id()));
        match on {
            Ok(Some(id)) if id != display.id() => {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            Ok(_) => return,
            Err(_) => {}
        }
    }
    // Only the cards take input and blur.
    let tall = (card_height(2, true) + MARGIN) * SHOWN as f32 + MARGIN;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(display.bounds().origin, size(px(WIDTH + MARGIN + SHADOW), px(tall))))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:notifications".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::RIGHT,
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let notes2 = notes.clone();
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        cx.new(|cx| {
            cx.observe(&notes2, |_, _, cx| cx.notify()).detach();
            Corner { notes: notes2, popups: Vec::new(), frame: None, drag: None }
        })
    });
    notes.update(cx, |n, _| n.corner = opened.ok());
}

fn picture(note: &Note, size_px: f32) -> impl IntoElement {
    let bell = move || div().size(px(size_px)).rounded(crate::look::round(crate::look::shape::CONTROL)).bg(color::round_off()).flex().items_center().justify_center().child(icons::glyph("bell", size_px * 0.5, color::muted())).into_any_element();
    div().size(px(size_px)).flex().flex_none().items_center().justify_center().child(match &note.picture {
        // Missing file (an app's old icon after an update): fall back to the bell.
        Some(Picture::File(path)) => img(crate::pictures::sharp(path, size_px)).size(px(size_px)).with_fallback(bell).into_any_element(),
        Some(Picture::Pixels(image)) => img(image.clone()).size(px(size_px)).rounded(crate::look::round(crate::look::shape::ROW)).into_any_element(),
        None => bell(),
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Pressed {
    /// Invokes the default action, else dismisses.
    Corner,
    /// Invokes the default action, else nothing.
    List,
    /// Click expands it; close clears the whole app.
    Stack,
}

fn by_keys(el: gpui::Stateful<gpui::Div>, keys: Option<&ListKeys>, press: impl Fn(&mut App) + 'static, cx: &App) -> gpui::Stateful<gpui::Div> {
    let Some(keys) = keys else { return el };
    let root = keys.root.clone();
    el.stop_in(&keys.scroll, cx).on_click(move |e, window, cx| {
        if e.is_keyboard() {
            press(cx);
            window.focus(&root, cx);
        }
    })
}

fn note_menu(id: u32, app: &str, notes: &Entity<Notes>, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
    use crate::menu::Entry;
    const CLEAR: i32 = 1;
    const CLEAR_APP: i32 = 2;
    const OFF: i32 = 3;
    const SETTINGS: i32 = 4;
    let named = if app.is_empty() { None } else { Some(app.to_string()) };
    let theirs = named.as_ref().map_or(0, |a| notes.read(cx).list.iter().filter(|n| &n.app == a).count());
    let mut entries = vec![Entry::new(CLEAR, "Clear")];
    if let Some(app) = &named {
        if theirs > 1 {
            entries.push(Entry::new(CLEAR_APP, format!("Clear All from {app}")));
        }
        entries.push(Entry::line());
        entries.push(Entry::new(OFF, format!("Turn Off Notifications from {app}")));
    }
    entries.push(Entry::line());
    entries.push(Entry::new(SETTINGS, "Notification Settings…"));
    let (notes, app) = (notes.clone(), app.to_string());
    let anchor = gpui::Bounds::new(at, gpui::size(gpui::px(1.), gpui::px(1.)));
    crate::menu::open(window.window_handle(), anchor, crate::menu::Place::Below, entries, std::rc::Rc::new(move |chosen, cx| match chosen {
        CLEAR => notes.update(cx, |n, cx| n.dismiss(id, cx)),
        CLEAR_APP => notes.update(cx, |n, cx| n.clear_app(&app, cx)),
        OFF => {
            let mut off = crate::settings::read().notifications_off;
            if !off.iter().any(|a| a.eq_ignore_ascii_case(&app)) {
                off.push(app.clone());
            }
            crate::settings::set(&["namios", "notifications", "off"], serde_json::json!(off));
            notes.update(cx, |n, cx| n.clear_app(&app, cx));
        }
        SETTINGS => crate::niri::open_settings("notifications"),
        _ => {}
    }), cx);
}

#[derive(Clone)]
struct ListKeys {
    root: gpui::FocusHandle,
    scroll: gpui::ScrollHandle,
}

/// `more`: notes stacked under it.
fn card(note: &Note, notes: &Entity<Notes>, pressed: Pressed, more: usize, time: Option<String>, keys: Option<&ListKeys>, cx: &App) -> gpui::Stateful<gpui::Div> {
    let id = note.id;
    let (close, press) = (notes.clone(), notes.clone());
    let has_default = note.actions.iter().any(|(k, _)| k == "default");
    let (app, press_app) = (note.app.clone(), note.app.clone());
    let buttons: Vec<_> = note.actions.iter().filter(|(k, _)| k != "default").enumerate().map(|(i, (key, label))| {
        let (key, notes) = (key.clone(), notes.clone());
        let (key_again, notes_again) = (key.clone(), notes.clone());
        by_keys(div()
            .id(("action", (id as u64) << 8 | i as u64))
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .flex()
            .items_center()
            .justify_center()
            // Kept light enough for AA text contrast on a frosted card (checked in look's tests).
            .rounded(crate::look::round(crate::look::shape::ROW))
            .bg(crate::surface::well(0x14))
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(text::CALLOUT))
            .cursor_pointer()
            .hover(|s| s.bg(crate::surface::well(0x24)))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                let key = key.clone();
                notes.update(cx, |n, cx| n.act(id, key, cx));
            })
            .child(div().min_w_0().px(px(8.)).child(crate::tip::cut(label.clone()))), keys, move |cx| notes_again.update(cx, |n, cx| n.act(id, key_again.clone(), cx)), cx)
    }).collect();
    let group: SharedString = format!("note-{id}").into();
    let (press_keys, close_keys, delete) = (notes.clone(), notes.clone(), notes.clone());
    let (app_keys, app_close, app_delete) = (note.app.clone(), note.app.clone(), note.app.clone());
    let root = keys.map(|k| k.root.clone());
    // List cards are solid so stacked cards beneath don't show through.
    let banner = pressed == Pressed::Corner;
    let whole = div()
        .id(("note", id as u64))
        .group(group.clone())
        .w_full()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.))
        .p(px(PADDING))
        .rounded(crate::look::round(crate::look::shape::MODULE))
        .border_1()
        .border_color(if note.critical { rgb(color::bad()) } else if banner { crate::look::glass_line() } else { color::module_line() })
        .when(!banner, |d| d.bg(rgb(color::module_solid())).shadow(crate::look::module_edge()))
        .line_height(px(LINE))
        .when(has_default || pressed != Pressed::List, |d| d.cursor_pointer())
        .on_mouse_down(MouseButton::Right, {
            let (notes, app) = (notes.clone(), note.app.clone());
            move |e, window, cx| {
                cx.stop_propagation();
                note_menu(id, &app, &notes, e.position, window, cx);
            }
        })
        // In the corner, the click is handled on release if it wasn't a swipe.
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            if pressed == Pressed::Corner {
                return;
            }
            press.update(cx, |n, cx| {
                if pressed == Pressed::Stack {
                    n.opened.insert(press_app.clone());
                    cx.notify();
                } else if has_default {
                    n.act(id, "default".into(), cx);
                } else {
                    n.open_app(id, cx);
                }
            });
        })
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(picture(note, PICTURE))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .relative()
                                .flex()
                                .gap(px(6.))
                                .text_size(px(text::META))
                                .line_height(px(SMALL_LINE))
                                .text_color(rgb(color::muted()))
                                .child(div().flex_1().min_w_0().child(crate::tip::cut(if note.app.is_empty() { "Notification".to_string() } else { note.app.clone() })))
                                .child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .gap(px(6.))
                                        .group_hover(group.clone(), |s| s.opacity(0.))
                                        .child([(more > 0).then(|| format!("{more} more")), time.filter(|t| !t.is_empty())].into_iter().flatten().collect::<Vec<_>>().join(" · ")),
                                )
                                .child(
                                    div().absolute().right(px(-6.)).top(px((SMALL_LINE - crate::surface::SMALL) / 2.)).child(
                                        by_keys(crate::surface::icon_button_look(("close", id as u64), "close", if pressed == Pressed::Stack { "Clear Stack" } else { "Close" })
                                            .opacity(0.)
                                            .group_hover(group, |s| s.opacity(1.))
                                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                                cx.stop_propagation();
                                                close.update(cx, |n, cx| if pressed == Pressed::Stack { n.clear_app(&app, cx) } else { n.dismiss(id, cx) });
                                            }), keys, move |cx| close_keys.update(cx, |n, cx| if pressed == Pressed::Stack { n.clear_app(&app_close, cx) } else { n.dismiss(id, cx) }), cx),
                                    ),
                                ),
                        )
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(note.summary.clone())))
                        .when(!note.body.is_empty(), |d| d.child(div().text_color(rgb(color::muted())).line_clamp(2).text_ellipsis().child(note.body.clone()))),
                ),
        )
        .when(!buttons.is_empty(), |d| d.child(div().flex().gap(px(6.)).children(buttons)));
    by_keys(whole, keys, move |cx| press_keys.update(cx, |n, cx| {
        if pressed == Pressed::Stack {
            n.opened.insert(app_keys.clone());
            cx.notify();
        } else if has_default {
            n.act(id, "default".into(), cx);
        } else {
            n.open_app(id, cx);
        }
    }), cx)
    .on_key_down(move |e: &gpui::KeyDownEvent, window, cx| {
        if let (Some(root), "delete" | "backspace") = (&root, e.keystroke.key.as_str()) {
            delete.update(cx, |n, cx| if pressed == Pressed::Stack { n.clear_app(&app_delete, cx) } else { n.dismiss(id, cx) });
            window.focus(root, cx);
        }
    })
}

pub struct Corner {
    notes: Entity<Notes>,
    popups: Vec<Popup>,
    frame: Option<Instant>,
    /// Becomes a swipe once it moves far enough sideways.
    drag: Option<(u32, motion::Track)>,
}

impl Corner {
    fn pressed(&mut self, id: u32, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let scale = crate::look::scale();
        let from = self.popups.iter().find(|p| p.note.id == id).map_or(0., |p| p.aside.now);
        self.drag = Some((id, motion::Track::new(f32::from(at.x) / scale, f32::from(at.y) / scale, from)));
        cx.notify();
    }

    fn dragged(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let scale = crate::look::scale();
        let Some((id, track)) = &mut self.drag else { return };
        let Some(x) = track.moved(f32::from(at.x) / scale, f32::from(at.y) / scale) else { return };
        if let Some(popup) = self.popups.iter_mut().find(|p| p.note.id == *id && !p.thrown) {
            popup.aside.hold(motion::banded(x, 0., f32::INFINITY, WIDTH));
            cx.notify();
        }
    }

    fn released(&mut self, cx: &mut Context<Self>) {
        let Some((id, track)) = self.drag.take() else { return };
        let Some(popup) = self.popups.iter_mut().find(|p| p.note.id == id) else { return };
        if !track.dragging() {
            if track.way.is_none() && !popup.thrown {
                self.notes.update(cx, |n, cx| n.open(id, cx));
            }
            return;
        }
        let (at, speed) = (popup.aside.now, track.speed());
        if motion::goes(at, speed, SWIPED) {
            popup.thrown = true;
            popup.aside.throw(at, speed.max(600.), WIDTH + MARGIN + SHADOW + 40.);
            self.notes.update(cx, |n, cx| n.dismiss(id, cx));
        } else {
            popup.aside.throw(at, speed, 0.);
        }
        self.frame = None;
        cx.notify();
    }
}

impl Render for Corner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = self.frame.map_or(0., |f| (now - f).as_secs_f32().min(0.05));
        self.frame = Some(now);
        let others = crate::component_screen::in_place_of_notifications(cx);
        reconcile(&mut self.popups, &if others { Vec::new() } else { self.notes.read(cx).showing() });
        if !others && self.popups.is_empty() && self.notes.read(cx).held {
            let notes = self.notes.clone();
            window.defer(cx, move |_, cx| notes.update(cx, |n, _| n.held = false));
        }
        let (still, fades) = (cx.reduce_motion(), motion::reduced());
        // Layout is in unscaled units.
        let width = f32::from(window.viewport_size().width) / crate::look::scale();
        let fill = crate::surface::panel_fill(cx);
        let full = WIDTH + MARGIN + SHADOW;
        let mut y = MARGIN;
        let mut region = Vec::new();
        let mut moving = false;
        let mut cards = Vec::new();
        let held = self.drag.as_ref().filter(|(_, t)| t.dragging()).map(|(id, _)| *id);
        for popup in &mut self.popups {
            if still {
                popup.along.snap();
                popup.aside.snap();
            }
            moving |= popup.along.step_within(if fades { motion::QUIET } else if popup.leaving { motion::CLOSE } else { motion::OPEN }, dt, 0.002);
            if held != Some(popup.note.id) {
                moving |= popup.aside.step(motion::THROWN, dt);
            }
            let along = popup.along.now.clamp(0., 1.);
            let (room, opacity, from_edge) = if fades { (if popup.leaving && along <= 0. { 0. } else { 1. }, along, 0.) } else { (along, 1., (1. - along) * full) };
            let aside = popup.aside.now + if popup.thrown { 0. } else { from_edge };
            let buttons = popup.note.actions.iter().any(|(k, _)| k != "default");
            let height = card_height(body_lines(&popup.note, window), buttons);
            if !popup.thrown {
                region.extend(crate::surface::rounded(Bounds::new(point(px(width - MARGIN - WIDTH + aside), px(y)), size(px(WIDTH), px(height))), crate::look::shape::MODULE));
            }
            y += (height + MARGIN) * room;
            let id = popup.note.id;
            cards.push(
                div()
                    .relative()
                    .flex_none()
                    .h(px((height + MARGIN) * room))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(aside))
                            .w(px(WIDTH))
                            .h(px(height))
                            .opacity(opacity)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.pressed(id, e.position, cx)))
                            .child(card(&popup.note, &self.notes, Pressed::Corner, 0, None, None, cx).h_full().bg(fill).shadow(crate::look::banner_shadow())),
                    )
                    .into_any_element(),
            );
        }
        if self.drag.is_some() {
            let me = cx.entity().downgrade();
            cards.push(
                gpui::canvas(|_, _, _| (), move |_, _, window, _| {
                    let (moved, up) = (me.clone(), me);
                    window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            let _ = moved.update(cx, |this, cx| this.dragged(e.position, cx));
                        }
                    });
                    window.on_mouse_event(move |e: &gpui::MouseUpEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Bubble && e.button == MouseButton::Left {
                            let _ = up.update(cx, |this, cx| this.released(cx));
                        }
                    });
                })
                .absolute()
                .size_0()
                .into_any_element(),
            );
        }
        if motion::frame_times() && moving {
            let alongs: Vec<String> = self.popups.iter().map(|p| format!("{:.3}", p.along.now)).collect();
            eprintln!("notes: {:5.1} ms since the last frame, made in {:.2} ms, along {}", dt * 1000., now.elapsed().as_secs_f32() * 1000., alongs.join(" "));
        }
        window.set_input_region(Some(&region));
        if moving {
            window.request_animation_frame();
        }
        let (held, left) = (self.notes.clone(), self.notes.clone());
        div()
            .id("corner")
            .size_full()
            .flex()
            .flex_col()
            .pt(px(MARGIN))
            .pl(px(SHADOW))
            .pr(px(MARGIN))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            // Real pointer movement only; gpui's hover state can be stale.
            .on_mouse_move(move |_, _, cx| held.update(cx, |n, _| n.held = true))
            .on_hover(move |over, _, cx| {
                if !*over {
                    left.update(cx, |n, _| n.held = false);
                }
            })
            .children(cards)
    }
}

pub struct List {
    notes: Entity<Notes>,
    focus: gpui::FocusHandle,
    scroll: gpui::ScrollHandle,
    grown: crate::surface::Grown,
    from_x: Option<f32>,
    /// So cards animate to new places (`restack`).
    places: std::rc::Rc<std::cell::RefCell<crate::restack::Places>>,
    drawn: HashMap<u32, (Note, usize)>,
    /// Drawn while they animate out.
    leaving: HashMap<gpui::SharedString, (Note, usize)>,
}

impl crate::surface::Grows for List {
    fn grown(&mut self) -> &mut crate::surface::Grown {
        &mut self.grown
    }
}

#[derive(Default)]
struct ListOpen(Option<WindowHandle<List>>);
impl Global for ListOpen {}

pub fn toggle_list(cx: &mut App, arrive: bool) {
    toggle_list_from(None, arrive, cx);
}

/// `x`: where in the bar it was pressed.
pub fn toggle_list_from(x: Option<f32>, arrive: bool, cx: &mut App) {
    let open = cx.default_global::<ListOpen>().0;
    if crate::surface::turn_again(open, cx) {
        return;
    }
    let notes = cx.global::<Shared>().0.clone();
    notes.update(cx, |n, cx| {
        n.unread = false;
        n.opened.clear();
        cx.notify();
    });
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    let outside = crate::surface::catch_outside(display.as_ref(), cx);
    let options = crate::surface::over_screen("notification-list", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::opened_over_screen(window, cx);
        cx.new(|cx: &mut Context<List>| {
            cx.observe(&notes, |_, _, cx| cx.notify()).detach();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            // Keeps relative times current.
            cx.spawn(async |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(30)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }).detach();
            let mut grown = crate::surface::Grown::new(arrive, cx);
            grown.outside = outside;
            List { notes, focus, scroll: gpui::ScrollHandle::new(), grown, from_x: x, places: crate::restack::Places::new(), drawn: HashMap::new(), leaving: HashMap::new() }
        })
    });
    let opened = opened.ok();
    crate::surface::caught_by(outside, opened, cx);
    cx.set_global(ListOpen(opened));
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = cx.global::<crate::settings::Now>().0.read(cx).bar.clock.clone();
        let keys = ListKeys { root: self.focus.clone(), scroll: self.scroll.clone() };
        let n = self.notes.read(cx);
        let quiet = n.quiet;
        let now = seconds_now();
        let time = |note: &Note| Some(when(note.at, now, &clock));
        let tile = rgb(color::module_solid());
        // A stack is keyed by its top note, which stays first when expanded.
        let key = |id: u32| gpui::SharedString::from(format!("note-{id}"));
        let mut moves = self.places.borrow_mut().begin(crate::restack::How::now(cx));
        let here: HashSet<u32> = n.list.iter().map(|n| n.id).collect();
        for (id, was) in std::mem::take(&mut self.drawn) {
            if !here.contains(&id) && self.places.borrow_mut().gone(&key(id)) {
                self.leaving.insert(key(id), was);
                moves = true;
            }
        }
        for (app, notes) in by_app(&n.list) {
            if notes.len() == 1 || !n.opened.contains(&app) {
                self.drawn.insert(notes[0].id, (notes[0].clone(), notes.len() - 1));
            } else {
                self.drawn.extend(notes.iter().map(|note| (note.id, ((*note).clone(), 0))));
            }
        }
        if n.list.is_empty() {
            self.places.borrow_mut().empty(EMPTY);
        }
        if moves {
            window.request_animation_frame();
        }
        let going: Vec<_> = self.places.borrow().going().map(|(k, y, aside, shown)| (k.clone(), y, aside, shown)).collect();
        self.leaving.retain(|k, (note, _)| !here.contains(&note.id) && going.iter().any(|(g, ..)| g == k));
        let ghosts: Vec<gpui::AnyElement> = going.iter().filter_map(|(k, y, aside, shown)| {
            let (note, more) = self.leaving.get(k)?;
            let face = card(note, &self.notes, if *more > 0 { Pressed::Stack } else { Pressed::List }, *more, time(note), None, cx);
            let face = if *more > 0 { stacked(face, *more, tile).into_any_element() } else { face.into_any_element() };
            Some(div().absolute().top(px(*y)).left(px(*aside)).w_full().opacity(*shown).child(face).child(div().absolute().top_0().left_0().size_full().occlude()).into_any_element())
        }).collect();
        let tall = self.places.borrow().height();
        let places = self.places.clone();
        let resized = self.places.clone();
        let view = cx.entity_id();
        let key = |note: &Note| key(note.id);
        let moving = |k: gpui::SharedString, from: Option<gpui::SharedString>, el: gpui::AnyElement| crate::restack::moving(k, from, &places, el).into_any_element();
        let groups: Vec<gpui::AnyElement> = by_app(&n.list).into_iter().map(|(app, notes)| {
            if notes.len() == 1 {
                return moving(key(notes[0]), None, card(notes[0], &self.notes, Pressed::List, 0, time(notes[0]), Some(&keys), cx).into_any_element());
            }
            if !n.opened.contains(&app) {
                let more = notes.len() - 1;
                let stack = stacked(card(notes[0], &self.notes, Pressed::Stack, more, time(notes[0]), Some(&keys), cx), more, tile);
                return moving(key(notes[0]), None, stack.into_any_element());
            }
            let top = key(notes[0]);
            let (folding, clearing) = (self.notes.clone(), self.notes.clone());
            let (fold_app, clear_app) = (app.clone(), app.clone());
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(6.))
                .child(moving(
                    format!("app-{app}").into(),
                    None,
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pl(px(4.))
                        .child(div().min_w_0().font_weight(FontWeight::MEDIUM).text_size(px(text::CALLOUT)).child(crate::tip::cut(if app.is_empty() { "Notification".to_string() } else { app.clone() })))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .gap(px(2.))
                                .child(small(format!("fold-{app}"), "Show Less", move |cx| folding.update(cx, |n, cx| {
                                    n.opened.remove(&fold_app);
                                    cx.notify();
                                }), cx))
                                .child(small(format!("clear-{app}"), "Clear", move |cx| clearing.update(cx, |n, cx| n.clear_app(&clear_app, cx)), cx)),
                        )
                        .into_any_element(),
                ))
                .children(notes.iter().map(|note| moving(key(note), (key(note) != top).then(|| top.clone()), card(note, &self.notes, Pressed::List, 0, time(note), Some(&keys), cx).into_any_element())))
                .into_any_element()
        }).collect();
        let clear = self.notes.clone();
        let unfold = self.notes.clone();
        let nothing = n.list.is_empty();
        div()
            .size_full()
            .flex()
            .justify_end()
            .p(px(MARGIN))
            .map(|d| crate::surface::by_the_bar(d, MARGIN))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, window, cx| {
                // Ignore Esc auto-repeat (from closing something just before) and all keys while closing.
                if this.grown.leaving() || (e.keystroke.key == "escape" && e.is_held) {
                } else if e.keystroke.key == "escape" && !unfold.read(cx).opened.is_empty() {
                    unfold.update(cx, |n, cx| {
                        n.opened.clear();
                        cx.notify();
                    });
                } else if e.keystroke.key == "escape" {
                    this.grown.leave(window, cx);
                } else {
                    crate::surface::along(e, window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child({
                let content = div()
                    .max_h(px(620.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(crate::surface::MODULES_IN))
                    .child(crate::surface::words_ground(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(4.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Notifications"))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(2.))
                                    // Order chosen so nothing shifts under the pointer when "Clear All" disappears.
                                    .when(!nothing, |d| d.child(small("clear".into(), "Clear All", move |cx| clear.update(cx, |n, cx| n.clear(cx)), cx)))
                                    .child(small("hush".into(), if quiet { "Do Not Disturb On" } else { "Do Not Disturb Off" }, crate::focus::toggle, cx)),
                            ),
                    ))
                    .child(div().relative().flex().flex_col().min_h_0().child(
                        div()
                            .id("cards")
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .when_some(tall, |d, tall| d.h(px(tall)))
                            .children(ghosts)
                            .children(groups)
                            .when(nothing, |d| {
                                d.child(motion::fade_in(
                                    "nothing",
                                    crate::surface::words_ground(div()
                                        .h(px(EMPTY))
                                        .flex_none()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.))
                                        .text_color(rgb(color::muted()))
                                        .child(icons::glyph("bell", 22., color::faint()))
                                        .child(div().pt(px(2.)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::text())).child("No Notifications"))
                                        .child(div().text_size(px(text::META)).child(if quiet { "Do Not Disturb is on. New notifications arrive silently." } else { "Notifications from apps appear here." }))),
                                ))
                            })
                            .child(gpui::canvas(move |_, window, _| {
                                if resized.borrow().resized() {
                                    window.on_next_frame(move |_, cx| cx.notify(view));
                                }
                            }, |_, _, _, _| {}).absolute().size_0()),
                    ).children(crate::look::scroll_edge(&self.scroll, crate::look::Edge::Top, crate::surface::module_ground())).children(crate::look::scroll_edge(&self.scroll, crate::look::Edge::Bottom, crate::surface::module_ground())));
                let frame = crate::surface::module_panel("list", cx);
                let from = crate::surface::grows_from(self.from_x, f32::from(window.viewport_size().width), MARGIN, WIDTH, 0.85);
                self.grown.panel(frame, content, WIDTH, from, 1., crate::look::Depth::Sheet, window)
            })
    }
}

fn stacked(top: gpui::Stateful<gpui::Div>, more: usize, tile: gpui::Rgba) -> gpui::Div {
    let edge = |inset: f32, below: f32, opaque: f32| div().absolute().bottom(px(below)).left(px(inset)).right(px(inset)).h(px(24.)).rounded_b(crate::look::round(crate::look::shape::MODULE)).border_1().border_color(color::module_line()).bg(tile).opacity(opaque);
    div()
        .relative()
        .flex_none()
        .pb(px(if more > 1 { 12. } else { 6. }))
        .when(more > 1, |d| d.child(edge(18., 0., 0.6)))
        .child(edge(9., if more > 1 { 6. } else { 0. }, 1.))
        .child(top.relative())
}

fn small(id: String, label: &'static str, press: impl Fn(&mut App) + 'static, cx: &App) -> gpui::Stateful<gpui::Div> {
    let press = std::rc::Rc::new(press);
    let by_keyboard = press.clone();
    crate::surface::word_button(gpui::ElementId::Name(id.into()), label, cx)
        .on_mouse_down(MouseButton::Left, move |_, _, cx| press(cx))
        .on_click(move |e, _, cx| {
            if e.is_keyboard() {
                by_keyboard(cx);
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_goes_and_other_text_stays() {
        assert_eq!(super::plain("<b>Done</b> in <i>3 s</i>"), "Done in 3 s");
        assert_eq!(super::plain("if a < b and c > d"), "if a < b and c > d");
        assert_eq!(super::plain("<a href=\"x\">link</a> &amp; more<br/>"), "link & more");
        assert_eq!(super::plain("x <3"), "x <3");
    }

    #[test]
    fn a_screenshots_file_is_read_as_either_niri_says_it() {
        let hint = |v: &str| HashMap::from([("image-path".to_string(), OwnedValue::try_from(zbus::zvariant::Value::from(v)).unwrap())]);
        assert_eq!(shot_of("niri", &hint("file:///tmp/a%20b.png")).as_deref(), Some("/tmp/a b.png"));
        assert_eq!(shot_of("file:///tmp/s.png", &HashMap::new()).as_deref(), Some("/tmp/s.png"));
        // Only in the clipboard: no file.
        assert_eq!(shot_of("niri", &HashMap::new()), None);
        assert_eq!(shot_of("", &hint("camera-photo")), None);
    }

    #[test]
    fn only_the_service_says_what_was_pressed() {
        let mut server = ServerName::default();
        assert!(!server.sent(None, || Some(":1.5".into())));
        assert!(server.sent(Some(":1.5"), || Some(":1.5".into())));
        assert!(server.sent(Some(":1.5"), || panic!("looked up")));
        assert!(!server.sent(Some(":1.77"), || Some(":1.5".into())));
        assert!(!server.sent(Some(":1.77"), || None));
    }

    #[test]
    fn a_picture_is_only_what_its_bytes_hold() {
        assert_eq!(bgra_of(2, 1, 8, true, 4, &[1, 2, 3, 4, 5, 6, 7, 8]), Some((2, 1, vec![3, 2, 1, 4, 7, 6, 5, 8])));
        assert_eq!(bgra_of(1, 2, 4, false, 3, &[1, 2, 3, 0, 4, 5, 6]), Some((1, 2, vec![3, 2, 1, 255, 6, 5, 4, 255])));
        // Stride 0 must not turn four bytes into a gigabyte image.
        assert_eq!(bgra_of(1, 268_435_456, 0, true, 4, &[1, 2, 3, 4]), None);
        assert_eq!(bgra_of(1, 2, 0, true, 4, &[1, 2, 3, 4]), None);
        assert_eq!(bgra_of(2, 2, 8, true, 4, &[0; 15]), None);
        assert_eq!(bgra_of(1025, 1, 4100, true, 4, &[0; 4100]), None);
        assert_eq!(bgra_of(-1, 1, 4, true, 4, &[0; 4]), None);
        assert_eq!(bgra_of(1, 1, i32::MAX, true, 4, &[0; 4]), Some((1, 1, vec![0; 4])));
        assert_eq!(bgra_of(1, 2, i32::MAX, true, 4, &[0; 4]), None);
        assert_eq!(bgra_of(1, 1, 3, true, 3, &[0; 3]), None);
        assert_eq!(bgra_of(1, 1, 2, false, 2, &[0; 2]), None);
    }

    fn note(id: u32, app: &str) -> Note {
        Note { id, app: app.into(), summary: String::new(), body: String::new(), actions: Vec::new(), picture: None, critical: false, entry: None, until: None, transient: false, at: 0 }
    }

    fn ids(popups: &[Popup]) -> Vec<u32> {
        popups.iter().map(|p| p.note.id).collect()
    }

    #[test]
    fn says_when_as_one_would() {
        let now = 1_800_000_000;
        assert_eq!(when(0, now, "24"), "");
        assert_eq!(when(now - 5, now, "24"), "now");
        assert_eq!(when(now - 60, now, "24"), "1 min");
        assert_eq!(when(now - 3599, now, "24"), "59 min");
        assert_eq!(when(now - 86400, now, "24"), "Yesterday");
        assert_eq!(when(now - 86400 * 30, now, "24"), crate::system::strftime(crate::system::dated(c"%-d %b", c"%b %-d"), &crate::system::local(now - 86400 * 30)));
    }

    #[test]
    fn groups_by_app_last_heard_first() {
        let list = [note(4, "a"), note(3, "b"), note(2, "a"), note(1, "c")];
        let groups = by_app(&list);
        let shape: Vec<(&str, Vec<u32>)> = groups.iter().map(|(a, n)| (a.as_str(), n.iter().map(|n| n.id).collect())).collect();
        assert_eq!(shape, [("a", vec![4, 2]), ("b", vec![3]), ("c", vec![1])]);
    }

    #[test]
    fn popups_come_in_order_and_go_after_leaving() {
        let mut popups = Vec::new();
        reconcile(&mut popups, &[&note(2, ""), &note(1, "")]);
        assert_eq!(ids(&popups), [2, 1]);
        popups.iter_mut().for_each(|p| p.along.snap());
        reconcile(&mut popups, &[&note(3, ""), &note(2, "")]);
        assert_eq!(ids(&popups), [3, 2, 1]);
        assert!(popups[2].leaving && !popups[1].leaving && popups[2].along.to == 0.);
        popups[2].along.snap();
        reconcile(&mut popups, &[&note(3, ""), &note(2, "")]);
        assert_eq!(ids(&popups), [3, 2]);
        reconcile(&mut popups, &[&note(3, "")]);
        popups[1].along.now = 0.4;
        reconcile(&mut popups, &[&note(3, ""), &note(2, "")]);
        assert_eq!(ids(&popups), [3, 2]);
        assert!(!popups[1].leaving && popups[1].along.now == 0.4 && popups[1].along.to == 1.);
        popups[1].thrown = true;
        reconcile(&mut popups, &[&note(3, ""), &note(2, "")]);
        assert!(popups[1].leaving);
    }

    #[test]
    fn card_heights_add_up() {
        assert_eq!(card_height(0, false), PADDING * 2. + 2. + PICTURE);
        assert_eq!(card_height(2, false), PADDING * 2. + 2. + SMALL_LINE + LINE * 3.);
        assert_eq!(card_height(2, true), card_height(2, false) + BUTTONS);
    }
}
