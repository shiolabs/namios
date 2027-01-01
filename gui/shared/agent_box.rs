//! Where an AI agent runs (bubblewrap), whichever it is and whatever it asks for. Only what's listed
//! here is there: the computer's programs, the draft to write in, and of the home folder the styles,
//! components, fonts and icons, the agent's own program, and the folders it keeps its account and
//! conversations in. What in those says what it runs (its settings, hooks and skills) is to read
//! only, but while the person signs in: it would be run later, outside. What it writes anywhere
//! else in the home is gone with it.
//!
//! It has the network, for it is its service's program, and with it whatever listens on this
//! computer's own addresses. Every socket of a service is out of its reach: the session's and the
//! system's D-Bus, nami's daemon, the desktop, a password manager.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::ai_agents::{self, Known};
use crate::component_run::which;

/// The components skill, in there.
pub const GUIDE: &str = "/run/namios-agent/components.md";

/// Of the computer: its programs, their libraries and settings, and what `nami check` reads. Not
/// /var (the log, core dumps, databases), other disks or other people's homes.
const COMPUTER: &[&str] = &[
    "/nix/store", "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/opt", "/etc", "/sys", "/home/linuxbrew/.linuxbrew", "/nami/bin", "/nami/keys", "/nami/state",
];

/// Of those, what isn't everyone's to read, but may be the person's: system.nami.
const NOT_OF_COMPUTER: &[&str] = &["/etc/nami"];

/// Of the home, what a design is made from and drawn with. Nothing of ~/.config/nami: a component
/// and a style are checked without it.
const OF_HOME: &[&str] = &[
    ".local/share/nami/components", ".local/share/nami/plugins", ".local/share/nami/styles", ".local/share/nami/designs", ".local/share/nami/themes", ".local/share/nami/icons",
    ".local/share/fonts", ".fonts", ".config/fontconfig", ".local/share/icons", ".icons",
];

/// Folders of the home that many programs share: none is a program's own.
const SHARED: &[&str] = &[".local", ".config", ".cache", ".local/share", ".local/state", ".local/lib", ".local/bin"];

/// The agent in use, from the table or as its command.
#[derive(Clone, PartialEq, Debug)]
pub struct Agent {
    /// As user.nami has it.
    pub said: String,
    pub name: String,
    pub command: Vec<String>,
    pub package: Option<&'static str>,
    pub setup: Vec<String>,
    keeps: Vec<String>,
    /// Its own environment variables ([`Known::env`]).
    env: Vec<String>,
    fixed: Vec<String>,
}

impl Agent {
    pub fn of(said: &str) -> Option<Agent> {
        let all = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        if let Some(k) = ai_agents::known(said) {
            return Some(Agent { said: said.into(), name: k.name.into(), command: all(k.command), package: Some(k.package), setup: all(k.setup), keeps: all(k.keeps), env: all(k.env), fixed: all(k.fixed) });
        }
        let command = ai_agents::words(said)?;
        let name = ai_agents::name_of(&command).to_string();
        let keeps = ai_agents::own_folders(&name);
        // (Its settings are where programs have them.)
        let fixed = keeps.iter().filter(|k| k.starts_with(".config/")).cloned().collect();
        let env = vec![format!("{}_", name.to_ascii_uppercase().replace('-', "_")), "*_API_KEY".into()];
        Some(Agent { said: said.into(), name, command, package: None, setup: Vec::new(), env, keeps, fixed })
    }

    pub fn known(k: &Known) -> Agent {
        Agent::of(k.word).expect("a word of the table's")
    }

    pub fn program(&self) -> Option<PathBuf> {
        let p = &self.command[0];
        match p.strip_prefix("~/") {
            Some(rest) => Some(home()?.join(rest)).filter(|p| p.is_file()),
            None if p.contains('/') => Some(PathBuf::from(p)).filter(|p| p.is_file()),
            None => which(p),
        }
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute() && h.as_os_str().len() > 1)
}

pub struct Wanted<'a> {
    pub agent: &'a Agent,
    pub draft: &'a Path,
    pub home: &'a Path,
    /// For signing in: the command's words (the agent's, unless it has one for that), and its environment.
    pub signing: Option<(&'a [String], &'a [(String, String)])>,
    /// It has a terminal of its own.
    pub terminal: bool,
}

/// What's there for as long as the agent is, put away after.
pub struct Around {
    /// Its folder in $XDG_RUNTIME_DIR.
    dir: PathBuf,
    /// Made so that there is something to hold as it is.
    made: Vec<PathBuf>,
    /// Links it could have put something else in the place of.
    links: Vec<(PathBuf, PathBuf)>,
}

impl Around {
    /// The pages it wants opened to sign in.
    pub fn asked_to_open(&self) -> PathBuf {
        self.dir.join("out/open")
    }

    /// Written once the terminal's command has ended: how.
    pub fn ended(&self) -> PathBuf {
        self.dir.join("ended")
    }
}

impl Drop for Around {
    fn drop(&mut self) {
        for (at, to) in &self.links {
            if std::fs::read_link(at).ok().as_ref() != Some(to) {
                let gone = match at.symlink_metadata() {
                    Ok(m) if m.is_dir() => std::fs::remove_dir_all(at),
                    Ok(_) => std::fs::remove_file(at),
                    Err(_) => Ok(()),
                };
                let _ = gone.and_then(|_| std::os::unix::fs::symlink(to, at));
            }
        }
        // (Only what's still empty.)
        for at in self.made.iter().rev() {
            let _ = match at.symlink_metadata() {
                Ok(m) if m.is_dir() => std::fs::remove_dir(at),
                Ok(m) if m.is_file() && std::fs::read(at).is_ok_and(|t| t == empty(at).as_bytes()) => std::fs::remove_file(at),
                _ => Ok(()),
            };
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn is_file(at: &Path) -> bool {
    at.extension().is_some() && at.file_name().is_some_and(|n| n.to_string_lossy().trim_start_matches('.').contains('.'))
}

/// What a file of its kind is with nothing in it.
fn empty(at: &Path) -> &'static str {
    if at.extension().is_some_and(|e| e == "json") { "{}\n" } else { "" }
}

/// Makes what isn't there, and says what it made.
fn make(at: &Path, made: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if at.symlink_metadata().is_ok() {
        return Ok(());
    }
    if let Some(up) = at.parent() {
        if up.symlink_metadata().is_err() {
            make_folder(up, made)?;
        }
    }
    if is_file(at) {
        std::fs::OpenOptions::new().write(true).create_new(true).open(at).and_then(|mut f| std::io::Write::write_all(&mut f, empty(at).as_bytes()))?;
        made.push(at.into());
        return Ok(());
    }
    make_folder(at, made)
}

fn make_folder(at: &Path, made: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let missing: Vec<&Path> = at.ancestors().take_while(|p| p.symlink_metadata().is_err()).collect();
    for p in missing.into_iter().rev() {
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(p)?;
        made.push(p.into());
    }
    Ok(())
}

/// The sockets that are listened on, by their path (the kernel's list).
fn sockets(list: &str) -> Vec<PathBuf> {
    // (Num RefCount Protocol Flags Type St Inode Path; 10000: it accepts connections.)
    let mut all: Vec<PathBuf> = list.lines().filter_map(|l| {
        let mut parts = l.split_whitespace();
        let flags = parts.nth(3)?;
        let path = parts.nth(3)?;
        (flags == "00010000" && path.starts_with('/')).then(|| PathBuf::from(path))
    }).collect();
    all.sort();
    all.dedup();
    all
}

/// Where `at` leads, one part after the other, and the links passed on the way (for them to be in
/// the sandbox as they are here).
fn follow(at: &Path, links: &mut Vec<(PathBuf, PathBuf)>) -> std::io::Result<PathBuf> {
    let parts = |p: &Path| p.components().rev().map(|c| c.as_os_str().to_owned()).collect::<Vec<_>>();
    let (mut here, mut rest) = (PathBuf::from("/"), parts(at));
    let mut passed = 0;
    while let Some(part) = rest.pop() {
        if part == ".." {
            here.pop();
            continue;
        }
        let next = here.join(&part);
        let Ok(to) = std::fs::read_link(&next) else {
            here = next;
            continue;
        };
        passed += 1;
        if passed > 40 {
            return Err(std::io::Error::other(format!("{} leads in a circle", at.display())));
        }
        rest.extend(parts(&to));
        if !links.iter().any(|(l, _)| *l == next) {
            links.push((next, to));
        }
    }
    here.symlink_metadata().map(|_| here)
}

/// Where the links in a folder lead.
fn linked_from(folder: &Path, links: &mut Vec<(PathBuf, PathBuf)>) -> Vec<PathBuf> {
    let inside = std::fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()));
    inside.filter_map(|e| follow(&e.path(), links).ok()).collect()
}

fn of_computer(at: &Path) -> bool {
    COMPUTER.iter().any(|c| at.starts_with(c))
}

/// What a program needs of where it's installed, as little as is sure: all of `node_modules` (its
/// packages are beside it), the folder of its project or version, or its own folder. Else the file.
fn installed(program: &Path, home: &Path, keeps: &[PathBuf]) -> PathBuf {
    let own = |d: &Path| !home.starts_with(d) && !SHARED.iter().any(|s| d == home.join(s)) && !keeps.iter().any(|k| k.starts_with(d));
    // (A folder that's directly in the home can be Documents.)
    let deep = |d: &Path| own(d) && d.parent() != Some(home) && d.parent() != Some(Path::new("/"));
    let above = || program.ancestors().skip(1);
    let modules = above().filter(|d| d.ends_with("node_modules") && own(d)).last();
    let marked = || above().take_while(|d| !home.starts_with(d)).find(|d| own(d) && ["package.json", "pyproject.toml", "pyvenv.cfg"].iter().any(|m| d.join(m).is_file()));
    let version = || program.parent().filter(|d| d.ends_with("bin")).and_then(Path::parent).filter(|d| deep(d));
    modules.or_else(marked).or_else(version).or_else(|| program.parent().filter(|d| deep(d))).unwrap_or(program).into()
}

/// The program a script is run by (`#!/usr/bin/env -S node --flag`).
fn run_by(program: &Path) -> Option<PathBuf> {
    let mut start = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(program).ok()?, 512), &mut start).ok()?;
    let line = String::from_utf8_lossy(start.strip_prefix(b"#!")?.split(|b| *b == b'\n').next()?).into_owned();
    let mut words = line.split_whitespace();
    let first = words.next()?;
    if !first.ends_with("/env") {
        return Some(first.into());
    }
    which(words.find(|w| !w.starts_with('-') && !w.contains('='))?)
}

/// What programs need to know of where they run. Everything else of the person's environment
/// stays out: tokens are kept there.
const PLAIN: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LANGUAGE", "TZ", "TZDIR", "TERM", "COLORTERM", "NO_COLOR", "LOCALE_ARCHIVE", "XDG_DATA_DIRS", "XDG_CONFIG_DIRS", "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "FONTCONFIG_FILE", "FONTCONFIG_PATH", "SSL_CERT_FILE", "SSL_CERT_DIR", "NIX_SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS",
    "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "LD_LIBRARY_PATH", "NIX_LD", "NIX_LD_LIBRARY_PATH", "LIBGL_DRIVERS_PATH", "VK_ICD_FILENAMES", "VK_DRIVER_FILES", "__EGL_VENDOR_LIBRARY_DIRS", "NAMI_ROOT",
];

/// Whether a variable goes along: a plain one, or one of the agent's own.
fn kept(name: &str, own: &[String]) -> bool {
    PLAIN.contains(&name.to_ascii_uppercase().as_str()) || PLAIN.contains(&name) || name.starts_with("LC_")
        || own.iter().any(|o| o.strip_prefix('*').map_or_else(|| name.starts_with(o.as_str()), |end| name.ends_with(end)))
}

/// The command, or why it can't be run, as the person is told.
pub fn command(w: &Wanted) -> Result<(Command, Around), String> {
    let bwrap = which("bwrap").ok_or("bubblewrap isn't installed, and an agent runs only in it.")?;
    let words = match w.signing {
        Some((words, _)) => words,
        None => &w.agent.command[..],
    };
    let program = Agent { command: words.to_vec(), ..w.agent.clone() }.program().ok_or_else(|| format!("{} isn't installed.", words[0]))?;
    let failed = |e: std::io::Error| format!("The agent's sandbox couldn't be made: {e}");
    let real = |p: &Path| std::fs::canonicalize(p);
    let (home, draft) = (real(w.home).map_err(failed)?, real(w.draft).map_err(failed)?);

    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = runtime.join(format!("namios-agent-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut around = Around { dir: dir.clone(), made: Vec::new(), links: Vec::new() };
    std::os::unix::fs::DirBuilderExt::mode(std::fs::DirBuilder::new().recursive(true), 0o700).create(dir.join("out")).map_err(failed)?;
    std::fs::create_dir(dir.join("bin")).map_err(failed)?;
    std::fs::write(dir.join("components.md"), include_str!("../../../nami/src/skill/namios-components/SKILL.md")).map_err(failed)?;
    // (A page to sign in on is opened by Settings, in the person's browser.)
    std::fs::write(dir.join("bin/xdg-open"), "#!/bin/sh\nprintf '%s\\n' \"$1\" >> /run/namios-agent/out/open\n").map_err(failed)?;
    std::fs::set_permissions(dir.join("bin/xdg-open"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(failed)?;

    let mut c = Command::new(bwrap);
    c.args(["--unshare-user", "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-cgroup-try", "--die-with-parent"]);
    if !w.terminal {
        c.arg("--new-session");
    }
    let mut links = Vec::new();
    for at in COMPUTER {
        match std::fs::read_link(at) {
            Ok(to) => links.push((at.into(), to)),
            Err(_) => drop(c.args(["--ro-bind-try", at, at])),
        }
    }
    for at in NOT_OF_COMPUTER.iter().filter_map(|at| real(Path::new(at)).ok()) {
        c.arg("--tmpfs").arg(at);
    }
    c.args(["--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/var/tmp", "--tmpfs", "/run"]);
    for gpu in ["/dev/dri", "/dev/nvidia0", "/dev/nvidiactl", "/dev/nvidia-modeset", "/dev/nvidia-uvm"] {
        c.args(["--dev-bind-try", gpu, gpu]);
    }
    // (Of namiOS's own system not all: a copy of system.nami is in it.)
    for (at, parts) in [("/run/current-system", &["sw", "etc", "opengl-driver"][..]), ("/run/opengl-driver", &["."])] {
        let Ok(to) = real(Path::new(at)) else { continue };
        for part in parts.iter().map(|p| to.join(p)).filter(|p| !of_computer(p)) {
            c.arg("--ro-bind-try").args([&part, &part]);
        }
        if std::fs::read_link(at).is_ok() {
            c.arg("--symlink").arg(&to).arg(at);
        }
    }
    if let Some(names) = real(Path::new("/etc/resolv.conf")).ok().filter(|p| p.starts_with("/run")) {
        c.arg("--ro-bind").args([&names, &names]);
    }
    c.args(["--perms", "0700", "--dir"]).arg(&runtime);
    c.arg("--tmpfs").arg(&home);

    // What of the home is there, by where it really is: a second way to a folder would be a way
    // around what's read-only in it.
    let of_home = |p: &String| w.home.join(p);
    let _ = (follow(w.home, &mut links), follow(w.draft, &mut links));
    let mut reads = Vec::new();
    for h in OF_HOME {
        let Ok(at) = follow(&w.home.join(h), &mut links) else { continue };
        // (A component can be a link to the folder it's developed in. Nothing else is there for a
        // link's sake: one in a downloaded package could lead to ~/.ssh.)
        reads.extend(linked_from(&at, &mut links).into_iter().filter(|at| at.extension().is_some_and(|e| e == "nami") || crate::lang::component::FILES.iter().any(|f| at.join(f).is_file())));
        reads.push(at);
    }
    let mut keeps = Vec::new();
    for at in w.agent.keeps.iter().map(of_home) {
        make(&at, &mut around.made).map_err(failed)?;
        keeps.push(follow(&at, &mut links).map_err(failed)?);
    }
    let mut fixed = Vec::new();
    for at in w.agent.fixed.iter().map(of_home) {
        if w.signing.is_none() {
            make(&at, &mut around.made).map_err(failed)?;
            if let Ok(to) = std::fs::read_link(&at) {
                around.links.push((at.clone(), to));
            }
        }
        // (A link to nothing has nothing to hold.)
        let Ok(at) = follow(&at, &mut links) else { continue };
        fixed.extend(linked_from(&at, &mut links));
        fixed.push(at);
    }
    if w.signing.is_some() {
        fixed.retain(|at| !keeps.iter().any(|k| at.starts_with(k)));
    }
    // Programs are found by PATH, through links: a profile's.
    let path = std::env::var_os("PATH").unwrap_or_default();
    for at in std::env::split_paths(&path) {
        reads.extend(follow(&at, &mut links).ok().filter(|at| at.starts_with("/nami/profiles")));
    }
    // The agent's own, what runs it, and the files it's given (`node ~/agent/main.js`); and nami.
    let given = words[1..].iter().map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file());
    let mut programs = Vec::new();
    for at in std::iter::once(program.clone()).chain(given).chain(which("nami")) {
        let mut next = Some(at);
        for _ in 0..4 {
            let Some(at) = next.take().and_then(|at| follow(&at, &mut links).ok()) else { break };
            next = run_by(&at);
            programs.push(installed(&at, &home, &keeps));
        }
    }
    let whole = |at: &PathBuf| home.starts_with(at) || draft.starts_with(at);
    for at in [&mut reads, &mut keeps, &mut fixed, &mut programs] {
        at.retain(|at| !of_computer(at) && !whole(at));
    }
    for (at, to) in links.iter().filter(|(at, _)| !of_computer(at) && !["/run", "/proc", "/dev"].iter().any(|d| at.starts_with(d))) {
        c.arg("--symlink").args([to, at]);
    }
    // (In this order: what's to read only lies in what's to write in.)
    for (how, all) in [("--ro-bind", &reads), ("--bind", &keeps), ("--ro-bind", &programs), ("--ro-bind", &fixed), ("--bind", &vec![draft.clone()])] {
        for at in all {
            c.arg(how).args([at, at]);
        }
    }
    let there = |at: &Path| of_computer(at) || [&reads, &keeps, &programs, &fixed].into_iter().flatten().any(|d| at.starts_with(d)) || at.starts_with(&draft);
    for at in sockets(&std::fs::read_to_string("/proc/net/unix").unwrap_or_default()).iter().filter_map(|at| real(at).ok()).filter(|at| there(at)) {
        c.args(["--ro-bind-try", "/dev/null"]).arg(&at);
    }
    c.arg("--ro-bind").arg(&dir).arg("/run/namios-agent").arg("--bind").arg(dir.join("out")).arg("/run/namios-agent/out");

    // (Said to bubblewrap: a terminal has an environment of its own.)
    // (A test gives its agent more, but the real ones are started as they will be.)
    if cfg!(test) && std::env::var_os("NAMI_TEST_AGENTS").is_none() {
        std::env::vars_os().filter(|(k, _)| !kept(&k.to_string_lossy(), &w.agent.env)).for_each(|(k, _)| drop(c.arg("--unsetenv").arg(k)));
    } else {
        c.arg("--clearenv");
        std::env::vars_os().filter(|(k, _)| kept(&k.to_string_lossy(), &w.agent.env)).for_each(|(k, v)| drop(c.arg("--setenv").arg(k).arg(v)));
    }
    let all = std::iter::once(PathBuf::from("/run/namios-agent/bin")).chain(std::env::split_paths(&path)).chain(["/run/current-system/sw/bin".into()]);
    c.args(["--setenv", "PATH"]).arg(std::env::join_paths(all).map_err(|e| e.to_string())?).args(["--setenv", "HOME"]).arg(w.home).args(["--setenv", "XDG_RUNTIME_DIR"]).arg(&runtime);
    c.args(["--setenv", "BROWSER", "/run/namios-agent/bin/xdg-open", "--setenv", "NAMI_NONINTERACTIVE", "1", "--setenv", "NAMI_AGENT"]).arg(if w.agent.package.is_some() { &w.agent.said } else { &w.agent.name });
    for (k, v) in w.signing.into_iter().flat_map(|(_, env)| env) {
        c.args(["--setenv", k, v]);
    }
    c.arg("--chdir").arg(&draft).arg("--").arg(program).args(&words[1..]);
    c.current_dir("/");
    if !w.terminal {
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        // SAFETY: plain calls between fork and exec.
        unsafe { std::os::unix::process::CommandExt::pre_exec(&mut c, apart) };
    }
    Ok((c, around))
}

/// For a terminal to run: the command, then how it ended, where [`Around::ended`] has it.
pub fn told(command: &Command, around: &Around) -> Vec<std::ffi::OsString> {
    let mut all: Vec<std::ffi::OsString> = ["sh", "-c", r#""$@"; echo $? > "$0""#].map(Into::into).to_vec();
    all.push(around.ended().into());
    all.push(command.get_program().into());
    all.extend(command.get_args().map(Into::into));
    all
}

/// Sockets without a path (`@/tmp/.X11-unix/X0`) are the network's, which it shares: Landlock keeps
/// them from it. Nothing of a file's is asked of Landlock, for bubblewrap to mount after it.
fn apart() -> std::io::Result<()> {
    const ABSTRACT_SOCKETS: u64 = 1;
    let wants: [u64; 3] = [0, 0, ABSTRACT_SOCKETS];
    // SAFETY: calls of the kernel's with memory that outlives them.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fd = libc::syscall(libc::SYS_landlock_create_ruleset, wants.as_ptr(), std::mem::size_of_val(&wants), 0);
        if fd < 0 || libc::syscall(libc::SYS_landlock_restrict_self, fd, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        libc::close(fd as i32);
    }
    Ok(())
}

/// The first page it wants opened, if it's one to open: a web page, encrypted.
pub fn page(asked: &str) -> Option<&str> {
    asked.lines().map(str::trim).find(|l| l.starts_with("https://") && l.len() < 8192 && !l.contains(|c: char| c.is_control() || c.is_whitespace()))
}

#[cfg(test)]
#[path = "agent_box_tests.rs"]
mod tests;
