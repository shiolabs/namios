//! Control Center's tiles: `namios { controls { wifi / sound medium / desk-lamp } }`, a line for
//! each in the order they stand, with a size where it isn't the tile's own. A name is one of
//! namiOS's tiles or a component's folder. Without a list there are namiOS's own, as `START` has
//! them. Read by the desktop, written by it and by Settings.
// Each program uses a part.
#![allow(dead_code)]

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Size {
    /// Half the width.
    Small,
    /// All of it.
    Medium,
    /// All of it, and twice as high.
    Large,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Medium, Size::Large];

    pub fn word(self) -> &'static str {
        match self {
            Size::Small => "small",
            Size::Medium => "medium",
            Size::Large => "large",
        }
    }

    pub fn of(word: &str) -> Option<Size> {
        Size::ALL.into_iter().find(|s| s.word() == word)
    }
}

/// One of namiOS's: its word, its icon, its title, and the sizes it has, its own first.
pub struct Ours {
    pub word: &'static str,
    pub icon: &'static str,
    pub title: &'static str,
    pub sizes: &'static [Size],
}

const fn ours(word: &'static str, icon: &'static str, title: &'static str, sizes: &'static [Size]) -> Ours {
    Ours { word, icon, title, sizes }
}

use Size::{Medium, Small};

/// In the order they stand in without a list.
pub const OURS: [Ours; 22] = [
    // (Ethernet's where there's no Wi-Fi.)
    ours("wifi", "wifi", "Wi-Fi", &[Small, Medium]),
    ours("bluetooth", "bluetooth", "Bluetooth", &[Small, Medium]),
    ours("receiving", "nearby", "Receiving", &[Small, Medium]),
    ours("focus", "moon", "Do Not Disturb", &[Small, Medium]),
    ours("microphone", "mic", "Microphone", &[Small, Medium]),
    ours("brightness", "sun", "Display", &[Medium]),
    ours("sound", "speaker", "Sound", &[Medium]),
    ours("airpods", "headphones", "AirPods", &[Medium]),
    ours("media", "music", "Now Playing", &[Medium]),
    ours("dark", "contrast", "Dark", &[Small, Medium]),
    ours("night-light", "sun-moon", "Night Light", &[Small, Medium]),
    ours("windows", "windows-scrolling", "Windows", &[Small, Medium]),
    ours("keep-awake", "eye", "Keep Awake", &[Small, Medium]),
    ours("power", "leaf", "Energy", &[Small, Medium]),
    ours("capture", "camera", "Screenshot", &[Small, Medium]),
    ours("screens", "monitor", "Screens", &[Small, Medium]),
    ours("rotation", "screen-turn", "Rotation", &[Small, Medium]),
    ours("keyboard", "keyboard", "Keyboard", &[Small, Medium]),
    ours("vpn", "shield", "VPN", &[Small, Medium]),
    ours("timer", "clock", "Timer", &[Small, Medium]),
    ours("accessibility", "accessibility", "Accessibility", &[Small, Medium]),
    // Every component with a tile that no line names.
    ours(COMPONENTS, "plug", "Components", &[Small]),
];

pub const COMPONENTS: &str = "components";

pub fn ours_of(word: &str) -> Option<&'static Ours> {
    OURS.iter().find(|o| o.word == word)
}

/// Only on some computers, or only at times.
pub fn comes_and_goes(word: &str) -> bool {
    ["airpods", "media", "rotation", "keyboard", "vpn"].contains(&word)
}

/// A tile where it stands: its name, and its size when the file says one.
#[derive(Clone, PartialEq, Debug)]
pub struct Tile {
    pub name: String,
    pub size: Option<Size>,
}

impl Tile {
    pub fn new(name: &str) -> Tile {
        Tile { name: name.into(), size: None }
    }

    /// Its size now: what the file says where the tile can have it, else its own, `first` for a
    /// component's.
    pub fn size_or(&self, first: Size) -> Size {
        match ours_of(&self.name) {
            Some(o) => self.size.filter(|s| o.sizes.contains(s)).unwrap_or(o.sizes[0]),
            None => self.size.unwrap_or(first),
        }
    }
}

/// namiOS's own tiles: all but Accessibility.
pub fn start() -> Vec<Tile> {
    OURS.iter().filter(|o| o.word != "accessibility").map(|o| Tile::new(o.word)).collect()
}

/// `controls` in the file: the tiles it lists, each name once; what it was until 0.56, `order` and
/// `off`, is namiOS's list with those moved and taken out.
pub fn read(said: &Value) -> Vec<Tile> {
    match said {
        Value::Array(lines) => {
            let mut out: Vec<Tile> = Vec::new();
            for l in lines {
                let (name, size) = match l {
                    Value::String(name) => (name.as_str(), None),
                    Value::Object(m) if m.len() == 1 => m.iter().next().map(|(k, v)| (k.as_str(), v.as_str().and_then(Size::of))).unwrap_or_default(),
                    _ => continue,
                };
                if !name.is_empty() && !out.iter().any(|t| t.name == name) {
                    out.push(Tile { name: name.into(), size });
                }
            }
            out
        }
        Value::Object(_) => before(&said["order"], &said["off"]),
        _ => start(),
    }
}

/// The ones `order` and `off` were about, after those with a place of their own.
const MOVED: [&str; 9] = ["keep-awake", "power", "capture", "screens", "rotation", "keyboard", "vpn", "timer", "accessibility"];

/// Until 0.56: `order` moves some of them, and `off` has those taken out (all but Accessibility
/// are in without it).
fn before(order: &Value, off: &Value) -> Vec<Tile> {
    let words = |v: &Value| v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>());
    let off = words(off).unwrap_or_else(|| vec!["accessibility".into()]);
    let out = |w: &String| (MOVED.contains(&w.as_str()) || w == "airpods") && off.contains(w);
    let mut last: Vec<String> = Vec::new();
    for w in words(order).unwrap_or_default().into_iter().chain(MOVED.map(String::from)) {
        if MOVED.contains(&w.as_str()) && !last.contains(&w) {
            last.push(w);
        }
    }
    let fixed = OURS.iter().map(|o| o.word.to_string()).filter(|w| w != COMPONENTS && !MOVED.contains(&w.as_str()));
    fixed.chain(last).filter(|w| !out(w)).chain([COMPONENTS.to_string()]).map(|w| Tile::new(&w)).collect()
}

/// As the file has them; nothing when they're namiOS's own.
pub fn written(tiles: &[Tile]) -> Value {
    if tiles == start() {
        return Value::Null;
    }
    tiles.iter().map(|t| t.size.map_or_else(|| Value::from(t.name.as_str()), |s| serde_json::json!({ t.name.as_str(): s.word() }))).collect()
}

/// Where a tile is in the list: its own line, or the one for every other component.
fn line_of(tiles: &[Tile], name: &str) -> Option<usize> {
    tiles.iter().position(|t| t.name == name).or_else(|| ours_of(name).is_none().then(|| tiles.iter().position(|t| t.name == COMPONENTS)).flatten())
}

/// With `name` before another, or last; one that isn't there yet is added. (By name, not number:
/// what this computer hasn't got is in the list and not on the screen.)
pub fn placed(tiles: &[Tile], name: &str, before: Option<&str>) -> Vec<Tile> {
    if before == Some(name) {
        return tiles.to_vec();
    }
    let mut out = tiles.to_vec();
    let tile = match out.iter().position(|t| t.name == name) {
        Some(at) => out.remove(at),
        None => Tile::new(name),
    };
    let to = before.and_then(|b| line_of(&out, b)).unwrap_or(out.len());
    out.insert(to, tile);
    out
}

/// Every component that has a tile and no line of its own gets one, where they stand.
pub fn named(tiles: &[Tile], components: &[String]) -> Vec<Tile> {
    let rest: Vec<Tile> = components.iter().filter(|c| !tiles.iter().any(|t| t.name == **c)).map(|c| Tile::new(c)).collect();
    tiles.iter().flat_map(|t| if t.name == COMPONENTS { rest.clone() } else { vec![t.clone()] }).collect()
}

pub fn without(tiles: &[Tile], name: &str) -> Vec<Tile> {
    tiles.iter().filter(|t| t.name != name).cloned().collect()
}

/// With a size of its own, or none said when it's the one it starts with (`first` for a component's).
pub fn sized(tiles: &[Tile], name: &str, size: Size, first: Size) -> Vec<Tile> {
    let mut out = tiles.to_vec();
    if let Some(t) = out.iter_mut().find(|t| t.name == name) {
        let own = ours_of(name).map_or(first, |o| o.sizes[0]);
        t.size = Some(size).filter(|s| *s != own);
    }
    out
}

/// What stands in a row of its own, or two columns until the next that does. By their number.
#[derive(Clone, PartialEq, Debug)]
pub enum Band {
    Wide(usize),
    Columns([Vec<Cell>; 2]),
}

/// In a column: a small tile, or three connections that share one as tall as two.
#[derive(Clone, PartialEq, Debug)]
pub enum Cell {
    One(usize),
    Shared([usize; 3]),
}

impl Cell {
    fn high(&self) -> usize {
        if matches!(self, Cell::One(_)) { 1 } else { 2 }
    }
}

pub fn high(column: &[Cell]) -> usize {
    column.iter().map(Cell::high).sum()
}

/// Each tile has its size, and whether it's a connection (Wi-Fi, Bluetooth, Receiving). Small ones
/// go to the column that's shorter, the left one first, so they're read as they're written: left,
/// right, then the next row. None is moved past a wide one to fill a gap.
pub fn bands(tiles: &[(Size, bool)]) -> Vec<Band> {
    let mut out: Vec<Band> = Vec::new();
    let mut i = 0;
    while i < tiles.len() {
        if tiles[i].0 != Small {
            out.push(Band::Wide(i));
            i += 1;
            continue;
        }
        let cell = if tiles.get(i..i + 3).is_some_and(|t| t.iter().all(|t| *t == (Small, true))) { Cell::Shared([i, i + 1, i + 2]) } else { Cell::One(i) };
        i += if matches!(cell, Cell::One(_)) { 1 } else { 3 };
        if !matches!(out.last(), Some(Band::Columns(_))) {
            out.push(Band::Columns(Default::default()));
        }
        if let Some(Band::Columns([left, right])) = out.last_mut() {
            if high(left) <= high(right) { left.push(cell) } else { right.push(cell) }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn words(tiles: &[Tile]) -> String {
        tiles.iter().map(|t| t.size.map_or(t.name.clone(), |s| format!("{}:{}", t.name, s.word()))).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn without_a_list_there_are_ours() {
        let tiles = read(&Value::Null);
        assert_eq!(words(&tiles), "wifi bluetooth receiving focus microphone brightness sound airpods media dark night-light windows keep-awake power capture screens rotation keyboard vpn timer components");
        assert_eq!(written(&tiles), Value::Null);
        assert!(MOVED.iter().all(|w| ours_of(w).is_some()));
    }

    #[test]
    fn a_list_is_exactly_what_it_says() {
        let said = json!(["dark", { "sound": "medium" }, { "desk-lamp": "large" }, "dark", 5, { "wifi": "huge" }]);
        let tiles = read(&said);
        assert_eq!(words(&tiles), "dark sound:medium desk-lamp:large wifi");
        assert_eq!(written(&tiles), json!(["dark", { "sound": "medium" }, { "desk-lamp": "large" }, "wifi"]));
        assert_eq!(words(&read(&json!([]))), "");
        assert_eq!(written(&[]), json!([]), "none at all is a choice too");
    }

    #[test]
    fn the_form_before_it() {
        let tiles = read(&json!({ "order": ["timer", "capture"], "off": ["vpn", "airpods"] }));
        assert_eq!(words(&tiles), "wifi bluetooth receiving focus microphone brightness sound media dark night-light windows timer capture keep-awake power screens rotation keyboard accessibility components");
        assert_eq!(words(&read(&json!({ "off": ["accessibility"] }))), words(&start()));
    }

    #[test]
    fn a_size_it_cant_have_is_its_own() {
        let of = |name: &str, size| Tile { name: name.into(), size }.size_or(Size::Large);
        assert_eq!(of("sound", Some(Small)), Medium);
        assert_eq!(of("dark", Some(Medium)), Medium);
        assert_eq!(of("dark", None), Small);
        assert_eq!((of("desk-lamp", None), of("desk-lamp", Some(Small))), (Size::Large, Small));
    }

    #[test]
    fn moved_added_sized_and_taken_out() {
        let now = read(&json!(["wifi", "sound", "dark"]));
        assert_eq!(words(&placed(&now, "dark", Some("wifi"))), "dark wifi sound");
        assert_eq!(words(&placed(&now, "wifi", None)), "sound dark wifi");
        assert_eq!(words(&placed(&now, "wifi", Some("wifi"))), "wifi sound dark");
        assert_eq!(words(&placed(&now, "desk-lamp", Some("sound"))), "wifi desk-lamp sound dark");
        assert_eq!(words(&without(&now, "sound")), "wifi dark");
        let big = sized(&now, "dark", Medium, Small);
        assert_eq!(words(&big), "wifi sound dark:medium");
        assert_eq!(words(&placed(&big, "dark", Some("wifi"))), "dark:medium wifi sound", "its size goes with it");
        assert_eq!(words(&sized(&big, "dark", Small, Small)), "wifi sound dark");
    }

    #[test]
    fn components_that_no_line_names() {
        let now = read(&json!(["wifi", "components", "dark", "desk-lamp"]));
        let all = ["desk-lamp".to_string(), "habits".into(), "water".into()];
        assert_eq!(words(&named(&now, &all)), "wifi habits water dark desk-lamp");
        // Before one of them is before all of them.
        assert_eq!(words(&placed(&now, "dark", Some("habits"))), "wifi dark components desk-lamp");
        assert_eq!(words(&without(&named(&now, &all), "habits")), "wifi water dark desk-lamp");
    }

    #[test]
    fn they_stand_as_written() {
        use Band::{Columns, Wide};
        use Cell::{One, Shared};
        let of = |sizes: &[Size]| bands(&sizes.iter().map(|s| (*s, false)).collect::<Vec<_>>());
        assert_eq!(
            of(&[Small, Small, Small, Medium, Small, Size::Large, Small, Small]),
            [Columns([vec![One(0), One(2)], vec![One(1)]]), Wide(3), Columns([vec![One(4)], vec![]]), Wide(5), Columns([vec![One(6)], vec![One(7)]])]
        );
        assert!(of(&[]).is_empty());
        // Three connections share one, as tall as the two beside it; two have one each.
        let (c, o) = ((Small, true), (Small, false));
        assert_eq!(bands(&[c, c, c, o, o, o]), [Columns([vec![Shared([0, 1, 2]), One(5)], vec![One(3), One(4)]])]);
        assert_eq!(bands(&[c, c, o]), [Columns([vec![One(0), One(2)], vec![One(1)]])]);
        assert_eq!(bands(&[o, c, c, c, o]), [Columns([vec![One(0), One(4)], vec![Shared([1, 2, 3])]])]);
        assert_eq!(bands(&[(Medium, true), c, c]), [Wide(0), Columns([vec![One(1)], vec![One(2)]])]);
    }
}
