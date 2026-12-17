//! Device trees for ARM laptops whose firmware describes them in ACPI that Linux can't use yet
//! (Snapdragon X): the ISO's boot menu has an entry for each one the kernel has a device tree
//! for, and the computer installed from one of them keeps starting with its tree, the kernel's
//! own each version (`devicetree` in systemd-boot's entries).

use std::path::{Path, PathBuf};

use anyhow::Result;

/// On the boot partition: the device tree this computer starts with, as the kernel's dtbs/ names it.
pub const FILE: &str = "nami/devicetree";

/// The laptops: Snapdragon X Elite and Plus (x1e*, x1p*), not their reference boards.
fn is_laptop(rel: &str) -> bool {
    let name = rel.trim_start_matches("qcom/");
    rel.starts_with("qcom/") && (name.starts_with("x1e") || name.starts_with("x1p")) && name.ends_with(".dtb") && !name.contains("-crd") && !name.contains("-qcp") && !name.contains("-devkit")
}

/// The kernel's device trees for those laptops, with their names: (`qcom/x1e80100-....dtb`, model).
pub fn laptops(kernel_dir: &Path) -> Vec<(String, String)> {
    let dir = kernel_dir.join("dtbs/qcom");
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let rel = format!("qcom/{}", e.file_name().to_string_lossy());
            let model = root(&std::fs::read(e.path()).ok()?)?.0;
            is_laptop(&rel).then_some((rel, model))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The device tree this computer was started with, when it's one of those laptops' (its tree
/// came from the ISO's menu, not its firmware's ACPI): the kernel's file for it.
pub fn running(kernel_dir: &Path) -> Option<String> {
    if Path::new("/sys/firmware/acpi/tables").exists() {
        return None;
    }
    let raw = std::fs::read("/proc/device-tree/compatible").ok()?;
    let first = raw.split(|b| *b == 0).next().map(|s| String::from_utf8_lossy(s).into_owned())?;
    laptops(kernel_dir).into_iter().map(|(rel, _)| rel).find(|rel| std::fs::read(kernel_dir.join("dtbs").join(rel)).ok().and_then(|d| root(&d)).is_some_and(|(_, c)| c.first() == Some(&first)))
}

/// A boot entry's `devicetree` line for version `generation`, its kernel's tree copied beside
/// it, when the boot partition says which (FILE).
pub fn entry_line(esp: &Path, generation: u64, kernel: &Path) -> Result<Option<String>> {
    let Ok(rel) = std::fs::read_to_string(esp.join(FILE)) else { return Ok(None) };
    let rel = rel.trim();
    let from: PathBuf = kernel.parent().unwrap_or(Path::new("/")).join("dtbs").join(rel);
    if rel.is_empty() || rel.contains("..") || !from.is_file() {
        return Ok(None);
    }
    let dir = format!("{}/{generation}", super::image::BOOT_DIR);
    std::fs::create_dir_all(esp.join(&dir))?;
    let part = esp.join(format!("{dir}/devicetree.dtb.part"));
    std::fs::copy(&from, &part)?;
    std::fs::rename(&part, esp.join(format!("{dir}/devicetree.dtb")))?;
    Ok(Some(format!("devicetree /{dir}/devicetree.dtb\n")))
}

/// A flattened device tree's root node: its `model` and `compatible` strings.
pub fn root(data: &[u8]) -> Option<(String, Vec<String>)> {
    let be = |o: usize| data.get(o..o + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()) as usize);
    if be(0)? != 0xd00d_feed {
        return None;
    }
    let (structs, strings) = (be(8)?, be(12)?);
    let (mut at, mut depth) = (structs, 0usize);
    let (mut model, mut compatible) = (None, Vec::new());
    let cstr = |o: usize| -> Option<&[u8]> { let s = data.get(o..)?; Some(&s[..s.iter().position(|b| *b == 0)?]) };
    loop {
        match be(at)? {
            1 => {
                depth += 1;
                if depth > 1 {
                    break;
                }
                let name = cstr(at + 4)?;
                at += 4 + (name.len() + 4) / 4 * 4;
            }
            3 => {
                let (len, name) = (be(at + 4)?, cstr(strings + be(at + 8)?)?);
                let value = data.get(at + 12..at + 12 + len)?;
                let texts = || value.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned());
                match name {
                    b"model" => model = texts().next(),
                    b"compatible" => compatible = texts().collect(),
                    _ => {}
                }
                at += 12 + len.div_ceil(4) * 4;
            }
            4 => at += 4,
            _ => break,
        }
    }
    Some((model?, compatible))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree with a root of `model` and `compatible`, and a child node.
    fn tree(model: &str, compatible: &[&str]) -> Vec<u8> {
        let mut strings = b"model\0compatible\0".to_vec();
        strings.extend_from_slice(b"x\0");
        let mut s = Vec::new();
        let word = |s: &mut Vec<u8>, w: u32| s.extend_from_slice(&w.to_be_bytes());
        let pad = |s: &mut Vec<u8>| while s.len() % 4 != 0 { s.push(0) };
        word(&mut s, 1);
        s.push(0);
        pad(&mut s);
        for (off, value) in [(0u32, format!("{model}\0")), (6, compatible.iter().map(|c| format!("{c}\0")).collect())] {
            word(&mut s, 3);
            word(&mut s, value.len() as u32);
            word(&mut s, off);
            s.extend_from_slice(value.as_bytes());
            pad(&mut s);
        }
        word(&mut s, 1);
        s.extend_from_slice(b"cpus\0");
        pad(&mut s);
        word(&mut s, 3);
        word(&mut s, 4);
        word(&mut s, 0);
        s.extend_from_slice(b"no\0\0");
        word(&mut s, 2);
        word(&mut s, 2);
        word(&mut s, 9);
        let mut out = Vec::new();
        let structs = 40u32;
        for w in [0xd00dfeed, 0, structs, structs + s.len() as u32, 0, 17, 16, 0, strings.len() as u32, s.len() as u32] {
            word(&mut out, w);
        }
        out.extend_from_slice(&s);
        out.extend_from_slice(&strings);
        out
    }

    #[test]
    fn a_trees_name_and_kind() {
        let t = tree("Lenovo Yoga Slim 7x", &["lenovo,yoga-slim7x", "qcom,x1e80100"]);
        assert_eq!(root(&t), Some(("Lenovo Yoga Slim 7x".to_string(), vec!["lenovo,yoga-slim7x".to_string(), "qcom,x1e80100".to_string()])));
        assert_eq!(root(b"not a tree at all"), None);
    }

    #[test]
    fn laptops_not_boards() {
        assert!(is_laptop("qcom/x1e80100-lenovo-yoga-slim7x.dtb"));
        assert!(is_laptop("qcom/x1p42100-asus-zenbook-a14.dtb"));
        assert!(!is_laptop("qcom/x1e80100-crd.dtb") && !is_laptop("qcom/sm8550-hdk.dtb") && !is_laptop("broadcom/bcm2711-rpi-4-b.dtb"));
    }

    #[test]
    fn each_version_starts_with_its_kernels_tree() {
        let t = std::env::temp_dir().join(format!("nami-dt-test-{}", std::process::id()));
        let (esp, kernel) = (t.join("esp"), t.join("kernel"));
        std::fs::create_dir_all(kernel.join("dtbs/qcom")).unwrap();
        std::fs::create_dir_all(esp.join("nami")).unwrap();
        std::fs::write(kernel.join("Image"), "kernel").unwrap();
        std::fs::write(kernel.join("dtbs/qcom/x1e80100-lenovo-yoga-slim7x.dtb"), tree("Lenovo Yoga Slim 7x", &["lenovo,yoga-slim7x"])).unwrap();
        assert_eq!(entry_line(&esp, 3, &kernel.join("Image")).unwrap(), None);
        std::fs::write(esp.join(FILE), "qcom/x1e80100-lenovo-yoga-slim7x.dtb\n").unwrap();
        assert_eq!(entry_line(&esp, 3, &kernel.join("Image")).unwrap().as_deref(), Some("devicetree /nami/3/devicetree.dtb\n"));
        assert!(esp.join("nami/3/devicetree.dtb").is_file());
        assert_eq!(laptops(&kernel), vec![("qcom/x1e80100-lenovo-yoga-slim7x.dtb".to_string(), "Lenovo Yoga Slim 7x".to_string())]);
        std::fs::write(esp.join(FILE), "../../etc/passwd\n").unwrap();
        assert_eq!(entry_line(&esp, 4, &kernel.join("Image")).unwrap(), None);
        std::fs::remove_dir_all(&t).unwrap();
    }
}
