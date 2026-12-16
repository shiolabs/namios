//! Install on This Computer: copies a system started from the USB drive onto a disk
//! (`nami install-to`); whole disk or next to Windows, optionally encrypted.

use futures::StreamExt;
use gpui::prelude::*;
use crate::look::Press;
use gpui::{Context, Div, ElementId, Entity, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;

use crate::input::TextInput;
use crate::nami::{self, Event, InstallDisks};
use crate::ui::{Stop, button, choice, color, destructive_button, heading, tick};
use crate::Shell;

pub struct Install {
    pub disks: Option<Result<InstallDisks, String>>,
    pub picked: Option<String>,
    /// `size` is then this system's share, in GB.
    pub keep_windows: bool,
    pub size: Entity<TextInput>,
    pub encrypt: bool,
    pub password: Entity<TextInput>,
    pub again: Entity<TextInput>,
    pub confirming: bool,
    pub step: Option<(String, Option<u64>)>,
    pub finished: Option<Result<String, String>>,
}

impl Install {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        let field = |cx: &mut Context<Shell>, hint: &str, masked: bool| {
            let f = cx.new(|cx| TextInput::new(cx, hint, "", masked));
            cx.observe(&f, |_, _, cx| cx.notify()).detach();
            f
        };
        Install {
            disks: None,
            picked: None,
            keep_windows: true,
            size: { let f = field(cx, "120", false); f.update(cx, |i, cx| i.set(cx, "120")); f },
            encrypt: false,
            password: field(cx, "Password, 8 or more characters", true),
            again: field(cx, "Verify", true),
            confirming: false,
            step: None,
            finished: None,
        }
    }
}

fn gb(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / 1e9)
}

fn missing(g: &Shell, cx: &gpui::App) -> Option<String> {
    let i = &g.os.install;
    let disk = i.disks.as_ref()?.as_ref().ok()?.disks.iter().find(|d| Some(&d.device) == i.picked.as_ref());
    let Some(disk) = disk else { return Some("Choose a disk.".into()) };
    if disk.windows == "windows" && i.keep_windows {
        match i.size.read(cx).content.trim().parse::<u64>() {
            Ok(n) if n >= 20 => {}
            _ => return Some("Enter a size of at least 20 GB.".into()),
        }
    } else if !disk.fits {
        return Some(format!("{} is too small.", disk.model));
    }
    if i.encrypt {
        let (a, b) = (i.password.read(cx).content.to_string(), i.again.read(cx).content.to_string());
        if a.len() < 8 {
            return Some("The password must have at least 8 characters.".into());
        }
        if a != b {
            return Some("The passwords don't match.".into());
        }
    }
    None
}

fn start(g: &mut Shell, cx: &mut Context<Shell>) {
    let i = &mut g.os.install;
    let Some(disk) = i.picked.clone() else { return };
    let windows = i.disks.as_ref().and_then(|d| d.as_ref().ok()).and_then(|d| d.disks.iter().find(|x| x.device == disk)).is_some_and(|d| d.windows == "windows");
    let size = (windows && i.keep_windows).then(|| i.size.read(cx).content.trim().parse::<u64>().unwrap_or(120));
    let password = i.encrypt.then(|| i.password.read(cx).content.to_string());
    i.confirming = false;
    i.step = Some(("partition".into(), None));
    i.finished = None;
    let mut rx = nami::install(&disk, size, password.as_deref());
    cx.spawn(async move |this, cx| {
        while let Some(ev) = rx.next().await {
            let gone = this
                .update(cx, |g, cx| {
                    match ev {
                        Event::Step { step, percent, message } => {
                            if step == "done" {
                                g.os.install.finished = Some(Ok(message));
                            } else {
                                g.os.install.step = Some((step, percent));
                            }
                        }
                        Event::Finished(Err(why)) => g.os.install.finished = Some(Err(why)),
                        Event::Finished(Ok(())) => {
                            if g.os.install.finished.is_none() {
                                g.os.install.finished = Some(Ok(String::new()));
                            }
                        }
                    }
                    cx.notify();
                })
                .is_err();
            if gone {
                break;
            }
        }
    })
    .detach();
    cx.notify();
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let page = div().flex().flex_col().gap(px(18.));
    if g.os.install.disks.is_none() {
        g.os.install.disks = Some(nami::install_disks());
    }
    if let Some((step, percent)) = g.os.install.step.clone() {
        let (title, line) = match &g.os.install.finished {
            Some(Ok(how)) if how == "next-to-windows" => ("Installation Complete".to_string(), "Restart, then choose this system or Windows from the startup menu. This system starts by default. Remove the USB drive after it starts.".to_string()),
            Some(Ok(_)) => ("Installation Complete".to_string(), "Restart, then remove the USB drive after the computer starts from the disk.".to_string()),
            Some(Err(_)) => ("Installation Failed".to_string(), "The disk may be partly written. Nothing on the USB drive was changed.".to_string()),
            None => (
                "Installing".to_string(),
                match step.as_str() {
                    "partition" => "Partitioning the disk…".into(),
                    "encrypt" => "Encrypting the disk…".into(),
                    "copy" => "Copying files. This takes a few minutes.".into(),
                    _ => String::new(),
                },
            ),
        };
        let fraction = if matches!(g.os.install.finished, Some(Ok(_))) { 1.0 } else if step == "copy" { percent.unwrap_or(0) as f32 / 100. } else { 0.03 };
        let mut page = page.child(heading(&title, &line)).child(crate::motion::bar("install", Some(fraction), 8., color::text()));
        match &g.os.install.finished {
            Some(Ok(_)) => {
                page = page.child(div().flex().child(button("restart", "Restart", true, true).on_click(|_, _, _| {
                    let _ = std::process::Command::new("systemctl").arg("reboot").spawn();
                })))
            }
            Some(Err(why)) => {
                page = page
                    .child(div().p(px(14.)).rounded(px(crate::look::shape::CONTROL)).bg(rgb(color::bad_soft())).text_color(rgb(color::bad())).text_size(px(text::CALLOUT)).font_family("Geist Mono").child(why.clone()))
                    .child(div().flex().child(button("again", "Back", false, true).on_click(cx.listener(|g, _, _, cx| {
                        g.os.install.step = None;
                        g.os.install.finished = None;
                        g.os.install.disks = None;
                        cx.notify();
                    }))))
            }
            None => {}
        }
        return page;
    }

    let mut page = page.child(crate::ui::intro("This computer is running from a USB drive. Install it on a disk to make it faster and free up the USB drive. Users, files, apps and settings are copied over."));
    let list = match g.os.install.disks.clone() {
        Some(Ok(l)) => l,
        Some(Err(why)) => return page.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child(format!("Couldn't list the disks: {why}"))),
        None => return page,
    };
    if list.disks.is_empty() {
        return page.child(div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child("No disks available. The USB drive can't be used."));
    }
    page = page.child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Disk"));
    page = page.child(div().flex().flex_col().gap(px(8.)).children(list.disks.iter().enumerate().map(|(n, d)| {
        let about = match d.windows.as_str() {
            "windows" => format!("{} · {} · Windows installed", d.device, gb(d.bytes)),
            "old" => format!("{} · {} · Windows in legacy mode, can only be erased", d.device, gb(d.bytes)),
            _ if !d.fits => format!("{} · {} · Too small, needs {}", d.device, gb(d.bytes), gb(list.needs)),
            _ => format!("{} · {}", d.device, gb(d.bytes)),
        };
        let can = d.fits || d.windows == "windows";
        let dev = d.device.clone();
        choice(ElementId::NamedInteger("disk".into(), n as u64), &d.model, &about, g.os.install.picked.as_ref() == Some(&d.device)).when(can, |c| {
            c.on_click(cx.listener(move |g, _, _, cx| {
                g.os.install.picked = Some(dev.clone());
                g.os.install.confirming = false;
                cx.notify();
            }))
        })
    })));

    let picked = list.disks.iter().find(|d| Some(&d.device) == g.os.install.picked.as_ref()).cloned();
    if let Some(d) = picked.as_ref().filter(|d| d.windows == "windows") {
        let keep = g.os.install.keep_windows;
        page = page.child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("Windows")).child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(choice("keep", "Keep Windows", &format!("Choose which system to start from a menu at startup. Space for this system, in GB, out of {}:", gb(d.bytes)), keep).on_click(cx.listener(|g, _, _, cx| {
                    g.os.install.keep_windows = true;
                    cx.notify();
                })))
                .when(keep, |d| d.child(div().w(px(120.)).ml(px(36.)).child(g.os.install.size.clone())))
                .child(choice("erase", "Erase Entire Disk", "Windows is removed, and only this system is on the disk.", !keep).on_click(cx.listener(|g, _, _, cx| {
                    g.os.install.keep_windows = false;
                    cx.notify();
                }))),
        );
    }

    page = page.child(
        div()
            .id("encrypt")
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(text::BODY))
            .cursor_pointer()
            .press()
            .on_click(cx.listener(|g, _, _, cx| {
                g.os.install.encrypt = !g.os.install.encrypt;
                cx.notify();
            }))
            .child(tick("encrypt-tick".into(), g.os.install.encrypt))
            .child("Encrypt the disk. You enter its password at every startup, and the disk can't be opened without it."),
    );
    if g.os.install.encrypt {
        page = page.child(div().flex().gap(px(8.)).w_full().max_w(px(420.)).child(div().flex_1().min_w_0().child(g.os.install.password.clone())).child(div().flex_1().min_w_0().child(g.os.install.again.clone())));
    }

    let missing = missing(g, cx);
    let erases = picked.as_ref().map(|d| if d.windows == "windows" && g.os.install.keep_windows { "Windows is kept. Back up important files first.".to_string() } else { format!("This erases everything on {} ({}).", d.model, gb(d.bytes)) });
    page.child(
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .mt(px(6.))
            .when_some(missing.clone(), |d, m| d.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(m)))
            .when(missing.is_none() && g.os.install.confirming, |d| {
                d.child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::bad())).child(erases.clone().unwrap_or_default())).child(button("not-yet", "Cancel", false, true).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                    g.os.install.confirming = false;
                    cx.notify();
                })))
            })
            // "Not yet" has focus (and Esc); erase is red.
            .child(if missing.is_none() && g.os.install.confirming {
                destructive_button("install", "Install").stop(cx).on_click(cx.listener(|g, _, _, cx| start(g, cx)))
            } else {
                button("install", "Continue", true, missing.is_none()).when(missing.is_none(), |b| {
                    b.on_click(cx.listener(|g, _, window, cx| {
                        g.os.install.confirming = true;
                        crate::look::focus_stop("not-yet", window, cx);
                        cx.notify();
                    }))
                })
            }),
    )
}
