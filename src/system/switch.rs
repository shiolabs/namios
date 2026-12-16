//! What a switch to a new system restarts and reloads, including units renamed from `tray-*`.

use super::*;

/// The path is as the computer sees it (/etc/..., /run/...).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Watched {
    pub path: String,
    #[serde(flatten)]
    pub on: crate::etc::OnChange,
}

/// Their current contents under `root`, to tell after a switch which changed.
pub fn watch(root: &Path, systems: &[&Path]) -> Vec<(Watched, Option<Vec<u8>>)> {
    let mut all: Vec<Watched> = Vec::new();
    for s in systems {
        let list: Vec<Watched> = std::fs::read(s.join(ON_CHANGE)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        for w in list {
            all.retain(|o| o.path != w.path);
            all.push(w);
        }
    }
    all.into_iter().map(|w| {
        let now = std::fs::read(root.join(w.path.trim_start_matches('/'))).ok();
        (w, now)
    }).collect()
}

pub fn run_changed(root: &Path, watched: &[(Watched, Option<Vec<u8>>)]) -> Vec<String> {
    let mut said = Vec::new();
    for (w, before) in watched {
        if std::fs::read(root.join(w.path.trim_start_matches('/'))).ok() != *before {
            said.extend(crate::etc::run_on_change(&w.path, &w.on));
        }
    }
    said
}

/// `RESTART` units of `new` whose file or drop-ins differ from `old`'s. New ones are started instead.
pub fn changed_units(root: &Path, old: &Path, new: &Path) -> Vec<String> {
    let names = std::fs::read_to_string(new.join(RESTART)).unwrap_or_default();
    names.lines().filter(|n| !n.is_empty()).filter(|n| unit_of(root, old, n).is_some_and(|t| Some(t) != unit_of(root, new, n))).map(String::from).collect()
}

/// `tray-*` units of `old` that `new` has as `nami-*`, except tray-daemon.service.
pub fn renamed_units(old: &Path, new: &Path) -> Vec<String> {
    let names = |s: &Path| -> Vec<String> { ["units/system", "etc/systemd/system"].iter().flat_map(|d| std::fs::read_dir(s.join(d)).into_iter().flatten().flatten()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.ends_with(".d") && !n.ends_with(".wants")).collect() };
    let (before, after) = (names(old), names(new));
    before
        .into_iter()
        .filter(|u| u != "tray-daemon.service" && !after.contains(u))
        .filter(|u| u.strip_prefix("tray-").is_some_and(|rest| after.contains(&format!("nami-{rest}"))))
        .collect()
}

/// An instance's file is its template's; links followed (absolute ones within `root`).
fn unit_of(root: &Path, system: &Path, name: &str) -> Option<String> {
    let units = system.join("units/system");
    let read = |path: PathBuf| -> Option<String> {
        let mut path = path;
        for _ in 0..40 {
            match std::fs::read_link(&path) {
                Ok(t) if t.is_absolute() => path = root.join(t.strip_prefix("/").ok()?),
                Ok(t) => path = path.parent()?.join(t),
                Err(_) => return std::fs::read_to_string(&path).ok(),
            }
        }
        None
    };
    let template = match name.split_once('@') {
        Some((b, rest)) if !rest.starts_with('.') => Some(format!("{b}@.{}", rest.rsplit('.').next().unwrap_or("service"))),
        _ => None,
    };
    let mut text = read(units.join(name)).or_else(|| read(units.join(template.as_deref()?)))?;
    for d in [Some(name), template.as_deref()].into_iter().flatten() {
        let Ok(entries) = std::fs::read_dir(units.join(format!("{d}.d"))) else { continue };
        let mut drop_ins: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        drop_ins.sort();
        for f in drop_ins {
            text += &format!("\n# {}\n", f.file_name().unwrap_or_default().to_string_lossy());
            text += &read(f).unwrap_or_default();
        }
    }
    Some(text)
}
