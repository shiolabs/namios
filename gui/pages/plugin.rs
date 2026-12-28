//! Settings › Plugins: the plugins there are, and adding one. And a plugin's own page: its view
//! (`plugin_view`), and its line in the sidebar.

use std::sync::Mutex;

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, Stateful, div};
use serde_json::{Value, json};

use crate::icons::glyph;
use crate::look::Stop;
use crate::namios::OsPage;
use crate::look::px;
use crate::plugin_files::{self, From, Plugin};
use crate::plugin_run::Place;
use crate::ui::{pill, said_switch, setting_card as card, setting_row as row, switch};
use crate::{Page, Shell, plugin_view};

use super::explore::Target;
use super::preferences::Part;
use super::{community, entry_key};

/// The plugins turned on that have a page: folder and name. (The sidebar's lines are Copy, so
/// a name is kept for good; there are few.)
static LISTED: Mutex<Vec<(&'static str, &'static str)>> = Mutex::new(Vec::new());

pub fn listed() -> Vec<(&'static str, &'static str)> {
    LISTED.lock().map(|l| l.clone()).unwrap_or_default()
}

/// Read again as the person's file is.
pub fn look(g: &Shell) {
    let on = turned_on(g);
    let all: Vec<Plugin> = plugin_files::all().into_iter().filter(|p| p.on(&on)).collect();
    crate::widget_layout::know(&all);
    let now: Vec<(String, String)> = all.into_iter().filter(|p| p.program.as_ref().is_some_and(|p| p.settings)).map(|p| (p.id, p.name)).collect();
    if let Ok(mut l) = LISTED.lock() {
        if l.len() != now.len() || l.iter().zip(&now).any(|(a, b)| (a.0, a.1) != (b.0.as_str(), b.1.as_str())) {
            *l = now.into_iter().map(|(id, name)| (&*id.leak(), &*name.leak())).collect();
        }
    }
}

fn turned_on(g: &Shell) -> Vec<String> {
    g.user["namios"]["plugins"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect()
}

/// Where the plugins are found and shared.
const STORE: &str = "https://namios.dev/plugins";

/// The line that installs the plugin of this name: a package's folder is its name.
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
    let said = g.os.settings.plugin_address.read(cx).content.clone();
    let Some(address) = address_of(&said) else {
        g.problem = Some("Enter an address such as github:ada/nami-packages/packages/pomodoro.".into());
        return cx.notify();
    };
    let id = community::address(&address).rsplit('/').next().unwrap_or_default().to_string();
    if plugin_files::own_folder().join(&id).symlink_metadata().is_ok() {
        g.problem = Some(format!("A plugin named {id} is already installed.").into());
        return cx.notify();
    }
    g.problem = None;
    g.os.settings.plugin_address.update(cx, |f, cx| f.set(cx, ""));
    community::ask(g, Target::file(g, false), &address, cx);
}

/// Where it's from, for its row; none for the person's own and namiOS's.
fn from_line(plugin: &Plugin, line: Option<&str>) -> Option<String> {
    match line {
        Some(l) => Some(match community::address(l).strip_prefix("github:") {
            Some(a) => format!("From github.com/{a}."),
            None => format!("From {l}."),
        }),
        None => (plugin.from == From::Package).then(|| "Installed by a package.".to_string()),
    }
}

/// Settings › Plugins.
pub fn list(g: &Shell, body: Div, cx: &mut Context<Shell>) -> Div {
    let plugins = g.os.settings.live.plugins.clone();
    let on = turned_on(g);
    let n = plugins.len();
    let rows: Vec<Div> = plugins.into_iter().enumerate().map(|(i, plugin)| {
        let id = plugin.id.clone();
        let is_on = plugin.on(&on);
        let installed = matches!(plugin.from, From::Package | From::Linked).then(|| installed_by(g, &id)).flatten();
        // One a package installed is on; it's removed to turn it off.
        let toggle = (!plugin.always_on()).then(|| {
            let (list, id) = (on.clone(), id.clone());
            said_switch(switch(ElementId::Name(format!("plugin-{id}").into()), is_on), &plugin.name, is_on).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                let mut list = list.clone();
                if is_on { list.retain(|p| *p != id) } else { list.push(id.clone()) }
                super::setup::set_now(this, json!(["namios", "plugins"]), json!(list), cx);
            }))
        });
        let remove = remove_button(g, &plugin, installed.as_ref(), &on, cx);
        let open = plugin.program.as_ref().is_some_and(|p| p.settings && is_on).then(|| {
            let id = id.clone();
            pill(ElementId::Name(format!("plugin-open-{id}").into()), "Open", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| open(this, &id, cx)))
        });
        // One that asks for more than it was allowed doesn't run until it's allowed here, or where it shows.
        let allow = plugin.program.as_ref().filter(|p| is_on && !plugin_files::is_allowed(&id, &p.access)).map(|p| {
            let (id, access) = (id.clone(), p.access.clone());
            pill(ElementId::Name(format!("plugin-allow-{id}").into()), "Allow", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                this.problem = plugin_files::allow(&id, &access).err().map(|e| crate::Problem::of("The access couldn't be saved.", e.to_string()));
                cx.notify();
            }))
        });
        // What it may reach, before it's turned on.
        let access = match &plugin.program {
            Some(p) if p.access.is_empty() => Some("It has no access to your files or the network.".to_string()),
            Some(p) => Some(p.access.said().join(" ")),
            None => None,
        };
        let about = [Some(plugin.about.clone()).filter(|a| !a.is_empty()), access, from_line(&plugin, installed.as_ref().map(|i| i.1.as_str()))].into_iter().flatten().collect::<Vec<_>>().join(" ");
        row(&plugin.name, &about, div().flex().items_center().gap(px(8.)).children(allow).children(open).children(remove).children(toggle).into_any_element(), i + 1 == n)
    }).collect();
    let field = g.os.settings.plugin_address.clone();
    let install = pill("plugin-add".into(), "Install", false).stop(cx).on_click(cx.listener(|this, _, _, cx| add(this, cx)));
    let store = pill("plugin-store".into(), "Open", false).role(gpui::Role::Link).stop(cx).on_click(cx.listener(|_, _, _, cx| cx.open_url(STORE)));
    let folder = plugin_files::own_folder().display().to_string();
    body.when(!rows.is_empty(), |d| d.child(card("", rows)))
        .child(card("Add a Plugin", vec![
            row("Find plugins", "Opens namios.dev/plugins in your browser.", store.into_any_element(), false),
            row("Install from GitHub", "You see what it does before it's installed.", div().flex().items_center().gap(px(8.)).child(div().w(px(270.)).child(field)).child(install).into_any_element(), true),
        ]))
        .child(crate::look::footnote(format!("To make your own, run nami plugin new in Terminal. Plugins in {folder} are listed here.")))
}

/// Remove: nami's, for one it installed; the folder or link of the person's own.
fn remove_button(g: &Shell, plugin: &Plugin, installed: Option<&(Target, String)>, on: &[String], cx: &mut Context<Shell>) -> Option<Stateful<Div>> {
    let id = plugin.id.clone();
    let button = |asking| pill(ElementId::Name(format!("plugin-remove-{id}").into()), "Remove", asking).stop(cx);
    if let Some((target, line)) = installed {
        // (A line that's a folder of the person's is theirs to change, in the file.)
        let (target, line) = (target.clone(), line.clone());
        return line.starts_with("github:").then(|| button(false).on_click(cx.listener(move |this, _, _, cx| community::ask_remove(this, target.clone(), &line, cx))));
    }
    if !matches!(plugin.from, From::Own | From::Linked) {
        return None;
    }
    let asking = g.os.settings.removing.as_deref() == Some(plugin.id.as_str());
    let (id, entry, list) = (plugin.id.clone(), plugin.entry(), on.to_vec());
    Some(button(asking).on_click(cx.listener(move |this, _, _, cx| {
        if this.os.settings.removing.as_deref() == Some(id.as_str()) {
            this.os.settings.removing = None;
            this.problem = plugin_files::remove(&entry).err().map(|e| crate::Problem::of("Couldn't remove the plugin.", format!("{}: {e}", entry.display())));
            if list.contains(&id) {
                let rest: Vec<&String> = list.iter().filter(|p| **p != id).collect();
                super::setup::set_now(this, json!(["namios", "plugins"]), json!(rest), cx);
            }
            this.os.settings.live = super::preferences::Live::read(Part::Plugins);
        } else {
            this.os.settings.removing = Some(id.clone());
        }
        cx.notify();
    })))
}

pub fn open(g: &mut Shell, id: &str, cx: &mut Context<Shell>) {
    super::preferences::open(g, Part::Plugins, cx);
    let Some(plugin) = plugin_files::all().into_iter().find(|p| p.id == id && p.program.is_some()) else { return };
    let view = plugin_view::open(plugin, Place::Settings, cx);
    cx.observe(&view, |_, _, cx| cx.notify()).detach();
    g.os.plugin = Some(view);
    cx.notify();
}

/// Another page is shown: the plugin stops.
pub fn leave(g: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(view) = g.os.plugin.take() {
        plugin_view::close(view, cx);
    }
}

pub fn side_row(g: &Shell, id: &'static str, name: &'static str, cx: &mut Context<Shell>) -> Stateful<Div> {
    let on = g.page == Page::Os(OsPage::Settings) && g.os.plugin.as_ref().is_some_and(|v| v.read(cx).plugin.id == id);
    crate::ui::side_row(ElementId::Name(format!("plugin-page-{id}").into()), on)
        .cursor_pointer()
        .role(gpui::Role::Button)
        .aria_label(name)
        .stop_in(&g.nav_scroll, cx)
        .on_click(cx.listener(move |this, _, _, cx| open(this, id, cx)))
        .child(glyph("plug", 16., crate::ui::side_icon(on, true)))
        .child(div().flex_1().min_w_0().child(crate::tip::cut(name)))
}

fn tell_desktop(line: String) {
    std::thread::spawn(move || {
        use std::io::Write;
        let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(std::path::Path::new(&dir).join("nami-desktop.sock")) {
            let _ = s.write_all(line.as_bytes());
        }
    });
}

pub fn notify(plugin: &Plugin, title: String, text: String, _: &mut gpui::App) {
    tell_desktop(format!("{}\n", serde_json::json!({ "do": "notify", "app": plugin.name, "title": title, "body": text })));
}

pub fn open_or_closed(id: &str, open: bool, _: &mut gpui::App) {
    tell_desktop(format!("plugin-{} {id}\n", if open { "open" } else { "closed" }));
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
        let plugin = |from| Plugin { id: String::new(), name: String::new(), about: String::new(), dir: Default::default(), bar: None, widget: None, program: None, from };
        assert_eq!(from_line(&plugin(From::Package), line_of(&listed, "pomodoro")).unwrap(), "From github.com/ada/x/packages/pomodoro.");
        assert_eq!(from_line(&plugin(From::Package), None).unwrap(), "Installed by a package.");
        assert_eq!(from_line(&plugin(From::Own), None), None);
    }
}
