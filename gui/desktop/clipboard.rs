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

struct Copied {
    /// cliphist's line, used to decode or delete the entry.
    line: String,
    text: String,
    picture: Option<Arc<RenderImage>>,
    is_picture: bool,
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
            Some(Copied { line: line.to_string(), text, picture: None, is_picture })
        })
        .collect())
}

/// 96×54 BGRA thumbnail.
fn small_picture(line: &str) -> Option<Arc<RenderImage>> {
    let mut child = Command::new("timeout").args(["5", "cliphist", "decode"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    writeln!(child.stdin.take()?, "{line}").ok()?;
    let bytes = child.wait_with_output().ok()?.stdout;
    let mut small = image::load_from_memory(&bytes).ok()?.thumbnail(96, 54).to_rgba8();
    for pixel in small.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(small)])))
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
        surface::follow_theme(window, cx);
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
                    let picture = cx.background_executor().spawn(async move { small_picture(&asked) }).await;
                    if this
                        .update(cx, |this, cx| {
                            // The entry may have been deleted meanwhile.
                            if let Some(c) = this.all.iter_mut().find(|c| c.line == line) {
                                c.picture = picture;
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

impl Clipboard {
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
        let rows = self.found.iter().take(SHOWN).enumerate().map(|(i, at)| {
            let copied = &self.all[*at];
            let on = i == self.selected;
            let words: String = copied.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            surface::list_row(i)
                .min_h(px(36.))
                .py(px(5.))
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
                    None => div().size(px(26.)).flex().flex_none().items_center().justify_center().rounded_full().bg(color::round_off()).child(glyph(if copied.is_picture { "image" } else { "text" }, 13., color::text())).into_any_element(),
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
                d.child(surface::word_button("clear", "Clear All", cx).on_click(cx.listener(|this, _, _, cx| {
                    std::thread::spawn(|| crate::bounded::text("cliphist", &["wipe"], std::time::Duration::from_secs(5)));
                    this.all.clear();
                    this.look(cx);
                })))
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
        let from = self.from_x.map_or(1., |x| ((x / scale - (screen_width / scale - self.right - WIDTH)) / WIDTH).clamp(0., 1.));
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
    }
}
