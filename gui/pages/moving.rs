//! Transfer Your Files: brings files from another computer's disk into your home with
//! `nami import <disk> --home ~ --only ...`.

use gpui::prelude::*;
use crate::look::Stop;
use crate::look::Press;
use gpui::{Context, Div, ElementId, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;

use crate::icons::glyph;
use crate::nami::{self, OldDisk, HomePlan};
use crate::ui::{button, color, pill};
use crate::Shell;

#[derive(Default)]
pub struct Moving {
    pub disks: Option<Vec<OldDisk>>,
    pub picked: Option<String>,
    pub person: Option<String>,
    pub plan: Option<Result<HomePlan, String>>,
    /// Empty at first, so everything is brought.
    pub skipped: Vec<String>,
    pub opening: Option<String>,
}

pub fn look(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let disks = cx.background_executor().spawn(async { nami::old_disks() }).await;
        let _ = this.update(cx, |g, cx| {
            g.os.moving.disks = Some(disks);
            cx.notify();
        });
    })
    .detach();
}

fn plan(g: &mut Shell, root: String, person: Option<String>, cx: &mut Context<Shell>) {
    g.os.moving.picked = Some(root.clone());
    g.os.moving.person = person.clone();
    g.os.moving.plan = None;
    g.os.moving.skipped.clear();
    cx.notify();
    cx.spawn(async move |this, cx| {
        let found = cx.background_executor().spawn(async move { nami::home_plan(&root, person.as_deref()) }).await;
        let _ = this.update(cx, |g, cx| {
            // Pick the person named like the current user.
            let me = std::env::var("USER").unwrap_or_default();
            let mine = found.as_ref().ok().filter(|p| p.person.is_none()).and_then(|p| p.people.iter().find(|n| n.eq_ignore_ascii_case(&me)).cloned());
            if let (Some(name), Some(root)) = (mine, g.os.moving.picked.clone()) {
                return plan(g, root, Some(name), cx);
            }
            if let Ok(p) = &found {
                g.os.moving.person = p.person.clone();
            }
            g.os.moving.plan = Some(found);
            cx.notify();
        });
    })
    .detach();
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

fn muted(text: impl Into<String>) -> Div {
    div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(text.into())
}

fn section(text: &str) -> Div {
    crate::look::group_heading(text).mt(px(6.))
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let mut page = div().flex().flex_col().gap(px(16.)).child(crate::ui::intro("Copy your documents, photos, music, mail, and browser bookmarks and passwords from your old computer's disk. The old disk isn't changed."));
    if let Some(root) = g.os.moving.picked.clone() {
        return chosen(g, page, root, cx);
    }
    let Some(disks) = g.os.moving.disks.clone() else { return page.child(muted("Searching for disks…")) };
    if disks.is_empty() {
        return page.child(
            crate::look::group().flex().flex_col().gap(px(8.)).p(px(18.))
                .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("No Disks Found"))
                .child(muted("Connect your old computer's disk with a USB adapter, or a USB disk with your copied files. Windows on this computer also appears here.")),
        )
        .child(div().flex().child(button("mv-again", "Search Again", false, true).stop(cx).on_click(cx.listener(|_, _, _, cx| look(cx)))));
    }
    page = page.child(section("Source"));
    for (i, d) in disks.iter().enumerate() {
        let opening = g.os.moving.opening.as_deref() == Some(&d.device);
        let d2 = d.clone();
        let action = match &d.root {
            Some(_) => button("mv-pick", "Select Files…", true, true),
            None => button("mv-open", if opening { "Opening…" } else { "Open" }, false, !opening),
        };
        let row = crate::look::group().id(ElementId::NamedInteger("mv-disk".into(), i as u64)).flex().items_center().gap(px(14.)).p(px(14.))
            .child(div().size(px(40.)).rounded(crate::look::round(crate::look::shape::CONTROL)).bg(color::push()).flex().items_center().justify_center().child(glyph(if d.kind.as_deref() == Some("copied") { "folder" } else { "disk" }, 20., color::muted())))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(d.title())))
                .child(muted(d.line())))
            .child(div().id(ElementId::NamedInteger("mv-act".into(), i as u64)).child(action).stop(cx).on_click(cx.listener(move |g, _, _, cx| match &d2.root {
                Some(root) => plan(g, root.clone(), None, cx),
                None => {
                    g.os.moving.opening = Some(d2.device.clone());
                    cx.notify();
                    let dev = d2.device.clone();
                    cx.spawn(async move |this, cx| {
                        let r = cx.background_executor().spawn(async move { nami::open_disk(&dev) }).await;
                        let _ = this.update(cx, |g, cx| {
                            g.os.moving.opening = None;
                            g.problem = r.err().map(crate::Problem::under("Couldn't open the disk."));
                            look(cx);
                        });
                    })
                    .detach();
                }
            })));
        page = page.child(row);
    }
    page.child(muted("Only disks with Windows, Ubuntu or Debian, or files copied for nami, appear here."))
}

fn chosen(g: &mut Shell, page: Div, root: String, cx: &mut Context<Shell>) -> Div {
    let back = div().flex().child(pill("mv-back".into(), "‹ Other Disks", false).h(px(28.)).text_size(px(text::META)).stop(cx).on_click(cx.listener(|g, _, _, cx| {
        g.os.moving.picked = None;
        g.os.moving.plan = None;
        cx.notify();
    })));
    let mut page = page.child(back);
    let plan_now = g.os.moving.plan.clone();
    let p = match plan_now {
        None => return page.child(muted("Reading the disk…")),
        Some(Err(why)) => return page.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child(format!("Couldn't read the disk. {why}"))),
        Some(Ok(p)) => p,
    };
    if p.people.len() > 1 {
        let who = p.person.clone();
        page = page.child(section("User")).child(div().flex().flex_wrap().gap(px(6.)).children(p.people.iter().enumerate().map(|(i, name)| {
            let (name2, root2) = (name.clone(), root.clone());
            pill(ElementId::NamedInteger("mv-who".into(), i as u64), name.clone(), who.as_deref() == Some(name)).stop(cx).on_click(cx.listener(move |g, _, _, cx| plan(g, root2.clone(), Some(name2.clone()), cx)))
        })));
        if who.is_none() {
            return page;
        }
    }
    let skipped = g.os.moving.skipped.clone();
    let mut list = crate::look::group().flex().flex_col().overflow_hidden();
    for (i, item) in p.items.iter().enumerate() {
        let on = !skipped.contains(&item.key);
        let key = item.key.clone();
        let tick = div().size(px(18.)).flex_none().rounded(crate::look::round(crate::look::shape::SMALL)).border_1().border_color(if on { rgb(color::accent_fill()) } else { color::switch_off() }).bg(rgb(if on { color::accent_fill() } else { color::panel() })).flex().items_center().justify_center()
            .when(on, |d| d.child(glyph("check", 14., color::on_accent())));
        list = list.child(
            div().id(ElementId::NamedInteger("mv-item".into(), i as u64)).flex().items_center().gap(px(12.)).px(px(crate::look::shape::MODULE_INSET)).py(px(10.)).cursor_pointer().press_row().hover(|s| s.bg(color::hover_pill()))
                .when(i > 0, |r| r.border_t_1().border_color(color::hairline()))
                .child(tick)
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                    .child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(item.label.clone()))
                    .children(item.about.clone().map(|a| div().text_size(px(text::META)).text_color(rgb(color::muted())).child(a))))
                .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(size(item.bytes)))
                .stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                    match g.os.moving.skipped.iter().position(|k| *k == key) {
                        Some(n) => {
                            g.os.moving.skipped.remove(n);
                        }
                        None => g.os.moving.skipped.push(key.clone()),
                    }
                    cx.notify();
                })),
        );
    }
    let chosen: Vec<String> = p.items.iter().filter(|i| !skipped.contains(&i.key)).map(|i| i.key.clone()).collect();
    let total: u64 = p.items.iter().filter(|i| !skipped.contains(&i.key)).map(|i| i.bytes).sum();
    let free = crate::namios::pages::home::space().map(|(f, _)| f);
    let fits = free.is_none_or(|f| total < f);
    let busy = g.run.as_ref().is_some_and(|r| r.finished.is_none());
    let whose = p.person.clone().unwrap_or_default();
    let label = match p.kind.as_str() {
        "windows" => format!("{whose}'s files on Windows"),
        "copied" => format!("{whose}'s copied files"),
        _ => format!("{whose}'s files on Linux"),
    };
    page.child(section(&label))
        .child(list)
        .child(muted(match free {
            Some(f) if !fits => format!("The selection is {}, but only {} is available. Deselect some items.", size(total), size(f)),
            Some(f) => format!("Files are copied to the same folders in your home folder ({} available). Existing files are kept, but files with the same name are replaced.", size(f)),
            None => "Files are copied to the same folders in your home folder. Existing files are kept, but files with the same name are replaced.".into(),
        }))
        .child(div().flex().items_center().gap(px(12.)).child(button("mv-copy", format!("Copy to Home Folder ({})", size(total)), true, fits && !chosen.is_empty() && !busy).when(fits && !chosen.is_empty() && !busy, |b| {
            let who = p.person.clone();
            b.stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                let home = std::env::var("HOME").unwrap_or_else(|_| "~".into());
                let mut args = vec!["import".to_string(), root.clone(), "--home".into(), home, "--only".into(), chosen.join(",")];
                if let Some(w) = who.clone().filter(|_| p.kind != "copied") {
                    args.extend(["--user".to_string(), w]);
                }
                g.start("Copying your files", vec![(args, None)], cx);
            }))
        })).child(muted("If copying stops, click Copy again to continue where it left off.")))
}
