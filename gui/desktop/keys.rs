//! Keyboard Shortcuts overlay (`nami-desktop keys`, Super+Shift+/): the keyboard in the active
//! layout, labelled with niri's live bindings plus common app shortcuts.
//! While open, niri's shortcuts are inhibited and delivered here.

use crate::look::Type as _;
use gpui::prelude::*;
use gpui::{Animation, AnimationExt, App, Context, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, ModifiersChangedEvent, MouseButton, Window, WindowHandle, div, rgb, rgba};

use crate::icons::glyph;
use crate::input::TextInput;
use crate::keys_board::{self as board, Cap, Entry, Face, Kind, Mods};
use crate::look::{color, px, text};
use crate::surface;

pub struct Keys {
    focus: FocusHandle,
    search: Entity<TextInput>,
    /// `None` until niri answers, empty if it couldn't be asked.
    entries: Option<Vec<Entry>>,
    mac: bool,
    keys: Vec<(Cap, Face)>,
    /// Shown while none are held.
    picked: Mods,
    hover: Option<u32>,
    chosen: Option<u32>,
    line_hover: Option<usize>,
    /// The field also notifies on caret moves, so this dedups.
    asked: Option<String>,
    closing: bool,
}

#[derive(Default)]
struct Open(Option<WindowHandle<Keys>>);
impl Global for Open {}

const IN: u64 = 140;
const OUT: u64 = 110;

/// Must run before the desktop's first window.
pub fn start() {
    #[cfg(target_os = "linux")]
    gpui_linux::inhibit_shortcuts_in("nami-desktop:keys");
}

pub fn toggle(cx: &mut App) {
    let open = cx.default_global::<Open>().0.take();
    if let Some(window) = open {
        if window.update(cx, |this, window, cx| this.close(window, cx)).is_ok() {
            return;
        }
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_all("keys", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        let search = cx.new(|cx| {
            let mut field = TextInput::new(cx, "Search Shortcuts", "", false);
            field.small = true;
            field
        });
        window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx), cx);
        cx.new(|cx: &mut Context<Keys>| {
            cx.observe(&search, |this: &mut Keys, _, cx| this.searched(cx)).detach();
            cx.spawn(async move |this, cx| {
                let said = crate::bounded::apart(crate::shortcuts::bound).await.flatten();
                let _ = this.update(cx, |keys, cx| {
                    let (binds, mac) = said.unwrap_or_default();
                    keys.mac = mac;
                    keys.entries = Some(if binds.is_empty() { Vec::new() } else { board::entries(&binds, mac) });
                    keys.searched(cx);
                    cx.notify();
                });
            })
            .detach();
            Keys { focus: cx.focus_handle(), search, entries: None, mac: false, keys: drawn(), picked: Mods::NONE, hover: None, chosen: None, line_hover: None, asked: None, closing: false }
        })
    });
    let opened = surface::said("Keyboard Shortcuts", opened).ok();
    surface::caught(outside, opened.map(Into::into), cx);
    cx.set_global(Open(opened));
}

fn drawn() -> Vec<(Cap, Face)> {
    #[cfg(target_os = "linux")]
    let (layout, said): (String, Vec<board::Said>) = gpui_linux::keyboard_keys().map(|(name, keys)| (name, keys.into_iter().map(|k| board::Said { code: k.code, name: k.name, text: k.text }).collect())).unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    let (layout, said): (String, Vec<board::Said>) = Default::default();
    board::board(board::iso(&layout)).into_iter().filter_map(|cap| Some((cap, board::face(cap.code, &said)?))).collect()
}

fn raised() -> gpui::Rgba {
    rgb(color::segment_on())
}

fn mark(in_apps: bool, size: f32) -> gpui::Div {
    let dot = div().flex_none().size(px(size)).rounded_full();
    if in_apps { dot.border_1().border_color(rgb(color::muted())) } else { dot.bg(rgb(color::muted())) }
}

impl Keys {
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if crate::motion::reduced() {
            window.remove_window();
            return;
        }
        self.closing = true;
        cx.notify();
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(crate::motion::ms(OUT)).await;
            let _ = cx.update(|window, _| window.remove_window());
        })
        .detach();
    }

    fn layer(&self, window: &Window) -> Mods {
        let m = window.modifiers();
        let held = Mods { super_: m.platform, ctrl: m.control, shift: m.shift, alt: m.alt };
        if held.is_empty() { self.picked } else { held }
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).content.trim().to_string()
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        if self.asked.as_ref() == Some(&query) {
            return;
        }
        // Left unset until niri answers, so the query is rechecked then.
        self.asked = self.entries.is_some().then(|| query.clone());
        if let Some(entries) = &self.entries {
            if let Some(layer) = board::layer_for(entries, &query, self.picked) {
                self.picked = layer;
            }
        }
        self.chosen = None;
        self.line_hover = None;
        cx.notify();
    }

    fn entry_at(&self, code: u32, mods: Mods) -> Option<&Entry> {
        let face = &self.keys.iter().find(|(c, _)| c.code == code)?.1;
        self.entries.as_ref()?.iter().find(|e| e.mods == mods && e.on(&face.bind))
    }

    fn in_layer(&self, mods: Mods, query: &str) -> Vec<&Entry> {
        let Some(entries) = &self.entries else { return Vec::new() };
        let mut list: Vec<&Entry> = entries.iter().filter(|e| e.mods == mods && (query.is_empty() || board::matches(e, query))).collect();
        let mut seen: Vec<String> = Vec::new();
        list.retain(|e| {
            let key = e.key.to_lowercase();
            let first = !seen.contains(&key);
            seen.push(key);
            first
        });
        list.sort_by_key(|e| (Kind::ALL.iter().position(|k| *k == e.kind), !self.keys.iter().any(|(_, f)| e.on(&f.bind))));
        list
    }

    /// Runs after closing, so it acts on the window that was in front.
    fn run(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = entry.run.clone() else { return };
        self.close(window, cx);
        std::thread::spawn(move || {
            std::thread::sleep(crate::motion::ms(OUT + 80));
            crate::niri::act(action);
        });
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let key = k.key.as_str();
        // Ignore repeat: a held Esc that closed something else would close this too.
        if key == "escape" {
            if !event.is_held {
                if self.query(cx).is_empty() && self.picked.is_empty() {
                    self.close(window, cx);
                } else {
                    self.search.update(cx, |field, cx| field.set(cx, ""));
                    self.picked = Mods::NONE;
                    self.chosen = None;
                    cx.notify();
                }
            }
            cx.stop_propagation();
            return;
        }
        if k.modifiers.platform && (key == "/" || key == "?") {
            self.close(window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "enter" {
            let layer = self.layer(window);
            let query = self.query(cx);
            let chosen = self.chosen.and_then(|c| self.entry_at(c, layer)).cloned();
            let found = chosen.or_else(|| self.in_layer(layer, &query).into_iter().find(|e| e.run.is_some() && (query.is_empty() || board::matches(e, &query))).cloned());
            if let Some(entry) = found {
                self.run(&entry, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        // Ctrl combos go to the search field while it has text.
        let shortcut = k.modifiers.platform || k.modifiers.alt || (k.modifiers.control && self.query(cx).is_empty());
        if shortcut {
            let faces: Vec<(u32, Face)> = self.keys.iter().map(|(c, f)| (c.code, f.clone())).collect();
            if let Some(code) = board::code_of_pressed(key, &faces) {
                self.picked = Mods { super_: k.modifiers.platform, ctrl: k.modifiers.control, shift: k.modifiers.shift, alt: k.modifiers.alt };
                self.chosen = Some(code);
                cx.notify();
            }
            cx.stop_propagation();
        }
    }

    fn click_key(&mut self, code: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, face)) = self.keys.iter().find(|(c, _)| c.code == code) else { return };
        if let Some(m) = face.modifier {
            self.picked = self.picked.toggled(m);
            self.chosen = None;
            cx.notify();
            return;
        }
        let layer = self.layer(window);
        match self.entry_at(code, layer).cloned() {
            Some(entry) if entry.run.is_some() => self.run(&entry, window, cx),
            _ => {
                self.chosen = Some(code);
                cx.notify();
            }
        }
    }

    fn cap(&self, cap: &Cap, face: &Face, u: f32, layer: Mods, query: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        const GAP: f32 = 5.;
        let code = cap.code;
        let entry = face.modifier.is_none().then(|| self.entry_at(code, layer)).flatten();
        let held = face.modifier.is_some_and(|m| layer.has(m));
        let found = query.is_empty() || entry.is_some_and(|e| board::matches(e, query));
        let pointed = self.hover == Some(code) || self.chosen == Some(code) || self.line_hover.and_then(|i| self.in_layer(layer, query).get(i).map(|e| e.on(&face.bind))).unwrap_or(false);
        let small = cap.h < 1.;
        let (fill, line, label_ink, ink) = match (entry, held) {
            (_, true) => (rgb(color::accent_fill()), rgba((color::accent_fill() << 8) | 0xff), color::on_accent(), color::on_accent()),
            (Some(e), _) if e.kind == Kind::InApps => (surface::well(0x0a), rgba((color::text() << 8) | 0x2e), color::muted(), color::text()),
            (Some(_), _) => (raised(), rgba((color::text() << 8) | 0x24), color::muted(), color::text()),
            (None, _) => (surface::well(if face.modifier.is_some() { 0x14 } else { 0x0a }), rgba((color::text() << 8) | 0x10), color::faint(), color::faint()),
        };
        let mut key = div()
            .id(("key", code as usize))
            .absolute()
            .left(px(cap.x * u + GAP / 2.))
            .top(px(cap.y * u + GAP / 2.))
            .w(px(cap.w * u - GAP))
            .h(px(cap.h * u - GAP))
            .flex()
            .flex_col()
            .justify_between()
            .px(px(5.))
            .py(px(if small { 3. } else { 4. }))
            .rounded(px(7.))
            .bg(fill)
            .border_1()
            .border_color(line)
            .when(entry.is_some_and(|e| e.kind == Kind::InApps), |d| d.border_dashed())
            .when(pointed, |d| d.border_2().border_color(rgba((color::text() << 8) | 0x73)))
            .when(!found, |d| d.opacity(0.32))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = if *hovered { Some(code) } else if this.hover == Some(code) { None } else { this.hover };
                if now != this.hover {
                    this.hover = now;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| this.click_key(code, window, cx)))
            .child(div().flex().justify_between().text_size(px(if face.label.chars().count() > 2 { 10. } else { 12. })).font_weight(FontWeight::MEDIUM).text_color(rgb(label_ink)).child(div().min_w_0().truncate().child(face.label.clone())));
        if let Some(e) = entry {
            let room = ((cap.w * u - GAP - 10.) / 5.6).floor().max(3.) as usize;
            let lines = board::lines_of(&e.short, room, if small { 1 } else { 2 });
            key = key.child(
                div()
                    .flex()
                    .flex_col()
                    .text_size(px(10.))
                    .line_height(px(12.))
                    .font_weight(if e.kind == Kind::InApps { FontWeight::NORMAL } else { FontWeight::SEMIBOLD })
                    .text_color(rgb(ink))
                    .children(lines.into_iter().map(|l| div().min_w_0().truncate().child(l))),
            );
        }
        key.into_any_element()
    }

    fn side(&self, layer: Mods, query: &str, height: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let pointed = self.hover.or(self.chosen);
        let detail = pointed.and_then(|code| self.keys.iter().find(|(c, _)| c.code == code)).filter(|(_, f)| f.modifier.is_none());
        if let Some((cap, face)) = detail {
            let entry = self.entry_at(cap.code, layer);
            let combo = |mods: Mods, key: &str| {
                let mut parts: Vec<String> = if mods.is_empty() { Vec::new() } else { mods.said().split('+').map(str::to_string).collect() };
                parts.push(key.to_string());
                div().flex().flex_wrap().items_center().gap(px(4.)).children(parts.into_iter().enumerate().flat_map(|(i, p)| {
                    let plus = (i > 0).then(|| div().text_color(rgb(color::faint())).child("+").into_any_element());
                    let cap = div().px(px(7.)).h(px(24.)).flex().items_center().rounded(px(6.)).bg(surface::well(0x14)).border_1().border_color(rgba((color::text() << 8) | 0x1a)).text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(p).into_any_element();
                    plus.into_iter().chain(std::iter::once(cap))
                }))
            };
            let body = match entry {
                Some(e) => {
                    let how = match (&e.run, e.kind) {
                        (_, Kind::InApps) => "Works in most apps. Press the keys in the app.",
                        (Some(_), _) => "Click the key, or press Enter, to do this now.",
                        (None, _) if e.short == "Shortcuts" => "Shows this window.",
                        (None, _) => "Press the keys to use this shortcut.",
                    };
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(div().flex().items_center().gap(px(6.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(mark(e.kind == Kind::InApps, 7.)).child(e.kind.name()))
                        .child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child(e.long.clone()))
                        .child(combo(e.mods, &e.key))
                        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(how))
                }
                None => div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(combo(layer, &face.bind))
                    .child(div().text_color(rgb(color::muted())).child(if layer.is_empty() { "This key types a character.".to_string() } else { format!("Nothing with {} and this key.", layer.said()) })),
            };
            return div().w_full().child(body).into_any_element();
        }
        let list = self.in_layer(layer, query);
        let title = if layer.is_empty() { "Without Modifiers".to_string() } else { layer.said().replace('+', " + ") };
        let rows = list.iter().enumerate().map(|(i, e)| {
            let found = query.is_empty() || board::matches(e, query);
            let entry = (*e).clone();
            div()
                .id(("line", i))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(26.))
                .px(px(6.))
                .rounded(px(crate::look::shape::ROW))
                .when(!found, |d| d.opacity(0.4))
                .hover(|s| s.bg(color::row_hover()))
                .when(entry.run.is_some(), |d| d.cursor_pointer())
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    let now = if *hovered { Some(i) } else if this.line_hover == Some(i) { None } else { this.line_hover };
                    if now != this.line_hover {
                        this.line_hover = now;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.run(&entry, window, cx)))
                .child(mark(e.kind == Kind::InApps, 6.))
                .child(div().flex_1().min_w_0().truncate().child(e.long.clone()))
                .child(div().flex_none().text_size(px(text::META)).text_color(rgb(color::muted())).child(board::key_said(&e.key)))
        });
        div()
            .id("side-list")
            .w_full()
            .max_h(px(height))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().pb(px(6.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .when(list.is_empty(), |d| d.child(div().text_color(rgb(color::muted())).child("Nothing uses these modifiers.")))
            .children(rows)
            .into_any_element()
    }
}

impl Render for Keys {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layer = self.layer(window);
        let query = self.query(cx);
        let wide = f32::from(window.viewport_size().width) / crate::look::scale();
        const SIDE: f32 = 300.;
        let u = ((wide.min(1360.) - 48. - SIDE - 24. - 44.) / board::WIDE).clamp(30., 58.);
        let (board_w, board_h) = (board::WIDE * u, board::TALL * u);
        let keys: Vec<gpui::AnyElement> = self.keys.clone().iter().map(|(cap, face)| self.cap(cap, face, u, layer, &query, cx)).collect();
        let drawn = div().relative().flex_none().w(px(board_w)).h(px(board_h)).children(keys);
        let entries = self.entries.clone().unwrap_or_default();
        let found: Vec<Entry> = if query.is_empty() { entries.clone() } else { entries.iter().filter(|e| board::matches(e, &query)).cloned().collect() };
        let chips: Vec<_> = board::layers(&found).into_iter().take(10).map(|(mods, n)| {
            let on = mods == layer;
            let said = if mods.is_empty() { "None".to_string() } else { mods.said().replace('+', " + ") };
            div()
                .id(gpui::ElementId::Name(format!("layer-{}", mods.said()).into()))
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(24.))
                .px(px(9.))
                .rounded_full()
                .cursor_pointer()
                .text_size(px(text::META))
                .when(on, |d| d.bg(rgb(color::segment_on())).shadow(crate::look::knob_shadow()).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.hover(|s| s.bg(color::row_hover())))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.picked = mods;
                    this.chosen = None;
                    cx.notify();
                }))
                .child(said)
                .child(div().text_color(rgb(color::muted())).child(n.to_string()))
        }).collect();
        let about = if self.mac { "Mac keys: Super+C copies. Super+Q quits." } else { "Linux keys: Ctrl+C copies. Super controls the desktop." };
        let swatch = |dashed: bool| {
            let key = div().w(px(14.)).h(px(10.)).rounded(px(3.)).border_1().border_color(rgba((color::text() << 8) | 0x2e));
            if dashed { key.bg(surface::well(0x0a)).border_dashed() } else { key.bg(raised()) }
        };
        let legend = [(false, "Desktop"), (true, Kind::InApps.name())].map(|(dashed, name)| div().flex().items_center().gap(px(6.)).child(swatch(dashed)).child(name));
        let side = match &self.entries {
            None => crate::motion::looking("keys-looking", "Loading…"),
            Some(e) if e.is_empty() => div().text_color(rgb(color::muted())).child("Shortcuts can't be loaded right now.").into_any_element(),
            Some(_) => self.side(layer, &query, board_h, cx),
        };
        let nothing_found = !query.is_empty() && found.is_empty() && self.entries.is_some();
        let panel = surface::sheet_round("panel", crate::look::shape::FLOATING, cx)
            .id("keys")
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(22.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(20.))
                    .child(div().flex().flex_col().gap(px(2.)).child(div().type_size(text::HEADLINE).font_weight(FontWeight::SEMIBOLD).child("Keyboard Shortcuts")).child(div().text_color(rgb(color::muted())).child("Hold Super, Ctrl, Alt or Shift, or click them below, to see what each key does.")))
                    .child(div().w(px(SIDE)).flex_none().h(px(30.)).flex().items_center().gap(px(8.)).px(px(10.)).rounded(px(crate::look::shape::ROW)).bg(color::steadied(color::round_off())).child(glyph("search", 14., color::muted())).child(div().flex_1().min_w_0().child(self.search.clone()))),
            )
            .child(div().flex().flex_wrap().items_center().gap(px(6.)).child(div().flex().flex_wrap().items_center().gap(px(2.)).p(px(2.)).rounded_full().bg(color::segment_track()).children(chips)).when(nothing_found, |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("No shortcuts found. Try a different search."))))
            .child(div().flex().gap(px(24.)).child(drawn).child(div().w(px(SIDE)).flex_none().child(side)))
            .child(
                div()
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(color::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .text_size(px(text::META))
                    .text_color(rgb(color::muted()))
                    .child(div().flex().flex_wrap().gap(px(14.)).children(legend))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(about)
                            .child(
                                div()
                                    .id("to-keyboard")
                                    .px(px(8.))
                                    .h(px(24.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .text_color(rgb(color::accent()))
                                    .hover(|s| s.bg(color::row_hover()))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close(window, cx);
                                        crate::niri::open_settings("keyboard");
                                    }))
                                    .child("Keyboard Settings…"),
                            ),
                    ),
            );
        let reduced = crate::motion::reduced();
        let root = div()
            .id("keys-root")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .on_modifiers_changed(cx.listener(|_, _: &ModifiersChangedEvent, _, cx| cx.notify()))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close(window, cx)))
            .bg(rgba(surface::DIM))
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::text()))
            .font_family("Geist")
            .child(panel.relative());
        if self.closing {
            root.with_animation("keys-going", Animation::new(crate::motion::ms(OUT)).with_easing(crate::motion::ease_out()), |el, t| el.opacity(1. - t)).into_any_element()
        } else if reduced {
            root.into_any_element()
        } else {
            root.with_animation("keys-coming", Animation::new(crate::motion::ms(IN)).with_easing(crate::motion::ease_out()), |el, t| el.opacity(t).pt(px(8. * (1. - t)))).into_any_element()
        }
    }
}
