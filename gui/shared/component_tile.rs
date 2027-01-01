//! A component's tile in Control Center. A small one is drawn as namiOS's own: a round switch with
//! an icon, a title, and what's so now under it. A larger one has its elements, compact as in a
//! widget. Shapes and layouts stand as they're drawn, on the tile from edge to edge.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, div, rgb};
use serde_json::Value;

use super::{ComponentView, State, color, number, widget};
use crate::component_tree::Node;
use crate::control_tiles::Size;
use crate::look::{Press as _, Stop as _, px, text};
use crate::tip::Tip as _;

const KNOB: f32 = 30.;
/// One of Control Center's columns, and all of its width, inside a tile.
pub const ROOM: [f32; 2] = [148., 332.];
/// The height inside one as high as two small ones.
pub const TALL: f32 = 128.;
/// A tile's own height, and that of one as high as two.
pub const HIGH: [f32; 2] = [72., 154.];

/// Around it, as Control Center has it. `to_the_edge`: what it draws has no margin.
pub fn framed(size: Size, to_the_edge: bool) -> Div {
    crate::look::module()
        .justify_center()
        .when(to_the_edge, |d| d.p_0().overflow_hidden())
        .map(|d| match size {
            Size::Small => d.h(px(HIGH[0])),
            Size::Medium => d.min_h(px(HIGH[0])).max_h(px(HIGH[1])),
            Size::Large => d.h(px(HIGH[1])),
        })
}

/// How wide one is.
pub fn wide(size: Size) -> f32 {
    ROOM[usize::from(size != Size::Small)] + 26.
}

/// What a small tile says of the component's elements: the first that is pressed, or else shown.
#[derive(Debug, PartialEq, Default)]
pub struct Brief {
    pub icon: Option<String>,
    pub title: String,
    pub said: String,
    /// What a press on the button sends.
    pub press: Option<(String, Value)>,
    /// A switch's.
    pub on: Option<bool>,
}

fn flat<'a>(nodes: &'a [Node], out: &mut Vec<&'a Node>) {
    for n in nodes {
        match n {
            Node::Section { items, .. } | Node::Layout { items, .. } => flat(items, out),
            n => out.push(n),
        }
    }
}

/// `now`: a switch's state as it was just set, by its name.
pub fn brief(nodes: &[Node], now: impl Fn(&str, bool) -> bool) -> Brief {
    let mut all = Vec::new();
    flat(nodes, &mut all);
    let some = |t: &str| (!t.is_empty()).then(|| t.to_string());
    let words = |skip: Option<&Node>| all.iter().filter(|n| !skip.is_some_and(|s| std::ptr::eq(**n, s))).find_map(|n| match n {
        Node::Text { text, .. } => some(text),
        _ => None,
    });
    let icon = all.iter().find_map(|n| if let Node::Row(r) = n { some(&r.icon) } else { None });
    let Some(first) = all.iter().find(|n| matches!(n, Node::Switch { .. })).or_else(|| all.iter().find(|n| matches!(n, Node::Text { headline: true, .. }))).or(all.first()) else { return Brief::default() };
    let b = match first {
        Node::Switch { id, title, detail, on } => {
            let on = now(id, *on);
            Brief { title: title.clone(), said: some(detail).or_else(|| words(None)).unwrap_or_else(|| if on { "On" } else { "Off" }.into()), press: Some((id.clone(), (!on).into())), on: Some(on), icon: None }
        }
        Node::Row(r) => Brief { title: r.title.clone(), said: some(&r.value).or_else(|| some(&r.detail)).or_else(|| words(None)).unwrap_or_default(), press: r.id.clone().map(|id| (id, Value::Null)), ..Brief::default() },
        Node::Text { text, .. } => Brief { title: text.clone(), said: words(Some(first)).unwrap_or_default(), ..Brief::default() },
        Node::Button { id, label, title, detail, .. } => {
            let title = some(title);
            Brief { said: some(detail).or_else(|| title.is_some().then(|| label.clone())).or_else(|| words(None)).unwrap_or_default(), title: title.unwrap_or_else(|| label.clone()), press: Some((id.clone(), Value::Null)), ..Brief::default() }
        }
        Node::Progress { title, detail, value, max } => Brief { title: title.clone(), said: some(detail).unwrap_or_else(|| format!("{:.0}%", value / max * 100.)), ..Brief::default() },
        Node::Slider { title, value, unit, .. } => Brief { title: title.clone(), said: format!("{}{unit}", number(*value)), ..Brief::default() },
        Node::Chart { title, values, unit, .. } => Brief { title: title.clone(), said: values.last().map(|v| format!("{}{unit}", number(*v))).unwrap_or_default(), ..Brief::default() },
        Node::List { items, empty } => match items.first() {
            Some(r) => Brief { title: r.title.clone(), said: some(&r.value).or_else(|| some(&r.detail)).unwrap_or_default(), ..Brief::default() },
            None => Brief { title: empty.clone(), ..Brief::default() },
        },
        _ => Brief::default(),
    };
    Brief { icon, ..b }
}

/// Drawn as it stands, not as rows: it has a shape, a picture or a layout of its own.
pub fn stands_free(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| matches!(n, Node::Shape(_) | Node::Image { .. } | Node::Layout { .. }))
}

/// What of it isn't shown whole in a tile of this size, and the titles that are cut, for `check`.
pub fn fits(nodes: &[Node], size: Size) -> (Vec<String>, Vec<String>) {
    if size == Size::Small || stands_free(nodes) {
        return Default::default();
    }
    widget::fits_in(nodes, (ROOM[1], TALL))
}

/// A tile's line: a round button or switch, and its words, which open what it has more of.
pub struct Line<'a> {
    pub key: &'a str,
    pub icon: &'a str,
    pub title: &'a str,
    pub said: &'a str,
    pub on: Option<bool>,
}

/// The round button and the words, with nothing pressed yet.
pub fn line(l: &Line, press: impl FnOnce(gpui::Stateful<Div>) -> gpui::Stateful<Div>) -> Div {
    let on = l.on == Some(true);
    let knob = div()
        .id(ElementId::Name(format!("tile-{}", l.key).into()))
        .size(px(KNOB)).flex().flex_none().items_center().justify_center().rounded_full()
        .map(|d| if on { d.bg(rgb(color::accent_fill())) } else { d.bg(color::round_off()) })
        .child(crate::icons::glyph(l.icon, 16., if on { color::on_accent() } else { color::text() }));
    div().size_full().min_w_0().flex().items_center().gap(px(8.))
        .child(press(knob))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(text::CALLOUT)).line_height(px(17.)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(l.title.to_string())))
            .when(!l.said.is_empty(), |d| d.child(div().text_size(px(text::META)).line_height(px(15.)).text_color(rgb(color::muted())).child(crate::tip::cut(l.said.to_string())))))
}

impl ComponentView {
    /// What a small tile says now.
    pub fn brief(&self) -> Brief {
        let (name, none) = (self.component.name.clone(), Brief::default());
        let b = match &self.state {
            State::Asks => Brief { said: "Asks for access".into(), ..none },
            State::Wrong(_) => Brief { said: "Stopped".into(), ..none },
            State::Loading if self.nodes.is_empty() => none,
            _ => brief(&self.nodes, |id, on| self.now(id, &on.into()).as_bool().unwrap_or(on)),
        };
        Brief { title: if b.title.is_empty() { name } else { b.title }, icon: b.icon.or_else(|| Some(self.component.icon().to_string())), ..b }
    }

    /// It has to be allowed or started again, which its view has the buttons for.
    pub fn needs_a_hand(&self) -> bool {
        matches!(self.state, State::Asks | State::Wrong(_))
    }

    /// Whether the tile around it has no margin.
    pub fn to_the_edge(&self) -> bool {
        matches!(self.state, State::Loading | State::Shown) && stands_free(&self.nodes)
    }

    pub(super) fn tile(&mut self, size: Size, cx: &mut Context<Self>) -> AnyElement {
        if self.to_the_edge() {
            self.fit();
            return div().size_full().overflow_hidden().flex().items_center().justify_center().children(self.nodes.iter().map(|n| self.free(n, cx))).into_any_element();
        }
        let ready = matches!(self.state, State::Loading | State::Shown) && !self.nodes.is_empty();
        if size != Size::Small && ready {
            return div().size_full().flex().flex_col().justify_center().child(self.compact((ROOM[1], TALL), cx)).into_any_element();
        }
        let b = self.brief();
        let l = Line { key: &self.component.id, icon: b.icon.as_deref().unwrap_or(self.component.icon()), title: &b.title, said: &b.said, on: b.on };
        let (still, title, said) = (self.still, b.title.clone(), b.said.clone());
        line(&l, |knob| match b.press.clone().filter(|_| !still) {
            None => knob,
            Some((id, value)) => knob
                .occlude().cursor_pointer().press()
                .role(if b.on.is_some() { gpui::Role::Switch } else { gpui::Role::Button })
                .aria_label(title.clone()).aria_description(said)
                .when_some(b.on, |d, on| d.aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False }).tip(format!("{} {title}", if on { "Turn Off" } else { "Turn On" })))
                .stop(cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.send(&id, value.clone(), cx);
                })),
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component_tree::Row;

    fn text(t: &str, headline: bool) -> Node {
        Node::Text { text: t.into(), headline }
    }

    fn of(nodes: &[Node]) -> (String, String, Option<bool>, bool) {
        let b = brief(nodes, |_, on| on);
        (b.title, b.said, b.on, b.press.is_some())
    }

    #[test]
    fn a_small_tile_says_what_matters() {
        let lamp = |detail: &str| Node::Switch { id: "s".into(), title: "Desk Lamp".into(), detail: detail.into(), on: true };
        assert_eq!(of(&[lamp("")]), ("Desk Lamp".into(), "On".into(), Some(true), true));
        assert_eq!(of(&[text("Warm", false), lamp("")]), ("Desk Lamp".into(), "Warm".into(), Some(true), true), "the switch comes first");
        assert_eq!(of(&[text("Bus 5C", false), text("4 min", true)]), ("4 min".into(), "Bus 5C".into(), None, false));
        let row = |id: Option<&str>| Node::Row(Row { id: id.map(Into::into), title: "Water".into(), detail: String::new(), value: "1.2 l".into(), icon: "drop".into() });
        assert_eq!(of(&[row(Some("r"))]), ("Water".into(), "1.2 l".into(), None, true));
        assert_eq!(brief(&[row(None)], |_, on| on).icon.as_deref(), Some("drop"));
        assert_eq!(of(&[Node::Progress { title: "Backup".into(), detail: String::new(), value: 3., max: 4. }]), ("Backup".into(), "75%".into(), None, false));
        assert_eq!(of(&[Node::Section { title: "Home".into(), items: std::sync::Arc::new(vec![lamp("2 lamps")]), note: String::new() }]).1, "2 lamps");
        assert_eq!(of(&[]), Default::default());
        // As it was just set, before the component has said so.
        assert_eq!(brief(&[lamp("")], |_, _| false).press, Some(("s".into(), true.into())));
    }

    #[test]
    fn its_room_is_control_centers() {
        // (desktop/controls.rs: 380 wide, 10 around and between, and 13 in a tile.)
        assert_eq!(ROOM[1], 380. - 2. * 10. - 2. - 2. * 13.);
        assert_eq!(ROOM[0], (380. - 2. * 10. - 2. - 10.) / 2. - 2. * 13.);
    }
}
