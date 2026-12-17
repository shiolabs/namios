//! AirPods: island announcements, the card, ear detection, noise control and Lower Volume When You Speak.
//!
//! Parts: `hear` (BlueZ and AAP thread), `ads` (advertisements), `aap` (connected protocol),
//! `bluez` (BlueZ calls), `card` (the card). Drawings live in `crate::pods_art`.
//! Costs nothing without paired Apple headphones: BlueZ signals only arrive on changes.

mod aap;
mod ads;
mod bluez;
mod card;
mod hear;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Entity, Global};

pub use crate::pods_art::{Ink, ring};
use crate::pods::{Noise, Pods};
use hear::{Do, Heard};

const ADS_FOR: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, Debug)]
pub enum Pairing {
    Idle,
    /// Case button held while discovering, then pairing.
    Looking,
    Failed(String),
}

/// Resumes after reinsertion only if this paused it.
#[derive(Default, Debug)]
pub struct Ears {
    was: Option<u8>,
    /// Buds in when a removal paused playback.
    paused: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Media {
    Pause,
    Play,
}

impl Ears {
    pub fn heard(&mut self, now: u8, playing: bool) -> Option<Media> {
        let was = self.was.replace(now)?;
        if playing && self.paused.is_some() && now >= was {
            // Resumed manually: no longer ours to resume.
            self.paused = None;
        }
        if now < was && playing {
            self.paused = Some(was);
            return Some(Media::Pause);
        }
        if self.paused.is_some_and(|before| now >= before && now > was) {
            self.paused = None;
            return Some(Media::Play);
        }
        None
    }
}

/// AirPods report the speech level; the host does the ducking.
#[derive(Default, Debug)]
pub struct Duck {
    was: Option<f32>,
}

/// Fraction of the original volume.
const DUCKED: f32 = 0.35;

impl Duck {
    /// `level`: 1–2 started talking, 8–9 stopped.
    pub fn speaking(&mut self, level: u8, volume: f32) -> Option<f32> {
        match level {
            1 | 2 if self.was.is_none() => {
                self.was = Some(volume);
                Some(volume * DUCKED)
            }
            8.. => self.was.take(),
            _ => None,
        }
    }

    pub fn restore(&mut self) -> Option<f32> {
        self.was.take()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Nearby {
    pub ad: ads::Ad,
    pub at: Instant,
}

pub struct AirPods {
    pub all: Vec<Pods>,
    known: Vec<bluez::Known>,
    pub nearby: Option<Nearby>,
    /// Addresses whose AAP channel is open.
    links: HashSet<String>,
    ears: HashMap<String, Ears>,
    /// The player reports our pause with a short delay.
    paused_at: Option<Instant>,
    /// Lowest battery step already warned about (20, then 10).
    warned: HashMap<String, u32>,
    pub pairing: Pairing,
    /// Pairs already connected at startup aren't announced.
    listed: bool,
    ask: Sender<Do>,
}

pub struct Shared(pub Entity<AirPods>);
impl Global for Shared {}

fn shared(cx: &App) -> Option<Entity<AirPods>> {
    cx.try_global::<Shared>().map(|s| s.0.clone())
}

pub fn entity(cx: &App) -> Option<Entity<AirPods>> {
    shared(cx)
}

fn settings(cx: &App) -> crate::settings::AirPods {
    cx.try_global::<crate::settings::Now>().map_or(crate::settings::AirPods { pause: true }, |s| s.0.read(cx).airpods)
}

pub fn start(cx: &mut App) {
    if let Some(file) = crate::pods::file() {
        let _ = std::fs::remove_file(file);
    }
    let (tell, mut heard) = futures::channel::mpsc::unbounded::<Heard>();
    let ask = hear::start(tell);
    let pods = cx.new(|_| AirPods {
        all: Vec::new(),
        known: Vec::new(),
        nearby: None,
        links: HashSet::new(),
        ears: HashMap::new(),
        paused_at: None,
        warned: HashMap::new(),
        pairing: Pairing::Idle,
        listed: false,
        ask,
    });
    cx.set_global(Shared(pods.clone()));
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(what) = heard.next().await {
            let _ = cx.update(|cx| heard_now(&pods, what, cx));
        }
    })
    .detach();
}

fn ask(what: Do, cx: &App) {
    if let Some(p) = shared(cx) {
        let _ = p.read(cx).ask.send(what);
    }
}

pub fn connected(cx: &App) -> Option<Pods> {
    shared(cx).and_then(|p| p.read(cx).all.iter().find(|p| p.connected).cloned())
}

/// Matched by the output's Bluetooth address.
pub fn playing_on(bluez: Option<[u8; 6]>, cx: &App) -> Option<Pods> {
    let address = crate::system::address_said(bluez?);
    crate::pods::playing_on(&shared(cx)?.read(cx).all, Some(&address)).cloned()
}

pub fn glyph_on(bluez: Option<[u8; 6]>, cx: &App) -> Option<&'static str> {
    playing_on(bluez, cx).map(|p| crate::pods::glyph(&p.kind()))
}

/// Paired AirPods get the AirPods announcement instead of the generic Bluetooth one.
pub fn knows(path: &str, cx: &App) -> bool {
    shared(cx).is_some_and(|p| p.read(cx).known.iter().any(|k| k.path == path && k.paired))
}

pub fn set_noise(address: &str, mode: Noise, cx: &mut App) {
    ask(Do::Send { address: address.to_string(), packet: aap::noise(mode) }, cx);
    changed(address, |p| p.noise = Some(mode), cx);
}

pub fn set_conversation(address: &str, on: bool, cx: &mut App) {
    ask(Do::Send { address: address.to_string(), packet: aap::conversation(on) }, cx);
    changed(address, |p| p.conversation = Some(on), cx);
    if !on {
        undo_duck();
    }
}

pub fn rename(address: &str, name: &str, cx: &mut App) {
    let name = name.trim();
    if !name.is_empty() {
        ask(Do::Rename { address: address.to_string(), name: name.to_string() }, cx);
        changed(address, |p| p.name = name.to_string(), cx);
    }
}

pub fn connect(address: &str, cx: &App) {
    ask(Do::Connect(address.to_string()), cx);
}

pub fn pair(cx: &mut App) {
    let Some(p) = shared(cx) else { return };
    p.update(cx, |p, cx| {
        p.pairing = Pairing::Looking;
        cx.notify();
    });
    ask(Do::Pair, cx);
}

/// Applied locally right away; the device confirms later.
fn changed(address: &str, change: impl FnOnce(&mut Pods), cx: &mut App) {
    let Some(p) = shared(cx) else { return };
    p.update(cx, |p, cx| {
        if let Some(pods) = p.all.iter_mut().find(|p| p.address == address) {
            change(pods);
            cx.notify();
        }
        p.say();
    });
}

pub fn show_card(cx: &mut App) {
    let Some(p) = shared(cx) else { return };
    let address = {
        let p = p.read(cx);
        p.all.iter().find(|p| p.connected).or(p.all.first()).map(|p| p.address.clone())
    };
    if address.is_some() {
        card::open(address, cx);
    }
}

/// `nami-desktop airpods`: `noise`, `conversation`, `rename`, `forget`, `connect`, `pair`, `card`,
/// `close`, `low`; for tests `ad <hex>`, `fake-connected [model] [l] [r] [case]`, `fake-gone`.
pub fn told(what: &str, cx: &mut App) {
    let words: Vec<&str> = what.split_whitespace().collect();
    let first_connected = || connected(cx).map(|p| p.address);
    let address = |at: usize| words.get(at).map(|w| w.to_string()).or_else(first_connected);
    match words.first().copied() {
        Some("noise") => {
            if let (Some(mode), Some(a)) = (words.get(1).and_then(|w| Noise::of_word(w)), address(2)) {
                set_noise(&a, mode, cx);
            }
        }
        Some("conversation") => {
            if let Some(a) = address(2) {
                set_conversation(&a, words.get(1) == Some(&"on"), cx);
            }
        }
        Some("rename") if words.len() > 2 => rename(words[1], &words[2..].join(" "), cx),
        Some("forget") if words.len() > 1 => ask(Do::Forget(words[1].to_string()), cx),
        Some("connect") if words.len() > 1 => connect(words[1], cx),
        Some("pair") => {
            card::open(None, cx);
            pair(cx);
        }
        Some("card") => show_card(cx),
        Some("low") => {
            let percent = words.get(1).and_then(|w| w.parse().ok()).unwrap_or(10);
            let p = connected(cx).unwrap_or(Pods { name: "AirPods Pro".into(), model: 0x2014, ..Pods::default() });
            crate::notifications::post("AirPods", crate::pods::low_said(&p, percent), String::new(), crate::pods_art::note_picture(&p.kind()), cx);
        }
        Some("close") => card::close(cx),
        Some("fake-connected") => {
            if let Some(p) = shared(cx) {
                let fake = fake_pods(&words[1..]);
                p.update(cx, |p, cx| {
                    p.all.retain(|p| p.address != FAKE);
                    p.all.insert(0, fake);
                    cx.notify();
                });
            }
        }
        Some("fake-gone") => {
            if let Some(p) = shared(cx) {
                p.update(cx, |p, cx| {
                    p.all.retain(|p| p.address != FAKE);
                    cx.notify();
                });
            }
        }
        Some("ad") => {
            if let (Some(ad), Some(p)) = (bytes_of(words.get(1).copied().unwrap_or("")).as_deref().and_then(ads::parse), shared(cx)) {
                heard_now(&p, Heard::Ad(ad), cx);
            }
        }
        _ => {}
    }
}

/// Never a real BlueZ address.
const FAKE: &str = "00:00:00:00:00:00";

/// Hex model; `+` charging, `-` unknown.
fn fake_pods(words: &[&str]) -> Pods {
    let charge = |at: usize, or: Option<crate::pods::Charge>| match words.get(at) {
        Some(&"-") => None,
        Some(w) => w.trim_end_matches('+').parse().ok().map(|percent: u32| crate::pods::Charge { percent: percent.min(100), charging: w.ends_with('+') }),
        None => or,
    };
    let c = |percent, charging| Some(crate::pods::Charge { percent, charging });
    let model = words.first().and_then(|w| u16::from_str_radix(w, 16).ok()).unwrap_or(0x2014);
    let kind = crate::pods::model(model);
    let over_ear = kind.shape == crate::pods::Shape::OverEar;
    Pods {
        address: FAKE.into(),
        name: "Ada's AirPods Pro".into(),
        model,
        connected: true,
        left: if over_ear { None } else { charge(1, c(80, false)) },
        right: if over_ear { None } else { charge(2, c(83, false)) },
        case: if over_ear { None } else { charge(3, c(40, true)) },
        single: if over_ear { charge(1, c(80, false)) } else { None },
        noise: crate::pods::noise_of(&kind, None).contains(&Noise::Transparency).then_some(Noise::Transparency),
        conversation: kind.conversation.then_some(true),
        in_ear: 2,
    }
}

fn bytes_of(hex: &str) -> Option<Vec<u8>> {
    (hex.len() % 2 == 0).then_some(())?;
    (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}

impl AirPods {
    fn say(&self) {
        static SAID: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
        let text = crate::pods::text_of(&self.all);
        let Ok(mut said) = SAID.lock() else { return };
        if *said == text {
            return;
        }
        if let Some(file) = crate::pods::file() {
            let _ = if text.is_empty() { std::fs::remove_file(file) } else { std::fs::write(file, &text) };
        }
        *said = text;
    }

    /// Advertisements use a random address, so the model is the only link.
    fn of_ad(&self, ad: &ads::Ad) -> Option<usize> {
        let same: Vec<usize> = (0..self.all.len()).filter(|i| self.all[*i].model == ad.model || self.all[*i].model == 0).collect();
        // Two of the same model: the connected one if exactly one is, else undecidable.
        match same.as_slice() {
            [one] => Some(*one),
            many => many.iter().copied().find(|i| self.all[*i].connected).filter(|_| many.iter().filter(|i| self.all[**i].connected).count() == 1),
        }
    }

    pub fn nearby(&self) -> Option<Nearby> {
        self.nearby.filter(|n| n.at.elapsed() < ADS_FOR)
    }
}

fn heard_now(pods: &Entity<AirPods>, what: Heard, cx: &mut App) {
    match what {
        Heard::Devices(known) => devices(pods, known, cx),
        Heard::Ad(ad) => advertised(pods, ad, cx),
        Heard::Aap { address, said } => aap_said(pods, &address, said, cx),
        Heard::Link { address, up } => pods.update(cx, |p, cx| {
            if up {
                p.links.insert(address.clone());
            } else {
                p.links.remove(&address);
                p.ears.remove(&address);
                undo_duck();
            }
            cx.notify();
        }),
        Heard::Paired(done) => {
            pods.update(cx, |p, cx| {
                p.pairing = match &done {
                    Ok(_) => Pairing::Idle,
                    Err(why) => Pairing::Failed(why.clone()),
                };
                cx.notify();
            });
            if let Ok(address) = done {
                card::paired(address, cx);
            }
        }
    }
}

fn devices(pods: &Entity<AirPods>, known: Vec<bluez::Known>, cx: &mut App) {
    let came = pods.update(cx, |p, cx| {
        let mut came = Vec::new();
        let was = std::mem::take(&mut p.all);
        p.all = known
            .iter()
            .filter(|k| k.paired)
            .map(|k| {
                let before = was.iter().find(|w| w.address == k.address);
                let mut now = before.cloned().unwrap_or_default();
                now.address = k.address.clone();
                now.name = if k.name.is_empty() { "AirPods".into() } else { k.name.clone() };
                now.model = k.model.unwrap_or(now.model);
                if k.connected && !before.is_some_and(|b| b.connected) {
                    came.push(k.address.clone());
                }
                if !k.connected {
                    now = Pods { address: now.address, name: now.name, model: now.model, ..Pods::default() };
                    p.warned.remove(&k.address);
                }
                now.connected = k.connected;
                now
            })
            .collect();
        p.known = known;
        p.say();
        cx.notify();
        if !std::mem::replace(&mut p.listed, true) {
            came.clear();
        }
        came
    });
    // Re-query the audio output so its glyph updates.
    let any = pods.read(cx).all.iter().any(|p| p.connected);
    if crate::system::PODS_CONNECTED.swap(any, std::sync::atomic::Ordering::Relaxed) != any {
        crate::system::sound_changed();
    }
    tell_low(pods, cx);
    for address in came {
        say_connected(pods.clone(), address, cx);
    }
}

/// AAP opens shortly after connecting.
const BATTERY_WAIT: Duration = Duration::from_millis(2500);

fn say_connected(pods: Entity<AirPods>, address: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        let since = Instant::now();
        loop {
            let now = cx.update(|cx| pods.read(cx).all.iter().find(|p| p.address == address).cloned());
            let Some(p) = now else { return };
            if !p.connected {
                return;
            }
            if p.lowest().is_some() || since.elapsed() >= BATTERY_WAIT {
                let _ = cx.update(|cx| crate::island::airpods(p.name.clone(), p.lowest(), crate::pods::glyph(&p.kind()), cx));
                return;
            }
            cx.background_executor().timer(Duration::from_millis(200)).await;
        }
    })
    .detach();
}

fn advertised(pods: &Entity<AirPods>, ad: ads::Ad, cx: &mut App) {
    pods.update(cx, |p, cx| {
        p.nearby = Some(Nearby { ad, at: Instant::now() });
        // Fill in what AAP doesn't provide: case battery, and buds without an AAP channel.
        if let Some(i) = p.of_ad(&ad) {
            let linked = p.links.contains(&p.all[i].address);
            let pods = &mut p.all[i];
            if !linked {
                pods.left = ad.left.or(pods.left);
                pods.right = ad.right.or(pods.right);
            }
            if ad.case.is_some() {
                pods.case = ad.case;
            }
            p.say();
        }
        cx.notify();
    });
    tell_low(pods, cx);
}

fn aap_said(pods: &Entity<AirPods>, address: &str, said: aap::Said, cx: &mut App) {
    use aap::Said;
    let playing = crate::island::playing(cx).is_some_and(|p| p.going);
    let pause_when_out = settings(cx).pause;
    let (media, warn) = pods.update(cx, |p, cx| {
        // Right after we paused, the player may still report playing.
        let playing = playing && p.paused_at.is_none_or(|at| at.elapsed() > Duration::from_secs(2));
        let mut media = None;
        let mut warn = None;
        let Some(i) = p.all.iter().position(|p| p.address == address) else { return (None, None) };
        match said {
            Said::Battery(b) => {
                let pods = &mut p.all[i];
                (pods.left, pods.right, pods.case, pods.single) = (b.left, b.right, b.case.or(pods.case), b.single);
                if let Some(step) = pods.low().and_then(|low| warn_at(low, p.warned.get(address).copied())) {
                    p.warned.insert(address.to_string(), step);
                    warn = Some(p.all[i].clone());
                }
            }
            Said::Ears(a, b) => {
                let n = [a, b].iter().filter(|e| **e == aap::Ear::In).count() as u8;
                p.all[i].in_ear = n;
                let heard = p.ears.entry(address.to_string()).or_default().heard(n, playing);
                if pause_when_out {
                    media = heard;
                }
                if media == Some(Media::Pause) {
                    p.paused_at = Some(Instant::now());
                }
            }
            Said::Noise(mode) => p.all[i].noise = Some(mode),
            Said::Conversation(on) => p.all[i].conversation = Some(on),
            Said::Speaking(level) => {
                if p.all[i].conversation != Some(false) {
                    duck(level);
                }
            }
        }
        p.say();
        cx.notify();
        (media, warn)
    });
    match media {
        Some(Media::Pause) => {
            crate::bounded::go(std::process::Command::new("playerctl").arg("pause"));
        }
        Some(Media::Play) => {
            crate::bounded::go(std::process::Command::new("playerctl").arg("play"));
        }
        None => {}
    }
    if let Some(p) = warn {
        let percent = p.low().unwrap_or(crate::pods::LOW);
        crate::notifications::post("AirPods", crate::pods::low_said(&p, percent), String::new(), crate::pods_art::note_picture(&p.kind()), cx);
    }
    tell_low(pods, cx);
}

/// Each step once per connection.
pub fn warn_at(low: u32, warned: Option<u32>) -> Option<u32> {
    let step = if low <= 10 { 10 } else { crate::pods::LOW };
    warned.is_none_or(|w| w > step).then_some(step)
}

fn tell_low(pods: &Entity<AirPods>, cx: &mut App) {
    let low = pods.read(cx).all.iter().filter(|p| p.connected).filter_map(Pods::low).min();
    crate::island::pods_low(low, cx);
}

static DUCK: std::sync::Mutex<Duck> = std::sync::Mutex::new(Duck { was: None });

pub fn volume_in(said: &str) -> Option<f32> {
    said.split_whitespace().nth(1)?.parse().ok()
}

fn duck(level: u8) {
    std::thread::spawn(move || {
        let Ok(mut duck) = DUCK.lock() else { return };
        let now = volume_in(&crate::bounded::text("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], Duration::from_secs(2)));
        if let Some(to) = now.and_then(|v| duck.speaking(level, v)) {
            crate::bounded::text("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{to:.2}")], Duration::from_secs(2));
        }
    });
}

fn undo_duck() {
    std::thread::spawn(|| {
        let Ok(mut duck) = DUCK.lock() else { return };
        if let Some(to) = duck.restore() {
            crate::bounded::text("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{to:.2}")], Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bud_out_pauses_and_back_in_plays() {
        let mut e = Ears::default();
        assert_eq!(e.heard(2, true), None);
        assert_eq!(e.heard(1, true), Some(Media::Pause));
        assert_eq!(e.heard(2, false), Some(Media::Play));
        assert_eq!(e.heard(1, true), Some(Media::Pause));
        assert_eq!(e.heard(0, false), None);
        assert_eq!(e.heard(1, false), None);
        assert_eq!(e.heard(2, false), Some(Media::Play));
        assert_eq!(e.heard(1, false), None);
        assert_eq!(e.heard(2, false), None);
        assert_eq!(e.heard(1, true), Some(Media::Pause));
        assert_eq!(e.heard(1, true), None);
        assert_eq!(e.heard(2, true), None);
        let mut one = Ears::default();
        assert_eq!(one.heard(1, true), None);
        assert_eq!(one.heard(0, true), Some(Media::Pause));
        assert_eq!(one.heard(1, false), Some(Media::Play));
    }

    #[test]
    fn low_said_at_twenty_then_ten_once_each() {
        assert_eq!(warn_at(20, None), Some(20));
        assert_eq!(warn_at(18, Some(20)), None);
        assert_eq!(warn_at(10, Some(20)), Some(10));
        assert_eq!(warn_at(5, Some(10)), None);
        assert_eq!(warn_at(8, None), Some(10));
    }

    #[test]
    fn the_sound_down_while_someone_talks() {
        let mut d = Duck::default();
        assert_eq!(d.speaking(1, 0.6), Some(0.6 * DUCKED));
        assert_eq!(d.speaking(2, 0.21), None);
        assert_eq!(d.speaking(5, 0.21), None);
        assert_eq!(d.speaking(9, 0.21), Some(0.6));
        assert_eq!(d.speaking(9, 0.6), None);
        assert_eq!(d.restore(), None);
        d.speaking(1, 0.5);
        assert_eq!(d.restore(), Some(0.5));
        assert_eq!(volume_in("Volume: 0.45\n"), Some(0.45));
        assert_eq!(volume_in("Volume: 0.45 [MUTED]\n"), Some(0.45));
        assert_eq!(volume_in(""), None);
    }

    #[test]
    fn an_advertisement_is_of_the_pair_of_its_model() {
        let ad = bytes_of("0719011420558a3731000000000000000000000000000000000000").as_deref().and_then(ads::parse).unwrap();
        let (tell, _) = std::sync::mpsc::channel();
        let pods = |model: u16, connected: bool| Pods { address: format!("{model:x}{connected}"), model, connected, ..Pods::default() };
        let mut p = AirPods { all: vec![pods(0x200E, true), pods(0x2014, false)], known: Vec::new(), nearby: None, links: HashSet::new(), ears: HashMap::new(), paused_at: None, warned: HashMap::new(), pairing: Pairing::Idle, listed: true, ask: tell };
        assert_eq!(p.of_ad(&ad), Some(1));
        p.all.push(pods(0x2014, true));
        assert_eq!(p.of_ad(&ad), Some(2));
        p.all[2].connected = false;
        assert_eq!(p.of_ad(&ad), None);
        p.all.truncate(1);
        assert_eq!(p.of_ad(&ad), None);
    }

    #[test]
    fn a_pair_as_if_connected() {
        let c = |percent, charging| Some(crate::pods::Charge { percent, charging });
        let p = fake_pods(&[]);
        assert_eq!((p.model, p.left, p.right, p.case, p.noise, p.connected), (0x2014, c(80, false), c(83, false), c(40, true), Some(Noise::Transparency), true));
        let p = fake_pods(&["200e", "15", "-", "90+"]);
        assert_eq!((p.left, p.right, p.case, p.conversation), (c(15, false), None, c(90, true), None));
        let max = fake_pods(&["200a", "60"]);
        assert_eq!((max.single, max.left, max.case), (c(60, false), None, None));
        assert_eq!(fake_pods(&["200f"]).noise, None);
    }

    #[test]
    fn the_advertisement_the_plan_says_to_try() {
        // Pro 2, in the case, lid open, 100% and 80% charging, case 70%.
        let ad = bytes_of("0719011420558a3731000000000000000000000000000000000000").as_deref().and_then(ads::parse).unwrap();
        assert_eq!((ad.model, ad.left.map(|c| c.percent), ad.right.map(|c| c.percent), ad.case.map(|c| c.percent), ad.lid_open), (0x2014, Some(100), Some(80), Some(70), true));
        let card = |hex: &str| {
            let ad = bytes_of(hex).as_deref().and_then(ads::parse).unwrap();
            (crate::pods::buds(ad.left, ad.right), ad.case.is_some())
        };
        let c = |percent| crate::pods::Charge { percent, charging: true };
        assert_eq!(card("071901142055993731000000000000000000000000000000000000"), (crate::pods::Buds::Together(c(90)), true));
        assert_eq!(card("071901142055fa3731000000000000000000000000000000000000"), (crate::pods::Buds::Apart { left: Some(c(100)), right: None }, true));
        assert_eq!(card("0719011420558a3f31000000000000000000000000000000000000").1, false);
        assert_eq!(bytes_of("0g"), None);
        assert_eq!(bytes_of("071"), None);
    }
}
