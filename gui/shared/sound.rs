//! Audio helpers over PipeWire's CLI tools: balance, output names, mic level, alert sounds.
//! wpctl sets one level for all channels, so every volume change must call `keep` to reapply balance.

use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static BALANCE: AtomicU32 = AtomicU32::new(0);

pub const ALERTS: &[(&str, &str)] = &[("message", "Message"), ("bell", "Bell"), ("complete", "Done"), ("dialog-information", "Soft"), ("message-new-instant", "Chime"), ("dialog-warning", "Knock")];

/// Falls back to "message" for unknown names.
pub fn alert_sound(name: Option<&str>) -> std::path::PathBuf {
    theme_sound(name.filter(|n| ALERTS.iter().any(|a| a.0 == *n)).unwrap_or("message"))
}

pub fn theme_sound(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("/run/current-system/sw/share/sounds/freedesktop/stereo/{name}.oga"))
}

/// Clamped to -1..1.
pub fn want(balance: f32) {
    BALANCE.store(balance.clamp(-1., 1.).to_bits(), Ordering::Relaxed);
}

pub fn wanted() -> f32 {
    f32::from_bits(BALANCE.load(Ordering::Relaxed))
}

pub fn keep() {
    let balance = wanted();
    if balance.abs() > 0.005 {
        apply(balance);
    }
}

fn run(program: &str, args: &[&str]) -> String {
    crate::bounded::text(program, args, Duration::from_secs(3))
}

/// Runs pw-dump: call off the UI thread.
pub fn output_names() -> std::collections::HashMap<u32, String> {
    let dump: serde_json::Value = serde_json::from_str(&run("pw-dump", &["--no-colors"])).unwrap_or_default();
    names_in(&dump, computer_name().as_deref()).0
}

// Used by nami-desktop.
#[allow(dead_code)]
pub fn default_output_name() -> Option<String> {
    let dump: serde_json::Value = serde_json::from_str(&run("pw-dump", &["--no-colors"])).unwrap_or_default();
    let (names, default) = names_in(&dump, computer_name().as_deref());
    names.get(&default?).cloned()
}

pub fn names_in(dump: &serde_json::Value, computer: Option<&str>) -> (std::collections::HashMap<u32, String>, Option<u32>) {
    let objects = dump.as_array().map(Vec::as_slice).unwrap_or_default();
    let sinks: Vec<&serde_json::Value> = objects.iter().filter(|o| o["info"]["props"]["media.class"] == "Audio/Sink").collect();
    let mut names = std::collections::HashMap::new();
    let mut taken: Vec<String> = Vec::new();
    for sink in &sinks {
        let Some(id) = sink["id"].as_u64() else { continue };
        let props = &sink["info"]["props"];
        let device = props["device.id"].as_u64().or_else(|| props["device.id"].as_str().and_then(|d| d.parse().ok())).map(|d| object(dump, &d.to_string()));
        let name = output_name(props, device.filter(|d| !d.is_null()), computer);
        let same = taken.iter().filter(|t| **t == name).count();
        taken.push(name.clone());
        names.insert(id as u32, if same == 0 { name } else { format!("{name} {}", same + 1) });
    }
    let default_name = objects.iter().filter(|o| o["props"]["metadata.name"] == "default").flat_map(|o| o["metadata"].as_array().into_iter().flatten()).find(|m| m["key"] == "default.audio.sink").and_then(|m| m["value"]["name"].as_str());
    let default = default_name.and_then(|n| sinks.iter().find(|s| s["info"]["props"]["node.name"] == n)).and_then(|s| s["id"].as_u64()).map(|i| i as u32);
    (names, default)
}

pub fn output_name(node: &serde_json::Value, device: Option<&serde_json::Value>, computer: Option<&str>) -> String {
    let text = |v: &serde_json::Value, key: &str| v[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let dev = |key: &str| device.and_then(|d| text(&d["info"]["props"], key));
    let description = text(node, "node.description").or_else(|| dev("device.description")).unwrap_or_default();
    let node_name = text(node, "node.name").unwrap_or_default();
    let api = text(node, "device.api").or_else(|| dev("device.api")).unwrap_or_default();
    if api == "bluez5" || node_name.starts_with("bluez_output") {
        return dev("device.alias").or_else(|| dev("device.description")).unwrap_or(description);
    }
    if node_name == "auto_null" {
        return "No Output".into();
    }
    let card_device = text(node, "card.profile.device").or_else(|| node["card.profile.device"].as_u64().map(|d| d.to_string()));
    let route = device.and_then(|d| d["info"]["params"]["Route"].as_array()).into_iter().flatten().find(|r| card_device.as_deref().is_some_and(|c| r["device"].as_u64().map(|d| d.to_string()).as_deref() == Some(c)) && r["direction"] != "Input");
    let route_info = |key: &str| -> Option<String> {
        // `info` is flat: a count, then key, value, key, value...
        let info = route?["info"].as_array()?;
        info.iter().skip(1).collect::<Vec<_>>().chunks(2).find(|kv| kv.first().and_then(|k| k.as_str()) == Some(key)).and_then(|kv| kv.get(1)?.as_str().map(str::to_string))
    };
    let port = route_info("port.type").unwrap_or_default();
    let route_name = route.and_then(|r| r["name"].as_str()).unwrap_or_default().to_string();
    let profile = text(node, "device.profile.name").unwrap_or_default();
    let hdmi = |s: &str| s.contains("HDMI") || s.contains("DisplayPort") || s.contains("hdmi");
    if port == "hdmi" || port == "displayport" || hdmi(&profile) || hdmi(&route_name) || hdmi(&description) {
        let screen = description.rsplit_once('[').map(|(_, s)| s.trim_end_matches(']').trim().to_string()).filter(|s| !s.is_empty());
        let generic = |n: &str| hdmi(n) || n.contains("HDA") || n.contains("Generic") || n.contains("Audio");
        let nick = text(node, "node.nick").filter(|n| !generic(n));
        let port_name = if description.contains("DisplayPort") && !description.contains("HDMI /") || port == "displayport" { "DisplayPort" } else { "HDMI" };
        return screen.or(nick).unwrap_or_else(|| port_name.into());
    }
    let bus = text(node, "device.bus").or_else(|| dev("device.bus")).unwrap_or_default();
    let form = text(node, "device.form-factor").or_else(|| dev("device.form-factor")).unwrap_or_default();
    if bus == "usb" || bus == "firewire" {
        let own = dev("device.product.name").or_else(|| dev("device.description")).unwrap_or_else(|| tidy(&description));
        let generic = ["USB Audio", "USB Audio Device", "USB PnP Sound Device", "USB Sound Device", "Generic USB Audio"].iter().any(|g| own.eq_ignore_ascii_case(g));
        return match form.as_str() {
            "headset" | "headphone" | "handset" if generic => "USB Headphones".into(),
            "speaker" if generic => "USB Speakers".into(),
            _ => own,
        };
    }
    let built_in = api == "alsa" || bus == "pci" || bus == "platform" || form == "internal" || description.starts_with("Built-in");
    if !built_in {
        return tidy(&description);
    }
    let jack = port == "headphones" || port == "headset" || route_name.contains("headphones") || route_name.contains("headset");
    if jack {
        return "Headphones".into();
    }
    if port == "spdif" || route_name.contains("iec958") || route_name.contains("spdif") {
        return "Digital Output".into();
    }
    match computer {
        Some(c) => format!("{c} Speakers"),
        None => "Speakers".into(),
    }
}

fn tidy(name: &str) -> String {
    let mut n = name.trim();
    for tail in [" Analog Stereo", " Digital Stereo", " Analog Surround 5.1", " Analog Surround 7.1", " Analog Mono", " Stereo", " Pro"] {
        n = n.strip_suffix(tail).unwrap_or(n);
    }
    n.to_string()
}

/// Cached; `None` for desktops and unknown models.
pub fn computer_name() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let read = |f: &str| std::fs::read_to_string(format!("/sys/class/dmi/id/{f}")).unwrap_or_default().trim().to_string();
        computer_in(&read("sys_vendor"), &read("product_family"), &read("product_version"), &read("product_name"), read("chassis_type").parse().unwrap_or(0))
    })
    .clone()
}

pub fn computer_in(vendor: &str, family: &str, version: &str, product: &str, chassis: u32) -> Option<String> {
    // SMBIOS chassis types: portable, laptop, notebook, sub-notebook, tablet, convertible, detachable.
    if ![8, 9, 10, 14, 30, 31, 32].contains(&chassis) {
        return None;
    }
    let all = format!("{vendor} {family} {version} {product}");
    if all.contains("MacBookPro") || all.contains("MacBook Pro") {
        return Some("MacBook Pro".into());
    }
    if all.contains("MacBookAir") || all.contains("MacBook Air") {
        return Some("MacBook Air".into());
    }
    if all.contains("MacBook") {
        return Some("MacBook".into());
    }
    if vendor.starts_with("Framework") {
        return Some("Framework".into());
    }
    const LINES: &[&str] = &["ThinkPad", "IdeaPad", "Yoga", "XPS", "Latitude", "Inspiron", "Precision", "Surface", "ZenBook", "Zenbook", "VivoBook", "Vivobook", "ROG", "EliteBook", "ProBook", "Spectre", "Envy", "ENVY", "Pavilion", "Swift", "Aspire", "Galaxy Book", "Chromebook", "Blade", "Legion"];
    LINES.iter().find(|l| all.split(|c: char| !c.is_alphanumeric()).any(|w| w == **l) || (l.contains(' ') && all.contains(**l))).map(|l| match *l {
        "Zenbook" => "ZenBook".into(),
        "Vivobook" => "VivoBook".into(),
        "ENVY" => "Envy".into(),
        "Blade" => "Razer Blade".into(),
        l => l.to_string(),
    })
}

/// Cubed: wpctl's levels are the cube root of PipeWire's linear channel volumes.
pub fn channels(positions: &[String], level: f32, balance: f32) -> Vec<f32> {
    let (left, right) = (level * (1. - balance.max(0.)), level * (1. + balance.min(0.)));
    positions.iter().map(|p| {
        let side = if p.ends_with('L') || p == "MONO" { left } else if p.ends_with('R') { right } else { level.min(left.max(right)) };
        let side = if positions.len() == 1 { level } else { side };
        side.powi(3)
    }).collect()
}

fn property(said: &str, key: &str) -> Option<String> {
    said.lines().find_map(|l| l.trim_start_matches([' ', '*']).strip_prefix(&format!("{key} = ")).map(|v| v.trim().trim_matches('"').to_string()))
}

/// pw-dump also lists objects whose serial matches, so the first entry may be another object.
fn object<'a>(dump: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    static NONE: serde_json::Value = serde_json::Value::Null;
    dump.as_array().into_iter().flatten().find(|o| o["id"].as_u64().is_some_and(|i| i.to_string() == id)).unwrap_or(&NONE)
}

pub fn apply(balance: f32) -> bool {
    let said = run("wpctl", &["inspect", "@DEFAULT_AUDIO_SINK@"]);
    let Some(node) = said.lines().next().and_then(|l| l.strip_prefix("id ")).and_then(|l| l.split(',').next()).map(str::to_string) else { return false };
    let positions: Vec<String> = property(&said, "audio.position").unwrap_or_else(|| "FL, FR".into()).trim_matches(['[', ']', ' ']).split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    let level = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]).split_whitespace().nth(1).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.);
    let volumes = channels(&positions, level, balance).iter().map(|v| format!("{v:.6}")).collect::<Vec<_>>().join(", ");
    // ALSA card outputs store volumes on the device Route; others on the node's Props.
    if let (Some(device), Some(card)) = (property(&said, "device.id"), property(&said, "card.profile.device")) {
        let dump: serde_json::Value = serde_json::from_str(&run("pw-dump", &[&device])).unwrap_or_default();
        let route = object(&dump, &device)["info"]["params"]["Route"].as_array().into_iter().flatten().find(|r| r["device"].as_u64().map(|d| d.to_string()) == Some(card.clone())).and_then(|r| r["index"].as_u64());
        if let Some(index) = route {
            let pod = format!("{{ index: {index}, device: {card}, props: {{ channelVolumes: [ {volumes} ] }}, save: true }}");
            return crate::bounded::output(std::process::Command::new("pw-cli").args(["set-param", &device, "Route", &pod]), Duration::from_secs(3)).is_some_and(|o| o.status.success());
        }
    }
    let pod = format!("{{ channelVolumes: [ {volumes} ] }}");
    crate::bounded::output(std::process::Command::new("pw-cli").args(["set-param", &node, "Props", &pod]), Duration::from_secs(3)).is_some_and(|o| o.status.success())
}

/// The bar shows the microphone as in use meanwhile.
pub struct Listening {
    child: std::process::Child,
    pub level: std::sync::Arc<AtomicU32>,
}

impl Listening {
    pub fn start() -> Option<Listening> {
        let mut child = std::process::Command::new("pw-record")
            .args(["--raw", "--rate", "16000", "--channels", "1", "--format", "s16", "--latency", "50ms", "--media-role", "Communication", "-P", "{ application.name = \"Settings\" media.name = \"Input level\" node.description = \"Settings: input level\" }", "-"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let mut out = child.stdout.take()?;
        let level = std::sync::Arc::new(AtomicU32::new(0));
        let shown = level.clone();
        std::thread::spawn(move || {
            // 16 kHz mono s16.
            let mut chunk = [0u8; 1600];
            while out.read_exact(&mut chunk).is_ok() {
                let peak = chunk.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs()).max().unwrap_or(0);
                shown.store(loudness(peak), Ordering::Relaxed);
            }
            shown.store(0, Ordering::Relaxed);
        });
        Some(Listening { child, level })
    }

    pub fn now(&self) -> f32 {
        self.level.load(Ordering::Relaxed) as f32 / 1000.
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// For tests.
pub fn command(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some("--sound-level") {
        return false;
    }
    let Some(listening) = Listening::start() else {
        println!("level none");
        return true;
    };
    let mut loudest = 0;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(100));
        loudest = loudest.max(listening.level.load(Ordering::Relaxed));
    }
    println!("level {loudest}");
    true
}

/// Linear in dB from -60 dB (0) to 0 dBFS (1000).
pub fn loudness(peak: u16) -> u32 {
    if peak == 0 {
        return 0;
    }
    let db = 20. * (f32::from(peak) / 32768.).log10();
    (((db + 60.) / 60.).clamp(0., 1.) * 1000.).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_quietens_the_other_side() {
        let stereo = ["FL".to_string(), "FR".to_string()];
        assert_eq!(channels(&stereo, 0.5, 0.), vec![0.125, 0.125]);
        let right = channels(&stereo, 0.5, 0.5);
        assert!((right[0] - 0.25f32.powi(3)).abs() < 1e-6 && (right[1] - 0.125).abs() < 1e-6, "{right:?}");
        let left = channels(&stereo, 1., -1.);
        assert_eq!(left, vec![1., 0.]);
        assert_eq!(channels(&["MONO".to_string()], 0.5, 1.), vec![0.125]);
    }

    #[test]
    fn the_device_is_the_one_with_its_id() {
        let dump = serde_json::json!([
            { "id": 40, "type": "PipeWire:Interface:Metadata", "props": { "object.serial": 45 } },
            { "id": 45, "type": "PipeWire:Interface:Device", "info": { "params": { "Route": [{ "index": 1, "device": 3 }] } } },
        ]);
        assert_eq!(object(&dump, "45")["info"]["params"]["Route"][0]["index"], 1);
        assert!(object(&dump, "46").is_null());
        assert!(object(&serde_json::Value::Null, "45").is_null());
    }

    fn card(id: u64, routes: serde_json::Value) -> serde_json::Value {
        serde_json::json!({ "id": id, "type": "PipeWire:Interface:Device", "info": { "props": { "device.api": "alsa", "device.bus": "pci", "device.description": "Ryzen HD Audio Controller" }, "params": { "Route": routes } } })
    }

    fn sink(id: u64, props: serde_json::Value) -> serde_json::Value {
        let mut p = serde_json::json!({ "media.class": "Audio/Sink" });
        p.as_object_mut().unwrap().extend(props.as_object().unwrap().clone());
        serde_json::json!({ "id": id, "type": "PipeWire:Interface:Node", "info": { "props": p } })
    }

    #[test]
    fn outputs_are_named_as_a_person_calls_them() {
        let speaker = serde_json::json!([{ "index": 3, "device": 3, "direction": "Output", "name": "analog-output-speaker", "info": [2, "port.type", "speaker", "device.icon_name", "audio-speakers"] }]);
        let jack = serde_json::json!([{ "index": 4, "device": 3, "direction": "Output", "name": "analog-output-headphones", "info": [1, "port.type", "headphones"] }]);
        let analog = serde_json::json!({ "node.name": "alsa_output.pci-0000_64_00.6.analog-stereo", "node.description": "Built-in Audio Analog Stereo", "device.api": "alsa", "device.id": 46, "card.profile.device": "3" });
        let dump = serde_json::json!([card(46, speaker.clone()), sink(54, analog.clone())]);
        assert_eq!(names_in(&dump, None).0[&54], "Speakers");
        assert_eq!(names_in(&dump, Some("ThinkPad")).0[&54], "ThinkPad Speakers");
        let dump = serde_json::json!([card(46, jack), sink(54, analog.clone())]);
        assert_eq!(names_in(&dump, Some("ThinkPad")).0[&54], "Headphones");
        assert_eq!(output_name(&analog, None, None), "Speakers");
        let hdmi = serde_json::json!({ "node.name": "alsa_output.pci-0000_64_00.1.hdmi-stereo-extra1", "node.description": "Radeon High Definition Audio Controller Digital Stereo (HDMI 2) [DELL U2722DE]", "node.nick": "DELL U2722DE", "device.api": "alsa", "device.profile.name": "hdmi-stereo-extra1" });
        assert_eq!(output_name(&hdmi, None, None), "DELL U2722DE");
        let hdmi = serde_json::json!({ "node.name": "alsa_output.pci.hdmi-stereo", "node.description": "HDMI / DisplayPort 1 Output", "node.nick": "LG HDR 4K", "device.api": "alsa" });
        assert_eq!(output_name(&hdmi, None, None), "LG HDR 4K");
        let hdmi = serde_json::json!({ "node.name": "alsa_output.pci.hdmi-stereo", "node.description": "Built-in Audio Digital Stereo (HDMI)", "node.nick": "HDMI 0", "device.api": "alsa" });
        assert_eq!(output_name(&hdmi, None, None), "HDMI");
        let pods = serde_json::json!({ "node.name": "bluez_output.AA_BB_CC_DD_EE_FF.1", "node.description": "AirPods Pro", "device.api": "bluez5" });
        assert_eq!(output_name(&pods, None, None), "AirPods Pro");
        let usb = |d: &str, form: &str| serde_json::json!({ "node.name": "alsa_output.usb-x", "node.description": format!("{d} Analog Stereo"), "device.api": "alsa", "device.bus": "usb", "device.form-factor": form });
        assert_eq!(output_name(&usb("Jabra Evolve 65", "headset"), None, None), "Jabra Evolve 65");
        assert_eq!(output_name(&usb("USB Audio", "headset"), None, None), "USB Headphones");
        assert_eq!(output_name(&serde_json::json!({ "node.name": "auto_null", "node.description": "Dummy Output" }), None, None), "No Output");
        assert_eq!(output_name(&serde_json::json!({ "node.name": "effect_input.eq", "node.description": "Easy Effects Sink" }), None, None), "Easy Effects Sink");
    }

    #[test]
    fn two_alike_are_told_apart_and_the_default_is_found() {
        let hdmi = |id: u64, name: &str| sink(id, serde_json::json!({ "node.name": name, "node.description": "HDMI / DisplayPort Output", "device.api": "alsa" }));
        let meta = serde_json::json!({ "id": 30, "type": "PipeWire:Interface:Metadata", "props": { "metadata.name": "default" }, "metadata": [{ "subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON", "value": { "name": "b" } }] });
        let (names, default) = names_in(&serde_json::json!([hdmi(60, "a"), hdmi(61, "b"), meta]), None);
        assert_eq!((names[&60].as_str(), names[&61].as_str()), ("HDMI", "HDMI 2"));
        assert_eq!(default, Some(61));
    }

    #[test]
    fn a_laptop_is_named_by_its_line() {
        assert_eq!(computer_in("LENOVO", "ThinkPad X1 Carbon Gen 9", "ThinkPad X1 Carbon Gen 9", "20XW0055GE", 10).as_deref(), Some("ThinkPad"));
        assert_eq!(computer_in("Apple Inc.", "MacBook Pro", "1.0", "MacBookPro16,1", 9).as_deref(), Some("MacBook Pro"));
        assert_eq!(computer_in("Framework", "Laptop", "A6", "Laptop (13th Gen Intel Core)", 10).as_deref(), Some("Framework"));
        assert_eq!(computer_in("Dell Inc.", "XPS", "", "XPS 13 9310", 10).as_deref(), Some("XPS"));
        assert_eq!(computer_in("HP", "103C_5336AN HP EliteBook", "", "HP EliteBook 840 G8 Notebook PC", 10).as_deref(), Some("EliteBook"));
        assert_eq!(computer_in("AZW", "SER", "Default string", "SER", 35), None);
        assert_eq!(computer_in("QEMU", "", "pc-q35-9.0", "Standard PC (Q35 + ICH9, 2009)", 1), None);
        assert_eq!(computer_in("Some Vendor", "Laptop", "", "Model 15", 10), None);
    }

    #[test]
    fn loudness_is_on_a_scale_of_how_it_sounds() {
        assert_eq!(loudness(0), 0);
        assert_eq!(loudness(32767), 1000);
        assert!((480..=520).contains(&loudness(1036)), "{}", loudness(1036));
        assert_eq!(loudness(10), 0);
    }
}
