//! What a plugin can't do, with the real nami-plugin (built beside the tests: cargo build in
//! namios/plugin with the same target folder). Without it these pass without having looked.
//! What the kernel keeps from it is tested in namios/plugin/src/seal.rs.

use super::*;
use std::sync::mpsc;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn hear(plugin: &Plugin, place: Place, data: PathBuf, functions: Functions, events: &[(&str, Value)]) -> Vec<Heard> {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut running = start(plugin, place, Some(Trial { data, live: false, at: None, functions }), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    let (mut out, mut left, begun) = (Vec::new(), events.iter(), Instant::now());
    while begun.elapsed() < Duration::from_secs(20) {
        let Ok(h) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        let (shown, last) = (matches!(h, Heard::View(..)), matches!(h, Heard::Wrong(_)));
        out.push(h);
        if last {
            break;
        }
        if shown {
            let Some((id, v)) = left.next() else { break };
            running.event(id, v);
        }
    }
    out
}

/// Runs a plugin with these lines in `data` and this view, until it has shown what the events do.
fn heard(imports: &str, data: &str, view: &str, files: &[(&str, &str)], events: &[(&str, Value)]) -> Vec<Heard> {
    heard_with(Functions::RecordedFirst, imports, data, view, files, events)
}

fn heard_with(functions: Functions, imports: &str, data: &str, view: &str, files: &[(&str, &str)], events: &[(&str, Value)]) -> Vec<Heard> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = Scratch(std::env::temp_dir().join(format!("nami-plugin-run-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))));
    std::fs::create_dir_all(dir.0.join("p/test")).unwrap();
    for (name, text) in files {
        let at = dir.0.join("p").join(name);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, text).unwrap();
        std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    std::fs::write(dir.0.join("p/plugin.nami"), format!("{imports}\nplugin \"Test\" {{\nplaces {{\nsettings\n}}\ndata {{\n{data}\n}}\nview {{\n{view}\n}}\n}}\n")).unwrap();
    let mut wrong = Vec::new();
    let Some(plugin) = crate::plugin_files::read_saying(dir.0.join("p"), crate::plugin_files::From::Own, &mut wrong) else { panic!("{wrong:?}") };
    hear(&plugin, Place::Settings, dir.0.join("data"), functions, events)
}

fn wrong(h: &[Heard]) -> String {
    h.iter().find_map(|h| match h { Heard::Wrong(w) => Some(w.clone()), _ => None }).unwrap_or_else(|| format!("{h:?}"))
}

const NET: &str = "package net {\n\tfunctions {\n\t\tall {\n\t\t\trun \"./all\"\n\t\t\treturns list text\n\t\t\taccess {\n\t\t\t\tcommands {\n\t\t\t\t\tnmcli\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";

#[test]
fn a_trial_asks_nothing_for_real() {
    if helper().is_none() { return }
    let fetch = |files: &[(&str, &str)]| heard("from std import fetch", "n fetch.json \"https://example.com/x?y=1\" number", "row \"N\" n", files, &[]);
    assert!(wrong(&fetch(&[])).contains("there's no recorded answer"));
    assert!(format!("{:?}", fetch(&[("test/fetch.json", r#"{"https://example.com/x": 3}"#)])).contains("value: \"3\""));
    let net = |files: &[(&str, &str)]| heard("from ./functions import net", "all net.all", "for n in all {\nrow n\n}", &[&[("functions/net/package.nami", NET), ("functions/net/all", "#!/bin/sh\nnmcli list")], files].concat(), &[]);
    assert!(wrong(&net(&[])).contains("net.all runs nmcli, which reaches this computer. Put a script that stands in for it in test/bin/nmcli"));
    assert!(format!("{:?}", net(&[("test/run.json", r#"{"net.all": ["Home"]}"#)])).contains("title: \"Home\""));
    if which("bwrap").is_some() {
        assert!(format!("{:?}", net(&[("test/bin/nmcli", "#!/bin/sh\necho \"$1 Work\"")])).contains("title: \"list Work\""));
    }
}

/// `preview` is run on plugins of people nobody knows, for their pictures: their programs aren't.
#[test]
fn a_preview_runs_none_of_the_plugins_programs() {
    if helper().is_none() { return }
    let mark = std::env::temp_dir().join(format!("nami-plugin-ran-{}", std::process::id()));
    let touches = format!("#!/bin/sh\ntouch {0} /data/ran 2>/dev/null\necho Ran", mark.display());
    let package = NET.replace("nmcli", "du").replace("\t}\n}\n", "\t\tchange {\n\t\t\trun \"./all\"\n\t\t}\n\t}\n}\n");
    let files = |run: &'static str| vec![("functions/net/package.nami", package.clone()), ("functions/net/all", touches.clone()), ("test/bin/du", touches.clone()), ("test/run.json", run.to_string())];
    let shown = |functions, run| {
        let files = files(run);
        let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
        heard_with(functions, "from ./functions import net", "all net.all", "for n in all {\nrow n\n}\nbutton \"Set\" {\nclick {\nnet.change\n}\n}", &files, &[("Set", Value::Null)])
    };
    // Recorded: shown as recorded, a click too, and nothing was run.
    let h = format!("{:?}", shown(Functions::Recorded, r#"{"net.all": ["Home"]}"#));
    assert!(h.contains("title: \"Home\"") && h.contains("run: net.change") && !h.contains("Ran"), "{h}");
    // Not recorded: said, and still nothing was run.
    let h = wrong(&shown(Functions::Recorded, "{}"));
    assert!(h.contains("There's no recorded answer of net.all, and a preview runs none of the plugin's programs"), "{h}");
    assert!(!mark.exists());
    if which("bwrap").is_some() {
        let h = format!("{:?}", shown(Functions::RunFirst, r#"{"net.all": ["Home"]}"#));
        assert!(h.contains("title: \"Ran\""), "`check` does run it: {h}");
    }
    assert!(!mark.exists(), "and in its sandbox");
}

/// As a package installs it: a link to a folder that can't be written, whose data is elsewhere.
#[test]
fn one_thats_a_link_to_a_read_only_folder() {
    if helper().is_none() || which("bwrap").is_none() { return }
    let dir = Scratch(std::env::temp_dir().join(format!("nami-plugin-link-{}", std::process::id())));
    let mode = |at: &Path, m: u32| std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(m)).unwrap();
    // Two versions, each in a folder of its own, as in the store.
    for v in ["1", "2"] {
        let package = dir.0.join(format!("store-{v}/plugin/functions/count"));
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("package.nami"), "package count {\n\tfunctions {\n\t\tup {\n\t\t\trun \"./up\"\n\t\t\treturns text\n\t\t}\n\t}\n}\n").unwrap();
        std::fs::write(package.join("up"), format!("#!/bin/sh\necho x >> \"$HOME/kept\"\necho \"{v}: $(wc -l < \"$HOME/kept\")\"\n")).unwrap();
        mode(&package.join("up"), 0o555);
        std::fs::write(dir.0.join(format!("store-{v}/plugin/plugin.nami")), "from ./functions import count\nplugin \"Count\" {\nplaces {\nsettings\n}\ndata {\nnotes \"\"\nn count.up\n}\nview {\nrow \"N\" n\ntext-field \"Notes\" notes\n}\n}\n").unwrap();
        for d in ["plugin/functions/count", "plugin/functions", "plugin"] {
            mode(&dir.0.join(format!("store-{v}")).join(d), 0o555);
        }
    }
    let link = dir.0.join("count");
    let run = |v: &str, events: &[(&str, Value)]| {
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(dir.0.join(format!("store-{v}/plugin")), &link).unwrap();
        let mut wrong = Vec::new();
        let plugin = crate::plugin_files::read_saying(link.clone(), crate::plugin_files::From::Package, &mut wrong).unwrap_or_else(|| panic!("{wrong:?}"));
        format!("{:?}", hear(&plugin, Place::Settings, dir.0.join("data"), Functions::RunFirst, events).last().unwrap())
    };
    let first = run("1", &[("Notes", "kept".into())]);
    // The next version has the data of the one before: its own files, and its state.
    let next = run("2", &[]);
    for v in ["1", "2"] {
        for d in ["plugin", "plugin/functions", "plugin/functions/count"] {
            mode(&dir.0.join(format!("store-{v}")).join(d), 0o755);
        }
    }
    assert!(first.contains("\"1: 1\"") && first.contains("value: \"kept\""), "{first}");
    assert!(next.contains("\"2: 2\"") && next.contains("value: \"kept\""), "{next}");
}

/// One run says the bar's line and the widget, and ends; while the widget is used it stays.
#[test]
fn a_widget_shares_the_bars_run() {
    if helper().is_none() { return }
    let dir = Scratch(std::env::temp_dir().join(format!("nami-plugin-widget-{}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("p")).unwrap();
    std::fs::write(dir.0.join("p/plugin.nami"), "plugin \"T\" {\nplaces {\nbar\nwidget\n}\ndata {\nn 1\non false\n}\nview {\nrow \"Panel\" n\n}\nwidget {\nsize small\ntext \"{n}\" {\nheadline true\n}\nswitch \"On\" on\n}\nbar {\ntext \"{n} up\"\n}\n}\n").unwrap();
    let plugin = crate::plugin_files::read(dir.0.join("p"), crate::plugin_files::From::Own).unwrap();
    assert_eq!(plugin.program.as_ref().unwrap().widget, Some(crate::widget_layout::Size::Small));
    let run = |place, event: bool| {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let mut running = start(&plugin, place, Some(Trial { data: dir.0.join("data"), ..Default::default() }), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
        let mut all = vec![rx.recv_timeout(Duration::from_secs(10)).unwrap(), rx.recv_timeout(Duration::from_secs(10)).unwrap()];
        if event {
            running.event("On", &true.into());
            while !matches!(all.last(), Some(Heard::View(_, is)) if is.done == 1) {
                all.push(rx.recv_timeout(Duration::from_secs(10)).unwrap());
            }
        }
        let by = Instant::now() + Duration::from_secs(5);
        while !event && !running.ended() && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(10));
        }
        (format!("{all:?}{:?}", rx.try_recv()), running.ended())
    };
    let (once, ended) = run(Place::WidgetOnce, false);
    assert!(ended && once.contains("headline: true") && once.contains("1 up") && !once.contains("Panel") && !once.contains("Wrong"), "{once}");
    let (used, ended) = run(Place::Widget, true);
    assert!(!ended && used.contains("on: true"), "{used}");
}

/// The same picture today and tomorrow, and wherever it's made.
#[test]
fn a_trials_clock_stands_still_in_utc() {
    if helper().is_none() { return }
    let dir = Scratch(std::env::temp_dir().join(format!("nami-plugin-clock-{}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("p")).unwrap();
    std::fs::write(dir.0.join("p/plugin.nami"), "from std import time\nplugin \"T\" {\nplaces {\nsettings\n}\ndata {\nnow time.now\n}\nview {\nrow \"Now\" now\n}\n}\n").unwrap();
    let plugin = crate::plugin_files::read(dir.0.join("p"), crate::plugin_files::From::Own).unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let _running = start(&plugin, Place::Settings, Some(Trial { data: dir.0.join("data"), at: Some(1767614700), ..Default::default() }), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    let said = format!("{:?}", rx.recv_timeout(Duration::from_secs(10)).unwrap());
    assert!(said.contains("value: \"12:05\""), "{said}");
}

#[test]
fn what_it_sends_isnt_trusted() {
    // A helper that isn't one asks for what its file doesn't have.
    let may = |hosts: &[&str]| May { dir: PathBuf::from("/nothing"), hosts: hosts.iter().map(|h| h.to_string()).collect(), functions: Default::default(), trial: None };
    let tell: Tell = Arc::new(|_| {});
    let ask = |url: &str| fetched(&json!({ "url": url }), &may(&["example.com"]), &tell).unwrap_err()["refused"].as_str().unwrap().to_string();
    assert!(ask("https://example.org/").contains("example.org isn't a host its file names"));
    assert!(ask("https://example.com@evil.org/").contains("isn't a URL"));
    assert!(ask("http://example.com/").contains("use https://"));
}

#[test]
fn a_function_that_isnt_right_is_said_where_its_shown() {
    if helper().is_none() || which("bwrap").is_none() { return }
    let run = |script: &str| format!("{:?}", heard("from ./functions import net", "all net.all", "text \"Networks\"\nfor n in all {\nrow n\n}", &[("functions/net/package.nami", &NET.replace("nmcli", "du")), ("functions/net/all", script)], &[]));
    assert!(run("#!/bin/sh\necho 'It broke.' >&2; exit 3").contains("It broke."));
    assert!(run("#!/bin/sh\nwhile :; do echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; done | head -c 300000").contains("more than 200 KB"));
}

#[test]
fn one_that_grows_is_stopped() {
    if helper().is_none() { return }
    let clicks: Vec<(&str, Value)> = std::iter::repeat_n(("More", Value::Null), 24).collect();
    let h = heard("", "a \"xxxxxxxx\"", "button \"More\" {\nclick {\nset a \"{a}{a}\"\n}\n}", &[], &clicks);
    let said = format!("{:?}", h.last().unwrap());
    assert!(said.contains("longer than 100 KB"), "{said}");
}

#[test]
fn hosts_and_addresses() {
    assert_eq!(host_of("https://api.example.com/a?b"), Some(("https", "api.example.com")));
    assert_eq!(host_of("https://a.com:8080?x"), Some(("https", "a.com:8080")));
    assert_eq!((host_of("file:///etc/passwd"), host_of("https://a.com\\@b.com/")), (None, None));
    let near = |s: &str| is_near(s.parse().unwrap());
    assert!(near("127.0.0.1") && near("192.168.1.1") && near("::1") && near("::ffff:10.0.0.1") && near("fe80::1") && near("169.254.169.254") && !near("1.1.1.1"));
}

#[test]
fn each_icon_named_is_there() {
    for name in plugin_tree::ICONS {
        assert!(gpui::AssetSource::load(&crate::icons::Assets, &format!("icons/{name}.svg")).unwrap().is_some(), "{name}");
    }
}

/// What's shared with a plugin is in its line, whatever it had kept there, and isn't kept itself.
#[test]
fn what_is_shared_is_where_it_says() {
    if helper().is_none() { return }
    let dir = Scratch(std::env::temp_dir().join(format!("nami-plugin-shared-{}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("p")).unwrap();
    std::fs::write(dir.0.join("p/plugin.nami"), "plugin \"T\" {\nplaces {\nsettings\n}\nshare {\ntext word\n}\ndata {\nword \"\"\nother \"mine\"\n}\nview {\ntext \"{word}, {other}\"\n}\n}\n").unwrap();
    let plugin = crate::plugin_files::read(dir.0.join("p"), crate::plugin_files::From::Own).unwrap();
    let data = dir.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("state.json"), r#"{"word": "old", "other": "kept"}"#).unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let given = [(plugin.program.as_ref().unwrap().program.share["text"].clone(), "harbour".to_string())];
    let _running = start(&plugin, Place::Panel, Some(Trial { data: data.clone(), ..Default::default() }), &given, Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    let said = format!("{:?}", rx.recv_timeout(Duration::from_secs(10)).unwrap());
    assert!(said.contains("harbour, kept"), "{said}");
    assert!(std::fs::read_to_string(data.join("state.json")).unwrap().contains("old"));
}
