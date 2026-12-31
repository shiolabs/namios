//! What moves in a component's shapes (`from ui import motion`): a value that changes goes to the
//! new one, what stands somewhere else moves there, and what's new or gone comes and leaves. The
//! file says which of these; a shape is known from one view to the next by its `key`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Point, Rgba, SpringConfig, Window, point};
use serde_json::{Value, json};

use super::hands::{Onto, held};
use crate::component_tree::{Node, Shape};
use crate::motion::{Sprung, response};

/// How far what comes in from a side has to go.
const SLIDES: f32 = 28.;
/// How small what scales in is at first.
const SMALL: f32 = 0.86;

const COLORED: [&str; 5] = ["fill", "fill-end", "border", "color", "ground"];
const STEADY: [&str; 6] = ["motion.delay", "spin", "max", "grow", "from", "to"];

fn how(word: &str) -> SpringConfig {
    match word {
        "quick" => response(0.18, 1.),
        "bouncy" => response(0.42, 0.68),
        _ => response(0.35, 1.),
    }
}

/// One shape's.
struct Moving {
    numbers: HashMap<String, Sprung>,
    colors: HashMap<String, [Sprung; 4]>,
    /// Where it was laid out, from what it's in, and how far from there it still is.
    laid: Option<Point<Pixels>>,
    off: (Sprung, Sprung),
    /// 0: not there. 1: all of it.
    here: Sprung,
    waits: f32,
    drawn: u64,
}

#[derive(Default)]
pub struct Movings {
    all: Rc<RefCell<HashMap<String, Moving>>>,
    frame: Cell<u64>,
    /// Where the innermost moving shape around the one being laid out was laid out.
    around: Rc<Cell<Point<Pixels>>>,
    /// How far the moving shapes around it have moved it.
    shifted: Rc<Cell<Point<Pixels>>>,
}

/// Where a box something can be dragged onto says where it is, and what it tells for each.
type Told = (Rc<RefCell<Vec<Onto>>>, Option<String>, Option<String>);

/// How a shape is drawn in this frame.
pub struct Now {
    pub look: Option<serde_json::Map<String, Value>>,
    pub opacity: f32,
    pub times: f32,
    pub off: (f32, f32),
}

fn words(c: Rgba) -> Value {
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    json!(format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a)))
}

impl Movings {
    pub fn next(&self) {
        let now = self.frame.get() + 1;
        self.frame.set(now);
        // (One that wasn't drawn in the last frame isn't there any more.)
        self.all.borrow_mut().retain(|_, m| m.drawn + 1 >= now);
    }

    /// The shape in this frame, and whether there's more to come. `still`: everything is where it goes.
    pub fn now(&self, s: &Shape, dt: f32, still: bool, color: &dyn Fn(&str) -> Option<Rgba>) -> (Now, bool) {
        let mut all = self.all.borrow_mut();
        let (changes, enters, leaves) = (s.word("motion.change"), s.word("motion.enter"), s.word("motion.leave"));
        let m = all.entry(s.key.clone()).or_insert_with(|| Moving { numbers: HashMap::new(), colors: HashMap::new(), laid: None, off: Default::default(), here: Sprung::at(if enters.is_empty() || s.leaving { 1. } else { 0. }), waits: s.number("motion.delay").unwrap_or(0.), drawn: 0 });
        m.drawn = self.frame.get();
        let (config, mut more) = (how(changes), false);
        let mut look = None;
        if !changes.is_empty() {
            for (field, v) in s.look.iter().filter(|(f, _)| !STEADY.contains(&f.as_str())) {
                if let Some(n) = v.as_f64().map(|n| n as f32) {
                    let one = m.numbers.entry(field.clone()).or_insert_with(|| Sprung::at(n));
                    one.aim(n);
                    let near = if field == "opacity" { 0.004 } else { 0.1 };
                    if still { one.snap() } else { more |= one.step_within(config, dt, near) }
                    if one.now != n {
                        look.get_or_insert_with(|| s.look.clone()).insert(field.clone(), json!(if field == "opacity" { one.now.clamp(0., 1.) } else { one.now }));
                    }
                } else if COLORED.contains(&field.as_str()) && let Some(c) = v.as_str().and_then(color) {
                    let to = [c.r, c.g, c.b, c.a];
                    let four = m.colors.entry(field.clone()).or_insert_with(|| to.map(Sprung::at));
                    for (one, to) in four.iter_mut().zip(to) {
                        one.aim(to);
                        // (A color never goes past where it's going.)
                        if still { one.snap() } else { more |= one.step_within(how(if changes == "bouncy" { "smooth" } else { changes }), dt, 0.004) }
                    }
                    if four.iter().any(|o| !o.settled()) {
                        look.get_or_insert_with(|| s.look.clone()).insert(field.clone(), words(Rgba { r: four[0].now, g: four[1].now, b: four[2].now, a: four[3].now }));
                    }
                }
            }
        }
        for one in [&mut m.off.0, &mut m.off.1] {
            if still { one.snap() } else { more |= one.step(config, dt) }
        }
        m.here.aim(if s.leaving { 0. } else { 1. });
        if still {
            m.here.snap();
        } else if m.waits > 0. && !s.leaving {
            m.waits -= dt;
            more = true;
        } else {
            more |= m.here.step_within(how(if s.leaving { "quick" } else if changes.is_empty() { "smooth" } else { changes }), dt, 0.004);
        }
        let (here, way) = (m.here.now, if s.leaving { leaves } else { enters });
        let rest = 1. - here;
        let off = match way { "up" => (0., SLIDES * rest), "down" => (0., -SLIDES * rest), "left" => (SLIDES * rest, 0.), "right" => (-SLIDES * rest, 0.), _ => (0., 0.) };
        // (What leaves goes on the way it's said to go, not back.)
        let off = if s.leaving { (-off.0, -off.1) } else { off };
        (Now { look, opacity: if way.is_empty() { 1. } else { here.clamp(0., 1.) }, times: if way == "scale" { 1. - (1. - SMALL) * rest } else { 1. }, off }, more)
    }

    /// Whether one that left is all gone.
    pub fn is_gone(&self, key: &str) -> bool {
        self.all.borrow().get(key).is_none_or(|m| m.here.now <= 0.004 && m.here.to == 0.)
    }

    /// Moves from where it was laid out before to where it is now. `anchor`: the part of the
    /// surface's width and height that stays in its place on the screen as the surface grows.
    /// `held`: under the pointer, there. `onto`: something can be dragged onto it.
    pub fn glide(&self, key: &str, still: bool, anchor: (f32, f32), held: Option<Point<Pixels>>, onto: Option<Told>, child: AnyElement) -> AnyElement {
        // (What's carried is over all the rest.)
        let child = if held.is_some() { gpui::deferred(child).into_any_element() } else { child };
        Glide { held, onto, shifted: self.shifted.clone(), key: key.into(), all: self.all.clone(), around: self.around.clone(), still, anchor, child }.into_any_element()
    }
}

struct Glide {
    key: String,
    all: Rc<RefCell<HashMap<String, Moving>>>,
    around: Rc<Cell<Point<Pixels>>>,
    shifted: Rc<Cell<Point<Pixels>>>,
    still: bool,
    anchor: (f32, f32),
    held: Option<Point<Pixels>>,
    onto: Option<Told>,
    child: AnyElement,
}

impl IntoElement for Glide {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Glide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let room = window.viewport_size();
        // Where it's laid out, without what those around it are moved by now.
        let anchor = point(room.width * self.anchor.0, room.height * self.anchor.1);
        let at = bounds.origin - window.element_offset() - anchor;
        let within = self.around.replace(at);
        let at = at - within;
        let mut off = Point::default();
        let shifted = self.shifted.get();
        if let Some((all, over, drop)) = self.onto.take() {
            all.borrow_mut().push(Onto { key: self.key.clone(), bounds: Bounds::new(bounds.origin - shifted, bounds.size), over, drop });
        }
        if let Some(m) = self.all.borrow_mut().get_mut(&self.key) {
            if let Some(to) = self.held {
                // Let go, it goes from there to its place.
                let by = held(to, bounds, room);
                (m.off, m.laid) = ((Sprung { now: by.x.into(), speed: 0., to: 0. }, Sprung { now: by.y.into(), speed: 0., to: 0. }), Some(at));
            } else if let Some(was) = m.laid.replace(at).filter(|was| *was != at && !self.still) {
                m.off.0.now += f32::from(was.x - at.x);
                m.off.1.now += f32::from(was.y - at.y);
                window.request_animation_frame();
            }
            off = point(gpui::px(m.off.0.now), gpui::px(m.off.1.now));
        }
        self.shifted.set(shifted + off);
        window.with_element_offset(off, |window| self.child.prepaint(window, cx));
        self.shifted.set(shifted);
        self.around.set(within);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

fn items(n: &Node) -> Option<&Arc<Vec<Node>>> {
    match n { Node::Shape(s) => Some(&s.items), Node::Layout { items, .. } => Some(items), _ => None }
}

fn key(n: &Node) -> &str {
    match n { Node::Shape(s) => &s.key, _ => "" }
}

fn all_keys<'a>(nodes: &'a [Node], out: &mut std::collections::HashSet<&'a str>) {
    for n in nodes {
        out.insert(key(n));
        items(n).into_iter().for_each(|i| all_keys(i, out));
    }
}

/// The new view with what's gone from it kept where it was, as long as it takes to leave.
pub fn keep_leaving(old: &[Node], new: &mut Vec<Node>) {
    fn any(nodes: &[Node]) -> bool {
        nodes.iter().any(|n| matches!(n, Node::Shape(s) if s.leaving || !s.word("motion.leave").is_empty()) || items(n).is_some_and(|i| any(i)))
    }
    if !any(old) {
        return;
    }
    let had = new.clone();
    let mut keys = std::collections::HashSet::new();
    all_keys(&had, &mut keys);
    merge(old, new, &keys);
}

fn merge(old: &[Node], new: &mut Vec<Node>, keys: &std::collections::HashSet<&str>) {
    for (i, o) in old.iter().enumerate() {
        if let Node::Shape(s) = o && (s.leaving || !s.word("motion.leave").is_empty()) && !keys.contains(s.key.as_str()) {
            let mut s = s.clone();
            // (It isn't pressed any more.)
            (s.leaving, s.id) = (true, None);
            new.insert(i.min(new.len()), Node::Shape(s));
            continue;
        }
        let Some(within) = items(o) else { continue };
        // Its own box in the new view: by its key, else the one in its place.
        let same = |n: &Node| std::mem::discriminant(n) == std::mem::discriminant(o) && key(n) == key(o);
        let at = if key(o).is_empty() { Some(i).filter(|i| new.get(*i).is_some_and(same)) } else { new.iter().position(same) };
        if let Some(n) = at.map(|at| &mut new[at]) {
            let to = match n { Node::Shape(s) => &mut s.items, Node::Layout { items, .. } => items, _ => continue };
            if !Arc::ptr_eq(within, to) {
                merge(within, Arc::make_mut(to), keys);
            }
        }
    }
}

/// Without those that have left. Whether there were any.
pub fn drop_gone(nodes: &mut Vec<Node>, moving: &Movings) -> bool {
    let had = nodes.len();
    nodes.retain(|n| !matches!(n, Node::Shape(s) if s.leaving && moving.is_gone(&s.key)));
    let mut any = nodes.len() != had;
    for n in nodes.iter_mut() {
        let to = match n { Node::Shape(s) if !s.leaving => &mut s.items, Node::Layout { items, .. } => items, _ => continue };
        fn leaves(nodes: &[Node]) -> bool {
            nodes.iter().any(|n| matches!(n, Node::Shape(s) if s.leaving) || items(n).is_some_and(|i| leaves(i)))
        }
        if leaves(to) {
            any |= drop_gone(Arc::make_mut(to), moving);
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(key: &str, look: Value, within: Vec<Node>) -> Node {
        Node::Shape(Box::new(Shape { is: "box".into(), key: key.into(), look: look.as_object().unwrap().clone(), items: Arc::new(within), ..Default::default() }))
    }

    fn one(n: &Node) -> &Shape {
        let Node::Shape(s) = n else { panic!() };
        s
    }

    fn color(_: &str) -> Option<Rgba> {
        Some(gpui::rgb(0xff0000))
    }

    #[test]
    fn a_value_goes_to_the_new_one() {
        let m = Movings::default();
        let of = |w: f64| shape("a", json!({ "motion.change": "smooth", "width": w }), vec![]);
        m.next();
        assert!(!m.now(one(&of(10.)), 0.016, false, &color).1);
        m.next();
        let (now, more) = m.now(one(&of(100.)), 0.016, false, &color);
        let w = now.look.unwrap()["width"].as_f64().unwrap();
        assert!(more && w > 10. && w < 100., "{w}");
        for _ in 0..120 {
            m.next();
            m.now(one(&of(100.)), 0.016, false, &color);
        }
        let (now, more) = m.now(one(&of(100.)), 0.016, false, &color);
        assert!(now.look.is_none() && !more);
        // Still: there at once.
        m.next();
        assert!(m.now(one(&of(10.)), 0.016, true, &color).0.look.is_none());
    }

    #[test]
    fn what_is_gone_stays_until_it_has_left() {
        let leaves = json!({ "motion.leave": "fade" });
        let of = |keys: &[&str]| vec![shape("", json!({}), keys.iter().map(|k| shape(k, leaves.clone(), vec![])).collect())];
        let keys = |v: &[Node]| one(&v[0]).items.iter().map(|n| (one(n).key.clone(), one(n).leaving)).collect::<Vec<_>>();
        let (old, mut new) = (of(&["a", "b", "c"]), of(&["a", "c"]));
        keep_leaving(&old, &mut new);
        assert_eq!(keys(&new), [("a".into(), false), ("b".into(), true), ("c".into(), false)]);
        let m = Movings::default();
        let draw = |v: &[Node]| {
            m.next();
            one(&v[0]).items.iter().for_each(|n| drop(m.now(one(n), 0.016, false, &color)));
        };
        draw(&new);
        assert!(!drop_gone(&mut new, &m));
        // Another view meanwhile keeps it too, and it's back when it's there again.
        let mut next = of(&["a", "c"]);
        keep_leaving(&new, &mut next);
        assert_eq!(keys(&next).len(), 3);
        let mut back = of(&["a", "b", "c"]);
        keep_leaving(&next, &mut back);
        assert!(keys(&back).iter().all(|k| !k.1));
        for _ in 0..120 {
            draw(&next);
        }
        assert!(drop_gone(&mut next, &m));
        assert_eq!(keys(&next).len(), 2);
    }
}
