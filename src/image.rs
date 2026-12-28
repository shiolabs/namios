//! The disk image: GPT with an ESP (systemd-boot, kernels, initrds), the NAMIOS drive and an
//! ext4 root with the store, nami and the systems. Tools come from the store; no root needed.

use std::io::{BufWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, ensure, Context, Result};

use super::secureboot::Signer;
use super::system::Built;
use super::tar::Tar;
use crate::store::{Store, STORE_DIR};

pub(super) const MIB: u64 = 1 << 20;
pub const ESP_SIZE: u64 = 512 * MIB;

pub struct Extras<'a> {
    /// Static binary, for /nami/bin/nami.
    pub nami: &'a Path,
    pub config: Option<&'a crate::config::Used>,
    pub repo: Option<&'a str>,
    /// `.nami-recipients` from above the folder (repo top); copied into /etc/nami.
    pub recipients: Option<&'a Path>,
    pub secure_boot: Option<&'a super::secureboot::Boot>,
    /// Opens the computer's secrets; root-only on the image.
    pub secrets_key: Option<&'a Path>,
    /// Included layers, copied to /nami/cache/layers (layers.rs).
    pub layers: &'a [PathBuf],
}

pub fn tool(store: &Store, index: &crate::index::Index, attr: &str, bin: &str) -> Result<PathBuf> {
    let paths = super::system::resolve(index, attr)?;
    let p = paths.first().ok_or_else(|| anyhow!("no {attr}"))?;
    // Fetched here: a system for another kind of computer doesn't bring this one's tools.
    store.realise(std::slice::from_ref(p))?;
    Ok(store.phys(&format!("{p}/bin/{bin}")))
}

pub(super) fn run(mut cmd: Command, what: &str) -> Result<()> {
    let out = cmd.stdout(Stdio::null()).stderr(Stdio::piped()).output().with_context(|| format!("running {what}"))?;
    ensure!(out.status.success(), "{what} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

pub fn write(store: &Store, index: &crate::index::Index, built: &Built, sys_dir: &Path, extras: &Extras, work: &Path, image: &Path) -> Result<()> {
    std::fs::create_dir_all(work)?;
    let tarpath = work.join("root.tar");
    crate::say!("putting the root file system together");
    let closure = store.closure(&built.roots)?;
    let missing: Vec<&String> = closure.iter().filter(|b| !store.phys(&format!("{STORE_DIR}/{b}")).exists()).collect();
    ensure!(missing.is_empty(), "{} isn't in the store", missing[0]);
    {
        let f = BufWriter::with_capacity(4 * MIB as usize, std::fs::File::create(&tarpath)?);
        let mut t = Tar::new(f);
        root_tree(&mut t, store, &closure, built, sys_dir, extras, true)?;
        t.finish()?;
    }
    let tar_size = std::fs::metadata(&tarpath)?.len();
    // Headroom for ext4 overhead; the root grows to fill the drive at first boot.
    let root_size = (tar_size + tar_size / 8 + 384 * MIB).div_ceil(MIB) * MIB;
    // Disk order: ESP, NAMIOS drive (drop_in.rs), root last so it can grow. Root stays
    // partition 2 in the table, the drive is 3.
    let (drive_at, root_at) = (MIB + ESP_SIZE, MIB + ESP_SIZE + super::drop_in::DRIVE_SIZE);
    let total = root_at + root_size + MIB;

    let _ = std::fs::remove_file(image);
    std::fs::File::create(image)?.set_len(total)?;
    let sfdisk = tool(store, index, "util-linux.bin", "sfdisk")?;
    let layout = format!(
        "label: gpt\nstart=2048, size={}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=ESP\nstart={}, size={}, type={}, name=root\nstart={}, size={}, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name={}\n",
        ESP_SIZE / 512,
        root_at / 512,
        root_size / 512,
        crate::cross::root_partition_type(),
        drive_at / 512,
        super::drop_in::DRIVE_SIZE / 512,
        super::drop_in::DRIVE_LABEL
    );
    let mut child = Command::new(&sfdisk).arg("-q").arg(image).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().context("running sfdisk")?;
    child.stdin.take().unwrap().write_all(layout.as_bytes())?;
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "sfdisk failed: {}", String::from_utf8_lossy(&out.stderr).trim());

    crate::say!("writing the root file system ({:.1} GB)", root_size as f64 / 1e9);
    // Boot entries name the UUID: the USB drive and an installed disk are both labelled root.
    let uuid = new_uuid()?;
    let mut mke2fs = Command::new(tool(store, index, "e2fsprogs.bin", "mke2fs")?);
    mke2fs.args(["-q", "-F", "-t", "ext4", "-L", "root", "-U", &uuid, "-i", "8192", "-d"]).arg(&tarpath);
    mke2fs.arg("-E").arg(format!("offset={root_at},root_owner=0:0")).arg(image).arg(format!("{}k", root_size / 1024));
    run(mke2fs, "mke2fs")?;
    std::fs::remove_file(&tarpath)?;

    let stage = work.join("esp");
    esp_tree(store, built, sys_dir, extras, &stage, &format!("tray.root=UUID={uuid}"))?;
    let mut mkfs = Command::new(tool(store, index, "dosfstools", "mkfs.vfat")?);
    // Fixed 4 KiB clusters: mkfs.vfat sizes them from the whole image, leaving too few for
    // FAT32, which firmware then can't read.
    mkfs.args(["-F", "32", "-s", "8", "-h", "2048", "-n", "ESP", "--offset", "2048"]).arg(image).arg((ESP_SIZE / 1024).to_string());
    run(mkfs, "mkfs.vfat")?;
    let mcopy = tool(store, index, "mtools", "mcopy")?;
    fat_copy(&mcopy, &format!("{}@@{}", image.display(), MIB), &stage)?;
    crate::store::remove_tree(&stage)?;
    // FAT16 set explicitly: mkfs.vfat would pick from the whole image's size.
    let mut mkfs = Command::new(tool(store, index, "dosfstools", "mkfs.vfat")?);
    mkfs.args(["-F", "16", "-n", super::drop_in::DRIVE_LABEL, "--offset"]).arg((drive_at / 512).to_string()).arg(image).arg((super::drop_in::DRIVE_SIZE / 1024).to_string());
    run(mkfs, "mkfs.vfat")?;
    let drive = work.join("drive");
    super::drop_in::readme(&drive)?;
    fat_copy(&mcopy, &format!("{}@@{drive_at}", image.display()), &drive)?;
    crate::store::remove_tree(&drive)?;
    Ok(())
}

/// `fat`: mtools' `file@@offset`.
pub(super) fn fat_copy(mcopy: &Path, fat: &str, stage: &Path) -> Result<()> {
    // The certificate first: MokManager lists files as they're written.
    let mut names: Vec<_> = std::fs::read_dir(stage)?.flatten().map(|e| e.file_name()).collect();
    names.sort_by_key(|n| (n != super::secureboot::CERT, n.clone()));
    for n in names {
        let mut c = Command::new(mcopy);
        c.env("MTOOLS_SKIP_CHECK", "1").arg("-s").arg("-i").arg(fat).arg(stage.join(n)).arg("::");
        run(c, "mcopy")?;
    }
    Ok(())
}

/// The ESP's contents into `stage`, recreated: loader (shim with Secure Boot), kernel, initrd,
/// entry and menu settings.
pub(super) fn esp_tree(store: &Store, built: &Built, sys_dir: &Path, extras: &Extras, stage: &Path, disk: &str) -> Result<()> {
    if stage.exists() {
        crate::store::remove_tree(stage)?;
    }
    std::fs::create_dir_all(stage.join("EFI/BOOT"))?;
    let systemd = store.phys(&std::fs::read_link(sys_dir.join("systemd"))?.to_string_lossy());
    let systemd_boot = systemd.join(crate::cross::systemd_boot());
    match extras.secure_boot {
        Some(sb) => sb.write(stage, &systemd_boot)?,
        None => {
            std::fs::copy(&systemd_boot, stage.join(crate::cross::fallback_loader())).with_context(|| format!("copying {}", systemd_boot.display()))?;
        }
    }
    let generation = generation_of(&built.path)?;
    let signer = extras.secure_boot.map(|sb| &sb.signer);
    boot_files(stage, generation, &store.phys(&built.kernel), &sys_dir.join("initrd"), &built.path, disk, &built.kernel_options, None, signer)?;
    write_menu(stage)
}

/// For a VM sharing the host's store: kernel, initrd, `root.raw` (no store contents),
/// `cmdline` and `store` (its host path) in `dir`. Boot with `tray.store=virtiofs:<tag>`
/// (or `9p:<tag>`) added.
pub fn write_vm(store: &Store, index: &crate::index::Index, built: &Built, sys_dir: &Path, extras: &Extras, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let tarpath = dir.join("root.tar");
    crate::say!("putting the root file system together (the store is shared)");
    let closure = store.closure(&built.roots)?;
    let missing: Vec<&String> = closure.iter().filter(|b| !store.phys(&format!("{STORE_DIR}/{b}")).exists()).collect();
    ensure!(missing.is_empty(), "{} isn't in the store", missing[0]);
    {
        let f = BufWriter::with_capacity(4 * MIB as usize, std::fs::File::create(&tarpath)?);
        let mut t = Tar::new(f);
        root_tree(&mut t, store, &closure, built, sys_dir, extras, false)?;
        t.finish()?;
    }
    // Sparse.
    let root = dir.join("root.raw");
    let _ = std::fs::remove_file(&root);
    let size = 16 * 1024 * MIB;
    std::fs::File::create(&root)?.set_len(size)?;
    let uuid = new_uuid()?;
    let mut mke2fs = Command::new(tool(store, index, "e2fsprogs.bin", "mke2fs")?);
    mke2fs.args(["-q", "-F", "-t", "ext4", "-L", "root", "-U", &uuid, "-d"]).arg(&tarpath);
    mke2fs.arg("-E").arg("root_owner=0:0").arg(&root).arg(format!("{}k", size / 1024));
    run(mke2fs, "mke2fs")?;
    std::fs::remove_file(&tarpath)?;
    std::fs::copy(store.phys(&built.kernel), dir.join("kernel")).context("copying the kernel")?;
    std::fs::copy(sys_dir.join("initrd"), dir.join("initrd")).context("copying the initrd")?;
    let options: String = built.kernel_options.iter().map(|o| format!(" {o}")).collect();
    let cmdline = format!("tray.system={} tray.root=UUID={uuid} {} console=tty0 quiet splash loglevel=3 rd.udev.log_level=3{options}\n", built.path, serial_console());
    std::fs::write(dir.join("cmdline"), cmdline)?;
    std::fs::write(dir.join("store"), format!("{}\n", store.phys(STORE_DIR).display()))?;
    Ok(())
}

/// The N of `/nami/os/system-N` (or the older `/nix/var/nami/os/system-N`).
pub fn generation_of(path: &str) -> Result<u64> {
    path.rsplit_once("system-").and_then(|(_, n)| n.parse().ok()).ok_or_else(|| anyhow!("{path}: not a system"))
}

/// No default: systemd-boot starts the newest version (failed ones sort last). Hidden unless
/// Windows shares the ESP. Then auto-entries are off, since systemd-boot would list Windows
/// twice (bootmgfw and the EFI/BOOT fallback copy), and `write_menu` adds one entry.
pub fn loader_conf(esp: &Path) -> String {
    match esp.join(super::windows::BOOTMGFW).is_file() {
        true => "timeout 5\neditor no\nauto-entries no\n".to_string(),
        false => "timeout 0\neditor no\n".to_string(),
    }
}

/// Must be on the ESP with bootmgfw. No sort key, so it sorts after nami's.
pub const WINDOWS_ENTRY: &str = "loader/entries/windows.conf";

pub fn write_menu(esp: &Path) -> Result<()> {
    std::fs::create_dir_all(esp.join("loader/entries"))?;
    crate::store::write_atomic(&esp.join("loader/loader.conf"), loader_conf(esp).as_bytes())?;
    let (bootmgfw, entry) = (super::windows::BOOTMGFW, esp.join(WINDOWS_ENTRY));
    if esp.join(bootmgfw).is_file() {
        crate::store::write_atomic(&entry, format!("title Windows\nefi /{bootmgfw}\n").as_bytes())?;
    } else if entry.exists() {
        std::fs::remove_file(&entry)?;
    }
    Ok(())
}

/// `nami/<generation>/` and `nami-<generation>.conf` on the ESP.
pub const BOOT_DIR: &str = "nami";
/// Written by nami 0.22.8 and earlier; still booted from until cleaned up (`remove_system`,
/// `remove_stray_boot_files` handle both names).
pub const OLD_BOOT_DIR: &str = "tray";

/// Both names, with or without a try counter.
pub fn remove_entries(esp: &Path, generation: u64) {
    let Ok(entries) = std::fs::read_dir(esp.join("loader/entries")) else { return };
    for e in entries.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if [BOOT_DIR, OLD_BOOT_DIR].iter().any(|d| n == format!("{d}-{generation}.conf") || n.starts_with(&format!("{d}-{generation}+"))) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub fn kernel_on(esp: &Path, generation: u64) -> PathBuf {
    let new = esp.join(format!("{BOOT_DIR}/{generation}/kernel"));
    let old = esp.join(format!("{OLD_BOOT_DIR}/{generation}/kernel"));
    if !new.exists() && old.exists() { old } else { new }
}

pub fn new_uuid() -> Result<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

/// `disk`: `tray.root=UUID=...` (findfs syntax), plus `tray.luks=UUID=...` if encrypted.
/// `tries` adds a boot counter (nami-4+1.conf); systemd-bless-boot renames it on success.
/// The sort key stays `tray` so entries sort with those older versions wrote.
#[allow(clippy::too_many_arguments)]
pub fn boot_files(esp: &Path, generation: u64, kernel: &Path, initrd: &Path, system: &str, disk: &str, options: &[String], tries: Option<u32>, signer: Option<&Signer>) -> Result<()> {
    let dir = esp.join(format!("{BOOT_DIR}/{generation}"));
    std::fs::create_dir_all(&dir)?;
    std::fs::create_dir_all(esp.join("loader/entries"))?;
    for (src, name) in [(kernel, "kernel"), (initrd, "initrd")] {
        let part = dir.join(format!("{name}.part"));
        match signer {
            Some(s) if name == "kernel" => s.sign(src, &part)?,
            _ => {
                std::fs::copy(src, &part).with_context(|| format!("copying {}", src.display()))?;
            }
        }
        std::fs::File::open(&part).and_then(|f| f.sync_all()).with_context(|| format!("writing {}", part.display()))?;
        std::fs::rename(&part, dir.join(name))?;
    }
    // Kernel and initrd on the disk before the entry that names them: a power cut between
    // must never leave an entry whose files are half there. (FAT: sync the filesystem.)
    sync_fs(esp);
    // (Its initrd is in the system's folder.)
    let name = initrd.parent().map_or_else(|| "namiOS".to_string(), super::system::boot_menu::name_of);
    let mut entry = format!(
        "title {name} (version {generation})\nsort-key tray\nversion {generation}\nlinux /{BOOT_DIR}/{generation}/kernel\ninitrd /{BOOT_DIR}/{generation}/initrd\noptions tray.system={system} {disk} {} console=tty0 quiet splash loglevel=3 rd.udev.log_level=3{}\n",
        serial_console(),
        options.iter().map(|o| format!(" {o}")).collect::<String>()
    );
    // An ARM laptop started with a device tree (devicetree.rs): this kernel's.
    entry += &super::devicetree::entry_line(esp, generation, kernel)?.unwrap_or_default();
    remove_entries(esp, generation);
    let name = match tries {
        Some(n) => format!("{BOOT_DIR}-{generation}+{n}.conf"),
        None => format!("{BOOT_DIR}-{generation}.conf"),
    };
    crate::store::write_atomic(&esp.join("loader/entries").join(name), entry.as_bytes())?;
    sync_fs(esp);
    Ok(())
}

fn sync_fs(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        use std::os::fd::AsRawFd;
        unsafe { libc::syncfs(d.as_raw_fd()) };
    }
}

/// The first serial port: a PC's 8250 (ttyS0); ARM's PL011 (ttyAMA0: QEMU's virt, Ampere, a Pi).
fn serial_console() -> &'static str {
    if crate::cross::arm() { "console=ttyAMA0,115200" } else { "console=ttyS0,115200" }
}

/// Old-name links as on a migrated computer (layout_move.rs), for older nami versions.
fn old_names<W: Write>(t: &mut Tar<W>) -> Result<()> {
    for (old, new, dir) in crate::layout::old_names() {
        if dir {
            t.dir(&format!("nami/{new}"), 0o755, 0, 0)?;
        }
        t.symlink(&format!("nami/{old}"), new)?;
    }
    Ok(())
}

/// Version histories used for pinned versions (`fuse: 2`), so they resolve offline and after
/// the server drops them.
fn histories<W: Write>(t: &mut Tar<W>, store: &Store) -> Result<()> {
    let mut files: std::collections::BTreeMap<String, PathBuf> = Default::default();
    for dir in crate::index::fetched_histories(store) {
        let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            files.entry(format!("nami/cache/versions/{name}/{}", e.file_name().to_string_lossy())).or_insert(e.path());
        }
    }
    let mut dirs: Vec<&str> = files.keys().filter_map(|k| k.rsplit_once('/').map(|(d, _)| d)).collect();
    dirs.dedup();
    if !dirs.is_empty() {
        t.dir("nami/cache/versions", 0o755, 0, 0)?;
    }
    for d in dirs {
        t.dir(d, 0o755, 0, 0)?;
    }
    for (to, from) in &files {
        t.file_from(to, 0o644, from)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn root_tree<W: Write>(t: &mut Tar<W>, store: &Store, closure: &std::collections::BTreeSet<String>, built: &Built, sys_dir: &Path, extras: &Extras, with_store: bool) -> Result<()> {
    for (d, mode) in [
        ("nix", 0o755), ("nix/store", 0o755), ("nix/var", 0o755), ("nami", 0o755), ("nami/state", 0o755), ("nami/state/db", 0o755), ("nami/state/catalog", 0o755), ("nami/keys", 0o755), ("nami/cache", 0o755), ("nami/os", 0o755),
        ("nami/bin", 0o755), ("dev", 0o755), ("proc", 0o555), ("sys", 0o555), ("run", 0o755), ("tmp", 0o1777), ("var", 0o755),
        ("var/log", 0o755), ("var/lib", 0o755), ("var/tmp", 0o1777), ("root", 0o700), ("home", 0o755), ("boot", 0o755), ("mnt", 0o755),
        ("etc", 0o755), ("usr", 0o755), ("usr/bin", 0o755), ("bin", 0o755), ("sbin", 0o755), ("lib", 0o755),
    ] {
        t.dir(d, mode, 0, 0)?;
    }
    t.symlink("bin/sh", "/run/current-system/sw/bin/sh")?;
    t.symlink("bin/bash", "/run/current-system/sw/bin/bash")?;
    t.symlink("usr/bin/env", "/run/current-system/sw/bin/env")?;
    t.symlink("sbin/modprobe", "/run/current-system/sw/bin/modprobe")?;
    t.symlink("lib/modules", "/run/booted-system/kernel-modules/lib/modules")?;
    t.symlink("lib/firmware", "/run/booted-system/firmware/lib/firmware")?;
    t.symlink(crate::migrate::VAR, crate::migrate::TO_TOP)?;
    t.file(".hidden", 0o644, super::system::HIDDEN.as_bytes())?;

    // The catalog too, so nami works before the network does.
    t.file_from("nami/bin/nami", 0o755, extras.nami)?;
    let var = store.var_dir();
    t.file("nami/state/layout", 0o644, b"1\n")?;
    old_names(t)?;
    let catalog = crate::layout::catalog(&var);
    // The test mark is copied so an image made on a test computer is one too.
    let files = ["index.json", "index-source", "index-resolved", "index-unsigned-ok", "drvs-source", "versions-source"].map(|f| (catalog.join(f), format!("state/catalog/{f}")));
    let more = [
        (crate::layout::catalog_keys(&var), "keys/catalog-keys.json".to_string()),
        (crate::layout::release_keys(&var), "keys/release-keys".into()),
        (crate::layout::catalog_caches(&var), "keys/catalog-caches.json".into()),
        (crate::layout::caches(&var), "keys/caches.json".into()),
        (crate::layout::test_mark(&var), format!("state/{}", crate::site::TEST_MARK)),
    ];
    // Another kind of computer's system (`nami iso --arch`): its own catalog, not this one's.
    let other = crate::cross::catalog();
    if let Some((json, from)) = other {
        t.file_from("nami/state/catalog/index.json", 0o644, json)?;
        t.file("nami/state/catalog/index-resolved", 0o644, from.as_bytes())?;
    }
    for (from, to) in files.into_iter().chain(more) {
        let theirs = ["state/catalog/index.json", "state/catalog/index-resolved", "state/catalog/drvs-source", "state/catalog/versions-source"];
        if from.is_file() && !(other.is_some() && theirs.contains(&to.as_str())) {
            t.file_from(&format!("nami/{to}"), 0o644, &from)?;
        }
    }
    // Old name as a plain file for older nami; layout_move.rs links it later.
    if crate::layout::release_keys(&var).is_file() {
        t.file_from("nami/release-keys", 0o644, &crate::layout::release_keys(&var))?;
    }
    // (x86_64's build definitions are no use to another kind of computer.)
    for d in ["icons", "drvs"].into_iter().filter(|d| other.is_none() || *d != "drvs") {
        let from = crate::layout::cache(&var).join(d);
        let Ok(entries) = std::fs::read_dir(&from) else { continue };
        t.dir(&format!("nami/cache/{d}"), 0o755, 0, 0)?;
        let mut names: Vec<_> = entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.file_name()).collect();
        names.sort();
        for n in names {
            t.file_from(&format!("nami/cache/{d}/{}", n.to_string_lossy()), 0o644, &from.join(&n))?;
        }
    }
    // (This computer's version histories name its own kind's builds.)
    if other.is_none() {
        histories(t, store)?;
    }
    let db = crate::layout::db(&var);
    for b in closure {
        t.file_from(&format!("nami/state/db/{b}.json"), 0o644, &db.join(format!("{b}.json")))?;
    }
    let total = closure.len();
    for (i, b) in closure.iter().enumerate().filter(|_| with_store) {
        if i % 500 == 0 {
            crate::say!("  store: {i}/{total}");
            super::report("image", Some((i * 100 / total.max(1)) as u64), "");
        }
        t.tree(&format!("nix/store/{b}"), &store.phys(&format!("{STORE_DIR}/{b}")))?;
    }
    system_tree(t, &built.path, sys_dir)?;
    // Compressed-firmware memo, so updates don't recompress.
    let from = std::fs::read_to_string(sys_dir.join("firmware-from")).unwrap_or_default();
    let firmware: Vec<(&str, &str)> = from.lines().filter_map(|l| l.split_once(' ')).collect();
    if !firmware.is_empty() {
        t.dir("nami/os/firmware", 0o755, 0, 0)?;
    }
    for (from, made) in firmware {
        t.file(&format!("nami/os/firmware/{}-{}", super::system::FIRMWARE_MEMO, crate::store::base_name(from)), 0o644, made.as_bytes())?;
    }
    // Build records (build.rs' BUILT_DIR), so applies offline find them built.
    let built_dir = crate::layout::built(&store.var_dir());
    for e in std::fs::read_dir(&built_dir).into_iter().flatten().flatten() {
        let on_it = crate::build::read_built(&e.path()).is_some_and(|b| b.outputs.values().all(|p| closure.contains(crate::store::base_name(p))));
        if on_it {
            t.file(&format!("nami/state/{}/{}", crate::build::BUILT_DIR, e.file_name().to_string_lossy()), 0o644, &std::fs::read(e.path())?)?;
        }
    }
    if let Some(c) = extras.config {
        let at = |dir: &Path| {
            let rel = c.rel(dir);
            if rel.as_os_str().is_empty() { "etc/nami-config".to_string() } else { format!("etc/nami-config/{}", rel.display()) }
        };
        let mut made = std::collections::BTreeSet::new();
        let people: std::collections::BTreeMap<String, u32> = std::fs::read_to_string(sys_dir.join("users/passwd")).unwrap_or_default().lines().filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            Some((f.first()?.to_string(), f.get(2)?.parse().ok()?))
        }).collect();
        for dir in &c.folders {
            for up in dir.ancestors().skip(1).filter(|a| a.starts_with(&c.top)).collect::<Vec<_>>().into_iter().rev() {
                if made.insert(up.to_path_buf()) {
                    t.dir(&at(up), 0o755, 0, 0)?;
                }
            }
            config_tree(t, &at(dir), dir, *dir == c.computer, &people, None)?;
        }
        let own = at(&c.computer);
        t.symlink("etc/nami", own.strip_prefix("etc/").unwrap_or(&own))?;
        if let Some(r) = extras.repo.filter(|_| !c.computer.join(super::REPO_FILE).exists()) {
            t.file(&format!("{own}/{}", super::REPO_FILE), 0o644, format!("{r}\n").as_bytes())?;
        }
        if let Some(r) = extras.recipients.filter(|_| !crate::oldnames::exists(&c.computer.join(crate::secrets::RECIPIENTS))) {
            t.file_from(&format!("{own}/{}", crate::secrets::RECIPIENTS), 0o644, r)?;
        }
    }
    if !extras.layers.is_empty() {
        t.dir("nami/cache/layers", 0o755, 0, 0)?;
        for d in extras.layers {
            let name = d.file_name().ok_or_else(|| anyhow!("{}: no folder name", d.display()))?.to_string_lossy();
            t.tree(&format!("nami/cache/layers/{name}"), d)?;
        }
    }
    // Signs kernels from updates. Not on images for anyone: each computer makes its own.
    if let Some(sb) = extras.secure_boot.filter(|sb| sb.key_on_computer) {
        let key = &sb.signer.key;
        let dir = format!("{}/os/{}", crate::migrate::TOP, super::secureboot::KEY_DIR);
        t.dir(&dir, 0o755, 0, 0)?;
        t.file_from(&format!("{dir}/key.pem"), 0o600, &key.key())?;
        t.file_from(&format!("{dir}/cert.pem"), 0o644, &key.cert())?;
        t.symlink(&format!("{}/{}", crate::migrate::TOP, super::secureboot::KEY_DIR), &format!("os/{}", super::secureboot::KEY_DIR))?;
    }
    if let Some(key) = extras.secrets_key {
        // keys/ is world-readable (catalog keys); this file is 0600.
        t.file_from(&format!("{}/{}", crate::migrate::TOP, crate::secrets::COMPUTER_KEY), 0o600, key)?;
    }
    Ok(())
}

fn system_tree<W: Write>(t: &mut Tar<W>, path: &str, src: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    let rel = path.trim_start_matches('/');
    if meta.file_type().is_symlink() {
        t.symlink(rel, &std::fs::read_link(src)?.to_string_lossy())
    } else if meta.is_dir() {
        t.dir(rel, 0o755, 0, 0)?;
        let mut names: Vec<_> = std::fs::read_dir(src)?.flatten().map(|e| e.file_name()).collect();
        names.sort();
        for n in names {
            system_tree(t, &format!("{path}/{}", n.to_string_lossy()), &src.join(&n))?;
        }
        Ok(())
    } else {
        t.file_from(rel, meta.permissions().mode() & 0o7777, src)
    }
}

/// Into /etc/nami-config, without git history or secrets. `person`: owner uid of a person's
/// folder (root if not a user here), writable by them and wheel only.
fn config_tree<W: Write>(t: &mut Tar<W>, rel: &str, src: &Path, computer: bool, people: &std::collections::BTreeMap<String, u32>, person: Option<u32>) -> Result<()> {
    // Root-owned: the system file is written through the daemon.
    if computer { t.dir(rel, 0o2755, 0, super::system::WHEEL)?; } else { t.dir(rel, 0o755, 0, 0)?; }
    let mut entries: Vec<_> = std::fs::read_dir(src)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if [".git", "age.key", "secrets.env", "secrets.fish", "env.sh"].contains(&name.as_str()) {
            continue;
        }
        let ty = e.file_type()?;
        if ty.is_dir() {
            let theirs = person.or_else(|| crate::config::person_of(&e.path()).map(|login| people.get(&login).copied().unwrap_or(0)));
            config_tree(t, &format!("{rel}/{name}"), &e.path(), false, people, theirs)?;
        } else if ty.is_file() {
            // (A program in a package's own folder is one there too.)
            let exec = if std::fs::metadata(e.path())?.permissions().mode() & 0o100 != 0 { 0o111 } else { 0 };
            if let Some(uid) = person {
                t.file_from_owned(&format!("{rel}/{name}"), 0o660 | (exec & 0o110), uid, super::system::WHEEL, &e.path())?;
            } else if crate::profile::is_system_file(&name) {
                // Contains password hashes.
                t.file_from_for(&format!("{rel}/{name}"), 0o640, super::system::WHEEL, &e.path())?;
            } else {
                t.file_from(&format!("{rel}/{name}"), 0o644 | exec, &e.path())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_image_has_the_old_names_as_links() {
        let dir = std::env::temp_dir().join(format!("nami-image-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (out, moved) = (dir.join("out"), dir.join("moved"));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::create_dir_all(&moved).unwrap();
        let mut t = Tar::new(Vec::new());
        t.dir("nami", 0o755, 0, 0).unwrap();
        t.dir("nami/state", 0o755, 0, 0).unwrap();
        t.file("nami/state/layout", 0o644, b"1\n").unwrap();
        t.file("nami/state/db/abc-hello.json", 0o644, b"{}").unwrap();
        old_names(&mut t).unwrap();
        std::fs::write(dir.join("t.tar"), t.finish().unwrap()).unwrap();
        let ok = Command::new("tar").arg("-xf").arg(dir.join("t.tar")).arg("-C").arg(&out).status().unwrap().success();
        assert!(ok);
        let image = out.join("nami");
        crate::layout::settle(&moved).unwrap();
        let links = |d: &Path| -> Vec<(String, PathBuf)> {
            let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(d).unwrap().flatten().filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), std::fs::read_link(e.path()).ok()?))).filter(|(n, _)| n != "daemon.sock").collect();
            v.sort();
            v
        };
        assert_eq!(links(&image), links(&moved), "the same old names as a folder sorted by nami");
        for (old, new, is_dir) in crate::layout::old_names() {
            assert_eq!(std::fs::read_link(image.join(old)).unwrap(), Path::new(new), "{old}");
            assert!(!is_dir || image.join(new).is_dir(), "{new}");
        }
        assert_eq!(std::fs::read_to_string(image.join("db/abc-hello.json")).unwrap(), "{}", "read through its old name");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Regression: a program in a package's folder came out as 0644, and the computer's next
    /// build of that package installed it so ("niri: Permission denied").
    #[test]
    fn a_program_in_a_packages_folder_stays_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nami-image-exec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (src, out) = (dir.join("packages"), dir.join("out"));
        std::fs::create_dir_all(src.join("tool/src")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for (f, mode) in [("tool/src/run", 0o700), ("tool/package.nami", 0o600)] {
            std::fs::write(src.join(f), "x").unwrap();
            std::fs::set_permissions(src.join(f), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let mut t = Tar::new(Vec::new());
        config_tree(&mut t, "packages", &src, false, &Default::default(), None).unwrap();
        std::fs::write(dir.join("t.tar"), t.finish().unwrap()).unwrap();
        assert!(Command::new("tar").arg("-xpf").arg(dir.join("t.tar")).arg("-C").arg(&out).arg("--no-same-owner").status().unwrap().success());
        let mode = |f: &str| std::fs::metadata(out.join("packages").join(f)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("tool/src/run"), mode("tool/package.nami")), (0o755, 0o644));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Regression: a USB drive's first login failed with "bin/fusermount: no package has it".
    #[test]
    fn the_image_takes_the_version_histories_along() {
        use crate::index::{beside, Index, SYSTEM};
        let dir = std::env::temp_dir().join(format!("nami-image-histories-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open_direct(&dir.join("maker"), false).unwrap();
        let key = crate::push::keygen(&store, "tray-1").unwrap();
        crate::catalog::trust(&store, &key).unwrap();
        let server = dir.join("server");
        let versions = server.join(beside("versions"));
        std::fs::create_dir_all(&versions).unwrap();
        let shard = &crate::catalog::sha256_hex(b"fuse")[..3];
        std::fs::write(
            versions.join(format!("{shard}.json")),
            serde_json::json!({"fuse": [["2.9.9", "2026-05-31", "aaaa", {"bin": "/nix/store/22222222222222222222222222222222-fuse-2.9.9-bin", "out": "/nix/store/33333333333333333333333333333333-fuse-2.9.9"}]]}).to_string(),
        )
        .unwrap();
        crate::catalog::sign(&store, &versions, Some("tray-1")).unwrap();
        let file = server.join(format!("index-{SYSTEM}.json"));
        std::fs::write(&file, serde_json::json!({"fuse": {"name": "fuse-3.18.2", "outputs": {"out": "/nix/store/00000000000000000000000000000000-fuse-3.18.2"}}}).to_string()).unwrap();
        crate::catalog::sign(&store, &file, Some("tray-1")).unwrap();
        Index::update(&store, file.to_str().unwrap(), false).unwrap();
        assert_eq!(Index::load(&store).unwrap().get("fuse@2").unwrap().name, "fuse-2.9.9", "as the image is made");

        let mut t = Tar::new(Vec::new());
        histories(&mut t, &store).unwrap();
        std::fs::write(dir.join("t.tar"), t.finish().unwrap()).unwrap();
        let computer = dir.join("computer");
        std::fs::create_dir_all(&computer).unwrap();
        assert!(Command::new("tar").arg("-xf").arg(dir.join("t.tar")).arg("-C").arg(&computer).status().unwrap().success());
        std::fs::create_dir_all(computer.join("nami/state")).unwrap();
        std::fs::write(computer.join("nami/state/layout"), "1\n").unwrap();
        let on_it = Store::open_direct(&computer, false).unwrap();
        let catalog = crate::layout::catalog(&on_it.var_dir());
        std::fs::create_dir_all(&catalog).unwrap();
        for f in ["index.json", "versions-source"] {
            std::fs::copy(crate::layout::catalog(&store.var_dir()).join(f), catalog.join(f)).unwrap();
        }
        std::fs::remove_dir_all(&server).unwrap();
        let fuse = Index::load(&on_it).unwrap().get("fuse@2").map(|p| p.name.clone());
        assert_eq!(fuse.ok().as_deref(), Some("fuse-2.9.9"), "on the computer, from what the image took along");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
