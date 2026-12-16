//! Phone integration over the KDE Connect protocol, implemented in-process (KDE's daemon
//! would pull in about 640 MB of Qt and KDE). `proto`: packets; `cert`: certificates and the
//! pairing code; `link`: networking and the hub. This module follows the `namios: phone:`
//! setting and wires the hub to notifications, the clipboard and the status file.

mod cert;
mod link;
mod proto;

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use gpui::{App, AppContext, Entity, Global};
use zbus::zvariant::Value;

use crate::phone::{Status, Wanted};
use link::Event;

pub struct Shared(pub Entity<Status>);
impl Global for Shared {}

#[derive(Default)]
struct Running {
    hub: Option<Sender<Event>>,
    wanted: Wanted,
    clipboard: Option<Child>,
}
impl Global for Running {}

pub fn status(cx: &App) -> Option<Status> {
    cx.try_global::<Shared>().map(|s| s.0.read(cx).clone()).filter(|s| s.running)
}

pub fn follow(wanted: Wanted, cx: &mut App) {
    if cx.try_global::<Shared>().is_none() {
        let entity = cx.new(|_| Status::default());
        cx.set_global(Shared(entity));
        cx.set_global(Running::default());
        // Left by an earlier desktop process: stale.
        let _ = std::fs::remove_file(crate::phone::file());
    }
    let had = cx.global::<Running>().wanted;
    let running = cx.global::<Running>().hub.is_some();
    if wanted.on && !running {
        start(wanted, cx);
    } else if !wanted.on && running {
        stop(cx);
    } else if running && had != wanted {
        if let Some(hub) = &cx.global::<Running>().hub {
            let _ = hub.send(Event::Wanted(wanted));
        }
    }
    cx.global_mut::<Running>().wanted = wanted;
    let clip = wanted.on && wanted.clipboard;
    let watching = cx.global::<Running>().clipboard.is_some();
    if clip && !watching {
        if let Some(hub) = cx.global::<Running>().hub.clone() {
            cx.global_mut::<Running>().clipboard = watch_clipboard(hub);
        }
    } else if !clip && let Some(mut child) = cx.global_mut::<Running>().clipboard.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from).join("nami/phone")
}

fn downloads() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let said = crate::bounded::text("xdg-user-dir", &["DOWNLOAD"], Duration::from_secs(2));
    let said = said.trim();
    if said.is_empty() || Path::new(said) == home { home.join("Downloads") } else { PathBuf::from(said) }
}

fn computer_name() -> String {
    if cfg!(debug_assertions) && let Ok(name) = std::env::var("NAMI_PHONE_TEST_NAME") {
        return name;
    }
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string();
    if host.is_empty() { "namiOS".into() } else { host }
}

/// Debug builds with `NAMI_PHONE_TEST_PORT` use their own ports and announce nothing.
fn ports() -> link::Ports {
    if cfg!(debug_assertions) && let Some(base) = std::env::var("NAMI_PHONE_TEST_PORT").ok().and_then(|p| p.parse::<u16>().ok()) {
        return link::Ports { udp: 0, tcp: (base, base + 5), files: (base + 10, base + 20) };
    }
    link::PORTS
}

fn start(wanted: Wanted, cx: &mut App) {
    let (tell, mut told) = futures::channel::mpsc::unbounded::<Status>();
    let notes = Arc::new(Mutex::new(Notes::default()));
    let world = Desktop { tell, bus: zbus::blocking::Connection::session().ok(), notes: notes.clone() };
    let setup = link::Setup {
        store: link::Store { dir: data_dir() },
        name: computer_name(),
        kind: if crate::battery::own().is_some() { "laptop".into() } else { "desktop".into() },
        ports: ports(),
        downloads: downloads(),
        icons: std::env::var_os("XDG_CACHE_HOME").map_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"), PathBuf::from).join("nami/phone-icons"),
        wanted,
    };
    match link::start(setup, world) {
        Ok(hub) => {
            hear_notifications(hub.clone(), notes);
            cx.global_mut::<Running>().hub = Some(hub);
        }
        Err(e) => {
            eprintln!("nami-desktop: phone: {e}");
            return;
        }
    }
    let shared = cx.global::<Shared>().0.clone();
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(now) = told.next().await {
            let _ = shared.update(cx, |s, cx| {
                *s = now;
                cx.notify();
            });
        }
    })
    .detach();
}

fn stop(cx: &mut App) {
    if let Some(hub) = cx.global_mut::<Running>().hub.take() {
        let _ = hub.send(Event::Stop);
    }
    let _ = std::fs::remove_file(crate::phone::file());
    let shared = cx.global::<Shared>().0.clone();
    shared.update(cx, |s, cx| {
        *s = Status::default();
        cx.notify();
    });
}

/// Id `-` means the connected paired phone.
pub fn told(what: &str, cx: &mut App) {
    let Some(hub) = cx.global::<Running>().hub.clone() else { return };
    // Tab-separated: paths may contain spaces.
    let words: Vec<&str> = if what.contains('\t') { what.split('\t').collect() } else { what.split(' ').collect() };
    let mut words = words.into_iter().filter(|w| !w.is_empty());
    let verb = words.next().unwrap_or("");
    let id = match words.next() {
        Some("-") | None => status(cx).and_then(|s| s.connected().map(|p| p.id.clone())).unwrap_or_default(),
        Some(id) => id.to_string(),
    };
    let event = match verb {
        "pair" => Event::Pair(id),
        "accept" => Event::Accept(id),
        "decline" | "cancel" => Event::Decline(id),
        "unpair" | "forget" => Event::Unpair(id),
        "ring" => Event::Ring(id),
        "send" => Event::Send(id, words.map(PathBuf::from).collect()),
        "look" => Event::Look,
        _ => return,
    };
    let _ = hub.send(event);
}

#[derive(Default)]
struct Notes {
    files: HashMap<u32, PathBuf>,
}

struct Desktop {
    tell: futures::channel::mpsc::UnboundedSender<Status>,
    bus: Option<zbus::blocking::Connection>,
    notes: Arc<Mutex<Notes>>,
}

impl Desktop {
    fn post(&self, app: &str, replaces: u32, icon: &str, summary: &str, body: &str, actions: &[&str], hints: HashMap<&str, Value<'_>>) -> Option<u32> {
        let bus = self.bus.as_ref()?;
        let reply = bus
            .call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some("org.freedesktop.Notifications"), "Notify", &(app, replaces, icon, summary, body, actions, hints, -1i32))
            .ok()?;
        reply.body().deserialize::<u32>().ok()
    }
}

impl link::World for Desktop {
    fn changed(&mut self, status: &Status) {
        if status.running {
            crate::phone::write(status);
        } else {
            let _ = std::fs::remove_file(crate::phone::file());
        }
        let _ = self.tell.unbounded_send(status.clone());
    }

    fn notify(&mut self, phone: &str, n: &proto::Notification, icon: Option<&Path>, replaces: Option<u32>) -> Option<u32> {
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        let icon_path = icon.map(|p| p.to_string_lossy().into_owned());
        if let Some(p) = &icon_path {
            hints.insert("image-path", Value::from(p.as_str()));
        }
        // Replayed on connect (already on the phone): silently into the list.
        if n.silent || replaces.is_some() {
            hints.insert("suppress-sound", Value::from(true));
        }
        if n.silent {
            hints.insert("x-nami-list-only", Value::from(true));
        }
        hints.insert("x-nami-phone", Value::from(phone));
        let body = if n.text.is_empty() { String::new() } else { n.text.clone() };
        self.post(&n.app, replaces.unwrap_or(0), "", &n.title, &body, &[], hints)
    }

    fn unnotify(&mut self, id: u32) {
        if let Some(bus) = &self.bus {
            let _ = bus.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some("org.freedesktop.Notifications"), "CloseNotification", &(id,));
        }
    }

    fn tell(&mut self, title: &str, body: &str, file: Option<&Path>) {
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        let picture = file.filter(|f| matches!(f.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref(), Some("png" | "jpg" | "jpeg" | "webp"))).map(|f| f.to_string_lossy().into_owned());
        if let Some(p) = &picture {
            hints.insert("image-path", Value::from(p.as_str()));
        }
        let actions: &[&str] = if file.is_some() { &["default", "Open"] } else { &[] };
        if let Some(id) = self.post("Phone", 0, "phone", title, body, actions, hints)
            && let Some(f) = file
        {
            self.notes.lock().unwrap().files.insert(id, f.to_path_buf());
        }
    }

    fn set_clipboard(&mut self, text: &str) {
        let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return };
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(text.as_bytes());
        }
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }

    fn open_url(&mut self, url: &str) {
        if !link::opens(url) {
            return;
        }
        crate::bounded::go(Command::new("xdg-open").arg(url));
    }
}

fn hear_notifications(hub: Sender<Event>, notes: Arc<Mutex<Notes>>) {
    std::thread::spawn(move || {
        let Ok(conn) = zbus::blocking::Connection::session() else { return };
        let rule = "type='signal',interface='org.freedesktop.Notifications'";
        let Ok(heard) = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(64)) else { return };
        let mut server = crate::notifications::ServerName::default();
        for message in heard.flatten() {
            let header = message.header();
            if !server.sent(header.sender().map(|s| s.as_str()), || crate::notifications::server_owner(&conn)) {
                continue;
            }
            match header.member().map(|m| m.as_str()) {
                Some("NotificationClosed") => {
                    let Ok((id, reason)) = message.body().deserialize::<(u32, u32)>() else { continue };
                    notes.lock().unwrap().files.remove(&id);
                    // Reason 2: dismissed by the user. Expired banners don't count.
                    if reason == 2 && hub.send(Event::Dismissed(id)).is_err() {
                        return;
                    }
                }
                Some("ActionInvoked") => {
                    let Ok((id, key)) = message.body().deserialize::<(u32, String)>() else { continue };
                    let file = notes.lock().unwrap().files.get(&id).cloned();
                    if let (Some(file), "default") = (file, key.as_str()) {
                        crate::bounded::go(Command::new("xdg-open").arg(file));
                    }
                }
                _ => {}
            }
        }
    });
}

/// Skips entries a password manager marks secret (`x-kde-passwordManagerHint`).
fn watch_clipboard(hub: Sender<Event>) -> Option<Child> {
    let script = "if wl-paste --list-types 2>/dev/null | grep -qx x-kde-passwordManagerHint; then cat >/dev/null; echo; else base64 -w0; echo; fi";
    let mut child = Command::new("wl-paste").args(["--type", "text", "--watch", "sh", "-c", script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let out = child.stdout.take()?;
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(line.trim()) else { continue };
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if text.is_empty() {
                continue;
            }
            if hub.send(Event::Copied(text)).is_err() {
                return;
            }
        }
    });
    Some(child)
}
