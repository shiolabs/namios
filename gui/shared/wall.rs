//! Wallpaper images and previews at exactly `width` × `height`, plus effects and their caches.
//! SVGs are rasterised at that size: gpui would rasterise them much larger.

use std::path::Path;
use std::sync::Arc;

use gpui::RenderImage;

/// Where none's picked. Never written to a person's file, so a change to it reaches everyone who
/// hasn't picked one.
pub const DEFAULT: &str = "/etc/backgrounds/endeavour.jpg";
/// The default in Light (Sea Ice), as OWN_LIGHT is OWN's; also a choice of its own.
pub const DEFAULT_LIGHT: &str = "/etc/backgrounds/sea-ice.jpg";
/// Also the default when Endeavour isn't installed (namios-bare).
pub const OWN: &str = "/etc/backgrounds/tray.svg";
/// Not offered as a separate choice.
pub const OWN_LIGHT: &str = "/etc/backgrounds/tray-light.svg";

pub fn default() -> &'static str {
    if Path::new(DEFAULT).exists() { DEFAULT } else { OWN }
}

pub const EFFECTS: &[&str] = &["dots", "blur", "mono", "dim"];

/// In memory only, so every renderer and cache key sees the effect; never written to a file.
pub fn with_effect(path: &str, effect: Option<&str>) -> String {
    match effect.filter(|e| EFFECTS.contains(e)) {
        Some(e) => format!("{path}#{e}"),
        None => path.to_string(),
    }
}

pub fn plain(path: &str) -> (&str, Option<&'static str>) {
    if let Some((picture, e)) = path.rsplit_once('#') {
        if let Some(e) = EFFECTS.iter().find(|x| **x == e) {
            return (picture, Some(e));
        }
    }
    (path, None)
}

pub fn named(path: &str) -> String {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest).to_string_lossy().into_owned(),
        _ => path.to_string(),
    }
}

pub fn shown(path: &str) -> String {
    let dark = crate::look::color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    let (picture, effect) = plain(path);
    with_effect(&shown_for(picture, dark), effect)
}

/// The one that comes with a design, or namiOS's where it isn't on this computer.
#[allow(dead_code)]
pub fn of_design(design: &crate::designs::Design) -> String {
    design.wallpaper.as_deref().map(named).filter(|w| Path::new(plain(w).0).exists()).unwrap_or_else(|| default().to_string())
}

/// Its own for Light: `<name>-light` beside it, for a drawing, and Cupertino's photo.
fn light_of(picture: &str) -> Option<String> {
    if picture == CUPERTINO {
        return Some(picture.replace(".jpg", "-light.jpg"));
    }
    Some(format!("{}-light.svg", picture.strip_suffix(".svg")?))
}

/// Links to Earthrise and, in Light, Clouds, which are choices already.
const CUPERTINO: &str = "/etc/backgrounds/cupertino.jpg";

/// Whether it's another's for Light, or another by another name, so not a choice of its own.
#[allow(dead_code)]
pub fn is_no_choice(picture: &str) -> bool {
    picture == CUPERTINO || light_of(CUPERTINO).as_deref() == Some(picture) || picture.strip_suffix("-light.svg").is_some_and(|name| Path::new(&format!("{name}.svg")).exists())
}

pub fn shown_for(picture: &str, dark: bool) -> String {
    shown_of(picture, dark, |p| Path::new(p).exists())
}

fn shown_of(picture: &str, dark: bool, here: impl Fn(&str) -> bool) -> String {
    let picture = if picture == DEFAULT && !here(DEFAULT) { OWN } else { picture };
    if picture == DEFAULT && !dark && here(DEFAULT_LIGHT) {
        return DEFAULT_LIGHT.into();
    }
    light_of(picture).filter(|light| !dark && here(light)).unwrap_or_else(|| picture.into())
}

#[allow(dead_code)] // Used by the desktop; Settings uses `preview`.
pub fn picture(path: &Path, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let mut filled = filled(path, width, height)?;
    // gpui expects BGRA.
    for pixel in filled.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(filled)])))
}

/// Photo render ~200 ms, cache load ~1 ms. Cached in ~/.cache/nami/wallpaper-previews.
#[allow(dead_code)] // Used by Settings.
pub fn preview(path: &Path, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let mut filled = preview_in(&cache_dir()?, path, width, height)?;
    // gpui expects BGRA.
    for pixel in filled.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(filled)])))
}

#[allow(dead_code)]
pub fn preview_kept(path: &Path, width: u32, height: u32) -> bool {
    let shown = std::path::PathBuf::from(shown(&path.to_string_lossy()));
    cache_dir().and_then(|c| preview_file(&c, &shown, width, height)).is_some_and(|f| f.is_file())
}

#[allow(dead_code)]
fn preview_in(cache: &Path, path: &Path, width: u32, height: u32) -> Option<image::RgbaImage> {
    let shown = std::path::PathBuf::from(shown(&path.to_string_lossy()));
    let keep = preview_file(cache, &shown, width, height);
    if let Some(made) = keep.as_deref().and_then(|k| image::open(k).ok()).map(|i| i.to_rgba8()).filter(|i| i.dimensions() == (width, height)) {
        return Some(made);
    }
    let made = exactly(&shown, width, height)?;
    if let Some(k) = keep {
        // Settings lists at most 24; 64 leaves room for the header's and changed images.
        keep_made(&k, &made, 64);
    }
    Some(made)
}

#[allow(dead_code)]
fn cache_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))
}

#[allow(dead_code)]
fn preview_file(cache: &Path, shown: &Path, width: u32, height: u32) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    // Bump when rendering changes to invalidate all previews.
    const MADE: u32 = 1;
    let whole = shown.to_string_lossy();
    let m = std::fs::metadata(plain(&whole).0).ok()?;
    let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (shown, m.len(), at, width, height, MADE).hash(&mut h);
    Some(cache.join("nami/wallpaper-previews").join(format!("{:016x}.png", h.finish())))
}

#[allow(dead_code)]
pub fn filled(path: &Path, width: u32, height: u32) -> Option<image::RgbaImage> {
    exactly(&std::path::PathBuf::from(shown(&path.to_string_lossy())), width, height)
}

/// No light/dark resolution. Effect results are cached via `kept`.
pub fn exactly(path: &Path, width: u32, height: u32) -> Option<image::RgbaImage> {
    let whole = path.to_string_lossy();
    let (picture, effect) = plain(&whole);
    let path = Path::new(picture);
    let keep = effect.and_then(|e| kept(path, e, width, height));
    if let Some(made) = keep.as_deref().and_then(|k| image::open(k).ok()).map(|i| i.to_rgba8()).filter(|i| i.dimensions() == (width, height)) {
        return Some(made);
    }
    let bytes = std::fs::read(path).ok()?;
    let made = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        drawn(&bytes, width, height)?
    } else {
        image::load_from_memory(&bytes).ok()?.resize_to_fill(width, height, image::imageops::FilterType::Triangle).to_rgba8()
    };
    let made = match effect {
        Some("dots") => dotted(&made),
        Some("blur") => blurred(&made),
        Some("mono") => mono(&made),
        Some("dim") => dimmed(&made),
        _ => made,
    };
    if let Some(k) = keep {
        keep_made(&k, &made, 12);
    }
    Some(made)
}

/// In ~/.cache/nami/wallpapers, so the desktop and lock screen don't redo it at each start.
fn kept(picture: &Path, effect: &str, width: u32, height: u32) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    const MADE: u32 = 1;
    let m = std::fs::metadata(picture).ok()?;
    let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let cache = std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (picture, m.len(), at, effect, width, height, MADE).hash(&mut h);
    Some(cache.join("nami/wallpapers").join(format!("{:016x}.png", h.finish())))
}

/// Atomic (temp file + rename); prunes the folder to the `most` newest PNGs.
fn keep_made(at: &Path, made: &image::RgbaImage, most: usize) {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let Some(dir) = at.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let part = at.with_extension(format!("png.{}", std::process::id()));
    let written = std::fs::File::create(&part).ok().and_then(|f| {
        made.write_with_encoder(PngEncoder::new_with_quality(std::io::BufWriter::new(f), CompressionType::Fast, FilterType::Adaptive)).ok()
    });
    if written.is_none() || std::fs::rename(&part, at).is_err() {
        let _ = std::fs::remove_file(&part);
        return;
    }
    let mut all: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "png")).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    all.sort();
    for (_, old) in all.iter().rev().skip(most) {
        let _ = std::fs::remove_file(old);
    }
}

/// Downscale 8×, blur, upscale: blurring at full size would take seconds.
pub fn blurred(picture: &image::RgbaImage) -> image::RgbaImage {
    use image::imageops::{blur, resize, FilterType};
    let (w, h) = picture.dimensions();
    let small = resize(picture, (w / 8).max(1), (h / 8).max(1), FilterType::Triangle);
    let small = blur(&small, 3.0);
    resize(&small, w, h, FilterType::CatmullRom)
}

pub fn mono(picture: &image::RgbaImage) -> image::RgbaImage {
    let mut out = picture.clone();
    for p in out.pixels_mut() {
        let [r, g, b, a] = p.0;
        let l = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
        let l = ((l - 128.) * 1.12 + 128.).clamp(0., 255.) as u8;
        p.0 = [l, l, l, a];
    }
    out
}

pub fn dimmed(picture: &image::RgbaImage) -> image::RgbaImage {
    let mut out = picture.clone();
    for p in out.pixels_mut() {
        for c in 0..3 {
            p.0[c] = (p.0[c] as f32 * 0.55) as u8;
        }
    }
    out
}

/// About 300 dots along the longer side (cells at least 4 px), so spacing is similar on any screen.
pub fn dotted(picture: &image::RgbaImage) -> image::RgbaImage {
    let (w, h) = picture.dimensions();
    let cell = ((w.max(h) as f32 / 300.).round() as u32).max(4);
    let mut out = image::RgbaImage::from_pixel(w, h, image::Rgba([7, 8, 11, 255]));
    for cy in (0..h).step_by(cell as usize) {
        for cx in (0..w).step_by(cell as usize) {
            let (x1, y1) = ((cx + cell).min(w), (cy + cell).min(h));
            let mut sum = [0u64; 3];
            for y in cy..y1 {
                for x in cx..x1 {
                    let p = picture.get_pixel(x, y).0;
                    for c in 0..3 {
                        sum[c] += p[c] as u64;
                    }
                }
            }
            let n = ((x1 - cx) * (y1 - cy)) as u64;
            let mean = sum.map(|v| v as f32 / n as f32);
            let light = (0.2126 * mean[0] + 0.7152 * mean[1] + 0.0722 * mean[2]) / 255.;
            let ground = mean.map(|v| 7. + v * 0.10);
            let dot = mean.map(|v| (v * 1.22 + 6.).min(255.));
            let radius = cell as f32 * (0.30 + 0.17 * light.sqrt());
            let (mx, my) = (cx as f32 + cell as f32 / 2., cy as f32 + cell as f32 / 2.);
            for y in cy..y1 {
                for x in cx..x1 {
                    let d = ((x as f32 + 0.5 - mx).powi(2) + (y as f32 + 0.5 - my).powi(2)).sqrt();
                    let cover = (radius - d + 0.5).clamp(0., 1.);
                    let c = |i: usize| (ground[i] + (dot[i] - ground[i]) * cover).round() as u8;
                    out.put_pixel(x, y, image::Rgba([c(0), c(1), c(2), 255]));
                }
            }
        }
    }
    out
}

fn drawn(bytes: &[u8], width: u32, height: u32) -> Option<image::RgbaImage> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = (width as f32 / size.width()).max(height as f32 / size.height());
    let at = tiny_skia::Transform::from_translate((width as f32 - size.width() * scale) / 2., (height as f32 - size.height() * scale) / 2.).pre_scale(scale, scale);
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(&tree, at, &mut pixmap.as_mut());
    image::RgbaImage::from_raw(width, height, pixmap.take())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wallpaper_in_the_home_folder() {
        let home = std::env::var("HOME").unwrap_or_default();
        assert_eq!(super::named("~/Pictures/Fjord.jpg"), format!("{home}/Pictures/Fjord.jpg"));
        assert_eq!(super::named("/etc/backgrounds/endeavour.jpg"), "/etc/backgrounds/endeavour.jpg");
    }

    #[test]
    fn endeavour_to_start_with_sea_ice_in_light_and_namios_own_without_it() {
        use super::{shown_of, DEFAULT, DEFAULT_LIGHT, OWN, OWN_LIGHT};
        let all = |_: &str| true;
        assert_eq!((DEFAULT, DEFAULT_LIGHT), ("/etc/backgrounds/endeavour.jpg", "/etc/backgrounds/sea-ice.jpg"));
        assert_eq!((shown_of(DEFAULT, true, all).as_str(), shown_of(DEFAULT, false, all).as_str()), (DEFAULT, DEFAULT_LIGHT));
        // Sea Ice, picked: in Dark too.
        assert_eq!(shown_of(DEFAULT_LIGHT, true, all), DEFAULT_LIGHT);
        // Without Sea Ice: Endeavour in Light.
        assert_eq!(shown_of(DEFAULT, false, |p: &str| p != DEFAULT_LIGHT), DEFAULT);
        assert_eq!((shown_of(OWN, true, all).as_str(), shown_of(OWN, false, all).as_str()), (OWN, OWN_LIGHT));
        let bare = |p: &str| p != DEFAULT;
        assert_eq!((shown_of(DEFAULT, true, bare).as_str(), shown_of(DEFAULT, false, bare).as_str()), (OWN, OWN_LIGHT));
        assert_eq!(shown_of("/home/ada/Pictures/Fjord.jpg", false, bare), "/home/ada/Pictures/Fjord.jpg");
        assert_eq!((shown_of("/etc/backgrounds/poster.svg", true, all).as_str(), shown_of("/etc/backgrounds/poster.svg", false, all).as_str()), ("/etc/backgrounds/poster.svg", "/etc/backgrounds/poster-light.svg"));
        assert_eq!(super::default(), if std::path::Path::new(DEFAULT).exists() { DEFAULT } else { OWN });
    }

    #[test]
    fn dots_keep_the_picture_and_its_colours() {
        use super::{dotted, plain};
        use std::path::Path;
        let mut p = image::RgbaImage::from_pixel(3000, 1500, image::Rgba([255, 255, 255, 255]));
        for y in 0..1500 {
            for x in 1500..3000 {
                p.put_pixel(x, y, image::Rgba([60, 80, 120, 255]));
            }
        }
        let d = dotted(&p);
        assert_eq!(d.dimensions(), (3000, 1500));
        assert!(d.get_pixel(5, 5).0[..3].iter().all(|c| *c > 230));
        assert!(d.get_pixel(0, 0).0[0] < 60);
        let s = d.get_pixel(1505, 5).0;
        assert!(s[2] > s[0] && s[2] > 100, "{s:?}");
        assert_eq!(plain("/a/b.png#dots"), ("/a/b.png", Some("dots")));
        assert_eq!(plain("/a/b#c.png"), ("/a/b#c.png", None));
        assert_eq!(plain("/a/b.png"), ("/a/b.png", None));
        assert_eq!(super::with_effect("/a/b.png", Some("blur")), "/a/b.png#blur");
        assert_eq!(super::with_effect("/a/b.png", Some("sparkles")), "/a/b.png");
        for e in super::EFFECTS {
            let made = super::exactly(std::path::Path::new(&format!("{}/x.png#{e}", std::env::temp_dir().display())), 1, 1);
            assert!(made.is_none());
        }
        let dir = std::env::temp_dir().join(format!("nami-wall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("w.png");
        image::RgbaImage::from_pixel(64, 40, image::Rgba([40, 90, 160, 255])).save(&src).unwrap();
        // SAFETY: this is the only test that reads XDG_CACHE_HOME.
        unsafe { std::env::set_var("XDG_CACHE_HOME", &dir) };
        let first = super::exactly(Path::new(&format!("{}#dim", src.display())), 32, 20).unwrap();
        let kept = std::fs::read_dir(dir.join("nami/wallpapers")).unwrap().count();
        let again = super::exactly(Path::new(&format!("{}#dim", src.display())), 32, 20).unwrap();
        assert_eq!((kept, first.as_raw() == again.as_raw()), (1, true));
        let cache = dir.join("previews");
        let made = super::preview_in(&cache, &src, 16, 10).unwrap();
        let folder = cache.join("nami/wallpaper-previews");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(super::preview_in(&cache, &src, 16, 10).unwrap().as_raw(), made.as_raw());
        std::thread::sleep(std::time::Duration::from_millis(20));
        image::RgbaImage::from_pixel(64, 40, image::Rgba([200, 30, 30, 255])).save(&src).unwrap();
        let changed = super::preview_in(&cache, &src, 16, 10).unwrap();
        assert_eq!((changed.get_pixel(8, 5).0[0], std::fs::read_dir(&folder).unwrap().count()), (200, 2));
        let _ = std::fs::remove_dir_all(&dir);
        for f in [super::blurred, super::mono, super::dimmed] {
            assert_eq!(f(&p).dimensions(), (3000, 1500));
        }
    }
}

/// Renders the site's effect samples: `WALL_IN=… WALL_OUT=x.png WALL_W=2400 WALL_H=1350
/// WALL_EFFECT=dots cargo test --bin nami-desktop sample::render -- --ignored`.
#[cfg(test)]
mod sample {
    #[test]
    #[ignore]
    fn render() {
        let (i, o) = (std::env::var("WALL_IN").unwrap(), std::env::var("WALL_OUT").unwrap());
        super::exactly(std::path::Path::new(&format!("{i}#{}", std::env::var("WALL_EFFECT").unwrap_or("dots".into()))), std::env::var("WALL_W").map_or(2880, |w| w.parse().unwrap()), std::env::var("WALL_H").map_or(1800, |h| h.parse().unwrap())).unwrap().save(o).unwrap();
    }
}
