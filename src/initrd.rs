//! The initrd (busybox and a shell script, as a newc cpio): loads disk drivers, waits for
//! the root (`tray.root=`, or the partition labelled `root`) and switches to `tray.system=`.
//! A VM may get the store from the host (`tray.store=virtiofs:<tag>` or `9p:<tag>`).

use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use anyhow::{anyhow, Context, Result};

use crate::store::Store;

/// Enough to reach the root disk, plus a keyboard for the rescue shell; the rest load later.
const MODULES: &[&str] = &[
    "xhci_pci", "xhci_hcd", "ehci_pci", "ohci_pci", "uhci_hcd", "usb_storage", "uas", "sd_mod", "sr_mod", "nvme", "ahci", "ata_piix",
    "virtio_pci", "virtio_blk", "virtio_scsi", "mmc_block", "sdhci_pci", "sdhci_acpi", "rtsx_pci_sdmmc", "ext4", "usbhid", "hid_generic",
    "hid_apple", "atkbd", "i8042", "i2c_hid_acpi",
    // Intel laptops with NVMe behind VMD.
    "vmd",
    // tray.store=
    "virtiofs", "9p", "9pnet_virtio", "overlay",
    // tray.live=: CD, squashfs, overlay; or the ISO as a file on an exFAT/FAT drive (Ventoy).
    "isofs", "squashfs", "loop", "exfat", "vfat", "nls_cp437", "nls_iso8859_1",
];

/// ARM computers' (aarch64), beside MODULES: what reaches their disks and keyboards. Those a
/// kernel has built in, or hasn't, are passed over.
const ARM_MODULES: &[&str] = &[
    // VMs (QEMU's virt, UTM, Parallels, VMware Fusion): virtio on PCI or MMIO, a keyboard.
    "virtio_mmio", "virtio_input",
    // USB without PCI: Synopsys' DWC3 and DWC2, platform xHCI/EHCI/OHCI.
    "dwc3", "dwc3_of_simple", "dwc3_qcom", "dwc2", "xhci_plat_hcd", "ehci_platform", "ohci_platform",
    // PCIe host bridges: ECAM (servers, Ampere), Qualcomm, Rockchip, Broadcom (Raspberry Pi), Tegra.
    "pci_host_generic", "pcie_qcom", "pcie_rockchip_host", "pcie_dw_rockchip", "pcie_brcmstb", "pcie_tegra194", "reset_raspberrypi",
    // Their PHYs.
    "phy_qcom_qmp_pcie", "phy_qcom_qmp_usb", "phy_qcom_qmp_combo", "phy_qcom_snps_eusb2", "phy_qcom_eusb2_repeater", "phy_qcom_qusb2",
    "phy_rockchip_naneng_combphy", "phy_rockchip_snps_pcie3", "phy_rockchip_inno_usb2", "phy_rockchip_pcie",
    // SD cards and eMMC: Arasan and DesignWare (Rockchip), Broadcom (Pi), Qualcomm; UFS (Qualcomm).
    "sdhci_of_arasan", "sdhci_of_dwcmshc", "dw_mmc_rockchip", "sdhci_iproc", "sdhci_brcmstb", "sdhci_msm", "ufs_qcom", "ahci_platform",
    // Snapdragon laptops' keyboards and touchpads (I2C HID through Qualcomm's GENI), and USB-C.
    "i2c_qcom_geni", "i2c_hid_of", "hid_multitouch", "qcom_pmic_glink", "pmic_glink_altmode", "qcom_battmgr",
];

/// PCs' and their VMs' (an ARM kernel has none of these: module_order leaves them out). Disks
/// and keyboards beyond the common ones, for reaching the root and typing the disk's password.
const PC_MODULES: &[&str] = &[
    // Hyper-V: its disks and keyboard.
    "hv_vmbus", "hv_storvsc", "hyperv_keyboard",
    // VMware's disks; Xen's.
    "vmw_pvscsi", "xen_blkfront",
    // Servers' disk controllers.
    "mpt3sas", "megaraid_sas",
    // Laptop keyboards and touchpads on I2C or SPI: Intel's bus parts, the touch protocol.
    "intel_lpss_pci", "i2c_designware_pci", "pinctrl_sunrisepoint", "pinctrl_cannonlake", "pinctrl_icelake", "pinctrl_tigerlake", "pinctrl_alderlake", "pinctrl_meteorlake", "hid_multitouch",
    // MacBooks' (2015-2017) keyboard, on SPI.
    "spi_pxa2xx_platform", "spi_pxa2xx_pci", "applespi",
    // Microsoft Surface keyboards.
    "surface_aggregator", "surface_aggregator_registry", "surface_hid_core", "surface_hid", "surface_kbd", "8250_dw",
    // Keyboards on a dock (Thunderbolt, USB-C).
    "thunderbolt", "typec_ucsi", "ucsi_acpi",
];

const INIT: &str = r#"#!/bin/busybox sh
/bin/busybox --install -s /bin
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
mkdir -p /run
# (How long each step took, in the kernel's log with its time: the journal has it.)
said() { echo "nami-initrd: $1" > /dev/kmsg 2>/dev/null; }
said "started"
# (Some don't load where their hardware isn't: noted, said only if it matters.)
for m in $(cat /modules.order); do insmod /lib/modules/$m 2>>/run/insmod.log || echo "  ($m)" >> /run/insmod.log; done
said "drivers loaded"
system=
want=LABEL=root
luks=
store=
live=
unlocked=
anyone=
fsck=/bin/e2fsck
for a in $(cat /proc/cmdline); do case $a in tray.system=*) system=${a#tray.system=};; tray.root=*) want=${a#tray.root=};; tray.luks=*) luks=${a#tray.luks=};; tray.store=*) store=${a#tray.store=};; tray.live=*) live=${a#tray.live=};; tray.rescue) anyone=1;; esac; done
# Once the disk is open, the shell is only for someone who knows its password (asked again):
# it could read everything on it. (tray.rescue in the boot entry: for anyone at the keyboard.)
rescue() {
  echo "nami: $1. A shell, to look around (exit to try again):"
  if [ -n "$unlocked" ] && [ -z "$anyone" ]; then
    echo "The disk's password first:"
    DM_DISABLE_UDEV=1 cryptsetup open --test-passphrase --disable-keyring "$unlocked" || return 0
  fi
  sh
}
# Wait for a disk (a slow USB drive can take a while; five minutes is enough
# for any). The screen keeps the firmware's logo meanwhile: words only if
# it's still not there after half a minute, and then what to try.
# (Not named after a program the script runs: a function named find took the place of
# busybox's find in iso_file, which then waited for a disk called /run/live/drive for ever.)
wait_disk() {
  i=0
  until dev=$(findfs "$1" 2>/dev/null); do
    sleep 0.2; i=$((i+1))
    [ $i = 150 ] && printf '\n  Still looking for the disk namiOS is on.\n  On a USB drive? Try it in another port (one on the computer itself).\n'
    [ $i -lt 1500 ] || { rescue "no disk $1"; i=0; }
  done
}
# namiOS from its ISO (tray.live=LABEL=<its name>): on a CD, a USB drive
# it was written to, or as a file on a drive (Ventoy's). Its root is the
# squashfs in it, with memory over it: nothing is written anywhere, and the
# computer's disks aren't touched. What's under it stays reachable at
# /nami/live (live.rs, install.rs): iso, root (the squashfs as it
# is), rw (the memory), drive (a drive the ISO is a file on), and medium
# (the device it came from).
# The ISO as a file on a drive: on each FAT, exFAT or NTFS file system,
# an .iso a few folders down that's this one (its nami/id).
iso_file() {
  for d in $(blkid | sed -n 's/^\([^:]*\):.* TYPE="\(vfat\|exfat\|ntfs\)".*/\1/p'); do
    mount -o ro "$d" /run/live/drive 2>/dev/null || continue
    for f in $(find /run/live/drive -maxdepth 4 -iname '*.iso' 2>/dev/null); do
      if mount -o ro,loop "$f" /run/live/iso 2>/dev/null; then
        [ "$(cat /run/live/iso/nami/id 2>/dev/null)" = "${live#LABEL=}" ] && { echo "$d" > /run/live/medium; return 0; }
        umount /run/live/iso
      fi
    done
    umount /run/live/drive
  done
  return 1
}
if [ -n "$live" ]; then
  mkdir -p /run/live/iso /run/live/root /run/live/rw /run/live/drive
  i=0
  until dev=$(findfs "$live" 2>/dev/null) || { [ $((i % 10)) = 9 ] && iso_file; }; do
    sleep 0.2; i=$((i+1))
    [ $i = 150 ] && printf '\n  Still looking for namiOS'"'"'s ISO.\n  On a USB drive? Try it in another port (one on the computer itself).\n'
    [ $i -lt 1500 ] || { rescue "no ISO $live"; i=0; }
  done
  if [ -n "$dev" ]; then
    echo "$dev" > /run/live/medium
    until mount -t iso9660 -o ro "$dev" /run/live/iso; do rescue "can't mount $dev"; done
  fi
  until mount -t squashfs -o ro,loop /run/live/iso/nami/root.squashfs /run/live/root; do rescue "can't mount the ISO's root"; done
  mount -t tmpfs -o mode=755,size=75% tmpfs /run/live/rw
  mkdir -p /run/live/rw/upper /run/live/rw/work
  until mount -t overlay -o lowerdir=/run/live/root,upperdir=/run/live/rw/upper,workdir=/run/live/rw/work overlay /newroot; do rescue "can't put the root together"; done
  l=/newroot/nami/live
  mkdir -p $l/iso $l/root $l/rw $l/drive
  cp /run/live/medium $l/medium
  for m in iso root rw drive; do mountpoint -q /run/live/$m && mount --move /run/live/$m $l/$m; done
  want=
fi
# An encrypted disk: its password, then the root inside it.
if [ -n "$luks" ]; then
  wait_disk "$luks"
  # Said on every console (a screen, a serial line); asked on the main one.
  say() { for c in $(cut -d' ' -f1 /proc/consoles 2>/dev/null); do echo "$1" > /dev/$c 2>/dev/null; done; }
  say ""
  say "This computer's disk is locked."
  mkdir -p /run/cryptsetup
  # cryptsetup asks (its own prompt reads the keyboard here; busybox's read
  # doesn't), and gives the key to dm-crypt directly, not through the
  # kernel's keyring.
  until DM_DISABLE_UDEV=1 cryptsetup open --type luks --allow-discards --disable-keyring "$dev" root; do
    # 2: not its password. Anything else: what might say why.
    if [ $? = 2 ]; then say "That isn't its password; again."
    else say "nami: the disk didn't open."; cat /run/insmod.log; dmesg | tail -8; fi
  done
  unlocked=$dev
  # The root is what was just unlocked, whatever tray.root= names: never another disk that
  # has its file system's name (a USB stick made to look like it).
  want=/dev/mapper/root
fi
if [ -n "$want" ]; then
  case $want in /dev/mapper/*) dev=$want;; *) wait_disk "$want";; esac
  root=$dev
  mkdir -p /newroot
  # Checked before it's mounted (a power cut, a crash): repaired where that's safe (-p). 4 and
  # up: what only someone can decide; said, with the shell to run e2fsck in.
  if [ -x "$fsck" ]; then
    checked=$("$fsck" -p "$root" 2>&1)
    r=$?
    [ $r = 0 ] || said "e2fsck $root: $r"
    if [ $r -ge 4 ]; then echo "$checked"; rescue "the disk has errors to fix by hand (e2fsck $root)"; fi
  fi
  until mount -t ext4 -o rw $root /newroot; do rescue "can't mount $root"; done
fi
# A VM's store, shared by its host (read-only): what the VM adds goes
# on the root, over it (an overlay).
if [ -n "$store" ]; then
  fs=${store%%:*} tag=${store#*:} s=/newroot/nix/.store
  o=ro; [ "$fs" = 9p ] && o=ro,trans=virtio,version=9p2000.L,cache=loose,msize=1048576
  mkdir -p $s/host $s/upper $s/work /newroot/nix/store
  until mount -t "$fs" -o $o "$tag" $s/host; do rescue "can't mount the store $store"; done
  until mount -t overlay -o lowerdir=$s/host,upperdir=$s/upper,workdir=$s/work overlay /newroot/nix/store; do rescue "can't put the store together"; done
fi
[ -x /newroot$system/init ] || rescue "no system at $system"
said "the root found"
mount --move /dev /newroot/dev
mount --move /proc /newroot/proc
mount --move /sys /newroot/sys
exec switch_root /newroot $system/init
"#;

/// `busybox`'s closure goes in for the C library; `programs` with their libraries.
pub fn build(store: &Store, modules: &str, busybox: &str, programs: &[(String, String)], extra: &[String]) -> Result<Vec<u8>> {
    let base = store.phys(modules).join("lib/modules");
    let version = std::fs::read_dir(&base)
        .with_context(|| format!("reading {}", base.display()))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .next()
        .ok_or_else(|| anyhow!("no kernel modules in {modules}"))?;
    let moddir = base.join(&version);
    // The kind's own beside the common ones: ARM's (cross::arm), or PCs'.
    let own: &[&str] = if crate::cross::arm() { ARM_MODULES } else { PC_MODULES };
    let wanted: Vec<&str> = MODULES.iter().chain(own).copied().chain(extra.iter().map(String::as_str)).collect();
    let order = module_order(&std::fs::read_to_string(moddir.join("modules.dep"))?, &wanted);

    let mut c = Cpio::default();
    for d in ["bin", "dev", "proc", "sys", "run", "lib", "lib/modules", "newroot", "nix", "nix/store"] {
        c.dir(d);
    }
    c.file("bin/busybox", 0o755, std::fs::read(store.phys(&format!("{busybox}/bin/busybox")))?);
    let mut roots = vec![busybox.to_string()];
    for (pkg, rel) in programs {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        c.file(&format!("bin/{name}"), 0o755, std::fs::read(store.phys(&format!("{pkg}/{rel}")))?);
        roots.push(pkg.clone());
    }
    // Into the closure's lib/, where they look.
    for b in store.closure(&roots)? {
        let logical = format!("{}/{b}", crate::store::STORE_DIR);
        let lib = store.phys(&logical).join("lib");
        let Ok(entries) = std::fs::read_dir(&lib) else { continue };
        let mut libs: Vec<_> = entries.flatten().filter(|e| e.file_name().to_string_lossy().contains(".so")).collect();
        libs.sort_by_key(|e| e.file_name());
        if libs.is_empty() {
            continue;
        }
        let rel = logical.trim_start_matches('/');
        c.dir(rel);
        c.dir(&format!("{rel}/lib"));
        for e in libs {
            let name = format!("{rel}/lib/{}", e.file_name().to_string_lossy());
            let ty = e.file_type()?;
            if ty.is_symlink() {
                c.symlink(&name, &std::fs::read_link(e.path())?.to_string_lossy());
            } else if ty.is_file() {
                c.file(&name, 0o755, std::fs::read(e.path())?);
            }
        }
    }
    c.file("init", 0o755, INIT.as_bytes().to_vec());
    let mut names = Vec::new();
    for rel in &order {
        let data = std::fs::read(moddir.join(rel))?;
        let data = decompress(rel, data)?;
        let name = format!("{}.ko", module_name(rel));
        c.file(&format!("lib/modules/{name}"), 0o644, data);
        names.push(name);
    }
    c.file("modules.order", 0o644, names.join("\n").into_bytes());
    let archive = c.finish();
    // About a third the size: much faster to read from a USB drive through the firmware, and more
    // versions fit on the boot partition.
    if zstd_built_in(&moddir) {
        return Ok(zstd::bulk::compress(&archive, ZSTD_LEVEL)?);
    }
    Ok(archive)
}

/// 19 takes ten times as long for a tenth less.
const ZSTD_LEVEL: i32 = 9;

/// RD_ZSTD needs zstd built in (`modules.builtin`).
fn zstd_built_in(moddir: &std::path::Path) -> bool {
    std::fs::read_to_string(moddir.join("modules.builtin")).is_ok_and(|b| b.lines().any(|l| l.ends_with("/zstd_decompress.ko")))
}

fn module_name(rel: &str) -> &str {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    file.split(".ko").next().unwrap_or(file)
}

fn decompress(rel: &str, data: Vec<u8>) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    if rel.ends_with(".xz") {
        liblzma::read::XzDecoder::new(&data[..]).read_to_end(&mut out)?;
    } else if rel.ends_with(".zst") {
        zstd::stream::read::Decoder::new(&data[..])?.read_to_end(&mut out)?;
    } else {
        return Ok(data);
    }
    Ok(out)
}

/// Each after its dependencies (modules.dep); built-in ones are absent.
fn module_order(dep: &str, wanted: &[&str]) -> Vec<String> {
    let deps: BTreeMap<&str, Vec<&str>> = dep
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim(), v.split_whitespace().collect()))
        .collect();
    let by_name: BTreeMap<String, &str> = deps.keys().map(|k| (module_name(k).replace('-', "_"), *k)).collect();
    fn add<'a>(m: &'a str, deps: &BTreeMap<&'a str, Vec<&'a str>>, seen: &mut HashSet<&'a str>, out: &mut Vec<String>) {
        if !seen.insert(m) {
            return;
        }
        for d in deps.get(m).into_iter().flatten() {
            add(d, deps, seen, out);
        }
        out.push(m.to_string());
    }
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for w in wanted {
        if let Some(m) = by_name.get(*w) {
            add(m, &deps, &mut seen, &mut out);
        }
    }
    out
}

/// newc ("070701").
#[derive(Default)]
struct Cpio {
    out: Vec<u8>,
    ino: u32,
}

impl Cpio {
    fn dir(&mut self, name: &str) {
        self.entry(name, 0o040755, &[]);
    }

    fn file(&mut self, name: &str, mode: u32, data: Vec<u8>) {
        self.entry(name, 0o100000 | mode, &data);
    }

    fn symlink(&mut self, name: &str, target: &str) {
        self.entry(name, 0o120777, target.as_bytes());
    }

    fn entry(&mut self, name: &str, mode: u32, body: &[u8]) {
        self.ino += 1;
        let nlink = if mode & 0o170000 == 0o040000 { 2 } else { 1 };
        let fields = [self.ino, mode, 0, 0, nlink, 0, body.len() as u32, 0, 0, 0, 0, name.len() as u32 + 1, 0];
        self.out.extend_from_slice(b"070701");
        for f in fields {
            self.out.extend_from_slice(format!("{f:08X}").as_bytes());
        }
        self.out.extend_from_slice(name.as_bytes());
        self.out.push(0);
        self.align();
        self.out.extend_from_slice(body);
        self.align();
    }

    fn align(&mut self) {
        while self.out.len() % 4 != 0 {
            self.out.push(0);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.entry("TRAILER!!!", 0, &[]);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_come_after_what_they_need() {
        let dep = "kernel/fs/ext4/ext4.ko.xz: kernel/fs/jbd2/jbd2.ko.xz kernel/fs/mbcache.ko.xz\nkernel/fs/jbd2/jbd2.ko.xz:\nkernel/fs/mbcache.ko.xz:\nkernel/drivers/usb/storage/usb-storage.ko.xz: kernel/drivers/scsi/scsi_mod.ko.xz\nkernel/drivers/scsi/scsi_mod.ko.xz:\nkernel/drivers/usb/storage/uas.ko.xz: kernel/drivers/usb/storage/usb-storage.ko.xz kernel/drivers/scsi/scsi_mod.ko.xz\n";
        let order = module_order(dep, &["usb_storage", "uas", "ext4", "nvme"]);
        let names: Vec<&str> = order.iter().map(|r| module_name(r)).collect();
        assert_eq!(names, ["scsi_mod", "usb-storage", "uas", "jbd2", "mbcache", "ext4"]);
    }

    /// A shell function shadows a program of the same name: `find()` once broke iso_file's `find`.
    #[test]
    fn its_functions_are_not_named_after_programs() {
        for line in INIT.lines() {
            let Some(name) = line.trim_start().split_once("() {").map(|(n, _)| n) else { continue };
            assert!(!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "{line}");
            for program in ["find", "findfs", "mount", "umount", "blkid", "insmod", "cat", "cp", "ls", "mkdir", "sleep", "sh", "echo", "printf", "cut", "dmesg", "switch_root", "cryptsetup", "mountpoint", "tail", "grep", "sed"] {
                assert_ne!(name, program, "the initrd's function {name}() takes the place of busybox's {program}");
            }
        }
        assert!(INIT.contains("wait_disk() {") && !INIT.contains("\nfind() {"));
    }

    /// iso_file with blkid and mount faked; with the old `find()` this hung.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_iso_as_a_file_on_a_drive() {
        use std::os::unix::fs::PermissionsExt;
        let t = std::env::temp_dir().join(format!("nami-initrd-iso-file-{}", std::process::id()));
        let bin = t.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = |name: &str, body: &str| {
            std::fs::write(bin.join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        script("blkid", "echo '/dev/vda2: UUID=\"x\" TYPE=\"ext4\"'; echo '/dev/vdb1: LABEL=\"Ventoy\" TYPE=\"exfat\"'");
        // The drive holds the ISO one folder down; the loop mount is namiOS's ISO.
        script("mount", "for a; do w=$a; done; mkdir -p \"$w\"; case $2 in *loop*) mkdir -p \"$w/nami\" && echo namios-test > \"$w/nami/id\" ;; *) mkdir -p \"$w/isos\" && : > \"$w/isos/namiOS.iso\" ;; esac");
        script("umount", "exit 0");
        let start = INIT.find("rescue() {").unwrap();
        let end = INIT.find("if [ -n \"$live\" ]; then").unwrap();
        let functions = INIT[start..end].replace("/run/live", &t.join("live").to_string_lossy());
        let out = std::process::Command::new("timeout")
            .args(["20", "sh", "-c"])
            .arg(format!("live=LABEL=namios-test\n{functions}\niso_file && cat {}/live/medium", t.display()))
            .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
            .output()
            .unwrap();
        std::fs::remove_dir_all(&t).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "/dev/vdb1", "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// The root mounted is the one just unlocked, even if a USB stick has the same label; the
    /// rescue shell asks for the password again.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_encrypted_root_is_the_one_unlocked() {
        use std::os::unix::fs::PermissionsExt;
        let t = std::env::temp_dir().join(format!("nami-initrd-luks-{}", std::process::id()));
        let bin = t.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = |name: &str, body: &str| {
            std::fs::write(bin.join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        script("findfs", "case $1 in UUID=luks) echo /dev/nvme0n1p2;; *) echo /dev/sdz1;; esac");
        script("cryptsetup", "case \"$*\" in *--test-passphrase*) echo asked >&2; exit 2;; esac; exit 0");
        script("mount", "echo \"mounted $*\"");
        script("mkdir", "exit 0");
        script("sh", "echo 'a shell'");
        let start = INIT.find("rescue() {").unwrap();
        let end = INIT.find("if [ -n \"$live\" ]; then").unwrap();
        let luks = &INIT[INIT.find("# An encrypted disk").unwrap()..INIT.find("# A VM's store").unwrap()];
        let run = |cmdline: &str, then: &str| {
            let out = std::process::Command::new("timeout")
                .args(["20", "/bin/sh", "-c"])
                .arg(format!("{cmdline}\n{}\n{luks}\n{then}", &INIT[start..end]))
                .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
        };
        let out = run("want=UUID=root luks=UUID=luks unlocked= anyone=", "");
        assert!(out.contains("mounted -t ext4 -o rw /dev/mapper/root /newroot") && !out.contains("sdz1"), "{out}");
        let out = run("want=UUID=root luks=UUID=luks unlocked= anyone=", "rescue 'no system at /x'");
        assert!(out.contains("asked") && !out.contains("a shell"), "{out}");
        let out = run("want=UUID=root luks=UUID=luks unlocked= anyone=1", "rescue 'no system at /x'");
        assert!(out.contains("a shell"), "{out}");
        let out = run("want=UUID=root luks= unlocked= anyone=", "rescue 'no system at /x'");
        assert!(out.contains("mounted -t ext4 -o rw /dev/sdz1 /newroot") && out.contains("a shell") && !out.contains("asked"), "{out}");
        // The root checked before it's mounted: repaired (1) goes on; what needs someone (4), the shell first.
        let fsck = |code: u8| {
            script("e2fsck", &format!("echo \"checked $*\"; exit {code}"));
            run(&format!("said() {{ echo \"said: $1\"; }}; fsck={}/e2fsck want=UUID=root luks= unlocked= anyone=", bin.display()), "")
        };
        let out = fsck(1);
        assert!(out.contains("said: e2fsck /dev/sdz1: 1") && out.contains("mounted -t ext4 -o rw /dev/sdz1 /newroot") && !out.contains("a shell"), "{out}");
        let out = fsck(4);
        assert!(out.contains("checked -p /dev/sdz1") && out.contains("errors to fix by hand") && out.contains("a shell"), "{out}");
        assert!(out.find("a shell").unwrap() < out.find("mounted -t ext4").unwrap(), "{out}");
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn compressed_where_the_kernel_opens_it() {
        let dir = std::env::temp_dir().join(format!("nami-initrd-zstd-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!zstd_built_in(&dir));
        std::fs::write(dir.join("modules.builtin"), "kernel/lib/zlib_inflate/zlib_inflate.ko\nkernel/crypto/zstd.ko\n").unwrap();
        assert!(!zstd_built_in(&dir));
        std::fs::write(dir.join("modules.builtin"), "kernel/crypto/zstd.ko\nkernel/lib/zstd/zstd_decompress.ko\n").unwrap();
        assert!(zstd_built_in(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cpio_lists() {
        let mut c = Cpio::default();
        c.dir("bin");
        c.file("bin/x", 0o755, b"hello".to_vec());
        c.symlink("bin/y", "x");
        let data = c.finish();
        let dir = std::env::temp_dir().join(format!("nami-cpio-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.cpio"), &data).unwrap();
        let out = std::process::Command::new("cpio").args(["-it", "-F"]).arg(dir.join("a.cpio")).output();
        std::fs::remove_dir_all(&dir).unwrap();
        if let Ok(out) = out {
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(text.contains("bin/x") && text.contains("bin/y"), "{text}");
        }
    }
}
