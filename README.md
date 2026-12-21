# namiOS

namiOS is a declarative Linux distribution, built on
[nami](https://github.com/shiolabs/nami). The whole computer is written down
in one file, `/etc/nami/system.nami.yaml`: change a line, and nami builds the
next version of the computer from it.

**Status: alpha.** It's ready to try, and to install on a computer you can
reinstall. Expect rough edges, and please [tell us about them](#problems-and-ideas).

## What it is

- **Your computer, in files.** The system file says who uses the computer and
  the apps everyone gets. Each person's own apps and look are in their
  `~/.config/nami/user.nami.yaml`, and every choice in Settings is a line in it.
  This repo's [`system.nami.yaml`](system.nami.yaml) is namiOS as anyone
  downloads it.
- **Every change is a new version.** The earlier versions stay, and the boot
  menu can start any of them. An update that doesn't start goes back to the
  version before.
- **Its own desktop.** A bar, a Dock, Control Center, a launcher, and login
  and lock screens (`gui/desktop/`), on [niri](https://github.com/YaLTeR/niri)
  with namiOS's changes (`desktop/niri/`). Windows can scroll, tile or float.
- **Settings** for the whole computer, from Wi-Fi to backups and the people
  who use it, in the nami app (`gui/pages/`).
- **Try first, install later.** The ISO starts from a USB drive without
  touching the computer's disks. Installing can encrypt the disk, keep Windows
  beside namiOS, and sign the boot files with the computer's own Secure Boot key.

namiOS runs on 64-bit Intel and AMD computers (x86_64) with UEFI.

## Try it

Get the namiOS USB Writer, which writes the ISO to a USB drive from the computer you
have now, or the ISO, from [namios.dev/welcome](https://namios.dev/welcome).
The ISO also starts in a virtual machine with UEFI firmware.

## How it fits with nami

namiOS isn't a program of its own. Its code is built into nami's:

| Folder | What it is | Built into |
|---|---|---|
| `src/` | namiOS's part of the `nami` command: making a USB drive or ISO (`nami usb`, `nami iso`), installing (`nami install-to`), the systems as the computer's history, its daily update | `nami` (shiolabs/nami's `src/nami_os.rs` is the one place it plugs in) |
| `gui/` | Settings' own pages, the desktop (`nami-desktop`), the namiOS USB Writer (`namios-installer`) | the nami app (shiolabs/nami's `gui/`, with its `namios` feature) |
| `packages/` | namiOS's own packages: `namios` (all of namiOS), `namios-bare` (without its apps and tools) and its parts, `namios-*` | `nami`, beside nami's own packages |
| `desktop/` | namiOS's patches to niri, and how niri is built with them | namiOS's niri package |
| `system.nami.yaml` | namiOS as the ISO has it | the ISO |
| `dev/` | measuring a laptop's battery drain and sleep; drawing the boot screen's mark | |

## Build it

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

## Problems and ideas

- **Problems:** on namiOS, `nami report` sends us what went wrong, with what it
  would send shown first. Or [open an issue](https://github.com/shiolabs/namios/issues).
- **Ideas:** post one in [Ideas](https://github.com/shiolabs/namios/discussions/categories/ideas)
  and vote for others'. The most-wanted become requests.
- **Requests:** [open one](https://github.com/shiolabs/namios/issues/new/choose),
  or give an existing one a 👍. We build the most-wanted first.
- **[Roadmap](https://github.com/orgs/shiolabs/projects/1):** every request for
  nami and namiOS, and where it stands.
Security problems: see [SECURITY.md](SECURITY.md).

## License

MIT, © Shio Labs: [LICENSE](LICENSE). A few parts keep their own licences,
among them the patches to niri (GPL-3.0-or-later, as niri is): [NOTICE](NOTICE).
