//! A component's pictures (`image.show`): a file in its folder, one a command sent with a view it
//! shows, or one at an address whose host its file names.

use std::io::Cursor;
use std::sync::Arc;

use gpui::RenderImage;

use crate::component_files::Component;
use crate::component_run::PICTURE;

/// The largest side one can have, and what it's made smaller to: twice the widest place.
const SIDE: u32 = 8000;
const KEPT: u32 = 1280;
const AT_ONCE: usize = 4;
/// An app's icon.
const ICON: u32 = 256;

/// A window's picture where there's no desktop to take one.
const SAMPLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 100"><rect width="160" height="100" fill="#f6f7f9"/><rect width="44" height="100" fill="#e6e9ee"/><g fill="#c3cad4"><rect x="8" y="16" width="26" height="4" rx="2"/><rect x="8" y="26" width="20" height="4" rx="2"/><rect x="8" y="36" width="24" height="4" rx="2"/><rect x="56" y="12" width="48" height="6" rx="3"/></g><g fill="#dde1e7"><rect x="56" y="28" width="92" height="28" rx="4"/><rect x="56" y="64" width="92" height="4" rx="2"/><rect x="56" y="74" width="80" height="4" rx="2"/><rect x="56" y="84" width="60" height="4" rx="2"/></g></svg>"##;

/// One that's shown, with its width and height.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub ratio: f32,
}

fn bytes(component: &Component, from: &str) -> Result<Vec<u8>, String> {
    let program = component.program.as_ref().ok_or("the component doesn't run")?;
    if from.contains("://") {
        return crate::component_run::picture(from, &program.access.network);
    }
    if from.starts_with("window:") {
        // (Its name alone is no access: any component could make one up.)
        if !program.access.desktop.iter().any(|d| d == "windows.previews") {
            return Err("it needs windows.previews".into());
        }
        if crate::component_desktop::picture(from).is_none() {
            return Ok(SAMPLE.into());
        }
    }
    if from.starts_with("clip:") && !program.access.desktop.iter().any(|d| d == "clipboard.history") {
        return Err("it needs clipboard.history".into());
    }
    if crate::component_desktop::is_picture(from) {
        let file = crate::component_desktop::picture(from).ok_or("the desktop has no such picture")?;
        return std::fs::read(file).map_err(|e| e.to_string());
    }
    if let Some(sent) = program.pictures.get(from) {
        return Ok(sent.clone());
    }
    let missing = || "there's no such file in the component's folder".to_string();
    if component.dir.as_os_str().is_empty() {
        return Err(missing());
    }
    let dir = std::fs::canonicalize(&component.dir).map_err(|_| missing())?;
    let file = std::fs::canonicalize(dir.join(from)).ok().filter(|f| f.starts_with(&dir)).ok_or_else(missing)?;
    let m = std::fs::metadata(&file).map_err(|_| missing())?;
    if !m.is_file() || m.len() > PICTURE {
        return Err(format!("it's larger than {} MB, or no file", PICTURE / 1024 / 1024));
    }
    std::fs::read(file).map_err(|e| e.to_string())
}

pub fn read(component: &Component, from: &str) -> Result<Picture, String> {
    let bytes = bytes(component, from)?;
    let read = decode(&bytes);
    // Icons of apps and of notifications are SVG too. Never one of the component's own.
    if read.is_err() && ["app:", "note:", "window:"].iter().any(|k| from.starts_with(k)) {
        return crate::pictures::drawn(&bytes, ICON).map(shown).ok_or_else(|| "it can't be drawn".into());
    }
    read
}

fn decode(bytes: &[u8]) -> Result<Picture, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(SIDE), Some(SIDE), Some(128 * 1024 * 1024));
    reader.limits(limits);
    let mut picture = reader.decode().map_err(|_| "it isn't a PNG, JPEG or WebP picture, or it's too large".to_string())?;
    if picture.width() > KEPT || picture.height() > KEPT {
        picture = picture.thumbnail(KEPT, KEPT);
    }
    Ok(shown(picture.to_rgba8()))
}

fn shown(mut picture: image::RgbaImage) -> Picture {
    // (gpui's are BGRA.)
    picture.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    let ratio = picture.width().max(1) as f32 / picture.height().max(1) as f32;
    Picture { image: Arc::new(RenderImage::new(vec![image::Frame::new(picture)])), ratio }
}

/// The middle of it, in the shape of the box it's drawn in: gpui draws one of another shape past
/// the box's edges and rounds the corners there.
pub fn cut(p: &Picture, ratio: f32) -> Option<Arc<RenderImage>> {
    let (size, bytes) = (p.image.size(0), p.image.as_bytes(0)?);
    let (w, h) = (size.width.0 as u32, size.height.0 as u32);
    let (cw, ch) = if p.ratio > ratio { (((h as f32 * ratio).round() as u32).clamp(1, w), h) } else { (w, ((w as f32 / ratio).round() as u32).clamp(1, h)) };
    if cw.abs_diff(w) <= 1 && ch.abs_diff(h) <= 1 {
        return None;
    }
    let whole = image::RgbaImage::from_raw(w, h, bytes.to_vec())?;
    let part = image::imageops::crop_imm(&whole, (w - cw) / 2, (h - ch) / 2, cw, ch).to_image();
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(part)])))
}

/// Reads them beside each other and tells of each.
pub fn all(component: Component, from: Vec<String>, tell: impl Fn(String, Result<Picture, String>) + Clone + Send + 'static) {
    let left = Arc::new(std::sync::Mutex::new(from));
    for _ in 0..AT_ONCE.min(left.lock().unwrap().len()) {
        let (component, left, tell) = (component.clone(), left.clone(), tell.clone());
        std::thread::spawn(move || {
            loop {
                let Some(from) = left.lock().unwrap().pop() else { return };
                let read = read(&component, &from);
                tell(from, read);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component_files::{From, Program};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn only_from_its_folder_what_was_sent_or_a_host_it_names() {
        let top = std::env::temp_dir().join(format!("nami-component-image-{}", std::process::id()));
        let dir = top.join("component");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(top.join("outside.png"), png(4, 4)).unwrap();
        std::fs::write(dir.join("in.png"), png(40, 20)).unwrap();
        std::fs::write(dir.join("words.png"), "not a picture").unwrap();
        std::os::unix::fs::symlink(top.join("outside.png"), dir.join("link.png")).unwrap();
        let mut component = Component { id: "a".into(), name: "A".into(), about: String::new(), dir, program: Some(Program::default()), from: From::Own };
        let why = |p: &Component, from: &str| read(p, from).map(|p| p.ratio).unwrap_err();
        assert_eq!(read(&component, "in.png").map(|p| p.ratio).unwrap(), 2.);
        for from in ["../outside.png", "link.png", "/etc/hostname", "none.png"] {
            assert_eq!(why(&component, from), "there's no such file in the component's folder");
        }
        assert!(why(&component, "words.png").contains("isn't a PNG"));
        assert!(why(&component, "https://example.com/a.png").contains("isn't a host its file names"));
        component.dir = Default::default();
        component.program.as_mut().unwrap().pictures = Arc::new([("sent.png".to_string(), png(9, 9))].into());
        assert!(read(&component, "sent.png").is_ok() && read(&component, "in.png").is_err());
        // A window's needs its access, and is a drawing where there's no desktop.
        assert_eq!(why(&component, "window:1:1"), "it needs windows.previews");
        component.program.as_mut().unwrap().access.desktop.push("windows.previews".into());
        assert_eq!(read(&component, "window:1:1").map(|p| p.ratio).unwrap(), 1.6);
        assert_eq!(why(&component, "clip:1"), "it needs clipboard.history");
        let sample = read(&component, "window:1:1").unwrap();
        assert!(cut(&sample, 1.6).is_none());
        let square = cut(&sample, 1.).unwrap().size(0);
        assert!(square.width == square.height && square.height == sample.image.size(0).height);
        assert_eq!(cut(&sample, 4.).unwrap().size(0).width, sample.image.size(0).width);
        std::fs::remove_dir_all(top).unwrap();
        // One that says it's huge isn't read, and a large one is made smaller.
        assert!(decode(&png(SIDE + 1, 1)).is_err());
        assert_eq!(decode(&png(2560, 1280)).map(|p| p.image.size(0).width.0).unwrap(), KEPT as i32);
    }
}
