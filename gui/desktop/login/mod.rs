//! Login screen (`nami-desktop greeter`, run by greetd) and lock screen (`nami-desktop
//! lock-screen`). Shared look in `face`, greetd IPC in `greetd`, first start in `setup`.

pub mod bluetooth;
pub mod face;
pub mod greetd;
pub mod greeter;
pub mod lock;
pub mod lock_component;
pub mod pam;
pub mod setup;
pub mod setup_draw;

use std::path::PathBuf;

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::{PlatformDisplay, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};

pub fn over_screen(namespace: &str, display: &dyn PlatformDisplay, asks: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(display.bounds())),
        titlebar: None,
        focus: asks,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some(namespace.into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: namespace.into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(gpui::px(-1.)),
            keyboard_interactivity: if asks { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None },
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub fn application(run: impl FnOnce(&mut gpui::App) + 'static) {
    unsafe { libc::setlocale(libc::LC_ALL, c"".as_ptr()) };
    gpui_platform::application().with_assets(crate::icons::Assets).with_quit_mode(gpui::QuitMode::Explicit).run(move |cx: &mut gpui::App| {
        let fonts = [&include_bytes!("../../../../nami/gui/fonts/Geist-Regular.ttf")[..], include_bytes!("../../../../nami/gui/fonts/Geist-Medium.ttf"), include_bytes!("../../../../nami/gui/fonts/Geist-SemiBold.ttf")];
        cx.text_system().add_fonts(fonts.into_iter().map(std::borrow::Cow::Borrowed).chain(crate::designs::fonts()).collect()).ok();
        crate::input::bind_keys(cx);
        run(cx);
    });
}

/// `nami login-check` waits for `drawn=yes` before marking a new version good.
pub static DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Read by tests/vm-quick.sh.
pub fn say_state(what: &str, state: &str) {
    thread_local! { static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) }; }
    let drawn;
    let state = if what == "nami-greeter" && DRAWN.load(std::sync::atomic::Ordering::Relaxed) {
        drawn = format!("{state}drawn=yes\n");
        drawn.as_str()
    } else {
        state
    };
    if LAST.with(|l| *l.borrow() == state) {
        return;
    }
    LAST.with(|l| *l.borrow_mut() = state.to_string());
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let path = PathBuf::from(dir).join(what);
    let new = path.with_extension("new");
    if std::fs::write(&new, state).is_ok() {
        let _ = std::fs::rename(new, path);
    }
}

/// As listed by /etc/namios/greeter/about.sh.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Person {
    pub login: String,
    pub name: String,
    pub picture: Option<PathBuf>,
    pub desktop: String,
    /// Copied at their last logout.
    pub wall: Option<PathBuf>,
    pub light: bool,
    pub still: bool,
    pub hint: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Desktop {
    pub id: String,
    pub name: String,
    pub exec: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub host: String,
    pub people: Vec<Person>,
    pub desktops: Vec<Desktop>,
    pub first: String,
    pub last: String,
}

/// A failed or timed-out run gives None, never an empty user list.
pub fn about_read(out: Option<std::process::Output>) -> Option<About> {
    let out = out.filter(|o| o.status.success())?;
    Some(about_of(&String::from_utf8_lossy(&out.stdout)))
}

pub fn first_start(about: Option<&About>) -> bool {
    about.is_some_and(|a| a.people.is_empty())
}

pub fn about_of(text: &str) -> About {
    let mut about = About::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or("").to_string();
        match f[0] {
            "host" => about.host = at(1),
            "person" => {
                let (login, said) = (at(1), at(2));
                let name = if said == login || said.is_empty() {
                    let mut c = login.chars();
                    c.next().map(|first| first.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                } else {
                    said
                };
                let path = |s: String| (!s.is_empty()).then(|| PathBuf::from(s));
                about.people.push(Person { login, name, picture: path(at(3)), desktop: at(4), wall: path(at(5)), light: at(6) == "light", still: at(7) == "still", hint: at(8) });
            }
            "desktop" => {
                let id = at(1);
                let name = if at(2).is_empty() { id.clone() } else { at(2) };
                about.desktops.push(Desktop { id, name, exec: at(3) });
            }
            "default" => about.first = at(1),
            "last" => about.last = at(1),
            _ => {}
        }
    }
    about
}

/// Re-read periodically so a new copy shows at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Copied {
    pub at: u64,
    pub light: bool,
    pub still: bool,
    /// One that's built in.
    pub design: Option<String>,
}

impl Copied {
    fn of(at: u64, look: &str) -> Copied {
        let mut lines = look.lines();
        let (light, still) = (lines.next() == Some("light"), lines.next() == Some("still"));
        Copied { at, light, still, design: lines.next().filter(|d| crate::designs::is_built_in(d)).map(String::from) }
    }
}

pub const WALLS: &str = "/var/lib/namios-greeter-walls";

pub fn copied() -> std::collections::HashMap<String, Copied> {
    use std::os::unix::fs::MetadataExt;
    let mut all = std::collections::HashMap::new();
    for entry in std::fs::read_dir(WALLS).into_iter().flatten().flatten() {
        let path = entry.path();
        let (Some(login), Some("png")) = (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str())) else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        let look = std::fs::read_to_string(path.with_extension("look")).unwrap_or_default();
        all.insert(login.to_string(), Copied::of(meta.mtime() as u64, &look));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_start_only_when_nobody_was_read() {
        use std::os::unix::process::ExitStatusExt;
        let out = |code: i32, said: &str| Some(std::process::Output { status: std::process::ExitStatus::from_raw(code << 8), stdout: said.as_bytes().to_vec(), stderr: vec![] });
        assert!(about_read(None).is_none());
        assert!(!first_start(about_read(None).as_ref()));
        assert!(!first_start(about_read(out(1, "host\tx\n")).as_ref()));
        assert!(first_start(about_read(out(0, "host\tx\nlast\t\n")).as_ref()));
        assert!(!first_start(about_read(out(0, "host\tx\nperson\tada\tAda\t\t\t\tdark\t\t\n")).as_ref()));
    }

    #[test]
    fn a_persons_look() {
        let of = |look: &str| { let c = Copied::of(1, look); (c.light, c.still, c.design) };
        assert_eq!(of("light\n"), (true, false, None));
        assert_eq!(of("dark\nstill\n"), (false, true, None));
        assert_eq!(of("light\n\nmaterial\n"), (true, false, Some("material".into())));
        assert_eq!(of("dark\nstill\nmine\n"), (false, true, None), "it's in the person's home");
    }

    #[test]
    fn who_may_log_in_and_their_desktops() {
        let said = "host\tnamitest\nperson\tada\tAda\t/var/lib/AccountsService/icons/ada\tniri\t/var/lib/namios-greeter-walls/ada.png\tlight\tstill\tthe usual\nperson\tanna\tanna\t\t\t\tdark\t\t\ndesktop\tniri\tniri\tniri-session\ndesktop\tterminal\t\tfoot\ndefault\tniri\nlast\tanna\n";
        let about = about_of(said);
        assert_eq!(about.host, "namitest");
        assert_eq!(about.people.len(), 2);
        let ada = &about.people[0];
        assert_eq!((ada.login.as_str(), ada.name.as_str(), ada.light, ada.still, ada.hint.as_str()), ("ada", "Ada", true, true, "the usual"));
        assert_eq!(ada.picture.as_deref(), Some(std::path::Path::new("/var/lib/AccountsService/icons/ada")));
        let anna = &about.people[1];
        assert_eq!((anna.name.as_str(), anna.picture.is_none(), anna.wall.is_none(), anna.light), ("Anna", true, true, false));
        assert_eq!(about.desktops[1], Desktop { id: "terminal".into(), name: "terminal".into(), exec: "foot".into() });
        assert_eq!((about.first.as_str(), about.last.as_str()), ("niri", "anna"));
    }
}
