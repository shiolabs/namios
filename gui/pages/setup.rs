//! Settings pages backed by user.nami.yaml: desktop settings and Terminal.
//! `set_now` is the instant-write path for desktop settings.

use gpui::prelude::*;
use crate::look::Press;
use gpui::{Context, Div, ElementId, Entity, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use super::{entry_name, packages};
use crate::input::TextInput;
use crate::ui::{button, color};
use crate::Shell;

const SHELLS: [&str; 3] = ["bash", "zsh", "fish"];

pub struct Form {
    pub env_key: Entity<TextInput>,
    pub env_value: Entity<TextInput>,
    pub alias: Entity<TextInput>,
    pub command: Entity<TextInput>,
}

impl Form {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        Form {
            env_key: cx.new(|cx| TextInput::new(cx, "EDITOR", "", false)),
            env_value: cx.new(|cx| TextInput::new(cx, "nvim", "", false)),
            alias: cx.new(|cx| TextInput::new(cx, "ll", "", false)),
            command: cx.new(|cx| TextInput::new(cx, "ls -l", "", false)),
        }
    }
}

/// `- zsh: { login-shell: true }`
fn login_entry(user: &Value) -> Option<Value> {
    packages(user).into_iter().find(|e| e.as_object().and_then(|m| m.values().next()).and_then(|v| v.get("login-shell")).and_then(Value::as_bool) == Some(true))
}

fn set_shell(g: &mut Shell, shell: &str, cx: &mut Context<Shell>) {
    if let Some(old) = login_entry(&g.user) {
        g.edit(false, json!({ "remove": { "path": ["packages"], "value": old } }), cx);
    }
    if shell != "bash" {
        if packages(&g.user).iter().any(|e| e.as_str() == Some(shell)) {
            g.edit(false, json!({ "remove": { "path": ["packages"], "value": shell } }), cx);
        }
        g.edit(false, json!({ "add": { "path": ["packages"], "value": { shell: { "login-shell": true } } } }), cx);
    }
}

pub fn windows_switch() -> Option<String> {
    crate::look::windows_switch()
}

/// The desktop watches the file, so no Apply. The UI updates at once; a failed write reverts it.
pub fn set_now(g: &mut Shell, path: Value, value: Value, cx: &mut Context<Shell>) {
    let Some(file) = g.file(false) else { return };
    let op = edit_of(&path, &value);
    if let Some(keys) = path.as_array() {
        put(&mut g.user, keys, value);
    }
    cx.notify();
    let written = write_in_turn(file, op);
    WRITING.fetch_add(1, Ordering::Relaxed);
    Shell::later(cx, move || written.recv().unwrap_or_else(|_| Err("nami didn't respond.".into())), |g, done, cx| {
        let left = WRITING.fetch_sub(1, Ordering::Relaxed) - 1;
        g.problem = done.err().map(crate::Problem::under("Couldn't change the setting."));
        if left == 0 || g.problem.is_some() {
            g.reload(cx);
        }
    });
}

/// `Null` and a key's absent default (`settings_index::without`) unset the key.
pub fn edit_of(path: &Value, value: &Value) -> Value {
    let keys: Vec<&str> = path.as_array().map(|p| p.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    match value {
        Value::Null => json!({ "unset": { "path": path } }),
        _ if crate::settings_index::without(&keys, value) => json!({ "unset": { "path": path } }),
        _ => json!({ "set": { "path": path, "value": value } }),
    }
}

static WRITING: AtomicUsize = AtomicUsize::new(0);

pub fn writing() -> bool {
    WRITING.load(Ordering::Relaxed) > 0
}

/// One thread, request order: a switch flipped twice quickly ends in its last state.
fn write_in_turn(file: PathBuf, op: Value) -> Receiver<Result<(), String>> {
    type Job = (PathBuf, Value, Sender<Result<(), String>>);
    static TURN: OnceLock<Sender<Job>> = OnceLock::new();
    let turn = TURN.get_or_init(|| {
        let (send, jobs) = channel::<Job>();
        std::thread::spawn(move || {
            for (file, op, done) in jobs {
                let _ = done.send(crate::nami::edit(&file, op));
            }
        });
        send
    });
    let (done, written) = channel();
    let _ = turn.send((file, op, done));
    written
}

/// Does nothing unless every key is a string.
fn put(file: &mut Value, keys: &[Value], value: Value) {
    let Some((last, under)) = keys.split_last().filter(|_| keys.iter().all(Value::is_string)) else { return };
    let mut at = file;
    for key in under.iter().filter_map(Value::as_str) {
        if !at.is_object() {
            *at = json!({});
        }
        at = &mut at[key];
    }
    if !at.is_object() {
        *at = json!({});
    }
    if let Some(last) = last.as_str() {
        at[last] = value;
    }
}

pub fn run_switch(script: &str, mode: &str) -> Option<crate::Problem> {
    crate::look::switch_windows(script, mode).err().map(crate::Problem::under("Couldn't switch the window layout."))
}

/// "scrolling", "tiling" or "floating".
pub fn windows_mode() -> &'static str {
    crate::look::windows_mode()
}

fn section(text: &str, about: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .mt(px(6.))
        .child(crate::look::group_heading(text))
        .child(crate::look::footnote(about.to_string()))
}

fn pairs(g: &mut Shell, key: &'static str, fields: (Entity<TextInput>, Entity<TextInput>), cx: &mut Context<Shell>) -> Div {
    let map = g.user.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
    let mut list = crate::look::group();
    for (n, (k, v)) in map.into_iter().enumerate() {
        let shown = v.as_str().map(String::from).unwrap_or_else(|| "(hidden)".to_string());
        let name = k.clone();
        // Removed at once; Undo restores the original value, secrets included.
        let taking = crate::Taking {
            about: crate::CHANGING.into(),
            doing: format!("Taking {k} away"),
            said: format!("{k} was removed."),
            back: json!({ "set": { "path": [key, k.clone()], "value": v.clone() } }),
            back_about: crate::CHANGING.into(),
            back_doing: format!("Putting {k} back"),
        };
        list = list.child(
            crate::look::group_row(false)
                .justify_start()
                .child(div().w(px(160.)).text_size(px(text::CALLOUT)).font_family("Geist Mono").child(k))
                .child(div().flex_1().min_w_0().text_size(px(text::CALLOUT)).font_family("Geist Mono").text_color(rgb(color::muted())).child(shown))
                .child(
                    div()
                        .id(ElementId::Name(format!("{key}-{n}").into()))
                        .size(px(24.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .text_size(px(16.))
                        .text_color(rgb(color::muted()))
                        .cursor_pointer()
                        .hover(|s| s.bg(color::push()))
                        .press_row()
                        .child("×")
                        .on_click(cx.listener(move |this, _, _, cx| this.edit_with_undo(false, json!({ "unset": { "path": [key, name] } }), taking.clone(), cx))),
                ),
        );
    }
    let (a, b) = fields;
    let (a2, b2) = (a.clone(), b.clone());
    list.child(
        crate::look::group_row(true)
            .gap(px(8.))
            .child(div().w(px(160.)).child(a))
            .child(div().flex_1().child(b))
            .child(button(if key == "env" { "add-env" } else { "add-alias" }, "Add", false, true).on_click(cx.listener(move |this, _, _, cx| {
                let (k, v) = (this.text(&a2, cx), this.text(&b2, cx));
                if k.is_empty() || v.is_empty() {
                    return;
                }
                this.edit(false, json!({ "set": { "path": [key, k], "value": v } }), cx);
                a2.update(cx, |f, cx| f.set(cx, ""));
                b2.update(cx, |f, cx| f.set(cx, ""));
            }))),
    )
}

pub fn terminal(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let now = login_entry(&g.user).map(|e| entry_name(&e)).unwrap_or_else(|| "bash".into());
    let env = (g.os.setup.env_key.clone(), g.os.setup.env_value.clone());
    let aliases = (g.os.setup.alias.clone(), g.os.setup.command.clone());
    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section("Login Shell", "The shell that terminals open."))
        .child(div().flex().px(px(crate::look::shape::MODULE_INSET)).child(crate::look::segments().children(SHELLS.iter().map(|s| {
            let s = *s;
            crate::look::segment(ElementId::Name(format!("shell-{s}").into()), s, now == s).role(gpui::Role::RadioButton).aria_label(format!("Login shell: {s}")).aria_toggled(if now == s { gpui::Toggled::True } else { gpui::Toggled::False }).on_click(cx.listener(move |this, _, _, cx| set_shell(this, s, cx)))
        }))))
        .child(section("Environment", "Variables available to every program you start."))
        .child(pairs(g, "env", env, cx))
        .child(section("Aliases", "Short names for commands in your shell."))
        .child(pairs(g, "aliases", aliases, cx))
        .child(section(
            "Run Any Command Once",
            "If you type a command that isn't installed, the terminal shows which package has it and offers to run it without installing. You can also start with a comma, as in , cowsay hi",
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_sets_where_the_file_will() {
        let mut file = json!({ "namios": { "sound": { "effects": false } }, "packages": ["git"] });
        put(&mut file, &[json!("namios"), json!("sound"), json!("effects")], json!(true));
        put(&mut file, &[json!("namios"), json!("appearance"), json!("wallpaper")], json!("dunes"));
        assert_eq!(file, json!({ "namios": { "sound": { "effects": true }, "appearance": { "wallpaper": "dunes" } }, "packages": ["git"] }));
        let mut empty = Value::Null;
        put(&mut empty, &[json!("namios"), json!("dock"), json!("size")], json!(48));
        assert_eq!(empty, json!({ "namios": { "dock": { "size": 48 } } }));
        put(&mut empty, &[json!("packages"), json!(0)], json!("vim"));
        assert_eq!(empty, json!({ "namios": { "dock": { "size": 48 } } }));
    }

    #[test]
    fn a_without_that_is_the_default_is_taken_out_not_written() {
        let lens = json!(["namios", "appearance", "lens"]);
        assert_eq!(edit_of(&lens, &json!("off")), json!({ "unset": { "path": lens } }));
        assert_eq!(edit_of(&lens, &json!("strong")), json!({ "set": { "path": lens, "value": "strong" } }));
        let in_apps = json!(["namios", "appearance", "glass-in-apps"]);
        assert_eq!(edit_of(&in_apps, &json!(false)), json!({ "unset": { "path": in_apps } }));
        assert_eq!(edit_of(&in_apps, &json!(true)), json!({ "set": { "path": in_apps, "value": true } }));
        // `glass: off` isn't the default, so it is written.
        let glass = json!(["namios", "appearance", "glass"]);
        assert_eq!(edit_of(&glass, &json!("off")), json!({ "set": { "path": glass, "value": "off" } }));
    }
}
