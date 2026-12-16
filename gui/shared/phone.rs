//! Phone state shared by nami-desktop (KDE Connect, `desktop/phone`) and Settings.
//! nami-desktop writes it as JSON to `$XDG_RUNTIME_DIR/nami-desktop-phone`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// `on` defaults to false so no phone connects until turned on; features default to true.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Wanted {
    pub on: bool,
    pub notifications: bool,
    pub clipboard: bool,
    pub files: bool,
    pub battery: bool,
}

impl Default for Wanted {
    fn default() -> Self {
        Wanted { on: false, notifications: true, clipboard: true, files: true, battery: true }
    }
}

impl Wanted {
    pub fn of(said: &serde_json::Value) -> Wanted {
        let d = Wanted::default();
        let get = |k: &str, or: bool| said[k].as_bool().unwrap_or(or);
        Wanted { on: get("on", d.on), notifications: get("notifications", d.notifications), clipboard: get("clipboard", d.clipboard), files: get("files", d.files), battery: get("battery", d.battery) }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Pairing {
    pub code: String,
    pub theirs: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
    pub charging: bool,
    pub pairing: Option<Pairing>,
    pub can_ring: bool,
    pub can_share: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    pub problem: Option<String>,
    pub name: String,
    pub id: String,
    pub phones: Vec<Phone>,
    pub files: bool,
    pub port: Option<u16>,
}

impl Status {
    /// Target of Ring and Send.
    pub fn connected(&self) -> Option<&Phone> {
        self.phones.iter().find(|p| p.paired && p.connected)
    }
}

pub fn file() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join("nami-desktop-phone")
}

/// Empty if nami-desktop isn't running or phones are off.
pub fn read() -> Status {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn write(status: &Status) {
    let Ok(text) = serde_json::to_string(status) else { return };
    let path = file();
    let part = path.with_extension("part");
    if std::fs::write(&part, text).is_ok() {
        let _ = std::fs::rename(&part, &path);
    }
}

pub fn battery_said(p: &Phone) -> Option<String> {
    p.battery.map(|b| if p.charging { format!("{b}%, charging") } else { format!("{b}%") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wanted_from_the_file() {
        assert_eq!(Wanted::of(&serde_json::Value::Null), Wanted::default());
        let w = Wanted::of(&serde_json::json!({ "on": true, "clipboard": false }));
        assert!(w.on && !w.clipboard && w.notifications && w.files && w.battery);
    }

    #[test]
    fn the_connected_phone() {
        let mut s = Status::default();
        s.phones.push(Phone { id: "a".into(), connected: true, ..Default::default() });
        assert!(s.connected().is_none());
        s.phones.push(Phone { id: "b".into(), paired: true, connected: true, battery: Some(40), charging: true, ..Default::default() });
        assert_eq!(s.connected().map(|p| p.id.as_str()), Some("b"));
        assert_eq!(battery_said(&s.phones[1]).as_deref(), Some("40%, charging"));
    }
}
