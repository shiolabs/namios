//! Extract Text: the screen held still, its text selected as in a document. Text from any app,
//! a picture, a video or a PDF. A drag from a word selects; a drag from elsewhere draws a box and
//! copies what's in it.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Context, FocusHandle, Global, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, RenderImage, Window, WindowHandle, WindowKind, div, img, rgb, rgba,
};

use crate::look::{color, px, text};
use crate::ocr_words::{self, Word};
use crate::{niri, ocr, surface};

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    /// From this word.
    Words(usize),
    Box(Point<Pixels>, Point<Pixels>),
}

pub struct Held {
    picture: Arc<RenderImage>,
    /// Its pixels.
    wide: f32,
    words: Option<Vec<Word>>,
    drag: Drag,
    /// The first and last word selected, in the order they were.
    selected: Option<(usize, usize)>,
    /// A box let go before the words were read (x, y, w, h in the picture's pixels).
    waiting: Option<(f32, f32, f32, f32)>,
    over: Option<usize>,
    focus: FocusHandle,
}

#[derive(Default)]
struct Open(Option<WindowHandle<Held>>);
impl Global for Open {}

pub fn open(cx: &mut App) {
    if let Some(window) = cx.default_global::<Open>().0.take() {
        // The keys again: closed.
        if window.update(cx, |held, window, cx| held.close(window, cx)).is_ok() {
            return;
        }
    }
    cx.spawn(async move |cx| {
        let taken = cx
            .background_executor()
            .spawn(async move {
                let picture = ocr::screen(&niri::focused_output_now()?)?;
                let mut shown = image::DynamicImage::ImageRgb8(picture.clone()).into_rgba8();
                for pixel in shown.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                Some((picture, Arc::new(RenderImage::new(vec![image::Frame::new(shown)]))))
            })
            .await;
        let Some((picture, shown)) = taken else {
            return ocr::say("The screen couldn't be read", "");
        };
        let wide = picture.width() as f32;
        let window = cx.update(|cx| show(shown, wide, cx));
        // Its own thread: a language may be fetched first.
        let read = cx.background_executor().spawn(async move { ocr::words(&picture) }).await;
        let Some(window) = window else { return };
        let _ = window.update(cx, |held, window, cx| held.heard(read, window, cx));
    })
    .detach();
}

fn show(picture: Arc<RenderImage>, wide: f32, cx: &mut App) -> Option<WindowHandle<Held>> {
    let display = surface::display_in_use(cx)?;
    let mut options = surface::over_screen("text", display.as_ref());
    // Over the bar too: the picture has it.
    if let WindowKind::LayerShell(layer) = &mut options.kind {
        layer.exclusive_zone = Some(gpui::px(-1.));
    }
    let opened = surface::said("the text on the screen", cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        cx.new(|cx: &mut Context<Held>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Held { picture, wide, words: None, drag: Drag::None, selected: None, waiting: None, over: None, focus }
        })
    }))
    .ok();
    cx.set_global(Open(opened));
    opened
}

impl Held {
    fn close(&mut self, window: &mut Window, cx: &mut App) {
        window.remove_window();
        let picture = self.picture.clone();
        // (Otherwise it stays in each window's atlas.)
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            cx.update(|cx| cx.drop_image(picture, None));
        })
        .detach();
    }

    fn copy(&mut self, text: String, window: &mut Window, cx: &mut App) {
        self.close(window, cx);
        std::thread::spawn(move || ocr::copy(&text));
    }

    fn heard(&mut self, read: Result<Vec<Word>, String>, window: &mut Window, cx: &mut Context<Self>) {
        match read {
            Ok(words) if words.is_empty() => {
                self.close(window, cx);
                ocr::say("No Text Found", "");
            }
            Ok(words) => {
                if let Some((x, y, w, h)) = self.waiting.take() {
                    return self.copy(ocr_words::within(&words, x, y, w, h), window, cx);
                }
                self.words = Some(words);
                cx.notify();
            }
            Err(e) => {
                self.close(window, cx);
                ocr::say("The text couldn't be read", &e);
            }
        }
    }

    /// The picture's pixels in one of the window's.
    fn scale(&self, window: &Window) -> f32 {
        self.wide / f32::from(window.viewport_size().width).max(1.)
    }

    fn words(&self) -> &[Word] {
        self.words.as_deref().unwrap_or_default()
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.waiting.is_some() {
            return;
        }
        let s = self.scale(window);
        let on = ocr_words::at(self.words(), f32::from(e.position.x) * s, f32::from(e.position.y) * s);
        match on {
            Some(i) => {
                self.drag = Drag::Words(i);
                self.selected = match (e.click_count, e.modifiers.shift, self.selected) {
                    (_, true, Some((from, _))) => Some((from, i)),
                    (2, ..) => Some((i, i)),
                    (3, ..) => Some(ocr_words::line(self.words(), i)),
                    _ => None,
                };
            }
            None => {
                self.selected = None;
                self.drag = Drag::Box(e.position, e.position);
            }
        }
        cx.notify();
    }

    fn moved(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.scale(window);
        let (x, y) = (f32::from(e.position.x) * s, f32::from(e.position.y) * s);
        let held = e.pressed_button == Some(MouseButton::Left);
        match self.drag {
            Drag::Words(from) if held => {
                let to = ocr_words::nearest(self.words(), x, y).unwrap_or(from);
                // (Not at the first pixel: a click selects nothing.)
                if self.selected.is_some() || to != from || ocr_words::at(self.words(), x, y) != self.over {
                    self.selected = Some((self.selected.map_or(from, |s| s.0), to));
                }
            }
            Drag::Box(from, _) if held => self.drag = Drag::Box(from, e.position),
            _ => {
                let over = ocr_words::at(self.words(), x, y);
                if over == self.over {
                    return;
                }
                self.over = over;
            }
        }
        cx.notify();
    }

    fn up(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        if let Drag::Box(a, b) = drag {
            let s = self.scale(window);
            let (x, y) = (f32::from(a.x.min(b.x)) * s, f32::from(a.y.min(b.y)) * s);
            let (w, h) = (f32::from((a.x - b.x).abs()) * s, f32::from((a.y - b.y).abs()) * s);
            if w >= 16. * s && h >= 16. * s {
                match &self.words {
                    Some(words) => return self.copy(ocr_words::within(words, x, y, w, h), window, cx),
                    None => self.waiting = Some((x, y, w, h)),
                }
            }
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
        match e.keystroke.key.as_str() {
            // A held Esc that closed something else would close this too.
            "escape" if !e.is_held => self.close(window, cx),
            "a" if held && !self.words().is_empty() => {
                self.selected = Some((0, self.words().len() - 1));
                cx.notify();
            }
            "c" | "insert" if held => self.copy_selected(window, cx),
            "enter" => self.copy_selected(window, cx),
            _ => {}
        }
    }

    fn copy_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((a, b)) = self.selected {
            self.copy(ocr_words::between(self.words(), a, b), window, cx);
        }
    }

    fn hint(&self) -> &'static str {
        match (&self.words, self.selected) {
            (None, _) => "Reading the text\u{2026}",
            (_, Some(_)) => "Press Enter to copy  \u{b7}  Press Esc to cancel",
            _ => "Select text, or drag a box around it  \u{b7}  Press Esc to cancel",
        }
    }
}

impl Render for Held {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.scale(window);
        let p = |v: f32| gpui::px(v / s);
        let on_word = self.over.is_some() || matches!(self.drag, Drag::Words(_));
        let mut root = div()
            .size_full()
            .relative()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .touch_drags()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .text_size(px(text::CALLOUT))
            .font_family(crate::look::font())
            .map(|d| if on_word { d.cursor_text() } else { d.cursor_crosshair() })
            .child(img(self.picture.clone()).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Fill))
            // Held still: a little darker.
            .child(div().absolute().top_0().left_0().size_full().bg(rgba(0x0b0d1238)));
        // The text it found: a line's ground lighter.
        let words = self.words();
        let mut i = 0;
        while i < words.len() {
            let (from, to) = ocr_words::line(words, i);
            let line = &words[from..=to];
            let left = line.iter().map(|w| w.x).fold(f32::MAX, f32::min);
            let right = line.iter().map(|w| w.x + w.w).fold(0., f32::max);
            let top = line.iter().map(|w| w.y).fold(f32::MAX, f32::min);
            let bottom = line.iter().map(|w| w.y + w.h).fold(0., f32::max);
            let pad = 0.2 * (bottom - top);
            root = root.child(div().absolute().left(p(left - pad)).top(p(top - pad)).w(p(right - left + 2. * pad)).h(p(bottom - top + 2. * pad)).rounded(gpui::px(3.)).bg(rgba(0xffffff2e)));
            i = to + 1;
        }
        if let Some((a, b)) = self.selected {
            let (a, b) = (a.min(b), a.max(b));
            for i in a..=b.min(words.len().saturating_sub(1)) {
                let w = &words[i];
                // To the next word on its line, without a gap.
                let right = match words.get(i + 1) {
                    Some(n) if i < b && !w.after.starts_with('\n') && n.x > w.x => n.x,
                    _ => w.x + w.w,
                };
                let pad = 0.15 * w.h;
                root = root.child(div().absolute().left(p(w.x)).top(p(w.y - pad)).w(p(right - w.x)).h(p(w.h + 2. * pad)).bg(rgba((color::accent() << 8) | 0x73)));
            }
        }
        if let Drag::Box(a, b) = self.drag {
            root = root.child(div().absolute().left(a.x.min(b.x)).top(a.y.min(b.y)).w((a.x - b.x).abs()).h((a.y - b.y).abs()).border_1().border_color(rgba(0xffffffe6)).bg(rgba(0xffffff14)));
        }
        root.child(
            div().absolute().top(px(64.)).left_0().right_0().flex().justify_center().child(
                div().h(px(32.)).px(px(14.)).flex().items_center().rounded_full().bg(surface::panel_fill(cx)).border_1().border_color(rgb(color::line())).shadow_md().text_color(rgb(color::text())).child(if self.waiting.is_some() { "Reading the text\u{2026}" } else { self.hint() }),
            ),
        )
    }
}
