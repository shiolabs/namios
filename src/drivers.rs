//! Drivers Linux doesn't have, for this computer's hardware (`hardware::AUTOMATIC`: NVIDIA's
//! and Broadcom's Wi-Fi). install-to writes each into the new computer's system.nami.yaml
//! (`- nvidia`, so the file says it); its first start applies them, or, if it can't then
//! (offline), takes them out again and offers them. On a computer installed before, an update
//! offers one its file doesn't list, once (Settings › Updates and a notification, as namiOS's new
//! apps are: default_apps::OFFER, with `driver` for the version).

use std::path::Path;

use anyhow::Result;
use serde_yaml::Value;

use crate::hardware::Driver;

/// What install-to wrote into the new computer's file, a package a line: its first start
/// knows they may not be there yet.
pub const ADDED: &str = "var/lib/namios/drivers-added";
/// Each driver offered once (or written at install), a package a line: never offered again,
/// so one taken out of the file stays out.
pub const SEEN: &str = "var/lib/namios/drivers-seen";
/// In an offer's version field: a driver, not a new app.
pub const OFFERED_AS: &str = "driver";

/// The catalog has what each needs (its kernel modules, built for the system's kernel); one
/// it hasn't (an older catalog) is left for later.
pub fn available(found: Vec<Driver>, index: &crate::index::Index) -> Vec<Driver> {
    found
        .into_iter()
        .filter(|d| {
            let Some(text) = crate::new::package_text(&d.package) else { return false };
            let v: Value = serde_yaml::from_str(text).unwrap_or(Value::Null);
            v["drivers"]["kernel-modules"].as_sequence().into_iter().flatten().filter_map(Value::as_str).all(|m| index.get(m).is_ok())
        })
        .collect()
}

/// This computer's, that the catalog here can make.
fn here(root: &Path) -> Vec<Driver> {
    let found = crate::hardware::drivers(&crate::hardware::sys_root());
    if found.is_empty() {
        return found;
    }
    match crate::store::Store::open_direct_readonly(root).and_then(|s| crate::index::Index::load(&s)) {
        Ok(index) => available(found, &index),
        Err(e) => {
            eprintln!("drivers for this computer: no catalog to look in ({e:#})");
            Vec::new()
        }
    }
}

/// The comment on its line: what it is, for what.
pub fn said(d: &Driver) -> String {
    let what = if d.package.starts_with("nvidia") { "NVIDIA's graphics driver" } else { "Broadcom's Wi-Fi driver" };
    format!("{what}, for this computer's {}", d.device)
}

/// `text` with a line for each driver it doesn't list, after namiOS's parts (comments lined up
/// with theirs); at the end of `packages:` in a file without them.
pub fn written(text: &str, drivers: &[Driver]) -> String {
    let (listed, without) = crate::namios::default_apps::listed(text);
    let new: Vec<&Driver> = drivers.iter().filter(|d| !listed.contains(&d.package) && !without.contains(&d.package)).collect();
    if new.is_empty() {
        return text.to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let item = |l: &str| l.trim_start().strip_prefix("- ").map(|r| r.split(" #").next().unwrap_or(r).trim().to_string());
    let start = lines.iter().position(|l| l.trim_end() == "packages:");
    let end = start.map(|s| s + 1 + lines[s + 1..].iter().take_while(|l| l.starts_with([' ', '-', '#']) || l.trim().is_empty()).count());
    let anchor = start.zip(end).and_then(|(s, e)| (s + 1..e).filter(|&i| item(lines[i]).is_some_and(|n| ["namios", "namios-base", "namios-desktop", "namios-bare"].contains(&n.as_str()))).last().or_else(|| (s + 1..e).filter(|&i| item(lines[i]).is_some()).last()));
    let Some(at) = anchor else {
        let mut out = text.to_string();
        for d in new {
            out = crate::config_edit::apply(&out, &crate::config_edit::Op::Add { path: vec!["packages".into()], value: d.package.clone().into() }).unwrap_or(out);
        }
        return out;
    };
    let indent = &lines[at][..lines[at].len() - lines[at].trim_start().len()];
    let column = lines[at].find(" #").map(|c| c.saturating_sub(indent.len() + 3)).unwrap_or(0);
    let mut out: Vec<String> = lines[..=at].iter().map(|l| l.to_string()).collect();
    for d in new {
        let width = column.max(d.package.len());
        out.push(format!("{indent}- {:width$}  # {}", d.package, said(d)));
    }
    out.extend(lines[at + 1..].iter().map(|l| l.to_string()));
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn read_list(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

fn write_list(path: &Path, names: &[String]) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
    crate::store::write_atomic(path, names.iter().map(|n| format!("{n}\n")).collect::<String>().as_bytes())?;
    Ok(())
}

/// install-to, once the computer is copied to `target`: its drivers into its file.
pub fn at_install(target: &Path) -> Result<Vec<Driver>> {
    let found = here(Path::new("/"));
    if found.is_empty() {
        return Ok(found);
    }
    let file = crate::config::system_file_in(target);
    let text = std::fs::read_to_string(&file)?;
    let new = written(&text, &found);
    if new != text {
        crate::store::write_atomic(&file, new.as_bytes())?;
    }
    let names: Vec<String> = found.iter().map(|d| d.package.clone()).collect();
    write_list(&target.join(ADDED), &names)?;
    write_list(&target.join(SEEN), &names)?;
    Ok(found)
}

/// What install-to wrote that the first start hasn't applied yet.
pub fn pending(root: &Path) -> Vec<String> {
    read_list(&root.join(ADDED))
}

pub fn first_start_done(root: &Path) {
    let _ = std::fs::remove_file(root.join(ADDED));
}

/// Offers lines (`<package>\t<device>\tdriver`) for `drivers` not in the file, not offered
/// before (`seen`); and keeps earlier driver offers the file still doesn't list.
pub fn next_offer(before: &str, drivers: &[Driver], system: &str, also: &[String], seen: &[String]) -> String {
    let (listed, without) = crate::namios::default_apps::listed(system);
    let open = |p: &str| !listed.iter().chain(also).any(|l| l == p) && !without.iter().any(|w| w == p);
    let mut out: Vec<(String, String, String)> = Vec::new();
    for (a, n, v) in crate::namios::default_apps::read_offer(before) {
        if v != OFFERED_AS || open(&a) {
            out.push((a, n, v));
        }
    }
    for d in drivers {
        if open(&d.package) && !seen.contains(&d.package) && !out.iter().any(|(a, _, _)| *a == d.package) {
            out.push((d.package.clone(), d.device.clone(), OFFERED_AS.to_string()));
        }
    }
    out.iter().map(|(a, n, v)| format!("{a}\t{n}\t{v}\n")).collect()
}

/// After an update (default_apps::after_update has written its part of the offer): the
/// drivers this computer's file doesn't list, offered once. Their names, newly offered.
pub fn after_update(root: &Path, system: &str, also: &[String]) -> Result<Vec<String>> {
    let offer_file = root.join(crate::namios::default_apps::OFFER);
    let before = std::fs::read_to_string(&offer_file).unwrap_or_default();
    let seen_file = root.join(SEEN);
    let mut seen = read_list(&seen_file);
    let found = here(root);
    let offer = next_offer(&before, &found, system, also, &seen);
    if offer != before {
        if offer.is_empty() {
            let _ = std::fs::remove_file(&offer_file);
        } else {
            std::fs::create_dir_all(offer_file.parent().unwrap_or(Path::new("/")))?;
            let new = offer_file.with_extension("new");
            std::fs::write(&new, &offer)?;
            std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
            std::fs::rename(&new, &offer_file)?;
        }
    }
    let mut told = Vec::new();
    for d in &found {
        if !seen.contains(&d.package) && offer.lines().any(|l| l.starts_with(&format!("{}\t", d.package))) {
            seen.push(d.package.clone());
            told.push(d.device.clone());
        }
    }
    if !told.is_empty() {
        write_list(&seen_file, &seen)?;
    }
    Ok(told)
}

/// What's said of an offered driver: "A driver is available for the NVIDIA GeForce RTX 3060."
pub fn offer_words(device: &str) -> String {
    format!("A driver is available for the {device}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nvidia(hybrid: bool) -> Driver {
        Driver { package: "nvidia".into(), device: "NVIDIA GeForce RTX 3060".into(), hybrid }
    }

    #[test]
    fn written_under_namios_parts_with_what_its_for() {
        let fresh = crate::namios::default_apps::fresh_file(&[crate::namios::default_apps::App { name: "firefox".into(), said: None }]);
        let out = written(&fresh, &[nvidia(true)]);
        assert!(out.contains("  - namios-desktop  # the desktop and its look\n  - nvidia          # NVIDIA's graphics driver, for this computer's NVIDIA GeForce RTX 3060\n  # The apps"), "{out}");
        let v: Value = serde_yaml::from_str(&out).unwrap();
        assert!(v["packages"].as_sequence().unwrap().iter().any(|p| p.as_str() == Some("nvidia")));
        // Listed already, or left out on purpose: as it was.
        assert_eq!(written(&out, &[nvidia(true)]), out);
        let without = "packages:\n  - namios\nwithout:\n  - nvidia\n";
        assert_eq!(written(without, &[nvidia(false)]), without);
        // A file of someone's own, without namiOS's parts: at the end of its list.
        let own = "hostname: x\npackages:\n  - firefox\n  - git  # mine\nusers:\n  ada: {}\n";
        let out = written(own, &[nvidia(false)]);
        assert!(out.contains("  - git  # mine\n  - nvidia  # NVIDIA's graphics driver"), "{out}");
        assert!(out.ends_with("users:\n  ada: {}\n"), "{out}");
        let flow = "packages: [namios]\n";
        assert!(serde_yaml::from_str::<Value>(&written(flow, &[nvidia(false)])).unwrap()["packages"].as_sequence().unwrap().iter().any(|p| p.as_str() == Some("nvidia")));
    }

    #[test]
    fn offered_once_and_only_while_not_listed() {
        let file = "packages:\n  - namios-base\n  - namios-desktop\n  - firefox\n";
        let apps = "gnome-maps\tMaps\t0.31.0\n";
        let offer = next_offer(apps, &[nvidia(false)], file, &[], &[]);
        assert_eq!(offer, "gnome-maps\tMaps\t0.31.0\nnvidia\tNVIDIA GeForce RTX 3060\tdriver\n");
        // Seen once: not again, even when it's taken out of the file later.
        assert_eq!(next_offer(apps, &[nvidia(false)], file, &[], &["nvidia".into()]), apps);
        // Still offered at the next update; gone once added.
        assert_eq!(next_offer(&offer, &[nvidia(false)], file, &[], &["nvidia".into()]), offer);
        assert_eq!(next_offer(&offer, &[nvidia(false)], &format!("{file}  - nvidia\n"), &[], &["nvidia".into()]), apps);
        assert_eq!(offer_words("NVIDIA GeForce RTX 3060"), "A driver is available for the NVIDIA GeForce RTX 3060.");
        // namiOS's apps' offer keeps a driver's line.
        let seen = vec!["firefox".to_string()];
        assert!(crate::namios::default_apps::next_offer(&offer, &seen, &[], file, &[], "0.31.1").contains("nvidia\tNVIDIA GeForce RTX 3060\tdriver\n"));
    }
}
