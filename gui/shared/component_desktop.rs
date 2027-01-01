//! What components have from the desktop itself (`from desktop import keyboard`): its values, told to
//! the components that asked for them as they change, and its actions. Only names in the language's
//! `DESKTOP` go through here, so a component never has niri's socket, which starts any program.
// Settings and the tool run components too, and have no desktop to tell of.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Something that's told of a change by the name it has the function by.
pub trait Told: Send + Sync {
    /// Whether it's still there.
    fn told(&self, function: &str) -> bool;
    /// The panel of namiOS's it draws, by its word in `replaces`; "" for none. Nothing is read for it
    /// while that's closed.
    fn panel(&self) -> &str {
        ""
    }
}

struct Asked {
    /// As `DESKTOP` has it.
    name: String,
    /// As the component has it.
    here: String,
    by: Weak<dyn Told>,
}

static VALUES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());
/// The panels that are open.
static OPEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
type Acts = Box<dyn Fn(&str, &[String]) + Send + Sync>;
type Pictures = Box<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;
static SHOWN: Mutex<Vec<Weak<Vec<String>>>> = Mutex::new(Vec::new());
static WANTED: OnceLock<Box<dyn Fn(&str) + Send + Sync>> = OnceLock::new();
static ACTS: OnceLock<Acts> = OnceLock::new();
static PICTURES: OnceLock<Pictures> = OnceLock::new();

/// What does an action, from any thread.
pub fn acts(does: impl Fn(&str, &[String]) + Send + Sync + 'static) {
    let _ = ACTS.set(Box::new(does));
}

/// What finds the file of a picture that's in a value: `app:<id>`, `media:<n>`, `window:<id>:<n>`, `clip:<id>`.
pub fn pictures(finds: impl Fn(&str) -> Option<PathBuf> + Send + Sync + 'static) {
    let _ = PICTURES.set(Box::new(finds));
}

pub fn is_picture(name: &str) -> bool {
    ["app:", "clip:", "media:", "note:", "window:"].iter().any(|k| name.starts_with(k))
}

pub fn picture(name: &str) -> Option<PathBuf> {
    PICTURES.get()?(name)
}

/// Told the name of each value a component begins to ask for: what's read only while it is.
pub fn wanted(is: impl Fn(&str) + Send + Sync + 'static) {
    let _ = WANTED.set(Box::new(is));
}

/// Whether a component that's running asks for one of these.
pub fn is_wanted(names: &[&str]) -> bool {
    ASKED.lock().is_ok_and(|mut all| {
        all.retain(|a| a.by.strong_count() > 0);
        all.iter().any(|a| names.contains(&a.name.as_str()) && a.by.upgrade().is_some_and(|by| is_seen(&*by)))
    })
}

fn is_seen(by: &dyn Told) -> bool {
    by.panel().is_empty() || is_open(by.panel())
}

/// A panel has opened or closed: what the component that draws it asks for is read from then on, or no more.
pub fn panel(name: &str, is_open: bool) {
    {
        let Ok(mut open) = OPEN.lock() else { return };
        let had = open.iter().any(|p| p == name);
        open.retain(|p| p != name);
        if is_open {
            open.push(name.to_string());
        }
        if had || !is_open {
            return;
        }
    }
    let asks: Vec<String> = ASKED.lock().map(|all| all.iter().filter(|a| a.by.upgrade().is_some_and(|by| by.panel() == name)).map(|a| a.name.clone()).collect()).unwrap_or_default();
    if let Some(is) = WANTED.get() {
        asks.iter().for_each(|name| is(name));
    }
}

pub fn is_open(panel: &str) -> bool {
    OPEN.lock().is_ok_and(|open| open.iter().any(|p| p == panel))
}

/// The windows whose pictures a view shows, as long as it holds this.
pub struct Showing(#[allow(dead_code)] Arc<Vec<String>>);

/// `names` are pictures' names: `window:<id>:<n>`.
pub fn show_windows<'a>(names: impl Iterator<Item = &'a String>) -> Option<Showing> {
    let ids: Vec<String> = names.filter_map(|n| Some(n.strip_prefix("window:")?.split(':').next()?.to_string())).collect();
    if ids.is_empty() {
        return None;
    }
    let ids = Arc::new(ids);
    if let Ok(mut all) = SHOWN.lock() {
        all.retain(|a| a.strong_count() > 0);
        all.push(Arc::downgrade(&ids));
    }
    if let Some(is) = WANTED.get() {
        is("windows.previews");
    }
    Some(Showing(ids))
}

#[allow(dead_code)]
pub fn shown_windows() -> Vec<String> {
    let mut ids: Vec<String> = SHOWN.lock().map(|all| all.iter().filter_map(Weak::upgrade).flat_map(|a| a.as_ref().clone()).collect()).unwrap_or_default();
    ids.sort();
    ids.dedup();
    ids
}

/// The desktop's value now. Who asked for it is told if it's another.
pub fn set(name: &str, value: String) {
    {
        let Ok(mut values) = VALUES.lock() else { return };
        if values.get(name) == Some(&value) {
            return;
        }
        values.insert(name.to_string(), value);
    }
    if let Ok(mut asked) = ASKED.lock() {
        asked.retain(|a| match a.by.upgrade() {
            Some(by) => a.name != name || by.told(&a.here),
            None => false,
        });
    }
}

/// Its value for a component, which is told of each change from now on.
pub fn value(name: &str, here: &str, by: Weak<dyn Told>) -> Option<String> {
    // (Asked first: a change in between is then told, not lost.)
    let is_new = ASKED.lock().is_ok_and(|mut asked| {
        let is_new = !asked.iter().any(|a| a.name == name && a.here == here && Weak::ptr_eq(&a.by, &by));
        if is_new {
            asked.push(Asked { name: name.into(), here: here.into(), by });
        }
        is_new
    });
    // (Only then: it asks again on each change, and reading for that would make the next one.)
    if let Some(is) = WANTED.get().filter(|_| is_new) {
        is(name);
    }
    VALUES.lock().ok()?.get(name).cloned()
}

/// False where there's no desktop to do it.
pub fn act(name: &str, args: &[String]) -> bool {
    ACTS.get().map(|does| does(name, args)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct By(&'static str);
    impl Told for By {
        fn told(&self, _: &str) -> bool {
            true
        }
        fn panel(&self) -> &str {
            self.0
        }
    }

    #[test]
    fn nothing_is_read_for_a_panel_that_is_closed() {
        let ask = |by: &Arc<dyn Told>, name: &str| drop(value(name, "x", Arc::downgrade(by)));
        let (sound, widget): (Arc<dyn Told>, Arc<dyn Told>) = (Arc::new(By("test-sound")), Arc::new(By("")));
        ask(&sound, "test.outputs");
        assert!(!is_wanted(&["test.outputs"]));
        panel("test-sound", true);
        assert!(is_wanted(&["test.outputs"]));
        assert!(is_open("test-sound"));
        panel("test-sound", false);
        assert!(!is_wanted(&["test.outputs"]));
        // One that's always seen has it read in any case, until it's gone.
        ask(&widget, "test.outputs");
        assert!(is_wanted(&["test.outputs"]));
        drop(widget);
        assert!(!is_wanted(&["test.outputs"]));
    }
}
