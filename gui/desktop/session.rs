//! `nami-desktop session`: what namiOS's settings do in a session whose shell is another package's
//! (namios-session.service). niri's settings, the theme, night light, idle, the lid, low battery and
//! the lock before sleep, as nami-desktop does them in its own; no window, bar or notification.

use std::time::Duration;

use crate::settings::Settings;

/// `--wanted`: whether the shell is another's, for the service's ExecCondition.
pub fn command(args: &[String]) -> i32 {
    let wanted = crate::roles::others_shell().is_some();
    match args.first().map(String::as_str) {
        Some("--wanted") => i32::from(!wanted),
        _ if !wanted => {
            eprintln!("nami-desktop: namiOS's own shell applies its settings itself");
            0
        }
        _ => run(),
    }
}

fn run() -> i32 {
    let mut had: Option<Settings> = None;
    let mut read_at = None;
    crate::surface::scheme_again();
    crate::running::start();
    loop {
        let changed = crate::settings::modified();
        if changed != read_at || had.is_none() {
            read_at = changed;
            match crate::settings::try_read() {
                Ok(now) => {
                    crate::settle(had.as_ref(), &now);
                    had = Some(now);
                }
                Err(e) => {
                    eprintln!("settings file: {e}");
                    // (Its defaults until it's mended, or niri would have none of namiOS's.)
                    if had.is_none() {
                        let now = crate::settings::read();
                        crate::settle(None, &now);
                        had = Some(now);
                    }
                }
            }
        }
        // Light or dark, picked in the other shell.
        if crate::surface::scheme_again() {
            crate::settings::tell_gtk3();
            crate::settings::retell_niri();
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
