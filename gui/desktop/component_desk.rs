//! Components' widgets on the desktop: a view for each component that has one, given what its runs say
//! (extras.rs), and what a press on it opens.

use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{App, Entity, Global};

use crate::component_files::{self, Component};
use crate::component_view::ComponentView;
use crate::widget_layout::Kind;

#[derive(Default)]
struct Faces(HashMap<String, Entity<ComponentView>>);
impl Global for Faces {}

/// Those with a tile in Control Center.
#[derive(Default)]
struct Tiles(Vec<Component>);
impl Global for Tiles {}

pub fn tiles(cx: &App) -> &[Component] {
    cx.try_global::<Tiles>().map_or(&[], |t| &t.0)
}

pub enum Said {
    View(Vec<crate::component_tree::Node>),
    Wrong(String),
    /// It isn't allowed what it asks for.
    Asks,
}

/// The components that are on, as they were read.
pub fn are(components: Vec<Component>, cx: &mut App) {
    cx.default_global::<Tiles>().0 = components.iter().filter(|p| p.program.as_ref().is_some_and(|p| p.tile.is_some())).cloned().collect();
    let mut had = std::mem::take(&mut cx.default_global::<Faces>().0);
    let mut now = HashMap::new();
    for p in components.into_iter().filter(|p| p.program.as_ref().is_some_and(|p| p.widget.is_some())) {
        let id = p.id.clone();
        let face = match had.remove(&id).filter(|v| v.read(cx).component == p) {
            Some(v) => v,
            None => cx.new(|_| ComponentView::on_desktop(p)),
        };
        now.insert(id, face);
    }
    cx.default_global::<Faces>().0 = now;
    cx.refresh_windows();
}

pub fn said(id: &str, said: Said, cx: &mut App) {
    let Some(face) = cx.default_global::<Faces>().0.get(id).cloned() else { return };
    face.update(cx, |v, cx| match said {
        Said::View(nodes) => v.fed(Ok(nodes), cx),
        Said::Wrong(why) => v.fed(Err(why), cx),
        Said::Asks => v.asks(cx),
    });
}

pub fn face(id: &str, quiet: bool, still: bool, cx: &mut App) -> Option<Entity<ComponentView>> {
    let face = cx.try_global::<Faces>()?.0.get(id).cloned()?;
    // (Drawn next, so nothing is told.)
    face.update(cx, |v, _| (v.quiet, v.still) = (quiet, still));
    Some(face)
}

/// A press beside its controls: its panel, else its page in Settings, else nothing. One that asks
/// for access is allowed in Settings.
pub fn open_for(kind: Kind, x: f32, cx: &mut App) {
    let Some(id) = kind.component() else { return };
    let Some(program) = component_files::all().into_iter().find(|p| p.id == id).and_then(|p| p.program) else { return };
    if !component_files::is_allowed(id, &program.access) {
        crate::niri::open_settings("desktop");
    } else if program.bar {
        crate::component_panel::toggle(id, Some(x), false, cx);
    } else if program.settings {
        crate::niri::open_settings(&format!("component:{id}"));
    }
}
