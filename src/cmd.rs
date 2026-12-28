//! namiOS's `nami` subcommands, and `nami os-update`: the daily update, a new system for the next start.

use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::cmd::apply::edit_and_apply;
use crate::cmd::files::{base_of, system_config};
use crate::cmd::generations::{clean_up_everything, say_clean_up};
use crate::cmd::setup::{is_config_folder, repo_system_file, share_config_with_admins, system_use};
use crate::config::Config;
use crate::errors::offline;
use crate::index::Index;
use crate::profile::{self, Profiles};
use crate::store::Store;
use crate::{config, machine, new, run_once, style, tell};

/// Root and admins only: the config, the system's steps and flat files. Each person's
/// file stays theirs (`own_files`, as them). Runs at each update and start.
pub(crate) fn keep_system_file_private(store: &Store) -> Result<()> {
    share_config_with_admins()?;
    Profiles::system(store).seal_snapshots()?;
    super::keep_flat_private(store.root())?;
    own_files_for_everyone(store);
    Ok(())
}

/// nami's example packages beside the computer's folder, refreshed. Not for a config
/// repo of someone's own: that's theirs to change.
fn refresh_own_packages(file: &std::path::Path) -> Option<new::Refreshed> {
    let dir = file.parent()?.canonicalize().ok()?;
    let in_git = |d: &std::path::Path| d.ancestors().any(|a| a.join(".git").exists());
    if dir.join("repo").exists() || repo_system_file().is_some_and(|r| in_git(&r)) {
        return None;
    }
    let shared = dir.parent()?.join(config::PACKAGES_DIR);
    if !shared.is_dir() {
        return None;
    }
    match new::refresh_packages(&shared, &dir) {
        Ok(r) => {
            if !r.changed.is_empty() {
                println!("newer from nami: {}", r.changed.join(", "));
            }
            if !r.kept.is_empty() {
                println!("kept as you changed them: {}", r.kept.join(", "));
            }
            Some(r)
        }
        Err(e) => {
            eprintln!("nami's packages stay as they are: {e:#}");
            None
        }
    }
}

pub(crate) fn usb(root: &std::path::Path, config: Option<String>, to: Option<PathBuf>, out: Option<PathBuf>, yes: bool, system_only: Option<PathBuf>, json: bool, password_stdin: bool, for_anyone: bool, iso: bool, arch: Option<String>) -> Result<()> {
    if json {
        super::json_progress();
    }
    if password_stdin {
        super::password_from_stdin()?;
    }
    let store = Store::open(&root)?;
    super::usb(&store, &root, &config.unwrap_or_default(), super::Flags { to, out, yes, system_only, for_anyone, iso, arch })
}

pub(crate) fn usb_write(image: PathBuf, device: PathBuf, yes: bool, json: bool) -> Result<()> {
    if json {
        super::json_progress();
    }
    super::write_stick(&image, &device, yes)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn install_to(disk: Option<PathBuf>, yes: bool, encrypt: bool, next_to_windows: bool, whole_disk: bool, size: Option<String>, json: bool, password_stdin: bool, first: super::FirstStart) -> Result<()> {
    let choice = if next_to_windows { super::Choice::NextToWindows } else if whole_disk { super::Choice::WholeDisk } else { super::Choice::Ask };
    if json {
        super::json_progress();
    }
    super::install_to(disk.as_deref(), yes, encrypt, choice, size.as_deref(), password_stdin, &first)
}

pub(crate) fn os_paths(root: &std::path::Path, file: PathBuf) -> Result<()> {
    let start = std::time::Instant::now();
    let store = Store::open_direct_readonly(&root)?;
    let index = Index::load(&store)?;
    let n = super::print_paths(&index, &file)?;
    eprintln!("{n} store paths in {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}

/// `nami os-update`: the catalog, then the system for the next start.
pub(crate) fn os_update(store: &Store) -> Result<()> {
    anyhow::ensure!(profile::is_root() && crate::nami_os::here(), "nami os-update is for a computer nami usb made, as root (nami-update.timer runs it)");
    // Cleanup first, so a low disk has room for the update.
    say_clean_up(clean_up_everything(&store));
    let packages = match Index::refresh(&store) {
        Ok(n) => n,
        // The daily timer, offline: tried again tomorrow, not a failed service each day.
        Err(e) if std::env::var_os("INVOCATION_ID").is_some() && offline(&format!("{e:#}")) => {
            println!("{}", style::out().line(&format!("No network, so no update today: {e:#}")));
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    println!("{}", style::out().line(&format!("✓ Catalog · {} packages", tell::thousands(packages))));
    // The command table (`, cowsay`), weekly; best effort.
    let table = run_once::system_table(&store.var_dir());
    if std::fs::metadata(&table).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|e| e > run_once::FRESH) {
        match Index::load(&store).and_then(|index| run_once::update_table(&store, &index, &table)) {
            Ok(n) => println!("{}", style::out().line(&format!("✓ Commands · {} known, to run any with , <command>", tell::thousands(n)))),
            Err(e) => eprintln!("{}", style::err().line(&format!("warning: which packages have which commands: not now ({e:#})"))),
        }
    }
    let file = config::system_file();
    // On any trouble the packages go back as they were, for the next try.
    keep_system_file_private(store)?;
    // An admin's edits are theirs to apply: the update doesn't stage them for the next start.
    if super::not_applied(store.root(), &file) {
        println!("{}", style::out().line(&format!("The system is unchanged: {} has changes not applied yet (sudo nami apply)", file.display())));
        return Ok(());
    }
    for d in crate::cmd::apply::settle(store, &crate::profile::Profiles::system(store), &file, false, false).said {
        eprintln!("{}", d.shown(&file.display().to_string(), style::err()));
    }
    let refreshed = refresh_own_packages(&file);
    let switched = (|| -> Result<()> {
        let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
        let config: Config = config::load_text(&text, &file.display().to_string(), &base_of(&file))?;
        super::switch(&store, &file, &config, false, super::When::NextStart)
    })();
    if let Err(e) = switched {
        if let Some(r) = &refreshed {
            r.undo()?;
        }
        return Err(e);
    }
    // In use at once, by a unit of its own: this one's /tmp is, and it may be one of what changes.
    let live = std::process::Command::new("systemd-run").args(["--quiet", "--collect", "--wait", "--pipe", "--unit=nami-go-live", "/nami/bin/nami", "os-go-live"]).status();
    if !live.is_ok_and(|s| s.success()) {
        eprintln!("{}", style::err().line("warning: the update is used from the next start (above)"));
    }
    // Apps namiOS added since: offered (Settings › Updates, a notification), never installed by themselves.
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    // With what its own packages bring (./packages/mine listing an app): not offered again.
    let also: Vec<String> = config::load(&file).map(|c| c.packages.iter().chain(c.os.iter().flat_map(|o| o.packages.iter())).cloned().collect()).unwrap_or_default();
    match super::default_apps::after_update(store.root(), &text, &also, crate::selfupdate::CURRENT) {
        Ok(new) => {
            for name in new {
                println!("{}", style::out().line(&format!("✓ {} Add it in Settings › Updates.", super::default_apps::offer_words(crate::selfupdate::CURRENT, &name))));
            }
        }
        Err(e) => eprintln!("namiOS's new apps: not now ({e:#})"),
    }
    // Drivers for this computer's hardware its file doesn't list: offered once.
    match super::drivers::after_update(store.root(), &text, &also) {
        Ok(found) => {
            for device in found {
                println!("{}", style::out().line(&format!("✓ {} Add it in Settings › Updates.", super::drivers::offer_words(&device))));
            }
        }
        Err(e) => eprintln!("drivers for this computer: not now ({e:#})"),
    }
    // update-notify's state for the desktop; nami-update.service runs it after too.
    let state = std::path::Path::new("/etc/nami-os/update/state");
    if state.exists() {
        let _ = std::process::Command::new(state).stdout(std::process::Stdio::null()).status();
    }
    // The copy someone's own apply reads, refreshed too.
    if refreshed.is_some()
        && let Some(folder) = repo_system_file().and_then(|r| Some(r.parent()?.to_path_buf())) {
            let theirs = folder.parent().unwrap_or(&folder).join(config::PACKAGES_DIR);
            if theirs.is_dir()
                && let Err(e) = new::refresh_packages(&theirs, &folder) {
                    eprintln!("{} stays as it is: {e:#}", theirs.display());
                }
        }
    Ok(())
}

/// `nami os-own-files` as each person: root never touches their folders
/// (anything there may be a link), and they can't do more than before.
pub(crate) fn own_files_for_everyone(store: &Store) {
    use std::os::unix::process::CommandExt;
    let Ok(me) = std::env::current_exe() else { return };
    for (login, uid, gid, home) in profile::people() {
        let profile = store.var_dir().join("profiles/per-user").join(&login);
        // Their run moves ~/.config/tray to ~/.config/nami.
        if !home.join(".config/nami").is_dir() && !home.join(".config/tray").is_dir() && !profile.is_dir() {
            continue;
        }
        let mut cmd = std::process::Command::new(&me);
        cmd.arg("os-own-files").env_clear().env("HOME", &home).env("USER", &login).env("LOGNAME", &login).env("PATH", "/run/current-system/sw/bin:/usr/bin:/bin").current_dir("/").stdin(std::process::Stdio::null()).uid(uid).gid(gid);
        if let Some(r) = std::env::var_os("NAMI_ROOT") {
            cmd.env("NAMI_ROOT", r);
        }
        match cmd.status() {
            Ok(s) if s.success() => {}
            Ok(_) => eprintln!("{login}'s own files: nami couldn't see to them this time (it tries again at the next update or start)"),
            Err(e) => eprintln!("{login}'s own files: {e}"),
        }
    }
}

/// As a person: seals their earlier steps, refreshes nami's agent skill, and
/// tidies their first-login config copy of what's now someone else's alone.
pub(crate) fn own_files(root: &std::path::Path) -> Result<()> {
    let login = profile::login().context("can't tell who you are")?;
    let mut problems = Vec::new();
    crate::skill::keep_up_to_date();
    if let Ok(store) = Store::open_direct_readonly(root) {
        let mine = Profiles::user(&store, &login);
        if mine.generations().is_ok_and(|g| !g.is_empty())
            && let Err(e) = mine.seal_snapshots() {
                problems.push(format!("your earlier changes: {e:#}"));
            }
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if let Some(top) = config_top() {
        match tidy_first_login_copy(&home.join(".config/nami"), &top, &login, profile::is_admin()) {
            Ok(gone) if !gone.is_empty() => eprintln!("{login}: took out of ~/.config/nami the copies of what's now an administrator's or someone else's alone: {}", gone.join(", ")),
            Ok(_) => {}
            Err(e) => problems.push(format!("~/.config/nami: {e:#}")),
        }
    }
    anyhow::ensure!(problems.is_empty(), "{}", problems.join("; "));
    Ok(())
}

/// /etc/nami-config, or /etc/nami when it's a folder of its own.
fn config_top() -> Option<PathBuf> {
    let dir = system_config().parent()?.canonicalize().ok()?;
    Some(dir.parent().filter(|p| p.file_name().is_some_and(is_config_folder)).map(|p| p.to_path_buf()).unwrap_or(dir))
}

/// Removes from the first-login copy `copy` what's now admins' or someone else's alone
/// (system.nami for non-admins, others' folders), only where `top` has it too.
/// Returns what went.
pub(crate) fn tidy_first_login_copy(copy: &std::path::Path, top: &std::path::Path, me: &str, admin: bool) -> Result<Vec<String>> {
    let mut gone = Vec::new();
    // An admin may read all of it; a checkout is theirs to pull and push.
    let is_copy = std::fs::symlink_metadata(copy).is_ok_and(|m| m.is_dir()) && std::fs::symlink_metadata(copy.join(".git")).is_err();
    if admin || !is_copy {
        return Ok(gone);
    }
    fn walk(at: &std::path::Path, rel: &std::path::Path, top: &std::path::Path, me: &str, others: bool, gone: &mut Vec<String>) -> Result<()> {
        for e in std::fs::read_dir(at)?.flatten() {
            let (rel, path) = (rel.join(e.file_name()), e.path());
            let there = top.join(&rel);
            let kind = e.file_type()?;
            if kind.is_dir() {
                let theirs = others || config::person_of(&there).is_some_and(|p| p != me);
                walk(&path, &rel, top, me, theirs, gone)?;
                if theirs {
                    let _ = std::fs::remove_dir(&path);
                }
            } else if kind.is_file() && (others && std::fs::symlink_metadata(&there).is_ok() || profile::is_system_file(&e.file_name().to_string_lossy()) && there.parent().is_some_and(|d| d.is_dir())) {
                std::fs::remove_file(&path)?;
                gone.push(rel.display().to_string());
            }
        }
        Ok(())
    }
    walk(copy, std::path::Path::new(""), top, me, false, &mut gone)?;
    gone.sort();
    Ok(gone)
}

/// `nami seed-finish` (root, nami-seed.service): applies the seed's computer with the first
/// person's answers. Retries every 15 s while offline; on another error the file goes back
/// and the seed stays (the desktop offers a retry). Progress: /run/nami-seed/status.
pub(crate) fn seed_finish(root: &std::path::Path) -> Result<()> {
    use super::seed;
    let kept = seed::kept(root);
    let s = seed::Seed::read(&kept);
    let Ok(text) = std::fs::read_to_string(kept.join(seed::ANSWERS)) else {
        println!("no seed to finish (nobody's set up the computer yet)");
        return Ok(());
    };
    let answers: super::FirstPerson = serde_json::from_str(&text).context("the first person's answers")?;
    if s.has_system() {
        let mut told = false;
        loop {
            seed::say(root, "working", 2, "start");
            match seed_attempt(root, &s, &answers) {
                Ok(user) => {
                    seed::say(root, "done", 100, if user { "user" } else { "" });
                    break;
                }
                Err(e) if offline(&format!("{e:#}")) => {
                    seed::say(root, "waiting", 0, "network");
                    if !told {
                        eprintln!("waiting for a network: {e:#}");
                        told = true;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(15));
                }
                Err(e) => {
                    seed::say(root, "failed", 0, "error");
                    return Err(e.context("finishing setting up the computer (the seed stays; `systemctl start nami-seed` tries again)"));
                }
            }
        }
    } else {
        seed::say(root, "done", 100, "");
    }
    std::fs::remove_dir_all(&kept)?;
    let _ = std::fs::remove_file(root.join(seed::RUN).join("setup"));
    println!("the computer is set up as its seed said");
    Ok(())
}

/// True if the person's own file is the config repo's now.
fn seed_attempt(root: &std::path::Path, s: &super::seed::Seed, p: &super::FirstPerson) -> Result<bool> {
    use super::seed;
    let mut file = system_config();
    let dir = file.parent().unwrap().to_path_buf();
    let (link, before) = (std::fs::read_link(&dir).ok(), std::fs::read_to_string(&file).ok());
    let mut user = false;
    if let Some(src) = &s.source {
        let (repo, name) = seed::source_of(src);
        anyhow::ensure!(machine::is_repo(&repo), "the seed's source: {src:?} isn't a config repo's address (github:you/cfg/laptop, or git+https://…@branch#laptop)");
        let checkout = machine::checkout(root, &repo)?;
        let folder = config::computer_dir(&checkout, name.as_deref(), p.hostname.as_deref())?;
        // Theirs: by their login, or the folder's only person.
        let people = config::people(&folder);
        let theirs = if people.contains(&p.login) { Some(config::person_file(&folder, &p.login)) } else if people.len() == 1 { Some(config::person_file(&folder, &people[0])) } else { None };
        let theirs = theirs.and_then(|f| std::fs::read_to_string(f).ok());
        let mine_before = std::fs::read_to_string(config::person_file(&dir, &p.login)).ok();
        let used = system_use(&folder)?;
        let text = std::fs::read_to_string(&used)?;
        std::fs::write(&used, super::seed::computer_file(&text, p, true)?)?;
        // The repo's file (maybe an older system.nami) is what's applied.
        file = used.clone();
        if theirs.is_some() || mine_before.is_some() {
            let mine = config::person_file(used.parent().unwrap(), &p.login);
            std::fs::create_dir_all(mine.parent().unwrap())?;
            std::fs::write(&mine, seed::user_file(&p.login, theirs.as_deref().or(mine_before.as_deref()), &p.look)?)?;
            user = theirs.is_some();
        }
    } else if let Some(c) = &s.computer {
        std::fs::write(&file, seed::computer_file(c, p, false)?)?;
    }
    let me = std::env::current_exe()?;
    let applied = seed_apply(root, &me, &file);
    if let Err(e) = applied {
        if s.source.is_some()
            && let Some(l) = &link {
                let _ = std::fs::remove_file(&dir);
                let _ = std::os::unix::fs::symlink(l, &dir);
            }
        if let Some(b) = &before {
            let _ = std::fs::write(system_config(), b);
        }
        return Err(e);
    }
    if let (Some(b), Ok(now)) = (&before, std::fs::read_to_string(&file)) {
        super::follow_timezone(b, &now);
    }
    keep_system_file_private(&Store::open(root)?)?;
    Ok(user)
}

/// `nami apply` as a child (it locks the store); its output feeds the seed's progress.
fn seed_apply(root: &std::path::Path, me: &std::path::Path, file: &std::path::Path) -> Result<()> {
    use std::io::BufRead;
    let mut child = std::process::Command::new(me).arg("apply").arg(file).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn()?;
    let (tell, heard) = std::sync::mpsc::channel::<String>();
    let readers: Vec<_> = [child.stdout.take().map(|o| Box::new(o) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|e| Box::new(e) as Box<dyn std::io::Read + Send>)]
        .into_iter()
        .flatten()
        .map(|out| {
            let tell = tell.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                    let _ = tell.send(line);
                }
            })
        })
        .collect();
    drop(tell);
    let mut progress = super::seed::Progress::default();
    let mut shown = (u32::MAX, "");
    for line in heard {
        println!("{line}");
        progress.hear(&line);
        let now = (progress.percent as u32, progress.detail);
        if now != shown {
            super::seed::say(root, "working", now.0.max(2), if now.1.is_empty() { "start" } else { now.1 });
            shown = now;
        }
    }
    for r in readers {
        let _ = r.join();
    }
    let status = child.wait()?;
    match status.code() {
        Some(0) => Ok(()),
        // 75: offline; `offline` knows these words.
        Some(75) => anyhow::bail!("couldn't reach the network: {}", progress.last),
        _ => anyhow::bail!("nami apply {}: {}", file.display(), progress.last),
    }
}

pub(crate) fn os_users(root: &std::path::Path, system: PathBuf) -> Result<()> {
    super::sync_people(&system)?;
    // Older computers get system.nami made private here, at start.
    if let Err(e) = Store::open_direct(root, false).and_then(|s| keep_system_file_private(&s)) {
        eprintln!("system.nami: {e:#}");
    }
    Ok(())
}

/// Only on namiOS, and only while /etc/passwd has nobody (whatever system.nami says).
fn may_add_first(root: &std::path::Path, on_namios: bool) -> Result<()> {
    anyhow::ensure!(on_namios, "this is namiOS's own setup: on namiOS alone");
    anyhow::ensure!(super::seed::nobody_yet(root), "this computer has people already: an administrator adds more");
    Ok(())
}

pub(crate) fn first_person(root: &std::path::Path, store: &Store, profiles: &Profiles) -> Result<()> {
    anyhow::ensure!(profile::is_root(), "this runs as root (through the daemon)");
    may_add_first(root, crate::nami_os::here())?;
    let mut input = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
    let person: super::FirstPerson = serde_json::from_str(&input).map_err(|e| anyhow::anyhow!("nami first-person: JSON on stdin: {e}"))?;
    let file = system_config();
    let ops = super::first_person(&file, &person)?;
    // Drivers install-to wrote in (NVIDIA's: built from NVIDIA's download) need the internet:
    // without it they come out again, for an update to offer once it's online.
    let drivers = super::drivers::pending(root);
    if let Err(e) = edit_and_apply(&store, &profiles, &file, &ops, false) {
        if drivers.is_empty() {
            return Err(e);
        }
        eprintln!("the drivers ({}) can't be added now: {e:#}", drivers.join(", "));
        println!("adding the drivers later");
        let mut without = ops.clone();
        without.extend(drivers.iter().map(|d| crate::config_edit::Op::Remove { path: vec!["packages".into()], value: d.as_str().into() }));
        edit_and_apply(&store, &profiles, &file, &without, false)?;
        let _ = std::fs::remove_file(root.join(super::drivers::SEEN));
    }
    super::drivers::first_start_done(root);
    // Their own file (their look), applied at first login; a seed's computer finishes once
    // online. Runs before their folders are made theirs, below.
    match file.parent().map(|dir| super::seed::after_first_person(&root, dir, &person)) {
        Some(Ok(true)) => {
            let _ = std::process::Command::new("systemctl").args(["start", "--no-block", super::seed::UNIT]).status();
        }
        Some(Err(e)) => eprintln!("their own settings: {e:#}"),
        _ => {}
    }
    keep_system_file_private(store)?;
    // So an update can tell what's new in namiOS's list.
    if let Err(e) = super::default_apps::remember(root) {
        eprintln!("namiOS's apps: {e:#}");
    }
    // The clock's zone is set once here; Settings after. `auto`: the setup's guess for now.
    let auto = person.timezone.as_deref().map(str::trim) == Some("auto");
    let now = if auto { person.timezone_now.as_deref() } else { person.timezone.as_deref() };
    if let Some(tz) = now.map(str::trim).filter(|t| !t.is_empty() && std::path::Path::new("/etc/zoneinfo").join(t).is_file()) {
        let new = std::path::Path::new("/etc/localtime.nami-new");
        let _ = std::fs::remove_file(new);
        std::os::unix::fs::symlink(format!("/etc/zoneinfo/{tz}"), new)?;
        std::fs::rename(new, "/etc/localtime")?;
    }
    // namios-timezone looks only while its flag is there.
    if auto {
        let flag = std::path::Path::new(super::AUTOMATIC_TIMEZONE);
        let _ = std::fs::create_dir_all(flag.parent().unwrap_or(std::path::Path::new("/")));
        let _ = std::fs::write(flag, "");
        let _ = std::process::Command::new("systemctl").args(["start", "--no-block", "namios-timezone.service"]).status();
    } else if person.timezone.is_some() {
        let _ = std::fs::remove_file(super::AUTOMATIC_TIMEZONE);
    }
    their_account(&person);
    // The windows choice from the ISO's welcome, for the welcome to apply at first login.
    if let Some(way) = person.look.windows()
        && let Err(e) = windows_choice(std::path::Path::new(super::PICTURES), &person.login, way) {
            eprintln!("how their windows go: {e:#}");
        }
    // Added last, so the computer's set up even offline; Settings › Accessibility adds it then.
    if person.look.screen_reader == Some(true) {
        println!("adding the screen reader");
        if let Err(e) = add_screen_reader(root, store, profiles, &file) {
            eprintln!("the screen reader: {e:#}");
            println!("screen reader not added");
        }
    }
    println!("ready: {}", person.login);
    Ok(())
}

/// The `speech` package folder and orca, in system.nami.
fn add_screen_reader(root: &std::path::Path, store: &Store, profiles: &Profiles, file: &std::path::Path) -> Result<()> {
    use crate::config_edit::Op;
    let dir = file.parent().context("the computer's folder")?;
    let text = std::fs::read_to_string(file)?;
    let listed: serde_yaml::Value = crate::lang::read(&text).unwrap_or(serde_yaml::Value::Null);
    let has = |name: &str| listed["packages"].as_sequence().is_some_and(|l| l.iter().any(|e| e.as_str() == Some(name) || e.get(name).is_some()));
    if !has("speech") && !dir.join("speech").exists() {
        crate::cmd::project::new(root, Some(dir.to_path_buf()), Some("speech".into()), false, false)?;
    }
    let ops: Vec<Op> = ["speech", "orca"].into_iter().filter(|n| !has(n)).map(|n| Op::Add { path: vec!["packages".into()], value: n.into() }).collect();
    if ops.is_empty() {
        return Ok(());
    }
    edit_and_apply(store, profiles, file, &ops, false)
}

/// As root, so nothing asks.
fn their_account(person: &super::FirstPerson) {
    let busctl = |args: &[&str]| std::process::Command::new("busctl").args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    let hint = person.hint.as_deref().map(str::trim).filter(|h| !h.is_empty());
    if hint.is_none() && !person.picture {
        return;
    }
    let Some(path) = busctl(&["call", "org.freedesktop.Accounts", "/org/freedesktop/Accounts", "org.freedesktop.Accounts", "FindUserByName", "s", &person.login]).and_then(|said| said.split('"').nth(1).map(str::to_string)) else {
        eprintln!("their hint and picture: AccountsService doesn't know {}", person.login);
        return;
    };
    let set = |method: &str, value: &str| {
        if busctl(&["call", "org.freedesktop.Accounts", &path, "org.freedesktop.Accounts.User", method, "s", value]).is_none() {
            eprintln!("their {method}: AccountsService said no");
        }
    };
    if let Some(h) = hint {
        set("SetPasswordHint", h);
    }
    if person.picture {
        // Read once, no symlinks, a small PNG: AccountsService gets a copy of root's.
        let theirs = std::path::Path::new(super::PICTURES).join(format!("{}.png", person.login));
        let read = || -> Option<Vec<u8>> {
            use std::io::Read;
            use std::os::unix::fs::OpenOptionsExt;
            let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(&theirs).ok()?;
            let mut bytes = Vec::new();
            f.take(2 << 20).read_to_end(&mut bytes).ok()?;
            bytes.starts_with(b"\x89PNG\r\n\x1a\n").then_some(bytes)
        };
        let ours = std::path::Path::new("/run").join(format!("nami-picture-{}.png", person.login));
        match read() {
            Some(bytes) if std::fs::write(&ours, &bytes).is_ok() => {
                set("SetIconFile", &ours.to_string_lossy());
                let _ = std::fs::remove_file(&ours);
            }
            _ => eprintln!("their picture: {} isn't a picture", theirs.display()),
        }
        let _ = std::fs::remove_file(&theirs);
    }
}

/// <login>.windows in the greeter's folder, which the greeter owns: written as a new file and
/// renamed into place, so a link it left there is never followed (root writes it).
fn windows_choice(dir: &std::path::Path, login: &str, way: &str) -> Result<()> {
    let f = dir.join(format!("{login}.windows"));
    if f.symlink_metadata().is_ok() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    crate::store::write_atomic(&f, way.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Root never writes through a link the greeter's account put in its own folder.
    #[test]
    fn the_windows_choice_never_follows_a_link() {
        let dir = std::env::temp_dir().join(format!("nami-greeter-look-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("shadow");
        std::fs::write(&target, "root's\n").unwrap();
        std::os::unix::fs::symlink(&target, dir.join("ada.windows")).unwrap();
        windows_choice(&dir, "ada", "stage").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "root's\n");
        windows_choice(&dir, "sam", "stage").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("sam.windows")).unwrap(), "stage");
        assert!(!dir.join("sam.windows").symlink_metadata().unwrap().file_type().is_symlink());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_first_person_only_on_namios_with_nobody_yet() {
        let root = std::env::temp_dir().join(format!("nami-first-gate-{}", std::process::id()));
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("etc/passwd"), "root:x:0:0::/root:/bin/sh\nnobody:x:65534:65534::/:/bin/false\n").unwrap();
        assert!(may_add_first(&root, true).is_ok());
        assert!(may_add_first(&root, false).is_err());
        std::fs::write(root.join("etc/passwd"), "root:x:0:0::/root:/bin/sh\nada:x:1000:100::/home/ada:/bin/sh\n").unwrap();
        assert!(may_add_first(&root, true).unwrap_err().to_string().contains("people already"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_first_logins_copy_keeps_only_whats_theirs() {
        let d = std::env::temp_dir().join(format!("nami-first-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (top, copy) = (d.join("etc/nami-config"), d.join("home/.config/nami"));
        let put = |p: std::path::PathBuf, text: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        for at in [&top, &copy] {
            put(at.join("laptop/system.nami"), "users: { ann: { password: x } }\n");
            put(at.join("laptop/bob/user.nami"), "env: { DIARY: his }\n");
            put(at.join("laptop/bob/files/notes"), "his\n");
            put(at.join("laptop/ann/user.nami"), "env: { DIARY: hers }\n");
            put(at.join("shared/user.nami"), "packages: [git]\n");
            put(at.join("packages/x/package.nami"), "packages: [jq]\n");
        }
        assert_eq!(config::person_of(&top.join("laptop/bob")).as_deref(), Some("bob"));
        assert_eq!(config::person_of(&top.join("shared")), None);
        assert_eq!(config::person_of(&top.join("packages/x")), None);
        put(copy.join("laptop/system.nami.before"), "users: {}\n");
        put(copy.join("laptop/ann/mine.txt"), "hers\n");
        put(copy.join("laptop/bob/hers-too.txt"), "hers\n");
        assert!(tidy_first_login_copy(&copy, &top, "ann", true).unwrap().is_empty());
        std::fs::create_dir(copy.join(".git")).unwrap();
        assert!(tidy_first_login_copy(&copy, &top, "ann", false).unwrap().is_empty());
        std::fs::remove_dir(copy.join(".git")).unwrap();
        let gone = tidy_first_login_copy(&copy, &top, "ann", false).unwrap();
        assert_eq!(gone, ["laptop/bob/files/notes", "laptop/bob/user.nami", "laptop/system.nami", "laptop/system.nami.before"]);
        for kept in ["laptop/ann/user.nami", "laptop/ann/mine.txt", "laptop/bob/hers-too.txt", "shared/user.nami", "packages/x/package.nami"] {
            assert!(copy.join(kept).is_file(), "{kept}");
        }
        assert!(!copy.join("laptop/bob/files").exists());
        assert!(tidy_first_login_copy(&copy, &top, "ann", false).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn without_leaves_out_names_when_the_system_is_made() {
        let ex = crate::config::tests::ex;
        let without = config::load_text(&format!("packages: [{}]\nhostname: x\nwithout: [plymouth, printing]\n", ex(crate::config::tests::a_computer())), "system.nami", std::path::Path::new(".")).unwrap();
        let b = without.os.unwrap();
        assert_eq!(super::super::system::package_names(&b.packages, &b.without).iter().filter(|p| *p == "plymouth" || *p == "printing").count(), 0);
    }
}
