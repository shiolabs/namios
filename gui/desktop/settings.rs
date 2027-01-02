//! The `namios:` section of user.nami, parsed into `Settings` and turned into niri
//! config, dconf keys and helper command lines.

use std::path::PathBuf;
use std::time::SystemTime;

use serde_yaml::Value;

#[derive(Clone, PartialEq)]
pub struct Dock {
    pub on: bool,
    pub size: f32,
    pub magnification: f32,
    pub position: Position,
    pub hide: bool,
    pub open_apps: bool,
    pub pinned: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Position {
    Bottom,
    Left,
    Right,
}

#[derive(Clone, PartialEq)]
pub struct Bar {
    pub clock: String,
    pub seconds: bool,
    pub date: bool,
    pub processor: bool,
    pub memory: bool,
    pub clipboard: bool,
    pub battery_percent: bool,
    /// What's on the left, in the middle and on the right (`bar_items`).
    pub sides: [Vec<String>; 3],
    /// Forced solid under Reduce transparency or high contrast.
    pub clear: bool,
    /// Clear next to a window too.
    pub always_clear: bool,
    pub bottom: bool,
    pub live: Live,
}

impl Bar {
    pub fn names(&self, item: &str) -> bool {
        self.sides.iter().flatten().any(|n| n == item)
    }

    /// The side it's on. A component that isn't named is where the components are.
    pub fn side_of(&self, item: &str) -> usize {
        let on = |item: &str| self.sides.iter().position(|s| s.iter().any(|n| n == item));
        on(item).or_else(|| on(crate::bar_items::COMPONENTS)).unwrap_or(2)
    }
}

#[derive(Clone, PartialEq)]
pub struct Live {
    pub on: bool,
    pub playing: bool,
    pub levels: bool,
    pub recording: bool,
    pub screenshots: bool,
    pub timer: bool,
    pub charging: bool,
    pub focus: bool,
    pub notifications: bool,
    pub bluetooth: bool,
    pub calendar: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub struct AirPods {
    pub pause: bool,
}

/// Durations in minutes, `None` for never.
#[derive(Clone, PartialEq)]
pub struct Power {
    pub screen_off: Option<u64>,
    pub sleep: Option<u64>,
    pub battery_screen_off: Option<u64>,
    pub battery_sleep: Option<u64>,
    pub lock_with_screen: bool,
    pub lock_on_sleep: bool,
    /// "show", "app" or "hide".
    pub lock_notes: String,
    /// "off", "hours" or "always"; times in minutes of the day.
    pub quiet: String,
    pub quiet_percent: u32,
    pub quiet_from: u32,
    pub quiet_until: u32,
}

#[derive(Clone, PartialEq)]
pub struct Widgets {
    pub layout: crate::widget_layout::Layout,
    pub right: bool,
    /// Set by the old per-widget switches; written as a list once the user arranges them.
    pub legacy: bool,
}

#[derive(Clone, PartialEq)]
pub struct Settings {
    pub dock: Dock,
    pub bar: Bar,
    pub look: Option<String>,
    pub quiet: bool,
    /// Unix seconds.
    pub quiet_until: Option<i64>,
    /// "sleep" also turns on night colours; "" is Do Not Disturb.
    pub focus: String,
    /// Minutes of the day.
    pub quiet_hours: Option<(u32, u32)>,
    pub seconds: u64,
    pub notifications_off: Vec<String>,
    /// Light and dark, since the focus ring colours differ.
    pub niri: [String; 2],
    pub default_apps: Vec<(String, String)>,
    pub wallpaper: String,
    pub power: Power,
    /// 0 disables it.
    pub clipboard_items: u64,
    pub night: String,
    pub night_warmth: u32,
    pub dconf: Vec<(&'static str, String)>,
    pub startup: Vec<String>,
    pub play_effects: bool,
    pub volume_feedback: bool,
    /// The output volume goes to 150%.
    pub over_amplification: bool,
    pub sound_effects: bool,
    pub alert: PathBuf,
    /// -1 full left, 1 full right.
    pub balance: f32,
    pub low_battery_saver: bool,
    pub battery_saver: bool,
    pub critical_battery: String,
    pub theme: Option<String>,
    pub design: Option<String>,
    pub accent: Option<String>,
    pub glass: crate::look::Glass,
    pub apps_glass: crate::look::Glass,
    pub lens: crate::look::Lens,
    /// Empty place: derived from the time zone.
    pub weather: bool,
    pub weather_fahrenheit: bool,
    pub weather_place: String,
    pub widgets: Widgets,
    pub components: Vec<String>,
    pub launcher_suggestions: bool,
    /// Separate from the Dock's.
    pub launcher_favourites: Vec<String>,
    pub lid: String,
    pub scale: f32,
    pub still: bool,
    pub reduce_motion: bool,
    pub layouts: Vec<String>,
    pub screenshots: Screenshots,
    /// Top left, top right, bottom left, bottom right.
    pub hot_corners: [&'static str; 4],
    pub screen_reader: bool,
    pub controls: Vec<crate::control_tiles::Tile>,
    pub airpods: AirPods,
    pub phone: crate::phone::Wanted,
    pub desktop_files: bool,
    pub mac_keys: bool,
    pub app_folders: Vec<crate::app_folders::Folder>,
    pub icons: crate::app_icon::Own,
}

#[derive(Clone, PartialEq)]
pub struct Screenshots {
    pub folder: PathBuf,
    pub preview: bool,
}

pub const SHOTS: &str = "Pictures/Screenshots";

/// Only if safe to write into niri's config.
fn shots_folder(nami: &Value) -> Option<&str> {
    nami["screenshots"]["folder"].as_str().map(|f| f.strip_prefix("~/").unwrap_or(f).trim_end_matches('/')).filter(|f| !f.is_empty() && *f != SHOTS && !f.contains(['"', '\\', '\n']) && !f.split('/').any(|p| p == ".."))
}

pub struct Now(pub gpui::Entity<Settings>);
impl gpui::Global for Now {}

pub fn mimes(kind: &str) -> &'static [&'static str] {
    match kind {
        "browser" => &["x-scheme-handler/http", "x-scheme-handler/https", "text/html"],
        "mail" => &["x-scheme-handler/mailto"],
        "files" => &["inode/directory"],
        // Matches namios-files' /etc/xdg/mimeapps.list.
        "text" => &["text/plain", "text/markdown", "text/x-nami", "application/json", "application/yaml"],
        "images" => &["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp", "image/tiff", "image/svg+xml", "image/heic", "image/avif"],
        "video" => &["video/mp4", "video/webm", "video/x-matroska", "video/quicktime", "video/x-msvideo", "video/mpeg", "video/ogg"],
        "music" => &["audio/mpeg", "audio/flac", "audio/ogg", "audio/x-vorbis+ogg", "audio/opus", "audio/wav", "audio/x-wav", "audio/mp4", "audio/x-m4a", "audio/aac"],
        "pdf" => &["application/pdf"],
        _ => &[],
    }
}

/// `amount` 1 is all `a`.
fn blend(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((x * amount + y * (1. - amount)).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Animations off: nothing moves, but windows still fade quickly instead of blinking.
const STILL_NIRI: &str = r#"animations {
    workspace-switch { off; }
    horizontal-view-movement { off; }
    window-movement { off; }
    window-resize { off; }
    overview-open-close { off; }
    recent-windows-close { off; }
    config-notification-open-close { off; }
    exit-confirmation-open-close { off; }
    screenshot-ui-open { off; }
    window-minimize { off; }
    screen-transition { off; }
    screen-reveal { off; }
    window-open {
        duration-ms 130
        curve "ease-out-expo"
        custom-shader r"
            vec4 open_color(vec3 coords_geo, vec3 size_geo) {
                if (coords_geo.x < 0.0 || coords_geo.x > 1.0 || coords_geo.y < 0.0 || coords_geo.y > 1.0) return vec4(0.0);
                return texture2D(niri_tex, (niri_geo_to_tex * coords_geo).st) * niri_clamped_progress;
            }
        "
    }
    window-close {
        duration-ms 110
        curve "ease-out-quad"
        custom-shader r"
            vec4 close_color(vec3 coords_geo, vec3 size_geo) {
                if (coords_geo.x < 0.0 || coords_geo.x > 1.0 || coords_geo.y < 0.0 || coords_geo.y > 1.0) return vec4(0.0);
                return texture2D(niri_tex, (niri_geo_to_tex * coords_geo).st) * (1.0 - niri_clamped_progress);
            }
        "
    }
}
"#;

/// Reduce motion: short ease-out fades; nothing slides, zooms or springs.
fn fading_niri() -> String {
    STILL_NIRI
        .replace("duration-ms 130\n        curve \"ease-out-expo\"", "duration-ms 180\n        curve \"ease-out-cubic\"")
        .replace("duration-ms 110\n        curve \"ease-out-quad\"", "duration-ms 150\n        curve \"ease-out-cubic\"")
        .replace("screen-reveal { off; }", "screen-reveal {\n        duration-ms 200\n        curve \"ease-out-cubic\"\n    }")
}

fn reduces_motion(nami: &Value) -> bool {
    nami["appearance"]["reduce-motion"].as_bool() == Some(true)
}

/// Pointer gain in px/mm at finger speed `v` mm/s. Curve data from
/// github.com/NayamAmarshe/maccurves (numbers only, no AGPL code used).
fn pointer_gain(v: f64) -> f64 {
    3.7 + 18.3 * v * v / (v * v + 141. * 141.)
}

/// Scroll gain in px/mm: libinput's ~10.5, which apps are tuned for, scaled 0.7x–1.5x by speed.
fn scroll_gain(v: f64) -> f64 {
    10.5 * (0.7 + 0.8 * v * v / (v * v + 160. * 160.))
}

fn pace(word: Option<&str>, by: [f64; 7]) -> f64 {
    crate::settings_index::PACES.iter().position(|p| Some(*p) == word).map_or(by[3], |i| by[i])
}

/// For the patched niri (namios/desktop/niri/26): step in mm/s, then gains from 0 to 620 mm/s.
fn curve(gain: impl Fn(f64) -> f64, times: f64) -> String {
    const STEP: f64 = 20.;
    let points: Vec<String> = (0..32).map(|i| format!("{:.2}", gain(i as f64 * STEP) * times)).collect();
    format!("{STEP:.1} {}", points.join(" "))
}

fn touchpad_lines(pad: &Value) -> Vec<String> {
    let flag = |name: &str, v: &Value, default: bool| v.as_bool().unwrap_or(default).then(|| name.to_string());
    let tracking = pace(pad["speed"].as_str(), [0.55, 0.7, 0.85, 1., 1.2, 1.45, 1.75]);
    let scrolling = pace(pad["scroll-speed"].as_str(), [0.5, 0.65, 0.8, 1., 1.25, 1.6, 2.]);
    // "corner" uses button areas; "left-corner" also swaps.
    let click: &[&str] = match pad["click"].as_str() {
        Some("corner") => &["click-method \"button-areas\""],
        Some("left-corner") => &["click-method \"button-areas\"", "left-handed"],
        Some("auto") => &[],
        _ => &["click-method \"clickfinger\""],
    };
    [Some(format!("pointer-curve {}", curve(pointer_gain, tracking))), Some(format!("scroll-curve {}", curve(scroll_gain, scrolling)))]
        .into_iter()
        .chain(click.iter().map(|c| Some(c.to_string())))
        .chain([flag("tap", &pad["tap"], true), flag("natural-scroll", &pad["natural-scroll"], true), flag("dwt", &pad["ignore-typing"], true), flag("three-finger-drag", &pad["three-finger-drag"], false)])
        .flatten()
        .collect()
}

/// Patched niri; niri decides per layout what each swipe does.
fn trackpad_swipes_text(pad: &Value) -> String {
    let swipes = crate::settings_index::trackpad_swipes(pad["swipe-workspaces"].as_str(), pad["mission-control"].as_str(), pad["three-finger-drag"].as_bool() == Some(true));
    let mut lines = String::new();
    if let Some(n) = swipes.workspaces {
        lines += &format!("        workspaces fingers={n}\n");
    }
    if let Some(n) = swipes.overview {
        lines += &format!("        overview fingers={n}\n");
    }
    if let Some(n) = swipes.columns {
        lines += &format!("        columns fingers={n}\n");
    }
    format!("    touchpad-swipes {{\n{lines}    }}\n")
}

/// Of a window: `geometry-corner-radius` in namios-niri's niri.kdl.
const WINDOW_ROUND: f32 = 12.;

/// Windows' shadows as a design has them; nothing for namiOS's own soft one, which is niri's.
fn windows_shadow(shadow: crate::look::Shadow, text: u32, muted: u32, dark: bool) -> String {
    use crate::look::Shadow;
    match shadow {
        Shadow::Soft => String::new(),
        Shadow::None => "    shadow {\n        off\n    }\n".into(),
        Shadow::Deep => "    shadow {\n        softness 45\n        spread 7\n        offset x=0 y=9\n        color \"#000000a0\"\n    }\n".into(),
        // (As `look::hard_shadow`, a step larger: a window is.)
        Shadow::Hard => {
            let ink = if dark { format!("{muted:06x}90") } else { format!("{text:06x}") };
            format!("    shadow {{\n        softness 0\n        spread 0\n        offset x=5 y=5\n        color \"#{ink}\"\n    }}\n")
        }
    }
}

fn niri_text(nami: &Value, dark: bool) -> String {
    let speed = |v: &Value| match v.as_str() {
        Some("slow") => Some(-0.4),
        Some("medium") => Some(0.),
        Some("fast") => Some(0.4),
        _ => None,
    };
    let mut input = String::new();
    let mut device = |name: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            input += &format!("    {name} {{\n{}    }}\n", lines.iter().map(|l| format!("        {l}\n")).collect::<String>());
        }
    };
    let flag = |name: &str, v: &Value, default: bool| v.as_bool().unwrap_or(default).then(|| name.to_string());
    let scrolling = |v: &Value| match v.as_str() {
        Some("slow") => Some("scroll-factor 0.5".to_string()),
        Some("fast") => Some("scroll-factor 2.0".to_string()),
        _ => None,
    };
    let mouse = &nami["mouse"];
    device("mouse", [speed(&mouse["speed"]).map(|s| format!("accel-speed {s}")), scrolling(&mouse["scroll-speed"]), flag("natural-scroll", &mouse["natural-scroll"], false), flag("left-handed", &mouse["left-handed"], false)].into_iter().flatten().collect());
    device("touchpad", touchpad_lines(&nami["trackpad"]));
    let keys = &nami["keyboard"];
    let delay = match keys["delay"].as_str() {
        Some("short") => Some(300),
        Some("medium") => Some(600),
        Some("long") => Some(900),
        _ => None,
    };
    let rate = match keys["rate"].as_str() {
        Some("slow") => Some(15),
        Some("medium") => Some(25),
        Some("fast") => Some(40),
        _ => None,
    };
    device("keyboard", [xkb(keys), delay.map(|d| format!("repeat-delay {d}")), rate.map(|r| format!("repeat-rate {r}")), flag("numlock", &keys["numlock"], true), keys["each-window"].as_bool().unwrap_or(false).then(|| "track-layout \"window\"".to_string())].into_iter().flatten().collect());
    let mut text = String::new();
    // Included after the Tiling/Floating configs so their bindings pass through to apps too.
    let mac = mac_keys(nami);
    if mac {
        text += "include \"/etc/namios/keys-mac.kdl\"\n";
    }
    if let Some(folder) = shots_folder(nami) {
        let at = if folder.starts_with('/') { folder.to_string() } else { format!("~/{folder}") };
        text += &format!("screenshot-path \"{at}/Screenshot from %Y-%m-%d %H-%M-%S.png\"\n");
    }
    if !input.is_empty() {
        text += &format!("input {{\n{input}}}\n");
    }
    // Patched niri: namios/desktop/niri/17.
    // (What opens our shell's panels: not with another's.)
    let ours = crate::roles::others_shell().is_none();
    if ours && keys["accents"].as_bool().unwrap_or(mac) {
        text += &crate::accents::niri_text();
    }
    let high_contrast = nami["appearance"]["theme"].as_str() == Some(crate::themes::HIGH_CONTRAST);
    let still = nami["appearance"]["animations"].as_bool() == Some(false);
    let fading = !still && reduces_motion(nami);
    if !still && !fading {
        // Patched niri: namios/desktop/niri/19.
        let minimize = nami["minimize"].as_str().map_or(String::new(), |effect| format!("    minimize-effect \"{effect}\"\n"));
        let [x1, y1, x2, y2] = crate::motion::EASE_OUT;
        text += &format!("animations {{\n{minimize}    screen-transition {{\n        duration-ms {}\n        curve \"cubic-bezier\" {x1:?} {y1:?} {x2:?} {y2:?}\n    }}\n}}\n", crate::motion::CROSS_FADE);
    }
    if still {
        text += STILL_NIRI;
    } else if fading {
        text += &fading_niri();
    }
    if let Some(size) = cursor_size(nami) {
        text += &format!("cursor {{\n    xcursor-theme \"WhiteSur-cursors\"\n    xcursor-size {size}\n}}\n");
    }
    let gaps = match nami["windows"]["gaps"].as_str() {
        Some("none") => Some(0),
        Some("small") => Some(6),
        Some("large") => Some(20),
        _ => None,
    };
    let mut layout = gaps.map(|g| format!("    gaps {g}\n")).unwrap_or_default();
    let (theme, accent, design) = (nami["appearance"]["theme"].as_str(), nami["appearance"]["accent"].as_str(), crate::designs::named(&nami["appearance"]));
    let picked = crate::themes::chosen(theme, accent, design).map(|(light, night)| if dark { night } else { light });
    // The ring uses the theme's colours, never the accent.
    let colours = crate::themes::chosen(theme, Some("slate"), design).map(|(light, night)| if dark { night } else { light });
    let colours = colours.or_else(|| crate::themes::all().first().map(|t| if dark { t.dark } else { t.light })).unwrap_or_default();
    // namiOS's own ring is slate; only its buttons are black.
    let slate = crate::themes::ACCENTS.iter().find(|a| a.0 == "slate" && theme.is_none_or(|t| t == "nami")).map(|a| if dark { a.3 } else { a.2 });
    let ring = slate.unwrap_or(colours[6]);
    let clear = high_contrast || nami["appearance"]["clear-focus"].as_bool() == Some(true);
    if clear {
        let colour = picked.filter(|_| theme.is_some() || accent.is_some()).map_or(0xffb000, |c| c[6]);
        layout += &format!("    focus-ring {{\n        on\n        width 4\n        active-color \"#{colour:06x}\"\n    }}\n");
    } else if lens_of(nami).on() {
        let (active, inactive) = if dark { ("ffffff2e", "ffffff14") } else { ("ffffff8c", "ffffff50") };
        layout += &format!("    focus-ring {{\n        width 1\n        active-color \"#{active}\"\n        inactive-color \"#{inactive}\"\n    }}\n");
    } else {
        let (active, inactive) = (blend(ring, colours[1], 0.55), colours[3]);
        layout += &format!("    focus-ring {{\n        active-color \"#{active:06x}\"\n        inactive-color \"#{inactive:06x}\"\n    }}\n");
    }
    if let Some(colours) = picked {
        layout += &format!("    insert-hint {{\n        color \"#{:06x}66\"\n    }}\n", colours[6]);
    }
    let look = crate::designs::of(design);
    layout += &windows_shadow(look.shadow, colours[4], colours[5], dark);
    // (namiOS's own 12 is in niri.kdl.)
    if look.corners != 1. {
        text += &format!("window-rule {{\n    geometry-corner-radius {:.0}\n}}\n", (WINDOW_ROUND * look.corners).min(24.));
    }
    if !layout.is_empty() {
        text += &format!("layout {{\n{layout}}}\n");
    }
    // With Mac keys the old key is unbound so it reaches apps.
    let freed = if mac { "unbind;" } else { "spawn \"true\";" };
    let mut binds: Vec<(String, String)> = Vec::new();
    for shortcut in crate::shortcuts::ALL.iter().filter(|s| ours || s.with_any_shell()) {
        let usual = shortcut.usual(mac);
        if let Some(key) = nami["shortcuts"][shortcut.key].as_str().filter(|k| *k != usual) {
            binds.push((usual.to_string(), freed.to_string()));
            binds.push((key.to_string(), shortcut.action.to_string()));
        }
    }
    let mut unique: Vec<(String, String)> = Vec::new();
    for (key, action) in binds {
        match unique.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&key)) {
            Some(there) if action != freed => there.1 = action,
            Some(_) => {}
            None => unique.push((key, action)),
        }
    }
    if !unique.is_empty() {
        text += &format!("binds {{\n{}}}\n", unique.iter().map(|(k, a)| format!("    {k} {{ {a} }}\n")).collect::<String>());
    }
    let glass = glass_of(nami);
    let lens = lens_of(nami);
    let apps_glass = apps_glass_of(nami);
    if glass.on() {
        let (passes, offset, saturation) = glass.blur();
        text += &format!("blur {{\n    passes {passes}\n    offset {offset:.1}\n    saturation {saturation:.1}\n}}\n");
        // Apps are only frosted, never refracted.
        if apps_glass.on() {
            let xray = if apps_glass.xray() { "" } else { "        xray false\n" };
            text += &format!("window-rule {{\n    draw-border-with-background false\n    background-effect {{\n        blur true\n{xray}    }}\n}}\n");
        }
    } else if lens.on() {
        let (passes, offset, saturation) = lens.blur();
        text += &format!("blur {{\n    passes {passes}\n    offset {offset:.1}\n    saturation {saturation:.1}\n}}\n");
    }
    if glass.on() || lens.on() {
        // Refraction: patched niri, namios/desktop/niri/23.
        let blur = "blur true";
        let bend = if lens.on() { format!("glass {:.2}\n", lens.strength()) } else { String::new() };
        let effect = |indent: &str| format!("{indent}{blur}\n{}", bend.lines().map(|l| format!("{indent}{l}\n")).collect::<String>());
        let inner = effect("        ");
        // xray blurs the wallpaper once and caches it, so it's nearly free.
        let xray = if glass.xray() { "" } else { "        xray false\n" };
        if !bar_clear(nami) {
            text += &format!("layer-rule {{\n    match namespace=\"^nami-desktop:bar$\"\n    background-effect {{\n{inner}{xray}    }}\n}}\n");
        }
        text += &format!("layer-rule {{\n    match namespace=\"^nami-desktop:({STAYING})$\"\n    background-effect {{\n{inner}        blur-input-region true\n{xray}    }}\n}}\n");
        text += &format!("layer-rule {{\n    match namespace=\"^nami-desktop:({OVER})$\"\n    background-effect {{\n{inner}        blur-input-region true\n        xray false\n    }}\n}}\n");
        // Patched niri: namios/desktop/niri/24.
        let round = crate::widget_faces::RADIUS * crate::designs::of(crate::designs::named(&nami["appearance"])).corners * crate::look::scale_of(nami["appearance"]["text-size"].as_str());
        text += &format!("layer-rule {{\n    match namespace=\"^nami-desktop:widgets$\"\n    geometry-corner-radius {round:.1}\n}}\n");
        // Our menus are blurred within their input region (menu.rs). Other apps draw menu shadows
        // inside the surface, so only their tooltips are blurred (patched niri: namios/desktop/niri/18).
        let popups = format!("    popups {{\n        background-effect {{\n{}            blur-input-region true\n        }}\n    }}\n", effect("            "));
        text += &format!("layer-rule {{\n    match namespace=\"^nami-desktop:\"\n{popups}}}\nwindow-rule {{\n    match app-id=\"^nami-\"\n{popups}}}\n");
        if apps_glass.on() {
            text += &format!("window-rule {{\n    exclude app-id=\"^nami-\"\n    popups {{\n        tooltips-only true\n        geometry-corner-radius {GTK_TOOLTIP_ROUND}\n        background-effect {{\n            blur true\n        }}\n    }}\n}}\n");
        }
    }
    // niri accepts only one gestures block per file.
    text += &format!("gestures {{\n    hot-corners {{ off; }}\n{}}}\n", trackpad_swipes_text(&nami["trackpad"]));
    for (name, screen) in nami["displays"].as_mapping().into_iter().flatten() {
        let Some(name) = name.as_str() else { continue };
        let mut lines = String::new();
        if let Some(scale) = screen["scale"].as_f64() {
            lines += &format!("    scale {scale}\n");
        }
        if let Some(mode) = screen["mode"].as_str() {
            lines += &format!("    mode \"{mode}\"\n");
        }
        if let (Some(x), Some(y)) = (screen["position"]["x"].as_i64(), screen["position"]["y"].as_i64()) {
            lines += &format!("    position x={x} y={y}\n");
        }
        if let Some(turn) = screen["transform"].as_str().filter(|t| TRANSFORMS.contains(t)) {
            lines += &format!("    transform \"{turn}\"\n");
        }
        if screen["off"].as_bool() == Some(true) {
            lines += "    off\n";
        }
        if screen["primary"].as_bool() == Some(true) {
            lines += "    focus-at-startup\n";
        }
        if !lines.is_empty() {
            text += &format!("output \"{name}\" {{\n{lines}}}\n");
        }
    }
    text
}

/// adw-gtk3's and libadwaita's `tooltip { border-radius }`.
const GTK_TOOLTIP_ROUND: u32 = 9;

const STAYING: &str = "dock|widgets|widgets-edit";
const OVER: &str = "launcher|all-apps|clipboard|calendar|power|screens|controls|notifications|notification-list|desktop-menu|app-menu|about|capture|switcher|keys|emoji|level|meters|share|connect|component";

pub fn glass_of(nami: &Value) -> crate::look::Glass {
    let look = &nami["appearance"];
    let reduce = crate::designs::solid(crate::designs::named(look), look["reduce-transparency"].as_bool());
    crate::look::Glass::read(look["glass"].as_str(), look["blur"].as_str(), reduce, look["theme"].as_str() == Some(crate::themes::HIGH_CONTRAST))
}

pub fn apps_glass_of(nami: &Value) -> crate::look::Glass {
    crate::look::Glass::in_apps(glass_of(nami), nami["appearance"]["glass-in-apps"].as_bool())
}

pub fn bar_clear(nami: &Value) -> bool {
    let look = &nami["appearance"];
    let solid = look["reduce-transparency"].as_bool() == Some(true) || look["theme"].as_str() == Some(crate::themes::HIGH_CONTRAST);
    !solid && nami["bar"]["style"].as_str() != Some("solid")
}

pub fn lens_of(nami: &Value) -> crate::look::Lens {
    let look = &nami["appearance"];
    // (The Clear design is this glass, medium unless a step is picked.)
    let clear = crate::designs::of(crate::designs::named(look)).surface == crate::designs::Surface::Clear;
    crate::look::Lens::read(look["lens"].as_str().filter(|w| !clear || *w != "off").or(clear.then_some("medium")), crate::designs::solid(crate::designs::named(look), look["reduce-transparency"].as_bool()), look["theme"].as_str() == Some(crate::themes::HIGH_CONTRAST))
}

impl Settings {
    pub fn material(&self) -> crate::look::Glass {
        self.lens.material(self.glass)
    }
}

pub const TRANSFORMS: &[&str] = &["normal", "90", "180", "270", "flipped", "flipped-90", "flipped-180", "flipped-270"];

/// namios-pointer renders these sizes and their doubles; WhiteSur ships only 24, 30, 36 and 48.
fn cursor_size(nami: &Value) -> Option<u32> {
    match nami["appearance"]["cursor"].as_str() {
        Some("small" | "medium") => Some(24),
        Some("large") => Some(32),
        Some("larger") => Some(48),
        Some("largest") => Some(64),
        _ => None,
    }
}

/// With no layout picked, niri uses the system layout, swap included (patched niri: niri/11).
fn xkb(keys: &Value) -> Option<String> {
    let safe = |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let picked: Vec<(&str, &str)> = keys["layouts"].as_sequence().into_iter().flatten().filter_map(Value::as_str).filter_map(|l| {
        let (layout, variant) = l.split_once('(').map_or((l, ""), |(a, b)| (a, b.trim_end_matches(')')));
        (safe(layout) && (variant.is_empty() || safe(variant))).then_some((layout, variant))
    }).collect();
    let swap = keys["swap-alt-super"].as_bool() == Some(true);
    if picked.is_empty() && !swap {
        return None;
    }
    let mut lines = String::new();
    if !picked.is_empty() {
        let (layouts, variants): (Vec<&str>, Vec<&str>) = picked.into_iter().unzip();
        lines += &format!("            layout \"{}\"\n            variant \"{}\"\n", layouts.join(","), variants.join(","));
    }
    if swap {
        lines += "            options \"altwin:swap_alt_win\"\n";
    }
    Some(format!("xkb {{\n{lines}        }}"))
}

pub fn mac_keys(nami: &Value) -> bool {
    nami["keyboard"]["keys"].as_str() == Some("mac")
}

fn minutes(v: &Value, default: Option<u64>) -> Option<u64> {
    match (v.as_str(), v.as_u64()) {
        (Some("never"), _) => None,
        (Some(word), _) => word.parse().ok().or(default),
        (_, Some(n)) => Some(n),
        _ => default,
    }
}

fn clock_minutes(v: &Value, default: u32) -> u32 {
    v.as_str().and_then(|t| t.split_once(':')).and_then(|(h, m)| Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?)).unwrap_or(default)
}

fn dconf_of(nami: &Value) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let text = match nami["appearance"]["text-size"].as_str() {
        Some("small") => Some("0.9"),
        Some("medium") => Some("1.0"),
        Some("large") => Some("1.15"),
        Some("larger") => Some("1.3"),
        _ => None,
    };
    if let Some(text) = text {
        out.push(("/org/gnome/desktop/interface/text-scaling-factor", text.to_string()));
    }
    if let Some(animations) = nami["appearance"]["animations"].as_bool() {
        out.push(("/org/gnome/desktop/interface/enable-animations", animations.to_string()));
    }
    if let Some(size) = cursor_size(nami) {
        out.push(("/org/gnome/desktop/interface/cursor-size", size.to_string()));
    }
    out.push(("/org/gnome/desktop/a11y/interface/high-contrast", (nami["appearance"]["theme"].as_str() == Some(crate::themes::HIGH_CONTRAST)).to_string()));
    // Read by apps (GTK, Firefox) to detect a screen reader.
    if let Some(on) = nami["accessibility"]["screen-reader"].as_bool() {
        out.push(("/org/gnome/desktop/a11y/applications/screen-reader-enabled", on.to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_s_items_from_the_file() {
        let bar = |text: &str| super::from_file(&crate::nami::yaml(text).unwrap()).bar;
        let own = bar("namios: {}");
        assert!(own.clipboard && !own.processor && own.live.on);
        assert_eq!((own.side_of("app"), own.side_of("sound"), own.side_of("departures")), (0, 2, 2));
        assert!(bar("namios: { bar: { processor: true, clipboard: false } }").names("processor"));
        let listed = bar("namios: { bar: { left: [menu, departures], right: [sound, memory], processor: true } }");
        assert!(listed.memory && !listed.processor && !listed.clipboard);
        assert_eq!((listed.side_of("departures"), listed.side_of("memory")), (0, 2));
        assert!(listed.names("clock") && !listed.names("app") && !listed.names("components"));
        // Without the clock there's no island.
        assert!(!bar("namios: { bar: { center: [] } }").live.on);
    }

    #[test]
    fn a_without_that_is_the_default_is_taken_out_not_written() {
        use serde_json::json;
        assert_eq!(set_op(&["namios", "appearance", "lens"], json!("off")), json!({"unset": {"path": ["namios", "appearance", "lens"]}}));
        assert_eq!(set_op(&["namios", "notifications", "quiet"], json!(false)), json!({"unset": {"path": ["namios", "notifications", "quiet"]}}));
        assert_eq!(set_op(&["namios", "notifications", "quiet"], json!(true)), json!({"set": {"path": ["namios", "notifications", "quiet"], "value": true}}));
        assert_eq!(set_op(&["namios", "appearance", "glass"], json!("off")), json!({"set": {"path": ["namios", "appearance", "glass"], "value": "off"}}));
        assert_eq!(set_op(&["namios", "appearance", "look"], json!("dark")), json!({"set": {"path": ["namios", "appearance", "look"], "value": "dark"}}));
        for path in [&["namios", "trackpad", "tap"][..], &["namios", "weather", "on"]] {
            assert_eq!(set_op(path, json!(true)), json!({"unset": {"path": path}}), "{path:?}");
            assert_eq!(set_op(path, json!(false)), json!({"set": {"path": path, "value": false}}), "{path:?}");
        }
    }

    #[test]
    fn weather_is_on_unless_turned_off() {
        assert!(of_text("").unwrap().weather);
        assert!(of_text("namios: { weather: { units: f } }").unwrap().weather);
        assert!(!of_text("namios: { weather: { on: false } }").unwrap().weather);
        assert!(of_text("namios: { weather: { on: true } }").unwrap().weather);
    }

    fn kdl(yaml: &str) -> String {
        niri_text(&serde_yaml::from_str(yaml).unwrap(), true)
    }

    #[test]
    fn windows_have_the_designs_corners_and_shadow() {
        let own = kdl("{}");
        assert!(!own.contains("softness") && !own.contains("window-rule {\n    geometry-corner-radius"), "{own}");
        let square = kdl("appearance: { style: terminal }");
        assert!(square.contains("window-rule {\n    geometry-corner-radius 0\n}"), "{square}");
        assert!(kdl("appearance: { style: material }").contains("shadow {\n        off"));
        for d in crate::designs::all() {
            let text = kdl(&format!("appearance: {{ style: {} }}", d.id));
            assert_eq!(text.contains("offset x=5 y=5"), d.shadow == crate::look::Shadow::Hard, "{}", d.id);
        }
    }

    #[test]
    fn the_ring_follows_light_and_dark_and_where_windows_land_the_accent() {
        let nami: Value = serde_yaml::from_str("{}").unwrap();
        let (light, dark) = (niri_text(&nami, false), niri_text(&nami, true));
        assert!(!dark.contains("d4d4d8") && light != dark, "{dark}");
        assert!(dark.contains("active-color \"#797e87\""), "{dark}");
        let purple: Value = serde_yaml::from_str("appearance: { accent: purple }").unwrap();
        assert!(niri_text(&purple, true).contains("active-color \"#797e87\""));
        assert!(!dark.contains("insert-hint") && !light.contains("insert-hint"), "{light}");
        let blue: Value = serde_yaml::from_str("appearance: { accent: blue }").unwrap();
        assert!(niri_text(&blue, true).contains("color \"#7aa7f066\"") && niri_text(&blue, false).contains("color \"#2f6fde66\""));
        assert!(niri_text(&purple, false).contains("color \"#7a4fc966\""));
    }

    #[test]
    fn animations_off_still_fades_windows() {
        let text = kdl("{ appearance: { animations: false }, minimize: genie }");
        assert!(!text.contains("    off\n") && !text.contains("minimize-effect"), "{text}");
        assert!(text.contains("window-movement { off; }") && text.contains("overview-open-close { off; }") && text.contains("window-minimize { off; }"), "{text}");
        assert!(text.contains("open_color") && text.contains("close_color") && !text.contains("mix("), "{text}");
        assert!(!kdl("appearance: { animations: true }").contains("window-movement"));
    }

    #[test]
    fn reduce_motion_fades_windows_and_moves_nothing() {
        let text = kdl("{ appearance: { reduce-motion: true }, minimize: genie }");
        assert!(text.contains("workspace-switch { off; }") && text.contains("overview-open-close { off; }") && text.contains("window-minimize { off; }"), "{text}");
        assert!(!text.contains("minimize-effect") && !text.contains("mix("), "{text}");
        assert!(text.contains("duration-ms 180") && text.contains("duration-ms 150") && text.contains("open_color"), "{text}");
        let both = kdl("appearance: { reduce-motion: true, animations: false }");
        assert!(both.contains("duration-ms 130") && !both.contains("duration-ms 180") && both.matches("workspace-switch").count() == 1, "{both}");
        assert!(text.contains("screen-reveal {\n        duration-ms 200\n"), "{text}");
        assert!(both.contains("screen-reveal { off; }") && both.matches("screen-reveal").count() == 1, "{both}");
        assert!(!kdl("{}").contains("screen-reveal"));
    }

    #[test]
    fn light_and_dark_cross_fade_as_the_desktop_moves() {
        let text = kdl("minimize: genie");
        assert!(text.contains("animations {\n    minimize-effect \"genie\"\n    screen-transition {\n        duration-ms 250\n        curve \"cubic-bezier\" 0.23 1.0 0.32 1.0\n    }\n}\n"), "{text}");
        assert!(kdl("{}").contains("screen-transition {\n        duration-ms 250\n"));
        for still in ["appearance: { reduce-motion: true }", "appearance: { animations: false }", "appearance: { reduce-motion: true, animations: false }"] {
            let text = kdl(still);
            assert!(text.contains("screen-transition { off; }") && text.matches("screen-transition").count() == 1, "{still}: {text}");
        }
    }

    #[test]
    fn layouts_go_to_niri_in_step() {
        let text = kdl("keyboard: { layouts: [us, dk(nodeadkeys)], each-window: true }");
        assert!(text.contains("layout \"us,dk\"") && text.contains("variant \",nodeadkeys\"") && text.contains("track-layout \"window\""), "{text}");
        assert!(!kdl("keyboard: { layouts: [] }").contains("xkb"));
        assert!(!kdl("keyboard: { layouts: ['us\"; quit'] }").contains("xkb"));
    }

    #[test]
    fn a_macs_keys() {
        let text = kdl("keyboard: { keys: mac, swap-alt-super: true }");
        assert!(text.starts_with("include \"/etc/namios/keys-mac.kdl\"\n"), "{text}");
        assert!(text.contains("options \"altwin:swap_alt_win\"") && !text.contains("layout \""), "{text}");
        assert!(kdl("keyboard: { layouts: [dk], swap-alt-super: true }").contains("layout \"dk\"\n            variant \"\"\n            options \"altwin:swap_alt_win\"\n"));
        assert!(!kdl("keyboard: { keys: linux }").contains("keys-mac"));
        assert!(!kdl("{}").contains("keys-mac") && !kdl("{}").contains("xkb"));
        let moved = kdl("keyboard: { keys: mac }\nshortcuts: { clipboard: Mod+Shift+V }");
        assert!(moved.contains("Mod+Alt+V { unbind; }") && moved.contains("Mod+Shift+V { spawn"), "{moved}");
        let linux = kdl("shortcuts: { clipboard: Mod+Shift+V }");
        assert!(linux.contains("Mod+V { spawn \"true\"; }") && !linux.contains("unbind"), "{linux}");
    }

    #[test]
    fn a_letter_held_for_its_accents() {
        assert!(kdl("keyboard: { keys: mac }").contains("hold-for-accents {"));
        assert!(!kdl("keyboard: { keys: linux }").contains("hold-for-accents"));
        assert!(!kdl("{}").contains("hold-for-accents"));
        assert!(!kdl("keyboard: { keys: mac, accents: false }").contains("hold-for-accents"));
        assert!(kdl("keyboard: { keys: linux, accents: true }").contains("letter \"e\" \"è\""));
    }

    #[test]
    fn scrolling_and_clicking_go_to_niri() {
        let text = kdl("mouse: { scroll-speed: fast }\ntrackpad: { scroll-speed: slow, click: fingers }");
        assert!(text.contains("scroll-factor 2.0") && text.contains("click-method \"clickfinger\""), "{text}");
        assert!(kdl("trackpad: { click: corner }").contains("click-method \"button-areas\""));
        assert!(!kdl("mouse: { scroll-speed: medium }").contains("scroll-factor"));
    }

    fn touchpad(yaml: &str) -> Vec<String> {
        let text = kdl(yaml);
        let block = text.split("    touchpad {\n").nth(1).and_then(|t| t.split("    }\n").next()).unwrap_or_default().to_string();
        block.lines().map(|l| l.trim().to_string()).collect()
    }

    fn gains(lines: &[String], name: &str) -> Vec<f64> {
        let line = lines.iter().find(|l| l.starts_with(name)).unwrap();
        line.split_whitespace().skip(2).map(|v| v.parse().unwrap()).collect()
    }

    #[test]
    fn a_trackpad_is_a_macs_to_start_with() {
        let lines = touchpad("{}");
        for on in ["click-method \"clickfinger\"", "tap", "natural-scroll", "dwt"] {
            assert!(lines.iter().any(|l| l == on), "{on}: {lines:?}");
        }
        for off in ["three-finger-drag", "left-handed"] {
            assert!(!lines.iter().any(|l| l == off), "{off}: {lines:?}");
        }
        assert!(!lines.iter().any(|l| l.starts_with("accel-speed") || l.starts_with("scroll-factor")), "{lines:?}");
        let pointer = gains(&lines, "pointer-curve");
        assert!(lines.iter().any(|l| l.starts_with("pointer-curve 20.0 ")));
        assert_eq!(pointer.len(), 32);
        assert!(pointer[0] < 4. && pointer[1] < 5. && pointer[5] > 9. && pointer[10] > 15., "{pointer:?}");
        assert!(pointer.windows(2).all(|w| w[1] >= w[0]), "{pointer:?}");
        let scroll = gains(&lines, "scroll-curve");
        assert!(scroll[0] < 8. && (9. ..12.).contains(&scroll[5]) && scroll[31] > 14., "{scroll:?}");
        assert!(scroll.windows(2).all(|w| w[1] >= w[0]), "{scroll:?}");
        let text = kdl("{}");
        assert!(text.contains("gestures {\n    hot-corners { off; }\n    touchpad-swipes {\n        workspaces fingers=3\n        overview fingers=4\n        columns fingers=3\n    }\n}\n"), "{text}");
        assert_eq!(text.matches("gestures {").count(), 1, "{text}");
    }

    #[test]
    fn the_trackpads_settings_go_to_niri() {
        let lines = touchpad("trackpad: { tap: true, three-finger-drag: true, natural-scroll: false, ignore-typing: false, click: left-corner }");
        for on in ["tap", "three-finger-drag", "click-method \"button-areas\"", "left-handed"] {
            assert!(lines.iter().any(|l| l == on), "{on}: {lines:?}");
        }
        assert!(!lines.iter().any(|l| l == "natural-scroll" || l == "dwt"), "{lines:?}");
        assert!(!touchpad("trackpad: { tap: false }").iter().any(|l| l == "tap"));
        assert!(!touchpad("trackpad: { click: corner }").iter().any(|l| l == "left-handed"));
        assert!(!touchpad("trackpad: { click: auto }").iter().any(|l| l.starts_with("click-method")));
        let at = |yaml: &str, name: &str| gains(&touchpad(yaml), name)[10];
        let middle = at("{}", "pointer-curve");
        assert!(at("trackpad: { speed: slowest }", "pointer-curve") < at("trackpad: { speed: slow }", "pointer-curve"));
        assert!(at("trackpad: { speed: slow }", "pointer-curve") < middle && middle < at("trackpad: { speed: fast }", "pointer-curve"));
        assert!(at("trackpad: { speed: fast }", "pointer-curve") < at("trackpad: { speed: fastest }", "pointer-curve"));
        assert!(at("trackpad: { scroll-speed: faster }", "scroll-curve") > at("{}", "scroll-curve"));
        assert_eq!(at("trackpad: { speed: nonsense }", "pointer-curve"), middle);
        let text = kdl("trackpad: { three-finger-drag: true, swipe-workspaces: three, mission-control: off }");
        assert!(text.contains("touchpad-swipes {\n        workspaces fingers=4\n        columns fingers=4\n    }"), "{text}");
        let text = kdl("trackpad: { three-finger-drag: true }");
        assert!(text.contains("touchpad-swipes {\n        workspaces fingers=4\n        overview fingers=4\n        columns fingers=4\n    }"), "{text}");
        let text = kdl("trackpad: { swipe-workspaces: off, mission-control: off }");
        assert!(text.contains("touchpad-swipes {\n        columns fingers=3\n    }"), "{text}");
    }

    #[test]
    fn every_panel_is_blurred() {
        let dir = std::path::Path::new(file!()).parent().unwrap();
        let dir = [dir.to_path_buf(), std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../namios/gui/desktop")].into_iter().find(|d| d.is_dir()).expect("the sources");
        let mut found = 0;
        for file in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "rs")) {
            let text = std::fs::read_to_string(file.path()).unwrap();
            if !text.contains("surface::panel(") && !text.contains("surface::Grown::new") {
                continue;
            }
            for start in ["over_all(\"", "over_screen(\""] {
                for name in text.split(start).skip(1).filter_map(|rest| rest.split('"').next()) {
                    // The area to record isn't a panel.
                    assert!(name == "record-area" || name == "text" || OVER.split('|').any(|o| o == name), "{name} ({:?}) isn't in OVER", file.file_name());
                    found += 1;
                }
            }
        }
        assert!(found > 8, "{found}");
    }

    #[test]
    fn frosted_glass_goes_to_niri_at_its_step() {
        let text = kdl("{}");
        assert!(text.contains("blur {\n    passes 3\n    offset 4.0\n    saturation 1.6\n}"), "{text}");
        assert!(!text.contains("draw-border-with-background") && !text.contains("tooltips-only"), "{text}");
        assert!(text.contains("match namespace=\"^nami-desktop:(dock|widgets|widgets-edit)$\"\n    background-effect {\n        blur true\n        blur-input-region true\n        xray false\n    }"), "{text}");
        assert!(text.contains("app-menu|about") && text.matches("xray false").count() == 2 && !text.contains("nami-desktop:bar$"), "{text}");
        let solid_bar = kdl("bar: { style: solid }");
        assert!(solid_bar.contains("match namespace=\"^nami-desktop:bar$\"\n    background-effect {\n        blur true\n        xray false\n    }") && solid_bar.matches("xray false").count() == 3, "{solid_bar}");
        assert!(text.contains("match app-id=\"^nami-\"\n    popups {\n        background-effect {\n            blur true\n            blur-input-region true"), "{text}");
        let apps = kdl("appearance: { glass-in-apps: true }");
        assert!(apps.contains("window-rule {\n    draw-border-with-background false\n    background-effect {\n        blur true\n        xray false\n    }\n}\n"), "{apps}");
        assert!(apps.contains("window-rule {\n    exclude app-id=\"^nami-\"\n    popups {\n        tooltips-only true\n        geometry-corner-radius 9\n        background-effect {\n            blur true\n        }\n    }\n}\n"), "{apps}");
        assert!(!kdl("appearance: { glass-in-apps: false }").contains("draw-border-with-background"));
        assert!(!kdl("appearance: { glass: off, glass-in-apps: true }").contains("blur"));
        let strong = kdl("appearance: { glass: strong }\nbar: { style: solid }");
        assert!(strong.contains("offset 6.0") && strong.matches("xray false").count() == 3, "{strong}");
        assert!(kdl("appearance: { blur: wallpaper }").contains("offset 4.5"));
        for solid in ["appearance: { glass: strong, style: material }", "appearance: { glass: medium, design: terminal }", "appearance: { glass: off }", "appearance: { blur: off }", "appearance: { glass: strong, reduce-transparency: true }", "appearance: { theme: high-contrast }"] {
            assert!(!kdl(solid).contains("blur") && !kdl(solid).contains("tooltips-only"), "{solid}");
        }
    }

    #[test]
    fn glass_goes_to_niri_with_frost_or_without() {
        assert!(!kdl("{}").contains("glass"));
        let clear = kdl("appearance: { glass: off, lens: strong }\nbar: { style: solid }");
        assert!(clear.contains("blur {\n    passes 1\n    offset 1.0\n    saturation 1.2\n}") && !clear.contains("tooltips-only") && !clear.contains("draw-border-with-background"), "{clear}");
        assert!(clear.contains("match namespace=\"^nami-desktop:bar$\"\n    background-effect {\n        blur true\n        glass 1.00\n        xray false\n    }"), "{clear}");
        assert!(clear.contains("app-menu|about|capture|switcher|keys|emoji|level|meters|share|connect|component)$\"\n    background-effect {\n        blur true\n        glass 1.00\n        blur-input-region true\n        xray false"), "{clear}");
        assert!(clear.contains("match app-id=\"^nami-\"\n    popups {\n        background-effect {\n            blur true\n            glass 1.00\n            blur-input-region true"), "{clear}");
        let both = kdl("appearance: { glass: medium, lens: subtle, glass-in-apps: true }\nbar: { style: solid }");
        assert!(both.contains("offset 4.5") && both.matches("glass 0.40").count() == 5 && both.contains("tooltips-only"), "{both}");
        assert!(kdl("{}").contains("match namespace=\"^nami-desktop:widgets$\"\n    geometry-corner-radius 22.0\n"));
        assert!(kdl("appearance: { text-size: large, lens: medium }").contains("geometry-corner-radius 25.3\n"));
        assert!(both.contains("^nami-desktop:(launcher|all-apps|clipboard|") && !both.contains("all-apps$"), "{both}");
        assert!(both.contains("draw-border-with-background false\n    background-effect {\n        blur true\n        xray false\n    }"), "{both}");
        for solid in ["appearance: { lens: strong, design: material }", "appearance: { lens: strong, reduce-transparency: true }", "appearance: { lens: strong, theme: high-contrast }", "appearance: { glass: off, lens: off }"] {
            assert!(!kdl(solid).contains("glass") && !kdl(solid).contains("background-effect"), "{solid}");
        }
        let material = |yaml: &str| of_text(yaml).unwrap().material();
        assert_eq!(material("namios: { appearance: { glass: off, lens: strong } }"), crate::look::Glass::Strong);
        assert_eq!(material("namios: { appearance: { glass: strong, lens: subtle } }"), crate::look::Glass::Strong);
        assert_eq!(material("namios: { appearance: { glass: off } }"), crate::look::Glass::Off);
        let apps = |yaml: &str| of_text(yaml).unwrap().apps_glass;
        assert_eq!(apps(""), crate::look::Glass::Off);
        assert_eq!(apps("namios: { appearance: { glass: strong } }"), crate::look::Glass::Off);
        assert_eq!(apps("namios: { appearance: { glass: strong, glass-in-apps: true } }"), crate::look::Glass::Strong);
        assert_eq!(apps("namios: { appearance: { glass-in-apps: true, reduce-transparency: true } }"), crate::look::Glass::Off);
    }

    #[test]
    fn with_glass_a_window_has_a_faint_light_rim_not_a_line() {
        let text = kdl("appearance: { lens: medium }");
        assert!(text.contains("focus-ring {\n        width 1\n        active-color \"#ffffff"), "{text}");
        assert!(!kdl("{}").contains("width 1\n        active-color \"#ffffff"));
    }

    #[test]
    fn high_contrast_has_a_clear_ring_and_no_blur() {
        let text = kdl("appearance: { theme: high-contrast, accent: red, blur: everything }");
        assert!(text.contains("width 4") && text.contains("active-color \"#ffe14d\"") && !text.contains("blur"), "{text}");
        assert!(kdl("appearance: { clear-focus: true }").contains("width 4"));
        assert!(!kdl("appearance: { clear-focus: false }").contains("width 4"));
    }

    #[test]
    fn the_bar_is_clear_unless_it_must_be_solid() {
        let clear = |yaml: &str| of_text(yaml).unwrap().bar.clear;
        assert!(clear(""));
        assert!(clear("namios: { bar: { style: clear } }"));
        assert!(!clear("namios: { bar: { style: solid } }"));
        assert!(!clear("namios: { appearance: { reduce-transparency: true } }"));
        assert!(!clear("namios: { appearance: { theme: high-contrast }, bar: { style: clear } }"));
        let always = |yaml: &str| of_text(yaml).map(|n| (n.bar.clear, n.bar.always_clear)).unwrap();
        assert_eq!(always("namios: { bar: { style: always-clear } }"), (true, true));
        assert_eq!(always("namios: { bar: { style: clear } }"), (true, false));
        assert_eq!(always("namios: { appearance: { reduce-transparency: true }, bar: { style: always-clear } }"), (false, false));
        assert_eq!(always("namios: { appearance: { theme: high-contrast }, bar: { style: always-clear } }"), (false, false));
        assert!(!kdl("bar: { style: always-clear }").contains("nami-desktop:bar$"));
        assert!(kdl("bar: { style: solid }").contains("nami-desktop:bar$"));
        assert!(!kdl("bar: { style: clear }").contains("nami-desktop:bar$"));
    }

    #[test]
    fn the_nights_warmth_in_words_or_kelvin() {
        let warmth = |yaml: &str| of_text(yaml).unwrap().night_warmth;
        assert_eq!(warmth(""), 3700);
        assert_eq!(warmth("namios: { night: { warmth: slight } }"), 4500);
        assert_eq!(warmth("namios: { night: { warmth: warm } }"), 3000);
        assert_eq!(warmth("namios: { night: { warmth: 3400 } }"), 3400);
        assert_eq!(warmth("namios: { night: { warmth: '4100' } }"), 4100);
        assert_eq!(warmth("namios: { night: { warmth: 900 } }"), WARMEST);
        assert_eq!(warmth("namios: { night: { warmth: 99999999999 } }"), LEAST_WARM);
    }

    #[test]
    fn control_centers_tiles_as_picked() {
        let names = |text: &str| of_text(text).unwrap().controls.iter().map(|t| t.name.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(names("namios: { controls: [dark, { sound: medium }, desk-lamp] }"), "dark sound desk-lamp");
        assert!(names("namios: { controls: { order: [capture, timer], off: [vpn] } }").contains("windows capture timer keep-awake"));
        assert_eq!(read_default().controls, crate::control_tiles::start());
    }

    #[test]
    fn a_mistake_is_said_not_taken_for_nothing_set() {
        assert!(of_text("namios: { dock: [").is_err());
        assert!(of_text("just some words").is_err());
        assert!(of_text("").is_ok());
        assert!(of_text("namios: { dock: { on: true } }").is_ok_and(|s| s.dock.on));
        assert!(of_text("namios: { dock: 3, power: { screen-off: [1], quiet: yes }, bar: nope }").is_ok_and(|s| !s.dock.on));
    }

    #[test]
    fn the_docks_size_is_a_word_or_pixels() {
        let size = |said: &str| of_text(&format!("namios:\n  dock:\n    size: {said}\n")).unwrap().dock.size;
        assert_eq!((size("small"), size("medium"), size("large")), (36., 44., 56.));
        assert_eq!((size("48"), size("'52'"), size("40.4"), size("60px")), (48., 52., 40., 60.));
        assert_eq!((size("4"), size("500"), size("-3")), (24., 96., 24.));
        assert_eq!((size("huge"), size("[1]"), size("'.nan'")), (36., 36., 36.));
        assert_eq!(read_default().dock.size, 36.);
    }

    #[test]
    fn numbers_by_hand_as_settings_writes_them() {
        for (clock, seconds) in [("'24'", "'10'"), ("24", "10")] {
            let s = of_text(&format!("namios:\n  bar:\n    clock: {clock}\n  notifications:\n    seconds: {seconds}\n")).unwrap();
            assert_eq!((s.bar.clock.as_str(), s.seconds), ("24", 10), "{clock}");
        }
    }

    #[test]
    fn screenshots_go_where_they_are_asked_to() {
        assert!(kdl("screenshots: { folder: Desktop }").contains("screenshot-path \"~/Desktop/Screenshot from "));
        assert!(kdl("screenshots: { folder: /srv/shots/ }").contains("screenshot-path \"/srv/shots/Screenshot from "));
        for yaml in ["screenshots: { folder: Pictures/Screenshots }", "screenshots: { folder: 'a\"; quit' }", "screenshots: { folder: ../../etc }", "{}"] {
            assert!(!kdl(yaml).contains("screenshot-path"), "{yaml}");
        }
        let s = of_text("namios: { screenshots: { folder: Desktop, preview: false } }").unwrap();
        assert!(s.screenshots.folder.ends_with("Desktop") && !s.screenshots.preview);
        assert!(read_default().screenshots.preview && read_default().screenshots.folder.ends_with(SHOTS));
    }

    #[test]
    fn a_draft_changes_how_it_looks_and_nothing_else() {
        let own = "namios: { appearance: { accent: teal, text-size: large }, dock: { on: true }, sound: { balance: 20 } }";
        let drafted: Value = serde_yaml::from_str("namios: { appearance: { accent: blue }, bar: { position: bottom }, sound: { balance: 90 }, startup: [firefox] }").unwrap();
        let (was, now) = (of(own, None).unwrap(), of(own, Some(&drafted)).unwrap());
        assert_eq!((was.accent.as_deref(), was.dock.on, was.bar.bottom), (Some("teal"), true, false));
        // What the draft leaves out is gone from it: it's the whole file as it would be.
        assert_eq!((now.accent.as_deref(), now.dock.on, now.bar.bottom), (Some("blue"), false, true));
        assert!(now.balance == was.balance && now.startup == was.startup);
        assert!(of("", Some(&drafted)).unwrap().bar.bottom);
    }

    fn read_default() -> Settings {
        of_text("").unwrap()
    }

    #[test]
    fn a_screen_as_niri_reads_it() {
        let nami: Value = serde_yaml::from_str("displays: { DP-1: { mode: 2560x1440@144.000, scale: 1.25, position: { x: 1920, y: 0 }, primary: true }, HDMI-A-1: { off: true }, DP-2: { off: false } }").unwrap();
        let text = niri_text(&nami, false);
        assert!(text.contains("output \"DP-1\" {\n    scale 1.25\n    mode \"2560x1440@144.000\"\n    position x=1920 y=0\n    focus-at-startup\n}\n"), "{text}");
        assert!(text.contains("output \"HDMI-A-1\" {\n    off\n}\n"), "{text}");
        assert!(!text.contains("DP-2"), "{text}");
        let turned = niri_text(&serde_yaml::from_str("displays: { DP-1: { transform: '90' }, DP-2: { transform: 'sideways\"; quit' } }").unwrap(), false);
        assert!(turned.contains("output \"DP-1\" {\n    transform \"90\"\n}\n") && !turned.contains("DP-2"), "{turned}");
    }
}

pub const DOCK_SMALLEST: f32 = 24.;
pub const DOCK_LARGEST: f32 = 96.;
pub const DOCK_SIZES: [(&str, f32); 3] = [("small", 36.), ("medium", 44.), ("large", 56.)];

/// Accepts `48` or `'48'` as written by dragging the divider.
pub fn dock_size(v: &Value) -> f32 {
    let said = v.as_str().map(str::trim);
    if let Some((_, size)) = DOCK_SIZES.iter().find(|(word, _)| Some(*word) == said) {
        return *size;
    }
    let number = v.as_f64().map(|n| n as f32).or_else(|| said.and_then(|s| s.trim_end_matches("px").trim().parse::<f32>().ok()));
    match number {
        Some(n) if n.is_finite() => n.round().clamp(DOCK_SMALLEST, DOCK_LARGEST),
        _ => DOCK_SIZES[0].1,
    }
}

pub fn file() -> PathBuf {
    crate::nami::user_file()
}

static AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The next look reads the settings though the file is the same: something they go by has changed.
pub fn read_again() {
    AGAIN.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn asked_again() -> bool {
    AGAIN.swap(false, std::sync::atomic::Ordering::Relaxed)
}

pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(file()).ok()?.modified().ok()
}

pub fn read() -> Settings {
    try_read().unwrap_or_else(|_| from_file(&Value::Null))
}

/// What of `namios` a draft can change on the desktop: how it looks. Not what starts or runs.
const DRAFTED: [&str; 6] = ["appearance", "bar", "dock", "widgets", "windows", "icons"];

static DRAFT: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

/// A user.nami that isn't the person's yet: the desktop looks as it says, until it's None again.
/// Nothing is written, so a desktop that starts anew has the person's own.
pub fn draft(text: Option<&str>) {
    let said = text.and_then(|t| crate::nami::yaml(t).ok()).filter(Value::is_mapping);
    let Ok(mut draft) = DRAFT.lock() else { return };
    if *draft != said {
        *draft = said;
        read_again();
    }
}

fn with_draft(mut top: Value, draft: &Value) -> Value {
    if top.is_null() {
        top = Value::Mapping(Default::default());
    }
    let Some(all) = top.as_mapping_mut() else { return top };
    let own = all.entry("namios".into()).or_insert(Value::Null);
    if !own.is_mapping() {
        *own = Value::Mapping(Default::default());
    }
    for key in DRAFTED {
        match draft["namios"][key].clone() {
            Value::Null => drop(own.as_mapping_mut().and_then(|o| o.remove(key))),
            said => own[key] = said,
        }
    }
    top
}

/// A missing file means nothing is set.
pub fn try_read() -> Result<Settings, String> {
    let text = match std::fs::read(file()) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|_| "It isn't text.".to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    of(&text, DRAFT.lock().ok().and_then(|d| d.clone()).as_ref())
}

#[allow(dead_code)]
pub fn of_text(text: &str) -> Result<Settings, String> {
    of(text, None)
}

fn of(text: &str, draft: Option<&Value>) -> Result<Settings, String> {
    let top: Value = crate::nami::yaml(text).map_err(|e| e.to_string())?;
    if !top.is_mapping() && !top.is_null() {
        return Err("It should be a list of settings.".to_string());
    }
    Ok(from_file(&match draft {
        Some(d) => with_draft(top, d),
        None => top,
    }))
}

fn from_file(top: &Value) -> Settings {
    let nami = &top["namios"];
    let dock = &nami["dock"];
    // Settings writes strings (`clock: '24'`); people may write numbers.
    let word = |v: &Value| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string()));
    let bar = &nami["bar"];
    let shown = |key: &str| bar[key].as_bool().unwrap_or(true);
    let lists = crate::bar_items::SIDES.map(|side| bar[side].as_sequence().map(|l| l.iter().filter_map(|n| n.as_str().map(String::from)).collect()));
    // (The processor and the memory are off by default; namios-shell's first-login.sh keeps them for users who had them on.)
    let sides = crate::bar_items::sides(lists, |item| bar[item].as_bool().unwrap_or(item == "clipboard"));
    let has = |item: &str| sides.iter().flatten().any(|n| n == item);
    let still = nami["appearance"]["animations"].as_bool() == Some(false);
    Settings {
        dock: Dock {
            on: dock["on"].as_bool().unwrap_or(false),
            size: dock_size(&dock["size"]),
            magnification: match word(&dock["magnification"]).as_deref() {
                _ if still => 1.,
                Some("small") => 1.4,
                Some("large") => 1.8,
                _ => 1.,
            },
            position: match word(&dock["position"]).as_deref() {
                Some("left") => Position::Left,
                Some("right") => Position::Right,
                _ => Position::Bottom,
            },
            hide: dock["hide"].as_bool().unwrap_or(false),
            open_apps: dock["open-apps"].as_bool().unwrap_or(true),
            pinned: dock["pinned"].as_sequence().map_or_else(
                || ["nami-gui", crate::apps::APPS, "firefox", "org.gnome.Nautilus", "com.mitchellh.ghostty"].map(String::from).to_vec(),
                |list| list.iter().filter_map(|p| p.as_str().map(|p| match p { "tray-gui" => "nami-gui".to_string(), "tray" => "nami".to_string(), _ => p.to_string() })).collect(),
            ),
        },
        bar: Bar {
            clock: word(&bar["clock"]).unwrap_or_else(|| "auto".into()),
            seconds: bar["seconds"].as_bool().unwrap_or(false),
            date: shown("date"),
            processor: has("processor"),
            memory: has("memory"),
            clipboard: has("clipboard"),
            battery_percent: shown("battery-percent"),
            clear: bar_clear(nami),
            sides: sides.clone(),
            bottom: bar["position"].as_str() == Some("bottom"),
            always_clear: bar_clear(nami) && bar["style"].as_str() == Some("always-clear"),
            live: {
                let live = &bar["live"];
                let shown = |key: &str| live[key].as_bool().unwrap_or(true);
                Live {
                    // (The island is the clock, grown.)
                    on: shown("on") && has("clock"),
                    playing: shown("playing"),
                    levels: shown("levels"),
                    recording: shown("recording"),
                    screenshots: shown("screenshots"),
                    timer: shown("timer"),
                    charging: shown("charging"),
                    focus: shown("focus"),
                    bluetooth: shown("bluetooth"),
                    calendar: shown("calendar"),
                    notifications: live["notifications"].as_bool().unwrap_or(false),
                }
            },
        },
        look: word(&nami["appearance"]["look"]),
        quiet: nami["notifications"]["quiet"].as_bool().unwrap_or(false),
        quiet_until: nami["notifications"]["quiet-until"].as_str().and_then(crate::focus::read_time),
        focus: word(&nami["notifications"]["focus"]).filter(|f| f == "sleep").unwrap_or_default(),
        quiet_hours: nami["notifications"]["quiet-hours"]["on"].as_bool().unwrap_or(false).then(|| (clock_minutes(&nami["notifications"]["quiet-hours"]["from"], 22 * 60), clock_minutes(&nami["notifications"]["quiet-hours"]["until"], 7 * 60))),
        seconds: word(&nami["notifications"]["seconds"]).and_then(|s| s.parse().ok()).unwrap_or(6),
        notifications_off: nami["notifications"]["off"].as_sequence().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect(),
        niri: [niri_text(nami, false), niri_text(nami, true)],
        default_apps: nami["default-apps"].as_mapping().into_iter().flatten().filter_map(|(k, v)| Some((k.as_str()?.to_string(), v.as_str()?.to_string()))).collect(),
        wallpaper: crate::wall::with_effect(
            &word(&nami["appearance"]["wallpaper"]).map(|w| crate::wall::named(&w)).unwrap_or_else(|| crate::wall::of_design(&crate::designs::of(crate::designs::named(&nami["appearance"])))),
            word(&nami["appearance"]["wallpaper-effect"]).as_deref(),
        ),
        power: Power {
            screen_off: minutes(&nami["power"]["screen-off"], Some(10)),
            sleep: minutes(&nami["power"]["sleep"], None),
            battery_screen_off: minutes(&nami["power"]["battery-screen-off"], Some(5)),
            battery_sleep: minutes(&nami["power"]["battery-sleep"], Some(15)),
            lock_with_screen: nami["power"]["lock-with-screen"].as_bool().unwrap_or(true),
            lock_on_sleep: nami["power"]["lock-on-sleep"].as_bool().unwrap_or(true),
            lock_notes: word(&nami["lock"]["notifications"]).filter(|w| matches!(w.as_str(), "show" | "app" | "hide")).unwrap_or_else(|| "app".into()),
            quiet: word(&nami["power"]["quiet"]["when"]).unwrap_or_else(|| "off".into()),
            quiet_percent: word(&nami["power"]["quiet"]["percent"]).and_then(|p| p.parse().ok()).or_else(|| nami["power"]["quiet"]["percent"].as_u64().map(|p| p as u32)).unwrap_or(50),
            quiet_from: clock_minutes(&nami["power"]["quiet"]["from"], 22 * 60),
            quiet_until: clock_minutes(&nami["power"]["quiet"]["until"], 7 * 60),
        },
        clipboard_items: match word(&nami["clipboard"]["keep"]).as_deref() {
            Some("off") => 0,
            Some(n) => n.parse().unwrap_or(500),
            None => nami["clipboard"]["keep"].as_u64().unwrap_or(500),
        },
        night: word(&nami["night"]["when"]).unwrap_or_else(|| "off".into()),
        night_warmth: warmth_of(&nami["night"]["warmth"]),
        dconf: dconf_of(nami),
        startup: nami["startup"].as_sequence().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect(),
        play_effects: nami["sound"]["play-effects"].as_bool().unwrap_or(true),
        volume_feedback: nami["sound"]["volume-feedback"].as_bool().unwrap_or(true),
        over_amplification: nami["sound"]["over-amplification"].as_bool().unwrap_or(false),
        sound_effects: nami["sound"]["effects"].as_bool().unwrap_or(false),
        alert: crate::sound::alert_sound(nami["sound"]["alert"].as_str()),
        balance: nami["sound"]["balance"].as_f64().map_or(0., |b| b.clamp(-1., 1.) as f32),
        low_battery_saver: nami["power"]["low-battery-saver"].as_bool().unwrap_or(true),
        battery_saver: nami["power"]["battery-saver"].as_bool().unwrap_or(false),
        critical_battery: word(&nami["power"]["critical-battery"]).filter(|w| ["sleep", "off", "nothing"].contains(&w.as_str())).unwrap_or_else(|| "sleep".into()),
        theme: word(&nami["appearance"]["theme"]),
        design: crate::designs::named(&nami["appearance"]).map(String::from),
        accent: word(&nami["appearance"]["accent"]),
        glass: glass_of(nami),
        apps_glass: apps_glass_of(nami),
        lens: lens_of(nami),
        weather: nami["weather"]["on"].as_bool().unwrap_or(true),
        weather_fahrenheit: word(&nami["weather"]["units"]).as_deref() == Some("f"),
        weather_place: word(&nami["weather"]["place"]).unwrap_or_default(),
        widgets: {
            let said = serde_json::to_value(&nami["widgets"]).unwrap_or_default();
            Widgets { layout: crate::widget_layout::read(&said), right: crate::widget_layout::on_the_right(&said), legacy: said.is_object() && said["items"].is_null() }
        },
        components: crate::settings_index::components_on(&serde_json::json!({ "components": nami["components"], "plugins": nami["plugins"] })),
        launcher_suggestions: nami["launcher"]["suggestions"].as_bool().unwrap_or(false),
        launcher_favourites: favourites_of(&nami["launcher"]["favourites"]),
        lid: word(&nami["power"]["lid"]).unwrap_or_else(|| "sleep".into()),
        scale: crate::look::scale_of(nami["appearance"]["text-size"].as_str()),
        still,
        reduce_motion: reduces_motion(nami),
        layouts: nami["keyboard"]["layouts"].as_sequence().into_iter().flatten().filter_map(|l| l.as_str().map(String::from)).collect(),
        screen_reader: nami["accessibility"]["screen-reader"].as_bool().unwrap_or(false),
        controls: crate::control_tiles::read(&serde_json::to_value(&nami["controls"]).unwrap_or_default()),
        airpods: AirPods { pause: nami["airpods"]["ear-detection"].as_bool().unwrap_or(true) },
        phone: crate::phone::Wanted::of(&serde_json::to_value(&nami["phone"]).unwrap_or_default()),
        desktop_files: nami["desktop"]["files"].as_bool().unwrap_or(true),
        mac_keys: mac_keys(nami),
        app_folders: crate::app_folders::read(nami),
        icons: crate::app_icon::Own::of(
            nami["icons"].as_mapping().into_iter().flatten().filter_map(|(name, said)| Some((name.as_str()?, said.as_str()?))),
            &std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(),
        ),
        hot_corners: crate::corners::CORNERS.map(|c| crate::corners::action_of(nami["hot-corners"][c].as_str())),
        screenshots: Screenshots {
            folder: {
                let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
                home.join(shots_folder(nami).unwrap_or(SHOTS))
            },
            preview: nami["screenshots"]["preview"].as_bool().unwrap_or(true),
        },
    }
}

/// Clamped to the range wlsunset handles well.
pub fn warmth_of(v: &Value) -> u32 {
    match v.as_str() {
        Some("slight") => 4500,
        Some("warm") => 3000,
        Some(n) => n.parse::<u32>().map_or(3700, |k| k.clamp(WARMEST, LEAST_WARM)),
        None => v.as_u64().map_or(3700, |k| (k.min(u64::from(LEAST_WARM)) as u32).max(WARMEST)),
    }
}

pub const WARMEST: u32 = 2500;
pub const LEAST_WARM: u32 = 5000;

pub fn favourites_of(said: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in said.as_sequence().into_iter().flatten().filter_map(|v| v.as_str()).map(str::trim).filter(|id| !id.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(id)) {
            out.push(id.to_string());
        }
    }
    out
}

/// Keeps comments. Writes go through `nami config json`, in order, off the UI thread.
pub fn set(path: &[&str], value: serde_json::Value) {
    send(crate::settings_index::renamed(path, set_op(path, value)).to_string());
}

/// Unsets when `value` equals the absent-key default (`settings_index::without`).
fn set_op(path: &[&str], value: serde_json::Value) -> serde_json::Value {
    if crate::settings_index::without(path, &value) {
        serde_json::json!({"unset": {"path": path}})
    } else {
        serde_json::json!({"set": {"path": path, "value": value}})
    }
}

fn send(op: String) {
    static TOLD: std::sync::OnceLock<std::sync::mpsc::Sender<String>> = std::sync::OnceLock::new();
    let told = TOLD.get_or_init(|| {
        let (send, asked) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for op in asked {
                let nami = std::env::var_os("NAMI").unwrap_or_else(|| "nami".into());
                crate::bounded::told(std::process::Command::new(nami).args(["config", "json", "-", "--file"]).arg(file()), &op, std::time::Duration::from_secs(10));
            }
        });
        send
    });
    let _ = told.send(op);
}

pub fn unset(path: &[&str]) {
    send(serde_json::json!({"unset": {"path": path}}).to_string());
}

static NIRI: std::sync::Mutex<Option<([String; 2], Option<bool>)>> = std::sync::Mutex::new(None);

pub fn tell_niri(texts: &[String; 2]) {
    if let Ok(mut niri) = NIRI.lock() {
        *niri = Some((texts.clone(), None));
    }
    retell_niri();
}

pub fn retell_niri() {
    let Ok(mut niri) = NIRI.lock() else { return };
    let Some((texts, had)) = niri.as_mut() else { return };
    let dark = crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    if *had == Some(dark) {
        return;
    }
    *had = Some(dark);
    let text = &texts[dark as usize];
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let file = home.join(".local/state/nami/desktop.kdl");
    if text.is_empty() {
        let _ = std::fs::remove_file(&file);
    } else {
        let _ = std::fs::create_dir_all(file.parent().unwrap_or(&home));
        let _ = std::fs::write(&file, text);
    }
    crate::niri::load_config();
}

/// The icon theme picked, for GTK's own windows.
static ICONS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Apps with windows of their own take the theme too. `changed`: not as the desktop starts.
pub fn tell_icons(theme: Option<&str>, changed: bool) {
    let theme = theme.map(String::from);
    if let Ok(mut now) = ICONS.lock() {
        *now = theme.clone();
    }
    if let Ok(mut gtk3) = GTK3.lock() {
        gtk3.1.clear();
    }
    tell_gtk3();
    std::thread::spawn(move || {
        const KEY: &str = "/org/gnome/desktop/interface/icon-theme";
        let run = |args: &[&str]| crate::bounded::text("dconf", args, std::time::Duration::from_secs(5));
        match theme {
            Some(theme) => drop(run(&["write", KEY, &format!("'{}'", theme.replace(['\\', '\''], ""))])),
            // (None picked at the start: the person's own dconf stays.)
            None if changed => drop(run(&["reset", KEY])),
            None => {}
        }
    });
}

/// The colors, the menus' shape, and what was last told.
type Gtk3 = (Option<(crate::themes::Eight, crate::themes::Eight)>, String, String);
static GTK3: std::sync::Mutex<Gtk3> = std::sync::Mutex::new((None, String::new(), String::new()));

fn system_gtk3_theme(name: &str, file: &str) -> Option<PathBuf> {
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    dirs.split(':').filter(|d| !d.is_empty()).chain(["/run/current-system/sw/share"]).map(|d| PathBuf::from(d).join("themes").join(name).join("gtk-3.0").join(file)).find(|p| p.is_file())
}

const GTK3_MARK: &str = "/* namiOS keeps this up to date, in the colours picked in Settings. */\n";

/// GTK3 reads gtk.css only at startup, so colours go into user copies of adw-gtk3(-dark);
/// switching the theme name makes running apps reload. Also writes settings.ini for Xwayland.
pub fn tell_gtk3() {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let Ok(mut gtk3) = GTK3.lock() else { return };
    let Some((light, dark)) = gtk3.0 else { return };
    let is_dark = crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let menus = gtk3.1.clone();
    let key = format!("{is_dark}{}{}{menus}", crate::themes::gtk3_css(light), crate::themes::gtk3_css(dark));
    if gtk3.2 == key {
        return;
    }
    let themes = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("themes");
    let mut in_themes = true;
    for (name, file, colours) in [("adw-gtk3", "gtk.css", light), ("adw-gtk3", "gtk-dark.css", dark), ("adw-gtk3-dark", "gtk.css", dark), ("adw-gtk3-dark", "gtk-dark.css", dark)] {
        let ours = themes.join(name).join("gtk-3.0").join(file);
        // No marker line: the user's own copy.
        if std::fs::read_to_string(&ours).is_ok_and(|had| !had.starts_with(GTK3_MARK)) {
            in_themes = false;
            continue;
        }
        match system_gtk3_theme(name, file).filter(|p| !p.starts_with(&themes)) {
            Some(system) => {
                let _ = std::fs::create_dir_all(ours.parent().unwrap_or(&themes));
                let text = format!("{GTK3_MARK}@import url(\"file://{}\");\n{}{menus}", system.display(), crate::themes::gtk3_css(colours));
                if std::fs::read_to_string(&ours).ok().as_deref() != Some(text.as_str()) {
                    let _ = std::fs::write(&ours, text);
                }
            }
            None => {
                let _ = std::fs::remove_file(&ours);
                in_themes &= file != "gtk.css";
            }
        }
    }
    let folder = home.join(".config/gtk-3.0");
    let _ = std::fs::create_dir_all(&folder);
    let css = if in_themes { "/* The colours picked in Settings are in the themes, in ~/.local/share/themes. */\n".to_string() } else { crate::themes::gtk3_css(if is_dark { dark } else { light }) + &menus };
    let _ = std::fs::write(folder.join("nami-theme.css"), &css);
    let ini = folder.join("settings.ini");
    let mark = "# namiOS keeps this up to date; remove this line to keep your own.\n";
    // Window buttons for toolkits that don't read GSettings; on Wayland button-layout wins.
    if std::fs::read_to_string(&ini).map_or(true, |had| had.starts_with(mark)) {
        let icons = ICONS.lock().ok().and_then(|i| i.clone()).unwrap_or_else(|| "nami".into());
        let (theme, prefer) = if is_dark { ("adw-gtk3-dark", "true") } else { ("adw-gtk3", "false") };
        let _ = std::fs::write(&ini, format!("{mark}[Settings]\ngtk-theme-name={theme}\ngtk-application-prefer-dark-theme={prefer}\ngtk-icon-theme-name={icons}\ngtk-font-name=Geist 11\ngtk-decoration-layout=close,minimize,maximize:\n"));
    }
    gtk3.2 = key;
}

/// `changed`: a real change (not startup), so running apps are told to reload.
pub fn tell_look(theme: Option<&str>, accent: Option<&str>, design: Option<&str>, glass: crate::look::Glass, apps_glass: crate::look::Glass, changed: bool) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let style = crate::designs::of(design);
    if let Ok(mut gtk3) = GTK3.lock() {
        gtk3.0 = crate::themes::chosen(theme, accent, design).or_else(|| crate::themes::all().first().map(|t| (t.light, t.dark)));
        gtk3.1 = crate::themes::menu_css(&style, false);
    }
    tell_gtk3();
    let css = home.join(".config/gtk-4.0/nami-theme.css");
    let ghostty = home.join(".local/state/nami/ghostty-theme");
    // Translucent colours must be written even if unpicked.
    let picked = theme.is_some() || accent.is_some() || style.id != crate::designs::DEFAULT || glass.on();
    let colours = picked.then(|| crate::themes::chosen(theme, accent, design).or_else(|| crate::themes::all().first().map(|t| (t.light, t.dark)))).flatten();
    match colours {
        Some((light, dark)) => {
            let _ = std::fs::create_dir_all(css.parent().unwrap_or(&home));
            let _ = std::fs::write(&css, crate::themes::gtk_css(light, dark, apps_glass) + &crate::themes::menu_css(&style, true));
            let _ = std::fs::create_dir_all(ghostty.parent().unwrap_or(&home));
            let see_through = apps_glass.terminal().map_or(String::new(), |o| format!("background-opacity = {o}\n"));
            let _ = std::fs::write(&ghostty, format!("background = #{:06x}\nforeground = #{:06x}\ncursor-color = #{:06x}\n{see_through}", dark[1], dark[4], dark[6]));
        }
        None => {
            // Empty rather than missing: gtk.css imports it and every GTK app would warn.
            let _ = std::fs::create_dir_all(css.parent().unwrap_or(&home));
            let _ = std::fs::write(&css, "");
            let _ = std::fs::remove_file(&ghostty);
        }
    }
    let name = crate::themes::accent_or_default(accent);
    let value = format!("'{name}'");
    std::thread::spawn(move || {
        let run = |program: &str, args: &[&str]| crate::bounded::text(program, args, std::time::Duration::from_secs(5));
        run("dconf", &["write", "/org/gnome/desktop/interface/accent-color", &value]);
        if !changed {
            return;
        }
        // GTK reads its stylesheet once, so Files is restarted if windowless. Not the portals:
        // restarting them alone breaks screen sharing.
        run("pkill", &["-USR2", "-f", r"^(\S*/)?\.?ghostty(-wrapped)?( |$)"]);
        // Not in its first 5 seconds: its window is still to come, and would be lost.
        let me = unsafe { libc::getuid() }.to_string();
        let running = std::process::Command::new("pgrep").args(["-u", &me, "-O", "5", "nautilus"]).output().is_ok_and(|o| o.status.success());
        if running && !crate::niri::has_window("org.gnome.Nautilus") {
            run("nautilus", &["--quit"]);
        }
    });
}

pub fn tell_default_apps(apps: &[(String, String)]) {
    let apps = apps.to_vec();
    std::thread::spawn(move || {
        for (kind, app) in apps {
            crate::bounded::output(std::process::Command::new("xdg-mime").arg("default").arg(app).args(mimes(&kind)), std::time::Duration::from_secs(10));
        }
    });
}
