//! Installing next to Windows (`nami install-to --next-to-windows`): nami's boot (XBOOTLDR,
//! as Windows' EFI partition is often 100 MB) and root partitions go in free space or room
//! C: gives up (ntfsresize). systemd-boot goes in EFI/nami on Windows' EFI partition;
//! Microsoft's files stay untouched.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};

use super::install::{run, run_with, tool, ESP_SIZE, MIB};

pub const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
/// XBOOTLDR.
pub const XBOOTLDR_TYPE: &str = "bc13c2ff-59e6-4262-a352-b275fd6f7172";
const DATA_TYPE: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
const GB: u64 = 1_000_000_000;
/// Room for Windows' updates and new files.
const WINDOWS_ROOM: u64 = 20 * GB;
const ESP_ROOM: u64 = 2 * MIB;
pub const BOOTMGFW: &str = "EFI/Microsoft/Boot/bootmgfw.efi";

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub number: u32,
    pub dev: PathBuf,
    pub start: u64,
    pub size: u64,
    /// A GUID (lower case), or an MBR number.
    pub kind: String,
    /// Lower case.
    pub uuid: String,
}

/// sfdisk's, in bytes.
#[derive(Debug)]
pub struct Table {
    pub gpt: bool,
    pub sector: u64,
    pub first: u64,
    pub end: u64,
    pub parts: Vec<Part>,
}

impl Table {
    /// None without a table.
    pub fn read(dev: &Path) -> Result<Option<Table>> {
        let mut c = tool("sfdisk");
        c.arg("-J").arg(dev);
        match run(c, "sfdisk") {
            Ok(json) if !json.is_empty() => Table::parse(&json).map(Some),
            _ => Ok(None),
        }
    }

    fn parse(json: &str) -> Result<Table> {
        let v: serde_json::Value = serde_json::from_str(json).context("reading sfdisk's table")?;
        let t = &v["partitiontable"];
        let sector = t["sectorsize"].as_u64().unwrap_or(512);
        let num = |k: &str| t[k].as_u64();
        let mut parts = Vec::new();
        for p in t["partitions"].as_array().into_iter().flatten() {
            let node = p["node"].as_str().unwrap_or_default();
            let digits = node.len() - node.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            let Ok(number) = node[node.len() - digits..].parse() else { continue };
            parts.push(Part {
                number,
                dev: PathBuf::from(node),
                start: p["start"].as_u64().unwrap_or(0) * sector,
                size: p["size"].as_u64().unwrap_or(0) * sector,
                kind: p["type"].as_str().unwrap_or_default().to_lowercase(),
                uuid: p["uuid"].as_str().unwrap_or_default().to_lowercase(),
            });
        }
        parts.sort_by_key(|p| p.start);
        Ok(Table {
            gpt: t["label"] == "gpt",
            sector,
            first: num("firstlba").unwrap_or(2048) * sector,
            end: num("lastlba").map(|l| (l + 1) * sector).unwrap_or(0),
            parts,
        })
    }

    /// Whole MiBs: (start, size).
    pub fn gaps(&self) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut at = self.first;
        let ends = self.parts.iter().map(|p| (p.start, p.start + p.size)).chain([(self.end, self.end)]);
        for (start, end) in ends {
            let (s, e) = (at.div_ceil(MIB) * MIB, start / MIB * MIB);
            if e > s {
                out.push((s, e - s));
            }
            at = at.max(end);
        }
        out
    }

    /// Or the disk's end.
    fn next_after(&self, p: &Part) -> u64 {
        self.parts.iter().filter(|q| q.start > p.start).map(|q| q.start).min().unwrap_or(self.end)
    }
}

#[derive(Debug, PartialEq)]
enum Fs {
    Ntfs,
    BitLocker,
    Other,
}

fn fs_of(dev: &Path) -> Fs {
    let mut b = [0u8; 11];
    match std::fs::File::open(dev).and_then(|mut f| f.read_exact(&mut b)) {
        Ok(()) if &b[3..] == b"NTFS    " => Fs::Ntfs,
        Ok(()) if &b[3..] == b"-FVE-FS-" => Fs::BitLocker,
        _ => Fs::Other,
    }
}

pub struct Windows {
    pub table: Table,
    pub esp: Part,
    pub esp_free: u64,
    /// The largest NTFS partition.
    pub c: Part,
    pub bitlocker: bool,
}

pub enum Found {
    Nothing,
    /// MBR disk, BIOS boot.
    Old,
    Windows(Windows),
}

/// Read-only.
const LOOK: &str = "/run/nami-install-esp";

/// Needs root to read the partitions.
pub fn find(dev: &Path) -> Result<Found> {
    let Some(table) = Table::read(dev)? else { return Ok(Found::Nothing) };
    let ntfs: Vec<(&Part, Fs)> = table.parts.iter().map(|p| (p, fs_of(&p.dev))).filter(|(_, f)| *f != Fs::Other).collect();
    if ntfs.is_empty() {
        return Ok(Found::Nothing);
    }
    if !table.gpt {
        return Ok(Found::Old);
    }
    let Some((c, fs)) = ntfs.iter().filter(|(p, _)| p.kind == DATA_TYPE).max_by_key(|(p, _)| p.size) else { return Ok(Found::Nothing) };
    let (c, bitlocker) = ((*c).clone(), *fs == Fs::BitLocker);
    for esp in table.parts.iter().filter(|p| p.kind == ESP_TYPE) {
        std::fs::create_dir_all(LOOK)?;
        let mut m = tool("mount");
        m.args(["-t", "vfat", "-o", "ro"]).arg(&esp.dev).arg(LOOK);
        if run(m, "mount").is_err() {
            continue;
        }
        let has = Path::new(LOOK).join(BOOTMGFW).is_file();
        let free = free_bytes(Path::new(LOOK));
        let _ = run({ let mut c = tool("umount"); c.arg(LOOK); c }, "umount");
        if has {
            let esp = esp.clone();
            return Ok(Found::Windows(Windows { table, esp, esp_free: free?, c, bitlocker }));
        }
    }
    Ok(Found::Nothing)
}

pub fn free_bytes(path: &Path) -> Result<u64> {
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let p = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    ensure!(unsafe { libc::statvfs(p.as_ptr(), &mut s) } == 0, "can't read {}'s size", path.display());
    Ok(s.f_bavail as u64 * s.f_frsize as u64)
}

pub fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / GB as f64)
}

#[derive(Debug, PartialEq)]
pub struct Plan {
    pub shrink: Option<u64>,
    /// Start and size, in bytes.
    pub start: u64,
    pub size: u64,
}

/// What Windows uses (ntfsresize's smallest) plus room to grow; refused when C: can't
/// shrink safely.
fn c_smallest(w: &Windows) -> Result<u64> {
    let dev = &w.c.dev;
    if w.bitlocker {
        bail!("C: ({}) is encrypted with BitLocker, so nami can't make room on it. Either make the room in Windows (Disk Management: right-click C:, Shrink Volume) and run this again: nami uses the free space; or turn BitLocker off in Windows first (Settings, BitLocker / Device encryption; it takes a while). Have the BitLocker recovery key at hand (https://aka.ms/myrecoverykey): Windows may ask for it at its next start. Nothing was changed.", dev.display());
    }
    // hiberfil.sys means Windows is hibernated (ntfs-3g's check).
    let mut probe = tool("ntfs-3g.probe");
    probe.arg("--readwrite").arg(dev);
    let out = probe.stdin(std::process::Stdio::null()).output().context("running ntfs-3g.probe")?;
    match out.status.code() {
        Some(0) => {}
        Some(14) => bail!("Windows is hibernated, or has Fast Startup on: C: ({}) can't be changed safely now. Start Windows and shut it down fully: hold Shift while clicking Shut down (or turn off Fast Startup: Control Panel, Power Options, \"Choose what the power buttons do\"). Then try again. Nothing was changed.", dev.display()),
        _ => bail!("C: ({}) can't be changed safely: {}. Start Windows, let it check its disk (chkdsk), and shut it down fully: hold Shift while clicking Shut down. Nothing was changed.", dev.display(), String::from_utf8_lossy(&out.stderr).trim()),
    }
    let mut info = tool("ntfsresize");
    info.args(["--info", "--no-progress-bar"]).arg(dev);
    // It says why not on stdout.
    let out = info.stdin(std::process::Stdio::null()).output().context("running ntfsresize")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string() + "\n" + String::from_utf8_lossy(&out.stderr).trim();
    let text = match out.status.success() {
        true => text,
        false if text.contains("scheduled for check") => bail!("C: ({}) is marked for a disk check: Windows didn't shut down cleanly, or was just made smaller. Start Windows, let it check its disk, and shut it down fully: hold Shift while clicking Shut down. Then try again. Nothing was changed.", dev.display()),
        false => bail!("C: ({}) can't be made smaller: {}. Nothing was changed.", dev.display(), text.trim()),
    };
    let smallest = text
        .lines()
        .find_map(|l| l.strip_prefix("You might resize at ")?.split_whitespace().next()?.parse::<u64>().ok())
        .ok_or_else(|| anyhow!("ntfsresize didn't say how small C: can be:\n{text}"))?;
    Ok(smallest + WINDOWS_ROOM)
}

/// `need` bytes at least; `size` if given, else asked if `ask`, else a default. Free space
/// first, so C: is untouched when it suffices.
pub fn plan(w: &Windows, need: u64, size: Option<u64>, ask: bool) -> Result<Plan> {
    let Reach { gap, shrink, most, default } = reach(w, need, size)?;
    let size = match size {
        Some(s) => s,
        None if ask => ask_size(need, most, default)?,
        None => default,
    };
    ensure!(size >= need && size <= most, "{} doesn't fit: this computer can have from {} to {} here", gb(size), gb(need), gb(most));
    let size = size / MIB * MIB;
    Ok(match shrink {
        Some((_, end)) if size > gap.1 => Plan { shrink: Some(end - size - w.c.start), start: end - size, size },
        _ => Plan { shrink: None, start: gap.0, size },
    })
}

/// The most, and the size offered first (Install namiOS's slider).
pub fn room(w: &Windows, need: u64) -> Result<(u64, u64)> {
    let r = reach(w, need, None)?;
    Ok((r.most, r.default))
}

/// Largest free stretch, what C: can give, the most of the two, and the size offered first.
struct Reach {
    gap: (u64, u64),
    shrink: Option<(u64, u64)>,
    most: u64,
    default: u64,
}

fn reach(w: &Windows, need: u64, size: Option<u64>) -> Result<Reach> {
    ensure!(w.esp_free >= ESP_ROOM, "Windows' EFI partition ({}) is full: {:.1} MB free, and nami's boot menu needs {} MB there. Nothing was changed.", w.esp.dev.display(), w.esp_free as f64 / 1e6, ESP_ROOM / 1_000_000);
    let gap = w.table.gaps().into_iter().max_by_key(|g| g.1).unwrap_or((0, 0));
    // (most, where that ends).
    let room = || -> Result<(u64, u64)> {
        let smallest = c_smallest(w)?;
        let end = w.table.next_after(&w.c) / MIB * MIB;
        Ok((end.saturating_sub(w.c.start + smallest) / MIB * MIB, end))
    };
    // C: only if free space isn't enough, more is asked for, or to offer more when asking.
    let shrink = if gap.1 < need || size.is_some_and(|s| s > gap.1) {
        Some(room()?)
    } else if size.is_none() {
        room().ok()
    } else {
        None
    };
    let most = gap.1.max(shrink.map_or(0, |s| s.0));
    ensure!(most >= need, "not enough room next to Windows: this computer needs {} (it uses {}), and Windows can give {} (C: keeps what it uses and {} more). Make room in Windows (delete files, or Disk Management: Shrink Volume), or install onto another disk. Nothing was changed.", gb(need), gb(need.saturating_sub(ESP_SIZE + 4096 * MIB) * 4 / 5), gb(most), gb(WINDOWS_ROOM));
    // All the free space, or half of what C: can give.
    let default = if gap.1 >= need { gap.1 } else { (most / 2).max(need) };
    Ok(Reach { gap, shrink, most, default })
}

fn ask_size(need: u64, most: u64, default: u64) -> Result<u64> {
    loop {
        eprint!("how much space for this computer? From {} to {} (Enter: {}): ", gb(need), gb(most), gb(default));
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        if line.trim().is_empty() {
            return Ok(default);
        }
        match parse_size(line.trim()) {
            Ok(s) if s >= need && s <= most => return Ok(s),
            Ok(_) => eprintln!("from {} to {}", gb(need), gb(most)),
            Err(e) => eprintln!("{e}"),
        }
    }
}

/// 120G, 120 GB, 1.5T, 80000M; G is 10^9 bytes, GiB 2^30.
pub fn parse_size(s: &str) -> Result<u64> {
    let s = s.trim();
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let (n, unit) = s.split_at(split);
    let n: f64 = n.parse().map_err(|_| anyhow!("{s}: not a size (like 120G)"))?;
    let mult = match unit.trim().to_lowercase().as_str() {
        "" | "g" | "gb" => GB,
        "m" | "mb" => 1_000_000,
        "t" | "tb" => 1000 * GB,
        "mib" => MIB,
        "gib" => 1 << 30,
        "tib" => 1 << 40,
        _ => bail!("{s}: not a size (like 120G)"),
    };
    Ok((n * mult as f64) as u64)
}

impl Plan {
    pub fn describe(&self, w: &Windows) -> String {
        match self.shrink {
            Some(c) => format!("Windows' C: goes from {} to {}, and this computer gets {} next to it", gb(w.c.size), gb(c), gb(self.size)),
            None => format!("this computer gets {} of the disk's free space; Windows stays as it is", gb(self.size)),
        }
    }
}

pub fn make_room(dev: &Path, w: &Windows, plan: &Plan) -> Result<(Part, Part)> {
    let sectors = |b: u64| b / w.table.sector;
    if let Some(c) = plan.shrink {
        eprintln!("making C: smaller ({} to {}; Windows checks its disk once at its next start)", gb(w.c.size), gb(c));
        // Dry run first: nothing is written if it can't be done.
        let mut test = tool("ntfsresize");
        test.args(["--no-action", "--no-progress-bar", "--size"]).arg(c.to_string()).arg(&w.c.dev);
        run(test, "ntfsresize (a dry run)")?;
        let mut shrink = tool("ntfsresize");
        shrink.args(["--no-progress-bar", "--size"]).arg(c.to_string()).arg(&w.c.dev);
        run_with(shrink, "ntfsresize", Some("y\n"))?;
        let mut part = tool("sfdisk");
        part.args(["-q", "--wipe-partitions", "never", "-N"]).arg(w.c.number.to_string()).arg(dev);
        run_with(part, "sfdisk (C:'s partition)", Some(&format!(",{}\n", sectors(c))))?;
        let now = Table::read(dev)?.and_then(|t| t.parts.into_iter().find(|p| p.number == w.c.number));
        ensure!(now.as_ref().is_some_and(|p| p.start == w.c.start && p.size >= c), "C:'s partition didn't come out as asked ({now:?}); C:'s file system is {c} bytes now: don't start Windows before its partition is that size again");
    }
    let boot = ESP_SIZE;
    let layout = format!(
        "start={}, size={}, type={XBOOTLDR_TYPE}, name=boot\nstart={}, size={}, type={}, name=root\n",
        sectors(plan.start), sectors(boot), sectors(plan.start + boot), sectors(plan.size - boot), crate::cross::root_partition_type()
    );
    let mut add = tool("sfdisk");
    add.args(["-q", "--append"]).arg(dev);
    run_with(add, "sfdisk (nami's partitions)", Some(&layout))?;
    let _ = run({ let mut c = tool("udevadm"); c.arg("settle"); c }, "udevadm");
    for _ in 0..50 {
        if let Some(t) = Table::read(dev)? {
            let at = |s: u64| t.parts.iter().find(|p| p.start == s).cloned();
            if let (Some(b), Some(r)) = (at(plan.start), at(plan.start + boot))
                && b.dev.exists() && r.dev.exists() {
                    for p in [&b, &r] {
                        let _ = run({ let mut c = tool("wipefs"); c.arg("-a").arg(&p.dev); c }, "wipefs");
                    }
                    return Ok((b, r));
                }
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    bail!("{}: nami's new partitions didn't show up", dev.display())
}

/// Into EFI/nami on Windows' EFI partition (`efi`): systemd-boot, or with Secure Boot shim,
/// signed systemd-boot as grubx64.efi and MokManager; then its menu (shown every start) and
/// first in the firmware's boot order. EFI/BOOT stays Windows' if it has one.
/// `stick_boot` is the running system's /boot.
pub fn boot_menu(efi: &Path, stick_boot: &Path, dev: &Path, esp: &Part) -> Result<()> {
    let from = stick_boot.join("EFI/BOOT");
    let shim = from.join("grubx64.efi").is_file();
    // (An ARM computer's: BOOTAA64.EFI, systemd-bootaa64.efi; no shim on ARM.)
    let fallback = crate::cross::fallback_loader();
    let fallback = fallback.trim_start_matches("EFI/BOOT/");
    let systemd_boot = format!("systemd-boot{}.efi", crate::cross::efi());
    let first = if shim { "shimx64.efi" } else { systemd_boot.as_str() };
    let mut files = vec![(fallback, first)];
    if shim {
        files.extend([("grubx64.efi", "grubx64.efi"), ("mmx64.efi", "mmx64.efi")]);
    }
    let mut dirs = vec![(efi.join("EFI/nami"), true)];
    if !efi.join("EFI/BOOT").join(fallback).exists() {
        dirs.push((efi.join("EFI/BOOT"), false));
    }
    for (dir, ours) in dirs {
        std::fs::create_dir_all(&dir)?;
        for (src, name) in &files {
            let name = if ours { *name } else { *src };
            let (src, part) = (from.join(src), dir.join(format!("{name}.part")));
            if !src.is_file() {
                continue;
            }
            std::fs::copy(&src, &part).with_context(|| format!("copying {}", src.display()))?;
            std::fs::rename(&part, dir.join(name))?;
        }
    }
    super::image::write_menu(efi)?;
    let loader = format!("\\EFI\\nami\\{first}");
    if let Err(e) = super::install::boot_entry(&dev.to_string_lossy(), &esp.number.to_string(), &loader) {
        eprintln!("(the firmware's boot menu wasn't changed: {e}; pick the disk's {loader} there)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// EFI, reserved, C:, recovery; 64 GiB.
    fn windows_table() -> Table {
        let json = r#"{"partitiontable": {"label": "gpt", "id": "X", "device": "/dev/nvme0n1", "unit": "sectors", "firstlba": 2048, "lastlba": 134217694, "sectorsize": 512,
          "partitions": [
            {"node": "/dev/nvme0n1p1", "start": 2048, "size": 204800, "type": "C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "uuid": "A"},
            {"node": "/dev/nvme0n1p2", "start": 206848, "size": 32768, "type": "E3C9E316-0B5C-4DB8-817D-F92DF00215AE", "uuid": "B"},
            {"node": "/dev/nvme0n1p3", "start": 239616, "size": 132538368, "type": "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7", "uuid": "C"},
            {"node": "/dev/nvme0n1p4", "start": 132777984, "size": 1433600, "type": "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC", "uuid": "D"}
          ]}}"#;
        Table::parse(json).unwrap()
    }

    #[test]
    fn reads_tables() {
        let t = windows_table();
        assert!(t.gpt);
        assert_eq!(t.parts.len(), 4);
        assert_eq!(t.parts[2].number, 3);
        assert_eq!(t.parts[2].kind, DATA_TYPE);
        assert_eq!(t.parts[0].start, MIB);
        // The backup table is in the last few MiB.
        assert!(t.gaps().iter().all(|g| g.1 <= 4 * MIB), "{:?}", t.gaps());
        assert_eq!(t.next_after(&t.parts[2]), 132777984 * 512);
    }

    #[test]
    fn free_space_first() {
        let mut t = windows_table();
        t.parts[2].size -= 20 << 30;
        let c = t.parts[2].clone();
        let free = t.parts[3].start - (c.start + c.size);
        let w = Windows { esp: t.parts[0].clone(), esp_free: 90 * MIB, c: c.clone(), bitlocker: true, table: t };
        // C: isn't looked at (it's BitLocker here).
        let p = plan(&w, 10 * GB, None, false).unwrap();
        assert_eq!(p, Plan { shrink: None, start: c.start + c.size, size: free / MIB * MIB });
        let p = plan(&w, 10 * GB, Some(12 * GB), false).unwrap();
        assert_eq!(p.size, 12 * GB / MIB * MIB);
        assert!(plan(&w, 10 * GB, Some(5 * GB), false).is_err(), "less than it needs");
        // Needs C: to shrink; BitLocker refuses.
        let e = plan(&w, 10 * GB, Some(free + GB), false).unwrap_err().to_string();
        assert!(e.contains("BitLocker"), "{e}");
        let full = Windows { esp_free: MIB, ..w };
        assert!(plan(&full, 10 * GB, None, false).unwrap_err().to_string().contains("EFI partition"));
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("120G").unwrap(), 120 * GB);
        assert_eq!(parse_size("120 GB").unwrap(), 120 * GB);
        assert_eq!(parse_size("1.5T").unwrap(), 1500 * GB);
        assert_eq!(parse_size("64GiB").unwrap(), 64 << 30);
        assert_eq!(parse_size("500M").unwrap(), 500_000_000);
        assert!(parse_size("lots").is_err());
    }
}
