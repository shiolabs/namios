//! A seed: the files for a computer's first start (the `namios` folder, drop_in.rs), from the
//! boot partition or a USB drive. Taken at start into /var/lib/nami/seed (root only); the login
//! screen's setup reads /run/nami-seed/setup. After the first person, `nami seed-finish` applies
//! the seed's system.nami with their answers once there's a network, reporting progress in
//! /run/nami-seed/status. Older Installers' `nami-seed/` is still read; `namios/` wins.

use std::path::{Path, PathBuf};

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

use crate::config_edit::Op;

/// Written by older Installers.
pub const ON_BOOT: &str = "boot/nami-seed";
/// Written by Installers from before the rename.
const OLD_ON_BOOT: &str = "boot/tray-seed";
pub const KEPT: &str = "var/lib/nami/seed";
/// World-readable: `setup` and `status`.
pub const RUN: &str = "run/nami-seed";
pub const COMPUTER: &str = "system.nami";
pub const USER: &str = "user.nami";
pub const SOURCE: &str = "source";
pub const ANSWERS: &str = "answers.json";
/// `nami first-person` JSON (password hashed) from an ISO install; made at the first start.
pub const FIRST_PERSON: &str = "first-person.json";
pub const UNIT: &str = "nami-seed.service";

/// Kept as Settings keeps it under `namios:` (`appearance` is namios.appearance.look).
#[derive(Debug, Default, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Look {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appearance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glass: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduce_motion: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduce_transparency: Option<bool>,
    /// `nami first-person` adds the screen reader to the computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_reader: Option<bool>,
    /// Picked in the ISO's welcome (install_namios.rs); `windows` is applied at first login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dock: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<String>,
}

pub const WINDOWS: &[&str] = &["floating", "tiling", "scrolling"];

/// Only namiOS's own wallpapers, plain file names.
fn own_wallpaper(path: &str) -> bool {
    path.strip_prefix("/etc/backgrounds/").is_some_and(|name| !name.is_empty() && !name.starts_with('.') && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
}

/// Key, path in the person's file, allowed values (`None`: any plain word).
const LOOK: &[(&str, &[&str], Option<&[&str]>)] = &[
    ("appearance", &["namios", "appearance", "look"], Some(&["light", "dark", "auto"])),
    ("accent", &["namios", "appearance", "accent"], None),
    ("glass", &["namios", "appearance", "glass"], Some(&["off", "subtle", "medium", "strong"])),
    ("lens", &["namios", "appearance", "lens"], Some(&["off", "subtle", "medium", "strong"])),
    ("keys", &["namios", "keyboard", "keys"], Some(&["mac", "linux"])),
    ("text-size", &["namios", "appearance", "text-size"], Some(&["small", "medium", "large", "larger"])),
    ("theme", &["namios", "appearance", "theme"], Some(&["nami", "high-contrast"])),
];

/// Defaults that mean "without": removed rather than written (as settings_index::without).
const WITHOUT: &[(&str, &str)] = &[("lens", "off")];

const SWITCHES: &[(&str, &[&str])] = &[
    ("reduce-motion", &["namios", "appearance", "reduce-motion"]),
    ("reduce-transparency", &["namios", "appearance", "reduce-transparency"]),
    ("screen-reader", &["namios", "accessibility", "screen-reader"]),
];

impl Look {
    fn get(&self, key: &str) -> Option<&str> {
        match key {
            "appearance" => self.appearance.as_deref(),
            "accent" => self.accent.as_deref(),
            "glass" => self.glass.as_deref(),
            "lens" => self.lens.as_deref(),
            "keys" => self.keys.as_deref(),
            "theme" => self.theme.as_deref(),
            _ => self.text_size.as_deref(),
        }
        .map(str::trim)
        .filter(|v| !v.is_empty())
    }

    fn on(&self, key: &str) -> Option<bool> {
        match key {
            "reduce-motion" => self.reduce_motion,
            "reduce-transparency" => self.reduce_transparency,
            _ => self.screen_reader,
        }
    }

    fn switch(&mut self, key: &str) -> &mut Option<bool> {
        match key {
            "reduce-motion" => &mut self.reduce_motion,
            "reduce-transparency" => &mut self.reduce_transparency,
            _ => &mut self.screen_reader,
        }
    }

    pub fn is_empty(&self) -> bool {
        LOOK.iter().all(|(k, _, _)| self.get(k).is_none()) && SWITCHES.iter().all(|(k, _)| self.on(k).is_none()) && self.wallpaper.is_none() && self.dock.is_none() && self.windows.is_none()
    }

    pub fn windows(&self) -> Option<&'static str> {
        let said = self.windows.as_deref()?.trim();
        WINDOWS.iter().copied().find(|w| *w == said)
    }

    pub fn ops(&self) -> Result<Vec<Op>> {
        let mut ops = Vec::new();
        for (key, path, allowed) in LOOK {
            let Some(v) = self.get(key) else { continue };
            match allowed {
                Some(words) => ensure!(words.contains(&v), "look.{key}: {v:?} (one of {})", words.join(", ")),
                None => ensure!(v.len() <= 32 && v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "look.{key}: {v:?}"),
            }
            let path = path.iter().map(|s| s.to_string()).collect();
            ops.push(if WITHOUT.contains(&(*key, v)) { Op::Unset { path } } else { Op::Set { path, value: v.into() } });
        }
        if let Some(w) = self.wallpaper.as_deref().map(str::trim).filter(|w| !w.is_empty()) {
            ensure!(own_wallpaper(w), "look.wallpaper: {w:?} (one of /etc/backgrounds)");
            ops.push(Op::Set { path: vec!["namios".into(), "appearance".into(), "wallpaper".into()], value: w.into() });
        }
        // Off is the default, so off is no line (as Settings writes it); same for the switches.
        if let Some(on) = self.dock {
            let path = vec!["namios".into(), "dock".into(), "on".into()];
            ops.push(if on { Op::Set { path, value: true.into() } } else { Op::Unset { path } });
        }
        if let Some(w) = self.windows.as_deref() {
            ensure!(self.windows().is_some(), "look.windows: {w:?} (one of {})", WINDOWS.join(", "));
        }
        for (key, path) in SWITCHES {
            if let Some(on) = self.on(key) {
                let path = path.iter().map(|s| s.to_string()).collect();
                ops.push(if on { Op::Set { path, value: on.into() } } else { Op::Unset { path } });
            }
        }
        Ok(ops)
    }

    pub fn of_file(text: &str) -> Look {
        let v: serde_yaml::Value = crate::lang::read(text).unwrap_or(serde_yaml::Value::Null);
        let at = |path: &[&str]| path.iter().try_fold(&v, |v, k| v.get(*k)).and_then(|v| v.as_str()).map(str::to_string);
        let mut look = Look::default();
        for (key, path, _) in LOOK {
            let found = at(path);
            match *key {
                "appearance" => look.appearance = found,
                "accent" => look.accent = found,
                "glass" => look.glass = found,
                "lens" => look.lens = found,
                "keys" => look.keys = found,
                "theme" => look.theme = found,
                _ => look.text_size = found,
            }
        }
        for (key, path) in SWITCHES {
            *look.switch(key) = path.iter().try_fold(&v, |v, k| v.get(*k)).and_then(|v| v.as_bool());
        }
        look.wallpaper = at(&["namios", "appearance", "wallpaper"]).filter(|w| own_wallpaper(w));
        look.dock = ["namios", "dock", "on"].iter().try_fold(&v, |v, k| v.get(*k)).and_then(|v| v.as_bool());
        look
    }
}

/// `seed` with the look applied, comments kept; a new file without one.
pub fn user_file(login: &str, seed: Option<&str>, look: &Look) -> Result<String> {
    let mut text = match seed {
        // (One in YAML that can't be said in the language stays as it is.)
        Some(s) if !s.trim().is_empty() => if crate::lang::is(s) { s.to_string() } else { crate::convert::convert_in(s, "user", login, None).unwrap_or_else(|_| s.to_string()) },
        _ => format!("// Your apps and settings; `nami apply` makes your profile match.\nuser {} {{\n}}\n", crate::lang::name(login)),
    };
    for op in look.ops()? {
        text = crate::config_edit::apply(&text, &op)?;
    }
    Ok(text)
}

/// The seed's system file with the first person's answers applied, comments kept.
/// `theirs_win`: a config repo's file keeps its own hostname, language and the like.
pub fn computer_file(seed: &str, p: &super::FirstPerson, theirs_win: bool) -> Result<String> {
    let said = os_of(seed);
    // The person's existing entry stays (they still become admin).
    let theirs = if theirs_win { said } else { super::Os { users: said.users, ..Default::default() } };
    let ops = super::answers(p, Some(&theirs))?;
    let mut text = seed.to_string();
    for op in &ops {
        text = crate::config_edit::apply(&text, op)?;
    }
    Ok(text)
}

/// As written; nothing is looked up.
fn os_of(text: &str) -> super::Os {
    let v: serde_yaml::Value = crate::lang::read(text).unwrap_or(serde_yaml::Value::Null);
    let word = |k: &str| v.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let users = v.get("users").and_then(|u| u.as_mapping()).map(|m| m.keys().filter_map(|k| k.as_str()).map(|k| (k.to_string(), super::User::default())).collect()).unwrap_or_default();
    super::Os { hostname: word("hostname"), language: word("language"), keyboard: word("keyboard"), timezone: word("timezone"), users, ..Default::default() }
}

/// Each file present, UTF-8 and at most 1 MiB.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Seed {
    pub computer: Option<String>,
    pub user: Option<String>,
    pub source: Option<String>,
}

impl Seed {
    pub fn read(dir: &Path) -> Seed {
        let one = |name: &str| {
            // Also finds the old computer.tray and user.tray names.
            let f = crate::oldnames::find_in(dir, name);
            let small = std::fs::symlink_metadata(&f).is_ok_and(|m| m.is_file() && m.len() <= 1 << 20);
            small.then(|| std::fs::read(&f).ok()).flatten().and_then(|b| String::from_utf8(b).ok()).filter(|t| !t.trim().is_empty())
        };
        let source = one(SOURCE).map(|s| s.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or("").to_string()).filter(|s| !s.is_empty());
        // A single `<login>/user.nami` is offered to whoever is first (drop_in::user_for).
        let user = one(USER).or_else(|| match &super::drop_in::logins(dir)[..] {
            [only] => std::fs::read_to_string(crate::oldnames::find(&dir.join(only).join(USER))).ok().filter(|t| !t.trim().is_empty()),
            _ => None,
        });
        Seed { computer: one(COMPUTER), user, source }
    }

    pub fn is_empty(&self) -> bool {
        self.computer.is_none() && self.user.is_none() && self.source.is_none()
    }

    pub fn has_system(&self) -> bool {
        self.computer.is_some() || self.source.is_some()
    }

    /// `key\tvalue` lines. Plain words only: anyone may read them.
    pub fn setup_lines(&self) -> String {
        let mut out = String::from("seed\tyes\n");
        let plain = |v: &str| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || "_-+./@".contains(c));
        if let Some(u) = &self.user {
            let look = Look::of_file(u);
            for (key, _, _) in LOOK {
                if let Some(v) = look.get(key).filter(|v| plain(v)) {
                    out.push_str(&format!("{key}\t{v}\n"));
                }
            }
        }
        if let Some(c) = &self.computer {
            let os = os_of(c);
            for (key, v) in [("hostname", os.hostname), ("language", os.language), ("keyboard", os.keyboard), ("timezone", os.timezone)] {
                if let Some(v) = v.filter(|v| plain(v)) {
                    out.push_str(&format!("{key}\t{v}\n"));
                }
            }
        }
        if self.computer.is_some() {
            out.push_str("computer\tyes\n");
        }
        if self.source.is_some() {
            out.push_str("source\tyes\n");
        }
        out
    }
}

/// `nami seed-take`, as root at each start (/run is new each time).
pub fn take(root: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (boot, kept, run) = (root.join("boot"), root.join(KEPT), root.join(RUN));
    let new = kept.with_extension("new");
    let _ = std::fs::remove_dir_all(&new);
    // Only taken while nobody is on the computer and no first start is pending, so the boot
    // partition can't change a set-up computer. `namios/` wins over the older folders.
    let open = nobody_yet(root) && !kept.join(FIRST_PERSON).exists() && !kept.join(ANSWERS).exists();
    let mut took = if open { super::drop_in::take(&boot, &new)?.then(|| format!("/boot/{}", super::drop_in::DIR)) } else { None };
    for old in [ON_BOOT, OLD_ON_BOOT].map(|o| root.join(o)).into_iter().filter(|o| std::fs::symlink_metadata(o).is_ok_and(|m| m.is_dir())) {
        let seed = Seed::read(&old);
        if open && took.is_none() && !seed.is_empty() {
            std::fs::create_dir_all(&new)?;
            for (name, text) in [(COMPUTER, &seed.computer), (USER, &seed.user), (SOURCE, &seed.source)] {
                if let Some(t) = text {
                    crate::store::write_atomic(&new.join(name), t.as_bytes())?;
                }
            }
            took = Some(format!("/{}", old.strip_prefix(root).unwrap_or(&old).display()));
        }
    }
    // Removed: anyone with the drive could read it there.
    for d in std::fs::read_dir(&boot).into_iter().flatten().flatten() {
        let name = d.file_name().to_string_lossy().to_lowercase();
        if [super::drop_in::DIR, "nami-seed", "tray-seed"].contains(&name.as_str()) && d.path().is_dir() {
            std::fs::remove_dir_all(d.path())?;
        }
    }
    // Else a USB drive's namios folder; the live ISO looks for itself (live.rs).
    if took.is_none() && root == Path::new("/") && open && Seed::read(&kept).is_empty() && !kept.join(FIRST_PERSON).exists() && !super::live::is_live(root) {
        took = super::drop_in::from_usb_drives(&root.join(RUN).join("look"), &new)?;
    }
    if let Some(from) = &took {
        // Replaces an unfinished older seed.
        let _ = std::fs::remove_dir_all(&kept);
        std::fs::create_dir_all(kept.parent().unwrap())?;
        std::fs::rename(&new, &kept)?;
        keep_private(&kept)?;
        let seed = Seed::read(&kept);
        let said: Vec<&str> = [("system.nami", seed.computer.is_some()), ("user.nami", seed.user.is_some()), ("source", seed.source.is_some())].iter().filter(|(_, on)| *on).map(|(n, _)| *n).collect();
        println!("took the computer's files from {from}: {}", said.join(", "));
    }
    let seed = Seed::read(&kept);
    if seed.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(&run)?;
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755))?;
    let f = run.join("setup");
    crate::store::write_atomic(&f, seed.setup_lines().as_bytes())?;
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644))?;
    Ok(())
}

pub fn keep_private(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::symlink_metadata(dir)?;
    let mode = if meta.is_dir() { 0o700 } else { 0o600 };
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode))?;
    if meta.is_dir() {
        for e in std::fs::read_dir(dir)?.flatten() {
            keep_private(&e.path())?;
        }
    }
    Ok(())
}

/// No UID 1000..60000 in /etc/passwd.
pub(crate) fn nobody_yet(root: &Path) -> bool {
    !std::fs::read_to_string(root.join("etc/passwd")).unwrap_or_default().lines().any(|l| l.split(':').nth(2).and_then(|u| u.parse::<u32>().ok()).is_some_and(|u| (1000..60000).contains(&u)))
}

/// Makes the person given at ISO install (FIRST_PERSON) via `nami first-person`. One try:
/// the file is removed first; on failure the login screen's setup asks instead.
pub fn first_start(root: &Path) -> Result<()> {
    let f = kept(root).join(FIRST_PERSON);
    let Ok(json) = std::fs::read(&f) else { return Ok(()) };
    let _ = std::fs::remove_file(&f);
    let mut child = std::process::Command::new(std::env::current_exe()?).arg("first-person").stdin(std::process::Stdio::piped()).spawn()?;
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), &json)?;
    ensure!(child.wait()?.success(), "making the first person (nami first-person) didn't work: the login screen asks instead");
    Ok(())
}

/// Writes /run/nami-seed/status for the desktop. `state`: working, waiting, done or failed.
pub fn say(root: &Path, state: &str, percent: u32, detail: &str) {
    use std::os::unix::fs::PermissionsExt;
    let run = root.join(RUN);
    let _ = std::fs::create_dir_all(&run);
    let _ = std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755));
    let f = run.join("status");
    let _ = crate::store::write_atomic(&f, format!("state={state}\npercent={}\ndetail={detail}\n", percent.min(100)).as_bytes());
    let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644));
}

pub fn kept(root: &Path) -> PathBuf {
    root.join(KEPT)
}

/// Writes `computer_dir`/<login>/user.nami (applied at first login) and, if the seed has
/// a system to finish, keeps the answers for it. True when a finish is pending.
pub fn after_first_person(root: &Path, computer_dir: &Path, p: &super::FirstPerson) -> Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let kept = kept(root);
    let seed = Seed::read(&kept);
    let mine = crate::config::person_file(computer_dir, &p.login);
    let theirs = super::drop_in::user_for(&kept, &p.login);
    if theirs.is_some() || !p.look.is_empty() {
        let now = std::fs::read_to_string(&mine).ok();
        let text = user_file(&p.login, now.as_deref().or(theirs.as_deref()), &p.look)?;
        std::fs::create_dir_all(mine.parent().unwrap())?;
        crate::store::write_atomic(&mine, text.as_bytes())?;
        println!("wrote {}", mine.display());
    }
    if !seed.has_system() {
        if !seed.is_empty() {
            let _ = std::fs::remove_dir_all(&kept);
            let _ = std::fs::remove_dir_all(root.join(RUN));
        }
        return Ok(false);
    }
    let f = kept.join(ANSWERS);
    crate::store::write_atomic(&f, serde_json::to_string(p)?.as_bytes())?;
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600))?;
    let _ = std::fs::remove_file(root.join(RUN).join("setup"));
    say(root, "waiting", 0, "network");
    Ok(true)
}

/// `git+URL@ref#computer` as the Installer writes it, or nami's own forms, as nami takes them.
pub fn source_of(line: &str) -> (String, Option<String>) {
    // Also accepts older Installers' `git+<url>#computer@ref`.
    let (repo, computer) = crate::machine::split_computer(line.trim());
    (repo.strip_prefix("git+").map(String::from).unwrap_or(repo), computer)
}

/// Estimated from an apply's output; downloads (`fetching 48 paths`, then one line per path) dominate.
#[derive(Debug, Default)]
pub struct Progress {
    pub percent: f32,
    pub detail: &'static str,
    total: u32,
    done: u32,
    pub last: String,
}

impl Progress {
    pub fn hear(&mut self, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        let at = |p: &mut f32, to: f32| *p = p.max(to.min(97.));
        let path = line.strip_prefix("  ").is_some_and(|r| r.len() > 33 && r.as_bytes()[32] == b'-' && r[..32].bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()));
        if path {
            self.done += 1;
            if self.total > 0 {
                at(&mut self.percent, 10. + 75. * (self.done as f32 / self.total as f32).min(1.));
            }
            if self.done >= self.total {
                self.detail = "install";
            }
            return;
        }
        self.last = line.trim().to_string();
        if let Some(n) = line.strip_prefix("fetching ").and_then(|r| r.split(' ').next()).and_then(|n| n.parse::<u32>().ok()) {
            self.total += n;
            self.detail = "download";
            at(&mut self.percent, 10.);
        } else if line.starts_with("getting ") && line.contains(" packages") {
            self.detail = "download";
            at(&mut self.percent, 6.);
        } else if ["building", "unpacking", "putting", "switching", "starting"].iter().any(|w| line.starts_with(w)) {
            self.detail = "install";
            at(&mut self.percent, 12.);
        } else {
            let p = self.percent + 0.5;
            at(&mut self.percent, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::namios::FirstPerson;

    fn person(json: &str) -> FirstPerson {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn the_answers_go_on_the_seeds_system_file_its_comments_kept() {
        let seed = "# Ada's computer, from the Installer.\nhostname: namios\n# The apps.\npackages:\n  - namios\n  - docker # for work\nunfree: true\n";
        let p = person(r#"{"login":"ada","name":"Ada L","password":"pw","hostname":"adas-laptop","keyboard":"dk","timezone":"Europe/Copenhagen","language":"da_DK.UTF-8"}"#);
        let out = computer_file(seed, &p, false).unwrap();
        assert!(out.starts_with("# Ada's computer, from the Installer.\n"), "{out}");
        assert!(out.contains("# The apps.\n") && out.contains("  - docker # for work\n") && out.contains("unfree: true"), "{out}");
        let v: serde_yaml::Value = crate::lang::read(&out).unwrap();
        assert_eq!(v["hostname"].as_str(), Some("adas-laptop"));
        assert_eq!(v["keyboard"].as_str(), Some("dk"));
        assert_eq!(v["timezone"].as_str(), Some("Europe/Copenhagen"));
        assert_eq!(v["language"].as_str(), Some("da_DK.UTF-8"));
        assert_eq!(v["users"]["ada"]["admin"].as_bool(), Some(true));
        assert_eq!(v["users"]["ada"]["name"].as_str(), Some("Ada L"));
        assert_eq!(v["packages"][1].as_str(), Some("docker"));
    }

    #[test]
    fn someone_the_seed_names_already_keeps_what_it_says_and_is_an_admin() {
        let seed = "packages: [namios]\nusers:\n  ada:\n    groups: [docker]\n  bob: {}\n";
        let out = computer_file(seed, &person(r#"{"login":"ada","password":"pw"}"#), false).unwrap();
        let v: serde_yaml::Value = crate::lang::read(&out).unwrap();
        assert_eq!(v["users"]["ada"]["admin"].as_bool(), Some(true));
        assert_eq!(v["users"]["ada"]["groups"][0].as_str(), Some("docker"));
        assert!(v["users"]["bob"].is_mapping());
    }

    #[test]
    fn a_config_repos_computer_keeps_its_own_name() {
        let seed = "hostname: laptop\npackages: [namios]\n";
        let out = computer_file(seed, &person(r#"{"login":"ada","password":"pw","hostname":"namios","keyboard":"dk"}"#), true).unwrap();
        let v: serde_yaml::Value = crate::lang::read(&out).unwrap();
        assert_eq!(v["hostname"].as_str(), Some("laptop"));
        assert_eq!(v["keyboard"].as_str(), Some("dk"));
        assert_eq!(v["users"]["ada"]["admin"].as_bool(), Some(true));
    }

    #[test]
    fn first_person_json_from_before_and_with_the_look() {
        let old = person(r#"{"login":"ada","name":"Ada","password":"pw","hostname":"h","language":"en_US.UTF-8","keyboard":"us","timezone":"UTC"}"#);
        assert!(old.look.is_empty());
        let new = person(r#"{"login":"ada","password":"pw","look":{"appearance":"dark","accent":"blue","glass":"medium","keys":"mac","text-size":"large"}}"#);
        assert_eq!(new.look.appearance.as_deref(), Some("dark"));
        assert_eq!(new.look.text_size.as_deref(), Some("large"));
        let more = person(r#"{"login":"ada","password":"pw","timezone":"auto","timezone-now":"Europe/Copenhagen","hint":"the usual","picture":true,"look":{"screen-reader":true,"reduce-motion":true}}"#);
        assert_eq!((more.hint.as_deref(), more.picture, more.timezone_now.as_deref()), (Some("the usual"), true, Some("Europe/Copenhagen")));
        assert_eq!((more.look.screen_reader, more.look.reduce_motion, more.look.reduce_transparency), (Some(true), Some(true), None));
        assert!(crate::namios::hint_is_fine("the usual") && !crate::namios::hint_is_fine("two\nlines") && !crate::namios::hint_is_fine(&"x".repeat(121)));
        assert!(serde_json::from_str::<FirstPerson>(r#"{"login":"ada","password":"pw","shell":"zsh"}"#).is_err());
        let kept = serde_json::to_string(&new).unwrap();
        assert!(!kept.contains("pw"), "{kept}");
        let back: FirstPerson = serde_json::from_str(&kept).unwrap();
        assert_eq!(back.look, new.look);
        assert!(back.password.is_empty());
    }

    #[test]
    fn a_without_that_is_namis_own_is_no_line() {
        let look = Look { glass: Some("off".into()), lens: Some("off".into()), reduce_motion: Some(false), reduce_transparency: Some(true), ..Default::default() };
        let seed = "namios:\n  appearance:\n    lens: strong\n    reduce-motion: true\n";
        let out = user_file("ada", Some(seed), &look).unwrap();
        let v: serde_yaml::Value = crate::lang::read(&out).unwrap();
        let a = &v["namios"]["appearance"];
        assert!(a.get("lens").is_none() && a.get("reduce-motion").is_none(), "{out}");
        // Glass off isn't the default (subtle), so it's written.
        assert_eq!(a["glass"].as_str(), Some("off"));
        assert_eq!(a["reduce-transparency"].as_bool(), Some(true));
        assert_eq!(Look::of_file("namios:\n  appearance:\n    lens: off\n").lens.as_deref(), Some("off"));
    }

    #[test]
    fn the_look_in_a_persons_file_where_settings_keeps_it() {
        let look = Look { appearance: Some("dark".into()), accent: Some("blue".into()), glass: Some("strong".into()), lens: Some("subtle".into()), keys: Some("linux".into()), ..Default::default() };
        let fresh = user_file("ada", None, &look).unwrap();
        let v: serde_yaml::Value = crate::lang::read(&fresh).unwrap();
        assert_eq!(v["namios"]["appearance"]["look"].as_str(), Some("dark"));
        assert_eq!(v["namios"]["appearance"]["accent"].as_str(), Some("blue"));
        assert_eq!(v["namios"]["appearance"]["glass"].as_str(), Some("strong"));
        assert_eq!(v["namios"]["appearance"]["lens"].as_str(), Some("subtle"));
        assert_eq!(v["namios"]["keyboard"]["keys"].as_str(), Some("linux"));
        assert!(v["namios"]["appearance"].get("text-size").is_none());
        let seed = "# Ada's things.\npackages:\n  - gimp # photos\nnamios:\n  appearance:\n    look: light\n    wallpaper: sand\n";
        let out = user_file("ada", Some(seed), &look).unwrap();
        assert!(out.starts_with("// Ada's things.\n") && out.contains("\nuser ada {\n") && out.contains("gimp") && out.contains("// photos\n"), "{out}");
        let v: serde_yaml::Value = crate::lang::read(&out).unwrap();
        assert_eq!(v["namios"]["appearance"]["look"].as_str(), Some("dark"));
        assert_eq!(v["namios"]["appearance"]["wallpaper"].as_str(), Some("sand"));
        assert_eq!(Look::of_file(&out), look);
        assert!(user_file("ada", None, &Look { glass: Some("thick".into()), ..Default::default() }).is_err());
        assert!(user_file("ada", None, &Look { lens: Some("liquid".into()), ..Default::default() }).is_err());
        assert!(user_file("ada", None, &Look { accent: Some("Blue; rm".into()), ..Default::default() }).is_err());
        let access = Look { theme: Some("high-contrast".into()), reduce_motion: Some(true), screen_reader: Some(true), text_size: Some("large".into()), ..Default::default() };
        assert!(!access.is_empty());
        let out = user_file("ada", None, &access).unwrap();
        let v: serde_yaml::Value = crate::lang::read(&out).unwrap();
        assert_eq!(v["namios"]["appearance"]["theme"].as_str(), Some("high-contrast"));
        assert_eq!(v["namios"]["appearance"]["reduce-motion"].as_bool(), Some(true));
        assert_eq!(v["namios"]["accessibility"]["screen-reader"].as_bool(), Some(true));
        assert!(v["namios"]["appearance"].get("reduce-transparency").is_none());
        assert_eq!(Look::of_file(&out), access);
        assert!(user_file("ada", None, &Look { theme: Some("neon".into()), ..Default::default() }).is_err());
    }

    #[test]
    fn what_the_isos_welcome_picked_comes_with_them() {
        let p: FirstPerson = serde_json::from_str(r#"{"login":"ada","password":"pw","look":{"appearance":"light","wallpaper":"/etc/backgrounds/saturn.jpg","dock":true,"windows":"tiling"}}"#).unwrap();
        assert_eq!(p.look.windows(), Some("tiling"));
        let out = user_file("ada", None, &p.look).unwrap();
        let v: serde_yaml::Value = crate::lang::read(&out).unwrap();
        assert_eq!(v["namios"]["appearance"]["wallpaper"].as_str(), Some("/etc/backgrounds/saturn.jpg"));
        assert_eq!(v["namios"]["dock"]["on"].as_bool(), Some(true));
        // Windows is applied at first login, not written.
        assert!(!out.contains("tiling"), "{out}");
        assert!(user_file("ada", None, &Look { wallpaper: Some("/home/ada/me.jpg".into()), ..Default::default() }).is_err());
        assert!(user_file("ada", None, &Look { wallpaper: Some("/etc/backgrounds/../shadow".into()), ..Default::default() }).is_err());
        assert!(user_file("ada", None, &Look { windows: Some("sideways".into()), ..Default::default() }).is_err());
        assert!(!user_file("ada", None, &Look { dock: Some(false), ..Default::default() }).unwrap().contains("dock"));
    }

    #[test]
    fn taken_off_the_boot_partition_and_what_the_setup_offers() {
        let root = std::env::temp_dir().join(format!("nami-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let boot = root.join(ON_BOOT);
        std::fs::create_dir_all(&boot).unwrap();
        std::fs::write(boot.join(COMPUTER), "hostname: workbench\nkeyboard: dk\npackages: [namios, docker]\n").unwrap();
        std::fs::write(boot.join(USER), "namios:\n  appearance:\n    look: dark\n    accent: teal\n  keyboard:\n    keys: linux\n").unwrap();
        take(&root).unwrap();
        assert!(!boot.exists(), "off the boot partition");
        let seed = Seed::read(&kept(&root));
        assert!(seed.computer.as_deref().is_some_and(|c| c.contains("docker")) && seed.user.is_some() && seed.source.is_none());
        let setup = std::fs::read_to_string(root.join(RUN).join("setup")).unwrap();
        for line in ["seed\tyes", "appearance\tdark", "accent\tteal", "keys\tlinux", "hostname\tworkbench", "keyboard\tdk", "computer\tyes"] {
            assert!(setup.lines().any(|l| l == line), "{line:?} in {setup}");
        }
        let dir = root.join("etc/nami");
        std::fs::create_dir_all(&dir).unwrap();
        let p = person(r#"{"login":"ada","password":"secret","hostname":"workbench","look":{"appearance":"light","accent":"teal","keys":"linux"}}"#);
        assert!(after_first_person(&root, &dir, &p).unwrap());
        let mine = std::fs::read_to_string(dir.join("ada/user.nami")).unwrap();
        assert!(mine.contains("look \"light\"") && mine.contains("accent \"teal\""), "{mine}");
        let answers = std::fs::read_to_string(kept(&root).join(ANSWERS)).unwrap();
        assert!(answers.contains("\"ada\"") && !answers.contains("secret"));
        assert!(std::fs::read_to_string(root.join(RUN).join("status")).unwrap().contains("state=waiting"));
        // A pending finish blocks a new seed; it's still removed from the boot partition.
        std::fs::create_dir_all(&boot).unwrap();
        std::fs::write(boot.join(COMPUTER), "hostname: other\n").unwrap();
        take(&root).unwrap();
        assert!(!boot.exists() && Seed::read(&kept(&root)).computer.as_deref().is_some_and(|c| c.contains("docker")));
        std::fs::remove_dir_all(kept(&root)).unwrap();
        std::fs::write(root.join("etc/passwd"), "root:x:0:0::/root:/bin/sh\nada:x:1000:100::/home/ada:/bin/sh\n").unwrap();
        std::fs::create_dir_all(&boot).unwrap();
        std::fs::write(boot.join(COMPUTER), "hostname: other\n").unwrap();
        take(&root).unwrap();
        assert!(!boot.exists() && !kept(&root).exists());
        std::fs::remove_file(root.join("etc/passwd")).unwrap();
        std::fs::create_dir_all(&boot).unwrap();
        std::fs::write(boot.join(USER), "packages: [gimp]\n").unwrap();
        take(&root).unwrap();
        let _ = std::fs::remove_dir_all(dir.join("ada"));
        assert!(!after_first_person(&root, &dir, &person(r#"{"login":"ada","password":"pw"}"#)).unwrap());
        assert!(std::fs::read_to_string(dir.join("ada/user.nami")).unwrap().contains("gimp"));
        assert!(!kept(&root).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_namios_folder_on_the_boot_partition_wins_and_each_person_gets_theirs() {
        let root = std::env::temp_dir().join(format!("nami-seed-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(ON_BOOT)).unwrap();
        std::fs::write(root.join(ON_BOOT).join(COMPUTER), "hostname: old\n").unwrap();
        std::fs::create_dir_all(root.join("boot/NAMIOS/ada")).unwrap();
        std::fs::create_dir_all(root.join("boot/NAMIOS/bob")).unwrap();
        std::fs::write(root.join("boot/NAMIOS/system.nami"), "hostname: workbench\npackages: [namios]\n").unwrap();
        std::fs::write(root.join("boot/NAMIOS/ada/user.nami"), "namios:\n  appearance:\n    look: dark\n").unwrap();
        std::fs::write(root.join("boot/NAMIOS/bob/user.nami"), "packages: [gimp]\n").unwrap();
        take(&root).unwrap();
        assert!(!root.join(ON_BOOT).exists() && !root.join("boot/NAMIOS").exists(), "off the boot partition");
        let seed = Seed::read(&kept(&root));
        assert!(seed.computer.as_deref().is_some_and(|c| c.contains("workbench")));
        assert!(std::fs::read_to_string(root.join(RUN).join("setup")).unwrap().lines().any(|l| l == "hostname\tworkbench"));
        let dir = root.join("etc/nami");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(after_first_person(&root, &dir, &person(r#"{"login":"bob","password":"pw"}"#)).unwrap());
        assert!(std::fs::read_to_string(dir.join("bob/user.nami")).unwrap().contains("gimp"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_older_installers_seed_still_works() {
        let root = std::env::temp_dir().join(format!("nami-seed-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(ON_BOOT)).unwrap();
        std::fs::write(root.join(ON_BOOT).join(SOURCE), "github:ada/config/laptop\n").unwrap();
        take(&root).unwrap();
        assert!(!root.join(ON_BOOT).exists());
        assert_eq!(Seed::read(&kept(&root)).source.as_deref(), Some("github:ada/config/laptop"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_config_repos_address() {
        assert_eq!(source_of("git+https://example.org/me/cfg.git#laptop"), ("https://example.org/me/cfg.git".into(), Some("laptop".into())));
        assert_eq!(source_of("git+https://example.org/me/cfg.git"), ("https://example.org/me/cfg.git".into(), None));
        assert_eq!(source_of("github:me/cfg/laptop"), ("github:me/cfg".into(), Some("laptop".into())));
        assert_eq!(source_of(" github:me/cfg \n"), ("github:me/cfg".into(), None));
        assert_eq!(source_of("git+https://example.org/me/cfg.git@main#laptop"), ("https://example.org/me/cfg.git@main".into(), Some("laptop".into())));
        assert_eq!(source_of("git+https://example.org/me/cfg.git#laptop@main"), ("https://example.org/me/cfg.git@main".into(), Some("laptop".into())));
    }

    #[test]
    fn how_far_an_apply_is() {
        let mut p = Progress::default();
        p.hear("updated /etc/nami/system.nami");
        p.hear("fetching 2 paths");
        assert_eq!(p.detail, "download");
        p.hear("  0123456789abcdefghijklmnopqrstuv-docker-28");
        assert!(p.percent > 40.);
        p.hear("  0123456789abcdefghijklmnopqrstuv-containerd-2");
        assert_eq!(p.detail, "install");
        assert!(p.percent <= 97.);
    }
}
