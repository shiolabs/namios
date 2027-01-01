//! namios-installer, the namiOS USB Writer for Windows, macOS and Linux. Finds the newest
//! release with an ISO at run time (no release built in), writes the ISO raw to a USB drive,
//! checks it against the signed SHA256SUMS (release.rs) and reads it back. The writing is
//! `namios-installer write`, run with admin rights (pkexec, UAC, macOS prompt); it reports
//! progress in a file, stderr in another beside it. On Linux it ships as a nami bundle.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../../../nami/gui/src/look.rs"]
#[allow(dead_code)]
mod look;
#[path = "../../../nami/gui/src/tip.rs"]
mod tip;
#[path = "../../../nami/gui/src/motion.rs"]
mod motion;
// For `NAMI_PAGE_TIMES`; only Settings uses it.
#[path = "../../../nami/gui/src/page_times.rs"]
#[allow(dead_code)]
mod page_times;
/// Re-exported for motion.
mod ui {
    pub use crate::look::color;
}
/// The look needs a glyph function; nothing here draws one.
mod icons {
    pub fn glyph(name: &str, size: f32, colour: u32) -> gpui::Svg {
        use gpui::Styled as _;
        gpui::svg().path(format!("icons/{name}.svg")).size(crate::look::px(size)).flex_none().text_color(gpui::rgb(colour))
    }
}
#[path = "../../../nami/gui/src/stick/disks.rs"]
mod disks;
#[path = "../../../nami/gui/src/stick/release.rs"]
#[allow(dead_code)]
mod release;
#[path = "../../../nami/gui/src/stick/write.rs"]
mod write;
#[path = "../../../nami/src/net.rs"]
#[allow(dead_code)]
mod net;

use crate::look::Type as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Bounds, Context, FocusHandle, FontWeight, KeyBinding, Window, WindowBounds, WindowOptions, actions, div, rgb, size};

actions!(installer, [FocusNext, FocusPrev, Back]);
use crate::look::px;
use crate::look::Stop;
use crate::look::text;

use disks::Disk;
use look::{choice, color, Press as _};
use release::Release;

enum State {
    Pick,
    /// The writer's progress file, its last word, and start time.
    Working { progress: PathBuf, step: String, done: u64, total: u64, since: Instant, child: Option<std::process::Child> },
    Done,
    Failed(String),
}

struct Stick {
    release: Option<Result<Release, String>>,
    disks: Vec<Disk>,
    picked: Option<String>,
    state: State,
    /// The drive to erase, awaiting confirmation.
    confirming: Option<Disk>,
    /// Focused so Esc and Tab work with nothing else focused.
    focus: FocusHandle,
}

#[derive(Debug, PartialEq)]
enum Escape {
    /// Cancelled erasing: back to the drives.
    Unconfirm,
    /// Done or failed: back to the drives.
    ToPick,
    /// While writing, only Stop stops it, never a stray key.
    Nothing,
}

fn escape(confirming: bool, state: &State) -> Escape {
    match state {
        _ if confirming => Escape::Unconfirm,
        State::Done | State::Failed(_) => Escape::ToPick,
        State::Pick | State::Working { .. } => Escape::Nothing,
    }
}

/// A drive unplugged or replaced while confirming isn't erased.
fn still_there(asked: &Disk, disks: &[Disk], picked: Option<&str>) -> bool {
    picked == Some(asked.path.as_str()) && disks.contains(asked)
}

/// The ISO's size; 0 (any drive) until known.
fn least(release: &Option<Result<Release, String>>) -> u64 {
    match release {
        Some(Ok(r)) => r.size,
        _ => 0,
    }
}

/// Keeps the picked drive while it's there and big enough, else the first that is.
fn pick(disks: &[Disk], picked: Option<&str>, least: u64) -> Option<String> {
    let fits = |d: &&Disk| d.bytes >= least;
    disks.iter().filter(fits).find(|d| Some(d.path.as_str()) == picked).or_else(|| disks.iter().find(fits)).map(|d| d.path.clone())
}

impl Stick {
    fn new(cx: &mut Context<Self>) -> Self {
        // The release once (again on retry); drives every few seconds while picking.
        Self::find_release(cx);
        cx.spawn(async move |this, cx| {
            loop {
                let d = cx.background_executor().spawn(async { disks::list() }).await;
                let ok = this.update(cx, |s, cx| {
                    if matches!(s.state, State::Pick | State::Done | State::Failed(_)) && s.disks != d {
                        s.picked = pick(&d, s.picked.as_deref(), least(&s.release));
                        s.disks = d;
                        if s.confirming.as_ref().is_some_and(|c| !still_there(c, &s.disks, s.picked.as_deref())) {
                            s.confirming = None;
                        }
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })
        .detach();
        Stick { release: None, disks: Vec::new(), picked: None, state: State::Pick, confirming: None, focus: cx.focus_handle() }
    }

    fn find_release(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async { release::latest() }).await;
            // Logged once, when it's found, not on each redraw.
            if let Err(e) = &r {
                eprintln!("namios-installer: couldn't find the latest release: {e}");
            }
            let _ = this.update(cx, |s, cx| {
                s.release = Some(r);
                // Size now known: drop a pick that's too small.
                s.picked = pick(&s.disks, s.picked.as_deref(), least(&s.release));
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(r)) = &self.release else { return };
        let Some(disk) = self.picked.clone() else { return };
        match begin(&disk, r) {
            Ok((progress, child)) => self.state = State::Working { progress, step: "start".into(), done: 0, total: r.size, since: Instant::now(), child: Some(child) },
            Err(e) => {
                self.state = State::Failed(e);
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let go_on = this.update(cx, |s, cx| s.look(cx));
                if !matches!(go_on, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// False once done.
    fn look(&mut self, cx: &mut Context<Self>) -> bool {
        let State::Working { progress, step, done, total, child, .. } = &mut self.state else { return false };
        if let Some(end) = hear(progress, step, done, total, child) {
            self.state = match end {
                Ok(()) => State::Done,
                Err(m) => State::Failed(m),
            };
            cx.notify();
            return false;
        }
        cx.notify();
        true
    }

    /// Asks first, naming the drive; Cancel has keyboard focus.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(disk) = self.disks.iter().find(|d| Some(&d.path) == self.picked.as_ref()).cloned() else { return };
        self.confirming = Some(disk);
        look::focus_stop("cancel-erase", window, cx);
        cx.notify();
    }

    /// Writes only if it's still the drive confirmed.
    fn erase(&mut self, cx: &mut Context<Self>) {
        if let Some(asked) = self.confirming.take() {
            if still_there(&asked, &self.disks, self.picked.as_deref()) {
                self.start(cx);
            }
        }
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match escape(self.confirming.is_some(), &self.state) {
            Escape::Unconfirm => {
                self.confirming = None;
                look::focus_stop("make", window, cx);
            }
            Escape::ToPick => self.state = State::Pick,
            Escape::Nothing => return,
        }
        cx.notify();
    }

    fn stop(&mut self) {
        if let State::Working { progress, .. } = &self.state {
            let _ = std::fs::write(progress.with_extension("stop"), "");
        }
    }
}

/// Returns its progress file and the process to watch (pkexec, or the platform's prompt).
fn begin(disk: &str, r: &Release) -> Result<(PathBuf, std::process::Child), String> {
    let progress = std::env::temp_dir().join(format!("namios-installer-{}.json", std::process::id()));
    let _ = std::fs::remove_file(progress.with_extension("stop"));
    if let Err(e) = std::fs::write(&progress, "{\"step\":\"start\"}\n") {
        eprintln!("namios-installer: couldn't write {}: {e}", progress.display());
        return Err("The USB Writer couldn't start. Try again.".into());
    }
    let args = vec!["write".to_string(), "--disk".into(), disk.into(), "--url".into(), r.url.clone(), "--sha256".into(), r.sha256.clone(), "--progress".into(), progress.display().to_string()];
    let child = elevated(&args, &log_of(&progress))?;
    Ok((progress, child))
}

/// The writer's and the admin prompt's stderr, beside the progress file.
fn log_of(progress: &Path) -> PathBuf {
    progress.with_extension("log")
}

/// Some once finished: done, or the error in the window's words.
fn hear(progress: &Path, step: &mut String, done: &mut u64, total: &mut u64, child: &mut Option<std::process::Child>) -> Option<Result<(), String>> {
    let read = || -> Option<serde_json::Value> { std::fs::read_to_string(progress).ok().and_then(|t| serde_json::from_str(t.trim()).ok()) };
    let finish = |end: Result<(), String>| {
        let _ = std::fs::remove_file(progress);
        let _ = std::fs::remove_file(log_of(progress));
        Some(end)
    };
    if let Some(v) = read() {
        if let Some(end) = last_word(&v) {
            return finish(end);
        }
        let s = v["step"].as_str().unwrap_or("").to_string();
        if s != *step {
            *step = s;
        }
        *done = v["done"].as_u64().unwrap_or(0);
        if let Some(t) = v["total"].as_u64().filter(|t| *t > 0) {
            *total = t;
        }
    }
    // Exited without a last word: refused, or failed with the reason on stderr.
    let status = child.as_mut().and_then(|c| c.try_wait().ok().flatten())?;
    *child = None;
    // The last word may have landed just before exit.
    if let Some(end) = read().as_ref().and_then(last_word) {
        return finish(end);
    }
    let said = std::fs::read_to_string(log_of(progress)).unwrap_or_default();
    if !said.trim().is_empty() {
        eprintln!("namios-installer: the writer stopped ({status}):\n{}", said.trim_end());
    }
    finish(Err(stopped_early(std::env::consts::OS, status.success(), status.code(), &said)))
}

fn last_word(v: &serde_json::Value) -> Option<Result<(), String>> {
    match v["step"].as_str() {
        Some("done") => Some(Ok(())),
        Some("error") => {
            let m = v["message"].as_str().unwrap_or("Something went wrong. Try again.");
            Some(Err(if m == "stopped" { "Stopped. The USB drive is incomplete. Make it again before you use it.".into() } else { m.into() }))
        }
        _ => None,
    }
}

/// Refused (pkexec 126, macOS "User canceled" -128; on Windows UAC refusal and failure look
/// alike) or allowed and then failed: its last stderr line.
fn stopped_early(os: &str, success: bool, code: Option<i32>, said: &str) -> String {
    if success {
        return "The USB Writer couldn't start. Try again.".into();
    }
    let refused = match os {
        "linux" => code == Some(126),
        "macos" => said.contains("(-128)"),
        _ => true,
    };
    if refused {
        return "The USB Writer needs your permission. Try again, and allow it when asked.".into();
    }
    // Skip pkexec's trailing "This incident has been reported.".
    let last = said.lines().map(str::trim).rfind(|l| !l.is_empty() && *l != "This incident has been reported.").unwrap_or("");
    let last: String = last.strip_prefix("namios-installer: ").unwrap_or(last).chars().take(300).collect();
    match (last.is_empty(), code) {
        (false, _) => format!("The USB Writer couldn't write to the USB drive: {last}"),
        (true, Some(c)) => format!("The USB Writer stopped before writing to the USB drive (error {c}). Try again."),
        (true, None) => "The USB Writer stopped before writing to the USB drive. Try again.".into(),
    }
}

fn elevated(args: &[String], log: &Path) -> Result<std::process::Child, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let err = std::fs::File::create(log).map_err(|e| format!("The USB Writer couldn't start ({e}). Try again."))?;
    // A file (a test's USB drive) needs no admin.
    if arg(args, "--disk").is_some_and(|d| std::fs::metadata(&d).is_ok_and(|m| m.is_file())) {
        return std::process::Command::new(&me).args(args).stdin(std::process::Stdio::null()).stderr(err).spawn().map_err(|e| e.to_string());
    }
    #[cfg(target_os = "linux")]
    {
        let mut c = if unsafe { libc::geteuid() } == 0 { std::process::Command::new(&me) } else {
            let mut c = std::process::Command::new("pkexec");
            c.args(pkexec_line(&me, own_bundle(&me, std::env::var_os("NAMI_BUNDLE").map(PathBuf::from)).as_deref(), std::env::vars_os()));
            c
        };
        c.args(args).stdin(std::process::Stdio::null()).stderr(err);
        c.spawn().map_err(|e| format!("Couldn't ask for permission (pkexec): {e}"))
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // Waits for UAC's prompt and the writer.
        let quote = |a: &str| format!("'{}'", a.replace('\'', "''"));
        let list = args.iter().map(|a| quote(&format!("\"{a}\""))).collect::<Vec<_>>().join(",");
        let script = format!("$p = Start-Process -FilePath {} -ArgumentList {list} -Verb RunAs -WindowStyle Hidden -PassThru -Wait; exit $p.ExitCode", quote(&me.display().to_string()));
        std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).creation_flags(0x0800_0000).stderr(err).spawn().map_err(|e| e.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        let sh = |a: &str| format!("'{}'", a.replace('\'', r"'\''"));
        let line = std::iter::once(me.display().to_string()).chain(args.iter().cloned()).map(|a| sh(&a)).collect::<Vec<_>>().join(" ");
        let script = format!("do shell script \"{}\" with prompt \"The namiOS USB Writer needs permission to write to the USB drive.\" with administrator privileges", line.replace('\\', "\\\\").replace('"', "\\\""));
        std::process::Command::new("osascript").args(["-e", &script]).stderr(err).spawn().map_err(|e| e.to_string())
    }
}

/// The bundle file this copy was started from (NAMI_BUNDLE), only if this program sits in
/// that bundle's unpacked store (`<cache>/store` beside `<cache>/prefix`): programs started
/// from inside another bundle inherit its NAMI_BUNDLE.
#[cfg(any(target_os = "linux", test))]
fn own_bundle(me: &Path, bundle: Option<PathBuf>) -> Option<PathBuf> {
    let bundle = bundle.filter(|b| b.is_file())?;
    let store = me.parent()?;
    (store.file_name()? == "store" && store.with_file_name("prefix").is_file()).then_some(bundle)
}

/// pkexec clears the environment, so a bundle restarts itself (unpacking into root's cache),
/// and otherwise the loader variables that are set (nix-ld's, LD_LIBRARY_PATH) go via env.
#[cfg(any(target_os = "linux", test))]
fn pkexec_line(me: &Path, bundle: Option<&Path>, vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> Vec<std::ffi::OsString> {
    if let Some(b) = bundle {
        return vec![b.into()];
    }
    let keep: Vec<std::ffi::OsString> = vars
        .filter(|(k, v)| !v.is_empty() && k.to_str().is_some_and(|k| k == "LD_LIBRARY_PATH" || k.starts_with("NIX_LD")))
        .map(|(mut k, v)| {
            k.push("=");
            k.push(v);
            k
        })
        .collect();
    if keep.is_empty() {
        return vec![me.into()];
    }
    std::iter::once("/usr/bin/env".into()).chain(keep).chain(std::iter::once(me.into())).collect()
}

/// None: no measure; the bar shows activity.
fn step_said(step: &str, done: u64, total: u64) -> (&'static str, Option<f64>, String) {
    let part = Some(done as f64 / total.max(1) as f64);
    let of = || format!("{} of {}", gb(done), gb(total));
    match step {
        "check" => ("Verifying the USB drive…", part, of()),
        "write" => ("Downloading namiOS…", part, of()),
        "prepare" => ("Preparing the USB drive…", None, String::new()),
        _ => ("Waiting for permission…", None, String::new()),
    }
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

/// Sized as drives are sold.
fn whole_gb(b: u64) -> String {
    disks::size_to_ask(b)
}

fn muted(t: impl Into<String>) -> gpui::Div {
    div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(t.into())
}

/// The namiOS site's look (site.css, ahero.css): flat greys, white cards, one black pill
/// (white in dark), no accent. Each is (light, dark).
mod site {
    use std::sync::atomic::Ordering;

    /// `--bg` / ahero's `--sky-top`.
    pub const GROUND: (u32, u32) = (0xf5f5f7, 0x111113);
    /// `--panel`.
    pub const CARD: (u32, u32) = (0xffffff, 0x1c1c1e);
    /// `--text`; `--text-strong` in dark.
    pub const TEXT: (u32, u32) = (0x18181b, 0xf5f5f7);
    /// `--text-2`.
    pub const MUTED: (u32, u32) = (0x52525b, 0xa1a1a6);
    /// Empty radio ring: 3:1 on a card.
    pub const FAINT: (u32, u32) = (0x8e8e93, 0x6e6e73);
    /// `--border`, and buttons' `--border-strong`.
    pub const LINE: (u32, u32) = (0xebebee, 0x2c2c2e);
    pub const EDGE: (u32, u32) = (0xdcdce0, 0x3a3a3c);
    /// Hovered card, and the progress bar's track.
    pub const SOFT: (u32, u32) = (0xe8e8ed, 0x2c2c2e);
    /// Action, progress bar and focus ring: `.cta`'s #14171e (#f3f4f7 in dark); its text white
    /// (#0c0e13 in dark).
    pub const INK: (u32, u32) = (0x14171e, 0xf3f4f7);
    pub const ON_INK: (u32, u32) = (0xffffff, 0x0c0e13);
    /// Black in both, as the site's favicon.
    pub const TILE: u32 = 0x14171e;
    pub const ON_TILE: u32 = 0xffffff;

    fn pick((light, dark): (u32, u32)) -> u32 {
        if crate::look::color::DARK.load(Ordering::Relaxed) { dark } else { light }
    }
    pub fn ink() -> u32 {
        pick(INK)
    }
    pub fn on_ink() -> u32 {
        pick(ON_INK)
    }

    /// Replaces namiOS's colours and accent in the shared look with the site's.
    pub fn apply() {
        let slots = [(0, TEXT), (1, MUTED), (2, FAINT), (3, LINE), (4, EDGE), (5, SOFT), (6, CARD), (7, GROUND), (8, CARD), (9, INK), (10, ON_INK), (11, INK)];
        for (slot, (light, dark)) in slots {
            crate::look::color::set_slot(false, slot, Some(light));
            crate::look::color::set_slot(true, slot, Some(dark));
        }
    }
}

/// The action as `.cta`, others as `.ghost`.
fn button(id: &'static str, label: &'static str, primary: bool, enabled: bool) -> gpui::Stateful<gpui::Div> {
    let b = div().id(id).px(px(18.)).h(px(look::shape::BUTTON)).flex().items_center().rounded_full().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(label);
    let b = if primary {
        b.bg(rgb(site::ink())).text_color(rgb(site::on_ink()))
    } else {
        b.border_1().border_color(rgb(color::field_line())).text_color(rgb(color::text()))
    };
    match (enabled, primary) {
        (false, _) => b.opacity(0.4),
        (true, true) => b.cursor_pointer().hover(|s| s.opacity(0.86)).press(),
        (true, false) => b.cursor_pointer().hover(|s| s.bg(rgb(color::soft()))).press(),
    }
}

fn destructive_button(id: &'static str, label: &'static str) -> gpui::Stateful<gpui::Div> {
    div().id(id).px(px(18.)).h(px(look::shape::BUTTON)).flex().items_center().rounded_full().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).bg(rgb(color::bad())).text_color(rgb(color::on_bad())).cursor_pointer().hover(|s| s.opacity(0.86)).press().child(label)
}

/// As site/public/favicon.svg (its 24 points at 40); a hairline in dark keeps the tile's edge.
fn mark() -> gpui::Div {
    let at = |n: f32| px(n * 40. / 24.);
    div()
        .size(at(24.))
        .flex_none()
        .relative()
        .rounded(at(5.5))
        .bg(rgb(site::TILE))
        .when(color::DARK.load(std::sync::atomic::Ordering::Relaxed), |d| {
            d.shadow(vec![gpui::BoxShadow { color: gpui::rgba(0xffffff24).into(), offset: gpui::point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false }])
        })
        .child(div().absolute().top(at(4.)).left(at(4.)).size(at(16.)).rounded(at(4.5)).border(at(2.)).border_color(rgb(site::ON_TILE)))
        .child(div().absolute().top(at(11.2)).left(at(11.2)).size(at(5.)).rounded(at(1.4)).bg(rgb(site::ON_TILE)))
}

/// Glides (`motion::bar`); with no measure, a moving segment so it never looks stuck.
fn bar(part: Option<f64>) -> gpui::AnyElement {
    motion::bar("bar", part.map(|p| p as f32), 6., site::ink())
}

impl Stick {
    /// Cancel has Esc and keyboard focus.
    fn confirm(&self, body: gpui::Div, asked: &Disk, cx: &mut Context<Self>) -> gpui::Div {
        body.child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(format!("Erase {}?", asked.named())))
            .child(muted(format!("All data on this USB drive ({}) will be permanently erased.", asked.path)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("cancel-erase", "Cancel", false, true).stop(cx).on_click(cx.listener(|s, _, window, cx| {
                        s.confirming = None;
                        look::focus_stop("make", window, cx);
                        cx.notify();
                    })))
                    .child(destructive_button("erase", "Erase").stop(cx).on_click(cx.listener(|s, _, _, cx| s.erase(cx)))),
            )
    }

    fn drives(&self, mut body: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        match &self.release {
            None => body = body.child(muted("Finding the latest namiOS…")),
            // Details go to the log; the window says what to do.
            Some(Err(_)) => {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(div().flex_1().min_w_0().text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child("Can't connect to the namiOS website. Check your internet connection, then try again."))
                        .child(button("find-again", "Try Again", false, true).flex_none().stop(cx).on_click(cx.listener(|s, _, _, cx| {
                            s.release = None;
                            Self::find_release(cx);
                            cx.notify();
                        }))),
                )
            }
            Some(Ok(r)) => body = body.child(muted(format!("Download size: {}. You need a USB drive of {} or more. All data on it will be erased.", gb(r.size), whole_gb(r.size)))),
        }
        if self.disks.is_empty() {
            body = body.child(div().p(px(16.)).rounded(crate::look::round(crate::look::shape::CONTROL)).border_1().border_color(rgb(color::line())).bg(rgb(color::panel())).text_size(px(text::BODY)).text_color(rgb(color::muted())).child("Plug in a USB drive."));
        }
        let least = least(&self.release);
        for (i, d) in self.disks.iter().enumerate() {
            let fits = d.bytes >= least;
            let path = d.path.clone();
            let picked = self.picked.as_deref() == Some(&d.path);
            // Picked cards stay white; the ring and radio show it.
            let card = choice(("disk", i), d.describe(), if fits { d.path.clone() } else { format!("{} (too small, needs {} or more)", d.path, whole_gb(least)) }, picked).bg(rgb(color::panel()));
            body = body.child(if fits { card.stop(cx).on_click(cx.listener(move |s, _, _, cx| { s.picked = Some(path.clone()); cx.notify(); })) } else { card.opacity(0.5) });
        }
        if let State::Failed(e) = &self.state {
            body = body.child(div().p(px(12.)).rounded(crate::look::round(crate::look::shape::CONTROL)).bg(rgb(color::bad_soft())).text_color(rgb(color::bad())).text_size(px(text::CALLOUT)).child(e.clone()));
        }
        let ready = matches!(self.release, Some(Ok(_))) && self.picked.is_some();
        let label = if matches!(self.state, State::Failed(_)) { "Try Again" } else { "Make USB Drive" };
        body.child(div().flex().justify_end().gap(px(8.)).child(button("make", label, true, ready).when(ready, |b| b.stop(cx).on_click(cx.listener(|s, _, window, cx| s.ask(window, cx))))))
    }
}

impl Render for Stick {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match &self.release {
            Some(Ok(r)) => format!("namiOS {}", r.version),
            _ => "namiOS".into(),
        };
        let mut body = div().flex().flex_col().gap(px(14.)).flex_1().min_h(px(0.));
        match &self.state {
            State::Pick | State::Failed(_) if self.confirming.is_some() => {
                if let Some(asked) = self.confirming.clone() {
                    body = self.confirm(body, &asked, cx);
                }
            }
            State::Pick | State::Failed(_) => body = self.drives(body, cx),
            State::Working { step, done, total, since, .. } => {
                let (what, part, of) = step_said(step, *done, *total);
                let left = if let Some(part) = part.filter(|p| *p > 0.02 && step != "start") {
                    let s = since.elapsed().as_secs_f64() / part * (1.0 - part);
                    if s > 90.0 { format!(" · about {} minutes left", (s / 60.0).round()) } else { " · less than two minutes left".into() }
                } else {
                    String::new()
                };
                body = body
                    .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(what))
                    .child(bar(part))
                    .child(muted(format!("{of}{left}")))
                    .child(muted("Don't remove the USB drive until it's finished."))
                    .child(div().flex().justify_end().child(button("stop", "Stop", false, true).stop(cx).on_click(cx.listener(|s, _, _, cx| { s.stop(); cx.notify(); }))));
            }
            State::Done => {
                body = body
                    .child(div().flex().items_center().gap(px(10.)).child(div().size(px(10.)).rounded_full().bg(rgb(color::good()))).child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Your USB drive is ready")))
                    .child(muted("1. Leave the USB drive plugged in and restart the computer. As it starts, press F12, F10, F9 or Esc (depending on the computer), then choose the USB drive."))
                    .child(muted("2. If Secure Boot is on, a blue screen appears once to enroll namiOS's key. Choose Enroll key from disk, the USB drive, nami-key.cer, then Continue and Yes."))
                    .child(muted("3. A short welcome opens. At its end, choose Try namiOS to look around, or Install namiOS to put it on the computer's disk, next to Windows or instead of it. While you try it, nothing is saved and the disk isn't changed."))
                    .child(div().flex().justify_end().child(button("again", "Make Another", false, true).stop(cx).on_click(cx.listener(|s, _, _, cx| { s.state = State::Pick; cx.notify(); }))));
            }
        }
        div()
            .size_full()
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrev, window, cx| window.focus_prev(cx))
            .on_action(cx.listener(|s, _: &Back, window, cx| s.back(window, cx)))
            .track_focus(&self.focus)
            .bg(rgb(color::ground()))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(div().flex().items_center().gap(px(12.)).child(mark()).child(div().flex().flex_col().child(div().type_size(text::DIALOG).font_weight(FontWeight::SEMIBOLD).child(title)).child(muted("Make a USB drive to try and install namiOS"))))
            .child(body)
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn main() {
    look::set_type();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("write") {
        let need = |n: &str| arg(&args, n).unwrap_or_else(|| { eprintln!("namios-installer write: {n} <...>"); std::process::exit(2) });
        let job = write::Job { url: need("--url"), sha256: need("--sha256"), disk: need("--disk"), progress: PathBuf::from(need("--progress")), then: None };
        std::process::exit(write::run(&job));
    }
    if args.first().map(String::as_str) == Some("list") {
        for d in disks::list() {
            println!("{}\t{}\t{}", d.path, d.bytes, d.name);
        }
        return;
    }
    // For tests: writes the latest release to --disk with admin rights, as the window does, and
    // prints what the window would say.
    if args.first().map(String::as_str) == Some("make") {
        let disk = arg(&args, "--disk").unwrap_or_else(|| { eprintln!("namios-installer make: --disk <...>"); std::process::exit(2) });
        let r = release::latest().unwrap_or_else(|e| { eprintln!("namios-installer: {e}"); std::process::exit(1) });
        let (progress, child) = begin(&disk, &r).unwrap_or_else(|e| { println!("{e}"); std::process::exit(1) });
        let (mut step, mut done, mut total, mut child) = ("start".to_string(), 0, r.size, Some(child));
        loop {
            std::thread::sleep(Duration::from_millis(300));
            match hear(&progress, &mut step, &mut done, &mut total, &mut child) {
                None => {}
                Some(Ok(())) => {
                    println!("Your USB drive is ready");
                    return;
                }
                Some(Err(m)) => {
                    println!("{m}");
                    std::process::exit(1)
                }
            }
        }
    }
    // For tests: the release the window would write, checksums verified (NAMI_STICK_BASE,
    // NAMI_STICK_KEY).
    if args.first().map(String::as_str) == Some("latest") {
        match release::latest() {
            Ok(r) => println!("{}\t{}\t{}\t{}", r.version, r.url, r.size, r.sha256),
            Err(e) => {
                eprintln!("namios-installer: {e}");
                std::process::exit(1)
            }
        }
        return;
    }
    gpui_platform::application().run(|cx: &mut App| {
        let fonts = [
            &include_bytes!("../../../nami/gui/fonts/Geist-Regular.ttf")[..],
            include_bytes!("../../../nami/gui/fonts/Geist-Medium.ttf"),
            include_bytes!("../../../nami/gui/fonts/Geist-SemiBold.ttf"),
            include_bytes!("../../../nami/gui/fonts/Geist-Bold.ttf"),
            include_bytes!("../../../nami/gui/fonts/GeistMono-Regular.otf"),
        ];
        cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).collect()).expect("namios-installer's fonts");
        cx.bind_keys([KeyBinding::new("tab", FocusNext, None), KeyBinding::new("shift-tab", FocusPrev, None), KeyBinding::new("escape", Back, None)]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(560.), px(480.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), app_id: Some("namios-installer".into()), titlebar: Some(gpui::TitlebarOptions { title: Some("namiOS USB Writer".into()), ..Default::default() }), ..Default::default() },
            |window, cx| {
                // As nami-gui takes it.
                let dark = match std::env::var("NAMI_THEME").as_deref() {
                    Ok("dark") => true,
                    Ok("light") => false,
                    _ => matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark),
                };
                look::color::DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
                site::apply();
                let stick = cx.new(Stick::new);
                let focus = stick.read(cx).focus.clone();
                window.focus(&focus, cx);
                stick
            },
        )
        .expect("namios-installer's window");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(path: &str, bytes: u64) -> Disk {
        Disk { path: path.into(), name: "SanDisk Ultra".into(), bytes }
    }

    fn ratio(a: u32, b: u32) -> f64 {
        let channel = |v: u32| {
            let v = f64::from(v & 255) / 255.;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let lum = |c: u32| 0.2126 * channel(c >> 16) + 0.7152 * channel(c >> 8) + 0.0722 * channel(c);
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn the_sites_colours_read_in_light_and_dark() {
        for dark in [false, true] {
            let of = |(light, dark_one): (u32, u32)| if dark { dark_one } else { light };
            // Text on window, card and hovered card: AA.
            for ground in [site::GROUND, site::CARD, site::SOFT] {
                assert!(ratio(of(site::TEXT), of(ground)) >= 7., "text dark={dark} on {:06x}", of(ground));
                assert!(ratio(of(site::MUTED), of(ground)) >= 4.5, "muted dark={dark} on {:06x}: {:.2}", of(ground), ratio(of(site::MUTED), of(ground)));
            }
            // Controls (pill, bar, focus ring, radio) need 3:1.
            assert!(ratio(of(site::ON_INK), of(site::INK)) >= 7., "on the pill dark={dark}");
            assert!(ratio(of(site::INK), of(site::GROUND)) >= 3., "pill dark={dark}");
            assert!(ratio(of(site::INK), of(site::SOFT)) >= 3., "bar dark={dark}");
            assert!(ratio(of(site::FAINT), of(site::CARD)) >= 3., "radio dark={dark}: {:.2}", ratio(of(site::FAINT), of(site::CARD)));
            assert!(ratio(site::ON_TILE, site::TILE) >= 7.);
        }
        // Pure greys: channels within a few steps (`.cta`'s #14171e the most).
        let all = [site::GROUND, site::CARD, site::TEXT, site::MUTED, site::FAINT, site::LINE, site::EDGE, site::SOFT, site::INK, site::ON_INK, (site::TILE, site::ON_TILE)];
        for c in all.into_iter().flat_map(|(l, d)| [l, d]) {
            let [r, g, b] = [c >> 16, (c >> 8) & 255, c & 255];
            assert!(r.max(g).max(b) - r.min(g).min(b) <= 10, "{c:06x} is tinted");
        }
    }

    #[test]
    fn only_steps_with_a_measure_have_one() {
        let (what, part, of) = step_said("write", 1_000_000_000, 4_000_000_000);
        assert_eq!((what, part, of.as_str()), ("Downloading namiOS…", Some(0.25), "1.0 GB of 4.0 GB"));
        assert_eq!(step_said("check", 0, 0).1, Some(0.));
        for step in ["prepare", "start"] {
            assert_eq!(step_said(step, 0, 0).1, None, "{step}");
        }
    }

    #[test]
    fn esc_goes_back_a_step() {
        assert_eq!(escape(true, &State::Pick), Escape::Unconfirm);
        assert_eq!(escape(true, &State::Failed("no".into())), Escape::Unconfirm);
        assert_eq!(escape(false, &State::Done), Escape::ToPick);
        assert_eq!(escape(false, &State::Failed("no".into())), Escape::ToPick);
        assert_eq!(escape(false, &State::Pick), Escape::Nothing);
        // While writing, Esc stops nothing.
        let working = State::Working { progress: PathBuf::new(), step: "write".into(), done: 0, total: 1, since: Instant::now(), child: None };
        assert_eq!(escape(false, &working), Escape::Nothing);
    }

    #[test]
    fn only_the_one_asked_about_is_erased() {
        let asked = disk("/dev/sdb", 32_000_000_000);
        assert!(still_there(&asked, &[disk("/dev/sda", 64_000_000_000), asked.clone()], Some("/dev/sdb")));
        // Unplugged; another picked; another under the same name.
        assert!(!still_there(&asked, &[disk("/dev/sda", 64_000_000_000)], Some("/dev/sdb")));
        assert!(!still_there(&asked, &[asked.clone(), disk("/dev/sdc", 32_000_000_000)], Some("/dev/sdc")));
        assert!(!still_there(&asked, &[disk("/dev/sdb", 16_000_000_000)], Some("/dev/sdb")));
    }

    #[test]
    fn what_pkexec_runs() {
        let me = Path::new("/home/ada/Downloads/namios-installer.bin");
        let vars = |v: &[(&str, &str)]| v.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect::<Vec<(std::ffi::OsString, std::ffi::OsString)>>().into_iter();
        let line = |b: Option<&Path>, v: &[(&str, &str)]| pkexec_line(me, b, vars(v)).into_iter().map(|a| a.into_string().unwrap()).collect::<Vec<_>>();
        assert_eq!(line(None, &[("HOME", "/home/ada"), ("PATH", "/usr/bin")]), [me.to_str().unwrap()]);
        // NixOS with nix-ld: its variables go along, only those set.
        let nix_ld = [("NIX_LD", "/run/current-system/sw/share/nix-ld/lib/ld.so"), ("NIX_LD_LIBRARY_PATH", "/run/current-system/sw/share/nix-ld/lib"), ("LD_LIBRARY_PATH", ""), ("DISPLAY", ":0")];
        assert_eq!(line(None, &nix_ld), ["/usr/bin/env", "NIX_LD=/run/current-system/sw/share/nix-ld/lib/ld.so", "NIX_LD_LIBRARY_PATH=/run/current-system/sw/share/nix-ld/lib", me.to_str().unwrap()]);
        assert_eq!(line(None, &[("LD_LIBRARY_PATH", "/opt/x/lib"), ("NIX_LD_x86_64_linux", "/ld.so")]), ["/usr/bin/env", "LD_LIBRARY_PATH=/opt/x/lib", "NIX_LD_x86_64_linux=/ld.so", me.to_str().unwrap()]);
        let b = Path::new("/home/ada/Downloads/namios-installer");
        assert_eq!(line(Some(b), &nix_ld), [b.to_str().unwrap()]);
    }

    #[test]
    fn only_its_own_bundle() {
        let d = std::env::temp_dir().join(format!("namios-installer-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (cache, file) = (d.join("cache"), d.join("namios-installer"));
        std::fs::create_dir_all(cache.join("store")).unwrap();
        std::fs::write(cache.join("prefix"), "/tmp/abcde\n").unwrap();
        std::fs::write(&file, "a bundle").unwrap();
        let unpacked = cache.join("store/0123456789abcdfghijklmnpqrsvwxyz-namios-installer");
        assert_eq!(own_bundle(&unpacked, Some(file.clone())), Some(file.clone()));
        assert_eq!(own_bundle(&unpacked, None), None);
        assert_eq!(own_bundle(&unpacked, Some(d.join("gone"))), None);
        // Started from inside another bundle.
        assert_eq!(own_bundle(&d.join("namios-installer.bin"), Some(file.clone())), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn why_it_stopped_before_writing() {
        let permission = "The USB Writer needs your permission. Try again, and allow it when asked.";
        // pkexec: 126 dismissed; 127 refused or couldn't start.
        assert_eq!(stopped_early("linux", false, Some(126), "Error executing command as another user: Request dismissed\n"), permission);
        assert_eq!(stopped_early("linux", false, Some(127), "Error executing command as another user: Not authorized\n\nThis incident has been reported.\n"), "The USB Writer couldn't write to the USB drive: Error executing command as another user: Not authorized");
        // Allowed, then failed to start (pkexec without NIX_LD).
        assert_eq!(stopped_early("linux", false, Some(127), "cannot execute namios-installer.bin: NIX_LD or NIX_LD_x86_64_linux is not set\n"), "The USB Writer couldn't write to the USB drive: cannot execute namios-installer.bin: NIX_LD or NIX_LD_x86_64_linux is not set");
        assert_eq!(stopped_early("linux", false, Some(1), "namios-installer: unpacking: No space left on device\n"), "The USB Writer couldn't write to the USB drive: unpacking: No space left on device");
        assert_eq!(stopped_early("linux", false, Some(1), ""), "The USB Writer stopped before writing to the USB drive (error 1). Try again.");
        assert_eq!(stopped_early("linux", false, None, ""), "The USB Writer stopped before writing to the USB drive. Try again.");
        assert_eq!(stopped_early("linux", true, Some(0), ""), "The USB Writer couldn't start. Try again.");
        assert_eq!(stopped_early("macos", false, Some(1), "0:300: execution error: User canceled. (-128)\n"), permission);
        assert!(stopped_early("macos", false, Some(1), "0:300: execution error: dd: /dev/rdisk4: Resource busy (1)\n").ends_with("Resource busy (1)"));
        assert_eq!(stopped_early("windows", false, Some(1), "anything"), permission);
    }

    #[test]
    fn the_writers_last_word() {
        let d = std::env::temp_dir().join(format!("namios-installer-hear-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let progress = d.join("p.json");
        let (mut step, mut done, mut total) = ("start".to_string(), 0, 10);
        let run = |code: &str| Some(std::process::Command::new("sh").args(["-c", code]).stderr(std::fs::File::create(log_of(&progress)).unwrap()).spawn().unwrap());
        std::fs::write(&progress, "{\"step\":\"write\",\"done\":4,\"total\":20}\n").unwrap();
        let mut child = run("sleep 5");
        assert_eq!(hear(&progress, &mut step, &mut done, &mut total, &mut child), None);
        assert_eq!((step.as_str(), done, total), ("write", 4, 20));
        child.take().unwrap().kill().unwrap();
        // Failed with a reason on stderr; its files are removed.
        let mut child = run("echo 'namios-installer: opening /dev/sdb: Permission denied' >&2; exit 1");
        let end = loop {
            if let Some(end) = hear(&progress, &mut step, &mut done, &mut total, &mut child) {
                break end;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(end, Err("The USB Writer couldn't write to the USB drive: opening /dev/sdb: Permission denied".into()));
        assert!(!progress.exists() && !log_of(&progress).exists());
        // The last word, written just before exit, counts.
        std::fs::write(&progress, "{\"step\":\"done\"}\n").unwrap();
        let mut child = run("exit 0");
        assert_eq!(hear(&progress, &mut step, &mut done, &mut total, &mut child), Some(Ok(())));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_drive_as_big_as_the_iso() {
        let r = |size| Some(Ok(Release { version: "1".into(), url: String::new(), size, sha256: String::new() }));
        assert_eq!(least(&r(3_600_000_000)), 3_600_000_000);
        assert_eq!(least(&None), 0);
        assert_eq!(whole_gb(3_600_000_000), "4 GB");
        assert_eq!(whole_gb(4_000_000_000), "4 GB");
        let disks = [disk("/dev/sdb", 2_000_000_000), disk("/dev/sdc", 8_000_000_000), disk("/dev/sdd", 16_000_000_000)];
        assert_eq!(pick(&disks, None, 3_600_000_000).as_deref(), Some("/dev/sdc"));
        assert_eq!(pick(&disks, Some("/dev/sdd"), 3_600_000_000).as_deref(), Some("/dev/sdd"));
        assert_eq!(pick(&disks, Some("/dev/sdb"), 3_600_000_000).as_deref(), Some("/dev/sdc"));
        // ISO size unknown: any drive.
        assert_eq!(pick(&disks, Some("/dev/sdb"), 0).as_deref(), Some("/dev/sdb"));
        assert_eq!(pick(&disks[..1], None, 3_600_000_000), None);
    }
}
