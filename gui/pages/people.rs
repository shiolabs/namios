//! People (admins only): the users in system.nami, children's limits, and everyone's own
//! picture and hint (AccountsService). Passwords go to `nami apply`, never into the file.

use gpui::prelude::*;
use crate::look::Stop;
use crate::look::Press;
use gpui::{Context, Div, ElementId, Entity, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;
use serde_json::{Value, json};

use std::collections::HashMap;

use crate::input::TextInput;
use crate::picker::{Chosen, Picker};
use crate::ui::{button, catalog_icon, color, icon, tick};
use crate::Shell;

/// When a child is first limited.
const HOURS: &str = "07:00-20:00";

pub struct Form {
    pub login: Entity<TextInput>,
    pub name: Entity<TextInput>,
    pub password: Entity<TextInput>,
    pub again: Entity<TextInput>,
    pub admin: bool,
    pub child: bool,
    pub removing: Option<String>,
    pub block: HashMap<String, (Entity<Picker>, Vec<String>)>,
    /// Includes those its sets bring (from the flat file).
    pub apps: Option<Vec<String>>,
    pub hint: Entity<TextInput>,
    pub hint_read: bool,
    pub picture: Option<std::path::PathBuf>,
    pub said: Option<String>,
}

impl Form {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        Form {
            login: cx.new(|cx| TextInput::new(cx, "Username", "", false)),
            name: cx.new(|cx| TextInput::new(cx, "Full name", "", false)),
            password: cx.new(|cx| TextInput::new(cx, "Password", "", true)),
            again: cx.new(|cx| TextInput::new(cx, "Verify", "", true)),
            admin: false,
            child: false,
            removing: None,
            block: HashMap::new(),
            apps: None,
            hint: cx.new(|cx| TextInput::new(cx, "Password hint", "", false)),
            hint_read: false,
            picture: None,
            said: None,
        }
    }
}

fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn check_new(g: &Shell, cx: &gpui::App) -> Result<(), String> {
    let login = g.text(&g.os.people.login, cx);
    if !name_ok(&login) {
        return Err("Use lowercase letters, digits and hyphens.".into());
    }
    if g.system.get("users").and_then(|u| u.get(&login)).is_some() {
        return Err(format!("{login} already exists."));
    }
    let (a, b) = (&g.os.people.password.read(cx).content, &g.os.people.again.read(cx).content);
    if a.is_empty() {
        return Err(format!("Enter a password for {login}."));
    }
    if a != b {
        return Err("The passwords don't match.".into());
    }
    Ok(())
}

fn add(g: &mut Shell, cx: &mut Context<Shell>) {
    if check_new(g, cx).is_err() {
        return;
    }
    let login = g.text(&g.os.people.login, cx);
    let name = g.text(&g.os.people.name, cx);
    let mut person = serde_json::Map::new();
    if g.os.people.admin {
        person.insert("admin".into(), true.into());
    }
    if g.os.people.child {
        person.insert("child".into(), true.into());
    }
    if !name.is_empty() {
        person.insert("name".into(), name.into());
    }
    g.passwords.push((login.clone(), g.os.people.password.read(cx).content.to_string()));
    let about = format!("Adding {login} to this computer.");
    g.edit_saying(true, json!({ "set": { "path": ["users", login], "value": Value::Object(person) } }), &about, cx);
    for f in [g.os.people.login.clone(), g.os.people.name.clone(), g.os.people.password.clone(), g.os.people.again.clone()] {
        f.update(cx, |f, cx| f.set(cx, ""));
    }
    g.os.people.admin = false;
    g.os.people.child = false;
}

fn face(name: &str, picture: Option<std::path::PathBuf>, size: f32) -> gpui::AnyElement {
    match picture {
        Some(path) => gpui::img(path).size(px(size)).flex_none().rounded_full().into_any_element(),
        None => div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(crate::ui::ink(0x24))
            .text_color(rgb(color::text()))
            .text_size(px(size * 0.44))
            .font_weight(FontWeight::SEMIBOLD)
            .child(name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default())
            .into_any_element(),
    }
}

/// AccountsService stores a copy.
fn choose_picture(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let picked = cx
            .background_executor()
            .spawn(async { std::process::Command::new("zenity").args(["--file-selection", "--title=Choose your picture", "--file-filter=Pictures | *.png *.jpg *.jpeg *.webp"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default() })
            .await;
        if picked.is_empty() {
            return;
        }
        let file = picked.clone();
        let done = cx.background_executor().spawn(async move { crate::accounts::set_picture(&file) }).await;
        let _ = this.update(cx, |g, cx| {
            match done {
                Ok(()) => {
                    g.os.people.picture = Some(picked.into());
                    g.os.people.said = None;
                }
                Err(why) => g.os.people.said = Some(format!("Couldn't change your picture. {why}")),
            }
            cx.notify();
        });
    })
    .detach();
}

fn own_change(g: &mut Shell, cx: &mut Context<Shell>, change: impl FnOnce() -> Result<(), String> + Send + 'static, done: &'static str, then: impl FnOnce(&mut Shell) + 'static) {
    g.os.people.said = None;
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async move { change() }).await;
        let _ = this.update(cx, |g, cx| {
            match result {
                Ok(()) => {
                    g.os.people.said = Some(done.to_string());
                    then(g);
                }
                Err(why) => g.os.people.said = Some(format!("Couldn't save the change. {why}")),
            }
            cx.notify();
        });
    })
    .detach();
}

fn yours(g: &mut Shell, has_picture: bool, cx: &mut Context<Shell>) -> Div {
    if !g.os.people.hint_read {
        g.os.people.hint_read = true;
        cx.spawn(async move |this, cx| {
            let hint = cx.background_executor().spawn(async { crate::accounts::hint() }).await.unwrap_or_default();
            let _ = this.update(cx, |g, cx| g.os.people.hint.update(cx, |f, cx| f.set(cx, &hint)));
        })
        .detach();
    }
    let small = |id: &'static str, text: &'static str| div().id(id).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).cursor_pointer().press().hover(|s| s.text_color(rgb(color::text()))).child(text);
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .pl(px(52.))
        .pb(px(12.))
        .border_b_1()
        .border_color(rgb(color::soft()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(small("picture-choose", "Choose Picture…").stop(cx).on_click(cx.listener(|_, _, _, cx| choose_picture(cx))))
                .when(has_picture, |d| {
                    d.child(small("picture-remove", "Remove Picture").stop(cx).on_click(cx.listener(|g, _, _, cx| {
                        own_change(g, cx, || crate::accounts::set_picture(""), "Picture removed. Your initial is shown instead.", |g| g.os.people.picture = None);
                    })))
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().w(px(260.)).child(g.os.people.hint.clone()))
                .child(button("hint-set", "Set Hint", false, true).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                    let hint = g.text(&g.os.people.hint, cx);
                    // An empty hint takes the hint away; said so, not "Hint set."
                    let said = if hint.trim().is_empty() { "Hint removed." } else { "Hint set. It appears after three incorrect passwords." };
                    own_change(g, cx, move || crate::accounts::set_hint(&hint), said, |_| {});
                }))),
        )
        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(g.os.people.said.clone().unwrap_or_else(|| "Your picture appears on the login and lock screens. Your hint appears after three incorrect passwords.".into())))
}

fn blocked(id: ElementId, attr: &str, name: &str) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(4.))
        .pr(px(10.))
        .h(px(28.))
        .rounded_full()
        .border_1()
        .border_color(color::hairline())
        .bg(rgb(color::panel()))
        .text_size(px(text::META))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.border_color(rgb(color::text())))
        .child(icon(catalog_icon(attr).as_deref(), name, 18.))
        .child(name.to_string())
        .child(div().text_color(rgb(color::muted())).child("×"))
}

fn split_hours(h: &str) -> (String, String) {
    let (a, b) = h.split_once('-').unwrap_or(("07:00", "20:00"));
    (a.trim().to_string(), b.trim().to_string())
}

/// Half an hour per `by`, clamped to 00:00..24:00.
fn step(t: &str, by: i32) -> String {
    let (h, m) = t.split_once(':').unwrap_or(("0", "0"));
    let halves = (h.parse::<i32>().unwrap_or(0) * 60 + m.parse::<i32>().unwrap_or(0)) / 30;
    let n = (halves + by).clamp(0, 48);
    format!("{:02}:{:02}", n / 2, (n % 2) * 30)
}

fn stepper(login: &str, end: bool, time: &str, cx: &mut Context<Shell>) -> Div {
    let side = if end { "to" } else { "from" };
    let button = |by: i32, cx: &mut Context<Shell>| {
        let l = login.to_string();
        div()
            .id(ElementId::Name(format!("hours-{side}-{by}-{login}").into()))
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(crate::look::round(crate::look::shape::ROW))
            .border_1()
            .border_color(color::hairline())
            .bg(rgb(color::panel()))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(color::text())))
            .active(|s| s.opacity(0.7))
            .child(if by < 0 { "−" } else { "+" })
            .stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                let now = g.system.get("users").and_then(|u| u.get(&l)).and_then(|u| u.get("hours")).and_then(Value::as_str).unwrap_or(HOURS).to_string();
                let (a, b) = split_hours(&now);
                let next = if end { format!("{a}-{}", step(&b, by)) } else { format!("{}-{b}", step(&a, by)) };
                g.edit(true, json!({ "set": { "path": ["users", l, "hours"], "value": next } }), cx);
            }))
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(button(-1, cx))
        .child(div().w(px(46.)).flex().justify_center().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(time.to_string()))
        .child(button(1, cx))
}

/// Apps with a menu entry: from the computer's flat file, else those its file lists.
fn computer_apps(g: &mut Shell, cx: &mut Context<Shell>) -> Vec<String> {
    if g.os.people.apps.is_none() {
        let flat = crate::nami::get(std::path::Path::new("/etc/nami/computer.flat.nami")).unwrap_or(Value::Null);
        let from = if flat.get("packages").is_some() { flat } else { g.system.clone() };
        let all: Vec<String> = super::packages(&from).iter().map(super::entry_name).filter(|n| !n.contains('/') && !crate::nami::is_nami_file(n)).collect();
        g.learn_names(all.clone(), cx);
        g.os.people.apps = Some(all);
    }
    let mut apps: Vec<String> = g.os.people.apps.clone().unwrap_or_default().into_iter().filter(|a| g.launchers.contains_key(a)).collect();
    apps.sort_by_key(|a| g.app_name(a).to_lowercase());
    apps
}

fn child_limits(g: &mut Shell, login: &str, u: &Value, cx: &mut Context<Shell>) -> Div {
    let who = u.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).unwrap_or(login).to_string();
    let first = who.split_whitespace().next().unwrap_or(&who).to_string();
    let hours = u.get("hours").and_then(Value::as_str).map(String::from);
    let without: Vec<String> = u.get("without").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();

    let (from, to) = split_hours(hours.as_deref().unwrap_or(HOURS));
    let (from_el, to_el) = (stepper(login, false, &from, cx), stepper(login, true, &to, cx));

    let offered: Vec<String> = computer_apps(g, cx).into_iter().filter(|a| !without.contains(a)).collect();
    let adder = match g.os.people.block.get(login).filter(|(_, o)| *o == offered) {
        Some((p, _)) => p.clone(),
        None => {
            let options: Vec<(String, String)> = offered.iter().map(|a| (a.clone(), g.app_name(a))).collect();
            let p = cx.new(|cx| Picker::action(cx, "Add App…", "Search for an app", options));
            let l = login.to_string();
            cx.subscribe(&p, move |g, _, Chosen(v): &Chosen, cx| {
                g.edit(true, json!({ "add": { "path": ["users", l, "without"], "value": v } }), cx);
            })
            .detach();
            g.os.people.block.insert(login.to_string(), (p.clone(), offered));
            p
        }
    };

    let limited = hours.is_some();
    let (l1, l2) = (login.to_string(), login.to_string());
    let label = |t: &str| div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).w(px(150.)).flex_none().child(t.to_string());
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .pl(px(14.))
        .pb(px(12.))
        .border_b_1()
        .border_color(rgb(color::soft()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(text::CALLOUT))
                .child(label("Hours"))
                .child(tick(ElementId::Name(format!("hours-{login}").into()), limited).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                    let op = if limited { json!({ "unset": { "path": ["users", l1, "hours"] } }) } else { json!({ "set": { "path": ["users", l1, "hours"], "value": HOURS } }) };
                    this.edit(true, op, cx);
                })))
                .child(if limited { "Only between" } else { "Anytime" })
                .when(limited, |d| d.child(from_el).child("and").child(to_el))
                .when(limited && from >= to, |d| d.child(div().text_color(rgb(color::bad())).child("The start time must be before the end time"))),
        )
        .when(limited, |d| d.child(div().text_size(px(text::META)).text_color(rgb(color::muted())).pl(px(158.)).child(format!("{first} can log in only during these hours and is logged out when time is up."))))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(label(&format!("Apps {first} can't use")))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .when(without.is_empty(), |d| d.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("None")))
                        .children(without.iter().enumerate().map(|(i, a)| {
                            let (l, v) = (l2.clone(), a.clone());
                            blocked(ElementId::Name(format!("without-{login}-{i}").into()), a, &g.app_name(a)).stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                                this.edit(true, json!({ "remove": { "path": ["users", l, "without"], "value": v } }), cx);
                            }))
                        }))
                        .child(adder),
                ),
        )
}

/// For when system.nami is unreadable: logins from /etc/passwd (UID 1000+), admins by
/// wheel, sudo or admin group.
pub fn seen(passwd: &str, group: &str) -> serde_json::Map<String, Value> {
    let members = |names: &[&str]| -> Vec<String> {
        group.lines().filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() >= 4 && names.contains(&f[0])).then(|| f[3].split(',').filter(|m| !m.is_empty()).map(String::from).collect::<Vec<_>>())
        }).flatten().collect()
    };
    let (admins, children) = (members(&["wheel", "sudo", "admin"]), members(&["children"]));
    let mut out = serde_json::Map::new();
    for l in passwd.lines() {
        let f: Vec<&str> = l.split(':').collect();
        let (Some(login), Some(uid), Some(shell)) = (f.first(), f.get(2).and_then(|u| u.parse::<u32>().ok()), f.get(6)) else { continue };
        if !(1000..60000).contains(&uid) || shell.ends_with("nologin") || shell.ends_with("/false") {
            continue;
        }
        let mut person = serde_json::Map::new();
        if let Some(name) = f.get(4).and_then(|g| g.split(',').next()).filter(|n| !n.is_empty()) {
            person.insert("name".into(), name.into());
        }
        if admins.iter().any(|a| a == login) {
            person.insert("admin".into(), true.into());
        } else if children.iter().any(|c| c == login) {
            person.insert("child".into(), true.into());
        }
        out.insert(login.to_string(), Value::Object(person));
    }
    out
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let may = g.may_change();
    let users = if may {
        g.system.get("users").and_then(Value::as_object).cloned().unwrap_or_default()
    } else {
        seen(&std::fs::read_to_string("/etc/passwd").unwrap_or_default(), &std::fs::read_to_string("/etc/group").unwrap_or_default())
    };
    let me = std::env::var("USER").unwrap_or_default();
    let admins = users.values().filter(|u| u.get("admin").and_then(Value::as_bool) == Some(true)).count();
    let mut list = div().flex().flex_col();
    for (n, (login, u)) in users.into_iter().enumerate() {
        let admin = u.get("admin").and_then(Value::as_bool) == Some(true);
        let child = u.get("child").and_then(Value::as_bool) == Some(true);
        let lc = login.clone();
        let full = u.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let new = g.passwords.iter().any(|(l, _)| *l == login);
        // You and the last admin can't be removed.
        let can_go = login != me && !(admin && admins == 1);
        let (l1, l2, l3) = (login.clone(), login.clone(), login.clone());
        let removing = g.os.people.removing.as_deref() == Some(login.as_str());
        let picture = if login == me { g.os.people.picture.clone().or_else(|| crate::accounts::picture_of(&login)) } else { crate::accounts::picture_of(&login) };
        let has_picture = picture.is_some();
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(10.))
                .when(login != me, |d| d.border_b_1().border_color(rgb(color::soft())))
                .child(face(if full.is_empty() { &login } else { &full }, picture, 40.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(text::BODY)).font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(format!("{login}{}", if login == me { " (you)" } else if new { " (new)" } else { "" }))))
                        .when(!full.is_empty(), |d| d.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(crate::tip::cut(full)))),
                )
                .child(super::locked(!may,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(text::CALLOUT))
                        .child(tick(ElementId::NamedInteger("admin".into(), n as u64), admin).when(!(admin && admins == 1), |t| {
                            t.stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                                let op = if admin { json!({ "unset": { "path": ["users", l1, "admin"] } }) } else { json!({ "set": { "path": ["users", l1, "admin"], "value": true } }) };
                                if !admin && child {
                                    for key in ["child", "hours", "without"] {
                                        this.edit(true, json!({ "unset": { "path": ["users", l1, key] } }), cx);
                                    }
                                }
                                this.edit(true, op, cx);
                            }))
                        }))
                        .child("Administrator")
                        .child(tick(ElementId::NamedInteger("child".into(), n as u64), child).when(login != me && !(admin && admins == 1), |t| {
                            t.stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                                if child {
                                    for key in ["child", "hours", "without"] {
                                        this.edit(true, json!({ "unset": { "path": ["users", lc, key] } }), cx);
                                    }
                                } else {
                                    if admin {
                                        this.edit(true, json!({ "unset": { "path": ["users", lc, "admin"] } }), cx);
                                    }
                                    this.edit(true, json!({ "set": { "path": ["users", lc, "child"], "value": true } }), cx);
                                }
                            }))
                        }))
                        .child("Child"),
                ))
                .child(super::locked(!may, if removing {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::bad())).child("They won't be able to log in. Their files are kept."))
                        .child(crate::look::destructive_button("remove-yes", "Remove").stop(cx).on_click(cx.listener(move |this, _, _, cx| {
                            this.os.people.removing = None;
                            this.passwords.retain(|(l, _)| *l != l2);
                            // Undo restores the entry: the user was only locked out, files and password stay.
                            let was = this.system["users"][l2.as_str()].clone();
                            let taking = crate::Taking {
                                about: format!("Removing {l2} from this computer."),
                                doing: format!("Removing {l2}"),
                                said: format!("{l2} was removed."),
                                back: json!({ "set": { "path": ["users", l2], "value": was } }),
                                back_about: format!("Restoring {l2} on this computer."),
                                back_doing: format!("Restoring {l2}"),
                            };
                            this.edit_with_undo(true, json!({ "unset": { "path": ["users", l2] } }), taking, cx);
                        })))
                        .child(button("remove-no", "Cancel", false, true).stop(cx).on_click(cx.listener(|this, _, _, cx| {
                            this.os.people.removing = None;
                            cx.notify();
                        })))
                } else {
                    div().child(button("remove", "Remove", false, can_go).id(ElementId::NamedInteger("remove".into(), n as u64)).when(can_go, |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.os.people.removing = Some(l3.clone());
                            cx.notify();
                        }))
                    }))
                })),
        );
        if login == me {
            list = list.child(yours(g, has_picture, cx));
        }
        // Limits live in system.nami, so shown only once unlocked.
        if child && may {
            list = list.child(child_limits(g, &login, &u, cx));
        }
    }

    let why = check_new(g, cx).err();
    let typed = !g.text(&g.os.people.login, cx).is_empty();
    let (admin_new, child_new) = (g.os.people.admin, g.os.people.child);
    let adding = div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).mt(px(10.)).child("Add Person"))
        .child(if crate::fit::narrower(640.) {
            div()
                .grid()
                .grid_cols(2)
                .gap(px(10.))
                .child(g.os.people.login.clone())
                .child(g.os.people.name.clone())
                .child(g.os.people.password.clone())
                .child(g.os.people.again.clone())
        } else {
            div()
                .flex()
                .gap(px(10.))
                .items_center()
                .child(div().w(px(130.)).child(g.os.people.login.clone()))
                .child(div().flex_1().min_w_0().child(g.os.people.name.clone()))
                .child(div().w(px(130.)).child(g.os.people.password.clone()))
                .child(div().w(px(130.)).child(g.os.people.again.clone()))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(tick("new-admin".into(), admin_new).stop(cx).on_click(cx.listener(|this, _, _, cx| {
                    this.os.people.admin = !this.os.people.admin;
                    this.os.people.child &= !this.os.people.admin;
                    cx.notify();
                })))
                .child(div().text_size(px(text::CALLOUT)).child("Administrator"))
                .child(tick("new-child".into(), child_new).stop(cx).on_click(cx.listener(|this, _, _, cx| {
                    this.os.people.child = !this.os.people.child;
                    this.os.people.admin &= !this.os.people.child;
                    cx.notify();
                })))
                .child(div().text_size(px(text::CALLOUT)).child("Child"))
                .child(div().flex_1())
                .when_some(why.filter(|_| typed), |d, why| d.child(div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(why)))
                .child(button("add-person", "Add", true, check_new(g, cx).is_ok()).stop(cx).on_click(cx.listener(|this, _, _, cx| add(this, cx)))),
        )
        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child("The password is set when the user is added. It's never saved in the configuration file."));
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(crate::ui::intro("The people who use this computer. Administrators can change settings for everyone. Each person has their own files, and children have the limits you set."))
        .children(super::lock_row(g, "people-unlock", cx))
        .child(list)
        .child(super::locked(!may, adding))
}

#[cfg(test)]
mod tests {
    #[test]
    fn locked_people_are_those_with_a_login_and_their_groups() {
        let passwd = "root:x:0:0:System administrator:/root:/bin/sh\nada:x:1000:100:Ada Lovelace,,,:/home/ada:/run/current-system/sw/bin/bash\nsam:x:1001:100::/home/sam:/bin/bash\nkit:x:1002:100:Kit:/home/kit:/bin/bash\ngreeter:x:1003:1003::/var/empty:/run/current-system/sw/bin/nologin\nnobody:x:65534:65534::/var/empty:/bin/false\n";
        let group = "wheel:x:1:ada\nchildren:x:990:kit\nusers:x:100:ada,sam,kit\n";
        let seen = super::seen(passwd, group);
        let mut logins: Vec<&String> = seen.keys().collect();
        logins.sort();
        assert_eq!(logins, ["ada", "kit", "sam"]);
        assert_eq!(seen["ada"], serde_json::json!({ "name": "Ada Lovelace", "admin": true }));
        assert_eq!(seen["sam"], serde_json::json!({}));
        assert_eq!(seen["kit"], serde_json::json!({ "name": "Kit", "child": true }));
    }
}
