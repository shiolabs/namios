//! Date & Time. The zone is system.nami.yaml's `timezone:`, set with an admin's password;
//! `timezone: auto` lets namios-timezone.service detect it.

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, div, rgb};
use serde_json::json;

use super::preferences::{card, quiet_row, row, said_switch, switch};
use crate::look::{Stop, px, text};
use crate::ui::color;
use crate::Shell;

/// Read by the root service.
pub const AUTOMATIC: &str = "/var/lib/namios/automatic-timezone";

#[derive(Clone, Default, Debug)]
pub struct Status {
    pub zone: String,
    pub automatic: bool,
    /// (24-hour, 12-hour, day).
    pub now: (String, String, String),
    /// `None` if timedatectl didn't say.
    pub ntp: Option<bool>,
    pub synced: bool,
}

/// The zone /etc/localtime points to.
pub fn zone_now() -> String {
    std::fs::read_link("/etc/localtime").ok().and_then(|l| l.to_string_lossy().split_once("zoneinfo/").map(|(_, z)| z.to_string())).unwrap_or_else(|| "UTC".to_string())
}

pub fn read() -> Status {
    let said = crate::bounded::text("timedatectl", &["show", "-p", "NTP", "-p", "NTPSynchronized"], std::time::Duration::from_secs(4));
    let value = |key: &str| said.lines().find_map(|l| l.strip_prefix(&format!("{key}="))).map(|v| v.trim() == "yes");
    Status {
        zone: zone_now(),
        automatic: std::path::Path::new(AUTOMATIC).exists(),
        now: {
            let said = crate::bounded::text("date", &["+%H:%M|%-I:%M %p|%A %-d %B %Y"], std::time::Duration::from_secs(2));
            let mut parts = said.trim().splitn(3, '|').map(str::to_string);
            (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
        },
        ntp: value("NTP"),
        synced: value("NTPSynchronized").unwrap_or(false),
    }
}

pub fn set_zone(g: &mut Shell, zone: &str, cx: &mut Context<Shell>) {
    let city = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ");
    let about = if zone == "auto" { "This computer's time zone is changing to automatic, for everyone on it.".to_string() } else { format!("This computer's time zone is changing to {city}'s, for everyone on it.") };
    g.edit_saying(true, json!({ "set": { "path": ["timezone"], "value": zone } }), &about, cx);
    // nami applies the zone while writing the file, so poll briefly.
    cx.spawn(async move |this, cx| {
        for _ in 0..6 {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            let status = cx.background_executor().spawn(async { read() }).await;
            let done = this.update(cx, |g, cx| {
                if g.os.settings_part != super::preferences::Part::DateTime {
                    return true;
                }
                g.os.settings.live.datetime = status.clone();
                g.os.settings.zone.update(cx, |p, cx| p.set(&status.zone, cx));
                cx.notify();
                false
            });
            if done.unwrap_or(true) {
                return;
            }
        }
    })
    .detach();
}

pub fn page(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let status = g.os.settings.live.datetime.clone();
    let admin = g.may_change();
    // Only when the zone changes, so typing isn't overwritten.
    if !status.zone.is_empty() && g.os.settings.zone_seen != status.zone {
        g.os.settings.zone_seen = status.zone.clone();
        let zone = status.zone.clone();
        g.os.settings.zone.update(cx, |p, cx| p.set(&zone, cx));
    }
    let shown_zone = Some(g.os.settings.zone.read(cx).name_of(&status.zone)).filter(|n| *n != status.zone).unwrap_or_else(|| status.zone.replace('_', " "));
    let mut rows = Vec::new();
    let auto = status.automatic;
    let toggle = said_switch(switch(ElementId::Name("zone-auto".into()), auto), "Set time zone automatically", auto);
    let toggle = if admin {
        let zone = status.zone.clone();
        toggle.stop(cx).on_click(cx.listener(move |this, _, _, cx| set_zone(this, if auto { &zone } else { "auto" }, cx))).into_any_element()
    } else {
        toggle.into_any_element()
    };
    rows.push(row("Set time zone automatically", "Uses your location on the internet, looked up with ipapi.co every few hours and when you connect.", toggle, false));
    if auto || !admin {
        rows.push(row("Time zone", if auto { "Set automatically." } else { "Applies to everyone on this computer." }, div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(shown_zone.clone()).into_any_element(), false));
    } else {
        rows.push(row("Time zone", "Applies to everyone on this computer. Requires an administrator password.", g.os.settings.zone.clone().into_any_element(), false));
    }
    let twelve = twelve_hour(g.user["namios"]["bar"]["clock"].as_str());
    let (h24, h12, day) = &status.now;
    let now = if day.is_empty() { "—".to_string() } else { format!("{}, {day}", if twelve { h12 } else { h24 }) };
    rows.push(row("Now", "", div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(now).into_any_element(), true));
    let time = match status.ntp {
        Some(true) if status.synced => "Set automatically from the internet.",
        Some(true) => "Sets automatically when connected to the internet.",
        Some(false) => "Uses this computer's clock, not the internet.",
        None => "",
    };
    let clock = super::preferences::plain_rows(g, super::preferences::Part::DateTime, cx);
    let lock = super::lock_row(g, "datetime-unlock", cx);
    body.children(lock)
        .child(super::locked(!admin, card("Time Zone", rows)))
        .children(clock)
        .children((!time.is_empty()).then(|| card("Time", vec![quiet_row(time)])))
        .child(calendar_card(cx))
}

fn calendar_card(cx: &mut Context<Shell>) -> Div {
    let add = crate::ui::button("calendar-accounts", "Internet Accounts…", false, true).stop(cx).on_click(cx.listener(|this, _, _, cx| super::preferences::open(this, super::preferences::Part::Accounts, cx)));
    card("Calendar", vec![row("Calendar accounts", "Google, Microsoft, iCloud and CalDAV calendars appear in the menu bar and in widgets.", add.into_any_element(), true)])
}

/// The menu bar's clock: "12" or "24", else (Automatic) as the locale's time format says.
pub fn twelve_hour(clock: Option<&str>) -> bool {
    match clock {
        Some("12") => true,
        Some("24") => false,
        _ => {
            static LOCALE: std::sync::Once = std::sync::Once::new();
            // Only LC_TIME: numbers keep their C format.
            LOCALE.call_once(|| unsafe {
                libc::setlocale(libc::LC_TIME, c"".as_ptr());
            });
            let format = unsafe { libc::nl_langinfo(libc::T_FMT) };
            !format.is_null() && unsafe { std::ffi::CStr::from_ptr(format) }.to_str().is_ok_and(|f| ["%r", "%I", "%l", "%p"].iter().any(|p| f.contains(p)))
        }
    }
}
