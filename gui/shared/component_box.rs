//! A package's function for a component, in a sandbox of its own (bubblewrap): its folder to read,
//! the component's data folder as its home, and nothing else of the computer. No network, no files
//! of the person's but those it's given (`files`), and of programs a small set and those its
//! `access` names. What's given to it are arguments, never text for a shell.
//!
//! A command it names can do all that command can: what `reaches` lets it at is what the person
//! is told and allows (`component_files::command_can`). One that speaks to a service has the system's
//! D-Bus through xdg-dbus-proxy, which passes on that service alone; without the proxy it isn't run.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::lang::component::program::Function;

/// What every script has.
const TOOLS: &[&str] = &["sh", "awk", "basename", "cat", "cut", "date", "dirname", "du", "env", "expr", "find", "grep", "head", "ls", "mkdir", "mv", "paste", "rm", "sed", "seq", "sleep", "sort", "stat", "tail", "tee", "touch", "tr", "uniq", "wc", "xargs"];

/// Something of the computer's that a command needs to do what it's for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reach {
    /// A file or a socket, `$XDG_RUNTIME_DIR` being the person's.
    Path(&'static str),
    /// A service on the system's D-Bus, all of it: xdg-dbus-proxy's --talk.
    Service(&'static str),
    /// One call of a service: its --call.
    Call(&'static str),
}

pub fn reaches(command: &str) -> &'static [Reach] {
    use Reach::*;
    match command {
        "nmcli" => &[Service("org.freedesktop.NetworkManager")],
        "bluetoothctl" => &[Service("org.bluez")],
        "resolvectl" => &[Service("org.freedesktop.resolve1")],
        // (The folder: systemctl looks whether systemd is running by it.)
        "systemctl" => &[Path("/run/systemd/system"), Service("org.freedesktop.systemd1")],
        "journalctl" => &[Path("/etc/machine-id"), Path("/var/log/journal"), Path("/run/log/journal")],
        "loginctl" => &[Service("org.freedesktop.login1")],
        "timedatectl" => &[Service("org.freedesktop.timedate1")],
        "hostnamectl" => &[Service("org.freedesktop.hostname1")],
        "upower" => &[Service("org.freedesktop.UPower")],
        "powerprofilesctl" => &[Service("net.hadess.PowerProfiles"), Service("org.freedesktop.UPower.PowerProfiles")],
        "udisksctl" => &[Service("org.freedesktop.UDisks2")],
        // (login1 can also shut down: only this one call of it.)
        "brightnessctl" => &[Path("/sys"), Call("org.freedesktop.login1=org.freedesktop.login1.Session.SetBrightness@/org/freedesktop/login1/session/*")],
        "sensors" => &[Path("/sys")],
        "wpctl" | "pw-cli" | "pw-dump" => &[Path("$XDG_RUNTIME_DIR/pipewire-0")],
        "pactl" => &[Path("$XDG_RUNTIME_DIR/pulse/native")],
        // (To read: its state, and the pipe that takes stop and cancel.)
        "dictate" => &[Path("$XDG_RUNTIME_DIR/nami-dictation")],
        // (The state of its download, and the pipe to its service. Not the network.)
        "dictation-model" => &[Path("$XDG_RUNTIME_DIR/nami-dictation-model")],
        _ => &[],
    }
}

const BUS: &str = "/run/dbus/system_bus_socket";

/// The system's D-Bus with only `rules` let through, for as long as this is held.
struct Bus {
    socket: PathBuf,
    /// The proxy ends when this does.
    _open: std::fs::File,
    child: std::process::Child,
}

impl Bus {
    fn start(rules: &[String], bus: &Path) -> Result<Bus, String> {
        use std::io::Read;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::process::CommandExt;
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let failed = |e: std::io::Error| format!("The system's D-Bus couldn't be limited: {e}");
        let proxy = crate::component_run::which("xdg-dbus-proxy").ok_or("xdg-dbus-proxy isn't installed, and a component reaches a system service only through it.")?;
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir).join("nami-components");
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let socket = dir.join(format!("bus-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = std::fs::remove_file(&socket);
        let mut fds = [0i32; 2];
        // SAFETY: a pipe into two ints of ours; each end is then owned by a File.
        let (mut ours, theirs) = unsafe {
            if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
                return Err(failed(std::io::Error::last_os_error()));
            }
            (std::fs::File::from_raw_fd(fds[0]), std::fs::File::from_raw_fd(fds[1]))
        };
        let fd = theirs.as_raw_fd();
        let mut c = Command::new(proxy);
        c.env_clear().arg(format!("--fd={fd}")).arg(format!("unix:path={}", bus.display())).arg(&socket).arg("--filter").args(rules);
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // SAFETY: a plain call between fork and exec: its end of the pipe stays open for it.
        unsafe {
            c.pre_exec(move || {
                libc::fcntl(fd, libc::F_SETFD, 0);
                Ok(())
            });
        }
        let child = c.spawn().map_err(failed)?;
        drop(theirs);
        let mut out = Bus { socket, _open: ours.try_clone().map_err(failed)?, child };
        // A byte once it listens; nothing if it ended.
        if ours.read(&mut [0u8; 1]).map_err(failed)? != 1 {
            let _ = out.child.wait();
            return Err("The system's D-Bus couldn't be limited, so it isn't given.".into());
        }
        Ok(out)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// The command, and what has to be there as it runs.
pub struct Ready {
    pub command: Command,
    _bus: Option<Bus>,
}

/// Where a person's own files are; the rest is the computer's, or the sandbox's own.
fn is_theirs(path: &Path) -> bool {
    ["/home", "/mnt", "/media", "/run/media", "/srv", "/root", "/var/home"].iter().any(|d| path.starts_with(d) && path != Path::new(d)) || std::env::var_os("HOME").is_some_and(|h| h.len() > 1 && path.starts_with(h))
}

pub struct Asked<'a> {
    /// The component's folder.
    pub component: &'a Path,
    /// The component's data folder.
    pub data: &'a Path,
    pub function: &'a Function,
    pub args: &'a [String],
    /// A trial's: programs that stand in for the ones it names, and a folder for ~.
    pub stand_ins: Option<&'a Path>,
    pub home: &'a Path,
    /// The system's D-Bus, if not where it always is (the tests').
    pub bus: Option<&'a Path>,
}

/// The command, or why it can't be run, as the person is told.
pub fn command(a: &Asked) -> Result<Ready, String> {
    let bwrap = crate::component_run::which("bwrap").ok_or("bubblewrap isn't installed, and a component's functions run only in it.")?;
    let component = std::fs::canonicalize(a.component).map_err(|e| format!("The component's folder can't be read: {e}"))?;
    // (A folder or a program that leads out of the component isn't its.)
    let folder = std::fs::canonicalize(component.join(&a.function.folder)).ok().filter(|f| f.starts_with(&component)).ok_or("The package's folder isn't in the component's.")?;
    let program = a.function.run.first().map(String::as_str).unwrap_or_default();
    std::fs::canonicalize(folder.join(program)).ok().filter(|f| f.starts_with(&folder) && f.is_file()).ok_or(format!("{program} isn't in the package's folder."))?;
    std::fs::create_dir_all(a.data).map_err(|e| format!("The component's data folder can't be made: {e}"))?;

    let mut args = Vec::new();
    let mut c = Command::new(bwrap);
    c.args(["--unshare-all", "--die-with-parent", "--new-session", "--clearenv", "--hostname", "component", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    for (value, (name, _)) in a.args.iter().zip(&a.function.takes) {
        if !a.function.files.contains(name) {
            args.push(value.clone());
            continue;
        }
        let path = match value.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => a.home.join(rest.trim_start_matches('/')),
            _ => PathBuf::from(value),
        };
        let path = std::fs::canonicalize(&path).map_err(|_| format!("{value} isn't there."))?;
        if !path.is_absolute() || !(is_theirs(&path) || path.starts_with(a.home)) {
            return Err(format!("{value} isn't a folder of yours, so a component can't read it."));
        }
        c.arg("--ro-bind").args([&path, &path]);
        args.push(path.display().to_string());
    }
    c.args(["--ro-bind-try", "/nix/store", "/nix/store", "--ro-bind-try", "/etc/localtime", "/etc/localtime"]);
    let named = a.function.commands.iter().map(|n| (n.as_str(), true)).chain(TOOLS.iter().map(|n| (*n, false)));
    let mut elsewhere = false;
    let mut had = std::collections::HashSet::new();
    let mut rules = Vec::new();
    for (name, needed) in named.filter(|(n, _)| had.insert(n.to_string())).collect::<Vec<_>>() {
        let stands = a.stand_ins.map(|d| d.join(name)).filter(|f| f.is_file());
        if let Some(f) = stands {
            c.arg("--ro-bind").arg(f).arg(format!("/bin/{name}"));
            continue;
        }
        match crate::component_run::which(name).and_then(|p| std::fs::canonicalize(p).ok()) {
            Some(p) => {
                elsewhere |= !p.starts_with("/nix/store");
                c.arg("--symlink").arg(&p).arg(format!("/bin/{name}"));
                if needed && a.stand_ins.is_none() {
                    for one in reaches(name) {
                        match one {
                            Reach::Path(at) => {
                                let at = at.replace("$XDG_RUNTIME_DIR", &std::env::var("XDG_RUNTIME_DIR").unwrap_or_default());
                                c.args(["--ro-bind-try", &at, &at]);
                            }
                            Reach::Service(s) => rules.push(format!("--talk={s}")),
                            Reach::Call(s) => rules.push(format!("--call={s}")),
                        }
                    }
                }
            }
            None if needed => return Err(format!("{name} isn't installed.")),
            None => {}
        }
    }
    let bus = if rules.is_empty() { None } else { Some(Bus::start(&rules, a.bus.unwrap_or(Path::new(BUS)))?) };
    if let Some(b) = &bus {
        c.arg("--bind").arg(&b.socket).arg(BUS);
    }
    if elsewhere {
        c.args(["--ro-bind-try", "/usr", "/usr", "--ro-bind-try", "/lib", "/lib", "--ro-bind-try", "/lib64", "/lib64"]);
    } else {
        c.args(["--symlink", "/bin/env", "/usr/bin/env"]);
    }
    c.arg("--ro-bind").arg(&folder).arg("/package").arg("--bind").arg(a.data).arg("/data");
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    for (k, v) in [("PATH", "/bin"), ("HOME", "/data"), ("LC_ALL", "C.UTF-8"), ("XDG_RUNTIME_DIR", &*runtime)] {
        c.args(["--setenv", k, v]);
    }
    c.args(["--chdir", "/package", "--"]).arg(format!("/package/{}", program.trim_start_matches("./")));
    c.args(&a.function.run[1..]).args(args);
    // SAFETY: plain calls between fork and exec.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
            for (what, most) in [(libc::RLIMIT_AS, 1 << 30), (libc::RLIMIT_CPU, 30), (libc::RLIMIT_FSIZE, 64 << 20), (libc::RLIMIT_CORE, 0)] {
                libc::setrlimit(what, &libc::rlimit { rlim_cur: most, rlim_max: most });
            }
            Ok(())
        });
    }
    Ok(Ready { command: c, _bus: bus })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a script says in the sandbox, and how it ended.
    fn said(script: &str, commands: &[&str], files: &[&str], args: &[&str], stand_in: Option<(&str, &str)>) -> (String, bool) {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("nami-component-box-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let write = |at: &str, text: &str| {
            let at = dir.join(at);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, text).unwrap();
            std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        write("component/functions/x/go", &format!("#!/bin/sh\n{script}\n"));
        write("home/Pictures/one", "a picture");
        write("home/secret", "a secret");
        if let Some((name, text)) = stand_in {
            write(&format!("component/test/bin/{name}"), &format!("#!/bin/sh\n{text}\n"));
        }
        let function = Function { run: vec!["./go".into()], takes: (0..args.len()).map(|i| (format!("a{i}"), crate::lang::component::program::Shape::Text)).collect(), commands: commands.iter().map(|s| s.to_string()).collect(), files: files.iter().map(|s| s.to_string()).collect(), folder: "./functions/x".into(), ..Default::default() };
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let stands = dir.join("component/test/bin");
        let c = command(&Asked { component: &dir.join("component"), data: &dir.join("data"), function: &function, args: &args, stand_ins: stand_in.map(|_| &*stands), home: &dir.join("home"), bus: None });
        let out = match c {
            Err(why) => (why, false),
            Ok(mut c) => crate::bounded::output(&mut c.command, std::time::Duration::from_secs(20)).map(|o| (format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), o.status.success())).unwrap(),
        };
        std::fs::remove_dir_all(&dir).unwrap();
        out
    }

    #[test]
    fn a_function_has_its_folder_its_data_and_what_its_given() {
        if crate::component_run::which("bwrap").is_none() { return }
        // Its own folder is only read, its data kept.
        assert_eq!(said("ls /package; echo x > \"$HOME/kept\" && cat /data/kept; echo y 2>/dev/null > /package/new || echo no", &[], &[], &[], None).0, "go\nx\nno\n");
        // Nothing of the person's, no network, and no other process.
        let (out, _) = said("ls /home /root /etc /run 2>/dev/null; cat /etc/passwd 2>/dev/null; ls /proc | grep -c '^[0-9]'; cat /proc/net/dev | grep -c :", &[], &[], &[], None);
        let mut lines = out.lines();
        assert!(!out.contains("root:") && lines.any(|l| l.parse::<u32>().is_ok_and(|n| n < 10)), "{out}");
        assert!(out.lines().last() == Some("1"), "only its own loopback: {out}");
        // The folder it's given, and not what's beside it.
        let (out, _) = said("cat \"$1/one\"; cat \"$1/../secret\" 2>/dev/null || echo no", &[], &["a0"], &["~/Pictures"], None);
        assert_eq!(out, "a pictureno\n");
        assert!(said("true", &[], &["a0"], &["/etc"], None).0.contains("isn't a folder of yours"));
        assert!(said("true", &[], &["a0"], &["~/nothing"], None).0.contains("isn't there"));
    }

    #[test]
    fn what_its_given_is_never_a_shells() {
        if crate::component_run::which("bwrap").is_none() { return }
        let (out, _) = said("printf '%s\\n' \"$#\" \"$1\" \"$2\"", &[], &[], &["$(id); `id`", "--help' \"x"], None);
        assert_eq!(out, "2\n$(id); `id`\n--help' \"x\n");
    }

    #[test]
    fn a_command_is_there_when_its_named() {
        if crate::component_run::which("bwrap").is_none() { return }
        assert!(said("command -v nmcli || echo none", &[], &[], &[], None).0.contains("none"));
        assert!(said("ls /run/dbus 2>&1", &["busctl"], &[], &[], Some(("busctl", "true"))).0.contains("No such file"), "no bus for one that isn't known");
        assert!(said("true", &["not-a-command"], &[], &[], None).0.contains("not-a-command isn't installed."));
        assert_eq!(said("nmcli a 'b c'", &["nmcli"], &[], &[], Some(("nmcli", "echo stands in: $2"))).0, "stands in: b c\n");
    }

    /// On a computer with systemd, asked for nothing but a list: `cargo test -- --ignored systemctl`.
    #[test]
    #[ignore]
    fn systemctl_answers_through_the_proxy() {
        let said = said("systemctl list-units --type=service --plain --no-legend --no-pager | head -1; loginctl --no-legend 2>&1 | head -1", &["systemctl"], &[], &[], None);
        assert!(said.0.contains(".service"), "{said:?}");
    }

    struct Ends(std::process::Child);
    impl Drop for Ends {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// With nmcli named, NetworkManager answers and login1, on the same bus, can't be reached. The bus
    /// is one of the test's own, with a program in each service's place.
    #[test]
    fn one_service_is_let_through_and_no_other() {
        let which = crate::component_run::which;
        let (Some(daemon), Some(tool), Some(send), Some(_), Some(_)) = (which("dbus-daemon"), which("dbus-test-tool"), which("dbus-send"), which("bwrap"), which("xdg-dbus-proxy")) else {
            eprintln!("not looked at: dbus-daemon, dbus-test-tool, dbus-send, bwrap and xdg-dbus-proxy are needed");
            return;
        };
        let dir = std::env::temp_dir().join(format!("nami-component-bus-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("component/x")).unwrap();
        let bus = dir.join("bus");
        let conf = dir.join("bus.conf");
        std::fs::write(&conf, format!("<busconfig><type>system</type><listen>unix:path={}</listen><auth>EXTERNAL</auth><policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/><allow user=\"*\"/></policy></busconfig>", bus.display())).unwrap();
        let quiet = |c: &mut Command| Ends(c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
        let _daemon = quiet(Command::new(daemon).arg("--nofork").arg("--config-file").arg(&conf));
        let there = |what: &dyn Fn() -> bool| assert!((0..100).any(|_| what() || { std::thread::sleep(std::time::Duration::from_millis(50)); false }));
        there(&|| bus.exists());
        let address = format!("unix:path={}", bus.display());
        let _services: Vec<Ends> = ["org.freedesktop.NetworkManager", "org.freedesktop.login1"].iter().map(|n| quiet(Command::new(&tool).env("DBUS_SESSION_BUS_ADDRESS", &address).args(["echo", "--session", &format!("--name={n}")]))).collect();
        // Straight on the bus both answer.
        let ask = |to: &str| format!("--dest={to} --print-reply /org/x org.example.Any");
        for n in ["org.freedesktop.NetworkManager", "org.freedesktop.login1"] {
            there(&|| Command::new(&send).arg(format!("--bus={address}")).args(ask(n).split(' ')).output().unwrap().status.success());
        }
        let send = std::fs::canonicalize(send).unwrap();
        let script = format!("#!/bin/sh\nfor to in org.freedesktop.NetworkManager org.freedesktop.login1; do\n{} --system --dest=$to --print-reply /org/x org.example.Any >/data/out 2>&1 && echo \"$to answers\" || cat /data/out\ndone\n", send.display());
        let go = dir.join("component/x/go");
        std::fs::write(&go, script).unwrap();
        std::fs::set_permissions(&go, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let run = |commands: &[&str]| {
            let function = Function { run: vec!["./go".into()], commands: commands.iter().map(|c| c.to_string()).collect(), folder: "./x".into(), ..Default::default() };
            let mut ready = command(&Asked { component: &dir.join("component"), data: &dir.join("data"), function: &function, args: &[], stand_ins: None, home: &dir, bus: Some(&bus) }).unwrap();
            String::from_utf8(crate::bounded::output(&mut ready.command, std::time::Duration::from_secs(20)).unwrap().stdout).unwrap()
        };
        if which("nmcli").is_some() {
            let said = run(&["nmcli"]);
            assert!(said.starts_with("org.freedesktop.NetworkManager answers\n") && said.contains("Error org.freedesktop.DBus.Error.") && !said.contains("login1 answers"), "{said}");
        }
        let said = run(&[]);
        assert!(!said.contains("answers") && said.contains("Failed to connect") || said.contains("Failed to open connection"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
