//! A `namios` folder on a drive: `system.nami.yaml`, per-person `<login>/user.nami.yaml` (or
//! `user.nami.yaml` for the first person), or `source` (a config repo address). The ISO's
//! session installs it (live.rs, install.rs); a USB drive's first start applies it (seed.rs),
//! boot partition first. Only USB and removable drives are read, read-only.

use std::path::{Path, PathBuf};

use anyhow::{ensure, Result};

use super::seed::{COMPUTER, SOURCE, USER};

pub const DIR: &str = "namios";
/// The source drive's label, for the window.
pub const FROM: &str = "from";
/// The small FAT drive on namiOS's ISO and images, visible on Windows and macOS.
pub const DRIVE_LABEL: &str = "NAMIOS";
pub const DRIVE_SIZE: u64 = 16 << 20;
const MOST: u64 = 1 << 20;

/// Windows line endings in the readme.
pub fn readme(stage: &Path) -> Result<()> {
    std::fs::create_dir_all(stage.join(DIR))?;
    std::fs::write(stage.join(DIR).join("README.txt"), README.replace('\n', "\r\n"))?;
    Ok(())
}

const README: &str = "Put your system.nami.yaml in this folder, and namiOS becomes that computer: its apps
and settings, as the file says. Each person's own file goes in a folder of their
login name: namios/ada/user.nami.yaml.

Then start the computer from this drive.
";

/// Any case: FAT names as Windows and macOS write them.
fn named(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map(|e| e.path())
}

/// Older names (system.nami, computer.nami) too, in any case.
fn nami_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let names = crate::oldnames::spellings(name);
    let names = if names.is_empty() { vec![name.to_string()] } else { names };
    names.iter().find_map(|n| named(dir, n).filter(|f| f.is_file()))
}

fn small(f: &Path) -> bool {
    std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.len() <= MOST)
}

/// As `nami first-person` takes them.
fn is_login(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_') && name.len() <= 32 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Into `to`, made anew and laid out as on the drive. False: none, or empty.
pub fn take(top: &Path, to: &Path) -> Result<bool> {
    match named(top, DIR).filter(|d| d.is_dir()) {
        Some(dir) => take_dir(&dir, to),
        None => Ok(false),
    }
}

pub fn take_dir(dir: &Path, to: &Path) -> Result<bool> {
    let mut files: Vec<(PathBuf, PathBuf)> = Vec::new();
    for name in [COMPUTER, USER, SOURCE] {
        // Older names (system.nami, computer.nami) are copied as system.nami.yaml.
        let found = nami_file(dir, name);
        if let Some(f) = found {
            ensure!(small(&f), "{}: not a file of up to 1 MB", f.display());
            files.push((f, PathBuf::from(name)));
        }
    }
    for e in std::fs::read_dir(dir)?.flatten() {
        let login = e.file_name().to_string_lossy().to_lowercase();
        if !is_login(&login) || !e.path().is_dir() {
            continue;
        }
        if let Some(f) = nami_file(&e.path(), USER).filter(|f| small(f)) {
            files.push((f, Path::new(&login).join(USER)));
        }
    }
    if files.is_empty() {
        return Ok(false);
    }
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::create_dir_all(to)?;
    for (from, rel) in files {
        if let Some(up) = rel.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(to.join(up))?;
        }
        std::fs::copy(&from, to.join(&rel))?;
    }
    Ok(true)
}

/// `<login>/` first, else the first person's `user.nami.yaml`, else the only one.
pub fn user_for(dir: &Path, login: &str) -> Option<String> {
    let read = |f: PathBuf| std::fs::read_to_string(f).ok().filter(|t| !t.trim().is_empty());
    let file = |d: PathBuf| crate::oldnames::find(&d.join(USER));
    if let Some(t) = read(file(dir.join(login))).or_else(|| read(file(dir.to_path_buf()))) {
        return Some(t);
    }
    let theirs: Vec<PathBuf> = logins(dir).into_iter().map(|l| file(dir.join(l))).collect();
    match &theirs[..] {
        [only] => read(only.clone()),
        _ => None,
    }
}

pub fn logins(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| crate::oldnames::is_file(&e.path().join(USER))).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    out.sort();
    out
}

/// FAT or exFAT only.
fn usb_file_systems() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir("/sys/block").into_iter().flatten().flatten() {
        let dir = e.path();
        let usb = std::fs::canonicalize(&dir).is_ok_and(|p| p.to_string_lossy().contains("/usb"));
        let removable = std::fs::read_to_string(dir.join("removable")).is_ok_and(|r| r.trim() == "1");
        if !(usb || removable) {
            continue;
        }
        let mut devs = vec![e.file_name().to_string_lossy().into_owned()];
        for p in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if p.path().join("partition").exists() {
                devs.push(p.file_name().to_string_lossy().into_owned());
            }
        }
        for d in devs {
            let dev = PathBuf::from("/dev").join(&d);
            let ty = super::install::tool("blkid").args(["-o", "value", "-s", "TYPE"]).arg(&dev).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            if ["vfat", "exfat"].contains(&ty.as_str()) {
                out.push((dev, ty));
            }
        }
    }
    out
}

/// Writes the drive's label (or device) to `to`/from. Each drive is mounted read-only at
/// `look` only while it's read.
pub fn from_usb_drives(look: &Path, to: &Path) -> Result<Option<String>> {
    // A slow USB drive's partitions may appear late.
    let _ = super::install::tool("udevadm").args(["settle", "-t", "10"]).status();
    std::fs::create_dir_all(look)?;
    let mut found = None;
    for (dev, ty) in usb_file_systems() {
        let mut m = super::install::tool("mount");
        m.args(["-t", &ty, "-o", "ro,nodev,nosuid,noexec"]).arg(&dev).arg(look);
        if super::install::run(m, "mount").is_err() {
            continue;
        }
        let took = take(look, to);
        let _ = super::install::run({ let mut c = super::install::tool("umount"); c.arg(look); c }, "umount");
        if took? {
            let label = super::install::tool("blkid").args(["-o", "value", "-s", "LABEL"]).arg(&dev).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            let from = if label.is_empty() { dev.display().to_string() } else { label };
            std::fs::write(to.join(FROM), format!("{from}\n"))?;
            found = Some(from);
            break;
        }
    }
    let _ = std::fs::remove_dir(look);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_on_the_drive_however_its_written() {
        let tmp = std::env::temp_dir().join(format!("nami-drop-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (top, to) = (tmp.join("drive"), tmp.join("taken"));
        std::fs::create_dir_all(&top).unwrap();
        assert!(!take(&top, &to).unwrap());
        std::fs::create_dir_all(top.join("NAMIOS/Ada")).unwrap();
        std::fs::write(top.join("NAMIOS/README.txt"), "hi").unwrap();
        assert!(!take(&top, &to).unwrap());
        std::fs::write(top.join("NAMIOS/Computer.nami"), "packages: [namios, gimp]\n").unwrap();
        std::fs::write(top.join("NAMIOS/Ada/user.nami.yaml"), "packages: [blender]\n").unwrap();
        std::fs::create_dir_all(top.join("NAMIOS/not a login")).unwrap();
        std::fs::write(top.join("NAMIOS/not a login/user.nami.yaml"), "x").unwrap();
        assert!(take(&top, &to).unwrap());
        assert_eq!(std::fs::read_to_string(to.join("system.nami.yaml")).unwrap(), "packages: [namios, gimp]\n");
        assert_eq!(std::fs::read_to_string(to.join("ada/user.nami.yaml")).unwrap(), "packages: [blender]\n");
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 2);
        assert_eq!(logins(&to), ["ada"]);
        // system.nami.yaml wins over the pre-0.19 Computer.nami.
        std::fs::write(top.join("NAMIOS/system.nami.yaml"), "packages: [namios, krita]\n").unwrap();
        assert!(take(&top, &to).unwrap());
        assert_eq!(std::fs::read_to_string(to.join("system.nami.yaml")).unwrap(), "packages: [namios, krita]\n");
        std::fs::remove_file(top.join("NAMIOS/system.nami.yaml")).unwrap();
        assert!(take(&top, &to).unwrap());
        assert_eq!(user_for(&to, "ada").as_deref(), Some("packages: [blender]\n"));
        assert_eq!(user_for(&to, "bob").as_deref(), Some("packages: [blender]\n"));
        std::fs::write(top.join("NAMIOS/user.nami.yaml"), "packages: [krita]\n").unwrap();
        std::fs::write(top.join("NAMIOS/source"), "github:ada/config/laptop\n").unwrap();
        assert!(take(&top, &to).unwrap());
        assert_eq!(user_for(&to, "ada").as_deref(), Some("packages: [blender]\n"));
        assert_eq!(user_for(&to, "bob").as_deref(), Some("packages: [krita]\n"));
        assert!(to.join("source").is_file());
        std::fs::write(top.join("NAMIOS/Computer.nami"), vec![b'x'; (MOST + 1) as usize]).unwrap();
        assert!(take(&top, &tmp.join("other")).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
