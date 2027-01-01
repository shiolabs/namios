//! `nami desktop`: Control Center actions over the desktop's socket, one JSON line each way.
//! Request `{"do": "volume", "percent": 40}`; reply `{"ok": {...}}` or `{"error": {"code", "message"}}`.
//! Each action runs the same code as its Control Center control.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::App;
use serde_json::{Value, json};

use crate::{controls, focus, niri, notifications, power, settings};

/// Screenshots to take silently. Entries expire after 10 s: niri's event arrives separately.
static QUIET_SHOTS: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

pub fn quiet_shot(path: Option<&str>) -> bool {
    let Some(path) = path else { return false };
    QUIET_SHOTS.lock().is_ok_and(|mut q| {
        q.retain(|(_, at)| at.elapsed() < Duration::from_secs(10));
        q.iter().any(|(p, _)| p == path)
    })
}

pub fn send(mut reply: UnixStream, answer: Value) {
    let _ = reply.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = reply.write_all(format!("{answer}\n").as_bytes());
}

fn ok(v: Value) -> Value {
    json!({ "ok": v })
}

/// By name, in base64.
fn pictures(sent: &Value) -> crate::component_files::Pictures {
    use base64::Engine as _;
    std::sync::Arc::new(sent.as_object().into_iter().flatten().filter_map(|(name, b)| Some((name.clone(), base64::engine::general_purpose::STANDARD.decode(b.as_str()?).ok()?))).collect())
}

pub fn error(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": { "code": code, "message": message.into() } })
}

fn later(reply: UnixStream, work: impl FnOnce() -> Value + Send + 'static) {
    std::thread::spawn(move || send(reply, work()));
}

fn run(program: &str, args: &[&str]) -> String {
    crate::bounded::text(program, args, Duration::from_secs(5))
}

pub fn answer(line: &str, reply: UnixStream, cx: &mut App) {
    let Ok(asked) = serde_json::from_str::<Value>(line) else {
        return send(reply, error("invalid_args", "The request isn't JSON."));
    };
    let what = asked["do"].as_str().unwrap_or_default();
    match what {
        "status" => status(reply, cx),
        "volume" => volume(&asked, reply, cx),
        "output" => output(&asked, reply),
        "brightness" => brightness(&asked, reply),
        "wifi" => wifi(&asked, reply),
        "wifi-connect" => wifi_connect(&asked, reply),
        "bluetooth" => bluetooth(&asked, reply),
        "dnd" => dnd(&asked, reply, cx),
        "look" => look(&asked, reply, cx),
        "night" => night(&asked, reply, cx),
        "wallpaper" => wallpaper(&asked, reply, cx),
        "settings" => {
            let page = asked["page"].as_str().unwrap_or_default();
            niri::open_settings(page);
            send(reply, ok(json!({ "page": page })));
        }
        "screenshot" => screenshot(&asked, reply),
        "windows" => later(reply, || ok(windows_now())),
        "window-focus" | "window-close" => window(what == "window-focus", &asked, reply),
        "notify" => {
            let title = asked["title"].as_str().unwrap_or_default().to_string();
            if title.is_empty() {
                return send(reply, error("invalid_args", "A notification needs a title."));
            }
            let body = asked["body"].as_str().unwrap_or_default().to_string();
            let app = asked["app"].as_str().filter(|a| !a.is_empty()).unwrap_or("Terminal").to_string();
            notifications::post(&app, title.clone(), body.clone(), None, cx);
            send(reply, ok(json!({ "app": app, "title": title, "body": body })));
        }
        "show" => crate::component_panel::show(asked["view"].as_str().unwrap_or_default(), pictures(&asked["pictures"]), asked["app"].as_str().filter(|a| !a.is_empty()).unwrap_or("Terminal"), asked["live"] == true, reply, cx),
        "build" => {
            niri::open_settings("desktop");
            send(reply, ok(json!({ "page": "appearance" })));
        }
        "peek" => {
            crate::corners::peek(cx);
            send(reply, ok(json!({})));
        }
        "draft" => crate::draft::show(&asked, reply, cx),
        "use" => use_one(&asked, reply, cx),
        "allow" => {
            let on = cx.global::<settings::Now>().0.read(cx).components.clone();
            let name = asked["component"].as_str().map(String::from);
            later(reply, move || allow(name.as_deref(), &on));
        }
        "lock" => {
            power::lock();
            later(reply, || if power::wait_locked() { ok(json!({ "locked": true })) } else { error("failed", "The screen didn't lock.") });
        }
        "" => send(reply, error("invalid_args", "The request says nothing to do.")),
        other => send(reply, error("invalid_args", format!("The desktop doesn't know \"{other}\"; a newer nami may be needed (restart the desktop after an update)."))),
    }
}

/// The components as read, and as written after that: another is turned on before the file is read again.
static WROTE: Mutex<Option<(Vec<String>, Vec<String>, Instant)>> = Mutex::new(None);
/// The file is read each second.
const UNREAD: Duration = Duration::from_secs(5);

fn turned(read: &[String], wrote: Option<(&[String], &[String])>, id: &str, off: bool) -> Vec<String> {
    let mut on = wrote.filter(|(had, _)| *had == read).map_or(read, |(_, now)| now).to_vec();
    on.retain(|o| o != id);
    if !off {
        // (Of several Docks, the first stands.)
        on.insert(0, id.to_string());
    }
    on
}

/// Turns on a component, a style or a theme that's in the person's folder, or off again.
fn use_one(asked: &Value, reply: UnixStream, cx: &mut App) {
    use crate::component_files;
    let off = asked["off"] == true;
    let said = |k: &str| asked[k].as_str().map(String::from);
    let (component, design, theme) = (said("component"), said("style").or_else(|| said("design")), said("theme"));
    let now = cx.global::<settings::Now>().0.read(cx).clone();
    let mut ask = Vec::new();
    let say = |key: &str, id: &str| {
        let path = ["namios", "appearance", key];
        if off { settings::unset(&path) } else { settings::set(&path, json!(id)) }
    };
    if let Some(id) = &component {
        let all = component_files::all();
        let found = all.iter().find(|c| c.id == *id);
        if !off && found.is_none() {
            return send(reply, error("not_found", format!("No component called \"{id}\".")));
        }
        let mut wrote = WROTE.lock().unwrap_or_else(|e| e.into_inner());
        let on = turned(&now.components, wrote.as_ref().filter(|w| w.2.elapsed() < UNREAD).map(|w| (&w.0[..], &w.1[..])), id, off);
        settings::set(&["namios", "components"], json!(on));
        *wrote = Some((now.components.clone(), on, Instant::now()));
        drop(wrote);
        let program = found.and_then(|c| c.program.as_ref());
        if let Some(a) = program.map(|p| &p.access).filter(|a| !off && !component_files::is_allowed(id, a)) {
            ask = a.said();
        }
        crate::widget_layout::know(&all);
        crate::widgets::of_component(id, program.and_then(|p| p.widget).filter(|_| !off), cx);
    }
    // Only the one in use is turned off.
    if let Some(id) = design.as_ref().filter(|id| !off || now.design.as_ref() == Some(*id)) {
        settings::unset(&["namios", "appearance", "design"]);
        say("style", id);
    }
    if let Some(id) = theme.as_ref().filter(|id| !off || now.theme.as_ref() == Some(*id)) {
        // A theme brings its own accent.
        settings::unset(&["namios", "appearance", "accent"]);
        say("theme", id);
    }
    send(reply, ok(json!({ "off": off, "component": component, "style": design, "theme": theme, "ask": ask })));
}

/// Allows a component what it asks for, or says which of those that are on ask. (Who may, nami says.)
fn allow(name: Option<&str>, on: &[String]) -> Value {
    use crate::component_files;
    let all = component_files::all();
    let Some(name) = name else {
        let ask: Vec<Value> = all.iter().filter(|c| c.on(on)).filter_map(|c| {
            let a = &c.program.as_ref()?.access;
            (!component_files::is_allowed(&c.id, a)).then(|| json!({ "component": c.id, "name": c.name, "access": a.said() }))
        }).collect();
        return ok(json!({ "ask": ask }));
    };
    let Some(c) = all.into_iter().find(|c| c.id == name) else {
        return error("not_found", format!("No component called \"{name}\"."));
    };
    let access = c.program.map(|p| p.access).unwrap_or_default();
    match component_files::allow(&c.id, &access) {
        Ok(()) => ok(json!({ "component": c.id, "name": c.name, "access": access.said() })),
        Err(e) => error("failed", format!("The access couldn't be saved: {e}")),
    }
}

fn dnd_now(cx: &App) -> Value {
    let s = cx.global::<settings::Now>().0.read(cx);
    match focus::current(s) {
        Some(f) => json!({
            "on": true,
            "until": f.until.map(focus::write_time),
            "sleep": f.kind == focus::Kind::Sleep,
            "quiet_hours": f.hours,
        }),
        None => json!({ "on": false, "until": null, "sleep": false, "quiet_hours": false }),
    }
}

fn appearance_now(s: &settings::Settings, dark: bool) -> Value {
    json!({ "look": s.look.clone().unwrap_or_else(|| if dark { "dark".into() } else { "light".into() }), "dark": dark, "wallpaper": crate::wall::plain(&s.wallpaper).0, "effect": crate::wall::plain(&s.wallpaper).1.unwrap_or("none") })
}

fn night_now(s: &settings::Settings) -> Value {
    json!({ "when": s.night, "warmth": s.night_warmth })
}

fn sound_of(now: &controls::Now) -> Value {
    let device = |d: &controls::Device| json!({ "id": d.id, "name": d.name, "default": d.on });
    json!({
        "volume": now.sound.percent,
        "muted": now.sound.muted,
        "output": now.outputs.iter().find(|d| d.on).map(device),
        "outputs": now.outputs.iter().map(device).collect::<Vec<_>>(),
        "microphone": { "volume": now.mic.percent, "muted": now.mic.muted },
    })
}

fn wifi_of(now: &controls::Now, with_networks: bool) -> Value {
    let mut v = json!({ "available": now.wifi_there, "on": now.wifi_on && !now.networking_off, "network": now.wifi_name });
    if with_networks {
        v["networks"] = now
            .networks
            .iter()
            .map(|n| json!({ "name": n.name, "connected": n.on, "signal": n.strength, "secure": n.locked, "known": now.known.contains(&n.name) }))
            .collect();
    }
    v
}

fn bluetooth_of(now: &controls::Now) -> Value {
    json!({
        "available": now.bluetooth_there,
        "on": now.bluetooth_on,
        "devices": now.paired.iter().map(|d| json!({ "id": d.id, "name": d.name, "connected": d.on })).collect::<Vec<_>>(),
    })
}

fn brightness_of(lights: &[crate::screen_light::Level]) -> Value {
    lights.iter().map(|l| json!({ "screen": l.screen, "name": l.name, "percent": l.percent })).collect()
}

fn status(reply: UnixStream, cx: &mut App) {
    let s = cx.global::<settings::Now>().0.read(cx).clone();
    let dnd = dnd_now(cx);
    later(reply, move || {
        let now = controls::read();
        ok(json!({
            "sound": sound_of(&now),
            "brightness": brightness_of(&now.lights),
            "network": { "wired": now.wired, "off": now.networking_off },
            "wifi": wifi_of(&now, false),
            "bluetooth": bluetooth_of(&now),
            "do_not_disturb": dnd,
            "appearance": appearance_now(&s, now.dark),
            "night_shift": night_now(&s),
            "battery": now.battery.as_ref().map(|b| json!({ "percent": b.percent, "status": b.status })),
            "locked": power::locked(),
            "windows": windows_now(),
        }))
    });
}

fn volume(asked: &Value, reply: UnixStream, cx: &mut App) {
    let percent = asked["percent"].as_u64().map(|p| p.min(u64::from(crate::sound::most())) as u32);
    let muted = match &asked["muted"] {
        Value::Bool(b) => Some(*b),
        Value::String(t) if t == "toggle" => Some(!controls::sound_level().muted),
        _ => None,
    };
    if percent.is_some() || muted.is_some() {
        crate::osd::sound_set(percent, muted, cx);
    }
    later(reply, move || {
        // The tools apply changes with a short delay: poll until the level matches.
        let want = |l: &controls::Level| percent.is_none_or(|p| p == l.percent) && muted.is_none_or(|m| m == l.muted);
        let mut level = controls::sound_level();
        for _ in 0..20 {
            if want(&level) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            level = controls::sound_level();
        }
        ok(json!({ "volume": level.percent, "muted": level.muted }))
    });
}

fn output(asked: &Value, reply: UnixStream) {
    let wanted = asked["device"].as_str().map(str::to_string);
    later(reply, move || {
        let list = || {
            let mut now = controls::Now::default();
            now.sound = controls::sound_level();
            let status = run("wpctl", &["status"]);
            now.outputs = controls::devices_in(&status, "Sinks:");
            now
        };
        if let Some(w) = wanted {
            let now = list();
            let lower = w.to_lowercase();
            let Some(d) = now.outputs.iter().find(|d| d.id == w).or_else(|| now.outputs.iter().find(|d| d.name.to_lowercase() == lower)).or_else(|| now.outputs.iter().find(|d| d.name.to_lowercase().contains(&lower))) else {
                return error("not_found", format!("No sound output called \"{w}\". `nami desktop output` lists them."));
            };
            if !crate::sound::choose(&d.id) {
                return error("failed", format!("\"{}\" couldn't be turned on. Try again.", d.name));
            }
            crate::system::sound_changed();
        }
        ok(sound_of(&list()))
    });
}

fn brightness(asked: &Value, reply: UnixStream) {
    let percent = asked["percent"].as_u64().map(|p| p.clamp(1, 100) as u32);
    let screen = asked["screen"].as_str().map(str::to_string);
    later(reply, move || {
        let screens = niri::screens();
        let lights = crate::screen_light::read(&screens);
        if lights.is_empty() {
            return error("unsupported", "No screen here can have its brightness set.");
        }
        let Some(percent) = percent else { return ok(brightness_of(&lights)) };
        let chosen: Vec<_> = lights.iter().filter(|l| screen.as_ref().is_none_or(|s| &l.screen == s || l.name.eq_ignore_ascii_case(s))).cloned().collect();
        if chosen.is_empty() {
            return error("not_found", format!("No screen called \"{}\". `nami desktop brightness` lists them.", screen.unwrap_or_default()));
        }
        for mut l in chosen {
            l.percent = percent;
            crate::screen_light::apply(&l);
        }
        crate::screen_light::forget();
        ok(brightness_of(&crate::screen_light::read(&screens)))
    });
}

fn wifi(asked: &Value, reply: UnixStream) {
    let on = asked["on"].as_bool();
    let list = asked["list"].as_bool().unwrap_or(false);
    later(reply, move || {
        let mut now = controls::read();
        if !now.wifi_there {
            return error("unsupported", "This computer has no Wi-Fi.");
        }
        if let Some(on) = on {
            // If networking is off entirely, turning Wi-Fi on re-enables it.
            if on && now.networking_off {
                run("nmcli", &["networking", "on"]);
            }
            run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]);
            controls::freshen();
            for _ in 0..30 {
                now = controls::read();
                if now.wifi_on == on {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        if list && now.wifi_on {
            run("nmcli", &["device", "wifi", "rescan"]);
            std::thread::sleep(Duration::from_secs(2));
            now = controls::read();
        }
        ok(wifi_of(&now, list))
    });
}

fn wifi_connect(asked: &Value, reply: UnixStream) {
    let Some(network) = asked["network"].as_str().filter(|n| !n.is_empty()).map(str::to_string) else {
        return send(reply, error("invalid_args", "Name the network."));
    };
    let password = asked["password"].as_str().map(str::to_string);
    later(reply, move || {
        let now = controls::read();
        if !now.wifi_there {
            return error("unsupported", "This computer has no Wi-Fi.");
        }
        match crate::wifi::join(&network, password.as_deref()) {
            Ok(()) => ok(wifi_of(&controls::read(), false)),
            Err(crate::wifi::Refused::Password) if password.is_none() => error("needs_input", format!("{network} needs a password: give it with --password-stdin.")),
            Err(crate::wifi::Refused::Password) => error("denied", crate::wifi::Refused::Password.say(&network)),
            Err(why) if !now.networks.iter().any(|n| n.name == network) => error("not_found", format!("{} No network called {network} is in range.", why.say(&network))),
            Err(why) => error("network", why.say(&network)),
        }
    });
}

fn bluetooth(asked: &Value, reply: UnixStream) {
    let on = asked["on"].as_bool();
    later(reply, move || {
        let mut now = controls::read();
        if !now.bluetooth_there {
            return error("unsupported", "This computer has no Bluetooth.");
        }
        if let Some(on) = on {
            run("bluetoothctl", &["power", if on { "on" } else { "off" }]);
            for _ in 0..20 {
                now = controls::read();
                if now.bluetooth_on == on {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        ok(bluetooth_of(&now))
    });
}

fn dnd(asked: &Value, reply: UnixStream, cx: &mut App) {
    if let Some(on) = asked["on"].as_bool() {
        let now = focus::seconds_now();
        let until = match (asked["minutes"].as_u64(), asked["until"].as_str()) {
            (Some(m), _) => Some(now + (m as i64) * 60),
            (None, Some("evening")) => focus::until_of(focus::Choice::Evening, now),
            (None, Some("tomorrow")) => focus::until_of(focus::Choice::Tomorrow, now),
            (None, Some("sleep")) => focus::until_of(focus::Choice::Sleep, now),
            (None, Some(other)) => match focus::read_time(other) {
                Some(at) if at > now => Some(at),
                _ => return send(reply, error("invalid_args", format!("\"{other}\" isn't a time to come: give minutes, evening, tomorrow, or a time like 2026-11-19 18:00."))),
            },
            (None, None) => None,
        };
        focus::set_until(on, until, asked["until"].as_str() == Some("sleep"), cx);
    }
    send(reply, ok(dnd_now(cx)));
}

fn look(asked: &Value, reply: UnixStream, cx: &mut App) {
    let s = cx.global::<settings::Now>().0.clone();
    if let Some(look) = asked["look"].as_str() {
        match look {
            "light" | "dark" => controls::set_dark(look == "dark"),
            // Follows the sun: `running` applies it.
            "auto" => {}
            other => return send(reply, error("invalid_args", format!("\"{other}\" isn't a look: light, dark or auto."))),
        }
        settings::set(&["namios", "appearance", "look"], json!(look));
        s.update(cx, |s, cx| {
            s.look = Some(look.to_string());
            cx.notify();
        });
    }
    let snapshot = s.read(cx).clone();
    later(reply, move || {
        // dconf reflects the write after a short delay.
        let mut dark = false;
        for _ in 0..20 {
            dark = run("dconf", &["read", "/org/gnome/desktop/interface/color-scheme"]).contains("dark");
            if snapshot.look.as_deref().is_none_or(|l| l == "auto" || (l == "dark") == dark) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        ok(appearance_now(&snapshot, dark))
    });
}

fn night(asked: &Value, reply: UnixStream, cx: &mut App) {
    let s = cx.global::<settings::Now>().0.clone();
    if let Some(when) = asked["when"].as_str() {
        if !matches!(when, "off" | "always" | "sunset") {
            return send(reply, error("invalid_args", format!("\"{when}\" isn't a Night Light setting. Use off, always or sunset.")));
        }
        settings::set(&["namios", "night", "when"], json!(when));
        s.update(cx, |s, cx| {
            s.night = when.to_string();
            crate::running::follow(s);
            cx.notify();
        });
    }
    if let Some(kelvin) = asked["warmth"].as_u64() {
        let kelvin = (kelvin as u32).clamp(settings::WARMEST, settings::LEAST_WARM);
        settings::set(&["namios", "night", "warmth"], json!(kelvin));
        s.update(cx, |s, cx| {
            s.night_warmth = kelvin;
            crate::running::follow(s);
            cx.notify();
        });
    }
    send(reply, ok(night_now(s.read(cx))));
}

fn wallpaper(asked: &Value, reply: UnixStream, cx: &mut App) {
    let s = cx.global::<settings::Now>().0.clone();
    if let Some(path) = asked["path"].as_str() {
        if !path.starts_with('/') || !std::path::Path::new(path).is_file() {
            return send(reply, error("not_found", format!("No picture at {path}.")));
        }
        settings::set(&["namios", "appearance", "wallpaper"], json!(path));
        s.update(cx, |s, cx| {
            let effect = crate::wall::plain(&s.wallpaper).1;
            s.wallpaper = crate::wall::with_effect(&crate::wall::named(path), effect);
            cx.notify();
        });
    }
    let snapshot = s.read(cx).clone();
    let dark = crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    send(reply, ok(appearance_now(&snapshot, dark)));
}

fn screenshot(asked: &Value, reply: UnixStream) {
    let Some(path) = asked["path"].as_str().filter(|p| p.starts_with('/')).map(str::to_string) else {
        return send(reply, error("invalid_args", "A screenshot needs a full path to write to."));
    };
    let window = asked["window"].as_u64();
    let pointer = asked["pointer"].as_bool().unwrap_or(false);
    later(reply, move || {
        let _ = std::fs::remove_file(&path);
        if let Ok(mut q) = QUIET_SHOTS.lock() {
            q.push((path.clone(), std::time::Instant::now()));
        }
        let action = match window {
            Some(id) => json!({ "ScreenshotWindow": { "id": id, "write_to_disk": true, "show_pointer": pointer, "path": path } }),
            None => json!({ "ScreenshotScreen": { "write_to_disk": true, "show_pointer": pointer, "path": path } }),
        };
        let answer = niri::ask(&json!({ "Action": action }));
        if answer.as_ref().is_none_or(|a| a.get("Ok").is_none()) {
            return error("failed", format!("niri didn't take the screenshot: {}", answer.map(|a| a.to_string()).unwrap_or_default()));
        }
        // niri writes the file shortly after: wait for the IEND chunk.
        for _ in 0..100 {
            if std::fs::read(&path).is_ok_and(|b| b.len() > 8 && b.ends_with(&[0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82])) {
                return ok(json!({ "path": path }));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        error("failed", format!("The screenshot wasn't written to {path}."))
    });
}

fn windows_now() -> Value {
    let workspaces = niri::ask(&json!("Workspaces")).map(|mut a| a["Ok"]["Workspaces"].take()).unwrap_or_default();
    let workspace_of = |id: &Value| workspaces.as_array().into_iter().flatten().find(|w| &w["id"] == id).map(|w| json!({ "index": w["idx"], "screen": w["output"] }));
    niri::windows()
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            json!({
                "id": w["id"],
                "app_id": w["app_id"],
                "title": w["title"],
                "pid": w["pid"],
                "focused": w["is_focused"].as_bool().unwrap_or(false),
                "floating": w["is_floating"].as_bool().unwrap_or(false),
                "workspace": workspace_of(&w["workspace_id"]),
            })
        })
        .collect()
}

/// By id, or the first whose app id or title contains the words.
fn find_window(windows: &Value, wanted: &str) -> Option<Value> {
    let list = windows.as_array()?;
    if let Ok(id) = wanted.parse::<u64>() {
        if let Some(w) = list.iter().find(|w| w["id"].as_u64() == Some(id)) {
            return Some(w.clone());
        }
    }
    let lower = wanted.to_lowercase();
    let has = |w: &&Value, key: &str| w[key].as_str().is_some_and(|t| t.to_lowercase() == lower);
    let holds = |w: &&Value, key: &str| w[key].as_str().is_some_and(|t| t.to_lowercase().contains(&lower));
    list.iter().find(|w| has(w, "app_id")).or_else(|| list.iter().find(|w| holds(w, "app_id") || holds(w, "title"))).cloned()
}

fn window(focus: bool, asked: &Value, reply: UnixStream) {
    let wanted = asked["window"].as_str().unwrap_or_default().to_string();
    later(reply, move || {
        let windows = windows_now();
        let Some(w) = find_window(&windows, &wanted) else {
            return error("not_found", format!("No window matches \"{wanted}\". `nami desktop windows` lists them."));
        };
        let Some(id) = w["id"].as_u64() else { return error("failed", "That window has no id.") };
        if focus {
            niri::ask(&json!({ "Action": { "FocusWindow": { "id": id } } }));
        } else {
            niri::ask(&json!({ "Action": { "CloseWindow": { "id": id } } }));
        }
        ok(w)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_turned_on_at_once_are_both_on() {
        let l = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let first = turned(&l(&["a"]), None, "b", false);
        assert_eq!(first, l(&["b", "a"]));
        // The file isn't read yet, then it is.
        assert_eq!(turned(&l(&["a"]), Some((&l(&["a"]), &first)), "c", false), l(&["c", "b", "a"]));
        assert_eq!(turned(&l(&["b"]), Some((&l(&["a"]), &first)), "c", false), l(&["c", "b"]));
        assert_eq!(turned(&l(&["a"]), Some((&l(&["a"]), &first)), "a", true), l(&["b"]));
    }

    #[test]
    fn windows_found_by_id_app_or_title() {
        let windows = json!([
            { "id": 4, "app_id": "org.gnome.Nautilus", "title": "Home" },
            { "id": 7, "app_id": "firefox", "title": "nami — Mozilla Firefox" },
        ]);
        assert_eq!(find_window(&windows, "7").unwrap()["id"], 7);
        assert_eq!(find_window(&windows, "Firefox").unwrap()["id"], 7);
        assert_eq!(find_window(&windows, "nautilus").unwrap()["id"], 4);
        assert_eq!(find_window(&windows, "home").unwrap()["id"], 4);
        assert!(find_window(&windows, "steam").is_none());
    }

    #[test]
    fn answers_are_one_shape() {
        assert_eq!(ok(json!(1)), json!({ "ok": 1 }));
        assert_eq!(error("not_found", "No."), json!({ "error": { "code": "not_found", "message": "No." } }));
    }
}
