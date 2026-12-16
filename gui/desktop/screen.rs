//! A screen's current size in niri's logical pixels. gpui's display size rounds the scale up
//! and isn't updated on mode or scale changes; a full-width surface's own size is right. Use
//! that inside full-screen surfaces, elsewhere the size the bar last measured (`of`).

use gpui::{App, DisplayId, PlatformDisplay};

/// Height from gpui's `display` aspect ratio, else `was`; `was` if `across` isn't known yet.
pub fn now(across: f32, display: Option<(f32, f32)>, was: (f32, f32)) -> (f32, f32) {
    if across <= 0. {
        return was;
    }
    let (width, height) = display.filter(|d| d.0 > 0. && d.1 > 0.).unwrap_or(was);
    (across, if width > 0. { height * across / width } else { height })
}

fn known(name: Option<uuid::Uuid>, gpui: (f32, f32), seen: &[(String, (f32, f32))]) -> (f32, f32) {
    let measured = name.and_then(|id| seen.iter().find(|(output, _)| crate::surface::output_id(output) == id)).map(|(_, size)| *size);
    measured.filter(|s| s.0 > 0. && s.1 > 0.).unwrap_or(gpui)
}

thread_local! {
    static SEEN: std::cell::RefCell<Vec<(String, (f32, f32))>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn note(output: &str, size: (f32, f32)) {
    SEEN.with_borrow_mut(|s| match s.iter_mut().find(|(o, _)| o == output) {
        Some(there) => there.1 = size,
        None => s.push((output.to_string(), size)),
    });
}

pub fn seen() -> Vec<(String, (f32, f32))> {
    SEEN.with_borrow(|s| s.clone())
}

fn gpui_size(display: &dyn PlatformDisplay) -> (f32, f32) {
    let size = display.bounds().size;
    (f32::from(size.width), f32::from(size.height))
}

/// In gpui pixels, UI scale not removed.
pub fn of(display: &dyn PlatformDisplay) -> (f32, f32) {
    SEEN.with_borrow(|seen| known(display.uuid().ok(), gpui_size(display), seen))
}

pub fn of_id(id: DisplayId, cx: &App) -> Option<(f32, f32)> {
    cx.displays().into_iter().find(|d| d.id() == id).map(|d| of(d.as_ref()))
}

/// Centred under `x`, or `margin` from the right when `x` is `None`. Inputs in gpui pixels,
/// result in UI units (divided by `look`).
pub fn right_under(screen: f32, x: Option<f32>, width: f32, margin: f32, look: f32) -> f32 {
    let Some(x) = x else { return margin };
    let screen = screen / look;
    (screen - x / look - width / 2.).min(screen - width - margin).max(margin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_as_it_is_now() {
        assert_eq!(now(1920., Some((1920., 1200.)), (1920., 1200.)), (1920., 1200.));
        assert_eq!(now(1440., Some((1440., 900.)), (1920., 1200.)), (1440., 900.));
        assert_eq!(now(1440., Some((1920., 1200.)), (1920., 1200.)), (1440., 900.));
        // At 1.5x gpui reports the 2x size (1440 wide); the bar is 1920.
        assert_eq!(now(1920., Some((1440., 900.)), (1440., 900.)), (1920., 1200.));
        assert_eq!(now(2304., Some((1440., 900.)), (1440., 900.)), (2304., 1440.));
        let (w, h) = now(2880. / 1.75, Some((1440., 900.)), (1440., 900.));
        assert!((w - 1645.714).abs() < 0.01 && (h - 1028.571).abs() < 0.01, "{w} {h}");
        assert_eq!(now(0., Some((1440., 900.)), (1920., 1200.)), (1920., 1200.));
        assert_eq!(now(1440., None, (1920., 1200.)), (1440., 900.));
    }

    #[test]
    fn a_screen_by_its_bar_else_gpui_s() {
        let edp = crate::surface::output_id("eDP-1");
        let hdmi = crate::surface::output_id("HDMI-A-1");
        let seen = vec![("eDP-1".to_string(), (1920., 1200.)), ("HDMI-A-1".to_string(), (2560., 1440.))];
        assert_eq!(known(Some(edp), (1440., 900.), &seen), (1920., 1200.));
        assert_eq!(known(Some(hdmi), (2560., 1440.), &seen), (2560., 1440.));
        assert_eq!(known(Some(crate::surface::output_id("DP-2")), (1280., 800.), &[]), (1280., 800.));
        assert_eq!(known(None, (1280., 800.), &seen), (1280., 800.));
        assert_eq!(known(Some(edp), (1440., 900.), &[("eDP-1".to_string(), (0., 0.))]), (1440., 900.));
    }

    #[test]
    fn measured_again_after_a_change() {
        note("Virtual-9", (1920., 1200.));
        let id = Some(crate::surface::output_id("Virtual-9"));
        assert_eq!(SEEN.with_borrow(|s| known(id, (1920., 1200.), s)), (1920., 1200.));
        note("Virtual-9", now(960., Some((960., 600.)), (1920., 1200.)));
        assert_eq!(SEEN.with_borrow(|s| known(id, (960., 600.), s)), (960., 600.));
        note("Virtual-9", now(1280., Some((960., 600.)), (960., 600.)));
        assert_eq!(SEEN.with_borrow(|s| known(id, (960., 600.), s)), (1280., 800.));
        assert_eq!(seen().iter().filter(|(o, _)| o == "Virtual-9").count(), 1);
    }

    #[test]
    fn a_panel_under_its_item_on_the_screen_as_it_is() {
        assert_eq!(right_under(1920., Some(1800.), 320., 8., 1.), 8.);
        assert_eq!(right_under(1920., Some(1500.), 320., 8., 1.), 260.);
        // Against gpui's 1440 the icon is off-screen.
        assert_eq!(right_under(1440., Some(1500.), 320., 8., 1.), 8.);
        assert_eq!(right_under(1920., Some(10.), 320., 8., 1.), 1920. - 320. - 8.);
        assert_eq!(right_under(1920., None, 320., 8., 1.), 8.);
        assert_eq!(right_under(2400., Some(1875.), 320., 8., 1.25), 260.);
    }
}
