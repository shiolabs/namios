//! The polkit authentication agent: the admin password dialog, with admin picker, details
//! and fingerprint. polkit-agent-helper-1 runs the PAM conversation (fingerprint first, then
//! password); the password goes only to the helper, never to a log or the test note.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::prelude::*;
use crate::look::Press;
use gpui::{AnyWindowHandle, App, BoxShadow, Context, DisplayId, Entity, FontWeight, Global, KeyDownEvent, Window, WindowHandle, div, img, point, rgb, rgba};
use crate::look::px;
use zbus::zvariant::{OwnedValue, Value};

use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Stop, color, text};
use crate::motion;
use crate::surface;

const PATH: &str = "/nami/desktop/PolkitAgent";

enum Say {
    Ask { cookie: String, asked: Asked, admins: Vec<Admin>, chosen: usize, me: Option<String>, tries: mpsc::UnboundedSender<Option<Try>> },
    Verdict { cookie: String, ok: bool },
    Said { cookie: String, text: String },
    /// PAM is done waiting for a fingerprint.
    Ready { cookie: String },
    Broken { cookie: String },
    Cancel { cookie: String },
}

pub enum Try {
    Password { login: String, password: String },
    Choose { login: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Admin {
    login: String,
    name: String,
}

struct Agent {
    say: mpsc::UnboundedSender<Say>,
}

#[derive(Debug, PartialEq)]
enum Heard {
    Prompt,
    Info(String),
    Done(bool),
}

fn heard(line: &str) -> Option<Heard> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line == "SUCCESS" {
        return Some(Heard::Done(true));
    }
    if line == "FAILURE" {
        return Some(Heard::Done(false));
    }
    if line.starts_with("PAM_PROMPT_ECHO_OFF") || line.starts_with("PAM_PROMPT_ECHO_ON") {
        return Some(Heard::Prompt);
    }
    for start in ["PAM_TEXT_INFO", "PAM_ERROR_MSG"] {
        if let Some(rest) = line.strip_prefix(start) {
            let text = rest.trim();
            return (!text.is_empty()).then(|| Heard::Info(text.to_string()));
        }
    }
    None
}

struct Helper {
    pid: i32,
    answers: std::sync::mpsc::Sender<String>,
    prompted: bool,
    /// So the next `Done` is a verdict on it.
    sent: bool,
}

impl Helper {
    fn start(login: &str, cookie: &str, run: u64, out: mpsc::UnboundedSender<(u64, Heard)>) -> Helper {
        let (answers, typed) = std::sync::mpsc::channel::<String>();
        let child = Command::new("/run/wrappers/bin/polkit-agent-helper-1").arg(login).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = child else {
            let _ = out.unbounded_send((run, Heard::Done(false)));
            return Helper { pid: 0, answers, prompted: false, sent: false };
        };
        let pid = child.id() as i32;
        let cookie = cookie.to_string();
        std::thread::spawn(move || {
            let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
                let _ = out.unbounded_send((run, Heard::Done(false)));
                return;
            };
            let mut done = false;
            if writeln!(to, "{cookie}").is_ok() {
                for line in BufReader::new(from).lines().map_while(Result::ok) {
                    match heard(&line) {
                        Some(Heard::Prompt) => {
                            let _ = out.unbounded_send((run, Heard::Prompt));
                            let Ok(password) = typed.recv() else { break };
                            if writeln!(to, "{password}").is_err() {
                                break;
                            }
                        }
                        Some(Heard::Done(ok)) => {
                            let _ = out.unbounded_send((run, Heard::Done(ok)));
                            done = true;
                            break;
                        }
                        Some(info) => {
                            let _ = out.unbounded_send((run, info));
                        }
                        None => {}
                    }
                }
            }
            if !done {
                let _ = out.unbounded_send((run, Heard::Done(false)));
            }
            drop(to);
            let _ = child.kill();
            let _ = child.wait();
        });
        Helper { pid, answers, prompted: false, sent: false }
    }

    fn answer(&mut self, password: String) {
        let _ = self.answers.send(password);
        self.prompted = false;
        self.sent = true;
    }

    fn stop(self) {
        drop(self.answers);
        if self.pid > 0 {
            // SAFETY: our child; setuid keeps our uid as its real uid, so we may signal it.
            unsafe { libc::kill(self.pid, libc::SIGTERM) };
        }
    }
}

fn admin_of_uid(uid: u32) -> Option<Admin> {
    let passwd = unsafe { libc::getpwuid(uid) };
    if passwd.is_null() {
        return None;
    }
    let login = unsafe { std::ffi::CStr::from_ptr((*passwd).pw_name) }.to_str().ok()?.to_string();
    let gecos = unsafe { (*passwd).pw_gecos };
    let gecos = if gecos.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(gecos) }.to_string_lossy().into_owned() };
    Some(Admin { name: name_from_gecos(&gecos, &login), login })
}

pub fn name_from_gecos(gecos: &str, login: &str) -> String {
    let name = gecos.split(',').next().unwrap_or_default().trim();
    if name.is_empty() { login.to_string() } else { name.to_string() }
}

pub fn whose(name: &str) -> String {
    format!("{name}'s password")
}

pub fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

/// Looked at once per login, not each frame.
fn picture_of(login: &str) -> Option<std::path::PathBuf> {
    static SEEN: std::sync::Mutex<Vec<(String, Option<std::path::PathBuf>)>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, p)) = seen.iter().find(|(l, _)| l == login) {
        return p.clone();
    }
    let path = std::path::Path::new("/var/lib/AccountsService/icons").join(login);
    let found = std::fs::File::open(&path).is_ok().then_some(path);
    seen.push((login.to_string(), found.clone()));
    found
}

/// Matched from the wording nami and Settings use; "Allow" otherwise.
pub fn action_of(about: &str) -> String {
    let a = about.trim();
    let after = |start: &str, end: &str| a.strip_prefix(start).and_then(|r| r.split_once(end)).map(|(x, _)| x.trim().to_string());
    if let Some(name) = after("The firewall is letting ", " in") {
        return format!("Allow {name}");
    }
    if let Some(name) = after("The firewall is closing to ", ",") {
        return format!("Block {name}");
    }
    for (end, verb) in [(" is being added to this computer", "Add"), (" is being taken off this computer", "Remove"), (" is coming back to this computer", "Restore")] {
        if let Some((name, _)) = a.split_once(end).filter(|(name, _)| !name.is_empty() && !name.contains(' ')) {
            return format!("{verb} {name}");
        }
    }
    let said: &[(&str, &str)] = &[
        ("Settings is being unlocked", "Unlock"),
        ("being set up on the system", "Set Up for Everyone"),
        ("firewall is turning off", "Turn Off Firewall"),
        ("firewall is turning on", "Turn On Firewall"),
        ("being installed on the system", "Install for Everyone"),
        ("being removed from the system", "Remove for Everyone"),
        ("is changing for everyone on this computer", "Change for Everyone"),
        ("going to update by itself", "Turn On Updates"),
        ("going to stop updating by itself", "Turn Off Updates"),
        ("computer's name is changing", "Rename Computer"),
        ("time zone is changing", "Change Time Zone"),
        ("language is changing", "Change Language"),
        ("keyboard is changing", "Change Keyboard"),
        ("Who can use this computer is changing", "Change People"),
        ("password on this computer is changing", "Change Password"),
        ("going back to an earlier change", "Go Back"),
        ("starting an earlier version", "Restart"),
        // Older nami versions.
        ("going back to an earlier step", "Go Back"),
        ("going back as they were", "Restore"),
        ("backups are changing", "Change Backups"),
        ("settings are changing", "Change Settings"),
        ("A setting for everyone on this computer is changing", "Change Setting"),
        ("USB drive is being written", "Write Drive"),
        ("being installed on a disk", "Install"),
        ("coming back from a backup", "Restore Files"),
        ("being restored from a backup", "Restore Files"),
        ("backup is starting", "Back Up Now"),
    ];
    said.iter().find(|(words, _)| a.contains(words)).map_or_else(|| "Allow".to_string(), |(_, label)| label.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub title: String,
    pub warning: Option<String>,
    pub action: String,
    pub details: Vec<(String, String)>,
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().filter(|b| !b.is_empty()).unwrap_or(path)
}

const SHELLS: &[&str] = &["sh", "bash", "dash", "zsh", "fish", "ash", "ksh"];

/// Only these exact paths get a plain-words title.
const NAMI: &[&str] = &["/nami/bin/nami", "/nix/var/nami/bin/nami", "/run/current-system/sw/bin/nami"];
const NAMI_BACKUP: &str = "/run/current-system/sw/bin/nami-backup";
const NAMIOS_INSTALLER: &str = "/run/current-system/sw/bin/namios-installer";
const CPU_LIMIT: &str = "/etc/namios/cpu-limit";

/// The file and all ancestors are root-owned and not group/world-writable (sticky dirs allowed).
fn root_owned(path: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let path = std::path::Path::new(path);
    let held = |p: &std::path::Path| p.ancestors().all(|a| std::fs::metadata(a).is_ok_and(|m| m.uid() == 0 && (m.mode() & 0o022 == 0 || (m.is_dir() && m.mode() & 0o1000 != 0))));
    path.is_absolute() && held(path) && std::fs::canonicalize(path).is_ok_and(|real| held(&real))
}

/// Returns (title, is nami's own, file to show in the warning). nami's own match only at
/// their exact root-owned paths.
fn program_said(program: &str, command_line: &str, trusted: impl Fn(&str) -> bool) -> (String, bool, Option<String>) {
    let args: Vec<&str> = command_line.split_whitespace().collect();
    let name = base(program);
    let arg = |n: usize| args.get(n).copied().unwrap_or_default();
    let ours = |paths: &[&str]| paths.contains(&program) && trusted(program);
    if ours(NAMI) && arg(1) == "usb-write" {
        return ("A USB drive is being written.".into(), true, None);
    }
    if ours(NAMI) && arg(1) == "install-to" || ours(&[NAMIOS_INSTALLER]) {
        return ("namiOS is being installed on a disk.".into(), true, None);
    }
    if ours(&[NAMI_BACKUP]) && arg(1) == "restore" {
        return ("Files are being restored from a backup.".into(), true, None);
    }
    if ours(&[CPU_LIMIT]) {
        return ("The processor speed is being limited.".into(), true, None);
    }
    if SHELLS.contains(&name) {
        // `sh -c '…'` runs a command string, not a file.
        let script = args.iter().skip(1).find(|a| !a.starts_with('-'));
        return match script {
            Some(s) if arg(1) != "-c" => (format!("The script “{}” wants to run as an administrator", base(s)), false, Some(s.to_string())),
            _ => ("A shell command wants to run as an administrator".into(), false, None),
        };
    }
    (format!("“{name}” wants to run as an administrator"), false, Some(program.to_string()))
}

fn plain_message(message: &str) -> String {
    let m = message.trim().trim_end_matches('.');
    for start in ["Authentication is required to ", "Authentication is needed to ", "Authentication required to "] {
        if let Some(rest) = m.strip_prefix(start) {
            return format!("An administrator's password is needed to {rest}");
        }
    }
    if m.is_empty() { "An administrator's password is needed".into() } else { message.trim().to_string() }
}

/// The agent gets only this message, not pkexec's details; "the super user" is root.
fn pkexec_of(message: &str) -> Option<(String, String)> {
    let (_, rest) = message.split_once(" to run ")?;
    let open = rest.chars().next().filter(|c| matches!(c, '`' | '\'' | '"' | '‘' | '“'))?;
    let rest = &rest[open.len_utf8()..];
    // The command may contain quotes: it ends at the last " as ".
    let end = rest.rfind(" as ")?;
    let command = rest[..end].trim_end_matches(['\'', '"', '’', '”', '`']).trim();
    let tail = rest[end + 4..].trim().trim_end_matches('.');
    let user = if tail.starts_with("the super user") { "root".to_string() } else { tail.strip_prefix("user ").unwrap_or(tail).trim_matches(['\'', '"', '`']).to_string() };
    (!command.is_empty()).then(|| (command.to_string(), user))
}

const FINGERPRINTS: &str = "net.reactivated.fprint.device.enroll";

pub fn describe(action_id: &str, message: &str, details: &HashMap<String, String>, asker: Option<&str>) -> Asked {
    let mut shown = Vec::new();
    let get = |k: &str| details.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
    let exec = match (get("program"), get("command_line")) {
        (Some(program), command_line) => Some((program.to_string(), command_line.unwrap_or(program).to_string(), get("user").unwrap_or("root").to_string())),
        _ if action_id == "org.freedesktop.policykit.exec" => pkexec_of(message).map(|(command, user)| (command.split_whitespace().next().unwrap_or_default().to_string(), command, user)),
        _ => None,
    };
    let (title, warning, action) = if let Some(about) = get("namios.about").or_else(|| get("trayos.about")) {
        (about.to_string(), None, action_of(about))
    } else if action_id.starts_with("org.namios.") || action_id.starts_with("org.trayos.") {
        (message.trim().to_string(), None, action_of(message))
    } else if let Some((program, command_line, user)) = exec {
        let (said, ours, file) = program_said(&program, &command_line, root_owned);
        shown.push(("Command".to_string(), command_line.clone()));
        shown.push(("Runs as".to_string(), if user == "root" { "root, the computer's administrator".to_string() } else { user.clone() }));
        let said = if user != "root" && !ours { said.replace("as an administrator", &format!("as {user}")) } else { said };
        let warning = (!ours).then(|| match file {
            Some(file) => format!("It runs “{file}”. If you allow this, it can make any change to this computer."),
            None => "If you allow this, it can make any change to this computer.".to_string(),
        });
        let action = if ours { action_of(&said) } else { "Allow".to_string() };
        (said, warning, action)
    } else if action_id == FINGERPRINTS {
        ("Your fingerprints are being changed.".to_string(), None, "Allow".to_string())
    } else if message.contains("nami-backup-now.service") || get("unit") == Some("nami-backup-now.service") {
        let said = "A backup is starting now.".to_string();
        let action = action_of(&said);
        (said, None, action)
    } else {
        (plain_message(message), None, action_of(message))
    };
    if let Some(asker) = asker {
        shown.push(("Asked by".to_string(), asker.to_string()));
    }
    if !action_id.is_empty() {
        shown.push(("Permission".to_string(), action_id.to_string()));
    }
    Asked { title, warning, action, details: shown }
}

/// Verified only when read from /proc/<pid>/exe, which the process can't choose.
fn process(pid: u32) -> Option<(String, u32, bool)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm may contain spaces and parens: fields follow the last ')'.
    let (head, rest) = stat.rsplit_once(')')?;
    let comm = head.split_once('(')?.1.to_string();
    let parent = rest.split_whitespace().nth(1)?.parse().ok()?;
    if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
        let exe = exe.to_string_lossy().trim_end_matches(" (deleted)").to_string();
        return Some((clean_name(base(&exe)), parent, true));
    }
    let argv0 = std::fs::read(format!("/proc/{pid}/cmdline")).ok().and_then(|c| c.split(|b| *b == 0).next().map(|a| String::from_utf8_lossy(a).into_owned())).unwrap_or_default();
    Some((clean_name(if argv0.is_empty() { &comm } else { base(&argv0) }), parent, false))
}

fn clean_name(name: &str) -> String {
    let name = name.trim_start_matches('.');
    let name = name.strip_suffix("-wrapped").or_else(|| name.strip_suffix("-wrappe")).unwrap_or(name);
    name.to_string()
}

const TERMINALS: &[&str] = &["foot", "ghostty", "kitty", "alacritty", "ptyxis", "ptyxis-agent", "gnome-terminal-", "konsole", "wezterm-gui", "xterm", "tilix", "terminator", "kgx", "rio", "contour", "blackbox"];
const ALONG: &[&str] = &["pkexec", "sudo", "env", "timeout", "runuser", "nohup", "setsid", "nami", "systemd-run", "xargs"];

/// The first ancestor that isn't a shell or in `ALONG`.
fn asked_by(pid: u32) -> Option<String> {
    let mut pid = pid;
    let mut first = None;
    for _ in 0..12 {
        let (name, parent, sure) = process(pid)?;
        first.get_or_insert_with(|| who_said(&name, sure));
        if TERMINALS.iter().any(|t| name.starts_with(t)) {
            return Some(who_said(&format!("a terminal ({name})"), sure));
        }
        if !SHELLS.contains(&name.as_str()) && !ALONG.contains(&name.as_str()) {
            return Some(match name.as_str() {
                "nami-gui" if sure => "Settings".to_string(),
                "nami-desktop" | "niri" if sure => "the desktop".to_string(),
                _ => who_said(&name, sure),
            });
        }
        if parent <= 1 {
            break;
        }
        pid = parent;
    }
    first
}

fn who_said(name: &str, sure: bool) -> String {
    if sure { name.to_string() } else { format!("{name} (unverified)") }
}

/// Calls from anyone else are refused.
fn from_polkit(sender: Option<&str>, polkit: Option<&str>) -> bool {
    matches!((sender, polkit), (Some(s), Some(p)) if s == p)
}

async fn polkit_called(conn: &zbus::Connection, header: &zbus::message::Header<'_>) -> bool {
    let Ok(bus) = zbus::fdo::DBusProxy::new(conn).await else { return false };
    let Ok(name) = zbus::names::BusName::try_from("org.freedesktop.PolicyKit1") else { return false };
    let owner = bus.get_name_owner(name).await.ok();
    from_polkit(header.sender().map(|s| s.as_str()), owner.as_ref().map(|o| o.as_str()))
}

fn first_asked(admins: &[Admin], me: Option<&str>) -> usize {
    me.and_then(|me| admins.iter().position(|a| a.login == me)).unwrap_or(0)
}

enum Step {
    Typed(Option<Try>),
    Heard(u64, Heard),
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(&self, action_id: &str, message: &str, _icon_name: &str, details: HashMap<String, String>, cookie: &str, identities: Vec<(String, HashMap<String, OwnedValue>)>, #[zbus(connection)] conn: &zbus::Connection, #[zbus(header)] header: zbus::message::Header<'_>) -> zbus::fdo::Result<()> {
        if !polkit_called(conn, &header).await {
            return Err(zbus::fdo::Error::AccessDenied("only polkit asks here".into()));
        }
        let uids: Vec<u32> = identities.iter().filter(|(kind, _)| kind == "unix-user").filter_map(|(_, about)| u32::try_from(about.get("uid")?).ok()).collect();
        let mut admins: Vec<Admin> = Vec::new();
        for admin in uids.into_iter().filter_map(admin_of_uid) {
            if !admins.contains(&admin) {
                admins.push(admin);
            }
        }
        if admins.is_empty() {
            return Err(zbus::fdo::Error::Failed("nobody to ask".into()));
        }
        let asker = details.get("polkit.subject-pid").and_then(|p| p.parse().ok()).and_then(asked_by);
        let asked = describe(action_id, message, &details, asker.as_deref());
        let me = admin_of_uid(unsafe { libc::getuid() }).map(|a| a.login);
        let chosen = first_asked(&admins, me.as_deref());
        let mut login = admins[chosen].login.clone();
        let (tries, tried) = mpsc::unbounded();
        let say = |said: Say| {
            let _ = self.say.unbounded_send(said);
        };
        say(Say::Ask { cookie: cookie.to_string(), asked, admins, chosen, me, tries });
        // Start right away: a fingerprint can approve before anything is typed.
        let (out, from_helper) = mpsc::unbounded();
        let mut run = 0u64;
        let mut helper = Some(Helper::start(&login, cookie, run, out.clone()));
        // PAM waits for a fingerprint first; a password typed meanwhile is sent on the prompt.
        let mut queued: Option<String> = None;
        let typed = tried.map(Step::Typed).chain(futures::stream::once(futures::future::ready(Step::Typed(None))));
        let mut steps = futures::stream::select(typed, from_helper.map(|(run, heard)| Step::Heard(run, heard)));
        let restart = |helper: &mut Option<Helper>, login: &str, run: &mut u64| {
            if let Some(h) = helper.take() {
                h.stop();
            }
            *run += 1;
            *helper = Some(Helper::start(login, cookie, *run, out.clone()));
        };
        while let Some(step) = steps.next().await {
            match step {
                Step::Typed(None) => break,
                Step::Typed(Some(Try::Choose { login: other })) => {
                    queued = None;
                    if other != login {
                        login = other;
                        restart(&mut helper, &login, &mut run);
                    }
                }
                Step::Typed(Some(Try::Password { login: whose, password })) => {
                    if whose != login || helper.is_none() {
                        login = whose;
                        restart(&mut helper, &login, &mut run);
                    }
                    match helper.as_mut() {
                        Some(h) if h.prompted => h.answer(password),
                        _ => queued = Some(password),
                    }
                }
                Step::Heard(at, _) if at != run => {}
                Step::Heard(_, Heard::Prompt) => {
                    let Some(h) = helper.as_mut() else { continue };
                    h.prompted = true;
                    match queued.take() {
                        Some(password) => h.answer(password),
                        None => say(Say::Ready { cookie: cookie.to_string() }),
                    }
                }
                Step::Heard(_, Heard::Info(text)) => say(Say::Said { cookie: cookie.to_string(), text }),
                Step::Heard(_, Heard::Done(true)) => {
                    say(Say::Verdict { cookie: cookie.to_string(), ok: true });
                    return Ok(());
                }
                Step::Heard(_, Heard::Done(false)) => {
                    let sent = helper.take().is_some_and(|h| h.sent);
                    if sent {
                        say(Say::Verdict { cookie: cookie.to_string(), ok: false });
                        restart(&mut helper, &login, &mut run);
                    } else if queued.take().is_some() {
                        // Not a wrong password; the next try restarts it.
                        say(Say::Broken { cookie: cookie.to_string() });
                    }
                }
            }
        }
        if let Some(h) = helper.take() {
            h.stop();
        }
        Err(zbus::fdo::Error::Failed("cancelled".into()))
    }

    async fn cancel_authentication(&self, cookie: &str, #[zbus(connection)] conn: &zbus::Connection, #[zbus(header)] header: zbus::message::Header<'_>) {
        if !polkit_called(conn, &header).await {
            return;
        }
        let _ = self.say.unbounded_send(Say::Cancel { cookie: cookie.to_string() });
    }
}

fn register(conn: &zbus::blocking::Connection) -> zbus::Result<()> {
    let mut about: HashMap<&str, Value> = HashMap::new();
    let kind = match std::env::var("XDG_SESSION_ID") {
        Ok(session) => {
            about.insert("session-id", Value::from(session));
            "unix-session"
        }
        Err(_) => {
            about.insert("pid", Value::from(std::process::id()));
            about.insert("start-time", Value::from(0u64));
            "unix-process"
        }
    };
    let locale = std::env::var("LANG").unwrap_or_else(|_| "C".into());
    conn.call_method(Some("org.freedesktop.PolicyKit1"), "/org/freedesktop/PolicyKit1/Authority", Some("org.freedesktop.PolicyKit1.Authority"), "RegisterAuthenticationAgent", &((kind, about), locale.as_str(), PATH))?;
    Ok(())
}

/// Registers again whenever polkit restarts (e.g. on update).
fn stay_registered(say: mpsc::UnboundedSender<Say>) -> zbus::Result<()> {
    let conn = zbus::blocking::connection::Builder::system()?.serve_at(PATH, Agent { say })?.build()?;
    let polkit_changes = zbus::blocking::fdo::DBusProxy::new(&conn)?.receive_name_owner_changed_with_args(&[(0, "org.freedesktop.PolicyKit1")])?;
    let try_it = |said: &mut bool| match register(&conn) {
        Ok(()) => *said = false,
        Err(e) if !*said => {
            *said = true;
            eprintln!("nami-desktop: polkit hasn't taken this yet: {e}");
        }
        Err(_) => {}
    };
    let mut said = false;
    // polkit may not yet have dropped a previous desktop's agent.
    while {
        try_it(&mut said);
        said
    } {
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
    for change in polkit_changes {
        if change.args().is_ok_and(|a| a.new_owner().is_some()) {
            try_it(&mut said);
        }
    }
    Ok(())
}

pub fn start(cx: &mut App) {
    #[cfg(target_os = "linux")]
    gpui_linux::inhibit_idle_in("nami-desktop:password");
    let (say, mut heard) = mpsc::unbounded();
    std::thread::spawn(move || {
        if let Err(e) = stay_registered(say) {
            eprintln!("nami-desktop: no polkit: {e}");
        }
    });
    cx.spawn(async move |cx| {
        while let Some(said) = heard.next().await {
            let _ = cx.update(|cx| {
                let (cookie, what): (String, Box<dyn Fn(&mut Password, &mut Window, &mut Context<Password>)>) = match said {
                    Say::Ask { cookie, asked, admins, chosen, me, tries } => {
                        crate::niri::act(serde_json::json!({"PowerOnMonitors": {}}));
                        return open(Asking::new(cookie, asked, admins, chosen, me, tries), cx);
                    }
                    Say::Cancel { cookie } if cx.default_global::<Waiting>().0.remove(&cookie) => return,
                    Say::Verdict { cookie, ok } => (cookie, Box::new(move |this, window, cx| this.told(ok, window, cx))),
                    Say::Said { cookie, text } => (cookie, Box::new(move |this, _, cx| this.said(&text, cx))),
                    Say::Ready { cookie } => (cookie, Box::new(|this, _, cx| this.ready(cx))),
                    Say::Broken { cookie } => (cookie, Box::new(|this, _, cx| this.broken(cx))),
                    // Two requests can be open at once.
                    Say::Cancel { cookie } => (cookie, Box::new(|this, window, cx| this.leave(window, cx))),
                };
                for window in cx.default_global::<Open>().0.clone() {
                    let _ = window.update(cx, |this, window, cx| {
                        if this.cookie == cookie {
                            what(this, window, cx);
                        }
                    });
                }
            });
        }
    })
    .detach();
}

pub struct Password {
    cookie: String,
    asked: Asked,
    admins: Vec<Admin>,
    chosen: usize,
    me: Option<String>,
    failed: bool,
    checking: bool,
    broken: bool,
    finger: Option<String>,
    tries: mpsc::UnboundedSender<Option<Try>>,
    /// Closing the window is then not a cancel.
    given: bool,
    /// Ms since the epoch; kept when the dialog reopens after a screen loss.
    opened: u128,
    came: Instant,
    leaving: Option<Instant>,
    shook: Option<Instant>,
    shakes: u32,
    details: bool,
    password: Entity<TextInput>,
    display: DisplayId,
    dims: Vec<(DisplayId, AnyWindowHandle)>,
}

#[derive(Default)]
struct Open(Vec<WindowHandle<Password>>);
impl Global for Open {}

/// Requests whose dialog lost its screen (sleep, unplug) and wait to reopen.
#[derive(Default)]
struct Waiting(std::collections::HashSet<String>);
impl Global for Waiting {}

struct Asking {
    cookie: String,
    asked: Asked,
    admins: Vec<Admin>,
    chosen: usize,
    me: Option<String>,
    tries: mpsc::UnboundedSender<Option<Try>>,
    failed: bool,
    shakes: u32,
    opened: u128,
    typed: String,
}

impl Asking {
    fn new(cookie: String, asked: Asked, admins: Vec<Admin>, chosen: usize, me: Option<String>, tries: mpsc::UnboundedSender<Option<Try>>) -> Asking {
        let opened = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        Asking { cookie, asked, admins, chosen, me, tries, failed: false, shakes: 0, opened, typed: String::new() }
    }
}

/// State for tests/vm-quick.sh in `$XDG_RUNTIME_DIR/nami-desktop-password`. Never the password.
fn note(this: Option<&Password>) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let file = std::path::Path::new(&dir).join("nami-desktop-password");
    match this {
        Some(p) => {
            let who = &p.admins[p.chosen];
            let command = p.asked.details.iter().find(|(k, _)| k == "Command").map(|(_, v)| v.as_str()).unwrap_or_default();
            let asker = p.asked.details.iter().find(|(k, _)| k == "Asked by").map(|(_, v)| v.as_str()).unwrap_or_default();
            let text = format!(
                "login={}\nwhose={}\naction={}\nadmins={}\nfailed={}\nshook={}\nopened={}\nabout={}\ncommand={}\nasker={}\nfinger={}\n",
                who.login,
                whose(&who.name),
                p.asked.action,
                p.admins.len(),
                p.failed as u8,
                p.shakes,
                p.opened,
                p.asked.title,
                command,
                asker,
                p.finger.is_some() as u8
            );
            let _ = std::fs::write(&file, text);
        }
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
}

struct Dim {
    came: Instant,
}

impl Render for Dim {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = (self.came.elapsed().as_secs_f32() / motion::ms(motion::ENTER).as_secs_f32()).min(1.);
        if t < 1. {
            window.request_animation_frame();
        }
        div().size_full().bg(rgba(surface::DIM)).opacity(motion::ease_out()(t))
    }
}

fn open(asking: Asking, cx: &mut App) {
    let Some(display) = surface::display_in_use(cx) else {
        return again(asking, cx);
    };
    let on = display.id();
    let options = surface::over_all("password", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_all(window, cx);
        let Asking { cookie, asked, admins, chosen, me, tries, failed, shakes, opened, typed } = asking;
        let password = cx.new(|cx| {
            let mut input = TextInput::new(cx, "Password", "", true);
            input.bare = true;
            if !typed.is_empty() {
                input.set(cx, &typed);
            }
            input
        });
        window.focus(&gpui::Focusable::focus_handle(password.read(cx), cx), cx);
        cx.new(|cx: &mut Context<Password>| {
            cx.on_release(|this, cx| {
                for (_, dim) in this.dims.drain(..) {
                    let _ = dim.update(cx, |_, window, _| window.remove_window());
                }
                // Closed by neither user, polkit nor success: its screen went away. Reopen elsewhere.
                if !this.given && this.leaving.is_none() && !this.tries.is_closed() {
                    let typed = this.password.read(cx).content.to_string();
                    let asking = Asking { cookie: this.cookie.clone(), asked: this.asked.clone(), admins: this.admins.clone(), chosen: this.chosen, me: this.me.clone(), tries: this.tries.clone(), failed: this.failed, shakes: this.shakes, opened: this.opened, typed };
                    return again(asking, cx);
                }
                if !this.given {
                    let _ = this.tries.unbounded_send(None);
                }
                note(None);
            })
            .detach();
            let this = Password { cookie, asked, admins, chosen, me, failed, checking: false, broken: false, finger: None, tries, given: false, opened, came: Instant::now(), leaving: None, shook: None, shakes, details: false, password, display: on, dims: Vec::new() };
            note(Some(&this));
            this
        })
    });
    let Ok(handle) = opened else { return };
    follow_screens(handle, cx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            if !cx.update(|cx| follow_screens(handle, cx)) {
                return;
            }
        }
    })
    .detach();
    // Update on closed windows errors.
    let old = std::mem::take(&mut cx.default_global::<Open>().0);
    let mut open: Vec<WindowHandle<Password>> = old.into_iter().filter(|w| w.update(cx, |_, _, _| ()).is_ok()).collect();
    open.push(handle);
    cx.set_global(Open(open));
}

fn again(asking: Asking, cx: &mut App) {
    cx.default_global::<Waiting>().0.insert(asking.cookie.clone());
    cx.spawn(async move |cx| {
        let mut asking = asking;
        loop {
            // The display going away may still be listed.
            cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
            let waiting = cx.update(|cx| {
                if asking.tries.is_closed() {
                    cx.default_global::<Waiting>().0.remove(&asking.cookie);
                    note(None);
                    return None;
                }
                if !cx.default_global::<Waiting>().0.contains(&asking.cookie) {
                    let _ = asking.tries.unbounded_send(None);
                    note(None);
                    return None;
                }
                if cx.displays().is_empty() {
                    return Some(asking);
                }
                cx.default_global::<Waiting>().0.remove(&asking.cookie);
                open(asking, cx);
                None
            });
            match waiting {
                Some(still) => asking = still,
                None => return,
            }
        }
    })
    .detach();
}

/// Returns whether the dialog is still up.
fn follow_screens(handle: WindowHandle<Password>, cx: &mut App) -> bool {
    let Ok(Some((on, mut dims))) = handle.update(cx, |this, _, _| this.leaving.is_none().then(|| (this.display, std::mem::take(&mut this.dims)))) else { return false };
    let displays = cx.displays();
    dims.retain(|(id, dim)| {
        let there = displays.iter().any(|d| d.id() == *id);
        let up = dim.update(cx, |_, window, _| {
            if !there {
                window.remove_window();
            }
        });
        up.is_ok() && there
    });
    let undimmed: Vec<_> = displays.iter().filter(|d| d.id() != on && !dims.iter().any(|(id, _)| *id == d.id())).collect();
    for other in undimmed {
        let mut options = surface::over_all("dimmed", other.as_ref());
        options.focus = false;
        if let gpui::WindowKind::LayerShell(shell) = &mut options.kind {
            shell.keyboard_interactivity = gpui::layer_shell::KeyboardInteractivity::None;
        }
        if let Ok(dim) = cx.open_window(options, |_, cx| cx.new(|_| Dim { came: Instant::now() })) {
            dims.push((other.id(), dim.into()));
        }
    }
    let mut kept = Some(dims);
    if handle.update(cx, |this, _, _| this.dims = kept.take().unwrap_or_default()).is_ok() {
        return true;
    }
    for (_, dim) in kept.into_iter().flatten() {
        let _ = dim.update(cx, |_, window, _| window.remove_window());
    }
    false
}

impl Password {
    fn done(&mut self, cx: &mut Context<Self>) {
        if self.checking || self.leaving.is_some() {
            return;
        }
        let typed = self.password.read(cx).content.to_string();
        if typed.is_empty() {
            return;
        }
        self.checking = true;
        self.broken = false;
        let _ = self.tries.unbounded_send(Some(Try::Password { login: self.admins[self.chosen].login.clone(), password: typed }));
        cx.notify();
    }

    fn told(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.checking = false;
        if ok {
            self.given = true;
            self.leave(window, cx);
            return;
        }
        self.failed = true;
        self.finger = None;
        if crate::motion::moves(cx) {
            self.shook = Some(Instant::now());
        }
        self.shakes += 1;
        self.password.update(cx, |p, cx| p.set(cx, ""));
        window.focus(&gpui::Focusable::focus_handle(self.password.read(cx), cx), cx);
        note(Some(self));
        cx.notify();
    }

    fn said(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.to_lowercase().contains("finger") {
            self.finger = Some(text.to_string());
            note(Some(self));
            cx.notify();
        }
    }

    fn ready(&mut self, cx: &mut Context<Self>) {
        if self.finger.take().is_some() {
            note(Some(self));
            cx.notify();
        }
    }

    fn broken(&mut self, cx: &mut Context<Self>) {
        self.checking = false;
        self.broken = true;
        cx.notify();
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.is_some() {
            return;
        }
        if !self.given {
            let _ = self.tries.unbounded_send(None);
        }
        self.leaving = Some(Instant::now());
        cx.notify();
        // Timer, not request_animation_frame: a frame requested while the surface is destroyed
        // crashed the desktop (Mesa Vulkan on Wayland).
        let fading = motion::ms(motion::LEAVE);
        let handle = window.window_handle();
        let started = Instant::now();
        cx.spawn(async move |this, cx| {
            while started.elapsed() < fading {
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
            cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
            let _ = cx.update(|cx| handle.update(cx, |_, window, _| window.remove_window()));
        })
        .detach();
    }

    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at == self.chosen || self.checking || self.leaving.is_some() {
            return;
        }
        self.chosen = at;
        self.failed = false;
        self.broken = false;
        self.finger = None;
        let _ = self.tries.unbounded_send(Some(Try::Choose { login: self.admins[at].login.clone() }));
        self.password.update(cx, |p, cx| p.set(cx, ""));
        window.focus(&gpui::Focusable::focus_handle(self.password.read(cx), cx), cx);
        note(Some(self));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let in_field = gpui::Focusable::focus_handle(self.password.read(cx), cx).is_focused(window);
        match event.keystroke.key.as_str() {
            "escape" => self.leave(window, cx),
            // Enter on a focused button belongs to the button.
            "enter" if in_field => self.done(cx),
            "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            _ if self.failed && event.keystroke.key_char.is_some() => {
                self.failed = false;
                note(Some(self));
                cx.notify();
            }
            _ => {}
        }
    }

    fn mine(&self) -> bool {
        self.me.as_deref() == Some(self.admins[self.chosen].login.as_str())
    }
}

fn slate() -> u32 {
    color::accent()
}

fn face(admin: &Admin, size: f32) -> gpui::AnyElement {
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    match picture_of(&admin.login) {
        Some(path) => img(path).size(px(size)).flex_none().rounded_full().into_any_element(),
        None => div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(if dark { 0x2a3650 } else { 0x45577a }))
            .text_color(rgb(0xffffff))
            .text_size(px(size * 0.46))
            .font_weight(FontWeight::SEMIBOLD)
            .child(initial(&admin.name))
            .into_any_element(),
    }
}

impl Render for Password {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
        let reduced = !motion::moves(cx);
        let ease = motion::ease_out();
        let came = ease((self.came.elapsed().as_secs_f32() / motion::ms(motion::ENTER).as_secs_f32()).min(1.));
        let went = self.leaving.map(|t| (t.elapsed().as_secs_f32() / motion::ms(motion::LEAVE).as_secs_f32()).min(1.)).unwrap_or(0.);
        // Close once, with no frame pending: otherwise the swapchain is released twice and crashes.
        let shown = came * (1. - ease(went));
        let rise = if reduced { 0. } else { 10. * (1. - came) + 4. * ease(went) };
        let shake = self.shook.and_then(|t| motion::shake(t.elapsed()));
        if self.shook.is_some() && shake.is_none() {
            self.shook = None;
        }
        if self.leaving.is_none() && (came < 1. || shake.is_some()) {
            window.request_animation_frame();
        }

        let who = self.admins[self.chosen].clone();
        let several = self.admins.len() > 1;
        let focused = gpui::Focusable::focus_handle(self.password.read(cx), cx).is_focused(window);
        let caps = window.capslock().on;

        let admins: Vec<_> = self
            .admins
            .iter()
            .enumerate()
            .map(|(n, a)| {
                let on = n == self.chosen;
                div()
                    .id(("admin", n))
                    .h(px(30.))
                    .pl(px(4.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_full()
                    .border_1()
                    .cursor_pointer()
                    .press_row()
                    .text_size(px(text::CALLOUT))
                    .max_w(px(180.))
                    .child(face(a, 22.))
                    .child(div().min_w_0().truncate().child(a.name.clone()))
                    .when(on, |d| d.border_color(rgb(color::line())).bg(rgb(color::segment_on())).shadow(crate::look::knob_shadow()).text_color(rgb(color::text())).font_weight(FontWeight::MEDIUM))
                    .when(!on, |d| d.border_color(rgb(color::line())).text_color(rgb(color::muted())).hover(|s| s.bg(rgb(color::soft())).text_color(rgb(color::text()))))
                    .stop(cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(n, window, cx)))
            })
            .collect();

        let ask = if several {
            "Any administrator of this computer can allow this.".to_string()
        } else if self.mine() {
            "Enter your password to allow this.".to_string()
        } else {
            format!("Enter {} to allow this.", whose(&who.name))
        };
        let line = match &self.asked.warning {
            Some(warning) => format!("{warning} {ask}"),
            None => ask,
        };

        let edge = if self.failed { color::bad() } else if focused { color::accent() } else { color::field_line() };
        let field = div()
            .relative()
            .left(px(shake.unwrap_or(0.)))
            .h(px(crate::look::shape::BUTTON_LARGE))
            .pl(px(10.))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(crate::look::round(crate::look::shape::CONTROL))
            .border_1()
            .border_color(rgb(edge))
            .bg(rgb(if dark { color::ground() } else { color::panel() }))
            .when(focused || self.failed, |d| {
                let ring = if self.failed { color::bad() } else { color::accent() };
                d.shadow(vec![BoxShadow { color: rgba((ring << 8) | if dark { 0x40 } else { 0x2e }).into(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(3.), inset: false }])
            })
            .child(face(&who, 24.))
            .child(div().flex_1().min_w_0().child(self.password.clone()))
            .when(caps, |d| d.child(glyph("caps-lock", 16., color::muted())))
            .when_some(self.finger.as_ref(), |d, _| d.child(glyph("fingerprint", 17., slate())));

        // Fixed height so the layout doesn't jump.
        let (said, tone) = if self.checking {
            ("Checking…".to_string(), color::muted())
        } else if self.failed {
            (if caps { "Incorrect password. Caps Lock is on." } else { "Incorrect password. Try again." }.to_string(), color::bad())
        } else if self.broken {
            ("The password couldn't be checked. Try again.".to_string(), color::bad())
        } else if caps {
            ("Caps Lock is on.".to_string(), color::muted())
        } else if self.finger.is_some() {
            ("Or use the fingerprint reader.".to_string(), color::muted())
        } else {
            (String::new(), color::muted())
        };
        let under = div().h(px(18.)).px(px(2.)).text_size(px(text::META)).text_color(rgb(tone)).child(said);

        let disclosure = (!self.asked.details.is_empty()).then(|| {
            let open = self.details;
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .id("details")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .press()
                        .text_size(px(text::META))
                        .text_color(rgb(color::muted()))
                        .hover(|s| s.text_color(rgb(color::text())))
                        .child(glyph("chevron", 14., color::muted()).with_transformation(gpui::Transformation::rotate(gpui::percentage(if open { 0.25 } else { 0. }))))
                        .child(if open { "Hide Details" } else { "Show Details" })
                        .stop(cx)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.details = !this.details;
                            window.focus(&gpui::Focusable::focus_handle(this.password.read(cx), cx), cx);
                            cx.notify();
                        })),
                )
                .when(open, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .p(px(12.))
                            .rounded(crate::look::round(crate::look::shape::CONTROL))
                            .bg(rgb(color::soft()))
                            .text_size(px(text::META))
                            .children(self.asked.details.iter().map(|(k, v)| {
                                let mono = k == "Command" || k == "Permission";
                                div()
                                    .flex()
                                    .gap(px(10.))
                                    .child(div().w(px(72.)).flex_none().text_color(rgb(color::muted())).child(k.clone()))
                                    .child(div().flex_1().min_w_0().text_color(rgb(color::text())).when(mono, |d| d.font_family("Geist Mono").text_size(px(text::CAPTION))).child(v.clone()))
                            })),
                    )
                })
        });

        let button = |id: &'static str| div().id(id).flex_1().h(px(crate::look::shape::BUTTON_LARGE)).flex().items_center().justify_center().rounded(crate::look::round(crate::look::shape::CONTROL)).text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM);
        let cancel = button("cancel")
            .border_1()
            .border_color(rgb(color::line()))
            .bg(rgb(color::panel()))
            .text_color(rgb(color::text()))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(color::soft())))
            .press_row()
            .child("Cancel")
            .stop(cx)
            .on_click(cx.listener(|this, _, window, cx| this.leave(window, cx)));
        let empty = self.password.read(cx).content.is_empty();
        let confirm = button("ok")
            .bg(rgb(color::default_fill()))
            .text_color(rgb(color::on_default()))
            .font_weight(FontWeight::SEMIBOLD)
            .when(self.checking || empty, |d| d.opacity(0.55))
            .when(!self.checking && !empty, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)).press())
            .child(self.asked.action.clone())
            .stop(cx)
            .on_click(cx.listener(|this, _, _, cx| this.done(cx)));

        div()
            .size_full()
            .relative()
            .on_key_down(cx.listener(Self::key))
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(div().absolute().top_0().left_0().size_full().bg(rgba(surface::DIM)).opacity(shown))
            .child(
                div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
                    div()
                        .relative()
                        .top(px(rise))
                        .opacity(shown)
                        .w(px(400.))
                        .flex()
                        .flex_col()
                        .rounded(crate::look::round(surface::RADIUS))
                        .border_1()
                        .border_color(rgb(color::line()))
                        .bg(rgb(color::panel()))
                        .shadow(crate::look::lifted_shadow())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .p(px(24.))
                                .pt(px(26.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(div().mb(px(6.)).size(px(44.)).flex().items_center().justify_center().rounded_full().bg(rgba((color::text() << 8) | 0x14)).child(glyph("lock", 20., color::text())))
                                        .child(div().text_center().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(self.asked.title.clone()))
                                        .child(div().text_center().text_size(px(text::CALLOUT)).line_height(px(19.)).text_color(rgb(color::muted())).child(line)),
                                )
                                .when(several, |d| d.child(div().mt(px(16.)).flex().flex_wrap().justify_center().gap(px(6.)).children(admins)))
                                .child(div().mt(px(18.)).flex().flex_col().gap(px(6.)).child(field).child(under))
                                .children(disclosure.map(|d| div().mt(px(4.)).child(d)))
                                .child(div().mt(px(18.)).flex().gap(px(10.)).child(cancel).child(confirm)),
                        ),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_names_the_change() {
        assert_eq!(action_of("The firewall is turning off, for everyone on this computer."), "Turn Off Firewall");
        assert_eq!(action_of("The firewall is turning on, for everyone on this computer."), "Turn On Firewall");
        assert_eq!(action_of("GIMP is being installed on the system, for everyone on this computer."), "Install for Everyone");
        assert_eq!(action_of("gimp and vlc are being installed on the system, for everyone on this computer."), "Install for Everyone");
        assert_eq!(action_of("GIMP is being removed from the system, for everyone on this computer."), "Remove for Everyone");
        assert_eq!(action_of("The firewall is letting Syncthing in, for everyone on this computer."), "Allow Syncthing");
        assert_eq!(action_of("The firewall is closing to Syncthing, for everyone on this computer."), "Block Syncthing");
        assert_eq!(action_of("This computer's name is changing."), "Rename Computer");
        assert_eq!(action_of("This computer's time zone is changing, for everyone on it."), "Change Time Zone");
        assert_eq!(action_of("This computer is going to stop updating by itself."), "Turn Off Updates");
        assert_eq!(action_of("This computer is going to update by itself, every day."), "Turn On Updates");
        assert_eq!(action_of("A setting for everyone on this computer is changing."), "Change Setting");
        assert_eq!(action_of("anna is being taken off this computer."), "Remove anna");
        assert_eq!(action_of("anna is coming back to this computer."), "Restore anna");
        assert_eq!(action_of("eve is being added to this computer."), "Add eve");
        assert_eq!(action_of("Authentication is required to mount the disk"), "Allow");
        assert_eq!(action_of("Settings is being unlocked to change settings for everyone on this computer."), "Unlock");
        assert_eq!(action_of("tailscale is being set up on the system, for everyone on this computer."), "Set Up for Everyone");
    }

    #[test]
    fn whose_password() {
        assert_eq!(whose(&name_from_gecos("Ada,,,", "ada")), "Ada's password");
        assert_eq!(whose(&name_from_gecos("", "anna")), "anna's password");
        let admins = vec![Admin { login: "anna".into(), name: "Anna".into() }, Admin { login: "ada".into(), name: "Ada".into() }];
        assert_eq!(first_asked(&admins, Some("ada")), 1);
        assert_eq!(first_asked(&admins, Some("eve")), 0);
        assert_eq!(initial("ada"), "A");
        assert_eq!(initial(" Øystein"), "Ø");
        assert_eq!(initial(""), "?");
    }

    fn details(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn pkexec_is_said_in_words_with_the_command_under_details() {
        let exec = "org.freedesktop.policykit.exec";
        let a = describe(exec, "Authentication is needed to run `/run/current-system/sw/bin/true' as the super user", &details(&[("program", "/run/current-system/sw/bin/true"), ("command_line", "/run/current-system/sw/bin/true"), ("user", "root")]), Some("a terminal (foot)"));
        assert_eq!(a.title, "“true” wants to run as an administrator");
        assert_eq!(a.action, "Allow");
        assert!(a.warning.is_some());
        assert_eq!(a.details[0], ("Command".to_string(), "/run/current-system/sw/bin/true".to_string()));
        assert!(a.details.contains(&("Asked by".to_string(), "a terminal (foot)".to_string())));
        assert!(a.details.contains(&("Permission".to_string(), exec.to_string())));
        let s = describe(exec, "", &details(&[("program", "/bin/sh"), ("command_line", "/bin/sh /nix/store/abc-update/bin/update.sh --now"), ("user", "root")]), None);
        assert_eq!(s.title, "The script “update.sh” wants to run as an administrator");
        assert_eq!(s.details[0].1, "/bin/sh /nix/store/abc-update/bin/update.sh --now");
        let c = describe(exec, "", &details(&[("program", "/bin/sh"), ("command_line", "/bin/sh -c echo hi"), ("user", "root")]), None);
        assert_eq!(c.title, "A shell command wants to run as an administrator");
        let anna = describe(exec, "", &details(&[("program", "/usr/bin/id"), ("command_line", "/usr/bin/id"), ("user", "anna")]), None);
        assert_eq!(anna.title, "“id” wants to run as anna");
        let (usb, ours, _) = program_said("/nami/bin/nami", "/nami/bin/nami usb-write --yes img /dev/sdb", |_| true);
        assert_eq!((usb.as_str(), action_of(&usb).as_str(), ours), ("A USB drive is being written.", "Write Drive", true));
        let (back, _, _) = program_said("/run/current-system/sw/bin/nami-backup", "/run/current-system/sw/bin/nami-backup restore 3 /home/ada", |_| true);
        assert_eq!(action_of(&back), "Restore Files");
    }

    #[test]
    fn pkexec_from_its_message_alone() {
        let exec = "org.freedesktop.policykit.exec";
        let m = "Authentication is needed to run `/run/current-system/sw/bin/true' as the super user";
        assert_eq!(pkexec_of(m), Some(("/run/current-system/sw/bin/true".to_string(), "root".to_string())));
        let a = describe(exec, m, &HashMap::new(), None);
        assert_eq!(a.title, "“true” wants to run as an administrator");
        assert_eq!(a.details[0], ("Command".to_string(), "/run/current-system/sw/bin/true".to_string()));
        let s = describe(exec, "Authentication is needed to run `/bin/sh /nix/store/x-update/update.sh' as the super user", &HashMap::new(), None);
        assert_eq!(s.title, "The script “update.sh” wants to run as an administrator");
        assert_eq!(s.details[0].1, "/bin/sh /nix/store/x-update/update.sh");
        assert_eq!(pkexec_of("Authentication is needed to run `/usr/bin/id' as user `anna'"), Some(("/usr/bin/id".to_string(), "anna".to_string())));
        assert_eq!(pkexec_of("Authentication is required to mount the disk"), None);
        assert_eq!(clean_name(".ghostty-wrapped"), "ghostty");
        assert_eq!(clean_name(".ghostty-wrappe"), "ghostty");
    }

    #[test]
    fn nami_and_other_requests() {
        let said = describe("org.namios.change-computer", "The firewall is turning off, for everyone on this computer.", &HashMap::new(), None);
        assert_eq!((said.title.as_str(), said.action.as_str()), ("The firewall is turning off, for everyone on this computer.", "Turn Off Firewall"));
        let backup = describe("org.freedesktop.systemd1.manage-units", "Authentication is required to start 'nami-backup-now.service'.", &HashMap::new(), None);
        assert_eq!((backup.title.as_str(), backup.action.as_str()), ("A backup is starting now.", "Back Up Now"));
        let t = describe("org.namios.change-computer", "Change this computer", &details(&[("namios.about", "The firewall is turning off, for everyone on this computer.")]), Some("Settings"));
        assert_eq!((t.title.as_str(), t.action.as_str()), ("The firewall is turning off, for everyone on this computer.", "Turn Off Firewall"));
        assert!(!t.details.iter().any(|(k, _)| k == "Command"));
        let f = describe("net.reactivated.fprint.device.enroll", "Privileges are required to enroll or delete fingerprints.", &HashMap::new(), Some("Settings"));
        assert_eq!((f.title.as_str(), f.warning.as_deref(), f.action.as_str()), ("Your fingerprints are being changed.", None, "Allow"));
        let m = describe("org.freedesktop.udisks2.filesystem-mount", "Authentication is required to mount the disk.", &HashMap::new(), None);
        assert_eq!((m.title.as_str(), m.action.as_str()), ("An administrator's password is needed to mount the disk", "Allow"));
    }

    #[test]
    fn the_helpers_lines() {
        assert_eq!(heard("PAM_PROMPT_ECHO_OFF Password: "), Some(Heard::Prompt));
        assert_eq!(heard("PAM_TEXT_INFO Place your finger on the fingerprint reader"), Some(Heard::Info("Place your finger on the fingerprint reader".into())));
        assert_eq!(heard("PAM_ERROR_MSG Failed to match fingerprint"), Some(Heard::Info("Failed to match fingerprint".into())));
        assert_eq!(heard("SUCCESS"), Some(Heard::Done(true)));
        assert_eq!(heard("FAILURE"), Some(Heard::Done(false)));
        assert_eq!(heard("PAM_TEXT_INFO "), None);
        assert_eq!(heard("something else"), None);
    }

    #[test]
    fn a_process_and_its_parent() {
        let (name, parent, sure) = process(std::process::id()).unwrap();
        assert!(!name.is_empty());
        assert!(parent > 0);
        assert!(sure);
        assert_eq!(who_said("nami-gui", false), "nami-gui (unverified)");
    }

    #[test]
    fn a_program_named_as_namis_own_is_not_namis_own() {
        let all = |_: &str| true;
        let (said, ours, file) = program_said("/home/kid/.local/bin/nami-backup", "/home/kid/.local/bin/nami-backup restore 3 /home/kid", all);
        assert_eq!((said.as_str(), ours, file.as_deref()), ("“nami-backup” wants to run as an administrator", false, Some("/home/kid/.local/bin/nami-backup")));
        for (program, line) in [("/tmp/nami", "/tmp/nami usb-write x /dev/sdb"), ("/home/kid/cpu-limit", "/home/kid/cpu-limit 100"), ("nami-backup", "nami-backup restore 3"), ("/home/kid/bin/namios-installer", "/home/kid/bin/namios-installer")] {
            assert!(!program_said(program, line, all).1, "{program}");
        }
        assert!(program_said(NAMI_BACKUP, "/run/current-system/sw/bin/nami-backup restore 3", all).1);
        assert!(program_said(CPU_LIMIT, "/etc/namios/cpu-limit 100", all).1);
        assert!(!program_said(CPU_LIMIT, "/etc/namios/cpu-limit 100", |_| false).1);
        let exec = "org.freedesktop.policykit.exec";
        let kid = describe(exec, "Authentication is needed to run `/home/kid/.local/bin/nami-backup restore 3 /home/kid' as the super user", &HashMap::new(), None);
        assert_eq!(kid.action, "Allow");
        assert!(kid.warning.as_deref().is_some_and(|w| w.contains("/home/kid/.local/bin/nami-backup") && w.contains("any change")));
        let mine = std::env::temp_dir().join(format!("polkit-own-{}", std::process::id()));
        std::fs::write(&mine, "").unwrap();
        assert!(!root_owned(mine.to_str().unwrap()) || unsafe { libc::getuid() } == 0);
        let _ = std::fs::remove_file(&mine);
        assert!(!root_owned("relative/nami"));
    }

    #[test]
    fn only_polkit_may_ask() {
        assert!(from_polkit(Some(":1.4"), Some(":1.4")));
        assert!(!from_polkit(Some(":1.99"), Some(":1.4")));
        assert!(!from_polkit(None, Some(":1.4")));
        assert!(!from_polkit(Some(":1.4"), None));
    }
}
