//! Sound effects from the freedesktop theme, played with `pw-play`.
//! Gated by Settings › Sound and skipped while muted; Do Not Disturb holds back only Alert.
//! Each play is logged to `$XDG_RUNTIME_DIR/nami-desktop-sounds` for tests/vm-quick.sh.

use std::time::Duration;

use gpui::App;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Volume,
    Shutter,
    Trash,
    Plugged,
    /// Held back by Do Not Disturb.
    Alert,
    /// Played even with sound effects off: the user asked for it.
    Timer,
}

impl Effect {
    fn name(self) -> &'static str {
        match self {
            Effect::Volume => "volume",
            Effect::Shutter => "shutter",
            Effect::Trash => "trash",
            Effect::Plugged => "plugged",
            Effect::Alert => "alert",
            Effect::Timer => "timer",
        }
    }

    fn sound(self) -> std::path::PathBuf {
        crate::sound::theme_sound(match self {
            Effect::Volume => "audio-volume-change",
            Effect::Shutter => "camera-shutter",
            Effect::Trash => "trash-empty",
            Effect::Plugged => "power-plug",
            Effect::Alert => "message",
            Effect::Timer => "complete",
        })
    }
}

/// Relative to the current output volume.
const LEVEL: &str = "0.6";

fn wanted(effect: Effect, cx: &App) -> bool {
    let now = cx.global::<crate::settings::Now>().0.read(cx);
    match effect {
        Effect::Timer => true,
        Effect::Volume => now.volume_feedback,
        _ => now.play_effects,
    }
}

pub fn play(effect: Effect, cx: &App) {
    if !wanted(effect, cx) {
        return;
    }
    play_file(effect, effect.sound());
}

/// Plays while `wpctl` checks mute in parallel: checking first added a noticeable delay.
pub fn play_file(effect: Effect, file: std::path::PathBuf) {
    std::thread::spawn(move || {
        let asked = std::thread::spawn(|| crate::bounded::text("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], Duration::from_secs(2)));
        let how = play_now(effect, &file);
        let level = asked.join().unwrap_or_default();
        if level.is_empty() || level.contains("[MUTED]") {
            note(effect, "muted");
        } else {
            noted(effect, &file, how);
        }
    });
}

/// Preloads each file and runs `pw-play` once so the first play isn't delayed.
pub fn warm() {
    std::thread::spawn(|| {
        for effect in [Effect::Volume, Effect::Shutter, Effect::Trash, Effect::Plugged, Effect::Alert, Effect::Timer] {
            let _ = std::fs::read(effect.sound());
        }
        crate::bounded::output(std::process::Command::new("pw-play").arg("--version"), Duration::from_secs(2));
    });
}

/// Skips the mute check, for callers that just unmuted.
pub fn play_unmuted(effect: Effect, cx: &App) {
    if !wanted(effect, cx) {
        return;
    }
    let file = effect.sound();
    std::thread::spawn(move || played(effect, &file));
}

fn played(effect: Effect, file: &std::path::Path) {
    let how = play_now(effect, file);
    noted(effect, file, how);
}

/// Returns "played" or "failed".
fn play_now(effect: Effect, file: &std::path::Path) -> &'static str {
    let (level, role) = if effect == Effect::Alert { ("1", "Notification") } else { (LEVEL, "Event") };
    let played = crate::bounded::output(
        std::process::Command::new("pw-play").args(["--volume", level, "-P", &format!("{{ media.name = \"namios-{}\" media.role = \"{role}\" }}", effect.name())]).arg(file),
        Duration::from_secs(5),
    );
    if played.is_some_and(|o| o.status.success()) { "played" } else { "failed" }
}

fn noted(effect: Effect, file: &std::path::Path, how: &str) {
    match file.file_stem().and_then(|s| s.to_str()).filter(|_| effect == Effect::Alert) {
        Some(sound) => note(effect, &format!("{how} {sound}")),
        None => note(effect, how),
    }
}

fn note(effect: Effect, how: &str) {
    use std::io::Write;
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(std::path::Path::new(&dir).join("nami-desktop-sounds")) {
        let _ = writeln!(file, "{} {how}", effect.name());
    }
}
