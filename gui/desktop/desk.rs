//! Desktop icons for ~/Desktop on the main screen's wallpaper surface: selection, drag and
//! drop, rename and context menus. Positions are kept in ~/.local/state/nami/desktop-files.
//! niri gives the on-demand layer surface the keyboard only when clicked.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::*;
use gpui::{App, Context, Entity, ExternalDragPayload, ExternalPaths, FileDragPaths, Focusable, FocusHandle, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformDisplay, Point, SharedString, TextRun, WeakEntity, Window, div, img, rgb, rgba};

use crate::desk_layout::{self as layout, Area, Cell, Kept, Sort, Way};
use crate::input::TextInput;
use crate::look::{color, px, text};
use crate::settings::Now;

/// The top-left screen in the arrangement.
pub fn main_display(displays: &[Rc<dyn PlatformDisplay>]) -> Option<Rc<dyn PlatformDisplay>> {
    displays
        .iter()
        .min_by_key(|d| {
            let at = d.bounds().origin;
            let (x, y) = (f32::from(at.x) as i64, f32::from(at.y) as i64);
            ((x, y) != (0, 0), x + y, x)
        })
        .cloned()
}

#[derive(Clone, PartialEq)]
pub struct File {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
    pub mime: String,
    pub modified: u64,
    pub icon: Option<PathBuf>,
    pub thumb: Option<(PathBuf, (u32, u32))>,
    pub app: Option<String>,
}

impl File {
    pub fn shown(&self) -> &str {
        self.app.as_deref().unwrap_or(&self.name)
    }
}

/// Created if missing; None if the user has none.
fn folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let said = std::fs::read_to_string(config.join("user-dirs.dirs")).ok();
    let dir = layout::desktop_folder(said.as_deref(), &home)?;
    if !dir.is_dir() {
        std::fs::create_dir_all(&dir).ok()?;
    }
    Some(dir)
}

fn kept_file() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
    Some(state.join("nami/desktop-files"))
}

fn read_kept() -> Kept {
    kept_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| layout::kept_of(&t)).unwrap_or_default()
}

fn write_kept(kept: &Kept) {
    let Some(file) = kept_file() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let new = file.with_extension("new");
    if std::fs::write(&new, layout::kept_text(kept)).is_ok() {
        let _ = std::fs::rename(&new, &file);
    }
}

fn globs() -> &'static layout::Globs {
    static GLOBS: OnceLock<layout::Globs> = OnceLock::new();
    GLOBS.get_or_init(|| {
        let mut g = layout::Globs::default();
        // Earlier data dirs win.
        for dir in crate::apps::data_dirs() {
            let mime = dir.join("mime");
            if let Ok(t) = std::fs::read_to_string(mime.join("globs2")) {
                g.add_globs2(&t);
            }
            if let Ok(t) = std::fs::read_to_string(mime.join("icons")) {
                g.add_icons(&t, false);
            }
            if let Ok(t) = std::fs::read_to_string(mime.join("generic-icons")) {
                g.add_icons(&t, true);
            }
        }
        g
    })
}

/// Searches mimetypes and places icons, namiOS's slate folders first. Cached.
fn icon_named(names: &[String]) -> Option<PathBuf> {
    static FOUND: Mutex<Option<HashMap<String, Option<PathBuf>>>> = Mutex::new(None);
    let key = names.join(",");
    if let Some(found) = FOUND.lock().ok().and_then(|f| f.as_ref()?.get(&key).cloned()) {
        return found;
    }
    const PLACES: [&str; 14] = ["scalable/places", "scalable/mimetypes", "512x512/mimetypes", "256x256/mimetypes", "256x256/places", "128x128/mimetypes", "96x96/mimetypes", "64x64/mimetypes", "64x64/places", "48x48/mimetypes", "48x48/places", "32x32/mimetypes", "512x512/places", "128x128/places"];
    let dirs = crate::apps::data_dirs();
    let found = names.iter().find_map(|name| {
        dirs.iter().find_map(|dir| {
            ["nami", "Adwaita", "hicolor"].iter().find_map(|theme| {
                PLACES.iter().find_map(|sub| ["svg", "png"].iter().map(|ext| dir.join("icons").join(theme).join(sub).join(format!("{name}.{ext}"))).find(|f| f.is_file()))
            })
        })
    });
    if let Ok(mut f) = FOUND.lock() {
        f.get_or_insert_with(HashMap::new).insert(key, found.clone());
    }
    found
}

fn seconds(t: std::io::Result<SystemTime>) -> u64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn read(dir: &Path) -> Vec<File> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.contains('\n') {
            continue;
        }
        let path = entry.path();
        // Falls back to the link itself if broken.
        let meta = std::fs::metadata(&path).or_else(|_| entry.metadata());
        let Ok(meta) = meta else { continue };
        let folder = meta.is_dir();
        let mime = if folder {
            "inode/directory".to_string()
        } else {
            globs().mime_of(&name).map(str::to_string).unwrap_or_else(|| {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 != 0 { "application/x-executable".into() } else { "text/plain".into() }
            })
        };
        let mut icon = if folder { icon_named(&["folder".into()]) } else { icon_named(&globs().icon_names(&mime)) };
        let app = (!folder && name.ends_with(".desktop") && meta.len() < 256 * 1024).then(|| std::fs::read_to_string(&path).ok()).flatten().and_then(|t| layout::launcher_of(&t)).map(|(shown, picture)| {
            if let Some(found) = picture.and_then(|p| crate::apps::tray_icon(&p, "")) {
                icon = Some(found);
            }
            shown
        });
        files.push(File { name, path, folder, mime, modified: seconds(meta.modified()), icon, thumb: None, app });
    }
    files.sort_by(|a, b| layout::natural(&a.name, &b.name));
    files
}

/// Cached in ~/.cache/nami/desktop-thumbnails by file and mtime, at 2× for HiDPI.
fn thumbnails(files: &mut [File], make: bool) -> bool {
    let Some(cache) = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache"))) else { return false };
    let cache = cache.join("nami/desktop-thumbnails");
    let mut any = false;
    for file in files.iter_mut().filter(|f| matches!(f.mime.as_str(), "image/png" | "image/jpeg" | "image/webp")) {
        let size = std::fs::metadata(&file.path).map_or(0, |m| m.len());
        if size == 0 || size > 60_000_000 {
            continue;
        }
        use sha2::Digest;
        let key = sha2::Sha256::digest(format!("{}\n{}\n{size}", file.path.display(), file.modified).as_bytes());
        let name: String = key.iter().take(16).map(|b| format!("{b:02x}")).collect();
        let thumb = cache.join(format!("{name}.png"));
        let made = image::image_dimensions(&thumb).ok().or_else(|| {
            if !make {
                return None;
            }
            let picture = image::open(&file.path).ok()?;
            let small = picture.thumbnail(256, 256);
            let _ = std::fs::create_dir_all(&cache);
            let new = thumb.with_extension("new");
            small.save_with_format(&new, image::ImageFormat::Png).ok()?;
            std::fs::rename(&new, &thumb).ok()?;
            Some((small.width(), small.height()))
        });
        if let Some(dims) = made {
            file.thumb = Some((thumb, dims));
            any = true;
        }
    }
    any
}

/// inotify on its own thread; nothing polls.
fn changes(dir: PathBuf) -> futures::channel::mpsc::UnboundedReceiver<()> {
    let (tell, heard) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        use std::os::unix::ffi::OsStrExt;
        while !tell.is_closed() {
            if let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) {
                let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
                if fd >= 0 {
                    let what = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_ATTRIB | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
                    if unsafe { libc::inotify_add_watch(fd, path.as_ptr(), what) } >= 0 {
                        let _ = tell.unbounded_send(());
                        let mut said = [0u8; 4096];
                        loop {
                            let n = unsafe { libc::read(fd, said.as_mut_ptr().cast(), said.len()) };
                            if n <= 0 || tell.unbounded_send(()).is_err() || !dir.is_dir() {
                                break;
                            }
                        }
                    }
                    unsafe { libc::close(fd) };
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    heard
}

#[derive(Clone)]
pub struct Dragged {
    names: Vec<String>,
    paths: Vec<(PathBuf, bool)>,
    lead: String,
    /// Hit box corner to pointer, logical pixels.
    grab: Rc<std::cell::Cell<(f32, f32)>>,
    faces: Rc<Vec<(Face, f32, f32)>>,
    from: (f32, f32),
}

#[derive(Clone)]
struct Face {
    file: File,
    lines: Vec<String>,
    width: f32,
}

/// Over windows the compositor draws the drag image instead.
struct Ghost {
    faces: Rc<Vec<(Face, f32, f32)>>,
    from: (f32, f32),
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let from = self.from;
        div().font_family(crate::look::font()).opacity(0.7).children(self.faces.iter().map(move |(face, x, y)| div().absolute().left(px(*x - from.0)).top(px(*y - from.1)).child(face_of(face, Look::Plain))))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    /// `active` is false while the desktop doesn't have the keyboard.
    Picked { active: bool },
}

fn face_of(face: &Face, look: Look) -> gpui::Div {
    let lit = matches!(look, Look::Picked { .. });
    let picture: gpui::AnyElement = match (&face.file.thumb, &face.file.icon) {
        (Some((thumb, (w, h))), _) => {
            let longest = (*w).max(*h).max(1) as f32;
            let (pw, ph) = ((layout::ICON - 8.) * *w as f32 / longest, (layout::ICON - 8.) * *h as f32 / longest);
            div()
                .w(px(pw.max(8.) + 4.))
                .h(px(ph.max(8.) + 4.))
                .p(px(2.))
                .bg(rgb(0xffffff))
                .rounded(crate::look::round(2.))
                .shadow(crate::look::soft_shadow())
                .child(img(thumb.clone()).size_full())
                .into_any_element()
        }
        (None, Some(icon)) => img(crate::pictures::sharp(icon, layout::ICON)).size(px(layout::ICON)).into_any_element(),
        (None, None) => crate::icons::glyph(if face.file.folder { "folder" } else { "text" }, layout::ICON * 0.7, 0xffffff).into_any_element(),
    };
    let well = div()
        .size(px(layout::ICON + 8.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(crate::look::round(crate::look::shape::CONTROL))
        .when(lit, |d| d.bg(rgba(0x0000003d)).border_1().border_color(rgba(0xffffff3d)))
        .child(picture);
    // Not the accent colour: selection isn't an "on" state.
    let (ground, words) = match look {
        Look::Picked { active: true } => (rgba(0xffffffeb), 0x18181b),
        Look::Picked { active: false } => (rgba(0x7d828ce6), 0xffffff),
        Look::Plain => (rgba(0x00000052), 0xffffff),
    };
    let name = div()
        .flex()
        .flex_col()
        .items_center()
        .children(face.lines.iter().map(move |line| div().px(px(5.)).h(px(layout::LINE)).rounded(crate::look::round(4.)).bg(ground).text_color(rgb(words)).whitespace_nowrap().child(SharedString::from(line.clone()))));
    div()
        .w(px(face.width))
        .flex()
        .flex_col()
        .items_center()
        .pt(px(layout::ICON_TOP - 4.))
        .text_size(px(text::META))
        .line_height(px(layout::LINE))
        .font_weight(FontWeight::MEDIUM)
        .child(well)
        .child(div().mt(px(layout::LABEL_GAP - 4.)).child(name))
}

/// With Ctrl, the band toggles crossed icons against the selection before it.
struct Band {
    start: (f32, f32),
    now: (f32, f32),
    before: HashSet<String>,
    toggle: bool,
}

struct Renaming {
    name: String,
    window: gpui::WindowHandle<RenameBox>,
}

/// On its own keyboard surface: the desktop only gets the keyboard from a click on it.
pub struct RenameBox {
    field: Entity<TextInput>,
    /// Logical pixels on a surface that starts below the bar.
    at: (f32, f32),
    desk: WeakEntity<Desk>,
}

impl RenameBox {
    fn finish(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.field.read(cx).content.to_string();
        let desk = self.desk.clone();
        window.remove_window();
        cx.defer(move |cx| {
            let _ = desk.update(cx, |d, cx| d.end_rename(keep.then_some(typed), cx));
        });
    }
}

impl Render for RenameBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (x, y) = self.at;
        div()
            .size_full()
            .font_family(crate::look::font())
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| match e.keystroke.key.as_str() {
                "enter" | "kp_enter" => this.finish(true, window, cx),
                "escape" => this.finish(false, window, cx),
                _ => {}
            }))
            // Without blur the whole surface takes the pointer.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.finish(true, window, cx)))
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(RENAME_W))
                    .px(px(3.))
                    .rounded(crate::look::round(4.))
                    .bg(rgb(color::panel()))
                    .text_color(rgb(color::text()))
                    .border_1()
                    .border_color(rgb(color::accent()))
                    .shadow(crate::look::soft_shadow())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(gpui::canvas(|bounds, window, _| window.set_input_region(Some(&crate::surface::rounded(bounds, 4.))), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                    .child(self.field.clone()),
            )
    }
}

const RENAME_W: f32 = layout::CELL_W - 4.;

fn rename_at(area: Area, cell: Cell) -> (f32, f32) {
    let (x, y) = layout::origin(area, cell);
    (x + (layout::CELL_W - RENAME_W) / 2., y + layout::ICON_TOP + layout::ICON + layout::LABEL_GAP - 2. - crate::bar::top_room())
}

pub struct Desk {
    dir: Option<PathBuf>,
    files: Vec<File>,
    kept: Kept,
    cells: Vec<Cell>,
    area: Area,
    picked: HashSet<String>,
    /// Arrow keys move from it.
    lead: Option<String>,
    band: Option<Band>,
    /// Releasing without dragging selects only it.
    pressed: Option<(String, (f32, f32))>,
    renaming: Option<Renaming>,
    /// A new folder, renamed once the watcher sees it.
    rename_soon: Option<String>,
    rename_next: Option<String>,
    /// Placed where they were dropped once they appear.
    place_next: Vec<(String, Cell)>,
    focus: FocusHandle,
    typed: String,
    typed_at: Option<Instant>,
    /// Keyed by (name, all lines, text scale bits).
    lines: RefCell<HashMap<(String, bool, u32), Vec<String>>>,
    /// Mac keys: niri turns Super+BackSpace into Shift+Home, BackSpace; when that Shift+Home came.
    super_backspace: Option<Instant>,
    me: WeakEntity<Desk>,
}

const OPEN: i32 = 100;
const SHOW: i32 = 101;
const INFO: i32 = 102;
const RENAME: i32 = 103;
const COPY: i32 = 104;
const TRASH: i32 = 105;
const SHARE: i32 = 106;
const NEW_FOLDER: i32 = 110;
const PASTE: i32 = 111;
const CLEAN_UP: i32 = 112;
const SORT_NONE: i32 = 120;
const SORT_NAME: i32 = 121;
const SORT_KIND: i32 = 122;
const SORT_DATE: i32 = 123;

fn points(p: Point<gpui::Pixels>) -> (f32, f32) {
    let k = crate::look::scale();
    (f32::from(p.x) / k, f32::from(p.y) / k)
}

const IMAGES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

/// In niri's key format ("Super+C").
fn keys(mac: bool, mac_says: &str, linux_says: &str) -> Option<String> {
    Some(if mac { mac_says } else { linux_says }.to_string())
}

impl Desk {
    pub fn new(window: &mut Window, cx: &mut App) -> Entity<Desk> {
        cx.new(|cx: &mut Context<Desk>| {
            let now = cx.global::<Now>().0.clone();
            cx.observe(&now, |_, _, cx| cx.notify()).detach();
            // Selected icons grey out while unfocused.
            cx.observe_window_activation(window, |_, _, cx| cx.notify()).detach();
            let dir = folder();
            if let Some(dir) = dir.clone() {
                let mut heard = changes(dir);
                cx.spawn(async move |this, cx| {
                    use futures::StreamExt;
                    while heard.next().await.is_some() {
                        // Coalesce bursts into one re-read.
                        cx.background_executor().timer(Duration::from_millis(120)).await;
                        while heard.try_recv().is_ok() {}
                        if this.update(cx, |this, cx| this.look(cx)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
            }
            Desk {
                dir,
                files: Vec::new(),
                kept: read_kept(),
                cells: Vec::new(),
                area: Area { left: 0., top: 0., right: 0., bottom: 0. },
                picked: HashSet::new(),
                lead: None,
                band: None,
                pressed: None,
                renaming: None,
                rename_soon: None,
                rename_next: None,
                place_next: Vec::new(),
                focus: cx.focus_handle(),
                typed: String::new(),
                typed_at: None,
                lines: RefCell::new(HashMap::new()),
                super_backspace: None,
                me: cx.entity().downgrade(),
            }
        })
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.dir.clone() else { return };
        let reading = cx.background_executor().spawn(async move {
            let mut files = read(&dir);
            thumbnails(&mut files, false);
            files
        });
        cx.spawn(async move |this, cx| {
            let files = reading.await;
            let missing = files.iter().any(|f| f.thumb.is_none() && IMAGES.contains(&f.mime.as_str()));
            let _ = this.update(cx, |this, cx| this.take(files.clone(), cx));
            if missing {
                let mut more = files;
                let made = cx.background_executor().spawn(async move { thumbnails(&mut more, true).then_some(more) }).await;
                if let Some(files) = made {
                    let _ = this.update(cx, |this, cx| this.take(files, cx));
                }
            }
        })
        .detach();
    }

    fn take(&mut self, files: Vec<File>, cx: &mut Context<Self>) {
        if files == self.files {
            return;
        }
        let names: HashSet<String> = files.iter().map(|f| f.name.clone()).collect();
        self.picked.retain(|n| names.contains(n));
        if self.renaming.as_ref().is_some_and(|r| !names.contains(&r.name)) {
            self.renaming = None;
        }
        let mut placed = false;
        for (name, cell) in std::mem::take(&mut self.place_next) {
            if names.contains(&name) {
                self.kept.at.insert(name, cell);
                placed = true;
            } else {
                self.place_next.push((name, cell));
            }
        }
        if placed {
            self.kept.sort = Sort::None;
        }
        self.files = files;
        if let Some(name) = self.rename_next.take() {
            if names.contains(&name) {
                self.picked = HashSet::from([name.clone()]);
                self.lead = Some(name.clone());
                self.rename_soon = Some(name);
            } else {
                self.rename_next = Some(name);
            }
        }
        cx.notify();
    }

    fn save(&mut self) {
        let names: HashSet<&str> = self.files.iter().map(|f| f.name.as_str()).chain(self.place_next.iter().map(|(n, _)| n.as_str())).collect();
        self.kept.at.retain(|n, _| names.contains(n.as_str()));
        write_kept(&self.kept);
    }

    /// Clear of the bar, and of the dock when it reserves space.
    fn area_of(window: &Window, cx: &App) -> Area {
        let (width, height) = points(gpui::point(window.viewport_size().width, window.viewport_size().height));
        let dock = &cx.global::<Now>().0.read(cx).dock;
        let room = crate::component_screen::reserved(cx).unwrap_or_else(|| if dock.on { crate::dock::reserved(dock) } else { 0. });
        let (left, right, bottom) = match dock.position {
            crate::settings::Position::Left => (room, 0., 0.),
            crate::settings::Position::Right => (0., room, 0.),
            crate::settings::Position::Bottom => (0., 0., room),
        };
        Area { left: left + 8., top: crate::bar::top_room() + 6., right: width - right - 8., bottom: height - bottom - (crate::bar::HEIGHT - crate::bar::top_room()) - 6. }
    }

    /// Widgets are drawn above the icons on their own surface.
    fn widget_rects(window: &Window, cx: &App) -> Vec<(f32, f32, f32, f32)> {
        use crate::widget_layout as w;
        let (width, height) = points(gpui::point(window.viewport_size().width, window.viewport_size().height));
        let settings = cx.global::<Now>().0.read(cx);
        let dock = &settings.dock;
        let room = crate::component_screen::reserved(cx).unwrap_or_else(|| if dock.on { crate::dock::reserved(dock) } else { 0. });
        let (left, wide, tall) = match dock.position {
            crate::settings::Position::Left => (room, width - room, height - crate::bar::HEIGHT),
            crate::settings::Position::Right => (0., width - room, height - crate::bar::HEIGHT),
            crate::settings::Position::Bottom => (0., width, height - crate::bar::HEIGHT - room),
        };
        let items = &settings.widgets.layout.items;
        let grid = w::grid_of(wide, tall);
        let pad = w::pad(wide, tall);
        w::arrange(items, grid, settings.widgets.right)
            .iter()
            .zip(items)
            .filter_map(|(at, item)| {
                let (c, r, cw, ch) = item.rect((*at)?);
                let (x, y) = w::origin((c, r));
                let (x, y) = (x + pad + left, y + crate::bar::top_room());
                Some((x, y, x + w::span(cw), y + w::span(ch)))
            })
            .collect()
    }

    fn blocker(&self, window: &Window, cx: &App) -> impl Fn(Cell) -> bool + 'static {
        let area = self.area;
        let widgets = Self::widget_rects(window, cx);
        move |cell: Cell| {
            let (x, y) = layout::origin(area, cell);
            let middle = (x + 6., y + 4., x + layout::CELL_W - 6., y + layout::CELL_H - 8.);
            widgets.iter().any(|w| layout::crosses(*w, middle))
        }
    }

    fn arrange(&mut self, window: &Window, cx: &App) {
        self.area = Self::area_of(window, cx);
        let area = self.area;
        let blocked = self.blocker(window, cx);
        let grid = layout::grid(area);
        let sortable: Vec<layout::Sortable> = self.files.iter().map(|f| layout::Sortable { name: &f.name, folder: f.folder, kind: &f.mime, modified: f.modified }).collect();
        let order = layout::sorted(&sortable, self.kept.sort);
        let names: Vec<String> = order.iter().map(|&i| self.files[i].name.clone()).collect();
        let none = HashMap::new();
        let kept = if self.kept.sort == Sort::None { &self.kept.at } else { &none };
        let cells = layout::place(&names, kept, grid, &blocked);
        let mut now = vec![(0, 0); self.files.len()];
        for (k, &i) in order.iter().enumerate() {
            now[i] = cells[k];
        }
        // New files keep their cell so the next arrival doesn't move them, unless they don't all fit.
        let fit = (grid.0 * grid.1) as usize >= self.files.len();
        if fit && self.kept.sort == Sort::None && self.files.iter().any(|f| !self.kept.at.contains_key(&f.name)) {
            for (f, c) in self.files.iter().zip(&now) {
                self.kept.at.entry(f.name.clone()).or_insert(*c);
            }
            self.save();
        }
        self.cells = now;
    }

    /// Two at most, or all when selected.
    fn lines_of(&self, name: &str, all: bool, window: &Window) -> Vec<String> {
        let size = crate::look::scale();
        let key = (name.to_string(), all, size.to_bits());
        if let Some(lines) = self.lines.borrow().get(&key) {
            return lines.clone();
        }
        let font = gpui::Font { weight: FontWeight::MEDIUM, ..gpui::font(crate::look::font()) };
        let measure = |t: &str| {
            let run = TextRun { len: t.len(), font: font.clone(), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            f32::from(window.text_system().shape_line(SharedString::from(t.to_string()), px(text::META), &[run], None).width) / size
        };
        let lines = layout::lines(name, layout::LABEL_W - 10., if all { 12 } else { 2 }, &measure);
        let widths = lines.iter().map(|l| measure(l)).fold(0f32, f32::max);
        let mut cache = self.lines.borrow_mut();
        if cache.len() > 2000 {
            cache.clear();
        }
        cache.insert(key.clone(), lines.clone());
        cache.insert((format!("\u{0}{name}"), all, size.to_bits()), vec![widths.to_string()]);
        lines
    }

    fn name_width(&self, name: &str, all: bool) -> f32 {
        let key = (format!("\u{0}{name}"), all, crate::look::scale().to_bits());
        self.lines.borrow().get(&key).and_then(|w| w.first()?.parse().ok()).unwrap_or(layout::LABEL_W)
    }

    fn face(&self, i: usize, all: bool, window: &Window) -> Face {
        let file = &self.files[i];
        let lines = self.lines_of(file.shown(), all, window);
        let renaming = self.renaming.as_ref().is_some_and(|r| r.name == file.name);
        let width = (self.name_width(file.shown(), all) + 10.).max(layout::ICON + 8.).min(layout::CELL_W);
        let lines = if renaming { Vec::new() } else { lines };
        Face { file: file.clone(), lines, width }
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.files.iter().position(|f| f.name == name)
    }

    fn picked_paths(&self) -> Vec<PathBuf> {
        self.files.iter().filter(|f| self.picked.contains(&f.name)).map(|f| f.path.clone()).collect()
    }

    fn pick_only(&mut self, name: &str) {
        self.picked = HashSet::from([name.to_string()]);
        self.lead = Some(name.to_string());
    }


    fn open_picked(&mut self) {
        for file in self.files.iter().filter(|f| self.picked.contains(&f.name)) {
            let mut open = if file.app.is_some() { std::process::Command::new("gio") } else { std::process::Command::new("xdg-open") };
            if file.app.is_some() {
                open.arg("launch");
            }
            crate::bounded::go(open.arg(&file.path));
        }
    }

    fn show_in_files(&self) {
        if let Some(path) = self.picked_paths().first() {
            crate::launcher::show_in_files(&path.to_string_lossy());
        } else if let Some(dir) = &self.dir {
            crate::bounded::go(std::process::Command::new("xdg-open").arg(dir));
        }
    }

    /// Via `org.freedesktop.FileManager1.ShowItemProperties`; the Desktop folder if none selected.
    fn get_info(&self) {
        let paths = self.picked_paths();
        let paths = if paths.is_empty() { self.dir.clone().into_iter().collect() } else { paths };
        std::thread::spawn(move || {
            let uris: Vec<String> = paths.iter().map(|p| format!("'{}'", crate::trash::uri(p).replace('\'', "%27"))).collect();
            crate::bounded::output(
                std::process::Command::new("gdbus").args(["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1", "--method", "org.freedesktop.FileManager1.ShowItemProperties"]).arg(format!("[{}]", uris.join(", "))).arg(""),
                Duration::from_secs(5),
            );
        });
    }

    fn trash_picked(&mut self, cx: &mut Context<Self>) {
        let paths = self.picked_paths();
        if paths.is_empty() {
            return;
        }
        // Trashed by Files, so Undo in Files restores them.
        crate::trash::put(paths);
        self.picked.clear();
        cx.notify();
    }

    fn copy_picked(&self) {
        let paths = self.picked_paths();
        if paths.is_empty() {
            return;
        }
        let list: String = paths.iter().map(|p| format!("{}\r\n", crate::trash::uri(p))).collect();
        crate::bounded::go(std::process::Command::new("wl-copy").args(["--type", "text/uri-list", "--"]).arg(list));
    }

    fn paste(&mut self, at: Option<Cell>, cx: &mut Context<Self>) {
        let Some(dir) = self.dir.clone() else { return };
        let done = cx.background_executor().spawn(async move {
            let types = crate::bounded::text("wl-paste", &["--list-types"], Duration::from_secs(2));
            let kind = ["x-special/gnome-copied-files", "text/uri-list"].into_iter().find(|t| types.lines().any(|l| l.trim() == *t))?;
            let said = crate::bounded::text("wl-paste", &["--no-newline", "--type", kind], Duration::from_secs(5));
            let (cut, files) = layout::copied_files(&said);
            Some(put_into(&files, &dir, if cut { Way2::Move } else { Way2::Copy }))
        });
        cx.spawn(async move |this, cx| {
            let Some(names) = done.await else { return };
            let _ = this.update(cx, |this, cx| this.arrived(names, at, cx));
        })
        .detach();
    }

    fn arrived(&mut self, names: Vec<String>, at: Option<Cell>, cx: &mut Context<Self>) {
        if names.is_empty() {
            return;
        }
        if let Some(at) = at {
            let grid = layout::grid(self.area);
            let mut taken: HashSet<Cell> = self.cells.iter().copied().collect();
            let order = (0..grid.0).flat_map(|c| (0..grid.1).map(move |r| (c, r)));
            let mut cells = std::iter::once(at).filter(|c| !taken.contains(c)).chain(order.filter(|c| *c >= at)).collect::<Vec<_>>().into_iter();
            for name in &names {
                if let Some(cell) = cells.by_ref().find(|c| !taken.contains(c)) {
                    taken.insert(cell);
                    if self.index(name).is_some() {
                        self.kept.at.insert(name.clone(), cell);
                        self.kept.sort = Sort::None;
                    } else {
                        self.place_next.push((name.clone(), cell));
                    }
                }
            }
            self.save();
        }
        self.picked = names.iter().cloned().collect();
        self.lead = names.first().cloned();
        cx.notify();
    }

    fn new_folder(&mut self, at: Option<Cell>, cx: &mut Context<Self>) {
        let Some(dir) = self.dir.clone() else { return };
        let name = layout::free_name("untitled folder", true, &|n| dir.join(n).exists());
        match std::fs::create_dir(dir.join(&name)) {
            Ok(()) => {
                if let Some(at) = at.filter(|c| !self.cells.contains(c)) {
                    self.place_next.push((name.clone(), at));
                }
                self.rename_next = Some(name);
                self.look(cx);
            }
            Err(e) => crate::system::say("Couldn't Create Folder", &e.to_string()),
        }
    }

    fn start_rename(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.index(name) else { return };
        self.close_rename(cx);
        let folder = self.files[i].folder;
        let at = rename_at(self.area, self.cells[i]);
        let Some(display) = window.display(cx) else { return };
        let outside = crate::surface::catch_outside_always(display.as_ref(), cx);
        let options = crate::surface::over_screen("desktop-rename", display.as_ref());
        let desk = self.me.clone();
        let name_now = name.to_string();
        let opened = cx.open_window(options, |window, cx| {
            crate::surface::follow_theme(window, cx);
            cx.new(|cx: &mut Context<RenameBox>| {
                let field = cx.new(|cx| {
                    let mut field = TextInput::new(cx, "Name", &name_now, false);
                    field.tiny = true;
                    field.pick_range(0..layout::stem_end(&name_now, folder), cx);
                    field
                });
                window.focus(&field.read(cx).focus_handle(cx), cx);
                RenameBox { field, at, desk }
            })
        });
        let Ok(handle) = opened else { return };
        let keep: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
            let _ = handle.update(cx, |this, window, cx| this.finish(true, window, cx));
        });
        crate::surface::caught_then(outside, Some(handle.into()), Some(keep), cx);
        self.renaming = Some(Renaming { name: name.to_string(), window: handle });
        cx.notify();
    }

    fn close_rename(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.renaming.as_ref() {
            let handle = r.window;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |this, window, cx| this.finish(true, window, cx));
            });
        }
    }

    /// None cancels.
    fn end_rename(&mut self, typed: Option<String>, cx: &mut Context<Self>) {
        let Some(r) = self.renaming.take() else { return };
        cx.notify();
        let Some(new) = typed else { return };
        let new = new.trim();
        if new == r.name {
            return;
        }
        if let Some(why) = layout::bad_name(new) {
            crate::system::say(&format!("“{new}” can't be used"), why);
            return;
        }
        let Some(dir) = self.dir.clone() else { return };
        let to = dir.join(new);
        if to.symlink_metadata().is_ok() {
            crate::system::say(&format!("The name “{new}” is already taken"), "Choose a different name.");
            return;
        }
        match std::fs::rename(dir.join(&r.name), &to) {
            Ok(()) => {
                if let Some(cell) = self.kept.at.remove(&r.name) {
                    self.kept.at.insert(new.to_string(), cell);
                    self.place_next.push((new.to_string(), cell));
                }
                self.picked = HashSet::from([new.to_string()]);
                self.lead = Some(new.to_string());
                self.save();
                self.look(cx);
            }
            Err(e) => crate::system::say(&format!("“{}” couldn't be renamed", r.name), &e.to_string()),
        }
    }

    fn sort_by(&mut self, sort: Sort, cx: &mut Context<Self>) {
        if sort == Sort::None {
            self.kept.at = self.files.iter().zip(&self.cells).map(|(f, c)| (f.name.clone(), *c)).collect();
        }
        self.kept.sort = sort;
        self.save();
        cx.notify();
    }

    fn clean_up(&mut self, window: &Window, cx: &mut Context<Self>) {
        let grid = layout::grid(self.area);
        let blocked = self.blocker(window, cx);
        let now = layout::cleaned_up(&self.cells, grid, &blocked);
        self.kept.at = self.files.iter().zip(&now).map(|(f, c)| (f.name.clone(), *c)).collect();
        self.kept.sort = Sort::None;
        self.save();
        cx.notify();
    }

    fn act(&mut self, id: i32, at: Option<Cell>, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            OPEN => self.open_picked(),
            SHOW => self.show_in_files(),
            INFO => self.get_info(),
            RENAME => {
                if let Some(name) = self.lead.clone().filter(|_| self.picked.len() == 1) {
                    self.start_rename(&name, window, cx);
                }
            }
            COPY => self.copy_picked(),
            SHARE => crate::share_sheet::show(self.picked_paths().iter().map(|p| p.to_string_lossy().into_owned()).collect(), crate::share_apps::Gets::Them, cx),
            TRASH => self.trash_picked(cx),
            NEW_FOLDER => self.new_folder(at, cx),
            PASTE => self.paste(at, cx),
            CLEAN_UP => self.clean_up(window, cx),
            SORT_NONE => self.sort_by(Sort::None, cx),
            SORT_NAME => self.sort_by(Sort::Name, cx),
            SORT_KIND => self.sort_by(Sort::Kind, cx),
            SORT_DATE => self.sort_by(Sort::Date, cx),
            other => crate::wallpaper::desktop_choice(other, cx),
        }
    }

    fn menu(&mut self, position: Point<gpui::Pixels>, on_files: bool, window: &mut Window, cx: &mut Context<Self>) {
        use crate::menu::Entry;
        let mac = cx.global::<Now>().0.read(cx).mac_keys;
        let (x, y) = points(position);
        let at = layout::cell_at(self.area, x, y);
        let entries = if on_files {
            let n = self.picked.len();
            vec![
                Entry::new(OPEN, "Open").keys(keys(mac, "Super+O", "Return")),
                Entry::line(),
                Entry::new(TRASH, "Move to Trash").keys(keys(mac, "Super+BackSpace", "Delete")),
                Entry::line(),
                Entry::new(INFO, "Get Info").keys(keys(mac, "Super+I", "Ctrl+I")),
                Entry::new(RENAME, "Rename").enabled(n == 1).keys(keys(mac, "Return", "F2")),
                Entry::line(),
                Entry::new(COPY, if n > 1 { format!("Copy {n} Items") } else { "Copy".to_string() }).keys(keys(mac, "Super+C", "Ctrl+C")),
                Entry::new(SHARE, "Share\u{2026}"),
                Entry::line(),
                Entry::new(SHOW, "Show in Files"),
            ]
        } else {
            let sort = self.kept.sort;
            let mut entries = vec![
                Entry::new(NEW_FOLDER, "New Folder").keys(keys(mac, "Super+Shift+N", "Ctrl+Shift+N")),
                Entry::line(),
                Entry::new(PASTE, "Paste").keys(keys(mac, "Super+V", "Ctrl+V")),
                Entry::line(),
                Entry::new(0, "Sort By").more(vec![
                    Entry::new(SORT_NONE, "None").ticked(sort == Sort::None),
                    Entry::line(),
                    Entry::new(SORT_NAME, "Name").ticked(sort == Sort::Name),
                    Entry::new(SORT_KIND, "Kind").ticked(sort == Sort::Kind),
                    Entry::new(SORT_DATE, "Date Modified").ticked(sort == Sort::Date),
                ]),
                Entry::new(CLEAN_UP, "Clean Up").enabled(sort == Sort::None && !self.files.is_empty()),
                Entry::line(),
            ];
            entries.extend(crate::wallpaper::desktop_entries());
            entries
        };
        let me = self.me.clone();
        let handle = window.window_handle();
        let chosen: Rc<dyn Fn(i32, &mut App)> = Rc::new(move |id, cx| {
            let me = me.clone();
            // After the menu closes, so the action runs in the desktop's window.
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = me.update(cx, |this, cx| this.act(id, at, window, cx));
                });
            });
        });
        crate::wallpaper::open_menu(position, window.viewport_size(), false, entries, chosen, cx);
    }


    fn key(&mut self, e: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let mac = cx.global::<Now>().0.read(cx).mac_keys;
        let command = m.control || m.platform;
        let one = self.lead.clone().filter(|l| self.picked.len() == 1 && self.picked.contains(l));
        match k.key.as_str() {
            "escape" => {
                self.picked.clear();
                cx.notify();
            }
            "enter" | "kp_enter" if mac && !command => {
                if let Some(name) = one {
                    self.start_rename(&name, window, cx);
                }
            }
            "enter" | "kp_enter" => self.open_picked(),
            "f2" => {
                if let Some(name) = one {
                    self.start_rename(&name, window, cx);
                }
            }
            "o" | "down" if command => self.open_picked(),
            "delete" => self.trash_picked(cx),
            "home" if mac && m.shift && !command => self.super_backspace = Some(Instant::now()),
            // A plain BackSpace trashes only as the tail of niri's Super+BackSpace, never alone.
            "backspace" if command || (mac && !m.shift && !m.alt && self.super_backspace.take().is_some_and(|at| at.elapsed() < Duration::from_millis(250))) => self.trash_picked(cx),
            "a" if command => {
                self.picked = self.files.iter().map(|f| f.name.clone()).collect();
                cx.notify();
            }
            "c" if command => self.copy_picked(),
            "v" if command => self.paste(None, cx),
            "i" if command => self.get_info(),
            "n" if command && m.shift => self.new_folder(None, cx),
            "up" | "down" | "left" | "right" => {
                let way = match k.key.as_str() {
                    "up" => Way::Up,
                    "down" => Way::Down,
                    "left" => Way::Left,
                    _ => Way::Right,
                };
                let from = self.lead.as_deref().and_then(|l| self.index(l));
                let to = match from {
                    Some(i) => layout::step(&self.cells, i, way),
                    None => (0..self.files.len()).min_by_key(|&i| self.cells.get(i).copied().unwrap_or((0, 0))),
                };
                if let Some(to) = to {
                    // Cells can briefly outnumber files (a file just went), before they are placed again.
                    let Some(name) = self.files.get(to).map(|f| f.name.clone()) else { return };
                    if m.shift {
                        self.picked.insert(name.clone());
                        self.lead = Some(name);
                    } else {
                        self.pick_only(&name);
                    }
                    cx.notify();
                }
            }
            _ => {
                let Some(typed) = k.key_char.as_deref().filter(|t| !command && !m.alt && t.chars().all(|c| !c.is_control()) && !t.is_empty()) else { return };
                let again = self.typed_at.is_some_and(|at| at.elapsed() < Duration::from_millis(900));
                if !again {
                    self.typed.clear();
                }
                self.typed.push_str(&typed.to_lowercase());
                self.typed_at = Some(Instant::now());
                let mut names: Vec<&String> = self.files.iter().map(|f| &f.name).collect();
                names.sort_by(|a, b| layout::natural(a, b));
                let found = names.iter().find(|n| n.to_lowercase().starts_with(&self.typed)).or_else(|| names.iter().find(|n| layout::natural(n.as_str(), &self.typed) != std::cmp::Ordering::Less)).map(|n| n.to_string());
                if let Some(name) = found {
                    self.pick_only(&name);
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }


    fn press_file(&mut self, i: usize, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Stale index: the file is gone since the last read.
        if i >= self.files.len() {
            return;
        }
        window.focus(&self.focus, cx);
        self.close_rename(cx);
        let name = self.files[i].name.clone();
        let m = e.modifiers;
        if e.click_count >= 2 && !m.control && !m.platform {
            self.pick_only(&name);
            self.open_picked();
        } else if m.control || m.platform || m.shift {
            if !self.picked.remove(&name) {
                self.picked.insert(name.clone());
                self.lead = Some(name);
            }
        } else if self.picked.contains(&name) {
            self.lead = Some(name.clone());
            self.pressed = Some((name, points(e.position)));
        } else {
            self.pick_only(&name);
        }
        cx.notify();
    }

    fn press_desktop(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.close_rename(cx);
        let toggle = e.modifiers.control || e.modifiers.platform || e.modifiers.shift;
        if !toggle {
            self.picked.clear();
        }
        let at = points(e.position);
        self.band = Some(Band { start: at, now: at, before: self.picked.clone(), toggle });
        cx.notify();
    }

    fn pointer_moved(&mut self, e: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if self.band.is_none() {
            return;
        }
        if e.pressed_button != Some(MouseButton::Left) {
            self.band = None;
            cx.notify();
            return;
        }
        let now = points(e.position);
        let Some(band) = self.band.as_mut() else { return };
        band.now = now;
        let (a, b) = (band.start, band.now);
        let rect = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
        let before = band.before.clone();
        let toggle = band.toggle;
        let mut picked = before.clone();
        for (i, file) in self.files.iter().enumerate() {
            let lines = self.lines_of(file.shown(), false, window).len();
            if layout::crosses(rect, layout::hit(self.area, self.cells[i], lines)) {
                if toggle && before.contains(&file.name) {
                    picked.remove(&file.name);
                } else {
                    picked.insert(file.name.clone());
                }
            }
        }
        if !self.lead.as_ref().is_some_and(|l| picked.contains(l)) {
            self.lead = self.files.iter().zip(&self.cells).filter(|(f, _)| picked.contains(&f.name)).min_by_key(|(_, c)| **c).map(|(f, _)| f.name.clone());
        }
        self.picked = picked;
        cx.notify();
    }

    fn let_go(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.band.take().is_some() {
            cx.notify();
        }
        if let Some((name, at)) = self.pressed.take() {
            let now = points(e.position);
            if (now.0 - at.0).abs() < 4. && (now.1 - at.1).abs() < 4. {
                self.pick_only(&name);
                cx.notify();
            }
        }
    }

    /// Files from another folder are moved here.
    fn dropped(&mut self, d: &Dragged, window: &mut Window, cx: &mut Context<Self>) {
        self.pressed = None;
        let (x, y) = points(window.mouse_position());
        let Some(lead) = self.index(&d.lead) else {
            self.drop_paths(d.paths.iter().map(|(p, _)| p.clone()).collect(), x, y, cx);
            return;
        };
        let (gx, gy) = d.grab.get();
        let face_w = self.face(lead, self.picked.contains(&d.lead), window).width;
        let corner = (x - gx - (layout::CELL_W - face_w) / 2., y - gy);
        let to = layout::nearest(self.area, corner.0, corner.1);
        let from = self.cells[lead];
        let moving: Vec<usize> = d.names.iter().filter_map(|n| self.index(n)).collect();
        let blocked = self.blocker(window, cx);
        let now = layout::moved(&self.cells, &moving, (to.0 - from.0, to.1 - from.1), layout::grid(self.area), &blocked);
        self.kept.at = self.files.iter().zip(&now).map(|(f, c)| (f.name.clone(), *c)).collect();
        self.kept.sort = Sort::None;
        self.cells = now;
        self.save();
        cx.notify();
    }

    /// Copied across filesystems.
    fn drop_paths(&mut self, paths: Vec<PathBuf>, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(dir) = self.dir.clone() else { return };
        let at = layout::cell_at(self.area, x, y).or_else(|| Some(layout::nearest(self.area, x, y)));
        let done = cx.background_executor().spawn(async move { put_into(&paths, &dir, Way2::MoveOrCopy) });
        cx.spawn(async move |this, cx| {
            let names = done.await;
            let _ = this.update(cx, |this, cx| this.arrived(names, at, cx));
        })
        .detach();
    }

    fn into_folder(&mut self, folder: usize, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(target) = self.files.get(folder).filter(|f| f.folder).map(|f| f.path.clone()) else { return };
        if paths.iter().any(|p| *p == target) {
            return;
        }
        self.picked.clear();
        cx.background_executor().spawn(async move { put_into(&paths, &target, Way2::Move) }).detach();
        cx.notify();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Way2 {
    Copy,
    Move,
    MoveOrCopy,
}

/// Never overwrites (uses a free name); returns the new names.
fn put_into(paths: &[PathBuf], folder: &Path, how: Way2) -> Vec<String> {
    let mut names = Vec::new();
    for path in paths {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if path.parent() == Some(folder) && how != Way2::Copy {
            names.push(name);
            continue;
        }
        if folder.starts_with(path) {
            continue;
        }
        let is_dir = path.is_dir();
        let free = layout::free_name(&name, is_dir, &|n| folder.join(n).symlink_metadata().is_ok());
        let to = folder.join(&free);
        let copy = |from: &Path, to: &Path| crate::bounded::output(std::process::Command::new("cp").args(["-a", "--"]).arg(from).arg(to), Duration::from_secs(600)).is_some_and(|o| o.status.success());
        let done = match how {
            Way2::Copy => copy(path, &to),
            Way2::Move | Way2::MoveOrCopy => match std::fs::rename(path, &to) {
                Ok(()) => true,
                Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                    if how == Way2::Move {
                        crate::bounded::output(std::process::Command::new("mv").args(["-n", "--"]).arg(path).arg(&to), Duration::from_secs(600)).is_some_and(|o| o.status.success())
                    } else {
                        copy(path, &to)
                    }
                }
                Err(e) => {
                    eprintln!("desktop: moving {}: {e}", path.display());
                    false
                }
            },
        };
        if done {
            names.push(free);
        } else {
            // Said, never silent: a full disk or a file that can't be read.
            let verb = if how == Way2::Copy { "copied" } else { "moved" };
            crate::system::say(&format!("“{name}” couldn't be {verb}"), "Check that there's enough space and that you can open it.");
        }
    }
    names
}

impl Render for Desk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.arrange(window, cx);
        if let Some(name) = self.rename_soon.take() {
            // The rename field is its own window, opened after this frame is drawn.
            let me = self.me.clone();
            window.defer(cx, move |window, cx| {
                let _ = me.update(cx, |this, cx| this.start_rename(&name, window, cx));
            });
        }
        let active = window.is_window_active();
        let mut icons: Vec<gpui::AnyElement> = Vec::new();
        let corner = |this: &Desk, j: usize, face: &Face| {
            let (x, y) = layout::origin(this.area, this.cells[j]);
            (x + (layout::CELL_W - face.width) / 2., y)
        };
        let picked_faces: Rc<Vec<(Face, f32, f32)>> = Rc::new(
            (0..self.files.len())
                .filter(|&j| self.picked.contains(&self.files[j].name))
                .take(48)
                .map(|j| {
                    let face = self.face(j, true, window);
                    let (x, y) = corner(self, j, &face);
                    (face, x, y)
                })
                .collect(),
        );
        for i in 0..self.files.len() {
            let file = self.files[i].clone();
            let picked = self.picked.contains(&file.name);
            let face = self.face(i, picked, window);
            let (x, y) = layout::origin(self.area, self.cells[i]);
            let hit_x = (layout::CELL_W - face.width) / 2.;
            let look = if picked { Look::Picked { active } } else { Look::Plain };
            let dragging: Vec<usize> = if picked { (0..self.files.len()).filter(|&j| self.picked.contains(&self.files[j].name)).collect() } else { vec![i] };
            let faces = if picked { picked_faces.clone() } else { Rc::new(vec![(face.clone(), x + hit_x, y)]) };
            let dragged = Dragged {
                names: dragging.iter().map(|&j| self.files[j].name.clone()).collect(),
                paths: dragging.iter().map(|&j| (self.files[j].path.clone(), self.files[j].folder)).collect(),
                lead: file.name.clone(),
                grab: Rc::new(std::cell::Cell::new((0., 0.))),
                faces,
                from: (x + hit_x, y),
            };
            let folder = file.folder;
            let hit = div()
                .id(gpui::ElementId::Name(format!("desk-{}", file.name).into()))
                .absolute()
                .left(px(x + hit_x))
                .top(px(y))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(file.name.clone()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.press_file(i, e, window, cx);
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    let Some(name) = this.files.get(i).map(|f| f.name.clone()) else { return };
                    if !this.picked.contains(&name) {
                        this.pick_only(&name);
                    }
                    cx.notify();
                    this.menu(e.position, true, window, cx);
                }))
                .on_drag(dragged, |d: &Dragged, offset, _, cx| {
                    let k = crate::look::scale();
                    d.grab.set((f32::from(offset.x) / k, f32::from(offset.y) / k));
                    cx.new(|_| Ghost { faces: d.faces.clone(), from: d.from })
                })
                .external_drag_payload(|d: &Dragged, _, _| Some(ExternalDragPayload::Files(FileDragPaths::new(d.paths.iter().cloned()))))
                .when(folder && !picked, |d| {
                    d.drag_over::<Dragged>(|s, _, _, _| s.bg(rgba(0xffffff33)).rounded(crate::look::round(crate::look::shape::CONTROL)))
                        .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(rgba(0xffffff33)).rounded(crate::look::round(crate::look::shape::CONTROL)))
                        .on_drop(cx.listener(move |this, d: &Dragged, _, cx| {
                            cx.stop_propagation();
                            let paths = d.paths.iter().map(|(p, _)| p.clone()).collect();
                            this.into_folder(i, paths, cx);
                        }))
                        .on_drop(cx.listener(move |this, d: &ExternalPaths, _, cx| {
                            cx.stop_propagation();
                            this.into_folder(i, d.paths().to_vec(), cx);
                        }))
                })
                .child(face_of(&face, look));
            icons.push(hit.into_any_element());
        }
        let band = self.band.as_ref().filter(|b| (b.now.0 - b.start.0).abs() + (b.now.1 - b.start.1).abs() > 3.).map(|b| {
            let (a, z) = (b.start, b.now);
            div()
                .absolute()
                .left(px(a.0.min(z.0)))
                .top(px(a.1.min(z.1)))
                .w(px((a.0 - z.0).abs()))
                .h(px((a.1 - z.1).abs()))
                .rounded(crate::look::round(3.))
                // Not the accent colour: selecting isn't an "on" state.
                .bg(rgba(0x7d828c4d))
                .border_1()
                .border_color(rgba(0xffffffb3))
        });
        div()
            .id("desk")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .font_family(crate::look::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| this.key(e, window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| this.press_desktop(e, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus, cx);
                this.close_rename(cx);
                this.picked.clear();
                cx.notify();
                this.menu(e.position, false, window, cx);
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| this.pointer_moved(e, window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _, cx| this.let_go(e, cx)))
            // Hand drags to the compositor at once: the surface covers the whole screen, so gpui never would.
            .on_drag_move::<Dragged>(|_, window, cx| {
                window.defer(cx, |window, cx| {
                    window.hand_drag_to_platform(cx);
                });
            })
            .on_drop(cx.listener(|this, d: &Dragged, window, cx| this.dropped(d, window, cx)))
            .on_drop(cx.listener(|this, d: &ExternalPaths, window, cx| {
                let (x, y) = points(window.mouse_position());
                this.drop_paths(d.paths().to_vec(), x, y, cx);
            }))
            .children(icons)
            .children(band)
    }
}
