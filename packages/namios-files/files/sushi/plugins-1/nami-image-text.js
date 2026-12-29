// Sushi 51 plugin (plugin-api-1): text in a picture is selected with the pointer and copied.
// Sushi's own image viewer, with the words `nami-desktop read-text` finds in it. It shows the
// picture first; without words it's Sushi's viewer unchanged.

import Adw from 'gi://Adw';
import Gdk from 'gi://Gdk';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Graphene from 'gi://Graphene';
import Gtk from 'gi://Gtk';

import * as Image from 'resource:///org/gnome/NautilusPreviewer/js/viewers/image.js';
import {Renderer} from 'resource:///org/gnome/NautilusPreviewer/plugin-api-1.js';

const READER = '/run/current-system/sw/bin/nami-desktop';
// Larger pictures aren't read (four bytes a pixel go through a pipe).
const MOST = 80_000_000;

function read(texture, cancellable) {
    return new Promise((resolve, reject) => {
        const downloader = Gdk.TextureDownloader.new(texture);
        downloader.set_format(Gdk.MemoryFormat.R8G8B8A8);
        const [pixels, stride] = downloader.download_bytes();
        const size = [texture.get_width(), texture.get_height(), stride].map(String);
        const process = Gio.Subprocess.new([READER, 'read-text', ...size],
            Gio.SubprocessFlags.STDIN_PIPE | Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_SILENCE);
        cancellable.connect(() => process.force_exit());
        process.communicate_async(pixels, cancellable, (_, result) => {
            try {
                const [, out] = process.communicate_finish(result);
                resolve(process.get_successful() ? JSON.parse(new TextDecoder().decode(out.get_data())) : []);
            } catch (e) {
                reject(e);
            }
        });
    });
}

export const Klass = class NamiImage extends Image.Klass {
    static {
        GObject.registerClass({Implements: [Renderer]}, this);
    }

    // Registering it again gives it the interface's own of these, the largest size for one.
    get resizePolicy() {
        return super.resizePolicy;
    }

    get topBarStyle() {
        return super.topBarStyle;
    }

    // Sushi's constructor calls _loadFile, before fields of ours would exist.
    async _loadFile(file) {
        await super._loadFile(file);
        const texture = this._texture;
        if (this.cancellable.is_cancelled() || !texture || texture.get_width() * texture.get_height() > MOST)
            return;
        let words = [];
        try {
            words = await read(texture, this.cancellable);
        } catch (e) {
            if (!this.cancellable.is_cancelled())
                console.warn(`namiOS: text in a picture: ${e}`);
        }
        // Another frame by now: it moves.
        if (!words.length || this.cancellable.is_cancelled() || this._texture !== texture)
            return;
        this._words = words;
        this._from = this._to = -1;
        this._listen();
    }

    _handleClick(clicks) {
        if (!this._words || this._over === undefined || this._over < 0)
            super._handleClick(clicks);
    }

    _listen() {
        const motion = new Gtk.EventControllerMotion();
        motion.connect('motion', (_, x, y) => {
            this._over = this._at(...this._inPicture(x, y));
            this.set_cursor_from_name(this._over >= 0 || this._dragging ? 'text' : null);
        });
        motion.connect('leave', () => {
            this._over = -1;
        });
        this.add_controller(motion);

        // Capture: before Sushi's own double-click (full screen).
        const click = new Gtk.GestureClick({propagation_phase: Gtk.PropagationPhase.CAPTURE});
        click.connect('pressed', (_, clicks, x, y) => {
            this._over = this._at(...this._inPicture(x, y));
            if (this._over < 0)
                this._select(-1, -1);
            else if (clicks === 2)
                this._select(this._over, this._over);
            else if (clicks === 3)
                this._select(...this._line(this._over));
        });
        this.add_controller(click);

        const drag = new Gtk.GestureDrag();
        let start = [0, 0];
        drag.connect('drag-begin', (gesture, x, y) => {
            start = [x, y];
            this._first = this._at(...this._inPicture(x, y));
            if (this._first < 0)
                gesture.set_state(Gtk.EventSequenceState.DENIED);
        });
        drag.connect('drag-update', (gesture, dx, dy) => {
            if (!this._dragging && Math.hypot(dx, dy) < 4)
                return;
            this._dragging = true;
            gesture.set_state(Gtk.EventSequenceState.CLAIMED);
            this._select(this._first, this._nearest(...this._inPicture(start[0] + dx, start[1] + dy)));
        });
        drag.connect('drag-end', () => {
            this._dragging = false;
        });
        this.add_controller(drag);

        const keys = new Gtk.ShortcutController({scope: Gtk.ShortcutScope.GLOBAL});
        const on = (key, does) => keys.add_shortcut(Gtk.Shortcut.new(
            Gtk.ShortcutTrigger.parse_string(key), Gtk.CallbackAction.new(does)));
        on('<Control>c|<Super>c|<Control>Insert', () => this._copy());
        on('<Control>a|<Super>a', () => {
            this._select(0, this._words.length - 1);
            return true;
        });
        this.add_controller(keys);
    }

    _select(from, to) {
        if (from === this._from && to === this._to)
            return;
        [this._from, this._to] = [from, to];
        this.queue_draw();
    }

    _copy() {
        if (this._from < 0)
            return false;
        const [a, b] = [Math.min(this._from, this._to), Math.max(this._from, this._to)];
        const text = this._words.slice(a, b + 1).map((w, i) => w.text + (a + i < b ? w.after : '')).join('');
        this.get_clipboard().set_content(Gdk.ContentProvider.new_for_value(text));
        return true;
    }

    // Scale and corner of the picture in the widget: Gtk.ContentFit.SCALE_DOWN.
    _place() {
        const [w, h] = [this._texture.get_width(), this._texture.get_height()];
        const scale = Math.min(this.get_width() / w, this.get_height() / h, 1);
        return [scale, (this.get_width() - w * scale) / 2, (this.get_height() - h * scale) / 2];
    }

    _inPicture(x, y) {
        const [scale, left, top] = this._place();
        return [(x - left) / scale, (y - top) / scale];
    }

    // As ocr_words.rs has them.
    _away(w, x, y) {
        return [Math.max(w.x - x, x - w.x - w.w, 0), Math.max(w.y - y, y - w.y - w.h, 0)];
    }

    _at(x, y) {
        return this._words.findIndex(w => {
            const [dx, dy] = this._away(w, x, y);
            return dx <= 0.25 * w.h && dy <= 0.3 * w.h;
        });
    }

    _nearest(x, y) {
        const far = this._words.map(w => {
            const [dx, dy] = this._away(w, x, y);
            return dx + 4 * dy;
        });
        return far.indexOf(Math.min(...far));
    }

    _line(i) {
        const ends = w => w.after.startsWith('\n');
        let [from, to] = [i, i];
        while (from > 0 && !ends(this._words[from - 1]))
            from--;
        while (to < this._words.length - 1 && !ends(this._words[to]))
            to++;
        return [from, to];
    }

    vfunc_snapshot(snapshot) {
        super.vfunc_snapshot(snapshot);
        if (!this._words || this._from < 0)
            return;
        const [scale, left, top] = this._place();
        const colour = Adw.StyleManager.get_default().get_accent_color_rgba();
        colour.alpha = 0.42;
        const [a, b] = [Math.min(this._from, this._to), Math.max(this._from, this._to)];
        for (let i = a; i <= b; i++) {
            const w = this._words[i];
            const next = this._words[i + 1];
            // To the next word on its line, without a gap.
            const right = i < b && !w.after.startsWith('\n') && next.x > w.x ? next.x : w.x + w.w;
            const pad = 0.12 * w.h;
            snapshot.append_color(colour, new Graphene.Rect().init(
                left + w.x * scale, top + (w.y - pad) * scale, (right - w.x) * scale, (w.h + 2 * pad) * scale));
        }
    }
};

// No reader, no change: Sushi keeps its own viewer.
export const contentTypes = GLib.file_test(READER, GLib.FileTest.IS_EXECUTABLE) ? Image.contentTypes : [];
