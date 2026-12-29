//! A plugin's view, drawn: each component is Settings' own (ui.rs, look.rs), so a plugin looks
//! like namiOS wherever it's shown. Loading and one that has stopped are here too, not the plugin's.
//! The plugin runs while this is shown, and STAYS after, so closing and opening again is at once.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, Context, DispatchPhase, Div, ElementId, Entity, Global, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window, canvas, div, relative, rgb};
use serde_json::{Value, json};

use crate::input::TextInput;
use crate::look::{Stop, px, text};
use crate::plugin_files::{self, Plugin};
use crate::plugin_run::{self, Heard, Place, Running, Trial};
use crate::plugin_tree::{Node, Row};
use crate::ui::{self, color};

#[path = "plugin_widget.rs"]
pub mod widget;

const STAYS: Duration = Duration::from_secs(3);
const PAUSE: Duration = Duration::from_millis(500);
/// A widget's plugin runs this long after a press on it, for the next.
const USED: Duration = Duration::from_secs(10);

/// Where what isn't in the view goes: a notification, and a new line for the bar. The desktop's
/// own; Settings asks the desktop.
pub struct Outside {
    pub notify: fn(&Plugin, String, String, &mut App),
    pub bar: fn(&Plugin, crate::plugin_tree::BarLine, &mut App),
    /// Its panel or page is open (true), and its bar line comes from there; or has closed.
    pub open: fn(&str, bool, &mut App),
}
impl Global for Outside {}

enum State {
    /// It asks for access the person hasn't allowed.
    Asks,
    Loading,
    Shown,
    Wrong(String),
}

struct Field {
    input: Entity<TextInput>,
    /// What the plugin last had in it, and what was last sent.
    given: String,
    sent: String,
    changed: u64,
}

pub struct PluginView {
    /// When it was last asked for a view (`NAMI_PAGE_TIMES`).
    asked: Option<Instant>,
    pub plugin: Plugin,
    place: Place,
    trial: Option<Trial>,
    running: Option<Running>,
    state: State,
    pub nodes: Vec<Node>,
    fields: HashMap<String, Field>,
    /// Set here and not yet in a view from the plugin, with the number of its event.
    set: HashMap<String, (Value, u64)>,
    sliding: Option<String>,
    notified: std::collections::VecDeque<std::time::Instant>,
    /// For `preview` and `check`.
    pub did: Vec<String>,
    pub bar: Option<crate::plugin_tree::BarLine>,
    /// The last event the shown view knows of.
    pub done: u64,
    /// Which run is heard: one from before says nothing.
    run: u64,
    /// A widget's: grey as windows cover it, and its controls do nothing while widgets are arranged.
    pub quiet: bool,
    pub still: bool,
    /// Pressed before the plugin had started for it.
    waiting: Vec<(String, Value)>,
    /// What's shared with it, and into which lines, until it has started with it.
    given: Vec<(String, String)>,
    used: u64,
}

impl PluginView {
    pub fn new(plugin: Plugin, place: Place, trial: Option<Trial>, given: Vec<(String, String)>, cx: &mut Context<Self>) -> Self {
        let mut v = PluginView { given, asked: None, plugin, place, trial, running: None, state: State::Loading, nodes: Vec::new(), fields: HashMap::new(), set: HashMap::new(), sliding: None, notified: Default::default(), did: Vec::new(), bar: None, done: 0, run: 0, quiet: false, still: false, waiting: Vec::new(), used: 0 };
        v.start(cx);
        v
    }

    /// On the desktop: nothing runs until it's pressed, what it shows comes from `fed`.
    pub fn on_desktop(plugin: Plugin) -> Self {
        PluginView { given: Vec::new(), asked: None, plugin, place: Place::Widget, trial: None, running: None, state: State::Loading, nodes: Vec::new(), fields: HashMap::new(), set: HashMap::new(), sliding: None, notified: Default::default(), did: Vec::new(), bar: None, done: 0, run: 0, quiet: false, still: false, waiting: Vec::new(), used: 0 }
    }

    /// What a run said while nobody used the widget.
    pub fn fed(&mut self, said: Result<Vec<Node>, String>, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        match said {
            Ok(nodes) => (self.nodes, self.state) = (nodes, State::Shown),
            Err(why) => self.state = State::Wrong(why),
        }
        self.set.clear();
        cx.notify();
    }

    pub fn asks(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Asks) {
            self.state = State::Asks;
            cx.notify();
        }
    }

    /// A press on a widget whose plugin isn't running: it's started, and told once it has shown itself.
    fn wake(&mut self, id: &str, value: Value, cx: &mut Context<Self>) -> u64 {
        if self.running.as_ref().is_none_or(Running::ended) {
            tell_open(&self.plugin.id, true, cx);
            let had = std::mem::take(&mut self.nodes);
            self.waiting.clear();
            self.start(cx);
            self.nodes = had;
            if self.running.is_none() {
                tell_open(&self.plugin.id, false, cx);
                return 0;
            }
            self.state = State::Shown;
        }
        self.waiting.push((id.to_string(), value));
        self.waiting.len() as u64
    }

    /// Stopped once it isn't used any more; the desktop runs it as before.
    fn rest(&mut self, cx: &mut Context<Self>) {
        self.used += 1;
        let used = self.used;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(USED).await;
            let _ = this.update(cx, |v, cx| {
                if v.used == used && v.running.is_some() {
                    v.running = None;
                    tell_open(&v.plugin.id, false, cx);
                }
            });
        })
        .detach();
    }

    /// A view with nothing behind it: a sample tree, drawn.
    #[cfg(feature = "plugin-preview")]
    pub fn sample(plugin: Plugin, nodes: Vec<Node>, cx: &mut Context<Self>) -> Self {
        let mut v = PluginView { given: Vec::new(), asked: None, plugin, place: Place::Panel, trial: None, running: None, state: State::Shown, nodes: Vec::new(), fields: HashMap::new(), set: HashMap::new(), sliding: None, notified: Default::default(), did: Vec::new(), bar: None, done: 0, run: 0, quiet: false, still: false, waiting: Vec::new(), used: 0 };
        v.follow_fields(&nodes, cx);
        v.nodes = nodes;
        v
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let access = self.plugin.program.clone().unwrap_or_default().access;
        if self.trial.is_none() && !plugin_files::is_allowed(&self.plugin.id, &access) {
            self.state = State::Asks;
            return;
        }
        self.run += 1;
        let run = self.run;
        self.state = State::Loading;
        self.asked = Some(Instant::now());
        self.set.clear();
        let (say, mut heard) = futures::channel::mpsc::unbounded();
        let tell = Arc::new(move |h: Heard| {
            let _ = say.unbounded_send(h);
        });
        match plugin_run::start(&self.plugin, self.place, self.trial.clone(), &self.given, tell) {
            Ok(r) => {
                self.running = Some(r);
                // (Started again later, it has what the person has made of it since.)
                self.given.clear();
            }
            Err(why) => {
                self.state = State::Wrong(why);
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            while let Some(h) = heard.next().await {
                if this.update(cx, |v, cx| v.hear(h, run, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn hear(&mut self, h: Heard, run: u64, cx: &mut Context<Self>) {
        if run != self.run {
            return;
        }
        match h {
            Heard::View(nodes, plugin_run::Is { done, .. }) => {
                if let Some(at) = self.asked.take_if(|_| crate::page_times::on() && done >= self.running.as_ref().map_or(0, Running::sent)) {
                    eprintln!("plugin {}: its view after {:.0} ms", self.plugin.id, at.elapsed().as_secs_f64() * 1000.);
                }
                self.state = State::Shown;
                self.done = done;
                self.set.retain(|_, (_, n)| *n > done);
                self.follow_fields(&nodes, cx);
                self.nodes = nodes;
                for (id, value) in std::mem::take(&mut self.waiting) {
                    if let Some(r) = self.running.as_mut() {
                        r.event(&id, &value);
                    }
                }
            }
            Heard::Wrong(why) => {
                if self.on_the_desktop() && self.running.is_some() {
                    tell_open(&self.plugin.id, false, cx);
                }
                self.running = None;
                self.state = State::Wrong(why);
            }
            Heard::Notify(title, said) => {
                // A few a minute, so one in a loop can't bury the others.
                self.notified.retain(|at| at.elapsed() < Duration::from_secs(60));
                if self.trial.is_some() {
                    self.did.push(format!("notify: {title}: {said}"));
                } else if self.notified.len() < 3 {
                    self.notified.push_back(Instant::now());
                    if let Some(f) = cx.try_global::<Outside>().map(|o| o.notify) {
                        f(&self.plugin, title, said, cx);
                    }
                }
            }
            Heard::Did(what) => self.did.push(what),
            Heard::Bar(line) => {
                if self.trial.is_none() && let Some(f) = cx.try_global::<Outside>().map(|o| o.bar) {
                    f(&self.plugin, line.clone(), cx);
                }
                self.bar = Some(line);
            }
        }
        cx.notify();
    }

    /// What's wrong, for `check` and `preview`.
    pub fn trouble(&self) -> Option<(&'static str, &str)> {
        match &self.state {
            State::Wrong(why) => Some(("error", why)),
            _ => None,
        }
    }

    pub fn loading(&self) -> bool {
        matches!(self.state, State::Loading)
    }

    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(Running::pid)
    }

    pub fn send(&mut self, id: &str, value: Value, cx: &mut Context<Self>) -> u64 {
        let desk = self.on_the_desktop();
        let n = match self.running.as_mut().filter(|r| !r.ended() && self.waiting.is_empty()) {
            Some(r) => r.event(id, &value),
            None if desk => self.wake(id, value.clone(), cx),
            None => return 0,
        };
        if desk {
            self.rest(cx);
        }
        self.asked = Some(Instant::now());
        if !value.is_null() {
            self.set.insert(id.to_string(), (value, n));
        }
        cx.notify();
        n
    }

    fn on_the_desktop(&self) -> bool {
        self.place == Place::Widget && self.trial.is_none()
    }

    fn now<'a>(&'a self, id: &str, given: &'a Value) -> &'a Value {
        self.set.get(id).map_or(given, |(v, _)| v)
    }

    /// A text field for each TextField shown. The plugin's text goes in unless the person has typed since.
    fn follow_fields(&mut self, nodes: &[Node], cx: &mut Context<Self>) {
        fn all<'a>(nodes: &'a [Node], out: &mut Vec<(&'a String, &'a String, &'a String)>) {
            for n in nodes {
                match n {
                    Node::Section { items, .. } => all(items, out),
                    Node::TextField { id, value, placeholder, .. } => out.push((id, value, placeholder)),
                    _ => {}
                }
            }
        }
        let mut wanted = Vec::new();
        all(nodes, &mut wanted);
        self.fields.retain(|id, _| wanted.iter().any(|w| w.0 == id));
        for (id, value, placeholder) in wanted {
            match self.fields.get_mut(id) {
                Some(f) => {
                    let typed = f.input.read(cx).content.to_string();
                    if f.given != *value && typed == f.sent {
                        f.sent = value.clone();
                        f.input.update(cx, |i, cx| i.set(cx, value));
                    }
                    f.given = value.clone();
                }
                None => {
                    let input = cx.new(|cx| TextInput::new(cx, placeholder, value, false));
                    let of = id.clone();
                    cx.observe(&input, move |this, _, cx| this.typed(&of, cx)).detach();
                    self.fields.insert(id.clone(), Field { input, given: value.clone(), sent: value.clone(), changed: 0 });
                }
            }
        }
    }

    /// Sent once the typing pauses.
    fn typed(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(f) = self.fields.get_mut(id) else { return };
        if f.input.read(cx).content == f.sent {
            return;
        }
        f.changed += 1;
        let (at, id) = (f.changed, id.to_string());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |v, cx| {
                if v.fields.get(&id).is_some_and(|f| f.changed == at) {
                    v.send_field(&id, cx);
                }
            });
        })
        .detach();
    }

    fn send_field(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(f) = self.fields.get_mut(id) else { return };
        let now = f.input.read(cx).content.to_string();
        if now != f.sent {
            f.sent = now.clone();
            self.send(id, now.into(), cx);
        }
    }

    fn again(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self.start(cx);
        cx.notify();
    }

    fn button(&self, id: &str, label: &str, main: bool, cx: &mut Context<Self>) -> AnyElement {
        let of = id.to_string();
        let key = ElementId::Name(format!("plugin-button-{id}").into());
        let b = if main { ui::main_button(key, label.to_string(), true) } else { ui::pill(key, label.to_string(), false) };
        b.role(gpui::Role::Button)
            .aria_label(label.to_string())
            .stop(cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(&of, Value::Null, cx);
            }))
            .into_any_element()
    }

    fn row(&self, r: &Row, last: bool, cx: &mut Context<Self>) -> AnyElement {
        let value = div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(r.value.clone());
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_size(px(text::BODY)).child(crate::tip::cut(r.title.clone())))
            .when(!r.detail.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(r.detail.clone())));
        let icon = (!r.icon.is_empty()).then(|| crate::icons::glyph(&r.icon, 16., color::muted()));
        match &r.id {
            None => crate::look::group_row(last).children(icon).child(words).child(div().flex_none().max_w(relative(0.6)).child(value)).into_any_element(),
            Some(id) => {
                let of = id.clone();
                ui::link_row(ElementId::Name(format!("plugin-row-{id}").into()), last)
                    .role(gpui::Role::Button)
                    .aria_label(r.title.clone())
                    .stop(cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(&of, Value::Null, cx);
                    }))
                    .children(icon)
                    .child(words)
                    .child(ui::chevron(r.value.clone()))
                    .into_any_element()
            }
        }
    }

    fn choice(&self, id: &str, title: &str, options: &[(String, String)], picked: &str, cx: &mut Context<Self>) -> AnyElement {
        let picked = self.now(id, &json!(picked)).as_str().unwrap_or("").to_string();
        // As Settings' own: a few short ones beside each other, else a pop-up.
        let few = options.len() <= 4 && options.iter().map(|(_, l)| l.chars().count()).sum::<usize>() <= 30;
        if few {
            return crate::look::segments()
                .children(options.iter().map(|(value, label)| {
                    let (of, v, on) = (id.to_string(), value.clone(), *value == picked);
                    crate::look::segment(ElementId::Name(format!("plugin-choice-{id}-{value}").into()), label.clone(), on)
                        .role(gpui::Role::RadioButton)
                        .aria_label(format!("{title}: {label}"))
                        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                        .stop(cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(&of, v.as_str().into(), cx);
                        }))
                }))
                .into_any_element();
        }
        use crate::menu::{Entry, Place};
        let shown = options.iter().find(|(v, _)| *v == picked).map_or_else(|| "Choose…".to_string(), |(_, l)| l.clone());
        let entries: Vec<Entry> = options.iter().enumerate().map(|(i, (v, l))| Entry::new(i as i32, l.clone()).ticked(*v == picked)).collect();
        let values: Vec<String> = options.iter().map(|(v, _)| v.clone()).collect();
        let (of, key) = (id.to_string(), format!("plugin-choice-{id}"));
        let at = key.clone();
        let open = std::rc::Rc::new(move |pressed: gpui::Point<Pixels>, keys: bool, window: &mut Window, cx: &mut Context<Self>| {
            let (me, values, of) = (cx.entity().downgrade(), values.clone(), of.clone());
            let chosen = std::rc::Rc::new(move |i: i32, cx: &mut App| {
                let Some(value) = values.get(i as usize) else { return };
                let _ = me.update(cx, |this, cx| this.send(&of, value.as_str().into(), cx));
            });
            let anchor = ui::popup_at(&at, pressed);
            let show = if keys { crate::menu::open_by_keys } else { crate::menu::open };
            show(window.window_handle(), anchor, Place::Below, entries.clone(), chosen, cx);
        });
        let by_keys = open.clone();
        ui::popup(key, shown.clone())
            .role(gpui::Role::ComboBox)
            .aria_label(title.to_string())
            .aria_value(shown)
            .stop(cx)
            .on_mouse_down(MouseButton::Left, cx.listener(move |_, e: &MouseDownEvent, window, cx| open(e.position, false, window, cx)))
            .on_click(cx.listener(move |_, e: &gpui::ClickEvent, window, cx| {
                if e.is_keyboard() {
                    by_keys(e.position(), true, window, cx);
                }
            }))
            .into_any_element()
    }

    /// Shown as it's dragged, sent as it's let go.
    #[allow(clippy::too_many_arguments)]
    fn slider(&self, id: &str, title: &str, value: f64, (min, max, step): (f64, f64, f64), unit: &str, cx: &mut Context<Self>) -> AnyElement {
        let value = self.now(id, &json!(value)).as_f64().unwrap_or(value);
        let me = cx.entity();
        let to = move |bounds: Bounds<Pixels>, x: Pixels| {
            let along = ui::percent_in(bounds, x) as f64 / 100.;
            (min + ((max - min) * along / step).round() * step).clamp(min, max)
        };
        let of = id.to_string();
        let keyed = id.to_string();
        let bar = ui::level(ElementId::Name(format!("plugin-slider-{id}").into()), ((value - min) / (max - min) * 100.) as f32)
            .role(gpui::Role::Slider)
            .aria_label(title.to_string())
            .stop(cx)
            .on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, _, cx| {
                let by = match e.keystroke.key.as_str() {
                    "left" | "down" => -step,
                    "right" | "up" => step,
                    _ => return,
                };
                this.send(&keyed, json!((value + by).clamp(min, max)), cx);
                cx.stop_propagation();
            }))
            .child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let (down, id) = (me.clone(), of.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && bounds.contains(&e.position) {
                        window.prevent_default();
                        down.update(cx, |v, cx| {
                            v.sliding = Some(id.clone());
                            v.set.insert(id.clone(), (json!(to(bounds, e.position.x)), u64::MAX));
                            cx.notify();
                        });
                    }
                });
                let (moved, id) = (me.clone(), of.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && e.dragging() && moved.read(cx).sliding.as_ref() == Some(&id) {
                        moved.update(cx, |v, cx| {
                            v.set.insert(id.clone(), (json!(to(bounds, e.position.x)), u64::MAX));
                            cx.notify();
                        });
                    }
                });
                let (up, id) = (me.clone(), of.clone());
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && up.read(cx).sliding.as_ref() == Some(&id) {
                        up.update(cx, |v, cx| {
                            v.sliding = None;
                            if let Some((value, _)) = v.set.get(&id).cloned() {
                                v.send(&id, value, cx);
                            }
                        });
                    }
                });
            }).absolute().size_full());
        let said = format!("{}{}", number(value), if unit.is_empty() || unit == "%" { unit.to_string() } else { format!(" {unit}") });
        // As wide as its longest, so the bar stays where it is, under another slider's too.
        let widest = format!("{} {unit}", number(max)).chars().count() as f32 * 7.;
        div().flex().items_center().gap(px(10.)).child(bar).child(div().min_w(px(widest.max(34.))).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(said)).into_any_element()
    }

    /// Settings' row. In a panel, half as wide, a control goes under its title only when there's no
    /// room for it beside the title's own width.
    fn setting(&self, title: &str, detail: &str, control: AnyElement, last: bool) -> Div {
        if self.place == Place::Settings {
            return ui::setting_row(title, detail, control, last);
        }
        // (The title's width, roughly: gpui wraps a row by the least its parts need.)
        let least = (title.chars().count() as f32 * 7.2 + 4.).min(200.);
        let words = div().flex().flex_col().flex_1().min_w(px(least))
            .when(!title.is_empty(), |d| d.child(div().text_size(px(text::BODY)).child(title.to_string())))
            .when(!detail.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(detail.to_string())));
        crate::look::group_row(last).flex_wrap().gap_x(px(12.)).gap_y(px(8.)).py(px(8.)).child(words).child(div().flex_none().max_w_full().ml_auto().child(control))
    }

    fn item(&self, n: &Node, last: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let one = |e: Div| vec![e.into_any_element()];
        match n {
            Node::Section { .. } => Vec::new(),
            Node::Row(r) => vec![self.row(r, last, cx)],
            Node::List { items, empty } if items.is_empty() => one(quiet(empty, last)),
            Node::List { items, .. } => {
                let n = items.len();
                items.iter().enumerate().map(|(i, r)| self.row(r, last && i + 1 == n, cx)).collect()
            }
            Node::Switch { id, title, detail, on } => {
                let (on, of) = (self.now(id, &json!(on)).as_bool().unwrap_or(*on), id.clone());
                let s = ui::said_switch(ui::switch(ElementId::Name(format!("plugin-switch-{id}").into()), on), title, on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.send(&of, json!(!on), cx);
                }));
                one(self.setting(title, detail, s.into_any_element(), last))
            }
            Node::Choice { id, title, detail, options, picked } => {
                let c = self.choice(id, title, options, picked, cx);
                one(self.setting(title, detail, c, last))
            }
            Node::Button { id, label, title, detail, main } => {
                let b = self.button(id, label, *main, cx);
                one(self.setting(title, detail, b, last))
            }
            Node::Text { text: said, headline: true } => one(crate::look::group_row(last).justify_center().py(px(14.)).child(div().text_size(px(text::DISPLAY)).font_weight(gpui::FontWeight::SEMIBOLD).child(said.clone()))),
            Node::Text { text, .. } => one(quiet(text, last)),
            Node::TextField { id, title, detail, .. } => {
                let of = id.clone();
                let field = self.fields.get(id).map(|f| div().w(px(180.)).child(f.input.clone()));
                let field = div().on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, _, cx| {
                    if e.keystroke.key == "enter" {
                        this.send_field(&of, cx);
                    }
                })).children(field);
                one(self.setting(title, detail, field.into_any_element(), last))
            }
            Node::Slider { id, title, detail, value, min, max, step, unit } => {
                let s = self.slider(id, title, *value, (*min, *max, *step), unit, cx);
                one(self.setting(title, detail, s, last))
            }
            Node::Progress { title, detail, value, max } => {
                let part = (value / max) as f32;
                one(crate::look::group_row(last).flex_col().items_stretch().justify_center().gap(px(8.)).py(px(10.))
                    .child(div().flex().justify_between().gap(px(12.)).child(div().min_w_0().text_size(px(text::BODY)).child(crate::tip::cut(title.clone()))).child(div().flex_none().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(detail.clone())))
                    .child(crate::motion::bar(&format!("plugin-progress-{title}"), Some(part), 6., color::accent_fill())))
            }
            Node::Chart { title, values, labels, line, unit } => one(crate::look::group_row(last).flex_col().items_stretch().justify_center().gap(px(10.)).py(px(12.)).child(div().flex().items_center().justify_between().gap(px(12.)).text_size(px(text::BODY)).child(title.clone()).when(long(unit), |d| d.child(div().flex_none().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(unit.clone())))).child(chart(values, labels, *line, if long(unit) { "" } else { unit }))),
        }
    }

    fn body(&self, cx: &mut Context<Self>) -> Div {
        let mut out = div().flex().flex_col().gap(px(18.));
        // What's beside the sections is grouped as it comes; buttons beside each other are the foot of what's above.
        let mut loose: Vec<&Node> = Vec::new();
        for n in &self.nodes {
            if let Node::Section { title, items, note } = n {
                out = self.loose(out, std::mem::take(&mut loose), cx);
                let rows = self.rows(items.iter().collect(), cx);
                let mut s = div().flex().flex_col().gap(px(6.)).when(!title.is_empty(), |d| d.child(crate::look::group_heading(title)));
                // Buttons alone need no card around them.
                if items.iter().all(bare) {
                    s = s.child(self.buttons(&items.iter().collect::<Vec<_>>(), cx));
                } else if !rows.is_empty() {
                    s = s.child(crate::look::group().children(rows));
                }
                out = out.child(s.when(!note.is_empty(), |d| d.child(crate::look::footnote(note.clone()))));
            } else {
                loose.push(n);
            }
        }
        self.loose(out, loose, cx)
    }

    /// Untitled buttons one after another share a line, at its right.
    fn rows(&self, items: Vec<&Node>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut i = 0;
        while i < items.len() {
            let mut end = i + 1;
            if bare(items[i]) {
                while end < items.len() && bare(items[end]) {
                    end += 1;
                }
                rows.push(crate::look::group_row(end == items.len()).justify_end().child(self.buttons(&items[i..end], cx)).into_any_element());
            } else {
                rows.extend(self.item(items[i], end == items.len(), cx));
            }
            i = end;
        }
        rows
    }

    fn buttons(&self, items: &[&Node], cx: &mut Context<Self>) -> Div {
        let mut line = div().flex().flex_wrap().justify_end().gap(px(8.));
        for n in items {
            if let Node::Button { id, label, main, .. } = n {
                line = line.child(self.button(id, label, *main, cx));
            }
        }
        line
    }

    fn loose(&self, out: Div, mut items: Vec<&Node>, cx: &mut Context<Self>) -> Div {
        let foot = items.iter().rposition(|n| !bare(n)).map_or(0, |i| i + 1);
        let foot = items.split_off(foot);
        let mut out = out;
        // Text alone is a line of its own, not a card.
        while matches!(items.first(), Some(Node::Text { headline: false, .. })) {
            if let Node::Text { text, .. } = items.remove(0) {
                out = out.child(ui::intro(text.clone()));
            }
        }
        if !items.is_empty() {
            out = out.child(crate::look::group().children(self.rows(items, cx)));
        }
        if !foot.is_empty() {
            out = out.child(self.buttons(&foot, cx));
        }
        out
    }
}

/// A button with nothing beside it.
fn bare(n: &Node) -> bool {
    matches!(n, Node::Button { title, detail, .. } if title.is_empty() && detail.is_empty())
}

fn quiet(said: &str, last: bool) -> Div {
    crate::look::group_row(last).child(div().flex_1().min_w_0().text_size(px(text::BODY)).text_color(rgb(color::muted())).child(said.to_string()))
}

/// 1240 as 1240, 0.5 as 0.5, 3.14159 as 3.14.
pub fn number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The top of a scale: 1, 2 or 5 and noughts, at least `most`.
fn top_of(most: f64) -> f64 {
    if most <= 0. {
        return 1.;
    }
    let ten = 10f64.powf(most.log10().floor());
    [1., 2., 2.5, 5., 10.].into_iter().map(|n| n * ten).find(|t| *t >= most * 0.999).unwrap_or(10. * ten)
}

const TALL: f32 = 110.;

/// A unit that doesn't fit beside the scale's numbers stands once, at the title's right.
fn long(unit: &str) -> bool {
    unit.chars().count() > 3
}

/// One series, in the accent. Bars with names lie down, each with its name and value; without, or
/// with short labels, they stand on a scale, as Settings' battery chart.
fn chart(values: &[f64], labels: &[String], line: bool, unit: &str) -> Div {
    let quiet = |s: String| div().text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(s);
    let said = |v: f64| format!("{}{}", number(v), if unit.is_empty() || unit == "%" || unit == "°" { unit.to_string() } else { format!(" {unit}") });
    if values.is_empty() {
        return div().h(px(60.)).flex().items_center().justify_center().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("No data yet.");
    }
    let (least, most) = values.iter().fold((0f64, 0f64), |(a, b), v| (a.min(*v), b.max(*v)));
    if !line && !labels.is_empty() && (labels.len() <= 12 && labels.iter().any(|l| l.chars().count() > 5)) {
        let of = most.max(-least).max(f64::MIN_POSITIVE);
        return div().flex().flex_col().gap(px(8.)).children(values.iter().zip(labels).map(|(v, l)| {
            div().flex().flex_col().gap(px(3.))
                .child(div().flex().justify_between().gap(px(12.)).text_size(px(text::META)).child(div().min_w_0().child(crate::tip::cut(l.clone()))).child(div().flex_none().text_color(rgb(color::muted())).child(said(*v))))
                .child(div().h(px(6.)).w_full().child(div().h_full().w(relative((v.abs() / of) as f32)).min_w(gpui::px(2.)).rounded_r(px(3.)).bg(rgb(color::accent_fill()))))
        }));
    }
    // A line's scale starts near its least when that's far from nothing; bars start at nothing.
    let (mut low, mut high) = (if least < 0. { -top_of(-least) } else { 0. }, top_of(most));
    if line {
        let (a, b) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        if a > 0. && (b - a) < 0.5 * b {
            let step = top_of((b - a).max(b * 0.01) / 2.);
            (low, high) = ((a / step).floor() * step, (b / step).ceil() * step);
            if high <= low {
                high = low + step;
            }
        }
    }
    let part = move |v: f64| ((v - low) / (high - low)) as f32;
    let grid = |at: f32, label: String| div().absolute().left_0().right_0().top(px(TALL * (1. - at) - 0.5)).h(gpui::px(1.)).bg(color::hairline()).child(div().absolute().right(px(-52.)).top(px(-7.)).w(px(46.)).child(quiet(label)));
    let marks = if line {
        let values: Vec<f32> = values.iter().map(|v| part(*v)).collect();
        let ink = rgb(color::accent());
        div().absolute().size_full().child(canvas(|_, _, _| {}, move |b, _, window, _| {
            let at = |i: usize, v: f32| gpui::point(b.left() + b.size.width * (i as f32 / (values.len().max(2) - 1) as f32), b.top() + b.size.height * (1. - v));
            let mut path = gpui::PathBuilder::stroke(px(2.));
            for (i, v) in values.iter().enumerate() {
                if i == 0 { path.move_to(at(i, *v)) } else { path.line_to(at(i, *v)) }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, ink);
            }
        }).size_full())
    } else {
        let zero = part(0.);
        div().absolute().size_full().flex().gap(px(if values.len() > 40 { 0.5 } else { 2. })).children(values.iter().map(|v| {
            let (h, up) = ((part(*v) - zero).abs() * TALL, *v >= 0.);
            div().relative().flex_1().h_full().child(div().absolute().left_0().right_0().h(px(h.max(1.)))
                .map(|d| if up { d.bottom(px(zero * TALL)).rounded_t(px(3.)) } else { d.top(px((1. - zero) * TALL)).rounded_b(px(3.)) })
                .bg(rgb(color::accent_fill())))
        }))
    };
    // As many labels as fit: the first, the last, and some between.
    let every = labels.len().div_ceil(6).max(1);
    let under = (!labels.is_empty()).then(|| {
        let row = div().flex().mr(px(52.));
        if line {
            row.justify_between().children(labels.iter().step_by(every).map(|l| quiet(l.clone())))
        } else {
            row.gap(px(2.)).children(labels.iter().enumerate().map(|(i, l)| div().flex_1().min_w_0().flex().when(labels.len() <= 12, |d| d.justify_center()).when(i % every == 0, |d| d.child(quiet(l.clone()).flex_none()))))
        }
    });
    div().flex().flex_col().gap(px(6.)).pt(px(6.))
        .child(div().relative().h(px(TALL)).mr(px(52.)).child(grid(1., said(high))).child(grid(0.5, said((low + high) / 2.))).child(grid(0., said(low))).child(marks))
        .children(under)
}

impl Render for PluginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.place == Place::Widget {
            let size = self.plugin.program.as_ref().and_then(|p| p.widget).unwrap_or(crate::widget_layout::Size::Medium);
            return self.widget(size, cx);
        }
        let again = |label: &'static str, cx: &mut Context<Self>| ui::pill("plugin-again".into(), label, false).role(gpui::Role::Button).aria_label(label).stop(cx).on_click(cx.listener(|this, _, _, cx| this.again(cx)));
        let words = |title: String, said: Vec<String>| div().flex().flex_col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(text::BODY)).child(title)).children(said.into_iter().map(|s| div().text_size(px(text::META)).text_color(rgb(color::muted())).child(s)));
        let card = |w: Div, b: AnyElement| crate::look::group().child(crate::look::group_row(true).items_start().py(px(10.)).child(w).child(div().flex_none().child(b)));
        match &self.state {
            State::Asks => {
                let access = self.plugin.program.clone().unwrap_or_default().access;
                let allow = ui::pill("plugin-allow".into(), "Allow", false).role(gpui::Role::Button).aria_label("Allow").stop(cx).on_click(cx.listener(|this, _, _, cx| {
                    let access = this.plugin.program.clone().unwrap_or_default().access;
                    if let Err(e) = plugin_files::allow(&this.plugin.id, &access) {
                        this.state = State::Wrong(format!("The access couldn't be saved: {e}"));
                    } else {
                        this.again(cx);
                    }
                    cx.notify();
                }));
                card(words(format!("{} asks for access", self.plugin.name), access.said()), allow.into_any_element())
            }
            State::Loading if self.nodes.is_empty() => div().px(px(crate::look::shape::MODULE_INSET)).child(crate::motion::looking("plugin-loading", "Loading…")),
            State::Wrong(why) => card(words(format!("{} stopped", self.plugin.name), vec![why.clone()]), again("Start Again", cx).into_any_element()),
            State::Loading | State::Shown => self.body(cx),
        }
    }
}

/// Views just closed: opened again in STAYS, they're as they were; after, their plugin is stopped.
#[derive(Default)]
struct Resting(Vec<(String, Place, u64, Entity<PluginView>)>);
impl Global for Resting {}

fn tell_open(id: &str, open: bool, cx: &mut App) {
    if let Some(f) = cx.try_global::<Outside>().map(|o| o.open) {
        f(id, open, cx);
    }
}

/// The plugin's view, started.
pub fn open(plugin: Plugin, place: Place, cx: &mut App) -> Entity<PluginView> {
    tell_open(&plugin.id, true, cx);
    let resting = &mut cx.default_global::<Resting>().0;
    if let Some(i) = resting.iter().position(|r| r.0 == plugin.id && r.1 == place) {
        let had = resting.remove(i).3;
        if had.read(cx).plugin == plugin && had.read(cx).trouble().is_none() {
            return had;
        }
    }
    cx.new(|cx| PluginView::new(plugin, place, None, Vec::new(), cx))
}

/// The same with something shared with it: started anew.
pub fn open_with(plugin: Plugin, place: Place, given: Vec<(String, String)>, cx: &mut App) -> Entity<PluginView> {
    tell_open(&plugin.id, true, cx);
    cx.default_global::<Resting>().0.retain(|r| r.0 != plugin.id || r.1 != place);
    cx.new(|cx| PluginView::new(plugin, place, None, given, cx))
}

/// No longer shown: the last of it is dropped after STAYS, which stops the plugin.
pub fn close(view: Entity<PluginView>, cx: &mut App) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (id, place) = (view.read(cx).plugin.id.clone(), view.read(cx).place);
    cx.default_global::<Resting>().0.push((id, place, n, view));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(STAYS).await;
        let _ = cx.update(|cx| {
            let resting = &mut cx.default_global::<Resting>().0;
            if let Some(i) = resting.iter().position(|r| r.2 == n) {
                let id = resting.remove(i).0;
                tell_open(&id, false, cx);
            }
        });
    })
    .detach();
}
