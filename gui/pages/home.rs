//! Data for General's header and the sidebar's values. Started at launch (`early`) so the
//! first frame has it, then refreshed while the window is open.

use crate::Shell;
use gpui::Context;
use serde_json::Value;

use super::preferences;

/// Bytes, on the apps' filesystem.
pub fn space() -> Option<(u64, u64)> {
    let root = std::env::var_os("NAMI_ROOT").map(std::path::PathBuf::from).unwrap_or_else(|| "/".into());
    let nix = root.join("nix");
    let at = if nix.is_dir() { nix } else { root };
    // statvfs, not a `df` run: it's asked on the UI thread after each change.
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(at.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let block = s.f_frsize as u64;
    Some((s.f_bavail as u64 * block, s.f_blocks as u64 * block))
}

#[derive(Clone, Default)]
pub struct Header {
    pub version: Option<String>,
    pub backups_on: bool,
    pub backed_up: Option<u64>,
    pub problems: usize,
}

pub fn header() -> Header {
    std::thread::scope(|s| {
        let version = s.spawn(|| crate::page_times::took("header: nami --version", version));
        let backups = crate::page_times::took("header: nami backup status", crate::nami::my_backups).unwrap_or(Value::Null);
        let on = backups["on"].as_bool().unwrap_or(true);
        Header {
            version: version.join().ok().flatten(),
            backups_on: on,
            backed_up: backups["state"]["done"].as_u64(),
            problems: super::computer::kept_problems(),
        }
    })
}

fn version() -> Option<String> {
    let out = std::process::Command::new(crate::nami::program()).arg("--version").output().ok()?;
    let said = String::from_utf8_lossy(&out.stdout);
    said.split_whitespace().nth(1).map(str::to_string)
}

static SPACE: crate::early::Early<Option<(u64, u64)>> = crate::early::Early::new();
static GLANCE: crate::early::Early<preferences::Glance> = crate::early::Early::new();
static PICTURE: crate::early::Early<Option<(String, std::sync::Arc<gpui::RenderImage>)>> = crate::early::Early::new();
static HEADER: crate::early::Early<Header> = crate::early::Early::new();

pub fn early() {
    SPACE.start(|| crate::page_times::took("space (df)", space));
    HEADER.start(header);
    if super::setup::windows_switch().is_some() {
        GLANCE.start(|| crate::page_times::took("glance", preferences::glance));
        PICTURE.start(|| preferences::overview_picture(preferences::overview_wallpaper()));
    }
}

type Picture = Option<(String, std::sync::Arc<gpui::RenderImage>)>;

/// Uses what was started with the program if ready, else fills it in later.
pub fn look_first(g: &mut Shell, cx: &mut Context<Shell>) {
    match SPACE.ready() {
        Some(space) => g.os.space = space,
        None => Shell::later(cx, || SPACE.take_or(|| crate::page_times::took("space (df)", space)), |this, space, _| {
            if let Some(space) = space {
                this.os.space = space;
            }
        }),
    }
    match HEADER.ready() {
        Some(header) => g.os.header = Some(header),
        None => Shell::later(cx, || HEADER.take_or(header), |this, header, _| {
            if let Some(header) = header {
                this.os.header = Some(header);
            }
        }),
    }
    if super::setup::windows_switch().is_none() {
        return;
    }
    let glance: Option<Box<dyn FnOnce() -> Option<preferences::Glance> + Send>> = match GLANCE.ready() {
        Some(now) => {
            g.os.settings.glance = Some(now);
            None
        }
        None => Some(Box::new(|| GLANCE.take_or(|| crate::page_times::took("glance", preferences::glance)))),
    };
    let picture: Option<Box<dyn FnOnce(String) -> Picture + Send>> = match PICTURE.ready() {
        Some(made) => {
            g.os.settings.overview_picture = made;
            None
        }
        None => Some(Box::new(|of| PICTURE.take_or(|| preferences::overview_picture(of)).flatten())),
    };
    look_with(cx, glance, picture);
}

/// Old values stay until each new one is ready.
pub fn look(cx: &mut Context<Shell>) {
    if super::setup::windows_switch().is_some() {
        look_with(cx, Some(Box::new(|| Some(crate::page_times::took("glance", preferences::glance)))), Some(Box::new(preferences::overview_picture)));
    }
}

/// On opening General, since a backup may have run.
pub fn look_header(cx: &mut Context<Shell>) {
    Shell::later(cx, header, |this, header, _| this.os.header = Some(header));
}

fn look_with(cx: &mut Context<Shell>, glance: Option<Box<dyn FnOnce() -> Option<preferences::Glance> + Send>>, picture: Option<Box<dyn FnOnce(String) -> Picture + Send>>) {
    if let Some(glance) = glance {
        cx.spawn(async move |this, cx| {
            let Some(glance) = crate::bounded::apart(glance).await.flatten() else { return };
            let _ = this.update(cx, |this, cx| {
                this.os.settings.glance = Some(glance);
                cx.notify();
            });
        })
        .detach();
    }
    let Some(picture) = picture else { return };
    cx.spawn(async move |this, cx| {
        let of = crate::bounded::apart(preferences::overview_wallpaper).await.unwrap_or_default();
        if this.update(cx, |this, _| this.os.settings.overview_picture.as_ref().is_some_and(|(p, _)| *p == of)).unwrap_or(true) {
            return;
        }
        let made = crate::bounded::apart(move || picture(of)).await.flatten();
        let _ = this.update(cx, |this, cx| {
            if made.is_some() {
                this.os.settings.overview_picture = made;
                cx.notify();
            }
        });
    })
    .detach();
}

pub fn gb(b: u64) -> String {
    let g = b as f64 / 1e9;
    if g < 10. { format!("{g:.1} GB") } else { format!("{g:.0} GB") }
}

pub fn backed_up(h: &Header, twelve: bool, now: i64) -> String {
    let Some(at) = h.backed_up else {
        return if h.backups_on { "Not backed up yet".into() } else { "Backups are off".into() };
    };
    let (then, today) = (crate::clock::local(at as i64), crate::clock::local(now));
    let day = |t: &libc::tm| (t.tm_year, t.tm_yday);
    let time = if twelve {
        let h12 = if then.tm_hour % 12 == 0 { 12 } else { then.tm_hour % 12 };
        format!("{h12}:{:02} {}", then.tm_min, if then.tm_hour < 12 { "AM" } else { "PM" })
    } else {
        format!("{:02}:{:02}", then.tm_hour, then.tm_min)
    };
    let yesterday = crate::clock::local(now - 86_400);
    if day(&then) == day(&today) {
        format!("Backed up today, {time}")
    } else if day(&then) == day(&yesterday) {
        format!("Backed up yesterday, {time}")
    } else {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("Backed up {} {}", MONTHS[then.tm_mon.clamp(0, 11) as usize], then.tm_mday)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_backup_in_words() {
        let now = 1_764_590_400; // 2025-12-01 12:00 UTC
        let said = |at: Option<u64>, on: bool| backed_up(&Header { backed_up: at, backups_on: on, ..Default::default() }, false, now);
        assert_eq!(said(None, true), "Not backed up yet");
        assert_eq!(said(None, false), "Backups are off");
        // Depends on the test machine's time zone.
        let just = said(Some(now as u64 - 60), true);
        assert!(just.starts_with("Backed up today, ") || just.starts_with("Backed up yesterday, "), "{just}");
        assert!(said(Some(now as u64 - 40 * 86_400), true).starts_with("Backed up Oct "));
    }
}
