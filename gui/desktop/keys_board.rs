//! Model for the Keyboard Shortcuts overlay: key geometry, labels in the active layout, and
//! bindings per key and modifiers. Bindings come from niri's live list, never a hard-coded copy.

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub super_: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mod {
    Super,
    Ctrl,
    Shift,
    Alt,
}

impl Mod {
    /// As niri writes them, or as a person types them ("cmd", "option").
    fn named(word: &str) -> Option<Mod> {
        match word.trim().to_lowercase().as_str() {
            "super" | "mod" | "win" | "logo" | "meta" | "cmd" | "command" => Some(Mod::Super),
            "ctrl" | "control" => Some(Mod::Ctrl),
            "shift" => Some(Mod::Shift),
            "alt" | "option" => Some(Mod::Alt),
            _ => None,
        }
    }
}

impl Mods {
    pub const NONE: Mods = Mods { super_: false, ctrl: false, shift: false, alt: false };

    pub fn parse(combo: &str) -> (Mods, String) {
        let mut mods = Mods::NONE;
        let mut rest = combo;
        // The key itself may be "+".
        while let Some((first, after)) = rest.split_once('+') {
            if after.is_empty() {
                break;
            }
            match Mod::named(first) {
                Some(Mod::Super) => mods.super_ = true,
                Some(Mod::Ctrl) => mods.ctrl = true,
                Some(Mod::Shift) => mods.shift = true,
                Some(Mod::Alt) => mods.alt = true,
                None => break,
            }
            rest = after;
        }
        (mods, rest.trim().to_string())
    }

    pub fn has(&self, m: Mod) -> bool {
        match m {
            Mod::Super => self.super_,
            Mod::Ctrl => self.ctrl,
            Mod::Shift => self.shift,
            Mod::Alt => self.alt,
        }
    }

    pub fn toggled(mut self, m: Mod) -> Mods {
        match m {
            Mod::Super => self.super_ = !self.super_,
            Mod::Ctrl => self.ctrl = !self.ctrl,
            Mod::Shift => self.shift = !self.shift,
            Mod::Alt => self.alt = !self.alt,
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        *self == Mods::NONE
    }

    /// In niri's order (`Super+Shift`).
    pub fn said(&self) -> String {
        let names: Vec<&str> = [(self.super_, "Super"), (self.ctrl, "Ctrl"), (self.shift, "Shift"), (self.alt, "Alt")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect();
        if names.is_empty() { "No Modifiers".to_string() } else { names.join("+") }
    }

    fn rank(&self) -> usize {
        let usual = [
            Mods::NONE,
            Mods { super_: true, ..Mods::NONE },
            Mods { super_: true, shift: true, ..Mods::NONE },
            Mods { super_: true, ctrl: true, ..Mods::NONE },
            Mods { super_: true, alt: true, ..Mods::NONE },
            Mods { ctrl: true, ..Mods::NONE },
            Mods { alt: true, ..Mods::NONE },
            Mods { shift: true, ..Mods::NONE },
        ];
        usual.iter().position(|m| m == self).unwrap_or(usual.len() + [self.super_, self.ctrl, self.shift, self.alt].iter().filter(|b| **b).count())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Windows,
    Workspaces,
    Apps,
    Screenshots,
    System,
    InApps,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Windows, Kind::Workspaces, Kind::Apps, Kind::Screenshots, Kind::System, Kind::InApps];

    pub fn name(&self) -> &'static str {
        match self {
            Kind::Windows => "Windows",
            Kind::Workspaces => "Workspaces",
            Kind::Apps => "Apps",
            Kind::Screenshots => "Screenshots",
            Kind::System => "System",
            Kind::InApps => "In Apps",
        }
    }
}

/// `run`: the niri action to run it; `None` means only by pressing the keys.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub mods: Mods,
    /// As niri names it (`Page Down`, `PrtSc`).
    pub key: String,
    pub short: String,
    pub long: String,
    pub kind: Kind,
    pub run: Option<Value>,
}

impl Entry {
    pub fn combo(&self) -> String {
        let key = key_said(&self.key);
        if self.mods.is_empty() { key } else { format!("{}+{}", self.mods.said(), key) }
    }
}

/// Overflow stays on the last line (truncated when drawn).
pub fn lines_of(short: &str, room: usize, most: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in short.split_whitespace() {
        let full = lines.len() >= most;
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= room || full => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

pub fn key_said(key: &str) -> String {
    let said = match key {
        "XF86AudioRaiseVolume" => "Volume Up",
        "XF86AudioLowerVolume" => "Volume Down",
        "XF86AudioMute" => "Mute",
        "XF86AudioMicMute" => "Microphone Mute",
        "XF86AudioPlay" => "Play/Pause",
        "XF86AudioNext" => "Next Track",
        "XF86AudioPrev" => "Previous Track",
        "XF86MonBrightnessUp" => "Brightness Up",
        "XF86MonBrightnessDown" => "Brightness Down",
        "XF86KbdBrightnessUp" => "Keyboard Brightness Up",
        "XF86KbdBrightnessDown" => "Keyboard Brightness Down",
        "XF86KbdLightOnOff" => "Keyboard Light",
        "XF86Display" => "Display Key",
        "XF86LaunchB" => "Apps Key",
        other => return other.strip_prefix("XF86").map_or_else(|| other.to_string(), |rest| format!("{} Key", readable(rest))),
    };
    said.to_string()
}

impl Entry {

    pub fn on(&self, bind_name: &str) -> bool {
        same_key(&self.key, bind_name)
    }

    /// (A bind niri put on a key of this layout has that key's character: `:`, not `colon`.)
    pub fn on_face(&self, face: &Face) -> bool {
        self.on(&face.bind) || face.label == self.key
    }

    /// Whether it's what opens this overlay; and as a list?
    pub fn opens(&self) -> Option<bool> {
        match self.long.as_str() {
            "Show Keyboard Shortcuts" => Some(false),
            "Show Keyboard Shortcuts as a list" => Some(true),
            _ => None,
        }
    }
}

/// Ignores case, spaces and underscores.
pub fn same_key(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.chars().filter(|c| !c.is_whitespace() && *c != '_').flat_map(char::to_lowercase).collect::<String>();
    plain(a) == plain(b)
}

/// As niri's `prettify_keysym_name`: `slash` → `/`, `Next` → `Page Down`.
pub fn niri_name(keysym: &str) -> String {
    let name = match keysym {
        "slash" => "/",
        "comma" => ",",
        "period" => ".",
        "minus" => "-",
        "equal" => "=",
        "grave" => "`",
        "bracketleft" => "[",
        "bracketright" => "]",
        "adiaeresis" => "Ä",
        "ediaeresis" => "Ë",
        "idiaeresis" => "Ï",
        "odiaeresis" => "Ö",
        "udiaeresis" => "Ü",
        "ydiaeresis" => "Ÿ",
        "wdiaeresis" => "Ẅ",
        "Next" => "Page Down",
        "Prior" => "Page Up",
        "Print" => "PrtSc",
        "Return" => "Enter",
        "space" => "Space",
        other => other,
    };
    if name.len() == 1 && name.is_ascii() { name.to_ascii_uppercase() } else { name.to_string() }
}

/// Actions from `niri msg -j binds` are in Rust Debug format, e.g. `Spawn(["ghostty"])`.
fn split_action(action: &str) -> (&str, Vec<String>) {
    let Some(open) = action.find('(') else { return (action.trim(), Vec::new()) };
    let name = action[..open].trim();
    let inner = action[open + 1..].strip_suffix(')').unwrap_or(&action[open + 1..]);
    let mut args = Vec::new();
    let (mut depth, mut quoted, mut escaped, mut part) = (0i32, false, false, String::new());
    for c in inner.chars() {
        if quoted {
            part.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                quoted = true;
                part.push(c);
            }
            '(' | '[' | '{' => {
                depth += 1;
                part.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                part.push(c);
            }
            ',' if depth == 0 => args.push(std::mem::take(&mut part).trim().to_string()),
            _ => part.push(c),
        }
    }
    if !part.trim().is_empty() {
        args.push(part.trim().to_string());
    }
    (name, args)
}

fn unquote(s: &str) -> Option<String> {
    serde_json::from_str::<String>(s).ok()
}

fn command_of(arg: &str) -> Option<Vec<String>> {
    serde_json::from_str::<Vec<String>>(arg).ok()
}

fn readable(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn words(short: &str, long: &str, kind: Kind) -> Option<(String, String, Kind)> {
    Some((short.to_string(), long.to_string(), kind))
}

/// Labels for namiOS's own commands; `None` if not recognised.
fn spawned(command: &[String]) -> Option<(String, String, Kind)> {
    let program = command.first()?.rsplit('/').next().unwrap_or_default();
    let args: Vec<&str> = command.iter().skip(1).map(String::as_str).collect();
    use Kind::*;
    match (program, args.as_slice()) {
        ("nami-desktop", ["launcher"]) => words("Search", "Search apps, files, settings and commands", System),
        ("nami-desktop", ["all-apps"]) => words("All Apps", "Show all apps", Apps),
        ("nami-desktop", ["clipboard"]) => words("Clipboard", "Show clipboard history", System),
        ("nami-desktop", ["share"]) => words("Share", "Share the selection or the clipboard", System),
        ("nami-desktop", ["notifications"]) => words("Notifications", "Show notifications", System),
        ("nami-desktop", ["focus"]) => words("Do Not Disturb", "Turn Do Not Disturb on or off", System),
        ("nami-desktop", ["settings"]) => words("Settings", "Open Settings", System),
        ("nami-desktop", ["controls"]) => words("Control Center", "Open Control Center", System),
        ("nami-desktop", ["calendar"]) => words("Calendar", "Show the calendar", System),
        ("nami-desktop", ["desktop-menu"]) => words("Desktop Menu", "Open the desktop menu", System),
        ("nami-desktop", ["menu-bar"]) => words("Menu Bar", "Move focus to the menu bar", System),
        ("nami-desktop", ["app-menu"]) => words("App Menu", "Open the app menu", System),
        ("nami-desktop", ["emoji"]) => words("Emoji", "Emoji & Symbols", System),
        ("nami-desktop", ["processes"]) => words("Monitor", "Open System Monitor", Apps),
        ("nami-desktop", ["lock"]) => words("Lock", "Lock Screen", System),
        ("nami-desktop", ["keys"]) => words("Shortcuts", "Show Keyboard Shortcuts", System),
        ("nami-desktop", ["keys", "list"]) => words("Shortcut List", "Show Keyboard Shortcuts as a list", System),
        ("nami-desktop", ["screen-reader"]) => words("Screen Reader", "Turn the screen reader on or off", System),
        ("nami-desktop", ["capture"]) => words("Capture", "Screenshot and recording options", Screenshots),
        ("nami-desktop", ["text"]) => words("Extract Text", "Copy the text in an area of the screen", Screenshots),
        ("nami-desktop", ["record"]) => words("Record", "Start or stop screen recording", Screenshots),
        ("nami-desktop", ["switcher"]) => words("Switch Apps", "Switch between apps", Windows),
        ("nami-desktop", ["switcher", "back"]) => words("Switch Back", "Switch between apps, backward", Windows),
        ("nami-desktop", ["switcher", "windows"]) => words("App Windows", "Switch between the app's windows", Windows),
        ("nami-desktop", ["switcher", "windows", "back"]) => words("Windows Back", "Switch between the app's windows, backward", Windows),
        ("nami-desktop", ["sound", "up"]) => words("Louder", "Turn the volume up", System),
        ("nami-desktop", ["sound", "down"]) => words("Quieter", "Turn the volume down", System),
        ("nami-desktop", ["sound", "mute"]) => words("Mute", "Mute or unmute", System),
        ("nami-desktop", ["keyboard", "up"]) => words("Keys Brighter", "Make the keyboard light brighter", System),
        ("nami-desktop", ["keyboard", "down"]) => words("Keys Dimmer", "Make the keyboard light dimmer", System),
        ("nami-desktop", ["keyboard", "toggle"]) => words("Key Light", "Turn the keyboard light on or off", System),
        ("nami-desktop", ["brightness", "up"]) => words("Brighter", "Make the display brighter", System),
        ("nami-desktop", ["brightness", "down"]) => words("Dimmer", "Make the display dimmer", System),
        ("screens", ["pick"]) => words("Display Mode", "Choose how a second display is used", System),
        ("screens", ["next"]) => words("Next Display Mode", "Switch to the next display mode", System),
        ("windows", ["toggle"]) => words("Window Mode", "Switch between Scrolling, Tiling and Floating", Windows),
        ("windows", ["quit"]) => words("Quit", "Quit the app", Windows),
        ("playerctl", ["play-pause"]) => words("Play/Pause", "Play or pause", System),
        ("playerctl", ["next"]) => words("Next Track", "Next track", System),
        ("playerctl", ["previous"]) => words("Previous Track", "Previous track", System),
        ("ghostty", []) => words("Terminal", "Open Terminal", Apps),
        ("nautilus", []) => words("Files", "Open Files", Apps),
        ("nami-desktop", ["browser"]) => words("Browser", "Open the web browser", Apps),
        ("firefox", []) => words("Firefox", "Open Firefox", Apps),
        _ => None,
    }
}

fn app_named(command: &[String]) -> (String, String, Kind) {
    let program = command.first().map(|p| p.rsplit('/').next().unwrap_or(p)).unwrap_or("app");
    let mut name: Vec<char> = program.chars().collect();
    if let Some(first) = name.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    let name: String = name.into_iter().collect();
    (name.clone(), format!("Open {name}"), Kind::Apps)
}

/// Unknown actions use the bind's own title from the config, if any.
pub fn describe(action: &str, title: Option<&str>) -> (String, String, Kind) {
    let (name, args) = split_action(action);
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let titled = |short: String, kind: Kind| match title.filter(|t| !t.trim().is_empty()) {
        Some(t) => (short, t.to_string(), kind),
        None => (short.clone(), short, kind),
    };
    use Kind::*;
    let known = match name {
        "Spawn" => {
            let command = command_of(arg(0)).unwrap_or_default();
            return match spawned(&command) {
                Some(said) => said,
                None => {
                    let (short, long, kind) = app_named(&command);
                    (short, title.filter(|t| !t.trim().is_empty()).map_or(long, str::to_string), kind)
                }
            };
        }
        "SpawnSh" => {
            let line = unquote(arg(0)).unwrap_or_default();
            let command: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            return spawned(&command).unwrap_or_else(|| titled(app_named(&command).0, Apps));
        }
        "Quit" => words("Log Out", "Log out", System),
        "PowerOffMonitors" => words("Displays Off", "Turn off the displays", System),
        "ToggleOverview" | "OpenOverview" => words("All Windows", "Show all windows", Windows),
        "CloseWindow" => words("Close", "Close the window", Windows),
        "FullscreenWindow" => words("Full Screen", "Enter or exit full screen", Windows),
        "MaximizeColumn" => words("Full Width", "Make the window full width", Windows),
        "MaximizeWindowToEdges" => words("Maximize", "Maximize the window", Windows),
        "MinimizeWindow" => words("Minimize", "Minimize the window", Windows),
        "HideApp" => words("Hide", "Hide the app", Windows),
        "HideOthers" => words("Hide Others", "Hide other apps", Windows),
        "FocusColumnLeft" => words("Go Left", "Go to the window on the left", Windows),
        "FocusColumnRight" => words("Go Right", "Go to the window on the right", Windows),
        "FocusWindowUp" => words("Go Up", "Go to the window above", Windows),
        "FocusWindowDown" => words("Go Down", "Go to the window below", Windows),
        "FocusColumnFirst" => words("Go to First", "Go to the first window", Windows),
        "FocusColumnLast" => words("Go to Last", "Go to the last window", Windows),
        "MoveColumnLeft" => words("Move Left", "Move the window left", Windows),
        "MoveColumnRight" => words("Move Right", "Move the window right", Windows),
        "MoveWindowUp" => words("Move Up", "Move the window up", Windows),
        "MoveWindowDown" => words("Move Down", "Move the window down", Windows),
        "MoveColumnToFirst" => words("Move to Start", "Move the window to the start of the row", Windows),
        "MoveColumnToLast" => words("Move to End", "Move the window to the end of the row", Windows),
        "FocusMonitorLeft" => words("Left Display", "Go to the display on the left", Windows),
        "FocusMonitorRight" => words("Right Display", "Go to the display on the right", Windows),
        "MoveColumnToMonitorLeft" | "MoveWindowToMonitorLeft" => words("To Left Display", "Move the window to the display on the left", Windows),
        "MoveColumnToMonitorRight" | "MoveWindowToMonitorRight" => words("To Right Display", "Move the window to the display on the right", Windows),
        "ConsumeOrExpelWindowLeft" => words("Stack Left", "Stack with the window on the left", Windows),
        "ConsumeOrExpelWindowRight" => words("Stack Right", "Stack with the window on the right", Windows),
        "SwitchPresetColumnWidth" => words("Width", "Change the window's width", Windows),
        "CenterColumn" => words("Center", "Center the window", Windows),
        "ToggleColumnTabbedDisplay" => words("Tabs", "Show the column's windows as tabs", Windows),
        "ToggleWindowFloating" => words("Float", "Make the window float, or put it back in the row", Windows),
        "SwitchFocusBetweenFloatingAndTiling" => words("Floating or Row", "Switch between floating windows and the row", Windows),
        "SetColumnWidth" if arg(0).contains('-') => words("Narrower", "Make the window narrower", Windows),
        "SetColumnWidth" => words("Wider", "Make the window wider", Windows),
        "SetWindowHeight" if arg(0).contains('-') => words("Shorter", "Make the window shorter", Windows),
        "SetWindowHeight" => words("Taller", "Make the window taller", Windows),
        "SnapWindow" => match arg(0) {
            "Left" => words("Left Half", "Move the window to the left half", Windows),
            "Right" => words("Right Half", "Move the window to the right half", Windows),
            "Top" => words("Top Half", "Move the window to the top half", Windows),
            "Bottom" => words("Bottom Half", "Move the window to the bottom half", Windows),
            "Fill" => words("Fill", "Fill the screen with the window, or put it back", Windows),
            "Restore" => words("Restore", "Put the window back where it was", Windows),
            other => Some((readable(other), format!("Move the window to the {} quarter", readable(other).to_lowercase()), Windows)),
        },
        "FocusWorkspaceDown" => words("Next", "Go to the next workspace", Workspaces),
        "FocusWorkspaceUp" => words("Previous", "Go to the previous workspace", Workspaces),
        // nami's niri: workspaces side by side only in Floating; otherwise the app gets the key.
        "FocusWorkspaceLeft" => words("Workspace Left", "Go to the workspace on the left, with Floating windows", Workspaces),
        "FocusWorkspaceRight" => words("Workspace Right", "Go to the workspace on the right, with Floating windows", Workspaces),
        "FocusWorkspacePrevious" => words("Last Workspace", "Go back to the last workspace", Workspaces),
        "MoveColumnToWorkspaceDown" | "MoveWindowToWorkspaceDown" => words("Move Next", "Move the window to the next workspace", Workspaces),
        "MoveColumnToWorkspaceUp" | "MoveWindowToWorkspaceUp" => words("Move Back", "Move the window to the previous workspace", Workspaces),
        "FocusWorkspace" => {
            let n = workspace_of(arg(0)).unwrap_or_default();
            Some((format!("Go to {n}"), format!("Go to workspace {n}"), Workspaces))
        }
        "MoveColumnToWorkspace" | "MoveWindowToWorkspace" => {
            let n = workspace_of(arg(0)).unwrap_or_default();
            Some((format!("Move to {n}"), format!("Move the window to workspace {n}"), Workspaces))
        }
        "Screenshot" => words("Area", "Take a screenshot of the selected area", Screenshots),
        "ScreenshotScreen" => words("Screen", "Take a screenshot of the entire screen", Screenshots),
        "ScreenshotWindow" => words("Window", "Take a screenshot of the window", Screenshots),
        "SwitchLayout" if arg(0) == "Prev" => words("Previous Layout", "Switch to the previous keyboard layout", System),
        "SwitchLayout" => words("Next Layout", "Switch to the next keyboard layout", System),
        "ZoomToggle" => words("Zoom", "Turn zoom on or off", System),
        "ZoomIn" => words("Zoom In", "Zoom in", System),
        "ZoomOut" => words("Zoom Out", "Zoom out", System),
        "ShowHotkeyOverlay" => words("Shortcuts", "Show Keyboard Shortcuts", System),
        _ => None,
    };
    known.unwrap_or_else(|| {
        let said = readable(name);
        let kind = if name.contains("Workspace") {
            Workspaces
        } else if name.contains("Screenshot") {
            Screenshots
        } else if name.contains("Window") || name.contains("Column") || name.contains("Monitor") {
            Windows
        } else {
            System
        };
        titled(said, kind)
    })
}

fn workspace_of(arg: &str) -> Option<String> {
    let inner = arg.strip_prefix("Index(")?.strip_suffix(')')?;
    Some(inner.to_string())
}

/// `None` for actions that depend on where keys are pressed, can't go over IPC, or open this window.
pub fn run_of(action: &str) -> Option<Value> {
    let (name, args) = split_action(action);
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let flag = |i: usize| arg(i) == "true";
    Some(match name {
        "Spawn" => {
            let command = command_of(arg(0))?;
            if command.first().is_some_and(|p| p.ends_with("nami-desktop")) && command.get(1).is_some_and(|w| w == "keys") {
                return None;
            }
            json!({"Spawn": {"command": command}})
        }
        "SpawnSh" => json!({"SpawnSh": {"command": unquote(arg(0))?}}),
        "ShowHotkeyOverlay" => return None,
        "Quit" => json!({"Quit": {"skip_confirmation": flag(0)}}),
        "Screenshot" => json!({"Screenshot": {"show_pointer": flag(0)}}),
        "ScreenshotScreen" => json!({"ScreenshotScreen": {"write_to_disk": flag(0), "show_pointer": flag(1)}}),
        "ScreenshotWindow" => json!({"ScreenshotWindow": {"write_to_disk": flag(0), "show_pointer": flag(1)}}),
        "MoveColumnToWorkspaceDown" | "MoveColumnToWorkspaceUp" | "MoveWindowToWorkspaceDown" | "MoveWindowToWorkspaceUp" => json!({ name: {"focus": args.is_empty() || flag(0)} }),
        "MoveColumnLeft" | "MoveColumnRight" | "MoveColumnToFirst" | "MoveColumnToLast" | "MoveWindowUp" | "MoveWindowDown" | "SwapWindowLeft" | "SwapWindowRight" => json!({ name: {"focus": args.is_empty() || flag(0)} }),
        "FocusWorkspaceDown" | "FocusWorkspaceUp" | "FocusWorkspacePrevious" => json!({ name: {"skip_animation": flag(0)} }),
        "FocusWorkspace" => json!({"FocusWorkspace": {"reference": {"Index": workspace_of(arg(0))?.parse::<u8>().ok()?}}}),
        "MoveColumnToWorkspace" => json!({"MoveColumnToWorkspace": {"reference": {"Index": workspace_of(arg(0))?.parse::<u8>().ok()?}, "focus": args.len() < 2 || flag(1)}}),
        "SnapWindow" if !arg(0).is_empty() => json!({"SnapWindow": {"to": arg(0)}}),
        "SwitchLayout" if matches!(arg(0), "Next" | "Prev") => json!({"SwitchLayout": {"layout": arg(0)}}),
        "SetColumnWidth" | "SetWindowHeight" => {
            let change = arg(0);
            let open = change.find('(')?;
            let amount: f64 = change[open + 1..].strip_suffix(')')?.parse().ok()?;
            json!({ name: {"change": { &change[..open]: amount }} })
        }
        _ if args.is_empty() && !name.is_empty() && name.chars().all(char::is_alphanumeric) => json!({ name: {} }),
        _ => return None,
    })
}

/// Wheel and touchpad binds skipped.
pub fn from_binds(binds: &[crate::shortcuts::Bound]) -> Vec<Entry> {
    binds
        .iter()
        .filter_map(|b| {
            let (mods, key) = Mods::parse(&b.key);
            let pointer = ["Mouse", "Wheel", "Touchpad"].iter().any(|p| key.starts_with(p));
            if key.is_empty() || pointer {
                return None;
            }
            let (short, long, kind) = describe(&b.action, b.title.as_deref());
            Some(Entry { mods, key, short, long, kind, run: run_of(&b.action) })
        })
        .collect()
}

/// niri forwards Super+key combos it doesn't bind to the app as Ctrl+key.
const IN_APPS_MAC: &[(&str, &str, &str)] = &[
    ("Super+C", "Copy", "Copy"),
    ("Super+X", "Cut", "Cut"),
    ("Super+V", "Paste", "Paste"),
    ("Super+Z", "Undo", "Undo"),
    ("Super+Shift+Z", "Redo", "Redo"),
    ("Super+A", "Select All", "Select all"),
    ("Super+F", "Find", "Find"),
    ("Super+S", "Save", "Save"),
    ("Super+O", "Open", "Open a file"),
    ("Super+P", "Print", "Print"),
    ("Super+N", "New", "New window or document"),
    ("Super+T", "New Tab", "New tab"),
    ("Super+W", "Close Tab", "Close the tab or window"),
    ("Super+Shift+T", "Reopen Tab", "Reopen the last closed tab"),
    ("Super+R", "Reload", "Reload the page"),
    ("Super+L", "Address", "Go to the address bar"),
    ("Super+=", "Zoom In", "Make it bigger"),
    ("Super+-", "Zoom Out", "Make it smaller"),
    ("Super+0", "Actual Size", "Back to actual size"),
    ("Super+[", "Back", "Go back"),
    ("Super+]", "Forward", "Go forward"),
    ("Super+,", "App Settings", "Open the app's settings"),
    ("Super+Left", "Line Start", "Move to the beginning of the line"),
    ("Super+Right", "Line End", "Move to the end of the line"),
    ("Super+Up", "Top", "Move to the top"),
    ("Super+Down", "Bottom", "Move to the bottom"),
    ("Super+BackSpace", "Delete Line", "Delete to the beginning of the line"),
    ("Alt+Left", "Word Back", "Move one word back"),
    ("Alt+Right", "Word Forward", "Move one word forward"),
    ("Alt+BackSpace", "Delete Word", "Delete the previous word"),
];

const IN_APPS_LINUX: &[(&str, &str, &str)] = &[
    ("Ctrl+C", "Copy", "Copy"),
    ("Ctrl+X", "Cut", "Cut"),
    ("Ctrl+V", "Paste", "Paste"),
    ("Ctrl+Z", "Undo", "Undo"),
    ("Ctrl+Shift+Z", "Redo", "Redo"),
    ("Ctrl+A", "Select All", "Select all"),
    ("Ctrl+F", "Find", "Find"),
    ("Ctrl+S", "Save", "Save"),
    ("Ctrl+O", "Open", "Open a file"),
    ("Ctrl+P", "Print", "Print"),
    ("Ctrl+N", "New", "New window or document"),
    ("Ctrl+T", "New Tab", "New tab"),
    ("Ctrl+W", "Close Tab", "Close the tab or window"),
    ("Ctrl+Shift+T", "Reopen Tab", "Reopen the last closed tab"),
    ("Ctrl+R", "Reload", "Reload the page"),
    ("Ctrl+L", "Address", "Go to the address bar"),
    ("Ctrl+=", "Zoom In", "Make it bigger"),
    ("Ctrl+-", "Zoom Out", "Make it smaller"),
    ("Ctrl+0", "Actual Size", "Back to actual size"),
    ("Ctrl+Tab", "Next Tab", "Go to the next tab"),
    ("Ctrl+Shift+Tab", "Previous Tab", "Go to the previous tab"),
    ("Alt+Left", "Back", "Go back"),
    ("Alt+Right", "Forward", "Go forward"),
    ("Ctrl+Left", "Word Back", "Move one word back"),
    ("Ctrl+Right", "Word Forward", "Move one word forward"),
    ("Ctrl+BackSpace", "Delete Word", "Delete the previous word"),
    ("Home", "Line Start", "Move to the beginning of the line"),
    ("End", "Line End", "Move to the end of the line"),
    ("Ctrl+Home", "Top", "Move to the top"),
    ("Ctrl+End", "Bottom", "Move to the bottom"),
];

/// Minus any combo niri binds (niri gets it first).
pub fn entries(binds: &[crate::shortcuts::Bound], mac: bool) -> Vec<Entry> {
    let mut all = from_binds(binds);
    let apps = if mac { IN_APPS_MAC } else { IN_APPS_LINUX };
    for (combo, short, long) in apps {
        let (mods, key) = Mods::parse(combo);
        if all.iter().any(|e| e.mods == mods && same_key(&e.key, &key)) {
            continue;
        }
        all.push(Entry { mods, key, short: short.to_string(), long: long.to_string(), kind: Kind::InApps, run: None });
    }
    all
}

/// Leaves out what no key of this layout does. niri's own binds say their key there; one still on
/// a symbol no key has alone got none (`]` on German). An app's own has `+` for `=`.
pub fn on_faces(entries: &mut Vec<Entry>, faces: &[Face]) {
    if faces.is_empty() {
        return;
    }
    let has = |key: &str| faces.iter().any(|f| same_key(&f.bind, key) || f.label == key);
    // (Arabic's digits are found by the Latin ones of the layout beside it.)
    let own_digits = faces.iter().any(|f| f.label.chars().all(|c| c.is_numeric() && !c.is_ascii() && !"½¼¾¹²³".contains(c)) && !f.label.is_empty());
    entries.retain_mut(|e| {
        let symbol = e.key.chars().count() == 1 && e.key.chars().all(|c| c.is_ascii_punctuation() || (c.is_ascii_digit() && !own_digits));
        if !symbol || has(&e.key) {
            return true;
        }
        let plus = e.kind == Kind::InApps && e.key == "=" && has("+");
        if plus {
            e.key = "+".into();
        }
        plus
    });
}

pub fn layers(entries: &[Entry]) -> Vec<(Mods, usize)> {
    let mut out: Vec<(Mods, usize)> = Vec::new();
    for e in entries {
        match out.iter_mut().find(|(m, _)| *m == e.mods) {
            Some((_, n)) => *n += 1,
            None => out.push((e.mods, 1)),
        }
    }
    out.sort_by_key(|(m, n)| (m.rank(), usize::MAX - n));
    out
}

pub fn matches(entry: &Entry, query: &str) -> bool {
    let hay = format!("{} {} {} {}", entry.short, entry.long, entry.kind.name(), entry.combo()).to_lowercase();
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    !words.is_empty() && words.iter().all(|w| hay.contains(w.as_str()))
}

/// A line of the list: an action, and every combination that does it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub long: String,
    pub combos: Vec<String>,
    pub run: Option<Value>,
}

/// "super+shift+4" or "super shift 4"; `None` without a modifier and a key.
fn combo_in(query: &str) -> Option<(Mods, String)> {
    let query = if query.contains('+') { query.to_string() } else { query.split_whitespace().collect::<Vec<_>>().join("+") };
    let (mods, key) = Mods::parse(&query);
    let whole = !key.is_empty() && (key == "+" || !key.ends_with('+'));
    (whole && !mods.is_empty()).then_some((mods, key))
}

/// The list, by category. A whole combination finds only what it does; `pressed`: it was pressed,
/// not typed, so nothing that merely contains it is found either.
pub fn rows(entries: &[Entry], query: &str, pressed: bool) -> Vec<Row> {
    let mut seen: Vec<(Mods, String)> = Vec::new();
    // niri's own come first in `entries`, and get the key.
    let entries: Vec<&Entry> = entries
        .iter()
        .filter(|e| {
            let combo = (e.mods, e.key.to_lowercase());
            let first = !seen.contains(&combo);
            seen.push(combo);
            first
        })
        .collect();
    let exact: Vec<&Entry> = combo_in(query).map(|(mods, key)| entries.iter().copied().filter(|e| e.mods == mods && (e.on(&key) || same_key(&key_said(&e.key), &key))).collect()).unwrap_or_default();
    let found = if !exact.is_empty() {
        exact
    } else if query.is_empty() {
        entries
    } else if pressed {
        Vec::new()
    } else {
        entries.into_iter().filter(|e| matches(e, query)).collect()
    };
    let mut rows: Vec<Row> = Vec::new();
    for kind in Kind::ALL {
        for e in found.iter().filter(|e| e.kind == kind) {
            match rows.iter_mut().find(|r| r.kind == kind && r.long == e.long && r.run == e.run) {
                Some(row) => row.combos.push(e.combo()),
                None => rows.push(Row { kind, long: e.long.clone(), combos: vec![e.combo()], run: e.run.clone() }),
            }
        }
    }
    rows
}

/// Most matches wins, desktop bindings first, ties to `now`.
pub fn layer_for(entries: &[Entry], query: &str, now: Mods) -> Option<Mods> {
    let found: Vec<&Entry> = entries.iter().filter(|e| matches(e, query)).collect();
    if found.is_empty() {
        return None;
    }
    let mut counted: Vec<(Mods, usize, bool)> = Vec::new();
    for e in &found {
        let desktop = e.kind != Kind::InApps;
        match counted.iter_mut().find(|(m, _, _)| *m == e.mods) {
            Some((_, n, d)) => {
                *n += 1;
                *d |= desktop;
            }
            None => counted.push((e.mods, 1, desktop)),
        }
    }
    counted.sort_by_key(|(m, n, d)| (!*d, usize::MAX - n, *m != now, m.rank()));
    counted.first().map(|(m, _, _)| *m)
}

/// Position and size in key widths (a letter key is 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cap {
    pub code: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const FN_ROW: f32 = 0.7;
const TOP: f32 = FN_ROW + 0.18;
pub const WIDE: f32 = 16.;
pub const TALL: f32 = TOP + 5.;

/// ISO for all layouts except US-style ones (US, Dvorak, Colemak, Korean, Japanese, unknown).
pub fn iso(layout: &str) -> bool {
    let l = layout.to_lowercase();
    !(l.is_empty() || l.starts_with("english (us") || l.contains("dvorak") || l.contains("colemak") || l.contains("unknown") || l.starts_with("korean") || l.starts_with("japanese"))
}

pub fn board(iso: bool) -> Vec<Cap> {
    let mut caps = Vec::new();
    let mut row = |y: f32, h: f32, keys: &[(u32, f32)]| {
        let mut x = 0.;
        for &(code, w) in keys {
            if code != 0 {
                caps.push(Cap { code, x, y, w, h });
            }
            x += w;
        }
    };
    let mut f: Vec<(u32, f32)> = vec![(1, 1.)];
    f.extend((59..=68).map(|c| (c, 1.)));
    f.extend([(87, 1.), (88, 1.), (99, 1.), (110, 1.), (111, 1.)]);
    row(0., FN_ROW, &f);
    let y = |n: f32| TOP + n;
    let mut r1: Vec<(u32, f32)> = vec![(41, 1.)];
    r1.extend((2..=13).map(|c| (c, 1.)));
    r1.extend([(14, 2.), (102, 1.)]);
    row(y(0.), 1., &r1);
    let letters = |from: u32, to: u32| (from..=to).map(|c| (c, 1.)).collect::<Vec<_>>();
    if iso {
        let mut r2 = vec![(15, 1.5)];
        r2.extend(letters(16, 27));
        r2.extend([(0, 0.25), (28, 1.25), (104, 1.)]);
        row(y(1.), 1., &r2);
        let mut r3 = vec![(58, 1.75)];
        r3.extend(letters(30, 40));
        r3.extend([(43, 1.), (0, 1.25), (109, 1.)]);
        row(y(2.), 1., &r3);
        let mut r4 = vec![(42, 1.25), (86, 1.)];
        r4.extend(letters(44, 53));
        r4.extend([(54, 1.75), (103, 1.), (107, 1.)]);
        row(y(3.), 1., &r4);
    } else {
        let mut r2 = vec![(15, 1.5)];
        r2.extend(letters(16, 27));
        r2.extend([(43, 1.5), (104, 1.)]);
        row(y(1.), 1., &r2);
        let mut r3 = vec![(58, 1.75)];
        r3.extend(letters(30, 40));
        r3.extend([(28, 2.25), (109, 1.)]);
        row(y(2.), 1., &r3);
        let mut r4 = vec![(42, 2.25)];
        r4.extend(letters(44, 53));
        r4.extend([(54, 1.75), (103, 1.), (107, 1.)]);
        row(y(3.), 1., &r4);
    }
    row(y(4.), 1., &[(29, 1.25), (125, 1.25), (56, 1.25), (57, 6.25), (100, 1.25), (97, 1.25), (0, 0.5), (105, 1.), (108, 1.), (106, 1.)]);
    if iso {
        for cap in caps.iter_mut().filter(|c| c.code == 28) {
            cap.h = 2.;
        }
    }
    caps
}

/// Used until the compositor reports its keymap.
fn us(code: u32) -> Option<(&'static str, &'static str)> {
    const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
    const TOP: [&str; 10] = ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"];
    const HOME: [&str; 9] = ["a", "s", "d", "f", "g", "h", "j", "k", "l"];
    const BOTTOM: [&str; 7] = ["z", "x", "c", "v", "b", "n", "m"];
    Some(match code {
        2..=11 => (DIGITS[(code - 2) as usize], DIGITS[(code - 2) as usize]),
        16..=25 => (TOP[(code - 16) as usize], TOP[(code - 16) as usize]),
        30..=38 => (HOME[(code - 30) as usize], HOME[(code - 30) as usize]),
        44..=50 => (BOTTOM[(code - 44) as usize], BOTTOM[(code - 44) as usize]),
        12 => ("minus", "-"),
        13 => ("equal", "="),
        26 => ("bracketleft", "["),
        27 => ("bracketright", "]"),
        39 => ("semicolon", ";"),
        40 => ("apostrophe", "'"),
        41 => ("grave", "`"),
        43 => ("backslash", "\\"),
        51 => ("comma", ","),
        52 => ("period", "."),
        53 => ("slash", "/"),
        86 => ("less", "<"),
        1 => ("Escape", ""),
        14 => ("BackSpace", ""),
        15 => ("Tab", ""),
        28 => ("Return", ""),
        29 => ("Control_L", ""),
        42 => ("Shift_L", ""),
        54 => ("Shift_R", ""),
        56 => ("Alt_L", ""),
        57 => ("space", " "),
        58 => ("Caps_Lock", ""),
        59..=68 => (["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10"][(code - 59) as usize], ""),
        87 => ("F11", ""),
        88 => ("F12", ""),
        97 => ("Control_R", ""),
        99 => ("Print", ""),
        100 => ("Alt_R", ""),
        102 => ("Home", ""),
        103 => ("Up", ""),
        104 => ("Prior", ""),
        105 => ("Left", ""),
        106 => ("Right", ""),
        107 => ("End", ""),
        108 => ("Down", ""),
        109 => ("Next", ""),
        110 => ("Insert", ""),
        111 => ("Delete", ""),
        125 => ("Super_L", ""),
        126 => ("Super_R", ""),
        127 => ("Menu", ""),
        _ => return None,
    })
}

fn us_shifted(text: &str) -> &'static str {
    const PAIRS: [(&str, &str); 21] = [("1", "!"), ("2", "@"), ("3", "#"), ("4", "$"), ("5", "%"), ("6", "^"), ("7", "&"), ("8", "*"), ("9", "("), ("0", ")"), ("-", "_"), ("=", "+"), ("[", "{"), ("]", "}"), (";", ":"), ("'", "\""), ("`", "~"), ("\\", "|"), (",", "<"), (".", ">"), ("/", "?")];
    PAIRS.iter().find(|(t, _)| *t == text).map_or("", |(_, s)| s)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub code: u32,
    pub name: String,
    pub text: String,
    /// With Shift: the text, and the keysym's name.
    pub shifted: [String; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub label: String,
    pub bind: String,
    pub shifted: [String; 2],
    pub modifier: Option<Mod>,
}

pub fn face(code: u32, said: &[Said]) -> Option<Face> {
    let (name, text, shifted) = match said.iter().find(|s| s.code == code) {
        Some(s) => (s.name.clone(), s.text.clone(), s.shifted.clone()),
        None => {
            let (n, t) = us(code)?;
            (n.to_string(), t.to_string(), [us_shifted(t).to_string(), String::new()])
        }
    };
    let modifier = match name.as_str() {
        "Super_L" | "Super_R" | "Meta_L" | "Meta_R" | "Hyper_L" | "Hyper_R" => Some(Mod::Super),
        "Control_L" | "Control_R" => Some(Mod::Ctrl),
        "Shift_L" | "Shift_R" => Some(Mod::Shift),
        "Alt_L" | "Alt_R" => Some(Mod::Alt),
        _ => None,
    };
    let named = match name.as_str() {
        "Escape" => Some("Esc"),
        "BackSpace" => Some("Backspace"),
        "Tab" | "ISO_Left_Tab" => Some("Tab"),
        "Return" => Some("Enter"),
        "Caps_Lock" => Some("Caps Lock"),
        "Control_L" | "Control_R" => Some("Ctrl"),
        "Shift_L" | "Shift_R" => Some("Shift"),
        "Alt_L" | "Alt_R" => Some("Alt"),
        "ISO_Level3_Shift" | "Mode_switch" => Some("AltGr"),
        "Super_L" | "Super_R" | "Meta_L" | "Meta_R" | "Hyper_L" | "Hyper_R" => Some("Super"),
        "Menu" => Some("Menu"),
        "space" => Some(""),
        "Left" => Some("←"),
        "Right" => Some("→"),
        "Up" => Some("↑"),
        "Down" => Some("↓"),
        "Home" => Some("Home"),
        "End" => Some("End"),
        "Prior" => Some("PgUp"),
        "Next" => Some("PgDn"),
        "Insert" => Some("Ins"),
        "Delete" => Some("Delete"),
        "Print" => Some("PrtSc"),
        other => crate::shortcuts::dead(other),
    };
    let label = match named {
        Some(l) => l.to_string(),
        // Single letters only: ß stays ß.
        None if !text.trim().is_empty() => Some(text.to_uppercase()).filter(|u| u.chars().count() == 1).unwrap_or(text),
        None => name.clone(),
    };
    Some(Face { label, bind: niri_name(&name), shifted, modifier })
}

/// With Shift, gpui says only what the key types then ("$" for Shift+4).
pub fn code_of_pressed(pressed: &str, shift: bool, faces: &[(u32, Face)]) -> Option<u32> {
    let wanted = match pressed {
        "pageup" => "Page Up",
        "pagedown" => "Page Down",
        "enter" => "Enter",
        "space" => "Space",
        "backspace" => "BackSpace",
        "escape" => "Escape",
        "print" => "PrtSc",
        other => other,
    };
    let keys = || faces.iter().filter(|(_, f)| f.modifier.is_none());
    let shifted = shift.then(|| keys().find(|(_, f)| f.shifted.iter().any(|s| !s.is_empty() && s.eq_ignore_ascii_case(wanted)))).flatten();
    shifted.or_else(|| keys().find(|(_, f)| same_key(&f.bind, wanted) || same_key(&f.bind, &niri_name(wanted)) || f.label.to_lowercase() == wanted.to_lowercase())).map(|(c, _)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::Bound;

    fn b(key: &str, title: Option<&str>, action: &str) -> Bound {
        Bound { key: key.into(), title: title.map(str::to_string), action: action.into() }
    }

    #[test]
    fn modifiers_and_the_key() {
        let (m, k) = Mods::parse("Super+Shift+/");
        assert_eq!((m, k.as_str()), (Mods { super_: true, shift: true, ..Mods::NONE }, "/"));
        let (m, k) = Mods::parse("PrtSc");
        assert!(m.is_empty() && k == "PrtSc");
        let (m, k) = Mods::parse("Ctrl+Alt++");
        assert_eq!((m, k.as_str()), (Mods { ctrl: true, alt: true, ..Mods::NONE }, "+"));
        let (m, k) = Mods::parse("Super+Page Down");
        assert!(m.super_ && k == "Page Down");
        assert_eq!(Mods { alt: true, super_: true, ctrl: true, shift: true }.said(), "Super+Ctrl+Shift+Alt");
        assert_eq!(Mods::NONE.toggled(Mod::Ctrl).toggled(Mod::Ctrl), Mods::NONE);
    }

    #[test]
    fn niris_actions_in_plain_words() {
        let nami = r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "launcher"])"#;
        assert_eq!(describe(nami, Some("Search apps, files, settings and commands")), ("Search".into(), "Search apps, files, settings and commands".into(), Kind::System));
        assert_eq!(describe(r#"Spawn(["ghostty"])"#, Some("Open a terminal")).0, "Terminal");
        assert_eq!(describe("CloseWindow", None), ("Close".into(), "Close the window".into(), Kind::Windows));
        assert_eq!(describe("FocusWorkspace(Index(3))", None), ("Go to 3".into(), "Go to workspace 3".into(), Kind::Workspaces));
        assert_eq!(describe("FocusWorkspaceRight", None), ("Workspace Right".into(), "Go to the workspace on the right, with Floating windows".into(), Kind::Workspaces));
        assert_eq!(describe("MoveColumnToWorkspace(Index(2), true)", None).1, "Move the window to workspace 2");
        assert_eq!(describe("Screenshot(false, None)", None).2, Kind::Screenshots);
        assert_eq!(describe("SetColumnWidth(AdjustProportion(-10.0))", None).0, "Narrower");
        assert_eq!(describe("SnapWindow(Left)", None).0, "Left Half");
        assert_eq!(describe(r#"Spawn(["/etc/namios/windows", "quit"])"#, None).0, "Quit");
        assert_eq!(describe(r#"Spawn(["obsidian"])"#, Some("Notes")), ("Obsidian".into(), "Notes".into(), Kind::Apps));
        assert_eq!(describe("FocusWindowOrWorkspaceDown", None), ("Focus window or workspace down".into(), "Focus window or workspace down".into(), Kind::Workspaces));
        assert_eq!(describe("ToggleWindowRuleOpacity", Some("See-through")).1, "See-through");
    }

    #[test]
    fn done_from_here_as_niris_socket_takes_it() {
        assert_eq!(run_of("CloseWindow"), Some(json!({"CloseWindow": {}})));
        assert_eq!(run_of(r#"Spawn(["ghostty", "-e", "a \"b\""])"#), Some(json!({"Spawn": {"command": ["ghostty", "-e", "a \"b\""]}})));
        assert_eq!(run_of("FocusWorkspace(Index(4), false)"), run_of("FocusWorkspace(Index(4))"));
        assert_eq!(run_of("MoveColumnLeft(true)"), Some(json!({"MoveColumnLeft": {"focus": true}})));
        assert_eq!(run_of("FocusWorkspaceDown(false)"), Some(json!({"FocusWorkspaceDown": {"skip_animation": false}})));
        assert_eq!(run_of("FocusWorkspace(Index(4))"), Some(json!({"FocusWorkspace": {"reference": {"Index": 4}}})));
        assert_eq!(run_of("MoveColumnToWorkspace(Index(2), false)"), Some(json!({"MoveColumnToWorkspace": {"reference": {"Index": 2}, "focus": false}})));
        assert_eq!(run_of("MoveColumnToWorkspaceDown(true)"), Some(json!({"MoveColumnToWorkspaceDown": {"focus": true}})));
        assert_eq!(run_of("ScreenshotScreen(true, false, None)"), Some(json!({"ScreenshotScreen": {"write_to_disk": true, "show_pointer": false}})));
        assert_eq!(run_of("SnapWindow(Right)"), Some(json!({"SnapWindow": {"to": "Right"}})));
        assert_eq!(run_of("SwitchLayout(Next)"), Some(json!({"SwitchLayout": {"layout": "Next"}})));
        assert_eq!(run_of("SetColumnWidth(AdjustProportion(10.0))"), Some(json!({"SetColumnWidth": {"change": {"AdjustProportion": 10.0}}})));
        assert_eq!(run_of("Quit(false)"), Some(json!({"Quit": {"skip_confirmation": false}})));
        assert_eq!(run_of(r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "keys"])"#), None);
        assert_eq!(run_of(r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "keys", "list"])"#), None);
        assert_eq!(run_of("FocusWorkspace(Name(\"mail\"))"), None);
        assert_eq!(run_of("MoveWindowToMonitor(Some(\"DP-1\"))"), None);
    }

    #[test]
    fn the_desktops_keys_then_the_apps() {
        let binds = [
            b("Super+T", Some("Open a terminal"), r#"Spawn(["ghostty"])"#),
            b("Super+Q", Some("Close the window"), "CloseWindow"),
            b("Super+WheelScrollDown", None, "FocusWorkspaceDown"),
            b("Super+C", None, "CenterColumn"),
        ];
        let mac = entries(&binds, true);
        assert!(!mac.iter().any(|e| e.key.starts_with("Wheel")));
        // Super+C is niri's here, so the app Copy isn't listed on it.
        assert!(mac.iter().filter(|e| e.combo() == "Super+C").count() == 1);
        assert!(mac.iter().any(|e| e.combo() == "Super+V" && e.short == "Paste" && e.kind == Kind::InApps && e.run.is_none()));
        let linux = entries(&binds, false);
        assert!(linux.iter().any(|e| e.combo() == "Ctrl+C" && e.short == "Copy"));
        assert!(!linux.iter().any(|e| e.kind == Kind::InApps && e.mods.super_));
        let layers = layers(&linux);
        assert_eq!(layers[0].0, Mods::NONE);
        assert_eq!(layers[1].0, Mods { super_: true, ..Mods::NONE });
    }

    #[test]
    fn looking_for_one_picks_its_modifiers() {
        let binds = [
            b("PrtSc", None, "Screenshot(false, None)"),
            b("Super+Shift+3", None, "ScreenshotScreen(true, false, None)"),
            b("Super+Shift+4", None, "Screenshot(false, None)"),
            b("Super+Shift+5", None, r#"Spawn(["/run/current-system/sw/bin/nami-desktop", "capture"])"#),
            b("Super+T", None, r#"Spawn(["ghostty"])"#),
        ];
        let all = entries(&binds, true);
        let found: Vec<String> = all.iter().filter(|e| matches(e, "screenshot")).map(Entry::combo).collect();
        assert_eq!(found, ["PrtSc", "Super+Shift+3", "Super+Shift+4", "Super+Shift+5"]);
        let ss = Mods { super_: true, shift: true, ..Mods::NONE };
        assert_eq!(layer_for(&all, "screenshot", Mods { super_: true, ..Mods::NONE }), Some(ss));
        assert_eq!(layer_for(&all, "screenshot", Mods::NONE), Some(ss));
        assert_eq!(layer_for(&all, "area", Mods::NONE), Some(Mods::NONE));
        assert_eq!(layer_for(&all, "terminal", ss), Some(Mods { super_: true, ..Mods::NONE }));
        assert_eq!(layer_for(&all, "nothing like it", Mods::NONE), None);
        assert!(all.iter().any(|e| matches(e, "SHOT screen")));
        assert!(all.iter().any(|e| matches(e, "super+shift+5")));
        assert!(!all.iter().any(|e| matches(e, "")));
        assert_eq!(layer_for(&all, "paste", Mods::NONE), Some(Mods { super_: true, ..Mods::NONE }));
    }

    #[test]
    fn keys_as_niri_names_them() {
        assert_eq!(niri_name("slash"), "/");
        assert_eq!(niri_name("q"), "Q");
        assert_eq!(niri_name("Next"), "Page Down");
        assert_eq!(niri_name("adiaeresis"), "Ä");
        assert_eq!(niri_name("aring"), "aring");
        assert!(same_key("Page Down", "page_down") && same_key("t", "T") && !same_key("T", "Y"));
        assert_eq!(key_said("XF86AudioRaiseVolume"), "Volume Up");
        assert_eq!(key_said("XF86Calculator"), "Calculator Key");
        assert_eq!(key_said("Page Up"), "Page Up");
        assert_eq!(lines_of("Go to First", 7, 2), ["Go to", "First"]);
        assert_eq!(lines_of("Clipboard", 7, 2), ["Clipboard"]);
        assert_eq!(lines_of("Do Not Disturb", 6, 2), ["Do Not", "Disturb"]);
        assert_eq!(lines_of("Turn the screen off", 4, 2), ["Turn", "the screen off"]);
        assert_eq!(lines_of("Screen Shot", 8, 1), ["Screen Shot"]);
    }

    #[test]
    fn the_layouts_keys() {
        let f = face(16, &[]).unwrap();
        assert_eq!((f.label.as_str(), f.bind.as_str(), f.modifier), ("Q", "Q", None));
        assert_eq!(face(53, &[]).unwrap().bind, "/");
        assert_eq!(face(125, &[]).unwrap().modifier, Some(Mod::Super));
        assert_eq!(face(109, &[]).unwrap().bind, "Page Down");
        let de = [
            Said { code: 21, name: "z".into(), text: "z".into(), shifted: Default::default() },
            Said { code: 12, name: "ssharp".into(), text: "ß".into(), shifted: Default::default() },
            Said { code: 13, name: "dead_acute".into(), text: "".into(), shifted: Default::default() },
            Said { code: 39, name: "odiaeresis".into(), text: "ö".into(), shifted: Default::default() },
            Said { code: 44, name: "y".into(), text: "y".into(), shifted: Default::default() },
        ];
        let z = face(21, &de).unwrap();
        assert_eq!((z.label.as_str(), z.bind.as_str()), ("Z", "Z"));
        assert_eq!(face(12, &de).unwrap().label, "ß");
        assert_eq!(face(13, &de).unwrap().label, "´");
        assert_eq!(face(39, &de).unwrap().bind, "Ö");
        let e = &entries(&[b("Super+Z", None, "CloseWindow")], false)[0];
        assert!(e.on(&z.bind) && !e.on(&face(44, &de).unwrap().bind));
        let swapped = [Said { code: 56, name: "Super_L".into(), text: "".into(), shifted: Default::default() }, Said { code: 125, name: "Alt_L".into(), text: "".into(), shifted: Default::default() }];
        assert_eq!(face(56, &swapped).unwrap().modifier, Some(Mod::Super));
        assert_eq!(face(125, &swapped).unwrap().label, "Alt");
    }

    #[test]
    fn the_board_is_whole() {
        for iso in [false, true] {
            let caps = board(iso);
            for cap in &caps {
                assert!(cap.x + cap.w <= WIDE + 0.001 && cap.y + cap.h <= TALL + 0.001, "{cap:?}");
            }
            for (i, a) in caps.iter().enumerate() {
                for c in &caps[i + 1..] {
                    let apart = a.x + a.w <= c.x + 0.001 || c.x + c.w <= a.x + 0.001 || a.y + a.h <= c.y + 0.001 || c.y + c.h <= a.y + 0.001;
                    assert!(apart, "{a:?} {c:?}");
                }
            }
            assert!(caps.iter().all(|c| face(c.code, &[]).is_some()));
            assert_eq!(caps.iter().any(|c| c.code == 86), iso);
        }
        assert!(iso("German") && iso("Danish") && iso("English (UK)") && !iso("English (US)") && !iso(""));
    }

    #[test]
    fn a_pressed_key_on_the_board() {
        let faces: Vec<(u32, Face)> = board(false).iter().filter_map(|c| Some((c.code, face(c.code, &[])?))).collect();
        assert_eq!(code_of_pressed("t", false, &faces), Some(20));
        assert_eq!(code_of_pressed("pagedown", false, &faces), Some(109));
        assert_eq!(code_of_pressed("/", false, &faces), Some(53));
        assert_eq!(code_of_pressed("left", false, &faces), Some(105));
        assert_eq!(code_of_pressed("f5", false, &faces), Some(63));
        // Super+Shift+4 and Super+Shift+/, as gpui says them.
        assert_eq!(code_of_pressed("$", true, &faces), Some(5));
        assert_eq!(code_of_pressed("?", true, &faces), Some(53));
        assert_eq!(code_of_pressed("t", true, &faces), Some(20));
        // Danish: `/` is Shift+7, `?` Shift+`+`.
        let dk = [Said { code: 8, name: "7".into(), text: "7".into(), shifted: ["/".into(), "slash".into()] }, Said { code: 12, name: "plus".into(), text: "+".into(), shifted: ["?".into(), "question".into()] }];
        let faces: Vec<(u32, Face)> = [8, 12].iter().filter_map(|c| Some((*c, face(*c, &dk)?))).collect();
        assert_eq!(code_of_pressed("/", true, &faces), Some(8));
        assert_eq!(code_of_pressed("?", true, &faces), Some(12));
    }

    fn shipped(name: &str) -> Vec<Entry> {
        let text = match name {
            "linux-scrolling" => include_str!("../testdata/niri-binds/linux-scrolling.json"),
            "linux-tiling" => include_str!("../testdata/niri-binds/linux-tiling.json"),
            "mac-scrolling" => include_str!("../testdata/niri-binds/mac-scrolling.json"),
            _ => include_str!("../testdata/niri-binds/mac-tiling.json"),
        };
        let v: Value = serde_json::from_str(text).unwrap();
        let binds: Vec<Bound> = v["binds"].as_array().unwrap().iter().map(|x| b(x["key"].as_str().unwrap(), x["title"].as_str(), x["action"].as_str().unwrap())).collect();
        entries(&binds, v["mac_keys"].as_bool().unwrap())
    }

    const SHIPPED: [&str; 4] = ["linux-scrolling", "linux-tiling", "mac-scrolling", "mac-tiling"];

    #[test]
    fn the_list_by_action() {
        let all = shipped("mac-scrolling");
        let whole = rows(&all, "", false);
        let kinds: Vec<usize> = whole.iter().map(|r| Kind::ALL.iter().position(|k| *k == r.kind).unwrap()).collect();
        assert!(kinds.is_sorted() && kinds.first() == Some(&0) && kinds.last() == Some(&5));
        // Every combination once, whatever does it.
        let mut combos: Vec<&String> = whole.iter().flat_map(|r| &r.combos).collect();
        let n = combos.len();
        combos.sort();
        combos.dedup();
        assert_eq!(combos.len(), n);
        let found = rows(&all, "entire SCREEN", false);
        assert!(!found.is_empty() && found.iter().all(|r| r.kind == Kind::Screenshots), "{found:?}");
        assert!(found[0].combos.contains(&"Super+Shift+3".to_string()) && found[0].run.is_some());
        assert_eq!(rows(&all, "paste", false).len(), 1);
        assert!(rows(&all, "nothing like it", false).is_empty());
    }

    #[test]
    fn the_list_by_combination() {
        let all = shipped("linux-scrolling");
        let one = |query: &str, pressed: bool| {
            let found = rows(&all, query, pressed);
            assert_eq!(found.len(), 1, "{query}: {found:?}");
            (found[0].long.clone(), found[0].combos.join(" "))
        };
        // Whole: only that one, not Super+Tab with it. In any order, any case, as a person types it.
        assert_eq!(one("super+t", false), ("Open Terminal".into(), "Super+T".into()));
        assert_eq!(one("Shift+Super+3", false).1, "Super+Shift+3");
        assert_eq!(one("cmd shift 3", false).1, "Super+Shift+3");
        assert_eq!(one("super+page down", false).1, "Super+Page Down");
        assert_eq!(one("Super+Shift+/", true).0, "Show Keyboard Shortcuts");
        // On its way to one: what starts so.
        assert!(rows(&all, "super+ta", false).iter().any(|r| r.combos.contains(&"Super+Tab".to_string())));
        // Pressed, and nothing has it: nothing (Super+Ctrl+Page Down starts with it).
        assert!(rows(&all, "Super+Ctrl+P", true).is_empty());
        assert!(!rows(&all, "Super+Ctrl+P", false).is_empty());
        assert_eq!(combo_in("Super++"), Some((Mods { super_: true, ..Mods::NONE }, "+".into())));
        assert_eq!(combo_in("super+"), None);
        assert_eq!(combo_in("window"), None);
    }

    /// The combinations a KDL file of ours binds, with what each does. (`unbind` lines left out.)
    fn bound_in(text: &str) -> Vec<(Mods, String, String)> {
        text.lines()
            .filter_map(|l| {
                let l = l.trim();
                let (key, _) = l.split_once(char::is_whitespace)?;
                let (_, does) = l.split_once('{')?;
                let (mods, k) = Mods::parse(key);
                let media = key.starts_with("XF86") || key == "Print";
                ((!mods.is_empty() || media) && !k.is_empty() && !does.contains("unbind")).then(|| (mods, niri_name(match k.as_str() { "Slash" => "slash", o => o }), does.trim().to_string()))
            })
            .collect()
    }

    /// Danish: `=` with Shift, `[` with AltGr; the key above Tab has ½.
    #[test]
    fn keys_no_us_keyboard_has() {
        let said = |code: u32, name: &str, text: &str| Said { code, name: name.into(), text: text.into(), shifted: Default::default() };
        let keys = [said(41, "onehalf", "½"), said(12, "plus", "+"), said(27, "dead_diaeresis", ""), said(53, "minus", "-")];
        let faces: Vec<(u32, Face)> = keys.iter().map(|k| (k.code, face(k.code, &keys).unwrap())).collect();
        let only: Vec<Face> = faces.iter().map(|(_, f)| f.clone()).collect();
        let mut all = entries(&[b("Super+½", None, "FocusColumnLeft"), b("Super+¨", None, "FocusColumnRight"), b("Super+]", None, "ConsumeOrExpelWindowRight"), b("Super+6", None, "FocusWorkspace(Index(6))")], true);
        on_faces(&mut all, &only);
        let on = |code: u32| all.iter().find(|e| e.mods.super_ && !e.mods.shift && e.on_face(&faces.iter().find(|(c, _)| *c == code).unwrap().1)).map(|e| e.short.clone());
        assert!(on(41).is_some() && on(27).is_some());
        assert_eq!(on(12).as_deref(), Some("Zoom In"));
        assert!(!all.iter().any(|e| ["[", "]", "=", "6"].contains(&e.key.as_str())));
        assert_eq!(code_of_pressed("½", false, &faces), Some(41));
        assert_eq!(rows(&all, "Super+½", true).len(), 1);
    }

    /// `/` where it needs Shift, and where the key that opens it types no ASCII.
    #[test]
    fn opened_with_the_layouts_own_keys() {
        let said = |code: u32, name: &str, text: &str, shifted: [&str; 2]| Said { code, name: name.into(), text: text.into(), shifted: shifted.map(str::to_string) };
        let keys = [said(8, "7", "7", ["/", "slash"]), said(53, "eacute", "é", ["É", "Eacute"])];
        let faces: Vec<(u32, Face)> = keys.iter().map(|k| (k.code, face(k.code, &keys).unwrap())).collect();
        let nami = |args: &str| format!(r#"Spawn(["/run/current-system/sw/bin/nami-desktop", {args}])"#);
        let all = entries(&[b("Super+Shift+É", None, &nami(r#""keys""#)), b("Super+Ctrl+Shift+7", None, &nami(r#""keys", "list""#))], false);
        let opens = |pressed: &str, ctrl: bool| {
            let code = code_of_pressed(pressed, true, &faces)?;
            let (_, face) = faces.iter().find(|(c, _)| *c == code)?;
            all.iter().find(|e| e.mods == Mods { super_: true, shift: true, ctrl, alt: false } && e.on_face(face))?.opens()
        };
        assert_eq!(opens("É", false), Some(false));
        assert_eq!(opens("/", true), Some(true));
        assert_eq!(opens("/", false), None);
        assert_eq!(code_of_pressed("é", false, &faces), Some(53));
        assert_eq!(rows(&all, "super+shift+é", false)[0].combos, ["Super+Shift+É"]);
    }

    #[test]
    fn nothing_else_has_the_keys_that_open_it() {
        let packages = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../namios/packages");
        let mut ours: Vec<(Mods, String, String)> = Vec::new();
        for p in std::fs::read_dir(packages).unwrap().flatten() {
            ours.extend(bound_in(&std::fs::read_to_string(p.path().join("package.nami")).unwrap_or_default()));
        }
        assert!(ours.len() > 200, "{}", ours.len());
        for (combo, args) in [("Super+Shift+/", r#""keys";"#), ("Super+Ctrl+/", r#""keys" "list";"#)] {
            let (mods, key) = Mods::parse(combo);
            let does: Vec<&str> = ours.iter().filter(|(m, k, _)| *m == mods && same_key(k, &key)).map(|(_, _, d)| d.as_str()).collect();
            assert_eq!(does.len(), 1, "{combo}: {does:?}");
            assert!(does[0].contains(args), "{combo}: {does:?}");
            // Nor an app's own, in either key mode, however windows go.
            for name in SHIPPED {
                for e in shipped(name).iter().filter(|e| e.mods == mods && e.on(&key)) {
                    assert!(e.long.starts_with("Show Keyboard Shortcuts"), "{name}: {combo} is {}", e.long);
                }
            }
            for s in crate::shortcuts::ALL {
                for usual in [s.default, s.mac] {
                    let (m, k) = Mods::parse(usual);
                    assert!(!(m == mods && same_key(&niri_name(&k), &key)), "{} is {combo}", s.label);
                }
            }
        }
    }
}
