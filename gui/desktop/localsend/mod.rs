//! Nearby sharing over the LocalSend protocol v2 (github.com/localsend/protocol), implemented
//! natively so Receiving fits Control Center, Settings and notifications.
//! `protocol`, `http`, `tls`: messages and transport; `discover`: finding devices;
//! `receive` + `service`: the receiving server; `send`: sending (Nearby sheet).

pub mod discover;
pub mod http;
pub mod protocol;
pub mod receive;
pub mod send;
pub mod service;
pub mod tls;

/// All bytes except alphanumerics and `/-_.~` are escaped.
pub fn uri_path(p: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    p.as_os_str().as_bytes().iter().map(|&c| if c.is_ascii_alphanumeric() || b"/-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}
