//! KDE Connect networking on background threads: the `Hub` tracks phones and acts on their
//! packets; listeners on UDP 1716 and TCP from 1716; one thread per connection and transfer.
//! Protocol 8: the side that heard the announcement connects and sends its identity in plain
//! text, then TLS with roles reversed. Paired phones must present their pinned certificate.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{ClientConfig, ClientConnection, ConnectionCommon, DigitallySignedStruct, DistinguishedName, ServerConfig, ServerConnection, SideData, SignatureScheme, StreamOwned};
use serde_json::json;

use super::cert;
use super::proto::{self, Identity, Noted, Packet};
use crate::phone::{Pairing, Phone, Status, Wanted};

#[derive(Clone, Copy, Debug)]
pub struct Ports {
    /// 0 disables UDP (tests).
    pub udp: u16,
    pub tcp: (u16, u16),
    pub files: (u16, u16),
}

pub const PORTS: Ports = Ports { udp: 1716, tcp: (1716, 1764), files: (1739, 1764) };

const PAIRING_FOR: Duration = Duration::from_secs(30);
const ANNOUNCE_EVERY: Duration = Duration::from_secs(60);
const FETCH_WAIT: Duration = Duration::from_secs(60);

pub trait World: Send + 'static {
    fn changed(&mut self, status: &Status);
    /// Returns the local notification id.
    fn notify(&mut self, phone: &str, n: &proto::Notification, icon: Option<&Path>, replaces: Option<u32>) -> Option<u32>;
    fn unnotify(&mut self, id: u32);
    fn tell(&mut self, title: &str, body: &str, file: Option<&Path>);
    fn set_clipboard(&mut self, text: &str);
    fn open_url(&mut self, url: &str);
}

pub enum Event {
    Discovered { addr: IpAddr, port: u16, id: String, version: i64 },
    Linked { link: u64, who: Identity, cert: Vec<u8>, addr: IpAddr, send: Sender<Packet> },
    Packet { link: u64, packet: Packet },
    Unlinked { link: u64 },
    /// `path` is `None` on failure.
    Icon { device: String, note: proto::Notification, path: Option<PathBuf> },
    Received { device: String, name: String, result: Result<PathBuf, String> },
    Sent { device: String, sent: usize, failed: Vec<String> },
    Listening(Result<u16, String>),
    Pair(String),
    Accept(String),
    Decline(String),
    Unpair(String),
    Ring(String),
    Send(String, Vec<PathBuf>),
    Copied(String),
    /// Local id.
    Dismissed(u32),
    Wanted(Wanted),
    Look,
    Tick,
    Stop,
}

static LINKS: AtomicU64 = AtomicU64::new(1);

type Trusted = Arc<Mutex<HashMap<String, Vec<u8>>>>;

#[derive(Clone)]
pub struct Me {
    pub identity: Identity,
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
struct Kept {
    id: String,
    name: String,
    kind: String,
    cert: String,
    #[serde(default)]
    version: i64,
}

pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn me(&self, name: &str, kind: &str) -> Result<Me, String> {
        let (key_file, cert_file) = (self.dir.join("key.der"), self.dir.join("certificate.der"));
        let (key, cert) = match (std::fs::read(&key_file), std::fs::read(&cert_file)) {
            (Ok(k), Ok(c)) if cert::common_name(&c).is_some_and(|id| proto::valid_id(&id)) => (k, c),
            _ => {
                let mut random = [0u8; 16];
                ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut random).map_err(|_| "no random numbers")?;
                let id = proto::new_id(random);
                let made = cert::make(&id, now_s())?;
                std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
                write_private(&key_file, &made.key)?;
                std::fs::write(&cert_file, &made.cert).map_err(|e| e.to_string())?;
                (made.key, made.cert)
            }
        };
        let id = cert::common_name(&cert).unwrap_or_default();
        Ok(Me { identity: Identity { id, name: proto::clean_name(name), kind: kind.into(), version: proto::VERSION, ..Default::default() }, cert, key })
    }

    fn paired(&self) -> Vec<Kept> {
        std::fs::read_to_string(self.dir.join("paired.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn keep(&self, list: &[Kept]) {
        let _ = std::fs::create_dir_all(&self.dir);
        if let Ok(text) = serde_json::to_string_pretty(list) {
            let _ = write_private(&self.dir.join("paired.json"), text.as_bytes());
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let part = path.with_extension("part");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part).map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&part, path).map_err(|e| e.to_string())
}

pub fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// ---------------------------------------------------------------------------------------------
// TLS: any certificate passes the handshake; a paired phone's is checked against the pin after
// it sends its identity.

#[derive(Debug)]
struct AnyCert(Arc<rustls::crypto::CryptoProvider>);

impl AnyCert {
    fn schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
    fn tls12(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn tls13(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
}

impl ServerCertVerifier for AnyCert {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.tls12(m, c, d)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.tls13(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

impl ClientCertVerifier for AnyCert {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.tls12(m, c, d)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.tls13(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

#[derive(Clone)]
pub struct Tls {
    client: Arc<ClientConfig>,
    server: Arc<ServerConfig>,
}

impl Tls {
    pub fn new(me: &Me) -> Result<Tls, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(AnyCert(provider.clone()));
        let chain = || vec![CertificateDer::from(me.cert.clone())];
        let key = || PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(me.key.clone()));
        let client = ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(verifier.clone())
            .with_client_auth_cert(chain(), key())
            .map_err(|e| e.to_string())?;
        let server = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_client_cert_verifier(verifier)
            .with_single_cert(chain(), key())
            .map_err(|e| e.to_string())?;
        Ok(Tls { client: Arc::new(client), server: Arc::new(server) })
    }

    fn as_client(&self, sock: TcpStream, addr: IpAddr) -> Result<StreamOwned<ClientConnection, TcpStream>, String> {
        let conn = ClientConnection::new(self.client.clone(), ServerName::IpAddress(addr.into())).map_err(|e| e.to_string())?;
        handshake(StreamOwned::new(conn, sock))
    }

    fn as_server(&self, sock: TcpStream) -> Result<StreamOwned<ServerConnection, TcpStream>, String> {
        let conn = ServerConnection::new(self.server.clone()).map_err(|e| e.to_string())?;
        handshake(StreamOwned::new(conn, sock))
    }
}

fn handshake<C, S>(mut s: StreamOwned<C, TcpStream>) -> Result<StreamOwned<C, TcpStream>, String>
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>>,
    S: SideData,
{
    let _ = s.sock.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = s.sock.set_write_timeout(Some(Duration::from_secs(10)));
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock).map_err(|e| format!("TLS: {e}"))?;
    }
    Ok(s)
}

fn peer_cert<C, S>(s: &StreamOwned<C, TcpStream>) -> Option<Vec<u8>>
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>>,
    S: SideData,
{
    s.conn.peer_certificates()?.first().map(|c| c.as_ref().to_vec())
}

#[derive(Default)]
struct Lines(Vec<u8>);

impl Lines {
    fn take(&mut self) -> Option<String> {
        let at = self.0.iter().position(|b| *b == b'\n')?;
        let line: Vec<u8> = self.0.drain(..=at).collect();
        Some(String::from_utf8_lossy(&line).trim().to_string())
    }
}

/// A byte at a time, so no TLS bytes after it are consumed.
fn plain_line(sock: &mut TcpStream) -> Option<String> {
    let mut line = Vec::new();
    let mut byte = [0u8];
    while line.len() < proto::MAX_IDENTITY {
        match sock.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => return Some(String::from_utf8_lossy(&line).into_owned()),
            Ok(1) => line.push(byte[0]),
            _ => return None,
        }
    }
    None
}

/// `None` if the buffer exceeds `limit` bytes or the stream ends.
fn tls_line<C, S>(s: &mut StreamOwned<C, TcpStream>, lines: &mut Lines, limit: usize) -> Option<String>
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>>,
    S: SideData,
{
    let mut buf = [0u8; 4096];
    loop {
        if let Some(line) = lines.take() {
            return Some(line);
        }
        if lines.0.len() > limit {
            return None;
        }
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return None,
            Ok(n) => lines.0.extend_from_slice(&buf[..n]),
        }
    }
}

// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
struct Net {
    me: Me,
    tls: Tls,
    trusted: Trusted,
    events: Sender<Event>,
    ports: Ports,
    tcp_port: Arc<Mutex<Option<u16>>>,
}

impl Net {
    fn listen_tcp(&self) {
        let net = self.clone();
        std::thread::spawn(move || {
            let (lo, hi) = net.ports.tcp;
            let Some((listener, port)) = (lo..=hi).find_map(|p| TcpListener::bind((Ipv4Addr::UNSPECIFIED, p)).ok().map(|l| (l, p))) else {
                let _ = net.events.send(Event::Listening(Err("Another app is using KDE Connect's ports.".into())));
                return;
            };
            *net.tcp_port.lock().unwrap() = Some(port);
            let _ = net.events.send(Event::Listening(Ok(port)));
            for stream in listener.incoming().flatten() {
                let net = net.clone();
                std::thread::spawn(move || {
                    if let Err(e) = net.accepted(stream) {
                        eprintln!("nami-desktop: phone: {e}");
                    }
                });
            }
        });
    }

    fn listen_udp(&self) {
        if self.ports.udp == 0 {
            return;
        }
        let net = self.clone();
        std::thread::spawn(move || {
            let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, net.ports.udp)) else {
                let _ = net.events.send(Event::Listening(Err("Another app is using KDE Connect's port.".into())));
                return;
            };
            let mut buf = vec![0u8; 65536];
            while let Ok((n, from)) = sock.recv_from(&mut buf) {
                let Some(p) = Packet::parse(&String::from_utf8_lossy(&buf[..n])) else { continue };
                let Some(who) = Identity::of(&p) else { continue };
                if who.id == net.me.identity.id {
                    continue;
                }
                let Some(port) = who.tcp_port else { continue };
                let addr = match from.ip() {
                    IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
                    v4 => v4,
                };
                let _ = net.events.send(Event::Discovered { addr, port, id: who.id, version: who.version });
            }
        });
    }

    fn announce(&self, to: Option<IpAddr>) {
        if self.ports.udp == 0 {
            return;
        }
        let port = *self.tcp_port.lock().unwrap();
        let Some(port) = port else { return };
        let line = self.me.identity.packet(Some(port), None).line(now_ms());
        let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else { return };
        let _ = sock.set_broadcast(true);
        let targets: Vec<IpAddr> = match to {
            Some(a) => vec![a],
            None => {
                let mut all = broadcast_addresses();
                all.push(IpAddr::V4(Ipv4Addr::BROADCAST));
                all
            }
        };
        for addr in targets {
            let _ = sock.send_to(line.as_bytes(), SocketAddr::new(addr, self.ports.udp));
        }
    }

    fn accepted(&self, mut sock: TcpStream) -> Result<(), String> {
        let addr = sock.peer_addr().map_err(|e| e.to_string())?.ip();
        let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
        let line = plain_line(&mut sock).ok_or("no identity")?;
        let who = Packet::parse(&line).and_then(|p| Identity::of(&p)).ok_or("not an identity")?;
        if who.target.as_deref().is_some_and(|t| t != self.me.identity.id) || who.version < 8 {
            return Err(format!("{} isn't for this computer, or is too old", who.id));
        }
        let _ = sock.set_nodelay(true);
        let s = self.tls.as_client(sock, addr)?;
        self.secured(s, who.id, addr)
    }

    fn connect(&self, addr: IpAddr, port: u16, id: String, version: i64) {
        let net = self.clone();
        std::thread::spawn(move || {
            let run = || -> Result<(), String> {
                let mut sock = TcpStream::connect_timeout(&SocketAddr::new(addr, port), Duration::from_secs(5)).map_err(|e| e.to_string())?;
                let _ = sock.set_nodelay(true);
                let first = net.me.identity.packet(None, Some((&id, version)));
                sock.write_all(first.line(now_ms()).as_bytes()).map_err(|e| e.to_string())?;
                let s = net.tls.as_server(sock)?;
                net.secured(s, id, addr)
            };
            if let Err(e) = run() {
                eprintln!("nami-desktop: phone at {addr}: {e}");
            }
        });
    }

    fn secured<C, S>(&self, mut s: StreamOwned<C, TcpStream>, id: String, addr: IpAddr) -> Result<(), String>
    where
        C: DerefMut + Deref<Target = ConnectionCommon<S>>,
        S: SideData,
    {
        let cert = peer_cert(&s).ok_or("no certificate")?;
        s.write_all(self.me.identity.packet(None, None).line(now_ms()).as_bytes()).map_err(|e| e.to_string())?;
        let _ = s.flush();
        let mut lines = Lines::default();
        let line = tls_line(&mut s, &mut lines, proto::MAX_IDENTITY).ok_or("no identity inside")?;
        let who = Packet::parse(&line).and_then(|p| Identity::of(&p)).ok_or("not an identity inside")?;
        if who.id != id {
            return Err(format!("said {id}, then {}", who.id));
        }
        if cert::common_name(&cert).as_deref() != Some(id.as_str()) {
            return Err(format!("{id}'s certificate is someone else's"));
        }
        let pinned = self.trusted.lock().unwrap().get(&id).cloned();
        if pinned.is_some_and(|c| c != cert) {
            return Err(format!("{id}'s certificate isn't the one it paired with"));
        }
        let link = LINKS.fetch_add(1, Ordering::Relaxed);
        let (send, outgoing) = channel();
        let _ = self.events.send(Event::Linked { link, who, cert, addr, send });
        hold(s, lines, outgoing, link, &self.events);
        let _ = self.events.send(Event::Unlinked { link });
        Ok(())
    }
}

fn hold<C, S>(mut s: StreamOwned<C, TcpStream>, mut lines: Lines, outgoing: Receiver<Packet>, link: u64, events: &Sender<Event>)
where
    C: DerefMut + Deref<Target = ConnectionCommon<S>>,
    S: SideData,
{
    keep_alive(&s.sock);
    let _ = s.sock.set_read_timeout(Some(Duration::from_millis(150)));
    let mut buf = vec![0u8; 16384];
    loop {
        while let Some(line) = lines.take() {
            if let Some(packet) = Packet::parse(&line) {
                let _ = events.send(Event::Packet { link, packet });
            }
        }
        loop {
            match outgoing.try_recv() {
                Ok(p) => {
                    if let Err(e) = s.write_all(p.line(now_ms()).as_bytes()).and_then(|()| s.flush()) {
                        eprintln!("nami-desktop: phone: a connection ended: {e}");
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    s.conn.send_close_notify();
                    let _ = s.flush();
                    return;
                }
            }
        }
        match s.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                lines.0.extend_from_slice(&buf[..n]);
                if lines.0.len() > 16 << 20 {
                    return;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            // Phones often drop the connection without TLS close_notify.
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => return,
            Err(e) => {
                eprintln!("nami-desktop: phone: a connection ended: {e}");
                return;
            }
        }
    }
}

/// Notices a vanished phone (Wi-Fi off) within about a minute.
fn keep_alive(sock: &TcpStream) {
    use std::os::fd::AsRawFd;
    let fd = sock.as_raw_fd();
    let set = |level: i32, name: i32, value: i32| unsafe {
        libc::setsockopt(fd, level, name, (&raw const value).cast(), std::mem::size_of::<i32>() as libc::socklen_t);
    };
    set(libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, 30);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, 10);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPCNT, 3);
    set(libc::IPPROTO_TCP, libc::TCP_USER_TIMEOUT, 60_000);
}

fn broadcast_addresses() -> Vec<IpAddr> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list`, freed below; each address is read per its family.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut at = list;
        while !at.is_null() {
            let i = &*at;
            let up = i.ifa_flags & (libc::IFF_UP as u32) != 0;
            let broadcast = i.ifa_flags & (libc::IFF_BROADCAST as u32) != 0;
            let addr = i.ifa_ifu;
            if up && broadcast && !addr.is_null() && (*addr).sa_family as i32 == libc::AF_INET {
                let sin = &*(addr as *const libc::sockaddr_in);
                let a = IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
                if !out.contains(&a) {
                    out.push(a);
                }
            }
            at = i.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    out
}

// ---------------------------------------------------------------------------------------------

/// Via a hidden `.part` file. `size` < 0: unknown, read until EOF.
fn fetch(tls: &Tls, addr: IpAddr, port: u16, size: i64, cert: &[u8], to: &Path) -> Result<(), String> {
    let sock = TcpStream::connect_timeout(&SocketAddr::new(addr, port), Duration::from_secs(10)).map_err(|e| e.to_string())?;
    let mut s = tls.as_client(sock, addr)?;
    if peer_cert(&s).as_deref() != Some(cert) {
        return Err("the phone's certificate changed".into());
    }
    let _ = s.sock.set_read_timeout(Some(Duration::from_secs(30)));
    let part = to.with_file_name(format!(".{}.part", to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut got: i64 = 0;
    loop {
        if size >= 0 && got >= size {
            break;
        }
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                got += n as i64;
            }
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                return Err(e.to_string());
            }
        }
    }
    if size >= 0 && got < size {
        let _ = std::fs::remove_file(&part);
        return Err(format!("only {got} of {size} bytes came"));
    }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// Streams to the first connection that presents the phone's certificate.
fn serve(tls: &Tls, ports: Ports, send: &Sender<Packet>, mut packet: Packet, file: &Path, cert: &[u8]) -> Result<(), String> {
    let (lo, hi) = ports.files;
    let (listener, port) = (lo..=hi).find_map(|p| TcpListener::bind((Ipv4Addr::UNSPECIFIED, p)).ok().map(|l| (l, p))).ok_or("no free port")?;
    let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    packet.payload_size = Some(size as i64);
    packet.transfer_port = Some(port);
    send.send(packet).map_err(|_| "the phone's gone")?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let until = Instant::now() + FETCH_WAIT;
    let sock = loop {
        match listener.accept() {
            Ok((sock, _)) => break sock,
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let _ = sock.set_nonblocking(false);
    let mut s = tls.as_server(sock)?;
    if peer_cert(&s).as_deref() != Some(cert) {
        return Err("someone else came for it".into());
    }
    let _ = s.sock.set_write_timeout(Some(Duration::from_secs(30)));
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        s.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    s.conn.send_close_notify();
    s.flush().map_err(|e| e.to_string())
}

/// Only http(s) and mailto, never files or other schemes xdg-open would pass on.
pub fn opens(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    let scheme = scheme.to_ascii_lowercase();
    let web = (scheme == "http" || scheme == "https") && rest.starts_with("//") && rest.len() > 2;
    (web || (scheme == "mailto" && !rest.is_empty())) && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} {n}{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

// ---------------------------------------------------------------------------------------------

struct Device {
    who: Identity,
    cert: Option<Vec<u8>>,
    addr: Option<IpAddr>,
    link: Option<(u64, Sender<Packet>)>,
    paired: bool,
    pairing: Option<(Instant, i64, bool)>,
    /// Only a connection with it can complete the pairing.
    pairing_cert: Option<Vec<u8>>,
    battery: Option<(u8, bool)>,
    notes: HashMap<String, u32>,
}

impl Device {
    fn send(&self, p: Packet) -> bool {
        self.link.as_ref().is_some_and(|(_, s)| s.send(p).is_ok())
    }
}

pub struct Hub<W: World> {
    world: W,
    net: Net,
    store: Store,
    downloads: PathBuf,
    icons: PathBuf,
    wanted: Wanted,
    devices: HashMap<String, Device>,
    problem: Option<String>,
    listening: bool,
    last_announce: Option<Instant>,
    /// Not echoed back when it shows up as copied here.
    from_phone: Option<String>,
    last_status: Option<Status>,
}

pub struct Setup {
    pub store: Store,
    pub name: String,
    pub kind: String,
    pub ports: Ports,
    pub downloads: PathBuf,
    pub icons: PathBuf,
    pub wanted: Wanted,
}

pub fn start<W: World>(setup: Setup, world: W) -> Result<Sender<Event>, String> {
    let (events, heard) = channel();
    let mut me = setup.store.me(&setup.name, &setup.kind)?;
    let w = setup.wanted;
    (me.identity.incoming, me.identity.outgoing) = proto::capabilities(w.notifications, w.clipboard, w.files, w.battery);
    let tls = Tls::new(&me)?;
    let trusted: Trusted = Arc::new(Mutex::new(HashMap::new()));
    let net = Net { me, tls, trusted, events: events.clone(), ports: setup.ports, tcp_port: Arc::new(Mutex::new(None)) };
    let mut hub = Hub {
        world,
        net,
        store: setup.store,
        downloads: setup.downloads,
        icons: setup.icons,
        wanted: setup.wanted,
        devices: HashMap::new(),
        problem: None,
        listening: false,
        last_announce: None,
        from_phone: None,
        last_status: None,
    };
    hub.load();
    hub.net.listen_tcp();
    hub.net.listen_udp();
    let ticks = events.clone();
    std::thread::spawn(move || {
        while ticks.send(Event::Tick).is_ok() {
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    std::thread::spawn(move || hub.run(heard));
    Ok(events)
}

impl<W: World> Hub<W> {
    fn load(&mut self) {
        let mut trusted = self.net.trusted.lock().unwrap();
        for k in self.store.paired() {
            let Ok(cert) = base64::engine::general_purpose::STANDARD.decode(&k.cert) else { continue };
            trusted.insert(k.id.clone(), cert.clone());
            let who = Identity { id: k.id.clone(), name: k.name, kind: k.kind, version: k.version, ..Default::default() };
            self.devices.insert(k.id, Device { who, cert: Some(cert), addr: None, link: None, paired: true, pairing: None, pairing_cert: None, battery: None, notes: HashMap::new() });
        }
    }

    fn keep(&mut self) {
        let list: Vec<Kept> = self.devices.values().filter(|d| d.paired).filter_map(|d| {
            Some(Kept { id: d.who.id.clone(), name: d.who.name.clone(), kind: d.who.kind.clone(), cert: base64::engine::general_purpose::STANDARD.encode(d.cert.as_ref()?), version: d.who.version })
        }).collect();
        let mut trusted = self.net.trusted.lock().unwrap();
        trusted.clear();
        for d in self.devices.values().filter(|d| d.paired) {
            if let Some(c) = &d.cert {
                trusted.insert(d.who.id.clone(), c.clone());
            }
        }
        drop(trusted);
        self.store.keep(&list);
    }

    fn run(mut self, heard: Receiver<Event>) {
        self.publish();
        loop {
            match heard.recv_timeout(Duration::from_secs(5)) {
                Ok(Event::Stop) => break,
                Ok(e) => self.heard(e),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.publish();
        }
        self.devices.clear();
        let mut gone = Status { name: self.net.me.identity.name.clone(), id: self.net.me.identity.id.clone(), ..Default::default() };
        gone.running = false;
        self.world.changed(&gone);
    }

    pub fn status(&self) -> Status {
        let mut phones: Vec<Phone> = self.devices.values().filter(|d| d.paired || d.link.is_some()).map(|d| Phone {
            id: d.who.id.clone(),
            name: if d.who.name.is_empty() { "Phone".into() } else { d.who.name.clone() },
            kind: d.who.kind.clone(),
            paired: d.paired,
            connected: d.link.is_some(),
            battery: d.battery.map(|b| b.0),
            charging: d.battery.is_some_and(|b| b.1),
            pairing: d.pairing.map(|(_, timestamp, theirs)| Pairing { code: self.code(d, timestamp), theirs }),
            can_ring: d.who.incoming.iter().any(|c| c == proto::FIND_MY_PHONE),
            can_share: d.who.incoming.iter().any(|c| c == proto::SHARE),
        }).collect();
        phones.sort_by_key(|p| (!p.paired, !matches!(p.kind.as_str(), "phone" | "tablet"), p.name.to_lowercase()));
        Status { running: self.listening, problem: self.problem.clone(), name: self.net.me.identity.name.clone(), id: self.net.me.identity.id.clone(), phones, files: self.wanted.files, port: *self.net.tcp_port.lock().unwrap() }
    }

    fn code(&self, d: &Device, timestamp: i64) -> String {
        let ours = cert::public_key(&self.net.me.cert).unwrap_or_default();
        let theirs = d.cert.as_deref().and_then(cert::public_key).unwrap_or_default();
        cert::verification_key(&ours, &theirs, timestamp)
    }

    fn publish(&mut self) {
        let now = self.status();
        if self.last_status.as_ref() != Some(&now) {
            self.world.changed(&now);
            self.last_status = Some(now);
        }
    }

    fn device_of(&self, link: u64) -> Option<String> {
        self.devices.values().find(|d| d.link.as_ref().is_some_and(|(l, _)| *l == link)).map(|d| d.who.id.clone())
    }

    fn heard(&mut self, e: Event) {
        match e {
            Event::Listening(Ok(_)) => {
                self.listening = true;
                self.problem = None;
                self.announce(None);
            }
            Event::Listening(Err(why)) => self.problem = Some(why),
            Event::Discovered { addr, port, id, version } => {
                if version < 8 || !(self.net.ports.tcp.0..=self.net.ports.tcp.1).contains(&port) {
                    return;
                }
                if self.devices.get(&id).is_some_and(|d| d.link.is_some()) {
                    return;
                }
                self.net.connect(addr, port, id, version);
            }
            Event::Linked { link, who, cert, addr, send } => self.linked(link, who, cert, addr, send),
            Event::Unlinked { link } => {
                if let Some(id) = self.device_of(link) {
                    let d = self.devices.get_mut(&id).expect("found");
                    d.link = None;
                    d.pairing = None;
                    d.battery = None;
                    if !d.paired {
                        self.devices.remove(&id);
                    }
                }
            }
            Event::Packet { link, packet } => {
                if let Some(id) = self.device_of(link) {
                    self.packet(&id, packet);
                }
            }
            Event::Icon { device, note, path } => self.show(&device, &note, path.as_deref()),
            Event::Received { device, name, result } => {
                let phone = self.name_of(&device);
                match result {
                    Ok(path) => {
                        let shown = path.file_name().map_or(name, |n| n.to_string_lossy().into_owned());
                        self.world.tell(&format!("{phone} sent you a file"), &format!("“{shown}” is in Downloads."), Some(&path));
                    }
                    Err(why) => {
                        eprintln!("nami-desktop: phone: {name}: {why}");
                        self.world.tell(&format!("Couldn't receive a file from {phone}"), &format!("“{name}” didn't arrive."), None);
                    }
                }
            }
            Event::Sent { device, sent, failed } => {
                let phone = self.name_of(&device);
                if failed.is_empty() {
                    let what = if sent == 1 { "1 file".to_string() } else { format!("{sent} files") };
                    self.world.tell(&format!("Sent to {phone}"), &format!("{what} sent."), None);
                } else {
                    self.world.tell(&format!("Couldn't send to {phone}"), &format!("“{}” wasn't sent. Make sure KDE Connect is open on the phone.", failed.join("”, “")), None);
                }
            }
            Event::Pair(id) => self.pair(&id),
            Event::Accept(id) => self.accept(&id),
            Event::Decline(id) => self.decline(&id),
            Event::Unpair(id) => self.unpair(&id, true),
            Event::Ring(id) => {
                if let Some(d) = self.devices.get(&id).filter(|d| d.paired) {
                    d.send(Packet::new(proto::FIND_MY_PHONE, json!({})));
                }
            }
            Event::Send(id, files) => self.send_files(&id, files),
            Event::Copied(text) => {
                if !self.wanted.clipboard || text.is_empty() || self.from_phone.as_deref() == Some(text.as_str()) {
                    return;
                }
                self.from_phone = None;
                let p = Packet::new(proto::CLIPBOARD, json!({ "content": text }));
                for d in self.devices.values().filter(|d| d.paired) {
                    d.send(p.clone());
                }
            }
            Event::Dismissed(local) => {
                let found = self.devices.values_mut().find_map(|d| {
                    let phone_id = d.notes.iter().find(|(_, l)| **l == local).map(|(p, _)| p.clone())?;
                    d.notes.remove(&phone_id);
                    Some((d.link.clone(), phone_id))
                });
                if let Some((Some((_, send)), phone_id)) = found {
                    let _ = send.send(Packet::new(proto::NOTIFICATION_REQUEST, json!({ "cancel": phone_id })));
                }
            }
            Event::Wanted(w) => {
                let before = self.wanted;
                self.wanted = w;
                if (before.notifications, before.clipboard, before.files, before.battery) != (w.notifications, w.clipboard, w.files, w.battery) {
                    (self.net.me.identity.incoming, self.net.me.identity.outgoing) = proto::capabilities(w.notifications, w.clipboard, w.files, w.battery);
                    // Capabilities are only exchanged on connect, so reconnect to renegotiate.
                    for d in self.devices.values_mut() {
                        d.link = None;
                    }
                    self.devices.retain(|_, d| d.paired);
                    self.announce(None);
                }
                if before.battery && !w.battery {
                    for d in self.devices.values_mut() {
                        d.battery = None;
                    }
                }
            }
            Event::Look => self.announce(None),
            Event::Tick => {
                let now = Instant::now();
                let mut timed_out = Vec::new();
                for d in self.devices.values_mut() {
                    if d.pairing.is_some_and(|(since, ..)| now.duration_since(since) > PAIRING_FOR) {
                        d.pairing = None;
                        timed_out.push(d.who.id.clone());
                    }
                }
                for id in timed_out {
                    if let Some(d) = self.devices.get(&id) {
                        d.send(Packet::new(proto::PAIR, json!({ "pair": false })));
                    }
                }
                if self.devices.values().any(|d| d.paired && d.link.is_none()) && self.last_announce.is_none_or(|at| now.duration_since(at) > ANNOUNCE_EVERY) {
                    self.announce(None);
                }
            }
            Event::Stop => {}
        }
    }

    fn announce(&mut self, to: Option<IpAddr>) {
        self.last_announce = Some(Instant::now());
        let net = self.net.clone();
        std::thread::spawn(move || net.announce(to));
    }

    fn name_of(&self, id: &str) -> String {
        self.devices.get(id).map_or_else(|| "Phone".into(), |d| d.who.name.clone())
    }

    fn linked(&mut self, link: u64, who: Identity, cert: Vec<u8>, addr: IpAddr, send: Sender<Packet>) {
        let id = who.id.clone();
        let d = self.devices.entry(id.clone()).or_insert_with(|| Device { who: who.clone(), cert: None, addr: None, link: None, paired: false, pairing: None, pairing_cert: None, battery: None, notes: HashMap::new() });
        if !d.paired && d.pairing_cert.as_ref().is_some_and(|c| *c != cert) {
            d.pairing = None;
            d.pairing_cert = None;
        }
        d.who = who;
        d.cert = Some(cert);
        d.addr = Some(addr);
        d.link = Some((link, send));
        if !d.paired {
            return;
        }
        self.keep();
        let d = &self.devices[&id];
        if self.wanted.battery {
            d.send(Packet::new(proto::BATTERY_REQUEST, json!({ "request": true })));
        }
        if self.wanted.notifications {
            d.send(Packet::new(proto::NOTIFICATION_REQUEST, json!({ "request": true })));
        }
    }

    fn pair(&mut self, id: &str) {
        let Some(d) = self.devices.get_mut(id) else { return };
        if d.paired || d.link.is_none() {
            return;
        }
        if d.pairing.is_some_and(|p| p.2) {
            return self.accept(id);
        }
        let timestamp = now_s();
        d.pairing = Some((Instant::now(), timestamp, false));
        d.pairing_cert = d.cert.clone();
        d.send(Packet::new(proto::PAIR, json!({ "pair": true, "timestamp": timestamp })));
    }

    fn accept(&mut self, id: &str) {
        let Some(d) = self.devices.get_mut(id) else { return };
        if !d.pairing.is_some_and(|p| p.2) {
            return;
        }
        d.pairing = None;
        if d.pairing_cert.take() != d.cert {
            return;
        }
        if d.send(Packet::new(proto::PAIR, json!({ "pair": true }))) {
            d.paired = true;
            self.keep();
            self.paired_now(id);
        }
    }

    fn decline(&mut self, id: &str) {
        let Some(d) = self.devices.get_mut(id) else { return };
        if d.pairing.take().is_some() {
            d.send(Packet::new(proto::PAIR, json!({ "pair": false })));
        }
    }

    fn unpair(&mut self, id: &str, tell_it: bool) {
        let Some(d) = self.devices.get_mut(id) else { return };
        if tell_it {
            d.send(Packet::new(proto::PAIR, json!({ "pair": false })));
        }
        d.paired = false;
        d.pairing = None;
        d.battery = None;
        let notes: Vec<u32> = d.notes.drain().map(|(_, l)| l).collect();
        if d.link.is_none() {
            self.devices.remove(id);
        }
        for n in notes {
            self.world.unnotify(n);
        }
        self.keep();
    }

    fn paired_now(&mut self, id: &str) {
        let Some(d) = self.devices.get(id) else { return };
        if self.wanted.battery {
            d.send(Packet::new(proto::BATTERY_REQUEST, json!({ "request": true })));
        }
        if self.wanted.notifications {
            d.send(Packet::new(proto::NOTIFICATION_REQUEST, json!({ "request": true })));
        }
    }

    fn packet(&mut self, id: &str, p: Packet) {
        if p.kind == proto::PAIR {
            return self.pair_packet(id, &p);
        }
        let Some(d) = self.devices.get(id) else { return };
        if !d.paired {
            d.send(Packet::new(proto::PAIR, json!({ "pair": false })));
            return;
        }
        match p.kind.as_str() {
            proto::PING => {
                let name = d.who.name.clone();
                let said = p.str("message").unwrap_or("Ping!").to_string();
                self.world.tell(&name, &said, None);
            }
            proto::BATTERY if self.wanted.battery => {
                let charge = p.int("currentCharge").filter(|c| (0..=100).contains(c)).map(|c| c as u8);
                let charging = p.bool("isCharging");
                let name = d.who.name.clone();
                let d = self.devices.get_mut(id).expect("there");
                d.battery = charge.map(|c| (c, charging));
                if p.int("thresholdEvent") == Some(1) && !charging {
                    self.world.tell(&format!("{name}'s battery is low"), &format!("{}% left.", charge.unwrap_or(0)), None);
                }
            }
            proto::CLIPBOARD | proto::CLIPBOARD_CONNECT if self.wanted.clipboard => {
                // Ignore the clipboard a phone sends on connect without a timestamp.
                if p.kind == proto::CLIPBOARD_CONNECT && p.int("timestamp").unwrap_or(0) == 0 {
                    return;
                }
                if let Some(text) = p.str("content").filter(|t| !t.is_empty()) {
                    if p.kind == proto::CLIPBOARD_CONNECT && self.from_phone.is_some() {
                        return;
                    }
                    self.from_phone = Some(text.to_string());
                    self.world.set_clipboard(text);
                }
            }
            proto::NOTIFICATION if self.wanted.notifications => match proto::notification(&p) {
                Noted::Posted(n) => {
                    let icon = n.icon_hash.as_ref().map(|h| self.icons.join(h.chars().filter(char::is_ascii_alphanumeric).collect::<String>()));
                    match (icon, d.addr, d.cert.clone(), p.transfer_port) {
                        (Some(path), _, _, _) if path.exists() => self.show(id, &n, Some(&path)),
                        (Some(path), Some(addr), Some(cert), Some(port)) => {
                            let (tls, events, device, size) = (self.net.tls.clone(), self.net.events.clone(), id.to_string(), p.payload_size.unwrap_or(-1));
                            let _ = std::fs::create_dir_all(&self.icons);
                            std::thread::spawn(move || {
                                let path = fetch(&tls, addr, port, size, &cert, &path).ok().map(|()| path);
                                let _ = events.send(Event::Icon { device, note: n, path });
                            });
                        }
                        _ => self.show(id, &n, None),
                    }
                }
                Noted::Cancelled(phone_id) => {
                    let d = self.devices.get_mut(id).expect("there");
                    if let Some(local) = d.notes.remove(&phone_id) {
                        self.world.unnotify(local);
                    }
                }
                Noted::Nothing => {}
            },
            proto::SHARE if self.wanted.files => self.shared(id, &p),
            _ => {}
        }
    }

    fn show(&mut self, id: &str, n: &proto::Notification, icon: Option<&Path>) {
        let Some(d) = self.devices.get(id) else { return };
        if !d.paired {
            return;
        }
        let replaces = d.notes.get(&n.id).copied();
        let name = d.who.name.clone();
        if let Some(local) = self.world.notify(&name, n, icon, replaces) {
            self.devices.get_mut(id).expect("there").notes.insert(n.id.clone(), local);
        }
    }

    fn pair_packet(&mut self, id: &str, p: &Packet) {
        let Some(d) = self.devices.get_mut(id) else { return };
        let wants = p.bool("pair");
        if !wants {
            if d.paired {
                self.unpair(id, false);
            } else {
                d.pairing = None;
            }
            return;
        }
        match (d.paired, d.pairing) {
            (false, Some((_, _, false))) => {
                d.pairing = None;
                if d.pairing_cert.take() != d.cert {
                    return;
                }
                d.paired = true;
                let name = d.who.name.clone();
                self.keep();
                self.paired_now(id);
                self.world.tell(&format!("Paired with {name}"), "Its notifications, clipboard and battery level appear on this computer.", None);
            }
            (false, Some((_, _, true))) => {}
            // A paired phone asking again has forgotten this computer: unpair and start over.
            (paired, None) => {
                let Some(timestamp) = p.int("timestamp") else { return };
                if paired {
                    self.unpair(id, false);
                }
                let Some(d) = self.devices.get_mut(id) else { return };
                if (timestamp - now_s()).abs() > 1800 {
                    let name = d.who.name.clone();
                    self.world.tell(&format!("Couldn't pair with {name}"), "The phone's clock and this computer's are too far apart.", None);
                    return;
                }
                d.pairing = Some((Instant::now(), timestamp, true));
                d.pairing_cert = d.cert.clone();
                let name = d.who.name.clone();
                let code = self.code(&self.devices[id], timestamp);
                self.world.tell(&format!("{name} wants to pair"), &format!("Open Settings › Phone to accept. The code is {code}."), None);
            }
            (true, Some(_)) => {}
        }
    }

    fn shared(&mut self, id: &str, p: &Packet) {
        let Some(d) = self.devices.get(id) else { return };
        let name = d.who.name.clone();
        if let (Some(port), Some(addr), Some(cert)) = (p.transfer_port, d.addr, d.cert.clone()) {
            let file = proto::safe_file_name(p.str("filename").unwrap_or(""));
            let _ = std::fs::create_dir_all(&self.downloads);
            let to = free_name(&self.downloads, &file);
            let (tls, events, device, size) = (self.net.tls.clone(), self.net.events.clone(), id.to_string(), p.payload_size.unwrap_or(-1));
            std::thread::spawn(move || {
                let result = fetch(&tls, addr, port, size, &cert, &to).map(|()| to);
                let _ = events.send(Event::Received { device, name: file, result });
            });
        } else if let Some(text) = p.str("text") {
            self.from_phone = Some(text.to_string());
            self.world.set_clipboard(text);
            self.world.tell(&format!("Text from {name}"), "Copied. Paste it anywhere.", None);
        } else if let Some(url) = p.str("url") {
            if opens(url) {
                self.world.open_url(url);
            }
        }
    }

    fn send_files(&mut self, id: &str, files: Vec<PathBuf>) {
        let Some(d) = self.devices.get(id).filter(|d| d.paired) else { return };
        let (Some((_, send)), Some(cert)) = (d.link.clone(), d.cert.clone()) else {
            let name = d.who.name.clone();
            self.world.tell(&format!("{name} isn't connected"), "Open KDE Connect on the phone, on the same network as this computer.", None);
            return;
        };
        let (tls, ports, events, device) = (self.net.tls.clone(), self.net.ports, self.net.events.clone(), id.to_string());
        std::thread::spawn(move || {
            let files: Vec<PathBuf> = files.into_iter().filter(|f| f.is_file()).collect();
            let total: u64 = files.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
            let (mut sent, mut failed) = (0, Vec::new());
            for f in &files {
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let modified = f.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
                let packet = Packet::new(proto::SHARE, json!({ "filename": name, "lastModified": modified, "open": false, "numberOfFiles": files.len(), "totalPayloadSize": total }));
                match serve(&tls, ports, &send, packet, f, &cert) {
                    Ok(()) => sent += 1,
                    Err(e) => {
                        eprintln!("nami-desktop: phone: sending {name}: {e}");
                        failed.push(name);
                    }
                }
            }
            let _ = events.send(Event::Sent { device, sent, failed });
        });
    }
}

#[cfg(test)]
mod tests;
