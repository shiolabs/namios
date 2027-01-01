//! Settings › Desktop: the community's components under Add, and its styles under More Styles
//! (nami's community list), each with its picture. A press asks what the question before any community package asks.
//!
//! A component's picture is the one the list's own build drew (packaging/plugin-pictures.py), kept
//! here once fetched. A style is drawn here, from its file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, FontWeight, ObjectFit, RenderImage, Stateful, div, img, rgb};

use crate::Shell;
use crate::icons::glyph;
use crate::look::{Press as _, Stop, px, text};
use crate::nami::Found;
use crate::ui::{color, pill};
use crate::widget_layout::{GAP, Size};

use super::community;
use super::explore::Target;

const FROM: &str = "https://namios.dev/menu/plugins";
/// packaging/plugin-pictures.py's LOOK: how they're drawn.
const LOOK: u32 = 1;
/// A picture is 20 to 150 KB.
const LARGEST: usize = 2_000_000;
/// Before Show All.
const FIRST: usize = 8;

#[derive(Default)]
pub struct Shelf {
    all: bool,
    dark: bool,
    pictures: BTreeMap<String, Arc<RenderImage>>,
    /// Asked for, whether or not there is one.
    asked: BTreeSet<String>,
}

/// The name of its pictures, as the list's build names them.
fn key(address: &str, commit: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(format!("{address}@{commit}@{LOOK}")).iter().take(12).map(|b| format!("{b:02x}")).collect()
}

fn folder() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    cache.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")).join("nami/component-pictures")
}

fn read(bytes: &[u8]) -> Option<RenderImage> {
    let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png).into_dimensions().ok()?;
    if w == 0 || h == 0 || w > 4000 || h > 4000 {
        return None;
    }
    let mut picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.thumbnail(640, 640).to_rgba8();
    // (gpui draws BGRA.)
    for p in picture.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    Some(RenderImage::new(vec![image::Frame::new(picture)]))
}

/// Kept, or fetched and then kept.
fn picture(name: &str, dir: &Path) -> Option<RenderImage> {
    let file = dir.join(name);
    if let Some(kept) = std::fs::read(&file).ok().and_then(|b| read(&b)) {
        return Some(kept);
    }
    let most = LARGEST.to_string();
    let out = crate::bounded::output(Command::new("curl").args(["-fsS", "--proto", "=https", "--max-filesize", &most, "--max-time", "15", &format!("{FROM}/{name}")]), Duration::from_secs(20))?;
    let drawn = Some(&out.stdout).filter(|b| out.status.success() && b.len() <= LARGEST).and_then(|b| read(b))?;
    let part = file.with_extension("part");
    let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&part, &out.stdout)).and_then(|()| std::fs::rename(&part, &file));
    Some(drawn)
}

/// A nearly square one, without what is below the square: gpui draws one that fills a box past
/// the box's edges, and rounds the corners there.
fn squared(p: RenderImage) -> Arc<RenderImage> {
    let (w, h) = (p.size(0).width.0 as u32, p.size(0).height.0 as u32);
    let whole = (h > w && h < w * 5 / 4).then(|| image::RgbaImage::from_raw(w, h, p.as_bytes(0)?.to_vec())).flatten();
    Arc::new(whole.map_or(p, |mut all| RenderImage::new(vec![image::Frame::new(image::imageops::crop(&mut all, 0, 0, w, w).to_image())])))
}

/// Its design, from the file the list carries.
fn design(found: &Found) -> Option<crate::designs::Design> {
    let c = found.community.as_ref().filter(|c| c.kinds.iter().any(|k| k == "design"))?;
    let id = community::address(&found.attr).rsplit('/').next()?;
    c.files.iter().filter(|(name, _)| !matches!(name.as_str(), "package.nami" | "checks.nami")).find_map(|(_, text)| crate::designs::from_text(id, text))
}

fn component(found: &Found) -> bool {
    found.community.as_ref().is_some_and(|c| c.component.is_some())
}

fn all(g: &Shell) -> &[Found] {
    g.explore.community.as_ref().and_then(|c| c.as_deref().ok()).unwrap_or_default()
}

fn shown(g: &Shell) -> (Vec<&Found>, usize) {
    let mut list: Vec<&Found> = all(g).iter().filter(|f| component(f)).collect();
    let many = list.len();
    if !g.os.shelf.all {
        list.truncate(FIRST);
    }
    (list, many)
}

/// Add… or More Styles was pressed: a list that couldn't be loaded before is asked for again.
pub fn opened(g: &mut Shell) {
    if g.explore.community.as_ref().is_some_and(|l| l.as_ref().map_or(true, |l| l.is_empty())) {
        g.explore.community = None;
    }
}

/// While Add or More Styles is open: the list. Then the pictures of the components in sight, a few at a time.
pub fn prepare(g: &mut Shell, cx: &mut Context<Shell>) {
    if g.os.gallery.adding || g.os.studio.more {
        community::load(g, cx);
    }
    if !g.os.gallery.adding {
        return;
    }
    let dark = super::preferences::is_dark();
    if g.os.shelf.dark != dark {
        g.os.shelf = Shelf { all: g.os.shelf.all, dark, ..Default::default() };
    }
    let want: Vec<(String, String)> = shown(g).0.into_iter().filter_map(|f| {
        let key = key(community::address(&f.attr), &f.community.as_ref()?.commit);
        Some((f.attr.clone(), format!("{key}-{}.png", if dark { "dark" } else { "light" })))
    }).filter(|(attr, _)| !g.os.shelf.asked.contains(attr)).collect();
    for some in want.chunks(want.len().div_ceil(4).max(1)) {
        g.os.shelf.asked.extend(some.iter().map(|w| w.0.clone()));
        let some = some.to_vec();
        cx.spawn(async move |this, cx| {
            for (attr, name) in some {
                let Some(Some(drawn)) = crate::bounded::apart(move || picture(&name, &folder()).map(squared)).await else { continue };
                let _ = this.update(cx, |this, cx| {
                    if this.os.shelf.dark == dark {
                        this.os.shelf.pictures.insert(attr, drawn);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

fn tile(g: &Shell, found: &Found, cx: &mut Context<Shell>) -> Div {
    let address = community::address(&found.attr).to_string();
    let info = found.community.as_ref();
    let design = design(found);
    let widget = info.and_then(|c| c.component.as_ref()).is_some_and(|c| c.places.iter().any(|p| p == "widget"));
    let name = design.as_ref().map(|d| d.name.clone()).or_else(|| Some(info?.component.as_ref()?.name.clone())).filter(|n| !n.is_empty()).unwrap_or_else(|| found.name());
    let by = info.and_then(|c| c.repo.split('/').next()).unwrap_or_default().to_string();
    let have = Target::file(g, false).entry(&found.attr).is_some();
    let (w, h) = Size::Small.pixels();
    let round = crate::look::round(crate::widget_faces::RADIUS);
    let face = div().w(px(w)).h(px(h)).overflow_hidden().rounded(round).bg(color::push());
    let face = match (&design, g.os.shelf.pictures.get(&found.attr)) {
        (Some(d), _) => face.child(super::studio::specimen(d, h)),
        // A small widget's picture has its card in the middle; a wider one, or the whole screen, is
        // seen whole, on the picture's own ground.
        (None, Some(p)) => {
            let size = p.size(0);
            let square = widget && size.width.0.abs_diff(size.height.0) <= 1;
            let ground = p.as_bytes(0).and_then(|b| Some(u32::from_be_bytes([0, *b.get(2)?, *b.get(1)?, *b.first()?])));
            face.when_some(ground, |d, c| d.bg(rgb(c))).child(img(p.clone()).size_full().rounded(round).object_fit(if square { ObjectFit::Cover } else { ObjectFit::Contain }))
        }
        (None, None) => face.flex().items_center().justify_center().child(glyph("blocks", 40., color::muted())),
    };
    let button = div()
        .id(ElementId::Name(format!("shelf-{address}").into()))
        .absolute().top_0().left_0().size_full().rounded(round).occlude()
        .role(gpui::Role::Button)
        .aria_label(if have { format!("{name}, installed") } else { format!("Add {name} by {by}") })
        .when(!have, |d| {
            let attr = found.attr.clone();
            d.cursor_pointer().stop(cx).hover(|d| d.bg(color::push())).on_click(cx.listener(move |g, _, _, cx| {
                let to = Target::file(g, false);
                community::ask(g, to, &attr, cx);
            }))
        });
    div().w(px(w)).flex().flex_col().gap(px(8.)).child(div().relative().child(face).child(button)).child(
        div().px(px(4.)).flex().flex_col().items_center()
            .child(div().max_w_full().truncate().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).child(name))
            .child(div().max_w_full().truncate().text_size(px(text::META)).text_color(rgb(color::muted())).child(if have { "Installed".to_string() } else { by })),
    )
}

/// One of them, as large as those of namiOS above it.
fn style(found: &Found, cx: &mut Context<Shell>) -> Option<Stateful<Div>> {
    let d = design(found)?;
    let by = found.community.as_ref().and_then(|c| c.repo.split('/').next()).unwrap_or_default().to_string();
    let attr = found.attr.clone();
    Some(div()
        .id(ElementId::Name(format!("shelf-{}", community::address(&found.attr)).into()))
        .flex().flex_col().gap(px(6.)).cursor_pointer().press()
        .role(gpui::Role::Button)
        .aria_label(format!("Add the style {} by {by}", d.name))
        .stop(cx)
        .on_click(cx.listener(move |g, _, _, cx| {
            let to = Target::file(g, false);
            community::ask(g, to, &attr, cx);
        }))
        .on_hover(cx.listener({
            let d = d.clone();
            move |g, over: &bool, _, cx| super::studio::point(g, &d, *over, cx)
        }))
        .child(super::choice_art::ringed(false, super::studio::specimen(&d, 96.)))
        .child(div().flex().flex_col().items_center()
            .child(super::choice_art::caption(d.name.clone(), false))
            .child(div().max_w_full().truncate().text_size(px(text::META)).text_color(rgb(color::muted())).child(by))))
}

/// The community's styles that aren't installed; none: nothing.
pub fn styles(g: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let own = Target::file(g, false);
    let list: Vec<&Found> = all(g).iter().filter(|f| design(f).is_some() && own.entry(&f.attr).is_none()).collect();
    let tiles: Vec<_> = list.into_iter().filter_map(|f| style(f, cx)).collect();
    (!tiles.is_empty()).then(|| div().flex().flex_col().gap(px(10.)).child(crate::look::group_heading("Community")).child(div().grid().grid_cols(5).gap_x(px(12.)).gap_y(px(14.)).children(tiles)))
}

pub fn render(g: &Shell, cx: &mut Context<Shell>) -> Div {
    let (list, many) = shown(g);
    let out = div().flex().flex_col().gap(px(10.)).child(crate::look::group_heading("Community"));
    if list.is_empty() {
        let failed = g.explore.community.is_some();
        let said = if failed { "The community list couldn't be loaded." } else { "Loading…" };
        return out.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(said)).when(failed, |d| {
            d.child(div().flex().child(pill("shelf-again".into(), "Try Again", false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                opened(g);
                cx.notify();
            }))))
        });
    }
    let tiles: Vec<Div> = list.iter().map(|f| tile(g, f, cx)).collect();
    let all = g.os.shelf.all;
    out.child(div().flex().flex_wrap().gap_x(px(GAP)).gap_y(px(20.)).children(tiles)).when(many > FIRST, |d| {
        d.child(div().flex().justify_center().child(pill("shelf-all".into(), if all { "Show Less" } else { "Show All" }, false).stop(cx).on_click(cx.listener(|g, _, _, cx| {
            g.os.shelf.all = !g.os.shelf.all;
            cx.notify();
        }))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn found(name: &str, more: serde_json::Value) -> Found {
        let mut c = json!({ "repo": "ada/nami-packages", "path": format!("packages/{name}"), "commit": "0123" });
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(json!({ "attr": format!("github:ada/nami-packages/packages/{name}"), "name": name, "source": "community", "community": c })).unwrap()
    }

    /// As packaging/packages-data.py's picture_key gives it.
    #[test]
    fn the_pictures_name_is_the_lists() {
        assert_eq!(key("github:shiolabs/nami-packages/packages/pomodoro", "5eb7c3bd5e3945a9ea48ad13044f78d8acd87167"), "15006ddf497f5e43779eb9b8");
    }

    #[test]
    fn a_component_and_a_style_are_told_apart() {
        let list = [
            found("fzf", json!({ "kinds": ["shell"] })),
            found("pomodoro", json!({ "kinds": ["plugin"], "plugin": { "id": "pomodoro", "name": "Pomodoro", "places": ["bar", "widget"], "hosts": [] } })),
            found("dune", json!({ "kinds": ["design"], "files": { "package.nami": "package dune {\n}\n", "design/dune.nami": "design \"Dune\" {\n\tsurface solid\n}\n" } })),
        ];
        assert_eq!(list.iter().map(|f| (component(f), design(f).is_some())).collect::<Vec<_>>(), [(false, false), (true, false), (false, true)]);
        assert_eq!(design(&list[2]).unwrap().name, "Dune");
    }

    #[test]
    fn a_picture_that_isnt_one() {
        assert!(read(b"<html>").is_none());
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 8, 7, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(read(&png).is_some());
    }
}
