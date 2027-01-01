//! Clipboard history panel (Super+V), backed by cliphist fed by wl-paste.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FontWeight, Global, KeyDownEvent, MouseButton, RenderImage, ScrollHandle, Window, WindowHandle, div, img, rgb};
use crate::look::px;

use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::color;
use crate::look::text;
use crate::surface;

const SHOWN: usize = 100;
const WIDTH: f32 = 360.;
const MARGIN: f32 = 8.;
const LIST: f32 = 340.;
/// What a component is given: so many, and so much of each.
const TOLD: usize = 50;
const LONG: usize = 300;

struct Copied {
    /// cliphist's line, used to decode or delete the entry.
    line: String,
    text: String,
    picture: Option<Arc<RenderImage>>,
    is_picture: bool,
    /// There's a file of it, for the component that draws the panel.
    kept: bool,
}

pub struct Clipboard {
    search: Entity<TextInput>,
    all: Vec<Copied>,
    unanswered: bool,
    /// Until cliphist answers, "No Items" would be wrong.
    listed: bool,
    found: Vec<usize>,
    selected: usize,
    scroll: ScrollHandle,
    grown: surface::Grown,
    /// Bar item's x it opened from, and the panel's distance from the screen's right edge.
    from_x: Option<f32>,
    right: f32,
}

impl surface::Grows for Clipboard {
    fn grown(&mut self) -> &mut surface::Grown {
        &mut self.grown
    }
}

#[derive(Default)]
struct Open(Option<WindowHandle<Clipboard>>);
impl Global for Open {}

fn tell(program: &[&str], line: &str) {
    let Some((name, args)) = program.split_first() else { return };
    let Ok(mut child) = Command::new(name).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{line}");
    }
    let _ = child.wait();
}

/// Newest first; None if cliphist is missing or failed.
fn list() -> Option<Vec<Copied>> {
    let out = crate::bounded::output(Command::new("cliphist").arg("list"), std::time::Duration::from_secs(3))?;
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    Some(out.lines()
        .filter_map(|line| {
            let (_, preview) = line.split_once('\t')?;
            let about = preview.strip_prefix("[[ binary data ").and_then(|p| p.strip_suffix(" ]]"));
            let is_picture = about.is_some_and(|a| ["png", "jpeg", "jpg", "webp", "bmp", "gif"].iter().any(|t| a.contains(t)));
            let text = match about {
                Some(about) if is_picture => format!("Image, {}", about.rsplit(' ').next().unwrap_or("").replace('x', " × ")),
                Some(about) => format!("Data, {}", about.split(' ').take(2).collect::<Vec<_>>().join(" ")),
                None => preview.to_string(),
            };
            Some(Copied { line: line.to_string(), text, picture: None, is_picture, kept: false })
        })
        .collect())
}

/// 96×54 BGRA thumbnail; `keep`: also a larger one in a file, for a component. Whether there is.
fn small_picture(line: &str, keep: bool) -> Option<(Arc<RenderImage>, bool)> {
    let mut child = Command::new("timeout").args(["5", "cliphist", "decode"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    writeln!(child.stdin.take()?, "{line}").ok()?;
    let bytes = child.wait_with_output().ok()?.stdout;
    let whole = image::load_from_memory(&bytes).ok()?;
    let kept = keep && {
        let mut png = std::io::Cursor::new(Vec::new());
        whole.thumbnail(640, 400).to_rgba8().write_to(&mut png, image::ImageFormat::Png).is_ok() && keep_picture(line, png.get_ref()).is_some()
    };
    let mut small = whole.thumbnail(96, 54).to_rgba8();
    for pixel in small.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some((Arc::new(RenderImage::new(vec![image::Frame::new(small)])), kept))
}

/// `x` in screen coordinates; None opens at the bar's right corner. Closes if open.
pub fn toggle(x: Option<f32>, arrive: bool, cx: &mut App) {
    let open = cx.default_global::<Open>().0;
    if surface::turn_again(open, cx) {
        return;
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    // Recomputed on each render from the surface's actual size.
    let right = crate::screen::right_under(crate::screen::of(display.as_ref()).0, x, WIDTH, MARGIN, crate::look::scale());
    let outside = crate::surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("clipboard", display.as_ref());
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_screen(window, cx);
        let search = cx.new(|cx| {
            let mut field = TextInput::new(cx, "Search", "", false);
            field.small = true;
            field
        });
        window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx), cx);
        cx.new(|cx: &mut Context<Clipboard>| {
            cx.observe(&search, |this, _, cx| this.look(cx)).detach();
            let mut grown = surface::Grown::new(arrive, cx);
            grown.outside = outside;
            let mut clipboard = Clipboard { search, all: Vec::new(), unanswered: false, listed: false, found: Vec::new(), selected: 0, scroll: ScrollHandle::new(), grown, from_x: x, right };
            clipboard.look(cx);
            let drawn = crate::component_screen::panel_by("clipboard", cx).is_some();
            crate::component_desktop::panel("clipboard", true);
            cx.on_release(|_, _| {
                crate::component_desktop::panel("clipboard", false);
                told_nothing();
                if let Some(folder) = folder() {
                    let _ = std::fs::remove_dir_all(folder);
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                let listed = cx.background_executor().spawn(async { list() }).await;
                let pictures: Vec<String> = listed.iter().flatten().filter(|c| c.is_picture).take(20).map(|c| c.line.clone()).collect();
                let shown = this.update(cx, |this, cx| {
                    this.unanswered = listed.is_none();
                    this.listed = true;
                    this.all = listed.unwrap_or_default();
                    this.look(cx);
                });
                if shown.is_err() {
                    return;
                }
                for line in pictures {
                    let asked = line.clone();
                    let picture = cx.background_executor().spawn(async move { small_picture(&asked, drawn) }).await;
                    if this
                        .update(cx, |this, cx| {
                            // The entry may have been deleted meanwhile.
                            if let Some(c) = this.all.iter_mut().find(|c| c.line == line) {
                                (c.picture, c.kept) = picture.map_or((None, false), |(p, kept)| (Some(p), kept));
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            })
            .detach();
            clipboard
        })
    });
    let opened = opened.ok();
    surface::caught_by(outside, opened, cx);
    cx.set_global(Open(opened));
}

/// Pictures a component shows, each as `<cliphist's number>.png`, for as long as the panel is open.
fn folder() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("nami-desktop-clips"))
}

/// The file of `clip:<id>`.
pub fn file(id: &str) -> Option<std::path::PathBuf> {
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| folder().map(|f| f.join(format!("{id}.png")))).flatten().filter(|f| f.exists())
}

fn keep_picture(line: &str, png: &[u8]) -> Option<()> {
    use std::os::unix::fs::DirBuilderExt;
    let folder = folder()?;
    std::fs::DirBuilder::new().mode(0o700).recursive(true).create(&folder).ok()?;
    std::fs::write(folder.join(format!("{}.png", number(line))), png).ok()
}

/// cliphist's, which starts its line.
fn number(line: &str) -> &str {
    line.split_once('\t').map_or("", |l| l.0)
}

/// The first line that has something in it.
fn said(text: &str) -> String {
    text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(LONG).collect()
}

/// `clipboard.history`: what the list has, and nothing else. What's secret was never kept (cliphist
/// leaves out what has `x-kde-passwordManagerHint`).
fn told_of(found: &[(&str, &str, bool)], selected: usize) -> serde_json::Value {
    found.iter().take(TOLD).enumerate().map(|(i, (line, text, pictured))| serde_json::json!({ "id": number(line), "text": said(text), "selected": i == selected, "picture": pictured.then(|| format!("clip:{}", number(line))) })).collect()
}

fn told_nothing() {
    crate::component_desktop::set("clipboard.history", "[]".into());
    crate::component_desktop::set("clipboard.typed", String::new());
}

/// A component's press, while the panel is open.
pub fn told(what: &str, arg: &str, cx: &mut App) {
    let Some(open) = cx.default_global::<Open>().0 else { return };
    let _ = open.update(cx, |this, window, cx| {
        let at = this.found.iter().position(|i| number(&this.all[*i].line) == arg);
        match (what, at) {
            ("clipboard.clear", _) => this.clear(cx),
            ("clipboard.pick", Some(at)) => this.copy(at, window, cx),
            ("clipboard.remove", Some(at)) => this.forget(at, cx),
            _ => {}
        }
    });
}

impl Clipboard {
    fn tell(&self, cx: &App) {
        let found: Vec<(&str, &str, bool)> = self.found.iter().map(|i| &self.all[*i]).map(|c| (c.line.as_str(), c.text.as_str(), c.kept)).collect();
        crate::component_desktop::set("clipboard.typed", self.search.read(cx).content.to_string());
        crate::component_desktop::set("clipboard.history", told_of(&found, self.selected).to_string());
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        std::thread::spawn(|| crate::bounded::text("cliphist", &["wipe"], std::time::Duration::from_secs(5)));
        self.all.clear();
        self.look(cx);
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).content.to_lowercase();
        self.found = self.all.iter().enumerate().filter(|(_, c)| c.text.to_lowercase().contains(&query)).map(|(i, _)| i).collect();
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    fn copy(&mut self, index: usize, window: &mut Window, cx: &mut App) {
        let Some(copied) = self.found.get(index).map(|i| &self.all[*i]) else { return };
        // Own shell: wl-copy keeps serving until something else is copied.
        let line = copied.line.clone();
        std::thread::spawn(move || tell(&["sh", "-c", "cliphist decode | wl-copy"], &line));
        self.grown.leave(window, cx);
    }

    fn forget(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(at) = self.found.get(index).copied() else { return };
        let line = self.all[at].line.clone();
        std::thread::spawn(move || tell(&["cliphist", "delete"], &line));
        self.all.remove(at);
        self.look(cx);
        // The next item takes its place, selected; not the first.
        self.selected = index.min(self.found.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.selected);
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Focus has been released while closing.
        if self.grown.leaving() {
            return;
        }
        match event.keystroke.key.as_str() {
            // A held Esc that closed something else would close this too.
            "escape" if event.is_held => {}
            "escape" => self.grown.leave(window, cx),
            "enter" => self.copy(self.selected, window, cx),
            "delete" => self.forget(self.selected, cx),
            "down" | "tab" if self.selected + 1 < self.found.len().min(SHOWN) => {
                self.selected += 1;
                self.scroll.scroll_to_item(self.selected);
                cx.notify();
            }
            "up" if self.selected > 0 => {
                self.selected -= 1;
                self.scroll.scroll_to_item(self.selected);
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Render for Clipboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(drawn) = crate::component_screen::panel_by("clipboard", cx) {
            if self.grown.leaving() {
                window.remove_window();
                return div().into_any_element();
            }
            self.tell(cx);
            return div()
                .size_full()
                .relative()
                .on_key_down(cx.listener(Self::key))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
                // What's typed goes through the field, with its keys, its paste and its input method.
                .child(div().absolute().top_0().left_0().w(px(300.)).h(px(32.)).opacity(0.).child(self.search.clone()))
                .child(drawn.placed(false, cx))
                .into_any_element();
        }
        let rows = self.found.iter().take(SHOWN).enumerate().map(|(i, at)| {
            let copied = &self.all[*at];
            let on = i == self.selected;
            let words = said(&copied.text);
            surface::list_row(i)
                .min_h(px(36.))
                .py(px(6.))
                .px(px(8.))
                .when(on, |d| d.bg(color::row_picked()))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.selected != i {
                        this.selected = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.copy(i, window, cx)))
                .child(match copied.picture.clone() {
                    Some(picture) => img(picture).h(px(36.)).w(px(64.)).flex_none().object_fit(gpui::ObjectFit::Cover).rounded(crate::look::round(crate::look::shape::ROW - 2.)).into_any_element(),
                    None => div().size(px(26.)).flex().flex_none().items_center().justify_center().rounded_full().bg(color::round_off()).child(glyph(if copied.is_picture { "image" } else { "text" }, 14., color::text())).into_any_element(),
                })
                .child(div().flex_1().min_w_0().child(crate::tip::cut(words)))
                .when(on, |d| {
                    d.child(crate::surface::icon_button_look("forget", "close", "Remove").on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.forget(i, cx);
                    })))
                })
        });
        let empty = (self.found.is_empty() && self.listed).then(|| {
            let (icon, said, under) = if self.unanswered {
                ("clipboard", "Clipboard History Unavailable", "Try again in a moment.")
            } else if self.all.is_empty() {
                ("clipboard", "No Items", "Text and images you copy appear here.")
            } else {
                ("search", "No Results", "Check the spelling or try a new search.")
            };
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .py(px(28.))
                .text_color(rgb(color::muted()))
                .child(glyph(icon, 20., color::faint()))
                .child(div().pt(px(4.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color::text())).child(said))
                .child(div().text_size(px(text::META)).child(under))
        });
        let list = crate::look::module()
            .p(px(4.))
            .child(div().id("found").flex().flex_col().gap(px(1.)).max_h(px(LIST)).overflow_y_scroll().track_scroll(&self.scroll).children(rows))
            .children(empty);
        let search = div()
            .h(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .rounded(crate::look::round(crate::look::shape::ROW))
            .bg(color::steadied(color::round_off()))
            .child(glyph("search", 14., color::muted()))
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(surface::SMALL))
            .px(px(4.))
            .text_size(px(text::BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .child("Clipboard")
            .when(!self.all.is_empty(), |d| {
                d.child(surface::word_button("clear", "Clear All", cx).on_click(cx.listener(|this, _, _, cx| this.clear(cx))))
            });
        let foot = (!self.all.is_empty()).then(|| div()
            .px(px(6.))
            .text_size(px(text::META))
            .text_color(rgb(color::muted()))
            .child(match self.all.len() {
                1 => "1 item".to_string(),
                n => format!("{n} items"),
            }));
        let content = div().flex().flex_col().gap(px(8.)).p(px(surface::MODULES_IN)).child(surface::words_ground(head)).child(surface::words_ground(search)).child(list).children(foot.map(surface::words_ground));
        let scale = crate::look::scale();
        let screen_width = f32::from(window.viewport_size().width);
        self.right = crate::screen::right_under(screen_width, self.from_x, WIDTH, MARGIN, scale);
        let from = surface::grows_from(self.from_x, screen_width, self.right, WIDTH, 1.);
        let panel = self.grown.panel(surface::module_panel("clipboard", cx).role(gpui::Role::Dialog).aria_label("Clipboard"), content, WIDTH, from, 1., crate::look::Depth::Panel, window);
        div()
            .size_full()
            .flex()
            .justify_end()
            .items_start()
            .pr(px(self.right))
            .pt(px(MARGIN))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.grown.leave(window, cx)))
            .text_size(px(text::CALLOUT))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font())
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{LONG, TOLD, file, told_of};

    #[test]
    fn a_component_has_what_the_list_has() {
        let all = told_of(&[("12\tOne", "\n  One\nTwo", false), ("11\t[[ binary data 4 KiB png 20x10 ]]", "Image, 20 × 10", true)], 1);
        assert_eq!(all[0], serde_json::json!({ "id": "12", "text": "One", "selected": false, "picture": null }));
        assert_eq!((all[1]["picture"].as_str(), all[1]["selected"].as_bool()), (Some("clip:11"), Some(true)));
        let long = "a".repeat(5000);
        let many = told_of(&vec![("1\ta", long.as_str(), false); 200], 0);
        assert_eq!((many.as_array().unwrap().len(), many[0]["text"].as_str().unwrap().len()), (TOLD, LONG));
    }

    #[test]
    fn a_picture_is_known_by_its_number_only() {
        assert!(file("../nami/user").is_none() && file("").is_none() && file("999999999").is_none());
    }
}
