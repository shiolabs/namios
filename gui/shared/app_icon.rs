//! An app's icon by the name its .desktop file gives it: the theme's first, then the app's own.

use std::path::{Path, PathBuf};

/// `dirs`: XDG's data folders, the person's first. Skips .xpm, which can't be drawn.
pub fn named(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    const SIZES: [&str; 14] = ["scalable", "512x512", "256x256", "192x192", "128x128", "96x96", "72x72", "64x64", "48x48", "36x36", "32x32", "24x24", "22x22", "16x16"];
    for dir in dirs {
        for theme in ["nami", "hicolor", "Adwaita"] {
            for size in SIZES {
                for ext in ["svg", "png"] {
                    let file = dir.join("icons").join(theme).join(size).join("apps").join(format!("{name}.{ext}"));
                    if file.is_file() {
                        return Some(file);
                    }
                }
            }
        }
        for ext in ["svg", "png"] {
            let file = dir.join("pixmaps").join(format!("{name}.{ext}"));
            if file.is_file() {
                return Some(file);
            }
        }
    }
    None
}

/// `named`, or the file itself when that's what's given.
#[allow(dead_code)]
pub fn of(dirs: &[PathBuf], said: &str) -> Option<PathBuf> {
    match said.strip_prefix('/') {
        Some(_) if said.ends_with(".xpm") => named(dirs, &Path::new(said).file_stem()?.to_string_lossy()),
        Some(_) => Some(PathBuf::from(said)).filter(|p| p.is_file()),
        None => named(dirs, said),
    }
}

/// `namios { icons { theme "Papirus" / firefox "~/Pictures/fox.svg" } }`: an icon theme for all
/// apps, and a picture for one, by its desktop id or the last part of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    pub theme: Option<String>,
    pub apps: Vec<(String, PathBuf)>,
}

static OWN: std::sync::RwLock<Option<Own>> = std::sync::RwLock::new(None);

impl Own {
    /// Of the block's lines: each name, and the theme or file said.
    pub fn of<'a>(lines: impl Iterator<Item = (&'a str, &'a str)>, home: &Path) -> Own {
        let mut own = Own::default();
        for (name, said) in lines.filter(|(_, said)| !said.is_empty()) {
            if name == "theme" {
                // (A folder's name: nothing outside the icon folders.)
                own.theme = Some(said.to_string()).filter(|t| !t.contains('/') && !t.starts_with('.'));
            } else {
                let file = said.strip_prefix("~/").map_or_else(|| PathBuf::from(said), |rest| home.join(rest));
                own.apps.push((name.to_lowercase(), file));
            }
        }
        own
    }

    /// The picture for the app `id` (firefox, org.gimp.GIMP), when it's there and can be drawn.
    fn app(&self, id: &str) -> Option<PathBuf> {
        let id = id.trim_end_matches(".desktop").to_lowercase();
        let short = id.rsplit('.').next().unwrap_or(&id);
        let of = |n: &str| self.apps.iter().find(|(name, _)| name == n).map(|(_, f)| f);
        of(&id).or_else(|| of(short)).filter(|f| drawn(f) && f.is_file()).cloned()
    }
}

/// An SVG or a PNG.
pub fn drawn(file: &Path) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("png"))
}

/// Whether it changed.
pub fn set_own(own: Own) -> bool {
    let Ok(mut now) = OWN.write() else { return false };
    let changed = now.as_ref().unwrap_or(&Own::default()) != &own;
    *now = Some(own);
    changed
}

/// The icon of the app `id`, whose .desktop file says `said`: the person's own picture, their
/// theme's, else the app's.
#[allow(dead_code)]
pub fn of_app(dirs: &[PathBuf], id: &str, said: Option<&str>) -> Option<PathBuf> {
    own(dirs, id, said).or_else(|| of(dirs, said?))
}

/// The same, when it's the person's picture or their theme's.
pub fn own(dirs: &[PathBuf], id: &str, said: Option<&str>) -> Option<PathBuf> {
    let now = OWN.read().ok()?;
    let own = now.as_ref()?;
    own.app(id).or_else(|| in_theme(dirs, own.theme.as_deref()?, said.filter(|s| !s.starts_with('/'))?))
}

/// An app's icon in an installed theme, or in one it's built on. Themes have `64x64/apps` or
/// `apps/64`: the largest is taken, a drawing before a picture.
pub fn in_theme(dirs: &[PathBuf], theme: &str, name: &str) -> Option<PathBuf> {
    let (mut todo, mut seen) = (std::collections::VecDeque::from([theme.to_string()]), Vec::new());
    while let Some(theme) = todo.pop_front() {
        // (hicolor is every app's own: `named` has it.)
        if seen.contains(&theme) || theme == "hicolor" || theme.contains('/') || seen.len() > 8 {
            continue;
        }
        let roots: Vec<PathBuf> = dirs.iter().map(|d| d.join("icons").join(&theme)).filter(|d| d.is_dir()).collect();
        let index = roots.iter().find_map(|r| std::fs::read_to_string(r.join("index.theme")).ok()).unwrap_or_default();
        let value = |key: &str| index.lines().find_map(|l| l.trim().strip_prefix(key)?.trim_start().strip_prefix('=')).map(str::trim).unwrap_or_default();
        let mut folders: Vec<&str> = value("Directories").split(',').map(str::trim).filter(|d| d.split('/').any(|p| p == "apps") && !d.contains("..") && !d.contains("symbolic") && !d.contains('@')).collect();
        folders.sort_by_key(|d| std::cmp::Reverse(size_of(d)));
        for root in &roots {
            for folder in &folders {
                for ext in ["svg", "png"] {
                    let file = root.join(folder).join(format!("{name}.{ext}"));
                    if file.is_file() {
                        return Some(file);
                    }
                }
            }
        }
        todo.extend(value("Inherits").split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()));
        seen.push(theme);
    }
    None
}

/// 64 of `64x64/apps` and `apps/64`; one that scales is the largest.
fn size_of(folder: &str) -> u32 {
    folder.split('/').find_map(|p| if p == "scalable" { Some(u32::MAX) } else { p.split('x').next()?.parse().ok() }).unwrap_or(0)
}

/// The icon themes installed that have icons of apps: their folder's name, and the name to show.
#[allow(dead_code)]
pub fn themes(dirs: &[PathBuf]) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = Vec::new();
    for entry in dirs.iter().filter_map(|d| std::fs::read_dir(d.join("icons")).ok()).flatten().flatten() {
        let Ok(folder) = entry.file_name().into_string() else { continue };
        if ["hicolor", "nami", "default"].contains(&folder.as_str()) || all.iter().any(|(f, _)| *f == folder) {
            continue;
        }
        let Ok(index) = std::fs::read_to_string(entry.path().join("index.theme")) else { continue };
        let value = |key: &str| index.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('=')).map(str::trim);
        if value("Hidden") == Some("true") || !value("Directories").is_some_and(|d| d.split(',').any(|d| d.split('/').any(|p| p == "apps"))) {
            continue;
        }
        all.push((folder.clone(), value("Name").unwrap_or(&folder).to_string()));
    }
    all.sort_by_key(|(_, n)| n.to_lowercase());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there(files: &[(&str, &str)]) -> PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("nami-icons-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        for (f, text) in files {
            let at = d.join(f);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        d
    }

    #[test]
    fn a_theme_and_the_ones_it_is_built_on() {
        let d = there(&[
            ("icons/Sea/index.theme", "[Icon Theme]\nName=Sea Icons\nInherits=Base,hicolor\nDirectories=16x16/apps,64x64/apps,64x64/places\n"),
            ("icons/Sea/16x16/apps/gimp.svg", ""),
            ("icons/Sea/64x64/apps/gimp.svg", ""),
            ("icons/Sea/64x64/places/mail.svg", ""),
            ("icons/Base/index.theme", "[Icon Theme]\nName=Base\nInherits=Sea\nDirectories=apps/48,apps/scalable\n"),
            ("icons/Base/apps/48/mail.png", ""),
            ("icons/Base/apps/scalable/mail.svg", ""),
            ("icons/Pointer/index.theme", "[Icon Theme]\nName=Pointer\n"),
        ]);
        let dirs = [d.clone()];
        let got = |n: &str| in_theme(&dirs, "Sea", n).map(|f| f.strip_prefix(&d).unwrap().display().to_string());
        assert_eq!(got("gimp").as_deref(), Some("icons/Sea/64x64/apps/gimp.svg"));
        assert_eq!(got("mail").as_deref(), Some("icons/Base/apps/scalable/mail.svg"));
        assert_eq!(got("none"), None);
        assert_eq!(in_theme(&dirs, "../icons/Sea", "gimp"), None);
        assert_eq!(themes(&dirs), [("Base".to_string(), "Base".to_string()), ("Sea".to_string(), "Sea Icons".to_string())]);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_picture_for_one_app() {
        let d = there(&[("fox.svg", ""), ("gimp.PNG", ""), ("notes.txt", "")]);
        let own = Own::of([("theme", "Sea"), ("firefox", "~/fox.svg"), ("GIMP", "~/gimp.PNG"), ("text", "~/notes.txt"), ("gone", "~/gone.svg")].into_iter(), &d);
        assert_eq!(own.theme.as_deref(), Some("Sea"));
        assert_eq!(own.app("firefox.desktop"), Some(d.join("fox.svg")));
        assert_eq!(own.app("org.gimp.GIMP"), Some(d.join("gimp.PNG")));
        // Not a picture, or not there: the app keeps its own.
        assert!(own.app("text").is_none() && own.app("gone").is_none() && own.app("org.mozilla.thunderbird").is_none());
        assert!(Own::of([("theme", "../x")].into_iter(), &d).theme.is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
}
