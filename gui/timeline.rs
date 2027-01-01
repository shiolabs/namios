//! Backup browser. `--go-back [folder]`: full screen, the folder as of a backup with older ones
//! stacked behind and a timeline on the right. `--versions <file>`: one file's earlier versions.
//! Reads backups through `nami backup` (src/backup.rs) as the user.

use crate::look::Type as _;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use gpui::prelude::*;
use crate::look::Press;
use gpui::{
    Animation, AnimationExt, App, Bounds, ClickEvent, Context, Div, ElementId, FocusHandle, FontWeight, KeyDownEvent, Rgba, SharedString, Stateful, Transformation, Window, WindowBounds, WindowOptions, div, linear_color_stop, linear_gradient, radians, rgb, size,
};
use serde::Deserialize;

use crate::icons::glyph;
use crate::look::{color, px, text};
use crate::motion;
use crate::ui::button;

pub enum Mode {
    Folder(PathBuf),
    File(PathBuf),
}

pub fn wanted() -> Option<Mode> {
    let args: Vec<String> = std::env::args().collect();
    let next = |i: usize| args.get(i + 1).filter(|a| !a.starts_with("--")).map(PathBuf::from);
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
    if let Some(i) = args.iter().position(|a| a == "--versions") {
        return Some(Mode::File(absolute(&next(i)?)));
    }
    let i = args.iter().position(|a| a == "--go-back")?;
    // No argument: the folder open in Files, else home.
    Some(Mode::Folder(absolute(&next(i).or_else(files_folder).unwrap_or_else(home))))
}

/// Never starts Files. (Its process is `.nautilus-wrapp`: not pgrep -x.)
fn files_folder() -> Option<PathBuf> {
    let running = Command::new("pgrep").args(["-u", &unsafe { libc::getuid() }.to_string(), "nautilus"]).output().ok()?.status.success();
    if !running {
        return None;
    }
    let out = Command::new("gdbus")
        .args(["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1", "--method", "org.freedesktop.DBus.Properties.Get", "org.freedesktop.FileManager1", "OpenWindowsWithLocations"])
        .output()
        .ok()?;
    first_location(&String::from_utf8_lossy(&out.stdout)).filter(|p| p.is_dir())
}

/// Reply looks like `{'…/window/1': ['file:///home/ada/Documents']}`.
fn first_location(said: &str) -> Option<PathBuf> {
    let at = said.find("'file://")? + "'file://".len();
    let rest = &said[at..];
    let uri = &rest[..rest.find('\'')?];
    let bytes = uri.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&uri[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(PathBuf::from(String::from_utf8_lossy(&out).into_owned()))
}

fn absolute(p: &Path) -> PathBuf {
    let p = p.strip_prefix("file://").unwrap_or(p);
    if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) }
}

fn nami() -> Command {
    Command::new(std::env::var_os("NAMI").unwrap_or_else(|| "nami".into()))
}

fn json<T: for<'a> Deserialize<'a>>(args: &[&std::ffi::OsStr]) -> Result<T, String> {
    let out = nami().arg("backup").args(args).output().map_err(|e| format!("can't run nami: {e}"))?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        return Err(e.trim().trim_start_matches("error: ").to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("nami backup: {e}"))
}

#[derive(Deserialize, Clone)]
struct Snap {
    id: String,
    when: String,
}

#[derive(Deserialize, Clone)]
struct Entry {
    name: String,
    dir: bool,
    size: u64,
    mtime: i64,
}

#[derive(Deserialize, Clone)]
struct Version {
    id: String,
    when: String,
    size: u64,
    mtime: i64,
    now: bool,
}

fn here(dir: &Path) -> Vec<Entry> {
    use std::os::unix::fs::MetadataExt;
    let mut v: Vec<Entry> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .filter_map(|e| {
                    let m = std::fs::symlink_metadata(e.path()).ok()?;
                    Some(Entry { name: e.file_name().to_string_lossy().into_owned(), dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() }, mtime: m.mtime() })
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v
}

fn when(t: i64) -> String {
    let local = |t: i64| unsafe {
        let tt = t as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&tt, &mut tm);
        tm
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (a, n) = (local(t), local(now));
    let day = |tm: &libc::tm| (tm.tm_year as i64) * 400 + tm.tm_yday as i64;
    let clock = format!("{:02}:{:02}", a.tm_hour, a.tm_min);
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = MONTHS[a.tm_mon.clamp(0, 11) as usize];
    match day(&n) - day(&a) {
        0 => format!("Today, {clock}"),
        1 => format!("Yesterday, {clock}"),
        _ if a.tm_year != n.tm_year => format!("{month} {}, {}", a.tm_mday, a.tm_year + 1900),
        _ => format!("{month} {}, {clock}", a.tm_mday),
    }
}

fn day_of(when: &str) -> String {
    when.split(", ").next().unwrap_or(when).to_string()
}

fn size_text(n: u64) -> String {
    match n {
        0..1000 => format!("{n} bytes"),
        1000..1_000_000 => format!("{} KB", n.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.1} GB", n as f64 / 1e9),
    }
}

/// (top, bottom).
fn ground() -> (u32, u32) {
    if color::DARK.load(std::sync::atomic::Ordering::Relaxed) { (0x0e1119, 0x1f2738) } else { (0xd9e0ec, 0xf3f5f9) }
}

fn quick_look(path: &Path) {
    let uri = format!(
        "file://{}",
        path.to_string_lossy().bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()
    );
    // Sushi 46+ has NautilusPreviewer2 (with an activation token); older only NautilusPreviewer.
    let calls: [&[&str]; 2] = [&["org.gnome.NautilusPreviewer2.ShowFile", &uri, "", "false", ""], &["org.gnome.NautilusPreviewer.ShowFile", &uri, "0", "false"]];
    for args in calls {
        let ok = Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.gnome.NautilusPreviewer", "--object-path", "/org/gnome/NautilusPreviewer", "--method"])
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            in_front();
            return;
        }
    }
}

/// Without an activation token niri leaves it unfocused behind this window, so poll up to 3 s.
fn in_front() {
    std::thread::spawn(|| {
        let previewer = || -> Option<u64> {
            let out = Command::new("niri").args(["msg", "-j", "windows"]).output().ok()?;
            let windows: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
            windows.as_array()?.iter().filter(|w| w["app_id"] == "org.gnome.NautilusPreviewer").filter_map(|w| w["id"].as_u64()).max()
        };
        for _ in 0..30 {
            if let Some(id) = previewer() {
                let _ = Command::new("niri").args(["msg", "action", "focus-window", "--id", &id.to_string()]).output();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
}

fn reveal(path: &Path) {
    let _ = Command::new("nautilus").arg("--select").arg(path).spawn();
}

pub struct GoBack {
    focus: FocusHandle,
    /// Home is the upper limit for navigation.
    dir: PathBuf,
    home: PathBuf,
    /// `--versions` mode only.
    file: Option<PathBuf>,
    versions: Option<Result<Vec<Version>, String>>,
    snaps: Option<Result<Vec<Snap>, String>>,
    /// Backups turned off (`nami backup status`): no backup is on its way.
    off: bool,
    /// 0 is now; 1.. are backups, newest first.
    at: usize,
    /// 1 earlier, -1 later.
    turn: f32,
    lists: HashMap<(String, PathBuf), Result<Vec<Entry>, String>>,
    loading: HashSet<(String, PathBuf)>,
    picked: Vec<String>,
    anchor: Option<usize>,
    hidden: bool,
    hovered: Option<usize>,
    /// Waits for Keep Both or Replace.
    asking: Option<(String, Vec<PathBuf>, usize)>,
    busy: bool,
    said: Option<(&'static str, String)>,
    /// (backup, path) → temp copy restored for Quick Look.
    shown: HashMap<(String, PathBuf), PathBuf>,
}

impl GoBack {
    fn new(mode: Mode, cx: &mut Context<Self>) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
        let (dir, file, picked) = match mode {
            Mode::Folder(p) if p.is_file() || !p.exists() => (p.parent().unwrap_or(&home).to_path_buf(), None, vec![p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()]),
            Mode::Folder(p) => (p, None, Vec::new()),
            Mode::File(p) => (p.parent().unwrap_or(&home).to_path_buf(), Some(p), Vec::new()),
        };
        let mut g = GoBack {
            focus: cx.focus_handle(),
            dir,
            home,
            file,
            versions: None,
            snaps: None,
            off: false,
            at: 0,
            turn: 1.,
            lists: HashMap::new(),
            loading: HashSet::new(),
            picked,
            anchor: None,
            hidden: true,
            hovered: None,
            asking: None,
            busy: false,
            said: None,
            shown: HashMap::new(),
        };
        g.load(cx);
        g
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let file = self.file.clone();
        cx.spawn(async move |this, cx| {
            let (snaps, versions, off) = cx
                .background_executor()
                .spawn(async move {
                    let snaps = json::<Vec<Snap>>(&["list".as_ref(), "--json".as_ref()]);
                    let versions = file.map(|f| json::<Vec<Version>>(&["versions".as_ref(), f.as_os_str(), "--json".as_ref()]));
                    let off = snaps.as_ref().is_ok_and(|s| s.is_empty()) && json::<serde_json::Value>(&["status".as_ref(), "--json".as_ref()]).is_ok_and(|s| s["on"].as_bool() == Some(false) || s["state"]["problem"].as_str() == Some("off"));
                    (snaps, versions, off)
                })
                .await;
            let _ = this.update(cx, |g, cx| {
                g.off = off;
                g.snaps = Some(snaps);
                g.versions = versions;
                // File no longer exists: start at the newest backup.
                if g.file.is_none() && !g.picked.is_empty() && !g.dir.join(&g.picked[0]).exists() && g.count() > 0 {
                    g.at = 1;
                }
                g.ensure(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn count(&self) -> usize {
        self.snaps.as_ref().and_then(|s| s.as_ref().ok()).map_or(0, Vec::len)
    }

    fn snap(&self, at: usize) -> Option<Snap> {
        at.checked_sub(1).and_then(|i| self.snaps.as_ref()?.as_ref().ok()?.get(i).cloned())
    }

    fn key_of(&self, at: usize) -> String {
        self.snap(at).map_or_else(|| "now".to_string(), |s| s.id)
    }

    fn ensure(&mut self, cx: &mut Context<Self>) {
        let now = ("now".to_string(), self.dir.clone());
        self.lists.insert(now, Ok(here(&self.dir)));
        for at in [self.at, self.at + 1, self.at.saturating_sub(1)] {
            let Some(s) = self.snap(at) else { continue };
            let key = (s.id.clone(), self.dir.clone());
            if self.lists.contains_key(&key) || !self.loading.insert(key.clone()) {
                continue;
            }
            cx.spawn(async move |this, cx| {
                let k = key.clone();
                let r = cx.background_executor().spawn(async move { json::<Vec<Entry>>(&["ls".as_ref(), k.1.as_os_str(), "--from".as_ref(), k.0.as_ref()]) }).await;
                let _ = this.update(cx, |g, cx| {
                    g.loading.remove(&key);
                    g.lists.insert(key, r);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn entries(&self, at: usize) -> Option<Result<Vec<Entry>, String>> {
        let v = self.lists.get(&(self.key_of(at), self.dir.clone()))?.clone();
        Some(v.map(|v| v.into_iter().filter(|e| !self.hidden || !e.name.starts_with('.')).collect()))
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        let at = at.min(self.count());
        if at == self.at {
            return;
        }
        self.turn = if at > self.at { 1. } else { -1. };
        self.at = at;
        self.said = None;
        self.ensure(cx);
        cx.notify();
    }

    fn open_dir(&mut self, name: &str, cx: &mut Context<Self>) {
        self.dir = self.dir.join(name);
        self.picked.clear();
        self.anchor = None;
        self.ensure(cx);
        cx.notify();
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        if self.dir == self.home || !self.dir.starts_with(&self.home) {
            return;
        }
        let was = self.dir.file_name().map(|n| n.to_string_lossy().into_owned());
        if let Some(p) = self.dir.parent() {
            self.dir = p.to_path_buf();
        }
        self.picked = was.into_iter().collect();
        self.ensure(cx);
        cx.notify();
    }

    fn click(&mut self, i: usize, name: String, e: &ClickEvent, cx: &mut Context<Self>) {
        let entries = self.entries(self.at).and_then(Result::ok).unwrap_or_default();
        if e.click_count() >= 2 {
            if entries.get(i).is_some_and(|e| e.dir) {
                self.open_dir(&name, cx);
            } else if self.at > 0 {
                self.look(cx);
            }
            return;
        }
        let m = e.modifiers();
        if m.shift {
            let a = self.anchor.unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            self.picked = entries[lo..=hi.min(entries.len().saturating_sub(1))].iter().map(|e| e.name.clone()).collect();
        } else if m.control || m.platform {
            if let Some(p) = self.picked.iter().position(|n| *n == name) {
                self.picked.remove(p);
            } else {
                self.picked.push(name);
            }
            self.anchor = Some(i);
        } else {
            self.picked = vec![name];
            self.anchor = Some(i);
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, extend: bool, cx: &mut Context<Self>) {
        let entries = self.entries(self.at).and_then(Result::ok).unwrap_or_default();
        if entries.is_empty() {
            return;
        }
        let cur = self.picked.last().and_then(|n| entries.iter().position(|e| e.name == *n));
        let i = match cur {
            Some(c) => (c as isize + by).clamp(0, entries.len() as isize - 1) as usize,
            None if by > 0 => 0,
            None => entries.len() - 1,
        };
        let name = entries[i].name.clone();
        if extend {
            if !self.picked.contains(&name) {
                self.picked.push(name);
            }
        } else {
            self.picked = vec![name];
            self.anchor = Some(i);
        }
        cx.notify();
    }

    /// A backup's file is restored to a temp folder first.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.picked.last().cloned() else { return };
        if self.entries(self.at).and_then(Result::ok).unwrap_or_default().iter().any(|e| e.name == name && e.dir) {
            self.open_dir(&name, cx);
            return;
        }
        let path = self.dir.join(&name);
        match self.snap(self.at) {
            None => quick_look(&path),
            Some(s) => self.look_at(s.id, path, cx),
        }
    }

    fn look_at(&mut self, id: String, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(there) = self.shown.get(&(id.clone(), path.clone())) {
            quick_look(there);
            return;
        }
        let into = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("nami-go-back").join(&id[..8.min(id.len())]);
        cx.spawn(async move |this, cx| {
            let (p, i, into2) = (path.clone(), id.clone(), into.clone());
            let r = cx
                .background_executor()
                .spawn(async move {
                    let _ = std::fs::create_dir_all(&into2);
                    json::<Vec<String>>(&["restore".as_ref(), p.as_os_str(), "--from".as_ref(), i.as_ref(), "--to".as_ref(), into2.as_os_str(), "--json".as_ref()])
                })
                .await;
            let _ = this.update(cx, |g, cx| match r {
                Ok(done) if !done.is_empty() => {
                    let there = PathBuf::from(&done[0]);
                    // Read-only preview copy, deleted on close.
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o444));
                    quick_look(&there);
                    g.shown.insert((id, path), there);
                }
                Ok(_) => {}
                Err(e) => {
                    g.said = Some(("Couldn't open the file from the backup.", e));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Asks first if any of it exists now.
    fn restore(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.snap(self.at) else { return };
        if self.picked.is_empty() || self.busy {
            return;
        }
        let paths: Vec<PathBuf> = self.picked.iter().map(|n| self.dir.join(n)).collect();
        let there = paths.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).count();
        if there > 0 {
            self.asking = Some((s.id, paths, there));
            cx.notify();
        } else {
            self.bring_back(s.id, paths, false, cx);
        }
    }

    fn bring_back(&mut self, id: String, paths: Vec<PathBuf>, replace: bool, cx: &mut Context<Self>) {
        self.asking = None;
        self.busy = true;
        self.said = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let mut args: Vec<std::ffi::OsString> = vec!["restore".into()];
                    args.extend(paths.iter().map(|p| p.as_os_str().to_os_string()));
                    args.extend(["--from".into(), id.into(), "--json".into()]);
                    if replace {
                        args.push("--replace".into());
                    }
                    json::<Vec<String>>(&args.iter().map(|a| a.as_os_str()).collect::<Vec<_>>())
                })
                .await;
            let _ = this.update(cx, |g, cx| {
                g.busy = false;
                match r {
                    Ok(done) => {
                        if let Some(first) = done.first() {
                            reveal(Path::new(first));
                        }
                        cx.defer(finish);
                    }
                    Err(e) => g.said = Some(("Couldn't restore the selected items.", e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let held = m.control || m.platform;
        if let Some((id, paths, _)) = self.asking.clone() {
            match e.keystroke.key.as_str() {
                "escape" => {
                    self.asking = None;
                    cx.notify();
                }
                "enter" => self.bring_back(id, paths, false, cx),
                _ => {}
            }
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => window.remove_window(),
            "up" if held => self.go(self.at + 1, cx),
            "down" if held => self.go(self.at.saturating_sub(1), cx),
            // Mac keys: niri sends Super+Up and Super+Down as Ctrl+Home and Ctrl+End.
            "home" if held => self.go(self.at + 1, cx),
            "end" if held => self.go(self.at.saturating_sub(1), cx),
            "pageup" => self.go(self.at + 1, cx),
            "pagedown" => self.go(self.at.saturating_sub(1), cx),
            "up" => self.step(-1, m.shift, cx),
            "down" => self.step(1, m.shift, cx),
            "space" => self.look(cx),
            "enter" => self.restore(cx),
            "backspace" => self.up(cx),
            "h" if m.control => {
                self.hidden = !self.hidden;
                cx.notify();
            }
            "a" if held => {
                self.picked = self.entries(self.at).and_then(Result::ok).unwrap_or_default().into_iter().map(|e| e.name).collect();
                cx.notify();
            }
            _ => {}
        }
    }
}

fn finish(cx: &mut App) {
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") {
        let _ = std::fs::remove_dir_all(PathBuf::from(rt).join("nami-go-back"));
    }
    cx.quit();
}

fn round_button(id: impl Into<ElementId>, turn: f32, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(color::panel()))
        .border_1()
        .border_color(rgb(color::line()))
        .shadow(crate::look::soft_shadow())
        .child(glyph("chevron", 18., color::accent()).with_transformation(Transformation::rotate(radians(turn))))
        .when(enabled, |b| b.cursor_pointer().press_row().hover(|s| s.bg(color::hover_pill())))
        .when(!enabled, |b| b.opacity(0.35))
}

fn glass(c: u32, a: f32) -> Rgba {
    let mut c: Rgba = rgb(c);
    c.a = a;
    c
}

impl GoBack {
    fn header(&self) -> Div {
        let name = if self.dir == self.home { "Home".to_string() } else { self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into()) };
        let line = match (self.snap(self.at), self.count()) {
            (_, 0) => String::new(),
            (None, n) => format!("Now · {n} backup{} available", if n == 1 { "" } else { "s" }),
            (Some(s), n) => format!("{} · Backup {} of {n}", s.when, self.at),
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .pt(px(36.))
            .child(div().type_size(text::DIALOG).font_weight(FontWeight::SEMIBOLD).child(name))
            .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(line))
    }

    fn card(&self, cx: &mut Context<Self>) -> Div {
        let card = div().size_full().flex().flex_col().rounded(crate::look::round(crate::look::shape::CARD)).bg(rgb(color::panel())).border_1().border_color(rgb(color::line())).shadow(crate::look::lifted_shadow()).overflow_hidden();
        let place = self.dir.strip_prefix(&self.home).map(|p| if p.as_os_str().is_empty() { "Home".to_string() } else { format!("Home / {}", p.to_string_lossy().replace('/', " / ")) }).unwrap_or_else(|_| self.dir.to_string_lossy().into_owned());
        let can_up = self.dir != self.home && self.dir.starts_with(&self.home);
        let bar = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .h(px(44.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(color::line()))
            .child(
                div()
                    .id("tl-up")
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(crate::look::round(crate::look::shape::ROW))
                    .child(glyph("chevron", 16., color::muted()).with_transformation(Transformation::rotate(radians(std::f32::consts::PI))))
                    .when(can_up, |b| b.cursor_pointer().press_row().hover(|s| s.bg(rgb(color::soft()))).on_click(cx.listener(|g, _, _, cx| g.up(cx))))
                    .when(!can_up, |b| b.opacity(0.3)),
            )
            .child(glyph("folder", 16., color::accent()))
            .child(div().flex_1().min_w_0().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(crate::tip::cut(place)));
        let heads = div()
            .flex()
            .items_center()
            .px(px(16.))
            .h(px(30.))
            .flex_none()
            .text_size(px(text::META))
            .text_color(rgb(color::muted()))
            .child(div().flex_1().child("Name"))
            .child(div().w(px(170.)).child("Changed"))
            .child(div().w(px(90.)).flex().justify_end().child("Size"));
        let body: gpui::AnyElement = match self.entries(self.at) {
            None => div().p(px(24.)).child(motion::looking("tl-looking", "Loading…")).into_any_element(),
            Some(Err(e)) if e.contains("isn't in") || e.contains("no such file") || e.contains("not found") => {
                div().p(px(24.)).text_size(px(text::BODY)).text_color(rgb(color::muted())).child("This folder didn't exist when this backup was made.").into_any_element()
            }
            Some(Err(e)) => div().p(px(24.)).child(crate::pages::trouble("tl-read", "Couldn't read this folder from the backup.", e.clone(), cx)).into_any_element(),
            Some(Ok(v)) if v.is_empty() => div().p(px(24.)).text_size(px(text::BODY)).text_color(rgb(color::muted())).child("This folder was empty.").into_any_element(),
            Some(Ok(v)) => {
                let now: HashMap<String, Entry> = self.lists.get(&("now".to_string(), self.dir.clone())).and_then(|r| r.as_ref().ok()).map(|v| v.iter().map(|e| (e.name.clone(), e.clone())).collect()).unwrap_or_default();
                let past = self.at > 0;
                let rows = v.into_iter().enumerate().map(|(i, e)| {
                    let picked = self.picked.contains(&e.name);
                    let tag = match now.get(&e.name) {
                        _ if !past => None,
                        None => Some("Deleted"),
                        Some(n) if !e.dir && (n.mtime != e.mtime || n.size != e.size) => Some("Modified"),
                        _ => None,
                    };
                    let (fg, sub) = if picked { (color::on_text(), color::on_text()) } else { (color::text(), color::muted()) };
                    let name = e.name.clone();
                    div()
                        .id(ElementId::NamedInteger("tl-row".into(), i as u64))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .mx(px(6.))
                        .px(px(10.))
                        .h(px(30.))
                        .flex_none()
                        .rounded(crate::look::round(crate::look::shape::ROW))
                        .when(picked, |r| r.bg(rgb(color::accent())))
                        .when(!picked && i % 2 == 1, |r| r.bg(rgb(color::soft())))
                        // Not on selected rows.
                        .when(!picked, |r| r.hover(move |s| s.bg(rgb(if i % 2 == 1 { color::line() } else { color::soft() }))).press_row())
                        .text_color(rgb(fg))
                        .child(glyph(if e.dir { "folder" } else { "file" }, 16., if picked { color::on_text() } else { color::accent() }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().min_w_0().text_size(px(text::BODY)).child(crate::tip::cut(e.name.clone())))
                                .when_some(tag, |d, t| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px(px(8.))
                                            .py(px(1.))
                                            .rounded_full()
                                            .text_size(px(text::CAPTION))
                                            .bg(if picked { glass(color::on_text(), 0.18) } else { rgb(color::accent_soft()) })
                                            .text_color(rgb(if picked { color::on_text() } else { color::accent() }))
                                            .child(t),
                                    )
                                }),
                        )
                        .child(div().w(px(170.)).text_size(px(text::META)).text_color(rgb(sub)).child(when(e.mtime)))
                        .child(div().w(px(90.)).flex().justify_end().text_size(px(text::META)).text_color(rgb(sub)).child(if e.dir { "—".to_string() } else { size_text(e.size) }))
                        .on_click(cx.listener(move |g, ev: &ClickEvent, _, cx| g.click(i, name.clone(), ev, cx)))
                });
                div().id("tl-list").flex_1().flex().flex_col().gap(px(1.)).py(px(4.)).overflow_y_scroll().children(rows).into_any_element()
            }
        };
        card.child(bar).child(heads).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(body)
                .with_animation(ElementId::NamedInteger("tl-card".into(), (self.at * 1000 + self.dir.as_os_str().len()) as u64), Animation::new(motion::ms(motion::ENTER)).with_easing(motion::ease_out()), {
                    let turn = if motion::reduced() { 0. } else { self.turn };
                    move |el, t| el.opacity(t).relative().top(px(-10. * turn * (1. - t)))
                }),
        )
    }

    fn stack(&self, cx: &mut Context<Self>) -> Div {
        let behind = self.count().saturating_sub(self.at).min(4);
        let mut s = div().relative().size_full();
        for k in (1..=behind).rev() {
            let k = k as f32;
            s = s.child(
                div()
                    .absolute()
                    .top(px(-16. * k))
                    .bottom(px(16. * k))
                    .left(px(34. * k))
                    .right(px(34. * k))
                    .rounded(crate::look::round(crate::look::shape::CARD))
                    .bg(rgb(color::panel()))
                    .border_1()
                    .border_color(rgb(color::line()))
                    .opacity(0.75 - 0.15 * k),
            );
        }
        s.child(div().absolute().top_0().bottom_0().left_0().right_0().child(self.card(cx)))
    }

    /// Now at the bottom.
    fn timeline(&self, cx: &mut Context<Self>) -> Div {
        let snaps = self.snaps.as_ref().and_then(|s| s.as_ref().ok()).cloned().unwrap_or_default();
        let n = snaps.len() + 1;
        let row = (620. / n as f32).clamp(4., 20.);
        let mut col = div().flex().flex_col().justify_end().items_end().h_full().pb(px(36.)).pt(px(36.));
        for at in (0..n).rev() {
            let picked = at == self.at;
            let hovered = self.hovered == Some(at);
            let label = if at == 0 { "Now".to_string() } else { snaps[at - 1].when.clone() };
            // First mark of a new day: longer, labelled.
            let day = if at == 0 { Some("Now".to_string()) } else {
                let d = day_of(&snaps[at - 1].when);
                let newer = if at == 1 { None } else { Some(day_of(&snaps[at - 2].when)) };
                (newer.as_ref() != Some(&d)).then_some(d)
            };
            let show = if picked || hovered { Some(label) } else if row >= 12. || at == 0 { day.clone() } else { None };
            let w = if picked { 34. } else if hovered { 26. } else if day.is_some() { 20. } else { 12. };
            col = col.child(
                div()
                    .id(ElementId::NamedInteger("tl-mark".into(), at as u64))
                    .h(px(row))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .pr(px(18.))
                    .pl(px(12.))
                    .cursor_pointer()
                    .when_some(show, |d, t| {
                        d.child(
                            div()
                                .text_size(px(if picked { text::META } else { text::CAPTION }))
                                .font_weight(if picked { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                .text_color(rgb(if picked { color::accent() } else { color::muted() }))
                                .whitespace_nowrap()
                                .child(t),
                        )
                    })
                    .child(div().w(px(w)).h(px(if picked { 3. } else { 2. })).rounded_full().bg(rgb(if picked || hovered { color::accent() } else { color::faint() })))
                    .on_hover(cx.listener(move |g, on: &bool, _, cx| {
                        g.hovered = if *on { Some(at) } else if g.hovered == Some(at) { None } else { g.hovered };
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |g, _, _, cx| g.go(at, cx))),
            );
        }
        col
    }

    fn bottom(&self, cx: &mut Context<Self>) -> Div {
        let can = self.at > 0 && !self.picked.is_empty() && !self.busy;
        let label = if self.busy { "Restoring…".to_string() } else if self.picked.len() > 1 { format!("Restore {} items", self.picked.len()) } else { "Restore".to_string() };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .pb(px(30.))
            .pt(px(18.))
            .children(self.said.clone().map(|(plain, e)| crate::pages::trouble("tl-said", plain, e, cx)))
            .when(self.said.is_none(), |d| d.child(div().h(px(18.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).children((self.at == 0 && self.count() > 0).then(|| "Use the arrows or the timeline to go back, then select items to restore."))))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(button("tl-cancel", "Cancel", false, true).on_click(cx.listener(|_, _, window, _| window.remove_window())))
                    .child(button("tl-restore", SharedString::from(label), true, can).when(can, |b| b.on_click(cx.listener(|g, _, _, cx| g.restore(cx))))),
            )
    }

    fn asking(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (id, paths, there) = self.asking.clone()?;
        let title = if paths.len() == 1 {
            format!("“{}” already exists", paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        } else if there == paths.len() {
            format!("These {there} items already exist")
        } else {
            format!("{there} of these items already exist")
        };
        let (keep_id, replace_paths) = (id.clone(), paths.clone());
        Some(
            div().absolute().top_0().bottom_0().left_0().right_0().flex().items_center().justify_center().bg(color::dim()).child(motion::enter(
                "tl-ask",
                div()
                    .w(px(440.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(24.))
                    .rounded(crate::look::round(crate::look::shape::CARD))
                    .bg(rgb(color::panel()))
                    .border_1()
                    .border_color(rgb(color::line()))
                    .shadow(crate::look::lifted_shadow())
                    .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child("Keep Both restores the backup copy next to the current one, with its date in the name. Replace moves the current one to the Trash."))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .mt(px(8.))
                            .child(button("tl-ask-cancel", "Cancel", false, true).on_click(cx.listener(|g, _, _, cx| {
                                g.asking = None;
                                cx.notify();
                            })))
                            .child(button("tl-ask-replace", "Replace", false, true).on_click(cx.listener(move |g, _, _, cx| g.bring_back(id.clone(), replace_paths.clone(), true, cx))))
                            .child(button("tl-ask-both", "Keep Both", true, true).on_click(cx.listener(move |g, _, _, cx| g.bring_back(keep_id.clone(), paths.clone(), false, cx)))),
                    ),
            )),
        )
    }

    fn versions_view(&self, file: &Path, cx: &mut Context<Self>) -> Div {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let place = file.parent().and_then(|p| p.strip_prefix(&self.home).ok()).map(|p| if p.as_os_str().is_empty() { "In Home".to_string() } else { format!("In {}", p.to_string_lossy()) }).unwrap_or_default();
        let list: gpui::AnyElement = match &self.versions {
            None => motion::looking("tl-v-looking", "Loading…"),
            Some(Err(e)) => crate::pages::trouble("tl-v", "Couldn't find earlier versions.", e.clone(), cx).into_any_element(),
            Some(Ok(v)) if v.iter().all(|v| v.now) => div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(if v.is_empty() { "This file isn't in any backup yet." } else { "There are no earlier versions of this file." }).into_any_element(),
            Some(Ok(v)) => {
                let rows = v.iter().enumerate().map(|(i, ver)| {
                    let (id, look_id) = (ver.id.clone(), ver.id.clone());
                    let (f, look_f) = (file.to_path_buf(), file.to_path_buf());
                    div()
                        .id(ElementId::NamedInteger("tl-v".into(), i as u64))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .px(px(14.))
                        .py(px(10.))
                        .when(i > 0, |r| r.border_t_1().border_color(rgb(color::line())))
                        .child(glyph("history", 16., color::accent()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(if ver.now { format!("{} · Current version", ver.when) } else { ver.when.clone() }))
                                .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(format!("Changed {} · {}", when(ver.mtime), size_text(ver.size)))),
                        )
                        .child(crate::ui::pill(ElementId::NamedInteger("tl-v-look".into(), i as u64), "Quick Look", false).on_click(cx.listener(move |g, _, _, cx| g.look_at(look_id.clone(), look_f.clone(), cx))))
                        .when(!ver.now, |r| {
                            r.child(crate::ui::pill(ElementId::NamedInteger("tl-v-restore".into(), i as u64), "Restore…", false).on_click(cx.listener(move |g, _, _, cx| {
                                if g.busy {
                                    return;
                                }
                                if f.exists() {
                                    g.asking = Some((id.clone(), vec![f.clone()], 1));
                                    cx.notify();
                                } else {
                                    g.bring_back(id.clone(), vec![f.clone()], false, cx);
                                }
                            })))
                        })
                });
                div().id("tl-v-list").flex().flex_col().rounded(crate::look::round(crate::look::shape::CARD)).border_1().border_color(rgb(color::line())).bg(rgb(color::panel())).overflow_y_scroll().children(rows).into_any_element()
            }
        };
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(24.))
            .bg(rgb(color::ground()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().size(px(40.)).rounded(crate::look::round(crate::look::shape::CONTROL)).bg(rgb(color::accent_soft())).flex().items_center().justify_center().child(glyph("history", 20., color::accent())))
                    .child(div().flex().flex_col().gap(px(2.)).min_w_0().child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(format!("Earlier Versions of “{name}”")))).child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(place))),
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(list))
            .children(self.said.clone().map(|(plain, e)| crate::pages::trouble("tl-v-said", plain, e, cx)))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(button("tl-v-all", "Browse All Backups…", false, true).on_click(cx.listener(move |_, _, window, _| {
                        let _ = Command::new(std::env::current_exe().unwrap_or_else(|_| "nami-gui".into())).arg("--go-back").arg(&folder).spawn();
                        window.remove_window();
                    })))
                    .child(button("tl-v-done", if self.busy { "Restoring…" } else { "Done" }, true, true).on_click(cx.listener(|_, _, window, _| window.remove_window()))),
            )
    }
}

impl Render for GoBack {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font());
        if let Some(file) = self.file.clone() {
            return root.child(self.versions_view(&file, cx)).children(self.asking(cx));
        }
        let (top, bottom) = ground();
        let main: Div = match &self.snaps {
            None => div().flex_1().flex().items_center().justify_center().child(motion::looking("tl-first", "Loading backups…")),
            // nami's own message only on request.
            Some(Err(e)) => div().flex_1().flex().items_center().justify_center().child(
                div()
                    .max_w(px(520.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .child(glyph("report", 28., color::faint()))
                    .child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child("Couldn't Read Backups"))
                    .child(div().text_center().text_size(px(text::BODY)).text_color(rgb(color::muted())).child("Something went wrong. Try again in a moment."))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(button("tl-again", "Try Again", false, true).on_click(cx.listener(|this, _, _, cx| {
                                this.snaps = None;
                                this.load(cx);
                                cx.notify();
                            })))
                            .when(!e.trim().is_empty(), |d| {
                                d.child(button("tl-details", if crate::pages::showing_details("tl-first") { "Hide Details" } else { "Show Details" }, false, true).on_click(|_, window, _| crate::pages::flip_details("tl-first", window)))
                            }),
                    )
                    .when(crate::pages::showing_details("tl-first"), |d| d.child(div().text_center().text_size(px(text::META)).font_family("Geist Mono").text_color(rgb(color::muted())).child(e.trim().to_string()))),
            ),
            Some(Ok(s)) if s.is_empty() => div().flex_1().flex().items_center().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .child(glyph("clock", 28., color::faint()))
                    .child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child("No backups yet"))
                    .child(div().max_w(px(440.)).text_center().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(if self.off { "Backups are off. Turn them on in Backups Settings." } else { "Your files are backed up every hour. The first backup is in progress." }))
                    .child(button("tl-settings", "Open Backups Settings", false, true).on_click(|_, _, _| {
                        // Settings reads this file to pick its page, at startup or while open.
                        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
                            let _ = std::fs::write(Path::new(&dir).join("nami-gui-settings"), "backups");
                        }
                        if let Ok(mut settings) = Command::new("nami-gui").arg("--settings").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
                            std::thread::spawn(move || settings.wait());
                        }
                    })),
            ),
            Some(Ok(_)) => {
                let older = self.at < self.count();
                let newer = self.at > 0;
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .pl(px(140.))
                    .pr(px(10.))
                    .pt(px(70.))
                    .pb(px(8.))
                    .child(div().flex_1().h_full().max_h(px(660.)).flex().justify_center().child(div().w_full().max_w(px(900.)).h_full().child(self.stack(cx))))
                    .child(
                        div()
                            .w(px(64.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(10.))
                            .child(round_button("tl-earlier", -std::f32::consts::FRAC_PI_2, older).when(older, |b| b.on_click(cx.listener(|g, _, _, cx| g.go(g.at + 1, cx)))))
                            .child(round_button("tl-later", std::f32::consts::FRAC_PI_2, newer).when(newer, |b| b.on_click(cx.listener(|g, _, _, cx| g.go(g.at.saturating_sub(1), cx))))),
                    )
            }
        };
        root.bg(linear_gradient(180., linear_color_stop(rgb(top), 0.), linear_color_stop(rgb(bottom), 1.)))
            .child(
                div()
                    .size_full()
                    .flex()
                    .child(div().flex_1().min_w_0().flex().flex_col().child(self.header()).child(main).child(self.bottom(cx)))
                    .child(div().w(px(150.)).h_full().flex_none().border_l_1().border_color(glass(color::accent(), 0.12)).child(self.timeline(cx))),
            )
            .children(self.asking(cx))
    }
}

pub fn run(mode: Mode) {
    gpui_platform::application().with_assets(crate::icons::Assets).run(move |cx: &mut App| {
        let fonts = [&include_bytes!("../../nami/gui/fonts/Geist-Regular.ttf")[..], include_bytes!("../../nami/gui/fonts/Geist-Medium.ttf"), include_bytes!("../../nami/gui/fonts/Geist-SemiBold.ttf"), include_bytes!("../../nami/gui/fonts/Geist-Bold.ttf")];
        cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect()).expect("nami-gui's fonts");
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                finish(cx);
            }
        })
        .detach();
        let versions = matches!(mode, Mode::File(_));
        let bounds = Bounds::centered(None, if versions { size(px(600.), px(520.)) } else { size(px(1280.), px(800.)) }, cx);
        let title = if versions { "Earlier Versions" } else { "Go Back in Time" };
        let mode = std::cell::Cell::new(Some(mode));
        cx.open_window(
            WindowOptions {
                window_bounds: Some(if versions { WindowBounds::Windowed(bounds) } else { WindowBounds::Fullscreen(bounds) }),
                app_id: Some("nami-go-back".into()),
                titlebar: Some(gpui::TitlebarOptions { title: Some(title.into()), ..Default::default() }),
                ..Default::default()
            },
            |window, cx| {
                crate::follow_theme(window);
                window.observe_window_appearance(|window, _| crate::follow_theme(window)).detach();
                let g = cx.new(|cx| GoBack::new(mode.take().unwrap_or(Mode::Folder("/".into())), cx));
                g.update(cx, |g, cx| window.focus(&g.focus, cx));
                g
            },
        )
        .unwrap_or_else(|e| crate::no_window(&e.to_string()));
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_for_the_timeline() {
        assert_eq!(day_of("Today, 10:00"), "Today");
        assert_eq!(day_of("Nov 7, 09:15"), "Nov 7");
        assert_eq!(size_text(999), "999 bytes");
        assert_eq!(size_text(12_300), "13 KB");
        assert_eq!(size_text(4_500_000), "4.5 MB");
    }

    #[test]
    fn the_folder_open_in_files() {
        let said = "(<{':1.52/org/gnome/Nautilus/window/1': ['file:///home/ada/My%20Notes'], ':1.52/org/gnome/Nautilus/window/2': ['file:///tmp']}>,)";
        assert_eq!(first_location(said), Some(PathBuf::from("/home/ada/My Notes")));
        assert_eq!(first_location("(<@a{sas} {}>,)"), None);
    }
}
