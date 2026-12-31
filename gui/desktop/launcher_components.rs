//! Components' results in Search. Each component with a `launcher` block that's on and allowed runs
//! from the first letter typed until Search closes. It gets what's typed once it has answered for
//! what was typed before, so a slow one never has a queue, and Search waits for none of them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures::StreamExt;
use gpui::{App, Context};
use serde_json::Value;

use super::Launcher;
use crate::component_files::{self, Access, From, Component};
use crate::component_run::{self, Heard, Place, Running};
use crate::component_tree::{Node, Row};

/// Of one component, and of all of them.
const EACH: usize = 3;
pub const MOST: usize = 5;
/// Rows for what was typed before go when there's no answer by then.
const OLD: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, PartialEq)]
pub struct Result {
    pub component: String,
    /// The component's own name.
    pub name: String,
    pub row: Row,
}

struct One {
    component: Component,
    running: Option<Running>,
    /// It has shown something, so it has its program and takes a query.
    ready: bool,
    rows: Vec<Row>,
    /// The number of the last query sent and of the last answered.
    sent: u64,
    done: Arc<AtomicU64>,
    /// Typed while it was busy.
    next: Option<String>,
}

#[derive(Default)]
pub struct Components {
    /// None: not looked for yet.
    all: Option<Vec<One>>,
}

impl Components {
    pub fn results(&self) -> Vec<Result> {
        let of = |o: &One| o.rows.iter().take(EACH).map(|row| Result { component: o.component.id.clone(), name: o.component.name.clone(), row: row.clone() }).collect::<Vec<_>>();
        self.all.iter().flatten().flat_map(of).take(MOST).collect()
    }
}

fn rows(nodes: Vec<Node>) -> Vec<Row> {
    nodes.into_iter().flat_map(|n| match n { Node::Row(r) => vec![r], Node::List { items, .. } => items, _ => Vec::new() }).collect()
}

/// One that the computer's packages have runs without being asked for when nothing typed can
/// leave it: no network, commands or files. Any other is turned on and allowed by the person.
fn may(p: &Component, on: &[String]) -> bool {
    let Some(x) = p.program.as_ref().filter(|x| x.launcher) else { return false };
    (p.from == From::Bundled && x.access == Access { typed: true, ..Default::default() }) || (p.on(on) && component_files::is_allowed(&p.id, &x.access))
}

impl Launcher {
    /// What's typed now, to each component.
    pub(super) fn ask_components(&mut self, query: &str, cx: &mut Context<Self>) {
        if query.is_empty() {
            self.components.all.iter_mut().flatten().for_each(|o| o.rows.clear());
            return;
        }
        let Some(all) = &mut self.components.all else {
            self.components.all = Some(Vec::new());
            self.find_components(cx);
            return;
        };
        for i in 0..all.len() {
            Self::send(all, i, query, cx);
        }
        let asked = self.asked;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OLD).await;
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                let mut gone = false;
                for o in this.components.all.iter_mut().flatten().filter(|o| o.done.load(Ordering::Relaxed) < o.sent || o.next.is_some()) {
                    gone |= !std::mem::take(&mut o.rows).is_empty();
                }
                if gone {
                    let query = this.last_query.clone();
                    this.arrange(&query, cx);
                }
            });
        })
        .detach();
    }

    fn find_components(&mut self, cx: &mut Context<Self>) {
        let on = cx.global::<crate::settings::Now>().0.read(cx).components.clone();
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move {
                component_files::all().into_iter().filter(|p| may(p, &on)).collect::<Vec<_>>()
            }).await;
            let _ = this.update(cx, |this, cx| {
                let query = this.last_query.clone();
                let mut all: Vec<One> = found.into_iter().map(|component| One { component, running: None, ready: false, rows: Vec::new(), sent: 0, done: Arc::default(), next: None }).collect();
                if !query.is_empty() {
                    for i in 0..all.len() {
                        Self::send(&mut all, i, &query, cx);
                    }
                }
                this.components.all = Some(all);
            });
        })
        .detach();
    }

    /// Started when it isn't running.
    fn send(all: &mut [One], i: usize, query: &str, cx: &mut Context<Self>) {
        let one = &mut all[i];
        if one.running.is_none() {
            let (say, mut heard) = futures::channel::mpsc::unbounded();
            let done = one.done.clone();
            let told = Arc::new(move |h: Heard| {
                if let Heard::View(_, is) = &h {
                    done.store(is.done, Ordering::Relaxed);
                }
                drop(say.unbounded_send(h));
            });
            match component_run::start(&one.component, Place::Launcher, None, &[], told) {
                Ok(r) => (one.running, one.ready, one.sent) = (Some(r), false, 0),
                Err(why) => return eprintln!("nami-desktop: the component {}: {why}", one.component.id),
            }
            one.done.store(0, Ordering::Relaxed);
            let (id, name) = (one.component.id.clone(), one.component.name.clone());
            cx.spawn(async move |this, cx| {
                while let Some(h) = heard.next().await {
                    match h {
                        Heard::View(nodes, is) => {
                            let _ = this.update(cx, |this, cx| this.component_said(&id, rows(nodes), is.done, cx));
                        }
                        // (Also once Search has closed: a press does its steps to the end.)
                        Heard::Notify(title, text) => cx.update(|cx| crate::notifications::post(&name, title, text, None, cx)),
                        Heard::Wrong(why) => {
                            eprintln!("nami-desktop: the component {id}: {why}");
                            // Not again before Search opens the next time.
                            let _ = this.update(cx, |this, cx| {
                                this.components.all.iter_mut().flatten().for_each(|o| if o.component.id == id { o.rows.clear() });
                                this.components.all.iter_mut().for_each(|a| a.retain(|o| o.component.id != id));
                                let query = this.last_query.clone();
                                this.arrange(&query, cx);
                            });
                            return;
                        }
                        _ => {}
                    }
                }
            })
            .detach();
        }
        if !one.ready || one.done.load(Ordering::Relaxed) < one.sent {
            one.next = Some(query.to_string());
            return;
        }
        if let Some(r) = &mut one.running {
            one.sent = r.query(query);
        }
    }

    fn component_said(&mut self, id: &str, rows: Vec<Row>, done: u64, cx: &mut Context<Self>) {
        let query = self.last_query.clone();
        let Some(one) = self.components.all.iter_mut().flatten().find(|o| o.component.id == id) else { return };
        one.ready = true;
        // Something was typed since.
        if done < one.sent {
            return;
        }
        if let Some(next) = one.next.take() {
            if let Some(r) = &mut one.running {
                one.sent = r.query(&next);
            }
            return;
        }
        if done > 0 && !query.is_empty() && one.rows != rows {
            one.rows = rows;
            self.arrange(&query, cx);
        }
    }

    /// Does a result's click, and lets its component finish that after Search has closed.
    pub(super) fn press_result(&mut self, result: &Result, cx: &mut App) -> bool {
        let Some(id) = &result.row.id else { return false };
        let Some(one) = self.components.all.iter_mut().flatten().find(|o| o.component.id == result.component) else { return false };
        let Some(mut running) = one.running.take() else { return false };
        let (n, done) = (running.event(id, &Value::Null), one.done.clone());
        cx.spawn(async move |cx| {
            for _ in 0..600 {
                if done.load(Ordering::Relaxed) >= n || running.ended() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
        })
        .detach();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_systems_component_that_reaches_nothing_needs_no_answer() {
        let read = |fetches: bool, from| {
            let dir = std::env::temp_dir().join(format!("nami-launcher-{}-{fetches}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (import, line) = if fetches { ("from net import fetch\n", "\t\tfound fetch.text \"https://api.example.com/{phrase}\"\n") } else { ("", "\t\tfound phrase\n") };
            std::fs::write(dir.join("component.nami"), format!("{import}component \"A\" {{\n\tplaces {{\n\t\tlauncher\n\t}}\n\tdata {{\n\t\tphrase \"\"\n{line}\t}}\n\tlauncher {{\n\t\tquery phrase\n\t\trow found\n\t}}\n}}\n")).unwrap();
            let mut wrong = Vec::new();
            let p = component_files::read_saying(dir.clone(), from, &mut wrong);
            let _ = std::fs::remove_dir_all(&dir);
            p.unwrap_or_else(|| panic!("{wrong:?}"))
        };
        assert!(may(&read(false, From::Bundled), &[]));
        assert!(!may(&read(true, From::Bundled), &[]), "it could send what's typed");
        assert!(!may(&read(false, From::Own), &[]), "the person turns it on");
    }

    #[test]
    fn only_rows_are_results() {
        assert_eq!(rows(Vec::new()), Vec::new());
    }
}
