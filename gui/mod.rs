//! namiOS's part of nami-gui: Settings pages (pages/), code shared with the desktop
//! (shared/), and standalone windows (welcome, installer, timeline).
//! Plugs into nami's window through `os::Os` (`Namios` below).

pub mod install_namios;
#[cfg(feature = "component-preview")]
mod page_picture;
pub mod pages;
pub mod shared;
pub mod timeline;
pub mod try_keys;
pub mod welcome;
pub mod welcome_art;
pub mod whats_new;
pub mod window_keys;

use gpui::prelude::*;
use gpui::{AnyElement, App, Bounds, Context, Div, Entity, FontWeight, KeyDownEvent, Window, WindowBounds, WindowOptions, div, rgb, size};

use crate::input::TextInput;
use crate::look::{Press, Stop, px, text};
use crate::os::Os;
use crate::shell::view::{own_lines, own_pages};
use crate::shell::{Line, Side};
use crate::ui::color;
use crate::{Page, Shell, fit, icons, nami};
use pages::preferences::{self, Group, Part, parts_of};
use pages::{accounts, backups, computer, displays, fingerprints, home, install, moving, people, settings, setup, storage};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OsPage {
    People,
    /// A Settings category (`State::settings_part`), or its search results.
    Settings,
    Backups,
    /// Transfer Your Files.
    Moving,
    /// About.
    Computer,
    Install,
}

#[derive(Clone, Copy, Debug)]
pub enum OsLine {
    /// Listed first when running from the USB drive.
    Install,
    Part(Part),
    /// A component's own page, by its folder and name.
    Component(&'static str, &'static str),
}

pub struct State {
    /// The component's page that's open: Components' part, with it in place of the list.
    pub component: Option<Entity<shared::component_view::ComponentView>>,
    /// What Components draws.
    pub gallery: pages::component_gallery::Gallery,
    /// Appearance's, with what an agent is drafting.
    pub studio: pages::studio::Studio,
    pub settings_part: Part,
    pub people: people::Form,
    pub fingerprints: fingerprints::Form,
    pub accounts: accounts::Form,
    pub setup: setup::Form,
    pub settings: settings::Form,
    pub backups: backups::Backups,
    pub moving: moving::Moving,
    /// About.
    pub computer_page: computer::Computer,
    pub install: install::Install,
    /// Remote address, password and confirmation, folder to restore.
    pub backup_to: Entity<TextInput>,
    pub backup_pw: Entity<TextInput>,
    pub backup_pw2: Entity<TextInput>,
    pub backup_path: Entity<TextInput>,
    /// Apps' volume, for General's header.
    pub space: Option<(u64, u64)>,
    /// Version, last backup, system check problems.
    pub header: Option<home::Header>,
}

pub struct Namios;

const SETTINGS: Page = Page::Os(OsPage::Settings);
const INSTALL: Page = Page::Os(OsPage::Install);

impl Os for Namios {
    type State = State;
    type Page = OsPage;
    type Line = OsLine;

    fn on() -> bool {
        crate::look::on_namios()
    }

    fn command(args: &[String]) -> bool {
        #[cfg(feature = "component-preview")]
        if page_picture::command(args) {
            return true;
        }
        pages::component_tool::command(args) || whats_new::command(args) || pages::privacy::command(args) || storage::command(args) || shared::sound::command(args) || pages::brightness::command(args)
    }

    /// A folder's backups or a file's earlier versions.
    fn run_apart() -> bool {
        let Some(mode) = timeline::wanted() else { return false };
        timeline::run(mode);
        true
    }

    fn own_window_asked() -> bool {
        std::env::args().any(|a| a == "--welcome" || a == "--install-namios" || a == "--whats-new")
    }

    fn has_whats_new() -> bool {
        true
    }

    fn open_whats_new() {
        welcome::open("--whats-new");
    }

    fn open_own_window(cx: &mut App) -> bool {
        // `--ask` at session start offers Try or Install first.
        if std::env::args().any(|a| a == "--install-namios") {
            let ask = std::env::args().any(|a| a == "--ask");
            let bounds = Bounds::centered(None, size(px(720.), px(560.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    app_id: Some("namios-install".into()),
                    titlebar: Some(gpui::TitlebarOptions { title: Some("Install namiOS".into()), ..Default::default() }),
                    // niri keeps a floating window's screen fraction on scale change; at 2 it would cut steps off.
                    window_min_size: Some(size(px(720.), px(560.))),
                    ..Default::default()
                },
                |window, cx| {
                    crate::follow_theme(window);
                    window.observe_window_appearance(|window, _| crate::follow_theme(window)).detach();
                    let w = cx.new(|cx| install_namios::InstallNamios::new(ask, cx));
                    w.update(cx, |w, cx| w.focus(window, cx));
                    // Closing mid-install would leave the disk half written.
                    let busy = w.downgrade();
                    window.on_window_should_close(cx, move |_, cx| !busy.upgrade().is_some_and(|w| w.read(cx).installing()));
                    w
                },
            )
            .unwrap_or_else(|e| crate::no_window(&e.to_string()));
            cx.activate(true);
            return true;
        }
        if std::env::args().any(|a| a == "--whats-new") {
            let look = &crate::own_file()["namios"]["appearance"];
            cx.set_reduce_motion(crate::designs::still(look["design"].as_str(), look["animations"].as_bool() == Some(false)));
            let bounds = Bounds::centered(None, size(px(600.), px(620.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // Own app id: bar and Dock show it as its own app.
                    app_id: Some("nami-whats-new".into()),
                    titlebar: Some(gpui::TitlebarOptions { title: Some("What's New".into()), ..Default::default() }),
                    window_min_size: Some(size(px(480.), px(420.))),
                    ..Default::default()
                },
                |window, cx| {
                    crate::follow_theme(window);
                    window.observe_window_appearance(|window, _| crate::follow_theme(window)).detach();
                    let w = cx.new(whats_new::WhatsNew::new);
                    w.update(cx, |w, cx| {
                        window.set_window_title(&w.title());
                        w.focus(window, cx)
                    });
                    w
                },
            )
            .unwrap_or_else(|e| crate::no_window(&e.to_string()));
            cx.activate(true);
            return true;
        }
        if std::env::args().any(|a| a == "--welcome") {
            let from_stick = nami::from_stick();
            // Passed by nami-welcome.service on the very first login.
            let first_login = std::env::args().any(|a| a == "--first-login");
            // From Settings › General.
            let how = std::env::args().any(|a| a == "--how");
            let look = &crate::own_file()["namios"]["appearance"];
            cx.set_reduce_motion(crate::designs::still(look["design"].as_str(), look["animations"].as_bool() == Some(false)));
            crate::motion::set_reduced(look["reduce-motion"].as_bool() == Some(true));
            let bounds = Bounds::centered(None, size(px(760.), px(580.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    app_id: Some("nami-welcome".into()),
                    titlebar: Some(gpui::TitlebarOptions { title: Some(if how { "How namiOS Works" } else { "Welcome to namiOS" }.into()), ..Default::default() }),
                    // Keeps it whole at any screen scale.
                    window_min_size: Some(size(px(760.), px(580.))),
                    // So its picture shows the wallpaper through (look::vibrant).
                    window_background: if welcome::glass() { gpui::WindowBackgroundAppearance::Transparent } else { gpui::WindowBackgroundAppearance::Opaque },
                    ..Default::default()
                },
                |window, cx| {
                    crate::follow_theme(window);
                    window.observe_window_appearance(|window, _| crate::follow_theme(window)).detach();
                    let at = std::env::args().skip_while(|a| a != "--at").nth(1);
                    let w = cx.new(|cx| {
                        let mut w = welcome::Welcome::new(from_stick, first_login, how, cx);
                        if let Some(at) = at.as_deref() {
                            w.open_at(at);
                        }
                        w
                    });
                    w.update(cx, |w, cx| w.focus(window, cx));
                    let closing = w.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        let _ = closing.update(cx, |w, _| w.settle());
                        true
                    });
                    w
                },
            )
            .unwrap_or_else(|e| crate::no_window(&e.to_string()));
            cx.activate(true);
            return true;
        }
        false
    }

    fn early() {
        home::early();
        // `--page`, or the one the desktop requested.
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|_| !crate::look::as_other_linux());
        let asked = std::env::args().skip_while(|a| a != "--page").nth(1).or_else(|| std::fs::read_to_string(std::path::Path::new(&runtime?).join("nami-gui-settings")).ok());
        preferences::early(asked);
    }

    fn first_look(g: &mut Shell, cx: &mut Context<Shell>) {
        home::look_first(g, cx);
        pages::component::look(g);
        preferences::first_look(g, cx);
    }

    fn state(cx: &mut Context<Shell>) -> State {
        // Live values only while Settings is active: the page's every second, the sidebar's every 3.
        cx.spawn(async move |this, cx| {
            let (mut ticks, mut was_used) = (0u32, true);
            loop {
                ticks += 1;
                let used = cx.update(crate::shell::in_use);
                let again = used && !was_used;
                was_used = used;
                // Settings goes on without a window (an app installing); a component doesn't.
                if cx.update(|cx| cx.windows().is_empty()) {
                    let _ = this.update(cx, |this, cx| pages::component::leave(this, cx));
                }
                let Ok((part, home)) = this.update(cx, |this, _| (preferences::refresh(this).filter(|_| preferences::settled(this) && used), used && (again || ticks % 3 == 0))) else { return };
                if home {
                    let _ = this.update(cx, |_, cx| home::look(cx));
                }
                // Displays every second (brightness keys); Phone too, for an incoming pairing code.
                if let Some(part) = part.filter(|p| again || ticks % 4 == 0 || matches!(p, Part::Displays | Part::Phone)) {
                    let live = crate::bounded::apart(move || preferences::Live::read(part)).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(live) = live.filter(|_| this.os.settings_part == part && preferences::settled(this)) {
                            this.os.settings.live = live;
                            cx.notify();
                        }
                    });
                }
                // Sleep last, so the first read happens as the window opens.
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
        cx.set_global(shared::component_view::Outside { notify: pages::component::notify, bar: |_, _, _| {}, open: pages::component::open_or_closed });
        State {
            component: None,
            gallery: Default::default(),
            studio: Default::default(),
            settings_part: if setup::windows_switch().is_some() { Part::Appearance } else { Part::Terminal },
            people: people::Form::new(cx),
            fingerprints: Default::default(),
            accounts: accounts::Form::new(cx),
            setup: setup::Form::new(cx),
            settings: settings::Form::new(cx),
            backups: Default::default(),
            moving: Default::default(),
            computer_page: Default::default(),
            install: install::Install::new(cx),
            backup_to: cx.new(|cx| TextInput::new(cx, "sftp:you@nas:/backups/laptop", "", false)),
            backup_pw: cx.new(|cx| TextInput::new(cx, "Password", "", true)),
            backup_pw2: cx.new(|cx| TextInput::new(cx, "Verify password", "", true)),
            backup_path: cx.new(|cx| TextInput::new(cx, "/home/you/Documents", "", false)),
            space: None,
            header: None,
        }
    }

    fn first_page() -> Option<Page> {
        if std::env::args().any(|a| a == "--install") {
            // From the welcome's Install button on the USB drive.
            Some(INSTALL)
        } else if std::env::args().any(|a| a == "--settings") {
            Some(SETTINGS)
        } else if pages::store_mode() {
            None
        } else {
            Some(SETTINGS)
        }
    }

    fn subpage(os: &State) -> usize {
        os.settings_part as usize
    }

    fn page_named(name: &str) -> Option<Page> {
        preferences::page_named(name)
    }

    fn route(g: &mut Shell, name: &str, cx: &mut Context<Shell>) -> bool {
        preferences::go_asked(g, name, cx);
        true
    }

    fn first_route(g: &mut Shell, name: &str, cx: &mut Context<Shell>) -> bool {
        match name {
            "install" => g.page = INSTALL,
            "overview" | "home" | "status" => preferences::open(g, Part::Computer, cx),
            "backups" | "about" | "people" => g.go_asked(name, cx),
            _ => return false,
        }
        true
    }

    fn first_part(g: &mut Shell, asked: Option<String>, cx: &mut Context<Shell>) {
        // The gear in a component's panel, with Settings not open yet.
        if let Some(name) = asked.as_deref().filter(|a| (a.starts_with("component:") || a.starts_with("plugin:")) && !pages::store_mode()) {
            return g.go_asked(name, cx);
        }
        if (g.page == SETTINGS || asked.is_some()) && !pages::store_mode() {
            let part = asked.as_deref().and_then(preferences::named).unwrap_or_else(|| preferences::first(g));
            preferences::open(g, part, cx);
        }
    }

    fn entering(g: &mut Shell, page: Page, cx: &mut Context<Shell>) {
        pages::component::leave(g, cx);
        if page == SETTINGS {
            let part = preferences::first(g);
            preferences::go(g, part, cx);
        }
        g.os.settings.search.update(cx, |s, cx| s.set(cx, ""));
        match page {
            Page::Os(OsPage::Backups) => backups::look(cx),
            Page::Os(OsPage::Computer) => computer::look(g, cx),
            Page::Os(OsPage::Moving) => {
                g.os.moving = Default::default();
                moving::look(cx);
            }
            _ => {}
        }
    }

    fn title(g: &Shell, page: OsPage, cx: &App) -> Option<String> {
        Some(match page {
            OsPage::Settings => preferences::title(g, cx),
            OsPage::People => "People".into(),
            OsPage::Backups => "Backups".into(),
            OsPage::Moving => "Transfer Your Files".into(),
            OsPage::Computer => "About".into(),
            OsPage::Install => "Install on This Computer".into(),
        })
    }

    fn render(g: &mut Shell, page: OsPage, cx: &mut Context<Shell>) -> Div {
        match page {
            OsPage::People => people::render(g, cx),
            OsPage::Settings => preferences::render(g, cx),
            OsPage::Backups => backups::render(g, cx),
            OsPage::Moving => moving::render(g, cx),
            OsPage::Computer => computer::render(g, cx).child(about_more(cx)),
            OsPage::Install => install::render(g, cx),
        }
    }

    fn widest(_page: OsPage) -> f32 {
        fit::SETTINGS_WIDEST
    }

    fn on_system_file(page: OsPage) -> bool {
        matches!(page, OsPage::People | OsPage::Settings)
    }

    fn back_label(g: &Shell, page: OsPage) -> Option<&'static str> {
        (page == OsPage::Settings).then(|| preferences::label_of(g.os.settings_part))
    }

    fn sidebar(s: Side) -> Option<Vec<Line>> {
        let mut lines = Vec::new();
        if s.from_stick {
            lines.push(Line::Os(OsLine::Install));
        }
        // Previewed as on another distribution.
        if s.store {
            return (!lines.is_empty()).then(|| [lines, own_lines(s)].concat());
        }
        let have_nami = s.have_nami;
        let parts = |group| parts_of(group, s.desktop).into_iter().map(|p| Line::Os(OsLine::Part(p)));
        // Most-used first so small screens show it: devices, desktop, then user's and computer's.
        let heading = |lines: &mut Vec<Line>, name: &'static str| lines.push(Line::Heading(name));
        for (group, name) in [(Group::Devices, "Devices"), (Group::Desktop, "Desktop")] {
            let these: Vec<Line> = parts(group).collect();
            if !these.is_empty() {
                heading(&mut lines, name);
                lines.extend(these);
            }
        }
        heading(&mut lines, "You");
        // nami's own pages; History lives in General.
        lines.extend(own_pages(have_nami).into_iter().filter(|l| !matches!(l, Line::To(_, _, _, Page::History, _))));
        lines.extend(parts(Group::You));
        heading(&mut lines, "This Computer");
        // While one is waiting (or the page is open).
        if s.requests {
            lines.push(Line::To("requests", "inbox", "Requests", Page::Requests, have_nami));
        }
        let general = |l: &Line| matches!(l, Line::Os(OsLine::Part(Part::Computer)));
        lines.extend(parts(Group::Computer).filter(general));
        // System-wide changes need an admin, or an admin's unlock.
        lines.push(Line::To("people", "people", "People", Page::Os(OsPage::People), have_nami));
        lines.extend(parts(Group::Computer).filter(|l| !general(l)));
        let components = if s.desktop { pages::component::listed() } else { Vec::new() };
        if !components.is_empty() {
            heading(&mut lines, "Components");
            lines.extend(components.into_iter().map(|(id, name)| Line::Os(OsLine::Component(id, name))));
        }
        if s.move_to {
            lines.push(Line::To("move-to-namios", "computer", "Move to namiOS", Page::MoveToNamios, true));
        }
        Some(lines)
    }

    fn sidebar_top(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        if pages::store_mode() {
            return None;
        }
        let keys = if g.mac_keys() { "Super+F" } else { "Ctrl+F" };
        let field = g.os.settings.search.clone();
        Some(
            div()
                .id("search-pill")
                .flex_none()
                .mb(px(10.))
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&gpui::Focusable::focus_handle(this.os.settings.search.read(cx), cx), cx);
                }))
                .child(crate::look::search_pill(icons::glyph("search", 14., color::side_muted()), field, keys))
                .into_any_element(),
        )
    }

    fn line_row(g: &Shell, line: OsLine, cx: &mut Context<Shell>) -> AnyElement {
        match line {
            OsLine::Install => div()
                .id("install")
                .flex_none()
                .mt(px(8.))
                .mb(px(16.))
                .px(px(12.))
                .h(px(crate::look::shape::BUTTON))
                .flex()
                .items_center()
                .rounded(crate::look::round(crate::look::shape::ROW))
                .bg(rgb(color::default_fill()))
                .text_color(rgb(color::on_default()))
                .text_size(px(text::BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .press()
                .when(g.page == INSTALL, |d| d.border_2().border_color(rgb(color::text())))
                .on_click(cx.listener(|this, _, window, cx| this.go(INSTALL, window, cx)))
                .child("Install on This Computer")
                .into_any_element(),
            OsLine::Part(part) => preferences::part_row(g, part, cx).into_any_element(),
            OsLine::Component(id, name) => pages::component::side_row(g, id, name, cx).into_any_element(),
        }
    }

    fn line_lit(g: &Shell, line: OsLine) -> bool {
        match line {
            OsLine::Part(part) => g.page == SETTINGS && part == g.os.settings_part && g.os.component.is_none(),
            _ => false,
        }
    }

    fn line_stop(line: OsLine) -> bool {
        matches!(line, OsLine::Part(_) | OsLine::Component(..))
    }

    fn line_open(g: &mut Shell, line: OsLine, _: &mut Window, cx: &mut Context<Shell>) {
        if let OsLine::Part(part) = line {
            preferences::open(g, part, cx);
        } else if let OsLine::Component(id, _) = line {
            pages::component::open(g, id, cx);
        }
    }

    fn line_label(line: OsLine) -> Option<String> {
        match line {
            OsLine::Part(part) => Some(preferences::label_of(part).into()),
            OsLine::Component(_, name) => Some(name.into()),
            OsLine::Install => None,
        }
    }

    /// Not shown on other distributions.
    fn dev_rows(g: &Shell, cx: &mut Context<Shell>) -> Vec<AnyElement> {
        if pages::store_mode() {
            return Vec::new();
        }
        preferences::parts_in(g, Group::Developer).into_iter().map(|part| preferences::part_row(g, part, cx).into_any_element()).collect()
    }

    fn dev_foot(_: &Shell, _: &mut Context<Shell>) -> Option<AnyElement> {
        crate::look::on_namios().then(|| welcome_line().into_any_element())
    }

    fn find(g: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        if g.page != SETTINGS {
            preferences::open(g, g.os.settings_part, cx);
        }
        let search = gpui::Focusable::focus_handle(g.os.settings.search.read(cx), cx);
        window.focus(&search, cx);
        cx.notify();
    }

    /// Escape clears and leaves it, Enter opens the first result.
    fn key(g: &mut Shell, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        let k = &e.keystroke;
        let in_search = gpui::Focusable::focus_handle(g.os.settings.search.read(cx), cx).is_focused(window);
        let searched = g.os.settings.search.read(cx).content.trim().to_string();
        if in_search && k.key == "escape" {
            g.os.settings.search.update(cx, |s, cx| s.set(cx, ""));
            window.focus(&g.root_focus, cx);
        } else if in_search && k.key == "enter" && !searched.is_empty() {
            preferences::open_found(g, &searched, window, cx);
            window.focus(&g.root_focus, cx);
        } else {
            return false;
        }
        true
    }

    fn overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        fingerprints::overlay(g, cx).or_else(|| accounts::overlay(g, cx))
    }

    fn holds_keys(g: &Shell) -> bool {
        g.os.settings.capturing.is_some()
    }

    fn arrows_free(g: &Shell, window: &Window, cx: &App) -> bool {
        let in_search = gpui::Focusable::focus_handle(g.os.settings.search.read(cx), cx).is_focused(window);
        g.os.settings.capture.is_focused(window) || (in_search && g.os.settings.search.read(cx).content.trim().is_empty())
    }

    /// Order: a removal or question, Install's confirmation, then pending display settings.
    fn back_asking(g: &mut Shell, cx: &mut Context<Shell>) -> bool {
        if fingerprints::close(g) || accounts::close(g) || g.os.people.removing.take().is_some() || g.os.settings.asking.take().is_some() || std::mem::take(&mut g.os.install.confirming) {
            return true;
        }
        if g.os.settings.trying.is_some() {
            displays::go_back(g, cx);
            return true;
        }
        false
    }

    /// Or returns from a subpage to its parent.
    fn back_last(g: &mut Shell, cx: &mut Context<Shell>) -> bool {
        if g.page == SETTINGS && !g.os.settings.search.read(cx).content.is_empty() {
            g.os.settings.search.update(cx, |s, cx| s.set(cx, ""));
        } else if let Some(back) = preferences::under(g, cx) {
            match back {
                preferences::Back::Part(part) => preferences::open(g, part, cx),
                preferences::Back::Page(page) => {
                    g.page = page;
                    Self::entering(g, page, cx);
                }
            }
        } else {
            return false;
        }
        true
    }

    fn above(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        preferences::under(g, cx).map(|back| preferences::back_button(back, cx).into_any_element())
    }

    /// Its sidebar also has one to leave it.
    fn dev_switch_elsewhere() -> bool {
        !pages::store_mode()
    }

    fn banner(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        displays::banner(g, cx).map(IntoElement::into_any_element)
    }

    fn has_row(g: &Shell, path: &[String], cx: &App) -> bool {
        g.page == SETTINGS && preferences::has_row(g, path, cx)
    }

    /// Except Terminal's and General's files.
    fn quiet_footer(g: &Shell, cx: &App) -> bool {
        let searching = !g.os.settings.search.read(cx).content.trim().is_empty();
        g.page == SETTINGS && (searching || !matches!(g.os.settings_part, Part::Terminal | Part::Computer))
    }

    fn status(g: &Shell, cx: &App) -> (bool, bool, &'static str) {
        let wifi_password = match (g.os.settings.asking.is_some(), g.os.settings.wifi_password.read(cx).revealed()) {
            (false, _) => "none",
            (true, false) => "dots",
            (true, true) => "shown",
        };
        (preferences::read_yet(g), g.os.settings.glance.is_some(), wifi_password)
    }

    fn timed(g: &Shell, page: OsPage, _cx: &App) -> (String, Vec<(&'static str, bool)>) {
        match page {
            OsPage::Settings => {
                let part = g.os.settings_part;
                let mut parts = vec![("read", preferences::read_yet(g))];
                if part == Part::Computer {
                    let desktop = setup::windows_switch().is_some();
                    parts.extend([("header: name", !g.system.is_null()), ("header: space", g.os.space.is_some()), ("header: version and backup", g.os.header.is_some())]);
                    if desktop {
                        parts.extend([("header: picture", g.os.settings.overview_picture.is_some()), ("sidebar values", g.os.settings.glance.is_some())]);
                    }
                }
                if part == Part::Appearance {
                    parts.push(("previews", preferences::previews_made(g)));
                }
                (format!("Settings/{}", preferences::label_of(part)), parts)
            }
            page => (format!("{page:?}"), Vec::new()),
        }
    }

    fn writing() -> bool {
        setup::writing()
    }

    fn reloaded(g: &mut Shell, cx: &mut Context<Shell>) {
        settings::sync(g, cx);
        pages::component::look(g);
    }

    fn locked(g: &mut Shell) {
        g.os.people.apps = None;
    }

    fn after_run(g: &mut Shell, cx: &mut Context<Shell>) {
        g.os.space = home::space();
        // After Clean Up Now, or an install.
        if g.os.settings_part == Part::Storage {
            storage::look_again(cx);
        }
    }

    fn after_job(g: &mut Shell) {
        g.os.space = home::space();
    }

    fn in_words(path: &[String], value: &str) -> Option<(&'static str, String)> {
        preferences::in_words(path, value)
    }
}

fn about_more(cx: &mut Context<Shell>) -> Div {
    use crate::ui::{setting_card as card, setting_row as row};
    let report = crate::ui::pill("about-report".into(), "Report a Problem…", false).stop(cx).on_click(cx.listener(|g, _, window, cx| g.go(Page::Report, window, cx)));
    let mut rows = Vec::new();
    if crate::look::on_namios() {
        let welcome = crate::ui::pill("about-welcome".into(), "Show Welcome", false).stop(cx).on_click(|_, _, _| welcome::open("--welcome"));
        rows.push(row("Welcome to namiOS", "The tour from your first login, again.", welcome.into_any_element(), false));
    }
    rows.push(row("Report a Problem", "Describe what went wrong. The report includes what's needed to look into it.", report.into_any_element(), true));
    div().pt(px(4.)).child(card("", rows))
}

/// A line in Developer mode's sidebar.
fn welcome_line() -> gpui::Stateful<Div> {
    div()
        .id("welcome")
        .flex_none()
        .px(px(12.))
        .h(px(28.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(crate::look::round(crate::look::shape::ROW))
        .text_size(px(text::BODY))
        .cursor_pointer()
        .press_row()
        .hover(|s| s.bg(color::hover_pill()))
        .child(icons::glyph("mark", 16., color::side_muted()))
        .child("Welcome")
        .on_click(|_, _, _| welcome::open("--welcome"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The PAGES list in the nami command's desktop_ctl.rs.
    fn desktop_pages() -> Vec<String> {
        fn find(dir: &std::path::Path) -> Option<std::path::PathBuf> {
            for e in std::fs::read_dir(dir).ok()?.flatten() {
                let p = e.path();
                if p.is_dir() {
                    if let Some(f) = find(&p) {
                        return Some(f);
                    }
                } else if p.file_name().is_some_and(|n| n == "desktop_ctl.rs") {
                    return Some(p);
                }
            }
            None
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let file = ["src", "../namios"].iter().find_map(|d| find(&root.join(d))).expect("nami desktop's desktop_ctl.rs, in the repo");
        let text = std::fs::read_to_string(&file).unwrap();
        let list = text.split("pub const PAGES: &[&str] = &[").nth(1).and_then(|t| t.split("];").next()).expect("its PAGES");
        list.split('"').skip(1).step_by(2).map(str::to_string).collect()
    }

    #[test]
    fn every_page_the_desktop_asks_for_opens() {
        use crate::shell::app_page;
        let names = desktop_pages();
        assert!(names.len() > 20, "{names:?}");
        for name in names {
            assert!(app_page(&name, false).is_some() || Namios::page_named(&name).is_some(), "Settings has no page for `nami desktop settings {name}`");
        }
        // In package-manager mode, "apps" is Discover.
        for (name, everyone) in [("apps", false), ("installed", false), ("everyones-apps", true), ("system-apps", true), ("everyone", true), ("system", true)] {
            let page = app_page(name, false);
            assert!(matches!(page, Some(Page::Apps)) == everyone && matches!(page, Some(Page::Installed | Page::Apps)), "{name}");
        }
        assert!(matches!(app_page("apps", true), Some(Page::Discover)));
        for name in ["apps", "discover", "updates", "history", "installed", "setup", "projects", "sync", "requests", "everyones-apps"] {
            assert!(app_page(name, false).is_some() && Namios::page_named(name).is_none(), "{name}");
        }
    }

    /// Page id, lower-cased category, or `|HEADING`.
    fn ids(lines: Vec<Line>) -> Vec<String> {
        lines
            .iter()
            .map(|l| match l {
                Line::Heading(h) => format!("|{h}"),
                Line::To(id, ..) => id.to_string(),
                Line::Spacer => "-".into(),
                Line::Os(OsLine::Install) => "install".into(),
                Line::Os(OsLine::Part(p)) => format!("{p:?}").to_lowercase(),
                Line::Os(OsLine::Component(_, name)) => name.to_string(),
            })
            .collect()
    }

    #[test]
    fn the_sidebar_on_namios() {
        let os = Side { have_nami: true, namios: true, desktop: true, ..Default::default() };
        let side = |s: Side| ids(Namios::sidebar(s).expect("namiOS's sidebar"));
        assert_eq!(
            side(os),
            [
                "|Devices", "network", "bluetooth", "phone", "displays", "sound", "power", "keyboard", "printers", "|Desktop", "appearance", "notifications", "dock", "menubar", "components", "accessibility", "|You", "apps", "your-setup", "projects", "sync", "|This Computer", "computer", "people", "accounts", "privacy",
            ]
        );
        assert_eq!(side(os).iter().filter(|l| !l.starts_with('|')).count(), 22);
        assert_eq!(side(Side { desktop: false, ..os }), ["|You", "apps", "your-setup", "projects", "sync", "|This Computer", "computer", "people"]);
        let more = side(Side { from_stick: true, requests: true, ..os });
        assert_eq!(&more[..3], ["install", "|Devices", "network"]);
        assert_eq!(more[more.iter().rposition(|l| l == "|This Computer").unwrap() + 1], "requests");
        let mut seen = std::collections::HashSet::new();
        assert!(more.iter().filter(|l| !l.starts_with('|')).all(|l| seen.insert(l.clone())), "a line twice: {more:?}");
        let plain = Side { have_nami: true, store: true, ..Default::default() };
        assert!(Namios::sidebar(plain).is_none());
        assert_eq!(side(Side { from_stick: true, ..plain }), ["install", "apps", "your-setup", "projects", "history", "sync", "-", "report"]);
    }
}
