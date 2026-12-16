//! Sending files: `prepare-upload` (blocks while the receiver decides), then one `upload` per
//! accepted file.

use std::io::{self, BufRead, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::http::{self, Body};
use super::protocol::{self, Accepted, FileMeta, Info, Prepare};
use super::tls;

const MOST_ANSWER: usize = 1024 * 1024;

pub fn post_json(to: SocketAddr, https: bool, target: &str, json: &[u8], connect: Duration, each: Duration) -> io::Result<(u16, Vec<u8>)> {
    let mut conn = tls::connect(to, https, connect, each)?;
    http::request(conn.get_mut(), "POST", &to.to_string(), target, "application/json", json.len() as u64)?;
    conn.get_mut().write_all(json)?;
    conn.get_mut().flush()?;
    answer(&mut conn)
}

fn answer(conn: &mut impl BufRead) -> io::Result<(u16, Vec<u8>)> {
    let head = http::read_head(conn)?;
    let body = Body::of_answer(&head, conn).all(MOST_ANSWER).unwrap_or_default();
    Ok((head.status(), body))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
}

/// Folders recursively, skipping hidden entries and symlinks.
pub fn items(picked: &[PathBuf]) -> Vec<Item> {
    fn walk(dir: &Path, name: &str, out: &mut Vec<Item>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let file = e.file_name().to_string_lossy().into_owned();
            let Ok(kind) = e.file_type() else { continue };
            if file.starts_with('.') || kind.is_symlink() {
                continue;
            }
            let named = format!("{name}/{file}");
            if kind.is_dir() {
                walk(&e.path(), &named, out);
            } else if kind.is_file() {
                out.push(Item { path: e.path(), name: named, size: e.metadata().map(|m| m.len()).unwrap_or(0) });
            }
        }
    }
    let mut out = Vec::new();
    for p in picked {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::metadata(p) {
            Ok(m) if m.is_dir() => walk(p, &name, &mut out),
            Ok(m) if m.is_file() => out.push(Item { path: p.clone(), name, size: m.len() }),
            _ => {}
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    Waiting,
    Sending { sent: u64, total: u64 },
    Sent,
    Declined,
    Busy,
    /// PINs aren't supported here.
    Pin,
    Stopped,
    Failed(String),
}

impl Progress {
    pub fn over(&self) -> bool {
        !matches!(self, Progress::Waiting | Progress::Sending { .. })
    }
}

/// Fails with `Interrupted` once `stop` is set.
struct Counted<'a, R> {
    inner: R,
    sent: &'a mut u64,
    stop: &'a AtomicBool,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped"));
        }
        let n = self.inner.read(buf)?;
        *self.sent += n as u64;
        Ok(n)
    }
}

/// On `stop` the device gets a `cancel`.
pub fn send(to: SocketAddr, https: bool, me: &Info, files: &[Item], stop: &AtomicBool, told: &mut dyn FnMut(Progress)) {
    let metas: Vec<FileMeta> = files
        .iter()
        .enumerate()
        .map(|(i, f)| FileMeta { id: format!("{i}-{}", protocol::random_hex(4)), file_name: f.name.clone(), size: f.size, file_type: protocol::type_of(&f.name).into(), ..FileMeta::default() })
        .collect();
    let offer = Prepare { info: Info { announce: None, announcement: None, ..me.clone() }, files: metas.iter().map(|m| (m.id.clone(), m.clone())).collect() };
    told(Progress::Waiting);
    // Long read timeout: the receiver answers only once its user decides.
    let answered = post_json(to, https, protocol::PREPARE, &serde_json::to_vec(&offer).unwrap_or_default(), Duration::from_secs(5), Duration::from_secs(300));
    if stop.load(Ordering::Relaxed) {
        return told(Progress::Stopped);
    }
    let accepted: Accepted = match answered {
        Ok((200, body)) => match serde_json::from_slice(&body) {
            Ok(a) => a,
            Err(_) => return told(Progress::Failed("The device's answer wasn't understood.".into())),
        },
        // 204: the device already has the files.
        Ok((204, _)) => return told(Progress::Sent),
        Ok((401, _)) => return told(Progress::Pin),
        Ok((403, _)) => return told(Progress::Declined),
        Ok((409, _)) | Ok((429, _)) => return told(Progress::Busy),
        Ok((status, _)) => return told(Progress::Failed(format!("The device said no ({status})."))),
        Err(e) => return told(Progress::Failed(failed(&e))),
    };
    let total: u64 = files.iter().zip(&metas).filter(|(_, m)| accepted.files.contains_key(&m.id)).map(|(f, _)| f.size).sum();
    let mut sent = 0u64;
    for (file, meta) in files.iter().zip(&metas) {
        let Some(token) = accepted.files.get(&meta.id) else { continue };
        let target = format!("{}?sessionId={}&fileId={}&token={}", protocol::UPLOAD, protocol::encode(&accepted.session_id), protocol::encode(&meta.id), protocol::encode(token));
        let result = upload(to, https, &target, file, &mut sent, total, stop, told);
        if stop.load(Ordering::Relaxed) {
            let _ = post_json(to, https, &format!("{}?sessionId={}", protocol::CANCEL, protocol::encode(&accepted.session_id)), b"", Duration::from_secs(2), Duration::from_secs(2));
            return told(Progress::Stopped);
        }
        match result {
            Ok(200) | Ok(204) => {}
            Ok(403) => return told(Progress::Declined),
            Ok(status) => return told(Progress::Failed(format!("The device stopped taking files ({status})."))),
            Err(e) => return told(Progress::Failed(failed(&e))),
        }
    }
    told(Progress::Sent);
}

#[allow(clippy::too_many_arguments)]
fn upload(to: SocketAddr, https: bool, target: &str, file: &Item, sent: &mut u64, total: u64, stop: &AtomicBool, told: &mut dyn FnMut(Progress)) -> io::Result<u16> {
    let mut f = std::fs::File::open(&file.path)?;
    let length = f.metadata()?.len();
    if length != file.size {
        return Err(io::Error::other(format!("“{}” changed while it was being sent.", file.name)));
    }
    let mut conn = tls::connect(to, https, Duration::from_secs(5), Duration::from_secs(60))?;
    http::request(conn.get_mut(), "POST", &to.to_string(), target, "application/octet-stream", length)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut last = std::time::Instant::now();
    let mut reader = Counted { inner: &mut f, sent, stop };
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        conn.get_mut().write_all(&buf[..n])?;
        if last.elapsed() >= Duration::from_millis(100) {
            last = std::time::Instant::now();
            told(Progress::Sending { sent: *reader.sent, total });
        }
    }
    conn.get_mut().flush()?;
    told(Progress::Sending { sent: *reader.sent, total });
    Ok(answer(&mut conn)?.0)
}

fn failed(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::ConnectionRefused => "The device isn't receiving. Open LocalSend on it and try again.".into(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "The device stopped answering.".into(),
        io::ErrorKind::NotFound => "A file to send isn't there anymore.".into(),
        io::ErrorKind::Other if !e.to_string().is_empty() && e.to_string().contains('“') => e.to_string(),
        _ => "The connection to the device was lost.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folders_files_named_from_it() {
        let dir = std::env::temp_dir().join(format!("nami-share-items-{}", protocol::random_hex(6)));
        std::fs::create_dir_all(dir.join("Trip/day 1")).unwrap();
        std::fs::create_dir_all(dir.join("Trip/.cache")).unwrap();
        std::fs::write(dir.join("Trip/day 1/a.jpg"), b"aaa").unwrap();
        std::fs::write(dir.join("Trip/b.txt"), b"b").unwrap();
        std::fs::write(dir.join("Trip/.hidden"), b"h").unwrap();
        std::fs::write(dir.join("Trip/.cache/x"), b"x").unwrap();
        std::fs::write(dir.join("one.pdf"), b"12345").unwrap();
        std::os::unix::fs::symlink("/etc/hostname", dir.join("Trip/link")).unwrap();
        let got = items(&[dir.join("Trip"), dir.join("one.pdf"), dir.join("gone")]);
        let names: Vec<(&str, u64)> = got.iter().map(|i| (i.name.as_str(), i.size)).collect();
        assert_eq!(names, [("Trip/b.txt", 1), ("Trip/day 1/a.jpg", 3), ("one.pdf", 5)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
