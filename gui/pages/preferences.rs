//! Settings' category pages and search. Desktop settings live under `namios:` in
//! user.nami, which the desktop watches.

use crate::namios::OsPage;
use crate::look::Type as _;
use crate::tip::Tip;
use gpui::prelude::*;
use crate::look::Press;
use gpui::{AnyElement, Bounds, Context, DispatchPhase, Div, ElementId, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Stateful, canvas, div, rgb};
use crate::look::px;
use serde_json::{Value, json};

use super::setup;
pub(super) use crate::ui::{said_switch, setting_card as card, setting_row as row, switch};
use crate::icons::glyph;
use crate::look::Stop;
use crate::look::text;
use crate::ui::{color, pill};
use crate::{Page, Shell};
// Also used by the launcher.
pub use crate::settings_index::{ELSEWHERE, Kind, PARTS, Part, SETTINGS, Setting, named};
use crate::settings_index::{ACCENTS, GLASS, GLASS_IN_APPS};


/// Battery & Power is "Power" without a battery.
pub fn label_of(part: Part) -> &'static str {
    // What's left of it with another package's shell.
    if part == Part::Dock && crate::namios::shared::roles::others_shell().is_some() {
        return "Windows";
    }
    if part == Part::Power && !has_battery() {
        return "Power";
    }
    PARTS.iter().find(|p| p.0 == part).map_or("", |p| p.1)
}

/// A word from Settings, or kelvin from Control Center's slider.
const WARMTH: &[&str] = &["namios", "night", "warmth"];

const EFFECT: &[&str] = &["namios", "appearance", "wallpaper-effect"];

fn warmth_word(said: &str) -> &str {
    match said.parse::<u32>() {
        Ok(k) if k >= 4100 => "slight",
        Ok(k) if k >= 3350 => "medium",
        Ok(_) => "warm",
        Err(_) => said,
    }
}

/// A word, or icon pixels when set by dragging the Dock's divider.
const DOCK_SIZE: &[&str] = &["namios", "dock", "size"];
const DOCK_ON: &[&str] = &["namios", "dock", "on"];

fn dock_size_word(said: &str) -> &str {
    let Ok(pixels) = said.trim().parse::<f32>() else { return said };
    // small 36, medium 44, large 56; halfway rounds down.
    match pixels {
        p if p <= 40. => "small",
        p if p <= 50. => "medium",
        _ => "large",
    }
}



const PAGES: &[(Page, &str, &str)] = &[
    (Page::Discover, "Apps", "get apps app store install download programs software store shop find new tools applications"),
    (Page::Installed, "Apps › Installed", "installed apps updates remove uninstall programs software mine yours me user"),
    (Page::YourSetup, "Your Setup", "settings files dotfiles shell variables aliases env gitconfig keep"),
    (Page::Projects, "Projects", "code development folder"),
    (Page::Sync, "Sync", "files other computer syncthing"),
    (Page::Os(OsPage::Computer), "About This Computer", "hardware disk storage space version"),
    (Page::Apps, "Apps › Installed › Everyone", "system apps everyone all users install remove programs software computer"),
    (Page::Os(OsPage::People), "People", "users accounts password login children parental"),
    (Page::Updates, "Updates", "software upgrade new version automatic install daily security"),
    (Page::Os(OsPage::Backups), "Backups", "restore save copy time machine go back earlier version"),
    (Page::History, "History", "undo go back earlier version"),
    (Page::Os(OsPage::Moving), "Transfer Your Files", "move copy migrate old computer import windows mac disk"),
    (Page::Report, "Report a Problem", "bug feedback help support issue send"),
];

/// nami-desktop applies them to the system.
const KINDS: &[(&str, &str, &str)] = &[
    ("browser", "Web browser", "x-scheme-handler/https"),
    ("mail", "Mail", "x-scheme-handler/mailto"),
    ("files", "Folders", "inode/directory"),
    ("text", "Text files", "text/plain"),
    ("images", "Pictures", "image/png"),
    ("video", "Videos", "video/mp4"),
    ("music", "Music", "audio/mpeg"),
    ("pdf", "PDFs", "application/pdf"),
];

/// Its line from the file shows under it after a change or on right-click.
fn setting_row(g: &Shell, s: &'static Setting, hint: &str, last: bool, cx: &mut Context<Shell>) -> Div {
    let line = crate::file_lines::under_row(g, s.path, cx);
    let r = crate::pages::locked(dimmed(&g.user, s), row(s.label, hint, control(g, s, cx), last || line.is_some()));
    div()
        .flex()
        .flex_col()
        .when(!last && line.is_some(), |d| d.border_b_1().border_color(color::hairline()))
        .on_mouse_down(MouseButton::Right, cx.listener(move |_, e: &gpui::MouseDownEvent, window, cx| {
            use crate::menu::Entry;
            const SHOW: i32 = 1;
            const COPY: i32 = 2;
            let me = cx.entity().downgrade();
            let anchor = gpui::Bounds::new(e.position, gpui::size(gpui::px(1.), gpui::px(1.)));
            let entries = vec![Entry::new(SHOW, "Show Line in File"), Entry::new(COPY, "Copy Line")];
            crate::menu::open(window.window_handle(), anchor, crate::menu::Place::Below, entries, std::rc::Rc::new(move |chosen, cx| {
                let _ = me.update(cx, |this, cx| {
                    let said = crate::file_lines::for_setting(this, s.path);
                    match chosen {
                        SHOW => this.said_file = said,
                        COPY => {
                            if let Some(said) = said {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(said.what.clone()));
                            }
                        }
                        _ => {}
                    }
                    cx.notify();
                });
            }), cx);
        }))
        .child(r)
        .children(line)
}

pub fn has_row(g: &Shell, path: &[String], cx: &gpui::App) -> bool {
    let searching = !g.os.settings.search.read(cx).content.trim().is_empty();
    SETTINGS.iter().any(|s| (searching || s.part == g.os.settings_part) && s.path.iter().copied().eq(path.iter().map(String::as_str)))
}

/// (`namios.appearance.glass`, medium): (Frosted glass, Medium).
pub fn in_words(path: &[String], value: &str) -> Option<(&'static str, String)> {
    let s = SETTINGS.iter().find(|s| s.path.iter().copied().eq(path.iter().map(String::as_str)))?;
    let said = match &s.kind {
        Kind::Choice(choices, _) => choices.iter().find(|(v, _)| *v == value).map(|(_, l)| l.to_string()),
        Kind::Step(_, _, suffix) => Some(format!("{value}{suffix}")),
        Kind::Switch(_) => match value {
            "true" => Some("on".into()),
            "false" => Some("off".into()),
            _ => None,
        },
        Kind::Flag(on, _) => Some(if value == *on { "on" } else { "off" }.into()),
        Kind::Slider(..) => Some(value.replace('-', " ")),
    };
    Some((s.label, said.unwrap_or_else(|| value.to_string())))
}

/// From the keyboard, the first item is highlighted.
pub(super) fn choice_popup(id: String, label: &str, choices: Vec<(String, String)>, current: &str, chose: impl Fn(&mut Shell, String, &mut Context<Shell>) + 'static, cx: &mut Context<Shell>) -> Stateful<Div> {
    use crate::menu::{Entry, Place};
    let picked = choices.iter().find(|(v, _)| v == current).map_or_else(|| current.to_string(), |(_, l)| l.clone());
    let entries: Vec<Entry> = choices.iter().enumerate().map(|(i, (v, l))| Entry::new(i as i32, l.clone()).ticked(v == current)).collect();
    let values: Vec<String> = choices.into_iter().map(|(v, _)| v).collect();
    let chose: std::rc::Rc<dyn Fn(&mut Shell, String, &mut Context<Shell>)> = std::rc::Rc::new(chose);
    let key = id.clone();
    let open = std::rc::Rc::new(move |at: gpui::Point<Pixels>, keys: bool, window: &mut gpui::Window, cx: &mut Context<Shell>| {
        let (me, values, chose) = (cx.entity().downgrade(), values.clone(), chose.clone());
        let chosen = std::rc::Rc::new(move |i: i32, cx: &mut gpui::App| {
            let Some(value) = values.get(i as usize).cloned() else { return };
            let chose = chose.clone();
            let _ = me.update(cx, move |this, cx| chose(this, value, cx));
        });
        let anchor = crate::ui::popup_at(&key, at);
        if keys {
            crate::menu::open_by_keys(window.window_handle(), anchor, Place::Below, entries.clone(), chosen, cx);
        } else {
            crate::menu::open(window.window_handle(), anchor, Place::Below, entries.clone(), chosen, cx);
        }
    });
    let by_keys = open.clone();
    crate::ui::popup(id, picked.clone())
        .role(gpui::Role::ComboBox)
        .aria_label(label.to_string())
        .aria_value(picked)
        .stop(cx)
        // From the keyboard, it opens on press.
        .on_mouse_down(MouseButton::Left, cx.listener(move |_, e: &MouseDownEvent, window, cx| open(e.position, false, window, cx)))
        .on_click(cx.listener(move |_, e: &gpui::ClickEvent, window, cx| {
            if e.is_keyboard() {
                by_keys(e.position(), true, window, cx);
            }
        }))
}
fn tell_airpods(args: Vec<String>) {
    crate::bounded::go(std::process::Command::new("nami-desktop").arg("airpods").args(args));
}

fn airpods_card(g: &Shell, p: &crate::pods::Pods, cx: &mut Context<Shell>) -> Div {
    let kind = p.kind();
    let address = p.address.clone();
    let mut rows = vec![airpods_header(p)];
    let modes = crate::pods::noise_of(&kind, p.noise);
    if p.connected && !modes.is_empty() {
        let segments = crate::look::segments().children(modes.iter().map(|mode| {
            let (mode, address) = (*mode, address.clone());
            let on = p.noise == Some(mode);
            crate::look::segment(ElementId::Name(format!("noise-{address}-{}", mode.word()).into()), mode.said(), on)
                .role(gpui::Role::RadioButton)
                .aria_label(format!("Noise control: {}", mode.said()))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .stop(cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    tell_airpods(vec!["noise".into(), mode.word().into(), address.clone()]);
                    if let Some(p) = this.os.settings.live.airpods.iter_mut().find(|p| p.address == address) {
                        p.noise = Some(mode);
                    }
                    cx.notify();
                }))
        }));
        rows.push(row("Noise control", "", segments.into_any_element(), false));
    }
    if p.connected && kind.conversation {
        let on = p.conversation.unwrap_or(true);
        let target = address.clone();
        let toggle = said_switch(switch(ElementId::Name(format!("conversation-{address}").into()), on), "Lower Volume When You Speak", on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
            tell_airpods(vec!["conversation".into(), (if on { "off" } else { "on" }).into(), target.clone()]);
            if let Some(p) = this.os.settings.live.airpods.iter_mut().find(|p| p.address == target) {
                p.conversation = Some(!on);
            }
            cx.notify();
        }));
        rows.push(row("Lower Volume When You Speak", "Media turns back up when you stop talking.", toggle.into_any_element(), false));
    }
    rows.extend(SETTINGS.iter().filter(|s| s.part == Part::Bluetooth && s.card == "AirPods").map(|s| setting_row(g, s, s.hint, false, cx)));
    let field = g.os.settings.airpods_name.clone();
    let target = address.clone();
    let rename = pill(ElementId::Name(format!("airpods-rename-{address}").into()), "Rename", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
        let name = this.os.settings.airpods_name.read(cx).content.trim().to_string();
        if !name.is_empty() {
            tell_airpods(vec!["rename".into(), target.clone(), name.clone()]);
            if let Some(p) = this.os.settings.live.airpods.iter_mut().find(|p| p.address == target) {
                p.name = name;
            }
            this.os.settings.airpods_name.update(cx, |f, cx| f.set(cx, ""));
            cx.notify();
        }
    }));
    rows.push(row("Name", "Your other devices also see this name.", div().flex().items_center().gap(px(8.)).child(div().w(px(180.)).child(field)).child(rename).into_any_element(), false));
    let (gone, gone_name) = (address.clone(), p.name.clone());
    let remove = pill(ElementId::Name(format!("airpods-remove-{address}").into()), "Forget", false).stop(cx).on_click(cx.listener(move |_, _, _, cx| {
        ask_bluetooth(format!("timeout 10 bluetoothctl remove {gone}"), format!("Couldn't forget {gone_name}."), cx);
    }));
    rows.push(row("Forget these AirPods", "To pair again, press and hold the button on the back of the case.", remove.into_any_element(), true));
    card(&p.name, rows)
}

/// One battery ring for both buds while equal, plus the case once known.
fn airpods_header(p: &crate::pods::Pods) -> Div {
    use crate::pods::Buds;
    use crate::pods_art::{Ink, Part, picture, ring};
    let kind = p.kind();
    let column = |part: Part, charge: Option<crate::pods::Charge>, name: &str, tall: f32| {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(div().h(px(72.)).flex().items_end().child(picture(&kind, part, tall, color::text(), charge.filter(|c| c.charging && part == Part::Case).map(|_| color::good()))))
            .when(p.connected, |d| {
                d.child(ring(charge, 30., 1., Ink::bar()))
                    .child(div().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(charge.map_or("–".to_string(), |c| format!("{}%", c.percent))))
                    .when(!name.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(name.to_string())))
            })
    };
    let case_tall = if crate::pods_art::look(&kind) == crate::pods_art::Look::Stem { 66. } else { 56. };
    let mut parts: Vec<Div> = match (p.single, crate::pods::buds(p.left, p.right)) {
        (Some(c), _) => vec![column(Part::Left, Some(c), "", 70.)],
        (None, Buds::Together(c)) => vec![column(Part::Left, Some(c), "", 72.)],
        (None, Buds::Apart { left, right }) if p.connected && (left.is_some() || right.is_some()) => {
            [(Part::Left, left, "Left"), (Part::Right, right, "Right")].into_iter().filter(|(_, c, _)| c.is_some()).map(|(part, c, name)| column(part, c, name, 72.)).collect()
        }
        (None, Buds::Apart { .. }) => vec![column(Part::Left, None, "", 72.), column(Part::Right, None, "", 72.)],
    };
    if p.connected && kind.shape != crate::pods::Shape::OverEar {
        parts.extend(p.case.map(|c| column(Part::Case, Some(c), "", case_tall)));
    }
    let gap = if parts.len() <= 2 { 44. } else { 26. };
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(14.))
        .py(px(22.))
        .px(px(crate::look::shape::MODULE_INSET))
        .border_b_1()
        .border_color(color::hairline())
        .child(div().flex().items_start().justify_center().gap(px(gap)).children(parts))
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(div().text_size(px(text::DIALOG)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child(p.name.clone()))
                .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(if p.connected { kind.name.to_string() } else { format!("{} · Not Connected", kind.name) })),
        )
}

/// Pair has nami-desktop pair over classic Bluetooth while the case button is held; the
/// advertising address itself can't be paired with.
fn nearby_airpods(p: &super::nearby::Pods, pairing: bool, cx: &mut Context<Shell>) -> Div {
    let kind = crate::pods::model(p.ad.model);
    let said = crate::pods::Pods { left: p.ad.left, right: p.ad.right, case: p.ad.case, ..crate::pods::Pods::default() };
    let battery = crate::pods::battery_said(&said);
    let hint = if pairing { "Open the case, then press and hold the button on the back until the light flashes white.".to_string() } else { battery };
    let press = pill(ElementId::Name(format!("bt-airpods-{:04x}", p.ad.model).into()), if pairing { "Pairing…" } else { "Pair" }, pairing).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
        if this.os.settings.pods_pairing.is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(65)) {
            this.os.settings.bluetooth_said = None;
            this.os.settings.pods_pairing = Some(std::time::Instant::now());
            tell_airpods(vec!["pair".into()]);
            cx.notify();
        }
    }));
    let picture = div().w(px(40.)).h(px(40.)).flex_none().flex().items_center().justify_center().child(crate::pods_art::picture(&kind, crate::pods_art::Part::Left, 30., color::text(), None));
    crate::look::group_row(false)
        .child(picture)
        .child(div().flex().flex_col().flex_1().min_w_0().child(div().text_size(px(text::BODY)).truncate().child(kind.name)).when(!hint.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(hint))))
        .child(div().flex_none().child(press))
}

fn at<'a>(user: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(user, |v, key| &v[*key])
}

/// `'100'` (as Settings writes it) and `100` (hand-written) are the same.
fn as_text(now: &Value) -> Option<String> {
    now.as_str().map(str::to_string).or_else(|| now.as_i64().map(|n| n.to_string())).or_else(|| now.as_f64().map(|n| n.to_string()))
}

/// Control Center as it's arranged, in miniature, and the button that edits it in place.
fn control_center(g: &Shell, cx: &mut Context<Shell>) -> Div {
    use crate::control_tiles::{self, Band, Cell, Size};
    let on = crate::settings_index::components_on(&g.user["namios"]);
    let components: Vec<_> = g.os.settings.live.components.iter().filter(|c| c.on(&on) && c.program.as_ref().is_some_and(|p| p.tile.is_some())).collect();
    let ids: Vec<String> = components.iter().map(|c| c.id.clone()).collect();
    let tiles = control_tiles::named(&control_tiles::read(at(&g.user, &["namios", "controls"])), &ids);
    let all_ours = tiles == control_tiles::named(&control_tiles::start(), &ids);
    let drawn: Vec<(&str, Size, bool)> = tiles.iter().filter_map(|t| match control_tiles::ours_of(&t.name) {
        // (In namiOS's own list they're there for the computers that have them.)
        Some(o) if all_ours && control_tiles::comes_and_goes(o.word) => None,
        Some(o) => Some((o.icon, t.size_or(o.sizes[0]), ["wifi", "bluetooth", "receiving"].contains(&o.word))),
        None => components.iter().find(|c| c.id == t.name).map(|c| (c.icon(), t.size_or(c.program.as_ref().and_then(|p| p.tile).unwrap_or(Size::Small)), false)),
    }).collect();
    const HIGH: f32 = 16.;
    const GAP: f32 = 4.;
    let piece = |high: f32| div().h(px(high)).w_full().flex().flex_none().items_center().px(px(4.)).rounded(px(5.)).bg(color::module());
    let knob = |i: usize| glyph(drawn[i].0, 9., color::text());
    let cell = |c: &Cell| match c {
        Cell::One(i) => piece(HIGH).child(knob(*i)),
        Cell::Shared(three) => piece(2. * HIGH + GAP).flex_col().items_start().justify_center().gap(px(2.)).children(three.map(knob)),
    };
    let bands = control_tiles::bands(&drawn.iter().map(|d| (d.1, d.2)).collect::<Vec<_>>());
    let small = div().flex_none().w(px(132.)).max_h(px(190.)).overflow_hidden().p(px(6.)).flex().flex_col().gap(px(GAP)).rounded(px(10.)).border_1().border_color(color::hairline()).bg(rgb(color::controls_ground())).children(bands.iter().map(|b| match b {
        Band::Wide(i) => piece(if drawn[*i].1 == Size::Large { 2. * HIGH + GAP } else { HIGH }).child(knob(*i)),
        Band::Columns(two) => div().flex().flex_none().gap(px(GAP)).children(two.iter().map(|cells| div().flex_1().flex().flex_col().gap(px(GAP)).children(cells.iter().map(cell)))),
    }));
    let edit = pill("controls-edit".into(), "Edit Controls…", false).stop(cx).on_click(cx.listener(|_, _, _, _| super::component::tell_desktop("controls edit\n".into())));
    let shown = div().flex().items_center().justify_between().gap(px(16.)).p(px(16.)).child(small).child(edit);
    card("Control Center", vec![shown])
}

fn gesture_rows(g: &Shell, cx: &mut Context<Shell>) -> Vec<Div> {
    // Never the card's last row: the gesture summary follows.
    SETTINGS.iter().filter(|s| s.card == "Trackpad Gestures").map(|s| setting_row(g, s, s.hint, false, cx)).collect()
}

/// What each swipe does in the current window mode, as configured.
fn trackpad_gestures(user: &Value) -> Vec<(&'static str, String)> {
    trackpad_gestures_in(user, crate::look::windows_mode())
}

fn trackpad_gestures_in(user: &Value, mode: &str) -> Vec<(&'static str, String)> {
    let word = |key: &str| at(user, &["namios", "trackpad", key]).as_str().map(str::to_string);
    let fingers = crate::settings_index::trackpad_swipes(word("swipe-workspaces").as_deref(), word("mission-control").as_deref(), at(user, &["namios", "trackpad", "three-finger-drag"]).as_bool() == Some(true));
    let floating = mode == "floating";
    let way = match mode {
        "floating" => "Floating",
        "tiling" => "Tiling",
        _ => "Scrolling",
    };
    let swipe = |n: u8, how: &'static str| match (n, how) {
        (3, "sideways") => "Three fingers, left or right",
        (3, "up") => "Three fingers, up",
        (3, _) => "Three fingers, up or down",
        (_, "sideways") => "Four fingers, left or right",
        (_, "up") => "Four fingers, up",
        _ => "Four fingers, up or down",
    };
    let mut said = Vec::new();
    if let Some(n) = fingers.workspaces_in(floating) {
        said.push((swipe(n, if floating { "sideways" } else { "updown" }), format!("Move between workspaces, with {way} windows.")));
    }
    for n in fingers.overview_in(floating) {
        said.push((swipe(n, "up"), format!("All Windows, with {way} windows. Swipe down to go back.")));
    }
    if fingers.overview.is_some() && fingers.overview_in(floating).is_empty() {
        let why = if fingers.drag { "while three-finger drag is on" } else { "while workspaces use the same fingers" };
        said.push(("All Windows", format!("No swipe with {way} windows {why}. Use the keyboard or a hot corner.")));
    }
    if let Some(n) = fingers.columns_in(floating) {
        said.push((swipe(n, "sideways"), format!("Move between windows in the row, with {way} windows.")));
    }
    said.push(("Two fingers, any way", "Scroll.".to_string()));
    said
}

/// Dimmed when what it depends on is off; its value is kept.
fn dimmed(user: &Value, s: &Setting) -> bool {
    let no_frost = || !crate::look::Glass::chosen(at(user, GLASS).as_str(), at(user, &["namios", "appearance", "blur"]).as_str()).on();
    (s.part == Part::Dock && s.card == "Dock" && s.path != DOCK_ON && !at(user, DOCK_ON).as_bool().unwrap_or(false)) || (s.path == GLASS_IN_APPS && no_frost())
}

/// Ignored while dimmed, keyboard input included.
fn set(this: &mut Shell, s: &'static Setting, value: Value, cx: &mut Context<Shell>) {
    if !dimmed(&this.user, s) {
        setup::set_now(this, json!(s.path), value, cx);
    }
}

fn control(g: &Shell, s: &'static Setting, cx: &mut Context<Shell>) -> AnyElement {
    let now = at(&g.user, s.path);
    let name = format!("{}-{}", s.path.join("."), s.card);
    match &s.kind {
        Kind::Switch(default) => {
            // Defaults to on in Mac key mode until set.
            let default = if s.path == ACCENTS { at(&g.user, &["namios", "keyboard", "keys"]).as_str() == Some("mac") } else { *default };
            let on = now.as_bool().unwrap_or(default);
            said_switch(switch(ElementId::Name(name.into()), on), s.label, on)
                .stop(cx).on_click(cx.listener(move |this, _, _, cx| set(this, s, json!(!on), cx)))
                .into_any_element()
        }
        Kind::Flag(on_word, off_word) => {
            let on = now.as_str() == Some(on_word);
            said_switch(switch(ElementId::Name(name.into()), on), s.label, on)
                .stop(cx).on_click(cx.listener(move |this, _, _, cx| set(this, s, json!(if on { off_word } else { on_word }), cx)))
                .into_any_element()
        }
        Kind::Choice(choices, default) => {
            let current = as_text(now).unwrap_or_else(|| (*default).to_string());
            let current = if s.path == GLASS { crate::look::Glass::chosen(now.as_str(), at(&g.user, &["namios", "appearance", "blur"]).as_str()).word().to_string() } else { current };
            let current = if s.path == WARMTH { warmth_word(&current).to_string() } else { current };
            let current = if s.path == DOCK_SIZE { dock_size_word(&current).to_string() } else { current };
            if s.path == EFFECT {
                let wall = overview_wallpaper();
                let picture = |value: &str| g.os.settings.previews.get(&crate::wall::with_effect(&wall, Some(value))).cloned();
                return super::choice_art::pictured(&name, s.label, choices, &current, picture, move |this, value, cx| set(this, s, json!(value), cx), cx).into_any_element();
            }
            if let Some(art) = super::choice_art::art_for(s.path) {
                return super::choice_art::tiles(&name, s.label, art, choices, &current, move |this, value, cx| set(this, s, json!(value), cx), cx).into_any_element();
            }
            if !fits_segments(choices) {
                let choices = choices.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
                return choice_popup(format!("{name}-choice"), s.label, choices, &current, move |this, value, cx| set(this, s, json!(value), cx), cx).into_any_element();
            }
            crate::look::segments()
                .children(choices.iter().map(|(value, label)| {
                    let value = *value;
                    crate::look::segment(ElementId::Name(format!("{name}-{value}").into()), *label, current == value)
                        .role(gpui::Role::RadioButton)
                        .aria_label(format!("{}: {label}", s.label))
                        .aria_toggled(if current == value { gpui::Toggled::True } else { gpui::Toggled::False })
                        .stop(cx).on_click(cx.listener(move |this, _, _, cx| set(this, s, json!(value), cx)))
                }))
                .into_any_element()
        }
        Kind::Slider(stops, default, ends) => stops_slider(g, s, &name, stops, as_text(now).as_deref().unwrap_or(default), *ends, cx),
        Kind::Step(values, default, suffix) => {
            let current = as_text(now).unwrap_or_else(|| (*default).to_string());
            let at_now = values.iter().position(|v| *v == current).unwrap_or(0);
            let arrow = |id: String, icon: &str, to: usize, cx: &mut Context<Shell>| {
                div()
                    .id(ElementId::Name(id.into()))
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .press_row()
                    .bg(color::push())
                    .hover(|s| s.bg(color::round_off()))
                    .stop(cx)
                    .tip(if icon == "back" { "Previous" } else { "Next" })
                    .on_click(cx.listener(move |this, _, _, cx| set(this, s, json!(values[to]), cx)))
                    .child(glyph(icon, 14., color::text()))
            };
            let n = values.len();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(arrow(format!("{name}-less"), "back", (at_now + n - 1) % n, cx))
                .child(div().w(px(52.)).flex().justify_center().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(format!("{current}{suffix}")))
                .child(arrow(format!("{name}-more"), "chevron", (at_now + 1) % n, cx))
                .into_any_element()
        }
    }
}

/// The knob is square: its centre travels from half a knob in to half a knob short of the end.
fn stop_at(bounds: Bounds<Pixels>, x: Pixels, n: usize) -> usize {
    let (left, width, knob) = (f32::from(bounds.left()), f32::from(bounds.size.width), f32::from(px(crate::ui::KNOB)));
    let along = ((f32::from(x) - left - knob / 2.) / (width - knob).max(1.)).clamp(0., 1.);
    (along * (n - 1) as f32).round() as usize
}

/// Click, drag and arrow keys snap to stops.
fn stops_slider(g: &Shell, s: &'static Setting, name: &str, stops: &'static [&'static str], current: &str, (low, high): (&'static str, &'static str), cx: &mut Context<Shell>) -> AnyElement {
    use crate::ui::{KNOB, LINE, TRACK, TRACK_LONG};
    let n = stops.len();
    let at_now = stops.iter().position(|v| *v == current).unwrap_or(n / 2);
    let travel = TRACK_LONG - KNOB;
    let knob = KNOB / 2. + at_now as f32 / (n - 1) as f32 * travel;
    let shell = cx.entity();
    let sliding = format!("stops-{name}");
    let dimmed = dimmed(&g.user, s);
    // The stops ahead are marked on the line.
    let dots = (at_now + 1..n).map(|i| {
        let x = KNOB / 2. + i as f32 / (n - 1) as f32 * travel;
        div().absolute().top(px((TRACK - LINE) / 2.)).left(px(x - LINE / 2.)).size(px(LINE)).rounded_full().bg(gpui::rgba(0x8080_80a0))
    });
    let bar = div()
        .id(ElementId::Name(sliding.clone().into()))
        .relative()
        .flex_none()
        .w(px(TRACK_LONG))
        .h(px(TRACK))
        .rounded_full()
        .cursor_pointer()
        .touch_drags()
        .role(gpui::Role::Slider)
        .aria_label(s.label)
        .aria_numeric_value(at_now as f64)
        .stop(cx)
        .on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, _, cx| {
            let to = match e.keystroke.key.as_str() {
                "left" | "down" => at_now.saturating_sub(1),
                "right" | "up" => (at_now + 1).min(n - 1),
                _ => return,
            };
            if to != at_now {
                set(this, s, json!(stops[to]), cx);
            }
            cx.stop_propagation();
        }))
        .child(crate::ui::slider_line(knob, color::accent_fill()).left_0().right_0())
        .children(dots)
        .child(crate::ui::slider_knob(knob))
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let (down, held) = (shell.clone(), sliding.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && bounds.contains(&e.position) {
                    window.prevent_default();
                    down.update(cx, |g, cx| {
                        g.os.settings.sliding = Some(held.clone());
                        let to = stop_at(bounds, e.position.x, n);
                        if to != at_now {
                            set(g, s, json!(stops[to]), cx);
                        }
                    });
                }
            });
            let (moving, held) = (shell.clone(), sliding.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.dragging() && moving.read(cx).os.settings.sliding.as_deref() == Some(held.as_str()) {
                    let to = stop_at(bounds, e.position.x, n);
                    if to != at_now {
                        moving.update(cx, |g, cx| set(g, s, json!(stops[to]), cx));
                    }
                }
            });
            let (up, held) = (shell.clone(), sliding.clone());
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && up.read(cx).os.settings.sliding.as_deref() == Some(held.as_str()) {
                    up.update(cx, |g, _| g.os.settings.sliding = None);
                }
            });
        }).absolute().size_full());
    let word = |w: &'static str| div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(w);
    div().flex().items_center().gap(px(8.)).when(dimmed, |d| d.opacity(0.5)).child(word(low)).child(bar).child(word(high)).into_any_element()
}

/// Per udev; cached for 5 s so one connected later is noticed.
pub(crate) fn has_trackpad() -> bool {
    static SEEN: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((when, there)) = *seen {
        if when.elapsed().as_secs() < 5 {
            return there;
        }
    }
    let there = std::fs::read_dir("/run/udev/data").into_iter().flatten().flatten().any(|f| {
        // udev data entries for input devices are named c13:<n>.
        f.file_name().to_string_lossy().starts_with("c13:") && std::fs::read_to_string(f.path()).is_ok_and(|t| is_touchpad(&t))
    });
    *seen = Some((std::time::Instant::now(), there));
    there
}

fn is_touchpad(entry: &str) -> bool {
    entry.lines().any(|l| l == "E:ID_INPUT_TOUCHPAD=1")
}

/// Up to 4, 30 characters in all.
fn fits_segments(choices: &[(&str, &str)]) -> bool {
    choices.len() <= 4 && choices.iter().map(|(_, l)| l.chars().count()).sum::<usize>() <= 30
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// Above the others, without a heading.
    Agent,
    You,
    Devices,
    Desktop,
    Computer,
    /// Not in the sidebar: listed on General.
    General,
    Developer,
    /// Not in the sidebar: opened from Keyboard & Mouse.
    Keyboard,
}

fn group_of(part: Part) -> Group {
    match part {
        Part::Agent => Group::Agent,
        Part::Network | Part::Bluetooth | Part::Phone | Part::Displays | Part::Sound | Part::Power | Part::Keyboard | Part::Printers => Group::Devices,
        Part::Appearance | Part::Notifications | Part::Dock | Part::MenuBar | Part::Components | Part::Accessibility => Group::Desktop,
        Part::Computer | Part::Privacy | Part::Accounts => Group::Computer,
        Part::DateTime | Part::Storage | Part::Startup | Part::DefaultApps | Part::Sharing => Group::General,
        Part::Terminal => Group::Developer,
        Part::Shortcuts => Group::Keyboard,
    }
}

/// The "‹" target: the page that lists the current one, when the sidebar doesn't.
#[derive(Clone, Copy, PartialEq)]
pub enum Back {
    Part(Part),
    Page(Page),
}

impl Back {
    fn name(self) -> &'static str {
        match self {
            Back::Part(part) => label_of(part),
            Back::Page(_) => "About",
        }
    }

    pub fn line(self) -> Part {
        match self {
            Back::Part(part) => part,
            Back::Page(_) => Part::Computer,
        }
    }
}

/// Its sidebar row is highlighted and a back button shows above the page.
pub fn under(g: &Shell, cx: &gpui::App) -> Option<Back> {
    // In Developer mode and store mode, History and Report have their own sidebar rows.
    let own_sidebar = g.dev.on || super::store_mode();
    match g.page {
        Page::Os(OsPage::Computer) | Page::Updates | Page::Os(OsPage::Backups) | Page::Os(OsPage::Moving) => Some(Back::Part(Part::Computer)),
        Page::Requests if !super::store_mode() => Some(Back::Part(Part::Agent)),
        Page::History if !own_sidebar => Some(Back::Part(Part::Computer)),
        Page::Report if !own_sidebar => Some(Back::Page(Page::Os(OsPage::Computer))),
        Page::Os(OsPage::Settings) if g.os.settings.search.read(cx).content.is_empty() => match group_of(g.os.settings_part) {
            Group::General => Some(Back::Part(Part::Computer)),
            Group::Keyboard => Some(Back::Part(Part::Keyboard)),
            _ if g.os.settings_part == Part::Components && g.os.component.is_none() && g.os.gallery.about.is_some() => Some(Back::Part(Part::Components)),
            _ => None,
        },
        _ => None,
    }
}

pub fn back_button(back: Back, cx: &mut Context<Shell>) -> Stateful<Div> {
    let name = back.name();
    div()
        .id("back-to-general")
        .size(px(28.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(color::push()))
        .press_row()
        .role(gpui::Role::Button)
        .aria_label(format!("Back to {name}"))
        .tip(name)
        .stop(cx)
        // A toolbar mouse-down would start a window move.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| match back {
            Back::Part(part) => open(this, part, cx),
            Back::Page(page) => this.go(page, window, cx),
        }))
        .child(glyph("back", 16., color::text()))
}

pub fn parts_in(_g: &Shell, group: Group) -> Vec<Part> {
    parts_of(group, setup::windows_switch().is_some())
}

pub fn parts_of(group: Group, desktop: bool) -> Vec<Part> {
    parts_with(group, desktop, crate::namios::shared::roles::others_shell().is_some())
}

/// `others`: the shell is another package's, and so are the pages of what it draws.
fn parts_with(group: Group, desktop: bool, others: bool) -> Vec<Part> {
    PARTS.iter().filter(|(part, _, _, of_desktop)| (!of_desktop || desktop || others && of_any_desktop(*part)) && group_of(*part) == group && !(others && of_our_shell(*part))).map(|p| p.0).collect()
}

/// Pages about the computer's hardware, by system services: they work in any desktop on namiOS.
fn of_any_desktop(part: Part) -> bool {
    matches!(part, Part::Agent | Part::Network | Part::Bluetooth | Part::Sound | Part::Printers)
}

/// Pages that set up namiOS's own shell and nothing else.
fn of_our_shell(part: Part) -> bool {
    matches!(part, Part::MenuBar | Part::Components | Part::Notifications | Part::Phone)
}

/// A setting only namiOS's own shell reads. The rest are niri's, the apps' and the computer's.
fn shells_own(s: &Setting) -> bool {
    of_our_shell(s.part)
        || s.path == crate::settings_index::GLASS
        || s.path == crate::settings_index::ACCENTS
        || matches!(s.path, ["namios", "dock" | "desktop" | "hot-corners" | "bar" | "launcher" | "notifications" | "clipboard" | "weather" | "airpods" | "screenshots", ..])
        || matches!(s.path, ["namios", "appearance", "lens" | "wallpaper-effect"] | ["namios", "sound", "effects" | "play-effects" | "volume-feedback"])
}

/// What search finds on a page that stays, but only our shell has.
fn of_our_shell_too(label: &str) -> bool {
    matches!(label, "Wallpaper" | "Desktop widgets" | "Add widgets" | "World clocks" | "Menu bar clock")
}

/// Which package has the settings that aren't here.
fn others_shell_line(package: &str) -> Div {
    crate::look::footnote(format!("The bar, launcher and wallpaper are provided by the package {package}."))
}

pub fn part_row(g: &Shell, part: Part, cx: &mut Context<Shell>) -> Stateful<Div> {
    let here = g.page == Page::Os(OsPage::Settings) && g.os.settings.search.read(cx).content.is_empty();
    let (label, icon) = (label_of(part), PARTS.iter().find(|p| p.0 == part).map_or("settings", |p| p.2));
    let on = (here && g.os.settings_part == part && g.os.component.is_none() && under(g, cx).is_none()) || under(g, cx).is_some_and(|b| b.line() == part);
    let waiting = match part {
        Part::Computer => g.updates.count(),
        Part::Agent => g.requests.waiting(),
        _ => 0,
    };
    let value = side_value(g, part).filter(|v| fits_beside(label, v));
    crate::ui::side_row(ElementId::Name(format!("part-{label}").into()), on)
        .cursor_pointer()
        .role(gpui::Role::Button)
        .aria_label(label.to_string())
        .stop_in(&g.nav_scroll, cx)
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| open(this, part, cx)))
        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
            if *over {
                read_ahead(this, part, cx);
            }
        }))
        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
            if e.is_keyboard() {
                open(this, part, cx);
            }
        }))
        .child(glyph(icon, 16., crate::ui::side_icon(on, true)))
        .child(div().when(value.is_none(), |d| d.flex_1()).flex_none().child(label.to_string()))
        .children(value.map(|v| crate::ui::side_value(v, on)))
        .when(waiting > 0, |d| d.child(crate::ui::side_badge(waiting, on)))
}

/// Rough; a value truncated to 40 px still counts.
fn fits_beside(label: &str, value: &str) -> bool {
    let width = |s: &str, per: f32| s.chars().count() as f32 * per;
    let room = crate::look::shape::SIDEBAR - 20. - 20. - 16. - 10. - width(label, 7.6) - 10.;
    room >= width(value, 6.8).min(40.)
}

/// From `Glance`; None until known.
fn side_value(g: &Shell, part: Part) -> Option<String> {
    let now = g.os.settings.glance.as_ref()?;
    match part {
        Part::Network => Some(now.network.1.clone()).filter(|n| n != "—" && n != "No Network"),
        Part::Bluetooth => match now.bluetooth.as_str() {
            "—" | "Not Available" => None,
            "Off" => Some("Off".into()),
            _ => Some("On".into()),
        },
        Part::Power => now.battery.as_ref().and_then(|(said, _)| said.split(',').next()).map(str::to_string),
        Part::Sound => Some(now.sound.clone()).filter(|s| s != "—" && s != "No output device" && s.chars().count() <= 14),
        Part::Phone => (!crate::phone::Wanted::of(&g.user["namios"]["phone"]).on).then(|| "Off".into()),
        _ => None,
    }
}

/// Terminal only in Developer mode, as in the sidebar.
fn shown(g: &Shell, part: Part, desktop: bool) -> bool {
    if crate::namios::shared::roles::others_shell().is_some() && of_our_shell(part) {
        return false;
    }
    let anywhere = of_any_desktop(part) && crate::namios::shared::roles::others_shell().is_some();
    (g.dev.on || part != Part::Terminal) && (!desktop || anywhere || setup::windows_switch().is_some())
}

pub fn go(g: &mut Shell, part: Part, cx: &mut Context<Shell>) {
    super::component::leave(g, cx);
    g.os.settings_part = part;
    g.os.settings.search.update(cx, |s, cx| s.set(cx, ""));
    g.os.settings.asking = None;
    g.os.settings.wifi_said = None;
    g.os.settings.bluetooth_said = None;
    g.os.settings.bluetooth_asks = None;
    g.os.settings.capturing = None;
    g.os.settings.removing = None;
    g.problem = None;
    // An Undo is for the page it was made on, as when changing pages.
    if !g.busy() {
        g.undo = None;
    }
    let place = at(&g.user, &["namios", "weather", "place"]).as_str().unwrap_or("").to_string();
    g.os.settings.weather_place.update(cx, |f, cx| f.set(cx, &place));
    // Show the page immediately with its last data; fresh data follows.
    let was = std::mem::take(&mut g.os.settings.live);
    let shown = g.os.settings.live_part;
    g.os.settings.lives.retain(|(p, _)| *p != shown);
    g.os.settings.lives.push((shown, was));
    g.os.settings.live_part = part;
    if let Some(at) = g.os.settings.lives.iter().position(|(p, _)| *p == part) {
        g.os.settings.live = g.os.settings.lives.remove(at).1;
    }
    if part == Part::Network {
        std::thread::spawn(|| run("nmcli", &["device", "wifi", "rescan"]));
    }
    // A backup or check may have run since.
    if part == Part::Computer && g.os.header.is_some() {
        super::home::look_header(cx);
    }
    // Scan briefly so an open AirPods case nearby shows its card.
    if part == Part::Bluetooth {
        tell_airpods(vec!["look".into()]);
    }
    super::sound::listen(g, part == Part::Sound, cx);
    if part == Part::Displays {
        super::brightness::forget();
    }
    cx.spawn(async move |this, cx| {
        // Own thread, so it doesn't queue behind the store's `nami` calls.
        let Some(live) = crate::bounded::apart(move || crate::page_times::took(&format!("Live::read({})", label_of(part)), || Live::read(part))).await else { return };
        let _ = this.update(cx, |this, cx| {
            if this.os.settings_part == part {
                this.os.settings.live = live;
                previews(this, cx);
                cx.notify();
            }
        });
    })
    .detach();
    cx.notify();
}

/// On pointer enter, ~200 ms before the click, so the page opens filled in. Once per category;
/// skips Storage, which measures the whole home folder.
fn read_ahead(g: &mut Shell, part: Part, cx: &mut Context<Shell>) {
    let showing = g.page == Page::Os(OsPage::Settings) && g.os.settings_part == part;
    if showing || part == Part::Storage || g.os.settings.lives.iter().any(|(p, _)| *p == part) || g.os.settings.reading_ahead.contains(&part) {
        return;
    }
    g.os.settings.reading_ahead.push(part);
    cx.spawn(async move |this, cx| {
        let live = crate::bounded::apart(move || crate::page_times::took(&format!("read ahead: Live::read({})", label_of(part)), || Live::read(part))).await;
        let _ = this.update(cx, |this, cx| {
            this.os.settings.reading_ahead.retain(|p| *p != part);
            let Some(live) = live else { return };
            if this.os.settings_part == part && this.os.settings.live_part == part {
                // Unless the page's own read already arrived.
                if !this.os.settings.live.loaded {
                    this.os.settings.live = live;
                    previews(this, cx);
                    cx.notify();
                }
            } else if !this.os.settings.lives.iter().any(|(p, _)| *p == part) {
                this.os.settings.lives.push((part, live));
            }
        });
    })
    .detach();
}

pub(crate) const PREVIEW: (u32, u32) = (256, 144);

/// Cached ones all at once so they appear together; the rest four at a time (~200 ms, ~100 MB each).
fn previews(g: &Shell, cx: &mut Context<Shell>) {
    // And the chosen one's in each effect.
    let chosen = overview_wallpaper();
    let effects = crate::wall::EFFECTS.iter().map(|e| crate::wall::with_effect(&chosen, Some(e)));
    let all: Vec<String> = g.os.settings.live.walls.iter().cloned().chain(std::iter::once(chosen.clone())).chain(effects).collect();
    let missing: Vec<String> = all.iter().filter(|w| !g.os.settings.previews.contains_key(*w)).cloned().collect();
    if missing.is_empty() {
        return;
    }
    cx.spawn(async move |this, cx| {
        let (kept, to_make) = cx.background_executor().spawn(async move {
            let (kept, to_make): (Vec<String>, Vec<String>) = missing.into_iter().partition(|w| crate::wall::preview_kept(std::path::Path::new(w), PREVIEW.0, PREVIEW.1));
            let kept: Vec<_> = crate::page_times::took("previews kept", || kept.into_iter().filter_map(|w| Some((crate::wall::preview(std::path::Path::new(&w), PREVIEW.0, PREVIEW.1)?, w))).collect());
            (kept, to_make)
        }).await;
        let Ok(_) = this.update(cx, |this, cx| {
            for (picture, wall) in kept {
                this.os.settings.previews.insert(wall, picture);
            }
            cx.notify();
        }) else { return };
        // Popped from the end, so reversed to keep list order.
        let queue = std::rc::Rc::new(std::cell::RefCell::new(to_make.into_iter().rev().collect::<Vec<_>>()));
        for _ in 0..4 {
            let queue = queue.clone();
            let this = this.clone();
            cx.spawn(async move |cx| {
                loop {
                    let Some(wall) = queue.borrow_mut().pop() else { return };
                    let path = wall.clone();
                    let picture = cx.background_executor().spawn(async move { crate::page_times::took(&format!("preview {path}"), || crate::wall::preview(std::path::Path::new(&path), PREVIEW.0, PREVIEW.1)) }).await;
                    let gone = this.update(cx, |this, cx| {
                        if let Some(picture) = picture {
                            this.os.settings.previews.insert(wall, picture);
                            cx.notify();
                        }
                    });
                    if gone.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
    })
    .detach();
}

/// With whether they were read as a dark desktop's: some wallpapers are two pictures.
type Previews = (bool, Vec<(std::sync::Arc<gpui::RenderImage>, String)>);

/// Loaded at startup; only reads cached ones, generates none.
static PREVIEWS: crate::early::Early<Previews> = crate::early::Early::new();
static FIRST: crate::early::Early<(Part, Live)> = crate::early::Early::new();

pub fn is_dark() -> bool {
    color::DARK.load(std::sync::atomic::Ordering::Relaxed)
}

/// Those read before the look was known, or for the other look, are read again.
fn previews_follow_look(g: &mut Shell, cx: &mut Context<Shell>) {
    let dark = is_dark();
    if g.os.settings.previews_dark.replace(dark).is_none_or(|was| was == dark) {
        return;
    }
    let one = |w: &str| { let w = crate::wall::plain(w).0; crate::wall::shown_for(w, true) == crate::wall::shown_for(w, false) };
    g.os.settings.previews.retain(|w, _| one(w));
    previews(g, cx);
}

fn previews_kept() -> Previews {
    (is_dark(), crate::page_times::took("previews early", || wallpapers(&chosen_wall()).into_iter().filter(|w| crate::wall::preview_kept(std::path::Path::new(w), PREVIEW.0, PREVIEW.1)).filter_map(|w| Some((crate::wall::preview(std::path::Path::new(&w), PREVIEW.0, PREVIEW.1)?, w))).collect()))
}

/// `asked` is the startup page (`--page`, or the desktop's request).
pub fn early(asked: Option<String>) {
    PREVIEWS.start(previews_kept);
    // Not Storage: it measures the whole home folder.
    if let Some(part) = asked.as_deref().and_then(named).filter(|p| *p != Part::Storage) {
        FIRST.start(move || (part, crate::page_times::took(&format!("early: Live::read({})", label_of(part)), || Live::read(part))));
    }
}

pub fn first_look(g: &mut Shell, cx: &mut Context<Shell>) {
    match PREVIEWS.ready() {
        Some(kept) => kept_previews(g, kept),
        None => Shell::later(cx, || PREVIEWS.take_or(previews_kept), |this, kept, _| kept_previews(this, kept.unwrap_or_default())),
    }
    match FIRST.ready() {
        Some((part, live)) => first_read(g, part, live, cx),
        None => Shell::later(cx, || FIRST.take_or(|| (Part::Storage, Live::default())), |this, first, cx| {
            if let Some((part, live)) = first.filter(|(p, _)| *p != Part::Storage) {
                first_read(this, part, live, cx);
            }
        }),
    }
}

fn kept_previews(g: &mut Shell, (dark, kept): Previews) {
    g.os.settings.previews_dark.get_or_insert(dark);
    for (picture, wall) in kept {
        g.os.settings.previews.entry(wall).or_insert(picture);
    }
}

/// Unless the page's own read came first.
fn first_read(g: &mut Shell, part: Part, live: Live, cx: &mut Context<Shell>) {
    if g.os.settings_part == part && g.os.settings.live_part == part && !g.os.settings.live.loaded {
        g.os.settings.live = live;
        // SVG previews depend on light/dark, unknown at `early` time; they take ~1 ms, so make them now.
        let missing: Vec<String> = g.os.settings.live.walls.iter().filter(|w| !g.os.settings.previews.contains_key(*w)).cloned().collect();
        for wall in missing {
            let path = std::path::Path::new(&wall);
            if path.extension().is_some_and(|e| e == "svg") || crate::wall::preview_kept(path, PREVIEW.0, PREVIEW.1) {
                if let Some(picture) = crate::wall::preview(path, PREVIEW.0, PREVIEW.1) {
                    g.os.settings.previews.insert(wall, picture);
                }
            }
        }
        previews(g, cx);
    } else if g.os.settings.live_part != part && !g.os.settings.lives.iter().any(|(p, _)| *p == part) {
        g.os.settings.lives.push((part, live));
    }
}

fn choose_wallpaper(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let picked = cx.background_executor().spawn(async { asking("zenity", &["--file-selection", "--title=Choose Wallpaper", "--file-filter=Pictures | *.png *.jpg *.jpeg *.webp *.svg"]) }).await;
        let picked = picked.trim().to_string();
        if picked.is_empty() {
            return;
        }
        let _ = this.update(cx, |this, cx| {
            setup::set_now(this, json!(["namios", "appearance", "wallpaper"]), json!(picked), cx);
            this.os.settings.live = Live::read(Part::Appearance);
            previews(this, cx);
        });
    })
    .detach();
}

/// Kept among the user's themes if valid.
fn choose_theme(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let picked = cx.background_executor().spawn(async { asking("zenity", &["--file-selection", "--title=Choose Theme File", "--file-filter=Theme files | *.nami *.yaml *.yml"]) }).await;
        let picked = picked.trim().to_string();
        if picked.is_empty() {
            return;
        }
        let _ = this.update(cx, |this, cx| {
            let path = std::path::Path::new(&picked);
            let id = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let text = std::fs::read_to_string(path).unwrap_or_default();
            if crate::themes::from_text(&id, &text).is_none() {
                this.problem = Some(crate::Problem::of("This file isn't a theme.", format!("{picked} needs light: and dark: sections, each with text, muted, panel, ground, soft, line, fill and on-text.")));
            } else {
                let folder = crate::themes::own_folder();
                let wrote = std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join(format!("{id}.nami")), &text));
                this.problem = wrote.err().map(crate::Problem::under("Couldn't add the theme."));
                this.os.settings.live = Live::read(Part::Appearance);
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn refresh(g: &Shell) -> Option<Part> {
    (g.page == Page::Os(OsPage::Settings) && matches!(g.os.settings_part, Part::Agent | Part::Network | Part::Bluetooth | Part::Phone | Part::Power | Part::Privacy | Part::Sound | Part::Displays | Part::DateTime | Part::Shortcuts | Part::Sharing | Part::Accounts | Part::Printers | Part::Startup | Part::DefaultApps | Part::Keyboard | Part::Components)).then_some(g.os.settings_part)
}

/// Used by tests/vm-quick.sh via `nami-gui-status`.
pub fn read_yet(g: &Shell) -> bool {
    g.os.settings.live.loaded
}

/// For `NAMI_PAGE_TIMES`.
pub fn previews_made(g: &Shell) -> bool {
    g.os.settings.live.loaded && g.os.settings.live.walls.iter().all(|w| g.os.settings.previews.contains_key(w))
}

/// No slider moving, and 1.5 s since the last move.
pub fn settled(g: &Shell) -> bool {
    g.os.settings.sliding.is_none() && g.os.settings.slid.is_none_or(|at| at.elapsed().as_millis() > 1500)
}

pub fn mac_keys(g: &Shell) -> bool {
    g.mac_keys()
}

fn niri_key(key: &str) -> String {
    match key {
        "," => "comma",
        "." => "period",
        "/" => "slash",
        ";" => "semicolon",
        "'" => "apostrophe",
        "[" => "bracketleft",
        "]" => "bracketright",
        "-" => "minus",
        "=" => "equal",
        "`" => "grave",
        "\\" => "backslash",
        other => other,
    }.to_string()
}

fn capture_key(g: &mut Shell, event: &gpui::KeyDownEvent, cx: &mut Context<Shell>) {
    let Some(which) = g.os.settings.capturing else { return };
    let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
    if key == "escape" && !m.platform && !m.control && !m.alt && !m.shift {
        g.os.settings.capturing = None;
        cx.stop_propagation();
        cx.notify();
        return;
    }
    // An unmodified key would break typing; Print and F-keys are allowed alone.
    let alone_is_fine = key == "print" || (key.starts_with('f') && key.len() > 1 && key[1..].parse::<u8>().is_ok());
    if !(m.platform || m.control || m.alt || alone_is_fine) || ["shift", "control", "alt", "super", "platform", "cmd"].contains(&key) {
        return;
    }
    let mut parts = Vec::new();
    if m.platform { parts.push("Mod".to_string()); }
    if m.control { parts.push("Ctrl".to_string()); }
    if m.alt { parts.push("Alt".to_string()); }
    if m.shift { parts.push("Shift".to_string()); }
    parts.push(niri_key(key));
    g.os.settings.capturing = None;
    setup::set_now(g, json!(["namios", "shortcuts", which]), json!(parts.join("+")), cx);
}


/// For `nami desktop settings <page>` and `--page`.
pub fn page_named(name: &str) -> Option<Page> {
    Some(match name {
        "install" => Page::Os(OsPage::Install),
        "people" => Page::Os(OsPage::People),
        "backups" => Page::Os(OsPage::Backups),
        "about" => Page::Os(OsPage::Computer),
        _ => {
            named(name)?;
            Page::Os(OsPage::Settings)
        }
    })
}

/// Unknown names open the first category; store mode has no Settings pages, so Discover.
pub fn go_asked(g: &mut Shell, name: &str, cx: &mut Context<Shell>) {
    // From the launcher ("search:dock:Show Dock"): search too, so the row is shown.
    if let Some(id) = name.strip_prefix("component:").or_else(|| name.strip_prefix("plugin:")).filter(|_| !super::store_mode()) {
        return super::component::open(g, id, cx);
    }
    if let Some((part, words)) = name.strip_prefix("search:").and_then(|r| r.split_once(':'))
        && !super::store_mode()
    {
        open(g, named(part).unwrap_or_else(|| first(g)), cx);
        g.os.settings.search.update(cx, |s, cx| s.set(cx, words));
        return;
    }
    // While the window shows Apps: return to the last category.
    if name == "settings" && !super::store_mode() {
        let part = g.os.settings_part;
        g.page = Page::Os(OsPage::Settings);
        go(g, part, cx);
        return;
    }
    match page_named(name) {
        // From the welcome screen on the USB drive.
        Some(Page::Os(OsPage::Install)) => g.page = Page::Os(OsPage::Install),
        _ if super::store_mode() => g.page = Page::Discover,
        Some(page @ Page::Os(OsPage::People)) => g.page = page,
        Some(Page::Os(OsPage::Backups)) => {
            g.page = Page::Os(OsPage::Backups);
            super::backups::look(cx);
        }
        Some(Page::Os(OsPage::Computer)) => {
            g.page = Page::Os(OsPage::Computer);
            super::computer::look(g, cx);
        }
        _ => {
            let part = named(name).unwrap_or_else(|| first(g));
            g.page = Page::Os(OsPage::Settings);
            go(g, part, cx);
        }
    }
}

pub fn first(_g: &Shell) -> Part {
    Part::Computer
}

#[derive(Default)]
pub struct Live {
    /// Until then, nothing here reflects the computer.
    pub loaded: bool,
    output_level: Option<(u32, bool)>,
    input_level: Option<(u32, bool)>,
    /// (id, name, in use); `inputs` likewise.
    outputs: Vec<(String, String, bool)>,
    inputs: Vec<(String, String, bool)>,
    pub screens: Vec<super::displays::Screen>,
    pub screens_mode: String,
    pub brightness: Vec<super::brightness::Level>,
    /// Per content type: apps that open it (id, name), and the current one.
    apps: Vec<(&'static str, &'static str, Vec<(String, String)>, String)>,
    walls: Vec<String>,
    /// Percent; None where it can't be set.
    processor_limit: Option<u32>,
    battery_now: Option<Battery>,
    pub battery_story: Option<super::battery::Story>,
    /// (id, name, volume, muted).
    streams: Vec<(String, String, u32, bool)>,
    modes: Vec<String>,
    mode: String,
    wifi: Option<bool>,
    /// (name, signal, secured, in use).
    networks: Vec<(String, u32, bool, bool)>,
    /// Networks that ask a name and password (802.1X).
    enterprise: Vec<String>,
    known: Vec<String>,
    /// (connection name, NetworkManager state, port name).
    wired: Vec<(String, String, String)>,
    /// `nmcli networking off`.
    networking_off: bool,
    vpns: Vec<(String, bool)>,
    pub dns: Vec<super::dns::Connection>,
    bluetooth: Option<bool>,
    /// (id, name, paired, connected).
    devices: Vec<(String, String, bool, bool)>,
    nearby: super::nearby::Listed,
    airpods: Vec<crate::pods::Pods>,
    all_apps: Vec<(String, String)>,
    startup: Vec<super::startup::Item>,
    /// By desktop id.
    app_icons: std::collections::HashMap<String, std::path::PathBuf>,
    pub icons: super::app_icons::Icons,
    pub agents: super::agents::Status,
    pub themes: Vec<crate::themes::Theme>,
    pub designs: Vec<crate::designs::Design>,
    pub components: Vec<crate::component_files::Component>,
    /// (name, description); None if printing isn't installed.
    printers: Option<Vec<(String, String)>>,
    layout_names: Vec<(String, String)>,
    computer_layout: String,
    pub privacy: super::privacy::Status,
    pub datetime: super::datetime::Status,
    pub sharing: super::sharing::Status,
    /// GNOME Online Accounts.
    pub accounts: super::accounts::Goa,
    pub phone: super::phone::Live,
    pub tailscale: super::tailscale::Status,
    pub storage: Option<super::storage::Usage>,
    /// niri's bindings, and whether Super acts as Command in apps.
    binds: Option<(Vec<crate::shortcuts::Bound>, bool)>,
}

fn layout_label(code: &str, names: &[(String, String)]) -> String {
    names.iter().find(|(c, _)| c == code).map_or_else(|| code.to_string(), |(_, name)| name.clone())
}

/// With an empty list, the system layout is added first so it isn't lost.
pub fn add_layout(g: &mut Shell, layout: &str, cx: &mut Context<Shell>) {
    let mut list: Vec<String> = at(&g.user, &["namios", "keyboard", "layouts"]).as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    if list.is_empty() {
        let own = g.os.settings.live.computer_layout.clone();
        if !own.is_empty() && own != layout {
            list.push(own);
        }
    }
    if !list.iter().any(|l| l == layout) {
        list.push(layout.to_string());
    }
    setup::set_now(g, json!(["namios", "keyboard", "layouts"]), json!(list), cx);
}

/// Per `localectl`, as `dk` or `dk(nodeadkeys)`; `us` if unset.
fn computer_layout() -> String {
    let said = run("localectl", &["status"]);
    let field = |name: &str| said.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_string())).unwrap_or_default();
    let (layout, variant) = (field("X11 Layout:"), field("X11 Variant:"));
    // Only the first; the rest belong to the system config.
    let layout = layout.split(',').next().unwrap_or("").to_string();
    let variant = variant.split(',').next().unwrap_or("").to_string();
    if layout.is_empty() || layout == "n/a" {
        "us".to_string()
    } else if variant.is_empty() || variant == "n/a" {
        layout
    } else {
        format!("{layout}({variant})")
    }
}

/// Empty if it doesn't finish within a few seconds.
fn run(program: &str, args: &[&str]) -> String {
    crate::bounded::text(program, args, std::time::Duration::from_secs(5))
}

/// Off the UI thread, then re-reads the page.
pub(super) fn act(part: Part, program: &'static str, args: Vec<String>, cx: &mut Context<Shell>) {
    acted(part, move || { crate::bounded::output(std::process::Command::new(program).args(args), std::time::Duration::from_secs(30)); }, cx);
}

/// Off the UI thread, then the page read again.
fn acted(part: Part, what: impl FnOnce() + Send + 'static, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let live = cx.background_executor().spawn(async move {
            what();
            Live::read(part)
        }).await;
        let _ = this.update(cx, |this, cx| {
            if this.os.settings_part == part {
                this.os.settings.live = live;
                cx.notify();
            }
        });
    })
    .detach();
}

/// Over D-Bus: milliseconds, vs ~0.5 s to start powerprofilesctl. Fastest first.
fn power_profiles() -> Option<(String, Vec<String>)> {
    let bus = zbus::blocking::Connection::system().ok()?;
    let (service, path) = [("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"), ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles")]
        .into_iter()
        .find(|(s, p)| zbus::blocking::Proxy::new(&bus, *s, *p, *s).ok().and_then(|x| x.get_property::<String>("ActiveProfile").ok()).is_some())?;
    let proxy = zbus::blocking::Proxy::new(&bus, service, path, service).ok()?;
    let now: String = proxy.get_property("ActiveProfile").ok()?;
    let all: Vec<std::collections::HashMap<String, zbus::zvariant::OwnedValue>> = proxy.get_property("Profiles").ok()?;
    Some((now, profile_names(&all)))
}

/// powerprofilesctl's order is the daemon's, reversed.
fn profile_names(all: &[std::collections::HashMap<String, zbus::zvariant::OwnedValue>]) -> Vec<String> {
    all.iter().rev().filter_map(|p| String::try_from(p.get("Profile")?.try_clone().ok()?).ok()).collect()
}

/// For programs that open their own window; no timeout.
fn asking(program: &str, args: &[&str]) -> String {
    std::process::Command::new(program).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// 2 s timeout: bluetoothctl hangs forever if its service isn't running.
fn bluetooth(args: &[&str]) -> String {
    let mut line = vec!["2", "bluetoothctl"];
    line.extend(args);
    run("timeout", &line)
}

pub struct Glance {
    pub network: (&'static str, String),
    pub bluetooth: String,
    pub sound: String,
    pub battery: Option<(String, bool)>,
}


/// In parallel: bluetoothctl can be slow.
pub fn glance() -> Glance {
    std::thread::scope(|scope| {
        let network = scope.spawn(|| crate::page_times::took("glance: network", glance_network));
        let bluetooth = scope.spawn(|| crate::page_times::took("glance: bluetooth", glance_bluetooth));
        let sound = scope.spawn(|| crate::page_times::took("glance: sound", || named_outputs(audio_devices(&run("wpctl", &["status"]), "Sinks:")).into_iter().find(|d| d.2).map_or_else(|| "No output device".to_string(), |d| d.1)));
        let battery = now_battery().map(|b| (b.short, b.plugged));
        let said = |h: std::thread::ScopedJoinHandle<'_, String>| h.join().unwrap_or_else(|_| "—".to_string());
        Glance {
            network: network.join().unwrap_or(("network", "—".to_string())),
            bluetooth: said(bluetooth),
            sound: said(sound),
            battery,
        }
    })
}

pub fn overview_wallpaper() -> String {
    let chosen = chosen_wall();
    if chosen.is_empty() { crate::wall::of_design(&crate::designs::now()) } else { chosen }
}

/// Cached once made (`wall::preview`).
pub fn overview_picture(of: String) -> Option<(String, std::sync::Arc<gpui::RenderImage>)> {
    let picture = crate::page_times::took("overview: wallpaper picture", || crate::wall::preview(std::path::Path::new(&of), 264, 168))?;
    Some((of, picture))
}

fn glance_network() -> (&'static str, String) {
    let devices = run("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"]);
    let rows: Vec<Vec<String>> = devices.lines().map(fields).filter(|f| f.len() >= 3).collect();
    let up = |kind: &str| rows.iter().find(|f| f[0] == kind && f[1].starts_with("connected")).map(|f| f[2].clone());
    match (up("wifi"), up("ethernet")) {
        (Some(name), _) => ("wifi", name),
        (None, Some(_)) => ("network", "Ethernet".to_string()),
        // Wi-Fi turned off: its device shows as unavailable.
        (None, None) if rows.iter().any(|f| f[0] == "wifi" && f[1] == "unavailable") => ("wifi-off", "Off".to_string()),
        (None, None) if rows.iter().any(|f| f[0] == "wifi") => ("wifi-off", "Not Connected".to_string()),
        (None, None) => ("wifi-off", "No Network".to_string()),
    }
}

fn glance_bluetooth() -> String {
    let shown = bluetooth(&["show"]);
    if !shown.contains("Powered:") {
        "Not Available".to_string()
    } else if !shown.contains("Powered: yes") {
        "Off".to_string()
    } else {
        let on: Vec<String> = bluetooth(&["devices", "Connected"]).lines().filter_map(|l| l.splitn(3, ' ').nth(2).map(str::to_string)).collect();
        match on.len() {
            0 => "On".to_string(),
            1 => on[0].clone(),
            n => format!("{n} Connected"),
        }
    }
}

pub fn open(g: &mut Shell, part: Part, cx: &mut Context<Shell>) {
    g.page = Page::Os(OsPage::Settings);
    go(g, part, cx);
}

/// Via `sound::outputs`, with those a card would change profile for.
fn named_outputs(mut outputs: Vec<(String, String, bool)>) -> Vec<(String, String, bool)> {
    let (names, offers) = crate::sound::outputs();
    for d in &mut outputs {
        if let Some(name) = d.0.parse::<u32>().ok().and_then(|i| names.get(&i)) {
            d.1 = name.clone();
        }
    }
    outputs.extend(offers.into_iter().map(|(id, name)| (id, name, false)));
    outputs
}

fn audio_devices(status: &str, section: &str) -> Vec<(String, String, bool)> {
    // The section heading, not that word inside a device name.
    let audio = status.split_once("\nAudio\n").map_or("", |(_, rest)| rest);
    audio
        .lines()
        .skip_while(|l| !l.contains(section))
        .skip(1)
        .take_while(|l| l.trim_start_matches(['│', ' ']).chars().next().is_some_and(|c| c == '*' || c.is_ascii_digit()))
        .filter_map(|l| {
            let l = l.trim_start_matches(['│', ' ']);
            let (id, rest) = l.trim_start_matches(['*', ' ']).split_once('.')?;
            Some((id.trim().to_string(), rest.split('[').next()?.trim().to_string(), l.starts_with('*')))
        })
        .collect()
}

/// Excludes record-only ones.
fn streams_in(status: &str) -> Vec<(String, String)> {
    let audio = status.split_once("\nAudio\n").map_or("", |(_, rest)| rest).split("\nVideo\n").next().unwrap_or("");
    // (id, name, plays, records)
    let mut found: Vec<(String, String, bool, bool)> = Vec::new();
    for line in audio.lines().skip_while(|l| !l.contains("Streams:")).skip(1).take_while(|l| !l.trim_start_matches(['│', '├', '└', '─', ' ']).is_empty()) {
        // " > " plays to, " < " records from.
        let (plays, records) = (line.contains(" > "), line.contains(" < "));
        if plays || records {
            if let Some(stream) = found.last_mut() {
                stream.2 |= plays;
                stream.3 |= records;
            }
        } else if let Some((id, name)) = line.trim_start_matches(['│', ' ', '*']).split_once('.')
            && id.trim().parse::<u32>().is_ok()
        {
            found.push((id.trim().to_string(), name.trim().to_string(), false, false));
        }
    }
    found.into_iter().filter(|s| s.2 || !s.3).map(|s| (s.0, s.1)).collect()
}

/// `wpctl get-volume`: (percent, muted).
fn level_in(said: &str) -> Option<(u32, bool)> {
    let part = said.split_whitespace().nth(1)?.parse::<f64>().ok()?;
    Some(((part * 100.).round() as u32, said.contains("[MUTED]")))
}

fn level_of(id: &str) -> Option<(u32, bool)> {
    level_in(&run("wpctl", &["get-volume", id]))
}

const OUTPUT: &str = "@DEFAULT_AUDIO_SINK@";
const INPUT: &str = "@DEFAULT_AUDIO_SOURCE@";

/// During fast drags only the latest value per target is applied.
fn set_level(target: &str, percent: u32) {
    static TO: std::sync::OnceLock<std::sync::mpsc::Sender<(String, u32)>> = std::sync::OnceLock::new();
    let to = TO.get_or_init(|| {
        let (to, from) = std::sync::mpsc::channel::<(String, u32)>();
        std::thread::spawn(move || {
            while let Ok(first) = from.recv() {
                let mut latest = vec![first];
                for more in from.try_iter() {
                    latest.retain(|l| l.0 != more.0);
                    latest.push(more);
                }
                for (target, percent) in latest {
                    run("wpctl", &["set-volume", &target, &format!("{percent}%")]);
                    run("wpctl", &["set-mute", &target, "0"]);
                    // wpctl sets all channels equal, so restore the balance.
                    if target == OUTPUT {
                        crate::sound::keep();
                    }
                }
            }
        });
        to
    });
    let _ = to.send((target.to_string(), percent));
}

fn show_level(g: &mut Shell, target: &str, change: impl FnOnce(&mut u32, &mut bool)) {
    g.os.settings.slid = Some(std::time::Instant::now());
    let live = &mut g.os.settings.live;
    let (mut percent, mut muted) = match target {
        OUTPUT => live.output_level.unwrap_or_default(),
        INPUT => live.input_level.unwrap_or_default(),
        _ => live.streams.iter().find(|s| s.0 == target).map_or((0, false), |s| (s.2, s.3)),
    };
    change(&mut percent, &mut muted);
    match target {
        OUTPUT => live.output_level = Some((percent, muted)),
        INPUT => live.input_level = Some((percent, muted)),
        _ => {
            if let Some(stream) = live.streams.iter_mut().find(|s| s.0 == target) {
                (stream.2, stream.3) = (percent, muted);
            }
        }
    }
}

/// Only the output goes above 100%, not apps or the microphone.
fn most_of(target: &str) -> u32 {
    if target == OUTPUT { crate::sound::most() } else { 100 }
}

fn nudge(g: &mut Shell, target: &str, by: i32, cx: &mut Context<Shell>) {
    let mut now = 0;
    show_level(g, target, |p, m| {
        *p = (*p as i32 + by).clamp(0, most_of(target) as i32) as u32;
        *m = false;
        now = *p;
    });
    set_level(target, now);
    cx.notify();
}

fn slide_to(g: &mut Shell, target: &str, bounds: Bounds<Pixels>, x: Pixels, cx: &mut Context<Shell>) {
    let percent = crate::sound::percent_along(crate::ui::percent_in(bounds, x, crate::ui::GLYPH_ROOM) as f32, most_of(target));
    show_level(g, target, |p, m| (*p, *m) = (percent, false));
    set_level(target, percent);
    cx.notify();
}

/// The glyph toggles mute; the track sets the level.
fn level_control(target: &str, icon: (&'static str, &'static str), percent: u32, muted: bool, cx: &mut Context<Shell>) -> AnyElement {
    use crate::ui::{GLYPH_ROOM, TRACK};
    let most = most_of(target);
    let shown = if muted { 0. } else { crate::sound::along(percent, most) };
    let mark = (most > 100).then(|| crate::ui::knob_at(100. * 100. / most as f32, GLYPH_ROOM)).filter(|m| (m - crate::ui::knob_at(shown, GLYPH_ROOM)).abs() > crate::ui::KNOB / 2. + 2.);
    let shell = cx.entity();
    let (hooked, mute) = (target.to_string(), target.to_string());
    let (left, right) = (target.to_string(), target.to_string());
    let bar = crate::ui::level(ElementId::Name(format!("level-{target}").into()), shown, GLYPH_ROOM)
        .stop(cx)
        .on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, _, cx| {
            let by = match e.keystroke.key.as_str() {
                "left" | "down" => -5,
                "right" | "up" => 5,
                _ => return,
            };
            nudge(this, if by < 0 { &left } else { &right }, by, cx);
            cx.stop_propagation();
        }))
        .children(mark.map(crate::ui::level_mark))
        .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let (shell_down, target_down) = (shell.clone(), hooked.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                let on_glyph = e.position.x < bounds.left() + px(GLYPH_ROOM);
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && bounds.contains(&e.position) && !on_glyph {
                    window.prevent_default();
                    shell_down.update(cx, |g, cx| {
                        g.os.settings.sliding = Some(target_down.clone());
                        slide_to(g, &target_down, bounds, e.position.x, cx);
                    });
                }
            });
            let (shell_move, target_move) = (shell.clone(), hooked.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && e.dragging() && shell_move.read(cx).os.settings.sliding.as_deref() == Some(target_move.as_str()) {
                    shell_move.update(cx, |g, cx| slide_to(g, &target_move, bounds, e.position.x, cx));
                }
            });
            let (shell_up, target_up) = (shell.clone(), hooked.clone());
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && shell_up.read(cx).os.settings.sliding.as_deref() == Some(target_up.as_str()) {
                    shell_up.update(cx, |g, _| g.os.settings.sliding = None);
                }
            });
        }).absolute().size_full());
    let button = div()
        .id(ElementId::Name(format!("mute-{target}").into()))
        .absolute()
        .top_0()
        .left_0()
        .w(px(GLYPH_ROOM))
        .h(px(TRACK))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .press()
        .stop(cx)
        .on_click(cx.listener(move |this, _, _, cx| {
            show_level(this, &mute, |_, m| *m = !*m);
            let target = mute.clone();
            std::thread::spawn(move || run("wpctl", &["set-mute", &target, "toggle"]));
            cx.notify();
        }))
        .child(glyph(if muted || percent == 0 { icon.1 } else { icon.0 }, 14., color::muted()));
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(bar.child(button))
        .child(div().w(px(38.)).flex().justify_end().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(if muted { "Off".to_string() } else { format!("{percent}%") }))
        .into_any_element()
}

pub(super) fn quiet_row(text: &str) -> Div {
    div().flex().items_center().min_h(px(crate::look::shape::GROUP_ROW)).px(px(crate::look::shape::MODULE_INSET)).py(px(6.)).text_size(px(text::BODY)).text_color(rgb(color::muted())).child(div().flex_1().min_w_0().child(text.to_string()))
}

/// Buttons name their action, never the current state.
fn connected_or(connected: bool, button: Stateful<Div>) -> AnyElement {
    if !connected {
        return button.into_any_element();
    }
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex().items_center().gap(px(4.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(glyph("check", 14., color::muted())).child("Connected"))
        .child(button)
        .into_any_element()
}

#[derive(Clone)]
pub struct Battery {
    /// "80%, about 2 h 5 min left".
    said: String,
    /// "80%, charging".
    short: String,
    /// On external power, whatever the battery is doing.
    plugged: bool,
}

fn say_time(hours: f64) -> Option<String> {
    let minutes = (hours * 60.).round() as u32;
    // Right after plugging in or out, the rate is meaningless.
    if minutes == 0 || minutes > 48 * 60 {
        return None;
    }
    Some(match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    })
}

fn now_battery() -> Option<Battery> {
    read_battery(&crate::battery::own()?)
}

fn read_battery(folder: &std::path::Path) -> Option<Battery> {
    {
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_default().trim().to_string();
        let number = |name: &str| read(name).parse::<f64>().ok();
        let pair = |a: &str, b: &str| number(a).or_else(|| number(b));
        let (now, full, rate) = (pair("energy_now", "charge_now"), pair("energy_full", "charge_full"), pair("power_now", "current_now").filter(|r| *r > 0.));
        let percent = number("capacity").or_else(|| Some(now? * 100. / full.filter(|f| *f > 0.)?))?.round() as u32;
        let status = read("status");
        let until_full = now.zip(full).zip(rate).and_then(|((n, f), r)| say_time((f - n).max(0.) / r));
        let until_empty = now.zip(rate).and_then(|(n, r)| say_time(n / r));
        let doing = match status.as_str() {
            "Charging" => until_full.map_or("charging".to_string(), |t| format!("{t} until full")),
            "Full" => "fully charged".to_string(),
            "Discharging" => until_empty.map_or("on battery".to_string(), |t| format!("about {t} remaining")),
            // Held below full by a charge limit, or the charger can't keep up.
            "Not charging" => "not charging".to_string(),
            _ => "plugged in".to_string(),
        };
        let short = match status.as_str() {
            "Charging" => format!("{percent}%, charging"),
            "Full" => format!("{percent}%, charged"),
            _ => format!("{percent}%"),
        };
        Some(Battery { said: format!("{percent}%, {doing}"), short, plugged: status != "Discharging" })
    }
}

/// Checked once: batteries don't come and go while Settings is open.
fn has_battery() -> bool {
    static THERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *THERE.get_or_init(|| crate::battery::own().is_some())
}

/// Hidden until the switch or choice above it enables it.
fn waiting(g: &Shell, s: &Setting) -> bool {
    match (s.part, s.card) {
        (Part::Notifications, "Schedule") => s.label != "Turn on automatically" && at(&g.user, &["namios", "notifications", "quiet-hours", "on"]).as_bool() != Some(true),
        (Part::Power, "Processor Limit") => {
            let when = at(&g.user, &["namios", "power", "quiet", "when"]).as_str().unwrap_or("off");
            match s.label {
                "Limit speed to" => when == "off",
                "From" | "Until" => when != "hours",
                _ => false,
            }
        }
        (Part::MenuBar, "Live Updates") => s.label != "Show Live Updates" && at(&g.user, &["namios", "bar", "live", "on"]).as_bool() == Some(false),
        _ => false,
    }
}

/// Lid and battery settings need a battery, trackpad settings a trackpad.
fn applies(s: &Setting) -> bool {
    (has_battery() || !(matches!(s.card, "On Battery" | "Lid" | "Low Battery") || s.label == "Battery percentage" || (s.card == "Live Updates" && s.label == "Charging")))
        && (!s.card.starts_with("Trackpad") || has_trackpad())
        && !(crate::namios::shared::roles::others_shell().is_some() && shells_own(s))
}

use crate::wifi::fields;

/// Asks again if the password was wrong.
fn join_wifi(g: &mut Shell, network: String, password: Option<String>, cx: &mut Context<Shell>) {
    join_wifi_as(g, network, password, None, cx)
}

/// `sign_in`: an 802.1X network's name and domain.
fn join_wifi_as(g: &mut Shell, network: String, password: Option<String>, sign_in: Option<(String, String)>, cx: &mut Context<Shell>) {
    g.os.settings.wifi_joining = Some(network.clone());
    g.os.settings.wifi_said = None;
    cx.spawn(async move |this, cx| {
        let name = network.clone();
        let (joined, live) = cx
            .background_executor()
            .spawn(async move {
                let joined = match (&sign_in, &password) {
                    (Some((identity, domain)), Some(password)) => crate::wifi::join_enterprise(&name, &crate::wifi::SignIn { identity, password, domain: Some(domain.as_str()) }),
                    _ => crate::wifi::join(&name, password.as_deref()),
                };
                (joined, Live::read(Part::Network))
            })
            .await;
        let again = this.update(cx, |this, cx| {
            this.os.settings.wifi_joining = None;
            let mut again = None;
            if let Err(why) = joined {
                this.os.settings.wifi_said = Some(why.say(&network));
                if why == crate::wifi::Refused::Password {
                    this.os.settings.asking = Some(network.clone());
                    again = Some(gpui::Focusable::focus_handle(this.os.settings.wifi_password.read(cx), cx));
                }
            }
            if this.os.settings_part == Part::Network {
                this.os.settings.live = live;
            }
            cx.notify();
            again
        });
        if let Ok(Some(field)) = again {
            let _ = cx.update(|cx| {
                if let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) {
                    let _ = window.update(cx, |_, window, cx| window.focus(&field, cx));
                }
            });
        }
    }).detach();
}

fn join_asked(g: &mut Shell, network: String, cx: &mut Context<Shell>) {
    let password = g.os.settings.wifi_password.read(cx).content.to_string();
    let enterprise = g.os.settings.live.enterprise.contains(&network);
    let identity = g.os.settings.wifi_identity.read(cx).content.trim().to_string();
    if !password.is_empty() && (!enterprise || !identity.is_empty()) {
        g.os.settings.asking = None;
        g.os.settings.wifi_password.update(cx, |f, cx| f.set(cx, ""));
        let sign_in = enterprise.then(|| (identity, g.os.settings.wifi_domain.read(cx).content.trim().to_string()));
        join_wifi_as(g, network, Some(password), sign_in, cx);
    }
}

fn ask_bluetooth(line: String, failed: String, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let (done, live) = cx.background_executor().spawn(async move {
            (crate::bounded::output(std::process::Command::new("sh").args(["-c", &line]), std::time::Duration::from_secs(70)).is_some_and(|o| o.status.success()), Live::read(Part::Bluetooth))
        }).await;
        let _ = this.update(cx, |this, cx| {
            this.os.settings.bluetooth_said = (!done).then_some(failed);
            if this.os.settings_part == Part::Bluetooth {
                this.os.settings.live = live;
            }
            cx.notify();
        });
    }).detach();
}

/// Pairs, trusts and connects, showing what the device asks on the way.
fn pair_bluetooth(address: String, name: String, cx: &mut Context<Shell>) {
    use futures::StreamExt;
    let (tell, mut asked) = futures::channel::mpsc::unbounded();
    cx.spawn(async move |this, cx| {
        let work = cx.background_executor().spawn(async move {
            let done = crate::pairing::pair(&address, move |ask| {
                let _ = tell.unbounded_send(ask);
            });
            if let Err(e) = &done {
                eprintln!("pairing: {e}");
            }
            (done.is_ok(), Live::read(Part::Bluetooth))
        });
        // (Ends as the pairing does: what tells of questions goes with it.)
        while let Some(ask) = asked.next().await {
            let _ = this.update(cx, |this, cx| {
                // Left the page meanwhile: dropping the question says no to it.
                if let Some((_, now)) = &mut this.os.settings.bluetooth_asks {
                    *now = Some(ask);
                    cx.notify();
                }
            });
        }
        let (done, live) = work.await;
        let _ = this.update(cx, |this, cx| {
            if this.os.settings.bluetooth_asks.take().is_some() {
                this.os.settings.bluetooth_said = (!done).then(|| format!("Couldn't pair with {name}. Make sure it's in pairing mode."));
            }
            if this.os.settings_part == Part::Bluetooth {
                this.os.settings.live = live;
            }
            cx.notify();
        });
    }).detach();
}

/// The code a device being paired asks about.
fn pairing_card(name: &str, ask: &crate::pairing::Ask, cx: &mut Context<Shell>) -> Div {
    use crate::pairing::Ask;
    match ask {
        Ask::Type(code) => card("", vec![row(&format!("Type {code} on {name}"), "Then press Return on it.", div().into_any_element(), true)]),
        Ask::Compare(code, answer) => {
            let (yes, no) = (answer.clone(), answer.clone());
            let button = |id: &'static str, label: &'static str, answer: crate::pairing::Answer, say: bool, cx: &mut Context<Shell>| {
                pill(id.into(), label, false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    answer.say(say);
                    if let Some((_, ask)) = &mut this.os.settings.bluetooth_asks {
                        *ask = None;
                    }
                    cx.notify();
                }))
            };
            let buttons = div().flex().gap(px(6.)).child(button("bt-code-no", "Cancel", no, false, cx)).child(button("bt-code-yes", "Pair", yes, true, cx));
            card("", vec![row(&format!("Does {name} show {code}?"), "Pair only if the codes are the same.", buttons.into_any_element(), true)])
        }
    }
}

/// "my_cat-2.png" is "My cat 2"; namiOS's own are title-cased.
pub(crate) fn wall_name(path: &str) -> String {
    if path == crate::wall::OWN {
        return "namiOS".into();
    }
    let stem = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default();
    let capital = |word: &str| {
        let mut chars = word.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    };
    if path.starts_with("/etc/backgrounds/") {
        stem.split(' ').map(capital).collect::<Vec<_>>().join(" ")
    } else {
        capital(&stem)
    }
}

pub(crate) fn wallpapers(chosen: &str) -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut walls = Vec::new();
    for dir in ["/etc/backgrounds".to_string(), format!("{home}/Pictures/Wallpapers"), format!("{home}/Pictures/Wallpaper")] {
        let mut here: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| ["svg", "png", "jpg", "jpeg", "webp"].contains(&e.to_string_lossy().to_lowercase().as_str()))).map(|p| p.to_string_lossy().into_owned()).filter(|p| !crate::wall::is_no_choice(p)).collect();
        here.sort();
        walls.extend(here);
    }
    if !chosen.is_empty() && !walls.iter().any(|w| w == chosen) {
        walls.insert(0, chosen.to_string());
    }
    walls.truncate(24);
    walls
}

fn entries_for(mime: &str) -> Vec<(String, String)> {
    entries_in(&desktop_entries(), mime)
}

struct Entry {
    id: String,
    icon: Option<String>,
    name: Option<String>,
    mimes: Option<String>,
    hidden: bool,
}

/// An app's second, hidden entry (com.google.Chrome beside google-chrome) as the one that's listed.
fn listed_as(all: &[Entry], can: &[(String, String)], id: String) -> String {
    if can.iter().any(|c| c.0 == id) {
        return id;
    }
    let name = all.iter().find(|e| e.id == id).and_then(|e| e.name.as_ref());
    can.iter().find(|c| Some(&c.1) == name).map_or(id, |c| c.0.clone())
}

fn app_icons() -> super::app_icons::Icons {
    let mut apps: Vec<(String, String, Option<String>)> = desktop_entries().into_iter().filter(|e| !e.hidden).filter_map(|e| Some((e.id, e.name?, e.icon))).collect();
    apps.sort_by_key(|a| a.1.to_lowercase());
    super::app_icons::read(data_dirs(), apps)
}

/// By desktop id, for those of `all` that have one.
fn icons_of(all: &[Entry]) -> std::collections::HashMap<String, std::path::PathBuf> {
    let dirs = data_dirs();
    super::app_icons::own_from_file();
    all.iter().filter(|e| !e.hidden).filter_map(|e| Some((e.id.clone(), crate::app_icon::of_app(&dirs, &e.id, e.icon.as_deref())?))).collect()
}

fn data_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share")).into_iter().collect();
    dirs.extend(std::env::var("XDG_DATA_DIRS").unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(std::path::PathBuf::from));
    dirs
}

/// For duplicate ids, the first in search order wins.
fn desktop_entries() -> Vec<Entry> {
    let dirs = data_dirs();
    let mut found: Vec<Entry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dir in dirs {
        for file in std::fs::read_dir(dir.join("applications")).into_iter().flatten().flatten() {
            let path = file.path();
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            // Comments may precede the main section (as in xterm's).
            let rest = text.find("[Desktop Entry]").map_or(text.as_str(), |at| &text[at..]);
            let main = rest.get(1..).and_then(|r| r.find("\n[")).map_or(rest, |end| &rest[..end + 1]);
            let field = |key: &str| main.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(str::to_string);
            let id = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            // The first entry of an id wins; if it's hidden, the app is hidden.
            if !seen.insert(id.clone()) {
                continue;
            }
            found.push(Entry { id, icon: field("Icon"), name: field("Name"), mimes: field("MimeType"), hidden: field("NoDisplay").as_deref() == Some("true") });
        }
    }
    found
}

/// All apps if `mime` is empty; sorted by name.
fn entries_in(all: &[Entry], mime: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = all
        .iter()
        .filter(|e| (mime.is_empty() || e.mimes.as_deref().is_some_and(|m| m.split(';').any(|t| t == mime))) && !e.hidden)
        .filter_map(|e| Some((e.id.clone(), e.name.clone()?)))
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found
}

fn chosen_wall() -> String {
    let text = std::fs::read_to_string(crate::nami::user_file()).unwrap_or_default();
    crate::nami::yaml(&text).ok().and_then(|u| u["namios"]["appearance"]["wallpaper"].as_str().map(crate::wall::named)).unwrap_or_default()
}

impl Live {
    pub fn read(part: Part) -> Live {
        let mut live = Live { loaded: true, ..Default::default() };
        match part {
            Part::Sound => {
                let status = run("wpctl", &["status"]);
                live.outputs = named_outputs(audio_devices(&status, "Sinks:"));
                live.inputs = crate::sound::inputs();
                if live.inputs.is_empty() {
                    live.inputs = audio_devices(&status, "Sources:");
                }
                // Exclude Settings' own stream (its level meter).
                live.streams = streams_in(&status).into_iter().filter(|(_, name)| name != "Settings").filter_map(|(id, name)| {
                    let (level, muted) = level_of(&id)?;
                    Some((id, name, level, muted))
                }).collect();
                live.output_level = level_of(OUTPUT);
                live.input_level = level_of(INPUT);
            }
            Part::Displays => {
                live.screens = super::displays::read();
                live.screens_mode = super::displays::screens_mode();
                live.brightness = super::brightness::read(&live.screens);
            }
            Part::Privacy => live.privacy = super::privacy::read(),
            Part::Agent => live.agents = super::agents::read(),
            Part::DateTime => live.datetime = super::datetime::read(),
            Part::Sharing => live.sharing = super::sharing::read(),
            Part::Accounts => live.accounts = super::accounts::read(),
            Part::Phone => live.phone = super::phone::read(),
            Part::Storage => live.storage = Some(super::storage::read()),
            Part::Appearance => {
                live.walls = wallpapers(&chosen_wall());
                live.themes = crate::themes::all();
                live.icons = app_icons();
                live.designs = crate::designs::all();
            }
            Part::Components => {
                live.walls = wallpapers(&chosen_wall());
                live.designs = crate::designs::all();
                live.components = crate::component_files::all();
            }
            Part::MenuBar => live.components = crate::component_files::all(),
            Part::Power => {
                let limit = std::thread::spawn(|| run("/etc/namios/cpu-limit", &["status"]).trim().parse().ok());
                live.battery_now = now_battery();
                live.battery_story = has_battery().then(super::battery::Story::read);
                (live.mode, live.modes) = power_profiles().unwrap_or_else(|| {
                    let mode = run("powerprofilesctl", &["get"]).trim().to_string();
                    let modes = if mode.is_empty() { Vec::new() } else { run("powerprofilesctl", &["list"]).lines().filter_map(|l| l.trim().trim_start_matches("* ").strip_suffix(':').map(str::to_string)).collect() };
                    (mode, modes)
                });
                live.processor_limit = limit.join().ok().flatten();
            }
            Part::Network => {
                // nmcli takes ~50 ms per call.
                let (radio, devices, networking, list, connections, known, tailscale, dns) = std::thread::scope(|s| {
                    let radio = s.spawn(|| run("nmcli", &["radio", "wifi"]));
                    let networking = s.spawn(|| run("nmcli", &["networking"]));
                    let list = s.spawn(|| run("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "no"]));
                    let connections = s.spawn(|| run("nmcli", &["-t", "-f", "NAME,TYPE,ACTIVE", "connection", "show"]));
                    let known = s.spawn(crate::wifi::known);
                    let tailscale = s.spawn(super::tailscale::read);
                    let dns = s.spawn(super::dns::read);
                    let devices = run("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION,DEVICE", "device"]);
                    let said = |h: std::thread::ScopedJoinHandle<'_, String>| h.join().unwrap_or_default();
                    (said(radio), devices, said(networking), said(list), said(connections), known.join().unwrap_or_default(), tailscale.join().unwrap_or_default(), dns.join().unwrap_or_default())
                });
                live.networking_off = networking.trim() == "disabled";
                if devices.lines().any(|l| l.starts_with("wifi:")) {
                    live.wifi = Some(radio.trim() == "enabled");
                    let mut seen: Vec<String> = Vec::new();
                    for line in list.lines() {
                        let f = fields(line);
                        if f.len() >= 4 && !f[1].is_empty() && !seen.contains(&f[1]) {
                            seen.push(f[1].clone());
                            live.networks.push((f[1].clone(), f[2].parse().unwrap_or(0), !f[3].is_empty(), f[0] == "*"));
                            if crate::wifi::enterprise(&f[3]) {
                                live.enterprise.push(f[1].clone());
                            }
                        }
                    }
                }
                live.known = known;
                live.wired = devices.lines().map(fields).filter(|f| f.len() >= 4 && f[0] == "ethernet").map(|f| (f[2].clone(), f[1].clone(), f[3].clone())).collect();
                live.tailscale = tailscale;
                live.dns = dns;
                for line in connections.lines() {
                    let f = fields(line);
                    if f.len() >= 3 {
                        if f[1] == "vpn" || f[1] == "wireguard" {
                            live.vpns.push((f[0].clone(), f[2] == "yes"));
                        }
                    }
                }
            }
            Part::Bluetooth => {
                let shown = bluetooth(&["show"]);
                if shown.contains("Powered:") {
                    live.bluetooth = Some(shown.contains("Powered: yes"));
                    let names = |which: &[&str]| -> Vec<(String, String)> { bluetooth(which).lines().filter_map(|l| { let mut w = l.splitn(3, ' '); (w.next()? == "Device").then_some(())?; Some((w.next()?.to_string(), w.next().unwrap_or("").to_string())) }).collect() };
                    let (paired, connected, all, airpods, near) = std::thread::scope(|s| {
                        let paired = s.spawn(|| names(&["devices", "Paired"]));
                        let connected = s.spawn(|| names(&["devices", "Connected"]));
                        let airpods = s.spawn(crate::pods::read);
                        let near = s.spawn(super::nearby::read);
                        let all = names(&["devices"]);
                        (paired.join().unwrap_or_default(), connected.join().unwrap_or_default(), all, airpods.join().unwrap_or_default(), near.join().unwrap_or_default())
                    });
                    live.devices = all.into_iter().map(|(id, name)| { let (p, c) = (paired.iter().any(|d| d.0 == id), connected.iter().any(|d| d.0 == id)); (id, name, p, c) }).collect();
                    live.devices.sort_by_key(|d| (!d.3, !d.2, d.1.clone()));
                    live.airpods = airpods;
                    let paired_models: Vec<u16> = live.airpods.iter().map(|p| p.model).collect();
                    live.nearby = super::nearby::arrange(near, &paired_models);
                }
            }
            Part::Startup => {
                let all = desktop_entries();
                (live.all_apps, live.app_icons) = (entries_in(&all, ""), icons_of(&all));
                live.startup = super::startup::Places::here().map(|p| p.read()).unwrap_or_default();
                super::startup::ask_systemd(&mut live.startup);
                // (An entry has its own icon's name; an app that's listed, its app's.)
                let dirs = data_dirs();
                for i in &live.startup {
                    if let Some(icon) = i.icon.as_deref().and_then(|n| crate::app_icon::of(&dirs, n)) {
                        live.app_icons.entry(format!("{}.desktop", i.id)).or_insert(icon);
                    }
                }
            }
            Part::Shortcuts => live.binds = crate::shortcuts::bound(),
            Part::Keyboard => {
                live.layout_names = super::settings::keyboards_and_variants();
                live.computer_layout = computer_layout();
            }
            Part::Printers => {
                if crate::bounded::output(std::process::Command::new("lpstat").arg("-h"), std::time::Duration::from_secs(3)).is_some() {
                    live.printers = Some(run("lpstat", &["-e"]).lines().map(|name| (name.to_string(), run("lpstat", &["-p", name]).split('.').next().unwrap_or("").replace(&format!("printer {name} "), "").trim().to_string())).collect());
                }
            }
            Part::DefaultApps => {
                // xdg-mime takes ~100 ms, over a second for a type no app opens, so those are skipped.
                let all = desktop_entries();
                live.app_icons = icons_of(&all);
                live.apps = std::thread::scope(|s| {
                    let asked: Vec<_> = KINDS.iter().map(|(key, label, mime)| {
                        let can = entries_in(&all, mime);
                        let now = (!can.is_empty()).then(|| s.spawn(move || run("xdg-mime", &["query", "default", mime]).trim().to_string()));
                        (*key, *label, can, now)
                    }).collect();
                    asked.into_iter().map(|(key, label, can, now)| {
                        let now = now.and_then(|n| n.join().ok()).unwrap_or_default();
                        let now = listed_as(&all, &can, now);
                        (key, label, can, now)
                    }).collect()
                });
            }
            _ => {}
        }
        live
    }
}

pub(super) fn plain_rows(g: &Shell, part: Part, cx: &mut Context<Shell>) -> Vec<Div> {
    plain_rows_led(g, part, None, cx)
}

/// Lead is (card, label, hint, control).
fn plain_rows_led(g: &Shell, part: Part, mut lead: Option<(&str, &str, &str, AnyElement)>, cx: &mut Context<Shell>) -> Vec<Div> {
    let mut cards: Vec<&str> = Vec::new();
    if let Some((title, ..)) = &lead {
        if !SETTINGS.iter().any(|s| s.part == part && s.card == *title && applies(s)) {
            cards.push(title);
        }
    }
    // Layouts' card is drawn with its list; Keys' comes first on its page.
    for s in SETTINGS.iter().filter(|s| s.part == part && !matches!(s.card, "Layouts" | "Keys" | "Wallpaper" | "Trackpad Gestures") && applies(s)) {
        if !cards.contains(&s.card) {
            cards.push(s.card);
        }
    }
    cards.into_iter().map(|title| {
        if title == "Hot Corners" {
            return card(title, vec![hot_corners(g, cx)]);
        }
        let list: Vec<&'static Setting> = SETTINGS.iter().filter(|s| s.part == part && s.card == title && applies(s) && !waiting(g, s)).collect();
        let n = list.len();
        let after = title == "Sound Effects";
        let led = lead.take_if(|(t, ..)| *t == title).map(|(_, label, hint, control)| row(label, hint, control, n == 0 || after));
        let led_last = after && led.is_some();
        let rows = list.into_iter().enumerate().map(|(i, s)| setting_row(g, s, s.hint, i + 1 == n && !led_last, cx));
        let rows: Vec<Div> = if after { rows.chain(led).collect() } else { led.into_iter().chain(rows).collect() };
        card(if title == "On Power Adapter" && !has_battery() { "Screen & Sleep" } else { title }, rows)
    }).collect()
}

fn app_row(icon: AnyElement, name: &str, control: AnyElement, last: bool) -> Div {
    crate::look::group_row(last)
        .child(div().flex().items_center().gap(px(10.)).flex_1().min_w_0().child(icon).child(div().flex_1().min_w_0().text_size(px(text::BODY)).child(crate::tip::cut(name.to_string()))))
        .child(div().flex_none().child(control))
}

/// What starts at login: apps, your services, and the system's own.
fn startup(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    use super::startup::{self, From, Item, Places};
    let live = &g.os.settings.live;
    let (apps, icons) = (live.all_apps.clone(), live.app_icons.clone());
    let chosen: Vec<String> = at(&g.user, &["namios", "startup"]).as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    let mut items = startup::merged(live.startup.clone(), &chosen, &startup::services_in(&g.user));
    let app = |id: &str| apps.iter().find(|(a, _)| a.trim_end_matches(".desktop").eq_ignore_ascii_case(id));
    for i in &mut items {
        if i.from == From::Nami {
            match app(&i.id) {
                Some((_, name)) => i.name = name.clone(),
                None => i.missing = true,
            }
        }
    }
    items.sort_by_key(|i| i.name.to_lowercase());
    let rest: Vec<(String, String)> = apps.iter().filter(|(id, _)| !items.iter().any(|i| i.id.eq_ignore_ascii_case(id.trim_end_matches(".desktop")))).cloned().collect();
    let icon_of = |id: &str| icons.get(&format!("{id}.desktop")).or_else(|| icons.iter().find(|(k, _)| k.trim_end_matches(".desktop").eq_ignore_ascii_case(id)).map(|(_, v)| v)).cloned();
    let rows = |items: Vec<Item>, cx: &mut Context<Shell>| {
        let n = items.len();
        items.into_iter().enumerate().map(|(at, i)| {
            let found = icon_of(&i.id);
            // (A service has no icon: one sign for all, not a letter each.)
            let icon = if found.is_none() && (i.system || matches!(i.from, From::Service { .. })) {
                div().size(px(26.)).flex_none().flex().items_center().justify_center().rounded(crate::look::round(7.)).bg(rgb(color::soft())).child(glyph("settings", 15., color::muted())).into_any_element()
            } else {
                crate::ui::icon(found.as_deref(), &i.name, 26.).into_any_element()
            };
            let said = if i.missing { "Not installed" } else if i.failed { "Didn't start" } else { "" };
            let control = match &i.from {
                From::Service { nami: true } => div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("In user.nami").into_any_element(),
                _ => {
                    let (on, item, list) = (i.on, i.clone(), chosen.clone());
                    said_switch(switch(ElementId::Name(format!("startup-{}", i.id).into()), on), &i.name, on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                        let mut list = list.clone();
                        // Its entry's switch is enough to start it: never listed as well.
                        let lists = if on { item.listed } else { item.from == From::Nami };
                        if lists {
                            list.retain(|a| !a.eq_ignore_ascii_case(&item.id));
                            if !on {
                                list.push(item.id.clone());
                            }
                            setup::set_now(this, json!(["namios", "startup"]), json!(list), cx);
                        }
                        let live = &mut this.os.settings.live.startup;
                        // (Before it's read again: one taken out of the list stays in view.)
                        if !live.iter().any(|l| l.id == item.id) {
                            live.push(Item { listed: false, ..item.clone() });
                        }
                        live.iter_mut().filter(|l| l.id == item.id).for_each(|l| l.on = !on);
                        let item = item.clone();
                        Shell::later(cx, move || {
                            let Some(places) = Places::here() else { return Ok(()) };
                            if item.from == From::Nami {
                                return places.app(&item.id, !on).map_err(|e| e.to_string());
                            }
                            places.switch(&item, !on)?;
                            // (systemd makes its services of the entries again.)
                            crate::bounded::text("systemctl", &["--user", "daemon-reload"], std::time::Duration::from_secs(5));
                            Ok(())
                        }, |this, done: Result<(), String>, cx| {
                            this.problem = done.err().map(crate::Problem::under("Couldn't change the setting."));
                            acted(Part::Startup, || {}, cx);
                        });
                    })).into_any_element()
                }
            };
            let said = (!said.is_empty()).then(|| div().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(said));
            // Where it's from, for whoever wants to know.
            let from = match &i.from {
                From::Nami => "user.nami".to_string(),
                From::Entry(file, _) => file.display().to_string(),
                From::Service { .. } | From::Shared => i.id.clone(),
            };
            let icon = div().id(ElementId::Name(format!("startup-from-{}", i.id).into())).tip(from).child(icon).into_any_element();
            app_row(icon, &i.name, div().flex().items_center().gap(px(10.)).children(said).child(control).into_any_element(), at + 1 == n)
        }).collect::<Vec<Div>>()
    };
    let (services, others): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| matches!(i.from, From::Service { .. }));
    let (system, yours): (Vec<Item>, Vec<Item>) = others.into_iter().partition(|i| i.system);
    let yours = rows(yours, cx);
    let adding = g.os.settings.startup_adding;
    let add = pill("startup-add".into(), if adding { "Done" } else { "Add App…" }, !adding).stop(cx).on_click(cx.listener(|this, _, _, cx| {
        this.os.settings.startup_adding = !this.os.settings.startup_adding;
        cx.notify();
    }));
    let body = body.child(div().flex().justify_end().child(add));
    if adding {
        let n = rest.len();
        let all = rest.into_iter().enumerate().map(|(at, (id, name))| {
            let id = id.trim_end_matches(".desktop").to_string();
            let (icon, list) = (crate::ui::icon(icon_of(&id).as_deref(), &name, 26.), chosen.clone());
            let add = pill(ElementId::Name(format!("startup-add-{id}").into()), "Add", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                let list: Vec<String> = list.iter().cloned().chain([id.clone()]).collect();
                this.os.settings.startup_adding = false;
                setup::set_now(this, json!(["namios", "startup"]), json!(list), cx);
            }));
            app_row(icon, &name, add.into_any_element(), at + 1 == n)
        }).collect::<Vec<Div>>();
        return body.child(card("Add App", if all.is_empty() { vec![quiet_row("No apps to choose from.")] } else { all }));
    }
    let (services, system) = (rows(services, cx), rows(system, cx));
    body.child(card("Apps", if yours.is_empty() { vec![quiet_row("No apps open at login.")] } else { yours }))
        .children((!services.is_empty()).then(|| card("Your Services", services)))
        .children((!system.is_empty()).then(|| card("System", system)))
        .child(crate::look::footnote("Changes apply the next time you log in."))
}

/// A screen, with what each corner does beside it.
fn hot_corners(g: &Shell, cx: &mut Context<Shell>) -> Div {
    let mut corner = |word: &str| SETTINGS.iter().find(|s| s.path == ["namios", "hot-corners", word]).map(|s| control(g, s, cx));
    let [tl, tr, bl, br] = ["top-left", "top-right", "bottom-left", "bottom-right"].map(&mut corner);
    let used = |word: &str| at(&g.user, &["namios", "hot-corners", word]).as_str().is_some_and(|v| v != "off");
    let wall = g.os.settings.previews.get(&overview_wallpaper()).cloned();
    let side = |top: Option<AnyElement>, bottom: Option<AnyElement>, right: bool| {
        div().flex_1().min_w_0().h(px(124.)).flex().flex_col().justify_between().when(right, |d| d.items_start()).when(!right, |d| d.items_end()).children(top).children(bottom)
    };
    let screen = super::choice_art::corners(wall, [used("top-left"), used("top-right"), used("bottom-left"), used("bottom-right")]);
    div().flex().items_center().gap(px(14.)).p(px(crate::look::shape::MODULE_INSET)).py(px(16.)).child(side(tl, bl, false)).child(screen).child(side(tr, br, true))
}

fn section(title: &'static str) -> Div {
    div().pt(px(8.)).px(px(crate::look::shape::MODULE_INSET)).type_size(text::SECTION).font_weight(FontWeight::SEMIBOLD).child(title)
}

fn page(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let part = g.os.settings_part;
    if let Some(view) = g.os.component.clone().filter(|_| part == Part::Components) {
        return div().child(view);
    }
    let body = div().flex().flex_col().gap(px(18.));
    let others = crate::namios::shared::roles::others_shell();
    // Asked for by name, as `nami desktop settings dock` does.
    if let Some(package) = others.filter(|_| of_our_shell(part)) {
        return body.child(others_shell_line(package));
    }
    // Until read, show Loading rather than "none".
    let reads = matches!(part, Part::Agent | Part::Appearance | Part::Network | Part::Bluetooth | Part::Phone | Part::Sound | Part::Power | Part::Privacy | Part::Displays | Part::Startup | Part::DefaultApps | Part::Printers | Part::Components | Part::DateTime | Part::Shortcuts | Part::Sharing | Part::Accounts);
    if reads && !g.os.settings.live.loaded {
        return body.child(crate::motion::looking("looking", "Loading…"));
    }
    if part == Part::Components {
        super::component_gallery::prepare(g, cx);
        super::community_shelf::prepare(g, cx);
        super::studio::prepare(g, cx);
    }
    if matches!(part, Part::Appearance | Part::Components) && others.is_none() {
        previews_follow_look(g, cx);
    }
    match part {
        Part::Terminal => body.child(setup::terminal(g, cx)),
        Part::Computer => body.child(super::settings::computer(g, cx)),
        Part::Privacy => body.child(super::privacy::render(g, cx)),
        Part::Agent => super::agents::page(g, body, cx),
        Part::Appearance => {
            let chosen = crate::wall::named(at(&g.user, &["namios", "appearance", "wallpaper"]).as_str().unwrap_or(crate::wall::default()));
            let tiles = g.os.settings.live.walls.clone().into_iter().map(|wall| {
                let on = wall == chosen;
                let value = wall.clone();
                let preview = g.os.settings.previews.get(&wall).cloned();
                let name = wall_name(&wall);
                div()
                    .id(ElementId::Name(format!("wall-{wall}").into()))
                    .w(px(144.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .press()
                    .role(gpui::Role::RadioButton)
                    .aria_label(format!("Wallpaper: {name}"))
                    .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                    .stop(cx).on_click(cx.listener(move |this, _, _, cx| setup::set_now(this, json!(["namios", "appearance", "wallpaper"]), json!(value.clone()), cx)))
                    .child(super::choice_art::ringed(on, div().w(px(136.)).h(px(85.)).rounded(crate::look::round(crate::look::shape::ROW)).bg(color::push()).when_some(preview, |d, picture| d.child(gpui::img(picture).size_full().rounded(crate::look::round(crate::look::shape::ROW)).object_fit(gpui::ObjectFit::Cover)))))
                    .child(super::choice_art::caption(name, on))
            });
            let more = pill("wall-choose".into(), "Choose Picture…", false).stop(cx).on_click(cx.listener(|_, _, _, cx| choose_wallpaper(cx)));
            let mut walls = vec![div().flex().flex_col().gap(px(10.)).p(px(crate::look::shape::MODULE_INSET)).child(div().flex().flex_wrap().gap(px(12.)).children(tiles)).child(div().flex().child(more)).border_b_1().border_color(color::hairline())];
            walls.extend(SETTINGS.iter().filter(|s| s.part == part && s.card == "Wallpaper").map(|s| setting_row(g, s, "", true, cx)));
            let wallpaper = card("Wallpaper", walls);
            let now_accent = crate::themes::accent_or_default(at(&g.user, &["namios", "appearance", "accent"]).as_str()).to_string();
            let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
            // A design with colors of its own has them first, and they're in use while no theme is picked.
            let design = crate::designs::of(crate::designs::named(&g.user["namios"]["appearance"]));
            let brought = design.colors.map(|c| crate::themes::Theme { id: String::new(), name: design.name.clone(), light: c.light, dark: c.dark, own: false });
            let now_theme = at(&g.user, &["namios", "appearance", "theme"]).as_str().unwrap_or(if brought.is_some() { "" } else { "nami" }).to_string();
            // The slate swatch shows the current theme's own accent.
            let own = brought.iter().chain(&g.os.settings.live.themes).find(|t| t.id == now_theme).map(|t| (t.light[6], t.dark[6]));
            let accents = div().flex().flex_wrap().gap(px(8.)).children(crate::themes::ACCENTS.iter().map(|(id, _, light, on_dark)| {
                let id = *id;
                let on = id == now_accent;
                let (light, on_dark) = match own {
                    Some((l, d)) if id == crate::themes::DEFAULT_ACCENT => (l, d),
                    _ => (*light, *on_dark),
                };
                div()
                    .id(ElementId::Name(format!("accent-{id}").into()))
                    .size(px(26.))
                    .rounded_full()
                    .cursor_pointer()
                    .press()
                    .border_2()
                    .border_color(if on { rgb(color::text()) } else { gpui::rgba(0) })
                    .bg(rgb(if dark { on_dark } else { light }))
                                        .stop(cx).on_click(cx.listener(move |this, _, _, cx| setup::set_now(this, json!(["namios", "appearance", "accent"]), json!(id), cx)))
            }));
            let accent = row("Accent", "", accents.into_any_element(), true);
            // High Contrast is an Accessibility switch, not a theme.
            let brings = brought.is_some();
            let theme_tiles = brought.iter().chain(&g.os.settings.live.themes).filter(|t| t.id != crate::themes::HIGH_CONTRAST).map(|theme| {
                let id = theme.id.clone();
                let on = theme.id == now_theme;
                let c = if dark { theme.dark } else { theme.light };
                let swatch = |colour: u32| div().flex_1().h_full().bg(rgb(colour));
                div()
                    .id(ElementId::Name(format!("theme-{id}").into()))
                    .w(px(124.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .press()
                    .role(gpui::Role::RadioButton)
                    .aria_label(format!("Theme: {}", theme.name))
                    .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                    .stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                        // A theme brings its own accent, so a picked one is cleared.
                        if at(&this.user, &["namios", "appearance", "accent"]).as_str().is_some_and(|a| a != crate::themes::DEFAULT_ACCENT) {
                            setup::set_now(this, json!(["namios", "appearance", "accent"]), Value::Null, cx);
                        }
                        setup::set_now(this, json!(["namios", "appearance", "theme"]), if id.is_empty() || id == "nami" && !brings { Value::Null } else { json!(id.clone()) }, cx)
                    }))
                    .child(super::choice_art::ringed(on, div().w(px(116.)).h(px(40.)).flex().child(swatch(c[1]).rounded_l(crate::look::round(crate::look::shape::ROW))).child(swatch(c[0])).child(swatch(c[2])).child(swatch(c[4])).child(swatch(c[6]).rounded_r(crate::look::round(crate::look::shape::ROW)))))
                    .child(super::choice_art::caption(theme.name.clone(), on))
            }).collect::<Vec<_>>();
            let add_theme = pill("theme-add".into(), "Add Theme File…", false).stop(cx).on_click(cx.listener(|_, _, _, cx| choose_theme(cx)));
            let themes = card("Colors", vec![div().flex().flex_col().gap(px(10.)).p(px(crate::look::shape::MODULE_INSET)).child(div().flex().flex_wrap().gap(px(12.)).children(theme_tiles)).child(div().flex().child(add_theme)).border_b_1().border_color(color::hairline()), accent]);
            body.child(themes).child(super::app_icons::render(g, cx)).children(others.is_none().then_some(wallpaper)).children(plain_rows(g, part, cx)).children(others.map(others_shell_line))
        }
        Part::Power => {
            let (mut modes, mode) = (g.os.settings.live.modes.clone(), g.os.settings.live.mode.clone());
            modes.sort_by_key(|m| ["power-saver", "balanced", "performance"].iter().position(|k| *k == m.as_str()).unwrap_or(3));
            let plain = plain_rows(g, part, cx);
            let power_mode = (!modes.is_empty()).then(|| {
                let choices = crate::look::segments().children(modes.into_iter().map(|m| {
                    let label = match m.as_str() {
                        "power-saver" => "Low Power",
                        "balanced" => "Balanced",
                        "performance" => "Performance",
                        other => other,
                    }.to_string();
                    let value = m.clone();
                    let on = m == mode;
                    crate::look::segment(ElementId::Name(format!("mode-{m}").into()), label.clone(), on).role(gpui::Role::RadioButton).aria_label(format!("Power mode: {label}")).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False }).stop(cx).on_click(cx.listener(move |_, _, _, cx| {
                        act(Part::Power, "powerprofilesctl", vec!["set".into(), value.clone()], cx);
                    }))
                }));
                card("", vec![row("Power mode", "", choices.into_any_element(), true)])
            });
            let limit = g.os.settings.live.processor_limit;
            let right_now = card("", vec![row("Processor speed", "", div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(match limit {
                Some(100) => "Full speed".to_string(),
                Some(p) => format!("Limited to {p}%"),
                None => "Can't be limited".to_string(),
            }).into_any_element(), true)]);
            let muted_value = |text: String| div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(text).into_any_element();
            let story = g.os.settings.live.battery_story.clone();
            let battery = g.os.settings.live.battery_now.clone().map(|b| {
                let health = story.as_ref().and_then(|s| s.health.clone());
                let draw = story.as_ref().and_then(|s| s.draw);
                let mut rows = vec![row("Status", "", muted_value(b.said), health.is_none() && draw.is_none())];
                if let Some(d) = draw {
                    let value = div().text_size(px(text::CALLOUT)).text_color(rgb(if d.charging { color::good() } else { color::bad() })).child(d.said()).into_any_element();
                    rows.push(row("Power", "", value, health.is_none()));
                }
                if let Some(h) = health {
                    rows.push(row("Battery health", "", muted_value(h.condition().to_string()), false));
                    rows.push(row("Maximum capacity", &h.said(), muted_value(format!("{}%", h.percent)), h.cycles.is_none()));
                    if let Some(cycles) = h.cycles {
                        rows.push(row("Cycle count", "", muted_value(cycles.to_string()), true));
                    }
                }
                card("Battery", rows)
            });
            let charts = story.map(|s| super::battery::cards(g, &s, cx)).unwrap_or_default();
            body.children(battery).children(charts).children(power_mode).children(plain).child(right_now)
        }
        Part::Network => {
            let live = &g.os.settings.live;
            let (wifi, networks, known, wired, vpns) = (live.wifi, live.networks.clone(), live.known.clone(), live.wired.clone(), live.vpns.clone());
            let asking = g.os.settings.asking.clone();
            let field = g.os.settings.wifi_password.clone();
            let (identity, domain) = (g.os.settings.wifi_identity.clone(), g.os.settings.wifi_domain.clone());
            let enterprise = live.enterprise.clone();
            let unchecked = domain.read(cx).content.trim().is_empty();
            let wifi_card = wifi.filter(|_| !live.networking_off).map(|on| {
                let toggle = said_switch(switch("wifi-on".into(), on), "Wi-Fi", on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.os.settings.live.wifi = Some(!on);
                    act(Part::Network, "nmcli", ["radio", "wifi", if on { "off" } else { "on" }].map(String::from).to_vec(), cx);
                    cx.notify();
                }));
                let mut rows = vec![row("Use Wi-Fi", "", toggle.into_any_element(), !on)];
                if on {
                    let n = networks.len();
                    // Still scanning; shown after a delay so a fast result never flashes it.
                    if n == 0 {
                        rows.push(div().flex().items_center().min_h(px(crate::look::shape::GROUP_ROW)).px(px(crate::look::shape::MODULE_INSET)).py(px(6.)).child(crate::motion::looking("wifi-looking", "Searching for networks…")));
                    }
                    for (i, (name, signal, secured, in_use)) in networks.into_iter().enumerate() {
                        let last = i + 1 == n;
                        let is_known = known.contains(&name);
                        let said = format!("Signal {signal}%{}", if secured { ", Secured" } else { "" });
                        let marks = div().id(ElementId::Name(format!("net-signal-{name}").into())).flex().items_center().gap(px(8.)).role(gpui::Role::Image).aria_label(said).when(secured, |d| d.child(glyph("lock", 12., color::muted()))).child(crate::ui::signal_bars(signal));
                        let target = name.clone();
                        let joining = g.os.settings.wifi_joining.as_deref() == Some(name.as_str());
                        let press = pill(ElementId::Name(format!("net-{name}").into()), if in_use { "Disconnect" } else if joining { "Connecting…" } else { "Connect" }, false).stop(cx).child(crate::look::placed("wifi-connect")).on_click(cx.listener(move |this, _, window, cx| {
                            this.os.settings.wifi_said = None;
                            if in_use {
                                std::thread::spawn(crate::wifi::leave);
                            } else if this.os.settings.wifi_joining.is_some() {
                                return;
                            } else if secured && !is_known {
                                this.os.settings.asking = Some(target.clone());
                                this.os.settings.wifi_password.update(cx, |f, cx| f.set(cx, ""));
                                let first = if this.os.settings.live.enterprise.contains(&target) { &this.os.settings.wifi_identity } else { &this.os.settings.wifi_password };
                                let handle = gpui::Focusable::focus_handle(first.read(cx), cx);
                                window.focus(&handle, cx);
                            } else {
                                this.os.settings.asking = None;
                                join_wifi(this, target.clone(), None, cx);
                            }
                            cx.notify();
                        }));
                        rows.push(row(&name, "", div().flex().items_center().gap(px(12.)).child(marks).child(connected_or(in_use, press)).into_any_element(), last && asking.as_deref() != Some(name.as_str())));
                        if asking.as_deref() == Some(name.as_str()) {
                            let target = name.clone();
                            let join = pill(ElementId::Name(format!("join-{name}").into()), "Join", true).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                                join_asked(this, target.clone(), cx);
                                cx.notify();
                            }));
                            let target = name.clone();
                            let enter = cx.listener(move |this: &mut Shell, event: &gpui::KeyDownEvent, _, cx| {
                                if event.keystroke.key == "enter" {
                                    join_asked(this, target.clone(), cx);
                                    cx.notify();
                                }
                            });
                            let cancel = pill(ElementId::Name(format!("join-not-{name}").into()), "Cancel", false).stop(cx).on_click(cx.listener(|this, _, _, cx| {
                                this.os.settings.asking = None;
                                cx.notify();
                            }));
                            if enterprise.contains(&name) {
                                // 802.1X: a name, the password, and the domain whose certificate is trusted.
                                let fields = div().flex_1().flex().flex_col().gap(px(6.)).child(identity.clone()).child(field.clone()).child(domain.clone()).when(unchecked, |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::wifi::UNCHECKED)));
                                rows.push(crate::look::group_row(last).on_key_down(enter).py(px(8.)).items_start().child(fields).child(div().flex().flex_none().gap(px(6.)).child(cancel).child(join)));
                            } else {
                                rows.push(crate::look::group_row(last).on_key_down(enter).child(div().flex_1().child(field.clone())).child(div().flex().flex_none().gap(px(6.)).child(cancel).child(join)));
                            }
                        }
                    }
                }
                if let Some(said) = g.os.settings.wifi_said.clone() {
                    rows.push(div().px(px(crate::look::shape::MODULE_INSET)).py(px(10.)).text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child(said));
                }
                card("Wi-Fi", rows)
            });
            let off = live.networking_off;
            let cable = (!wired.is_empty() && !off).then(|| {
                let n = wired.len();
                card("Ethernet", wired.into_iter().enumerate().map(|(i, (name, state, device))| {
                    let up = state.starts_with("connected");
                    let (label, hint) = match () {
                        _ if up => (if name.is_empty() { "Ethernet".to_string() } else { name.clone() }, ""),
                        _ if state.starts_with("unavailable") => ("Ethernet".to_string(), "No cable connected."),
                        _ if state.starts_with("connecting") => ("Ethernet".to_string(), ""),
                        _ => ("Ethernet".to_string(), "Cable connected but not in use."),
                    };
                    let control = if state.starts_with("unavailable") {
                        div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Not Connected").into_any_element()
                    } else {
                        let joining = state.starts_with("connecting");
                        connected_or(up, pill(ElementId::Name(format!("cable-{device}").into()), if up { "Disconnect" } else if joining { "Connecting…" } else { "Connect" }, false).stop(cx).child(crate::look::placed("cable-connect")).on_click(cx.listener(move |_, _, _, cx| {
                            act(Part::Network, "nmcli", vec!["device".into(), (if up { "disconnect" } else { "connect" }).into(), device.clone()], cx);
                        })))
                    };
                    row(&label, hint, control, i + 1 == n)
                }).collect())
            });
            let turned_off = off.then(|| {
                let on = pill("network-on".into(), "Turn On", false).stop(cx).child(crate::look::placed("network-on")).on_click(cx.listener(|_, _, _, cx| {
                    act(Part::Network, "nmcli", ["networking", "on"].map(String::from).to_vec(), cx);
                }));
                card("", vec![row("Networking is off", "Wi-Fi and Ethernet are turned off, so there's no internet connection.", on.into_any_element(), true)])
            });
            let vpn = (!vpns.is_empty()).then(|| {
                let n = vpns.len();
                card("VPN", vpns.into_iter().enumerate().map(|(i, (name, on))| {
                    let target = name.clone();
                    let toggle = said_switch(switch(ElementId::Name(format!("vpn-{name}").into()), on), &name, on).stop(cx).on_click(cx.listener(move |_, _, _, cx| {
                        act(Part::Network, "nmcli", vec!["connection".into(), (if on { "down" } else { "up" }).into(), target.clone()], cx);
                    }));
                    row(&name, "", toggle.into_any_element(), i + 1 == n)
                }).collect())
            });
            let none = wifi_card.is_none() && cable.is_none() && vpn.is_none() && turned_off.is_none();
            let tailscale = (!off).then(|| super::tailscale::cards(g, cx)).unwrap_or_default();
            let dns = (!off).then(|| super::dns::cards(g, cx)).flatten();
            body.children(turned_off).children(wifi_card).children(cable).children(dns).children(vpn).children(tailscale).when(none, |d| d.child(card("", vec![quiet_row("This computer has no network adapters.")])))
        }
        Part::Bluetooth => match g.os.settings.live.bluetooth {
            None => body.child(card("", vec![quiet_row("This computer has no Bluetooth.")])),
            Some(on) => {
                let devices = g.os.settings.live.devices.clone();
                let toggle = said_switch(switch("bluetooth-on".into(), on), "Bluetooth", on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.os.settings.live.bluetooth = Some(!on);
                    this.os.settings.bluetooth_said = None;
                    act(Part::Bluetooth, "bluetoothctl", ["power", if on { "off" } else { "on" }].map(String::from).to_vec(), cx);
                    cx.notify();
                }));
                let looking = g.os.settings.bluetooth_looking;
                let look = pill("bluetooth-scan".into(), if looking { "Searching…" } else { "Search for Devices" }, looking).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    if !this.os.settings.bluetooth_looking {
                        this.os.settings.bluetooth_looking = true;
                        cx.spawn(async move |this, cx| {
                            // Both radios, so devices in classic pairing mode are found too.
                            cx.background_executor().spawn(async { super::nearby::look(20) }).await;
                            let _ = this.update(cx, |this, cx| {
                                this.os.settings.bluetooth_looking = false;
                                cx.notify();
                            });
                        }).detach();
                        cx.notify();
                    }
                }));
                let power = card("", vec![row("Bluetooth", "", toggle.into_any_element(), !on), ].into_iter().chain(on.then(|| row("New devices", "Put the device in pairing mode, then search.", look.into_any_element(), true))).collect());
                // Computed before the rows below borrow `cx`.
                let pairing = g.os.settings.pods_pairing.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(65));
                let pods_near: Vec<Div> = g.os.settings.live.nearby.airpods.iter().map(|p| nearby_airpods(p, pairing, cx)).collect();
                let paired: Vec<_> = devices.into_iter().filter(|d| d.2).collect();
                let pairing_now = g.os.settings.bluetooth_asks.as_ref().map(|(name, _)| name.clone());
                let asks = g.os.settings.bluetooth_asks.clone().and_then(|(name, ask)| Some(pairing_card(&name, &ask?, cx)));
                let rows_of = |list: Vec<(String, String, bool, bool)>, more: bool| -> Vec<Div> {
                    let n = list.len();
                    list.into_iter().enumerate().map(|(i, (id, name, paired, connected))| {
                        let (one, two) = (id.clone(), id.clone());
                        let shown = if name.is_empty() { "Unnamed device".to_string() } else { name.clone() };
                        let address = if name.is_empty() { id.clone() } else { String::new() };
                        let forget_name = shown.clone();
                        let forget = paired.then(|| pill(ElementId::Name(format!("bt-forget-{id}").into()), "Forget", false).stop(cx).on_click(cx.listener(move |_, _, _, cx| {
                            ask_bluetooth(format!("timeout 10 bluetoothctl remove {two}"), format!("Couldn't forget {forget_name}."), cx);
                        })));
                        let press_name = shown.clone();
                        let press = pill(ElementId::Name(format!("bt-{id}").into()), if connected { "Disconnect" } else if paired { "Connect" } else if pairing_now.as_deref() == Some(shown.as_str()) { "Pairing…" } else { "Pair" }, false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                            this.os.settings.bluetooth_said = None;
                            if !connected && !paired {
                                // One at a time.
                                if this.os.settings.bluetooth_asks.is_none() {
                                    this.os.settings.bluetooth_asks = Some((press_name.clone(), None));
                                    pair_bluetooth(one.clone(), press_name.clone(), cx);
                                    cx.notify();
                                }
                                return;
                            }
                            let (line, failed) = if connected {
                                (format!("timeout 10 bluetoothctl disconnect {one}"), format!("Couldn't disconnect {press_name}."))
                            } else {
                                (format!("timeout 20 bluetoothctl connect {one}"), format!("Couldn't connect to {press_name}. Make sure it's turned on and nearby."))
                            };
                            ask_bluetooth(line, failed, cx);
                            cx.notify();
                        }));
                        row(&shown, &address, div().flex().gap(px(6.)).children(forget).child(connected_or(connected, press)).into_any_element(), i + 1 == n && !more)
                    }).collect()
                };
                let yours = (!paired.is_empty()).then(|| card("My Devices", rows_of(paired, false)));
                let near = on.then(|| {
                    let nearby = g.os.settings.live.nearby.clone();
                    let unnamed = nearby.unnamed;
                    let named: Vec<(String, String, bool, bool)> = nearby.named.into_iter().map(|s| (s.address, s.name, false, false)).collect();
                    let mut rows = pods_near;
                    rows.extend(rows_of(named, unnamed > 0));
                    if unnamed > 0 {
                        rows.push(quiet_row(&if unnamed == 1 { "1 unnamed device".to_string() } else { format!("{unnamed} unnamed devices") }));
                    }
                    rows
                }).filter(|rows| !rows.is_empty()).map(|rows| card("Nearby", rows));
                let none = (on && yours.is_none() && near.is_none()).then(|| card("", vec![quiet_row(if looking { "Searching for devices…" } else { "No devices found. Put a device in pairing mode, then search." })]));
                let said = g.os.settings.bluetooth_said.clone().map(|said| div().px(px(crate::look::shape::MODULE_INSET)).text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child(said));
                let airpods: Vec<Div> = if on && others.is_none() { g.os.settings.live.airpods.clone().iter().map(|p| airpods_card(g, p, cx)).collect() } else { Vec::new() };
                body.child(power).children(asks).children(said).children(airpods).children(yours).children(near).children(none)
            }
        },
        Part::Shortcuts => {
            let capturing = g.os.settings.capturing;
            let capture = g.os.settings.capture.clone();
            // (What starts something of our shell's; the lock is whichever the desktop has.)
            let offered: Vec<_> = crate::shortcuts::ALL.iter().filter(|s| others.is_none() || s.with_any_shell()).collect();
            let n = offered.len();
            let mac = mac_keys(g);
            let rows = offered.into_iter().enumerate().map(|(i, s)| {
                let usual = s.usual(mac);
                let now = at(&g.user, &["namios", "shortcuts", s.key]).as_str().unwrap_or(usual).to_string();
                let waiting = capturing == Some(s.key);
                let shown = crate::shortcuts::said(&now);
                let handle = capture.clone();
                let key = s.key;
                let press = pill(ElementId::Name(format!("key-{key}").into()), if waiting { "Type Shortcut…".to_string() } else { shown }, waiting).stop(cx).on_click(cx.listener(move |this, _, window, cx| {
                    this.os.settings.capturing = Some(key);
                    window.focus(&handle, cx);
                    cx.notify();
                }));
                let reset = (now != usual && !waiting).then(|| pill(ElementId::Name(format!("key-reset-{key}").into()), "Reset", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| setup::set_now(this, json!(["namios", "shortcuts", key]), Value::Null, cx))));
                row(s.label, "", div().flex().gap(px(6.)).children(reset).child(press).into_any_element(), i + 1 == n)
            }).collect();
            // As niri has them bound, or as namiOS binds them when niri can't be queried.
            let layout = crate::namios::window_keys::Layout::of(setup::windows_mode());
            let live_binds = g.os.settings.live.binds.as_ref();
            // The keys listed are niri's, so use niri's key mode.
            let keys_mac = live_binds.map_or(mac, |(_, m)| *m);
            let window_keys = crate::namios::window_keys::guide(live_binds.map(|(b, _)| &b[..]), keys_mac, layout);
            let window_cards = window_keys.into_iter().map(|(group, rows)| {
                let n = rows.len();
                card(group.name(), rows.into_iter().enumerate().map(|(i, r)| row(&r.what, "", div().text_size(px(text::CALLOUT)).font_family("Geist Mono").text_color(rgb(color::muted())).child(r.said()).into_any_element(), i + 1 == n)).collect())
            });
            let switch = if keys_mac { "Super+Alt+W" } else { "Super+Shift+T" };
            let window_about = crate::look::footnote(format!("For {} windows with {} keys. Press {switch} to switch between Scrolling, Tiling and Floating.", layout.name(), if keys_mac { "Mac" } else { "Linux" }));
            // Window Keys are listed only here.
            let all = g.os.settings.live.binds.as_ref().map(|(binds, mac)| {
                let rest: Vec<crate::shortcuts::Bound> = binds.iter().filter(|b| !crate::namios::window_keys::covers(&b.action, layout)).cloned().collect();
                crate::shortcuts::groups(&rest, *mac)
            }).unwrap_or_default();
            let listed = all.into_iter().map(|(group, keys)| {
                let n = keys.len();
                card(group, keys.into_iter().enumerate().map(|(i, (key, what))| row(&what, "", div().text_size(px(text::CALLOUT)).font_family("Geist Mono").text_color(rgb(color::muted())).child(key).into_any_element(), i + 1 == n)).collect())
            });
            let show = pill("show-keys".into(), "Show All", false).stop(cx).on_click(|_, _, _| {
                crate::bounded::go(std::process::Command::new("nami-desktop").arg("keys"));
            });
            let keys = live_binds.and_then(|(b, _)| crate::shortcuts::key_for(b, |a| a.contains("nami-desktop\", \"keys\"]"))).unwrap_or("Super+Shift+/").to_string();
            let all = row("All keyboard shortcuts", &format!("Press {keys} to show them anywhere. They're also listed below."), show.into_any_element(), true);
            body.track_focus(&capture).on_key_down(cx.listener(|this, event, _, cx| capture_key(this, event, cx))).children(others.is_none().then(|| card("", vec![all]))).child(card("Your Shortcuts", rows)).child(crate::look::footnote("Shortcuts that are already in use can't be chosen.")).children(plain_rows(g, part, cx))
                .child(section("Window Keys"))
                .children(window_cards)
                .child(window_about)
                .child(section("Keyboard Shortcuts"))
                .children(listed)
        }
        Part::Startup => startup(g, body, cx),
        Part::Printers => match g.os.settings.live.printers.clone() {
            None => body.child(card("", vec![quiet_row("Printing isn't set up. Add the printing app in Apps.")])),
            Some(list) => {
                let add = pill("printer-add".into(), "Add Printer…", false).on_click(|_, _, _| {
                    crate::bounded::go(&mut std::process::Command::new("xdg-open").arg("http://localhost:631/admin"));
                });
                let n = list.len();
                let rows = if list.is_empty() {
                    vec![row("No printers", "", add.into_any_element(), true)]
                } else {
                    list.into_iter().enumerate().map(|(i, (name, about))| row(&name, &about, div().into_any_element(), i + 1 == n)).chain([row("Add another printer", "", add.into_any_element(), true)]).collect()
                };
                body.child(card("", rows))
            }
        },
        Part::MenuBar => {
            let plain = plain_rows(g, part, cx);
            let field = g.os.settings.weather_place.clone();
            let keep = pill("weather-place".into(), "Use Location", false).stop(cx).on_click(cx.listener(|this, _, _, cx| {
                let place = this.os.settings.weather_place.read(cx).content.trim().to_string();
                setup::set_now(this, json!(["namios", "weather", "place"]), json!(place), cx);
            }));
            let place = card("", vec![row("Weather location", "Leave empty to use your time zone.", div().flex().items_center().gap(px(8.)).child(div().w(px(200.)).child(field)).child(keep).into_any_element(), true)]);
            // How it looks, drawn, before the lists of what's in it.
            let mut plain = plain.into_iter();
            let looks = plain.next();
            body.children(looks).children(super::bar_places::cards(g, cx)).children(plain).child(place).child(control_center(g, cx))
        }
        // What the desktop is made of: a design, then the components.
        Part::Components => {
            let made = super::component::detailed(g).is_none().then(|| super::studio::render(g, cx));
            super::component::list(g, body.children(made.into_iter().flatten()), cx)
        }
        Part::Dock => {
            let now = setup::windows_mode();
            let windows = setup::windows_switch().map(|script| {
                let modes = crate::look::WINDOWS_MODES.map(|(mode, label, _)| (mode, label));
                let choices = super::choice_art::tiles("windows", "Arrange windows", super::choice_art::Art::Windows, &modes, now, move |this, mode, cx| {
                    // E.g. a custom niri config missing the needed line.
                    this.problem = setup::run_switch(&script, mode);
                    this.reload(cx);
                    cx.notify();
                }, cx);
                // In the windows card, not a second card with the same title.
                let about = if mac_keys(g) { "Scrolling places windows side by side in a row. Tiling splits the screen for each new window. Floating lets windows overlap. Press Super+Alt+W to switch." } else { "Scrolling places windows side by side in a row. Tiling splits the screen for each new window. Floating lets windows overlap. Press Super+Shift+T to switch." };
                ("Windows", "Arrange windows", about, choices.into_any_element())
            });
            let body = body.children(plain_rows_led(g, part, windows, cx));
            if let Some(package) = others {
                return body.child(others_shell_line(package));
            }
            super::widgets::page(g, body.child(section("Widgets")), cx)
        }
        Part::Sound => {
            crate::sound::want(super::sound::balance(g));
            crate::sound::amplify(g.user["namios"]["sound"]["over-amplification"].as_bool().unwrap_or(false));
            let balance = super::sound::balance_control(g, cx);
            let meter = super::sound::level_meter(g);
            let mut extra = vec![(OUTPUT, row("Balance", "", balance, false)), (INPUT, row("Input level", "The microphone's current level.", meter, false))];
            let mut list = |title: &'static str, none: &str, target: &str, icon, level: Option<(u32, bool)>, devices: Vec<(String, String, bool)>, cx: &mut Context<Shell>| {
                let n = devices.len();
                let mut rows: Vec<Div> = level.filter(|_| n > 0).map(|(percent, muted)| row("Volume", "", level_control(target, icon, percent, muted, cx), false)).into_iter().collect();
                if n > 0 {
                    if let Some(at) = extra.iter().position(|(t, _)| *t == target) {
                        rows.push(extra.remove(at).1);
                    }
                }
                rows.extend(devices.into_iter().enumerate().map(|(i, (id, name, on))| {
                    let device = id.clone();
                    let choose = if n == 1 {
                        div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("In use").into_any_element()
                    } else {
                        pill(ElementId::Name(format!("sound-{id}").into()), if on { "In use" } else { "Use" }, on).stop(cx).on_click(cx.listener(move |_, _, _, cx| {
                            let device = device.clone();
                            acted(Part::Sound, move || { crate::sound::choose(&device); }, cx);
                        })).into_any_element()
                    };
                    row(&name, "", choose, i + 1 == n)
                }));
                if rows.is_empty() {
                    rows.push(quiet_row(none));
                }
                card(title, rows)
            };
            let (outputs, inputs) = (g.os.settings.live.outputs.clone(), g.os.settings.live.inputs.clone());
            let (out_level, in_level) = (g.os.settings.live.output_level, g.os.settings.live.input_level);
            let alert = super::sound::alert_control(g, cx);
            let effects = plain_rows_led(g, part, Some(("Sound Effects", "Alert sound", "Plays for notifications. Choose a sound to hear it.", alert)), cx);
            let streams = g.os.settings.live.streams.clone();
            let n = streams.len();
            let apps = card("Apps Playing Sound", if n == 0 {
                vec![quiet_row("No apps are playing sound.")]
            } else {
                streams.into_iter().enumerate().map(|(i, (id, name, level, muted))| row(&name, "", level_control(&id, ("volume", "volume-mute"), level, muted, cx), i + 1 == n)).collect()
            });
            let (out_card, in_card) = (list("Output", "No output devices found.", OUTPUT, ("volume", "volume-mute"), out_level, outputs, cx), list("Microphone", "No input devices found.", INPUT, ("mic", "mic-off"), in_level, inputs, cx));
            body.child(out_card).child(in_card).child(apps).children(effects)
        }
        Part::Displays => super::displays::page(g, body, cx),
        Part::DateTime => super::datetime::page(g, body, cx),
        Part::Sharing => super::sharing::page(g, body, cx),
        Part::Accounts => super::accounts::page(g, body, cx),
        Part::Phone => super::phone::page(g, body, cx),
        Part::Storage => super::storage::page(g, body, cx),
        Part::DefaultApps => {
            let apps: Vec<_> = g.os.settings.live.apps.iter().filter(|a| !a.2.is_empty()).map(|a| (a.0, a.1, a.2.clone(), a.3.clone())).collect();
            let n = apps.len();
            if n == 0 {
                return body.child(card("Open With", vec![quiet_row("No apps available.")]));
            }
            body.child(card("Open With", apps.into_iter().enumerate().map(|(i, (key, label, can, now))| {
                let current = at(&g.user, &["namios", "default-apps", key]).as_str().map(str::to_string).unwrap_or(now);
                let name = can.iter().find(|(id, _)| *id == current).map_or(label, |(_, n)| n.as_str());
                let icon = crate::ui::icon(g.os.settings.live.app_icons.get(&current).map(|p| p.as_path()), name, 26.);
                let choices = choice_popup(format!("{key}-choice"), label, can.clone(), &current, move |this, value, cx| setup::set_now(this, json!(["namios", "default-apps", key]), json!(value), cx), cx);
                app_row(icon, label, choices.into_any_element(), i + 1 == n)
            }).collect()))
        }
        Part::Keyboard => {
            let list: Vec<String> = at(&g.user, &["namios", "keyboard", "layouts"]).as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
            let (names, own) = (&g.os.settings.live.layout_names, g.os.settings.live.computer_layout.clone());
            let n = list.len();
            let mut rows: Vec<Div> = list.iter().enumerate().map(|(i, code)| {
                let up = (i > 0).then(|| {
                    let mut moved = list.clone();
                    moved.swap(i, i - 1);
                    pill(ElementId::Name(format!("layout-up-{code}").into()), "Move Up", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| setup::set_now(this, json!(["namios", "keyboard", "layouts"]), json!(moved), cx)))
                });
                let mut left = list.clone();
                left.remove(i);
                let remove = pill(ElementId::Name(format!("layout-remove-{code}").into()), "Remove", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| setup::set_now(this, json!(["namios", "keyboard", "layouts"]), json!(left), cx)));
                row(&layout_label(code, names), if i == 0 { "Default layout." } else { "" }, div().flex().gap(px(6.)).children(up).child(remove).into_any_element(), false)
            }).collect();
            if n == 0 {
                rows.push(row(&layout_label(&own, names), "The system layout. Add another to switch between them.", div().into_any_element(), false));
            }
            rows.push(row("Add a layout", "Press Super+Shift+Space to switch layouts. The menu bar shows the current one.", g.os.settings.another_layout.clone().into_any_element(), false));
            let keeps = SETTINGS.iter().find(|s| s.part == Part::Keyboard && s.card == "Layouts").map(|s| setting_row(g, s, s.hint, true, cx));
            let said = |what: &str, does: &str, last: bool| row(what, does, div().into_any_element(), last);
            let mut keys: Vec<Div> = SETTINGS.iter().filter(|s| s.part == Part::Keyboard && s.card == "Keys").map(|s| setting_row(g, s, s.hint, false, cx)).collect();
            let list = pill("to-shortcuts".into(), "Keyboard Shortcuts…", false).stop(cx).on_click(cx.listener(|this, _, _, cx| go(this, Part::Shortcuts, cx)));
            keys.push(row("Keyboard shortcuts", "See and change them, or show them on your keyboard.", list.into_any_element(), true));
            let gestures = has_trackpad().then(|| {
                let others = trackpad_gestures(&g.user);
                let n = others.len();
                let said_rows = others.into_iter().enumerate().map(|(i, (what, does))| said(what, &does, i + 1 == n));
                card("Trackpad Gestures", gesture_rows(g, cx).into_iter().chain(said_rows).collect())
            });
            body.child(card("Keys", keys)).child(card("Layouts", rows.into_iter().chain(keeps).collect())).children(plain_rows(g, part, cx)).children(gestures)
        }
        Part::Accessibility => {
            let to_displays = pill("to-displays".into(), "Displays…", false).stop(cx).on_click(cx.listener(|this, _, _, cx| go(this, Part::Displays, cx)));
            let zoom = pill("zoom-try".into(), "Try Zoom", false).stop(cx).on_click(|_, _, _| {
                crate::bounded::go(std::process::Command::new("niri").args(["msg", "action", "zoom-toggle"]));
            });
            let said = |what: &str, does: &str, last: bool| row(what, does, div().into_any_element(), last);
            body.children(plain_rows(g, part, cx))
                .child(card("Screen Reader", screen_reader_rows(g, cx)))
                .child(card("Zoom & Scale", vec![
                    row("Zoom", "Magnifies the screen around the pointer. Press Super+Alt+8 to turn it on or off, and Super+Alt+= or Super+Alt+- to zoom in or out.", zoom.into_any_element(), false),
                    row("Display scale", "Make everything on a display larger by changing its scale.", to_displays.into_any_element(), true),
                ]))
                .child(card("Keyboard Navigation", vec![
                    said("Settings and panels", "Tab and Shift+Tab move the focus. Enter or Space activates the focused item. Esc closes a panel.", false),
                    said("Super+A, Super+N, Super+Shift+C", "Open Control Center, notifications and the calendar. The Left and Right arrows adjust a slider or change the month.", false),
                    said("Super+Space, Super+Comma, Super+Shift+M", "Open Search, Settings and the desktop menu.", true),
                ]))
        }
        Part::Notifications => {
            // Turned off via right-click > Turn Off Notifications.
            let off: Vec<String> = g.user["namios"]["notifications"]["off"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
            let n = off.len();
            let rows: Vec<Div> = off.iter().enumerate().map(|(i, app)| {
                let (rest, app_id) = (off.iter().filter(|a| *a != app).cloned().collect::<Vec<_>>(), app.clone());
                let on = pill(ElementId::Name(format!("notes-on-{app_id}").into()), "Turn On", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    setup::set_now(this, json!(["namios", "notifications", "off"]), json!(rest), cx);
                }));
                row(app, "Notifications from this app are turned off.", on.into_any_element(), i + 1 == n)
            }).collect();
            body.children(plain_rows(g, part, cx)).when(!rows.is_empty(), |d| d.child(card("Turned Off", rows)))
        }
    }
}

/// Every query word must be in the name or start a description word; name matches score higher.
fn fit(query: &str, name: &str, about: &[&str]) -> Option<u32> {
    let (query, name) = (query.to_lowercase(), name.to_lowercase());
    let starts_word = |text: &str, word: &str| text.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word));
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() || !words.iter().all(|w| name.contains(w) || about.iter().any(|a| starts_word(a, w))) {
        return None;
    }
    Some(if name == query {
        100
    } else if name.starts_with(&query) {
        90
    } else if words.iter().all(|w| starts_word(&name, w)) {
        70
    } else if words.iter().all(|w| name.contains(w)) {
        50
    } else {
        30
    })
}

#[derive(Clone, Copy)]
enum Target {
    Part(Part),
    Page(Page),
}

fn name_of(part: Part) -> &'static str {
    label_of(part)
}

/// Each sorted best first.
fn found(g: &Shell, query: &str) -> (Vec<(u32, Target, &'static str, &'static str)>, Vec<(u32, &'static Setting)>) {
    let mut places: Vec<(u32, Target, &'static str, &'static str)> = Vec::new();
    let others = crate::namios::shared::roles::others_shell().is_some();
    places.extend(PARTS.iter().filter(|p| shown(g, p.0, p.3)).filter_map(|p| Some((fit(query, label_of(p.0), &[])?, Target::Part(p.0), label_of(p.0), ""))));
    places.extend(ELSEWHERE.iter().filter(|(part, label, _)| shown(g, *part, !matches!(part, Part::Terminal | Part::Computer)) && *label != name_of(*part) && !(others && of_our_shell_too(label))).filter_map(|(part, label, words)| Some((fit(query, label, &[words])?, Target::Part(*part), *label, name_of(*part)))));
    places.extend(PAGES.iter().filter_map(|(page, label, words)| Some((fit(query, label, &[words])?, Target::Page(*page), *label, ""))));
    places.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut settings: Vec<(u32, &'static Setting)> = SETTINGS.iter().filter(|s| shown(g, s.part, true) && applies(s)).filter_map(|s| Some((fit(query, s.label, &[s.card, s.hint, s.words])?, s))).collect();
    settings.sort_by_key(|s| std::cmp::Reverse(s.0));
    (places, settings)
}

fn go_to(g: &mut Shell, target: Target, window: &mut gpui::Window, cx: &mut Context<Shell>) {
    match target {
        Target::Part(part) => open(g, part, cx),
        Target::Page(page) => g.go(page, window, cx),
    }
}

pub fn open_found(g: &mut Shell, query: &str, window: &mut gpui::Window, cx: &mut Context<Shell>) {
    let (places, settings) = found(g, query);
    let target = match (places.first(), settings.first()) {
        (Some(place), Some(setting)) if setting.0 > place.0 => Some(Target::Part(setting.1.part)),
        (Some(place), _) => Some(place.1),
        (None, Some(setting)) => Some(Target::Part(setting.1.part)),
        (None, None) => None,
    };
    if let Some(target) = target {
        go_to(g, target, window, cx);
    }
}

const SCREEN_READER: &str = "Works with GTK apps, Firefox and Settings. On the desktop, the menu bar and Control Center are supported. Some other panels aren't yet.";

/// System-wide or for this user.
fn orca_here() -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("orca").is_file()))
}

/// Without Orca, a way to add it with its voices.
fn screen_reader_rows(g: &Shell, cx: &mut Context<Shell>) -> Vec<Div> {
    if orca_here() {
        let on = at(&g.user, &["namios", "accessibility", "screen-reader"]).as_bool().unwrap_or(false);
        let toggle = said_switch(switch("screen-reader".into(), on), "Screen reader", on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
            setup::set_now(this, json!(["namios", "accessibility", "screen-reader"]), json!(!on), cx);
        }));
        return vec![
            row("Screen reader", "Orca reads aloud what's on screen and what you type. Press Super+F5 to turn it on or off.", toggle.into_any_element(), false),
            row("Supported apps", SCREEN_READER, div().into_any_element(), true),
        ];
    }
    let adding = g.jobs.iter().any(|j| j.attr == "orca" && matches!(j.state, crate::jobs::State::Waiting | crate::jobs::State::Going));
    // Non-admins are asked for an admin's password. Offline, Add is greyed: the voices are a download.
    let offline = crate::online::now().why("add the screen reader").filter(|_| !adding);
    if let Some(why) = offline {
        let add = pill("screen-reader-add".into(), "Add", false).opacity(0.45).cursor_default();
        return vec![row("Screen reader", &format!("Orca reads aloud what's on screen and what you type. Not installed. {why}"), add.into_any_element(), true)];
    }
    let add = pill("screen-reader-add".into(), if adding { "Adding…" } else { "Add" }, false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
        if !adding {
            if !crate::pages::packages(&this.system).iter().any(|e| crate::pages::entry_name(e) == "speech") {
                crate::pages::apps::add_example(this, "speech", cx);
            }
            this.install_asked("orca", true, cx);
        }
    }));
    vec![row(
        "Screen reader",
        if g.may_change() { "Orca reads aloud what's on screen and what you type. Not installed. Requires about 0.7 GB with voices." } else { "Orca reads aloud what's on screen and what you type. Not installed. Requires about 0.7 GB with voices, and an administrator's name and password." },
        add.into_any_element(),
        true,
    )]
}

fn results(g: &mut Shell, query: &str, cx: &mut Context<Shell>) -> Div {
    let (places, settings) = found(g, query);
    let body = div().flex().flex_col().gap(px(18.));
    if places.is_empty() && settings.is_empty() {
        return body.child(card("", vec![quiet_row(&format!("No results for “{query}”."))]));
    }
    let places_first = places.first().map(|p| p.0) >= settings.first().map(|s| s.0);
    let n = places.len();
    let to_places = (n > 0).then(|| card("Go to", places.into_iter().enumerate().map(|(i, (_, target, label, under))| {
        div().child(
            row(label, under, crate::ui::chevron("").into_any_element(), i + 1 == n)
                .id(ElementId::Name(format!("find-{label}").into()))
                .cursor_pointer()
                .press_row()
                .hover(|s| s.bg(color::hover_pill()))
                .stop(cx)
                .on_click(cx.listener(move |this, _, window, cx| go_to(this, target, window, cx))),
        )
    }).collect()));
    let n = settings.len();
    let to_change = (n > 0).then(|| card("Settings", settings.into_iter().enumerate().map(|(i, (_, s))| {
        let place = if s.card.is_empty() { name_of(s.part).to_string() } else { format!("{} · {}", name_of(s.part), s.card) };
        setting_row(g, s, &place, i + 1 == n, cx)
    }).collect()));
    if places_first { body.children(to_places).children(to_change) } else { body.children(to_change).children(to_places) }
}

pub fn title(g: &Shell, cx: &gpui::App) -> String {
    let query = g.os.settings.search.read(cx).content.trim().to_string();
    if query.is_empty() && let Some(view) = &g.os.component {
        return view.read(cx).component.name.clone();
    }
    if query.is_empty() && g.os.settings_part == Part::Components && let Some(c) = super::component::detailed(g) {
        return c.name.clone();
    }
    if query.is_empty() { label_of(g.os.settings_part).to_string() } else { format!("Results for “{query}”") }
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let query = g.os.settings.search.read(cx).content.trim().to_string();
    if query.is_empty() { page(g, cx) } else { results(g, &query, cx) }
}

#[cfg(test)]
#[path = "preferences_written.rs"]
mod written;

#[cfg(test)]
mod tests {
    use super::*;

    /// With another package's shell, only the pages of what it draws go; every page of the
    /// computer's stays, and of what's left no setting is one only our shell reads.
    #[test]
    fn another_shells_pages() {
        let all: Vec<Part> = PARTS.iter().map(|p| p.0).collect();
        let shown = |others| all.iter().copied().filter(|p| parts_with(group_of(*p), true, others).contains(p)).collect::<Vec<_>>();
        assert_eq!(shown(false), all);
        let gone: Vec<Part> = all.iter().copied().filter(|p| !shown(true).contains(p)).collect();
        assert_eq!(gone, [Part::Phone, Part::Components, Part::Notifications, Part::MenuBar]);
        // In another compositor's desktop, what's by system services, and what isn't namiOS's.
        let there: Vec<Part> = all.iter().copied().filter(|p| parts_with(group_of(*p), false, true).contains(p)).collect();
        assert_eq!(there, [Part::Agent, Part::Network, Part::Bluetooth, Part::Sound, Part::Printers, Part::Storage, Part::Computer, Part::Terminal]);
        let left = |part| SETTINGS.iter().filter(|s| s.part == part && !shells_own(s)).map(|s| s.label).collect::<Vec<_>>();
        assert_eq!(left(Part::Dock), ["Space between windows", "Minimize windows using"]);
        assert_eq!(ELSEWHERE.iter().filter(|(p, l, _)| !of_our_shell(*p) && of_our_shell_too(l)).count(), 5, "each is there to leave out");
        assert!(left(Part::Appearance).contains(&"Appearance") && !left(Part::Appearance).contains(&"Glass"));
        assert!([Part::Power, Part::Accessibility].iter().all(|p| left(*p).len() == SETTINGS.iter().filter(|s| s.part == *p).count()));
    }

    #[test]
    fn the_trackpads_swipes_for_the_way_windows_go() {
        let user = |text: &str| -> Value { serde_json::from_str(text).unwrap() };
        let what = |rows: Vec<(&'static str, String)>| rows.into_iter().map(|(swipe, does)| format!("{swipe}: {does}")).collect::<Vec<_>>();
        let plain = user(r#"{"namios": {}}"#);
        assert_eq!(what(trackpad_gestures_in(&plain, "floating")), [
            "Three fingers, left or right: Move between workspaces, with Floating windows.",
            "Three fingers, up: All Windows, with Floating windows. Swipe down to go back.",
            "Four fingers, up: All Windows, with Floating windows. Swipe down to go back.",
            "Four fingers, left or right: Move between windows in the row, with Floating windows.",
            "Two fingers, any way: Scroll.",
        ]);
        assert_eq!(what(trackpad_gestures_in(&plain, "scrolling")), [
            "Three fingers, up or down: Move between workspaces, with Scrolling windows.",
            "Four fingers, up: All Windows, with Scrolling windows. Swipe down to go back.",
            "Three fingers, left or right: Move between windows in the row, with Scrolling windows.",
            "Two fingers, any way: Scroll.",
        ]);
        // Three-finger swipes move to four; All Windows has no swipe in Tiling.
        let drag = user(r#"{"namios": {"trackpad": {"three-finger-drag": true}}}"#);
        assert_eq!(what(trackpad_gestures_in(&drag, "floating")), [
            "Four fingers, left or right: Move between workspaces, with Floating windows.",
            "Four fingers, up: All Windows, with Floating windows. Swipe down to go back.",
            "Two fingers, any way: Scroll.",
        ]);
        assert_eq!(what(trackpad_gestures_in(&drag, "tiling")), [
            "Four fingers, up or down: Move between workspaces, with Tiling windows.",
            "All Windows: No swipe with Tiling windows while three-finger drag is on. Use the keyboard or a hot corner.",
            "Four fingers, left or right: Move between windows in the row, with Tiling windows.",
            "Two fingers, any way: Scroll.",
        ]);
    }

    #[test]
    fn a_search_for_a_store_finds_apps() {
        let (_, label, words) = PAGES.iter().find(|p| p.0 == Page::Discover).unwrap();
        assert_eq!(*label, "Apps");
        for typed in ["apps", "get apps", "app store", "store", "install", "software"] {
            assert!(fit(typed, label, &[words]).is_some(), "{typed}");
        }
    }

    #[test]
    fn udev_says_which_is_a_touchpad() {
        assert!(is_touchpad("I:123\nE:ID_INPUT=1\nE:ID_INPUT_TOUCHPAD=1\nE:ID_INPUT_WIDTH_MM=100\n"));
        assert!(!is_touchpad("E:ID_INPUT=1\nE:ID_INPUT_MOUSE=1\n"));
        assert!(!is_touchpad("E:ID_INPUT_TOUCHPAD_INTEGRATION=internal\n"));
    }

    const STATUS: &str = "Audio\n ├─ Sinks:\n │  *   51. Built-in Audio Analog Stereo        [vol: 0.40]\n │  \n └─ Streams:\n        61. pw-play                         \n             63. output_FL       > Generic Analog:playback_FL\t[active]\n             65. output_FR       > Generic Analog:playback_FR\t[active]\n        70. pw-record\n             71. input_FL       < Generic Analog:capture_FL\t[active]\n        80. Fire.fox   \n\nVideo\n └─ Streams:\n        90. not sound\n\nSettings\n";

    #[test]
    fn what_plays() {
        let status = format!("PipeWire 'pipewire-0'\n\n{STATUS}");
        assert_eq!(streams_in(&status), vec![("61".to_string(), "pw-play".to_string()), ("80".to_string(), "Fire.fox".to_string())]);
    }

    #[test]
    fn the_docks_size_in_pixels_lights_the_nearest_size() {
        assert_eq!([dock_size_word("small"), dock_size_word("large")], ["small", "large"]);
        assert_eq!([dock_size_word("24"), dock_size_word("40"), dock_size_word("44"), dock_size_word("50"), dock_size_word("51"), dock_size_word("96")], ["small", "small", "medium", "medium", "large", "large"]);
        let size = |said: &str| as_text(&serde_json::from_str::<Value>(said).unwrap()).map(|t| dock_size_word(&t).to_string());
        assert_eq!([size("48"), size("60.5"), size("\"medium\"")], [Some("medium".into()), Some("large".into()), Some("medium".into())]);
    }

    #[test]
    fn wallpaper_names() {
        assert_eq!(wall_name(crate::wall::OWN), "namiOS");
        assert_eq!(wall_name(crate::wall::DEFAULT), "Endeavour");
        assert_eq!(wall_name(crate::wall::DEFAULT_LIGHT), "Sea Ice");
        assert_eq!(wall_name("/etc/backgrounds/blue-marble.jpg"), "Blue Marble");
        assert_eq!(wall_name("/etc/backgrounds/saturn.jpg"), "Saturn");
        assert_eq!(wall_name("/home/ada/Pictures/Wallpapers/my_cat-2.png"), "My cat 2");
    }

    #[test]
    fn levels() {
        assert_eq!(level_in("Volume: 0.40\n"), Some((40, false)));
        assert_eq!(level_in("Volume: 1.25 [MUTED]\n"), Some((125, true)));
        assert_eq!(level_in("Node '61' not found\n"), None);
        assert_eq!(level_in(""), None);
    }

    #[test]
    fn search_fits() {
        assert!(fit("dark", "Look", &["", "Light or dark, everywhere.", "theme dark mode"]).is_some());
        assert!(fit("mode dark", "Look", &["theme dark mode"]).is_some());
        assert_eq!(fit("sound", "Sound", &[]), Some(100));
        assert_eq!(fit("sou", "Sound", &[]), Some(90));
        assert!(fit("sound", "A sound with each notification", &[]) < fit("sound", "Sound output and microphone", &[]));
        assert!(fit("mo", "Look", &["theme dark mode"]) < fit("mo", "Mouse & Trackpad", &[]));
        assert_eq!(fit("ark", "Look", &["theme dark mode"]), None);
        assert_eq!(fit("dark zebra", "Look", &["theme dark mode"]), None);
        assert_eq!(fit("  ", "Look", &[]), None);
    }

    #[test]
    fn window_keys_are_found() {
        let (_, label, words) = ELSEWHERE.iter().find(|(part, label, _)| *part == Part::Shortcuts && *label == "Window keys").unwrap();
        for query in ["window keys", "tiling", "scrolling", "shortcuts", "window", "stack"] {
            assert!(fit(query, label, &[words]).is_some(), "{query}");
        }
        assert_eq!(fit("window keys", label, &[words]), Some(100));
    }

    #[test]
    fn dns_is_found() {
        let (_, label, words) = ELSEWHERE.iter().find(|(part, label, _)| *part == Part::Network && *label == "DNS").unwrap();
        for query in ["DNS", "DoT", "dns over tls", "encrypted dns"] {
            assert!(fit(&query.to_lowercase(), label, &[words]).is_some(), "{query}");
        }
    }

    #[test]
    fn times() {
        assert_eq!(say_time(0.5).as_deref(), Some("30 min"));
        assert_eq!(say_time(2.).as_deref(), Some("2 h"));
        assert_eq!(say_time(2.25).as_deref(), Some("2 h 15 min"));
        assert_eq!(say_time(0.), None);
        assert_eq!(say_time(1000.), None);
    }

    fn supply(root: &std::path::Path, name: &str, files: &[(&str, &str)]) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), format!("{text}\n")).unwrap();
        }
    }

    #[test]
    fn an_apps_hidden_entry_is_the_one_listed() {
        let e = |id: &str, hidden| Entry { id: id.into(), icon: None, name: Some("Google Chrome".into()), mimes: None, hidden };
        let all = [e("google-chrome.desktop", false), e("com.google.Chrome.desktop", true)];
        let can = entries_in(&all, "");
        assert_eq!(listed_as(&all, &can, "com.google.Chrome.desktop".into()), "google-chrome.desktop");
        assert_eq!(listed_as(&all, &can, "other.desktop".into()), "other.desktop");
    }

    #[test]
    fn batteries() {
        let root = std::env::temp_dir().join(format!("nami-gui-battery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bat = root.join("BAT0");
        supply(&root, "BAT0", &[("type", "Battery"), ("capacity", "50"), ("status", "Discharging"), ("energy_now", "20000000"), ("energy_full", "40000000"), ("energy_full_design", "50000000"), ("power_now", "10000000"), ("cycle_count", "312")]);
        let b = read_battery(&bat).unwrap();
        assert_eq!(b.said, "50%, about 2 h remaining");
        assert_eq!(b.short, "50%");
        assert!(!b.plugged);
        // charge_full above design (some new batteries) is accepted.
        supply(&root, "BAT0", &[("type", "Battery"), ("capacity", "75"), ("status", "Charging"), ("energy_now", ""), ("energy_full", ""), ("energy_full_design", ""), ("power_now", ""), ("charge_now", "3000000"), ("charge_full", "4000000"), ("charge_full_design", "3800000"), ("current_now", "2000000"), ("cycle_count", "0")]);
        let b = read_battery(&bat).unwrap();
        assert_eq!(b.said, "75%, 30 min until full");
        assert_eq!(b.short, "75%, charging");
        assert!(b.plugged);
        supply(&root, "BAT0", &[("type", "Battery"), ("capacity", "100"), ("status", "Full"), ("current_now", "0")]);
        let b = read_battery(&bat).unwrap();
        assert_eq!((b.said.as_str(), b.short.as_str(), b.plugged), ("100%, fully charged", "100%, charged", true));
        supply(&root, "BAT0", &[("capacity", "80"), ("status", "Discharging")]);
        assert_eq!(read_battery(&bat).unwrap().said, "80%, on battery");
        supply(&root, "BAT0", &[("capacity", "80"), ("status", "Not charging")]);
        assert_eq!(read_battery(&bat).unwrap().said, "80%, not charging");
        supply(&root, "BAT0", &[("capacity", ""), ("status", "Unknown"), ("charge_now", "1000000"), ("charge_full", "4000000")]);
        assert_eq!(read_battery(&bat).unwrap().said, "25%, plugged in");
        let _ = std::fs::remove_dir_all(&root);
    }
}
