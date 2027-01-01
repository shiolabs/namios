//! What a component draws itself (`from ui import shape`): boxes, text, icons, pictures and rings at
//! sizes and in colors of its own. The colors' names are namiOS's, so they follow its look.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, Transformation, linear_color_stop, linear_gradient, radians, ElementId, FontWeight, PathBuilder, Rgba, canvas, div, point, relative, rgb};

use super::{ComponentView, color};
use crate::component_run::Place;
use crate::lang::component::program::{Drawing, path_of};
use crate::component_tree::{How, Node, Shape};
use crate::motion::Sprung;
use crate::look::{Press as _, Stop as _, px, text};

fn color_of(said: &str) -> Option<Rgba> {
    Some(match said {
        "text" => rgb(color::text()),
        "muted" => rgb(color::muted()),
        "accent" => rgb(color::accent_fill()),
        // (niri frosts what's behind a see-through one: settings.rs `OVER`.)
        "surface" => crate::designs::now().fill(),
        "on-accent" => rgb(color::on_accent()),
        "soft" => rgb(color::soft()),
        "panel" => rgb(color::panel()),
        "ground" => color::push(),
        "line" => color::hairline(),
        "white" => rgb(0xffffff),
        "black" => rgb(0x000000),
        "red" => rgb(0xd64545),
        "orange" => rgb(0xd9822b),
        "green" => rgb(0x3d9270),
        "blue" => rgb(0x3b78d8),
        said => {
            let (hex, n) = said.strip_prefix('#').and_then(|h| Some((h, u32::from_str_radix(h, 16).ok()?)))?;
            if hex.len() == 8 { gpui::rgba(n) } else { rgb(n) }
        }
    })
}

/// What moves by itself while it's drawn. Only what a component asks for has frames of its own.
#[derive(Default)]
pub struct Motion {
    /// How large each box with `grow` is now, by its id: 1 at rest.
    grown: RefCell<HashMap<String, Sprung>>,
    /// The one of them the pointer was last on, and whether the pointer is on the surface: one that
    /// leaves the surface says nothing to what it was on.
    over: RefCell<Option<String>>,
    here: bool,
    /// Each ring's part, in the order they're drawn: it goes to a new value.
    rings: RefCell<Vec<Sprung>>,
    ring: Cell<usize>,
    /// All sizes within the box being drawn are this many times theirs.
    times: Cell<Option<f32>>,
    /// The next box drawn is as wide, or as tall, as there's room: one that's stretched.
    along: Cell<Option<bool>>,
    /// The square a picture of it fits in.
    pub fits: Option<f32>,
    since: Option<Instant>,
    last: Option<Instant>,
    step: f32,
    still: bool,
    more: Cell<bool>,
    /// What the file says moves.
    pub moving: super::moving::Movings,
    pub anchor: (f32, f32),
}

impl Motion {
    /// `trial`: a preview or a picture, where everything is where it goes.
    pub fn next(&mut self, here: bool, trial: bool, cx: &gpui::App) {
        self.here = here;
        let now = Instant::now();
        // (After a rest the first step is one frame's.)
        self.step = self.last.filter(|_| self.more.get()).map_or(1. / 60., |l| (now - l).as_secs_f32().min(0.05));
        (self.last, self.still) = (Some(now), trial || !crate::motion::moves(cx));
        self.moving.next();
        self.since.get_or_insert(now);
        self.ring.set(0);
        self.more.set(false);
    }

    pub fn goes_on(&self) -> bool {
        self.more.get()
    }

    pub fn stretch(&self, along: Option<bool>) {
        self.along.set(along);
    }

    fn times(&self) -> f32 {
        self.times.get().unwrap_or(1.)
    }

    fn move_on(&self, s: &mut Sprung, near: f32) -> f32 {
        if self.still {
            s.snap();
        } else if s.step_within(crate::motion::OPEN, self.step, near) {
            self.more.set(true);
        }
        s.now
    }

    fn grown(&self, id: &str, most: f32) -> f32 {
        let to = if self.here && self.over.borrow().as_deref() == Some(id) { most } else { 1. };
        let mut all = self.grown.borrow_mut();
        if to == 1. && !all.contains_key(id) {
            return 1.;
        }
        let s = all.entry(id.to_string()).or_insert_with(|| Sprung::at(1.));
        s.aim(to);
        self.move_on(s, 0.002)
    }

    /// The pointer came onto this one, or left it. (It may be on the next before it has left this.)
    fn onto(&self, id: &str, over: bool) {
        let mut now = self.over.borrow_mut();
        if over {
            *now = Some(id.to_string());
        } else if now.as_deref() == Some(id) {
            *now = None;
        }
    }

    /// The part of the next ring drawn.
    fn ring(&self, to: f32) -> f32 {
        let i = self.ring.replace(self.ring.get() + 1);
        let mut rings = self.rings.borrow_mut();
        if rings.len() <= i {
            rings.push(Sprung::at(to));
        }
        rings[i].aim(to);
        self.move_on(&mut rings[i], 0.001)
    }

    /// How far it has turned, in degrees, at a turn in so many seconds.
    fn turned(&self, seconds: Option<f32>) -> f32 {
        let Some(seconds) = seconds.filter(|s| s.abs() >= 1. && !self.still) else { return 0. };
        self.more.set(true);
        // (In f64: it stays smooth after days.)
        let t = self.since.map_or(0., |s| s.elapsed().as_secs_f64()) / f64::from(seconds);
        (t.fract() * 360.) as f32
    }
}

/// Most of a ring's circle is drawn in this many straight parts.
const PARTS: f32 = 64.;

fn ring(s: &Shape, motion: &Motion) -> AnyElement {
    let k = motion.times();
    let (size, wide) = (s.number("size").unwrap_or(40.) * k, s.number("thickness").unwrap_or(4.) * k);
    let part = (s.value / s.look.get("max").and_then(|m| m.as_f64()).filter(|m| *m > 0.).unwrap_or(100.)).clamp(0., 1.) as f32;
    let (part, turned) = (motion.ring(part), motion.turned(s.number("spin")));
    let (on, off) = (color_of(s.word("color")).unwrap_or_else(|| rgb(color::accent_fill())), color_of(s.word("ground")).unwrap_or_else(color::hairline));
    let (from, all) = ((s.number("from").unwrap_or(0.) + turned) / 360., (s.number("to").unwrap_or(360.) - s.number("from").unwrap_or(0.)) / 360.);
    canvas(|_, _, _| (), move |bounds, (), window, _| {
        let scale = f32::from(bounds.size.width) / size;
        let (middle, r) = (bounds.center(), (size - wide) / 2. * scale);
        let at = |t: f32| {
            let a = (from + t * all - 0.25) * std::f32::consts::TAU;
            point(middle.x + gpui::px(a.cos() * r), middle.y + gpui::px(a.sin() * r))
        };
        for (of, color) in [(1., off), (part, on)] {
            if of <= 0. {
                continue;
            }
            let mut path = PathBuilder::stroke(gpui::px(wide * scale));
            path.move_to(at(0.));
            let parts = (PARTS * of).ceil();
            (1..=parts as usize).for_each(|i| path.line_to(at(of * i as f32 / parts)));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
    })
    .size(px(size))
    .flex_none()
    .into_any_element()
}

fn shade(c: u32, down: f32, blur: f32) -> gpui::BoxShadow {
    gpui::BoxShadow { color: gpui::rgba(c).into(), offset: point(gpui::px(0.), px(down)), blur_radius: px(blur), spread_radius: gpui::px(0.), inset: false }
}

/// What's drawn, `size` in points: `fill` in it, and `color` along it unless there's only a fill.
fn drawing(s: &Shape, size: (f32, f32), motion: &Motion, turn: f32, build: impl Fn(&mut PathBuilder, &dyn Fn([f64; 2]) -> gpui::Point<gpui::Pixels>, gpui::Pixels, bool) + 'static) -> AnyElement {
    let k = motion.times();
    let (fill, color) = (color_of(s.word("fill")), color_of(s.word("color")));
    let color = color.or_else(|| fill.is_none().then(|| rgb(color::accent_fill())));
    let wide = s.number("thickness").unwrap_or(2.) * k;
    canvas(|_, _, _| (), move |bounds, (), window, _| {
        let unit = bounds.size.width / size.0.max(0.01);
        let (sin, cos) = turn.to_radians().sin_cos();
        let (mx, my) = (size.0 / 2., size.1 / 2.);
        let at = |p: [f64; 2]| {
            let (x, y) = (p[0] as f32 - mx, p[1] as f32 - my);
            point(bounds.origin.x + unit * (x * cos - y * sin + mx), bounds.origin.y + unit * (x * sin + y * cos + my))
        };
        for (is_fill, color) in [(true, fill), (false, color)] {
            let Some(color) = color else { continue };
            let mut path = if is_fill { PathBuilder::fill() } else { PathBuilder::stroke(px(wide)) };
            build(&mut path, &at, unit, is_fill);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
    })
    .w(px(size.0 * k))
    .h(px(size.1 * k))
    .flex_none()
    .opacity(s.number("opacity").unwrap_or(1.))
    .into_any_element()
}

/// How far a path goes, where its size isn't said.
fn reach(steps: &[Drawing]) -> (f32, f32) {
    steps.iter().flat_map(|s| match s { Drawing::Move(a) | Drawing::Line(a) | Drawing::Arc { to: a, .. } => vec![a], Drawing::Quad(a, b) => vec![a, b], Drawing::Cubic(a, b, c) => vec![a, b, c], Drawing::Close => vec![] }).fold((1f32, 1f32), |m, p| (m.0.max(p[0] as f32), m.1.max(p[1] as f32)))
}

fn path(s: &Shape, motion: &Motion) -> AnyElement {
    let Ok(steps) = path_of(&s.text) else { return div().into_any_element() };
    let (w, h) = reach(&steps);
    let turn = s.number("turn").unwrap_or(0.) + motion.turned(s.number("spin"));
    drawing(s, (s.number("width").unwrap_or(w), s.number("height").unwrap_or(h)), motion, turn, move |b, at, unit, _| {
        for s in &steps {
            match *s {
                Drawing::Move(p) => b.move_to(at(p)),
                Drawing::Line(p) => b.line_to(at(p)),
                Drawing::Quad(by, p) => b.curve_to(at(p), at(by)),
                Drawing::Cubic(a, z, p) => b.cubic_bezier_to(at(p), at(a), at(z)),
                Drawing::Arc { radii, turned, large, sweep, to } => b.arc_to(point(unit * radii[0] as f32, unit * radii[1] as f32), gpui::px((turned as f32 + turn) % 360.), large, sweep, at(to)),
                Drawing::Close => b.close(),
            }
        }
    })
}

/// The points of a line through `values` in a room this large, the least at the bottom.
fn through(values: &[f64], (w, h): (f32, f32), least: Option<f32>, most: Option<f32>) -> Vec<[f64; 2]> {
    let ends = values.iter().fold((f64::MAX, f64::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
    let (low, high) = (least.map_or(ends.0, f64::from), most.map_or(ends.1, f64::from));
    let across = f64::from(w) / values.len().saturating_sub(1).max(1) as f64;
    values.iter().enumerate().map(|(i, v)| [i as f64 * across, f64::from(h) * (1. - if high > low { ((v - low) / (high - low)).clamp(0., 1.) } else { 0.5 })]).collect()
}

fn line(s: &Shape, motion: &Motion) -> AnyElement {
    let size = (s.number("width").unwrap_or(120.), s.number("height").unwrap_or(32.));
    let half = s.number("thickness").unwrap_or(2.) / 2.;
    if s.values.len() < 2 {
        return div().w(px(size.0 * motion.times())).h(px(size.1 * motion.times())).flex_none().into_any_element();
    }
    // (Its thickness has room at the top and the bottom.)
    let points: Vec<[f64; 2]> = through(&s.values, (size.0, (size.1 - 2. * half).max(1.)), s.number("least"), s.number("most")).into_iter().map(|p| [p[0], p[1] + f64::from(half)]).collect();
    drawing(s, size, motion, 0., move |b, at, _, is_fill| {
        b.move_to(at(points[0]));
        // Level at each value: it never goes past one.
        for two in points.windows(2) {
            let mid = (two[0][0] + two[1][0]) / 2.;
            b.cubic_bezier_to(at(two[1]), at([mid, two[0][1]]), at([mid, two[1][1]]));
        }
        if is_fill {
            b.line_to(at([f64::from(size.0), f64::from(size.1)]));
            b.line_to(at([0., f64::from(size.1)]));
            b.close();
        }
    })
}

/// About how large it is drawn, for a picture of it that's smaller.
fn extent(n: &Node) -> (f32, f32) {
    let most = |a: (f32, f32), b: (f32, f32)| (a.0.max(b.0), a.1.max(b.1));
    match n {
        Node::Shape(s) => {
            let side = s.number("size");
            match s.is.as_str() {
                "text" => (side.unwrap_or(text::BODY) * 0.6 * s.text.chars().count() as f32, side.unwrap_or(text::BODY) * 1.25),
                "box" => {
                    let row = s.word("direction") == "row";
                    let (gap, pad) = (s.number("gap").unwrap_or(0.) * s.items.len().saturating_sub(1) as f32, 2. * s.number("padding").unwrap_or(0.));
                    let within = s.items.iter().map(extent).fold((0f32, 0f32), |a, b| if row { (a.0 + b.0, a.1.max(b.1)) } else { (a.0.max(b.0), a.1 + b.1) });
                    let within = if row { (within.0 + gap + pad, within.1 + pad) } else { (within.0 + pad, within.1 + gap + pad) };
                    (s.number("width").unwrap_or(within.0), s.number("height").unwrap_or(within.1))
                }
                _ => (s.number("width").or(side).unwrap_or(40.), s.number("height").or(side).unwrap_or(40.)),
            }
        }
        Node::Layout { how: How::Circle { radius, item, .. }, .. } => (2. * radius + item, 2. * radius + item),
        Node::Layout { items, .. } => items.iter().map(extent).fold((0., 0.), most),
        _ => (0., 0.),
    }
}

/// Points on a circle around 0, 0, from the top and clockwise. All of a circle has no two at its start.
fn around(radius: f32, from: f32, to: f32, n: usize) -> Vec<(f32, f32)> {
    let gaps = if (to - from).abs() >= 360. { n } else { n.saturating_sub(1) };
    (0..n).map(|i| {
        let degrees = if gaps == 0 { (from + to) / 2. } else { from + (to - from) * i as f32 / gaps as f32 };
        let a = degrees.to_radians();
        (a.sin() * radius, -a.cos() * radius)
    }).collect()
}

impl ComponentView {
    /// One of a dock's or a circle's: as large as it is itself.
    pub(super) fn free(&self, n: &Node, cx: &mut Context<Self>) -> AnyElement {
        match n {
            Node::Shape(s) => self.shape(s, cx),
            Node::Layout { how: how @ (How::Layers | How::Circle { .. }), items } => self.laid(how, items, cx).into_any_element(),
            n => div().flex_none().child(self.flow(&[n], false, cx).w_auto()).into_any_element(),
        }
    }

    /// Drawn so that it fits the picture that's wanted, if one is.
    pub(super) fn fit(&self) {
        let of = self.motion.fits.map(|side| {
            let (w, h) = self.nodes.iter().map(extent).fold((0f32, 0f32), |a, b| (a.0 + b.0, a.1.max(b.1)));
            (side / w.max(h).max(1.)).min(1.)
        });
        self.motion.times.set(of);
    }

    pub(super) fn around(&self, radius: f32, from: f32, to: f32, item: f32, items: &[Node], cx: &mut Context<Self>) -> Div {
        // As large as all of the circle, also with a part of it: its center is the center, so what's
        // in layers with it shares that.
        let k = self.motion.times();
        let (radius, item) = (radius * k, item * k);
        let middle = radius + item / 2.;
        div().relative().flex_none().size(px(2. * middle)).children(items.iter().zip(around(radius, from, to, items.len())).map(|(n, (x, y))| {
            div().absolute().left(px(middle + x)).top(px(middle + y)).size_0().flex().items_center().justify_center().child(self.free(n, cx))
        }))
    }

    pub(super) fn shape(&self, s: &Shape, cx: &mut Context<Self>) -> AnyElement {
        if s.key.is_empty() {
            return self.stood(s, cx);
        }
        let m = &self.motion;
        let (now, more) = m.moving.now(s, m.step, m.still, &color_of);
        if more {
            m.more.set(true);
        }
        let was = m.times.get();
        if now.times != 1. {
            m.times.set(Some(m.times() * now.times));
        }
        let its = match now.look {
            Some(look) => self.stood(&Shape { look, ..s.clone() }, cx),
            None => self.stood(s, cx),
        };
        m.times.set(was);
        let its = if now.opacity < 1. || now.off != (0., 0.) { div().relative().flex_none().left(px(now.off.0)).top(px(now.off.1)).opacity(now.opacity).child(its).into_any_element() } else { its };
        let held = self.hands.carried(&s.key);
        let onto = (s.on.contains_key("over") || s.on.contains_key("drop")).then(|| (self.hands.onto.clone(), s.on.get("over").cloned(), s.on.get("drop").cloned()));
        if s.word("motion.change").is_empty() && !s.look.contains_key("input.carry") && onto.is_none() { its } else { m.moving.glide(&s.key, m.still, m.anchor, held, onto, its) }
    }

    fn stood(&self, s: &Shape, cx: &mut Context<Self>) -> AnyElement {
        let (its, k) = (self.its_shape(s, cx), self.motion.times());
        match (s.number("x").map(|n| n * k), s.number("y").map(|n| n * k)) {
            (None, None) => its,
            (x, y) => div().relative().flex_none().left(px(x.unwrap_or(0.))).top(px(y.unwrap_or(0.))).child(its).into_any_element(),
        }
    }

    fn its_shape(&self, s: &Shape, cx: &mut Context<Self>) -> AnyElement {
        let k = self.motion.times();
        match s.is.as_str() {
            "text" => {
                let size = s.number("size").unwrap_or(text::BODY) * k;
                let d = div().text_size(px(size)).line_height(relative(1.25)).text_color(color_of(s.word("color")).unwrap_or_else(|| rgb(color::text())));
                let d = d.font_weight(match s.word("weight") { "light" => FontWeight::LIGHT, "medium" => FontWeight::MEDIUM, "semibold" => FontWeight::SEMIBOLD, "bold" => FontWeight::BOLD, _ => FontWeight::NORMAL });
                let d = d.font_family(if is_emoji(&s.text) { "Noto Color Emoji".to_string() } else if s.word("font") == "mono" { "Geist Mono".to_string() } else if size >= text::HEADLINE * k { crate::designs::now().headings } else { crate::designs::now().font }).when_some(s.number("opacity"), |d, o| d.opacity(o)).flex_none().when_some(s.number("max-width"), |d, w| d.max_w(px(w)).truncate());
                // (One word is never broken, however wide a design's letters are; nor is a time.)
                let d = d.when(one_piece(&s.text), |d| d.whitespace_nowrap());
                match s.word("align") { "center" => d.text_center(), "end" => d.text_right(), _ => d }.child(s.text.clone()).into_any_element()
            }
            "icon" => {
                let turned = self.motion.turned(s.number("spin"));
                let turn = s.number("turn").map(|t| t + turned).or((turned != 0.).then_some(turned));
                crate::icons::glyph(&s.text, s.number("size").unwrap_or(16.) * k, u32::from(color_of(s.word("color")).unwrap_or_else(|| rgb(color::text()))) >> 8).when_some(turn, |d, t| d.with_transformation(Transformation::rotate(radians(t.to_radians())))).into_any_element()
            }
            "image" => {
                let side = s.number("size").unwrap_or(48.);
                let (w, h, round) = (s.number("width").unwrap_or(side) * k, s.number("height").unwrap_or(side) * k, px(s.number("radius").unwrap_or(0.) * k));
                let d = div().id(ElementId::Name(format!("component-shape-{}", s.text).into())).role(gpui::Role::Image).aria_label(s.word("about").to_string()).flex_none().w(px(w)).h(px(h)).opacity(s.number("opacity").unwrap_or(1.));
                match self.pictures.get(&s.text) {
                    Some(Some(Ok(p))) => d.child(gpui::img(self.cut_to(&s.text, p, w / h.max(1.))).size_full().rounded(round).object_fit(gpui::ObjectFit::Cover)),
                    Some(Some(Err(_))) => d.rounded(round).bg(color::hairline()),
                    _ => d,
                }
                .into_any_element()
            }
            "ring" => ring(s, &self.motion),
            "path" => path(s, &self.motion),
            "line" => line(s, &self.motion),
            _ => self.boxed(s, cx),
        }
    }

    /// A box with `grow` has the room it has at rest, and what's drawn grows from its middle over
    /// what's beside it: nothing moves aside, and the pointer stays on it.
    fn boxed(&self, s: &Shape, cx: &mut Context<Self>) -> AnyElement {
        let (Some(id), Some(most), Some(w), Some(h)) = (&s.id, s.number("grow").filter(|g| *g > 1.), s.number("width"), s.number("height")) else { return self.filled(s, cx) };
        let (k, now) = (self.motion.times(), self.motion.grown(id, most));
        let was = self.motion.times.replace(Some(k * now));
        let drawn = self.filled(s, cx);
        self.motion.times.set(was);
        let (w, h, key) = (w * k, h * k, id.clone());
        div()
            .id(ElementId::Name(format!("component-grows-{id}").into()))
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.motion.onto(&key, *over);
                cx.notify();
            }))
            .child(div().absolute().left(px(w * (1. - now) / 2.)).top(px(h * (1. - now) / 2.)).child(drawn))
            .into_any_element()
    }

    fn filled(&self, s: &Shape, cx: &mut Context<Self>) -> AnyElement {
        let (k, along) = (self.motion.times(), self.motion.along.take());
        let column = s.word("direction") != "row";
        let made = crate::designs::now();
        let corner = made.round(s.number("radius").unwrap_or(0.), s.number("width").zip(s.number("height")));
        let d = div().flex().when(column, |d| d.flex_col()).gap(px(s.number("gap").unwrap_or(0.) * k)).p(px(s.number("padding").unwrap_or(0.) * k)).rounded(px(corner * k));
        let d = d.when_some(s.number("width"), |d, w| d.w(px(w * k)).flex_none()).when_some(s.number("height"), |d, h| d.h(px(h * k)).flex_none());
        let d = d.when_some(s.number("max-width"), |d, w| d.max_w(px(w * k))).when_some(s.number("max-height"), |d, h| d.max_h(px(h * k)));
        let d = d.when(s.is("wrap"), |d| d.flex_wrap()).when(s.is("clip"), |d| d.overflow_hidden()).when(s.is("stretch"), |d| d.flex_1().min_w_0().min_h_0());
        let d = match s.word("shadow") { "soft" => d.shadow(crate::look::shadow_as(crate::designs::Shadow::Soft, vec![shade(0x0f172a1c, 1., 2.), shade(0x0f172a24, 3., 8.)])), "deep" => d.shadow(crate::look::shadow_as(crate::designs::Shadow::Deep, vec![shade(0x0f172a1c, 2., 4.), shade(0x0f172a33, 10., 28.)])), _ => d };
        let d = match along { Some(true) => d.w_full(), Some(false) => d.h_full(), None => d };
        let d = d.when_some(color_of(s.word("fill")), |d, c| match color_of(s.word("fill-end")) {
            Some(end) => d.bg(linear_gradient(s.number("fill-angle").unwrap_or(180.), linear_color_stop(c, 0.), linear_color_stop(end, 1.))),
            None => d.bg(c),
        }).when(s.word("fill") == "surface", |d| d.when(made.line != crate::designs::Line::None, |d| d.border_1().border_color(made.edge())).when(made.shadow == crate::designs::Shadow::Hard, |d| d.shadow(made.shadow())).when(made.surface != crate::designs::Surface::Solid, |d| d.shadow(crate::look::lit_edge()))).when_some(color_of(s.word("border")), |d, c| d.border_1().border_color(c)).when_some(s.number("opacity"), |d, o| d.opacity(o));
        let d = match s.word("align") { "start" => d.items_start(), "center" => d.items_center(), "end" => d.items_end(), _ if column => d, _ => d.items_center() };
        let d = match s.word("justify") { "center" => d.justify_center(), "end" => d.justify_end(), "between" => d.justify_between(), _ => d };
        let d = d.children(s.items.iter().map(|n| match n {
            Node::Shape(s) => self.shape(s, cx),
            n => self.flow(&[n], false, cx).into_any_element(),
        }));
        // (Drawn for a surface of its own: it takes the pointer only where there's something.)
        let d = d.when([Place::Dock, Place::Screen].contains(&self.place) && (s.id.is_some() || super::hands::is_handled(s) || !s.word("fill").is_empty()), |d| {
            let (solid, radius, filled) = (self.solid.clone(), corner * k, !s.word("fill").is_empty());
            d.relative().child(canvas(move |bounds, _, _| solid.borrow_mut().push(super::Solid { bounds, radius, filled }), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
        });
        if super::hands::is_handled(s) {
            let d = self.handed(d, s, cx);
            return match s.id.clone() { Some(id) => self.pressed(d, id, s, cx), None => d.into_any_element() };
        }
        let Some(id) = s.id.clone() else { return d.into_any_element() };
        let d = d.id(ElementId::Name(format!("component-box-{id}").into()));
        self.pressed(d, id, s, cx)
    }

    fn pressed(&self, d: gpui::Stateful<Div>, id: String, s: &Shape, cx: &mut Context<Self>) -> AnyElement {
        let said = match s.word("about") { "" => id.clone(), about => about.to_string() };
        d.role(gpui::Role::Button)
            .aria_label(said)
            .cursor_pointer()
            .when_some(color_of(s.word("press-fill")), |d, c| d.hover(|d| d.bg(c)))
            .stop(cx)
            .press()
            .on_click(cx.listener(move |this, _, _, cx| {
                // (A button in a box that's pressed itself is a press on the button alone.)
                cx.stop_propagation();
                if this.was_dragged() {
                    return;
                }
                this.send(&id, serde_json::Value::Null, cx);
            }))
            .into_any_element()
    }
}

/// Emoji and nothing else: drawn in colour, also those the letters' font has in black.
fn is_emoji(said: &str) -> bool {
    let color = |c: char| matches!(c as u32, 0x1F000..=0x1FAFF | 0xFE0F | 0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55);
    said.chars().any(color) && said.chars().all(|c| color(c) || matches!(c as u32, 0x200D | 0x20E3 | 0x2190..=0x2BFF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0xE0020..=0xE007F | 0xA9 | 0xAE) || (said.contains('\u{20E3}') && (c.is_ascii_digit() || c == '#' || c == '*')))
}

/// A word, or a time with 12 hours ("8:06 PM").
fn one_piece(text: &str) -> bool {
    !text.strip_suffix(" AM").or(text.strip_suffix(" PM")).unwrap_or(text).contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::{Motion, around, one_piece, through};

    #[test]
    fn an_emoji_alone_is_in_colour() {
        assert!(["\u{1F600}", "\u{2764}\u{FE0F}", "\u{1F469}\u{200D}\u{1F4BB}", "3\u{FE0F}\u{20E3}", "\u{2B50}", "\u{1F1E9}\u{1F1F0}"].iter().all(|e| super::is_emoji(e)));
        assert!(!["", "3", "Done \u{1F389}", "\u{2713}", "\u{2318}", "\u{2192}"].iter().any(|e| super::is_emoji(e)));
    }

    #[test]
    fn a_line_goes_through_its_values() {
        assert_eq!(through(&[1., 3., 2.], (20., 10.), None, None), [[0., 10.], [10., 0.], [20., 5.]]);
        assert_eq!(through(&[50., 200.], (10., 10.), Some(0.), Some(100.)), [[0., 5.], [10., 0.]]);
        assert_eq!(through(&[4., 4.], (10., 10.), None, None), [[0., 5.], [10., 5.]]);
    }

    #[test]
    fn a_time_stays_on_one_line() {
        assert!(["14:05", "8:06 PM", "12:05 AM", "Wed"].map(one_piece).iter().all(|o| *o));
        assert!(!one_piece("Tea at 8:06 PM") && !one_piece("Good morning"));
    }

    #[test]
    fn what_grows_shrinks_when_the_pointer_leaves_the_surface() {
        let mut m = Motion { here: true, still: true, ..Default::default() };
        m.onto("a", true);
        assert_eq!((m.grown("a", 1.5), m.grown("b", 1.5)), (1.5, 1.));
        m.here = false;
        assert_eq!(m.grown("a", 1.5), 1.);
        // Back on the same one, which says nothing new.
        m.here = true;
        assert_eq!(m.grown("a", 1.5), 1.5);
        m.onto("b", true);
        m.onto("a", false);
        assert_eq!((m.grown("a", 1.5), m.grown("b", 1.5)), (1., 1.5));
    }

    #[test]
    fn points_go_around_from_the_top() {
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.1 && (a.1 - b.1).abs() < 0.1;
        // All of it: a quarter between each of four.
        let at = around(100., 0., 360., 4);
        assert!(near(at[0], (0., -100.)) && near(at[1], (100., 0.)) && near(at[2], (0., 100.)) && near(at[3], (-100., 0.)), "{at:?}");
        // A part has one at each end.
        let at = around(100., 0., 90., 3);
        assert!(near(at[0], (0., -100.)) && near(at[2], (100., 0.)), "{at:?}");
        assert!(near(around(100., 0., 180., 1)[0], (100., 0.)));
    }
}
