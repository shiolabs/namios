//! Joining and leaving Wi-Fi via nmcli. Calls block for seconds: keep them off the UI thread.

use std::process::{Command, Output};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
pub enum Refused {
    Password,
    Other,
}

impl Refused {
    pub fn say(self, network: &str) -> String {
        match self {
            Refused::Password => format!("Incorrect password for “{network}”. Try again."),
            Refused::Other => format!("Couldn't connect to {network}."),
        }
    }
}

/// Unescapes `\:` and `\\`.
pub fn fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.last_mut().unwrap().extend(chars.next()),
            ':' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// Output forced to English (`LC_ALL=C`) because it's parsed.
fn said(out: Option<Output>) -> (bool, String) {
    match out {
        Some(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))),
        None => (false, String::new()),
    }
}

fn nmcli(args: &[&str]) -> (bool, String) {
    said(crate::bounded::output(Command::new("nmcli").env("LC_ALL", "C").args(args), Duration::from_secs(90)))
}

/// `input` on stdin, so a password never appears in the process list.
fn nmcli_told(args: &[&str], input: &str) -> (bool, String) {
    said(crate::bounded::told(Command::new("nmcli").env("LC_ALL", "C").args(args), input, Duration::from_secs(90)))
}

/// (UUID, SSID). Keyed by UUID: profile names can repeat or match another SSID.
/// A profile's SSID is asked once (an nmcli run each): the list is read every few seconds.
fn saved() -> Vec<(String, String)> {
    static SSIDS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    let (_, list) = nmcli(&["-t", "-f", "UUID,TYPE", "connection", "show"]);
    let uuids: Vec<String> = list.lines().map(fields).filter(|f| f.len() >= 2 && f[1] == "802-11-wireless").map(|f| f[0].clone()).collect();
    let known: Vec<(String, String)> = SSIDS.lock().map(|k| k.clone()).unwrap_or_default();
    let out: Vec<(String, String)> = uuids
        .into_iter()
        .map(|uuid| match known.iter().find(|(u, _)| *u == uuid) {
            Some(k) => k.clone(),
            None => {
                let (_, ssid) = nmcli(&["-e", "no", "-g", "802-11-wireless.ssid", "connection", "show", "uuid", &uuid]);
                (uuid, ssid.trim_end_matches('\n').to_string())
            }
        })
        .collect();
    if let Ok(mut k) = SSIDS.lock() {
        *k = out.clone();
    }
    out
}

fn uuid_in(said: &str) -> Option<String> {
    let (_, rest) = said.rsplit_once('(')?;
    let (uuid, _) = rest.split_once(')')?;
    let ok = uuid.len() == 36 && uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') && uuid.matches('-').count() == 4;
    ok.then(|| uuid.to_string())
}

/// SSID, or the strongest BSSID for an SSID nmcli would parse as an option ("-", "--help").
fn connect_target(network: &str, list: &str) -> Option<String> {
    if !network.starts_with('-') {
        return Some(network.to_string());
    }
    list.lines()
        .map(fields)
        .filter(|f| f.len() >= 3 && f[0] == network)
        .max_by_key(|f| f[2].parse::<u32>().unwrap_or(0))
        .map(|f| f[1].clone())
}

pub fn known() -> Vec<String> {
    saved().into_iter().map(|(_, ssid)| ssid).collect()
}

fn refused(said: &str) -> Refused {
    if said.contains("Secrets were required") || said.contains("psk") { Refused::Password } else { Refused::Other }
}

/// A newly created profile is deleted on failure, so a wrong password is never retried silently.
pub fn join(network: &str, password: Option<&str>) -> Result<(), Refused> {
    let wait = ["--wait", "60"];
    // First line only: nmcli's editor would run further lines as commands.
    let password = password.map(|p| p.lines().next().unwrap_or(""));
    let Some(password) = password else {
        let (_, list) = nmcli(&["-t", "-f", "SSID,BSSID,SIGNAL", "device", "wifi", "list", "--rescan", "no"]);
        let Some(target) = connect_target(network, &list) else { return Err(Refused::Other) };
        let (done, said) = nmcli(&[&wait[..], &["device", "wifi", "connect", &target]].concat());
        return if done { Ok(()) } else { Err(refused(&said)) };
    };
    // Password via the editor on stdin (not the command line); `--ask` would retry a wrong one for a
    // minute. Always use the UUID: another profile may share the name.
    let made = match saved().into_iter().find(|(_, ssid)| ssid == network) {
        Some((uuid, _)) => (uuid, false),
        None => {
            let (done, said) = nmcli(&["connection", "add", "type", "wifi", "ifname", "*", "con-name", network, "ssid", network, "wifi-sec.key-mgmt", key_management(network)]);
            if !done {
                return Err(refused(&said));
            }
            let Some(uuid) = uuid_in(&said) else { return Err(Refused::Other) };
            (uuid, true)
        }
    };
    let (uuid, new) = made;
    let (done, said) = match nmcli_told(&["connection", "edit", "uuid", &uuid], &format!("set 802-11-wireless-security.psk {password}\nsave persistent\nquit\n")) {
        (true, _) => nmcli(&[&wait[..], &["connection", "up", "uuid", &uuid]].concat()),
        failed => failed,
    };
    if !done && new {
        nmcli(&["connection", "delete", "uuid", &uuid]);
    }
    if done { Ok(()) } else { Err(refused(&said)) }
}

/// WPA-Enterprise (802.1X: eduroam, offices): a name and password, not one shared password.
/// `security` is nmcli's SECURITY column ("WPA2 802.1X").
pub fn enterprise(security: &str) -> bool {
    security.contains("802.1X")
}

/// The sign-in of an 802.1X network. `domain` (like "example.edu"): the server's certificate
/// must be from a trusted authority for that domain; without it, the certificate isn't checked.
pub struct SignIn<'a> {
    pub identity: &'a str,
    pub password: &'a str,
    pub domain: Option<&'a str>,
}

/// nmcli's settings for PEAP or TTLS with MSCHAPv2 inside, the usual enterprise (and eduroam) setup.
fn enterprise_settings(identity: &str, domain: Option<&str>) -> Vec<String> {
    let mut set: Vec<String> = ["wifi-sec.key-mgmt", "wpa-eap", "802-1x.eap", "peap,ttls", "802-1x.phase2-auth", "mschapv2", "802-1x.identity", identity].iter().map(|s| s.to_string()).collect();
    match domain.map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => set.extend(["802-1x.system-ca-certs", "yes", "802-1x.domain-suffix-match", d].map(String::from)),
        None => set.extend(["802-1x.system-ca-certs", "no", "802-1x.domain-suffix-match", ""].map(String::from)),
    }
    set
}

/// Like `join` for an 802.1X network: the profile made (or the saved one, changed) gets the
/// name, the password via nmcli's editor on stdin, and the certificate check.
pub fn join_enterprise(network: &str, sign_in: &SignIn) -> Result<(), Refused> {
    let identity = sign_in.identity.lines().next().unwrap_or("").trim();
    let password = sign_in.password.lines().next().unwrap_or("");
    let settings = enterprise_settings(identity, sign_in.domain);
    let settings: Vec<&str> = settings.iter().map(String::as_str).collect();
    let (uuid, new) = match saved().into_iter().find(|(_, ssid)| ssid == network) {
        Some((uuid, _)) => {
            let (done, said) = nmcli(&[&["connection", "modify", "uuid", &uuid][..], &settings].concat());
            if !done {
                return Err(refused(&said));
            }
            (uuid, false)
        }
        None => {
            let (done, said) = nmcli(&[&["connection", "add", "type", "wifi", "ifname", "*", "con-name", network, "ssid", network][..], &settings].concat());
            if !done {
                return Err(refused(&said));
            }
            let Some(uuid) = uuid_in(&said) else { return Err(Refused::Other) };
            (uuid, true)
        }
    };
    let (done, said) = match nmcli_told(&["connection", "edit", "uuid", &uuid], &format!("set 802-1x.password {password}\nsave persistent\nquit\n")) {
        (true, _) => nmcli(&["--wait", "60", "connection", "up", "uuid", &uuid]),
        failed => failed,
    };
    if !done && new {
        nmcli(&["connection", "delete", "uuid", &uuid]);
    }
    if done { Ok(()) } else { Err(refused(&said)) }
}

/// What joining without a domain trusts, said where the name and password are asked.
pub const UNCHECKED: &str = "Without a domain, the network's certificate isn't checked: anyone can pose as this network. Your network's administrator can tell you the domain.";

/// WPA2/3 mixed networks accept `wpa-psk` too.
fn key_management(network: &str) -> &'static str {
    let (_, list) = nmcli(&["-t", "-f", "SSID,SECURITY", "device", "wifi", "list", "--rescan", "no"]);
    let security = list.lines().map(fields).find(|f| f.len() >= 2 && f[0] == network).map(|f| f[1].clone()).unwrap_or_default();
    if security.contains("WPA3") && !security.contains("WPA2") { "sae" } else { "wpa-psk" }
}

pub fn leave() {
    let (_, devices) = nmcli(&["-t", "-f", "TYPE,STATE,CON-UUID", "device"]);
    for f in devices.lines().map(fields).filter(|f| f.len() >= 3 && f[0] == "wifi" && f[1] == "connected" && !f[2].is_empty()) {
        nmcli(&["connection", "down", "uuid", &f[2]]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colon_in_a_name() {
        assert_eq!(fields(r" :Cafe\:Open:100:"), [" ", "Cafe:Open", "100", ""]);
        assert_eq!(fields(r"*:a\\b:40:WPA2"), ["*", r"a\b", "40", "WPA2"]);
    }

    #[test]
    fn the_profile_made_is_the_one_used() {
        let said = "Connection 'Wired connection 1' (5d3c1a2e-8f7b-4a51-9c3e-2b1f0e9d8c7a) successfully added.\n";
        assert_eq!(uuid_in(said).as_deref(), Some("5d3c1a2e-8f7b-4a51-9c3e-2b1f0e9d8c7a"));
        assert_eq!(uuid_in("Connection 'x (y)' successfully added."), None);
        assert_eq!(uuid_in(""), None);
    }

    #[test]
    fn a_network_named_as_an_option_is_joined_by_its_access_point() {
        let list = "Cafe:AA\\:BB\\:CC\\:DD\\:EE\\:01:40\n-:AA\\:BB\\:CC\\:DD\\:EE\\:02:30\n-:AA\\:BB\\:CC\\:DD\\:EE\\:03:70\n";
        assert_eq!(connect_target("Cafe", list).as_deref(), Some("Cafe"));
        assert_eq!(connect_target("-", list).as_deref(), Some("AA:BB:CC:DD:EE:03"));
        assert_eq!(connect_target("--help", list), None);
    }

    #[test]
    fn an_enterprise_network_checks_its_certificate_only_with_a_domain() {
        assert!(enterprise("WPA2 802.1X") && enterprise("WPA1 WPA2 802.1X") && !enterprise("WPA2") && !enterprise(""));
        let checked = enterprise_settings("ada@example.edu", Some(" example.edu "));
        assert_eq!(checked, ["wifi-sec.key-mgmt", "wpa-eap", "802-1x.eap", "peap,ttls", "802-1x.phase2-auth", "mschapv2", "802-1x.identity", "ada@example.edu", "802-1x.system-ca-certs", "yes", "802-1x.domain-suffix-match", "example.edu"]);
        let unchecked = enterprise_settings("ada", Some(""));
        assert_eq!(&unchecked[8..], ["802-1x.system-ca-certs", "no", "802-1x.domain-suffix-match", ""]);
    }

    #[test]
    fn what_nmcli_says() {
        assert!(refused("Error: Connection activation failed: Secrets were required, but not provided.") == Refused::Password);
        assert!(refused("Error: 802-11-wireless-security.psk: property is invalid.") == Refused::Password);
        assert!(refused("Error: No network with SSID 'x' found.") == Refused::Other);
    }
}
