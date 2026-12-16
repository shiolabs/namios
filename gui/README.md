# gui: namiOS's part of the nami app

The nami app (`gui/` in shiolabs/nami) is nami's window on any Linux. On
namiOS it is also the system's Settings, and it builds namiOS's desktop and
its Installer. All of that is here; the app builds it in with its `namios`
feature when this repo is checked out beside nami's (the top README says how).

| Folder | What's in it |
|---|---|
| `mod.rs` | `Namios`, namiOS as the app sees it: what `os::Os` asks (its pages, sidebar, keys, routes, refresh, windows) |
| `pages/` | Settings' own pages: each category (`preferences.rs`), People, Backups, Transfer Your Files, About, Install |
| `shared/` | what those pages and the desktop both use: AirPods, a phone (KDE Connect's protocol), Wi-Fi, the sound, shortcuts, widgets, the wallpaper |
| `welcome.rs` (its moving pictures in `welcome_art.rs`, Try the Keys' keys in `try_keys.rs`), `whats_new.rs`, `install_namios.rs`, `timeline.rs` | namiOS's own windows: the welcome, What's New after an update, Install namiOS, the backups' timeline |
| `desktop/` | nami-desktop: the bar, the Dock, Control Center, the launcher, the login and lock screens, a phone with this computer (`phones/`) |
| `installer/` | namios-installer: the namiOS USB Writer (its writer, `gui/src/stick` in shiolabs/nami, is the app's too, for Move to namiOS) |
| `icons/pods/` | how the AirPods' flat glyphs are drawn |

The rule: the app's own code (`gui/src` in shiolabs/nami) never names
`namios` except in `main.rs` (the module) and `os.rs` (`Active`). Everything
else goes through `os::Os`, which `os::Plain` answers for nami's window alone.

From the folder both repos are in:

    cargo build --release --features namios --manifest-path nami/gui/Cargo.toml
    cargo test --features namios --manifest-path nami/gui/Cargo.toml

build the three programs (`nami-gui`, `nami-desktop`, `namios-installer`)
and run their unit tests. Without `--features namios`, the app is nami's
window alone, as shiolabs/nami builds it.
