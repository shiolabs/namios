//! DNS on Settings' Network page: a connection's servers, its network's own, typed ones, or
//! encrypted (DNS over TLS). NetworkManager keeps them with the connection and gives them to
//! systemd-resolved. Encrypted is strict (`dns-over-tls` yes): resolved never asks unencrypted.

use std::net::{IpAddr, Ipv4Addr};
use std::process::Command;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, Entity, div, rgb};

use super::preferences::{Live, Part, card, choice_popup, row};
use crate::input::TextInput;
use crate::look::{Stop, group_row, placed, push_button, px, text};
use crate::ui::{color, pill};
use crate::wifi::fields;
use crate::Shell;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Automatic,
    Manual,
    Encrypted,
}

const MODES: [(Mode, &str); 3] = [(Mode::Automatic, "Automatic"), (Mode::Manual, "Manual"), (Mode::Encrypted, "Encrypted")];

pub struct Provider {
    name: &'static str,
    host: &'static str,
    v4: [&'static str; 2],
    v6: [&'static str; 2],
}

/// By name; as each one's own documentation has them (2026-12-27):
/// developers.cloudflare.com/1.1.1.1/encryption/dns-over-tls,
/// developers.google.com/speed/public-dns/docs/using and /dns-over-tls,
/// quad9.net/service/service-addresses-and-features (its recommended service).
const PROVIDERS: [Provider; 3] = [
    Provider { name: "Cloudflare", host: "one.one.one.one", v4: ["1.1.1.1", "1.0.0.1"], v6: ["2606:4700:4700::1111", "2606:4700:4700::1001"] },
    Provider { name: "Google Public DNS", host: "dns.google", v4: ["8.8.8.8", "8.8.4.4"], v6: ["2001:4860:4860::8888", "2001:4860:4860::8844"] },
    Provider { name: "Quad9", host: "dns.quad9.net", v4: ["9.9.9.9", "149.112.112.112"], v6: ["2620:fe::fe", "2620:fe::9"] },
];

const CUSTOM: &str = "custom";

/// `dns-over-tls`: NetworkManager's numbers for its default and yes.
const TLS_DEFAULT: &str = "-1";
const TLS_YES: &str = "2";

/// A connection's DNS settings, as NetworkManager keeps them.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Settings {
    v4: Vec<String>,
    v6: Vec<String>,
    /// `ignore-auto-dns`: the network's own servers left out.
    own4: bool,
    own6: bool,
    tls: String,
}

/// A server as NetworkManager writes it: `9.9.9.9#dns.quad9.net`.
fn split(server: &str) -> (&str, &str) {
    server.split_once('#').unwrap_or((server, ""))
}

impl Settings {
    fn automatic() -> Settings {
        Settings { tls: TLS_DEFAULT.into(), ..Default::default() }
    }

    /// Only these servers, neither family's from the network. `host`: over TLS, its certificate's name.
    fn only(servers: &[IpAddr], host: Option<&str>) -> Settings {
        let said = |v4: bool| servers.iter().filter(|a| a.is_ipv4() == v4).map(|a| host.map_or_else(|| a.to_string(), |h| format!("{a}#{h}"))).collect();
        Settings { v4: said(true), v6: said(false), own4: true, own6: true, tls: if host.is_some() { TLS_YES } else { TLS_DEFAULT }.into() }
    }

    fn servers(&self) -> impl Iterator<Item = &String> {
        self.v4.iter().chain(&self.v6)
    }

    fn mode(&self) -> Mode {
        if self.tls == TLS_YES {
            Mode::Encrypted
        } else if self.servers().next().is_some() {
            Mode::Manual
        } else {
            Mode::Automatic
        }
    }

    /// `nmcli connection modify`'s, all of them each time.
    fn args(&self) -> Vec<String> {
        let yes = |on: bool| if on { "yes" } else { "no" }.to_string();
        let pairs = [
            ("ipv4.dns", self.v4.join(",")),
            ("ipv4.ignore-auto-dns", yes(self.own4)),
            ("ipv6.dns", self.v6.join(",")),
            ("ipv6.ignore-auto-dns", yes(self.own6)),
            ("connection.dns-over-tls", self.tls.clone()),
        ];
        pairs.into_iter().flat_map(|(k, v)| [k.to_string(), v]).collect()
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Connection {
    pub uuid: String,
    name: String,
    wifi: bool,
    /// While it's connected.
    device: Option<String>,
    method4: String,
    method6: String,
    settings: Settings,
    now: Option<InUse>,
}

const ASKED: &str = "connection.id,connection.uuid,connection.type,ipv4.method,ipv4.dns,ipv4.ignore-auto-dns,ipv6.method,ipv6.dns,ipv6.ignore-auto-dns,connection.dns-over-tls";

/// `nmcli -t -f ASKED connection show uuid … uuid …`: each connection from its `connection.id` on.
fn connections_in(said: &str) -> Vec<Connection> {
    let mut all: Vec<Connection> = Vec::new();
    for line in said.lines() {
        let f = fields(line);
        let Some((key, value)) = f.split_first().map(|(k, v)| (k.as_str(), v.join(":"))) else { continue };
        if key == "connection.id" {
            all.push(Connection { name: value, settings: Settings::automatic(), ..Default::default() });
            continue;
        }
        let Some(c) = all.last_mut() else { continue };
        let list = || value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>();
        match key {
            "connection.uuid" => c.uuid = value,
            "connection.type" => c.wifi = value == "802-11-wireless",
            "ipv4.method" => c.method4 = value,
            "ipv6.method" => c.method6 = value,
            "ipv4.dns" => c.settings.v4 = list(),
            "ipv6.dns" => c.settings.v6 = list(),
            "ipv4.ignore-auto-dns" => c.settings.own4 = value == "yes",
            "ipv6.ignore-auto-dns" => c.settings.own6 = value == "yes",
            "connection.dns-over-tls" => c.settings.tls = value.split_whitespace().next().unwrap_or(TLS_DEFAULT).to_string(),
            _ => {}
        }
    }
    all
}

/// Servers may be set only where the family has addresses of its own.
fn takes(method: &str) -> bool {
    matches!(method, "auto" | "manual" | "dhcp")
}

impl Connection {
    /// Without the servers its address settings can't have; an error when none are left.
    fn fitted(&self, mut want: Settings) -> Result<Settings, String> {
        let had = want.servers().next().is_some();
        for (method, servers) in [(&self.method4, &mut want.v4), (&self.method6, &mut want.v6)] {
            if !takes(method) {
                servers.clear();
            }
        }
        if had && want.servers().next().is_none() {
            return Err(format!("{} is off for {}. Enter an {} address.", if takes(&self.method4) { "IPv6" } else { "IPv4" }, self.name, if takes(&self.method4) { "IPv4" } else { "IPv6" }));
        }
        Ok(want)
    }
}

/// What systemd-resolved uses for a connected device.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct InUse {
    /// The one it asks now first.
    servers: Vec<(IpAddr, String)>,
    tls: bool,
    /// It answers for every name, not only its own domains'.
    general: bool,
}

fn address(bytes: &[u8]) -> Option<IpAddr> {
    <[u8; 4]>::try_from(bytes).map(IpAddr::from).or_else(|_| <[u8; 16]>::try_from(bytes).map(IpAddr::from)).ok()
}

fn in_use(device: &str) -> Option<InUse> {
    type Server = (i32, Vec<u8>, u16, String);
    let index: i32 = std::fs::read_to_string(format!("/sys/class/net/{device}/ifindex")).ok()?.trim().parse().ok()?;
    let bus = zbus::blocking::Connection::system().ok()?;
    let service = "org.freedesktop.resolve1";
    let manager = zbus::blocking::Proxy::new(&bus, service, "/org/freedesktop/resolve1", "org.freedesktop.resolve1.Manager").ok()?;
    let path: zbus::zvariant::OwnedObjectPath = manager.call("GetLink", &(index,)).ok()?;
    let link = zbus::blocking::Proxy::new(&bus, service, path, "org.freedesktop.resolve1.Link").ok()?;
    let all: Vec<Server> = link.get_property("DNSEx").ok()?;
    let mut servers: Vec<(IpAddr, String)> = all.into_iter().filter_map(|s| Some((address(&s.1)?, s.3))).collect();
    if let Some(now) = link.get_property::<Server>("CurrentDNSServerEx").ok().and_then(|s| address(&s.1)) {
        servers.sort_by_key(|(a, _)| *a != now);
    }
    Some(InUse { servers, tls: link.get_property::<String>("DNSOverTLS").ok()? == "yes", general: link.get_property("DefaultRoute").unwrap_or(false) })
}

impl InUse {
    /// Whether resolved has what the connection's settings say.
    fn has(&self, want: &Settings) -> bool {
        let same = |s: &String| {
            let (a, host) = split(s);
            self.servers.iter().any(|(b, h)| a.parse() == Ok(*b) && h == host)
        };
        let count = want.servers().count();
        self.tls == (want.tls == TLS_YES) && (count == 0 || count == self.servers.len()) && want.servers().all(same)
    }

    fn said(&self) -> String {
        let Some((address, _)) = self.servers.first() else { return "None".into() };
        format!("{address} · {}", if self.tls { "DNS over TLS" } else { "Not encrypted" })
    }
}

fn nmcli(args: &[&str], seconds: u64) -> Result<String, String> {
    let out = crate::bounded::output(Command::new("nmcli").env("LC_ALL", "C").args(args), Duration::from_secs(seconds)).ok_or("NetworkManager didn't answer.")?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("Error: ").to_string()) }
}

fn details(uuids: &[&str]) -> Vec<Connection> {
    if uuids.is_empty() {
        return Vec::new();
    }
    let mut args = vec!["-t", "-f", ASKED, "connection", "show"];
    args.extend(uuids.iter().flat_map(|u| ["uuid", u]));
    connections_in(&nmcli(&args, 5).unwrap_or_default())
}

/// Wi-Fi's and Ethernet's, the connected ones first.
pub fn read() -> Vec<Connection> {
    let list = nmcli(&["-t", "-f", "UUID,TYPE,DEVICE", "connection", "show"], 5).unwrap_or_default();
    let devices: Vec<(String, String)> = list.lines().map(fields).filter(|f| f.len() >= 3 && matches!(f[1].as_str(), "802-11-wireless" | "802-3-ethernet")).map(|f| (f[0].clone(), f[2].clone())).collect();
    let mut all = details(&devices.iter().map(|d| d.0.as_str()).collect::<Vec<_>>());
    for c in &mut all {
        c.device = devices.iter().find(|(u, d)| *u == c.uuid && !d.is_empty()).map(|(_, d)| d.clone());
        c.now = c.device.as_deref().and_then(in_use);
    }
    all.sort_by_key(|c| (c.device.is_none(), c.name.to_lowercase()));
    all
}

/// Asked past the cache. NetworkManager's own check of the connection looks this name up too.
const CHECKED: &str = "nmcheck.gnome.org";

/// Whether a name resolves through systemd-resolved, on this device. That it doesn't exist is an answer.
fn resolves(device: &str) -> bool {
    let said = crate::bounded::output(Command::new("resolvectl").env("LC_ALL", "C").args(["query", "--cache=no", "--legend=no", "--interface", device, CHECKED]), Duration::from_secs(15));
    said.is_some_and(|o| o.status.success() || String::from_utf8_lossy(&o.stderr).contains("not found"))
}

/// Whether a name resolved after the change (`None`: not connected, so not asked).
fn change(c: &Connection, want: &Settings) -> Result<Option<bool>, String> {
    let write = |s: &Settings| {
        let args = s.args();
        let args: Vec<&str> = ["connection", "modify", "uuid", &c.uuid].into_iter().chain(args.iter().map(String::as_str)).collect();
        nmcli(&args, 20)
    };
    // As it is now, not as the page last read it.
    let before = details(&[&c.uuid]).into_iter().next().ok_or("This network isn't saved any more.")?.settings;
    write(want)?;
    let Some(device) = c.device.as_deref() else { return Ok(None) };
    // resolved has them a moment after NetworkManager.
    let there = || (0..15).any(|i| {
        std::thread::sleep(Duration::from_millis(if i == 0 { 50 } else { 200 }));
        in_use(device).is_some_and(|now| now.has(want))
    });
    let up = || nmcli(&["--wait", "45", "connection", "up", "uuid", &c.uuid], 50);
    // In place, the connection kept; connected again if NetworkManager can't.
    let done = if nmcli(&["device", "reapply", device], 20).is_ok() && there() {
        Ok(())
    } else {
        up().and_then(|_| if there() { Ok(()) } else { Err("systemd-resolved doesn't have the new settings.".to_string()) })
    };
    if let Err(why) = done {
        let back = write(&before).and_then(|_| up());
        return Err(match back {
            Ok(_) => format!("{why} The previous settings are back."),
            Err(e) => format!("{why} The previous settings couldn't be put back: {e}"),
        });
    }
    Ok(Some(resolves(device)))
}

#[derive(PartialEq, Debug)]
enum Typed {
    Addresses(Vec<IpAddr>),
    /// The start of an address: nothing wrong yet.
    Unfinished,
    Wrong(String),
}

/// Addresses with commas or spaces between. `v4`: `None` takes both families.
fn typed(said: &str, v4: Option<bool>) -> Typed {
    let family = |v4| if v4 { "IPv4" } else { "IPv6" };
    let mut all: Vec<IpAddr> = Vec::new();
    let words: Vec<&str> = said.split([',', ' ']).filter(|w| !w.is_empty()).collect();
    for (i, word) in words.iter().enumerate() {
        match word.parse::<IpAddr>() {
            Ok(a) if v4.is_some_and(|v4| v4 != a.is_ipv4()) => return Typed::Wrong(format!("{word} is an {} address.", family(a.is_ipv4()))),
            Ok(a) if a.is_unspecified() || a.is_multicast() || a == IpAddr::V4(Ipv4Addr::BROADCAST) => return Typed::Wrong(format!("{word} isn't a server's address.")),
            // systemd-resolved itself: it would ask itself.
            Ok(a) if a == IpAddr::from([127, 0, 0, 53]) || a == IpAddr::from([127, 0, 0, 54]) => return Typed::Wrong(format!("{word} is this computer's own resolver.")),
            Ok(a) if all.contains(&a) => {}
            Ok(a) => all.push(a),
            Err(_) if i + 1 == words.len() && said.ends_with(word) && starts_address(word, v4) => return Typed::Unfinished,
            Err(_) => return Typed::Wrong(format!("{word} isn't an {} address.", v4.map_or("IP", family))),
        }
    }
    Typed::Addresses(all)
}

fn starts_address(word: &str, v4: Option<bool>) -> bool {
    let dots = || {
        let parts: Vec<&str> = word.split('.').collect();
        let n = parts.len();
        n <= 4 && parts.iter().enumerate().all(|(i, p)| (p.is_empty() && i + 1 == n && i > 0) || p.parse::<u8>().is_ok_and(|v| v.to_string() == *p))
    };
    let colons = || {
        let groups: Vec<&str> = word.split(':').collect();
        groups.len() <= 9 && word.matches("::").count() <= 1 && !word.contains(":::") && groups.iter().all(|g| g.len() <= 4 && g.chars().all(|c| c.is_ascii_hexdigit()))
    };
    (v4 != Some(false) && dots()) || (v4 != Some(true) && colons())
}

/// A name a certificate can have: `dns.example.net`, not an address.
fn hostname(said: &str) -> Option<String> {
    let said = said.trim().trim_end_matches('.').to_lowercase();
    let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    (said.len() <= 253 && said.contains('.') && said.parse::<IpAddr>().is_err() && said.split('.').all(label)).then_some(said)
}

/// What the page has open, for one connection.
pub struct Form {
    /// By UUID; empty until one is picked: the first.
    network: String,
    /// Picked, and not in effect yet.
    mode: Option<Mode>,
    custom: bool,
    /// The provider being set.
    setting: Option<&'static str>,
    v4: Entity<TextInput>,
    v6: Entity<TextInput>,
    host: Entity<TextInput>,
    address: Entity<TextInput>,
    busy: bool,
    said: Option<String>,
    /// The settings last looked at, and whether a name resolved with them.
    asked: Option<(String, Settings, bool)>,
    answers: Option<bool>,
}

impl Form {
    pub fn new(cx: &mut Context<Shell>) -> Form {
        let mut field = |hint: &str| {
            let f = cx.new(|cx| TextInput::new(cx, hint, "", false));
            cx.observe(&f, |g: &mut Shell, _, cx| {
                g.os.settings.dns.said = None;
                cx.notify();
            })
            .detach();
            f
        };
        Form { network: String::new(), mode: None, custom: false, setting: None, v4: field("IPv4 addresses, e.g. 192.0.2.1"), v6: field("IPv6 addresses, e.g. 2001:db8::1"), host: field("Hostname, e.g. dns.example.net"), address: field("Address, e.g. 192.0.2.1"), busy: false, said: None, asked: None, answers: None }
    }
}

fn of(g: &Shell) -> Option<Connection> {
    let all = &g.os.settings.live.dns;
    all.iter().find(|c| c.uuid == g.os.settings.dns.network).or(all.first()).cloned()
}

fn provider_of(s: &Settings) -> Option<&'static Provider> {
    let host = s.servers().map(|v| split(v).1).next()?;
    PROVIDERS.iter().find(|p| p.host == host && s.servers().all(|v| { let (a, h) = split(v); h == host && (p.v4.contains(&a) || p.v6.contains(&a)) }))
}

fn want_provider(p: &Provider) -> Settings {
    let all: Vec<IpAddr> = p.v4.iter().chain(&p.v6).filter_map(|a| a.parse().ok()).collect();
    Settings::only(&all, Some(p.host))
}

/// The fields as the connection has them.
fn fill(g: &mut Shell, c: &Connection, cx: &mut Context<Shell>) {
    let s = &c.settings;
    let manual = s.mode() == Mode::Manual;
    let custom = s.mode() == Mode::Encrypted && provider_of(s).is_none();
    let joined = |l: &[String], on: bool| if on { l.iter().map(|v| split(v).0).collect::<Vec<_>>().join(", ") } else { String::new() };
    let all: Vec<String> = s.servers().cloned().collect();
    let host = all.first().filter(|_| custom).map(|v| split(v).1.to_string()).unwrap_or_default();
    let form = &mut g.os.settings.dns;
    form.custom = custom;
    let set = [(form.v4.clone(), joined(&s.v4, manual)), (form.v6.clone(), joined(&s.v6, manual)), (form.host.clone(), host), (form.address.clone(), joined(&all, custom))];
    for (field, said) in set {
        field.update(cx, |f, cx| f.set(cx, &said));
    }
}

fn pick_mode(g: &mut Shell, mode: Mode, cx: &mut Context<Shell>) {
    let Some(c) = of(g) else { return };
    g.os.settings.dns.said = None;
    fill(g, &c, cx);
    if mode == c.settings.mode() {
        g.os.settings.dns.mode = None;
    } else if mode == Mode::Automatic {
        apply(g, c, Settings::automatic(), cx);
    } else {
        g.os.settings.dns.mode = Some(mode);
    }
    cx.notify();
}

fn apply(g: &mut Shell, c: Connection, want: Settings, cx: &mut Context<Shell>) {
    let form = &mut g.os.settings.dns;
    if form.busy {
        return;
    }
    let want = match c.fitted(want) {
        Ok(want) => want,
        Err(why) => {
            form.said = Some(why);
            cx.notify();
            return;
        }
    };
    form.busy = true;
    form.said = None;
    form.network = c.uuid.clone();
    cx.notify();
    cx.spawn(async move |this, cx| {
        let (uuid, asked) = (c.uuid.clone(), want.clone());
        // On its own thread: an unreachable server takes seconds.
        let done = crate::bounded::apart(move || (change(&c, &want), Live::read(Part::Network))).await;
        let _ = this.update(cx, |g, cx| {
            g.os.settings.dns.busy = false;
            g.os.settings.dns.setting = None;
            let Some((done, live)) = done else { return };
            if g.os.settings_part == Part::Network {
                g.os.settings.live = live;
            }
            match done {
                Ok(answers) => {
                    let form = &mut g.os.settings.dns;
                    form.mode = None;
                    form.asked = Some((uuid, asked, answers.is_some()));
                    form.answers = answers;
                    if let Some(c) = of(g) {
                        fill(g, &c, cx);
                    }
                    if answers == Some(false) {
                        ask_again(cx);
                    }
                }
                Err(why) => g.os.settings.dns.said = Some(format!("The DNS servers couldn't be changed. {why}")),
            }
            cx.notify();
        });
    })
    .detach();
}

/// Manual's and a custom server's, as typed; `Err` says what's wrong, `Ok(None)` that it isn't whole.
fn wanted(mode: Mode, v4: &str, v6: &str, host: &str, at: &str) -> Result<Option<Settings>, String> {
    let list = |said: &str, family| match typed(said, family) {
        Typed::Addresses(a) => Ok(Some(a)),
        Typed::Unfinished => Ok(None),
        Typed::Wrong(why) => Err(why),
    };
    if mode == Mode::Manual {
        let (Some(a), Some(b)) = (list(v4, Some(true))?, list(v6, Some(false))?) else { return Ok(None) };
        let all = [a, b].concat();
        return Ok((!all.is_empty()).then(|| Settings::only(&all, None)));
    }
    let all = list(at, None)?;
    let name = hostname(host);
    if name.is_none() && host.trim().contains(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.')) {
        return Err(format!("{} isn't a hostname.", host.trim()));
    }
    Ok(match (all, name) {
        (Some(all), Some(name)) if !all.is_empty() => Some(Settings::only(&all, Some(&name))),
        _ => None,
    })
}

fn wanted_now(g: &Shell, mode: Mode, cx: &gpui::App) -> Result<Option<Settings>, String> {
    let form = &g.os.settings.dns;
    let said = |f: &Entity<TextInput>| f.read(cx).content.to_string();
    wanted(mode, &said(&form.v4), &said(&form.v6), &said(&form.host), &said(&form.address))
}

/// Whether the servers in use answer, asked as the page shows them; until they do, every 10 seconds.
fn ask(g: &mut Shell, c: &Connection, cx: &mut Context<Shell>) {
    let key = (c.uuid.clone(), c.settings.clone(), c.device.is_some());
    if g.os.settings.dns.busy || g.os.settings.dns.asked.as_ref() == Some(&key) {
        return;
    }
    g.os.settings.dns.asked = Some(key.clone());
    g.os.settings.dns.answers = None;
    // The network's own are the network's to answer for.
    let Some(device) = c.device.clone().filter(|_| c.settings.mode() != Mode::Automatic) else { return };
    cx.spawn(async move |this, cx| {
        let answers = crate::bounded::apart(move || resolves(&device)).await;
        let _ = this.update(cx, |g, cx| {
            if g.os.settings.dns.asked.as_ref() == Some(&key) {
                g.os.settings.dns.answers = answers;
                if answers == Some(false) {
                    ask_again(cx);
                }
                cx.notify();
            }
        });
    })
    .detach();
}

fn ask_again(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let mut device = None;
        loop {
            cx.background_executor().timer(Duration::from_secs(10)).await;
            let Ok(on) = this.update(cx, |g, _| {
                let c = of(g).filter(|_| g.os.settings_part == Part::Network && !g.os.settings.dns.busy && g.os.settings.dns.answers == Some(false));
                device = c.and_then(|c| c.device);
                device.is_some()
            }) else { return };
            let Some(d) = device.clone().filter(|_| on) else {
                // Looked at anew when the page is shown again.
                let _ = this.update(cx, |g, _| if !g.os.settings.dns.busy { g.os.settings.dns.asked = None });
                return;
            };
            if crate::bounded::apart(move || resolves(&d)).await == Some(true) {
                let _ = this.update(cx, |g, cx| {
                    g.os.settings.dns.answers = Some(true);
                    cx.notify();
                });
                return;
            }
        }
    })
    .detach();
}

/// Another connected network that resolves names without encryption beside this one.
fn beside<'a>(c: &Connection, all: &'a [Connection]) -> Option<&'a Connection> {
    c.now.as_ref().filter(|n| n.tls)?;
    all.iter().find(|o| o.uuid != c.uuid && o.now.as_ref().is_some_and(|n| n.general && !n.tls && !n.servers.is_empty()))
}

fn said_under(said: &str, bad: bool) -> Div {
    div().text_size(px(text::CALLOUT)).text_color(rgb(if bad { color::bad() } else { color::muted() })).child(said.to_string())
}

pub fn cards(g: &mut Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let c = of(g)?;
    ask(g, &c, cx);
    let all = g.os.settings.live.dns.clone();
    let form = &g.os.settings.dns;
    let (busy, answers, said) = (form.busy, form.answers, form.said.clone());
    let saved = c.settings.mode();
    let mode = form.mode.unwrap_or(saved);
    // A mode picked and not applied is only the form's: the rows on what's in use stay true.
    let editing = form.mode.is_some();

    // Two with one name are told apart by what they are.
    let label = |o: &Connection| if all.iter().filter(|x| x.name == o.name).count() > 1 { format!("{} ({})", o.name, if o.wifi { "Wi-Fi" } else { "Ethernet" }) } else { o.name.clone() };
    let networks: Vec<(String, String)> = all.iter().map(|o| (o.uuid.clone(), label(o))).collect();
    let network = choice_popup("dns-network".into(), "Network", networks, &c.uuid, |g, uuid, cx| {
        if g.os.settings.dns.busy {
            return;
        }
        let form = &mut g.os.settings.dns;
        (form.network, form.mode, form.said) = (uuid, None, None);
        if let Some(c) = of(g) {
            fill(g, &c, cx);
        }
        cx.notify();
    }, cx);
    let about = match mode {
        Mode::Automatic => "The network's servers.",
        Mode::Manual => "Only the ones you enter.",
        Mode::Encrypted => "DNS over TLS, with no unencrypted fallback.",
    };
    let modes = MODES.map(|(_, l)| (l.to_string(), l.to_string())).to_vec();
    let picked = MODES.iter().find(|(m, _)| *m == mode).map_or("", |m| m.1);
    let how = choice_popup("dns-mode".into(), "DNS servers", modes, picked, |g, to, cx| {
        if let Some((m, _)) = MODES.iter().find(|(_, l)| *l == to) {
            pick_mode(g, *m, cx);
        }
    }, cx);
    let hint = if c.device.is_some() { "Connected" } else { "Not connected" };
    let mut rows: Vec<Div> = vec![
        row("Network", hint, network.child(placed("dns-network")).into_any_element(), false),
        row("DNS servers", about, how.child(placed("dns-mode")).into_any_element(), false),
    ];

    let fields: Vec<(&'static str, Entity<TextInput>)> = match mode {
        Mode::Automatic => Vec::new(),
        Mode::Manual => vec![("dns-v4", form.v4.clone()), ("dns-v6", form.v6.clone())],
        Mode::Encrypted => {
            let mut options: Vec<(String, String)> = PROVIDERS.iter().map(|p| (p.name.to_string(), p.name.to_string())).collect();
            options.push((CUSTOM.into(), "Custom…".into()));
            let now = if let Some(name) = form.setting.filter(|_| busy) { name } else if form.custom { CUSTOM } else if editing { "Choose…" } else { provider_of(&c.settings).map_or("Choose…", |p| p.name) };
            let provider = choice_popup("dns-provider".into(), "Provider", options, now, |g, to, cx| {
                g.os.settings.dns.said = None;
                if g.os.settings.dns.busy {
                    return;
                }
                g.os.settings.dns.custom = to == CUSTOM;
                match (PROVIDERS.iter().find(|p| p.name == to), of(g)) {
                    (Some(p), Some(c)) => {
                        apply(g, c, want_provider(p), cx);
                        g.os.settings.dns.setting = Some(p.name);
                    }
                    _ => cx.notify(),
                }
            }, cx);
            rows.push(row("Provider", "", provider.child(placed("dns-provider")).into_any_element(), false));
            if form.custom { vec![("dns-host", form.host.clone()), ("dns-address", form.address.clone())] } else { Vec::new() }
        }
    };
    if !fields.is_empty() {
        let want = wanted_now(g, mode, cx);
        let ready = matches!(&want, Ok(Some(w)) if *w != c.settings) && !busy;
        let wrong = want.err().or(said.clone());
        let use_it = push_button("dns-apply", "Apply", true, ready).relative().stop(cx).child(placed("dns-apply")).when(ready, |b| b.on_click(cx.listener(move |g, _, _, cx| apply_typed(g, mode, cx))));
        let enter = cx.listener(move |g: &mut Shell, e: &gpui::KeyDownEvent, _, cx| {
            if e.keystroke.key == "enter" {
                apply_typed(g, mode, cx);
            }
        });
        rows.push(
            group_row(false)
                .on_key_down(enter)
                .py(px(8.))
                .flex_col()
                .items_stretch()
                .gap(px(6.))
                .child(div().flex().items_end().gap(px(12.)).child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).children(fields.into_iter().map(|(name, f)| div().relative().child(f).child(placed(name))))).child(use_it))
                .children(wrong.map(|w| said_under(&w, true))),
        );
    } else if let Some(said) = said {
        rows.push(group_row(false).py(px(8.)).child(said_under(&said, true).flex_1().min_w_0()));
    }

    let quiet = |said: String| div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(said).into_any_element();
    let in_use = match (&c.now, busy) {
        (_, true) => row("In use", "", quiet("Checking…".into()), true),
        (Some(now), _) => {
            let host = now.servers.first().map(|(_, h)| h.clone()).filter(|_| now.tls).unwrap_or_default();
            row("In use", &host, quiet(now.said()), true)
        }
        (None, _) => row("In use", if c.device.is_some() { "systemd-resolved isn't answering." } else { "Used when this network connects." }, quiet("None".into()), true),
    };
    let failing = !busy && answers == Some(false);
    if failing {
        // What's in use first, then that it doesn't answer.
        rows.push(row("In use", "", quiet(c.now.as_ref().map_or("None".into(), InUse::said)), false));
        let who = if saved == Mode::Encrypted { provider_of(&c.settings).map_or_else(|| c.settings.servers().next().map_or(String::new(), |v| split(v).1.to_string()), |p| p.name.to_string()) } else { "The DNS server".into() };
        let (title, line) = if saved == Mode::Automatic {
            ("This network's DNS server isn't answering".to_string(), "Names don't resolve.")
        } else {
            (format!("{who} isn't answering"), "Names don't resolve. A network with a sign-in page needs Automatic.")
        };
        let back = pill("dns-automatic".into(), "Use Automatic", false).relative().stop(cx).child(placed("dns-automatic")).on_click(cx.listener(|g, _, _, cx| pick_mode(g, Mode::Automatic, cx)));
        rows.push(
            group_row(true)
                .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child(title)).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(line)))
                .when(saved != Mode::Automatic, |d| d.child(back)),
        );
    } else {
        rows.push(in_use);
    }
    let other = beside(&c, &all).map(|o| crate::look::footnote(format!("{} is connected too, and looks names up unencrypted.", o.name)));
    Some(card("DNS", rows).children(other))
}

fn apply_typed(g: &mut Shell, mode: Mode, cx: &mut Context<Shell>) {
    match (wanted_now(g, mode, cx), of(g)) {
        (Ok(Some(want)), Some(c)) if want != c.settings => apply(g, c, want, cx),
        (Ok(None), _) => {
            g.os.settings.dns.said = Some(if mode == Mode::Manual { "Enter a whole address." } else { "Enter a hostname and an address." }.into());
            cx.notify();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    const SAID: &str = r"connection.id:Caf\: Ada
connection.uuid:5d3c1a2e-8f7b-4a51-9c3e-2b1f0e9d8c7a
connection.type:802-11-wireless
ipv4.method:auto
ipv4.dns:9.9.9.9#dns.quad9.net,149.112.112.112#dns.quad9.net
ipv4.ignore-auto-dns:yes
ipv6.method:auto
ipv6.dns:2620\:fe\:\:fe#dns.quad9.net,2620\:fe\:\:9#dns.quad9.net
ipv6.ignore-auto-dns:yes
connection.dns-over-tls:2

connection.id:Wired connection 1
connection.uuid:6d3c1a2e-8f7b-4a51-9c3e-2b1f0e9d8c7a
connection.type:802-3-ethernet
ipv4.method:auto
ipv4.dns:
ipv4.ignore-auto-dns:no
ipv6.method:disabled
ipv6.dns:
ipv6.ignore-auto-dns:no
connection.dns-over-tls:-1
";

    #[test]
    fn networkmanagers_settings_read() {
        let all = connections_in(SAID);
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].name.as_str(), all[0].wifi), ("Caf: Ada", true));
        assert_eq!(all[0].settings, want_provider(&PROVIDERS[2]));
        assert_eq!(all[0].settings.mode(), Mode::Encrypted);
        assert_eq!(provider_of(&all[0].settings).map(|p| p.name), Some("Quad9"));
        assert_eq!((all[1].settings.clone(), all[1].wifi), (Settings::automatic(), false));
        assert_eq!(all[1].settings.mode(), Mode::Automatic);
        assert!(connections_in("").is_empty());
        let words = connections_in("connection.id:x\nconnection.dns-over-tls:2 (yes)\n");
        assert_eq!(words[0].settings.tls, TLS_YES);
    }

    #[test]
    fn networkmanagers_settings_written() {
        assert_eq!(Settings::automatic().args(), ["ipv4.dns", "", "ipv4.ignore-auto-dns", "no", "ipv6.dns", "", "ipv6.ignore-auto-dns", "no", "connection.dns-over-tls", "-1"]);
        let manual = Settings::only(&["192.0.2.1".parse().unwrap(), "2001:db8::1".parse().unwrap()], None);
        assert_eq!(manual.args(), ["ipv4.dns", "192.0.2.1", "ipv4.ignore-auto-dns", "yes", "ipv6.dns", "2001:db8::1", "ipv6.ignore-auto-dns", "yes", "connection.dns-over-tls", "-1"]);
        assert_eq!(manual.mode(), Mode::Manual);
        // Encrypted: strict, and the network's own servers left out in both families.
        for p in &PROVIDERS {
            let args = want_provider(p).args();
            assert_eq!(args[1], format!("{0}#{2},{1}#{2}", p.v4[0], p.v4[1], p.host));
            assert_eq!((args[3].as_str(), args[7].as_str(), args[9].as_str()), ("yes", "yes", "2"));
            assert_eq!(want_provider(p).servers().count(), 4);
        }
        assert!(PROVIDERS.is_sorted_by_key(|p| p.name));
    }

    #[test]
    fn a_family_thats_off_takes_no_servers() {
        let wired = &connections_in(SAID)[1];
        let fitted = wired.fitted(want_provider(&PROVIDERS[0])).unwrap();
        assert!(fitted.v6.is_empty() && fitted.v4.len() == 2 && fitted.tls == TLS_YES);
        assert_eq!(provider_of(&fitted).map(|p| p.name), Some("Cloudflare"));
        let why = wired.fitted(Settings::only(&["2001:db8::1".parse().unwrap()], None)).unwrap_err();
        assert_eq!(why, "IPv6 is off for Wired connection 1. Enter an IPv4 address.");
        assert_eq!(wired.fitted(Settings::automatic()), Ok(Settings::automatic()));
    }

    #[test]
    fn addresses_as_theyre_typed() {
        let ok = |s: &str, v4| typed(s, v4) == Typed::Addresses(s.split([',', ' ']).filter(|w| !w.is_empty()).map(|w| w.parse().unwrap()).collect());
        assert!(ok("192.168.1.1", Some(true)) && ok("1.1.1.1, 1.0.0.1", Some(true)) && ok("2620:fe::fe 2620:fe::9", Some(false)) && ok("1.1.1.1,2620:fe::fe", None) && ok("", Some(true)));
        for start in ["1", "192.", "192.168.1", "1.1.1.1, 9.9"] {
            assert_eq!(typed(start, Some(true)), Typed::Unfinished, "{start}");
        }
        for start in ["2", "2620:", "2620:fe", "2620:fe:"] {
            assert_eq!(typed(start, Some(false)), Typed::Unfinished, "{start}");
        }
        let wrong = |s: &str, v4| match typed(s, v4) { Typed::Wrong(why) => why, other => panic!("{s}: {other:?}") };
        assert_eq!(wrong("256.1", Some(true)), "256.1 isn't an IPv4 address.");
        assert_eq!(wrong("1.1.1.1.1", Some(true)), "1.1.1.1.1 isn't an IPv4 address.");
        // Not the last one: it won't be finished.
        assert_eq!(wrong("9.9, 1.1.1.1", Some(true)), "9.9 isn't an IPv4 address.");
        assert_eq!(wrong("dns.google", None), "dns.google isn't an IP address.");
        assert_eq!(wrong("2620:fe::fe", Some(true)), "2620:fe::fe is an IPv6 address.");
        assert_eq!(wrong("1.1.1.1", Some(false)), "1.1.1.1 is an IPv4 address.");
        assert_eq!(wrong("0.0.0.0", Some(true)), "0.0.0.0 isn't a server's address.");
        assert_eq!(wrong("127.0.0.53", Some(true)), "127.0.0.53 is this computer's own resolver.");
        assert_eq!(wrong("2620:fe:::9", Some(false)), "2620:fe:::9 isn't an IPv6 address.");
        assert_eq!(typed("1.1.1.1 1.1.1.1", None), Typed::Addresses(vec!["1.1.1.1".parse().unwrap()]));
    }

    #[test]
    fn a_custom_server_has_a_name_and_an_address() {
        assert_eq!(hostname(" DNS.example.net. ").as_deref(), Some("dns.example.net"));
        for not in ["", "dns", "1.1.1.1", "dns..net", "-dns.net", "dns example.net"] {
            assert_eq!(hostname(not), None, "{not}");
        }
        let custom = |host, at| wanted(Mode::Encrypted, "", "", host, at);
        let set = custom("dns.example.net", "192.0.2.1, 2001:db8::1").unwrap().unwrap();
        assert_eq!((set.v4.clone(), set.v6.clone(), set.tls.as_str()), (strings(&["192.0.2.1#dns.example.net"]), strings(&["2001:db8::1#dns.example.net"]), TLS_YES));
        assert!(provider_of(&set).is_none());
        assert_eq!(custom("dns.example.net", ""), Ok(None));
        assert_eq!(custom("", "192.0.2.1"), Ok(None));
        assert_eq!(custom("https://dns.example.net", "192.0.2.1"), Err("https://dns.example.net isn't a hostname.".into()));
        assert_eq!(wanted(Mode::Manual, "", "", "", ""), Ok(None));
    }

    #[test]
    fn what_resolved_has() {
        let quad9 = want_provider(&PROVIDERS[2]);
        let mut now = InUse { servers: quad9.servers().map(|s| { let (a, h) = split(s); (a.parse().unwrap(), h.to_string()) }).collect(), tls: true, general: true };
        assert!(now.has(&quad9) && !now.has(&Settings::automatic()) && !now.has(&want_provider(&PROVIDERS[0])));
        assert_eq!(now.said(), "9.9.9.9 · DNS over TLS");
        // A server more than asked for, or no TLS: not what was asked for.
        now.servers.push(("192.168.1.1".parse().unwrap(), String::new()));
        assert!(!now.has(&quad9));
        now.servers.pop();
        now.tls = false;
        assert!(!now.has(&quad9));
        let router = InUse { servers: vec![("192.168.1.1".parse().unwrap(), String::new())], tls: false, general: true };
        assert!(router.has(&Settings::automatic()));
        assert_eq!(router.said(), "192.168.1.1 · Not encrypted");
        let c = |uuid: &str, now: &InUse| Connection { uuid: uuid.into(), now: Some(now.clone()), ..Default::default() };
        now.tls = true;
        let all = [c("a", &now), c("b", &router)];
        assert_eq!(beside(&all[0], &all).map(|o| o.uuid.as_str()), Some("b"));
        assert!(beside(&all[1], &all).is_none() && beside(&all[0], &all[..1]).is_none());
        assert_eq!(address(&[9, 9, 9, 9]), Some("9.9.9.9".parse().unwrap()));
        assert_eq!(address(&[1]), None);
    }
}
