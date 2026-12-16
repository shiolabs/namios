//! AirPods and Beats shared by nami-desktop and Settings: model table, capabilities, and the
//! state file `$XDG_RUNTIME_DIR/nami-desktop-airpods` (one tab-separated line per pair).

use std::path::PathBuf;

/// AAP values per LibrePods: 1 off, 2 noise cancellation, 3 transparency, 4 adaptive.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Noise {
    Off,
    Cancellation,
    Transparency,
    Adaptive,
}

impl Noise {
    pub fn byte(self) -> u8 {
        match self {
            Noise::Off => 1,
            Noise::Cancellation => 2,
            Noise::Transparency => 3,
            Noise::Adaptive => 4,
        }
    }

    pub fn of_byte(b: u8) -> Option<Noise> {
        Some(match b {
            1 => Noise::Off,
            2 => Noise::Cancellation,
            3 => Noise::Transparency,
            4 => Noise::Adaptive,
            _ => return None,
        })
    }

    pub fn word(self) -> &'static str {
        match self {
            Noise::Off => "off",
            Noise::Cancellation => "cancellation",
            Noise::Transparency => "transparency",
            Noise::Adaptive => "adaptive",
        }
    }

    pub fn of_word(word: &str) -> Option<Noise> {
        Some(match word {
            "off" => Noise::Off,
            "cancellation" | "noise-cancellation" | "anc" => Noise::Cancellation,
            "transparency" => Noise::Transparency,
            "adaptive" => Noise::Adaptive,
            _ => return None,
        })
    }

    pub fn said(self) -> &'static str {
        match self {
            Noise::Off => "Off",
            Noise::Cancellation => "Noise Cancellation",
            Noise::Transparency => "Transparency",
            Noise::Adaptive => "Adaptive",
        }
    }

    /// "Noise Cancellation" wraps under a button.
    pub fn short(self) -> &'static str {
        match self {
            Noise::Cancellation => "Cancellation",
            other => other.said(),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Noise::Off => "noise-off",
            Noise::Cancellation => "noise-cancellation",
            Noise::Transparency => "noise-transparency",
            Noise::Adaptive => "noise-adaptive",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Buds { stem: f32, tips: bool },
    OverEar,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Model {
    pub id: u16,
    pub name: &'static str,
    pub noise: &'static [Noise],
    pub conversation: bool,
    pub shape: Shape,
}

const NONE: &[Noise] = &[];
const THREE: &[Noise] = &[Noise::Off, Noise::Transparency, Noise::Cancellation];
const FOUR: &[Noise] = &[Noise::Off, Noise::Transparency, Noise::Adaptive, Noise::Cancellation];
const STEM: Shape = Shape::Buds { stem: 1.35, tips: false };
const SHORT: Shape = Shape::Buds { stem: 0.95, tips: false };
const PRO: Shape = Shape::Buds { stem: 0.85, tips: true };

/// Ids are the proximity advertisement's model (little-endian) = BlueZ `Modalias` product.
/// Unknown ids are treated as generic AirPods.
const MODELS: &[Model] = &[
    Model { id: 0x2002, name: "AirPods", noise: NONE, conversation: false, shape: STEM },
    Model { id: 0x200F, name: "AirPods (2nd generation)", noise: NONE, conversation: false, shape: STEM },
    Model { id: 0x2013, name: "AirPods (3rd generation)", noise: NONE, conversation: false, shape: SHORT },
    Model { id: 0x2019, name: "AirPods 4", noise: NONE, conversation: false, shape: SHORT },
    Model { id: 0x201B, name: "AirPods 4", noise: FOUR, conversation: true, shape: SHORT },
    Model { id: 0x200E, name: "AirPods Pro", noise: THREE, conversation: false, shape: PRO },
    Model { id: 0x2014, name: "AirPods Pro (2nd generation)", noise: FOUR, conversation: true, shape: PRO },
    Model { id: 0x2024, name: "AirPods Pro (2nd generation)", noise: FOUR, conversation: true, shape: PRO },
    Model { id: 0x200A, name: "AirPods Max", noise: THREE, conversation: false, shape: Shape::OverEar },
    Model { id: 0x200B, name: "Powerbeats Pro", noise: NONE, conversation: false, shape: SHORT },
    Model { id: 0x2012, name: "Beats Fit Pro", noise: THREE, conversation: false, shape: PRO },
];

pub fn model(id: u16) -> Model {
    MODELS.iter().find(|m| m.id == id).copied().unwrap_or(Model { id, name: "AirPods", noise: NONE, conversation: false, shape: SHORT })
}

pub fn known(id: u16) -> bool {
    MODELS.iter().any(|m| m.id == id)
}

/// For unknown models, inferred from the reported mode; Adaptive only once reported.
pub fn noise_of(model: &Model, now: Option<Noise>) -> &'static [Noise] {
    match now {
        _ if !model.noise.is_empty() => model.noise,
        Some(Noise::Adaptive) => FOUR,
        Some(_) => THREE,
        None => NONE,
    }
}

/// `bluetooth:v004Cp2014d0E15` is AirPods Pro 2; Apple's USB vendor id (`usb:v05AC…`) too.
pub fn model_of_modalias(modalias: &str) -> Option<u16> {
    let rest = modalias.strip_prefix("bluetooth:v004C").or_else(|| modalias.strip_prefix("usb:v05AC"))?;
    let product = rest.strip_prefix('p')?;
    u16::from_str_radix(product.get(..4)?, 16).ok()
}

pub const AAP_UUID: &str = "74ec2172-0bad-4d01-8f77-997b2be0722a";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Charge {
    pub percent: u32,
    pub charging: bool,
}

pub const LOW: u32 = 20;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Pods {
    pub address: String,
    pub name: String,
    pub model: u16,
    pub connected: bool,
    pub left: Option<Charge>,
    pub right: Option<Charge>,
    pub case: Option<Charge>,
    pub single: Option<Charge>,
    pub noise: Option<Noise>,
    pub conversation: Option<bool>,
    pub in_ear: u8,
}

impl Pods {
    /// Prefers one that isn't charging on ties.
    pub fn lowest(&self) -> Option<Charge> {
        [self.left, self.right, self.single].into_iter().flatten().min_by_key(|c| (c.percent, c.charging))
    }

    pub fn low(&self) -> Option<u32> {
        self.lowest().filter(|c| c.percent <= LOW && !c.charging).map(|c| c.percent)
    }

    pub fn kind(&self) -> Model {
        model(self.model)
    }

    /// Tab-separated; `-` for unknown, `+` suffix for charging.
    pub fn line(&self) -> String {
        let charge = |c: Option<Charge>| c.map_or("-".to_string(), |c| format!("{}{}", c.percent, if c.charging { "+" } else { "" }));
        [
            self.address.clone(),
            format!("{:04x}", self.model),
            (if self.connected { "yes" } else { "no" }).to_string(),
            charge(self.left),
            charge(self.right),
            charge(self.case),
            charge(self.single),
            self.noise.map_or("-", Noise::word).to_string(),
            self.conversation.map_or("-", |c| if c { "on" } else { "off" }).to_string(),
            self.in_ear.to_string(),
            self.name.replace(['\t', '\n'], " "),
        ]
        .join("\t")
    }

    pub fn of_line(line: &str) -> Option<Pods> {
        let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
        if f.len() < 11 || f[0].is_empty() {
            return None;
        }
        let charge = |s: &str| {
            let charging = s.ends_with('+');
            s.trim_end_matches('+').parse::<u32>().ok().map(|percent| Charge { percent: percent.min(100), charging })
        };
        Some(Pods {
            address: f[0].to_string(),
            model: u16::from_str_radix(f[1], 16).ok()?,
            connected: f[2] == "yes",
            left: charge(f[3]),
            right: charge(f[4]),
            case: charge(f[5]),
            single: charge(f[6]),
            noise: Noise::of_word(f[7]),
            conversation: match f[8] {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            },
            in_ear: f[9].parse().unwrap_or(0),
            name: f[10..].join(" "),
        })
    }
}

/// Buds must also share the charging state to show as one ring.
pub const TOGETHER: u32 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Buds {
    Together(Charge),
    /// An unreported bud (lost, or silent in the case) is omitted.
    Apart { left: Option<Charge>, right: Option<Charge> },
}

pub fn buds(left: Option<Charge>, right: Option<Charge>) -> Buds {
    match (left, right) {
        (Some(l), Some(r)) if l.charging == r.charging && l.percent.abs_diff(r.percent) <= TOGETHER => Buds::Together(if l.percent <= r.percent { l } else { r }),
        _ => Buds::Apart { left, right },
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ring {
    Both,
    Left,
    Right,
    Single,
    Case,
}

impl Ring {
    pub fn said(self) -> &'static str {
        match self {
            Ring::Both => "AirPods",
            Ring::Left => "Left",
            Ring::Right => "Right",
            Ring::Single => "Battery",
            Ring::Case => "Case",
        }
    }
}

pub fn rings(p: &Pods) -> Vec<(Ring, Charge)> {
    let mut all = Vec::new();
    if let Some(c) = p.single {
        all.push((Ring::Single, c));
    } else {
        match buds(p.left, p.right) {
            Buds::Together(c) => all.push((Ring::Both, c)),
            Buds::Apart { left, right } => {
                all.extend(left.map(|c| (Ring::Left, c)));
                all.extend(right.map(|c| (Ring::Right, c)));
            }
        }
    }
    all.extend(p.case.map(|c| (Ring::Case, c)));
    all
}

pub fn is_low(c: Charge) -> bool {
    c.percent <= LOW && !c.charging
}

#[derive(Clone, PartialEq, Debug)]
pub struct Module {
    pub rings: Vec<(Ring, Charge)>,
    pub noise: &'static [Noise],
    pub conversation: bool,
}

pub fn module(p: &Pods) -> Module {
    let kind = p.kind();
    Module { rings: rings(p), noise: noise_of(&kind, p.noise), conversation: kind.conversation || (!known(p.model) && p.conversation.is_some()) }
}

pub fn noise_said(mode: Noise, on: bool) -> String {
    format!("Noise Control, {}{}", mode.said(), if on { ", selected" } else { "" })
}

pub fn glyph(model: &Model) -> &'static str {
    match model.shape {
        Shape::OverEar => "headphones",
        Shape::Buds { tips: true, .. } => "airpods-pro",
        Shape::Buds { .. } => "airpods",
    }
}

/// Matched case-insensitively on PipeWire's `api.bluez5.address`.
pub fn playing_on<'a>(all: &'a [Pods], sink_address: Option<&str>) -> Option<&'a Pods> {
    let sink = sink_address?;
    all.iter().find(|p| p.connected && p.address.eq_ignore_ascii_case(sink))
}

pub fn bluez_address_in(said: &str) -> Option<String> {
    said.lines().find_map(|l| {
        let (k, v) = l.trim_start_matches([' ', '*']).split_once('=')?;
        (k.trim() == "api.bluez5.address").then(|| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
    })
}

pub fn low_said(p: &Pods, percent: u32) -> String {
    format!("{}: {percent}% battery remaining", if p.name.is_empty() { p.kind().name } else { &p.name })
}

pub fn file() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("nami-desktop-airpods"))
}

pub fn read() -> Vec<Pods> {
    file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| of_text(&t)).unwrap_or_default()
}

pub fn of_text(text: &str) -> Vec<Pods> {
    text.lines().filter_map(Pods::of_line).collect()
}

pub fn text_of(all: &[Pods]) -> String {
    all.iter().map(|p| p.line() + "\n").collect()
}

pub fn battery_said(p: &Pods) -> String {
    let one = |name: &str, c: Option<Charge>| c.map(|c| format!("{name} {}%{}", c.percent, if c.charging { " (charging)" } else { "" }));
    let parts: Vec<String> = [one("Left", p.left), one("Right", p.right), one("Battery", p.single), one("Case", p.case)].into_iter().flatten().collect();
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_and_what_they_can_do() {
        assert_eq!(model(0x2014).name, "AirPods Pro (2nd generation)");
        assert_eq!(model(0x2014).noise, FOUR);
        assert!(model(0x2014).conversation);
        assert_eq!(model(0x200E).noise, THREE);
        assert_eq!(model(0x200F).noise, NONE);
        assert_eq!(model(0x200A).shape, Shape::OverEar);
        let new = model(0x20ff);
        assert_eq!(new.name, "AirPods");
        assert_eq!(noise_of(&new, None), NONE);
        assert_eq!(noise_of(&new, Some(Noise::Cancellation)), THREE);
        assert_eq!(noise_of(&new, Some(Noise::Adaptive)), FOUR);
        assert_eq!(noise_of(&model(0x200E), Some(Noise::Adaptive)), THREE);
    }

    #[test]
    fn apples_own_by_their_device_id() {
        assert_eq!(model_of_modalias("bluetooth:v004Cp2014d0E15"), Some(0x2014));
        assert_eq!(model_of_modalias("usb:v05ACp200Ad0100"), Some(0x200A));
        assert_eq!(model_of_modalias("bluetooth:v046Dp0000d0000"), None);
        assert_eq!(model_of_modalias("bluetooth:v004C"), None);
    }

    #[test]
    fn noise_modes_as_numbered_and_written() {
        for n in [Noise::Off, Noise::Cancellation, Noise::Transparency, Noise::Adaptive] {
            assert_eq!(Noise::of_byte(n.byte()), Some(n));
            assert_eq!(Noise::of_word(n.word()), Some(n));
        }
        assert_eq!(Noise::of_byte(0), None);
        assert_eq!(Noise::of_word("loud"), None);
    }

    #[test]
    fn the_buds_as_one_while_theyre_the_same() {
        let c = |percent, charging| Some(Charge { percent, charging });
        assert_eq!(buds(c(94, false), c(97, false)), Buds::Together(Charge { percent: 94, charging: false }));
        assert_eq!(buds(c(100, true), c(100, true)), Buds::Together(Charge { percent: 100, charging: true }));
        assert_eq!(buds(c(80 + TOGETHER, false), c(80, false)), Buds::Together(Charge { percent: 80, charging: false }));
        assert_eq!(buds(c(80, false), c(70, false)), Buds::Apart { left: c(80, false), right: c(70, false) });
        assert_eq!(buds(c(80, true), c(80, false)), Buds::Apart { left: c(80, true), right: c(80, false) });
        assert_eq!(buds(c(80, false), None), Buds::Apart { left: c(80, false), right: None });
        assert_eq!(buds(None, None), Buds::Apart { left: None, right: None });
    }

    #[test]
    fn control_centers_module_for_a_model_as_it_is() {
        let c = |percent, charging| Some(Charge { percent, charging });
        let pro2 = Pods { address: "AA:BB:CC:DD:EE:FF".into(), name: "Ada's AirPods Pro".into(), model: 0x2014, connected: true, left: c(80, false), right: c(83, false), case: c(40, true), ..Pods::default() };
        let m = module(&pro2);
        assert_eq!(m.rings, vec![(Ring::Both, Charge { percent: 80, charging: false }), (Ring::Case, Charge { percent: 40, charging: true })]);
        assert_eq!(m.noise, [Noise::Off, Noise::Transparency, Noise::Adaptive, Noise::Cancellation]);
        assert!(m.conversation);
        let apart = module(&Pods { right: c(60, false), case: None, ..pro2.clone() });
        assert_eq!(apart.rings.iter().map(|(r, _)| r.said()).collect::<Vec<_>>(), ["Left", "Right"]);
        assert_eq!(module(&Pods { right: None, ..pro2.clone() }).rings.iter().map(|(r, _)| *r).collect::<Vec<_>>(), [Ring::Left, Ring::Case]);
        assert!(module(&Pods { left: None, right: None, case: None, ..pro2.clone() }).rings.is_empty());
        let pro = module(&Pods { model: 0x200E, ..pro2.clone() });
        assert_eq!(pro.noise, [Noise::Off, Noise::Transparency, Noise::Cancellation]);
        assert!(!pro.conversation);
        let two = module(&Pods { model: 0x200F, ..pro2.clone() });
        assert!(two.noise.is_empty() && !two.conversation);
        let max = module(&Pods { model: 0x200A, single: c(15, false), left: None, right: None, case: None, ..pro2.clone() });
        assert_eq!(max.rings, vec![(Ring::Single, Charge { percent: 15, charging: false })]);
        let new = module(&Pods { model: 0x20ff, noise: Some(Noise::Transparency), conversation: Some(false), ..pro2.clone() });
        assert_eq!((new.noise.len(), new.conversation), (3, true));
        assert!(!module(&Pods { model: 0x20ff, ..pro2.clone() }).conversation);
        assert!(is_low(Charge { percent: 20, charging: false }));
        assert!(!is_low(Charge { percent: 10, charging: true }));
        assert!(!is_low(Charge { percent: 21, charging: false }));
        assert_eq!(noise_said(Noise::Transparency, true), "Noise Control, Transparency, selected");
        assert_eq!(noise_said(Noise::Cancellation, false), "Noise Control, Noise Cancellation");
    }

    #[test]
    fn their_glyph_where_the_sound_plays_on_them() {
        assert_eq!(glyph(&model(0x2014)), "airpods-pro");
        assert_eq!(glyph(&model(0x200E)), "airpods-pro");
        assert_eq!(glyph(&model(0x200F)), "airpods");
        assert_eq!(glyph(&model(0x2019)), "airpods");
        assert_eq!(glyph(&model(0x200A)), "headphones");
        let said = "id 63, type PipeWire:Interface:Node\n    api.bluez5.address = \"AA:BB:CC:DD:EE:FF\"\n  * node.description = \"Ada's AirPods Pro\"\n";
        assert_eq!(bluez_address_in(said).as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(bluez_address_in("  * node.description = \"Speakers\"\n"), None);
        let pods = |address: &str, connected| Pods { address: address.into(), connected, model: 0x2014, ..Pods::default() };
        let all = [pods("11:22:33:44:55:66", true), pods("AA:BB:CC:DD:EE:FF", true)];
        assert_eq!(playing_on(&all, Some("aa:bb:cc:dd:ee:ff")).map(|p| p.address.as_str()), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(playing_on(&all, None), None);
        assert_eq!(playing_on(&[pods("AA:BB:CC:DD:EE:FF", false)], Some("AA:BB:CC:DD:EE:FF")), None);
        assert_eq!(low_said(&Pods { model: 0x200E, ..Pods::default() }, 10), "AirPods Pro: 10% battery remaining");
        assert_eq!(low_said(&Pods { name: "Ada's AirPods Pro".into(), ..Pods::default() }, 20), "Ada's AirPods Pro: 20% battery remaining");
    }

    #[test]
    fn a_line_each_there_and_back() {
        let p = Pods {
            address: "AA:BB:CC:DD:EE:FF".into(),
            name: "Ada's AirPods Pro".into(),
            model: 0x2014,
            connected: true,
            left: Some(Charge { percent: 80, charging: false }),
            right: Some(Charge { percent: 75, charging: true }),
            case: None,
            single: None,
            noise: Some(Noise::Adaptive),
            conversation: Some(true),
            in_ear: 2,
        };
        assert_eq!(Pods::of_line(&p.line()), Some(p.clone()));
        assert_eq!(of_text(&text_of(&[p.clone(), Pods { address: "11:22:33:44:55:66".into(), ..Pods::default() }])).len(), 2);
        assert_eq!(Pods::of_line("nonsense"), None);
        assert_eq!(battery_said(&p), "Left 80%, Right 75% (charging)");
        assert_eq!(p.lowest(), Some(Charge { percent: 75, charging: true }));
        assert_eq!(p.low(), None);
        let low = Pods { left: Some(Charge { percent: 10, charging: false }), ..p };
        assert_eq!(low.low(), Some(10));
    }
}
