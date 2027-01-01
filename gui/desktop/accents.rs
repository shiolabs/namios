//! Press-and-hold accent picker.
//!
//! niri's `hold-for-accents` suppresses key repeat for a held letter, spawns
//! `nami-desktop accents` and forwards later key presses here.

use gpui::layer_shell::{KeyboardInteractivity, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, Context, Global, MouseButton, Window, WindowHandle, WindowKind, div, px, rgb};

use crate::look::color;
use crate::surface;

pub const ACCENTS: &[(char, &[&str])] = &[
    ('a', &["à", "á", "â", "ä", "æ", "ã", "å", "ā"]),
    ('c', &["ç", "ć", "č"]),
    ('e', &["è", "é", "ê", "ë", "ē", "ė", "ę"]),
    ('i', &["î", "ï", "í", "ī", "į", "ì"]),
    ('l', &["ł"]),
    ('n', &["ñ", "ń"]),
    ('o', &["ô", "ö", "ò", "ó", "œ", "ø", "ō", "õ"]),
    ('s', &["ß", "ś", "š"]),
    ('u', &["û", "ü", "ù", "ú", "ū"]),
    ('y', &["ÿ"]),
    ('z', &["ž", "ź", "ż"]),
];

/// App IDs where holding a letter keeps repeating.
pub const EXCEPT: &str = r"^(com\.mitchellh\.ghostty|org\.gnome\.Console|org\.gnome\.Ptyxis|org\.gnome\.Terminal|gnome-terminal-server|kitty|Alacritty|foot|footclient|org\.wezfurlong\.wezterm|org\.kde\.konsole|xterm|XTerm|UXTerm|URxvt|xfce4-terminal|Xfce4-terminal|com\.gexperts\.Tilix|code|code-url-handler|Code|codium|VSCodium|dev\.zed\.Zed|dev\.zed\.Zed-Preview|jetbrains-.*|neovide|emacs|Emacs|gvim|org\.vim\.Vim)$";

/// Uppercase input gives uppercase accents; multi-char ones are dropped.
pub fn of(typed: char) -> Vec<String> {
    let small = typed.to_lowercase().next().unwrap_or(typed);
    let Some((_, all)) = ACCENTS.iter().find(|(l, _)| *l == small) else { return Vec::new() };
    if typed == small {
        return all.iter().map(|a| a.to_string()).collect();
    }
    all.iter().map(|a| a.to_uppercase()).filter(|a| a.chars().count() == 1).collect()
}

pub fn niri_text() -> String {
    let letters: String = ACCENTS.iter().map(|(l, all)| format!("    letter \"{l}\" {}\n", all.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(" "))).collect();
    format!("hold-for-accents {{\n    spawn \"/run/current-system/sw/bin/nami-desktop\" \"accents\"\n    except \"{}\"\n{letters}}}\n", EXCEPT.replace('\\', "\\\\"))
}

/// The text cursor if the app reported it, else the pointer; logical pixels in `output`.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub output: String,
    pub x: f32,
    pub y: f32,
    /// 0 for the pointer.
    pub height: f32,
}

impl Spot {
    /// Parses niri's `NAMI_TEXT_CURSOR` ("output x y _ height") and `NAMI_POINTER` ("output x y").
    pub fn of(cursor: &str, pointer: &str) -> Option<Spot> {
        let read = |said: &str, n: usize| -> Option<(String, Vec<f32>)> {
            let mut words = said.split_whitespace();
            let output = words.next()?.to_string();
            let numbers: Vec<f32> = words.filter_map(|w| w.parse().ok()).collect();
            (numbers.len() >= n).then_some((output, numbers))
        };
        if let Some((output, n)) = read(cursor, 4) {
            return Some(Spot { output, x: n[0], y: n[1], height: n[3].max(1.) });
        }
        read(pointer, 2).map(|(output, n)| Spot { output, x: n[0], y: n[1], height: 0. })
    }
}

pub fn display_of(spot: Option<&Spot>, cx: &App) -> Option<std::rc::Rc<dyn gpui::PlatformDisplay>> {
    let wanted = spot.map(|s| surface::output_id(&s.output));
    cx.displays().into_iter().find(|d| wanted.is_some() && d.uuid().ok() == wanted).or_else(|| surface::display_in_use(cx))
}

/// Types via wtype on a background thread; `back` sends a Backspace first.
pub fn type_in(text: String, back: bool, wait_ms: u64) {
    std::thread::spawn(move || {
        if wait_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(wait_ms));
        }
        let mut command = std::process::Command::new("wtype");
        if back {
            command.args(["-k", "BackSpace"]);
        }
        command.arg(&text);
        if crate::bounded::output(&mut command, std::time::Duration::from_secs(5)).is_none_or(|o| !o.status.success()) {
            eprintln!("nami-desktop: couldn't type {text:?} (wtype)");
        }
    });
}

pub struct Accents {
    choices: Vec<String>,
    selected: Option<usize>,
    spot: Option<Spot>,
}

#[derive(Default)]
struct Open(Option<WindowHandle<Accents>>);
impl Global for Open {}

fn close(cx: &mut App) {
    if let Some(window) = cx.default_global::<Open>().0.take() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
}

/// niri commands: `show <letter>`, `pick <n>` (1-based), `left`, `right`, `enter`; anything else closes.
pub fn said(what: &str, spot: Option<Spot>, cx: &mut App) {
    let mut words = what.split_whitespace();
    match (words.next(), words.next()) {
        (Some("show"), Some(letter)) => show(letter.chars().next().unwrap_or(' '), spot, cx),
        (Some("pick"), Some(n)) => {
            if let Some(i) = n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                pick(i, cx);
            }
        }
        (Some(step @ ("left" | "right")), _) => {
            if let Some(window) = cx.default_global::<Open>().0 {
                let _ = window.update(cx, |this, _, cx| {
                    let n = this.choices.len();
                    this.selected = Some(match (this.selected, step) {
                        (None, "left") => n - 1,
                        (None, _) => 0,
                        (Some(i), "left") => (i + n - 1) % n,
                        (Some(i), _) => (i + 1) % n,
                    });
                    cx.notify();
                });
            }
        }
        (Some("enter"), _) => {
            let selected = cx.default_global::<Open>().0.and_then(|w| w.read_with(cx, |this, _| this.selected).ok().flatten());
            match selected {
                Some(i) => pick(i, cx),
                None => close(cx),
            }
        }
        _ => close(cx),
    }
}

fn pick(i: usize, cx: &mut App) {
    let Some(window) = cx.default_global::<Open>().0 else { return };
    let choice = window.read_with(cx, |this, _| this.choices.get(i).cloned()).ok().flatten();
    close(cx);
    if let Some(choice) = choice {
        type_in(choice, true, 0);
    }
}

fn show(letter: char, spot: Option<Spot>, cx: &mut App) {
    close(cx);
    let choices = of(letter);
    if choices.is_empty() {
        return;
    }
    let Some(display) = display_of(spot.as_ref(), cx) else { return };
    // No keyboard focus: keys stay with the app and niri forwards them.
    let mut options = surface::over_all("accents", display.as_ref());
    if let WindowKind::LayerShell(LayerShellOptions { keyboard_interactivity, .. }) = &mut options.kind {
        *keyboard_interactivity = KeyboardInteractivity::None;
    }
    options.focus = false;
    let opened = cx.open_window(options, |window, cx| {
        surface::opened_over_all(window, cx);
        cx.new(|_| Accents { choices, selected: None, spot })
    });
    cx.set_global(Open(surface::said("the accents", opened).ok()));
}

const CELL: f32 = 34.;
const ROW: f32 = 50.;

impl Render for Accents {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let (vw, vh) = (f32::from(size.width), f32::from(size.height));
        let width = CELL * self.choices.len() as f32 + 8.;
        let (x, y) = match &self.spot {
            Some(s) if s.height > 0. => (s.x - CELL / 2. - 2., if s.y - ROW - 6. >= 4. { s.y - ROW - 6. } else { s.y + s.height + 6. }),
            Some(s) => (s.x - CELL / 2. - 2., if s.y - ROW - 14. >= 4. { s.y - ROW - 14. } else { s.y + 22. }),
            None => ((vw - width) / 2., vh / 3.),
        };
        let x = x.clamp(4., (vw - width - 4.).max(4.));
        let y = y.clamp(4., (vh - ROW - 4.).max(4.));
        let cells = self.choices.iter().enumerate().map(|(i, choice)| {
            let on = self.selected == Some(i);
            div()
                .id(i)
                .w(px(CELL))
                .h(px(ROW - 8.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .rounded(gpui::px(crate::look::corner(8.)))
                .cursor_pointer()
                .when(on, |d| d.bg(color::row_picked()))
                .when(!on, |d| d.hover(|s| s.bg(color::row_hover())))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    pick(i, cx);
                })
                .child(div().text_size(px(19.)).line_height(px(22.)).child(choice.clone()))
                .child(div().text_size(px(10.)).line_height(px(12.)).when(!on, |d| d.text_color(rgb(color::muted()))).child(format!("{}", i + 1)))
        });
        div()
            .size_full()
            .font_family(crate::look::font())
            .text_color(rgb(color::text()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| close(cx))
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .h(px(ROW))
                    .p(px(4.))
                    .flex()
                    .items_center()
                    .rounded(gpui::px(crate::look::corner(12.)))
                    .border_1()
                    .border_color(rgb(color::line()))
                    .bg(rgb(color::panel()))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(cells),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letters_accents() {
        assert_eq!(of('e'), ["è", "é", "ê", "ë", "ē", "ė", "ę"]);
        assert_eq!(of('E')[1], "É");
        assert_eq!(of('S'), ["Ś", "Š"]);
        assert!(of('x').is_empty() && of('1').is_empty());
    }

    #[test]
    fn where_niri_says() {
        assert_eq!(Spot::of("Virtual-1 120 340 2 18", "Virtual-1 5 6"), Some(Spot { output: "Virtual-1".into(), x: 120., y: 340., height: 18. }));
        assert_eq!(Spot::of("", "eDP-1 5 6"), Some(Spot { output: "eDP-1".into(), x: 5., y: 6., height: 0. }));
        assert_eq!(Spot::of("", ""), None);
    }

    #[test]
    fn for_niri() {
        let text = niri_text();
        assert!(text.starts_with("hold-for-accents {\n    spawn \"/run/current-system/sw/bin/nami-desktop\" \"accents\"\n"), "{text}");
        assert!(text.contains("    letter \"e\" \"è\" \"é\" \"ê\" \"ë\" \"ē\" \"ė\" \"ę\"\n"));
        assert!(text.contains(r#"except "^(com\\.mitchellh\\.ghostty|"#));
    }
}
