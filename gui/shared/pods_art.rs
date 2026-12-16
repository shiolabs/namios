//! AirPods artwork: namiOS's own flat SVGs (`pods-…` in icons.rs) and the battery ring.

use std::f32::consts::PI;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{AnyElement, BoxShadow, PathBuilder, canvas, div, point, rgb, rgba, svg};

use crate::icons::glyph;
use crate::look::{color, px, text};
use crate::pods::{Charge, LOW, Model, Shape};

#[derive(Clone, Copy)]
pub struct Ink {
    pub track: u32,
    pub fill: u32,
    pub low: u32,
    pub charging: u32,
}

impl Ink {
    pub fn black() -> Ink {
        Ink { track: color::island_track(), fill: color::on_island(), low: color::island_low(), charging: color::island_good() }
    }

    pub fn bar() -> Ink {
        Ink { track: color::line(), fill: color::text(), low: color::bad(), charging: color::good() }
    }

    fn of(&self, c: Charge) -> u32 {
        if c.charging {
            self.charging
        } else if c.percent <= LOW {
            self.low
        } else {
            self.fill
        }
    }
}

/// `along` (0–1) scales the fill for the appear animation.
pub fn ring(charge: Option<Charge>, size: f32, along: f32, ink: Ink) -> AnyElement {
    let part = charge.map_or(0., |c| c.percent.min(100) as f32 / 100. * along.clamp(0., 1.));
    let colour = charge.map_or(ink.track, |c| ink.of(c));
    let painted = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let side: f32 = f32::from(bounds.size.width.min(bounds.size.height));
            let width = (side * 0.11).max(2.);
            let r = side / 2. - width / 2.;
            let (cx, cy) = (f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2., f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.);
            let at = |turn: f32| (cx + (turn * 2. * PI).sin() * r, cy - (turn * 2. * PI).cos() * r);
            let gp = gpui::px;
            let mut t = PathBuilder::stroke(gp(width));
            t.move_to(point(gp(cx), gp(cy - r)));
            t.arc_to(point(gp(r), gp(r)), gp(0.), false, true, point(gp(cx), gp(cy + r)));
            t.arc_to(point(gp(r), gp(r)), gp(0.), false, true, point(gp(cx), gp(cy - r)));
            if let Ok(path) = t.build() {
                window.paint_path(path, rgb(ink.track));
            }
            if part <= 0.005 {
                return;
            }
            let mut s = PathBuilder::stroke(gp(width));
            s.move_to(point(gp(cx), gp(cy - r)));
            if part >= 0.999 {
                s.arc_to(point(gp(r), gp(r)), gp(0.), false, true, point(gp(cx), gp(cy + r)));
                s.arc_to(point(gp(r), gp(r)), gp(0.), false, true, point(gp(cx), gp(cy - r)));
            } else {
                let (x, y) = at(part);
                s.arc_to(point(gp(r), gp(r)), gp(0.), part > 0.5, true, point(gp(x), gp(y)));
            }
            if let Ok(path) = s.build() {
                window.paint_path(path, rgb(colour));
            }
            for (x, y) in [at(0.), at(part)] {
                let d = width / 2.;
                let mut b = PathBuilder::fill();
                b.move_to(point(gp(x - d), gp(y)));
                b.arc_to(point(gp(d), gp(d)), gp(0.), false, true, point(gp(x + d), gp(y)));
                b.arc_to(point(gp(d), gp(d)), gp(0.), false, true, point(gp(x - d), gp(y)));
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, rgb(colour));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(painted)
        .when(charge.is_some_and(|c| c.charging), |d| d.child(glyph("zap", size * 0.42, ink.charging)))
        .into_any_element()
}

pub fn battery(charge: Option<Charge>, name: &str, size: f32, along: f32, ink: Ink, words: u32, quiet: u32) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.))
        .child(ring(charge, size, along, ink))
        .child(div().text_size(px(text::CALLOUT)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(words)).child(charge.map_or("–".to_string(), |c| format!("{}%", c.percent))))
        .when(!name.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(quiet)).child(name.to_string())))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Pro,
    Stem,
    /// `third` selects the 3rd generation's slightly wider case.
    Short { third: bool },
    Max,
    /// A generic glyph instead of a wrong picture.
    Other,
}

const BEATS: &[u16] = &[0x200B, 0x2012];

pub fn look(model: &Model) -> Look {
    if BEATS.contains(&model.id) {
        return Look::Other;
    }
    match model.shape {
        Shape::OverEar => Look::Max,
        Shape::Buds { tips: true, .. } => Look::Pro,
        Shape::Buds { stem, .. } if stem > 1.2 => Look::Stem,
        Shape::Buds { .. } => Look::Short { third: model.id == 0x2013 },
    }
}

/// Status light position as fractions of width and height from the top left.
const LIGHTS: &[(&str, f32, f32)] = &[("pro-case", 0.5, 52. / 84.), ("stem-case", 0.5, 58. / 104.), ("short-case", 0.5, 50. / 76.), ("short3-case", 0.5, 51. / 78.)];

fn aspect(name: &str) -> Option<f32> {
    let svg = crate::icons::pods_svg(&format!("pods-{name}"))?;
    let number = |key: &str| svg.split(key).nth(1)?.split('"').next()?.parse::<f32>().ok();
    Some(number(" width=\"")? / number(" height=\"")?.max(1.))
}

fn shown(name: &str, tall: f32, colour: u32) -> Option<gpui::Div> {
    let wide = tall * aspect(name)?;
    Some(div().w(px(wide)).h(px(tall)).flex_none().child(svg().path(format!("icons/pods-{name}.svg")).w(px(wide)).h(px(tall)).text_color(rgb(colour))))
}

fn other(name: &str, tall: f32, colour: u32) -> gpui::Div {
    div().w(px(tall * 0.8)).h(px(tall)).flex_none().flex().items_center().justify_center().child(glyph(name, tall * 0.62, colour))
}

/// The left bud faces right.
pub fn bud(left: bool, model: &Model, tall: f32, colour: u32) -> gpui::Div {
    let name = match look(model) {
        Look::Pro => if left { "pro-left" } else { "pro-right" },
        Look::Stem => if left { "stem-left" } else { "stem-right" },
        Look::Short { .. } => if left { "short-left" } else { "short-right" },
        Look::Max => return headphones(tall, colour),
        Look::Other => return other("earbuds", tall, colour),
    };
    shown(name, tall, colour).unwrap_or_else(|| other("earbuds", tall, colour))
}

pub fn case(model: &Model, tall: f32, colour: u32, lit: Option<u32>) -> gpui::Div {
    let name = match look(model) {
        Look::Pro => "pro-case",
        Look::Stem => "stem-case",
        Look::Short { third: true } => "short3-case",
        Look::Short { third: false } => "short-case",
        Look::Max | Look::Other => return other("earbuds-case", tall, colour),
    };
    let Some(picture) = shown(name, tall, colour) else { return other("earbuds-case", tall, colour) };
    let picture = picture.relative();
    let (Some(lit), Some(&(_, fx, fy)), Some(aspect)) = (lit, LIGHTS.iter().find(|l| l.0 == name), aspect(name)) else { return picture };
    let (w, dot) = (tall * aspect, (tall * 0.07).max(3.));
    picture.child(
        div()
            .absolute()
            .left(px(fx * w - dot / 2.))
            .top(px(fy * tall - dot / 2.))
            .size(px(dot))
            .rounded_full()
            .bg(rgb(lit))
            .shadow(vec![BoxShadow { color: rgba((lit << 8) | 0xb0).into(), offset: point(gpui::px(0.), gpui::px(0.)), blur_radius: px(dot * 1.6), spread_radius: px(0.), inset: false }]),
    )
}

pub fn headphones(tall: f32, colour: u32) -> gpui::Div {
    shown("max", tall, colour).unwrap_or_else(|| other("headphones", tall, colour))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Left,
    Right,
    Case,
}

pub fn picture(model: &Model, part: Part, tall: f32, colour: u32, lit: Option<u32>) -> gpui::Div {
    match (look(model), part) {
        (Look::Max, _) => headphones(tall, colour),
        (_, Part::Case) => case(model, tall, colour, lit),
        (_, p) => bud(p == Part::Left, model, tall, colour),
    }
}

/// White on a black rounded square, so it reads on light and dark cards.
fn note_svg(model: &Model) -> Option<String> {
    let names: &[&str] = match look(model) {
        Look::Pro => &["pro-left", "pro-right"],
        Look::Stem => &["stem-left", "stem-right"],
        Look::Short { .. } => &["short-left", "short-right"],
        Look::Max => &["max"],
        Look::Other => return None,
    };
    let tall = 64.;
    let wides: Vec<f32> = names.iter().map(|n| aspect(n).map(|a| a * tall)).collect::<Option<_>>()?;
    let gap = 2.;
    let mut x = (100. - wides.iter().sum::<f32>() - gap * (wides.len() - 1) as f32) / 2.;
    let mut inner = String::new();
    for (name, wide) in names.iter().zip(&wides) {
        let drawing = crate::icons::pods_svg(&format!("pods-{name}"))?;
        let body = drawing.split_once('>')?.1;
        let view = drawing.split("viewBox=\"").nth(1)?.split('"').next()?;
        inner.push_str(&format!(r#"<svg x="{x}" y="{}" width="{wide}" height="{tall}" viewBox="{view}">{}"#, (100. - tall) / 2., body.replace(r#"fill="black" mask"#, r#"fill="white" mask"#)));
        x += wide + gap;
    }
    Some(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><rect width="100" height="100" rx="22.5" fill="#000"/>{inner}</svg>"##))
}

/// Cached in ~/.cache/nami-desktop/pods, 40 pt at the current scale.
pub fn note_picture(model: &Model) -> Option<PathBuf> {
    let svg = note_svg(model)?;
    let pixels = (40. * crate::pictures::scale_now().max(1.)).round() as u32;
    let dir = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")).join("nami-desktop/pods");
    let name = match look(model) {
        Look::Pro => "pro",
        Look::Stem => "stem",
        Look::Short { .. } => "short",
        _ => "max",
    };
    let path = dir.join(format!("{name}-note-flat@{pixels}.png"));
    if !path.exists() {
        let picture = crate::pictures::drawn(svg.as_bytes(), pixels)?;
        let _ = std::fs::create_dir_all(&dir);
        picture.save_with_format(&path, image::ImageFormat::Png).ok()?;
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: &[&str] = &["pro-left", "pro-right", "pro-case", "stem-left", "stem-right", "stem-case", "short-left", "short-right", "short-case", "short3-case", "max"];

    #[test]
    fn every_drawing_is_there_and_draws() {
        for name in NAMES {
            let svg = crate::icons::pods_svg(&format!("pods-{name}")).unwrap_or_else(|| panic!("{name}"));
            let picture = crate::pictures::drawn(svg.as_bytes(), 200).unwrap_or_else(|| panic!("{name}"));
            assert!(picture.pixels().filter(|p| p.0[3] > 200).count() > 2000, "{name}");
            assert_eq!(picture.get_pixel(0, 0).0[3], 0, "{name}");
            assert!(aspect(name).is_some_and(|a| (0.3..2.).contains(&a)), "{name}");
        }
    }

    #[test]
    fn each_case_has_its_light_where_its_drawing_shows_one() {
        for (name, fx, fy) in LIGHTS {
            let svg = crate::icons::pods_svg(&format!("pods-{name}")).unwrap();
            let picture = crate::pictures::drawn(svg.as_bytes(), 400).unwrap();
            let at = |dx: f32, dy: f32| picture.get_pixel(((fx * picture.width() as f32) + dx) as u32, ((fy * picture.height() as f32) + dy) as u32).0[3];
            assert!(at(0., 0.) < 60, "{name}: {}", at(0., 0.));
            assert!(at(20., 0.) > 200 && at(-20., 0.) > 200, "{name}");
        }
    }

    #[test]
    fn a_notification_has_their_picture_on_black() {
        for id in [0x200E, 0x2002, 0x2019, 0x200A] {
            let svg = note_svg(&crate::pods::model(id)).unwrap();
            let picture = crate::pictures::drawn(svg.as_bytes(), 80).unwrap();
            assert_eq!((picture.width(), picture.height()), (80, 80));
            assert_eq!(picture.get_pixel(0, 0).0[3], 0, "{id:x}: its corner shows");
            assert!(picture.pixels().filter(|p| p.0[0] > 200 && p.0[3] > 200).count() > 400, "{id:x}: white drawn");
        }
        assert!(note_svg(&crate::pods::model(0x2012)).is_none());
    }

    #[test]
    fn each_model_has_its_look() {
        let of = |id| look(&crate::pods::model(id));
        assert_eq!(of(0x2002), Look::Stem);
        assert_eq!(of(0x200F), Look::Stem);
        assert_eq!(of(0x2013), Look::Short { third: true });
        assert_eq!(of(0x2019), Look::Short { third: false });
        assert_eq!(of(0x201B), Look::Short { third: false });
        assert_eq!(of(0x200E), Look::Pro);
        assert_eq!(of(0x2014), Look::Pro);
        assert_eq!(of(0x2024), Look::Pro);
        assert_eq!(of(0x200A), Look::Max);
        assert_eq!(of(0x2012), Look::Other);
        assert_eq!(of(0x200B), Look::Other);
        assert_eq!(of(0x2099), Look::Short { third: false });
    }
}
