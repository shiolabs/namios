//! /etc, users, desktop settings, and secrets written into /run at boot.

use super::*;

/// `, cowsay hi` runs it once (nami try).
const BASH_RUN_ONCE: &str = r#"command_not_found_handle() {
  [ -x /nami/bin/nami ] && { /nami/bin/nami try --not-found -- "$@"; return; }
  echo "bash: $1: command not found" >&2; return 127
}
,() { /nami/bin/nami try "$@"; }
"#;

/// Below systemd-sysusers' range for packages.
const CHILDREN_GID: u32 = 500;

/// (id, path).
pub(super) fn schema_ids(xml: &str) -> Vec<(String, String)> {
    let attr = |tag: &str, name: &str| {
        let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[at..].split('"').next()?.to_string())
    };
    xml.split("<schema ").skip(1).filter_map(|s| {
        let tag = format!(" {}", s.split('>').next()?);
        Some((attr(&tag, "id")?, attr(&tag, "path")?))
    }).collect()
}

/// `schema:/path/` for relocatable schemas, the schema's path, else its id with / for .
pub(super) fn dconf_group(schema: &str, paths: &std::collections::HashMap<String, String>) -> String {
    let path = match schema.split_once(":/") {
        Some((_, path)) => format!("/{path}"),
        None => paths.get(schema).cloned().unwrap_or_else(|| format!("/{}/", schema.replace('.', "/"))),
    };
    path.trim_matches('/').to_string()
}

/// pam_env syntax: `${NAME}` is the login's variable, `@{HOME}` the person's own.
pub(super) fn pam_value(v: &str) -> String {
    let mut out = String::new();
    let mut rest = v;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let (name, used) = match after.strip_prefix('{') {
            Some(b) => match b.find('}') {
                Some(end) => (&b[..end], end + 2),
                None => ("", 0),
            },
            None => {
                let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
                (&after[..end], end)
            }
        };
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
            out.push_str("\\$");
            rest = after;
            continue;
        }
        let sigil = if ["HOME", "SHELL"].contains(&name) { '@' } else { '$' };
        out.push_str(&format!("{sigil}{{{name}}}"));
        rest = &after[used..];
    }
    out.push_str(rest);
    out
}

/// `*.zwc` stay out of /etc: with store dates (1970) zsh would prefer its own zshenv.zwc
/// over /etc/zshenv and source it recursively.
fn zsh_compiled(name: &str) -> bool {
    name.ends_with(".zwc") || name.ends_with("_zwc_is_used")
}

/// `nami os-secrets <system>` (root, at boot and switch): decrypts secret files into /run,
/// owner-only or their mode; stale ones are removed.
pub fn write_secrets(root: &Path, system: &Path) -> Result<()> {
    let list: Vec<SecretFile> = match std::fs::read(system.join("secrets.json")) {
        Ok(d) => serde_json::from_slice(&d).context("reading secrets.json")?,
        Err(_) => Vec::new(),
    };
    let at = |p: &str| root.join(p.trim_start_matches('/'));
    let written_list = at("/run/nami/secrets.list");
    let before: Vec<String> = std::fs::read_to_string(&written_list).unwrap_or_default().lines().map(String::from).collect();
    let mut written = Vec::new();
    let mut failed = 0;
    let keys = if list.iter().any(|s| crate::secrets::contains(&s.content)) { Some(crate::secrets::Keys::file(&crate::secrets::computer_key_at(root))) } else { None };
    let root_here = crate::profile::is_root();
    let passwd = std::fs::read_to_string(at("/etc/passwd")).unwrap_or_default();
    let group = std::fs::read_to_string(at("/etc/group")).unwrap_or_default();
    let id_of = |table: &str, name: &str| -> Option<(u32, u32)> {
        if let Ok(n) = name.parse::<u32>() {
            return Some((n, n));
        }
        table.lines().find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.first() == Some(&name)).then(|| Some((f.get(2)?.parse().ok()?, f.get(3).and_then(|g| g.parse().ok()).unwrap_or(0))))?
        })
    };
    std::fs::create_dir_all(at(SECRETS_RUN))?;
    std::fs::set_permissions(at(SECRETS_RUN), std::fs::Permissions::from_mode(0o755))?;
    for s in &list {
        let result = (|| -> Result<()> {
            let data = if crate::secrets::contains(&s.content) {
                let keys = keys.as_ref().unwrap().as_ref().map_err(|e| anyhow!("{e:#}"))?;
                crate::home::render_secret(&s.name, &keys.reveal_value(&s.content)?)?
            } else {
                crate::home::render_secret(&s.name, &s.content)?
            };
            let uid = match &s.owner {
                Some(o) => id_of(&passwd, o).ok_or_else(|| anyhow!("no user {o}"))?,
                None => (0, 0),
            };
            let gid = match &s.group {
                Some(g) => id_of(&group, g).ok_or_else(|| anyhow!("no group {g}"))?.0,
                None => uid.1,
            };
            crate::secrets::install_file_owned(&at(&s.path), &data, s.mode, root_here.then_some((uid.0, gid)))
        })();
        match result {
            Ok(()) => written.push(s.path.clone()),
            Err(e) => {
                eprintln!("nami: {}: {e:#}", s.name);
                failed += 1;
            }
        }
    }
    for old in before.iter().filter(|p| !written.contains(p)) {
        let _ = std::fs::remove_file(at(old));
    }
    std::fs::create_dir_all(at("/run/nami"))?;
    crate::store::write_atomic(&written_list, (written.join("\n") + "\n").as_bytes())?;
    ensure!(failed == 0, "{failed} file(s) with secrets couldn't be written");
    Ok(())
}

/// Run on switch when /etc/hostname changes.
const HOSTNAME_NOW: &str = r#"cat /etc/hostname > /proc/sys/kernel/hostname; ! systemctl -q is-active avahi-daemon.service || avahi-set-host-name "$(cat /etc/hostname)" 2>/dev/null || true"#;

/// Who made the system, for programs and people. One made with nami is like nami's (ID_LIKE),
/// whoever's it is.
fn os_release(d: Option<&crate::config::computer::Distribution>, generation: u64) -> String {
    let (id, name) = d.map_or(("nami", "nami"), |d| (d.id.as_str(), d.name.as_str()));
    let home = d.map_or(Some(crate::site::SERVED_FROM), |d| d.homepage.as_deref());
    let like = if id == "nami" { String::new() } else { "ID_LIKE=nami\n".into() };
    let home = home.map(|h| format!("HOME_URL=\"{h}\"\n")).unwrap_or_default();
    format!("NAME=\"{name}\"\nID={id}\n{like}PRETTY_NAME=\"{name}\"\nVERSION_ID=\"{generation}\"\n{home}")
}

/// /etc/nami-os/desktops/<session>: a role and its package to a line, and what the shell and the lock
/// screen run (namios/gui/shared/roles.rs reads it).
pub(crate) fn roles_text(r: &crate::config::computer::Roles) -> String {
    format!(
        "desktop {}\ncompositor {}\nshell {}\nshell-service {}.service\nlock-screen {}\nlock-command {}\nnotifications {}\n",
        r.package, r.compositor.package, r.shell.package, r.shell.service, r.lock_screen.package, r.lock_screen.command, r.notifications.package
    )
}

pub(crate) fn roles_file(session: &str) -> String {
    format!("etc/nami-os/desktops/{session}")
}

impl Writer<'_> {
    pub(super) fn etc(&self, spec: &Spec) -> Result<()> {
        let systemd = self.pkg("systemd")?;
        let pam = format!("{}/lib/security", self.pkg("linux-pam")?);
        let kmod = self.pkg("kmod")?;
        self.put("etc/hostname", 0o444, format!("{}\n", spec.hostname))?;
        if !spec.flat.is_empty() {
            let src = &spec.source;
            // Root's and the admins' only: it has password hashes.
            self.put(FLAT_FILE, 0o440, crate::config::flat_shown(&spec.flat, src))?;
        }
        self.put("etc/hosts", 0o444, format!("127.0.0.1 localhost\n::1 localhost\n127.0.1.1 {}\n", spec.hostname))?;
        self.put("etc/os-release", 0o444, os_release(spec.distribution.as_ref(), spec.generation))?;
        if let Some(d) = &spec.distribution {
            self.put(super::boot_menu::DISTRIBUTION_FILE, 0o444, format!("{}\n", d.name))?;
        }
        self.put("etc/shells", 0o444, format!("{SW}/bin/bash\n{SW}/bin/sh\n/bin/sh\n"))?;
        let lookup: String = spec.name_lookup.iter().map(|l| format!("{l} ")).collect();
        self.put("etc/nsswitch.conf", 0o444, format!("passwd: files systemd\ngroup: files [success=merge] systemd\nshadow: files\nhosts: files mymachines {lookup}resolve [!UNAVAIL=return] myhostname dns\nnetworks: files\nservices: files\nprotocols: files\nethers: files\nrpc: files\n"))?;
        self.put("etc/sudoers.d/.keep", 0o444, "")?;
        self.put("copy/sudoers", 0o440, "root ALL=(ALL:ALL) SETENV: ALL\n%wheel ALL=(ALL:ALL) ALL\n@includedir /etc/sudoers.d\n")?;
        self.put("etc/repart.d/50-root.conf", 0o444, "[Partition]\nType=root\nGrowFileSystem=yes\n")?;
        // Each app that watches a folder takes an instance, and the kernel allows a person 128:
        // with that many open, files stop appearing in Files and services don't start.
        // (Not 60-nami.conf: that one is system.nami's own, nami/src/import/nixos.rs.)
        self.put("etc/sysctl.d/50-namios.conf", 0o444, format!("kernel.modprobe = {kmod}/bin/modprobe\nfs.inotify.max_user_instances = 1024\n"))?;
        self.put("etc/locale.conf", 0o444, format!("LANG={}\n", spec.language))?;
        self.put("etc/vconsole.conf", 0o444, format!("KEYMAP={}\n", spec.keyboard))?;
        self.put("etc/X11/xorg.conf.d/00-keyboard.conf", 0o444, format!("Section \"InputClass\"\n  Identifier \"system-keyboard\"\n  MatchIsKeyboard \"on\"\n  Option \"XkbLayout\" \"{}\"\nEndSection\n", spec.keyboard))?;
        // The zone itself is set once, at first boot.
        self.link("etc/zoneinfo", &format!("{SW}/share/zoneinfo"))?;
        self.put("timezone", 0o444, format!("{}\n", spec.timezone))?;
        self.link("etc/ssl/certs/ca-certificates.crt", &format!("{SW}/etc/ssl/certs/ca-bundle.crt"))?;
        self.link("etc/ssl/certs/ca-bundle.crt", &format!("{SW}/etc/ssl/certs/ca-bundle.crt"))?;
        self.link("etc/pki/tls/certs/ca-bundle.crt", &format!("{SW}/etc/ssl/certs/ca-bundle.crt"))?;
        self.link("etc/resolv.conf", "/run/systemd/resolve/stub-resolv.conf")?;
        self.put("etc/tmpfiles.d/nami.conf", 0o444, "d /nami/profiles/per-user 1777 root root -\nd /var/empty 0555 root root -\nd /var/lib/AccountsService 0775 root root -\nd /var/lib/AccountsService/users 0700 root root -\nd /var/lib/AccountsService/icons 0775 root root -\n")?;
        let hwdb = self.dir.join(".hwdb");
        std::fs::create_dir_all(hwdb.join("etc/udev/hwdb.d"))?;
        for (sub, dest) in [("lib/udev/rules.d", "etc/udev/rules.d"), ("lib/udev/hwdb.d", "")] {
            let mut srcs: Vec<String> = vec![format!("{systemd}/{sub}")];
            srcs.extend(self.all().map(|p| format!("{p}/{sub}")));
            srcs.extend(self.all().map(|p| format!("{p}/etc/udev/{}", sub.rsplit('/').next().unwrap_or(""))));
            for src in srcs {
                let Ok(entries) = std::fs::read_dir(self.phys(&src)) else { continue };
                for e in entries.flatten() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if dest.is_empty() {
                        let to = hwdb.join("etc/udev/hwdb.d").join(&n);
                        if !to.exists() {
                            std::fs::copy(e.path(), to)?;
                        }
                    } else {
                        self.link(&format!("{dest}/{n}"), &format!("{src}/{n}"))?;
                    }
                }
            }
        }
        self.run("systemd", "systemd-hwdb", &["--root", &hwdb.to_string_lossy(), "update"], &[])?;
        std::fs::rename(hwdb.join("etc/udev/hwdb.bin"), self.dir.join("etc/udev/hwdb.bin"))?;
        std::fs::remove_dir_all(&hwdb)?;

        let env = self.environment(spec);
        self.put("etc/pam/environment", 0o444, env.iter().map(|(k, v)| format!("{k} DEFAULT=\"{}\"\n", pam_value(v))).collect::<String>())?;
        // For EnvironmentFile= (the login screen).
        let env_file: String = env.iter().map(|(k, v)| format!("{k}=\"{v}\"\n")).collect();
        self.put("etc/nami-os/environment", 0o444, env_file.clone())?;
        // Older config repos' packages still read tray-os/.
        self.put("etc/tray-os/environment", 0o444, env_file)?;
        let mut profile: String = env.iter().map(|(k, v)| format!("export {k}=\"{v}\"\n")).collect();
        profile += "export PATH=\"/run/wrappers/bin:$HOME/.local/state/nami/profile/bin:/nami/profiles/default/bin:/nami/bin:/run/current-system/sw/bin:/run/current-system/sw/sbin:$HOME/.local/bin\"\n";
        profile += "export XDG_DATA_DIRS=\"$HOME/.local/state/nami/profile/share:/nami/profiles/default/share:$XDG_DATA_DIRS\"\n";
        profile += "if [ -r \"$HOME/.config/nami/env.sh\" ]; then . \"$HOME/.config/nami/env.sh\"; fi\n";
        profile += "for f in /etc/profile.d/*.sh; do [ -r \"$f\" ] && . \"$f\"; done; unset f\n";
        profile += "if [ -n \"${BASH_VERSION:-}\" ] && [ -n \"${PS1:-}\" ] && [ -r /etc/bashrc ]; then . /etc/bashrc; fi\n";
        self.put("etc/profile", 0o444, profile)?;
        self.put("etc/bashrc", 0o444, format!("[ -n \"$PS1\" ] && PS1='\\u@\\h:\\w\\$ '\n{BASH_RUN_ONCE}for f in /etc/bashrc.d/*.sh; do [ -r \"$f\" ] && . \"$f\"; done; unset f\n"))?;
        self.put("etc/inputrc", 0o444, "set bell-style none\n")?;
        // bash's /etc/bashrc and zsh's /etc/zshrc read these; fish reads /etc/fish/completions.
        self.put("etc/bashrc.d/nami-completions.sh", 0o444, crate::complete::BASH)?;
        self.put("etc/zshrc.d/nami-completions.zsh", 0o444, crate::complete::ZSH)?;
        self.put("etc/fish/completions/nami.fish", 0o444, crate::complete::FISH)?;

        // PAM modules by full path.
        let unix = format!("{pam}/pam_unix.so");
        let pam_systemd = format!("{systemd}/lib/security/pam_systemd.so");
        // The keyring comes after pam_unix to take its password. `auth sufficient` (fingerprint)
        // goes before the password and out of `password` (GDM asks in its own service).
        let other_way = |l: &str| l.split_whitespace().take(2).eq(["auth", "sufficient"]);
        let extra = |kind: &str| -> String { spec.login.iter().filter(|l| l.split_whitespace().next() == Some(kind) && !other_way(l)).map(|l| format!("{l}\n")).collect() };
        let ways: String = spec.login.iter().filter(|l| other_way(l)).map(|l| format!("{l}\n")).collect();
        for l in &spec.login {
            ensure!(matches!(l.split_whitespace().next(), Some("auth" | "account" | "password" | "session")), "os.login: {l}: starts with auth, account, password or session");
        }
        let mut password = format!("auth required {unix} try_first_pass nullok\n{}", extra("auth"));
        password += &format!("account required {unix}\n{}password required {unix} sha512 shadow\n{}", extra("account"), extra("password"));
        // After pam_systemd, which sets XDG_RUNTIME_DIR.
        password += &format!("session required {unix}\nsession optional {pam}/pam_loginuid.so\nsession optional {pam}/pam_keyinit.so force revoke\nsession optional {pam_systemd}\nsession required {pam}/pam_env.so conffile=/etc/pam/environment readenv=0\n{}", extra("session"));
        let login = format!("{ways}{password}");
        let su = format!("auth sufficient {pam}/pam_rootok.so\n{ways}auth required {unix} try_first_pass\naccount required {unix}\npassword required {unix} sha512 shadow\nsession required {pam}/pam_env.so conffile=/etc/pam/environment readenv=0\nsession required {unix}\n");
        // Console: password only; a finger first would lose the password typed ahead.
        let mut services: Vec<(&str, &str)> = ["passwd", "chpasswd", "chsh", "chfn", "other"].into_iter().map(|s| (s, "login")).collect();
        services.insert(0, ("login", "password"));
        services.extend(spec.login_services.iter().map(|(s, r)| (s.as_str(), r.as_str())));
        for (svc, rules) in services {
            ensure!(!svc.is_empty() && !svc.contains('/') && svc != "systemd-user", "os.login-services: {svc:?} isn't a program's name");
            let text = match rules.trim() {
                "login" => login.clone(),
                "password" => password.clone(),
                "su" => su.clone(),
                own => format!("{own}\n"),
            };
            self.put(&format!("etc/pam.d/{svc}"), 0o444, text)?;
        }
        self.put("etc/pam.d/systemd-user", 0o444, format!("account required {unix}\nsession required {unix}\nsession optional {pam}/pam_loginuid.so\nsession optional {pam_systemd}\nsession required {pam}/pam_env.so conffile=/etc/pam/environment readenv=0\n"))?;

        // After the defaults, which would overrule them otherwise.
        let dbus = self.pkg("dbus")?;
        let read = |f: &str| std::fs::read_to_string(self.phys(&format!("{dbus}/share/dbus-1/{f}"))).with_context(|| format!("reading dbus's {f}"));
        let system = read("system.conf")?
            .replace("<include ignore_missing=\"yes\">/etc/dbus-1/system.conf</include>", "")
            .replace("<includedir>system.d</includedir>", &format!("<includedir>{dbus}/share/dbus-1/system.d</includedir>"))
            .replace("<standard_system_servicedirs/>", &format!("<servicedir>{SW}/share/dbus-1/system-services</servicedir>"))
            .replace("<includedir>/etc/dbus-1/system.d</includedir>", &format!("<includedir>{SW}/share/dbus-1/system.d</includedir>\n  <includedir>{SW}/etc/dbus-1/system.d</includedir>\n  <includedir>/etc/dbus-1/system.d</includedir>"));
        self.put("etc/dbus-1/system.conf", 0o444, system)?;
        let session = read("session.conf")?
            .replace("<include ignore_missing=\"yes\">/etc/dbus-1/session.conf</include>", "")
            // The standard folders alone: ~/.local/share (where nami links Flathub apps'
            // services) and XDG_DATA_DIRS, which has the system's (pam_env). Naming the system's
            // too read each service twice ("Ignoring duplicate name", 30 a login).
            .replace("<includedir>session.d</includedir>", &format!("<includedir>{dbus}/share/dbus-1/session.d</includedir>"));
        self.put("etc/dbus-1/session.conf", 0o444, session)?;

        // First login: /etc/nami/<login>/user.nami.
        let bash = self.pkg("bash")?;
        let core = self.pkg("coreutils")?;
        self.put("first-login", 0o555, format!(r#"#!{bash}/bin/bash
# Someone's first login: their own file in the folder the computer was made
# from (/etc/nami/<login>/user.nami), from its config repo when it has one
# (nami apply <repo> clones it), else from a copy of the folders as the
# computer has them (../../shared too), theirs to change. And nami's skill
# for their AI agents (nami skill install), which each update keeps up to date.
PATH={core}/bin
/nami/bin/nami skill install || true
repo=$(cat /etc/nami/repo 2>/dev/null)
if [ -n "$repo" ]; then
  set -- "$repo"
else
  # (Under any of its names: user.nami before .nami, tray's user.tray; and
  # /etc/tray-config: a computer that had tray.)
  f=
  for n in user.nami user.nami.yml user.nami user.tray; do [ -f "/etc/nami/$USER/$n" ] && {{ f=$n; break; }}; done
  [ -n "$f" ] || exit 0
  top=/etc/nami-config; [ -d "$top" ] || top=/etc/tray-config
  here=$(readlink -f /etc/nami) top=$(readlink -f "$top")
  mine="$HOME/.config/nami${{here#"$top"}}/$USER/$f"
  # (What they may read: the computers' own files are the admins' alone,
  # with the people's passwords in them, and each person's folder is theirs
  # and the admins'; cp leaves out what isn't theirs to read.)
  if [ ! -e "$HOME/.config/nami" ]; then
    mkdir -p "$HOME/.config" && cp -rL "$top" "$HOME/.config/nami" 2>/dev/null
    chmod -R u+w "$HOME/.config/nami"
    [ -f "$mine" ] || exit 1
  fi
  # Their file, where nami looks: a link to it in ~/.config/nami, by its name (user.nami,
  # or user.nami from before), unless they have one there by any of its names.
  have=
  for n in user.nami user.nami.yml user.nami user.tray; do [ -e "$HOME/.config/nami/$n" ] && have=1; done
  l=$f; [ "$l" != user.tray ] || l=user.nami
  [ -n "$have" ] || ln -sfn "$mine" "$HOME/.config/nami/$l"
  set -- "$mine"
fi
# Tried again while it's the network (75: it can take a while to come up),
# for up to 10 minutes; a mistake in the file is said once.
for i in $(seq 60); do
  /nami/bin/nami apply "$1"; rc=$?
  [ $rc = 75 ] || exit $rc
  sleep 10
done
exit 1
"#))?;
        Ok(())
    }

    fn environment(&self, spec: &Spec) -> Vec<(String, String)> {
        let mut env = vec![
            ("PATH".to_string(), format!("/run/wrappers/bin:{SW}/bin:{SW}/sbin")),
            // Login sessions and os.build output (/etc/nami-os/share); tray-os/share for
            // older config repos.
            ("XDG_DATA_DIRS".into(), format!("/etc/nami-os/share:/etc/tray-os/share:{SW}/share:{CUR}/sessions")),
            ("XDG_CONFIG_DIRS".into(), format!("/etc/xdg:{SW}/etc/xdg")),
            ("LOCALE_ARCHIVE".into(), format!("{SW}/lib/locale/locale-archive")),
            ("TZDIR".into(), format!("{SW}/share/zoneinfo")),
            ("SSL_CERT_FILE".into(), "/etc/ssl/certs/ca-certificates.crt".into()),
            ("NIX_SSL_CERT_FILE".into(), "/etc/ssl/certs/ca-certificates.crt".into()),
            ("TERMINFO_DIRS".into(), format!("{SW}/share/terminfo")),
            ("LANG".into(), spec.language.clone()),
            ("PAGER".into(), "less".into()),
        ];
        env.extend(spec.environment.iter().cloned());
        env
    }

    pub(super) fn users(&self, spec: &Spec) -> Result<()> {
        let nologin = format!("{SW}/bin/nologin");
        let mut passwd = vec![
            format!("root:x:0:0:root:/root:{SW}/bin/bash"),
            format!("messagebus:x:4:4:D-Bus:/run/dbus:{nologin}"),
            format!("nscd:x:5:5:nscd:/var/empty:{nologin}"),
        ];
        let system_groups: Vec<(String, u32)> = vec![("root".into(), 0), ("tty".into(), 3), ("messagebus".into(), 4), ("nscd".into(), 5), ("users".into(), 100), ("nogroup".into(), 65534)];
        for p in &spec.people {
            passwd.push(format!("{}:x:{}:100:{}:/home/{}:{SW}/bin/bash", p.login, p.uid, p.name.replace([':', '\n'], " "), p.login));
        }
        passwd.push(format!("nobody:x:65534:65534:nobody:/var/empty:{nologin}"));
        let members = |admin_only: bool| spec.people.iter().filter(|p| !admin_only || p.admin).map(|p| p.login.as_str()).collect::<Vec<_>>().join(",");
        let mut group: Vec<String> = system_groups.iter().map(|(n, g)| format!("{n}:x:{g}:")).collect();
        group.push(format!("wheel:x:{WHEEL}:{}", members(true)));
        let children: Vec<&str> = spec.people.iter().filter(|p| p.child).map(|p| p.login.as_str()).collect();
        group.push(format!("{}:x:{CHILDREN_GID}:{}", super::super::CHILDREN, children.join(",")));
        let hashes: BTreeMap<&str, &str> = spec.people.iter().map(|p| (p.login.as_str(), p.password.as_str())).collect();
        let shadow: Vec<String> = passwd.iter().map(|l| {
            let name = l.split(':').next().unwrap_or("");
            format!("{name}:{}:1::::::", hashes.get(name).copied().unwrap_or("!"))
        }).collect();
        self.put("users/passwd", 0o644, passwd.join("\n") + "\n")?;
        self.put("users/group", 0o644, group.join("\n") + "\n")?;
        self.put("users/shadow", 0o600, shadow.join("\n") + "\n")?;
        // Subordinate IDs for rootless containers: 65536 each (uid 1000: 100000 up).
        let ranges: String = spec.people.iter().map(|p| format!("{}:{}:65536\n", p.login, 100_000 + u64::from(p.uid.saturating_sub(1000)) * 65_536)).collect();
        // Like passwd (`nami os-users`), so people added later get theirs.
        self.put("users/subuid", 0o644, ranges.clone())?;
        self.put("users/subgid", 0o644, ranges)?;
        // Applied at every boot, after the packages' files. Groups must exist from the start:
        // udev rules (GROUP=) name them at boot, else the device stays root's until the next.
        let mut joins: String = spec.groups.iter().map(|(g, _)| format!("g {g} -\n")).collect();
        for p in &spec.people {
            if p.admin {
                joins += &format!("m {} wheel\n", p.login);
            }
            for (g, who) in &spec.groups {
                ensure!(matches!(who.as_str(), "everyone" | "admins"), "os.groups.{g}: {who:?}: everyone or admins");
                if who == "everyone" || p.admin {
                    joins += &format!("m {} {g}\n", p.login);
                }
            }
            for g in &p.groups {
                joins += &format!("m {} {g}\n", p.login);
            }
        }
        self.put("etc/sysusers.d/zz-nami-people.conf", 0o444, joins)?;
        // bash stays the shell in passwd, so a missing or broken shell never keeps someone out;
        // an interactive one becomes theirs.
        let shells: String = spec.people.iter().filter_map(|p| Some(format!("{})\n{};;\n", p.login, crate::home::login_switch(p.login_shell.as_deref()?)))).collect();
        if !shells.is_empty() {
            self.put("etc/bashrc.d/zz-nami-login-shell.sh", 0o444, format!("case \"$(id -un)\" in\n{shells}esac\n"))?;
        }
        // In the system, not their home: a key taken out of the file is out with the next version.
        for p in spec.people.iter().filter(|p| !p.ssh_keys.is_empty()) {
            self.put(&format!("etc/ssh/authorized_keys.d/{}", p.login), 0o444, p.ssh_keys.iter().map(|k| format!("{}\n", k.trim())).collect::<String>())?;
        }
        Ok(())
    }

    /// `org.gnome.system.proxy` is at /system/proxy/.
    fn schema_paths(&self) -> std::collections::HashMap<String, String> {
        let mut out = std::collections::HashMap::new();
        for p in self.all() {
            let mut dirs = vec![self.phys(&format!("{p}/share/glib-2.0/schemas"))];
            if let Ok(entries) = std::fs::read_dir(self.phys(&format!("{p}/share/gsettings-schemas"))) {
                dirs.extend(entries.flatten().map(|e| e.path().join("glib-2.0/schemas")));
            }
            for d in dirs {
                let Ok(files) = std::fs::read_dir(&d) else { continue };
                for f in files.flatten().filter(|f| f.file_name().to_string_lossy().ends_with(".gschema.xml")) {
                    out.extend(schema_ids(&std::fs::read_to_string(f.path()).unwrap_or_default()));
                }
            }
        }
        out
    }

    pub(super) fn desktops(&self, spec: &Spec) -> Result<()> {
        // Packages' own session files are left out of sw/.
        for d in &spec.desktops {
            let file = format!("share/wayland-sessions/{d}.desktop");
            let found = self.pkgs.iter().flat_map(|(_, p)| p.iter()).map(|p| format!("{p}/{file}")).find(|f| self.phys(f).exists());
            let found = found.ok_or_else(|| anyhow!("os.desktop: {d}: no package has its session ({file})"))?;
            self.link(&format!("sessions/wayland-sessions/{d}.desktop"), &found)?;
        }
        self.put("default-session", 0o444, format!("{}\n", spec.desktops[0]))?;
        // For Settings, and what locks the screen: which package is what in the desktop.
        for (session, r) in &spec.roles {
            self.put(&roles_file(session), 0o444, roles_text(r))?;
        }
        let mut ini = format!("[org/gnome/desktop/input-sources]\nsources=[('xkb', '{}')]\n\n", spec.keyboard);
        if let Some(settings) = spec.settings {
            let paths = self.schema_paths();
            for (schema, keys) in settings {
                ini += &format!("[{}]\n", dconf_group(schema, &paths));
                for (k, v) in keys {
                    ini += &format!("{k}={}\n", crate::settings::gvariant(v).with_context(|| format!("os.settings.{schema}.{k}"))?);
                }
                ini.push('\n');
            }
        }
        let keyfiles = self.dir.join(".dconf");
        std::fs::create_dir_all(&keyfiles)?;
        std::fs::write(keyfiles.join("00-nami"), ini)?;
        let db = |name: &str| self.dir.join(name).to_string_lossy().into_owned();
        self.run("dconf", "dconf", &["compile", &db("dconf-local"), &keyfiles.to_string_lossy()], &[])?;
        std::fs::remove_dir_all(&keyfiles)?;
        self.link("etc/dconf/db/local", &format!("{CUR}/dconf-local"))?;
        self.put("etc/dconf/profile/user", 0o444, "user-db:user\nsystem-db:local\n")?;
        Ok(())
    }

    /// Packages' /etc settings where nami writes none.
    pub(super) fn package_etc(&self) -> Result<()> {
        // nami writes these itself, or they're reached another way.
        const OWN: &[&str] = &["systemd", "dbus-1", "udev", "pam.d", "ssl", "xdg", "X11", "tmpfiles.d", "sysusers.d", "sysctl.d",
            "modules-load.d", "binfmt.d", "profile", "bashrc", "shells", "sudoers", "sudoers.d", "nsswitch.conf", "hosts",
            "os-release", "passwd", "group", "shadow", "machine-id", "fstab", "resolv.conf", "localtime", "hostname"];
        fn walk(w: &Writer, logical: &str, rel: &str) -> Result<()> {
            let Ok(entries) = std::fs::read_dir(w.phys(logical)) else { return Ok(()) };
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if zsh_compiled(&name) {
                    continue;
                }
                let (l, r) = (format!("{logical}/{name}"), format!("{rel}/{name}"));
                let Some(real) = w.resolve(&l) else { continue };
                if w.phys(&real).is_dir() {
                    walk(w, &real, &r)?;
                } else {
                    w.link(&format!("etc{r}"), &real)?;
                }
            }
            Ok(())
        }
        for p in self.all() {
            let Ok(entries) = std::fs::read_dir(self.phys(&format!("{p}/etc"))) else { continue };
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if OWN.contains(&name.as_str()) || zsh_compiled(&name) {
                    continue;
                }
                let l = format!("{p}/etc/{name}");
                let Some(real) = self.resolve(&l) else { continue };
                if self.phys(&real).is_dir() {
                    walk(self, &real, &format!("/{name}"))?;
                } else {
                    self.link(&format!("etc/{name}"), &real)?;
                }
            }
        }
        Ok(())
    }

    /// The users and groups the computer will have: its passwd and group, and what sysusers.d
    /// makes as it starts (the packages', systemd's, the file's own).
    fn accounts(&self, spec: &Spec) -> (Vec<String>, Vec<String>) {
        let names = |t: &str| t.lines().filter_map(|l| l.split(':').next()).filter(|n| !n.is_empty()).map(String::from).collect::<Vec<_>>();
        let mut users = names(&std::fs::read_to_string(self.dir.join("users/passwd")).unwrap_or_default());
        let mut groups = names(&std::fs::read_to_string(self.dir.join("users/group")).unwrap_or_default());
        users.extend(spec.people.iter().map(|p| p.login.clone()));
        groups.extend(spec.groups.iter().map(|(g, _)| g.clone()));
        let mut texts: Vec<String> = Vec::new();
        let mut dirs: Vec<PathBuf> = self.all().map(|p| self.phys(&format!("{p}/lib/sysusers.d"))).collect();
        dirs.push(self.dir.join("etc/sysusers.d"));
        if let Ok(systemd) = self.pkg("systemd") {
            dirs.push(self.phys(&format!("{systemd}/example/sysusers.d")));
        }
        for d in dirs {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                // Links into the store, read where they really are.
                let at = std::fs::read_link(e.path()).ok().filter(|l| l.is_absolute()).map(|l| self.phys(&l.to_string_lossy())).unwrap_or(e.path());
                texts.extend(std::fs::read_to_string(at).ok());
            }
        }
        for (k, v) in &spec.files {
            if k.as_str().is_some_and(|k| k.starts_with("/etc/sysusers.d/")) {
                texts.extend(v.as_str().map(String::from));
            }
        }
        for line in texts.iter().flat_map(|t| t.lines()) {
            let mut f = line.split_whitespace();
            match (f.next(), f.next()) {
                (Some("u" | "u!"), Some(n)) => {
                    users.push(n.to_string());
                    groups.push(n.to_string());
                }
                (Some("g"), Some(n)) => groups.push(n.to_string()),
                _ => {}
            }
        }
        (users, groups)
    }

    pub(super) fn own_files(&self, spec: &Spec) -> Result<()> {
        let mut at_start = Vec::new();
        let mut watched = self.restart_on.borrow().clone();
        // avahi reads the name once at start; set it live rather than restart.
        watched.push(Watched { path: "/etc/hostname".into(), on: crate::etc::OnChange { reload: vec![HOSTNAME_NOW.into()], restart: Vec::new() } });
        let mut keys = None;
        for (key, value) in &spec.files {
            let key = key.as_str().ok_or_else(|| anyhow!("files: keys must be paths"))?;
            let secret = crate::secrets::contains(value);
            if secret || key.starts_with("/run/") {
                // Secrets are sealed here, opened into /run at boot.
                let path = crate::etc::check_secret_path(key)?;
                let (owner, group) = crate::etc::owner_of(value).with_context(|| format!("files.{path}"))?;
                let (content, mode) = crate::etc::unwrap_options(value).with_context(|| format!("files.{path}"))?;
                ensure!(!matches!(&content, serde_yaml::Value::Mapping(m) if m.contains_key("source")), "files.{path}: a file in /run, or with a secret in it, is written from the system file (no source:)");
                if secret {
                    if keys.is_none() {
                        keys = Some(crate::secrets::Keys::file(&spec.secrets_key).with_context(|| format!("files.{path} has a secret, and this computer has no key to open it with"))?);
                    }
                    let opened = keys.as_ref().unwrap().reveal_value(&content).map_err(|e| {
                        let public = crate::secrets::public_of(&spec.secrets_key).unwrap_or_default();
                        anyhow!("files.{path}: this computer ({}) can't open its secret ({e:#}). Where it can be opened: `nami secret allow {} {public}`, then commit, push and apply", spec.hostname, spec.hostname)
                    })?;
                    crate::home::render_secret(&path, &opened).with_context(|| format!("files.{path}"))?;
                } else {
                    crate::home::render_secret(&path, &content).with_context(|| format!("files.{path}"))?;
                }
                let run = match path.strip_prefix("/etc/") {
                    Some(rel) => {
                        let run = format!("{SECRETS_RUN}/etc/{rel}");
                        for top in ["etc", "copy"] {
                            if self.dir.join(top).join(rel).symlink_metadata().is_ok() {
                                crate::store::remove_tree(&self.dir.join(top).join(rel))?;
                            }
                        }
                        self.link(&format!("etc/{rel}"), &run)?;
                        run
                    }
                    None => path.clone(),
                };
                let on = crate::etc::on_change_of(value).with_context(|| format!("files.{path}"))?;
                if !on.is_empty() {
                    watched.push(Watched { path: path.clone(), on });
                }
                // Root's alone with a secret; read-only in /run/nami/secrets.
                let default = if path.starts_with("/run/nami/secrets/") { 0o400 } else if secret { 0o600 } else { 0o644 };
                at_start.push(SecretFile { path: run, name: path, content, mode: mode.unwrap_or(default), owner, group });
                continue;
            }
            let path = crate::etc::check_path(key)?;
            ensure!(crate::etc::owner_of(value)? == (None, None), "files.{path}: owner: and group: are for files in /run or with a secret in them (the rest belong to root)");
            let (content, mode) = crate::etc::unwrap_options(value).with_context(|| format!("files.{path}"))?;
            let on = crate::etc::on_change_of(value).with_context(|| format!("files.{path}"))?;
            if !on.is_empty() {
                watched.push(Watched { path: path.clone(), on });
            }
            let rel = path.trim_start_matches("/etc/");
            // Copied with its own mode (sudo and ssh check it); the rest are links.
            let top = if mode.is_some_and(|m| m != 0o644) { "copy" } else { "etc" };
            let dest = self.dir.join(top).join(rel);
            if dest.symlink_metadata().is_ok() {
                crate::store::remove_tree(&dest)?;
            }
            std::fs::create_dir_all(dest.parent().unwrap())?;
            crate::home::write_entry(&dest, rel, &content, spec.base).with_context(|| format!("files.{path}"))?;
            if let Some(m) = mode {
                std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(m))?;
            }
        }
        // An owner nobody is fails here, not at the next start with the file missing.
        let (users, groups) = self.accounts(spec);
        for s in &at_start {
            let known = |name: &Option<String>, all: &[String]| name.as_ref().is_none_or(|n| n.parse::<u32>().is_ok() || all.contains(n));
            ensure!(known(&s.owner, &users), "files.{}: owner: no user {} on this computer (a person's login, or one a package's service has)", s.name, s.owner.as_deref().unwrap_or_default());
            ensure!(known(&s.group, &groups), "files.{}: group: no group {} on this computer", s.name, s.group.as_deref().unwrap_or_default());
        }
        let _ = std::fs::remove_file(self.dir.join("secrets.json"));
        self.put("secrets.json", 0o400, serde_json::to_vec_pretty(&at_start)?)?;
        let _ = std::fs::remove_file(self.dir.join(ON_CHANGE));
        self.put(ON_CHANGE, 0o444, serde_json::to_vec_pretty(&watched)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod os_release_tests {
    use super::*;
    use crate::config::computer::Distribution;

    #[test]
    fn a_system_says_whose_it_is() {
        let of = |id: &str, name: &str, homepage: Option<&str>| Distribution { id: id.into(), name: name.into(), homepage: homepage.map(String::from) };
        assert_eq!(os_release(Some(&of("nami", "namiOS", Some("https://namios.dev"))), 7), "NAME=\"namiOS\"\nID=nami\nPRETTY_NAME=\"namiOS\"\nVERSION_ID=\"7\"\nHOME_URL=\"https://namios.dev\"\n");
        assert_eq!(os_release(Some(&of("acme", "Acme OS", None)), 1), "NAME=\"Acme OS\"\nID=acme\nID_LIKE=nami\nPRETTY_NAME=\"Acme OS\"\nVERSION_ID=\"1\"\n");
        assert!(os_release(None, 1).starts_with("NAME=\"nami\"\nID=nami\n"));
    }
}
