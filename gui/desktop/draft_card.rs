//! The card beside a draft that `nami desktop preview --ask` shows: who asks and what it is, Before
//! and After, and Apply or Discard. The answer goes to the command, which makes the change.

use std::io::Write as _;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, Bounds, Context, FontWeight, Global, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, rgb, size};
use serde_json::{Value, json};

use crate::look::{Stop as _, color, px, text};
use crate::motion::{self, Opening};
use crate::surface;

const WIDTH: f32 = 440.;
/// Room for the shadow.
const AROUND: f32 = 96.;
/// The most it is, with its changes on two lines.
const HEIGHT: f32 = 152.;
/// From the screen's edge, the shadow's room with it.
const ABOVE: f32 = 0.;
const ROUND: f32 = 18.;
const RISE: f32 = 12.;

#[derive(Default)]
struct Opened(Option<WindowHandle<Card>>);
impl Global for Opened {}

pub struct Card {
    asked: Value,
    /// None: it's answered.
    to: Option<UnixStream>,
    before: bool,
    opening: Opening,
}

/// What comes from a command, as one line of text.
fn line(v: &Value, most: usize) -> String {
    v.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(most).collect()
}

/// The changes as they're listed: what they are, and how many more there are.
fn listed(ask: &Value) -> Option<String> {
    let all: Vec<String> = ask["changes"].as_array()?.iter().map(|c| line(c, 60)).filter(|c| !c.is_empty()).collect();
    let more = all.len().saturating_sub(6);
    let said = all.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    (!said.is_empty()).then(|| if more > 0 { format!("{said} and {more} more") } else { said })
}

/// A newer version of the draft takes the place of the one that's asked about.
pub fn open(asked: Value, to: UnixStream, cx: &mut App) {
    if let Some(card) = cx.default_global::<Opened>().0 {
        let mut given = Some((asked.clone(), to));
        let again = card.update(cx, |c, _, cx| {
            let Some((asked, to)) = given.take() else { return };
            (c.asked, c.to, c.before) = (asked, Some(to), false);
            if c.opening.leaving() {
                c.opening.come_back();
            }
            cx.notify();
        });
        match (again, given) {
            (Ok(()), _) => {}
            // (Its window was gone.)
            (Err(_), Some((asked, to))) => {
                cx.set_global(Opened(None));
                open(asked, to, cx);
            }
            (Err(_), None) => {}
        }
        return;
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(display.bounds().origin, size(px(WIDTH + 2. * AROUND), px(HEIGHT + 2. * AROUND))))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:draft".into(),
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM,
            // (Above where a Dock is, whether there's one or not: Before and After stay under the pointer.)
            exclusive_zone: Some(gpui::px(-1.)),
            margin: Some((px(0.), px(0.), px(ABOVE), px(0.))),
            // (What the person types goes on where it was, until they press the card.)
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        }),
        ..Default::default()
    };
    let card = surface::said(
        "a draft's card",
        cx.open_window(options, |window, cx| {
            surface::follow_theme(window, cx);
            let opening = Opening::new(motion::Arrival::of(true, cx));
            cx.new(|_| Card { asked, to: Some(to), before: false, opening })
        }),
    );
    cx.set_global(Opened(card.ok()));
}

/// The draft is gone.
pub fn close(cx: &mut App) {
    if let Some(card) = cx.default_global::<Opened>().0 {
        let _ = card.update(cx, |c, _, cx| c.leave(cx));
    }
}

impl Card {
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.to = None;
        if !self.opening.leaving() {
            self.opening.leave();
        }
        cx.notify();
    }

    fn answer(&mut self, answer: &str, cx: &mut Context<Self>) {
        let Some(mut to) = self.to.take() else { return };
        let _ = to.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = to.write_all(format!("{}\n", json!({ "ok": { "answer": answer } })).as_bytes());
        self.leave(cx);
    }

    fn turn(&mut self, before: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.before, before) == before {
            return;
        }
        let asked = self.asked.clone();
        // (It refreshes every window, this one too.)
        cx.defer(move |cx| if before { crate::draft::away(cx) } else { drop(crate::draft::put(&asked, cx)) });
        cx.notify();
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.opening.step();
        if now.gone {
            cx.defer(|cx| cx.set_global(Opened(None)));
            window.remove_window();
            return div().into_any_element();
        }
        if now.moving {
            window.request_animation_frame();
        }
        let ask = &self.asked["ask"];
        let (who, what) = (line(&ask["by"], 40), line(&ask["title"], 120));
        let what = if what.is_empty() { "A new look".to_string() } else { what };
        let changes = listed(ask);
        let button = |id: &'static str, label: &'static str, main: bool| crate::look::button(id, label, main, true).role(gpui::Role::Button).aria_label(label).stop(cx);
        let turns = crate::look::segments()
            .child(crate::look::segment("draft-before", "Before", self.before).stop(cx).on_click(cx.listener(|c, _, _, cx| c.turn(true, cx))).child(crate::look::placed("draft-before")))
            .child(crate::look::segment("draft-after", "After", !self.before).stop(cx).on_click(cx.listener(|c, _, _, cx| c.turn(false, cx))).child(crate::look::placed("draft-after")));
        // (The shadow's room lets the pointer through. With glass, the panel sees to that.)
        let region = (!surface::glass(cx)).then(|| canvas(|bounds, window, _| window.set_input_region(Some(&[bounds])), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        let its = surface::sheet_round("draft", ROUND, cx)
            .children(region)
            .w(px(WIDTH))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .font_family(crate::look::font())
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().w_full().font_weight(FontWeight::SEMIBOLD).child(crate::tip::cut(what)))
                    .child(div().text_size(px(text::META)).text_color(rgb(color::muted())).line_clamp(2).child(match (who.as_str(), changes) {
                        ("", None) => "Nothing is changed until you apply it.".to_string(),
                        ("", Some(c)) => c,
                        (who, None) => format!("From {who}"),
                        (who, Some(c)) => format!("{who}: {c}"),
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(turns)
                    .child(surface::word_button("draft-peek", "Show Desktop", cx).relative().on_click(|_, _, cx| crate::corners::peek(cx)).child(crate::look::placed("draft-peek")))
                    .child(div().flex_1())
                    .child(button("draft-discard", "Discard", false).relative().on_click(cx.listener(|c, _, _, cx| c.answer("discard", cx))).child(crate::look::placed("draft-discard")))
                    .child(button("draft-apply", "Apply", true).relative().on_click(cx.listener(|c, _, _, cx| c.answer("apply", cx))).child(crate::look::placed("draft-apply"))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .pb(px(AROUND))
            .child(its.opacity(now.open.clamp(0., 1.)).when(self.opening.grows(), |d| d.top(px((1. - now.open) * RISE))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_command_says_is_one_line() {
        assert_eq!(line(&json!("Warm\npaper\u{1b}[31m"), 9), "Warmpaper");
        assert_eq!(listed(&json!({ "changes": ["style Paper"] })).as_deref(), Some("style Paper"));
        assert_eq!(listed(&json!({ "changes": ["a", "b", "c", "d", "e", "f", "g", "h"] })).as_deref(), Some("a, b, c, d, e, f and 2 more"));
        assert_eq!((listed(&json!({})), listed(&json!({ "changes": [] }))), (None, None));
    }
}
