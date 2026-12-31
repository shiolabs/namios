//! Desktop widget layout (`namios: widgets:` in user.nami), shared by the desktop and Settings.
//! Widgets span 2×2, 4×2 or 4×4 grid cells. Keys: `items` (kind, size, at), `cities`,
//! `behind-windows: tint|full`. A component's kind is `component:<its folder's name>`.
// Each binary uses only part of it.
#![allow(dead_code)]

use std::sync::Mutex;

use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Clock,
    Calendar,
    Weather,
    System,
    Battery,
    Playing,
    Photos,
    Note,
    Places,
    /// `component:pomodoro`. In the file it's kept when the component is gone, and not drawn.
    Component(&'static str),
}

const COMPONENT: &str = "component:";
/// Its word until 0.52.
const BEFORE: &str = "plugin:";

/// The components that are on and have a widget.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Known {
    kind: &'static str,
    name: &'static str,
    icon: &'static str,
    size: Size,
}

static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

/// Kept for good, once each: there are few.
fn kept(t: &str) -> &'static str {
    static ALL: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let Ok(mut all) = ALL.lock() else { return "" };
    if let Some(s) = all.iter().find(|s| **s == t) {
        return s;
    }
    let s: &'static str = t.to_string().leak();
    all.push(s);
    s
}

/// Says which components have a widget now; whether that's new.
pub fn know(components: &[crate::component_files::Component]) -> bool {
    let now: Vec<Known> = components.iter().filter_map(|p| Some(Known { kind: kept(&format!("{COMPONENT}{}", p.id)), name: kept(&p.name), icon: kept(p.icon()), size: p.program.as_ref()?.widget? })).collect();
    KNOWN.lock().is_ok_and(|mut k| {
        let new = *k != now;
        *k = now;
        new
    })
}

/// The kinds of the components there are, for the gallery.
pub fn component_kinds() -> Vec<Kind> {
    KNOWN.lock().map(|k| k.iter().map(|k| Kind::Component(k.kind)).collect()).unwrap_or_default()
}

fn known(kind: &str) -> Option<Known> {
    KNOWN.lock().ok()?.iter().find(|k| k.kind == kind).copied()
}

pub const KINDS: [Kind; 9] = [Kind::Clock, Kind::Calendar, Kind::Weather, Kind::System, Kind::Battery, Kind::Playing, Kind::Photos, Kind::Note, Kind::Places];

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Clock => "clock",
            Kind::Calendar => "calendar",
            Kind::Weather => "weather",
            Kind::System => "system",
            Kind::Battery => "battery",
            Kind::Playing => "playing",
            Kind::Photos => "photos",
            Kind::Note => "note",
            Kind::Places => "places",
            Kind::Component(word) => word,
        }
    }

    pub fn of(word: &str) -> Option<Kind> {
        // Legacy name.
        let word = if word == "month" { "calendar" } else { word };
        if let Some(id) = word.strip_prefix(COMPONENT).or_else(|| word.strip_prefix(BEFORE)) {
            return (!id.is_empty()).then(|| Kind::Component(kept(&format!("{COMPONENT}{id}"))));
        }
        KINDS.into_iter().find(|k| k.word() == word)
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Clock => "Clock",
            Kind::Calendar => "Calendar",
            Kind::Weather => "Weather",
            Kind::System => "System",
            Kind::Battery => "Batteries",
            Kind::Playing => "Now Playing",
            Kind::Photos => "Photos",
            Kind::Note => "Note",
            Kind::Places => "Favourites",
            Kind::Component(word) => known(word).map_or(&word[COMPONENT.len()..], |k| k.name),
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Kind::Clock => "The time here and in other cities.",
            Kind::Calendar => "This month and your upcoming events.",
            Kind::Weather => "Current conditions and the forecast.",
            Kind::System => "Processor, memory and disk usage.",
            Kind::Battery => "Battery levels of this computer and your devices.",
            Kind::Playing => "The current song or video, with playback controls.",
            Kind::Photos => "Photos from your Pictures folder, changing over time.",
            Kind::Note => "A note to yourself.",
            Kind::Places => "Folders and apps you use often.",
            Kind::Component(word) => if known(word).is_some() { "From a component." } else { "Its component isn't installed or is turned off." },
        }
    }

    pub fn sizes(self) -> &'static [Size] {
        match self {
            Kind::Clock | Kind::System | Kind::Playing => &[Size::Small, Size::Medium],
            Kind::Calendar | Kind::Weather | Kind::Battery | Kind::Photos | Kind::Note | Kind::Places => &[Size::Small, Size::Medium, Size::Large],
            // The one it's made for.
            Kind::Component(word) => known(word).map_or(&[Size::Small, Size::Medium, Size::Large], |k| match k.size {
                Size::Small => &[Size::Small],
                Size::Medium => &[Size::Medium],
                Size::Large => &[Size::Large],
            }),
        }
    }

    /// The component's folder name, for one that's a component's.
    pub fn component(self) -> Option<&'static str> {
        match self {
            Kind::Component(word) => word.strip_prefix(COMPONENT),
            _ => None,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Kind::Clock => "clock",
            Kind::Calendar => "calendar",
            Kind::Weather => "cloud-sun",
            Kind::System => "cpu",
            Kind::Battery => "battery",
            Kind::Playing => "music",
            Kind::Photos => "image",
            Kind::Note => "sticky-note",
            Kind::Places => "folder",
            Kind::Component(word) => known(word).map_or("plug", |k| k.icon),
        }
    }

    /// Not a component's that's gone or off.
    pub fn is_here(self) -> bool {
        !matches!(self, Kind::Component(word) if known(word).is_none())
    }

    /// Batteries only when some device reports a battery.
    pub fn offered(self, batteries: bool) -> bool {
        self != Kind::Battery || batteries
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub fn word(self) -> &'static str {
        match self {
            Size::Small => "small",
            Size::Medium => "medium",
            Size::Large => "large",
        }
    }

    pub fn of(word: &str) -> Option<Size> {
        [Size::Small, Size::Medium, Size::Large].into_iter().find(|s| s.word() == word)
    }

    pub fn name(self) -> &'static str {
        match self {
            Size::Small => "Small",
            Size::Medium => "Medium",
            Size::Large => "Large",
        }
    }

    pub fn cells(self) -> (i32, i32) {
        match self {
            Size::Small => (2, 2),
            Size::Medium => (4, 2),
            Size::Large => (4, 4),
        }
    }

    /// Before the text-size scale.
    pub fn pixels(self) -> (f32, f32) {
        let (w, h) = self.cells();
        (span(w), span(h))
    }
}

/// Pixels.
pub const CELL: f32 = 74.;
pub const GAP: f32 = 16.;
/// Below the bar.
pub const MARGIN: f32 = 24.;

pub fn span(n: i32) -> f32 {
    n as f32 * CELL + (n - 1).max(0) as f32 * GAP
}

pub fn origin(at: (i32, i32)) -> (f32, f32) {
    (MARGIN + at.0 as f32 * (CELL + GAP), MARGIN + at.1 as f32 * (CELL + GAP))
}

/// At least 4 each.
pub fn grid_of(width: f32, height: f32) -> (i32, i32) {
    let fit = |room: f32| (((room - 2. * MARGIN + GAP) / (CELL + GAP)).floor() as i32).max(4);
    (fit(width), fit(height))
}

pub fn pad(width: f32, height: f32) -> f32 {
    let (columns, _) = grid_of(width, height);
    ((width - 2. * MARGIN - span(columns)) / 2.).max(0.)
}

/// Clamped so the widget stays on the grid.
pub fn nearest(x: f32, y: f32, size: Size, grid: (i32, i32)) -> (i32, i32) {
    let (w, h) = size.cells();
    let col = ((x - MARGIN) / (CELL + GAP)).round() as i32;
    let row = ((y - MARGIN) / (CELL + GAP)).round() as i32;
    (col.clamp(0, (grid.0 - w).max(0)), row.clamp(0, (grid.1 - h).max(0)))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub kind: Kind,
    pub size: Size,
    /// None: wherever there's room.
    pub at: Option<(i32, i32)>,
    /// Extra entries, e.g. Favourites' folders and apps.
    pub extra: Vec<String>,
}

impl Item {
    pub fn new(kind: Kind, size: Size) -> Item {
        Item { kind, size, at: None, extra: Vec::new() }
    }

    fn of(value: &Value) -> Option<Item> {
        if let Some(word) = value.as_str() {
            let kind = Kind::of(word)?;
            return Some(Item::new(kind, kind.sizes()[0]));
        }
        let kind = Kind::of(value["kind"].as_str()?)?;
        let size = value["size"].as_str().and_then(Size::of).filter(|s| kind.sizes().contains(s)).unwrap_or(kind.sizes()[0]);
        let at = value["at"].as_array().and_then(|a| Some((a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32))).filter(|(c, r)| *c >= 0 && *r >= 0);
        let extra = value["items"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        Some(Item { kind, size, at, extra })
    }

    pub fn value(&self) -> Value {
        let mut v = json!({"kind": self.kind.word(), "size": self.size.word()});
        if let Some((c, r)) = self.at {
            v["at"] = json!([c, r]);
        }
        if !self.extra.is_empty() {
            v["items"] = json!(self.extra);
        }
        v
    }

    pub fn rect(&self, at: (i32, i32)) -> (i32, i32, i32, i32) {
        let (w, h) = self.size.cells();
        (at.0, at.1, w, h)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    pub items: Vec<Item>,
    pub cities: Vec<String>,
    /// `tint` (default) dims widgets under windows; `full` doesn't.
    pub tint: bool,
}

impl Default for Layout {
    fn default() -> Layout {
        Layout { items: Vec::new(), cities: Vec::new(), tint: true }
    }
}

/// Without `items`, reads the legacy per-widget booleans (`clock: true`).
pub fn read(widgets: &Value) -> Layout {
    let cities = widgets["cities"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let tint = widgets["behind-windows"].as_str() != Some("full");
    let items = match widgets["items"].as_array() {
        Some(list) => list.iter().filter_map(Item::of).collect(),
        None => ["clock", "month", "weather", "system"]
            .into_iter()
            .filter(|k| widgets[*k].as_bool() == Some(true))
            .filter_map(Kind::of)
            .map(|k| Item::new(k, if k == Kind::Clock || k == Kind::System { Size::Small } else { Size::Medium }))
            .collect(),
    };
    Layout { items, cities, tint }
}

/// Legacy `corner` key: widgets on the right.
pub fn on_the_right(widgets: &Value) -> bool {
    widgets["items"].is_null() && !widgets["corner"].as_str().is_some_and(|c| c.ends_with("left"))
}

pub fn items_value(items: &[Item]) -> Value {
    Value::Array(items.iter().map(Item::value).collect())
}

fn overlaps(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// Nearest to `want` if given, else the first free scanning from the left (or right).
pub fn free_place(size: Size, taken: &[(i32, i32, i32, i32)], grid: (i32, i32), want: Option<(i32, i32)>, right: bool) -> Option<(i32, i32)> {
    let (w, h) = size.cells();
    let fits = |c: i32, r: i32| c >= 0 && r >= 0 && c + w <= grid.0 && r + h <= grid.1 && !taken.iter().any(|t| overlaps(*t, (c, r, w, h)));
    if let Some((c, r)) = want {
        let mut best: Option<((i32, i32), i32)> = None;
        for row in 0..=(grid.1 - h).max(0) {
            for col in 0..=(grid.0 - w).max(0) {
                if fits(col, row) {
                    let d = (col - c).pow(2) + (row - r).pow(2);
                    if best.is_none_or(|(_, b)| d < b) {
                        best = Some(((col, row), d));
                    }
                }
            }
        }
        return best.map(|(at, _)| at);
    }
    // Even columns and rows first so auto-placed widgets line up.
    let cols: Vec<i32> = if right { (0..=(grid.0 - w)).rev().collect() } else { (0..=(grid.0 - w)).collect() };
    for col in cols.iter().copied().filter(|c| if right { (grid.0 - w - c) % 2 == 0 } else { c % 2 == 0 }).chain(cols.iter().copied()) {
        for row in (0..=(grid.1 - h)).step_by(2).chain(0..=(grid.1 - h)) {
            if fits(col, row) {
                return Some((col, row));
            }
        }
    }
    None
}

/// None when it doesn't fit at all.
pub fn arrange(items: &[Item], grid: (i32, i32), right: bool) -> Vec<Option<(i32, i32)>> {
    let mut taken: Vec<(i32, i32, i32, i32)> = Vec::new();
    let mut placed = vec![None; items.len()];
    for (i, item) in items.iter().enumerate() {
        if let Some(at) = item.at {
            let (w, h) = item.size.cells();
            let on_grid = at.0 + w <= grid.0 && at.1 + h <= grid.1;
            let spot = if on_grid && !taken.iter().any(|t| overlaps(*t, item.rect(at))) { Some(at) } else { free_place(item.size, &taken, grid, Some(at), right) };
            if let Some(at) = spot {
                taken.push(item.rect(at));
                placed[i] = Some(at);
            }
        }
    }
    for (i, item) in items.iter().enumerate() {
        if item.at.is_none() {
            if let Some(at) = free_place(item.size, &taken, grid, None, right) {
                taken.push(item.rect(at));
                placed[i] = Some(at);
            }
        }
    }
    placed
}

/// The items as they're shown: a component's in the size it has now, and None in `arrange`'s places
/// for one that's gone. It keeps its line in the file, and its place when it's back.
pub fn here(items: &[Item], grid: (i32, i32), right: bool) -> (Vec<Item>, Vec<Option<(i32, i32)>>) {
    let items: Vec<Item> = items.iter().map(|i| if i.kind.component().is_some() && i.kind.is_here() { Item { size: i.kind.sizes()[0], ..i.clone() } } else { i.clone() }).collect();
    let shown: Vec<usize> = (0..items.len()).filter(|i| items[*i].kind.is_here()).collect();
    let mut places = vec![None; items.len()];
    for (i, at) in shown.iter().zip(arrange(&shown.iter().map(|i| items[*i].clone()).collect::<Vec<_>>(), grid, right)) {
        places[*i] = at;
    }
    (items, places)
}

/// Overlapped items move to the nearest free cell; every item gets an explicit `at`.
pub fn moved(items: &[Item], places: &[Option<(i32, i32)>], index: usize, to: (i32, i32), grid: (i32, i32)) -> Vec<Item> {
    let mut out: Vec<Item> = items.to_vec();
    for (item, at) in out.iter_mut().zip(places) {
        item.at = *at;
    }
    // One that isn't shown moves nothing, and stays where it was.
    let back = |mut out: Vec<Item>| {
        for (item, was) in out.iter_mut().zip(items).filter(|(i, _)| !i.kind.is_here()) {
            item.at = was.at;
        }
        out
    };
    let Some(dragged) = out.get_mut(index) else { return back(out) };
    dragged.at = Some(to);
    let mine = dragged.rect(to);
    let mut taken = vec![mine];
    for i in 0..out.len() {
        if i == index {
            continue;
        }
        let Some(at) = out[i].at else { continue };
        if overlaps(mine, out[i].rect(at)) || taken.iter().any(|t| overlaps(*t, out[i].rect(at))) {
            out[i].at = free_place(out[i].size, &taken, grid, Some(at), false);
        }
        if let Some(at) = out[i].at {
            taken.push(out[i].rect(at));
        }
    }
    back(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_and_full_entries() {
        let layout = read(&json!({"items": ["clock", {"kind": "weather", "size": "large", "at": [4, 0]}, {"kind": "system", "size": "large"}, {"kind": "battery", "size": "large"}, "nonsense"], "cities": ["Asia/Tokyo"]}));
        assert_eq!(layout.items.len(), 4);
        assert_eq!(layout.items[0], Item::new(Kind::Clock, Size::Small));
        assert_eq!(layout.items[1].at, Some((4, 0)));
        assert_eq!(layout.items[1].size, Size::Large);
        // System has no large size: falls back to the smallest.
        assert_eq!(layout.items[2].size, Size::Small);
        assert_eq!(layout.items[3].size, Size::Large);
        assert_eq!(layout.cities, vec!["Asia/Tokyo"]);
        assert!(layout.tint);
    }

    #[test]
    fn batteries_offered_only_with_something_that_has_one() {
        assert!(!Kind::Battery.offered(false));
        assert!(Kind::Battery.offered(true));
        assert!(KINDS.iter().filter(|k| **k != Kind::Battery).all(|k| k.offered(false)));
    }

    #[test]
    fn the_old_switches_still_count() {
        let layout = read(&json!({"clock": true, "month": true, "weather": false, "system": true, "corner": "top-right"}));
        let kinds: Vec<Kind> = layout.items.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, vec![Kind::Clock, Kind::Calendar, Kind::System]);
        assert!(on_the_right(&json!({"clock": true})));
        assert!(!on_the_right(&json!({"corner": "bottom-left"})));
    }

    #[test]
    fn written_back_as_read() {
        let mut item = Item::new(Kind::Places, Size::Medium);
        item.at = Some((2, 4));
        item.extra = vec!["~/Documents".into()];
        assert_eq!(Item::of(&item.value()), Some(item));
    }

    #[test]
    fn nothing_overlaps_and_all_stays_on_the_grid() {
        let items: Vec<Item> = vec![Item::new(Kind::Clock, Size::Small), Item::new(Kind::Weather, Size::Medium), Item::new(Kind::Photos, Size::Large), Item::new(Kind::Note, Size::Small)];
        let grid = grid_of(1280., 760.);
        let places = arrange(&items, grid, false);
        let rects: Vec<_> = items.iter().zip(&places).map(|(i, p)| i.rect(p.unwrap())).collect();
        for (a, ra) in rects.iter().enumerate() {
            assert!(ra.0 + ra.2 <= grid.0 && ra.1 + ra.3 <= grid.1);
            for rb in &rects[a + 1..] {
                assert!(!overlaps(*ra, *rb), "{ra:?} {rb:?}");
            }
        }
        assert_eq!(places[0], Some((0, 0)));
        assert_eq!(arrange(&items[..1], grid, true)[0], Some((grid.0 - 2, 0)));
    }

    #[test]
    fn two_put_in_one_place_are_pulled_apart() {
        let mut a = Item::new(Kind::Clock, Size::Small);
        a.at = Some((0, 0));
        let b = Item { at: Some((1, 1)), ..Item::new(Kind::Calendar, Size::Small) };
        let places = arrange(&[a, b], (12, 7), false);
        assert_eq!(places[0], Some((0, 0)));
        assert!(!overlaps((0, 0, 2, 2), (places[1].unwrap().0, places[1].unwrap().1, 2, 2)));
    }

    #[test]
    fn dropped_on_another_it_makes_room() {
        let items = vec![Item::new(Kind::Clock, Size::Small), Item::new(Kind::Calendar, Size::Small)];
        let places = arrange(&items, (12, 7), false);
        let to = places[0].unwrap();
        let after = moved(&items, &places, 1, to, (12, 7));
        assert_eq!(after[1].at, Some(to));
        let (c, r) = after[0].at.unwrap();
        assert!(!overlaps((c, r, 2, 2), (to.0, to.1, 2, 2)));
    }

    #[test]
    fn snaps_to_the_nearest_square() {
        let grid = (12, 7);
        assert_eq!(nearest(MARGIN + 3., MARGIN - 20., Size::Small, grid), (0, 0));
        assert_eq!(nearest(MARGIN + (CELL + GAP) * 2.6, MARGIN + (CELL + GAP) * 1.4, Size::Small, grid), (3, 1));
        assert_eq!(nearest(5000., 5000., Size::Medium, grid), (8, 5));
        assert_eq!(Size::Small.pixels(), (164., 164.));
        assert_eq!(Size::Large.pixels(), (344., 344.));
    }

    #[test]
    fn a_components_widget_is_placed_as_ours_and_skipped_when_its_gone() {
        use crate::component_files::{From, Component, Program};
        let component = |id: &str, name: &str, size| Component { id: id.into(), name: name.into(), about: String::new(), dir: Default::default(), program: Some(Program { widget: size, ..Default::default() }), from: From::Package };
        let file = json!({ "items": ["clock", { "kind": "component:test-price", "size": "small", "at": [2, 0] }, { "kind": "component:test-gone", "size": "large", "at": [0, 0] }, { "kind": "component:" }, { "kind": "nothing" }, 5, { "kind": "note", "at": [6, 0] }] });
        let items = read(&file).items;
        assert_eq!(items.len(), 4);
        assert!(know(&[component("test-price", "Electricity", Some(Size::Medium)), component("test-bar", "Bar only", None)]));
        assert!(!know(&[component("test-price", "Electricity", Some(Size::Medium)), component("test-bar", "Bar only", None)]));
        assert_eq!(component_kinds().iter().map(|k| (k.word(), k.name(), k.sizes())).collect::<Vec<_>>(), [("component:test-price", "Electricity", &[Size::Medium][..])]);
        // In its own size; the one that's gone takes no room, and the others stay.
        let (shown, places) = here(&items, (12, 6), false);
        assert_eq!((shown[1].size, places[1], places[2], places[3]), (Size::Medium, Some((2, 0)), None, Some((6, 0))));
        assert_eq!(places[0], Some((0, 0)));
        // Moving another keeps it in the file, where it was.
        let after = moved(&shown, &places, 0, (0, 2), (12, 6));
        assert_eq!((after[2].kind.word(), after[2].at, after[2].size), ("component:test-gone", Some((0, 0)), Size::Large));
        assert_eq!(read(&json!({ "items": items_value(&after) })).items, after);
        assert!(know(&[]));
        assert!(!items[1].kind.is_here() && items[0].kind.is_here());
    }
}
