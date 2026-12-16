//! The island's shelf: dropped files kept a day in ~/.cache/nami-shelf/<unix secs>-<n>.
//! Files are hard-linked (else copied); folders are symlinked.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const KEEPS: Duration = Duration::from_secs(24 * 3600);

pub fn dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".cache/nami-shelf")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn came(name: &str) -> Option<u64> {
    name.split_once('-').map_or(name, |(t, _)| t).parse().ok()
}

pub fn kept() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir()) else { return Vec::new() };
    let mut found: Vec<(u64, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(at) = came(&name) else { continue };
        if let Some(file) = std::fs::read_dir(entry.path()).ok().and_then(|mut d| d.next()).and_then(|f| f.ok()) {
            let n = name.split_once('-').and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
            found.push((at, n, file.path()));
        }
    }
    found.sort();
    found.into_iter().map(|(_, _, p)| p).collect()
}

pub fn keep(paths: &[PathBuf]) {
    let at = now();
    let mut n = 0;
    for path in paths {
        let Some(name) = path.file_name() else { continue };
        if path.starts_with(dir()) {
            continue;
        }
        while dir().join(format!("{at}-{n}")).exists() {
            n += 1;
        }
        let folder = dir().join(format!("{at}-{n}"));
        if std::fs::create_dir_all(&folder).is_err() {
            continue;
        }
        let there = folder.join(name);
        let kept = if path.is_dir() { std::os::unix::fs::symlink(path, &there).is_ok() } else { std::fs::hard_link(path, &there).is_ok() || std::fs::copy(path, &there).is_ok() };
        if !kept {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
}

/// Removes only the shelf's own folder, never the original file.
pub fn forget(path: &Path) {
    let Some(folder) = path.parent().filter(|f| f.parent() == Some(dir().as_path())) else { return };
    let _ = std::fs::remove_dir_all(folder);
}

pub fn sweep() {
    let Ok(entries) = std::fs::read_dir(dir()) else { return };
    let today = now();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if came(&name).is_some_and(|at| today.saturating_sub(at) > KEEPS.as_secs()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn when_each_came() {
        assert_eq!(super::came("1762790000-3"), Some(1762790000));
        assert_eq!(super::came("1762790000"), Some(1762790000));
        assert_eq!(super::came("notes"), None);
    }
}
