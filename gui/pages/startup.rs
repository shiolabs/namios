//! Startup Apps: what starts as you log in, each once: namiOS's own list (`namios { startup }`),
//! the autostart entries apps and the system make, and systemd services. Each has a switch,
//! and stays listed when it's off. Nothing of yours is deleted: an entry gets `Hidden=true`, one of
//! the system's is covered by a copy that says so, a service's link is kept in our state to be made
//! again, and a service for everyone is masked for you.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// In our cover of a system entry, so switching it on takes away only what we made.
const OURS: &str = "X-namiOS-Cover=true";

#[derive(Clone, Debug, PartialEq)]
pub enum From {
    /// `namios { startup }`.
    Nami,
    /// Its entry, and whether it's in your folder.
    Entry(PathBuf, bool),
    /// A service of yours, by its links in `*.wants`; `nami`: in your nami file, which says it's on.
    Service { nami: bool },
    /// One for everyone, which your own folder can mask.
    Shared,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// A desktop id without .desktop, or a unit's name.
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub from: From,
    /// A service of the same name: one program, switched together.
    pub unit: Option<String>,
    /// Also in `namios { startup }`, when `from` is an entry: one launch, shown once.
    pub listed: bool,
    pub on: bool,
    /// A part of the system rather than an app.
    pub system: bool,
    /// The program isn't there.
    pub missing: bool,
    /// It failed as you last logged in.
    pub failed: bool,
}

/// A service's link that was taken out, to be made again; an app that left `startup`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Off {
    #[serde(default)]
    pub apps: Vec<String>,
    #[serde(default)]
    pub links: Vec<Link>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Link {
    pub unit: String,
    pub at: PathBuf,
    pub to: PathBuf,
}

pub struct Places {
    /// ~/.config
    pub config: PathBuf,
    /// /etc/xdg and the rest of XDG_CONFIG_DIRS.
    pub system: Vec<PathBuf>,
    /// Our list of what's off.
    pub off: PathBuf,
    /// Where the services for everyone are.
    pub units: Vec<PathBuf>,
    /// XDG_CURRENT_DESKTOP's names.
    pub desktop: Vec<String>,
}

fn listed(id: &str, on: bool) -> Item {
    Item { id: id.to_string(), name: id.to_string(), icon: None, from: From::Nami, unit: None, listed: on, on, system: false, missing: false, failed: false }
}

/// With what the nami file says: `chosen` is `namios { startup }`, `services` the ones it has.
pub fn merged(mut items: Vec<Item>, chosen: &[String], services: &[String]) -> Vec<Item> {
    for id in chosen {
        match items.iter_mut().find(|i| !matches!(i.from, From::Service { .. }) && i.id.eq_ignore_ascii_case(id)) {
            Some(i) => (i.listed, i.on) = (true, true),
            None => items.push(listed(id, true)),
        }
    }
    for i in &mut items {
        if let From::Service { nami } = &mut i.from {
            *nami = services.iter().any(|n| n.trim_end_matches(".service") == i.id.trim_end_matches(".service"));
        }
    }
    items
}

impl Places {
    pub fn here() -> Option<Places> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let dir = |key: &str, or: &str| std::env::var_os(key).map(PathBuf::from).filter(|d| d.is_absolute()).unwrap_or_else(|| home.join(or));
        let dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "niri".into());
        Some(Places {
            config: dir("XDG_CONFIG_HOME", ".config"),
            system: dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from).collect(),
            off: dir("XDG_STATE_HOME", ".local/state").join("nami/startup-off.json"),
            units: ["/etc/systemd/user", "/run/current-system/sw/lib/systemd/user", "/usr/lib/systemd/user"].map(PathBuf::from).into(),
            desktop: desktop.split(':').map(String::from).collect(),
        })
    }

    fn autostart(&self) -> PathBuf {
        self.config.join("autostart")
    }

    pub fn offs(&self) -> Off {
        std::fs::read(&self.off).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
    }

    fn keep(&self, off: &Off) -> std::io::Result<()> {
        replace(&self.off, &serde_json::to_string_pretty(off)?)
    }

    /// An app taken out of `startup` stays listed, off; one put in it is its again.
    pub fn app(&self, id: &str, on: bool) -> std::io::Result<()> {
        let mut off = self.offs();
        off.apps.retain(|a| a != id);
        if !on {
            off.apps.push(id.to_string());
        }
        self.keep(&off)
    }

    /// All but what the nami file says, which `merged` adds.
    pub fn read(&self) -> Vec<Item> {
        let off = self.offs();
        let mut items = self.entries();
        for id in &off.apps {
            if !items.iter().any(|i| i.id.eq_ignore_ascii_case(id)) {
                items.push(listed(id, false));
            }
        }
        items.extend(self.services(&off));
        for unit in self.shared() {
            let plain = unit.trim_end_matches(".service");
            let on = !self.masked(&unit);
            match items.iter_mut().find(|i| i.id.trim_end_matches(".service") == plain) {
                Some(i) if matches!(i.from, From::Entry(..)) => {
                    i.on |= on;
                    i.unit = Some(unit);
                }
                Some(_) => {}
                None => items.push(Item { name: described(&self.units, &unit), id: unit, icon: None, from: From::Shared, unit: None, listed: false, on, system: true, missing: false, failed: false }),
            }
        }
        items
    }

    fn entries(&self) -> Vec<Item> {
        let mut items: Vec<Item> = Vec::new();
        for (dir, yours) in std::iter::once((self.autostart(), true)).chain(self.system.iter().map(|d| (d.join("autostart"), false))) {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")).collect();
            files.sort();
            for file in files {
                let Ok(text) = std::fs::read_to_string(&file) else { continue };
                let id = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                // The first of a name is the one that counts.
                if items.iter().any(|i| i.id == id) {
                    continue;
                }
                let list = |key: &str| field(&text, key).map(|v| v.split(';').map(str::to_string).collect::<Vec<_>>());
                let ours = |l: &[String]| l.iter().any(|d| self.desktop.iter().any(|h| h == d));
                if list("OnlyShowIn").is_some_and(|l| !ours(&l)) || list("NotShowIn").is_some_and(|l| ours(&l)) {
                    continue;
                }
                // The desktop's own: saved passwords are read through the keyring. (One that's off
                // stays listed, to be turned on again.)
                if !yours && ["gnome-keyring-", "at-spi-"].iter().any(|n| id.starts_with(n)) {
                    continue;
                }
                let covers = text.lines().any(|l| l.trim() == OURS);
                let yes = |key: &str| field(&text, key).is_some_and(|v| v == "true");
                let program = field(&text, "TryExec").or_else(|| field(&text, "Exec").and_then(|e| program_of(&e)));
                items.push(Item {
                    name: field(&text, "Name").unwrap_or_else(|| id.clone()),
                    icon: field(&text, "Icon"),
                    on: !yes("Hidden"),
                    system: !yours || covers,
                    missing: program.is_some_and(|p| !there(&p)),
                    from: From::Entry(file, yours && !covers),
                    unit: None,
                    id,
                    listed: false,
                    failed: false,
                });
            }
        }
        items
    }

    /// Your own services that a login starts: linked in a `*.target.wants` of yours that the
    /// session has.
    fn services(&self, off: &Off) -> Vec<Item> {
        let units = self.config.join("systemd/user");
        let mut items: Vec<Item> = Vec::new();
        let mut add = |unit: &str, on: bool| {
            if items.iter().any(|i| i.id == unit) {
                return;
            }
            let name = described(std::slice::from_ref(&units), unit);
            items.push(Item { id: unit.to_string(), name, icon: None, from: From::Service { nami: false }, unit: None, listed: false, on, system: false, missing: false, failed: false });
        };
        for (_, link) in self.links() {
            add(&unit_of(&link), true);
        }
        for l in &off.links {
            add(&l.unit, false);
        }
        items
    }

    /// Services that everyone's login starts, without what the desktop itself needs.
    fn shared(&self) -> Vec<String> {
        const NEEDED: [&str; 12] = ["nami-", "namios-", "tray-", "niri", "dbus", "pipewire", "wireplumber", "xdg-", "systemd-", "gcr-", "at-spi", "podman-"];
        let mut all: Vec<String> = self.units.iter().flat_map(|d| links_in(d)).map(|l| unit_of(&l)).filter(|u| !NEEDED.iter().any(|n| u.starts_with(n))).collect();
        all.sort();
        all.dedup();
        all
    }

    fn mask(&self, unit: &str) -> PathBuf {
        self.config.join("systemd/user").join(unit)
    }

    fn masked(&self, unit: &str) -> bool {
        std::fs::read_link(self.mask(unit)).is_ok_and(|to| to == Path::new("/dev/null"))
    }

    /// As `systemctl --user mask`: a link to /dev/null. A unit of yours there stays.
    fn set_mask(&self, unit: &str, on: bool) -> std::io::Result<()> {
        let at = self.mask(unit);
        match (on, self.masked(unit)) {
            (true, true) => std::fs::remove_file(at),
            (false, false) => {
                std::fs::create_dir_all(self.config.join("systemd/user"))?;
                std::os::unix::fs::symlink("/dev/null", at)
            }
            _ => Ok(()),
        }
    }

    fn links(&self) -> Vec<(PathBuf, PathBuf)> {
        links_in(&self.config.join("systemd/user")).into_iter().map(|l| (l.parent().map(PathBuf::from).unwrap_or_default(), l)).collect()
    }

    /// Switches an entry or a service; from the next login on.
    pub fn switch(&self, item: &Item, on: bool) -> Result<(), String> {
        let done = match &item.from {
            From::Nami => Ok(()),
            From::Entry(file, true) => hide(file, !on),
            From::Entry(file, false) => self.cover(file, on),
            From::Service { nami: true } => return Err("It's in user.nami: change it there.".into()),
            From::Service { nami: false } => self.link(&item.id, on),
            From::Shared => self.set_mask(&item.id, on),
        };
        let done = done.and_then(|()| item.unit.as_ref().map_or(Ok(()), |u| self.set_mask(u, on)));
        done.map_err(|e| e.to_string())
    }

    /// One of the system's entries: covered by a hidden copy in your folder, as the standard has
    /// it, or the cover taken away.
    fn cover(&self, file: &Path, on: bool) -> std::io::Result<()> {
        let at = self.autostart().join(file.file_name().unwrap_or_default());
        let now = std::fs::read_to_string(&at).ok();
        let ours = now.as_ref().is_some_and(|t| t.lines().any(|l| l.trim() == OURS));
        match (on, now.is_some()) {
            (true, true) if ours => std::fs::remove_file(at),
            (false, false) => {
                let text = std::fs::read_to_string(file)?;
                replace(&at, &with(&with(&text, "Hidden", Some("true")), OURS.split_once('=').unwrap().0, Some("true")))
            }
            _ => Ok(()),
        }
    }

    fn link(&self, unit: &str, on: bool) -> std::io::Result<()> {
        let mut off = self.offs();
        if on {
            for l in off.links.iter().filter(|l| l.unit == unit) {
                std::fs::create_dir_all(l.at.parent().unwrap_or(Path::new("/")))?;
                if l.at.symlink_metadata().is_err() {
                    std::os::unix::fs::symlink(&l.to, &l.at)?;
                }
            }
            off.links.retain(|l| l.unit != unit);
            return self.keep(&off);
        }
        // (A unit that's a file in there, not a link, is yours to keep.)
        let taken: Vec<Link> = self.links().into_iter().filter(|(_, at)| unit_of(at) == unit).filter_map(|(_, at)| Some(Link { unit: unit.to_string(), to: std::fs::read_link(&at).ok()?, at })).collect();
        if taken.is_empty() {
            return Err(std::io::Error::other(format!("{unit} isn't started by a link")));
        }
        off.links.retain(|l| l.unit != unit);
        off.links.extend(taken.iter().cloned());
        // Known before it's gone.
        self.keep(&off)?;
        taken.iter().try_for_each(|l| std::fs::remove_file(&l.at))
    }
}

/// The services in a folder that a login starts.
fn links_in(units: &Path) -> Vec<PathBuf> {
    let mut links = Vec::new();
    for target in ["default.target", "graphical-session.target", "graphical-session-pre.target", "niri.service"] {
        for kind in ["wants", "requires"] {
            for e in std::fs::read_dir(units.join(format!("{target}.{kind}"))).into_iter().flatten().flatten() {
                let unit = e.file_name().to_string_lossy().into_owned();
                if unit.ends_with(".service") && !unit.starts_with("nami-") && !unit.starts_with("namios-") {
                    links.push(e.path());
                }
            }
        }
    }
    links.sort();
    links
}

/// What a unit says it is, or its name.
fn described(dirs: &[PathBuf], unit: &str) -> String {
    let plain = unit.trim_end_matches(".service");
    let of = plain.split_once('@');
    let files = [unit.to_string(), of.map_or(unit.to_string(), |(t, _)| format!("{t}@.service"))];
    let text = dirs.iter().flat_map(|d| files.iter().map(move |f| d.join(f))).find_map(|f| std::fs::read_to_string(f).ok());
    match (text.as_deref().and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("Description="))), of) {
        (Some(s), Some((_, i))) => s.replace("%i", i).replace("%I", i),
        (Some(s), None) => s.to_string(),
        (None, _) => plain.to_string(),
    }
}

fn unit_of(link: &Path) -> String {
    link.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A key's value in an entry's main section.
fn field(text: &str, key: &str) -> Option<String> {
    main_lines(text).find_map(|(_, l)| Some(l.trim().strip_prefix(key)?.trim_start().strip_prefix('=')?.trim().to_string())).filter(|v| !v.is_empty())
}

fn main_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().enumerate().skip_while(|(_, l)| l.trim() != "[Desktop Entry]").skip(1).take_while(|(_, l)| !l.trim_start().starts_with('['))
}

/// The entry with `key` set in its main section, or without it; every other line as it was.
fn with(text: &str, key: &str, value: Option<&str>) -> String {
    let at = main_lines(text).find(|(_, l)| l.trim().strip_prefix(key).is_some_and(|r| r.trim_start().starts_with('='))).map(|(n, _)| n);
    let head = text.lines().position(|l| l.trim() == "[Desktop Entry]");
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    match (at, value, head) {
        (Some(n), Some(v), _) => lines[n] = format!("{key}={v}"),
        (Some(n), None, _) => drop(lines.remove(n)),
        (None, Some(v), Some(h)) => lines.insert(h + 1, format!("{key}={v}")),
        _ => {}
    }
    lines.join("\n") + "\n"
}

fn hide(file: &Path, hidden: bool) -> std::io::Result<()> {
    if file.symlink_metadata()?.file_type().is_symlink() {
        return Err(std::io::Error::other("It's a link to a file kept elsewhere: change it there."));
    }
    let text = std::fs::read_to_string(file)?;
    replace(file, &with(&text, "Hidden", hidden.then_some("true")))
}

fn replace(file: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
    let new = file.with_extension("nami-new");
    std::fs::write(&new, text)?;
    if let Ok(m) = file.metadata() {
        std::fs::set_permissions(&new, m.permissions())?;
    }
    std::fs::rename(new, file)
}

/// The program an Exec starts, past `env A=b`.
fn program_of(exec: &str) -> Option<String> {
    exec.split_whitespace().map(|w| w.trim_matches('"')).find(|w| *w != "env" && !w.ends_with("/env") && !w.contains('=')).map(String::from)
}

fn there(program: &str) -> bool {
    if program.starts_with('/') {
        return Path::new(program).exists();
    }
    std::env::var_os("PATH").is_none_or(|p| std::env::split_paths(&p).any(|d| d.join(program).exists()))
}

/// The service systemd makes of an entry: `app-org.example.App@autostart.service`, escaped.
fn made_unit(id: &str) -> String {
    let plain: String = id.bytes().enumerate().map(|(i, b)| if b.is_ascii_alphanumeric() || b == b'_' || b == b':' || (b == b'.' && i > 0) { (b as char).to_string() } else { format!("\\x{b:02x}") }).collect();
    format!("app-{plain}@autostart.service")
}

/// Marks those whose service failed since you logged in.
pub fn ask_systemd(items: &mut [Item]) {
    let unit = |i: &Item| match &i.from {
        From::Entry(..) => Some(made_unit(&i.id)),
        From::Service { .. } | From::Shared => Some(i.id.clone()),
        From::Nami => None,
    };
    let units: Vec<String> = items.iter().filter(|i| i.on).filter_map(unit).collect();
    if units.is_empty() {
        return;
    }
    let mut args = vec!["--user", "show", "-p", "Id,ActiveState,Result", "--"];
    args.extend(units.iter().map(String::as_str));
    let failed = failed_in(&crate::bounded::text("systemctl", &args, std::time::Duration::from_secs(3)));
    for i in items.iter_mut() {
        i.failed = unit(i).is_some_and(|u| failed.contains(&u));
    }
}

fn failed_in(said: &str) -> Vec<String> {
    said.split("\n\n").filter(|b| b.lines().any(|l| l == "ActiveState=failed")).filter_map(|b| b.lines().find_map(|l| l.strip_prefix("Id=")).map(String::from)).collect()
}

/// The services a nami file turns on, by name.
pub fn services_in(file: &Value) -> Vec<String> {
    match &file["services"] {
        Value::Array(l) => l.iter().filter_map(|s| s.as_str().map(String::from).or_else(|| s.as_object()?.keys().next().cloned())).collect(),
        Value::Object(m) => m.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(name: &str, files: &[(&str, &str)]) -> (PathBuf, Places) {
        let d = std::env::temp_dir().join(format!("nami-startup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (f, text) in files {
            let at = d.join(f);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let p = Places { config: d.join("config"), system: vec![d.join("xdg")], off: d.join("state/off.json"), units: vec![d.join("units")], desktop: vec!["niri".into()] };
        (d, p)
    }

    const VAULT: &str = "# made by it\n[Desktop Entry]\nName=Vault\nExec=env A=b sh --quiet\n\n[Desktop Action new]\nName=New\nHidden=true\n";

    #[test]
    fn each_once_and_from_where() {
        let (d, p) = places("all", &[
            ("config/autostart/vault.desktop", VAULT),
            ("config/autostart/gone.desktop", "[Desktop Entry]\nName=Gone\nExec=/nowhere/gone\n"),
            ("config/autostart/keyring.desktop", "[Desktop Entry]\nName=Keyring\nHidden=true\nExec=sh\n"),
            ("xdg/autostart/keyring.desktop", "[Desktop Entry]\nName=Keyring\nExec=sh\n"),
            ("xdg/autostart/folders.desktop", "[Desktop Entry]\nName=Folders\nExec=sh\n"),
            ("xdg/autostart/gnome.desktop", "[Desktop Entry]\nName=Gnome\nOnlyShowIn=GNOME;\nExec=sh\n"),
            ("xdg/autostart/gnome-keyring-secrets.desktop", "[Desktop Entry]\nName=Secret Storage Service\nExec=sh\n"),
            ("xdg/autostart/not.desktop", "[Desktop Entry]\nName=Not\nNotShowIn=niri;KDE\nExec=sh\n"),
        ]);
        let items = merged(p.read(), &["Vault".into(), "org.gnome.Nautilus".into()], &[]);
        let said: Vec<(&str, bool, bool, bool)> = items.iter().map(|i| (i.name.as_str(), i.on, i.system, i.missing)).collect();
        assert_eq!(said, [("Gone", true, false, true), ("Keyring", false, false, false), ("Vault", true, false, false), ("Folders", true, true, false), ("org.gnome.Nautilus", true, false, false)]);
        assert!(items[2].listed, "in the nami file too: shown once");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn switched_off_and_on_again() {
        let (d, p) = places("switch", &[("config/autostart/vault.desktop", VAULT), ("xdg/autostart/folders.desktop", "[Desktop Entry]\nName=Folders\nExec=sh\n")]);
        let find = |id: &str| p.read().into_iter().find(|i| i.id == id).unwrap();
        p.switch(&find("vault"), false).unwrap();
        assert!(!find("vault").on);
        p.switch(&find("vault"), true).unwrap();
        assert_eq!(std::fs::read_to_string(p.autostart().join("vault.desktop")).unwrap(), VAULT, "as it was");
        // The system's: its file isn't touched.
        p.switch(&find("folders"), false).unwrap();
        let f = find("folders");
        assert!(!f.on && f.system && p.autostart().join("folders.desktop").exists());
        p.switch(&f, true).unwrap();
        assert!(find("folders").on && !p.autostart().join("folders.desktop").exists());
        // One taken out of the nami file's list stays here, off.
        p.app("org.gnome.Nautilus", false).unwrap();
        assert!(!find("org.gnome.Nautilus").on);
        p.app("org.gnome.Nautilus", true).unwrap();
        assert!(p.read().iter().all(|i| i.id != "org.gnome.Nautilus"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn your_services() {
        let (d, p) = places("units", &[
            ("config/systemd/user/syncthing.service", "[Unit]\nDescription=Syncthing\n[Install]\nWantedBy=default.target\n"),
            ("config/systemd/user/run@.service", "[Unit]\nDescription=Runner %i\n"),
        ]);
        let units = d.join("config/systemd/user");
        let wants = units.join("default.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        for (unit, to) in [("syncthing.service", "syncthing.service"), ("run@one.service", "run@.service"), ("nami-welcome.service", "x")] {
            std::os::unix::fs::symlink(units.join(to), wants.join(unit)).unwrap();
        }
        let all = || merged(p.read(), &[], &["syncthing".into()]).into_iter().map(|i| (i.name.clone(), i.on, i.from.clone())).collect::<Vec<_>>();
        let now = [("Runner one".to_string(), true, From::Service { nami: false }), ("Syncthing".to_string(), true, From::Service { nami: true })];
        assert_eq!(all(), now);
        let of = |id: &str, nami: &[String]| merged(p.read(), &[], nami).into_iter().find(|i| i.id == id).unwrap();
        assert!(p.switch(&of("syncthing.service", &["syncthing".into()]), false).is_err(), "the nami file's to say");
        p.switch(&of("run@one.service", &[]), false).unwrap();
        assert!(!wants.join("run@one.service").exists() && units.join("run@.service").exists());
        assert!(!of("run@one.service", &[]).on, "still listed");
        p.switch(&of("run@one.service", &[]), true).unwrap();
        assert_eq!(std::fs::read_link(wants.join("run@one.service")).unwrap(), units.join("run@.service"));
        assert_eq!(all(), now);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn everyones_services() {
        let (d, p) = places("shared", &[
            ("units/agent.service", "[Unit]\nDescription=Clipboard agent\n"),
            ("units/vdagent.service", ""),
            ("xdg/autostart/vdagent.desktop", "[Desktop Entry]\nName=Guest agent\nExec=sh\n"),
        ]);
        let wants = d.join("units/graphical-session.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        for unit in ["agent.service", "vdagent.service", "pipewire.service", "nami-welcome.service"] {
            std::os::unix::fs::symlink(d.join("units").join(unit), wants.join(unit)).unwrap();
        }
        let all = || p.read().into_iter().map(|i| (i.name, i.on, i.system)).collect::<Vec<_>>();
        let on = [("Guest agent".to_string(), true, true), ("Clipboard agent".to_string(), true, true)];
        assert_eq!(all(), on);
        for i in p.read() {
            p.switch(&i, false).unwrap();
        }
        assert!(p.read().iter().all(|i| !i.on), "{:?}", all());
        for i in p.read() {
            p.switch(&i, true).unwrap();
        }
        assert_eq!(all(), on);
        assert!(std::fs::read_dir(d.join("config/systemd/user")).unwrap().next().is_none(), "nothing of it is left");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn what_systemd_says() {
        assert_eq!(made_unit("gnome-keyring-secrets"), r"app-gnome\x2dkeyring\x2dsecrets@autostart.service");
        assert_eq!(failed_in("Id=a.service\nActiveState=failed\nResult=exit-code\n\nId=b.service\nActiveState=active\nResult=success\n"), ["a.service"]);
        assert_eq!(program_of("env A=b \"/opt/x\" %U").as_deref(), Some("/opt/x"));
        assert_eq!(services_in(&serde_json::json!({ "services": ["syncthing", { "redis": {} }] })), ["syncthing", "redis"]);
    }
}
