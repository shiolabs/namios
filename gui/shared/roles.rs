//! Which package fills each role of this session's desktop: /etc/nami-os/desktops/<session>, a
//! `role value` to a line, which nami writes from the packages' `provides`. Unstable, as those are.

const DESKTOPS: &str = "/etc/nami-os/desktops";

/// namiOS's own shell, nami-desktop.
const OURS: &str = "namios-shell";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Roles {
    /// The packages.
    pub shell: String,
    pub notifications: String,
    pub lock_command: String,
}

fn of_text(text: &str) -> Roles {
    let said = |role: &str| text.lines().find_map(|l| l.strip_prefix(role)?.strip_prefix(' ')).unwrap_or_default().trim().to_string();
    Roles { shell: said("shell"), notifications: said("notifications"), lock_command: said("lock-command") }
}

/// None before nami 0.52, or for a desktop whose packages say no roles.
fn read() -> Option<Roles> {
    let dir = std::env::var_os("NAMI_DESKTOPS").map_or_else(|| DESKTOPS.into(), std::path::PathBuf::from);
    let session = std::env::var("XDG_CURRENT_DESKTOP").ok().and_then(|d| d.split(':').next().map(str::to_lowercase)).filter(|d| !d.is_empty() && !d.contains('/')).unwrap_or_else(|| "niri".into());
    std::fs::read_to_string(dir.join(session)).ok().map(|t| of_text(&t))
}

pub fn now() -> &'static Option<Roles> {
    static NOW: std::sync::OnceLock<Option<Roles>> = std::sync::OnceLock::new();
    NOW.get_or_init(read)
}

/// The package that is the shell, when it isn't namiOS's own.
pub fn others_shell() -> Option<&'static str> {
    now().as_ref().map(|r| r.shell.as_str()).filter(|s| !s.is_empty() && *s != OURS)
}

/// What locks the screen, when it isn't namiOS's own.
pub fn others_lock() -> Option<&'static str> {
    now().as_ref().map(|r| r.lock_command.as_str()).filter(|c| !c.is_empty() && *c != "nami-desktop lock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_nami_writes() {
        let r = of_text("desktop dux-desktop\ncompositor namios-niri\nshell dux\nshell-service dms.service\nlock-screen dux\nlock-command dms ipc call lock lock\nnotifications dux\n");
        assert_eq!(r, Roles { shell: "dux".into(), notifications: "dux".into(), lock_command: "dms ipc call lock lock".into() });
        assert_eq!(of_text(""), Roles::default());
    }
}
