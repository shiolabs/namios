//! The Share sheet: apps that open all of the picked files, and LocalSend devices on the network.
//! Opened by `nami-desktop share <file>…`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::prelude::*;
use gpui::{App, Context, FontWeight, Global, KeyDownEvent, MouseButton, ScrollHandle, Window, WindowHandle, div, rgb, rgba};

use crate::apps::{self, Entry};
use crate::icons::glyph;
use crate::localsend::discover::{self, Device, Found};
use crate::localsend::protocol::{self, Info};
use crate::localsend::send::{self, Item, Progress};
use crate::localsend::{service, tls};
use crate::look::{Press, color, px, text};
use crate::share_apps::Gets;
use crate::share_from::{From, Source};
use crate::share_components::{self, Target};
use crate::surface;
use crate::tip::Tip;

const WIDTH: f32 = 460.;
const ROUND: f32 = 60.;
const CELL: f32 = 96.;
/// The app list scrolls past this height: two rows and part of a third.
const APPS_HIGH: f32 = 236.;

enum Heard {
        /// With the source they're of.
    Apps(usize, Vec<Entry>, Vec<Target>),
    Items(usize, Vec<Item>),
    Found(Device),
    Looked,
    Going(String, Progress),
}

pub struct Sheet {
    picked: Vec<PathBuf>,
    gets: Gets,
        /// The shortcut's: what's selected, what's copied. `picked` is one's files.
    sources: Vec<Source>,
    source: usize,
        /// `None` until read.
    apps: Option<Vec<Entry>>,
    /// After the apps, among them.
    components: Vec<Target>,
    apps_scroll: ScrollHandle,
        /// A copy couldn't be made.
    failed: bool,
        /// Folders expanded to their files. `None` until read.
    items: Option<Vec<Item>>,
    found: Found,
    looked: bool,
        /// Keyed by fingerprint.
    going: HashMap<String, Progress>,
    stops: HashMap<String, Arc<AtomicBool>>,
    stop_looking: Arc<AtomicBool>,
        /// Into the actions, the apps, then the devices.
    selected: Option<usize>,
    me: Option<Info>,
    tell: mpsc::UnboundedSender<Heard>,
    focus: gpui::FocusHandle,
}

#[derive(Default)]
struct Open(Option<WindowHandle<Sheet>>);
impl Global for Open {}

/// Tests: ask only these addresses, no network discovery.
fn only() -> Option<Vec<SocketAddr>> {
    let said = std::env::var("NAMI_NEARBY_ONLY").ok().filter(|s| !s.is_empty())?;
    Some(said.split(',').filter_map(|a| a.trim().parse().ok()).collect())
}

/// The Share shortcut: what's selected in the app in front, or what's copied.
pub fn selected(cx: &mut App) {
    // An open one's files are replaced: it goes first.
    close_open(cx);
    cx.spawn(async move |cx| {
        let sources = cx.background_executor().spawn(async { crate::share_from::gather() }).await;
        let _ = cx.update(|cx| {
            let (picked, gets) = sources.first().map(of_source).unwrap_or((Vec::new(), Gets::Them));
            open(picked, gets, sources, cx);
        });
    })
    .detach();
}

fn of_source(s: &Source) -> (Vec<PathBuf>, Gets) {
    (s.files.clone(), if s.made { Gets::CopyInDownloads } else { Gets::Them })
}

fn close_open(cx: &mut App) {
    if let Some(window) = cx.default_global::<Open>().0.take() {
        let _ = window.update(cx, |sheet, window, _| {
            sheet.stop_all();
            window.remove_window();
        });
    }
}

pub fn show(picked: Vec<String>, gets: Gets, cx: &mut App) {
    let picked: Vec<PathBuf> = picked.into_iter().map(PathBuf::from).filter(|p| p.exists()).collect();
    if !picked.is_empty() {
        open(picked, gets, Vec::new(), cx);
    }
}

fn open(picked: Vec<PathBuf>, gets: Gets, sources: Vec<Source>, cx: &mut App) {
    close_open(cx);
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_all("share", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_all(window, cx);
        cx.new(|cx: &mut Context<Sheet>| {
            let (tell, mut heard) = mpsc::unbounded();
            cx.spawn(async move |this, cx| {
                while let Some(h) = heard.next().await {
                    if this.update(cx, |sheet: &mut Sheet, cx| sheet.heard(h, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let sheet = Sheet { picked: picked.clone(), gets, sources: sources.clone(), source: 0, apps: None, components: Vec::new(), apps_scroll: ScrollHandle::new(), failed: false, items: None, found: Found::default(), looked: false, going: HashMap::new(), stops: HashMap::new(), stop_looking: Arc::new(AtomicBool::new(false)), selected: None, me: None, tell: tell.clone(), focus };
            sheet.start(tell);
            sheet
        })
    });
    surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(Open(opened.ok()));
}

impl Sheet {
    fn start(&self, tell: mpsc::UnboundedSender<Heard>) {
        self.read();
        if self.picked.is_empty() {
            return;
        }
        let stop = self.stop_looking.clone();
        std::thread::spawn(move || {
            let fingerprint = tls::load_or_make(&tls::kept_in()).map(|i| i.fingerprint).unwrap_or_else(|_| protocol::random_hex(32));
            let me = Info::ours(&crate::receiving::name(), &fingerprint, protocol::PORT);
            let only = only();
                        // Ask devices Receiving saw recently first.
            if only.is_none() {
                for d in service::remembered(&service::nearby_file()) {
                    if d.info.fingerprint != me.fingerprint
                        && let Some(d) = discover::ask(d.at(), &me, std::time::Duration::from_millis(900))
                    {
                        let _ = tell.unbounded_send(Heard::Found(d));
                    }
                }
            }
            let t = tell.clone();
            discover::look(me, only, stop, move |d| {
                let _ = t.unbounded_send(Heard::Found(d));
            });
            let _ = tell.unbounded_send(Heard::Looked);
        });
    }

    /// Reads the picked files: their apps, their size.
    fn read(&self) {
        let (files, tell, source) = (self.picked.clone(), self.tell.clone(), self.source);
        std::thread::spawn(move || {
            let _ = tell.unbounded_send(Heard::Items(source, send::items(&files)));
            let _ = tell.unbounded_send(Heard::Apps(source, crate::share_apps::for_files(&files), share_components::for_files(&files, &crate::settings::read().components)));
        });
    }

    fn turn_to(&mut self, i: usize, cx: &mut Context<Self>) {
        // What's being sent is said beside its device: not under another's name.
        let Some(s) = self.sources.get(i).filter(|_| i != self.source && self.stops.is_empty()) else { return };
        (self.picked, self.gets) = of_source(s);
        self.source = i;
        (self.items, self.apps, self.selected, self.failed) = (None, None, None, false);
        self.components.clear();
        self.going.clear();
        self.read();
        cx.notify();
    }

    fn heard(&mut self, h: Heard, cx: &mut Context<Self>) {
        match h {
            Heard::Apps(of, ..) | Heard::Items(of, _) if of != self.source => return,
            Heard::Apps(_, apps, components) => {
                let (actions, more) = (self.actions().len(), apps.len() + components.len());
                self.selected = self.selected.map(|i| if i < actions { i } else { i + more });
                self.components = components;
                self.apps = Some(apps);
            }
            Heard::Items(_, items) => self.items = Some(items),
            Heard::Found(d) => {
                if !self.found.heard(d) {
                    return;
                }
            }
            Heard::Looked => self.looked = true,
            Heard::Going(fp, p) => {
                if p.over() {
                    self.stops.remove(&fp);
                }
                self.going.insert(fp, p);
            }
        }
        cx.notify();
    }

    fn me(&mut self) -> Info {
        self.me
            .get_or_insert_with(|| {
                let fingerprint = tls::load_or_make(&tls::kept_in()).map(|i| i.fingerprint).unwrap_or_else(|_| protocol::random_hex(32));
                Info::ours(&crate::receiving::name(), &fingerprint, protocol::PORT)
            })
            .clone()
    }

    fn actions(&self) -> &[crate::share_actions::Action] {
        self.sources.get(self.source).map_or(&[], |s| &s.actions)
    }

    fn app_count(&self) -> usize {
        self.apps.as_ref().map_or(0, Vec::len) + self.components.len()
    }

    /// Opens the picked files in app `i`, and closes.
    fn open_in(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let apps = self.apps.as_deref().unwrap_or_default();
        if let Some(target) = i.checked_sub(apps.len()).and_then(|i| self.components.get(i)) {
            let component = target.component.clone();
            match target.given(self.gets) {
                Ok(given) => {
                    self.close(window);
                    cx.defer(move |cx| crate::component_panel::share(component, given, cx));
                }
                Err(e) => {
                    eprintln!("share: copying failed: {e}");
                    self.failed = true;
                    cx.notify();
                }
            }
            return;
        }
        let Some(entry) = apps.get(i) else { return };
        let files = match self.gets.files(&self.picked) {
            Ok(files) => files,
            Err(e) => {
                eprintln!("share: copying failed: {e}");
                self.failed = true;
                cx.notify();
                return;
            }
        };
        apps::start_with(entry, &files);
        self.close(window);
    }

    fn choose(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(i);
        if let Some(action) = self.actions().get(i) {
            crate::bounded::go(std::process::Command::new("xdg-open").arg(&action.address));
            return self.close(window);
        }
        let i = i - self.actions().len();
        match i.checked_sub(self.app_count()) {
            None => self.open_in(i, window, cx),
            Some(device) => self.press(device, cx),
        }
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = Some(i);
        if let Some(app) = i.checked_sub(self.actions().len()).filter(|i| *i < self.app_count()) {
            self.apps_scroll.scroll_to_item(app);
        }
        cx.notify();
    }

        /// Stops the send instead if one is in progress.
    fn press(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(d) = self.found.devices.get(i).cloned() else { return };
        let Some(items) = self.items.clone().filter(|i| !i.is_empty()) else { return };
        let fp = d.info.fingerprint.clone();
        if let Some(stop) = self.stops.get(&fp) {
            stop.store(true, Ordering::Relaxed);
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.stops.insert(fp.clone(), stop.clone());
        self.going.insert(fp.clone(), Progress::Waiting);
        let (me, tell) = (self.me(), self.tell.clone());
        std::thread::spawn(move || {
            send::send(d.at(), d.info.https(), &me, &items, &stop, &mut |p| {
                let _ = tell.unbounded_send(Heard::Going(fp.clone(), p));
            });
        });
        cx.notify();
    }

    fn stop_all(&mut self) {
        self.stop_looking.store(true, Ordering::Relaxed);
        for stop in self.stops.values() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn close(&mut self, window: &mut Window) {
        self.stop_all();
        window.remove_window();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.actions().len() + self.app_count() + self.found.devices.len();
        match event.keystroke.key.as_str() {
            "escape" if event.is_held => {}
            "escape" => self.close(window),
            "enter" | "space" => {
                if let Some(i) = self.selected {
                    self.choose(i, window, cx);
                }
            }
            "right" | "down" | "tab" if n > 0 => {
                self.select(self.selected.map_or(0, |i| (i + 1) % n), cx);
            }
            letter @ ("1" | "2") if event.keystroke.modifiers.control || event.keystroke.modifiers.platform => self.turn_to(if letter == "1" { 0 } else { 1 }, cx),
            "left" | "up" if n > 0 => {
                self.select(self.selected.map_or(n - 1, |i| (i + n - 1) % n), cx);
            }
            _ => {}
        }
    }

        /// E.g. "“a.jpg” · 2.4 MB", "3 items · 10 MB".
    fn what(&self) -> String {
        match &self.items {
            None => "\u{2026}".into(),
            Some(items) if items.is_empty() => "Nothing to send".into(),
            Some(items) => {
                let total: u64 = items.iter().map(|i| i.size).sum();
                let words = self.sources.get(self.source).and_then(|s| s.words.clone());
                let what = match (self.picked.as_slice(), items.as_slice()) {
                    _ if words.is_some() => format!("\u{201c}{}\u{201d}", words.unwrap_or_default()),
                    ([one], _) => format!("\u{201c}{}\u{201d}", one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    (_, [one]) => format!("\u{201c}{}\u{201d}", one.name),
                    (picked, _) => format!("{} items", picked.len()),
                };
                format!("{what} \u{b7} {}", protocol::size_said(total))
            }
        }
    }
}

fn heading(said: &'static str) -> gpui::Div {
    div().px(px(4.)).text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).child(said)
}

/// Returns the status text and whether it's an error.
pub fn said(p: Option<&Progress>) -> (String, bool) {
    match p {
        None => (String::new(), false),
        Some(Progress::Waiting) => ("Waiting\u{2026}".into(), false),
        Some(Progress::Sending { sent, total }) => (format!("Sending\u{2026} {}%", if *total == 0 { 100 } else { (sent * 100 / total).min(100) }), false),
        Some(Progress::Sent) => ("Sent".into(), false),
        Some(Progress::Declined) => ("Declined".into(), true),
        Some(Progress::Busy) => ("Busy".into(), true),
        Some(Progress::Pin) => ("Needs a PIN".into(), true),
        Some(Progress::Stopped) => ("Stopped".into(), false),
        Some(Progress::Failed(_)) => ("Couldn\u{2019}t Send".into(), true),
    }
}

impl Render for Sheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can = self.items.as_ref().is_some_and(|i| !i.is_empty());
        let before = self.actions().len();
        let first = before + self.app_count();
        let actions = (before > 0).then(|| {
            div().flex().flex_wrap().gap(px(8.)).children(self.actions().iter().enumerate().map(|(i, a)| {
                crate::look::push_button(a.id, a.label, false, true)
                    .when(self.selected == Some(i), |b| b.bg(crate::look::color::round_off()))
                    .role(gpui::Role::Button)
                    .aria_label(a.label)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(i, window, cx)))
            }))
        });
        let cells = self.found.devices.iter().enumerate().map(|(i, d)| {
            let progress = self.going.get(&d.info.fingerprint);
            let (status, bad) = said(progress);
            let along = match progress {
                Some(Progress::Sending { sent, total }) if *total > 0 => Some(((sent * 100) / total).min(100) as u32),
                Some(Progress::Waiting) => Some(0),
                Some(Progress::Sent) => Some(100),
                _ => None,
            };
            let ink = crate::pods_art::Ink { track: color::line(), fill: color::accent(), low: color::accent(), charging: color::accent() };
            let ring = along.map(|percent| div().absolute().top(px(-4.)).left(px(-4.)).size(px(ROUND + 8.)).child(crate::pods_art::ring(Some(crate::pods::Charge { percent, charging: false }), ROUND + 8., 1., ink)));
            let round = div()
                .relative()
                .size(px(ROUND))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(color::round_off())
                .children(ring)
                .child(glyph(if d.info.mobile() { "phone" } else { "computer" }, 26., color::text()));
            let on = self.selected == Some(first + i);
            let fp = d.info.fingerprint.clone();
            let going = self.stops.contains_key(&fp);
            div()
                .id(("device", i))
                .w(px(CELL))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .py(px(8.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .when(can, |d| d.cursor_pointer().press_row().hover(|s| s.bg(rgb(color::soft()))))
                .when(on, |d| d.bg(rgb(color::soft())))
                .role(gpui::Role::Button)
                .aria_label(d.info.alias.clone())
                .aria_description(if status.is_empty() { d.info.device_model.clone().unwrap_or_default() } else { status.clone() })
                .on_click(cx.listener(move |this, _, window, cx| this.choose(first + i, window, cx)))
                .when(going, |d| d.tip("Stop Sending"))
                .child(round)
                .child(
                    div()
                        .w_full()
                        .px(px(4.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(div().text_size(px(text::META)).line_height(px(15.)).font_weight(FontWeight::MEDIUM).text_center().child(crate::tip::cut(d.info.alias.clone())))
                        .child(
                            div()
                                .text_size(px(text::META))
                                .line_height(px(15.))
                                .text_color(rgb(if bad { color::bad() } else { color::muted() }))
                                .child(if status.is_empty() { d.info.device_model.clone().unwrap_or_default() } else { status }),
                        ),
                )
        });
        let none = self.found.devices.is_empty();
        let empty = div()
            .h(px(150.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .child(div().text_size(px(text::BODY)).font_weight(FontWeight::MEDIUM).child(if self.looked { "No Devices Found" } else { "Looking for Devices\u{2026}" }))
            .child(div().max_w(px(320.)).text_center().text_size(px(text::META)).text_color(rgb(color::muted())).child("Open LocalSend on a phone or another computer on this network."));
        let list = crate::look::module().p(px(8.)).min_h(px(150.)).when(none, |d| d.child(empty)).when(!none, |d| d.flex().flex_wrap().gap(px(4.)).children(cells));
        let apps = self.apps.as_ref().map(|apps| {
            let cell = |i: usize, name: &str, icon: gpui::AnyElement| {
                div()
                    .id(("app", i))
                    .w(px(CELL))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .py(px(8.))
                    .rounded(crate::look::round(crate::look::shape::ROW))
                    .cursor_pointer()
                    .press_row()
                    .hover(|s| s.bg(rgb(color::soft())))
                    .when(self.selected == Some(before + i), |d| d.bg(rgb(color::soft())))
                    .role(gpui::Role::Button)
                    .aria_label(name.to_string())
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(before + i, window, cx)))
                    .child(icon)
                    .child(div().w_full().px(px(4.)).text_size(px(text::META)).line_height(px(15.)).font_weight(FontWeight::MEDIUM).text_center().child(crate::tip::cut(name.to_string())))
            };
            let component_icon = |t: &Target| {
                let ground = div().size(px(40.)).flex().items_center().justify_center().rounded(crate::look::round(10.)).bg(color::round_off()).child(glyph(t.component.icon(), 22., color::text()));
                div().size(px(48.)).flex().items_center().justify_center().child(ground).into_any_element()
            };
            let mut cells: Vec<_> = apps.iter().enumerate().map(|(i, e)| cell(i, &e.name, crate::launcher::app_icon(e, 48.))).collect();
            cells.extend(self.components.iter().enumerate().map(|(i, t)| cell(apps.len() + i, &t.component.name, component_icon(t))));
            let empty = cells.is_empty();
            let grid = div().id("apps").max_h(px(APPS_HIGH)).overflow_y_scroll().track_scroll(&self.apps_scroll).flex().flex_wrap().gap(px(4.)).children(cells);
            let none = div().py(px(12.)).text_center().text_size(px(text::META)).text_color(rgb(color::muted())).child(if self.picked.len() == 1 { "No installed app opens this file.".to_string() } else { format!("No installed app opens all {} items.", self.picked.len()) });
            div().flex().flex_col().gap(px(6.)).child(heading(if self.gets == Gets::CopyBeside { "Open a Copy In" } else { "Open In" })).child(crate::look::module().p(px(8.)).map(|m| if empty { m.child(none) } else { m.child(grid) }))
        });
        let nothing = self.picked.is_empty();
        let turn = (self.sources.len() > 1).then(|| {
            div().flex().flex_none().gap(px(2.)).children(self.sources.iter().enumerate().map(|(i, s)| {
                let label = match s.from {
                    From::Selection => "Selection",
                    From::Clipboard => "Clipboard",
                };
                crate::look::tab(("source", i), label, i == self.source).role(gpui::Role::Tab).on_click(cx.listener(move |this, _, _, cx| this.turn_to(i, cx)))
            }))
        });
        let sending = !self.stops.is_empty();
        let buttons = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().px(px(4.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(if self.failed { "The copy couldn\u{2019}t be saved." } else if sending { "Closing stops sending." } else { "" }))
            .child(crate::look::push_button("done", if sending { "Cancel" } else { "Done" }, !sending, true).on_click(cx.listener(|this, _, window, _| this.close(window))));
        let panel = surface::panel("panel", cx)
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .role(gpui::Role::Dialog)
            .aria_label("Share")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().size(px(32.)).flex().flex_none().items_center().justify_center().rounded(crate::look::ends(32.)).bg(rgb(color::accent_fill())).child(glyph("share", 17., color::on_accent())))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child("Share"))
                            .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(if nothing { "Nothing is selected or copied.".to_string() } else { self.what() }))),
                    )
                    .children(turn),
            )
            .when(nothing, |d| d.child(crate::look::module().p(px(16.)).text_center().text_size(px(text::META)).text_color(rgb(color::muted())).child("Select text or copy something, then press the shortcut again.")))
            .when(!nothing, |d| d.children(actions).children(apps).child(div().flex().flex_col().gap(px(6.)).child(heading("Nearby Devices")).child(list)))
            .child(buttons);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(surface::DIM))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| this.close(window)))
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(panel)
    }
}

/// However the sheet goes (a click outside removes its window), sending and looking stop.
impl Drop for Sheet {
    fn drop(&mut self) {
        self.stop_all();
        if !self.sources.is_empty() {
            crate::share_from::clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_sending_is_said() {
        assert_eq!(said(None), (String::new(), false));
        assert_eq!(said(Some(&Progress::Waiting)).0, "Waiting\u{2026}");
        assert_eq!(said(Some(&Progress::Sending { sent: 45, total: 100 })).0, "Sending\u{2026} 45%");
        assert_eq!(said(Some(&Progress::Sending { sent: 0, total: 0 })).0, "Sending\u{2026} 100%");
        assert_eq!(said(Some(&Progress::Declined)), ("Declined".into(), true));
        assert_eq!(said(Some(&Progress::Failed("x".into()))), ("Couldn\u{2019}t Send".into(), true));
    }
}
