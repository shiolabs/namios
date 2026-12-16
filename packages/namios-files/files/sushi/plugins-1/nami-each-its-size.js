// Sushi 51 plugin: resize per file. niri keeps a floating window's size whatever GTK asks,
// so niri is asked directly. Failures leave Sushi unchanged.

import GLib from 'gi://GLib';

function niri(args) {
    try {
        const [ok, out] = GLib.spawn_sync(null, ['niri', 'msg', ...args], null, GLib.SpawnFlags.SEARCH_PATH, null);
        return ok ? new TextDecoder().decode(out) : '';
    } catch {
        return '';
    }
}

function eachItsSize(MainWindow) {
    const own = MainWindow.prototype._resizeWindow;
    if (typeof own !== 'function')
        return;
    MainWindow.prototype._resizeWindow = function () {
        own.call(this);
        const [, nat] = this.get_preferred_size();
        if (!this.get_mapped() || nat.width <= 0 || nat.height <= 0)
            return;
        let ours;
        try {
            ours = JSON.parse(niri(['-j', 'windows']) || '[]').find(w => w.app_id === 'org.gnome.NautilusPreviewer');
        } catch {
            return;
        }
        if (!ours?.layout)
            return;
        const [w, h] = ours.layout.window_size ?? [0, 0];
        if (Math.abs(w - nat.width) <= 4 && Math.abs(h - nat.height) <= 4)
            return;
        const id = String(ours.id);
        niri(['action', 'set-window-width', '--id', id, String(nat.width)]);
        niri(['action', 'set-window-height', '--id', id, String(nat.height)]);
        // Centre after the resize lands.
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 160, () => {
            niri(['action', 'center-window', '--id', id]);
            return GLib.SOURCE_REMOVE;
        });
    };
}

// mainWindow.js waits on the plugins, so import it once loading is done.
if (GLib.getenv('NIRI_SOCKET')) {
    GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
        import('resource:///org/gnome/NautilusPreviewer/js/core/mainWindow.js')
            .then(m => eachItsSize(m.MainWindow))
            .catch(e => console.warn(`namiOS: each file at its size: ${e}`));
        return GLib.SOURCE_REMOVE;
    });
}
