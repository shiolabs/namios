//! Keyboard shortcuts: the configurable ones (written to niri's config) and niri's current binds.

pub struct Shortcut {
    pub key: &'static str,
    pub label: &'static str,
    pub default: &'static str,
    /// From namios-shell's /etc/namios/keys-mac.kdl.
    pub mac: &'static str,
    pub action: &'static str,
}

const fn s(key: &'static str, label: &'static str, default: &'static str, mac: &'static str, action: &'static str) -> Shortcut {
    Shortcut { key, label, default, mac, action }
}

pub const ALL: &[Shortcut] = &[
    s("launcher", "Search", "Mod+Space", "Mod+Space", r#"spawn "/run/current-system/sw/bin/nami-desktop" "launcher";"#),
    s("all-apps", "All Apps", "Mod+Shift+A", "Mod+Alt+Space", r#"spawn "/run/current-system/sw/bin/nami-desktop" "all-apps";"#),
    s("clipboard", "Clipboard History", "Mod+V", "Mod+Alt+V", r#"spawn "/run/current-system/sw/bin/nami-desktop" "clipboard";"#),
    s("share", "Share Selection or Clipboard", "Mod+S", "Mod+Alt+S", r#"spawn "/run/current-system/sw/bin/nami-desktop" "share";"#),
    s("notifications", "Notifications", "Mod+N", "Mod+Alt+N", r#"spawn "/run/current-system/sw/bin/nami-desktop" "notifications";"#),
    s("focus", "Turn Do Not Disturb On or Off", "Mod+Shift+N", "Mod+Alt+Shift+N", r#"spawn "/run/current-system/sw/bin/nami-desktop" "focus";"#),
    s("settings", "Settings", "Mod+Comma", "Mod+Alt+Comma", r#"spawn "/run/current-system/sw/bin/nami-desktop" "settings";"#),
    s("controls", "Control Center", "Mod+A", "Mod+Alt+A", r#"spawn "/run/current-system/sw/bin/nami-desktop" "controls";"#),
    s("calendar", "Calendar", "Mod+Shift+C", "Mod+Alt+C", r#"spawn "/run/current-system/sw/bin/nami-desktop" "calendar";"#),
    s("desktop-menu", "Desktop Menu", "Mod+Shift+M", "Mod+Alt+M", r#"spawn "/run/current-system/sw/bin/nami-desktop" "desktop-menu";"#),
    // Same key in both modes; no app uses it.
    s("menu-bar", "Move Focus to the Menu Bar", "Ctrl+F2", "Ctrl+F2", r#"spawn "/run/current-system/sw/bin/nami-desktop" "menu-bar";"#),
    s("emoji", "Emoji & Symbols", "Mod+Period", "Mod+Ctrl+Space", r#"spawn "/run/current-system/sw/bin/nami-desktop" "emoji";"#),
    s("next-layout", "Next Keyboard Layout", "Mod+Shift+Space", "Mod+Shift+Space", r#"switch-layout "next";"#),
    s("processes", "System Monitor", "Ctrl+Shift+Escape", "Ctrl+Shift+Escape", r#"spawn "/run/current-system/sw/bin/nami-desktop" "processes";"#),
    s("lock", "Lock Screen", "Super+Alt+L", "Mod+Ctrl+Q", r#"spawn "/run/current-system/sw/bin/nami-desktop" "lock";"#),
    s("screens", "Display Mode", "Mod+P", "Mod+Alt+P", r#"spawn "/etc/namios/screens" "pick";"#),
    s("terminal", "Terminal", "Mod+T", "Mod+Alt+T", r#"spawn "ghostty";"#),
    s("files", "Files", "Mod+E", "Mod+Alt+E", r#"spawn "nautilus";"#),
    s("browser", "Web Browser", "Mod+B", "Mod+Alt+B", r#"spawn "/run/current-system/sw/bin/nami-desktop" "browser";"#),
    s("overview", "Show All Windows", "Mod+O", "Mod+Ctrl+O", "toggle-overview;"),
    s("screenshot", "Screenshot of Selected Area", "Print", "Print", "screenshot show-pointer=false;"),
    s("screenshot-screen", "Screenshot of Entire Screen", "Mod+Shift+3", "Mod+Shift+3", "screenshot-screen show-pointer=false;"),
    s("screenshot-window", "Screenshot of Window", "Mod+Shift+W", "Alt+Print", "screenshot-window;"),
    s("capture", "Screenshot and Recording Options", "Mod+Shift+5", "Mod+Shift+5", r#"spawn "/run/current-system/sw/bin/nami-desktop" "capture";"#),
    s("text", "Extract Text", "Mod+Shift+O", "Mod+Alt+O", r#"spawn "/run/current-system/sw/bin/nami-desktop" "text";"#),
    s("record", "Start or Stop Screen Recording", "Mod+Shift+R", "Mod+Alt+R", r#"spawn "/run/current-system/sw/bin/nami-desktop" "record";"#),
];

impl Shortcut {
    pub fn usual(&self, mac: bool) -> &'static str {
        if mac { self.mac } else { self.default }
    }

    /// Whether it works with another package's shell: it opens nothing of our own. (The lock is
    /// whichever the desktop has.)
    pub fn with_any_shell(&self) -> bool {
        self.key == "lock" || !self.action.contains("nami-desktop")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    /// As pressed on the active layout ("Super+Shift+7" for the bind on `/`, on Danish).
    pub key: String,
    pub title: Option<String>,
    pub action: String,
}

/// `None` if niri can't be queried.
pub fn bound() -> Option<(Vec<Bound>, bool)> {
    let said = crate::bounded::text("niri", &["msg", "-j", "binds"], std::time::Duration::from_secs(3));
    of_json(&said)
}

fn of_json(said: &str) -> Option<(Vec<Bound>, bool)> {
    let v: serde_json::Value = serde_json::from_str(said.trim()).ok()?;
    let key = |b: &serde_json::Value| Some(b["here"].as_str().map(on_this_layout).unwrap_or(b["key"].as_str()?.to_string()));
    let binds = v["binds"].as_array()?.iter().filter_map(|b| Some(Bound { key: key(b)?, title: b["title"].as_str().map(str::to_string), action: b["action"].as_str().unwrap_or("").to_string() })).collect();
    Some((binds, v["mac_keys"].as_bool().unwrap_or(false)))
}

/// A dead key, by what's on it.
pub fn dead(keysym: &str) -> Option<&'static str> {
    Some(match keysym {
        "dead_grave" => "`",
        "dead_acute" => "´",
        "dead_circumflex" => "^",
        "dead_tilde" => "~",
        "dead_diaeresis" => "¨",
        "dead_cedilla" => "¸",
        "dead_caron" => "ˇ",
        "dead_abovering" => "°",
        _ => return None,
    })
}

/// niri says a dead key by its name, any other by its character.
fn on_this_layout(here: &str) -> String {
    match here.rsplit_once('+').and_then(|(mods, key)| Some((mods, dead(key)?))) {
        Some((mods, key)) => format!("{mods}+{key}"),
        None => here.to_string(),
    }
}

pub fn key_for<'a>(binds: &'a [Bound], wanted: impl Fn(&str) -> bool) -> Option<&'a str> {
    binds.iter().find(|b| wanted(&b.action)).map(|b| b.key.as_str())
}

/// Super is sent as Ctrl in Mac key mode, so these are the usual Ctrl shortcuts.
pub const IN_APPS: &[(&str, &str)] = &[
    ("Super+C", "Copy"),
    ("Super+X", "Cut"),
    ("Super+V", "Paste"),
    ("Super+Z", "Undo"),
    ("Super+Shift+Z", "Redo"),
    ("Super+A", "Select All"),
    ("Super+F", "Find"),
    ("Super+S", "Save"),
    ("Super+O", "Open"),
    ("Super+P", "Print"),
    ("Super+N", "New Window"),
    ("Super+T", "New Tab"),
    ("Super+W", "Close Tab or Window"),
    ("Super+R", "Reload"),
    ("Super+L", "Go to Address Bar"),
    ("Super+=", "Zoom In"),
    ("Super+-", "Zoom Out"),
    ("Super+0", "Actual Size"),
    ("Super+Left", "Move to Beginning of Line"),
    ("Super+Right", "Move to End of Line"),
    ("Super+Up", "Move to Top"),
    ("Super+Down", "Move to Bottom"),
    ("Super+BackSpace", "Delete to Beginning of Line"),
    ("Alt+Left or Right", "Move One Word Back or Forward"),
    ("Alt+BackSpace", "Delete Previous Word"),
    ("Super+[ or ]", "Back or Forward"),
    ("Super+,", "App Settings"),
];

/// From namios-shell's `mac-keys`.
pub const IN_FILES: &[(&str, &str)] = &[
    ("Super+BackSpace", "Move to Trash"),
    ("Super+Shift+G", "Go to Folder"),
    ("Super+Up or Down", "Open Enclosing or Selected Folder"),
    ("Super+I", "Get Info"),
];

/// Keys with the same title share a row; in Mac key mode adds app shortcuts niri doesn't bind.
pub fn groups(binds: &[Bound], mac: bool) -> Vec<(&'static str, Vec<(String, String)>)> {
    let mut groups: Vec<(&'static str, Vec<(String, String)>)> = Vec::new();
    if mac {
        let taken = |key: &str| binds.iter().any(|b| b.key.eq_ignore_ascii_case(key));
        let apps: Vec<(String, String)> = IN_APPS.iter().filter(|(key, _)| !taken(key)).map(|(k, w)| (k.to_string(), w.to_string())).collect();
        if !apps.is_empty() {
            groups.push(("In Apps", apps));
        }
        let files: Vec<(String, String)> = IN_FILES.iter().filter(|(key, _)| !taken(key)).map(|(k, w)| (k.to_string(), w.to_string())).collect();
        if !files.is_empty() {
            groups.push(("In Files", files));
        }
    }
    for b in binds {
        let Some(title) = b.title.as_deref().filter(|t| !t.is_empty()) else { continue };
        let group = group_of(&b.action);
        let at = match groups.iter().position(|(g, _)| *g == group) {
            Some(at) => at,
            None => {
                groups.push((group, Vec::new()));
                groups.len() - 1
            }
        };
        let rows = &mut groups[at].1;
        match rows.iter_mut().find(|(_, what)| what == title) {
            Some((keys, _)) if !keys.split(" or ").any(|k| k == b.key) => *keys = format!("{keys} or {}", b.key),
            Some(_) => {}
            None => rows.push((b.key.clone(), title.to_string())),
        }
    }
    let order = ["In Apps", "In Files", "Windows", "Desktop", "Apps", "Screenshots", "Accessibility"];
    groups.sort_by_key(|(g, _)| order.iter().position(|o| o == g).unwrap_or(order.len()));
    groups
}

fn group_of(action: &str) -> &'static str {
    let spawns = |what: &str| action.starts_with("Spawn(") && action.contains(what);
    if action.starts_with("Screenshot") || spawns("\"capture\"") || spawns("\"record\"") {
        "Screenshots"
    } else if action.starts_with("Zoom") || spawns("\"screen-reader\"") {
        "Accessibility"
    } else if spawns("\"switcher\"") || spawns("/etc/namios/windows") {
        "Windows"
    } else if action.starts_with("Spawn(") && !action.contains("nami-desktop") && !action.contains("/etc/namios/") {
        "Apps"
    } else if action.starts_with("Spawn(") || action.starts_with("SwitchLayout") || action.starts_with("Quit") || action.starts_with("PowerOff") {
        "Desktop"
    } else {
        "Windows"
    }
}

pub fn said(key: &str) -> String {
    let mut shown = key.replace("Mod+", "Super+");
    // niri uses keysym names, often lowercase.
    let at = shown.rfind('+').map_or(0, |i| i + 1);
    let last = shown[at..].to_string();
    let last = match last.as_str() {
        "comma" | "Comma" => ",".to_string(),
        "slash" | "Slash" => "/".to_string(),
        "grave" | "Grave" => "`".to_string(),
        // Keysyms from other layouts (`?` is Shift+plus on Danish).
        "plus" | "Plus" => "+".to_string(),
        "apostrophe" | "Apostrophe" => "'".to_string(),
        "semicolon" | "Semicolon" => ";".to_string(),
        "backslash" | "Backslash" => "\\".to_string(),
        "less" | "Less" => "<".to_string(),
        "numbersign" | "Numbersign" => "#".to_string(),
        "ssharp" => "ß".to_string(),
        "space" => "Space".to_string(),
        other => {
            let mut letters = other.chars();
            letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
        }
    };
    shown.truncate(at);
    shown + &last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(key: &str, title: Option<&str>, action: &str) -> Bound {
        Bound { key: key.into(), title: title.map(str::to_string), action: action.into() }
    }

    #[test]
    fn what_another_shell_keeps() {
        let kept: Vec<&str> = ALL.iter().filter(|s| s.with_any_shell()).map(|s| s.key).collect();
        assert_eq!(kept, ["next-layout", "lock", "screens", "terminal", "files", "overview", "screenshot", "screenshot-screen", "screenshot-window"]);
    }

    #[test]
    fn as_niri_says_them() {
        let said = r#"{"binds":[{"key":"Super+Shift+T","title":"Windows: Scrolling, Tiling or Floating","action":"Spawn([\"/etc/namios/windows\", \"toggle\"])"},{"key":"Super+H","title":null,"action":"FocusColumnLeft"}],"mac_keys":true}"#;
        let (binds, mac) = of_json(said).unwrap();
        assert!(mac && binds.len() == 2 && binds[1].title.is_none());
        assert!(of_json("not niri's").is_none());
        let dk = r#"{"binds":[{"key":"Super+Shift+/","here":"Super+Shift+7","title":null,"action":"ShowHotkeyOverlay"}],"mac_keys":false}"#;
        assert_eq!(of_json(dk).unwrap().0[0].key, "Super+Shift+7");
        assert_eq!(["Super+dead_circumflex", "Super++", "Super+½"].map(on_this_layout), ["Super+^", "Super++", "Super+½"]);
    }

    #[test]
    fn grouped_with_a_macs_keys_in_apps() {
        let binds = [
            b("Super+Space", Some("Search"), "Spawn([\"/run/current-system/sw/bin/nami-desktop\", \"launcher\"])"),
            b("Super+Q", Some("Quit the app"), "Spawn([\"/etc/namios/windows\", \"quit\"])"),
            b("Super+Shift+4", Some("Screenshot of selected area"), "Screenshot(false, None)"),
            b("Print", Some("Screenshot of selected area"), "Screenshot(false, None)"),
            b("Super+Alt+T", Some("Open a terminal"), "Spawn([\"ghostty\"])"),
            b("Super+J", None, "FocusWindowDown"),
            b("Super+O", Some("See all windows"), "ToggleOverview"),
            b("Super+Alt+8", Some("Zoom: on or off"), "ZoomToggle"),
        ];
        let groups = groups(&binds, true);
        let names: Vec<&str> = groups.iter().map(|(g, _)| *g).collect();
        assert_eq!(names, ["In Apps", "In Files", "Windows", "Desktop", "Apps", "Screenshots", "Accessibility"]);
        let apps = &groups[0].1;
        assert!(apps.iter().any(|(k, w)| k == "Super+C" && w == "Copy"));
        assert!(apps.iter().any(|(k, w)| k == "Alt+Left or Right" && w == "Move One Word Back or Forward"));
        assert!(!apps.iter().any(|(k, _)| k == "Super+O"));
        assert!(groups[1].1.iter().any(|(k, w)| k == "Super+BackSpace" && w == "Move to Trash"));
        assert_eq!(groups[5].1,[("Super+Shift+4 or Print".to_string(), "Screenshot of selected area".to_string())]);
        assert!(!super::groups(&binds, false).iter().any(|(g, _)| *g == "In Apps"));
    }

    #[test]
    fn keys_as_they_are_said() {
        assert_eq!(said("Mod+Alt+Comma"), "Super+Alt+,");
        assert_eq!(said("Mod+Shift+t"), "Super+Shift+T");
        assert_eq!(said("Print"), "Print");
        assert_eq!(said("Super+Shift+plus"), "Super+Shift++");
        assert_eq!(said("Super+Shift+/"), "Super+Shift+/");
        // In Mac mode no shortcut uses Super + a single key: those belong to apps.
        for s in ALL {
            let alone = s.mac.strip_prefix("Mod+").is_some_and(|k| k.len() == 1);
            assert!(!alone, "{}", s.mac);
        }
    }
}
