//! Edit Controls, in place: Control Center's tiles are dragged to where they should be, resized at
//! a corner and taken out, and beside it are the ones that can be added, as they'll look. What's
//! dragged is where the pointer has it; the others move out of its way at once, so what's seen is
//! what letting go leaves. Each change is in the person's file at once.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, Context, FontWeight, KeyDownEvent, MouseButton, Pixels, Point, Window, canvas, div, rgb};

use super::{CC_PADDING, Controls, EDGE, GAP, HEAD, INSET, LARGE_TILE, LINE, LINE_GAP, MARGIN, SET_HERE, SMALL_TILE, Stands, Tile, WIDTH, What, bands_of, standing};
use crate::control_tiles::{self as tiles, Band, Cell as Stood, OURS, Size, high};
use crate::icons::glyph;
use crate::look::{Press as _, Stop as _, color, module, px, text};
use crate::motion::{self, Sprung};
use crate::surface;
use crate::tip::Tip as _;

// (The panel's own edge is inside its width.)
const WIDE: f32 = WIDTH - 2. * CC_PADDING - 2. * EDGE;
const HALF: f32 = (WIDE - GAP) / 2.;
/// A press becomes a drag.
const SLACK: f32 = 4.;
/// Nearer the edge than this, what's under it scrolls along.
const SCROLLS: f32 = 40.;
const BADGE: f32 = 22.;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn middle(self) -> (f32, f32) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }

    fn of(b: Bounds<Pixels>) -> Rect {
        let k = crate::look::scale();
        Rect { x: f32::from(b.origin.x) / k, y: f32::from(b.origin.y) / k, w: f32::from(b.size.width) / k, h: f32::from(b.size.height) / k }
    }

    fn has(self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }
}

struct Held {
    name: String,
    /// The pointer, in the window, and where in the tile it took hold.
    now: (f32, f32),
    start: (f32, f32),
    grab: (f32, f32),
    moved: bool,
    /// The size it's drawn at while held.
    size: (f32, f32),
    track: (motion::Track, motion::Track),
    /// At its corner: its size follows the pointer.
    resizes: Option<(f32, f32)>,
    /// The list before, for Escape.
    before: Vec<tiles::Tile>,
}

#[derive(Default)]
pub(super) struct Edit {
    held: Option<Held>,
    /// Where each is now, on its way to where it stands: x, y and width.
    at: HashMap<String, [Sprung; 3]>,
    /// One that was just let go moves over the others.
    dropped: Option<String>,
    frame: Option<Instant>,
    /// The cards' origin, the part of them that's seen, and what's beside it.
    area: Rc<Cell<Bounds<Pixels>>>,
    gallery: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The two panels, which are all of the window that takes the pointer.
    panels: Rc<Cell<[Bounds<Pixels>; 2]>>,
}

/// Where each stands, what three connections share, and how high it all is.
#[derive(Default, Debug, PartialEq)]
pub(super) struct Places {
    at: HashMap<String, Rect>,
    shared: Vec<Rect>,
    height: f32,
}

pub(super) fn places(all: &[Stands], height: &dyn Fn(&Stands) -> f32) -> Places {
    let mut out = Places::default();
    let mut y = 0.;
    for band in bands_of(all) {
        match band {
            Band::Wide(i) => {
                let h = height(&all[i]);
                out.at.insert(all[i].name.clone(), Rect { x: 0., y, w: WIDE, h });
                y += h + GAP;
            }
            Band::Columns(columns) => {
                let most = high(&columns[0]).max(high(&columns[1]));
                let three = columns.iter().flatten().any(|c| matches!(c, Stood::Shared(_)));
                for (cells, x) in columns.iter().zip([0., HALF + GAP]) {
                    let mut down = y;
                    for cell in cells {
                        match cell {
                            Stood::One(i) => {
                                let h = if three && cells.len() == 1 && high(cells) < most { LARGE_TILE } else { SMALL_TILE };
                                out.at.insert(all[*i].name.clone(), Rect { x, y: down, w: HALF, h });
                                down += h + GAP;
                            }
                            Stood::Shared(lines) => {
                                out.shared.push(Rect { x, y: down, w: HALF, h: LARGE_TILE });
                                let inside = INSET + EDGE;
                                for (n, i) in lines.iter().enumerate() {
                                    out.at.insert(all[*i].name.clone(), Rect { x: x + inside, y: down + inside + n as f32 * (LINE + LINE_GAP), w: HALF - 2. * inside, h: LINE });
                                }
                                down += LARGE_TILE + GAP;
                            }
                        }
                    }
                }
                y += most as f32 * (SMALL_TILE + GAP);
            }
        }
    }
    out.height = (y - GAP).max(0.);
    out
}

/// The list with `name` where its middle would be nearest `to`. The one it's in now wins a near
/// tie, so the others don't go back and forth under a resting pointer.
pub(super) fn nearest(list: &[tiles::Tile], name: &str, to: (f32, f32), stand: &dyn Fn(&[tiles::Tile]) -> Vec<Stands>, height: &dyn Fn(&Stands) -> f32) -> Vec<tiles::Tile> {
    let far = |list: &[tiles::Tile]| places(&stand(list), height).at.get(name).map_or(f32::MAX, |r| (r.middle().0 - to.0).hypot(r.middle().1 - to.1));
    let others: Vec<String> = stand(list).into_iter().map(|t| t.name).filter(|n| n != name).collect();
    let mut best = (list.to_vec(), if list.iter().any(|t| t.name == name) { far(list) - 8. } else { f32::INFINITY });
    for before in others.iter().map(|n| Some(n.as_str())).chain([None]) {
        let with = tiles::placed(list, name, before);
        let d = far(&with);
        if d < best.1 {
            best = (with, d);
        }
    }
    best.0
}

/// The size nearest to one that's pulled at.
pub(super) fn size_near(sizes: &[Size], wide: f32, tall: f32) -> Option<Size> {
    let of = |s: &Size| match s {
        Size::Small => (HALF, SMALL_TILE),
        Size::Medium => (WIDE, SMALL_TILE),
        Size::Large => (WIDE, LARGE_TILE),
    };
    sizes.iter().copied().min_by(|a, b| {
        let d = |s| (of(s).0 - wide).hypot(of(s).1 - tall);
        d(a).total_cmp(&d(b))
    })
}

/// Those that come and go by themselves: while they're arranged they're there, saying when.
fn comes_and_goes(t: &Stands) -> Option<(&'static str, &'static str, &'static str)> {
    match t.what {
        What::Ours(Tile::AirPods) => Some(("airpods-pro", "AirPods", "While connected")),
        What::Ours(Tile::Media) => Some(("music", "Now Playing", "While something plays")),
        _ => None,
    }
}

impl Controls {
    /// Everything there can be on this computer, in a list: the placeholders too.
    fn stand(&self, list: &[tiles::Tile]) -> Vec<Stands> {
        standing(&self.now, true, true, &super::Wanted { tiles: list.to_vec(), ..self.wanted.clone() })
    }

    fn sizes_of(&self, name: &str) -> &'static [Size] {
        match tiles::ours_of(name) {
            Some(o) => o.sizes,
            None => &[Size::Small, Size::Medium, Size::Large],
        }
    }

    fn first_size(&self, name: &str) -> Size {
        self.wanted.components.iter().find(|(id, _)| id == name).map_or(Size::Small, |c| c.1)
    }

    fn height_of(&self, t: &Stands) -> f32 {
        match t.size {
            Size::Small => SMALL_TILE,
            Size::Large => LARGE_TILE,
            Size::Medium if comes_and_goes(t).is_some() && !self.there(t) => SMALL_TILE,
            Size::Medium => self.heights.borrow().get(&t.name).copied().unwrap_or(SMALL_TILE),
        }
    }

    /// AirPods connected, something playing.
    fn there(&self, t: &Stands) -> bool {
        match t.what {
            What::Ours(Tile::AirPods) => self.pods_there.get(),
            What::Ours(Tile::Media) => self.playing.is_some(),
            _ => true,
        }
    }

    pub(super) fn begin_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = Some(Edit::default());
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        self.tall = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Escape: what's held goes back, else it's over.
    pub(super) fn escape_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(held) = self.edit.as_mut().and_then(|e| e.held.take()) {
            self.wanted.tiles = held.before;
            cx.notify();
        } else {
            self.end_edit(window, cx);
        }
    }

    fn keep_tiles(&mut self, list: Vec<tiles::Tile>, cx: &mut Context<Self>) {
        let said = tiles::written(&list);
        if said.is_null() {
            crate::settings::unset(&["namios", "controls"]);
        } else {
            crate::settings::set(&["namios", "controls"], said);
        }
        self.wanted.tiles = list;
        self.set_at = Some(Instant::now());
        cx.notify();
    }

    /// Arranged here a moment ago, so what the settings say may be from before.
    pub(super) fn arranged_just_now(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e.held.is_some()) || self.edit.is_some() && self.set_at.is_some_and(|at| at.elapsed() < SET_HERE)
    }

    fn take_out(&mut self, name: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.wanted.components.iter().map(|c| c.0.clone()).collect();
        let list = self.without(name, &ids);
        self.keep_tiles(list, cx);
    }

    /// One that only the line for every component has there is out once the others have lines.
    fn without(&self, name: &str, ids: &[String]) -> Vec<tiles::Tile> {
        let list = if self.wanted.tiles.iter().any(|t| t.name == name) && !ids.iter().any(|i| i == name) { self.wanted.tiles.clone() } else { tiles::named(&self.wanted.tiles, ids) };
        tiles::without(&list, name)
    }

    fn add(&mut self, name: &str, cx: &mut Context<Self>) {
        let list = tiles::placed(&self.wanted.tiles, name, None);
        // (It comes from where it stood beside the others.)
        if let Some(e) = &mut self.edit {
            let from = e.gallery.borrow().get(name).copied();
            if let Some(from) = from {
                let (r, o) = (Rect::of(from), Rect::of(e.area.get()));
                e.at.insert(name.into(), [Sprung::at(r.x - o.x), Sprung::at(r.y - o.y), Sprung::at(r.w)]);
                e.dropped = Some(name.into());
            }
        }
        self.keep_tiles(list, cx);
        self.main_scroll.scroll_to_bottom();
    }

    fn resize(&mut self, name: &str, size: Size, cx: &mut Context<Self>) {
        let first = self.first_size(name);
        // (One that had no line of its own gets one where it is.)
        let list = if self.wanted.tiles.iter().any(|t| t.name == name) { self.wanted.tiles.clone() } else { tiles::named(&self.wanted.tiles, &self.wanted.components.iter().map(|c| c.0.clone()).collect::<Vec<_>>()) };
        let list = tiles::sized(&list, name, size, first);
        if list != self.wanted.tiles {
            self.wanted.tiles = list;
            cx.notify();
        }
    }

    fn next_size(&mut self, t: &Stands, cx: &mut Context<Self>) {
        let sizes = self.sizes_of(&t.name);
        let next = sizes[(sizes.iter().position(|s| *s == t.size).unwrap_or(0) + 1) % sizes.len()];
        self.resize(&t.name, next, cx);
        self.keep_tiles(self.wanted.tiles.clone(), cx);
    }

    fn take_hold(&mut self, name: &str, rect: Rect, resizes: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let now = pointer(at);
        let before = self.wanted.tiles.clone();
        let Some(e) = &mut self.edit else { return };
        e.held = Some(Held {
            name: name.into(),
            now,
            start: now,
            grab: (now.0 - rect.x, now.1 - rect.y),
            moved: false,
            size: (rect.w, rect.h),
            track: (motion::Track::along(now.0, rect.x), motion::Track::along(now.1, rect.y)),
            resizes: resizes.then_some((rect.w, rect.h)),
            before,
        });
        cx.notify();
    }

    /// The pointer moved: what's held follows, and the others make room.
    pub(super) fn drag_tile(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_to(pointer(at), cx);
    }

    fn drag_to(&mut self, now: (f32, f32), cx: &mut Context<Self>) {
        let Some(e) = &mut self.edit else { return };
        let area = Rect::of(e.area.get());
        let Some(h) = &mut e.held else { return };
        h.now = now;
        h.track.0.moved(now.0, 0.);
        h.track.1.moved(now.1, 0.);
        h.moved |= (now.0 - h.start.0).hypot(now.1 - h.start.1) > SLACK;
        if !h.moved {
            return;
        }
        let name = h.name.clone();
        if let Some((w, tall)) = h.resizes {
            // A tile at the right has its corner at its left.
            let right = h.start.0 - h.grab.0 > area.x + HALF / 2.;
            let wide = w + (now.0 - h.start.0) * if right { -1. } else { 1. };
            let tall = tall + now.1 - h.start.1;
            if let Some(size) = size_near(self.sizes_of(&name), wide, tall) {
                self.resize(&name, size, cx);
            }
            cx.notify();
            return;
        }
        let stands = self.stand(&tiles::placed(&self.wanted.tiles, &name, None)).into_iter().find(|t| t.name == name);
        let Some(t) = stands else { return };
        let size = (if t.size == Size::Small { HALF } else { WIDE }, self.height_of(&t));
        let Some(h) = self.edit.as_mut().and_then(|e| e.held.as_mut()) else { return };
        // Held by the same part of it, though a line taken out of three is a tile of its own.
        h.grab = (h.grab.0 * size.0 / h.size.0, h.grab.1 * size.1 / h.size.1);
        h.size = size;
        let middle = (now.0 - h.grab.0 + size.0 / 2. - area.x, now.1 - h.grab.1 + size.1 / 2. - area.y);
        let list = if self.over_panel(now) {
            nearest(&self.wanted.tiles, &name, middle, &|l| self.stand(l), &|t| self.height_of(t))
        } else {
            let ids: Vec<String> = self.wanted.components.iter().map(|c| c.0.clone()).collect();
            self.without(&name, &ids)
        };
        self.wanted.tiles = list;
        cx.notify();
    }

    fn over_panel(&self, p: (f32, f32)) -> bool {
        let left = (self.screen_width - self.right) / crate::look::scale() - WIDTH;
        p.0 > left - 20. && p.0 < left + WIDTH + 20.
    }

    pub(super) fn drop_tile(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &mut self.edit else { return };
        let Some(h) = e.held.take() else { return };
        if !h.moved {
            // A press on its corner: the next size.
            if h.resizes.is_some() && let Some(t) = self.stand(&self.wanted.tiles).into_iter().find(|t| t.name == h.name) {
                self.next_size(&t, cx);
            }
            cx.notify();
            return;
        }
        if h.resizes.is_none() {
            // From the hand, at its speed.
            let area = Rect::of(e.area.get());
            let (x, y) = (h.now.0 - h.grab.0 - area.x, h.now.1 - h.grab.1 - area.y);
            let mut at = [Sprung::at(x), Sprung::at(y), Sprung::at(h.size.0)];
            at[0].throw(x, h.track.0.speed(), x);
            at[1].throw(y, h.track.1.speed(), y);
            e.at.insert(h.name.clone(), at);
            e.dropped = Some(h.name);
        }
        if self.wanted.tiles != h.before {
            self.keep_tiles(self.wanted.tiles.clone(), cx);
        }
        cx.notify();
    }

    /// Springs on, and the cards scrolled while something is held at their edge. Whether any moves.
    fn step_edit(&mut self, places: &Places, cx: &mut Context<Self>) -> bool {
        let still = !motion::moves(cx);
        let port = Rect::of(self.main_scroll.bounds());
        let scroll = self.main_scroll.clone();
        let Some(e) = &mut self.edit else { return false };
        let t = Instant::now();
        let dt = e.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
        e.frame = Some(t);
        let (mut moving, mut scrolled) = (false, None);
        e.at.retain(|name, _| places.at.contains_key(name));
        for (name, r) in &places.at {
            let at = e.at.entry(name.clone()).or_insert([Sprung::at(r.x), Sprung::at(r.y), Sprung::at(r.w)]);
            let spring = if e.dropped.as_ref() == Some(name) { motion::THROWN } else { motion::OPEN };
            for (s, to) in at.iter_mut().zip([r.x, r.y, r.w]) {
                s.aim(to);
                if still { s.snap() } else { moving |= s.step(spring, dt) }
            }
        }
        if e.dropped.as_ref().is_some_and(|n| e.at.get(n).is_none_or(|a| a.iter().all(Sprung::settled))) {
            e.dropped = None;
        }
        if let Some(h) = e.held.as_ref().filter(|h| h.moved && h.resizes.is_none()) {
            let (top, bottom) = (port.y + SCROLLS - h.now.1, h.now.1 - (port.y + port.h - SCROLLS));
            let by = if top > 0. { top.min(SCROLLS) } else if bottom > 0. { -bottom.min(SCROLLS) } else { 0. };
            let (was, most) = (scroll.offset(), scroll.max_offset().y);
            let to = (was.y + px(by * 12. * dt)).clamp(-most, gpui::px(0.));
            if by != 0. && to != was.y {
                scroll.set_offset(gpui::point(was.x, to));
                moving = true;
                scrolled = Some(h.now);
            }
        }
        // What's under a pointer at rest is another place now.
        if let Some(at) = scrolled {
            self.drag_to(at, cx);
        }
        moving
    }

    /// As it stands, and nothing in it can be pressed.
    fn face(&self, t: &Stands, line: bool, cx: &mut Context<Self>) -> AnyElement {
        crate::look::no_stops(|| self.sits(t, line, cx)).into_any_element()
    }

    fn sits(&self, t: &Stands, line: bool, cx: &mut Context<Self>) -> AnyElement {
        let sits = match (comes_and_goes(t).filter(|_| !self.there(t)), &t.what) {
            (Some((icon, title, said)), _) => module()
                .h(px(SMALL_TILE))
                .justify_center()
                .child(crate::component_view::tile::line(&crate::component_view::tile::Line { key: &t.name, icon, title, said, on: None }, |k| k))
                .into_any_element(),
            (None, What::Ours(tile)) if line => self.tile_line(*tile, cx),
            // (As high as what's in it, which is where its height comes from.)
            _ => self.module_of(t, cx).when(t.size != Size::Medium, |d| d.flex_1()).into_any_element(),
        };
        div().relative().size_full().flex().flex_col().child(sits).into_any_element()
    }

    /// Over a tile, so that a press anywhere on it is taken hold of, and not its controls'.
    fn grip(&self, hold: impl Fn(&mut Self, &gpui::MouseDownEvent, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div().id("grip").absolute().top_0().left_0().size_full().block_mouse_except_scroll().touch_drags().cursor_grab().on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
            cx.stop_propagation();
            hold(this, e, cx);
        }))
    }

    fn badge(&self, id: &'static str, icon: &'static str, said: String) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .absolute()
            .size(px(BADGE))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(color::panel()))
            .border_1()
            .border_color(rgb(color::line()))
            .shadow(crate::look::soft_shadow())
            .cursor_pointer()
            .press()
            .hover(|s| s.bg(rgb(color::soft())))
            .role(gpui::Role::Button)
            .aria_label(said.clone())
            .tip(said)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(glyph(icon, 13., color::text()))
    }

    fn title_of(&self, t: &Stands, cx: &App) -> String {
        match &t.what {
            What::Ours(tile) => tile.name().into(),
            What::Component(id) => crate::component_desk::tiles(cx).iter().find(|c| c.id == *id).map_or_else(|| id.clone(), |c| c.name.clone()),
        }
    }

    /// Each where its springs have it, the one just let go over the rest.
    fn editable(&self, t: &Stands, rect: Rect, line: bool, cx: &mut Context<Self>) -> AnyElement {
        let title = self.title_of(t, cx);
        let (x, y, w) = self.edit.as_ref().and_then(|e| e.at.get(&t.name)).map_or((rect.x, rect.y, rect.w), |a| (a[0].now, a[1].now, a[2].now));
        let area = self.edit.as_ref().map(|e| e.area.clone()).unwrap_or_default();
        let (name, out, more, keyed) = (t.name.clone(), t.name.clone(), t.clone(), t.clone());
        let held = self.edit.as_ref().and_then(|e| e.held.as_ref()).is_some_and(|h| h.name == t.name && h.moved && h.resizes.is_none());
        let here = Rect { x, y, w, h: rect.h };
        let window_rect = move || {
            let o = Rect::of(area.get());
            Rect { x: o.x + here.x, y: o.y + here.y, ..here }
        };
        let (hold, corner) = (window_rect.clone(), window_rect);
        let resizes = self.sizes_of(&t.name).len() > 1 && !line;
        let at_right = rect.x > 0. && t.size == Size::Small;
        let card = div()
            .id(gpui::ElementId::Name(format!("edit-{}", t.name).into()))
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .when(t.size != Size::Medium || held, |d| d.h(px(rect.h)));
        // (Its place, while it's in the hand.)
        if held {
            return card.rounded(crate::look::round(crate::look::shape::MODULE)).bg(surface::well(0x12)).into_any_element();
        }
        card.stop(cx)
            .role(gpui::Role::ListItem)
            .aria_label(title.clone())
            .aria_description("Arrow keys move it, Delete removes it, Enter changes its size")
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| this.edit_key(&keyed, e, window, cx)))
            .child(self.face(t, line, cx))
            .child(self.grip(move |this, e, cx| this.take_hold(&name, hold(), false, e.position, cx), cx))
            .child(self.badge("out", "minus", format!("Remove {title}")).map(|d| if line { d.top(px(-3.)).left(px(-8.)).size(px(18.)) } else { d.top(px(-8.)).left(px(-8.)) }).on_click(cx.listener(move |this, _, _, cx| this.take_out(&out, cx))))
            .when(resizes, |d| {
                let arc = crate::look::round(crate::look::shape::MODULE);
                d.child(
                    div()
                        .id("size")
                        .absolute()
                        .bottom_0()
                        .size(px(26.))
                        .map(|d| if at_right { d.left_0().cursor_nesw_resize() } else { d.right_0().cursor_nwse_resize() })
                        .role(gpui::Role::Button)
                        .aria_label(format!("Change the Size of {title}"))
                        .aria_description(t.size.word())
                        .tip("Change Size")
                        .touch_drags()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.take_hold(&more.name, corner(), true, e.position, cx);
                        }))
                        // The corner's own arc, drawn over the tile's edge.
                        .child(
                            div().absolute().bottom_0().size(px(15.)).map(|d| if at_right { d.left_0().rounded_bl(arc).border_l_3() } else { d.right_0().rounded_br(arc).border_r_3() }).border_b_3().border_color(rgb(color::muted())),
                        ),
                )
            })
            .into_any_element()
    }

    fn edit_key(&mut self, t: &Stands, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let all: Vec<String> = self.stand(&self.wanted.tiles).into_iter().map(|t| t.name).collect();
        let Some(i) = all.iter().position(|n| *n == t.name) else { return };
        let list = match e.keystroke.key.as_str() {
            "left" | "up" if i > 0 => tiles::placed(&self.wanted.tiles, &t.name, Some(&all[i - 1])),
            "right" | "down" if i + 1 < all.len() => tiles::placed(&self.wanted.tiles, &t.name, all.get(i + 2).map(String::as_str)),
            "left" | "up" | "right" | "down" => self.wanted.tiles.clone(),
            "delete" | "backspace" => {
                cx.stop_propagation();
                // The one after it has the keyboard then, or the one before the last.
                if let Some(next) = all.get(i + 1).or_else(|| i.checked_sub(1).and_then(|b| all.get(b))) {
                    crate::look::focus_stop(gpui::ElementId::Name(format!("edit-{next}").into()), window, cx);
                }
                return self.take_out(&t.name, cx);
            }
            "enter" | "space" if self.sizes_of(&t.name).len() > 1 => return { cx.stop_propagation(); self.next_size(t, cx) },
            _ => return,
        };
        cx.stop_propagation();
        if list != self.wanted.tiles {
            self.keep_tiles(list, cx);
        }
    }

    pub(super) fn editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        self.pods_there.set(crate::airpods::connected(cx).is_some());
        // (A tile that had the keyboard and is gone took it along.)
        if !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let all = self.stand(&self.wanted.tiles);
        let others = self.others();
        let running: Vec<Stands> = all.iter().chain(&others).cloned().collect();
        self.follow_components(&running, cx);
        let places = places(&all, &|t| self.height_of(t));
        if self.step_edit(&places, cx) {
            window.request_animation_frame();
        }
        let (shared, mut cards): (Vec<Rect>, Vec<AnyElement>) = (places.shared.clone(), Vec::new());
        for r in &shared {
            cards.push(module().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h)).into_any_element());
        }
        let dropped = self.edit.as_ref().and_then(|e| e.dropped.clone());
        let mut last = None;
        for t in &all {
            let Some(r) = places.at.get(&t.name).copied() else { continue };
            let card = self.editable(t, r, r.h == LINE, cx);
            if dropped.as_ref() == Some(&t.name) { last = Some(card) } else { cards.push(card) }
        }
        cards.extend(last);
        let area = self.edit.as_ref().map(|e| e.area.clone()).unwrap_or_default();
        let start = self.wanted.tiles == tiles::start();
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(HEAD + 4.))
            .px(px(4.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Edit Controls"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(!start, |d| d.child(surface::word_button("edit-reset", "Reset", cx).on_click(cx.listener(|this, _, _, cx| this.keep_tiles(tiles::start(), cx)))))
                    .child(crate::look::button("edit-done", "Done", true, true).h(px(HEAD)).px(px(12.)).text_size(px(text::CALLOUT)).rounded(crate::look::ends(HEAD)).stop(cx).on_click(cx.listener(|this, _, window, cx| this.end_edit(window, cx)))),
            );
        // (Room for the badges, which stand out of their tiles.)
        let out = CC_PADDING;
        let room = self.cards_room();
        crate::look::set_scroller(self.main_scroll.clone());
        let empty = all.is_empty().then(|| div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Drag controls here"));
        div().flex().flex_col().gap(px(GAP)).child(surface::words_ground(head)).child(
            div().id("cc-cards").mx(px(-out)).px(px(out)).mt(px(-out)).pt(px(out)).mb(px(-out)).pb(px(out)).max_h(px(room + 2. * out)).overflow_y_scroll().track_scroll(&self.main_scroll).child(
                div()
                    .relative()
                    .w_full()
                    .h(px(places.height.max(LARGE_TILE)))
                    .child(canvas(move |b, _, _| area.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                    .children(empty)
                    .children(cards),
            ),
        )
    }

    /// What isn't in Control Center and could be.
    fn others(&self) -> Vec<Stands> {
        let held = self.edit.as_ref().and_then(|e| e.held.as_ref()).filter(|h| h.moved).map(|h| h.name.as_str());
        let has: Vec<String> = self.stand(&self.wanted.tiles).into_iter().map(|t| t.name).collect();
        let names = OURS.iter().filter(|o| o.word != tiles::COMPONENTS).map(|o| o.word.to_string()).chain(self.wanted.components.iter().map(|c| c.0.clone()));
        let list: Vec<tiles::Tile> = names.filter(|n| !has.contains(n) && held != Some(n.as_str())).map(|n| tiles::Tile::new(&n)).collect();
        self.stand(&list)
    }

    /// Beside Control Center: what can be added, drawn as it'll be. Pressed, it goes last; or it's
    /// dragged to where it should be.
    pub(super) fn gallery(&self, cx: &mut Context<Self>) -> AnyElement {
        let others = self.others();
        let Some(edit) = &self.edit else { return div().into_any_element() };
        // The small ones first, two beside each other.
        let others: Vec<Stands> = { let (small, wide): (Vec<_>, Vec<_>) = others.into_iter().partition(|t| t.size == Size::Small); small.into_iter().chain(wide).collect() };
        let (ours, components): (Vec<Stands>, Vec<Stands>) = others.into_iter().partition(|t| matches!(t.what, What::Ours(_)));
        let heading = |t: &'static str| div().px(px(4.)).text_size(px(text::META)).text_color(rgb(color::muted())).child(t);
        let mut body = div().flex().flex_col().gap(px(GAP));
        for (title, some) in [("", ours), ("Components", components)] {
            if some.is_empty() {
                continue;
            }
            if !title.is_empty() {
                body = body.child(heading(title));
            }
            let at = places(&some, &|t| self.height_of(t));
            // (Three connections beside each other are added one at a time.)
            let mut tiles = div().flex().flex_wrap().gap(px(GAP));
            for t in &some {
                let (add, hold) = (t.name.clone(), t.name.clone());
                let (seen, from) = (edit.gallery.clone(), edit.gallery.clone());
                let (w, h) = (if t.size == Size::Small { HALF } else { WIDE }, if t.size == Size::Small { SMALL_TILE } else { at.at.get(&t.name).map_or(SMALL_TILE, |r| r.h) });
                let (key, said) = (t.name.clone(), format!("Add {}", self.title_of(t, cx)));
                tiles = tiles.child(
                    div()
                        .id(gpui::ElementId::Name(format!("add-{}", t.name).into()))
                        .relative()
                        .w(px(w))
                        .when(t.size != Size::Medium, |d| d.h(px(h)))
                        .stop(cx)
                        .role(gpui::Role::Button)
                        .aria_label(said.clone())
                        .on_key_down({
                            let add = add.clone();
                            cx.listener(move |this, e: &KeyDownEvent, _, cx| if ["enter", "space"].contains(&e.keystroke.key.as_str()) {
                                cx.stop_propagation();
                                this.add(&add, cx);
                            })
                        })
                        .child(self.face(t, false, cx))
                        .child(self.grip(move |this, e, cx| {
                            let r = from.borrow().get(&hold).copied();
                            if let Some(r) = r {
                                this.take_hold(&hold, Rect::of(r), false, e.position, cx);
                            }
                        }, cx).on_click({
                            let add = add.clone();
                            cx.listener(move |this, _, _, cx| this.add(&add, cx))
                        }))
                        .child(self.badge("in", "plus", said).top(px(-8.)).left(px(-8.)).on_click(cx.listener(move |this, _, _, cx| this.add(&add, cx))))
                        .child(canvas(move |b, _, _| { seen.borrow_mut().insert(key.clone(), b); }, |_, _, _, _| {}).absolute().top_0().left_0().size_full()),
                );
            }
            body = body.child(tiles);
        }
        let none = self.others().is_empty().then(|| div().h(px(SMALL_TILE)).flex().items_center().justify_center().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Every control is in use"));
        let more = surface::foot().child(surface::foot_row("more-components", "Components…", None, cx).on_click(|_, window, _| {
            window.remove_window();
            crate::niri::open_settings("desktop");
        }));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .p(px(CC_PADDING))
            .child(surface::words_ground(div().flex().items_center().h(px(HEAD + 4.)).px(px(4.)).font_weight(FontWeight::SEMIBOLD).child("Add")))
            .child(div().id("add-tiles").mx(px(-CC_PADDING)).px(px(CC_PADDING)).mt(px(-CC_PADDING)).pt(px(CC_PADDING)).max_h(px(self.cards_room() - 40.)).overflow_y_scroll().child(body.children(none)))
            .child(surface::words_ground(more));
        let panel = surface::module_panel("add-controls", cx).tab_group().tab_index(1).w(px(WIDTH)).mr(px(MARGIN)).child(content).child(self.measures(0));
        motion::fade_in("add-controls-in", panel)
    }

    fn measures(&self, which: usize) -> impl IntoElement {
        let panels = self.edit.as_ref().map(|e| e.panels.clone()).unwrap_or_default();
        canvas(move |b, _, _| {
            let mut both = panels.get();
            both[which] = b;
            panels.set(both);
        }, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
    }

    /// Control Center itself, beside that. Each panel alone would have only itself pressed.
    pub(super) fn beside(&self, panel: AnyElement, cx: &App) -> AnyElement {
        let Some(e) = self.edit.as_ref().filter(|_| !self.grown.leaving()) else { return panel };
        let panels = e.panels.clone();
        let region = surface::glass(cx).then(|| canvas(move |_, window, _| {
            let corner = crate::look::corner(crate::look::shape::CONTROLS);
            let both: Vec<_> = panels.get().into_iter().flat_map(|b| surface::rounded(b, corner)).collect();
            window.set_input_region(Some(&both));
        }, |_, _, _, _| {}).absolute().size_0());
        div().relative().child(panel).child(self.measures(1)).children(region).into_any_element()
    }

    /// What's in the hand, over everything; and all the pointer does until it lets go is this drag's.
    pub(super) fn in_hand(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let h = self.edit.as_ref()?.held.as_ref()?;
        let t = (h.moved && h.resizes.is_none()).then(|| self.stand(&tiles::placed(&self.wanted.tiles, &h.name, None)).into_iter().find(|t| t.name == h.name)).flatten();
        let shape = crate::look::round(crate::look::shape::MODULE);
        let tile = t.map(|t| {
            div()
                .id("in-hand")
                .absolute()
                .left(px(h.now.0 - h.grab.0))
                .top(px(h.now.1 - h.grab.1))
                .w(px(h.size.0))
                .when(t.size != Size::Medium, |d| d.h(px(h.size.1)))
                .rounded(shape)
                // (A tile lets the panel through it, and here there's none behind.)
                .bg(rgb(color::panel()))
                .shadow(crate::look::lifted_shadow())
                .child(self.face(&t, false, cx))
        });
        Some(
            div()
                .id("hand")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .children(tile)
                .child(
                    div()
                        .id("hand-over")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .map(|d| if h.resizes.is_some() { d.cursor_nwse_resize() } else { d.cursor_grabbing() })
                        .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| this.drag_tile(e.position, cx)))
                        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.drop_tile(cx))),
                )
                .into_any_element(),
        )
    }
}

fn pointer(p: Point<Pixels>) -> (f32, f32) {
    let k = crate::look::scale();
    (f32::from(p.x) / k, f32::from(p.y) / k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_tiles::read;
    use serde_json::json;

    /// Every name a small tile unless it has a size of its own.
    fn stand(list: &[tiles::Tile]) -> Vec<Stands> {
        list.iter().map(|t| Stands { name: t.name.clone(), what: Tile::of(&t.name, &super::super::Now { wifi_there: true, ..Default::default() }).map_or(What::Component(t.name.clone()), What::Ours), size: t.size_or(Size::Small) }).collect()
    }

    fn tall(t: &Stands) -> f32 {
        if t.size == Size::Medium { 80. } else if t.size == Size::Large { LARGE_TILE } else { SMALL_TILE }
    }

    fn names(list: &[tiles::Tile]) -> String {
        list.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn where_each_stands() {
        let p = places(&stand(&read(&json!(["wifi", "bluetooth", "receiving", "focus", "microphone", "sound", "dark"]))), &tall);
        let at = |n: &str| p.at[n];
        assert_eq!(p.shared, [Rect { x: 0., y: 0., w: HALF, h: LARGE_TILE }]);
        assert_eq!((at("focus").x, at("focus").y, at("microphone").y), (HALF + GAP, 0., SMALL_TILE + GAP));
        assert_eq!(at("sound"), Rect { x: 0., y: LARGE_TILE + GAP, w: WIDE, h: 80. });
        assert_eq!(at("dark").y, LARGE_TILE + GAP + 80. + GAP);
        assert_eq!(p.height, at("dark").y + SMALL_TILE);
        // The three are evenly in theirs.
        assert_eq!(at("receiving").y + LINE + INSET + EDGE, LARGE_TILE);
        assert_eq!(places(&[], &tall).height, 0.);
    }

    #[test]
    fn a_dragged_tile_lands_where_its_held() {
        let list = read(&json!(["dark", "night-light", "sound", "timer", "capture"]));
        let to = |list: &[tiles::Tile], name: &str, x: f32, y: f32| names(&nearest(list, name, (x, y), &stand, &tall));
        let (left, right, row) = (HALF / 2., HALF + GAP + HALF / 2., SMALL_TILE / 2.);
        assert_eq!(to(&list, "capture", left, row), "capture dark night-light sound timer");
        assert_eq!(to(&list, "capture", right, row), "dark capture night-light sound timer");
        assert_eq!(to(&list, "dark", left, 400.), "night-light sound timer capture dark");
        assert_eq!(to(&list, "sound", WIDE / 2., 0.), "sound dark night-light timer capture");
        // One that isn't there yet.
        assert_eq!(to(&list, "vpn", left, row), "vpn dark night-light sound timer capture");
        assert_eq!(to(&[], "vpn", left, row), "vpn");
        // Where it is, it stays, a little off too.
        assert_eq!(to(&list, "timer", left + 20., places(&stand(&list), &tall).at["timer"].middle().1 - 15.), names(&list));
        // Every one put where another stands is there, or beside it (a small one on a wide one's middle).
        for from in &list {
            for onto in &list {
                let at = places(&stand(&list), &tall).at[&onto.name].middle();
                let got = nearest(&list, &from.name, at, &stand, &tall);
                let now = places(&stand(&got), &tall).at[&from.name].middle();
                assert!((now.0 - at.0).hypot(now.1 - at.1) <= 140., "{} onto {}: {}", from.name, onto.name, names(&got));
                assert_eq!(got.len(), list.len());
            }
        }
    }

    #[test]
    fn a_corner_pulled() {
        use Size::{Large, Medium, Small};
        let all = [Small, Medium, Large];
        assert_eq!(size_near(&all, HALF + 30., SMALL_TILE), Some(Small));
        assert_eq!(size_near(&all, WIDE - 60., SMALL_TILE + 10.), Some(Medium));
        assert_eq!(size_near(&all, WIDE - 60., LARGE_TILE - 20.), Some(Large));
        assert_eq!(size_near(&[Small, Medium], WIDE, 400.), Some(Medium));
        assert_eq!(size_near(&[Medium], 0., 0.), Some(Medium));
    }
}
