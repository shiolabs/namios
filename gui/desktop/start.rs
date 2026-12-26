//! Startup reveal: niri holds screens black (`hold-at-start`, namios/desktop/niri/28) until we
//! send `RevealScreen` once wallpaper, bar, Dock and any startup window are drawn.
//! niri reveals anyway after 15 seconds.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::App;

/// Also set if the wallpaper failed to load.
pub static WALL_DRAWN: AtomicBool = AtomicBool::new(false);
pub static DOCK_DRAWN: AtomicBool = AtomicBool::new(false);

/// From namios-shell and live.rs.
const WINDOWS: &[&str] = &["nami-welcome.service", "nami-whats-new.service", "namios-install.service"];

/// niri's own limit is 15 seconds.
const LONGEST: Duration = Duration::from_millis(14_500);

pub fn watch(cx: &mut App) {
    let started = Instant::now();
    let executor = cx.background_executor().clone();
    cx.spawn(async move |_| {
        let tick = || executor.timer(Duration::from_millis(50));
        let late = || started.elapsed() >= LONGEST;
        // Dock setting re-read each tick: a startup window can turn it on.
        let drawn = || crate::BAR_DRAWN.load(Ordering::Relaxed) && WALL_DRAWN.load(Ordering::Relaxed) && (DOCK_DRAWN.load(Ordering::Relaxed) || !crate::settings::read().dock.on);
        while !drawn() && !late() {
            tick().await;
        }
        crate::mark("the desktop's parts drawn");
        let coming = loop {
            match crate::bounded::apart(windows_coming).await.flatten() {
                Some(coming) => break coming,
                None if late() => break false,
                None => tick().await,
            }
        };
        if coming {
            while !late() && !crate::bounded::apart(any_window).await.unwrap_or(false) {
                tick().await;
            }
            crate::mark("the session's window open");
            while !drawn() && !late() {
                tick().await;
            }
        }
        // A few more frames so Dock icons are on screen.
        executor.timer(Duration::from_millis(150)).await;
        crate::mark("shown");
        crate::niri::act(serde_json::json!({ "RevealScreen": {} }));
    })
    .detach();
}

/// `None` while unknown: target not up, reached under 0.5 s ago, or a unit still activating.
fn windows_coming() -> Option<bool> {
    let mut args = vec!["--user", "show", "-p", "Id,LoadState,ActiveState,SubState,InactiveExitTimestampMonotonic,ActiveEnterTimestampMonotonic,ExecMainStartTimestampMonotonic", "graphical-session.target"];
    args.extend(WINDOWS);
    let said = crate::bounded::text("systemctl", &args, Duration::from_secs(3));
    decide(&said, now_us())
}

/// `now`: CLOCK_MONOTONIC, µs.
fn decide(said: &str, now: u64) -> Option<bool> {
    let units: Vec<std::collections::HashMap<&str, &str>> = said.split("\n\n").map(|block| block.lines().filter_map(|l| l.split_once('=')).collect()).collect();
    let target = units.iter().find(|u| u.get("Id") == Some(&"graphical-session.target"))?;
    let number = |u: &std::collections::HashMap<&str, &str>, key: &str| u.get(key).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    if target.get("ActiveState") != Some(&"active") {
        return None;
    }
    let since = number(target, "InactiveExitTimestampMonotonic");
        // Units ordered after the target start a moment after it.
    if now.saturating_sub(number(target, "ActiveEnterTimestampMonotonic")) < 500_000 {
        return None;
    }
    let mut coming = false;
    for unit in units.iter().filter(|u| u.get("Id").is_some_and(|id| WINDOWS.contains(id))) {
        if unit.get("LoadState") != Some(&"loaded") {
            continue;
        }
        let main = number(unit, "ExecMainStartTimestampMonotonic");
        if main >= since && main > 0 {
            coming = true;
        } else if unit.get("ActiveState") == Some(&"activating") {
            // Condition or ExecStartPre.
            return None;
        }
    }
    Some(coming)
}

fn now_us() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

fn any_window() -> bool {
    crate::niri::windows().as_array().is_some_and(|w| !w.is_empty())
}

#[cfg(test)]
mod tests {
    use super::decide;

    fn show(target: &str, welcome: &str) -> String {
        format!("Id=graphical-session.target\nLoadState=loaded\n{target}\n\nId=nami-welcome.service\nLoadState=loaded\n{welcome}\n\nId=nami-whats-new.service\nLoadState=loaded\nActiveState=inactive\nExecMainStartTimestampMonotonic=0\n\nId=namios-install.service\nLoadState=not-found\nActiveState=inactive\n")
    }

    #[test]
    fn a_window_is_coming_once_its_unit_started_this_session() {
        let up = "ActiveState=active\nInactiveExitTimestampMonotonic=10000000\nActiveEnterTimestampMonotonic=11000000";
        assert_eq!(decide(&show("ActiveState=activating\nInactiveExitTimestampMonotonic=10000000", "ActiveState=inactive"), 12_000_000), None);
        assert_eq!(decide(&show(up, "ActiveState=inactive\nExecMainStartTimestampMonotonic=0"), 11_200_000), None);
        assert_eq!(decide(&show(up, "ActiveState=inactive\nExecMainStartTimestampMonotonic=11100000"), 12_000_000), Some(true));
        assert_eq!(decide(&show(up, "ActiveState=inactive\nExecMainStartTimestampMonotonic=5000000"), 12_000_000), Some(false));
        assert_eq!(decide(&show(up, "ActiveState=inactive\nExecMainStartTimestampMonotonic=0"), 12_000_000), Some(false));
        assert_eq!(decide(&show(up, "ActiveState=activating\nSubState=condition\nExecMainStartTimestampMonotonic=0"), 12_000_000), None);
    }
}
