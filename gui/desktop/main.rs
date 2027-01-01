//! nami-desktop: namiOS's shell around niri (bar, Dock, island, wallpaper, widgets, panels),
//! one surface of each kind per display, plus the greeter, lock screen and CLI helpers.

#[path = "../shared/battery.rs"]
#[allow(dead_code)]
mod battery;
#[path = "../../../nami/gui/src/clock.rs"]
mod clock;
#[path = "../../../nami/gui/src/bounded.rs"]
#[allow(dead_code)]
mod bounded;
#[path = "../../../nami/gui/src/icons.rs"]
#[allow(dead_code)]
mod icons;
#[path = "../../../nami/gui/src/input.rs"]
#[allow(dead_code)]
mod input;
#[path = "../../../nami/gui/src/tip.rs"]
mod tip;
#[path = "../../../nami/gui/src/look.rs"]
#[allow(dead_code)]
mod look;
#[path = "../../../nami/gui/src/installs.rs"]
#[allow(dead_code)]
mod installs;
#[path = "../../../nami/gui/src/motion.rs"]
#[allow(dead_code)]
mod motion;
#[path = "../../../nami/gui/src/page_times.rs"]
#[allow(dead_code)]
mod page_times;
#[path = "../../../nami/src/file_diff.rs"]
mod file_diff;
#[path = "../../../nami/src/lang.rs"]
#[allow(dead_code, unused_imports)]
mod lang;
#[path = "../../../nami/src/yaml_text.rs"]
#[allow(dead_code)]
mod yaml_text;
#[path = "../../../nami/gui/src/nami.rs"]
#[allow(dead_code)]
mod nami;
#[path = "../shared/component_files.rs"]
#[allow(dead_code)]
mod component_files;
#[path = "../shared/app_icon.rs"]
mod app_icon;
#[path = "../shared/component_box.rs"]
mod component_box;
#[path = "../shared/component_image.rs"]
#[allow(dead_code)]
mod component_image;
#[path = "../shared/component_tree.rs"]
#[allow(dead_code)]
mod component_tree;
#[path = "../shared/component_desktop.rs"]
mod component_desktop;
#[path = "../shared/component_panels.rs"]
mod component_panels;
mod component_values;
mod component_windows;
#[path = "../shared/component_run.rs"]
#[allow(dead_code)]
mod component_run;
#[path = "../shared/component_view.rs"]
#[allow(dead_code)]
mod component_view;
mod component_panel;
mod component_desk;
mod component_screen;
#[path = "../../../nami/gui/src/designs.rs"]
#[allow(dead_code)]
mod designs;
#[path = "../../../nami/gui/src/themes.rs"]
#[allow(dead_code)]
mod themes;
#[path = "../shared/sound.rs"]
#[allow(dead_code)]
mod sound;
#[path = "../shared/shortcuts.rs"]
#[allow(dead_code)]
mod shortcuts;
#[path = "../shared/wall.rs"]
mod wall;
#[path = "../../../nami/src/net.rs"]
#[allow(dead_code)]
mod net;
#[path = "../../../nami/gui/src/online.rs"]
mod online;
#[path = "../../../nami/gui/src/pictures.rs"]
mod pictures;
#[path = "../shared/widget_layout.rs"]
mod widget_layout;
#[path = "../shared/widget_faces.rs"]
mod widget_faces;
#[path = "../shared/pairing.rs"]
#[allow(dead_code)]
mod pairing;
#[path = "../shared/wifi.rs"]
#[allow(dead_code)]
mod wifi;
#[path = "../shared/setup_words.rs"]
mod setup_words;
#[path = "../shared/settings_index.rs"]
#[allow(dead_code)]
mod settings_index;
#[path = "../../../nami/gui/src/levels.rs"]
mod levels;
#[path = "../shared/screen_light.rs"]
mod screen_light;
#[path = "../../../nami/src/bar_items.rs"]
mod bar_items;
#[cfg(test)]
#[path = "../../../nami/src/control_words.rs"]
mod control_words;
#[path = "../shared/control_tiles.rs"]
mod control_tiles;
#[path = "../shared/pods_art.rs"]
#[allow(dead_code)]
mod pods_art;
#[path = "../shared/pods.rs"]
#[allow(dead_code)]
mod pods;
#[path = "../shared/tailscale.rs"]
mod tailscale;
#[path = "../shared/receiving.rs"]
mod receiving;
#[path = "../shared/phone.rs"]
#[allow(dead_code)]
mod phone;
#[path = "../../../nami/gui/src/ui.rs"]
#[allow(dead_code)]
mod ui;
#[path = "../../../nami/gui/src/fit.rs"]
#[allow(dead_code)]
mod fit;

mod accents;
mod airpods;
mod api;
mod all_apps;
mod app_folders;
mod app_menu;
mod apps;
mod bar;
mod bar_keys;
mod calc;
mod calendar;
mod capture;
mod clipboard;
mod commands;
mod controls;
mod corners;
mod desk;
mod desk_layout;
mod dock;
mod eds;
mod emoji;
mod energy;
mod draft;
mod draft_card;
mod extras;
mod file_index;
mod focus;
mod ical;
mod island;
mod keyboard;
#[cfg(target_os = "linux")]
mod text_focus;
mod keys;
mod keys_board;
mod launcher;
mod localsend;
mod login;
#[path = "../../../nami/gui/src/menu.rs"]
mod menu;
mod meters;
mod monitor;
mod newer;
mod niri;
mod notifications;
mod ocr;
mod ocr_words;
mod osd;
mod polkit;
mod power;
mod phones;
mod running;
#[path = "../shared/roles.rs"]
mod roles;
mod session;
mod restack;
mod screen;
mod screens_ask;
mod connect;
mod settings;
mod share_actions;
mod share_apps;
mod share_from;
mod share_components;
mod share_sheet;
mod sounds;
mod start;
mod state;
mod store;
mod surface;
pub fn menu_theme(window: &mut gpui::Window, cx: &mut gpui::App) {
    surface::follow_theme(window, cx);
}
mod switcher;
mod system;
mod trash;
mod text_screen;
mod tray_items;
mod wallpaper;
mod widget_data;
mod widgets;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{App, DisplayId, Entity, WindowHandle};

use state::State;

/// For `NAMI_DESKTOP_TIMES=1` startup timing.
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub static BAR_DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Wakes the main loop at once instead of at the next 1 s tick.
static WAKE: std::sync::Mutex<Option<futures::channel::mpsc::UnboundedSender<()>>> = std::sync::Mutex::new(None);

pub fn look_again() {
    if let Some(wake) = WAKE.lock().ok().as_ref().and_then(|w| w.as_ref()) {
        let _ = wake.unbounded_send(());
    }
}

pub fn mark(what: &'static str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static SAID: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    if *ON.get_or_init(|| std::env::var_os("NAMI_DESKTOP_TIMES").is_some()) && SAID.lock().is_ok_and(|mut s| !s.contains(&what) && { s.push(what); true }) {
        let at = STARTED.get_or_init(std::time::Instant::now).elapsed();
        eprintln!("nami-desktop: {what} at {}ms", at.as_millis());
    }
}

fn main() {
    look::set_type();
    look::color::ON_GLASS.store(true, std::sync::atomic::Ordering::Relaxed);
    STARTED.get_or_init(std::time::Instant::now);
    // Subcommands are sent to the running desktop.
    let said: Vec<String> = std::env::args().skip(1).collect();
    if said.first().is_some_and(|w| w == "setting") {
        let on = settings::read().dock.on;
        println!("{}", if on { "on" } else { "off" });
        return;
    }
    if said.first().is_some_and(|w| w == "app" || w == "apps") {
        // Exit quietly on a closed pipe (`| grep -q`) instead of panicking.
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let mut show = |id: &str, name: &str, icon: Option<&std::path::Path>| writeln!(out, "{id}\t{name}\t{}", icon.map_or("-".into(), |i| i.display().to_string())).is_ok();
        if said[0] == "apps" {
            for e in apps::all() {
                if !show(&e.id, &e.name, e.icon.as_deref()) {
                    return;
                }
            }
        } else {
            let mut known = apps::Apps::default();
            for wanted in &said[1..] {
                let shown = match known.find(wanted) {
                    Some(a) => show(&a.id, &a.name, a.icon.as_deref()),
                    None => show(wanted, "-", None),
                };
                if !shown {
                    return;
                }
            }
        }
        let _ = out.flush();
        return;
    }
    if said.first().is_some_and(|w| w == "dock") {
        let size = |i: usize, or: f32| said.get(i).and_then(|v| v.parse().ok()).unwrap_or(or);
        for line in dock::say(size(1, 1280.), size(2, 800.)) {
            println!("{line}");
        }
        return;
    }
    if said.first().is_some_and(|w| w == "read-text") {
        std::process::exit(ocr::read_text(&said[1..]));
    }
    if said == ["trash"] {
        println!("{}", trash::say());
        return;
    }
    // Both rename their process so lookups of the desktop by name don't match them.
    if said == ["greeter"] {
        unsafe { libc::prctl(libc::PR_SET_NAME, c"nami-greeter".as_ptr()) };
        login::greeter::run();
        return;
    }
    if said.first().is_some_and(|w| w == "session") {
        std::process::exit(session::command(&said[1..]));
    }
    // Keys of namios-niri's, with no nami-desktop running to do them.
    if roles::others_shell().is_some() && (said == ["browser"] || said == ["settings"]) {
        niri::AT_ONCE.store(true, std::sync::atomic::Ordering::Relaxed);
        match said[0].as_str() {
            "browser" => apps::open_browser_now(),
            _ => niri::open_settings_now(""),
        }
        return;
    }
    // Another package's lock screen.
    if said == ["lock"] && roles::others_lock().is_some() {
        power::lock();
        return;
    }
    if said == ["receive"] {
        std::process::exit(localsend::service::run());
    }
    if said.first().is_some_and(|w| w == "send") {
        std::process::exit(localsend::service::send_from_here(&said[1..]));
    }
    if said.len() > 1 && said[0] == "share" {
        let files: Vec<String> = said[1..].iter().map(|f| std::fs::canonicalize(f).map_or_else(|_| f.clone(), |p| p.to_string_lossy().into_owned())).collect();
        if !commands::tell(&format!("share {}", serde_json::to_string(&files).unwrap_or_default())) {
            eprintln!("nami-desktop: it isn't running");
            std::process::exit(1);
        }
        return;
    }
    if said == ["lock-screen"] {
        unsafe { libc::prctl(libc::PR_SET_NAME, c"nami-lock".as_ptr()) };
        login::lock::run();
        return;
    }
    if !said.is_empty() {
        let mut told = said.join(" ");
        // niri passes the text cursor and pointer positions in the environment.
        if matches!(said[0].as_str(), "emoji" | "accents") {
            let env = |name: &str| std::env::var(name).unwrap_or_default();
            told = format!("{told}\t{}\t{}", env("NAMI_TEXT_CURSOR"), env("NAMI_POINTER"));
        }
        if !commands::tell(&told) {
            // No desktop running: start the lock here; the next desktop adopts it (power::find_lock).
            if said == ["lock"] {
                power::lock();
                if !power::wait_locked() {
                    eprintln!("nami-desktop: the screen isn't locked yet");
                }
                return;
            }
            eprintln!("nami-desktop: it isn't running");
            std::process::exit(1);
        }
        // Suspend waits on this.
        if said == ["lock"] && !power::wait_locked() {
            eprintln!("nami-desktop: the screen isn't locked yet");
        }
        return;
    }
    if commands::tell("") {
        return;
    }
    // Locale for the clock's 12/24-hour format.
    unsafe { libc::setlocale(libc::LC_ALL, c"".as_ptr()) };
    // Every display can disappear (monitor sleep, unplug) and the desktop keeps running.
    newer::started();
    mark("asked");
    switcher::start();
    keys::start();
    gpui_platform::application().with_assets(icons::Assets).with_quit_mode(gpui::QuitMode::Explicit).run(|cx: &mut App| {
        mark("gpui");
        // niri holds the boot logo until the desktop is fully up.
        start::watch(cx);
        let fonts = [&include_bytes!("../../../nami/gui/fonts/Geist-Regular.ttf")[..], include_bytes!("../../../nami/gui/fonts/Geist-Medium.ttf"), include_bytes!("../../../nami/gui/fonts/Geist-Light.ttf"), include_bytes!("../../../nami/gui/fonts/Geist-SemiBold.ttf")];
        cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).chain(crate::designs::fonts()).collect()).ok();

        input::bind_keys(cx);

        notifications::start(cx);
        capture::start(cx);
        island::start(cx);
        airpods::start(cx);
        if !look_only() {
            polkit::start(cx);
        }
        // After the first frame: ddcutil brightness detection takes seconds of CPU.
        cx.spawn(async move |cx| {
            for _ in 0..50 {
                if BAR_DRAWN.load(Ordering::Relaxed) {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            controls::preload();
            app_menu::preload();
        })
        .detach();
        apps::look_again();
        // Before extras: its components' widgets follow the windows.
        let state = cx.new(|_| State::default());
        cx.set_global(state::Shared(state.clone()));
        extras::start(cx);
        if keyboard::tablet() {
            keyboard::tablet_mode(true, cx);
        }
        widget_data::start(cx);
        energy::start();

        mark("started its helpers");
        // Otherwise malloc keeps freed memory.
        cx.on_window_closed(|cx, _| give_back(cx)).detach();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs(20)).await;
            let _ = cx.update(give_back);
        })
        .detach();
        // Icons arriving within 250 ms trigger one redraw.
        cx.spawn(async move |cx| {
            let mut made = pictures::changes();
            while made.next().await.is_some() {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                while made.try_recv().is_ok() {}
                let _ = cx.update(|cx| cx.refresh_windows());
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs(20)).await;
            file_index::start();
        })
        .detach();
        cx.spawn(async move |cx| {
            for _ in 0..60 {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if apps::looks() > 0 {
                    break;
                }
            }
            let _ = cx.update(all_apps::warm);
        })
        .detach();

        let mut asked = commands::listen();
        let for_switcher = state.clone();
        cx.spawn(async move |cx| {
            while let Some(told) = asked.next().await {
                let _ = cx.update(|cx| {
                    if let Some(reply) = told.reply {
                        api::answer(&told.line, reply, cx);
                        return;
                    }
                    let what = told.line;
                    match what.as_str() {
                        "launcher" => launcher::toggle(cx),
                        other if look_only() && other.starts_with("launcher look ") => launcher::look_told(&other["launcher look ".len()..], cx),
                        "all-apps" => all_apps::toggle(cx),
                        "notifications" => notifications::toggle_list(cx, false),
                        "controls" => controls::toggle(cx, false),
                        "controls edit" => controls::edit_tiles(cx),
                        "focus" => focus::toggle(cx),
                        "focus-menu" => controls::menu(controls::Menu::Focus, None, false, cx),
                        "battery-menu" => controls::menu(controls::Menu::Battery, None, false, cx),
                        "network-menu" => controls::menu(controls::Menu::Network, None, false, cx),
                        "receiving-menu" => controls::receiving(cx),
                        "sound-menu" => controls::menu(controls::Menu::Sound, None, false, cx),
                        "power" => power::toggle(cx),
                        "power restart" => power::ask_restart(cx),
                        "settings" => niri::open_settings(""),
                        "screen-reader" => {
                            let on = cx.global::<settings::Now>().0.read(cx).screen_reader;
                            settings::set(&["namios", "accessibility", "screen-reader"], serde_json::json!(!on));
                        }
                        "clipboard" => clipboard::toggle(None, false, cx),
                        "processes" => monitor::open(cx),
                        "calendar" => calendar::toggle(cx, false),
                        "build" => niri::open_settings("desktop"),
                        "widgets edit" => widgets::edit(true, cx),
                        "widgets done" => widgets::edit(false, cx),
                        "keyboard" => keyboard::toggle(cx),
                        "tablet on" => keyboard::tablet_mode(true, cx),
                        "tablet off" => keyboard::tablet_mode(false, cx),
                        "keys" => keys::toggle(None, cx),
                        "keys list" => keys::toggle(Some(keys::View::List), cx),
                        other if other == "emoji" || other.starts_with("emoji\t") || other.starts_with("accents ") => {
                            let mut parts = other.split('\t');
                            let what = parts.next().unwrap_or("");
                            let spot = accents::Spot::of(parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                            match what.strip_prefix("accents ") {
                                Some(said) => accents::said(said, spot, cx),
                                None => emoji::toggle(spot, cx),
                            }
                        }
                        "app-menu" => app_menu::open_by_keys(&for_switcher, cx),
                        "desktop-menu" => wallpaper::menu_by_keys(cx),
                        "menu-bar" => bar_keys::toggle(cx),
                        "browser" => apps::open_browser(),
                        "lock" => power::lock(),
                        "newer" => newer::take_over(cx),
                        "capture" => capture::panel(cx),
                        "connect" => connect::show(cx),
                        other if other.starts_with("share ") => share_sheet::show(serde_json::from_str(&other["share ".len()..]).unwrap_or_default(), share_apps::Gets::Them, cx),
                        "share" => share_sheet::selected(cx),
                        "record" => capture::record(false, cx),
                        "text" => capture::take("text", cx),
                        "record area" => capture::record(true, cx),
                        "record stop" => capture::stop(cx),
                        "shot dismiss" => capture::dismiss(cx),
                        other if other.starts_with("component-panel ") => component_panel::toggle(&other["component-panel ".len()..], None, false, cx),
                        // From Settings, whose page of a component is open or has closed.
                        other if other.starts_with("component-open ") => extras::component_open(&other["component-open ".len()..], true),
                        other if other.starts_with("component-closed ") => extras::component_open(&other["component-closed ".len()..], false),
                        other if other.starts_with("timer ") => island::told(&other["timer ".len()..], cx),
                        other if other.starts_with("island ") => island::told_island(&other["island ".len()..], cx),
                        other if other.starts_with("airpods ") => airpods::told(&other["airpods ".len()..], cx),
                        other if other.starts_with("phone ") || other.starts_with("phone\t") => phones::told(&other["phone ".len()..], cx),
                        other if other.starts_with("corner ") => corners::fire(&other["corner ".len()..], cx),
                        // Testing: triggers the watchdog.
                        "stall" => std::thread::sleep(Duration::from_secs(600)),
                        // Testing: checks recovery from a lost Wayland connection.
                        "lose-display" => lose_display(),
                        "switcher" => switcher::press(switcher::Step::Next, &for_switcher, cx),
                        other if other.starts_with("switcher ") => switcher::press(switcher::Step::of(&other["switcher ".len()..]), &for_switcher, cx),
                        other => match other.strip_prefix("screens ") {
                            Some(question) => screens_ask::ask(question, cx),
                            None => osd::press(other, cx),
                        },
                    }
                });
            }
        })
        .detach();

        let mut events = niri::events();
        let from_niri = state.clone();
        cx.spawn(async move |cx| {
            while let Some(event) = events.next().await {
                if let Some(taken) = event.get("ScreenshotCaptured") {
                    let path = taken["path"].as_str().map(str::to_string);
                    // Screenshots from `nami desktop screenshot` get no sound, thumbnail or notification.
                    if api::quiet_shot(path.as_deref()) {
                        continue;
                    }
                    let _ = cx.update(|cx| {
                        sounds::play(sounds::Effect::Shutter, cx);
                        island::shot(path.as_deref(), cx);
                        capture::shot(path.as_deref(), cx);
                    });
                    continue;
                }
                from_niri.update(cx, |state, cx| {
                    if state.niri(event) {
                        cx.notify();
                    }
                });
            }
        })
        .detach();

        let (mut items, ask) = tray_items::start();
        cx.set_global(state::Asking(ask));
        let from_tray = state.clone();
        cx.spawn(async move |cx| {
            while let Some(now) = items.next().await {
                from_tray.update(cx, |state, cx| {
                    state.tray = now;
                    cx.notify();
                });
            }
        })
        .detach();

        let ticking = state.clone();
        let watching = cx.new(|_| settings::read());
        cx.set_global(settings::Now(watching.clone()));
        extras::share_desktop(&state, &watching, cx);
        apply(&watching, settings::read(), true, cx);
        // The main loop also checks every second in case the watch fails.
        sounds::warm();
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            let mut changes = trash::changes();
            while changes.next().await.is_some() {
                let _ = cx.update(|cx| {
                    if trash::emptied(trash::full()) {
                        sounds::play(sounds::Effect::Trash, cx);
                    }
                });
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            let mut bars: HashMap<DisplayId, WindowHandle<bar::Bar>> = HashMap::new();
            let mut islands: HashMap<DisplayId, (gpui::WindowId, WindowHandle<island::Compact>)> = HashMap::new();
            let mut docks: HashMap<(DisplayId, settings::Position), WindowHandle<dock::Dock>> = HashMap::new();
            let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
            if let Ok(mut w) = WAKE.lock() {
                *w = Some(wake);
            }
            let mut walls: HashMap<(DisplayId, wallpaper::Kind), WindowHandle<wallpaper::Wallpaper>> = HashMap::new();
            let mut cards: HashMap<DisplayId, WindowHandle<widgets::Widgets>> = HashMap::new();
            let mut corners = corners::Open::default();
            let sampled = system::sampling();
            if !look_only() {
                running::start();
            }
            let alive = watchdog();
            let mut read_at = None;
            let mut drawn_at = look::scale();
            let mut trash_at = trash::stamp();
            trash::emptied(trash::full());
            mark("first look");
            loop {
                alive.fetch_add(1, Ordering::Relaxed);
                // On a parse error the previous settings stay.
                let changed = settings::modified();
                let _ = cx.update(design_edited);
                if settings::asked_again() || changed != read_at {
                    read_at = changed;
                    match settings::try_read() {
                        Ok(now) => {
                            let _ = cx.update(|cx| apply(&watching, now, false, cx));
                        }
                        // The parser's words go to the journal; Your Setup shows where the mistake is.
                        Err(e) => {
                            eprintln!("settings file: {e}");
                            system::say("Your settings file has an error", "Changes won't apply until it's fixed. Settings › Your Setup shows where.");
                        }
                    }
                }
                let _ = cx.update(|cx| {
                    // Close surfaces so they reopen at the new scale.
                    if drawn_at != look::scale() {
                        drawn_at = look::scale();
                        for window in bars.drain().map(|(_, w)| gpui::AnyWindowHandle::from(w)).chain(docks.drain().map(|(_, w)| w.into())).chain(cards.drain().map(|(_, w)| w.into())).chain(islands.drain().map(|(_, (_, w))| w.into())) {
                            let _ = window.update(cx, |_, window, _| window.remove_window());
                        }
                    }
                    bar_at(&watching, &mut bars, &mut docks, cx);
                    let files = watching.read(cx).desktop_files;
                    walls_on(&mut walls, files, cx);
                    mark("wallpapers opened");
                    widgets_on(&ticking, &watching, &mut cards, cx);
                    let listed = watching.read(cx).components.clone();
                    screens(&ticking, &listed, &mut bars, cx);
                    islands_on(&watching, &bars, &mut islands, cx);
                    mark("bars opened");
                    corners::follow(&mut corners, &bars, cx);
                    if focus::ended(watching.read(cx), focus::seconds_now()) {
                        focus::set(None, cx);
                    }
                    focus::follow(cx);
                    // Fallback for a failed Trash watch.
                    let stamp = trash::stamp();
                    if stamp != trash_at {
                        trash_at = stamp;
                        if trash::emptied(trash::full()) {
                            sounds::play(sounds::Effect::Trash, cx);
                        }
                    }
                    docks_on(&ticking, &watching, &mut docks, cx);
                    mark("docks opened");
                    pictures::forget_replaced(cx);
                });
                let (bar_settings, meters) = cx.update(|cx| {
                    let s = watching.read(cx);
                    (s.bar.clone(), s.bar.processor || s.bar.memory || s.widgets.layout.items.iter().any(|i| i.kind == widget_layout::Kind::System))
                });
                let sample = sampled.lock().map(|s| s.clone()).unwrap_or_default();
                component_desktop::set("processor.now", sample.processor.to_string());
                component_desktop::set("memory.now", sample.memory.to_string());
                let (processor, memory) = meters::remembered();
                component_desktop::set("processor.history", processor);
                component_desktop::set("memory.history", memory);
                let plugged = ticking.update(cx, |state, cx| {
                    let was = state.battery;
                    if state.tick(&sample, &bar_settings, meters) {
                        cx.notify();
                    }
                    state.battery.filter(|now| now.charging && was.is_some_and(|b| !b.charging))
                });
                if let Some(b) = plugged {
                    let _ = cx.update(|cx| {
                        sounds::play(sounds::Effect::Plugged, cx);
                        island::charging(b.percent, cx);
                    });
                }
                futures::future::select(cx.background_executor().timer(Duration::from_secs(1)), woken.next()).await;
            }
        })
        .detach();
    });
}

/// Debounced 3 s: several windows may close at once, and one may reopen.
pub fn give_back(cx: &mut App) {
    static CLOSED: AtomicU64 = AtomicU64::new(0);
    let this = CLOSED.fetch_add(1, Ordering::Relaxed) + 1;
    let background = cx.background_executor().clone();
    cx.background_executor()
        .spawn(async move {
            background.timer(Duration::from_secs(3)).await;
            if CLOSED.load(Ordering::Relaxed) == this {
                #[cfg(target_env = "gnu")]
                {
                    let at = std::time::Instant::now();
                    unsafe { libc::malloc_trim(0) };
                    // malloc_trim locks each arena while it runs.
                    if at.elapsed() > Duration::from_millis(5) {
                        eprintln!("nami-desktop: giving back memory took {}ms", at.elapsed().as_millis());
                    }
                }
            }
        })
        .detach();
}

/// The person's own design or theme, its file changed: the setting still says the same name.
fn design_edited(cx: &mut App) {
    type Stamps = [Option<std::time::SystemTime>; 2];
    static SEEN: std::sync::Mutex<Stamps> = std::sync::Mutex::new([None; 2]);
    let Some((design, theme, accent)) = cx.try_global::<settings::Now>().map(|n| n.0.read(cx)).map(|s| (s.design.clone(), s.theme.clone(), s.accent.clone())) else { return };
    let stamps = [design.as_deref().and_then(designs::changed), theme.as_deref().and_then(themes::changed)];
    let Ok(mut seen) = SEEN.lock() else { return };
    if stamps == *seen {
        return;
    }
    *seen = stamps;
    themes::apply(theme.as_deref(), accent.as_deref(), design.as_deref());
    designs::apply(design.as_deref());
    settings::read_again();
    cx.refresh_windows();
}

/// niri restarts the desktop. Sleeps pause during suspend, so sleep doesn't trigger it.
fn watchdog() -> Arc<AtomicU64> {
    let alive = Arc::new(AtomicU64::new(0));
    let watched = alive.clone();
    std::thread::spawn(move || {
        let (mut was, mut still) = (0, 0);
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let now = watched.load(Ordering::Relaxed);
            still = if now == was { still + 1 } else { 0 };
            was = now;
            if still >= 12 {
                eprintln!("nami-desktop: stuck for a minute; starting over");
                unsafe { libc::_exit(1) };
            }
        }
    });
    alive
}

/// Simulates niri dropping the client after a protocol error.
fn lose_display() {
    let Some(name) = std::env::var_os("WAYLAND_DISPLAY") else { return };
    let path = std::path::Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(name);
    for entry in std::fs::read_dir("/proc/self/fd").into_iter().flatten().flatten() {
        let Some(fd) = entry.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        let mut length = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
        if unsafe { libc::getpeername(fd, (&raw mut address).cast(), &mut length) } != 0 || address.sun_family != libc::AF_UNIX as libc::sa_family_t {
            continue;
        }
        let peer: Vec<u8> = address.sun_path.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        if std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()) == peer.as_slice() {
            unsafe { libc::shutdown(fd, libc::SHUT_RDWR) };
        }
    }
}

/// Does nothing when off at startup; pkill is the fallback for quitting.
fn screen_reader(on: bool, first: bool) {
    if !on && first {
        return;
    }
    std::thread::spawn(move || {
        let me = std::env::var("USER").unwrap_or_default();
        // `.orca-wrapped` when started through its Nix wrapper.
        let pattern = "(^|/)\\.?orca(-wrapped)?( |$)";
        let running = !bounded::text("pgrep", &["-u", &me, "-f", pattern], Duration::from_secs(2)).trim().is_empty();
        if on && !running {
            // Via niri, so it runs as a normal app in the session.
            niri::spawn("orca --replace");
        } else if !on && running {
            if bounded::output(std::process::Command::new("orca").arg("--quit"), Duration::from_secs(5)).is_none_or(|o| !o.status.success()) {
                bounded::text("pkill", &["-u", &me, "-f", pattern], Duration::from_secs(2));
            }
        }
    });
}

/// Debug builds only: draw for screenshots in a nested niri, leaving session helpers alone.
fn look_only() -> bool {
    cfg!(debug_assertions) && std::env::var_os("NAMI_DESKTOP_LOOK_ONLY").is_some()
}

/// So a restarted desktop doesn't launch startup apps again.
fn first_in_session() -> bool {
    let (Some(dir), Some(niri)) = (std::env::var_os("XDG_RUNTIME_DIR"), std::env::var("NIRI_SOCKET").ok()) else { return true };
    let mark = std::path::Path::new(&dir).join("nami-desktop-session");
    if std::fs::read_to_string(&mark).is_ok_and(|was| was == niri) {
        return false;
    }
    let _ = std::fs::write(mark, niri);
    true
}

fn widgets_on(state: &Entity<State>, settings_now: &Entity<settings::Settings>, cards: &mut HashMap<DisplayId, WindowHandle<widgets::Widgets>>, cx: &mut App) {
    let wanted = settings_now.read(cx).widgets.clone();
    let any = !wanted.layout.items.is_empty() || widgets::editing(cx);
    let displays = cx.displays();
    cards.retain(|id, window| {
        let keep = any && displays.iter().any(|d| d.id() == *id) && alive(*window, cx);
        if !keep {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        keep
    });
    if any {
        for display in displays {
            let key = display.id();
            if !cards.contains_key(&key) {
                if let Some(window) = widgets::open(state.clone(), display.as_ref(), false, cx) {
                    cards.insert(key, window);
                }
            }
        }
    }
}

/// Plus one behind its workspaces (overview); toggling `files` recreates the surface.
fn walls_on(walls: &mut HashMap<(DisplayId, wallpaper::Kind), WindowHandle<wallpaper::Wallpaper>>, files: bool, cx: &mut App) {
    use wallpaper::Kind;
    let displays = cx.displays();
    let main = desk::main_display(&displays).map(|d| d.id());
    let wanted = |id: DisplayId| if files && Some(id) == main { Kind::Files } else { Kind::Plain };
    walls.retain(|(id, kind), window| {
        let there = displays.iter().any(|d| d.id() == *id) && alive(*window, cx) && (*kind == Kind::Backdrop || *kind == wanted(*id));
        if !there {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        there
    });
    for display in displays {
        for kind in [wanted(display.id()), Kind::Backdrop] {
            if !walls.contains_key(&(display.id(), kind)) {
                if let Some(window) = wallpaper::open(display.as_ref(), kind, cx) {
                    walls.insert((display.id(), kind), window);
                }
            }
        }
    }
}

/// A display replugged within a tick keeps its id, but niri has closed its surfaces.
pub(crate) fn alive<V: 'static>(window: WindowHandle<V>, cx: &mut App) -> bool {
    window.update(cx, |_, _, _| ()).is_ok()
}

/// The bar's edge as it's set. At another, the bars are opened again, and what else keeps room after them.
fn bar_at(settings_now: &Entity<settings::Settings>, bars: &mut HashMap<DisplayId, WindowHandle<bar::Bar>>, docks: &mut HashMap<(DisplayId, settings::Position), WindowHandle<dock::Dock>>, cx: &mut App) {
    if !bar::put_at_bottom(settings_now.read(cx).bar.bottom) || bars.is_empty() {
        return;
    }
    for (_, window) in bars.drain() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    for (_, window) in docks.drain() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    component_screen::after_the_bar(cx);
    cx.refresh_windows();
}

fn screens(state: &Entity<State>, listed: &[String], bars: &mut HashMap<DisplayId, WindowHandle<bar::Bar>>, cx: &mut App) {
    // (None while a component stands in the bar's place.)
    let displays = if component_screen::in_place_of_the_bar(listed, cx) { Vec::new() } else { cx.displays() };
    // Not at startup: `controls::preload` does it then.
    let had = bars.len();
    if had > 0 && !displays.is_empty() && (displays.len() != had || displays.iter().any(|d| !bars.contains_key(&d.id()))) {
        controls::screens_changed();
    }
    bars.retain(|id, window| {
        let there = displays.iter().any(|d| d.id() == *id) && alive(*window, cx);
        if !there {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        there
    });
    for display in displays {
        if !bars.contains_key(&display.id()) {
            if let Some(window) = bar::open(state.clone(), display.as_ref(), cx) {
                bars.insert(display.id(), window);
            }
        }
    }
}

/// Opened after its bar so it stacks above.
fn islands_on(settings_now: &Entity<settings::Settings>, bars: &HashMap<DisplayId, WindowHandle<bar::Bar>>, islands: &mut HashMap<DisplayId, (gpui::WindowId, WindowHandle<island::Compact>)>, cx: &mut App) {
    let on = settings_now.read(cx).bar.live.on && !component_screen::in_place_of_the_island(cx);
    islands.retain(|id, (bar, window)| {
        let keep = on && bars.get(id).is_some_and(|b| b.window_id() == *bar) && alive(*window, cx);
        if !keep {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        keep
    });
    if !on {
        return;
    }
    for display in cx.displays() {
        let id = display.id();
        let Some(bar) = bars.get(&id) else { continue };
        if !islands.contains_key(&id) {
            if let Some(window) = island::open_compact(display.as_ref(), cx) {
                islands.insert(id, (bar.window_id(), window));
            }
        }
    }
}

/// A position change recreates it.
fn docks_on(state: &Entity<State>, settings_now: &Entity<settings::Settings>, docks: &mut HashMap<(DisplayId, settings::Position), WindowHandle<dock::Dock>>, cx: &mut App) {
    let s = settings_now.read(cx).dock.clone();
    let listed = settings_now.read(cx).components.clone();
    let own = !component_screen::on(s.position, &listed, cx) && s.on;
    let displays = cx.displays();
    docks.retain(|(id, position), window| {
        let keep = own && *position == s.position && displays.iter().any(|d| d.id() == *id) && alive(*window, cx);
        if !keep {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        keep
    });
    if own {
        for display in displays {
            let key = (display.id(), s.position);
            if !docks.contains_key(&key) {
                if let Some(window) = dock::open(state.clone(), settings_now.clone(), display.as_ref(), cx) {
                    docks.insert(key, window);
                }
            }
        }
    }
}

/// What the settings change beyond this program's own windows: niri, sound, the theme for apps, what
/// starts at login. For `nami-desktop session` too, where the shell is another package's. `had`: the
/// settings before, or none at the start.
fn settle(had: Option<&settings::Settings>, now: &settings::Settings) {
    let first = had.is_none();
    let had = had.unwrap_or(now);
    running::follow(now);
    // Kept applied as the volume changes later.
    sound::want(now.balance);
    sound::amplify(now.over_amplification);
    if !first && had.over_amplification && !now.over_amplification {
        std::thread::spawn(|| {
            sound::back_to_full();
            system::sound_changed();
        });
    }
    if (first && now.balance != 0.) || had.balance != now.balance {
        let balance = now.balance;
        std::thread::spawn(move || sound::apply(balance));
    }
    if first || had.niri != now.niri {
        settings::tell_niri(&now.niri);
    }
    if first || had.theme != now.theme || had.design != now.design || had.accent != now.accent || had.glass != now.glass || had.apps_glass != now.apps_glass || had.lens != now.lens {
        themes::apply(now.theme.as_deref(), now.accent.as_deref(), now.design.as_deref());
        settings::tell_look(now.theme.as_deref(), now.accent.as_deref(), now.design.as_deref(), now.glass, now.apps_glass, !first);
    }
    if first || had.icons != now.icons {
        settings::tell_icons(now.icons.theme.as_deref(), !first);
        if app_icon::set_own(now.icons.clone()) {
            apps::look_again();
        }
    }
    if first || had.default_apps != now.default_apps {
        settings::tell_default_apps(&now.default_apps);
    }
    if first || had.dconf != now.dconf {
        let wanted = now.dconf.clone();
        std::thread::spawn(move || {
            for (key, value) in &wanted {
                bounded::text("dconf", &["write", key, value], Duration::from_secs(5));
            }
            // For X11 and Qt apps started outside niri; niri sets it for what it spawns.
            if let Some((_, size)) = wanted.iter().find(|(key, _)| *key == "/org/gnome/desktop/interface/cursor-size") {
                bounded::text("systemctl", &["--user", "set-environment", &format!("XCURSOR_SIZE={size}")], Duration::from_secs(5));
            }
        });
    }
    if first && first_in_session() {
        for app in &now.startup {
            apps::start_id(app);
        }
    }
    if first || had.screen_reader != now.screen_reader {
        screen_reader(now.screen_reader, first);
    }
    // `auto` is handled in `running`.
    if (first || had.look != now.look) && matches!(now.look.as_deref(), Some("dark") | Some("light")) {
        controls::set_dark(now.look.as_deref() == Some("dark"));
    }
}

fn apply(settings_now: &Entity<settings::Settings>, now: settings::Settings, first: bool, cx: &mut App) {
    let had = settings_now.read(cx).clone();
    settle((!first).then_some(&had), &now);
    if first || had.scale != now.scale {
        look::set_scale(now.scale);
        cx.refresh_windows();
    }
    if first || had.design != now.design {
        designs::apply(now.design.as_deref());
        cx.refresh_windows();
    }
    crate::component_run::follow_clock(Some(&now.bar.clock));
    cx.set_reduce_motion(designs::still(now.design.as_deref(), now.still));
    crate::motion::set_reduced(now.reduce_motion);
    if first || had.theme != now.theme || had.design != now.design || had.accent != now.accent || had.glass != now.glass || had.apps_glass != now.apps_glass || had.lens != now.lens {
        // Every surface reads its transparency here; apps follow "Frosted glass in apps".
        look::set_glass(now.material());
        look::set_lens(now.lens);
        cx.refresh_windows();
    }
    extras::follow(&now, cx);
    phones::follow(now.phone, cx);
    widget_data::follow(&now.widgets.layout, cx);
    settings_now.update(cx, |s, cx| {
        *s = now;
        cx.notify();
    });
    focus::follow(cx);
}
