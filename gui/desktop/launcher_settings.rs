//! Settings results in the launcher, from shared/settings_index.rs. Switches toggle here;
//! everything else opens in Settings with its search showing that row.

use crate::settings_index::{ELSEWHERE, Kind, SETTINGS, Setting, name_of, part_label};
use serde_yaml::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Row(usize),
    Place(usize),
}

impl Found {
    pub fn said(self) -> (&'static str, crate::settings_index::Part, &'static str) {
        match self {
            Found::Row(i) => (SETTINGS[i].label, SETTINGS[i].part, SETTINGS[i].card),
            Found::Place(i) => (ELSEWHERE[i].1, ELSEWHERE[i].0, ""),
        }
    }

    pub fn place(self) -> String {
        let (label, part, card) = self.said();
        let page = part_label(part).0;
        if card.is_empty() || card == label || card == page { page.to_string() } else { format!("{page} › {card}") }
    }

    pub fn glyph(self) -> &'static str {
        part_label(self.said().1).1
    }

    pub fn setting(self) -> Option<&'static Setting> {
        match self {
            Found::Row(i) => Some(&SETTINGS[i]),
            Found::Place(_) => None,
        }
    }

    pub fn open(self) {
        let (label, part, _) = self.said();
        crate::niri::open_settings(&format!("search:{}:{label}", name_of(part)));
    }
}

fn starts_a_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '-').any(|w| w.starts_with(word))
}

/// Below a page matched by name and a launcher toggle; needs three characters.
pub fn fit(label: &str, card: &str, words: &str, query: &str) -> Option<u32> {
    if query.chars().count() < 3 {
        return None;
    }
    let label = label.to_lowercase();
    let card = card.to_lowercase();
    let typed: Vec<&str> = query.split_whitespace().collect();
    let said = |w: &str| starts_a_word(&label, w) || starts_a_word(&card, w) || words.split_whitespace().any(|x| x.starts_with(w));
    if label == query {
        Some(88)
    } else if label.starts_with(query) {
        Some(74)
    } else if starts_a_word(&label, query) {
        Some(68)
    } else if words.split_whitespace().any(|w| w == query) {
        Some(62)
    } else if typed.len() > 1 && typed.iter().all(|w| said(w)) {
        Some(58)
    } else if query.chars().count() >= 4 && words.split_whitespace().any(|w| w.starts_with(query)) {
        Some(50)
    } else {
        None
    }
}

pub fn found(query: &str) -> Vec<(u32, Found)> {
    let mut found: Vec<(u32, Found)> = SETTINGS.iter().enumerate().filter_map(|(i, s)| Some((fit(s.label, s.card, s.words, query)?, Found::Row(i)))).collect();
    found.extend(ELSEWHERE.iter().enumerate().filter_map(|(i, e)| Some((fit(e.1, "", e.2, query)?, Found::Place(i)))));
    // Stable sort: for a label in two places, the first wins.
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
}

fn at<'a>(top: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(top, |v, key| v.get(*key))
}

pub fn read_file() -> Value {
    let text = std::fs::read_to_string(crate::settings::file()).unwrap_or_default();
    crate::nami::yaml(&text).unwrap_or(Value::Null)
}

pub fn is_on(setting: &Setting, top: &Value) -> Option<bool> {
    let set = at(top, setting.path);
    match setting.kind {
        Kind::Switch(default) => {
            // Defaults to on with Mac keys.
            let default = if setting.path == crate::settings_index::ACCENTS { at(top, &["namios", "keyboard", "keys"]).and_then(Value::as_str) == Some("mac") } else { default };
            Some(set.and_then(Value::as_bool).unwrap_or(default))
        }
        Kind::Flag(on, off) => Some(set.and_then(Value::as_str).unwrap_or(off) == on),
        _ => None,
    }
}

pub fn value_said(setting: &Setting, top: &Value) -> Option<String> {
    let set = at(top, setting.path).and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())));
    match setting.kind {
        Kind::Choice(choices, default) => {
            let now = set.unwrap_or_else(|| default.to_string());
            Some(choices.iter().find(|c| c.0 == now).map_or(now, |c| c.1.to_string()))
        }
        Kind::Step(_, default, after) => Some(format!("{}{after}", set.unwrap_or_else(|| default.to_string()))),
        _ => None,
    }
}

pub fn turn(setting: &Setting, on: bool) {
    match setting.kind {
        Kind::Switch(_) => crate::settings::set(setting.path, serde_json::json!(on)),
        Kind::Flag(yes, no) => crate::settings::set(setting.path, serde_json::json!(if on { yes } else { no })),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(query: &str) -> Option<String> {
        found(query).first().map(|f| f.1.said().0.to_string())
    }

    #[test]
    fn a_setting_by_its_name_or_what_it_is_about() {
        assert_eq!(top("natural scrolling").as_deref(), Some("Natural scrolling"));
        assert_eq!(top("tap to").as_deref(), Some("Tap to click"));
        assert_eq!(top("show dock").as_deref(), Some("Show Dock"));
        assert_eq!(top("autohide").as_deref(), Some("Automatically hide and show the Dock"));
        assert_eq!(top("firewall").as_deref(), Some("Firewall"));
        assert_eq!(top("hot corn").as_deref(), Some("Top left"));
        assert_eq!(top("seconds").as_deref(), Some("Show seconds"));
        assert!(found("na").is_empty());
        assert!(found("zzzz").is_empty());
    }

    #[test]
    fn where_each_is() {
        let i = SETTINGS.iter().position(|s| s.label == "Sleep after" && s.card == "On Battery").unwrap();
        assert_eq!(Found::Row(i).place(), "Battery & Power › On Battery");
        let i = SETTINGS.iter().position(|s| s.label == "Appearance").unwrap();
        assert_eq!(Found::Row(i).place(), "Appearance");
    }

    #[test]
    fn what_a_setting_is_set_to() {
        let file = crate::nami::yaml("namios:\n  dock:\n    on: true\n  keyboard:\n    keys: mac\n  power:\n    sleep: '30'\n").unwrap();
        let get = |label: &str| SETTINGS.iter().find(|s| s.label == label).unwrap();
        assert_eq!(is_on(get("Show Dock"), &file), Some(true));
        assert_eq!(is_on(get("Show seconds"), &file), Some(false));
        assert_eq!(is_on(get("Press and hold for accents"), &file), Some(true));
        assert_eq!(is_on(get("Press and hold for accents"), &Value::Null), Some(false));
        assert_eq!(value_said(get("Sleep after"), &file).as_deref(), Some("30 min"));
        assert_eq!(is_on(get("Sleep after"), &file), None);
    }
}
