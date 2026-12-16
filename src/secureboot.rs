//! Secure Boot: firmware starts Microsoft-signed shim, shim starts systemd-boot signed with
//! the computer's own key, which signs the kernels too. On the first start MokManager enrolls
//! nami-key.cer from the boot partition. The key stays on the computer (root only) to sign
//! later kernels. shim's source is os.secure-boot.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, ensure, Context, Result};
use sha2::{Digest, Sha256};

use crate::store::Store;

pub use crate::config::computer::{Download, SecureBootFiles as Files};

/// Under /nami/os (layout.rs).
pub const KEY_DIR: &str = "secure-boot";

pub fn key_dir(root: &Path) -> PathBuf {
    crate::layout::secure_boot(&crate::migrate::var_dir(root))
}
/// For MokManager's "Enroll key from disk"; nothing reads it back.
pub const CERT: &str = "nami-key.cer";
/// Written by 0.22.8 and earlier; removed when `own_key` writes the new one.
pub const OLD_CERT: &str = "tray-key.cer";

/// key.pem and cert.pem in `dir`.
pub struct Key {
    pub dir: PathBuf,
}

impl Key {
    /// Or a new one, named for `host`.
    pub fn make(dir: &Path, host: &str, openssl: &Path) -> Result<Key> {
        let key = Key { dir: dir.to_path_buf() };
        if key.key().is_file() && key.cert().is_file() {
            return Ok(key);
        }
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        let tmp = dir.join("key.pem.part");
        let mut c = Command::new(openssl);
        c.args(["req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "36500", "-sha256"]);
        c.arg("-subj").arg(format!("/CN=nami Secure Boot key ({host})"));
        c.args(["-addext", "extendedKeyUsage=codeSigning", "-keyout"]).arg(&tmp).arg("-out").arg(key.cert());
        run(c, "openssl")?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&tmp, key.key())?;
        Ok(key)
    }

    /// `root` is its /.
    pub fn of(root: &Path) -> Option<Key> {
        let key = Key { dir: key_dir(root) };
        key.key().is_file().then_some(key)
    }

    pub fn key(&self) -> PathBuf {
        self.dir.join("key.pem")
    }

    pub fn cert(&self) -> PathBuf {
        self.dir.join("cert.pem")
    }

    /// DER: the PEM's base64, decoded.
    pub fn der(&self) -> Result<Vec<u8>> {
        use base64::Engine;
        let pem = std::fs::read_to_string(self.cert())?;
        let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        base64::engine::general_purpose::STANDARD.decode(body.trim()).context("reading the Secure Boot certificate")
    }
}

pub struct Signer {
    pub sbsign: PathBuf,
    pub key: Key,
}

impl Signer {
    pub fn sign(&self, from: &Path, to: &Path) -> Result<()> {
        let mut c = Command::new(&self.sbsign);
        c.arg("--key").arg(self.key.key()).arg("--cert").arg(self.key.cert()).arg("--output").arg(to).arg(from);
        run(c, "sbsign")
    }
}

pub struct Boot {
    pub shim: Vec<u8>,
    pub mokmanager: Vec<u8>,
    pub signer: Signer,
    /// Not on an image for anyone.
    pub key_on_computer: bool,
}

impl Boot {
    /// shim and MokManager are fetched once into `cache`.
    pub fn new(store: &Store, files: &Files, cache: &Path, signer: Signer, key_on_computer: bool) -> Result<Boot> {
        Ok(Boot { shim: fetch(store, &files.shim, cache)?, mokmanager: fetch(store, &files.mokmanager, cache)?, signer, key_on_computer })
    }

    /// Into `esp`'s EFI/BOOT: shim as BOOTX64.EFI, which starts grubx64.efi (signed
    /// `systemd_boot`) or mmx64.efi (MokManager); plus the certificate.
    pub fn write(&self, esp: &Path, systemd_boot: &Path) -> Result<()> {
        let dir = esp.join("EFI/BOOT");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("BOOTX64.EFI"), &self.shim)?;
        std::fs::write(dir.join("mmx64.efi"), &self.mokmanager)?;
        self.signer.sign(systemd_boot, &dir.join("grubx64.efi"))?;
        std::fs::write(esp.join(CERT), self.signer.key.der()?)?;
        Ok(())
    }
}

/// An image for anyone was signed with a discarded key. On the first change to what starts,
/// make the computer's own key, re-sign systemd-boot on each EFI partition (`esps`) and the
/// `kernels`, and write the certificate for MokManager to enroll at the next start.
/// None: it has a key already, or no Secure Boot.
pub fn own_key(root: &Path, esps: &[PathBuf], systemd_boot: &Path, kernels: &[(PathBuf, PathBuf)], host: &str, openssl: &Path, sbsign: &Path) -> Result<Option<Signer>> {
    if Key::of(root).is_some() {
        return Ok(None);
    }
    // EFI/nami: next to Windows (windows.rs); EFI/tray: older installs.
    let shims: Vec<PathBuf> = esps.iter().flat_map(|e| ["EFI/BOOT", "EFI/nami", "EFI/tray"].map(|d| e.join(d))).filter(|d| d.join("grubx64.efi").is_file() && d.join("mmx64.efi").is_file()).collect();
    if shims.is_empty() {
        return Ok(None);
    }
    let signer = Signer { sbsign: sbsign.to_path_buf(), key: Key::make(&key_dir(root), host, openssl)? };
    for d in &shims {
        let part = d.join("grubx64.efi.part");
        signer.sign(systemd_boot, &part)?;
        std::fs::rename(&part, d.join("grubx64.efi"))?;
    }
    for (signed, from) in kernels {
        if signed.is_file() && from.is_file() {
            let part = signed.with_extension("part");
            signer.sign(from, &part)?;
            std::fs::rename(&part, signed)?;
        }
    }
    let der = signer.key.der()?;
    for e in esps.iter().filter(|e| shims.iter().any(|d| d.starts_with(e))) {
        std::fs::write(e.join(CERT), &der)?;
        // The discarded key's certificate.
        let _ = std::fs::remove_file(e.join(OLD_CERT));
    }
    Ok(Some(signer))
}

fn run(mut cmd: Command, what: &str) -> Result<()> {
    let out = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output().with_context(|| format!("running {what}"))?;
    ensure!(out.status.success(), "{what} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

/// Downloaded once into `cache`, checked against its sha256.
fn fetch(store: &Store, d: &Download, cache: &Path) -> Result<Vec<u8>> {
    let sha = d.sha256.to_ascii_lowercase();
    let saved = cache.join(format!("{sha}.deb"));
    let deb = match std::fs::read(&saved) {
        Ok(data) if hex(&Sha256::digest(&data)) == sha => data,
        _ => {
            let mut last = anyhow!("os.secure-boot: no address for {}", d.file);
            let mut got = None;
            for url in &d.from {
                crate::say!("fetching {url}");
                let mut data = Vec::new();
                match store.http().get(url).call() {
                    Ok(r) => match r.into_reader().read_to_end(&mut data) {
                        Ok(_) => {
                            got = Some(data);
                            break;
                        }
                        Err(e) => last = anyhow!("downloading {url}: {e}"),
                    },
                    Err(e) => last = anyhow!("fetching {url}: {e}"),
                }
            }
            let data = got.ok_or(last)?;
            let have = hex(&Sha256::digest(&data));
            ensure!(have == sha, "{}: its sha256 is {have}, not the {sha} os.secure-boot says", d.from[0]);
            std::fs::create_dir_all(cache)?;
            crate::store::write_atomic(&saved, &data)?;
            data
        }
    };
    crate::deb::file(&deb, &d.file).with_context(|| format!("{}: {}", d.from[0], d.file))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_for_anyone_makes_its_own_key() {
        let Some(openssl) = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("openssl")).find(|f| f.is_file())) else {
            eprintln!("(no openssl here: skipped)");
            return;
        };
        let tmp = std::env::temp_dir().join(format!("nami-own-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (root, esp) = (tmp.join("root"), tmp.join("root/boot"));
        std::fs::create_dir_all(esp.join("EFI/BOOT")).unwrap();
        std::fs::create_dir_all(esp.join("nami/1")).unwrap();
        // An image for anyone from 0.22.8 or before: the certificate's old name.
        for f in ["EFI/BOOT/grubx64.efi", "EFI/BOOT/mmx64.efi", "nami/1/kernel", OLD_CERT] {
            std::fs::write(esp.join(f), "thrown away's").unwrap();
        }
        std::fs::write(tmp.join("systemd-boot.efi"), "systemd-boot").unwrap();
        std::fs::write(tmp.join("bzImage"), "kernel").unwrap();
        // Fake sbsign: writes the key's path, then the program.
        let sbsign = tmp.join("sbsign");
        std::fs::write(&sbsign, "#!/bin/sh\nwhile [ $# -gt 1 ]; do case $1 in --key) k=$2; shift 2;; --cert) shift 2;; --output) o=$2; shift 2;; *) shift;; esac; done\n{ echo \"signed with $k\"; cat \"$1\"; } > \"$o\"\n").unwrap();
        std::fs::set_permissions(&sbsign, std::fs::Permissions::from_mode(0o755)).unwrap();
        let kernels = [(esp.join("nami/1/kernel"), tmp.join("bzImage"))];
        let esps = [esp.clone(), root.join("efi")];
        let signer = own_key(&root, &esps, &tmp.join("systemd-boot.efi"), &kernels, "t", &openssl, &sbsign).unwrap().expect("a key of its own");
        let key = key_dir(&root).join("key.pem");
        assert_eq!(signer.key.key(), key);
        let signed = format!("signed with {}\n", key.display());
        assert_eq!(std::fs::read_to_string(esp.join("EFI/BOOT/grubx64.efi")).unwrap(), signed.clone() + "systemd-boot");
        assert_eq!(std::fs::read_to_string(esp.join("nami/1/kernel")).unwrap(), signed + "kernel");
        assert_eq!(std::fs::read(esp.join(CERT)).unwrap(), signer.key.der().unwrap());
        assert_eq!(CERT, "nami-key.cer");
        assert!(!esp.join(OLD_CERT).exists(), "the thrown-away key's certificate, under its old name, gone");
        assert!(own_key(&root, &esps, &tmp.join("systemd-boot.efi"), &kernels, "t", &openssl, &sbsign).unwrap().is_none());
        // Without shim (no Secure Boot).
        let other = tmp.join("other");
        std::fs::create_dir_all(other.join("boot/EFI/BOOT")).unwrap();
        assert!(own_key(&other, &[other.join("boot")], &tmp.join("systemd-boot.efi"), &[], "t", &openssl, &sbsign).unwrap().is_none());
        assert!(!key_dir(&other).exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
