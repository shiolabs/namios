//! The desktop an update brought takes this one's place, without logging out: once nobody has
//! touched the computer for a while, this one ends, and niri's loop (namios-shell's niri.kdl)
//! starts the one the system has now. The bar and the Dock are gone for a second.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Seconds without a key or the pointer, at most: half the time to a locked screen when that's less.
pub const QUIET: u64 = 180;

const DESKTOP: &str = "/run/current-system/sw/bin/nami-desktop";

/// The program this desktop is, as it started.
static STARTED_AS: OnceLock<Option<PathBuf>> = OnceLock::new();

fn here() -> Option<PathBuf> {
    std::fs::canonicalize(DESKTOP).ok()
}

/// As the desktop starts.
pub fn started() {
    STARTED_AS.get_or_init(here);
}

/// Only the desktop the system runs has a loop that starts the next.
fn is_newer(started: Option<&PathBuf>, now: Option<&PathBuf>) -> bool {
    started.zip(now).is_some_and(|(a, b)| a != b)
}

/// `nami-desktop newer`, swayidle's: ends this desktop if the system has another. Not while the
/// screen is locked (this one keeps the lock up) or recorded.
pub fn take_over(cx: &mut gpui::App) {
    let recording = cx.global::<crate::capture::Shared>().0.read(cx).recording.is_some();
    if recording || crate::power::locked() || !is_newer(STARTED_AS.get().and_then(Option::as_ref), here().as_ref()) {
        return;
    }
    eprintln!("nami-desktop: an update brought a newer desktop: it takes over");
    cx.quit();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_desktop_in_the_system_is_newer() {
        let (a, b) = (PathBuf::from("/nix/store/a/bin/nami-desktop"), PathBuf::from("/nix/store/b/bin/nami-desktop"));
        assert!(is_newer(Some(&a), Some(&b)) && !is_newer(Some(&a), Some(&a)));
        // One that isn't the system's (built by hand), or a system without: stays.
        assert!(!is_newer(None, Some(&b)) && !is_newer(Some(&a), None));
    }
}
