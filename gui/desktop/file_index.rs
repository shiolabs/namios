//! In-memory index of file and folder names under home, for launcher search.
//! Skips hidden names, `SKIPPED` folders, CACHEDIR.TAG folders and other mounts. Scans once at
//! nice 19 / idle I/O, then inotify keeps it current. Memory: each name twice plus a 24-byte `Item`.

use std::collections::HashMap;
use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SKIPPED: &[&str] = &["node_modules", "__pycache__", "target", "build", "_build", "dist", "venv", "site-packages"];

const DEAD: u8 = 1;
const DIR: u8 = 2;
const NONE: u32 = u32::MAX;

/// mtime in Unix seconds.
#[derive(Clone, Copy, Debug)]
struct Item {
    parent: u32,
    name: u32,
    lower: u32,
    name_len: u16,
    lower_len: u16,
    mtime: u32,
    flags: u8,
}

/// A folder always precedes its contents, so `bury` works in one forward pass. Item 0 is the root.
pub struct Index {
    root: PathBuf,
    items: Vec<Item>,
    names: Vec<u8>,
    /// Newline-separated, searched as one string.
    lower: String,
    dead: usize,
    watches: HashMap<i32, u32>,
    /// Not watched because the inotify watch limit was reached; they go stale.
    pub unwatched: usize,
    pub ready: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: String,
    pub dir: bool,
    pub score: u32,
}

fn seconds(t: SystemTime) -> u32 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs().min(u64::from(u32::MAX)) as u32)
}

fn now() -> u32 {
    seconds(SystemTime::now())
}

fn skipped(name: &OsStr, path: &Path) -> bool {
    let name = name.as_bytes();
    SKIPPED.iter().any(|s| s.as_bytes() == name) || path.join("CACHEDIR.TAG").exists()
}

impl Index {
    pub fn new(root: &Path) -> Index {
        let mut index = Index { root: root.to_path_buf(), items: Vec::new(), names: Vec::new(), lower: String::new(), dead: 0, watches: HashMap::new(), unwatched: 0, ready: false };
        index.add(NONE, OsStr::new(""), true, 0);
        index
    }

    fn add(&mut self, parent: u32, name: &OsStr, dir: bool, mtime: u32) -> u32 {
        let bytes = name.as_bytes();
        let lower = String::from_utf8_lossy(bytes).to_lowercase().replace('\n', " ");
        let item = Item {
            parent,
            name: self.names.len() as u32,
            lower: self.lower.len() as u32,
            name_len: bytes.len() as u16,
            lower_len: lower.len() as u16,
            mtime,
            flags: if dir { DIR } else { 0 },
        };
        self.names.extend_from_slice(bytes);
        self.lower.push_str(&lower);
        self.lower.push('\n');
        self.items.push(item);
        (self.items.len() - 1) as u32
    }

    fn name(&self, i: u32) -> &OsStr {
        let it = &self.items[i as usize];
        OsStr::from_bytes(&self.names[it.name as usize..it.name as usize + usize::from(it.name_len)])
    }

    fn lower_of(&self, i: u32) -> &str {
        let it = &self.items[i as usize];
        &self.lower[it.lower as usize..it.lower as usize + usize::from(it.lower_len)]
    }

    fn alive(&self, i: u32) -> bool {
        self.items.get(i as usize).is_some_and(|it| it.flags & DEAD == 0)
    }

    pub fn path(&self, i: u32) -> PathBuf {
        let mut chain = Vec::new();
        let mut at = i;
        while at != 0 && at != NONE {
            chain.push(at);
            at = self.items[at as usize].parent;
        }
        let mut path = self.root.clone();
        for i in chain.into_iter().rev() {
            path.push(self.name(i));
        }
        path
    }

    fn depth(&self, i: u32) -> u32 {
        let mut depth = 0;
        let mut at = self.items[i as usize].parent;
        while at != 0 && at != NONE {
            depth += 1;
            at = self.items[at as usize].parent;
        }
        depth
    }

    /// Excludes the root.
    pub fn len(&self) -> usize {
        self.items.len() - self.dead - 1
    }

    /// By allocated capacity.
    pub fn bytes(&self) -> usize {
        self.items.capacity() * std::mem::size_of::<Item>() + self.names.capacity() + self.lower.capacity() + self.watches.capacity() * (std::mem::size_of::<(i32, u32)>() + 1)
    }

    /// Each folder is watched before it is read so nothing created meanwhile is missed.
    fn scan(&mut self, top: u32, fd: Option<i32>, device: u64) {
        let mut folders = vec![(top, self.path(top))];
        while let Some((item, path)) = folders.pop() {
            if let Some(fd) = fd {
                match watch(fd, &path) {
                    Some(wd) => {
                        self.watches.insert(wd, item);
                    }
                    None => self.unwatched += 1,
                }
            }
            let Ok(entries) = std::fs::read_dir(&path) else { continue };
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.as_bytes().first() == Some(&b'.') {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                let dir = meta.is_dir();
                let child = path.join(&name);
                if dir && skipped(&name, &child) {
                    continue;
                }
                let at = self.add(item, &name, dir, meta.mtime().clamp(0, i64::from(u32::MAX)) as u32);
                // Another filesystem: index the name, not its contents.
                if dir && meta.dev() == device {
                    folders.push((at, child));
                }
            }
        }
    }

    /// (score, item), best first. Every query word must match; under 2 characters returns nothing.
    pub fn find(&self, query: &str, most: usize) -> Vec<(u32, u32)> {
        let query = query.trim().to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        if query.chars().count() < 2 || words.is_empty() {
            return Vec::new();
        }
        // The longest word has the fewest hits.
        let longest = words.iter().copied().max_by_key(|w| w.len()).unwrap_or(&query);
        let mut found: Vec<(u32, u32)> = Vec::new();
        let mut last = NONE;
        for (at, _) in self.lower.match_indices(longest) {
            let i = (self.items.partition_point(|it| it.lower as usize <= at) - 1) as u32;
            if i == last || i == 0 || !self.alive(i) {
                continue;
            }
            last = i;
            if let Some(fit) = fit(self.lower_of(i), &query, &words) {
                found.push((fit * 10 - self.depth(i).min(10), i));
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then(self.items[b.1 as usize].mtime.cmp(&self.items[a.1 as usize].mtime)));
        found.truncate(most);
        found
    }

    /// Descendants follow on `bury`.
    fn remove(&mut self, i: u32) {
        if i != 0 && self.alive(i) {
            self.items[i as usize].flags |= DEAD;
            self.dead += 1;
        }
    }

    /// Compacts once dead entries exceed 10,000 and outnumber live ones.
    fn bury(&mut self, fd: Option<i32>) {
        for i in 1..self.items.len() {
            let parent = self.items[i].parent;
            if self.items[i].flags & DEAD == 0 && self.items[parent as usize].flags & DEAD != 0 {
                self.items[i].flags |= DEAD;
                self.dead += 1;
            }
        }
        let items = &self.items;
        self.watches.retain(|wd, item| {
            let alive = items[*item as usize].flags & DEAD == 0;
            if !alive && let Some(fd) = fd {
                // SAFETY: a watch on this inotify fd; removing one already gone just returns an error.
                unsafe { libc::inotify_rm_watch(fd, *wd) };
            }
            alive
        });
        if self.dead > 10_000 && self.dead > self.len() {
            self.compact();
        }
    }

    fn compact(&mut self) {
        let mut moved = vec![NONE; self.items.len()];
        let mut items = Vec::with_capacity(self.len() + 1);
        let (mut names, mut lower) = (Vec::new(), String::new());
        for (i, it) in self.items.iter().enumerate() {
            if it.flags & DEAD != 0 {
                continue;
            }
            moved[i] = items.len() as u32;
            let mut kept = *it;
            kept.parent = if it.parent == NONE { NONE } else { moved[it.parent as usize] };
            kept.name = names.len() as u32;
            kept.lower = lower.len() as u32;
            names.extend_from_slice(&self.names[it.name as usize..it.name as usize + usize::from(it.name_len)]);
            lower.push_str(&self.lower[it.lower as usize..it.lower as usize + usize::from(it.lower_len) + 1]);
            items.push(kept);
        }
        (self.items, self.names, self.lower, self.dead) = (items, names, lower, 0);
        for item in self.watches.values_mut() {
            *item = moved[*item as usize];
        }
        self.names.shrink_to_fit();
        self.lower.shrink_to_fit();
    }

    /// Order: create, moved-to, moved-from, delete.
    fn apply(&mut self, events: &[Event], fd: Option<i32>, device: u64) {
        let mut parents: std::collections::HashSet<u32> = events.iter().filter_map(|e| self.watches.get(&e.wd).copied()).collect();
        let mut children: HashMap<(u32, Vec<u8>), u32> = HashMap::new();
        for (i, it) in self.items.iter().enumerate() {
            if it.flags & DEAD == 0 && parents.contains(&it.parent) {
                children.insert((it.parent, self.name(i as u32).as_bytes().to_vec()), i as u32);
            }
        }
        let mut gone = false;
        for event in events {
            if event.mask & libc::IN_IGNORED != 0 {
                self.watches.remove(&event.wd);
                continue;
            }
            let Some(&parent) = self.watches.get(&event.wd) else { continue };
            if !self.alive(parent) || event.name.is_empty() || event.name[0] == b'.' {
                continue;
            }
            // A folder first seen in this batch: load its children now.
            if parents.insert(parent) {
                for (i, it) in self.items.iter().enumerate() {
                    if it.flags & DEAD == 0 && it.parent == parent {
                        children.insert((parent, self.name(i as u32).as_bytes().to_vec()), i as u32);
                    }
                }
            }
            let key = (parent, event.name.clone());
            if event.mask & (libc::IN_DELETE | libc::IN_MOVED_FROM) != 0 {
                if let Some(i) = children.remove(&key) {
                    gone |= self.items[i as usize].flags & DIR != 0;
                    self.remove(i);
                }
            } else if event.mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0 {
                // Hidden names stay out, as in the first scan (~/.cache made later, a .git).
                if event.name.first() == Some(&b'.') {
                    continue;
                }
                let name = OsStr::from_bytes(&event.name);
                let path = self.path(parent).join(name);
                let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
                let dir = meta.is_dir();
                if let Some(i) = children.remove(&key) {
                    gone |= self.items[i as usize].flags & DIR != 0;
                    self.remove(i);
                }
                if dir && skipped(name, &path) {
                    continue;
                }
                let at = self.add(parent, name, dir, seconds(meta.modified().unwrap_or(UNIX_EPOCH)));
                children.insert(key, at);
                if dir && meta.dev() == device {
                    self.scan(at, fd, device);
                }
            }
        }
        if gone {
            self.bury(fd);
        }
    }
}

/// Out of 100; lower-cased inputs.
fn fit(name: &str, query: &str, words: &[&str]) -> Option<u32> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| if stem.is_empty() { name } else { stem });
    let at_word = |word: &str| name.match_indices(word).any(|(at, _)| at == 0 || !name[..at].chars().next_back().is_some_and(char::is_alphanumeric));
    Some(if name == query {
        100
    } else if stem == query {
        96
    } else if name.starts_with(query) {
        88
    } else if at_word(query) {
        78
    } else if name.contains(query) {
        if query.chars().count() >= 3 { 60 } else { return None }
    } else if words.len() > 1 && words.iter().all(|w| name.contains(w)) {
        if words.iter().all(|w| at_word(w)) { 70 } else { 50 }
    } else {
        return None;
    })
}

#[cfg(test)]
pub fn rank(index: &Index, found: &[(u32, u32)], recent: &[String], most: usize) -> Vec<Found> {
    let listed: Vec<(u32, PathBuf, bool)> = found.iter().map(|(score, i)| (*score, index.path(*i), index.items[*i as usize].flags & DIR != 0)).collect();
    weigh(listed, recent, most)
}

/// Stats each candidate afresh (a few dozen), so mtimes are current and deleted files drop out.
fn weigh(listed: Vec<(u32, PathBuf, bool)>, recent: &[String], most: usize) -> Vec<Found> {
    let now = now();
    let mut found: Vec<Found> = listed
        .into_iter()
        .filter_map(|(score, path, dir)| {
            let meta = std::fs::symlink_metadata(&path).ok()?;
            let age = now.saturating_sub(seconds(meta.modified().unwrap_or(UNIX_EPOCH)));
            let fresh = match age {
                a if a < 86_400 => 80,
                a if a < 7 * 86_400 => 50,
                a if a < 30 * 86_400 => 20,
                _ => 0,
            };
            let path = path.to_string_lossy().into_owned();
            let opened = if recent.contains(&path) { 300 } else { 0 };
            Some(Found { path, dir, score: score + fresh + opened })
        })
        .collect();
    found.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.len().cmp(&b.path.len())));
    found.truncate(most);
    found
}

#[derive(Debug)]
struct Event {
    wd: i32,
    mask: u32,
    name: Vec<u8>,
}

const MASK: u32 = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_ONLYDIR | libc::IN_DONT_FOLLOW | libc::IN_EXCL_UNLINK;

fn watch(fd: i32, path: &Path) -> Option<i32> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `path` is NUL-terminated.
    let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), MASK) };
    (wd >= 0).then_some(wd)
}

fn events_in(buf: &[u8], out: &mut Vec<Event>) {
    let head = std::mem::size_of::<libc::inotify_event>();
    let mut at = 0;
    while at + head <= buf.len() {
        // SAFETY: the kernel wrote whole events; read without assuming alignment.
        let event: libc::inotify_event = unsafe { std::ptr::read_unaligned(buf[at..].as_ptr().cast()) };
        let len = event.len as usize;
        let raw = &buf[at + head..(at + head + len).min(buf.len())];
        let name = raw.split(|b| *b == 0).next().unwrap_or_default().to_vec();
        out.push(Event { wd: event.wd, mask: event.mask, name });
        at += head + len;
    }
}

fn lowly() {
    // SAFETY: syscalls affecting only this thread.
    unsafe {
        let tid = libc::gettid();
        libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, 19);
        // which=1 (IOPRIO_WHO_PROCESS, here the thread), class 3 (idle).
        libc::syscall(libc::SYS_ioprio_set, 1, tid, 3 << 13);
    }
}

static INDEX: OnceLock<Arc<RwLock<Index>>> = OnceLock::new();

pub fn start() -> Arc<RwLock<Index>> {
    INDEX
        .get_or_init(|| {
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
            keep(&home)
        })
        .clone()
}

/// Empty until the first scan finishes. Also returns the elapsed time.
pub fn find(query: &str, recent: &[String], most: usize) -> (Vec<Found>, Duration) {
    let began = Instant::now();
    let index = start();
    let found = {
        let Ok(index) = index.read() else { return (Vec::new(), began.elapsed()) };
        let found = index.find(query, most * 4);
        // Stat the disk after releasing the lock.
        found.iter().map(|(score, i)| (*score, index.path(*i), index.items[*i as usize].flags & DIR != 0)).collect::<Vec<_>>()
    };
    (weigh(found, recent, most), began.elapsed())
}

/// Rescans from scratch on inotify queue overflow.
pub fn keep(root: &Path) -> Arc<RwLock<Index>> {
    let index = Arc::new(RwLock::new(Index::new(root)));
    let kept = index.clone();
    let root = root.to_path_buf();
    let _ = std::thread::Builder::new().name("file-index".into()).spawn(move || {
        lowly();
        let device = std::fs::metadata(&root).map_or(0, |m| m.dev());
        loop {
            // SAFETY: creates an fd, closed below.
            let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
            let fd = (fd >= 0).then_some(fd);
            let began = Instant::now();
            // Swap in a fresh index, so searches continue meanwhile.
            let mut fresh = Index::new(&root);
            fresh.scan(0, fd, device);
            fresh.ready = true;
            fresh.items.shrink_to_fit();
            fresh.names.shrink_to_fit();
            fresh.lower.shrink_to_fit();
            if std::env::var_os("NAMI_LAUNCHER_TIMES").is_some() {
                eprintln!("file-index: {} names in {} ms, {} KB, {} folders watched ({} not)", fresh.len(), began.elapsed().as_millis(), fresh.bytes() / 1024, fresh.watches.len(), fresh.unwatched);
            }
            if let Ok(mut index) = kept.write() {
                *index = fresh;
            }
            let Some(fd) = fd else { return };
            let overflowed = follow(fd, &kept, device);
            // SAFETY: our fd, not used after this.
            unsafe { libc::close(fd) };
            if !overflowed {
                return;
            }
        }
    });
    index
}

/// True on queue overflow (caller rescans), false on error.
fn follow(fd: i32, index: &RwLock<Index>, device: u64) -> bool {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut events = Vec::new();
        // Gather events arriving within 60 ms of each other.
        let mut wait = -1;
        loop {
            let mut poll = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid pollfd.
            let ready = unsafe { libc::poll(&mut poll, 1, wait) };
            if ready < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return false;
            }
            if ready == 0 {
                break;
            }
            // SAFETY: reads at most buf.len() bytes into buf.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                return false;
            }
            events_in(&buf[..n as usize], &mut events);
            if events.iter().any(|e| e.mask & libc::IN_Q_OVERFLOW != 0) {
                return true;
            }
            wait = 60;
            if events.len() > 20_000 {
                break;
            }
        }
        let Ok(mut index) = index.write() else { return false };
        index.apply(&events, Some(fd), device);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nami-file-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["Documents/Trips", "Projects/site/node_modules/left-pad", "Projects/app/target/debug", "Projects/cached", ".hidden", "Music"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["Documents/Trips/Holiday plan.txt", "Documents/planets.md", "Documents/explanation.txt", "Documents/plan.txt", "Projects/site/node_modules/left-pad/plan.js", "Projects/app/target/debug/plan", "Projects/cached/CACHEDIR.TAG", "Projects/cached/plan2", ".hidden/plan", "Music/Plan B.flac"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        dir
    }

    fn names(index: &Index, query: &str) -> Vec<String> {
        index.find(query, 50).iter().map(|(_, i)| index.path(*i).strip_prefix(&index.root).unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn names_found_best_first_and_not_what_is_built_or_hidden() {
        let dir = tree("find");
        let mut index = Index::new(&dir);
        index.scan(0, None, std::fs::metadata(&dir).unwrap().dev());
        let plan = names(&index, "plan");
        assert_eq!(plan[0], "Documents/plan.txt");
        let mut starting: Vec<&str> = plan[1..3].iter().map(String::as_str).collect();
        starting.sort();
        assert_eq!(starting, ["Documents/planets.md", "Music/Plan B.flac"]);
        assert_eq!(plan[3..], ["Documents/Trips/Holiday plan.txt", "Documents/explanation.txt"]);
        assert_eq!(names(&index, "holiday txt"), ["Documents/Trips/Holiday plan.txt"]);
        assert_eq!(names(&index, "trips"), ["Documents/Trips"]);
        assert!(names(&index, "p").is_empty());
        assert_eq!(names(&index, "mu"), ["Music"]);
        assert!(index.find("node_modules", 10).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_opened_or_changed_lately_comes_first() {
        let dir = tree("rank");
        let mut index = Index::new(&dir);
        index.scan(0, None, std::fs::metadata(&dir).unwrap().dev());
        let opened = dir.join("Documents/explanation.txt").to_string_lossy().into_owned();
        let ranked = rank(&index, &index.find("plan", 50), std::slice::from_ref(&opened), 3);
        assert!(ranked[0].path.ends_with("Documents/plan.txt"), "{ranked:?}");
        assert_eq!(ranked[1].path, opened);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn until(index: &RwLock<Index>, query: &str, want: usize) -> Vec<String> {
        until_first(index, query, want, None)
    }

    fn until_first(index: &RwLock<Index>, query: &str, want: usize, first: Option<&str>) -> Vec<String> {
        for _ in 0..100 {
            let found = { let i = index.read().unwrap(); if !i.ready { Vec::new() } else { names(&i, query) } };
            if found.len() == want && first.is_none_or(|f| found.first().is_some_and(|x| x == f)) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        names(&index.read().unwrap(), query)
    }

    #[test]
    fn kept_up_to_date_as_files_are_made_moved_and_removed() {
        let dir = tree("follow");
        let index = keep(&dir);
        assert_eq!(until(&index, "plan", 5).len(), 5);
        std::fs::write(dir.join("Music/plankton.txt"), "x").unwrap();
        assert_eq!(until(&index, "plankton", 1), ["Music/plankton.txt"]);
        // No duplicates, though the folder was scanned while being written.
        assert_eq!(until(&index, "plan", 6).len(), 6);
        std::fs::create_dir_all(dir.join("Music/new/deeper")).unwrap();
        std::fs::write(dir.join("Music/new/deeper/song plan.ogg"), "x").unwrap();
        assert_eq!(until(&index, "song", 1), ["Music/new/deeper/song plan.ogg"]);
        std::fs::rename(dir.join("Music/new"), dir.join("Documents/moved")).unwrap();
        assert_eq!(until_first(&index, "song", 1, Some("Documents/moved/deeper/song plan.ogg")), ["Documents/moved/deeper/song plan.ogg"]);
        std::fs::write(dir.join("Documents/moved/deeper/song two"), "x").unwrap();
        assert_eq!(until(&index, "song", 2).len(), 2);
        std::fs::remove_dir_all(dir.join("Documents/moved")).unwrap();
        std::fs::remove_file(dir.join("Music/plankton.txt")).unwrap();
        assert!(until(&index, "song", 0).is_empty());
        assert!(until(&index, "plankton", 0).is_empty());
        std::fs::write(dir.join("Music/.plankton"), "x").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(names(&index.read().unwrap(), "plankton").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gone_is_made_room_for() {
        let dir = tree("compact");
        let mut index = Index::new(&dir);
        index.scan(0, None, std::fs::metadata(&dir).unwrap().dev());
        let before = index.len();
        let trips = (0..index.items.len() as u32).find(|i| index.name(*i) == "Trips").unwrap();
        index.remove(trips);
        index.bury(None);
        index.compact();
        assert_eq!(index.len(), before - 2);
        let plan = names(&index, "plan");
        assert_eq!((plan.len(), plan[0].as_str(), plan[3].as_str()), (4, "Documents/plan.txt", "Documents/explanation.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `NAMI_INDEX_BENCH=<folder> cargo test -- --ignored index_of_many`: 200,000 files.
    #[test]
    #[ignore]
    fn index_of_many() {
        let Some(root) = std::env::var_os("NAMI_INDEX_BENCH").map(PathBuf::from) else { return };
        let words = ["report", "holiday", "invoice", "photo", "notes", "draft", "budget", "plan", "letter", "scan", "music", "video", "project", "summary", "recipe"];
        if !root.join("done").exists() {
            for d in 0..2_000 {
                let folder = root.join(format!("{}/{} {d}/{}", words[d % 15], words[(d / 15) % 15], words[(d * 7) % 15]));
                std::fs::create_dir_all(&folder).unwrap();
                for f in 0..100 {
                    std::fs::write(folder.join(format!("{} {} {f:03}.txt", words[(d + f) % 15], words[(f * 3) % 15])), "").unwrap();
                }
            }
            std::fs::write(root.join("done"), "").unwrap();
        }
        let began = Instant::now();
        let mut index = Index::new(&root);
        index.scan(0, None, std::fs::metadata(&root).unwrap().dev());
        index.items.shrink_to_fit();
        index.names.shrink_to_fit();
        index.lower.shrink_to_fit();
        let read = began.elapsed();
        let mut times = Vec::new();
        for q in ["ho", "hol", "holiday", "budget 042", "recipe summary", "xyz", "draft 7"] {
            let began = Instant::now();
            let found = rank(&index, &index.find(q, 40), &[], 10);
            times.push(format!("{q:?}: {} in {:.2} ms", found.len(), began.elapsed().as_secs_f64() * 1000.));
        }
        eprintln!("{} names read in {} ms; {} KB ({} bytes each); {}", index.len(), read.as_millis(), index.bytes() / 1024, index.bytes() / index.len().max(1), times.join(", "));
    }
}
