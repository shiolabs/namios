//! The Nearby share sheet: files to send and LocalSend devices on the network.
//! Opened by `nami-desktop share <file>…`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::prelude::*;
use gpui::{App, Context, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div, rgb, rgba};

use crate::icons::glyph;
use crate::localsend::discover::{self, Device, Found};
use crate::localsend::protocol::{self, Info};
use crate::localsend::send::{self, Item, Progress};
use crate::localsend::{service, tls};
use crate::look::{Press, color, px, text};
use crate::surface;
use crate::tip::Tip;

const WIDTH: f32 = 460.;
const ROUND: f32 = 60.;
const CELL: f32 = 96.;

enum Heard {
    Items(Vec<Item>),
    Found(Device),
    Looked,
    Going(String, Progress),
}

pub struct Sheet {
    picked: Vec<PathBuf>,
        /// Folders expanded to their files. `None` until read.
    items: Option<Vec<Item>>,
    found: Found,
    looked: bool,
        /// Keyed by fingerprint.
    going: HashMap<String, Progress>,
    stops: HashMap<String, Arc<AtomicBool>>,
    stop_looking: Arc<AtomicBool>,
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

pub fn show(picked: Vec<String>, cx: &mut App) {
    let picked: Vec<PathBuf> = picked.into_iter().map(PathBuf::from).filter(|p| p.exists()).collect();
    if picked.is_empty() {
        return;
    }
    if let Some(window) = cx.default_global::<Open>().0.take() {
        let _ = window.update(cx, |sheet, window, _| {
            sheet.stop_all();
            window.remove_window();
        });
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_all("share", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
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
            let sheet = Sheet { picked: picked.clone(), items: None, found: Found::default(), looked: false, going: HashMap::new(), stops: HashMap::new(), stop_looking: Arc::new(AtomicBool::new(false)), selected: None, me: None, tell: tell.clone(), focus };
            sheet.start(tell);
            sheet
        })
    });
    surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(Open(opened.ok()));
}

impl Sheet {
    fn start(&self, tell: mpsc::UnboundedSender<Heard>) {
        let (picked, stop) = (self.picked.clone(), self.stop_looking.clone());
        std::thread::spawn(move || {
            let _ = tell.unbounded_send(Heard::Items(send::items(&picked)));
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

    fn heard(&mut self, h: Heard, cx: &mut Context<Self>) {
        match h {
            Heard::Items(items) => self.items = Some(items),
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
        let n = self.found.devices.len();
        match event.keystroke.key.as_str() {
            "escape" if event.is_held => {}
            "escape" => self.close(window),
            "enter" | "space" => {
                if let Some(i) = self.selected {
                    self.press(i, cx);
                }
            }
            "right" | "down" | "tab" if n > 0 => {
                self.selected = Some(self.selected.map_or(0, |i| (i + 1) % n));
                cx.notify();
            }
            "left" | "up" if n > 0 => {
                self.selected = Some(self.selected.map_or(n - 1, |i| (i + n - 1) % n));
                cx.notify();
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
                let what = match (self.picked.as_slice(), items.as_slice()) {
                    ([one], _) => format!("\u{201c}{}\u{201d}", one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    (_, [one]) => format!("\u{201c}{}\u{201d}", one.name),
                    (picked, _) => format!("{} items", picked.len()),
                };
                format!("{what} \u{b7} {}", protocol::size_said(total))
            }
        }
    }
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
            let on = self.selected == Some(i);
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
                .rounded(px(crate::look::shape::ROW))
                .when(can, |d| d.cursor_pointer().press_row().hover(|s| s.bg(rgb(color::soft()))))
                .when(on, |d| d.bg(rgb(color::soft())))
                .role(gpui::Role::Button)
                .aria_label(d.info.alias.clone())
                .aria_description(if status.is_empty() { d.info.device_model.clone().unwrap_or_default() } else { status.clone() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = Some(i);
                    this.press(i, cx);
                }))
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
        let sending = !self.stops.is_empty();
        let buttons = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().px(px(4.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(if sending { "Closing stops sending." } else { "Devices with LocalSend open appear here." }))
            .child(crate::look::push_button("done", if sending { "Cancel" } else { "Done" }, !sending, true).on_click(cx.listener(|this, _, window, _| this.close(window))));
        let panel = surface::panel("panel", cx)
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .role(gpui::Role::Dialog)
            .aria_label("Nearby")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().size(px(32.)).flex().flex_none().items_center().justify_center().rounded_full().bg(rgb(color::accent())).child(glyph("nearby", 17., color::on_accent())))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().text_size(px(text::HEADLINE)).font_weight(FontWeight::SEMIBOLD).child("Nearby"))
                            .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(self.what()))),
                    ),
            )
            .child(list)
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
            .font_family("Geist")
            .child(panel)
    }
}

/// However the sheet goes (a click outside removes its window), sending and looking stop.
impl Drop for Sheet {
    fn drop(&mut self) {
        self.stop_all();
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
