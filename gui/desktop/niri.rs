//! niri IPC over `$NIRI_SOCKET`. "Blocking" functions must not run on the UI thread.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use futures::channel::mpsc;
use serde_json::{Value, json};

fn socket() -> Option<UnixStream> {
    UnixStream::connect(std::env::var_os("NIRI_SOCKET")?).ok()
}

const SOON: Duration = Duration::from_millis(300);

/// None on timeout; even connecting to the socket can block.
fn soon<T: Send + 'static>(what: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, answer) = channel();
    std::thread::spawn(move || {
        let _ = done.send(what());
    });
    answer.recv_timeout(SOON).ok()
}

/// On a background thread, preserving order.
/// In a command that ends right after: niri is told before `tell` returns.
pub static AT_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn tell(request: Value) {
    if AT_ONCE.load(std::sync::atomic::Ordering::Relaxed) {
        ask(&request);
        return;
    }
    static TOLD: OnceLock<Sender<Value>> = OnceLock::new();
    let told = TOLD.get_or_init(|| {
        let (send, asked) = channel::<Value>();
        std::thread::spawn(move || {
            for request in asked {
                ask(&request);
            }
        });
        send
    });
    let _ = told.send(request);
}

/// Reconnects if niri restarts; niri then resends the full state.
pub fn events() -> mpsc::UnboundedReceiver<Value> {
    let (send, receive) = mpsc::unbounded();
    std::thread::spawn(move || {
        loop {
            if let Some(mut stream) = socket() {
                if stream.write_all(b"\"EventStream\"\n").is_ok() {
                    for line in BufReader::new(stream).lines().map_while(Result::ok) {
                        if let Ok(event) = serde_json::from_str::<Value>(&line) {
                            if send.unbounded_send(event).is_err() {
                                return;
                            }
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    receive
}

/// Blocking (2 s timeouts).
pub fn ask(request: &Value) -> Option<Value> {
    let mut stream = socket()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.write_all(format!("{request}\n").as_bytes()).ok()?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

pub fn focus_workspace_along(up: bool) {
    let action = if up { "FocusWorkspaceUp" } else { "FocusWorkspaceDown" };
    tell(json!({"Action": {action: {}}}));
}

pub fn focus_workspace(id: u64) {
    tell(json!({"Action": {"FocusWorkspace": {"reference": {"Id": id}}}}));
}

/// None if niri doesn't answer within `SOON`.
pub fn focused_output() -> Option<String> {
    let answer = soon(|| ask(&json!("FocusedOutput")))??;
    answer["Ok"]["FocusedOutput"]["name"].as_str().map(str::to_string)
}

/// Blocking.
pub fn next_layout() {
    ask(&json!({"Action": {"SwitchLayout": {"layout": "Next"}}}));
}

pub fn focus_window(id: u64) {
    tell(json!({"Action": {"FocusWindow": {"id": id}}}));
}

pub fn close_window(id: u64) {
    tell(json!({"Action": {"CloseWindow": {"id": id}}}));
}

/// Blocking.
pub fn window_pids() -> Vec<(i32, String)> {
    pids_of(&windows())
}

/// Whether an app has a window, by its app id. (Its process isn't always known:
/// niri gives none for Files'.) True when niri doesn't say. Blocking.
pub fn has_window(app: &str) -> bool {
    has_one(&windows(), app)
}

fn has_one(windows: &Value, app: &str) -> bool {
    windows.as_array().is_none_or(|all| all.iter().any(|w| w["app_id"] == app))
}

/// Blocking.
pub fn windows() -> Value {
    ask(&json!("Windows")).map(|mut answer| answer["Ok"]["Windows"].take()).unwrap_or_default()
}

pub fn pids_of(windows: &Value) -> Vec<(i32, String)> {
    windows.as_array().into_iter().flatten().filter_map(|w| Some((w["pid"].as_i64()? as i32, w["app_id"].as_str()?.to_string()))).collect()
}

pub fn load_config() {
    tell(json!({"Action": {"LoadConfigFile": {}}}));
}

/// `page` "" is the first page.
pub fn open_settings(page: &str) {
    say_page(page);
    std::thread::spawn(show_settings);
}

pub fn open_settings_now(page: &str) {
    say_page(page);
    show_settings();
}

/// nami-gui reads this file on start and while open.
fn say_page(page: &str) {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let _ = std::fs::write(std::path::Path::new(&dir).join("nami-gui-settings"), page);
    }
}

fn show_settings() {
    let open = ask(&json!("Windows")).and_then(|a| {
        a["Ok"]["Windows"].as_array()?.iter().find(|w| w["app_id"] == "nami-gui" && (w["title"] == "Settings" || w["title"] == "Apps"))?["id"].as_u64()
    });
    match open {
        Some(id) => focus_window(id),
        None => tell(json!({"Action": {"Spawn": {"command": ["nami-gui", "--settings"]}}})),
    }
}

pub fn quit() {
    tell(json!({"Action": {"Quit": {"skip_confirmation": true}}}));
}

pub fn spawn(line: &str) {
    tell(json!({"Action": {"SpawnSh": {"command": line}}}));
}

pub fn spawn_program(run: &[String]) {
    tell(json!({"Action": {"Spawn": {"command": run}}}));
}

/// Empty if niri doesn't answer within `SOON`.
pub fn outputs() -> Vec<String> {
    let Some(Some(answer)) = soon(|| ask(&json!("Outputs"))) else { return Vec::new() };
    answer["Ok"]["Outputs"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

/// Blocking.
pub fn screens() -> Vec<crate::screen_light::Output> {
    let Some(answer) = ask(&json!("Outputs")) else { return Vec::new() };
    crate::screen_light::outputs_in(&answer["Ok"]["Outputs"])
}

/// Holds the current image for `delay_ms` while `then` runs on a thread, then fades.
pub fn cross_fade_then(delay_ms: u16, then: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        ask(&json!({"Action": {"DoScreenTransition": {"delay_ms": delay_ms}}}));
        then();
    });
}

/// A key pressed and let go, by its evdev code, with others held: nami's niri has it from a keyboard.
pub fn type_key(code: u32, with: &[u32]) {
    act(json!({"TypeKey": {"code": code, "with": with}}));
}

pub fn act(action: Value) {
    tell(json!({ "Action": action }));
}

/// Logical positions, as wf-recorder's areas use. Blocking.
pub fn output_places() -> Vec<(String, i32, i32)> {
    let Some(answer) = ask(&json!("Outputs")) else { return Vec::new() };
    answer["Ok"]["Outputs"].as_object().into_iter().flatten().filter_map(|(name, o)| Some((name.clone(), o["logical"]["x"].as_i64()? as i32, o["logical"]["y"].as_i64()? as i32))).collect()
}

/// Bar included. Blocking.
pub fn full_screen_now() -> bool {
    let size = |v: &Value| Some((v[0].as_f64()?, v[1].as_f64()?));
    let Some(window) = ask(&json!("FocusedWindow")).and_then(|a| size(&a["Ok"]["FocusedWindow"]["layout"]["window_size"])) else { return false };
    let Some(screen) = ask(&json!("FocusedOutput")).and_then(|a| {
        let l = &a["Ok"]["FocusedOutput"]["logical"];
        Some((l["width"].as_f64()?, l["height"].as_f64()?))
    }) else {
        return false;
    };
    window.0 >= screen.0 && window.1 >= screen.1
}

/// Blocking.
pub fn focused_output_now() -> Option<String> {
    ask(&json!("FocusedOutput"))?["Ok"]["FocusedOutput"]["name"].as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_without_a_process_is_one() {
        let windows = json!([{ "app_id": "org.gnome.Nautilus", "pid": null }, { "app_id": "firefox", "pid": 12 }]);
        assert!(has_one(&windows, "org.gnome.Nautilus"));
        assert!(!has_one(&windows, "org.gnome.Loupe"));
        // niri didn't answer: nobody's window is closed for that.
        assert!(has_one(&Value::Null, "org.gnome.Nautilus"));
    }
}
