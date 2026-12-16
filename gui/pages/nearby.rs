//! Bluetooth's Nearby list: named devices listed, unnamed ones (rotating addresses) only
//! counted. AirPods are recognised by Apple's proximity pairing message (`pod_ads`), not
//! their advertised name, and get one row for the nearest pair.

use std::collections::HashMap;

use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::pod_ads::{self, Ad};

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Seen {
    pub address: String,
    /// BlueZ's alias: the address with dashes if there's no name.
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub rssi: Option<i16>,
    /// BlueZ's audio icon, or an A2DP or headset service.
    pub audio: bool,
    pub ad: Option<Ad>,
    /// Read count at which its RSSI or advertisement last changed; higher means more recent.
    pub heard: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Pods {
    pub ad: Ad,
    pub rssi: Option<i16>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Listed {
    /// Empty, or the single nearest pair.
    pub airpods: Vec<Pods>,
    pub named: Vec<Seen>,
    pub unnamed: usize,
}

/// BlueZ's alias is the address when there's no name.
pub fn has_name(s: &Seen) -> bool {
    let name = s.name.trim();
    !name.is_empty() && !name.replace('-', ":").eq_ignore_ascii_case(&s.address) && !name.replace(['-', ':'], "").eq_ignore_ascii_case(&s.address.replace(':', ""))
}

/// Drops the " - Find My" suffix AirPods advertise.
pub fn shown_name(name: &str) -> String {
    name.trim().trim_end_matches(" - Find My").trim().to_string()
}

/// dBm: a case opened next to the computer, not one across the room.
const NEAR: i16 = -70;

/// Known model, or an unknown one reporting any battery level.
fn worth_a_row(ad: &Ad) -> bool {
    crate::pods::known(ad.model) || ad.left.or(ad.right).or(ad.case).is_some()
}

/// AirPods of a model in `paired_models` are left out; one pair advertises from several
/// addresses, so only the nearest is listed (ties: most recently heard).
pub fn arrange(all: Vec<Seen>, paired_models: &[u16]) -> Listed {
    let mut listed = Listed::default();
    let mut named = Vec::new();
    let mut nearest: Option<(Pods, u64)> = None;
    // BlueZ keeps stale devices with no RSSI.
    for s in all.into_iter().filter(|s| !s.paired && s.rssi.is_some()) {
        if let Some(ad) = s.ad {
            if !paired_models.contains(&ad.model) && s.rssi.is_some_and(|r| r >= NEAR) && worth_a_row(&ad) {
                let nearer = nearest.as_ref().is_none_or(|(p, heard)| (s.rssi, s.heard) > (p.rssi, *heard));
                if nearer {
                    nearest = Some((Pods { ad, rssi: s.rssi }, s.heard));
                }
            }
            continue;
        }
        if has_name(&s) {
            named.push(Seen { name: shown_name(&s.name), ..s });
        } else {
            listed.unnamed += 1;
        }
    }
    // Drop an "-LE" duplicate when the plain-named device is also listed.
    let names: Vec<String> = named.iter().map(|s| s.name.clone()).collect();
    named.retain(|s| s.name.strip_suffix("-LE").or_else(|| s.name.strip_suffix(" LE")).is_none_or(|plain| !names.iter().any(|n| n == plain)));
    named.sort_by(|a, b| b.audio.cmp(&a.audio).then(b.rssi.unwrap_or(i16::MIN).cmp(&a.rssi.unwrap_or(i16::MIN))).then(a.name.cmp(&b.name)));
    listed.named = named;
    listed.airpods = nearest.map(|(p, _)| p).into_iter().collect();
    listed
}

/// A2DP sink, headset, hands-free.
const AUDIO: [&str; 3] = ["0000110b-0000-1000-8000-00805f9b34fb", "00001108-0000-1000-8000-00805f9b34fb", "0000111e-0000-1000-8000-00805f9b34fb"];

fn inner<'a, 'b>(v: &'a Value<'b>) -> &'a Value<'b> {
    match v {
        Value::Value(boxed) => inner(boxed),
        v => v,
    }
}

/// Company 0x004C.
fn apple_data(v: &Value) -> Option<Vec<u8>> {
    let Value::Dict(d) = inner(v) else { return None };
    let (_, data) = d.iter().find(|(k, _)| matches!(inner(k), Value::U16(0x004c)))?;
    match inner(data) {
        Value::Array(a) => a.inner().iter().map(|b| if let Value::U8(b) = inner(b) { Some(*b) } else { None }).collect(),
        _ => None,
    }
}

fn seen_of(props: &HashMap<String, OwnedValue>) -> Option<Seen> {
    let get = |key: &str| props.get(key).map(|v| inner(v));
    let text = |key: &str| match get(key) {
        Some(Value::Str(s)) => Some(s.to_string()),
        _ => None,
    };
    let flag = |key: &str| matches!(get(key), Some(Value::Bool(true)));
    let uuids: Vec<String> = match get("UUIDs") {
        Some(Value::Array(a)) => a.inner().iter().filter_map(|u| if let Value::Str(s) = inner(u) { Some(s.to_lowercase()) } else { None }).collect(),
        _ => Vec::new(),
    };
    Some(Seen {
        address: text("Address")?,
        name: text("Alias").or_else(|| text("Name")).unwrap_or_default(),
        paired: flag("Paired"),
        connected: flag("Connected"),
        rssi: match get("RSSI") {
            Some(Value::I16(n)) => Some(*n),
            _ => None,
        },
        audio: text("Icon").is_some_and(|i| i.starts_with("audio")) || uuids.iter().any(|u| AUDIO.contains(&u.as_str())),
        ad: props.get("ManufacturerData").and_then(|v| apple_data(v)).as_deref().and_then(pod_ads::parse),
        heard: 0,
    })
}

/// BlueZ doesn't report when it last heard a device, so changes are stamped here.
static HEARD: std::sync::Mutex<(u64, Vec<(String, Option<i16>, Option<Ad>, u64)>)> = std::sync::Mutex::new((0, Vec::new()));

fn stamped(all: Vec<Seen>) -> Vec<Seen> {
    let Ok(mut heard) = HEARD.lock() else { return all };
    heard.0 += 1;
    let now = heard.0;
    let mut kept = Vec::with_capacity(all.len());
    let all = all
        .into_iter()
        .map(|s| {
            let at = heard.1.iter().find(|(a, rssi, ad, _)| *a == s.address && *rssi == s.rssi && *ad == s.ad).map_or(now, |(_, _, _, at)| *at);
            kept.push((s.address.clone(), s.rssi, s.ad, at));
            Seen { heard: at, ..s }
        })
        .collect();
    heard.1 = kept;
    all
}

/// Empty if BlueZ can't be reached.
pub fn read() -> Vec<Seen> {
    let ask = || -> zbus::Result<Vec<Seen>> {
        let conn = zbus::blocking::connection::Builder::system()?.method_timeout(std::time::Duration::from_secs(3)).build()?;
        let reply = conn.call_method(Some("org.bluez"), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())?;
        let all: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> = reply.body().deserialize()?;
        Ok(all.values().filter_map(|i| i.get("org.bluez.Device1")).filter_map(seen_of).collect())
    };
    stamped(ask().unwrap_or_default())
}

/// BR/EDR and LE: AirPods in pairing mode show up over classic.
pub fn look(secs: u64) {
    let run = || -> zbus::Result<()> {
        let conn = zbus::blocking::connection::Builder::system()?.method_timeout(std::time::Duration::from_secs(5)).build()?;
        let reply = conn.call_method(Some("org.bluez"), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())?;
        let all: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> = reply.body().deserialize()?;
        let Some(adapter) = all.iter().filter(|(_, i)| i.contains_key("org.bluez.Adapter1")).map(|(p, _)| p.to_string()).min() else { return Ok(()) };
        let mut filter: HashMap<&str, Value> = HashMap::new();
        filter.insert("Transport", Value::from("auto"));
        conn.call_method(Some("org.bluez"), adapter.as_str(), Some("org.bluez.Adapter1"), "SetDiscoveryFilter", &(filter,))?;
        conn.call_method(Some("org.bluez"), adapter.as_str(), Some("org.bluez.Adapter1"), "StartDiscovery", &())?;
        std::thread::sleep(std::time::Duration::from_secs(secs));
        // Stops only our discovery session; other clients' scans continue.
        let _ = conn.call_method(Some("org.bluez"), adapter.as_str(), Some("org.bluez.Adapter1"), "StopDiscovery", &());
        Ok(())
    };
    let _ = run();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(address: &str, name: &str, rssi: Option<i16>, audio: bool) -> Seen {
        Seen { address: address.into(), name: name.into(), rssi, audio, ..Seen::default() }
    }

    fn pods_ad() -> Ad {
        pod_ads::parse(&[0x07, 0x19, 0x07, 0x14, 0x20, 0x35, 0xe4, 0xe4, 0x2f, 0x71, 0xbf, 0x96, 0x26, 0x88, 0x4b, 0x99, 0xce, 0xd9, 0x1f, 0xfd, 0x64, 0xdd, 0x7a, 0x95, 0x53, 0x3e, 0x61]).unwrap()
    }

    #[test]
    fn what_has_no_name_isnt_listed() {
        assert!(!has_name(&seen("4A:BC:DE:00:00:51", "4A-BC-DE-00-00-51", None, false)));
        assert!(!has_name(&seen("4A:BC:DE:00:00:51", "", None, false)));
        assert!(!has_name(&seen("4A:BC:DE:00:00:51", "4a:bc:de:00:00:51", None, false)));
        assert!(has_name(&seen("12:34:56:78:9A:BC", "OnePlus 6T", None, false)));
        assert_eq!(shown_name("AirPods Pro - Find My"), "AirPods Pro");
        let listed = arrange(vec![seen("4A:BC:DE:00:00:51", "4A-BC-DE-00-00-51", Some(-50), false), seen("58:D1:00:00:00:01", "58-D1-00-00-00-01", Some(-70), false), seen("11:22:33:44:55:66", "OnePlus 6T", Some(-80), false)], &[]);
        assert_eq!(listed.unnamed, 2);
        assert_eq!(listed.named.len(), 1);
    }

    #[test]
    fn airpods_once_each_however_many_addresses() {
        let one = Seen { ad: Some(pods_ad()), ..seen("12:34:56:78:9A:BC", "AirPods Pro - Find My", Some(-70), false) };
        let two = Seen { ad: Some(pods_ad()), ..seen("5E:E6:00:00:00:02", "5E-E6-00-00-00-02", Some(-48), false) };
        let listed = arrange(vec![one, two, seen("11:22:33:44:55:66", "OnePlus 6T", Some(-60), false)], &[]);
        assert_eq!(listed.airpods.len(), 1);
        assert_eq!((listed.airpods[0].ad.model, listed.airpods[0].rssi), (0x2014, Some(-48)));
        assert_eq!((listed.named.len(), listed.unnamed), (1, 0));
        let paired = arrange(vec![Seen { ad: Some(pods_ad()), ..seen("12:34:56:78:9A:BC", "AirPods Pro - Find My", Some(-70), false) }], &[0x2014]);
        assert!(paired.airpods.is_empty());
    }

    /// Type and length, `body`, then 16 encrypted bytes.
    fn ad_of(body: &[u8]) -> Vec<u8> {
        let mut all = vec![0x07, 0x19];
        all.extend_from_slice(body);
        all.extend_from_slice(&[0u8; 16]);
        all
    }

    #[test]
    fn one_pair_of_airpods_the_nearest() {
        // Real capture of one Pro 2 pair from four addresses.
        let pro2_80 = pod_ads::parse(&ad_of(&[0x01, 0x14, 0x20, 0x2b, 0x88, 0x0f, 0x09, 0x00, 0x00]));
        let pro2_100 = pod_ads::parse(&ad_of(&[0x01, 0x14, 0x20, 0x2b, 0xaa, 0x0f, 0x09, 0x00, 0x00]));
        let mut offer = vec![0x07, 0x11, 0x01, 0x80, 0x00, 0x08, 0x00, 0x00];
        offer.extend_from_slice(&[0u8; 11]);
        let cut = [0x07, 0x19, 0x01, 0x06, 0x20, 0x2b, 0xf6, 0x0f, 0x09];
        assert!(pro2_80.is_some() && pro2_100.is_some());
        assert_eq!((pod_ads::parse(&offer), pod_ads::parse(&cut)), (None, None));
        let heard = |address: &str, ad, rssi, heard| Seen { ad, heard, ..seen(address, "", Some(rssi), false) };
        let all = vec![heard("40:00:00:00:00:01", pro2_80, -55, 3), heard("40:00:00:00:00:02", pod_ads::parse(&offer), -50, 3), heard("40:00:00:00:00:03", pro2_100, -48, 2), heard("40:00:00:00:00:04", pod_ads::parse(&cut), -60, 3)];
        let listed = arrange(all, &[]);
        assert_eq!(listed.airpods.len(), 1);
        assert_eq!(listed.airpods[0].ad.left.map(|c| c.percent), Some(100));
        assert_eq!(listed.unnamed, 2);
        let tie = arrange(vec![heard("40:00:00:00:00:01", pro2_80, -50, 7), heard("40:00:00:00:00:03", pro2_100, -50, 4)], &[]);
        assert_eq!(tie.airpods[0].ad.left.map(|c| c.percent), Some(80));
        let pro = pod_ads::parse(&ad_of(&[0x01, 0x0e, 0x20, 0x2b, 0x77, 0x0f, 0x09, 0x00, 0x00]));
        let two = arrange(vec![heard("40:00:00:00:00:01", pro2_80, -66, 1), heard("40:00:00:00:00:05", pro, -52, 1)], &[]);
        assert_eq!(two.airpods.iter().map(|p| p.ad.model).collect::<Vec<_>>(), [0x200E]);
        assert!(arrange(vec![heard("40:00:00:00:00:01", pro2_80, -75, 1)], &[]).airpods.is_empty());
        let blank = pod_ads::parse(&ad_of(&[0x01, 0x99, 0x20, 0x2b, 0xff, 0x0f, 0x09, 0x00, 0x00]));
        assert!(blank.is_some());
        assert!(arrange(vec![heard("40:00:00:00:00:06", blank, -40, 1)], &[]).airpods.is_empty());
        let says = pod_ads::parse(&ad_of(&[0x01, 0x99, 0x20, 0x2b, 0xf6, 0x0f, 0x09, 0x00, 0x00]));
        assert_eq!(arrange(vec![heard("40:00:00:00:00:06", says, -40, 1)], &[]).airpods.len(), 1);
    }

    #[test]
    fn what_changes_is_heard_later() {
        let s = |rssi| seen("40:00:00:00:00:09", "", Some(rssi), false);
        let first = stamped(vec![s(-50)])[0].heard;
        assert_eq!(stamped(vec![s(-50)])[0].heard, first);
        assert!(stamped(vec![s(-45)])[0].heard > first);
    }

    #[test]
    fn sound_first_then_the_nearest_and_no_le_twins() {
        let listed = arrange(
            vec![
                seen("01:00:00:00:00:01", "Sa277ef2cad25a78cC", Some(-40), false),
                seen("01:00:00:00:00:02", "JBL Tune 770NC-LE", Some(-55), true),
                seen("01:00:00:00:00:03", "JBL Tune 770NC", Some(-60), true),
                seen("01:00:00:00:00:04", "OnePlus 6T", Some(-70), false),
                seen("01:00:00:00:00:05", "Living room", None, false),
                Seen { paired: true, ..seen("01:00:00:00:00:06", "MX Master 4 M", Some(-30), false) },
            ],
            &[],
        );
        let names: Vec<&str> = listed.named.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["JBL Tune 770NC", "Sa277ef2cad25a78cC", "OnePlus 6T"]);
        // "Living room" is only cached by BlueZ, so it's not listed.
        let alone = arrange(vec![seen("01:00:00:00:00:02", "JBL Tune 770NC-LE", Some(-55), true)], &[]);
        assert_eq!(alone.named.len(), 1);
    }
}
