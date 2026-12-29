//! The apps in the Share sheet: those whose desktop entries take every picked file's type.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::apps::{self, Entry};

const LIMIT: Duration = Duration::from_secs(5);
/// Files is where the selection comes from.
const NOT_OFFERED: &[&str] = &["org.gnome.Nautilus"];

/// Apps that open all of `files`, the most used first. Asks `gio`, so not on the main thread.
pub fn for_files(files: &[PathBuf]) -> Vec<Entry> {
    let Some(types) = types_of(files) else { return Vec::new() };
    let openers: Vec<Vec<String>> = types.iter().map(|t| openers(&crate::bounded::text("gio", &["mime", t], LIMIT))).collect();
    fitting(&apps::known(), &openers, files.len() > 1, &apps::weights())
}

/// The distinct content types; `None` if any file's is unknown.
fn types_of(files: &[PathBuf]) -> Option<Vec<String>> {
    let paths: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    let mut args = vec!["info", "-a", "standard::content-type"];
    args.extend(paths.iter().map(String::as_str));
    read_types(&crate::bounded::text("gio", &args, LIMIT), files.len())
}

fn read_types(said: &str, files: usize) -> Option<Vec<String>> {
    let found: Vec<&str> = said.lines().filter_map(|l| l.trim().strip_prefix("standard::content-type:")).map(str::trim).collect();
    if found.is_empty() || found.len() != files {
        return None;
    }
    let mut types: Vec<String> = found.into_iter().map(String::from).collect();
    types.sort();
    types.dedup();
    Some(types)
}

/// Desktop entry ids in `gio mime <type>`'s answer.
pub fn openers(said: &str) -> Vec<String> {
    let mut ids: Vec<String> = said.split_whitespace().filter_map(|w| w.strip_suffix(".desktop")).map(String::from).collect();
    ids.sort();
    ids.dedup();
    ids
}

fn fitting(all: &[Entry], openers: &[Vec<String>], several: bool, used: &HashMap<String, f64>) -> Vec<Entry> {
    let mut fit: Vec<Entry> = all
        .iter()
        .filter(|e| !NOT_OFFERED.contains(&e.id.as_str()) && e.takes(several) && !openers.is_empty() && openers.iter().all(|ids| ids.contains(&e.id)))
        .cloned()
        .collect();
    let weight = |e: &Entry| used.get(&e.id).copied().unwrap_or(0.);
    fit.sort_by(|a, b| weight(b).total_cmp(&weight(a)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    fit
}

/// What an app gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gets {
    /// The files themselves.
    Them,
    /// A copy beside each: "<name> copy.png".
    CopyBeside,
    /// A copy in Downloads: what's shared is ours and goes with the sheet, or is on the shelf.
    CopyInDownloads,
}

impl Gets {
    pub fn files(self, files: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
        match self {
            Gets::Them => Ok(files.to_vec()),
            Gets::CopyBeside => files.iter().map(|f| copy_beside(f)).collect(),
            Gets::CopyInDownloads => {
                let to = crate::localsend::service::downloads();
                std::fs::create_dir_all(&to)?;
                // A folder on the shelf is a link to the person's own.
                files.iter().map(|f| if f.is_dir() { f.canonicalize() } else { copy_into(f, &to) }).collect()
            }
        }
    }
}

/// "<name>.txt", then "<name> 2.txt"; never overwrites.
fn copy_into(file: &Path, dir: &Path) -> io::Result<PathBuf> {
    let (stem, ending) = parts(file);
    copy_free(file, |n| dir.join(if n == 1 { format!("{stem}{ending}") } else { format!("{stem} {n}{ending}") }))
}

/// Copies `file` beside itself as "<name> copy.png", then "<name> copy 2.png"; never overwrites.
pub fn copy_beside(file: &Path) -> io::Result<PathBuf> {
    let (stem, ending) = parts(file);
    copy_free(file, |n| file.with_file_name(if n == 1 { format!("{stem} copy{ending}") } else { format!("{stem} copy {n}{ending}") }))
}

fn parts(file: &Path) -> (String, String) {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ending = file.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (stem, ending)
}

/// To the first of `names` that's free.
fn copy_free(file: &Path, names: impl Fn(usize) -> PathBuf) -> io::Result<PathBuf> {
    for n in 1..1000 {
        let to = names(n);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
            Ok(mut out) => {
                let copied = std::fs::File::open(file).and_then(|mut from| io::copy(&mut from, &mut out));
                if let Err(e) = copied {
                    let _ = std::fs::remove_file(&to);
                    return Err(e);
                }
                return Ok(to);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, exec: &str) -> Entry {
        let mut e = apps::test_entry(id, "");
        e.id = id.into();
        e.set_exec(exec);
        e
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn names(found: &[Entry]) -> Vec<&str> {
        found.iter().map(|e| e.id.as_str()).collect()
    }

    #[test]
    fn an_app_is_offered_when_it_takes_every_type() {
        let all = [app("arranger", "a %U"), app("photos", "p %F"), app("pdf", "v %F")];
        let openers = [ids(&["arranger", "pdf"]), ids(&["arranger", "photos"])];
        assert_eq!(names(&fitting(&all, &openers, true, &HashMap::new())), ["arranger"]);
        assert!(fitting(&all, &[], true, &HashMap::new()).is_empty());
    }

    #[test]
    fn one_file_at_a_time_isnt_offered_several() {
        let all = [app("one", "o %f"), app("many", "m %F"), app("none", "n"), app("org.gnome.Nautilus", "nautilus %U")];
        let openers = [ids(&["one", "many", "none", "org.gnome.Nautilus"])];
        assert_eq!(names(&fitting(&all, &openers, true, &HashMap::new())), ["many"]);
        assert_eq!(names(&fitting(&all, &openers, false, &HashMap::new())), ["many", "one"]);
    }

    #[test]
    fn the_most_used_is_first() {
        let all = [app("a", "a %F"), app("b", "b %F"), app("c", "c %F")];
        let used = HashMap::from([("c".to_string(), 3.), ("b".to_string(), 1.)]);
        assert_eq!(names(&fitting(&all, &[ids(&["a", "b", "c"])], false, &used)), ["c", "b", "a"]);
    }

    #[test]
    fn gios_answers() {
        let info = "uri: file:///a.pdf\nattributes:\n  standard::content-type: application/pdf\nuri: file:///b.png\nattributes:\n  standard::content-type: image/png\n";
        assert_eq!(read_types(info, 2), Some(ids(&["application/pdf", "image/png"])));
        assert_eq!(read_types(info, 3), None);
        assert_eq!(read_types("", 0), None);
        let mime = "Default application for \u{201c}application/pdf\u{201d}: org.gnome.Papers.desktop\nRegistered applications:\n\tgoogle-chrome.desktop\n\torg.gnome.Papers.desktop\n";
        assert_eq!(openers(mime), ids(&["google-chrome", "org.gnome.Papers"]));
    }

    #[test]
    fn a_copy_never_replaces_a_file() {
        let dir = std::env::temp_dir().join(format!("nami-share-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shot = dir.join("Screenshot 14.02.png");
        std::fs::write(&shot, "picture").unwrap();
        let (one, two) = (copy_beside(&shot).unwrap(), copy_beside(&shot).unwrap());
        assert_eq!(one, dir.join("Screenshot 14.02 copy.png"));
        assert_eq!(two, dir.join("Screenshot 14.02 copy 2.png"));
        assert_eq!(std::fs::read_to_string(&two).unwrap(), "picture");
        assert!(copy_beside(&dir.join("gone.png")).is_err());
        assert!(!dir.join("gone copy.png").exists());
        let there = dir.join("Downloads");
        std::fs::create_dir_all(&there).unwrap();
        assert_eq!(copy_into(&shot, &there).unwrap(), there.join("Screenshot 14.02.png"));
        assert_eq!(copy_into(&shot, &there).unwrap(), there.join("Screenshot 14.02 2.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
