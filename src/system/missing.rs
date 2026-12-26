//! What a built system names and doesn't have: a service's program or user, a unit another
//! needs, a login rule's module, a link to nothing. Found as the system's made, before it's
//! started; only for what can start in it, as packages bring units for uses no computer has.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Written as the computer runs, so not in a system: nothing to find there. (/run/current-system
/// is the system itself.)
const MADE_LATER: &[&str] = &["/run/", "/var/", "/tmp/", "/dev/", "/proc/", "/sys/", "/home/", "/root/", "/boot/", "/nami/", "/nix/var/"];

pub struct System<'a> {
    /// Where it is here, and where it'll be: `/nami/os/system-N`.
    pub dir: &'a Path,
    pub path: &'a str,
    /// A store path's file on this computer.
    pub phys: &'a dyn Fn(&str) -> PathBuf,
}

type Lines = Vec<(String, String, String)>;

impl System<'_> {
    /// The file `path` is once this system runs, its links followed. None: there's none.
    fn at(&self, path: &str) -> Option<PathBuf> {
        let mut path = path.to_string();
        for _ in 0..64 {
            // (A unit that's switched off.)
            if path == "/dev/null" {
                return Some(path.into());
            }
            let inside = ["/run/current-system", self.path].iter().find_map(|s| path.strip_prefix(s).filter(|r| r.is_empty() || r.starts_with('/')));
            // (Its folder as it'll be: where a link beside it leads from.)
            let (top, rest, base): (PathBuf, &str, String) = if let Some(r) = inside {
                (self.dir.to_path_buf(), r, self.path.to_string())
            } else if let Some(r) = path.strip_prefix("/etc/") {
                // (Some are copied into /etc as it starts.)
                let copied = self.dir.join("copy").join(r);
                if copied.symlink_metadata().is_ok() {
                    return Some(copied);
                }
                (self.dir.join("etc"), r, format!("{}/etc", self.path))
            } else {
                ((self.phys)(&path), "", String::new())
            };
            // The first link on the way, and where it leads as this system has it.
            let mut here = top.clone();
            let mut link = None;
            let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
            for (i, part) in parts.iter().enumerate() {
                here.push(part);
                if let Ok(to) = std::fs::read_link(&here) {
                    link = Some((format!("{base}/{}", parts[..i].join("/")), to, parts[i + 1..].join("/")));
                    break;
                }
            }
            if rest.is_empty() {
                // A store path: its links are followed one at a time too, as they may lead elsewhere.
                let full = path.trim_end_matches('/').to_string();
                let mut said = String::new();
                for part in full.split('/').filter(|p| !p.is_empty()) {
                    let dir = said.clone();
                    said = format!("{said}/{part}");
                    if let Ok(to) = std::fs::read_link((self.phys)(&said)) {
                        link = Some((dir, to, full[said.len()..].trim_start_matches('/').to_string()));
                        break;
                    }
                }
            }
            let Some((dir, to, rest)) = link else { return here.symlink_metadata().is_ok().then_some(here) };
            let to = to.to_string_lossy();
            let next = if to.starts_with('/') { to.into_owned() } else { format!("{dir}/{to}") };
            path = tidy(&format!("{next}/{rest}"));
        }
        None
    }

    fn read(&self, path: &str) -> Option<String> {
        String::from_utf8(std::fs::read(self.at(path)?).ok()?).ok()
    }

    fn names(&self, dir: &str) -> Vec<String> {
        let mut out: Vec<String> = self.at(dir).and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        out.sort();
        out
    }

    /// Whether what `path` leads to is there, or is made as the computer runs.
    fn has(&self, path: &str) -> bool {
        if path.starts_with("/run/current-system") || path.starts_with(self.path) {
            return self.at(path).is_some();
        }
        MADE_LATER.iter().any(|d| path.starts_with(d)) || self.at(path).is_some()
    }

    fn program(&self, name: &str) -> bool {
        if name.starts_with('/') { self.has(name) } else { ["bin", "sbin"].iter().any(|b| self.has(&format!("/run/current-system/sw/{b}/{name}"))) }
    }

    /// What's missing, a line each, by what needs it.
    pub fn missing(&self) -> Vec<String> {
        let mut out = BTreeSet::new();
        let users = self.people("users/passwd", &["u", "u!"]);
        let groups = self.people("users/group", &["u", "u!", "g"]);
        for scope in ["system", "user"] {
            self.units(scope, &users, &groups, &mut out);
        }
        self.login_rules(&mut out);
        for kind in ["system-services", "services"] {
            for f in self.names(&format!("/run/current-system/sw/share/dbus-1/{kind}")) {
                let lines = self.lines(&format!("/run/current-system/sw/share/dbus-1/{kind}/{f}"));
                let get = |k: &str| lines.iter().find(|(_, key, _)| key == k).map(|(_, _, v)| v.as_str());
                if get("SystemdService").is_none() && let Some(p) = get("Exec").and_then(first_word).filter(|p| !self.program(p)) {
                    out.insert(format!("{f} (D-Bus) runs {p}, which isn't there"));
                }
                if let Some(u) = get("User").filter(|u| !users.contains(*u)) {
                    out.insert(format!("{f} (D-Bus) runs as {u}, and there's no such user"));
                }
            }
        }
        out.into_iter().collect()
    }

    /// The users (or groups) it has: its own, and what packages' sysusers make.
    fn people(&self, file: &str, kinds: &[&str]) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = std::fs::read_to_string(self.dir.join(file)).unwrap_or_default().lines().filter_map(|l| l.split(':').next()).map(String::from).collect();
        for f in self.names("/etc/sysusers.d") {
            for l in self.read(&format!("/etc/sysusers.d/{f}")).unwrap_or_default().lines() {
                let mut w = l.split_whitespace();
                if let (Some(k), Some(n)) = (w.next(), w.next()) && kinds.contains(&k) {
                    out.insert(n.to_string());
                }
            }
        }
        out
    }

    /// A unit's lines, `[section]`, key and value, a line that goes on joined.
    fn lines(&self, path: &str) -> Lines {
        let text = self.read(path).unwrap_or_default().replace("\\\n", " ");
        let mut section = String::new();
        let mut out = Vec::new();
        for l in text.lines().map(str::trim).filter(|l| !l.starts_with(['#', ';'])) {
            if let Some(s) = l.strip_prefix('[') {
                section = s.trim_end_matches(']').to_string();
            } else if let Some((k, v)) = l.split_once('=') {
                out.push((section.clone(), k.trim().to_string(), v.trim().to_string()));
            }
        }
        out
    }

    fn units(&self, scope: &str, users: &BTreeSet<String>, groups: &BTreeSet<String>, out: &mut BTreeSet<String>) {
        let top = format!("/etc/systemd/{scope}");
        let all = self.names(&top);
        // The file a unit is: itself, or its template for one of several (getty@tty1).
        let file = |n: &str| -> Option<String> {
            let template = n.split_once('@').filter(|(_, r)| !r.starts_with('.')).and_then(|(b, r)| Some(format!("{b}@.{}", r.rsplit_once('.')?.1)));
            [Some(n.to_string()), template].into_iter().flatten().find(|f| all.binary_search(f).is_ok())
        };
        // What starts it: a target that wants it, boot, the login screen, D-Bus.
        let mut todo: Vec<String> = ["default.target", "display-manager.service"].iter().map(|s| s.to_string()).collect();
        let mut wants: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for d in &all {
            for kind in [".wants", ".requires", ".upholds"] {
                if let Some(unit) = d.strip_suffix(kind) {
                    wants.entry(unit.to_string()).or_default().extend(self.names(&format!("{top}/{d}")));
                }
            }
        }
        let bus = if scope == "system" { "system-services" } else { "services" };
        for f in self.names(&format!("/run/current-system/sw/share/dbus-1/{bus}")) {
            todo.extend(self.lines(&format!("/run/current-system/sw/share/dbus-1/{bus}/{f}")).into_iter().filter(|(_, k, _)| k == "SystemdService").map(|(_, _, v)| v));
        }
        if scope == "user" {
            todo.extend(all.iter().filter(|n| n.ends_with("-session.target")).cloned());
        } else {
            // (Each person's, as they log in.)
            todo.extend(["user@1000.service", "user-1000.slice"].map(String::from));
        }
        let mut done = BTreeSet::new();
        while let Some(name) = todo.pop() {
            if !done.insert(name.clone()) {
                continue;
            }
            // Its settings, and those over them, as systemd reads them: `user-.slice.d` is for each user-N.slice.
            let kind = name.rsplit_once('.').map_or("", |(_, k)| k);
            let own = file(&name);
            // Another name for a unit (default.target, dbus.service): that one.
            let raw = own.as_ref().map(|f| self.dir.join("units").join(scope).join(f));
            let other = raw.as_ref().and_then(|r| std::fs::read_link(r).ok()).filter(|t| !t.is_absolute()).and_then(|t| Some(t.file_name()?.to_string_lossy().into_owned()));
            if let Some(other) = other.filter(|o| *o != name && Some(o) != own.as_ref()) {
                todo.push(other);
                if self.at(&format!("{top}/{name}")).is_some() {
                    continue;
                }
            }
            let mut over = vec![format!("{name}.d"), format!("{kind}.d")];
            over.extend(own.iter().map(|f| format!("{f}.d")));
            if let Some((b, _)) = name.rsplit_once('-') {
                over.push(format!("{b}-.{kind}.d"));
            }
            over.sort();
            over.dedup();
            let mut lines: Lines = own.as_ref().map(|f| self.lines(&format!("{top}/{f}"))).unwrap_or_default();
            for d in over.iter().filter(|d| all.binary_search(d).is_ok()) {
                for f in self.names(&format!("{top}/{d}")).iter().filter(|f| f.ends_with(".conf")) {
                    let at = format!("{top}/{d}/{f}");
                    if self.at(&at).is_none() {
                        out.insert(format!("{d}/{f} (systemd) is a link to nothing, so what it sets isn't set"));
                    }
                    for (s, k, v) in self.lines(&at) {
                        // An empty value takes back what was said before it.
                        if v.is_empty() {
                            lines.retain(|(_, key, _)| *key != k);
                        } else {
                            lines.push((s, k, v));
                        }
                    }
                }
            }
            if let Some(f) = &own {
                if self.at(&format!("{top}/{f}")).is_none() && std::fs::read_link(self.dir.join("etc/systemd").join(scope).join(f)).is_ok_and(|t| t != Path::new("/dev/null")) {
                    out.insert(format!("{name} is a link to nothing"));
                }
            }
            let words = |k: &str| lines.iter().filter(|(_, key, _)| key == k).flat_map(|(_, _, v)| v.split_whitespace().map(String::from)).filter(|w| !w.contains(['%', '$'])).collect::<Vec<_>>();
            // Asked first whether it's there: then going without is meant.
            let asked: Vec<&str> = lines.iter().filter(|(_, k, _)| k.starts_with("Condition") || k.starts_with("Assert")).map(|(_, _, v)| v.trim_start_matches(['|', '!'])).collect();
            let dynamic = lines.iter().any(|(_, k, v)| k == "DynamicUser" && matches!(v.as_str(), "yes" | "true" | "on" | "1"));
            for (_, k, v) in &lines {
                let run = k.strip_prefix("Exec").is_some_and(|k| ["Start", "Stop", "Reload", "Condition"].iter().any(|w| k.starts_with(w)));
                // (`-`: it goes on when that fails.)
                let marks = v.len() - v.trim_start_matches(['@', '-', ':', '+', '!', '|']).len();
                if run && !v[..marks].contains('-') {
                    if let Some(p) = first_word(&v[marks..]).filter(|p| !p.contains(['%', '$']) && !asked.contains(p) && !self.program(p)) {
                        out.insert(format!("{name} runs {p}, which isn't there"));
                    }
                }
                let number = |v: &str| v.chars().all(|c| c.is_ascii_digit());
                if !dynamic && !v.contains('%') && !number(v) && (k == "User" && !users.contains(v) || k == "Group" && !groups.contains(v)) {
                    out.insert(format!("{name} runs as the {} {v}, and there's none", k.to_lowercase()));
                }
            }
            for u in ["Requires", "BindsTo", "Requisite"].iter().flat_map(|k| words(k)) {
                let made = [".device", ".mount", ".swap", ".slice", ".scope"].iter().any(|e| u.ends_with(e));
                if !made && file(&u).is_none() {
                    out.insert(format!("{name} needs {u}, which isn't there"));
                }
                todo.push(u);
            }
            todo.extend(["Wants", "Upholds", "OnFailure", "Unit", "Service", "Sockets"].iter().flat_map(|k| words(k)));
            todo.extend(wants.get(&name).into_iter().flatten().cloned());
            if let Some(b) = [".socket", ".timer", ".path"].iter().find_map(|e| name.strip_suffix(e)).filter(|_| words("Unit").is_empty() && words("Service").is_empty()) {
                todo.push(format!("{b}.service"));
            }
        }
    }

    /// PAM's: a module or a file of rules that isn't there refuses everyone.
    fn login_rules(&self, out: &mut BTreeSet<String>) {
        for f in self.names("/etc/pam.d") {
            for l in self.read(&format!("/etc/pam.d/{f}")).unwrap_or_default().lines() {
                let l = l.split('#').next().unwrap_or_default().trim();
                // (`-auth ...`: without it is fine.)
                if !["auth", "account", "password", "session"].iter().any(|k| l.starts_with(k)) {
                    continue;
                }
                let rest = l.split_once(char::is_whitespace).map_or("", |(_, r)| r).trim();
                let (how, rest) = if let Some(r) = rest.strip_prefix('[') { r.split_once(']').unwrap_or(("", "")) } else { rest.split_once(char::is_whitespace).unwrap_or(("", "")) };
                let Some(what) = rest.split_whitespace().next() else { continue };
                let there = match how {
                    "include" | "substack" => self.has(&format!("/etc/pam.d/{what}")),
                    _ if what.starts_with('/') => self.has(what),
                    // By its name: PAM's own folder.
                    _ => true,
                };
                if !there {
                    out.insert(format!("logging in with {f} (PAM) needs {what}, which isn't there"));
                }
            }
        }
    }
}

fn first_word(s: &str) -> Option<&str> {
    let s = s.trim();
    match s.strip_prefix('"') {
        Some(r) => r.split('"').next(),
        None => s.split_whitespace().next(),
    }
}

/// `/a/b/../c` as `/a/c`.
fn tidy(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    format!("/{}", out.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(p: PathBuf, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn link(p: PathBuf, to: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(to, p).unwrap();
    }

    #[test]
    fn what_can_start_has_what_it_names() {
        let t = std::env::temp_dir().join(format!("nami-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (d, store) = (t.join("sys"), "/nix/store/aaa-web");
        let u = d.join("units/system");
        link(d.join("etc/systemd/system"), "../../units/system");
        file(t.join("root").join(&store[1..]).join("bin/web"), "x");
        link(d.join("sw/bin/web"), &format!("{store}/bin/web"));
        file(d.join("users/passwd"), "root:x:0:0\n");
        file(d.join("etc/sysusers.d/web.conf"), "u web -\n");
        file(u.join("default.target"), "[Unit]\n");
        // (The way a console's system has it: default.target is another's name.)
        std::fs::remove_file(u.join("default.target")).unwrap();
        file(u.join("multi-user.target"), "[Unit]\n");
        link(u.join("default.target"), "multi-user.target");
        for (n, text) in [
            ("web.service", format!("[Service]\nExecStart={store}/bin/web\nExecStartPre=-/nix/store/gone/bin/x\nExecStop=web --stop\nUser=web\n")),
            ("broken.service", "[Unit]\nRequires=gone.service data.mount\n[Service]\nExecStart=+/usr/bin/install -d /var/x\nUser=nobody-here\nGroup=web\n".to_string()),
            ("fixed.service", "[Service]\nExecStart=/usr/bin/agetty\n".to_string()),
            ("asked.service", "[Unit]\nConditionFileIsExecutable=/usr/bin/swtpm\n[Service]\nExecStart=/usr/bin/swtpm\n".to_string()),
            ("copied.service", "[Service]\nExecStart=/etc/nami-os/zram\nDynamicUser=yes\nUser=made-up\n".to_string()),
            ("later.service", "[Service]\nExecStart=/run/wrappers/bin/sudo\n".to_string()),
            ("off.service", String::new()),
            ("nobody-starts.service", "[Service]\nExecStart=/usr/bin/nothing\n".to_string()),
        ] {
            file(u.join(n), &text);
            if n != "nobody-starts.service" {
                link(u.join("multi-user.target.wants").join(n), &format!("../{n}"));
            }
        }
        std::fs::remove_file(u.join("off.service")).unwrap();
        link(u.join("off.service"), "/dev/null");
        file(d.join("copy/nami-os/zram"), "x");
        file(u.join("fixed.service.d/nami.conf"), "[Service]\nExecStart=\nExecStart=/run/current-system/sw/bin/web\n");
        link(u.join("user-.slice.d/10-defaults.conf"), "../10-defaults.conf");
        file(d.join("etc/pam.d/login"), "auth required /nix/store/gone/pam_unix.so\n-auth optional /nix/store/gone/pam_x.so\naccount include other\nsession [success=1 default=ignore] /nix/store/aaa-web/bin/web x\n");
        let root = t.join("root");
        let phys = |p: &str| root.join(p.trim_start_matches('/'));
        let got = System { dir: &d, path: "/nami/os/system-1", phys: &phys }.missing();
        assert_eq!(got, [
            "broken.service needs gone.service, which isn't there",
            "broken.service runs /usr/bin/install, which isn't there",
            "broken.service runs as the user nobody-here, and there's none",
            "logging in with login (PAM) needs /nix/store/gone/pam_unix.so, which isn't there",
            "logging in with login (PAM) needs other, which isn't there",
            "user-.slice.d/10-defaults.conf (systemd) is a link to nothing, so what it sets isn't set",
        ]);
        std::fs::remove_dir_all(&t).unwrap();
    }

    /// The system this computer runs (NAMI_SYSTEM: another), as it is.
    #[test]
    #[ignore = "reads the computer's own system"]
    fn this_computers_system() {
        let dir = PathBuf::from(std::env::var("NAMI_SYSTEM").unwrap_or_else(|_| "/run/current-system".into())).canonicalize().unwrap();
        for l in (System { dir: &dir, path: &dir.display().to_string(), phys: &|p| PathBuf::from(p) }).missing() {
            println!("MISSING {l}");
        }
    }
}
