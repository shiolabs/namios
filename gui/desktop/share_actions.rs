//! What the Share sheet does with text, besides apps and components: search the web for it,
//! translate it, a new email with it. Each opens an address in the default browser or mail app.

use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub address: String,
}

/// Longer text isn't a search.
const SEARCH: usize = 200;
/// What Google Translate takes at once.
const TRANSLATE: usize = 5000;
/// An address is one argument, of 128 KB at most; each byte can be three.
const EMAIL: usize = 32 * 1024;

pub fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Runs `gio`, so not on the main thread.
pub fn for_text(text: &str) -> Vec<Action> {
    let mail = !crate::share_apps::openers(&crate::bounded::text("gio", &["mime", "x-scheme-handler/mailto"], Duration::from_secs(2))).is_empty();
    let to = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).unwrap_or_default();
    actions(text, &language(&to), mail)
}

/// The language to translate into, as Google Translate names it, of a locale such as `da_DK.UTF-8`.
fn language(locale: &str) -> String {
    let name = locale.split(['.', '@']).next().unwrap_or_default();
    let two = name.split('_').next().unwrap_or_default();
    match (name, two) {
        ("zh_TW" | "zh_HK", _) => "zh-TW".into(),
        (_, "zh") => "zh-CN".into(),
        (_, "nb" | "nn") => "no".into(),
        (_, two) if (2..=3).contains(&two.len()) && two.bytes().all(|b| b.is_ascii_lowercase()) => two.into(),
        _ => "en".into(),
    }
}

fn actions(text: &str, to: &str, mail: bool) -> Vec<Action> {
    let text = text.trim();
    let mut all = Vec::new();
    if text.is_empty() {
        return all;
    }
    let length = text.chars().count();
    if crate::share_components::is_link(text) {
        all.push(Action { id: "link", label: "Open Link", address: text.into() });
    } else {
        if length <= SEARCH {
            let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
            all.push(Action { id: "search", label: "Search the Web", address: format!("https://www.google.com/search?q={}", encoded(&words)) });
        }
        if length <= TRANSLATE {
            all.push(Action { id: "translate", label: "Translate", address: format!("https://translate.google.com/?sl=auto&tl={to}&op=translate&text={}", encoded(text)) });
        }
    }
    if mail && text.len() <= EMAIL {
        // RFC 6068: a line ends with CR LF.
        let body = text.replace("\r\n", "\n").replace('\n', "\r\n");
        all.push(Action { id: "email", label: "New Email", address: format!("mailto:?body={}", encoded(&body)) });
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(all: &[Action]) -> Vec<&str> {
        all.iter().map(|a| a.label).collect()
    }

    #[test]
    fn what_text_can_go_to() {
        let all = actions(" The harbour\n opens & closes ", "da", true);
        assert_eq!(labels(&all), ["Search the Web", "Translate", "New Email"]);
        assert_eq!(all[0].address, "https://www.google.com/search?q=The%20harbour%20opens%20%26%20closes");
        assert_eq!(all[1].address, "https://translate.google.com/?sl=auto&tl=da&op=translate&text=The%20harbour%0A%20opens%20%26%20closes");
        assert_eq!(all[2].address, "mailto:?body=The%20harbour%0D%0A%20opens%20%26%20closes");
        assert!(actions(" \n", "da", true).is_empty());
    }

    #[test]
    fn a_link_opens_and_isnt_searched_for() {
        let all = actions("https://example.org/a?b=c", "en", false);
        assert_eq!(labels(&all), ["Open Link"]);
        assert_eq!(all[0].address, "https://example.org/a?b=c");
    }

    #[test]
    fn long_text_goes_only_where_it_fits() {
        assert_eq!(labels(&actions(&"a".repeat(201), "en", true)), ["Translate", "New Email"]);
        assert_eq!(labels(&actions(&"æ".repeat(5001), "en", true)), ["New Email"]);
        assert!(actions(&"a".repeat(EMAIL + 1), "en", true).is_empty());
    }

    #[test]
    fn the_language_of_a_locale() {
        for (locale, to) in [("da_DK.UTF-8", "da"), ("en_US.UTF-8", "en"), ("C.UTF-8", "en"), ("", "en"), ("nb_NO.UTF-8", "no"), ("zh_TW.UTF-8", "zh-TW"), ("zh_CN.UTF-8", "zh-CN"), ("de", "de")] {
            assert_eq!(language(locale), to, "{locale}");
        }
    }
}
