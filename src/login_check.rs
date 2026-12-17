//! `nami login-check` (boot-complete.target waits for it): a counted start is marked good only
//! once the login screen has drawn a frame or a desktop session is up. Otherwise, after 90 s,
//! it notes why in /var/lib/nami/didnt-start, sets the entry's tries to zero and reboots, so
//! systemd-boot starts the previous version. Uncounted starts are never held up.
//! `nami boot-message` shows "Updating to namiOS …" on the splash.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

/// From greetd's start.
pub const LIMIT: Duration = Duration::from_secs(90);

/// The Boot Loader Interface's GUID.
const LOADER_GUID: &str = "4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";

/// `<version>\t<why>`, kept across starts.
pub const DIDNT_START: &str = "var/lib/nami/didnt-start";

/// LoaderBootCountPath's bytes: 4 bytes of attributes, then NUL-terminated UTF-16LE.
pub fn count_path(var: &[u8]) -> Option<String> {
    let units: Vec<u16> = var.get(4..)?.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0).collect();
    let s = String::from_utf16(&units).ok()?;
    (!s.is_empty()).then_some(s)
}

/// The counted entry's file under /boot or /efi, if not yet marked good; Err says why not.
pub fn counted_entry(root: &Path) -> std::result::Result<PathBuf, String> {
    let var = root.join(format!("sys/firmware/efi/efivars/LoaderBootCountPath-{LOADER_GUID}"));
    let Some(path) = std::fs::read(&var).ok().and_then(|b| count_path(&b)) else {
        return Err("this start isn't counted (the version started before, or boot counting is off)".into());
    };
    let rel = path.trim_start_matches('\\').replace('\\', "/");
    for part in ["boot", "efi"] {
        let f = root.join(part).join(&rel);
        if f.is_file() {
            return Ok(f);
        }
    }
    Err(format!("{path} isn't there by that name any more (marked already)"))
}

/// `nami-5+2-1.conf` (2 left, 1 done) -> `nami-5+0-3.conf`. None if not counted or none left.
pub fn out_of_starts(name: &str) -> Option<String> {
    let (_, _, Some(left)) = super::system::boot_menu::parse_name(name)? else { return None };
    let (head, counter) = name.strip_suffix(".conf")?.rsplit_once('+')?;
    let done: u32 = match counter.split_once('-') {
        Some((_, d)) => d.parse().ok()?,
        None => 0,
    };
    (left > 0).then(|| format!("{head}+0-{}.conf", done.saturating_add(left)))
}

/// Renames to `out_of_starts` and syncs the partition before the reboot. None if none left.
pub fn give_up(entry: &Path) -> Result<Option<PathBuf>> {
    let name = entry.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(new) = out_of_starts(&name) else { return Ok(None) };
    let to = entry.with_file_name(&new);
    std::fs::rename(entry, &to).with_context(|| format!("renaming {} to {new}", entry.display()))?;
    if let Ok(dir) = std::fs::File::open(entry.parent().unwrap_or(Path::new("/"))) {
        use std::os::fd::AsRawFd;
        // FAT can't fsync a directory, so sync the whole filesystem.
        let _ = dir.sync_all();
        unsafe { libc::syncfs(dir.as_raw_fd()) };
    }
    Ok(Some(to))
}

/// `\loader\entries\nami-5+0-1.conf` -> 5; None without a counter.
pub fn counted_generation(path: &str) -> Option<u64> {
    let name = path.rsplit(['\\', '/']).next()?;
    let (_, generation, tries) = super::system::boot_menu::parse_name(name)?;
    tries.map(|_| generation)
}

/// The nami version that built system `generation`, if recorded.
pub fn nami_version_of(root: &Path, generation: u64) -> Option<String> {
    let file = super::system::os_dir(root).join(format!("system-{generation}")).join(super::system::NAMI_VERSION_FILE);
    let text = std::fs::read_to_string(file).ok()?;
    let v = text.trim();
    (!v.is_empty() && v.len() <= 32 && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+~".contains(c))).then(|| v.to_string())
}

/// Only when the namiOS version changed; an unknown `before` counts as older.
pub fn updating_message(new: Option<&str>, before: Option<&str>) -> Option<String> {
    let new = new?;
    (before != Some(new)).then(|| format!("Updating to namiOS {new}"))
}

/// By namiOS versions when both are known and differ, else by system numbers.
pub fn going_back_message(new: u64, new_nami: Option<&str>, before: u64, before_nami: Option<&str>) -> String {
    match (new_nami, before_nami) {
        (Some(n), Some(b)) if n != b => format!("namiOS {n} couldn't start. Going back to {b}…"),
        _ => format!("namiOS version {new} couldn't start. Going back to version {before}…"),
    }
}

/// What systemd-boot starts next: the newest older entry with tries left.
pub fn going_back_to(entries: &[super::system::boot_menu::Entry], running: u64) -> Option<u64> {
    entries.iter().filter(|e| e.generation < running && !e.failed()).map(|e| e.generation).max()
}

fn plymouth(args: &[&str]) -> bool {
    std::process::Command::new("plymouth").args(args).stdin(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// `nami boot-message`, early at start. Never fails; reasons go to the journal.
pub fn boot_message(root: &Path) -> Result<()> {
    let var = root.join(format!("sys/firmware/efi/efivars/LoaderBootCountPath-{LOADER_GUID}"));
    let Some(new) = std::fs::read(&var).ok().and_then(|b| count_path(&b)).as_deref().and_then(counted_generation) else {
        println!("this start isn't counted: nothing to say");
        return Ok(());
    };
    let before = super::system::generations(root).into_iter().filter(|g| *g < new).max();
    let (new_nami, before_nami) = (nami_version_of(root, new), before.and_then(|b| nami_version_of(root, b)));
    let Some(message) = updating_message(new_nami.as_deref(), before_nami.as_deref()) else {
        println!("version {new}'s first start, namiOS {} as before: nothing to say", new_nami.as_deref().unwrap_or("?"));
        return Ok(());
    };
    if !plymouth(&["--ping"]) {
        println!("no boot splash: \"{message}\" isn't shown");
        return Ok(());
    }
    if plymouth(&["display-message", &format!("--text={message}")]) {
        println!("said: {message}");
    } else {
        println!("the boot splash didn't take \"{message}\"");
    }
    Ok(())
}

/// Stops greetd first: its compositor may hold the screen while drawing nothing.
fn say_going_back(message: &str) {
    if let Ok(mut stop) = crate::services::systemctl().args(["stop", "greetd.service"]).spawn() {
        let until = Instant::now() + Duration::from_secs(10);
        while matches!(stop.try_wait(), Ok(None)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // Replace a lingering boot splash with the reboot one.
    if plymouth(&["--ping"]) {
        plymouth(&["quit"]);
    }
    text_console();
    let started = crate::services::systemctl().args(["start", "plymouth-reboot.service"]).status().is_ok_and(|s| s.success());
    if !(started && plymouth(&["--ping"])) {
        println!("no boot splash to say it on");
        return;
    }
    plymouth(&["show-splash"]);
    if plymouth(&["display-message", &format!("--text={message}")]) {
        println!("said: {message}");
        std::thread::sleep(Duration::from_secs(4));
    }
}

/// Puts the console back in text mode. A splash that quit keeping its picture
/// (namios-splash-go, when niri never came) leaves it in graphics mode, and there the kernel
/// ignores the switch to the reboot splash's console (tty63): the screen stays black.
fn text_console() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    const KDSETMODE: libc::c_ulong = 0x4B3A;
    const KD_TEXT: libc::c_int = 0;
    if let Ok(tty) = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY).open("/dev/tty0") {
        unsafe { libc::ioctl(tty.as_raw_fd(), KDSETMODE as _, KD_TEXT) };
    }
}

/// `state`: the greeter's $XDG_RUNTIME_DIR/nami-greeter. Older nami-desktops don't write
/// `drawn=yes` (`says_drawn` false); a shown face counts for them.
pub fn drawn(state: &str, says_drawn: bool) -> bool {
    state.lines().any(|l| match says_drawn {
        true => l == "drawn=yes",
        false => l.strip_prefix("face=").is_some_and(|f| !f.is_empty() && f != "starting"),
    })
}

/// Whether the binary contains `drawn=yes`.
pub(crate) fn says_drawn(program: &Path) -> bool {
    std::fs::read(program).is_ok_and(|b| b.windows(9).any(|w| w == b"drawn=yes"))
}

/// From a logind session file: the login of a graphical or greetd-started user session.
pub fn desktop_session(file: &str) -> Option<String> {
    let get = |k: &str| file.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("");
    let graphical = matches!(get("TYPE"), "wayland" | "x11") || matches!(get("SERVICE"), "greetd" | "namios-greeter");
    (get("CLASS") == "user" && graphical && get("STATE") != "closing").then(|| get("USER").to_string())
}

pub fn uid_of(passwd: &str, login: &str) -> Option<u32> {
    passwd.lines().find_map(|l| {
        let mut f = l.split(':');
        (f.next()? == login).then(|| f.nth(1)?.parse().ok())?
    })
}

/// (LoadState, ActiveState).
fn greetd_state() -> (String, String) {
    let out = crate::services::systemctl().args(["show", "-p", "LoadState", "-p", "ActiveState", "greetd.service"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
    (get("LoadState"), get("ActiveState"))
}

pub(crate) fn someone_at_a_desktop(root: &Path) -> Option<String> {
    std::fs::read_dir(root.join("run/systemd/sessions")).ok()?.flatten().filter(|e| !e.file_name().to_string_lossy().contains('.')).find_map(|e| desktop_session(&std::fs::read_to_string(e.path()).ok()?))
}

fn running(root: &Path) -> Option<u64> {
    let link = std::fs::read_link(root.join("run/current-system")).ok()?;
    super::image::generation_of(&link.to_string_lossy()).ok()
}

pub fn run(root: &Path) -> Result<()> {
    let entry = match counted_entry(root) {
        Ok(e) => e,
        Err(why) => {
            println!("{why}: nothing to check");
            return Ok(());
        }
    };
    let (load, active) = greetd_state();
    if load != "loaded" || !matches!(active.as_str(), "active" | "activating" | "reloading" | "failed") {
        println!("no login screen on this computer (greetd: {load}, {active}): nothing to check");
        return Ok(());
    }
    let version = running(root);
    let name = entry.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    println!("version {} started ({name}): waiting for the login screen", version.map_or_else(|| "?".into(), |v| v.to_string()));
    let uid = uid_of(&std::fs::read_to_string(root.join("etc/passwd")).unwrap_or_default(), "greeter");
    let state = uid.map(|u| root.join(format!("run/user/{u}/nami-greeter")));
    let start = Instant::now();
    let marked = says_drawn(&root.join("run/current-system/sw/bin/nami-desktop"));
    if !marked {
        println!("(this nami-desktop doesn't say when it's drawn: its login screen's face is taken for it)");
    }
    loop {
        if state.as_ref().and_then(|s| std::fs::read_to_string(s).ok()).is_some_and(|t| drawn(&t, marked)) {
            println!("the login screen is up after {:.1}s: this version starts fine", start.elapsed().as_secs_f64());
            return Ok(());
        }
        if let Some(who) = someone_at_a_desktop(root) {
            println!("{who} is at their desktop after {:.1}s: this version starts fine", start.elapsed().as_secs_f64());
            return Ok(());
        }
        if start.elapsed() >= LIMIT {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let what = match (state.as_ref().map(|s| s.exists()), greetd_state().1.as_str()) {
        (_, "failed" | "inactive") => "greetd stopped".to_string(),
        (Some(true), _) => "the login screen started but drew nothing".to_string(),
        _ => "the login screen didn't start".to_string(),
    };
    let v = version.map_or_else(|| "this version".into(), |v| format!("version {v}"));
    eprintln!("{v} can't be logged in to: {what} in {} seconds. Not marked good; restarting into the version before", LIMIT.as_secs());
    let note = root.join(DIDNT_START);
    if let Some(dir) = note.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = crate::store::write_atomic(&note, format!("{}\t{what}\n", version.unwrap_or(0)).as_bytes());
    // Zero tries left, so the next start is the previous version, not another black screen.
    match give_up(&entry) {
        Ok(Some(to)) => println!("{name} has no starts left: {}", to.file_name().unwrap_or_default().to_string_lossy()),
        Ok(None) => {}
        Err(e) => eprintln!("couldn't take {name}'s starts away (systemd-boot counts them down still): {e:#}"),
    }
    if let Some(new) = version {
        let esp = entry.parent().and_then(Path::parent).and_then(Path::parent);
        let before = esp.map(super::system::boot_menu::entries).and_then(|e| going_back_to(&e, new)).or_else(|| super::system::generations(root).into_iter().filter(|g| *g < new).max());
        if let Some(before) = before {
            say_going_back(&going_back_message(new, nami_version_of(root, new).as_deref(), before, nami_version_of(root, before).as_deref()));
        }
    }
    let _ = crate::services::systemctl().args(["reboot", "--no-block"]).status();
    bail!("{v} didn't start: nobody could log in")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(s: &str) -> Vec<u8> {
        let mut b = vec![6, 0, 0, 0];
        for u in s.encode_utf16().chain([0]) {
            b.extend(u.to_le_bytes());
        }
        b
    }

    #[test]
    fn the_counted_entry_is_read_from_its_variable() {
        assert_eq!(count_path(&var("\\loader\\entries\\nami-5+0-1.conf")).as_deref(), Some("\\loader\\entries\\nami-5+0-1.conf"));
        assert_eq!(count_path(&var("")), None);
        assert_eq!(count_path(&[6, 0, 0]), None);
        assert_eq!(count_path(&[]), None);
    }

    #[test]
    fn only_a_counted_start_still_to_be_marked_is_checked() {
        let root = std::env::temp_dir().join(format!("nami-login-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let vars = root.join("sys/firmware/efi/efivars");
        std::fs::create_dir_all(&vars).unwrap();
        std::fs::create_dir_all(root.join("boot/loader/entries")).unwrap();
        assert!(counted_entry(&root).unwrap_err().contains("isn't counted"));
        let at = vars.join(format!("LoaderBootCountPath-{LOADER_GUID}"));
        std::fs::write(&at, var("\\loader\\entries\\nami-5+0-1.conf")).unwrap();
        std::fs::write(root.join("boot/loader/entries/nami-5.conf"), "").unwrap();
        assert!(counted_entry(&root).unwrap_err().contains("marked already"));
        std::fs::write(root.join("boot/loader/entries/nami-5+0-1.conf"), "").unwrap();
        let got = counted_entry(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(got.ends_with("boot/loader/entries/nami-5+0-1.conf"), "{}", got.display());
    }

    #[test]
    fn giving_up_leaves_no_starts_whoever_wrote_the_counter() {
        assert_eq!(out_of_starts("nami-5+1.conf").as_deref(), Some("nami-5+0-1.conf"));
        assert_eq!(out_of_starts("nami-5+2-1.conf").as_deref(), Some("nami-5+0-3.conf"));
        assert_eq!(out_of_starts("nami-5+3.conf").as_deref(), Some("nami-5+0-3.conf"));
        assert_eq!(out_of_starts("nami-12+1-2.conf").as_deref(), Some("nami-12+0-3.conf"));
        assert_eq!(out_of_starts("tray-4+2-1.conf").as_deref(), Some("tray-4+0-3.conf"));
        assert_eq!(out_of_starts("nami-5+0-1.conf"), None);
        assert_eq!(out_of_starts("nami-5.conf"), None);
        assert_eq!(out_of_starts("windows+2-1.conf"), None);
        assert_eq!(out_of_starts("nami-5+x-1.conf"), None);
        assert_eq!(out_of_starts("nami-5+2-x.conf"), None);
        assert_eq!(out_of_starts("nami-5+2-1"), None);
    }

    #[test]
    fn giving_up_renames_the_entry_in_place() {
        let dir = std::env::temp_dir().join(format!("nami-give-up-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let text = "title namiOS\nlinux /nami/5/kernel\n";
        std::fs::write(dir.join("nami-5+2-1.conf"), text).unwrap();
        std::fs::write(dir.join("nami-4.conf"), "").unwrap();
        let to = give_up(&dir.join("nami-5+2-1.conf")).unwrap();
        let again = to.as_deref().map(give_up).transpose().unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        let kept = std::fs::read_to_string(dir.join("nami-5+0-3.conf")).unwrap();
        let gone = give_up(&dir.join("nami-6+1.conf")).is_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(to, Some(dir.join("nami-5+0-3.conf")));
        assert_eq!(again, Some(None), "none left: left as it is");
        assert_eq!(left, ["nami-4.conf", "nami-5+0-3.conf"]);
        assert_eq!(kept, text);
        assert!(gone, "one that isn't there is said");
        assert_eq!(super::super::system::boot_menu::parse_name("nami-5+0-3.conf"), Some(("nami".into(), 5, Some(0))));
    }

    #[test]
    fn a_counted_start_says_its_version() {
        assert_eq!(counted_generation("\\loader\\entries\\nami-5+0-1.conf"), Some(5));
        assert_eq!(counted_generation("\\loader\\entries\\nami-12+1.conf"), Some(12));
        assert_eq!(counted_generation("\\loader\\entries\\tray-4+0-1.conf"), Some(4));
        assert_eq!(counted_generation("\\loader\\entries\\nami-5.conf"), None);
        assert_eq!(counted_generation("\\loader\\entries\\windows+1.conf"), None);
        assert_eq!(counted_generation(""), None);
    }

    #[test]
    fn updating_is_said_only_for_a_new_namios() {
        assert_eq!(updating_message(Some("0.26.1"), Some("0.26.0")).as_deref(), Some("Updating to namiOS 0.26.1"));
        assert_eq!(updating_message(Some("0.26.1"), None).as_deref(), Some("Updating to namiOS 0.26.1"));
        assert_eq!(updating_message(Some("0.26.1"), Some("0.26.1")), None);
        assert_eq!(updating_message(None, Some("0.26.0")), None);
    }

    #[test]
    fn going_back_says_which_by_its_namios_or_its_number() {
        assert_eq!(going_back_message(5, Some("0.26.1"), 4, Some("0.26.0")), "namiOS 0.26.1 couldn't start. Going back to 0.26.0…");
        assert_eq!(going_back_message(5, Some("0.26.1"), 4, None), "namiOS version 5 couldn't start. Going back to version 4…");
        assert_eq!(going_back_message(5, Some("0.26.1"), 4, Some("0.26.1")), "namiOS version 5 couldn't start. Going back to version 4…");
        assert_eq!(going_back_message(5, None, 3, None), "namiOS version 5 couldn't start. Going back to version 3…");
    }

    #[test]
    fn going_back_is_to_the_newest_before_that_starts() {
        use super::super::system::boot_menu::Entry;
        let e = |g: u64, tries: Option<u32>| Entry { generation: g, path: PathBuf::new(), prefix: "nami".into(), tries_left: tries };
        assert_eq!(going_back_to(&[e(6, Some(0)), e(5, Some(0)), e(4, None), e(3, None)], 6), Some(4));
        assert_eq!(going_back_to(&[e(6, Some(0)), e(5, Some(1)), e(4, None)], 6), Some(5));
        assert_eq!(going_back_to(&[e(6, Some(0))], 6), None);
    }

    #[test]
    fn a_versions_namios_is_read_from_it() {
        let root = std::env::temp_dir().join(format!("nami-boot-message-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sys = |g: u64| super::super::system::os_dir(&root).join(format!("system-{g}"));
        for g in [3, 4, 5] {
            std::fs::create_dir_all(sys(g)).unwrap();
        }
        std::fs::write(sys(4).join("nami-version"), "0.26.0\n").unwrap();
        std::fs::write(sys(5).join("nami-version"), "not a version, $(rm -rf /)\n").unwrap();
        let (three, four, five) = (nami_version_of(&root, 3), nami_version_of(&root, 4), nami_version_of(&root, 5));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((three, four.as_deref(), five), (None, Some("0.26.0"), None));
    }

    #[test]
    fn drawn_is_said_by_the_login_screen() {
        assert!(drawn("face=list\nperson=\nat=ada\ndrawn=yes\n", true));
        assert!(drawn("face=in\ndrawn=yes\n", true));
        assert!(!drawn("face=list\nperson=\n", true));
        assert!(!drawn("face=starting\nperson=\n", true));
        assert!(!drawn("", true));
        assert!(drawn("face=list\nperson=\n", false));
        assert!(drawn("face=setup\npage=language\n", false));
        assert!(!drawn("face=starting\nperson=\n", false));
        assert!(!drawn("", false));
    }

    #[test]
    fn a_persons_desktop_counts_the_login_screens_doesnt() {
        let s = |class: &str, ty: &str, service: &str| format!("# This is private data. Do not parse.\nUID=1000\nUSER=ada\nACTIVE=1\nSTATE=active\nTYPE={ty}\nCLASS={class}\nSEAT=seat0\nSERVICE={service}\n");
        assert_eq!(desktop_session(&s("user", "wayland", "namios-greeter")).as_deref(), Some("ada"));
        assert_eq!(desktop_session(&s("user", "tty", "greetd")).as_deref(), Some("ada"));
        assert_eq!(desktop_session(&s("greeter", "wayland", "greetd")), None);
        assert_eq!(desktop_session(&s("user", "tty", "login")), None);
        assert_eq!(desktop_session(&s("user", "tty", "sshd")), None);
        assert_eq!(desktop_session(&s("user", "wayland", "namios-greeter").replace("STATE=active", "STATE=closing")), None);
    }

    #[test]
    fn the_greeters_id_is_found() {
        let passwd = "root:x:0:0::/root:/bin/sh\ngreeter:x:977:977:namiOS's login screen:/var/lib/namios-greeter:/bin/sh\nada:x:1000:100::/home/ada:/bin/sh\n";
        assert_eq!(uid_of(passwd, "greeter"), Some(977));
        assert_eq!(uid_of(passwd, "nobody"), None);
    }
}
