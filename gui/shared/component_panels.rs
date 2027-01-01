//! The panels of namiOS's that a component can draw (`PANELS` of the language), as they're named to a person.

/// By the word after `replaces`, in the order of Settings.
pub const NAMES: [(&str, &str); 8] = [
    ("network", "Network"),
    ("sound", "Sound"),
    ("battery", "Battery"),
    ("do-not-disturb", "Do Not Disturb"),
    ("clipboard", "Clipboard"),
    ("power", "Power Menu"),
    ("shortcuts", "Keyboard Shortcuts"),
    ("emoji", "Emoji"),
];

pub fn name(panel: &str) -> Option<&'static str> {
    NAMES.iter().find(|n| n.0 == panel).map(|n| n.1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_panel_has_a_name() {
        let mut ours: Vec<&str> = super::NAMES.iter().map(|n| n.0).collect();
        ours.sort();
        assert_eq!(ours, crate::lang::component::program::PANELS.map(|p| p.0));
    }
}
