// namiOS styling for Sushi before 51, loaded via GJS_PATH with Sushi's own viewers. Follows the
// desktop's light/dark (Sushi forces dark). Failures leave Sushi unchanged.

const {Gdk, Gio, GLib, Gtk} = imports.gi;

const HERE = (GLib.getenv('GJS_PATH') || '').split(':')
    .find(p => p && GLib.file_test(`${p}/styles`, GLib.FileTest.IS_DIR)) || '';

let _interface = null;
function _settings() {
    if (!_interface) {
        try {
            _interface = new Gio.Settings({ schema_id: 'org.gnome.desktop.interface' });
        } catch (e) {
            _interface = null;
        }
    }
    return _interface;
}

function dark() {
    let s = _settings();
    if (!s)
        return false;
    return s.get_string('color-scheme') === 'prefer-dark' || s.get_string('gtk-theme').endsWith('-dark');
}

function _css(d) {
    const c = d ? {
        ground: '#13161d', text: '#e4e6eb', muted: '#9aa2b2', header: '#191d26', line: '#2a3040',
        soft: '#212634', button: '#45577a', buttonHover: '#52668c', buttonDown: '#2a3650', buttonText: '#ffffff',
        close: '#2a3040', closeHover: '#3a4152', closeText: '#cdd3de',
        osd: 'rgba(25, 29, 38, 0.92)', track: '#2a3040', fill: '#a9bad6',
    } : {
        ground: '#fafafa', text: '#18181b', muted: '#71717a', header: '#ffffff', line: '#e4e4e7',
        soft: '#f4f4f5', button: '#45577a', buttonHover: '#3b4b6a', buttonDown: '#2a3650', buttonText: '#ffffff',
        close: '#eef2f8', closeHover: '#dfe5f0', closeText: '#45577a',
        osd: 'rgba(255, 255, 255, 0.94)', track: '#e4e4e7', fill: '#45577a',
    };
    return `
window, window.background { background-color: ${c.ground}; color: ${c.text}; font-family: "Geist", sans-serif; }
window decoration { border-radius: 12px 12px 0 0; }
headerbar, headerbar:backdrop {
    background: ${c.header}; color: ${c.text}; border: none; border-bottom: 1px solid ${c.line};
    box-shadow: none; min-height: 44px; padding: 0 8px; border-radius: 12px 12px 0 0;
}
headerbar .title { font-family: "Geist", sans-serif; font-weight: 600; font-size: 13px; color: ${c.text}; }
headerbar button.text-button, headerbar button.text-button:backdrop {
    background: ${c.button}; color: ${c.buttonText}; border: none; box-shadow: none; text-shadow: none;
    border-radius: 8px; padding: 2px 12px; min-height: 28px; font-weight: 500; font-size: 12.5px;
    transition: background-color 150ms ease-out;
}
headerbar button.text-button label { color: ${c.buttonText}; }
headerbar button.text-button:hover { background: ${c.buttonHover}; }
headerbar button.text-button:active { background: ${c.buttonDown}; }
headerbar button.titlebutton, headerbar button.titlebutton:backdrop {
    background: ${c.close}; color: ${c.closeText}; border: none; box-shadow: none; border-radius: 9999px;
    min-width: 22px; min-height: 22px; padding: 2px; margin: 0 4px;
    transition: background-color 150ms ease-out;
}
headerbar button.titlebutton:hover { background: ${c.closeHover}; }
headerbar button.titlebutton image { color: ${c.closeText}; }
toolbar.osd, .osd toolbar {
    background-color: ${c.osd}; color: ${c.text}; border: 1px solid ${c.line}; border-radius: 12px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.16);
}
.osd button, toolbar.osd button { background: none; border: none; box-shadow: none; color: ${c.text}; border-radius: 8px; }
.osd button:hover, toolbar.osd button:hover { background: ${c.soft}; }
.osd label, toolbar.osd label { color: ${c.text}; font-feature-settings: "tnum"; }
scale trough { background-color: ${c.track}; border: none; min-height: 4px; border-radius: 4px; }
scale highlight { background-color: ${c.fill}; border: none; border-radius: 4px; }
scale slider { background-color: ${c.header}; border: 1px solid ${c.line}; box-shadow: 0 1px 3px rgba(0, 0, 0, 0.2); }
textview, textview text { font-family: "Geist Mono", monospace; font-size: 11pt; }
scrolledwindow, viewport { background-color: ${c.ground}; }
label { font-family: "Geist", sans-serif; }
`;
}

// Sushi asks for Builder's dark scheme; ours is returned instead.
function _codeColours() {
    if (!HERE)
        return;
    let GtkSource;
    try {
        GtkSource = imports.gi.GtkSource;
    } catch (e) {
        return;
    }
    const proto = GtkSource.StyleSchemeManager.prototype;
    const own = proto.get_scheme;
    let added = false;
    proto.get_scheme = function (id) {
        if (id === 'builder-dark') {
            if (!added) {
                this.prepend_search_path(`${HERE}/styles`);
                added = true;
            }
            let ours = own.call(this, dark() ? 'nami-dark' : 'nami-light');
            if (ours)
                return ours;
        }
        return own.call(this, id);
    };
}

function _niri(args) {
    try {
        let [ok, out] = GLib.spawn_sync(null, ['niri', 'msg', ...args], null, GLib.SpawnFlags.SEARCH_PATH, null);
        return ok ? new TextDecoder().decode(out) : '';
    } catch (e) {
        return '';
    }
}

// niri keeps a floating window's size whatever GTK asks, so niri is asked directly.
function _eachItsSize() {
    if (!GLib.getenv('NIRI_SOCKET'))
        return;
    const MainWindow = imports.ui.mainWindow.MainWindow;
    const own = MainWindow.prototype._resizeWindow;
    MainWindow.prototype._resizeWindow = function () {
        let before = (this._lastWindowSize || [0, 0]).slice();
        own.call(this);
        let after = this._lastWindowSize || [0, 0];
        if (before[0] <= 0 || !this.get_mapped() || (Math.abs(before[0] - after[0]) <= 4 && Math.abs(before[1] - after[1]) <= 4))
            return;
        let ours;
        try {
            ours = JSON.parse(_niri(['-j', 'windows']) || '[]').find(w => w.app_id === pkg.name);
        } catch (e) {
            return;
        }
        if (!ours)
            return;
        let id = String(ours.id);
        _niri(['action', 'set-window-width', '--id', id, String(after[0])]);
        _niri(['action', 'set-window-height', '--id', id, String(after[1])]);
        // Centre after the resize lands.
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 120, () => {
            _niri(['action', 'center-window', '--id', id]);
            return GLib.SOURCE_REMOVE;
        });
    };
}

let _provider = null;
function _apply() {
    let d = dark();
    Gtk.Settings.get_default().gtk_application_prefer_dark_theme = d;
    _provider.load_from_data(new TextEncoder().encode(_css(d)));
}

try {
    _codeColours();
} catch (e) {
    logError(e, 'namiOS: code colours');
}

GLib.idle_add(GLib.PRIORITY_HIGH, () => {
    try {
        _eachItsSize();
    } catch (e) {
        logError(e, 'namiOS: each file at its size');
    }
    try {
        let screen = Gdk.Screen.get_default();
        if (screen) {
            _provider = new Gtk.CssProvider();
            // Above the person's GTK CSS; scoped to this process.
            Gtk.StyleContext.add_provider_for_screen(screen, _provider, Gtk.STYLE_PROVIDER_PRIORITY_USER + 1);
            _apply();
            let s = _settings();
            if (s)
                s.connect('changed', (_s, key) => {
                    if (key === 'color-scheme' || key === 'gtk-theme')
                        _apply();
                });
        }
    } catch (e) {
        logError(e, 'namiOS: the look');
    }
    return GLib.SOURCE_REMOVE;
});
