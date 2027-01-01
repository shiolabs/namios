//! What components have of the desktop (`from desktop import windows`): its values, given on as they
//! change (`component_desktop`), and its actions. The language's `DESKTOP` lists them.

use std::path::PathBuf;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use gpui::{App, Entity};
use serde_json::{Value, json};

use crate::apps::{self, Apps};
use crate::component_desktop::{self, pictures, set};
use crate::component_windows;
use crate::settings::Settings;
use crate::state::State;
use crate::{controls, dock, island, meters, niri, notifications, system};

/// What plays has this picture.
static ART: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The files that are pictures of notifications: a component reads no others.
static PICTURED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The pages of Settings a component can open.
const PAGES: [&str; 7] = ["appearance", "bluetooth", "keyboard", "network", "notifications", "power", "sound"];

/// Read by asking a program or a file, so only while a component wants one, and after it changed one.
const READ: [&str; 14] = ["battery.apps", "battery.modes", "battery.status", "sound.inputs", "sound.outputs", "wifi.networks", "bluetooth.available", "wifi.available", "bluetooth.devices", "bluetooth.on", "brightness.level", "wifi.network", "wifi.on", "apps.all"];
const EVERY: Duration = Duration::from_secs(5);

/// Whether they're being read, and whether to read them at once.
static READING: Mutex<(bool, bool)> = Mutex::new((false, false));
static AGAIN: Condvar = Condvar::new();

fn read_again() {
    if let Ok(mut r) = READING.lock() {
        r.1 = true;
        AGAIN.notify_all();
    }
}

fn read(name: &str) {
    if name == component_windows::NAME {
        component_windows::begin();
    }
    if !READ.contains(&name) {
        return;
    }
    let Ok(mut r) = READING.lock() else { return };
    r.1 = true;
    AGAIN.notify_all();
    if std::mem::replace(&mut r.0, true) {
        return;
    }
    std::thread::spawn(|| {
        loop {
            if component_desktop::is_wanted(&["battery.apps", "battery.modes", "battery.status"]) {
                controls::tell_read("battery");
            }
            if component_desktop::is_wanted(&["sound.inputs", "sound.outputs"]) {
                controls::tell_read("sound");
            }
            if component_desktop::is_wanted(&["wifi.networks"]) {
                controls::tell_read("wifi");
            }
            let wants = |of: &str| component_desktop::is_wanted(&READ.iter().filter(|n| n.starts_with(of)).copied().collect::<Vec<_>>());
            if let Ok(mut r) = READING.lock() {
                // (Asked under the lock: one that begins to want it in between starts it again.)
                if !component_desktop::is_wanted(&READ) {
                    r.0 = false;
                    return;
                }
                r.1 = false;
            }
            if wants("bluetooth.") {
                let (there, on, devices) = controls::bluetooth_now();
                set("bluetooth.available", there.to_string());
                set("bluetooth.on", on.to_string());
                set("bluetooth.devices", Value::from(devices.into_iter().map(|(name, connected)| json!({ "name": name, "connected": connected })).collect::<Vec<_>>()).to_string());
            }
            if wants("wifi.") && !component_desktop::is_open("network") {
                let (there, on, network) = controls::wifi_now();
                set("wifi.available", there.to_string());
                set("wifi.on", on.to_string());
                set("wifi.network", network.unwrap_or_default());
            }
            if wants("brightness.") {
                set("brightness.level", controls::brightness_now().map(|p| p.to_string()).unwrap_or_default());
            }
            if wants("apps.") {
                let mut all: Vec<_> = apps::known().into_iter().map(|a| (a.name.to_lowercase(), json!({ "id": a.id, "name": a.name, "icon": format!("app:{}", a.id) }))).collect();
                all.sort_by(|a, b| a.0.cmp(&b.0));
                set("apps.all", Value::from(all.into_iter().map(|a| a.1).collect::<Vec<_>>()).to_string());
            }
            if let Ok(r) = READING.lock() {
                drop(AGAIN.wait_timeout_while(r, EVERY, |r| !r.1));
            }
        }
    });
}

fn notes(notes: &notifications::Notes) {
    if let Ok(mut all) = PICTURED.lock() {
        *all = notes.pictures();
    }
    set("notifications.all", notes.told(false).to_string());
    set("notifications.new", notes.told(true).to_string());
}

pub fn start(state: &Entity<State>, settings: &Entity<Settings>, cx: &mut App) {
    pictures(|name| match name.split_once(':')? {
        ("app", id) => apps::icon_of(id),
        ("clip", id) => crate::clipboard::file(id),
        ("window", name) => component_windows::file(name),
        ("media", _) => ART.lock().ok()?.clone(),
        ("note", path) => Some(PathBuf::from(path)).filter(|p| PICTURED.lock().is_ok_and(|all| all.contains(p))),
        _ => None,
    });
    for (name, first) in [("bluetooth.available", "false"), ("wifi.available", "false"), ("bluetooth.devices", "[]"), ("bluetooth.on", "false"), ("brightness.level", ""), ("wifi.network", ""), ("wifi.on", "false"), ("apps.all", "[]"), ("processor.history", "[]"), ("memory.history", "[]"), (component_windows::NAME, "[]"), ("battery.apps", "[]"), ("battery.modes", "[]"), ("battery.status", ""), ("sound.inputs", "[]"), ("sound.outputs", "[]"), ("wifi.networks", "[]")] {
        set(name, first.into());
    }
    component_desktop::wanted(read);
    let known = std::rc::Rc::new(std::cell::RefCell::new(Apps::default()));
    tell(state, settings, &mut known.borrow_mut(), cx);
    let (with, apps) = (settings.clone(), known.clone());
    cx.observe(state, move |state, cx| tell(&state, &with, &mut apps.borrow_mut(), cx)).detach();
    let with = state.clone();
    cx.observe(settings, move |settings, cx| tell(&with, &settings, &mut known.borrow_mut(), cx)).detach();
    set("media.now", String::new());
    if let Some(island) = island::entity(cx) {
        cx.observe(&island, |_, cx| media(cx)).detach();
        let recorded = cx.global::<crate::capture::Shared>().0.clone();
        cx.observe(&recorded, |_, cx| media(cx)).detach();
        media(cx);
    }
    for closed in ["search.results", "switcher.apps", "switcher.windows", "apps.found", "calendar.days", "calendar.events", "calendar.weekdays", "island.activities", "clipboard.history", "emoji.found", "emoji.groups", "shortcuts.all"] {
        set(closed, "[]".into());
    }
    for empty in ["search.text", "apps.typed", "calendar.month", "level.now", "timer.now", "clipboard.typed", "emoji.typed", "shortcuts.typed"] {
        set(empty, String::new());
    }
    crate::power::tell();
    set("notifications.all", "[]".into());
    set("notifications.new", "[]".into());
    if let Some(all) = cx.try_global::<notifications::Shared>().map(|n| n.0.clone()) {
        cx.observe(&all, |all, cx| notes(all.read(cx))).detach();
        notes(all.read(cx));
    }
}

fn tell(state: &Entity<State>, settings: &Entity<Settings>, known: &mut Apps, cx: &App) {
    let state = state.read(cx);
    set("appearance.dark", crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed).to_string());
    set("notifications.silent", crate::focus::current(settings.read(cx)).is_some().to_string());
    set("notifications.modes", crate::focus::told(settings.read(cx)).to_string());
    set("dock.apps", dock::told(&settings.read(cx).dock.pinned, state, known).to_string());
    let all = windows(state, known);
    set("windows.all", all.to_string());
    component_windows::follow(&all);
    let workspaces: Vec<Value> = state.workspaces.iter().map(|w| json!({ "id": w.id.to_string(), "number": w.index, "shown": w.active, "screen": w.output })).collect();
    set("workspaces.all", Value::from(workspaces).to_string());
    set("battery.level", state.battery.map(|b| b.percent.to_string()).unwrap_or_default());
    set("battery.charging", state.battery.is_some_and(|b| b.charging).to_string());
    set("sound.level", state.sound.map(|s| s.percent.to_string()).unwrap_or_default());
    set("sound.muted", state.sound.is_some_and(|s| s.muted).to_string());
    set("network.kind", match state.online {
        system::Online::Wired => "wired",
        system::Online::Wireless => "wireless",
        system::Online::No => "",
    }.into());
}

/// Last used first.
fn windows(state: &State, known: &mut Apps) -> Value {
    let mut all: Vec<_> = state.windows.iter().filter(|w| !w.hidden).collect();
    all.sort_by(|a, b| b.used.total_cmp(&a.used));
    all.into_iter().map(|w| {
        let id = apps::app_of_window(&w.app_id, &w.title);
        let name = known.find(id).map_or_else(|| id.to_string(), |a| a.name.clone());
        json!({ "id": w.id.to_string(), "app": name, "title": w.title, "icon": format!("app:{id}"), "focused": state.focused == Some(w.id), "minimized": w.minimized, "workspace": w.workspace.map(|w| w.to_string()) })
    }).collect()
}

/// What plays, and the rest the island has.
fn media(cx: &App) {
    let now = island::playing(cx);
    let art = now.as_ref().and_then(|p| p.art.clone());
    let name = art.as_ref().map(|a| {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        a.hash(&mut hash);
        // (Another picture is another name, as a view keeps what it has read.)
        format!("media:{}", hash.finish())
    });
    if let Ok(mut at) = ART.lock() {
        *at = art;
    }
    island::told::tell(name.as_deref(), cx);
    set("media.now", now.map(|p| json!({ "title": p.title, "app": p.app, "playing": p.going, "artist": Some(p.artist).filter(|a| !a.is_empty()), "art": name }).to_string()).unwrap_or_default());
}

/// `at`: the press, which a panel opens under, and whether it was the pointer's.
pub fn act(what: &str, args: &[String], at: (Option<f32>, bool), state: &Entity<State>, cx: &mut App) {
    let arg = args.first().map_or("", |a| a);
    let id = arg.parse::<u64>().ok();
    let play = |how: &str| drop(crate::bounded::go(std::process::Command::new("playerctl").arg(how)));
    match what {
        "keyboard.next-layout" => niri::next_layout(),
        "processor.show" => meters::toggle(meters::Meter::Processor, at.0, at.1, cx),
        "memory.show" => meters::toggle(meters::Meter::Memory, at.0, at.1, cx),
        "dock.open" => dock::open_app(arg, state.read(cx)),
        "search.open" => crate::launcher::open_told(arg, cx),
        "switcher.open" => crate::switcher::open_told(arg, cx),
        "apps.open" => {
            if !crate::all_apps::open_told(arg, cx) {
                dock::open_app(arg, state.read(cx));
            }
        }
        "calendar.move" | "calendar.pick" | "calendar.today" => crate::calendar::told(what, arg, cx),
        "island.press" | "timer.add" | "timer.pause" | "timer.start" | "timer.stop" => island::told::act(what, arg, at.0, cx),
        "appearance.set-dark" => {
            controls::set_dark(arg == "true");
            crate::settings::set(&["namios", "appearance", "look"], json!(if arg == "true" { "dark" } else { "light" }));
        }
        "bluetooth.turn" | "wifi.turn" => {
            let (what, on) = (what.to_string(), arg == "true");
            std::thread::spawn(move || {
                if what == "wifi.turn" { controls::turn_wifi(on) } else { controls::turn_bluetooth(on) }
                read_again();
            });
        }
        "brightness.set" => if let Ok(percent) = arg.parse::<f64>() {
            controls::set_brightness(percent.clamp(1., 100.).round() as u32);
            set("brightness.level", percent.clamp(1., 100.).round().to_string());
        },
        "notifications.silence" => crate::focus::set((arg == "true").then_some(crate::focus::Choice::On), cx),
        "session.lock" => crate::power::lock(),
        "session.sleep" => crate::power::run(1),
        "session.show" => crate::power::toggle(cx),
        "battery.choose-mode" | "sound.choose" | "wifi.join" => {
            controls::told(what, arg, at, cx);
            read_again();
        }
        "notifications.choose-mode" => crate::focus::choose(arg, cx),
        "session.choose" => crate::power::choose(arg, cx),
        "settings.show" => if PAGES.contains(&arg) { niri::open_settings(arg) },
        "clipboard.clear" | "clipboard.pick" | "clipboard.remove" => crate::clipboard::told(what, arg, cx),
        "shortcuts.run" => crate::keys::told(arg, cx),
        "emoji.move" | "emoji.pick" | "emoji.show" => crate::emoji::told(what, arg, cx),
        "wifi.show" => controls::menu(controls::Menu::Network, at.0, at.1, cx),
        "windows.minimize" => if let Some(id) = id { niri::act(json!({ "MinimizeWindow": { "id": id } })) },
        "windows.move" => if let (Some(id), Some(to)) = (id, args.get(1).and_then(|w| w.parse::<u64>().ok())) {
            niri::act(json!({ "MoveWindowToWorkspace": { "window_id": id, "reference": { "Id": to }, "focus": false } }));
        },
        "windows.focus" => drop(id.map(niri::focus_window)),
        "windows.close" => drop(id.map(niri::close_window)),
        "workspaces.show" => drop(id.map(niri::focus_workspace)),
        "sound.set" => if let Ok(percent) = arg.parse::<f64>() { controls::set_sound(percent.clamp(0., 100.).round() as u32) },
        "sound.mute" => controls::mute_sound(arg == "true"),
        "media.toggle" => play("play-pause"),
        "media.next" => play("next"),
        "media.previous" => play("previous"),
        "notifications.clear" | "notifications.dismiss" | "notifications.open" | "notifications.press" => {
            let Some(notes) = cx.try_global::<notifications::Shared>().map(|n| n.0.clone()) else { return };
            notes.update(cx, |n, cx| match id {
                _ if what == "notifications.clear" => n.clear(cx),
                Some(id) if what == "notifications.open" => n.open(id as u32, cx),
                Some(id) if what == "notifications.press" => n.press(id as u32, args.get(1).map_or("", |k| k), cx),
                Some(id) => n.dismiss(id as u32, cx),
                None => {}
            });
        }
        _ => {}
    }
}
