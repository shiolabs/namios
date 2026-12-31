//! `nami install-to <disk>`: copies the running system onto a disk and makes the firmware
//! boot it. Optionally LUKS2-encrypted, or next to Windows (windows.rs). Root.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, ensure, Context, Result};

use super::windows;

/// sudo's PATH may not have them.
const SW: &str = "/run/current-system/sw";
pub(super) const MIB: u64 = 1 << 20;
pub(super) const ESP_SIZE: u64 = 1024 * MIB;
const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

pub(super) fn tool(name: &str) -> Command {
    let mut c = Command::new(format!("{SW}/bin/{name}"));
    c.env("PATH", format!("{SW}/bin:{SW}/sbin"));
    c
}

pub(super) fn run(cmd: Command, what: &str) -> Result<String> {
    run_with(cmd, what, None)
}

/// `input` goes on stdin: passwords are never arguments.
pub(super) fn run_with(mut cmd: Command, what: &str, input: Option<&str>) -> Result<String> {
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("running {what}"))?;
    if let Some(i) = input {
        child.stdin.take().unwrap().write_all(i.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "{what} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn sys_read(dir: &Path, f: &str) -> String {
    std::fs::read_to_string(dir.join(f)).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// From the ISO: the ISO's disk (live.rs).
fn root_disk() -> Result<String> {
    if super::live::is_live(Path::new("/")) {
        // Not knowing it would offer the USB drive it runs from as a disk to erase.
        return super::live::medium_disk(Path::new("/")).ok_or_else(|| anyhow!("can't tell which drive namiOS started from; start it from the USB drive again"));
    }
    let mounts = std::fs::read_to_string("/proc/mounts")?;
    let dev = mounts
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|f| f.len() > 1 && f[1] == "/")
        .map(|f| f[0].to_string())
        .ok_or_else(|| anyhow!("can't tell which disk this computer runs from"))?;
    let real = std::fs::canonicalize(&dev)?;
    let part = real.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let disk = std::fs::canonicalize(format!("/sys/class/block/{part}/.."))?;
    Ok(disk.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

struct Disk {
    name: String,
    bytes: u64,
    model: String,
}

impl Disk {
    fn describe(&self) -> String {
        let model = if self.model.is_empty() { "a disk".to_string() } else { self.model.clone() };
        format!("/dev/{} ({model}, {:.0} GB)", self.name, self.bytes as f64 / 1e9)
    }
}

/// A disk one could install on: not a loop, RAM, CD, floppy, network (nbd) or mapped one, nor
/// an SD card's or eMMC's boot and replay areas (mmcblk0boot0, mmcblk0rpmb).
fn installable(name: &str) -> bool {
    let mmc_part = name.starts_with("mmcblk") && (name.contains("boot") || name.contains("rpmb"));
    !mmc_part && !["loop", "ram", "zram", "sr", "fd", "dm-", "md", "nbd"].iter().any(|p| name.starts_with(p))
}

/// A Mac with Apple's own processor, from its device tree's `compatible`.
fn apple_silicon(compatible: &[u8]) -> bool {
    compatible.split(|b| *b == 0).any(|c| c == b"apple,arm-platform")
}

/// Such a Mac's internal disk: macOS, its recovery and what the Mac starts with are on it, and
/// without them it starts again only from another Mac (DFU). `device`: the disk in /sys, resolved.
fn macs_own(compatible: &[u8], device: &Path) -> bool {
    apple_silicon(compatible) && !device.to_string_lossy().contains("/usb")
}

fn is_macs_own(name: &str) -> bool {
    let compatible = std::fs::read("/proc/device-tree/compatible").unwrap_or_default();
    std::fs::canonicalize(Path::new("/sys/block").join(name)).is_ok_and(|p| macs_own(&compatible, &p))
}

/// Whole disks, not the running one, CD drives, RAM disks or a Mac's internal one.
fn candidates() -> Result<Vec<Disk>> {
    let running = root_disk()?;
    let mut out = Vec::new();
    for e in std::fs::read_dir("/sys/block")?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == running || !installable(&name) || is_macs_own(&name) {
            continue;
        }
        let dir = e.path();
        let bytes = sys_read(&dir, "size").parse::<u64>().unwrap_or(0) * 512;
        if bytes == 0 {
            continue;
        }
        let model = format!("{} {}", sys_read(&dir, "device/vendor"), sys_read(&dir, "device/model")).trim().to_string();
        out.push(Disk { name, bytes, model });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Root on a removable disk, so `install-to` is worth offering.
pub fn from_stick() -> bool {
    if !crate::nami_os::here() {
        return false;
    }
    let Ok(disk) = root_disk() else { return false };
    let dir = Path::new("/sys/block").join(&disk);
    let usb = std::fs::canonicalize(&dir).is_ok_and(|p| p.to_string_lossy().contains("/usb"));
    usb || sys_read(&dir, "removable") == "1"
}

/// Windows detection is lsblk's guess without root; installing checks properly.
pub fn list_json() -> Result<()> {
    let need = needs(used_bytes()?);
    let mut disks = Vec::new();
    for d in candidates()? {
        let out = tool("lsblk").args(["-J", "-b", "-o", "FSTYPE,PARTTYPE,PTTYPE"]).arg(format!("/dev/{}", d.name)).output();
        let parts: serde_json::Value = out.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default();
        let devs: Vec<&serde_json::Value> = parts["blockdevices"].as_array().into_iter().flatten().flat_map(|b| std::iter::once(b).chain(b["children"].as_array().into_iter().flatten())).collect();
        let fs = |want: &str| devs.iter().any(|p| p["fstype"].as_str().is_some_and(|f| f.eq_ignore_ascii_case(want)));
        let gpt = devs.iter().any(|p| p["pttype"].as_str() == Some("gpt"));
        let windows = if !(fs("ntfs") || fs("BitLocker")) { "none" } else if gpt { "windows" } else { "old" };
        let mut disk = serde_json::json!({ "device": format!("/dev/{}", d.name), "model": d.model, "bytes": d.bytes, "windows": windows, "fits": d.bytes >= need });
        // As root: room next to Windows, read-only.
        if windows == "windows" && unsafe { libc::geteuid() } == 0 {
            disk["next_to_windows"] = match windows::find(Path::new(&format!("/dev/{}", d.name))) {
                Ok(windows::Found::Windows(w)) => match windows::room(&w, need) {
                    Ok((most, default)) => serde_json::json!({ "most": most, "default": default, "windows": w.c.size }),
                    Err(e) => serde_json::json!({ "problem": format!("{e:#}") }),
                },
                Ok(_) => serde_json::json!({ "problem": "Windows' boot manager isn't on this disk's EFI partition." }),
                Err(e) => serde_json::json!({ "problem": format!("{e:#}") }),
            };
        }
        disks.push(disk);
    }
    println!("{}", serde_json::json!({ "needs": need, "disks": disks }));
    Ok(())
}

fn partitions(disk: &str) -> Result<Vec<(u32, PathBuf)>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(format!("/sys/block/{disk}"))?.flatten() {
        let n = sys_read(&e.path(), "partition");
        if let Ok(n) = n.parse() {
            out.push((n, PathBuf::from("/dev").join(e.file_name())));
        }
    }
    out.sort();
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Choice {
    Ask,
    /// --next-to-windows
    NextToWindows,
    /// --whole-disk
    WholeDisk,
}

/// Used space, a quarter more and 4 GiB to work in.
fn needs(used: u64) -> u64 {
    ESP_SIZE + used + used / 4 + 4096 * MIB
}

/// `--person-stdin`, `--seed` (a drop-in, live.rs).
#[derive(Default)]
pub struct FirstStart {
    pub person: bool,
    pub seed: Option<PathBuf>,
}

pub fn install(disk: Option<&Path>, yes: bool, encrypt: bool, choice: Choice, size: Option<&str>, password_stdin: bool, first: &FirstStart) -> Result<()> {
    ensure!(crate::nami_os::here(), "nami install-to puts a computer nami usb made onto a disk; start the computer from the USB drive first");
    let (said, size) = (size, size.map(windows::parse_size).transpose()?);
    let json = super::JSON.load(std::sync::atomic::Ordering::Relaxed);
    if unsafe { libc::geteuid() } != 0 {
        // sudo asks in a terminal; without one (nami-gui), pkexec asks in a window.
        let me = std::env::current_exe()?;
        let tty = crate::errors::may_ask();
        if crate::errors::noninteractive() {
            return Err(crate::errors::coded_hint(crate::errors::Code::NeedsAdmin, "installing takes root, and NAMI_NONINTERACTIVE is set: nothing may ask for a password", "Run it as root: sudo nami install-to ... --yes"));
        }
        let mut c = Command::new(if tty { "/run/wrappers/bin/sudo" } else { "/run/wrappers/bin/pkexec" });
        c.arg(me).arg("install-to");
        if let Some(d) = disk {
            c.arg(d);
        }
        for (on, flag) in [(yes, "--yes"), (encrypt, "--encrypt"), (choice == Choice::NextToWindows, "--next-to-windows"), (choice == Choice::WholeDisk, "--whole-disk"), (json, "--json"), (password_stdin, "--password-stdin"), (first.person, "--person-stdin")] {
            if on {
                c.arg(flag);
            }
        }
        if let Some(s) = &first.seed {
            c.arg("--seed").arg(std::fs::canonicalize(s)?);
        }
        if let Some(s) = said {
            c.arg("--size").arg(s);
        }
        let status = c.status()?;
        ensure!(status.success(), "installing didn't finish");
        return Ok(());
    }
        // Read and hashed before anything changes.
    let (person, typed_disk_password) = if first.person {
        let (p, pw) = person_from_stdin()?;
        (Some(p), pw)
    } else {
        (None, None)
    };
    if let Some(s) = &first.seed {
        ensure!(super::seed::Seed::read(s).has_system() || !super::drop_in::logins(s).is_empty(), "--seed {}: no system.nami, source or user.nami in it", s.display());
    }
    let disks = candidates()?;
    let used = used_bytes()?;
    let disk = match disk {
        Some(d) => {
            let real = std::fs::canonicalize(d).with_context(|| format!("{} doesn't exist", d.display()))?;
            let name = real.file_name().unwrap_or_default().to_string_lossy().into_owned();
            ensure!(!Path::new(&format!("/sys/class/block/{name}/partition")).exists(), "{} is a partition; give the whole disk (like /dev/nvme0n1, not /dev/nvme0n1p1)", d.display());
            ensure!(name != root_disk()?, "{} is the disk this computer is running from", d.display());
            ensure!(!is_macs_own(&name), "{} is this Mac's internal disk: macOS and what the Mac starts with are on it, and namiOS can't be installed beside them yet. Install onto an external drive. Nothing was changed.", d.display());
            disks.into_iter().find(|x| x.name == name).ok_or_else(|| anyhow!("{}: not a disk nami can install onto", d.display()))?
        }
        None => {
            if disks.is_empty() {
                return Err(anyhow!("no disk to install onto (the USB drive itself doesn't count)"));
            }
            let p = crate::style::out();
            println!("{}", p.bold("Disks it can go on"));
            for d in &disks {
                println!("  {}", d.describe());
            }
            println!("\n{}", p.line(&format!("hint: say which: `nami install-to /dev/{}`", disks[0].name)));
            return Ok(());
        }
    };
    // A stopped install leaves its disk mounted here.
    let target = PathBuf::from("/run/nami-install");
    let _ = run({ let mut c = tool("umount"); c.arg("-R").arg(&target); c }, "umount");
    let mounts = std::fs::read_to_string("/proc/mounts")?;
    let swaps = std::fs::read_to_string("/proc/swaps").unwrap_or_default();
    let busy = in_use(&disk.name, Path::new("/sys/block"), &mounts, &swaps);
    ensure!(busy.is_empty(), "{} is in use ({}): stop using it first; nothing was changed", disk.describe(), busy.join(", "));
    let dev = PathBuf::from("/dev").join(&disk.name);
    let need = needs(used);
    let ask = |q: &str| -> Result<String> {
        ensure!(crate::errors::may_ask(), "{q}: run in a terminal to answer, or say it with flags (nami install-to --help)");
        eprint!("{q} ");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        Ok(line.trim().to_string())
    };

    let windows = match (windows::find(&dev)?, choice) {
        (windows::Found::Nothing, Choice::NextToWindows) => bail!("{}: Windows isn't on it (no EFI partition there has Windows' boot manager)", disk.describe()),
        (windows::Found::Nothing, _) | (_, Choice::WholeDisk) => None,
        (windows::Found::Old, Choice::NextToWindows) => bail!("{}: Windows is on it the old way (an MBR disk, started by BIOS): nami installs next to Windows on GPT disks started by UEFI only, as Windows 11 has them. Install onto another disk, or erase this one, Windows too (--whole-disk). Nothing was changed.", disk.describe()),
        (windows::Found::Old, Choice::Ask) => {
            ensure!(!yes, "Windows (or its files) is on {}: say --whole-disk to erase it (keeping it works on GPT disks only, and this one is MBR)", disk.describe());
            eprintln!("Windows (or its files) is on {}, the old way (MBR): nami can't install next to it there, only erase the whole disk.", disk.describe());
            None
        }
        (windows::Found::Windows(w), Choice::NextToWindows) => Some(w),
        (windows::Found::Windows(w), Choice::Ask) => {
            eprintln!("Windows is on {}: C: is {}.", disk.describe(), windows::gb(w.c.size));
            ensure!(!yes, "Windows is on {}: say --next-to-windows to keep it (and --size for this computer's share, like 120G), or --whole-disk to erase it", disk.describe());
            loop {
                match ask("keep Windows and install next to it (1), or erase the whole disk, Windows too (2)? 1 or 2:")?.as_str() {
                    "1" => break Some(w),
                    "2" => break None,
                    _ => {}
                }
            }
        }
    };
    let plan = match &windows {
        Some(w) => Some(windows::plan(w, need, size, !yes)?),
        None => {
            ensure!(disk.bytes >= need, "{} is too small: this computer uses {:.1} GB", disk.describe(), used as f64 / 1e9);
            None
        }
    };
    if !yes {
        let what = match (&windows, &plan) {
            (Some(w), Some(p)) => format!("{}. Back up what matters first. Type yes to go on:", p.describe(w)),
            _ => format!("everything on {} will be erased, and this computer put on it. Type yes to go on:", disk.describe()),
        };
        ensure!(ask(&what)? == "yes", "nothing was changed");
    }
    // Asked unless given (--encrypt) or not askable (--yes).
    let part = if windows.is_some() { "this computer's part of the disk" } else { "the disk" };
    let encrypt = encrypt || password_stdin || typed_disk_password.is_some() || (!yes && ask(&format!("encrypt {part}? Then the computer asks for its password every time it starts (yes or no):"))? == "yes");
    let password = if let Some(pw) = typed_disk_password {
        ensure!(pw.chars().count() >= 8, "--person-stdin: the disk's password is at least 8 characters");
        Some(pw)
    } else if password_stdin {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        let pw = line.trim_end_matches(['\n', '\r']).to_string();
        ensure!(pw.len() >= 8, "--password-stdin: the disk's password is at least 8 characters");
        Some(pw)
    } else if encrypt {
        Some(disk_password()?)
    } else {
        None
    };

    let (boot, root) = match (&windows, &plan) {
        (Some(w), Some(p)) => {
            super::report("partition", None, "");
            let (b, r) = windows::make_room(&dev, w, p)?;
            crate::log::step("Formatting");
            run({ let mut c = tool("mkfs.vfat"); c.args(["-F", "32", "-n", "BOOT"]).arg(&b.dev); c }, "mkfs.vfat")?;
            (Boot::NextToWindows { boot: b.dev, esp: w.esp.clone(), disk: dev.clone() }, r.dev)
        }
        _ => {
            let (esp, root) = whole_disk(&disk, &dev)?;
            (Boot::Own(esp), root)
        }
    };
    let uuid = super::image::new_uuid()?;
    let mut disk_args = format!("tray.root=UUID={uuid}");
    let fs = match &password {
        Some(pw) => {
            crate::log::step("Encrypting");
            super::report("encrypt", None, "");
            let luks = super::image::new_uuid()?;
            let _ = run({ let mut c = tool("cryptsetup"); c.args(["close", MAPPED]); c }, "cryptsetup close");
            run_with({ let mut c = tool("cryptsetup"); c.args(["luksFormat", "--type", "luks2", "--batch-mode", "--uuid", &luks, "--key-file=-"]).arg(&root); c }, "cryptsetup luksFormat", Some(pw))?;
            run_with({ let mut c = tool("cryptsetup"); c.args(["open", "--key-file=-"]).arg(&root).arg(MAPPED); c }, "cryptsetup open", Some(pw))?;
            // By mapper name, never by file system UUID, which another disk could carry too.
            disk_args = format!("tray.root=/dev/mapper/root tray.luks=UUID={luks}");
            PathBuf::from("/dev/mapper").join(MAPPED)
        }
        None => root.clone(),
    };
    let result = (|| {
        run({ let mut c = tool("mkfs.ext4"); c.args(["-q", "-F", "-L", "root", "-U", &uuid]).arg(&fs); c }, "mkfs.ext4")?;
        std::fs::create_dir_all(&target)?;
        run({ let mut c = tool("mount"); c.arg(&fs).arg(&target); c }, "mount")?;
        let result = copy(&target, &boot, &disk_args).and_then(|_| first_start(&target, person.as_ref(), first.seed.as_deref()));
        // Drivers Linux doesn't have, for this computer's cards (NVIDIA's, Broadcom's Wi-Fi):
        // in its file, for its first start to add.
        if result.is_ok() {
            match super::drivers::at_install(&target) {
                Ok(found) => {
                    for d in found {
                        super::report("driver", None, &d.package);
                        eprintln!("{}", crate::style::err().line(&format!("✓ {} · in its system.nami", super::drivers::said(&d))));
                    }
                }
                Err(e) => eprintln!("{}", crate::style::err().line(&format!("note: this computer's drivers weren't added ({e:#}): an update offers them"))),
            }
        }
        let _ = run({ let mut c = tool("umount"); c.arg("-R").arg(&target); c }, "umount");
        result
    })();
    if password.is_some() {
        let _ = run({ let mut c = tool("cryptsetup"); c.args(["close", MAPPED]); c }, "cryptsetup close");
    }
    result?;
    let locked = if password.is_some() { " It asks for the disk's password as it starts." } else { "" };
    super::report("done", None, if windows.is_some() { "next-to-windows" } else { "whole-disk" });
    if windows.is_some() {
        crate::log::settle();
        eprintln!("{}", crate::style::err().line(&format!("✓ This computer is on {} now, next to Windows · restart it", disk.describe())));
        eprintln!("{}", crate::style::err().dim(&format!("  A menu lets you pick it (it starts by itself) or Windows. The USB drive can come out once it has.{locked}")));
    } else {
        crate::log::settle();
        eprintln!("{}", crate::style::err().line(&format!("✓ {} is this computer now · restart it", disk.describe())));
        eprintln!("{}", crate::style::err().dim(&format!("  It starts from the disk. The USB drive can come out once it has.{locked}")));
    }
    Ok(())
}

/// What holds disk `name`: its partitions mounted or swapped on, or taken by LVM, RAID or
/// encryption (their holders in /sys/block), which erasing it would pull from under them.
fn in_use(name: &str, sys_block: &Path, mounts: &str, swaps: &str) -> Vec<String> {
    let ours = |dev: &str| dev.strip_prefix("/dev/").is_some_and(|d| d.starts_with(name));
    let mut out: Vec<String> = mounts.lines().filter_map(|l| l.split_whitespace().next()).filter(|d| ours(d)).map(|d| format!("{d} mounted")).collect();
    out.extend(swaps.lines().skip(1).filter_map(|l| l.split_whitespace().next()).filter(|d| ours(d)).map(|d| format!("{d} is swap")));
    let dir = sys_block.join(name);
    let parts = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(name)).map(|e| e.path());
    for d in std::iter::once(dir.clone()).chain(parts) {
        for h in std::fs::read_dir(d.join("holders")).into_iter().flatten().flatten() {
            let holder = h.file_name().to_string_lossy().into_owned();
            let what = std::fs::read_to_string(sys_block.join(&holder).join("dm/name")).map(|n| n.trim().to_string()).unwrap_or(holder);
            out.push(format!("{what} uses /dev/{}", d.file_name().unwrap_or_default().to_string_lossy()));
        }
    }
    out
}

enum Boot {
    Own(PathBuf),
    /// Kernels on nami's boot partition; systemd-boot on Windows' EFI partition.
    NextToWindows { boot: PathBuf, esp: windows::Part, disk: PathBuf },
}

fn whole_disk(disk: &Disk, dev: &Path) -> Result<(PathBuf, PathBuf)> {
    crate::log::step(&format!("Partitioning {}", disk.describe()));
    super::report("partition", None, "");
    // A disk something still holds can't be wiped: said, nothing more done to it.
    run({ let mut c = tool("wipefs"); c.arg("-a").arg(&dev); c }, "wipefs").with_context(|| format!("{} is in use", disk.describe()))?;
    let mut c = tool("sfdisk");
    c.args(["-q", "--wipe", "always", "--wipe-partitions", "always"]).arg(&dev).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = c.spawn().context("running sfdisk")?;
    child.stdin.take().unwrap().write_all(format!("label: gpt\nsize={}, type={ESP_TYPE}, name=ESP\ntype={}, name=root\n", ESP_SIZE / 512, crate::cross::root_partition_type()).as_bytes())?;
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "sfdisk failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    let _ = run({ let mut c = tool("udevadm"); c.arg("settle"); c }, "udevadm");
    let mut parts = Vec::new();
    for _ in 0..50 {
        parts = partitions(&disk.name)?;
        if new_table(&parts, Path::new("/sys/class/block")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    // Never the old table's partitions, which the kernel may still show.
    ensure!(new_table(&parts, Path::new("/sys/class/block")), "{}: the new partitions didn't show up; nothing was copied", dev.display());
    let (esp, root) = (parts[0].1.clone(), parts[1].1.clone());
    crate::log::step("Formatting");
    run({ let mut c = tool("mkfs.vfat"); c.args(["-F", "32", "-n", "ESP"]).arg(&esp); c }, "mkfs.vfat")?;
    Ok((esp, root))
}

/// The partitions are sfdisk's new ones: two, the first the boot partition's size.
fn new_table(parts: &[(u32, PathBuf)], sys_class_block: &Path) -> bool {
    let sectors = |p: &Path| p.file_name().and_then(|n| std::fs::read_to_string(sys_class_block.join(n).join("size")).ok()).and_then(|s| s.trim().parse::<u64>().ok());
    parts.len() == 2 && parts.iter().all(|(_, p)| p.exists()) && sectors(&parts[0].1) == Some(ESP_SIZE / 512)
}

/// Mapper name while it's filled.
const MAPPED: &str = "nami-install";

/// Asked twice, or NAMI_DISK_PASSWORD (scripts).
fn disk_password() -> Result<String> {
    if let Ok(pw) = std::env::var("NAMI_DISK_PASSWORD") {
        ensure!(!pw.is_empty(), "NAMI_DISK_PASSWORD is empty");
        return Ok(pw);
    }
    ensure!(crate::errors::may_ask(), "an encrypted disk needs a password: run in a terminal, or set NAMI_DISK_PASSWORD");
    loop {
        let a = super::read_hidden("the disk's password (asked at every start; there's no way in without it): ")?;
        if a.len() < 8 {
            eprintln!("at least 8 characters");
            continue;
        }
        if super::read_hidden("again: ")? == a {
            return Ok(a);
        }
        eprintln!("they don't match; again");
    }
}

/// Bytes; from the ISO, its root unpacked.
fn used_bytes() -> Result<u64> {
    if let Some(n) = super::live::root_size(Path::new("/")).filter(|_| super::live::is_live(Path::new("/"))) {
        return Ok(n);
    }
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let path = std::ffi::CString::new("/")?;
    ensure!(unsafe { libc::statvfs(path.as_ptr(), &mut s) } == 0, "can't read the root's size");
    Ok((s.f_blocks - s.f_bfree) as u64 * s.f_frsize as u64)
}

/// Boot entries name the new disk (`disk_args`: tray.root=, and tray.luks= if encrypted).
fn copy(target: &Path, boot_to: &Boot, disk_args: &str) -> Result<()> {
    // nami's lock: an apply meanwhile could copy a boot entry without its system.
    let lock = std::fs::File::create(crate::layout::lock(&crate::migrate::var_dir(Path::new("/")))).context("opening nami's lock")?;
    if lock.try_lock().is_err() {
        crate::log::step("Waiting for nami to finish what it's doing (an apply)");
        lock.lock().context("locking nami")?;
    }
    crate::log::step("Copying this computer onto it · a few minutes");
    // From the ISO: its root as built, not the session's changes.
    let live = super::live::is_live(Path::new("/"));
    let from = if live { super::live::lower(Path::new("/")) } else { PathBuf::from("/") };
    // -x skips /boot, /proc, /run. machine-id is made on first start.
    let mut c = tool("rsync");
    c.args(["-aHAXx", "--numeric-ids", "--info=progress2", "--no-inc-recursive"]);
    for ex in ["/etc/machine-id", "/var/lib/systemd/random-seed", "/etc/ssh/ssh_host_*", "/var/log/journal/*", "/tmp/*", "/var/tmp/*", "/lost+found"].into_iter().chain(live.then_some("/boot/*")) {
        c.arg(format!("--exclude={ex}"));
    }
    c.arg(format!("{}/", from.display())).arg(target);
    super::report("copy", Some(0), "");
    let status = if super::JSON.load(std::sync::atomic::Ordering::Relaxed) {
        // --info=progress2 lines end with \r and contain "43%".
        let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).spawn().context("running rsync")?;
        let mut out = child.stdout.take().unwrap();
        let (mut buf, mut line, mut last) = ([0u8; 4096], Vec::new(), None);
        loop {
            let n = std::io::Read::read(&mut out, &mut buf)?;
            if n == 0 {
                break;
            }
            for &b in &buf[..n] {
                if b == b'\r' || b == b'\n' {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    let pct = text.split_whitespace().find_map(|w| w.strip_suffix('%')?.parse::<u64>().ok());
                    if pct.is_some() && pct != last {
                        super::report("copy", pct, "");
                        last = pct;
                    }
                    line.clear();
                } else {
                    line.push(b);
                }
            }
        }
        child.wait()?
    } else {
        c.stdin(Stdio::null()).status().context("running rsync")?
    };
    // 24: files vanished during the copy (logs); the rest is there.
    ensure!(status.success() || status.code() == Some(24), "copying failed");

    let boot = target.join("boot");
    std::fs::create_dir_all(&boot)?;
    let part = match boot_to {
        Boot::Own(esp) => esp,
        Boot::NextToWindows { boot, .. } => boot,
    };
    run({ let mut c = tool("mount"); c.args(["-t", "vfat", "-o", "umask=0077"]).arg(part).arg(&boot); c }, "mount")?;
    let status = tool("cp").args(["-r", "--no-preserve=mode,ownership"]).arg(from.join("boot/.")).arg(&boot).status()?;
    ensure!(status.success(), "copying the boot partition failed");
    if let Boot::NextToWindows { esp, disk, .. } = boot_to {
        // systemd-boot is on Windows' EFI partition (/efi).
        let efi = target.join("efi");
        std::fs::create_dir_all(&efi)?;
        run({ let mut c = tool("mount"); c.args(["-t", "vfat", "-o", "umask=0077"]).arg(&esp.dev).arg(&efi); c }, "mount")?;
        windows::boot_menu(&efi, &from.join("boot"), disk, esp)?;
        crate::store::remove_tree(&boot.join("EFI"))?;
        let _ = std::fs::remove_file(boot.join("loader/loader.conf"));
    }
    let entries = boot.join("loader/entries");
    for e in std::fs::read_dir(&entries)?.flatten() {
        let text = std::fs::read_to_string(e.path())?;
        let fixed: String = text
            .lines()
            .map(|l| match l.strip_prefix("options ") {
                Some(opts) => {
                    let mut o: Vec<String> = opts.split_whitespace().filter(|a| !a.starts_with("tray.root=") && !a.starts_with("tray.luks=")).map(String::from).collect();
                    o.insert(1.min(o.len()), disk_args.to_string());
                    format!("options {}\n", o.join(" "))
                }
                None => format!("{l}\n"),
            })
            .collect();
        crate::store::write_atomic(&e.path(), fixed.as_bytes())?;
    }
    // An ARM laptop started from the ISO's entry with its device tree keeps starting with it.
    if crate::cross::arm() {
        laptop_tree(&boot)?;
    }
    own_secure_boot_key(target)?;
    let _ = run({ let mut c = tool("sync"); c.arg("-f").arg(&boot); c }, "sync");
    // First firmware entry, with the USB's loader (shim or systemd-boot) at the fallback path.
    // Next to Windows, windows::boot_menu does this.
    if let Boot::Own(esp) = boot_to
        && let Err(e) = disk_of(esp).and_then(|(disk, n)| boot_entry(&disk, &n, &format!("\\{}", crate::cross::fallback_loader().replace('/', "\\")))) {
            let _ = writeln!(std::io::stderr(), "{}", crate::style::err().line(&format!("note: the firmware's boot menu wasn't changed ({e}): the disk still starts from its default path")));
        }
    Ok(())
}

/// The device tree this live session started with (devicetree.rs), for the installed entries.
fn laptop_tree(boot: &Path) -> Result<()> {
    let kernel = std::fs::canonicalize("/run/current-system/kernel")?;
    let Some(rel) = kernel.parent().and_then(super::devicetree::running) else { return Ok(()) };
    crate::store::write_atomic(&boot.join(super::devicetree::FILE), format!("{rel}\n").as_bytes())?;
    for e in std::fs::read_dir(boot.join("loader/entries"))?.flatten() {
        let text = std::fs::read_to_string(e.path())?;
        let generation = text.lines().find_map(|l| l.strip_prefix(&format!("linux /{}/", super::image::BOOT_DIR))?.strip_suffix("/kernel")?.parse::<u64>().ok());
        if let Some(g) = generation.filter(|_| !text.contains("\ndevicetree "))
            && let Some(line) = super::devicetree::entry_line(boot, g, &kernel)? {
                crate::store::write_atomic(&e.path(), (text + &line).as_bytes())?;
            }
    }
    Ok(())
}

/// The installed computer's own Secure Boot key, made now: the firmware asks to learn it once,
/// at the restart the installer describes, not again after its first update.
fn own_secure_boot_key(target: &Path) -> Result<()> {
    let sw = Path::new("/run/current-system/sw/bin");
    let (sbsign, openssl) = (sw.join("sbsign"), sw.join("openssl"));
    if !sbsign.exists() || !openssl.exists() {
        return Ok(());
    }
    let os_dir = super::system::os_dir(target);
    let phys = |link: &Path| std::fs::read_link(link).ok().map(|p| target.join(p.to_string_lossy().trim_start_matches('/')));
    let gens = super::system::generations(target);
    let Some(newest) = gens.last() else { return Ok(()) };
    let Some(efi) = phys(&os_dir.join(format!("system-{newest}/systemd"))).map(|s| s.join("lib/systemd/boot/efi")) else { return Ok(()) };
    let Some(systemd_boot) = ["systemd-bootx64.efi", "systemd-bootaa64.efi"].iter().map(|f| efi.join(f)).find(|f| f.is_file()) else { return Ok(()) };
    let esp = target.join("boot");
    let kernels: Vec<(PathBuf, PathBuf)> = gens.iter().filter_map(|g| Some((super::image::kernel_on(&esp, *g), phys(&os_dir.join(format!("system-{g}/kernel")))?))).collect();
    let host = std::fs::read_to_string(target.join("etc/hostname")).map(|h| h.trim().to_string()).ok().filter(|h| !h.is_empty()).unwrap_or_else(|| "nami".into());
    super::secureboot::own_key(target, &[esp, target.join("efi")], &systemd_boot, &kernels, &host, &openssl, &sbsign)?;
    Ok(())
}

/// In `--person-stdin`'s JSON, never kept.
pub const DISK_PASSWORD: &str = "disk-password";

/// `nami first-person`'s JSON, hashed at once; `DISK_PASSWORD` is taken out.
fn person_from_stdin() -> Result<(serde_json::Value, Option<String>)> {
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)?;
    person_of(&text)
}

fn person_of(text: &str) -> Result<(serde_json::Value, Option<String>)> {
    let mut raw: serde_json::Value = serde_json::from_str(text).map_err(|e| anyhow!("--person-stdin: {e}"))?;
    let disk = raw.as_object_mut().and_then(|o| o.remove(DISK_PASSWORD)).and_then(|v| v.as_str().map(String::from)).filter(|p| !p.is_empty());
    let p: super::FirstPerson = serde_json::from_value(raw).map_err(|e| anyhow!("--person-stdin: {e}"))?;
    ensure!(!p.password.is_empty(), "--person-stdin: a password");
    super::answers(&p, None)?;
    let mut v = serde_json::to_value(&p)?;
    v[super::PASSWORD_HASH] = super::hash_password(&p.password).into();
    Ok((v, disk))
}

/// The first person (made at first start: seed.rs), the seed and the session's Wi-Fi networks.
fn first_start(target: &Path, person: Option<&serde_json::Value>, seed: Option<&Path>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if person.is_none() && seed.is_none() {
        return Ok(());
    }
    let kept = super::seed::kept(target);
    // People's files become theirs at first start (seed.rs).
    if let Some(s) = seed {
        super::drop_in::take_dir(s, &kept)?;
    }
    std::fs::create_dir_all(&kept)?;
    super::seed::keep_private(&kept)?;
    let put = |name: &str, text: &[u8]| -> Result<()> {
        let f = kept.join(name);
        crate::store::write_atomic(&f, text)?;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600))?;
        Ok(())
    };
    if let Some(p) = person {
        put(super::seed::FIRST_PERSON, serde_json::to_string(p)?.as_bytes())?;
    }
    let wifi = Path::new("/etc/NetworkManager/system-connections");
    if super::live::is_live(Path::new("/")) && wifi.is_dir() {
        let to = target.join("etc/NetworkManager/system-connections");
        std::fs::create_dir_all(&to)?;
        for e in std::fs::read_dir(wifi)?.flatten().filter(|e| e.path().is_file()) {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
            std::fs::set_permissions(to.join(e.file_name()), std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

/// (/dev/nvme0n1, partition number).
fn disk_of(part: &Path) -> Result<(String, String)> {
    let part = std::fs::canonicalize(part)?;
    let name = part.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let disk = std::fs::canonicalize(format!("/sys/class/block/{name}/.."))?;
    let n = std::fs::read_to_string(format!("/sys/class/block/{name}/partition"))?;
    Ok((format!("/dev/{}", disk.file_name().unwrap_or_default().to_string_lossy()), n.trim().to_string()))
}

/// `loader` like \\EFI\\BOOT\\BOOTX64.EFI. Removes entries from earlier installs here: on this
/// partition, or on one that's gone. Another disk's namiOS keeps its own.
pub(super) fn boot_entry(disk: &str, part: &str, loader: &str) -> Result<()> {
    let list = run(tool("efibootmgr"), "efibootmgr")?;
    let mut present = Vec::new();
    let mut ours = None;
    let disk_name = Path::new(disk).file_name().unwrap_or_default().to_string_lossy().into_owned();
    for e in std::fs::read_dir("/dev/disk/by-partuuid").into_iter().flatten().flatten() {
        let uuid = e.file_name().to_string_lossy().to_ascii_lowercase();
        let dev = std::fs::canonicalize(e.path()).ok().and_then(|d| Some(d.file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
        let parent = std::fs::canonicalize(format!("/sys/class/block/{dev}/..")).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
        if parent.as_deref() == Some(disk_name.as_str()) && sys_read(Path::new(&format!("/sys/class/block/{dev}")), "partition") == part {
            ours = Some(uuid.clone());
        }
        present.push(uuid);
    }
    for num in stale_entries(&list, &present, ours.as_deref()) {
        run({ let mut c = tool("efibootmgr"); c.args(["-q", "-b", &num, "-B"]); c }, "efibootmgr")?;
    }
    run({ let mut c = tool("efibootmgr"); c.args(["-q", "-c", "-d", disk, "-p", part, "-L", "namiOS", "-l", loader]); c }, "efibootmgr")?;
    Ok(())
}

/// Our entries (`Boot0003* namiOS	HD(1,GPT,<partuuid>,...)/\EFI\BOOT\BOOTX64.EFI`) on partition
/// `ours` or one not `present` any more. One whose partition can't be read stays.
fn stale_entries(list: &str, present: &[String], ours: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for l in list.lines() {
        let Some(rest) = l.strip_prefix("Boot") else { continue };
        let (num, label) = rest.split_at(4.min(rest.len()));
        let mut fields = label.trim_start_matches('*').splitn(2, '\t');
        let label = fields.next().unwrap_or("").trim();
        let Some(uuid) = fields.next().and_then(|p| p.split("GPT,").nth(1)).and_then(|p| p.split(',').next()).map(str::to_ascii_lowercase) else { continue };
        if num.chars().all(|c| c.is_ascii_hexdigit()) && ["tray", "nami", "namiOS"].contains(&label) && (Some(uuid.as_str()) == ours || !present.contains(&uuid)) {
            out.push(num.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Another disk's namiOS keeps its firmware entry; this partition's and gone ones' go.
    #[test]
    fn a_macs_internal_disk_is_never_offered() {
        let mac: &[u8] = b"apple,j414s\0apple,t6020\0apple,arm-platform\0";
        let internal = Path::new("/sys/devices/platform/soc@200000000/393cc0000.nvme/nvme/nvme0/nvme0n1");
        let usb = Path::new("/sys/devices/platform/soc@200000000/702280000.usb/xhci-hcd.1.auto/usb2/2-1/2-1:1.0/host0/target0:0:0/0:0:0:0/block/sda");
        assert!(macs_own(mac, internal));
        assert!(!macs_own(mac, usb));
        assert!(!macs_own(b"lenovo,thinkpad-x13s\0qcom,sc8280xp\0", internal));
        assert!(!macs_own(b"", internal));
    }

    #[test]
    fn only_this_installs_firmware_entries_are_replaced() {
        let list = "BootCurrent: 0001\nBootOrder: 0003,0004,0005,0000\nBoot0000* Windows Boot Manager\tHD(1,GPT,aaaa,0x800,0x32000)/\\EFI\\Microsoft\\Boot\\bootmgfw.efi\nBoot0003* namiOS\tHD(1,GPT,BBBB-1,0x800,0x200000)/\\EFI\\BOOT\\BOOTX64.EFI\nBoot0004* namiOS\tHD(1,GPT,cccc-2,0x800,0x200000)/\\EFI\\BOOT\\BOOTX64.EFI\nBoot0005* nami\tHD(1,GPT,dddd-3,0x800,0x200000)/\\EFI\\BOOT\\BOOTX64.EFI\nBoot0006* namiOS\n";
        let present = ["aaaa".to_string(), "bbbb-1".to_string(), "cccc-2".to_string()];
        assert_eq!(stale_entries(list, &present, Some("bbbb-1")), ["0003", "0005"]);
        assert_eq!(stale_entries(list, &present, None), ["0005"]);
        assert!(installable("nvme0n1") && installable("mmcblk0") && installable("sda"));
        assert!(!installable("mmcblk0boot0") && !installable("mmcblk0rpmb") && !installable("nbd0") && !installable("zram0"));
    }

    // A disk LVM, encryption or swap holds is never erased; nor copied onto the old table.
    #[test]
    fn a_disk_in_use_is_left_alone() {
        let tmp = std::env::temp_dir().join(format!("nami-in-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let block = tmp.join("block");
        std::fs::create_dir_all(block.join("sdb/sdb1/holders/dm-0")).unwrap();
        std::fs::create_dir_all(block.join("sdb/holders")).unwrap();
        std::fs::create_dir_all(block.join("dm-0/dm")).unwrap();
        std::fs::write(block.join("dm-0/dm/name"), "vg-home\n").unwrap();
        let swaps = "Filename\tType\tSize\tUsed\tPriority\n/dev/sdb2 partition 8388604 0 -2\n";
        let used = in_use("sdb", &block, "/dev/sda1 / ext4 rw 0 0\n", swaps);
        assert_eq!(used, ["/dev/sdb2 is swap", "vg-home uses /dev/sdb1"]);
        assert_eq!(in_use("sdb", &block, "/dev/sdb3 /mnt ext4 rw 0 0\n", "Filename\n")[0], "/dev/sdb3 mounted");
        std::fs::create_dir_all(block.join("sdc")).unwrap();
        assert!(in_use("sdc", &block, "", "Filename\n").is_empty());
        // The kernel still showing the old table's first partition: not the new one yet.
        let (p1, p2) = (tmp.join("sdc1"), tmp.join("sdc2"));
        std::fs::write(&p1, "").unwrap();
        std::fs::write(&p2, "").unwrap();
        std::fs::create_dir_all(block.join("sdc1")).unwrap();
        std::fs::write(block.join("sdc1/size"), "409600\n").unwrap();
        let parts = [(1, p1.clone()), (2, p2.clone())];
        assert!(!new_table(&parts, &block));
        std::fs::write(block.join("sdc1/size"), format!("{}\n", ESP_SIZE / 512)).unwrap();
        assert!(new_table(&parts, &block));
        assert!(!new_table(&parts[..1], &block));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn the_disks_password_is_taken_off_who_is_first() {
        let (p, disk) = person_of(r#"{"login":"ada","name":"Ada Lovelace","password":"secret-1","disk-password":"open sesame"}"#).unwrap();
        assert_eq!(disk.as_deref(), Some("open sesame"));
        let kept = serde_json::to_string(&p).unwrap();
        assert!(!kept.contains("open sesame") && !kept.contains("disk-password") && !kept.contains("secret-1"), "{kept}");
        let (_, none) = person_of(r#"{"login":"ada","name":"Ada Lovelace","password":"secret-1"}"#).unwrap();
        assert_eq!(none, None);
    }
}
