//! Privacy & Security: firewall, app permissions, screen lock, updates, disk encryption and
//! Secure Boot. Status is read off the UI thread (`read`). System settings go to
//! system.nami, the user's to user.nami, app permissions to the portal's store.

use std::path::Path;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, div, rgb};
use serde_json::{Value, json};

use super::preferences::{Part, card, row, switch};
use crate::look::{Stop, px, text};
use crate::ui::{button, color, pill};
use crate::{Page, Shell};

const FIREWALL_CONF: &str = "/etc/firewall/firewall.conf";
const FIREWALL_DIR: &str = "/etc/firewall/allow.d";
/// Temporary allow rules, kept until removed or reboot.
const FIREWALL_NOW: &str = "/run/firewall/allow.d";
const ENCRYPT_HOW: &str = "https://namios.dev/docs/namios/make-your-own#install-it-on-the-disk";

const PRESETS: &[(&str, &[&str])] = &[
    ("LocalSend", &["tcp 53317", "udp 53317"]),
    ("KDE Connect", &["tcp 1714-1764", "udp 1714-1764"]),
    ("Syncthing", &["tcp 22000", "udp 22000", "udp 21027"]),
    ("Remote login (SSH)", &["tcp 22"]),
    ("Screen sharing (VNC)", &["tcp 5900"]),
    ("Remote desktop (RDP)", &["tcp 3389"]),
];

/// Ports of system services, whose process we can't see.
const KNOWN_PORTS: &[(&str, u16, &str)] = &[
    ("tcp", 22, "Remote login (SSH)"),
    ("tcp", 445, "Sharing files (Samba)"),
    ("tcp", 3389, "Remote desktop (RDP)"),
    ("tcp", 5900, "Screen sharing (VNC)"),
    ("tcp", 22000, "Syncthing"),
    ("tcp", 53317, "LocalSend"),
];

/// Name, icon, permission-store table, entry id ("": any entry, one per time allowed), description.
const KINDS: &[(&str, &str, &str, &str)] = &[
    ("Camera", "camera", "devices", "camera"),
    ("Microphone", "mic", "devices", "microphone"),
    ("Location", "location", "location", "location"),
    ("Screen Sharing", "monitor", "screencast", ""),
    ("Screenshots", "image", "screenshot", "screenshot"),
    ("Background Activity", "startup", "background", "background"),
    ("Notifications", "bell", "notifications", "notification"),
];

#[derive(Default, Clone)]
pub struct Status {
    pub firewall: Firewall,
    /// Per KINDS entry: apps that asked, and apps packaged to use it regardless.
    pub asked: Vec<Vec<Asked>>,
    pub packaged: Vec<Vec<String>>,
    /// Not allowed yet.
    pub listening: Vec<Listening>,
    pub updates: Updates,
    pub disk: Disk,
    pub secure_boot: SecureBoot,
    pub location: Option<bool>,
    pub fingerprints: super::fingerprints::Reader,
    pub agents: Agents,
}

/// What agents may do beyond their rules, both off until the person turns them on.
#[derive(Default, Clone, serde::Deserialize)]
pub struct Agents {
    pub requests: bool,
    #[serde(rename = "dangerously-skip-permissions")]
    pub skip: bool,
}

#[derive(Default, Clone)]
pub struct Firewall {
    pub installed: bool,
    pub running: bool,
    /// Rules added by packages (allow.d).
    pub from_apps: Vec<(String, Vec<String>)>,
    /// As applied, for users who can't read system.nami.
    pub allowed: Vec<(String, Vec<String>)>,
}

#[derive(Clone)]
pub struct Asked {
    pub table: String,
    pub id: String,
    pub app: String,
    pub name: String,
    pub allowed: bool,
}

#[derive(Clone, PartialEq)]
pub struct Listening {
    pub name: String,
    pub what: Vec<String>,
}

#[derive(Default, Clone)]
pub struct Updates {
    /// Unix seconds.
    pub last: Option<i64>,
    pub next: Option<i64>,
    pub failed: bool,
    pub on: Option<bool>,
}

#[derive(Default, Clone)]
pub enum Disk {
    #[default]
    Unknown,
    Encrypted(String),
    Plain,
}

#[derive(Default, Clone, PartialEq)]
pub enum SecureBoot {
    #[default]
    Unknown,
    On,
    Off,
    /// Legacy BIOS boot.
    None,
}

/// Empty if it doesn't finish within a few seconds.
fn run(program: &str, args: &[&str]) -> String {
    crate::bounded::text(program, args, Duration::from_secs(5))
}

fn store(args: &[&str]) -> Value {
    let mut line = vec!["--user", "--json=short", "call", "org.freedesktop.impl.portal.PermissionStore", "/org/freedesktop/impl/portal/PermissionStore", "org.freedesktop.impl.portal.PermissionStore"];
    line.extend(args);
    serde_json::from_str(&run("busctl", &line)).unwrap_or_default()
}

fn says_yes(table: &str, permissions: &[Value]) -> bool {
    let first = permissions.first().and_then(Value::as_str).unwrap_or("");
    match table {
        // Each entry records a time it was allowed, to share again without asking.
        "screencast" => true,
        "location" => !matches!(first, "" | "NONE"),
        _ => first == "yes",
    }
}

fn section(text: &str, wanted: &str) -> Vec<(String, String)> {
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with('[') {
            on = line.trim() == format!("[{wanted}]");
        } else if on && let Some((k, v)) = line.split_once(" = ") {
            out.push((k.to_string(), v.trim().to_string()));
        }
    }
    out
}

fn gathered(lines: Vec<(String, String)>) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (name, what) in lines {
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some((_, list)) => list.push(what),
            None => out.push((name, vec![what])),
        }
    }
    out
}

fn said(what: &[String]) -> String {
    let words: Vec<String> = what.iter().map(|w| w.replacen("tcp ", "TCP ", 1).replacen("udp ", "UDP ", 1)).collect();
    and_list(&words)
}

fn app_name(id: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    for dir in [format!("{home}/.local/share/flatpak/exports/share/applications"), "/var/lib/flatpak/exports/share/applications".to_string()] {
        let text = std::fs::read_to_string(format!("{dir}/{id}.desktop")).unwrap_or_default();
        if let Some(name) = text.lines().find_map(|l| l.strip_prefix("Name=")) {
            return name.to_string();
        }
    }
    id.rsplit('.').next().unwrap_or(id).to_string()
}

/// Camera via `devices=all`, microphone via `sockets=pulseaudio`, minus overrides.
fn packaged() -> (Vec<String>, Vec<String>) {
    let home = std::env::var("HOME").unwrap_or_default();
    let (mut camera, mut microphone) = (Vec::new(), Vec::new());
    for (apps, overrides) in [(format!("{home}/.local/share/flatpak/app"), format!("{home}/.local/share/flatpak/overrides")), ("/var/lib/flatpak/app".to_string(), "/var/lib/flatpak/overrides".to_string())] {
        for entry in std::fs::read_dir(&apps).into_iter().flatten().flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            let metadata = std::fs::read_to_string(entry.path().join("current/active/metadata")).unwrap_or_default();
            let changed = [std::fs::read_to_string(format!("{overrides}/{id}")).unwrap_or_default(), std::fs::read_to_string(format!("{home}/.local/share/flatpak/overrides/{id}")).unwrap_or_default()].concat();
            let list = |text: &str, key: &str| -> Vec<String> {
                section(&text.replace('=', " = "), "Context").into_iter().filter(|(k, _)| k == key).flat_map(|(_, v)| v.split(';').map(str::to_string).collect::<Vec<_>>()).collect()
            };
            let has = |key: &str, what: &str| list(&metadata, key).iter().any(|v| v == what) && !list(&changed, key).iter().any(|v| *v == format!("!{what}"));
            let name = app_name(&id);
            if has("devices", "all") && !camera.contains(&name) {
                camera.push(name.clone());
            }
            if has("sockets", "pulseaudio") && !microphone.contains(&name) {
                microphone.push(name);
            }
        }
    }
    (camera, microphone)
}

/// Plus a few known system ports, whose process names we can't see.
fn listening(allowed: &[String]) -> Vec<Listening> {
    let mut out: Vec<Listening> = Vec::new();
    for line in run("ss", &["-H", "-tuln", "-p"]).lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(proto), Some(local)) = (f.first(), f.get(4)) else { continue };
        let Some((address, port)) = local.rsplit_once(':') else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        if address.starts_with("127.") || address.contains("::1]") || address == "[::1]" || address.contains("%lo") {
            continue;
        }
        // DHCP, SSDP, WS-Discovery, mDNS and the ephemeral reply range are always allowed or needed.
        if *proto == "udp" && (matches!(port, 68 | 546 | 1900 | 3702 | 5353) || (32768..61000).contains(&port)) {
            continue;
        }
        let what = format!("{proto} {port}");
        if allowed.iter().any(|a| lets_in(a, proto, port)) {
            continue;
        }
        let process = line.split("((\"").nth(1).and_then(|r| r.split('"').next()).map(|n| n.trim_start_matches('.').trim_end_matches("-wrapped").to_string());
        let name = match process.filter(|n| !n.is_empty()) {
            Some(n) => {
                let mut letters = n.chars();
                letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
            }
            None => match KNOWN_PORTS.iter().find(|(p, n, _)| p == proto && *n == port) {
                Some((.., name)) => name.to_string(),
                None => continue,
            },
        };
        match out.iter_mut().find(|l| l.name == name) {
            Some(l) if !l.what.contains(&what) => l.what.push(what),
            Some(_) => {}
            None => out.push(Listening { name, what: vec![what] }),
        }
    }
    out
}

fn lets_in(rule: &str, proto: &str, port: u16) -> bool {
    let Some((p, ports)) = rule.split_once(' ') else { return false };
    let (lo, hi) = ports.split_once('-').unwrap_or((ports, ports));
    p == proto && lo.parse::<u16>().is_ok_and(|lo| lo <= port) && hi.parse::<u16>().is_ok_and(|hi| port <= hi)
}

/// "@1730612345" from `--timestamp=unix`.
fn seconds(text: &str) -> Option<i64> {
    text.trim().strip_prefix('@')?.parse().ok().filter(|s| *s > 0)
}

/// The disk holding /home.
fn disk() -> Disk {
    let source = run("findmnt", &["-n", "-o", "source", "-T", "/home"]);
    let source = source.trim();
    if source.is_empty() {
        return Disk::Unknown;
    }
    let tree: Value = serde_json::from_str(&run("lsblk", &["-J", "-s", "-o", "NAME,TYPE,FSTYPE,FSVER", source])).unwrap_or_default();
    // lsblk -s inverts the tree: the device first, then what it sits on.
    let mut found = None;
    let mut crypt = false;
    let mut stack: Vec<&Value> = tree["blockdevices"].as_array().into_iter().flatten().collect();
    while let Some(d) = stack.pop() {
        crypt |= d["type"] == "crypt";
        if d["fstype"] == "crypto_LUKS" {
            found = Some(format!("LUKS{}", d["fsver"].as_str().unwrap_or("")));
        }
        stack.extend(d["children"].as_array().into_iter().flatten());
    }
    match (crypt, found) {
        (true, Some(how)) => Disk::Encrypted(how),
        (true, None) => Disk::Encrypted(String::new()),
        _ if tree["blockdevices"].as_array().is_some_and(|l| !l.is_empty()) => Disk::Plain,
        _ => Disk::Unknown,
    }
}

/// The firmware's EFI variable is world-readable.
fn secure_boot() -> SecureBoot {
    if !Path::new("/sys/firmware/efi").exists() {
        return SecureBoot::None;
    }
    let found = std::fs::read_dir("/sys/firmware/efi/efivars").into_iter().flatten().flatten().find(|e| e.file_name().to_string_lossy().starts_with("SecureBoot-"));
    match found.and_then(|e| std::fs::read(e.path()).ok()) {
        // Four bytes of attributes, then the value.
        Some(bytes) if bytes.len() >= 5 => if bytes[4] == 1 { SecureBoot::On } else { SecureBoot::Off },
        _ => match run("mokutil", &["--sb-state"]) {
            s if s.contains("enabled") => SecureBoot::On,
            s if s.contains("disabled") => SecureBoot::Off,
            _ => SecureBoot::Unknown,
        },
    }
}

/// All ids if `id` is empty.
fn asked_of(table: &str, id: &str) -> Vec<Asked> {
    let ids: Vec<String> = if id.is_empty() {
        store(&["List", "s", table])["data"][0].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
    } else {
        vec![id.to_string()]
    };
    let mut asked: Vec<Asked> = Vec::new();
    for id in ids {
        let found = store(&["Lookup", "ss", table, &id]);
        for (app, permissions) in found["data"][0].as_object().into_iter().flatten() {
            if app.is_empty() || asked.iter().any(|a| a.app == *app && a.allowed) {
                continue;
            }
            let allowed = says_yes(table, permissions.as_array().map(Vec::as_slice).unwrap_or(&[]));
            asked.retain(|a| a.app != *app);
            asked.push(Asked { table: table.to_string(), id: id.clone(), app: app.clone(), name: app_name(app), allowed });
        }
    }
    asked.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    asked
}

/// Runs several programs: call it off the UI thread.
pub fn read() -> Status {
    let mut status = Status { agents: crate::nami::json(&["agents", "show", "--json"]).unwrap_or_default(), ..Status::default() };
    // fprintd may need D-Bus activation.
    let fingerprints = std::thread::spawn(super::fingerprints::read);
    let unit = run("systemctl", &["show", "-p", "LoadState", "-p", "ActiveState", "firewall.service"]);
    status.firewall.installed = unit.lines().any(|l| l == "LoadState=loaded");
    status.firewall.running = unit.lines().any(|l| l == "ActiveState=active");
    status.firewall.allowed = gathered(section(&std::fs::read_to_string(FIREWALL_CONF).unwrap_or_default(), "allow"));
    let mut from_apps = Vec::new();
    let mut files: Vec<_> = [FIREWALL_DIR, FIREWALL_NOW].into_iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "conf")).collect();
    files.sort();
    for file in files {
        from_apps.extend(section(&std::fs::read_to_string(file).unwrap_or_default(), "allow"));
    }
    status.firewall.from_apps = gathered(from_apps);

    let (camera, microphone) = packaged();
    // busctl takes ~50 ms per call.
    let asked_all: Vec<Vec<Asked>> = std::thread::scope(|s| {
        let each: Vec<_> = KINDS.iter().map(|(_, _, table, id)| s.spawn(move || asked_of(table, id))).collect();
        each.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    for ((_, _, _, id), asked) in KINDS.iter().zip(asked_all) {
        status.asked.push(asked);
        status.packaged.push(match *id {
            "camera" => camera.clone(),
            "microphone" => microphone.clone(),
            _ => Vec::new(),
        });
    }

    let mut allowed: Vec<String> = status.firewall.allowed.iter().chain(&status.firewall.from_apps).flat_map(|(_, w)| w.clone()).collect();
    allowed.sort();
    status.listening = if status.firewall.installed { listening(&allowed) } else { Vec::new() };

    // systemd prints properties by name, not in the order requested.
    let timer = run("systemctl", &["show", "--timestamp=unix", "-p", "LastTriggerUSec", "-p", "NextElapseUSecRealtime", "-p", "UnitFileState", super::updates::TIMER]);
    let field = |name: &str| timer.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')).and_then(seconds);
    status.updates.last = field("LastTriggerUSec");
    status.updates.next = field("NextElapseUSecRealtime");
    status.updates.failed = run("systemctl", &["show", "-p", "Result", "--value", "nami-update.service"]).trim() != "success";
    status.updates.on = timer.lines().find_map(|l| l.strip_prefix("UnitFileState=")).map(|s| s == "enabled");
    status.disk = disk();
    status.secure_boot = secure_boot();
    // geoclue answers no app without a desktop agent, and namiOS has none.
    let geoclue = Path::new("/run/current-system/sw/share/dbus-1/system-services/org.freedesktop.GeoClue2.service").exists();
    status.location = geoclue.then(|| run("pgrep", &["-x", "gnome-shell"]).trim().is_empty().then_some(false).unwrap_or(true));
    status.fingerprints = fingerprints.join().unwrap_or_default();
    status
}

fn when(at: i64) -> String {
    let tm = crate::clock::local;
    let format = |tm: &libc::tm, f: &std::ffi::CStr| {
        let mut buffer = [0u8; 64];
        let n = unsafe { libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), f.as_ptr(), tm) };
        String::from_utf8_lossy(&buffer[..n]).into_owned()
    };
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let (then, today) = (tm(at), tm(now));
    let days = (today.tm_year - then.tm_year) * 366 + (today.tm_yday - then.tm_yday);
    let time = format(&then, c"%H:%M");
    match days {
        0 => format!("today at {time}"),
        1 => format!("yesterday at {time}"),
        -1 => format!("tomorrow at {time}"),
        _ => format!("{} at {time}", format(&then, c"%a %-d %b")),
    }
}

/// Written with `content:` or directly.
fn in_file(g: &Shell) -> &Value {
    let file = &g.system["files"][FIREWALL_CONF];
    if file.get("content").is_some() { &file["content"] } else { file }
}

/// Applies right away after an admin's password; `about` is the prompt's text.
fn change(g: &mut Shell, op: Value, about: &str, cx: &mut Context<Shell>) {
    g.edit_saying(true, op, about, cx);
    g.apply_now(cx);
}

fn allow(g: &mut Shell, name: &str, what: Vec<String>, cx: &mut Context<Shell>) {
    change(g, json!({ "set": { "path": ["files", FIREWALL_CONF, "allow", name], "value": what } }), &format!("Allowing incoming connections for {name}."), cx);
}

const PHONES: &str = "KDE Connect";

/// KDE Connect's port 1716, TCP and UDP; `None` when no firewall is running.
pub fn phones_let_in() -> Option<bool> {
    let unit = run("systemctl", &["show", "-p", "ActiveState", "firewall.service"]);
    if !unit.lines().any(|l| l == "ActiveState=active") {
        return None;
    }
    let mut rules: Vec<String> = section(&std::fs::read_to_string(FIREWALL_CONF).unwrap_or_default(), "allow").into_iter().map(|(_, w)| w).collect();
    for file in std::fs::read_dir(FIREWALL_DIR).into_iter().flatten().flatten() {
        rules.extend(section(&std::fs::read_to_string(file.path()).unwrap_or_default(), "allow").into_iter().map(|(_, w)| w));
    }
    Some(["tcp", "udp"].iter().all(|p| rules.iter().any(|r| lets_in(r, p, 1716))))
}

/// Blocking only removes the rule added for phones.
pub(super) fn let_phones_in(g: &mut Shell, yes: bool, cx: &mut Context<Shell>) {
    let there = !in_file(g)["allow"][PHONES].is_null();
    if yes && !there {
        let what = PRESETS.iter().find(|(n, _)| *n == PHONES).map(|(_, w)| w.iter().map(|w| w.to_string()).collect()).unwrap_or_default();
        allow(g, PHONES, what, cx);
    } else if !yes && there {
        change(g, json!({ "unset": { "path": ["files", FIREWALL_CONF, "allow", PHONES] } }), &format!("Blocking incoming connections for {PHONES}."), cx);
    }
}

pub fn tell_store(asked: &Asked, yes: bool) {
    let table = asked.table.as_str();
    if table == "screencast" {
        store(&["DeletePermission", "sss", table, &asked.id, &asked.app]);
        return;
    }
    let word = match (table, yes) {
        ("location", true) => "EXACT",
        ("location", false) => "NONE",
        (_, true) => "yes",
        (_, false) => "no",
    };
    let mut line = vec!["SetPermission", "sbssas", table, "true", &asked.id, &asked.app];
    // Location's extra value is the last-asked time: 0 (never).
    if table == "location" {
        line.extend(["2", word, "0"]);
    } else {
        line.extend(["1", word]);
    }
    store(&line);
}

fn answer(asked: Asked, yes: bool, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let status = cx.background_executor().spawn(async move {
            tell_store(&asked, yes);
            read()
        }).await;
        let _ = this.update(cx, |g, cx| {
            g.os.settings.live.privacy = status;
            cx.notify();
        });
    })
    .detach();
}

/// `nami-gui --privacy`, for scripts and checks.
pub fn said_all(status: &Status) -> String {
    let yes = |b: bool| if b { "yes" } else { "no" };
    let mut out = format!("firewall installed={} running={}\n", yes(status.firewall.installed), yes(status.firewall.running));
    for (name, what) in &status.firewall.allowed {
        out += &format!("allowed {name}: {}\n", what.join(", "));
    }
    for (name, what) in &status.firewall.from_apps {
        out += &format!("from-app {name}: {}\n", what.join(", "));
    }
    for l in &status.listening {
        out += &format!("listening {}: {}\n", l.name, l.what.join(", "));
    }
    for (i, (label, ..)) in KINDS.iter().enumerate() {
        for a in status.asked.get(i).into_iter().flatten() {
            out += &format!("permission {label}: {} ({}) {}\n", a.app, a.name, yes(a.allowed));
        }
        for app in status.packaged.get(i).into_iter().flatten() {
            out += &format!("packaged {label}: {app}\n");
        }
    }
    out += &format!("updates last={} next={} on={}\n", status.updates.last.unwrap_or(0), status.updates.next.unwrap_or(0), match status.updates.on { Some(true) => "yes", Some(false) => "no", None => "unknown" });
    out += &format!("disk {}\n", match &status.disk {
        Disk::Encrypted(how) => format!("encrypted {how}"),
        Disk::Plain => "plain".to_string(),
        Disk::Unknown => "unknown".to_string(),
    });
    out += &format!("secure-boot {}\n", match status.secure_boot {
        SecureBoot::On => "on",
        SecureBoot::Off => "off",
        SecureBoot::None => "none",
        SecureBoot::Unknown => "unknown",
    });
    out += &format!("location {}\n", match status.location {
        None => "none",
        Some(false) => "unused",
        Some(true) => "used",
    });
    out += &match &status.fingerprints {
        super::fingerprints::Reader::Unknown => "fingerprints unknown\n".to_string(),
        super::fingerprints::Reader::NoFprintd => "fingerprints absent\n".to_string(),
        super::fingerprints::Reader::NoReader => "fingerprints none\n".to_string(),
        super::fingerprints::Reader::Here { name, fingers, stages, swipe } => format!("fingerprints reader stages={stages} swipe={} fingers={} name={name}\n", yes(*swipe), fingers.join(",")),
    };
    out
}

/// `--privacy` and `--privacy-answer <table> <id> <app> yes|no`; returns whether `args` was one.
pub fn command(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("--privacy") => print!("{}", said_all(&read())),
        Some("--privacy-answer") if args.len() == 5 => {
            let asked = Asked { table: args[1].clone(), id: args[2].clone(), app: args[3].clone(), name: String::new(), allowed: false };
            tell_store(&asked, args[4] == "yes");
        }
        _ => return false,
    }
    true
}

fn quiet(text: impl Into<String>) -> AnyElement {
    div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(text.into()).into_any_element()
}

fn note(text: &str) -> Div {
    crate::look::footnote(text.to_string())
}

fn firewall_cards(g: &mut Shell, cx: &mut Context<Shell>) -> Vec<Div> {
    let admin = g.may_change();
    let status = g.os.settings.live.privacy.firewall.clone();
    // system.nami is the target; the applied state may lag briefly.
    let on = status.installed && if admin { in_file(g)["on"].as_bool().unwrap_or(true) } else { status.running };
    let yours: Vec<(String, Vec<String>)> = if admin {
        in_file(g)["allow"].as_object().into_iter().flatten().map(|(name, v)| {
            let what = match v {
                Value::Array(l) => l.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                Value::String(s) => vec![s.clone()],
                _ => Vec::new(),
            };
            (name.clone(), what)
        }).collect()
    } else {
        status.allowed.clone()
    };
    let busy = g.busy();
    let hint = match (status.installed, on, status.running) {
        (false, ..) => "Off. Other computers on the network can connect to any service on this computer.",
        (true, true, true) => "Other computers can connect only to the apps and ports allowed below. Outgoing connections aren't affected.",
        (true, true, false) if busy => "Turning on…",
        (true, true, false) => "The firewall is on but not active yet. Restart the computer to activate it.",
        (true, false, true) if busy => "Turning off…",
        (true, false, _) => "Off. Other computers on the network can connect to any service on this computer.",
    };
    let control = if admin {
        super::preferences::said_switch(switch("firewall-on".into(), on), "Firewall", on)
            .stop(cx)
            .on_click(cx.listener(move |g, _, _, cx| {
                if g.os.settings.live.privacy.firewall.installed {
                    change(g, json!({ "set": { "path": ["files", FIREWALL_CONF, "on"], "value": !on } }), if on { "Turning off the firewall." } else { "Turning on the firewall." }, cx);
                } else {
                    change(g, json!({ "add": { "path": ["packages"], "value": "firewall" } }), "Turning on the firewall.", cx);
                }
            }))
            .into_any_element()
    } else {
        super::locked(true, super::preferences::said_switch(switch("firewall-on".into(), on), "Firewall", on))
    };
    let mut cards = vec![card("Firewall", vec![row("Firewall", hint, control, true)])];
    if !on {
        return cards;
    }

    let mut rows: Vec<Div> = Vec::new();
    for (name, what) in &yours {
        let remove = admin.then(|| {
            let name = name.clone();
            pill(ElementId::Name(format!("disallow-{name}").into()), "Remove", false)
                .stop(cx)
                .on_click(cx.listener(move |g, _, _, cx| {
                    let about = format!("Blocking incoming connections for {name}.");
                    change(g, json!({ "unset": { "path": ["files", FIREWALL_CONF, "allow", name] } }), &about, cx)
                }))
                .into_any_element()
        });
        rows.push(row(name, &said(what), remove.unwrap_or_else(|| div().into_any_element()), false));
    }
    for (name, what) in &status.from_apps {
        rows.push(row(name, &format!("{}. Added by the app.", said(what)), div().into_any_element(), false));
    }
    let mut allowed_names: Vec<&str> = yours.iter().map(|(n, _)| n.as_str()).collect();
    allowed_names.extend(status.from_apps.iter().map(|(n, _)| n.as_str()));
    for l in g.os.settings.live.privacy.listening.clone() {
        let hint = format!("Listening on {}. Incoming connections are blocked.", said(&l.what));
        let control = if admin {
            let (name, what) = (l.name.clone(), l.what.clone());
            pill(ElementId::Name(format!("allow-{}", l.name).into()), "Allow", false)
                .stop(cx)
                .on_click(cx.listener(move |g, _, _, cx| allow(g, &name, what.clone(), cx)))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        rows.push(row(&l.name, &hint, control, false));
    }
    if admin {
        let presets = div().flex().flex_wrap().gap(px(6.)).children(PRESETS.iter().filter(|(name, _)| !allowed_names.contains(name)).map(|(name, what)| {
            let name = *name;
            pill(ElementId::Name(format!("preset-{name}").into()), name, false)
                .stop(cx)
                .on_click(cx.listener(move |g, _, _, cx| allow(g, name, what.iter().map(|w| w.to_string()).collect(), cx)))
        }));
        // Separate row so the names wrap below it.
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(crate::look::shape::MODULE_INSET))
                .py(px(10.))
                .border_b_1()
                .border_color(color::hairline())
                .child(div().text_size(px(text::BODY)).child("Add App"))
                .child(presets),
        );
        let udp = g.os.settings.port_udp;
        let typed = g.os.settings.port.read(cx).content.trim().to_string();
        let port = typed.parse::<u16>().ok().filter(|p| *p > 0);
        let custom = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().w(px(120.)).child(g.os.settings.port.clone()))
            .child(crate::look::segments()
                .child(crate::look::segment("port-tcp", "TCP", !udp).role(gpui::Role::RadioButton).aria_label("TCP").aria_toggled(if udp { gpui::Toggled::False } else { gpui::Toggled::True }).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                    g.os.settings.port_udp = false;
                    cx.notify();
                })))
                .child(crate::look::segment("port-udp", "UDP", udp).role(gpui::Role::RadioButton).aria_label("UDP").aria_toggled(if udp { gpui::Toggled::True } else { gpui::Toggled::False }).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                    g.os.settings.port_udp = true;
                    cx.notify();
                }))))
            .child(button("port-allow", "Allow", false, port.is_some()).when_some(port, |b, port| {
                b.stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                    let proto = if g.os.settings.port_udp { "udp" } else { "tcp" };
                    g.os.settings.port.update(cx, |f, cx| f.set(cx, ""));
                    allow(g, &format!("Port {port}"), vec![format!("{proto} {port}")], cx);
                }))
            }));
        rows.push(row("Port", if typed.is_empty() || port.is_some() { "Allow a port for another program." } else { "Enter a number from 1 to 65535." }, custom.into_any_element(), true));
    } else if rows.is_empty() {
        rows.push(row("No connections allowed", "An administrator can allow incoming connections.", div().into_any_element(), true));
    }
    cards.push(card("Allowed Incoming Connections", rows).child(note("Always allowed: network discovery of computers and printers, containers, virtual machines and your tailnet.")));
    cards
}

fn and_list(words: &[String]) -> String {
    match words.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

fn permissions_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let status = g.os.settings.live.privacy.clone();
    let mut lines: Vec<(Option<(&str, &str)>, String, String, AnyElement, bool)> = Vec::new();
    let mut nobody: Vec<String> = Vec::new();
    for (i, (label, icon, _, _)) in KINDS.iter().enumerate() {
        let asked = status.asked.get(i).cloned().unwrap_or_default();
        let packaged = status.packaged.get(i).cloned().unwrap_or_default();
        if asked.is_empty() && packaged.is_empty() {
            nobody.push(label.to_string());
            continue;
        }
        // A single app named like the kind (GNOME's Camera) is listed once.
        let alone = once_said(label, &asked, &packaged);
        if !alone {
            lines.push((Some((label, icon)), String::new(), String::new(), div().into_any_element(), false));
        }
        for a in asked {
            let (on, name) = (a.allowed, a.name.clone());
            let id = format!("permission-{}-{}-{}", a.table, a.id, a.app);
            let hint = if a.table == "screencast" { "Can share the screen again without asking." } else if on { "Allowed." } else { "Not allowed." };
            let control = super::preferences::said_switch(switch(ElementId::Name(id.into()), on), &format!("{label}: {name}"), on)
                .stop(cx)
                .on_click(cx.listener(move |_, _, _, cx| answer(a.clone(), !on, cx)));
            lines.push((None, name, hint.to_string(), control.into_any_element(), !alone));
        }
        if !packaged.is_empty() {
            lines.push((None, and_list(&packaged), "Always allowed by how the app is packaged.".to_string(), div().into_any_element(), true));
        }
    }
    if !nobody.is_empty() {
        lines.push((None, if lines.is_empty() { "No apps have requested access".to_string() } else { "No apps have requested access to".to_string() }, format!("{}.", and_list(&nobody)), div().into_any_element(), false));
    }
    let n = lines.len();
    let rows = lines.into_iter().enumerate().map(|(i, (head, name, hint, control, indent))| match head {
        Some((label, icon)) => div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(crate::look::shape::MODULE_INSET))
            .pt(px(12.))
            .pb(px(2.))
            .child(crate::icons::glyph(icon, 16., color::muted()))
            .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::muted())).child(label.to_string())),
        None => row(&name, &hint, control, i + 1 == n).when(indent, |r| r.pl(px(39.))),
    }).collect();
    card("App Permissions", rows).child(note("Apps from Flathub ask for permission first, and you can turn access off here. Apps from the catalog aren't sandboxed and can use these without asking."))
}

fn once_said(label: &str, asked: &[Asked], packaged: &[String]) -> bool {
    matches!(asked, [a] if a.name.eq_ignore_ascii_case(label)) && packaged.is_empty()
}

fn mine<'a>(g: &'a Shell, path: &[&str]) -> &'a Value {
    path.iter().fold(&g.user, |v, k| &v[*k])
}

fn lock_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let with_screen = mine(g, &["namios", "power", "lock-with-screen"]).as_bool().unwrap_or(true);
    let after = mine(g, &["namios", "power", "screen-off"]).as_str().map(str::to_string).or_else(|| mine(g, &["namios", "power", "screen-off"]).as_i64().map(|n| n.to_string())).unwrap_or_else(|| "10".to_string());
    // Screen-off timing lives in Battery & Power.
    let power = super::preferences::label_of(Part::Power);
    let screen = match (with_screen, after.as_str()) {
        (false, _) => "The screen turns off without locking.".to_string(),
        (true, "never") => format!("The screen is set to never turn off, in {power}."),
        (true, "1") => format!("After 1 minute of inactivity, set in {power}."),
        (true, n) => format!("After {n} minutes of inactivity, set in {power}."),
    };
    let lock_screen = super::preferences::said_switch(switch("privacy-lock-screen".into(), with_screen), "Lock when the screen turns off", with_screen)
        .stop(cx)
        .on_click(cx.listener(move |g, _, _, cx| super::setup::set_now(g, json!(["namios", "power", "lock-with-screen"]), json!(!with_screen), cx)));
    let on_sleep = mine(g, &["namios", "power", "lock-on-sleep"]).as_bool().unwrap_or(true);
    let sleep = super::preferences::said_switch(switch("privacy-lock-sleep".into(), on_sleep), "Ask for the password after sleep", on_sleep)
        .stop(cx)
        .on_click(cx.listener(move |g, _, _, cx| super::setup::set_now(g, json!(["namios", "power", "lock-on-sleep"]), json!(!on_sleep), cx)));
    let notes = mine(g, &["namios", "lock", "notifications"]).as_str().unwrap_or("app").to_string();
    let said = [("show", "Show Previews"), ("app", "App Name Only"), ("hide", "Don't Show")].map(|(v, l)| (v.to_string(), l.to_string())).to_vec();
    let choices = super::preferences::choice_popup("lock-notes".into(), "Notifications on the lock screen", said, &notes, |g, value, cx| super::setup::set_now(g, json!(["namios", "lock", "notifications"]), json!(value), cx), cx);
    card("Screen Lock", vec![
        row("Lock when the screen turns off", &screen, lock_screen.into_any_element(), false),
        row("Ask for the password after sleep", "The computer is locked when it wakes.", sleep.into_any_element(), false),
        row("Notifications on the lock screen", "Notifications that arrive while the screen is locked.", choices.into_any_element(), true),
    ])
}

fn weather_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let on = mine(g, crate::settings_index::WEATHER).as_bool().unwrap_or(true);
    let place = mine(g, &["namios", "weather", "place"]).as_str().is_some_and(|p| !p.trim().is_empty());
    let menu_bar = super::preferences::label_of(Part::MenuBar);
    let said = match (on, place) {
        (false, _) => "Off. Nothing is sent, unless a Weather widget is on the desktop.".to_string(),
        (true, false) => "Every 30 minutes, Open-Meteo is sent the coordinates of your time zone's main city. Not your location.".to_string(),
        (true, true) => format!("Every 30 minutes, Open-Meteo is sent the place you set in {menu_bar}, then its coordinates. Not your location."),
    };
    let toggle = super::preferences::said_switch(switch("privacy-weather".into(), on), "Show weather", on)
        .stop(cx)
        .on_click(cx.listener(move |g, _, _, cx| super::setup::set_now(g, json!(crate::settings_index::WEATHER), json!(!on), cx)));
    card("Weather", vec![row("Show weather", &said, toggle.into_any_element(), true)])
}

fn updates_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let status = g.os.settings.live.privacy.updates.clone();
    let may = g.may_change();
    let off = if may { !super::updates::automatic(g) } else { status.on == Some(false) };
    let mut said = Vec::new();
    match (status.last, off) {
        (_, true) => said.push("Updates install when you click Update Now in Updates.".to_string()),
        (Some(at), false) => said.push(format!("Last checked {}{}.", when(at), if status.failed { ", but the update failed" } else { "" })),
        (None, false) => said.push("Not checked yet.".to_string()),
    }
    if let (Some(next), false) = (status.next, off) {
        said.push(format!("Next check {}.", when(next)));
    }
    // Automatic updates are toggled in Updates.
    said.push("Security fixes come with the daily update for the system and its apps, and take effect after a restart.".to_string());
    let to_updates = pill("privacy-to-updates".into(), "Updates…", false).stop(cx).on_click(cx.listener(|g, _, window, cx| g.go(Page::Updates, window, cx)));
    said.insert(0, if off { "Off." } else { "On." }.to_string());
    card("Updates", vec![row("Automatic updates", &said.join(" "), to_updates.into_any_element(), true)])
}

fn safety_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let status = g.os.settings.live.privacy.clone();
    let good = |text: &str| div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::good())).child(text.to_string()).into_any_element();
    let (disk_said, disk_hint, disk_plain) = match &status.disk {
        Disk::Encrypted(how) if how.is_empty() => (good("Encrypted"), "The disk can't be read without its password, even if it's removed from the computer.".to_string(), false),
        Disk::Encrypted(how) => (good(&format!("Encrypted ({how})")), "The disk can't be read without its password, even if it's removed from the computer.".to_string(), false),
        Disk::Plain => (quiet("Not encrypted"), "Anyone with physical access can read your files from a USB drive or by removing the disk. To encrypt the disk, back up your files and reinstall namiOS.".to_string(), true),
        Disk::Unknown => (quiet("Unknown"), String::new(), false),
    };
    let disk_control = if disk_plain {
        div().flex().items_center().gap(px(10.)).child(disk_said).child(
            pill("privacy-encrypt-how".into(), "Learn More…", false).stop(cx).on_click(|_, _, _| {
                crate::bounded::go(std::process::Command::new("xdg-open").arg(ENCRYPT_HOW));
            }),
        ).into_any_element()
    } else {
        disk_said
    };
    let (boot_said, boot_hint) = match status.secure_boot {
        SecureBoot::On => (good("On"), "The computer starts only signed software. namiOS is signed with this computer's own key."),
        SecureBoot::Off => (quiet("Off"), "The computer starts any system on its disk or a USB drive. To turn on Secure Boot, open the firmware settings at startup (often F2 or Del). namiOS then asks once to add its key."),
        SecureBoot::None => (quiet("Not Supported"), "This computer started in legacy BIOS mode, which doesn't support Secure Boot."),
        SecureBoot::Unknown => (quiet("Unknown"), ""),
    };
    let mut rows = vec![row("Disk encryption", &disk_hint, disk_control, false), row("Secure Boot", boot_hint, boot_said, status.location.is_none())];
    if let Some(used) = status.location {
        rows.push(row("Location services", if used { "Apps can ask for this computer's location. You're asked before each app gets access." } else { "No app on this computer can access its location. Weather and Night light use the time zone." }, quiet(if used { "On" } else { "Off" }), true));
    }
    card("Security", rows)
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let firewall = firewall_cards(g, cx);
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .children(super::lock_row(g, "privacy-unlock", cx))
        .children(firewall)
        .child(permissions_card(g, cx))
        .child(lock_card(g, cx))
        .children(super::fingerprints::card(g, cx))
        .child(updates_card(g, cx))
        .child(weather_card(g, cx))
        .child(safety_card(g, cx))
        .child(agents_card(g, cx))
        .child(developer_card(g, cx))
}

fn agents_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let now = g.os.settings.live.privacy.agents.clone();
    // (The computer's rules: an administrator's to change.)
    let admin = g.admin();
    let toggle = |id: &'static str, name: &str, on: bool, what: &'static str, cx: &mut Context<Shell>| {
        super::preferences::said_switch(switch(id.into(), on), name, on).stop(cx).on_click(cx.listener(move |_, _, _, cx| set_agents(what, !on, cx))).into_any_element()
    };
    let mut rows = vec![row("Requests", "Agents can ask to change this computer. You approve each change.", toggle("privacy-requests", "Requests", now.requests, "requests", cx), !admin)];
    if admin {
        rows.push(row("Dangerously skip permissions", "Agents change this computer without asking and without your password. Any program you run can then do the same.", toggle("privacy-skip", "Dangerously skip permissions", now.skip, "dangerously-skip-permissions", cx), true));
    }
    card("AI Agents", rows)
}

/// `nami agents <what> on|off`; the second of them asks for the password itself.
fn set_agents(what: &'static str, on: bool, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let (done, status) = cx.background_executor().spawn(async move { (crate::nami::set_agents(what, on), read()) }).await;
        let _ = this.update(cx, |g, cx| {
            if let Err(e) = done {
                g.problem = Some(crate::Problem::of("Couldn't change what agents can do.", &e));
            }
            g.os.settings.live.privacy = status;
            super::requests::look(cx);
            cx.notify();
        });
    })
    .detach();
}

/// Shows the files behind Settings, plus Terminal and Components, in the sidebar.
fn developer_card(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let on = g.dev.on;
    let toggle = super::preferences::said_switch(switch("privacy-developer".into(), on), "Developer Mode", on).stop(cx).on_click(cx.listener(move |g, _, _, cx| g.set_dev(!on, cx)));
    card("", vec![row("Developer Mode", "Shows Terminal, Components and the files behind Settings in the sidebar.", toggle.into_any_element(), true)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(name: &str) -> Asked {
        Asked { table: "devices".into(), id: "camera".into(), app: format!("org.example.{name}"), name: name.into(), allowed: true }
    }

    #[test]
    fn an_app_named_as_what_it_asked_for_is_said_once() {
        assert!(once_said("Camera", &[asked("Camera")], &[]));
        assert!(!once_said("Camera", &[asked("Cheese")], &[]));
        assert!(!once_said("Camera", &[asked("Camera"), asked("Cheese")], &[]));
        assert!(!once_said("Camera", &[asked("Camera")], &["Zoom".to_string()]));
    }
}
