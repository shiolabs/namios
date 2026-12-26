<p align="center">
  <a href="https://namios.dev/namios"><img src="docs/readme/hero.png" width="100%" alt="namiOS, alpha: the whole computer, from one file. A declarative Linux distribution with a desktop of its own, built on nami. Beside it, the desktop: Now Playing, Control Center and the Dock."></a>
</p>

<p align="center">
  <a href="https://namios.dev/welcome">Download</a> ·
  <a href="https://namios.dev/docs/namios/system-nami">Docs</a> ·
  <a href="https://github.com/orgs/shiolabs/projects/1">Roadmap</a> ·
  <a href="https://github.com/shiolabs/namios/discussions/categories/ideas">Ideas</a>
</p>

**namiOS is a declarative Linux distribution, built on [nami](https://github.com/shiolabs/nami).** One file says who uses the computer, its apps and its settings. Change a line, and nami builds the next version of the computer from it.

```hcl
from nami import namios
from nixpkgs import {
    firefox
    steam
}

system laptop {
    timezone Europe/Copenhagen
    packages {
        namios
        firefox
        steam
    }
    users {
        ada {
            admin true
        }
    }
}
```

You never have to open it: Settings and the Apps window write the same file.

> namiOS is in alpha. Install it on a computer you can reinstall, and [tell us what breaks](#problems-and-ideas).

## Undo anything

Every change is a new version of the computer. Go back to an earlier one in History, or from the boot menu. An update that doesn't start goes back by itself.

<p>
  <img src="docs/readme/history.webp" width="49%" alt="History in Settings: each change to the computer's apps, newest first, with Go Back to Here on each.">
  <img src="docs/readme/restore.webp" width="49%" alt="Go Back in Time: a deleted photo from the Photos folder, opened to look at before it's brought back.">
</p>

Deleted a file? Go Back in Time brings it back from your backups.

## A desktop of its own

<p>
  <img src="docs/readme/controls.webp" width="49%" alt="Control Center: Wi-Fi, Bluetooth, Receiving, Do Not Disturb, the microphone and the display's brightness.">
  <img src="docs/readme/search.webp" width="49%" alt="Search with photo typed: apps, a page of Settings and a file, one to a line.">
</p>

Windows scroll in a row, tile or float. Switch when you like:

<p>
  <img src="docs/readme/scrolling.webp" width="32.5%" alt="Files, Text Editor and Image Viewer side by side in a row that scrolls.">
  <img src="docs/readme/tiling.webp" width="32.5%" alt="The same three windows tiled to fill the screen.">
  <img src="docs/readme/floating.webp" width="32.5%" alt="The same three windows floating over each other.">
</p>

## Try it

1. Get the USB Writer or the ISO from [namios.dev/welcome](https://namios.dev/welcome).
2. Start the computer from the USB drive. namiOS runs from it, and your disk stays as it is.
3. Like it? Install it from there. It can encrypt the disk and keep Windows beside it.

It runs on 64-bit Intel and AMD computers with UEFI, and in a virtual machine.

## Problems and ideas

- **Problems:** on namiOS, `nami report` sends us what went wrong, with what it
  would send shown first. Or [open an issue](https://github.com/shiolabs/namios/issues).
- **Ideas:** post one in [Ideas](https://github.com/shiolabs/namios/discussions/categories/ideas)
  and vote for others'. The most-wanted become requests.
- **Requests:** [open one](https://github.com/shiolabs/namios/issues/new/choose),
  or give an existing one a 👍. We build the most-wanted first.
- **[Roadmap](https://github.com/orgs/shiolabs/projects/1):** every request for
  nami and namiOS, and where it stands.
- **Security problems:** see [SECURITY.md](SECURITY.md).

<details>
<summary><b>Build it, and how it fits with nami</b></summary>

namiOS isn't a program of its own. Its code is built into nami's:

| Folder | What it is | Built into |
|---|---|---|
| `src/` | namiOS's part of the `nami` command: making a USB drive or ISO (`nami usb`, `nami iso`), installing (`nami install-to`), the systems as the computer's history, its daily update | `nami` (shiolabs/nami's `src/nami_os.rs` is the one place it plugs in) |
| `gui/` | Settings' own pages, the desktop (`nami-desktop`), the namiOS USB Writer (`namios-installer`) | the nami app (shiolabs/nami's `gui/`, with its `namios` feature) |
| `packages/` | namiOS's own packages: `namios` (all of namiOS), `namios-bare` (without its apps and tools) and its parts, `namios-*` | `nami`, beside nami's own packages |
| `desktop/` | namiOS's patches to niri, and how niri is built with them | namiOS's niri package |
| `system.nami` | namiOS as the ISO has it | the ISO |
| `dev/` | measuring a laptop's battery drain and sleep; drawing the boot screen's mark | |

### Build it

You need Rust (stable) on an x86_64 Linux computer with glibc, and, for the
app, the libraries its windows use (on Ubuntu: `pkg-config libfontconfig-dev
libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev
libwayland-dev`). Or nami: `nami shell` in `nami/` has the tools.

nami builds namiOS in when this repo is checked out beside it, in a folder
named `namios`:

```sh
mkdir namios-work && cd namios-work
git clone https://github.com/shiolabs/nami
git clone https://github.com/shiolabs/namios
git -C nami checkout "$(cat namios/nami.ref)"   # the nami this namiOS is built with

cd nami
cargo test --release                                     # nami with namiOS, and its unit tests
cargo test --features namios --manifest-path gui/Cargo.toml          # the app, the desktop and the USB Writer
cargo build --release --features namios --manifest-path gui/Cargo.toml
```

`./build.sh` in `nami/` makes the static `nami` that releases ship, with
namiOS in it. `NAMI_WITHOUT_NAMIOS=1` builds nami without it.

Never run a nami you built with `sudo` on your own computer: it changes the
computer as root. [CONTRIBUTING.md](CONTRIBUTING.md) says how to try changes.

</details>

## License

MIT, © Shio Labs: [LICENSE](LICENSE). A few parts keep their own licences,
among them the patches to niri (GPL-3.0-or-later, as niri is): [NOTICE](NOTICE).
