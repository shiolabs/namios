//! Components: folders with a component.nami in ~/.local/share/nami/components, /etc/namios/components or
//! share/namios/components of a package of the system's.
//! Its file says what to show (`lang::component`), and it's run sealed off (`component_run`).

use std::path::{Component as Within, Path, PathBuf};

use crate::lang::component as lang;

#[derive(Clone, PartialEq)]
pub struct Component {
    pub id: String,
    pub name: String,
    pub about: String,
    pub dir: PathBuf,
    /// None: one from before, whose bar or widget has a command. It's listed and never run.
    pub program: Option<Program>,
    pub from: From,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum From {
    /// The system's: in /etc/namios/components, or a package's of system.nami.
    Bundled,
    /// A folder the person put there.
    Own,
    /// A link the person made, or to a package folder of their own.
    Linked,
    /// A package's: a link into nami's profile.
    Package,
}

impl Component {
    /// One a package installed is on because it's installed.
    pub fn on(&self, listed: &[String]) -> bool {
        self.always_on() || listed.contains(&self.id)
    }

    pub fn always_on(&self) -> bool {
        self.program.is_some() && (self.from == From::Package || self.is_item())
    }

    /// One of the bar's items, made as a component: the bar's lists say whether it's there.
    pub fn is_item(&self) -> bool {
        is_item(&self.id, self.from)
    }

    /// The icon it has in the bar, else beside the clock, whatever it shows there now.
    pub fn icon(&self) -> &str {
        use lang::program::BarItem;
        fn first(items: &[BarItem]) -> Option<&str> {
            items.iter().find_map(|i| match i {
                BarItem::Icon(i) => Some(i.as_str()),
                BarItem::If { then, other, .. } => first(then).or_else(|| first(other)),
                _ => None,
            })
        }
        self.program.as_ref().and_then(|p| Some(p.program.tile_icon.as_str()).filter(|i| !i.is_empty()).or_else(|| first(&p.program.bar)).or_else(|| first(&p.program.island))).filter(|i| crate::component_tree::ICONS.contains(i)).unwrap_or("plug")
    }

    /// Where it's listed: its folder, or the link to it.
    pub fn entry(&self) -> PathBuf {
        let [now, before] = with_before(own_folder()).map(|f| f.join(&self.id));
        if now.symlink_metadata().is_err() && before.symlink_metadata().is_ok() { before } else { now }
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
    /// Its view opens in place of Control Center.
    pub control_center: bool,
    /// It stands where namiOS's Dock would.
    pub dock: bool,
    /// It stands somewhere on the screen.
    pub screen: bool,
    pub island: bool,
    pub launcher: bool,
    /// Its widget's size, when it has one.
    pub widget: Option<crate::widget_layout::Size>,
    /// The size its tile of Control Center starts with, when it has one.
    pub tile: Option<crate::control_tiles::Size>,
    pub access: Access,
    pub program: lang::program::Program,
    /// What likely isn't meant, for `check`.
    pub notes: Vec<String>,
    /// Those a command sent with a view it shows, by the names the view has for them.
    pub pictures: Pictures,
}

impl Program {
    /// Whether it has a panel, which its view is in.
    pub fn panel(&self) -> bool {
        self.bar || self.control_center
    }
}

pub type Pictures = std::sync::Arc<std::collections::BTreeMap<String, Vec<u8>>>;

#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Access {
    pub commands: Vec<String>,
    pub network: Vec<String>,
    /// Whether it reads folders or files of the person's.
    #[serde(default)]
    pub files: bool,
    /// Whether it's given what's typed in Search.
    #[serde(default)]
    pub typed: bool,
    /// What it changes on the desktop at a press, by its names in the language's `DESKTOP`.
    #[serde(default)]
    pub desktop: Vec<String>,
    /// Whether a press can open a page in the browser, at an address it makes up.
    #[serde(default)]
    pub links: bool,
}

impl Access {
    /// It reaches only the desktop, and nothing it sees there can leave it: it runs sealed off,
    /// with no host, no program and no address to send it to. Nobody is asked about one of these,
    /// unless it's given something of `PRIVATE`.
    pub fn stays_here(&self) -> bool {
        let private = self.desktop.iter().any(|d| lang::program::PRIVATE.contains(&d.as_str()));
        !private && self.commands.is_empty() && self.network.is_empty() && !self.files && !self.typed && (self.desktop.is_empty() || !self.links)
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.network.is_empty() && !self.files && !self.typed && self.desktop.is_empty()
    }

    fn covers(&self, asked: &Access) -> bool {
        asked.commands.iter().all(|c| self.commands.contains(c)) && asked.network.iter().all(|h| self.network.contains(h)) && (self.files || !asked.files) && (self.typed || !asked.typed) && asked.desktop.iter().all(|d| self.desktop.contains(d)) && (self.links || !asked.links || asked.desktop.is_empty())
    }

    /// What it means, a line each.
    pub fn said(&self) -> Vec<String> {
        let commands = self.commands.iter().map(|c| format!("Runs {c}: {}", command_can(c)));
        let network = self.network.iter().map(|h| format!("Sends data to and receives data from {h}."));
        commands.chain(network).chain(self.files.then(|| "Reads folders of yours, which it names itself.".to_string())).chain(self.typed.then(|| "Reads what you type in Search.".to_string()))
            .chain(self.desktop.iter().filter_map(|d| lang::program::desktop_function(d)).map(|d| d.does.to_string()))
            .chain((self.links && !self.desktop.is_empty()).then(|| "Opens web pages when you press it.".to_string()))
            .collect()
    }
}

/// What one that reaches something of the computer (`component_box::reaches`) can do there: all the
/// command can, not only what the component is for.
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
        "dictate" => "it can see whether dictation is on, and stop or cancel it.",
        "dictation-model" => "it can download and remove dictation's speech model.",
        "udisksctl" => "it can mount, eject and erase drives.",
        _ => "it reads and changes settings of this computer.",
    }
}

/// The system's, which an administrator put there.
const SYSTEM: [&str; 2] = ["/etc/namios/components", "/run/current-system/sw/share/namios/components"];

/// `folder`, and what it was called before 0.52, which is still read.
fn with_before(folder: PathBuf) -> [PathBuf; 2] {
    let before = folder.with_file_name("plugins");
    [folder, before]
}

/// Where the person's are, and the computer's.
fn folders() -> Vec<(PathBuf, bool)> {
    std::iter::once((own_folder(), true)).chain(SYSTEM.map(|s| (PathBuf::from(s), false))).flat_map(|(f, own)| with_before(f).map(|f| (f, own))).collect()
}

/// A component's file in `dir`: component.nami, or plugin.nami from before 0.52.
pub fn file_in(dir: &Path) -> PathBuf {
    let [now, before] = lang::FILES.map(|f| crate::nami::existing(dir.join(f)));
    if !now.exists() && before.exists() { before } else { now }
}

pub fn own_folder() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/nami/components")
}

/// The most a file of a component's can be.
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
    // (Wherever a click is in it.)
    let links = serde_json::to_string(p).map_or(true, |t| t.contains("\"link.open\""));
    let mut out = Access { network: p.hosts.clone(), links, ..Default::default() };
    for f in p.functions.values() {
        if lang::program::desktop_function(&f.desktop).is_some_and(|d| !d.does.is_empty()) {
            out.desktop.push(f.desktop.clone());
        }
        out.files |= !f.files.is_empty();
        for c in &f.commands {
            // (One that reaches nothing has only what the function is given: component_box.)
            if !out.commands.contains(c) && !crate::component_box::reaches(c).is_empty() {
                out.commands.push(c.clone());
            }
        }
    }
    out
}

fn is_item(id: &str, from: From) -> bool {
    from == From::Bundled && crate::bar_items::is_item(id)
}

/// `None` if its file isn't right.
pub fn read(dir: PathBuf, from: From) -> Option<Component> {
    read_saying(dir, from, &mut Vec::new())
}

/// `read`, with what's wrong in its file.
pub fn read_saying(dir: PathBuf, from: From, wrong: &mut Vec<String>) -> Option<Component> {
    let id = dir.file_name()?.to_str()?.to_string();
    // Where a link leads now: what's read, shown and run is one version, also while it's updated.
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    let file = file_in(&dir);
    let text = text_of(&file).map_err(|e| wrong.push(format!("couldn't be read: {e}"))).ok()?;
    let before = |name: String| Component { name, about: String::new(), id: id.clone(), dir: dir.clone(), program: None, from };
    if crate::lang::is(&text) {
        let inside = |at: &str| Path::new(at).components().all(|c| matches!(c, Within::CurDir | Within::Normal(_)));
        match lang::read(&text, &|at| inside(at).then(|| text_of(&dir.join(at)).ok()).flatten()) {
            Err(all) => {
                wrong.extend(all.iter().map(|m| format!("{}: {}{}", m.line, m.message, m.hint.as_ref().map(|h| format!("\n    {h}")).unwrap_or_default())));
                return lang::from_before(&text).map(before);
            }
            Ok(p) => {
                let shows = |place: &str| p.places.iter().any(|x| x == place);
                let widget = shows("widget").then(|| crate::widget_layout::Size::of(&p.program.size).unwrap_or(crate::widget_layout::Size::Medium));
                let tile = shows("control-center-tile").then(|| crate::control_tiles::Size::of(&p.program.tile_size).unwrap_or(crate::control_tiles::Size::Small));
                let mut access = Access { typed: shows("launcher"), ..access(&p.program) };
                // namiOS's own item does what the bar did before it: nothing to ask.
                if is_item(&id, from) {
                    access.desktop.clear();
                }
                let program = Program { bar: shows("bar"), settings: shows("settings"), control_center: shows("control-center"), dock: shows("dock"), screen: shows("screen"), island: shows("island"), launcher: shows("launcher"), widget, tile, access, program: p.program, notes: p.notes, pictures: Default::default() };
                return Some(Component { name: p.name, about: p.about, id, dir, program: Some(program), from });
            }
        }
    }
    // In YAML there are only those from before.
    let top: serde_yaml::Value = crate::nami::yaml(&text).map_err(|e| wrong.push(e.to_string())).ok()?;
    wrong.push("a component is written in nami's language: nami component new makes one.".into());
    ["bar", "widget"].iter().any(|k| top[*k]["run"].is_string()).then(|| before(top["name"].as_str().unwrap_or(&id).to_string()))
}

/// What `nami desktop show` was given, and whether it could stay as a component.
pub fn shown(text: &str, pictures: Pictures) -> Result<(Component, bool), String> {
    if text.len() as u64 > FILE {
        return Err(format!("It's larger than {} KB.", FILE / 1024));
    }
    let p = lang::read_shown(text).map_err(|all| all.iter().map(|m| format!("{}: {}{}", m.line, m.message, m.hint.as_ref().map(|h| format!(". {h}")).unwrap_or_default())).collect::<Vec<_>>().join("\n"))?;
    let stays = lang::read(text, &|_| None).is_ok();
    // (Not a name a folder of components can have, so it's never another component's data.)
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = format!(".shown-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    Ok((Component { id, name: p.name, about: p.about, dir: PathBuf::new(), program: Some(Program { program: p.program, notes: p.notes, pictures, ..Default::default() }), from: From::Own }, stays))
}

/// Keeps what was shown as a component of the person's; its folder's name.
pub fn keep(name: &str, text: &str, pictures: &Pictures) -> std::io::Result<String> {
    let word: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let word = word.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let word = if word.is_empty() || crate::bar_items::is_item(&word) { format!("my-{word}").trim_end_matches('-').to_string() } else { word };
    std::fs::create_dir_all(own_folder())?;
    for n in 1..100 {
        let id = if n == 1 { word.clone() } else { format!("{word}-{n}") };
        match std::fs::create_dir(own_folder().join(&id)) {
            Ok(()) => {
                let dir = own_folder().join(&id);
                for (name, bytes) in pictures.iter().filter(|(n, _)| Path::new(n).components().all(|c| matches!(c, Within::Normal(_))) && *n != "component.nami") {
                    let to = dir.join(name);
                    std::fs::create_dir_all(to.parent().unwrap_or(&dir))?;
                    std::fs::write(to, bytes)?;
                }
                return std::fs::write(dir.join("component.nami"), text).map(|()| id);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("there are a hundred of that name"))
}

/// The access a person has allowed is kept outside the component's reach. One that asks for more
/// since isn't started until it's allowed again.
fn allowed_file(id: &str) -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/state"));
    crate::component_run::moved(state.join("nami/component-access"), "plugin-access").join(format!("{id}.json"))
}

pub fn is_allowed(id: &str, access: &Access) -> bool {
    access.stays_here() || std::fs::read_to_string(allowed_file(id)).ok().and_then(|t| serde_json::from_str::<Access>(&t).ok()).is_some_and(|had| had.covers(access))
}

pub fn allow(id: &str, access: &Access) -> std::io::Result<()> {
    let file = allowed_file(id);
    std::fs::create_dir_all(file.parent().expect("a folder"))?;
    std::fs::write(file, serde_json::to_string(access)?)
}

/// How long a component is gone before what it was allowed is forgotten. (An update changes its link
/// at once; an apply that fails and is undone takes longer.)
const GONE: std::time::Duration = std::time::Duration::from_secs(120);

/// Another component that takes a removed one's name asks for itself. Called now and then; `gone`
/// is kept between the calls.
pub fn forget_removed(gone: &mut std::collections::HashMap<String, std::time::Instant>) {
    let folder = allowed_file("x").parent().map(Path::to_path_buf).unwrap_or_default();
    forget_in(&folder, &folders().into_iter().map(|(f, _)| f).collect::<Vec<_>>(), gone, GONE)
}

fn forget_in(allowed: &Path, components: &[PathBuf], gone: &mut std::collections::HashMap<String, std::time::Instant>, after: std::time::Duration) {
    let ids: Vec<String> = std::fs::read_dir(allowed).into_iter().flatten().flatten().filter_map(|f| f.file_name().to_str()?.strip_suffix(".json").map(String::from)).collect();
    gone.retain(|id, _| ids.contains(id));
    for id in ids {
        if components.iter().any(|d| d.join(&id).symlink_metadata().is_ok()) {
            gone.remove(&id);
        } else if gone.entry(id.clone()).or_insert_with(std::time::Instant::now).elapsed() >= after {
            let _ = std::fs::remove_file(allowed.join(format!("{id}.json")));
        }
    }
}

/// A user component hides a system one with the same folder name.
pub fn all() -> Vec<Component> {
    let mut found: Vec<Component> = Vec::new();
    for (folder, own) in folders() {
        for dir in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let from = if own { from_of(&dir.path()) } else { From::Bundled };
            if let Some(component) = read(dir.path(), from) {
                if !found.iter().any(|p| p.id == component.id) {
                    found.push(component);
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

    fn reading(text: &str) -> (Option<Component>, Vec<String>) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("nami-component-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("component.nami"), text).unwrap();
        let mut wrong = Vec::new();
        let read = read_saying(dir.clone(), From::Own, &mut wrong);
        std::fs::remove_dir_all(&dir).unwrap();
        (read, wrong)
    }

    #[test]
    fn only_what_can_leave_is_asked_about() {
        let sees = Access { desktop: vec!["windows.all".into()], ..Default::default() };
        assert!(sees.stays_here());
        // What was copied is asked about in any case, also of one that was allowed something else.
        let clips = Access { desktop: vec!["clipboard.history".into()], ..Default::default() };
        assert!(!clips.stays_here() && !sees.covers(&clips) && clips.said()[0].starts_with("Reads your clipboard history"));
        assert!(!Access { links: true, ..sees.clone() }.stays_here());
        assert!(!Access { network: vec!["a.example".into()], ..sees.clone() }.stays_here());
        assert!(Access { links: true, ..Default::default() }.stays_here());
        // Allowed before it had a link: asks again.
        assert!(!sees.covers(&Access { links: true, ..sees.clone() }));
    }

    #[test]
    fn a_link_in_any_click_is_found() {
        let of = |click: &str| {
            let module = click.split('.').next().unwrap();
            let text = format!("from desktop import {module}\n\ncomponent \"A\" {{\n\tplaces {{\n\t\tsettings\n\t}}\n\tdata {{\n\t\ta \"x\"\n\t}}\n\tview {{\n\t\tbutton \"Go\" {{\n\t\t\tclick {{\n\t\t\t\t{click}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n");
            access(&lang::read(&text, &|_| None).unwrap_or_else(|e| panic!("{e:?}")).program).links
        };
        assert!(of("link.open \"https://a.example/{a}\""));
        assert!(!of("clipboard.copy a"));
    }

    #[test]
    fn the_examples_and_what_they_reach() {
        let example = |name: &str| {
            let mut wrong = Vec::new();
            let p = read_saying(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../namios/examples/components")).join(name), From::Own, &mut wrong);
            assert_eq!(wrong, Vec::<String>::new(), "{name}");
            p.unwrap().program.unwrap()
        };
        let dns = example("dns");
        assert_eq!((dns.bar, dns.settings), (false, true));
        assert_eq!(dns.access, Access { commands: vec!["nmcli".into()], ..Default::default() });
        assert_eq!(dns.access.said(), ["Runs nmcli: it can change all network settings of this computer, and read saved Wi-Fi passwords."]);
        assert!(example("packages/disk-usage/component").access.files && example("packages/time-tracking/component").access.is_empty() && example("packages/pomodoro/component").access.is_empty());
        assert_eq!(example("weather").access.network.len(), 2);
        let dock = example("packages/meter-dock/component");
        assert_eq!((dock.dock, dock.bar, dock.access.said()), (true, false, vec!["Sees which apps are open.".to_string(), "Opens apps.".into()]));
        // One for each panel. Only the clipboard's is asked about.
        for (name, panel) in [("airwaves", "network"), ("mixer", "sound"), ("reserve", "battery"), ("hush", "do-not-disturb"), ("clips", "clipboard"), ("sign-off", "power"), ("key-list", "shortcuts"), ("stickers", "emoji")] {
            let p = example(&format!("packages/{name}/component"));
            assert_eq!((p.program.screen_at.panel.as_str(), p.access.stays_here()), (panel, panel != "clipboard"), "{name}");
        }
        // Our own first ones ask for nothing that has to be thought about.
        for (name, network) in [("currency", 1), ("days-left", 0), ("electricity-price", 1), ("pull-requests", 1)] {
            let p = example(&format!("packages/{name}/component"));
            assert_eq!((p.access.commands.len(), p.access.network.len(), p.access.files), (0, network, false), "{name}");
            assert!(p.widget.is_some(), "{name}");
        }
    }

    #[test]
    fn the_components_from_before_are_listed_and_not_run() {
        for text in ["component \"Free space\" {\n\tbar {\n\t\trun \"df -h\"\n\t}\n}\n", "name: Free space\nbar:\n  run: df -h\n"] {
            let (p, wrong) = reading(text);
            let p = p.unwrap();
            assert!(p.name == "Free space" && p.program.is_none() && wrong.len() == 1, "{wrong:?}");
        }
        assert!(reading("name: Free space\n").0.is_none());
    }

    /// Its file's name and its word until 0.52.
    #[test]
    fn a_file_from_before_is_read_the_same() {
        let dir = std::env::temp_dir().join(format!("nami-component-before-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("clock")).unwrap();
        std::fs::write(dir.join("clock/plugin.nami"), "plugin \"Clock\" {\n\tplaces {\n\t\tsettings\n\t}\n\tview {\n\t\ttext \"Hello\"\n\t}\n}\n").unwrap();
        let mut wrong = Vec::new();
        let p = read_saying(dir.join("clock"), From::Own, &mut wrong).unwrap();
        assert!(wrong.is_empty() && p.name == "Clock" && p.program.is_some_and(|p| p.settings), "{wrong:?}");
        // What it kept and was allowed comes along, once.
        std::fs::create_dir_all(dir.join("plugin-data/clock")).unwrap();
        let data = crate::component_run::moved(dir.join("component-data"), "plugin-data");
        assert!(data.join("clock").is_dir() && !dir.join("plugin-data").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_can_be_control_center() {
        let p = reading("component \"A\" {\n\tplaces {\n\t\tcontrol-center\n\t}\n\tview {\n\t\ttext \"Hi\"\n\t}\n}\n").0.unwrap().program.unwrap();
        assert_eq!((p.control_center, p.panel(), p.bar), (true, true, false));
    }

    #[test]
    fn what_is_wrong_is_said() {
        let said = |text: &str| reading(text).1.join("\n");
        assert!(said("component \"A\" {\n}\n").contains("places is missing"));
        assert!(said("component \"A\" {\n\tplaces {\n\t\ttaskbar\n\t}\n}\n").contains("places has no taskbar. It has one or more of: bar, control-center, control-center-tile, dock, island, launcher, screen, widget, settings"));
        // A package's file outside its folder isn't read.
        assert!(said("from ./../../x import y\ncomponent \"A\" {\n\tplaces {\n\t\tsettings\n\t}\n\tdata {\n\t\ta y.b\n\t}\n\tview {\n\t\trow \"A\" a\n\t}\n}\n").contains("there's no ./../../x/y/package.nami"));
    }

    #[test]
    fn more_access_is_asked_for_again() {
        let had = Access { commands: vec!["systemctl".into()], network: vec!["api.example.com".into()], files: true, typed: false, links: false, desktop: Vec::new() };
        assert!(!had.covers(&Access { typed: true, ..had.clone() }));
        assert!(!had.covers(&Access { desktop: vec!["keyboard.next-layout".into()], ..had.clone() }));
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
        let dir = std::env::temp_dir().join(format!("nami-component-from-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let component = |at: &Path, text: &str| {
            std::fs::create_dir_all(at).unwrap();
            std::fs::write(at.join("component.nami"), text).unwrap();
        };
        let shown = "component \"A\" {\n\tplaces {\n\t\tsettings\n\t}\n\tview {\n\t\ttext \"Hello\"\n\t}\n}\n";
        let home = dir.join("nami/profiles/per-user/ada/default/.home/.local/share/nami/components");
        component(&home.join("a"), shown);
        component(&home.join("runs"), "component \"B\" {\n\tbar {\n\t\trun \"date\"\n\t}\n}\n");
        component(&dir.join("mine/b"), shown);
        component(&dir.join("components/c"), shown);
        for (to, name) in [(home.join("a"), "a"), (home.join("runs"), "runs"), (dir.join("mine/b"), "b")] {
            std::os::unix::fs::symlink(to, dir.join("components").join(name)).unwrap();
        }
        let of = |name: &str| read(dir.join("components").join(name), from_of(&dir.join("components").join(name))).unwrap();
        assert_eq!(["a", "runs", "b", "c"].map(|n| of(n).from), [From::Package, From::Package, From::Linked, From::Own]);
        assert_eq!(["a", "runs", "b", "c"].map(|n| of(n).on(&[])), [true, false, false, false]);
        assert!(of("runs").on(&["runs".into()]) && of("c").on(&["c".into()]));
        // Remove takes a link away, never what it leads to; a package's isn't touched.
        for (name, gone) in [("a", false), ("b", true), ("c", true)] {
            assert_eq!(remove(&dir.join("components").join(name)).is_ok(), gone);
            assert_eq!(dir.join("components").join(name).symlink_metadata().is_err(), gone);
        }
        assert!(home.join("a/component.nami").exists() && dir.join("mine/b/component.nami").exists());
        // Its name is the link's, its files where that leads.
        assert_eq!((of("a").id.as_str(), of("a").dir), ("a", home.join("a").canonicalize().unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_removed_one_was_allowed_is_forgotten() {
        let dir = std::env::temp_dir().join(format!("nami-component-gone-{}", std::process::id()));
        for d in ["allowed", "components/here"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["here.json", "gone.json"] {
            std::fs::write(dir.join("allowed").join(f), "{}").unwrap();
        }
        let there = |f: &str| dir.join("allowed").join(f).exists();
        let mut gone = std::collections::HashMap::new();
        forget_in(&dir.join("allowed"), &[dir.join("components")], &mut gone, GONE);
        assert!(there("gone.json"), "not at once: an update may be under way");
        forget_in(&dir.join("allowed"), &[dir.join("components")], &mut gone, std::time::Duration::ZERO);
        assert!(!there("gone.json") && there("here.json"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
