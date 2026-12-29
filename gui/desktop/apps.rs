//! Installed apps from their desktop entries: names, icons, search, usage, child filter, launching.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

const SWITCHER_ICON: f32 = 64.;

/// Every icon size (points) the desktop draws; prerendered for each app (`pictures`).
const DRAWN_AT: [f32; 10] = [16., 22., 32., 36., 44., 56., SWITCHER_ICON, crate::all_apps::ICONS[0], crate::all_apps::ICONS[1], crate::all_apps::ICONS[2]];

pub struct App {
    pub id: String,
    pub name: String,
    pub icon: Option<PathBuf>,
    /// Exec takes files (%f/%F/%u/%U), so files can be dropped on it in the Dock.
    pub opens_files: bool,
}

pub fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join(".local/share"));
    }
    let list = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/run/current-system/sw/share".into());
    dirs.extend(list.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    // XDG_DATA_DIRS lacks these if the session started before the first Flatpak install.
    for d in flatpak_exports() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

pub fn flatpak_exports() -> Vec<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
    data.map(|d| d.join("flatpak/exports/share")).into_iter().chain([PathBuf::from("/var/lib/flatpak/exports/share")]).collect()
}

/// Each lookup scans hundreds of dirs; cleared when the app list reloads.
static ICONS: std::sync::Mutex<Option<HashMap<(String, &'static str), Option<PathBuf>>>> = std::sync::Mutex::new(None);

fn remembered(name: &str, how: &'static str, look: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    let key = (name.to_string(), how);
    if let Some(found) = ICONS.lock().ok().and_then(|i| i.as_ref()?.get(&key).cloned()) {
        return found;
    }
    let found = look();
    if let Ok(mut icons) = ICONS.lock() {
        icons.get_or_insert_with(HashMap::new).insert(key, found.clone());
    }
    found
}

/// Theme first, then app-provided icons. Skips .xpm, which can't be drawn.
fn icon_file(name: &str) -> Option<PathBuf> {
    if name.starts_with('/') {
        let path = Path::new(name);
        if path.extension().is_some_and(|e| e == "xpm") {
            return path.file_stem().and_then(|s| icon_file(&s.to_string_lossy()));
        }
        return Some(path.to_path_buf()).filter(|p| p.is_file());
    }
    remembered(name, "app", || icon_file_now(name))
}

fn icon_file_now(name: &str) -> Option<PathBuf> {
    const SIZES: [&str; 14] = ["scalable", "512x512", "256x256", "192x192", "128x128", "96x96", "72x72", "64x64", "48x48", "36x36", "32x32", "24x24", "22x22", "16x16"];
    for dir in data_dirs() {
        for theme in ["nami", "hicolor", "Adwaita"] {
            for size in SIZES {
                for ext in ["svg", "png"] {
                    let file = dir.join("icons").join(theme).join(size).join("apps").join(format!("{name}.{ext}"));
                    if file.is_file() {
                        return Some(file);
                    }
                }
            }
        }
        for ext in ["svg", "png"] {
            let file = dir.join("pixmaps").join(format!("{name}.{ext}"));
            if file.is_file() {
                return Some(file);
            }
        }
    }
    None
}

pub fn tray_icon(name: &str, theme_path: &str) -> Option<PathBuf> {
    if theme_path.is_empty() && !name.starts_with('/') {
        return remembered(name, "tray", || tray_icon_now(name, theme_path));
    }
    tray_icon_now(name, theme_path)
}

fn tray_icon_now(name: &str, theme_path: &str) -> Option<PathBuf> {
    if !theme_path.is_empty() {
        for ext in ["svg", "png"] {
            let file = Path::new(theme_path).join(format!("{name}.{ext}"));
            if file.is_file() {
                return Some(file);
            }
        }
        for entry in walk(Path::new(theme_path), 4) {
            let stem = entry.file_stem().is_some_and(|s| s == name);
            if stem && entry.extension().is_some_and(|e| e == "svg" || e == "png") {
                return Some(entry);
            }
        }
    }
    icon_file(name).or_else(|| {
        for dir in data_dirs() {
            for theme in ["nami", "hicolor", "Adwaita"] {
                for entry in walk(&dir.join("icons").join(theme), 3) {
                    let stem = entry.file_stem().is_some_and(|s| s == name);
                    if stem && entry.extension().is_some_and(|e| e == "svg" || e == "png") {
                        return Some(entry);
                    }
                }
            }
        }
        None
    })
}

fn walk(dir: &Path, depth: u32) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                files.extend(walk(&path, depth - 1));
            }
        } else {
            files.push(path);
        }
    }
    files
}

/// Excludes action sections and comments above it.
fn main_section(text: &str) -> &str {
    let rest = text.find("[Desktop Entry]").map_or(text, |at| &text[at..]);
    rest.get(1..).and_then(|r| r.find("\n[")).map_or(rest, |end| &rest[..end + 1])
}

/// Against XDG_CURRENT_DESKTOP; `niri` if unset.
fn not_here(list: &str) -> bool {
    let current = std::env::var("XDG_CURRENT_DESKTOP").ok().filter(|d| !d.trim().is_empty()).unwrap_or_else(|| "niri".into());
    not_shown_in(list, &current)
}

fn not_shown_in(list: &str, current: &str) -> bool {
    let current: Vec<&str> = current.split(':').map(str::trim).filter(|d| !d.is_empty()).collect();
    list.split(';').map(str::trim).any(|d| !d.is_empty() && current.iter().any(|c| c.eq_ignore_ascii_case(d)))
}

fn entry_field(text: &str, key: &str) -> Option<String> {
    let main = main_section(text);
    main.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(|v| v.trim().to_string())
}

/// Apps a child account may not use (`without:`), as AccountsService holds them for malcontent.
#[derive(Clone, Default)]
struct Filter {
    /// `true`: allowlist; `false`: blocklist.
    allow: bool,
    programs: Vec<String>,
}

static FILTER: std::sync::Mutex<Option<Filter>> = std::sync::Mutex::new(None);
static KEPT_OFF: std::sync::Mutex<Option<HashMap<String, bool>>> = std::sync::Mutex::new(None);

impl Filter {
    /// Empty if none: not a child, or no malcontent.
    fn read() -> Filter {
        let path = format!("/org/freedesktop/Accounts/User{}", unsafe { libc::getuid() });
        let said = crate::bounded::text("busctl", &["--system", "--json=short", "get-property", "org.freedesktop.Accounts", &path, "com.endlessm.ParentalControls.AppFilter", "AppFilter"], std::time::Duration::from_secs(3));
        Filter::of(&said)
    }

    /// busctl JSON: `{"type":"(bas)","data":[false,["/x/bin/a"]]}`; adds symlink targets.
    fn of(said: &str) -> Filter {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(said) else { return Filter::default() };
        let allow = v["data"][0].as_bool().unwrap_or(false);
        let mut programs: Vec<String> = v["data"][1].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default();
        let real: Vec<String> = programs.iter().filter_map(|p| std::fs::canonicalize(p).ok()).map(|p| p.to_string_lossy().into_owned()).collect();
        programs.extend(real);
        Filter { allow, programs }
    }

    fn keeps_off(&self, exec: &str) -> bool {
        if !self.allow && self.programs.is_empty() {
            return false;
        }
        let Some(program) = program_of(exec) else { return self.allow };
        let listed = places_of(&program).iter().any(|p| self.programs.contains(p));
        if self.allow { !listed } else { listed }
    }
}

/// Skips `env` and its assignments.
fn program_of(exec: &str) -> Option<String> {
    let mut words = exec.split_whitespace().map(|w| w.trim_matches(|c| c == '"' || c == '\''));
    let mut first = words.next()?;
    if first.rsplit('/').next() == Some("env") {
        first = words.find(|w| !w.contains('=') && !w.starts_with('-'))?;
    }
    (!first.is_empty() && !first.contains('%')).then(|| first.to_string())
}

fn places_of(program: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |p: PathBuf| {
        if let Ok(real) = std::fs::canonicalize(&p) {
            out.push(real.to_string_lossy().into_owned());
        }
        out.push(p.to_string_lossy().into_owned());
    };
    if program.starts_with('/') {
        add(PathBuf::from(program));
        return out;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path).chain([PathBuf::from("/run/current-system/sw/bin"), PathBuf::from("/run/wrappers/bin")]) {
        add(dir.join(program));
    }
    out
}

fn filter() -> Filter {
    let Ok(mut f) = FILTER.lock() else { return Filter::default() };
    f.get_or_insert_with(Filter::read).clone()
}

pub fn kept_off(id: &str) -> bool {
    let f = filter();
    if !f.allow && f.programs.is_empty() {
        return false;
    }
    let mut known = KEPT_OFF.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *known.get_or_insert_with(HashMap::new).entry(id.to_lowercase()).or_insert_with(|| entry_text(id).and_then(|t| entry_field(&t, "Exec")).is_some_and(|e| f.keeps_off(&e)))
}

/// By window app id.
#[derive(Default)]
pub struct Apps {
    known: HashMap<String, Option<std::rc::Rc<App>>>,
    /// So a newly installed app is found instead of a cached miss.
    changed: Option<std::time::SystemTime>,
    /// The index's rebuild this was found with.
    built: u64,
}

fn menus_changed() -> Option<std::time::SystemTime> {
    data_dirs().iter().filter_map(|d| std::fs::metadata(d.join("applications")).ok()?.modified().ok()).max()
}

/// namios-shell's nami-apps.desktop: opens Settings at Apps.
pub const APPS: &str = "nami-apps";

/// Settings' window titled "Apps" counts as Apps.
pub fn app_of_window<'a>(app_id: &'a str, title: &str) -> &'a str {
    if app_id == "nami-gui" && title == "Apps" { APPS } else { app_id }
}

/// For windows with no entry of their own (Files' Quick Look); the Dock omits them.
pub fn part_of(app_id: &str) -> Option<&'static str> {
    match app_id {
        "org.gnome.NautilusPreviewer" => Some("org.gnome.Nautilus"),
        _ => None,
    }
}

impl Apps {
    pub fn find(&mut self, app_id: &str) -> Option<std::rc::Rc<App>> {
        // A rebuilt index may know what was missed before.
        let built = BUILT.load(std::sync::atomic::Ordering::Relaxed);
        if built != self.built {
            self.built = built;
            self.known.retain(|_, a| a.is_some());
        }
        if let Some(found) = self.known.get(app_id) {
            if found.is_some() {
                return found.clone();
            }
            let now = menus_changed();
            if now == self.changed {
                return None;
            }
            self.changed = now;
            self.known.retain(|_, a| a.is_some());
        }
        let found = Self::look(app_id).map(std::rc::Rc::new);
        self.known.insert(app_id.to_string(), found.clone());
        found
    }

    pub fn look(app_id: &str) -> Option<App> {
        let wanted = app_id.to_lowercase();
        let found = {
            let mut index = INDEX.lock().ok()?;
            let known = index.get_or_insert_with(Index::read);
            // Reading every .desktop file takes long after an install: rebuilt on a thread while
            // the Dock goes on with the old index (BUILT tells it to look again).
            if known.find(&wanted).is_none() && known.folders != Index::folders() && !REBUILDING.swap(true, std::sync::atomic::Ordering::Relaxed) {
                std::thread::spawn(|| {
                    let fresh = Index::read();
                    if let Ok(mut index) = INDEX.lock() {
                        *index = Some(fresh);
                    }
                    BUILT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    REBUILDING.store(false, std::sync::atomic::Ordering::Relaxed);
                });
            }
            known.find(&wanted).cloned()
        }?;
        // Other sizes get their own via `pictures::sharp`.
        let icon = found.icon.and_then(|i| icon_file(&i)).map(|p| crate::pictures::sharp(&p, SWITCHER_ICON));
        Some(App { id: found.id, name: found.name, icon, opens_files: found.opens_files })
    }
}

#[derive(Clone)]
struct Named {
    id: String,
    name: String,
    icon: Option<String>,
    opens_files: bool,
}

/// Keys are lowercase; the first dir in data-dir order wins.
#[derive(Default)]
struct Index {
    by_file: HashMap<String, Named>,
    by_class: HashMap<String, Named>,
    by_program: HashMap<String, Named>,
    /// inkscape for org.inkscape.Inkscape.
    by_short: HashMap<String, Named>,
    folders: Vec<Option<std::time::SystemTime>>,
}

static INDEX: std::sync::Mutex<Option<Index>> = std::sync::Mutex::new(None);
static REBUILDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static BUILT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Index {
    fn folders() -> Vec<Option<std::time::SystemTime>> {
        data_dirs().iter().map(|d| std::fs::metadata(d.join("applications")).and_then(|m| m.modified()).ok()).collect()
    }

    /// By file name, class, program or short name, then each word last first (Java apps report
    /// their main class).
    fn find(&self, wanted: &str) -> Option<&Named> {
        let one = |w: &str| self.by_file.get(w).or_else(|| self.by_class.get(w)).or_else(|| self.by_program.get(w)).or_else(|| self.by_short.get(w));
        // LibreOffice's start window reports `soffice`.
        const ALSO_KNOWN_AS: [(&str, &str); 1] = [("soffice", "libreoffice")];
        let wanted = ALSO_KNOWN_AS.iter().find(|(id, _)| *id == wanted).map_or(wanted, |(_, is)| is);
        one(wanted).or_else(|| {
            const SAY_NOTHING: [&str; 14] = ["org", "com", "net", "io", "github", "gitlab", "gnome", "kde", "desktop", "app", "main", "linux", "client", "launcher"];
            wanted.split(['.', '-', '_', ' ']).rev().filter(|w| w.len() >= 3 && !SAY_NOTHING.contains(w)).find_map(one)
        })
    }

    fn read() -> Index {
        let mut index = Index { folders: Index::folders(), ..Default::default() };
        for dir in data_dirs() {
            for entry in std::fs::read_dir(dir.join("applications")).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "desktop") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                let id = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                index.add(&id, &text);
            }
        }
        index
    }

    /// The first per key wins; NoDisplay entries only by file name and class.
    fn add(&mut self, id: &str, text: &str) {
        let named = Named { id: id.to_string(), name: entry_field(text, "Name").unwrap_or_default(), icon: entry_field(text, "Icon"), opens_files: entry_field(text, "Exec").is_some_and(|e| takes_files(&e)) };
        if let Some(class) = entry_field(text, "StartupWMClass") {
            self.by_class.entry(class.to_lowercase()).or_insert_with(|| named.clone());
        }
        if entry_field(text, "NoDisplay").is_none_or(|v| v != "true") {
            if let Some(program) = entry_field(text, "Exec").and_then(|e| e.split_whitespace().next().and_then(|p| p.rsplit('/').next()).map(str::to_lowercase)) {
                self.by_program.entry(program).or_insert_with(|| named.clone());
            }
            if let Some((_, short)) = id.rsplit_once('.') {
                self.by_short.entry(short.to_lowercase()).or_insert_with(|| named.clone());
            }
        }
        self.by_file.entry(id.to_lowercase()).or_insert(named);
    }
}

#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub about: String,
    keywords: String,
    exec: String,
    terminal: bool,
    pub icon: Option<PathBuf>,
    pub flatpak: bool,
    /// Determine its All Apps kind.
    pub categories: Vec<String>,
    /// PrefersNonDefaultGPU: a game's, Blender's. Started on the other GPU where there's one.
    other_gpu: bool,
}

fn usage_file() -> Option<PathBuf> {
    Some(Path::new(&std::env::var_os("HOME")?).join(".local/state/nami/launcher-used"))
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// (count, last start in Unix seconds), so search never waits on disk.
static USED: std::sync::Mutex<Option<HashMap<String, (u32, u64)>>> = std::sync::Mutex::new(None);

fn usage() -> HashMap<String, (u32, u64)> {
    let mut used = USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    used.get_or_insert_with(usage_read).clone()
}

/// One `count time id` per line; legacy `count id` lines still read.
fn usage_read() -> HashMap<String, (u32, u64)> {
    let text = usage_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    read_usage(&text)
}

fn read_usage(text: &str) -> HashMap<String, (u32, u64)> {
    text.lines().filter_map(|l| {
        let (count, rest) = l.split_once(' ')?;
        let (time, id) = match rest.split_once(' ') {
            Some((time, id)) if time.parse::<u64>().is_ok() => (time.parse().ok()?, id),
            _ => (0, rest),
        };
        Some((id.to_string(), (count.parse().ok()?, time)))
    }).collect()
}

/// Count halved every two weeks since last use.
fn weight(count: u32, last: u64, now: u64) -> f64 {
    const HALF_LIFE: f64 = 14. * 24. * 3600.;
    let age = if last == 0 { HALF_LIFE } else { now.saturating_sub(last) as f64 };
    f64::from(count) * 0.5f64.powf(age / HALF_LIFE)
}

static KNOWN: std::sync::Mutex<Vec<Entry>> = std::sync::Mutex::new(Vec::new());

/// Number of completed reloads; lets callers wait for one.
static LOOKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn looks() -> u64 {
    LOOKS.load(std::sync::atomic::Ordering::Acquire)
}

pub fn look_again() {
    std::thread::spawn(|| {
        // Another process may have written it.
        let used = usage_read();
        if let Ok(mut kept) = USED.lock() {
            *kept = Some(used);
        }
        if let Ok(mut icons) = ICONS.lock() {
            *icons = None;
        }
        if let Ok(mut f) = FILTER.lock() {
            *f = Some(Filter::read());
        }
        if let Ok(mut k) = KEPT_OFF.lock() {
            *k = None;
        }
        let index = Index::read();
        if let Ok(mut known) = INDEX.lock() {
            *known = Some(index);
        }
        let changed = menus_changed();
        let now = all();
        for icon in now.iter().filter_map(|e| e.icon.as_ref()) {
            crate::pictures::ahead(icon, &DRAWN_AT);
        }
        if let Ok(mut known) = KNOWN.lock() {
            *known = now;
        }
        LOOKS.fetch_add(1, std::sync::atomic::Ordering::Release);
        if let Ok(mut at) = KNOWN_AT.lock() {
            *at = changed;
        }
    });
}

static KNOWN_AT: std::sync::Mutex<Option<std::time::SystemTime>> = std::sync::Mutex::new(None);

/// Reloads when an app was just installed or removed, so the change shows at once.
pub fn known() -> Vec<Entry> {
    let changed = menus_changed();
    let fresh = KNOWN_AT.lock().map(|at| *at == changed).unwrap_or(false);
    let there = KNOWN.lock().map(|k| k.clone()).unwrap_or_default();
    if fresh && !there.is_empty() {
        return there;
    }
    let now = all();
    if let Ok(mut known) = KNOWN.lock() {
        *known = now.clone();
    }
    if let Ok(mut at) = KNOWN_AT.lock() {
        *at = changed;
    }
    now
}

/// For duplicate ids the first data dir's entry wins.
pub fn all() -> Vec<Entry> {
    let filter = filter();
    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for dir in data_dirs() {
        for file in std::fs::read_dir(dir.join("applications")).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "desktop") {
                continue;
            }
            let id = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let is = |key: &str| entry_field(&text, key).is_some_and(|v| v == "true");
            if is("NoDisplay") || is("Hidden") || entry_field(&text, "Type").is_some_and(|t| t != "Application") {
                continue;
            }
            // nami.desktop is Settings' entry on other desktops.
            if entry_field(&text, "NotShowIn").is_some_and(|v| not_here(&v)) {
                continue;
            }
            // Program not installed (gvim with only vim).
            let there = |program: &str| std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).exists())) || (program.starts_with('/') && Path::new(program).exists());
            if entry_field(&text, "TryExec").is_some_and(|p| !there(&p)) {
                continue;
            }
            let (Some(name), Some(exec)) = (entry_field(&text, "Name"), entry_field(&text, "Exec")) else { continue };
            if filter.keeps_off(&exec) {
                continue;
            }
            entries.push(Entry {
                id,
                name,
                about: entry_field(&text, "Comment").or_else(|| entry_field(&text, "GenericName")).unwrap_or_default(),
                keywords: entry_field(&text, "Keywords").unwrap_or_default().to_lowercase(),
                exec,
                terminal: is("Terminal"),
                icon: entry_field(&text, "Icon").and_then(|i| icon_file(&i)),
                flatpak: path.to_string_lossy().contains("/flatpak/exports/"),
                categories: entry_field(&text, "Categories").unwrap_or_default().split(';').map(str::trim).filter(|c| !c.is_empty()).map(String::from).collect(),
                other_gpu: is("PrefersNonDefaultGPU"),
            });
        }
    }
    entries
}

fn fit(entry: &Entry, query: &str) -> Option<u32> {
    let name = entry.name.to_lowercase();
    if name == query {
        return Some(100);
    }
    if name.starts_with(query) {
        return Some(90);
    }
    if name.split_whitespace().any(|w| w.starts_with(query)) {
        return Some(80);
    }
    if name.contains(query) {
        return Some(70);
    }
    let initials: String = name.split([' ', '-']).filter_map(|w| w.chars().next()).collect();
    if query.chars().count() >= 2 && initials.starts_with(query) {
        return Some(65);
    }
    if entry.keywords.split(';').any(|k| k.starts_with(query)) {
        return Some(60);
    }
    if entry.about.to_lowercase().contains(query) {
        return Some(40);
    }
    let mut letters = name.chars();
    if query.chars().all(|c| letters.any(|n| n == c)) {
        return Some(20);
    }
    let room = match query.chars().count() {
        0..=3 => return None,
        4..=6 => 1,
        _ => 2,
    };
    name.split_whitespace().any(|word| {
        let start: String = word.chars().take(query.chars().count()).collect();
        slips(query, word) <= room || (word.chars().count() > query.chars().count() && slips(query, &start) <= room)
    }).then_some(10)
}

/// Edit distance with transpositions.
fn slips(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        d[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// (score, index), by score, then recent use, then name.
pub fn find(all: &[Entry], query: &str) -> Vec<(u32, usize)> {
    let query = query.trim().to_lowercase();
    let (used, now) = (usage(), now_seconds());
    let mut found: Vec<(u32, f64, usize)> = all.iter().enumerate().filter_map(|(i, e)| {
        let score = if query.is_empty() { 0 } else { fit(e, &query)? };
        Some((score, used.get(&e.id).map_or(0., |(count, last)| weight(*count, *last, now)), i))
    }).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)).then_with(|| all[a.2].name.to_lowercase().cmp(&all[b.2].name.to_lowercase())));
    found.into_iter().map(|f| (f.0, f.2)).collect()
}

fn exec_line(exec: &str) -> String {
    let mut out = String::new();
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            if chars.next() == Some('%') {
                out.push('%');
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// `SingleMainWindow=true` (desktop entry spec 1.5): it has no New Window.
pub fn single_window(id: &str) -> bool {
    entry_text(id).and_then(|t| entry_field(&t, "SingleMainWindow")).is_some_and(|v| v.trim() == "true")
}

pub fn entry_text(id: &str) -> Option<String> {
    data_dirs().into_iter().find_map(|d| std::fs::read_to_string(d.join("applications").join(format!("{id}.desktop"))).ok())
}

/// `None` if none: relaunching may only raise the existing window.
pub fn new_window_line(text: &str) -> Option<String> {
    let actions = entry_field(text, "Actions")?;
    let field = |part: &str, key: &str| part.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(|v| v.trim().to_string());
    actions.split(';').map(str::trim).filter(|a| !a.is_empty()).find_map(|id| {
        let head = format!("[Desktop Action {id}]");
        let rest = &text[text.find(&head)? + head.len()..];
        let part = rest.find("\n[").map_or(rest, |end| &rest[..end]);
        let named = field(part, "Name").unwrap_or_default().to_lowercase();
        let wanted = matches!(id.to_lowercase().replace('_', "-").as_str(), "new-window" | "newwindow") || named == "new window";
        if !wanted {
            return None;
        }
        field(part, "Exec").map(|e| exec_line(&e)).filter(|l| !l.is_empty())
    })
}

/// From AppStream's latest release, or the program's Nix store path.
pub fn version_of(id: &str, pid: Option<i32>) -> Option<String> {
    let files = |d: &PathBuf| ["metainfo", "appdata"].into_iter().flat_map(move |kind| [d.join("metainfo").join(format!("{id}.{kind}.xml")), d.join("appdata").join(format!("{id}.{kind}.xml"))]).collect::<Vec<_>>();
    let from_appstream = data_dirs().iter().flat_map(files).find_map(|f| std::fs::read_to_string(f).ok());
    from_appstream.as_deref().and_then(latest_release).or_else(|| {
        let program = std::fs::read_link(format!("/proc/{}/exe", pid?)).ok()?;
        version_in_store_path(&program.to_string_lossy())
    })
}

/// Releases are listed newest first.
fn latest_release(xml: &str) -> Option<String> {
    let at = xml.find("<release ").or_else(|| xml.find("<release\n"))?;
    let tag = &xml[at..at + xml[at..].find('>')?];
    let value = tag.split("version=").nth(1)?;
    let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &value[1..];
    Some(value[..value.find(quote)?].to_string()).filter(|v| !v.is_empty())
}

/// The first name part starting with a digit, plus following digit-led parts.
fn version_in_store_path(path: &str) -> Option<String> {
    let name = path.strip_prefix("/nix/store/")?.split('/').next()?;
    let name = name.split_once('-')?.1;
    let digit = |p: &&str| p.starts_with(|c: char| c.is_ascii_digit());
    let version: Vec<&str> = name.split('-').skip_while(|p| !digit(p)).take_while(digit).collect();
    Some(version.join("-")).filter(|v| !v.is_empty())
}

pub fn start(entry: &Entry) {
    start_with(entry, &[]);
}

impl Entry {
    /// Whether one run takes a file, or with `several` all of them.
    pub fn takes(&self, several: bool) -> bool {
        if several { ["%F", "%U"].iter().any(|code| self.exec.contains(code)) } else { takes_files(&self.exec) }
    }

    #[cfg(test)]
    pub fn set_exec(&mut self, exec: &str) {
        self.exec = exec.into();
    }
}

fn takes_files(exec: &str) -> bool {
    ["%f", "%F", "%u", "%U"].iter().any(|code| exec.contains(code))
}

/// Per the desktop entry spec; no shell, so file names are never interpreted.
fn exec_words(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut any) = (false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if quoted => word.extend(chars.next()),
            c if c.is_whitespace() && !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
}

/// %F/%U pass all files to one run, %f/%u one run per file; other codes are dropped.
fn exec_runs(exec: &str, files: &[PathBuf]) -> Vec<Vec<String>> {
    let one_each = !exec.contains("%F") && !exec.contains("%U") && (exec.contains("%f") || exec.contains("%u"));
    let words = exec_words(exec);
    let run = |given: &[PathBuf]| -> Vec<String> {
        let paths: Vec<String> = given.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let uris: Vec<String> = given.iter().map(|p| crate::trash::uri(p)).collect();
        let mut out = Vec::new();
        for w in &words {
            match w.as_str() {
                "%f" | "%F" => out.extend(paths.iter().cloned()),
                "%u" | "%U" => out.extend(uris.iter().cloned()),
                _ if !w.contains('%') => out.push(w.clone()),
                _ => {
                    // A code inside a word (--file=%f): substitute, or drop the word without files.
                    let mut said = String::new();
                    let (mut chars, mut coded) = (w.chars(), false);
                    while let Some(c) = chars.next() {
                        if c != '%' {
                            said.push(c);
                            continue;
                        }
                        match chars.next() {
                            Some('%') => said.push('%'),
                            Some('f' | 'F') if !paths.is_empty() => said.push_str(&paths[0]),
                            Some('u' | 'U') if !uris.is_empty() => said.push_str(&uris[0]),
                            _ => coded = true,
                        }
                    }
                    if !(coded && said.is_empty()) {
                        out.push(said);
                    }
                }
            }
        }
        out
    };
    let runs = if one_each && files.len() > 1 { files.iter().map(|f| run(std::slice::from_ref(f))).collect() } else { vec![run(files)] };
    runs.into_iter().filter(|r| !r.is_empty()).collect()
}

pub fn start_with(entry: &Entry, files: &[PathBuf]) {
    if filter().keeps_off(&entry.exec) {
        return;
    }
    let offload = if entry.other_gpu { offload_env(Path::new("/sys")) } else { Vec::new() };
    for run in exec_runs(&entry.exec, files) {
        let run = if entry.terminal { std::iter::once("xdg-terminal-exec".to_string()).chain(run).collect() } else { run };
        let run = if offload.is_empty() { run } else { std::iter::once("env".to_string()).chain(offload.iter().map(|(k, v)| format!("{k}={v}"))).chain(run).collect() };
        crate::niri::spawn_program(&run);
    }
    note_used(&entry.id);
}

/// What starts an app on the GPU that isn't drawing the desktop (a laptop's NVIDIA or AMD card
/// beside its Intel graphics: PRIME offload), as GNOME does for PrefersNonDefaultGPU. Nothing
/// without a second GPU with a driver.
pub fn offload_env(sys: &Path) -> Vec<(&'static str, String)> {
    let read = |p: PathBuf| std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut gpus: Vec<PathBuf> = std::fs::read_dir(sys.join("bus/pci/devices")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| read(p.join("class")).starts_with("0x03")).collect();
    gpus.sort();
    if gpus.len() < 2 {
        return Vec::new();
    }
    let Some(other) = gpus.iter().find(|p| read(p.join("boot_vga")) != "1" && p.join("driver").exists()) else { return Vec::new() };
    let driver = std::fs::read_link(other.join("driver")).ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    if driver == "nvidia" {
        return vec![("__NV_PRIME_RENDER_OFFLOAD", "1".into()), ("__GLX_VENDOR_LIBRARY_NAME", "nvidia".into()), ("__VK_LAYER_NV_optimus", "NVIDIA_only".into())];
    }
    let addr = other.file_name().map(|n| n.to_string_lossy().replace([':', '.'], "_")).unwrap_or_default();
    vec![("DRI_PRIME", format!("pci-{addr}"))]
}

pub fn open_with_id(id: &str, files: Vec<PathBuf>) {
    let id = id.to_string();
    std::thread::spawn(move || {
        if let Some(entry) = all().iter().find(|e| e.id.eq_ignore_ascii_case(&id)) {
            start_with(entry, &files);
        }
    });
}

pub fn weights() -> HashMap<String, f64> {
    let now = now_seconds();
    usage().into_iter().map(|(id, (count, last))| (id, weight(count, last, now))).collect()
}

pub fn recent(all: &[Entry]) -> Vec<usize> {
    by_use(all, &usage(), now_seconds())
}

/// Used apps not in `all` are skipped.
fn by_use(all: &[Entry], used: &HashMap<String, (u32, u64)>, now: u64) -> Vec<usize> {
    let mut found: Vec<(f64, usize)> = all.iter().enumerate().filter_map(|(i, e)| used.get(&e.id).map(|(count, last)| (weight(*count, *last, now), i))).collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    found.into_iter().map(|f| f.1).collect()
}

pub fn note_used(id: &str) {
    if let Some(file) = usage_file() {
        let id = id.to_string();
        std::thread::spawn(move || {
            let text: String = {
                let mut kept = USED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let used = kept.get_or_insert_with(usage_read);
                let it = used.entry(id).or_default();
                *it = (it.0 + 1, now_seconds());
                used.iter().map(|(id, (n, last))| format!("{n} {last} {id}\n")).collect()
            };
            let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")));
            let _ = std::fs::write(file, text);
        });
    }
}

/// The default web browser, a new window of it when it has one. With none installed, Settings
/// opens where one is chosen.
pub fn open_browser() {
    std::thread::spawn(|| {
        let said = crate::bounded::text("xdg-mime", &["query", "default", "x-scheme-handler/https"], std::time::Duration::from_secs(5));
        let all = all();
        match browser(said.trim(), &all) {
            Some(entry) => start(entry),
            None => crate::niri::open_settings("default-apps"),
        }
    });
}

/// The one `xdg-mime` names, or any browser when that one is gone.
fn browser<'a>(said: &str, all: &'a [Entry]) -> Option<&'a Entry> {
    let id = said.strip_suffix(".desktop").unwrap_or(said);
    all.iter().find(|e| !id.is_empty() && e.id.eq_ignore_ascii_case(id)).or_else(|| all.iter().find(|e| e.categories.iter().any(|c| c == "WebBrowser")))
}

pub fn start_id(id: &str) {
    let id = id.to_string();
    std::thread::spawn(move || {
        if let Some(entry) = all().iter().find(|e| e.id.eq_ignore_ascii_case(&id)) {
            start(entry);
        }
    });
}

#[cfg(test)]
pub fn test_entry(name: &str, keywords: &str) -> Entry {
    Entry { id: name.to_lowercase(), name: name.to_string(), about: String::new(), keywords: keywords.to_string(), exec: String::new(), terminal: false, icon: None, flatpak: false, categories: Vec::new(), other_gpu: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GPUs as /sys has them: (address, boot_vga, driver).
    fn gpus(name: &str, list: &[(&str, bool, Option<&str>)]) -> PathBuf {
        let sys = std::env::temp_dir().join(format!("namios-offload-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&sys);
        for (addr, boot, driver) in list {
            let d = sys.join("bus/pci/devices").join(addr);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("class"), "0x030000\n").unwrap();
            std::fs::write(d.join("boot_vga"), if *boot { "1\n" } else { "0\n" }).unwrap();
            if let Some(drv) = driver {
                let to = sys.join("bus/pci/drivers").join(drv);
                std::fs::create_dir_all(&to).unwrap();
                std::os::unix::fs::symlink(&to, d.join("driver")).unwrap();
            }
        }
        sys
    }

    #[test]
    fn the_default_browser_or_any_that_is_installed() {
        let mut brave = test_entry("Brave", "");
        brave.categories = vec!["Network".into(), "WebBrowser".into()];
        let all = [test_entry("Files", ""), brave, test_entry("Zen", "")];
        let id = |said: &str| browser(said, &all).map(|e| e.id.as_str());
        assert_eq!(id("zen.desktop"), Some("zen"));
        assert_eq!(id("firefox.desktop"), Some("brave"));
        assert_eq!(id(""), Some("brave"));
        assert!(browser("firefox.desktop", &all[..1]).is_none());
    }

    #[test]
    fn a_game_starts_on_the_other_gpu() {
        let env = |list: &[(&str, bool, Option<&str>)]| {
            let sys = gpus("x", list);
            let e = offload_env(&sys);
            std::fs::remove_dir_all(&sys).unwrap();
            e.into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>()
        };
        // Intel drawing the desktop, NVIDIA's driver on the other.
        assert_eq!(env(&[("0000:00:02.0", true, Some("i915")), ("0000:01:00.0", false, Some("nvidia"))]), ["__NV_PRIME_RENDER_OFFLOAD=1", "__GLX_VENDOR_LIBRARY_NAME=nvidia", "__VK_LAYER_NV_optimus=NVIDIA_only"]);
        // Mesa's on both (AMD, or nouveau): DRI_PRIME names it.
        assert_eq!(env(&[("0000:00:02.0", true, Some("i915")), ("0000:03:00.0", false, Some("amdgpu"))]), ["DRI_PRIME=pci-0000_03_00_0"]);
        // One GPU, or the other without a driver: as it is.
        assert!(env(&[("0000:00:02.0", true, Some("i915"))]).is_empty());
        assert!(env(&[("0000:00:02.0", true, Some("i915")), ("0000:01:00.0", false, None)]).is_empty());
    }

    #[test]
    fn settings_showing_apps_is_apps_window() {
        assert_eq!(app_of_window("nami-gui", "Apps"), APPS);
        assert_eq!(app_of_window("nami-gui", "Settings"), "nami-gui");
        assert_eq!(app_of_window("firefox", "Apps"), "firefox");
        let apps = Entry { id: APPS.into(), name: "Apps".into(), keywords: "get apps;app store;store;shop;install;download;software;".into(), ..test_entry("Apps", "") };
        for typed in ["apps", "get apps", "store", "app store", "install"] {
            assert!(fit(&apps, typed).is_some(), "{typed}");
        }
    }

    fn app(name: &str) -> Entry {
        test_entry(name, "")
    }

    #[test]
    fn a_childs_apps_are_kept_off() {
        let off = Filter { allow: false, programs: vec!["/run/current-system/sw/bin/firefox".into(), "/run/wrappers/bin/firefox".into()] };
        assert!(off.keeps_off("firefox %u"));
        assert!(off.keeps_off("/run/current-system/sw/bin/firefox --new-window"));
        assert!(off.keeps_off("env MOZ_ENABLE_WAYLAND=1 firefox %u"));
        assert!(off.keeps_off("\"firefox\" %u"));
        assert!(!off.keeps_off("gimp %U"));
        assert!(!Filter::default().keeps_off("firefox"));
        let only = Filter { allow: true, programs: vec!["/run/current-system/sw/bin/firefox".into()] };
        assert!(only.keeps_off("gimp"));
        assert!(!only.keeps_off("firefox"));
        assert_eq!(program_of("env A=1 B=2 foo --x").as_deref(), Some("foo"));
        let read = Filter::of(r#"{"type":"(bas)","data":[false,["/run/current-system/sw/bin/firefox"]]}"#);
        assert!(!read.allow && read.programs.contains(&"/run/current-system/sw/bin/firefox".to_string()));
        assert!(Filter::of("").programs.is_empty());
        assert_eq!(program_of("%u"), None);
    }

    #[test]
    fn entries_not_for_this_desktop_are_left_out() {
        assert!(not_shown_in("niri;", "niri"));
        assert!(not_shown_in("GNOME;niri;", "niri"));
        assert!(not_shown_in("KDE", "ubuntu:KDE"));
        assert!(!not_shown_in("GNOME;KDE;", "niri"));
        assert!(!not_shown_in("", "niri"));
    }

    #[test]
    fn files_go_where_the_entry_says() {
        let f = |p: &str| PathBuf::from(p);
        let two = [f("/home/jo/a b.jpg"), f("/home/jo/it's.png")];
        assert!(takes_files("eog %U") && takes_files("gimp %f") && !takes_files("ghostty"));
        let v = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(exec_runs("eog %U", &two), vec![v(&["eog", "file:///home/jo/a%20b.jpg", "file:///home/jo/it%27s.png"])]);
        assert_eq!(exec_runs("gimp %F", &two), vec![v(&["gimp", "/home/jo/a b.jpg", "/home/jo/it's.png"])]);
        assert_eq!(exec_runs("viewer --one %f", &two), vec![v(&["viewer", "--one", "/home/jo/a b.jpg"]), v(&["viewer", "--one", "/home/jo/it's.png"])]);
        assert_eq!(exec_runs("vlc --started-from-file %U --x 100%%", &[]), vec![v(&["vlc", "--started-from-file", "--x", "100%"])]);
        assert_eq!(exec_runs("app %i %c %k", &[]), vec![v(&["app"])]);
        assert_eq!(exec_runs("app --file=%f", &two[..1]), vec![v(&["app", "--file=/home/jo/a b.jpg"])]);
        let odd = [f("/home/jo/$(touch x);`id`.png")];
        assert_eq!(exec_runs("gimp %F", &odd), vec![v(&["gimp", "/home/jo/$(touch x);`id`.png"])]);
        assert_eq!(exec_words(r#"sh -c "echo \"hi\" \$HOME" "" x"#), v(&["sh", "-c", "echo \"hi\" $HOME", "", "x"]));
    }

    #[test]
    fn use_fades() {
        let used = read_usage("3 1000 firefox\n7 org.gnome.Nautilus\nnot a line\n");
        assert_eq!(used["firefox"], (3, 1000));
        assert_eq!(used["org.gnome.Nautilus"], (7, 0));
        assert_eq!(used.len(), 2);
        let (day, now) = (24 * 3600, 100 * 24 * 3600);
        assert!(weight(1, now - day, now) > weight(20, now - 90 * day, now));
        assert!(weight(5, now - day, now) > weight(5, now - 3 * day, now));
        assert!((weight(4, now - 14 * day, now) - 2.).abs() < 1e-9);
    }

    #[test]
    fn used_lately_first() {
        let all: Vec<Entry> = ["Calculator", "Files", "Firefox", "Text Editor"].map(app).to_vec();
        let (day, now) = (24 * 3600, 100 * 24 * 3600);
        let used = read_usage(&format!("20 {} calculator\n2 {} firefox\n1 {} files\n5 {} gone\n", now - 90 * day, now - day, now - day, now));
        assert_eq!(by_use(&all, &used, now), vec![2, 1, 0]);
        assert!(by_use(&all, &HashMap::new(), now).is_empty());
    }

    fn top(query: &str) -> Option<String> {
        let all: Vec<Entry> = ["Chrome", "System Settings", "Firefox", "Files", "Text Editor", "Calculator"].map(app).to_vec();
        let mut found: Vec<(u32, String)> = all.iter().filter_map(|e| Some((fit(e, query)?, e.name.clone()))).collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.first().map(|f| f.1.clone())
    }

    #[test]
    fn knows_windows_apps() {
        let mut index = Index::default();
        index.add("geogebra", "[Desktop Entry]\nName=GeoGebra\nExec=/p/bin/geogebra\n");
        index.add("org.inkscape.Inkscape", "[Desktop Entry]\nName=Inkscape\nExec=inkscape %F\n");
        index.add("okularApplication_pdf", "[Desktop Entry]\nName=Okular PDF\nExec=okular %U\nNoDisplay=true\n");
        index.add("org.kde.okular", "[Desktop Entry]\nName=Okular\nExec=okular %U\n");
        index.add("code", "[Desktop Entry]\nName=Code\nExec=code\nStartupWMClass=Code\n");
        index.add("startcenter", "[Desktop Entry]\nName=LibreOffice\nExec=/p/bin/libreoffice %U\nStartupWMClass=libreoffice-startcenter\n");
        let name = |id: &str| index.find(&id.to_lowercase()).map(|n| n.name.clone());
        assert_eq!(name("org-geogebra-desktop-GeoGebra3D").as_deref(), Some("GeoGebra"));
        assert_eq!(name("inkscape").as_deref(), Some("Inkscape"));
        assert_eq!(name("okular").as_deref(), Some("Okular"));
        assert_eq!(name("Code").as_deref(), Some("Code"));
        assert_eq!(name("org.gnome.Nothing"), None);
        assert_eq!(name("soffice").as_deref(), Some("LibreOffice"));
        let xterm = "# xterm's\n# entry\n[Desktop Entry]\nName=XTerm\nExec=xterm\n[Desktop Action new]\nName=New\n";
        assert_eq!(entry_field(xterm, "Name").as_deref(), Some("XTerm"));
        assert_eq!(entry_field("Name=Plain\n", "Name").as_deref(), Some("Plain"));
    }

    #[test]
    fn finds_apps() {
        assert_eq!(top("fir").as_deref(), Some("Firefox"));
        assert_eq!(top("ss").as_deref(), Some("System Settings"));
        assert_eq!(top("set").as_deref(), Some("System Settings"));
        assert_eq!(top("fx").as_deref(), Some("Firefox"));
        assert_eq!(top("chorme").as_deref(), Some("Chrome"));
        assert_eq!(top("calculatr").as_deref(), Some("Calculator"));
        assert_eq!(top("zzzzzz"), None);
    }

    #[test]
    fn a_new_window_only_as_the_entry_says() {
        let editor = "[Desktop Entry]\nName=Text Editor\nExec=gnome-text-editor %U\nActions=new-window;\n\n[Desktop Action new-window]\nName=New Window\nExec=gnome-text-editor --new-window\n";
        assert_eq!(new_window_line(editor).as_deref(), Some("gnome-text-editor --new-window"));
        // Firefox's private-window action is not it.
        let firefox = "[Desktop Entry]\nName=Firefox\nExec=firefox --name firefox %U\nActions=new-private-window;new-window;profile-manager-window;\n[Desktop Action new-window]\nName=New Window\nName[de]=Neues Fenster\nExec=firefox --new-window %U\n[Desktop Action new-private-window]\nName=New Private Window\nExec=firefox --private-window %U\n";
        assert_eq!(new_window_line(firefox).as_deref(), Some("firefox --new-window"));
        assert_eq!(new_window_line("[Desktop Entry]\nActions=open;\n[Desktop Action open]\nName=New window\nExec=app -w\n").as_deref(), Some("app -w"));
        assert_eq!(new_window_line("[Desktop Entry]\nName=XTerm\nExec=xterm\nActions=new;\n[Desktop Action new]\nName=New\nExec=xterm\n"), None);
        assert_eq!(new_window_line("[Desktop Entry]\nName=Calculator\nExec=gnome-calculator\n"), None);
    }

    #[test]
    fn versions_as_far_as_they_can_be_told() {
        let xml = "<component>\n  <releases>\n    <release version=\"48.3\" date=\"2025-06-01\"/>\n    <release version=\"48.2\"/>\n  </releases>\n</component>";
        assert_eq!(latest_release(xml).as_deref(), Some("48.3"));
        assert_eq!(latest_release("<release date='x' version='1.2'>").as_deref(), Some("1.2"));
        assert_eq!(latest_release("<releases/>"), None);
        assert_eq!(version_in_store_path("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-gnome-text-editor-48.3/bin/.gnome-text-editor-wrapped").as_deref(), Some("48.3"));
        assert_eq!(version_in_store_path("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-firefox-unwrapped-140.0.4/lib/firefox/firefox").as_deref(), Some("140.0.4"));
        assert_eq!(version_in_store_path("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-ghostty-1.2.3-bin/bin/ghostty").as_deref(), Some("1.2.3"));
        assert_eq!(version_in_store_path("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-nami-desktop/bin/x"), None);
        assert_eq!(version_in_store_path("/app/bin/thing"), None);
    }
}
