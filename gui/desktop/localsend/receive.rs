//! The LocalSend receiving server: `register`, `prepare-upload` (asks the user while the sender
//! waits), `upload` (checked against token and address). One session at a time; files written
//! as `<name>.part` until complete.

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use super::http::{self, Body};
use super::protocol::{self, Accepted, FileMeta, Info, Prepare};
use super::tls::{self, Identity};

const MOST_FILES: usize = 10_000;
const MOST_CONNECTIONS: usize = 64;
const IDLE: Duration = Duration::from_secs(120);
/// Beyond the offer's total size.
const KEEP_FREE: u64 = 64 * 1024 * 1024;

pub trait Asker: Send + Sync {
    /// Blocks until the user decides.
    fn ask(&self, from: &Info, files: &[FileMeta]) -> bool;
    fn receiving(&self, _from: &Info, _files: &[FileMeta]) {}
    /// `all`: whether every file arrived.
    fn received(&self, from: &Info, saved: &[PathBuf], all: bool);
    fn no_room(&self, _from: &Info, _needed: u64) {}
    fn nearby(&self, _ip: IpAddr, _info: &Info) {}
}

pub struct Settings {
    pub bind: IpAddr,
    pub port: u16,
    pub folder: PathBuf,
    pub me: Info,
    pub identity: Identity,
}

enum State {
    Waiting,
    Coming,
    Saved(PathBuf),
}

struct Incoming {
    meta: FileMeta,
    token: String,
    state: State,
}

struct Session {
    id: String,
    from: IpAddr,
    info: Info,
    /// Uploads are refused meanwhile.
    asking: bool,
    files: HashMap<String, Incoming>,
    /// Sender's top-level names mapped to the free names chosen here.
    tops: HashMap<String, String>,
    saved: Vec<PathBuf>,
    last: Instant,
}

struct Shared {
    settings: Settings,
    asker: Arc<dyn Asker>,
    tls: Arc<ServerConfig>,
    session: Mutex<Option<Session>>,
    stop: AtomicBool,
    connections: AtomicUsize,
}

pub struct Receiver {
    shared: Arc<Shared>,
    address: SocketAddr,
}

impl Receiver {
    pub fn start(settings: Settings, asker: Arc<dyn Asker>) -> io::Result<Receiver> {
        let listener = TcpListener::bind(SocketAddr::new(settings.bind, settings.port))?;
        let address = listener.local_addr()?;
        let tls = tls::server_config(&settings.identity)?;
        let shared = Arc::new(Shared { settings, asker, tls, session: Mutex::new(None), stop: AtomicBool::new(false), connections: AtomicUsize::new(0) });
        let s = shared.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                if s.stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                if s.connections.load(Ordering::Relaxed) >= MOST_CONNECTIONS {
                    continue;
                }
                s.connections.fetch_add(1, Ordering::Relaxed);
                let s = s.clone();
                std::thread::spawn(move || {
                    let _ = s.serve(conn);
                    s.connections.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            while !s.stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(5));
                let gone = {
                    let mut session = s.session.lock().unwrap_or_else(|e| e.into_inner());
                    if session.as_ref().is_some_and(|x| !x.asking && x.last.elapsed() > IDLE) { session.take() } else { None }
                };
                if let Some(gone) = gone {
                    s.asker.received(&gone.info, &gone.saved, false);
                }
            }
        });
        Ok(Receiver { shared, address })
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn busy(&self) -> bool {
        self.shared.session.lock().map(|s| s.is_some()).unwrap_or(false)
    }

    /// Transfers under way finish.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        // Connect once to wake the blocking accept().
        let to = if self.address.ip().is_unspecified() { SocketAddr::new(IpAddr::from([127, 0, 0, 1]), self.address.port()) } else { self.address };
        let _ = TcpStream::connect_timeout(&to, Duration::from_millis(300));
    }
}

fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: statvfs fills `s` for a NUL-terminated path.
    (unsafe { libc::statvfs(path.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

impl Shared {
    fn serve(&self, tcp: TcpStream) -> io::Result<()> {
        let peer = tcp.peer_addr()?.ip();
        tcp.set_read_timeout(Some(Duration::from_secs(60)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(60)))?;
        let conn = ServerConnection::new(self.tls.clone()).map_err(io::Error::other)?;
        let mut stream = BufReader::with_capacity(256 * 1024, StreamOwned::new(conn, tcp));
        let head = http::read_head(&mut stream)?;
        let (path, query) = protocol::query(&head.target);
        // An unread body is drained (up to 4 MiB) before replying, or the peer may get a reset.
        let mut read = true;
        let (status, json) = match (head.method.as_str(), path.as_str()) {
            ("POST", protocol::REGISTER | "/api/localsend/v1/register") => {
                let body = Body::of_request(&head, &mut stream).all(64 * 1024)?;
                if let Ok(info) = serde_json::from_slice::<Info>(&body)
                    && info.fingerprint != self.settings.me.fingerprint
                {
                    self.asker.nearby(peer, &info);
                }
                (200, Some(self.settings.me.plain()))
            }
            ("GET", protocol::INFO | "/api/localsend/v1/info") => (200, Some(self.settings.me.plain())),
            ("POST", protocol::PREPARE) => {
                let body = Body::of_request(&head, &mut stream).all(16 * 1024 * 1024)?;
                self.prepare(peer, &body)
            }
            ("POST", protocol::UPLOAD) => {
                let (status, saved) = self.upload(peer, &query, &head, &mut stream);
                read = saved;
                (status, None)
            }
            ("POST", protocol::CANCEL) => {
                read = false;
                self.cancel(peer, query.get("sessionId").map(String::as_str).unwrap_or(""));
                (200, None)
            }
            _ => {
                read = false;
                (404, None)
            }
        };
        if !read {
            let _ = io::copy(&mut Body::of_request(&head, &mut stream).take(4 * 1024 * 1024), &mut io::sink());
        }
        let w = stream.get_mut();
        http::answer(w, status, json.as_deref())?;
        w.conn.send_close_notify();
        let _ = w.flush();
        Ok(())
    }

    fn prepare(&self, peer: IpAddr, body: &[u8]) -> (u16, Option<Vec<u8>>) {
        let Ok(offer) = serde_json::from_slice::<Prepare>(body) else { return (400, None) };
        let files: Vec<FileMeta> = offer.files.into_values().filter(|f| protocol::safe_parts(&f.file_name).is_some()).collect();
        if files.is_empty() || files.len() > MOST_FILES {
            return (400, None);
        }
        if self.stop.load(Ordering::Relaxed) {
            return (403, None);
        }
        let total: u64 = files.iter().map(|f| f.size).sum();
        if free_space(&self.settings.folder).or_else(|| self.settings.folder.parent().and_then(free_space)).is_some_and(|free| free < total.saturating_add(KEEP_FREE)) {
            self.asker.no_room(&offer.info, total);
            return (403, None);
        }
        let id = protocol::random_hex(16);
        {
            let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
            if session.is_some() {
                return (409, None);
            }
            *session = Some(Session { id: id.clone(), from: peer, info: offer.info.clone(), asking: true, files: HashMap::new(), tops: HashMap::new(), saved: Vec::new(), last: Instant::now() });
        }
        let yes = self.asker.ask(&offer.info, &files);
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        // Session gone meanwhile: the sender cancelled.
        let Some(s) = session.as_mut().filter(|s| s.id == id) else { return (403, None) };
        if !yes || self.stop.load(Ordering::Relaxed) {
            *session = None;
            return (403, None);
        }
        s.asking = false;
        s.last = Instant::now();
        let mut tokens = std::collections::BTreeMap::new();
        for f in &files {
            let token = protocol::random_hex(16);
            tokens.insert(f.id.clone(), token.clone());
            s.files.insert(f.id.clone(), Incoming { meta: f.clone(), token, state: State::Waiting });
        }
        drop(session);
        self.asker.receiving(&offer.info, &files);
        (200, serde_json::to_vec(&Accepted { session_id: id, files: tokens }).ok())
    }

    fn place(&self, s: &mut Session, name: &str) -> Option<PathBuf> {
        let parts = protocol::safe_parts(name)?;
        let folder = &self.settings.folder;
        let taken = |dir: &Path, n: &str| dir.join(n).exists() || dir.join(format!("{n}.part")).exists();
        let top = match s.tops.get(&parts[0]) {
            Some(t) if parts.len() > 1 => t.clone(),
            _ => {
                let t = protocol::free_name(|n| taken(folder, n) || s.tops.values().any(|v| v == n), &parts[0]);
                s.tops.insert(parts[0].clone(), t.clone());
                t
            }
        };
        let mut path = folder.join(top);
        if parts.len() > 1 {
            for p in &parts[1..parts.len() - 1] {
                path.push(p);
            }
            let dir = path.clone();
            let last = parts.last()?;
            let coming: Vec<PathBuf> = s.files.values().filter_map(|f| if let State::Saved(p) = &f.state { Some(p.clone()) } else { None }).collect();
            path.push(protocol::free_name(|n| taken(&dir, n) || coming.contains(&dir.join(n)), last));
        }
        Some(path)
    }

    /// Returns the status and whether the body was read.
    fn upload(&self, peer: IpAddr, query: &std::collections::BTreeMap<String, String>, head: &http::Head, stream: &mut impl io::BufRead) -> (u16, bool) {
        let get = |k: &str| query.get(k).map(String::as_str).unwrap_or("");
        let (meta, path) = {
            let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
            let Some(s) = session.as_mut().filter(|s| s.id == get("sessionId") && !s.asking) else { return (403, false) };
            if s.from != peer {
                return (403, false);
            }
            let (meta, name) = match s.files.get(get("fileId")) {
                Some(f) if f.token == get("token") && matches!(f.state, State::Waiting) => (f.meta.clone(), f.meta.file_name.clone()),
                Some(_) => return (403, false),
                None => return (400, false),
            };
            let Some(path) = self.place(s, &name) else { return (400, false) };
            if let Some(f) = s.files.get_mut(&meta.id) {
                f.state = State::Coming;
            }
            s.last = Instant::now();
            (meta, path)
        };
        let saved = self.save(&meta, &path, head, stream);
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = session.as_mut().filter(|s| s.id == get("sessionId")) else {
            if let Some(saved) = saved {
                let _ = std::fs::remove_file(saved);
            }
            return (403, true);
        };
        s.last = Instant::now();
        let Some(f) = s.files.get_mut(&meta.id) else { return (500, true) };
        let Some(path) = saved else {
            f.state = State::Waiting;
            return (500, true);
        };
        f.state = State::Saved(path.clone());
        let top = path.strip_prefix(&self.settings.folder).ok().and_then(|r| r.components().next()).map(|c| self.settings.folder.join(c)).unwrap_or(path);
        if !s.saved.contains(&top) {
            s.saved.push(top);
        }
        if s.files.values().all(|f| matches!(f.state, State::Saved(_))) {
            let done = session.take();
            drop(session);
            if let Some(done) = done {
                self.asker.received(&done.info, &done.saved, true);
            }
        }
        (200, true)
    }

    /// Exactly the declared size or nothing.
    fn save(&self, meta: &FileMeta, path: &Path, head: &http::Head, stream: &mut impl io::BufRead) -> Option<PathBuf> {
        if head.length().is_some_and(|n| n != meta.size) {
            return None;
        }
        let part = PathBuf::from(format!("{}.part", path.display()));
        let written = (|| -> io::Result<PathBuf> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
            let mut body = Body::of_request(head, stream).take(meta.size + 1);
            let n = io::copy(&mut body, &mut out)?;
            if n != meta.size {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "not as long as it said"));
            }
            out.sync_all()?;
            let to = if path.exists() {
                let dir = path.parent().unwrap_or(Path::new("/"));
                dir.join(protocol::free_name(|n| dir.join(n).exists(), &path.file_name().unwrap_or_default().to_string_lossy()))
            } else {
                path.to_path_buf()
            };
            std::fs::rename(&part, &to)?;
            Ok(to)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        written.ok()
    }

    fn cancel(&self, peer: IpAddr, id: &str) {
        let gone = {
            let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
            if session.as_ref().is_some_and(|s| s.from == peer && (s.id == id || id.is_empty())) { session.take() } else { None }
        };
        if let Some(gone) = gone {
            self.asker.received(&gone.info, &gone.saved, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{discover, send};
    use super::*;
    use std::sync::mpsc;

    struct Told {
        yes: bool,
        said: Mutex<mpsc::Sender<String>>,
    }

    impl Asker for Told {
        fn ask(&self, from: &Info, files: &[FileMeta]) -> bool {
            let _ = self.said.lock().unwrap().send(format!("ask {} {}", from.alias, files.len()));
            self.yes
        }
        fn received(&self, from: &Info, saved: &[PathBuf], all: bool) {
            let names: Vec<String> = saved.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
            let _ = self.said.lock().unwrap().send(format!("received {} {} {}", from.alias, names.join(","), all));
        }
        fn nearby(&self, _ip: IpAddr, info: &Info) {
            let _ = self.said.lock().unwrap().send(format!("nearby {}", info.alias));
        }
    }

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nami-share-{what}-{}", protocol::random_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn receiver(yes: bool, folder: &Path) -> (Receiver, mpsc::Receiver<String>) {
        let identity = tls::make().unwrap();
        let me = Info::ours("Receiver", &identity.fingerprint, 0);
        let (said, hear) = mpsc::channel();
        let settings = Settings { bind: IpAddr::from([127, 0, 0, 1]), port: 0, folder: folder.to_path_buf(), me, identity };
        (Receiver::start(settings, Arc::new(Told { yes, said: Mutex::new(said) })).unwrap(), hear)
    }

    #[test]
    fn sent_to_itself() {
        let (home, downloads) = (scratch("from"), scratch("downloads"));
        std::fs::write(home.join("hello.txt"), b"hello, nearby").unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(home.join("big.bin"), &big).unwrap();
        std::fs::create_dir_all(home.join("Trip/day 1")).unwrap();
        std::fs::write(home.join("Trip/day 1/a.jpg"), b"jpeg").unwrap();
        let (r, hear) = receiver(true, &downloads);
        let to = SocketAddr::from(([127, 0, 0, 1], r.port()));
        let me = Info::ours("Sender", &protocol::random_hex(32), protocol::PORT);

        let found = discover::ask(to, &me, Duration::from_secs(5)).expect("found");
        assert_eq!(found.info.alias, "Receiver");
        assert_eq!(found.info.device_model.as_deref(), Some("namiOS"));
        assert!(found.info.https());
        assert_eq!(hear.recv_timeout(Duration::from_secs(5)).unwrap(), "nearby Sender");

        let mut seen = Vec::new();
        let stop = AtomicBool::new(false);
        let files = send::items(&[home.join("hello.txt"), home.join("big.bin")]);
        send::send(to, true, &me, &files, &stop, &mut |p| seen.push(p));
        assert_eq!(seen.first(), Some(&send::Progress::Waiting));
        assert_eq!(seen.last(), Some(&send::Progress::Sent));
        assert!(seen.iter().any(|p| matches!(p, send::Progress::Sending { sent, total } if *sent == *total && *total == 3_000_013)));
        assert_eq!(hear.recv_timeout(Duration::from_secs(5)).unwrap(), "ask Sender 2");
        let done = hear.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(done.starts_with("received Sender ") && done.ends_with(" true") && done.contains("hello.txt") && done.contains("big.bin"), "{done}");
        assert_eq!(std::fs::read(downloads.join("hello.txt")).unwrap(), b"hello, nearby");
        assert_eq!(std::fs::read(downloads.join("big.bin")).unwrap(), big);

        let files = send::items(&[home.join("hello.txt"), home.join("Trip")]);
        let mut last = None;
        send::send(to, true, &me, &files, &stop, &mut |p| last = Some(p));
        assert_eq!(last, Some(send::Progress::Sent));
        assert_eq!(hear.recv_timeout(Duration::from_secs(5)).unwrap(), "ask Sender 2");
        assert_eq!(hear.recv_timeout(Duration::from_secs(5)).unwrap(), "received Sender hello 2.txt,Trip true");
        assert_eq!(std::fs::read(downloads.join("hello 2.txt")).unwrap(), b"hello, nearby");
        assert_eq!(std::fs::read(downloads.join("Trip/day 1/a.jpg")).unwrap(), b"jpeg");
        let left: Vec<_> = std::fs::read_dir(&downloads).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".part")).collect();
        assert!(left.is_empty(), "{left:?}");
        assert!(!r.busy());
        r.stop();
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&downloads).unwrap();
    }

    #[test]
    fn declined_and_tricked() {
        let (home, downloads) = (scratch("from"), scratch("downloads"));
        std::fs::write(home.join("a.txt"), b"a").unwrap();
        let (r, hear) = receiver(false, &downloads);
        let to = SocketAddr::from(([127, 0, 0, 1], r.port()));
        let me = Info::ours("Sender", "s", protocol::PORT);
        let mut last = None;
        send::send(to, true, &me, &send::items(&[home.join("a.txt")]), &AtomicBool::new(false), &mut |p| last = Some(p));
        assert_eq!(last, Some(send::Progress::Declined));
        assert_eq!(hear.recv_timeout(Duration::from_secs(5)).unwrap(), "ask Sender 1");
        assert!(!r.busy());
        let up = |target: &str| send::post_json(to, true, target, b"xx", Duration::from_secs(2), Duration::from_secs(2)).unwrap().0;
        assert_eq!(up(&format!("{}?sessionId=x&fileId=y&token=z", protocol::UPLOAD)), 403);
        assert_eq!(up("/nothing"), 404);
        let bad = r#"{"info":{"alias":"Evil","fingerprint":"e"},"files":{"1":{"id":"1","fileName":"../..","size":1,"fileType":"x"}}}"#;
        assert_eq!(send::post_json(to, true, protocol::PREPARE, bad.as_bytes(), Duration::from_secs(2), Duration::from_secs(2)).unwrap().0, 400);
        assert_eq!(std::fs::read_dir(&downloads).unwrap().count(), 0);
        r.stop();
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::remove_dir_all(&downloads).unwrap();
    }

    #[test]
    fn plain_http_isnt_spoken() {
        let downloads = scratch("downloads");
        let (r, _hear) = receiver(true, &downloads);
        let to = SocketAddr::from(([127, 0, 0, 1], r.port()));
        assert!(send::post_json(to, false, protocol::INFO, b"", Duration::from_secs(2), Duration::from_secs(2)).is_err());
        r.stop();
        std::fs::remove_dir_all(&downloads).unwrap();
    }
}
