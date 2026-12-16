//! Phone: a phone connected through the KDE Connect app. nami-desktop does the work
//! (`desktop/phones`); this page reads its status and sends `nami-desktop phone ...` commands.
//! Toggling also opens or closes the firewall's KDE Connect ports.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, FontWeight, div, rgb};
use serde_json::json;

use super::preferences::{card, quiet_row, row, said_switch, switch};
use crate::icons::glyph;
use crate::look::{Stop, px, text};
use crate::phone::{Phone, Status};
use crate::ui::{button, color, pill};
use crate::Shell;

#[derive(Clone, Default, Debug)]
pub struct Live {
    pub status: Status,
    /// `None`: no firewall in the way; `Some(false)`: it blocks phones.
    pub let_in: Option<bool>,
}

/// Announced at most every 10 s, so phones opening KDE Connect see it.
static LOOKED: Mutex<Option<Instant>> = Mutex::new(None);

pub fn read() -> Live {
    let status = crate::phone::read();
    if status.running {
        let mut looked = LOOKED.lock().unwrap();
        if looked.is_none_or(|at| at.elapsed() > Duration::from_secs(10)) {
            *looked = Some(Instant::now());
            tell(&["look"]);
        }
    }
    Live { status, let_in: super::privacy::phones_let_in() }
}

fn tell(args: &[&str]) {
    crate::bounded::go(std::process::Command::new("nami-desktop").arg("phone").args(args));
}

fn wanted(g: &Shell) -> crate::phone::Wanted {
    crate::phone::Wanted::of(&g.user["namios"]["phone"])
}

fn turn(g: &mut Shell, on: bool, cx: &mut Context<Shell>) {
    super::setup::set_now(g, json!(["namios", "phone", "on"]), json!(on), cx);
    if on && g.os.settings.live.phone.let_in == Some(false) {
        super::privacy::let_phones_in(g, true, cx);
    } else if !on {
        super::privacy::let_phones_in(g, false, cx);
    }
}

fn phone_row(p: &Phone, last: bool, cx: &mut Context<Shell>) -> Div {
    let id = p.id.clone();
    let act = |key: &str, label: &'static str, verb: &'static str, cx: &mut Context<Shell>| {
        let id = id.clone();
        pill(ElementId::Name(format!("phone-{key}-{id}").into()), label, false).stop(cx).on_click(move |_, _, _| tell(&[verb, &id]))
    };
    let (hint, controls): (String, Vec<gpui::AnyElement>) = match (&p.pairing, p.paired, p.connected) {
        (Some(pairing), _, _) if pairing.theirs => {
            let (a, b) = (id.clone(), id.clone());
            (
                format!("Wants to pair. Make sure the phone shows {}.", pairing.code),
                vec![
                    button("phone-decline", "Decline", false, true).stop(cx).on_click(move |_, _, _| tell(&["decline", &a])).into_any_element(),
                    button("phone-accept", "Pair", true, true).stop(cx).on_click(move |_, _, _| tell(&["accept", &b])).into_any_element(),
                ],
            )
        }
        (Some(pairing), _, _) => (format!("Confirm {} on the phone…", pairing.code), vec![act("cancel", "Cancel", "decline", cx).into_any_element()]),
        (None, true, true) => {
            let mut said = vec!["Connected".to_string()];
            said.extend(crate::phone::battery_said(p).map(|b| format!("Battery {b}")));
            let mut c = Vec::new();
            if p.can_ring {
                c.push(act("ring", "Ring", "ring", cx).into_any_element());
            }
            c.push(act("unpair", "Unpair", "unpair", cx).into_any_element());
            (said.join(" · "), c)
        }
        (None, true, false) => ("Not connected. Open KDE Connect on the phone, on the same Wi-Fi network.".into(), vec![act("unpair", "Unpair", "unpair", cx).into_any_element()]),
        (None, false, _) => ("Available".into(), vec![act("pair", "Pair", "pair", cx).into_any_element()]),
    };
    let icon = match p.kind.as_str() {
        "phone" | "tablet" => "phone",
        _ => "computer",
    };
    let name = div().flex().items_center().gap(px(8.)).child(glyph(icon, 16., color::text())).child(div().font_weight(FontWeight::MEDIUM).child(p.name.clone()));
    crate::look::group_row(last)
        .flex_wrap()
        .gap(px(8.))
        .child(div().flex_1().min_w(px(200.)).flex().flex_col().gap(px(2.)).child(name).child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(hint)))
        .child(div().flex().items_center().gap(px(6.)).children(controls))
}

pub fn page(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let live = g.os.settings.live.phone.clone();
    let w = wanted(g);
    let on = w.on;
    let toggle = said_switch(switch(ElementId::Name("phone-on".into()), on), "Use your phone with this computer", on).stop(cx).on_click(cx.listener(move |g, _, _, cx| turn(g, !on, cx)));
    let mut rows = vec![row(
        "Use your phone with this computer",
        "See your phone's notifications here, copy on one and paste on the other, send files both ways and find your phone. Works with the KDE Connect app for Android and iPhone.",
        toggle.into_any_element(),
        !on,
    )];
    if on {
        let s = &live.status;
        let state = if let Some(problem) = &s.problem {
            problem.clone()
        } else if !s.running {
            "Starting…".to_string()
        } else {
            format!("Phones see this computer as “{}”.", s.name)
        };
        if live.let_in == Some(false) {
            let allow = button("phone-firewall", "Allow", false, true).stop(cx).on_click(cx.listener(|g, _, _, cx| super::privacy::let_phones_in(g, true, cx)));
            rows.push(row("Firewall", "The firewall blocks phones. Allow KDE Connect's connections to use your phone here.", allow.into_any_element(), false));
        }
        rows.push(row("This computer", &state, div().into_any_element(), true));
    }
    let mut cards = vec![card("Phone", rows)];
    if !on {
        cards.push(card("Get Started", vec![quiet_row("Install KDE Connect on your phone from Google Play, F-Droid or the App Store. Then turn this on and open the app on the same Wi-Fi network.")]));
        return body.children(cards);
    }

    let phones = live.status.phones.clone();
    let n = phones.len();
    let mut list: Vec<Div> = phones.iter().enumerate().map(|(i, p)| phone_row(p, i + 1 == n, cx)).collect();
    if list.is_empty() {
        list.push(quiet_row(if live.status.running { "Looking for phones… Open KDE Connect on your phone, on the same Wi-Fi network as this computer." } else { "" }));
    }
    cards.push(card("Phones", list));

    let features: [(&str, &str, &str, bool); 4] = [
        ("notifications", "Notifications", "Your phone's notifications appear here. Dismiss one here and it's dismissed on the phone too.", w.notifications),
        ("clipboard", "Clipboard", "Copy on your phone and paste here, or the other way around.", w.clipboard),
        ("files", "Files", "Files sent from the phone are saved in Downloads. To send one to the phone, right-click it in Files and choose Send to Phone.", w.files),
        ("battery", "Battery", "Shows your phone's battery in Control Center and in the Batteries widget.", w.battery),
    ];
    let rows: Vec<Div> = features.iter().enumerate().map(|(i, (key, label, hint, on))| {
        let (key, on) = (*key, *on);
        let control = said_switch(switch(ElementId::Name(format!("phone-{key}").into()), on), label, on).stop(cx).on_click(cx.listener(move |g, _, _, cx| {
            super::setup::set_now(g, json!(["namios", "phone", key]), json!(!on), cx);
        }));
        row(label, hint, control.into_any_element(), i + 1 == features.len())
    }).collect();
    cards.push(card("Share With Phone", rows));
    let note = crate::look::footnote("Everything goes directly between your phone and this computer over your network, encrypted. Nothing goes through the internet.".to_string());
    body.children(cards).child(note)
}
