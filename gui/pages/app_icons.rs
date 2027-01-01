//! Settings › Appearance › App Icons: an icon theme for all apps, and a picture for one.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{Context, Div, ElementId, div, rgb};
use serde_json::{Value, json};

use super::preferences::card;
use super::setup;
use crate::Shell;
use crate::app_icon::{self, Own};
use crate::look::{Press, Stop, px, text};
use crate::ui::{color, pill};

/// An app as its .desktop file has it.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    said: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Icons {
    pub apps: Vec<App>,
    /// Each theme's folder, its name, and four of its icons of apps here.
    themes: Vec<(String, String, Vec<PathBuf>)>,
    dirs: Vec<PathBuf>,
    /// What's picked, and the icons it gives.
    now: std::cell::RefCell<(Option<Own>, Vec<Option<PathBuf>>)>,
}

/// What the page has open.
#[derive(Default)]
pub struct Open {
    all: bool,
    app: Option<String>,
}

impl Open {
    pub fn at(app: &str) -> Open {
        Open { all: true, app: Some(app.to_string()) }
    }
}

pub fn read(dirs: Vec<PathBuf>, apps: Vec<(String, String, Option<String>)>) -> Icons {
    let apps: Vec<App> = apps.into_iter().map(|(id, name, said)| App { id: id.trim_end_matches(".desktop").to_string(), name, said }).collect();
    let themes = app_icon::themes(&dirs)
        .into_iter()
        .filter_map(|(folder, name)| {
            let some: Vec<PathBuf> = apps.iter().filter_map(|a| app_icon::in_theme(&dirs, &folder, a.said.as_deref()?)).take(4).collect();
            // (One with no icon of an app here changes nothing.)
            (!some.is_empty()).then_some((folder, name, some))
        })
        .collect();
    Icons { apps, themes, dirs, now: Default::default() }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// As the person's file has it.
pub fn own_of(user: &Value) -> Own {
    Own::of(user["namios"]["icons"].as_object().into_iter().flatten().filter_map(|(name, said)| Some((name.as_str(), said.as_str()?))), &home())
}

/// Reads the file: for the pages that look icons up off the window's thread.
pub fn own_from_file() {
    let text = std::fs::read_to_string(crate::nami::user_file()).unwrap_or_default();
    let user = crate::nami::yaml(&text).ok().and_then(|v| serde_json::to_value(v).ok()).unwrap_or_default();
    app_icon::set_own(own_of(&user));
}

/// The name an app has in the file: gimp for org.gimp.GIMP, unless another app's is the same.
fn key_of(apps: &[App], id: &str) -> String {
    let short = |id: &str| id.rsplit('.').next().unwrap_or(id).to_lowercase();
    let mine = short(id);
    // (theme is the block's own word.)
    if mine == "theme" || apps.iter().filter(|a| short(&a.id) == mine).count() > 1 { id.to_string() } else { mine }
}

/// The line there is now for an app, by either name.
fn line_of(user: &Value, id: &str) -> Option<String> {
    let (id, short) = (id.to_lowercase(), id.rsplit('.').next().unwrap_or(id).to_lowercase());
    let lines = user["namios"]["icons"].as_object()?;
    lines.keys().find(|k| k.to_lowercase() == id).or_else(|| lines.keys().find(|k| k.to_lowercase() == short)).cloned()
}

fn choose(key: String, cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let picked = cx.background_executor().spawn(async { std::process::Command::new("zenity").args(["--file-selection", "--title=Choose an Icon", "--file-filter=Icons | *.svg *.png"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default() }).await;
        let _ = this.update(cx, |this, cx| picture(this, &key, &picked, cx));
    })
    .detach();
}

fn picture(g: &mut Shell, key: &str, file: &str, cx: &mut Context<Shell>) {
    if file.is_empty() {
        return;
    }
    if !app_icon::drawn(std::path::Path::new(file)) {
        g.problem = Some(crate::Problem::of("This file can't be an icon.", "An icon is an SVG or PNG file."));
        return cx.notify();
    }
    let said = std::path::Path::new(file).strip_prefix(home()).map_or_else(|_| file.to_string(), |rest| format!("~/{}", rest.display()));
    setup::set_now(g, json!(["namios", "icons", key]), json!(said), cx);
}

fn drawn(file: Option<&PathBuf>, name: &str, size: f32) -> gpui::AnyElement {
    crate::ui::icon(file.map(PathBuf::as_path), name, size)
}

pub fn render(g: &Shell, cx: &mut Context<Shell>) -> Div {
    let icons = &g.os.settings.live.icons;
    let open = &g.os.settings.icons;
    let own = own_of(&g.user);
    if icons.now.borrow().0.as_ref() != Some(&own) {
        app_icon::set_own(own.clone());
        let found = icons.apps.iter().map(|a| app_icon::of_app(&icons.dirs, &a.id, a.said.as_deref())).collect();
        *icons.now.borrow_mut() = (Some(own.clone()), found);
    }
    let now = icons.now.borrow();
    let round = crate::look::round(crate::look::shape::ROW);

    let plain: Vec<PathBuf> = icons.apps.iter().filter_map(|a| app_icon::of(&icons.dirs, a.said.as_deref()?)).take(4).collect();
    let themes = std::iter::once((String::new(), "namiOS".to_string(), plain)).chain(icons.themes.iter().cloned()).map(|(folder, name, some)| {
        let on = own.theme.as_deref().unwrap_or("") == folder;
        let group = div().w(px(136.)).h(px(64.)).rounded(round).bg(color::push()).flex().items_center().justify_center().gap(px(6.)).children(some.iter().map(|f| drawn(Some(f), &name, 24.)));
        div()
            .id(ElementId::Name(format!("icon-theme-{folder}").into()))
            .w(px(144.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .press()
            .role(gpui::Role::RadioButton)
            .aria_label(format!("Icon theme: {name}"))
            .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
            .stop(cx)
            .on_click(cx.listener(move |this, _, _, cx| setup::set_now(this, json!(["namios", "icons", "theme"]), if folder.is_empty() { Value::Null } else { json!(folder.clone()) }, cx)))
            .child(super::choice_art::ringed(on, group))
            .child(super::choice_art::caption(name, on))
    }).collect::<Vec<_>>();

    let tiles = open.all.then(|| {
        div().flex().flex_wrap().gap(px(4.)).children(icons.apps.iter().zip(now.1.iter()).map(|(app, file)| {
            let (id, picked) = (app.id.clone(), open.app.as_ref() == Some(&app.id));
            let (dropped, key) = (key_of(&icons.apps, &app.id), app.id.clone());
            let line = line_of(&g.user, &app.id);
            div()
                .id(ElementId::Name(format!("icon-app-{id}").into()))
                .w(px(88.))
                .p(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .rounded(round)
                .cursor_pointer()
                .press()
                .when(picked, |d| d.bg(color::row_picked()))
                .role(gpui::Role::Button)
                .aria_label(format!("Icon of {}", app.name))
                .stop(cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let open = &mut this.os.settings.icons.app;
                    *open = if open.as_ref() == Some(&id) { None } else { Some(id.clone()) };
                    cx.notify();
                }))
                .drag_over::<gpui::ExternalPaths>(|s, _, _, _| s.bg(color::row_picked()))
                .on_drop(cx.listener(move |this, files: &gpui::ExternalPaths, _, cx| {
                    let Some(file) = files.paths().first().map(|f| f.display().to_string()) else { return };
                    picture(this, line.as_deref().unwrap_or(&dropped), &file, cx);
                    this.os.settings.icons.app = Some(key.clone());
                }))
                .child(drawn(file.as_ref(), &app.name, 48.))
                .child(div().w_full().text_center().truncate().text_size(px(text::CAPTION)).text_color(rgb(color::text())).child(app.name.clone()))
        }))
    });
    let picked = open.app.as_ref().filter(|_| open.all).and_then(|id| icons.apps.iter().find(|a| a.id == *id)).map(|app| {
        let line = line_of(&g.user, &app.id);
        let key = line.clone().unwrap_or_else(|| key_of(&icons.apps, &app.id));
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().truncate().text_size(px(text::BODY)).text_color(rgb(color::text())).child(app.name.clone()))
            .children(line.map(|line| {
                pill("icon-own-off".into(), "Use App Icon", false).stop(cx).on_click(cx.listener(move |this, _, _, cx| setup::set_now(this, json!(["namios", "icons", line]), Value::Null, cx)))
            }))
            .child(pill("icon-choose".into(), "Choose Icon…", false).stop(cx).on_click(cx.listener(move |_, _, _, cx| choose(key.clone(), cx))))
    });
    let more = pill("icon-apps".into(), if open.all { "Done" } else { "Change an App's Icon…" }, false).stop(cx).on_click(cx.listener(|this, _, _, cx| {
        let open = &mut this.os.settings.icons;
        *open = Open { all: !open.all, app: None };
        cx.notify();
    }));
    card("App Icons", vec![
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(crate::look::shape::MODULE_INSET))
            .when(themes.len() > 1, |d| d.child(div().flex().flex_wrap().gap(px(12.)).children(themes)))
            .children(tiles)
            .children(picked)
            .child(div().flex().child(more)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apps_name_in_the_file() {
        let app = |id: &str| App { id: id.into(), name: id.into(), said: None };
        let apps = [app("firefox"), app("org.gimp.GIMP"), app("org.one.Notes"), app("org.two.Notes")];
        assert_eq!(key_of(&apps, "firefox"), "firefox");
        assert_eq!(key_of(&apps, "org.gimp.GIMP"), "gimp");
        assert_eq!(key_of(&apps, "org.two.Notes"), "org.two.Notes");
        let user = json!({ "namios": { "icons": { "theme": "Sea", "Gimp": "~/a.svg" } } });
        assert_eq!(line_of(&user, "org.gimp.GIMP").as_deref(), Some("Gimp"));
        assert_eq!(line_of(&user, "firefox"), None);
        assert_eq!(own_of(&user).theme.as_deref(), Some("Sea"));
    }
}
