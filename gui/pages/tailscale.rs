//! Tailscale cards on Settings' Network page, via tailscaled's local API (`crate::tailscale`).
//! Install sets this user as operator so later changes need no password.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, ClipboardItem, Context, Div, ElementId, div, rgb};
use serde_json::json;

use super::preferences::{card, quiet_row, row, said_switch, switch};
use crate::look::{Stop, px, text};
use crate::tailscale::{self, Now};
use crate::ui::{color, pill};
use crate::Shell;

#[derive(Clone, Default, Debug)]
pub struct Status {
    pub there: bool,
    pub now: Option<Now>,
}

pub fn read() -> Status {
    Status { there: tailscale::there(), now: tailscale::read() }
}

fn then_read(g: &mut Shell, what: impl FnOnce() -> Result<(), String> + Send + 'static, cx: &mut Context<Shell>) {
    g.os.settings.tailscale_busy = true;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let (done, status) = cx
            .background_executor()
            .spawn(async move {
                let done = what();
                // Give tailscaled time to apply the change.
                std::thread::sleep(Duration::from_millis(400));
                (done, read())
            })
            .await;
        let _ = this.update(cx, |g, cx| {
            g.os.settings.tailscale_busy = false;
            g.os.settings.live.tailscale = status;
            if let Err(e) = done {
                let said = if e == "not allowed" { "Only the administrator who added Tailscale can change it.".to_string() } else { e };
                g.problem = Some(crate::Problem::of("Couldn't change Tailscale.".to_string(), said));
            }
            cx.notify();
        });
    })
    .detach();
}

fn sign_in(g: &mut Shell, cx: &mut Context<Shell>) {
    then_read(
        g,
        || {
            let url = tailscale::sign_in()?;
            if !url.is_empty() {
                crate::bounded::go(std::process::Command::new("xdg-open").arg(url));
            }
            Ok(())
        },
        cx,
    );
}

fn add(g: &mut Shell, cx: &mut Context<Shell>) {
    let me = std::env::var("USER").unwrap_or_default();
    if !super::packages(&g.system).iter().any(|e| super::entry_name(e) == "tailscale") {
        super::apps::add_example(g, "tailscale", cx);
    }
    if !me.is_empty() {
        g.edit(true, json!({ "set": { "path": ["files", "/etc/tailscale/up.conf", "set", "operator"], "value": me } }), cx);
    }
}

fn copy_button(id: String, said: String, cx: &gpui::App) -> AnyElement {
    crate::look::push_button(ElementId::Name(id.into()), "Copy", false, true)
        .stop(cx)
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(said.clone())))
        .into_any_element()
}

fn muted(said: impl Into<gpui::SharedString>) -> Div {
    div().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(said.into())
}

pub fn cards(g: &mut Shell, cx: &mut Context<Shell>) -> Vec<Div> {
    let status = g.os.settings.live.tailscale.clone();
    let busy = g.os.settings.tailscale_busy;
    const ABOUT: &str = "A private network between your devices, wherever they are.";
    let Some(now) = status.now.filter(|_| status.there) else {
        let adding = super::packages(&g.system).iter().any(|e| super::entry_name(e) == "tailscale");
        let control = if adding {
            muted("Adding…").into_any_element()
        } else {
            pill("tailscale-add".into(), "Add", false).stop(cx).on_click(cx.listener(|g, _, _, cx| add(g, cx))).into_any_element()
        };
        let about = if g.may_change() { ABOUT.to_string() } else { format!("{ABOUT} Adding it requires an administrator's name and password.") };
        return vec![card("Tailscale", vec![row("Tailscale", &about, control, true)])];
    };
    if !now.signed_in() {
        let waiting = busy || !now.auth_url.is_empty();
        let control = pill("tailscale-sign-in".into(), if waiting { "Signing In…" } else { "Sign In" }, false).stop(cx).on_click(cx.listener(move |g, _, _, cx| sign_in(g, cx)));
        let hint = if waiting { "Finish signing in in your browser." } else { "Sign in with your Tailscale account in the browser." };
        return vec![card("Tailscale", vec![row("Tailscale", ABOUT, div().into_any_element(), false), row("Account", hint, control.into_any_element(), true)])];
    }
    let on = now.running();
    let toggle = said_switch(switch("tailscale-on".into(), on), "Tailscale", on).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
        if let Some(n) = g.os.settings.live.tailscale.now.as_mut() {
            n.state = if on { "Stopped".into() } else { "Starting".into() };
        }
        then_read(g, move || tailscale::set_running(!on), cx);
    }));
    let signed = if now.tailnet.is_empty() || now.tailnet == now.user { format!("Signed in as {}.", now.user) } else { format!("Signed in as {} on {}.", now.user, now.tailnet) };
    let sign_out = pill("tailscale-sign-out".into(), "Sign Out", false).stop(cx).on_click(cx.listener(|g, _, _, cx| then_read(g, tailscale::sign_out, cx)));
    let mut rows = vec![
        row("Tailscale", if on { "Connected to your devices." } else { "Off. Your devices can't reach this computer." }, toggle.into_any_element(), false),
        row("Account", &signed, sign_out.into_any_element(), !on),
    ];
    let mut cards = Vec::new();
    if on {
        rows.push(row(&format!("This computer: {}", now.me.name), &now.me.address, copy_button("tailscale-copy-me".into(), now.me.address.clone(), cx), true));
        cards.push(card("Tailscale", rows));
        let exits: Vec<_> = now.devices.iter().filter(|d| d.exit_option).cloned().collect();
        if !exits.is_empty() {
            let current = now.exit_node().map(|d| d.id.clone()).unwrap_or_default();
            let mut choices = vec![(String::new(), "None".to_string())];
            choices.extend(exits.iter().map(|d| (d.id.clone(), if d.online { d.name.clone() } else { format!("{} (Offline)", d.name) })));
            let pick = super::preferences::choice_popup("tailscale-exit".into(), "Send all traffic through", choices, &current, |g, to, cx| then_read(g, move || tailscale::set_exit_node(&to), cx), cx);
            cards.push(card("Exit Node", vec![row("Send all traffic through", "Your internet traffic goes through that device, as if you were there.", pick.into_any_element(), true)]));
        }
        let n = now.devices.len();
        cards.push(card(
            "Your Devices",
            if n == 0 {
                vec![quiet_row("No other devices yet. Install Tailscale on your phone or another computer and sign in.")]
            } else {
                now.devices
                    .iter()
                    .enumerate()
                    .map(|(i, d)| {
                        let hint = if d.online { format!("{} · {}", d.address, d.os) } else { format!("{} · Offline", d.address) };
                        row(&d.name, &hint, copy_button(format!("tailscale-copy-{i}"), d.address.clone(), cx), i + 1 == n)
                    })
                    .collect()
            },
        ));
    } else {
        cards.push(card("Tailscale", rows));
    }
    cards
}
