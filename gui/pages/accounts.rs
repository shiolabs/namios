//! Settings › Internet Accounts: calendar and contact accounts stored by GNOME Online
//! Accounts (goa-daemon) and read by Evolution Data Server. Mail is for the mail app someone installs (namiOS has none).
//! Google and Microsoft sign in via GOA's browser flow (`namios-accounts`); the rest take a
//! password checked with a WebDAV PROPFIND. Accounts are never written to a nami file.

use std::collections::HashMap;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, Entity, FontWeight, div, rgb};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use super::preferences::{Part, card, quiet_row, row, said_switch, switch};
use crate::input::TextInput;
use crate::look::{Stop, px, text};
use crate::ui::{color, pill};
use crate::Shell;

const GOA: &str = "org.gnome.OnlineAccounts";
const ACCOUNT: &str = "org.gnome.OnlineAccounts.Account";
const MANAGER: &str = "org.gnome.OnlineAccounts.Manager";
/// Runs GOA's sign-in without GNOME Settings (from the namios-accounts package).
const HELPER: &str = "namios-accounts";

/// In display order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Google,
    Microsoft,
    ICloud,
    Nextcloud,
    CalDav,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Google, Kind::Microsoft, Kind::ICloud, Kind::Nextcloud, Kind::CalDav];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Google => "Google",
            Kind::Microsoft => "Microsoft",
            Kind::ICloud => "iCloud",
            Kind::Nextcloud => "Nextcloud",
            Kind::CalDav => "CalDAV",
        }
    }

/// Used in element and test ids.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Google => "google",
            Kind::Microsoft => "microsoft",
            Kind::ICloud => "icloud",
            Kind::Nextcloud => "nextcloud",
            Kind::CalDav => "caldav",
        }
    }

    pub fn provider(self) -> &'static str {
        match self {
            Kind::Google => "google",
            Kind::Microsoft => "ms_graph",
            Kind::Nextcloud => "owncloud",
            Kind::ICloud | Kind::CalDav => "webdav",
        }
    }

    /// Rather than with a password here.
    pub fn in_browser(self) -> bool {
        matches!(self, Kind::Google | Kind::Microsoft)
    }

    pub fn by_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.id() == id)
    }

    /// Microsoft needs EDS's Microsoft 365 backend (evolution-ews), else it shows nothing.
    pub fn offered() -> Vec<Kind> {
        let microsoft = microsoft_calendars();
        Kind::ALL.into_iter().filter(|k| *k != Kind::Microsoft || microsoft).collect()
    }
}

/// In /run/current-system/sw or a prefix from EDS_EXTRA_PREFIXES.
fn microsoft_calendars() -> bool {
    let extra = std::env::var("EDS_EXTRA_PREFIXES").unwrap_or_default();
    extra
        .split(':')
        .chain(["/run/current-system/sw"])
        .filter(|p| !p.is_empty())
        .any(|p| std::path::Path::new(p).join("lib/evolution-data-server/calendar-backends/libecalbackendmicrosoft365.so").exists())
}

/// Used with an app-specific password.
const ICLOUD_CALDAV: &str = "https://caldav.icloud.com";
const ICLOUD_CARDDAV: &str = "https://contacts.icloud.com";

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub id: String,
    pub path: String,
    /// google, ms_graph, owncloud, webdav...
    pub provider: String,
    pub label: String,
    /// The email address, or user@server.
    pub identity: String,
    /// Needs to sign in again.
    pub attention: bool,
    /// `None` if the provider has none.
    pub calendar: Option<bool>,
    pub contacts: Option<bool>,
    pub mail: Option<bool>,
    /// Set up by an administrator; can't be removed here.
    pub locked: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Goa {
    #[default]
    Unknown,
    Absent,
    Here(Vec<Account>),
}

/// (calendars, contacts, mail)
pub fn features(provider: &str) -> (bool, bool, bool) {
    match provider {
        "google" | "ms_graph" | "exchange" => (true, true, true),
        "owncloud" | "webdav" => (true, true, false),
        "imap_smtp" => (false, false, true),
        _ => (false, false, false),
    }
}

/// A WebDAV account on an icloud.com server is iCloud.
pub fn label_of(provider: &str, provider_name: &str, caldav: &str) -> String {
    match provider {
        "google" => "Google".into(),
        "ms_graph" => "Microsoft".into(),
        "exchange" => "Exchange".into(),
        "owncloud" => "Nextcloud".into(),
        "webdav" if host_of(caldav).is_some_and(|h| h == "icloud.com" || h.ends_with(".icloud.com")) => "iCloud".into(),
        "webdav" => "CalDAV".into(),
        _ if !provider_name.is_empty() => provider_name.into(),
        _ => provider.into(),
    }
}

/// `https://Ada@cloud.example.com:8443/dav` gives cloud.example.com.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if host.starts_with('[') { host.split_once(']').map(|(h, _)| &h[1..])? } else { host.split(':').next()? };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Keyed by account id (`[Account account_1_2]`).
pub fn parse_goa_conf(text: &str) -> HashMap<String, HashMap<String, String>> {
    let mut all: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut now: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(group) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            now = group.strip_prefix("Account ").map(str::to_string);
            continue;
        }
        if let (Some(id), Some((k, v))) = (&now, line.split_once('=')) {
            all.entry(id.clone()).or_default().insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    all
}

fn goa_conf() -> HashMap<String, HashMap<String, String>> {
    let dir = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".config")));
    dir.and_then(|d| std::fs::read_to_string(d.join("goa-1.0/accounts.conf")).ok()).map(|t| parse_goa_conf(&t)).unwrap_or_default()
}

fn session() -> zbus::Result<zbus::blocking::Connection> {
    zbus::blocking::connection::Builder::session()?.method_timeout(Duration::from_secs(20)).build()
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

fn string(props: &HashMap<String, OwnedValue>, key: &str) -> String {
    props.get(key).and_then(|v| String::try_from(v.try_clone().ok()?).ok()).unwrap_or_default()
}

fn boolean(props: &HashMap<String, OwnedValue>, key: &str) -> bool {
    props.get(key).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}

/// goa-daemon is D-Bus activated.
pub fn read() -> Goa {
    let Ok(conn) = session() else { return Goa::Absent };
    let reply = match conn.call_method(Some(GOA), "/org/gnome/OnlineAccounts", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &()) {
        Ok(r) => r,
        Err(_) => return Goa::Absent,
    };
    let Ok(objects) = reply.body().deserialize::<Objects>() else { return Goa::Absent };
    let conf = goa_conf();
    let mut accounts: Vec<Account> = objects
        .iter()
        .filter_map(|(path, ifaces)| {
            let a = ifaces.get(ACCOUNT)?;
            // Session-only, e.g. a guest's.
            if boolean(a, "IsTemporary") {
                return None;
            }
            let (id, provider) = (string(a, "Id"), string(a, "ProviderType"));
            let (has_calendar, has_contacts, has_mail) = features(&provider);
            let caldav = conf.get(&id).and_then(|c| c.get("CalDavUri")).cloned().unwrap_or_default();
            Some(Account {
                label: label_of(&provider, &string(a, "ProviderName"), &caldav),
                identity: Some(string(a, "PresentationIdentity")).filter(|s| !s.is_empty()).unwrap_or_else(|| string(a, "Identity")),
                attention: boolean(a, "AttentionNeeded"),
                calendar: has_calendar.then(|| !boolean(a, "CalendarDisabled")),
                contacts: has_contacts.then(|| !boolean(a, "ContactsDisabled")),
                mail: has_mail.then(|| !boolean(a, "MailDisabled")),
                locked: boolean(a, "IsLocked"),
                path: path.to_string(),
                id,
                provider,
            })
        })
        .collect();
    accounts.sort_by(|a, b| (&a.label, &a.identity).cmp(&(&b.label, &b.identity)));
    Goa::Here(accounts)
}

fn set_on(conn: &zbus::blocking::Connection, path: &str, property: &str, value: bool) -> zbus::Result<()> {
    conn.call_method(Some(GOA), path, Some("org.freedesktop.DBus.Properties"), "Set", &(ACCOUNT, property, zbus::zvariant::Value::from(value)))?;
    Ok(())
}

/// goa-daemon persists it.
fn set_feature(path: &str, property: &str, disabled: bool) -> Result<(), String> {
    let conn = session().map_err(|_| unavailable())?;
    set_on(&conn, path, property, disabled).map_err(|_| "The account couldn't be changed. Try again.".to_string())
}

fn remove(path: &str) -> Result<(), String> {
    let conn = session().map_err(|_| unavailable())?;
    conn.call_method(Some(GOA), path, Some(ACCOUNT), "Remove", &()).map(|_| ()).map_err(|_| "The account couldn't be removed. Try again.".to_string())
}

fn unavailable() -> String {
    "Internet accounts aren't available right now.".into()
}

// Adding an account with a password: iCloud, Nextcloud, CalDAV.

/// https:// unless http:// is given, no trailing slash.
pub fn server_url(typed: &str) -> Option<String> {
    let t = typed.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let url = match t.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") => format!("{scheme}://{}", rest.trim_end_matches('/')),
        Some(_) => return None,
        None => format!("https://{}", t.trim_end_matches('/')),
    };
    host_of(&url).map(|_| url)
}

/// In order: the address, /.well-known/ (RFC 6764), Nextcloud's /remote.php/dav, iCloud's.
pub fn candidates(kind: Kind, base: &str) -> (Vec<String>, Vec<String>) {
    match kind {
        Kind::ICloud => (vec![ICLOUD_CALDAV.into()], vec![ICLOUD_CARDDAV.into()]),
        Kind::Nextcloud => {
            let dav = if base.ends_with("/remote.php/dav") { base.to_string() } else { format!("{base}/remote.php/dav") };
            (vec![dav.clone()], vec![dav])
        }
        _ => {
            let root = origin(base);
            (vec![base.to_string(), format!("{root}/.well-known/caldav")], vec![format!("{root}/.well-known/carddav"), base.to_string()])
        }
    }
}

fn origin(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    format!("{scheme}://{}", rest.split('/').next().unwrap_or(rest))
}

/// The user name if it's an email address, else user@host.
pub fn presentation(user: &str, url: &str) -> String {
    if user.contains('@') { user.to_string() } else { format!("{user}@{}", host_of(url).unwrap_or_default()) }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    /// With its DAV: header (capabilities).
    Dav { url: String, dav: String },
    Unauthorized,
    Not,
    Unreachable,
}

/// No header is trusted; empty `want` accepts any WebDAV (Nextcloud's root advertises neither).
pub fn dav_can(dav: &str, want: &str) -> bool {
    want.is_empty() || dav.trim().is_empty() || dav.split(',').any(|w| w.trim().eq_ignore_ascii_case(want))
}

/// None for Nextcloud: its header names neither.
pub fn wanted(kind: Kind) -> (&'static str, &'static str) {
    if kind == Kind::Nextcloud { ("", "") } else { ("calendar-access", "addressbook") }
}

/// A path stays on the same server.
pub fn follow(from: &str, location: &str) -> String {
    if location.contains("://") {
        location.to_string()
    } else if location.starts_with('/') {
        format!("{}{location}", origin(from))
    } else {
        format!("{}/{location}", from.rsplit_once('/').map_or(from, |(d, _)| d))
    }
}

const PROPFIND: &str = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:current-user-principal/><d:resourcetype/></d:prop></d:propfind>"#;

fn basic(user: &str, password: &str) -> String {
    use base64::Engine;
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}")))
}

/// Depth 0, basic auth, up to five redirects.
fn probe(url: &str, user: &str, password: &str) -> Probe {
    let agent = ureq::Agent::config_builder()
        .allow_non_standard_methods(true)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .new_agent();
    let mut at = url.to_string();
    for _ in 0..6 {
        let Ok(req) = ureq::http::Request::builder()
            .method("PROPFIND")
            .uri(&at)
            .header("Depth", "0")
            .header("Content-Type", "application/xml; charset=utf-8")
            .header("Authorization", basic(user, password))
            .body(PROPFIND)
        else {
            return Probe::Not;
        };
        let reply = match agent.run(req) {
            Ok(r) => r,
            Err(_) => return Probe::Unreachable,
        };
        let header = |name: &str| reply.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        match reply.status().as_u16() {
            207 => return Probe::Dav { url: at, dav: header("dav") },
            401 | 403 => return Probe::Unauthorized,
            301 | 302 | 303 | 307 | 308 if !header("location").is_empty() => at = follow(&at, &header("location")),
            _ => return Probe::Not,
        }
    }
    Probe::Not
}

/// `Err`: wrong credentials, or every URL unreachable.
fn first_dav(urls: &[String], want: &str, user: &str, password: &str) -> Result<Option<String>, Probe> {
    let mut unreachable = true;
    for url in urls {
        match probe(url, user, password) {
            Probe::Dav { url, dav } if dav_can(&dav, want) => return Ok(Some(url)),
            Probe::Unauthorized => return Err(Probe::Unauthorized),
            Probe::Unreachable => {}
            _ => unreachable = false,
        }
    }
    if unreachable { Err(Probe::Unreachable) } else { Ok(None) }
}

/// For GOA's webdav and owncloud providers; files always off.
pub fn details(kind: Kind, base: &str, caldav: Option<&str>, carddav: Option<&str>) -> Vec<(String, String)> {
    let yes = |b: bool| if b { "true" } else { "false" }.to_string();
    let uri = if kind == Kind::Nextcloud { format!("{}/remote.php/webdav", base.trim_end_matches("/remote.php/dav")) } else { String::new() };
    vec![
        ("Uri".into(), uri),
        ("CalendarEnabled".into(), yes(caldav.is_some())),
        ("CalDavUri".into(), caldav.unwrap_or("").into()),
        ("ContactsEnabled".into(), yes(carddav.is_some())),
        ("CardDavUri".into(), carddav.unwrap_or("").into()),
        ("FilesEnabled".into(), "false".into()),
        ("AcceptSslErrors".into(), "false".into()),
    ]
}

/// For iCloud, one labelled iCloud.
fn already(accounts: &[Account], kind: Kind, identity: &str) -> bool {
    accounts.iter().any(|a| a.provider == kind.provider() && a.identity.eq_ignore_ascii_case(identity) && (kind != Kind::ICloud || a.label == "iCloud"))
}

/// Password stored in the keyring. Returns the account id, or a message for the user.
fn add_with_password(kind: Kind, server: &str, user: &str, password: &str) -> Result<String, String> {
    let base = if kind == Kind::ICloud { ICLOUD_CALDAV.to_string() } else { server_url(server).ok_or("Enter the server's address, like cloud.example.com.")? };
    let identity = presentation(user, &base);
    if let Goa::Here(accounts) = read()
        && already(&accounts, kind, &identity)
    {
        return Err("This account has already been added.".into());
    }
    let (cal_urls, card_urls) = candidates(kind, &base);
    let said = |p: Probe| match p {
        Probe::Unauthorized if kind == Kind::ICloud => "The Apple ID or app-specific password is incorrect.".to_string(),
        Probe::Unauthorized => "The user name or password is incorrect.".to_string(),
        _ => "The server can't be reached. Check its address and your connection.".to_string(),
    };
    let (cal_want, card_want) = wanted(kind);
    let caldav = first_dav(&cal_urls, cal_want, user, password).map_err(said)?;
    // A wrong password would already have failed above.
    let carddav = first_dav(&card_urls, card_want, user, password).ok().flatten();
    if caldav.is_none() && carddav.is_none() {
        return Err("No calendars or contacts were found on this server.".into());
    }
    let conn = session().map_err(|_| unavailable())?;
    let credentials: HashMap<&str, zbus::zvariant::Value> = HashMap::from([("password", zbus::zvariant::Value::from(password))]);
    let details: HashMap<String, String> = details(kind, &base, caldav.as_deref(), carddav.as_deref()).into_iter().collect();
    let reply = conn
        .call_method(Some(GOA), "/org/gnome/OnlineAccounts/Manager", Some(MANAGER), "AddAccount", &(kind.provider(), user, identity.as_str(), credentials, details))
        .map_err(|_| "The account couldn't be added. Try again.".to_string())?;
    let path: OwnedObjectPath = reply.body().deserialize().map_err(|_| "The account couldn't be added. Try again.".to_string())?;
    Ok(path.as_str().rsplit('/').next().unwrap_or_default().to_string())
}

// Signing in through the browser: GOA's own flow (namios-accounts).

/// From namios-accounts' last output line.
#[derive(Clone, Debug, PartialEq)]
pub enum Helper {
    Done(String),
    Cancelled,
    Failed(String),
}

pub fn helper_said(out: &str) -> Helper {
    let last = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if let Some(id) = last.strip_prefix("added ").or_else(|| last.strip_prefix("refreshed ")) {
        Helper::Done(id.to_string())
    } else if last == "cancelled" {
        Helper::Cancelled
    } else {
        Helper::Failed(last.strip_prefix("failed ").unwrap_or(last).to_string())
    }
}

/// The helper waiting for the browser, so Cancel can stop it.
static SIGNING: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);

/// Waits up to an hour: the browser sign-in can take a while.
fn sign_in(args: &[&str]) -> Helper {
    let Ok(child) = std::process::Command::new(HELPER).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn() else {
        return Helper::Failed(String::new());
    };
    if let Ok(mut s) = SIGNING.lock() {
        *s = Some(child.id());
    }
    let pid = child.id();
    // An hour at most, then it's stopped.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3600));
        if SIGNING.lock().is_ok_and(|s| *s == Some(pid)) {
            stop_signing();
        }
    });
    let out = child.wait_with_output();
    if let Ok(mut s) = SIGNING.lock() {
        *s = None;
    }
    match out {
        Ok(o) if o.status.code().is_none() => Helper::Cancelled,
        Ok(o) => helper_said(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Helper::Failed(String::new()),
    }
}

/// Cancel: the helper (by its PID) stops waiting for the browser.
fn stop_signing() {
    if let Some(pid) = SIGNING.lock().ok().and_then(|s| *s) {
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    }
}

// Settings UI.

#[derive(Clone, Debug, PartialEq)]
pub enum Sheet {
    Picking,
    Form(Kind),
    Checking(Kind),
}

pub struct Form {
    pub sheet: Option<Sheet>,
    pub server: Entity<TextInput>,
    pub user: Entity<TextInput>,
    pub password: Entity<TextInput>,
    /// `said` is the one shown on the page.
    pub sheet_said: Option<String>,
    pub said: Option<String>,
    /// The account type or account being signed in.
    pub signing: Option<String>,
    /// Account path and identity.
    pub removing: Option<(String, String)>,
}

impl Form {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        Form {
            sheet: None,
            server: cx.new(|cx| TextInput::new(cx, "caldav.example.com", "", false)),
            user: cx.new(|cx| TextInput::new(cx, "Required", "", false)),
            password: cx.new(|cx| TextInput::new(cx, "Required", "", true)),
            sheet_said: None,
            said: None,
            signing: None,
            removing: None,
        }
    }
}

fn goa(g: &Shell) -> &Goa {
    &g.os.settings.live.accounts
}

/// Off the UI thread.
fn reread(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let Some(now) = crate::bounded::apart(read).await else { return };
        let _ = this.update(cx, |g, cx| {
            if g.os.settings_part == Part::Accounts {
                g.os.settings.live.accounts = now;
                cx.notify();
            }
        });
    })
    .detach();
}

/// Returns whether one was open.
pub fn close(g: &mut Shell) -> bool {
    if g.os.accounts.removing.take().is_some() {
        return true;
    }
    matches!(g.os.accounts.sheet.take(), Some(_))
}

fn pick(g: &mut Shell, kind: Kind, window: &mut gpui::Window, cx: &mut Context<Shell>) {
    if kind.in_browser() {
        g.os.accounts.sheet = None;
        browser(g, vec!["add".into(), kind.provider().into()], kind.name().to_string(), cx);
        return;
    }
    g.os.accounts.sheet_said = None;
    for f in [&g.os.accounts.server, &g.os.accounts.user, &g.os.accounts.password] {
        f.update(cx, |f, cx| f.set(cx, ""));
    }
    let (server, user) = placeholders(kind);
    g.os.accounts.server.update(cx, |f, cx| f.set_placeholder(server, cx));
    g.os.accounts.user.update(cx, |f, cx| f.set_placeholder(user, cx));
    let first = if kind == Kind::ICloud { g.os.accounts.user.clone() } else { g.os.accounts.server.clone() };
    g.os.accounts.sheet = Some(Sheet::Form(kind));
    window.focus(&gpui::Focusable::focus_handle(first.read(cx), cx), cx);
    cx.notify();
}

fn browser(g: &mut Shell, args: Vec<String>, what: String, cx: &mut Context<Shell>) {
    if g.os.accounts.signing.is_some() {
        return;
    }
    g.os.accounts.said = None;
    g.os.accounts.signing = Some(what);
    cx.spawn(async move |this, cx| {
        let said = crate::bounded::apart(move || sign_in(&args.iter().map(String::as_str).collect::<Vec<_>>())).await.unwrap_or(Helper::Failed(String::new()));
        let _ = this.update(cx, |g, cx| {
            g.os.accounts.signing = None;
            g.os.accounts.said = match said {
                Helper::Failed(why) => {
                    if !why.is_empty() {
                        eprintln!("account sign-in: {why}");
                    }
                    Some("The sign-in didn't finish. Try again.".into())
                }
                _ => None,
            };
            cx.notify();
            reread(cx);
        });
    })
    .detach();
    cx.notify();
}

fn submit(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(Sheet::Form(kind)) = g.os.accounts.sheet.clone() else { return };
    let (server, user, password) = (g.text(&g.os.accounts.server, cx), g.text(&g.os.accounts.user, cx), g.os.accounts.password.read(cx).content.to_string());
    if (kind != Kind::ICloud && server.is_empty()) || user.is_empty() || password.is_empty() {
        return;
    }
    g.os.accounts.sheet = Some(Sheet::Checking(kind));
    g.os.accounts.sheet_said = None;
    cx.spawn(async move |this, cx| {
        let done = crate::bounded::apart(move || add_with_password(kind, &server, &user, &password)).await.unwrap_or_else(|| Err(unavailable()));
        let _ = this.update(cx, |g, cx| {
            if g.os.accounts.sheet != Some(Sheet::Checking(kind)) {
                return;
            }
            match done {
                Ok(_) => {
                    g.os.accounts.sheet = None;
                    g.os.accounts.password.update(cx, |f, cx| f.set(cx, ""));
                }
                Err(why) => {
                    g.os.accounts.sheet = Some(Sheet::Form(kind));
                    g.os.accounts.sheet_said = Some(why);
                }
            }
            cx.notify();
            reread(cx);
        });
    })
    .detach();
    cx.notify();
}

fn take_off(g: &mut Shell, path: String, cx: &mut Context<Shell>) {
    g.os.accounts.removing = None;
    g.os.accounts.said = None;
    // Remove at once; re-read from goa-daemon afterwards.
    if let Goa::Here(list) = &mut g.os.settings.live.accounts {
        list.retain(|a| a.path != path);
    }
    cx.spawn(async move |this, cx| {
        let done = crate::bounded::apart(move || remove(&path)).await.unwrap_or_else(|| Err(unavailable()));
        let _ = this.update(cx, |g, cx| {
            g.os.accounts.said = done.err();
            cx.notify();
            reread(cx);
        });
    })
    .detach();
    cx.notify();
}

/// What an account can be used for, each with a switch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Feature {
    Mail,
    Calendars,
    Contacts,
}

impl Feature {
    const ALL: [Feature; 3] = [Feature::Mail, Feature::Calendars, Feature::Contacts];

    fn label(self) -> &'static str {
        match self {
            Feature::Mail => "Mail",
            Feature::Calendars => "Calendars",
            Feature::Contacts => "Contacts",
        }
    }

    /// Used in element and test ids.
    fn id(self) -> &'static str {
        match self {
            Feature::Mail => "account-mail",
            Feature::Calendars => "account-calendar",
            Feature::Contacts => "account-contacts",
        }
    }

    fn property(self) -> &'static str {
        match self {
            Feature::Mail => "MailDisabled",
            Feature::Calendars => "CalendarDisabled",
            Feature::Contacts => "ContactsDisabled",
        }
    }

    fn of(self, a: &mut Account) -> &mut Option<bool> {
        match self {
            Feature::Mail => &mut a.mail,
            Feature::Calendars => &mut a.calendar,
            Feature::Contacts => &mut a.contacts,
        }
    }
}

fn turn(g: &mut Shell, path: String, feature: Feature, on: bool, cx: &mut Context<Shell>) {
    if let Goa::Here(list) = &mut g.os.settings.live.accounts
        && let Some(a) = list.iter_mut().find(|a| a.path == path)
    {
        *feature.of(a) = Some(on);
    }
    let property = feature.property();
    cx.spawn(async move |this, cx| {
        let done = crate::bounded::apart(move || set_feature(&path, property, !on)).await.unwrap_or_else(|| Err(unavailable()));
        let _ = this.update(cx, |g, cx| {
            g.os.accounts.said = done.err();
            cx.notify();
            reread(cx);
        });
    })
    .detach();
    cx.notify();
}

/// GOA's own if installed, else a glyph on a tile.
fn picture(label: &str, size: f32) -> AnyElement {
    let file = match label {
        "Google" => Some("goa-account-google"),
        "Microsoft" => Some("goa-account-ms365"),
        "Nextcloud" => Some("goa-account-owncloud"),
        "Exchange" => Some("goa-account-exchange"),
        _ => None,
    };
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let found = file.and_then(|f| {
        dirs.split(':').chain(["/run/current-system/sw/share"]).filter(|d| !d.is_empty()).map(|d| std::path::Path::new(d).join(format!("icons/hicolor/scalable/apps/{f}.svg"))).find(|p| p.is_file())
    });
    if let Some(p) = found {
        return crate::ui::icon(Some(&p), label, size);
    }
    let glyph = match label {
        "iCloud" => "cloud",
        "Google" | "Microsoft" | "Nextcloud" | "Exchange" => "people",
        _ => "calendar",
    };
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.24))
        .border_1()
        .border_color(color::hairline())
        .bg(rgb(color::tile()))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::icons::glyph(glyph, size * 0.55, color::text()))
        .into_any_element()
}

fn heading_row(a: &Account, control: AnyElement, last: bool) -> Div {
    crate::look::group_row(last)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .flex_1()
                .min_w_0()
                .child(picture(&a.label, 28.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).truncate().child(a.label.clone()))
                        .child(div().text_size(px(text::META)).text_color(rgb(if a.attention { color::bad() } else { color::muted() })).truncate().child(if a.attention { format!("{} · Sign in again to keep it up to date.", a.identity) } else { a.identity.clone() })),
                ),
        )
        .child(div().flex_none().child(control))
}

pub fn page(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let accounts = match goa(g).clone() {
        Goa::Unknown => return body.child(crate::motion::looking("looking", "Loading…")),
        Goa::Absent => return body.child(card("", vec![quiet_row("Internet accounts aren't available on this computer.")])),
        Goa::Here(list) => list,
    };
    let busy = g.os.accounts.signing.is_some() || g.os.accounts.sheet.is_some();
    let mut body = body.child(crate::ui::intro("Add your accounts to use them in Calendar, Contacts and your mail app."));
    for (i, a) in accounts.iter().enumerate() {
        let path = a.path.clone();
        let control = if a.attention {
            let (id, what) = (a.id.clone(), a.label.clone());
            pill(ElementId::Name(format!("account-again-{i}").into()), "Sign In Again…", true)
                .relative()
                .child(crate::look::placed("account-again"))
                .when(busy, |b| b.opacity(0.45))
                .stop(cx)
                .when(!busy, |b| b.on_click(cx.listener(move |g, _, _, cx| browser(g, vec!["refresh".into(), id.clone()], what.clone(), cx))))
                .into_any_element()
        } else if !a.locked {
            let who = a.identity.clone();
            let p = path.clone();
            pill(ElementId::Name(format!("account-remove-{i}").into()), "Remove…", false)
                .relative()
                .child(crate::look::placed("account-remove"))
                .when(busy, |b| b.opacity(0.45))
                .stop(cx)
                .when(!busy, |b| b.on_click(cx.listener(move |g, _, _, cx| {
                    g.os.accounts.removing = Some((p.clone(), who.clone()));
                    cx.notify();
                })))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let features: Vec<(Feature, bool)> = Feature::ALL.into_iter().filter_map(|f| Some((f, (*f.of(&mut a.clone()))?))).collect();
        let mut rows = vec![heading_row(a, control, features.is_empty())];
        let n = features.len();
        for (j, (feature, on)) in features.into_iter().enumerate() {
            let p = path.clone();
            let toggle = said_switch(switch(ElementId::Name(format!("{}-{i}", feature.id()).into()), on), feature.label(), on)
                .relative()
                .child(crate::look::placed(feature.id()))
                .stop(cx)
                .on_click(cx.listener(move |g, _, _, cx| turn(g, p.clone(), feature, !on, cx)));
            rows.push(row(feature.label(), "", toggle.into_any_element(), j + 1 == n));
        }
        body = body.child(card("", rows));
    }
    let signing = g.os.accounts.signing.clone();
    let add = pill("accounts-add".into(), "Add Account…", false)
        .relative()
        .child(crate::look::placed("accounts-add"))
        .when(busy, |b| b.opacity(0.45))
        .stop(cx)
        .when(!busy, |b| b.on_click(cx.listener(|g, _, _, cx| {
            g.os.accounts.said = None;
            g.os.accounts.sheet = Some(Sheet::Picking);
            cx.notify();
        })));
    if accounts.is_empty() {
        body = body.child(card("", vec![row("No accounts", "", div().into_any_element(), true)]));
    }
    let said = g.os.accounts.said.clone();
    body.child(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(crate::look::shape::MODULE_INSET))
            .when_some(signing, |d, what| {
                d.child(crate::motion::spinner("accounts-signing", 14., color::muted(), true))
                    .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(format!("Signing in to {what} in your browser…")))
                    .child(crate::ui::pill("accounts-signing-cancel".into(), "Cancel", false).stop(cx).on_click(|_, _, _| stop_signing()))
            })
            .child(div().flex_1())
            .child(add),
    )
    .when_some(said, |d, said| d.child(div().px(px(crate::look::shape::MODULE_INSET)).text_size(px(text::META)).text_color(rgb(color::bad())).child(said)))
}

pub fn placeholders(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::ICloud => ("", "name@icloud.com"),
        Kind::Nextcloud => ("cloud.example.com", "Required"),
        _ => ("caldav.example.com", "Required"),
    }
}

pub fn form_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::ICloud => "Use an app-specific password from account.apple.com.",
        Kind::Nextcloud => "With two-factor authentication on, use an app password.",
        _ => "",
    }
}

/// removal confirmation.
pub fn overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    use crate::look::button;
    if let Some((path, who)) = g.os.accounts.removing.clone() {
        let card = div()
            .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(format!("Remove {who}?")))
            .child(div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child("Its calendars and contacts are removed from this computer."))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(8.))
                    .child(button("account-remove-no", "Cancel", false, true).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                        g.os.accounts.removing = None;
                        cx.notify();
                    })))
                    .child(crate::look::destructive_button("account-remove-yes", "Remove").relative().child(crate::look::placed("account-remove-yes")).stop(cx).on_click(cx.listener(move |g, _, _, cx| take_off(g, path.clone(), cx)))),
            );
        return Some(crate::pages::uninstall_nami::dialog("account-remove-ask", "Remove Account", card, cx));
    }
    let sheet = g.os.accounts.sheet.clone()?;
    let cancel = |cx: &mut Context<Shell>| {
        button("accounts-cancel", "Cancel", false, true).relative().child(crate::look::placed("accounts-cancel")).stop(cx).on_click(cx.listener(|g, _, _, cx| {
            g.os.accounts.sheet = None;
            cx.notify();
        }))
    };
    let title = |t: String| div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(t);
    let card = match sheet {
        Sheet::Picking => {
            let kinds = Kind::offered();
            let n = kinds.len();
            let rows = kinds.into_iter().enumerate().map(|(i, kind)| {
                crate::look::group_row(i + 1 == n)
                    .id(ElementId::Name(format!("accounts-kind-{}", kind.id()).into()))
                    .cursor_pointer()
                    .hover(|s| s.bg(color::hover_pill()))
                    .role(gpui::Role::Button)
                    .aria_label(kind.name())
                    .stop(cx)
                    .on_click(cx.listener(move |g, _, window, cx| pick(g, kind, window, cx)))
                    .child(div().flex().items_center().gap(px(10.)).child(picture(kind.name(), 28.)).child(div().text_size(px(text::BODY)).child(kind.name())))
                    .child(crate::icons::glyph("chevron", 12., color::muted()))
                    .child(crate::look::placed(match kind {
                        Kind::Google => "accounts-kind-google",
                        Kind::Microsoft => "accounts-kind-microsoft",
                        Kind::ICloud => "accounts-kind-icloud",
                        Kind::Nextcloud => "accounts-kind-nextcloud",
                        Kind::CalDav => "accounts-kind-caldav",
                    }))
            });
            div()
                .child(title("Add Account".into()))
                .child(div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child("Choose an account for its calendars and contacts."))
                .child(crate::look::group().mt(px(6.)).children(rows))
                .child(div().flex().justify_end().mt(px(8.)).child(cancel(cx)))
        }
        Sheet::Form(kind) | Sheet::Checking(kind) => {
            let checking = matches!(sheet, Sheet::Checking(_));
            let filled = (kind == Kind::ICloud || !g.text(&g.os.accounts.server, cx).is_empty()) && !g.text(&g.os.accounts.user, cx).is_empty() && !g.os.accounts.password.read(cx).content.is_empty();
            let enter = cx.listener(|g: &mut Shell, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" {
                    submit(g, cx);
                }
            });
            let field = |label: &'static str, f: Entity<TextInput>, place: &'static str| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(96.)).flex_none().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(label))
                    .child(div().flex_1().min_w_0().relative().child(f).child(crate::look::placed(place)))
            };
            let hint = form_hint(kind);
            let said = g.os.accounts.sheet_said.clone();
            div()
                .child(div().flex().items_center().gap(px(10.)).child(picture(kind.name(), 32.)).child(title(format!("Add {} Account", kind.name()))))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .mt(px(8.))
                        .on_key_down(enter)
                        .when(kind != Kind::ICloud, |d| d.child(field("Server", g.os.accounts.server.clone(), "accounts-server")))
                        .child(field(if kind == Kind::ICloud { "Apple ID" } else { "User Name" }, g.os.accounts.user.clone(), "accounts-user"))
                        .child(field("Password", g.os.accounts.password.clone(), "accounts-password")),
                )
                .when(!hint.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(hint)))
                .when_some(said, |d, said| d.child(div().text_size(px(text::META)).text_color(rgb(color::bad())).child(said)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .mt(px(8.))
                        .when(checking, |d| d.child(crate::motion::spinner("accounts-checking", 14., color::muted(), true)).child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Signing in…")).child(div().flex_1()))
                        .child(cancel(cx))
                        .child(button("accounts-sign-in", "Sign In", true, filled && !checking).relative().child(crate::look::placed("accounts-sign-in")).stop(cx).when(filled && !checking, |b| b.on_click(cx.listener(|g, _, _, cx| submit(g, cx))))),
                )
        }
    };
    Some(crate::pages::uninstall_nami::dialog("accounts-sheet", "Add Account", card.flex().flex_col().gap(px(6.)), cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_is_a_provider_goa_has() {
        assert_eq!(Kind::ALL.map(Kind::provider), ["google", "ms_graph", "webdav", "owncloud", "webdav"]);
        assert_eq!(Kind::ALL.into_iter().filter(|k| k.in_browser()).collect::<Vec<_>>(), [Kind::Google, Kind::Microsoft]);
        for k in Kind::ALL {
            assert_eq!(Kind::by_id(k.id()), Some(k));
        }
        // Every kind has calendars.
        for k in Kind::ALL {
            assert!(features(k.provider()).0, "{k:?}");
        }
    }

    #[test]
    fn accounts_are_called_by_their_provider() {
        assert_eq!(label_of("google", "Google", ""), "Google");
        assert_eq!(label_of("ms_graph", "Microsoft 365", ""), "Microsoft");
        assert_eq!(label_of("owncloud", "Nextcloud", "https://c.example.com/remote.php/dav"), "Nextcloud");
        assert_eq!(label_of("webdav", "WebDAV", "https://caldav.icloud.com"), "iCloud");
        assert_eq!(label_of("webdav", "WebDAV", "https://p42-caldav.icloud.com/123/principal/"), "iCloud");
        assert_eq!(label_of("webdav", "WebDAV", "https://notreallyicloud.com/"), "CalDAV");
        assert_eq!(label_of("webdav", "WebDAV", ""), "CalDAV");
        assert_eq!(label_of("kerberos", "Enterprise Login", ""), "Enterprise Login");
    }

    #[test]
    fn what_each_provider_has() {
        assert_eq!(features("google"), (true, true, true));
        assert_eq!(features("ms_graph"), (true, true, true));
        assert_eq!(features("webdav"), (true, true, false));
        assert_eq!(features("owncloud"), (true, true, false));
        assert_eq!(features("imap_smtp"), (false, false, true));
        assert_eq!(features("kerberos"), (false, false, false));
    }

    #[test]
    fn a_servers_address_as_its_typed() {
        assert_eq!(server_url("cloud.example.com").as_deref(), Some("https://cloud.example.com"));
        assert_eq!(server_url("  https://cloud.example.com/ ").as_deref(), Some("https://cloud.example.com"));
        assert_eq!(server_url("http://127.0.0.1:5232/").as_deref(), Some("http://127.0.0.1:5232"));
        assert_eq!(server_url("HTTPS://Dav.Example.com/dav/").as_deref(), Some("HTTPS://Dav.Example.com/dav"));
        assert_eq!(server_url("ftp://example.com"), None);
        assert_eq!(server_url(""), None);
        assert_eq!(server_url("two words"), None);
        assert_eq!(server_url("https://"), None);
        assert_eq!(host_of("https://ada@Cloud.Example.com:8443/dav").as_deref(), Some("cloud.example.com"));
        assert_eq!(host_of("http://[::1]:5232/").as_deref(), Some("::1"));
    }

    #[test]
    fn where_calendars_and_contacts_are_looked_for() {
        let (cal, card) = candidates(Kind::CalDav, "https://dav.example.com/dav");
        assert_eq!(cal, ["https://dav.example.com/dav", "https://dav.example.com/.well-known/caldav"]);
        assert_eq!(card, ["https://dav.example.com/.well-known/carddav", "https://dav.example.com/dav"]);
        let (cal, card) = candidates(Kind::Nextcloud, "https://cloud.example.com");
        assert_eq!(cal, ["https://cloud.example.com/remote.php/dav"]);
        assert_eq!(card, cal);
        assert_eq!(candidates(Kind::Nextcloud, "https://cloud.example.com/remote.php/dav").0, ["https://cloud.example.com/remote.php/dav"]);
        let (cal, card) = candidates(Kind::ICloud, "");
        assert_eq!((cal[0].as_str(), card[0].as_str()), ("https://caldav.icloud.com", "https://contacts.icloud.com"));
    }

    #[test]
    fn redirects_are_followed_where_they_point() {
        assert_eq!(follow("https://a.example/.well-known/caldav", "/remote.php/dav/"), "https://a.example/remote.php/dav/");
        assert_eq!(follow("https://a.example/.well-known/caldav", "https://b.example/dav"), "https://b.example/dav");
        assert_eq!(follow("http://h:5232/x/y", "z/"), "http://h:5232/x/z/");
    }

    #[test]
    fn a_servers_dav_header_says_what_it_can_do() {
        assert!(dav_can("1, 2, 3, calendar-access, addressbook, extended-mkcol", "calendar-access"));
        assert!(dav_can("1, 2, 3, calendar-access, addressbook", "addressbook"));
        assert!(!dav_can("1, 2, 3, calendar-access", "addressbook"));
        assert!(dav_can("", "addressbook"));
        // Nextcloud's /remote.php/dav serves both though its header names neither.
        let nextcloud = "1, 3, extended-mkcol, access-control, calendarserver-principal-property-search, nc-calendar-search";
        assert!(!dav_can(nextcloud, "calendar-access"));
        let (cal, card) = wanted(Kind::Nextcloud);
        assert!(dav_can(nextcloud, cal) && dav_can(nextcloud, card));
        assert_eq!(wanted(Kind::CalDav), ("calendar-access", "addressbook"));
    }

    #[test]
    fn an_account_is_shown_by_its_address() {
        assert_eq!(presentation("ada@icloud.com", "https://caldav.icloud.com"), "ada@icloud.com");
        assert_eq!(presentation("ada", "https://cloud.example.com/remote.php/dav"), "ada@cloud.example.com");
        assert_eq!(presentation("ada", "http://127.0.0.1:5232"), "ada@127.0.0.1");
    }

    #[test]
    fn what_goa_keeps_of_a_password_account_has_no_files_and_no_mail() {
        let d: HashMap<_, _> = details(Kind::CalDav, "http://127.0.0.1:5232", Some("http://127.0.0.1:5232"), None).into_iter().collect();
        assert_eq!(d["CalendarEnabled"], "true");
        assert_eq!(d["CalDavUri"], "http://127.0.0.1:5232");
        assert_eq!(d["ContactsEnabled"], "false");
        assert_eq!(d["CardDavUri"], "");
        assert_eq!(d["FilesEnabled"], "false");
        assert_eq!(d["Uri"], "");
        assert!(!d.keys().any(|k| k.contains("Mail")));
        let d: HashMap<_, _> = details(Kind::Nextcloud, "https://c.example.com/remote.php/dav", Some("https://c.example.com/remote.php/dav"), Some("https://c.example.com/remote.php/dav")).into_iter().collect();
        assert_eq!(d["Uri"], "https://c.example.com/remote.php/webdav");
        assert_eq!(d["ContactsEnabled"], "true");
    }

    #[test]
    fn goas_own_file_is_read_by_account() {
        let conf = parse_goa_conf("[Account account_1_1]\nProvider=webdav\nCalDavUri=https://caldav.icloud.com\n\n# a note\n[Account account_2_3]\nProvider=google\nIdentity = ada@gmail.com\n[Other]\nCalDavUri=nope\n");
        assert_eq!(conf["account_1_1"]["CalDavUri"], "https://caldav.icloud.com");
        assert_eq!(conf["account_2_3"]["Identity"], "ada@gmail.com");
        assert_eq!(conf.len(), 2);
    }

    #[test]
    fn the_helpers_last_line_says_how_it_went() {
        assert_eq!(helper_said("added account_1_2\n"), Helper::Done("account_1_2".into()));
        assert_eq!(helper_said("(noise)\nrefreshed account_1_2\n\n"), Helper::Done("account_1_2".into()));
        assert_eq!(helper_said("cancelled\n"), Helper::Cancelled);
        assert_eq!(helper_said("failed Network unreachable\n"), Helper::Failed("Network unreachable".into()));
        assert_eq!(helper_said(""), Helper::Failed("".into()));
    }

    #[test]
    fn an_account_already_here_isnt_added_twice() {
        let a = Account { id: "a".into(), path: "/a".into(), provider: "webdav".into(), label: "CalDAV".into(), identity: "ada@dav.example.com".into(), attention: false, calendar: Some(true), contacts: None, mail: None, locked: false };
        assert!(already(std::slice::from_ref(&a), Kind::CalDav, "Ada@dav.example.com"));
        assert!(!already(std::slice::from_ref(&a), Kind::Nextcloud, "ada@dav.example.com"));
        assert!(!already(std::slice::from_ref(&a), Kind::ICloud, "ada@dav.example.com"));
    }

    #[test]
    fn the_words_are_short_and_plain() {
        for k in Kind::ALL {
            let hint = form_hint(k);
            assert!(hint.is_empty() || (hint.ends_with('.') && !hint.contains(", and")), "{hint}");
        }
    }
}
