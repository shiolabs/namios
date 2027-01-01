//! `nami-gui page-picture <settings page> <out.png> [--dark] [--tall N] [--about COMPONENT] [--adding] [--more] [--blocks] [--icon-of APP] [--agent choose|missing|sign-in] [--wait SECONDS]`: a page of Settings, drawn without a
//! compositor. For development (the component-preview feature).

use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext, HeadlessAppContext, px, size};

use crate::Shell;

pub fn command(args: &[String]) -> bool {
    let [cmd, page, out, rest @ ..] = args else { return false };
    if cmd != "page-picture" {
        return false;
    }
    let value = |name: &str| rest.iter().position(|a| a == name).and_then(|i| rest.get(i + 1));
    crate::look::color::DARK.store(rest.iter().any(|a| a == "--dark"), std::sync::atomic::Ordering::Relaxed);
    let fonts = Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Geist"));
    let mut cx = HeadlessAppContext::with_platform(fonts, Arc::new(crate::icons::Assets), gpui_platform::current_headless_renderer);
    cx.allow_parking();
    cx.update(|cx| {
        let fonts = [&include_bytes!("../../nami/gui/fonts/Geist-Regular.ttf")[..], include_bytes!("../../nami/gui/fonts/Geist-Medium.ttf"), include_bytes!("../../nami/gui/fonts/Geist-Light.ttf"), include_bytes!("../../nami/gui/fonts/Geist-SemiBold.ttf"), include_bytes!("../../nami/gui/fonts/Geist-Bold.ttf")];
        cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).chain(crate::designs::fonts()).collect()).expect("nami-gui's fonts");
    });
    let shell = cx.update(|cx| cx.new(Shell::new));
    let shown = shell.clone();
    let tall = value("--tall").and_then(|t| t.parse().ok()).unwrap_or(900.);
    let window = cx.open_window(size(px(1000.), px(tall)), move |_, _| shown).expect("a window");
    // What the page reads is read in threads: heard for a second, then two with the page open.
    let (mut i, mut since) = (0, 0);
    // (The community's list and its pictures come from the network.)
    let rest_for = if rest.iter().any(|a| a == "--adding" || a == "--more") { 300 } else { value("--wait").and_then(|t| t.parse().ok()).unwrap_or(2usize) * 20 };
    while since < rest_for && i < 900 + rest_for {
        i += 1;
        // (A busy computer takes longer.)
        if i > 20 && shell.read_with(&cx, |s, _| s.os.settings.live.loaded) {
            since += 1;
        }
        if i == 20 {
            cx.update(|cx| shell.update(cx, |s, cx| {
                crate::namios::pages::preferences::go_asked(s, page, cx);
                s.os.gallery.about = value("--about").cloned();
                s.os.gallery.adding = rest.iter().any(|a| a == "--adding");
                s.os.studio.blocks = rest.iter().any(|a| a == "--blocks");
                s.os.studio.more = rest.iter().any(|a| a == "--more");
                if let Some(what) = value("--agent") {
                    crate::namios::pages::agent::picture(s, what, cx);
                }
                if let Some(app) = rest.iter().position(|a| a == "--icon-of").and_then(|i| rest.get(i + 1)) {
                    s.os.settings.icons = crate::namios::pages::app_icons::Open::at(app);
                }
            }));
        }
        std::thread::sleep(Duration::from_millis(50));
        cx.advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("the window");
    }
    match cx.capture_screenshot(window.into()) {
        Ok(p) => p.save(out).expect("the picture"),
        Err(e) => eprintln!("it couldn't be drawn: {e}"),
    }
    // (Threads of the page's may wait for more.)
    std::process::exit(0)
}
