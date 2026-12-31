//! The desktop's model of the system, shared by all its windows.

use serde_json::Value;

use crate::system::{self, Sample};

pub struct Workspace {
    pub id: u64,
    pub index: u64,
    pub output: String,
    pub active: bool,
}

pub struct AppWindow {
    pub id: u64,
    pub app_id: String,
    pub title: String,
    /// Last focus time in seconds, for Alt+Tab order.
    pub used: f64,
    pub minimized: bool,
    pub workspace: Option<u64>,
    pub pid: Option<i32>,
    /// Only floating windows can be hidden.
    pub floating: bool,
    pub hidden: bool,
    /// Tile size and position in the workspace view.
    pub tile: Tile,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Tile {
    pub size: (f64, f64),
    /// Tiled positions need namiOS's patched niri (namios/desktop/niri/25).
    pub at: Option<(f64, f64)>,
}

/// Bar height, the widest window gap and a margin.
const UNDER_BAR: f64 = crate::bar::HEIGHT as f64 + 20. + 8.;

impl Tile {
    /// Partly on screen horizontally, and at the bar's edge (`low`: the bottom) or full height.
    fn up_to_bar(self, floating: bool, screen: (f64, f64), low: bool) -> bool {
        let tall = self.size.1 >= screen.1 - f64::from(crate::bar::HEIGHT) - 40.;
        match self.at {
            Some((x, y)) => x < screen.0 - 1. && x + self.size.0 > 1. && (tall || if low { y + self.size.1 >= screen.1 - UNDER_BAR } else { y <= UNDER_BAR }),
            // Unpatched niri: assume tiled windows start at the top.
            None => !floating || tall,
        }
    }
}

fn tile_of(layout: &Value) -> Tile {
    let pair = |v: &Value| Some((v[0].as_f64()?, v[1].as_f64()?));
    Tile { size: pair(&layout["tile_size"]).unwrap_or_default(), at: pair(&layout["tile_pos_in_workspace_view"]) }
}

pub struct Asking(pub std::sync::mpsc::Sender<crate::tray_items::Do>);
impl gpui::Global for Asking {}

/// For windows opened from a command (the launcher's).
pub struct Shared(pub gpui::Entity<State>);
impl gpui::Global for Shared {}

#[derive(Default)]
pub struct State {
    pub tray: Vec<crate::tray_items::Item>,
    pub sound: Option<system::Sound>,
    pub workspaces: Vec<Workspace>,
    pub windows: Vec<AppWindow>,
    pub focused: Option<u64>,
    pub time: String,
    pub date: String,
    pub processor: u32,
    pub memory: u32,
    pub battery: Option<system::Battery>,
    pub online: system::Online,
    pub capture: system::Capture,
    pub update: bool,
    pub layouts: Vec<String>,
    pub layout: usize,
    /// As of the last `bars_changed`.
    pub bars_up: Vec<String>,
}

/// For tests/vm-quick.sh.
fn note(time: &str, date: &str, online: system::Online) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let online = match online {
        system::Online::Wired => "wired",
        system::Online::Wireless => "wireless",
        system::Online::No => "no",
    };
    let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-bar"), format!("time={time} date={date} online={online}\n"));
}

fn window_of(w: &Value) -> Option<AppWindow> {
    Some(AppWindow {
        id: w["id"].as_u64()?,
        app_id: w["app_id"].as_str().unwrap_or("").into(),
        title: w["title"].as_str().unwrap_or("").into(),
        used: used(&w["focus_timestamp"]),
        // niri reports hidden windows as minimized.
        minimized: w["is_minimized"] == true && w["is_hidden"] != true,
        workspace: w["workspace_id"].as_u64(),
        pid: w["pid"].as_i64().map(|p| p as i32),
        floating: w["is_floating"] == true,
        hidden: w["is_hidden"] == true,
        tile: tile_of(&w["layout"]),
    })
}

fn used(timestamp: &Value) -> f64 {
    timestamp["secs"].as_f64().unwrap_or(0.) + timestamp["nanos"].as_f64().unwrap_or(0.) / 1e9
}

impl State {
    /// Returns whether anything shown changed; `meters`: whether CPU/memory are shown.
    pub fn tick(&mut self, sample: &Sample, bar: &crate::settings::Bar, meters: bool) -> bool {
        let (time, date) = system::now(&bar.clock, bar.seconds);
        let meters_same = !meters || (sample.processor == self.processor && sample.memory == self.memory);
        let same = time == self.time && date == self.date && meters_same && sample.battery == self.battery && sample.online == self.online && sample.sound == self.sound && sample.capture == self.capture && sample.update == self.update;
        if time != self.time || date != self.date || sample.online != self.online {
            note(&time, &date, sample.online);
        }
        (self.time, self.date) = (time, date);
        self.capture.clone_from(&sample.capture);
        self.update = sample.update;
        (self.processor, self.memory, self.battery, self.online, self.sound) = (sample.processor, sample.memory, sample.battery, sample.online, sample.sound);
        !same
    }

    /// Returns whether anything drawn from it may have changed.
    pub fn niri(&mut self, event: Value) -> bool {
        let Some((kind, body)) = event.as_object().and_then(|o| o.iter().next()) else { return false };
        match kind.as_str() {
            "WorkspacesChanged" => {
                self.workspaces = body["workspaces"].as_array().into_iter().flatten().filter_map(|w| {
                    Some(Workspace {
                        id: w["id"].as_u64()?,
                        index: w["idx"].as_u64()?,
                        output: w["output"].as_str().unwrap_or("").into(),
                        active: w["is_active"].as_bool().unwrap_or(false),
                    })
                }).collect();
                self.workspaces.sort_by_key(|w| w.index);
            }
            "WorkspaceActivated" => {
                let Some(id) = body["id"].as_u64() else { return false };
                let Some(output) = self.workspaces.iter().find(|w| w.id == id).map(|w| w.output.clone()) else { return false };
                for w in self.workspaces.iter_mut().filter(|w| w.output == output) {
                    w.active = w.id == id;
                }
            }
            "WindowsChanged" => {
                self.windows = body["windows"].as_array().into_iter().flatten().filter_map(window_of).collect();
                self.focused = body["windows"].as_array().into_iter().flatten().find(|w| w["is_focused"] == true).and_then(|w| w["id"].as_u64());
            }
            "WindowOpenedOrChanged" => {
                let Some(window) = window_of(&body["window"]) else { return false };
                if body["window"]["is_focused"] == true {
                    self.focused = Some(window.id);
                }
                match self.windows.iter_mut().find(|w| w.id == window.id) {
                    Some(old) => *old = window,
                    None => self.windows.push(window),
                }
            }
            "WindowClosed" => {
                let id = body["id"].as_u64();
                self.windows.retain(|w| Some(w.id) != id);
                if self.focused == id {
                    self.focused = None;
                }
            }
            "WindowLayoutsChanged" => {
                for change in body["changes"].as_array().into_iter().flatten() {
                    if let Some(w) = self.windows.iter_mut().find(|w| Some(w.id) == change[0].as_u64()) {
                        w.tile = tile_of(&change[1]);
                    }
                }
                // Fires per pixel while dragging; redraw only on change.
                return self.bars_changed();
            }
            "WindowFocusChanged" => self.focused = body["id"].as_u64(),
            "WindowFocusTimestampChanged" => {
                if let Some(w) = self.windows.iter_mut().find(|w| Some(w.id) == body["id"].as_u64()) {
                    w.used = used(&body["focus_timestamp"]);
                }
            }
            "KeyboardLayoutsChanged" => {
                self.layouts = body["keyboard_layouts"]["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect();
                self.layout = body["keyboard_layouts"]["current_idx"].as_u64().unwrap_or(0) as usize;
            }
            "KeyboardLayoutSwitched" => self.layout = body["idx"].as_u64().unwrap_or(0) as usize,
            _ => {}
        }
        self.bars_changed();
        true
    }

    fn bars_changed(&mut self) -> bool {
        let now: Vec<String> = crate::screen::seen().into_iter().map(|(output, (w, h))| (output, (f64::from(w), f64::from(h)))).filter(|(output, size)| self.up_to_bar(output, *size)).map(|(output, _)| output).collect();
        let changed = now != self.bars_up;
        self.bars_up = now;
        changed
    }

    /// The dock redraws when it changes.
    pub fn windows_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.focused.hash(&mut hash);
        for w in &self.windows {
            (w.id, &w.app_id, &w.title).hash(&mut hash);
        }
        hash.finish()
    }

    /// A clear bar turns solid then.
    pub fn up_to_bar(&self, output: &str, screen: (f64, f64)) -> bool {
        let in_view = |w: &&AppWindow| self.workspaces.iter().any(|ws| ws.active && ws.output == output && Some(ws.id) == w.workspace);
        self.windows.iter().filter(|w| !w.minimized && !w.hidden).filter(in_view).any(|w| w.tile.up_to_bar(w.floating, screen, crate::bar::at_bottom()))
    }

    pub fn focused_window(&self) -> Option<&AppWindow> {
        self.windows.iter().find(|w| Some(w.id) == self.focused)
    }

    /// Focused window, else (a desktop panel has focus, niri reports none) the most recent visible one.
    pub fn front_window(&self) -> Option<&AppWindow> {
        self.focused_window().or_else(|| {
            let in_view = |w: &&AppWindow| self.workspaces.iter().any(|ws| ws.active && Some(ws.id) == w.workspace);
            self.windows.iter().filter(|w| !w.minimized && !w.hidden).filter(in_view).max_by(|a, b| a.used.total_cmp(&b.used))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_window_down_to_a_bar_at_the_bottom() {
        let at = |y: f64| Tile { size: (600., 400.), at: Some((300., y)) };
        let screen = (1920., 1080.);
        assert!(at(640.).up_to_bar(true, screen, true) && !at(640.).up_to_bar(true, screen, false));
        assert!(!at(10.).up_to_bar(true, screen, true) && at(10.).up_to_bar(true, screen, false));
    }

    #[test]
    fn a_window_up_to_the_bar() {
        let screen = (1920., 1080.);
        let mut state = State::default();
        state.niri(json!({"WorkspacesChanged": {"workspaces": [{"id": 1, "idx": 1, "output": "A", "is_active": true}, {"id": 2, "idx": 2, "output": "A", "is_active": false}, {"id": 3, "idx": 1, "output": "B", "is_active": true}]}}));
        assert!(!state.up_to_bar("A", screen));
        state.niri(json!({"WindowsChanged": {"windows": [{"id": 7, "workspace_id": 1, "is_floating": true, "layout": {"tile_size": [600., 400.], "tile_pos_in_workspace_view": [300., 200.]}}]}}));
        assert!(!state.up_to_bar("A", screen));
        state.niri(json!({"WindowLayoutsChanged": {"changes": [[7, {"tile_size": [1920., 1040.], "tile_pos_in_workspace_view": [0., 300.]}]]}}));
        assert!(state.up_to_bar("A", screen));
        state.niri(json!({"WindowLayoutsChanged": {"changes": [[7, {"tile_size": [600., 400.], "tile_pos_in_workspace_view": [300., 42.]}]]}}));
        assert!(state.up_to_bar("A", screen));
        assert!(!state.up_to_bar("B", screen));
        state.niri(json!({"WindowOpenedOrChanged": {"window": {"id": 7, "workspace_id": 2, "is_floating": true, "layout": {"tile_size": [600., 400.], "tile_pos_in_workspace_view": [300., 30.]}}}}));
        assert!(!state.up_to_bar("A", screen));
        state.niri(json!({"WindowOpenedOrChanged": {"window": {"id": 8, "workspace_id": 3, "is_floating": false, "layout": {"tile_size": [900., 1040.], "tile_pos_in_workspace_view": [12., 42.]}}}}));
        assert!(state.up_to_bar("B", screen));
        state.niri(json!({"WindowLayoutsChanged": {"changes": [[8, {"tile_size": [900., 1040.], "tile_pos_in_workspace_view": [-912., 42.]}]]}}));
        assert!(!state.up_to_bar("B", screen));
        state.niri(json!({"WindowLayoutsChanged": {"changes": [[8, {"tile_size": [900., 1040.], "tile_pos_in_workspace_view": [1920., 42.]}]]}}));
        assert!(!state.up_to_bar("B", screen));
        state.niri(json!({"WindowLayoutsChanged": {"changes": [[8, {"tile_size": [900., 1040.], "tile_pos_in_workspace_view": [1600., 42.]}]]}}));
        assert!(state.up_to_bar("B", screen));
        state.niri(json!({"WindowLayoutsChanged": {"changes": [[8, {"tile_size": [900., 500.], "tile_pos_in_workspace_view": [12., 560.]}]]}}));
        assert!(!state.up_to_bar("B", screen));
        // Unpatched niri gives no tiled positions: each counts.
        state.niri(json!({"WindowOpenedOrChanged": {"window": {"id": 8, "workspace_id": 3, "is_floating": false, "layout": {"tile_size": [900., 1040.]}}}}));
        assert!(state.up_to_bar("B", screen));
        state.niri(json!({"WindowOpenedOrChanged": {"window": {"id": 8, "workspace_id": 3, "is_floating": false, "is_minimized": true, "layout": {"tile_size": [900., 1040.]}}}}));
        assert!(!state.up_to_bar("B", screen));
    }

    #[test]
    fn drawn_again_only_when_a_bar_changes() {
        crate::screen::note("A", (1920., 1080.));
        let mut state = State::default();
        state.niri(json!({"WorkspacesChanged": {"workspaces": [{"id": 1, "idx": 1, "output": "A", "is_active": true}]}}));
        state.niri(json!({"WindowsChanged": {"windows": [{"id": 7, "workspace_id": 1, "is_floating": false, "layout": {"tile_size": [900., 1040.], "tile_pos_in_workspace_view": [12., 42.]}}]}}));
        let moved = |x: f64| json!({"WindowLayoutsChanged": {"changes": [[7, {"tile_size": [900., 1040.], "tile_pos_in_workspace_view": [x, 42.]}]]}});
        assert!(!state.niri(moved(200.)));
        assert!(state.niri(moved(-2000.)));
        assert!(!state.niri(moved(-2400.)));
        assert!(state.niri(moved(100.)));
    }
}
