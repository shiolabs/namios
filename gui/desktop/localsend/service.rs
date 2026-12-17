//! `nami-desktop receive`, run by nami-receiving.service while Receiving is on: asks about
//! offers in notifications and saves to Downloads. A timed mode ends by itself, then lingers
//! only while a notification could still be clicked.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::zvariant::Value;

use super::discover::{self, Device};
use super::protocol::{self, FileMeta, Info};
use super::receive::{Asker, Receiver, Settings};
use super::{send, tls};

const APP: &str = "Nearby";
const ICON: &str = "folder-download";
const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const ASKING: Duration = Duration::from_secs(120);
/// So notification actions still work after time is up.
const LINGER: Duration = Duration::from_secs(600);

/// "" when the notification was closed.
type Pressed = mpsc::Sender<String>;

struct Notes {
    conn: Connection,
    waiting: Mutex<HashMap<u32, Pressed>>,
}

impl Notes {
    fn new() -> zbus::Result<Arc<Notes>> {
        let conn = Connection::session()?;
        let notes = Arc::new(Notes { conn: conn.clone(), waiting: Mutex::new(HashMap::new()) });
        let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(NOTIFICATIONS)?.build();
        let iter = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, None)?;
        let heard = notes.clone();
        std::thread::spawn(move || {
            let mut server = crate::notifications::ServerName::default();
            for m in iter.flatten() {
                let header = m.header();
                if !server.sent(header.sender().map(|s| s.as_str()), || crate::notifications::server_owner(&heard.conn)) {
                    continue;
                }
                let member = header.member().map(|m| m.as_str().to_string()).unwrap_or_default();
                let (id, key) = match member.as_str() {
                    "ActionInvoked" => match m.body().deserialize::<(u32, String)>() {
                        Ok(said) => said,
                        Err(_) => continue,
                    },
                    "NotificationClosed" => match m.body().deserialize::<(u32, u32)>() {
                        Ok((id, _)) => (id, String::new()),
                        Err(_) => continue,
                    },
                    _ => continue,
                };
                if let Some(to) = heard.waiting.lock().ok().and_then(|mut w| w.remove(&id)) {
                    let _ = to.send(key);
                }
            }
        });
        Ok(notes)
    }

    /// `replaces`: id to replace, 0 for none.
    fn say(&self, replaces: u32, summary: &str, body: &str, actions: &[(&str, &str)], stays: bool) -> u32 {
        let flat: Vec<&str> = actions.iter().flat_map(|(k, l)| [*k, *l]).collect();
        let mut hints: HashMap<&str, Value> = HashMap::new();
        // Normal urgency so offers don't look like warnings.
        hints.insert("urgency", Value::from(1u8));
        if !actions.is_empty() {
            hints.insert("resident", Value::from(true));
        }
        let timeout: i32 = if stays { 0 } else { -1 };
        self.conn
            .call_method(Some(NOTIFICATIONS), PATH, Some(NOTIFICATIONS), "Notify", &(APP, replaces, ICON, summary, body, flat, hints, timeout))
            .ok()
            .and_then(|r| r.body().deserialize::<u32>().ok())
            .unwrap_or(0)
    }

    fn close(&self, id: u32) {
        let _ = self.conn.call_method(Some(NOTIFICATIONS), PATH, Some(NOTIFICATIONS), "CloseNotification", &(id,));
        if let Ok(mut w) = self.waiting.lock() {
            w.remove(&id);
        }
    }

    fn wait_on(&self, id: u32, to: Pressed) {
        if id != 0
            && let Ok(mut w) = self.waiting.lock()
        {
            w.insert(id, to);
        }
    }

    fn pending(&self) -> usize {
        self.waiting.lock().map(|w| w.len()).unwrap_or(0)
    }
}

fn names_said(files: &[FileMeta]) -> String {
    let names: Vec<&str> = files.iter().take(3).map(|f| f.file_name.rsplit(['/', '\\']).next().unwrap_or(&f.file_name)).collect();
    let more = files.len().saturating_sub(3);
    let mut said = names.join(", ");
    if more > 0 {
        said += &format!(" and {more} more");
    }
    said
}

fn quoted(info: &Info) -> String {
    format!("\u{201c}{}\u{201d}", info.alias.trim())
}

struct ByNotes {
    notes: Arc<Notes>,
    coming: Mutex<u32>,
    nearby_file: Option<PathBuf>,
}

/// Via org.freedesktop.FileManager1, else just the folder.
fn show_in_files(paths: &[PathBuf]) {
    let uris: Vec<String> = paths.iter().map(|p| format!("file://{}", super::uri_path(p))).collect();
    let shown = Connection::session().and_then(|c| c.call_method(Some("org.freedesktop.FileManager1"), "/org/freedesktop/FileManager1", Some("org.freedesktop.FileManager1"), "ShowItems", &(uris, ""))).is_ok();
    if !shown && let Some(dir) = paths.first().and_then(|p| p.parent()) {
        crate::bounded::go(std::process::Command::new("xdg-open").arg(dir));
    }
}

fn open(path: &Path) {
    crate::bounded::go(std::process::Command::new("xdg-open").arg(path));
}

impl Asker for ByNotes {
    fn ask(&self, from: &Info, files: &[FileMeta]) -> bool {
        let (what, size) = protocol::offered(files);
        let what = if files.len() > 1 { protocol::counted(files) } else { what };
        let summary = format!("{} would like to share {what}", quoted(from));
        let body = if files.len() > 1 { format!("{} \u{b7} {size}", names_said(files)) } else { size };
        let id = self.notes.say(0, &summary, &body, &[("decline", "Decline"), ("accept", "Accept")], true);
        if id == 0 {
            return false;
        }
        let (to, pressed) = mpsc::channel();
        self.notes.wait_on(id, to);
        let yes = pressed.recv_timeout(ASKING).is_ok_and(|k| k == "accept");
        self.notes.close(id);
        yes
    }

    fn receiving(&self, from: &Info, files: &[FileMeta]) {
        let (what, size) = protocol::offered(files);
        let id = self.notes.say(0, &format!("Receiving {what} from {}\u{2026}", quoted(from)), &size, &[], false);
        if let Ok(mut c) = self.coming.lock() {
            *c = id;
        }
    }

    fn received(&self, from: &Info, saved: &[PathBuf], all: bool) {
        let coming = self.coming.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or(0);
        if coming != 0 {
            self.notes.close(coming);
        }
        let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (summary, body) = match (saved, all) {
            ([one], true) => (format!("\u{201c}{}\u{201d} from {}", name(one), quoted(from)), "Saved in Downloads.".to_string()),
            (many, true) => (format!("{} items from {}", many.len(), quoted(from)), "Saved in Downloads.".to_string()),
            ([], false) => (format!("{} stopped sending", quoted(from)), "Nothing was saved.".to_string()),
            ([one], false) => (format!("{} stopped sending", quoted(from)), format!("\u{201c}{}\u{201d} was saved in Downloads.", name(one))),
            (many, false) => (format!("{} stopped sending", quoted(from)), format!("{} items were saved in Downloads.", many.len())),
        };
        let actions: &[(&str, &str)] = match saved {
            [] => &[],
            [one] if one.is_file() => &[("default", "Open"), ("open", "Open"), ("show", "Show in Files")],
            _ => &[("default", "Show in Files"), ("show", "Show in Files")],
        };
        let id = self.notes.say(0, &summary, &body, actions, false);
        if actions.is_empty() || id == 0 {
            return;
        }
        let (to, pressed) = mpsc::channel();
        self.notes.wait_on(id, to);
        let saved = saved.to_vec();
        std::thread::spawn(move || {
            if let Ok(key) = pressed.recv_timeout(LINGER) {
                match key.as_str() {
                    "open" | "default" if saved.len() == 1 && saved[0].is_file() => open(&saved[0]),
                    "show" | "default" => show_in_files(&saved),
                    _ => {}
                }
            }
        });
    }

    fn no_room(&self, from: &Info, needed: u64) {
        self.notes.say(0, &format!("Not enough space to receive from {}", quoted(from)), &format!("It needs {}. Free up space in Settings \u{203a} Storage.", protocol::size_said(needed)), &[], false);
    }

    fn nearby(&self, ip: IpAddr, info: &Info) {
        if let Some(file) = &self.nearby_file {
            remember(file, &Device { ip, info: info.clone() });
        }
    }
}

/// $XDG_RUNTIME_DIR/nami-nearby.json, for the Nearby sheet; entries older than 10 min dropped.
pub fn remember(file: &Path, d: &Device) {
    let now = crate::receiving::now();
    let mut list: Vec<serde_json::Value> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.retain(|e| e["at"].as_u64().is_some_and(|at| at + 600 > now) && e["info"]["fingerprint"].as_str() != Some(d.info.fingerprint.as_str()));
    list.push(serde_json::json!({ "ip": d.ip.to_string(), "info": d.info, "at": now }));
    let part = file.with_extension("part");
    if std::fs::write(&part, serde_json::to_vec(&list).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(part, file);
    }
}

pub fn remembered(file: &Path) -> Vec<Device> {
    let now = crate::receiving::now();
    let list: Vec<serde_json::Value> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.into_iter()
        .filter(|e| e["at"].as_u64().is_some_and(|at| at + 600 > now))
        .filter_map(|e| Some(Device { ip: e["ip"].as_str()?.parse().ok()?, info: serde_json::from_value(e["info"].clone()).ok()? }))
        .collect()
}

pub fn nearby_file() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join("nami-nearby.json")
}

pub fn downloads() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    let said = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    said.lines()
        .find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))
        .map(|v| v.trim().trim_matches('"').replace("$HOME", &home.to_string_lossy()))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && *p != home)
        .unwrap_or_else(|| home.join("Downloads"))
}

fn on_the_group(me: Info, stop: Arc<AtomicBool>, asker: Arc<ByNotes>) {
    let nets = discover::nets();
    let Ok(socket) = discover::group_socket(&nets) else { return };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        let mut said = 0;
        let mut next = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            if said < 3 && Instant::now() >= next {
                discover::say(&socket, &nets, &me.datagram(true));
                said += 1;
                next = Instant::now() + Duration::from_secs(1);
            }
            let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
            let Some(info) = protocol::heard(&buf[..n]) else { continue };
            if info.fingerprint == me.fingerprint {
                continue;
            }
            asker.nearby(from.ip(), &info);
            if info.announcing() {
                let (me, to, socket, nets) = (me.clone(), SocketAddr::new(from.ip(), info.port), socket.try_clone(), nets.clone());
                std::thread::spawn(move || {
                    let registered = send::post_json(to, info.https(), protocol::REGISTER, &me.plain(), Duration::from_secs(2), Duration::from_secs(3)).is_ok_and(|(s, _)| s == 200);
                    if !registered && let Ok(socket) = socket {
                        discover::say(&socket, &nets, &me.datagram(false));
                    }
                });
            }
        }
    });
}

fn close_the_port() {
    // This person's own (nami-receiving-port@<login>): another's stays open.
    let Ok(me) = std::env::var("USER") else { return };
    crate::bounded::text("systemctl", &["stop", "--no-ask-password", &format!("nami-receiving-port@{me}.service")], Duration::from_secs(10));
}

/// Test overrides: `NAMI_RECEIVING_BIND`, `_PORT`, `_FOLDER`, `_QUIET` (no multicast).
pub fn run() -> i32 {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let quiet = env("NAMI_RECEIVING_QUIET").is_some();
    let bind: IpAddr = env("NAMI_RECEIVING_BIND").and_then(|b| b.parse().ok()).unwrap_or(IpAddr::from([0, 0, 0, 0]));
    let port: u16 = env("NAMI_RECEIVING_PORT").and_then(|p| p.parse().ok()).unwrap_or(protocol::PORT);
    let folder = env("NAMI_RECEIVING_FOLDER").map(PathBuf::from).unwrap_or_else(downloads);
    let _ = std::fs::create_dir_all(&folder);
    let identity = match tls::load_or_make(&tls::kept_in()) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("nami-desktop receive: no certificate: {e}");
            return 1;
        }
    };
    let me = Info::ours(&crate::receiving::name(), &identity.fingerprint, port);
    let notes = match Notes::new() {
        Ok(n) => n,
        Err(e) => {
            eprintln!("nami-desktop receive: no notifications to ask in: {e}");
            return 1;
        }
    };
    let asker = Arc::new(ByNotes { notes: notes.clone(), coming: Mutex::new(0), nearby_file: Some(nearby_file()) });
    let receiver = match Receiver::start(Settings { bind, port, folder, me: me.clone(), identity }, asker.clone()) {
        Ok(r) => r,
        Err(e) => {
            let why = if e.kind() == std::io::ErrorKind::AddrInUse { "Another app is using LocalSend\u{2019}s port. Quit it and try again." } else { "It couldn\u{2019}t start." };
            eprintln!("nami-desktop receive: {e}");
            let _ = std::fs::write(crate::receiving::problem_file(), why);
            close_the_port();
            // Exit 0 so systemd doesn't restart it.
            return 0;
        }
    };
    let _ = std::fs::remove_file(crate::receiving::problem_file());
    eprintln!("nami-desktop receive: receiving as \u{201c}{}\u{201d} on port {}", me.alias, receiver.port());
    let stop = Arc::new(AtomicBool::new(false));
    if !quiet {
        on_the_group(me, stop.clone(), asker);
    }
    // Reread each second: it can switch to "Everyone".
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let until: Option<u64> = std::fs::read_to_string(crate::receiving::until_file()).ok().and_then(|t| t.trim().parse().ok());
        if until.is_some_and(|t| t <= crate::receiving::now()) {
            break;
        }
    }
    eprintln!("nami-desktop receive: time's up");
    receiver.stop();
    stop.store(true, Ordering::Relaxed);
    let _ = std::fs::remove_file(crate::receiving::until_file());
    while receiver.busy() {
        std::thread::sleep(Duration::from_secs(1));
    }
    close_the_port();
    let gone = Instant::now() + LINGER;
    while notes.pending() > 0 && Instant::now() < gone {
        std::thread::sleep(Duration::from_secs(2));
    }
    0
}

pub fn send_from_here(said: &[String]) -> i32 {
    let Some(to) = said.first().and_then(|a| a.parse::<SocketAddr>().ok()) else {
        eprintln!("usage: nami-desktop send <address:port> <file>…");
        return 2;
    };
    let items = send::items(&said[1..].iter().map(PathBuf::from).collect::<Vec<_>>());
    if items.is_empty() {
        eprintln!("nami-desktop send: nothing to send");
        return 2;
    }
    let fingerprint = tls::load_or_make(&tls::kept_in()).map(|i| i.fingerprint).unwrap_or_else(|_| protocol::random_hex(32));
    let me = Info::ours(&crate::receiving::name(), &fingerprint, protocol::PORT);
    let Some(device) = discover::ask(to, &me, Duration::from_secs(3)) else {
        eprintln!("nami-desktop send: no device at {to}");
        return 1;
    };
    println!("to \u{201c}{}\u{201d}", device.info.alias);
    let mut last = send::Progress::Waiting;
    send::send(device.at(), device.info.https(), &me, &items, &AtomicBool::new(false), &mut |p| {
        if !matches!(p, send::Progress::Sending { .. }) {
            println!("{p:?}");
        }
        last = p;
    });
    if last == send::Progress::Sent { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_offered_named() {
        let f = |n: &str| FileMeta { file_name: n.into(), ..FileMeta::default() };
        assert_eq!(names_said(&[f("a.jpg")]), "a.jpg");
        assert_eq!(names_said(&[f("Trip/a.jpg"), f("b.jpg"), f("c.jpg"), f("d"), f("e")]), "a.jpg, b.jpg, c.jpg and 2 more");
    }

    #[test]
    fn devices_remembered_for_the_sheet() {
        let file = std::env::temp_dir().join(format!("nami-nearby-{}.json", protocol::random_hex(6)));
        let d = |alias: &str, fp: &str| Device { ip: IpAddr::from([10, 0, 0, 2]), info: Info { alias: alias.into(), fingerprint: fp.into(), port: 53317, ..Info::default() } };
        remember(&file, &d("Pixel", "a"));
        remember(&file, &d("iPad", "b"));
        remember(&file, &d("Pixel 8", "a"));
        let got: Vec<String> = remembered(&file).into_iter().map(|d| d.info.alias).collect();
        assert_eq!(got, ["iPad", "Pixel 8"]);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn downloads_as_named() {
        assert!(downloads().is_absolute());
    }
}
