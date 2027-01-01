//! `nami usb`: a whole computer on a USB drive, from a system file.
//!
//! nami assembles it from the binary cache (kernel, systemd, desktop, apps)
//! and writes the rest itself: boot setup, /etc, users, the disk image.
//! No Nix or NixOS: system/ says how the pieces fit, image.rs makes the disk.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Deserialize;

use crate::config::Config;
use crate::index::Index;
use crate::store::Store;

mod image;
mod devicetree;
pub mod iso;
pub mod drop_in;
pub mod live;
mod login_check;
mod boot_finished;
pub mod seed;
mod install;
pub use install::{from_stick, install as install_to, list_json as install_list, Choice, FirstStart};
mod windows;
mod initrd;
mod people;
mod secureboot;
pub mod system;
mod tar;
pub mod history;
pub(crate) mod cli;
pub(crate) mod cmd;
pub mod default_apps;
pub mod drivers;
mod plugin;
#[cfg(test)]
mod package_tests;
pub use plugin::NAMI_OS;

pub use crate::config::computer::{check, parse_hours, password_from_stdin, timezone_ok, Os, User, CHILDREN};
pub(crate) use crate::config::computer::PASSWORDS;

/// `nami os-paths`: the store paths of everything the computer `file` lists, with their closures.
pub fn print_paths(index: &Index, file: &Path) -> Result<usize> {
    let config = crate::config::load(file)?;
    let os = config.os.clone().unwrap_or_default();
    let mut names: Vec<String> = os.packages.iter().chain(&config.packages).filter(|p| !crate::config::is_set(p, index) && !crate::build::Builder::is_recipe(p) && !p.starts_with("github:")).cloned().collect();
    let mut all = os.services.clone();
    all.extend(config.services.clone());
    for s in crate::services::parse_all(&all)? {
        names.extend(s.package_name());
    }
    let mut paths = Vec::new();
    for name in system::package_names(&names, &os.without) {
        match system::resolve(index, &name) {
            Ok(p) => paths.extend(p),
            Err(e) => eprintln!("{name}: {e:#}"),
        }
    }
    paths.sort();
    paths.dedup();
    for p in &paths {
        println!("{p}");
    }
    Ok(paths.len())
}

pub fn print_checks(file: &Path) -> Result<()> {
    let config = crate::config::load(file)?;
    let os = config.os.unwrap_or_default();
    for (name, c) in &os.checks {
        ensure!(![name, &c.run, &c.expect].iter().any(|s| s.contains('\t') || s.contains('\n')), "checks.{name}: one line each, no tabs");
        println!("{name}\t{}\t{}", c.run, c.expect);
    }
    if let Some(first) = os.desktop.first() {
        let mut sessions: Vec<String> = os.desktop.iter().map(|d| format!("{d}.desktop")).collect();
        sessions.sort();
        println!("the login screen's sessions: the file's desktops\tls /run/current-system/sessions/wayland-sessions | tr '\\n' ' '\t^{} $", sessions.join(" "));
        println!("everyone starts in the first desktop ({first})\tcat /run/current-system/default-session\t^{first}$");
    }
    Ok(())
}

/// The first person on an image for anyone, from the login screen's first-start setup
/// (`nami first-person`, JSON on stdin).
#[derive(Debug, Default, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct FirstPerson {
    pub login: String,
    #[serde(default)]
    pub name: String,
    // Never kept: the seed's finish doesn't need it.
    #[serde(default, skip_serializing)]
    pub password: String,
    /// Already hashed (`$6$...`): an ISO install's first start (install.rs). Never kept.
    #[serde(default, rename = "password-hash", skip_serializing)]
    pub password_hash: Option<String>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub keyboard: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    /// Their chosen look, for `namios:` in their own file. Left out: nothing of theirs is written.
    #[serde(default)]
    pub look: seed::Look,
    /// The zone found or guessed for the clock now, while `timezone: auto` looks again once online.
    #[serde(default, rename = "timezone-now", skip_serializing_if = "Option::is_none")]
    pub timezone_now: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The setup left a picture at `PICTURES`/<login>.png.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub picture: bool,
}

pub const PICTURES: &str = "/var/lib/namios-greeter-look";

/// As AccountsService may keep it: one short line.
pub fn hint_is_fine(hint: &str) -> bool {
    hint.chars().count() <= 120 && !hint.chars().any(char::is_control)
}

/// The edits to system.nami that make `p` its first person and admin.
/// Only while nobody is on it; the password goes to the apply that follows.
pub fn first_person(file: &Path, p: &FirstPerson) -> Result<Vec<crate::config_edit::Op>> {
    let os = crate::config::load(file)?.os.unwrap_or_default();
    ensure!(os.users.is_empty(), "this computer has people already ({}): an administrator adds more", os.users.keys().cloned().collect::<Vec<_>>().join(", "));
    ensure!(p.hint.as_deref().is_none_or(hint_is_fine), "hint: one line, 120 characters at most");
    ensure!(p.timezone_now.as_deref().is_none_or(timezone_ok), "timezone-now: {:?}", p.timezone_now);
    let ops = answers(p, None)?;
    match &p.password_hash {
        Some(h) if p.password.is_empty() => {
            ensure!(h.starts_with('$') && !h.contains([':', '\n']), "password-hash: not a password hash");
            let _ = HASHES.set([(p.login.clone(), h.clone())].into());
        }
        _ => {
            ensure!(!p.password.is_empty(), "a password");
            let _ = PASSWORDS.set([(p.login.clone(), p.password.clone())].into());
        }
    }
    Ok(ops)
}

pub const PASSWORD_HASH: &str = "password-hash";

pub fn hash_password(password: &str) -> String {
    sha512_crypt(password.as_bytes(), &salt())
}

/// The edits that put what `p` said in a computer's file. `theirs`: a config repo's
/// own file, whose hostname, language, keyboard and time zone win where it says them.
pub fn answers(p: &FirstPerson, theirs: Option<&Os>) -> Result<Vec<crate::config_edit::Op>> {
    use crate::config_edit::Op;
    let mut probe = Os { users: [(p.login.clone(), User { admin: true, ..Default::default() })].into(), hostname: p.hostname.clone(), ..Default::default() };
    probe.users.get_mut(&p.login).unwrap().name = (!p.name.trim().is_empty()).then(|| p.name.trim().to_string());
    if let Some(problem) = check(&probe).into_iter().next() {
        bail!("{problem}");
    }
    let field = |v: &Option<String>, what: &str| -> Result<Option<String>> {
        match v.as_deref().map(str::trim) {
            Some(t) if !t.is_empty() => {
                ensure!(t.chars().all(|c| c.is_ascii_alphanumeric() || "_-+./@".contains(c)), "{what}: {t:?}");
                Ok(Some(t.to_string()))
            }
            _ => Ok(None),
        }
    };
    let set = |path: &[&str], v: serde_yaml::Value| Op::Set { path: path.iter().map(|s| s.to_string()).collect(), value: v };
    let name = probe.users[&p.login].name.clone();
    let mut ops = Vec::new();
    if theirs.is_some_and(|t| t.users.contains_key(&p.login)) {
        // In the file already: only name and admin are set.
        if let Some(n) = name {
            ops.push(set(&["users", &p.login, "name"], n.into()));
        }
        ops.push(set(&["users", &p.login, "admin"], true.into()));
    } else {
        let mut person = serde_yaml::Mapping::new();
        if let Some(n) = name {
            person.insert("name".into(), n.into());
        }
        person.insert("admin".into(), true.into());
        ops.push(set(&["users", &p.login], person.into()));
    }
    let said = |key: &str| {
        theirs.is_some_and(|t| match key {
            "hostname" => t.hostname.is_some(),
            "language" => t.language.is_some(),
            "keyboard" => t.keyboard.is_some(),
            _ => t.timezone.is_some(),
        })
    };
    if let Some(h) = p.hostname.as_ref().filter(|_| !said("hostname")) {
        ops.push(set(&["hostname"], h.clone().into()));
    }
    for (key, v) in [("language", &p.language), ("keyboard", &p.keyboard), ("timezone", &p.timezone)] {
        if let Some(v) = field(v, key)?.filter(|_| !said(key)) {
            ensure!(key != "timezone" || v == "auto" || timezone_ok(&v), "timezone: {v:?}");
            ops.push(set(&[key], v.into()));
        }
    }
    Ok(ops)
}

/// `nami usb --json`: progress as JSON lines on stdout, for nami-gui.
pub(crate) static JSON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// `nami first-person`'s password-hash, by login.
static HASHES: std::sync::OnceLock<std::collections::BTreeMap<String, String>> = std::sync::OnceLock::new();

pub fn json_progress() {
    JSON.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn report(step: &str, percent: Option<u64>, message: &str) {
    if JSON.load(std::sync::atomic::Ordering::Relaxed) {
        // A closed reader (nami-gui gone) mustn't stop an install halfway: errors are ignored.
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", serde_json::json!({ "step": step, "percent": percent, "message": message }));
        let _ = out.flush();
    }
}

/// For `nami usb --list`: each removable disk, and why it can't be written if it can't.
pub fn list_sticks(json: bool) -> Result<()> {
    let found: Vec<serde_json::Value> = sticks()
        .iter()
        .map(|d| {
            let sys = PathBuf::from("/sys/class/block").join(d.file_name().unwrap_or_default());
            let read = |f: &str| std::fs::read_to_string(sys.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
            let bytes = read("size").parse::<u64>().unwrap_or(0) * 512;
            let model = format!("{} {}", read("device/vendor"), read("device/model")).trim().to_string();
            let problem = check_stick(d, 0).err().map(|e| format!("{e:#}"));
            serde_json::json!({ "device": d, "model": if model.is_empty() { "USB disk".to_string() } else { model }, "bytes": bytes, "problem": problem })
        })
        .collect();
    if json {
        println!("{}", serde_json::Value::Array(found));
    } else if found.is_empty() {
        println!("no USB drives or removable disks plugged in");
    } else {
        for d in &found {
            let gb = d["bytes"].as_u64().unwrap_or(0) as f64 / 1e9;
            let problem = d["problem"].as_str().map(|p| format!(": {p}")).unwrap_or_default();
            println!("{}  {} ({gb:.1} GB){problem}", d["device"].as_str().unwrap_or(""), d["model"].as_str().unwrap_or(""));
        }
    }
    Ok(())
}

pub struct Flags {
    pub to: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub yes: bool,
    /// No image: the system for a VM, into this folder.
    pub system_only: Option<PathBuf>,
    /// For anyone: nobody on it (the first start asks), no secrets, no Secure Boot key of its own.
    pub for_anyone: bool,
    pub iso: bool,
    /// The kind of computer it's for (`nami iso --arch aarch64`): this one's if not said.
    pub arch: Option<String>,
}

pub(crate) use crate::machine::locate_computer as locate;

enum Passwords {
    /// A new USB drive: ask (once per computer name; the hash is kept for the next build).
    Ask,
    /// The running computer: people added since get a locked account until `sudo passwd`.
    Keep,
}

/// What a whole computer's `os:` needs: something that starts it, and a login screen for its desktops.
pub fn check_whole(os: &Os) -> Vec<String> {
    let mut out = Vec::new();
    if !os.packages.iter().any(|p| p == "systemd") {
        out.push("nothing here starts the computer: list base (or a package that lists it, like namios)".into());
    }
    for (name, sh) in os.users.iter().filter_map(|(n, u)| Some((n, u.login_shell.as_ref()?))) {
        if !os.packages.iter().any(|p| p == sh) {
            out.push(format!("os.users.{name}.login-shell: {sh} isn't installed: list {sh} under packages"));
        }
    }
    if !os.desktop.is_empty() && os.login_screen.is_none() {
        out.push(format!("os.desktop: {} needs a login screen: list namios-greeter or gdm", os.desktop.join(", ")));
    }
    out
}

fn os_of(file: &Path, config: &Config) -> Result<Os> {
    let os = config.os.clone().ok_or_else(|| anyhow!("{}: nothing for a computer here. Start from namiOS: `nami new laptop --from namios` (`nami new` lists them)", file.display()))?;
    let problems: Vec<String> = check(&os).into_iter().chain(check_whole(&os)).collect();
    if !problems.is_empty() {
        for p in &problems {
            eprintln!("{}: {p}", file.display());
        }
        bail!("{} has {} problem(s)", file.display(), problems.len());
    }
    ensure!(config.home.is_none() && config.settings.is_none(), "{}: `home` and `settings` are each person's own (their config repo); settings for everyone go under os.settings", file.display());
    Ok(os)
}

/// os.users with uids; those already in `passwd` keep theirs.
fn people(os: &Os, passwords: Passwords, host: &str, passwd: &str) -> Result<Vec<system::Person>> {
    let mut users = os.users.clone();
    // An image for anyone, before its first start's setup: nobody yet.
    if users.is_empty() && matches!(passwords, Passwords::Keep) {
        return Ok(Vec::new());
    }
    if users.is_empty() {
        ensure!(matches!(passwords, Passwords::Ask) && crate::errors::may_ask(), "os.users: nobody to log in as; add someone in `users`, like `you {{ admin true }}`");
        let name = loop {
            eprint!("nobody to log in as yet (os.users); a login name for the new computer: ");
            std::io::stderr().flush()?;
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            let name = line.trim().to_string();
            let probe = Os { users: [(name.clone(), User::default())].into(), ..Default::default() };
            match check(&probe).into_iter().next() {
                None if !name.is_empty() => break name,
                Some(p) => eprintln!("{p}"),
                None => {}
            }
        };
        users.insert(name, User { admin: true, ..Default::default() });
    }
    let uids: BTreeMap<String, u32> = passwd.lines().filter_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        Some((f.first()?.to_string(), f.get(2)?.parse().ok()?))
    }).collect();
    let mut next = 1000;
    let saved_file = work_dir().join(format!("{host}.passwords.json"));
    let mut saved: BTreeMap<String, String> = std::fs::read(&saved_file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let mut out = Vec::new();
    for (login, u) in &users {
        let uid = match uids.get(login) {
            Some(uid) => *uid,
            None => {
                while uids.values().any(|v| *v == next) || out.iter().any(|p: &system::Person| p.uid == next) {
                    next += 1;
                }
                next
            }
        };
        let password = match (&u.password, &passwords) {
            (Some(h), _) => h.clone(),
            // A password given now (`--password-stdin`), else the one it has (os-users keeps it).
            (None, Passwords::Keep) => match PASSWORDS.get().and_then(|all| all.get(login)) {
                Some(p) => sha512_crypt(p.as_bytes(), &salt()),
                None => HASHES.get().and_then(|all| all.get(login)).cloned().unwrap_or_else(|| "!".to_string()),
            },
            (None, Passwords::Ask) => match saved.get(login).filter(|_| PASSWORDS.get().is_none()) {
                Some(h) => {
                    eprintln!("{login}'s password: the one you gave last time (delete {} to give a new one)", saved_file.display());
                    h.clone()
                }
                None => {
                    let h = ask_password(login)?;
                    saved.insert(login.clone(), h.clone());
                    std::fs::create_dir_all(work_dir())?;
                    crate::store::write_atomic_mode(&saved_file, &serde_json::to_vec(&saved)?, 0o600)?;
                    h
                }
            },
        };
        out.push(system::Person {
            login: login.clone(),
            name: u.name.clone().unwrap_or_else(|| login.clone()),
            uid,
            admin: u.admin,
            password,
            groups: u.groups.clone(),
            ssh_keys: u.ssh_key.clone(),
            login_shell: u.login_shell.clone(),
            child: u.child,
            hours: u.hours.as_deref().and_then(parse_hours),
            without: u.without.clone(),
        });
    }
    Ok(out)
}

/// In /etc/nami: the config repo the computer was made from; each person's
/// <login>/user.nami in it is applied at their first login.
pub const REPO_FILE: &str = "repo";

/// The config repo named, the one a folder is a clone of, or the one a computer nami made came from.
fn repo_of(arg: Option<&str>, file: &Path) -> Option<String> {
    if let Some(a) = arg.filter(|a| crate::machine::is_repo(a)) {
        return Some(crate::machine::split_computer(a).0);
    }
    let dir = file.parent()?;
    if let Ok(r) = std::fs::read_to_string(dir.join(REPO_FILE)) {
        return Some(r.trim().to_string()).filter(|r| !r.is_empty());
    }
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["remote", "get-url", "origin"]).output().ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !url.is_empty() && !crate::config::people(dir).is_empty()).then_some(url)
}

fn spec<'a>(store: &Store, file: &Path, config: &'a Config, os: &'a Os, base: &'a Path, people: Vec<system::Person>, generation: u64, index: &Index, secrets_key: PathBuf, whole: bool, was: &system::Had) -> Result<system::Spec<'a>> {
    let mut extra = Vec::new();
    for p in os.packages.iter().chain(&config.packages) {
        if crate::config::is_set(p, index) {
        } else if crate::releases::is_release(p) {
            eprintln!("leaving out {p}: a program from a repository's releases can't be part of the system yet (`nami install --user` it)");
        } else if !crate::ops::is_remote(p) && !crate::build::Builder::is_recipe(p) {
            extra.push(p.clone());
        }
    }
    let set = kernel_set(os.kernel.as_deref())?;
    ensure!(index.get(&format!("{set}.kernel")).is_ok(), "boot: kernel: {}: the catalog has no {set}.kernel", os.kernel.as_deref().unwrap_or("linux"));
    let mut services = Vec::new();
    let mut all = os.services.clone();
    all.extend(config.services.clone());
    for s in crate::services::parse_all(&all)? {
        if let Some(p) = s.package_name().filter(|p| index.get(p).is_err()) {
            eprintln!("leaving out services.{}: no package {p} in the catalog", s.name);
            continue;
        }
        if let Some(p) = s.package_name()
            && !extra.contains(&p) {
                extra.push(p);
            }
        services.push(s);
    }
    let language = os.language.clone().unwrap_or_else(host_language);
    if extra.iter().any(|p| p == "hunspell")
        && let Some(d) = dictionaries(&language).into_iter().find(|d| index.get(d).is_ok())
            && !extra.contains(&d) {
                extra.push(d);
            }
    Ok(system::Spec {
        generation,
        hostname: os.hostname.clone().unwrap_or_else(|| "nami".into()),
        timezone: os.timezone.clone().unwrap_or_else(host_timezone),
        language,
        keyboard: os.keyboard.clone().unwrap_or_else(host_keyboard),
        desktops: os.desktop.clone(),
        login_screen: login_screen(file, os),
        distribution: os.distribution.clone(),
        roles: os.roles.clone(),
        people,
        packages: for_kernel(&system::package_names(&extra, &os.without), &set),
        built: {
            let mut built = recipes(store, index, config, base, whole, was)?;
            built.extend(from_repos(store, index, config, file, whole, was)?);
            built
        },
        replace: config.replace_plan(),
        settings: os.settings.as_ref(),
        files: crate::config::merge_files(os.files.clone(), config.files.clone())?,
        start: os.start.iter().filter(|u| !os.mask.contains(u)).cloned().collect(),
        start_per_person: os.start_per_person.iter().filter(|u| !os.mask.contains(u)).cloned().collect(),
        environment: os.environment.clone().into_iter().collect(),
        wrappers: os.wrappers.clone(),
        login: os.login.clone(),
        login_services: os.login_services.clone().into_iter().collect(),
        build_tools: os.build_tools.clone(),
        early_boot: os.early_boot.clone(),
        initrd_programs: os.initrd_programs.clone(),
        initrd_modules: os.initrd_modules.clone(),
        kernel_modules: for_kernel(&without(&os.kernel_modules, &os.without), &set),
        firmware: for_kernel(&without(&os.firmware, &os.without), &set),
        graphics: for_kernel(&without(&os.graphics, &os.without), &set),
        graphics_32bit: for_kernel(&without(&os.graphics_32bit, &os.without), &set),
        libraries: without(&os.libraries, &os.without),
        kernel_options: os.kernel_options.iter().fold(Vec::new(), |mut all, o| {
            if !all.contains(o) {
                all.push(o.clone());
            }
            all
        }),
        kernel: set.clone(),
        unfree: config.allow_unfree(),
        groups: os.groups.clone().into_iter().collect(),
        name_lookup: os.name_lookup.clone(),
        mask: os.mask.clone(),
        units: os.units.clone().into_iter().collect(),
        build: os.build.clone().into_iter().collect(),
        base,
        services,
        source: file.display().to_string(),
        flat: crate::config::flat(file)?,
        secrets_key,
    })
}

fn login_screen(_file: &Path, os: &Os) -> Option<String> {
    os.login_screen.clone()
}

/// Kernel packages (`linuxPackages.nvidia_x11`) for the system's kernel (`linuxPackages_zen.nvidia_x11`).
fn for_kernel(names: &[String], set: &str) -> Vec<String> {
    names.iter().map(|n| match n.strip_prefix("linuxPackages.") {
        Some(rest) => format!("{set}.{rest}"),
        None => n.clone(),
    }).collect()
}

/// The kernel's package set in nixpkgs (`linux_zen` -> `linuxPackages_zen`).
fn kernel_set(kernel: Option<&str>) -> Result<String> {
    match kernel {
        None | Some("linux") => Ok("linuxPackages".into()),
        Some(k) => {
            let rest = k.strip_prefix("linux_").filter(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            let rest = rest.ok_or_else(|| anyhow!("boot: kernel: {k}: a kernel's name in nixpkgs, like linux_zen or linux_xanmod"))?;
            Ok(format!("linuxPackages_{rest}"))
        }
    }
}

fn without(names: &[String], left_out: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        if !left_out.contains(n) && !out.contains(n) {
            out.push(n.clone());
        }
    }
    out
}

/// Recipes the file and its packages list (`./my-app`), built here.
fn recipes(store: &Store, index: &Index, config: &Config, base: &Path, whole: bool, was: &system::Had) -> Result<Vec<(String, Vec<String>)>> {
    let os = config.os.as_ref().map(|o| o.packages.as_slice()).unwrap_or_default();
    let mut wanted: Vec<(String, PathBuf)> = Vec::new();
    for p in config.packages.iter().chain(os).filter(|p| crate::build::Builder::is_recipe(p)) {
        if !wanted.iter().any(|(w, _)| w == p) {
            wanted.push((p.clone(), base.join(p)));
        }
    }
    let builder = crate::build::Builder::new(store, index);
    let mut out = Vec::new();
    for (name, dir) in wanted {
        crate::say!("building {name}");
        // The version before stays, or it's left out, loudly rather than holding up the rest; an update waits out a network blink.
        let built = builder.build(&dir);
        if let Some((paths, said)) = built.as_ref().err().and_then(|e| system::stays(store, was, &name, e)) {
            crate::say!("{said}");
            out.push((name, paths));
            continue;
        }
        let built = match built {
            Ok(b) => b,
            Err(e) if whole && system::unreachable(&e) => return Err(e.context(format!("building {name} for the system"))),
            Err(e) => {
                eprintln!("leaving out {name}: building it for the system failed: {e:#}");
                continue;
            }
        };
        let mut paths: Vec<String> = built.install_paths();
        paths.extend(built.outputs.values().filter(|p| !paths.contains(p)).cloned().collect::<Vec<_>>());
        out.push((name, paths));
    }
    Ok(out)
}

/// Packages of a GitHub repository (`github:numtide/treefmt#default`: its flake's, or its own
/// package file's), each at the commit nami.lock has. They stay there through the daily update:
/// `nami layers --update` moves them on.
fn from_repos(store: &Store, index: &Index, config: &Config, file: &Path, whole: bool, was: &system::Had) -> Result<Vec<(String, Vec<String>)>> {
    let os = config.os.as_ref().map(|o| o.packages.as_slice()).unwrap_or_default();
    let mut wanted: Vec<&String> = Vec::new();
    for p in config.packages.iter().chain(os).filter(|p| crate::ops::is_remote(p) && !crate::releases::is_release(p)) {
        if !wanted.contains(&p) {
            wanted.push(p);
        }
    }
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let lock_file = crate::lock::path_for(file);
    let mut lock = crate::lock::load(&lock_file)?;
    let before = serde_json::to_value(&lock.packages)?;
    let mut builder = crate::build::Builder::new(store, index);
    builder.allow_unfree = config.allow_unfree();
    let mut out = Vec::new();
    for name in wanted {
        let pinned = lock.packages.get(name).filter(|l| !crate::flake::moves(store, name, l.rev.as_deref(), false)).cloned();
        if let Some(l) = pinned.as_ref().filter(|l| !l.paths.is_empty() && l.paths.iter().all(|p| store.is_valid(crate::store::base_name(p)))) {
            out.push((name.clone(), l.paths.clone()));
            continue;
        }
        crate::say!("building {name}");
        match crate::ops::resolve_remote(&builder, store, name, pinned.as_ref().and_then(|l| l.rev.as_deref())) {
            Ok((e, rev)) => {
                lock.packages.insert(name.clone(), crate::lock::Locked { name: e.name, paths: e.paths.clone(), rev: Some(rev), inputs: Vec::new() });
                out.push((name.clone(), e.paths));
            }
            Err(e) => {
                if let Some((paths, said)) = system::stays(store, was, name, &e) {
                    crate::say!("{said}");
                    out.push((name.clone(), paths));
                } else if whole && system::unreachable(&e) {
                    return Err(e.context(format!("building {name} for the system")));
                } else {
                    eprintln!("leaving out {name}: building it for the system failed: {e:#}");
                }
            }
        }
    }
    if serde_json::to_value(&lock.packages)? != before {
        crate::lock::save(&lock_file, &lock)?;
    }
    Ok(out)
}

/// nami itself for the drive: must be the static build (NAMI_USB_BINARY names another).
fn nami_binary() -> Result<PathBuf> {
    let exe = match std::env::var_os("NAMI_USB_BINARY") {
        Some(p) => PathBuf::from(p),
        None => std::env::current_exe()?,
    };
    ensure!(is_static(&exe)?, "{} is linked to this computer's own libraries, so it can't go on the USB drive; use nami from install.sh (or set NAMI_USB_BINARY to a static build)", exe.display());
    Ok(exe)
}

fn is_static(path: &Path) -> Result<bool> {
    Ok(interpreter(path)?.is_none())
}

/// The ELF's PT_INTERP, if it has one.
pub(crate) fn interpreter(path: &Path) -> Result<Option<String>> {
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf)?;
    let buf = &buf[..n];
    ensure!(buf.len() >= 64 && &buf[..4] == b"\x7fELF" && buf[4] == 2, "{}: not a 64-bit program", path.display());
    let u16_at = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]) as usize;
    let phoff = u64::from_le_bytes(buf[0x20..0x28].try_into()?) as usize;
    let (size, count) = (u16_at(0x36), u16_at(0x38));
    for i in 0..count {
        let o = phoff + i * size;
        if o + 0x28 > buf.len() {
            break;
        }
        if u32::from_le_bytes(buf[o..o + 4].try_into()?) == 3 {
            let at = u64::from_le_bytes(buf[o + 8..o + 16].try_into()?) as usize;
            let len = u64::from_le_bytes(buf[o + 32..o + 40].try_into()?) as usize;
            let name = buf.get(at..at + len).ok_or_else(|| anyhow!("{}: its interpreter's name is past the start of the file", path.display()))?;
            return Ok(Some(String::from_utf8_lossy(name).trim_end_matches('\0').to_string()));
        }
    }
    Ok(None)
}

pub fn usb(store: &Store, root: &Path, arg: &str, flags: Flags) -> Result<()> {
    let file = locate(root, arg)?;
    // (Its file's `on` blocks are for the computer made.)
    if let Some(arch) = flags.arch.as_deref() {
        let processor = if crate::cross::system_of(arch)?.starts_with("aarch64") { "arm" } else { "x86" };
        crate::lang::Facts { processor, ..crate::lang::Facts::here() }.everywhere();
    }
    let mut config = crate::config::load(&file)?;
    let mut os = os_of(&file, &config)?;
    // `tools`: this computer's catalog, for what runs here (the image's tools); `index`: the
    // computer made's, another kind's with --arch (its catalog beside this one's).
    let tools = Index::load(store).map_err(|_| anyhow!("no package catalog yet; run `nami update` first"))?;
    let other = match flags.arch.as_deref() {
        Some(arch) if crate::cross::system_of(arch)? != crate::index::SYSTEM => {
            ensure!(flags.iso, "--arch {arch}: only an ISO is made for another kind of computer (nami iso --arch {arch})");
            let system = crate::cross::system_of(arch)?;
            let (index, json, from) = crate::bundle::arch_catalog(store, system.trim_end_matches("-linux"))?;
            crate::cross::enable(store, &tools, system, (json, from))?;
            Some(index)
        }
        _ => None,
    };
    let index = other.as_ref().unwrap_or(&tools);
    let nami = nami_binary()?;
    let mut head = [0u8; 64];
    std::fs::File::open(&nami)?.read_exact(&mut head)?;
    ensure!(crate::bundle_format::elf_arch(&head) == Some(crate::cross::system().trim_end_matches("-linux")), "{} is nami for another kind of computer than {} (NAMI_USB_BINARY names the one that goes on it)", nami.display(), crate::cross::system());
    let host = os.hostname.clone().unwrap_or_else(|| "nami".into());
    let base = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut flags = flags;
    if flags.iso {
        ensure!(flags.out.is_some() && flags.to.is_none(), "nami iso: --out <file.iso>");
        flags.for_anyone |= os.users.is_empty();
        let paths: Vec<String> = ["xorriso", "squashfs-tools"].iter().map(|t| system::resolve(&tools, t)).collect::<Result<Vec<_>>>()?.concat();
        store.realise(&paths)?;
    }
    if flags.for_anyone {
        // Not this computer's language, time zone and keyboard: the first start asks.
        os.language.get_or_insert_with(|| "en_US.UTF-8".into());
        os.timezone.get_or_insert_with(|| "UTC".into());
        os.keyboard.get_or_insert_with(|| "us".into());
        ensure!(os.users.is_empty(), "{}: an image for anyone has nobody on it (its first start asks who); take out `users`", file.display());
        ensure!(!config.files.values().chain(os.files.values()).any(crate::secrets::contains), "{}: an image for anyone can't hold secrets (anyone could open them)", file.display());
        ensure!(flags.system_only.is_some() || flags.to.is_some() || flags.out.is_some(), "an image for anyone: --out <file> (or --to a USB drive)");
    }
    // The computer's secrets key: kept for its next drive and shipped as root's.
    // An image for anyone has none; each computer makes its own.
    let secrets_key = work_dir().join(format!("{host}.age.key"));
    let had = secrets_key.is_file();
    let public = if flags.for_anyone { String::new() } else { crate::secrets::make_age_key(&secrets_key, &format!("{host}'s own key, which opens its secrets"))? };
    if had && !flags.for_anyone {
        eprintln!("{host}'s secrets key: the one made last time ({public}; delete {} for a new one)", secrets_key.display());
    }
    // It must open its secrets now and when it applies the repo later.
    let mut recipients = None;
    if config.files.values().chain(os.files.values()).any(crate::secrets::contains) {
        let listed = crate::secrets::recipients_of(&file)?.is_some_and(|(_, l)| l.iter().any(|(_, k)| *k == public));
        let mut changed = Vec::new();
        if !listed {
            eprintln!("{host} has secrets in its system file: letting it open them");
            changed = crate::secrets::allow(&host, Some(&public), false, Some(&file))?;
            config = crate::config::load(&file)?;
            os = os_of(&file, &config)?;
        }
        if crate::machine::is_repo(arg) {
            let top = crate::secrets::recipients_file(&file).and_then(|r| r.parent().map(Path::to_path_buf)).unwrap_or_else(|| base.clone());
            crate::machine::share_change(root, arg, &top, &changed, &host, &public, None)?;
        } else if !changed.is_empty() {
            let names: Vec<String> = changed.iter().map(|f| f.display().to_string()).collect();
            eprintln!("commit that, and push: {}", names.join(", "));
        }
        recipients = crate::secrets::recipients_file(&file);
    }
    // Included layers go along (/nami/cache/layers) so it rebuilds without fetching.
    let mut layers: Vec<PathBuf> = crate::config::load_with_layers(&std::fs::read_to_string(&file)?, &file.display().to_string(), &base)?.1.into_iter().map(|u| u.root).collect();
    layers.sort();
    layers.dedup();
    let repo = if flags.for_anyone { None } else { repo_of(Some(arg), &file) };
    let people = if flags.for_anyone { Vec::new() } else { people(&os, Passwords::Ask, &host, "")? };
    let shipped_key = (!flags.for_anyone).then_some(secrets_key.as_path());
    let spec = spec(store, &file, &config, &os, &base, people, 1, index, secrets_key.clone(), false, &system::Had::new())?;
    let tree = crate::config::used(&file)?;
    let work = work_dir().join(&host);
    std::fs::create_dir_all(&work)?;
    stop_cleans(work.clone());
    let what = if os.desktop.is_empty() { "a text console".to_string() } else { format!("desktops {}", os.desktop.join(", ")) };
    crate::log::step(&format!("Making {host}: {what} · the first time takes a while"));
    report("build", None, &format!("making {host}: {what}"));
    let sys_dir = work.join("system-1");
    let built = system::build(store, index, &spec, &sys_dir, &system::Had::new())?;
    for l in &built.left_out {
        eprintln!("leaving out {l}");
    }
    // namiOS as anyone downloads it has all it names; someone's own is told.
    if flags.for_anyone && !built.missing.is_empty() {
        anyhow::bail!("this system names what it doesn't have:\n  {}", built.missing.join("\n  "));
    }
    for l in &built.missing {
        eprintln!("note: {l}");
    }
    // No Secure Boot: a VM started from its kernel has no firmware to check it.
    if let Some(dir) = &flags.system_only {
        image::write_vm(store, &tools, &built, &sys_dir, &image::Extras { nami: &nami, config: Some(&tree), recipients: recipients.as_deref(), secure_boot: None, secrets_key: shipped_key, layers: &layers, repo: repo.as_deref() }, dir)?;
        crate::store::remove_tree(&sys_dir)?;
        crate::log::settle();
        eprintln!("{}", crate::style::err().line(&format!("✓ The system, for a VM · {} · kernel, initrd, root.raw, cmdline; the VM shares the store", dir.display())));
        return Ok(());
    }
    let secure_boot = match &os.secure_boot {
        // shim's signed by Microsoft for x86_64 PCs; ARM computers start namiOS with Secure Boot off.
        Some(_) if crate::cross::arm() => {
            eprintln!("Secure Boot: not on ARM computers yet (turn it off in the firmware's settings to start namiOS)");
            None
        }
        Some(files) => {
            // Kept for this computer's next drive (its firmware knows it then). For anyone:
            // thrown away once the image is signed; each computer makes its own.
            let dir = if flags.for_anyone { work.join("secure-boot") } else { work_dir().join(format!("{host}.secure-boot")) };
            if flags.for_anyone {
                let _ = crate::store::remove_tree(&dir);
            } else if dir.join("key.pem").is_file() {
                eprintln!("the Secure Boot key: the one made for {host} last time (delete {} for a new one)", dir.display());
            }
            let key = secureboot::Key::make(&dir, &host, &image::tool(store, &tools, "openssl.bin", "openssl")?)?;
            let signer = secureboot::Signer { sbsign: image::tool(store, &tools, "sbsigntool", "sbsign")?, key };
            Some(secureboot::Boot::new(store, files, &work_dir().join("downloads"), signer, !flags.for_anyone)?)
        }
        None => None,
    };
    if flags.iso {
        let out = flags.out.as_deref().unwrap_or(Path::new("namios.iso"));
        let volume = iso::volume_id(if flags.for_anyone { env!("CARGO_PKG_VERSION") } else { &host });
        let extras = image::Extras { nami: &nami, config: Some(&tree), recipients: recipients.as_deref(), secure_boot: secure_boot.as_ref(), secrets_key: shipped_key, layers: &layers, repo: repo.as_deref() };
        let made = iso::write(store, &tools, &built, &sys_dir, &extras, &work.join("iso"), out, &volume);
        crate::store::remove_tree(&sys_dir)?;
        if let Some(sb) = secure_boot.as_ref().filter(|_| flags.for_anyone) {
            crate::store::remove_tree(&sb.signer.key.dir)?;
        }
        made?;
        iso::done(out)?;
        return Ok(());
    }
    let image_path = work.join("nami-os.raw");
    image::write(store, &tools, &built, &sys_dir, &image::Extras { nami: &nami, config: Some(&tree), recipients: recipients.as_deref(), secure_boot: secure_boot.as_ref(), secrets_key: shipped_key, layers: &layers, repo: repo.as_deref() }, &work, &image_path)?;
    crate::store::remove_tree(&sys_dir)?;
    if flags.for_anyone
        && let Some(sb) = &secure_boot {
            crate::store::remove_tree(&sb.signer.key.dir)?;
        }
    let size = std::fs::metadata(&image_path)?.len();
    crate::log::settle();
    eprintln!("{}", crate::style::err().line(&format!("✓ The image · {} · {}", image_path.display(), crate::tell::size(size))));
    report("image", Some(100), &image_path.display().to_string());

    if let Some(out) = &flags.out {
        copy_sparse(&image_path, out)?;
        eprintln!("{}", crate::style::err().line(&format!("✓ Copied to {}", out.display())));
        if flags.to.is_none() {
            report("done", None, &format!("the image is {}: write it to a USB drive with any tool (Rufus, balenaEtcher, dd)", out.display()));
        }
    }
    let picked = match (&flags.to, &flags.out) {
        (None, None) if crate::errors::may_ask() => pick_stick(size)?,
        _ => None,
    };
    match flags.to.as_ref().or(picked.as_ref()) {
        Some(dev) => {
            WRITING.store(true, std::sync::atomic::Ordering::SeqCst);
            let me = std::env::current_exe()?;
            if std::fs::OpenOptions::new().write(true).open(dev).is_ok() {
                write_stick(&image_path, dev, flags.yes)?;
            } else {
                confirm(dev, size, flags.yes)?;
                // sudo in a terminal; pkexec asks in a window (nami-gui).
                let tty = crate::errors::may_ask();
                if crate::errors::noninteractive() {
                    return Err(crate::errors::coded_hint(crate::errors::Code::NeedsAdmin, "writing a disk takes root, and NAMI_NONINTERACTIVE is set: nothing may ask for a password", "Run it as root: sudo nami usb ... --yes"));
                }
                let (asker, how) = if tty { ("sudo", "sudo asks for your password") } else { ("pkexec", "pkexec asks for your password") };
                eprintln!("writing a disk takes root: {how}");
                let mut cmd = std::process::Command::new(asker);
                cmd.arg(&me).args(["usb-write", "--yes"]);
                if JSON.load(std::sync::atomic::Ordering::Relaxed) {
                    cmd.arg("--json");
                }
                let status = cmd.arg(&image_path).arg(dev).status()?;
                ensure!(status.success(), "writing {} failed", dev.display());
            }
        }
        None if flags.out.is_none() => {
            eprintln!("{}", crate::style::err().line(&format!("hint: put it on a USB drive with `nami usb {arg} --to /dev/sdX` (`lsblk` lists the disks)")));
            return Ok(());
        }
        None => {}
    }
    let _ = std::fs::remove_file(&image_path);
    Ok(())
}

pub fn write_secrets(system: &Path) -> Result<()> {
    ensure!(crate::profile::is_root(), "nami os-secrets runs as root, as the computer starts");
    system::write_secrets(&PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())), system)
}

pub fn sync_people(system: &Path) -> Result<()> {
    ensure!(crate::profile::is_root(), "nami os-users runs as root, as a system is activated");
    people::sync(&PathBuf::from(std::env::var_os("NAMI_ROOT").unwrap_or_else(|| "/".into())), system)
}

/// Older systems kept the flat file world-readable (in etc/); root and admins only now.
pub fn keep_flat_private(root: &Path) -> Result<()> {
    let os_dir = system::os_dir(root);
    let Ok(entries) = std::fs::read_dir(&os_dir) else { return Ok(()) };
    for e in entries.flatten() {
        if !e.file_name().to_string_lossy().starts_with("system-") {
            continue;
        }
        for rel in system::FLAT_FILES {
            let f = e.path().join(rel);
            if std::fs::symlink_metadata(&f).is_ok_and(|m| m.is_file()) {
                crate::profile::for_admins(&f)?;
            }
        }
    }
    Ok(())
}

/// Present while `timezone: auto`: namios-timezone.service looks for the zone.
pub const AUTOMATIC_TIMEZONE: &str = "/var/lib/namios/automatic-timezone";

fn timezone_in(text: &str) -> Option<String> {
    crate::lang::read::<serde_yaml::Value>(text).ok()?.get("timezone")?.as_str().map(str::to_string)
}

/// The time zone changed in system.nami: set the clock now, since nothing else does
/// after the first start. `auto` hands it to namios-timezone.service.
pub fn follow_timezone(before: &str, after: &str) {
    let (was, now) = (timezone_in(before), timezone_in(after));
    if was == now || !crate::nami_os::here() {
        return;
    }
    let Some(now) = now else { return };
    let quietly = |program: &str, args: &[&str]| std::process::Command::new(program).args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    if now == "auto" {
        let _ = std::fs::create_dir_all(Path::new(AUTOMATIC_TIMEZONE).parent().unwrap_or(Path::new("/")));
        let _ = std::fs::write(AUTOMATIC_TIMEZONE, "");
        quietly("systemctl", &["start", "--no-block", "namios-timezone.service"]);
        return;
    }
    let _ = std::fs::remove_file(AUTOMATIC_TIMEZONE);
    if !timezone_ok(&now) || !Path::new("/etc/zoneinfo").join(&now).is_file() {
        eprintln!("{}", crate::style::err().line(&format!("warning: the time zone {now:?} isn't one this computer knows: the clock stays as it is")));
        return;
    }
    // timedated tells the programs that ask; else the link.
    if !quietly("timedatectl", &["set-timezone", &now]) {
        let link = Path::new("/etc/localtime.nami-new");
        let _ = std::fs::remove_file(link);
        if std::os::unix::fs::symlink(Path::new("/etc/zoneinfo").join(&now), link).is_ok() {
            let _ = std::fs::rename(link, "/etc/localtime");
        }
    }
}


/// The root args the running system's boot entry has (`tray.root=`, `tray.luks=`),
/// for new entries. Old drives named theirs by label.
fn booted_disk() -> String {
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let args: Vec<&str> = cmdline.split_whitespace().filter(|a| a.starts_with("tray.root=") || a.starts_with("tray.luks=")).collect();
    if args.iter().any(|a| a.starts_with("tray.root=")) { args.join(" ") } else { "tray.root=LABEL=root".to_string() }
}

/// Systems kept to go back to from the boot menu.
const KEEP: usize = 4;

/// Unpacked sizes: what only `new` needs, what only `old` uses.
pub fn closure_sizes(store: &Store, old: &[String], new: &[String]) -> (u64, u64) {
    let (Ok(a), Ok(b)) = (store.closure(old), store.closure(new)) else { return (0, 0) };
    let size = |set: std::collections::btree_set::Difference<'_, String>| set.filter_map(|p| store.path_info(p).ok()).map(|i| i.nar_size).sum::<u64>();
    (size(b.difference(&a)), size(a.difference(&b)))
}

/// Each system with when it was made (0: unknown, an image's from 1970).
pub fn system_steps(root: &Path) -> Vec<(u64, u64)> {
    let os_dir = system::os_dir(root);
    system::generations(root)
        .into_iter()
        .map(|g| {
            let made = std::fs::metadata(os_dir.join(format!("system-{g}"))).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            (g, if made < 86400 * 365 { 0 } else { made })
        })
        .collect()
}

/// Never removed: running, booted, newest (the menu has no default, the newest starts)
/// and the one before running (the menu's way back).
pub fn systems_that_stay(root: &Path) -> Vec<u64> {
    let gen_of = |l: &str| std::fs::read_link(root.join(l)).ok().and_then(|p| image::generation_of(&p.to_string_lossy()).ok());
    let all = system::generations(root);
    let running = gen_of("run/current-system");
    let mut stay: Vec<u64> = [running, gen_of("run/booted-system"), all.last().copied()].into_iter().flatten().collect();
    if let Some(r) = running {
        stay.extend(all.iter().filter(|g| **g < r).max());
    }
    stay.sort_unstable();
    stay.dedup();
    stay
}

/// Folder, boot files and entries of system `g`; never one in `systems_that_stay`.
pub fn remove_system(root: &Path, g: u64) -> Result<()> {
    ensure!(!systems_that_stay(root).contains(&g), "change {g} is in use, or what starts next");
    let esp = root.join("boot");
    // Entry first: the menu never offers a version whose files are going.
    image::remove_entries(&esp, g);
    // `tray/`: where an older nami put them.
    for dir in [image::BOOT_DIR, image::OLD_BOOT_DIR] {
        let _ = crate::store::remove_tree(&esp.join(format!("{dir}/{g}")));
    }
    crate::store::remove_tree(&system::os_dir(root).join(format!("system-{g}")))
}

/// Kernels and initrds of systems already gone, so the boot partition doesn't fill up.
pub fn remove_stray_boot_files(root: &Path) {
    let esp = root.join("boot");
    let systems = system::generations(root);
    let entries: Vec<String> = std::fs::read_dir(esp.join("loader/entries")).into_iter().flatten().flatten().filter_map(|e| std::fs::read_to_string(e.path()).ok()).collect();
    for dir in [image::BOOT_DIR, image::OLD_BOOT_DIR] {
        for e in std::fs::read_dir(esp.join(dir)).into_iter().flatten().flatten() {
            let Some(g) = e.file_name().to_str().and_then(|n| n.parse::<u64>().ok()) else { continue };
            let named = entries.iter().any(|t| t.contains(&format!("/{dir}/{g}/")));
            if !systems.contains(&g) && !named {
                let _ = crate::store::remove_tree(&e.path());
            }
        }
    }
}

pub fn pick_systems(root: &Path, policy: &crate::profile::Prune) -> Vec<u64> {
    crate::profile::pick_by(&system_steps(root), &systems_that_stay(root), policy, crate::cleanup::now())
}

/// `cleanup:` in system.nami, applied: the systems that went.
pub fn clean_up_systems(root: &Path, policy: &crate::cleanup::Policy, now: u64, low: bool) -> Vec<u64> {
    let gone: Vec<u64> = crate::cleanup::pick(&system_steps(root), &systems_that_stay(root), policy, now, low)
        .into_iter()
        .filter(|g| match remove_system(root, *g) {
            Ok(()) => true,
            Err(e) => {
                crate::say!("warning: change {g} stays: {e:#}");
                false
            }
        })
        .collect();
    remove_stray_boot_files(root);
    gone
}

/// Two: a start cut short (power off at the disk password) gets another; one that
/// doesn't reach a login screen is given up at once (nami login-check zeroes it).
pub const UPDATE_TRIES: u32 = 2;

#[derive(Clone, Copy, PartialEq)]
pub enum When {
    Now,
    /// At the next start, and only if it differs from the newest already made.
    NextStart,
}

/// In a system: the system file's text it was made from (root's alone: it may hold secrets).
pub const MADE_FROM: &str = "made-from.nami";

/// The running computer onto `dir`: its files and links, its changed services started again, what's
/// new started. Whether it went well, and what it said of each service and file.
fn go_to(root: &Path, current: Option<&Path>, dir: &Path) -> Result<(bool, Vec<String>)> {
    let mut out = Vec::new();
    // Files with `reload:`/`restart:` (old system's too), to tell what the switch changes.
    let watched = system::watch(root, &[current, Some(dir)].into_iter().flatten().collect::<Vec<_>>());
    let changed = current.map(|c| system::changed_units(root, c, dir)).unwrap_or_default();
    let status = std::process::Command::new(dir.join("activate")).status()?;
    let _ = crate::services::systemctl().arg("daemon-reload").status();
    // Old tray-* units the new system has under nami's name: stopped. Not the daemon,
    // which may be running this switch; it goes at the next start.
    for u in current.map(|c| system::renamed_units(c, dir)).unwrap_or_default() {
        let _ = crate::services::systemctl().args(["stop", "--no-block", &u]).status();
        let _ = crate::services::systemctl().args(["reset-failed", &u]).stderr(std::process::Stdio::null()).status();
    }
    out.extend(system::run_changed(root, &watched));
    for u in &changed {
        out.extend(crate::etc::run_on_change(u, &crate::etc::OnChange { reload: Vec::new(), restart: vec![u.clone()] }));
        // A timer enabled again (`updates: auto` after `manual`) starts now;
        // masked, it's "failed", which try-restart skips.
        let enabled = || crate::services::systemctl().args(["is-enabled", u]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "enabled");
        if u.ends_with(".timer") && enabled() {
            let _ = crate::services::systemctl().args(["reset-failed", u]).stderr(std::process::Stdio::null()).status();
            let _ = crate::services::systemctl().args(["start", "--no-block", u]).status();
        }
    }
    let _ = crate::services::systemctl().args(["start", "--no-block", "default.target"]).status();
    system::start_new_per_person(&current.map(|c| system::new_per_person(c, dir)).unwrap_or_default());
    Ok((status.success(), out))
}

/// How a computer is doing, to tell whether a switch broke something: its services that have failed,
/// and whether it has a way out to the network.
struct Health {
    failed: BTreeSet<String>,
    network: bool,
}

impl Health {
    fn now() -> Health {
        let out = crate::services::systemctl().args(["list-units", "--state=failed", "--plain", "--no-legend", "--no-pager"]).output();
        let failed = out.map(|o| Health::units(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default();
        Health { failed, network: crate::after_apply::has_default_route() }
    }

    fn units(list: &str) -> BTreeSet<String> {
        list.lines().filter_map(|l| l.split_whitespace().next()).map(String::from).collect()
    }

    /// What's wrong in `now` that wasn't before: a service that had failed already isn't the update's.
    fn worse(&self, now: &Health) -> Option<String> {
        let new: Vec<&str> = now.failed.difference(&self.failed).map(String::as_str).collect();
        match (new.is_empty(), self.network && !now.network) {
            (false, _) => Some(format!("{} failed", new.join(", "))),
            (_, true) => Some("the network went".to_string()),
            _ => None,
        }
    }

    /// Watched for `long`: a failed service ends it at once, a network has until then to be back.
    fn worse_after(&self, long: std::time::Duration) -> Option<String> {
        let end = std::time::Instant::now() + long;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let now = Health::now();
            let wrong = self.worse(&now);
            if wrong.is_none() && std::time::Instant::now() < end {
                continue;
            }
            if now.failed.is_subset(&self.failed) && std::time::Instant::now() < end {
                continue;
            }
            return wrong;
        }
    }
}

/// Whether niri isn't the same program in the two systems (one that has none is no reason to
/// wait). Its store path says nothing, nor do all its bytes: both change with the libraries beside
/// it, whose places are patched in as it's installed. Its code doesn't.
fn waits_for_restart(current: &Path, new: &Path) -> bool {
    let niri = |system: &Path| std::fs::canonicalize(system.join("sw/bin/niri")).ok();
    let (Some(a), Some(b)) = (niri(current), niri(new)) else { return false };
    if a == b {
        return false;
    }
    let (Ok(a), Ok(b)) = (std::fs::read(&a), std::fs::read(&b)) else { return true };
    match (code_of(&a), code_of(&b)) {
        (Some(a), Some(b)) => a != b,
        _ => a != b,
    }
}

/// A 64-bit little-endian ELF program's code and its constants (`.text`, `.rodata`); None for
/// anything else.
fn code_of(b: &[u8]) -> Option<[&[u8]; 2]> {
    let int = |at: usize, len: usize| -> Option<usize> { usize::try_from(b.get(at..at.checked_add(len)?)?.iter().rev().fold(0u64, |n, x| n << 8 | u64::from(*x))).ok() };
    if b.get(..6)? != b"\x7fELF\x02\x01" {
        return None;
    }
    let (table, size, count, names) = (int(0x28, 8)?, int(0x3a, 2)?, int(0x3c, 2)?, int(0x3e, 2)?);
    let header = |i: usize| table.checked_add(i.checked_mul(size)?);
    let content = |i: usize| -> Option<&[u8]> {
        let (from, len) = (int(header(i)? + 0x18, 8)?, int(header(i)? + 0x20, 8)?);
        b.get(from..from.checked_add(len)?)
    };
    let names = content(names)?;
    let section = |name: &[u8]| (0..count).find(|&i| header(i).and_then(|h| int(h, 4)).and_then(|at| names.get(at..)).is_some_and(|n| n.starts_with(name) && n.get(name.len()) == Some(&0))).and_then(content);
    Some([section(b".text")?, section(b".rodata")?])
}

/// `nami os-go-live`: the daily update, in the boot menu already, on the running computer too, with
/// no restart. Apps that are open go on as they are, and are the new ones as they're next opened. A
/// new kernel waits for the restart (its modules stay the running one's: /run/booted-system). An
/// update with a new niri waits for it whole: the niri that runs reads the system's niri.kdl as it
/// changes, and may not know what a newer one is told there. If the switch goes wrong, the system
/// before it is put back.
pub(crate) fn go_live(root: &Path) -> Result<()> {
    let here = |l: &str| std::fs::read_link(root.join(l)).ok().map(|p| root.join(p.to_string_lossy().trim_start_matches('/')));
    let current = here("run/current-system").ok_or_else(|| anyhow!("no system is running here"))?;
    let entries: Vec<u64> = system::boot_menu::entries(&root.join("boot")).iter().map(|e| e.generation).collect();
    let Some(newest) = newest_made(&system::generations(root), &entries, root.join("boot/loader").is_dir()) else { return Ok(()) };
    let now = image::generation_of(&current.to_string_lossy()).ok();
    if now.is_some_and(|n| n >= newest) {
        println!("the newest system is in use");
        return Ok(());
    }
    let dir = system::os_dir(root).join(format!("system-{newest}"));
    if waits_for_restart(&current, &dir) {
        println!("namiOS change {newest} has a new niri: it's used from the next start");
        return Ok(());
    }
    let before = Health::now();
    let went = go_to(root, Some(&current), &dir).and_then(|(ok, lines)| {
        ensure!(ok, "its files couldn't all be put in place");
        // (What it broke may take a moment to say so, and a network a moment to be back.)
        match before.worse_after(std::time::Duration::from_secs(20)) {
            Some(what) => bail!("{what}"),
            None => Ok(lines),
        }
    });
    let lines = match went {
        Ok(lines) => lines,
        Err(e) => {
            let back = go_to(root, Some(&dir), &current).is_ok_and(|(ok, _)| ok);
            let now = if back { "the computer is back on the system before it" } else { "going back went wrong too: restart the computer" };
            bail!("the update wasn't kept: {e:#}. {}, and nami tries the update again at the next start", now);
        }
    };
    for l in lines {
        println!("{l}");
    }
    let kernel = std::fs::read_link(root.join("run/booted-system/kernel")).ok() != std::fs::read_link(dir.join("kernel")).ok();
    println!("{}", crate::style::out().line(&format!("✓ namiOS change {newest} is in use{}", if kernel { " · its new kernel after a restart" } else { "" })));
    Ok(())
}

/// The system file has edits not applied yet: the newest system was made from other text.
/// Those are an admin's, so the daily update waits. Unknown (an older system): false.
pub(crate) fn not_applied(root: &Path, file: &Path) -> bool {
    let entries: Vec<u64> = system::boot_menu::entries(&root.join("boot")).iter().map(|e| e.generation).collect();
    let Some(g) = newest_made(&system::generations(root), &entries, root.join("boot/loader").is_dir()) else { return false };
    match (std::fs::read(system::os_dir(root).join(format!("system-{g}")).join(MADE_FROM)), std::fs::read(file)) {
        (Ok(made), Ok(now)) => !same_setup(&made, &now),
        _ => false,
    }
}

/// `file`'s text corrected by nami, from `before` to `after`: [`not_applied`] goes on by the new one.
pub(crate) fn made_from_corrected(root: &Path, before: &str, after: &str) {
    for g in system::generations(root) {
        let made = system::os_dir(root).join(format!("system-{g}")).join(MADE_FROM);
        if std::fs::read_to_string(&made).is_ok_and(|t| t == before) {
            let _ = std::fs::write(&made, after);
        }
    }
}

/// Same settings, whatever the comments and spacing.
fn same_setup(a: &[u8], b: &[u8]) -> bool {
    let parse = |t: &[u8]| serde_yaml::from_slice::<serde_yaml::Value>(t).ok();
    a == b || matches!((parse(a), parse(b)), (Some(x), Some(y)) if x == y)
}

/// The newest system an update can wait on: with a boot menu, the newest that has an entry.
fn newest_made(gens: &[u64], entries: &[u64], has_menu: bool) -> Option<u64> {
    gens.iter().rev().copied().find(|g| !has_menu || entries.contains(g))
}

/// An update nobody watches never drops a package because the network blinked: it keeps
/// this system and tries again next time. (One gone from the catalog is still left out.)
fn whole_update(when: When, missed: &[String]) -> Result<()> {
    if when == When::NextStart && !missed.is_empty() {
        bail!("the update couldn't reach a binary cache for {}, so this system stays as it is until the next try", missed.join(", "));
    }
    Ok(())
}

/// The newest couldn't start (out of tries) and an older one runs: that one.
pub(crate) fn didnt_start(esp: &Path, newest: u64, running: Option<u64>) -> Option<u64> {
    let running = running.filter(|r| *r < newest)?;
    system::boot_menu::entries(esp).iter().any(|e| e.generation == newest && e.failed()).then_some(running)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    matches!((std::fs::metadata(a), std::fs::metadata(b)), (Ok(x), Ok(y)) if x.is_dir() && x.dev() == y.dev() && x.ino() == y.ino())
}

/// `nami apply` of the system file on namiOS: build the new system beside the running one,
/// switch to it and make it what boots. Root.
pub fn switch(store: &Store, file: &Path, config: &Config, dry_run: bool, when: When) -> Result<()> {
    let os = os_of(file, config)?;
    let index = Index::load(store)?;
    let root = store.root();
    let gens = system::generations(root);
    let next = gens.last().copied().unwrap_or(0) + 1;
    let host = os.hostname.clone().unwrap_or_else(|| "nami".into());
    let passwd = std::fs::read_to_string(root.join("etc/passwd")).unwrap_or_default();
    let people = people(&os, Passwords::Keep, &host, &passwd)?;
    let base = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    crate::log::status(if when == When::NextStart { "Building the update" } else { "Building the new system" });
    // Boot entries name systems under /nami (system::OS_DIR).
    if !same_dir(&root.join(crate::migrate::TOP), &crate::migrate::var_dir(root)) {
        let _ = crate::migrate::to_top(root);
        ensure!(
            same_dir(&root.join(crate::migrate::TOP), &crate::migrate::var_dir(root)),
            "nami's folder isn't at {} (nor a link to it there), which namiOS's systems are named by; nothing was changed",
            root.join(crate::migrate::TOP).display()
        );
    }
    let os_dir = system::os_dir(root);
    let current = std::fs::read_link(root.join("run/current-system")).ok().map(|p| root.join(p.to_string_lossy().trim_start_matches('/')));
    // An update compares with the newest made: it may already wait for the next start. Only
    // one that got its boot entry: a version cut short before would make it "up to date" forever.
    let entries: Vec<u64> = system::boot_menu::entries(&root.join("boot")).iter().map(|e| e.generation).collect();
    let newest = newest_made(&gens, &entries, root.join("boot/loader").is_dir()).map(|g| os_dir.join(format!("system-{g}")));
    let against = if when == When::NextStart { newest.or(current.clone()) } else { current.clone() };
    let was = against.as_deref().map(system::had).unwrap_or_default();
    let spec = spec(store, file, config, &os, &base, people.clone(), next, &index, crate::secrets::computer_key_at(root), when == When::NextStart, &was)?;
    let tmp = os_dir.join(format!(".system-{next}"));
    let built = system::build(store, &index, &spec, &tmp, &was)?;
    if let Err(e) = whole_update(when, &built.missed) {
        let _ = crate::store::remove_tree(&tmp);
        return Err(e);
    }
    for l in &built.left_out {
        crate::say!("leaving out {l}");
    }
    for l in &built.stays {
        crate::say!("{l}");
    }
    for l in &built.missing {
        crate::say!("note: {l}");
    }
    // The file as it was made from: the daily update leaves an admin's later edits alone.
    if let Ok(text) = std::fs::read(file) {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(tmp.join(MADE_FROM)).and_then(|mut f| f.write_all(&text))?;
    }
    let old: BTreeSet<String> = against.as_deref().map(system::roots_of).unwrap_or_default().into_iter().collect();
    let new: BTreeSet<String> = built.roots.iter().cloned().collect();
    let name = |p: &String| crate::store::base_name(p).get(33..).unwrap_or("").to_string();
    let added: Vec<String> = new.difference(&old).map(name).collect();
    let removed: Vec<String> = old.difference(&new).map(name).collect();
    // Same programs can still be a new system (a file, a setting); a flat file
    // from before it was private also counts as changed.
    let flat = |system: &Path| std::fs::read(system.join(system::FLAT_FILE)).map(|t| (true, t)).or_else(|_| std::fs::read(system.join(system::TRAY_FLAT_FILE)).map(|t| (true, t))).or_else(|_| std::fs::read(system.join(system::OLD_FLAT_FILE)).map(|t| (false, t))).ok();
    let same_files = against.as_deref().is_some_and(|a| flat(a) == flat(&tmp));
    let paint = crate::style::out();
    if when == When::NextStart && added.is_empty() && removed.is_empty() && same_files && !dry_run {
        crate::store::remove_tree(&tmp)?;
        crate::log::settle();
        // The newest is never retried by itself; the next real change gets its own try.
        let running = current.as_deref().and_then(|c| image::generation_of(&c.to_string_lossy()).ok());
        match didnt_start(&root.join("boot"), next - 1, running) {
            Some(r) => println!("{}", paint.line(&format!("✓ Nothing new since version {}, which couldn't start · this computer uses version {r} until an update changes something", next - 1))),
            None => println!("{}", paint.line(&format!("✓ namiOS is up to date · change {}", next - 1))),
        }
        return Ok(());
    }
    let (file_apps, mut settings) = match against.as_deref().map(system::read_flat) {
        Some(Ok(before)) => file_lines(&before, &system::read_flat(&tmp).unwrap_or_default()),
        _ => (Vec::new(), Vec::new()),
    };
    // Plus apps the file added that a set had already.
    let apps = with_file_apps(crate::tell::paired(&added, &removed), file_apps);
    if settings.is_empty() && apps.is_empty() && !same_files {
        settings.push("~ the system's own files".to_string());
    }
    // (`nami install` asked.)
    let sets_up = if crate::tell::has_intent() || when == When::NextStart {
        Vec::new()
    } else {
        let names: Vec<String> = apps.iter().filter_map(|l| l.strip_prefix("+ ")?.split_whitespace().next().map(String::from)).collect();
        crate::effects::set_up(&std::fs::read_to_string(file).unwrap_or_default(), &names)
    };
    // (Which package does what of the desktop, when that's what changed.)
    let as_before = os.roles.iter().all(|(session, r)| std::fs::read_to_string(root.join(system::roles_file(session))).is_ok_and(|now| now == system::roles_text(r)));
    let desktop = if as_before { Vec::new() } else { os.replaced() };
    let changes = crate::tell::grouped(&[("Apps", apps), ("Settings", settings), (crate::plan::DESKTOP, desktop), (crate::plan::SETS_UP, sets_up)]);
    let file_name = file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned());
    if dry_run {
        crate::store::remove_tree(&tmp)?;
        if crate::errors::json() {
            println!("{}", serde_json::json!({ "dry_run": true, "changes": !(added.is_empty() && removed.is_empty() && same_files), "system": next, "packages": { "add": added, "remove": removed, "change": [] }, "services": [], "files": [] }));
            return Ok(());
        }
        crate::log::settle();
        if changes.is_empty() {
            println!("{}", paint.line(&format!("✓ Nothing to change · {file_name} is in effect")));
            return Ok(());
        }
        for l in &changes {
            println!("{}", paint.line(l));
        }
        let n = changes.iter().filter(|l| l.starts_with("  ")).count();
        println!("{}", paint.line(&format!("Dry run · {} · nothing was changed yet · sudo nami apply", crate::tell::count(n, "change", "changes"))));
        return Ok(());
    }
    let dir = os_dir.join(format!("system-{next}"));
    std::fs::rename(&tmp, &dir)?;

    // Boot files first: if switching fails, a restart still gets the new system.
    let esp = root.join("boot");
    // A VM its host starts (tray.store=, tests/vm-quick.sh) has no boot partition.
    let host_started = !esp.join("loader").is_dir() && std::fs::read_to_string(root.join("proc/cmdline")).is_ok_and(|c| c.split_whitespace().any(|a| a.starts_with("tray.store=")));
    if host_started {
        crate::say!("note: no boot partition (this VM's host starts it): change {next} is for now");
    } else {
        crate::log::status(if when == When::NextStart { "Adding it to the boot menu" } else { "Adding the new system to the boot menu" });
        ensure!(esp.join("loader").is_dir(), "{} isn't the boot partition (is it mounted?)", esp.display());
        // From an image for anyone: its own key the first time (the image's was thrown away).
        let sbsign = dir.join("sw/bin/sbsign");
        let kernels: Vec<(PathBuf, PathBuf)> = system::generations(root)
            .into_iter()
            .filter_map(|g| Some((image::kernel_on(&esp, g), store.phys(&std::fs::read_link(os_dir.join(format!("system-{g}/kernel"))).ok()?.to_string_lossy()))))
            .collect();
        let systemd_boot = store.phys(&std::fs::read_link(dir.join("systemd"))?.to_string_lossy()).join(crate::cross::systemd_boot());
        if sbsign.exists() && secureboot::own_key(root, &[esp.clone(), root.join("efi")], &systemd_boot, &kernels, &host, &dir.join("sw/bin/openssl"), &sbsign)?.is_some() {
            crate::say!("note: this computer has a Secure Boot key of its own now: at the next start, the firmware asks to learn it (Enroll key from disk, then nami-key.cer)");
        }
        let signer = match secureboot::Key::of(root) {
            Some(key) => {
                ensure!(sbsign.exists(), "this computer starts with Secure Boot, and system {next} has no sbsign to sign its kernel with (keep sbsigntool)");
                Some(secureboot::Signer { sbsign, key })
            }
            None => None,
        };
        // Counted tries: a start that doesn't reach a login screen (nami login-check) falls back.
        image::boot_files(&esp, next, &store.phys(&built.kernel), &dir.join("initrd"), &built.path, &booted_disk(), &built.kernel_options, Some(UPDATE_TRIES), signer.as_ref())?;
        // Menu settings are on the ESP: /efi when Windows has its own, else /boot.
        let menu = if root.join("efi/loader").is_dir() { root.join("efi") } else { esp.clone() };
        image::write_menu(&menu)?;
    }

    add_people(root, &people)?;
    let mut services = Vec::new();
    let mut files = Vec::new();
    let mut problems = Vec::new();
    let mut said = |lines: Vec<String>| {
        for l in lines {
            match l.split_once(" changed: ") {
                Some((what, _)) if what.starts_with('/') => files.push(format!("~ {what}")),
                Some((what, _)) => services.push(format!("~ {what}")),
                None => problems.push(l),
            }
        }
    };
    let status = if when == When::Now {
        crate::log::status("Switching to it");
        let (ok, lines) = go_to(root, current.as_deref(), &dir)?;
        said(lines);
        ok
    } else {
        true
    };

    let gen_of = |l: &str| std::fs::read_link(root.join(l)).ok().and_then(|p| image::generation_of(&p.to_string_lossy()).ok());
    let stay = systems_that_stay(root);
    let mut all = system::generations(root);
    while all.len() > KEEP {
        let g = all.remove(0);
        if stay.contains(&g) || g == next {
            continue;
        }
        let _ = remove_system(root, g);
    }
    // Kernels of systems removed before under a wrong folder name.
    remove_stray_boot_files(root);
    if !host_started {
        if let Err(e) = system::boot_menu::relabel(root, &esp) {
            crate::say!("warning: the boot menu's titles weren't changed: {e:#}");
        }
    }
    crate::log::settle();
    for l in &problems {
        crate::say!("warning: {l}");
    }
    let before = gen_of("run/current-system").filter(|g| *g != next).or(gens.last().copied());
    let back = match before {
        Some(b) => format!("  To go back, start change {b} from the boot menu (hold Space as the computer starts)"),
        None => String::new(),
    };
    let mut lines = changes.clone();
    lines.extend(crate::tell::grouped(&[("Services", services), ("Files", files)]));
    // `nami install`'s own apps are said by its last line.
    let named = crate::tell::named();
    let theirs = |l: &String| l.strip_prefix("  + ").or(l.strip_prefix("  − ")).is_some_and(|rest| named.iter().any(|n| crate::tell::same(&rest.replacen(' ', "-", 1), n)));
    lines.retain(|l| !theirs(l));
    if lines.len() == 1 && lines[0] == "Apps" {
        lines.clear();
    }
    for l in &lines {
        println!("{}", paint.line(l));
    }
    if when == When::NextStart {
        println!("{}", paint.line(&format!("✓ namiOS change {next} is ready · restart to finish")));
        if !back.is_empty() {
            println!("{}", paint.line(&back));
        }
        return Ok(());
    }
    ensure!(status, "switching to the new system went wrong (above); it's still what starts next, and the one before is in the boot menu (hold Space as the computer starts)");
    let kernel = added.iter().chain(&removed).any(|p| p.starts_with("linux-"));
    if crate::tell::has_intent() {
        let (size_added, size_removed) = closure_sizes(store, &old.iter().cloned().collect::<Vec<_>>(), &built.roots);
        crate::tell::set_outcome(crate::tell::Outcome { generation: Some(next), added: added.clone(), removed: removed.clone(), size_added, size_removed, ..Default::default() });
        let mut said = crate::tell::finish("system.nami", true);
        if let Some(first) = said.first_mut() {
            *first += &format!(" · change {next}");
            if kernel {
                *first += " · restart to use the new kernel";
            }
        }
        for l in said {
            println!("{}", paint.line(&l));
        }
        return Ok(());
    }
    let done = match (kernel, changes.is_empty()) {
        (true, _) => format!("✓ Applied system.nami · change {next} · restart to use the new kernel"),
        (false, _) => format!("✓ Applied system.nami · change {next}"),
    };
    println!("{}", paint.line(&done));
    println!("{}", paint.line("  Undo with sudo nami undo"));
    Ok(())
}

/// Apps and settings changed between two flat files, as `nami diff` says them.
fn file_lines(before: &str, after: &str) -> (Vec<(String, String)>, Vec<String>) {
    use crate::file_diff::{row_words, Mark};
    let Ok(sections) = crate::file_diff::changes(before, after) else { return (Vec::new(), Vec::new()) };
    let mark = |m: Mark| match m {
        Mark::Added => "+",
        Mark::Removed => "−",
        Mark::Changed => "~",
    };
    let mut apps = Vec::new();
    let mut lines = Vec::new();
    for s in &sections {
        for r in &s.rows {
            if s.key.first().map(String::as_str) == Some("packages") {
                if let Some(name) = r.path.get(1) {
                    apps.push((name.clone(), format!("{} {}", mark(r.mark), row_words(&s.key, r))));
                }
                continue;
            }
            // A file's text or a long value: its name only.
            let long = |v: &Option<String>| v.as_deref().is_some_and(|v| v.contains('\n') || v.chars().count() > 48);
            let mut row = r.clone();
            if long(&r.from) || long(&r.to) {
                (row.from, row.to) = (None, None);
            }
            let words = row_words(&s.key, &row);
            lines.push(if s.key.is_empty() { format!("{} {words}", mark(r.mark)) } else { format!("{} {} › {words}", mark(r.mark), s.title) });
        }
    }
    const MOST: usize = 12;
    if lines.len() > MOST {
        let more = lines.len() - (MOST - 1);
        lines.truncate(MOST - 1);
        lines.push(format!("~ and {more} more (nami diff)"));
    }
    (apps, lines)
}

/// Adds the file's app lines not already among `apps`.
fn with_file_apps(mut apps: Vec<String>, file_apps: Vec<(String, String)>) -> Vec<String> {
    for (name, line) in file_apps {
        if !apps.iter().any(|l| l.split(' ').nth(1) == Some(name.as_str())) {
            apps.push(line);
        }
    }
    apps
}

#[cfg(test)]
mod switch_tests {
    #[test]
    fn an_app_said_once() {
        let apps = super::with_file_apps(vec!["− tree 2.3.2".into()], vec![("tree".into(), "− tree".into()), ("jq".into(), "+ jq".into())]);
        assert_eq!(apps, vec!["− tree 2.3.2", "+ jq"]);
    }

    #[test]
    fn settings_in_words() {
        let before = "timezone: Europe/Berlin\nnamios:\n  dock:\n    on: true\nfiles:\n  /etc/x.conf: |\n    a\n    b\npackages:\n  - htop\n";
        let after = "timezone: Europe/Copenhagen\nnamios:\n  dock:\n    on: false\nfiles:\n  /etc/x.conf: |\n    a\n    c\npackages:\n  - git\n";
        let (apps, settings) = super::file_lines(before, after);
        assert_eq!(settings, vec!["~ Time zone: Europe/Berlin → Europe/Copenhagen", "~ Dock › On: on → off", "~ Files › /etc/x.conf"]);
        assert_eq!(apps, vec![("git".to_string(), "+ git".to_string()), ("htop".to_string(), "− htop".to_string())]);
    }
}

/// People added to os.users since: into passwd and shadow, locked until `sudo passwd`.
/// Their groups come from sysusers at start.
fn add_people(root: &Path, people: &[system::Person]) -> Result<()> {
    let etc = root.join("etc");
    let passwd = std::fs::read_to_string(etc.join("passwd"))?;
    let known: BTreeSet<&str> = passwd.lines().filter_map(|l| l.split(':').next()).collect();
    let new: Vec<&system::Person> = people.iter().filter(|p| !known.contains(p.login.as_str())).collect();
    if new.is_empty() {
        return Ok(());
    }
    let mut passwd = passwd.clone();
    let mut shadow = std::fs::read_to_string(etc.join("shadow"))?;
    for p in &new {
        passwd += &format!("{}:x:{}:100:{}:/home/{}:/run/current-system/sw/bin/bash\n", p.login, p.uid, p.name.replace([':', '\n'], " "), p.login);
        shadow += &format!("{}:{}:1::::::\n", p.login, p.password);
    }
    crate::store::write_atomic_mode(&etc.join("passwd"), passwd.as_bytes(), 0o644)?;
    crate::store::write_atomic_mode(&etc.join("shadow"), shadow.as_bytes(), 0o600)?;
    for p in &new {
        crate::say!("✓ Added {} · they log in once an administrator gives them a password · sudo passwd {}", p.login, p.login);
    }
    Ok(())
}

/// Ctrl-C or nami-gui's Cancel (SIGTERM) while making a drive: the work folder goes.
/// The handler only notes it; a thread does the rest.
static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WRITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_stop(_: libc::c_int) {
    STOPPED.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn stop_cleans(work: PathBuf) {
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(sig, on_stop as *const () as libc::sighandler_t) };
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if STOPPED.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = std::fs::remove_dir_all(&work);
            if WRITING.load(std::sync::atomic::Ordering::SeqCst) {
                eprintln!("{}", crate::style::err().line("✗ Stopped while writing · the USB drive is half-written: make it again before starting a computer from it"));
            } else {
                eprintln!("{}", crate::style::err().line("✗ Stopped · nothing was written"));
            }
            std::process::exit(130);
        }
    });
}

pub(crate) use crate::secrets::computer_key_dir as work_dir;

fn host_timezone() -> String {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str().and_then(|s| s.split_once("zoneinfo/").map(|(_, z)| z.to_string())))
        .or_else(|| std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_string()))
        .filter(|z| !z.is_empty())
        .unwrap_or_else(|| "UTC".into())
}

/// Hunspell dictionaries for a language, closest first (`da_DK`, `da-dk`, `da_ANY`, `da-any`).
fn dictionaries(language: &str) -> Vec<String> {
    let locale = language.split(['.', '@']).next().unwrap_or_default();
    let ll = locale.split('_').next().unwrap_or_default();
    if ll.is_empty() {
        return Vec::new();
    }
    [locale.to_string(), locale.to_lowercase().replace('_', "-"), format!("{ll}_ANY"), format!("{ll}-any")]
        .into_iter()
        .map(|d| format!("hunspellDicts.{d}"))
        .collect()
}

fn host_language() -> String {
    std::env::var("LANG").ok().filter(|l| l.contains('_') && l.to_lowercase().contains("utf")).unwrap_or_else(|| "en_US.UTF-8".into())
}

fn host_keyboard() -> String {
    std::fs::read_to_string("/etc/default/keyboard")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("XKBLAYOUT=").map(|v| v.trim_matches('"').split(',').next().unwrap_or("").to_string())))
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "us".into())
}

fn ask_password(user: &str) -> Result<String> {
    if let Some(all) = PASSWORDS.get() {
        let p = all.get(user).ok_or_else(|| anyhow!("--password-stdin: no password for {user} (a {user}:password line)"))?;
        return Ok(sha512_crypt(p.as_bytes(), &salt()));
    }
    ensure!(crate::errors::may_ask(), "os.users.{user}: no password, and no terminal to ask for one: give os.users.{user}.password (a hash from `mkpasswd`)");
    loop {
        let a = read_hidden(&format!("password for {user} on the new computer: "))?;
        if a.is_empty() {
            eprintln!("it can't be empty");
            continue;
        }
        let b = read_hidden("again: ")?;
        if a == b {
            return Ok(sha512_crypt(a.as_bytes(), &salt()));
        }
        eprintln!("they don't match; again");
    }
}

pub(crate) use crate::errors::read_hidden;

const ITOA64: &[u8] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn salt() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut bytes);
    }
    bytes.iter().map(|b| ITOA64[(*b & 63) as usize] as char).collect()
}

/// SHA-512 crypt (`$6$`), 5000 rounds.
fn sha512_crypt(pw: &[u8], salt: &str) -> String {
    use sha2::{Digest, Sha512};
    let s = &salt.as_bytes()[..salt.len().min(16)];
    let b = Sha512::new().chain_update(pw).chain_update(s).chain_update(pw).finalize();
    let mut a = Sha512::new().chain_update(pw).chain_update(s);
    let mut n = pw.len();
    while n > 64 {
        a.update(b);
        n -= 64;
    }
    a.update(&b[..n]);
    let mut n = pw.len();
    while n > 0 {
        if n & 1 != 0 {
            a.update(b);
        } else {
            a.update(pw);
        }
        n >>= 1;
    }
    let a = a.finalize();
    let mut dp = Sha512::new();
    for _ in 0..pw.len() {
        dp.update(pw);
    }
    let dp = dp.finalize();
    let p: Vec<u8> = dp.iter().cycle().take(pw.len()).copied().collect();
    let mut ds = Sha512::new();
    for _ in 0..16 + a[0] as usize {
        ds.update(s);
    }
    let ds = ds.finalize();
    let sv: Vec<u8> = ds.iter().cycle().take(s.len()).copied().collect();
    let mut c = a.to_vec();
    for r in 0..5000 {
        let mut h = Sha512::new();
        if r & 1 != 0 { h.update(&p) } else { h.update(&c) }
        if r % 3 != 0 { h.update(&sv) }
        if r % 7 != 0 { h.update(&p) }
        if r & 1 != 0 { h.update(&c) } else { h.update(&p) }
        c = h.finalize().to_vec();
    }
    const ORDER: [(usize, usize, usize); 21] = [
        (0, 21, 42), (22, 43, 1), (44, 2, 23), (3, 24, 45), (25, 46, 4), (47, 5, 26), (6, 27, 48),
        (28, 49, 7), (50, 8, 29), (9, 30, 51), (31, 52, 10), (53, 11, 32), (12, 33, 54), (34, 55, 13),
        (56, 14, 35), (15, 36, 57), (37, 58, 16), (59, 17, 38), (18, 39, 60), (40, 61, 19), (62, 20, 41),
    ];
    let mut out = format!("$6${}$", String::from_utf8_lossy(s));
    let mut put = |w: u32, n: usize| {
        let mut w = w;
        for _ in 0..n {
            out.push(ITOA64[(w & 63) as usize] as char);
            w >>= 6;
        }
    };
    for (x, y, z) in ORDER {
        put((u32::from(c[x]) << 16) | (u32::from(c[y]) << 8) | u32::from(c[z]), 4);
    }
    put(u32::from(c[63]), 2);
    out
}

/// Keeps the image's holes.
fn copy_sparse(from: &Path, to: &Path) -> Result<()> {
    let status = std::process::Command::new("cp").arg("--sparse=always").arg(from).arg(to).status();
    if !status.is_ok_and(|s| s.success()) {
        std::fs::copy(from, to).with_context(|| format!("copying to {}", to.display()))?;
    }
    let mut perm = std::fs::metadata(to)?.permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o644);
    std::fs::set_permissions(to, perm)?;
    Ok(())
}

/// Checks it's a whole, unmounted USB or removable disk big enough; returns a description.
fn check_stick(dev: &Path, size: u64) -> Result<String> {
    let real = std::fs::canonicalize(dev).with_context(|| format!("{} doesn't exist", dev.display()))?;
    let name = real.strip_prefix("/dev").ok().and_then(|n| n.to_str()).map(String::from).ok_or_else(|| anyhow!("{}: not a disk in /dev", dev.display()))?;
    let sys = PathBuf::from("/sys/class/block").join(&name);
    ensure!(sys.exists(), "{}: not a disk", dev.display());
    ensure!(!sys.join("partition").exists(), "{} is a partition; give the whole USB drive (like /dev/sdb, not /dev/sdb1)", dev.display());
    let read = |f: &str| std::fs::read_to_string(sys.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
    let on_usb = std::fs::canonicalize(&sys).is_ok_and(|p| p.to_string_lossy().contains("/usb"));
    ensure!(read("removable") == "1" || on_usb, "{} isn't a USB drive or a removable disk: nami won't write over a computer's own disk", dev.display());
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mounted: Vec<&str> = mounts.lines().filter_map(|l| l.split_whitespace().next()).filter(|d| d.strip_prefix("/dev/").is_some_and(|d| d.starts_with(&name))).collect();
    ensure!(mounted.is_empty(), "{} is in use ({} mounted): eject it in your file manager first (keep it plugged in)", dev.display(), mounted.join(", "));
    let bytes = read("size").parse::<u64>().unwrap_or(0) * 512;
    ensure!(bytes >= size, "{} holds {:.1} GB; the image needs {:.1} GB", dev.display(), bytes as f64 / 1e9, size as f64 / 1e9);
    let model = format!("{} {}", read("device/vendor"), read("device/model")).trim().to_string();
    Ok(format!("{} ({}, {:.1} GB)", dev.display(), if model.is_empty() { "a USB disk".to_string() } else { model }, bytes as f64 / 1e9))
}

fn sticks() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir("/sys/class/block")
        .map(|r| r.flatten().filter_map(|e| e.file_name().into_string().ok()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|n| {
            let sys = PathBuf::from("/sys/class/block").join(n);
            let removable = std::fs::read_to_string(sys.join("removable")).is_ok_and(|s| s.trim() == "1");
            let on_usb = std::fs::canonicalize(&sys).is_ok_and(|p| p.to_string_lossy().contains("/usb"));
            let size = std::fs::read_to_string(sys.join("size")).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
            !sys.join("partition").exists() && (removable || on_usb) && size > 0
        })
        .map(|n| PathBuf::from("/dev").join(n))
        .collect();
    out.sort();
    out
}

/// Waits for a drive to be plugged in if none is.
fn pick_stick(size: u64) -> Result<Option<PathBuf>> {
    loop {
        let found = sticks();
        if found.is_empty() {
            eprint!("plug in a USB drive ({:.0} GB or more; it's erased), then press Enter (or Ctrl-C to stop; the image stays for `nami usb ... --to`): ", (size as f64 / 1e9).ceil());
        } else {
            eprintln!("which USB drive? everything on it will be erased:");
            for (i, d) in found.iter().enumerate() {
                eprintln!("  {}) {}", i + 1, check_stick(d, size).unwrap_or_else(|e| format!("{} ({e:#})", d.display())));
            }
            eprint!("number (Enter to look again): ");
        }
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if let Some(d) = line.trim().parse::<usize>().ok().and_then(|n| found.get(n.wrapping_sub(1))) {
            match check_stick(d, size) {
                Ok(_) => return Ok(Some(d.clone())),
                Err(e) => eprintln!("{e:#}"),
            }
        }
    }
}

fn confirm(dev: &Path, size: u64, yes: bool) -> Result<()> {
    let what = check_stick(dev, size)?;
    if yes {
        return Ok(());
    }
    ensure!(crate::errors::may_ask(), "writing {what} erases it: run in a terminal to say yes, or pass --yes");
    eprint!("everything on {what} will be erased. Type yes to go on: ");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    ensure!(line.trim() == "yes", "nothing was written");
    Ok(())
}

/// `nami usb-write`, as root.
pub fn write_stick(image: &Path, dev: &Path, yes: bool) -> Result<()> {
    let size = std::fs::metadata(image)?.len();
    confirm(dev, size, yes)?;
    let mut src = std::fs::File::open(image)?;
    let mut dst = std::fs::OpenOptions::new().write(true).open(dev).with_context(|| format!("opening {}", dev.display()))?;
    let mut buf = vec![0u8; 4 << 20];
    let (mut done, mut shown) = (0u64, 0u64);
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        done += n as u64;
        if done - shown >= 64 << 20 {
            shown = done;
            eprint!("\r\x1b[K{}", crate::style::err().dim(&format!("Writing the USB drive · {}%…", done * 100 / size)));
            report("write", Some(done * 100 / size), "");
        }
    }
    eprint!("\r\x1b[K{}", crate::style::err().dim("Finishing · the USB drive is slower than it says…"));
    report("write", Some(100), "finishing (the USB drive is slower than it says)");
    dst.sync_all()?;
    report("done", None, &format!("{} is ready: start a computer from it (F12, F9 or Esc as it starts)", dev.display()));
    eprintln!("\r\x1b[K{}", crate::style::err().line(&format!("✓ {} is ready · start a computer from it", dev.display())));
    eprintln!("{}", crate::style::err().dim("  Plug it in, and pick it in the boot menu (F12, F9 or Esc as it starts). With Secure Boot on, it asks once to enroll a key: Enroll key from disk, then nami-key.cer."));
    Ok(())
}

#[cfg(test)]
mod tests {
    // The daily update keeps the running system when the network blinked; `nami apply` says it.
    #[test]
    fn an_update_never_stages_a_system_the_network_cut_short() {
        use super::{newest_made, whole_update, When};
        // Version 5 never got its boot entry: the update compares with 4, so it's made again.
        assert_eq!(newest_made(&[3, 4, 5], &[3, 4], true), Some(4));
        assert_eq!(newest_made(&[3, 4, 5], &[], false), Some(5), "a VM its host starts has no menu");
        let missed = vec!["firefox".to_string()];
        assert!(whole_update(When::NextStart, &missed).unwrap_err().to_string().contains("couldn't reach a binary cache for firefox"));
        assert!(whole_update(When::Now, &missed).is_ok());
        assert!(whole_update(When::NextStart, &[]).is_ok());
    }

    #[test]
    fn a_time_zone_is_a_name_under_zoneinfo() {
        assert_eq!(super::timezone_in("hostname: a\ntimezone: Asia/Tokyo\n").as_deref(), Some("Asia/Tokyo"));
        assert_eq!(super::timezone_in("timezone: auto\n").as_deref(), Some("auto"));
        assert_eq!(super::timezone_in("packages: [git]\n"), None);
    }

    // An admin's edit not applied yet isn't staged by the daily update; comments don't count.
    #[test]
    fn the_daily_update_leaves_an_admins_edits_alone() {
        let root = std::env::temp_dir().join(format!("nami-not-applied-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sys = super::system::os_dir(&root).join("system-2");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::create_dir_all(root.join("boot/loader/entries")).unwrap();
        std::fs::write(root.join("boot/loader/entries/nami-2.conf"), "").unwrap();
        let file = root.join("system.nami");
        std::fs::write(&file, "packages: [git]\n").unwrap();
        assert!(!super::not_applied(&root, &file), "an older system, made before: unknown");
        std::fs::write(sys.join(super::MADE_FROM), "packages: [git]\n").unwrap();
        assert!(!super::not_applied(&root, &file));
        std::fs::write(&file, "# mine\npackages:\n  - git\n").unwrap();
        assert!(!super::not_applied(&root, &file), "a comment");
        std::fs::write(&file, "packages: [git, vim]\n").unwrap();
        assert!(super::not_applied(&root, &file));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_language_and_its_dictionaries() {
        assert_eq!(super::dictionaries("da_DK.UTF-8"), ["hunspellDicts.da_DK", "hunspellDicts.da-dk", "hunspellDicts.da_ANY", "hunspellDicts.da-any"]);
        assert_eq!(super::dictionaries("fr_BE.UTF-8@euro")[3], "hunspellDicts.fr-any");
        assert!(super::dictionaries("").is_empty());
    }

    /// A small ELF with this code, and this patched in where a program's libraries are named.
    fn elf(code: &str, libraries: &str) -> Vec<u8> {
        let names = b"\0.text\0.rodata\0.dynstr\0.shstrtab\0";
        let sections: [(u32, &[u8]); 5] = [(0, b""), (7, b"constants"), (15, libraries.as_bytes()), (1, code.as_bytes()), (23, names)];
        let mut b = vec![0u8; 64];
        b[..6].copy_from_slice(b"\x7fELF\x02\x01");
        let mut headers = Vec::new();
        for (name, content) in sections {
            let mut h = [0u8; 64];
            h[..4].copy_from_slice(&name.to_le_bytes());
            h[0x18..0x20].copy_from_slice(&(b.len() as u64).to_le_bytes());
            h[0x20..0x28].copy_from_slice(&(content.len() as u64).to_le_bytes());
            headers.extend(h);
            b.extend(content);
        }
        let table = b.len() as u64;
        b[0x28..0x30].copy_from_slice(&table.to_le_bytes());
        for (at, n) in [(0x3a, 64u16), (0x3c, 5), (0x3e, 4)] {
            b[at..at + 2].copy_from_slice(&n.to_le_bytes());
        }
        b.extend(headers);
        b
    }

    #[test]
    fn a_new_niri_waits_for_the_restart() {
        let d = std::env::temp_dir().join(format!("nami-new-niri-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let system = |name: &str, niri: Option<Vec<u8>>| {
            let s = d.join(name);
            std::fs::create_dir_all(s.join("sw/bin")).unwrap();
            if let Some(n) = niri {
                std::fs::write(d.join(format!("niri-{name}")), n).unwrap();
                std::os::unix::fs::symlink(d.join(format!("niri-{name}")), s.join("sw/bin/niri")).unwrap();
            }
            s
        };
        let a = system("1", Some(elf("draws", "/nix/store/a-mesa-26.1/lib")));
        // The same niri, on another mesa; another niri; one that's a script; none.
        let same = system("2", Some(elf("draws", "/nix/store/b-mesa-26.1.2/lib")));
        let newer = system("3", Some(elf("draws better", "/nix/store/a-mesa-26.1/lib")));
        let (script, none) = (system("4", Some(b"#!/bin/sh".to_vec())), system("5", None));
        assert!(!waits_for_restart(&a, &a) && !waits_for_restart(&a, &same));
        assert!(waits_for_restart(&a, &newer) && waits_for_restart(&a, &script));
        assert!(!waits_for_restart(&a, &none) && !waits_for_restart(&none, &a));
        // Cut short: not read past its end.
        let whole = elf("draws", "x");
        assert!((0..whole.len() - 64).all(|n| code_of(&whole[..n]).is_none()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_update_that_breaks_something_is_worse() {
        let h = |failed: &str, network| Health { failed: Health::units(failed), network };
        let before = h("old.service loaded failed failed Something old\n", true);
        assert_eq!(before.worse(&h("old.service loaded failed failed Something old\n", true)), None, "it had failed already");
        assert_eq!(before.worse(&h("", true)), None);
        assert_eq!(before.worse(&h("old.service x\ncups.service loaded failed failed CUPS\n", true)).unwrap(), "cups.service failed");
        assert_eq!(before.worse(&h("", false)).unwrap(), "the network went");
        assert_eq!(h("", false).worse(&h("", false)), None, "there was none before");
    }

    #[test]
    fn a_kernel_and_what_is_built_for_it() {
        assert_eq!(kernel_set(None).unwrap(), "linuxPackages");
        assert_eq!(kernel_set(Some("linux_zen")).unwrap(), "linuxPackages_zen");
        assert_eq!(kernel_set(Some("linux_xanmod_latest")).unwrap(), "linuxPackages_xanmod_latest");
        assert!(kernel_set(Some("zen")).is_err() && kernel_set(Some("linux_")).is_err());
        let names = ["linuxPackages.nvidia_x11.firmware".to_string(), "mesa".into()];
        assert_eq!(for_kernel(&names, "linuxPackages_zen"), ["linuxPackages_zen.nvidia_x11.firmware", "mesa"]);
    }

    use super::*;
    use crate::config::computer::tests::{a_desk, listing};

    #[test]
    fn password_hash_matches_glibc() {
        // SHA-crypt specification test vectors.
        assert_eq!(sha512_crypt(b"Hello world!", "saltstring"), "$6$saltstring$svn8UoSVapNtMuq1ukKS4tPQd8iKwSMHWjl/O817G3uBnIFNjnQJuesI68u4OTLiBFdcbYEdFCoEOfaS35inz1");
        assert_eq!(salt().len(), 16);
    }

    #[test]
    fn the_first_person_on_a_computer_for_anyone() {
        use crate::config_edit::Op;
        let dir = std::env::temp_dir().join(format!("nami-first-person-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("system.nami");
        let person = |json: &str| -> FirstPerson { serde_json::from_str(json).unwrap() };
        std::fs::write(&f, "hostname: namios\npackages: [htop]\n").unwrap();
        let ops = first_person(&f, &person(r#"{"login":"ada","name":"Ada L","password":"pw","hostname":"adas-laptop","keyboard":"dk","timezone":"Europe/Copenhagen","language":"da_DK.UTF-8"}"#)).unwrap();
        let paths: Vec<String> = ops.iter().map(|o| match o { Op::Set { path, .. } => path.join("."), _ => String::new() }).collect();
        assert_eq!(paths, ["users.ada", "hostname", "language", "keyboard", "timezone"]);
        match &ops[0] {
            Op::Set { value, .. } => assert_eq!(serde_yaml::to_string(value).unwrap(), "name: Ada L\nadmin: true\n"),
            _ => unreachable!(),
        }
        assert!(first_person(&f, &person(r#"{"login":"Ada","password":"pw"}"#)).unwrap_err().to_string().contains("lowercase"));
        assert!(first_person(&f, &person(r#"{"login":"ada","password":"pw","hostname":"my laptop"}"#)).is_err());
        assert!(first_person(&f, &person(r#"{"login":"ada","password":"pw","timezone":"a b"}"#)).is_err());
        assert!(first_person(&f, &person(r#"{"login":"ada","password":"pw","timezone":"../../etc/shadow"}"#)).is_err());
        assert!(first_person(&f, &person(r#"{"login":"ada","password":""}"#)).is_err());
        std::fs::write(&f, "users:\n  ada:\n    admin: true\n").unwrap();
        assert!(first_person(&f, &person(r#"{"login":"ada","password":"pw"}"#)).unwrap_err().to_string().contains("has people already (ada)"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_login_screen_is_the_nearest() {
        if !crate::config::tests::namios_examples() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("nami-login-screen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let screen = |text: &str| {
            let f = dir.join("system.nami");
            std::fs::write(&f, listing(text)).unwrap();
            let os = crate::config::load(&f).unwrap().os.unwrap();
            (login_screen(&f, &os), os.packages.iter().any(|p| p == "gdm"))
        };
        a_desk(&dir);
        // namiOS's own, no GDM.
        assert_eq!(screen("packages: [namios-bare]\n"), (Some("greetd".into()), false));
        assert_eq!(screen("packages: [niri]\n"), (Some("gdm".into()), true));
        assert_eq!(screen("packages: [namios-bare, ./desk]\nlogin-screen: gdm\n"), (Some("gdm".into()), true));
        // desk under namiOS's greeter: still a desktop, without GDM.
        assert_eq!(screen("packages: [namios-bare, ./desk]\nlogin-screen: greetd\n"), (Some("greetd".into()), false));
        let f = dir.join("system.nami");
        let os = crate::config::load(&f).unwrap().os.unwrap();
        assert!(os.desktop.iter().any(|d| d == "desk") && os.packages.iter().any(|p| p == "foot"), "{:?} {:?}", os.desktop, os.packages);
        assert_eq!(screen("packages: [namios-bare, ./desk, gdm]\nlogin-screen: greetd\n").1, true);
        // Neither said: the nearer one wins.
        assert_eq!(screen("packages: [./desk, niri, namios-greeter]\n").0, Some("greetd".into()));
        // namios-bare's greeter is a step further than desk's GDM.
        assert_eq!(screen("packages: [namios-bare, ./desk]\n").0, Some("gdm".into()));
        // Equally near: the file must say.
        let f = dir.join("system.nami");
        std::fs::write(&f, listing("packages: [namios-base, namios-desktop, ./desk]\n")).unwrap();
        let e = crate::config::load(&f).unwrap_err().to_string();
        assert!(e.contains("two login screens are listed as near"), "{e}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn package_sets_compose() {
        let c = crate::config::load_text(&listing("packages: [base, graphical-base, gdm, niri-desktop, htop, systemd]\nwithout: [nautilus]\n"), "t", Path::new(".")).unwrap();
        let os = c.os.unwrap();
        let names = system::package_names(&os.packages, &os.without);
        assert_eq!(names[0], "systemd");
        let at = |p: &str| names.iter().position(|n| n == p).unwrap_or_else(|| panic!("no {p}"));
        assert!(at("bash") < at("mesa") && at("mesa") < at("gdm") && at("gdm") < at("htop"));
        assert!(!names.contains(&"nautilus".to_string()));
    }

    #[test]
    fn static_programs() {
        // The test binary is dynamic; the drive needs a static one.
        assert!(!is_static(&std::env::current_exe().unwrap()).unwrap());
        assert!(is_static(Path::new("/etc/hostname")).is_err());
    }

    #[test]
    fn an_update_that_couldnt_start_is_said() {
        let esp = std::env::temp_dir().join(format!("nami-esp-failed-{}", std::process::id()));
        std::fs::create_dir_all(esp.join("loader/entries")).unwrap();
        for n in ["nami-4.conf", "nami-5+0-1.conf"] {
            std::fs::write(esp.join("loader/entries").join(n), "").unwrap();
        }
        let (failed, running_it, not_failed) = (didnt_start(&esp, 5, Some(4)), didnt_start(&esp, 5, Some(5)), didnt_start(&esp, 4, Some(3)));
        std::fs::remove_dir_all(&esp).unwrap();
        assert_eq!(failed, Some(4));
        assert_eq!(running_it, None, "started once (Start an Earlier Version… is the other way)");
        assert_eq!(not_failed, None);
    }

    #[test]
    fn boot_entries() {
        let esp = std::env::temp_dir().join(format!("nami-esp-test-{}", std::process::id()));
        let f = esp.join("k");
        std::fs::create_dir_all(&esp).unwrap();
        std::fs::write(&f, "x").unwrap();
        image::boot_files(&esp, 3, &f, &f, "/nami/os/system-3", "tray.root=UUID=0b2b8f5e-1c1d-4c1e-9a55-3a9d5d8f0e11", &[], None, None).unwrap();
        let entry = std::fs::read_to_string(esp.join("loader/entries/nami-3.conf")).unwrap();
        image::boot_files(&esp, 3, &f, &f, "/nami/os/system-3", "tray.root=UUID=0b2b8f5e-1c1d-4c1e-9a55-3a9d5d8f0e11", &["pcie_aspm=off".into()], Some(UPDATE_TRIES), None).unwrap();
        let names: Vec<String> = std::fs::read_dir(esp.join("loader/entries")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["nami-3+2.conf"]);
        assert!(std::fs::read_to_string(esp.join("loader/entries/nami-3+2.conf")).unwrap().contains("rd.udev.log_level=3 pcie_aspm=off\n"));
        assert!(entry.contains("title namiOS (version 3)") && entry.contains("linux /nami/3/kernel") && entry.contains("tray.system=/nami/os/system-3") && entry.contains("tray.root=UUID=0b2b8f5e-1c1d-4c1e-9a55-3a9d5d8f0e11"));
        assert!(esp.join("nami/3/initrd").is_file() && !esp.join("tray").exists());
        assert_eq!(image::kernel_on(&esp, 3), esp.join("nami/3/kernel"));
        // An older nami's, under tray/.
        std::fs::create_dir_all(esp.join("tray/2")).unwrap();
        std::fs::write(esp.join("tray/2/kernel"), "x").unwrap();
        std::fs::write(esp.join("loader/entries/tray-2+1.conf"), "linux /tray/2/kernel\n").unwrap();
        assert_eq!(image::kernel_on(&esp, 2), esp.join("tray/2/kernel"));
        image::remove_entries(&esp, 2);
        assert!(!esp.join("loader/entries/tray-2+1.conf").exists());
        std::fs::remove_dir_all(esp.join("tray")).unwrap();
        assert!(!image::loader_conf(&esp).contains("default"), "the newest starts");
        assert!(image::loader_conf(&esp).contains("timeout 0"), "hidden");
        image::write_menu(&esp).unwrap();
        assert!(!esp.join(image::WINDOWS_ENTRY).exists(), "no Windows, no entry for it");
        assert!(!image::loader_conf(&esp).contains("auto-entries"), "the rest as systemd-boot finds it");
        std::fs::create_dir_all(esp.join("EFI/Microsoft/Boot")).unwrap();
        std::fs::write(esp.join("EFI/Microsoft/Boot/bootmgfw.efi"), "").unwrap();
        assert!(image::loader_conf(&esp).contains("timeout 5"), "shown, to pick Windows");
        image::write_menu(&esp).unwrap();
        assert!(std::fs::read_to_string(esp.join("loader/loader.conf")).unwrap().contains("auto-entries no"));
        assert_eq!(std::fs::read_to_string(esp.join(image::WINDOWS_ENTRY)).unwrap(), "title Windows\nefi /EFI/Microsoft/Boot/bootmgfw.efi\n");
        image::remove_entries(&esp, 3);
        assert!(esp.join(image::WINDOWS_ENTRY).is_file());
        std::fs::remove_file(esp.join("EFI/Microsoft/Boot/bootmgfw.efi")).unwrap();
        image::write_menu(&esp).unwrap();
        assert!(!esp.join(image::WINDOWS_ENTRY).exists());
        assert_eq!(image::generation_of("/nami/os/system-12").unwrap(), 12);
        assert_eq!(image::generation_of("/nix/var/nami/os/system-12").unwrap(), 12, "an older system's");
        std::fs::remove_dir_all(&esp).unwrap();
    }

    #[test]
    fn old_systems_go_with_their_boot_entries() {
        let root = std::env::temp_dir().join(format!("nami-systems-cleanup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let os_dir = system::os_dir(&root);
        let esp = root.join("boot");
        let k = root.join("k");
        std::fs::create_dir_all(&esp).unwrap();
        std::fs::write(&k, "x").unwrap();
        for g in 1..=7 {
            std::fs::create_dir_all(os_dir.join(format!("system-{g}"))).unwrap();
            image::boot_files(&esp, g, &k, &k, &format!("/nami/os/system-{g}"), "tray.root=LABEL=root", &[], None, None).unwrap();
        }
        // Stray kernels, and an older nami's system 2 under tray/ with tray's entry name.
        std::fs::create_dir_all(esp.join("nami/0")).unwrap();
        std::fs::create_dir_all(esp.join("tray/0")).unwrap();
        std::fs::remove_dir_all(esp.join("nami/2")).unwrap();
        std::fs::rename(esp.join("loader/entries/nami-2.conf"), esp.join("loader/entries/tray-2.conf")).unwrap();
        std::fs::create_dir_all(esp.join("tray/2")).unwrap();
        std::fs::write(esp.join("tray/2/kernel"), "x").unwrap();
        // Running 4, started as 3; 7 starts next.
        std::fs::create_dir_all(root.join("run")).unwrap();
        std::os::unix::fs::symlink("/nami/os/system-4", root.join("run/current-system")).unwrap();
        std::os::unix::fs::symlink("/nami/os/system-3", root.join("run/booted-system")).unwrap();
        assert_eq!(systems_that_stay(&root), [3, 4, 7]);
        let steps = system_steps(&root);
        assert_eq!(steps.len(), 7);
        let now = crate::profile::now();
        let policy = crate::cleanup::Policy { after: Some(3600), keep: 1 };
        assert!(crate::cleanup::pick(&steps, &systems_that_stay(&root), &policy, now, false).is_empty());
        assert_eq!(crate::cleanup::pick(&steps, &systems_that_stay(&root), &policy, now, true), [1, 2, 5, 6]);
        // The daily cleanup, 40 days on.
        let gone = clean_up_systems(&root, &crate::cleanup::Policy { after: Some(7 * 86400), keep: 1 }, now + 40 * 86400, false);
        assert_eq!(gone, [1, 2, 5, 6]);
        assert_eq!(system::generations(&root), [3, 4, 7]);
        let entries: Vec<String> = std::fs::read_dir(esp.join("loader/entries")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let mut entries = entries;
        entries.sort();
        assert_eq!(entries, ["nami-3.conf", "nami-4.conf", "nami-7.conf"]);
        assert!(!esp.join("nami/5").exists() && esp.join("nami/4/kernel").is_file());
        assert!(!esp.join("tray/2").exists(), "an older nami's, under tray/, went too");
        assert!(!esp.join("nami/0").exists() && !esp.join("tray/0").exists(), "kernels no entry names went too");
        assert!(remove_system(&root, 4).is_err() && remove_system(&root, 7).is_err());
        assert!(pick_systems(&root, &crate::profile::Prune { all: true, ..Default::default() }).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

}
