//! Hot corners: 2-pixel layer surfaces on niri's top layer (below full-screen windows).
//! The pointer must dwell; after firing, a corner re-arms only once the pointer leaves.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, Bounds, Context, DisplayId, Global, MouseButton, MouseDownEvent, MouseMoveEvent, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, px, size};
use serde_json::json;

/// Config keys under `namios: hot-corners:`.
pub const CORNERS: [&str; 4] = ["top-left", "top-right", "bottom-left", "bottom-right"];

/// (config value, label in Settings).
pub const ACTIONS: &[(&str, &str)] = &[
    ("off", "Nothing"),
    ("mission-control", "All Windows"),
    ("all-apps", "All Apps"),
    ("desktop", "Show Desktop"),
    ("lock", "Lock Screen"),
    ("notifications", "Notifications"),
    ("controls", "Control Center"),
    ("focus", "Do Not Disturb"),
];

/// Logical pixels; 1 can round to zero on a scaled screen.
const SIZE: f32 = 2.;

const DWELL: Duration = Duration::from_millis(150);

/// Anything unknown is "off".
pub fn action_of(word: Option<&str>) -> &'static str {
    ACTIONS.iter().map(|(a, _)| *a).find(|a| Some(*a) == word).unwrap_or("off")
}

pub struct Corner {
    action: &'static str,
    since: Option<Instant>,
    pressed: bool,
    fired: Option<Instant>,
    /// Fired, and the pointer was taken by what it opened; it must push again to re-fire.
    returned: bool,
    moves: u32,
}

#[derive(Default)]
pub struct Open(HashMap<(DisplayId, usize), (gpui::WindowId, WindowHandle<Corner>)>);

/// Corners are reopened when a screen's bar is new, so they stay above it.
pub fn follow(open: &mut Open, bars: &HashMap<DisplayId, WindowHandle<crate::bar::Bar>>, cx: &mut App) {
    let wanted = cx.global::<crate::settings::Now>().0.read(cx).hot_corners;
    let displays = cx.displays();
    open.0.retain(|(display, i), (bar, window)| {
        let keep = wanted[*i] != "off" && bars.get(display).is_some_and(|b| b.window_id() == *bar) && displays.iter().any(|d| d.id() == *display);
        let kept = keep && window.update(cx, |c, _, _| c.action = wanted[*i]).is_ok();
        if !kept {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        kept
    });
    for display in displays {
        let Some(bar) = bars.get(&display.id()) else { continue };
        for (i, action) in wanted.iter().enumerate() {
            if *action == "off" || open.0.contains_key(&(display.id(), i)) {
                continue;
            }
            if let Ok(window) = corner(i, action, display.as_ref(), cx) {
                open.0.insert((display.id(), i), (bar.window_id(), window));
            }
        }
    }
}

fn corner(i: usize, action: &'static str, display: &dyn gpui::PlatformDisplay, cx: &mut App) -> gpui::Result<WindowHandle<Corner>> {
    let anchor = match i {
        0 => Anchor::TOP | Anchor::LEFT,
        1 => Anchor::TOP | Anchor::RIGHT,
        2 => Anchor::BOTTOM | Anchor::LEFT,
        _ => Anchor::BOTTOM | Anchor::RIGHT,
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(display.bounds().origin, size(px(SIZE), px(SIZE))))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: format!("nami-desktop:corner-{}", CORNERS[i]),
            layer: Layer::Top,
            anchor,
            // Flush with the screen corner, not offset by the bar's exclusive zone.
            exclusive_zone: Some(px(-1.)),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    crate::surface::said("a hot corner", cx.open_window(options, |_, cx| cx.new(|_| Corner { action, since: None, pressed: false, fired: None, returned: false, moves: 0 })))
}

impl Corner {
    /// gpui sends no reliable enter event; the first mouse move stands in for it.
    fn came(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.since = Some(now);
        self.moves = 0;
        // Poll for leaving: gpui doesn't always report it.
        cx.spawn_in(window, async move |this, cx| {
            let mut first = true;
            loop {
                cx.background_executor().timer(if first { DWELL } else { Duration::from_millis(100) }).await;
                let still = cx.update(|window, _| window.is_window_hovered()).unwrap_or(false);
                let go = this
                    .update(cx, |c, _| {
                        if c.since != Some(now) {
                            return Err(());
                        }
                        if !still {
                            c.left();
                            return Err(());
                        }
                        let go = first && !c.pressed && c.fired.is_none();
                        if go {
                            c.fired = Some(Instant::now());
                        }
                        Ok(go.then_some(c.action))
                    })
                    .unwrap_or(Err(()));
                match go {
                    Err(()) => return,
                    Ok(Some(action)) => {
                        let _ = cx.update(|_, cx| fire(action, cx));
                    }
                    Ok(None) => {}
                }
                first = false;
            }
        })
        .detach();
    }

    fn left(&mut self) {
        // Pointer taken by a panel opened over the corner, not by the person.
        let opens_over = matches!(self.action, "all-apps" | "notifications" | "controls" | "lock");
        self.returned = opens_over && self.since.is_some() && self.fired.is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        if !self.returned {
            self.fired = None;
        }
        self.since = None;
        self.pressed = false;
    }

    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.since.is_none() {
            self.came(window, cx);
            return;
        }
        self.moves += 1;
        if self.returned && self.moves >= 2 {
            self.returned = false;
            self.fired = None;
            self.came(window, cx);
        }
    }
}

impl Render for Corner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("corner")
            .size_full()
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, window, cx| this.moved(window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, _| this.pressed = true))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _: &MouseDownEvent, _, _| this.pressed = true))
    }
}

pub fn fire(action: &str, cx: &mut App) {
    match action {
        "mission-control" => crate::niri::act(json!({"ToggleOverview": {}})),
        "all-apps" => crate::all_apps::toggle(cx),
        "desktop" => show_desktop(cx),
        "lock" => crate::power::lock(),
        "notifications" => crate::notifications::toggle_list(cx, false),
        "controls" => crate::controls::toggle(cx, false),
        "focus" => crate::focus::toggle(cx),
        _ => {}
    }
}

#[derive(Default)]
struct Cleared(Vec<u64>);
impl Global for Cleared {}

/// The desktop without its windows for a moment: long enough to look at it.
pub fn peek(cx: &mut App) {
    let turns = cx.try_global::<crate::state::Shared>().map(|s| s.0.clone()).map(|s| peek_plan(s.read(cx))).unwrap_or_default();
    if !turns.is_empty() {
        return look_past(turns, cx);
    }
    show_desktop(cx);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
        let _ = cx.update(|cx| {
            // (Unless the person has brought a window up, or had none.)
            let none = cx.try_global::<crate::state::Shared>().map(|s| s.0.clone()).is_some_and(|s| desktop_plan(s.read(cx), &[]).0.is_empty());
            if none && cx.try_global::<Cleared>().is_some_and(|c| !c.0.is_empty()) {
                show_desktop(cx);
            }
        });
    })
    .detach();
}

/// niri can't minimize a window of its scrolling layout: an empty workspace for a moment instead.
fn look_past(turns: Vec<Turn>, cx: &mut App) {
    for t in &turns {
        crate::niri::focus_workspace(t.empty);
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
        let _ = cx.update(|cx| {
            let Some(state) = cx.try_global::<crate::state::Shared>().map(|s| s.0.clone()) else { return };
            // (Unless the person has gone somewhere else, or opened a window there.)
            let still: Vec<&Turn> = turns.iter().filter(|t| still_there(state.read(cx), t)).collect();
            still.iter().for_each(|t| crate::niri::focus_workspace(t.back));
            if let Some(t) = still.last() {
                crate::niri::focus_window(t.window);
            }
        });
    })
    .detach();
}

/// On one screen: the empty workspace to show, the one to go back to, and its window last used.
#[derive(Debug, PartialEq)]
struct Turn {
    empty: u64,
    back: u64,
    window: u64,
}

/// A screen with a window that can't be minimized, the one used last at the end.
fn peek_plan(state: &crate::state::State) -> Vec<Turn> {
    let showing = |ws: u64| state.windows.iter().filter(move |w| !w.minimized && !w.hidden && w.workspace == Some(ws));
    let mut all: Vec<(f64, Turn)> = state.workspaces.iter().filter(|w| w.active && showing(w.id).any(|w| !w.floating)).filter_map(|now| {
        let empty = state.workspaces.iter().filter(|w| w.output == now.output && !w.active && !state.windows.iter().any(|x| x.workspace == Some(w.id))).min_by_key(|w| w.index.abs_diff(now.index))?;
        let last = showing(now.id).max_by(|a, b| a.used.total_cmp(&b.used))?;
        Some((last.used, Turn { empty: empty.id, back: now.id, window: last.id }))
    }).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.into_iter().map(|(_, t)| t).collect()
}

fn still_there(state: &crate::state::State, t: &Turn) -> bool {
    state.workspaces.iter().any(|w| w.id == t.empty && w.active) && !state.windows.iter().any(|w| w.workspace == Some(t.empty))
}

/// With no window showing, restores the ones it minimized.
fn show_desktop(cx: &mut App) {
    let Some(state) = cx.try_global::<crate::state::Shared>().map(|s| s.0.clone()) else { return };
    let cleared = std::mem::take(&mut cx.default_global::<Cleared>().0);
    let state = state.read(cx);
    let (minimize, back) = desktop_plan(state, &cleared);
    for id in &back {
        crate::niri::focus_window(*id);
    }
    for id in &minimize {
        crate::niri::act(json!({"MinimizeWindow": {"id": id}}));
    }
    cx.set_global(Cleared(minimize));
}

/// (to minimize, to restore in focus order).
fn desktop_plan(state: &crate::state::State, cleared: &[u64]) -> (Vec<u64>, Vec<u64>) {
    let in_view: Vec<u64> = state.workspaces.iter().filter(|w| w.active).map(|w| w.id).collect();
    let showing: Vec<u64> = state.windows.iter().filter(|w| !w.minimized && !w.hidden && w.workspace.is_some_and(|ws| in_view.contains(&ws))).map(|w| w.id).collect();
    if !showing.is_empty() {
        return (showing, Vec::new());
    }
    let mut back: Vec<&crate::state::AppWindow> = state.windows.iter().filter(|w| w.minimized && cleared.contains(&w.id)).collect();
    back.sort_by(|a, b| a.used.total_cmp(&b.used));
    (Vec::new(), back.into_iter().map(|w| w.id).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{AppWindow, State, Workspace};

    fn window(id: u64, workspace: u64, minimized: bool, used: f64) -> AppWindow {
        AppWindow { id, app_id: String::new(), title: String::new(), used, minimized, workspace: Some(workspace), pid: None, floating: false, hidden: false, tile: Default::default() }
    }

    #[test]
    fn only_what_is_written_does_something() {
        assert_eq!(action_of(Some("mission-control")), "mission-control");
        assert_eq!(action_of(Some("rm -rf")), "off");
        assert_eq!(action_of(None), "off");
    }

    #[test]
    fn show_desktop_puts_away_and_brings_back() {
        let mut state = State::default();
        state.workspaces = vec![Workspace { id: 1, index: 1, output: "a".into(), active: true }, Workspace { id: 2, index: 2, output: "a".into(), active: false }];
        state.windows = vec![window(10, 1, false, 5.), window(11, 1, false, 9.), window(12, 2, false, 1.), window(13, 1, true, 2.)];
        assert_eq!(desktop_plan(&state, &[]), (vec![10, 11], vec![]));
        for w in &mut state.windows[..2] {
            w.minimized = true;
        }
        assert_eq!(desktop_plan(&state, &[10, 11]), (vec![], vec![10, 11]));
    }

    #[test]
    fn a_peek_past_windows_that_cannot_be_minimized() {
        let mut state = State::default();
        let on = |id, index, output: &str, active| Workspace { id, index, output: output.into(), active };
        state.workspaces = vec![on(1, 1, "a", true), on(2, 2, "a", false), on(3, 3, "a", false), on(4, 1, "b", true), on(5, 2, "b", false)];
        state.windows = vec![window(10, 1, false, 5.), window(11, 1, false, 9.), window(12, 2, false, 1.), window(13, 4, false, 7.)];
        let first = Turn { empty: 3, back: 1, window: 11 };
        assert_eq!(peek_plan(&state), [Turn { empty: 5, back: 4, window: 13 }, Turn { empty: 3, back: 1, window: 11 }]);
        assert!(!still_there(&state, &first));
        (state.workspaces[0].active, state.workspaces[2].active) = (false, true);
        assert!(still_there(&state, &first));
        state.windows.push(window(14, 3, false, 10.));
        assert!(!still_there(&state, &first));
        // Floating ones are minimized.
        state.windows.iter_mut().for_each(|w| w.floating = true);
        assert!(peek_plan(&state).is_empty());
    }
}
