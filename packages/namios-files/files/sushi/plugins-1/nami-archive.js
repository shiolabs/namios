// Sushi 51 plugin (plugin-api-1): lists an archive's contents with tar or unzip, unpacking
// nothing. 7z and rar are left to Sushi.

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Gtk from 'gi://Gtk';
import Pango from 'gi://Pango';

import {Renderer} from 'resource:///org/gnome/NautilusPreviewer/plugin-api-1.js';

// Rows beyond this are counted, not listed.
const MOST = 2000;

function program(name) {
    return GLib.find_program_in_path(name) ??
        (GLib.file_test(`/run/current-system/sw/bin/${name}`, GLib.FileTest.IS_EXECUTABLE) ? `/run/current-system/sw/bin/${name}` : null);
}

const TAR = program('tar');
const UNZIP = program('unzip');

// tar handles these if the compressor is installed.
const TARS = [
    ['application/x-tar', null],
    ['application/x-compressed-tar', 'gzip'],
    ['application/x-xz-compressed-tar', 'xz'],
    ['application/x-zstd-compressed-tar', 'zstd'],
    ['application/x-bzip2-compressed-tar', 'bzip2'],
    ['application/x-bzip-compressed-tar', 'bzip2'],
    ['application/x-lzma-compressed-tar', 'xz'],
];
const ZIPS = ['application/zip', 'application/x-zip-compressed', 'application/java-archive'];

/** `tar -tvf`'s lines: `-rw-r--r-- ada/users  1234 2026-12-05 10:00 path` (a link: `path -> to`). */
export function parseTar(text) {
    const entries = [];
    for (const line of text.split('\n')) {
        const m = line.match(/^(\S)\S*\s+\S+\s+(\d+)\s+\S+\s+\S+\s+(.+)$/);
        if (!m)
            continue;
        let path = m[3];
        if (m[1] === 'l' || m[1] === 'h')
            path = path.replace(/ (->|link to) .*$/, '');
        entries.push({path: path.replace(/\/$/, ''), size: Number(m[2]), folder: m[1] === 'd'});
    }
    return entries;
}

/** `unzip -l`'s lines, between its two rules: `     1234  2026-12-05 10:00   path`. */
export function parseZip(text) {
    const entries = [];
    let inside = false;
    for (const line of text.split('\n')) {
        if (/^\s*-{4,}/.test(line)) {
            if (inside)
                break;
            inside = true;
            continue;
        }
        if (!inside)
            continue;
        const m = line.match(/^\s*(\d+)\s+\S+\s+\S+\s+(.+)$/);
        if (m)
            entries.push({path: m[2].replace(/\/$/, ''), size: Number(m[1]), folder: m[2].endsWith('/')});
    }
    return entries;
}

/** Zips needn't list their folders. */
export function withFolders(entries) {
    const known = new Set(entries.filter(e => e.folder).map(e => e.path));
    const added = [];
    for (const e of entries) {
        const parts = e.path.split('/');
        for (let i = 1; i < parts.length; i++) {
            const folder = parts.slice(0, i).join('/');
            if (!known.has(folder)) {
                known.add(folder);
                added.push({path: folder, size: 0, folder: true});
            }
        }
    }
    return [...entries, ...added];
}

export function summary(entries) {
    const files = entries.filter(e => !e.folder);
    return {files: files.length, folders: entries.length - files.length, size: files.reduce((a, e) => a + e.size, 0)};
}

function command(file, type) {
    const path = file.get_path();
    if (!path)
        return null;
    if (ZIPS.includes(type))
        return UNZIP ? [[UNZIP, '-l', path], parseZip] : null;
    return TAR ? [[TAR, '-tvf', path], parseTar] : null;
}

function plural(n, one, many) {
    return `${n} ${n === 1 ? one : many}`;
}

export const Klass = class NamiArchiveRenderer extends Adw.Bin {
    static {
        GObject.registerClass({Implements: [Renderer]}, this);
    }

    constructor(file, fileInfo, constructProperties = {}) {
        super(constructProperties);
        const run = command(file, fileInfo.get_content_type());
        if (!run) {
            this.markFailed(new GLib.Error(Gio.IOErrorEnum, Gio.IOErrorEnum.NOT_SUPPORTED, 'Only archives on this computer can be looked into'));
            return;
        }
        const [argv, parse] = run;
        let proc;
        try {
            proc = Gio.Subprocess.new(argv, Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_SILENCE);
        } catch (e) {
            this.markFailed(e);
            return;
        }
        this.cancellable.connect(() => proc.force_exit());
        proc.communicate_utf8_async(null, this.cancellable, (p, res) => {
            try {
                const [, out] = p.communicate_utf8_finish(res);
                const entries = withFolders(parse(out ?? ''));
                if (!entries.length && !p.get_successful())
                    throw new GLib.Error(Gio.IOErrorEnum, Gio.IOErrorEnum.FAILED, 'The archive couldn’t be read');
                this.#show(file, fileInfo, entries);
                this.markReady();
            } catch (e) {
                this.markFailed(e);
            }
        });
    }

    #show(file, fileInfo, entries) {
        const box = new Gtk.Box({orientation: Gtk.Orientation.VERTICAL});
        const head = new Gtk.Box({orientation: Gtk.Orientation.VERTICAL, spacing: 2, margin_top: 14, margin_bottom: 10, margin_start: 18, margin_end: 18});
        const name = new Gtk.Label({label: fileInfo.get_display_name(), xalign: 0, ellipsize: Pango.EllipsizeMode.END});
        name.add_css_class('heading');
        const all = summary(entries);
        const what = [plural(all.files, 'file', 'files')];
        if (all.folders)
            what.push(plural(all.folders, 'folder', 'folders'));
        const sizes = `${GLib.format_size(all.size)} unpacked, ${GLib.format_size(fileInfo.get_size())} packed`;
        const line = new Gtk.Label({label: `${what.join(', ')} · ${sizes}`, xalign: 0, ellipsize: Pango.EllipsizeMode.END});
        line.add_css_class('dimmed');
        head.append(name);
        head.append(line);
        box.append(head);
        box.append(new Gtk.Separator());

        const list = new Gtk.ListBox({selection_mode: Gtk.SelectionMode.NONE});
        list.add_css_class('nami-archive');
        const shown = entries.slice().sort((a, b) => a.path.localeCompare(b.path)).slice(0, MOST);
        for (const e of shown) {
            const row = new Gtk.Box({spacing: 8, margin_top: 3, margin_bottom: 3, margin_start: 18, margin_end: 18});
            const depth = e.path.split('/').length - 1;
            const icon = e.folder
                ? Gio.ThemedIcon.new('folder')
                : Gio.content_type_get_icon(Gio.content_type_guess(e.path, null)[0]);
            row.append(new Gtk.Image({gicon: icon, pixel_size: 16, margin_start: Math.min(depth, 8) * 16}));
            row.append(new Gtk.Label({label: GLib.path_get_basename(e.path), xalign: 0, hexpand: true, ellipsize: Pango.EllipsizeMode.MIDDLE}));
            if (!e.folder) {
                const size = new Gtk.Label({label: GLib.format_size(e.size), xalign: 1});
                size.add_css_class('dimmed');
                size.add_css_class('numeric');
                row.append(size);
            }
            list.append(new Gtk.ListBoxRow({child: row, activatable: false, focusable: false}));
        }
        if (entries.length > shown.length) {
            const more = new Gtk.Label({label: `and ${entries.length - shown.length} more`, xalign: 0, margin_top: 6, margin_bottom: 10, margin_start: 18});
            more.add_css_class('dimmed');
            list.append(new Gtk.ListBoxRow({child: more, activatable: false, focusable: false}));
        }
        // Not focusable, so arrow keys go to the next file.
        const scrolled = new Gtk.ScrolledWindow({child: list, vexpand: true, hscrollbar_policy: Gtk.PolicyType.NEVER, focusable: false});
        box.append(scrolled);
        this.set_child(box);
    }

    get topBarStyle() {
        return Adw.ToolbarStyle.RAISED_BORDER;
    }
};

export const contentTypes = [
    ...(TAR ? TARS.filter(([, needs]) => !needs || program(needs)).map(([type]) => type) : []),
    ...(UNZIP ? ZIPS : []),
];
