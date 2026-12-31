//! Components in the island. One is shown from when a program of its package asks for it
//! (`nami-desktop island show <component>`), and asked again when that says something has changed,
//! until its `island` block has nothing in it. In between nothing of it runs.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::App;
use serde_json::Value;

use crate::component_files::{self, From, Component};
use crate::component_run::{self, Heard, Place, Running};
use crate::component_tree::IslandLine;

/// More at once isn't a person's.
const MOST: usize = 4;

pub struct Shown {
    /// Of this time it's shown.
    pub run: u32,
    id: String,
    pub name: String,
    /// None: it hasn't said anything yet.
    pub line: Option<IslandLine>,
    running: Running,
    /// Told of a change that it may have missed as it ended.
    told: Option<Instant>,
}

/// One the person has on and has allowed what it asks for. The system's came with a package an
/// administrator installed, which could do as much without a component.
fn found(id: &str, on: &[String]) -> Option<Component> {
    let p = component_files::all().into_iter().find(|p| p.id == id)?;
    let program = p.program.as_ref().filter(|p| p.island)?;
    (p.from == From::Bundled || p.on(on) && component_files::is_allowed(id, &program.access)).then_some(p)
}

pub fn show(id: &str, cx: &mut App) {
    let Some(island) = super::shared(cx) else { return };
    let (is_shown, full) = island.update(cx, |i, _| {
        let full = i.components.len() >= MOST;
        let shown = i.components.iter_mut().find(|p| p.id == id);
        let is_shown = shown.is_some();
        if let Some(p) = shown {
            p.told = Some(Instant::now());
            p.running.again();
        }
        (is_shown, full)
    });
    if is_shown || full || Path::new(id).components().count() != 1 {
        return;
    }
    let (id, on) = (id.to_string(), cx.global::<crate::settings::Now>().0.read(cx).components.clone());
    let (say, mut heard) = futures::channel::mpsc::unbounded();
    cx.spawn(async move |cx| {
        let started = cx.background_executor().spawn(async move {
            let component = found(&id, &on)?;
            let said = Arc::new(move |h| drop(say.unbounded_send(h)));
            match component_run::start(&component, Place::Island, None, &[], said) {
                Ok(running) => Some((component, running)),
                Err(why) => {
                    eprintln!("nami-desktop: the component {id}: {why}");
                    None
                }
            }
        }).await;
        let Some((component, running)) = started else { return };
        static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let run = RUNS.fetch_add(1, Ordering::Relaxed);
        let (id, name) = (component.id, component.name);
        let added = island.update(cx, |i, _| {
            // Asked for twice before the first had started.
            let new = !i.components.iter().any(|p| p.id == id);
            if new {
                i.components.push(Shown { run, id: id.clone(), name: name.clone(), line: None, running, told: None });
            }
            new
        });
        if !added {
            return;
        }
        let mut again = false;
        while let Some(h) = heard.next().await {
            match h {
                Heard::Island(Some(line)) => {
                    let ticks = line.ticks();
                    island.update(cx, |i, cx| {
                        if let Some(p) = i.components.iter_mut().find(|p| p.run == run) {
                            (p.line, p.told) = (Some(line), None);
                            cx.notify();
                        }
                    });
                    if ticks {
                        cx.update(tick);
                    }
                }
                Heard::Island(None) => {
                    again = island.read_with(cx, |i, _| i.components.iter().any(|p| p.run == run && p.told.is_some_and(|t| t.elapsed() < Duration::from_secs(1))));
                    break;
                }
                Heard::Notify(title, text) => cx.update(|cx| crate::notifications::post(&name, title, text, None, cx)),
                Heard::Wrong(why) => {
                    eprintln!("nami-desktop: the component {id}: {why}");
                    break;
                }
                _ => {}
            }
        }
        island.update(cx, |i, cx| {
            i.components.retain(|p| p.run != run);
            cx.notify();
        });
        // Once: this one has been told nothing.
        if again {
            cx.update(|cx| show(&id, cx));
        }
    })
    .detach();
}

/// A press on it: whether it does something.
pub fn pressed(run: u32, what: Option<&str>, cx: &mut App) -> bool {
    let Some(island) = super::shared(cx) else { return false };
    island.update(cx, |i, _| {
        let Some(p) = i.components.iter_mut().find(|p| p.run == run) else { return false };
        let id = match what {
            Some(button) => Some(button.to_string()),
            None => p.line.as_ref().and_then(|l| l.click.clone()),
        };
        id.map(|id| p.running.event(&id, &Value::Null)).is_some()
    })
}

/// Drawn each second for as long as one shows a time.
fn tick(cx: &mut App) {
    static TICKING: AtomicBool = AtomicBool::new(false);
    let Some(island) = super::shared(cx) else { return };
    if TICKING.swap(true, Ordering::Relaxed) {
        return;
    }
    cx.spawn(async move |cx| {
        while island.read_with(cx, |i, _| i.components.iter().any(|p| p.line.as_ref().is_some_and(IslandLine::ticks))) {
            let part = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
            cx.background_executor().timer(Duration::from_nanos(1_005_000_000 - u64::from(part))).await;
            island.update(cx, |_, cx| cx.notify());
        }
        TICKING.store(false, Ordering::Relaxed);
    })
    .detach();
}
