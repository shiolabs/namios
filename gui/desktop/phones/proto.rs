//! KDE Connect packets (protocol 8): one JSON object per line; a payload follows over a
//! separate connection at `payloadTransferInfo.port`.

use serde_json::{Map, Value, json};

pub const VERSION: i64 = 8;
pub const IDENTITY: &str = "kdeconnect.identity";
pub const PAIR: &str = "kdeconnect.pair";
pub const PING: &str = "kdeconnect.ping";
pub const BATTERY: &str = "kdeconnect.battery";
pub const BATTERY_REQUEST: &str = "kdeconnect.battery.request";
pub const CLIPBOARD: &str = "kdeconnect.clipboard";
pub const CLIPBOARD_CONNECT: &str = "kdeconnect.clipboard.connect";
pub const NOTIFICATION: &str = "kdeconnect.notification";
pub const NOTIFICATION_REQUEST: &str = "kdeconnect.notification.request";
pub const SHARE: &str = "kdeconnect.share.request";
pub const FIND_MY_PHONE: &str = "kdeconnect.findmyphone.request";

pub const MAX_IDENTITY: usize = 8192;

#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    pub kind: String,
    pub body: Map<String, Value>,
    pub payload_size: Option<i64>,
    pub transfer_port: Option<u16>,
}

impl Packet {
    pub fn new(kind: &str, body: Value) -> Packet {
        Packet { kind: kind.to_string(), body: body.as_object().cloned().unwrap_or_default(), payload_size: None, transfer_port: None }
    }

    pub fn line(&self, now_ms: i64) -> String {
        let mut out = json!({ "id": now_ms, "type": self.kind, "body": self.body });
        if let Some(size) = self.payload_size {
            out["payloadSize"] = json!(size);
            out["payloadTransferInfo"] = json!({ "port": self.transfer_port.unwrap_or(0) });
        }
        format!("{out}\n")
    }

    pub fn parse(line: &str) -> Option<Packet> {
        let v: Value = serde_json::from_str(line.trim()).ok()?;
        let kind = v["type"].as_str().filter(|k| !k.is_empty())?.to_string();
        let port = v["payloadTransferInfo"]["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0);
        let size = v["payloadSize"].as_i64();
        Some(Packet {
            kind,
            body: v["body"].as_object().cloned().unwrap_or_default(),
            payload_size: if port.is_some() { Some(size.unwrap_or(-1)) } else { None },
            transfer_port: port,
        })
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        self.body.get(key).and_then(Value::as_str)
    }

    pub fn bool(&self, key: &str) -> bool {
        self.body.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        let v = self.body.get(key)?;
        v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).or_else(|| v.as_str()?.parse().ok())
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub version: i64,
    pub tcp_port: Option<u16>,
    pub incoming: Vec<String>,
    pub outgoing: Vec<String>,
    pub target: Option<String>,
}

impl Identity {
    pub fn of(p: &Packet) -> Option<Identity> {
        if p.kind != IDENTITY {
            return None;
        }
        let id = p.str("deviceId")?.to_string();
        if !valid_id(&id) {
            return None;
        }
        let list = |key: &str| p.body.get(key).and_then(Value::as_array).map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        Some(Identity {
            id,
            name: clean_name(p.str("deviceName").unwrap_or("")),
            kind: match p.str("deviceType").unwrap_or("") {
                "smartphone" | "phone" => "phone".into(),
                other => other.to_string(),
            },
            version: p.int("protocolVersion").unwrap_or(0),
            tcp_port: p.int("tcpPort").and_then(|n| u16::try_from(n).ok()),
            incoming: list("incomingCapabilities"),
            outgoing: list("outgoingCapabilities"),
            target: p.str("targetDeviceId").map(str::to_string),
        })
    }

    /// Always carries every field: older apps need them even in broadcasts.
    pub fn packet(&self, tcp_port: Option<u16>, target: Option<(&str, i64)>) -> Packet {
        let mut body = json!({
            "deviceId": self.id,
            "deviceName": self.name,
            "deviceType": self.kind,
            "protocolVersion": self.version,
            "incomingCapabilities": self.incoming,
            "outgoingCapabilities": self.outgoing,
        });
        if let Some(port) = tcp_port {
            body["tcpPort"] = json!(port);
        }
        if let Some((id, version)) = target {
            body["targetDeviceId"] = json!(id);
            body["targetProtocolVersion"] = json!(version);
        }
        Packet::new(IDENTITY, body)
    }
}

pub fn valid_id(id: &str) -> bool {
    (32..=38).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn clean_name(name: &str) -> String {
    name.chars().filter(|c| !"\"',;:.!?()[]<>".contains(*c)).take(32).collect::<String>().trim().to_string()
}

pub fn new_id(random: [u8; 16]) -> String {
    let mut b = random;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}_{}_{}_{}_{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

pub fn capabilities(notifications: bool, clipboard: bool, files: bool, battery: bool) -> (Vec<String>, Vec<String>) {
    let mut incoming = vec![PING];
    let mut outgoing = vec![PING, FIND_MY_PHONE];
    if notifications {
        incoming.push(NOTIFICATION);
        outgoing.push(NOTIFICATION_REQUEST);
    }
    if clipboard {
        incoming.extend([CLIPBOARD, CLIPBOARD_CONNECT]);
        outgoing.extend([CLIPBOARD, CLIPBOARD_CONNECT]);
    }
    if files {
        incoming.push(SHARE);
        outgoing.push(SHARE);
    }
    if battery {
        incoming.push(BATTERY);
        outgoing.push(BATTERY_REQUEST);
    }
    let own = |l: Vec<&str>| l.into_iter().map(str::to_string).collect();
    (own(incoming), own(outgoing))
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Notification {
    pub id: String,
    pub app: String,
    pub title: String,
    pub text: String,
    pub dismissable: bool,
    pub silent: bool,
    pub icon_hash: Option<String>,
}

pub enum Noted {
    Posted(Notification),
    Cancelled(String),
    Nothing,
}

pub fn notification(p: &Packet) -> Noted {
    let id = p.str("id").unwrap_or("").to_string();
    if p.bool("isCancel") {
        return Noted::Cancelled(id);
    }
    if p.bool("request") || id.is_empty() {
        return Noted::Nothing;
    }
    let (title, text, ticker) = (p.str("title").unwrap_or(""), p.str("text").unwrap_or(""), p.str("ticker").unwrap_or(""));
    let app = p.str("appName").unwrap_or("").to_string();
    // Old apps send only `ticker`, "Title: text".
    let (title, text) = if title.is_empty() && text.is_empty() {
        match ticker.split_once(": ") {
            Some((t, x)) => (t.to_string(), x.to_string()),
            None => (ticker.to_string(), String::new()),
        }
    } else {
        (title.to_string(), text.to_string())
    };
    if title.is_empty() && text.is_empty() {
        return Noted::Nothing;
    }
    Noted::Posted(Notification {
        id,
        app: if app.is_empty() { "Phone".into() } else { app },
        title,
        text,
        dismissable: p.body.get("isClearable").and_then(Value::as_bool).unwrap_or(true),
        silent: p.bool("silent"),
        icon_hash: p.str("payloadHash").filter(|h| !h.is_empty() && p.transfer_port.is_some()).map(str::to_string),
    })
}

/// Basename only, no control chars or leading dots, max 200 chars.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let base: String = base.chars().filter(|c| !c.is_control()).collect();
    let base = base.trim_start_matches('.');
    if base.is_empty() { "File from Phone".into() } else { base.chars().take(200).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_goes_and_comes_back() {
        let mut p = Packet::new(SHARE, json!({ "filename": "a.jpg" }));
        p.payload_size = Some(1234);
        p.transfer_port = Some(1739);
        let line = p.line(42);
        assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], 42);
        assert_eq!(v["type"], SHARE);
        assert_eq!(v["payloadSize"], 1234);
        assert_eq!(v["payloadTransferInfo"]["port"], 1739);
        assert_eq!(Packet::parse(&line), Some(p));
        assert_eq!(Packet::parse("{\"type\":\"\"}"), None);
        assert_eq!(Packet::parse("nonsense"), None);
    }

    #[test]
    fn identities() {
        let me = Identity { id: new_id([7; 16]), name: "Ada's Laptop".into(), kind: "laptop".into(), version: VERSION, ..Default::default() };
        assert!(valid_id(&me.id), "{}", me.id);
        assert_eq!(me.id.len(), 36);
        let p = me.packet(Some(1716), Some(("phone_id_00000000000000000000000000", 8)));
        let back = Identity::of(&Packet::parse(&p.line(1)).unwrap()).unwrap();
        assert_eq!(back.id, me.id);
        assert_eq!(back.name, "Adas Laptop");
        assert_eq!(back.tcp_port, Some(1716));
        assert_eq!(back.target.as_deref(), Some("phone_id_00000000000000000000000000"));
        let android = r#"{"id":1765000000000,"type":"kdeconnect.identity","body":{"deviceId":"7a1e6b4e_5c0b_4b33_a4f8_63a7b3a7e9a1","deviceName":"Pixel 9","protocolVersion":8,"deviceType":"phone","incomingCapabilities":["kdeconnect.ping"],"outgoingCapabilities":["kdeconnect.notification","kdeconnect.battery"],"tcpPort":1716}}"#;
        let phone = Identity::of(&Packet::parse(android).unwrap()).unwrap();
        assert_eq!((phone.name.as_str(), phone.kind.as_str(), phone.version), ("Pixel 9", "phone", 8));
        assert_eq!(phone.outgoing, vec!["kdeconnect.notification", "kdeconnect.battery"]);
        assert!(Identity::of(&Packet::new(IDENTITY, json!({ "deviceId": "../../x" }))).is_none());
    }

    #[test]
    fn notifications_as_phones_send_them() {
        let p = Packet::parse(r#"{"id":1,"type":"kdeconnect.notification","body":{"id":"0|com.whatsapp|1|null|10123","appName":"WhatsApp","title":"Grace","text":"Lunch?","isClearable":true,"ticker":"Grace: Lunch?","silent":false,"payloadHash":"abc"},"payloadSize":900,"payloadTransferInfo":{"port":1740}}"#).unwrap();
        let Noted::Posted(n) = notification(&p) else { panic!() };
        assert_eq!((n.app.as_str(), n.title.as_str(), n.text.as_str(), n.dismissable), ("WhatsApp", "Grace", "Lunch?", true));
        assert_eq!(n.icon_hash.as_deref(), Some("abc"));
        let gone = Packet::new(NOTIFICATION, json!({ "id": "0|com.whatsapp|1|null|10123", "isCancel": true }));
        assert!(matches!(notification(&gone), Noted::Cancelled(id) if id == "0|com.whatsapp|1|null|10123"));
        let old = Packet::new(NOTIFICATION, json!({ "id": "x", "ticker": "Mail: 3 new" }));
        let Noted::Posted(n) = notification(&old) else { panic!() };
        assert_eq!((n.app.as_str(), n.title.as_str(), n.text.as_str()), ("Phone", "Mail", "3 new"));
    }

    #[test]
    fn file_names_stay_in_downloads() {
        assert_eq!(safe_file_name("../../.bashrc"), "bashrc");
        assert_eq!(safe_file_name("IMG_0001.jpg"), "IMG_0001.jpg");
        assert_eq!(safe_file_name("a\\b\\c.txt"), "c.txt");
        assert_eq!(safe_file_name(""), "File from Phone");
    }

    #[test]
    fn what_is_said_follows_the_switches() {
        let (i, o) = capabilities(true, false, true, false);
        assert!(i.contains(&NOTIFICATION.to_string()) && i.contains(&SHARE.to_string()));
        assert!(!i.contains(&CLIPBOARD.to_string()) && !i.contains(&BATTERY.to_string()));
        assert!(o.contains(&FIND_MY_PHONE.to_string()));
    }
}
