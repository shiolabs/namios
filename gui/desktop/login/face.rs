//! Shared look of the login and lock screens: wallpaper, clock, avatar, password pill, corner.

use crate::look::Type as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use crate::look::Press;
use gpui::{AnyElement, Div, Entity, FontWeight, ObjectFit, RenderImage, Rgba, SharedString, Window, div, img, rgb, rgba};

use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::px;
use crate::look::text;

pub const SLATE: u32 = 0x2a3650;
/// Matches niri's boot background so there is no colour change before the wallpaper loads.
pub const BOOT: u32 = 0x000000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Tone {
    pub light: bool,
}

impl Tone {
    pub fn text(self) -> u32 {
        if self.light { 0x1b2232 } else { 0xf7f8f8 }
    }
    pub fn muted(self) -> u32 {
        if self.light { 0x2a3650 } else { 0xd5dbe5 }
    }
    pub fn faint(self) -> u32 {
        if self.light { 0x56657f } else { 0xaab3c4 }
    }
    pub fn field(self) -> Rgba {
        rgba(if self.light { 0xffffff8c } else { 0x1a22335c })
    }
    pub fn line(self) -> Rgba {
        rgba(if self.light { 0x2a365026 } else { 0xffffff2e })
    }
    pub fn strong(self) -> Rgba {
        rgba(if self.light { 0x45577a66 } else { 0xffffff66 })
    }
    pub fn dim(self) -> f32 {
        if self.light { 0.18 } else { 0.24 }
    }
}

pub fn picture(mut made: image::RgbaImage) -> Arc<RenderImage> {
    // gpui expects BGRA.
    for pixel in made.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(made)]))
}

/// `soft` is blurred, `sharp` unblurred to fade into.
#[derive(Clone)]
pub struct Wall {
    pub soft: Arc<RenderImage>,
    pub sharp: Arc<RenderImage>,
}

/// Slow: keep off the UI thread.
pub fn wall(path: &Path, width: u32, height: u32) -> Option<Wall> {
    let (width, height) = (width.clamp(64, 3840), height.clamp(64, 2400));
    let sharp = crate::wall::exactly(path, width, height)?;
    // Pad past the edges so the blur doesn't darken them.
    let (w, h) = ((width / 4).max(16), (height / 4).max(16));
    let edge = 16;
    let small = image::imageops::resize(&sharp, w + 2 * edge, h + 2 * edge, image::imageops::FilterType::Triangle);
    let blurred = image::imageops::fast_blur(&small, 12.);
    let soft = image::imageops::crop_imm(&blurred, edge, edge, w, h).to_image();
    Some(Wall { soft: picture(soft), sharp: picture(sharp) })
}

/// `soft` 0 is sharp, 1 blurred; boot black until the wallpaper loads.
pub fn backdrop(wall: Option<&Wall>, soft: f32, tone: Tone, dim: f32) -> Div {
    let fill = |d: Div| d.absolute().top_0().left_0().size_full();
    // Overhang so a stretched image leaves no edge line.
    let past = |d: Div| d.absolute().top(gpui::px(-2.)).left(gpui::px(-2.)).right(gpui::px(-2.)).bottom(gpui::px(-2.));
    fill(div())
        .bg(rgb(BOOT))
        .overflow_hidden()
        .when_some(wall, |d, wall| {
            d.child(past(div()).child(img(wall.sharp.clone()).size_full().object_fit(ObjectFit::Cover)))
                .child(past(div()).opacity(soft.clamp(0., 1.)).child(img(wall.soft.clone()).size_full().object_fit(ObjectFit::Cover)))
        })
        .child(fill(div()).bg(rgb(if tone.light { 0xffffff } else { 0x000000 })).opacity((dim * soft).clamp(0., 1.)))
}

/// `hours`: as `namios.bar.clock`; "" is the language's.
pub fn clock(tone: Tone, hours: &str) -> Div {
    let tm = crate::system::local_now();
    let date = crate::system::strftime(crate::system::dated(c"%A %-d %B", c"%A, %B %-d"), &tm);
    let time = crate::system::clock_of(&tm, hours, false).replace(' ', "\u{202f}");
    div()
        .flex()
        .flex_col()
        .items_center()
        .child(div().type_size(19.).font_weight(FontWeight::MEDIUM).text_color(rgb(tone.muted())).child(date))
        .child(div().display(104.).text_color(rgb(tone.text())).child(time))
}

pub fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

pub fn avatar(name: &str, picture: Option<&Path>, size: f32, tone: Tone) -> AnyElement {
    let round = div().size(px(size)).flex_none().rounded_full().border_1().border_color(tone.line()).overflow_hidden();
    match picture {
        Some(path) => round.child(img(path.to_path_buf()).size_full().rounded_full().object_fit(ObjectFit::Cover)).into_any_element(),
        None => round
            .bg(rgb(crate::look::color::accent_fill()))
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(crate::look::color::on_accent()))
            .text_size(px(size * 0.42))
            .font_weight(FontWeight::SEMIBOLD)
            .child(initial(name))
            .into_any_element(),
    }
}

/// Current x offset of the wrong-password shake; `None` at rest.
pub fn shaken(since: Option<Instant>) -> Option<f32> {
    since.and_then(|t| crate::motion::shake(t.elapsed()))
}

/// Draws the placeholder `said` itself, in the tone's colour.
#[allow(clippy::too_many_arguments)]
pub fn password_pill(input: &Entity<TextInput>, focused: bool, caps: bool, busy: bool, said: &str, go_said: &'static str, shake: Option<f32>, tone: Tone, go: impl Fn(&mut Window, &mut gpui::App) + 'static, cx: &gpui::App) -> Div {
    let typed = !input.read(cx).content.is_empty();
    div()
        .relative()
        .left(px(shake.unwrap_or(0.)))
        .w(px(240.))
        .h(px(34.))
        .pl(px(14.))
        .pr(px(5.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(crate::look::ends(34.))
        .bg(tone.field())
        .border_1()
        .border_color(if focused { tone.strong() } else { tone.line() })
        .text_color(rgb(tone.text()))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .child(input.clone())
                .when(!typed, |d| d.child(div().absolute().top_0().left_0().h_full().flex().items_center().text_size(px(text::CALLOUT)).text_color(rgb(tone.faint())).child(said.to_string()))),
        )
        .when(caps, |d| d.child(div().flex_none().child(glyph("caps-lock", 16., tone.muted()))))
        .child(
            div()
                .id("go")
                .flex_none()
                .size(px(24.))
                .rounded(crate::look::ends(24.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .press()
                .border_1()
                .role(gpui::Role::Button)
                .aria_label(go_said)
                .when(typed && !busy, |d| d.hover(|s| s.opacity(0.88)))
                .when(typed, |d| d.bg(rgb(crate::look::color::accent_fill())).border_color(rgba(0)))
                .when(!typed, |d| d.border_color(tone.line()))
                .when(busy, |d| d.opacity(0.5))
                .child(glyph("arrow", 14., if typed { crate::look::color::on_accent() } else { tone.faint() }))
                .on_click(move |_, window, cx| go(window, cx)),
        )
}

/// Fixed height so the layout doesn't shift.
pub fn under(said: &str, strong: bool, hint: Option<&str>, tone: Tone) -> Div {
    div()
        .h(px(36.))
        .w(px(360.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(3.))
        .text_size(px(text::CALLOUT))
        .child(div().text_color(rgb(tone.text())).when(strong, |d| d.font_weight(FontWeight::MEDIUM)).child(said.to_string()))
        .when_some(hint, |d, hint| d.child(div().max_w(px(360.)).truncate().text_color(rgb(tone.muted())).child(format!("Hint: {hint}"))))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub battery: Option<u32>,
    pub charging: bool,
    pub online: bool,
    /// As `network.kind` for a component.
    pub kind: String,
    pub layouts: Vec<String>,
    pub layout: usize,
}

impl Status {
    /// Blocks briefly: keep off the UI thread.
    pub fn now() -> Status {
        let own = crate::battery::own();
        let read = |what: &str| own.as_ref().and_then(|b| std::fs::read_to_string(b.join(what)).ok());
        let battery = read("capacity").and_then(|c| c.trim().parse().ok());
        let charging = read("status").is_some_and(|s| s.trim() == "Charging");
        let net = crate::bounded::text("nmcli", &["-t", "-f", "CONNECTIVITY", "general"], Duration::from_secs(3));
        let kind = match crate::system::online() { crate::system::Online::Wired => "wired", crate::system::Online::Wireless => "wireless", crate::system::Online::No => "" };
        let mut status = Status { battery, charging, online: net.trim() != "none", kind: kind.into(), ..Status::default() };
        status.read_layouts();
        status
    }

    pub fn read_layouts(&mut self) {
        let said = crate::bounded::text("niri", &["msg", "-j", "keyboard-layouts"], Duration::from_secs(2));
        if let Ok(k) = serde_json::from_str::<serde_json::Value>(&said) {
            self.layouts = k["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_string)).collect();
            self.layout = k["current_idx"].as_u64().unwrap_or(0) as usize;
        }
    }
}

fn battery_glyph(percent: u32) -> &'static str {
    if percent >= 95 { "battery-full" } else if percent >= 50 { "battery-medium" } else if percent >= 20 { "battery-low" } else { "battery-empty" }
}

pub fn corner(status: &Status, tone: Tone, next_layout: impl Fn(&mut Window, &mut gpui::App) + 'static) -> Div {
    let layout: Option<SharedString> = (status.layouts.len() > 1).then(|| status.layouts.get(status.layout).cloned().unwrap_or_default().into());
    div()
        .absolute()
        .top(px(16.))
        .right(px(16.))
        .flex()
        .items_center()
        .gap(px(12.))
        .when_some(layout, |d, name| {
            d.child(
                div()
                    .id("layout")
                    .h(px(22.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(crate::look::round(6.))
                    .border_1()
                    .border_color(tone.line())
                    .hover(move |s| s.bg(tone.field()))
                    .cursor_pointer()
                    .press()
                    .text_size(px(text::META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(tone.muted()))
                    .child(name)
                    .on_click(move |_, window, cx| next_layout(window, cx)),
            )
        })
        .child(glyph(if status.online { "wifi" } else { "wifi-off" }, 17., tone.muted()))
        .when_some(status.battery, |d, b| d.child(glyph(battery_glyph(b), 17., tone.muted())))
}

/// Boot splash mark where plymouth drew it, so the login screen can fade it out.
pub struct BootMark {
    ring: Arc<RenderImage>,
    inner: Arc<RenderImage>,
    /// Physical pixels.
    size: u32,
    at: (u32, u32),
}

/// Must match namios-boot's plymouth script.
pub fn boot_mark_size(height: u32) -> u32 {
    let want = height as f32 * 56. / 1440.;
    if want >= 98. {
        112
    } else if want >= 78. {
        84
    } else if want >= 64. {
        72
    } else if want >= 52. {
        56
    } else if want >= 44. {
        48
    } else {
        40
    }
}

impl BootMark {
    pub fn read(width: u32, height: u32) -> Option<BootMark> {
        let size = boot_mark_size(height);
        let load = |part: &str| image::open(format!("/run/plymouth/themes/nami/{part}-{size}.png")).ok().map(|i| picture(i.to_rgba8()));
        Some(BootMark { ring: load("ring")?, inner: load("inner")?, size, at: (width / 2 - size / 2, height / 2 - size / 2) })
    }

    pub fn drawn(&self, scale: f32, opacity: f32) -> Div {
        let (x, y, s) = (self.at.0 as f32 / scale, self.at.1 as f32 / scale, self.size as f32 / scale);
        // Physical pixels, independent of the Text size setting.
        let at = |picture: &Arc<RenderImage>| div().absolute().left(gpui::px(x)).top(gpui::px(y)).size(gpui::px(s)).child(img(picture.clone()).size_full());
        div().absolute().top_0().left_0().size_full().opacity(opacity).child(at(&self.ring)).child(at(&self.inner))
    }
}

pub fn eased(since: Instant, length: Duration) -> f32 {
    let t = since.elapsed().as_secs_f32() / length.as_secs_f32().max(0.001);
    crate::motion::ease_out()(t.min(1.))
}

pub fn in_out(since: Instant, delay: Duration, length: Duration) -> f32 {
    let t = (since.elapsed().as_secs_f32() - delay.as_secs_f32()) / length.as_secs_f32().max(0.001);
    crate::motion::ease_in_out()(t.clamp(0., 1.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_screens_mark_is_where_plymouth_drew_it() {
        assert_eq!(boot_mark_size(1440), 56);
        assert_eq!(boot_mark_size(800), 40);
        assert_eq!(boot_mark_size(2160), 84);
        assert_eq!(boot_mark_size(2880), 112);
        assert_eq!(boot_mark_size(1600), 56);
    }


    #[test]
    fn a_first_letter() {
        assert_eq!(initial("ada"), "A");
        assert_eq!(initial("  Østergaard"), "Ø");
        assert_eq!(initial(""), "?");
    }
}
