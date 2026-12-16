//! Widgets section of Desktop & Dock, stored under `namios: widgets:` in user.nami.yaml.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, FontWeight, div, rgb};
use serde_json::{Value, json};

use super::preferences::{card, quiet_row, row, said_switch, switch};
use crate::look::{Stop, pill, px, shape, text};
use crate::ui::color;
use crate::widget_faces::{self as faces, Look};
use crate::widget_layout::{self as layout, Item, KINDS, Kind, Size};
use crate::Shell;

const CITIES: [(&str, &str); 8] = [
    ("America/Los_Angeles", "Los Angeles"),
    ("America/New_York", "New York"),
    ("Europe/London", "London"),
    ("Europe/Paris", "Paris"),
    ("Asia/Dubai", "Dubai"),
    ("Asia/Kolkata", "Mumbai"),
    ("Asia/Tokyo", "Tokyo"),
    ("Australia/Sydney", "Sydney"),
];

fn widgets(g: &Shell) -> &Value {
    &g.user["namios"]["widgets"]
}

/// Removes legacy per-widget keys (`clock`, `month`, ...) first when there's no `items`.
fn write(g: &mut Shell, items: Vec<Item>, cx: &mut Context<Shell>) {
    let legacy = widgets(g).is_object() && widgets(g)["items"].is_null();
    if legacy {
        if let Some(file) = g.file(false) {
            for old in ["clock", "month", "weather", "system", "corner"] {
                let _ = crate::nami::edit(&file, json!({"unset": {"path": ["namios", "widgets", old]}}));
            }
        }
    }
    super::setup::set_now(g, json!(["namios", "widgets", "items"]), layout::items_value(&items), cx);
}

pub fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Clock => "clock",
        Kind::Calendar => "calendar",
        Kind::Weather => "cloud-sun",
        Kind::System => "cpu",
        Kind::Battery => "battery",
        Kind::Playing => "music",
        Kind::Photos => "image",
        Kind::Note => "sticky-note",
        Kind::Places => "folder",
    }
}

fn sample() -> faces::Data {
    let tm = crate::clock::local_now();
    let weekday = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][tm.tm_wday.rem_euclid(7) as usize];
    faces::sample(tm.tm_hour as u32, tm.tm_min as u32, tm.tm_year + 1900, tm.tm_mon as u32, tm.tm_mday as u32, weekday)
}

pub fn page(g: &mut Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let said = widgets(g).clone();
    let now = layout::read(&said);
    let items = now.items.clone();

    let n = items.len();
    let mut rows: Vec<Div> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let sizes = crate::look::segments().children(item.kind.sizes().iter().map(|s| {
                let (s, list) = (*s, items.clone());
                let on = s == item.size;
                crate::look::segment(ElementId::Name(format!("widget-{i}-{}", s.word()).into()), s.name(), on).role(gpui::Role::RadioButton).aria_label(format!("{}: {}", item.kind.name(), s.name())).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False }).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    let mut list = list.clone();
                    list[i].size = s;
                    write(this, list, cx);
                }))
            }));
            let list = items.clone();
            let remove = pill(ElementId::Name(format!("widget-{i}-remove").into()), "Remove", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                let mut list = list.clone();
                list.remove(i);
                write(this, list, cx);
            }));
            let icon = div().size(px(28.)).flex_none().flex().items_center().justify_center().rounded(px(shape::ROW)).bg(color::push()).child(crate::icons::glyph(icon_of(item.kind), 15., color::muted()));
            crate::look::group_row(i + 1 == n)
                .min_h(px(52.))
                .child(icon)
                .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_size(px(text::BODY)).child(item.kind.name())).child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(crate::tip::cut(item.kind.about()))))
                .child(sizes)
                .child(remove)
        })
        .collect();
    if rows.is_empty() {
        rows.push(quiet_row("No widgets. Add one below, or right-click the desktop and choose Edit Widgets."));
    }
    let arrange = crate::ui::button("widgets-arrange", "Edit Widgets on the Desktop", false, true).stop(cx).on_click(|_, _, _| {
        // nami-desktop shows edit mode above the windows, with its own gallery.
        crate::bounded::go(std::process::Command::new("nami-desktop").args(["widgets", "edit"]));
    });
    let on_desktop = card("On the Desktop", rows);

    let data = sample();
    let noop: faces::Act = Rc::new(|_, _| {});
    let tiles = KINDS.into_iter().enumerate().map(|(k, kind)| {
        let item = Item::new(kind, Size::Small);
        let preview = faces::frame(Size::Small, rgb(color::panel())).child(faces::face(1000 + k, &item, &data, Look::default(), noop.clone()));
        let add = div().flex().gap(px(4.)).children(kind.sizes().iter().map(|s| {
            let (s, list) = (*s, items.clone());
            pill(ElementId::Name(format!("add-{}-{}", kind.word(), s.word()).into()), s.name(), false).h(px(24.)).px(px(10.)).text_size(px(text::META)).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                let mut list = list.clone();
                list.push(Item::new(kind, s));
                write(this, list, cx);
            }))
        }));
        div()
            .w(px(212.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .items_center()
            .rounded(px(shape::MODULE))
            .bg(color::module())
            .border_1()
            .border_color(color::module_line())
            .shadow(crate::look::module_edge())
            .child(preview)
            .child(div().flex().flex_col().items_center().child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(kind.name())).child(div().h(px(32.)).text_size(px(text::META)).line_height(px(16.)).text_align(gpui::TextAlign::Center).text_color(rgb(color::muted())).child(kind.about())))
            .child(add)
    });
    let gallery = div().flex().flex_col().gap(px(6.)).child(crate::look::group_heading("Add Widgets")).child(div().flex().flex_wrap().gap(px(12.)).children(tiles));

    let tint = now.tint;
    let quiet = said_switch(switch("widgets-tint".into(), tint), "Dim behind windows", tint).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
        super::setup::set_now(this, json!(["namios", "widgets", "behind-windows"]), json!(if tint { "full" } else { "tint" }), cx);
    }));
    let cities = div().flex().flex_wrap().gap(px(6.)).children(CITIES.iter().map(|(zone, name)| {
        let on = now.cities.iter().any(|c| c == zone);
        let list = now.cities.clone();
        let zone = zone.to_string();
        pill(ElementId::Name(format!("city-{zone}").into()), *name, on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
            let mut list = list.clone();
            if on {
                list.retain(|c| *c != zone);
            } else if list.len() < 3 {
                list.push(zone.clone());
            }
            super::setup::set_now(this, json!(["namios", "widgets", "cities"]), json!(list), cx);
        }))
    }));
    // Untitled: it already sits under the Widgets heading.
    let looks = card("", vec![
        row("Dim behind windows", "Widgets fade when windows cover them and show in full colour when the desktop is visible.", quiet.into_any_element(), false),
        row("World clock cities", "Up to three cities, shown on a medium clock.", cities.into_any_element(), true),
    ]);

    body.child(on_desktop).child(div().flex().child(arrange)).child(looks).child(gallery)
}
