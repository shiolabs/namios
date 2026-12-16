//! A GNU tar stream of the USB drive's root file system, owned by root, so `mke2fs -d`
//! makes the ext4 file system without root, fakeroot or a mount.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{ensure, Context, Result};

pub struct Tar<W: Write> {
    w: W,
    /// A parent is written before its contents, once.
    seen: HashSet<String>,
}

const BLOCK: usize = 512;

impl<W: Write> Tar<W> {
    pub fn new(w: W) -> Self {
        Tar { w, seen: HashSet::new() }
    }

    pub fn dir(&mut self, path: &str, mode: u32, uid: u32, gid: u32) -> Result<()> {
        self.entry(path, b'5', mode, uid, gid, 0, "").map(|_| ())
    }

    pub fn file(&mut self, path: &str, mode: u32, data: &[u8]) -> Result<()> {
        if self.entry(path, b'0', mode, 0, 0, data.len() as u64, "")? {
            self.w.write_all(data)?;
            self.pad(data.len() as u64)?;
        }
        Ok(())
    }

    pub fn file_from(&mut self, path: &str, mode: u32, src: &Path) -> Result<()> {
        self.file_from_for(path, mode, 0, src)
    }

    pub fn file_from_for(&mut self, path: &str, mode: u32, gid: u32, src: &Path) -> Result<()> {
        self.file_from_owned(path, mode, 0, gid, src)
    }

    pub fn file_from_owned(&mut self, path: &str, mode: u32, uid: u32, gid: u32, src: &Path) -> Result<()> {
        let mut f = std::fs::File::open(src).with_context(|| format!("reading {}", src.display()))?;
        let size = f.metadata()?.len();
        if self.entry(path, b'0', mode, uid, gid, size, "")? {
            let n = std::io::copy(&mut (&mut f).take(size), &mut self.w)?;
            ensure!(n == size, "{} changed while it was being copied", src.display());
            self.pad(size)?;
        }
        Ok(())
    }

    pub fn symlink(&mut self, path: &str, target: &str) -> Result<()> {
        self.entry(path, b'2', 0o777, 0, 0, 0, target).map(|_| ())
    }

    /// Read-only, owned by root.
    pub fn tree(&mut self, path: &str, src: &Path) -> Result<()> {
        let meta = std::fs::symlink_metadata(src).with_context(|| format!("reading {}", src.display()))?;
        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(src)?;
            self.symlink(path, &target.to_string_lossy())
        } else if meta.is_dir() {
            self.dir(path, 0o555, 0, 0)?;
            let mut names: Vec<_> = std::fs::read_dir(src)?.map(|e| e.map(|e| e.file_name())).collect::<std::io::Result<_>>()?;
            names.sort();
            for n in names {
                self.tree(&format!("{path}/{}", n.to_string_lossy()), &src.join(&n))?;
            }
            Ok(())
        } else {
            use std::os::unix::fs::PermissionsExt;
            self.file_from(path, if meta.permissions().mode() & 0o111 != 0 { 0o555 } else { 0o444 }, src)
        }
    }

    pub fn finish(mut self) -> Result<W> {
        self.w.write_all(&[0u8; BLOCK * 2])?;
        self.w.flush()?;
        Ok(self.w)
    }

    /// Writes parents first. False if `path` is there already.
    #[allow(clippy::too_many_arguments)]
    fn entry(&mut self, path: &str, kind: u8, mode: u32, uid: u32, gid: u32, size: u64, link: &str) -> Result<bool> {
        let path = path.trim_matches('/');
        ensure!(!path.is_empty() && !path.split('/').any(|c| c.is_empty() || c == "." || c == ".."), "bad path in the image: {path:?}");
        if self.seen.contains(path) {
            return Ok(false);
        }
        if let Some((parent, _)) = path.rsplit_once('/')
            && !self.seen.contains(parent) {
                self.dir(parent, 0o755, 0, 0)?;
            }
        self.seen.insert(path.to_string());
        let name = if kind == b'5' { format!("{path}/") } else { path.to_string() };
        if name.len() > 100 {
            self.long(b'L', &name)?;
        }
        if link.len() > 100 {
            self.long(b'K', link)?;
        }
        self.header(&name, kind, mode, uid, gid, size, link)?;
        Ok(true)
    }

    /// GNU long name (`L`) or long link target (`K`).
    fn long(&mut self, kind: u8, text: &str) -> Result<()> {
        let data = format!("{text}\0");
        self.header("././@LongLink", kind, 0o644, 0, 0, data.len() as u64, "")?;
        self.w.write_all(data.as_bytes())?;
        self.pad(data.len() as u64)
    }

    #[allow(clippy::too_many_arguments)]
    fn header(&mut self, name: &str, kind: u8, mode: u32, uid: u32, gid: u32, size: u64, link: &str) -> Result<()> {
        let mut h = [0u8; BLOCK];
        put(&mut h[0..100], name.as_bytes());
        octal(&mut h[100..108], mode as u64);
        octal(&mut h[108..116], uid as u64);
        octal(&mut h[116..124], gid as u64);
        if size < 0o77777777777 {
            octal(&mut h[124..136], size);
        } else {
            // Base-256, for 8 GiB and more.
            h[124] = 0x80;
            h[128..136].copy_from_slice(&size.to_be_bytes());
        }
        octal(&mut h[136..148], 1);
        h[156] = kind;
        put(&mut h[157..257], link.as_bytes());
        h[257..265].copy_from_slice(b"ustar  \0");
        if uid == 0 {
            put(&mut h[265..297], b"root");
        }
        if gid == 0 {
            put(&mut h[297..329], b"root");
        }
        h[148..156].fill(b' ');
        let sum: u32 = h.iter().map(|&b| b as u32).sum();
        let s = format!("{sum:06o}\0 ");
        h[148..156].copy_from_slice(s.as_bytes());
        self.w.write_all(&h)?;
        Ok(())
    }

    fn pad(&mut self, size: u64) -> Result<()> {
        let rem = (size % BLOCK as u64) as usize;
        if rem != 0 {
            self.w.write_all(&[0u8; BLOCK][..BLOCK - rem])?;
        }
        Ok(())
    }
}

fn put(field: &mut [u8], s: &[u8]) {
    let n = s.len().min(field.len());
    field[..n].copy_from_slice(&s[..n]);
}

fn octal(field: &mut [u8], v: u64) {
    let s = format!("{v:0w$o}\0", w = field.len() - 1);
    field.copy_from_slice(s.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tar_reads_back() {
        let mut t = Tar::new(Vec::new());
        t.file("etc/hostname", 0o644, b"nami\n").unwrap();
        let long = format!("nix/store/{}/x", "a".repeat(120));
        t.symlink(&long, &"b".repeat(150)).unwrap();
        t.dir("home/ada", 0o700, 1000, 100).unwrap();
        t.file("etc/hostname", 0o644, b"again").unwrap();
        let data = t.finish().unwrap();
        let dir = std::env::temp_dir().join(format!("nami-tar-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tar = dir.join("t.tar");
        std::fs::write(&tar, &data).unwrap();
        let out = std::process::Command::new("tar").arg("-tvf").arg(&tar).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(text.contains("etc/hostname"));
        assert!(text.contains(&"b".repeat(150)));
        assert!(text.contains(&long));
        assert!(text.contains("1000/100") && text.contains("home/ada/"));
        assert_eq!(text.matches("etc/hostname").count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
