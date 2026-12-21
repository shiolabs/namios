# Contributing

Thanks for wanting to help. namiOS is in alpha, so the most useful things
right now are:

- **Problems.** On namiOS, run `nami report`: it shows you everything it
  would send (your message, the versions, `nami doctor`'s output, your last
  ten changes and your nami files, secrets left out) and asks before sending.
  Or open an issue with what you did, what happened, and `nami --version`.
- **Ideas.** Post one in [Ideas](https://github.com/shiolabs/namios/discussions/categories/ideas), where others vote for it. A request you want built: [open one](https://github.com/shiolabs/namios/issues/new/choose), or give an existing one a 👍. The [Roadmap](https://github.com/orgs/shiolabs/projects/1) shows where each stands.
- **Questions.** Open an issue, or email hi@shiolabs.dev.
- **Security problems.** Don't open an issue; see [SECURITY.md](SECURITY.md).
- **Something about nami itself** (installing apps, the catalog, nami on
  other distributions): [shiolabs/nami](https://github.com/shiolabs/nami).

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

## The one rule

nami and namiOS change a computer as root. Never run a nami you built with
`sudo` on your own computer, and never point one at a disk you care about
(`nami install-to`, `nami usb`). Build and run the unit tests as yourself
(they only touch temporary folders), and try everything else in a virtual
machine: the ISO starts in one with UEFI firmware (QEMU with OVMF, for one).

## Build and test

namiOS builds as part of nami, from a folder with both repos in it: this one
checked out as `namios`, beside `nami` ([README.md](README.md#build-it) has
the commands). Then, in `nami/`:

| Step | What it does |
|---|---|
| `cargo test --release` | nami with namiOS built in, and the unit tests of both. |
| `cargo test --features namios --manifest-path gui/Cargo.toml` | The nami app with namiOS's part: Settings, `nami-desktop` and `namios-installer`, and their unit tests. Needs the libraries its windows use (README.md). |
| `NAMI_WITHOUT_NAMIOS=1 cargo test --release` | nami alone, as shiolabs/nami builds it. A change here mustn't break it. |
| `./build.sh` | The static `nami`, with namiOS in it, in a container (Docker or podman). |

`nami.ref` says which commit of shiolabs/nami this repo builds with; CI
checks that one out. A change that needs a change in nami too is two pull
requests, nami's first.

The desktop's changes to niri are patches in `desktop/niri/`, applied in
order to niri's source (`desktop/README.md`). Keep each one to one change,
and keep them applying to the niri version it names.

## Pull requests

- One change per pull request, with tests for what can be tested without a
  real computer (most of `src/` can: the tests make systems in temporary
  folders).
- What people read on screen is plain and short, and says what a control
  does for them.
- CI builds nami with namiOS and the app, and runs their unit tests. It needs
  to pass.

By sending a pull request you agree to license your change under the MIT
License (LICENSE), or for `desktop/niri/`, under niri's GPL-3.0-or-later.
