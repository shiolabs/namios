// Sushi 51 plugin: Quick Look's title bar. "Open with <app>" in words in place of an icon, the
// full screen button in grey, and no button focused until Tab is pressed. Failures leave Sushi
// unchanged.

import Gdk from 'gi://Gdk';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk';

const CSS = `
.nami-open { min-height: 26px; padding: 0 12px; margin: 0 4px; border-radius: 8px; font-size: 13px; font-weight: 500; }
.nami-full { min-height: 26px; min-width: 26px; padding: 0; border-radius: 8px; color: alpha(currentColor, 0.62); }
.nami-full:hover { color: currentColor; }
`;

function find(widget, wanted) {
    for (let w = widget.get_first_child(); w; w = w.get_next_sibling()) {
        const found = wanted(w) ? w : find(w, wanted);
        if (found)
            return found;
    }
    return null;
}

// The app that opens it, as Sushi's launcher picks it.
function appFor(file, then) {
    file?.query_info_async('standard::content-type', Gio.FileQueryInfoFlags.NONE, GLib.PRIORITY_DEFAULT, null, (f, res) => {
        let app = null;
        try {
            const type = f.query_info_finish(res).get_content_type();
            if (type !== 'inode/directory')
                app = Gio.AppInfo.get_default_for_type(type, false);
        } catch { /* gone, or not to be read: Open alone */ }
        then(app?.get_name() ?? null);
    });
}

function dress(window) {
    const open = find(window._titlebar, w => w instanceof Gtk.Button && w.action_name === 'win.open-file');
    const full = window._fullscreen_button;
    if (!open || !full)
        return;
    full.add_css_class('nami-full');
    open.add_css_class('nami-open');
    const say = name => {
        open.set_label(name ? `Open with ${name}` : 'Open');
        // The title keeps its place in a narrow window.
        const label = open.get_child();
        if (label instanceof Gtk.Label) {
            label.set_ellipsize(3);
            label.set_max_width_chars(28);
        }
        open.set_tooltip_text(null);
    };
    say(null);
    const follow = () => {
        const file = window.file;
        appFor(file, name => window.file === file && say(name));
    };
    window.connect('notify::file', follow);
    follow();
    window.connect('map', () => GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
        const at = window.get_focus();
        if (at === full || at === open)
            window.set_focus(null);
        return GLib.SOURCE_REMOVE;
    }));
}

GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
    const display = Gdk.Display.get_default();
    if (display) {
        const css = new Gtk.CssProvider();
        css.load_from_string(CSS);
        Gtk.StyleContext.add_provider_for_display(display, css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    // mainWindow.js waits on the plugins, so import it once loading is done.
    import('resource:///org/gnome/NautilusPreviewer/js/core/mainWindow.js').then(({MainWindow}) => {
        const own = MainWindow.prototype.presentWhenReady;
        const dressed = new WeakSet();
        MainWindow.prototype.presentWhenReady = function () {
            if (!dressed.has(this)) {
                dressed.add(this);
                try {
                    dress(this);
                } catch (e) {
                    console.warn(`namiOS: Quick Look's title bar: ${e}`);
                }
            }
            return own.call(this);
        };
    }).catch(e => console.warn(`namiOS: Quick Look's title bar: ${e}`));
    return GLib.SOURCE_REMOVE;
});
