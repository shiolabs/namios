// Sushi 51 plugin: a Gtk.MediaFile on playbin with plain textures, no GL. GTK's GStreamer
// media file shares the window's GL context, which is lost after playback
// (gdk_gl_context_make_current() fails) and the window stops drawing and taking keys.

import Gdk from 'gi://Gdk';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Gtk from 'gi://Gtk';

let Gst, GstApp;
try {
    Gst = (await import('gi://Gst?version=1.0')).default;
    GstApp = (await import('gi://GstApp?version=1.0')).default;
    Gst.init(null);
} catch {
    Gst = null;
}

const PICTURES = 'videoconvert ! videoscale ! video/x-raw,format=RGBA,pixel-aspect-ratio=1/1 ! ' +
    'appsink name=pictures sync=true max-buffers=2 drop=true enable-last-sample=false';
// Faster than 60 fps.
const TICK = 12;
// GStreamer's time is in nanoseconds, GTK's in microseconds.
const NS = 1000;

const NamiMediaFile = Gst === null ? null : class NamiMediaFile extends Gtk.MediaFile {
    static {
        GObject.registerClass({Implements: [Gdk.Paintable]}, this);
    }

    _play = null;
    _pictures = null;
    _watch = 0;
    _tick = 0;
    _texture = null;
    _prepared = false;
    _seeking = false;

    vfunc_open() {
        this.#teardown();
        const file = this.get_file();
        if (!file) {
            this.gerror(new GLib.Error(Gst.resource_error_quark(), Gst.ResourceError.NOT_FOUND, 'Only files can be played here'));
            return;
        }
        try {
            this._play = Gst.ElementFactory.make('playbin', null);
            const sink = Gst.parse_bin_from_description(PICTURES, true);
            this._pictures = sink.get_by_name('pictures');
            this._play.video_sink = sink;
            this._play.uri = file.get_uri();
            this._play.volume = this.get_volume();
            this._play.mute = this.get_muted();
        } catch (e) {
            this._play = null;
            this.gerror(e);
            return;
        }
        const bus = this._play.get_bus();
        this._watch = bus.add_watch(GLib.PRIORITY_DEFAULT, (_bus, message) => this.#message(message));
        this._play.set_state(Gst.State.PAUSED);
    }

    vfunc_close() {
        this.#teardown();
        if (this._prepared) {
            this._prepared = false;
            this.stream_unprepared();
        }
    }

    vfunc_play() {
        if (!this._play)
            return false;
        this._play.set_state(Gst.State.PLAYING);
        this.#ticking(true);
        return true;
    }

    vfunc_pause() {
        this._play?.set_state(Gst.State.PAUSED);
        this.#ticking(false);
    }

    vfunc_seek(timestamp) {
        if (!this._play?.seek_simple(Gst.Format.TIME, Gst.SeekFlags.FLUSH | Gst.SeekFlags.ACCURATE, timestamp * NS)) {
            this.seek_failed();
            return;
        }
        this._seeking = true;
    }

    vfunc_update_audio(muted, volume) {
        if (!this._play)
            return;
        this._play.mute = muted;
        this._play.volume = volume;
    }

    vfunc_snapshot(snapshot, width, height) {
        this._texture?.snapshot(snapshot, width, height);
    }

    vfunc_get_intrinsic_width() {
        return this._texture?.get_width() ?? 0;
    }

    vfunc_get_intrinsic_height() {
        return this._texture?.get_height() ?? 0;
    }

    // No vfunc_get_intrinsic_aspect_ratio: a double returned from GJS arrives as nothing.

    vfunc_get_current_image() {
        return this._texture ?? Gdk.Paintable.new_empty(0, 0);
    }

    #teardown() {
        this.#ticking(false);
        if (this._watch) {
            GLib.source_remove(this._watch);
            this._watch = 0;
        }
        this._play?.set_state(Gst.State.NULL);
        this._play = null;
        this._pictures = null;
    }

    #ticking(on) {
        if (on && !this._tick) {
            this._tick = GLib.timeout_add(GLib.PRIORITY_DEFAULT, TICK, () => {
                this.#picture(false);
                this.#position();
                return GLib.SOURCE_CONTINUE;
            });
        } else if (!on && this._tick) {
            GLib.source_remove(this._tick);
            this._tick = 0;
        }
    }

    #position() {
        if (!this._prepared)
            return;
        const [ok, at] = this._play?.query_position(Gst.Format.TIME) ?? [false, 0];
        if (ok && at >= 0)
            this.update(Math.floor(at / NS));
    }

    #picture(paused) {
        if (!this._pictures)
            return;
        let sample = null;
        for (let next; (next = paused ? this._pictures.try_pull_preroll(0) : this._pictures.try_pull_sample(0));) {
            sample = next;
            if (paused)
                break;
        }
        if (!sample)
            return;
        const s = sample.get_caps()?.get_structure(0);
        const [, width] = s?.get_int('width') ?? [false, 0];
        const [, height] = s?.get_int('height') ?? [false, 0];
        const buffer = sample.get_buffer();
        if (!width || !height || !buffer)
            return;
        const [mapped, info] = buffer.map(Gst.MapFlags.READ);
        if (!mapped)
            return;
        let bytes;
        try {
            bytes = GLib.Bytes.new(info.data);
        } finally {
            buffer.unmap(info);
        }
        const stride = Math.floor(bytes.get_size() / height);
        const size = this._texture ? [this._texture.get_width(), this._texture.get_height()] : [0, 0];
        this._texture = Gdk.MemoryTexture.new(width, height, Gdk.MemoryFormat.R8G8B8A8, bytes, stride);
        if (size[0] !== width || size[1] !== height)
            this.invalidate_size();
        this.invalidate_contents();
    }

    #message(message) {
        switch (message.type) {
        case Gst.MessageType.ASYNC_DONE:
            if (!this._prepared) {
                // First frame before ready: Quick Look sizes its window on ready.
                this.#picture(true);
                this._prepared = true;
                const [hasDuration, duration] = this._play.query_duration(Gst.Format.TIME);
                const query = Gst.Query.new_seeking(Gst.Format.TIME);
                const seekable = this._play.query(query) && query.parse_seeking()[1];
                this.stream_prepared(this._play.n_audio > 0, this._play.n_video > 0, !!seekable,
                    hasDuration && duration > 0 ? Math.floor(duration / NS) : 0);
            }
            if (this._seeking) {
                this._seeking = false;
                this.seek_success();
            }
            // Preroll frame, also after a paused seek.
            if (!this._tick)
                this.#picture(true);
            this.#position();
            break;
        case Gst.MessageType.EOS:
            if (this.get_loop()) {
                this._play.seek_simple(Gst.Format.TIME, Gst.SeekFlags.FLUSH, 0);
            } else {
                this.#ticking(false);
                this.#position();
                this.stream_ended();
            }
            break;
        case Gst.MessageType.ERROR: {
            const [error] = message.parse_error();
            this.#ticking(false);
            this.gerror(error);
            break;
        }
        }
        return GLib.SOURCE_CONTINUE;
    }
};

if (NamiMediaFile) {
    Gtk.MediaFile.new_for_file = file => {
        const stream = new NamiMediaFile();
        stream.set_file(file);
        return stream;
    };
}
