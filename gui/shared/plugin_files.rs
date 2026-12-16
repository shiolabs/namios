//! Plugins: folders with a plugin.nami.yaml in /etc/namios/plugins or ~/.local/share/nami/plugins.
//! Each runs a command for a bar item and/or desktop widget every `every` seconds (default 60).

use std::path::PathBuf;

#[derive(Clone, PartialEq)]
pub struct Job {
    pub run: String,
    pub every: u64,
    pub icon: String,
    pub click: String,
}

#[derive(Clone, PartialEq)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub about: String,
    pub dir: PathBuf,
    pub bar: Option<Job>,
    pub widget: Option<Job>,
    pub own: bool,
}

pub fn own_folder() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/nami/plugins")
}

fn job(v: &serde_yaml::Value) -> Option<Job> {
    let word = |key: &str| v[key].as_str().unwrap_or("").to_string();
    Some(Job { run: v["run"].as_str()?.to_string(), every: v["every"].as_u64().unwrap_or(60).max(1), icon: word("icon"), click: word("click") })
}

/// `None` if it has no valid `bar` or `widget`.
pub fn read(dir: PathBuf, own: bool) -> Option<Plugin> {
    let top: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(crate::nami::existing(dir.join("plugin.nami.yaml"))).ok()?).ok()?;
    let id = dir.file_name()?.to_str()?.to_string();
    let (bar, widget) = (job(&top["bar"]), job(&top["widget"]));
    if bar.is_none() && widget.is_none() {
        return None;
    }
    Some(Plugin { name: top["name"].as_str().unwrap_or(&id).to_string(), about: top["about"].as_str().unwrap_or("").to_string(), id, dir, bar, widget, own })
}

/// A user plugin hides a system one with the same folder name.
pub fn all() -> Vec<Plugin> {
    let mut found: Vec<Plugin> = Vec::new();
    for (folder, own) in [(own_folder(), true), (PathBuf::from("/etc/namios/plugins"), false)] {
        for dir in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if let Some(plugin) = read(dir.path(), own) {
                if !found.iter().any(|p| p.id == plugin.id) {
                    found.push(plugin);
                }
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}
