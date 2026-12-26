//! Pairing a Bluetooth device. BlueZ asks an agent to say yes, or to show a code, even for a
//! mouse with neither screen nor keys; with none registered it refuses ("No agent available").
//! The agent here lives as long as one pairing, on the connection that asks for it, which is the
//! one BlueZ asks back, so nothing needs to be the session's default agent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::oneshot;
use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const BLUEZ: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";
const MANAGER: &str = "org.bluez.AgentManager1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const AGENT: &str = "/dev/namios/pairing";
/// Long enough to type a code on the other device.
const WAIT: Duration = Duration::from_secs(60);

/// Yes or no to a code, once.
#[derive(Clone)]
pub struct Answer(Arc<Mutex<Option<oneshot::Sender<bool>>>>);

impl Answer {
    fn new() -> (Answer, oneshot::Receiver<bool>) {
        let (tell, told) = oneshot::channel();
        (Answer(Arc::new(Mutex::new(Some(tell)))), told)
    }

    pub fn say(&self, yes: bool) {
        if let Some(tell) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tell.send(yes);
        }
    }
}

/// What the person is shown while a device pairs.
#[derive(Clone)]
pub enum Ask {
    /// To type on the device, then Return.
    Type(String),
    /// Whether the device shows the same.
    Compare(String, Answer),
}

type Asks = Box<dyn Fn(Ask) + Send + Sync>;

struct Agent {
    device: OwnedObjectPath,
    asks: Asks,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum Refused {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

impl Agent {
    /// Only for the device being paired: another that asks meanwhile gets a no.
    fn ours(&self, device: &ObjectPath<'_>) -> Result<(), Refused> {
        if self.device.as_str() == device.as_str() { Ok(()) } else { Err(Refused::Rejected("not the device being paired".into())) }
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    fn cancel(&self) {}

    /// An older keyboard: a code made up here, typed there.
    fn request_pin_code(&self, device: ObjectPath<'_>) -> Result<String, Refused> {
        self.ours(&device)?;
        let code = made_up();
        (self.asks)(Ask::Type(code.clone()));
        Ok(code)
    }

    fn display_pin_code(&self, device: ObjectPath<'_>, code: String) -> Result<(), Refused> {
        self.ours(&device)?;
        (self.asks)(Ask::Type(code));
        Ok(())
    }

    /// A passkey the device shows, which this computer would ask for: a device to be typed on
    /// has a keyboard, and shows none.
    fn request_passkey(&self, _device: ObjectPath<'_>) -> Result<u32, Refused> {
        Err(Refused::Rejected("no passkey to give".into()))
    }

    /// Again for each digit typed.
    fn display_passkey(&self, device: ObjectPath<'_>, passkey: u32, _entered: u16) -> Result<(), Refused> {
        self.ours(&device)?;
        (self.asks)(Ask::Type(format!("{passkey:06}")));
        Ok(())
    }

    async fn request_confirmation(&self, device: ObjectPath<'_>, passkey: u32) -> Result<(), Refused> {
        self.ours(&device)?;
        let (answer, told) = Answer::new();
        (self.asks)(Ask::Compare(format!("{passkey:06}"), answer));
        if told.await == Ok(true) { Ok(()) } else { Err(Refused::Rejected("the codes differ".into())) }
    }

    /// A device with nothing to show a code on, such as a mouse: Pair was pressed for it.
    fn request_authorization(&self, device: ObjectPath<'_>) -> Result<(), Refused> {
        self.ours(&device)
    }

    fn authorize_service(&self, device: ObjectPath<'_>, _service: String) -> Result<(), Refused> {
        self.ours(&device)
    }
}

fn made_up() -> String {
    use std::hash::{BuildHasher, Hasher};
    let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:06}", n % 1_000_000)
}

fn said(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, why, _) => why.unwrap_or_else(|| name.to_string()),
        e => e.to_string(),
    }
}

/// The device of this address, on whichever adapter has it.
fn device_at(conn: &Connection, address: &str) -> Result<OwnedObjectPath, String> {
    let reply = conn.call_method(Some(BLUEZ), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &()).map_err(said)?;
    let all: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> = reply.body().deserialize().map_err(said)?;
    let is = |v: &OwnedValue| <&str>::try_from(v).is_ok_and(|a| a.eq_ignore_ascii_case(address));
    all.into_iter().find(|(_, has)| has.get(DEVICE).and_then(|d| d.get("Address")).is_some_and(is)).map(|(path, _)| path).ok_or_else(|| "it's no longer nearby".into())
}

/// Pairs with the device of this address, trusts it so it reconnects by itself, and connects.
pub fn pair(address: &str, asks: impl Fn(Ask) + Send + Sync + 'static) -> Result<(), String> {
    let bus = || zbus::blocking::connection::Builder::system().map(|b| b.method_timeout(WAIT)).map_err(said);
    let device = device_at(&bus()?.build().map_err(said)?, address)?;
    pair_on(bus()?, &device, Box::new(asks))
}

/// [`pair`] for a device known by its object, on a connection of the pairing's own. The agent is
/// there as it's built: one added to an open connection may miss what BlueZ asks first (zbus
/// starts to listen a moment after), and the pairing hangs.
pub fn pair_on(bus: zbus::blocking::connection::Builder<'_>, device: &OwnedObjectPath, asks: Asks) -> Result<(), String> {
    let agent = ObjectPath::from_static_str_unchecked(AGENT);
    let conn = bus.serve_at(&agent, Agent { device: device.clone(), asks }).and_then(|b| b.build()).map_err(said)?;
    let done = (|| {
        conn.call_method(Some(BLUEZ), "/org/bluez", Some(MANAGER), "RegisterAgent", &(&agent, "KeyboardDisplay")).map_err(said)?;
        let paired = conn.call_method(Some(BLUEZ), device, Some(DEVICE), "Pair", &());
        if !matches!(&paired, Err(zbus::Error::MethodError(name, _, _)) if name.as_str() == "org.bluez.Error.AlreadyExists") {
            if let Err(e) = paired {
                // (Gone from BlueZ too, or it goes on asking after this gave up.)
                let _ = conn.call_method(Some(BLUEZ), device, Some(DEVICE), "CancelPairing", &());
                return Err(said(e));
            }
        }
        conn.call_method(Some(BLUEZ), device, Some(PROPERTIES), "Set", &(DEVICE, "Trusted", Value::from(true))).map_err(said)?;
        conn.call_method(Some(BLUEZ), device, Some(DEVICE), "Connect", &()).map(|_| ()).map_err(said)
    })();
    let _ = conn.call_method(Some(BLUEZ), "/org/bluez", Some(MANAGER), "UnregisterAgent", &(&agent,));
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for BlueZ: pairs only when the caller's agent says yes, as BlueZ does.
    #[derive(Default)]
    struct Heard {
        agent: Option<(String, OwnedObjectPath)>,
        log: Vec<String>,
    }
    struct Manager(Arc<Mutex<Heard>>);
    struct Device(Arc<Mutex<Heard>>, &'static str);

    #[zbus::interface(name = "org.bluez.AgentManager1")]
    impl Manager {
        fn register_agent(&self, agent: OwnedObjectPath, capability: String, #[zbus(header)] header: zbus::message::Header<'_>) {
            let mut h = self.0.lock().unwrap();
            h.agent = Some((header.sender().unwrap().to_string(), agent));
            h.log.push(format!("agent {capability}"));
        }
        fn unregister_agent(&self, _agent: OwnedObjectPath) {
            self.0.lock().unwrap().agent = None;
        }
    }

    #[zbus::interface(name = "org.bluez.Device1")]
    impl Device {
        async fn pair(&self, #[zbus(connection)] conn: &zbus::Connection, #[zbus(object_server)] _s: &zbus::ObjectServer) -> zbus::fdo::Result<()> {
            let agent = self.0.lock().unwrap().agent.clone();
            let Some((who, path)) = agent else { return Err(zbus::fdo::Error::AuthFailed("No agent available".into())) };
            let me = ObjectPath::try_from("/org/bluez/hci0/dev_AA").unwrap();
            let other = ObjectPath::try_from("/org/bluez/hci0/dev_BB").unwrap();
            let ask = |method: &'static str, body: (ObjectPath<'static>, Option<u32>)| {
                let (who, path) = (who.clone(), path.clone());
                async move {
                    match body.1 {
                        Some(n) => conn.call_method(Some(who.as_str()), &path, Some("org.bluez.Agent1"), method, &(body.0, n)).await,
                        None => conn.call_method(Some(who.as_str()), &path, Some("org.bluez.Agent1"), method, &(body.0,)).await,
                    }
                }
            };
            if ask("RequestAuthorization", (other, None)).await.is_ok() {
                return Err(zbus::fdo::Error::Failed("said yes to another device".into()));
            }
            let answered = match self.1 {
                "mouse" => ask("RequestAuthorization", (me, None)).await,
                _ => ask("RequestConfirmation", (me, Some(4711))).await,
            };
            answered.map(|_| ()).map_err(|e| zbus::fdo::Error::AuthFailed(e.to_string()))
        }
        fn cancel_pairing(&self) {}
        fn connect(&self) {
            self.0.lock().unwrap().log.push("connected".into());
        }
        #[zbus(property)]
        fn trusted(&self) -> bool {
            false
        }
        #[zbus(property)]
        fn set_trusted(&self, yes: bool) {
            self.0.lock().unwrap().log.push(format!("trusted {yes}"));
        }
    }

    struct Bus(std::process::Child, String);
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A bus of the test's own; None where there's no dbus-daemon to make one.
    fn bus() -> Option<Bus> {
        use std::io::BufRead;
        let mut child = std::process::Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address"]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().ok()?;
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take()?).read_line(&mut line).ok()?;
        if line.trim().is_empty() {
            eprintln!("no dbus-daemon that starts here: pairing not tried");
        }
        (!line.trim().is_empty()).then(|| Bus(child, line.trim().to_string()))
    }

    fn try_pairing(kind: &'static str, asks: impl Fn(Ask) + Send + Sync + 'static) -> Option<(Result<(), String>, Vec<String>)> {
        let bus = bus()?;
        let heard = Arc::new(Mutex::new(Heard::default()));
        let to = |b: &Bus| zbus::blocking::connection::Builder::address(b.1.as_str()).unwrap();
        let _bluez = to(&bus).name(BLUEZ).unwrap().serve_at("/org/bluez", Manager(heard.clone())).unwrap().serve_at("/org/bluez/hci0/dev_AA", Device(heard.clone(), kind)).unwrap().build().unwrap();
        let done = pair_on(to(&bus).method_timeout(Duration::from_secs(10)), &OwnedObjectPath::try_from("/org/bluez/hci0/dev_AA").unwrap(), Box::new(asks));
        let h = heard.lock().unwrap();
        assert!(h.agent.is_none(), "the agent goes with the pairing");
        Some((done, h.log.clone()))
    }

    #[test]
    fn a_mouse_pairs_without_a_question() {
        let Some((done, log)) = try_pairing("mouse", |_| panic!("nothing to ask")) else { return };
        assert_eq!(done, Ok(()));
        assert_eq!(log, ["agent KeyboardDisplay", "trusted true", "connected"]);
    }

    #[test]
    fn a_code_is_compared() {
        let answer = |yes: bool| move |a: Ask| match a {
            Ask::Compare(code, answer) => {
                assert_eq!(code, "004711");
                answer.say(yes);
            }
            Ask::Type(_) => panic!("nothing to type"),
        };
        let Some((done, _)) = try_pairing("phone", answer(true)) else { return };
        assert_eq!(done, Ok(()));
        let (done, log) = try_pairing("phone", answer(false)).unwrap();
        assert!(done.is_err());
        assert_eq!(log, ["agent KeyboardDisplay"]);
    }
}
