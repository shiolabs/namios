//! Keyboard Shortcuts overlay (`nami-desktop keys`, Super+Shift+/): the keyboard in the active
//! layout, labelled with niri's live bindings plus common app shortcuts, or the same entries as a
//! list (`keys list`, Super+Ctrl+/). The view picked in it is the one Super+Shift+/ opens next.
//! While open, niri's shortcuts are inhibited and delivered here.

use crate::look::Type as _;
use gpui::prelude::*;
use gpui::{Animation, AnimationExt, App, Context, Entity, FocusHandle, FontWeight, Global, KeyDownEvent, ModifiersChangedEvent, MouseButton, ScrollHandle, Window, WindowHandle, div, rgb, rgba};

use crate::icons::glyph;
use crate::input::TextInput;
use crate::keys_board::{self as board, Cap, Entry, Face, Kind, Mods};
use crate::look::{Press, color, px, text};
use crate::surface;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Keyboard,
    List,
}

impl View {
    fn file() -> Option<std::path::PathBuf> {
        Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".local/state/nami/keys-view"))
    }

    fn said(text: &str) -> View {
        if text.trim() == "list" { View::List } else { View::Keyboard }
    }

    fn last() -> View {
        View::said(&View::file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
    }

    fn keep(self) {
        let Some(file) = View::file() else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, if self == View::List { "list\n" } else { "keyboard\n" });
    }
}

pub struct Keys {
    view: View,
    /// The list's: its picked row, and what was pressed to find it, as the field says it.
    row: usize,
    pressed: Option<String>,
    scroll: ScrollHandle,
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

const IN: u64 = crate::motion::QUICK;
const OUT: u64 = crate::motion::QUICK;

/// Must run before the desktop's first window.
pub fn start() {
    #[cfg(target_os = "linux")]
    gpui_linux::inhibit_shortcuts_in("nami-desktop:keys");
}

/// `view`: `None` is the last one picked.
pub fn toggle(view: Option<View>, cx: &mut App) {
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
        surface::opened_over_all(window, cx);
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
                    let mut entries = if binds.is_empty() { Vec::new() } else { board::entries(&binds, mac) };
                    let faces: Vec<Face> = keys.keys.iter().map(|(_, f)| f.clone()).collect();
                    board::on_faces(&mut entries, &faces);
                    keys.entries = Some(entries);
                    keys.searched(cx);
                    cx.notify();
                });
            })
            .detach();
            crate::component_desktop::panel("shortcuts", true);
            cx.on_release(|_, _| {
                crate::component_desktop::panel("shortcuts", false);
                crate::component_desktop::set("shortcuts.all", "[]".into());
                crate::component_desktop::set("shortcuts.typed", String::new());
            })
            .detach();
            // (A component draws the list: its keys are the list's.)
            let view = if crate::component_screen::panel_by("shortcuts", cx).is_some() { Some(View::List) } else { view };
            Keys { view: view.unwrap_or_else(View::last), row: 0, pressed: None, scroll: ScrollHandle::new(), focus: cx.focus_handle(), search, entries: None, mac: false, keys: drawn(), picked: Mods::NONE, hover: None, chosen: None, line_hover: None, asked: None, closing: false }
        })
    });
    let opened = surface::said("Keyboard Shortcuts", opened).ok();
    surface::caught(outside, opened.map(Into::into), cx);
    cx.set_global(Open(opened));
}

fn drawn() -> Vec<(Cap, Face)> {
    #[cfg(target_os = "linux")]
    let (layout, said): (String, Vec<board::Said>) = gpui_linux::keyboard_keys().map(|(name, keys)| (name, keys.into_iter().map(|k| board::Said { code: k.code, name: k.name, text: k.text, shifted: k.shifted }).collect())).unwrap_or_default();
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

/// Each key of a combination as niri's binds and the list say it: "Super+Shift+4", "Ctrl++".
fn keys_of(combo: &str) -> Vec<&str> {
    match combo.strip_suffix("++") {
        Some(before) => before.split('+').chain(["+"]).collect(),
        None if combo == "+" => vec!["+"],
        None => combo.split('+').collect(),
    }
}

/// `shortcuts.all`: the ids are their place in the list as it's shown now.
fn told_of(rows: &[board::Row], selected: usize) -> serde_json::Value {
    rows.iter().enumerate().map(|(i, r)| serde_json::json!({ "id": i.to_string(), "name": r.long, "group": r.kind.name(), "keys": r.combos.first().map(|c| keys_of(c)).unwrap_or_default(), "combo": r.combos.first(), "selected": i == selected })).collect()
}

/// A component's press on one of them. Those of apps are only pressed in the app.
pub fn told(id: &str, cx: &mut App) {
    let Some(open) = cx.default_global::<Open>().0 else { return };
    let _ = open.update(cx, |this, window, cx| {
        if let Some(run) = id.parse::<usize>().ok().and_then(|i| this.rows(cx).get(i).and_then(|r| r.run.clone())) {
            this.run(run, window, cx);
        }
    });
}

impl Keys {
    fn tell(&self, cx: &App) {
        crate::component_desktop::set("shortcuts.typed", self.query(cx));
        crate::component_desktop::set("shortcuts.all", told_of(&self.rows(cx), self.row).to_string());
    }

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
        self.row = 0;
        self.scroll.scroll_to_item(0);
        if self.pressed.as_ref() != Some(&query) {
            self.pressed = None;
        }
        cx.notify();
    }

    fn rows(&self, cx: &App) -> Vec<board::Row> {
        self.entries.as_ref().map(|e| board::rows(e, &self.query(cx), self.pressed.is_some())).unwrap_or_default()
    }

    fn pick(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.view = view;
        std::thread::spawn(move || view.keep());
        // What was pressed means nothing to the keyboard's search.
        if self.pressed.take().is_some() {
            self.search.update(cx, |field, cx| field.set(cx, ""));
        }
        self.row = 0;
        window.focus(&gpui::Focusable::focus_handle(self.search.read(cx), cx), cx);
        cx.notify();
    }

    /// The scroll's child that `row` is: each category has a heading before its rows.
    fn child_of(rows: &[board::Row], row: usize) -> usize {
        row + rows.iter().take(row + 1).enumerate().filter(|(i, r)| *i == 0 || rows[i - 1].kind != r.kind).count()
    }

    fn move_to(&mut self, row: usize, rows: &[board::Row], cx: &mut Context<Self>) {
        self.row = row;
        // The first one's heading comes into view with it.
        self.scroll.scroll_to_item(if row == 0 { 0 } else { Self::child_of(rows, row) });
        cx.notify();
    }

    fn key_in_list(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let key = k.key.as_str();
        // gpui leaves Shift out of a press that types a symbol.
        let held = Mods { shift: window.modifiers().shift || k.modifiers.shift, super_: k.modifiers.platform, ctrl: k.modifiers.control, alt: k.modifiers.alt };
        let alone = held.is_empty();
        match key {
            "escape" if alone => {
                if !event.is_held {
                    self.close(window, cx);
                }
            }
            "enter" if alone => {
                if let Some(run) = self.rows(cx).get(self.row).and_then(|r| r.run.clone()) {
                    self.run(run, window, cx);
                }
            }
            "down" | "up" if alone => {
                let rows = self.rows(cx);
                let to = if key == "down" { (self.row + 1).min(rows.len().saturating_sub(1)) } else { self.row.saturating_sub(1) };
                self.move_to(to, &rows, cx);
            }
            _ => {
                // The field's own (Ctrl+A, Ctrl+V) while there's text typed in it.
                let editing = self.pressed.is_none() && !self.query(cx).is_empty();
                let of_field = held.ctrl && !held.super_ && !held.alt && editing;
                let types = !held.super_ && !held.ctrl && !held.alt;
                let edits = matches!(key, "backspace" | "delete" | "left" | "right" | "home" | "end" | "tab" | "space");
                let function = key == "print" || key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok());
                if of_field || (types && (edits || !function)) {
                    return;
                }
                let Some(face) = self.key_pressed(key, held.shift).filter(|(_, f)| f.modifier.is_none()).cloned() else {
                    cx.stop_propagation();
                    return;
                };
                // (niri's name for it, or its character where that's what a bind has.)
                let by_label = self.entries.iter().flatten().any(|e| e.mods == held && !e.on(&face.1.bind) && e.on_face(&face.1));
                let name = if by_label || face.1.bind.starts_with("dead_") { &face.1.label } else { &face.1.bind };
                let said = if held.is_empty() { name.clone() } else { format!("{}+{name}", held.said()) };
                self.pressed = Some(said.clone());
                // Selected, so what's typed next takes its place.
                self.search.update(cx, |field, cx| {
                    field.set(cx, &said);
                    field.pick_all(cx);
                });
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    /// The key pressed, by its code: gpui names it as on a US keyboard where it types no ASCII.
    fn key_pressed(&self, key: &str, shift: bool) -> Option<&(Cap, Face)> {
        let on = |code: u32| self.keys.iter().find(|(c, _)| c.code == code);
        #[cfg(target_os = "linux")]
        if let Some(found) = gpui_linux::key_pressed().and_then(|k| on(k.code)) {
            return Some(found);
        }
        let faces: Vec<(u32, Face)> = self.keys.iter().map(|(c, f)| (c.code, f.clone())).collect();
        on(board::code_of_pressed(key, shift, &faces)?)
    }

    /// The view that the keys pressed open, on this layout.
    fn opened_by(&self, event: &KeyDownEvent, window: &Window) -> Option<View> {
        let k = &event.keystroke;
        // gpui leaves Shift out of a press that types a symbol.
        let held = Mods { shift: window.modifiers().shift || k.modifiers.shift, super_: k.modifiers.platform, ctrl: k.modifiers.control, alt: k.modifiers.alt };
        if held.is_empty() {
            return None;
        }
        // Without niri's word on them, as on a US keyboard.
        if self.entries.as_ref().is_none_or(Vec::is_empty) {
            return (held.super_ && !held.alt && matches!(k.key.as_str(), "/" | "?")).then_some(if held.ctrl { View::List } else { View::Keyboard });
        }
        let list = self.entry_at(self.key_pressed(&k.key, held.shift)?.0.code, held)?.opens()?;
        Some(if list { View::List } else { View::Keyboard })
    }

    fn entry_at(&self, code: u32, mods: Mods) -> Option<&Entry> {
        let face = &self.keys.iter().find(|(c, _)| c.code == code)?.1;
        self.entries.as_ref()?.iter().find(|e| e.mods == mods && e.on_face(face))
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
        list.sort_by_key(|e| (Kind::ALL.iter().position(|k| *k == e.kind), !self.keys.iter().any(|(_, f)| e.on_face(f))));
        list
    }

    /// Runs after closing, so it acts on the window that was in front.
    fn run(&mut self, action: serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        std::thread::spawn(move || {
            std::thread::sleep(crate::motion::ms(OUT + 80));
            crate::niri::act(action);
        });
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let key = k.key.as_str();
        let opens = self.opened_by(event, window);
        if self.view == View::List && opens.is_none() {
            self.key_in_list(event, window, cx);
            return;
        }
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
        // The keys that open it close it; the list's show it from the keyboard.
        if let Some(view) = opens {
            if view == View::List && self.view == View::Keyboard {
                self.view = View::List;
                cx.notify();
            } else {
                self.close(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if key == "enter" {
            let layer = self.layer(window);
            let query = self.query(cx);
            let chosen = self.chosen.and_then(|c| self.entry_at(c, layer)).cloned();
            let found = chosen.or_else(|| self.in_layer(layer, &query).into_iter().find(|e| e.run.is_some() && (query.is_empty() || board::matches(e, &query))).cloned());
            if let Some(action) = found.and_then(|e| e.run) {
                self.run(action, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        // Ctrl combos go to the search field while it has text.
        let shortcut = k.modifiers.platform || k.modifiers.alt || (k.modifiers.control && self.query(cx).is_empty());
        if shortcut {
            // gpui leaves Shift out of a press that types a symbol.
            let shift = k.modifiers.shift || window.modifiers().shift;
            if let Some(code) = self.key_pressed(key, shift).map(|(c, _)| c.code) {
                self.picked = Mods { super_: k.modifiers.platform, ctrl: k.modifiers.control, shift, alt: k.modifiers.alt };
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
        match self.entry_at(code, layer).and_then(|e| e.run.clone()) {
            Some(action) => self.run(action, window, cx),
            None => {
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
        let pointed = self.hover == Some(code) || self.chosen == Some(code) || self.line_hover.and_then(|i| self.in_layer(layer, query).get(i).map(|e| e.on_face(face))).unwrap_or(false);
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
            .rounded(crate::look::round(7.))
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
                    let cap = div().px(px(7.)).h(px(24.)).flex().items_center().rounded(crate::look::round(6.)).bg(surface::well(0x14)).border_1().border_color(rgba((color::text() << 8) | 0x1a)).text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(p).into_any_element();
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
                .rounded(crate::look::round(crate::look::shape::ROW))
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
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(action) = entry.run.clone() {
                        this.run(action, window, cx);
                    }
                }))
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

    fn views(&self, cx: &mut Context<Self>) -> gpui::Div {
        crate::look::segments().children([(View::Keyboard, "keys-as-board", "Keyboard"), (View::List, "keys-as-list", "List")].map(|(view, id, label)| {
            crate::look::segment(id, label, self.view == view)
                .relative()
                .role(gpui::Role::RadioButton)
                .aria_label(label)
                .aria_selected(self.view == view)
                .child(crate::look::placed(id))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| this.pick(view, window, cx)))
        }))
    }

    fn field(&self) -> gpui::Div {
        div().h(px(30.)).flex().items_center().gap(px(8.)).px(px(10.)).rounded(crate::look::round(crate::look::shape::ROW)).bg(color::steadied(color::round_off())).child(glyph("search", 14., color::muted())).child(div().flex_1().min_w_0().child(self.search.clone()))
    }

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        const WIDTH: f32 = 520.;
        const TALL: f32 = 440.;
        let rows = self.rows(cx);
        let room = f32::from(window.viewport_size().height) / crate::look::scale() - 160.;
        let mut lines: Vec<gpui::AnyElement> = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            if i == 0 || rows[i - 1].kind != row.kind {
                lines.push(surface::section(row.kind.name()).flex_none().pt(px(if i == 0 { 2. } else { 12. })).pb(px(4.)).into_any_element());
            }
            let (run, on) = (row.run.clone(), self.row == i);
            lines.push(
                // (Without list_row's hover: the row under the pointer is the picked one once it
                // moves, and only one looks picked while the arrows do.)
                div()
                    .id(("key-row", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .rounded(crate::look::round(crate::look::shape::ROW))
                    .cursor_pointer()
                    .press_row()
                    .min_h(px(28.))
                    .py(px(4.))
                    .when(run.is_none(), |d| d.cursor_default())
                    .when(on, |d| d.bg(color::row_picked()))
                    .role(gpui::Role::ListItem)
                    .aria_label(format!("{}, {}", row.long, row.combos.join(" or ")))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.row != i {
                            this.row = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(action) = run.clone() {
                            this.run(action, window, cx);
                        }
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(row.long.clone()))
                    // Two are enough to know it by; a search by the others finds it too.
                    .child(div().flex_none().text_color(rgb(color::muted())).child(row.combos.iter().take(2).cloned().collect::<Vec<_>>().join(" or ")))
                    .into_any_element(),
            );
        }
        let said = match &self.entries {
            None => Some(crate::motion::looking("keys-looking", "Loading…")),
            Some(e) if e.is_empty() => Some("Shortcuts can't be loaded right now.".into_any_element()),
            Some(_) if rows.is_empty() => Some(match &self.pressed {
                Some(combo) => format!("Nothing uses {combo}.").into_any_element(),
                None => "No shortcuts found. Try a different search.".into_any_element(),
            }),
            Some(_) => None,
        };
        surface::sheet_round("panel", crate::look::shape::FLOATING, cx)
            .id("keys-list")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .role(gpui::Role::Dialog)
            .aria_label("Keyboard Shortcuts")
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .child(div().flex().items_center().gap(px(10.)).child(self.field().flex_1().min_w_0()).child(self.views(cx)))
            .child(
                div()
                    .id("keys-rows")
                    // As tall whatever's found, so the panel doesn't move while typing.
                    .h(px(TALL.min(room)))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .children(lines)
                    .children(said.map(|s| div().px(px(10.)).py(px(8.)).text_color(rgb(color::muted())).child(s))),
            )
            .into_any_element()
    }

    fn board(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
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
            let key = div().w(px(14.)).h(px(10.)).rounded(crate::look::round(3.)).border_1().border_color(rgba((color::text() << 8) | 0x2e));
            if dashed { key.bg(surface::well(0x0a)).border_dashed() } else { key.bg(raised()) }
        };
        let legend = [(false, "Desktop"), (true, Kind::InApps.name())].map(|(dashed, name)| div().flex().items_center().gap(px(6.)).child(swatch(dashed)).child(name));
        let side = match &self.entries {
            None => crate::motion::looking("keys-looking", "Loading…"),
            Some(e) if e.is_empty() => div().text_color(rgb(color::muted())).child("Shortcuts can't be loaded right now.").into_any_element(),
            Some(_) => self.side(layer, &query, board_h, cx),
        };
        let nothing_found = !query.is_empty() && found.is_empty() && self.entries.is_some();
        surface::sheet_round("panel", crate::look::shape::FLOATING, cx)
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
                    .child(div().flex().flex_none().items_center().gap(px(10.)).child(self.views(cx)).child(self.field().w(px(SIDE)).flex_none())),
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
                                    .rounded(crate::look::round(6.))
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
            )
            .into_any_element()
    }
}

impl Render for Keys {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(drawn) = crate::component_screen::panel_by("shortcuts", cx) {
            if self.closing {
                window.remove_window();
                return div().into_any_element();
            }
            self.view = View::List;
            self.tell(cx);
            return div()
                .size_full()
                .relative()
                .bg(rgba(surface::DIM))
                .track_focus(&self.focus)
                .capture_key_down(cx.listener(Self::key))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
                .child(div().absolute().top_0().left_0().w(px(300.)).h(px(30.)).opacity(0.).child(self.search.clone()))
                .child(drawn.placed(true, cx))
                .into_any_element();
        }
        let panel = match self.view {
            View::Keyboard => self.board(window, cx),
            View::List => self.list(window, cx),
        };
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
            .font_family(crate::look::font())
            .child(div().relative().child(panel));
        if self.closing {
            root.with_animation("keys-going", Animation::new(crate::motion::ms(OUT)).with_easing(crate::motion::ease_out()), |el, t| el.opacity(1. - t)).into_any_element()
        } else if reduced {
            root.into_any_element()
        } else {
            root.with_animation("keys-coming", Animation::new(crate::motion::ms(IN)).with_easing(crate::motion::ease_out()), |el, t| el.opacity(t).pt(px(8. * (1. - t)))).into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_kept() {
        assert_eq!(View::said("list\n"), View::List);
        assert_eq!(View::said("keyboard\n"), View::Keyboard);
        assert_eq!(View::said(""), View::Keyboard);
    }

    #[test]
    fn a_shortcut_as_a_component_has_it() {
        assert_eq!((keys_of("Super+Shift+4"), keys_of("Ctrl++"), keys_of("F11")), (vec!["Super", "Shift", "4"], vec!["Ctrl", "+"], vec!["F11"]));
        let rows = [board::Row { kind: Kind::Windows, long: "Close the window".into(), combos: vec!["Super+Q".into(), "Alt+F4".into()], run: None }];
        assert_eq!(told_of(&rows, 0)[0], serde_json::json!({ "id": "0", "name": "Close the window", "group": "Windows", "keys": ["Super", "Q"], "combo": "Super+Q", "selected": true }));
    }

    #[test]
    fn a_rows_place_among_the_headings() {
        let row = |kind| board::Row { kind, long: String::new(), combos: Vec::new(), run: None };
        let rows = [row(Kind::Windows), row(Kind::Windows), row(Kind::Apps)];
        assert_eq!([0, 1, 2].map(|i| Keys::child_of(&rows, i)), [1, 2, 4]);
    }
}
