//! Logic for the welcome's Try the Keys page: shortcut rows from niri's live binds (or defaults),
//! matching key presses to rows. The welcome holds niri's shortcuts meanwhile, so presses arrive here.

use crate::shortcuts::Bound;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Search,
    Switch,
    Close,
    Quit,
    All,
}

impl What {
    pub const ALL: [What; 5] = [What::Search, What::Switch, What::Close, What::Quit, What::All];

    pub fn name(self) -> &'static str {
        match self {
            What::Search => "Search",
            What::Switch => "Switch Apps",
            What::Close => "Close Window",
            What::Quit => "Quit App",
            What::All => "All Shortcuts",
        }
    }

    /// `action` is from `niri msg -j binds`.
    fn is(self, action: &str) -> bool {
        let spawns = |what: &str| action.starts_with("Spawn(") && action.contains(what);
        match self {
            What::Search => spawns("nami-desktop") && spawns("\"launcher\""),
            What::Switch => spawns("nami-desktop") && spawns("\"switcher\"") && !spawns("\"back\"") && !spawns("\"windows\""),
            What::Close => action == "CloseWindow",
            What::Quit => spawns("/etc/namios/windows") && spawns("\"quit\""),
            // (Super+Ctrl+/ is the same as a list: `keys list`.)
            What::All => spawns("nami-desktop") && spawns("\"keys\"") && !spawns("\"list\""),
        }
    }
}

/// `key` is the display form (`Super+Shift+/`).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub what: What,
    pub key: String,
}

impl Row {
    pub fn caps(&self) -> Vec<String> {
        let (mods, key) = Mods::parse(&self.key);
        let mut caps: Vec<String> = mods.names().into_iter().map(str::to_string).collect();
        caps.push(key);
        caps
    }
}

/// Without binds, the defaults for the key mode and layout.
pub fn rows(binds: Option<&[Bound]>, mac: bool, floating: bool) -> Vec<Row> {
    let Some(binds) = binds.filter(|b| !b.is_empty()) else { return usual(mac, floating) };
    let found: Vec<Row> = What::ALL
        .into_iter()
        .filter_map(|what| {
            let mut found: Vec<&Bound> = binds.iter().filter(|b| what.is(&b.action)).collect();
            // Prefer a titled bind, then one on Super, then the shortest.
            found.sort_by_key(|b| (b.title.is_none(), !b.key.starts_with("Super+"), b.key.len()));
            let key = match found.first() {
                Some(b) => crate::shortcuts::said(&b.key),
                // In Mac mode Super+W goes to the app, so niri has no bind for it.
                None if what == What::Close && mac => "Super+W".to_string(),
                None => return None,
            };
            Some(Row { what, key })
        })
        .collect();
    // None found means a custom niri config: show the defaults, not an empty page.
    if found.is_empty() { usual(mac, floating) } else { found }
}

/// As namios-shell, namios-windows and keys-mac.kdl bind them.
fn usual(mac: bool, floating: bool) -> Vec<Row> {
    let row = |what, key: &str| Row { what, key: key.to_string() };
    let mut rows = vec![row(What::Search, "Super+Space"), row(What::Switch, "Super+Tab")];
    if mac || floating {
        rows.push(row(What::Close, "Super+W"));
        rows.push(row(What::Quit, "Super+Q"));
    } else {
        // Scrolling: Super+Q closes a window; no Quit App.
        rows.push(row(What::Close, "Super+Q"));
    }
    rows.push(row(What::All, "Super+Shift+/"));
    rows
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub super_: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub fn parse(combo: &str) -> (Mods, String) {
        let mut mods = Mods::default();
        let mut rest = combo;
        while let Some((first, after)) = rest.split_once('+') {
            // The key itself may be "+".
            if after.is_empty() {
                break;
            }
            match first.trim() {
                "Super" | "Mod" => mods.super_ = true,
                "Ctrl" => mods.ctrl = true,
                "Shift" => mods.shift = true,
                "Alt" => mods.alt = true,
                _ => break,
            }
            rest = after;
        }
        (mods, rest.trim().to_string())
    }

    pub fn names(&self) -> Vec<&'static str> {
        [(self.super_, "Super"), (self.ctrl, "Ctrl"), (self.shift, "Shift"), (self.alt, "Alt")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect()
    }
}

/// Lowercase; shifted symbols map to their unshifted key (`?` → `/`).
pub fn plain(key: &str) -> String {
    let key = key.to_lowercase();
    let unshifted = match key.as_str() {
        "?" => "/",
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "<" => ",",
        ">" => ".",
        "slash" => "/",
        other => other,
    };
    unshifted.to_string()
}

/// Mac mode: Super not held by niri arrives as Ctrl. gpui reports Super+Shift+/ as Super + `?`
/// without Shift, so Shift+symbol rows also match without Shift.
pub fn pressed(rows: &[Row], key: &str, held: Mods, mac: bool) -> Option<What> {
    let typed = key;
    let key = plain(key);
    let symbol = typed.chars().count() == 1 && !typed.chars().all(char::is_alphanumeric);
    rows.iter()
        .find(|row| {
            let (mods, k) = Mods::parse(&row.key);
            // Typed char equals the row's key: Shift really wasn't held.
            let shifted = symbol && typed != k && mods.shift && held == Mods { shift: false, ..mods };
            if row.what == What::All && typed == "?" && (held == mods || shifted) {
                return true;
            }
            if plain(&k) != key {
                return false;
            }
            held == mods || shifted || (mac && row.what == What::Close && mods == Mods { super_: true, ..Mods::default() } && held == Mods { ctrl: true, ..Mods::default() })
        })
        .map(|row| row.what)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(key: &str, title: Option<&str>, action: &str) -> Bound {
        Bound { key: key.into(), title: title.map(str::to_string), action: action.into() }
    }

    const LAUNCHER: &str = r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "launcher"])"#;
    const SWITCHER: &str = r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "switcher"])"#;
    const BACK: &str = r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "switcher", "back"])"#;
    const QUIT: &str = r#"Spawn(["/etc/namios/windows", "quit"])"#;
    const KEYS: &str = r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "keys"])"#;
    const KEYS_LIST: &str = r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "keys", "list"])"#;

    fn said(rows: &[Row]) -> Vec<(&'static str, &str)> {
        rows.iter().map(|r| (r.what.name(), r.key.as_str())).collect()
    }

    #[test]
    fn a_macs_keys_from_niri() {
        let binds = [
            b("Super+Shift+/", Some("Keyboard shortcuts"), KEYS),
            b("Super+Ctrl+/", Some("Keyboard shortcuts as a list"), KEYS_LIST),
            b("Super+D", None, LAUNCHER),
            b("Super+Space", Some("Search apps, files, settings and commands"), LAUNCHER),
            b("Alt+Tab", Some("Go between apps"), SWITCHER),
            b("Super+Shift+Tab", None, BACK),
            b("Super+Tab", Some("Go between apps"), SWITCHER),
            b("Super+Q", Some("Quit the app"), QUIT),
            b("Super+H", Some("Hide the app"), "HideApp"),
        ];
        let rows = rows(Some(&binds), true, true);
        assert_eq!(said(&rows), [("Search", "Super+Space"), ("Switch Apps", "Super+Tab"), ("Close Window", "Super+W"), ("Quit App", "Super+Q"), ("All Shortcuts", "Super+Shift+/")]);
    }

    #[test]
    fn linux_keys_by_how_windows_go() {
        let common = [b("Super+Space", Some("Search"), LAUNCHER), b("Super+Tab", Some("Go between apps"), SWITCHER), b("Super+Shift+/", Some("Keyboard shortcuts"), KEYS)];
        let mut scrolling = common.to_vec();
        scrolling.push(b("Super+Q", Some("Close the window"), "CloseWindow"));
        scrolling.push(b("Super+W", None, "ToggleColumnTabbedDisplay"));
        assert_eq!(said(&rows(Some(&scrolling), false, false)), [("Search", "Super+Space"), ("Switch Apps", "Super+Tab"), ("Close Window", "Super+Q"), ("All Shortcuts", "Super+Shift+/")]);
        let mut floating = common.to_vec();
        floating.push(b("Super+W", Some("Close the window"), "CloseWindow"));
        floating.push(b("Super+Q", Some("Quit this app"), QUIT));
        assert_eq!(said(&rows(Some(&floating), false, true)), [("Search", "Super+Space"), ("Switch Apps", "Super+Tab"), ("Close Window", "Super+W"), ("Quit App", "Super+Q"), ("All Shortcuts", "Super+Shift+/")]);
        let mut moved = floating.clone();
        moved[0] = b("Super+Alt+Space", Some("Search"), LAUNCHER);
        assert_eq!(rows(Some(&moved), false, true)[0].key, "Super+Alt+Space");
        let mut nordic = floating.clone();
        nordic[2] = b("Super+Shift+plus", Some("Keyboard shortcuts"), KEYS);
        assert_eq!(rows(Some(&nordic), false, true).last().map(|r| r.key.as_str()), Some("Super+Shift++"));
    }

    #[test]
    fn without_niri_as_namios_binds_them() {
        assert_eq!(said(&rows(None, true, false)), said(&rows(None, false, true)));
        assert_eq!(said(&rows(None, false, false))[2], ("Close Window", "Super+Q"));
        assert_eq!(rows(None, false, false).len(), 4);
        assert_eq!(rows(Some(&[]), true, true).len(), 5);
        assert_eq!(rows(Some(&[b("Super+H", None, "FocusColumnLeft")]), false, true).len(), 5);
    }

    #[test]
    fn presses_matched() {
        let rows = rows(None, true, true);
        let sup = Mods { super_: true, ..Mods::default() };
        let sup_shift = Mods { super_: true, shift: true, ..Mods::default() };
        assert_eq!(pressed(&rows, "space", sup, true), Some(What::Search));
        assert_eq!(pressed(&rows, "tab", sup, true), Some(What::Switch));
        assert_eq!(pressed(&rows, "q", sup, true), Some(What::Quit));
        assert_eq!(pressed(&rows, "w", sup, true), Some(What::Close));
        assert_eq!(pressed(&rows, "/", sup_shift, true), Some(What::All));
        assert_eq!(pressed(&rows, "?", sup_shift, true), Some(What::All));
        // gpui drops Shift except for capital letters (keystroke_from_xkb). Regression test.
        assert_eq!(pressed(&rows, "?", sup, true), Some(What::All));
        assert_eq!(pressed(&rows, "?", sup, false), Some(What::All));
        assert_eq!(pressed(&rows, "/", sup, true), None);
        assert_eq!(pressed(&rows, "?", Mods::default(), true), None);
        // Where ? is Shift and +, niri names the physical key: Super+Shift++.
        let nordic = [Row { what: What::All, key: "Super+Shift++".into() }];
        assert_eq!(pressed(&nordic, "?", sup, true), Some(What::All));
        assert_eq!(pressed(&nordic, "+", sup, true), None);
        assert_eq!(pressed(&rows, "q", Mods::default(), true), None);
        assert_eq!(pressed(&rows, "q", sup_shift, true), None);
        assert_eq!(pressed(&rows, "space", Mods { super_: true, alt: true, ..Mods::default() }, true), None);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        assert_eq!(pressed(&rows, "w", ctrl, true), Some(What::Close));
        assert_eq!(pressed(&rows, "w", ctrl, false), None);
    }

    #[test]
    fn keycaps() {
        assert_eq!(Row { what: What::All, key: "Super+Shift+/".into() }.caps(), ["Super", "Shift", "/"]);
        assert_eq!(Row { what: What::Search, key: "Super+Space".into() }.caps(), ["Super", "Space"]);
        assert_eq!(Mods::parse("Ctrl+Alt++"), (Mods { ctrl: true, alt: true, ..Mods::default() }, "+".to_string()));
    }
}
