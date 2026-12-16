//! BlueZ over the system bus for AirPods: listing, discovery, pairing, rename and remove.
//! BlueZ allows all of these for the active session user.

use std::collections::HashMap;
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

pub const BLUEZ: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";
const ADAPTER: &str = "org.bluez.Adapter1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub type Props = HashMap<String, OwnedValue>;
type Managed = HashMap<OwnedObjectPath, HashMap<String, Props>>;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Known {
    pub path: String,
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    /// From the Device ID (`Modalias`).
    pub model: Option<u16>,
    pub aap: bool,
    /// Heard during the current discovery.
    pub seen: bool,
}

fn inner<'a, 'b>(v: &'a Value<'b>) -> &'a Value<'b> {
    match v {
        Value::Value(boxed) => inner(boxed),
        v => v,
    }
}

pub fn text(v: &Value) -> Option<String> {
    match inner(v) {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

pub fn flag(v: &Value) -> Option<bool> {
    match inner(v) {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

pub fn strength(v: &Value) -> Option<i16> {
    match inner(v) {
        Value::I16(n) => Some(*n),
        _ => None,
    }
}

fn texts(v: &Value) -> Vec<String> {
    match inner(v) {
        Value::Array(a) => a.inner().iter().filter_map(text).collect(),
        _ => Vec::new(),
    }
}

fn bytes(v: &Value) -> Option<Vec<u8>> {
    match inner(v) {
        Value::Array(a) => a.inner().iter().map(|b| if let Value::U8(b) = inner(b) { Some(*b) } else { None }).collect(),
        _ => None,
    }
}

pub fn apple_data(v: &Value) -> Option<Vec<u8>> {
    match inner(v) {
        Value::Dict(d) => d.iter().find(|(k, _)| matches!(inner(k), Value::U16(0x004c))).and_then(|(_, v)| bytes(v)),
        _ => None,
    }
}

/// Apple headphones on a public BR/EDR address, not a random advertising one.
pub fn known_of(path: &str, props: &Props) -> Option<Known> {
    let get = |key: &str| props.get(key).map(|v| &**v);
    let name = get("Alias").and_then(text).or_else(|| get("Name").and_then(text)).unwrap_or_default();
    let model = get("Modalias").and_then(text).and_then(|m| crate::pods::model_of_modalias(&m));
    let aap = get("UUIDs").map(texts).unwrap_or_default().iter().any(|u| u.eq_ignore_ascii_case(crate::pods::AAP_UUID));
    let public = get("AddressType").and_then(text).is_none_or(|t| t == "public");
    let headphones = get("Icon").and_then(text).is_none_or(|i| i.starts_with("audio"));
    let named = name.contains("AirPods");
    // "… - Find My" is an advertisement, but BlueZ may name the paired device that way.
    let find_my = name.ends_with("Find My");
    if !public || !headphones || (find_my && model.is_none() && !aap) || !(model.is_some() || aap || named) {
        return None;
    }
    let name = name.strip_suffix("Find My").map_or(name.as_str(), |n| n.trim_end().trim_end_matches(['-', '–']).trim_end()).to_string();
    Some(Known {
        path: path.to_string(),
        address: get("Address").and_then(text)?,
        name,
        paired: get("Paired").and_then(flag).unwrap_or(false),
        connected: get("Connected").and_then(flag).unwrap_or(false),
        model,
        aap,
        seen: get("RSSI").and_then(strength).is_some(),
    })
}

pub fn bus(wait: Duration) -> zbus::Result<Connection> {
    zbus::blocking::connection::Builder::system()?.method_timeout(wait).build()
}

pub fn devices(conn: &Connection) -> zbus::Result<(Option<String>, Vec<Known>)> {
    let reply = conn.call_method(Some(BLUEZ), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())?;
    let all: Managed = reply.body().deserialize()?;
    let mut adapter = None;
    let mut found = Vec::new();
    for (path, interfaces) in &all {
        if interfaces.contains_key(ADAPTER) && adapter.as_ref().is_none_or(|a: &String| path.as_str() < a.as_str()) {
            adapter = Some(path.to_string());
        }
        if let Some(known) = interfaces.get(DEVICE).and_then(|p| known_of(path.as_str(), p)) {
            found.push(known);
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((adapter, found))
}

/// Reports every advertisement, not only new devices.
pub fn look(conn: &Connection, adapter: &str) -> zbus::Result<()> {
    let mut filter: HashMap<&str, Value> = HashMap::new();
    filter.insert("Transport", Value::from("auto"));
    filter.insert("DuplicateData", Value::from(true));
    conn.call_method(Some(BLUEZ), adapter, Some(ADAPTER), "SetDiscoveryFilter", &(filter,))?;
    match conn.call_method(Some(BLUEZ), adapter, Some(ADAPTER), "StartDiscovery", &()) {
        Err(zbus::Error::MethodError(name, _, _)) if name.as_str() == "org.bluez.Error.InProgress" => Ok(()),
        other => other.map(|_| ()),
    }
}

/// Other clients' discovery continues.
pub fn stop_looking(conn: &Connection, adapter: &str) {
    let _ = conn.call_method(Some(BLUEZ), adapter, Some(ADAPTER), "StopDiscovery", &());
}

fn said(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, why, _) => why.unwrap_or_else(|| name.to_string()),
        e => e.to_string(),
    }
}

/// Trusts so it reconnects on its own; 60 s timeout since pairing waits for the user.
pub fn pair(path: &str) -> Result<(), String> {
    let conn = bus(Duration::from_secs(60)).map_err(said)?;
    match conn.call_method(Some(BLUEZ), path, Some(DEVICE), "Pair", &()) {
        Err(zbus::Error::MethodError(name, _, _)) if name.as_str() == "org.bluez.Error.AlreadyExists" => {}
        other => {
            other.map_err(said)?;
        }
    }
    conn.call_method(Some(BLUEZ), path, Some(PROPERTIES), "Set", &(DEVICE, "Trusted", Value::from(true))).map_err(said)?;
    connect(&conn, path)
}

pub fn connect(conn: &Connection, path: &str) -> Result<(), String> {
    conn.call_method(Some(BLUEZ), path, Some(DEVICE), "Connect", &()).map(|_| ()).map_err(said)
}

pub fn rename(conn: &Connection, path: &str, name: &str) -> Result<(), String> {
    conn.call_method(Some(BLUEZ), path, Some(PROPERTIES), "Set", &(DEVICE, "Alias", Value::from(name))).map(|_| ()).map_err(said)
}

pub fn forget(conn: &Connection, adapter: &str, path: &str) -> Result<(), String> {
    let device = zbus::zvariant::ObjectPath::try_from(path).map_err(|e| e.to_string())?;
    conn.call_method(Some(BLUEZ), adapter, Some(ADAPTER), "RemoveDevice", &(device,)).map(|_| ()).map_err(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(v: Value<'static>) -> OwnedValue {
        v.try_into_owned().unwrap()
    }

    fn airpods() -> Props {
        let mut p = Props::new();
        p.insert("Address".into(), owned(Value::from("AA:BB:CC:DD:EE:FF")));
        p.insert("AddressType".into(), owned(Value::from("public")));
        p.insert("Alias".into(), owned(Value::from("Ada's AirPods Pro")));
        p.insert("Icon".into(), owned(Value::from("audio-headphones")));
        p.insert("Modalias".into(), owned(Value::from("bluetooth:v004Cp2014d0E15")));
        p.insert("Paired".into(), OwnedValue::from(true));
        p.insert("Connected".into(), OwnedValue::from(false));
        p.insert("UUIDs".into(), owned(Value::from(vec!["0000110b-0000-1000-8000-00805f9b34fb", "74ec2172-0bad-4d01-8f77-997b2be0722a"])));
        p
    }

    #[test]
    fn apples_headphones_among_what_bluez_knows() {
        let k = known_of("/org/bluez/hci0/dev_AA", &airpods()).unwrap();
        assert_eq!((k.address.as_str(), k.name.as_str(), k.model, k.aap, k.paired, k.connected), ("AA:BB:CC:DD:EE:FF", "Ada's AirPods Pro", Some(0x2014), true, true, false));
        let mut mouse = airpods();
        mouse.insert("Icon".into(), owned(Value::from("input-mouse")));
        assert!(known_of("/m", &mouse).is_none());
        let mut ad = airpods();
        ad.insert("AddressType".into(), owned(Value::from("random")));
        assert!(known_of("/a", &ad).is_none());
        let mut other = Props::new();
        other.insert("Address".into(), owned(Value::from("11:22:33:44:55:66")));
        other.insert("Name".into(), owned(Value::from("WH-1000XM5")));
        other.insert("Icon".into(), owned(Value::from("audio-headset")));
        assert!(known_of("/o", &other).is_none());
        // In pairing mode, before the Device ID is known: matched by name.
        other.insert("Name".into(), owned(Value::from("AirPods Pro")));
        assert_eq!(known_of("/o", &other).map(|k| (k.model, k.paired)), Some((None, false)));
        other.insert("Name".into(), owned(Value::from("AirPods Pro - Find My")));
        assert!(known_of("/o", &other).is_none());
        let mut paired = airpods();
        paired.insert("Alias".into(), owned(Value::from("AirPods Pro - Find My")));
        assert_eq!(known_of("/p", &paired).map(|k| (k.name, k.model)), Some(("AirPods Pro".to_string(), Some(0x2014))));
    }

    #[test]
    fn apples_part_of_what_its_maker_says() {
        let mut data: HashMap<u16, Value> = HashMap::new();
        data.insert(0x0006, Value::from(vec![1u8, 2]));
        data.insert(0x004c, Value::from(vec![0x07u8, 0x19, 0x01]));
        let v = Value::from(data);
        assert_eq!(apple_data(&v), Some(vec![0x07, 0x19, 0x01]));
        let mut theirs: HashMap<u16, Value> = HashMap::new();
        theirs.insert(0x0006, Value::from(vec![1u8]));
        assert_eq!(apple_data(&Value::from(theirs)), None);
        assert_eq!(strength(&Value::from(-52i16)), Some(-52));
        assert_eq!(flag(&Value::Value(Box::new(Value::from(true)))), Some(true));
    }
}
