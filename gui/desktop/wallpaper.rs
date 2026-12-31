//! The wallpaper layer on each screen, the desktop's right-click menu, the login screen's
//! copy, and the luminance under the bar for a clear bar.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{App, Context, MouseButton, ObjectFit, PlatformDisplay, RenderImage, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, img, rgb};
use crate::look::px;

use crate::look::color;
use crate::settings::Now;

pub struct Wallpaper {
    path: String,
    size: (u32, u32),
    /// The bar's height in picture pixels is `bar::HEIGHT * scale`.
    scale: f32,
    /// The bar was at the bottom.
    low: bool,
    picture: Option<Arc<RenderImage>>,
    /// Main screen only.
    desk: Option<gpui::Entity<crate::desk::Desk>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    /// Takes no clicks.
    Backdrop,
    Plain,
    /// Clicking it takes keyboard focus until a window is clicked.
    Files,
}

pub fn open(display: &dyn PlatformDisplay, kind: Kind, cx: &mut App) -> Option<WindowHandle<Wallpaper>> {
    let backdrop = kind == Kind::Backdrop;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(display.bounds())),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some("nami-desktop".into()),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: if backdrop { "nami-desktop:backdrop".into() } else { "nami-desktop:wallpaper".into() },
            layer: Layer::Background,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            exclusive_zone: Some(px(-1.)),
            // On-demand only once mapped: niri gives a new on-demand layer the keyboard,
            // stealing it from the welcome window at login.
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let screen = crate::screen::of(display);
    cx.open_window(options, |window, cx| {
        let scale = window.scale_factor();
        let size = ((screen.0 * scale) as u32, (screen.1 * scale) as u32);
        let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
        crate::look::color::DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
        let view = cx.new(|cx: &mut Context<Wallpaper>| {
            let now = cx.global::<Now>().0.clone();
            cx.observe(&now, |this, _, cx| this.look(cx)).detach();
            cx.observe_window_appearance(window, |this, window, cx| {
                let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
                crate::look::color::DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
                this.look(cx);
            })
            .detach();
            let desk = (kind == Kind::Files).then(|| crate::desk::Desk::new(window, cx));
            let mut wallpaper = Wallpaper { path: String::new(), size, scale, low: crate::bar::at_bottom(), picture: None, desk };
            wallpaper.look(cx);
            wallpaper
        });
        if kind == Kind::Files {
            window.on_next_frame(|window, _| window.on_next_frame(|window, _| window.set_keyboard_interactivity(KeyboardInteractivity::OnDemand)));
        }
        view
    })
    .ok()
}

/// A full-screen overlay: a popup from the background layer gets no outside clicks,
/// and a second popup there is a protocol error that kills the desktop.
pub struct DesktopMenu {
    at: gpui::Point<gpui::Pixels>,
    /// Below the bar.
    room: gpui::Size<gpui::Pixels>,
    focus: gpui::FocusHandle,
    list: crate::menu::List,
    /// And the submenu's rows.
    child_of: Option<usize>,
    child: crate::menu::List,
    /// While still held.
    held: Option<crate::menu::Held>,
    chosen: Rc<dyn Fn(i32, &mut App)>,
}

#[derive(Default)]
struct MenuOpen(Option<WindowHandle<DesktopMenu>>);
impl gpui::Global for MenuOpen {}

const WALLPAPER: i32 = 1;
const WIDGETS: i32 = 2;
const SETTINGS: i32 = 3;
const MONITOR: i32 = 4;
const DESIGN: i32 = 5;

pub fn menu_by_keys(cx: &mut App) {
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    let (width, height) = crate::screen::of(display.as_ref());
    open_menu(gpui::point(px(12.), px(crate::bar::top_room() + 12.)), gpui::size(gpui::px(width), gpui::px(height)), true, desktop_entries(), Rc::new(desktop_choice), cx);
}

pub fn desktop_entries() -> Vec<crate::menu::Entry> {
    use crate::menu::Entry;
    vec![
        Entry::new(WALLPAPER, "Change Wallpaper…"),
        Entry::new(WIDGETS, "Edit Widgets…"),
        Entry::new(DESIGN, "Design Desktop…"),
        Entry::line(),
        Entry::new(SETTINGS, "Settings").keys(crate::app_menu::key_for_desktop("settings")),
        Entry::new(MONITOR, "System Monitor").keys(crate::app_menu::key_for_desktop("processes")),
    ]
}

pub fn desktop_choice(id: i32, cx: &mut App) {
    match id {
        WALLPAPER => crate::niri::open_settings("appearance"),
        WIDGETS => crate::widgets::edit(true, cx),
        DESIGN => crate::niri::open_settings("appearance"),
        SETTINGS => crate::niri::open_settings(""),
        MONITOR => crate::monitor::open(cx),
        _ => {}
    }
}

fn desktop_menu(position: gpui::Point<gpui::Pixels>, screen: gpui::Size<gpui::Pixels>, cx: &mut App) {
    open_menu(position, screen, false, desktop_entries(), Rc::new(desktop_choice), cx);
}

/// `position`: wallpaper/screen coordinates.
pub fn open_menu(position: gpui::Point<gpui::Pixels>, screen: gpui::Size<gpui::Pixels>, by_keys: bool, entries: Vec<crate::menu::Entry>, chosen: Rc<dyn Fn(i32, &mut App)>, cx: &mut App) {
    use crate::menu::List;
    let Some(display) = crate::surface::display_in_use(cx) else { return };
    let mut list = List::new(entries);
    if by_keys {
        list.light_first();
    }
    let tall = crate::menu::height(&list.entries);
    let outside = crate::surface::catch_outside(display.as_ref(), cx);
    let options = crate::surface::over_screen("desktop-menu", display.as_ref());
        // The menu surface starts below the bar; flip left or up when there's no room.
    let (x, y) = (position.x, position.y - px(crate::bar::top_room()));
    let room_below = screen.height - px(crate::bar::HEIGHT);
    let x = if x + px(crate::menu::WIDTH + 8.) > screen.width { (x - px(crate::menu::WIDTH)).max(px(4.)) } else { x };
    let y = if y + px(tall + 8.) > room_below { (y - px(tall)).max(px(4.)) } else { y.max(px(4.)) };
    let at = gpui::point(x, y);
    let room = gpui::size(screen.width, room_below);
    let opened = cx.open_window(options, |window, cx| {
        crate::surface::follow_theme(window, cx);
        cx.new(|cx: &mut Context<DesktopMenu>| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            DesktopMenu { at, room, focus, list, child_of: None, child: List::new(Vec::new()), held: (!by_keys).then(crate::menu::Held::new), chosen }
        })
    });
    crate::surface::caught(outside, opened.as_ref().ok().map(|w| (*w).into()), cx);
    cx.set_global(MenuOpen(opened.ok()));
}

/// On release a click leaves the menu open; a drag chooses the row or closes it.
fn held_at(at: gpui::Point<gpui::Pixels>, let_go: bool, cx: &mut App) {
    let Some(open) = cx.default_global::<MenuOpen>().0 else { return };
    let _ = open.update(cx, |menu, window, cx| {
        let Some(held) = menu.held.as_mut() else { return };
        // The menu surface starts below the bar.
        let at = gpui::point(at.x, at.y - px(crate::bar::top_room()));
        held.saw(at);
        let (in_child, under) = menu.under(at);
        if let_go {
            let held = menu.held.take();
            match held.map(|h| h.release(under)) {
                Some(crate::menu::Release::Choose(i)) if in_child => menu.choose_child(i, window, cx),
                Some(crate::menu::Release::Choose(i)) => menu.choose(i, window, cx),
                Some(crate::menu::Release::Close) => window.remove_window(),
                _ => {}
            }
            return;
        }
        match under {
            crate::menu::Under::More(i) if !in_child => menu.open_child(i, false, cx),
            crate::menu::Under::Row(i) if in_child => {
                if menu.child.lit != Some(i) {
                    menu.child.lit = Some(i);
                    cx.notify();
                }
            }
            _ if in_child => {}
            other => {
                let lit = match other {
                    crate::menu::Under::Row(i) => Some(i),
                    _ => None,
                };
                if lit.is_some() {
                    menu.close_child(cx);
                }
                if menu.list.lit != lit {
                    menu.list.lit = lit;
                    cx.notify();
                }
            }
        }
    });
}

impl DesktopMenu {
    fn child_at(&self) -> Option<gpui::Point<gpui::Pixels>> {
        let i = self.child_of?;
        let w = px(crate::menu::WIDTH);
        let x = if self.at.x + w * 2. > self.room.width { self.at.x - w + px(4.) } else { self.at.x + w - px(4.) };
        let tall = px(crate::menu::height(&self.child.entries));
        let y = (self.at.y + px(crate::menu::top_of(&self.list.entries, i) - crate::menu::PADDING)).min(self.room.height - tall - px(4.)).max(px(4.));
        Some(gpui::point(x, y))
    }

    /// `at`: menu-surface coordinates; the bool is true in the submenu.
    fn under(&self, at: gpui::Point<gpui::Pixels>) -> (bool, crate::menu::Under) {
        let scale = crate::look::scale();
        let rel = |corner: gpui::Point<gpui::Pixels>| (f32::from(at.x - corner.x) / scale - 1., f32::from(at.y - corner.y) / scale - 1.);
        if let Some(corner) = self.child_at() {
            let (x, y) = rel(corner);
            let under = crate::menu::under(&self.child.entries, x, y);
            if under != crate::menu::Under::Nothing || ((0. ..crate::menu::WIDTH).contains(&x) && (0. ..crate::menu::height(&self.child.entries)).contains(&y)) {
                return (true, under);
            }
        }
        let (x, y) = rel(self.at);
        (false, crate::menu::under(&self.list.entries, x, y))
    }

    fn open_child(&mut self, i: usize, light: bool, cx: &mut Context<Self>) {
        let Some(entry) = self.list.entries.get(i) else { return };
        if self.child_of != Some(i) {
            self.child_of = Some(i);
            self.child = crate::menu::List::new(entry.children.clone());
        }
        self.list.lit = Some(i);
        if light && self.child.lit.is_none() {
            self.child.light_first();
        }
        cx.notify();
    }

    fn close_child(&mut self, cx: &mut Context<Self>) {
        if self.child_of.take().is_some() {
            cx.notify();
        }
    }

    fn choose(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.list.entries.get(i).filter(|e| e.enabled && !e.separator) else { return };
        if !entry.children.is_empty() {
            self.open_child(i, true, cx);
            return;
        }
        let id = entry.id;
        window.remove_window();
        (self.chosen)(id, cx);
    }

    fn choose_child(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.child.entries.get(i).filter(|e| e.enabled && !e.separator).map(|e| e.id) else { return };
        window.remove_window();
        (self.chosen)(id, cx);
    }
}

impl Render for DesktopMenu {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let glass = crate::surface::glass(cx);
        let regions: Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>> = Rc::default();
        let region = |regions: &Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>| {
            let regions = regions.clone();
            glass.then(|| gpui::canvas(move |bounds, _, _| regions.borrow_mut().extend(crate::surface::rounded(bounds, crate::look::shape::MENU)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
        };
        let rows = self.list.rows(cx, |m| &mut m.list, |this, i, window, cx| this.choose(i, window, cx), |this, i, _, _, cx| {
            match this.list.entries.get(i) {
                Some(e) if e.enabled && !e.children.is_empty() => this.open_child(i, false, cx),
                Some(e) if e.enabled && !e.separator => {
                    this.close_child(cx);
                    this.list.lit = Some(i);
                }
                _ => this.list.lit = None,
            }
            cx.notify();
        });
        let child = self.child_at().map(|corner| {
            let rows = self.child.rows(cx, |m| &mut m.child, |this, i, window, cx| this.choose_child(i, window, cx), |this, i, _, _, cx| {
                this.child.lit = this.child.entries.get(i).filter(|e| e.enabled && !e.separator).map(|_| i);
                cx.notify();
            });
            crate::menu::card()
                .id("menu-more")
                .role(gpui::Role::Menu)
                .children(region(&regions))
                .absolute()
                .left(corner.x)
                .top(corner.y)
                .w(px(crate::menu::WIDTH))
                .bg(crate::surface::panel_fill(cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(rows)
        });
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                let typed = e.keystroke.key_char.as_deref().filter(|_| !e.keystroke.modifiers.control && !e.keystroke.modifiers.platform);
                if this.child_of.is_some() && this.child.lit.is_some() {
                    match this.child.key(&e.keystroke.key, typed) {
                        crate::menu::Act::Close => window.remove_window(),
                        crate::menu::Act::Back => {
                            this.child.lit = None;
                            this.close_child(cx);
                        }
                        crate::menu::Act::Choose(i) => this.choose_child(i, window, cx),
                        crate::menu::Act::None | crate::menu::Act::Open(_) => return,
                        crate::menu::Act::Moved => cx.notify(),
                    }
                    cx.stop_propagation();
                    return;
                }
                match this.list.key(&e.keystroke.key, typed) {
                    crate::menu::Act::Close => window.remove_window(),
                    crate::menu::Act::Choose(i) => this.choose(i, window, cx),
                    crate::menu::Act::Open(i) => this.open_child(i, true, cx),
                    crate::menu::Act::None | crate::menu::Act::Back => return,
                    crate::menu::Act::Moved => {
                        this.close_child(cx);
                        cx.notify()
                    }
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.remove_window())
            .on_mouse_down(MouseButton::Right, |_, window, _| window.remove_window())
            .child(
                crate::menu::card()
                    .id("menu")
                    .role(gpui::Role::Menu)
                    .children(region(&regions))
                    .absolute()
                    .left(self.at.x)
                    .top(self.at.y)
                    .w(px(crate::menu::WIDTH))
                    .bg(crate::surface::panel_fill(cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(rows),
            )
            .children(child)
            .when(glass, |d| d.child(gpui::canvas(move |_, window, _| window.set_input_region(Some(&regions.borrow())), |_, _, _, _| {}).absolute().size_0()))
    }
}

/// A line each: light or dark, whether nothing moves, and the design if it isn't namiOS's own.
fn login_look(dark: bool, still: bool, design: &str) -> String {
    let still = if still { "still\n" } else if design.is_empty() { "" } else { "\n" };
    format!("{}\n{still}{design}{}", if dark { "dark" } else { "light" }, if design.is_empty() { "" } else { "\n" })
}

/// Small, since it's blurred there. The system copies these at logout as the user
/// (/etc/namios/greeter/wall.sh); rewritten only on change.
fn for_login(path: &str, still: bool, design: Option<&str>) {
    static WRITTEN: Mutex<Option<(String, bool, bool, String)>> = Mutex::new(None);
    let dark = color::DARK.load(std::sync::atomic::Ordering::Relaxed);
    // (A design of the person's own is a file in their home, which the login screen doesn't read.)
    let design = design.filter(|d| crate::designs::is_built_in(d)).unwrap_or_default().to_string();
    let now = (path.to_string(), dark, still, design.clone());
    {
        let Ok(mut written) = WRITTEN.lock() else { return };
        if written.as_ref() == Some(&now) {
            return;
        }
        *written = Some(now);
    }
    let path = PathBuf::from(path);
    std::thread::spawn(move || {
        let Some(dir) = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state/nami")) else { return };
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("login-look"), login_look(dark, still, &design));
        let new = dir.join("login-wallpaper.png.new");
        match crate::wall::filled(&path, 1280, 720) {
            Some(picture) if picture.save_with_format(&new, image::ImageFormat::Png).is_ok() => {
                let _ = std::fs::rename(&new, dir.join("login-wallpaper.png"));
            }
            _ => {
                let _ = std::fs::remove_file(&new);
            }
        }
    });
}

/// Shared so each screen doesn't hold a full copy. Blocks; call off the UI thread.
fn shared_picture(path: &str, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    type Kept = Vec<(String, u32, u32, Arc<RenderImage>)>;
    static KEPT: Mutex<Kept> = Mutex::new(Vec::new());
    let mut kept = KEPT.lock().ok()?;
    if let Some(found) = kept.iter().find(|k| k.0 == path && k.1 == width && k.2 == height) {
        return Some(found.3.clone());
    }
    let picture = crate::wall::picture(&PathBuf::from(path), width, height).or_else(|| {
        if ![crate::wall::DEFAULT, crate::wall::DEFAULT_LIGHT, crate::wall::OWN, crate::wall::OWN_LIGHT].contains(&path) {
            crate::system::say("Your wallpaper couldn't be opened", path);
        }
        crate::wall::picture(&PathBuf::from(crate::wall::shown(crate::wall::default())), width, height)
    })?;
    kept.retain(|k| k.0 == path);
    kept.push((path.to_string(), width, height, picture.clone()));
    Some(picture)
}

/// Mean WCAG luminance and its standard deviation, scaled 0–255 for 0–1.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Under {
    pub luminance: u8,
    pub spread: u8,
}

impl Under {
    pub fn luminance(self) -> f32 {
        f32::from(self.luminance) / 255.
    }
    pub fn spread(self) -> f32 {
        f32::from(self.spread) / 255.
    }
}

/// Bar items use the strips they cover (`under_span`).
pub const STRIPS: usize = 32;

/// `None` until measured. Shared by all screens, since they show one picture.
static UNDER_BAR: std::sync::Mutex<Option<[Under; STRIPS]>> = std::sync::Mutex::new(None);

pub fn under_bar_now() -> [Under; STRIPS] {
        // The slate background, 0x2a3650.
    UNDER_BAR.lock().ok().and_then(|u| *u).unwrap_or([Under { luminance: 9, spread: 0 }; STRIPS])
}

/// `from`..`to`: fractions of the width. Spread counts across and within strips.
pub fn under_span(strips: &[Under; STRIPS], from: f32, to: f32) -> Under {
    let n = STRIPS as f32;
    let first = ((from.clamp(0., 1.) * n).floor() as usize).min(STRIPS - 1);
    let last = (((to.clamp(0., 1.) * n).ceil() as usize).max(first + 1)).min(STRIPS);
    let part = &strips[first..last];
    let count = part.len() as f32;
    let mean = part.iter().map(|u| u.luminance()).sum::<f32>() / count;
    let squares = part.iter().map(|u| u.spread().powi(2) + u.luminance().powi(2)).sum::<f32>() / count;
    let spread = (squares - mean * mean).max(0.).sqrt();
    Under { luminance: (mean * 255.).round() as u8, spread: (spread * 255.).round() as u8 }
}

pub fn linear(channel: u8) -> f32 {
    let c = f32::from(channel) / 255.;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// BGRA picture `width` pixels wide.
fn under_bar(pixels: &[u8], width: u32, rows: u32, low: bool) -> [Under; STRIPS] {
    let table: Vec<f32> = (0..=255u8).map(linear).collect();
    let mut sums = [(0f64, 0f64, 0usize); STRIPS];
    let width = width.max(1) as usize;
    let n = (width * rows as usize * 4).min(pixels.len());
    let pixels = if low { &pixels[pixels.len() - n..] } else { pixels };
    // Every fourth pixel is enough.
    for (i, px) in pixels[..n].chunks_exact(16).enumerate() {
        let strip = ((i * 4) % width * STRIPS / width).min(STRIPS - 1);
        let l = f64::from(0.2126 * table[px[2] as usize] + 0.7152 * table[px[1] as usize] + 0.0722 * table[px[0] as usize]);
        sums[strip].0 += l;
        sums[strip].1 += l * l;
        sums[strip].2 += 1;
    }
    sums.map(|(sum, squares, count)| {
        if count == 0 {
            return Under::default();
        }
        let mean = sum / count as f64;
        let spread = (squares / count as f64 - mean * mean).max(0.).sqrt();
        Under { luminance: (mean * 255.).round() as u8, spread: (spread * 255.).round() as u8 }
    })
}

impl Wallpaper {
    fn look(&mut self, cx: &mut Context<Self>) {
        let settings = cx.global::<Now>().0.read(cx);
        let path = crate::wall::shown(&settings.wallpaper);
        for_login(&path, settings.still, settings.design.as_deref());
        if path == self.path {
            return;
        }
        self.path = path.clone();
        let (width, height) = self.size;
        let rows = (crate::bar::HEIGHT * self.scale).ceil() as u32;
        let low = self.low;
        // Spawn now, not when the UI thread is free: decoding overlaps startup.
        let asked = path.clone();
        let making = cx.background_executor().spawn(async move {
            crate::mark("a wallpaper's picture asked for");
            let picture = shared_picture(&asked, width, height);
            let light = picture.as_ref().and_then(|p| Some(under_bar(p.as_bytes(0)?, width, rows, low)));
            (picture, light)
        });
        cx.spawn(async move |this, cx| {
            let (picture, light) = making.await;
            crate::mark("a wallpaper's picture made");
            // Startup stops waiting for it.
            if picture.is_none() {
                crate::start::WALL_DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let _ = this.update(cx, |this, cx| {
                crate::give_back(cx);
                // A picture that fails keeps the current one; stale results are ignored.
                if picture.is_some() && this.path == path && (this.size, this.low) == ((width, height), low) {
                    if let Some(light) = light {
                        let changed = UNDER_BAR.lock().map(|mut u| u.replace(light) != Some(light)).unwrap_or(false);
                        if changed {
                            cx.refresh_windows();
                        }
                    }
                    if let Some(old) = std::mem::replace(&mut this.picture, picture) {
                        // Otherwise it stays in each window's atlas.
                        cx.drop_image(old, None);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for Wallpaper {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (viewport, scale) = (window.viewport_size(), window.scale_factor());
        let now = ((f32::from(viewport.width) * scale).round() as u32, (f32::from(viewport.height) * scale).round() as u32);
        if (now, crate::bar::at_bottom()) != (self.size, self.low) && now.0 > 0 && now.1 > 0 {
            self.low = crate::bar::at_bottom();
            self.size = now;
            self.scale = scale;
            self.path.clear();
            self.look(cx);
        }
        if self.picture.is_some() {
            crate::mark("a wallpaper shown");
            crate::start::WALL_DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        div()
            .id("desktop")
            .size_full()
            .bg(rgb(0x2a3650))
            .capture_any_mouse_down(|_, _, cx| crate::menu::close_all(cx))
            .on_mouse_down(MouseButton::Right, move |e, _, cx| desktop_menu(e.position, viewport, cx))
            .on_mouse_move(|e, _, cx| held_at(e.position, false, cx))
            .capture_any_mouse_up(|e, _, cx| held_at(e.position, true, cx))
            .when_some(self.picture.clone(), |d, picture| d.child(img(picture).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Fill)))
            .when_some(self.desk.clone(), |d, desk| d.child(desk))
    }
}

#[cfg(test)]
mod tests {
    use super::{STRIPS, Under, under_bar, under_span};

    /// Top `rows` follow `top` left to right (alternating every 4 pixels), the rest is `rest`.
    fn picture(top: &[&[[u8; 3]]], rest: [u8; 3], width: u32, height: u32, rows: u32) -> Vec<u8> {
        (0..width * height).flat_map(|i| {
            let [r, g, b] = if i / width < rows {
                let colours = top[((i % width) as usize * top.len()) / width as usize];
                colours[(i % width) as usize / 4 % colours.len()]
            } else {
                rest
            };
            [b, g, r, 255]
        }).collect()
    }

    #[test]
    fn what_is_under_the_bar() {
        let (white, black): (&[[u8; 3]], &[[u8; 3]]) = (&[[255, 255, 255]], &[[0, 0, 0]]);
        let all = |strips: [Under; STRIPS]| under_span(&strips, 0., 1.);
        assert_eq!(all(under_bar(&picture(&[white], [0, 0, 0], 256, 40, 8), 256, 8, false)).luminance, 255);
        assert_eq!(all(under_bar(&picture(&[black], [255, 255, 255], 256, 40, 8), 256, 8, false)).luminance, 0);
        // Mid grey (sRGB 128) is about a fifth as light as white.
        let grey = all(under_bar(&picture(&[&[[128, 128, 128]]], [0, 0, 0], 256, 40, 8), 256, 8, false));
        assert!((50..58).contains(&grey.luminance) && grey.spread == 0, "{grey:?}");
        let sky = under_bar(&picture(&[black, black, white, white], [0, 0, 0], 256, 40, 8), 256, 8, false);
        assert_eq!((under_span(&sky, 0., 0.5).luminance, under_span(&sky, 0.5, 1.).luminance), (0, 255));
        let both = under_span(&sky, 0.25, 0.75);
        assert!((120..135).contains(&both.luminance) && both.spread > 120, "{both:?}");
        let clouds = all(under_bar(&picture(&[&[[255, 255, 255], [0, 0, 0]]], [0, 0, 0], 256, 40, 8), 256, 8, false));
        assert!((120..135).contains(&clouds.luminance) && clouds.spread > 120, "{clouds:?}");
        assert_eq!(all(under_bar(&picture(&[white], [0, 0, 0], 256, 40, 8), 256, 8, true)).luminance, 0);
        assert_eq!(all(under_bar(&[], 256, 8, false)), Under::default());
    }
}
