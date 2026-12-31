//! A component in place of the lock screen's clock and notifications (`replaces lock-screen`). The
//! password field, its check and the wallpaper are lock.rs's. In the lock screen's own process, so
//! what a component has of the desktop is told here, and only what `LOCKED` lists.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

use futures::StreamExt as _;
use gpui::prelude::*;
use gpui::{App, Entity};
use serde_json::{Value, json};

use super::face::Status;
use super::lock::Note;
use crate::component_desktop::{self, set};
use crate::component_files::{self, Component};
use crate::component_run::Place;
use crate::component_view::ComponentView;
use crate::lang::component::program::LOCKED;

static ART: Mutex<Option<PathBuf>> = Mutex::new(None);

fn locks(c: &Component) -> bool {
    c.program.as_ref().is_some_and(|p| p.screen && p.program.screen_at.lock && p.access.commands.is_empty() && !p.access.files && !p.access.links)
}

/// The first that's on. Not after the lock screen ended without being unlocked: it may be why.
pub fn open(cx: &mut App) -> Option<Entity<ComponentView>> {
    if std::env::var_os("NAMI_LOCK_PLAIN").is_some_and(|v| v == "1") {
        return None;
    }
    let settings = crate::settings::read();
    let component = component_files::all().into_iter().find(|c| c.on(&settings.components) && locks(c))?;
    cx.text_system().add_fonts(crate::designs::fonts()).ok();
    crate::themes::apply(settings.theme.as_deref(), settings.accent.as_deref(), settings.design.as_deref());
    crate::designs::apply(settings.design.as_deref());
    component_desktop::pictures(|name| match name.split_once(':')? {
        ("app", id) => crate::apps::icon_of(id),
        ("media", _) => ART.lock().ok()?.clone(),
        _ => None,
    });
    component_desktop::acts(act);
    crate::component_run::follow_clock(Some(&settings.bar.clock));
    for (name, first) in [("battery.level", ""), ("battery.charging", "false"), ("media.now", ""), ("network.kind", ""), ("notifications.all", "[]"), ("sound.level", ""), ("sound.muted", "false")] {
        set(name, first.into());
    }
    set("appearance.dark", (std::env::var("NAMI_LOOK").as_deref() != Ok("light")).to_string());
    component_desktop::wanted(|name| {
        static READ: Mutex<Option<HashSet<&str>>> = Mutex::new(None);
        let Ok(mut read) = READ.lock() else { return };
        let read = read.get_or_insert_default();
        if name == "media.now" && read.insert("media") {
            media();
        }
        if name.starts_with("sound.") && read.insert("sound") {
            std::thread::spawn(sound);
        }
    });
    Some(cx.new(|cx| ComponentView::new(component, Place::Screen, None, Vec::new(), cx)))
}

fn act(what: &str, args: &[String]) {
    if !LOCKED.contains(&what) {
        return;
    }
    let (what, arg) = (what.to_string(), args.first().cloned().unwrap_or_default());
    std::thread::spawn(move || {
        let play = |how: &str| drop(crate::bounded::go(std::process::Command::new("playerctl").arg(how)));
        match what.as_str() {
            "media.toggle" => play("play-pause"),
            "media.next" => play("next"),
            "media.previous" => play("previous"),
            "sound.mute" => crate::controls::mute_sound(arg == "true"),
            "sound.set" => if let Ok(percent) = arg.parse::<f64>() { crate::controls::set_sound(percent.clamp(0., 100.).round() as u32) },
            _ => {}
        }
        if what.starts_with("sound.") {
            sound();
        }
    });
}

pub fn sound() {
    if !component_desktop::is_wanted(&["sound.level", "sound.muted"]) {
        return;
    }
    let now = crate::system::sound();
    set("sound.level", now.map(|s| s.percent.to_string()).unwrap_or_default());
    set("sound.muted", now.is_some_and(|s| s.muted).to_string());
}

fn media() {
    let (say, mut heard) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || crate::island::follow_player(say));
    std::thread::spawn(move || {
        futures::executor::block_on(async {
            let mut n = 0;
            while let Some(now) = heard.next().await {
                let art = now.as_ref().and_then(|p| p.art.clone());
                if let Ok(mut at) = ART.lock() && *at != art {
                    (*at, n) = (art.clone(), n + 1);
                }
                let art = art.map(|_| format!("media:{n}"));
                set("media.now", now.map(|p| json!({ "title": p.title, "app": p.app, "playing": p.going, "artist": Some(p.artist).filter(|a| !a.is_empty()), "art": art }).to_string()).unwrap_or_default());
            }
        });
    });
}

pub fn status(s: &Status) {
    set("battery.level", s.battery.map(|b| b.to_string()).unwrap_or_default());
    set("battery.charging", s.charging.to_string());
    set("network.kind", s.kind.clone());
}

pub fn notes(all: &[Note], mode: &str) {
    set("notifications.all", told(all, mode).to_string());
}

/// As much of each as Settings has for the lock screen: all of it, its app, or nothing.
fn told(all: &[Note], mode: &str) -> Value {
    if !["show", "app"].contains(&mode) {
        return json!([]);
    }
    let show = mode == "show";
    all.iter().enumerate().map(|(i, n)| json!({ "id": i.to_string(), "app": n.app, "title": if show { n.summary.as_str() } else { "Notification" }, "text": if show { n.body.as_str() } else { "" }, "urgent": false, "buttons": [], "time": Some(n.at).filter(|at| *at > 0) })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_has_no_more_of_a_notification_than_settings_says() {
        let all = [Note { app: "Messages".into(), summary: "Anna".into(), body: "The code is 4417".into(), at: 5 }];
        assert_eq!(told(&all, "show")[0]["text"], "The code is 4417");
        let app = told(&all, "app").to_string();
        assert!(app.contains("Messages") && !app.contains("Anna") && !app.contains("4417"));
        for hidden in ["hide", "", "else"] {
            assert_eq!(told(&all, hidden), json!([]));
        }
    }
}
