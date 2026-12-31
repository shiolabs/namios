//! What goes on, as a component reads it: `island.activities` and `timer.now`, in the order of
//! namiOS's own island, and `island.press`.

use gpui::App;
use serde_json::{Value, json};

use super::{Face, Live};
use crate::component_desktop::set;

/// Each as `id` has it.
fn id_of(kind: Live) -> String {
    match kind {
        Live::Moment => "moment".into(),
        Live::Setup => "setup".into(),
        Live::Component(run) => format!("component:{run}"),
        Live::Recording => "recording".into(),
        Live::Timer => "timer".into(),
        Live::Soon => "event".into(),
        Live::Playing => "media".into(),
        Live::Pods => "airpods".into(),
    }
}

fn of_id(id: &str) -> Option<Live> {
    Some(match id {
        "moment" => Live::Moment,
        "setup" => Live::Setup,
        "recording" => Live::Recording,
        "timer" => Live::Timer,
        "event" => Live::Soon,
        "media" => Live::Playing,
        "airpods" => Live::Pods,
        other => Live::Component(other.strip_prefix("component:")?.parse().ok()?),
    })
}

/// One of `ICONS`: what a component can draw.
fn drawn(icon: &str, or: &'static str) -> String {
    if crate::component_tree::ICONS.contains(&icon) { icon } else { or }.to_string()
}

/// kind, title, detail, symbol, and what only some have. None: the clock.
fn said(face: &Face) -> Option<(&'static str, String, String, String, Value)> {
    let of = |kind, title: &str, detail: &str, symbol: &str, more| Some((kind, title.to_string(), detail.to_string(), drawn(symbol, "info"), more));
    match face {
        Face::Clock => None,
        Face::Level(l) => Some(("level", l.name.clone(), String::new(), drawn(l.icon, "headphones"), json!({ "percent": l.percent, "running": !l.muted }))),
        Face::Shot => of("screenshot", "Screenshot", "", "camera", json!({})),
        Face::Charging { percent, until_full } => of("charging", "Charging", until_full.as_deref().unwrap_or(""), "zap", json!({ "percent": percent })),
        Face::Focus { on, sleep } => of("do-not-disturb", if *sleep { "Sleep" } else { "Do Not Disturb" }, if *on { "On" } else { "Off" }, "moon", json!({ "running": on })),
        Face::Note { app, summary, .. } => of("notification", app, summary, "bell", json!({})),
        Face::Done => of("timer", "Timer", "Done", "clock", json!({ "running": false, "percent": 100 })),
        Face::Bluetooth { name, icon, battery } => Some(("bluetooth", name.clone(), String::new(), drawn(icon, "bluetooth"), battery.map_or(json!({}), |b| json!({ "percent": b })))),
        Face::AirPods { name, .. } => of("airpods", name, "", "headphones", json!({})),
        Face::Kept { count, name } => of("file", name, &if *count > 1 { format!("{count} files") } else { String::new() }, "file", json!({})),
        Face::Recording(seconds) => of("recording", "Screen Recording", "", "video", json!({ "time": super::clock_of(*seconds), "running": true })),
        Face::Component { name, line, .. } => {
            let time = line.time(crate::extras::seconds_now());
            of("component", name, &line.text, if line.icon.is_empty() { "package" } else { &line.icon }, time.map_or(json!({}), |t| json!({ "time": t })))
        }
        Face::Timer { left, paused } => of("timer", "Timer", if *paused { "Paused" } else { "" }, "clock", json!({ "time": super::clock_of(*left), "running": !paused })),
        Face::Soon { what, minutes, about, .. } => of("event", what, about, "calendar", json!({ "time": if *minutes > 0 { format!("{minutes} min") } else { "Now".into() } })),
        Face::Playing { going, title, artist, .. } => of("media", title, artist, "music", json!({ "running": going })),
        Face::PodsLow(percent) => of("airpods", "AirPods", "Low Battery", "headphones", json!({ "percent": percent })),
        Face::Setup(s) => of("setup", s.said(), "", "download", json!({ "percent": s.percent, "running": s.state == "working" })),
        Face::SetUp { ok } => of("setup", if *ok { "Apps Installed" } else { "Apps Not Installed" }, "", if *ok { "check" } else { "info" }, json!({ "running": false })),
    }
}

/// `art`: the picture's name for what plays, as `media.now` has it.
fn one(kind: Live, face: &Face, art: Option<&str>) -> Option<Value> {
    let (is, title, detail, symbol, mut now) = said(face)?;
    let all = now.as_object_mut()?;
    for (name, value) in [("id", json!(id_of(kind))), ("kind", json!(is)), ("title", json!(title)), ("detail", json!(detail)), ("symbol", json!(symbol)), ("brief", json!(kind == Live::Moment))] {
        all.insert(name.into(), value);
    }
    if let (Live::Playing, Some(art)) = (kind, art) {
        all.insert("picture".into(), json!(art));
    }
    Some(now)
}

pub fn tell(art: Option<&str>, cx: &App) {
    let Some(entity) = super::shared(cx) else { return };
    let (live, recording) = (super::live(cx), super::recording(cx));
    let island = entity.read(cx);
    let moment = island.moment.as_ref().filter(|m| m.1 > std::time::Instant::now()).map(|_| Live::Moment);
    let all: Vec<Value> = moment.into_iter().chain(island.lasting(&live, recording)).filter_map(|kind| {
        let mut now = one(kind, &island.face_of(kind, recording), art)?;
        if let (Live::Timer, Some(t)) = (kind, &island.timer) {
            now["percent"] = json!(percent(t.left().as_secs_f64(), t.length));
        }
        Some(now)
    }).collect();
    set("island.activities", Value::from(all).to_string());
    set("timer.now", island.timer.as_ref().map(|t| {
        let left = t.left().as_secs_f64().ceil() as u64;
        json!({ "left": left, "length": t.length, "time": super::clock_of(left), "paused": t.paused.is_some() }).to_string()
    }).unwrap_or_default());
}

/// How much of the timer has gone.
fn percent(left: f64, length: u64) -> u32 {
    if length == 0 { 100 } else { ((1. - left / length as f64) * 100.).clamp(0., 100.).round() as u32 }
}

/// `at`: across the screen, which a panel opens under.
pub fn act(what: &str, arg: &str, at: Option<f32>, cx: &mut App) {
    let seconds = || arg.parse::<f64>().ok().filter(|m| m.is_finite() && *m > 0.).map(|m| (m.min(24. * 60.) * 60.).round() as u64);
    match what {
        "island.press" => if let Some(kind) = of_id(arg) { super::pressed(Some(kind), at.unwrap_or(0.), None, cx) },
        "timer.start" => if let Some(s) = seconds() { super::start_timer(s, cx) },
        "timer.add" => if let Some(s) = seconds() { super::more_time(s, cx) },
        "timer.pause" => super::pause_timer(arg == "true", cx),
        "timer.stop" => super::stop_timer(cx),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_pressed_by_the_name_it_has() {
        for kind in [Live::Moment, Live::Setup, Live::Component(7), Live::Recording, Live::Timer, Live::Soon, Live::Playing, Live::Pods] {
            assert_eq!(of_id(&id_of(kind)), Some(kind));
        }
        assert_eq!(of_id("component:x"), None);
        assert_eq!(of_id("other"), None);
    }

    #[test]
    fn what_a_component_reads() {
        assert!(one(Live::Moment, &Face::Clock, None).is_none());
        let timer = one(Live::Timer, &Face::Timer { left: 272, paused: false }, None).unwrap();
        assert_eq!((timer["time"].as_str(), timer["running"].as_bool(), timer["brief"].as_bool()), (Some("4:32"), Some(true), Some(false)));
        let playing = Face::Playing { art: None, going: true, title: "Clair de lune".into(), artist: "Claude Debussy".into() };
        assert_eq!(one(Live::Playing, &playing, Some("media:1")).unwrap()["picture"], "media:1");
        // (Each symbol is one a component can draw.)
        for face in [Face::Shot, Face::Done, Face::Recording(3), playing, Face::PodsLow(9), Face::SetUp { ok: true }, Face::Focus { on: true, sleep: false }] {
            assert!(crate::component_tree::ICONS.contains(&said(&face).unwrap().3.as_str()));
        }
        assert_eq!((percent(272., 600), percent(0., 600), percent(1., 0)), (55, 100, 100));
    }
}
