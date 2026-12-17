//! The preview pane beside the launcher's selected file: a picture (thumbnailers) or text lines,
//! plus facts. Runs off the UI thread; cached in ~/.cache/nami/previews by path, size and mtime.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Picture(PathBuf),
    Lines(Vec<String>),
    Icon,
}

#[derive(Clone, Debug, PartialEq)]
pub struct About {
    pub kind: String,
    pub glyph: &'static str,
    pub facts: Vec<(&'static str, String)>,
    pub shown: Shown,
}

const LINES: usize = 40;

/// MIME type is "" if unknown.
fn kind_of(path: &Path) -> (&'static str, String, &'static str) {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let upper = ext.to_uppercase();
    let (mime, kind, glyph): (&str, &str, &str) = match ext.as_str() {
        "png" => ("image/png", "PNG image", "image"),
        "jpg" | "jpeg" => ("image/jpeg", "JPEG image", "image"),
        "webp" => ("image/webp", "WebP image", "image"),
        "gif" => ("image/gif", "GIF image", "image"),
        "svg" => ("image/svg+xml", "SVG image", "image"),
        "heic" | "heif" => ("image/heic", "HEIC image", "image"),
        "avif" => ("image/avif", "AVIF image", "image"),
        "bmp" => ("image/bmp", "BMP image", "image"),
        "tif" | "tiff" => ("image/tiff", "TIFF image", "image"),
        "pdf" => ("application/pdf", "PDF document", "text"),
        "epub" => ("application/epub+zip", "EPUB book", "text"),
        "mp4" | "m4v" => ("video/mp4", "MP4 video", "video"),
        "webm" => ("video/webm", "WebM video", "video"),
        "mkv" => ("video/x-matroska", "Matroska video", "video"),
        "mov" => ("video/quicktime", "QuickTime video", "video"),
        "avi" => ("video/x-msvideo", "AVI video", "video"),
        "ogv" => ("video/ogg", "Ogg video", "video"),
        "mp3" => ("audio/mpeg", "MP3 audio", "volume"),
        "flac" => ("audio/flac", "FLAC audio", "volume"),
        "ogg" | "oga" => ("audio/ogg", "Ogg audio", "volume"),
        "opus" => ("audio/opus", "Opus audio", "volume"),
        "wav" => ("audio/x-wav", "WAV audio", "volume"),
        "m4a" => ("audio/mp4", "AAC audio", "volume"),
        "ttf" => ("font/ttf", "TrueType font", "text"),
        "otf" => ("font/otf", "OpenType font", "text"),
        "woff" => ("font/woff", "Web font", "text"),
        "woff2" => ("font/woff2", "Web font", "text"),
        "appimage" => ("application/vnd.appimage", "AppImage app", "apps"),
        "md" | "markdown" => ("text/markdown", "Markdown text", "text"),
        "txt" => ("text/plain", "Text", "text"),
        "rs" => ("text/rust", "Rust source", "code"),
        "py" => ("text/x-python", "Python script", "code"),
        "js" | "mjs" => ("text/javascript", "JavaScript", "code"),
        "ts" | "tsx" => ("application/typescript", "TypeScript", "code"),
        "c" | "h" => ("text/x-csrc", "C source", "code"),
        "cpp" | "cc" | "hpp" => ("text/x-c++src", "C++ source", "code"),
        "go" => ("text/x-go", "Go source", "code"),
        "sh" | "bash" | "zsh" => ("application/x-shellscript", "Shell script", "terminal"),
        "json" => ("application/json", "JSON", "code"),
        "toml" => ("application/toml", "TOML", "code"),
        "yaml" | "yml" => ("application/yaml", "YAML", "code"),
        "nami" => ("text/x-nami", "nami file", "code"),
        "nix" => ("text/x-nix", "Nix", "code"),
        "html" | "htm" => ("text/html", "Web page", "code"),
        "css" => ("text/css", "CSS", "code"),
        "csv" => ("text/csv", "CSV table", "text"),
        "log" => ("text/x-log", "Log", "text"),
        "zip" => ("application/zip", "ZIP archive", "backups"),
        "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "tar" => ("application/x-archive", "Archive", "backups"),
        _ => ("", "", "text"),
    };
    let kind = if !kind.is_empty() {
        kind.to_string()
    } else if upper.is_empty() {
        "Document".to_string()
    } else {
        format!("{upper} file")
    };
    (mime, kind, glyph)
}

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return if bytes == 1 { "1 byte".into() } else { format!("{bytes} bytes") };
    }
    let mut value = bytes as f64 / 1000.;
    let mut unit = 0;
    while value >= 1000. && unit < UNITS.len() - 1 {
        value /= 1000.;
        unit += 1;
    }
    if value < 10. { format!("{value:.1} {}", UNITS[unit]) } else { format!("{value:.0} {}", UNITS[unit]) }
}

fn changed(at: std::time::SystemTime) -> Option<String> {
    let at = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    let tm = crate::system::local(at);
    let day = |t: i64| (t + crate::system::local(t).tm_gmtoff).div_euclid(86400);
    let time = crate::system::strftime(c"%H:%M", &tm);
    Some(match day(now) - day(at) {
        0 => format!("Today, {time}"),
        1 => format!("Yesterday, {time}"),
        _ => crate::system::strftime(crate::system::dated(c"%-d %b %Y, %H:%M", c"%b %-d, %Y, %H:%M"), &tm),
    })
}

/// `None` if the first 4 KiB contain a NUL byte or it isn't UTF-8.
fn first_lines(path: &Path) -> Option<Vec<String>> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(16 * 1024).read_to_end(&mut head).ok()?;
    if head.iter().take(4096).any(|b| *b == 0) {
        return None;
    }
    // The 16 KiB cut may split a final character.
    let text = match std::str::from_utf8(&head) {
        Ok(t) => t.to_string(),
        Err(e) if e.valid_up_to() + 4 >= head.len() => String::from_utf8_lossy(&head[..e.valid_up_to()]).into_owned(),
        Err(_) => return None,
    };
    Some(text.lines().take(LINES).map(|l| l.replace('\t', "    ").chars().take(160).collect()).collect())
}

fn cache() -> Option<PathBuf> {
    Some(Path::new(&std::env::var_os("HOME")?).join(".cache/nami/previews"))
}

fn kept_as(path: &Path, pixels: u32) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(path).ok()?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (path, meta.len(), meta.modified().ok()).hash(&mut hash);
    Some(cache()?.join(format!("{:016x}-{pixels}.png", hash.finish())))
}

fn smaller(path: &Path, pixels: u32) -> Option<PathBuf> {
    let (w, h) = image::image_dimensions(path).ok()?;
    if w <= pixels && h <= pixels {
        return Some(path.to_path_buf());
    }
    let out = kept_as(path, pixels)?;
    if out.exists() {
        return Some(out);
    }
    let picture = image::open(path).ok()?.thumbnail(pixels, pixels);
    let _ = std::fs::create_dir_all(out.parent()?);
    let part = out.with_extension("part");
    picture.save_with_format(&part, image::ImageFormat::Png).ok()?;
    std::fs::rename(&part, &out).ok()?;
    Some(out)
}

fn data_dirs() -> Vec<PathBuf> {
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let mut all: Vec<PathBuf> = dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from).collect();
    all.push(PathBuf::from("/run/current-system/sw/share"));
    all.dedup();
    all
}

fn thumbnailer_for(mime: &str) -> Option<String> {
    for dir in data_dirs() {
        let Ok(files) = std::fs::read_dir(dir.join("thumbnailers")) else { continue };
        for file in files.flatten() {
            let Ok(text) = std::fs::read_to_string(file.path()) else { continue };
            let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=').map(|v| v.trim().to_string()));
            if value("MimeType").is_some_and(|types| types.split(';').any(|t| t == mime))
                && let Some(exec) = value("Exec")
            {
                return Some(exec);
            }
        }
    }
    None
}

fn uri(path: &Path) -> String {
    let text = path.to_string_lossy();
    let escaped: String = text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("file://{escaped}")
}

/// Without one, thumbnailers don't run.
const BWRAP: &[&str] = &["/run/current-system/sw/bin/bwrap", "/run/wrappers/bin/bwrap"];

/// System and input read-only, only `out_dir` writable; no home, no network.
fn sandboxed(words: &[String], input: &Path, out_dir: &Path) -> Option<Vec<String>> {
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut args: Vec<String> = ["--ro-bind", "/nix/store", "/nix/store", "--ro-bind", "/run/current-system", "/run/current-system", "--ro-bind-try", "/etc/fonts", "/etc/fonts", "--ro-bind-try", "/var/cache/fontconfig", "/var/cache/fontconfig", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"].map(String::from).to_vec();
    args.extend(["--ro-bind".into(), s(input), s(input), "--bind".into(), s(out_dir), s(out_dir)]);
    args.extend(["--unshare-all", "--die-with-parent", "--new-session", "--cap-drop", "ALL", "--chdir", "/", "--setenv", "PATH", "/run/current-system/sw/bin", "--setenv", "HOME", "/tmp", "--"].map(String::from));
    args.extend(words.iter().cloned());
    (words.first().is_some_and(|p| !p.is_empty())).then_some(args)
}

/// 6 s limit.
fn thumbnailed(path: &Path, mime: &str, pixels: u32) -> Option<PathBuf> {
    let out = kept_as(path, pixels)?;
    if out.exists() {
        return Some(out);
    }
    let exec = thumbnailer_for(mime)?;
    let bwrap = BWRAP.iter().find(|b| Path::new(b).exists())?;
    let path = std::fs::canonicalize(path).ok()?;
    let _ = std::fs::create_dir_all(out.parent()?);
    let part = out.with_extension("part.png");
    let words: Vec<String> = exec.split_whitespace().map(|w| {
        w.replace("%i", &path.to_string_lossy()).replace("%u", &uri(&path)).replace("%o", &part.to_string_lossy()).replace("%s", &pixels.to_string()).replace("%%", "%")
    }).collect();
    let mut command = std::process::Command::new(bwrap);
    command.args(sandboxed(&words, &path, out.parent()?)?).env_clear().stdin(std::process::Stdio::null());
    let done = crate::bounded::output(&mut command, Duration::from_secs(6)).is_some_and(|o| o.status.success());
    if !done || !part.exists() {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    std::fs::rename(&part, &out).ok()?;
    Some(out)
}

/// Capped at 100,000.
fn items(path: &Path) -> Option<String> {
    let n = std::fs::read_dir(path).ok()?.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).take(100_000).count();
    Some(if n == 1 { "1 item".into() } else { format!("{n} items") })
}

/// Reads files and may run a thumbnailer: never call on the UI thread.
pub fn about(path: &str, pixels: u32) -> About {
    let path = Path::new(path);
    let meta = std::fs::metadata(path).ok();
    let modified = meta.as_ref().and_then(|m| m.modified().ok()).and_then(changed);
    if meta.as_ref().is_some_and(|m| m.is_dir()) {
        let facts = [items(path).map(|n| ("Contains", n)), modified.map(|m| ("Modified", m))].into_iter().flatten().collect();
        return About { kind: "Folder".into(), glyph: "folder", facts, shown: Shown::Icon };
    }
    let (mime, kind, glyph) = kind_of(path);
    let facts = [meta.as_ref().map(|m| ("Size", size(m.len()))), modified.map(|m| ("Modified", m))].into_iter().flatten().collect();
    let shown = if ["image/png", "image/jpeg", "image/webp"].contains(&mime) {
        smaller(path, pixels).map(Shown::Picture)
    } else if ["image/svg+xml", "image/gif"].contains(&mime) {
        Some(Shown::Picture(path.to_path_buf()))
    } else if mime.starts_with("image/") || mime.starts_with("video/") || mime.starts_with("font/") || ["application/pdf", "application/epub+zip", "application/vnd.appimage"].contains(&mime) {
        thumbnailed(path, mime, pixels).map(Shown::Picture)
    } else if mime.starts_with("audio/") || mime == "application/zip" || mime == "application/x-archive" {
        None
    } else {
        first_lines(path).map(Shown::Lines)
    };
    let kind = if matches!(shown, Some(Shown::Lines(_))) && kind_of(path).0.is_empty() { "Text".to_string() } else { kind };
    About { kind, glyph, facts, shown: shown.unwrap_or(Shown::Icon) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thumbnailer_sees_only_its_file_and_where_it_draws() {
        let words: Vec<String> = ["ffmpegthumbnailer", "-i", "/home/ada/v.mp4", "-o", "/home/ada/.cache/x/p.png"].map(String::from).to_vec();
        let args = sandboxed(&words, Path::new("/home/ada/v.mp4"), Path::new("/home/ada/.cache/x")).unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("--ro-bind /home/ada/v.mp4 /home/ada/v.mp4"));
        assert!(joined.contains("--bind /home/ada/.cache/x /home/ada/.cache/x"));
        assert!(joined.contains("--unshare-all") && joined.contains("--die-with-parent"));
        assert!(!args.iter().any(|a| a == "/home/ada" || a == "/home"), "{joined}");
        let at = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(&args[at + 1..], &words[..]);
        assert!(sandboxed(&[], Path::new("/x"), Path::new("/y")).is_none());
    }

    #[test]
    fn sizes_as_one_says_them() {
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(812), "812 bytes");
        assert_eq!(size(14_200), "14 KB");
        assert_eq!(size(2_340_000), "2.3 MB");
    }

    #[test]
    fn a_text_file_shows_its_first_lines_and_a_folder_its_count() {
        let dir = std::env::temp_dir().join(format!("nami-preview-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let code = dir.join("hello.rs");
        std::fs::write(&code, "fn main() {\n\tprintln!(\"hi\");\n}\n").unwrap();
        let about = about(code.to_str().unwrap(), 256);
        assert_eq!(about.kind, "Rust source");
        assert_eq!(about.shown, Shown::Lines(vec!["fn main() {".into(), "    println!(\"hi\");".into(), "}".into()]));
        assert!(about.facts.iter().any(|f| f.0 == "Size" && f.1 == "31 bytes"), "{:?}", about.facts);
        let binary = dir.join("blob");
        std::fs::write(&binary, [0u8, 159, 146, 150, 0, 1]).unwrap();
        assert_eq!(super::about(binary.to_str().unwrap(), 256).shown, Shown::Icon);
        let folder = super::about(dir.to_str().unwrap(), 256);
        assert_eq!((folder.kind.as_str(), folder.facts[0].1.as_str()), ("Folder", "2 items"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
