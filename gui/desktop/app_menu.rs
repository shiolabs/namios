//! The app menu under the frontmost app's name in the bar, or the system menu with no app.
//! Rows show their niri key binding. Press-drag-release selects a row: the bar keeps the
//! pointer grab and forwards its position (`dragged`, `let_go`).

use crate::look::Type as _;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div, img, rgb};
use serde_json::json;

use crate::look::{color, px, text};
use crate::shortcuts::Bound;
use crate::{apps, niri, surface};

const MARGIN: f32 = 8.;

#[derive(Clone)]
pub struct Front {
    pub app_id: String,
    /// Without .desktop.
    pub entry: Option<String>,
    pub name: String,
    pub icon: Option<PathBuf>,
    pub window: u64,
    pub windows: Vec<u64>,
    pub pid: Option<i32>,
    /// Only floating windows can be hidden in niri's scrolling row.
    pub can_hide: bool,
}

#[derive(Clone, PartialEq)]
enum Does {
    About,
    NewWindow(String),
    Hide,
    HideOthers,
    Quit,
    AboutComputer,
    Settings,
}

/// `None` is a separator.
type Line = Option<(String, Does)>;

fn lines(front: Option<&Front>) -> Vec<Line> {
    let Some(f) = front else {
        return vec![Some(("About This Computer".into(), Does::AboutComputer)), None, Some(("Settings…".into(), Does::Settings))];
    };
    let mut out: Vec<Line> = vec![Some((format!("About {}", f.name), Does::About))];
    if let Some(line) = f.entry.as_deref().and_then(apps::entry_text).as_deref().and_then(apps::new_window_line) {
        out.extend([None, Some(("New Window".into(), Does::NewWindow(line)))]);
    }
    if f.can_hide {
        out.extend([None, Some((format!("Hide {}", f.name), Does::Hide)), Some(("Hide Others".into(), Does::HideOthers))]);
    }
    out.extend([None, Some((format!("Quit {}", f.name), Does::Quit))]);
    out
}

fn key_of(does: &Does, binds: &[Bound]) -> Option<String> {
    let spawns = |what: &'static str| move |a: &str| a.starts_with("Spawn(") && a.contains(what);
    let key = match does {
        Does::Hide => crate::shortcuts::key_for(binds, |a| a == "HideApp"),
        Does::HideOthers => crate::shortcuts::key_for(binds, |a| a == "HideOthers"),
        Does::Quit => crate::shortcuts::key_for(binds, spawns("\"/etc/namios/windows\", \"quit\"")),
        Does::Settings => crate::shortcuts::key_for(binds, spawns("\"settings\"")),
        _ => None,
    };
    key.map(str::to_string)
}

/// Re-read on open: switching key modes in Settings changes them.
static BINDS: std::sync::Mutex<Vec<Bound>> = std::sync::Mutex::new(Vec::new());

fn binds() -> Vec<Bound> {
    BINDS.lock().map(|b| b.clone()).unwrap_or_default()
}

fn ask_binds() -> Vec<Bound> {
    let now = crate::shortcuts::bound().map(|(b, _)| b).unwrap_or_default();
    if let Ok(mut kept) = BINDS.lock() {
        kept.clone_from(&now);
    }
    now
}

/// For `nami-desktop <word>`, e.g. "Super+,"; used in tooltips.
pub fn key_for_desktop(word: &str) -> Option<String> {
    let wanted = format!("\"{word}\"");
    let binds = binds();
    crate::shortcuts::key_for(&binds, |a| a.starts_with("Spawn(") && a.contains("nami-desktop") && a.contains(&wanted)).map(crate::shortcuts::said)
}

/// `wanted` matches the action as `niri msg binds` names it.
pub fn key_for_action(wanted: impl Fn(&str) -> bool) -> Option<String> {
    let binds = binds();
    crate::shortcuts::key_for(&binds, wanted).map(crate::shortcuts::said)
}

pub fn ask_again() {
    std::thread::spawn(ask_binds);
}

pub fn preload() {
    std::thread::spawn(ask_binds);
}

pub struct AppMenu {
    front: Option<Front>,
    lines: Vec<Line>,
    list: crate::menu::List,
    binds: Vec<Bound>,
    /// Clamped to the screen; `name_left` is the requested position.
    left: f32,
    name_left: f32,
    grown: surface::Grown,
    focus: FocusHandle,
    held: Option<crate::menu::Held>,
}

impl surface::Grows for AppMenu {
    fn grown(&mut self) -> &mut surface::Grown {
        &mut self.grown
    }
}

#[derive(Default)]
struct Open(Option<WindowHandle<AppMenu>>);
impl Global for Open {}

/// `arrive`: animate down from the bar.
pub fn toggle(front: Option<Front>, left: f32, arrive: bool, cx: &mut App) {
    if surface::turn_again(cx.default_global::<Open>().0, cx) {
        return;
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("app-menu", display.as_ref());
    // Repositioned on render from the surface's actual size.
    let screen = crate::screen::of(display.as_ref()).0;
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_screen(window, cx);
        cx.new(|cx: &mut Context<AppMenu>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.spawn(async move |this, cx| {
                let Some(now) = crate::bounded::apart(ask_binds).await else { return };
                let _ = this.update(cx, |menu, cx| {
                    if menu.binds != now {
                        menu.binds = now;
                        menu.list.entries = entries_of(&menu.lines, &menu.binds);
                        menu.note();
                        cx.notify();
                    }
                });
            })
            .detach();
            let lines = lines(front.as_ref());
            let (name_left, left) = (left, within(left, screen));
            let binds = binds();
            let mut list = crate::menu::List::new(entries_of(&lines, &binds));
            if !arrive {
                list.light_first();
            }
            let mut grown = surface::Grown::menu(arrive, cx);
            grown.outside = outside;
            let held = arrive.then(crate::menu::Held::new);
            let menu = AppMenu { front, lines, list, binds, left, name_left, grown, focus, held };
            menu.note();
            menu
        })
    });
    let opened = opened.ok();
    surface::caught_by(outside, opened, cx);
    cx.set_global(Open(opened));
}

/// `at` in surface coordinates: from the screen's left, down from the bar.
pub fn dragged(at: gpui::Point<gpui::Pixels>, cx: &mut App) {
    let Some(open) = cx.default_global::<Open>().0 else { return };
    let _ = open.update(cx, |menu, window, cx| {
        let at = in_menu(at, window, cx);
        let Some(held) = menu.held.as_mut().filter(|_| !menu.grown.leaving()) else { return };
        held.saw(at);
        let lit = match menu.under(at, window) {
            crate::menu::Under::Row(i) => Some(i),
            _ => None,
        };
        if menu.list.lit != lit {
            menu.list.lit = lit;
            cx.notify();
        }
    });
}

/// A click leaves the menu open; a drag selects the row released on, or closes the menu.
pub fn let_go(at: gpui::Point<gpui::Pixels>, cx: &mut App) {
    let Some(open) = cx.default_global::<Open>().0 else { return };
    let _ = open.update(cx, |menu, window, cx| {
        let at = in_menu(at, window, cx);
        let Some(held) = menu.held.take().filter(|_| !menu.grown.leaving()) else { return };
        match held.release(menu.under(at, window)) {
            crate::menu::Release::Choose(i) => menu.choose(i, window, cx),
            crate::menu::Release::Close => menu.grown.leave(window, cx),
            crate::menu::Release::Stay => {}
        }
    });
}

/// The bar hears the pointer. Under a menu, it's below its surface, and below a Dock's room at the bottom.
fn in_menu(at: gpui::Point<gpui::Pixels>, window: &Window, cx: &App) -> gpui::Point<gpui::Pixels> {
    if !crate::bar::at_bottom() {
        return at;
    }
    let dock = &cx.global::<crate::settings::Now>().0.read(cx).dock;
    let room = if dock.on && dock.position == crate::settings::Position::Bottom { crate::dock::reserved(dock) } else { 0. };
    gpui::point(at.x, at.y + window.viewport_size().height + px(room))
}

fn within(left: f32, screen: f32) -> f32 {
    let width = f32::from(px(crate::menu::WIDTH));
    left.min(screen - width - f32::from(px(MARGIN))).max(0.)
}

fn entries_of(lines: &[Line], binds: &[Bound]) -> Vec<crate::menu::Entry> {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| match line {
            Some((label, does)) => crate::menu::Entry::new(i as i32, label.clone()).keys(key_of(does, binds)),
            None => crate::menu::Entry::line(),
        })
        .collect()
}

impl Drop for AppMenu {
    fn drop(&mut self) {
        write_note("open=0\n");
    }
}

/// State for tests/vm-quick.sh in `$XDG_RUNTIME_DIR/nami-desktop-app-menu`.
fn write_note(said: &str) {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-app-menu"), said);
    }
}

impl AppMenu {
    fn note(&self) {
        let items: Vec<String> = self
            .lines
            .iter()
            .flatten()
            .map(|(label, does)| match key_of(does, &self.binds) {
                Some(key) => format!("{label} ({key})"),
                None => label.clone(),
            })
            .collect();
        let app = self.front.as_ref().map_or("none", |f| f.app_id.as_str());
        write_note(&format!("open=1 app={app} items={}\n", items.join("|")));
    }

    fn under(&self, at: gpui::Point<gpui::Pixels>, window: &Window) -> crate::menu::Under {
        let scale = crate::look::scale();
        let top = if crate::bar::at_bottom() { f32::from(window.viewport_size().height) / scale - MARGIN - crate::menu::height(&self.list.entries) } else { MARGIN };
        let (x, y) = (f32::from(at.x) / scale - self.left / scale - 1., f32::from(at.y) / scale - top - 1.);
        crate::menu::under(&self.list.entries, x, y)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Closing: keyboard released; ignore keys still in flight.
        if self.grown.leaving() {
            return;
        }
        let typed = event.keystroke.key_char.as_deref().filter(|_| !event.keystroke.modifiers.control && !event.keystroke.modifiers.platform);
        match self.list.key(&event.keystroke.key, typed) {
            crate::menu::Act::Close => self.grown.leave(window, cx),
            crate::menu::Act::Choose(i) => self.choose(i, window, cx),
            crate::menu::Act::Moved => cx.notify(),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn choose(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.list.entries.get(i).filter(|e| e.enabled && !e.separator).map(|e| e.id as usize) else { return };
        let Some(Some((_, does))) = self.lines.get(id).cloned() else { return };
        window.remove_window();
        self.act(&does, cx);
    }

    fn act(&self, does: &Does, cx: &mut App) {
        let front = self.front.clone();
        match (does, front) {
            (Does::About, Some(f)) => about(f, cx),
            (Does::NewWindow(line), _) => niri::spawn(line),
            (Does::Hide, Some(f)) => niri::act(json!({"HideApp": {"id": f.window}})),
            (Does::HideOthers, Some(_)) => niri::act(json!({"HideOthers": {}})),
            // As its close button would, so unsaved work prompts.
            (Does::Quit, Some(f)) => f.windows.iter().for_each(|w| niri::close_window(*w)),
            (Does::AboutComputer, _) => niri::open_settings("about"),
            (Does::Settings, _) => niri::open_settings(""),
            _ => {}
        }
    }
}

impl Render for AppMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Handles scale and output changes.
        self.left = within(self.name_left, f32::from(window.viewport_size().width));
        let rows = self.list.rows(cx, |m| &mut m.list, |this, i, window, cx| this.choose(i, window, cx), |this, i, _, _, cx| {
            this.list.lit = this.list.entries.get(i).filter(|e| e.enabled && !e.separator).map(|_| i);
            cx.notify();
        });
        let content = div().p(px(crate::menu::PADDING)).flex().flex_col().text_size(px(crate::menu::TEXT)).children(rows);
        let panel = self.grown.panel(surface::panel_round("app-menu", crate::look::shape::MENU, cx).role(gpui::Role::Menu), content, crate::menu::WIDTH, 0.1, 0., crate::look::Depth::Panel, window);
        div()
            .size_full()
            .flex()
            .map(|d| surface::by_the_bar(d, MARGIN))
            .pl(gpui::px(self.left))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(panel)
    }
}

// ---------------------------------------------------------------- About

pub struct About {
    front: Front,
    version: Option<String>,
    focus: FocusHandle,
}

#[derive(Default)]
struct AboutOpen(Option<WindowHandle<About>>);
impl Global for AboutOpen {}

fn about(front: Front, cx: &mut App) {
    let (id, pid) = (front.entry.clone().unwrap_or_else(|| front.app_id.clone()), front.pid);
    cx.spawn(async move |cx| {
        let version = crate::bounded::apart(move || apps::version_of(&id, pid)).await.flatten();
        let _ = cx.update(|cx| open_about(front, version, cx));
    })
    .detach();
}

fn open_about(front: Front, version: Option<String>, cx: &mut App) {
    if let Some(window) = cx.default_global::<AboutOpen>().0.take() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("about", display.as_ref());
    let note = format!("open=1 app={} name={} version={}\n", front.app_id, front.name.replace(' ', "_"), version.as_deref().unwrap_or("none"));
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_screen(window, cx);
        cx.new(|cx: &mut Context<About>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
                let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-about"), &note);
            }
            About { front, version, focus }
        })
    });
    surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(AboutOpen(opened.ok()));
}

impl Drop for About {
    fn drop(&mut self) {
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let _ = std::fs::write(std::path::Path::new(&dir).join("nami-desktop-about"), "open=0\n");
        }
    }
}

impl Render for About {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let icon: gpui::AnyElement = match &self.front.icon {
            Some(icon) => img(crate::pictures::sharp(icon, 64.)).size(px(64.)).into_any_element(),
            None => crate::icons::letter_tile(&self.front.name, 56.).into_any_element(),
        };
        let panel = surface::panel("about", cx)
            .w(px(300.))
            .p(px(24.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(div().pb(px(6.)).child(icon))
            .child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(self.front.name.clone()))
            // Name and version only: the app id is for programs, not people.
            .when_some(self.version.clone(), |d, v| d.child(div().text_color(rgb(color::muted())).child(format!("Version {v}"))));
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.focus)
            .on_key_down(|e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" || e.keystroke.key == "enter" {
                    window.remove_window();
                }
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(crate::motion::enter("about-in", panel))
    }
}

/// For tests: opens the menu without animation at the bar name's last position.
pub fn open_by_keys(state: &gpui::Entity<crate::state::State>, cx: &mut App) {
    let front = front_of(state.read(cx), &mut apps::Apps::default());
    let left = NAME_LEFT.load(std::sync::atomic::Ordering::Relaxed) as f32;
    toggle(front, left, false, cx);
}

pub static NAME_LEFT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn front_of(state: &crate::state::State, known: &mut apps::Apps) -> Option<Front> {
    let w = state.front_window()?;
    // Settings' window showing Apps counts as Apps, as in the Dock.
    let id = apps::app_of_window(&w.app_id, &w.title);
    let app = known.find(id).or_else(|| apps::part_of(id).and_then(|of| known.find(of)));
    let name = app.as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| w.app_id.rsplit('.').next().filter(|n| !n.is_empty()).unwrap_or(&w.app_id).to_string());
    let mine: Vec<&crate::state::AppWindow> = state.windows.iter().filter(|o| apps::app_of_window(&o.app_id, &o.title) == id).collect();
    // In tiling mode all windows can be hidden; in scrolling mode only floating ones.
    let can_hide = mine.iter().any(|o| o.floating) || crate::look::windows_mode() == "tiling";
    Some(Front {
        app_id: w.app_id.clone(),
        entry: app.as_ref().map(|a| a.id.clone()),
        name,
        icon: app.and_then(|a| a.icon.clone()),
        window: w.id,
        windows: mine.iter().map(|o| o.id).collect(),
        pid: w.pid,
        can_hide,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(key: &str, action: &str) -> Bound {
        Bound { key: key.into(), title: None, action: action.into() }
    }

    fn front(can_hide: bool) -> Front {
        Front { app_id: "org.gnome.Calculator".into(), entry: None, name: "Calculator".into(), icon: None, window: 1, windows: vec![1], pid: None, can_hide }
    }

    #[test]
    fn as_a_macs_app_menu() {
        let said: Vec<String> = lines(Some(&front(true))).into_iter().map(|l| l.map_or("-".into(), |(label, _)| label)).collect();
        assert_eq!(said, ["About Calculator", "-", "Hide Calculator", "Hide Others", "-", "Quit Calculator"]);
        let said: Vec<String> = lines(Some(&front(false))).into_iter().map(|l| l.map_or("-".into(), |(label, _)| label)).collect();
        assert_eq!(said, ["About Calculator", "-", "Quit Calculator"]);
        let said: Vec<String> = lines(None).into_iter().map(|l| l.map_or("-".into(), |(label, _)| label)).collect();
        assert_eq!(said, ["About This Computer", "-", "Settings…"]);
    }

    #[test]
    fn keys_as_niri_has_them() {
        let mac = [b("Super+Q", "Spawn([\"/etc/namios/windows\", \"quit\"])"), b("Super+H", "HideApp"), b("Super+Alt+H", "HideOthers"), b("Super+Alt+,", "Spawn([\"/run/current-system/sw/bin/nami-desktop\", \"settings\"])")];
        assert_eq!(key_of(&Does::Quit, &mac).as_deref(), Some("Super+Q"));
        assert_eq!(key_of(&Does::Hide, &mac).as_deref(), Some("Super+H"));
        assert_eq!(key_of(&Does::HideOthers, &mac).as_deref(), Some("Super+Alt+H"));
        assert_eq!(key_of(&Does::Settings, &mac).as_deref(), Some("Super+Alt+,"));
        // Linux key mode: Super+Q closes a window, not the app.
        let linux = [b("Super+Q", "CloseWindow"), b("Super+,", "Spawn([\"/run/current-system/sw/bin/nami-desktop\", \"settings\"])")];
        assert_eq!(key_of(&Does::Quit, &linux), None);
        assert_eq!(key_of(&Does::Hide, &linux), None);
        assert_eq!(key_of(&Does::Settings, &linux).as_deref(), Some("Super+,"));
        assert_eq!(key_of(&Does::About, &linux), None);
    }
}
