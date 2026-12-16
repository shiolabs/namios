//! Receiving files from nearby devices: off, everyone for 10 minutes, or everyone.
//! The receiver (LocalSend) runs as the user unit nami-receiving.service; enabled when always on,
//! only started for the timed mode. When off, nothing listens.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const UNIT: &str = "nami-receiving.service";
pub const A_WHILE: u64 = 600;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Off,
    Until(u64),
    Everyone,
}

impl Mode {
    pub fn on(self) -> bool {
        self != Mode::Off
    }

    pub fn said(self, now: u64) -> String {
        match self {
            Mode::Off => "Off".into(),
            Mode::Everyone => "Everyone".into(),
            Mode::Until(until) => {
                let minutes = until.saturating_sub(now).div_ceil(60).max(1);
                format!("{minutes} min left")
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub there: bool,
    pub mode: Mode,
    pub name: String,
    pub problem: Option<String>,
}

fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
}

pub fn until_file() -> PathBuf {
    runtime().join("nami-receiving-until")
}

pub fn problem_file() -> PathBuf {
    runtime().join("nami-receiving-problem")
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Debug builds honour `NAMI_RECEIVING_NAME` for screenshots.
pub fn name() -> String {
    if cfg!(debug_assertions)
        && let Some(name) = std::env::var("NAMI_RECEIVING_NAME").ok().filter(|n| !n.is_empty())
    {
        return name;
    }
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string();
    if host.is_empty() { "namiOS".into() } else { host }
}

/// Enabled means Everyone; active but not enabled means timed, or Everyone without an until file.
pub fn mode_of(enabled: bool, active: bool, until: Option<u64>, now: u64) -> Mode {
    match (active, until) {
        (false, _) => Mode::Off,
        (true, Some(t)) if !enabled => {
            if t > now {
                Mode::Until(t)
            } else {
                Mode::Off
            }
        }
        (true, _) => Mode::Everyone,
    }
}

fn systemctl(args: &[&str]) -> String {
    crate::bounded::text("systemctl", &[&["--user"], args].concat(), Duration::from_secs(10)).trim().to_string()
}

pub fn read() -> Status {
    let said = systemctl(&["show", "-p", "LoadState", "-p", "UnitFileState", "-p", "ActiveState", UNIT]);
    let field = |key: &str| said.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).unwrap_or("").to_string();
    let there = field("LoadState") == "loaded";
    if !there {
        return Status { there, name: name(), ..Status::default() };
    }
    let enabled = field("UnitFileState") == "enabled";
    let active = matches!(field("ActiveState").as_str(), "active" | "activating" | "reloading");
    let until = std::fs::read_to_string(until_file()).ok().and_then(|t| t.trim().parse().ok());
    let problem = std::fs::read_to_string(problem_file()).ok().map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    Status { there, mode: mode_of(enabled, active, until, now()), name: name(), problem }
}

/// Blocking (systemctl): call off the UI thread.
pub fn set(mode: Mode) {
    let _ = std::fs::remove_file(problem_file());
    match mode {
        Mode::Off => {
            systemctl(&["disable", "--now", UNIT]);
            let _ = std::fs::remove_file(until_file());
        }
        Mode::Until(until) => {
            let _ = std::fs::write(until_file(), until.to_string());
            systemctl(&["disable", UNIT]);
            systemctl(&["restart", UNIT]);
        }
        Mode::Everyone => {
            let _ = std::fs::remove_file(until_file());
            systemctl(&["enable", UNIT]);
            systemctl(&["restart", UNIT]);
        }
    }
}

pub fn for_a_while() -> Mode {
    Mode::Until(now() + A_WHILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_as_the_unit_is() {
        assert_eq!(mode_of(false, false, None, 100), Mode::Off);
        assert_eq!(mode_of(true, false, None, 100), Mode::Off);
        assert_eq!(mode_of(true, true, None, 100), Mode::Everyone);
        assert_eq!(mode_of(true, true, Some(50), 100), Mode::Everyone);
        assert_eq!(mode_of(false, true, Some(700), 100), Mode::Until(700));
        // Time's up while the unit finishes a transfer.
        assert_eq!(mode_of(false, true, Some(90), 100), Mode::Off);
        assert_eq!(mode_of(false, true, None, 100), Mode::Everyone);
    }

    #[test]
    fn said_as_control_center_says_it() {
        assert_eq!(Mode::Off.said(0), "Off");
        assert_eq!(Mode::Everyone.said(0), "Everyone");
        assert_eq!(Mode::Until(600).said(0), "10 min left");
        assert_eq!(Mode::Until(600).said(541), "1 min left");
        assert_eq!(Mode::Until(600).said(600), "1 min left");
    }
}
