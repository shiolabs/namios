//! The Trash in the dock. Moving and emptying go through Files' D-Bus service
//! (FileOperations2) so Files' undo works; falls back to `gio` when Files is unreachable.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Per the freedesktop.org Trash spec.
fn folder() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(Path::new(&std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("Trash/files"))
}

/// Cheap to poll; contents are read only when it changes.
pub fn stamp() -> Option<SystemTime> {
    std::fs::metadata(folder()?).and_then(|m| m.modified()).ok()
}

pub fn full() -> bool {
    folder().and_then(|f| std::fs::read_dir(f).ok()).is_some_and(|mut d| d.next().is_some())
}

/// 2: not checked yet.
static WAS_FULL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);

/// Returns true if it went from full to empty since the last call.
pub fn emptied(full: bool) -> bool {
    WAS_FULL.swap(full as u8, std::sync::atomic::Ordering::Relaxed) == 1 && !full
}

pub fn icon(full: bool) -> Option<PathBuf> {
    let name = if full { "user-trash-full" } else { "user-trash" };
    crate::apps::tray_icon(name, "").or_else(|| crate::apps::tray_icon("user-trash", ""))
}

/// Percent-encodes every byte outside `[A-Za-z0-9/-._~]`.
pub fn uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn files_ops(method: &str, body: &(impl serde::Serialize + zbus::zvariant::DynamicType)) -> bool {
    let Ok(conn) = zbus::blocking::Connection::session() else { return false };
    conn.call_method(Some("org.gnome.Nautilus"), "/org/gnome/Nautilus/FileOperations2", Some("org.gnome.Nautilus.FileOperations2"), method, body).is_ok()
}

type Platform<'a> = std::collections::HashMap<&'a str, zbus::zvariant::Value<'a>>;

/// Background thread: Files may take a moment to start.
pub fn put(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let uris: Vec<String> = paths.iter().map(|p| uri(p)).collect();
        if !files_ops("TrashURIs", &(uris, Platform::new())) {
            crate::bounded::go(std::process::Command::new("gio").arg("trash").args(&paths).stderr(std::process::Stdio::null()));
        }
    });
}

pub fn open() {
    crate::niri::spawn("nautilus trash:///");
}

/// After Files' confirmation: it can't be undone.
pub fn empty() {
    std::thread::spawn(|| {
        if !files_ops("EmptyTrash", &(true, Platform::new())) {
            // Without Files there's no confirmation: open Files on it instead.
            open();
        }
    });
}

/// For tests.
pub fn say() -> &'static str {
    if full() { "full" } else { "empty" }
}

/// In addition to `changes` notifications.
pub const LOOK_EVERY: Duration = Duration::from_secs(30);

/// So the empty sound plays at once, not at the next poll.
pub fn changes() -> futures::channel::mpsc::UnboundedReceiver<()> {
    let (tell, heard) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        while !tell.is_closed() {
            if let Some(folder) = folder().filter(|f| f.is_dir()) {
                // Also on watch start, in case it was created non-empty.
                let _ = tell.unbounded_send(());
                watch(&folder, &tell);
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    heard
}

fn watch(folder: &Path, tell: &futures::channel::mpsc::UnboundedSender<()>) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else { return };
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return;
    }
    let what = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
    if unsafe { libc::inotify_add_watch(fd, path.as_ptr(), what) } >= 0 {
        let mut said = [0u8; 4096];
        loop {
            let n = unsafe { libc::read(fd, said.as_mut_ptr().cast(), said.len()) };
            if n <= 0 || tell.unbounded_send(()).is_err() || !folder.is_dir() {
                break;
            }
        }
    }
    unsafe { libc::close(fd) };
}

#[cfg(test)]
mod tests {
    use super::uri;

    #[test]
    fn hears_it_change() {
        use futures::StreamExt;
        let folder = std::env::temp_dir().join(format!("nami-trash-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (tell, mut heard) = futures::channel::mpsc::unbounded();
        let watched = folder.clone();
        std::thread::spawn(move || super::watch(&watched, &tell));
        std::thread::sleep(std::time::Duration::from_millis(200));
        let file = folder.join("Notes.txt");
        std::fs::write(&file, "").unwrap();
        assert_eq!(futures::executor::block_on(heard.next()), Some(()));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(futures::executor::block_on(heard.next()), Some(()));
        std::fs::remove_dir(&folder).unwrap();
        while futures::executor::block_on(heard.next()).is_some() {}
    }

    #[test]
    fn addresses_of_files() {
        assert_eq!(uri(std::path::Path::new("/home/jo/Notes 1.txt")), "file:///home/jo/Notes%201.txt");
        assert_eq!(uri(std::path::Path::new("/tmp/æ#?")), "file:///tmp/%C3%A6%23%3F");
    }
}
