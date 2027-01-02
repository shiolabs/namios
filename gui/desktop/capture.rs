//! Screenshots and recordings: the corner thumbnail for niri's shots, wf-recorder recording
//! with a bar Stop item, the area picker and the Super+Shift+5 toolbar.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use crate::look::Press;
use gpui::{
    App, Bounds, ClickEvent, Context, Entity, ExternalDragPayload, FileDragPaths, FocusHandle, FontWeight, Global, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, div, img, point, rgb, rgba, size,
};
use serde_json::json;

use crate::icons::glyph;
use crate::tip::Tip;
use crate::look::{color, px, text};
use crate::{bounded, motion, niri, surface};

const WIDE: f32 = 224.;
const TALL: f32 = 150.;
const STAYS: Duration = Duration::from_secs(5);
/// Room for the shadow, and distance from the screen edge.
const PAD: f32 = 14.;
const EDGE: f32 = 10.;

// ---------------------------------------------------------------- recording

#[derive(Clone)]
pub struct Recording {
    pid: i32,
    file: PathBuf,
    since: SystemTime,
}

impl Recording {
    pub fn seconds(&self) -> u64 {
        self.since.elapsed().map_or(0, |d| d.as_secs())
    }
}

#[derive(Default)]
pub struct Capture {
    pub recording: Option<Recording>,
    /// Prevents overlapping start/stop requests.
    busy: bool,
}

pub struct Shared(pub Entity<Capture>);
impl Global for Shared {}

/// Lets a restarted desktop adopt a running recording.
fn marker() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join("nami-recording")
}

fn is_recorder(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim_end() == "wf-recorder")
        && !std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.rsplit(')').next().is_some_and(|r| r.trim_start().starts_with('Z')))
}

fn adopted() -> Option<Recording> {
    let text = std::fs::read_to_string(marker()).ok()?;
    let mut lines = text.lines();
    let pid: i32 = lines.next()?.parse().ok()?;
    let file = PathBuf::from(lines.next()?);
    let since = UNIX_EPOCH + Duration::from_secs(lines.next()?.parse().ok()?);
    if is_recorder(pid) {
        Some(Recording { pid, file, since })
    } else {
        let _ = std::fs::remove_file(marker());
        None
    }
}

pub fn start(cx: &mut App) {
    let capture = cx.new(|_| Capture { recording: adopted(), busy: false });
    cx.set_global(Shared(capture.clone()));
    if capture.read(cx).recording.is_some() {
        tick(capture, cx);
    }
}

/// Updates the bar's timer; finishes a recording whose wf-recorder exited by itself.
fn tick(capture: Entity<Capture>, cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let (going, ended) = capture.update(cx, |c, cx| {
                let Some(r) = &c.recording else { return (false, None) };
                cx.notify();
                (true, (!c.busy && !is_recorder(r.pid)).then(|| r.clone()))
            });
            if let Some(r) = ended {
                let _ = cx.update(|cx| finish(r, cx));
            }
            if !going {
                return;
            }
        }
    })
    .detach();
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// In niri's screenshot name format.
fn stamp() -> String {
    let tm = crate::system::local_now();
    format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn recordings() -> PathBuf {
    home().join("Videos/Screen Recordings")
}

/// If recording, stops instead.
pub fn record(area: bool, cx: &mut App) {
    let capture = cx.global::<Shared>().0.clone();
    if capture.read(cx).recording.is_some() {
        stop(cx);
        return;
    }
    if capture.read(cx).busy {
        return;
    }
    if area {
        pick_area(cx);
    } else {
        begin(None, cx);
    }
}

/// Logical pixels: (gpui display uuid, x, y, width, height).
type Area = (Option<uuid::Uuid>, f32, f32, f32, f32);

fn begin(area: Option<Area>, cx: &mut App) {
    let capture = cx.global::<Shared>().0.clone();
    capture.update(cx, |c, _| c.busy = true);
    cx.spawn(async move |cx| {
        let started = cx.background_executor().spawn(async move { launch(area) }).await;
        let ticking = capture.clone();
        let going = capture.update(cx, |c, cx| {
            c.busy = false;
            let going = match started {
                Ok(r) => c.recording.replace(r).is_none(),
                Err(e) => {
                    crate::system::say("The screen couldn't be recorded", &e);
                    false
                }
            };
            cx.notify();
            going
        });
        if going {
            let _ = cx.update(|cx| tick(ticking, cx));
        }
    })
    .detach();
}

/// In niri's coordinates, across all screens. Asks niri.
fn placed((screen, x, y, w, h): Area) -> (i32, i32, i32, i32) {
    let places = niri::output_places();
    let (ox, oy) = places.iter().find(|(name, ..)| Some(surface::output_id(name)) == screen).or(places.first()).map_or((0, 0), |p| (p.1, p.2));
    (ox + x.round() as i32, oy + y.round() as i32, w.round() as i32, h.round() as i32)
}

/// Fails if wf-recorder exits within 800 ms: a plain sentence on screen, its own words in the journal.
fn launch(area: Option<Area>) -> Result<Recording, String> {
    launch_said(area).map_err(|raw| {
        eprintln!("screen recording: {raw}");
        if raw == NO_DISPLAY { raw } else { "The screen recording couldn't start.".to_string() }
    })
}

const NO_DISPLAY: &str = "No display found to record.";

fn launch_said(area: Option<Area>) -> Result<Recording, String> {
    let folder = recordings();
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let file = folder.join(format!("Screen Recording from {}.mp4", stamp()));
    let mut command = Command::new("wf-recorder");
    command.arg("-y").arg("-f").arg(&file).args(["-c", "libx264", "-p", "preset=veryfast", "-p", "crf=23", "-x", "yuv420p"]);
    match area {
        Some(area) => {
            let (x, y, w, h) = placed(area);
            // Even dimensions, required by chroma subsampling.
            command.arg("-g").arg(format!("{x},{y} {}x{}", w & !1, h & !1));
        }
        None => {
            let output = niri::focused_output_now().ok_or(NO_DISPLAY)?;
            command.arg("-o").arg(output);
        }
    }
    let log = marker().with_extension("log");
    let errors = std::fs::File::create(&log).map_err(|e| e.to_string())?;
    let mut child = {
        use std::os::unix::process::CommandExt;
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(errors).process_group(0).spawn().map_err(|e| format!("wf-recorder: {e}"))?
    };
    let pid = child.id() as i32;
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(Some(_)) = child.try_wait() {
            let said = std::fs::read_to_string(&log).unwrap_or_default();
            let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("wf-recorder stopped immediately.").to_string();
            let _ = std::fs::remove_file(&file);
            return Err(last);
        }
    }
    // Reap the child so it doesn't stay a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let since = SystemTime::now();
    let _ = std::fs::write(marker(), format!("{pid}\n{}\n{}\n", file.display(), now_secs()));
    Ok(Recording { pid, file, since })
}

pub fn stop(cx: &mut App) {
    let capture = cx.global::<Shared>().0.clone();
    let Some(r) = capture.update(cx, |c, cx| {
        cx.notify();
        if c.busy { None } else { c.busy = c.recording.is_some(); c.recording.take() }
    }) else {
        return;
    };
    let pid = r.pid;
    cx.spawn(async move |cx| {
        cx.background_executor()
            .spawn(async move {
                unsafe { libc::kill(pid, libc::SIGINT) };
                // wf-recorder finalizes the file on exit; slow for long recordings.
                for _ in 0..150 {
                    if !is_recorder(pid) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                unsafe { libc::kill(pid, libc::SIGKILL) };
            })
            .await;
        capture.update(cx, |c, cx| {
            c.busy = false;
            cx.notify();
        });
        let _ = cx.update(|cx| finish(r, cx));
    })
    .detach();
}

fn finish(r: Recording, cx: &mut App) {
    let capture = cx.global::<Shared>().0.clone();
    capture.update(cx, |c, cx| {
        c.recording = None;
        cx.notify();
    });
    let _ = std::fs::remove_file(marker());
    let length = r.since.elapsed().unwrap_or_default();
    let preview = cx.global::<crate::settings::Now>().0.read(cx).screenshots.preview;
    cx.spawn(async move |cx| {
        let file = r.file.clone();
        let picture = cx
            .background_executor()
            .spawn(async move {
                if std::fs::metadata(&file).map_or(true, |m| m.len() == 0) {
                    return Err(());
                }
                let poster = marker().with_extension("png");
                let _ = std::fs::remove_file(&poster);
                bounded::output(Command::new("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(&file).args(["-frames:v", "1", "-vf", "scale=640:-2"]).arg(&poster), Duration::from_secs(15));
                let small = small_picture(&poster);
                let _ = std::fs::remove_file(&poster);
                Ok(small)
            })
            .await;
        let _ = cx.update(|cx| match picture {
            Err(()) => crate::system::say("The recording couldn't be saved", "No video file was created."),
            Ok(_) if !preview => {
                let name = r.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                bounded::go(Command::new("notify-send").args(["-a", "Screen Recording", "-i", "video-x-generic", "--", "Screen Recording Saved", &format!("{name} was saved to Videos.")]).stderr(Stdio::null()));
            }
            Ok(picture) => show(r.file, picture, Some(length), cx),
        });
    })
    .detach();
}

// ---------------------------------------------------------------- the corner

/// Only shots saved to the screenshots folder, not a path a script asked for.
pub fn shot(path: Option<&str>, cx: &mut App) {
    let Some(path) = path.map(PathBuf::from) else { return };
    let wanted = cx.global::<crate::settings::Now>().0.read(cx).screenshots.clone();
    if !wanted.preview || path.parent() != Some(wanted.folder.as_path()) {
        return;
    }
    cx.spawn(async move |cx| {
        let file = path.clone();
        let picture = cx.background_executor().spawn(async move { small_picture(&file) }).await;
        if picture.is_some() {
            let _ = cx.update(|cx| show(path, picture, None, cx));
        }
    })
    .detach();
}

/// Suppresses niri's notification when the corner shows the shot, the file at `path`.
pub fn shown_instead(path: &str, wanted: &crate::settings::Settings) -> bool {
    wanted.screenshots.preview && Path::new(path).parent() == Some(wanted.screenshots.folder.as_path())
}

pub fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn escape(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Loaded at 2× for HiDPI, BGRA; also returns the original size.
fn small_picture(path: &Path) -> Option<(Arc<RenderImage>, u32, u32)> {
    let picture = image::open(path).ok()?;
    let (w, h) = (picture.width(), picture.height());
    let mut small = picture.thumbnail((WIDE * 2.) as u32, (TALL * 2.) as u32).to_rgba8();
    for pixel in small.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some((Arc::new(RenderImage::new(vec![image::Frame::new(small)])), w, h))
}

/// Fit inside WIDE × TALL, at least 72 × 56.
fn shown_size(w: u32, h: u32) -> (f32, f32) {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let (sw, sh) = if w / h > WIDE / TALL { (WIDE, WIDE * h / w) } else { (TALL * w / h, TALL) };
    (sw.max(72.), sh.max(56.))
}

pub struct Thumb {
    file: PathBuf,
    picture: Option<Arc<RenderImage>>,
    video: Option<Duration>,
    until: Instant,
    hovered: bool,
    /// Hidden until the drag ends.
    away: Option<Instant>,
    leaving: Option<Instant>,
    /// Moving right first swipes it away; any other direction drags the file.
    press: Option<(motion::Track, f32)>,
    swiping: std::rc::Rc<std::cell::Cell<bool>>,
    /// Logical pixels from its resting place.
    x: motion::Sprung,
    thrown: bool,
    room: f32,
    frame: Option<Instant>,
}

/// Also compared to the projected throw distance.
const SWIPE_FAR: f32 = 48.;

#[derive(Default)]
struct Showing(Option<WindowHandle<Thumb>>);
impl Global for Showing {}

#[derive(Clone)]
struct Dragged {
    file: PathBuf,
    picture: Option<Arc<RenderImage>>,
    /// A swipe moves the preview itself; no drag image.
    swiping: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.swiping.get() {
            return div().into_any_element();
        }
        div().w(px(96.)).h(px(64.)).rounded(crate::look::round(crate::look::shape::ROW)).overflow_hidden().opacity(0.85).shadow(crate::look::popup_shadow()).bg(rgb(color::panel())).when_some(self.picture.clone(), |d, p| d.child(img(p).size_full())).into_any_element()
    }
}

fn show(file: PathBuf, picture: Option<(Arc<RenderImage>, u32, u32)>, video: Option<Duration>, cx: &mut App) {
    if let Some(old) = cx.default_global::<Showing>().0.take() {
        let _ = old.update(cx, |_, window, _| window.remove_window());
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let (w, h) = picture.as_ref().map_or((WIDE, WIDE * 9. / 16.), |p| shown_size(p.1, p.2));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(display.bounds().origin, size(px(w + 2. * PAD), px(h + 2. * PAD))))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "nami-desktop:shot".into(),
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM | Anchor::RIGHT,
            margin: Some((px(0.), px(EDGE), px(EDGE), px(0.))),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let thumb = Thumb { file, picture: picture.map(|p| p.0), video, until: Instant::now() + STAYS, hovered: false, away: None, leaving: None, press: None, swiping: Default::default(), x: motion::Sprung::at(w + 2. * PAD), thrown: false, room: w + 2. * PAD, frame: None };
    let Ok(handle) = surface::said("a screenshot's preview", cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        cx.new(|_| thumb)
    })) else {
        return;
    };
    cx.set_global(Showing(Some(handle)));
    let _ = handle.update(cx, |_, window, cx| {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                // Window hover state reliably reports leaving.
                let over = cx.update(|window, _| window.is_window_hovered()).unwrap_or(false);
                let gone = this
                    .update(cx, |t, cx| {
                        let now = Instant::now();
                        match (t.leaving, t.away) {
                            (Some(at), _) => now >= at + Duration::from_millis(500) || (now >= at + Duration::from_millis(100) && t.x.now >= t.room * 0.95),
                            // Closing during the drag would cancel it.
                            (None, Some(at)) => now >= at + Duration::from_secs(30),
                            (None, None) => {
                                if t.hovered != over {
                                    t.hovered = over;
                                    cx.notify();
                                }
                                if over {
                                    t.until = t.until.max(now + Duration::from_secs(3));
                                } else if now >= t.until {
                                    t.leaving = Some(now);
                                    cx.notify();
                                }
                                false
                            }
                        }
                    })
                    .unwrap_or(true);
                if gone {
                    let _ = cx.update(|window, _| window.remove_window());
                    return;
                }
            }
        })
        .detach();
    });
}

pub fn dismiss(cx: &mut App) {
    if let Some(window) = cx.default_global::<Showing>().0 {
        let _ = window.update(cx, |t, _, cx| t.leave(cx));
    }
}

impl Thumb {
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.leaving.is_none() {
            self.leaving = Some(Instant::now());
            self.x.aim(self.room);
            self.frame = None;
            cx.notify();
        }
    }

    /// Screenshots open in Satty; recordings, or anything without Satty, in the default app.
    fn open(&mut self, cx: &mut Context<Self>) {
        if self.video.is_none() && markup_here() {
            markup(&self.file);
        } else {
            bounded::go(Command::new("xdg-open").arg(&self.file).stdout(Stdio::null()).stderr(Stdio::null()));
        }
        self.leave(cx);
    }

    fn pressed(&mut self, at: Point<Pixels>) {
        // The offset may be mid-animation.
        self.press = Some((motion::Track::new(f32::from(at.x), f32::from(at.y), self.x.now), f32::from(at.x)));
        self.swiping.set(false);
    }

    fn dragged(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((track, from)) = &mut self.press else { return };
        let was = track.way;
        let moved = track.moved(f32::from(at.x), f32::from(at.y));
        // Decided once: rightwards means a swipe.
        if was.is_none() && track.way == Some(motion::Way::Along) && f32::from(at.x) > *from {
            self.swiping.set(true);
        }
        if let Some(x) = moved.filter(|_| self.swiping.get()) {
            self.x.hold(motion::banded(x, 0., f32::INFINITY, self.room));
            self.until = self.until.max(Instant::now() + Duration::from_secs(2));
            cx.notify();
        }
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some((track, _)) = self.press.take() else { return };
        if !self.swiping.get() {
            return;
        }
        let (at, speed) = (self.x.now, track.speed());
        if motion::goes(at, speed, SWIPE_FAR) {
            // The file stays saved.
            self.leave(cx);
            self.x.throw(at, speed.max(600.), self.room);
            self.thrown = true;
        } else {
            self.x.throw(at, speed, 0.);
            self.thrown = true;
            self.swiping.set(false);
        }
        self.frame = None;
        cx.notify();
    }

    fn menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.until = Instant::now() + Duration::from_secs(20);
        let entry = |label: &str, id: i32| crate::menu::Entry { label: label.into(), enabled: true, separator: false, ticked: false, children: Vec::new(), keys: None, id };
        let line = crate::menu::Entry { label: String::new(), enabled: false, separator: true, ticked: false, children: Vec::new(), keys: None, id: 0 };
        let mut entries = vec![entry("Open", 1)];
        if self.video.is_none() && markup_here() {
            entries.push(entry("Markup", 5));
        }
        entries.extend([entry("Show in Files", 2), entry("Copy", 3), entry("Share\u{2026}", 6), line, entry("Move to Trash", 4)]);
        let me = cx.entity().downgrade();
        let file = self.file.clone();
        let video = self.video.is_some();
        crate::menu::open(window.window_handle(), Bounds::new(at, size(gpui::px(1.), gpui::px(1.))), crate::menu::Place::Above, entries, std::rc::Rc::new(move |id, cx: &mut App| {
            match id {
                1 => {
                    bounded::go(Command::new("xdg-open").arg(&file).stdout(Stdio::null()).stderr(Stdio::null()));
                }
                5 => markup(&file),
                2 => {
                    bounded::go(Command::new("nautilus").arg("--select").arg(&file).stdout(Stdio::null()).stderr(Stdio::null()));
                }
                3 => copy(&file, video),
                6 => crate::share_sheet::show(vec![file.to_string_lossy().into_owned()], if video { crate::share_apps::Gets::Them } else { crate::share_apps::Gets::CopyBeside }, cx),
                4 => {
                    let file = file.clone();
                    std::thread::spawn(move || trash(&file));
                }
                _ => {}
            };
            let _ = me.update(cx, |t, cx| if id == 3 { t.until = Instant::now() + Duration::from_secs(2) } else { t.leave(cx) });
        }), cx);
    }
}

fn markup_here() -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| d.join("satty").is_file()))
}

fn markup(file: &Path) {
    bounded::go(Command::new("satty").arg("--filename").arg(file).arg("--output-filename").arg(file).args(["--copy-command", "wl-copy", "--early-exit"]).stdout(Stdio::null()).stderr(Stdio::null()));
}

/// A picture as `image/png`, a recording as `text/uri-list`.
fn copy(file: &Path, video: bool) {
    let mut command = Command::new("wl-copy");
    if video {
        command.args(["--type", "text/uri-list"]).arg(format!("file://{}", escape(&file.to_string_lossy())));
        bounded::go(&mut command);
    } else if let Ok(picture) = std::fs::File::open(file) {
        if let Ok(mut child) = command.args(["--type", "image/png"]).stdin(picture).spawn() {
            std::thread::spawn(move || child.wait());
        }
    }
}

/// Freedesktop Trash, so it can be restored.
fn trash(file: &Path) {
    let trash = home().join(".local/share/Trash");
    let (files, info) = (trash.join("files"), trash.join("info"));
    let _ = std::fs::create_dir_all(&files);
    let _ = std::fs::create_dir_all(&info);
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut there = name.clone();
    let mut n = 1;
    while files.join(&there).exists() || info.join(format!("{there}.trashinfo")).exists() {
        n += 1;
        there = format!("{n}.{name}");
    }
    let tm = crate::system::local_now();
    let when = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec);
    if std::fs::write(info.join(format!("{there}.trashinfo")), format!("[Trash Info]\nPath={}\nDeletionDate={when}\n", escape(&file.to_string_lossy()))).is_ok()
        && std::fs::rename(file, files.join(&there)).is_err()
    {
        let _ = std::fs::remove_file(info.join(format!("{there}.trashinfo")));
    }
}

impl Render for Thumb {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.away.is_some() {
            // Clicks pass through while hidden.
            window.set_input_region(Some(&[]));
            return div().into_any_element();
        }
        let me = cx.entity().downgrade();
        let length = self.video.map(|d| d.as_secs()).map(|s| format!("{}:{:02}", s / 60, s % 60));
        let dragged = Dragged { file: self.file.clone(), picture: self.picture.clone(), swiping: self.swiping.clone() };
        let swiping = self.swiping.clone();
        // Reduce motion fades in place; Animations off appears at once.
        self.room = f32::from(window.viewport_size().width);
        let t = Instant::now();
        let dt = self.frame.map_or(0., |f| (t - f).as_secs_f32().min(0.05));
        self.frame = Some(t);
        let held = self.swiping.get() && self.press.is_some();
        if !held {
            if self.leaving.is_none() && self.x.to != 0. && !self.swiping.get() {
                self.x.aim(0.);
            }
            if cx.reduce_motion() {
                self.x.snap();
            }
            let spring = if self.thrown { motion::THROWN } else if self.leaving.is_some() { motion::CLOSE } else { motion::OPEN };
            if self.x.step(spring, dt) {
                window.request_animation_frame();
            } else {
                self.thrown = false;
            }
        }
        let fading = motion::reduced() && !held && !self.thrown;
        let offset = if fading { 0. } else { self.x.now };
        let opacity = if fading { 1. - (self.x.now / self.room.max(1.)).clamp(0., 1.) } else if self.leaving.is_some() { 1. - (self.x.now / self.room.max(1.)).clamp(0., 1.) } else { 1. };
        let card = div()
            .id("shot")
            .relative()
            .size_full()
            // Opaque: blur behind such a thin frame would only blur its edge.
            .rounded(crate::look::round(crate::look::shape::CARD))
            .border_1()
            .border_color(crate::look::line_or(rgb(color::line())))
            .bg(rgb(color::panel()))
            .shadow({
                let mut shadow = crate::look::lifted_shadow();
                shadow.extend(crate::look::module_edge());
                shadow
            })
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, _| this.pressed(e.position)))
            .on_drag_move::<Dragged>(cx.listener(|this, e: &gpui::DragMoveEvent<Dragged>, _, cx| this.dragged(e.event.position, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.let_go(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| this.let_go(cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, window, cx| this.menu(e.position, window, cx)))
            .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
            .external_drag_payload(move |d: &Dragged, _, cx| {
                if swiping.get() {
                    return None;
                }
                let me = me.clone();
                cx.defer(move |cx| {
                    let _ = me.update(cx, |t, cx| {
                        t.away = Some(Instant::now());
                        cx.notify();
                    });
                });
                Some(ExternalDragPayload::Files(FileDragPaths::new([(d.file.clone(), false)])))
            })
            .child(match self.picture.clone() {
                Some(picture) => div().size_full().p(px(3.)).child(div().size_full().rounded(crate::look::round(crate::look::shape::CARD - 4.)).overflow_hidden().child(img(picture).size_full().object_fit(gpui::ObjectFit::Cover))).into_any_element(),
                None => div().size_full().flex().items_center().justify_center().child(glyph("video", 28., color::muted())).into_any_element(),
            })
            .when_some(length, |d, length| {
                d.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .bottom(px(8.))
                        .h(px(22.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(crate::look::ends(22.))
                        .bg(rgba(0x0b0d12b8))
                        .text_color(rgb(0xf5f5f7))
                        .text_size(px(text::META))
                        .font_weight(FontWeight::MEDIUM)
                        .child(glyph("play", 10., 0xf5f5f7))
                        .child(length),
                )
            })
            .when(self.hovered, |d| {
                d.child(
                    div()
                        .id("put-away")
                        .absolute()
                        .top(px(-8.))
                        .left(px(-8.))
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(color::panel()))
                        .shadow(crate::look::knob_shadow())
                        .hover(|s| s.bg(rgb(color::soft())))
                        .press()
                        .role(gpui::Role::Button)
                        .aria_label("Close")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.leave(cx);
                        }))
                        .tip("Close")
                        .child(glyph("close", 12., color::text())),
                )
            });
        let shown = card.left(gpui::px(offset)).opacity(opacity);
        div().size_full().p(px(PAD)).font_family(crate::look::font()).font_features(crate::look::figures()).child(shown).into_any_element()
    }
}

// ---------------------------------------------------------------- an area to record

pub struct Picking {
    screen: Option<uuid::Uuid>,
    from: Option<Point<Pixels>>,
    to: Option<Point<Pixels>>,
    picked: bool,
    focus: FocusHandle,
}

#[derive(Default)]
struct PickingOpen(Option<WindowHandle<Picking>>);
impl Global for PickingOpen {}

fn pick_area(cx: &mut App) {
    if let Some(window) = cx.default_global::<PickingOpen>().0.take() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let screen = display.uuid().ok();
    let mut options = surface::over_screen("record-area", display.as_ref());
    // Covers the bar too, so drag coordinates map directly.
    if let WindowKind::LayerShell(layer) = &mut options.kind {
        layer.exclusive_zone = Some(gpui::px(-1.));
    }
    let opened = surface::said("the area to record", cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        cx.new(|cx: &mut Context<Picking>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Picking { screen, from: None, to: None, picked: false, focus }
        })
    }));
    cx.set_global(PickingOpen(opened.ok()));
}

impl Picking {
    /// Normalised to top-left origin, in this screen's pixels.
    fn area(&self) -> Option<Bounds<Pixels>> {
        let (a, b) = (self.from?, self.to?);
        Some(Bounds::new(point(a.x.min(b.x), a.y.min(b.y)), size((a.x - b.x).abs(), (a.y - b.y).abs())))
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(area) = self.area().filter(|_| self.picked) else { return };
        let picked: Area = (self.screen, f32::from(area.origin.x), f32::from(area.origin.y), f32::from(area.size.width), f32::from(area.size.height));
        window.remove_window();
        // Wait for the overlay to leave the screen so it isn't recorded.
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = cx.update(|cx| begin(Some(picked), cx));
        })
        .detach();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            // A held Esc that closed something else would close this too.
            "escape" if event.is_held => {}
            "escape" => window.remove_window(),
            "enter" | "space" => self.go(window, cx),
            _ => {}
        }
    }
}

impl Render for Picking {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = window.viewport_size();
        let shade = rgba(0x0b0d1270);
        let mut root = div()
            .size_full()
            .relative()
            .cursor_crosshair()
            .touch_drags()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .text_size(px(text::CALLOUT))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                this.from = Some(e.position);
                this.to = Some(e.position);
                this.picked = false;
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) && this.from.is_some() && !this.picked {
                    this.to = Some(e.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                let big = this.area().is_some_and(|a| f32::from(a.size.width) >= 16. && f32::from(a.size.height) >= 16.);
                this.picked = big;
                if !big {
                    this.from = None;
                    this.to = None;
                }
                cx.notify();
            }));
        let hint = |text: &'static str| {
            div().h(px(32.)).px(px(14.)).flex().items_center().rounded(crate::look::ends(32.)).bg(surface::panel_fill(cx)).border_1().border_color(crate::look::line_or(rgb(color::line()))).shadow(crate::look::popup_shadow()).text_color(rgb(color::text())).child(text)
        };
        let Some(area) = self.area() else {
            return root.bg(shade).child(div().absolute().top(px(64.)).left_0().right_0().flex().justify_center().child(hint("Drag to select an area to record  ·  Press Esc to cancel")));
        };
        let (x, y, w, h) = (area.origin.x, area.origin.y, area.size.width, area.size.height);
        root = root
            .child(div().absolute().left_0().top_0().w(screen.width).h(y).bg(shade))
            .child(div().absolute().left_0().top(y + h).w(screen.width).h((screen.height - y - h).max(gpui::px(0.))).bg(shade))
            .child(div().absolute().left_0().top(y).w(x).h(h).bg(shade))
            .child(div().absolute().left(x + w).top(y).w((screen.width - x - w).max(gpui::px(0.))).h(h).bg(shade))
            .child(div().absolute().left(x - gpui::px(2.)).top(y - gpui::px(2.)).w(w + gpui::px(4.)).h(h + gpui::px(4.)).border_1().border_color(rgba(0x0b0d1259)))
            .child(div().absolute().left(x - gpui::px(1.)).top(y - gpui::px(1.)).w(w + gpui::px(2.)).h(h + gpui::px(2.)).border_1().border_color(rgba(0xffffffe6)));
        let label = format!("{} × {}", f32::from(w).round() as i32, f32::from(h).round() as i32);
        let room = f32::from(screen.height - y - h) > 64. * crate::look::scale();
        let under = if room { y + h + gpui::px(12.) } else { (y + h - px(48.)).max(gpui::px(8.)) };
        let across = px(440.);
        let left = (x + w / 2. - across / 2.).max(gpui::px(8.)).min((screen.width - across - gpui::px(8.)).max(gpui::px(0.)));
        let row = div().absolute().left(left).top(under).w(across).flex().justify_center();
        if !self.picked {
            return root.child(row.child(hint_owned(label, cx)));
        }
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .h(px(32.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(crate::look::ends(32.))
                .cursor_pointer()
                .press()
                .font_weight(FontWeight::MEDIUM)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(primary, |d| d.bg(rgb(color::bad())).text_color(rgb(color::on_bad())).hover(|s| s.opacity(0.9)).child(div().size(px(8.)).rounded_full().bg(rgb(color::on_bad()))))
                .when(!primary, |d| d.bg(surface::panel_fill(cx)).border_1().border_color(rgb(color::line())).text_color(rgb(color::text())).hover(|s| s.bg(rgb(color::soft()))))
                .child(label)
        };
        root.child(
            row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .p(px(6.))
                    .rounded(crate::look::ends(44.))
                    .bg(surface::panel_fill(cx))
                    .border_1()
                    .border_color(crate::look::line_or(rgb(color::line())))
                    .shadow(crate::look::lifted_shadow())
                    .child(div().px(px(8.)).text_color(rgb(color::muted())).child(label))
                    .child(button("cancel", "Cancel", false).on_click(|_, window, _| window.remove_window()))
                    .child(button("record", "Record", true).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.go(window, cx)))),
            ),
        )
    }
}

fn hint_owned(text: String, cx: &App) -> gpui::Div {
    div().h(px(28.)).px(px(12.)).flex().items_center().rounded(crate::look::ends(28.)).bg(surface::panel_fill(cx)).border_1().border_color(crate::look::line_or(rgb(color::line()))).shadow(crate::look::popup_shadow()).text_color(rgb(color::text())).child(text)
}

// ---------------------------------------------------------------- Super+Shift+5

const TOOLS: [(&str, &str, &str); 6] = [
    ("screen", "Screen", "monitor"),
    ("window", "Window", "window"),
    ("area", "Area", "area"),
    ("text", "Extract Text", "scan-text"),
    ("record", "Record Screen", "record-screen"),
    ("record-area", "Record Area", "record-area"),
];

pub struct Panel {
    selected: usize,
    recording: bool,
    focus: FocusHandle,
}

#[derive(Default)]
struct PanelOpen(Option<WindowHandle<Panel>>);
impl Global for PanelOpen {}

pub fn panel(cx: &mut App) {
    if let Some(window) = cx.default_global::<PanelOpen>().0.take() {
        if window.update(cx, |_, window, _| window.remove_window()).is_ok() {
            return;
        }
    }
    let Some(display) = surface::display_in_use(cx) else { return };
    let recording = cx.global::<Shared>().0.read(cx).recording.is_some();
    let outside = surface::catch_outside(display.as_ref(), cx);
    let options = surface::over_screen("capture", display.as_ref());
    let opened = surface::said("the screenshot tools", cx.open_window(options, |window, cx| {
        surface::follow_theme(window, cx);
        cx.new(|cx: &mut Context<Panel>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Panel { selected: if recording { 4 } else { 0 }, recording, focus }
        })
    }));
    surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(PanelOpen(opened.ok()));
}

/// While recording, one Stop replaces the two Record items.
fn tools(recording: bool) -> Vec<(&'static str, &'static str, &'static str)> {
    if recording {
        let mut list = TOOLS[..4].to_vec();
        list.push(("stop", "Stop Recording", "stop"));
        list
    } else {
        TOOLS.to_vec()
    }
}

/// Callers must wait until their own surface has left the screen.
pub fn take(what: &'static str, cx: &mut App) {
    let shot = |kind: &str| match kind {
        "screen" => Some(json!({"ScreenshotScreen": {"write_to_disk": true, "show_pointer": false, "path": null}})),
        "window" => Some(json!({"ScreenshotWindow": {"id": null, "write_to_disk": true, "show_pointer": false, "path": null}})),
        "area" => Some(json!({"Screenshot": {"show_pointer": false, "path": null}})),
        _ => None,
    };
    match what {
        "record" => record(false, cx),
        "record-area" => record(true, cx),
        "text" => crate::text_screen::open(cx),
        "stop" => stop(cx),
        kind => {
            if let Some(action) = shot(kind) {
                niri::act(action);
            }
        }
    }
}

impl Panel {
    fn choose(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((what, ..)) = tools(self.recording).get(index).copied() else { return };
        window.remove_window();
        // Screen captures must wait until the toolbar is gone.
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let _ = cx.update(|cx| take(what, cx));
        })
        .detach();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = tools(self.recording).len();
        match event.keystroke.key.as_str() {
            // A held Esc that closed something else would close this too.
            "escape" if event.is_held => {}
            "escape" => window.remove_window(),
            "enter" | "space" => self.choose(self.selected, window, cx),
            "right" | "down" => self.selected = (self.selected + 1) % n,
            "tab" if !event.keystroke.modifiers.shift => self.selected = (self.selected + 1) % n,
            "left" | "up" | "tab" => self.selected = (self.selected + n - 1) % n,
            _ => return,
        }
        cx.notify();
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = tools(self.recording);
        let mut row = div().flex().items_center().gap(px(2.));
        for (i, (what, label, icon)) in list.iter().copied().enumerate() {
            if i == 4 {
                row = row.child(div().w(px(1.)).h(px(44.)).mx(px(6.)).bg(rgb(color::line())));
            }
            let on = i == self.selected;
            let tone = if what == "stop" { color::bad() } else if on { color::text() } else { color::muted() };
            row = row.child(
                div()
                    .id(what)
                    .min_w(px(92.))
                    .px(px(5.))
                    .h(px(68.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .rounded(crate::look::round(crate::look::shape::CARD))
                    .cursor_pointer()
                    .press_row()
                    .when(on, |d| d.bg(rgb(color::soft())))
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.selected != i {
                            this.selected = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.choose(i, window, cx)))
                    .child(glyph(icon, 22., tone))
                    .child(div().whitespace_nowrap().text_size(px(text::META)).text_color(rgb(if on { color::text() } else { color::muted() })).child(label)),
            );
        }
        let folder = cx.global::<crate::settings::Now>().0.read(cx).screenshots.folder.clone();
        let saved = folder.strip_prefix(home()).map_or_else(|_| folder.display().to_string(), |p| p.display().to_string().replace('/', " › "));
        let foot = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .px(px(10.))
            .pt(px(2.))
            .text_size(px(text::META))
            .text_color(rgb(color::muted()))
            .child(format!("Saved to {saved} and copied"))
            .child(surface::word_button("options", "Options…", cx).on_click(|_, window, _| {
                window.remove_window();
                niri::open_settings("keyboard");
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(px(96.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
            .text_size(px(text::BODY))
            .text_color(rgb(color::text()))
            .font_family(crate::look::font()).font_features(crate::look::figures())
            .child(
                div()
                    .id("panel")
                    .relative()
                    .children(surface::glass_region(crate::look::shape::FLOATING, cx))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(8.))
                    .rounded(crate::look::round(crate::look::shape::FLOATING))
                    .border_1()
                    .border_color(crate::look::line_or(rgb(color::line())))
                    .bg(surface::panel_fill(cx))
                    .shadow(crate::look::lifted_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(row)
                    .child(foot),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_uri_reads_back() {
        let path = "/home/a b/Pictures/Screenshots/Screenshot from 2026-11-03 14-02-11.png";
        assert_eq!(unescape(&escape(path)), path);
        assert_eq!(unescape("/x%20y%2"), "/x y%2");
    }

    #[test]
    fn shown_in_its_shape() {
        assert_eq!(shown_size(1920, 1080), (WIDE, WIDE * 1080. / 1920.));
        assert_eq!(shown_size(500, 1000), (TALL * 0.5, TALL));
        assert_eq!(shown_size(400, 1000), (72., TALL));
        assert_eq!(shown_size(4000, 10), (WIDE, 56.));
    }
}
