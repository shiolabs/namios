//! Tesseract's words (its TSV), in reading order, each with where it is and what follows it: what
//! selecting text in a picture needs. For the frozen screen (text_screen.rs) and Quick Look
//! (namios-files' nami-image-text.js, through `nami-desktop read-text`).

use serde::Serialize;

/// In the picture's pixels.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Word {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    /// Between it and the next: a space, a new line, or nothing (Chinese, Japanese).
    pub after: &'static str,
}

struct Line {
    words: Vec<(Word, f32)>,
}

impl Line {
    fn left(&self) -> f32 {
        self.words.iter().map(|(w, _)| w.x).fold(f32::MAX, f32::min)
    }
    fn right(&self) -> f32 {
        self.words.iter().map(|(w, _)| w.x + w.w).fold(0., f32::max)
    }
    fn top(&self) -> f32 {
        self.words.iter().map(|(w, _)| w.y).fold(f32::MAX, f32::min)
    }
    fn bottom(&self) -> f32 {
        self.words.iter().map(|(w, _)| w.y + w.h).fold(0., f32::max)
    }
    fn height(&self) -> f32 {
        (self.bottom() - self.top()).max(1.)
    }
    /// An icon read as a letter or a sign isn't text.
    fn is_text(&self) -> bool {
        let letters: usize = self.words.iter().map(|(w, _)| w.text.chars().filter(|c| c.is_alphanumeric()).count()).sum();
        letters > 1 || (letters == 1 && self.words.iter().any(|(w, sure)| *sure >= 90. && w.text.chars().any(|c| c.is_numeric() || is_dense(c))))
    }
}

/// Written without spaces between words.
fn is_dense(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
}

/// `scale`: how much larger than the picture it was read at.
pub fn of_tsv(tsv: &str, scale: f32) -> Vec<Word> {
    let mut lines: Vec<(String, Line)> = Vec::new();
    for row in tsv.lines() {
        let f: Vec<&str> = row.splitn(12, '\t').collect();
        if f.len() < 12 || f[0] != "5" {
            continue;
        }
        let n = |i: usize| f[i].parse::<f32>().unwrap_or(-1.);
        let (sure, text) = (n(10), f[11].trim());
        if sure < 50. || text.is_empty() || n(8) <= 0. || n(9) <= 0. {
            continue;
        }
        let word = Word { x: n(6) / scale, y: n(7) / scale, w: n(8) / scale, h: n(9) / scale, text: text.into(), after: "" };
        let key = f[1..5].join(" ");
        match lines.last_mut() {
            Some((k, line)) if *k == key => line.words.push((word, sure)),
            _ => lines.push((key, Line { words: vec![(word, sure)] })),
        }
    }
    let lines = joined(lines.into_iter().map(|(_, l)| l).collect());
    ordered(lines.into_iter().filter(Line::is_text).collect())
}

/// Pieces of one line that Tesseract took apart: beside each other, a word's gap between them.
fn joined(mut lines: Vec<Line>) -> Vec<Line> {
    lines.sort_by(|a, b| a.left().total_cmp(&b.left()));
    let mut out: Vec<Line> = Vec::new();
    for line in lines {
        let beside = out.iter_mut().find(|l| {
            let both = l.bottom().min(line.bottom()) - l.top().max(line.top());
            let gap = line.left() - l.right();
            both > 0.6 * l.height().max(line.height()) && gap > -0.3 * line.height() && gap < 0.9 * line.height()
        });
        match beside {
            Some(l) => l.words.extend(line.words),
            None => out.push(line),
        }
    }
    out
}

/// Lines under each other are one block, and so is a list, its lines further apart with one left
/// edge; blocks go from the top, and those beside each other
/// from the left. So a column is read to its end before the next.
fn ordered(mut lines: Vec<Line>) -> Vec<Word> {
    lines.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let mut blocks: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        let above = blocks.iter_mut().filter(|b| {
            let l = &b[b.len() - 1];
            let across = l.right().min(line.right()) - l.left().max(line.left());
            let (gap, tall) = (line.top() - l.bottom(), l.height().max(line.height()));
            let room = if (l.left() - line.left()).abs() < 0.6 * tall { 2.8 } else { 1.1 };
            across > 0. && gap > -0.4 * tall && gap < room * tall && tall < 1.8 * l.height().min(line.height())
        });
        // Under the one that's nearest its left edge.
        match above.min_by(|a, b| (a[a.len() - 1].left() - line.left()).abs().total_cmp(&(b[b.len() - 1].left() - line.left()).abs())) {
            Some(b) => b.push(line),
            None => blocks.push(vec![line]),
        }
    }
    let mut heights: Vec<f32> = blocks.iter().flatten().map(Line::height).collect();
    heights.sort_by(f32::total_cmp);
    let row = heights.get(heights.len() / 2).copied().unwrap_or(1.);
    blocks.sort_by_cached_key(|b| ((b[0].top() / row).round() as i64, b[0].left().round() as i64));
    let mut out: Vec<Word> = Vec::new();
    let mut long = false;
    for block in blocks {
        let this = block.len() > 1;
        if let Some(last) = out.last_mut() {
            last.after = if long || this { "\n\n" } else { "\n" };
        }
        long = this;
        let n = block.len();
        for (i, line) in block.into_iter().enumerate() {
            // As high as the line, each of them: what's selected is one even band. Not in a line
            // that slants, or has a picture's worth of height in it.
            let (top, tall) = (line.top(), line.height());
            let highest = line.words.iter().map(|(w, _)| w.h).fold(0., f32::max);
            let even = tall < 1.6 * highest;
            let mut words: Vec<Word> = line.words.into_iter().map(|(w, _)| if even { Word { y: top, h: tall, ..w } } else { w }).collect();
            for at in 0..words.len() {
                let next = words.get(at + 1).and_then(|w| w.text.chars().next());
                words[at].after = match next {
                    Some(n) if is_dense(n) && words[at].text.chars().last().is_some_and(is_dense) => "",
                    Some(_) => " ",
                    None if i + 1 < n => "\n",
                    None => "",
                };
            }
            out.extend(words);
        }
    }
    out
}

/// From one word to another, both taken, whichever comes first.
pub fn between(words: &[Word], a: usize, b: usize) -> String {
    let (a, b) = (a.min(b), a.max(b).min(words.len().saturating_sub(1)));
    let mut out = String::new();
    for (i, w) in words.iter().enumerate().take(b + 1).skip(a) {
        out.push_str(&w.text);
        if i < b {
            out.push_str(w.after);
        }
    }
    out
}

/// Those with their middle in a box, a line's end kept where one is.
pub fn within(words: &[Word], x: f32, y: f32, w: f32, h: f32) -> String {
    let mut out = String::new();
    let mut gap = "";
    for word in words {
        let (cx, cy) = (word.x + word.w / 2., word.y + word.h / 2.);
        if cx >= x && cx <= x + w && cy >= y && cy <= y + h {
            if !out.is_empty() {
                out.push_str(gap);
            }
            out.push_str(&word.text);
            gap = word.after;
        } else if word.after.len() > gap.len() || word.after.starts_with('\n') && !gap.starts_with('\n') {
            gap = word.after;
        }
    }
    out
}

fn away(word: &Word, x: f32, y: f32) -> (f32, f32) {
    ((word.x - x).max(x - word.x - word.w).max(0.), (word.y - y).max(y - word.y - word.h).max(0.))
}

/// The word under a point, with a little around it.
pub fn at(words: &[Word], x: f32, y: f32) -> Option<usize> {
    let near = |w: &Word| {
        let (dx, dy) = away(w, x, y);
        dx <= 0.25 * w.h && dy <= 0.3 * w.h
    };
    words.iter().position(|w| away(w, x, y) == (0., 0.)).or_else(|| words.iter().position(near))
}

/// The word a drag has come to: its line counts more than how far along it is.
pub fn nearest(words: &[Word], x: f32, y: f32) -> Option<usize> {
    let far = |w: &Word| {
        let (dx, dy) = away(w, x, y);
        dx + 4. * dy
    };
    (0..words.len()).min_by(|a, b| far(&words[*a]).total_cmp(&far(&words[*b])))
}

/// First and last word of the line a word is on.
pub fn line(words: &[Word], i: usize) -> (usize, usize) {
    let ends = |w: &Word| w.after.starts_with('\n');
    let from = words[..i].iter().rposition(ends).map_or(0, |p| p + 1);
    let to = words[i..].iter().position(ends).map_or(words.len() - 1, |p| i + p);
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(line: u32, x: u32, y: u32, w: u32, text: &str) -> String {
        format!("5\t1\t1\t1\t{line}\t1\t{x}\t{y}\t{w}\t20\t95.0\t{text}\n")
    }

    fn two_columns() -> Vec<Word> {
        // Read across, as Tesseract gives them.
        let tsv = [row(1, 0, 0, 40, "One"), row(1, 50, 0, 40, "two"), row(2, 400, 2, 40, "Five"), row(3, 0, 30, 60, "three"), row(3, 70, 30, 40, "four"), row(4, 400, 32, 40, "six")].concat();
        of_tsv(&tsv, 2.)
    }

    #[test]
    fn a_column_is_read_to_its_end() {
        let words = two_columns();
        assert_eq!(between(&words, 0, 99), "One two\nthree four\n\nFive\nsix");
        assert_eq!((words[1].x, words[1].w, words[1].h), (25., 20., 10.));
    }

    #[test]
    fn a_sidebar_isnt_mixed_with_what_is_beside_it() {
        let rows = |y: u32, l: u32, a: &str, b: &str| [row(l, 0, y, 60, a), row(l + 1, 300, y + 1, 60, b)].concat();
        let tsv = [rows(0, 1, "Sound", "Search"), rows(65, 3, "Power", "Clipboard"), rows(130, 5, "Desktop", "Calendar")].concat();
        assert_eq!(between(&of_tsv(&tsv, 1.), 0, 9), "Sound\nPower\nDesktop\n\nSearch\nClipboard\nCalendar");
    }

    #[test]
    fn selected_either_way() {
        let words = two_columns();
        assert_eq!(between(&words, 1, 2), "two\nthree");
        assert_eq!(between(&words, 2, 1), "two\nthree");
        assert_eq!(between(&words, 3, 3), "four");
        assert_eq!(between(&[], 0, 0), "");
    }

    #[test]
    fn a_box_takes_what_is_in_it() {
        let words = two_columns();
        assert_eq!(within(&words, 0., 0., 60., 40.), "One two\nthree four");
        assert_eq!(within(&words, 24., 0., 40., 40.), "two\nfour");
        assert_eq!(within(&words, 190., 0., 60., 40.), "Five\nsix");
        assert_eq!(within(&words, 80., 0., 60., 40.), "");
    }

    #[test]
    fn the_word_under_the_pointer() {
        let words = two_columns();
        assert_eq!(at(&words, 5., 5.), Some(0));
        assert_eq!(at(&words, 100., 5.), None);
        assert_eq!(nearest(&words, 120., 18.), Some(3), "past the line's end: its last");
        assert_eq!(nearest(&[], 1., 1.), None);
        assert_eq!((line(&words, 1), line(&words, 2), line(&words, 5)), ((0, 1), (2, 3), (5, 5)));
    }

    #[test]
    fn a_lines_words_are_as_high_as_it() {
        let word = |x: u32, y: u32, h: u32| format!("5\t1\t1\t1\t1\t1\t{x}\t{y}\t30\t{h}\t95.0\tword\n");
        let boxes = |tsv: String| of_tsv(&tsv, 1.).iter().map(|w| (w.y, w.h)).collect::<Vec<_>>();
        assert_eq!(boxes([word(0, 10, 20), word(40, 16, 18), word(80, 12, 16)].concat()), [(10., 24.); 3]);
        // On a slant they stay where they are.
        assert_eq!(boxes([word(0, 10, 20), word(40, 25, 20), word(80, 40, 20)].concat()), [(10., 20.), (25., 20.), (40., 20.)]);
    }

    #[test]
    fn an_icon_isnt_text() {
        let tsv = [row(1, 0, 0, 20, "®"), row(2, 0, 100, 20, "Q"), row(3, 0, 200, 20, "7"), row(4, 0, 300, 20, "OK")].concat();
        assert_eq!(between(&of_tsv(&tsv, 1.), 0, 99), "7\nOK");
        assert_eq!(of_tsv("5\t1\t1\t1\t1\t1\t0\t0\t9\t9\t12.0\tunsure\nlevel\n", 1.), []);
    }

    #[test]
    fn no_spaces_in_japanese() {
        let tsv = [row(1, 0, 0, 40, "今日"), row(1, 41, 0, 40, "は"), row(1, 90, 0, 40, "nami")].concat();
        assert_eq!(between(&of_tsv(&tsv, 1.), 0, 9), "今日は nami");
    }

    #[test]
    fn a_line_taken_apart_is_one() {
        let tsv = [row(1, 0, 0, 40, "Dear"), row(2, 52, 1, 40, "Ada")].concat();
        assert_eq!(between(&of_tsv(&tsv, 1.), 0, 9), "Dear Ada");
    }
}
