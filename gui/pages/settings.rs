//! Settings' shared form state and the General page.

use crate::namios::OsPage;
use crate::look::Stop;
use std::path::PathBuf;

use gpui::prelude::*;
use crate::look::Press;
use gpui::{Context, Div, Entity, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;
use serde_json::{Value, json};

use crate::input::TextInput;
use crate::picker::{Chosen, Picker};
use crate::ui::color;
use crate::Shell;

pub struct Form {
    pub search: Entity<TextInput>,
    pub live: super::preferences::Live,
    pub trying: Option<super::displays::Trying>,
    pub zone: Entity<Picker>,
    pub zone_seen: String,
    pub tailscale_busy: bool,
    pub screen_drag: Option<super::displays::Drag>,
    pub balance_dragged: Option<f32>,
    pub listening: Option<crate::sound::Listening>,
    pub storage_busy: Option<&'static str>,
    /// True: last 10 days; false: last 24 hours.
    pub battery_days: bool,
    pub live_part: super::preferences::Part,
    pub lives: Vec<(super::preferences::Part, super::preferences::Live)>,
    pub sliding: Option<String>,
    pub slid: Option<std::time::Instant>,
    pub glance: Option<super::preferences::Glance>,
    pub reading_ahead: Vec<super::preferences::Part>,
    pub overview_picture: Option<(String, std::sync::Arc<gpui::RenderImage>)>,
    pub previews: std::collections::HashMap<String, std::sync::Arc<gpui::RenderImage>>,
    pub asking: Option<String>,
    pub wifi_password: Entity<TextInput>,
    /// An 802.1X network's name and domain (its certificate's check).
    pub wifi_identity: Entity<TextInput>,
    pub wifi_domain: Entity<TextInput>,
    /// A plugin being fetched: Add waits.
    pub plugin_adding: bool,
    pub wifi_joining: Option<String>,
    pub wifi_said: Option<String>,
    pub dns: super::dns::Form,
    pub bluetooth_looking: bool,
    pub bluetooth_said: Option<String>,
    /// A device being paired, by name, and what it asks.
    pub bluetooth_asks: Option<(String, Option<crate::pairing::Ask>)>,
    pub pods_pairing: Option<std::time::Instant>,
    pub airpods_name: Entity<TextInput>,
    pub capturing: Option<&'static str>,
    pub capture: gpui::FocusHandle,
    pub weather_place: Entity<TextInput>,
    pub plugin_address: Entity<TextInput>,
    /// UDP if `port_udp`, else TCP.
    pub port: Entity<TextInput>,
    pub port_udp: bool,
    pub removing: Option<String>,
    pub name: Entity<TextInput>,
    /// By key in system.nami.
    pub pickers: Vec<(&'static str, Entity<Picker>)>,
    pub another_layout: Entity<Picker>,
    known_name: String,
}

/// Locale and the language's own name.
const LANGUAGES: &[(&str, &str)] = &[
    ("en_US.UTF-8", "English (United States)"), ("en_GB.UTF-8", "English (United Kingdom)"), ("en_IE.UTF-8", "English (Ireland)"),
    ("en_CA.UTF-8", "English (Canada)"), ("en_AU.UTF-8", "English (Australia)"), ("en_IN.UTF-8", "English (India)"),
    ("da_DK.UTF-8", "Dansk"), ("sv_SE.UTF-8", "Svenska"), ("nb_NO.UTF-8", "Norsk bokmål"), ("nn_NO.UTF-8", "Norsk nynorsk"),
    ("fi_FI.UTF-8", "Suomi"), ("is_IS.UTF-8", "Íslenska"), ("de_DE.UTF-8", "Deutsch (Deutschland)"), ("de_AT.UTF-8", "Deutsch (Österreich)"),
    ("de_CH.UTF-8", "Deutsch (Schweiz)"), ("nl_NL.UTF-8", "Nederlands"), ("nl_BE.UTF-8", "Nederlands (België)"), ("fr_FR.UTF-8", "Français (France)"),
    ("fr_BE.UTF-8", "Français (Belgique)"), ("fr_CA.UTF-8", "Français (Canada)"), ("fr_CH.UTF-8", "Français (Suisse)"), ("es_ES.UTF-8", "Español (España)"),
    ("es_MX.UTF-8", "Español (México)"), ("es_AR.UTF-8", "Español (Argentina)"), ("pt_PT.UTF-8", "Português (Portugal)"), ("pt_BR.UTF-8", "Português (Brasil)"),
    ("it_IT.UTF-8", "Italiano"), ("ca_ES.UTF-8", "Català"), ("pl_PL.UTF-8", "Polski"), ("cs_CZ.UTF-8", "Čeština"), ("sk_SK.UTF-8", "Slovenčina"),
    ("hu_HU.UTF-8", "Magyar"), ("ro_RO.UTF-8", "Română"), ("sl_SI.UTF-8", "Slovenščina"), ("hr_HR.UTF-8", "Hrvatski"), ("sr_RS.UTF-8", "Српски"),
    ("bg_BG.UTF-8", "Български"), ("el_GR.UTF-8", "Ελληνικά"), ("tr_TR.UTF-8", "Türkçe"), ("ru_RU.UTF-8", "Русский"), ("uk_UA.UTF-8", "Українська"),
    ("et_EE.UTF-8", "Eesti"), ("lv_LV.UTF-8", "Latviešu"), ("lt_LT.UTF-8", "Lietuvių"), ("he_IL.UTF-8", "עברית"), ("ar_EG.UTF-8", "العربية"),
    ("fa_IR.UTF-8", "فارسی"), ("hi_IN.UTF-8", "हिन्दी"), ("bn_BD.UTF-8", "বাংলা"), ("th_TH.UTF-8", "ไทย"), ("vi_VN.UTF-8", "Tiếng Việt"),
    ("id_ID.UTF-8", "Bahasa Indonesia"), ("ms_MY.UTF-8", "Bahasa Melayu"), ("zh_CN.UTF-8", "中文 (简体)"), ("zh_TW.UTF-8", "中文 (繁體)"),
    ("ja_JP.UTF-8", "日本語"), ("ko_KR.UTF-8", "한국어"),
];

fn first(files: Vec<PathBuf>) -> Option<PathBuf> {
    files.into_iter().find(|f| f.is_file())
}

fn zones() -> Vec<(String, String)> {
    crate::setup_words::zones().into_iter().map(|(zone, label, _)| (zone, label)).collect()
}

fn keyboards() -> Vec<(String, String)> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("XKB_CONFIG_ROOT").map(PathBuf::from).into_iter().collect();
    dirs.extend(["/run/current-system/sw/share/X11/xkb", "/usr/share/X11/xkb", "/etc/X11/xkb"].map(PathBuf::from));
    let Some(lst) = first(dirs.iter().map(|d| d.join("rules/base.lst")).collect()) else { return Vec::new() };
    let text = std::fs::read_to_string(lst).unwrap_or_default();
    let mut in_layouts = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(section) = line.strip_prefix("! ") {
            in_layouts = section.trim() == "layout";
            continue;
        }
        if in_layouts && let Some((code, name)) = line.trim().split_once(char::is_whitespace) {
            out.push((code.to_string(), name.trim().to_string()));
        }
    }
    out
}

pub fn keyboards_and_variants() -> Vec<(String, String)> {
    let mut out = keyboards();
    let mut dirs: Vec<PathBuf> = std::env::var_os("XKB_CONFIG_ROOT").map(PathBuf::from).into_iter().collect();
    dirs.extend(["/run/current-system/sw/share/X11/xkb", "/usr/share/X11/xkb", "/etc/X11/xkb"].map(PathBuf::from));
    let Some(lst) = first(dirs.iter().map(|d| d.join("rules/base.lst")).collect()) else { return out };
    let text = std::fs::read_to_string(lst).unwrap_or_default();
    let mut in_variants = false;
    for line in text.lines() {
        if let Some(section) = line.strip_prefix("! ") {
            in_variants = section.trim() == "variant";
            continue;
        }
        if in_variants && let Some((variant, rest)) = line.trim().split_once(char::is_whitespace) && let Some((layout, name)) = rest.trim().split_once(": ") {
            out.push((format!("{layout}({variant})"), name.to_string()));
        }
    }
    out
}

fn zone_of(link: &str) -> String {
    link.split_once("zoneinfo/").map(|(_, z)| z.trim_start_matches("posix/").trim_start_matches("right/").to_string()).unwrap_or_default()
}

fn value(system: &Value, key: &str) -> String {
    system.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Value in effect when system.nami doesn't set `key`, read from /etc.
fn in_effect(key: &str) -> String {
    if key == "timezone" {
        let link = std::fs::read_link("/etc/localtime").unwrap_or_default();
        return zone_of(&link.to_string_lossy());
    }
    if key == "hostname" {
        let name = |f: &str| std::fs::read_to_string(f).ok().map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        return name("/etc/hostname").or_else(|| name("/proc/sys/kernel/hostname")).unwrap_or_default();
    }
    let (file, name) = match key {
        "language" => ("/etc/locale.conf", "LANG="),
        "keyboard" => ("/etc/vconsole.conf", "KEYMAP="),
        _ => return String::new(),
    };
    std::fs::read_to_string(file).unwrap_or_default().lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().trim_matches('"').to_string()).unwrap_or_default()
}

impl Form {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        let name = cx.new(|cx| TextInput::new(cx, "e.g. laptop", "", false));
        cx.observe(&name, |_, _, cx| cx.notify()).detach();
        let lists: [(&'static str, &str, Vec<(String, String)>); 3] = [
            ("timezone", "Search for a city", zones()),
            ("language", "Search for a language", LANGUAGES.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()),
            ("keyboard", "Search for a keyboard layout", keyboards()),
        ];
        let pickers = lists
            .into_iter()
            .map(|(key, hint, options)| {
                let p = cx.new(|cx| Picker::new(cx, hint, options, ""));
                cx.subscribe(&p, move |g, _, Chosen(v): &Chosen, cx| g.edit_saying(true, json!({ "set": { "path": [key], "value": v } }), &format!("This computer's {} is changing, for everyone on it.", if key == "timezone" { "time zone" } else { key }), cx)).detach();
                (key, p)
            })
            .collect();
        let search = cx.new(|cx| {
            let mut field = TextInput::new(cx, "Search settings", "", false);
            field.small = true;
            field
        });
        cx.observe(&search, |g, search, cx| {
            if !search.read(cx).content.trim().is_empty() {
                g.page = crate::Page::Os(OsPage::Settings);
            }
            cx.notify();
        })
        .detach();
        let wifi_password = cx.new(|cx| TextInput::new(cx, "Password", "", true));
        let mut was_shown = false;
        cx.observe(&wifi_password, move |_, field, cx| {
            let shown = field.read(cx).revealed();
            if shown != was_shown {
                was_shown = shown;
                cx.notify();
            }
        })
        .detach();
        let wifi_identity = cx.new(|cx| TextInput::new(cx, "Name", "", false));
        let wifi_domain = cx.new(|cx| TextInput::new(cx, "Domain (optional), e.g. example.edu", "", false));
        cx.observe(&wifi_domain, |_, _, cx| cx.notify()).detach();
        let port = cx.new(|cx| TextInput::new(cx, "e.g. 8080", "", false));
        cx.observe(&port, |_, _, cx| cx.notify()).detach();
        let zone = cx.new(|cx| Picker::new(cx, "Search for a city", zones(), ""));
        cx.subscribe(&zone, |g, _, Chosen(z): &Chosen, cx| super::datetime::set_zone(g, z, cx)).detach();
        let another_layout = cx.new(|cx| Picker::action(cx, "Add Layout…", "Search for a keyboard layout", keyboards_and_variants()));
        cx.subscribe(&another_layout, |g, _, Chosen(layout): &Chosen, cx| super::preferences::add_layout(g, layout, cx)).detach();
        let dns = super::dns::Form::new(cx);
        Form { dns, zone, zone_seen: String::new(), tailscale_busy: false, another_layout, search, live: Default::default(), trying: None, screen_drag: None, storage_busy: None, battery_days: false, balance_dragged: None, listening: None, live_part: super::preferences::Part::Appearance, lives: Vec::new(), sliding: None, slid: None, glance: None, reading_ahead: Vec::new(), overview_picture: None, previews: Default::default(), asking: None, wifi_password, wifi_identity, wifi_domain, plugin_adding: false, wifi_joining: None, wifi_said: None, bluetooth_looking: false, bluetooth_said: None, bluetooth_asks: None, pods_pairing: None, airpods_name: cx.new(|cx| TextInput::new(cx, "Name", "", false)), capturing: None, capture: cx.focus_handle(), weather_place: cx.new(|cx| TextInput::new(cx, "City", "", false)), plugin_address: cx.new(|cx| TextInput::new(cx, "https://…", "", false)), port, port_udp: false, removing: None, name, pickers, known_name: String::new() }
    }
}

/// Doesn't overwrite a name being typed.
pub fn sync(g: &mut Shell, cx: &mut Context<Shell>) {
    let system = g.system.clone();
    for (key, p) in g.os.settings.pickers.clone() {
        let v = Some(value(&system, key)).filter(|v| !v.is_empty()).unwrap_or_else(|| in_effect(key));
        if p.read(cx).value != v {
            p.update(cx, |p, cx| p.set(&v, cx));
        }
    }
    let name = Some(value(&system, "hostname")).filter(|v| !v.is_empty()).unwrap_or_else(|| in_effect("hostname"));
    let typed = g.os.settings.name.read(cx).content.to_string();
    if name != g.os.settings.known_name && (network_name(&typed) == g.os.settings.known_name || typed.is_empty()) {
        g.os.settings.name.update(cx, |i, cx| i.set(cx, &name));
    }
    g.os.settings.known_name = name;
}

/// Lowercase letters, digits and hyphens, at most 63 characters.
fn network_name(typed: &str) -> String {
    let mut out = String::new();
    for c in typed.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if matches!(c, '\'' | '\u{2019}') {
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    out[..out.len().min(63)].trim_end_matches('-').to_string()
}

fn bad_name(typed: &str) -> Option<&'static str> {
    if typed.trim().is_empty() {
        Some("Enter a name.")
    } else if network_name(typed).is_empty() {
        Some("Use at least one letter or number.")
    } else {
        None
    }
}

/// Saved on Enter, Tab or a click elsewhere, never while typing: each save renames the
/// computer and may ask for a password.
fn save_name(g: &mut Shell, cx: &mut Context<Shell>) {
    let typed = g.os.settings.name.read(cx).content.trim().to_string();
    let name = network_name(&typed);
    if name == g.os.settings.known_name || bad_name(&typed).is_some() {
        return;
    }
    g.os.settings.known_name = name.clone();
    g.edit_saying(true, json!({ "set": { "path": ["hostname"], "value": name } }), "This computer's name is changing.", cx);
}

#[derive(Clone, Copy)]
enum To {
    Page(crate::Page),
    Part(super::preferences::Part),
    How,
}

/// Data loaded at startup (`home::early`) so it's complete on the first frame.
fn header(g: &Shell, cx: &mut Context<Shell>) -> Div {
    use gpui::{FontWeight, img};
    let host = g.system.get("hostname").and_then(|h| h.as_str()).map(String::from).or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string())).filter(|h| !h.is_empty()).unwrap_or_else(|| "This computer".into());
    let mut line = Vec::new();
    if let Some(version) = g.os.header.as_ref().and_then(|h| h.version.clone()) {
        line.push(format!("{} {version}", if crate::look::on_namios() { "namiOS" } else { "nami" }));
    }
    if let Some((free, _)) = g.os.space {
        line.push(format!("{} available", super::home::gb(free)));
    }
    if let Some(h) = &g.os.header {
        let twelve = super::datetime::twelve_hour(g.user["namios"]["bar"]["clock"].as_str());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        line.push(super::home::backed_up(h, twelve, now));
    }
    let picture = match g.os.settings.overview_picture.as_ref().map(|(_, p)| p.clone()) {
        Some(p) => img(p).w(px(88.)).h(px(56.)).rounded(px(crate::look::shape::ROW)).flex_none().into_any_element(),
        None => div().w(px(88.)).h(px(56.)).rounded(px(crate::look::shape::ROW)).bg(color::push()).flex().flex_none().items_center().justify_center().child(crate::icons::glyph("computer", 24., color::faint())).into_any_element(),
    };
    let row = div()
        .id("general-header")
        .flex()
        .items_center()
        .gap(px(14.))
        .p(px(12.))
        .rounded(px(crate::look::shape::CARD))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.bg(color::hover_pill()))
        .role(gpui::Role::Button)
        .aria_label(format!("{host}: About"))
        .stop(cx).on_click(cx.listener(|g, _, window, cx| g.go(crate::Page::Os(OsPage::Computer), window, cx)))
        .child(picture)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(div().text_size(px(text::HEADLINE)).font_weight(FontWeight::SEMIBOLD).truncate().child(crate::tip::cut(host)))
                .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).truncate().child(line.join(" · "))),
        )
        .child(crate::ui::chevron(""));
    super::preferences::card("", vec![div().child(row)])
}

fn notes(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let mut said: Vec<(&'static str, &'static str, String, To)> = Vec::new();
    if let Some(n) = g.os.header.as_ref().map(|h| h.problems).filter(|n| *n > 0) {
        said.push(("general-check", "report", format!("The last system check found {n} problem{}", if n == 1 { "" } else { "s" }), To::Page(crate::Page::Os(OsPage::Computer))));
    }
    if let Some((free, _)) = g.os.space.filter(|(free, all)| *free * 10 < *all) {
        said.push(("general-full", "disk", format!("Storage is almost full: {} available", super::home::gb(free)), To::Part(super::preferences::Part::Storage)));
    }
    if said.is_empty() {
        return None;
    }
    let n = said.len();
    Some(super::preferences::card("", said.into_iter().enumerate().map(|(i, (id, icon, text, to))| {
        div().child(
            crate::ui::link_row(id, i + 1 == n)
                .justify_start()
                .role(gpui::Role::Button)
                .stop(cx).on_click(cx.listener(move |g, _, window, cx| match to {
                    To::Page(page) => g.go(page, window, cx),
                    To::Part(part) => super::preferences::open(g, part, cx),
                    To::How => crate::namios::welcome::open_with(&["--welcome", "--how"]),
                }))
                .child(crate::icons::glyph(icon, 16., color::muted()))
                .child(div().flex_1().min_w_0().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(text))
                .child(crate::ui::chevron("")),
        )
    }).collect()))
}

/// Admin-only rows stay greyed out until the page is unlocked.
pub fn computer(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    use super::preferences::{Part, card, row};
    let may = g.may_change();
    let waiting = g.updates.count();
    let updates_hint = if waiting > 0 { format!("{waiting} available") } else { "Keep this computer and its apps up to date".to_string() };
    let last = g.history.as_ref().and_then(|h| h.as_ref().ok()).and_then(|h| h.first().cloned()).filter(|s| !s.date.is_empty());
    let history_hint = match last {
        Some(step) => format!("Last change: {}, {}", crate::pages::history::summary(&step, |a| g.app_name(a)), step.when()),
        None => "Changes to this computer, and undoing them".into(),
    };
    let lines: Vec<(&'static str, &'static str, &'static str, String, To, bool)> = vec![
        ("general-about", "cpu", "About", "Hardware, version and status".into(), To::Page(crate::Page::Os(OsPage::Computer)), true),
        ("general-updates", "updates", "Updates", updates_hint, To::Page(crate::Page::Updates), true),
        ("general-storage", "disk", "Storage", "See what uses disk space and free some up".into(), To::Part(Part::Storage), true),
        ("general-backups", "backups", "Backups", if g.user["namios"]["backups"]["on"].as_bool() == Some(false) { "Backups are off".into() } else { "Back up your files every hour".into() }, To::Page(crate::Page::Os(OsPage::Backups)), true),
        ("general-history", "history", "History", history_hint, To::Page(crate::Page::History), true),
        ("general-transfer", "folder", "Transfer Your Files", "Copy your files from another computer's disk".into(), To::Page(crate::Page::Os(OsPage::Moving)), true),
        ("general-datetime", "clock", "Date & Time", "Time zone and menu bar clock".into(), To::Part(Part::DateTime), true),
        ("general-startup", "startup", "Startup Apps", "Apps that open when you log in".into(), To::Part(Part::Startup), true),
        ("general-default-apps", "default-apps", "Default Apps", "Apps for web pages, mail, pictures and more".into(), To::Part(Part::DefaultApps), true),
        ("general-sharing", "screen-share", "Sharing", "Receive files nearby and share this screen".into(), To::Part(Part::Sharing), true),
        ("general-how", "file", "How namiOS Works", "Your setup is a few files that Settings writes for you".into(), To::How, true),
    ];
    // Date & Time, Startup, Default Apps and Sharing only exist on namiOS's desktop.
    let lines: Vec<_> = lines.into_iter().filter(|l| !matches!(l.4, To::Part(Part::DateTime | Part::Startup | Part::DefaultApps | Part::Sharing)) || super::setup::windows_switch().is_some()).collect();
    let n = lines.len();
    let links = lines.into_iter().enumerate().map(|(i, (id, icon, label, hint, to, may))| {
        div().child(
            crate::look::group_row(i + 1 == n)
                .id(id)
                .justify_start()
                .when(may, |d| d.cursor_pointer().press_row().hover(|s| s.bg(color::hover_pill())))
                .role(gpui::Role::Button)
                .aria_label(label)
                .when(may, |d| {
                    d.stop(cx).on_click(cx.listener(move |g, _, window, cx| match to {
                        To::Page(page) => g.go(page, window, cx),
                        To::Part(part) => super::preferences::open(g, part, cx),
                        To::How => crate::namios::welcome::open_with(&["--welcome", "--how"]),
                    }))
                })
                .child(crate::icons::glyph(icon, 16., if may { color::muted() } else { color::faint() }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(text::BODY)).when(!may, |d| d.text_color(rgb(color::faint()))).child(label))
                        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(if may { hint } else { "Requires an administrator".to_string() })),
                )
                .when(id == "general-updates" && waiting > 0, |d| d.child(crate::ui::badge(waiting)))
                .child(crate::ui::chevron("")),
        )
    }).collect();
    let mut page = div().flex().flex_col().gap(px(18.)).child(header(g, cx)).children(notes(g, cx)).child(card("", links)).children(super::lock_row(g, "general-unlock", cx));
    let typed = g.os.settings.name.read(cx).content.trim().to_string();
    let pick = |key: &str| g.os.settings.pickers.iter().find(|(k, _)| *k == key).map(|(_, p)| p.clone().into_any_element());
    let name_hint = bad_name(&typed).map(String::from).unwrap_or_else(|| format!("Other devices on the network see it as {}.local.", network_name(&typed)));
    let mut rows: Vec<(&str, &str, gpui::AnyElement)> = vec![("Name", &name_hint, div()
        .id("computer-name")
        .w(px(260.))
        .on_key_down(cx.listener(|g, e: &gpui::KeyDownEvent, _, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | "kp_enter" | "tab") {
                save_name(g, cx);
            }
        }))
        .on_mouse_down_out(cx.listener(|g, _, _, cx| save_name(g, cx)))
        .child(g.os.settings.name.clone())
        .into_any_element())];
    let zone_here = super::setup::windows_switch().is_none();
    for (key, label, about) in [
        ("timezone", "Time zone", "Used for the clock."),
        ("language", "Language", "Used for menus, dates and numbers."),
        ("keyboard", "Keyboard", "Also used at the login screen."),
    ] {
        if key == "timezone" && !zone_here {
            continue;
        }
        if let Some(p) = pick(key) {
            rows.push((label, about, p));
        }
    }
    let n = rows.len();
    page = page.child(super::locked(!may, card("Shared by All Users", rows.into_iter().enumerate().map(|(i, (label, hint, control))| row(label, hint, control, i + 1 == n)).collect())));
    page
}

#[cfg(test)]
mod tests {

    #[test]
    fn any_name_typed_makes_a_network_name() {
        assert_eq!(super::network_name("Ada's Laptop"), "adas-laptop");
        assert_eq!(super::network_name("  Work PC #2 "), "work-pc-2");
        assert_eq!(super::network_name("ada-laptop"), "ada-laptop");
        assert_eq!(super::network_name("Ada\u{2019}s Mac"), "adas-mac");
        assert_eq!(super::network_name("--"), "");
        assert_eq!(super::network_name(&"a".repeat(80)).len(), 63);
        assert!(super::bad_name("Ada's Laptop").is_none());
        assert_eq!(super::bad_name("  "), Some("Enter a name."));
        assert_eq!(super::bad_name("!!"), Some("Use at least one letter or number."));
    }

    use super::*;

    #[test]
    fn the_time_zone_in_effect_is_where_localtime_points() {
        assert_eq!(zone_of("../usr/share/zoneinfo/Europe/Copenhagen"), "Europe/Copenhagen");
        assert_eq!(zone_of("/usr/share/zoneinfo/posix/America/New_York"), "America/New_York");
        assert_eq!(zone_of("/etc/zoneinfo/UTC"), "UTC");
        assert_eq!(zone_of(""), "");
    }

    #[test]
    fn time_zones_say_their_city_and_country() {
        let tab = "# comment\nDK\t+5540+01235\tEurope/Copenhagen\nUS\t+404251-0740023\tAmerica/New_York\tEastern (most areas)\nAR\t-3436-05827\tAmerica/Argentina/Buenos_Aires\nDE,DK\t+5230+01322\tEurope/Berlin\nXX\t+0\tEtc/Nowhere\n";
        let countries = "# ISO 3166\nAR\tArgentina\nDE\tGermany\nDK\tDenmark\nUS\tUnited States\n";
        let z: Vec<(String, String)> = crate::setup_words::zone_options(tab, countries).into_iter().map(|(z, l, _)| (z, l)).collect();
        let label = |v: &str| z.iter().find(|(z, _)| z == v).map(|(_, l)| l.as_str());
        assert_eq!(label("Europe/Copenhagen"), Some("Copenhagen, Denmark"));
        assert_eq!(label("America/New_York"), Some("New York, United States"));
        assert_eq!(label("America/Argentina/Buenos_Aires"), Some("Buenos Aires, Argentina"));
        assert_eq!(label("Europe/Berlin"), Some("Berlin, Germany"));
        assert_eq!(label("Etc/Nowhere"), Some("Nowhere"));
        assert_eq!(label("UTC"), Some("UTC"));
        assert_eq!(z.first().map(|(_, l)| l.as_str()), Some("Berlin, Germany"));
    }
}
