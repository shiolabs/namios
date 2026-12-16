//! The computer's history: its systems (`/nami/os/system-N`, one per `nami apply`), read by
//! `nami history`, `diff` and `undo`.

use std::path::Path;

use anyhow::{Context, Result};

use crate::cmd::apply::edit_and_apply;
use crate::cmd::files::system_config;
use crate::profile::Profiles;
use crate::query::{self, Step};
use crate::store::Store;
use crate::{config, file_diff, oldnames, profile, style};

use super::system;

/// Newest first, each with apps added and removed (from its flat file) and version changes.
pub fn history(root: &Path) -> Result<Vec<Step>> {
    let os_dir = system::os_dir(root);
    let running = std::fs::read_link(root.join("run/current-system")).ok().and_then(|p| p.to_string_lossy().rsplit_once("system-").and_then(|(_, n)| n.parse::<u64>().ok()));
    let entry = |attr: &str| crate::profile::Entry { attr: attr.to_string(), name: attr.to_string(), paths: Vec::new() };
    let mut out = Vec::new();
    let mut before: Option<(Vec<String>, std::collections::BTreeMap<String, String>)> = None;
    for g in system::generations(root) {
        let dir = os_dir.join(format!("system-{g}"));
        let flat = system::read_flat(&dir).unwrap_or_default();
        let packages: Vec<String> = query::flat_packages(&flat).into_iter().map(|(p, _)| p).collect();
        // Store path name (`util-linux`, `util-linux-bin`) -> version.
        let versions: std::collections::BTreeMap<String, String> = system::roots_of(&dir)
            .iter()
            .filter_map(|p| {
                let name = crate::store::base_name(p).get(33..)?;
                let version = query::version_of(name);
                let pname = name.strip_suffix(&format!("-{version}")).unwrap_or(name);
                let (version, part) = version.split_once('-').unwrap_or((&version, ""));
                let what = if part.is_empty() { pname.to_string() } else { format!("{pname}-{part}") };
                (!version.is_empty()).then(|| (what, version.to_string()))
            })
            .collect();
        // Files made from an image are dated 1970: no date.
        let created = std::fs::metadata(&dir).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let created = if created < 86400 * 365 { 0 } else { created };
        let (added, removed, changed) = match &before {
            Some((was, was_versions)) => (
                packages.iter().filter(|p| !was.contains(p)).map(|p| entry(p)).collect(),
                was.iter().filter(|p| !packages.contains(p)).map(|p| entry(p)).collect(),
                versions
                    .iter()
                    .filter_map(|(pname, to)| {
                        let from = was_versions.get(pname).filter(|from| *from != to)?;
                        Some(crate::query::Change { attr: pname.clone(), name: format!("{pname}-{to}"), from: from.clone(), to: to.clone() })
                    })
                    .collect(),
            ),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        out.push(Step {
            generation: g,
            date: if created == 0 { String::new() } else { crate::profile::format_time(created) },
            created,
            current: Some(g) == running,
            packages: packages.len(),
            added,
            removed,
            changed,
            files: 0,
            by: None,
        });
        before = Some((packages, versions));
    }
    out.reverse();
    Ok(out)
}

/// Compares the systems' flat files (computer.flat.nami). `nami undo` edits system.nami.yaml
/// to bring back a step's own apps, makes a new system, and keeps the previous one; what
/// packages pulled in and version changes aren't restored.
pub(crate) fn diff(from: Option<u64>, to: Option<u64>, raw: bool, json: bool) -> Result<()> {
    let root = std::path::Path::new("/");
    let steps = history(root)?;
    let current = steps.iter().find(|s| s.current).map(|s| s.generation);
    let to = to.or(current).or(steps.last().map(|s| s.generation)).context("no changes yet")?;
    let from = match from {
        Some(g) => g,
        None => steps.iter().map(|s| s.generation).filter(|g| *g < to).max().context("no earlier change to compare with")?,
    };
    let os_dir = system::os_dir(root);
    let flat = |g: u64| -> Result<String> {
        let dir = os_dir.join(format!("system-{g}"));
        if !dir.exists() {
            return Err(profile::missing_change(g, steps.last().map(|s| s.generation)));
        }
        // Systems from before the flat file was kept.
        Ok(system::read_flat(&dir).unwrap_or_default())
    };
    let label = |g: u64| if Some(g) == current { "now".to_string() } else { format!("change {g}") };
    let (a, b) = (flat(from)?, flat(to)?);
    let mut d = file_diff::file("system.nami.yaml", &a, &b, &label(from), &label(to));
    // Undo restores only apps system.nami.yaml lists itself; ones its packages bring are shown apart.
    if Some(from) == current {
        d.restores = vec!["packages".into()];
        let own = |text: &str, name: &str| query::flat_packages(text).iter().any(|(p, src)| p.split(':').next().unwrap_or(p).trim() == name && std::path::Path::new(src).file_name().is_some_and(|f| oldnames::is_named(f, config::SYSTEM_FILE)));
        if let Some(i) = d.sections.iter().position(|s| s.key == ["packages"]) {
            let (mine, brought): (Vec<file_diff::Row>, Vec<file_diff::Row>) = d.sections[i].rows.drain(..).partition(|r| r.path.len() != 2 || own(&a, &r.path[1]) || own(&b, &r.path[1]));
            d.sections[i].rows = mine;
            if !brought.is_empty() {
                d.sections.insert(i + 1, file_diff::Section { key: vec!["packages".into(), "brought".into()], title: "Apps its packages bring".into(), rows: brought });
            }
            d.sections.retain(|s| !s.rows.is_empty());
        }
    }
    if json {
        println!("{}", serde_json::json!({ "from": from, "to": to, "files": [d] }));
    } else if raw {
        print!("{}", d.raw);
    } else {
        let paint = style::out();
        println!("{}", paint.line(&format!("change {from} → {}", label(to))));
        if d.sections.is_empty() && d.unreadable.is_none() {
            println!("  no changes");
        } else {
            let mut out = String::new();
            file_diff::print(&d, &mut out);
            print!("{}", paint.lines(&out, style::Paint::diff_line));
        }
    }
    Ok(())
}

pub(crate) fn undo(store: &Store, profiles: &Profiles, generation: Option<u64>) -> Result<()> {
    let root = std::path::Path::new("/");
    let steps = history(root)?;
    let current = steps.iter().find(|s| s.current).map(|s| s.generation).context("this computer's system isn't one of its changes")?;
    let target = match generation {
        Some(g) => g,
        None => match steps.iter().map(|s| s.generation).filter(|g| *g < current).max() {
            Some(g) => g,
            None if current > 1 => anyhow::bail!("nothing to undo: the changes before {current} were cleaned up (`cleanup:` in system.nami.yaml says when old changes go)"),
            None => anyhow::bail!("nothing to undo: this is the first change"),
        },
    };
    let os_dir = system::os_dir(root);
    let newest = steps.first().map(|s| s.generation);
    // Booted into an earlier version: system.nami.yaml is still the newest's, so keeping means going back.
    let current = match newest {
        Some(n) if target == current && n > current => n,
        _ => current,
    };
    anyhow::ensure!(target != current, "change {target} is the one in use now");
    let flat = |g: u64| -> Result<Vec<(String, String)>> {
        let dir = os_dir.join(format!("system-{g}"));
        let text = system::read_flat(&dir).map_err(|_| profile::missing_change(g, newest))?;
        Ok(query::flat_packages(&text))
    };
    let (then, now) = (flat(target)?, flat(current)?);
    let file = system_config();
    let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let own = |from: &str| std::path::Path::new(from).file_name().is_some_and(|n| oldnames::is_named(n, config::SYSTEM_FILE));
    let mut edits = Vec::new();
    for (p, from) in &then {
        if own(from) && !now.iter().any(|(n, _)| n == p) {
            edits.extend(config::add_package(&text, p)?);
        }
    }
    for (p, from) in &now {
        if own(from) && !then.iter().any(|(t, _)| t == p) {
            edits.extend(config::remove_package(&text, p));
        }
    }
    anyhow::ensure!(!edits.is_empty(), "change {target} has the apps {} lists now: what's different since is new versions or what its sets bring, which go back with the system from then in the boot menu (hold Space as the computer starts)", file.display());
    println!("{}", style::out().dim(&format!("Going back to the apps of change {target}")));
    edit_and_apply(store, profiles, &file, &edits, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_nami_made_its_steps_are_its_systems() {
        let root = std::env::temp_dir().join(format!("nami-os-history-{}", std::process::id()));
        let os = system::os_dir(&root);
        let systems = [
            (1, "  - bash  # base\n", "/nix/store/00000000000000000000000000000000-bash-5.2\n"),
            (2, "  - bash  # base\n  - firefox  # system.nami.yaml\n", "/nix/store/00000000000000000000000000000000-bash-5.3\n"),
        ];
        for (g, packages, paths) in systems {
            let dir = os.join(format!("system-{g}"));
            std::fs::create_dir_all(dir.join("copy/nami")).unwrap();
            std::fs::write(dir.join(system::FLAT_FILE), format!("packages:\n{packages}")).unwrap();
            std::fs::write(dir.join("packages"), paths).unwrap();
        }
        std::fs::create_dir_all(root.join("run")).unwrap();
        std::os::unix::fs::symlink(os.join("system-2"), root.join("run/current-system")).unwrap();
        let steps = history(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(steps.iter().map(|s| (s.generation, s.current)).collect::<Vec<_>>(), vec![(2, true), (1, false)]);
        assert_eq!(steps[0].added.iter().map(|e| e.attr.as_str()).collect::<Vec<_>>(), vec!["firefox"]);
        assert_eq!(steps[0].changed.iter().map(|c| (c.attr.as_str(), c.from.as_str(), c.to.as_str())).collect::<Vec<_>>(), vec![("bash", "5.2", "5.3")]);
        assert!(steps[1].added.is_empty() && steps[1].removed.is_empty());
    }
}
