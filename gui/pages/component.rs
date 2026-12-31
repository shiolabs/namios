//! Settings › Components: the components there are, and adding one. And a component's own page: its view
//! (`component_view`), and its line in the sidebar.

use std::sync::Mutex;

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, Stateful, div};
use serde_json::{Value, json};

use crate::icons::glyph;
use crate::look::Stop;
use crate::namios::OsPage;
use crate::look::px;
use crate::component_files::{self, From, Component};
use crate::component_run::Place;
use crate::ui::{pill, said_switch, setting_card as card, setting_row as row, switch};
use crate::{Page, Shell, component_view};

use super::explore::Target;
use super::preferences::Part;
use super::{community, component_gallery, entry_key};

/// The components turned on that have a page: folder, name and icon. (The sidebar's lines are Copy, so
/// a name is kept for good; there are few.)
static LISTED: Mutex<Vec<(&'static str, &'static str, &'static str)>> = Mutex::new(Vec::new());

pub fn listed() -> Vec<(&'static str, &'static str)> {
    LISTED.lock().map(|l| l.iter().map(|c| (c.0, c.1)).collect()).unwrap_or_default()
}

/// Read again as the person's file is.
pub fn look(g: &Shell) {
    let on = turned_on(g);
    let all: Vec<Component> = component_files::all().into_iter().filter(|p| p.on(&on)).collect();
    crate::widget_layout::know(&all);
    let now: Vec<(String, String, String)> = all.into_iter().filter(|p| p.program.as_ref().is_some_and(|p| p.settings)).map(|p| (p.id.clone(), p.name.clone(), p.icon().to_string())).collect();
    if let Ok(mut l) = LISTED.lock() {
        if l.len() != now.len() || l.iter().zip(&now).any(|(a, b)| (a.0, a.1, a.2) != (b.0.as_str(), b.1.as_str(), b.2.as_str())) {
            *l = now.into_iter().map(|(id, name, icon)| (&*id.leak(), &*name.leak(), &*icon.leak())).collect();
        }
    }
}

fn turned_on(g: &Shell) -> Vec<String> {
    crate::settings_index::components_on(&g.user["namios"])
}

/// Where the components are found and shared.
const STORE: &str = "https://namios.dev/components";

/// The line that installs the component of this name: a package's folder is its name.
fn line_of<'a>(listed: &'a [Value], id: &str) -> Option<&'a str> {
    listed.iter().map(entry_key).find(|k| community::address(k).trim_end_matches('/').rsplit('/').next() == Some(id))
}

/// Its line, and the file that has it: yours, a package folder's of yours, the computer's.
fn installed_by(g: &Shell, id: &str) -> Option<(Target, String)> {
    let folders = g.folders.iter().flat_map(|f| line_of(f.value["packages"].as_array()?, id)).find_map(|k| Target::in_folder(g, k));
    [Some(Target::file(g, false)), folders, Some(Target::file(g, true))].into_iter().flatten().find_map(|t| {
        let line = line_of(&t.listed, id)?.to_string();
        Some((t, line))
    })
}

/// `github:owner/repo/packages/name`, as someone may paste it.
fn address_of(said: &str) -> Option<String> {
    let said = said.trim().trim_end_matches('/');
    let said = said.strip_prefix("nami install --user ").unwrap_or(said).trim();
    let path = said.strip_prefix("github:")?;
    let parts: Vec<&str> = path.split_once('@').map_or(path, |(p, _)| p).split('/').collect();
    let good = |p: &&str| !p.is_empty() && !p.starts_with('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let at = path.split_once('@').is_none_or(|(_, at)| !at.is_empty() && at.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)));
    (parts.len() >= 4 && parts[parts.len() - 2] == "packages" && parts.iter().all(good) && at).then(|| said.to_string())
}

/// nami's question first: what the package puts on the computer, at which commit.
fn add(g: &mut Shell, cx: &mut Context<Shell>) {
    let said = g.os.settings.component_address.read(cx).content.clone();
    let Some(address) = address_of(&said) else {
        g.problem = Some("Enter an address such as github:ada/nami-packages/packages/pomodoro.".into());
        return cx.notify();
    };
    let id = community::address(&address).rsplit('/').next().unwrap_or_default().to_string();
    if component_files::own_folder().join(&id).symlink_metadata().is_ok() {
        g.problem = Some(format!("A component named {id} is already installed.").into());
        return cx.notify();
    }
    g.problem = None;
    g.os.settings.component_address.update(cx, |f, cx| f.set(cx, ""));
    community::ask(g, Target::file(g, false), &address, cx);
}

/// Where it's from, for its row; none for the person's own and namiOS's.
fn from_line(component: &Component, line: Option<&str>) -> Option<String> {
    match line {
        Some(l) => Some(match community::address(l).strip_prefix("github:") {
            Some(a) => format!("github.com/{a}"),
            None => l.to_string(),
        }),
        None => (component.from == From::Package).then(|| "A package".to_string()),
    }
}

/// The one whose details are open.
pub fn detailed(g: &Shell) -> Option<&Component> {
    let id = g.os.gallery.about.as_ref()?;
    g.os.settings.live.components.iter().find(|c| c.id == *id)
}

/// On or off; none for one a package installed, which is removed to turn it off.
fn toggle(component: &Component, on: &[String], cx: &mut Context<Shell>) -> Option<Stateful<Div>> {
    if component.program.is_none() || component.always_on() {
        return None;
    }
    let is_on = component.on(on);
    let (list, id, access) = (on.to_vec(), component.id.clone(), component.program.as_ref().map(|p| p.access.clone()));
    Some(said_switch(switch(ElementId::Name(format!("component-{id}").into()), is_on), &component.name, is_on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
        let mut list = list.clone();
        if is_on {
            list.retain(|p| *p != id)
        } else {
            list.push(id.clone());
            // What it reaches is listed under this switch: turning it on allows that. (An update that
            // reaches more asks.)
            if let Some(e) = access.as_ref().and_then(|a| component_files::allow(&id, a).err()) {
                this.problem = Some(crate::Problem::of("The access couldn't be saved.", e.to_string()));
            }
        }
        super::setup::set_now(this, json!(["namios", "components"]), json!(list), cx);
    })))
}

/// One that asks for more than it was allowed doesn't run until it's allowed here, or where it shows.
fn allow_button(component: &Component, on: &[String], cx: &mut Context<Shell>) -> Option<Stateful<Div>> {
    let access = component.program.as_ref().filter(|p| component.on(on) && !component_files::is_allowed(&component.id, &p.access))?.access.clone();
    let id = component.id.clone();
    Some(pill(ElementId::Name(format!("component-allow-{id}").into()), "Allow", false).role(gpui::Role::Button).aria_label(format!("Allow {} its access", component.name)).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
        this.problem = component_files::allow(&id, &access).err().map(|e| crate::Problem::of("The access couldn't be saved.", e.to_string()));
        cx.notify();
    })))
}

/// Settings › Components: a gallery of them, or the details of one.
pub fn list(g: &Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let on = turned_on(g);
    if let Some(component) = detailed(g).cloned() {
        let installed = matches!(component.from, From::Package | From::Linked).then(|| installed_by(g, &component.id)).flatten();
        let open = component.program.as_ref().is_some_and(|p| p.settings && component.on(&on)).then(|| {
            let id = component.id.clone();
            pill(ElementId::Name(format!("component-open-{id}").into()), "Open", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| open(this, &id, cx)))
        });
        let change = component.program.is_some().then(|| {
            let c = component.clone();
            pill(ElementId::Name(format!("component-change-{}", c.id).into()), "Change…", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                super::studio::start(this, Some(c.clone()), cx);
                super::preferences::open(this, Part::Appearance, cx);
            }))
        });
        let controls = [allow_button(&component, &on, cx), open, change, remove_button(g, &component, installed.as_ref(), &on, cx), toggle(&component, &on, cx)].into_iter().flatten().collect();
        return body.child(component_gallery::details(g, &component, controls, from_line(&component, installed.as_ref().map(|i| i.1.as_str())), cx));
    }
    // (The bar's own items are arranged in Menu Bar.)
    let mut components: Vec<Component> = g.os.settings.live.components.iter().filter(|c| !c.is_item()).cloned().collect();
    components.sort_by_key(|c| c.name.to_lowercase());
    let tiles: Vec<_> = components.into_iter().map(|c| {
        let is_on = c.on(&on);
        let asks = is_on && c.program.as_ref().is_some_and(|p| !component_files::is_allowed(&c.id, &p.access));
        (c, is_on, asks)
    }).collect();
    let adding = g.os.gallery.adding;
    let add_one = pill("component-add-one".into(), if adding { "Done" } else { "Add…" }, false).role(gpui::Role::Button).aria_label(if adding { "Done adding" } else { "Add a component" }).stop(cx).on_click(cx.listener(|this, _, _, cx| {
        this.os.gallery.adding = !this.os.gallery.adding;
        cx.notify();
    }));
    let from = adding.then(|| {
        let field = g.os.settings.component_address.clone();
        let install = pill("component-add".into(), "Install", false).stop(cx).on_click(cx.listener(|this, _, _, cx| add(this, cx)));
        let store = pill("component-store".into(), "Browse…", false).role(gpui::Role::Link).aria_label("Browse components on namios.dev").stop(cx).on_click(cx.listener(|_, _, _, cx| cx.open_url(STORE)));
        card("", vec![
            row("Your own", "", pill("component-build".into(), "Design…", false).stop(cx).on_click(cx.listener(|this, _, _, cx| super::preferences::open(this, Part::Appearance, cx))).into_any_element(), false),
            row("namios.dev", "", store.into_any_element(), false),
            row("GitHub", "", div().flex().items_center().gap(px(8.)).child(div().w(px(300.)).child(field)).child(install).into_any_element(), true),
        ])
    });
    body.child(component_gallery::grid(g, tiles, div().child(add_one), from, cx))
}

/// Remove: nami's, for one it installed; the folder or link of the person's own.
fn remove_button(g: &Shell, component: &Component, installed: Option<&(Target, String)>, on: &[String], cx: &mut Context<Shell>) -> Option<Stateful<Div>> {
    let id = component.id.clone();
    let button = |asking| pill(ElementId::Name(format!("component-remove-{id}").into()), "Remove", asking).stop(cx);
    if let Some((target, line)) = installed {
        // (A line that's a folder of the person's is theirs to change, in the file.)
        let (target, line) = (target.clone(), line.clone());
        return line.starts_with("github:").then(|| button(false).on_click(cx.listener(move |this, _, _, cx| community::ask_remove(this, target.clone(), &line, cx))));
    }
    if !matches!(component.from, From::Own | From::Linked) {
        return None;
    }
    let asking = g.os.settings.removing.as_deref() == Some(component.id.as_str());
    let (id, entry, list) = (component.id.clone(), component.entry(), on.to_vec());
    Some(button(asking).on_click(cx.listener(move |this, _, _, cx| {
        if this.os.settings.removing.as_deref() == Some(id.as_str()) {
            this.os.settings.removing = None;
            this.problem = component_files::remove(&entry).err().map(|e| crate::Problem::of("Couldn't remove the component.", format!("{}: {e}", entry.display())));
            if list.contains(&id) {
                let rest: Vec<&String> = list.iter().filter(|p| **p != id).collect();
                super::setup::set_now(this, json!(["namios", "components"]), json!(rest), cx);
            }
            this.os.settings.live = super::preferences::Live::read(Part::Components);
        } else {
            this.os.settings.removing = Some(id.clone());
        }
        cx.notify();
    })))
}

pub fn open(g: &mut Shell, id: &str, cx: &mut Context<Shell>) {
    super::preferences::open(g, Part::Components, cx);
    let Some(component) = component_files::all().into_iter().find(|p| p.id == id && p.program.is_some()) else { return };
    let view = component_view::open(component, Place::Settings, cx);
    cx.observe(&view, |_, _, cx| cx.notify()).detach();
    g.os.component = Some(view);
    cx.notify();
}

/// Another page is shown: the component stops.
pub fn leave(g: &mut Shell, cx: &mut Context<Shell>) {
    component_gallery::leave(g);
    if let Some(view) = g.os.component.take() {
        component_view::close(view, cx);
    }
}

pub fn side_row(g: &Shell, id: &'static str, name: &'static str, cx: &mut Context<Shell>) -> Stateful<Div> {
    let on = g.page == Page::Os(OsPage::Settings) && g.os.component.as_ref().is_some_and(|v| v.read(cx).component.id == id);
    let icon = LISTED.lock().ok().and_then(|l| l.iter().find(|c| c.0 == id).map(|c| c.2)).unwrap_or("plug");
    crate::ui::side_row(ElementId::Name(format!("component-page-{id}").into()), on)
        .cursor_pointer()
        .role(gpui::Role::Button)
        .aria_label(name)
        .stop_in(&g.nav_scroll, cx)
        .on_click(cx.listener(move |this, _, _, cx| open(this, id, cx)))
        .child(glyph(icon, 16., crate::ui::side_icon(on, true)))
        .child(div().flex_1().min_w_0().child(crate::tip::cut(name)))
}

pub fn tell_desktop(line: String) {
    std::thread::spawn(move || {
        use std::io::Write;
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(std::path::Path::new(&dir).join("nami-desktop.sock")) {
            let _ = s.write_all(line.as_bytes());
        }
    });
}

pub fn notify(component: &Component, title: String, text: String, _: &mut gpui::App) {
    tell_desktop(format!("{}\n", serde_json::json!({ "do": "notify", "app": component.name, "title": title, "body": text })));
}

pub fn open_or_closed(id: &str, open: bool, _: &mut gpui::App) {
    tell_desktop(format!("component-{} {id}\n", if open { "open" } else { "closed" }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_that_name_a_package() {
        let good = "github:ada/nami-packages/packages/pomodoro";
        assert_eq!(address_of(&format!(" {good}/ ")).as_deref(), Some(good));
        assert_eq!(address_of(&format!("nami install --user {good}@v1")), Some(format!("{good}@v1")));
        for bad in ["", "https://github.com/ada/x", "github:ada/x", "github:ada/x/packages", "github:ada/x/packages/a b", "github:ada/../packages/x", "github:ada/x/packages/y;rm", "github:ada/x/packages/y@", "github:ada/x/other/y"] {
            assert_eq!(address_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_line_that_installed_it() {
        let listed = [json!("ripgrep"), json!("github:ada/x/packages/pomodoro-2"), json!({ "github:ada/x/packages/pomodoro@v1#approved=abc": { "files": {} } })];
        assert_eq!(line_of(&listed, "pomodoro"), Some("github:ada/x/packages/pomodoro@v1#approved=abc"));
        assert_eq!(line_of(&listed, "weather"), None);
        let component = |from| Component { id: String::new(), name: String::new(), about: String::new(), dir: Default::default(), program: None, from };
        assert_eq!(from_line(&component(From::Package), line_of(&listed, "pomodoro")).unwrap(), "github.com/ada/x/packages/pomodoro");
        assert_eq!(from_line(&component(From::Package), None).unwrap(), "A package");
        assert_eq!(from_line(&component(From::Own), None), None);
    }
}
