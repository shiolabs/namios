//! Pictures of the open windows (`windows.previews`): taken by niri into a folder in
//! `$XDG_RUNTIME_DIR` while a component shows them, and deleted when none does.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};

use crate::component_desktop::{set, shown_windows};
use crate::niri;

pub const NAME: &str = "windows.previews";

/// The longest side of one, in pixels.
const SIDE: u16 = 800;
const EVERY: Duration = Duration::from_secs(1);
/// Another window than the one in use is taken again this seldom, in `EVERY`s.
const SELDOM: u64 = 5;
/// How long niri has to write them.
const WRITTEN: Duration = Duration::from_millis(150);

#[derive(Default)]
struct Previews {
    running: bool,
    /// As in `windows.all`, last used first.
    windows: Vec<Value>,
    /// What each one's file last was, how many it has been, and its width by its height.
    taken: HashMap<String, (u64, u32, f64)>,
}

static NOW: Mutex<Option<Previews>> = Mutex::new(None);

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("nami-desktop-windows"))
}

/// The file of `window:<id>:<how many>`.
pub fn file(name: &str) -> Option<PathBuf> {
    let id: u64 = name.split(':').next()?.parse().ok()?;
    Some(folder()?.join(format!("{id}.png")))
}

/// Another picture is another name, as a view keeps what it has read.
fn told(p: &Previews) -> Value {
    p.windows.iter().map(|w| {
        let mut w = w.clone();
        let id = w["id"].as_str().unwrap_or_default().to_string();
        let (_, n, ratio) = p.taken.get(&id).copied().unwrap_or((0, 0, 1.6));
        w["picture"] = json!(format!("window:{id}:{n}"));
        w["ratio"] = json!(ratio);
        w
    }).collect()
}

/// The windows there are now.
pub fn follow(all: &Value) {
    let Ok(mut now) = NOW.lock() else { return };
    let p = now.get_or_insert_default();
    p.windows = all.as_array().cloned().unwrap_or_default();
    set(NAME, told(p).to_string());
}

/// A component shows some.
pub fn begin() {
    let Ok(mut now) = NOW.lock() else { return };
    let p = now.get_or_insert_default();
    if std::mem::replace(&mut p.running, true) {
        return;
    }
    std::thread::spawn(|| {
        let mut round = 0;
        while take(round) {
            round += 1;
            std::thread::sleep(EVERY.saturating_sub(WRITTEN));
        }
    });
}

/// False when none shows any longer.
fn take(round: u64) -> bool {
    let Some(dir) = folder() else { return false };
    let wanted: Vec<String> = {
        let Ok(mut now) = NOW.lock() else { return false };
        let p = now.get_or_insert_default();
        let shown = shown_windows();
        if shown.is_empty() {
            p.running = false;
            // (Another number the next time, whatever the picture is.)
            p.taken.values_mut().for_each(|t| t.0 = 0);
            let _ = std::fs::remove_dir_all(&dir);
            return false;
        }
        due(&p.windows, &shown, &p.taken, round)
    };
    use std::os::unix::fs::DirBuilderExt;
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    for id in &wanted {
        let Ok(id) = id.parse::<u64>() else { continue };
        niri::act(json!({ "PictureWindow": { "id": id, "size": SIDE, "path": dir.join(format!("{id}.png")) } }));
    }
    std::thread::sleep(WRITTEN);
    let read: Vec<(String, u64, f64)> = wanted.into_iter().filter_map(|id| {
        let png = std::fs::read(dir.join(format!("{id}.png"))).ok()?;
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        png.hash(&mut hash);
        Some((id, hash.finish(), ratio(&png)?))
    }).collect();
    let Ok(mut now) = NOW.lock() else { return false };
    let p = now.get_or_insert_default();
    p.taken.retain(|id, _| p.windows.iter().any(|w| w["id"] == *id));
    for (id, hash, ratio) in read {
        let one = p.taken.entry(id).or_insert((0, 0, ratio));
        if one.0 != hash {
            *one = (hash, one.1 + 1, ratio);
        }
    }
    set(NAME, told(p).to_string());
    true
}

/// The one in use each time, one without a picture at once, the others now and then.
fn due(windows: &[Value], shown: &[String], taken: &HashMap<String, (u64, u32, f64)>, round: u64) -> Vec<String> {
    let id = |w: &Value| w["id"].as_str().unwrap_or_default().to_string();
    windows.iter().filter(|w| shown.contains(&id(w))).filter(|w| round.is_multiple_of(SELDOM) || w["focused"] == true || taken.get(&id(w)).is_none_or(|t| t.0 == 0)).map(id).collect()
}

/// From a PNG's header.
fn ratio(png: &[u8]) -> Option<f64> {
    let side = |at: usize| Some(f64::from(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?)));
    let (w, h) = (side(16)?, side(20)?);
    (png.starts_with(b"\x89PNG") && w > 0. && h > 0.).then(|| (w / h * 1000.).round() / 1000.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_in_use_is_taken_each_time() {
        let windows = [json!({ "id": "1", "focused": true }), json!({ "id": "2", "focused": false }), json!({ "id": "3", "focused": false }), json!({ "id": "4", "focused": true })];
        let shown = ["1", "2", "3"].map(String::from);
        let taken = HashMap::from([("1".to_string(), (7, 1, 1.5)), ("2".to_string(), (8, 4, 2.))]);
        assert_eq!(due(&windows, &shown, &taken, 0), ["1", "2", "3"]);
        assert_eq!(due(&windows, &shown, &taken, 1), ["1", "3"]);
        let p = Previews { running: true, windows: windows.to_vec(), taken };
        let said = told(&p);
        assert_eq!((said[1]["picture"].clone(), said[1]["ratio"].clone()), (json!("window:2:4"), json!(2.)));
        assert_eq!(said[2]["picture"], "window:3:0");
    }

    #[test]
    fn a_name_is_a_file_in_its_folder_and_nothing_else() {
        assert!(file("12:3").is_some_and(|f| f.ends_with("nami-desktop-windows/12.png")));
        assert_eq!(file("../secret:1"), None);
        assert_eq!(ratio(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x03\x20\0\0\x01\x90"), Some(2.));
        assert_eq!(ratio(b"no picture"), None);
    }
}
