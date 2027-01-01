//! Security checks on namiOS's packages as written: passwordless actions, firewall rules,
//! device access.

use std::path::Path;

fn example(rel: &str) -> &'static str {
    crate::new::EXAMPLES.iter().find(|(r, _)| *r == rel).and_then(|(_, b)| std::str::from_utf8(b).ok()).unwrap_or_else(|| panic!("no {rel}"))
}

fn package(name: &str) -> serde_yaml::Value {
    crate::lang::read(example(&format!("packages/{name}/package.nami"))).unwrap()
}

/// As written on the computer.
fn file(name: &str, path: &str) -> String {
    let p = package(name);
    let f = &p["files"][path];
    f.as_str().or_else(|| f["content"].as_str()).unwrap_or_else(|| panic!("{name}: no {path}")).to_string()
}

fn scratch(what: &str) -> std::path::PathBuf {
    let t = std::env::temp_dir().join(format!("nami-pkg-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    std::fs::create_dir_all(t.join("bin")).unwrap();
    t
}

fn script(bin: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(bin.join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Someone's own niri config that includes the system's reads the window mode too; one that only
/// mentions it, or includes itself, doesn't.
#[test]
fn window_modes_with_ones_own_niri_config() {
    let t = scratch("windows");
    let all = file("namios-windows", "/etc/namios/windows");
    let reads = &all[all.find("reads() {").unwrap()..all.find("\napply() {").unwrap()];
    let state = t.join(".local/state/nami/windows.kdl");
    let (own, system) = (t.join("config.kdl"), t.join("system.kdl"));
    std::fs::write(&system, "input {\n}\ninclude optional=true \"~/.local/state/nami/windows.kdl\"\n").unwrap();
    let ok = |text: &str| {
        std::fs::write(&own, text).unwrap();
        let test = format!("PATH=$PATH:/run/current-system/sw/bin; set -u; state={}; {reads}\nreads {} 0", state.display(), own.display());
        std::process::Command::new("sh").arg("-c").arg(test).env("HOME", &t).status().unwrap().success()
    };
    assert!(ok("include optional=true \"~/.local/state/nami/windows.kdl\"\n"));
    assert!(ok(&format!("binds {{\n}}\n  include \"{}\"\n", system.display())));
    assert!(ok("include \"none.kdl\"\ninclude \"system.kdl\"\ninclude \"none.kdl\"\n"));
    assert!(!ok("// include \"~/.local/state/nami/windows.kdl\"\n/-include \"system.kdl\"\n// nami/windows.kdl\n"));
    assert!(!ok("include \"config.kdl\"\n"));
    assert!(!ok(""));
    std::fs::remove_dir_all(&t).unwrap();
}

/// Nothing is let in by source port alone (the sender picks it), only replies; the hotspot
/// stays on its own network.
#[test]
fn the_firewall_lets_nothing_in_by_its_source_port() {
    let t = scratch("firewall");
    std::fs::write(t.join("firewall.sh"), file("firewall", "/etc/firewall/firewall.sh")).unwrap();
    std::fs::write(t.join("firewall.conf"), "on = true\n[allow]\nSSH = tcp 22\n").unwrap();
    let out = std::process::Command::new("sh")
        .arg(t.join("firewall.sh"))
        .arg("print")
        .env("FIREWALL_CONF", t.join("firewall.conf"))
        .env("FIREWALL_DIR", t.join("none"))
        .env("FIREWALL_NOW", t.join("none"))
        .output()
        .unwrap();
    let rules = String::from_utf8_lossy(&out.stdout).into_owned();
    std::fs::remove_dir_all(&t).unwrap();
    assert!(rules.contains("tcp dport 22 accept"), "{rules}");
    for l in rules.lines().filter(|l| l.contains(" accept") && l.contains("sport")) {
        assert!(l.contains("dport"), "let in by its source port alone: {l}");
    }
    assert!(rules.contains("add @asked { udp sport }") && rules.contains("udp dport @asked accept"), "{rules}");
    for l in rules.lines().filter(|l| l.contains("hotspot")) {
        assert!(l.contains("10.42.0.0/16"), "the hotspot's rule for any network: {l}");
    }
}

/// Joining Wi-Fi is everyone's; hostname, DNS for everyone and the like stay admin-only.
#[test]
fn everyone_joins_wifi_and_nothing_more() {
    let rules = file("graphical-base", "/etc/polkit-1/rules.d/20-desktop.rules");
    let everyone = rules.lines().find(|l| l.contains("isInGroup(\"networkmanager\")")).unwrap();
    assert!(everyone.contains("action.id == \"org.freedesktop.NetworkManager.settings.modify.system\"") && !everyone.contains("indexOf"), "{everyone}");
    let admins = rules.find("isInGroup(\"wheel\")").unwrap();
    assert!(rules.find("id.indexOf(\"org.freedesktop.NetworkManager.\")").unwrap() > admins, "{rules}");
}

/// Never an empty password from the network; the port open only while sharing is on.
#[test]
fn screen_sharing_asks_a_real_password_and_opens_its_port_while_on() {
    let p = package("namios-screen-sharing");
    let pam = p["login"]["wayvnc"].as_str().unwrap();
    assert!(pam.contains("pam_unix.so") && !pam.contains("nullok") && pam != "password", "{pam}");
    assert!(p["files"]["/etc/firewall/allow.d/screen-sharing.conf"].is_null(), "5900 open always");
    let unit = file("namios-screen-sharing", "/etc/systemd/user/nami-screen-sharing.service");
    // Each person's own port unit: one stopping never closes another's; never a loop of starts.
    assert!(unit.contains("start --no-ask-password nami-screen-sharing-port@%u.service") && unit.contains("stop --no-ask-password nami-screen-sharing-port@%u.service"), "{unit}");
    assert!(unit.contains("StartLimitBurst=") && !unit.contains("StartLimitIntervalSec=0") && unit.contains("RestartPreventExitStatus=3"), "{unit}");
    let port = file("namios-screen-sharing", "/etc/systemd/system/nami-screen-sharing-port@.service");
    assert!(port.contains("Screen Sharing = tcp 5900") && port.contains("screen-sharing-%i.conf"), "{port}");
    let script = file("namios-screen-sharing", "/etc/namios/screen-sharing");
    assert!(script.contains("unix_chkpwd \"$(id -un)\" nullok") && script.contains("sport = :5900"), "{script}");
    assert!(pam.contains("pam_faildelay.so delay="), "{pam}");
    let receiving = file("namios-shell", "/etc/systemd/user/nami-receiving.service");
    assert!(receiving.contains("nami-receiving-port@%u.service") && receiving.contains("StartLimitBurst="), "{receiving}");
    for (of, rules, unit) in [("namios-screen-sharing", "20-namios-screen-sharing.rules", "nami-screen-sharing-port"), ("namios-shell", "20-namios-receiving.rules", "nami-receiving-port")] {
        let r = file(of, &format!("/etc/polkit-1/rules.d/{rules}"));
        assert!(r.contains(&format!("\"{unit}@\" + subject.user + \".service\"")) && r.contains("(verb == \"start\" || verb == \"stop\") && subject.local && subject.active") && !r.contains("verb == \"stop\" ||"), "{r}");
    }
}

/// The lock screen's right password opens the keyring again (locked by an app or a timeout); a
/// wrong one stops at pam_unix, never tried on the keyring. The login screen has no X11, and no
/// portal to start.
#[test]
fn the_lock_screen_opens_the_keyring_with_the_right_password_only() {
    let p = package("namios-shell");
    let lock = p["login"]["namios-lock"].as_str().unwrap();
    let unix = lock.find("auth requisite /run/current-system/sw/lib/security/pam_unix.so").expect(lock);
    let keyring = lock.find("auth optional /run/current-system/sw/lib/security/pam_gnome_keyring.so").expect(lock);
    assert!(unix < keyring, "{lock}");
    let greeter = package("namios-greeter");
    let start = greeter["files"]["/etc/namios/greeter/start.sh"].as_str().unwrap();
    assert!(start.contains("GPUI_NO_DESKTOP_PORTAL=1"), "{start}");
    let niri = greeter["files"]["/etc/namios/greeter/niri.kdl"].as_str().unwrap();
    assert!(niri.contains("xwayland-satellite {\n    off\n}"), "{niri}");
}

/// Graphics cards' I2C buses for the person at the computer; not every bus (SMBus) for everyone.
#[test]
fn only_the_screens_i2c_buses_and_only_for_whoever_is_there() {
    let p = package("namios-screens");
    assert!(p["groups"]["i2c"].is_null(), "i2c for everyone");
    let rule = file("namios-screens", "/etc/udev/rules.d/60-nami-i2c.rules");
    assert!(rule.contains("ATTRS{class}==\"0x03*\"") && rule.contains("TAG+=\"uaccess\"") && !rule.contains("GROUP=") && !rule.contains("MODE="), "{rule}");
}

#[test]
fn polkit_rules_for_whoever_is_at_the_computer() {
    let gamemode = file("gamemode", "/etc/polkit-1/rules.d/50-gamemode.rules");
    assert!(gamemode.contains("subject.local && subject.active"), "{gamemode}");
    let greeter = file("namios-greeter", "/etc/polkit-1/rules.d/20-namios-greeter-wifi.rules");
    assert!(greeter.contains("polkit.spawn") && greeter.contains("/etc/passwd") && greeter.contains("NOT_HANDLED"), "{greeter}");
    assert!(file("base", "/etc/systemd/system/nami-update.service").contains("PrivateTmp=true"));
}

/// Only the configured disk (by UUID), mounted noexec where only root reaches.
#[cfg(target_os = "linux")]
#[test]
fn the_backup_disk_is_the_one_set_up_and_nothing_on_it_runs() {
    let script_text = example("packages/backup/src/nami-backup");
    let start = script_text.find("# A setting before any [section]").unwrap();
    let end = script_text.find("# The days there are").unwrap();
    let t = scratch("backup");
    let bin = t.join("bin");
    // Two disks labelled Backups: the configured one (aaaa) and another (bbbb).
    script(&bin, "blkid", "case \"$1 $2\" in '-L Backups') echo /dev/sdz1;; '-U aaaa') exit 2;; '-U bbbb') echo /dev/sdz1;; '-s UUID') echo bbbb;; *) exit 2;; esac");
    script(&bin, "mount", "echo \"mounted $*\"");
    script(&bin, "mountpoint", "exit 1");
    let run = |conf: &str| {
        std::fs::write(t.join("conf"), conf).unwrap();
        let out = std::process::Command::new("timeout")
            .args(["20", "/bin/sh", "-c"])
            .arg(format!("conf={0}/conf state={0}/state run={0}/run host=h\nto=$(get to)\n{1}\nif reach; then echo \"first=$first\"; ls -ld $run | cut -c1-10; else echo \"why: $why\"; fi", t.display(), &script_text[start..end]))
            .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
    };
    std::fs::create_dir_all(t.join("state")).unwrap();
    // First backup: found by label, its UUID noted.
    let out = run("to = disk:Backups\n");
    assert!(out.contains("mounted -o nosuid,nodev,noexec /dev/sdz1") && out.contains("first=bbbb") && out.contains("drwx------"), "{out}");
    // After that, another disk with the same label is refused.
    std::fs::write(t.join("state/disk-uuid"), "aaaa\n").unwrap();
    let out = run("to = disk:Backups\n");
    assert!(out.contains("isn't the one the backups are on") && !out.contains("mounted"), "{out}");
    let out = run("to = disk:Backups\ndisk-uuid = bbbb\n");
    assert!(out.contains("mounted -o nosuid,nodev,noexec /dev/sdz1") && out.contains("first=\n"), "{out}");
    std::fs::remove_dir_all(&t).unwrap();
}
