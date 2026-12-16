//! LocalSend protocol v2 messages. Incoming JSON is parsed leniently (older versions omit
//! fields); outgoing JSON matches LocalSend 1.x.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4};

use serde::{Deserialize, Serialize};

/// Both the HTTPS server and the multicast group.
pub const PORT: u16 = 53317;
pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
pub const VERSION: &str = "2.1";
pub const REGISTER: &str = "/api/localsend/v2/register";
pub const INFO: &str = "/api/localsend/v2/info";
pub const PREPARE: &str = "/api/localsend/v2/prepare-upload";
pub const UPLOAD: &str = "/api/localsend/v2/upload";
pub const CANCEL: &str = "/api/localsend/v2/cancel";

pub fn group() -> SocketAddrV4 {
    SocketAddrV4::new(GROUP, PORT)
}

fn version() -> String {
    "2.0".into()
}
fn port() -> u16 {
    PORT
}
fn https() -> String {
    "https".into()
}

/// A `register` response has no port or protocol; the caller fills them in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub alias: String,
    #[serde(default = "version")]
    pub version: String,
    #[serde(default)]
    pub device_model: Option<String>,
    #[serde(default)]
    pub device_type: Option<String>,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default = "port")]
    pub port: u16,
    #[serde(default = "https")]
    pub protocol: String,
    #[serde(default)]
    pub download: bool,
    /// v1 used `announcement`; current LocalSend sends both, so both are written and either is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announce: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announcement: Option<bool>,
}

impl Info {
    pub fn ours(alias: &str, fingerprint: &str, port: u16) -> Info {
        Info {
            alias: alias.to_string(),
            version: VERSION.into(),
            device_model: Some("namiOS".into()),
            device_type: Some("desktop".into()),
            fingerprint: fingerprint.to_string(),
            port,
            protocol: "https".into(),
            download: false,
            announce: None,
            announcement: None,
        }
    }

    pub fn datagram(&self, announce: bool) -> Vec<u8> {
        let mut said = self.clone();
        said.announce = Some(announce);
        said.announcement = Some(announce);
        serde_json::to_vec(&said).unwrap_or_default()
    }

    /// Without the multicast fields.
    pub fn plain(&self) -> Vec<u8> {
        let mut said = self.clone();
        said.announce = None;
        said.announcement = None;
        serde_json::to_vec(&said).unwrap_or_default()
    }

    pub fn announcing(&self) -> bool {
        self.announce.or(self.announcement).unwrap_or(false)
    }

    pub fn https(&self) -> bool {
        !self.protocol.eq_ignore_ascii_case("http")
    }

    pub fn mobile(&self) -> bool {
        self.device_type.as_deref() == Some("mobile")
    }
}

/// Requires an alias, fingerprint and port.
pub fn heard(datagram: &[u8]) -> Option<Info> {
    if datagram.len() > 16 * 1024 {
        return None;
    }
    let info: Info = serde_json::from_slice(datagram).ok()?;
    (!info.alias.trim().is_empty() && !info.fingerprint.is_empty() && info.port != 0).then_some(info)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    pub id: String,
    /// Files from a folder include their relative path.
    pub file_name: String,
    pub size: u64,
    #[serde(default)]
    pub file_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Prepare {
    pub info: Info,
    pub files: BTreeMap<String, FileMeta>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub session_id: String,
    pub files: BTreeMap<String, String>,
}

pub fn query(target: &str) -> (String, BTreeMap<String, String>) {
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let pairs = q.split('&').filter(|p| !p.is_empty()).map(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        (decode(k), decode(v))
    });
    (path.to_string(), pairs.collect())
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
                out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}

/// Drops empty, `.` and `..` parts so names can't escape the folder. `None` if empty or > 32 parts.
pub fn safe_parts(file_name: &str) -> Option<Vec<String>> {
    let parts: Vec<String> = file_name
        .split(['/', '\\'])
        .map(|p| p.trim_matches(|c: char| c.is_control()).trim().to_string())
        .filter(|p| !p.is_empty() && p != "." && p != "..")
        .map(|p| p.replace(':', "_").chars().filter(|c| !c.is_control()).take(255).collect::<String>())
        .filter(|p: &String| !p.is_empty())
        .collect();
    if parts.is_empty() || parts.len() > 32 { None } else { Some(parts) }
}

pub fn free_name(taken: impl Fn(&str) -> bool, name: &str) -> String {
    if !taken(name) {
        return name.to_string();
    }
    // "a.tar.gz" keeps ".tar.gz" (extensions up to 12 bytes).
    let (stem, ext) = match name.find('.').filter(|&i| i > 0) {
        Some(i) if name[i..].len() <= 12 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..).map(|n| format!("{stem} {n}{ext}")).find(|n| !taken(n)).unwrap_or_else(|| name.to_string())
}

pub fn size_said(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return if bytes == 1 { "1 byte".into() } else { format!("{bytes} bytes") };
    }
    let mut v = bytes as f64 / 1000.;
    let mut unit = 0;
    while v >= 999.95 && unit < UNITS.len() - 1 {
        v /= 1000.;
        unit += 1;
    }
    if v >= 100. || unit == 0 { format!("{:.0} {}", v, UNITS[unit]) } else { format!("{:.1} {}", v, UNITS[unit]) }
}

pub fn offered(files: &[FileMeta]) -> (String, String) {
    let total: u64 = files.iter().map(|f| f.size).sum();
    let shown = |f: &FileMeta| format!("\u{201c}{}\u{201d}", f.file_name.rsplit(['/', '\\']).next().unwrap_or(&f.file_name));
    let photos = files.iter().all(|f| f.file_type.starts_with("image/"));
    let videos = files.iter().all(|f| f.file_type.starts_with("video/"));
    let what = match files {
        [] => "nothing".to_string(),
        [one] => shown(one),
        [a, b] => format!("{} and {}", shown(a), shown(b)),
        many if photos => format!("{} photos", many.len()),
        many if videos => format!("{} videos", many.len()),
        many => format!("{} files", many.len()),
    };
    (what, size_said(total))
}

pub fn counted(files: &[FileMeta]) -> String {
    let kind = if files.iter().all(|f| f.file_type.starts_with("image/")) {
        "photo"
    } else if files.iter().all(|f| f.file_type.starts_with("video/")) {
        "video"
    } else {
        "file"
    };
    if files.len() == 1 { format!("a {kind}") } else { format!("{} {kind}s", files.len()) }
}

pub fn type_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "apk" => "application/vnd.android.package-archive",
        "txt" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

pub fn random_hex(bytes: usize) -> String {
    use std::io::Read;
    let mut b = vec![0u8; bytes];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        // Fallback if /dev/urandom is unreadable: mix time and PID.
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) ^ u128::from(std::process::id());
        for (i, x) in b.iter_mut().enumerate() {
            *x = (seed.rotate_left((i * 7) as u32) as u8) ^ (i as u8).wrapping_mul(151);
        }
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_announcement_as_localsend_says_it() {
        let said = br#"{"alias":"Nice Orange","version":"2.0","deviceModel":"Samsung","deviceType":"mobile","fingerprint":"abc123","port":53317,"protocol":"https","download":true,"announce":true}"#;
        let info = heard(said).unwrap();
        assert_eq!(info.alias, "Nice Orange");
        assert_eq!(info.device_model.as_deref(), Some("Samsung"));
        assert!(info.mobile() && info.announcing() && info.https());
        assert!(heard(br#"{"alias":"A","fingerprint":"f","announcement":true}"#).unwrap().announcing());
        let answer = heard(br#"{"alias":"A","fingerprint":"f","port":53317,"protocol":"http","announce":false,"deviceType":null}"#).unwrap();
        assert!(!answer.announcing() && !answer.https() && answer.device_type.is_none());
        assert_eq!(heard(b"hello"), None);
        assert_eq!(heard(br#"{"alias":"","fingerprint":"f"}"#), None);
        assert_eq!(heard(br#"{"alias":"A","fingerprint":""}"#), None);
    }

    #[test]
    fn ours_as_its_said() {
        let me = Info::ours("adas-laptop", "ff00", PORT);
        let v: serde_json::Value = serde_json::from_slice(&me.datagram(true)).unwrap();
        assert_eq!(v["alias"], "adas-laptop");
        assert_eq!(v["deviceModel"], "namiOS");
        assert_eq!(v["deviceType"], "desktop");
        assert_eq!(v["protocol"], "https");
        assert_eq!(v["port"], 53317);
        assert_eq!(v["announce"], true);
        assert_eq!(v["announcement"], true);
        let plain: serde_json::Value = serde_json::from_slice(&me.plain()).unwrap();
        assert!(plain.get("announce").is_none() && plain.get("announcement").is_none());
        assert_eq!(heard(&me.datagram(false)).unwrap().announcing(), false);
    }

    #[test]
    fn an_offer_and_its_answer() {
        let said = r#"{"info":{"alias":"Pixel","version":"2.0","deviceModel":"Google","deviceType":"mobile","fingerprint":"x","port":53317,"protocol":"https","download":false},
            "files":{"f1":{"id":"f1","fileName":"IMG_1.jpg","size":2400000,"fileType":"image/jpeg","sha256":null,"preview":null},
                     "f2":{"id":"f2","fileName":"IMG_2.jpg","size":1000,"fileType":"image/jpeg"}}}"#;
        let p: Prepare = serde_json::from_str(said).unwrap();
        assert_eq!(p.info.alias, "Pixel");
        assert_eq!(p.files["f1"].size, 2_400_000);
        let files: Vec<FileMeta> = p.files.values().cloned().collect();
        assert_eq!(offered(&files), ("\u{201c}IMG_1.jpg\u{201d} and \u{201c}IMG_2.jpg\u{201d}".into(), "2.4 MB".into()));
        let a = Accepted { session_id: "s".into(), files: [("f1".to_string(), "t1".to_string())].into() };
        assert_eq!(serde_json::to_string(&a).unwrap(), r#"{"sessionId":"s","files":{"f1":"t1"}}"#);
    }

    #[test]
    fn whats_offered_said() {
        let f = |n: &str, t: &str| FileMeta { id: n.into(), file_name: n.into(), size: 1, file_type: t.into(), ..Default::default() };
        assert_eq!(offered(&[f("Trip/a.jpg", "image/jpeg")]).0, "\u{201c}a.jpg\u{201d}");
        assert_eq!(offered(&[f("a", "image/png"), f("b", "image/png"), f("c", "image/jpeg")]).0, "3 photos");
        assert_eq!(offered(&[f("a", "video/mp4"), f("b", "video/mp4"), f("c", "video/mp4")]).0, "3 videos");
        assert_eq!(offered(&[f("a", "image/png"), f("b", "x"), f("c", "")]).0, "3 files");
        assert_eq!(counted(&[f("a", "image/png"), f("b", "x")]), "2 files");
        assert_eq!(counted(&[f("a", "video/mp4"), f("b", "video/mp4")]), "2 videos");
        assert_eq!(counted(&[f("a", "image/png")]), "a photo");
    }

    #[test]
    fn sizes_as_a_mac_says_them() {
        assert_eq!(size_said(0), "0 bytes");
        assert_eq!(size_said(1), "1 byte");
        assert_eq!(size_said(999), "999 bytes");
        assert_eq!(size_said(1000), "1 KB");
        assert_eq!(size_said(512_000), "512 KB");
        assert_eq!(size_said(2_400_000), "2.4 MB");
        assert_eq!(size_said(999_999), "1.0 MB");
        assert_eq!(size_said(150_000_000), "150 MB");
        assert_eq!(size_said(3_210_000_000), "3.2 GB");
    }

    #[test]
    fn queries_decoded() {
        let (path, q) = query("/api/localsend/v2/upload?sessionId=abc&fileId=a%20b&token=x+y&empty");
        assert_eq!(path, UPLOAD);
        assert_eq!(q["sessionId"], "abc");
        assert_eq!(q["fileId"], "a b");
        assert_eq!(q["token"], "x y");
        assert_eq!(q["empty"], "");
        assert_eq!(query("/x?a=%zz%4").1["a"], "%zz%4");
        assert_eq!(encode("a b/ü"), "a%20b%2F%C3%BC");
        assert_eq!(query(&format!("/x?id={}", encode("a b&c=d"))).1["id"], "a b&c=d");
    }

    #[test]
    fn names_kept_inside_the_folder() {
        assert_eq!(safe_parts("photo.jpg"), Some(vec!["photo.jpg".into()]));
        assert_eq!(safe_parts("Trip/day 1/a.jpg"), Some(vec!["Trip".into(), "day 1".into(), "a.jpg".into()]));
        assert_eq!(safe_parts("../../.bashrc"), Some(vec![".bashrc".into()]));
        assert_eq!(safe_parts("/etc/passwd"), Some(vec!["etc".into(), "passwd".into()]));
        assert_eq!(safe_parts("C:\\Users\\a.txt"), Some(vec!["C_".into(), "Users".into(), "a.txt".into()]));
        assert_eq!(safe_parts("a\u{0}b\n.txt"), Some(vec!["ab.txt".into()]));
        assert_eq!(safe_parts("../.."), None);
        assert_eq!(safe_parts(""), None);
    }

    #[test]
    fn free_names_as_downloads_has_them() {
        let taken = ["a.jpg", "a 2.jpg", "notes", "x.tar.gz"];
        let t = |n: &str| taken.contains(&n);
        assert_eq!(free_name(t, "b.jpg"), "b.jpg");
        assert_eq!(free_name(t, "a.jpg"), "a 3.jpg");
        assert_eq!(free_name(t, "notes"), "notes 2");
        assert_eq!(free_name(t, "x.tar.gz"), "x 2.tar.gz");
    }

    #[test]
    fn random_is_hex_and_differs() {
        let (a, b) = (random_hex(16), random_hex(16));
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
