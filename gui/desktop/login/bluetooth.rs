//! Keyboard-only Bluetooth pairing for a mouse or keyboard at first start, via `bluetoothctl`.
//! Pairings are system-wide.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub mac: String,
    pub icon: String,
    pub paired: bool,
    pub connected: bool,
    pub name: String,
}

pub fn kind(icon: &str) -> (&'static str, &'static str, u8) {
    match icon {
        "input-mouse" => ("mouse", "Mouse", 0),
        "input-keyboard" => ("keyboard", "Keyboard", 0),
        "input-tablet" => ("pen", "Tablet", 0),
        "input-gaming" => ("gamepad", "Game controller", 1),
        i if i.starts_with("audio") => ("headphones", "Sound", 1),
        "phone" => ("phone", "Phone", 2),
        "computer" => ("computer", "Computer", 2),
        _ => ("bluetooth", "", 2),
    }
}

/// `bool`: no Bluetooth controller (a `none` line).
pub fn devices_of(text: &str) -> (Vec<Device>, bool) {
    let none = text.lines().any(|l| l == "none");
    let mut all: Vec<Device> = text
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.first() != Some(&"device") || f.len() < 6 || f[5].is_empty() {
                return None;
            }
            // A name that is just the MAC address doesn't count.
            let address_only = f[5].len() == 17 && f[5].split(['-', ':']).all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
            (!address_only).then(|| Device { mac: f[1].into(), icon: f[2].into(), paired: f[3] == "yes", connected: f[4] == "yes", name: f[5].into() })
        })
        .collect();
    all.sort_by(|a, b| kind(&a.icon).2.cmp(&kind(&b.icon).2).then(b.connected.cmp(&a.connected)).then(a.name.cmp(&b.name)));
    all.truncate(6);
    (all, none)
}

#[derive(Debug, PartialEq)]
pub enum Heard {
    Changed,
    Paired,
    Connected,
    Failed,
    Passkey(String),
    NoController,
}

pub struct Ctl {
    child: Child,
    stdin: ChildStdin,
    pub heard: mpsc::Receiver<String>,
}

impl Ctl {
    pub fn start() -> Option<Ctl> {
        let mut child = Command::new("bluetoothctl").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let mut stdin = child.stdin.take()?;
        let mut stdout = child.stdout.take()?;
        let (tell, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(n) = stdout.read(&mut buffer) {
                if n == 0 || tell.send(String::from_utf8_lossy(&buffer[..n]).into_owned()).is_err() {
                    return;
                }
            }
        });
        let _ = stdin.write_all(b"power on\nagent KeyboardDisplay\ndefault-agent\nscan on\n");
        Some(Ctl { child, stdin, heard })
    }

    pub fn say(&mut self, what: &str) {
        let _ = self.stdin.write_all(what.as_bytes());
        let _ = self.stdin.flush();
    }

    pub fn stop(mut self) {
        self.say("scan off\nquit\n");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = self.child.kill();
            let _ = self.child.wait();
        });
    }
}

/// Agent prompts end without a newline, so they're answered at once.
#[derive(Default)]
pub struct Listener {
    so_far: String,
}

impl Listener {
    pub fn hear(&mut self, chunk: &str, pairing: bool) -> (Vec<Heard>, Option<String>) {
        self.so_far.push_str(&clean(chunk));
        let mut heard = Vec::new();
        while let Some(end) = self.so_far.find('\n') {
            let line: String = self.so_far.drain(..=end).collect();
            heard.extend(line_of(&line, pairing));
        }
        let asked = &self.so_far;
        let answer = if asked.trim_end().ends_with(':') && (asked.contains("Enter PIN code") || asked.contains("Enter passkey")) {
            let code = format!("{}", 100000 + (std::process::id() as u64 * 7919 + now_ms()) % 900000);
            heard.push(Heard::Passkey(code.clone()));
            Some(format!("{code}\n"))
        } else if let Some(code) = asked.split("Confirm passkey ").nth(1).filter(|_| asked.trim_end().ends_with(':')).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()) {
            heard.push(Heard::Passkey(code.to_string()));
            Some("yes\n".into())
        } else if asked.trim_end().ends_with("(yes/no):") {
            Some("yes\n".into())
        } else {
            None
        };
        if answer.is_some() {
            self.so_far.clear();
        }
        (heard, answer)
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn clean(chunk: &str) -> String {
    let mut out = String::new();
    let mut chars = chunk.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    while let Some(&n) = chars.peek() {
                        chars.next();
                        if n.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            '\r' | '\x01' | '\x02' => {}
            c => out.push(c),
        }
    }
    out
}

fn line_of(line: &str, pairing: bool) -> Option<Heard> {
    if line.contains("No default controller available") {
        return Some(Heard::NoController);
    }
    if !pairing {
        return ["[NEW] Device", "[CHG] Device", "[DEL] Device"].iter().any(|w| line.contains(w)).then_some(Heard::Changed);
    }
    if line.contains("Pairing successful") {
        Some(Heard::Paired)
    } else if line.contains("Connection successful") {
        Some(Heard::Connected)
    } else if ["Failed to pair", "Failed to connect", "not available", "Authentication Failed", "Authentication Rejected"].iter().any(|w| line.contains(w)) {
        Some(Heard::Failed)
    } else {
        line.split("Passkey: ").nth(1).map(|r| Heard::Passkey(r.chars().take_while(|c| c.is_ascii_digit()).collect()))
    }
}

/// Blocking: keep off the UI thread.
pub fn look() -> (Vec<Device>, bool) {
    devices_of(&crate::bounded::text("sh", &["/etc/namios/greeter/bluetooth.sh"], Duration::from_secs(10)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mice_and_keyboards_first_and_only_those_with_names() {
        let said = "device\tAA:BB:CC:DD:EE:01\tphone\tno\tno\tPixel\ndevice\tAA:BB:CC:DD:EE:02\tinput-mouse\tno\tno\tMX Master\ndevice\tAA:BB:CC:DD:EE:03\t\tno\tno\tAA-BB-CC-DD-EE-03\ndevice\tAA:BB:CC:DD:EE:04\tinput-keyboard\tyes\tyes\tK380\n";
        let (devices, none) = devices_of(said);
        assert!(!none);
        assert_eq!(devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["K380", "MX Master", "Pixel"]);
        assert!(devices_of("none\n").1);
    }

    #[test]
    fn what_bluetoothctl_says_and_what_it_asks() {
        let mut l = Listener::default();
        assert_eq!(l.hear("\x1b[0;92m[NEW]\x1b[0m Device AA:BB Mouse\n", false).0, [Heard::Changed]);
        assert_eq!(l.hear("Pairing succ", true).0, []);
        assert_eq!(l.hear("essful\r\n", true).0, [Heard::Paired]);
        let (heard, answer) = l.hear("[agent] Confirm passkey 123456 (yes/no): ", true);
        assert_eq!(heard, [Heard::Passkey("123456".into())]);
        assert_eq!(answer.as_deref(), Some("yes\n"));
        let (heard, answer) = l.hear("[agent] Enter passkey (number in 0-999999): ", true);
        assert!(matches!(heard.as_slice(), [Heard::Passkey(code)] if code.len() == 6));
        assert!(answer.is_some_and(|a| a.len() == 7));
        assert_eq!(l.hear("Failed to pair: org.bluez.Error.AuthenticationFailed\n", true).0, [Heard::Failed]);
    }
}
