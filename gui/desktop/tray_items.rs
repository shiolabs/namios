//! The system tray: StatusNotifierItem icons and dbusmenu menus on their own thread.
//! Registers as the StatusNotifierWatcher unless another process owns that name.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::mpsc;
use zbus::blocking::{Connection, Proxy};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
/// In total, and per app (bus name); further registrations are ignored.
const MOST: usize = 48;
const MOST_EACH: usize = 6;

/// `full`: bus name + path.
fn may_add(items: &[String], full: &str) -> bool {
    let bus = split(full).map_or(full, |(bus, _)| bus);
    let of_it = items.iter().filter(|i| split(i).is_some_and(|(b, _)| b == bus)).count();
    !items.iter().any(|i| i == full) && items.len() < MOST && of_it < MOST_EACH
}

#[derive(Clone, PartialEq, Debug)]
pub struct MenuEntry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    pub ticked: bool,
    pub children: Vec<MenuEntry>,
}

#[derive(Clone)]
pub enum Picture {
    File(PathBuf),
    Pixels(Arc<gpui::RenderImage>),
}

#[derive(Clone)]
pub struct Item {
    pub key: String,
    pub title: String,
    pub picture: Option<Picture>,
    pub is_menu: bool,
    pub menu: Vec<MenuEntry>,
}

pub enum Do {
    Activate(String),
    MenuClicked(String, i32),
    Look,
}

struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
    look: Sender<Do>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(&self, service: &str, #[zbus(header)] header: zbus::message::Header<'_>, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        // Apps pass either a bus name or just an object path.
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let full = if service.starts_with('/') { format!("{sender}{service}") } else if service.contains('/') { service.to_string() } else { format!("{service}/StatusNotifierItem") };
        let added = {
            let mut items = self.items.lock().unwrap();
            let added = may_add(&items, &full);
            if added {
                items.push(full.clone());
            }
            added
        };
        if added {
            let _ = self.look.send(Do::Look);
            let _ = Self::status_notifier_item_registered(&emitter, &full).await;
        }
    }

    async fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
}

/// Returns item lists (sent on change) and a sender for actions.
pub fn start() -> (mpsc::UnboundedReceiver<Vec<Item>>, Sender<Do>) {
    let (send, receive) = mpsc::unbounded();
    let (ask, asked) = channel();
    let nudge = ask.clone();
    std::thread::spawn(move || {
        if let Err(e) = run(send, asked, nudge) {
            eprintln!("nami-desktop: no system tray: {e}");
        }
    });
    (receive, ask)
}

/// Each re-read queries every app.
const NOW_AND_THEN: Duration = Duration::from_secs(30);

fn listen(conn: &Connection, look: &Sender<Do>, services: &Arc<Mutex<Vec<String>>>) {
    let rules = [
        "type='signal',interface='org.kde.StatusNotifierItem'",
        "type='signal',interface='com.canonical.dbusmenu'",
        "type='signal',interface='org.kde.StatusNotifierWatcher'",
        "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged'",
    ];
    for rule in rules {
        let Ok(heard) = zbus::blocking::MessageIterator::for_match_rule(rule, conn, Some(16)) else { continue };
        let (look, services) = (look.clone(), services.clone());
        std::thread::spawn(move || {
            for message in heard.flatten() {
                if rule.contains("NameOwnerChanged") {
                    let Ok((name, _, new)) = message.body().deserialize::<(String, String, String)>() else { continue };
                    if !new.is_empty() || !services.lock().is_ok_and(|s| s.iter().any(|s| s.starts_with(&format!("{name}/")))) {
                        continue;
                    }
                }
                if look.send(Do::Look).is_err() {
                    return;
                }
            }
        });
    }
}

fn run(send: mpsc::UnboundedSender<Vec<Item>>, asked: Receiver<Do>, nudge: Sender<Do>) -> zbus::Result<()> {
    // So a stuck app doesn't block the others.
    let ours = Arc::new(Mutex::new(Vec::new()));
    let watcher = Watcher { items: ours.clone(), look: nudge.clone() };
    let conn = zbus::blocking::connection::Builder::session()?.method_timeout(std::time::Duration::from_secs(3)).serve_at(WATCHER_PATH, watcher)?.build()?;
    let looked_at = Arc::new(Mutex::new(Vec::new()));
    listen(&conn, &nudge, &looked_at);
    let own = conn.request_name_with_flags(WATCHER, zbus::fdo::RequestNameFlags::DoNotQueue.into()).is_ok_and(|r| matches!(r, zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner));
    let mut seen: HashMap<String, Seen> = HashMap::new();
    let mut said: Vec<(String, String, bool, Vec<MenuEntry>, u64)> = Vec::new();
    loop {
        let services = if own {
            ours.lock().unwrap().clone()
        } else {
            Proxy::new(&conn, WATCHER, WATCHER_PATH, WATCHER).ok().and_then(|p| p.get_property::<Vec<String>>("RegisteredStatusNotifierItems").ok()).unwrap_or_default()
        };
        if let Ok(mut l) = looked_at.lock() {
            l.clone_from(&services);
        }
        let mut items = Vec::new();
        for service in services {
            match look(&conn, &service, seen.entry(service.clone()).or_default()) {
                Some(item) => items.push(item),
                // Apps that quit don't unregister, they just stop answering.
                None if own => {
                    ours.lock().unwrap().retain(|s| s != &service);
                    seen.remove(&service);
                }
                None => {}
            }
        }
        let now: Vec<_> = items.iter().map(|i| (i.key.clone(), i.title.clone(), i.is_menu, i.menu.clone(), seen.get(&i.key).map_or(0, |s| s.version))).collect();
        if now != said {
            said = now;
            if send.unbounded_send(items).is_err() {
                return Ok(());
            }
        }
        // At most one batched re-read per second: some apps signal a change whenever read.
        let looked = std::time::Instant::now();
        match asked.recv_timeout(NOW_AND_THEN) {
            Ok(what) => {
                act(&conn, what);
                while let Some(left) = (looked + Duration::from_secs(1)).checked_duration_since(std::time::Instant::now()).map(|l| l.max(Duration::from_millis(50))) {
                    match asked.recv_timeout(left) {
                        Ok(what) => act(&conn, what),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                        Err(_) => return Ok(()),
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Ok(()),
        }
    }
}

/// So the picture is rebuilt only when it changes.
#[derive(Default)]
struct Seen {
    icon: String,
    pixels: Vec<u8>,
    picture: Option<Picture>,
    version: u64,
}

fn split(service: &str) -> Option<(&str, &str)> {
    let at = service.find('/')?;
    Some((&service[..at], &service[at..]))
}

fn look(conn: &Connection, service: &str, seen: &mut Seen) -> Option<Item> {
    let (bus, path) = split(service)?;
    let item = Proxy::new(conn, bus.to_string(), path.to_string(), ITEM).ok()?;
    // No Id means it's gone.
    let id = item.get_property::<String>("Id").ok()?;
    let title = item.get_property::<String>("Title").ok().filter(|t| !t.is_empty()).unwrap_or(id);
    let is_menu = item.get_property::<bool>("ItemIsMenu").unwrap_or(false);
    let icon = item.get_property::<String>("IconName").unwrap_or_default();
    let theme = item.get_property::<String>("IconThemePath").unwrap_or_default();
    if !icon.is_empty() {
        if icon != seen.icon {
            seen.icon = icon.clone();
            seen.picture = crate::apps::tray_icon(&icon, &theme).map(Picture::File);
            seen.version += 1;
        }
    } else if let Ok(pixmaps) = item.get_property::<Vec<(i32, i32, Vec<u8>)>>("IconPixmap") {
        if let Some((w, h, argb)) = pixmaps.into_iter().max_by_key(|(w, _, _)| *w) {
            if argb != seen.pixels {
                seen.picture = picture_of(w, h, &argb).map(Picture::Pixels);
                seen.pixels = argb;
                seen.version += 1;
            }
        }
    }
    let menu = item.get_property::<zbus::zvariant::OwnedObjectPath>("Menu").ok().map(|m| layout(conn, bus, m.as_str())).unwrap_or_default();
    Some(Item { key: service.to_string(), title, picture: seen.picture.clone(), is_menu, menu })
}

/// Big-endian ARGB to gpui's BGRA; rejects sizes outside 1..=1024.
fn picture_of(w: i32, h: i32, argb: &[u8]) -> Option<Arc<gpui::RenderImage>> {
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return None;
    }
    let mut bgra = Vec::with_capacity(argb.len());
    for p in argb.chunks_exact(4) {
        bgra.extend_from_slice(&[p[3], p[2], p[1], p[0]]);
    }
    let buffer = image::RgbaImage::from_raw(w as u32, h as u32, bgra)?;
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(buffer)])))
}

fn layout(conn: &Connection, bus: &str, path: &str) -> Vec<MenuEntry> {
    let Ok(menu) = Proxy::new(conn, bus.to_string(), path.to_string(), "com.canonical.dbusmenu") else { return Vec::new() };
    let Ok(answer) = menu.call_method("GetLayout", &(0i32, -1i32, Vec::<String>::new())) else { return Vec::new() };
    let Ok((_, root)) = answer.body().deserialize::<(u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>))>() else { return Vec::new() };
    root.2.iter().filter_map(entry).collect()
}

fn entry(value: &OwnedValue) -> Option<MenuEntry> {
    let (id, props, children) = <(i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)>::try_from(value.try_clone().ok()?).ok()?;
    if props.get("visible").and_then(|v| bool::try_from(v).ok()) == Some(false) {
        return None;
    }
    let text = |key: &str| props.get(key).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("").to_string();
    Some(MenuEntry {
        id,
            // `__` is a literal underscore.
        label: text("label").replace("__", "\u{1}").replace('_', "").replace('\u{1}', "_"),
        enabled: props.get("enabled").and_then(|v| bool::try_from(v).ok()).unwrap_or(true),
        separator: text("type") == "separator",
        ticked: props.get("toggle-state").and_then(|v| i32::try_from(v).ok()) == Some(1),
        children: children.iter().filter_map(entry).collect(),
    })
}

fn act(conn: &Connection, what: Do) {
    match what {
        Do::Look => {}
        Do::Activate(service) => {
            let Some((bus, path)) = split(&service) else { return };
            if let Ok(item) = Proxy::new(conn, bus.to_string(), path.to_string(), ITEM) {
                let _ = item.call_method("Activate", &(0i32, 0i32));
            }
        }
        Do::MenuClicked(service, id) => {
            let Some((bus, path)) = split(&service) else { return };
            let Ok(item) = Proxy::new(conn, bus.to_string(), path.to_string(), ITEM) else { return };
            let Ok(menu) = item.get_property::<zbus::zvariant::OwnedObjectPath>("Menu") else { return };
            if let Ok(menu) = Proxy::new(conn, bus.to_string(), menu.as_str().to_string(), "com.canonical.dbusmenu") {
                let _ = menu.call_method("Event", &(id, "clicked", Value::from(""), 0u32));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_so_many_items_are_taken() {
        let mut items: Vec<String> = Vec::new();
        for n in 0..MOST_EACH {
            let it = format!(":1.9/item{n}");
            assert!(may_add(&items, &it));
            items.push(it);
        }
        assert!(!may_add(&items, ":1.9/one-more"));
        assert!(!may_add(&items, ":1.9/item0"));
        let mut all: Vec<String> = (0..MOST).map(|n| format!(":1.{n}/StatusNotifierItem")).collect();
        assert!(!may_add(&all, ":2.0/StatusNotifierItem"));
        all.pop();
        assert!(may_add(&all, ":2.0/StatusNotifierItem"));
        assert!(picture_of(0, 1, &[]).is_none() && picture_of(1, 100_000, &[0; 4]).is_none());
    }
}
