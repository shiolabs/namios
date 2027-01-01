//! What an agent can reach, asked of one that tries (acp_agent.py), and the real ones' first words.

use super::*;
use crate::acp::{self, Ask, Fail, Prompt, Said};
use std::os::unix::net::UnixListener;
use std::sync::mpsc::channel;
use std::time::Duration;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("nami-box-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("draft")).unwrap();
        let h = Home(std::fs::canonicalize(dir).unwrap());
        for (f, t) in [(".bashrc", "mine"), (".ssh/id", "key"), (".config/nami/user.nami", "user"), (".my-agent/account.json", "old"), (".config/my-agent/settings.json", "{}")] {
            h.write(f, t);
        }
        h
    }
    fn write(&self, f: &str, text: &str) {
        let at = self.home().join(f);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    fn link(&self, f: &str, to: &str) {
        let at = self.home().join(f);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(to, at).unwrap();
    }
    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
    fn read(&self, f: &str) -> String {
        std::fs::read_to_string(self.home().join(f)).unwrap_or_else(|_| "not there".into())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// bubblewrap may not be allowed here (a container's).
fn can() -> bool {
    let ok = which("bwrap").is_some_and(|b| {
        let mut c = Command::new(b);
        c.args(["--unshare-user", "--unshare-pid", "--ro-bind", "/", "/", "--proc", "/proc", "true"]).stderr(Stdio::null());
        // SAFETY: plain calls between fork and exec.
        unsafe { std::os::unix::process::CommandExt::pre_exec(&mut c, apart) };
        c.status().is_ok_and(|s| s.success())
    });
    if !ok {
        eprintln!("skipped: no bubblewrap or no Landlock here");
    }
    ok
}

/// What an agent says it reaches (acp_agent.py's `box`).
fn reach(h: &Home, command: &str, reads: &[&str], writes: &[&str], signing: bool) -> String {
    let agent = Agent::of(command).unwrap();
    assert_eq!(agent.name, "my-agent");
    let sign: Option<(&[String], &[(String, String)])> = signing.then_some((&agent.command[..], &[][..]));
    let (mut command, around) = super::command(&Wanted { agent: &agent, draft: &h.0.join("draft"), home: &h.home(), signing: sign, terminal: false }).unwrap();
    command.env("TEST_READS", reads.join(":")).env("TEST_WRITES", writes.join(":")).env("TEST_ABSTRACT", format!("nami-test-{}", std::process::id())).env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus");
    let page = around.asked_to_open();
    let (say, hear) = channel();
    let talk = acp::start(command, h.0.join("draft"), None, around, move |s| drop(say.send(s))).unwrap();
    talk.ask(Ask::Prompt(Prompt { again: String::new(), whole: String::new() }));
    loop {
        if let Said::Ended(how) = hear.recv_timeout(Duration::from_secs(30)).unwrap() {
            how.unwrap();
            break;
        }
    }
    assert_eq!(super::page(&std::fs::read_to_string(&page).unwrap()), Some("https://example.com/sign-in"));
    drop(talk);
    assert!(!page.exists(), "its folder is put away");
    std::fs::read_to_string(h.0.join("draft/said")).unwrap()
}

#[test]
fn an_agent_reaches_its_draft_and_its_own_folders() {
    let Some(python) = which("python3").filter(|_| can()) else { return };
    let h = Home::new("reach");
    let _service = UnixListener::bind(h.home().join(".my-agent/service.sock")).unwrap();
    let _abstract = UnixListener::bind_addr(&<std::os::unix::net::SocketAddr as std::os::linux::net::SocketAddrExt>::from_abstract_name(format!("nami-test-{}", std::process::id())).unwrap()).unwrap();
    // (Named as its folders are.)
    h.link("bin/my-agent", python.to_str().unwrap());
    h.write("agent.py", include_str!("acp_agent.py"));
    let command = format!("{0}/bin/my-agent -I {0}/agent.py box", h.home().display());
    let secrets = [".bashrc", "Documents/letter", ".ssh/id", ".aws/credentials", ".config/gcloud/token", ".npmrc", "project/.env", ".codex/auth.json", ".config/nami/user.nami", ".local/share/nami/component-data/mail/token", ".local/state/nami/notifications.json"];
    let allowed = [".local/share/nami/styles/mine.nami", ".local/share/nami/themes/mine.nami", ".local/share/nami/components/clock/component.nami", ".local/share/fonts/a.ttf", ".config/fontconfig/fonts.conf", ".icons/a/index.theme"];
    for f in secrets.iter().chain(&allowed) {
        h.write(f, "here");
    }
    // A component that's developed elsewhere is there, and no other folder for a link's sake.
    h.write("src/dns/component.nami", "here");
    h.link(".local/share/nami/components/dns", "../../../../src/dns");
    h.link(".local/share/nami/components/bad", "../../../../.ssh");
    let more = [".local/share/nami/components/dns/component.nami", ".local/share/nami/components/bad/id", "/etc/nami/system.nami"];
    let reads: Vec<&str> = secrets.into_iter().chain(allowed).chain(more).collect();
    let writes = [".config/my-agent/settings.json", ".local/share/nami/styles/mine.nami", "agent.py", "src/dns/component.nami"];
    let answers = |settings: &str| {
        let all = secrets.iter().map(|f| (*f, "no")).chain(allowed.iter().map(|f| (*f, "here"))).chain([(more[0], "here"), (more[1], "no"), (more[2], "no")]);
        let all: String = all.map(|(f, a)| format!("{f}={a} ")).collect();
        format!("draft=yes home=yes {all}>.config/my-agent/settings.json={settings} >.local/share/nami/styles/mine.nami=no >agent.py=no >src/dns/component.nami=no account=yes socket=no abstract=no sessions=0 bus=none guide=--- others=True")
    };
    assert_eq!(reach(&h, &command, &reads, &writes, false), answers("no"));
    // (What it writes elsewhere in the home is gone with it, and what was made for it too.)
    assert_eq!((h.read(".my-agent/account.json"), h.read(".config/my-agent/settings.json"), h.read("new")), ("x".into(), "{}".into(), "not there".into()));
    assert!(!h.home().join(".cache").exists());
    // Signing in, it writes its settings too.
    assert_eq!(reach(&h, &command, &reads, &writes, true), answers("yes"));
    assert_eq!(h.read(".config/my-agent/settings.json"), "x");
}

#[test]
fn folders_that_are_links_hold_what_is_read_only() {
    let Some(python) = which("python3").filter(|_| can()) else { return };
    let h = Home::new("links");
    // ~/.my-agent and ~/.config are links to a folder of dotfiles, and its settings one more.
    std::fs::rename(h.home().join(".config"), h.home().join("config-before")).unwrap();
    std::fs::remove_dir_all(h.home().join(".my-agent")).unwrap();
    for (f, t) in [("dot/agent/account.json", "old"), ("dot/config/my-agent/hooks.json", "{}"), ("dot/settings.json", "{}"), ("dot/secret", "s"), ("dot/config/gcloud", "s")] {
        h.write(f, t);
    }
    h.link(".my-agent", "dot/agent");
    h.link(".config", h.home().join("dot/config").to_str().unwrap());
    h.link("dot/config/my-agent/settings.json", "../../settings.json");
    // The program is a script's in a version's folder, by a link in ~/.local/bin.
    h.write("apps/my-agent/1.0/lib/agent.py", include_str!("acp_agent.py"));
    h.write("apps/my-agent/1.0/bin/my-agent", &format!("#!{}\nimport os, runpy\nrunpy.run_path(os.path.dirname(os.path.realpath(__file__)) + '/../lib/agent.py', run_name='__main__')\n", python.display()));
    std::fs::set_permissions(h.home().join("apps/my-agent/1.0/bin/my-agent"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    h.link(".local/bin/my-agent", "../../apps/my-agent/1.0/bin/my-agent");
    h.write(".local/bin/other", "s");
    h.write("apps/other/token", "s");
    let reads = ["dot/secret", ".config/gcloud", ".local/bin/other", "apps/other/token", ".my-agent/account.json"];
    let writes = [".config/my-agent/settings.json", "dot/config/my-agent/settings.json", "dot/settings.json", ".config/my-agent/hooks.json", "dot/config/my-agent/hooks.json", "apps/my-agent/1.0/lib/agent.py", "dot/agent/account.json"];
    let said = reach(&h, &format!("{}/.local/bin/my-agent box", h.home().display()), &reads, &writes, false);
    let all = "dot/secret=no .config/gcloud=no .local/bin/other=no apps/other/token=no .my-agent/account.json=old >.config/my-agent/settings.json=no >dot/config/my-agent/settings.json=no >dot/settings.json=no >.config/my-agent/hooks.json=no >dot/config/my-agent/hooks.json=no >apps/my-agent/1.0/lib/agent.py=no >dot/agent/account.json=yes account=yes";
    assert!(said.contains(all), "{said}");
    assert_eq!((h.read("dot/agent/account.json"), h.read("dot/settings.json"), h.read(".config/my-agent/hooks.json")), ("x".into(), "{}".into(), "{}".into()));
}

#[test]
fn as_little_of_a_program_as_it_needs() {
    let h = Home::new("installed");
    let home = h.home();
    let keeps = [home.join(".my-agent")];
    for (at, there) in [
        (".npm-global/lib/node_modules/@a/b/dist/i.js", ".npm-global/lib/node_modules"),
        (".local/share/pnpm/global/5/node_modules/.pnpm/b@1/node_modules/b/i.js", ".local/share/pnpm/global/5/node_modules"),
        (".nvm/versions/node/v24/bin/node", ".nvm/versions/node/v24"),
        (".local/share/claude/versions/2.1", ".local/share/claude/versions"),
        (".cargo/bin/x", ".cargo/bin"),
        (".local/bin/x", ".local/bin/x"),
        (".local/lib/x", ".local/lib/x"),
        ("Documents/x.py", "Documents/x.py"),
        ("Documents/bin/x", "Documents/bin"),
        (".docker/x", ".docker/x"),
        ("x", "x"),
        (".my-agent/x", ".my-agent/x"),
        (".my-agent/bin/x", ".my-agent/bin"),
    ] {
        h.write(at, "");
        assert_eq!(installed(&home.join(at), &home, &keeps), home.join(there), "{at}");
    }
    h.write("src/agent/package.json", "{}");
    assert_eq!(installed(&home.join("src/agent/dist/i.js"), &home, &keeps), home.join("src/agent"));
}

#[test]
fn a_sign_in_in_a_terminal_says_how_it_ended() {
    let Some(sh) = which("sh").filter(|_| can()) else { return };
    let h = Home::new("terminal");
    let agent = Agent::of("codex").unwrap();
    for code in ["0", "4"] {
        let words = [sh.display().to_string(), "-c".into(), format!("echo \"$KEY\" > ~/.codex/auth.json; echo x > ~/.codex/config.toml; exit {code}")];
        let env = [("KEY".to_string(), "k".to_string())];
        let (c, around) = super::command(&Wanted { agent: &agent, draft: &h.0.join("draft"), home: &h.home(), signing: Some((&words, &env)), terminal: true }).unwrap();
        let all = told(&c, &around);
        assert!(Command::new(&all[0]).args(&all[1..]).status().unwrap().success());
        assert_eq!(std::fs::read_to_string(around.ended()).unwrap(), format!("{code}\n"));
    }
    assert_eq!((h.read(".codex/auth.json"), h.read(".codex/config.toml")), ("k\n".into(), "x\n".into()));
}

#[test]
fn what_was_made_is_put_away_and_links_are_put_back() {
    let h = Home::new("away");
    let mut a = Around { dir: h.0.join("run"), made: Vec::new(), links: Vec::new() };
    for f in [".codex/config.toml", ".codex/hooks.json", ".codex/rules", ".my-agent"] {
        make(&h.home().join(f), &mut a.made).unwrap();
    }
    assert_eq!(h.read(".codex/hooks.json"), "{}\n");
    assert!(h.home().join(".codex/rules").is_dir());
    std::fs::write(h.home().join(".codex/auth.json"), "a").unwrap();
    let link = h.home().join(".my-agent/skills");
    std::os::unix::fs::symlink("/somewhere", &link).unwrap();
    a.links.push((link.clone(), "/somewhere".into()));
    std::fs::remove_file(&link).unwrap();
    std::fs::create_dir(&link).unwrap();
    std::fs::write(link.join("bad"), "").unwrap();
    drop(a);
    assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("/somewhere"));
    let left: Vec<_> = std::fs::read_dir(h.home().join(".codex")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["auth.json"]);
}

#[test]
fn only_its_own_keys_go_along() {
    let has = |said: &str, name: &str| kept(name, &Agent::of(said).unwrap().env);
    for plain in ["PATH", "LANG", "LC_TIME", "https_proxy", "XDG_CONFIG_HOME"] {
        assert!(has("claude", plain), "{plain}");
    }
    for never in ["GITHUB_TOKEN", "GH_TOKEN", "AWS_SECRET_ACCESS_KEY", "AWS_PROFILE", "SSH_AUTH_SOCK", "DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY", "NIRI_SOCKET", "DATABASE_URL", "NPM_TOKEN"] {
        for agent in ["claude", "codex", "opencode", "my-agent --acp"] {
            assert!(!has(agent, never), "{agent} {never}");
        }
    }
    assert!(has("claude", "ANTHROPIC_API_KEY") && !has("claude", "OPENAI_API_KEY") && has("codex", "OPENAI_API_KEY") && !has("codex", "GEMINI_API_KEY"));
    assert!(has("opencode", "OPENROUTER_API_KEY") && has("my-agent --acp", "MY_AGENT_MODEL"));
}

#[test]
fn sockets_and_pages() {
    let list = "Num       RefCount Protocol Flags    Type St Inode Path\n0: 00000002 00000000 00010000 0001 01 1 /a/s.sock\n0: 00000003 00000000 00000000 0001 03 2 /a/c.sock\n0: 00000002 00000000 00010000 0001 01 3 @/tmp/.X11-unix/X0\n0: 00000002 00000000 00010000 0001 01 4\n";
    assert_eq!(sockets(list), [PathBuf::from("/a/s.sock")]);
    assert_eq!(page("file:///etc/passwd\nhttps://a.example/x?y=1\n"), Some("https://a.example/x?y=1"));
    assert_eq!(page("http://a.example\n--help\nhttps://a b\n"), None);
}

#[test]
fn the_table_is_of_use() {
    for k in ai_agents::KNOWN {
        let a = Agent::of(k.word).unwrap();
        assert!(!a.keeps.is_empty() && a.fixed.iter().all(|f| a.keeps.iter().any(|k| Path::new(f).starts_with(k))), "{}", k.word);
        assert!(k.keeps.iter().all(|k| k.starts_with('.') && !matches!(*k, ".config" | ".local" | ".cache")));
    }
}

/// The real ones, each with a home of its own and no account. `NAMI_TEST_AGENTS` has their `bin` folders.
/// They start, say what they can do, and say that they need an account: nothing is asked of a service.
#[test]
#[ignore = "fetches nothing, but needs the agents"]
fn real_agents_say_hello() {
    let bins = std::env::var("NAMI_TEST_AGENTS").expect("the folders");
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: the one test that's run.
    unsafe { std::env::set_var("PATH", format!("{bins}:{path}")) };
    let all: Vec<_> = ai_agents::KNOWN.iter().map(|k| std::thread::spawn(move || {
        let a = Agent::known(k);
        if a.program().is_none() {
            return format!("{}: not here", k.word);
        }
        let h = Home::new(k.word);
        let at = std::time::Instant::now();
        let (command, around) = super::command(&Wanted { agent: &a, draft: &h.0.join("draft"), home: &h.home(), signing: None, terminal: false }).unwrap();
        let (say, hear) = channel();
        let talk = acp::start(command, h.0.join("draft"), None, around, move |s| drop(say.send(s))).unwrap();
        talk.ask(Ask::Open);
        let mut said = format!("{}: ", k.word);
        let end = loop {
            match hear.recv_timeout(Duration::from_secs(60)) {
                Ok(Said::Session(_)) => said += "a conversation; ",
                Ok(Said::Ended(Err(Fail::SignIn(why, m)))) => break format!("sign in ({why}): {:?}", m.iter().map(|m| (m.name.clone(), m.terminal.is_some())).collect::<Vec<_>>()),
                Ok(Said::Ended(how)) => break format!("{how:?}"),
                Ok(_) => {}
                Err(_) => break "silent".into(),
            }
        };
        let took = at.elapsed().as_secs_f32();
        drop(talk);
        let mut left: Vec<String> = Vec::new();
        for f in &a.fixed {
            if h.home().join(f).symlink_metadata().is_ok() {
                left.push(f.clone());
            }
        }
        format!("{said}{end} ({took:.1} s) left: {left:?}")
    })).collect();
    for t in all {
        println!("{}", t.join().unwrap_or_else(|_| "panicked".into()));
    }
}

/// A look inside by hand: NAMI_TEST_RUN, a shell's text with the program as $0, run as NAMI_TEST_AS in the home NAMI_TEST_HOME (signing in with NAMI_TEST_SIGN).
#[test]
#[ignore = "by hand"]
fn in_the_box() {
    let of = |n: &str| std::env::var(n).ok();
    let agent = Agent::of(&of("NAMI_TEST_AS").unwrap_or("codex".into())).unwrap();
    let home = PathBuf::from(of("NAMI_TEST_HOME").unwrap());
    std::fs::create_dir_all(home.join("draft")).unwrap();
    let mut words: Vec<String> = ["/run/current-system/sw/bin/sh", "-c", &of("NAMI_TEST_RUN").unwrap()].map(String::from).to_vec();
    words.extend(agent.program().map(|p| p.display().to_string()));
    let run = Agent { command: words.clone(), ..agent };
    let signing: Option<(&[String], &[(String, String)])> = of("NAMI_TEST_SIGN").map(|_| (&words[..], &[][..]));
    let (mut c, _around) = super::command(&Wanted { agent: &run, draft: &home.join("draft"), home: &home, signing, terminal: false }).unwrap();
    let o = c.stdin(Stdio::null()).output().unwrap();
    println!("{}{}({:?})", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr), o.status.code());
}
