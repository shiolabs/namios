//! Settings' Sharing page: Receiving (LocalSend, `crate::receiving`) and Screen Sharing.
//! Screen Sharing is VNC via namios-screen-sharing's `nami-screen-sharing` user unit; viewers sign in
//! with the user's name and password.

use std::path::Path;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{ClipboardItem, Context, Div, ElementId, div, rgb};

use super::preferences::{card, quiet_row, row, said_switch, switch};
use crate::look::{Stop, px, text};
use crate::ui::{button, color};
use crate::Shell;

const UNIT: &str = "nami-screen-sharing.service";

#[derive(Clone, Default, Debug)]
pub struct Status {
    /// Installed only on namiOS's desktop.
    pub there: bool,
    pub on: bool,
    pub running: bool,
    /// LAN IPv4s exclude Tailscale and virtual bridges.
    pub name: String,
    pub addresses: Vec<String>,
    pub tailnet: Option<String>,
    pub viewers: Vec<String>,
    pub user: String,
    /// In the words of namios-screen-sharing's screen-sharing script.
    pub problem: Option<String>,
    pub receiving: crate::receiving::Status,
}

pub fn read() -> Status {
    let there = Path::new("/etc/systemd/user").join(UNIT).exists();
    let ask = |what: &str| crate::bounded::text("systemctl", &["--user", what, UNIT], Duration::from_secs(3)).trim().to_string();
    let (mut addresses, mut tailnet) = (Vec::new(), None);
    for line in crate::bounded::text("ip", &["-4", "-o", "addr", "show", "scope", "global"], Duration::from_secs(3)).lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (Some(port), Some(address)) = (words.get(1), words.get(3).and_then(|a| a.split('/').next())) else { continue };
        if port.starts_with("tailscale") {
            tailnet = Some(address.to_string());
        } else if !["docker", "br-", "virbr", "podman", "veth"].iter().any(|p| port.starts_with(p)) {
            addresses.push(address.to_string());
        }
    }
    let viewers = std::env::var_os("XDG_RUNTIME_DIR").map(|d| std::fs::read_to_string(Path::new(&d).join("nami-screen-sharing")).unwrap_or_default()).unwrap_or_default();
    Status {
        there,
        on: there && ask("is-enabled") == "enabled",
        running: there && ask("is-active") == "active",
        name: std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string(),
        addresses,
        tailnet,
        viewers: viewers.lines().map(|l| l.trim().trim_start_matches("::ffff:").to_string()).filter(|l| !l.is_empty()).collect(),
        user: std::env::var("USER").unwrap_or_default(),
        problem: None,
        receiving: crate::receiving::read(),
    }
}

/// Must match the screen-sharing script's text.
fn refusal(login: &str) -> String {
    format!("Screen Sharing needs a password for {login}: give your account one first.")
}

/// Same check as the script (unix_chkpwd accepts empty).
fn without_password(login: &str) -> bool {
    !login.is_empty()
        && crate::bounded::told(std::process::Command::new("/run/wrappers/bin/unix_chkpwd").args([login, "nullok"]), "", Duration::from_secs(3)).is_some_and(|o| o.status.success())
}

fn refusal_in(log: &str) -> Option<String> {
    log.lines().rev().map(str::trim).find(|l| l.starts_with("Screen Sharing needs a password for ")).map(String::from)
}

fn turn(on: bool, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let status = cx
            .background_executor()
            .spawn(async move {
                let login = std::env::var("USER").unwrap_or_default();
                // Checked up front so the switch doesn't flip on and back off.
                if on && without_password(&login) {
                    return Status { on: false, problem: Some(refusal(&login)), ..read() };
                }
                crate::bounded::text("systemctl", &["--user", if on { "enable" } else { "disable" }, "--now", UNIT], Duration::from_secs(10));
                // Give wayvnc time to start or fail.
                std::thread::sleep(Duration::from_millis(600));
                let mut status = read();
                if on && !status.running {
                    let log = crate::bounded::text("journalctl", &["--user", "-u", UNIT, "-n", "20", "-o", "cat", "--no-pager"], Duration::from_secs(3));
                    status.problem = refusal_in(&log);
                }
                status
            })
            .await;
        let _ = this.update(cx, |g, cx| {
            g.os.settings.live.sharing = status;
            cx.notify();
        });
    })
    .detach();
}

fn address(id: &'static str, label: &str, hint: &str, said: String, last: bool, cx: &gpui::App) -> Div {
    let copied = said.clone();
    row(
        label,
        hint,
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(said))
            .child(button(id, "Copy", false, true).stop(cx).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))))
            .into_any_element(),
        last,
    )
}

fn receive(mode: crate::receiving::Mode, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let status = cx.background_executor().spawn(async move {
            crate::receiving::set(mode);
            std::thread::sleep(Duration::from_millis(400));
            crate::receiving::read()
        })
        .await;
        let _ = this.update(cx, |g, cx| {
            g.os.settings.live.sharing.receiving = status;
            cx.notify();
        });
    })
    .detach();
}

fn receiving_card(status: &crate::receiving::Status, cx: &mut Context<Shell>) -> Div {
    use crate::receiving::Mode;
    let value = match status.mode {
        Mode::Off => "off",
        Mode::Until(_) => "while",
        Mode::Everyone => "everyone",
    };
    let choices = vec![("off".to_string(), "Off".to_string()), ("while".to_string(), "Everyone for 10 Minutes".to_string()), ("everyone".to_string(), "Everyone".to_string())];
    let popup = super::preferences::choice_popup("receiving".into(), "Receiving", choices, value, |g, chose, cx| {
        let mode = match chose.as_str() {
            "while" => crate::receiving::for_a_while(),
            "everyone" => Mode::Everyone,
            _ => Mode::Off,
        };
        g.os.settings.live.sharing.receiving.mode = mode;
        cx.notify();
        receive(mode, cx);
    }, cx);
    let hint = match status.mode {
        Mode::Off => "Let phones and computers nearby send you files with LocalSend.".to_string(),
        Mode::Until(until) => match until.saturating_sub(crate::receiving::now()).div_ceil(60).max(1) {
            1 => "On for everyone nearby for 1 more minute.".to_string(),
            n => format!("On for everyone nearby for {n} more minutes."),
        },
        Mode::Everyone => "On for everyone nearby, until you turn it off.".to_string(),
    };
    let mut rows = vec![row("Receiving", &hint, popup.into_any_element(), false)];
    if let Some(problem) = &status.problem {
        rows.push(quiet_row(problem));
    }
    rows.push(row("Name", "How this computer appears on other devices. Change it in General.", div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(status.name.clone()).into_any_element(), false));
    rows.push(row("Files go to", "You're asked to accept each transfer.", div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child("Downloads").into_any_element(), true));
    card("Nearby", rows)
}

pub fn page(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let status = g.os.settings.live.sharing.clone();
    if !status.there {
        return body.child(card("Screen Sharing", vec![quiet_row("Screen Sharing requires the namiOS desktop.")]));
    }
    let receiving = status.receiving.there.then(|| receiving_card(&status.receiving, cx));
    let on = status.on;
    let toggle = said_switch(switch(ElementId::Name("screen-sharing".into()), on), "Screen Sharing", on).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
        g.os.settings.live.sharing.on = !on;
        cx.notify();
        turn(!on, cx);
    }));
    let mut rows = vec![row("Screen Sharing", "Let others see and control this screen from another computer, iPhone or iPad.", toggle.into_any_element(), !on && status.problem.is_none())];
    if let Some(problem) = &status.problem {
        rows.push(quiet_row(problem));
    }
    if on {
        let state = if !status.running {
            "Starting…".to_string()
        } else if status.viewers.is_empty() {
            "On. No one is connected.".to_string()
        } else {
            format!("Connected from {}", status.viewers.join(", "))
        };
        let disconnect = (!status.viewers.is_empty()).then(|| {
            button("sharing-disconnect", if status.viewers.len() == 1 { "Disconnect" } else { "Disconnect All" }, false, true).stop(cx).on_click(cx.listener(|_, _, _, cx| {
                cx.background_executor().spawn(async { crate::bounded::text("/etc/namios/screen-sharing", &["disconnect"], Duration::from_secs(5)) }).detach();
            }))
        });
        rows.push(row("Status", &state, div().children(disconnect).into_any_element(), false));
        rows.push(row("Sign in with", "Your user name and password on this computer.", div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(status.user.clone()).into_any_element(), true));
    }
    let mut cards: Vec<Div> = receiving.into_iter().collect();
    cards.push(card("Screen Sharing", rows));
    if on {
        let mut ways = vec![address("sharing-copy-name", "Computer name", "On a Mac, choose Go > Connect to Server in Finder, then enter this address.", format!("vnc://{}.local", status.name), false, cx)];
        let n = status.addresses.len() + usize::from(status.tailnet.is_some());
        for (i, a) in status.addresses.iter().enumerate() {
            let id = if i == 0 { "sharing-copy-address" } else { "sharing-copy-address-more" };
            ways.push(address(id, "IP address", "Use this if the name isn't found.", format!("vnc://{a}"), i + 1 == n, cx));
        }
        if let Some(t) = &status.tailnet {
            ways.push(address("sharing-copy-tailnet", "Tailscale", "Works from anywhere, on devices signed in to your Tailscale.", format!("vnc://{t}"), true, cx));
        }
        if n == 0 {
            ways.push(quiet_row("Connect to a network to share this screen."));
        }
        cards.push(card("Connect", ways));
        cards.push(card("iPhone and iPad", vec![quiet_row("Use a VNC app such as Screens or RealVNC Viewer, and enter the computer name or IP address.")]));
    }
    // (Its window is our shell's.)
    if crate::namios::shared::roles::others_shell().is_some() {
        return body.children(cards);
    }
    let connect = button("sharing-connect", "Connect to Screen…", false, true).stop(cx).on_click(|_, _, _| {
        crate::bounded::go(std::process::Command::new("nami-desktop").arg("connect"));
    });
    cards.push(card("Other Computers", vec![row("Connect to Screen", "See and control a Mac or another computer that shares its screen.", connect.into_any_element(), true)]));
    body.children(cards)
}

#[cfg(test)]
#[test]
fn the_scripts_refusal_is_said() {
    assert_eq!(refusal("ada"), "Screen Sharing needs a password for ada: give your account one first.");
    let log = "Started nami-screen-sharing.service.\nScreen Sharing needs a password for ada: give your account one first.\nnami-screen-sharing.service: Failed with result 'exit-code'.\n";
    assert_eq!(refusal_in(log).as_deref(), Some("Screen Sharing needs a password for ada: give your account one first."));
    assert_eq!(refusal_in("Started nami-screen-sharing.service.\n"), None);
}
