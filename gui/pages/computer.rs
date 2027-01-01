//! About This Computer: hardware summary, hardware packages, and `nami doctor`'s checks by topic.

use gpui::prelude::*;
use crate::look::Stop;
use crate::look::Press;
use gpui::{Context, Div, ElementId, FontWeight, ParentElement, StatefulInteractiveElement, Styled, div, rgb};
use crate::look::px;
use crate::look::text;
use serde_json::Value;

use crate::icons::glyph;
use crate::nami::{self, Checked, Hardware};
use crate::ui::{button, color, heading};
use crate::{Page, Shell};

#[derive(Default)]
pub struct Computer {
    pub about: Option<Result<Value, String>>,
    pub parts: Option<Vec<Hardware>>,
    pub checks: Vec<Checked>,
    pub checking: bool,
    pub checked: bool,
    /// Unix seconds; this run or the cached last run.
    pub checked_at: Option<u64>,
    pub open: Option<String>,
}

/// Checks run only on Check Now (they take minutes); until then the cached last run is shown.
pub fn look(g: &mut Shell, cx: &mut Context<Shell>) {
    let kept = !g.os.computer_page.checked && !g.os.computer_page.checking && g.os.computer_page.checks.is_empty();
    let first = g.os.computer_page.about.is_none();
    cx.spawn(async move |this, cx| {
        // Cached result first: ~1 ms vs nami's ~0.3 s.
        if first || kept {
            let (was, last) = crate::bounded::apart(move || (if first { last_about() } else { None }, if kept { last_checks() } else { None })).await.unwrap_or_default();
            let _ = this.update(cx, |g, cx| {
                let c = &mut g.os.computer_page;
                if let Some((about, parts)) = was.filter(|_| c.about.is_none()) {
                    c.about = Some(Ok(about));
                    c.parts = Some(parts);
                }
                if let Some((at, checks)) = last.filter(|_| !c.checked && !c.checking && c.checks.is_empty()) {
                    c.checks = checks;
                    c.checked_at = Some(at);
                }
                cx.notify();
            });
        }
        let (about, parts) = crate::bounded::apart(move || {
            std::thread::scope(|s| {
                let parts = s.spawn(|| crate::page_times::took("about: nami doctor --hardware", nami::suggestions));
                let about = crate::page_times::took("about: nami doctor --about", nami::about);
                (about, parts.join().unwrap_or_default())
            })
        }).await.unwrap_or_else(|| (Err("nami didn't answer.".into()), Vec::new()));
        if let Ok(a) = &about {
            let (a, p) = (a.clone(), parts.clone());
            std::thread::spawn(move || keep_about(&a, &p));
        }
        let _ = this.update(cx, |g, cx| {
            // Keep the previous result if nami fails now.
            if about.is_ok() || g.os.computer_page.about.is_none() {
                g.os.computer_page.about = Some(about);
                g.os.computer_page.parts = Some(parts);
            }
            cx.notify();
        });
    })
    .detach();
}

/// ~/.cache/nami/about.json.
fn kept_about() -> Option<std::path::PathBuf> {
    Some(kept_checks()?.with_file_name("about.json"))
}

fn last_about() -> Option<(Value, Vec<Hardware>)> {
    about_from(&std::fs::read_to_string(kept_about()?).ok()?)
}

fn about_from(text: &str) -> Option<(Value, Vec<Hardware>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    Some((v.get("about").filter(|a| a.is_object())?.clone(), serde_json::from_value(v["parts"].clone()).ok()?))
}

fn about_text(about: &Value, parts: &[Hardware]) -> String {
    serde_json::json!({ "about": about, "parts": parts }).to_string()
}

fn keep_about(about: &Value, parts: &[Hardware]) {
    let Some(file) = kept_about() else { return };
    keep(&file, &about_text(about, parts));
}

fn keep(file: &std::path::Path, text: &str) {
    let Some(dir) = file.parent() else { return };
    let part = file.with_extension(format!("json.{}", std::process::id()));
    if std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&part, text)).and_then(|_| std::fs::rename(&part, file)).is_err() {
        let _ = std::fs::remove_file(&part);
    }
}

/// ~/.cache/nami/system-check.json.
fn kept_checks() -> Option<std::path::PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".cache")))?;
    Some(cache.join("nami/system-check.json"))
}

/// Topics with failed checks in the cached last run; reads a file only.
pub fn kept_problems() -> usize {
    let Some((_, checks)) = last_checks() else { return 0 };
    let mut wrong: Vec<String> = checks.iter().filter(|c| !c.ok).map(|c| area(&c.check).0).collect();
    wrong.sort();
    wrong.dedup();
    wrong.len()
}

fn last_checks() -> Option<(u64, Vec<Checked>)> {
    checks_from(&std::fs::read_to_string(kept_checks()?).ok()?)
}

fn checks_from(text: &str) -> Option<(u64, Vec<Checked>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    Some((v["at"].as_u64()?, serde_json::from_value(v["checks"].clone()).ok()?))
}

fn checks_text(at: u64, checks: &[Checked]) -> String {
    serde_json::json!({ "at": at, "checks": checks }).to_string()
}

fn keep_checks(at: u64, checks: Vec<Checked>) {
    if let Some(file) = kept_checks() {
        keep(&file, &checks_text(at, &checks));
    }
}

pub fn check(g: &mut Shell, cx: &mut Context<Shell>) {
    g.os.computer_page.checks.clear();
    g.os.computer_page.checking = true;
    let mut rx = nami::checks();
    cx.spawn(async move |this, cx| {
        use futures::StreamExt;
        while let Some(c) = rx.next().await {
            let _ = this.update(cx, |g, cx| {
                g.os.computer_page.checks.push(c);
                cx.notify();
            });
        }
        let _ = this.update(cx, |g, cx| {
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let c = &mut g.os.computer_page;
            c.checking = false;
            c.checked = true;
            c.checked_at = Some(at);
            let checks = c.checks.clone();
            std::thread::spawn(move || keep_checks(at, checks));
            cx.notify();
        });
    })
    .detach();
}

/// `fingerprint login: fprintd answers` is in "fingerprint login"; one without a topic is its own.
fn area(check: &str) -> (String, bool) {
    let c = check.strip_prefix("in the desktop: ").unwrap_or(check);
    let (a, topic) = match c.split_once(": ") {
        Some((a, _)) => (a, true),
        None => (c.split(" (").next().unwrap_or(c), false),
    };
    let mut s = a.to_string();
    if let Some(f) = s.get(..1) {
        s = f.to_uppercase() + &s[1..];
    }
    (s, topic)
}

fn package_name(p: &str) -> String {
    crate::ui::ADDONS.iter().chain(crate::ui::NVIDIA.iter()).find(|(n, _, _)| *n == p).map_or_else(|| p.to_string(), |(_, t, _)| format!("the {t}"))
}

fn bytes(b: u64) -> String {
    if b >= 1_000_000_000_000 { format!("{:.1} TB", b as f64 / 1e12) } else { format!("{} GB", (b as f64 / 1e9).round()) }
}

fn muted(text: impl Into<String>) -> Div {
    div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child(text.into())
}

fn section(text: &str) -> Div {
    crate::look::group_heading(text).mt(px(6.))
}

fn tile(label: &str, value: String, lines: Vec<String>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(14.))
        .rounded(crate::look::round(crate::look::shape::CARD))
        .border_1()
        .border_color(color::hairline())
        .bg(rgb(color::tile()))
        .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).child(label.to_string()))
        .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child(value))
        .children(lines.into_iter().map(|l| div().text_size(px(text::META)).text_color(rgb(color::muted())).child(l)))
}

pub fn render(g: &mut Shell, cx: &mut Context<Shell>) -> Div {
    let a = match &g.os.computer_page.about {
        None => return div().flex().flex_col().gap(px(16.)).child(crate::ui::intro("Hardware, software and system status.")).child(super::looking("about-looking")),
        Some(Err(e)) => return div().flex().flex_col().gap(px(16.)).child(crate::ui::intro("Hardware, software and system status.")).child(super::failed("about-again", "Couldn't get information about this computer.", e.clone(), |g, cx| {
            g.os.computer_page.about = None;
            look(g, cx);
        }, cx)),
        Some(Ok(a)) => a.clone(),
    };
    let s = |v: &Value| v.as_str().map(String::from);
    let name = [s(&a["maker"]), s(&a["model"])].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let kind = s(&a["kind"]).unwrap_or_else(|| "computer".into());
    let title = if name.is_empty() { "This computer".to_string() } else { name };
    let mut line = vec![{
        let mut k = kind.clone();
        if let Some(first) = k.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        k
    }];
    line.push(format!("nami {}", a["nami"].as_str().unwrap_or("")));
    if let Some(sys) = s(&a["system"]) {
        line.push(format!("system {sys}"));
    }
    if let Some(k) = s(&a["kernel"]) {
        line.push(format!("Linux {}", k.split('-').next().unwrap_or(&k)));
    }

    let mut tiles: Vec<Div> = Vec::new();
    if let Some(p) = s(&a["processor"]) {
        tiles.push(tile("Processor", p, vec![format!("{} threads", a["threads"])]));
    }
    if let Some(m) = a["memory"].as_u64() {
        tiles.push(tile("Memory", format!("{} GB", (m as f64 / (1u64 << 30) as f64).round()), Vec::new()));
    }
    for gr in a["graphics"].as_array().into_iter().flatten() {
        tiles.push(tile("Graphics", s(&gr["name"]).unwrap_or_default(), s(&gr["driver"]).map(|d| vec![format!("Driver: {d}")]).unwrap_or_default()));
    }
    let disks: Vec<&Value> = a["disks"].as_array().into_iter().flatten().filter(|d| d["removable"] != true).collect();
    if !disks.is_empty() {
        let mut lines: Vec<String> = disks.iter().map(|d| format!("{} · {}{}", s(&d["kind"]).unwrap_or_default(), bytes(d["size"].as_u64().unwrap_or(0)), s(&d["model"]).map(|m| format!(" · {m}")).unwrap_or_default())).collect();
        let value = match g.os.space {
            Some((free, total)) => {
                lines.insert(0, format!("Of {} for apps and files", bytes(total)));
                format!("{} available", bytes(free))
            }
            None => bytes(disks.iter().map(|d| d["size"].as_u64().unwrap_or(0)).sum()),
        };
        tiles.push(tile("Storage", value, lines));
    }
    for b in a["batteries"].as_array().into_iter().flatten() {
        let mut lines = Vec::new();
        if let Some(st) = s(&b["status"]) {
            lines.push(st.replace("Not charging", "Plugged in, not charging"));
        }
        if let Some(h) = b["health"].as_u64() {
            lines.push(format!("Battery health {h}%{}", if h < 70 { ", service recommended" } else { "" }));
        }
        tiles.push(tile("Battery", b["charge"].as_u64().map_or("—".into(), |c| format!("{c}%")), lines));
    }
    for n in a["network"].as_array().into_iter().flatten() {
        let kind = s(&n["kind"]).unwrap_or_default();
        let mut lines = vec![if n["up"] == true { "Connected".to_string() } else { "Not connected".to_string() }];
        if let Some(d) = s(&n["driver"]) {
            lines.push(format!("Driver: {d}"));
        }
        tiles.push(tile(if kind == "Wi-Fi" { "Wi-Fi" } else { "Ethernet" }, s(&n["device"]).unwrap_or_else(|| s(&n["name"]).unwrap_or_default()), lines));
    }
    let grid = crate::fit::grid(200., 10., 3).children(tiles);

    let parts = g.os.computer_page.parts.clone().unwrap_or_default();
    let mut needs = crate::look::group().flex().flex_col().overflow_hidden();
    for (i, p) in parts.iter().enumerate() {
        let pkg = p.package.clone();
        let right: gpui::AnyElement = if p.listed {
            div().flex().items_center().gap(px(6.)).text_size(px(text::CALLOUT)).text_color(rgb(color::good())).child(glyph("check", 14., color::good())).child("Installed").into_any_element()
        } else {
            // For non-admins, adding asks for an admin's password.
            button("part-add", "Add", true, true).id(ElementId::NamedInteger("part-add".into(), i as u64)).on_click(cx.listener(move |g, _, _, cx| crate::pages::apps::add_example(g, &pkg, cx))).into_any_element()
        };
        needs = needs.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(crate::look::shape::MODULE_INSET))
                .py(px(10.))
                .when(i > 0, |r| r.border_t_1().border_color(color::hairline()))
                .child(div().flex_1().min_w_0().flex().flex_col().child(div().text_size(px(text::BODY)).child(p.name())).child(muted(format!("Requires {}", package_name(&p.package)))))
                .child(right),
        );
    }

    let c = &g.os.computer_page;
    let mut areas: Vec<(String, bool, Vec<Checked>)> = Vec::new();
    for ch in &c.checks {
        let (k, topic) = area(&ch.check);
        match areas.iter_mut().find(|(a, _, _)| *a == k) {
            Some((_, _, v)) => v.push(ch.clone()),
            None => areas.push((k, topic, vec![ch.clone()])),
        }
    }
    let failed = areas.iter().filter(|(_, _, v)| v.iter().any(|c| !c.ok)).count();
    let found = match failed {
        0 => format!("No problems found ({} checks)", c.checks.len()),
        n => format!("{n} problem{} found", if n == 1 { "" } else { "s" }),
    };
    let summary = match (c.checking, c.checked_at) {
        (true, _) => format!("Checking… {} done", c.checks.len()),
        (false, None) => "Not checked".into(),
        (false, Some(at)) => format!("{found}. Checked {}.", crate::pages::app_updates::when(at)),
    };
    areas.sort_by_key(|(a, _, v)| (v.iter().all(|c| c.ok), a.clone()));
    let open = c.open.clone();
    let mut list = crate::look::group().flex().flex_col().overflow_hidden();
    for (i, (name, topic, checks)) in areas.into_iter().enumerate() {
        let bad: Vec<Checked> = checks.iter().filter(|c| !c.ok).cloned().collect();
        let is_open = open.as_deref() == Some(name.as_str());
        let n = name.clone();
        list = list.child(
            div()
                .id(ElementId::NamedInteger("area".into(), i as u64))
                .flex()
                .flex_col()
                .when(i > 0, |r| r.border_t_1().border_color(color::hairline()))
                .child(
                    div()
                        .id("area-head")
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(crate::look::shape::MODULE_INSET))
                        .py(px(10.))
                        .cursor_pointer()
                        .press_row()
                        .hover(|s| s.bg(color::hover_pill()))
                        .child(if bad.is_empty() { glyph("check", 16., color::good()) } else { glyph("report", 16., color::bad()) })
                        .child(div().flex_1().text_size(px(text::BODY)).child(match (bad.is_empty(), topic) {
                            (true, true) => format!("{name}: OK"),
                            (true, false) => name.clone(),
                            (false, _) => format!("{name}: problem found"),
                        }))
                        .child(muted(format!("{} check{}", checks.len(), if checks.len() == 1 { "" } else { "s" }))),
                )
                .when(is_open, |d| {
                    d.child(div().flex().flex_col().gap(px(6.)).px(px(16.)).pb(px(12.)).pl(px(41.)).children(checks.iter().map(|c| {
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(text::META)).text_color(rgb(if c.ok { color::muted() } else { color::bad() })).child(format!("{} {}", if c.ok { "✓" } else { "✗" }, c.check)))
                            .when_some(c.saw.clone().filter(|_| !c.ok), |d, saw| d.child(div().text_size(px(text::CAPTION)).font_family("Geist Mono").text_color(rgb(color::muted())).child(saw)))
                    })))
                })
                .stop(cx).on_click(cx.listener(move |g, _, _, cx| {
                    g.os.computer_page.open = if g.os.computer_page.open.as_deref() == Some(n.as_str()) { None } else { Some(n.clone()) };
                    cx.notify();
                })),
        );
    }
    let checking = c.checking;
    let any = !c.checks.is_empty();
    let c = &g.os.computer_page;

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(heading(&title, &line.join(" · ")))
        .child(grid)
        .when(!parts.is_empty(), |d| d.child(section("Hardware Support")).child(needs))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mt(px(6.))
                .child(div().text_size(px(text::SECTION)).font_weight(FontWeight::SEMIBOLD).child("System Check"))
                .child(div().flex_1().child(muted(summary)))
                .when(failed > 0 && !checking, |d| d.child(button("computer-report", "Report a Problem…", false, true).stop(cx).on_click(cx.listener(|g, _, w, cx| g.go(Page::Report, w, cx)))))
                .child(button("computer-check", if checking { "Checking…" } else if c.checked_at.is_some() { "Check Again" } else { "Check Now" }, false, !checking).stop(cx).on_click(cx.listener(|g, _, _, cx| check(g, cx)))),
        )
        .when(any, |d| d.child(list))
}

#[cfg(test)]
mod tests {
    use crate::nami::Checked;

    #[test]
    fn the_last_checks_are_kept_with_their_time() {
        let checks = vec![Checked { check: "Flatpak: there".into(), ok: true, saw: None }, Checked { check: "firewall: on".into(), ok: false, saw: Some("off".into()) }];
        assert_eq!(super::checks_from(&super::checks_text(1_764_582_120, &checks)), Some((1_764_582_120, checks)));
        assert_eq!(super::checks_from("{}"), None);
        assert_eq!(super::checks_from("not json"), None);
    }

    #[test]
    fn what_about_showed_is_kept() {
        let about = serde_json::json!({ "model": "ThinkPad", "memory": 16 });
        let parts = vec![crate::nami::Hardware { hardware: "gpu".into(), model: Some("GTX 1070".into()), package: "nvidia-legacy".into(), listed: true }];
        let (a, p) = super::about_from(&super::about_text(&about, &parts)).unwrap();
        assert_eq!((a, p.len(), p[0].package.as_str(), p[0].listed), (about, 1, "nvidia-legacy", true));
        // `about: null` (nami failed) reads as nothing cached.
        assert!(super::about_from(r#"{"about":null,"parts":[]}"#).is_none());
    }
}
