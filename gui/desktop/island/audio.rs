//! Audio levels for the island's visualiser: seven bands from the default output's monitor
//! (`pw-record` with `stream.capture.sink`, which the bar never treats as microphone use).
//! Capture stops 1.5 s after the last `bands` call.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const BANDS: usize = 7;
/// Hz.
const CENTRES: [f32; BANDS] = [60., 150., 380., 900., 2000., 4200., 8000.];
const RATE: f32 = 22050.;
/// 1/30 s at `RATE`.
const CHUNK: usize = 735;

static LEVELS: [AtomicU32; BANDS] = [const { AtomicU32::new(0) }; BANDS];
/// Ms since `epoch()`.
static ASKED: AtomicU64 = AtomicU64::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// Ms since `epoch()` (0: never); retried after 30 s.
static FAILED: AtomicU64 = AtomicU64::new(0);
static HEARD: AtomicBool = AtomicBool::new(false);

fn epoch() -> Instant {
    static AT: OnceLock<Instant> = OnceLock::new();
    *AT.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64 + 1
}

/// Levels 0 to 1, and whether they are real; starts capture if needed.
pub fn bands() -> ([f32; BANDS], bool) {
    ASKED.store(now_ms(), Ordering::Relaxed);
    let failed = FAILED.load(Ordering::Relaxed);
    if !RUNNING.load(Ordering::Relaxed) && (failed == 0 || now_ms() - failed > 30_000) && !RUNNING.swap(true, Ordering::Relaxed) {
        std::thread::spawn(listen);
    }
    let mut out = [0.; BANDS];
    for (o, l) in out.iter_mut().zip(LEVELS.iter()) {
        *o = l.load(Ordering::Relaxed) as f32 / 1000.;
    }
    (out, HEARD.load(Ordering::Relaxed))
}

/// RBJ biquad band-pass (constant 0 dB peak gain).
#[derive(Clone, Copy)]
struct Band {
    b0: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Band {
    fn at(centre: f32, q: f32) -> Band {
        let w = std::f32::consts::TAU * centre / RATE;
        let alpha = w.sin() / (2. * q);
        let a0 = 1. + alpha;
        Band { b0: alpha / a0, b2: -alpha / a0, a1: -2. * w.cos() / a0, a2: (1. - alpha) / a0, x1: 0., x2: 0., y1: 0., y2: 0. }
    }

    fn take(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        (self.x2, self.x1, self.y2, self.y1) = (self.x1, x, self.y1, y);
        y
    }
}

/// +2 dB per band upward for music's weaker highs.
pub fn db_of(mean_square: f32, band: usize) -> f32 {
    if mean_square <= 1e-12 {
        return -120.;
    }
    10. * mean_square.log10() + 2. * band as f32
}

/// Over the 30 dB below the recent loudest band, so quiet playback moves as much as loud.
pub fn level_of(db: f32, loudest: f32) -> f32 {
    if db < -70. {
        return 0.;
    }
    ((db - (loudest - 30.)) / 30.).clamp(0., 1.)
}

fn listen() {
    let child = std::process::Command::new("pw-record")
        .args(["--raw", "--rate", "22050", "--channels", "1", "--format", "s16", "--latency", "30ms"])
        .args(["-P", "{ stream.capture.sink = true node.name = \"nami-island-level\" application.name = \"namiOS\" media.name = \"The island's visualiser\" node.description = \"namiOS: the island's visualiser\" }", "-"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        FAILED.store(now_ms(), Ordering::Relaxed);
        RUNNING.store(false, Ordering::Relaxed);
        return;
    };
    let Some(mut out) = child.stdout.take() else {
        let _ = child.kill();
        RUNNING.store(false, Ordering::Relaxed);
        return;
    };
    let mut bands: Vec<Band> = CENTRES.iter().map(|c| Band::at(*c, 1.1)).collect();
    let mut chunk = vec![0u8; CHUNK * 2];
    let started = Instant::now();
    let mut any = false;
    // Decays 6 dB/s.
    let mut loudest = -40f32;
    loop {
        if now_ms().saturating_sub(ASKED.load(Ordering::Relaxed)) > 1500 {
            break;
        }
        if out.read_exact(&mut chunk).is_err() {
            if !any {
                FAILED.store(now_ms(), Ordering::Relaxed);
            }
            break;
        }
        any = true;
        let mut power = [0f32; BANDS];
        for s in chunk.chunks_exact(2) {
            let x = f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.;
            for (p, band) in power.iter_mut().zip(bands.iter_mut()) {
                let y = band.take(x);
                *p += y * y;
            }
        }
        let dbs: Vec<f32> = power.iter().enumerate().map(|(i, p)| db_of(p / CHUNK as f32, i)).collect();
        loudest = dbs.iter().copied().fold(loudest - 0.2, f32::max).max(-40.);
        for (i, db) in dbs.iter().enumerate() {
            LEVELS[i].store((level_of(*db, loudest) * 1000.) as u32, Ordering::Relaxed);
        }
        if !HEARD.load(Ordering::Relaxed) && started.elapsed() > Duration::from_millis(60) {
            HEARD.store(true, Ordering::Relaxed);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    for l in &LEVELS {
        l.store(0, Ordering::Relaxed);
    }
    HEARD.store(false, Ordering::Relaxed);
    RUNNING.store(false, Ordering::Relaxed);
}

pub fn made_up(t: f32) -> [f32; BANDS] {
    let mut out = [0.; BANDS];
    for (i, o) in out.iter_mut().enumerate() {
        let f = i as f32;
        let a = (t * (2.1 + f * 0.73) + f * 1.7).sin();
        let b = (t * (3.7 + f * 0.41) + f * 0.6).sin();
        let beat = (t * 4.4).sin().max(0.).powi(6) * (1. - f / BANDS as f32);
        *o = (0.42 + 0.22 * a + 0.14 * b + 0.3 * beat - f * 0.03).clamp(0.08, 1.);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_heard_in_its_own_band() {
        let mut bands: Vec<Band> = CENTRES.iter().map(|c| Band::at(*c, 1.1)).collect();
        let mut power = [0f32; BANDS];
        for n in 0..(RATE as usize / 4) {
            let x = 0.25 * (std::f32::consts::TAU * 900. * n as f32 / RATE).sin();
            for (p, band) in power.iter_mut().zip(bands.iter_mut()) {
                let y = band.take(x);
                *p += y * y;
            }
        }
        let loudest = (0..BANDS).max_by(|a, b| power[*a].total_cmp(&power[*b])).unwrap();
        assert_eq!(loudest, 3, "{power:?}");
        assert!(power[0] < power[3] / 50., "{power:?}");
    }

    #[test]
    fn levels_from_nothing_to_all() {
        assert_eq!(level_of(db_of(0., 0), -10.), 0.);
        assert_eq!(level_of(db_of(1e-9, 0), -10.), 0.);
        assert_eq!(level_of(db_of(0.1, 0), -10.), 1.);
        assert!((0.4..0.6).contains(&level_of(db_of(1e-4, 0), -25.)));
        assert!(made_up(1.3).iter().all(|v| (0.08..=1.).contains(v)));
    }
}
