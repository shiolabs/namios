//! Animated list layout: when items change, the others spring from their old positions to
//! the new ones. gpui lays each item out at its final place; it is drawn offset and the offset
//! springs to zero. `Places` is the per-list state (call `begin` each frame); wrap each item,
//! not the container, in `moving`: positions are measured from the first item.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{AnyElement, App, Bounds, Element, ElementId, EntityId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, SharedString, Window, point};

use crate::motion::{self, Sprung};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How {
    Moves,
    Fades,
    Still,
}

impl How {
    pub fn now(cx: &App) -> How {
        if cx.reduce_motion() {
            How::Still
        } else if motion::reduced() {
            How::Fades
        } else {
            How::Moves
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Item {
    /// Relative to the first item's top.
    y: f32,
    off: Sprung,
    shown: f32,
    was: f32,
    seen: u64,
}

#[derive(Clone, Debug)]
struct Going {
    key: SharedString,
    /// Relative to the first item's top.
    y: f32,
    out: f32,
}

pub const ASIDE: f32 = 8.;

#[derive(Default)]
pub struct Places {
    items: HashMap<SharedString, Item>,
    frame: u64,
    top: Option<f32>,
    /// Relative to `top`.
    bottom: Option<f32>,
    tall: Option<Sprung>,
    going: Vec<Going>,
    how: Option<How>,
    last: Option<Instant>,
}

impl Places {
    pub fn new() -> Rc<RefCell<Places>> {
        Rc::new(RefCell::new(Places::default()))
    }

    /// Drops items not drawn last frame. Returns whether anything is still moving.
    pub fn begin_by(&mut self, dt: f32, how: How) -> bool {
        // Skip if nothing was laid out since the last begin (e.g. drawn twice in a row).
        if self.top.is_some() || self.frame == 0 {
            let last = self.frame;
            self.items.retain(|_, item| item.seen == last);
            self.frame += 1;
        }
        self.top = None;
        self.how = Some(how);
        let fade = motion::ms(motion::FADE_IN).as_secs_f32().max(0.001);
        let mut moving = false;
        if let Some(bottom) = self.bottom.take() {
            self.tall.get_or_insert(Sprung::at(bottom)).aim(bottom);
        }
        if let Some(tall) = self.tall.as_mut() {
            if how == How::Moves {
                moving |= tall.step(motion::OPEN, dt);
            } else {
                tall.snap();
            }
        }
        let leave = motion::ms(motion::LEAVE).as_secs_f32().max(0.001);
        if how == How::Still {
            self.going.clear();
        }
        for going in self.going.iter_mut() {
            going.out += dt / leave;
        }
        self.going.retain(|g| g.out < 1.);
        moving |= !self.going.is_empty();
        for item in self.items.values_mut() {
            if how == How::Still {
                item.off.snap();
                item.shown = 1.;
            }
            moving |= item.off.step(motion::OPEN, dt);
            if item.shown < 1. {
                item.shown = (item.shown + dt / fade).min(1.);
                moving = true;
            }
            item.was = item.y + item.off.now;
        }
        moving
    }

    pub fn begin(&mut self, how: How) -> bool {
        let now = Instant::now();
        let dt = self.last.map_or(0., |l| (now - l).as_secs_f32().min(0.05));
        self.last = Some(now);
        self.begin_by(dt, how)
    }

    /// The next items count as new; items already animating out continue.
    pub fn empty(&mut self, tall: f32) {
        self.items.clear();
        self.bottom = None;
        let sprung = self.tall.get_or_insert(Sprung::at(tall));
        sprung.aim(tall);
        if self.how != Some(How::Moves) {
            sprung.snap();
        }
    }

    /// `None`: use the natural height.
    pub fn height(&self) -> Option<f32> {
        self.tall.filter(|_| self.how == Some(How::Moves)).map(|t| t.now)
    }

    /// Returns whether it was present and will animate.
    pub fn gone(&mut self, key: &SharedString) -> bool {
        let Some(item) = self.items.get(key).filter(|_| self.how.is_some_and(|h| h != How::Still)) else { return false };
        let y = item.was;
        self.items.remove(key);
        self.going.retain(|g| &g.key != key);
        self.going.push(Going { key: key.clone(), y, out: 0. });
        true
    }

    /// (key, y relative to the first item's top, sideways offset, opacity).
    pub fn going(&self) -> impl Iterator<Item = (&SharedString, f32, f32, f32)> + '_ {
        let fades = self.how == Some(How::Fades);
        self.going.iter().map(move |g| {
            let out = motion::ease_out()(g.out);
            (&g.key, g.y, if fades { 0. } else { ASIDE * out }, 1. - out)
        })
    }

    /// `bottom` in window coordinates.
    pub fn reaches(&mut self, bottom: f32) {
        if let Some(top) = self.top {
            self.bottom = Some(self.bottom.map_or(bottom - top, |b| b.max(bottom - top)));
        }
    }

    pub fn resized(&self) -> bool {
        match (self.bottom, self.tall) {
            (Some(bottom), Some(tall)) => self.how == Some(How::Moves) && (bottom - tall.to).abs() > 0.5,
            _ => false,
        }
    }

    /// `y` in window coordinates, items in order. Returns (draw offset, opacity, started moving).
    pub fn laid_out(&mut self, key: &SharedString, y: f32, from: Option<&SharedString>) -> (f32, f32, bool) {
        let top = *self.top.get_or_insert(y);
        let y = y - top;
        let how = self.how.unwrap_or(How::Still);
        let first = self.frame <= 1;
        let frame = self.frame;
        let from = from.and_then(|f| self.items.get(f)).filter(|f| f.seen + 1 >= frame).map(|f| f.was);
        let mut started = false;
        let item = self.items.entry(key.clone()).or_insert_with(|| {
            let mut item = Item { y, off: Sprung::at(0.), shown: 1., was: y, seen: frame };
            if !first && how != How::Still {
                match (how, from) {
                    (How::Moves, Some(was)) => {
                        item.off = Sprung::at(was - y);
                        item.shown = 0.;
                    }
                    _ => item.shown = 0.,
                }
                started = true;
            }
            item
        });
        if (item.y - y).abs() > 0.5 {
            match how {
                // Retarget from the current position, keeping velocity.
                How::Moves => item.off.now += item.y - y,
                How::Fades => item.shown = 0.,
                How::Still => {}
            }
            item.y = y;
            started = how != How::Still;
        }
        item.off.aim(0.);
        item.seen = frame;
        (item.off.now, motion::ease_out()(item.shown), started)
    }
}

/// `from`: for a new item, the item it emerges from.
pub fn moving(key: impl Into<SharedString>, from: Option<SharedString>, places: &Rc<RefCell<Places>>, child: impl IntoElement) -> Moving {
    Moving { key: key.into(), from, places: places.clone(), child: Some(child.into_any_element()), view: None }
}

pub struct Moving {
    key: SharedString,
    from: Option<SharedString>,
    places: Rc<RefCell<Places>>,
    child: Option<AnyElement>,
    view: Option<EntityId>,
}

impl IntoElement for Moving {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Moving {
    type RequestLayoutState = AnyElement;
    type PrepaintState = f32;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, AnyElement) {
        self.view = Some(window.current_view());
        let mut child = self.child.take().expect("laid out once");
        (child.request_layout(window, cx), child)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, child: &mut AnyElement, window: &mut Window, cx: &mut App) -> f32 {
        let (off, shown, started) = {
            let mut places = self.places.borrow_mut();
            let laid = places.laid_out(&self.key, f32::from(bounds.origin.y), self.from.as_ref());
            places.reaches(f32::from(bounds.origin.y + bounds.size.height));
            laid
        };
        if let Some(view) = self.view.filter(|_| started) {
            window.on_next_frame(move |_, cx| cx.notify(view));
        }
        window.with_element_offset(point(gpui::px(0.), gpui::px(off)), |window| child.prepaint(window, cx));
        shown
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, child: &mut AnyElement, shown: &mut f32, window: &mut Window, cx: &mut App) {
        window.with_element_opacity(Some(*shown), |window| child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> SharedString {
        SharedString::from(k.to_string())
    }

    fn frame(places: &mut Places, dt: f32, how: How, items: &[(&str, f32, Option<&str>)]) -> Vec<f32> {
        places.begin_by(dt, how);
        items
            .iter()
            .map(|(k, y, from)| {
                let off = places.laid_out(&key(k), 100. + y, from.map(key).as_ref()).0;
                places.reaches(100. + y + 80.);
                off
            })
            .collect()
    }

    #[test]
    fn the_first_frame_is_where_it_is() {
        let mut p = Places::default();
        assert_eq!(frame(&mut p, 0., How::Moves, &[("a", 0., None), ("b", 80., None)]), [0., 0.]);
    }

    #[test]
    fn one_gone_the_others_come_up_from_where_they_were() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Moves, &[("a", 0., None), ("b", 80., None), ("c", 160., None)]);
        let off = frame(&mut p, 0.016, How::Moves, &[("b", 0., None), ("c", 80., None)]);
        assert_eq!(off, [80., 80.]);
        let mut last = 80.;
        for _ in 0..60 {
            let off = frame(&mut p, 0.016, How::Moves, &[("b", 0., None), ("c", 80., None)]);
            assert!(off[0] <= last && off[0] >= 0.);
            last = off[0];
        }
        assert_eq!(last, 0.);
    }

    #[test]
    fn changed_again_on_the_way_it_turns_where_it_is() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Moves, &[("a", 0., None), ("b", 80., None)]);
        frame(&mut p, 0.016, How::Moves, &[("b", 0., None)]);
        let mid = frame(&mut p, 0.05, How::Moves, &[("b", 0., None)])[0];
        assert!(mid > 0. && mid < 80.);
        let off = frame(&mut p, 0.016, How::Moves, &[("n", 0., None), ("b", 80., None)]);
        assert_eq!(off[0], 0.);
        let drawn = 80. + off[1];
        assert!(drawn > 0. && drawn <= mid, "{off:?} from {mid}");
    }

    #[test]
    fn new_ones_fade_in_or_come_out_of_what_they_came_from() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Moves, &[("stack", 0., None), ("other", 100., None)]);
        p.begin_by(0.016, How::Moves);
        let (top, _, _) = p.laid_out(&key("header"), 100., None);
        let (first, _, _) = p.laid_out(&key("first"), 230., Some(&key("stack")));
        let (_, shown, started) = p.laid_out(&key("second"), 330., None);
        assert_eq!(top, 0.);
        assert_eq!(first, -130.);
        assert!(started && shown == 0.);
    }

    #[test]
    fn drawn_twice_before_its_laid_out_nothings_forgotten() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Moves, &[("a", 0., None), ("b", 80., None)]);
        p.begin_by(0.016, How::Moves);
        assert_eq!(frame(&mut p, 0.016, How::Moves, &[("a", 0., None), ("b", 80., None)]), [0., 0.]);
    }

    #[test]
    fn scrolled_its_all_the_same() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Moves, &[("a", 0., None), ("b", 80., None)]);
        p.begin_by(0.016, How::Moves);
        assert_eq!(p.laid_out(&key("a"), 60., None).0, 0.);
        assert_eq!(p.laid_out(&key("b"), 140., None).0, 0.);
    }

    #[test]
    fn reduce_motion_fades_and_animations_off_is_still() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Fades, &[("a", 0., None), ("b", 80., None)]);
        p.begin_by(0.016, How::Fades);
        let (off, shown, _) = p.laid_out(&key("b"), 100., None);
        assert_eq!((off, shown), (0., 0.));
        for _ in 0..20 {
            p.begin_by(0.016, How::Fades);
            p.laid_out(&key("b"), 100., None);
        }
        p.begin_by(0.016, How::Fades);
        assert_eq!(p.laid_out(&key("b"), 100., None).1, 1.);

        let mut p = Places::default();
        frame(&mut p, 0., How::Still, &[("a", 0., None), ("b", 80., None)]);
        p.begin_by(0.016, How::Still);
        assert_eq!(p.laid_out(&key("b"), 100., None), (0., 1., false));
        assert_eq!(p.laid_out(&key("new"), 180., None), (0., 1., false));
    }

    #[test]
    fn what_holds_them_follows_on_the_same_spring() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Moves, &[("a", 0., None), ("b", 80., None), ("c", 160., None)]);
        frame(&mut p, 0.016, How::Moves, &[("a", 0., None), ("b", 80., None), ("c", 160., None)]);
        assert_eq!(p.height(), Some(240.));
        frame(&mut p, 0.016, How::Moves, &[("b", 0., None), ("c", 80., None)]);
        assert!(p.resized());
        assert_eq!(p.height(), Some(240.));
        let mut last = 240.;
        for _ in 0..60 {
            let off = frame(&mut p, 0.016, How::Moves, &[("b", 0., None), ("c", 80., None)]);
            let tall = p.height().unwrap();
            assert!(tall <= last && tall >= 160.);
            assert!((tall - (160. + off[1])).abs() < 1., "{tall} {off:?}");
            last = tall;
        }
        assert_eq!(last, 160.);
        assert!(!p.resized());
        p.begin_by(0.016, How::Moves);
        p.empty(132.);
        assert_eq!(p.height(), Some(160.));
        p.begin_by(0.016, How::Moves);
        assert!(p.height().unwrap() < 160.);
    }

    #[test]
    fn with_reduce_motion_or_animations_off_its_as_tall_as_it_is() {
        for how in [How::Fades, How::Still] {
            let mut p = Places::default();
            frame(&mut p, 0., how, &[("a", 0., None), ("b", 80., None)]);
            frame(&mut p, 0.016, how, &[("b", 0., None)]);
            assert_eq!(p.height(), None);
            assert!(!p.resized());
        }
    }

    #[test]
    fn one_gone_goes_out_from_where_it_was_drawn() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Moves, &[("a", 0., None), ("b", 80., None), ("c", 160., None)]);
        frame(&mut p, 0.016, How::Moves, &[("b", 0., None), ("c", 80., None)]);
        p.begin_by(0.05, How::Moves);
        assert!(p.gone(&key("b")));
        let drawn: Vec<_> = p.going().map(|(k, y, aside, shown)| (k.to_string(), y, aside, shown)).collect();
        assert_eq!(drawn.len(), 1);
        let (ref k, y, aside, shown) = drawn[0];
        assert!(k == "b" && y > 0. && y < 80. && aside == 0. && shown == 1., "{drawn:?}");
        let (mut was_aside, mut was_shown) = (0., 1.);
        for _ in 0..8 {
            p.begin_by(0.016, How::Moves);
            p.laid_out(&key("c"), 100., None);
            if let Some((_, _, aside, shown)) = p.going().next() {
                assert!(aside > was_aside && aside <= ASIDE && shown < was_shown);
                (was_aside, was_shown) = (aside, shown);
            }
        }
        p.begin_by(0.03, How::Moves);
        assert_eq!(p.going().count(), 0);
        assert!(!p.gone(&key("never")));
    }

    #[test]
    fn gone_with_reduce_motion_it_only_fades_and_with_animations_off_its_just_gone() {
        let mut p = Places::default();
        frame(&mut p, 0., How::Fades, &[("a", 0., None), ("b", 80., None)]);
        p.begin_by(0.016, How::Fades);
        assert!(p.gone(&key("b")));
        p.begin_by(0.05, How::Fades);
        let (_, y, aside, shown) = p.going().next().unwrap();
        assert!(y == 80. && aside == 0. && shown < 1. && shown > 0.);

        let mut p = Places::default();
        frame(&mut p, 0., How::Still, &[("a", 0., None), ("b", 80., None)]);
        p.begin_by(0.016, How::Still);
        assert!(!p.gone(&key("b")));
        assert_eq!(p.going().count(), 0);
    }
}
