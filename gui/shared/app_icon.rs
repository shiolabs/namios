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
