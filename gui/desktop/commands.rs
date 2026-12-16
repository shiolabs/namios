//! Command socket (`$XDG_RUNTIME_DIR/nami-desktop.sock`): one line per connection; a JSON
//! line is an `api` request answered on the same connection. 0600, same uid only.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

use futures::channel::mpsc;

fn socket() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join("nami-desktop.sock")
}

/// Returns false if no desktop is listening.
pub fn tell(what: &str) -> bool {
    match UnixStream::connect(socket()) {
        Ok(mut stream) => {
            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
            stream.write_all(format!("{what}\n").as_bytes()).is_ok()
        }
        Err(_) => false,
    }
}

/// `reply` is the connection to answer JSON requests on.
pub struct Told {
    pub line: String,
    pub reply: Option<UnixStream>,
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: SO_PEERCRED writes one ucred into `cred`; `len` is its size.
    let r = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    (r == 0).then_some(cred.uid)
}

/// Replaces any stale socket.
pub fn listen() -> mpsc::UnboundedReceiver<Told> {
    let (send, receive) = mpsc::unbounded();
    let path = socket();
    let _ = std::fs::remove_file(&path);
    std::thread::spawn(move || {
        // So the socket is never accessible to others, even briefly.
        let old = unsafe { libc::umask(0o077) };
        let bound = UnixListener::bind(&path);
        unsafe { libc::umask(old) };
        let Ok(listener) = bound else { return };
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        let me = unsafe { libc::getuid() };
        for stream in listener.incoming().flatten() {
            if peer_uid(&stream) != Some(me) {
                continue;
            }
            // A client that sends nothing can't block the next one.
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            let Ok(reader) = stream.try_clone() else { continue };
            if BufReader::new(reader).read_line(&mut line).is_err() {
                continue;
            }
            let line = line.trim().to_string();
            let reply = line.starts_with('{').then_some(stream);
            if send.unbounded_send(Told { line, reply }).is_err() {
                return;
            }
        }
    });
    receive
}
