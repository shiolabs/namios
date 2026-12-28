//! Hub tests against a fake phone over loopback, each test on its own ports.

use super::*;

#[derive(Debug, Clone, PartialEq)]
enum Seen {
    Notify(String, String, String, Option<u32>),
    Unnotify(u32),
    Tell(String, String),
    Clipboard(String),
    Url(String),
}

#[derive(Clone, Default)]
struct Watch {
    seen: Arc<Mutex<Vec<Seen>>>,
    status: Arc<Mutex<Status>>,
    next: Arc<AtomicU64>,
}

impl World for Watch {
    fn changed(&mut self, status: &Status) {
        *self.status.lock().unwrap() = status.clone();
    }
    fn notify(&mut self, phone: &str, n: &proto::Notification, _icon: Option<&Path>, replaces: Option<u32>) -> Option<u32> {
        self.seen.lock().unwrap().push(Seen::Notify(phone.into(), n.app.clone(), n.title.clone(), replaces));
        Some(replaces.unwrap_or_else(|| self.next.fetch_add(1, Ordering::Relaxed) as u32 + 100))
    }
    fn unnotify(&mut self, id: u32) {
        self.seen.lock().unwrap().push(Seen::Unnotify(id));
    }
    fn tell(&mut self, title: &str, body: &str, _file: Option<&Path>) {
        self.seen.lock().unwrap().push(Seen::Tell(title.into(), body.into()));
    }
    fn set_clipboard(&mut self, text: &str) {
        self.seen.lock().unwrap().push(Seen::Clipboard(text.into()));
    }
    fn open_url(&mut self, url: &str) {
        self.seen.lock().unwrap().push(Seen::Url(url.into()));
    }
}

impl Watch {
    fn until<T>(&self, what: &str, mut f: impl FnMut(&Status, &[Seen]) -> Option<T>) -> T {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(t) = f(&self.status.lock().unwrap(), &self.seen.lock().unwrap()) {
                return t;
            }
            assert!(Instant::now() < until, "waited for {what}: {:?} {:?}", self.status.lock().unwrap(), self.seen.lock().unwrap());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let dir = std::env::temp_dir().join(format!("nami-phone-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Place(dir)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Spread by process id, within 20000–32000: clear of KDE Connect's and ephemeral ports.
fn free_base() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let slots = (32_000 - 20_000) / 25;
    let start = (std::process::id() % slots as u32) as u16;
    loop {
        let base = 20_000 + (start + NEXT.fetch_add(1, Ordering::Relaxed)) % slots * 25;
        let free = (base..base + 25).all(|p| TcpListener::bind(("127.0.0.1", p)).is_ok());
        if free {
            return base;
        }
    }
}

fn ports(base: u16) -> Ports {
    Ports { udp: 0, tcp: (base, base + 5), files: (base + 10, base + 20) }
}

fn hub(place: &Place, base: u16) -> (Sender<Event>, Watch) {
    let watch = Watch::default();
    let setup = Setup {
        store: Store { dir: place.0.join("store") },
        name: "Ada's Laptop".into(),
        kind: "laptop".into(),
        ports: ports(base),
        downloads: place.0.join("Downloads"),
        icons: place.0.join("icons"),
        wanted: Wanted { on: true, ..Wanted::default() },
    };
    let events = start(setup, watch.clone()).unwrap();
    watch.until("listening", |s, _| s.running.then_some(()));
    (events, watch)
}

/// The computer listens at the first of its ports that nothing else has.
fn dial(base: u16) -> TcpStream {
    (base..=base + 5).find_map(|p| TcpStream::connect(("127.0.0.1", p)).ok()).unwrap()
}

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

struct FakePhone {
    me: Me,
    tls: Tls,
    stream: Box<dyn Stream>,
    lines: Lines,
    sock: TcpStream,
}

fn fake_me(id: &str, name: &str) -> Me {
    let made = cert::make(id, now_s()).unwrap();
    let (incoming, outgoing) = proto::capabilities(true, true, true, true);
    let mut incoming = incoming;
    incoming.push(proto::FIND_MY_PHONE.into());
    Me { identity: Identity { id: id.into(), name: name.into(), kind: "phone".into(), version: 8, incoming, outgoing, ..Default::default() }, cert: made.cert, key: made.key }
}

impl FakePhone {
    fn connect(id: &str, port: u16, computer: &str) -> FakePhone {
        let me = fake_me(id, "Pixel 9");
        let tls = Tls::new(&me).unwrap();
        let mut sock = dial(port);
        sock.write_all(me.identity.packet(Some(port + 1), Some((computer, 8))).line(1).as_bytes()).unwrap();
        let s = tls.as_server(sock).unwrap();
        FakePhone::inside(me, tls, s)
    }

    fn accept(id: &str, listener: &TcpListener, computer: &str) -> FakePhone {
        let me = fake_me(id, "Pixel 9");
        let tls = Tls::new(&me).unwrap();
        let (mut sock, _) = listener.accept().unwrap();
        let line = plain_line(&mut sock).unwrap();
        let said = Identity::of(&Packet::parse(&line).unwrap()).unwrap();
        assert_eq!(said.target.as_deref(), Some(id));
        assert_eq!(said.id, computer);
        let s = tls.as_client(sock, IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap();
        FakePhone::inside(me, tls, s)
    }

    fn inside<C, S>(me: Me, tls: Tls, mut s: StreamOwned<C, TcpStream>) -> FakePhone
    where
        C: DerefMut + Deref<Target = ConnectionCommon<S>> + Send + 'static,
        S: SideData + Send + 'static,
    {
        s.write_all(me.identity.packet(None, None).line(2).as_bytes()).unwrap();
        s.flush().unwrap();
        let _ = s.sock.set_read_timeout(Some(Duration::from_secs(10)));
        let mut lines = Lines::default();
        let theirs = Identity::of(&Packet::parse(&tls_line(&mut s, &mut lines, 65536).unwrap()).unwrap()).unwrap();
        assert!(matches!(theirs.kind.as_str(), "laptop" | "desktop"), "{}", theirs.kind);
        let sock = s.sock.try_clone().unwrap();
        FakePhone { me, tls, stream: Box::new(s), lines, sock }
    }

    fn send(&mut self, p: Packet) {
        self.stream.write_all(p.line(3).as_bytes()).unwrap();
        self.stream.flush().unwrap();
    }

    fn expect(&mut self, kind: &str) -> Packet {
        let mut buf = [0u8; 4096];
        loop {
            while let Some(line) = self.lines.take() {
                let p = Packet::parse(&line).unwrap();
                if p.kind == kind {
                    return p;
                }
            }
            let n = self.stream.read(&mut buf).unwrap_or_else(|e| panic!("waiting for {kind}: {e}"));
            assert!(n > 0, "closed while waiting for {kind}");
            self.lines.0.extend_from_slice(&buf[..n]);
        }
    }
}

const PHONE: &str = "7a1e6b4e_5c0b_4b33_a4f8_63a7b3a7e9a1";

#[test]
fn a_phone_pairs_and_everything_works() {
    let place = Place::new("all");
    let base = free_base();
    let (events, watch) = hub(&place, base);
    let computer = watch.status.lock().unwrap().id.clone();
    assert!(proto::valid_id(&computer));
    let mut phone = FakePhone::connect(PHONE, base, &computer);
    watch.until("the phone, connected", |s, _| s.phones.iter().any(|p| p.id == PHONE && p.connected && !p.paired).then_some(()));

    phone.send(Packet::new(proto::NOTIFICATION, json!({ "id": "n0", "appName": "Mail", "title": "Spam" })));
    assert_eq!(phone.expect(proto::PAIR).bool("pair"), false);

    let ts = now_s();
    phone.send(Packet::new(proto::PAIR, json!({ "pair": true, "timestamp": ts })));
    let code = watch.until("pairing", |s, _| s.phones.iter().find(|p| p.id == PHONE)?.pairing.clone());
    assert!(code.theirs);
    let ours = cert::public_key(&phone.me.cert).unwrap();
    let theirs = cert::public_key(&std::fs::read(place.0.join("store/certificate.der")).unwrap()).unwrap();
    assert_eq!(code.code, cert::verification_key(&ours, &theirs, ts));
    events.send(Event::Accept(PHONE.into())).unwrap();
    assert!(phone.expect(proto::PAIR).bool("pair"));
    phone.expect(proto::BATTERY_REQUEST);
    assert!(phone.expect(proto::NOTIFICATION_REQUEST).bool("request"));
    watch.until("paired", |s, _| s.phones.iter().any(|p| p.id == PHONE && p.paired && p.pairing.is_none()).then_some(()));
    let kept = std::fs::read_to_string(place.0.join("store/paired.json")).unwrap();
    assert!(kept.contains(PHONE));

    phone.send(Packet::new(proto::BATTERY, json!({ "currentCharge": 82, "isCharging": false, "thresholdEvent": 0 })));
    watch.until("the battery", |s, _| s.phones.iter().any(|p| p.battery == Some(82) && !p.charging).then_some(()));

    phone.send(Packet::new(proto::NOTIFICATION, json!({ "id": "n1", "appName": "WhatsApp", "title": "Grace", "text": "Lunch?", "isClearable": true })));
    let local = watch.until("the notification", |_, seen| seen.iter().find_map(|s| match s {
        Seen::Notify(phone, app, title, None) if phone == "Pixel 9" && app == "WhatsApp" && title == "Grace" => Some(100u32),
        _ => None,
    }));
    events.send(Event::Dismissed(local)).unwrap();
    assert_eq!(phone.expect(proto::NOTIFICATION_REQUEST).str("cancel"), Some("n1"));
    phone.send(Packet::new(proto::NOTIFICATION, json!({ "id": "n2", "appName": "Signal", "title": "Alan", "text": "1" })));
    phone.send(Packet::new(proto::NOTIFICATION, json!({ "id": "n2", "appName": "Signal", "title": "Alan", "text": "2" })));
    let replaced = watch.until("the update", |_, seen| seen.iter().find_map(|s| match s {
        Seen::Notify(_, app, _, Some(r)) if app == "Signal" => Some(*r),
        _ => None,
    }));
    phone.send(Packet::new(proto::NOTIFICATION, json!({ "id": "n2", "isCancel": true })));
    watch.until("gone", |_, seen| seen.contains(&Seen::Unnotify(replaced)).then_some(()));

    phone.send(Packet::new(proto::CLIPBOARD, json!({ "content": "from the phone" })));
    watch.until("copied here", |_, seen| seen.contains(&Seen::Clipboard("from the phone".into())).then_some(()));
    events.send(Event::Copied("from the phone".into())).unwrap();
    events.send(Event::Copied("from the computer".into())).unwrap();
    assert_eq!(phone.expect(proto::CLIPBOARD).str("content"), Some("from the computer"));

    let bytes: Vec<u8> = (0..200_000u32).map(|i| (i * 7) as u8).collect();
    let offer = TcpListener::bind(("127.0.0.1", base + 15)).unwrap();
    let mut share = Packet::new(proto::SHARE, json!({ "filename": "../photo.jpg" }));
    share.payload_size = Some(bytes.len() as i64);
    share.transfer_port = Some(base + 15);
    phone.send(share);
    let (sock, _) = offer.accept().unwrap();
    let mut s = phone.tls.as_server(sock).unwrap();
    s.write_all(&bytes).unwrap();
    s.conn.send_close_notify();
    s.flush().unwrap();
    watch.until("the file", |_, seen| seen.iter().any(|s| matches!(s, Seen::Tell(t, _) if t == "Pixel 9 sent you a file")).then_some(()));
    assert_eq!(std::fs::read(place.0.join("Downloads/photo.jpg")).unwrap(), bytes);

    let file = place.0.join("Report.pdf");
    std::fs::write(&file, b"%PDF-1.7 a report").unwrap();
    events.send(Event::Send(PHONE.into(), vec![file])).unwrap();
    let offered = phone.expect(proto::SHARE);
    assert_eq!(offered.str("filename"), Some("Report.pdf"));
    assert_eq!(offered.payload_size, Some(17));
    let sock = TcpStream::connect(("127.0.0.1", offered.transfer_port.unwrap())).unwrap();
    let mut s = phone.tls.as_client(sock, IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap();
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    assert_eq!(got, b"%PDF-1.7 a report");
    watch.until("sent", |_, seen| seen.contains(&Seen::Tell("Sent to Pixel 9".into(), "1 file sent.".into())).then_some(()));

    events.send(Event::Ring(PHONE.into())).unwrap();
    phone.expect(proto::FIND_MY_PHONE);

    phone.send(Packet::new(proto::SHARE, json!({ "url": "https://namios.dev" })));
    phone.send(Packet::new(proto::SHARE, json!({ "url": "file:///etc/passwd" })));
    phone.send(Packet::new(proto::SHARE, json!({ "text": "a note" })));
    watch.until("the text", |_, seen| seen.contains(&Seen::Clipboard("a note".into())).then_some(()));
    assert!(watch.seen.lock().unwrap().contains(&Seen::Url("https://namios.dev".into())));
    assert!(!watch.seen.lock().unwrap().iter().any(|s| matches!(s, Seen::Url(u) if u.starts_with("file:"))));

    events.send(Event::Unpair(PHONE.into())).unwrap();
    assert!(!phone.expect(proto::PAIR).bool("pair"));
    watch.until("unpaired", |s, _| s.phones.iter().any(|p| p.id == PHONE && !p.paired).then_some(()));
    assert!(!std::fs::read_to_string(place.0.join("store/paired.json")).unwrap().contains(PHONE));
    events.send(Event::Stop).unwrap();
}

#[test]
fn a_phone_found_is_connected_to_and_paired_from_here() {
    let place = Place::new("found");
    let base = free_base();
    let (events, watch) = hub(&place, base);
    let computer = watch.status.lock().unwrap().id.clone();
    let listener = TcpListener::bind(("127.0.0.1", base + 1)).unwrap();
    events.send(Event::Discovered { addr: IpAddr::V4(Ipv4Addr::LOCALHOST), port: base + 1, id: PHONE.into(), version: 8 }).unwrap();
    let mut phone = FakePhone::accept(PHONE, &listener, &computer);
    watch.until("connected", |s, _| s.phones.iter().any(|p| p.id == PHONE && p.connected).then_some(()));
    events.send(Event::Pair(PHONE.into())).unwrap();
    let asked = phone.expect(proto::PAIR);
    assert!(asked.bool("pair"));
    let ts = asked.int("timestamp").unwrap();
    let pairing = watch.until("pairing", |s, _| s.phones.iter().find(|p| p.id == PHONE)?.pairing.clone());
    assert!(!pairing.theirs);
    let ours = cert::public_key(&phone.me.cert).unwrap();
    let theirs = cert::public_key(&std::fs::read(place.0.join("store/certificate.der")).unwrap()).unwrap();
    assert_eq!(pairing.code, cert::verification_key(&ours, &theirs, ts));
    phone.send(Packet::new(proto::PAIR, json!({ "pair": true })));
    watch.until("paired", |s, seen| (s.phones.iter().any(|p| p.paired) && seen.iter().any(|x| matches!(x, Seen::Tell(t, _) if t == "Paired with Pixel 9"))).then_some(()));
    phone.send(Packet::new(proto::PAIR, json!({ "pair": false })));
    watch.until("unpaired", |s, _| s.phones.iter().any(|p| p.id == PHONE && !p.paired).then_some(()));
    events.send(Event::Stop).unwrap();
}

#[test]
fn a_paired_phone_is_known_by_its_certificate() {
    let place = Place::new("pinned");
    let base = free_base();
    let (events, watch) = hub(&place, base);
    let computer = watch.status.lock().unwrap().id.clone();
    let mut phone = FakePhone::connect(PHONE, base, &computer);
    phone.send(Packet::new(proto::PAIR, json!({ "pair": true, "timestamp": now_s() })));
    watch.until("pairing", |s, _| s.phones.iter().find(|p| p.id == PHONE)?.pairing.clone());
    events.send(Event::Accept(PHONE.into())).unwrap();
    watch.until("paired", |s, _| s.phones.iter().any(|p| p.paired).then_some(()));
    drop(phone);
    watch.until("gone", |s, _| s.phones.iter().any(|p| p.paired && !p.connected).then_some(()));
    let impostor = std::thread::spawn(move || {
        let me = fake_me(PHONE, "Pixel 9");
        let tls = Tls::new(&me).unwrap();
        let mut sock = dial(base);
        sock.write_all(me.identity.packet(Some(1716), Some((&computer, 8))).line(1).as_bytes()).unwrap();
        let mut s = tls.as_server(sock).unwrap();
        let _ = s.write_all(me.identity.packet(None, None).line(2).as_bytes());
        let _ = s.flush();
        let _ = s.sock.set_read_timeout(Some(Duration::from_secs(5)));
        let mut rest = Vec::new();
        let _ = s.read_to_end(&mut rest);
    });
    impostor.join().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(watch.status.lock().unwrap().phones.iter().all(|p| !p.connected));
    events.send(Event::Stop).unwrap();
}

#[test]
fn a_pairing_under_way_is_not_finished_by_another_certificate() {
    let place = Place::new("swap");
    let base = free_base();
    let (events, watch) = hub(&place, base);
    let computer = watch.status.lock().unwrap().id.clone();
    let mut phone = FakePhone::connect(PHONE, base, &computer);
    watch.until("connected", |s, _| s.phones.iter().any(|p| p.id == PHONE && p.connected).then_some(()));
    events.send(Event::Pair(PHONE.into())).unwrap();
    phone.expect(proto::PAIR);
    watch.until("pairing", |s, _| s.phones.iter().find(|p| p.id == PHONE)?.pairing.clone());
    let mut impostor = FakePhone::connect(PHONE, base, &computer);
    watch.until("the pairing ended", |s, _| s.phones.iter().find(|p| p.id == PHONE && p.connected).filter(|p| p.pairing.is_none()).map(|_| ()));
    impostor.send(Packet::new(proto::PAIR, json!({ "pair": true })));
    impostor.send(Packet::new(proto::CLIPBOARD, json!({ "content": "theirs" })));
    std::thread::sleep(Duration::from_millis(300));
    let status = watch.status.lock().unwrap().clone();
    assert!(status.phones.iter().all(|p| !p.paired), "{status:?}");
    assert!(!watch.seen.lock().unwrap().iter().any(|s| matches!(s, Seen::Clipboard(_))));
    let kept = std::fs::read_to_string(place.0.join("store/paired.json")).unwrap_or_default();
    assert!(!kept.contains(PHONE), "{kept}");
    drop(phone);
    events.send(Event::Stop).unwrap();
}

#[test]
fn names_in_downloads_are_not_taken_twice() {
    let place = Place::new("names");
    std::fs::write(place.0.join("a.jpg"), b"").unwrap();
    std::fs::write(place.0.join("a 2.jpg"), b"").unwrap();
    assert_eq!(free_name(&place.0, "a.jpg"), place.0.join("a 3.jpg"));
    assert_eq!(free_name(&place.0, "b.jpg"), place.0.join("b.jpg"));
    std::fs::write(place.0.join("README"), b"").unwrap();
    assert_eq!(free_name(&place.0, "README"), place.0.join("README 2"));
}

/// Interop with kdeconnectd in an isolated network; run by `interop.sh` next to this file.
#[test]
#[ignore]
fn kde_connect_itself() {
    let Ok(at) = std::env::var("NAMI_PHONE_KDECONNECT") else { return };
    let place = Place::new("kdeconnect");
    let watch = Watch::default();
    let setup = Setup {
        store: Store { dir: place.0.join("store") },
        name: "Ada's Laptop".into(),
        kind: "laptop".into(),
        ports: Ports { udp: 0, tcp: (1716, 1764), files: (1739, 1764) },
        downloads: place.0.join("Downloads"),
        icons: place.0.join("icons"),
        wanted: Wanted { on: true, ..Wanted::default() },
    };
    let events = start(setup, watch.clone()).unwrap();
    watch.until("listening", |s, _| s.running.then_some(()));
    let me = watch.status.lock().unwrap().id.clone();
    // "<kdeconnectd's address> <this computer's address>".
    let (theirs, ours) = at.split_once(' ').unwrap();
    let busctl = |args: &[&str]| -> String {
        let out = std::process::Command::new("busctl").arg("--user").args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let cli = |args: &[&str]| -> String {
        let out = std::process::Command::new("kdeconnect-cli").args(args).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    let kde_id = watch.until("kdeconnectd's id", |_, _| {
        let said = cli(&["--my-id"]);
        let id = said.trim().to_string();
        proto::valid_id(&id).then_some(id)
    });
    events.send(Event::Discovered { addr: theirs.parse().unwrap(), port: 1716, id: kde_id.clone(), version: 8 }).unwrap();
    let kde = watch.until("kdeconnectd, connected", |s, _| s.phones.iter().find(|p| p.connected).map(|p| p.id.clone()));
    assert_eq!(kde, kde_id);
    eprintln!("connected to kdeconnectd {kde}");
    let path = format!("/modules/kdeconnect/devices/{me}");
    events.send(Event::Pair(kde.clone())).unwrap();
    let code = watch.until("pairing", |s, _| s.phones.iter().find(|p| p.id == kde)?.pairing.clone()).code;
    // kdeconnectd's code is only meaningful once the request has arrived.
    watch.until("kdeconnectd's request", |_, _| busctl(&["call", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "isPairRequestedByPeer"]).contains("true").then_some(()));
    let said = busctl(&["get-property", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "verificationKey"]);
    eprintln!("our code {code}, kdeconnectd's {said}");
    assert!(said.contains(&code), "codes differ: {code} vs {said}");
    busctl(&["call", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "acceptPairing"]);
    watch.until("paired", |s, _| s.phones.iter().any(|p| p.id == kde && p.paired).then_some(()));
    eprintln!("{}", cli(&["-d", &me, "--ping-msg", "Hello from kdeconnectd"]));
    watch.until("the ping", |_, seen| seen.iter().any(|x| matches!(x, Seen::Tell(_, b) if b == "Hello from kdeconnectd")).then_some(()));
    let file = place.0.join("from-kde.txt");
    std::fs::write(&file, "bytes from kdeconnectd\n".repeat(5000)).unwrap();
    eprintln!("{}", cli(&["-d", &me, "--share", file.to_str().unwrap()]));
    watch.until("its file", |_, seen| seen.iter().any(|x| matches!(x, Seen::Tell(t, _) if t.ends_with("sent you a file"))).then_some(()));
    assert_eq!(std::fs::read(place.0.join("Downloads/from-kde.txt")).unwrap(), std::fs::read(&file).unwrap());
    cli(&["-d", &me, "--share-text", "a note from kdeconnectd"]);
    watch.until("its text", |_, seen| seen.contains(&Seen::Clipboard("a note from kdeconnectd".into())).then_some(()));
    let ours_file = place.0.join("to-kde.bin");
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&ours_file, &bytes).unwrap();
    events.send(Event::Send(kde.clone(), vec![ours_file])).unwrap();
    watch.until("sent", |_, seen| seen.iter().any(|x| matches!(x, Seen::Tell(t, _) if t.starts_with("Sent to"))).then_some(()));
    let home = std::env::var("HOME").unwrap();
    let got = watch.until("in its Downloads", |_, _| std::fs::read(format!("{home}/Downloads/to-kde.bin")).ok().filter(|b| b.len() == bytes.len()));
    assert_eq!(got, bytes);
    busctl(&["call", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "unpair"]);
    watch.until("unpaired", |s, _| s.phones.iter().any(|p| p.id == kde && !p.paired).then_some(()));
    // Changing `Wanted` drops every connection first.
    events.send(Event::Wanted(Wanted { on: true, clipboard: false, ..Wanted::default() })).unwrap();
    watch.until("let go", |s, _| s.phones.iter().all(|p| !p.connected).then_some(()));
    let our_port = watch.status.lock().unwrap().port.unwrap();
    let sock = UdpSocket::bind((ours, 0)).unwrap();
    let mut me_said = Identity { id: me.clone(), name: "Adas Laptop".into(), kind: "laptop".into(), version: 8, ..Default::default() };
    (me_said.incoming, me_said.outgoing) = proto::capabilities(true, false, true, true);
    sock.send_to(me_said.packet(Some(our_port), None).line(1).as_bytes(), (theirs, 1716)).unwrap();
    watch.until("connected again", |s, _| s.phones.iter().any(|p| p.id == kde && p.connected).then_some(()));
    busctl(&["call", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "requestPairing"]);
    let theirs_code = watch.until("its request", |s, _| s.phones.iter().find(|p| p.id == kde)?.pairing.clone().filter(|p| p.theirs)).code;
    watch.until("its own request", |_, _| busctl(&["call", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "isPairRequested"]).contains("true").then_some(()));
    let said = busctl(&["get-property", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "verificationKey"]);
    assert!(said.contains(&theirs_code), "codes differ: {theirs_code} vs {said}");
    events.send(Event::Accept(kde.clone())).unwrap();
    watch.until("paired again", |_, _| busctl(&["get-property", "org.kde.kdeconnect.daemon", &path, "org.kde.kdeconnect.device", "isPaired"]).contains("true").then_some(()));
    eprintln!("kdeconnectd and nami-desktop: all good");
    events.send(Event::Stop).unwrap();
}

/// Manual testing: `NAMI_PHONE_FAKE=<port>` of a desktop started with `NAMI_PHONE_TEST_PORT`.
#[test]
#[ignore]
fn fake_phone_for_the_desktop() {
    let Some(port) = std::env::var("NAMI_PHONE_FAKE").ok().and_then(|p| p.parse::<u16>().ok()) else { return };
    let stay: u64 = std::env::var("NAMI_PHONE_FAKE_FOR").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    let status = crate::phone::read();
    let mut phone = FakePhone::connect(PHONE, port, &status.id);
    phone.send(Packet::new(proto::PAIR, json!({ "pair": true, "timestamp": now_s() })));
    eprintln!("asked to pair");
    phone.sock.set_read_timeout(Some(Duration::from_secs(600))).unwrap();
    loop {
        let p = phone.expect(proto::PAIR);
        if p.bool("pair") {
            break;
        }
    }
    eprintln!("paired");
    phone.send(Packet::new(proto::BATTERY, json!({ "currentCharge": 82, "isCharging": false, "thresholdEvent": 0 })));
    std::thread::sleep(Duration::from_secs(2));
    phone.send(Packet::new(proto::NOTIFICATION, json!({ "id": "0|org.thoughtcrime.securesms|1", "appName": "Signal", "title": "Grace Hopper", "text": "Lunch at 12:30? I found the bug, it was a moth.", "isClearable": true })));
    std::thread::sleep(Duration::from_secs(1));
    phone.send(Packet::new(proto::NOTIFICATION, json!({ "id": "0|com.google.android.calendar|2", "appName": "Calendar", "title": "Design review", "text": "In 10 minutes · Room 4", "isClearable": true })));
    let until = Instant::now() + Duration::from_secs(stay);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn only_web_pages_and_emails_open() {
    for url in ["https://namios.dev", "http://example.org/a?b=c", "HTTPS://EXAMPLE.ORG", "mailto:ada@example.org"] {
        assert!(super::opens(url), "{url}");
    }
    for url in ["file:///etc/passwd", "javascript:alert(1)", "smb://nas/share", "ssh://host", "steam://run/1", "https:", "https:x", "mailto:", "/etc/passwd", "--help", "https://a b", "https://a\nb", ""] {
        assert!(!super::opens(url), "{url:?}");
    }
}
