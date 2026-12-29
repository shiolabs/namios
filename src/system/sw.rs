//! `sw/` (the packages merged into one tree) and trees joined from several packages.

use super::*;

/// depmod's module indexes.
const DEPMOD_FILES: &[&str] = &[
    "modules.dep", "modules.dep.bin", "modules.alias", "modules.alias.bin", "modules.softdep", "modules.weakdep",
    "modules.symbols", "modules.symbols.bin", "modules.devname", "modules.builtin.bin", "modules.builtin.alias.bin",
];

/// `a/b/../c` -> `a/c`.
pub(super) fn normalize(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    format!("/{}", out.join("/"))
}

/// See `put_over`.
const OVER: &str = "share/namios/over";

impl Writer<'_> {
    /// Real folders with links to the packages' files.
    pub(super) fn sw(&self) -> Result<()> {
        let sw = self.dir.join("sw");
        std::fs::create_dir_all(&sw)?;
        for p in self.all() {
            self.merge(p, &sw, 0)?;
        }
        self.put_over(&sw)?;
        // Flatpak reads fonts from share/X11/fonts and shows its apps' store paths through it.
        if sw.join("bin/flatpak").symlink_metadata().is_ok() {
            self.real_folder(&sw.join("share/X11"), 2)?;
            let fonts = sw.join("share/X11/fonts");
            self.real_folder(&fonts, 3)?;
            for p in self.all() {
                let src = format!("{p}/share/fonts");
                if self.resolve(&src).is_some_and(|r| self.phys(&r).is_dir()) {
                    std::fs::create_dir_all(&fonts)?;
                    self.merge(&src, &fonts, 3)?;
                }
            }
        }
        self.mime_cache(&sw.join("share/applications"))
    }

    /// A package's files in [`OVER`] take the place of another package's at the same path (Image
    /// Viewer: nixpkgs' Loupe with namiOS's build of its program). Without the other, they're left out.
    fn put_over(&self, sw: &Path) -> Result<()> {
        for p in self.all() {
            let from = format!("{p}/{OVER}");
            let mut folders = vec![String::new()];
            while let Some(folder) = folders.pop() {
                let Ok(entries) = std::fs::read_dir(self.phys(&format!("{from}{folder}"))) else { continue };
                for e in entries.flatten() {
                    let rel = format!("{folder}/{}", e.file_name().to_string_lossy());
                    let to = sw.join(&rel[1..]);
                    if to.symlink_metadata().is_err() {
                        continue;
                    }
                    if e.file_type()?.is_dir() {
                        self.real_folder(&to, rel.matches('/').count())?;
                        folders.push(rel);
                    } else {
                        std::fs::remove_file(&to)?;
                        symlink(format!("{from}{rel}"), &to)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// For GLib apps; a package's own (stale) mimeinfo.cache is left out.
    fn mime_cache(&self, apps: &Path) -> Result<()> {
        if apps.symlink_metadata().is_err() {
            return Ok(());
        }
        self.real_folder(apps, 2)?;
        let cache = apps.join("mimeinfo.cache");
        if cache.symlink_metadata().is_ok() {
            std::fs::remove_file(&cache)?;
        }
        let mut entries: Vec<(String, String)> = Vec::new();
        for e in std::fs::read_dir(apps)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".desktop") {
                continue;
            }
            let Ok(target) = std::fs::read_link(e.path()) else { continue };
            let Some(real) = self.resolve(&target.to_string_lossy()) else { continue };
            if let Ok(text) = std::fs::read_to_string(self.phys(&real)) {
                entries.push((name, text));
            }
        }
        entries.sort();
        std::fs::write(&cache, crate::desktop::mime_cache(entries))?;
        Ok(())
    }

    /// Turns a link to one package's folder into a real folder so more can go in.
    fn real_folder(&self, dir: &Path, depth: usize) -> Result<()> {
        let Ok(m) = dir.symlink_metadata() else { return Ok(()) };
        if !m.file_type().is_symlink() {
            return Ok(());
        }
        let old = std::fs::read_link(dir)?.to_string_lossy().into_owned();
        std::fs::remove_file(dir)?;
        std::fs::create_dir(dir)?;
        self.merge(&old, dir, depth)
    }

    /// nix-ld (foreign binaries' loader) reads sw/share/nix-ld/lib: `libraries:` merged, first wins.
    pub(super) fn other_linuxes(&self) -> Result<()> {
        if self.nix_ld().is_none() {
            return Ok(());
        }
        let dir = "sw/share/nix-ld/lib";
        let loader = self.glibc_loader().ok_or_else(|| anyhow!("nix-ld: the system's glibc has no loader"))?;
        self.link(&format!("{dir}/ld.so"), &loader)?;
        for p in &self.libraries {
            let Ok(entries) = std::fs::read_dir(self.phys(&format!("{p}/lib"))) else { continue };
            let mut names: Vec<String> = entries.flatten().filter(|e| !e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains(".so")).collect();
            names.sort();
            for n in names {
                self.link(&format!("{dir}/{n}"), &format!("{p}/lib/{n}"))?;
            }
        }
        Ok(())
    }

    pub(super) fn nix_ld(&self) -> Option<String> {
        self.all().map(|p| format!("{p}/libexec/nix-ld")).find(|l| self.phys(l).exists())
    }

    /// bash's: every program of the system uses it.
    pub(super) fn glibc_loader(&self) -> Option<String> {
        let bash = self.pkg("bash").ok()?;
        super::super::interpreter(&self.phys(&format!("{bash}/bin/bash"))).ok().flatten().filter(|l| l.rsplit('/').next() == crate::cross::loader().rsplit('/').next())
    }

    /// More than one package: merged, the first one's files win.
    pub(super) fn joined(&self, rel: &str, paths: &[String]) -> Result<()> {
        match paths {
            [] => Ok(()),
            [one] => self.link(rel, one),
            many => {
                let dst = self.dir.join(rel);
                std::fs::create_dir_all(&dst)?;
                many.iter().try_for_each(|p| self.merge(p, &dst, 0))
            }
        }
    }

    /// Plus `os.kernel-modules`, re-indexed by depmod.
    pub(super) fn kernel_modules(&self, modules: &str) -> Result<()> {
        if self.modules.is_empty() {
            return self.link("kernel-modules", modules);
        }
        let version = kernel_version(self.store, modules)?;
        let rel = format!("lib/modules/{version}");
        let tree = self.dir.join("kernel-modules").join(&rel);
        std::fs::create_dir_all(&tree)?;
        for p in std::iter::once(modules).chain(self.modules.iter().map(String::as_str)) {
            self.merge(&format!("{p}/{rel}"), &tree, 1)?;
        }
        for f in DEPMOD_FILES {
            let _ = std::fs::remove_file(tree.join(f));
        }
        // The store may not be at /nix/store here: depmod runs on a tree of links, then
        // its index goes into the real one.
        let scratch = self.dir.join(".depmod");
        fn mirror(w: &Writer, from: &Path, to: &Path) -> Result<()> {
            std::fs::create_dir_all(to)?;
            for e in std::fs::read_dir(from)?.flatten() {
                let (src, dst) = (e.path(), to.join(e.file_name()));
                if e.file_type()?.is_dir() {
                    mirror(w, &src, &dst)?;
                } else {
                    symlink(w.phys(&std::fs::read_link(&src)?.to_string_lossy()), dst)?;
                }
            }
            Ok(())
        }
        mirror(self, &tree, &scratch.join(&rel))?;
        // No depmod.d: this computer's settings mustn't count.
        std::fs::create_dir_all(scratch.join("depmod.d"))?;
        let (base, conf) = (scratch.to_string_lossy(), scratch.join("depmod.d").to_string_lossy().into_owned());
        self.run("kmod", "depmod", &["-b", &base, "-C", &conf, &version], &[])?;
        for f in DEPMOD_FILES {
            let made = scratch.join(&rel).join(f);
            if made.symlink_metadata().is_ok() {
                std::fs::copy(&made, tree.join(f))?;
            }
        }
        crate::store::remove_tree(&scratch)?;
        read_only(&self.dir.join("kernel-modules"))
    }

    fn merge(&self, logical: &str, dst: &Path, depth: usize) -> Result<()> {
        if depth > 16 {
            return Ok(()); // a folder that links back to itself
        }
        let Some(real) = self.resolve(logical) else { return Ok(()) };
        let src = self.phys(&real);
        if !src.is_dir() {
            return Ok(());
        }
        let mut names: Vec<_> = std::fs::read_dir(&src)?.flatten().map(|e| e.file_name()).collect();
        names.sort();
        for n in names {
            let name = n.to_string_lossy();
            if depth == 0 && matches!(name.as_ref(), "nix-support" | "include" | "manifest.json") {
                continue;
            }
            // Login sessions: nami lists the file's desktops itself.
            if depth == 1 && matches!(name.as_ref(), "wayland-sessions" | "xsessions") && dst.ends_with("share") {
                continue;
            }
            let entry = format!("{real}/{name}");
            let to = dst.join(&n);
            let is_dir = self.resolve(&entry).is_some_and(|r| self.phys(&r).is_dir());
            if is_dir {
                // A folder only one package has stays a link to it: some programs check that
                // a file is inside its own folder. Made real once a second package has it.
                match to.symlink_metadata() {
                    Ok(m) if m.is_dir() => {}
                    Ok(m) if m.file_type().is_symlink() => {
                        let old = std::fs::read_link(&to)?.to_string_lossy().into_owned();
                        if !self.resolve(&old).is_some_and(|r| self.phys(&r).is_dir()) {
                            continue;
                        }
                        std::fs::remove_file(&to)?;
                        std::fs::create_dir(&to)?;
                        self.merge(&old, &to, depth + 1)?;
                    }
                    Ok(_) => continue,
                    Err(_) if depth > 0 => {
                        symlink(&entry, &to)?;
                        continue;
                    }
                    Err(_) => std::fs::create_dir(&to)?,
                }
                self.merge(&entry, &to, depth + 1)?;
            } else if to.symlink_metadata().is_err() {
                symlink(&entry, &to)?;
            }
        }
        Ok(())
    }

    /// Symlinks lead to other store paths or next door; None if broken.
    pub(super) fn resolve(&self, logical: &str) -> Option<String> {
        let mut cur = logical.to_string();
        for _ in 0..16 {
            let phys = self.phys(&cur);
            match std::fs::symlink_metadata(&phys) {
                Ok(m) if m.file_type().is_symlink() => {
                    let t = std::fs::read_link(&phys).ok()?;
                    let t = t.to_string_lossy();
                    cur = if t.starts_with('/') { t.to_string() } else { normalize(&format!("{}/{t}", cur.rsplit_once('/')?.0)) };
                    if !cur.starts_with(STORE_DIR) {
                        return None;
                    }
                }
                Ok(_) => return Some(cur),
                Err(_) => return None,
            }
        }
        None
    }
}
