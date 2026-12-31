//! Menu Bar's items: what's on the left, in the middle and on the right, in `namios { bar { } }`.
//! A row is dragged to its place, or moved with its menu. What isn't shown is listed last.

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, Render, SharedString, Window, div, rgb};
use serde_json::{Value, json};

use super::preferences::{card, choice_popup, row};
use super::setup;
use crate::Shell;
use crate::bar_items::{self, ITEMS, COMPONENTS, SIDES, SWITCHES};
use crate::look::px;
use crate::ui::color;

const CARDS: [&str; 3] = ["Left", "Center", "Right"];

/// A row under the pointer, on its way to another place.
#[derive(Clone)]
struct Carried {
    name: String,
    title: SharedString,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::look::card().font_family(crate::look::font()).px(px(14.)).py(px(8.)).text_color(rgb(color::text())).child(self.title.clone())
    }
}

fn lists(bar: &Value) -> [Option<Vec<String>>; 3] {
    SIDES.map(|side| bar[side].as_array().map(|l| l.iter().filter_map(|n| n.as_str().map(String::from)).collect()))
}

fn sides(bar: &Value) -> [Vec<String>; 3] {
    bar_items::sides(lists(bar), |item| bar[item].as_bool().unwrap_or(item == "clipboard"))
}

/// The file's lines for a change: the sides that are different, and no switch that a list replaces.
fn written(bar: &Value, now: &[Vec<String>; 3], next: &[Vec<String>; 3]) -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Value)> = Vec::new();
    let changed: Vec<usize> = (0..3).filter(|i| now[*i] != next[*i]).collect();
    if changed.is_empty() {
        return out;
    }
    if changed.contains(&2) || lists(bar)[2].is_some() {
        out.extend(SWITCHES.into_iter().filter(|s| !bar[*s].is_null()).map(|s| (s, Value::Null)));
    }
    out.extend(changed.into_iter().map(|i| (SIDES[i], json!(next[i]))));
    out
}

fn place(g: &mut Shell, name: &str, to: Option<usize>, before: Option<&str>, cx: &mut Context<Shell>) {
    let bar = g.user["namios"]["bar"].clone();
    let now = sides(&bar);
    let next = bar_items::placed(&now, name, to, before);
    // (In this order: the file is right after each.)
    for (key, value) in written(&bar, &now, &next) {
        setup::set_now(g, json!(["namios", "bar", key]), value, cx);
    }
}

pub fn cards(g: &Shell, cx: &mut Context<Shell>) -> Vec<Div> {
    let now = sides(&g.user["namios"]["bar"]);
    let listed: Vec<String> = crate::settings_index::components_on(&g.user["namios"]);
    let components: Vec<(String, String)> = g.os.settings.live.components.iter().filter(|p| p.on(&listed) && p.program.as_ref().is_some_and(|p| p.bar)).map(|p| (p.id.clone(), p.name.clone())).collect();
    let title = |name: &str| -> SharedString {
        bar_items::title(name).map(SharedString::from).or_else(|| components.iter().find(|(id, _)| id == name).map(|(_, n)| n.clone().into())).unwrap_or_else(|| name.to_string().into())
    };
    let line = |name: &str, side: Option<usize>, at: usize, last: bool, cx: &mut Context<Shell>| {
        let said = title(name);
        let hint = match name {
            COMPONENTS => "Components without a place of their own.",
            "clock" => "Shows Live Updates too.",
            "focus" => "Shown while Do Not Disturb is on.",
            "update" => "Shown when a restart finishes an update.",
            "battery" => "Shown on a computer with a battery.",
            "layout" => "Shown with more than one keyboard layout.",
            _ if bar_items::title(name).is_none() && !components.iter().any(|(id, _)| id == name) => "This component isn't turned on.",
            _ => "",
        };
        let mut choices: Vec<(String, String)> = (0..3).filter(|i| if name == "clock" { *i == 1 } else { *i != 1 || side == Some(1) }).map(|i| (SIDES[i].to_string(), CARDS[i].to_string())).collect();
        choices.push(("".into(), "Off".into()));
        // For the keyboard and the screen reader, what dragging does.
        let (up, down) = side.map_or((None, None), |s| (at.checked_sub(1).map(|i| now[s][i].clone()), (at + 1 < now[s].len()).then(|| now[s].get(at + 2).cloned())));
        choices.extend(up.is_some().then(|| ("up".into(), "Move Up".into())));
        choices.extend(down.is_some().then(|| ("down".into(), "Move Down".into())));
        let menu = {
            let name = name.to_string();
            choice_popup(format!("bar-place-{name}"), &said, choices, side.map_or("", |s| SIDES[s]), move |g, to, cx| match to.as_str() {
                "up" => place(g, &name, side, up.as_deref(), cx),
                "down" => place(g, &name, side, down.as_ref().and_then(|d| d.as_deref()), cx),
                to => place(g, &name, SIDES.iter().position(|s| *s == to), None, cx),
            }, cx)
        };
        let (carried, onto) = (Carried { name: name.to_string(), title: said.clone() }, name.to_string());
        // (`div()` around it, as only an element with an id can be dragged.)
        div().child(
            div()
                .id(ElementId::Name(format!("bar-item-{name}").into()))
                .child(row(&said, hint, menu.into_any_element(), last))
                .on_drag(carried, |c, _, _, cx| cx.new(|_| c.clone()))
                .drag_over::<Carried>(|s, _, _, _| s.bg(color::row_picked()))
                .on_drop(cx.listener(move |g, c: &Carried, _, cx| {
                    cx.stop_propagation();
                    place(g, &c.name, side, Some(&onto), cx)
                })),
        )
    };
    let mut out: Vec<Div> = Vec::new();
    for (side, names) in now.iter().enumerate() {
        let mut rows: Vec<Div> = names.iter().enumerate().map(|(i, name)| line(name, Some(side), i, i + 1 == names.len(), cx)).collect();
        if rows.is_empty() {
            rows.push(row("Nothing", "", div().into_any_element(), true));
        }
        // Dropped on the card, beside its rows: last.
        out.push(div().child(div().id(ElementId::Name(format!("bar-side-{side}").into())).child(card(CARDS[side], rows)).on_drop(cx.listener(move |g, c: &Carried, _, cx| place(g, &c.name, Some(side), None, cx)))));
    }
    let named = |name: &str| now.iter().flatten().any(|n| n == name);
    let off: Vec<String> = ITEMS.iter().flat_map(|side| side.iter().map(|(n, _)| n.to_string())).chain(components.iter().filter(|_| !named(COMPONENTS)).map(|(id, _)| id.clone())).filter(|n| !named(n)).collect();
    // A component among the others can have its own place.
    let loose: Vec<String> = components.iter().map(|(id, _)| id.clone()).filter(|id| named(COMPONENTS) && !named(id)).collect();
    let n = off.len();
    let rows: Vec<Div> = off.iter().enumerate().map(|(i, name)| line(name, None, i, i + 1 == n, cx)).collect();
    if !rows.is_empty() {
        out.push(card("Not Shown", rows));
    }
    if !loose.is_empty() {
        let in_all = now.iter().position(|s| s.iter().any(|n| n == COMPONENTS));
        let n = loose.len();
        let rows = loose.iter().enumerate().map(|(i, name)| {
            let choices = [0, 2].map(|i| (SIDES[i].to_string(), CARDS[i].to_string())).into_iter().chain([("with".to_string(), "With the Others".to_string())]).collect();
            let name = name.clone();
            let said = title(&name);
            let menu = choice_popup(format!("bar-component-{name}"), &said, choices, "with", move |g, to, cx| if let Some(side) = SIDES.iter().position(|s| *s == to) { place(g, &name, Some(side), in_all.filter(|s| *s == side).map(|_| COMPONENTS), cx) }, cx);
            row(&said, "", menu.into_any_element(), i + 1 == n)
        }).collect();
        out.push(card("Components", rows));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_writes_the_sides_it_changes() {
        let bar = json!({ "memory": true, "clock": "24" });
        let now = sides(&bar);
        let next = bar_items::placed(&now, "sound", Some(0), None);
        let said = written(&bar, &now, &next);
        // The memory's switch goes: the right list has it.
        assert_eq!(said.iter().map(|(k, _)| *k).collect::<Vec<_>>(), ["memory", "left", "right"]);
        assert_eq!((&said[0].1, &said[1].1), (&Value::Null, &json!(["menu", "workspaces", "app", "sound"])));
        assert!(said[2].1.as_array().unwrap().contains(&json!("memory")));
        assert!(written(&bar, &now, &now).is_empty());
        // What's written reads back the same.
        let mut file = bar.clone();
        for (k, v) in said {
            file[k] = v;
        }
        assert_eq!(sides(&file), next);
        // Within the left, the right and its switches stay.
        let next = bar_items::placed(&now, "app", Some(0), Some("menu"));
        assert_eq!(written(&bar, &now, &next), [("left", json!(["app", "menu", "workspaces"]))]);
    }
}
