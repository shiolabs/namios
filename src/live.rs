//! The ISO's live session, made by `nami live-start` (namios-live.service, before the login
//! screen): a passwordless `namios` user logged in at once, allowed anything (sudo, polkit),
//! with a uid past the computer's people so `nami os-users` leaves it alone; Install namiOS
//! opens by itself; a drop-in on a USB drive is copied to /run/nami-live/drop-in.
//! Only USB and removable drives are read; internal disks are untouched until an install.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Left by the initrd: the ISO, its root, the overlay, and the source device.
pub const DIR: &str = "nami/live";
pub const RUN: &str = "run/nami-live";
/// `system.nami.yaml`, `<login>/user.nami.yaml`, and where they were found.
pub const DROP_IN: &str = "run/nami-live/drop-in";
pub const LOGIN: &str = "namios";
const UID: u32 = 60100;
/// Only those the computer has.
const GROUPS: &[&str] = &["wheel", "audio", "video", "input", "lpadmin", "networkmanager"];

/// The initrd moved the squashfs root here.
pub fn is_live(root: &Path) -> bool {
    root.join(DIR).join("root/nami").is_dir() && std::fs::read_to_string(root.join("proc/cmdline")).is_ok_and(|c| c.split_whitespace().any(|a| a.starts_with("tray.live=")))
}

/// What gets installed.
pub fn lower(root: &Path) -> PathBuf {
    root.join(DIR).join("root")
}

/// Bytes (iso::ROOT_SIZE).
pub fn root_size(root: &Path) -> Option<u64> {
    std::fs::read_to_string(root.join(DIR).join("iso").join(super::iso::ROOT_SIZE)).ok()?.trim().parse().ok()
}

/// Never offered as an install target.
pub fn medium_disk(root: &Path) -> Option<String> {
    let dev = std::fs::read_to_string(root.join(DIR).join("medium")).ok()?;
    let real = std::fs::canonicalize(dev.trim()).ok()?;
    let name = real.file_name()?.to_string_lossy().into_owned();
    // For a partition (USB drive, Ventoy), its disk.
    match std::fs::canonicalize(format!("/sys/class/block/{name}/..")) {
        Ok(up) if Path::new(&format!("/sys/class/block/{name}/partition")).exists() => Some(up.file_name()?.to_string_lossy().into_owned()),
        _ => Some(name),
    }
}

pub fn start(root: &Path) -> Result<()> {
    anyhow::ensure!(is_live(root), "nami live-start: this isn't namiOS started from its ISO");
    person(root)?;
    login_screen(root)?;
    let run = root.join(RUN);
    std::fs::create_dir_all(&run)?;
    // Hide the ISO's boot partition in Files; its NAMIOS drive stays.
    let rules = root.join("run/udev/rules.d");
    std::fs::create_dir_all(&rules)?;
    std::fs::write(rules.join("90-namios-live.rules"), format!("ENV{{ID_FS_LABEL}}==\"{}\", ENV{{UDISKS_IGNORE}}=\"1\"\n", super::iso::ESP_LABEL))?;
    let _ = super::install::tool("udevadm").args(["trigger", "--subsystem-match=block"]).status();
    match super::drop_in::from_usb_drives(&run.join("look"), &root.join(DROP_IN)) {
        Ok(Some(from)) => println!("a computer to install, from {from}"),
        Ok(None) => {}
        Err(e) => eprintln!("looking for a system.nami.yaml on the USB drives: {e:#}"),
    }
    Ok(())
}

fn person(root: &Path) -> Result<()> {
    let etc = root.join("etc");
    let read = |f: &str| std::fs::read_to_string(etc.join(f)).unwrap_or_default();
    let write = |f: &str, text: String, mode: u32| -> Result<()> {
        let tmp = etc.join(format!(".{f}.nami"));
        std::fs::write(&tmp, text)?;
        std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
        std::fs::rename(&tmp, etc.join(f)).with_context(|| format!("writing /etc/{f}"))
    };
    let is_them = |l: &&str| l.split(':').next() == Some(LOGIN);
    let home = format!("/home/{LOGIN}");
    let passwd = read("passwd");
    if !passwd.lines().any(|l| is_them(&l)) {
        write("passwd", format!("{passwd}{LOGIN}:x:{UID}:100:namiOS:{home}:/run/current-system/sw/bin/bash\n"), 0o644)?;
        // No password: the screen doesn't lock.
        write("shadow", format!("{}{LOGIN}::1::::::\n", read("shadow")), 0o600)?;
    }
    let group: String = read("group")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            if f.len() == 4 && GROUPS.contains(&f[0]) && !f[3].split(',').any(|m| m == LOGIN) {
                let members = if f[3].is_empty() { LOGIN.to_string() } else { format!("{},{LOGIN}", f[3]) };
                format!("{}:{}:{}:{members}\n", f[0], f[1], f[2])
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    if group != read("group") {
        write("group", group, 0o644)?;
    }
    // Nothing persists, so no password.
    std::fs::create_dir_all(etc.join("sudoers.d"))?;
    std::fs::write(etc.join("sudoers.d/namios-live"), format!("{LOGIN} ALL=(ALL:ALL) NOPASSWD: ALL\n"))?;
    std::fs::set_permissions(etc.join("sudoers.d/namios-live"), std::os::unix::fs::PermissionsExt::from_mode(0o440))?;
    std::fs::create_dir_all(etc.join("polkit-1/rules.d"))?;
    std::fs::write(etc.join("polkit-1/rules.d/10-namios-live.rules"), format!("// namiOS from its ISO: its session may do anything, as on any live system.\npolkit.addRule(function(action, subject) {{\n  if (subject.user == \"{LOGIN}\") {{\n    return polkit.Result.YES;\n  }}\n}});\n"))?;

    let h = root.join(home.trim_start_matches('/'));
    let files: [(&str, String); 5] = [
        ("user.nami.yaml", "# namiOS from its ISO: nothing here stays.\nnamios:\n  dock:\n    pinned: [namios-install, nami-gui, nami-apps, firefox, org.gnome.Nautilus, com.mitchellh.ghostty]\n  power:\n    lock-with-screen: false\n    lock-on-sleep: false\n".to_string()),
        (".local/share/applications/namios-install.desktop", DESKTOP_FILE.to_string()),
        // The welcome's tour, ending in Try or Install; windows floating, as for new people.
        (".config/systemd/user/namios-install.service", "[Unit]\nDescription=Welcome to namiOS: try it or install it\nAfter=graphical-session.target\nPartOf=graphical-session.target\n[Service]\nExecStartPre=-/etc/namios/windows floating\nExecStart=/run/current-system/sw/bin/nami-gui --welcome\nKillMode=process\n[Install]\nWantedBy=graphical-session.target\n".to_string()),
        (".local/state/nami/welcomed", String::new()),
        // This version is the one they start with: no What's New.
        (".local/state/nami/whats-new-seen", format!("{}\n", env!("CARGO_PKG_VERSION"))),
    ];
    for (rel, text) in files {
        let f = h.join(rel);
        if f.exists() {
            continue;
        }
        std::fs::create_dir_all(f.parent().unwrap())?;
        std::fs::write(&f, text)?;
    }
    let wants = h.join(".config/systemd/user/graphical-session.target.wants/namios-install.service");
    std::fs::create_dir_all(wants.parent().unwrap())?;
    if std::fs::symlink_metadata(&wants).is_err() {
        std::os::unix::fs::symlink("../namios-install.service", &wants)?;
    }
    let status = super::install::tool("chown").arg("-R").arg(format!("{UID}:100")).arg(&h).status().context("running chown")?;
    anyhow::ensure!(status.success(), "chown {}", h.display());
    std::fs::set_permissions(&h, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

const DESKTOP_FILE: &str = "[Desktop Entry]
Type=Application
Name=Install namiOS
Comment=Put namiOS on this computer's disk
Exec=nami-gui --install-namios
Icon=nami
StartupWMClass=namios-install
Categories=System;
";

/// greetd's initial_session; applies leave this file alone.
fn login_screen(root: &Path) -> Result<()> {
    let f = root.join("etc/greetd/config.toml");
    let text = std::fs::read_to_string(&f).unwrap_or_default();
    if text.contains("[initial_session]") {
        return Ok(());
    }
    let session = format!("\n[initial_session]\nuser = \"{LOGIN}\"\ncommand = \"/run/current-system/sw/bin/env XDG_SESSION_TYPE=wayland /run/current-system/sw/bin/systemd-cat -t niri-session /run/current-system/sw/bin/niri-session\"\n");
    let tmp = f.with_extension("nami-new");
    std::fs::write(&tmp, text + &session)?;
    std::fs::rename(&tmp, &f)?;
    Ok(())
}
