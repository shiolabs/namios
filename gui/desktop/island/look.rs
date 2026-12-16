//! `nami-desktop island look …`: shows island faces with fake data for screenshots.
//! Debug builds with `NAMI_DESKTOP_LOOK_ONLY` only; `look clear` resets.

use std::cell::Cell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::App;

use super::{Face, Playing, Seeding};

thread_local! {
    static RECORDING: Cell<Option<Instant>> = const { Cell::new(None) };
    /// None for `auto`.
    static HOVER: Cell<Option<bool>> = const { Cell::new(None) };
}

pub fn hover() -> Option<bool> {
    HOVER.get()
}

/// Starts at 83 s so it looks mid-recording.
pub fn recording() -> Option<u64> {
    RECORDING.get().map(|at| at.elapsed().as_secs() + 83)
}

pub fn position() -> Option<f64> {
    Some(78.)
}

const HELD: Duration = Duration::from_secs(600);

pub fn told(words: &[&str], cx: &mut App) {
    let Some(island) = super::shared(cx) else { return };
    let held = |face: Face, cx: &mut App| super::moment(face, HELD, cx);
    match words {
        ["playing", rest @ ..] => {
            let going = !rest.contains(&"paused");
            let art = rest.iter().find(|w| w.ends_with(".png") || w.ends_with(".jpg")).map(PathBuf::from);
            let p = Playing { title: "Morning Light".into(), artist: "The Quiet Hours".into(), app: "Music".into(), art: art.clone(), going, length: Some(214.) };
            island.update(cx, |i, cx| {
                i.playing = Some(p);
                i.paused_at = (!going).then(Instant::now);
                cx.notify();
            });
            if let Some(art) = art {
                let found = super::colour::of(&art);
                island.update(cx, |i, cx| {
                    i.colour = Some((art, found));
                    cx.notify();
                });
            }
        }
        ["hover", how] => {
            HOVER.set(match *how {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            });
            island.update(cx, |_, cx| cx.notify());
        }
        ["recording"] => {
            RECORDING.set(Some(Instant::now()));
            island.update(cx, |_, cx| cx.notify());
            tick(cx);
        }
        ["charging", p] => held(Face::Charging { percent: p.parse().unwrap_or(64), until_full: Some("1 h 10 min".into()) }, cx),
        ["level", p] => held(Face::Level(crate::osd::Shown { kind: crate::osd::Kind::Sound, icon: "volume-2", name: "Speakers".into(), percent: p.parse().unwrap_or(56), muted: false }), cx),
        ["focus", on] => held(Face::Focus { on: *on == "on", sleep: false }, cx),
        ["sleep"] => held(Face::Focus { on: true, sleep: true }, cx),
        ["shot"] => held(Face::Shot, cx),
        ["note"] => held(Face::Note { app: "Messages".into(), summary: "Ada: Lunch at noon?".into(), picture: None }, cx),
        ["done"] => held(Face::Done, cx),
        ["kept"] => held(Face::Kept { count: 2, name: "Notes.pdf".into() }, cx),
        ["bluetooth"] => held(Face::Bluetooth { name: "Headphones".into(), icon: "headphones", battery: Some(76) }, cx),
        ["airpods"] => held(Face::AirPods { name: "AirPods Pro".into(), charge: Some(crate::pods::Charge { percent: 82, charging: false }), glyph: "airpods-pro" }, cx),
        ["airpods-low"] => super::pods_low(Some(9), cx),
        ["setup"] => super::seeding(Some(Seeding { state: "working".into(), percent: 42, detail: "download".into() }), None, cx),
        ["clear"] => {
            RECORDING.set(None);
            super::pods_low(None, cx);
            super::seeding(None, None, cx);
            island.update(cx, |i, cx| {
                i.moment = None;
                i.playing = None;
                i.paused_at = None;
                i.front = None;
                cx.notify();
            });
        }
        _ => {}
    }
}

fn tick(cx: &mut App) {
    let Some(island) = super::shared(cx) else { return };
    cx.spawn(async move |cx| {
        while RECORDING.get().is_some() {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            island.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}
