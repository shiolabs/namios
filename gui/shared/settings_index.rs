//! The single list of Settings categories, rows and search keywords, for Settings and the launcher.
//! Plain data; nami-desktop includes this file via `#[path]`.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Agent,
    Appearance,
    Network,
    Bluetooth,
    Phone,
    Dock,
    MenuBar,
    Notifications,
    Sound,
    Power,
    Privacy,
    Displays,
    Keyboard,
    Shortcuts,
    Accessibility,
    Startup,
    DefaultApps,
    Printers,
    Components,
    Terminal,
    Computer,
    DateTime,
    Storage,
    Sharing,
    Accounts,
}

/// Last field: exists only on namiOS's desktop. Most used first within each group.
pub const PARTS: [(Part, &str, &str, bool); 25] = [
    (Part::Agent, "Agent", "message", true),
    (Part::Network, "Wi-Fi & Network", "wifi", true),
    (Part::Bluetooth, "Bluetooth", "bluetooth", true),
    (Part::Phone, "Phone", "phone", true),
    (Part::Displays, "Displays", "monitor", true),
    (Part::Sound, "Sound", "volume", true),
    (Part::Power, "Battery & Power", "battery", true),
    (Part::Keyboard, "Keyboard & Mouse", "keyboard", true),
    (Part::Printers, "Printers", "printer", true),
    (Part::Appearance, "Appearance", "contrast", true),
    (Part::Components, "Desktop", "blocks", true),
    (Part::Notifications, "Notifications", "bell", true),
    (Part::Dock, "Windows & Dock", "window", true),
    (Part::MenuBar, "Menu Bar", "menu-bar", true),
    (Part::Accessibility, "Accessibility", "accessibility", true),
    (Part::DateTime, "Date & Time", "clock", true),
    (Part::Storage, "Storage", "disk", false),
    (Part::Accounts, "Internet Accounts", "at-sign", true),
    (Part::Privacy, "Privacy & Security", "privacy", true),
    (Part::Computer, "General", "settings", false),
    (Part::Shortcuts, "Shortcuts", "command", true),
    (Part::Startup, "Startup Apps", "startup", true),
    (Part::DefaultApps, "Default Apps", "default-apps", true),
    (Part::Sharing, "Sharing", "screen-share", true),
    (Part::Terminal, "Terminal", "terminal", false),
];

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Switch(bool),
    Choice(&'static [(&'static str, &'static str)], &'static str),
    Step(&'static [&'static str], &'static str, &'static str),
    Flag(&'static str, &'static str),
    Slider(&'static [&'static str], &'static str, (&'static str, &'static str)),
}

/// When unset, the default follows the key mode.
pub const ACCENTS: &[&str] = &["namios", "keyboard", "accents"];
pub const TAP: &[&str] = &["namios", "trackpad", "tap"];
pub const WEATHER: &[&str] = &["namios", "weather", "on"];
/// `true` is omitted from the file and `false` is written.
const ON_LEFT_OUT: &[&[&str]] = &[TAP, WEATHER];
/// When unset, derived from the legacy blur-behind-windows setting.
pub const GLASS: &[&str] = &["namios", "appearance", "glass"];
pub const GLASS_IN_APPS: &[&str] = &["namios", "appearance", "glass-in-apps"];

pub struct Setting {
    pub part: Part,
    pub card: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub path: &'static [&'static str],
    pub kind: Kind,
    pub words: &'static str,
}

const SIZES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large")];
/// Normal is 24 pt; legacy `small` reads as Normal.
const POINTERS: &[(&str, &str)] = &[("medium", "Normal"), ("large", "Large"), ("larger", "Larger"), ("largest", "Largest")];
const TEXT_SIZES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large"), ("larger", "Larger")];
const SPEEDS: &[(&str, &str)] = &[("slow", "Slow"), ("medium", "Medium"), ("fast", "Fast")];
/// Includes the legacy values slow, medium and fast.
pub const PACES: &[&str] = &["slowest", "slower", "slow", "medium", "fast", "faster", "fastest"];
const SLOW_FAST: (&str, &str) = ("Slow", "Fast");
const SWIPE_WORKSPACES: &[(&str, &str)] = &[("three", "Swipe with Three Fingers"), ("four", "Swipe with Four Fingers"), ("off", "Off")];
const SWIPE_UP: &[(&str, &str)] = &[("three", "Swipe Up with Three Fingers"), ("four", "Swipe Up with Four Fingers"), ("off", "Off")];
const TRACKPAD_WORDS: &str = "touchpad trackpad";
const HOURS: &[&str] = &["00:00", "00:30", "01:00", "01:30", "02:00", "02:30", "03:00", "03:30", "04:00", "04:30", "05:00", "05:30", "06:00", "06:30", "07:00", "07:30", "08:00", "08:30", "09:00", "09:30", "10:00", "10:30", "11:00", "11:30", "12:00", "12:30", "13:00", "13:30", "14:00", "14:30", "15:00", "15:30", "16:00", "16:30", "17:00", "17:30", "18:00", "18:30", "19:00", "19:30", "20:00", "20:30", "21:00", "21:30", "22:00", "22:30", "23:00", "23:30"];
const LIMITS: &[&str] = &["20", "30", "40", "50", "60", "70", "80", "90"];
const SCREEN_OFF: &[(&str, &str)] = &[("1", "1 min"), ("5", "5 min"), ("10", "10 min"), ("30", "30 min"), ("never", "Never")];
const SLEEP: &[(&str, &str)] = &[("5", "5 min"), ("15", "15 min"), ("30", "30 min"), ("60", "1 hour"), ("never", "Never")];

/// True if `value` is an off value that is also the absent default, so writers unset the key.
/// Off values that aren't the default (glass off, `ACCENTS`) are written.
pub fn without(path: &[&str], value: &serde_json::Value) -> bool {
    if ON_LEFT_OUT.contains(&path) {
        return value == &serde_json::Value::Bool(true);
    }
    path != ACCENTS
        && SETTINGS.iter().filter(|s| s.path == path).any(|s| match (&s.kind, value) {
            (Kind::Switch(false), serde_json::Value::Bool(false)) => true,
            (Kind::Choice(_, default), serde_json::Value::String(v)) => v == default && matches!(*default, "off" | "none"),
            (Kind::Flag(_, off), serde_json::Value::String(v)) => v == off && matches!(*off, "off" | "none"),
            _ => false,
        })
}

/// Maps to niri gestures in namios/desktop/niri/27.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swipes {
    pub workspaces: Option<u8>,
    pub overview: Option<u8>,
    pub columns: Option<u8>,
    pub drag: bool,
}

impl Swipes {
    pub fn workspaces_in(&self, _floating: bool) -> Option<u8> {
        self.workspaces
    }

    pub fn overview_in(&self, floating: bool) -> Vec<u8> {
        let own = self.overview.filter(|n| floating || Some(*n) != self.workspaces);
        let theirs = self.workspaces.filter(|_| floating);
        let mut all: Vec<u8> = own.into_iter().chain(theirs).collect();
        all.sort();
        all.dedup();
        all
    }

    /// `None` if that would be three with three-finger drag on.
    pub fn columns_in(&self, floating: bool) -> Option<u8> {
        let columns = match self.columns {
            Some(n) if floating && Some(n) == self.workspaces => Some(7 - n),
            other => other,
        };
        columns.filter(|n| !(self.drag && *n == 3))
    }
}

/// With three-finger drag on, any three-finger swipe uses four.
pub fn trackpad_swipes(workspaces: Option<&str>, mission_control: Option<&str>, three_finger_drag: bool) -> Swipes {
    let fingers = |word: Option<&str>, default: u8| match word.unwrap_or(if default == 3 { "three" } else { "four" }) {
        "off" => None,
        "three" if !three_finger_drag => Some(3),
        _ => Some(4),
    };
    Swipes { workspaces: fingers(workspaces, 3), overview: fingers(mission_control, 4), columns: Some(if three_finger_drag { 4 } else { 3 }), drag: three_finger_drag }
}

/// Must match the desktop's corners.rs.
const CORNER_ACTIONS: &[(&str, &str)] = &[("off", "Nothing"), ("mission-control", "All Windows"), ("all-apps", "All Apps"), ("desktop", "Show Desktop"), ("lock", "Lock Screen"), ("notifications", "Notifications"), ("controls", "Control Center"), ("focus", "Do Not Disturb")];
const HOT_CORNER_WORDS: &str = "hot corners screen corner pointer mouse mission control overview show desktop lock notifications control center do not disturb";

pub const SETTINGS: &[Setting] = &[
    Setting { part: Part::Appearance, card: "", label: "Appearance", hint: "Auto switches to dark at sunset and back to light at sunrise.", path: &["namios", "appearance", "look"], kind: Kind::Choice(&[("light", "Light"), ("dark", "Dark"), ("auto", "Auto")], crate::themes::DEFAULT_APPEARANCE), words: "theme dark mode night color colour automatic schedule" },
    Setting { part: Part::Appearance, card: "", label: "Frosted glass", hint: "Blurs what's behind the menu bar, Dock, menus and panels.", path: GLASS, kind: Kind::Choice(&[("off", "Off"), ("subtle", "Subtle"), ("medium", "Medium"), ("strong", "Strong")], "subtle"), words: "blur behind windows transparent transparency translucent glass frosted vibrancy see-through macos effect" },
    Setting { part: Part::Appearance, card: "", label: "Frosted glass in apps", hint: "Blurs what's behind app windows, such as Terminal and Files. When off, app windows are solid.", path: GLASS_IN_APPS, kind: Kind::Switch(false), words: "glass blur apps windows terminal files transparent transparency translucent see-through opaque solid background" },
    Setting { part: Part::Appearance, card: "", label: "Glass", hint: "Bends what's behind the edges of the menu bar, Dock, menus and panels, with a rim that catches the light.", path: &["namios", "appearance", "lens"], kind: Kind::Choice(&[("off", "Off"), ("subtle", "Subtle"), ("medium", "Medium"), ("strong", "Strong")], "off"), words: "liquid glass clear lens refraction edges rim highlight transparent see-through translucent macos tahoe effect" },
    Setting { part: Part::Appearance, card: "Wallpaper", label: "Effect", hint: "Dots shows your wallpaper as small dots, like an LED screen. Blur softens it. Mono makes it grey. Dim darkens it.", path: &["namios", "appearance", "wallpaper-effect"], kind: Kind::Choice(&[("none", "None"), ("dots", "Dots"), ("blur", "Blur"), ("mono", "Mono"), ("dim", "Dim")], "none"), words: "wallpaper effect dots dot matrix halftone led pixel pattern blur blurred soft mono grey gray black white dim dark darker background" },
    Setting { part: Part::Accessibility, card: "Vision", label: "Text size", hint: "In apps, in Settings, and on the desktop's bar and panels.", path: &["namios", "appearance", "text-size"], kind: Kind::Choice(TEXT_SIZES, "medium"), words: "font bigger larger zoom appearance" },
    Setting { part: Part::Accessibility, card: "Vision", label: "Increase contrast", hint: "Uses black and white with one accent colour. Nothing is transparent. Turning it off restores the namiOS theme.", path: &["namios", "appearance", "theme"], kind: Kind::Flag(crate::themes::HIGH_CONTRAST, "nami"), words: "colours colors theme read vision" },
    Setting { part: Part::Accessibility, card: "Vision", label: "Reduce transparency", hint: "Makes the menu bar, Dock, menus, panels and sidebars solid, regardless of Frosted glass and Glass.", path: &["namios", "appearance", "reduce-transparency"], kind: Kind::Switch(false), words: "frosted glass blur see-through translucent solid vision" },
    Setting { part: Part::Accessibility, card: "Vision", label: "Pointer size", hint: "", path: &["namios", "appearance", "cursor"], kind: Kind::Choice(POINTERS, "medium"), words: "cursor mouse bigger appearance" },
    Setting { part: Part::Accessibility, card: "Vision", label: "Highlight the active window", hint: "Draws a wide, high-contrast border around the window with keyboard focus.", path: &["namios", "appearance", "clear-focus"], kind: Kind::Switch(false), words: "focus outline border visible" },
    Setting { part: Part::Accessibility, card: "Motion", label: "Reduce motion", hint: "Panels, notifications and windows fade in instead of sliding or growing, and nothing bounces.", path: &["namios", "appearance", "reduce-motion"], kind: Kind::Switch(false), words: "motion reduce animations effects still vestibular fade dizzy" },
    Setting { part: Part::Accessibility, card: "Motion", label: "Animations", hint: "When off, windows and menus appear instantly and Dock icons don't magnify.", path: &["namios", "appearance", "animations"], kind: Kind::Switch(true), words: "motion reduce effects still vestibular appearance" },
    Setting { part: Part::Displays, card: "Night Light", label: "Schedule", hint: "Warmer colours are easier on the eyes at night.", path: &["namios", "night", "when"], kind: Kind::Choice(&[("off", "Off"), ("sunset", "Sunset to Sunrise"), ("always", "Always")], "off"), words: "night shift gamma blue light schedule" },
    Setting { part: Part::Displays, card: "Night Light", label: "Warmth", hint: "", path: &["namios", "night", "warmth"], kind: Kind::Choice(&[("slight", "Low"), ("medium", "Medium"), ("warm", "High")], "medium"), words: "night shift temperature colour" },
    Setting { part: Part::MenuBar, card: "", label: "Position on screen", hint: "", path: &["namios", "bar", "position"], kind: Kind::Choice(&[("top", "Top"), ("bottom", "Bottom")], "top"), words: "edge side move taskbar panel" },
    Setting { part: Part::MenuBar, card: "", label: "Background", hint: "Clear turns solid when a window is next to the menu bar. Always Clear doesn't. Both are solid with Reduce transparency or High contrast on.", path: &["namios", "bar", "style"], kind: Kind::Choice(&[("clear", "Clear"), ("always-clear", "Always Clear"), ("solid", "Solid")], "clear"), words: "background transparent see-through translucent solid clear style wallpaper macos tahoe" },
    Setting { part: Part::MenuBar, card: "Weather", label: "Show weather", hint: "In the menu bar and below the clock. Asks Open-Meteo for the weather in your time zone's main city, or in the place you set below.", path: WEATHER, kind: Kind::Switch(true), words: "temperature forecast rain sun" },
    Setting { part: Part::MenuBar, card: "Weather", label: "Temperature unit", hint: "", path: &["namios", "weather", "units"], kind: Kind::Choice(&[("c", "Celsius"), ("f", "Fahrenheit")], "c"), words: "units fahrenheit celsius" },
    Setting { part: Part::Power, card: "On Power Adapter", label: "Turn the screen off after", hint: "", path: &["namios", "power", "screen-off"], kind: Kind::Choice(SCREEN_OFF, "10"), words: "idle display timeout monitor blank" },
    Setting { part: Part::Power, card: "On Power Adapter", label: "Sleep after", hint: "", path: &["namios", "power", "sleep"], kind: Kind::Choice(SLEEP, "never"), words: "idle suspend timeout" },
    Setting { part: Part::Power, card: "On Battery", label: "Turn the screen off after", hint: "", path: &["namios", "power", "battery-screen-off"], kind: Kind::Choice(SCREEN_OFF, "5"), words: "idle display timeout monitor laptop" },
    Setting { part: Part::Power, card: "On Battery", label: "Sleep after", hint: "", path: &["namios", "power", "battery-sleep"], kind: Kind::Choice(SLEEP, "15"), words: "idle suspend timeout laptop" },
    Setting { part: Part::Power, card: "On Battery", label: "Use Low Power on battery", hint: "Switches to Low Power when you unplug. Switches back when you plug in.", path: &["namios", "power", "battery-saver"], kind: Kind::Switch(false), words: "low power mode saver automatic unplugged only on battery" },
    Setting { part: Part::Power, card: "Lid", label: "When the lid is closed", hint: "With an external display connected, everything moves to that display.", path: &["namios", "power", "lid"], kind: Kind::Choice(&[("sleep", "Sleep"), ("screen", "Turn Off Screen"), ("nothing", "Do Nothing")], "sleep"), words: "laptop close clamshell suspend" },
    Setting { part: Part::Power, card: "Low Battery", label: "Use Low Power below 20%", hint: "Switches to Low Power. Switches back when you plug in.", path: &["namios", "power", "low-battery-saver"], kind: Kind::Switch(true), words: "low power mode saver automatic" },
    Setting { part: Part::Power, card: "Low Battery", label: "When the battery is almost empty", hint: "Happens at 3%. Sleep keeps your open work. If the battery gets to 2% while your computer is asleep, it shuts down cleanly.", path: &["namios", "power", "critical-battery"], kind: Kind::Choice(&[("sleep", "Sleep"), ("off", "Shut Down"), ("nothing", "Do Nothing")], "sleep"), words: "critical empty hibernate shutdown" },
    Setting { part: Part::Power, card: "Processor Limit", label: "Slow down the processor", hint: "Fans are quieter and power use is lower, but the computer is slower.", path: &["namios", "power", "quiet", "when"], kind: Kind::Choice(&[("off", "Off"), ("hours", "Scheduled"), ("always", "Always")], "off"), words: "cpu frequency fan noise night silent throttle speed limit low power" },
    Setting { part: Part::Power, card: "Processor Limit", label: "Limit speed to", hint: "Percentage of full processor speed.", path: &["namios", "power", "quiet", "percent"], kind: Kind::Step(LIMITS, "50", "%"), words: "cpu frequency percent speed" },
    Setting { part: Part::Power, card: "Processor Limit", label: "From", hint: "", path: &["namios", "power", "quiet", "from"], kind: Kind::Step(HOURS, "22:00", ""), words: "night evening start time" },
    Setting { part: Part::Power, card: "Processor Limit", label: "Until", hint: "", path: &["namios", "power", "quiet", "until"], kind: Kind::Step(HOURS, "07:00", ""), words: "morning end time" },
    Setting { part: Part::Sound, card: "Volume", label: "Over-amplification", hint: "Raises the maximum output volume to 150%. Sound can distort above 100%.", path: &["namios", "sound", "over-amplification"], kind: Kind::Switch(false), words: "volume above 100 150 louder boost loud quiet speakers amplify" },
    Setting { part: Part::Sound, card: "Sound Effects", label: "Play sound effects", hint: "Plays sounds for screenshots and the Trash. Silent while sound is muted.", path: &["namios", "sound", "play-effects"], kind: Kind::Switch(true), words: "ui interface feedback pop click shutter screenshot trash crumple system sounds" },
    Setting { part: Part::Sound, card: "Sound Effects", label: "Play feedback when volume is changed", hint: "", path: &["namios", "sound", "volume-feedback"], kind: Kind::Switch(true), words: "volume keys pop click feedback beep" },
    Setting { part: Part::Sound, card: "Sound Effects", label: "Play sound for notifications", hint: "Silent while Do Not Disturb is on.", path: &["namios", "sound", "effects"], kind: Kind::Switch(false), words: "alert ding event sounds" },
    Setting { part: Part::Shortcuts, card: "Search (Super+Space)", label: "Show Google suggestions", hint: "What you type is sent to Google as you type, unless it looks like a web address.", path: &["namios", "launcher", "suggestions"], kind: Kind::Switch(false), words: "launcher search web spotlight autocomplete privacy" },
    Setting { part: Part::Shortcuts, card: "Clipboard", label: "Clipboard history", hint: "Press Super+V (Super+Alt+V with Mac keys) or use the menu bar. Stored only on this computer.", path: &["namios", "clipboard", "keep"], kind: Kind::Choice(&[("off", "Off"), ("100", "100 items"), ("500", "500 items"), ("1000", "1000 items")], "500"), words: "clipboard history paste privacy" },
    Setting { part: Part::Shortcuts, card: "Screenshots (Super+Shift+3, 4 and 5)", label: "Show preview in corner", hint: "Click to mark up, drag into an app, or swipe right to dismiss. Screenshots are also copied to the clipboard.", path: &["namios", "screenshots", "preview"], kind: Kind::Switch(true), words: "screenshot thumbnail capture print screen floating" },
    Setting { part: Part::Shortcuts, card: "Screenshots (Super+Shift+3, 4 and 5)", label: "Save screenshots to", hint: "Screen recordings (Super+Shift+R, or Super+Alt+R with Mac keys) are saved to Videos › Screen Recordings.", path: &["namios", "screenshots", "folder"], kind: Kind::Choice(&[("Pictures/Screenshots", "Pictures › Screenshots"), ("Pictures", "Pictures"), ("Desktop", "Desktop"), ("Downloads", "Downloads")], "Pictures/Screenshots"), words: "screenshot folder location save where print screen recording video" },
    Setting { part: Part::Dock, card: "Dock", label: "Show Dock", hint: "Shows your apps along an edge of the screen.", path: &["namios", "dock", "on"], kind: Kind::Switch(false), words: "launcher taskbar pinned" },
    Setting { part: Part::Dock, card: "Dock", label: "Size", hint: "You can also drag the divider in the Dock.", path: &["namios", "dock", "size"], kind: Kind::Choice(SIZES, "small"), words: "icons big small" },
    Setting { part: Part::Dock, card: "Dock", label: "Magnification", hint: "Icons enlarge under the pointer.", path: &["namios", "dock", "magnification"], kind: Kind::Choice(&[("off", "Off"), ("small", "Small"), ("large", "Large")], "off"), words: "zoom grow hover" },
    Setting { part: Part::Dock, card: "Dock", label: "Position on screen", hint: "", path: &["namios", "dock", "position"], kind: Kind::Choice(&[("left", "Left"), ("bottom", "Bottom"), ("right", "Right")], "bottom"), words: "edge side move" },
    Setting { part: Part::Dock, card: "Dock", label: "Automatically hide and show the Dock", hint: "", path: &["namios", "dock", "hide"], kind: Kind::Switch(false), words: "auto hide autohide" },
    Setting { part: Part::Dock, card: "Dock", label: "Show indicators for open apps", hint: "A small line appears under each open app.", path: &["namios", "dock", "open-apps"], kind: Kind::Switch(true), words: "indicator running dot" },
    Setting { part: Part::Dock, card: "Desktop", label: "Show files on the desktop", hint: "Shows the items in your Desktop folder on the desktop.", path: &["namios", "desktop", "files"], kind: Kind::Switch(true), words: "desktop icons files folders items finder show hide" },
    Setting { part: Part::Dock, card: "Windows", label: "Space between windows", hint: "", path: &["namios", "windows", "gaps"], kind: Kind::Choice(&[("none", "None"), ("small", "Small"), ("medium", "Medium"), ("large", "Large")], "medium"), words: "gaps margin layout tile" },
    Setting { part: Part::Dock, card: "Windows", label: "Minimize windows using", hint: "", path: &["namios", "minimize"], kind: Kind::Choice(&[("genie", "Genie"), ("scale", "Scale")], "genie"), words: "effect animation" },
    Setting { part: Part::Dock, card: "Hot Corners", label: "Top left", hint: "Move the pointer into a corner of the screen to start an action.", path: &["namios", "hot-corners", "top-left"], kind: Kind::Choice(CORNER_ACTIONS, "off"), words: HOT_CORNER_WORDS },
    Setting { part: Part::Dock, card: "Hot Corners", label: "Top right", hint: "", path: &["namios", "hot-corners", "top-right"], kind: Kind::Choice(CORNER_ACTIONS, "off"), words: HOT_CORNER_WORDS },
    Setting { part: Part::Dock, card: "Hot Corners", label: "Bottom left", hint: "", path: &["namios", "hot-corners", "bottom-left"], kind: Kind::Choice(CORNER_ACTIONS, "off"), words: HOT_CORNER_WORDS },
    Setting { part: Part::Dock, card: "Hot Corners", label: "Bottom right", hint: "", path: &["namios", "hot-corners", "bottom-right"], kind: Kind::Choice(CORNER_ACTIONS, "off"), words: HOT_CORNER_WORDS },
    Setting { part: Part::DateTime, card: "Clock", label: "Time format", hint: "Used in the menu bar, on the lock screen and in the calendar.", path: &["namios", "bar", "clock"], kind: Kind::Choice(&[("auto", "Automatic"), ("12", "12-hour"), ("24", "24-hour")], "auto"), words: "time am pm hours 24-hour 12-hour clock" },
    Setting { part: Part::DateTime, card: "Clock", label: "Show seconds", hint: "", path: &["namios", "bar", "seconds"], kind: Kind::Switch(false), words: "time clock" },
    Setting { part: Part::DateTime, card: "Clock", label: "Show date", hint: "", path: &["namios", "bar", "date"], kind: Kind::Switch(true), words: "day calendar" },
    Setting { part: Part::MenuBar, card: "In the Menu Bar", label: "Battery percentage", hint: "", path: &["namios", "bar", "battery-percent"], kind: Kind::Switch(true), words: "power charge" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Show Live Updates", hint: "The clock expands to show what's happening, then shrinks back. Click it or scroll down for media, Calendar and a file shelf. Right-click to set a timer.", path: &["namios", "bar", "live", "on"], kind: Kind::Switch(true), words: "island dynamic live updates activity clock pill now playing" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Now Playing", hint: "Shows album art and audio levels. Click for controls, or swipe sideways to skip.", path: &["namios", "bar", "live", "playing"], kind: Kind::Switch(true), words: "music media song player mpris" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Volume and brightness", hint: "Shows the level and output device when you press the volume or brightness keys.", path: &["namios", "bar", "live", "levels"], kind: Kind::Switch(true), words: "sound osd keys level" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Screen recording", hint: "Shows the recording time. Click to stop.", path: &["namios", "bar", "live", "recording"], kind: Kind::Switch(true), words: "record video screenshot capture" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Screenshots", hint: "Briefly confirms each screenshot.", path: &["namios", "bar", "live", "screenshots"], kind: Kind::Switch(true), words: "screenshot capture picture print screen" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Timers", hint: "Type “timer 5 min” in Search (Super+Space) or right-click the clock.", path: &["namios", "bar", "live", "timer"], kind: Kind::Switch(true), words: "countdown timer alarm minutes" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Charging", hint: "", path: &["namios", "bar", "live", "charging"], kind: Kind::Switch(true), words: "battery plug power" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Do Not Disturb", hint: "", path: &["namios", "bar", "live", "focus"], kind: Kind::Switch(true), words: "focus quiet moon dnd" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Bluetooth devices", hint: "Briefly shows a device and its battery level when it connects.", path: &["namios", "bar", "live", "bluetooth"], kind: Kind::Switch(true), words: "bluetooth headphones airpods earbuds battery connected" },
    Setting { part: Part::Bluetooth, card: "AirPods", label: "Automatic ear detection", hint: "Pauses audio when you take an AirPod out. Resumes when you put it back.", path: &["namios", "airpods", "ear-detection"], kind: Kind::Switch(true), words: "airpods ear detection automatic pause play resume earbuds headphones" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Upcoming events", hint: "Shows a Calendar event 5 minutes before it starts, with Join for online meetings.", path: &["namios", "bar", "live", "calendar"], kind: Kind::Switch(true), words: "calendar event meeting upcoming reminder join zoom meet teams" },
    Setting { part: Part::MenuBar, card: "Live Updates", label: "Notification previews", hint: "Shows the app and message before the notification appears in the corner.", path: &["namios", "bar", "live", "notifications"], kind: Kind::Switch(false), words: "notification banner peek toast" },
    Setting { part: Part::Notifications, card: "", label: "Do Not Disturb", hint: "Only urgent notifications appear. Others wait in the notification list.", path: &["namios", "notifications", "quiet"], kind: Kind::Switch(false), words: "quiet silent focus dnd" },
    Setting { part: Part::Notifications, card: "Schedule", label: "Turn on automatically", hint: "Only urgent notifications appear during these hours.", path: &["namios", "notifications", "quiet-hours", "on"], kind: Kind::Switch(false), words: "schedule night sleep focus dnd" },
    Setting { part: Part::Notifications, card: "Schedule", label: "From", hint: "", path: &["namios", "notifications", "quiet-hours", "from"], kind: Kind::Step(HOURS, "22:00", ""), words: "night" },
    Setting { part: Part::Notifications, card: "Schedule", label: "Until", hint: "", path: &["namios", "notifications", "quiet-hours", "until"], kind: Kind::Step(HOURS, "07:00", ""), words: "morning" },
    Setting { part: Part::Notifications, card: "", label: "Show notifications for", hint: "", path: &["namios", "notifications", "seconds"], kind: Kind::Choice(&[("3", "3 s"), ("6", "6 s"), ("10", "10 s"), ("30", "30 s")], "6"), words: "timeout duration popup" },
    Setting { part: Part::Keyboard, card: "Keys", label: "Mac or Linux", hint: "Mac: Super+C copies and Super+Q quits in every app. Linux: Ctrl+C copies. Super controls the desktop.", path: &["namios", "keyboard", "keys"], kind: Kind::Choice(&[("mac", "Mac"), ("linux", "Linux")], "linux"), words: "mac macos command cmd copy paste shortcuts super ctrl control linux windows key apple" },
    Setting { part: Part::Keyboard, card: "Keys", label: "Swap Alt and Super", hint: "For keyboards with Alt next to the space bar. That key becomes Super, and Super becomes Alt.", path: &["namios", "keyboard", "swap-alt-super"], kind: Kind::Switch(false), words: "alt super option command cmd windows key mac keyboard swap exchange" },
    Setting { part: Part::Keyboard, card: "Layouts", label: "Remember layout for each window", hint: "When off, the layout you choose applies to all windows.", path: &["namios", "keyboard", "each-window"], kind: Kind::Switch(false), words: "language per window remember" },
    Setting { part: Part::Keyboard, card: "Typing", label: "Delay until repeat", hint: "", path: &["namios", "keyboard", "delay"], kind: Kind::Choice(&[("short", "Short"), ("medium", "Medium"), ("long", "Long")], "medium"), words: "repeat hold" },
    Setting { part: Part::Keyboard, card: "Typing", label: "Key repeat speed", hint: "", path: &["namios", "keyboard", "rate"], kind: Kind::Choice(SPEEDS, "medium"), words: "repeat rate" },
    Setting { part: Part::Keyboard, card: "Typing", label: "Press and hold for accents", hint: "Hold e for é, è, ê and more, then press a number. Letters don't repeat, except in terminals and code editors. On by default with Mac keys.", path: ACCENTS, kind: Kind::Switch(false), words: "accent diacritic press and hold umlaut cedilla tilde letters repeat é ü ñ ç" },
    Setting { part: Part::Keyboard, card: "Typing", label: "Turn on Num Lock at startup", hint: "", path: &["namios", "keyboard", "numlock"], kind: Kind::Switch(true), words: "numbers keypad" },
    Setting { part: Part::Keyboard, card: "Mouse", label: "Pointer speed", hint: "", path: &["namios", "mouse", "speed"], kind: Kind::Choice(SPEEDS, "medium"), words: "sensitivity tracking cursor" },
    Setting { part: Part::Keyboard, card: "Mouse", label: "Scrolling speed", hint: "", path: &["namios", "mouse", "scroll-speed"], kind: Kind::Choice(SPEEDS, "medium"), words: "wheel fast slow" },
    Setting { part: Part::Keyboard, card: "Mouse", label: "Natural scrolling", hint: "Content moves in the direction of your finger.", path: &["namios", "mouse", "natural-scroll"], kind: Kind::Switch(false), words: "reverse direction wheel" },
    Setting { part: Part::Keyboard, card: "Mouse", label: "Left-handed", hint: "Swaps the left and right buttons.", path: &["namios", "mouse", "left-handed"], kind: Kind::Switch(false), words: "buttons swap" },
    // Shown only when a trackpad exists; the desktop's `touchpad_text` turns them into niri config.
    Setting { part: Part::Keyboard, card: "Trackpad", label: "Tracking speed", hint: "Slow movements are precise; quick ones go further.", path: &["namios", "trackpad", "speed"], kind: Kind::Slider(PACES, "medium", SLOW_FAST), words: "touchpad trackpad pointer cursor speed sensitivity acceleration curve mac" },
    Setting { part: Part::Keyboard, card: "Trackpad", label: "Scrolling speed", hint: "", path: &["namios", "trackpad", "scroll-speed"], kind: Kind::Slider(PACES, "medium", SLOW_FAST), words: "touchpad trackpad two fingers scroll fast slow" },
    Setting { part: Part::Keyboard, card: "Trackpad", label: "Natural scrolling", hint: "Content moves in the direction of your fingers.", path: &["namios", "trackpad", "natural-scroll"], kind: Kind::Switch(true), words: "touchpad trackpad reverse direction scroll" },
    Setting { part: Part::Keyboard, card: "Trackpad", label: "Secondary click", hint: "With two fingers, a click with three fingers is a middle click.", path: &["namios", "trackpad", "click"], kind: Kind::Choice(&[("fingers", "Click or Tap with Two Fingers"), ("corner", "Click in Bottom-Right Corner"), ("left-corner", "Click in Bottom-Left Corner")], "fingers"), words: "touchpad trackpad right click secondary context menu two fingers corner middle click three fingers clickfinger" },
    Setting { part: Part::Keyboard, card: "Trackpad", label: "Tap to click", hint: "Tap with one finger to click, or with two for a secondary click.", path: TAP, kind: Kind::Switch(true), words: TRACKPAD_WORDS },
    Setting { part: Part::Keyboard, card: "Trackpad", label: "Three-finger drag", hint: "Drag windows and select text with three fingers. Swipes set to three fingers use four instead.", path: &["namios", "trackpad", "three-finger-drag"], kind: Kind::Switch(false), words: "touchpad trackpad drag move window select text three fingers" },
    Setting { part: Part::Keyboard, card: "Trackpad", label: "Ignore trackpad while typing", hint: "", path: &["namios", "trackpad", "ignore-typing"], kind: Kind::Switch(true), words: "touchpad trackpad palm disable typing" },
    Setting { part: Part::Keyboard, card: "Trackpad Gestures", label: "Swipe between workspaces", hint: "Swipe left or right with Floating windows, and up or down with Tiling or Scrolling windows.", path: &["namios", "trackpad", "swipe-workspaces"], kind: Kind::Choice(SWIPE_WORKSPACES, "three"), words: "touchpad trackpad gesture swipe fingers workspaces desktops spaces switch" },
    Setting { part: Part::Keyboard, card: "Trackpad Gestures", label: "All Windows", hint: "Shows all your windows. Swipe down to go back.", path: &["namios", "trackpad", "mission-control"], kind: Kind::Choice(SWIPE_UP, "four"), words: "touchpad trackpad gesture swipe up fingers overview mission control all windows expose" },
];

pub const ELSEWHERE: &[(Part, &str, &str)] = &[
    (Part::Agent, "AI agent", "ai agent assistant claude codex gemini copilot design choose"),
    (Part::Agent, "Allowed without asking", "ai agents permissions rules install remove apps settings files"),
    (Part::Agent, "Requests", "ai agents claude ask change computer propose approve"),
    (Part::Agent, "Dangerously skip permissions", "ai agents claude password yolo without asking root"),
    (Part::Agent, "Changes by agents", "ai agents claude history undo what changed"),
    (Part::Appearance, "App icons", "icon theme papirus custom picture svg"),
    (Part::Appearance, "Wallpaper", "background picture desktop image"),
    (Part::Appearance, "Accent", "colour color highlight tint blue green red"),
    (Part::Appearance, "Themes", "colours colors palette nord solarized gruvbox catppuccin"),
    (Part::MenuBar, "Menu bar items", "order place move hide show left center right icons tray processor cpu load memory ram clipboard battery sound network notifications layout clock components"),
    (Part::MenuBar, "Weather location", "city location town"),
    (Part::MenuBar, "Control Center", "control centre edit controls modules order keep awake caffeinate sleep power vpn timer screenshot recording mirror screens accessibility"),
    (Part::Dock, "Desktop widgets", "widgets desktop"),
    (Part::Dock, "Add widgets", "clock calendar weather battery photos note music playing favourites folders cpu memory disk"),
    (Part::Dock, "World clocks", "world clock time zone cities"),
    (Part::DateTime, "Menu bar clock", "menu bar seconds date 24-hour"),
    (Part::Components, "Styles", "design skin look template studio agent build"),
    (Part::Components, "Components", "component parts widgets replace bar dock search"),
    (Part::Components, "Add a component", "extension addon install github store bar widget menu"),
    (Part::Network, "Wi-Fi networks", "wireless internet password connect ethernet vpn"),
    (Part::Network, "DNS", "dns servers dot over tls encrypted resolver nameserver cloudflare google quad9 1.1.1.1 8.8.8.8 9.9.9.9"),
    (Part::Network, "Tailscale", "tailscale vpn tailnet exit node private network devices remote anywhere wireguard"),
    (Part::Bluetooth, "Bluetooth devices", "pair headphones speaker mouse keyboard wireless"),
    (Part::Phone, "Use your phone with this computer", "phone iphone android kde connect notifications clipboard send files ring find my phone battery continuity handoff pair"),
    (Part::Shortcuts, "Keyboard shortcuts", "keys hotkeys keybindings bindings cheat sheet list all mac command"),
    (Part::Shortcuts, "Window keys", "tiling scrolling shortcuts keys arrange move resize width narrower wider stack tabs float floating workspaces mission control columns"),
    (Part::Keyboard, "Mac or Linux keys", "command cmd super ctrl copy paste mac macos swap alt"),
    (Part::Startup, "Apps that open at login", "autostart login items boot"),
    (Part::Sharing, "Screen Sharing", "vnc remote control desktop viewer mac iphone ipad tailscale share screen"),
    (Part::Sharing, "Receiving", "airdrop localsend nearby receive send files phone android iphone transfer share"),
    (Part::Printers, "Printers", "print scanner cups paper"),
    (Part::Power, "Power mode", "performance balanced saver profile battery health cycles"),
    (Part::Sound, "App volume", "mixer level loud quiet playing"),
    (Part::Power, "Processor Limit", "cpu frequency fan noise night silent throttle"),
    (Part::Dock, "Scrolling, Tiling or Floating windows", "scrolling tiling tile floating float mac hyprland layout"),
    (Part::Sound, "Sound output and microphone", "speakers headphones audio volume input"),
    (Part::Displays, "Resolution and scale", "monitor size zoom hidpi mirror extend projector hdmi"),
    (Part::DefaultApps, "Default browser, mail and more", "open with web"),
    (Part::Terminal, "Login shell, variables and aliases", "bash zsh fish env path"),
    (Part::Computer, "Computer name", "hostname"),
    (Part::Computer, "Overview", "overview status glance summary at a glance this computer home version backed up"),
    (Part::DateTime, "Time zone", "clock timezone city where automatic travel"),
    (Part::DateTime, "Set time zone automatically", "automatic timezone travel location"),
    (Part::DateTime, "Set time automatically", "ntp clock sync accurate"),
    (Part::Storage, "Disk space", "storage free full space used gb disk drive"),
    (Part::Storage, "Free up space", "clean up delete old changes history steps gc bundles caches trash"),
    (Part::Storage, "Old versions of apps", "remove old versions automatically clean up now cleanup days never"),
    (Part::Storage, "Virtual machines and containers", "vm podman docker boxes qemu"),
    (Part::Displays, "Rotation", "rotate portrait turn sideways"),
    (Part::Displays, "Arrange screens", "arrangement position left right above drag"),
    (Part::Displays, "Main screen", "primary"),
    (Part::Displays, "Mirror or extend", "mirror extend projector duplicate second screen tv"),
    (Part::Displays, "Refresh rate", "hz hertz 60 120 144"),
    (Part::Displays, "Brightness", "backlight dim brighter darker screen monitor ddc"),
    (Part::Sound, "Balance", "left right speakers stereo"),
    (Part::Sound, "Input level", "microphone loud level meter test"),
    (Part::Sound, "Alert sound", "beep notification sound ding"),
    (Part::Power, "Battery health", "cycles capacity wear"),
    (Part::Power, "Low Battery", "critical saver empty"),
    (Part::Keyboard, "Mouse and trackpad", "pointer touchpad tap click scrolling speed"),
    (Part::Computer, "Language", "locale"),
    (Part::Computer, "Keyboard layout", "qwerty danish"),
    (Part::Keyboard, "Keyboard layouts", "language switch several dvorak azerty qwertz qwerty danish german"),
    (Part::Keyboard, "Trackpad gestures", "three four fingers swipe trackpad touchpad workspace overview scroll row"),
    (Part::Accessibility, "Screen reader", "orca blind speech braille voice"),
    (Part::Accessibility, "Zoom", "magnifier magnify larger"),
    (Part::Accessibility, "Keyboard navigation", "tab keys no mouse focus"),
    (Part::Accounts, "Internet Accounts", "online accounts google gmail microsoft outlook office 365 exchange icloud apple nextcloud owncloud caldav carddav webdav calendar calendars contacts sign in add account"),
    (Part::Privacy, "Firewall", "incoming connections ports block network security allow"),
    (Part::Privacy, "Camera and microphone", "permissions apps flatpak portal allowed webcam"),
    (Part::Privacy, "Location", "where geoclue gps"),
    (Part::Privacy, "Weather", "weather open-meteo sent forecast"),
    (Part::Privacy, "Notifications on the lock screen", "lock screen previews"),
    (Part::Privacy, "Lock when the screen turns off", "lock password security away idle screen off"),
    (Part::Privacy, "Ask for the password after sleep", "lock password security suspend lid sleep wake"),
    (Part::Privacy, "Fingerprints", "fingerprint finger reader fprintd unlock add enroll biometric touch id sudo"),
    (Part::Privacy, "Developer Mode", "developer files user.nami system.nami terminal edit code"),
    (Part::Privacy, "Disk encryption", "luks encrypted password security"),
    (Part::Privacy, "Secure Boot", "uefi signed boot security"),
    (Part::Privacy, "Security updates", "automatic patches fixes"),
];

pub fn named(name: &str) -> Option<Part> {
    Some(match name {
        "agent" | "agents" | "ai" => Part::Agent,
        "appearance" => Part::Appearance,
        "network" => Part::Network,
        "bluetooth" => Part::Bluetooth,
        "dock" => Part::Dock,
        "menubar" => Part::MenuBar,
        "notifications" => Part::Notifications,
        "sound" => Part::Sound,
        "power" => Part::Power,
        "privacy" => Part::Privacy,
        "displays" => Part::Displays,
        "mouse" => Part::Keyboard,
        "keyboard" => Part::Keyboard,
        "shortcuts" => Part::Shortcuts,
        "accessibility" => Part::Accessibility,
        "startup" => Part::Startup,
        "default-apps" => Part::DefaultApps,
        "printers" => Part::Printers,
        "widgets" => Part::Dock,
        "desktop" | "components" | "styles" | "designs" | "plugins" => Part::Components,
        "datetime" | "date-time" | "clock" => Part::DateTime,
        "storage" => Part::Storage,
        "sharing" | "screen-sharing" => Part::Sharing,
        "phone" | "iphone" | "android" | "kde-connect" => Part::Phone,
        // Legacy names for the former Overview page.
        "general" | "overview" | "home" | "status" => Part::Computer,
        "terminal" => Part::Terminal,
        "accounts" | "internet-accounts" | "online-accounts" => Part::Accounts,
        _ => return None,
    })
}

pub fn name_of(part: Part) -> &'static str {
    match part {
        Part::Agent => "agent",
        Part::Appearance => "appearance",
        Part::Network => "network",
        Part::Bluetooth => "bluetooth",
        Part::Phone => "phone",
        Part::Dock => "dock",
        Part::MenuBar => "menubar",
        Part::Notifications => "notifications",
        Part::Sound => "sound",
        Part::Power => "power",
        Part::Privacy => "privacy",
        Part::Displays => "displays",
        Part::Keyboard => "keyboard",
        Part::Shortcuts => "shortcuts",
        Part::Accessibility => "accessibility",
        Part::Startup => "startup",
        Part::DefaultApps => "default-apps",
        Part::Printers => "printers",
        Part::Components => "desktop",
        Part::Terminal => "terminal",
        Part::Computer => "general",
        Part::DateTime => "datetime",
        Part::Storage => "storage",
        Part::Sharing => "sharing",
        Part::Accounts => "accounts",
    }
}

pub fn part_label(part: Part) -> (&'static str, &'static str) {
    PARTS.iter().find(|p| p.0 == part).map_or(("", ""), |p| (p.1, p.2))
}

/// The components that are on, of what a file has under `namios`. (Until 0.52 the list was
/// `plugins`: both are read, and a change writes `components` alone.)
pub fn components_on(namios: &serde_json::Value) -> Vec<String> {
    let mut on: Vec<String> = Vec::new();
    for id in ["components", "plugins"].iter().flat_map(|k| namios[*k].as_array().into_iter().flatten()).filter_map(|v| v.as_str()) {
        if !on.iter().any(|o| o == id) {
            on.push(id.into());
        }
    }
    on
}

/// `op`, an edit at `path`, with the list's old name taken out when it writes the new one.
pub fn renamed(path: &[&str], op: serde_json::Value) -> serde_json::Value {
    match path {
        ["namios", "components"] => serde_json::json!([op, { "unset": { "path": ["namios", "plugins"] } }]),
        _ => op,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The list's name until 0.52.
    #[test]
    fn components_from_before_are_on() {
        use serde_json::json;
        assert_eq!(components_on(&json!({ "components": ["a", "b"], "plugins": ["b", "c"] })), ["a", "b", "c"]);
        assert_eq!(components_on(&json!({ "plugins": ["c"] })), ["c"]);
        let op = json!({ "set": { "path": ["namios", "components"], "value": ["a"] } });
        assert_eq!(renamed(&["namios", "components"], op.clone()), json!([op, { "unset": { "path": ["namios", "plugins"] } }]));
        assert_eq!(renamed(&["namios", "bar"], op.clone()), op);
    }

    #[test]
    fn a_without_that_is_the_default_is_left_out_of_the_file() {
        fn at(p: &str) -> Vec<&str> { p.split('.').collect() }
        assert!(without(&at("namios.appearance.lens"), &json!("off")));
        assert!(!without(&at("namios.appearance.lens"), &json!("strong")));
        assert!(!without(GLASS, &json!("off")));
        assert!(!without(GLASS, &json!("subtle")));
        for p in ["namios.appearance.glass-in-apps", "namios.appearance.reduce-transparency", "namios.appearance.reduce-motion", "namios.dock.hide"] {
            assert!(without(&at(p), &json!(false)), "{p}");
            assert!(!without(&at(p), &json!(true)), "{p}");
        }
        let on_unless_set = SETTINGS.iter().find(|s| matches!(s.kind, Kind::Switch(true))).unwrap();
        assert!(!without(on_unless_set.path, &json!(false)), "{:?}", on_unless_set.path);
        assert!(!without(ACCENTS, &json!(false)));
        assert!(without(&at("namios.appearance.wallpaper-effect"), &json!("none")));
        assert!(without(&at("namios.hot-corners.top-left"), &json!("off")));
        assert!(!without(&at("namios.hot-corners.top-left"), &json!("lock")));
        assert!(!without(&at("namios.appearance.unknown"), &json!("off")));
        assert!(!without(&at("namios.appearance.lens"), &json!(false)));
        assert!(without(TAP, &json!(true)));
        assert!(!without(TAP, &json!(false)));
        assert!(without(WEATHER, &json!(true)));
        assert!(!without(WEATHER, &json!(false)));
        for p in [TAP, WEATHER] {
            assert!(SETTINGS.iter().any(|s| s.path == p && matches!(s.kind, Kind::Switch(true))), "{p:?}");
        }
        assert!(without(&at("namios.trackpad.three-finger-drag"), &json!(false)));
        assert!(!without(&at("namios.trackpad.swipe-workspaces"), &json!("off")));
        assert!(!without(&at("namios.trackpad.speed"), &json!("medium")));
    }

    #[test]
    fn a_trackpads_swipes_as_on_a_mac() {
        let swipes = trackpad_swipes(None, None, false);
        assert_eq!(swipes, Swipes { workspaces: Some(3), overview: Some(4), columns: Some(3), drag: false });
        assert_eq!((swipes.workspaces_in(true), swipes.overview_in(true), swipes.columns_in(true)), (Some(3), vec![3, 4], Some(4)));
        assert_eq!((swipes.workspaces_in(false), swipes.overview_in(false), swipes.columns_in(false)), (Some(3), vec![4], Some(3)));

        let swipes = trackpad_swipes(None, None, true);
        assert_eq!(swipes, Swipes { workspaces: Some(4), overview: Some(4), columns: Some(4), drag: true });
        assert_eq!((swipes.workspaces_in(true), swipes.overview_in(true), swipes.columns_in(true)), (Some(4), vec![4], None));
        assert_eq!((swipes.workspaces_in(false), swipes.overview_in(false), swipes.columns_in(false)), (Some(4), vec![], Some(4)));

        let swipes = trackpad_swipes(Some("four"), Some("off"), false);
        assert_eq!((swipes.overview_in(true), swipes.columns_in(true), swipes.overview_in(false)), (vec![4], Some(3), vec![]));
        let off = trackpad_swipes(Some("off"), Some("off"), false);
        assert_eq!((off.workspaces_in(true), off.overview_in(true), off.columns_in(true)), (None, vec![], Some(3)));
    }

    #[test]
    fn a_trackpads_speeds_keep_the_words_from_before() {
        for word in ["slow", "medium", "fast"] {
            assert!(PACES.contains(&word), "{word}");
        }
        for s in SETTINGS.iter().filter(|s| s.card.starts_with("Trackpad")) {
            match s.kind {
                Kind::Slider(stops, default, _) => assert!(stops.contains(&default), "{}", s.label),
                Kind::Choice(choices, default) => assert!(choices.iter().any(|c| c.0 == default), "{}", s.label),
                _ => {}
            }
        }
    }

    #[test]
    fn each_category_is_opened_by_its_own_name() {
        for (part, ..) in PARTS {
            assert_eq!(named(name_of(part)), Some(part), "{part:?}");
        }
    }
}
