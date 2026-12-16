# Security

## Reporting a vulnerability

Email **hi@shiolabs.dev** with what you found, how to reproduce it, and the
versions (`nami --version`, and the system version Settings → General →
About shows). Please don't open a public issue or use `nami report` for a
vulnerability: reports are for bugs, and they include your nami files.

We'll answer within a few days, keep you posted while we fix it, and credit
you when the fix is out, if you'd like. namiOS is in alpha and made by a
small team, so there's no bug bounty.

Only the newest release gets fixes. namiOS updates itself daily; Settings →
General → Updates gets it now.

A vulnerability in nami itself (the catalog, packages, `nami self-update`,
bundles) is nami's: [shiolabs/nami's SECURITY.md](https://github.com/shiolabs/nami/blob/main/SECURITY.md)
says how nami signs and checks what it installs. Either address reaches us.

## What namiOS adds

- **The ISO and the USB Writer.** The namiOS USB Writer checks the ISO it
  downloads against the release's `SHA256SUMS`, and checks that file's
  signature (ed25519) with the release key built into it.
- **Secure Boot.** namiOS starts through shim. Installing makes the
  computer's own Secure Boot key and signs its boot files with it; the key
  stays on that computer, readable by root alone.
- **Updates** are nami's: a release is taken only if its `SHA256SUMS` is
  signed by one of nami's release keys.
- **Your disk.** Installing can encrypt the disk (LUKS); the password is
  asked for at every start.
