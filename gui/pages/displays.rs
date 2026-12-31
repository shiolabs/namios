//! Displays. Changes that can blank a screen are applied to niri only and written to the
//! user's file on Keep, so a bad change reverts by itself. Arrangement is saved immediately.

use gpui::prelude::*;
use gpui::{Context, DispatchPhase, Div, ElementId, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, canvas, div, rgb};
use crate::look::px;
use serde_json::{Value, json};

use super::preferences::{card, choice_popup, row, said_switch, switch};
use super::setup;
use crate::Shell;
use crate::look::Stop;
use crate::look::text;
use crate::ui::{color, pill};

/// The Super+P mode script.
const SCREENS: &str = "/etc/namios/screens";
const SECONDS: u32 = 15;
/// At or beyond this is a mirror's parked copy, out of the pointer's way.
const APART: i32 = 50000;

/// (width, height, refresh in millihertz).
pub type Mode = (u32, u32, u32);

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Screen {
    pub name: String,
    pub about: String,
    pub on: bool,
    pub scale: f64,
    pub x: i32,
    pub y: i32,
    /// niri's terms: "normal", "90", "180", "270", "flipped"...
    pub transform: String,
    /// Logical, after scale and rotation.
    pub width: i32,
    pub height: i32,
    pub modes: Vec<Mode>,
    pub best: Option<Mode>,
    pub current: Option<Mode>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Mode(String, Mode),
    Scale(String, f64),
    On(String, bool),
    Turn(String, String),
    Place(Vec<(String, i32, i32)>),
}

impl Screen {
    pub fn turned(&self) -> bool {
        self.transform.ends_with("90") || self.transform.ends_with("270")
    }
}

/// niri reports "Flipped90" but `niri msg output` takes another form.
fn transform_word(said: &str) -> String {
    let said = said.to_lowercase().replace('_', "");
    match said.strip_prefix("flipped") {
        Some("") => "flipped".into(),
        Some(turn) => format!("flipped-{}", turn.trim_start_matches('-')),
        None => said,
    }
}

/// Pointer start is in window coordinates.
#[derive(Clone)]
pub struct Drag {
    pub name: String,
    from: (f32, f32),
    was: (i32, i32),
    now: (i32, i32),
    fit: f32,
}

pub struct Trying {
    before: Vec<Screen>,
    wanted: Vec<Screen>,
    left: u32,
}

pub fn parse(outputs: &Value) -> Vec<Screen> {
    let mut screens: Vec<Screen> = outputs.as_object().into_iter().flatten().map(|(name, o)| {
        let modes: Vec<Mode> = o["modes"].as_array().into_iter().flatten().filter_map(|m| Some((m["width"].as_u64()? as u32, m["height"].as_u64()? as u32, m["refresh_rate"].as_u64()? as u32))).collect();
        let logical = &o["logical"];
        Screen {
            name: name.clone(),
            about: [&o["make"], &o["model"]].iter().filter_map(|v| v.as_str()).filter(|v| *v != "Unknown").collect::<Vec<_>>().join(" "),
            on: logical.is_object(),
            scale: logical["scale"].as_f64().unwrap_or(1.),
            x: logical["x"].as_i64().unwrap_or(0) as i32,
            y: logical["y"].as_i64().unwrap_or(0) as i32,
            transform: logical["transform"].as_str().map_or_else(|| "normal".to_string(), transform_word),
            width: logical["width"].as_i64().unwrap_or(0) as i32,
            height: logical["height"].as_i64().unwrap_or(0) as i32,
            best: o["modes"].as_array().into_iter().flatten().position(|m| m["is_preferred"] == true).and_then(|i| modes.get(i).copied()),
            current: o["current_mode"].as_u64().and_then(|i| modes.get(i as usize).copied()),
            modes,
        }
    }).collect();
    screens.iter_mut().for_each(resize);
    // niri's order varies between calls.
    screens.sort_by(|a, b| a.name.cmp(&b.name));
    screens
}

pub fn read() -> Vec<Screen> {
    let said = std::process::Command::new("niri").args(["msg", "-j", "outputs"]).output().map(|o| o.stdout).unwrap_or_default();
    parse(&serde_json::from_slice(&said).unwrap_or(Value::Null))
}

/// Native aspect ratio only (others stretch), at least 1024 wide, at most 8.
pub fn sizes(s: &Screen) -> Vec<(u32, u32)> {
    let mut all: Vec<(u32, u32)> = s.modes.iter().map(|m| (m.0, m.1)).collect();
    all.sort_by_key(|(w, h)| std::cmp::Reverse((u64::from(*w) * u64::from(*h), *w)));
    all.dedup();
    let best = s.best.map(|m| (m.0, m.1));
    let current = s.current.map(|m| (m.0, m.1));
    let shape = best.map(|(w, h)| f64::from(w) / f64::from(h.max(1)));
    let same_shape = |w: u32, h: u32| shape.is_none_or(|shape| (f64::from(w) / f64::from(h.max(1)) - shape).abs() < 0.03);
    let keep = |&(w, h): &(u32, u32)| Some((w, h)) == best || Some((w, h)) == current || (w >= 1024 && same_shape(w, h));
    let mut shown: Vec<(u32, u32)> = all.iter().copied().filter(keep).collect();
    if shown.len() < 2 {
        shown = all.iter().copied().filter(|&(w, h)| Some((w, h)) == current || w >= 800).collect();
    }
    while shown.len() > 8 {
        let Some(last) = shown.iter().rposition(|&m| Some(m) != best && Some(m) != current) else { break };
        shown.remove(last);
    }
    shown
}

/// 59.94 and 60 count as one.
pub fn rates(s: &Screen, size: (u32, u32)) -> Vec<u32> {
    let mut all: Vec<u32> = s.modes.iter().filter(|m| (m.0, m.1) == size).map(|m| m.2).collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    all.dedup_by_key(|r| hz(*r));
    all
}

fn hz(millihertz: u32) -> u32 {
    (millihertz + 500) / 1000
}

pub fn mode_at(s: &Screen, size: (u32, u32)) -> Option<Mode> {
    let at_size = |m: &&Mode| (m.0, m.1) == size;
    let now = s.current.map(|m| hz(m.2));
    s.modes.iter().filter(at_size).find(|m| Some(hz(m.2)) == now && Some(**m) == s.current)
        .or_else(|| s.modes.iter().filter(at_size).find(|m| Some(hz(m.2)) == now))
        .or_else(|| s.best.as_ref().filter(|m| (m.0, m.1) == size))
        .or_else(|| s.modes.iter().filter(at_size).max_by_key(|m| m.2))
        .copied()
}

fn mode_text(m: Mode) -> String {
    format!("{}x{}@{:.3}", m.0, m.1, f64::from(m.2) / 1000.)
}

/// Rounded the way niri places it; niri reports it rounded down, which makes neighbours overlap.
fn resize(s: &mut Screen) {
    let Some((w, h, _)) = s.current else { return };
    let (w, h) = if s.turned() { (h, w) } else { (w, h) };
    s.width = (f64::from(w) / s.scale).round() as i32;
    s.height = (f64::from(h) / s.scale).round() as i32;
}

fn in_a_row(screens: &[Screen]) -> bool {
    let mut on = screens.iter().filter(|s| s.on);
    let Some(first) = on.next() else { return true };
    first.x < APART && on.all(|s| s.y == first.y && s.x < APART)
}

pub fn mirrored(screens: &[Screen]) -> bool {
    screens.iter().any(|s| s.on && (s.x >= APART || s.y >= APART))
}

/// The built-in screen, or without one the screen the script picked (`main`).
pub fn this_screen<'a>(screens: &'a [Screen], main: Option<&str>) -> Option<&'a Screen> {
    screens.iter().find(|s| built_in(&s.name)).or_else(|| screens.iter().find(|s| Some(s.name.as_str()) == main))
}

fn built_in(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|own| name.starts_with(own))
}

/// "internal" or "external"; the copied screen is the one not parked at `APART`.
pub fn mirror_of(screens: &[Screen], this: &Screen) -> &'static str {
    let copied = screens.iter().find(|s| s.on && s.x < APART && s.y < APART);
    if mirrored(screens) && copied.is_some_and(|s| s.name != this.name) { "external" } else { "internal" }
}

fn called(s: &Screen) -> String {
    if built_in(&s.name) {
        "Built-in Display".into()
    } else if s.about.is_empty() {
        s.name.clone()
    } else {
        s.about.clone()
    }
}

pub fn plan(screens: &[Screen], change: &Change) -> Vec<Screen> {
    let mut to = screens.to_vec();
    let row = in_a_row(screens);
    let named = |to: &mut Vec<Screen>, name: &str| to.iter().position(|s| s.name == name);
    match change {
        Change::Mode(name, mode) => {
            if let Some(i) = named(&mut to, name) {
                to[i].current = Some(*mode);
                // Keep at least 1024 logical pixels wide.
                if f64::from(mode.0) / to[i].scale < 1024. {
                    to[i].scale = [2., 1.75, 1.5, 1.25].into_iter().find(|s| f64::from(mode.0) / s >= 1024.).unwrap_or(1.);
                }
                resize(&mut to[i]);
            }
        }
        Change::Scale(name, scale) => {
            if let Some(i) = named(&mut to, name) {
                to[i].scale = *scale;
                resize(&mut to[i]);
            }
        }
        Change::On(name, on) => {
            if let Some(i) = named(&mut to, name) {
                to[i].on = *on;
                if *on {
                    to[i].current = to[i].current.or(to[i].best).or(to[i].modes.first().copied());
                    to[i].x = i32::MAX;
                    resize(&mut to[i]);
                }
            }
        }
        Change::Turn(name, turn) => {
            if let Some(i) = named(&mut to, name) {
                to[i].transform = turn.clone();
                resize(&mut to[i]);
            }
        }
        Change::Place(places) => {
            for (name, x, y) in places {
                if let Some(i) = named(&mut to, name) {
                    (to[i].x, to[i].y) = (*x, *y);
                }
            }
            return to;
        }
    }
    if row {
        let mut order: Vec<usize> = (0..to.len()).filter(|i| to[*i].on).collect();
        order.sort_by_key(|i| to[*i].x);
        let mut x = 0;
        for i in order {
            to[i].x = x;
            to[i].y = 0;
            x += to[i].width;
        }
    }
    to
}

/// Screens turned on first, off last, so one is always lit.
pub fn commands(from: &[Screen], to: &[Screen]) -> Vec<Vec<String>> {
    let mut lit = Vec::new();
    let mut set = Vec::new();
    let mut dark = Vec::new();
    let line = |name: &str, what: &[String]| [name.to_string()].into_iter().chain(what.iter().cloned()).collect::<Vec<String>>();
    let moved = to.iter().any(|t| t.on && from.iter().find(|f| f.name == t.name).is_none_or(|f| !f.on || (f.x, f.y) != (t.x, t.y)));
    for t in to {
        let Some(f) = from.iter().find(|f| f.name == t.name) else { continue };
        if t.on && !f.on {
            lit.push(line(&t.name, &["on".into()]));
        }
        if !t.on && f.on {
            dark.push(line(&t.name, &["off".into()]));
        }
        if t.on {
            if let (true, Some(mode)) = (f.on && f.current != t.current, t.current) {
                set.push(line(&t.name, &["mode".into(), mode_text(mode)]));
            }
            if f.on && f.transform != t.transform {
                set.push(line(&t.name, &["transform".into(), t.transform.clone()]));
            }
            // Also on a mode change: otherwise niri picks its own scale.
            if f.on && ((f.scale - t.scale).abs() > 0.001 || f.current != t.current) {
                set.push(line(&t.name, &["scale".into(), t.scale.to_string()]));
            }
        }
    }
    // niri places any screen it isn't told about wherever there's room.
    if moved {
        for t in to.iter().filter(|t| t.on) {
            set.push(line(&t.name, &["position".into(), "set".into(), t.x.to_string(), t.y.to_string()]));
        }
    }
    lit.into_iter().chain(set).chain(dark).collect()
}

pub fn file_after(file: &Value, from: &[Screen], to: &[Screen]) -> Value {
    let mut file = if file.is_object() { file.clone() } else { json!({}) };
    let moved = to.iter().any(|t| t.on && from.iter().find(|f| f.name == t.name).is_none_or(|f| !f.on || (f.x, f.y) != (t.x, t.y)));
    for t in to {
        let Some(f) = from.iter().find(|f| f.name == t.name) else { continue };
        let mut entry = file.get(&t.name).filter(|e| e.is_object()).cloned().unwrap_or_else(|| json!({}));
        if t.on {
            entry.as_object_mut().map(|e| e.remove("off"));
            if let (true, Some(mode)) = (f.current != t.current, t.current) {
                entry["mode"] = json!(mode_text(mode));
            }
            if (f.scale - t.scale).abs() > 0.001 || f.current != t.current {
                entry["scale"] = json!(t.scale);
            }
            if f.transform != t.transform {
                entry["transform"] = json!(t.transform);
            }
            if moved {
                entry["position"] = json!({ "x": t.x, "y": t.y });
            }
        } else {
            entry["off"] = json!(true);
        }
        if entry.as_object().is_some_and(|e| !e.is_empty()) {
            file[&t.name] = entry;
        }
    }
    file
}

fn tell_niri(lines: Vec<Vec<String>>) {
    for line in lines {
        let _ = std::process::Command::new("niri").args(["msg", "output"]).args(&line).output();
    }
}

/// Its screen may have gone dark or shrunk, hiding Keep.
fn come_to_front() {
    std::thread::sleep(std::time::Duration::from_millis(300));
    let said = std::process::Command::new("niri").args(["msg", "-j", "windows"]).output().map(|o| o.stdout).unwrap_or_default();
    let windows: Value = serde_json::from_slice(&said).unwrap_or(Value::Null);
    let id = windows.as_array().into_iter().flatten().find(|w| w["app_id"] == "nami-gui" && (w["title"] == "Settings" || w["title"] == "Apps")).and_then(|w| w["id"].as_u64());
    if let Some(id) = id {
        for action in ["focus-window", "center-window"] {
            let _ = std::process::Command::new("niri").args(["msg", "action", action, "--id", &id.to_string()]).output();
        }
    }
}

fn shown(g: &Shell) -> Vec<Screen> {
    g.os.settings.trying.as_ref().map_or_else(|| g.os.settings.live.screens.clone(), |t| t.wanted.clone())
}

fn kept(s: &mut Screen, entry: &Value) {
    let mode = entry["mode"].as_str().and_then(|m| {
        let (size, rate) = m.split_once('@').unwrap_or((m, ""));
        let (w, h) = size.split_once('x')?;
        let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        let rate = rate.parse::<f64>().ok().map(|r| (r * 1000.).round() as u32);
        s.modes.iter().find(|m| (m.0, m.1) == (w, h) && rate.is_none_or(|r| r == m.2)).copied()
    });
    s.current = mode.or(s.current);
    s.scale = entry["scale"].as_f64().unwrap_or(s.scale);
    if let Some(turn) = entry["transform"].as_str() {
        s.transform = turn.to_string();
    }
}

/// The file changes only on Keep.
fn change(g: &mut Shell, what: Change, cx: &mut Context<Shell>) {
    let mut now = shown(g);
    // niri reports nothing for an off screen.
    if let Change::On(name, true) = &what {
        if let Some(s) = now.iter_mut().find(|s| s.name == *name) {
            kept(s, &g.user["namios"]["displays"][name]);
        }
    }
    let wanted = plan(&now, &what);
    let lines = commands(&now, &wanted);
    if lines.is_empty() {
        return;
    }
    let resized = lines.iter().any(|l| ["off", "mode", "scale"].contains(&l[1].as_str()));
    std::thread::spawn(move || {
        tell_niri(lines);
        if resized {
            come_to_front();
        }
    });
    match &mut g.os.settings.trying {
        Some(trying) if trying.before == wanted => g.os.settings.trying = None,
        Some(trying) => {
            trying.wanted = wanted;
            trying.left = SECONDS;
        }
        None => {
            g.os.settings.trying = Some(Trying { before: now, wanted, left: SECONDS });
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    let going = this.update(cx, |this, cx| {
                        let Some(trying) = &mut this.os.settings.trying else { return false };
                        trying.left -= 1;
                        if trying.left == 0 {
                            go_back(this, cx);
                            return false;
                        }
                        cx.notify();
                        true
                    });
                    if !going.unwrap_or(false) {
                        return;
                    }
                }
            })
            .detach();
        }
    }
    cx.notify();
}

pub fn go_back(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(trying) = g.os.settings.trying.take() else { return };
    let lines = commands(&trying.wanted, &trying.before);
    g.os.settings.live.screens = trying.before;
    std::thread::spawn(move || {
        tell_niri(lines);
        come_to_front();
    });
    cx.notify();
}

fn keep(g: &mut Shell, cx: &mut Context<Shell>) {
    let Some(trying) = g.os.settings.trying.take() else { return };
    let file = file_after(&g.user["namios"]["displays"], &trying.before, &trying.wanted);
    // The new file resets niri, so re-run the last Super+P mode unless this change was about it.
    let same_screens_on = trying.before.iter().map(|s| s.on).eq(trying.wanted.iter().map(|s| s.on));
    g.os.settings.live.screens = trying.wanted;
    setup::set_now(g, json!(["namios", "displays"]), file, cx);
    if same_screens_on {
        std::thread::spawn(again);
    }
}

fn again() {
    let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let Ok(mode) = std::fs::read_to_string(std::path::Path::new(&run).join("nami-screens/mode")) else { return };
    let mode = mode.trim().to_string();
    if ["mirror", "external", "internal"].contains(&mode.as_str()) {
        std::thread::sleep(std::time::Duration::from_secs(3));
        let _ = std::process::Command::new("/etc/namios/screens").arg(mode).spawn();
    }
}

/// Takes effect only at login, so no trial.
fn set_main(g: &mut Shell, name: &str, on: bool, cx: &mut Context<Shell>) {
    let mut file = if g.user["namios"]["displays"].is_object() { g.user["namios"]["displays"].clone() } else { json!({}) };
    for (_, entry) in file.as_object_mut().into_iter().flatten() {
        entry.as_object_mut().map(|e| e.remove("primary"));
    }
    if on {
        if !file[name].is_object() {
            file[name] = json!({});
        }
        file[name]["primary"] = json!(true);
    }
    file.as_object_mut().map(|f| f.retain(|_, e| e.as_object().is_none_or(|e| !e.is_empty())));
    setup::set_now(g, json!(["namios", "displays"]), file, cx);
}

pub fn banner(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let left = g.os.settings.trying.as_ref()?.left;
    Some(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(28.))
            .py(px(10.))
            .bg(rgb(color::panel()))
            .border_b_1()
            .border_color(color::hairline())
            .child(div().flex().flex_col().child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child("Keep these display settings?")).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(format!("Reverting in {left} second{}.", if left == 1 { "" } else { "s" }))))
            .child(div().flex().gap(px(6.))
                .child(pill("displays-back".into(), "Revert", false).stop(cx).on_click(cx.listener(|this, _, _, cx| go_back(this, cx))))
                .child(crate::ui::main_button("displays-keep", "Keep", true).stop(cx).on_click(cx.listener(|this, _, _, cx| keep(this, cx))))),
    )
}

/// Snaps to the nearest edge of another screen, never overlapping; result normalised to 0, 0.
pub fn snap(screens: &[Screen], name: &str, at: (i32, i32)) -> Vec<(String, i32, i32)> {
    let on: Vec<&Screen> = screens.iter().filter(|s| s.on).collect();
    let Some(me) = on.iter().find(|s| s.name == name) else { return Vec::new() };
    let (w, h) = (me.width, me.height);
    let others: Vec<&&Screen> = on.iter().filter(|s| s.name != name).collect();
    let overlaps = |x: i32, y: i32| others.iter().any(|o| x < o.x + o.width && o.x < x + w && y < o.y + o.height && o.y < y + h);
    let near = |v: i32, to: i32, room: i32| if (v - to).abs() * 12 < room { to } else { v };
    let mut best: Option<((i32, i32), i64)> = None;
    for o in &others {
        let y = near(at.1.clamp(o.y - h + 1, o.y + o.height - 1), o.y, h);
        let y = near(y + h, o.y + o.height, h) - h;
        let x = near(at.0.clamp(o.x - w + 1, o.x + o.width - 1), o.x, w);
        let x = near(x + w, o.x + o.width, w) - w;
        for (cx, cy) in [(o.x + o.width, y), (o.x - w, y), (x, o.y + o.height), (x, o.y - h)] {
            if overlaps(cx, cy) {
                continue;
            }
            let far = i64::from(cx - at.0).pow(2) + i64::from(cy - at.1).pow(2);
            if best.is_none_or(|b| far < b.1) {
                best = Some(((cx, cy), far));
            }
        }
    }
    let (x, y) = best.map_or((me.x, me.y), |b| b.0);
    let placed: Vec<(String, i32, i32)> = on.iter().map(|s| if s.name == name { (s.name.clone(), x, y) } else { (s.name.clone(), s.x, s.y) }).collect();
    let (left, top) = (placed.iter().map(|p| p.1).min().unwrap_or(0), placed.iter().map(|p| p.2).min().unwrap_or(0));
    placed.into_iter().map(|(n, x, y)| (n, x - left, y - top)).collect()
}

/// Saved immediately: arranging can't blank a screen.
fn place(g: &mut Shell, places: Vec<(String, i32, i32)>, cx: &mut Context<Shell>) {
    if g.os.settings.trying.is_some() {
        return change(g, Change::Place(places), cx);
    }
    let now = shown(g);
    let wanted = plan(&now, &Change::Place(places));
    let lines = commands(&now, &wanted);
    if lines.is_empty() {
        return cx.notify();
    }
    std::thread::spawn(move || tell_niri(lines));
    let file = file_after(&g.user["namios"]["displays"], &now, &wanted);
    g.os.settings.live.screens = wanted;
    setup::set_now(g, json!(["namios", "displays"]), file, cx);
}

/// Logical window pixels.
const ROOM: (f32, f32) = (520., 210.);

fn arrangement(g: &Shell, screens: &[Screen], cx: &mut Context<Shell>) -> Div {
    let on: Vec<Screen> = screens.iter().filter(|s| s.on).cloned().collect();
    let drag = g.os.settings.screen_drag.clone();
    let (left, top) = (on.iter().map(|s| s.x).min().unwrap_or(0), on.iter().map(|s| s.y).min().unwrap_or(0));
    let right = on.iter().map(|s| s.x + s.width).max().unwrap_or(1);
    let bottom = on.iter().map(|s| s.y + s.height).max().unwrap_or(1);
    let (wide, high) = ((right - left).max(1) as f32, (bottom - top).max(1) as f32);
    // Leave room to drag one to another side.
    let fit = ((ROOM.0 - 40.) / (wide * 1.5)).min((ROOM.1 - 30.) / (high * 1.6));
    let (x0, y0) = ((ROOM.0 - wide * fit) / 2., (ROOM.1 - high * fit) / 2.);
    let main = |name: &str| g.user["namios"]["displays"][name]["primary"] == true;
    let tiles = on.iter().map(|s| {
        let dragging = drag.as_ref().is_some_and(|d| d.name == s.name);
        let (x, y) = if dragging { drag.as_ref().map_or((s.x, s.y), |d| d.now) } else { (s.x, s.y) };
        let (tw, th) = (s.width as f32 * fit, s.height as f32 * fit);
        let (px_x, px_y) = ((x0 + (x - left) as f32 * fit).clamp(0., ROOM.0 - tw), (y0 + (y - top) as f32 * fit).clamp(0., ROOM.1 - th));
        let (name, was) = (s.name.clone(), (s.x, s.y));
        div()
            .id(ElementId::Name(format!("place-{}", s.name).into()))
            .absolute()
            .left(px(px_x))
            .top(px(px_y))
            .w(px(tw))
            .h(px(th))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .rounded(crate::look::round(6.))
            .border_2()
            .border_color(if dragging { rgb(color::accent_fill()) } else { color::switch_off() })
            .bg(rgb(color::soft()))
            .cursor_grab()
            .touch_drags()
            .when(dragging, |d| d.shadow(crate::look::lifted_shadow()))
            .when(main(&s.name), |d| d.child(div().absolute().top(px(5.)).left(px(6.)).right(px(6.)).h(px(4.)).rounded_full().bg(crate::ui::ink(0x59))))
            .child(div().text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::text())).child(s.name.clone()))
            .child(div().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(format!("{} × {}", s.width, s.height)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.os.settings.screen_drag = Some(Drag { name: name.clone(), from: (f32::from(e.position.x), f32::from(e.position.y)), was, now: was, fit: fit * crate::look::scale() });
                cx.stop_propagation();
                cx.notify();
            }))
    }).collect::<Vec<_>>();
    let shell = cx.entity();
    let follow = canvas(|_, _, _| {}, move |_, _, window, _| {
        let moving = shell.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble || !e.dragging() {
                return;
            }
            moving.update(cx, |g, cx| {
                if let Some(d) = &mut g.os.settings.screen_drag {
                    let (dx, dy) = (f32::from(e.position.x) - d.from.0, f32::from(e.position.y) - d.from.1);
                    d.now = (d.was.0 + (dx / d.fit).round() as i32, d.was.1 + (dy / d.fit).round() as i32);
                    cx.notify();
                }
            });
        });
        let letting_go = shell.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            letting_go.update(cx, |g, cx| {
                let Some(d) = g.os.settings.screen_drag.take() else { return };
                if d.now == d.was {
                    return cx.notify();
                }
                let places = snap(&shown(g), &d.name, d.now);
                place(g, places, cx);
            });
        });
    }).absolute().size_full();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(crate::look::shape::MODULE_INSET))
        .child(div().flex().justify_center().child(div().relative().w(px(ROOM.0)).h(px(ROOM.1)).max_w_full().rounded(crate::look::round(crate::look::shape::ROW)).bg(color::segment_track()).children(tiles).child(follow)))
        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("Drag the displays to match how they're arranged on your desk. The bar at the top marks the main display."))
}

/// "mirror", "extend", "external" or "internal".
pub fn screens_mode() -> String {
    std::env::var_os("XDG_RUNTIME_DIR").and_then(|r| std::fs::read_to_string(std::path::Path::new(&r).join("nami-screens/mode")).ok()).map_or_else(|| "extend".to_string(), |m| m.trim().to_string())
}

pub fn page(g: &Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    if g.os.settings.live.screens.is_empty() {
        return body.child(card("", vec![super::preferences::quiet_row("Couldn't detect connected displays.")])).children(super::preferences::plain_rows(g, super::preferences::Part::Displays, cx));
    }
    let screens = shown(g);
    let many = screens.len() > 1;
    let lit = screens.iter().filter(|s| s.on).count();
    let file = g.user["namios"]["displays"].clone();
    let mirror = mirrored(&screens);
    let cards: Vec<Div> = screens.iter().map(|s| {
        let name = s.name.clone();
        let title = if s.about.is_empty() { name.clone() } else { format!("{} ({name})", s.about) };
        let mut rows = Vec::new();
        if many {
            let (who, on) = (name.clone(), s.on);
            // The last lit screen can't be turned off.
            let use_it = said_switch(switch(ElementId::Name(format!("use-{name}").into()), on), &format!("Use {title}"), on).when(!on || lit > 1, |d| d.stop(cx).on_click(cx.listener(move |this, _, _, cx| change(this, Change::On(who.clone(), !on), cx))));
            rows.push(row("Use this display", if on && lit == 1 { "This is the only display that's on." } else { "" }, use_it.into_any_element(), !s.on));
        }
        if s.on {
            if let Some(level) = g.os.settings.live.brightness.iter().find(|l| l.screen == name) {
                rows.push(row("Brightness", "", super::brightness::control(level, cx), false));
            }
            let now = s.current.map(|m| (m.0, m.1));
            let options = sizes(s);
            let hint = s.best.map(|m| format!("Recommended: {} × {}", m.0, m.1)).unwrap_or_default();
            let modes: Vec<(String, Option<(u32, u32, u32)>)> = options.iter().map(|size| (format!("{}x{}", size.0, size.1), mode_at(s, *size))).collect();
            let said = options.iter().map(|size| (format!("{}x{}", size.0, size.1), format!("{} × {}", size.0, size.1))).collect();
            let who = name.clone();
            let size_pop = choice_popup(format!("mode-{name}"), "Resolution", said, &now.map(|n| format!("{}x{}", n.0, n.1)).unwrap_or_default(), move |this, value, cx| {
                if let Some((_, Some(mode))) = modes.iter().find(|(v, _)| *v == value) {
                    change(this, Change::Mode(who.clone(), *mode), cx);
                }
            }, cx);
            rows.push(row("Resolution", &hint, size_pop.into_any_element(), false));
            let at_rate = s.current.map(|m| hz(m.2));
            let rates_now = now.map(|size| rates(s, size)).unwrap_or_default();
            let said = rates_now.iter().map(|rate| (rate.to_string(), format!("{} Hz", hz(*rate)))).collect();
            let picked = rates_now.iter().find(|r| Some(hz(**r)) == at_rate).map(|r| r.to_string()).unwrap_or_default();
            let (who, size) = (name.clone(), now.unwrap_or_default());
            let rate_pop = choice_popup(format!("rate-{name}"), "Refresh rate", said, &picked, move |this, value, cx| {
                if let Ok(rate) = value.parse() {
                    change(this, Change::Mode(who.clone(), (size.0, size.1, rate)), cx);
                }
            }, cx);
            rows.push(row("Refresh rate", "", rate_pop.into_any_element(), false));
            let mut scales: Vec<(f64, String)> = [1.0, 1.25, 1.5, 1.75, 2.0].map(|v| (v, format!("{}%", (v * 100f64) as u32))).to_vec();
            // A scale set elsewhere is added to the choices.
            if !scales.iter().any(|(v, _)| (v - s.scale).abs() < 0.01) {
                scales.push((s.scale, format!("{}%", (s.scale * 100.).round() as u32)));
                scales.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            let scale_pills = crate::look::segments().children(scales.into_iter().map(|(value, label)| {
                let who = name.clone();
                let on = (s.scale - value).abs() < 0.01;
                crate::look::segment(ElementId::Name(format!("scale-{name}-{label}").into()), label.clone(), on).role(gpui::Role::RadioButton).aria_label(format!("Scale: {label}")).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False }).stop(cx).on_click(cx.listener(move |this, _, _, cx| change(this, Change::Scale(who.clone(), value), cx)))
            }));
            rows.push(row("Scale", "Makes text and items larger or smaller.", scale_pills.into_any_element(), false));
            let turns = crate::look::segments().children([("normal", "Standard"), ("90", "90°"), ("180", "180°"), ("270", "270°")].into_iter().map(|(turn, label)| {
                let who = name.clone();
                let now = s.transform.as_str() == turn || (turn == "normal" && s.transform.is_empty());
                crate::look::segment(ElementId::Name(format!("turn-{name}-{turn}").into()), label, now).role(gpui::Role::RadioButton).aria_label(format!("Rotation: {label}")).aria_toggled(if now { gpui::Toggled::True } else { gpui::Toggled::False }).stop(cx).on_click(cx.listener(move |this, _, _, cx| change(this, Change::Turn(who.clone(), turn.to_string()), cx)))
            }));
            rows.push(row("Rotation", "For a display turned on its side or upside down.", turns.into_any_element(), !many));
            if many {
                let main = file[&name]["primary"] == true;
                let who = name.clone();
                let main_switch = said_switch(switch(ElementId::Name(format!("main-{name}").into()), main), &format!("{title} is the main display"), main).stop(cx).on_click(cx.listener(move |this, _, _, cx| set_main(this, &who, !main, cx)));
                rows.push(row("Main display", "The display used when you log in.", main_switch.into_any_element(), true));
            }
        }
        card(&title, rows)
    }).collect();
    let arrange = (many && lit > 1 && !mirror).then(|| card("Arrangement", vec![arrangement(g, &screens, cx)]));
    let mode = if mirror { "mirror".to_string() } else { g.os.settings.live.screens_mode.clone() };
    let what = (many && std::path::Path::new(SCREENS).exists()).then(|| {
        let said = [("extend", "Extend"), ("mirror", "Mirror"), ("internal", "Built-in Display Only"), ("external", "External Display Only")].map(|(m, l)| (m.to_string(), l.to_string())).to_vec();
        let choices = choice_popup("screens".into(), "Multiple displays", said, &mode, |this, m, cx| {
            this.os.settings.live.screens_mode = m.clone();
            super::preferences::act(super::preferences::Part::Displays, SCREENS, vec![m], cx);
            cx.notify();
        }, cx);
        let mac = super::preferences::mac_keys(g);
        let about = match mode.as_str() {
            "mirror" => "Both displays show the same content. Choose Extend to arrange them.",
            "internal" | "external" => "The other display is off.",
            _ if mac => "Use the displays as one large desktop. Press Super+Alt+P to switch modes.",
            _ => "Use the displays as one large desktop. Press Super+P to switch modes.",
        };
        let main = std::env::var_os("XDG_RUNTIME_DIR").and_then(|r| std::fs::read_to_string(std::path::Path::new(&r).join("nami-screens/main")).ok());
        let this = this_screen(&screens, main.as_deref().map(str::trim));
        let other = this.and_then(|this| screens.iter().find(|s| s.name != this.name));
        let size = this.zip(other).filter(|_| mirror).map(|(this, other)| {
            let now = mirror_of(&screens, this);
            let pills = crate::look::segments().children([("internal", called(this)), ("external", called(other))].map(|(of, label)| {
                let on = now == of;
                crate::look::segment(ElementId::Name(format!("mirror-{of}").into()), label.clone(), on).role(gpui::Role::RadioButton).aria_label(format!("Mirror at the resolution of: {label}")).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False }).stop(cx).on_click(cx.listener(move |_, _, _, cx| {
                    if !on {
                        super::preferences::act(super::preferences::Part::Displays, SCREENS, vec![format!("mirror-{of}")], cx);
                    }
                }))
            }));
            row("Mirror at the resolution of", "The other display shows the same picture, scaled to fit.", pills.into_any_element(), true)
        });
        let rows = vec![row("Multiple displays", about, choices.into_any_element(), size.is_none())];
        card("", rows.into_iter().chain(size).collect())
    });
    let night = super::preferences::plain_rows(g, super::preferences::Part::Displays, cx);
    body.children(what).children(arrange).children(cards).children(night)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(name: &str, x: i32, w: u32, h: u32) -> Screen {
        Screen { name: name.into(), on: true, scale: 1., x, width: w as i32, height: h as i32, modes: vec![(w, h, 60000), (1280, 720, 60000)], best: Some((w, h, 60000)), current: Some((w, h, 60000)), ..Default::default() }
    }

    #[test]
    fn sizes_are_sensible_and_largest_first() {
        let mut s = screen("a", 0, 1920, 1080);
        s.modes = [(640, 480), (1920, 1080), (720, 400), (1280, 720), (1280, 1024), (1024, 768), (1600, 900), (800, 600), (3840, 2160)].map(|(w, h)| (w, h, 60000)).to_vec();
        assert_eq!(sizes(&s), vec![(3840, 2160), (1920, 1080), (1600, 900), (1280, 720)]);
        s.current = Some((800, 600, 60000));
        assert!(sizes(&s).contains(&(800, 600)));
    }

    #[test]
    fn a_rate_is_one_pill_and_a_new_size_keeps_it() {
        let mut s = screen("a", 0, 1920, 1080);
        s.modes = vec![(1920, 1080, 144000), (1920, 1080, 60000), (1920, 1080, 59940), (1280, 720, 60000), (1280, 720, 30000)];
        assert_eq!(rates(&s, (1920, 1080)), vec![144000, 60000]);
        assert_eq!(mode_at(&s, (1280, 720)), Some((1280, 720, 60000)));
    }

    #[test]
    fn what_is_beside_a_screen_follows_its_size() {
        let screens = vec![screen("a", 0, 1920, 1080), screen("b", 1920, 1280, 800)];
        let to = plan(&screens, &Change::Scale("a".into(), 1.5));
        assert_eq!((to[0].width, to[1].x), (1280, 1280));
        let lines = commands(&screens, &to);
        assert_eq!(lines[0], ["a", "scale", "1.5"]);
        assert!(lines.contains(&["a", "position", "set", "0", "0"].map(String::from).to_vec()));
        assert!(lines.contains(&["b", "position", "set", "1280", "0"].map(String::from).to_vec()));
        assert!(commands(&to, &screens).contains(&["b", "position", "set", "1920", "0"].map(String::from).to_vec()));
    }

    #[test]
    fn a_small_mode_doesnt_keep_a_large_scale() {
        let mut s = screen("a", 0, 3840, 2160);
        s.scale = 2.75;
        let to = plan(&[s], &Change::Mode("a".into(), (1280, 720, 60000)));
        assert_eq!((to[0].scale, to[0].width), (1.25, 1024));
    }

    #[test]
    fn placing_is_as_asked_and_a_mirror_stays_apart() {
        let screens = vec![screen("a", 0, 1920, 1080), screen("b", 1920, 1280, 800)];
        let to = plan(&screens, &Change::Place(vec![("b".into(), 0, 0), ("a".into(), 1280, 0)]));
        assert_eq!((to[1].x, to[0].x), (0, 1280));
        let mut mirror = screens.clone();
        mirror[1].x = 100000;
        mirror[1].y = 100000;
        let to = plan(&mirror, &Change::Mode("b".into(), (1280, 720, 60000)));
        assert_eq!(to[1].x, 100000);
    }

    #[test]
    fn a_mirror_is_at_the_size_of_the_screen_copied() {
        let mut screens = vec![screen("HDMI-A-1", 0, 3840, 2160), screen("eDP-1", 0, 2880, 1800)];
        screens[0].about = "Dell U2720Q".into();
        let this = this_screen(&screens, None).unwrap().clone();
        assert_eq!((this.name.as_str(), called(&this).as_str(), called(&screens[0]).as_str()), ("eDP-1", "Built-in Display", "Dell U2720Q"));
        assert_eq!(mirror_of(&screens, &this), "internal");
        screens[0].x = 100000;
        screens[0].y = 100000;
        assert_eq!(mirror_of(&screens, &this), "internal");
        (screens[0].x, screens[0].y, screens[1].x, screens[1].y) = (0, 0, 100000, 100000);
        assert_eq!(mirror_of(&screens, &this), "external");
        let two = vec![screen("DP-1", 0, 1920, 1080), screen("HDMI-A-1", 100000, 1920, 1080)];
        assert_eq!(this_screen(&two, Some("DP-1")).map(|s| s.name.as_str()), Some("DP-1"));
        assert!(this_screen(&two, None).is_none());
    }

    #[test]
    fn off_is_last_and_the_rest_close_up() {
        let screens = vec![screen("a", 0, 1920, 1080), screen("b", 1920, 1280, 800)];
        let to = plan(&screens, &Change::On("a".into(), false));
        assert_eq!(to[1].x, 0);
        let lines = commands(&screens, &to);
        assert_eq!(lines.last().unwrap(), &["a", "off"].map(String::from).to_vec());
    }

    #[test]
    fn a_screen_turned_on_comes_back_as_it_was_kept() {
        let mut off = screen("b", 0, 1920, 1080);
        off.on = false;
        off.current = None;
        off.modes = vec![(1920, 1080, 60000), (1280, 720, 59940)];
        kept(&mut off, &json!({ "mode": "1280x720@59.940", "scale": 1.25, "off": true }));
        let screens = vec![screen("a", 0, 1280, 800), off];
        let to = plan(&screens, &Change::On("b".into(), true));
        assert_eq!((to[1].current, to[1].x, to[1].width), (Some((1280, 720, 59940)), 1280, 1024));
        // Only `off` goes: mode and scale are already in the file.
        let file = file_after(&json!({ "b": { "mode": "1280x720@59.940", "scale": 1.25, "off": true } }), &screens, &to);
        assert_eq!(file["b"], json!({ "mode": "1280x720@59.940", "scale": 1.25, "position": { "x": 1280, "y": 0 } }));
    }

    #[test]
    fn turned_on_its_side_it_is_as_wide_as_it_was_high() {
        let screens = vec![screen("a", 0, 1920, 1080), screen("b", 1920, 1280, 800)];
        let to = plan(&screens, &Change::Turn("a".into(), "90".into()));
        assert_eq!((to[0].width, to[0].height, to[1].x), (1080, 1920, 1080));
        assert!(commands(&screens, &to).contains(&["a", "transform", "90"].map(String::from).to_vec()));
        assert_eq!(file_after(&json!({}), &screens, &to)["a"]["transform"], json!("90"));
        assert_eq!((transform_word("Normal"), transform_word("_270"), transform_word("Flipped90"), transform_word("Flipped")), ("normal".into(), "270".into(), "flipped-90".into(), "flipped".into()));
    }

    #[test]
    fn a_screen_dragged_goes_against_the_edge_of_another() {
        let screens = vec![screen("a", 0, 1920, 1080), screen("b", 1920, 1280, 800)];
        assert_eq!(snap(&screens, "b", (1900, 40)), vec![("a".to_string(), 0, 0), ("b".to_string(), 1920, 0)]);
        assert_eq!(snap(&screens, "b", (30, -700)), vec![("a".to_string(), 0, 800), ("b".to_string(), 0, 0)]);
        let placed = snap(&screens, "b", (-1500, 900));
        let (b, a) = (&placed[1], &placed[0]);
        assert_eq!(b.1 + 1280, a.1);
        assert!(b.2 < a.2 + 1080 && a.2 < b.2 + 800);
    }

    #[test]
    fn only_what_changed_goes_in_the_file() {
        let screens = vec![screen("a", 0, 1920, 1080), screen("b", 1920, 1280, 800)];
        let to = plan(&screens, &Change::Mode("b".into(), (1280, 720, 60000)));
        let file = file_after(&json!({ "a": { "primary": true } }), &screens, &to);
        assert_eq!(file, json!({ "a": { "primary": true }, "b": { "mode": "1280x720@60.000", "scale": 1.0 } }));
        let off = file_after(&file, &screens, &plan(&screens, &Change::On("b".into(), false)));
        assert_eq!(off["b"]["off"], json!(true));
    }
}
