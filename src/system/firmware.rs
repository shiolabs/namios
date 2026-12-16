//! linux-firmware compressed (zstd), as the kernel reads it, made once.

use super::*;

/// The size must be in the frame header: the kernel rejects files without it (error -22).
pub(super) fn compress_firmware(data: &[u8]) -> Result<Vec<u8>> {
    Ok(zstd::bulk::compress(data, 15)?)
}

/// `v2`: earlier memos lack the size in the header and don't load.
pub(in crate::namios) const FIRMWARE_MEMO: &str = "firmware-v2";

/// Also looks in nami's own folder (a computer `nami usb` made has its firmware memo there).
pub(super) fn made_firmware(store: &Store, original: &str, memo_dir: &Path) -> Option<String> {
    let name = format!("{FIRMWARE_MEMO}-{}", crate::store::base_name(original));
    let var = store.var_dir();
    // Older places: loose at the top, in os/.
    [memo_dir.join(&name), crate::layout::firmware(&var).join(&name), var.join(&name), crate::layout::os(&var).join(&name)].iter().find_map(|m| {
        let made = std::fs::read_to_string(m).ok()?.trim().to_string();
        store.is_valid(crate::store::base_name(&made)).then_some(made)
    })
}

pub(super) fn compressed_firmware(store: &Store, original: &str, memo_dir: &Path) -> Result<String> {
    let base = crate::store::base_name(original);
    let memo = memo_place(store, memo_dir).join(format!("{FIRMWARE_MEMO}-{base}"));
    crate::say!("compressing the firmware (once)");
    let src = store.phys(original);
    let stage = memo_dir.join(format!(".firmware-{}", std::process::id()));
    if stage.symlink_metadata().is_ok() {
        crate::store::remove_tree(&stage)?;
    }
    let mut files = Vec::new();
    fn walk(src: &Path, dst: &Path, rel: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
        std::fs::create_dir_all(dst.join(rel))?;
        for e in std::fs::read_dir(src.join(rel))? {
            let e = e?;
            let r = rel.join(e.file_name());
            let ty = e.file_type()?;
            if ty.is_dir() {
                walk(src, dst, &r, files)?;
            } else if ty.is_symlink() {
                let t = std::fs::read_link(e.path())?;
                // A link to a file: both names get .zst.
                if e.path().is_file() && !is_compressed(&t) {
                    symlink(format!("{}.zst", t.display()), dst.join(format!("{}.zst", r.display())))?;
                } else {
                    symlink(t, dst.join(&r))?;
                }
            } else {
                files.push(r);
            }
        }
        Ok(())
    }
    fn is_compressed(p: &Path) -> bool {
        p.extension().is_some_and(|x| x == "zst" || x == "xz")
    }
    walk(&src, &stage, Path::new(""), &mut files)?;
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| -> Result<()> {
        let workers: Vec<_> = (0..std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4))
            .map(|_| scope.spawn(|| -> Result<()> {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(r) = files.get(i) else { return Ok(()) };
                    let data = std::fs::read(src.join(r))?;
                    if is_compressed(r) {
                        std::fs::write(stage.join(r), data)?;
                    } else {
                        std::fs::write(stage.join(format!("{}.zst", r.display())), compress_firmware(&data)?)?;
                    }
                }
            }))
            .collect();
        for w in workers {
            w.join().map_err(|_| anyhow!("compressing the firmware failed"))??;
        }
        Ok(())
    })?;
    let name = base.get(33..).map(|n| format!("{n}-zstd2")).unwrap_or_else(|| "linux-firmware-zstd2".into());
    let made = store.add_path(&stage, &name);
    crate::store::remove_tree(&stage)?;
    let made = made?;
    std::fs::write(&memo, &made)?;
    // Shared in nami's folder too, for other computers' builds.
    let shared = crate::layout::firmware(&store.var_dir());
    if shared != memo.parent().unwrap_or(memo_dir) && std::fs::create_dir_all(&shared).is_ok() {
        let _ = std::fs::write(shared.join(format!("{FIRMWARE_MEMO}-{base}")), &made);
    }
    Ok(made)
}

/// A computer's systems' folder keeps them in its firmware/ (layout.rs).
fn memo_place(store: &Store, memo_dir: &Path) -> std::path::PathBuf {
    let var = store.var_dir();
    if memo_dir == crate::layout::os(&var) {
        let dir = crate::layout::firmware(&var);
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
    }
    memo_dir.to_path_buf()
}
