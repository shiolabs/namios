<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/logo-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/readme/logo-light.png">
    <img src="docs/readme/logo-any.png" width="64" height="64" alt="namiOS">
  </picture>
</p>

<p align="center">
  <a href="https://namios.dev/welcome">Download</a> ·
  <a href="https://namios.dev/docs/namios/system-nami">Docs</a> ·
  <a href="https://github.com/orgs/shiolabs/projects/1">Roadmap</a> ·
  <a href="https://github.com/shiolabs/namios/discussions/categories/ideas">Ideas</a>
</p>

**namiOS is an immutable, declarative Linux distribution, built on [nami](https://github.com/shiolabs/nami).** `system.nami` declares users, packages and settings. Each change builds a new generation of the system.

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

Settings and the Apps window edit the same file. See [the nami language](https://namios.dev/language).

> namiOS is alpha software. Install it on a computer you can reinstall, and [report problems](#problems-and-ideas).

## Read-only package store

`/nix/store` is mounted read-only, for root too. Packages change only through nami.

## Generations and backups

Each change creates a generation. Roll back in History or from the boot menu. If an update does not boot, the previous generation starts.

<p>
  <img src="docs/readme/history.webp" width="49%" alt="History in Settings: each change to the computer's apps, newest first, with Go Back to Here on each.">
  <img src="docs/readme/restore.webp" width="49%" alt="Go Back in Time: a deleted photo from the Photos folder, opened to look at before it's brought back.">
</p>

Home directories are backed up hourly. Go Back in Time restores files from the backups.

## Desktop

<p>
  <img src="docs/readme/controls.webp" width="49%" alt="Control Center: Wi-Fi, Bluetooth, Receiving, Do Not Disturb, the microphone and the display's brightness.">
  <img src="docs/readme/search.webp" width="49%" alt="Search with photo typed: apps, a page of Settings and a file, one to a line.">
</p>

Three window modes: scrolling, tiling and floating.

<p>
  <img src="docs/readme/scrolling.webp" width="32.5%" alt="Files, Text Editor and Image Viewer side by side in a row that scrolls.">
  <img src="docs/readme/tiling.webp" width="32.5%" alt="The same three windows tiled to fill the screen.">
  <img src="docs/readme/floating.webp" width="32.5%" alt="The same three windows floating over each other.">
</p>

## How it is built

A small core, a standard set that comes with it, and packages. Every part is a line in a file. See the [design principles](https://namios.dev/namios/design-principles).

## Installation

1. Download the USB Writer or the ISO from [namios.dev/welcome](https://namios.dev/welcome).
2. Boot from the USB drive. The live system does not modify the disk.
3. Install from the live system. Disk encryption and dual boot with Windows are supported.

Requirements: a 64-bit Intel or AMD computer with UEFI, or a virtual machine.

## Problems and ideas

- **Problems:** `nami report` shows the report, then sends it. Or [open an issue](https://github.com/shiolabs/namios/issues).
- **Ideas:** post and vote in [Ideas](https://github.com/shiolabs/namios/discussions/categories/ideas).
  Ideas with the most votes become requests.
- **Requests:** [open one](https://github.com/shiolabs/namios/issues/new/choose),
  or vote on an existing one with 👍. Votes set the priority.
- **[Roadmap](https://github.com/orgs/shiolabs/projects/1):** the status of every
  request for nami and namiOS.
- **Security problems:** see [SECURITY.md](SECURITY.md).

<details>
<summary><b>Code layout and build</b></summary>

namiOS is compiled into nami:

| Directory | Contents | Built into |
|---|---|---|
| `src/` | namiOS's part of the `nami` command: making a USB drive or ISO (`nami usb`, `nami iso`), installing (`nami install-to`), system generations, the daily update | `nami` (shiolabs/nami's `src/nami_os.rs` is the one place it plugs in) |
| `gui/` | Settings' own pages, the desktop (`nami-desktop`), the namiOS USB Writer (`namios-installer`) | the nami app (shiolabs/nami's `gui/`, with its `namios` feature) |
| `packages/` | namiOS's own packages: `namios` (all of namiOS), `namios-bare` (without its apps and tools) and its parts, `namios-*` | `nami`, beside nami's own packages |
| `desktop/` | namiOS's patches to niri, and how niri is built with them | namiOS's niri package |
| `system.nami` | the ISO's configuration | the ISO |
| `dev/` | measuring a laptop's battery drain and sleep; drawing the boot screen's mark | |

### Build it

Requirements: stable Rust on x86_64 Linux with glibc. The app also needs
libraries (on Ubuntu: `pkg-config libfontconfig-dev
libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev
libwayland-dev`). With nami: `nami shell` in `nami/`.

The build includes namiOS when this repository is checked out next to nami's, in a
directory named `namios`:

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

`./build.sh` in `nami/` builds the static `nami` of the releases, including
namiOS. `NAMI_WITHOUT_NAMIOS=1` builds nami without it.

Do not run a locally built nami with `sudo` on your own computer. See
[CONTRIBUTING.md](CONTRIBUTING.md) for testing changes.

</details>

## License

MIT, © Shio Labs: [LICENSE](LICENSE). A few parts keep their own licences,
among them the patches to niri (GPL-3.0-or-later, as niri is): [NOTICE](NOTICE).
