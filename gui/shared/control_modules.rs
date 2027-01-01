//! Optional Control Center modules: which are on and their order.
//! Stored in user.nami as `namios: { controls: { order: [...], off: [...] } }`.
//! AirPods has a fixed slot under the sound module, so it's always first and can't move.
// nami-gui and nami-desktop each use only part of this module.
#![allow(dead_code)]

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Module {
    AirPods,
    KeepAwake,
    Power,
    Capture,
    Screens,
    Rotation,
    Keyboard,
    Vpn,
    Timer,
    Accessibility,
}

pub const ALL: [Module; 10] = [Module::AirPods, Module::KeepAwake, Module::Power, Module::Capture, Module::Screens, Module::Rotation, Module::Keyboard, Module::Vpn, Module::Timer, Module::Accessibility];

impl Module {
    pub fn word(self) -> &'static str {
        match self {
            Module::AirPods => "airpods",
            Module::KeepAwake => "keep-awake",
            Module::Power => "power",
            Module::Capture => "capture",
            Module::Screens => "screens",
            Module::Rotation => "rotation",
            Module::Keyboard => "keyboard",
            Module::Vpn => "vpn",
            Module::Timer => "timer",
            Module::Accessibility => "accessibility",
        }
    }

    pub fn of(word: &str) -> Option<Module> {
        ALL.into_iter().find(|m| m.word() == word)
    }

    pub fn name(self) -> &'static str {
        match self {
            Module::AirPods => "AirPods",
            Module::KeepAwake => "Keep Awake",
            Module::Power => "Energy",
            Module::Capture => "Screenshot",
            Module::Screens => "Screens",
            Module::Rotation => "Rotation",
            Module::Keyboard => "Keyboard",
            Module::Vpn => "VPN",
            Module::Timer => "Timer",
            Module::Accessibility => "Accessibility",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Module::AirPods => "Shows battery, noise control and Lower Volume When You Speak when AirPods are connected.",
            Module::KeepAwake => "Keeps the screen on and the computer awake until turned off.",
            Module::Power => "Turn the processor limit on or off, and choose a power mode.",
            Module::Capture => "Take a screenshot or record the screen.",
            Module::Screens => "Mirror or extend displays when more than one is connected.",
            Module::Rotation => "In tablet mode, locks the screen's rotation.",
            Module::Keyboard => "With a touchscreen, shows the on-screen keyboard.",
            Module::Vpn => "Shows when a VPN is set up in Network settings.",
            Module::Timer => "Shows the timer when Live Updates timers are on.",
            Module::Accessibility => "Quick access to Reduce Motion, Zoom and Larger Text.",
        }
    }

    pub fn on_at_first(self) -> bool {
        self != Module::Accessibility
    }

    pub fn placed(self) -> bool {
        self == Module::AirPods
    }
}

/// Unknown and duplicate keys are ignored; absent `off` means `on_at_first`.
pub fn read(order: &Value, off: &Value) -> Vec<(Module, bool)> {
    let mut list: Vec<Module> = Vec::new();
    for m in order.as_array().into_iter().flatten().filter_map(|w| w.as_str().and_then(Module::of)) {
        if !list.contains(&m) {
            list.push(m);
        }
    }
    list.extend(ALL.into_iter().filter(|m| !list.contains(m)).collect::<Vec<_>>());
    list.sort_by_key(|m| !m.placed());
    let off: Option<Vec<Module>> = off.as_array().map(|a| a.iter().filter_map(|w| w.as_str().and_then(Module::of)).collect());
    list.into_iter().map(|m| (m, off.as_ref().map_or(m.on_at_first(), |off| !off.contains(&m)))).collect()
}

pub fn written(list: &[(Module, bool)]) -> (Value, Value) {
    let order: Vec<&str> = list.iter().map(|(m, _)| m.word()).collect();
    let off: Vec<&str> = list.iter().filter(|(_, on)| !on).map(|(m, _)| m.word()).collect();
    (Value::from(order), Value::from(off))
}

/// Neither it nor its neighbour may have a fixed slot.
pub fn can_move(list: &[(Module, bool)], at: usize, up: bool) -> bool {
    let to = if up { at.checked_sub(1) } else { Some(at + 1).filter(|t| *t < list.len()) };
    to.is_some_and(|to| at < list.len() && !list[at].0.placed() && !list[to].0.placed())
}

pub fn moved(list: &[(Module, bool)], at: usize, up: bool) -> Vec<(Module, bool)> {
    let mut list = list.to_vec();
    let to = if up { at.checked_sub(1) } else { Some(at + 1) };
    if let Some(to) = to.filter(|_| can_move(&list, at, up)) {
        list.swap(at, to);
    }
    list
}

pub fn turned(list: &[(Module, bool)], at: usize) -> Vec<(Module, bool)> {
    let mut list = list.to_vec();
    if let Some(m) = list.get_mut(at) {
        m.1 = !m.1;
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn as_they_start() {
        let list = read(&Value::Null, &Value::Null);
        assert_eq!(list.iter().map(|(m, _)| *m).collect::<Vec<_>>(), ALL.to_vec());
        assert!(list.iter().all(|(m, on)| *on == (*m != Module::Accessibility)));
    }

    #[test]
    fn in_the_order_picked() {
        let list = read(&json!(["timer", "capture", "nonsense", "timer"]), &json!(["power"]));
        let words: Vec<_> = list.iter().map(|(m, _)| m.word()).collect();
        assert_eq!(words, ["airpods", "timer", "capture", "keep-awake", "power", "screens", "rotation", "keyboard", "vpn", "accessibility"]);
        assert!(list.iter().all(|(m, on)| *on == (*m != Module::Power)));
    }

    #[test]
    fn written_and_read_back_the_same() {
        let list = turned(&moved(&read(&Value::Null, &Value::Null), 3, true), 1);
        let (order, off) = written(&list);
        assert_eq!(order, json!(["airpods", "keep-awake", "capture", "power", "screens", "rotation", "keyboard", "vpn", "timer", "accessibility"]));
        assert_eq!(off, json!(["keep-awake", "accessibility"]));
        assert_eq!(read(&order, &off), list);
        // All on writes `off: []`; nothing would mean the defaults.
        let all_on: Vec<_> = ALL.iter().map(|m| (*m, true)).collect();
        let (order, off) = written(&all_on);
        assert_eq!(off, json!([]));
        assert_eq!(read(&order, &off), all_on);
    }

    #[test]
    fn moved_at_the_ends_stays() {
        let list = read(&Value::Null, &Value::Null);
        assert_eq!(moved(&list, 0, true), list);
        assert_eq!(moved(&list, list.len() - 1, false), list);
        assert_eq!(moved(&list, 99, false), list);
        assert_eq!(moved(&list, 1, false)[2].0, Module::KeepAwake);
    }

    #[test]
    fn airpods_have_their_own_place() {
        let list = read(&Value::Null, &Value::Null);
        assert_eq!(list[0], (Module::AirPods, true));
        assert!(!can_move(&list, 0, false));
        assert!(!can_move(&list, 1, true));
        assert_eq!(moved(&list, 1, true), list);
        assert_eq!(moved(&list, 0, false), list);
        assert!(can_move(&list, 2, true));
        let old = read(&json!(["timer", "capture"]), &json!(["power"]));
        assert_eq!(old[0], (Module::AirPods, true));
        let anywhere = read(&json!(["timer", "airpods"]), &json!(["airpods"]));
        assert_eq!(anywhere[..2], [(Module::AirPods, false), (Module::Timer, true)]);
    }
}
