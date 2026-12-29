//! The words in a picture: the screen, which grim takes (Extract Text, text_screen.rs), or one
//! Quick Look shows (`nami-desktop read-text`). Tesseract (namios-ocr's `nami-read-text`) reads
//! it through a pipe: no picture is saved.
//! English comes with namios-ocr; the computer's own language is fetched once.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use image::RgbImage;
use sha2::Digest;

use crate::ocr_words::Word;

/// "da dan <bytes> <sha256>" a line.
const LANGUAGES: &str = include_str!("ocr-languages.txt");
const FROM: &str = "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/87416418657359cb625c412a48b6e1d6d41c29bd";
const PROGRAM: &str = "nami-read-text";
/// Text on a screen is small: Tesseract reads it better at twice the size.
const SCALE: f32 = 2.;
/// Not enlarged past this many pixels, and made smaller past twice as many.
const LARGE: f32 = 16_000_000.;

#[derive(Debug, PartialEq)]
struct Language {
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

/// "zh_TW.UTF-8" by its country, else "da_DK.UTF-8" by its language. `None` for English.
fn language(locale: &str) -> Option<Language> {
    let place = locale.split(['.', '@']).next()?;
    let short = place.split('_').next()?;
    let line = |key: &str| LANGUAGES.lines().filter(|l| !l.starts_with('#')).map(|l| l.split(' ').collect::<Vec<_>>()).find(|w| w.len() == 4 && w[0] == key);
    let w = line(place).or_else(|| line(short))?;
    (w[1] != "eng").then_some(Language { name: w[1], size: w[2].parse().ok()?, sha256: w[3] })
}

fn program() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(PROGRAM)).find(|p| p.is_file())
}

fn kept() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("nami/ocr")
}

fn is_right(bytes: &[u8], l: &Language) -> bool {
    bytes.len() as u64 == l.size && sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>() == l.sha256
}

/// The language's file in `dir`, fetched if it isn't there. False without a network.
fn fetch(l: &Language, dir: &Path) -> bool {
    let file = dir.join(format!("{}.traineddata", l.name));
    if std::fs::metadata(&file).is_ok_and(|m| m.len() == l.size) {
        return true;
    }
    let url = format!("{FROM}/{}.traineddata", l.name);
    let limit = Duration::from_secs(25);
    let Some(out) = crate::bounded::output(Command::new("curl").args(["-fsSL", "--proto", "=https", "--max-filesize", "30000000", "--max-time", "20", &url]), limit) else { return false };
    if !out.status.success() || !is_right(&out.stdout, l) {
        eprintln!("extract text: {url} couldn't be fetched, or isn't the file it should be");
        return false;
    }
    let part = file.with_extension("part");
    std::fs::write(&part, &out.stdout).and_then(|()| std::fs::rename(&part, &file)).is_ok()
}

/// Tesseract takes one folder: English is linked into it from namios-ocr.
fn link_english(program: &Path, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let real = program.canonicalize()?;
    let english = real.parent().and_then(Path::parent).unwrap_or(Path::new("/")).join("share/nami-ocr/eng.traineddata");
    let link = dir.join("eng.traineddata");
    if std::fs::read_link(&link).is_ok_and(|to| to == english) {
        return Ok(());
    }
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(english, link)
}

/// P6, as grim writes it.
fn of_ppm(bytes: &[u8]) -> Option<RgbImage> {
    let (mut at, mut words) = (0, Vec::new());
    while words.len() < 4 {
        let from = at + bytes.get(at..)?.iter().position(|b| !b.is_ascii_whitespace())?;
        at = from + bytes.get(from..)?.iter().position(u8::is_ascii_whitespace)?;
        words.push(std::str::from_utf8(&bytes[from..at]).ok()?);
    }
    let (w, h): (u32, u32) = (words[1].parse().ok()?, words[2].parse().ok()?);
    if words[0] != "P6" || words[3] != "255" {
        return None;
    }
    RgbImage::from_raw(w, h, bytes.get(at + 1..at + 1 + w as usize * h as usize * 3)?.to_vec())
}

/// A screen, as it is now.
pub fn screen(output: &str) -> Option<RgbImage> {
    let out = crate::bounded::output(Command::new("grim").args(["-t", "ppm", "-o", output, "-"]), Duration::from_secs(10))?;
    out.status.success().then(|| of_ppm(&out.stdout)).flatten()
}

fn scale(w: u32, h: u32) -> f32 {
    let all = w as f32 * h as f32;
    if all * SCALE * SCALE <= LARGE {
        SCALE
    } else if all > 2. * LARGE {
        (LARGE / all).sqrt()
    } else {
        1.
    }
}

/// The words in it, where they are in its own pixels. Seconds, at worst: not on the main thread.
pub fn words(picture: &RgbImage) -> Result<Vec<Word>, String> {
    let program = program().ok_or("Text recognition isn't installed.")?;
    let dir = kept();
    link_english(&program, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default();
    // Its own first: Tesseract prefers the first.
    let languages = match language(&locale).filter(|l| fetch(l, &dir)) {
        Some(l) => format!("{}+eng", l.name),
        None => "eng".to_string(),
    };
    let scale = scale(picture.width(), picture.height());
    let sized = (scale != 1.).then(|| {
        let to = |n: u32| ((n as f32 * scale).round() as u32).max(1);
        image::imageops::resize(picture, to(picture.width()), to(picture.height()), image::imageops::FilterType::Triangle)
    });
    let picture = sized.as_ref().unwrap_or(picture);
    // (11: text wherever it is, not a page's.)
    let mut child = Command::new("timeout").arg("30").arg(&program).args(["stdin", "stdout", "-l", &languages, "--psm", "11", "-c", "tessedit_create_tsv=1", "--tessdata-dir"]).arg(&dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    // Tesseract reads it all before it writes.
    if let Some(mut stdin) = child.stdin.take() {
        write!(stdin, "P6\n{} {}\n255\n", picture.width(), picture.height()).and_then(|()| stdin.write_all(picture.as_raw())).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("The text couldn't be read.".into());
    }
    Ok(crate::ocr_words::of_tsv(&String::from_utf8_lossy(&out.stdout), scale))
}

/// Four bytes a pixel, the last how opaque it is, over white.
fn of_rgba(bytes: &[u8], w: u32, h: u32, stride: usize) -> Option<RgbImage> {
    let row = w as usize * 4;
    if w == 0 || h == 0 || stride < row || bytes.len() < stride * (h as usize - 1) + row {
        return None;
    }
    let mut out = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h as usize {
        for p in bytes[y * stride..y * stride + row].chunks_exact(4) {
            let on_white = |c: u8| ((c as u32 * p[3] as u32 + 255 * (255 - p[3] as u32)) / 255) as u8;
            out.extend([on_white(p[0]), on_white(p[1]), on_white(p[2])]);
        }
    }
    RgbImage::from_raw(w, h, out)
}

/// `nami-desktop read-text <width> <height> <bytes a row>`: the picture's RGBA on stdin, its words
/// as JSON on stdout.
pub fn read_text(args: &[String]) -> i32 {
    let n: Vec<usize> = args.iter().filter_map(|a| a.parse().ok()).collect();
    let [w, h, stride] = n[..] else {
        eprintln!("usage: nami-desktop read-text <width> <height> <bytes a row>  (RGBA on stdin)");
        return 2;
    };
    let mut bytes = Vec::new();
    let most = stride.saturating_mul(h).min(1 << 30) as u64;
    let picture = std::io::stdin().lock().take(most).read_to_end(&mut bytes).ok().and_then(|_| of_rgba(&bytes, w.try_into().ok()?, h.try_into().ok()?, stride));
    match picture.ok_or("not a picture of that size".to_string()).and_then(|p| words(&p)) {
        Ok(words) => {
            if args.iter().any(|a| a == "--lines") {
                print!("{}", lines(&words));
            } else {
                println!("{}", serde_json::to_string(&words).unwrap_or_else(|_| "[]".into()));
            }
            0
        }
        Err(e) => {
            eprintln!("nami-desktop: {e}");
            1
        }
    }
}

/// Copies it and says so.
pub fn copy(text: &str) {
    if text.trim().is_empty() {
        return say("No Text Found", "Try a larger area.");
    }
    let copied = Command::new("wl-copy").args(["--type", "text/plain;charset=utf-8"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().and_then(|mut c| {
        c.stdin.take().map_or(Ok(()), |mut i| i.write_all(text.as_bytes()))?;
        c.wait()
    });
    match copied {
        Ok(s) if s.success() => say("Text Copied", &crate::share_from::first_words(text).unwrap_or_default()),
        _ => say("The text couldn't be copied", ""),
    }
}

pub fn say(title: &str, body: &str) {
    crate::bounded::go(Command::new("notify-send").args(["-a", "Extract Text", "-i", "edit-copy", "--", title, body]).stderr(Stdio::null()));
}

/// For Image Viewer (desktop/loupe), which reads no JSON.
fn lines(words: &[Word]) -> String {
    let after = |w: &Word| match w.after {
        "" => "none",
        " " => "space",
        "\n" => "line",
        _ => "block",
    };
    words.iter().map(|w| format!("{}\t{}\t{}\t{}\t{}\t{}\n", w.x, w.y, w.w, w.h, after(w), w.text)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locales_language() {
        assert_eq!(language("da_DK.UTF-8").unwrap().name, "dan");
        assert_eq!(language("zh_TW.UTF-8").unwrap().name, "chi_tra");
        assert_eq!(language("zh_CN").unwrap().name, "chi_sim");
        assert_eq!(language("sr_RS@latin").unwrap().name, "srp");
        for english in ["en_US.UTF-8", "C.UTF-8", "C", "", "#", "xx_XX"] {
            assert_eq!(language(english), None, "{english}");
        }
    }

    #[test]
    fn every_language_has_its_size_and_checksum() {
        let lines: Vec<&str> = LANGUAGES.lines().filter(|l| !l.starts_with('#')).collect();
        assert!(lines.len() > 70);
        assert!(LANGUAGES.lines().next().unwrap().ends_with(FROM.rsplit('/').next().unwrap()));
        for l in lines {
            let w: Vec<&str> = l.split(' ').collect();
            assert!(w.len() == 4 && w[2].parse::<u64>().is_ok_and(|n| n > 100_000 && n < 30_000_000) && w[3].len() == 64, "{l}");
        }
    }

    #[test]
    fn another_file_isnt_taken() {
        let l = Language { name: "x", size: 3, sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad" };
        assert!(is_right(b"abc", &l));
        assert!(!is_right(b"abd", &l) && !is_right(b"abcd", &l));
    }

    /// Over the network: `cargo test fetched -- --ignored`.
    #[test]
    #[ignore]
    fn fetched_and_kept() {
        let dir = std::env::temp_dir().join(format!("nami-ocr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let l = language("da_DK.UTF-8").unwrap();
        let wrong = Language { sha256: "00", ..language("da_DK.UTF-8").unwrap() };
        assert!(!fetch(&wrong, &dir) && std::fs::read_dir(&dir).unwrap().next().is_none());
        assert!(fetch(&l, &dir) && fetch(&l, &dir));
        assert!(is_right(&std::fs::read(dir.join("dan.traineddata")).unwrap(), &l));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pictures_as_they_come() {
        let p = of_ppm(b"P6\n2 1\n255\n\x01\x02\x03\x0a\x05\x06").unwrap();
        assert_eq!((p.width(), p.height(), p.as_raw().as_slice()), (2, 1, &[1, 2, 3, 10, 5, 6][..]));
        assert!(of_ppm(b"P6\n2 1\n255\n\x01").is_none() && of_ppm(b"P5\n1 1\n255\n\x01").is_none() && of_ppm(b"").is_none());
        // Rows with room after them; black that's see-through is white.
        let p = of_rgba(&[0, 0, 0, 255, 9, 9, 0, 0, 0, 0], 1, 2, 6).unwrap();
        assert_eq!(p.as_raw().as_slice(), &[0, 0, 0, 255, 255, 255]);
        assert!(of_rgba(&[0; 7], 1, 2, 4).is_none() && of_rgba(&[0; 8], 2, 1, 4).is_none() && of_rgba(&[], 0, 0, 0).is_none());
    }

    #[test]
    fn small_text_is_enlarged() {
        assert_eq!((scale(1280, 800), scale(2560, 1440), scale(3840, 2160)), (2., 2., 1.));
        assert!((scale(8000, 6000) - 0.577).abs() < 0.01);
    }

    #[test]
    fn a_word_a_line() {
        let word = |after| Word { x: 1.5, y: 2., w: 3., h: 4., text: "Ada".into(), after };
        assert_eq!(lines(&[word(" "), word("\n\n"), word("")]), "1.5\t2\t3\t4\tspace\tAda\n1.5\t2\t3\t4\tblock\tAda\n1.5\t2\t3\t4\tnone\tAda\n");
    }
}
