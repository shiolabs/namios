//! Backups: the user's own (`nami backup`, `namios: backups:` in user.nami), then for
//! admins the whole computer's (the backup package's nami-backup).

use crate::look::Type as _;
use crate::look::Stop;
use crate::tip::Tip;
use gpui::prelude::*;
use crate::look::Press;
use gpui::{Context, Div, ElementId, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;

use gpui::Entity;

use crate::input::TextInput;
use crate::nami::{self, BackupDay, Backups as Status, UsbDisk};
use crate::icons::glyph;
use crate::ui::{button, choice, color, pill};
use crate::Shell;

#[derive(Default)]
pub struct Backups {
    pub status: Option<Result<Status, String>>,
    pub disks: Vec<UsbDisk>,
    /// `None` until picked; input fields are created when the page first shows.
    pub place: Option<Place>,
    pub fields: Option<Fields>,
    pub when: Option<&'static str>,
    /// The day being restored; `what` is which part of it.
    pub opened: Option<String>,
    pub what: What,
    pub busy: Option<&'static str>,
    /// A message, or a plain-words error plus nami's output.
    pub said: Option<Result<String, (&'static str, String)>>,
    /// `nami backup status --json`.
    pub mine: Option<Result<serde_json::Value, String>>,
    pub mine_busy: bool,
    pub mine_said: Option<Result<String, String>>,
    pub leave_field: Option<Entity<TextInput>>,
    /// The drive backups' recovery key, shown.
    pub show_key: bool,
}

/// In the order offered.
#[derive(Clone, PartialEq)]
pub enum Place {
    Disk(String),
    /// Another drive, or a mounted network share.
    Folder,
    Computer,
    /// A raw restic repository address.
    Other,
}

pub struct Fields {
    folder: Entity<TextInput>,
    host: Entity<TextInput>,
    user: Entity<TextInput>,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub enum What {
    #[default]
    Mine,
    Everything,
    Folder,
}

pub fn look(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let (status, disks, mine) = cx.background_executor().spawn(async move { (nami::backups(), nami::usb_disks(), nami::my_backups()) }).await;
        let _ = this.update(cx, |g, cx| {
            g.os.backups.mine = Some(mine);
            if g.os.backups.place.is_none() {
                g.os.backups.place = disks.first().map(|d| Place::Disk(d.label.clone()));
            }
            g.os.backups.status = Some(status);
            g.os.backups.disks = disks;
            cx.notify();
        });
    })
    .detach();
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn ago(secs: u64) -> String {
    let d = now().saturating_sub(secs);
    match d {
        0..60 => "just now".into(),
        60..3600 => format!("{} minute{} ago", d / 60, if d / 60 == 1 { "" } else { "s" }),
        3600..86400 => format!("{} hour{} ago", d / 3600, if d / 3600 == 1 { "" } else { "s" }),
        86400..172800 => "yesterday".into(),
        _ => format!("{} days ago", d / 86400),
    }
}

/// `Oct 26, 11:31` from `2026-10-26T11:31:39.15+01:00`.
fn when(t: &str) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = t.get(5..7).and_then(|m| m.parse::<usize>().ok()).and_then(|m| MONTHS.get(m.wrapping_sub(1))).copied().unwrap_or("");
    let day = t.get(8..10).map(|d| d.trim_start_matches('0')).unwrap_or("");
    format!("{month} {day}, {}", t.get(11..16).unwrap_or(""))
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        1_000_000_000..1_000_000_000_000 => format!("{:.1} GB", bytes as f64 / 1e9),
        _ => format!("{:.1} TB", bytes as f64 / 1e12).replace(".0 ", " "),
    }
}

fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn place(to: &str) -> String {
    match to.split_once(':') {
        Some(("disk", label)) => format!("the USB disk “{label}”"),
        Some(("sftp", rest)) => format!("{} (over SSH)", rest.split(':').next().unwrap_or(rest)),
        Some((kind, _)) if !to.starts_with('/') => format!("{to} ({kind})"),
        _ => to.to_string(),
    }
}

fn heading_small(title: &str, line: &str) -> Div {
    div().flex().flex_col().gap(px(3.)).child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(title.to_string())).child(muted(line))
}

// ---------- the user's own backups ----------

fn back_up_mine_now(g: &mut Shell, cx: &mut Context<Shell>) {
    if g.os.backups.mine_busy {
        return;
    }
    g.os.backups.mine_busy = true;
    g.os.backups.mine_said = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let r = cx.background_executor().spawn(async move { nami::my_backup_now() }).await;
        let _ = this.update(cx, |g, cx| {
            g.os.backups.mine_busy = false;
            g.os.backups.mine_said = Some(r);
            look(cx);
        });
    })
    .detach();
}

fn set_mine(g: &mut Shell, key: &str, value: serde_json::Value, cx: &mut Context<Shell>) {
    g.edit(false, serde_json::json!({ "set": { "path": ["namios", "backups", key], "value": value } }), cx);
    look(cx);
}

fn choose_copy_folder(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let picked = cx.background_executor().spawn(async {
            std::process::Command::new("zenity").args(["--file-selection", "--directory", "--title=Choose a folder for a copy of your backups"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
        }).await;
        if picked.is_empty() {
            return;
        }
        let _ = this.update(cx, |g, cx| set_mine(g, "to", serde_json::json!(picked), cx));
    })
    .detach();
}

fn browse() {
    let _ = std::process::Command::new(std::env::current_exe().unwrap_or_else(|_| "nami-gui".into())).arg("--go-back").spawn();
}

fn strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn mine(g: &mut Shell, page: Div, cx: &mut Context<Shell>) -> Div {
    use super::preferences::{card as rows_card, row, said_switch, switch};
    let status = match g.os.backups.mine.clone() {
        None => return page.child(super::looking("backups-mine-looking")),
        Some(Err(e)) => return page.child(super::failed("backups-mine-again", "Couldn't get the status of your backups.", e.clone(), |g, cx| {
            g.os.backups.mine = None;
            look(cx);
        }, cx)),
        Some(Ok(v)) => v,
    };
    let own = &g.user["namios"]["backups"];
    // Unset is on only if the first backup fits easily.
    let on = own["on"].as_bool().or(status["on"].as_bool()).unwrap_or(true);
    let to = own["to"].as_str().map(str::to_string).filter(|t| !t.is_empty() && t != "this computer");
    let state = &status["state"];
    let busy = g.os.backups.mine_busy || status["running"].as_bool() == Some(true);
    let done = state["done"].as_u64();
    let last = match done {
        Some(d) => format!("Last backup: {}", ago(d)),
        None if !on => "Backups are off".to_string(),
        None => "No backups yet".to_string(),
    };
    let too_big = own["on"].is_null() && state["problem"].as_str() == Some("too-big");
    let problem = state["problem"].as_str().filter(|p| *p != "off" && on);
    let hint = match problem {
        Some(_) => state["said"].as_str().unwrap_or_default().to_string(),
        None if status["ready"].as_bool() == Some(false) => "The first backup starts within the hour.".into(),
        None if too_big => "Off. There isn't enough space on this disk.".into(),
        None if !on => "New changes aren't backed up. Existing backups are kept.".into(),
        None => "Hourly backups for the past day, daily backups for the past month and weekly backups after that.".into(),
    };
    let switch_el = said_switch(switch("bk-mine-on".into(), on), "Back up my files", on).stop(cx).on_click(cx.listener(move |g, _, _, cx| set_mine(g, "on", serde_json::json!(!on), cx)));
    let now_button = button("bk-mine-now", if busy { "Backing Up…" } else { "Back Up Now" }, false, !busy).when(!busy, |b| b.stop(cx).on_click(cx.listener(|g, _, _, cx| back_up_mine_now(g, cx))));
    let used = match (state["bytes"].as_u64(), state["count"].as_u64()) {
        (Some(b), n) => format!("{} on this computer{}", size(b), n.map(|n| format!(", {} backup{}", count(n), if n == 1 { "" } else { "s" })).unwrap_or_default()),
        _ => "none yet".into(),
    };
    let free = status["free_bytes"].as_u64().map(|f| format!("{} free on the disk", size(f))).unwrap_or_default();
    let browse_button = button("bk-mine-browse", "Browse Backups…", false, done.is_some()).when(done.is_some(), |b| b.stop(cx).on_click(|_, _, _| browse()));
    let mut page = page;
    let notice = |title: String, line: String, then: Option<Div>| {
        div().flex().items_start().gap(px(12.)).p(px(14.)).rounded(crate::look::round(crate::look::shape::CARD)).bg(color::push())
            .child(div().mt(px(1.)).child(glyph("disk", 18., color::muted())))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(line))
                .children(then.map(|t| t.mt(px(10.)))))
    };
    if too_big {
        let said = state["said"].as_str().unwrap_or("Off. Your files need more space than this disk has.").to_string();
        page = page.child(
            notice(said, "Back up to a drive instead, or turn backups on anyway. Backups pause before the disk gets too full.".into(), Some(div().flex().gap(px(8.))
                .child(button("bk-mine-drive", "Choose Drive…", false, true).stop(cx).on_click(cx.listener(|_, _, _, cx| choose_copy_folder(cx))))
                .child(button("bk-mine-turn-on", "Turn On", true, true).stop(cx).on_click(cx.listener(|g, _, _, cx| set_mine(g, "on", serde_json::json!(true), cx)))))),
        );
    } else if matches!(problem, Some("disk-full" | "no-room")) {
        let said = state["said"].as_str().unwrap_or_default().to_string();
        page = page.child(notice("Backups are paused because the disk is almost full".into(), format!("{said} Free up space in General › Storage. Backups resume automatically."), None));
    }
    page = page.child(rows_card("", vec![
        row("Back up my files", "Your home folder, except the items listed below.", switch_el.into_any_element(), false),
        row(&last, &hint, now_button.into_any_element(), false),
        row(&format!("Space used: {used}"), &free, browse_button.into_any_element(), true),
    ]));
    if let Some(Err(e)) = &g.os.backups.mine_said {
        page = page.child(super::trouble("bk-mine-said", "Couldn't complete the backup.", e.clone(), cx));
    }
    // Always this disk, optionally another drive or folder too.
    let other = &state["other"];
    let other_hint = match (&to, other["done"].as_u64()) {
        (None, _) => "Also back up to a drive whenever it's connected, in case this disk fails.".to_string(),
        (Some(_), _) if other["problem"].is_string() && other["problem"].as_str() != Some("away") => other["said"].as_str().unwrap_or_default().to_string(),
        (Some(_), Some(d)) => format!("Last copied {}", ago(d)),
        (Some(_), None) => other["said"].as_str().map(str::to_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "The first copy is made during the next backup.".into()),
    };
    let mut places = div().flex().flex_wrap().gap(px(6.)).justify_end();
    for (i, d) in g.os.backups.disks.iter().enumerate() {
        let key = format!("disk:{}", d.label);
        let picked = to.as_deref() == Some(key.as_str());
        places = places.child(pill(ElementId::NamedInteger("bk-mine-disk".into(), i as u64), format!("“{}”", d.label), picked).stop(cx).on_click(cx.listener(move |g, _, _, cx| set_mine(g, "to", serde_json::json!(key), cx))));
    }
    if let Some(t) = to.as_ref().filter(|t| !g.os.backups.disks.iter().any(|d| format!("disk:{}", d.label) == **t)) {
        places = places.child(pill("bk-mine-to".into(), t.strip_prefix("disk:").map(|l| format!("“{l}”")).unwrap_or_else(|| t.clone()), true));
    }
    places = places
        .child(pill("bk-mine-folder".into(), "Folder…", false).stop(cx).on_click(cx.listener(|_, _, _, cx| choose_copy_folder(cx))))
        .when(to.is_some(), |p| p.child(pill("bk-mine-none".into(), "None", false).stop(cx).on_click(cx.listener(|g, _, _, cx| set_mine(g, "to", serde_json::json!("this computer"), cx)))));
    // The drive's key stays on this computer; this opens its backups on another one.
    let key = to.as_ref().and(status["recovery_key"].as_str()).map(str::to_string);
    let mut destination = vec![
        row("This computer", "Stored on this disk, private to you. Fast to restore, but lost if the disk fails.", glyph("check", 16., color::accent()).into_any_element(), false),
        row("Also back up to", &other_hint, places.into_any_element(), key.is_none()),
    ];
    if let Some(key) = key {
        let shown = if g.os.backups.show_key {
            let copied = key.clone();
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().font_family("Geist Mono").text_size(px(text::META)).child(key))
                .child(button("bk-mine-key-copy", "Copy", false, true).on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()))))
                .into_any_element()
        } else {
            pill("bk-mine-key".into(), "Show", false).on_click(cx.listener(|g, _, _, cx| {
                g.os.backups.show_key = true;
                cx.notify();
            })).into_any_element()
        };
        destination.push(row("Recovery key", "Opens your drive backups on another computer. Keep it somewhere safe.", shown, true));
    }
    page = page.child(rows_card("Destination", destination));
    if g.os.backups.leave_field.is_none() {
        g.os.backups.leave_field = Some(cx.new(|cx| TextInput::new(cx, "~/Videos, or *.iso", "", false)));
    }
    let list = strings(&status["leave_out"]);
    let usual = status["default_leave_out"].as_bool() == Some(true);
    let mut rows: Vec<Div> = Vec::new();
    let chips = list.iter().enumerate().map(|(i, item)| {
        let rest: Vec<String> = list.iter().filter(|x| *x != item).cloned().collect();
        div()
            .id(ElementId::NamedInteger("bk-mine-keep".into(), i as u64))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(6.))
            .h(px(28.))
            .rounded_full()
            .bg(color::push())
            .border_1()
            .border_color(color::hairline())
            .text_size(px(text::META))
            .child(item.clone())
            .child(div().id(ElementId::NamedInteger("bk-mine-keep-x".into(), i as u64)).size(px(18.)).rounded_full().flex().items_center().justify_center().cursor_pointer().press_row().hover(|s| s.bg(rgb(color::line()))).tip("Back Up").child(glyph("close", 12., color::muted())).stop(cx).on_click(cx.listener(move |g, _, _, cx| set_mine(g, "leave-out", serde_json::json!(rest), cx))))
    });
    let what: Vec<&str> = {
        let mut w: Vec<&str> = Vec::new();
        for a in list.iter().map(|i| about_left_out(i)).filter(|a| !a.is_empty()) {
            if !w.contains(&a) {
                w.push(a);
            }
        }
        w
    };
    rows.push(
        div().flex().flex_col().gap(px(10.)).px(px(14.)).py(px(12.)).border_b_1().border_color(color::hairline())
            .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(if list.is_empty() { "Nothing is excluded. Your entire home folder is backed up.".to_string() } else if what.is_empty() { "These items aren't backed up, nor folders marked as caches. Click × to include an item again.".to_string() } else { {
                let all = what.join(", ");
                format!("{}{}, and folders marked as caches, such as Rust's target/. Click × to include an item again.", all[..1].to_uppercase(), &all[1..])
            } }))
            .child(div().flex().flex_wrap().gap(px(6.)).children(chips)),
    );
    let field = g.os.backups.leave_field.clone();
    let add_list = list.clone();
    let add = pill("bk-mine-add".into(), "Add", false).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
        let Some(f) = &field else { return };
        let text = f.read(cx).content.trim().to_string();
        if text.is_empty() || add_list.contains(&text) {
            return;
        }
        let mut next = add_list.clone();
        next.push(text);
        f.update(cx, |t, cx| t.set(cx, ""));
        set_mine(g, "leave-out", serde_json::json!(next), cx);
    }));
    rows.push(row("Exclude more", "A folder, such as ~/Videos, or a name that matches anywhere, such as *.iso.", div().flex().items_center().gap(px(8.)).children(g.os.backups.leave_field.clone().map(|f| div().w(px(200.)).child(f))).child(add).into_any_element(), usual));
    if !usual {
        rows.push(row("Default exclusions", "Caches, the Trash, downloaded packages and virtual machine disks.", pill("bk-mine-usual".into(), "Restore Defaults", false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
            g.edit(false, serde_json::json!({ "unset": { "path": ["namios", "backups", "leave-out"] } }), cx);
            look(cx);
        })).into_any_element(), true));
    }
    page.child(rows_card("Excluded", rows))
}

fn about_left_out(item: &str) -> &'static str {
    match item {
        "~/.cache" | "~/.var/app/*/cache" => "app caches",
        "~/.local/share/Trash" => "the Trash",
        "~/.local/state/nami" | "~/.local/state/nix" | "~/.nix-profile" | "~/.nix-defexpr" => "files rebuilt from your user.nami",
        "~/.local/share/containers" => "Podman images",
        "node_modules" | "~/.cargo/registry" | "~/.cargo/git" | "~/.rustup/toolchains" | "~/.npm" => "downloaded packages",
        "~/.local/share/Steam/steamapps" => "Steam games",
        "*.qcow2" | "*.vdi" | "*.vmdk" | "*.vhdx" | "~/VirtualBox VMs" | "~/.local/share/gnome-boxes/images" | "~/.local/share/libvirt/images" => "virtual machine disks",
        _ => "",
    }
}

fn card() -> Div {
    crate::look::group().flex().flex_col().gap(px(12.)).p(px(18.))
}

fn section(text: &str) -> Div {
    crate::look::group_heading(text).mt(px(6.))
}

fn muted(text: impl Into<String>) -> Div {
    div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(text.into())
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let page = div().flex().flex_col().gap(px(16.)).child(crate::ui::intro("Your files are backed up every hour, so you can restore earlier versions."));
    let page = mine(g, page, cx);
    // Greyed until Settings is unlocked.
    let may = g.may_change();
    let page = page.child(div().mt(px(14.)).child(heading_small("Entire Computer", "Everyone's files and service data, encrypted, on a USB disk or another computer. Use it if this computer is lost. Your nami files restore everything else."))).children(super::lock_row(g, "backups-unlock", cx));
    let whole = div().flex().flex_col().gap(px(16.));
    page.child(super::locked(!may, entire(g, whole, cx)))
}

fn entire(g: &mut Shell, page: Div, cx: &mut Context<Shell>) -> Div {
    match g.os.backups.status.clone() {
        None => page.child(super::looking("backups-all-looking")),
        Some(Err(why)) => page.child(super::failed("backups-all-again", "Couldn't get the status of the computer's backups.", why.clone(), |g, cx| {
            g.os.backups.status = None;
            look(cx);
        }, cx)),
        Some(Ok(s)) if s.to.is_none() && waiting(g) => page.child(card().child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Backups Are Set Up")).child(muted("The first backup starts within the hour, or click Back Up Now to start it now."))),
        Some(Ok(s)) if s.to.is_none() => set_up(g, page, cx),
        Some(Ok(s)) => overview(g, page, &s, cx),
    }
}

/// Used as its folder name on another computer.
fn computer_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|n| n.trim().to_string()).ok().filter(|n| !n.is_empty()).unwrap_or_else(|| "this-computer".into())
}

/// `sftp:[user@]host:nami-backup/<name>`; empty without a host. No user means root's SSH default.
fn computer_address(host: &str, user: &str, name: &str) -> String {
    let host = host.trim().trim_start_matches("sftp:").trim_start_matches("ssh://");
    if host.is_empty() {
        return String::new();
    }
    let user = user.trim();
    format!("sftp:{}{host}:nami-backup/{name}", if user.is_empty() || host.contains('@') { String::new() } else { format!("{user}@") })
}

fn choose_folder(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let picked = cx.background_executor().spawn(async {
            std::process::Command::new("zenity").args(["--file-selection", "--directory", "--title=Choose where the backups go"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
        }).await;
        if picked.is_empty() {
            return;
        }
        let _ = this.update(cx, |g, cx| {
            if let Some(f) = &g.os.backups.fields {
                f.folder.update(cx, |t, cx| t.set(cx, &picked));
            }
            g.os.backups.place = Some(Place::Folder);
            cx.notify();
        });
    })
    .detach();
}

fn set_up(g: &mut Shell, page: Div, cx: &mut Context<Shell>) -> Div {
    if g.os.backups.fields.is_none() {
        g.os.backups.fields = Some(Fields {
            folder: cx.new(|cx| TextInput::new(cx, "/mnt/backups", "", false)),
            host: cx.new(|cx| TextInput::new(cx, "Computer name, e.g. nas.local", "", false)),
            user: cx.new(|cx| TextInput::new(cx, "Username", "", false)),
        });
    }
    let b = &g.os.backups;
    let Some(fields) = &b.fields else { return page };
    let pick = |place: Place| cx.listener(move |g: &mut Shell, _: &gpui::ClickEvent, _, cx| {
        g.os.backups.place = Some(place.clone());
        g.problem = None;
        cx.notify();
    });
    let mut places = div().flex().flex_col().gap(px(8.));
    for (i, d) in b.disks.iter().enumerate() {
        let picked = b.place == Some(Place::Disk(d.label.clone()));
        places = places.child(choice(ElementId::NamedInteger("bk-disk".into(), i as u64), format!("USB disk “{}”", d.label), format!("{} · Backs up whenever it's connected", size(d.bytes)), picked).stop(cx).on_click(pick(Place::Disk(d.label.clone()))));
    }
    if b.disks.is_empty() {
        places = places.child(muted("A USB disk is the simplest option. Connect one and it appears here."));
    }
    let folder = b.place == Some(Place::Folder);
    places = places.child(
        choice("bk-folder-place", "Folder", "On another drive in this computer, or a connected network drive", folder)
            .stop(cx).on_click(pick(Place::Folder))
            .when(folder, |c| {
                c.child(div().flex().gap(px(8.)).child(div().w(px(240.)).child(fields.folder.clone())).child(pill("bk-choose".into(), "Choose…", false).stop(cx).on_click(cx.listener(|_, _, _, cx| choose_folder(cx)))))
            }),
    );
    let system = b.place == Some(Place::Computer);
    let name = computer_name();
    places = places.child(
        choice("bk-computer", "Another computer", format!("A server or another computer on your network, in the folder nami-backup/{name}"), system)
            .stop(cx).on_click(pick(Place::Computer))
            .when(system, |c| {
                c.child(div().flex().flex_wrap().gap(px(8.)).child(div().w(px(220.)).child(fields.host.clone())).child(div().w(px(170.)).child(fields.user.clone())))
                    .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("The other computer must trust this one first. Run this once in a terminal, with your username and the computer's name: sudo ssh-copy-id you@nas.local"))
            }),
    );
    let other = b.place == Some(Place::Other);
    places = places.child(
        choice("bk-other", "Other place", "A cloud bucket or server, using a restic address such as s3:, b2:, rest: or sftp:", other)
            .stop(cx).on_click(pick(Place::Other))
            .when(other, |c| c.child(div().w(px(300.)).child(g.os.backup_to.clone()))),
    );
    let when = b.when.unwrap_or("daily");
    let often = div().flex().child(crate::look::segments().children([("hourly", "Hourly"), ("daily", "Daily"), ("weekly", "Weekly")].into_iter().map(|(key, name)| {
        crate::look::segment(ElementId::Name(format!("bk-{key}").into()), name, when == key).role(gpui::Role::RadioButton).aria_label(format!("Frequency: {name}")).aria_toggled(if when == key { gpui::Toggled::True } else { gpui::Toggled::False }).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
            g.os.backups.when = Some(key);
            cx.notify();
        }))
    })));
    page.child(section("Destination"))
        .child(places)
        .child(section("Frequency"))
        .child(often)
        .child(section("Backup Password"))
        .child(muted("Backups can't be read without this password, not even by you. It's stored encrypted in system.nami, so a rebuilt computer can restore them."))
        .child(div().flex().flex_wrap().gap(px(8.)).child(div().w(px(220.)).child(g.os.backup_pw.clone())).child(div().w(px(220.)).child(g.os.backup_pw2.clone())))
        .child(div().flex().mt(px(4.)).child(button("bk-setup", "Set Up Backups", true, true).stop(cx).on_click(cx.listener(|g, _, _, cx| set_up_now(g, cx)))))
}

/// Writes everything to system.nami; applying starts the backups.
fn set_up_now(g: &mut Shell, cx: &mut Context<Shell>) {
    let pw = g.os.backup_pw.read(cx).content.clone();
    let field = |pick: fn(&Fields) -> &Entity<TextInput>, cx: &Context<Shell>| g.os.backups.fields.as_ref().map(|f| pick(f).read(cx).content.trim().to_string()).unwrap_or_default();
    let to = match &g.os.backups.place {
        Some(Place::Disk(label)) => format!("disk:{label}"),
        Some(Place::Folder) => field(|f| &f.folder, cx),
        Some(Place::Computer) => {
            let (host, user) = (field(|f| &f.host, cx), field(|f| &f.user, cx));
            computer_address(&host, &user, &computer_name())
        }
        Some(Place::Other) => g.os.backup_to.read(cx).content.trim().to_string(),
        None => String::new(),
    };
    g.problem = if to.is_empty() {
        Some(match g.os.backups.place {
            Some(Place::Folder) => "Choose a folder for the backups.".into(),
            Some(Place::Computer) => "Enter the other computer's name.".into(),
            Some(Place::Other) => "Enter the address.".into(),
            _ => "Choose a destination: a USB disk, a folder or another computer.".into(),
        })
    } else if matches!(g.os.backups.place, Some(Place::Folder)) && !to.starts_with('/') {
        Some("Enter a full path that starts with /.".into())
    } else if pw.chars().count() < 8 {
        Some("The backup password must have at least 8 characters.".into())
    } else if pw != g.os.backup_pw2.read(cx).content {
        Some("The passwords don't match.".into())
    } else {
        None
    };
    if g.problem.is_some() {
        cx.notify();
        return;
    }
    let Some(file) = g.file(true) else { return };
    if !crate::pages::packages(&g.system).iter().any(|e| crate::pages::entry_name(e) == "backup") {
        crate::pages::apps::add_example(g, "backup", cx);
    }
    let when = g.os.backups.when.unwrap_or("daily");
    let uuid = match &g.os.backups.place {
        Some(Place::Disk(label)) => g.os.backups.disks.iter().find(|d| d.label == *label).and_then(|d| d.uuid.clone()),
        _ => None,
    };
    g.edit_saying(true, serde_json::json!({ "set": { "path": ["files", "/etc/nami-backup.conf"], "value": backup_conf(&to, when, uuid.as_deref()) } }), "Changing this computer's backup settings.", cx);
    g.edit_saying(true, serde_json::json!({ "set": { "path": ["files", "/run/nami/secrets/backup-password"], "value": { "!secret": pw } } }), "Changing this computer's backup settings.", cx);
    if let Err(e) = nami::seal(&file) {
        g.problem = Some(crate::Problem::of("Couldn't encrypt the password.", e));
    }
    g.os.backup_pw.update(cx, |t, cx| t.set(cx, ""));
    g.os.backup_pw2.update(cx, |t, cx| t.set(cx, ""));
    cx.notify();
}

/// /etc/nami-backup.conf; a USB disk is pinned by UUID so a same-label disk is never used.
fn backup_conf(to: &str, when: &str, disk_uuid: Option<&str>) -> serde_json::Value {
    let mut conf = serde_json::json!({ "to": to, "when": when });
    if let Some(u) = disk_uuid.filter(|_| to.starts_with("disk:")) {
        conf["disk-uuid"] = serde_json::json!(u);
    }
    conf
}

#[cfg(test)]
#[test]
fn a_usb_disk_is_written_with_its_uuid() {
    assert_eq!(backup_conf("disk:Backups", "daily", Some("1c0e-7a52")), serde_json::json!({ "to": "disk:Backups", "when": "daily", "disk-uuid": "1c0e-7a52" }));
    assert_eq!(backup_conf("disk:Backups", "daily", None), serde_json::json!({ "to": "disk:Backups", "when": "daily" }));
    assert_eq!(backup_conf("/srv/backups", "hourly", Some("1c0e-7a52")), serde_json::json!({ "to": "/srv/backups", "when": "hourly" }));
}

/// Set up in system.nami but not applied yet.
fn waiting(g: &Shell) -> bool {
    g.system.get("files").and_then(|f| f.get("/etc/nami-backup.conf")).is_some()
}

fn overview(g: &mut Shell, mut page: Div, s: &Status, cx: &mut Context<Shell>) -> Div {
    let to = s.to.clone().unwrap_or_default();
    let late = s.done.or(s.since).is_some_and(|t| now().saturating_sub(t) >= 7 * 86400);
    let failing = s.tried.is_some() && s.tried != s.done;
    let (dot, title) = match s.done {
        Some(t) if late => (0xd97706, format!("No backup in {} days", now().saturating_sub(t) / 86400)),
        Some(t) => (color::good(), format!("Backed up {}", ago(t))),
        None => (0xd97706, "No backups yet".to_string()),
    };
    let often = match s.when.as_str() {
        "hourly" => "Every hour",
        "weekly" => "Every week",
        _ => "Every day",
    };
    let busy = g.os.backups.busy;
    let status = card()
        .child(
            div().flex().items_center().gap(px(12.))
                .child(div().size(px(10.)).rounded_full().bg(rgb(dot)))
                .child(div().flex_1().flex().flex_col().gap(px(3.))
                    .child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(muted(format!("{often} to {}", place(&to)))))
                .child(button("bk-now", if busy == Some("backup") { "Backing Up…" } else { "Back Up Now" }, false, busy.is_none()).when(busy.is_none(), |b| {
                    b.stop(cx).on_click(cx.listener(|g, _, _, cx| {
                        g.os.backups.busy = Some("backup");
                        g.os.backups.said = None;
                        cx.notify();
                        cx.spawn(async move |this, cx| {
                            let r = cx.background_executor().spawn(async move { nami::back_up_now() }).await;
                            let _ = this.update(cx, |g, cx| {
                                g.os.backups.busy = None;
                                g.os.backups.said = Some(r.map(|_| "Backup complete.".to_string()).map_err(|e| ("Couldn't complete the backup.", e)));
                                look(cx);
                            });
                        })
                        .detach();
                    }))
                })),
        )
        .when(failing && !s.said.is_empty(), |c| {
            c.child(super::trouble("bk-last", "The last backup failed.", s.said.clone(), cx).pt(px(4.)))
        });
    page = page.child(status);
    if let Some(said) = &g.os.backups.said {
        page = page.child(match said {
            Ok(t) => div().text_size(px(text::CALLOUT)).text_color(rgb(color::good())).child(t.clone()),
            Err((plain, e)) => super::trouble("bk-said", *plain, e.clone(), cx),
        });
    }

    // A reinstalled computer: offer its files from before.
    if let Some(b) = &s.before {
        let id = b.id.clone();
        page = page.child(
            div().flex().items_center().gap(px(12.)).p(px(14.)).rounded(crate::look::round(crate::look::shape::CARD)).bg(color::push())
                .child(glyph("history", 18., color::muted()))
                .child(div().flex_1().flex().flex_col().gap(px(2.))
                    .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(format!("A backup of your files from {} is available", when(&b.time))))
                    .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Made before this computer was rebuilt.")))
                .child(button("bk-before", "Restore…", true, true).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                    g.os.backups.opened = Some(id.clone());
                    cx.notify();
                }))),
        );
    }

    page = page.child(section("Restore From"));
    if s.days.is_empty() {
        return page.child(muted("No backups yet. Days appear here after the first backup."));
    }
    let mut list = crate::look::group().flex().flex_col().overflow_hidden();
    for (i, d) in s.days.iter().take(20).enumerate() {
        let open = g.os.backups.opened.as_deref() == Some(&d.id);
        let id = d.id.clone();
        let facts = match (d.files, d.bytes) {
            (Some(f), Some(b)) => format!("{} files · {}", count(f), size(b)),
            _ => String::new(),
        };
        let row = div().id(ElementId::NamedInteger("bk-day".into(), i as u64)).flex().items_center().gap(px(12.)).px(px(crate::look::shape::MODULE_INSET)).py(px(10.))
            .when(i > 0, |r| r.border_t_1().border_color(color::hairline()))
            .when(open, |r| r.bg(color::push()))
            .child(div().w(px(130.)).text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(when(&d.time)))
            .child(div().flex_1().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(facts))
            .child(pill(ElementId::NamedInteger("bk-open".into(), i as u64), "Restore…", open).h(px(28.)).text_size(px(text::META)).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                g.os.backups.opened = if g.os.backups.opened.as_deref() == Some(&id) { None } else { Some(id.clone()) };
                cx.notify();
            })));
        list = list.child(row);
        if open {
            list = list.child(bring_back(g, d, cx));
        }
    }
    page.child(list)
}

fn bring_back(g: &mut Shell, d: &BackupDay, cx: &mut Context<Shell>) -> Div {
    let what = g.os.backups.what;
    let home = std::env::var("HOME").unwrap_or_else(|_| "your home".into());
    let pick = |id: &'static str, title: &'static str, about: String, w: What, cx: &mut Context<Shell>| {
        choice(id, title, about, what == w).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
            g.os.backups.what = w;
            cx.notify();
        }))
    };
    let id = d.id.clone();
    let busy = g.os.backups.busy;
    div().flex().flex_col().gap(px(8.)).px(px(16.)).pb(px(16.)).pt(px(4.)).bg(color::push())
        .child(pick("bk-mine", "My Files", format!("Your home folder ({home})"), What::Mine, cx))
        .child(pick("bk-all", "Everything", "Everyone's home folders and service data".into(), What::Everything, cx))
        .child(pick("bk-folder", "One Folder", "A folder or file, by its path".into(), What::Folder, cx).when(what == What::Folder, |c| c.child(div().w(px(300.)).child(g.os.backup_path.clone()))))
        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("Current files are replaced with the backed-up versions. Newer files are kept. Requires an administrator password."))
        .child(div().flex().child(button("bk-restore", if busy == Some("restore") { "Restoring…" } else { "Restore" }, true, busy.is_none()).when(busy.is_none(), |b| {
            b.stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                let paths = match g.os.backups.what {
                    What::Mine => vec![std::env::var("HOME").unwrap_or_default()],
                    What::Everything => Vec::new(),
                    What::Folder => vec![g.os.backup_path.read(cx).content.trim().to_string()],
                };
                if paths.iter().any(|p| p.is_empty()) {
                    return;
                }
                g.os.backups.busy = Some("restore");
                g.os.backups.said = None;
                cx.notify();
                let id = id.clone();
                cx.spawn(async move |this, cx| {
                    let r = cx.background_executor().spawn(async move { nami::restore(&id, &paths) }).await;
                    let _ = this.update(cx, |g, cx| {
                        g.os.backups.busy = None;
                        g.os.backups.opened = None;
                        g.os.backups.said = Some(r.map(|_| "Restored. Log out and back in so open apps see the restored files.".to_string()).map_err(|e| ("Couldn't restore the files.", e)));
                        cx.notify();
                    });
                })
                .detach();
            }))
        })))
}

#[cfg(test)]
mod tests {
    use super::computer_address;

    #[test]
    fn another_computer() {
        assert_eq!(computer_address("nas.local", "ada", "laptop"), "sftp:ada@nas.local:nami-backup/laptop");
        assert_eq!(computer_address(" nas.local ", "", "laptop"), "sftp:nas.local:nami-backup/laptop");
        assert_eq!(computer_address("anna@nas", "ada", "laptop"), "sftp:anna@nas:nami-backup/laptop");
        assert_eq!(computer_address("", "ada", "laptop"), "");
    }
}
