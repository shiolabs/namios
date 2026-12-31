//! systemd's units: nami's own, the file's services, the packages', parental controls.

use super::*;

const PARENTAL_UNIT: &str = "nami-parental-controls.service";

/// None when started through another program (env, sh): a path can't single it out.
pub(super) fn exec_program(exec: &str) -> Option<String> {
    let first = exec.trim().split_whitespace().next()?.trim_matches('"');
    let base = first.rsplit('/').next().unwrap_or(first);
    let ok = !first.is_empty() && !first.contains(['\'', '%', '=']) && !["env", "sh", "bash", "flatpak"].contains(&base);
    ok.then(|| first.to_string())
}

/// Same as install.sh's: most of the memory but never all (builds run in it).
/// The store read-only from the start on (store_lock.rs).
pub(super) fn store_unit(nami: &str) -> String {
    format!("[Unit]\nDescription=The program store, read-only for everyone but nami\nDefaultDependencies=no\nRequiresMountsFor=/nix/store\nBefore=sysinit.target nami-daemon.service\n[Service]\nType=oneshot\nRemainAfterExit=true\nExecStart={nami} store-lock\nExecStop={nami} store-lock --off\n[Install]\nWantedBy=sysinit.target\n")
}

pub(super) fn daemon_unit(nami: &str) -> String {
    format!("[Unit]\nDescription=nami daemon (store access for people without root)\n[Service]\nExecStart={nami} daemon\nRestart=on-failure\nPrivateTmp=true\nMemoryMax=80%\n[Install]\nWantedBy=multi-user.target\n")
}

/// `name` like `nami-update.timer`, `user/x.socket` or `x.service.d/y.conf`; kept off by
/// `without:` or `updates: manual`.
pub(super) fn is_masked(name: &str, mask: &[String]) -> bool {
    let unit = name.strip_prefix("user/").unwrap_or(name);
    mask.iter().any(|m| m == unit)
}

/// A unit or drop-in among the computer's units; with `user/`, among each person's.
pub(super) fn unit_place(name: &str) -> Result<String> {
    let (dir, unit) = match name.strip_prefix("user/") {
        Some(u) => ("units/user", u),
        None => ("units/system", name),
    };
    let kinds = [".service", ".socket", ".timer", ".path", ".target", ".mount", ".slice"];
    let ok = match unit.split_once('/') {
        None => kinds.iter().any(|k| unit.ends_with(k)),
        Some((u, file)) => kinds.iter().any(|k| u.strip_suffix(".d").is_some_and(|u| u.ends_with(k))) && file.ends_with(".conf") && !file.contains('/'),
    };
    ensure!(ok, "os.units: {name}: a unit's name, like avahi-daemon.service, or a drop-in, like gdm.service.d/nami.conf (user/ before either: each person's)");
    Ok(format!("{dir}/{unit}"))
}

impl Writer<'_> {
    /// nami's own, the file's services, then every package's.
    pub(super) fn units(&self, spec: &Spec) -> Result<()> {
        let systemd = self.pkg("systemd")?;
        let util = self.pkg("util-linux.bin")?;
        let shadow = self.pkg("shadow")?;
        let graphical = !spec.desktops.is_empty();
        let s = "units/system";
        let u = "units/user";
        self.link(&format!("{s}/default.target"), if graphical { "graphical.target" } else { "multi-user.target" })?;
        self.link(&format!("{s}/dbus.service"), "dbus-broker.service")?;
        self.link(&format!("{u}/dbus.service"), "dbus-broker.service")?;
        self.link(&format!("{s}/systemd-firstboot.service"), "/dev/null")?;
        // hwdb is compiled into the system; an update would leave a stale copy in /etc.
        self.link(&format!("{s}/systemd-hwdb-update.service"), "/dev/null")?;
        for name in &spec.mask {
            self.link(&format!("{s}/{name}"), "/dev/null")?;
            self.link(&format!("{u}/{name}"), "/dev/null")?;
        }
        // Linked before the packages' Alias= names so the chosen one wins.
        if let Some(dm) = spec.login_screen.as_ref().filter(|_| graphical) {
            ensure!(!dm.is_empty() && !dm.contains('/') && !dm.contains('.'), "os.login-screen: {dm:?}: a display manager's name, like gdm or greetd");
            self.link(&format!("{s}/display-manager.service"), &format!("{dm}.service"))?;
        }
        // Writing a masked unit would follow the mask link and make /dev/null read-only.
        for (name, text) in spec.units.iter().filter(|(n, _)| !is_masked(n, &spec.mask)) {
            self.put(&unit_place(name)?, 0o444, text)?;
        }
        for g in ["getty@.service", "serial-getty@.service"] {
            let baud = if g.starts_with("serial") { "--keep-baud 115200,57600,38400,9600 " } else { "" };
            self.put(&format!("{s}/{g}.d/nami.conf"), 0o444, format!("[Service]\nExecStart=\nExecStart=-{util}/bin/agetty --login-program {shadow}/bin/login --noreset --noclear {baud}- $TERM\n"))?;
        }
        self.put(&format!("{s}/nscd.service"), 0o444, format!("[Unit]\nDescription=Name Service Cache Daemon (nsncd)\nBefore=nss-lookup.target nss-user-lookup.target\nWants=nss-lookup.target nss-user-lookup.target\n[Service]\nType=notify\nExecStart={}/bin/nsncd\nEnvironment=LD_LIBRARY_PATH={}\nRuntimeDirectory=nscd\nRuntimeDirectoryPreserve=yes\nRestart=always\n[Install]\nWantedBy=multi-user.target\n", self.pkg("nsncd")?, self.nss_path()?))?;
        let nami = "/nami/bin/nami";
        self.put(&format!("{s}/nami-daemon.service"), 0o444, daemon_unit(nami))?;
        self.put(&format!("{s}/nami-store.service"), 0o444, store_unit(nami))?;
        self.put(&format!("{u}/nami-first-login.service"), 0o444, format!("[Unit]\nDescription=your nami setup: your user.nami in the folder the computer was made from\nConditionUser=!@system\nConditionPathExists=!%h/user.nami\nConditionPathExists=!%h/.config/nami/user.nami\n[Service]\nType=oneshot\nTimeoutStartSec=2h\nExecStart={}/first-login\n[Install]\nWantedBy=default.target\n", self.sys))?;
        let wants: Vec<(&str, Vec<&str>)> = vec![
            ("units/system/multi-user.target.wants", vec!["nscd.service", "dbus-broker.service", "nami-daemon.service", "systemd-resolved.service", "systemd-timesyncd.service"]),
            ("units/system/getty.target.wants", vec!["getty@tty1.service", if crate::cross::arm() { "serial-getty@ttyAMA0.service" } else { "serial-getty@ttyS0.service" }]),
            ("units/system/sysinit.target.wants", vec!["systemd-repart.service", "nami-store.service"]),
            ("units/user/default.target.wants", vec!["nami-first-login.service"]),
        ];
        let entries: Vec<Entry> = self.pkgs.iter().map(|(a, p)| Entry { attr: a.clone(), name: a.clone(), paths: p.clone() }).collect();
        let mut restart: Vec<String> = Vec::new();
        if !spec.services.is_empty() {
            let state = crate::services::build(self.store, &spec.services, &entries, false, &spec.source)?;
            for rel in state.files.keys() {
                self.link(&format!("{s}/{rel}"), &format!("{}/{rel}", state.path))?;
            }
            for unit in state.units.iter().filter(|u| u.enable) {
                for dir in &unit.install {
                    self.link(&format!("{s}/{dir}/{}", unit.name), &format!("../{}", unit.files[0]))?;
                }
            }
            for unit in &state.units {
                restart.push(unit.name.clone());
                for path in &unit.restart_on {
                    self.restart_on.borrow_mut().push(Watched { path: path.clone(), on: crate::etc::OnChange { reload: Vec::new(), restart: vec![unit.name.clone()] } });
                }
            }
            self.put("extra-roots", 0o444, format!("{}\n", state.path))?;
        }
        if self.parental(spec)? {
            self.link(&format!("{s}/multi-user.target.wants/{PARENTAL_UNIT}"), &format!("../{PARENTAL_UNIT}"))?;
            restart.push(PARENTAL_UNIT.into());
        }
        // Not the login screen or D-Bus: everyone's session would go with them.
        restart.extend(spec.start.iter().cloned());
        restart.retain(|u| !u.starts_with("dbus") && spec.login_screen.as_ref().is_none_or(|dm| *u != format!("{dm}.service")));
        restart.sort();
        restart.dedup();
        self.put(RESTART, 0o444, restart.iter().map(|u| format!("{u}\n")).collect::<String>())?;
        for (dir, list) in &wants {
            for unit in list {
                let file = match unit.split_once('@') {
                    Some((b, rest)) if !rest.starts_with('.') => format!("{b}@.{}", rest.rsplit('.').next().unwrap_or("service")),
                    _ => unit.to_string(),
                };
                self.link(&format!("{dir}/{unit}"), &format!("../{file}"))?;
            }
        }
        for (kind, dest) in [("system", s), ("user", u)] {
            let mut dirs: Vec<String> = self.all().flat_map(|p| [format!("{p}/lib/systemd/{kind}"), format!("{p}/etc/systemd/{kind}"), format!("{p}/share/systemd/{kind}")]).collect();
            dirs.push(format!("{systemd}/example/systemd/{kind}"));
            for d in &dirs {
                // Only systemd's and D-Bus's .wants; other packages' would turn on things nobody asked for.
                let wants_ok = d.starts_with(systemd) || d.starts_with(self.pkg("dbus")?);
                self.link_units(d, dest, wants_ok)?;
            }
                // D-Bus starts services by their Alias= names.
            for d in &dirs {
                let Ok(entries) = std::fs::read_dir(self.phys(d)) else { continue };
                for e in entries.flatten() {
                    if !e.file_type().is_ok_and(|t| t.is_file()) {
                        continue;
                    }
                    let name = e.file_name().to_string_lossy().into_owned();
                    let text = std::fs::read_to_string(e.path()).unwrap_or_default();
                    for alias in text.lines().filter_map(|l| l.trim().strip_prefix("Alias=")).flat_map(str::split_whitespace) {
                        if !alias.contains('/') {
                            self.link(&format!("{dest}/{alias}"), &name)?;
                        }
                    }
                }
            }
        }
        // Presets only matter on a first start (no machine-id); 00 beats 90-systemd.preset, which
        // would enable coredump (failing), networkd, homed and more.
        self.put("etc/systemd/system-preset/00-nami.preset", 0o444, "disable *\n")?;
        self.put("etc/systemd/user-preset/00-nami.preset", 0o444, "disable *\n")?;
        self.link("etc/systemd/system", "../../units/system")?;
        self.link("etc/systemd/user", "../../units/user")?;
        // A service that won't stop (one stuck after a failed wake) holds a restart 20 seconds
        // at most, not 90. Units that need longer say so.
        let env = format!("[Manager]\nDefaultEnvironment=PATH=/run/wrappers/bin:{SW}/bin:{SW}/sbin\nDefaultTimeoutStopSec=20s\n");
        self.put("etc/systemd/system.conf", 0o444, &env)?;
        self.put("etc/systemd/user.conf", 0o444, &env)?;
        for d in ["sysusers.d", "tmpfiles.d", "sysctl.d", "binfmt.d", "modules-load.d"] {
            let mut srcs: Vec<String> = self.all().map(|p| format!("{p}/lib/{d}")).collect();
            srcs.push(format!("{systemd}/example/{d}"));
            for src in srcs {
                let Ok(entries) = std::fs::read_dir(self.phys(&src)) else { continue };
                let mut names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
                names.sort();
                for n in names {
                    self.link(&format!("etc/{d}/{n}"), &format!("{src}/{n}"))?;
                }
            }
        }
        Ok(())
    }

    /// Enables per [Install] (`WantedBy=`, `RequiredBy=`, `Also=`), as `systemctl enable` does.
    pub(super) fn start_units(&self, spec: &Spec) -> Result<()> {
        for (dir, names, key) in [("units/system", &spec.start, "services"), ("units/user", &spec.start_per_person, "services (per-person)")] {
            // A unit named by another's Also= may have nothing to start it.
            let mut todo: Vec<(String, bool)> = names.iter().map(|n| (n.clone(), true)).collect();
            let mut done = std::collections::HashSet::new();
            while let Some((name, listed)) = todo.pop() {
                if !done.insert(name.clone()) {
                    continue;
                }
                // An instance comes from its template.
                let file = match name.split_once('@') {
                    Some((b, rest)) if !rest.starts_with('.') => format!("{b}@.{}", rest.rsplit('.').next().unwrap_or("service")),
                    _ => name.clone(),
                };
                let Some(text) = self.unit_text(dir, &file) else {
                    // A PC's own (thermald: Intel's) on ARM, whose catalog hasn't its package.
                    if crate::cross::arm() {
                        eprintln!("leaving out {key}: {name}: no package for ARM computers has it");
                        continue;
                    }
                    bail!("{key}: {name}: none of the packages has this service");
                };
                let mut targets = Vec::new();
                for line in text.lines().map(str::trim) {
                    if let Some(v) = line.strip_prefix("WantedBy=") {
                        targets.extend(v.split_whitespace().map(|t| format!("{t}.wants")));
                    } else if let Some(v) = line.strip_prefix("RequiredBy=") {
                        targets.extend(v.split_whitespace().map(|t| format!("{t}.requires")));
                    } else if let Some(v) = line.strip_prefix("Also=") {
                        todo.extend(v.split_whitespace().map(|u| (u.to_string(), false)));
                    }
                }
                ensure!(!targets.is_empty() || !listed, "{key}: {name} doesn't say when to start (no WantedBy= in its [Install])");
                for t in targets {
                    self.link(&format!("{dir}/{t}/{name}"), &format!("../{file}"))?;
                }
            }
        }
        // A desktop's shell starts with its own compositor alone: another desktop's session reaches
        // graphical-session.target too.
        for r in spec.roles.values() {
            let service = format!("{}.service", r.shell.service);
            let by = r.compositor.unit.as_deref().unwrap_or("graphical-session.target");
            if service != by {
                ensure!(self.unit_text("units/user", &service).is_some(), "{}: provides: shell: {service}: none of the packages has this user service", r.shell.package);
                self.link(&format!("units/user/{by}.wants/{service}"), &format!("../{service}"))?;
            }
        }
        Ok(())
    }

    fn unit_text(&self, dir: &str, name: &str) -> Option<String> {
        let path = self.dir.join(dir).join(name);
        match std::fs::read_link(&path) {
            Ok(t) if t.is_absolute() => std::fs::read_to_string(self.phys(&t.to_string_lossy())).ok(),
            Ok(t) => self.unit_text(dir, &t.file_name()?.to_string_lossy()),
            Err(_) => std::fs::read_to_string(path).ok(),
        }
    }

    fn link_units(&self, src: &str, dest: &str, wants_ok: bool) -> Result<()> {
        let Ok(entries) = std::fs::read_dir(self.phys(src)) else { return Ok(()) };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("initrd") || name.starts_with("system-install") || name.starts_with("systemd-sysinstall") {
                continue;
            }
            let ty = e.file_type()?;
            let logical = format!("{src}/{name}");
            if ty.is_dir() {
                if !wants_ok {
                    continue;
                }
                let mut inner: Vec<_> = std::fs::read_dir(e.path())?.flatten().collect();
                inner.sort_by_key(|i| i.file_name());
                for i in inner {
                    let n = i.file_name().to_string_lossy().into_owned();
                    // In a .wants, links to units beside it; in a .d, the settings themselves.
                    let to = if i.file_type()?.is_symlink() { format!("../{n}") } else { format!("{src}/{name}/{n}") };
                    self.link(&format!("{dest}/{name}/{n}"), &to)?;
                }
            } else if ty.is_symlink() {
                let t = std::fs::read_link(e.path())?;
                let t = t.to_string_lossy();
                if t.starts_with('/') {
                    self.link(&format!("{dest}/{name}"), &t)?;
                } else {
                    // A relative alias stays relative.
                    self.link(&format!("{dest}/{name}"), t.rsplit('/').next().unwrap_or(&t))?;
                }
            } else {
                self.link(&format!("{dest}/{name}"), &logical)?;
            }
        }
        Ok(())
    }

    /// Given to AccountsService at every start for malcontent; others' are cleared.
    /// False without malcontent.
    fn parental(&self, spec: &Spec) -> Result<bool> {
        let has = self.pkgs.iter().any(|(a, _)| a == "malcontent" || a.starts_with("malcontent."));
        if let Some(c) = spec.people.iter().find(|p| p.child).filter(|_| !has) {
            bail!("os.users.{}: a child's limits need malcontent: list the parental-controls package (graphical-base lists it)", c.login);
        }
        if !has {
            return Ok(false);
        }
        let bash = self.pkg("bash")?;
        let busctl = format!("{}/bin/busctl", self.pkg("systemd")?);
        let mut script = format!("#!{bash}/bin/bash\n# Each person's parental controls, from system.nami, given to\n# AccountsService (malcontent's settings are kept there).\nb={busctl}\nfail=0\n");
        script += "limits() {\n  local p\n  p=$($b call org.freedesktop.Accounts /org/freedesktop/Accounts org.freedesktop.Accounts FindUserByName s \"$1\" | cut -d'\"' -f2) || { fail=1; return; }\n  shift\n  $b set-property org.freedesktop.Accounts \"$p\" com.endlessm.ParentalControls.SessionLimits DailySchedule '(uu)' \"$1\" \"$2\" &&\n  $b set-property org.freedesktop.Accounts \"$p\" com.endlessm.ParentalControls.SessionLimits LimitType u \"$3\" &&\n  $b set-property org.freedesktop.Accounts \"$p\" com.endlessm.ParentalControls.AppFilter AppFilter '(bas)' false \"$4\" \"${@:5}\" || fail=1\n}\n";
        for p in &spec.people {
            let paths = if p.child { self.app_paths(&p.login, &p.without, &spec.packages)? } else { Vec::new() };
            let (from, to, kind) = match p.hours {
                Some((f, t)) if p.child => (f, t, 1),
                _ => (0, 86400, 0),
            };
            let quoted: String = paths.iter().map(|x| format!(" '{x}'")).collect();
            script += &format!("limits {} {from} {to} {kind} {}{quoted}\n", p.login, paths.len());
        }
        script += "exit $fail\n";
        self.put("parental-controls", 0o555, script)?;
        // (Again after a failure: AccountsService can answer too late on a slow start.)
        self.put(&format!("units/system/{PARENTAL_UNIT}"), 0o444, format!("[Unit]\nDescription=Parental controls: the children's limits, from system.nami\nWants=accounts-daemon.service\nAfter=accounts-daemon.service\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart={}/parental-controls\nRestart=on-failure\nRestartSec=5\n[Install]\nWantedBy=multi-user.target\n", self.sys))?;
        Ok(true)
    }

    /// For malcontent's app filter. Apps missing from this build have nothing to keep off.
    fn app_paths(&self, login: &str, apps: &[String], listed: &[String]) -> Result<Vec<String>> {
        let mut out: Vec<String> = Vec::new();
        for app in apps {
            let Some((_, paths)) = self.pkgs.iter().find(|(a, _)| a == app) else {
                ensure!(listed.contains(app), "os.users.{login}.without: {app} isn't one of the computer's packages");
                continue;
            };
            let before = out.len();
            for p in paths {
                let Ok(entries) = std::fs::read_dir(self.phys(&format!("{p}/share/applications"))) else { continue };
                let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|e| e == "desktop")).collect();
                files.sort();
                for f in files {
                    let text = std::fs::read_to_string(&f).unwrap_or_default();
                    for exec in text.lines().filter_map(|l| l.strip_prefix("Exec=")) {
                        let Some(prog) = exec_program(exec) else { continue };
                        let found = if prog.starts_with('/') { vec![prog] } else { vec![format!("{SW}/bin/{prog}"), format!("/run/wrappers/bin/{prog}")] };
                        for x in found {
                            if !out.contains(&x) {
                                out.push(x);
                            }
                        }
                    }
                }
            }
            if out.len() == before {
                eprintln!("os.users.{login}.without: {app} has no menu entry to keep off (it isn't an app)");
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod daemon_tests {
    /// systemd's own settings for each person's processes (at most a third of the computer's)
    /// are files in a `.d`, where a `.wants` has links.
    #[test]
    fn systemds_own_settings_are_there() {
        let tmp = std::env::temp_dir().join(format!("nami-unit-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let systemd = "/nix/store/00000000000000000000000000000000-systemd-1/example/systemd/system";
        let at = tmp.join(systemd.trim_start_matches('/'));
        std::fs::create_dir_all(at.join("user-.slice.d")).unwrap();
        std::fs::create_dir_all(at.join("sysinit.target.wants")).unwrap();
        std::fs::write(at.join("user-.slice.d/10-defaults.conf"), "[Slice]\nTasksMax=33%\n").unwrap();
        std::os::unix::fs::symlink("../x.service", at.join("sysinit.target.wants/x.service")).unwrap();
        let store = crate::store::Store::open_direct_readonly(&tmp).unwrap();
        let w = super::super::Writer { store: &store, dir: tmp.join("sys"), sys: "/nami/os/system-1".into(), pkgs: Vec::new(), tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
        w.link_units(systemd, "units/system", true).unwrap();
        let to = |p: &str| std::fs::read_link(tmp.join("sys/units/system").join(p)).unwrap().display().to_string();
        assert_eq!(to("user-.slice.d/10-defaults.conf"), format!("{systemd}/user-.slice.d/10-defaults.conf"));
        assert_eq!(to("sysinit.target.wants/x.service"), "../x.service");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn the_daemon_has_its_own_tmp_and_a_memory_limit() {
        let unit = super::daemon_unit("/nami/bin/nami");
        assert!(unit.contains("ExecStart=/nami/bin/nami daemon\n"));
        assert!(unit.contains("\nPrivateTmp=true\n"));
        assert!(unit.contains("\nMemoryMax=80%\n"));
    }
}
