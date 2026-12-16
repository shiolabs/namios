//! Background AirPods monitoring: one thread driven by BlueZ signals, one per connected pair on
//! its AAP channel. Discovery runs only while pairing: it keeps the radio busy and can make
//! audio stutter.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use zbus::blocking::Connection;

use super::aap::{self, Said};
use super::ads::{self, Ad};
use super::bluez::{self, Known};

#[derive(Clone, Debug)]
pub enum Heard {
    Devices(Vec<Known>),
    /// Only while someone is discovering.
    Ad(Ad),
    Aap { address: String, said: Said },
    Link { address: String, up: bool },
    Paired(Result<String, String>),
}

#[derive(Clone, Debug)]
pub enum Do {
    Send { address: String, packet: Vec<u8> },
    /// Pairs with the first found in pairing mode (60 s timeout).
    Pair,
    Connect(String),
    Rename { address: String, name: String },
    Forget(String),
}

enum Input {
    Do(Do),
    Changed,
    Props { rssi: Option<i16>, data: Option<Vec<u8>> },
}

pub fn start(tell: UnboundedSender<Heard>) -> Sender<Do> {
    let (ask, asked) = channel::<Do>();
    let (input, inputs) = channel::<Input>();
    {
        let input = input.clone();
        std::thread::spawn(move || {
            for what in asked {
                if input.send(Input::Do(what)).is_err() {
                    return;
                }
            }
        });
    }
    std::thread::spawn(move || {
        // No system bus or BlueZ yet: retry every 30 s.
        loop {
            let _ = run(&tell, &input, &inputs);
            if tell.is_closed() {
                return;
            }
            std::thread::sleep(Duration::from_secs(30));
        }
    });
    ask
}

/// Listener threads exit once `alive` is cleared, e.g. when BlueZ restarted and we resubscribe.
fn listen(conn: &Connection, input: &Sender<Input>, alive: &Arc<AtomicBool>) {
    let rules = [
        "type='signal',sender='org.bluez',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',arg0='org.bluez.Device1'",
        "type='signal',sender='org.bluez',interface='org.freedesktop.DBus.ObjectManager'",
    ];
    for rule in rules {
        let Ok(heard) = zbus::blocking::MessageIterator::for_match_rule(rule, conn, Some(64)) else { continue };
        let (input, alive) = (input.clone(), alive.clone());
        std::thread::spawn(move || {
            for message in heard.flatten() {
                if !alive.load(Ordering::Relaxed) {
                    return;
                }
                let said = if rule.contains("PropertiesChanged") {
                    let Ok((_, changed, _)) = message.body().deserialize::<(String, bluez::Props, Vec<String>)>() else { continue };
                    let rssi = changed.get("RSSI").and_then(|v| bluez::strength(v));
                    let data = changed.get("ManufacturerData").and_then(|v| bluez::apple_data(v));
                    let more = changed.keys().any(|k| matches!(k.as_str(), "Connected" | "Paired" | "Alias" | "Name" | "UUIDs" | "Modalias" | "Icon"));
                    if more && input.send(Input::Changed).is_err() {
                        return;
                    }
                    if rssi.is_none() && data.is_none() {
                        continue;
                    }
                    Input::Props { rssi, data }
                } else {
                    Input::Changed
                };
                if input.send(said).is_err() {
                    return;
                }
            }
        });
    }
}

/// Stops when dropped.
struct Link {
    stop: Arc<AtomicBool>,
    fd: Arc<Mutex<Option<OwnedFd>>>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Link {
    fn fd(&self) -> Option<OwnedFd> {
        self.fd.lock().ok().and_then(|f| f.as_ref().and_then(|f| f.try_clone().ok()))
    }
}

/// Clears the flag when `run` ends, however it ends.
struct Alive(Arc<AtomicBool>);

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// 1, 3, 10, 30, 60, 60 s, then `None`: give up until the device reconnects.
pub fn again_after(tries: u32) -> Option<Duration> {
    [1, 3, 10, 30, 60, 60].get(tries as usize).map(|s| Duration::from_secs(*s))
}

fn link(address: String, tell: UnboundedSender<Heard>) -> Link {
    let stop = Arc::new(AtomicBool::new(false));
    let fd: Arc<Mutex<Option<OwnedFd>>> = Arc::new(Mutex::new(None));
    let (stopped, shared) = (stop.clone(), fd.clone());
    std::thread::spawn(move || {
        // Give the audio profile a moment to connect first.
        std::thread::sleep(Duration::from_millis(1200));
        let mut tries = 0;
        while !stopped.load(Ordering::Relaxed) {
            let opened = aap::open(&address, Duration::from_secs(1)).and_then(|fd| {
                for packet in [&aap::HANDSHAKE[..], &aap::FEATURES, &aap::NOTIFICATIONS] {
                    aap::send(&fd, packet)?;
                }
                Ok(fd)
            });
            match opened {
                Ok(fd) => {
                    tries = 0;
                    *shared.lock().unwrap() = fd.try_clone().ok();
                    let _ = tell.unbounded_send(Heard::Link { address: address.clone(), up: true });
                    while !stopped.load(Ordering::Relaxed) {
                        match aap::receive(&fd) {
                            Ok(Some(packet)) => {
                                if let Some(said) = aap::parse(&packet) {
                                    let _ = tell.unbounded_send(Heard::Aap { address: address.clone(), said });
                                }
                            }
                            Ok(None) => {}
                            Err(_) => break,
                        }
                    }
                    *shared.lock().unwrap() = None;
                    let _ = tell.unbounded_send(Heard::Link { address: address.clone(), up: false });
                }
                Err(_) => tries += 1,
            }
            let Some(wait) = again_after(tries) else { return };
            let until = Instant::now() + wait;
            while Instant::now() < until && !stopped.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    });
    Link { stop, fd }
}

fn run(tell: &UnboundedSender<Heard>, input: &Sender<Input>, inputs: &Receiver<Input>) -> zbus::Result<()> {
    let conn = bluez::bus(Duration::from_secs(5))?;
    let alive = Alive(Arc::new(AtomicBool::new(true)));
    listen(&conn, input, &alive.0);
    let (mut adapter, mut known) = bluez::devices(&conn)?;
    let _ = tell.unbounded_send(Heard::Devices(known.clone()));
    let mut links: HashMap<String, Link> = HashMap::new();
    let mut pairing_until: Option<Instant> = None;
    loop {
        let connected: Vec<&Known> = known.iter().filter(|k| k.connected && k.paired && (k.aap || k.model.is_some())).collect();
        links.retain(|address, _| connected.iter().any(|k| &k.address == address));
        for k in connected {
            if !links.contains_key(&k.address) {
                links.insert(k.address.clone(), link(k.address.clone(), tell.clone()));
            }
        }
        let now = Instant::now();
        let wait = pairing_until.map_or(Duration::from_secs(60), |n| n.saturating_duration_since(now).max(Duration::from_millis(50)));
        let what = match inputs.recv_timeout(wait) {
            Ok(what) => Some(what),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let mut look_again = false;
        match what {
            None => {}
            Some(Input::Changed) => look_again = true,
            Some(Input::Props { rssi, data }) => {
                // While pairing, a known device may have just come in range.
                look_again |= rssi.is_some() && pairing_until.is_some();
                if let Some(ad) = data.as_deref().and_then(ads::parse) {
                    if tell.unbounded_send(Heard::Ad(ad)).is_err() {
                        return Ok(());
                    }
                }
            }
            Some(Input::Do(Do::Send { address, packet })) => {
                if let Some(fd) = links.get(&address).and_then(Link::fd) {
                    let _ = aap::send(&fd, &packet);
                }
            }
            Some(Input::Do(Do::Pair)) => {
                pairing_until = Some(Instant::now() + Duration::from_secs(60));
                if let Some(a) = &adapter {
                    let _ = bluez::look(&conn, a);
                }
                look_again = true;
            }
            Some(Input::Do(Do::Connect(address))) => {
                if let Some(k) = known.iter().find(|k| k.address == address) {
                    let path = k.path.clone();
                    std::thread::spawn(move || {
                        if let Ok(conn) = bluez::bus(Duration::from_secs(30)) {
                            let _ = bluez::connect(&conn, &path);
                        }
                    });
                }
            }
            Some(Input::Do(Do::Rename { address, name })) => {
                if let Some(k) = known.iter().find(|k| k.address == address) {
                    let _ = bluez::rename(&conn, &k.path, &name);
                }
                if let Some(fd) = links.get(&address).and_then(Link::fd) {
                    let _ = aap::send(&fd, &aap::rename(&name));
                }
            }
            Some(Input::Do(Do::Forget(address))) => {
                if let (Some(k), Some(a)) = (known.iter().find(|k| k.address == address), &adapter) {
                    let _ = bluez::forget(&conn, a, &k.path);
                }
            }
        }
        if look_again {
            // Coalesce a burst of signals; a command arriving meanwhile is requeued.
            while let Ok(more) = inputs.recv_timeout(Duration::from_millis(150)) {
                if let Input::Do(d) = more {
                    let _ = input.send(Input::Do(d));
                    break;
                }
            }
            let (a, now) = bluez::devices(&conn)?;
            adapter = a;
            if now != known {
                known = now;
                if tell.unbounded_send(Heard::Devices(known.clone())).is_err() {
                    return Ok(());
                }
            }
            if pairing_until.is_some() {
                if let Some(k) = known.iter().find(|k| !k.paired && k.seen) {
                    pairing_until = None;
                    if let Some(a) = &adapter {
                        bluez::stop_looking(&conn, a);
                    }
                    let (path, address, tell) = (k.path.clone(), k.address.clone(), tell.clone());
                    std::thread::spawn(move || {
                        let _ = tell.unbounded_send(Heard::Paired(bluez::pair(&path).map(|_| address)));
                    });
                }
            }
        }
        let now = Instant::now();
        if pairing_until.is_some_and(|u| u <= now) {
            pairing_until = None;
            if let Some(a) = &adapter {
                bluez::stop_looking(&conn, a);
            }
            let _ = tell.unbounded_send(Heard::Paired(Err("They weren't found.".into())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tried_again_less_and_less_then_not() {
        assert_eq!(again_after(0), Some(Duration::from_secs(1)));
        assert_eq!(again_after(3), Some(Duration::from_secs(30)));
        assert_eq!(again_after(5), Some(Duration::from_secs(60)));
        assert_eq!(again_after(6), None);
    }
}
