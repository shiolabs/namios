//! A component's widget on the desktop, drawn as namiOS's own (widget_faces.rs): one large number,
//! compact rows, a chart as wide as the widget. Nothing scrolls. `plan` measures each part before
//! any is drawn: rows that don't fit are counted in a last line, and `check` says what's left out.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, ElementId, FontWeight, MouseButton, canvas, div, relative, rgb};

use super::{ComponentView, State, bare, color, number};
use crate::look::{Press as _, px, text};
use crate::component_tree::{Node, Row};
use crate::widget_layout::Size;

/// Around what's shown, as in namiOS's own.
const IN: f32 = 16.;
const LINE: f32 = 16.;
const ROW: f32 = 20.;
const DETAIL: f32 = 15.;
const BUTTON: f32 = 26.;
const SWITCH: f32 = 26.;
const CHART: f32 = 44.;
const SLIDER: f32 = 48.;
/// A chart's names under it.
const NAMES: f32 = 16.;

/// Geist's advances at 1000 to the em, from the space to the tilde.
#[rustfmt::skip]
const WIDE: [u16; 95] = [250, 213, 346, 478, 629, 802, 620, 178, 274, 274, 430, 558, 201, 419, 201, 480, 663, 384, 619, 613, 615, 626, 593, 524, 604, 593, 297, 297, 544, 540, 544, 559, 906, 668, 680, 703, 694, 603, 590, 700, 713, 270, 597, 640, 580, 877, 743, 739, 650, 733, 672, 640, 552, 689, 667, 945, 606, 576, 544, 347, 455, 347, 426, 557, 248, 551, 595, 546, 595, 561, 395, 594, 581, 244, 260, 590, 267, 877, 581, 573, 595, 595, 379, 520, 392, 575, 536, 819, 585, 537, 537, 389, 264, 389, 523];

/// How wide a line of text is. (Digits as wide as each other, as they're drawn.)
fn wide(t: &str, size: f32) -> f32 {
    let font = if size >= text::HEADLINE { crate::look::headings() } else { crate::look::font() };
    wide_in(&font, t, size)
}

/// In a design's font: a monospaced one's letters are as wide as each other, and the others
/// are 5% wider than Geist at most, Work Sans 8% (measured).
fn wide_in(font: &str, t: &str, size: f32) -> f32 {
    let mono = font.contains("Mono");
    let by = if mono || font == "Geist" { 1. } else if font == "Work Sans" { 1.08 } else { 1.05 };
    let em = |c: char| match c {
        ' '..='~' if mono => 620.,
        '0'..='9' => 640.,
        ' '..='~' => f32::from(WIDE[c as usize - 32]),
        c if (c as u32) < 0x2000 => 600.,
        '\u{2000}'..='\u{2bff}' => 700.,
        _ => 1000.,
    };
    t.chars().map(|c| (em(c) * by / 1000. + text::tracking(size)) * size).sum()
}

/// How many lines a text takes, broken between words.
fn lines(t: &str, size: f32, room: f32) -> usize {
    let mut n = 0;
    for line in t.split('\n') {
        n += 1;
        let mut at = 0.;
        for word in line.split(' ') {
            let w = wide(word, size);
            if at > 0. && at + w > room {
                n += 1;
                at = 0.;
            }
            n += (w / room) as usize;
            at += w + wide(" ", size);
        }
    }
    n
}

/// The large number's size: as large as its line lets it be.
fn headline(t: &str, room: f32, size: Size) -> f32 {
    let most = match size { Size::Small => 42., Size::Medium => 34., Size::Large => 48. };
    let of = room / (wide(t, 100.) * 1.05 / 100.).max(0.1);
    of.clamp(20., most).floor()
}

#[derive(Debug, PartialEq)]
pub(super) enum Part<'a> {
    Heading(&'a str),
    Headline(&'a str, f32),
    Words(&'a str),
    Row(&'a Row),
    Switch(&'a Node),
    Titled(&'a Node),
    Buttons(Vec<&'a Node>),
    Progress(&'a Node),
    /// A tile's only.
    Slider(&'a Node),
    Chart(&'a Node),
    /// Rows there's no room for.
    More(usize),
}

pub(super) struct Plan<'a> {
    pub parts: Vec<(Part<'a>, f32)>,
    /// What isn't shown whole, for `check`.
    pub left: Vec<String>,
    /// Rows whose title is cut to make room for the value.
    pub cut: Vec<String>,
}

/// Bars with long names lie down, a line each.
fn lies(labels: &[String], line: bool) -> bool {
    !line && !labels.is_empty() && labels.len() <= 12 && labels.iter().any(|l| l.chars().count() > 5)
}

fn between(a: &Part, b: &Part) -> f32 {
    match (a, b) {
        (Part::Heading(_), _) => 4.,
        (Part::Row(_) | Part::Switch(_) | Part::Titled(_), Part::Row(_) | Part::Switch(_) | Part::Titled(_) | Part::More(_)) => 4.,
        (Part::Words(_), Part::Words(_) | Part::Headline(..)) | (Part::Headline(..), Part::Words(_)) => 2.,
        _ => 8.,
    }
}

fn inner(size: Size) -> (f32, f32) {
    let (w, h) = size.pixels();
    // (Its border is inside.)
    (w - 2. * IN - 2., h - 2. * IN - 2.)
}

pub(super) fn plan(nodes: &[Node], size: Size) -> Plan<'_> {
    plan_in(nodes, size, inner(size))
}

fn plan_in(nodes: &[Node], size: Size, (w, h): (f32, f32)) -> Plan<'_> {
    let mut out = Plan { parts: Vec::new(), left: Vec::new(), cut: Vec::new() };
    add(nodes, w, size, &mut out);
    let tall = |p: &[(Part, f32)]| p.iter().map(|x| x.1).sum::<f32>() + p.windows(2).map(|p| between(&p[0].0, &p[1].0)).sum::<f32>();
    // Rows go first, from the last, then whatever else is last; buttons stay to the end.
    let all = out.parts.iter().filter(|p| matches!(p.0, Part::Row(_))).count();
    let mut gone = 0;
    while tall(&out.parts) + if gone > 0 { LINE + 4. } else { 0. } > h + 0.5 {
        if let Some(i) = out.parts.iter().rposition(|p| matches!(p.0, Part::Row(_))) {
            out.parts.remove(i);
            gone += 1;
        } else {
            let Some(i) = out.parts.iter().rposition(|p| !matches!(p.0, Part::Buttons(_))).or(out.parts.len().checked_sub(1)) else { break };
            out.left.push(format!("{} doesn't fit", said(&out.parts.remove(i).0)));
        }
    }
    if gone > 0 {
        let at = out.parts.iter().rposition(|p| matches!(p.0, Part::Row(_))).map_or_else(|| out.parts.iter().position(|p| matches!(p.0, Part::Buttons(_))).unwrap_or(out.parts.len()), |i| i + 1);
        out.parts.insert(at, (Part::More(gone), LINE));
        out.left.insert(0, format!("{} of its {all} rows fit", all - gone));
    }
    out
}

fn said(p: &Part) -> String {
    match p {
        Part::Heading(t) => format!("the section title {t:?}"),
        Part::Headline(t, _) | Part::Words(t) => format!("the text {t:?}"),
        Part::Row(r) => format!("the row {:?}", r.title),
        Part::Switch(Node::Switch { title, .. }) => format!("the switch {title:?}"),
        Part::Titled(Node::Button { label, .. }) => format!("the button {label:?}"),
        Part::Progress(Node::Progress { title, .. }) => format!("the progress {title:?}"),
        Part::Chart(Node::Chart { title, .. }) if title.is_empty() => "the chart".into(),
        Part::Chart(Node::Chart { title, .. }) => format!("the chart {title:?}"),
        Part::Buttons(b) => format!("the button {:?}", b.iter().find_map(|n| if let Node::Button { label, .. } = n { Some(label.as_str()) } else { None }).unwrap_or("")),
        _ => "a part".into(),
    }
}

/// A title and what's at its right: the title is cut when both don't fit, and that's only fine
/// while a good part of it is left.
fn side_by_side(what: &str, title: &str, right: f32, w: f32, out: &mut Plan) {
    let (needs, room) = (wide(title, text::CALLOUT) * 1.02, w - right);
    if needs > room {
        if room < needs.min(60.) {
            out.left.push(format!("{what} {title:?} has no room beside its value"));
        } else {
            out.cut.push(title.to_string());
        }
    }
}

fn add<'a>(nodes: &'a [Node], w: f32, size: Size, out: &mut Plan<'a>) {
    let mut i = 0;
    while i < nodes.len() {
        let n = &nodes[i];
        i += 1;
        let words = |t: &str| lines(t, text::META, w) as f32 * LINE;
        match n {
            Node::Section { title, items, note } => {
                if !title.is_empty() {
                    out.parts.push((Part::Heading(title), LINE));
                }
                add(items, w, size, out);
                if !note.is_empty() {
                    out.parts.push((Part::Words(note), words(note)));
                }
            }
            Node::Row(r) => row(r, w, out),
            Node::List { items, empty } if items.is_empty() => out.parts.push((Part::Words(empty), words(empty))),
            Node::List { items, .. } => items.iter().for_each(|r| row(r, w, out)),
            Node::Switch { title, detail, .. } => {
                side_by_side("the switch", title, 48., w, out);
                out.parts.push((Part::Switch(n), SWITCH + if detail.is_empty() { 0. } else { DETAIL }));
            }
            Node::Button { .. } if bare(n) => {
                let mut all = vec![n];
                while i < nodes.len() && bare(&nodes[i]) {
                    all.push(&nodes[i]);
                    i += 1;
                }
                // Lines of them, as they wrap.
                let (mut n, mut at) = (1, 0.);
                for b in &all {
                    let one = button_wide(b);
                    if at > 0. && at + one > w {
                        n += 1;
                        at = 0.;
                    }
                    if one > w {
                        out.left.push(format!("{} is wider than the widget", said(&Part::Buttons(vec![b]))));
                    }
                    at += one + 8.;
                }
                out.parts.push((Part::Buttons(all), n as f32 * (BUTTON + 6.) - 6.));
            }
            Node::Button { title, detail, .. } => {
                side_by_side("the button", title, button_wide(n) + 8., w, out);
                out.parts.push((Part::Titled(n), BUTTON + if detail.is_empty() { 0. } else { DETAIL }));
            }
            Node::Text { text: t, headline: true } => {
                let s = headline(t, w, size);
                if wide(t, s) > w {
                    out.left.push(format!("{} is wider than the widget", said(&Part::Words(t))));
                }
                out.parts.push((Part::Headline(t, s), (s * 1.15).ceil()));
            }
            Node::Text { text: t, .. } => out.parts.push((Part::Words(t), words(t))),
            Node::Progress { title, detail, .. } => {
                side_by_side("the progress", title, wide(detail, text::META) + 8., w, out);
                out.parts.push((Part::Progress(n), LINE + 10.));
            }
            Node::Chart { title, values, labels, line, .. } => {
                let head = if title.is_empty() { 0. } else { LINE + 6. };
                let tall = if values.is_empty() { LINE } else if lies(labels, *line) { values.len() as f32 * 26. - 4. } else { CHART + if labels.is_empty() { 0. } else { NAMES } };
                out.parts.push((Part::Chart(n), head + tall));
            }
            // (A widget's is refused as the file is read.)
            Node::Slider { .. } => out.parts.push((Part::Slider(n), SLIDER)),
            Node::Choice { .. } | Node::TextField { .. } | Node::Layout { .. } | Node::Image { .. } | Node::Shape(_) => {}
        }
    }
}

fn row<'a>(r: &'a Row, w: f32, out: &mut Plan<'a>) {
    let right = if r.value.is_empty() { 0. } else { wide(&r.value, text::CALLOUT) + 10. } + if r.icon.is_empty() { 0. } else { 20. };
    side_by_side("the row", &r.title, right, w, out);
    out.parts.push((Part::Row(r), ROW + if r.detail.is_empty() { 0. } else { DETAIL }));
}

fn button_wide(n: &Node) -> f32 {
    let Node::Button { label, .. } = n else { return 0. };
    wide(label, text::META) * 1.04 + 26.
}

/// What a widget of this size can't show whole of these nodes, and the titles that are cut.
pub fn fits(nodes: &[Node], size: Size) -> (Vec<String>, Vec<String>) {
    let p = plan(nodes, size);
    (p.left, p.cut)
}

/// The same of room that isn't a widget's.
pub fn fits_in(nodes: &[Node], room: (f32, f32)) -> (Vec<String>, Vec<String>) {
    let p = plan_in(nodes, Size::Medium, room);
    (p.left, p.cut)
}

impl ComponentView {
    /// Its elements in the room there is, as high as they are.
    pub(super) fn compact(&self, room: (f32, f32), cx: &mut Context<Self>) -> Div {
        let plan = plan_in(&self.nodes, Size::Medium, room);
        let mut out = div().w_full().flex().flex_col().text_size(px(text::CALLOUT));
        let mut before: Option<&Part> = None;
        for (i, (part, tall)) in plan.parts.iter().enumerate() {
            out = out.child(div().w_full().flex_none().h(px(*tall)).mt(px(before.map_or(0., |b| between(b, part)))).child(self.part(part, i, cx)));
            before = Some(part);
        }
        out
    }

    /// Grey when windows cover the desktop, as namiOS's own.
    fn ink(&self) -> u32 {
        if self.quiet { color::muted() } else { color::fill() }
    }

    /// A press on a control is the control's, not the widget's; while widgets are arranged it isn't one.
    fn control(&self, el: gpui::Stateful<Div>, id: &str, value: serde_json::Value, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        if self.still {
            return el;
        }
        let id = id.to_string();
        el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(move |this, _, _, cx| {
            this.send(&id, value.clone(), cx);
        }))
    }

    pub(super) fn widget(&self, size: Size, cx: &mut Context<Self>) -> Div {
        let inside = || div().size_full().p(px(IN)).flex().flex_col().text_size(px(text::CALLOUT));
        let words = |title: String, said: String| inside().justify_center().gap(px(4.)).child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(title)).child(div().text_size(px(text::META)).line_height(px(LINE)).text_color(rgb(color::muted())).line_clamp(4).child(said));
        match &self.state {
            State::Asks => return words(self.component.name.clone(), "Asks for access. Click to see what for.".into()),
            State::Wrong(why) => return words(format!("{} stopped", self.component.name), why.clone()),
            State::Loading if self.nodes.is_empty() => return words(self.component.name.clone(), String::new()),
            _ => {}
        }
        let plan = plan(&self.nodes, size);
        let mut out = inside();
        let n = plan.parts.len();
        // Room that's left goes above the last buttons; a chart takes it all.
        let grows = plan.parts.iter().any(|p| matches!(&p.0, Part::Chart(Node::Chart { labels, line, .. }) if !lies(labels, *line)));
        let mut before: Option<&Part> = None;
        for (i, (part, tall)) in plan.parts.iter().enumerate() {
            let gap = before.map_or(0., |b| between(b, part));
            let chart = matches!(part, Part::Chart(Node::Chart { labels, line, .. }) if !lies(labels, *line));
            let foot = i > 0 && i + 1 == n && !grows && matches!(part, Part::Buttons(_));
            let el = self.part(part, i, cx);
            out = out.child(
                div().w_full().overflow_hidden()
                    .map(|d| if chart { d.flex_1().min_h_0() } else { d.flex_none().h(px(*tall)) })
                    .map(|d| if foot { d.mt_auto() } else { d.mt(px(gap)) })
                    .child(el),
            );
            before = Some(part);
        }
        out
    }

    fn part(&self, part: &Part, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let meta = |t: String| div().text_size(px(text::META)).line_height(px(LINE)).text_color(rgb(color::muted())).child(t);
        // (As the titles of Control Center's own.)
        let strong = self.place == crate::component_run::Place::Tile;
        let title = |t: &str| div().flex_1().min_w_0().when(strong, |d| d.font_weight(FontWeight::SEMIBOLD)).child(crate::tip::cut(t.to_string()));
        // A title with its detail under it, and what's at the right.
        let line = |t: &str, detail: &str, right: AnyElement| {
            div().size_full().flex().items_center().gap(px(10.))
                .child(div().flex_1().min_w_0().flex().flex_col().child(div().line_height(px(18.)).when(strong && !detail.is_empty(), |d| d.font_weight(FontWeight::SEMIBOLD)).child(crate::tip::cut(t.to_string()))).when(!detail.is_empty(), |d| d.child(meta(detail.to_string()).line_height(px(DETAIL)).truncate())))
                .child(div().flex_none().child(right))
        };
        match part {
            Part::Heading(t) => div().text_size(px(text::META)).line_height(px(LINE)).font_weight(FontWeight::SEMIBOLD).truncate().child(t.to_string()).into_any_element(),
            Part::Headline(t, size) => {
                use crate::look::Type as _;
                div().type_size(*size).line_height(px((size * 1.15).ceil())).font_weight(FontWeight::MEDIUM).font_features(crate::look::figures()).whitespace_nowrap().child(t.to_string()).into_any_element()
            }
            Part::Words(t) => meta(t.to_string()).into_any_element(),
            Part::More(n) => meta(format!("{n} more")).into_any_element(),
            Part::Row(r) => {
                let value = div().line_height(px(18.)).text_color(rgb(color::muted())).font_features(crate::look::figures()).whitespace_nowrap().child(r.value.clone()).into_any_element();
                let row = line(&r.title, &r.detail, value);
                let row = if r.icon.is_empty() { row } else { div().size_full().flex().items_center().gap(px(6.)).child(crate::icons::glyph(&r.icon, 14., color::muted())).child(row) };
                match &r.id {
                    None => row.into_any_element(),
                    Some(id) => {
                        let el = div().id(ElementId::Name(format!("widget-row-{id}").into())).size_full().rounded(crate::look::round(6.)).cursor_pointer().hover(|s| s.bg(color::push())).role(gpui::Role::Button).aria_label(r.title.clone()).child(row);
                        self.control(el, id, serde_json::Value::Null, cx).into_any_element()
                    }
                }
            }
            Part::Switch(Node::Switch { id, title, detail, on }) => {
                let on = self.now(id, &(*on).into()).as_bool().unwrap_or(*on);
                let s = super::ui::said_switch(super::ui::switch(ElementId::Name(format!("widget-switch-{id}").into()), on), title, on);
                line(title, detail, self.control(s, id, (!on).into(), cx).into_any_element()).into_any_element()
            }
            Part::Titled(n @ Node::Button { title, detail, .. }) => line(title, detail, self.small_button(n, cx)).into_any_element(),
            Part::Buttons(all) => div().flex().flex_wrap().gap_x(px(8.)).gap_y(px(6.)).children(all.iter().map(|b| self.small_button(b, cx))).into_any_element(),
            Part::Progress(Node::Progress { title: t, detail, value, max }) => div().flex().flex_col().gap(px(4.))
                .child(div().flex().gap(px(8.)).line_height(px(LINE)).child(title(t)).child(meta(detail.clone()).font_features(crate::look::figures())))
                .child(crate::motion::bar(&format!("widget-progress-{i}"), Some((value / max) as f32), 6., self.ink()))
                .into_any_element(),
            Part::Slider(Node::Slider { id, title, detail, value, min, max, step, unit }) => self.slider(id, title, detail, *value, (*min, *max, *step), unit, cx).into_any_element(),
            Part::Chart(Node::Chart { title, values, labels, line, unit }) => self.small_chart(title, values, labels, *line, unit).into_any_element(),
            _ => div().into_any_element(),
        }
    }

    fn small_button(&self, n: &Node, cx: &mut Context<Self>) -> AnyElement {
        let Node::Button { id, label, main, .. } = n else { return div().into_any_element() };
        let b = div()
            .id(ElementId::Name(format!("widget-button-{id}").into()))
            .h(px(BUTTON)).px(px(13.)).flex().items_center().rounded_full().cursor_pointer().press()
            .text_size(px(text::META)).font_weight(FontWeight::MEDIUM)
            .map(|d| if *main && !self.quiet { d.bg(rgb(color::default_fill())).text_color(rgb(color::on_default())) } else { d.bg(color::push()) })
            .role(gpui::Role::Button).aria_label(label.clone())
            .child(label.clone());
        self.control(b, id, serde_json::Value::Null, cx).into_any_element()
    }

    /// One series: its least and most beside its title, its first and last names under it.
    fn small_chart(&self, title: &str, values: &[f64], labels: &[String], line: bool, unit: &str) -> Div {
        let quiet = |t: String| div().text_size(px(text::CAPTION)).line_height(px(LINE)).text_color(rgb(color::muted())).font_features(crate::look::figures()).child(t);
        let unit = if unit.is_empty() || unit == "%" || unit == "°" { unit.to_string() } else { format!(" {unit}") };
        let (least, most) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let head = |right: String| (!title.is_empty()).then(|| div().flex_none().flex().gap(px(8.)).mb(px(6.)).child(div().flex_1().min_w_0().text_size(px(text::META)).line_height(px(LINE)).text_color(rgb(color::muted())).child(crate::tip::cut(title.to_string()))).child(quiet(right).flex_none()));
        if values.is_empty() {
            return div().flex().flex_col().children(head(String::new())).child(quiet("No data yet.".into()));
        }
        let ink = rgb(self.ink());
        if lies(labels, line) {
            let of = most.max(-least).max(f64::MIN_POSITIVE);
            return div().flex().flex_col().children(head(String::new())).child(div().flex().flex_col().gap(px(4.)).children(values.iter().zip(labels).map(|(v, l)| {
                div().h(px(22.)).flex().flex_col().justify_between()
                    .child(div().flex().gap(px(8.)).text_size(px(text::META)).line_height(px(LINE)).child(div().flex_1().min_w_0().child(crate::tip::cut(l.clone()))).child(quiet(format!("{}{unit}", number(*v))).flex_none()))
                    .child(div().h(px(4.)).w(relative((v.abs() / of) as f32)).min_w(gpui::px(2.)).rounded_full().bg(ink))
            })));
        }
        // Bars from nothing; a line from its least when that's far from nothing.
        let low = if line && least > 0. && most - least < 0.5 * most { least - (most - least).max(most * 0.02) * 0.15 } else { least.min(0.) };
        let high = most.max(if low < 0. { 0. } else { low + f64::MIN_POSITIVE });
        let of = move |v: f64| ((v - low) / (high - low).max(f64::MIN_POSITIVE)) as f32;
        let marks = if line {
            let at: Vec<f32> = values.iter().map(|v| of(*v)).collect();
            div().size_full().child(canvas(|_, _, _| {}, move |b, _, window, _| {
                let spot = |i: usize, v: f32| gpui::point(b.left() + b.size.width * (i as f32 / (at.len().max(2) - 1) as f32), b.top() + gpui::px(1.5) + (b.size.height - gpui::px(3.)) * (1. - v));
                let mut path = gpui::PathBuilder::stroke(px(2.));
                for (i, v) in at.iter().enumerate() {
                    if i == 0 { path.move_to(spot(i, *v)) } else { path.line_to(spot(i, *v)) }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, ink);
                }
            }).size_full())
        } else {
            let zero = of(0.);
            let many = values.len() > 30;
            div().size_full().flex().gap(px(if many { 1. } else { 3. })).children(values.iter().map(|v| {
                let (part, up) = ((of(*v) - zero).abs(), *v >= 0.);
                div().relative().flex_1().h_full().child(div().absolute().left_0().right_0().h(relative(part)).min_h(gpui::px(2.)).bg(ink)
                    .map(|d| if up { d.bottom(relative(zero)).rounded_t(crate::look::round(if many { 1.5 } else { 3. })) } else { d.top(relative(1. - zero)).rounded_b(crate::look::round(3.)) }))
            }))
        };
        let names = labels.first().zip(labels.last()).map(|(a, b)| {
            let middle = (labels.len() >= 5).then(|| quiet(labels[labels.len() / 2].clone()));
            div().flex_none().h(px(NAMES)).pt(px(2.)).flex().justify_between().child(quiet(a.clone())).children(middle).child(quiet(b.clone()))
        });
        let range = if labels.is_empty() && values.len() < 2 { format!("{}{unit}", number(most)) } else { format!("{}–{}{unit}", number(least), number(most)) };
        div().size_full().flex().flex_col().children(head(range)).child(div().flex_1().min_h_0().w_full().child(marks)).children(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Node> {
        (0..n).map(|i| Node::Row(Row { id: None, title: format!("Row {i}"), detail: String::new(), value: "5 min".into(), icon: String::new() })).collect()
    }

    fn text(t: &str, headline: bool) -> Node {
        Node::Text { text: t.into(), headline }
    }

    fn button(l: &str) -> Node {
        Node::Button { id: l.into(), label: l.into(), title: String::new(), detail: String::new(), main: false }
    }

    #[test]
    fn what_fits_is_whole_and_the_rest_is_counted() {
        for size in [Size::Small, Size::Medium, Size::Large] {
            for n in 0..20 {
                let mut nodes = vec![text("Buses", false)];
                nodes.extend(rows(n));
                nodes.push(button("Refresh"));
                let p = plan(&nodes, size);
                let tall = p.parts.iter().map(|x| x.1).sum::<f32>() + p.parts.windows(2).map(|p| between(&p[0].0, &p[1].0)).sum::<f32>();
                assert!(tall <= inner(size).1 + 0.5, "{size:?} {n}: {tall}");
                let shown = p.parts.iter().filter(|p| matches!(p.0, Part::Row(_))).count();
                let more = p.parts.iter().find_map(|p| if let Part::More(n) = p.0 { Some(n) } else { None }).unwrap_or(0);
                assert_eq!(shown + more, n);
                assert_eq!(p.left.is_empty(), more == 0, "{:?}", p.left);
                // The button is there whatever goes.
                assert!(matches!(p.parts.last().unwrap().0, Part::Buttons(_)));
            }
        }
        let many = rows(9);
        assert_eq!(fits(&many, Size::Medium).0, ["4 of its 9 rows fit"]);
    }

    #[test]
    fn a_number_is_as_large_as_its_line() {
        let w = inner(Size::Small).0;
        assert_eq!(headline("42", w, Size::Small), 42.);
        let long = headline("1.234.567 kr", w, Size::Small);
        assert!((20. ..32.).contains(&long) && wide("1.234.567 kr", long) <= w, "{long}");
        assert!(fits(&[text("Something far too long to be a number", true)], Size::Small).0[0].contains("is wider than the widget"));
    }

    #[test]
    fn a_title_that_is_cut_is_said() {
        let row = |title: &str, value: &str| vec![Node::Row(Row { id: None, title: title.into(), detail: String::new(), value: value.into(), icon: String::new() })];
        assert_eq!(fits(&row("Fix the flaky test", "ada"), Size::Medium), (vec![], vec![]));
        assert_eq!(fits(&row("Fix the flaky test that fails on every other run", "ada"), Size::Medium), (vec![], vec!["Fix the flaky test that fails on every other run".to_string()]));
        assert!(fits(&row("Departures", "in 12 minutes, or so"), Size::Small).0[0].contains("has no room beside its value"));
    }

    /// The table is Geist's: a line is never drawn wider than it's measured.
    #[test]
    fn widths_are_geists() {
        let system = gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Geist");
        use gpui::PlatformTextSystem;
        system.add_fonts(vec![include_bytes!("../../../nami/gui/fonts/Geist-Regular.ttf").as_slice().into()]).unwrap();
        system.add_fonts(crate::designs::fonts()).unwrap();
        for name in crate::designs::all().iter().flat_map(|d| [d.font.clone(), d.headings.clone()]) {
            let font = system.font_id(&gpui::font(name.clone())).unwrap();
            for t in ["Tea is ready at", "6:18 PM", "1,234.50 kr", "The build has finished"] {
                let real = f32::from(system.layout_line(t, gpui::px(13.), &[gpui::FontRun { len: t.len(), font_id: font }]).width);
                assert!(wide_in(&name, t, 13.) >= real - 0.5, "{name}, {t}: {}, drawn {real}", wide_in(&name, t, 13.));
            }
        }
        let font = system.font_id(&gpui::font("Geist")).unwrap();
        for t in ["Fix the flaky test", "12:45", "Wi-Fi", "1,234.50 kr"] {
            let runs = [gpui::FontRun { len: t.len(), font_id: font }];
            let real = f32::from(system.layout_line(t, gpui::px(13.), &runs).width);
            let said = wide(t, 13.);
            assert!(said >= real - 0.5 && said < real * 1.15, "{t}: {said}, drawn {real}");
        }
    }
}
