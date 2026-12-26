//! The ISO (`nami iso`), a hybrid: an ISO 9660 file system (xz squashfs root plus the boot
//! files, for Ventoy), a FAT boot partition (El Torito and GPT; shim, systemd-boot, kernel),
//! and a small FAT drive NAMIOS where a dropped `namios/system.nami` is installed
//! (drop_in.rs). Boots with memory over the squashfs (`tray.live=`); no disk is touched
//! until install.rs. UEFI only.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{ensure, Context, Result};

use super::image::{self, Extras, MIB};
use super::system::Built;
use super::tar::Tar;
use crate::store::{Store, STORE_DIR};

pub const ROOT: &str = "nami/root.squashfs";
pub const ROOT_SIZE: &str = "nami/root-size";
pub const ID: &str = "nami/id";
/// live.rs keeps it out of Files.
pub const ESP_LABEL: &str = "NAMIOS_EFI";
/// install.rs replaces it with the disk's.
pub const DISK_PLACEHOLDER: &str = "tray.root=LABEL=root";

/// EFI system, and Microsoft basic data.
const ESP_GUID: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
const DATA_GUID: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";

/// The volume ID `tray.live=` finds; ISO 9660 limits it to 32 characters.
pub fn volume_id(what: &str) -> String {
    let w: String = what.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    format!("NAMIOS_{w}").chars().take(32).collect()
}

/// systemd.gpt_auto=0: it would mount the boot partition of the drive it's on.
fn live_options(entry: &str, volume: &str) -> String {
    entry
        .lines()
        .map(|l| match l.strip_prefix("options ") {
            Some(o) => {
                let rest: Vec<&str> = o.split_whitespace().filter(|a| !a.starts_with("tray.root=")).collect();
                let mut out = vec![rest[0].to_string(), format!("tray.live=LABEL={volume}"), "systemd.gpt_auto=0".into()];
                out.extend(rest[1..].iter().map(|s| s.to_string()));
                format!("options {}\n", out.join(" "))
            }
            None => format!("{l}\n"),
        })
        .collect()
}

struct Counted<W: Write> {
    w: W,
    n: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.w.write(b)?;
        self.n += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.w.flush()
    }
}

fn tree_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| match e.file_type() {
        Ok(t) if t.is_dir() => tree_size(&e.path()),
        _ => e.metadata().map(|m| m.len()).unwrap_or(0),
    }).sum()
}

fn fat(store: &Store, index: &crate::index::Index, file: &Path, size: u64, label: &str, stage: &Path) -> Result<()> {
    let _ = std::fs::remove_file(file);
    std::fs::File::create(file)?.set_len(size)?;
    let mut mkfs = Command::new(image::tool(store, index, "dosfstools", "mkfs.vfat")?);
    mkfs.args(["-n", label]).arg(file);
    image::run(mkfs, "mkfs.vfat")?;
    image::fat_copy(&image::tool(store, index, "mtools", "mcopy")?, &file.display().to_string(), stage)
}

#[allow(clippy::too_many_arguments)]
pub fn write(store: &Store, index: &crate::index::Index, built: &Built, sys_dir: &Path, extras: &Extras, work: &Path, iso: &Path, volume: &str) -> Result<()> {
    if work.exists() {
        crate::store::remove_tree(work)?;
    }
    let tree = work.join("iso");
    std::fs::create_dir_all(tree.join("nami"))?;
    // The disk's boot partition (into the root, for install-to) and the ISO's, whose entries boot the ISO.
    let disk_esp = work.join("esp");
    image::esp_tree(store, built, sys_dir, extras, &disk_esp, DISK_PLACEHOLDER)?;
    let live_esp = work.join("esp-live");
    let status = Command::new("cp").arg("-r").arg(&disk_esp).arg(&live_esp).status().context("running cp")?;
    ensure!(status.success(), "copying the boot files");
    for e in std::fs::read_dir(live_esp.join("loader/entries"))?.flatten() {
        let text = std::fs::read_to_string(e.path())?;
        std::fs::write(e.path(), live_options(&text, volume))?;
    }
    // The initrd stays as is: compressed again, the kernel couldn't load the microcode archive first.
    if crate::cross::arm() {
        laptop_entries(&live_esp, &store.phys(&built.kernel))?;
    }

    crate::say!("putting the root file system together");
    let closure = store.closure(&built.roots)?;
    let missing: Vec<&String> = closure.iter().filter(|b| !store.phys(&format!("{STORE_DIR}/{b}")).exists()).collect();
    ensure!(missing.is_empty(), "{} isn't in the store", missing[0]);
    let mut sqfstar = Command::new(image::tool(store, index, "squashfs-tools", "sqfstar")?);
    sqfstar.args(["-quiet", "-no-progress", "-force", "-comp", "xz", "-b", "1M", "-mem", "1G", "-root-uid", "0", "-root-gid", "0", "-root-mode", "755", "-mkfs-time", "0"]);
    // x86's branch filter: programs a little smaller. (ARM64's needs a newer kernel to read it.)
    if !crate::cross::arm() {
        sqfstar.args(["-Xbcj", "x86"]);
    }
    // sqfstar refuses -mkfs-time with SOURCE_DATE_EPOCH set.
    sqfstar.env_remove("SOURCE_DATE_EPOCH");
    sqfstar.arg(tree.join(ROOT)).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    // So sqfstar's error is reported instead of nami dying of SIGPIPE; restored after.
    let pipe = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let mut child = sqfstar.spawn().context("running sqfstar")?;
    let size = {
        let stdin = child.stdin.take().unwrap();
        let mut t = Tar::new(Counted { w: BufWriter::with_capacity(4 * MIB as usize, stdin), n: 0 });
        let made = (|| {
            image::root_tree(&mut t, store, &closure, built, sys_dir, extras, true)?;
            t.tree("boot/loader", &disk_esp.join("loader"))?;
            for e in std::fs::read_dir(&disk_esp)?.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name != "loader" {
                    t.tree(&format!("boot/{name}"), &e.path())?;
                }
            }
            t.finish()
        })();
        match made {
            Ok(c) => c.n,
            Err(e) => {
                let _ = child.kill();
                let out = child.wait_with_output()?;
                unsafe { libc::signal(libc::SIGPIPE, pipe) };
                return Err(e.context(format!("sqfstar: {}", String::from_utf8_lossy(&out.stderr).trim())));
            }
        }
    };
    let out = child.wait_with_output()?;
    unsafe { libc::signal(libc::SIGPIPE, pipe) };
    ensure!(out.status.success(), "sqfstar failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    std::fs::write(tree.join(ROOT_SIZE), format!("{size}\n"))?;
    std::fs::write(tree.join(ID), format!("{volume}\n"))?;
    crate::store::remove_tree(&disk_esp)?;

    // Ventoy starts the kernel from the ISO's copy, by boot/grub/grub.cfg.
    let status = Command::new("cp").arg("-r").arg(format!("{}/.", live_esp.display())).arg(&tree).status().context("running cp")?;
    ensure!(status.success(), "copying the boot files");
    std::fs::create_dir_all(tree.join("boot/grub"))?;
    let entries: Vec<String> = std::fs::read_dir(live_esp.join("loader/entries"))?.flatten().filter_map(|e| std::fs::read_to_string(e.path()).ok()).filter(|e| !e.contains("\ndevicetree ")).collect();
    std::fs::write(tree.join("boot/grub/grub.cfg"), grub_menu(&entries))?;
    let esp_img = work.join("esp.img");
    let esp_size = (tree_size(&live_esp) + tree_size(&live_esp) / 8 + 8 * MIB).div_ceil(MIB) * MIB;
    fat(store, index, &esp_img, esp_size, ESP_LABEL, &live_esp)?;
    let data = work.join("data");
    super::drop_in::readme(&data)?;
    let data_img = work.join("data.img");
    fat(store, index, &data_img, super::drop_in::DRIVE_SIZE, super::drop_in::DRIVE_LABEL, &data)?;

    crate::say!("writing the ISO");
    super::report("image", Some(95), "");
    let _ = std::fs::remove_file(iso);
    let mut x = Command::new(image::tool(store, index, "xorriso", "xorriso")?);
    x.args(["-as", "mkisofs", "-quiet", "-iso-level", "3", "-full-iso9660-filenames", "-joliet", "-joliet-long", "-rational-rock", "-V", volume]);
    // 1: the ISO 9660 file system, as Linux data so Windows leaves it be; 2: boot partition (also
    // El Torito's); 3: the drive. -no-pad, or Windows would offer the padding to format.
    x.args(["-partition_offset", "16", "-appended_part_as_gpt", "-iso_mbr_part_type", "0FC63DAF-8483-4772-8E79-3D69D8477DE4", "-no-pad"]);
    x.arg("-append_partition").arg("2").arg(ESP_GUID).arg(&esp_img);
    x.arg("-append_partition").arg("3").arg(DATA_GUID).arg(&data_img);
    x.args(["-e", "--interval:appended_partition_2:all::", "-no-emul-boot"]);
    x.arg("-o").arg(iso).arg(&tree);
    image::run(x, "xorriso")?;
    crate::store::remove_tree(work)?;
    Ok(())
}

/// ARM laptops whose firmware's ACPI Linux can't use yet (Snapdragon X): an entry for each one
/// the kernel has a device tree for, after the one for everything else, and the menu shown
/// for a few seconds to pick it. (Without a tree they don't start.)
fn laptop_entries(esp: &Path, kernel: &Path) -> Result<()> {
    let Some(dir) = kernel.parent() else { return Ok(()) };
    let laptops = super::devicetree::laptops(dir);
    let first = esp.join(format!("loader/entries/{}-1.conf", image::BOOT_DIR));
    let Ok(base) = std::fs::read_to_string(&first) else { return Ok(()) };
    for (rel, model) in &laptops {
        let to = esp.join(format!("{}/dtbs/{rel}", image::BOOT_DIR));
        std::fs::create_dir_all(to.parent().unwrap())?;
        std::fs::copy(dir.join("dtbs").join(rel), &to)?;
        let stem = rel.rsplit('/').next().unwrap_or(rel).trim_end_matches(".dtb");
        std::fs::write(esp.join(format!("loader/entries/{}-1-{stem}.conf", image::BOOT_DIR)), laptop_entry(&base, model, rel))?;
    }
    if !laptops.is_empty() {
        std::fs::write(esp.join("loader/loader.conf"), "timeout 8\neditor no\n")?;
    }
    Ok(())
}

fn laptop_entry(base: &str, model: &str, rel: &str) -> String {
    let mut out: String = base
        .lines()
        .map(|l| match l {
            l if l.starts_with("title ") => format!("title {} for {model}\n", l["title ".len()..].split(" (version").next().unwrap_or_default()),
            l if l.starts_with("sort-key ") => "sort-key tray-laptop\n".to_string(),
            l => format!("{l}\n"),
        })
        .collect();
    out += &format!("devicetree /{}/dtbs/{rel}\n", image::BOOT_DIR);
    out
}

/// Only Ventoy reads it; namiOS boots with systemd-boot.
fn grub_menu(entries: &[String]) -> String {
    let mut out = String::from("# For Ventoy: namiOS starts with systemd-boot (loader/entries); this says the same.\ntimeout=0\n");
    for e in entries {
        let get = |k: &str| e.lines().find_map(|l| l.strip_prefix(k).map(|v| v.trim().to_string())).unwrap_or_default();
        out += &format!("menuentry \"{}\" {{\n  linux {} {}\n  initrd {}\n}}\n", get("title "), get("linux "), get("options "), get("initrd "));
    }
    out
}

pub fn done(iso: &Path) -> Result<PathBuf> {
    let size = std::fs::metadata(iso).with_context(|| format!("{} wasn't written", iso.display()))?.len();
    crate::log::settle();
    eprintln!("{}", crate::style::err().line(&format!("✓ The ISO · {} · {}", iso.display(), crate::tell::size(size))));
    eprintln!("{}", crate::style::err().dim("  Start a VM from it, or write it to a USB drive with Rufus, balenaEtcher or Ventoy (or copy it onto a Ventoy drive)."));
    super::report("done", None, &iso.display().to_string());
    Ok(iso.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_entry_starts_the_iso() {
        let disk = format!("title namiOS (version 1)\nsort-key tray\nversion 1\nlinux /nami/1/kernel\ninitrd /nami/1/initrd\noptions tray.system=/nami/os/system-1 {DISK_PLACEHOLDER} console=ttyS0,115200 quiet splash\n");
        let live = live_options(&disk, "NAMIOS_0_18_16");
        assert!(live.contains("options tray.system=/nami/os/system-1 tray.live=LABEL=NAMIOS_0_18_16 systemd.gpt_auto=0 console=ttyS0,115200 quiet splash\n"), "{live}");
        assert!(!live.contains("tray.root=") && live.starts_with("title namiOS (version 1)\n"));
    }

    #[test]
    fn ventoy_reads_the_same_entry_as_grubs() {
        let e = "title namiOS (version 1)\nlinux /tray/1/kernel\ninitrd /tray/1/initrd\noptions tray.system=/s tray.live=LABEL=X quiet\n".to_string();
        assert_eq!(grub_menu(&[e]).lines().skip(2).collect::<Vec<_>>(), ["menuentry \"namiOS (version 1)\" {", "  linux /tray/1/kernel tray.system=/s tray.live=LABEL=X quiet", "  initrd /tray/1/initrd", "}"]);
    }

    #[test]
    fn a_laptops_entry_has_its_device_tree() {
        let base = "title namiOS (version 1)\nsort-key tray\nversion 1\nlinux /nami/1/kernel\ninitrd /nami/1/initrd\noptions tray.system=/s tray.live=LABEL=X quiet\n";
        let e = laptop_entry(base, "Lenovo Yoga Slim 7x", "qcom/x1e80100-lenovo-yoga-slim7x.dtb");
        assert_eq!(e, "title namiOS for Lenovo Yoga Slim 7x\nsort-key tray-laptop\nversion 1\nlinux /nami/1/kernel\ninitrd /nami/1/initrd\noptions tray.system=/s tray.live=LABEL=X quiet\ndevicetree /nami/dtbs/qcom/x1e80100-lenovo-yoga-slim7x.dtb\n");
    }

    #[test]
    fn its_name_is_as_iso_9660_has_them() {
        assert_eq!(volume_id("0.18.16"), "NAMIOS_0_18_16");
        assert_eq!(volume_id("ada's laptop"), "NAMIOS_ADA_S_LAPTOP");
        assert!(volume_id(&"x".repeat(40)).len() == 32);
    }
}
