//! Client for tailscaled's local API over its Unix socket.
//! The operator can change settings without a password; other users get read-only status.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::{Value, json};

pub const SOCKET: &str = "/run/tailscale/tailscaled.sock";

fn socket() -> String {
    std::env::var("NAMI_TAILSCALE_SOCKET").unwrap_or_else(|_| SOCKET.to_string())
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub dns: String,
    pub address: String,
    pub os: String,
    pub online: bool,
    pub exit_option: bool,
    pub exit: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Now {
    pub state: String,
    pub auth_url: String,
    pub me: Device,
    pub user: String,
    pub tailnet: String,
    pub devices: Vec<Device>,
}

impl Now {
    pub fn signed_in(&self) -> bool {
        matches!(self.state.as_str(), "Running" | "Stopped" | "Starting")
    }
    pub fn running(&self) -> bool {
        self.state == "Running" || self.state == "Starting"
    }
    pub fn exit_node(&self) -> Option<&Device> {
        self.devices.iter().find(|d| d.exit)
    }
}

pub fn there() -> bool {
    std::path::Path::new(&socket()).exists()
}

fn ask(method: &str, path: &str, body: Option<&Value>) -> Option<(u16, String)> {
    let mut stream = UnixStream::connect(socket()).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let request = format!(
        "{method} /localapi/v0/{path} HTTP/1.0\r\nHost: local-tailscaled.sock\r\nSec-Tailscale: localapi\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut said = String::new();
    stream.read_to_string(&mut said).ok()?;
    let (head, rest) = said.split_once("\r\n\r\n")?;
    let code = head.split_whitespace().nth(1)?.parse().ok()?;
    Some((code, rest.to_string()))
}

fn device_of(v: &Value) -> Device {
    let dns = v["DNSName"].as_str().unwrap_or("").trim_end_matches('.').to_string();
    let host = v["HostName"].as_str().unwrap_or("");
    let name = dns.split('.').next().filter(|n| !n.is_empty()).unwrap_or(host).to_string();
    let addresses: Vec<&str> = v["TailscaleIPs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    Device {
        id: v["ID"].as_str().unwrap_or("").to_string(),
        name,
        dns,
        address: addresses.iter().find(|a| !a.contains(':')).or(addresses.first()).unwrap_or(&"").to_string(),
        os: v["OS"].as_str().unwrap_or("").to_string(),
        online: v["Online"].as_bool().unwrap_or(false),
        exit_option: v["ExitNodeOption"].as_bool().unwrap_or(false),
        exit: v["ExitNode"].as_bool().unwrap_or(false),
    }
}

pub fn now_in(status: &Value) -> Now {
    let me = device_of(&status["Self"]);
    let user_id = status["Self"]["UserID"].to_string();
    let mut devices: Vec<Device> = status["Peer"].as_object().into_iter().flat_map(|m| m.values()).map(device_of).collect();
    devices.sort_by_key(|d| (!d.online, d.name.to_lowercase()));
    Now {
        state: status["BackendState"].as_str().unwrap_or("").to_string(),
        auth_url: status["AuthURL"].as_str().unwrap_or("").to_string(),
        me,
        user: status["User"][&user_id]["LoginName"].as_str().unwrap_or("").to_string(),
        tailnet: status["CurrentTailnet"]["Name"].as_str().unwrap_or("").to_string(),
        devices,
    }
}

pub fn read() -> Option<Now> {
    let (code, said) = ask("GET", "status", None)?;
    (code == 200).then(|| now_in(&serde_json::from_str(&said).unwrap_or_default()))
}

/// Only the operator or root may; others get "not allowed".
fn prefs(change: Value) -> Result<(), String> {
    match ask("PATCH", "prefs", Some(&change)) {
        Some((200, _)) => Ok(()),
        Some((403, _)) => Err("not allowed".into()),
        Some((_, said)) => Err(said.trim().to_string()),
        None => Err("tailscaled isn't running".into()),
    }
}

pub fn set_running(on: bool) -> Result<(), String> {
    prefs(json!({ "WantRunning": on, "WantRunningSet": true }))
}

pub fn set_exit_node(id: &str) -> Result<(), String> {
    prefs(json!({ "ExitNodeID": id, "ExitNodeIDSet": true }))
}

/// Polls up to 10 s for the auth URL. Returns "" if already signed in.
pub fn sign_in() -> Result<String, String> {
    set_running(true)?;
    match ask("POST", "login-interactive", None) {
        Some((200 | 204, _)) => {}
        Some((403, _)) => return Err("not allowed".into()),
        _ => return Err("tailscaled isn't running".into()),
    }
    for _ in 0..40 {
        if let Some(now) = read() {
            if !now.auth_url.is_empty() {
                return Ok(now.auth_url);
            }
            if now.signed_in() {
                return Ok(String::new());
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("no sign-in page came".into())
}

pub fn sign_out() -> Result<(), String> {
    match ask("POST", "logout", None) {
        Some((200 | 204, _)) => Ok(()),
        Some((403, _)) => Err("not allowed".into()),
        _ => Err("tailscaled isn't running".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_the_status_says() {
        let status = json!({
            "BackendState": "Running", "AuthURL": "",
            "Self": { "ID": "nA", "HostName": "namios", "DNSName": "namios.tail1.ts.net.", "TailscaleIPs": ["100.64.0.1", "fd7a::1"], "OS": "linux", "Online": true, "UserID": 7 },
            "User": { "7": { "LoginName": "ada@example.com" } },
            "CurrentTailnet": { "Name": "example.com" },
            "Peer": {
                "k1": { "ID": "nB", "HostName": "Ada’s MacBook", "DNSName": "macbook.tail1.ts.net.", "TailscaleIPs": ["fd7a::2", "100.64.0.2"], "OS": "macOS", "Online": false },
                "k2": { "ID": "nC", "HostName": "pi", "DNSName": "pi.tail1.ts.net.", "TailscaleIPs": ["100.64.0.3"], "OS": "linux", "Online": true, "ExitNodeOption": true, "ExitNode": true }
            }
        });
        let now = now_in(&status);
        assert!(now.running() && now.signed_in());
        assert_eq!((now.me.name.as_str(), now.me.address.as_str()), ("namios", "100.64.0.1"));
        assert_eq!(now.user, "ada@example.com");
        assert_eq!(now.devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["pi", "macbook"]);
        assert_eq!(now.devices[1].address, "100.64.0.2");
        assert_eq!(now.exit_node().map(|d| d.id.as_str()), Some("nC"));
        let waiting = now_in(&json!({ "BackendState": "NeedsLogin", "AuthURL": "https://login.tailscale.com/a/x" }));
        assert!(!waiting.signed_in());
        assert_eq!(waiting.auth_url, "https://login.tailscale.com/a/x");
    }

    /// `NAMI_TAILSCALE_SOCKET=… cargo test -- --ignored live`.
    #[test]
    #[ignore]
    fn live() {
        let now = read().expect("a tailscaled");
        eprintln!("{now:?}");
        set_running(false).unwrap();
        assert!(!read().unwrap().running());
        eprintln!("sign in at {}", sign_in().unwrap());
    }
}
