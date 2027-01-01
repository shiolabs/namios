//! What a component can't do, with the real nami-component (built beside the tests: cargo build in
//! namios/component with the same target folder). Without it these pass without having looked.
//! What the kernel keeps from it is tested in namios/component/src/seal.rs.

use super::*;
use std::sync::mpsc;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn hear(component: &Component, place: Place, data: PathBuf, functions: Functions, events: &[(&str, Value)]) -> Vec<Heard> {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut running = start(component, place, Some(Trial { data, live: false, at: None, functions }), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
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

/// Runs a component with these lines in `data` and this view, until it has shown what the events do.
fn heard(imports: &str, data: &str, view: &str, files: &[(&str, &str)], events: &[(&str, Value)]) -> Vec<Heard> {
    heard_with(Functions::RecordedFirst, imports, data, view, files, events)
}

fn heard_with(functions: Functions, imports: &str, data: &str, view: &str, files: &[(&str, &str)], events: &[(&str, Value)]) -> Vec<Heard> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = Scratch(std::env::temp_dir().join(format!("nami-component-run-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))));
    std::fs::create_dir_all(dir.0.join("p/test")).unwrap();
    for (name, text) in files {
        let at = dir.0.join("p").join(name);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, text).unwrap();
        std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    std::fs::write(dir.0.join("p/component.nami"), format!("{imports}\ncomponent \"Test\" {{\nplaces {{\nsettings\n}}\ndata {{\n{data}\n}}\nview {{\n{view}\n}}\n}}\n")).unwrap();
    let mut wrong = Vec::new();
    let Some(component) = crate::component_files::read_saying(dir.0.join("p"), crate::component_files::From::Own, &mut wrong) else { panic!("{wrong:?}") };
    hear(&component, Place::Settings, dir.0.join("data"), functions, events)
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

/// `preview` is run on components of people nobody knows, for their pictures: their programs aren't.
#[test]
fn a_preview_runs_none_of_the_components_programs() {
    if helper().is_none() { return }
    let mark = std::env::temp_dir().join(format!("nami-component-ran-{}", std::process::id()));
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
    assert!(h.contains("There's no recorded answer of net.all, and a preview runs none of the component's programs"), "{h}");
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
    let dir = Scratch(std::env::temp_dir().join(format!("nami-component-link-{}", std::process::id())));
    let mode = |at: &Path, m: u32| std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(m)).unwrap();
    // Two versions, each in a folder of its own, as in the store.
    for v in ["1", "2"] {
        let package = dir.0.join(format!("store-{v}/component/functions/count"));
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("package.nami"), "package count {\n\tfunctions {\n\t\tup {\n\t\t\trun \"./up\"\n\t\t\treturns text\n\t\t}\n\t}\n}\n").unwrap();
        std::fs::write(package.join("up"), format!("#!/bin/sh\necho x >> \"$HOME/kept\"\necho \"{v}: $(wc -l < \"$HOME/kept\")\"\n")).unwrap();
        mode(&package.join("up"), 0o555);
        std::fs::write(dir.0.join(format!("store-{v}/component/component.nami")), "from ./functions import count\ncomponent \"Count\" {\nplaces {\nsettings\n}\ndata {\nnotes \"\"\nn count.up\n}\nview {\nrow \"N\" n\ntext-field \"Notes\" notes\n}\n}\n").unwrap();
        for d in ["component/functions/count", "component/functions", "component"] {
            mode(&dir.0.join(format!("store-{v}")).join(d), 0o555);
        }
    }
    let link = dir.0.join("count");
    let run = |v: &str, events: &[(&str, Value)]| {
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(dir.0.join(format!("store-{v}/component")), &link).unwrap();
        let mut wrong = Vec::new();
        let component = crate::component_files::read_saying(link.clone(), crate::component_files::From::Package, &mut wrong).unwrap_or_else(|| panic!("{wrong:?}"));
        format!("{:?}", hear(&component, Place::Settings, dir.0.join("data"), Functions::RunFirst, events).last().unwrap())
    };
    let first = run("1", &[("Notes", "kept".into())]);
    // The next version has the data of the one before: its own files, and its state.
    let next = run("2", &[]);
    for v in ["1", "2"] {
        for d in ["component", "component/functions", "component/functions/count"] {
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
    let dir = Scratch(std::env::temp_dir().join(format!("nami-component-widget-{}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("p")).unwrap();
    std::fs::write(dir.0.join("p/component.nami"), "component \"T\" {\nplaces {\nbar\nwidget\n}\ndata {\nn 1\non false\n}\nview {\nrow \"Panel\" n\n}\nwidget {\nsize small\ntext \"{n}\" {\nheadline true\n}\nswitch \"On\" on\n}\nbar {\ntext \"{n} up\"\n}\n}\n").unwrap();
    let component = crate::component_files::read(dir.0.join("p"), crate::component_files::From::Own).unwrap();
    assert_eq!(component.program.as_ref().unwrap().widget, Some(crate::widget_layout::Size::Small));
    let run = |place, event: bool| {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let mut running = start(&component, place, Some(Trial { data: dir.0.join("data"), ..Default::default() }), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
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
    let dir = Scratch(std::env::temp_dir().join(format!("nami-component-clock-{}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("p")).unwrap();
    std::fs::write(dir.0.join("p/component.nami"), "from std import time\ncomponent \"T\" {\nplaces {\nsettings\n}\ndata {\nnow time.now\n}\nview {\nrow \"Now\" now\n}\n}\n").unwrap();
    let component = crate::component_files::read(dir.0.join("p"), crate::component_files::From::Own).unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let _running = start(&component, Place::Settings, Some(Trial { data: dir.0.join("data"), at: Some(1767614700), ..Default::default() }), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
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
    for name in component_tree::ICONS {
        assert!(gpui::AssetSource::load(&crate::icons::Assets, &format!("icons/{name}.svg")).unwrap().is_some(), "{name}");
    }
}

/// What's shared with a component is in its line, whatever it had kept there, and isn't kept itself.
#[test]
fn what_is_shared_is_where_it_says() {
    if helper().is_none() { return }
    let dir = Scratch(std::env::temp_dir().join(format!("nami-component-shared-{}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("p")).unwrap();
    std::fs::write(dir.0.join("p/component.nami"), "component \"T\" {\nplaces {\nsettings\n}\nshare {\ntext word\n}\ndata {\nword \"\"\nother \"mine\"\n}\nview {\ntext \"{word}, {other}\"\n}\n}\n").unwrap();
    let component = crate::component_files::read(dir.0.join("p"), crate::component_files::From::Own).unwrap();
    let data = dir.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("state.json"), r#"{"word": "old", "other": "kept"}"#).unwrap();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let given = [(component.program.as_ref().unwrap().program.share["text"].clone(), "harbour".to_string())];
    let _running = start(&component, Place::Panel, Some(Trial { data: data.clone(), ..Default::default() }), &given, Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    let said = format!("{:?}", rx.recv_timeout(Duration::from_secs(10)).unwrap());
    assert!(said.contains("harbour, kept"), "{said}");
    assert!(std::fs::read_to_string(data.join("state.json")).unwrap().contains("old"));
}

/// Runs a bar item whose package watches with this program, for a while; what the bar was told,
/// and then how many of its processes are left.
fn watched_for(program: &str, mark: &str, time: Duration) -> (Vec<Heard>, usize) {
    let dir = Scratch(std::env::temp_dir().join(format!("nami-component-watch-{}-{mark}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("p/functions/count")).unwrap();
    std::fs::write(dir.0.join("p/functions/count/package.nami"), format!("package count {{\n\tfunctions {{\n\t\tnow {{\n\t\t\twatch [ \"./now\" \"{mark}\" ]\n\t\t\treturns number\n\t\t}}\n\t}}\n}}\n")).unwrap();
    let at = dir.0.join("p/functions/count/now");
    std::fs::write(&at, format!("#!/bin/sh\n{program}\n")).unwrap();
    std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(dir.0.join("p/component.nami"), "from ./functions import count\ncomponent \"Test\" {\n\tplaces {\n\t\tbar\n\t}\n\tdata {\n\t\tn count.now\n\t}\n\tview {\n\t\ttext n\n\t}\n\tbar {\n\t\ttext n\n\t}\n}\n").unwrap();
    let mut wrong = Vec::new();
    let Some(component) = crate::component_files::read_saying(dir.0.join("p"), crate::component_files::From::Own, &mut wrong) else { panic!("{wrong:?}") };
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let trial = Trial { data: dir.0.join("data"), live: false, at: None, functions: Functions::RunFirst };
    let running = start(&component, Place::Bar, Some(trial), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    std::thread::sleep(time);
    drop(running);
    let still = || std::fs::read_dir("/proc").unwrap().flatten().filter(|p| std::fs::read(p.path().join("cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains(mark))).count();
    // (A busy computer takes a moment to end them.)
    let until = std::time::Instant::now() + Duration::from_secs(3);
    while still() > 0 && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    let left = still();
    (rx.try_iter().collect(), left)
}

fn bar_texts(h: &[Heard]) -> Vec<String> {
    h.iter().filter_map(|h| match h { Heard::Bar(b) => Some(b.text.clone()), _ => None }).collect()
}

#[test]
fn a_function_that_watches_tells_the_bar() {
    if helper().is_none() || which("bwrap").is_none() {
        return;
    }
    let (heard, left) = watched_for("n=0; while :; do n=$((n+1)); echo $n; sleep 0.2; done", "watch-mark-a", Duration::from_millis(2500));
    let texts = bar_texts(&heard);
    assert!(texts.len() >= 6 && texts[0] == "1" && texts[1] == "2", "{heard:?}");
    assert_eq!(left, 0);
    // As fast as it can: some are left out, and nothing is stopped for it.
    let (heard, left) = watched_for("n=0; while :; do n=$((n+1)); echo $n; done", "watch-mark-b", Duration::from_millis(2000));
    let texts = bar_texts(&heard);
    assert!((5..=22).contains(&texts.len()) && !heard.iter().any(|h| matches!(h, Heard::Wrong(_))), "{} {heard:?}", texts.len());
    assert_eq!(left, 0);
    // One that ends: what it said stays.
    let (heard, _) = watched_for("echo 7", "watch-mark-c", Duration::from_millis(900));
    assert_eq!(bar_texts(&heard), ["7"], "{heard:?}");
    // One that fails before it said anything.
    let (heard, _) = watched_for("echo 'no battery' >&2; exit 1", "watch-mark-d", Duration::from_millis(900));
    assert!(heard.iter().any(|h| matches!(h, Heard::Bar(b) if b.failed)), "{heard:?}");
}

/// The bar's own item, as it ships: told of the layout by the desktop, and a press changes it.
#[test]
fn an_item_has_the_desktops_values_and_does_its_actions() {
    if helper().is_none() {
        return;
    }
    let mut wrong = Vec::new();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).ancestors().map(|d| d.join("namios/packages/namios-bar/components/layout")).find(|d| d.is_dir()).unwrap();
    let Some(component) = crate::component_files::read_saying(dir.clone(), crate::component_files::From::Bundled, &mut wrong) else { panic!("{wrong:?}") };
    let access = |from| crate::component_files::read(dir.clone(), from).unwrap().program.unwrap().access;
    assert!(component.is_item() && component.always_on() && access(crate::component_files::From::Bundled).is_empty());
    assert_eq!(access(crate::component_files::From::Own).said(), ["Changes the keyboard layout."]);
    crate::component_desktop::set("keyboard.layout", "DK".into());
    crate::component_desktop::acts(|what, _| crate::component_desktop::set("keyboard.layout", if what == "keyboard.next-layout" { "US" } else { "??" }.into()));
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut running = start(&component, Place::Bar, None, &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    let next = || loop {
        match rx.recv_timeout(Duration::from_secs(5)).expect("the bar is told") {
            Heard::Bar(b) => return b,
            Heard::Wrong(why) => panic!("{why}"),
            _ => {}
        }
    };
    let first = next();
    assert_eq!(first.text, "DK");
    running.event(&first.click, &serde_json::Value::Bool(true));
    assert_eq!(next().text, "US");
    // With one layout there's nothing to show.
    crate::component_desktop::set("keyboard.layout", String::new());
    assert!(next().is_hidden());
}

#[test]
fn a_trial_never_acts_on_the_desktop() {
    if helper().is_none() {
        return;
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).ancestors().map(|d| d.join("namios/packages/namios-bar/components/memory")).find(|d| d.is_dir()).unwrap();
    let component = crate::component_files::read(dir, crate::component_files::From::Bundled).unwrap();
    let data = Scratch(std::env::temp_dir().join(format!("nami-component-desktop-{}", std::process::id())));
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut running = start(&component, Place::Bar, Some(Trial { data: data.0.clone(), ..Default::default() }), &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    running.event("click", &serde_json::Value::Bool(true));
    std::thread::sleep(Duration::from_millis(400));
    let heard: Vec<Heard> = rx.try_iter().collect();
    assert_eq!(bar_texts(&heard).first().map(String::as_str), Some("42%"), "{heard:?}");
    assert!(heard.iter().any(|h| matches!(h, Heard::Did(d) if d == "desktop: memory.show")), "{heard:?}");
}

#[test]
fn a_view_thats_shown_sends_its_answer_at_a_press() {
    if helper().is_none() {
        return;
    }
    let text = "from desktop import answer\ncomponent \"Book\" {\n\tdata {\n\t\tname \"Ada\"\n\t}\n\tview {\n\t\ttext-field \"Name\" name\n\t\tbutton \"Book\" {\n\t\t\tclick {\n\t\t\t\tanswer.send name\n\t\t\t}\n\t\t}\n\t}\n}\n";
    let (component, stays) = crate::component_files::shown(text, Default::default()).unwrap();
    assert!(!stays && component.program.as_ref().unwrap().access.is_empty());
    let _data = Scratch(data_folder(&component.id));
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut running = start(&component, Place::Panel, None, &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    let wait = |what: &dyn Fn(&Heard) -> bool| loop {
        let h = rx.recv_timeout(Duration::from_secs(5)).expect("it says something");
        if what(&h) {
            return h;
        }
    };
    let Heard::View(nodes, _) = wait(&|h| matches!(h, Heard::View(..))) else { unreachable!() };
    let ids: Vec<(String, &str)> = crate::component_tree::events(&nodes).into_iter().map(|e| (e.0, e.1)).collect();
    let id = |kind: &str| ids.iter().find(|i| i.1.contains(kind)).unwrap_or_else(|| panic!("{ids:?}")).0.clone();
    running.event(&id("field"), &serde_json::json!("Grace"));
    running.event(&id("button"), &Value::Null);
    let Heard::Reply(said) = wait(&|h| matches!(h, Heard::Reply(_))) else { unreachable!() };
    assert_eq!(said, "Grace");
    assert!(crate::component_files::shown("component \"A\" {\n}\n", Default::default()).is_err_and(|why| why.contains("view is missing")));
}

/// Each of namios-bar's reads, asks for nothing, and shows something in the real sandbox.
#[test]
fn the_components_that_ship_with_the_bar_run() {
    if helper().is_none() || which("bwrap").is_none() {
        return;
    }
    let all = PathBuf::from(env!("CARGO_MANIFEST_DIR")).ancestors().map(|d| d.join("namios/packages/namios-bar/components")).find(|d| d.is_dir()).unwrap();
    let mut seen = 0;
    for dir in std::fs::read_dir(all).unwrap().flatten().map(|d| d.path()) {
        let mut wrong = Vec::new();
        let Some(component) = crate::component_files::read_saying(dir.clone(), crate::component_files::From::Bundled, &mut wrong) else { panic!("{dir:?}: {wrong:?}") };
        let p = component.program.as_ref().unwrap_or_else(|| panic!("{dir:?}: {wrong:?}"));
        assert!(p.access.is_empty(), "{dir:?} asks for {:?}", p.access.said());
        if component.is_item() {
            continue;
        }
        let place = if p.widget.is_some() { Place::Widget } else { Place::Bar };
        let _data = Scratch(data_folder(&component.id));
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let _running = start(&component, place, None, &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
        let mut said = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{dir:?} says only {said:?}")) {
                Heard::Wrong(why) => panic!("{dir:?}: {why}"),
                Heard::Bar(line) if line.text.contains('B') => break,
                // (How long the computer has been on: minutes, hours or days.)
                Heard::View(nodes, _) if [" min", " hour", " hr", " day"].iter().any(|unit| format!("{nodes:?}").contains(unit)) => break,
                Heard::View(nodes, _) => said.push(format!("{nodes:?}")),
                _ => {}
            }
        }
        seen += 1;
    }
    assert_eq!(seen, 2);
}

/// Laid out by the component, and its controls still answer.
#[test]
fn layouts_hold_what_a_view_has() {
    if helper().is_none() {
        return;
    }
    let text = "from desktop import answer\nfrom ui import layout\ncomponent \"Covers\" {\n\tdata {\n\t\tnone-yet none\n\t}\n\tview {\n\t\tlayout.columns {\n\t\t\tlayout.stack {\n\t\t\t\ttext \"Kind of Blue\"\n\t\t\t\ttext \"Miles Davis\"\n\t\t\t}\n\t\t\tlayout.grid 2 {\n\t\t\t\tbutton \"Play\" {\n\t\t\t\t\tclick {\n\t\t\t\t\t\tanswer.send \"play\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t\tlayout.stack {\n\t\t\t\tif none-yet {\n\t\t\t\t\ttext \"never\"\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";
    let (component, _) = crate::component_files::shown(text, Default::default()).unwrap();
    let _data = Scratch(data_folder(&component.id));
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut running = start(&component, Place::Panel, None, &[], Arc::new(move |h| drop(tx.lock().unwrap().send(h)))).unwrap();
    let nodes = loop {
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            Heard::View(nodes, _) => break nodes,
            Heard::Wrong(why) => panic!("{why}"),
            _ => {}
        }
    };
    use crate::component_tree::{How, Node};
    let [Node::Layout { how: How::Columns, items }] = nodes.as_slice() else { panic!("{nodes:?}") };
    // The one with nothing in it isn't there.
    assert!(matches!(items.as_slice(), [Node::Layout { how: How::Stack, items }, Node::Layout { how: How::Grid(2), .. }] if items.len() == 2), "{items:?}");
    let id = crate::component_tree::events(&nodes)[0].0.clone();
    running.event(&id, &Value::Null);
    loop {
        if let Heard::Reply(said) = rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            assert_eq!(said, "play");
            break;
        }
    }
}
