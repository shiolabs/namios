//! All Apps folders, in the user's file under `namios: all-apps: folders:` as `name` + `apps`
//! (desktop entry ids). Uninstalled apps are hidden but kept; a folder left with one app dissolves.

use serde_yaml::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub apps: Vec<String>,
}

/// For a folder of two unrelated apps.
pub const UNTITLED: &str = "Untitled Folder";

/// A missing name becomes Untitled; an app listed twice stays in the first; empty folders drop.
pub fn read(nami: &Value) -> Vec<Folder> {
    let mut seen = std::collections::HashSet::new();
    let mut folders = Vec::new();
    for f in nami["all-apps"]["folders"].as_sequence().into_iter().flatten() {
        let name = f["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(UNTITLED).to_string();
        let apps: Vec<String> = f["apps"]
            .as_sequence()
            .into_iter()
            .flatten()
            .filter_map(|a| a.as_str().map(str::trim).filter(|a| !a.is_empty()).map(String::from))
            .filter(|a| seen.insert(a.to_lowercase()))
            .collect();
        if !apps.is_empty() {
            folders.push(Folder { name, apps });
        }
    }
    folders
}

pub fn to_json(folders: &[Folder]) -> serde_json::Value {
    serde_json::Value::Array(folders.iter().map(|f| serde_json::json!({"name": f.name, "apps": f.apps})).collect())
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

pub fn folder_of(folders: &[Folder], id: &str) -> Option<usize> {
    folders.iter().position(|f| f.apps.iter().any(|a| same(a, id)))
}

pub fn live<'a>(folder: &'a Folder, known: &'a impl Fn(&str) -> bool) -> impl Iterator<Item = &'a String> + 'a {
    folder.apps.iter().filter(move |a| known(a))
}

/// Returns whether a folder was removed.
fn take_out(folders: &mut Vec<Folder>, id: &str, known: &impl Fn(&str) -> bool) -> bool {
    let Some(f) = folder_of(folders, id) else { return false };
    folders[f].apps.retain(|a| !same(a, id));
    if live(&folders[f], known).count() < 2 {
        folders.remove(f);
        return true;
    }
    false
}

/// Returns whether the folder was dissolved.
pub fn remove(folders: &mut Vec<Folder>, id: &str, known: &impl Fn(&str) -> bool) -> bool {
    take_out(folders, id, known)
}

pub fn members(folder: &Folder, ids: &[String]) -> Vec<usize> {
    folder.apps.iter().filter_map(|a| ids.iter().position(|i| same(i, a))).collect()
}

/// Returns what was last written until the file reflects it; a hand edit meanwhile wins.
pub struct Kept {
    pub was: Vec<Folder>,
    pub wrote: Vec<Folder>,
}

impl Kept {
    pub fn now(kept: &mut Option<Kept>, file: &[Folder]) -> Vec<Folder> {
        match kept {
            Some(k) if k.wrote == file => {
                *kept = None;
                file.to_vec()
            }
            Some(k) if k.was == file => k.wrote.clone(),
            _ => {
                *kept = None;
                file.to_vec()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn folder(name: &str, apps: &[&str]) -> Folder {
        Folder { name: name.into(), apps: s(apps) }
    }

    fn all_known(_: &str) -> bool {
        true
    }

    #[test]
    fn read_and_written_as_they_were() {
        let folders = vec![folder("Games", &["org.gnome.Mines", "org.gnome.Chess"]), folder("Office", &["writer", "calc", "impress"])];
        let json = serde_json::json!({"namios": {"all-apps": {"folders": to_json(&folders)}}});
        let yaml: Value = serde_yaml::to_value(&json).unwrap();
        assert_eq!(read(&yaml["namios"]), folders);
        let text = "namios:\n  all-apps:\n    folders:\n      - apps: [a, b]\n      - name: Two\n        apps: [B, c]\n      - name: None\n";
        let yaml: Value = serde_yaml::from_str(text).unwrap();
        assert_eq!(read(&yaml["namios"]), vec![folder(UNTITLED, &["a", "b"]), folder("Two", &["c"])]);
        assert!(read(&Value::Null).is_empty());
    }

    #[test]
    fn a_folder_with_one_app_left_is_that_app() {
        let mut folders = vec![folder("Games", &["mines", "chess", "sudoku"])];
        assert!(!remove(&mut folders, "chess", &all_known));
        assert_eq!(folders[0].apps, s(&["mines", "sudoku"]));
        assert!(remove(&mut folders, "mines", &all_known));
        assert!(folders.is_empty());
        // Uninstalled apps don't count, so this folder dissolves.
        let known = |id: &str| id != "gone";
        let mut folders = vec![folder("Games", &["mines", "gone", "chess"])];
        assert!(remove(&mut folders, "chess", &known));
        assert!(folders.is_empty());
    }

    #[test]
    fn what_was_written_until_the_file_says_it() {
        let file = vec![folder("A", &["a", "b"])];
        let wrote = vec![folder("A", &["a", "b", "c"])];
        let mut kept = Some(Kept { was: file.clone(), wrote: wrote.clone() });
        assert_eq!(Kept::now(&mut kept, &file), wrote);
        assert!(kept.is_some());
        assert_eq!(Kept::now(&mut kept, &wrote), wrote);
        assert!(kept.is_none());
        let mut kept = Some(Kept { was: file.clone(), wrote });
        let by_hand = vec![folder("B", &["x", "y"])];
        assert_eq!(Kept::now(&mut kept, &by_hand), by_hand);
    }
}
