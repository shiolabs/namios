//! Dominant colour of album art: the most common saturated hue, lightened for a black background.

use std::path::Path;

/// 0xrrggbb; None if essentially grey.
pub fn of(file: &Path) -> Option<u32> {
    let picture = image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let small = picture.thumbnail(32, 32).to_rgb8();
    let pixels: Vec<[u8; 3]> = small.pixels().map(|p| p.0).collect();
    from_pixels(&pixels)
}

pub fn from_pixels(pixels: &[[u8; 3]]) -> Option<u32> {
    const HUES: usize = 12;
    let mut weight = [0f32; HUES];
    let mut sum = [[0f32; 3]; HUES];
    for p in pixels {
        let [r, g, b] = p.map(|c| c as f32 / 255.);
        let (h, s, v) = hsv(r, g, b);
        if s < 0.2 || v < 0.2 {
            continue;
        }
        let bin = ((h / 360. * HUES as f32) as usize).min(HUES - 1);
        let w = s * v;
        weight[bin] += w;
        for (c, x) in sum[bin].iter_mut().zip([r, g, b]) {
            *c += x * w;
        }
    }
    let best = (0..HUES).max_by(|a, b| weight[*a].total_cmp(&weight[*b])).filter(|b| weight[*b] > 0.)?;
    // Under 2% coloured: a grey picture with specks.
    if weight[best] < pixels.len() as f32 * 0.02 {
        return None;
    }
    let [r, g, b] = sum[best].map(|c| c / weight[best]);
    let (h, s, l) = hsl(r, g, b);
    // Visible on black without going neon.
    let (r, g, b) = from_hsl(h, s.clamp(0.45, 0.8), l.clamp(0.58, 0.72));
    Some(((r * 255.).round() as u32) << 16 | ((g * 255.).round() as u32) << 8 | (b * 255.).round() as u32)
}

fn hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0. {
        0.
    } else if max == r {
        60. * (((g - b) / d).rem_euclid(6.))
    } else if max == g {
        60. * ((b - r) / d + 2.)
    } else {
        60. * ((r - g) / d + 4.)
    };
    (h, if max == 0. { 0. } else { d / max }, max)
}

fn hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let (h, _, _) = hsv(r, g, b);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.;
    let s = if max == min { 0. } else { (max - min) / (1. - (2. * l - 1.).abs()) };
    (h, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - ((h / 60.).rem_euclid(2.) - 1.).abs());
    let m = l - c / 2.;
    let (r, g, b) = match (h / 60.) as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    (r + m, g + m, b + m)
}

#[cfg(test)]
mod tests {
    use super::from_pixels;

    #[test]
    fn a_covers_colour_is_what_most_of_it_is() {
        let mut pixels = vec![[150, 20, 30]; 600];
        pixels.extend(vec![[30, 40, 160]; 200]);
        pixels.extend(vec![[128, 128, 128]; 224]);
        let c = from_pixels(&pixels).unwrap();
        let (r, g, b) = (c >> 16, c >> 8 & 0xff, c & 0xff);
        assert!(r > 180 && g < 120 && b < 140, "{c:06x}");
    }

    #[test]
    fn greys_have_none() {
        assert_eq!(from_pixels(&vec![[40, 40, 40]; 100]), None);
        assert_eq!(from_pixels(&vec![[230, 230, 228]; 100]), None);
        assert_eq!(from_pixels(&[]), None);
    }
}
