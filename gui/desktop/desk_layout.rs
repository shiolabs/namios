//! Desktop icon logic, apart from drawing: grid placement, name wrapping,
//! saved positions, sort order, arrow keys and copied-file parsing.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Logical pixels.
pub const ICON: f32 = 64.;
pub const CELL_W: f32 = 104.;
pub const CELL_H: f32 = 112.;
pub const LABEL_W: f32 = 96.;
pub const LINE: f32 = 15.;
pub const ICON_TOP: f32 = 6.;
pub const LABEL_GAP: f32 = 4.;

/// (column counted from the right, row from the top).
pub type Cell = (i32, i32);

/// Logical pixels, clear of the bar and dock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

pub fn grid(area: Area) -> (i32, i32) {
    let fit = |room: f32, cell: f32| ((room / cell).floor() as i32).max(1);
    (fit(area.right - area.left, CELL_W), fit(area.bottom - area.top, CELL_H))
}

pub fn origin(area: Area, cell: Cell) -> (f32, f32) {
    (area.right - (cell.0 + 1) as f32 * CELL_W, area.top + cell.1 as f32 * CELL_H)
}

pub fn nearest(area: Area, x: f32, y: f32) -> Cell {
    let (cols, rows) = grid(area);
    let c = ((area.right - x) / CELL_W - 1.).round() as i32;
    let r = ((y - area.top) / CELL_H).round() as i32;
    (c.clamp(0, cols - 1), r.clamp(0, rows - 1))
}

pub fn cell_at(area: Area, x: f32, y: f32) -> Option<Cell> {
    let (cols, rows) = grid(area);
    if x > area.right || y < area.top {
        return None;
    }
    let c = ((area.right - x) / CELL_W).floor() as i32;
    let r = ((y - area.top) / CELL_H).floor() as i32;
    (c < cols && r < rows).then_some((c, r))
}

/// Returns (left, top, right, bottom).
pub fn hit(area: Area, cell: Cell, lines: usize) -> (f32, f32, f32, f32) {
    let (x, y) = origin(area, cell);
    let middle = x + CELL_W / 2.;
    let picture = (middle - ICON / 2. - 4., y + ICON_TOP - 4., middle + ICON / 2. + 4., y + ICON_TOP + ICON + 2.);
    let name_bottom = y + ICON_TOP + ICON + LABEL_GAP + LINE * lines.max(1) as f32 + 2.;
    (picture.0.min(middle - LABEL_W / 2.), picture.1, picture.2.max(middle + LABEL_W / 2.), name_bottom)
}

pub fn crosses(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

/// Down the rightmost column, then the next one left.
fn in_order(grid: (i32, i32)) -> impl Iterator<Item = Cell> {
    (0..grid.0).flat_map(move |c| (0..grid.1).map(move |r| (c, r)))
}

/// Saved cells win if free and not `blocked`; the rest fill in order. Overflow shares the last cell.
pub fn place(names: &[String], kept: &HashMap<String, Cell>, grid: (i32, i32), blocked: &dyn Fn(Cell) -> bool) -> Vec<Cell> {
    let on = |c: Cell| c.0 >= 0 && c.1 >= 0 && c.0 < grid.0 && c.1 < grid.1;
    let mut taken: HashSet<Cell> = HashSet::new();
    let mut cells: Vec<Option<Cell>> = names
        .iter()
        .map(|n| {
            let at = kept.get(n).copied().filter(|c| on(*c) && !blocked(*c) && !taken.contains(c))?;
            taken.insert(at);
            Some(at)
        })
        .collect();
    let mut free = in_order(grid).filter(|c| !blocked(*c));
    let last = (grid.0 - 1, grid.1 - 1);
    for cell in cells.iter_mut().filter(|c| c.is_none()) {
        let next = free.by_ref().find(|c| !taken.contains(c)).unwrap_or(last);
        taken.insert(next);
        *cell = Some(next);
    }
    cells.into_iter().map(|c| c.unwrap_or(last)).collect()
}

/// A blocked or taken target falls back to the nearest free cell.
pub fn moved(cells: &[Cell], moving: &[usize], by: (i32, i32), grid: (i32, i32), blocked: &dyn Fn(Cell) -> bool) -> Vec<Cell> {
    let mut now = cells.to_vec();
    let mut taken: HashSet<Cell> = cells.iter().enumerate().filter(|(i, _)| !moving.contains(i)).map(|(_, c)| *c).collect();
    for &i in moving {
        let Some(from) = cells.get(i) else { continue };
        let wanted = ((from.0 + by.0).clamp(0, grid.0 - 1), (from.1 + by.1).clamp(0, grid.1 - 1));
        let to = if !taken.contains(&wanted) && !blocked(wanted) {
            wanted
        } else {
            in_order(grid).filter(|c| !taken.contains(c) && !blocked(*c)).min_by_key(|c| (c.0 - wanted.0).pow(2) + (c.1 - wanted.1).pow(2)).unwrap_or(*from)
        };
        taken.insert(to);
        now[i] = to;
    }
    now
}

/// Packs icons into the first cells, keeping their reading order.
pub fn cleaned_up(cells: &[Cell], grid: (i32, i32), blocked: &dyn Fn(Cell) -> bool) -> Vec<Cell> {
    let mut order: Vec<usize> = (0..cells.len()).collect();
    order.sort_by_key(|&i| cells[i]);
    let mut free = in_order(grid).filter(|c| !blocked(*c));
    let last = (grid.0 - 1, grid.1 - 1);
    let mut now = cells.to_vec();
    for i in order {
        now[i] = free.next().unwrap_or(last);
    }
    now
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// Prefers the same row or column.
pub fn step(cells: &[Cell], from: usize, way: Way) -> Option<usize> {
    let at = *cells.get(from)?;
    cells
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != from)
        .filter_map(|(i, c)| {
            let (along, across) = match way {
                Way::Down => (c.1 - at.1, c.0 - at.0),
                Way::Up => (at.1 - c.1, c.0 - at.0),
                Way::Left => (c.0 - at.0, c.1 - at.1),
                Way::Right => (at.0 - c.0, c.1 - at.1),
            };
            (along > 0).then_some((across.abs(), along, i))
        })
        .min()
        .map(|(_, _, i)| i)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    None,
    Name,
    Kind,
    Date,
}

impl Sort {
    pub fn word(self) -> &'static str {
        match self {
            Sort::None => "none",
            Sort::Name => "name",
            Sort::Kind => "kind",
            Sort::Date => "date",
        }
    }

    pub fn of(word: &str) -> Sort {
        match word {
            "name" => Sort::Name,
            "kind" => Sort::Kind,
            "date" => Sort::Date,
            _ => Sort::None,
        }
    }
}

pub struct Sortable<'a> {
    pub name: &'a str,
    pub folder: bool,
    pub kind: &'a str,
    /// Unix seconds.
    pub modified: u64,
}

/// Case-insensitive; digit runs compare by value.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(d) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(d);
                        it.next();
                    }
                    n
                };
                let (x, y) = (take(&mut a), take(&mut b));
                let (xs, ys) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let by = xs.len().cmp(&ys.len()).then_with(|| xs.cmp(ys)).then_with(|| x.len().cmp(&y.len()));
                if by != Ordering::Equal {
                    return by;
                }
            }
            (Some(x), Some(y)) => {
                let by = x.to_lowercase().cmp(y.to_lowercase());
                if by != Ordering::Equal {
                    return by;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// `Sort::None` orders by name, which decides where unplaced icons go.
pub fn sorted(files: &[Sortable], sort: Sort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by(|&i, &j| {
        let (a, b) = (&files[i], &files[j]);
        let by = match sort {
            Sort::Kind => b.folder.cmp(&a.folder).then_with(|| a.kind.cmp(b.kind)),
            Sort::Date => b.modified.cmp(&a.modified),
            Sort::None | Sort::Name => Ordering::Equal,
        };
        by.then_with(|| natural(a.name, b.name))
    });
    order
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub sort: Sort,
    pub at: HashMap<String, Cell>,
}

/// A `sort <word>` line, then `column row name` per icon.
pub fn kept_of(text: &str) -> Kept {
    let mut kept = Kept::default();
    for line in text.lines() {
        if let Some(word) = line.strip_prefix("sort ") {
            kept.sort = Sort::of(word.trim());
            continue;
        }
        let mut parts = line.splitn(3, ' ');
        let (Some(c), Some(r), Some(name)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if let (Ok(c), Ok(r)) = (c.parse(), r.parse()) {
            if !name.is_empty() {
                kept.at.insert(name.to_string(), (c, r));
            }
        }
    }
    kept
}

pub fn kept_text(kept: &Kept) -> String {
    let mut lines: Vec<(Cell, &String)> = kept.at.iter().filter(|(n, _)| !n.contains('\n')).map(|(n, c)| (*c, n)).collect();
    lines.sort();
    let mut text = format!("sort {}\n", kept.sort.word());
    for ((c, r), name) in lines {
        text += &format!("{c} {r} {name}\n");
    }
    text
}

/// Breaks after a space, dash or underscore if possible; overflow is cut in the middle to keep the extension.
pub fn lines(name: &str, width: f32, most: usize, measure: &dyn Fn(&str) -> f32) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest: &str = name;
    while !rest.is_empty() {
        if out.len() + 1 == most || measure(rest) <= width {
            let last = if measure(rest) <= width { rest.to_string() } else { cut_middle(rest, width, measure) };
            out.push(last);
            break;
        }
        let ends: Vec<usize> = rest.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let fits = ends.iter().copied().take_while(|&e| measure(rest[..e].trim_end()) <= width).last().unwrap_or(ends[0]);
        let at_break = ends.iter().copied().filter(|&e| e <= fits && e < rest.len()).filter(|&e| rest[e..].starts_with(' ') || rest[..e].ends_with([' ', '-', '_'])).last();
        let end = at_break.unwrap_or(fits);
        out.push(rest[..end].trim_end().to_string());
        rest = rest[end..].trim_start();
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

pub fn cut_middle(text: &str, width: f32, measure: &dyn Fn(&str) -> f32) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (mut head, mut tail) = (0usize, 0usize);
    let make = |h: usize, t: usize| format!("{}…{}", chars[..h].iter().collect::<String>(), chars[chars.len() - t..].iter().collect::<String>());
    loop {
        let mut grew = false;
        if head + tail < chars.len() && measure(&make(head, tail + 1)) <= width {
            tail += 1;
            grew = true;
        }
        if head + tail < chars.len() && measure(&make(head + 1, tail)) <= width {
            head += 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    make(head, tail)
}

pub fn free_name(name: &str, folder: bool, taken: &dyn Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if !folder && dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    // "notes 2.txt" copies to "notes 3.txt", not "notes 2 2.txt".
    let (stem, from) = match stem.rsplit_once(' ') {
        // Only if the unnumbered name exists: "holidays 2026.pdf" is not a copy.
        Some((before, n)) if n.parse::<u32>().is_ok_and(|n| n >= 2) && taken(&format!("{before}{ext}")) => (before, n.parse::<u32>().unwrap_or(1) + 1),
        _ => (stem, 2),
    };
    (from..).map(|n| format!("{stem} {n}{ext}")).find(|n| !taken(n)).unwrap_or_else(|| name.to_string())
}

/// Whole name for folders and dot-files.
pub fn stem_end(name: &str, folder: bool) -> usize {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !folder => dot,
        _ => name.len(),
    }
}

/// None if it isn't an app launcher (other type, a link, or hidden).
pub fn launcher_of(text: &str) -> Option<(String, Option<String>)> {
    let start = text.find("[Desktop Entry]")?;
    let main = &text[start + "[Desktop Entry]".len()..];
    let main = main.find("\n[").map_or(main, |end| &main[..end]);
    let field = |key: &str| main.lines().find_map(|l| l.trim().strip_prefix(key)?.trim_start().strip_prefix('=').map(|v| v.trim().to_string()));
    if field("Type").is_some_and(|t| t != "Application") || field("Hidden").as_deref() == Some("true") {
        return None;
    }
    let name = field("Name").filter(|n| !n.is_empty())?;
    Some((name, field("Icon").filter(|i| !i.is_empty())))
}

pub fn bad_name(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("A name can't be empty.")
    } else if name.contains('/') {
        Some("A name can't contain \"/\".")
    } else if name == "." || name == ".." {
        Some("That name is reserved by the system.")
    } else if name.contains('\n') {
        Some("A name can't contain a line break.")
    } else {
        None
    }
}

/// text/uri-list or x-special/gnome-copied-files; returns (cut, paths).
pub fn copied_files(text: &str) -> (bool, Vec<PathBuf>) {
    let mut cut = false;
    let mut files = Vec::new();
    for (i, line) in text.lines().map(str::trim).enumerate() {
        if i == 0 && (line == "cut" || line == "copy") {
            cut = line == "cut";
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Some(path) = path_of_uri(line) {
            files.push(path);
        }
    }
    (cut, files)
}

pub fn path_of_uri(uri: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = uri.strip_prefix("file://")?;
    let rest = &rest[rest.find('/')?..];
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

/// None when set to the home folder: xdg-user-dirs' way of disabling it.
pub fn desktop_folder(user_dirs: Option<&str>, home: &Path) -> Option<PathBuf> {
    let said = user_dirs.and_then(|text| {
        text.lines().filter(|l| !l.trim_start().starts_with('#')).find_map(|l| {
            let value = l.trim().strip_prefix("XDG_DESKTOP_DIR=")?.trim().trim_matches('"');
            Some(match value.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(value),
            })
        })
    });
    let folder = said.filter(|p| p.is_absolute()).unwrap_or_else(|| home.join("Desktop"));
    let same = |a: &Path, b: &Path| a.components().eq(b.components());
    (!same(&folder, home)).then_some(folder)
}

/// From globs2 (`weight:type:glob`): highest weight wins.
#[derive(Default)]
pub struct Globs {
    by_ext: HashMap<String, (u32, String)>,
    by_name: HashMap<String, String>,
    icons: HashMap<String, String>,
    generic: HashMap<String, String>,
}

impl Globs {
    pub fn add_globs2(&mut self, text: &str) {
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut parts = line.split(':');
            let (Some(weight), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let weight: u32 = weight.parse().unwrap_or(50);
            if let Some(ext) = glob.strip_prefix("*.").filter(|e| !e.contains(['*', '?', '['])) {
                let ext = ext.to_lowercase();
                let better = self.by_ext.get(&ext).is_none_or(|(w, _)| weight > *w);
                if better {
                    self.by_ext.insert(ext, (weight, mime.to_string()));
                }
            } else if !glob.contains(['*', '?', '[']) {
                self.by_name.entry(glob.to_string()).or_insert_with(|| mime.to_string());
            }
        }
    }

    pub fn add_icons(&mut self, text: &str, generic: bool) {
        for (mime, icon) in text.lines().filter_map(|l| l.split_once(':')) {
            let map = if generic { &mut self.generic } else { &mut self.icons };
            map.entry(mime.to_string()).or_insert_with(|| icon.trim().to_string());
        }
    }

    /// Longest known extension wins ("x.tar.gz").
    pub fn mime_of(&self, name: &str) -> Option<&str> {
        if let Some(m) = self.by_name.get(name) {
            return Some(m);
        }
        let lower = name.to_lowercase();
        lower.char_indices().filter(|(i, c)| *c == '.' && *i > 0).find_map(|(i, _)| self.by_ext.get(&lower[i + 1..]).map(|(_, m)| m.as_str()))
    }

    pub fn icon_names(&self, mime: &str) -> Vec<String> {
        let mut names = Vec::new();
        if let Some(i) = self.icons.get(mime) {
            names.push(i.clone());
        }
        names.push(mime.replace('/', "-"));
        if let Some(g) = self.generic.get(mime) {
            names.push(g.clone());
        }
        let media = mime.split('/').next().unwrap_or("");
        if matches!(media, "audio" | "image" | "video" | "font" | "text") {
            names.push(format!("{media}-x-generic"));
        }
        names.push(if media == "text" { "text-x-generic".into() } else { "application-x-generic".into() });
        names.dedup();
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Area {
        Area { left: 0., top: 30., right: CELL_W * 3. + 10., bottom: 30. + CELL_H * 2. + 5. }
    }

    #[test]
    fn the_grid_starts_top_right_and_goes_down_then_left() {
        let a = area();
        assert_eq!(grid(a), (3, 2));
        assert_eq!(origin(a, (0, 0)), (a.right - CELL_W, 30.));
        assert_eq!(origin(a, (0, 1)), (a.right - CELL_W, 30. + CELL_H));
        assert_eq!(origin(a, (1, 0)), (a.right - 2. * CELL_W, 30.));
        let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        assert_eq!(place(&names, &HashMap::new(), grid(a), &|_| false), vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
        assert_eq!(grid(Area { left: 0., top: 0., right: 10., bottom: 10. }), (1, 1));
    }

    #[test]
    fn a_point_is_in_its_square_and_a_corner_goes_to_the_nearest() {
        let a = area();
        let (x, y) = origin(a, (1, 1));
        assert_eq!(cell_at(a, x + 5., y + 5.), Some((1, 1)));
        assert_eq!(cell_at(a, a.right + 1., y), None);
        assert_eq!(nearest(a, x + 20., y - 30.), (1, 1));
        assert_eq!(nearest(a, -500., 9000.), (2, 1));
    }

    #[test]
    fn where_each_was_put_is_kept_and_the_rest_fill_in() {
        let names: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let mut kept = HashMap::new();
        kept.insert("b".to_string(), (0, 0));
        kept.insert("c".to_string(), (5, 5)); // off the grid now
        let cells = place(&names, &kept, (3, 2), &|_| false);
        assert_eq!(cells, vec![(0, 1), (0, 0), (1, 0)]);
        let cells = place(&names, &kept, (3, 2), &|c| c == (0, 0));
        assert_eq!(cells, vec![(0, 1), (1, 0), (1, 1)]);
        let many: Vec<String> = (0..8).map(|i| i.to_string()).collect();
        assert_eq!(place(&many, &HashMap::new(), (3, 2), &|_| false)[7], (2, 1));
    }

    #[test]
    fn icons_dragged_together_keep_together_and_land_free() {
        let cells = vec![(0, 0), (0, 1), (1, 0)];
        // The third icon blocks the first's target.
        let now = moved(&cells, &[0, 1], (1, 0), (3, 3), &|_| false);
        assert_eq!(now[1], (1, 1));
        assert_ne!(now[0], (1, 0));
        assert_eq!(now[2], (1, 0));
        let now = moved(&cells, &[2], (9, 9), (3, 3), &|_| false);
        assert_eq!(now[2], (2, 2));
    }

    #[test]
    fn clean_up_fills_the_first_squares_in_reading_order() {
        let cells = vec![(2, 1), (0, 1), (1, 0)];
        assert_eq!(cleaned_up(&cells, (3, 2), &|_| false), vec![(1, 0), (0, 0), (0, 1)]);
    }

    #[test]
    fn arrows_go_to_the_nearest_that_way() {
        let cells = vec![(0, 0), (0, 1), (1, 0), (1, 2)];
        assert_eq!(step(&cells, 0, Way::Down), Some(1));
        assert_eq!(step(&cells, 1, Way::Up), Some(0));
        assert_eq!(step(&cells, 0, Way::Left), Some(2));
        assert_eq!(step(&cells, 2, Way::Right), Some(0));
        assert_eq!(step(&cells, 0, Way::Right), None);
        assert_eq!(step(&cells, 1, Way::Left), Some(2));
    }

    #[test]
    fn sorted_by_name_kind_and_date() {
        let f = |name, folder, kind, modified| Sortable { name, folder, kind, modified };
        let files = [f("b 10.txt", false, "text/plain", 3), f("b 9.txt", false, "text/plain", 1), f("Zed", true, "inode/directory", 2), f("a.png", false, "image/png", 4)];
        assert_eq!(sorted(&files, Sort::Name), vec![3, 1, 0, 2]);
        assert_eq!(sorted(&files, Sort::Kind), vec![2, 3, 1, 0]);
        assert_eq!(sorted(&files, Sort::Date), vec![3, 0, 2, 1]);
        assert_eq!(natural("File 2", "file 10"), Ordering::Less);
        assert_eq!(natural("a", "A"), Ordering::Equal);
    }

    #[test]
    fn positions_are_remembered_there_and_back() {
        let mut kept = Kept { sort: Sort::Kind, at: HashMap::new() };
        kept.at.insert("Screenshot 1.png".into(), (0, 3));
        kept.at.insert("a b c".into(), (2, 0));
        let text = kept_text(&kept);
        assert!(text.starts_with("sort kind\n"));
        assert_eq!(kept_of(&text), kept);
        assert_eq!(kept_of("junk\n1 x y\n"), Kept::default());
    }

    #[test]
    fn a_name_in_two_lines_cut_in_its_middle() {
        let measure = |s: &str| s.chars().count() as f32 * 10.;
        assert_eq!(lines("short.txt", 100., 2, &measure), vec!["short.txt"]);
        assert_eq!(lines("my holiday photos.zip", 100., 2, &measure), vec!["my holiday", "photos.zip"]);
        assert_eq!(lines("my holiday photos from the beach.zip", 100., 2, &measure), vec!["my holiday", "phot…h.zip"]);
        assert_eq!(lines("Screenshot from 2026-11-13.png", 160., 2, &measure), vec!["Screenshot from", "2026-11-13.png"]);
        let two = lines("abcdefghijklmnopqrstuvwxyz.pdf", 100., 2, &measure);
        assert_eq!(two[0], "abcdefghij");
        assert!(two[1].ends_with(".pdf") && two[1].contains('…') && measure(&two[1]) <= 100.);
        assert_eq!(lines("abcdefghijklmnopqrstuvwxyz.pdf", 100., 9, &measure).concat(), "abcdefghijklmnopqrstuvwxyz.pdf");
    }

    #[test]
    fn the_name_without_its_extension_is_picked_to_rename() {
        assert_eq!(&"notes.txt"[..stem_end("notes.txt", false)], "notes");
        assert_eq!(&"a.tar.gz"[..stem_end("a.tar.gz", false)], "a.tar");
        assert_eq!(stem_end(".bashrc", false), 7);
        assert_eq!(stem_end("my.folder", true), 9);
    }

    #[test]
    fn a_launcher_is_its_app() {
        let chrome = "[Desktop Entry]\nVersion=1.0\nName=YouTube Music\nExec=chrome --app-id=x\nIcon=chrome-x-Default\nType=Application\n\n[Desktop Action New]\nName=New Window\n";
        assert_eq!(launcher_of(chrome), Some(("YouTube Music".into(), Some("chrome-x-Default".into()))));
        assert_eq!(launcher_of("[Desktop Entry]\nType=Link\nName=Site\nURL=https://x\n"), None);
        assert_eq!(launcher_of("[Desktop Entry]\nName=Gone\nHidden=true\n"), None);
        assert_eq!(launcher_of("just text"), None);
    }

    #[test]
    fn new_names_dont_take_ones_there() {
        let there = ["untitled folder", "untitled folder 2", "notes.txt", "notes 2.txt"];
        let taken = |n: &str| there.contains(&n);
        assert_eq!(free_name("untitled folder", true, &taken), "untitled folder 3");
        assert_eq!(free_name("notes.txt", false, &taken), "notes 3.txt");
        assert_eq!(free_name("notes 2.txt", false, &taken), "notes 3.txt");
        assert_eq!(free_name("other.txt", false, &taken), "other.txt");
        assert_eq!(free_name(".hidden", false, &|n| n == ".hidden"), ".hidden 2");
        assert_eq!(free_name("holidays 2026.pdf", false, &|n| n == "holidays 2026.pdf"), "holidays 2026 2.pdf");
        assert_eq!(bad_name("a/b"), Some("A name can't contain \"/\"."));
        assert_eq!(bad_name("  "), Some("A name can't be empty."));
        assert_eq!(bad_name("fine"), None);
    }

    #[test]
    fn copied_files_from_the_clipboard() {
        let (cut, files) = copied_files("cut\nfile:///home/a/My%20File.txt\nfile:///tmp/b\n");
        assert!(cut);
        assert_eq!(files, vec![PathBuf::from("/home/a/My File.txt"), PathBuf::from("/tmp/b")]);
        let (cut, files) = copied_files("# a comment\r\nfile://localhost/x%C3%A6.png\r\n");
        assert!(!cut);
        assert_eq!(files, vec![PathBuf::from("/xæ.png")]);
        assert_eq!(path_of_uri("https://x"), None);
    }

    #[test]
    fn the_desktop_folder_as_user_dirs_says() {
        let home = Path::new("/home/a");
        assert_eq!(desktop_folder(None, home), Some(PathBuf::from("/home/a/Desktop")));
        assert_eq!(desktop_folder(Some("# x\nXDG_DESKTOP_DIR=\"$HOME/Skrivebord\"\n"), home), Some(PathBuf::from("/home/a/Skrivebord")));
        assert_eq!(desktop_folder(Some("XDG_DESKTOP_DIR=\"/data/desk\""), home), Some(PathBuf::from("/data/desk")));
        assert_eq!(desktop_folder(Some("XDG_DESKTOP_DIR=\"$HOME/\""), home), None);
    }

    #[test]
    fn a_files_kind_and_its_icons() {
        let mut g = Globs::default();
        g.add_globs2("# comment\n50:image/png:*.png\n50:application/gzip:*.gz\n50:application/x-compressed-tar:*.tar.gz\n10:text/x-makefile:Makefile\n");
        g.add_icons("application/x-compressed-tar:package-x-generic\n", true);
        assert_eq!(g.mime_of("Shot.PNG"), Some("image/png"));
        assert_eq!(g.mime_of("a.tar.gz"), Some("application/x-compressed-tar"));
        assert_eq!(g.mime_of("Makefile"), Some("text/x-makefile"));
        assert_eq!(g.mime_of(".png"), None);
        assert_eq!(g.icon_names("image/png"), vec!["image-png", "image-x-generic", "application-x-generic"]);
        assert_eq!(g.icon_names("application/x-compressed-tar")[1], "package-x-generic");
    }
}
