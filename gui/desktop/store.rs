//! Launcher app search and install: nami's catalog, Flathub, then the AUR.
//! Settings installs the picked app; a notification reports the result.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use crate::installs::{self, Told};
use crate::nami;

#[derive(Clone, PartialEq, Debug)]
pub struct Package {
    pub attr: String,
    pub name: String,
    pub line: String,
    pub icon: Option<PathBuf>,
    /// Otherwise a command-line tool.
    pub app: bool,
    pub entries: Vec<String>,
    /// `flathub:<app id>` rather than the catalog.
    pub flathub: bool,
    /// Source and effect tags ("service", "shell init", ...).
    pub origin: nami::Origin,
    pub tags: Vec<String>,
    /// Same program in other sources, recommended first; empty when only one has it.
    pub same: Vec<String>,
    /// Empty when unknown.
    pub version: String,
    pub license: Option<String>,
}

impl Package {
    fn of(f: nami::Found) -> Package {
        let line = f.line();
        let flathub = f.flathub();
        let (origin, tags) = (f.origin(), f.effect_tags.clone());
        let mut entries: Vec<String> = f.desktop.iter().map(|d| d.trim_end_matches(".desktop").to_string()).collect();
        // Flatpak names an app's desktop entry after its id.
        if let Some(id) = f.attr.strip_prefix("flathub:").filter(|_| entries.is_empty()) {
            entries.push(id.to_string());
        }
        Package {
            name: f.title.clone().or_else(|| nami::is_aur(&f.attr).then(|| f.attr.trim_start_matches("aur:").to_string())).unwrap_or_else(|| f.attr.clone()),
            line,
            icon: f.icon.filter(|i| i.is_file()),
            app: f.app || flathub,
            entries,
            flathub,
            origin,
            tags,
            same: f.same,
            version: f.version.clone(),
            license: f.license.clone().filter(|l| !l.is_empty()),
            attr: f.attr,
        }
    }

    /// Sent to Settings when that source's mark is picked.
    pub fn from(&self, address: &str) -> Package {
        let origin = nami::origin_of(address);
        let flathub = origin == nami::Origin::Flathub;
        let entries = match address.strip_prefix("flathub:") {
            Some(id) => vec![id.to_string()],
            None if address == self.attr => self.entries.clone(),
            None => Vec::new(),
        };
        let tags = match origin {
            _ if address == self.attr => self.tags.clone(),
            _ => Vec::new(),
        };
        let (version, license) = if address == self.attr { (self.version.clone(), self.license.clone()) } else { (String::new(), None) };
        Package { attr: address.to_string(), app: self.app || flathub, entries, flathub, origin, tags, version, license, ..self.clone() }
    }

    /// Built locally; Settings asks before installing.
    pub fn aur(&self) -> bool {
        self.origin == nami::Origin::Aur
    }
}

/// Keyed by `key()`: source + lower-cased query.
static FOUND: Mutex<Option<HashMap<String, Vec<Package>>>> = Mutex::new(None);

/// Shorter queries match half the catalog.
pub const LETTERS: usize = 3;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum From {
    Catalog,
    Flathub,
    Aur,
}

impl From {
    /// The AUR only where nami can build its packages.
    pub fn here() -> Vec<From> {
        if nami::aur_here() { vec![From::Catalog, From::Flathub, From::Aur] } else { vec![From::Catalog, From::Flathub] }
    }
}

pub const MOST_AUR: usize = 3;

fn key(from: From, query: &str) -> String {
    match from {
        From::Catalog => query.to_lowercase(),
        From::Flathub => format!("flathub {}", query.to_lowercase()),
        From::Aur => format!("aur {}", query.to_lowercase()),
    }
}

pub fn known(from: From, query: &str) -> Option<Vec<Package>> {
    FOUND.lock().ok()?.as_ref()?.get(&key(from, query)).cloned()
}

/// Cached results of the longest searched prefix, filtered: no flicker while typing.
pub fn nearly(from: From, query: &str) -> Vec<Package> {
    let q = query.to_lowercase();
    let Ok(found) = FOUND.lock() else { return Vec::new() };
    let Some(found) = found.as_ref() else { return Vec::new() };
    let mut start = q.clone();
    while start.chars().count() >= LETTERS {
        if let Some(had) = found.get(&key(from, &start)) {
            return had.iter().filter(|p| p.attr.to_lowercase().contains(&q) || p.name.to_lowercase().contains(&q)).cloned().collect();
        }
        start.pop();
    }
    Vec::new()
}

/// Blocking (~250 ms, Flathub seconds on its first search of the day); call off the UI thread.
pub fn search(from: From, query: &str) -> Vec<Package> {
    let q = query.to_lowercase();
    if let Some(had) = known(from, &q) {
        return had;
    }
    let asked = match from {
        From::Catalog => nami::search_all(&q),
        From::Flathub => nami::search_flathub(&q),
        // AUR order: exact name, then popularity.
        From::Aur => nami::search_aur(&q).map(|f| f.into_iter().take(MOST_AUR).collect()),
    };
        // Errors aren't cached, so the next search retries.
    let Ok(found) = asked else { return Vec::new() };
    let mut found: Vec<Package> = found.into_iter().filter(|f| !f.installed).map(Package::of).filter(|p| p.flathub || p.aur() || worth_showing(p, &q)).collect();
    found.sort_by_key(|p| !p.app);
    if let Ok(mut all) = FOUND.lock() {
        let all = all.get_or_insert_with(HashMap::new);
        if all.len() > 300 {
            all.clear();
        }
        all.insert(key(from, &q), found.clone());
    }
    found
}

/// Hides sub-packages and commands not matching by name; apps may match by description.
fn worth_showing(p: &Package, query: &str) -> bool {
    !p.attr.contains('.') && (p.app || p.attr.to_lowercase().contains(query) || p.name.to_lowercase().contains(query))
}

#[derive(Clone, PartialEq, Debug)]
pub enum Going {
    /// Starting, or queued behind another.
    Waiting,
    Installing,
    Done,
    Failed(String),
}

struct Asked {
    package: Package,
    /// ms since the Unix epoch.
    at: u64,
    going: Going,
    heard: bool,
}

static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

/// The user must click Install in Settings; unanswered requests drop silently.
const NO_ANSWER_MS: u64 = 90_000;

pub fn going(attr: &str) -> Option<Going> {
    let mut asked = ASKED.lock().ok()?;
    let at = asked.iter().position(|a| a.package.attr == attr)?;
    // Removed since: offer Install, not Open.
    if asked[at].going == Going::Done && !still_there(&asked[at].package) {
        asked.remove(at);
        return None;
    }
    Some(asked[at].going.clone())
}

/// Non-apps are assumed present.
fn still_there(package: &Package) -> bool {
    let dirs = crate::apps::data_dirs();
    package.entries.is_empty() || package.entries.iter().any(|id| dirs.iter().any(|d| d.join("applications").join(format!("{id}.desktop")).exists()))
}

pub fn any_going() -> bool {
    ASKED.lock().is_ok_and(|a| a.iter().any(|a| matches!(a.going, Going::Waiting | Going::Installing)))
}

/// Runs `nami-gui --install-app`; an open Settings window takes it over.
pub fn install(package: &Package) {
    {
        let Ok(mut asked) = ASKED.lock() else { return };
        if asked.iter().any(|a| a.package.attr == package.attr && matches!(a.going, Going::Waiting | Going::Installing)) {
            return;
        }
        asked.retain(|a| a.package.attr != package.attr);
        asked.push(Asked { package: package.clone(), at: installs::now_ms(), going: Going::Waiting, heard: false });
    }
    crate::niri::act(serde_json::json!({"Spawn": {"command": ["nami-gui", "--install-app", package.attr]}}));
    watch();
}

fn watch() {
    static WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if WATCHING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_millis(400));
            let said = installs::read();
            let ended = follow(&said, installs::now_ms());
            for (package, going) in ended {
                tell(&package, &going);
            }
            if !any_going() {
                WATCHING.store(false, std::sync::atomic::Ordering::Release);
                // A request came in just as it stopped.
                if any_going() && !WATCHING.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    continue;
                }
                return;
            }
        }
    });
}

/// Returns the requests that just ended.
fn follow(said: &[Told], now: u64) -> Vec<(Package, Going)> {
    let Ok(mut asked) = ASKED.lock() else { return Vec::new() };
    let mut ended = Vec::new();
    let mut let_go = Vec::new();
    for a in asked.iter_mut().filter(|a| matches!(a.going, Going::Waiting | Going::Installing)) {
        // Match this request, not an earlier one: reported since, or still running.
        let told = said.iter().find(|t| t.attr == a.package.attr && (t.asked + 2000 >= a.at || matches!(t.state.as_str(), "waiting" | "going")));
        let going = match told.map(|t| (t.state.as_str(), t)) {
            Some(("waiting", _)) => Going::Waiting,
            Some(("going", _)) => Going::Installing,
            Some(("done", _)) => Going::Done,
            Some(("failed", t)) => Going::Failed(t.said.clone()),
            // Settings only shows the page; the user may never click Install.
            _ if !a.heard && now > a.at + NO_ANSWER_MS => {
                let_go.push(a.package.attr.clone());
                continue;
            }
            _ => continue,
        };
        a.heard |= told.is_some();
        if going != a.going {
            a.going = going.clone();
            if matches!(going, Going::Done | Going::Failed(_)) {
                ended.push((a.package.clone(), going));
            }
        }
    }
    asked.retain(|a| a.heard || !let_go.contains(&a.package.attr));
    ended
}

/// On success, rescans desktop entries for launcher and dock.
fn tell(package: &Package, going: &Going) {
    let (title, body, action) = match going {
        Going::Done => {
            crate::apps::look_again();
            let body = if package.app { String::new() } else { "It's a command-line tool. Use it in Terminal.".to_string() };
            (format!("{} is installed", package.name), body, package.app.then_some(("open", "Open")))
        }
        Going::Failed(why) => {
            let mut chars = why.chars();
            let why = match chars.next() {
                Some(first) if why.len() < 80 && !why.contains('\n') => format!("{}{}.", first.to_uppercase(), chars.as_str()),
                _ => String::new(),
            };
            (format!("Couldn't install {}", package.name), why, Some(("details", "Details")))
        }
        _ => return,
    };
    let package = package.clone();
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new("notify-send");
        cmd.args(["--app-name=Apps", "--wait"]);
        if let Some(icon) = &package.icon {
            cmd.arg(format!("--icon={}", icon.display()));
        }
        if let Some((key, label)) = action {
            cmd.arg(format!("--action={key}={label}")).arg(format!("--action=default={label}"));
        }
        // So a package name is never read as an option.
        cmd.arg("--").arg(&title);
        if !body.is_empty() {
            cmd.arg(&body);
        }
        let Ok(out) = cmd.stderr(std::process::Stdio::null()).output() else { return };
        let picked = String::from_utf8_lossy(&out.stdout).trim().to_string();
        match (picked.as_str(), action.map(|a| a.0)) {
            ("open" | "default", Some("open")) => open(&package),
            ("details" | "default", Some("details")) => crate::niri::open_settings(&format!("app:{}", package.attr)),
            _ => {}
        }
    });
}

pub fn open(package: &Package) {
    let all = crate::apps::all();
    let entry = package.entries.iter().find_map(|id| all.iter().find(|e| e.id.eq_ignore_ascii_case(id)));
    if let Some(entry) = entry {
        crate::apps::start(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(attr: &str) -> Package {
        Package { attr: attr.into(), name: attr.into(), line: String::new(), icon: None, app: true, entries: Vec::new(), flathub: false, origin: nami::Origin::Nixpkgs, tags: Vec::new(), same: Vec::new(), version: String::new(), license: None }
    }

    fn told(attr: &str, state: &str, asked: u64) -> Told {
        Told { attr: attr.into(), kind: "install".into(), state: state.into(), said: "no internet connection".into(), asked, file: PathBuf::new(), ops: Vec::new(), pid: 0 }
    }

    #[test]
    fn one_installed_here_then_taken_off_is_to_install_again() {
        let mut gone = package("nami-gone-test");
        gone.entries = vec!["nami-gone-test-nowhere".into()];
        ASKED.lock().unwrap().push(Asked { package: gone, at: 1, going: Going::Done, heard: true });
        assert_eq!(going("nami-gone-test"), None);
        ASKED.lock().unwrap().push(Asked { package: package("nami-tool-test"), at: 1, going: Going::Done, heard: true });
        assert_eq!(going("nami-tool-test"), Some(Going::Done));
    }

    #[test]
    fn what_settings_says_is_followed_to_the_end() {
        let at = 1_000_000;
        ASKED.lock().unwrap().push(Asked { package: package("xeyes-test"), at, going: Going::Waiting, heard: false });
        assert!(follow(&[told("xeyes-test", "failed", at - 60_000)], at + 500).is_empty());
        assert_eq!(going("xeyes-test"), Some(Going::Waiting));
        assert!(follow(&[told("xeyes-test", "going", at + 300)], at + 900).is_empty());
        assert_eq!(going("xeyes-test"), Some(Going::Installing));
        let ended = follow(&[told("xeyes-test", "failed", at + 300)], at + 5000);
        assert_eq!(ended, vec![(package("xeyes-test"), Going::Failed("no internet connection".into()))]);
        assert!(follow(&[told("xeyes-test", "failed", at + 300)], at + 6000).is_empty());
        // Only shown in Settings, never installed: dropped silently.
        ASKED.lock().unwrap().push(Asked { package: package("nothing-test"), at, going: Going::Waiting, heard: false });
        assert!(follow(&[], at + 1000).is_empty());
        assert_eq!(going("nothing-test"), Some(Going::Waiting));
        assert!(follow(&[], at + NO_ANSWER_MS + 1).is_empty());
        assert_eq!(going("nothing-test"), None);
    }

    #[test]
    fn only_what_people_install_is_offered() {
        let command = |attr: &str| Package { app: false, ..package(attr) };
        assert!(worth_showing(&package("geogebra"), "geogebra"));
        assert!(worth_showing(&package("gnome-text-editor"), "text editor"));
        assert!(worth_showing(&command("ripgrep"), "ripgrep"));
        assert!(!worth_showing(&command("typstPackages.dgs"), "geogebra"));
        assert!(!worth_showing(&command("dgs"), "geogebra"));
    }

    #[test]
    fn typing_on_narrows_what_was_found() {
        FOUND.lock().unwrap().get_or_insert_with(HashMap::new).insert("geo".into(), vec![Package { name: "GeoGebra".into(), ..package("geogebra") }, package("geoclue")]);
        assert_eq!(nearly(From::Catalog, "geog").iter().map(|p| p.attr.as_str()).collect::<Vec<_>>(), ["geogebra"]);
        assert_eq!(nearly(From::Catalog, "geogebra").len(), 1);
        assert!(nearly(From::Catalog, "ge").is_empty());
        assert!(nearly(From::Flathub, "geog").is_empty());
    }
}
