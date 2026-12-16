// Sushi 51 plugin: namiOS code colours and font. Sushi asks for Adwaita's schemes and gets ours.
// Failures leave Sushi unchanged.

import Gdk from 'gi://Gdk';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk';

const STYLES = '/run/current-system/sw/share/nami-sushi/styles';

async function codeColours() {
    if (!GLib.file_test(STYLES, GLib.FileTest.IS_DIR))
        return;
    const GtkSource = (await import('gi://GtkSource?version=5')).default;
    const proto = GtkSource.StyleSchemeManager.prototype;
    const own = proto.get_scheme;
    const added = new WeakSet();
    proto.get_scheme = function (id) {
        const ours = {'Adwaita': 'nami-light', 'Adwaita-dark': 'nami-dark'}[id];
        if (ours) {
            if (!added.has(this)) {
                this.prepend_search_path(STYLES);
                added.add(this);
            }
            const scheme = own.call(this, ours);
            if (scheme)
                return scheme;
        }
        return own.call(this, id);
    };
}

function codeFont() {
    const display = Gdk.Display.get_default();
    if (!display)
        return;
    const css = new Gtk.CssProvider();
    css.load_from_string('textview.monospace, textview.monospace text { font-family: "Geist Mono", monospace; font-size: 10.5pt; }');
    Gtk.StyleContext.add_provider_for_display(display, css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION);
}

codeColours().catch(e => console.warn(`namiOS: code colours: ${e}`));
// Plugins load before Sushi has a display.
GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
    try {
        codeFont();
    } catch (e) {
        console.warn(`namiOS: code font: ${e}`);
    }
    return GLib.SOURCE_REMOVE;
});
