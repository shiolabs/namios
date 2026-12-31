//! Window-arranging shortcuts for Tiling and Scrolling: grouped for Settings and the subset taught
//! on the welcome. Keys come from niri's live binds; without niri, the shipped configs are parsed
//! (merged as niri merges them) rather than keeping a list that could drift.

use crate::shortcuts::Bound;

/// Tiling has no columns: stacking, centring and column-width keys do nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Scrolling,
    Tiling,
    Floating,
}

impl Layout {
    pub fn of(mode: &str) -> Layout {
        match mode {
            "tiling" => Layout::Tiling,
            "floating" => Layout::Floating,
            _ => Layout::Scrolling,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Layout::Scrolling => "Scrolling",
            Layout::Tiling => "Tiling",
            Layout::Floating => "Floating",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Between,
    Move,
    Size,
    Stack,
    Floating,
    Workspaces,
    MissionControl,
}

impl Group {
    pub const ALL: [Group; 7] = [Group::Between, Group::Move, Group::Size, Group::Stack, Group::Floating, Group::Workspaces, Group::MissionControl];

    pub fn name(self) -> &'static str {
        match self {
            Group::Between => "Move Between Windows",
            Group::Move => "Move Windows",
            Group::Size => "Size",
            Group::Stack => "Stack and Tabs",
            Group::Floating => "Floating",
            Group::Workspaces => "Workspaces",
            Group::MissionControl => "All Windows",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Where {
    Both,
    Scrolling,
    All,
    /// Workspaces side by side (niri patch desktop/niri/27).
    Sideways,
}

/// (niri action, argument filter, group, label when the bind has no title, layouts).
const ACTIONS: &[(&str, Arg, Group, &str, Where)] = &[
    ("FocusColumnLeft", Arg::Any, Group::Between, "Go to the window on the left", Where::Both),
    ("FocusColumnRight", Arg::Any, Group::Between, "Go to the window on the right", Where::Both),
    ("FocusWindowUp", Arg::Any, Group::Between, "Go to the window above", Where::Both),
    ("FocusWindowDown", Arg::Any, Group::Between, "Go to the window below", Where::Both),
    ("FocusColumnFirst", Arg::Any, Group::Between, "Go to the first window", Where::Scrolling),
    ("FocusColumnLast", Arg::Any, Group::Between, "Go to the last window", Where::Scrolling),
    ("FocusMonitorLeft", Arg::Any, Group::Between, "Go to the screen on the left", Where::Both),
    ("FocusMonitorRight", Arg::Any, Group::Between, "Go to the screen on the right", Where::Both),
    ("MoveColumnLeft", Arg::Any, Group::Move, "Move the window left", Where::Both),
    ("MoveColumnRight", Arg::Any, Group::Move, "Move the window right", Where::Both),
    ("MoveWindowUp", Arg::Any, Group::Move, "Move the window up", Where::Both),
    ("MoveWindowDown", Arg::Any, Group::Move, "Move the window down", Where::Both),
    ("MoveColumnToFirst", Arg::Any, Group::Move, "Move the window to the start", Where::Scrolling),
    ("MoveColumnToLast", Arg::Any, Group::Move, "Move the window to the end", Where::Scrolling),
    ("MoveColumnToMonitorLeft", Arg::Any, Group::Move, "Move the window to the screen on the left", Where::Both),
    ("MoveColumnToMonitorRight", Arg::Any, Group::Move, "Move the window to the screen on the right", Where::Both),
    ("SwitchPresetColumnWidth", Arg::Any, Group::Size, "Change the window's width", Where::Scrolling),
    ("SetColumnWidth", Arg::Less, Group::Size, "Narrower", Where::Both),
    ("SetWindowWidth", Arg::Less, Group::Size, "Narrower", Where::Both),
    ("SetColumnWidth", Arg::More, Group::Size, "Wider", Where::Both),
    ("SetWindowWidth", Arg::More, Group::Size, "Wider", Where::Both),
    ("SetWindowHeight", Arg::Less, Group::Size, "Shorter", Where::Both),
    ("SetWindowHeight", Arg::More, Group::Size, "Taller", Where::Both),
    ("SwitchPresetWindowHeight", Arg::Any, Group::Size, "Change the window's height", Where::Scrolling),
    ("ResetWindowHeight", Arg::Any, Group::Size, "Reset the window's height", Where::Scrolling),
    ("MaximizeColumn", Arg::Any, Group::Size, "Make the window full width", Where::Scrolling),
    ("MaximizeWindowToEdges", Arg::Any, Group::Size, "Fill the screen, and back", Where::All),
    ("CenterColumn", Arg::Any, Group::Size, "Center the window", Where::Scrolling),
    ("FullscreenWindow", Arg::Any, Group::Size, "Full screen", Where::All),
    ("ConsumeOrExpelWindowLeft", Arg::Any, Group::Stack, "Stack with the window on the left", Where::Scrolling),
    ("ConsumeOrExpelWindowRight", Arg::Any, Group::Stack, "Stack with the window on the right", Where::Scrolling),
    ("ConsumeWindowIntoColumn", Arg::Any, Group::Stack, "Stack the window", Where::Scrolling),
    ("ExpelWindowFromColumn", Arg::Any, Group::Stack, "Unstack the window", Where::Scrolling),
    ("ToggleColumnTabbedDisplay", Arg::Any, Group::Stack, "Show stacked windows as tabs", Where::Scrolling),
    ("ToggleWindowFloating", Arg::Any, Group::Floating, "Float the window, or put it back", Where::Both),
    ("SwitchFocusBetweenFloatingAndTiling", Arg::Any, Group::Floating, "Go between floating and other windows", Where::Both),
    ("SnapWindow", Arg::Named("Left"), Group::Floating, "Floating window: the left half", Where::All),
    ("SnapWindow", Arg::Named("Right"), Group::Floating, "Floating window: the right half", Where::All),
    ("SnapWindow", Arg::Named("Fill"), Group::Floating, "Floating window: fill the screen", Where::All),
    ("SnapWindow", Arg::Named("Restore"), Group::Floating, "Floating window: back where it was", Where::All),
    ("FocusWorkspaceDown", Arg::Any, Group::Workspaces, "Next workspace", Where::All),
    ("FocusWorkspaceUp", Arg::Any, Group::Workspaces, "Previous workspace", Where::All),
    ("FocusWorkspaceRight", Arg::Any, Group::Workspaces, "Workspace on the right", Where::Sideways),
    ("FocusWorkspaceLeft", Arg::Any, Group::Workspaces, "Workspace on the left", Where::Sideways),
    ("FocusWorkspace", Arg::Number, Group::Workspaces, "Workspace 1, 2, 3…", Where::All),
    ("FocusWorkspacePrevious", Arg::Any, Group::Workspaces, "The workspace before", Where::All),
    ("MoveColumnToWorkspaceDown", Arg::Any, Group::Workspaces, "Move the window to the next workspace", Where::All),
    ("MoveColumnToWorkspaceUp", Arg::Any, Group::Workspaces, "Move the window to the previous workspace", Where::All),
    ("MoveWindowToWorkspaceDown", Arg::Any, Group::Workspaces, "Move the window to the next workspace", Where::All),
    ("MoveWindowToWorkspaceUp", Arg::Any, Group::Workspaces, "Move the window to the previous workspace", Where::All),
    ("MoveColumnToWorkspace", Arg::Number, Group::Workspaces, "Move the window to workspace 1, 2, 3…", Where::All),
    ("MoveWindowToWorkspace", Arg::Number, Group::Workspaces, "Move the window to workspace 1, 2, 3…", Where::All),
    ("ToggleOverview", Arg::Any, Group::MissionControl, "See all windows", Where::All),
    ("OpenOverview", Arg::Any, Group::MissionControl, "See all windows", Where::All),
];

#[derive(Clone, Copy, PartialEq)]
enum Arg {
    Any,
    /// niri reports `-10%` as `AdjustProportion(-10.0)`.
    Less,
    More,
    /// All nine share one row.
    Number,
    /// Case-insensitive (`SnapWindow(Left)`).
    Named(&'static str),
}

impl Arg {
    fn fits(self, args: &str) -> bool {
        match self {
            Arg::Any => true,
            Arg::Less => args.contains('-'),
            Arg::More => !args.contains('-'),
            // Only workspace 1 matches; the others join its row.
            Arg::Number => number(args) == "1",
            Arg::Named(word) => args.to_lowercase().contains(&word.to_lowercase()),
        }
    }
}

/// `Index(4), true` → `4`.
fn number(args: &str) -> String {
    args.chars().filter(char::is_ascii_digit).collect()
}

fn which(action: &str) -> Option<usize> {
    let (name, args) = action.split_once('(').unwrap_or((action, ""));
    ACTIONS.iter().position(|(n, arg, ..)| *n == name && arg.fits(args))
}

fn another_number(action: &str) -> bool {
    let (name, args) = action.split_once('(').unwrap_or((action, ""));
    ACTIONS.iter().any(|(n, arg, ..)| *n == name && *arg == Arg::Number) && !number(args).is_empty() && !Arg::Number.fits(args)
}

fn applies(at: Where, layout: Layout) -> bool {
    match (at, layout) {
        (Where::All, _) => true,
        (Where::Both, l) => l != Layout::Floating,
        (Where::Scrolling, l) => l == Layout::Scrolling,
        (Where::Sideways, l) => l == Layout::Floating,
    }
}

/// Settings lists uncovered keys separately.
pub fn covers(action: &str, layout: Layout) -> bool {
    another_number(action) || which(action).is_some_and(|i| applies(ACTIONS[i].4, layout))
}

/// A titled bind's key first.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub group: Group,
    pub what: String,
    pub keys: Vec<String>,
    /// Our label regardless of title: the stable id the welcome looks rows up by.
    id: &'static str,
    titled: bool,
}

impl Row {
    pub fn said(&self) -> String {
        self.keys.join(" or ")
    }
}

/// Not wheel, touchpad or mouse.
fn a_key(key: &str) -> bool {
    !key.contains("Wheel") && !key.contains("Touchpad") && !key.contains("Mouse")
}

/// Without niri's binds, namiOS's shipped ones for this key mode.
pub fn guide(binds: Option<&[Bound]>, mac: bool, layout: Layout) -> Vec<(Group, Vec<Row>)> {
    let shipped;
    let binds = match binds.filter(|b| !b.is_empty()) {
        Some(binds) => binds,
        None => {
            shipped = shipped_binds(mac, layout);
            &shipped[..]
        }
    };
    rows_of(binds, layout)
}

fn rows_of(binds: &[Bound], layout: Layout) -> Vec<(Group, Vec<Row>)> {
    let mut found: Vec<(usize, Row)> = Vec::new();
    for b in binds.iter().filter(|b| a_key(&b.key)) {
        let Some(i) = which(&b.action) else { continue };
        let (_, arg, group, ours, at) = ACTIONS[i];
        if !applies(at, layout) {
            continue;
        }
        let mut key = crate::shortcuts::said(&b.key);
        if arg == Arg::Number {
            // Workspace 1's key stands for all: `Super+1, 2, 3…` (`Super+&, É, "…` on French).
            let mods = b.key.trim_end_matches(|c| c != '+');
            let nth = |n: &str| {
                let action = b.action.replacen("(1)", &format!("({n})"), 1);
                binds.iter().filter(|o| o.action == action).find_map(|o| o.key.strip_prefix(mods).filter(|k| !k.contains('+'))).unwrap_or(n).to_string()
            };
            key = format!("{key}, {}, {}…", nth("2"), nth("3"));
        }
        let title = b.title.as_deref().filter(|t| !t.is_empty());
        match found.iter_mut().find(|(_, r)| r.id == ours) {
            Some((_, row)) => {
                if row.keys.contains(&key) {
                    continue;
                }
                match title {
                    // The first titled bind names the row.
                    Some(title) if !row.titled => {
                        row.keys.insert(0, key);
                        row.what = title.to_string();
                        row.titled = true;
                    }
                    _ => row.keys.push(key),
                }
            }
            None => found.push((i, Row { group, what: title.unwrap_or(ours).to_string(), keys: vec![key], id: ours, titled: title.is_some() })),
        }
    }
    found.sort_by_key(|(i, r)| (r.group, ACTIONS.iter().position(|a| a.3 == r.id).unwrap_or(*i)));
    Group::ALL
        .into_iter()
        .filter_map(|g| {
            let rows: Vec<Row> = found.iter().filter(|(_, r)| r.group == g).map(|(_, r)| r.clone()).collect();
            (!rows.is_empty()).then_some((g, rows))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lesson {
    Go,
    Move,
    Full,
    Width,
    Stack,
    Float,
}

impl Lesson {
    pub const ALL: [Lesson; 6] = [Lesson::Go, Lesson::Move, Lesson::Full, Lesson::Width, Lesson::Stack, Lesson::Float];

    /// Read by tests/vm-quick.sh.
    pub fn word(self) -> &'static str {
        match self {
            Lesson::Go => "go",
            Lesson::Move => "move",
            Lesson::Full => "full",
            Lesson::Width => "width",
            Lesson::Stack => "stack",
            Lesson::Float => "float",
        }
    }
}

/// `shown`: one or two keys with the same modifiers; `keys`: every key that counts as trying it.
#[derive(Clone, Debug, PartialEq)]
pub struct Taught {
    pub lesson: Lesson,
    pub name: &'static str,
    pub shown: Vec<String>,
    pub keys: Vec<String>,
    pub about: String,
}

impl Taught {
    /// Shared modifiers once, then each key.
    pub fn caps(&self) -> Vec<String> {
        let mut caps: Vec<String> = Vec::new();
        for (i, combo) in self.shown.iter().enumerate() {
            let (mods, key) = crate::namios::try_keys::Mods::parse(combo);
            if i == 0 {
                caps.extend(mods.names().into_iter().map(str::to_string));
            }
            caps.push(arrow(&key));
        }
        caps
    }

    pub fn said(&self) -> String {
        self.shown.join(" or ")
    }
}

fn arrow(key: &str) -> String {
    match key {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "-" => "−",
        other => other,
    }
    .to_string()
}

/// Lessons with no key are omitted (in Mac mode Super+[ and ] go to the app: no Stack lesson).
pub fn lessons(binds: Option<&[Bound]>, mac: bool, layout: Layout) -> Vec<Taught> {
    let groups = guide(binds, mac, layout);
    let row = |id: &str| groups.iter().flat_map(|(_, rows)| rows).find(|r| r.id == id).cloned();
    let first = |id: &str| row(id).and_then(|r| r.keys.first().cloned());
    let all = |ids: &[&str]| ids.iter().filter_map(|id| row(id)).flat_map(|r| r.keys).collect::<Vec<String>>();
    let pair = |a: &str, b: &str| match (first(a), first(b)) {
        (Some(a), Some(b)) => Some(vec![a, b]),
        _ => None,
    };
    let tiling = layout == Layout::Tiling;
    Lesson::ALL
        .into_iter()
        .filter_map(|lesson| {
            let (name, shown, keys, about): (&'static str, Vec<String>, Vec<String>, String) = match lesson {
                Lesson::Go => {
                    let ids = ["Go to the window on the left", "Go to the window on the right"];
                    ("Go Left or Right", pair(ids[0], ids[1])?, all(&ids), "Goes to the window beside this one.".into())
                }
                Lesson::Move => {
                    let ids = ["Move the window left", "Move the window right"];
                    let about = if tiling { "Swaps the window with the one beside it." } else { "Moves the window along the row." };
                    ("Move Window", pair(ids[0], ids[1])?, all(&ids), about.into())
                }
                Lesson::Full => match first("Make the window full width") {
                    Some(key) => ("Full Width", vec![key], all(&["Make the window full width"]), "Makes the window as wide as the screen. Press again to go back.".into()),
                    None => ("Fill the Screen", vec![first("Fill the screen, and back")?], all(&["Fill the screen, and back"]), "The window fills the screen. Press again to go back.".into()),
                },
                Lesson::Width => {
                    let small = pair("Narrower", "Wider");
                    let keys = all(&["Change the window's width", "Narrower", "Wider"]);
                    match (first("Change the window's width"), small) {
                        (Some(preset), small) => {
                            let more = small.map(|s| format!(" {} and {} change it a little.", s[0].replace("+-", "+−"), s[1])).unwrap_or_default();
                            ("Change Width", vec![preset], keys, format!("Steps through a third, half and two thirds of the screen.{more}"))
                        }
                        (None, Some(small)) => ("Change Width", small, keys, if tiling { "Moves the line between windows.".into() } else { "Makes the window narrower or wider.".into() }),
                        (None, None) => return None,
                    }
                }
                Lesson::Stack => {
                    let ids = ["Stack with the window on the left", "Stack with the window on the right"];
                    ("Stack Windows", pair(ids[0], ids[1])?, all(&ids), "Puts the window under its neighbor. Press again to take it out.".into())
                }
                Lesson::Float => {
                    let about = if tiling { "Lifts the window off the others. Press again to tile it." } else { "Lifts the window out of the row. Press again to put it back." };
                    ("Float Window", vec![first("Float the window, or put it back")?], all(&["Float the window, or put it back"]), about.into())
                }
            };
            Some(Taught { lesson, name, shown, keys, about })
        })
        .collect()
}

pub fn pressed(taught: &[Taught], key: &str, held: crate::namios::try_keys::Mods) -> Option<Lesson> {
    let key = crate::namios::try_keys::plain(key);
    taught
        .iter()
        .find(|t| {
            t.keys.iter().any(|combo| {
                let (mods, k) = crate::namios::try_keys::Mods::parse(combo);
                held == mods && crate::namios::try_keys::plain(&k) == key
            })
        })
        .map(|t| t.lesson)
}

/// Merged in niri's order: namios-niri, namios-shell's part, the layout's namios-windows file, keys-mac.kdl in Mac
/// mode. A later bind of a key replaces the earlier and moves to the end; `unbind` removes it.
fn shipped_binds(mac: bool, layout: Layout) -> Vec<Bound> {
    const NIRI: &str = include_str!("../packages/namios-niri/package.nami");
    const SHELL: &str = include_str!("../packages/namios-shell/package.nami");
    const WINDOWS: &str = include_str!("../packages/namios-windows/package.nami");
    let mut files = vec![file_in(NIRI, "/etc/niri/config.kdl"), file_in(SHELL, "/etc/niri/shell.kdl")];
    match layout {
        Layout::Tiling => files.push(file_in(WINDOWS, "/etc/namios/windows-tiling.kdl")),
        Layout::Floating => files.push(file_in(WINDOWS, "/etc/namios/windows-floating.kdl")),
        Layout::Scrolling => {}
    }
    if mac {
        files.extend([file_in(NIRI, "/etc/namios/keys-mac.kdl"), file_in(SHELL, "/etc/niri/shell-mac.kdl")]);
    }
    merged(&files)
}

/// The text its `files` has for `path`.
fn file_in(package: &str, path: &str) -> String {
    let v = crate::nami::yaml(package).unwrap_or_default();
    v["files"][path].as_str().or_else(|| v["files"][path]["content"].as_str()).unwrap_or_default().to_string()
}

fn merged(files: &[String]) -> Vec<Bound> {
    let mut binds: Vec<(String, Bound)> = Vec::new();
    for file in files {
        // As niri does: drop the earlier bind, append the new one.
        for (key, bind) in binds_in(file) {
            binds.retain(|(k, _)| *k != key);
            if let Some(bind) = bind {
                binds.push((key, bind));
            }
        }
    }
    binds.into_iter().map(|(_, b)| b).collect()
}

/// Key normalised as niri compares keys; the bind as `niri msg -j binds` reports it (None: `unbind`).
fn binds_in(file: &str) -> Vec<(String, Option<Bound>)> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in file.lines() {
        let line = line.trim();
        if line.starts_with("//") || line.is_empty() {
            continue;
        }
        if !inside {
            inside = line.starts_with("binds {");
            continue;
        }
        if line == "}" {
            inside = false;
            continue;
        }
        let Some((head, body)) = line.split_once('{') else { continue };
        let body = body.trim().trim_end_matches('}').trim().trim_end_matches(';').trim();
        let mut words = head.split_whitespace();
        let Some(key) = words.next() else { continue };
        let rest = head[head.find(key).unwrap_or(0) + key.len()..].trim();
        let title = rest.split_once("hotkey-overlay-title=\"").and_then(|(_, t)| t.split_once('"')).map(|(t, _)| t.to_string());
        let said = niri_key(key);
        if body == "unbind" {
            found.push((said, None));
        } else {
            found.push((said.clone(), Some(Bound { key: said, title, action: niri_action(body) })));
        }
    }
    found
}

/// `Mod+Ctrl+Page_Down` → `Super+Ctrl+Page Down`.
fn niri_key(key: &str) -> String {
    let parts: Vec<&str> = key.split('+').collect();
    let (last, mods) = parts.split_last().map(|(l, m)| (*l, m)).unwrap_or((key, &[]));
    let has = |names: &[&str]| mods.iter().any(|m| names.iter().any(|n| m.eq_ignore_ascii_case(n)));
    let mut said = String::new();
    for (names, word) in [(&["Mod", "Super", "Win"][..], "Super"), (&["Ctrl", "Control"][..], "Ctrl"), (&["Shift"][..], "Shift"), (&["Alt"][..], "Alt")] {
        if has(names) {
            said.push_str(word);
            said.push('+');
        }
    }
    let name = match last {
        "BracketLeft" | "bracketleft" => "[".to_string(),
        "BracketRight" | "bracketright" => "]".to_string(),
        "Minus" | "minus" => "-".to_string(),
        "Equal" | "equal" => "=".to_string(),
        "Comma" | "comma" => ",".to_string(),
        "Period" | "period" => ".".to_string(),
        "Slash" | "slash" => "/".to_string(),
        "grave" | "Grave" => "`".to_string(),
        "Print" => "PrtSc".to_string(),
        "Page_Down" => "Page Down".to_string(),
        "Page_Up" => "Page Up".to_string(),
        "space" => "Space".to_string(),
        other if other.starts_with("Wheel") => "Wheel".to_string() + &other[5..],
        other if other.chars().count() == 1 => other.to_uppercase(),
        other => other.to_string(),
    };
    said + &name
}

/// `focus-column-left` → `FocusColumnLeft`, with arguments (`SetColumnWidth("-10%")`).
fn niri_action(body: &str) -> String {
    let (name, args) = body.split_once(' ').unwrap_or((body, ""));
    let camel: String = name.split('-').map(|w| {
        let mut c = w.chars();
        c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
    }).collect();
    let args = args.trim();
    if args.is_empty() { camel } else { format!("{camel}({args})") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> (Vec<Bound>, bool) {
        let text = match name {
            "linux-scrolling" => include_str!("testdata/niri-binds/linux-scrolling.json"),
            "linux-tiling" => include_str!("testdata/niri-binds/linux-tiling.json"),
            "mac-scrolling" => include_str!("testdata/niri-binds/mac-scrolling.json"),
            "mac-tiling" => include_str!("testdata/niri-binds/mac-tiling.json"),
            _ => unreachable!(),
        };
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        let binds = v["binds"].as_array().unwrap().iter().map(|b| Bound { key: b["key"].as_str().unwrap().into(), title: b["title"].as_str().map(str::to_string), action: b["action"].as_str().unwrap().into() }).collect();
        (binds, v["mac_keys"].as_bool().unwrap())
    }

    fn of(name: &str) -> (Vec<Bound>, bool, Layout) {
        let (binds, mac) = fixture(name);
        (binds, mac, if name.ends_with("tiling") { Layout::Tiling } else { Layout::Scrolling })
    }

    fn shown(lessons: &[Taught]) -> Vec<(&'static str, String)> {
        lessons.iter().map(|t| (t.name, t.said())).collect()
    }

    fn row<'a>(groups: &'a [(Group, Vec<Row>)], what: &str) -> Option<&'a Row> {
        groups.iter().flat_map(|(_, r)| r).find(|r| r.what == what)
    }

    // Fixtures are `niri msg -j binds` output with the shipped configs.

    #[test]
    fn the_welcomes_keys_with_linux_keys() {
        let (binds, mac, layout) = of("linux-scrolling");
        assert!(!mac);
        assert_eq!(
            shown(&lessons(Some(&binds), mac, layout)),
            [
                ("Go Left or Right", "Super+Left or Super+Right".to_string()),
                ("Move Window", "Super+Ctrl+Left or Super+Ctrl+Right".to_string()),
                ("Full Width", "Super+F".to_string()),
                ("Change Width", "Super+R".to_string()),
                ("Stack Windows", "Super+[ or Super+]".to_string()),
                ("Float Window", "Super+G".to_string()),
            ]
        );
        let (binds, mac, layout) = of("linux-tiling");
        assert_eq!(
            shown(&lessons(Some(&binds), mac, layout)),
            [
                ("Go Left or Right", "Super+Left or Super+Right".to_string()),
                ("Move Window", "Super+Shift+Left or Super+Shift+Right".to_string()),
                ("Fill the Screen", "Super+F".to_string()),
                ("Change Width", "Super+Ctrl+Left or Super+Ctrl+Right".to_string()),
                ("Float Window", "Super+G".to_string()),
            ]
        );
    }

    #[test]
    fn the_welcomes_keys_with_a_macs_keys() {
        let (binds, mac, layout) = of("mac-scrolling");
        assert!(mac);
        // Mac mode: Super+[ and ] go to the app; Super+Alt+F zooms.
        assert_eq!(
            shown(&lessons(Some(&binds), mac, layout)),
            [
                ("Go Left or Right", "Super+Ctrl+Left or Super+Ctrl+Right".to_string()),
                ("Move Window", "Super+Ctrl+Shift+Left or Super+Ctrl+Shift+Right".to_string()),
                ("Fill the Screen", "Super+Alt+F".to_string()),
                ("Change Width", "Super+Ctrl+R".to_string()),
                ("Float Window", "Super+Ctrl+G".to_string()),
            ]
        );
        let (binds, mac, layout) = of("mac-tiling");
        assert_eq!(
            shown(&lessons(Some(&binds), mac, layout)),
            [
                ("Go Left or Right", "Super+Ctrl+Left or Super+Ctrl+Right".to_string()),
                ("Move Window", "Super+Ctrl+Shift+Left or Super+Ctrl+Shift+Right".to_string()),
                ("Fill the Screen", "Super+Alt+F".to_string()),
                ("Change Width", "Super+Ctrl+- or Super+Ctrl+=".to_string()),
                ("Float Window", "Super+Ctrl+G".to_string()),
            ]
        );
    }

    #[test]
    fn without_niri_as_namios_binds_them() {
        for name in ["linux-scrolling", "linux-tiling", "mac-scrolling", "mac-tiling"] {
            let (binds, mac, layout) = of(name);
            assert_eq!(guide(None, mac, layout), guide(Some(&binds), mac, layout), "{name}");
            assert_eq!(lessons(None, mac, layout), lessons(Some(&binds), mac, layout), "{name}");
        }
        // An empty bind list counts as no answer.
        assert_eq!(guide(Some(&[]), true, Layout::Tiling), guide(None, true, Layout::Tiling));
    }

    #[test]
    fn settings_groups_from_niris_binds() {
        let (binds, mac, layout) = of("linux-scrolling");
        let groups = guide(Some(&binds), mac, layout);
        let names: Vec<&str> = groups.iter().map(|(g, _)| g.name()).collect();
        assert_eq!(names, ["Move Between Windows", "Move Windows", "Size", "Stack and Tabs", "Floating", "Workspaces", "All Windows"]);
        assert_eq!(row(&groups, "Go to the window on the left").unwrap().said(), "Super+Left or Super+H");
        assert_eq!(row(&groups, "Go to the window above").unwrap().said(), "Super+Up or Super+K");
        assert_eq!(row(&groups, "Show stacked windows as tabs").unwrap().said(), "Super+W");
        assert_eq!(row(&groups, "Narrower").unwrap().said(), "Super+-");
        assert_eq!(row(&groups, "Shorter").unwrap().said(), "Super+Shift+-");
        assert_eq!(row(&groups, "Next workspace").unwrap().said(), "Super+Page Down or Super+U");
        // Wheel binds are excluded.
        assert_eq!(row(&groups, "Workspace 1, 2, 3…").unwrap().said(), "Super+1, 2, 3…");
        assert_eq!(row(&groups, "Move the window to workspace 1, 2, 3…").unwrap().said(), "Super+Ctrl+1, 2, 3…");
        assert!(!groups.iter().flat_map(|(_, r)| r).any(|r| r.said().contains("Wheel")));
        assert_eq!(row(&groups, "See all windows").unwrap().said(), "Super+O");
        assert!(row(&groups, "Close the window").is_none());
        assert!(row(&groups, "Screenshot of selected area").is_none());
    }

    #[test]
    fn settings_groups_in_tiling_and_with_a_macs_keys() {
        let (binds, mac, layout) = of("linux-tiling");
        let groups = guide(Some(&binds), mac, layout);
        assert!(!groups.iter().any(|(g, _)| *g == Group::Stack));
        assert!(row(&groups, "Change the window's width").is_none());
        assert!(row(&groups, "Make the window full width").is_none());
        assert_eq!(row(&groups, "Swap with the window on the left").unwrap().said(), "Super+Shift+Left or Super+Shift+H");
        assert_eq!(row(&groups, "Narrower").unwrap().said(), "Super+Ctrl+Left or Super+- or Super+Ctrl+H");
        assert_eq!(row(&groups, "Fill the screen (and back)").unwrap().said(), "Super+F");
        let (binds, mac, layout) = of("mac-scrolling");
        let groups = guide(Some(&binds), mac, layout);
        assert!(!groups.iter().any(|(g, _)| *g == Group::Stack));
        assert_eq!(row(&groups, "Go to the window on the left").unwrap().said(), "Super+Ctrl+Left");
        assert_eq!(row(&groups, "See all windows").unwrap().said(), "Super+Ctrl+O");
        assert_eq!(row(&groups, "Workspace 1, 2, 3…").unwrap().said(), "Super+Ctrl+1, 2, 3…");
        assert!(row(&groups, "Workspace on the left").is_none());
        assert!(guide(Some(&binds), mac, Layout::Floating).iter().flat_map(|(_, r)| r).any(|r| r.what == "Workspace on the left"));
    }

    #[test]
    fn presses_matched() {
        use crate::namios::try_keys::Mods;
        let (binds, mac, layout) = of("linux-scrolling");
        let taught = lessons(Some(&binds), mac, layout);
        let sup = Mods { super_: true, ..Mods::default() };
        let sup_ctrl = Mods { super_: true, ctrl: true, ..Mods::default() };
        assert_eq!(pressed(&taught, "right", sup), Some(Lesson::Go));
        assert_eq!(pressed(&taught, "h", sup), Some(Lesson::Go));
        assert_eq!(pressed(&taught, "left", sup_ctrl), Some(Lesson::Move));
        assert_eq!(pressed(&taught, "f", sup), Some(Lesson::Full));
        assert_eq!(pressed(&taught, "r", sup), Some(Lesson::Width));
        assert_eq!(pressed(&taught, "=", sup), Some(Lesson::Width));
        assert_eq!(pressed(&taught, "[", sup), Some(Lesson::Stack));
        assert_eq!(pressed(&taught, "g", sup), Some(Lesson::Float));
        assert_eq!(pressed(&taught, "g", Mods::default()), None);
        assert_eq!(pressed(&taught, "q", sup), None);
        let (binds, mac, layout) = of("mac-scrolling");
        let taught = lessons(Some(&binds), mac, layout);
        assert_eq!(pressed(&taught, "left", sup_ctrl), Some(Lesson::Go));
        assert_eq!(pressed(&taught, "left", sup), None);
        assert_eq!(pressed(&taught, "g", sup_ctrl), Some(Lesson::Float));
    }

    #[test]
    fn keycaps() {
        let (binds, mac, layout) = of("mac-scrolling");
        let taught = lessons(Some(&binds), mac, layout);
        assert_eq!(taught[0].caps(), ["Super", "Ctrl", "←", "→"]);
        assert_eq!(taught[1].caps(), ["Super", "Ctrl", "Shift", "←", "→"]);
        assert_eq!(taught[2].caps(), ["Super", "Alt", "F"]);
    }

    #[test]
    fn covered_keys_are_left_out_of_the_rest() {
        assert!(covers("FocusColumnLeft", Layout::Scrolling));
        assert!(covers("FocusWorkspace(Index(4))", Layout::Tiling));
        assert!(!covers("ConsumeOrExpelWindowLeft", Layout::Tiling));
        assert!(!covers("CloseWindow", Layout::Scrolling));
        assert!(!covers("Spawn([\"/etc/namios/windows\", \"toggle\"])", Layout::Scrolling));
    }

    /// Generated from the guide.
    fn docs_table(mac: bool) -> String {
        let (sb, _, _) = of(if mac { "mac-scrolling" } else { "linux-scrolling" });
        let (tb, _, _) = of(if mac { "mac-tiling" } else { "linux-tiling" });
        let scrolling = guide(Some(&sb), mac, Layout::Scrolling);
        let tiling = guide(Some(&tb), mac, Layout::Tiling);
        let mut out = String::from("| | Scrolling | Tiling |\n|---|---|---|\n");
        for g in Group::ALL {
            let ids: Vec<&'static str> = {
                let mut ids: Vec<&'static str> = Vec::new();
                for (_, rows) in scrolling.iter().chain(tiling.iter()).filter(|(gg, _)| *gg == g) {
                    for r in rows {
                        if !ids.contains(&r.id) {
                            ids.push(r.id);
                        }
                    }
                }
                ids.sort_by_key(|id| ACTIONS.iter().position(|a| a.3 == *id));
                ids
            };
            if ids.is_empty() {
                continue;
            }
            out.push_str(&format!("| **{}** | | |\n", g.name()));
            let find = |groups: &[(Group, Vec<Row>)], id: &str| groups.iter().flat_map(|(_, r)| r).find(|r| r.id == id).map(|r| r.keys.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| "—".into());
            for id in ids {
                out.push_str(&format!("| {id} | {} | {} |\n", find(&scrolling, id), find(&tiling, id)));
            }
        }
        out
    }

    #[test]
    fn the_docs_say_the_same() {
        // nami/docs/desktop.md is in the private repo only; the public one skips this.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/desktop.md");
        let Ok(docs) = std::fs::read_to_string(path) else { return };
        for (mac, name) in [(false, "Linux keys"), (true, "Mac keys")] {
            let table = docs_table(mac);
            assert!(docs.contains(&table), "nami/docs/desktop.md's {name} should be:\n\n{table}");
        }
    }
}
