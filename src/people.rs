//! People after the first boot: /etc/passwd, group and shadow belong to the computer, and
//! each apply (`nami os-users`) reconciles them with the file. People removed from the file
//! are locked (files kept) and unlocked if they return. A password from the system replaces
//! the current one only when it changes, so `passwd` changes survive.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    pub passwd: String,
    pub group: String,
    pub shadow: String,
}

/// So only those are unlocked.
const LOCKED: &str = "var/lib/nami/locked-people";
/// `login:sha256 of the hash` (root only); a password is set again only when it changes.
const GIVEN: &str = "var/lib/nami/given-passwords";

/// uids 1000 and up, except 65534.
fn people(passwd: &str) -> Vec<String> {
    passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            (1000..60000).contains(&uid).then(|| f[0].to_string())
        })
        .collect()
}

/// shadow's expiry field; nami's mark for an account it locked.
const EXPIRE: usize = 7;
const EXPIRED: &str = "1";

fn login(line: &str) -> &str {
    line.split(':').next().unwrap_or("")
}

/// `locked`: who nami locked before; `given`: `login:sha256` of passwords given before.
/// Returns the files, who's locked now, passwords given now, and a line per change.
pub fn merge(spec: &Files, etc: &Files, locked: &[String], given: &[String]) -> (Files, Vec<String>, Vec<String>, Vec<String>) {
    let (theirs, ours) = (people(&spec.passwd), people(&etc.passwd));
    let everyone: BTreeSet<&String> = theirs.iter().chain(&ours).collect();
    let mut said = Vec::new();
    let mut locked: Vec<String> = locked.to_vec();
    let mut given_now: Vec<String> = Vec::new();

    let mut passwd: Vec<String> = etc.passwd.lines().map(String::from).collect();
    let mut shadow: Vec<String> = etc.shadow.lines().map(String::from).collect();
    for l in spec.passwd.lines().filter(|l| theirs.iter().any(|t| t == login(l)) && !ours.iter().any(|o| o == login(l))) {
        passwd.push(l.to_string());
        if let Some(s) = spec.shadow.lines().find(|s| login(s) == login(l)) {
            shadow.push(s.to_string());
        }
        said.push(format!("{} is new on the computer", login(l)));
    }
    for line in shadow.iter_mut() {
        let mut f: Vec<String> = line.split(':').map(String::from).collect();
        if f.len() < 2 {
            continue;
        }
        let who = f[0].clone();
        if theirs.contains(&who) {
            if let Some(i) = locked.iter().position(|l| *l == who) {
                locked.remove(i);
                if let Some(rest) = f[1].strip_prefix('!') {
                    f[1] = rest.to_string();
                }
                if f.get(EXPIRE).is_some_and(|e| e == EXPIRED) {
                    f[EXPIRE].clear();
                }
                said.push(format!("{who} can log in again"));
            }
            let gave = spec.shadow.lines().find(|s| login(s) == who).and_then(|s| s.split(':').nth(1)).unwrap_or("!");
            if gave != "!" {
                let mark = format!("{who}:{}", crate::catalog::sha256_hex(gave.as_bytes()));
                // Given before: the current password may have been changed with passwd.
                if gave != f[1] && ours.contains(&who) && !given.contains(&mark) {
                    f[1] = gave.to_string();
                    said.push(format!("{who} has a new password"));
                }
                given_now.push(mark);
            }
        } else if ours.contains(&who) && !locked.contains(&who) && !f[1].starts_with('!') {
            f[1] = format!("!{}", f[1]);
            // Expired too, so key or token logins are refused as well.
            f.resize(f.len().max(9), String::new());
            if f[EXPIRE].is_empty() {
                f[EXPIRE] = EXPIRED.to_string();
            }
            locked.push(who.clone());
            said.push(format!("{who} is locked out (not in system.nami; their files stay)"));
        }
        *line = f.join(":");
    }

    // The system's people follow its groups; the computer's own accounts stay in them.
    let mut group: Vec<String> = etc.group.lines().map(String::from).collect();
    for g in spec.group.lines() {
        let f: Vec<&str> = g.split(':').collect();
        if f.len() < 4 {
            continue;
        }
        let wanted: Vec<&str> = f[3].split(',').filter(|m| !m.is_empty()).collect();
        match group.iter().position(|l| login(l) == f[0]) {
            Some(at) => {
                let line = &mut group[at];
                let mut e: Vec<String> = line.split(':').map(String::from).collect();
                if e.len() < 4 {
                    continue;
                }
                let had: Vec<String> = e[3].split(',').filter(|m| !m.is_empty()).map(String::from).collect();
                let mut members: Vec<String> = had.iter().filter(|m| !everyone.contains(m)).cloned().collect();
                for m in &wanted {
                    if !members.iter().any(|x| x == m) {
                        members.push(m.to_string());
                    }
                }
                for m in had.iter().filter(|m| everyone.contains(m) && !members.contains(m)) {
                    said.push(format!("{m} is out of {}", f[0]));
                }
                for m in members.iter().filter(|m| everyone.contains(m) && !had.contains(m)) {
                    said.push(format!("{m} is in {}", f[0]));
                }
                e[3] = members.join(",");
                *line = e.join(":");
            }
            None if !group.iter().any(|l| l.split(':').nth(2) == Some(f[2])) => group.push(g.to_string()),
            None => said.push(format!("left out the group {}: its number ({}) is another group's here", f[0], f[2])),
        }
    }
    let text = |v: Vec<String>| if v.is_empty() { String::new() } else { v.join("\n") + "\n" };
    (Files { passwd: text(passwd), group: text(group), shadow: text(shadow) }, locked, given_now, said)
}

/// The computer's own lines stay; each of the system's people gets a range.
fn merge_ranges(spec: &str, etc: &str) -> String {
    let name = |l: &str| l.split(':').next().unwrap_or("").to_string();
    let mut out: Vec<String> = etc.lines().filter(|l| l.split(':').count() == 3).map(String::from).collect();
    for l in spec.lines().filter(|l| l.split(':').count() == 3) {
        if !out.iter().any(|o| name(o) == name(l)) {
            out.push(l.to_string());
        }
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}

/// Run as the computer activates a system.
pub fn sync(root: &Path, system: &Path) -> Result<()> {
    let read = |d: &Path, f: &str| std::fs::read_to_string(d.join(f)).with_context(|| format!("reading {}", d.join(f).display()));
    let users = system.join("users");
    let spec = Files { passwd: read(&users, "passwd")?, group: read(&users, "group")?, shadow: read(&users, "shadow")? };
    let etc_dir = root.join("etc");
    let etc = Files { passwd: read(&etc_dir, "passwd")?, group: read(&etc_dir, "group")?, shadow: read(&etc_dir, "shadow")? };
    let locked_file = root.join(LOCKED);
    let locked: Vec<String> = std::fs::read_to_string(&locked_file).unwrap_or_default().lines().map(String::from).collect();
    let given_file = root.join(GIVEN);
    let given: Vec<String> = std::fs::read_to_string(&given_file).unwrap_or_default().lines().map(String::from).collect();
    let (new, now_locked, given, said) = merge(&spec, &etc, &locked, &given);
    let locked_out: Vec<String> = now_locked.iter().filter(|l| !locked.contains(l)).cloned().collect();
    let locked = now_locked;
    for (name, text, old, mode) in [("passwd", &new.passwd, &etc.passwd, 0o644), ("group", &new.group, &etc.group, 0o644), ("shadow", &new.shadow, &etc.shadow, 0o600)] {
        if text != old {
            crate::store::write_atomic_mode(&etc_dir.join(name), text.as_bytes(), mode)?;
        }
    }
    // Real files, not store links: useradd adds to them.
    for name in ["subuid", "subgid"] {
        let Ok(spec) = std::fs::read_to_string(users.join(name)) else { continue };
        let path = etc_dir.join(name);
        let linked = path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink());
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let text = merge_ranges(&spec, &old);
        if linked || text != old {
            crate::store::write_atomic_mode(&path, text.as_bytes(), 0o644)?;
        }
    }
    std::fs::create_dir_all(locked_file.parent().unwrap())?;
    crate::store::write_atomic_mode(&locked_file, locked.iter().map(|l| format!("{l}\n")).collect::<String>().as_bytes(), 0o600)?;
    crate::store::write_atomic_mode(&given_file, given.iter().map(|l| format!("{l}\n")).collect::<String>().as_bytes(), 0o600)?;
    for s in said {
        eprintln!("{s}");
    }
    end_sessions(root, &locked_out);
    Ok(())
}

/// Ends their sessions and lingering services.
fn end_sessions(root: &Path, logins: &[String]) {
    for login in logins {
        let _ = std::fs::remove_file(root.join("var/lib/systemd/linger").join(login));
        if root == Path::new("/") {
            for args in [["disable-linger", login.as_str()], ["terminate-user", login.as_str()]] {
                let _ = std::process::Command::new("loginctl").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
            }
        }
    }
}

/// `nami new-password`'s answers.
#[derive(serde::Deserialize)]
struct NewPassword {
    login: String,
    password: String,
    new: String,
}

/// The passwd run as them: PAM checks the password there is, and gives their keyring the new one too.
pub fn new_password(root: &Path) -> Result<()> {
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let p: NewPassword = serde_json::from_str(&input).map_err(|e| anyhow::anyhow!("nami new-password: JSON on stdin: {e}"))?;
    let (uid, gid) = person(&std::fs::read_to_string(root.join("etc/passwd"))?, &p.login).with_context(|| format!("no person {:?} on this computer", p.login))?;
    anyhow::ensure!(![&p.password, &p.new].iter().any(|t| t.is_empty() || t.contains(['\n', '\0'])), "a password has a line of text");
    let mut child = std::process::Command::new("/run/wrappers/bin/passwd")
        .env("LC_ALL", "C")
        .current_dir("/")
        .uid(uid)
        .gid(gid)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("running passwd")?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = write!(stdin, "{}\n{}\n{}\n", p.password, p.new, p.new);
    }
    let out = child.wait_with_output()?;
    let said = String::from_utf8_lossy(&out.stderr);
    anyhow::ensure!(out.status.success(), "{}", refusal(&said));
    println!("changed");
    Ok(())
}

/// The uid and gid of someone who logs in (not a service's account, nor root).
fn person(passwd: &str, login: &str) -> Option<(u32, u32)> {
    let f: Vec<&str> = passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|f| f[0] == login)?;
    let uid = f.get(2)?.parse().ok().filter(|u| (1000..60000).contains(u))?;
    Some((uid, f.get(3)?.parse().ok()?))
}

/// Why passwd said no: what PAM said of the password, without its questions.
fn refusal(said: &str) -> String {
    let lines: Vec<&str> = said.lines().flat_map(|l| l.split(": ")).map(str::trim).filter(|l| l.starts_with("You must") || l.starts_with("Password has been") || l.starts_with("The password") || l.starts_with("Bad")).collect();
    lines.first().map_or_else(|| "that password can't be used".to_string(), |l| l.trim_end_matches('.').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(passwd: &str, group: &str, shadow: &str) -> Files {
        Files { passwd: passwd.into(), group: group.into(), shadow: shadow.into() }
    }

    #[test]
    fn ranges_for_containers_are_the_computers() {
        let spec = "ada:100000:65536\nanna:165536:65536\n";
        let etc = "ada:100000:65536\nzed:231072:65536\n";
        assert_eq!(merge_ranges(spec, etc), "ada:100000:65536\nzed:231072:65536\nanna:165536:65536\n");
        assert_eq!(merge_ranges(spec, &merge_ranges(spec, etc)), merge_ranges(spec, etc));
        assert_eq!(merge_ranges(spec, ""), spec);
    }

    #[test]
    fn people_follow_the_file() {
        let etc = files(
            "root:x:0:0::/root:/bin/sh\nada:x:1000:1000:Ada:/home/ada:/bin/bash\nbob:x:1001:1001:Bob:/home/bob:/bin/bash\n",
            "wheel:x:1:ada,bob\nada:x:1000:\nbob:x:1001:\naudio:x:17:pipewire,bob\n",
            "root:!:1::::::\nada:$6$j:1::::::\nbob:$6$b:1::::::\n",
        );
        // ada stays admin; bob is removed; anna is new.
        let spec = files(
            "root:x:0:0::/root:/bin/sh\nada:x:1000:1000:Ada:/home/ada:/bin/bash\nanna:x:1002:1002:Anna:/home/anna:/bin/bash\n",
            "wheel:x:1:ada\nada:x:1000:\nanna:x:1002:\naudio:x:17:\n",
            "root:!:1::::::\nada:!:1::::::\nanna:$6$a:1::::::\n",
        );
        let (new, locked, given, said) = merge(&spec, &etc, &[], &[]);
        assert!(new.passwd.contains("anna:x:1002:1002") && new.passwd.contains("bob:x:1001"), "{}", new.passwd);
        assert!(new.shadow.contains("anna:$6$a:") && new.shadow.contains("ada:$6$j:") && new.shadow.contains("bob:!$6$b:1:::::1:"), "{}", new.shadow);
        assert!(new.group.contains("wheel:x:1:ada\n") && new.group.contains("anna:x:1002:") && new.group.contains("audio:x:17:pipewire\n"), "{}", new.group);
        assert_eq!(locked, ["bob"]);
        assert!(said.iter().any(|s| s == "anna is new on the computer") && said.iter().any(|s| s.starts_with("bob is locked out")), "{said:?}");
        let (again, locked, given, said) = merge(&spec, &new, &locked, &given);
        assert_eq!(again, new);
        assert!(said.is_empty(), "{said:?}");
        // bob returns: unlocked, old password.
        let spec = files(&(spec.passwd.clone() + "bob:x:1001:1001:Bob:/home/bob:/bin/bash\n"), &spec.group, &(spec.shadow.clone() + "bob:!:1::::::\n"));
        let (back, locked, given, _) = merge(&spec, &again, &locked, &given);
        assert!(back.shadow.contains("bob:$6$b:1::::::\n") && locked.is_empty(), "{}", back.shadow);
        let spec = files(&spec.passwd, &spec.group, &spec.shadow.replace("ada:!:", "ada:$6$new:"));
        let (newpw, _, given, said) = merge(&spec, &back, &locked, &given);
        assert!(newpw.shadow.contains("ada:$6$new:") && said.contains(&"ada has a new password".to_string()), "{}", newpw.shadow);
        // Changed with passwd: the same given password doesn't override it.
        let changed = files(&newpw.passwd, &newpw.group, &newpw.shadow.replace("ada:$6$new:", "ada:$6$mine:"));
        let (kept, _, given, said) = merge(&spec, &changed, &[], &given);
        assert!(kept.shadow.contains("ada:$6$mine:") && !said.iter().any(|s| s.contains("new password")), "{} {said:?}", kept.shadow);
        let spec = files(&spec.passwd, &spec.group, &spec.shadow.replace("ada:$6$new:", "ada:$6$newer:"));
        let (newer, _, _, _) = merge(&spec, &kept, &[], &given);
        assert!(newer.shadow.contains("ada:$6$newer:"), "{}", newer.shadow);
    }

    #[test]
    fn a_new_password_is_a_persons() {
        let passwd = "root:x:0:0::/root:/bin/sh\ngreeter:x:977:977::/:/bin/sh\nada:x:1000:100:Ada:/home/ada:/bin/bash\n";
        assert_eq!(person(passwd, "ada"), Some((1000, 100)));
        assert_eq!((person(passwd, "root"), person(passwd, "greeter"), person(passwd, "ad"), person(passwd, "")), (None, None, None, None));
        assert_eq!(refusal("Current password: New password: You must choose a longer password.\npasswd: Authentication token manipulation error\n"), "You must choose a longer password");
        assert_eq!(refusal("Current password: passwd: Authentication failure\n"), "that password can't be used");
    }

    #[test]
    fn hashes_are_never_readable_by_others() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("nami-people-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (etc, users) = (root.join("etc"), root.join("system/users"));
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::create_dir_all(&users).unwrap();
        let ada = "ada:x:1000:100::/home/ada:/bin/sh\n";
        for (d, passwd, shadow) in [(&etc, format!("{ada}bob:x:1001:100::/home/bob:/bin/sh\n"), "ada:$6$a:1::::::\nbob:$6$b:1::::::\n"), (&users, ada.to_string(), "ada:$6$new:1::::::\n")] {
            std::fs::write(d.join("passwd"), passwd).unwrap();
            std::fs::write(d.join("group"), "users:x:100:\n").unwrap();
            std::fs::write(d.join("shadow"), shadow).unwrap();
        }
        std::fs::create_dir_all(root.join("var/lib/systemd/linger")).unwrap();
        std::fs::write(root.join("var/lib/systemd/linger/bob"), "").unwrap();
        sync(&root, &root.join("system")).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&etc.join("shadow")), 0o600);
        assert_eq!(mode(&root.join(LOCKED)), 0o600);
        assert_eq!(mode(&root.join(GIVEN)), 0o600);
        assert!(std::fs::read_to_string(etc.join("shadow")).unwrap().contains("bob:!$6$b:1:::::1:"));
        assert!(!root.join("var/lib/systemd/linger/bob").exists(), "bob's services stay off once he's locked out");
        assert!(std::fs::read_dir(&etc).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains(".tmp.")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
