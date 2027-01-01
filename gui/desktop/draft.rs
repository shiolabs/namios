//! What's being made in Settings › Desktop, on the desktop as it's written: a component in its
//! place over the windows, a design and a theme on everything. So is what `nami desktop preview`
//! shows from a terminal. It's there for as long as the connection it came on is held.

use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use gpui::{App, Global};
use serde_json::{Value, json};

use crate::component_files::{self, From};
use crate::component_run::{Functions, Trial};
use crate::{designs, settings, themes};

/// Counts the versions: the end of one that was replaced takes nothing away.
#[derive(Default)]
struct Version(u64);
impl Global for Version {}

/// `dir`, a component's folder, and `of`, the component it's a new version of. `design` and
/// `theme`, those files' text. `user`, a user.nami as it would be: its looks are shown. `ask`, who
/// asks and what it is: the person is asked on the desktop, and the answer goes back.
pub fn show(asked: &Value, reply: UnixStream, cx: &mut App) {
    let placed = put(asked, cx);
    let version = cx.default_global::<Version>().0 + 1;
    cx.set_global(Version(version));
    let gone = reply.try_clone();
    let ask = asked["ask"].is_object().then(|| reply.try_clone().ok()).flatten();
    crate::api::send(reply, json!({ "ok": { "shown": true, "placed": placed } }));
    match ask {
        Some(to) => crate::draft_card::open(asked.clone(), to, cx),
        None => crate::draft_card::close(cx),
    }
    let Ok(mut gone) = gone else { return };
    let (say, heard) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _ = gone.set_read_timeout(None);
        let _ = std::io::Read::read(&mut gone, &mut [0u8; 1]);
        let _ = say.send(());
    });
    cx.spawn(async move |cx| {
        let _ = heard.await;
        let _ = cx.update(|cx| {
            if cx.default_global::<Version>().0 == version {
                away(cx);
                crate::draft_card::close(cx);
            }
        });
    })
    .detach();
}

/// The desktop as the draft has it. False: it has a component that isn't on the screen itself (an
/// item in the bar, a widget, a page in Settings).
pub fn put(asked: &Value, cx: &mut App) -> bool {
    let design = asked["design"].as_str().and_then(|t| designs::from_text("draft", t));
    let theme = asked["theme"].as_str().and_then(|t| themes::from_text("draft", t));
    let component = asked["dir"].as_str().map(PathBuf::from).and_then(|dir| {
        let c = component_files::read_saying(dir.clone(), From::Own, &mut Vec::new())?;
        // It gets what's on the computer only if that stays there; else a trial's. So does one that is
        // drawn while something is open: that isn't, and it would have nothing to show.
        let trial = c.program.as_ref().is_some_and(|p| !p.access.stays_here() || p.program.screen_at.called()).then(|| Trial { data: dir.join(".trial"), live: false, at: None, functions: Functions::Recorded });
        if let Some(t) = &trial {
            let _ = std::fs::create_dir_all(&t.data);
        }
        c.program.as_ref().is_some_and(|p| p.screen || p.dock).then_some((c, asked["of"].as_str().map(String::from), trial))
    });
    let placed = component.is_some() || asked["dir"].is_null();
    crate::component_screen::draft(component, cx);
    user(asked["user"].as_str());
    look(design, theme, cx);
    placed
}

/// The desktop as it is without the draft.
pub fn away(cx: &mut App) {
    crate::component_screen::draft(None, cx);
    user(None);
    look(None, None, cx);
}

/// Whether the desktop was dark before the draft: a file that doesn't say has nothing to go back to.
static WAS_DARK: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

fn user(text: Option<&str>) {
    settings::draft(text);
    let Ok(mut was) = WAS_DARK.lock() else { return };
    if text.is_some() {
        was.get_or_insert_with(|| crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed));
    } else if let Some(dark) = was.take()
        && !matches!(settings::read().look.as_deref(), Some("dark") | Some("light"))
    {
        crate::controls::set_dark(dark);
    }
}

fn look(design: Option<designs::Design>, theme: Option<themes::Theme>, cx: &mut App) {
    designs::draft(design);
    themes::draft(theme.as_ref());
    let Some(now) = cx.try_global::<settings::Now>().map(|n| n.0.read(cx).clone()) else { return };
    themes::apply(now.theme.as_deref(), now.accent.as_deref(), now.design.as_deref());
    designs::apply(now.design.as_deref());
    cx.set_reduce_motion(designs::still(now.design.as_deref(), now.still));
    // (Glass follows the design.)
    settings::read_again();
    cx.refresh_windows();
}
