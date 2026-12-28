//! Plugins: folders with a plugin.nami in /etc/namios/plugins or ~/.local/share/nami/plugins.
//! One of two sorts:
//! - `bar`/`widget`: a command for a bar item and/or desktop widget, run every `every` seconds (default 60), as you.
//! - `places`, `data`, `view` and `bar`: its file says what to show (`lang::plugin`), and it's run sealed off
//!   (`plugin_run`).

use std::path::{Component, Path, PathBuf};

use crate::lang::plugin as lang;

#[derive(Clone, PartialEq)]
pub struct Job {
    pub run: String,
    pub every: u64,
    pub icon: String,
    pub click: String,
}

#[derive(Clone, PartialEq)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub about: String,
    pub dir: PathBuf,
    pub bar: Option<Job>,
    pub widget: Option<Job>,
    pub program: Option<Program>,
    pub from: From,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum From {
    /// namiOS's, in /etc/namios/plugins.
    Bundled,
    /// A folder the person put there.
    Own,
    /// A link the person made, or to a package folder of their own.
    Linked,
    /// A package's: a link into nami's profile.
    Package,
}

impl Plugin {
    /// One a package installed is on because it's installed. (One with `run`, which isn't in a
    /// sandbox and asks for nothing, is turned on by the person.)
    pub fn on(&self, listed: &[String]) -> bool {
        self.always_on() || listed.contains(&self.id)
    }

    pub fn always_on(&self) -> bool {
        self.from == From::Package && self.program.is_some()
    }

    /// The icon it has in the bar, whatever it shows there now.
    pub fn icon(&self) -> &str {
        use lang::program::BarItem;
        fn first(items: &[BarItem]) -> Option<&str> {
            items.iter().find_map(|i| match i {
                BarItem::Icon(i) => Some(i.as_str()),
                BarItem::If { then, other, .. } => first(then).or_else(|| first(other)),
                _ => None,
            })
        }
        self.program.as_ref().and_then(|p| first(&p.program.bar)).filter(|i| crate::plugin_tree::ICONS.contains(i)).unwrap_or("plug")
    }

    /// Where it's listed: its folder, or the link to it.
    pub fn entry(&self) -> PathBuf {
        own_folder().join(&self.id)
    }
}

/// Takes away the person's own: its folder, or their link to one. A package's is nami's to remove.
pub fn remove(entry: &Path) -> std::io::Result<()> {
    match from_of(entry) {
        From::Own => std::fs::remove_dir_all(entry),
        From::Linked => std::fs::remove_file(entry),
        From::Bundled | From::Package => Err(std::io::Error::other("a package installed it")),
    }
}

/// `/nami/profiles/per-user/ada/default/.home/...`
fn from_of(entry: &Path) -> From {
    let Ok(to) = std::fs::read_link(entry) else { return From::Own };
    let parts: Vec<_> = to.components().filter_map(|c| c.as_os_str().to_str()).collect();
    let in_profile = parts.iter().position(|p| *p == ".home").is_some_and(|i| parts[..i].contains(&"profiles"));
    if to.is_absolute() && in_profile { From::Package } else { From::Linked }
}

/// One that says what it shows: where, what it may reach, and the program its file is.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Program {
    pub bar: bool,
    pub settings: bool,
    /// Its widget's size, when it has one.
    pub widget: Option<crate::widget_layout::Size>,
    pub access: Access,
    pub program: lang::program::Program,
    /// What likely isn't meant, for `check`.
    pub notes: Vec<String>,
}

#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Access {
    pub commands: Vec<String>,
    pub network: Vec<String>,
    /// Whether it reads folders or files of the person's.
    #[serde(default)]
    pub files: bool,
}

impl Access {
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.network.is_empty() && !self.files
    }

    fn covers(&self, asked: &Access) -> bool {
        asked.commands.iter().all(|c| self.commands.contains(c)) && asked.network.iter().all(|h| self.network.contains(h)) && (self.files || !asked.files)
    }

    /// What it means, a line each.
    pub fn said(&self) -> Vec<String> {
        let commands = self.commands.iter().map(|c| format!("Runs {c}: {}", command_can(c)));
        let network = self.network.iter().map(|h| format!("Sends data to and receives data from {h}."));
        commands.chain(network).chain(self.files.then(|| "Reads folders of yours, which it names itself.".to_string())).collect()
    }
}

/// What one that reaches something of the computer (`plugin_box::reaches`) can do there: all the
/// command can, not only what the plugin is for.
pub fn command_can(command: &str) -> &'static str {
    match command {
        "nmcli" => "it can change all network settings of this computer, and read saved Wi-Fi passwords.",
        "wpctl" | "pactl" | "pw-cli" | "pw-dump" => "it can change volume and sound devices, and record sound.",
        "bluetoothctl" => "it can pair, connect and remove Bluetooth devices.",
        "systemctl" => "it can start and stop services of this computer.",
        "journalctl" => "it reads the logs of this computer.",
        "loginctl" => "it can lock and end sessions, and restart or shut down.",
        "brightnessctl" => "it can change brightness, and it reads the state of this computer's devices.",
        "sensors" | "upower" => "it reads the state of this computer's devices.",
        "resolvectl" => "it reads and changes DNS settings.",
        "udisksctl" => "it can mount, eject and erase drives.",
        _ => "it reads and changes settings of this computer.",
    }
}

pub fn own_folder() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/nami/plugins")
}

fn job(v: &serde_yaml::Value) -> Option<Job> {
    let word = |key: &str| v[key].as_str().unwrap_or("").to_string();
    Some(Job { run: v["run"].as_str()?.to_string(), every: v["every"].as_u64().unwrap_or(60).max(1), icon: word("icon"), click: word("click") })
}

/// The most a file of a plugin's can be.
const FILE: u64 = 200 * 1024;

fn text_of(file: &Path) -> std::io::Result<String> {
    let len = std::fs::metadata(file)?.len();
    if len > FILE {
        return Err(std::io::Error::other(format!("it's larger than {} KB", FILE / 1024)));
    }
    std::fs::read_to_string(file)
}

/// The access its functions and its addresses come to.
fn access(p: &lang::program::Program) -> Access {
    let mut out = Access { network: p.hosts.clone(), ..Default::default() };
    for f in p.functions.values() {
        out.files |= !f.files.is_empty();
        for c in &f.commands {
            // (One that reaches nothing has only what the function is given: plugin_box.)
            if !out.commands.contains(c) && !crate::plugin_box::reaches(c).is_empty() {
                out.commands.push(c.clone());
            }
        }
    }
    out
}

/// `None` if it has no valid `bar`, `widget` or `places`.
pub fn read(dir: PathBuf, from: From) -> Option<Plugin> {
    read_saying(dir, from, &mut Vec::new())
}

/// `read`, with what's wrong in its file.
pub fn read_saying(dir: PathBuf, from: From, wrong: &mut Vec<String>) -> Option<Plugin> {
    let id = dir.file_name()?.to_str()?.to_string();
    // Where a link leads now: what's read, shown and run is one version, also while it's updated.
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    let file = crate::nami::existing(dir.join("plugin.nami"));
    let text = text_of(&file).map_err(|e| wrong.push(format!("couldn't be read: {e}"))).ok()?;
    if crate::lang::is(&text) {
        let inside = |at: &str| Path::new(at).components().all(|c| matches!(c, Component::CurDir | Component::Normal(_)));
        match lang::read(&text, &|at| inside(at).then(|| text_of(&dir.join(at)).ok()).flatten()) {
            Err(all) => {
                wrong.extend(all.iter().map(|m| format!("{}: {}{}", m.line, m.message, m.hint.as_ref().map(|h| format!("\n    {h}")).unwrap_or_default())));
                return None;
            }
            Ok(Some(p)) => {
                let shows = |place: &str| p.places.iter().any(|x| x == place);
                let widget = shows("widget").then(|| crate::widget_layout::Size::of(&p.program.size).unwrap_or(crate::widget_layout::Size::Medium));
                let program = Program { bar: shows("bar"), settings: shows("settings"), widget, access: access(&p.program), program: p.program, notes: p.notes };
                return Some(Plugin { name: p.name, about: p.about, id, dir, bar: None, widget: None, program: Some(program), from });
            }
            Ok(None) => {}
        }
    }
    let top: serde_yaml::Value = crate::nami::yaml(&text).map_err(|e| wrong.push(e.to_string())).ok()?;
    let (bar, widget) = (job(&top["bar"]), job(&top["widget"]));
    if bar.is_none() && widget.is_none() {
        wrong.push("places is missing. It has one or more of: bar, widget, settings, one to a line.".into());
        return None;
    }
    Some(Plugin { name: top["name"].as_str().unwrap_or(&id).to_string(), about: top["about"].as_str().unwrap_or("").to_string(), id, dir, bar, widget, program: None, from })
}

/// The access a person has allowed is kept outside the plugin's reach. One that asks for more
/// since isn't started until it's allowed again.
fn allowed_file(id: &str) -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/state"));
    state.join("nami/plugin-access").join(format!("{id}.json"))
}

pub fn is_allowed(id: &str, access: &Access) -> bool {
    access.is_empty() || std::fs::read_to_string(allowed_file(id)).ok().and_then(|t| serde_json::from_str::<Access>(&t).ok()).is_some_and(|had| had.covers(access))
}

pub fn allow(id: &str, access: &Access) -> std::io::Result<()> {
    let file = allowed_file(id);
    std::fs::create_dir_all(file.parent().expect("a folder"))?;
    std::fs::write(file, serde_json::to_string(access)?)
}

/// How long a plugin is gone before what it was allowed is forgotten. (An update changes its link
/// at once; an apply that fails and is undone takes longer.)
const GONE: std::time::Duration = std::time::Duration::from_secs(120);

/// Another plugin that takes a removed one's name asks for itself. Called now and then; `gone`
/// is kept between the calls.
pub fn forget_removed(gone: &mut std::collections::HashMap<String, std::time::Instant>) {
    let folder = allowed_file("x").parent().map(Path::to_path_buf).unwrap_or_default();
    forget_in(&folder, &[own_folder(), PathBuf::from("/etc/namios/plugins")], gone, GONE)
}

fn forget_in(allowed: &Path, plugins: &[PathBuf], gone: &mut std::collections::HashMap<String, std::time::Instant>, after: std::time::Duration) {
    let ids: Vec<String> = std::fs::read_dir(allowed).into_iter().flatten().flatten().filter_map(|f| f.file_name().to_str()?.strip_suffix(".json").map(String::from)).collect();
    gone.retain(|id, _| ids.contains(id));
    for id in ids {
        if plugins.iter().any(|d| d.join(&id).symlink_metadata().is_ok()) {
            gone.remove(&id);
        } else if gone.entry(id.clone()).or_insert_with(std::time::Instant::now).elapsed() >= after {
            let _ = std::fs::remove_file(allowed.join(format!("{id}.json")));
        }
    }
}

/// A user plugin hides a system one with the same folder name.
pub fn all() -> Vec<Plugin> {
    let mut found: Vec<Plugin> = Vec::new();
    for (folder, own) in [(own_folder(), true), (PathBuf::from("/etc/namios/plugins"), false)] {
        for dir in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let from = if own { from_of(&dir.path()) } else { From::Bundled };
            if let Some(plugin) = read(dir.path(), from) {
                if !found.iter().any(|p| p.id == plugin.id) {
                    found.push(plugin);
                }
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(text: &str) -> (Option<Plugin>, Vec<String>) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("nami-plugin-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.nami"), text).unwrap();
        let mut wrong = Vec::new();
        let read = read_saying(dir.clone(), From::Own, &mut wrong);
        std::fs::remove_dir_all(&dir).unwrap();
        (read, wrong)
    }

    #[test]
    fn the_examples_and_what_they_reach() {
        let example = |name: &str| {
            let mut wrong = Vec::new();
            let p = read_saying(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../namios/examples/plugins")).join(name), From::Own, &mut wrong);
            assert_eq!(wrong, Vec::<String>::new(), "{name}");
            p.unwrap().program.unwrap()
        };
        let dns = example("dns");
        assert_eq!((dns.bar, dns.settings), (false, true));
        assert_eq!(dns.access, Access { commands: vec!["nmcli".into()], ..Default::default() });
        assert_eq!(dns.access.said(), ["Runs nmcli: it can change all network settings of this computer, and read saved Wi-Fi passwords."]);
        assert!(example("packages/disk-usage/plugin").access.files && example("packages/time-tracking/plugin").access.is_empty() && example("packages/pomodoro/plugin").access.is_empty());
        assert_eq!(example("weather").access.network.len(), 2);
        // Our own first ones ask for nothing that has to be thought about.
        for (name, network) in [("currency", 1), ("days-left", 0), ("electricity-price", 1), ("pull-requests", 1)] {
            let p = example(&format!("packages/{name}/plugin"));
            assert_eq!((p.access.commands.len(), p.access.network.len(), p.access.files), (0, network, false), "{name}");
            assert!(p.widget.is_some(), "{name}");
        }
    }

    #[test]
    fn the_plugins_from_before_are_read_as_they_were() {
        let (p, wrong) = reading("plugin \"Free space\" {\n\tabout \"What's left on the disk.\"\n\tbar {\n\t\trun \"df -h\"\n\t\tevery 60\n\t\ticon \"disk\"\n\t\tclick \"nautilus\"\n\t}\n\twidget {\n\t\trun \"df -h /\"\n\t\tevery 300\n\t}\n}\n");
        let p = p.unwrap();
        assert!(wrong.is_empty() && p.program.is_none(), "{wrong:?}");
        assert_eq!((p.bar.unwrap().every, p.widget.unwrap().every), (60, 300));
        let (p, _) = reading("name: Free space\nbar:\n  run: df -h\n");
        assert_eq!(p.unwrap().bar.unwrap().run, "df -h");
    }

    #[test]
    fn what_is_wrong_is_said() {
        let said = |text: &str| reading(text).1.join("\n");
        assert!(said("plugin \"A\" {\n}\n").contains("places is missing"));
        assert!(said("plugin \"A\" {\n\tplaces {\n\t\tdock\n\t}\n}\n").contains("places has no dock. It has one or more of: bar, widget, settings"));
        // A package's file outside its folder isn't read.
        assert!(said("from ./../../x import y\nplugin \"A\" {\n\tplaces {\n\t\tsettings\n\t}\n\tdata {\n\t\ta y.b\n\t}\n\tview {\n\t\trow \"A\" a\n\t}\n}\n").contains("there's no ./../../x/y/package.nami"));
    }

    #[test]
    fn more_access_is_asked_for_again() {
        let had = Access { commands: vec!["systemctl".into()], network: vec!["api.example.com".into()], files: true };
        assert!(had.covers(&Access { files: false, ..had.clone() }) && had.covers(&Access::default()));
        for more in [Access { commands: vec!["systemctl".into(), "nmcli".into()], ..had.clone() }, Access { network: vec!["evil.example.org".into()], ..had.clone() }] {
            assert!(!had.covers(&more));
        }
        assert!(!Access { files: false, ..had.clone() }.covers(&had));
        let said = had.said();
        assert!(said[0].contains("start and stop services") && said[1].contains("api.example.com") && said[2].contains("folders of yours"), "{said:?}");
    }

    #[test]
    fn one_from_a_package_is_on_and_a_folder_isnt() {
        let dir = std::env::temp_dir().join(format!("nami-plugin-from-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let plugin = |at: &Path, text: &str| {
            std::fs::create_dir_all(at).unwrap();
            std::fs::write(at.join("plugin.nami"), text).unwrap();
        };
        let shown = "plugin \"A\" {\n\tplaces {\n\t\tsettings\n\t}\n\tview {\n\t\ttext \"Hello\"\n\t}\n}\n";
        let home = dir.join("nami/profiles/per-user/ada/default/.home/.local/share/nami/plugins");
        plugin(&home.join("a"), shown);
        plugin(&home.join("runs"), "plugin \"B\" {\n\tbar {\n\t\trun \"date\"\n\t}\n}\n");
        plugin(&dir.join("mine/b"), shown);
        plugin(&dir.join("plugins/c"), shown);
        for (to, name) in [(home.join("a"), "a"), (home.join("runs"), "runs"), (dir.join("mine/b"), "b")] {
            std::os::unix::fs::symlink(to, dir.join("plugins").join(name)).unwrap();
        }
        let of = |name: &str| read(dir.join("plugins").join(name), from_of(&dir.join("plugins").join(name))).unwrap();
        assert_eq!(["a", "runs", "b", "c"].map(|n| of(n).from), [From::Package, From::Package, From::Linked, From::Own]);
        assert_eq!(["a", "runs", "b", "c"].map(|n| of(n).on(&[])), [true, false, false, false]);
        assert!(of("runs").on(&["runs".into()]) && of("c").on(&["c".into()]));
        // Remove takes a link away, never what it leads to; a package's isn't touched.
        for (name, gone) in [("a", false), ("b", true), ("c", true)] {
            assert_eq!(remove(&dir.join("plugins").join(name)).is_ok(), gone);
            assert_eq!(dir.join("plugins").join(name).symlink_metadata().is_err(), gone);
        }
        assert!(home.join("a/plugin.nami").exists() && dir.join("mine/b/plugin.nami").exists());
        // Its name is the link's, its files where that leads.
        assert_eq!((of("a").id.as_str(), of("a").dir), ("a", home.join("a").canonicalize().unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_removed_one_was_allowed_is_forgotten() {
        let dir = std::env::temp_dir().join(format!("nami-plugin-gone-{}", std::process::id()));
        for d in ["allowed", "plugins/here"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["here.json", "gone.json"] {
            std::fs::write(dir.join("allowed").join(f), "{}").unwrap();
        }
        let there = |f: &str| dir.join("allowed").join(f).exists();
        let mut gone = std::collections::HashMap::new();
        forget_in(&dir.join("allowed"), &[dir.join("plugins")], &mut gone, GONE);
        assert!(there("gone.json"), "not at once: an update may be under way");
        forget_in(&dir.join("allowed"), &[dir.join("plugins")], &mut gone, std::time::Duration::ZERO);
        assert!(!there("gone.json") && there("here.json"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
