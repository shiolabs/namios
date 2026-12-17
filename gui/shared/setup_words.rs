//! Helpers shared by first-start setup and Install namiOS: names, languages, keyboard, time zones.

/// Lowercased, unaccented first word, at most 32 chars; empty if it doesn't start with a letter.
pub fn login_of(name: &str) -> String {
    let first = name.split_whitespace().next().unwrap_or("").to_lowercase();
    let plain: String = first.chars().filter_map(unaccented).filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
    if plain.starts_with(|c: char| c.is_ascii_lowercase()) { plain.chars().take(32).collect() } else { String::new() }
}

fn unaccented(c: char) -> Option<char> {
    const FROM: &str = "àáâãäåāăąçćčďèéêëēėęěìíîïīįłñńňòóôõöōőřśšşťùúûüūůűųýÿžźż";
    const TO: &str = "aaaaaaaaacccdeeeeeeeeiiiiiilnnnooooooorsssstuuuuuuuuyyzzz";
    match FROM.chars().position(|f| f == c) {
        Some(n) => TO.chars().nth(n),
        None => Some(c),
    }
}

pub fn login_is_fine(login: &str) -> bool {
    let mut chars = login.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_') && login.len() <= 32 && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-') && !["root", "nobody", "nami", "greeter"].contains(&login)
}

/// Why an account name can't be used, matching `login_is_fine`'s rules; `also_taken` are taken too.
pub fn login_problem(login: &str, also_taken: &[&str]) -> Option<&'static str> {
    let reserved = ["root", "nobody", "nami", "greeter"].contains(&login) || also_taken.contains(&login);
    if login.is_empty() {
        Some("Enter an account name.")
    } else if reserved {
        Some("That account name is reserved. Choose another.")
    } else if login.len() > 32 {
        Some("Account names can be up to 32 characters.")
    } else if !login_is_fine(login) {
        Some("Account names use lowercase letters, digits, hyphens and underscores, and start with a letter.")
    } else {
        None
    }
}

#[allow(dead_code)]
pub fn hostname_is_fine(name: &str) -> bool {
    !name.is_empty() && name.len() <= 63 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Uses glibc's locale data if installed, else `KNOWN` plus the country code.
pub fn language_name(code: &str) -> String {
    let capital = |s: &str| {
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    if let Some((language, country)) = native_names(code) {
        return if country.is_empty() { capital(&language) } else { format!("{} ({country})", capital(&language)) };
    }
    let base = code.split('.').next().unwrap_or(code);
    let (lang, country) = base.split_once('_').unwrap_or((base, ""));
    let name = KNOWN.iter().find(|(l, _)| *l == lang).map(|(_, n)| n.to_string()).unwrap_or_else(|| lang.to_string());
    if country.is_empty() { name } else { format!("{name} ({country})") }
}

fn native_names(code: &str) -> Option<(String, String)> {
    let name = std::ffi::CString::new(code).ok()?;
    let locale = unsafe { libc::newlocale(libc::LC_ADDRESS_MASK, name.as_ptr(), std::ptr::null_mut()) };
    if locale.is_null() {
        return None;
    }
    // _NL_ADDRESS_LANG_NAME and _NL_ADDRESS_COUNTRY_NAME: items 8 and 1 of LC_ADDRESS (9).
    let item = |n: i32| {
        let s = unsafe { libc::nl_langinfo_l((9 << 16) | n, locale) };
        if s.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(s) }.to_string_lossy().into_owned() }
    };
    let (language, country) = (item(8), item(1));
    unsafe { libc::freelocale(locale) };
    (!language.is_empty()).then_some((language, country))
}

const KNOWN: &[(&str, &str)] = &[
    ("en", "English"), ("da", "Dansk"), ("sv", "Svenska"), ("nb", "Norsk bokmål"), ("nn", "Norsk nynorsk"), ("fi", "Suomi"), ("is", "Íslenska"),
    ("de", "Deutsch"), ("nl", "Nederlands"), ("fr", "Français"), ("es", "Español"), ("pt", "Português"), ("it", "Italiano"), ("ca", "Català"),
    ("pl", "Polski"), ("cs", "Čeština"), ("sk", "Slovenčina"), ("hu", "Magyar"), ("ro", "Română"), ("sl", "Slovenščina"), ("hr", "Hrvatski"),
    ("sr", "Српски"), ("bg", "Български"), ("el", "Ελληνικά"), ("tr", "Türkçe"), ("ru", "Русский"), ("uk", "Українська"), ("et", "Eesti"),
    ("lv", "Latviešu"), ("lt", "Lietuvių"), ("he", "עברית"), ("ar", "العربية"), ("fa", "فارسی"), ("hi", "हिन्दी"), ("bn", "বাংলা"), ("th", "ไทย"),
    ("vi", "Tiếng Việt"), ("id", "Bahasa Indonesia"), ("ms", "Bahasa Melayu"), ("zh", "中文"), ("ja", "日本語"), ("ko", "한국어"),
];

/// Limited to `layouts` (all if empty); falls back to `us`.
#[allow(dead_code)]
pub fn keyboard_for(language: &str, layouts: &[String]) -> String {
    let base = language.split('.').next().unwrap_or(language);
    let (lang, country) = base.split_once('_').unwrap_or((base, ""));
    let has = |l: &str| layouts.is_empty() || layouts.iter().any(|x| x == l);
    let said = match (lang, country) {
        (_, "US" | "NL" | "CN" | "TW" | "HK" | "IN" | "AU" | "NZ" | "PH" | "SG" | "ZA" | "ID" | "MY" | "IL") => "us",
        (_, "GB") => "gb",
        ("fr", "CA") => "ca",
        ("en", "CA") => "us",
        ("de" | "fr" | "it", "CH") => "ch",
        ("es", c) if c != "ES" => "latam",
        ("pt", "BR") => "br",
        (_, "KR") => "kr",
        (_, "JP") => "jp",
        (_, "CZ") => "cz",
        (_, "DK") => "dk",
        (_, "SE") => "se",
        (_, "NO") => "no",
        (_, "UA") => "ua",
        (_, "AT") => "at",
        (_, "BE") => "be",
        _ => "",
    };
    let own = country.to_lowercase();
    [said, own.as_str()].into_iter().find(|l| !l.is_empty() && has(l)).unwrap_or("us").to_string()
}

/// ada-laptop with a battery, else ada-computer; "namios" if the login has no usable characters.
#[allow(dead_code)]
pub fn computer_name(login: &str, laptop: bool) -> String {
    let login: String = login.chars().filter(|c| c.is_ascii_alphanumeric()).take(40).collect();
    if login.is_empty() {
        return "namios".into();
    }
    format!("{login}-{}", if laptop { "laptop" } else { "computer" })
}

/// Prefers zone.tab: zone1970.tab merges zones like Copenhagen and Oslo into Berlin.
#[allow(dead_code)]
pub fn zones() -> Vec<(String, String, String)> {
    let (tab, countries) = zone_files();
    zone_options(&tab, &countries)
}

fn zone_files() -> (String, String) {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("TZDIR").map(std::path::PathBuf::from).into_iter().collect();
    dirs.extend(["/etc/zoneinfo", "/run/current-system/sw/share/zoneinfo", "/usr/share/zoneinfo"].map(std::path::PathBuf::from));
    let Some(tab) = dirs.iter().flat_map(|d| [d.join("zone.tab"), d.join("zone1970.tab")]).find(|f| f.is_file()) else { return Default::default() };
    let countries = tab.parent().map(|d| std::fs::read_to_string(d.join("iso3166.tab")).unwrap_or_default()).unwrap_or_default();
    (std::fs::read_to_string(&tab).unwrap_or_default(), countries)
}

/// Its first entry in zone.tab.
#[allow(dead_code)]
pub fn country_zones() -> std::collections::HashMap<String, String> {
    first_zones(&zone_files().0)
}

fn first_zones(tab: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for l in tab.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = l.split('\t').collect();
        if let (Some(codes), Some(zone)) = (f.first(), f.get(2)) {
            for c in codes.split(',') {
                out.entry(c.trim().to_string()).or_insert_with(|| zone.trim().to_string());
            }
        }
    }
    out
}

/// Adds UTC; sorted by label, deduplicated.
#[allow(dead_code)]
pub fn zone_options(tab: &str, countries: &str) -> Vec<(String, String, String)> {
    let country: std::collections::HashMap<&str, &str> = countries.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('\t')).map(|(c, n)| (c.trim(), n.trim())).collect();
    let mut out: Vec<(String, String, String)> = tab
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let code = parts.next()?.split(',').next()?.trim().to_string();
            let zone = parts.nth(1)?.trim();
            let city = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ");
            let label = match country.get(code.as_str()) {
                Some(name) => format!("{city}, {name}"),
                None => city,
            };
            Some((zone.to_string(), label, code))
        })
        .collect();
    out.push(("UTC".into(), "UTC".into(), String::new()));
    out.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_an_account_name_cant_be_used() {
        assert_eq!(login_problem("ada", &[]), None);
        assert_eq!(login_problem("ada_l-2", &[]), None);
        assert_eq!(login_problem("", &[]), Some("Enter an account name."));
        assert_eq!(login_problem("root", &[]), Some("That account name is reserved. Choose another."));
        assert_eq!(login_problem("namios", &["namios"]), Some("That account name is reserved. Choose another."));
        assert!(login_problem("Ada", &[]).unwrap().starts_with("Account names use"));
        assert!(login_problem("1ada", &[]).unwrap().starts_with("Account names use"));
        assert_eq!(login_problem(&"a".repeat(33), &[]), Some("Account names can be up to 32 characters."));
    }

    #[test]
    fn a_keyboard_for_a_language() {
        let layouts: Vec<String> = ["us", "gb", "dk", "de", "fr", "ch", "latam", "es", "br", "pt", "jp", "se", "no", "fi"].map(String::from).to_vec();
        for (language, layout) in [("da_DK.UTF-8", "dk"), ("en_US.UTF-8", "us"), ("en_GB.UTF-8", "gb"), ("de_DE.UTF-8", "de"), ("de_CH.UTF-8", "ch"), ("nl_NL.UTF-8", "us"), ("es_MX.UTF-8", "latam"), ("es_ES.UTF-8", "es"), ("pt_BR.UTF-8", "br"), ("ja_JP.UTF-8", "jp"), ("nb_NO.UTF-8", "no"), ("fi_FI.UTF-8", "fi"), ("xx_YY.UTF-8", "us"), ("C.UTF-8", "us")] {
            assert_eq!(keyboard_for(language, &layouts), layout, "{language}");
        }
    }

    #[test]
    fn time_zones_by_city_and_country_and_each_countrys_own() {
        let tab = "# comment\nDK\t+5540+01235\tEurope/Copenhagen\nUS\t+404251-0740023\tAmerica/New_York\tEastern (most areas)\nUS\t+415100-0873900\tAmerica/Chicago\n";
        let z = zone_options(tab, "US\tUnited States\nDK\tDenmark\n");
        assert!(z.contains(&("America/New_York".into(), "New York, United States".into(), "US".into())));
        let first = first_zones(tab);
        assert_eq!((first["US"].as_str(), first["DK"].as_str()), ("America/New_York", "Europe/Copenhagen"));
    }

    #[test]
    fn a_computers_name_after_its_person() {
        assert_eq!(computer_name("ada", true), "ada-laptop");
        assert_eq!(computer_name("ada", false), "ada-computer");
        assert!(hostname_is_fine(&computer_name("a_b-c", true)));
        assert_eq!(computer_name("", true), "namios");
    }
}
