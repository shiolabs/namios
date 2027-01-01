//! A component's view, drawn: each element is Settings' own (ui.rs, look.rs), so a component looks
//! like namiOS wherever it's shown. Loading and one that has stopped are here too, not the component's.
//! The component runs while this is shown, and STAYS after, so closing and opening again is at once.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, Context, DispatchPhase, Div, ElementId, Entity, Global, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window, canvas, div, relative, rgb};
use serde_json::{Value, json};

use crate::input::TextInput;
use crate::look::{Stop, px, shape, text};
use crate::component_files::{self, Component};
use crate::component_image::Picture;
use crate::component_run::{self, Heard, Place, Running, Trial};
use crate::component_tree::{How, Node, Row};
use crate::ui::{self, color};

#[path = "component_shape.rs"]
mod shapes;
#[path = "component_motion.rs"]
mod moving;
#[path = "component_input.rs"]
mod hands;
#[path = "component_widget.rs"]
pub mod widget;
#[path = "component_tile.rs"]
pub mod tile;

const STAYS: Duration = Duration::from_secs(3);
const PAUSE: Duration = Duration::from_millis(500);
/// A widget's component runs this long after a press on it, for the next.
const USED: Duration = Duration::from_secs(10);

/// Where what isn't in the view goes: a notification, and a new line for the bar. The desktop's
/// own; Settings asks the desktop.
pub struct Outside {
    pub notify: fn(&Component, String, String, &mut App),
    pub bar: fn(&Component, crate::component_tree::BarLine, &mut App),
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
    /// What the component last had in it, and what was last sent.
    given: String,
    sent: String,
    changed: u64,
}

pub struct ComponentView {
    /// When it was last asked for a view (`NAMI_PAGE_TIMES`).
    asked: Option<Instant>,
    pub component: Component,
    place: Place,
    trial: Option<Trial>,
    running: Option<Running>,
    state: State,
    pub nodes: Vec<Node>,
    fields: HashMap<String, Field>,
    /// Set here and not yet in a view from the component, with the number of its event.
    set: HashMap<String, (Value, u64)>,
    sliding: Option<String>,
    notified: std::collections::VecDeque<std::time::Instant>,
    /// For `preview` and `check`.
    pub did: Vec<String>,
    pub bar: Option<crate::component_tree::BarLine>,
    /// The last event the shown view knows of.
    pub done: u64,
    /// Which run is heard: one from before says nothing.
    run: u64,
    /// A widget's: grey as windows cover it, and its controls do nothing while widgets are arranged.
    pub quiet: bool,
    pub still: bool,
    /// Drawn as a small widget, whatever it is (Settings › Desktop).
    pub small: bool,
    /// Its tile's, which the file may give it another of.
    pub size: crate::control_tiles::Size,
    /// Where it takes the pointer, as last drawn: `dock` and `screen` pass on a press beside it.
    /// What moves in shapes: `grow`, `spin`, and rings to a new value.
    motion: shapes::Motion,
    hands: hands::Hands,
    pub solid: std::rc::Rc<std::cell::RefCell<Vec<Solid>>>,
    /// Pressed before the component had started for it.
    waiting: Vec<(String, Value)>,
    /// What's shared with it, and into which lines, until it has started with it.
    given: Vec<(String, String)>,
    used: u64,
    /// Who is told the answer of one that's shown.
    pub reply: Option<std::rc::Rc<dyn Fn(String, &mut App)>>,
    /// By where they're from. None: being read.
    pictures: HashMap<String, Option<Result<Picture, String>>>,
    /// Cut to the boxes they're drawn in, by their name and that box's shape in thousandths.
    cut: std::cell::RefCell<HashMap<(String, u32), Arc<gpui::RenderImage>>>,
    /// The windows it has pictures of, taken while it does.
    windows: Option<crate::component_desktop::Showing>,
}

/// A box that takes the pointer. One that isn't filled has nothing behind it to frost.
pub struct Solid {
    pub bounds: gpui::Bounds<gpui::Pixels>,
    pub radius: f32,
    #[allow(dead_code)] // (The desktop's.)
    pub filled: bool,
}

/// The side of the square a picture of what stands on the screen is drawn in.
const PICTURED: f32 = 132.;

impl ComponentView {
    pub fn new(component: Component, place: Place, trial: Option<Trial>, given: Vec<(String, String)>, cx: &mut Context<Self>) -> Self {
        let mut v = ComponentView { given, asked: None, component, place, trial, running: None, state: State::Loading, nodes: Vec::new(), fields: HashMap::new(), set: HashMap::new(), sliding: None, notified: Default::default(), did: Vec::new(), bar: None, done: 0, run: 0, quiet: false, still: false, small: false, size: crate::control_tiles::Size::Small, solid: Default::default(), motion: Default::default(), hands: Default::default(), waiting: Vec::new(), used: 0, reply: None, pictures: HashMap::new(), cut: Default::default(), windows: None };
        v.size = v.component.program.as_ref().and_then(|p| p.tile).unwrap_or(crate::control_tiles::Size::Small);
        v.start(cx);
        v
    }

    /// Drawn at most this large, in a picture of the screen.
    pub fn at_most(&mut self, side: f32) {
        self.motion.fits = Some(side);
    }

    /// A picture of it (Settings › Desktop): a trial, stopped once it's drawn; its controls do nothing.
    #[allow(dead_code)]
    pub fn pictured(component: Component, place: Place, trial: Trial, cx: &mut Context<Self>) -> Self {
        let mut v = Self::new(component, place, Some(trial), Vec::new(), cx);
        (v.still, v.small) = (true, true);
        v.motion.fits = [Place::Dock, Place::Screen].contains(&place).then_some(PICTURED);
        v
    }

    /// On the desktop: nothing runs until it's pressed, what it shows comes from `fed`.
    pub fn on_desktop(component: Component) -> Self {
        ComponentView { given: Vec::new(), asked: None, component, place: Place::Widget, trial: None, running: None, state: State::Loading, nodes: Vec::new(), fields: HashMap::new(), set: HashMap::new(), sliding: None, notified: Default::default(), did: Vec::new(), bar: None, done: 0, run: 0, quiet: false, still: false, small: false, size: crate::control_tiles::Size::Small, solid: Default::default(), motion: Default::default(), hands: Default::default(), waiting: Vec::new(), used: 0, reply: None, pictures: HashMap::new(), cut: Default::default(), windows: None }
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

    /// A press on a widget whose component isn't running: it's started, and told once it has shown itself.
    fn wake(&mut self, id: &str, value: Value, cx: &mut Context<Self>) -> u64 {
        if self.running.as_ref().is_none_or(Running::ended) {
            tell_open(&self.component.id, true, cx);
            let had = std::mem::take(&mut self.nodes);
            self.waiting.clear();
            self.start(cx);
            self.nodes = had;
            if self.running.is_none() {
                tell_open(&self.component.id, false, cx);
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
                    tell_open(&v.component.id, false, cx);
                }
            });
        })
        .detach();
    }

    /// A view with nothing behind it: a sample tree, drawn.
    #[cfg(feature = "component-preview")]
    pub fn sample(component: Component, nodes: Vec<Node>, cx: &mut Context<Self>) -> Self {
        let mut v = ComponentView { given: Vec::new(), asked: None, component, place: Place::Panel, trial: None, running: None, state: State::Shown, nodes: Vec::new(), fields: HashMap::new(), set: HashMap::new(), sliding: None, notified: Default::default(), did: Vec::new(), bar: None, done: 0, run: 0, quiet: false, still: false, small: false, size: crate::control_tiles::Size::Small, solid: Default::default(), motion: Default::default(), hands: Default::default(), waiting: Vec::new(), used: 0, reply: None, pictures: HashMap::new(), cut: Default::default(), windows: None };
        v.follow_fields(&nodes, cx);
        v.nodes = nodes;
        v
    }

    /// It asked, and it was allowed somewhere else since: in Settings, or with `nami desktop allow`.
    #[allow(dead_code)] // (The desktop's.)
    pub fn look_again(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, State::Asks) && component_files::is_allowed(&self.component.id, &self.component.program.clone().unwrap_or_default().access) {
            self.again(cx);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let access = self.component.program.clone().unwrap_or_default().access;
        if self.trial.is_none() && !component_files::is_allowed(&self.component.id, &access) {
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
        match component_run::start(&self.component, self.place, self.trial.clone(), &self.given, tell) {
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
            Heard::View(mut nodes, component_run::Is { done, .. }) => {
                if let Some(at) = self.asked.take_if(|_| crate::page_times::on() && done >= self.running.as_ref().map_or(0, Running::sent)) {
                    eprintln!("component {}: its view after {:.0} ms", self.component.id, at.elapsed().as_secs_f64() * 1000.);
                }
                self.state = State::Shown;
                self.done = done;
                self.set.retain(|_, (_, n)| *n > done);
                self.follow_fields(&nodes, cx);
                self.follow_pictures(&nodes, cx);
                moving::keep_leaving(&self.nodes, &mut nodes);
                self.nodes = nodes;
                if self.still && self.trial.is_some() {
                    self.running = None;
                }
                self.tell_owed(cx);
                for (id, value) in std::mem::take(&mut self.waiting) {
                    if let Some(r) = self.running.as_mut() {
                        r.event(&id, &value);
                    }
                }
            }
            // (Stopped, as its picture is there.)
            Heard::Wrong(_) if self.still && self.trial.is_some() && matches!(self.state, State::Shown) => return,
            Heard::Wrong(why) => {
                if self.on_the_desktop() && self.running.is_some() {
                    tell_open(&self.component.id, false, cx);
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
                        f(&self.component, title, said, cx);
                    }
                }
            }
            Heard::Reply(text) => if let Some(f) = self.reply.clone() { f(text, cx) },
            Heard::Did(what) => self.did.push(what),
            // (Only what is in the island hears it: island/components.rs.)
            Heard::Island(_) => {}
            Heard::Bar(line) => {
                if self.trial.is_none() && let Some(f) = cx.try_global::<Outside>().map(|o| o.bar) {
                    f(&self.component, line.clone(), cx);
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

    /// Whether it has something to show: running, and allowed what it asks for.
    #[allow(dead_code)]
    pub fn stands(&self) -> bool {
        matches!(self.state, State::Shown) && !self.nodes.is_empty()
    }

    /// As `stands`, or with nothing to show now.
    #[allow(dead_code)]
    pub fn runs(&self) -> bool {
        matches!(self.state, State::Shown)
    }

    #[allow(dead_code)] // (The lock screen's.)
    pub fn program_at(&self) -> Option<crate::lang::component::program::Standing> {
        self.component.program.as_ref().map(|p| p.program.screen_at.clone())
    }

    pub fn loading(&self) -> bool {
        matches!(self.state, State::Loading)
    }

    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(Running::pid)
    }

    /// New values for its state, from the command that shows it.
    pub fn set(&mut self, values: &Value) {
        if let Some(r) = self.running.as_mut().filter(|r| !r.ended()) {
            r.set(values);
        }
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

    /// A text field for each TextField shown. The component's text goes in unless the person has typed since.
    fn follow_fields(&mut self, nodes: &[Node], cx: &mut Context<Self>) {
        fn all<'a>(nodes: &'a [Node], out: &mut Vec<(&'a String, &'a String, &'a String)>) {
            for n in nodes {
                match n {
                    Node::Section { items, .. } | Node::Layout { items, .. } => all(items, out),
                    Node::Shape(s) => all(&s.items, out),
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

    /// Reads the pictures that are new in it; one is read once while the view is open.
    fn follow_pictures(&mut self, nodes: &[Node], cx: &mut Context<Self>) {
        let wanted = crate::component_tree::images(nodes);
        if self.trial.is_none() {
            self.windows = crate::component_desktop::show_windows(wanted.iter());
        }
        self.cut.borrow_mut().retain(|(from, _), cut| wanted.contains(from) || {
            cx.drop_image(cut.clone(), None);
            false
        });
        // A window's next picture takes the last one's place once it's read, so nothing flashes.
        let window = |name: &str| name.starts_with("window:").then(|| name.rsplit_once(':').map(|n| n.0.to_string())).flatten();
        let before: HashMap<String, Picture> = self.pictures.iter().filter(|(from, _)| !wanted.contains(from)).filter_map(|(from, p)| Some((window(from)?, p.clone()?.ok()?))).collect();
        let gone: Vec<String> = self.pictures.keys().filter(|from| !wanted.contains(from)).cloned().collect();
        for from in gone {
            let had = self.pictures.remove(&from);
            if let (Some(Some(Ok(p))), None) = (had, window(&from)) {
                cx.drop_image(p.image, None);
            }
        }
        let new: Vec<String> = wanted.into_iter().filter(|w| !self.pictures.contains_key(w)).collect();
        if new.is_empty() {
            return;
        }
        // A trial's are read at once, and it asks no host unless it's live.
        if let Some(trial) = &self.trial {
            for from in new {
                let away = from.contains("://") && !trial.live;
                let read = if away { Err("a trial asks no host".into()) } else { crate::component_image::read(&self.component, &from) };
                if from.contains("://") {
                    self.did.push(format!("image: {from}"));
                }
                self.pictures.insert(from, Some(read));
            }
            return;
        }
        self.pictures.extend(new.iter().map(|n| (n.clone(), window(n).and_then(|w| before.get(&w)).cloned().map(Ok))));
        let kept: Vec<_> = self.pictures.values().filter_map(|p| p.as_ref()?.as_ref().ok()).map(|p| p.image.id).collect();
        for p in before.into_values().filter(|p| !kept.contains(&p.image.id)) {
            cx.drop_image(p.image, None);
        }
        let (say, mut heard) = futures::channel::mpsc::unbounded();
        crate::component_image::all(self.component.clone(), new, move |from, read| drop(say.unbounded_send((from, read))));
        cx.spawn(async move |this, cx| {
            while let Some((from, read)) = heard.next().await {
                let kept = this.update(cx, |this, cx| {
                    if let Some(p) = this.pictures.get_mut(&from) {
                        if let Some(Ok(was)) = p.replace(read) {
                            cx.drop_image(was.image, None);
                            this.cut.borrow_mut().retain(|(of, _), cut| *of != from || {
                                cx.drop_image(cut.clone(), None);
                                false
                            });
                        }
                        cx.notify();
                    }
                });
                if kept.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn cut_to(&self, from: &str, p: &Picture, ratio: f32) -> Arc<gpui::RenderImage> {
        let key = (from.to_string(), (ratio * 1000.) as u32);
        if let Some(cut) = self.cut.borrow().get(&key) {
            return cut.clone();
        }
        let Some(cut) = crate::component_image::cut(p, ratio) else { return p.image.clone() };
        self.cut.borrow_mut().insert(key, cut.clone());
        cut
    }

    /// Its corners and the ground it has until it's there are namiOS's. One that can't be had keeps its place.
    fn picture(&self, from: &str, about: &str, size: &str) -> Div {
        let side = match size { "small" => Some(56.), "medium" => Some(112.), _ => None };
        let round = px(if side == Some(56.) { 6. } else { 10. });
        let ground = |d: Div| d.rounded(round).bg(color::hairline()).flex().items_center().justify_center();
        let d = div().id(ElementId::Name(format!("component-image-{from}").into())).role(gpui::Role::Image).aria_label(about.to_string());
        let inner = match self.pictures.get(from) {
            Some(Some(Ok(p))) => {
                let shown = gpui::img(p.image.clone()).rounded(round).object_fit(gpui::ObjectFit::Cover);
                match side {
                    Some(s) => div().child(shown.size(px(s))),
                    None => {
                        let mut d = div().relative().w_full().child(shown.absolute().top_0().left_0().size_full());
                        // (A tall one is cut at a square, so the rest of the view stays in sight.)
                        d.style().aspect_ratio = Some(p.ratio.clamp(1., 4.));
                        d
                    }
                }
            }
            said => {
                let failed = matches!(said, Some(Some(Err(_))));
                ground(div()).map(|d| match side { Some(s) => d.size(px(s)), None => d.w_full().h(px(112.)) }).when(failed, |d| d.child(crate::icons::glyph("image", 18., color::muted())))
            }
        };
        div().flex_none().when(side.is_none(), |d| d.w_full()).child(d.child(inner))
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
        let key = ElementId::Name(format!("component-button-{id}").into());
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
                ui::link_row(ElementId::Name(format!("component-row-{id}").into()), last)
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
                    crate::look::segment(ElementId::Name(format!("component-choice-{id}-{value}").into()), label.clone(), on)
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
        let (of, key) = (id.to_string(), format!("component-choice-{id}"));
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
    fn slider(&self, id: &str, title: &str, detail: &str, value: f64, (min, max, step): (f64, f64, f64), unit: &str, cx: &mut Context<Self>) -> AnyElement {
        let value = self.now(id, &json!(value)).as_f64().unwrap_or(value);
        let me = cx.entity();
        let to = move |bounds: Bounds<Pixels>, x: Pixels| {
            let along = ui::percent_in(bounds, x, 0.) as f64 / 100.;
            (min + ((max - min) * along / step).round() * step).clamp(min, max)
        };
        let of = id.to_string();
        let keyed = id.to_string();
        let bar = ui::level(ElementId::Name(format!("component-slider-{id}").into()), ((value - min) / (max - min) * 100.) as f32, 0.)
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
        let said = div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(said);
        // In a panel: its name and value over it, and it's as wide as there's room for.
        if self.place != Place::Settings {
            return div().w_full().flex().flex_col().gap(px(4.))
                .child(div().flex().justify_between().gap(px(12.)).child(div().min_w_0().text_size(px(text::BODY)).child(crate::tip::cut(title.to_string()))).child(said.flex_none()))
                .when(!detail.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(detail.to_string())))
                .child(bar.w_full())
                .into_any_element();
        }
        // As wide as its longest, so the bar stays where it is, under another slider's too.
        let widest = format!("{} {unit}", number(max)).chars().count() as f32 * 7.;
        div().flex().items_center().gap(px(10.)).child(bar).child(said.min_w(px(widest.max(34.)))).into_any_element()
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
            Node::Section { .. } | Node::Layout { .. } | Node::Image { .. } | Node::Shape(_) => Vec::new(),
            Node::Row(r) => vec![self.row(r, last, cx)],
            Node::List { items, empty } if items.is_empty() => one(quiet(empty, last)),
            Node::List { items, .. } => {
                let n = items.len();
                items.iter().enumerate().map(|(i, r)| self.row(r, last && i + 1 == n, cx)).collect()
            }
            Node::Switch { id, title, detail, on } => {
                let (on, of) = (self.now(id, &json!(on)).as_bool().unwrap_or(*on), id.clone());
                let s = ui::said_switch(ui::switch(ElementId::Name(format!("component-switch-{id}").into()), on), title, on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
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
            Node::Text { text: said, headline: true } => one(crate::look::group_row(last).justify_center().py(px(14.)).child(div().text_size(px(text::DISPLAY)).font_family(crate::look::headings()).font_weight(gpui::FontWeight::SEMIBOLD).child(said.clone()))),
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
                let s = self.slider(id, title, detail, *value, (*min, *max, *step), unit, cx);
                one(if self.place == Place::Settings { self.setting(title, detail, s, last) } else { crate::look::group_row(last).py(px(8.)).child(s) })
            }
            Node::Progress { title, detail, value, max } => {
                let part = (value / max) as f32;
                one(crate::look::group_row(last).flex_col().items_stretch().justify_center().gap(px(8.)).py(px(10.))
                    .child(div().flex().justify_between().gap(px(12.)).child(div().min_w_0().text_size(px(text::BODY)).child(crate::tip::cut(title.clone()))).child(div().flex_none().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(detail.clone())))
                    .child(crate::motion::bar(&format!("component-progress-{title}"), Some(part), 6., color::accent_fill())))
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
                if items.iter().any(placed) {
                    s = s.child(self.flow(&items.iter().collect::<Vec<_>>(), true, cx));
                } else if items.iter().all(bare) {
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

    /// Where there are layouts: words and buttons stand free, other elements are in a card, those
    /// beside each other in one.
    fn flow(&self, items: &[&Node], outer: bool, cx: &mut Context<Self>) -> Div {
        let mut out = div().flex().flex_col().w_full().gap(px(if outer { 12. } else { 6. }));
        let mut i = 0;
        while i < items.len() {
            let run = |of: &dyn Fn(&Node) -> bool| i + items[i..].iter().take_while(|n| of(n)).count();
            let free = outer && free(items[i]);
            let (end, part) = match items[i] {
                Node::Layout { how, items } => (i + 1, self.laid(how, items, cx)),
                Node::Image { from, about, size } => (i + 1, self.picture(from, about, size)),
                Node::Shape(s) => (i + 1, div().flex().child(self.shape(s, cx))),
                Node::Text { text: said, headline } => (i + 1, div().text_size(px(if *headline { text::TITLE } else { text::BODY })).line_height(relative(1.3)).map(|d| if *headline { d.font_weight(gpui::FontWeight::SEMIBOLD) } else { d.text_color(rgb(color::muted())) }).child(said.clone())),
                n if bare(n) => {
                    let end = run(&bare);
                    (end, self.buttons(&items[i..end], cx).when(!outer, |d| d.justify_start()))
                }
                _ => {
                    let end = run(&|n| !free_one(n) && !placed(n));
                    (end, crate::look::group().children(self.rows(items[i..end].to_vec(), cx)))
                }
            };
            out = out.child(part.when(free, |d| d.px(px(shape::MODULE_INSET))));
            i = end;
        }
        out
    }

    fn laid(&self, how: &How, items: &[Node], cx: &mut Context<Self>) -> Div {
        let row = || div().flex().w_full().gap(px(16.));
        match how {
            How::Layers => div().relative().flex_none().flex().items_center().justify_center().children(items.iter().enumerate().map(|(i, n)| {
                let its = self.free(n, cx);
                if i == 0 { its } else { div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(its).into_any_element() }
            })),
            How::Circle { radius, from, to, item } => self.around(*radius, *from, *to, *item, items, cx),
            How::Stack => self.flow(&items.iter().collect::<Vec<_>>(), false, cx),
            How::Columns => {
                // A button is as wide as its label, a small picture as itself; the rest share what's left.
                let narrows = items.iter().any(narrow);
                row().map(|d| if narrows { d.items_center() } else { d.items_start() }).children(items.iter().map(|n| {
                    let cell = self.flow(&[n], false, cx);
                    if narrow(n) { cell.w_auto().flex_none() } else { cell.flex_1().min_w_0() }
                }))
            }
            How::Grid(across) => div().flex().flex_col().w_full().gap(px(16.)).children(items.chunks(*across).map(|part| {
                row().items_start().children(part.iter().map(|n| self.flow(&[n], false, cx).flex_1().min_w_0())).children((part.len()..*across).map(|_| div().flex_1().min_w_0()))
            })),
        }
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
        if items.iter().any(|i| placed(i)) {
            out = out.child(self.flow(&items, true, cx));
            items.clear();
        }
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

/// Std's own, which place themselves.
fn placed(n: &Node) -> bool {
    matches!(n, Node::Layout { .. } | Node::Image { .. } | Node::Shape(_))
}

/// As wide as it is itself, beside others.
fn narrow(n: &Node) -> bool {
    bare(n) || matches!(n, Node::Shape(_)) || matches!(n, Node::Image { size, .. } if !size.is_empty())
}

fn free_one(n: &Node) -> bool {
    matches!(n, Node::Text { .. } | Node::Image { .. } | Node::Shape(_)) || bare(n)
}

/// Whether there's no card in it, whose edge would line up with the ones around.
fn free(n: &Node) -> bool {
    match n {
        Node::Layout { items, .. } => items.iter().all(free),
        n => free_one(n),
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
                .child(div().h(px(6.)).w_full().child(div().h_full().w(relative((v.abs() / of) as f32)).min_w(gpui::px(2.)).rounded_r(crate::look::round(3.)).bg(rgb(color::accent_fill()))))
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
                .map(|d| if up { d.bottom(px(zero * TALL)).rounded_t(crate::look::round(3.)) } else { d.top(px((1. - zero) * TALL)).rounded_b(crate::look::round(3.)) })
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

/// The part of its width and height a surface has before the point it's held at on the screen.
fn anchor(at: &str, dock: bool) -> (f32, f32) {
    let at = if dock && at.is_empty() { "bottom" } else { at };
    let x = if at.contains("left") { 0. } else if at.contains("right") { 1. } else { 0.5 };
    let y = if at.contains("top") { 0. } else if at.contains("bottom") { 1. } else { 0.5 };
    (x, y)
}

impl Render for ComponentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.motion.next(window.is_window_hovered(), self.trial.is_some(), cx);
        self.hands.next();
        if moving::drop_gone(&mut self.nodes, &self.motion.moving) {
            // (What stands around it has its room now.)
            cx.notify();
        }
        let drawn = self.drawn(cx);
        if self.motion.goes_on() {
            window.request_animation_frame();
        }
        drawn
    }
}

impl ComponentView {
    fn drawn(&mut self, cx: &mut Context<Self>) -> Div {
        if self.small && ![Place::Dock, Place::Screen, Place::Tile].contains(&self.place) {
            return self.widget(crate::widget_layout::Size::Small, cx);
        }
        if [Place::Dock, Place::Screen].contains(&self.place) {
            self.fit();
            // (A picture of it has no edge to be as long as.)
            let at = self.component.program.as_ref().map(|p| if self.place == Place::Dock { &p.program.dock_at } else { &p.program.screen_at });
            let along = at.filter(|a| a.stretch && !self.small).map(|a| ["top", "bottom"].contains(&a.at.as_str()));
            self.motion.stretch(along);
            self.motion.anchor = at.map_or((0., 0.), |a| anchor(&a.at, self.place == Place::Dock));
            return div().when(along == Some(true), |d| d.w_full()).when(along == Some(false), |d| d.h_full()).flex().items_end().gap(px(8.)).children(self.nodes.iter().map(|n| self.free(n, cx)));
        }
        if self.place == Place::Tile {
            let size = if self.small { crate::control_tiles::Size::Small } else { self.size };
            return div().size_full().child(self.tile(size, cx));
        }
        if self.place == Place::Widget {
            let size = self.component.program.as_ref().and_then(|p| p.widget).unwrap_or(crate::widget_layout::Size::Medium);
            return self.widget(size, cx);
        }
        let again = |label: &'static str, cx: &mut Context<Self>| ui::pill("component-again".into(), label, false).role(gpui::Role::Button).aria_label(label).stop(cx).on_click(cx.listener(|this, _, _, cx| this.again(cx)));
        let words = |title: String, said: Vec<String>| div().flex().flex_col().flex_1().min_w_0().gap(px(2.)).child(div().text_size(px(text::BODY)).child(title)).children(said.into_iter().map(|s| div().text_size(px(text::META)).text_color(rgb(color::muted())).child(s)));
        let card = |w: Div, b: AnyElement| crate::look::group().child(crate::look::group_row(true).items_start().py(px(10.)).child(w).child(div().flex_none().child(b)));
        match &self.state {
            State::Asks => {
                let access = self.component.program.clone().unwrap_or_default().access;
                let allow = ui::pill("component-allow".into(), "Allow", false).role(gpui::Role::Button).aria_label("Allow").stop(cx).on_click(cx.listener(|this, _, _, cx| {
                    let access = this.component.program.clone().unwrap_or_default().access;
                    if let Err(e) = component_files::allow(&this.component.id, &access) {
                        this.state = State::Wrong(format!("The access couldn't be saved: {e}"));
                    } else {
                        this.again(cx);
                    }
                    cx.notify();
                }));
                card(words(format!("{} asks for access", self.component.name), access.said()), allow.into_any_element())
            }
            State::Loading if self.nodes.is_empty() => div().px(px(crate::look::shape::MODULE_INSET)).child(crate::motion::looking("component-loading", "Loading…")),
            State::Wrong(why) => card(words(format!("{} stopped", self.component.name), vec![why.clone()]), again("Start Again", cx).into_any_element()),
            State::Loading | State::Shown => self.body(cx),
        }
    }
}

/// Views just closed: opened again in STAYS, they're as they were; after, their component is stopped.
#[derive(Default)]
struct Resting(Vec<(String, Place, u64, Entity<ComponentView>)>);
impl Global for Resting {}

fn tell_open(id: &str, open: bool, cx: &mut App) {
    if let Some(f) = cx.try_global::<Outside>().map(|o| o.open) {
        f(id, open, cx);
    }
}

/// The component's view, started.
pub fn open(component: Component, place: Place, cx: &mut App) -> Entity<ComponentView> {
    tell_open(&component.id, true, cx);
    let resting = &mut cx.default_global::<Resting>().0;
    if let Some(i) = resting.iter().position(|r| r.0 == component.id && r.1 == place) {
        let had = resting.remove(i).3;
        if had.read(cx).component == component && had.read(cx).trouble().is_none() {
            return had;
        }
    }
    cx.new(|cx| ComponentView::new(component, place, None, Vec::new(), cx))
}

/// The same with something shared with it: started anew.
pub fn open_with(component: Component, place: Place, given: Vec<(String, String)>, cx: &mut App) -> Entity<ComponentView> {
    tell_open(&component.id, true, cx);
    cx.default_global::<Resting>().0.retain(|r| r.0 != component.id || r.1 != place);
    cx.new(|cx| ComponentView::new(component, place, None, given, cx))
}

/// No longer shown: the last of it is dropped after STAYS, which stops the component.
pub fn close(view: Entity<ComponentView>, cx: &mut App) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (id, place) = (view.read(cx).component.id.clone(), view.read(cx).place);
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
