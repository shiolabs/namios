//! Settings › Desktop: each component as itself, at its real size, and one's details.
//!
//! What's drawn is a trial (`nami component preview`): the sealed helper runs its program once with
//! the answers recorded in its test folder. No host is asked, no command or function is run and
//! nothing of the person's is read, so one that isn't allowed yet, or is off, can be shown too.

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, Entity, FontWeight, Stateful, div, relative, rgb};

use crate::Shell;
use crate::component_files::Component;
use crate::component_run::{Functions, Place, Trial};
use crate::component_view::ComponentView;
use crate::icons::glyph;
use crate::look::{Stop, px, text};
use crate::ui::{color, setting_card as card, setting_row as row};
use crate::widget_layout::{GAP, Size};

use super::component_tool::{Scratch, trial_time};

#[derive(Default)]
pub struct Gallery {
    /// By folder. Its scratch folder is there for as long as it's shown.
    shown: BTreeMap<String, (Entity<ComponentView>, Scratch)>,
    /// The components that are drawn, or being read for it.
    of: Vec<Component>,
    /// The one whose details are open.
    pub about: Option<String>,
    /// Whether where to get one is shown.
    pub adding: bool,
    wall: Option<(String, Arc<gpui::RenderImage>)>,
}

/// Where it's drawn: a widget if it has one, else its page, else the panel under its icon in the bar.
pub fn drawn_as(component: &Component) -> Option<(Place, Size)> {
    let p = component.program.as_ref()?;
    match p.widget {
        Some(size) => Some((Place::Widget, size)),
        None if p.settings => Some((Place::Settings, Size::Medium)),
        None if p.panel() && !p.program.view.is_empty() => Some((Place::Panel, Size::Medium)),
        None if p.tile.is_some() => Some((Place::Tile, Size::Small)),
        None if p.screen => Some((Place::Screen, Size::Small)),
        None if p.dock => Some((Place::Dock, Size::Small)),
        None => None,
    }
}

/// How much room it takes.
fn size_of(component: &Component) -> Size {
    drawn_as(component).map_or(Size::Small, |d| d.1)
}

fn wallpaper() -> Option<(String, Arc<gpui::RenderImage>)> {
    let of = super::preferences::overview_wallpaper();
    let picture = crate::wall::preview(std::path::Path::new(&of), 760, 416)?;
    Some((of, picture))
}

/// Before the page is drawn: starts what isn't drawn yet, off the window's thread.
pub fn prepare(g: &mut Shell, cx: &mut Context<Shell>) {
    // At its own size only while its details are open.
    for (id, (view, _)) in &g.os.gallery.shown {
        let small = g.os.gallery.about.as_ref() != Some(id);
        if view.read(cx).small != small {
            view.update(cx, |v, _| v.small = small);
        }
    }
    let now = g.os.settings.live.components.clone();
    if g.os.gallery.of == now {
        return;
    }
    g.os.gallery.of = now.clone();
    g.os.gallery.shown.clear();
    if g.os.gallery.wall.is_none() {
        cx.spawn(async move |this, cx| {
            let Some(Some(wall)) = crate::bounded::apart(wallpaper).await else { return };
            let _ = this.update(cx, |this, cx| {
                this.os.gallery.wall = Some(wall);
                cx.notify();
            });
        })
        .detach();
    }
    cx.spawn(async move |this, cx| {
        let list = now.clone();
        let read = crate::bounded::apart(move || {
            let trials = list.into_iter().filter_map(|c| {
                let place = drawn_as(&c)?.0;
                Some((place, trial_time(&c.dir).ok()?, Scratch::pictured(&c.dir).ok()?, c))
            });
            trials.collect::<Vec<_>>()
        });
        let Some(trials) = read.await else { return };
        let _ = this.update(cx, |this, cx| {
            if this.os.gallery.of != now {
                return;
            }
            for (place, at, data, component) in trials {
                let trial = Trial { data: data.path().to_path_buf(), live: false, at, functions: Functions::Recorded };
                let id = component.id.clone();
                let view = cx.new(|cx| ComponentView::pictured(component, place, trial, cx));
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                this.os.gallery.shown.insert(id, (view, data));
            }
            cx.notify();
        });
    })
    .detach();
}

/// Another page is shown.
pub fn leave(g: &mut Shell) {
    g.os.gallery = Gallery { wall: g.os.gallery.wall.take(), ..Default::default() };
}

/// A tile as Control Center has it.
fn tiled(component: &Component, small: bool, edge: bool, view: Entity<ComponentView>) -> gpui::AnyElement {
    use crate::component_view::tile;
    let size = component.program.as_ref().and_then(|p| p.tile).filter(|_| !small).unwrap_or(crate::control_tiles::Size::Small);
    tile::framed(size, edge).w(px(tile::wide(size))).child(view).into_any_element()
}

/// A draft at its own size, as in its details.
pub fn framed(component: &Component, view: Entity<ComponentView>) -> gpui::AnyElement {
    match drawn_as(component) {
        Some((Place::Tile, _)) => tiled(component, false, false, view),
        Some((Place::Screen | Place::Dock, _)) | None => view.into_any_element(),
        // As tall as what it shows.
        Some((Place::Panel | Place::Settings, size)) => crate::widget_faces::frame(size, rgb(color::panel())).h_auto().max_h(px(300.)).p(px(12.)).child(view).into_any_element(),
        Some((_, size)) => crate::widget_faces::frame(size, rgb(color::panel())).child(view).into_any_element(),
    }
}

/// The component itself on a card, small in the grid and at its own size in its details; its icon
/// when a trial of it can't be drawn.
fn face(g: &Shell, component: &Component, small: bool, cx: &gpui::App) -> Div {
    let size = if small { Size::Small } else { size_of(component) };
    // (On a page, no shadow: that's for what floats.)
    let frame = crate::widget_faces::frame(size, rgb(color::panel())).shadow(Vec::new());
    let widget = component.program.as_ref().is_some_and(|p| p.widget.is_some());
    let icon = || div().size_full().flex().items_center().justify_center().child(glyph(component.icon(), 40., color::muted()));
    // (A page or a panel doesn't fit a small square.)
    let stands = matches!(drawn_as(component), Some((Place::Screen | Place::Dock | Place::Tile, _)));
    if small && !widget && !stands {
        return frame.child(icon());
    }
    let view = g.os.gallery.shown.get(&component.id).map(|s| &s.0);
    // (Empty while it's read, a few milliseconds, so no icon flashes by.)
    if drawn_as(component).is_some() && view.is_none_or(|v| v.read(cx).loading()) {
        return frame;
    }
    let Some(view) = view.filter(|v| v.read(cx).trouble().is_none()) else {
        return frame.child(icon());
    };
    if matches!(drawn_as(component), Some((Place::Tile, _))) {
        return frame.bg(rgb(color::controls_ground())).child(div().size_full().flex().items_center().justify_center().child(tiled(component, small, view.read(cx).to_the_edge(), view.clone())));
    }
    if stands {
        return frame.child(div().size_full().flex().items_center().justify_center().child(view.clone()));
    }
    if widget {
        return frame.child(view.clone());
    }
    // A page or a panel: its top, and the rest fades out at the card's edge.
    let clear = gpui::Rgba { a: 0., ..rgb(color::panel()) };
    let fade = div().absolute().bottom_0().left_0().right_0().h(px(40.)).rounded_b(crate::look::round(crate::widget_faces::RADIUS)).bg(gpui::linear_gradient(0., gpui::linear_color_stop(rgb(color::panel()), 0.), gpui::linear_color_stop(clear, 1.)));
    frame.child(div().absolute().top_0().left_0().w_full().p(px(12.)).child(view.clone())).child(fade)
}

/// The component and its name; a press opens its details.
fn tile(g: &Shell, component: &Component, on: bool, asks: bool, cx: &mut Context<Shell>) -> Div {
    let id = component.id.clone();
    // Over what's pictured, which never gets the press. (Under a cover that's not the button itself,
    // the button would never get one either.)
    let button = div()
        .id(ElementId::Name(format!("component-about-{id}").into()))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(crate::look::round(crate::widget_faces::RADIUS))
        .occlude()
        .cursor_pointer()
        .role(gpui::Role::Button)
        .aria_label(if asks { format!("{}, asks for access", component.name) } else { component.name.clone() })
        .stop(cx)
        .hover(|d| d.bg(color::push()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.os.gallery.about = Some(id.clone());
            this.os.settings.removing = None;
            this.page_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
            cx.notify();
        }));
    let picture = div().relative().child(div().when(!on, |d| d.opacity(0.6)).child(face(g, component, true, cx))).child(button);
    div().w(px(Size::Small.pixels().0)).flex().flex_col().gap(px(8.)).child(picture).child(
        div().px(px(4.)).flex().justify_center().text_size(px(text::CALLOUT)).font_weight(FontWeight::MEDIUM).text_color(rgb(if on { color::text() } else { color::muted() })).child(div().min_w_0().child(crate::tip::cut(component.name.clone()))),
    )
}

/// Those that ask for access, those that are on and those that aren't, each in a grid of small squares. `beside`: what's at the right of the first heading; `under`: what's below that heading.
pub fn grid(g: &Shell, components: Vec<(Component, bool, bool)>, beside: Div, under: Option<Div>, cx: &mut Context<Shell>) -> Div {
    let (asking, rest): (Vec<_>, Vec<_>) = components.into_iter().partition(|c| c.2);
    let (on, off): (Vec<_>, Vec<_>) = rest.into_iter().partition(|c| c.1);
    let head = div().min_h(px(30.)).flex().items_center().justify_between().child(crate::look::group_heading("Components")).child(beside);
    let mut out = div().flex().flex_col().gap(px(20.)).child(div().flex().flex_col().gap(px(10.)).child(head).children(under));
    for (title, list) in [("Needs Access", asking), ("On", on), ("Off", off)] {
        if list.is_empty() {
            continue;
        }
        let tiles: Vec<Div> = list.into_iter().map(|(c, on, asks)| tile(g, &c, on, asks, cx)).collect();
        out = out.child(
            div().flex().flex_col().gap(px(10.))
                .child(div().px(px(crate::look::shape::MODULE_INSET)).text_size(px(text::CAPTION)).text_color(rgb(color::muted())).child(title))
                .child(div().flex().flex_wrap().gap_x(px(GAP)).gap_y(px(20.)).children(tiles)),
        );
    }
    out
}

/// Where it shows, a picture and a word each.
fn places(component: &Component) -> Vec<(&'static str, &'static str)> {
    let Some(p) = &component.program else { return Vec::new() };
    [(p.widget.is_some(), "window", "Widget"), (p.bar, "menu-bar", "Menu Bar"), (p.control_center, "settings", "Control Center"), (p.dock, "window", "Dock"), (p.screen, "computer", "Screen"), (p.island, "bell", "Island"), (p.launcher, "search", "Search"), (p.settings, "settings", "Settings")].into_iter().filter(|p| p.0).map(|p| (p.1, p.2)).collect()
}

/// What it may reach: a picture, a name, and what that means where the name doesn't say.
fn reaches(component: &Component) -> Vec<(&'static str, String, String)> {
    let Some(p) = &component.program else {
        return vec![("terminal", "Runs a command outside the sandbox".into(), "namiOS no longer runs these. Its author can move the command into a package's function.".into())];
    };
    let a = &p.access;
    let mut out: Vec<(&'static str, String, String)> = a.network.iter().map(|h| ("network", h.clone(), String::new())).collect();
    out.extend(a.commands.iter().map(|c| {
        let can = crate::component_files::command_can(c);
        let can = can.strip_prefix("it ").map_or(can.to_string(), |c| c[..1].to_uppercase() + &c[1..]);
        ("terminal", c.clone(), can)
    }));
    if a.files {
        out.push(("folder", "Folders and files it names".into(), String::new()));
    }
    if a.typed {
        out.push(("keyboard", "What you type in Search".into(), String::new()));
    }
    out.extend(a.desktop.iter().filter_map(|d| crate::lang::component::program::desktop_function(d)).map(|d| ("settings", d.does.trim_end_matches('.').to_string(), String::new())));
    if a.links && !a.desktop.is_empty() {
        out.push(("network", "Opens web pages when you press it".into(), String::new()));
    }
    if out.is_empty() {
        out.push(("privacy", "No access to your files or the network".into(), String::new()));
    }
    out
}

/// One component's details: itself on the wallpaper, what's done with it, where it shows and what it reaches.
pub fn details(g: &Shell, component: &Component, controls: Vec<Stateful<Div>>, from: Option<String>, cx: &mut Context<Shell>) -> Div {
    let tall = size_of(component).pixels().1 + 72.;
    let round = crate::look::round(crate::look::shape::MODULE);
    let board = div().relative().w_full().h(px(tall)).rounded(round).overflow_hidden().bg(color::push())
        // (The small one until the sharp one is there.)
        .when_some(g.os.gallery.wall.as_ref().map(|w| w.1.clone()).or_else(|| g.os.settings.previews.get(&super::preferences::overview_wallpaper()).cloned()), |d, picture| d.child(gpui::img(picture).absolute().top_0().left_0().size_full().rounded(round).object_fit(gpui::ObjectFit::Cover)))
        .child(div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(face(g, component, false, cx)));
    let chips = div().flex().flex_wrap().gap(px(8.)).children(places(component).into_iter().map(|(icon, word)| {
        div().h(px(28.)).px(px(10.)).flex().items_center().gap(px(6.)).rounded_full().bg(color::push()).text_size(px(text::META)).child(glyph(icon, 14., color::muted())).child(word)
    }));
    let head = div().flex().items_center().gap(px(12.)).child(div().flex_1().min_w_0().child(chips)).child(div().flex_none().flex().items_center().gap(px(8.)).children(controls));
    let reach = reaches(component);
    let n = reach.len();
    let access = reach.into_iter().enumerate().map(|(i, (icon, name, can))| {
        crate::look::group_row(i + 1 == n)
            .child(div().size(px(28.)).flex_none().flex().items_center().justify_center().rounded(crate::look::round(crate::look::shape::CONTROL)).bg(color::round_off()).child(glyph(icon, 16., color::text())))
            .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_size(px(text::BODY)).child(crate::tip::cut(name))).when(!can.is_empty(), |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(can))))
    }).collect();
    div().flex().flex_col().gap(px(18.))
        .child(board)
        .child(head)
        .when(!component.about.is_empty(), |d| d.child(div().px(px(crate::look::shape::MODULE_INSET)).max_w(relative(1.)).text_size(px(text::BODY)).child(component.about.clone())))
        .child(card("Access", access))
        .children(from.map(|f| card("", vec![row("Source", "", div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(f).into_any_element(), true)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_reached_is_a_name_and_what_it_can() {
        let mut c = Component { id: "a".into(), name: "A".into(), about: String::new(), dir: Default::default(), program: Some(Default::default()), from: crate::component_files::From::Own };
        assert_eq!(reaches(&c)[0].0, "privacy");
        c.program.as_mut().unwrap().access.commands = vec!["nmcli".into()];
        c.program.as_mut().unwrap().access.network = vec!["api.example.com".into()];
        let r = reaches(&c);
        assert_eq!((r.len(), r[0].1.as_str(), r[1].1.as_str()), (2, "api.example.com", "nmcli"));
        assert!(r[1].2.starts_with("It can change all network settings") || r[1].2.starts_with("Can change all network settings"), "{}", r[1].2);
    }
}
