//! namiOS's default apps: namios-apps' list is the one source.
//!
//! namios/system.nami (the fresh install's file) is generated from it (`fresh_file`;
//! `NAMI_UPDATE_GOLDEN=1` rewrites it). An app new to the list is offered, never installed,
//! to a computer whose file lists its apps itself; `- namios`/`- namios-apps` get it anyway.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_yaml::Value;

/// The list this computer last saw, a name per line.
pub const SEEN: &str = "var/lib/namios/default-apps";
/// Offered, not yet listed: `<app>\t<name>\t<version>` per line, world-readable.
pub const OFFER: &str = "var/lib/namios/new-default-apps";

/// namiOS's parts around the apps, with their line comments.
const BEFORE: &[(&str, &str)] = &[("namios-base", "the system: start, login, firewall, backups"), ("namios-desktop", "the desktop and its look")];
const AFTER: &[(&str, &str)] = &[("namios-dev", "developer tools")];

const HEADER: &str = "# This computer, written down. namiOS sets itself up from this file:\n# add a package below and it's installed; take one out and it goes. The\n# first start asks who you are, and the language, keyboard, time zone\n# and name.\nhostname: namios\npackages:\n";

/// `said`: the comment at the end of its line.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub said: Option<String>,
}

impl App {
    /// The comment's part before `:`, else the package name capitalised.
    pub fn shown(&self) -> String {
        match self.said.as_deref().map(|s| s.split(':').next().unwrap_or(s).trim()).filter(|s| !s.is_empty()) {
            Some(s) => s.to_string(),
            None => {
                let mut c = self.name.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }
        }
    }
}

/// Each name in a file's `packages`, with the comment at the end of its line; comments on their
/// own line are skipped.
pub fn of(text: &str) -> Vec<App> {
    let lines: Vec<&str> = text.lines().collect();
    crate::lang::places(text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(path, line, _)| match path.as_slice() {
            [list, item] if list == "packages" => {
                let name = item.strip_prefix("- ").filter(|n| !n.contains(':'))?.to_string();
                let said = lines[line - 1].split_once(" //").map(|(_, c)| c.trim().to_string()).filter(|c| !c.is_empty());
                Some(App { name, said })
            }
            _ => None,
        })
        .collect()
}

pub fn ours() -> Vec<App> {
    crate::new::package_text("namios-apps").map(of).unwrap_or_default()
}

/// The fresh install's file, as namios/system.nami has it: its parts and apps, a line each.
#[cfg(test)]
pub fn fresh_file(apps: &[App]) -> String {
    let yaml = format!("{HEADER}{}", fresh_lines(apps));
    crate::convert::convert_in(&yaml, "system", "namios", None).expect("the fresh file converts")
}

/// Its `packages:`, as YAML to convert.
pub fn fresh_lines(apps: &[App]) -> String {
    let lines = BEFORE.iter().map(|(n, s)| (*n, Some(*s))).chain(apps.iter().map(|a| (a.name.as_str(), a.said.as_deref()))).chain(AFTER.iter().map(|(n, s)| (*n, Some(*s))));
    let mut out = String::new();
    for (i, (name, said)) in lines.enumerate() {
        if i == BEFORE.len() {
            out.push_str("  # The apps, for everyone on this computer.\n");
        }
        match said {
            Some(s) => out.push_str(&format!("  - {name}  # {s}\n")),
            None => out.push_str(&format!("  - {name}\n")),
        }
    }
    out
}

/// Top-level names in `packages:` (`./packages/x` as `x`, versions stripped), and `without:`.
pub(crate) fn listed(system: &str) -> (Vec<String>, Vec<String>) {
    let v: Value = crate::lang::read(system).unwrap_or(Value::Null);
    fn names(list: Option<&Value>, out: &mut Vec<String>) {
        for item in list.and_then(Value::as_sequence).into_iter().flatten() {
            match item {
                Value::String(s) => {
                    let s = s.trim_end_matches('/');
                    let s = s.rsplit('/').next().unwrap_or(s);
                    let s = s.split('@').next().unwrap_or(s);
                    let s = s.strip_prefix("nixpkgs:").or(s.strip_prefix(crate::config::OWN_PREFIX)).unwrap_or(s);
                    out.push(crate::oldnames::package(s).unwrap_or(s).to_string());
                }
                Value::Mapping(m) => {
                    for (k, v) in m {
                        if v.is_sequence() {
                            names(Some(v), out);
                        } else {
                            names(Some(&Value::Sequence(vec![k.clone()])), out);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let (mut packages, mut without) = (Vec::new(), Vec::new());
    names(v.get("packages"), &mut packages);
    names(v.get("without"), &mut without);
    (packages, without)
}

/// False when a part brings the apps (`- namios`, `- namios-apps`) or namios-bare leaves them out.
pub fn lists_them_itself(system: &str) -> bool {
    let (packages, _) = listed(system);
    !packages.iter().any(|p| matches!(p.as_str(), "namios" | "namios-apps" | "namios-bare"))
}

/// New in the list since `seen`, and not in the file or its `without:`.
/// `also`: what the computer has through its own packages (`./packages/mine` listing an app).
pub fn new_ones<'a>(seen: &[String], now: &'a [App], system: &str, also: &[String]) -> Vec<&'a App> {
    if !lists_them_itself(system) {
        return Vec::new();
    }
    let (packages, without) = listed(system);
    now.iter().filter(|a| !was_seen(seen, &a.name) && !has(&packages, also, &without, &a.name)).collect()
}

/// A name without its version (`gnome-maps@46`).
fn bare(name: &str) -> &str {
    name.split('@').next().unwrap_or(name)
}

/// Seen before, or under the name it had (a package nixpkgs renamed).
fn was_seen(seen: &[String], name: &str) -> bool {
    let name = bare(name);
    seen.iter().map(|s| bare(s)).any(|s| s == name || crate::oldnames::package(s) == Some(name))
}

/// Listed (by itself, at a version, through a package of the computer's own) or left out.
fn has(packages: &[String], also: &[String], without: &[String], name: &str) -> bool {
    let name = bare(name);
    packages.iter().chain(also).chain(without).any(|p| bare(p) == name)
}

pub fn offer_words(version: &str, shown: &str) -> String {
    format!("namiOS {version} adds {shown}.")
}

/// (app, name, version) per line.
pub fn read_offer(text: &str) -> Vec<(String, String, String)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (a, n, v) = (f.next()?.trim(), f.next()?.trim(), f.next()?.trim());
            (!a.is_empty()).then(|| (a.to_string(), if n.is_empty() { a.to_string() } else { n.to_string() }, v.to_string()))
        })
        .collect()
}

/// Earlier offers still valid, plus what's new now.
pub fn next_offer(before: &str, seen: &[String], now: &[App], system: &str, also: &[String], version: &str) -> String {
    let (packages, without) = listed(system);
    let still = |a: &str| lists_them_itself(system) && now.iter().any(|n| n.name == a) && !has(&packages, also, &without, a);
    // A driver's offer is drivers.rs's to keep or take back.
    let mut out: Vec<(String, String, String)> = read_offer(before).into_iter().filter(|(a, _, v)| v == super::drivers::OFFERED_AS || still(a)).collect();
    for a in new_ones(seen, now, system, also) {
        if !out.iter().any(|(o, _, _)| *o == a.name) {
            out.push((a.name.clone(), a.shown(), version.to_string()));
        }
    }
    out.iter().map(|(a, n, v)| format!("{a}\t{n}\t{v}\n")).collect()
}

fn at(root: &Path, rel: &str) -> PathBuf {
    root.join(rel)
}

/// Atomic, mode 0644.
fn write(path: &Path, text: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
    let new = path.with_extension("new");
    std::fs::write(&new, text)?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o644))?;
    std::fs::rename(&new, path).with_context(|| format!("writing {}", path.display()))
}

/// Written as the first person is made and after each update.
pub fn remember(root: &Path) -> Result<()> {
    let names: String = ours().iter().map(|a| format!("{}\n", a.name)).collect();
    write(&at(root, SEEN), &names)
}

/// After `nami os-update`: the newly offered names. A computer with no list yet is offered nothing.
pub fn after_update(root: &Path, system: &str, also: &[String], version: &str) -> Result<Vec<String>> {
    let now = ours();
    if now.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(seen) = std::fs::read_to_string(at(root, SEEN)) else {
        remember(root)?;
        return Ok(Vec::new());
    };
    let seen: Vec<String> = seen.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
    let before = std::fs::read_to_string(at(root, OFFER)).unwrap_or_default();
    let offer = next_offer(&before, &seen, &now, system, also, version);
    if offer.is_empty() {
        let _ = std::fs::remove_file(at(root, OFFER));
    } else if offer != before {
        write(&at(root, OFFER), &offer)?;
    }
    remember(root)?;
    let new: Vec<String> = read_offer(&offer).into_iter().filter(|(a, _, _)| !read_offer(&before).iter().any(|(b, _, _)| b == a)).map(|(_, n, _)| n).collect();
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, said: Option<&str>) -> App {
        App { name: name.into(), said: said.map(String::from) }
    }

    #[test]
    fn the_apps_and_their_names_from_the_package() {
        let text = "// The apps.\nfrom nixpkgs import {\n\tfirefox\n\tfolio\n\tloupe\n}\n\npackage namios-apps {\n\tpackages {\n\t\tfirefox\n\t\t// A note of the file's.\n\t\tfolio               // Folio: notes\n\t\tloupe  // Image Viewer\n\t}\n\tfiles {\n\t\t/etc/x \"not-an-app\"\n\t}\n}\n";
        let apps = of(text);
        assert_eq!(apps, [app("firefox", None), app("folio", Some("Folio: notes")), app("loupe", Some("Image Viewer"))]);
        assert_eq!(apps.iter().map(App::shown).collect::<Vec<_>>(), ["Firefox", "Folio", "Image Viewer"]);
        let ours = ours();
        if crate::new::is_package("namios-apps") {
            assert!(ours.iter().any(|a| a.name == "firefox") && ours.iter().any(|a| a.name == "gnome-text-editor"), "{ours:?}");
            for not in ["niri", "flatpak", "evolution-data-server", "namios-files", "namios-accounts"] {
                assert!(!ours.iter().any(|a| a.name == not), "{not} is namios-desktop's");
            }
        }
    }

    /// NAMI_UPDATE_GOLDEN=1 rewrites namios/system.nami.
    #[test]
    fn fresh_file_is_made_from_namios_apps() {
        let made = fresh_file(&[app("firefox", None), app("gnome-text-editor", Some("Text Editor"))]);
        assert!(made.starts_with("// This computer, written down."), "{made}");
        assert!(made.contains("system namios {\n\tpackages {\n\t\tnamios-base  // the system: start, login, firewall, backups\n\t\tnamios-desktop  // the desktop and its look\n\t\t// The apps, for everyone on this computer.\n\t\tfirefox\n\t\tgnome-text-editor  // Text Editor\n\t\tnamios-dev  // developer tools\n\t}\n}\n"), "{made}");
        let v: Value = crate::lang::read(&made).unwrap();
        assert_eq!(v["packages"].as_sequence().unwrap().len(), 5);
        if !crate::new::is_package("namios-apps") {
            return;
        }
        let file = crate::oldnames::find(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../namios/system.nami"));
        let made = fresh_file(&ours());
        if std::env::var_os("NAMI_UPDATE_GOLDEN").is_some() {
            std::fs::write(&file, &made).unwrap();
        }
        let kept = std::fs::read_to_string(&file).unwrap();
        assert_eq!(kept, made, "namios/system.nami isn't namios-apps' list: NAMI_UPDATE_GOLDEN=1 cargo test --bin nami fresh_file writes it again");
        // Nothing else may bring a listed app, or taking its line out wouldn't remove it.
        // Firefox is the exception: namios-desktop has it; `without:` removes it.
        let (listed, _) = listed(&kept);
        for a in ours() {
            assert!(listed.contains(&a.name), "{}", a.name);
        }
        let mut parts: Vec<String> = BEFORE.iter().chain(AFTER).map(|(n, _)| n.to_string()).collect();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(p) = parts.pop() {
            if !seen.insert(p.clone()) {
                continue;
            }
            let Some(text) = crate::new::package_text(&p) else { continue };
            let v: Value = crate::lang::read(text).unwrap();
            for item in v["packages"].as_sequence().into_iter().flatten().filter_map(Value::as_str) {
                assert!(item == "firefox" || !ours().iter().any(|a| a.name == item), "{p} brings {item} too: its line in the file wouldn't take it out");
                parts.push(item.trim_start_matches("../").trim_start_matches(crate::config::OWN_PREFIX).to_string());
            }
        }
        assert!(seen.contains("base") && seen.contains("namios-shell"), "each part's own parts are followed: {seen:?}");
        let d = std::env::temp_dir().join(format!("nami-new-namios-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        crate::new::new(&d.join("laptop"), "namios", false).unwrap();
        let written = std::fs::read_to_string(d.join("laptop/system.nami")).unwrap();
        // The public nami's `nami new --from namios` writes `- namios` (its parts listing is private).
        let parts = written.contains(kept.split_once("\tpackages {\n").unwrap().1.trim_end_matches("}\n"));
        assert!((parts || written.contains("\tpackages {\n\t\tnamios\n\t}\n")) && written.contains("\nsystem laptop {\n") && written.contains("\n\tusers {\n"), "{written}");
        assert!(crate::config::load(&d.join("laptop/system.nami")).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
        let namios: Value = crate::lang::read(crate::new::package_text("namios").unwrap()).unwrap();
        let namios: Vec<&str> = namios["packages"].as_sequence().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(namios, ["nami:namios-base", "nami:namios-desktop", "nami:namios-apps", "nami:namios-dev"]);
    }

    #[test]
    fn the_flat_file_says_which_part() {
        if !crate::config::tests::namios_examples() {
            return;
        }
        use crate::config::tests::ex;
        let text = format!("hostname: x\npackages:\n  - {}\n  - {}\n  - gnome-text-editor\n", ex("namios-base"), ex("namios-desktop"));
        let flat = crate::config::flat_text(&text, "system.nami", Path::new(".")).unwrap();
        let line = |pkg: &str| flat.lines().find(|l| l.trim_start().starts_with(&format!("- {pkg}  #"))).unwrap_or_else(|| panic!("no {pkg} in:\n{flat}")).to_string();
        assert!(line("restic").contains("namios-backups/package.nami, from namios-base"), "{}", line("restic"));
        assert!(line("evolution-data-server").contains("namios-desktop/package.nami") && !line("evolution-data-server").contains(", from"), "{}", line("evolution-data-server"));
        assert!(line("wlsunset").contains(", from namios-desktop"), "{}", line("wlsunset"));
        assert!(line("gnome-text-editor").ends_with("# system.nami"), "{}", line("gnome-text-editor"));
    }

    #[test]
    fn new_default_apps_are_offered_to_a_file_that_lists_its_apps() {
        let seen = vec!["firefox".to_string(), "loupe".to_string()];
        let now = [app("firefox", None), app("loupe", Some("Image Viewer")), app("gnome-maps", Some("Maps"))];
        let listed = "hostname: x\npackages:\n  - namios-base\n  - namios-desktop\n  - firefox\n  - namios-dev\n";
        // Loupe was taken out of this file: not offered again.
        assert_eq!(new_ones(&seen, &now, listed, &[]).iter().map(|a| a.shown()).collect::<Vec<_>>(), ["Maps"]);
        assert!(new_ones(&seen, &now[..2], listed, &[]).is_empty());
        // Removed from the list: nothing said.
        assert!(new_ones(&seen, &now[..1], listed, &[]).is_empty());
        assert!(new_ones(&seen, &now, &format!("{listed}  - gnome-maps@46\n"), &[]).is_empty());
        assert!(new_ones(&seen, &now, "packages: [namios-base, namios-desktop, {nixpkgs: [gnome-maps]}]\n", &[]).is_empty());
        assert!(new_ones(&seen, &now, "packages: [namios-base, namios-desktop]\nwithout: [gnome-maps]\n", &[]).is_empty());
        for part in ["namios", "namios-apps", "./packages/namios", "namios-bare", "trayos"] {
            let file = format!("packages:\n  - {part}\n");
            assert!(!lists_them_itself(&file) && new_ones(&seen, &now, &file, &[]).is_empty(), "{part}");
        }
        assert!(lists_them_itself(listed));
        // Already here at a version, through a package of the computer's own, or seen under
        // its old name: not new.
        let pinned = [app("gnome-maps@2", Some("Maps"))];
        assert!(new_ones(&seen, &pinned, &format!("{listed}  - gnome-maps\n"), &[]).is_empty());
        assert!(new_ones(&seen, &now, listed, &["gnome-maps".to_string()]).is_empty());
        if let Some((old, new)) = crate::oldnames::PACKAGES.first() {
            let renamed = [app(new, None)];
            assert!(new_ones(&[old.to_string()], &renamed, listed, &[]).is_empty(), "{old} -> {new}");
        }
    }

    #[test]
    fn the_offer_and_what_its_said_as() {
        assert_eq!(offer_words("0.27.0", "Maps"), "namiOS 0.27.0 adds Maps.");
        let seen = vec!["firefox".to_string()];
        let now = [app("firefox", None), app("gnome-maps", Some("Maps")), app("gnome-weather", Some("Weather"))];
        let file = "packages: [namios-base, namios-desktop, firefox]\n";
        let offer = next_offer("", &seen, &now, file, &[], "0.27.0");
        assert_eq!(offer, "gnome-maps\tMaps\t0.27.0\ngnome-weather\tWeather\t0.27.0\n");
        assert_eq!(read_offer(&offer)[0], ("gnome-maps".into(), "Maps".into(), "0.27.0".into()));
        // Still offered keeps its version; what was added goes.
        let seen: Vec<String> = now.iter().map(|a| a.name.clone()).collect();
        let file = "packages: [namios-base, namios-desktop, firefox, gnome-weather]\n";
        assert_eq!(next_offer(&offer, &seen, &now, file, &[], "0.28.0"), "gnome-maps\tMaps\t0.27.0\n");
        assert_eq!(next_offer(&offer, &seen, &now[..1], file, &[], "0.28.0"), "");
    }

    #[test]
    fn after_an_update_the_list_is_remembered() {
        if !crate::new::is_package("namios-apps") {
            return;
        }
        let root = std::env::temp_dir().join(format!("nami-default-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = "packages: [namios-base, namios-desktop, firefox]\n";
        // No list yet: nothing offered.
        assert!(after_update(&root, file, &[], "0.27.0").unwrap().is_empty());
        assert!(std::fs::read_to_string(root.join(SEEN)).unwrap().contains("firefox\n"));
        assert!(!root.join(OFFER).exists());
        std::fs::write(root.join(SEEN), "firefox\n").unwrap();
        let new = after_update(&root, file, &[], "0.27.0").unwrap();
        assert!(new.contains(&"Text Editor".to_string()), "{new:?}");
        assert!(std::fs::read_to_string(root.join(OFFER)).unwrap().contains("gnome-text-editor\tText Editor\t0.27.0\n"));
        std::fs::write(root.join(SEEN), "firefox\n").unwrap();
        assert!(after_update(&root, "packages: [namios]\n", &[], "0.27.0").unwrap().is_empty());
        assert!(!root.join(OFFER).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
