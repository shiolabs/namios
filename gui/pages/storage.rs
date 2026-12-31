//! Settings' Storage page: disk usage by category, and the only safe cleanups.
//! Caches, VMs and containers aren't offered: apps may be using or managing them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, FontWeight, div, relative, rgb};
use serde_json::{Value, json};

use super::preferences::{card, row};
use crate::look::{Stop, px, text};
use crate::ui::{color, pill};
use crate::Shell;

#[derive(Clone, Default, Debug)]
pub struct Usage {
    pub size: u64,
    pub free: u64,
    pub pieces: Vec<Piece>,
    /// `None` until known.
    pub cleanup: Option<Result<crate::nami::Cleanup, String>>,
    pub steps: usize,
    /// Bundles that can clean up after themselves; found here, off the UI thread.
    pub to_clean: Vec<(PathBuf, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub kind: Kind,
    pub bytes: u64,
    /// Left out of the usage bar.
    pub elsewhere: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Apps,
    Files,
    Bundles,
    Machines,
    Caches,
    Trash,
    Other,
}

impl Kind {
    fn said(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Kind::Apps => ("Apps and system", "Apps for everyone on this computer, Flathub apps and namiOS itself, including earlier versions you can go back to.", "apps"),
            Kind::Files => ("Your files", "Everything in your home folder not listed below.", "files"),
            Kind::Bundles => ("Bundles", "Shared files that apps installed from a single file use.", "bundles"),
            Kind::Machines => ("Virtual machines and containers", "From Boxes, Podman and Docker. Remove them in the app that created them.", "machines"),
            Kind::Caches => ("Caches", "Temporary files that make apps faster. Apps recreate them as needed.", "caches"),
            Kind::Trash => ("Trash", "Items in the Trash until you empty it.", "trash"),
            Kind::Other => ("Other", "Other users' files, system logs and settings.", "other"),
        }
    }

    fn colour(self) -> u32 {
        match self {
            Kind::Apps => color::accent(),
            Kind::Files => color::deep(),
            Kind::Bundles => 0x7d8fb3,
            Kind::Machines => 0x8a7a9e,
            Kind::Caches => 0xa3acbd,
            Kind::Trash => 0x9aa59a,
            Kind::Other => color::faint(),
        }
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").filter(|c| !c.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".cache"))
}

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").filter(|c| !c.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"))
}

fn machine_dirs() -> Vec<PathBuf> {
    let (data, home) = (data_dir(), home());
    vec![data.join("containers"), data.join("gnome-boxes"), data.join("libvirt"), data.join("docker"), home.join(".config/Claude/vm_bundles"), home.join("VirtualBox VMs"), home.join(".local/share/multipass")]
}

/// `du -sxk`; 0 if missing; unreadable parts skipped.
pub fn du(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    let out = crate::bounded::output(std::process::Command::new("du").arg("-sxk").arg(path).stderr(std::process::Stdio::null()), Duration::from_secs(120));
    out.and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().next().and_then(|k| k.parse::<u64>().ok())).map_or(0, |k| k * 1024)
}

fn store_bytes() -> u64 {
    // Legacy /nami/db still read.
    let db = ["/nami/state/db", "/nami/db"].into_iter().map(Path::new).find(|d| d.is_dir()).unwrap_or(Path::new("/nami/db"));
    std::fs::read_dir(db).into_iter().flatten().flatten().filter_map(|e| {
        let text = std::fs::read(e.path()).ok()?;
        serde_json::from_slice::<serde_json::Value>(&text).ok()?["nar_size"].as_u64()
    }).sum()
}

fn device(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| m.dev())
}

fn disk_of(path: &Path) -> (u64, u64) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return (0, 0) };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `s` a writable statvfs struct.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return (0, 0);
    }
    let block = s.f_frsize as u64;
    (s.f_blocks as u64 * block, s.f_bavail as u64 * block)
}

fn steps_kept() -> usize {
    let system = std::fs::read_dir("/nami/os").into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("system-")).count();
    let mine = crate::nami::json::<Vec<serde_json::Value>>(&["history", "--user", "--json"]).map(|h| h.len()).unwrap_or(0);
    system + mine
}

/// Slow (`du` over home): call off the UI thread.
pub fn read() -> Usage {
    let home = home();
    let (size, free) = disk_of(&home);
    let in_home = |p: &Path| p.starts_with(&home);
    let stores = super::install_bundle::bundle_stores();
    let bundles: u64 = stores.iter().map(|s| du(s)).sum();
    let bundles_in_caches: u64 = stores.iter().filter(|s| s.starts_with(cache_dir())).map(|s| du(s)).sum();
    let caches = du(&cache_dir()).saturating_sub(bundles_in_caches);
    let machines: u64 = machine_dirs().iter().map(|d| du(d)).sum();
    // An empty Trash still has its folders; under 64 KiB counts as empty.
    let trash = Some(du(&data_dir().join("Trash"))).filter(|b| *b >= 65536).unwrap_or(0);
    let flatpak_mine = du(&data_dir().join("flatpak"));
    let apps = store_bytes() + flatpak_mine + du(Path::new("/var/lib/flatpak"));
    let everything_home = du(&home);
    let home_others: u64 = [(cache_dir(), caches + bundles_in_caches), (data_dir().join("Trash"), trash), (data_dir().join("flatpak"), flatpak_mine)].iter().filter(|(p, _)| in_home(p)).map(|(_, b)| *b).sum::<u64>()
        + machine_dirs().iter().filter(|d| in_home(d)).map(|d| du(d)).sum::<u64>();
    let files = everything_home.saturating_sub(home_others);
    let used = size.saturating_sub(free);
    let apps_elsewhere = device(Path::new("/nix/store")).is_some_and(|d| Some(d) != device(&home));
    let mut pieces: Vec<Piece> = [(Kind::Apps, apps), (Kind::Files, files), (Kind::Bundles, bundles), (Kind::Machines, machines), (Kind::Caches, caches), (Kind::Trash, trash)].into_iter().map(|(kind, bytes)| Piece { kind, bytes, elsewhere: kind == Kind::Apps && apps_elsewhere }).collect();
    let counted: u64 = pieces.iter().filter(|p| !p.elsewhere).map(|p| p.bytes).sum();
    pieces.push(Piece { kind: Kind::Other, bytes: used.saturating_sub(counted), elsewhere: false });
    Usage { size, free, pieces, cleanup: Some(crate::nami::cleanup()), steps: steps_kept(), to_clean: bundles_to_clean() }
}

/// For tests. Returns false for other args.
pub fn command(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("--storage") {
        return false;
    }
    if args.get(1).map(String::as_str) == Some("empty-trash") {
        empty_trash();
    }
    let u = read();
    println!("disk {} free {}", u.size, u.free);
    for p in &u.pieces {
        println!("{} {}", p.kind.said().2, p.bytes);
    }
    match &u.cleanup {
        Some(Ok(c)) => println!("can-go {} steps {}", c.bytes, c.steps.len()),
        _ => println!("can-go unknown"),
    }
    println!("steps {}", u.steps);
    true
}

pub fn size(b: u64) -> String {
    let (gb, mb) = (b as f64 / 1e9, b as f64 / 1e6);
    if gb >= 100. {
        format!("{gb:.0} GB")
    } else if gb >= 1. {
        format!("{gb:.1} GB")
    } else if mb >= 1. {
        format!("{mb:.0} MB")
    } else if b > 0 {
        "Under 1 MB".to_string()
    } else {
        "None".to_string()
    }
}

pub fn empty_trash() {
    let trash = data_dir().join("Trash");
    for part in ["files", "info", "expunged"] {
        for entry in std::fs::read_dir(trash.join(part)).into_iter().flatten().flatten() {
            let path = entry.path();
            let _ = if entry.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        }
    }
    let _ = std::fs::remove_file(trash.join("directorysizes"));
}

/// Legacy bundles take only `--tray-bundle-clean`; any other flag starts the bundled program.
fn bundles_to_clean() -> Vec<(PathBuf, String)> {
    super::install_bundle::bundle_stores()
        .iter()
        .filter_map(|s| {
            std::fs::read_dir(s.join("bundles")).into_iter().flatten().flatten().find_map(|e| {
                let text = std::fs::read_to_string(e.path()).ok()?;
                let path = PathBuf::from(text.lines().next()?);
                (path.is_file() && text.lines().nth(2) == Some("file")).then(|| {
                    let flag = format!("--{}-bundle-clean", runtime_says(&path));
                    (path, flag)
                })
            })
        })
        .collect()
}

/// Scans the first 16 MiB, matching runtime_says in src/bundle_format.rs.
pub fn runtime_says(path: &Path) -> &'static str {
    use std::io::Read;
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(16 << 20).read_to_end(&mut start));
    let has = |w: &[u8]| start.windows(w.len()).any(|x| x == w);
    if read.is_ok() && !has(b"--nami-bundle-") && has(b"--tray-bundle-") { "tray" } else { "nami" }
}

pub fn look_again(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let usage = cx.background_executor().spawn(async { read() }).await;
        let _ = this.update(cx, |g, cx| {
            // Cleared even when Storage was left meanwhile, or its button stays "Cleaning Up…".
            g.os.settings.storage_busy = None;
            if g.os.settings_part == super::preferences::Part::Storage {
                g.os.settings.live.storage = Some(usage);
            }
            cx.notify();
        });
    })
    .detach();
}

fn free(g: &mut Shell, what: &'static str, doing: impl FnOnce() + Send + 'static, cx: &mut Context<Shell>) {
    g.os.settings.storage_busy = Some(what);
    cx.notify();
    cx.spawn(async move |this, cx| {
        cx.background_executor().spawn(async move { doing() }).await;
        let _ = this.update(cx, |_, cx| look_again(cx));
    })
    .detach();
}

pub const CLEANING: &str = "Cleaning up";

const AFTER: [(&str, &str); 4] = [("7d", "7 days"), ("30d", "30 days"), ("90d", "90 days"), ("off", "Never")];

/// Age (default `30d`, `off` = never) and versions kept (default 3); system file for admins.
pub fn cleanup_of(g: &Shell) -> (String, usize) {
    let v = if g.may_change() { &g.system["cleanup"] } else { &g.user["cleanup"] };
    let age = |v: &Value| match v {
        Value::Bool(false) => "off".to_string(),
        Value::String(s) if s.trim() == "never" => "off".to_string(),
        Value::String(s) => s.replace(' ', ""),
        _ => "30d".to_string(),
    };
    match v {
        Value::Object(m) => (age(m.get("older-than").unwrap_or(&Value::Null)), m.get("keep").and_then(Value::as_u64).map_or(3, |k| k as usize)),
        v => (age(v), 3),
    }
}

/// Units: w, d (default), h, m, s.
pub fn age_words(age: &str) -> String {
    if let Some((_, w)) = AFTER.iter().find(|(a, _)| *a == age) {
        return w.to_string();
    }
    let (n, unit) = age.split_at(age.find(|c: char| !c.is_ascii_digit()).unwrap_or(age.len()));
    let n: u64 = n.parse().unwrap_or(0);
    let unit = match unit {
        "w" => "week",
        "h" => "hour",
        "m" => "minute",
        "s" | "" => "second",
        _ => "day",
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// Writes only `older-than` when `cleanup:` is a map.
fn set_after(g: &mut Shell, age: &str, cx: &mut Context<Shell>) {
    let system = g.may_change();
    let whole = if system { &g.system } else { &g.user };
    let path = if whole["cleanup"].is_object() { json!(["cleanup", "older-than"]) } else { json!(["cleanup"]) };
    if system {
        let about = if age == "off" { "Turning off removing old versions automatically." } else { "Changing when old versions are removed." };
        g.edit_saying(true, json!({ "set": { "path": path, "value": age } }), about, cx);
    } else {
        super::setup::set_now(g, path, json!(age), cx);
    }
}

/// Parses nami's `removing 480 paths (2300.0 MiB)`, then counts paths as removed.
fn cleaning(r: &crate::Run) -> (String, Option<f32>) {
    let Some(at) = r.lines.iter().rposition(|l| l.starts_with("removing ") && l.contains(" paths")) else { return ("Looking for old versions…".to_string(), None) };
    let total: usize = r.lines[at]["removing ".len()..].split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let done = r.lines[at + 1..].iter().filter(|l| crate::progress::landed(l).is_some()).count().min(total);
    (format!("Removing {done} of {total} items…"), Some(done as f32 / total.max(1) as f32))
}

fn old_versions(g: &mut Shell, usage: &Usage, running: bool, cx: &mut Context<Shell>) -> Vec<Div> {
    let (age, keep) = cleanup_of(g);
    let on = age != "off";
    let keep = match &usage.cleanup {
        Some(Ok(c)) => c.keep,
        _ => keep,
    };
    let kept = format!("The current version and the {keep} most recent always stay.");
    let going = g.run.as_ref().filter(|r| r.title == CLEANING && r.finished.is_none()).map(cleaning);
    let first = match (&usage.cleanup, going) {
        (_, Some((said, part))) => div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(row("Old versions of apps", &said, div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Cleaning Up…").into_any_element(), false))
            .child(div().px(px(crate::look::shape::MODULE_INSET)).pb(px(10.)).child(crate::motion::bar("storage-cleaning", part, 4., color::accent()))),
        (Some(Ok(c)), None) => {
            let amount = match (c.bytes, c.steps.len()) {
                (0, 0) => "None".to_string(),
                (0, n) => format!("{n} version{}", if n == 1 { "" } else { "s" }),
                (b, _) => size(b),
            };
            let something = c.bytes > 0 || !c.steps.is_empty();
            let hint = if something { "Kept so you can go back to them with Undo." } else { "There are no old versions to remove." };
            let button = something.then(|| pill("storage-gc".into(), "Clean Up Now", false).when(!running, |b| b.stop(cx).on_click(cx.listener(|g, _, _, cx| g.start(CLEANING, crate::nami::clean_up_now(), cx)))));
            let control = div().flex().items_center().gap(px(10.)).children(button).child(div().min_w(px(70.)).flex().justify_end().child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(amount)));
            row("Old versions of apps", hint, control.into_any_element(), false)
        }
        (Some(Err(why)), None) => row("Old versions of apps", &format!("Couldn't check for old versions. {why}"), div().into_any_element(), false),
        (None, None) => row("Old versions of apps", "Calculating…", div().into_any_element(), false),
    };
    let label = "Automatically remove old versions";
    let hint = if on { format!("After {}. {kept}", age_words(&age)) } else { "Old versions stay until you click Clean Up Now.".to_string() };
    let toggle = super::preferences::said_switch(super::preferences::switch(gpui::ElementId::Name("storage-auto-clean".into()), on), label, on).stop(cx).on_click(cx.listener(move |g, _, _, cx| set_after(g, if on { "off" } else { "30d" }, cx)));
    let mut choices: Vec<(String, String)> = AFTER.iter().map(|(a, w)| (a.to_string(), w.to_string())).collect();
    if !choices.iter().any(|(a, _)| *a == age) {
        choices.insert(choices.len() - 1, (age.clone(), age_words(&age)));
    }
    let picker = super::preferences::choice_popup("storage-clean-after".into(), "Remove old versions after", choices, &age, |g, value, cx| set_after(g, &value, cx), cx);
    let mut rows = vec![first, row(label, &hint, toggle.into_any_element(), !on)];
    if on {
        rows.push(row("Remove old versions after", "", picker.into_any_element(), true));
    }
    rows
}

pub fn page(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let Some(usage) = g.os.settings.live.storage.clone() else {
        return body.child(crate::motion::looking("storage-looking", "Calculating…"));
    };
    let busy = g.os.settings.storage_busy;
    let running = g.run.as_ref().is_some_and(|r| r.finished.is_none());
    let used = usage.size.saturating_sub(usage.free);
    let total = usage.size.max(1) as f32;
    let shown: Vec<&Piece> = usage.pieces.iter().filter(|p| p.bytes > 0 && !p.elsewhere).collect();
    let bar = div().flex().w_full().h(px(14.)).rounded(crate::look::round(4.)).overflow_hidden().bg(color::level_track()).children(shown.iter().map(|p| div().h_full().w(relative((p.bytes as f32 / total).min(1.))).bg(rgb(p.kind.colour()))));
    let legend = div().flex().flex_wrap().gap(px(14.)).children(shown.iter().map(|p| div().flex().items_center().gap(px(6.)).child(div().size(px(9.)).rounded_full().bg(rgb(p.kind.colour()))).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(p.kind.said().0))));
    let top = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(crate::look::shape::MODULE_INSET))
        .child(div().flex().justify_between().child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(format!("{} of {} used", size(used), size(usage.size)))).child(div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(format!("{} available", size(usage.free)))))
        .child(bar)
        .child(legend);
    let old = old_versions(g, &usage, running, cx);
    let n = usage.pieces.len();
    let rows: Vec<Div> = usage.pieces.iter().enumerate().map(|(i, p)| {
        let (name, about, _) = p.kind.said();
        let about = if p.elsewhere { format!("{about} Stored on a separate disk.") } else { about.to_string() };
        let about = if p.kind == Kind::Trash && g.os.settings.removing.as_deref() == Some("storage-trash") { "The items in the Trash are erased permanently. You can't undo this.".to_string() } else { about };
        let amount = div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(size(p.bytes));
        let action = match p.kind {
            Kind::Bundles if p.bytes > 0 => Some(usage.to_clean.clone()).filter(|l| !l.is_empty()).map(|list| {
                let label = if busy == Some("bundles") { "Cleaning Up…" } else { "Clean Up" };
                pill("storage-bundles".into(), label, false).when(busy.is_none(), |b| b.stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                    let list = list.clone();
                    free(g, "bundles", move || {
                        for (bundle, flag) in list {
                            crate::bounded::output(std::process::Command::new(bundle).arg(flag), Duration::from_secs(300));
                        }
                    }, cx)
                }))).into_any_element()
            }),
            // Emptying can't be undone: the first press asks.
            Kind::Trash if p.bytes > 0 && busy.is_none() && g.os.settings.removing.as_deref() == Some("storage-trash") => Some(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(pill("storage-trash-cancel".into(), "Cancel", false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                        g.os.settings.removing = None;
                        cx.notify();
                    })))
                    .child(pill("storage-trash".into(), "Erase Permanently", true).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                        g.os.settings.removing = None;
                        free(g, "trash", empty_trash, cx)
                    })))
                    .into_any_element(),
            ),
            Kind::Trash if p.bytes > 0 => {
                let label = if busy == Some("trash") { "Emptying…" } else { "Empty Trash" };
                Some(pill("storage-trash".into(), label, false).when(busy.is_none(), |b| b.stop(cx).on_click(cx.listener(|g, _, _, cx| {
                    g.os.settings.removing = Some("storage-trash".into());
                    cx.notify();
                }))).into_any_element())
            }
            _ => None,
        };
        let control = div().flex().items_center().gap(px(10.)).children(action).child(div().min_w(px(70.)).flex().justify_end().child(amount));
        row(name, &about, control.into_any_element(), i + 1 == n)
    }).collect();
    body.child(card("", vec![top]))
        .child(card("Old Versions", old))
        .child(card("Usage", rows))
        .child(crate::look::footnote("Apps and system files are shared by everyone on this computer. Many are shared between apps."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_in_words() {
        assert_eq!(size(0), "None");
        assert_eq!(size(512), "Under 1 MB");
        assert_eq!(size(340_000_000), "340 MB");
        assert_eq!(size(1_240_000_000), "1.2 GB");
        assert_eq!(size(512_000_000_000), "512 GB");
    }

    #[test]
    fn du_counts_a_folder() {
        let dir = std::env::temp_dir().join(format!("nami-storage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a"), vec![7u8; 300_000]).unwrap();
        let counted = du(&dir);
        assert!((300_000..400_000).contains(&counted), "{counted}");
        assert_eq!(du(&dir.join("not-there")), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
