//! What's being made in Settings › Appearance, on the desktop as it's written: a component in its
//! place over the windows, a design and a theme on everything. It's there for as long as Settings
//! holds the connection it came on.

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
/// `theme`, those files' text.
pub fn show(asked: &Value, reply: UnixStream, cx: &mut App) {
    let design = asked["design"].as_str().and_then(|t| designs::from_text("draft", t));
    let theme = asked["theme"].as_str().and_then(|t| themes::from_text("draft", t));
    let component = asked["dir"].as_str().map(PathBuf::from).and_then(|dir| {
        let c = component_files::read_saying(dir.clone(), From::Own, &mut Vec::new())?;
        // It gets what's on the computer only if that stays there; else a trial's.
        let trial = c.program.as_ref().is_some_and(|p| !p.access.stays_here()).then(|| Trial { data: dir.join(".trial"), live: false, at: None, functions: Functions::Recorded });
        if let Some(t) = &trial {
            let _ = std::fs::create_dir_all(&t.data);
        }
        c.program.as_ref().is_some_and(|p| p.screen || p.dock).then_some((c, asked["of"].as_str().map(String::from), trial))
    });
    crate::component_screen::draft(component, cx);
    let version = cx.default_global::<Version>().0 + 1;
    cx.set_global(Version(version));
    look(design, theme, cx);
    let gone = reply.try_clone();
    crate::api::send(reply, json!({ "ok": {} }));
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
                crate::component_screen::draft(None, cx);
                look(None, None, cx);
            }
        });
    })
    .detach();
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
