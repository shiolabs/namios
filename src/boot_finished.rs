//! Show the boot menu after a start that didn't finish (`nami boot-finished`, every start but
//! the ISO's). `--arm` sets systemd-boot's one-shot menu timeout before the login screen; once
//! the login screen draws or a desktop is up, the timeout is removed. A start that freezes or
//! loses power therefore shows the menu next time; the default entry is left alone.
//! Only when systemd-boot started us and supports the one-shot timeout.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{ensure, Context, Result};

/// The Boot Loader Interface's GUID.
const LOADER_GUID: &str = "4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";

/// systemd-boot reads it once, then deletes it.
const ONE_SHOT: &str = "LoaderConfigTimeoutOneShot";

pub const SECONDS: u32 = 10;

/// EFI_LOADER_FEATURE_CONFIG_TIMEOUT_ONE_SHOT.
const FEATURE_TIMEOUT_ONE_SHOT: u64 = 1 << 1;

fn var(root: &Path, name: &str) -> PathBuf {
    root.join(format!("sys/firmware/efi/efivars/{name}-{LOADER_GUID}"))
}

/// Attributes (non-volatile, boot and runtime access), then UTF-16LE seconds with NUL, as
/// bootctl writes it.
pub fn timeout_bytes(seconds: u32) -> Vec<u8> {
    let mut b = 7u32.to_le_bytes().to_vec();
    for u in seconds.to_string().encode_utf16().chain([0]) {
        b.extend(u.to_le_bytes());
    }
    b
}

/// LoaderFeatures: 4 bytes of attributes, then a 64-bit mask.
pub fn reads_one_shot(features: &[u8]) -> bool {
    features.get(4..12).and_then(|b| b.try_into().ok()).is_some_and(|b: [u8; 8]| u64::from_le_bytes(b) & FEATURE_TIMEOUT_ONE_SHOT != 0)
}

/// `tray.live` or `tray.live=...`.
pub fn live(cmdline: &str) -> bool {
    cmdline.split_whitespace().any(|a| a == "tray.live" || a.starts_with("tray.live="))
}

/// From the command line and systemd-boot's LoaderInfo and LoaderFeatures (None: absent).
/// Err: why not.
pub fn should_arm(cmdline: &str, loader_info: bool, features: Option<&[u8]>) -> std::result::Result<(), &'static str> {
    if live(cmdline) {
        return Err("the ISO's session has no versions to go back to");
    }
    if !loader_info {
        return Err("systemd-boot didn't start this (no boot menu)");
    }
    if !features.is_some_and(reads_one_shot) {
        return Err("this systemd-boot doesn't take a one-shot menu timeout");
    }
    Ok(())
}

/// It handles the variable's immutable flag; None at another root (tests).
fn bootctl(root: &Path) -> Option<PathBuf> {
    (root == Path::new("/")).then(|| ["run/current-system/sw/bin/bootctl", "run/booted-system/sw/bin/bootctl"].iter().map(|p| root.join(p)).find(|p| p.exists()))?
}

/// efivarfs makes unknown variables immutable; clear FS_IMMUTABLE_FL first.
fn mutable(file: &Path) {
    use std::os::unix::io::AsRawFd;
    const GET: libc::c_ulong = 0x8008_6601;
    const SET: libc::c_ulong = 0x4008_6602;
    const IMMUTABLE: libc::c_long = 0x10;
    let Ok(f) = std::fs::File::open(file) else { return };
    let mut flags: libc::c_long = 0;
    unsafe {
        if libc::ioctl(f.as_raw_fd(), GET as _, &mut flags as *mut libc::c_long) == 0 && flags & IMMUTABLE != 0 {
            flags &= !IMMUTABLE;
            libc::ioctl(f.as_raw_fd(), SET as _, &flags as *const libc::c_long);
        }
    }
}

/// None removes it.
fn set(root: &Path, seconds: Option<u32>) -> Result<()> {
    if let Some(bootctl) = bootctl(root) {
        let value = seconds.map_or_else(String::new, |s| s.to_string());
        let out = std::process::Command::new(&bootctl).args(["set-timeout-oneshot", &value]).output().with_context(|| format!("running {}", bootctl.display()))?;
        ensure!(out.status.success(), "bootctl set-timeout-oneshot {value:?}: {}", String::from_utf8_lossy(&out.stderr).trim());
        return Ok(());
    }
    let file = var(root, ONE_SHOT);
    mutable(&file);
    match seconds {
        Some(s) => std::fs::write(&file, timeout_bytes(s)).with_context(|| format!("writing {}", file.display())),
        None => match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| format!("removing {}", file.display())),
            _ => Ok(()),
        },
    }
}

/// Never an error: the start goes on regardless.
pub fn arm(root: &Path) -> String {
    let cmdline = std::fs::read_to_string(root.join("proc/cmdline")).unwrap_or_default();
    let features = std::fs::read(var(root, "LoaderFeatures")).ok();
    if let Err(why) = should_arm(&cmdline, var(root, "LoaderInfo").exists(), features.as_deref()) {
        return format!("{why}: nothing to do");
    }
    match set(root, Some(SECONDS)) {
        Ok(()) => format!("the boot menu shows for {SECONDS} seconds at the next start, unless this one comes up to the login screen"),
        Err(e) => format!("couldn't ask for the boot menu at the next start: {e:#}"),
    }
}

/// The reason, if finished.
fn finished(root: &Path, state: Option<&Path>, marked: bool) -> Option<String> {
    if state.and_then(|s| std::fs::read_to_string(s).ok()).is_some_and(|t| super::login_check::drawn(&t, marked)) {
        return Some("the login screen is up".into());
    }
    super::login_check::someone_at_a_desktop(root).map(|who| format!("{who} is at their desktop"))
}

/// Waits without a time limit; nothing to wait for if no timeout is set.
pub fn run(root: &Path) -> Result<()> {
    // The variable is in efivarfs either way.
    if !var(root, ONE_SHOT).exists() {
        println!("the boot menu isn't asked for at the next start: nothing to wait for");
        return Ok(());
    }
    let uid = super::login_check::uid_of(&std::fs::read_to_string(root.join("etc/passwd")).unwrap_or_default(), "greeter");
    let state = uid.map(|u| root.join(format!("run/user/{u}/nami-greeter")));
    let marked = super::login_check::says_drawn(&root.join("run/current-system/sw/bin/nami-desktop"));
    let start = Instant::now();
    let what = loop {
        if let Some(what) = finished(root, state.as_deref(), marked) {
            break what;
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    set(root, None).context("taking back the boot menu at the next start")?;
    println!("{what} after {:.1}s: this start finished, so the next one doesn't show the boot menu", start.elapsed().as_secs_f64());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timeout_is_written_as_bootctl_writes_it() {
        assert_eq!(timeout_bytes(10), [7, 0, 0, 0, b'1', 0, b'0', 0, 0, 0]);
        assert_eq!(timeout_bytes(5), [7, 0, 0, 0, b'5', 0, 0, 0]);
    }

    #[test]
    fn only_a_systemd_boot_that_reads_it_is_asked() {
        let features = |mask: u64| [vec![6, 0, 0, 0], mask.to_le_bytes().to_vec()].concat();
        // systemd 25x: every feature bit up to 13.
        assert!(reads_one_shot(&features(0x3fff)));
        assert!(reads_one_shot(&features(1 << 1)));
        assert!(!reads_one_shot(&features(1)));
        assert!(!reads_one_shot(&[6, 0, 0, 0, 2]));
        assert!(!reads_one_shot(&[]));
        let ok = features(0x3fff);
        assert_eq!(should_arm("initrd=x quiet", true, Some(&ok)), Ok(()));
        assert!(should_arm("quiet tray.live", true, Some(&ok)).is_err());
        assert!(should_arm("quiet tray.live=1", true, Some(&ok)).is_err());
        assert_eq!(should_arm("tray.lively quiet", true, Some(&ok)), Ok(()));
        // A VM started from its kernel.
        assert!(should_arm("quiet", false, None).unwrap_err().contains("systemd-boot didn't start"));
        assert!(should_arm("quiet", true, Some(&features(1))).unwrap_err().contains("one-shot"));
        assert!(should_arm("quiet", true, None).is_err());
    }

    fn computer(name: &str, cmdline: &str, systemd_boot: bool) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nami-boot-finished-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("proc")).unwrap();
        std::fs::create_dir_all(root.join("sys/firmware/efi/efivars")).unwrap();
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::create_dir_all(root.join("run/user/977")).unwrap();
        std::fs::write(root.join("proc/cmdline"), cmdline).unwrap();
        std::fs::write(root.join("etc/passwd"), "root:x:0:0::/root:/bin/sh\ngreeter:x:977:977::/var/lib/namios-greeter:/bin/sh\n").unwrap();
        if systemd_boot {
            std::fs::write(var(&root, "LoaderInfo"), b"\x06\0\0\0s\0").unwrap();
            std::fs::write(var(&root, "LoaderFeatures"), [vec![6, 0, 0, 0], 0x3fffu64.to_le_bytes().to_vec()].concat()).unwrap();
        }
        root
    }

    #[test]
    fn a_start_asks_for_the_menu_and_takes_it_back_once_the_login_screen_draws() {
        let root = computer("normal", "quiet", true);
        let said = arm(&root);
        let armed = std::fs::read(var(&root, ONE_SHOT)).ok();
        // The greeter's face is trusted without nami-desktop here.
        std::fs::write(root.join("run/user/977/nami-greeter"), "face=list\nperson=\ndrawn=yes\n").unwrap();
        run(&root).unwrap();
        let after = var(&root, ONE_SHOT).exists();
        run(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("shows for 10 seconds"), "{said}");
        assert_eq!(armed, Some(timeout_bytes(10)));
        assert!(!after, "taken back");
    }

    #[test]
    fn a_desktop_up_finishes_it_too() {
        let root = computer("desktop", "quiet", true);
        arm(&root);
        std::fs::create_dir_all(root.join("run/systemd/sessions")).unwrap();
        std::fs::write(root.join("run/systemd/sessions/2"), "UID=1000\nUSER=ada\nSTATE=active\nTYPE=wayland\nCLASS=user\nSERVICE=greetd\n").unwrap();
        run(&root).unwrap();
        let after = var(&root, ONE_SHOT).exists();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!after);
    }

    #[test]
    fn the_iso_and_a_start_without_systemd_boot_are_left_alone() {
        for (name, cmdline, systemd_boot) in [("live", "quiet tray.live=1", true), ("kernel", "quiet tray.store=/dev/vdb", false)] {
            let root = computer(name, cmdline, systemd_boot);
            let said = arm(&root);
            let armed = var(&root, ONE_SHOT).exists();
            // Nothing set, so it doesn't wait for a login screen.
            run(&root).unwrap();
            std::fs::remove_dir_all(&root).unwrap();
            assert!(said.contains("nothing to do"), "{said}");
            assert!(!armed, "{name}");
        }
    }
}
