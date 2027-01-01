//! Connect to Screen: lists VNC servers (avahi `_rfb._tcp`) and Tailscale devices, or takes
//! an address, and opens it in Connections.

use gpui::prelude::*;
use gpui::{App, Context, Entity, FontWeight, Global, KeyDownEvent, MouseButton, Window, WindowHandle, div, rgb, rgba};

use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Press, color, px, text};
use crate::surface;

const WIDTH: f32 = 420.;

#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub tailnet: bool,
}

pub struct Connect {
    address: Entity<TextInput>,
    found: Vec<Found>,
    looked: bool,
    selected: Option<usize>,
}

#[derive(Default)]
struct Open(Option<WindowHandle<Connect>>);
impl Global for Open {}

/// Parses `avahi-browse -rpt` output, deduplicated, leaving out this host.
pub fn found_in(said: &str, this: &str) -> Vec<Found> {
    let mut all: Vec<Found> = Vec::new();
    for line in said.lines() {
        let f: Vec<&str> = line.split(';').collect();
        if f.len() < 9 || f[0] != "=" {
            continue;
        }
        // avahi escapes: `\032` is a space, `\046` an ampersand.
        let name = unescape(f[3]);
        let host = f[6].to_string();
        let port = f[8].parse().unwrap_or(5900);
        if host.trim_end_matches(".local").eq_ignore_ascii_case(this) || all.iter().any(|a| a.host == host && a.port == port) {
            continue;
        }
        all.push(Found { name, host, port, tailnet: false });
    }
    all.sort_by_key(|a| a.name.to_lowercase());
    all
}

fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let code = if b[i] == b'\\' { s.get(i + 1..i + 4).and_then(|d| d.parse::<u8>().ok()) } else { None };
        match code {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// To `vnc://host:port`; None if invalid.
pub fn address_of(typed: &str) -> Option<String> {
    let t = typed.trim().trim_start_matches("vnc://").trim_end_matches('/');
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("vnc://{t}"))
}

fn open(address: &str) {
    crate::bounded::go(std::process::Command::new("gnome-connections").arg(address));
}

pub fn show(cx: &mut App) {
    if let Some(window) = cx.default_global::<Open>().0 {
        if window.update(cx, |_, window, _| window.activate_window()).is_ok() {
            return;
        }
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_all("connect", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_all(window, cx);
        let address = cx.new(|cx| {
            let mut field = TextInput::new(cx, "Computer name or IP address", "", false);
            field.small = true;
            field
        });
        window.focus(&gpui::Focusable::focus_handle(address.read(cx), cx), cx);
        cx.new(|cx: &mut Context<Connect>| {
            cx.observe(&address, |this: &mut Connect, _, cx| {
                this.selected = None;
                cx.notify();
            })
            .detach();
            // Off the UI thread: avahi needs a few seconds to hear every host.
            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_executor()
                    .spawn(async {
                        let said = crate::bounded::text("avahi-browse", &["-rpt", "_rfb._tcp"], std::time::Duration::from_secs(4));
                        let mut found = found_in(&said, std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim());
                        let tailnet = crate::tailscale::read().filter(|t| t.running()).map(|t| t.devices).unwrap_or_default();
                        found.extend(tailnet.into_iter().filter(|d| d.online && !d.address.is_empty()).map(|d| Found { name: d.name, host: d.address, port: 5900, tailnet: true }));
                        found
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.found = found;
                    this.looked = true;
                    cx.notify();
                });
            })
            .detach();
            Connect { address, found: Vec::new(), looked: false, selected: None }
        })
    });
    surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(Open(opened.ok()));
}

impl Connect {
    fn target(&self, cx: &App) -> Option<String> {
        match self.selected.and_then(|i| self.found.get(i)) {
            Some(f) => Some(format!("vnc://{}:{}", f.host, f.port)),
            None => address_of(&self.address.read(cx).content),
        }
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(address) = self.target(cx) {
            open(&address);
            window.remove_window();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.found.len();
        match event.keystroke.key.as_str() {
            "escape" if event.is_held => {}
            "escape" => window.remove_window(),
            "enter" => self.go(window, cx),
            "down" if n > 0 => {
                self.selected = Some(self.selected.map_or(0, |i| (i + 1).min(n - 1)));
                cx.notify();
            }
            "up" if n > 0 => {
                self.selected = self.selected.and_then(|i| i.checked_sub(1));
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Render for Connect {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = div()
            .h(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .rounded(crate::look::round(crate::look::shape::ROW))
            .bg(color::steadied(color::round_off()))
            .child(glyph("monitor", 14., color::muted()))
            .child(div().flex_1().min_w_0().child(self.address.clone()));
        let first_tailnet = self.found.iter().position(|f| f.tailnet);
        let rows = self.found.iter().enumerate().map(|(i, f)| {
            let on = self.selected == Some(i);
            let heading = (first_tailnet == Some(i)).then(|| div().px(px(6.)).pt(px(if i == 0 { 4. } else { 10. })).pb(px(4.)).text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).child("Tailscale"));
            let line = div()
                .id(("found", i))
                .h(px(40.))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .rounded(crate::look::round(crate::look::shape::ROW))
                .cursor_pointer()
                .press_row()
                .when(on, |d| d.bg(rgb(color::soft())))
                .hover(|s| s.bg(rgb(color::soft())))
                .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                    this.selected = Some(i);
                    if e.click_count() > 1 {
                        this.go(window, cx);
                    }
                    cx.notify();
                }))
                .child(div().size(px(26.)).flex().flex_none().items_center().justify_center().rounded_full().bg(color::round_off()).child(glyph("monitor", 14., color::text())))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).child(f.name.clone()))
                        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(f.host.trim_end_matches('.').to_string())),
                );
            div().flex().flex_col().children(heading).child(line)
        });
        let list = crate::look::module().p(px(4.)).flex().flex_col().gap(px(1.)).children(rows).when(self.found.is_empty(), |d| {
            d.child(
                div()
                    .h(px(64.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(text::META))
                    .text_color(rgb(color::muted()))
                    .child(if self.looked { "No computers found. Enter an address above." } else { "Looking for computers…" }),
            )
        });
        let can = self.target(cx).is_some();
        let buttons = div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(crate::look::push_button("cancel", "Cancel", false, true).on_click(|_, window, _| window.remove_window()))
            .child(crate::look::push_button("connect", "Connect", true, can).on_click(cx.listener(|this, _, window, cx| this.go(window, cx))));
        let panel = surface::panel("panel", cx)
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .role(gpui::Role::Dialog)
            .aria_label("Connect to Screen")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px(px(4.)).text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).child("Connect to Screen"))
            .child(field)
            .child(div().px(px(4.)).pt(px(2.)).text_size(px(text::META)).font_weight(FontWeight::MEDIUM).text_color(rgb(color::muted())).child("On Your Network"))
            .child(list)
            .child(buttons);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(surface::DIM))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_on_the_network() {
        let said = "+;eth0;IPv4;studio;_rfb._tcp;local\n\
=;eth0;IPv4;Ada\\226\\128\\153s\\032MacBook;_rfb._tcp;local;Adas-MacBook.local;192.168.1.30;5900;\"txt\"\n\
=;eth0;IPv6;Ada\\226\\128\\153s\\032MacBook;_rfb._tcp;local;Adas-MacBook.local;fe80::1;5900;\n\
=;eth0;IPv4;namios;_rfb._tcp;local;namios.local;192.168.1.226;5900;\n\
=;wlan0;IPv4;studio;_rfb._tcp;local;studio.local;192.168.1.40;5901;\n";
        let found = found_in(said, "namios");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].host, "Adas-MacBook.local");
        assert_eq!(found[0].name, "Ada\u{2019}s MacBook");
        assert_eq!(found[1], Found { name: "studio".into(), host: "studio.local".into(), port: 5901, tailnet: false });
        assert_eq!(address_of(" vnc://studio.local:5901/ "), Some("vnc://studio.local:5901".into()));
        assert_eq!(address_of("192.168.1.5"), Some("vnc://192.168.1.5".into()));
        assert_eq!(address_of("  "), None);
    }
}
