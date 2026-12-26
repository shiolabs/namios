//! Boot menu titles ("namiOS 0.26.0 · 30 Nov 08:03 · added htop"), and `nami start-once`.

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};

use crate::query::Step;

/// Firmware text screens: 80 columns at least, title centred.
pub const MAX_TITLE: usize = 64;

/// `nami-4.conf` (older: `tray-4.conf`); boot counting adds `+left[-failed]`, e.g.
/// `nami-4+1.conf`, `nami-4+2-1.conf`; at `+0` systemd-boot starts the one before.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub generation: u64,
    pub path: PathBuf,
    /// `nami`, or `tray` for older entries.
    pub prefix: String,
    pub tries_left: Option<u32>,
}

impl Entry {
    /// No tries left: nami login-check never saw a login screen.
    pub fn failed(&self) -> bool {
        self.tries_left == Some(0)
    }
}

/// (prefix, generation, starts left).
pub fn parse_name(name: &str) -> Option<(String, u64, Option<u32>)> {
    let stem = name.strip_suffix(".conf")?;
    let (prefix, rest) = [super::super::image::BOOT_DIR, super::super::image::OLD_BOOT_DIR].iter().find_map(|d| Some((*d, stem.strip_prefix(&format!("{d}-"))?)))?;
    let (g, tries) = match rest.split_once('+') {
        Some((g, counter)) => (g, Some(counter.split('-').next()?.parse().ok()?)),
        None => (rest, None),
    };
    Some((prefix.to_string(), g.parse().ok()?, tries))
}

/// Newest first.
pub fn entries(esp: &Path) -> Vec<Entry> {
    let mut out: Vec<Entry> = std::fs::read_dir(esp.join("loader/entries"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let (prefix, generation, tries_left) = parse_name(e.file_name().to_str()?)?;
            Some(Entry { generation, path: e.path(), prefix, tries_left })
        })
        .collect();
    out.sort_by(|a, b| b.generation.cmp(&a.generation));
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    None,
    Newest,
    /// Out of tries; the `Instead` one starts.
    DidntStart,
    Instead,
}

/// "30 Nov 08:03" from `(day, month 0-11, hour, minute)` in local time.
pub fn when(day: u32, month: u32, hour: u32, minute: u32) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{day} {} {hour:02}:{minute:02}", MONTHS[month.min(11) as usize])
}

/// Change words are cut ("...") to fit `MAX_TITLE`.
pub fn title(name: &str, release: Option<&str>, when: Option<&str>, what: &str, mark: Mark) -> String {
    let tail = match mark {
        Mark::None => "",
        Mark::Newest => " · newest",
        Mark::DidntStart => " · didn't start",
        Mark::Instead => " · starts instead",
    };
    let name = match release {
        // (nami's own number is namiOS's; another's would be taken for theirs.)
        Some(r) if name == NAMIOS => format!("{name} {r}"),
        _ => name.to_string(),
    };
    let head = match when {
        Some(w) => format!("{name} · {w} · "),
        None => format!("{name} · "),
    };
    let room = MAX_TITLE.saturating_sub(head.chars().count() + tail.chars().count());
    let what = if what.chars().count() > room { what.chars().take(room.saturating_sub(3)).collect::<String>().trim_end_matches([' ', ',']).to_string() + "..." } else { what.to_string() };
    format!("{head}{what}{tail}")
}

/// Same words as nami-gui's history.rs `summary`.
pub fn what_changed(step: &Step, first: bool) -> String {
    let names = |e: &[crate::profile::Entry]| e.iter().map(|x| x.attr.as_str()).collect::<Vec<_>>().join(", ");
    let mut parts = Vec::new();
    if !step.added.is_empty() {
        parts.push(format!("added {}", names(&step.added)));
    }
    if !step.removed.is_empty() {
        parts.push(format!("uninstalled {}", names(&step.removed)));
    }
    match step.changed.len() {
        0 => {}
        1 => parts.push(format!("updated {}", step.changed[0].attr)),
        n => parts.push(format!("updated {n} apps")),
    }
    match (parts.is_empty(), first) {
        (false, _) => parts.join(" · "),
        (true, true) => "initial setup".into(),
        (true, false) => "settings changed".into(),
    }
}

pub const RELEASE_FILE: &str = "nami-version";
/// In each system: whose it is, for its title (none in ones from before, which are namiOS's).
pub const DISTRIBUTION_FILE: &str = "distribution";

/// The name of the system in `dir`, as its boot entry has it.
pub fn name_of(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(DISTRIBUTION_FILE)).ok().map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && !n.contains(char::is_control)).unwrap_or_else(|| NAMIOS.into())
}

const NAMIOS: &str = "namiOS";

/// None for older versions or non-release text (the firmware menu shows it).
pub fn release(text: &str) -> Option<String> {
    let r = text.trim();
    let ok = !r.is_empty() && r.len() <= 12 && r.starts_with(|c: char| c.is_ascii_digit()) && r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    ok.then(|| r.to_string())
}

fn local(secs: u64) -> Option<String> {
    let t = secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (!unsafe { libc::localtime_r(&t, &mut tm) }.is_null()).then(|| when(tm.tm_mday as u32, tm.tm_mon as u32, tm.tm_hour as u32, tm.tm_min as u32))
}

/// `entries` newest first.
pub fn marks(entries: &[Entry]) -> Vec<Mark> {
    let mut started = false;
    let mut failed_before = false;
    entries
        .iter()
        .map(|e| {
            if e.failed() {
                failed_before = true;
                Mark::DidntStart
            } else if !started {
                started = true;
                if failed_before { Mark::Instead } else { Mark::Newest }
            } else {
                Mark::None
            }
        })
        .collect()
}

/// Only the title line changes.
pub fn with_title(text: &str, title: &str) -> String {
    let mut done = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            if !done && l.starts_with("title ") {
                done = true;
                format!("title {title}")
            } else {
                l.to_string()
            }
        })
        .collect();
    if !done {
        out.insert(0, format!("title {title}"));
    }
    out.join("\n") + "\n"
}

/// Only title lines change, so boot counting stays. Failing entries are left (they still
/// boot) and reported at the end; vanished ones are skipped.
pub fn relabel(root: &Path, esp: &Path) -> Result<()> {
    let steps = super::super::history::history(root).context("reading the computer's history")?;
    let first = steps.iter().map(|s| s.generation).min();
    // Half-written entries from a write cut short (a power cut): not .conf files, but not kept.
    for e in std::fs::read_dir(esp.join("loader/entries")).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().contains(".conf.tmp.") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let list = entries(esp);
    let mut problems = Vec::new();
    for (e, mark) in list.iter().zip(marks(&list)) {
        let step = steps.iter().find(|s| s.generation == e.generation);
        let what = step.map_or_else(|| format!("version {}", e.generation), |s| what_changed(s, Some(s.generation) == first));
        let when = step.filter(|s| s.created > 0).and_then(|s| local(s.created));
        let system = super::os_dir(root).join(format!("system-{}", e.generation));
        let made_by = std::fs::read_to_string(system.join(RELEASE_FILE)).ok().and_then(|t| release(&t));
        let text = match std::fs::read(&e.path) {
            Ok(t) => t,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                problems.push(format!("reading {}: {err}", e.path.display()));
                continue;
            }
        };
        let Ok(text) = String::from_utf8(text) else {
            problems.push(format!("{} isn't text", e.path.display()));
            continue;
        };
        let new = with_title(&text, &title(&name_of(&system), made_by.as_deref(), when.as_deref(), &what, mark));
        if new != text {
            // (write_atomic takes its own <name>.tmp.<pid> away when it fails.)
            if let Err(err) = crate::store::write_atomic(&e.path, new.as_bytes()) {
                problems.push(format!("writing {}: {err:#}", e.path.display()));
            }
        }
    }
    ensure!(problems.is_empty(), "{}", problems.join("; "));
    Ok(())
}

/// nami-boot-menu.service. Never fails: no /boot menu or an unwritable one keeps old titles.
pub fn at_start(root: &Path) -> String {
    let esp = root.join("boot");
    if !esp.join("loader/entries").is_dir() {
        return format!("no boot menu at {}: nothing to title", esp.display());
    }
    if entries(&esp).is_empty() {
        return "no versions of nami's in the boot menu: nothing to title".into();
    }
    match relabel(root, &esp) {
        Ok(()) => "the boot menu's titles are up to date".into(),
        Err(e) => format!("the boot menu's titles weren't all changed (each starts its version still): {e:#}"),
    }
}

/// File name without the counter (`nami-4+3.conf` is `nami-4.conf`).
pub fn entry_id(e: &Entry) -> String {
    format!("{}-{}.conf", e.prefix, e.generation)
}

/// systemd-boot's one-shot entry (`bootctl set-oneshot`); the newest starts after.
pub fn start_once(root: &Path, generation: u64) -> Result<()> {
    ensure!(crate::profile::is_root(), "this runs as root");
    let esp = root.join("boot");
    let all = entries(&esp);
    let Some(e) = all.iter().find(|e| e.generation == generation) else {
        let have: Vec<String> = all.iter().map(|e| e.generation.to_string()).collect();
        bail!("version {generation} isn't in the boot menu (it has {})", if have.is_empty() { "none".into() } else { have.join(", ") });
    };
    let bootctl = ["run/current-system/sw/bin/bootctl", "run/booted-system/sw/bin/bootctl"].iter().map(|p| root.join(p)).find(|p| p.exists()).unwrap_or_else(|| PathBuf::from("bootctl"));
    let id = entry_id(e);
    // /efi when the kernels have their own boot partition (next to Windows), else /boot.
    let efi = if root.join("efi/loader").is_dir() { root.join("efi") } else { esp.clone() };
    let out = std::process::Command::new(&bootctl).arg(format!("--esp-path={}", efi.display())).args(["set-oneshot", &id]).output().with_context(|| format!("running {}", bootctl.display()))?;
    ensure!(out.status.success(), "bootctl set-oneshot {id}: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Entry as App;
    use crate::query::Change;

    fn step(g: u64, added: &[&str], removed: &[&str], changed: &[&str]) -> Step {
        let app = |a: &&str| App { attr: a.to_string(), name: a.to_string(), paths: Vec::new() };
        Step {
            generation: g,
            date: String::new(),
            created: 0,
            current: false,
            packages: 0,
            added: added.iter().map(app).collect(),
            removed: removed.iter().map(app).collect(),
            changed: changed.iter().map(|a| Change { attr: a.to_string(), name: a.to_string(), from: "1".into(), to: "2".into() }).collect(),
            files: 0,
            by: None,
        }
    }

    #[test]
    fn a_distribution_has_its_own_name_there() {
        let d = std::env::temp_dir().join(format!("nami-distribution-name-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(name_of(&d), "namiOS", "one from before");
        std::fs::write(d.join(DISTRIBUTION_FILE), "Acme OS\n").unwrap();
        assert_eq!(name_of(&d), "Acme OS");
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(title("Acme OS", Some("0.40.0"), None, "added htop", Mark::Newest), "Acme OS · added htop · newest");
        assert_eq!(title("namiOS", Some("0.40.0"), None, "added htop", Mark::Newest), "namiOS 0.40.0 · added htop · newest");
    }

    #[test]
    fn titles_say_when_and_what_changed() {
        assert_eq!(title("namiOS", None, Some(&when(30, 10, 8, 3)), "added htop", Mark::Newest), "namiOS · 30 Nov 08:03 · added htop · newest");
        assert_eq!(title("namiOS", None, Some(&when(2, 0, 17, 45)), "uninstalled vim", Mark::None), "namiOS · 2 Jan 17:45 · uninstalled vim");
        assert_eq!(title("namiOS", None, None, "initial setup", Mark::None), "namiOS · initial setup");
        assert_eq!(title("namiOS", None, Some(&when(12, 10, 9, 0)), "added htop", Mark::DidntStart), "namiOS · 12 Nov 09:00 · added htop · didn't start");
        assert_eq!(title("namiOS", None, Some(&when(11, 10, 9, 0)), "added vim", Mark::Instead), "namiOS · 11 Nov 09:00 · added vim · starts instead");
    }

    #[test]
    fn titles_say_the_release_that_made_it() {
        assert_eq!(title("namiOS", Some("0.26.0"), Some(&when(8, 11, 8, 3)), "added htop", Mark::Newest), "namiOS 0.26.0 · 8 Dec 08:03 · added htop · newest");
        assert_eq!(title("namiOS", Some("0.26.0"), None, "initial setup", Mark::None), "namiOS 0.26.0 · initial setup");
        assert_eq!(release("0.26.0\n").as_deref(), Some("0.26.0"));
        assert_eq!(release("0.27.0-dev").as_deref(), Some("0.27.0-dev"));
        assert_eq!(release(""), None);
        assert_eq!(release("nami 0.26.0"), None);
        assert_eq!(release("0.26.0.0.0.0.0.0"), None);
        assert_eq!(release("0.26\u{e9}"), None);
    }

    #[test]
    fn titles_fit_a_firmware_screen() {
        let many = "added gnome-chess, gnome-sudoku, libreoffice, inkscape, krita, blender, gimp";
        for mark in [Mark::None, Mark::Newest, Mark::DidntStart, Mark::Instead] {
            // Release is the longest it gets: only the change words are cut.
            for made_by in [None, Some("0.26.0"), Some("10.100.1-dev")] {
                let t = title("namiOS", made_by, Some(&when(30, 10, 23, 59)), many, mark);
                assert!(t.chars().count() <= MAX_TITLE, "{t}");
                assert!(t.contains("· added g") && t.contains("...") && !t.contains(",..."), "{t}");
                assert!(t.starts_with(&format!("namiOS{} · 30 Nov 23:59 · ", made_by.map(|r| format!(" {r}")).unwrap_or_default())), "{t}");
            }
        }
        // Firmware fonts: ASCII and Latin-1 only, so "..." not "…".
        assert!(title("namiOS", None, Some(&when(1, 0, 0, 0)), many, Mark::Newest).chars().all(|c| (c as u32) < 0x100));
    }

    #[test]
    fn what_changed_is_said_as_history_says_it() {
        assert_eq!(what_changed(&step(4, &["htop"], &[], &[]), false), "added htop");
        assert_eq!(what_changed(&step(4, &["htop", "btop"], &["vim"], &[]), false), "added htop, btop · uninstalled vim");
        assert_eq!(what_changed(&step(4, &[], &[], &["firefox"]), false), "updated firefox");
        assert_eq!(what_changed(&step(4, &[], &[], &["firefox", "gimp", "krita"]), false), "updated 3 apps");
        assert_eq!(what_changed(&step(1, &[], &[], &[]), true), "initial setup");
        assert_eq!(what_changed(&step(5, &[], &[], &[]), false), "settings changed");
    }

    #[test]
    fn entries_are_read_by_both_names_with_their_starts() {
        assert_eq!(parse_name("nami-4.conf"), Some(("nami".into(), 4, None)));
        assert_eq!(parse_name("nami-4+3.conf"), Some(("nami".into(), 4, Some(3))));
        assert_eq!(parse_name("nami-4+2-1.conf"), Some(("nami".into(), 4, Some(2))));
        assert_eq!(parse_name("nami-4+0-3.conf"), Some(("nami".into(), 4, Some(0))));
        assert_eq!(parse_name("tray-2.conf"), Some(("tray".into(), 2, None)));
        assert_eq!(parse_name("windows.conf"), None);
        assert_eq!(parse_name("nami-x.conf"), None);
    }

    #[test]
    fn the_newest_that_starts_is_marked() {
        let e = |g: u64, tries: Option<u32>| Entry { generation: g, path: PathBuf::new(), prefix: "nami".into(), tries_left: tries };
        assert_eq!(marks(&[e(5, Some(3)), e(4, None), e(3, None)]), [Mark::Newest, Mark::None, Mark::None]);
        assert_eq!(marks(&[e(5, Some(0)), e(4, None), e(3, None)]), [Mark::DidntStart, Mark::Instead, Mark::None]);
        assert_eq!(marks(&[e(5, Some(2)), e(4, None)]), [Mark::Newest, Mark::None]);
        assert_eq!(entry_id(&e(5, Some(2))), "nami-5.conf");
    }

    #[test]
    fn only_the_title_changes() {
        let text = "title namiOS (version 3)\nsort-key tray\nversion 3\nlinux /nami/3/kernel\ninitrd /nami/3/initrd\noptions tray.system=/nami/os/system-3 quiet\n";
        let new = with_title(text, "namiOS · 30 Nov 08:03 · added htop · newest");
        assert_eq!(new, text.replacen("title namiOS (version 3)", "title namiOS · 30 Nov 08:03 · added htop · newest", 1));
        assert_eq!(with_title(&new, "namiOS · 30 Nov 08:03 · added htop · newest"), new);
    }

    #[test]
    fn relabelling_keeps_old_entries_booting() {
        let root = std::env::temp_dir().join(format!("nami-boot-menu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let os = super::super::os_dir(&root);
        for (g, packages) in [(2u64, "  - bash  # system.nami\n"), (3, "  - bash  # system.nami\n  - htop  # system.nami\n")] {
            let dir = os.join(format!("system-{g}"));
            std::fs::create_dir_all(dir.join("copy/nami")).unwrap();
            std::fs::write(dir.join(super::super::FLAT_FILE), format!("packages:\n{packages}")).unwrap();
        }
        // Older versions don't record which nami made them.
        std::fs::write(os.join("system-3").join(RELEASE_FILE), "0.26.0\n").unwrap();
        let entries = root.join("boot/loader/entries");
        std::fs::create_dir_all(&entries).unwrap();
        let old = "title namiOS (version 2)\nsort-key tray\nversion 2\nlinux /tray/2/kernel\ninitrd /tray/2/initrd\noptions x\n";
        std::fs::write(entries.join("tray-2.conf"), old).unwrap();
        std::fs::write(entries.join("nami-3+3.conf"), old.replace('2', "3").replace("/tray/", "/nami/")).unwrap();
        std::fs::write(entries.join("windows.conf"), "title Windows\nefi /EFI/Microsoft/Boot/bootmgfw.efi\n").unwrap();
        // A half-written entry a power cut left: taken away.
        std::fs::write(entries.join("nami-3+3.conf.tmp.4242"), "title half").unwrap();
        relabel(&root, &root.join("boot")).unwrap();
        assert!(!entries.join("nami-3+3.conf.tmp.4242").exists());
        let read = |n: &str| std::fs::read_to_string(entries.join(n)).unwrap();
        let (two, three) = (read("tray-2.conf"), read("nami-3+3.conf"));
        std::fs::remove_dir_all(&root).unwrap();
        let first = |t: &str| t.lines().next().unwrap_or_default().to_string();
        assert!(first(&three).starts_with("title namiOS 0.26.0 · ") && first(&three).ends_with(" · added htop · newest"), "{three}");
        assert!(first(&two).starts_with("title namiOS · ") && first(&two).ends_with(" · initial setup"), "{two}");
        assert_eq!(two.lines().skip(1).collect::<Vec<_>>(), old.lines().skip(1).collect::<Vec<_>>(), "an older nami's entry boots as it did");
    }

    fn computer(name: &str, versions: &[(u64, &str)], boot: Option<&[(&str, &str)]>) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nami-boot-menu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (g, packages) in versions {
            let dir = super::super::os_dir(&root).join(format!("system-{g}"));
            std::fs::create_dir_all(dir.join("copy/nami")).unwrap();
            std::fs::write(dir.join(super::super::FLAT_FILE), format!("packages:\n{packages}")).unwrap();
        }
        std::fs::create_dir_all(root.join("boot")).unwrap();
        if let Some(files) = boot {
            std::fs::create_dir_all(root.join("boot/loader/entries")).unwrap();
            for (n, text) in files {
                std::fs::write(root.join("boot/loader/entries").join(n), text).unwrap();
            }
        }
        root
    }

    fn entry_text(g: u64) -> String {
        format!("title namiOS (version {g})\nsort-key tray\nversion {g}\nlinux /nami/{g}/kernel\ninitrd /nami/{g}/initrd\noptions tray.system=/nami/os/system-{g} quiet\n")
    }

    #[test]
    fn no_boot_menu_is_nothing_to_title() {
        // No /boot: VM started from its kernel, or no boot partition mounted.
        let root = computer("none", &[(1, "  - bash  # system.nami\n")], None);
        let said = at_start(&root);
        assert!(said.contains("nothing to title"), "{said}");
        // Next to Windows its entries are on /efi, not /boot.
        let root2 = computer("windows-only", &[(1, "")], Some(&[("windows.conf", "title Windows\nefi /EFI/Microsoft/Boot/bootmgfw.efi\n")]));
        let said2 = at_start(&root2);
        let windows = std::fs::read_to_string(root2.join("boot/loader/entries/windows.conf")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&root2).unwrap();
        assert!(said2.contains("nothing to title"), "{said2}");
        assert_eq!(windows, "title Windows\nefi /EFI/Microsoft/Boot/bootmgfw.efi\n");
    }

    #[test]
    fn a_fresh_install_has_one_version_the_newest() {
        // Just installed: one version, counted or blessed.
        for name in ["nami-1+3.conf", "nami-1.conf"] {
            let root = computer("fresh", &[(1, "  - bash  # system.nami\n")], Some(&[(name, &entry_text(1))]));
            let said = at_start(&root);
            let text = std::fs::read_to_string(root.join("boot/loader/entries").join(name)).unwrap();
            let left: Vec<String> = std::fs::read_dir(root.join("boot/loader/entries")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            std::fs::remove_dir_all(&root).unwrap();
            assert_eq!(said, "the boot menu's titles are up to date");
            assert!(text.starts_with("title namiOS · ") && text.lines().next().unwrap().ends_with(" · initial setup · newest"), "{text}");
            assert_eq!(text.lines().skip(1).collect::<Vec<_>>(), entry_text(1).lines().skip(1).collect::<Vec<_>>());
            assert_eq!(left, [name], "nothing else left in the menu");
        }
    }

    #[test]
    fn several_versions_and_one_that_didnt_start() {
        let v = [(3u64, "  - bash  # system.nami\n"), (4, "  - bash  # system.nami\n  - htop  # system.nami\n"), (5, "  - htop  # system.nami\n")];
        let root = computer("several", &v, Some(&[("nami-3.conf", &entry_text(3)), ("nami-4.conf", &entry_text(4)), ("nami-5+0-3.conf", &entry_text(5))]));
        assert_eq!(at_start(&root), "the boot menu's titles are up to date");
        let first = |n: &str| std::fs::read_to_string(root.join("boot/loader/entries").join(n)).unwrap().lines().next().unwrap().to_string();
        let (three, four, five) = (first("nami-3.conf"), first("nami-4.conf"), first("nami-5+0-3.conf"));
        // Twice: nothing written again.
        assert_eq!(at_start(&root), "the boot menu's titles are up to date");
        assert_eq!(first("nami-4.conf"), four);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(three.ends_with(" · initial setup"), "{three}");
        assert!(four.ends_with(" · added htop · starts instead"), "{four}");
        assert!(five.ends_with(" · uninstalled bash · didn't start"), "{five}");
    }

    #[test]
    fn one_it_cant_change_keeps_its_title_and_the_rest_are_titled() {
        // Not text, and a version gone from the computer: titled by its number.
        let root = computer("odd", &[(2, "  - bash  # system.nami\n")], Some(&[("nami-2.conf", &entry_text(2)), ("nami-9.conf", &entry_text(9))]));
        std::fs::write(root.join("boot/loader/entries/nami-1.conf"), b"title \xff\xfe\n").unwrap();
        let said = at_start(&root);
        let read = |n: &str| std::fs::read(root.join("boot/loader/entries").join(n)).unwrap();
        let (one, two, nine) = (read("nami-1.conf"), String::from_utf8(read("nami-2.conf")).unwrap(), String::from_utf8(read("nami-9.conf")).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("weren't all changed") && said.contains("nami-1.conf isn't text"), "{said}");
        assert_eq!(one, b"title \xff\xfe\n");
        assert!(two.lines().next().unwrap().ends_with(" · initial setup"), "{two}");
        assert_eq!(nine.lines().next().unwrap(), "title namiOS · version 9 · newest");
    }

    #[test]
    fn a_read_only_boot_partition_is_left_as_it_is() {
        // Root can write anyway.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let root = computer("read-only", &[(1, "  - bash  # system.nami\n")], Some(&[("nami-1.conf", &entry_text(1))]));
        let entries = root.join("boot/loader/entries");
        std::fs::set_permissions(&entries, std::fs::Permissions::from_mode(0o555)).unwrap();
        let said = at_start(&root);
        let text = std::fs::read_to_string(entries.join("nami-1.conf")).unwrap();
        let left = std::fs::read_dir(&entries).unwrap().count();
        std::fs::set_permissions(&entries, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("weren't all changed") && said.contains("writing"), "{said}");
        assert_eq!(text, entry_text(1), "the entry as it was, starting its version");
        assert_eq!(left, 1, "nothing half-written left");
    }
}
