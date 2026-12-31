//! What a component's boxes do for the pointer and the keys (`from ui import input`): hover,
//! scroll, drag, a menu, a key, and being carried onto another. What's dragged is drawn under the
//! pointer here, in every frame; the component is only told what happened.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{Bounds, Context, DispatchPhase, Div, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollWheelEvent, Stateful, canvas, point, size};
use serde_json::{Value, json};

use super::ComponentView;
use crate::component_tree::{Node, Shape};
use crate::look::px;

/// The pointer moves this far before it's a drag and no longer a press.
const SLOP: f32 = 4.;

pub struct Hold {
    pub key: String,
    from: Point<Pixels>,
    pub at: Point<Pixels>,
    since: Instant,
    /// Where in the box it was pressed.
    pub within: Point<Pixels>,
    pub carries: Option<String>,
    pub moved: bool,
    over: Option<String>,
}

/// One something can be dragged onto: where it's laid out, and what it tells.
pub struct Onto {
    pub key: String,
    pub bounds: Bounds<Pixels>,
    pub over: Option<String>,
    pub drop: Option<String>,
}

#[derive(Default)]
pub struct Hands {
    pub hold: Option<Hold>,
    /// The press that ended was a drag, so it isn't a click.
    dragged: bool,
    pub onto: Rc<RefCell<Vec<Onto>>>,
    keys: RefCell<Vec<(String, String)>>,
    /// Whether the pointer was on each box with `input.hover`, by its key, as last told.
    over: HashMap<String, bool>,
    /// Moved on while the component was still at the last: told once it's done.
    owed: HashMap<String, Value>,
}

impl Hands {
    pub fn next(&self) {
        self.onto.borrow_mut().clear();
        self.keys.borrow_mut().clear();
    }

    pub fn carried(&self, key: &str) -> Option<Point<Pixels>> {
        self.hold.as_ref().filter(|h| h.moved && h.carries.is_some() && h.key == key).map(|h| h.at - h.within)
    }
}

fn any_keys(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Shape(s) => s.on.keys().any(|k| k.starts_with("key ")) || any_keys(&s.items),
        Node::Layout { items, .. } | Node::Section { items, .. } => any_keys(items),
        _ => false,
    })
}

/// The last box in the drawing there: the innermost.
fn under(onto: &[Onto], at: Point<Pixels>) -> Option<&Onto> {
    onto.iter().rev().find(|o| o.bounds.contains(&at))
}

fn round(v: f32) -> f64 {
    (f64::from(v) * 10.).round() / 10.
}

pub fn is_handled(s: &Shape) -> bool {
    !s.on.is_empty() || !s.menu.is_empty() || s.look.contains_key("input.carry") || !s.word("scroll").is_empty()
}

impl ComponentView {
    #[allow(dead_code)] // (The desktop's.)
    pub fn has_keys(&self) -> bool {
        any_keys(&self.nodes)
    }

    /// Told now, or once the component has done the last of the same: a drag has many a second.
    /// How far it was scrolled adds up.
    fn tell(&mut self, id: &str, v: Value, cx: &mut Context<Self>) {
        if !self.set.contains_key(id) {
            self.send(id, v, cx);
            return;
        }
        let v = match self.hands.owed.remove(id) {
            Some(was) if v.get("done").is_none() && v.get("dy").is_some() => json!({ "dx": was["dx"].as_f64().unwrap_or(0.) + v["dx"].as_f64().unwrap_or(0.), "dy": was["dy"].as_f64().unwrap_or(0.) + v["dy"].as_f64().unwrap_or(0.) }),
            _ => v,
        };
        self.hands.owed.insert(id.into(), v);
    }

    pub(super) fn tell_owed(&mut self, cx: &mut Context<Self>) {
        let ready: Vec<String> = self.hands.owed.keys().filter(|id| !self.set.contains_key(*id)).cloned().collect();
        for id in ready {
            if let Some(v) = self.hands.owed.remove(&id) {
                self.send(&id, v, cx);
            }
        }
    }

    /// A key pressed where the component has the keyboard. Whether it's one of its own.
    #[allow(dead_code)] // (Settings' view has none.)
    pub fn key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let id = self.hands.keys.borrow().iter().rev().find(|k| k.0 == key).map(|k| k.1.clone());
        if let Some(id) = &id {
            self.send(id, Value::Null, cx);
        }
        id.is_some()
    }

    /// Whether the press that just ended was a drag.
    pub(super) fn was_dragged(&self) -> bool {
        self.hands.dragged
    }

    pub(super) fn handed(&self, d: Div, s: &Shape, cx: &mut Context<Self>) -> Stateful<Div> {
        let d = d.id(ElementId::Name(format!("component-hands-{}", s.key).into()));
        self.hands.keys.borrow_mut().extend(s.on.iter().filter_map(|(k, id)| Some((k.strip_prefix("key ")?.to_string(), id.clone()))));
        let d = match s.word("scroll") { "down" => d.overflow_y_scroll(), "across" => d.overflow_x_scroll(), _ => d };
        let on = |what: &str| s.on.get(what).cloned();
        // (gpui's own takes a pointer that was never here to be at the corner, and one that left
        // the window to be where it last was.)
        let d = d.when_some(on("hover"), |d, id| {
            let (me, key) = (cx.entity().downgrade(), s.key.clone());
            d.relative().child(canvas(|_, _, _| {}, move |bounds, _, window, cx| {
                let look = move |window: &gpui::Window, cx: &mut gpui::App| {
                    let over = window.is_window_hovered() && bounds.contains(&window.mouse_position());
                    let _ = me.update(cx, |v, cx| v.hovered(&key, &id, over, cx));
                };
                let moved = look.clone();
                window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved(window, cx);
                    }
                });
                window.defer(cx, move |window, cx| look(window, cx));
            }).absolute().top_0().left_0().size_full())
        });
        let d = d.when_some(on("scroll"), |d, id| {
            d.on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, _, cx| {
                let by = e.delta.pixel_delta(px(20.));
                cx.stop_propagation();
                let k = crate::look::scale();
                this.tell(&id, json!({ "dx": round(-f32::from(by.x) / k), "dy": round(-f32::from(by.y) / k) }), cx);
            }))
        });
        let d = d.when(!s.menu.is_empty(), |d| {
            let menu = s.menu.clone();
            d.on_mouse_down(MouseButton::Right, cx.listener(move |_, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let (ids, me): (Vec<String>, _) = (menu.iter().map(|m| m.0.clone()).collect(), cx.entity().downgrade());
                let entries = menu.iter().enumerate().map(|(i, (id, title))| if id.is_empty() { crate::menu::Entry::line() } else { crate::menu::Entry::new(i as i32, title) }).collect();
                let chosen = Rc::new(move |i: i32, cx: &mut gpui::App| {
                    if let Some(id) = ids.get(i as usize) {
                        let _ = me.update(cx, |v, cx| v.send(id, Value::Null, cx));
                    }
                });
                crate::menu::open(window.window_handle(), Bounds::new(e.position, size(gpui::px(1.), gpui::px(1.))), crate::menu::Place::Below, crate::menu::tidy(entries), chosen, cx);
            }))
        });
        let (drag, carries) = (on("drag"), s.look.get("input.carry").and_then(Value::as_str).map(String::from));
        if drag.is_none() && carries.is_none() {
            return d;
        }
        let (me, key) = (cx.entity(), s.key.clone());
        d.relative().child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
            let (down, of) = (me.clone(), key.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                // (A press anywhere is a new one: what was dragged before says nothing of it.)
                if phase == DispatchPhase::Capture {
                    down.update(cx, |v, _| v.hands.dragged = false);
                }
                if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !bounds.contains(&e.position) {
                    return;
                }
                down.update(cx, |v, _| {
                    // (The innermost hears of it first, and it's that one's.)
                    if v.hands.hold.as_ref().is_some_and(|h| h.since.elapsed() < Duration::from_millis(20)) {
                        return;
                    }
                    v.hands.dragged = false;
                    v.hands.hold = Some(Hold { key: of.clone(), from: e.position, at: e.position, since: Instant::now(), within: e.position - bounds.origin, carries: carries.clone(), moved: false, over: None });
                });
            });
            let said = move |v: &ComponentView, done: bool| {
                let Some(h) = &v.hands.hold else { return Value::Null };
                let part = |at: Pixels, from: Pixels, of: Pixels| (f64::from(f32::from(at - from) / f32::from(of).max(1.)) * 100.).clamp(0., 100.).round();
                let k = crate::look::scale();
                json!({ "dx": round(f32::from(h.at.x - h.from.x) / k), "dy": round(f32::from(h.at.y - h.from.y) / k), "across": part(h.at.x, bounds.left(), bounds.size.width), "down": part(h.at.y, bounds.top(), bounds.size.height), "up": 100. - part(h.at.y, bounds.top(), bounds.size.height), "done": done })
            };
            let (moved, of, tells) = (me.clone(), key.clone(), drag.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || !e.dragging() || moved.read(cx).hands.hold.as_ref().is_none_or(|h| h.key != of) {
                    return;
                }
                moved.update(cx, |v, cx| {
                    let Some(h) = v.hands.hold.as_mut() else { return };
                    h.at = e.position;
                    let far = h.at - h.from;
                    h.moved |= f32::from(far.x).hypot(f32::from(far.y)) > SLOP;
                    if !h.moved {
                        return;
                    }
                    v.hands.dragged = true;
                    if let Some(id) = &tells {
                        let v_ = said(v, false);
                        v.tell(id, v_, cx);
                    }
                    v.carry_over(cx);
                    cx.notify();
                });
            });
            let (up, of, tells) = (me.clone(), key.clone(), drag.clone());
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || up.read(cx).hands.hold.as_ref().is_none_or(|h| h.key != of) {
                    return;
                }
                up.update(cx, |v, cx| {
                    // (A press at one place is all of a slider's gesture too.)
                    if let Some(id) = &tells {
                        let v_ = said(v, true);
                        v.tell(id, v_, cx);
                    }
                    let Some(h) = v.hands.hold.take() else { return };
                    if let Some(item) = h.carries.filter(|_| h.moved) {
                        let id = under(&v.hands.onto.borrow(), h.at).and_then(|o| o.drop.clone());
                        if let Some(id) = id {
                            v.tell(&id, json!({ "item": item }), cx);
                        }
                    }
                    cx.notify();
                });
            });
        }).absolute().top_0().left_0().size_full())
    }

    /// Told as it changes, and once as the box appears: what it opened may have been left open.
    /// Not while something is held: a drag may leave the box.
    fn hovered(&mut self, key: &str, id: &str, over: bool, cx: &mut Context<Self>) {
        if self.trial.is_some() || self.hands.hold.is_some() || self.hands.over.get(key) == Some(&over) {
            return;
        }
        self.hands.over.insert(key.into(), over);
        self.tell(id, json!({ "on": over }), cx);
    }

    /// What's carried has come onto another box: that one is told, once.
    fn carry_over(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.hands.hold.as_mut() else { return };
        let Some(item) = h.carries.clone() else { return };
        let now = under(&self.hands.onto.borrow(), h.at).map(|o| (o.key.clone(), o.over.clone()));
        let was = std::mem::replace(&mut h.over, now.as_ref().map(|n| n.0.clone()));
        // (Its own place isn't another's.)
        if let Some((key, Some(id))) = now && key != h.key && was.as_ref() != Some(&key) {
            self.tell(&id, json!({ "item": item }), cx);
        }
    }
}

/// How far to draw something from where it's laid out, so that it's at `to` and stays in the window.
pub fn held(to: Point<Pixels>, bounds: Bounds<Pixels>, room: gpui::Size<Pixels>) -> Point<Pixels> {
    let within = |v: Pixels, size: Pixels, room: Pixels| v.min(room - size).max(gpui::px(0.));
    point(within(to.x, bounds.size.width, room.width), within(to.y, bounds.size.height, room.height)) - bounds.origin
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(gpui::px(x), gpui::px(y))
    }

    #[test]
    fn what_is_carried_stays_in_the_window() {
        let b = Bounds::new(at(50., 10.), size(gpui::px(40.), gpui::px(40.)));
        let room = size(gpui::px(300.), gpui::px(60.));
        assert_eq!(held(at(100., 12.), b, room), at(50., 2.));
        assert_eq!(held(at(290., -30.), b, room), at(210., -10.));
    }

    #[test]
    fn the_innermost_box_is_under_the_pointer() {
        let one = |key: &str, x: f32, w: f32| Onto { key: key.into(), bounds: Bounds::new(at(x, 0.), size(gpui::px(w), gpui::px(10.))), over: None, drop: None };
        let all = [one("all", 0., 100.), one("a", 0., 20.), one("b", 20., 20.)];
        assert_eq!(under(&all, at(25., 5.)).map(|o| o.key.as_str()), Some("b"));
        assert_eq!(under(&all, at(60., 5.)).map(|o| o.key.as_str()), Some("all"));
        assert!(under(&all, at(60., 50.)).is_none());
    }
}
