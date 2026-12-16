// Sushi 51 plugin (plugin-api-1): renders Markdown. Linked into ~/.local/share/sushi/plugins-1
// by nami-quick-look.service.

import Adw from 'gi://Adw';
import Gdk from 'gi://Gdk';
import Gio from 'gi://Gio';
import GObject from 'gi://GObject';

import {Renderer} from 'resource:///org/gnome/NautilusPreviewer/plugin-api-1.js';

let WebKit;
try {
    WebKit = (await import('gi://WebKit?version=6.0')).default;
} catch {
    /* none: Sushi's text viewer shows it */
}

// Longer files show their start only.
const MOST = 512 * 1024;

function escape(text) {
    return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

// Inline marks.
function inline(text) {
    let codes = [];
    text = text.replace(/`([^`]+)`/g, (_m, c) => {
        codes.push(`<code>${escape(c)}</code>`);
        return `\u0000${codes.length - 1}\u0000`;
    });
    text = escape(text);
    text = text.replace(/!\[([^\]]*)\]\(([^)\s]+)(?:\s+&quot;[^&]*&quot;)?\)/g, '<img alt="$1" src="$2">');
    text = text.replace(/\[([^\]]+)\]\(([^)\s]+)(?:\s+&quot;[^&]*&quot;)?\)/g, '<a href="$2">$1</a>');
    text = text.replace(/&lt;(https?:\/\/[^\s&]+)&gt;/g, '<a href="$1">$1</a>');
    text = text.replace(/\*\*([^*]+)\*\*|__([^_]+)__/g, (_m, a, b) => `<strong>${a || b}</strong>`);
    text = text.replace(/(^|[^*\w])\*([^*\s][^*]*)\*/g, '$1<em>$2</em>');
    text = text.replace(/(^|[^_\w])_([^_\s][^_]*)_(?!\w)/g, '$1<em>$2</em>');
    text = text.replace(/~~([^~]+)~~/g, '<del>$1</del>');
    return text.replace(/\u0000(\d+)\u0000/g, (_m, n) => codes[Number(n)]);
}

function cells(line) {
    return line.trim().replace(/^\||\|$/g, '').split('|').map(c => c.trim());
}

// A CommonMark subset, line by line.
function toHtml(source) {
    let lines = source.replace(/\r\n?/g, '\n').split('\n');
    let out = [];
    let para = [];
    let lists = [];
    const flush = () => {
        if (para.length) {
            out.push(`<p>${inline(para.join(' '))}</p>`);
            para = [];
        }
    };
    const closeLists = (depth = 0) => {
        while (lists.length > depth)
            out.push(`</li></${lists.pop().tag}>`);
    };
    for (let i = 0; i < lines.length; i++) {
        let line = lines[i];
        let fence = line.match(/^\s*(```|~~~)\s*([\w+-]*)/);
        if (fence) {
            flush();
            closeLists();
            let code = [];
            while (++i < lines.length && !lines[i].trim().startsWith(fence[1]))
                code.push(lines[i]);
            out.push(`<pre><code>${escape(code.join('\n'))}</code></pre>`);
            continue;
        }
        if (!line.trim()) {
            flush();
            continue;
        }
        let heading = line.match(/^(#{1,6})\s+(.*?)\s*#*\s*$/);
        if (heading) {
            flush();
            closeLists();
            out.push(`<h${heading[1].length}>${inline(heading[2])}</h${heading[1].length}>`);
            continue;
        }
        if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) {
            flush();
            closeLists();
            out.push('<hr>');
            continue;
        }
        if (/^\s*>/.test(line)) {
            flush();
            closeLists();
            let quoted = [];
            for (; i < lines.length && /^\s*>/.test(lines[i]); i++)
                quoted.push(lines[i].replace(/^\s*>\s?/, ''));
            i--;
            out.push(`<blockquote>${toHtml(quoted.join('\n'))}</blockquote>`);
            continue;
        }
        if (line.includes('|') && i + 1 < lines.length && /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(lines[i + 1])) {
            flush();
            closeLists();
            let head = cells(line);
            i += 2;
            let rows = [];
            for (; i < lines.length && lines[i].includes('|') && lines[i].trim(); i++)
                rows.push(cells(lines[i]));
            i--;
            out.push(`<table><thead><tr>${head.map(c => `<th>${inline(c)}</th>`).join('')}</tr></thead><tbody>${
                rows.map(r => `<tr>${r.map(c => `<td>${inline(c)}</td>`).join('')}</tr>`).join('')}</tbody></table>`);
            continue;
        }
        let item = line.match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/);
        if (item) {
            flush();
            let depth = Math.floor(item[1].replace(/\t/g, '    ').length / 2) + 1;
            let tag = /\d/.test(item[2]) ? 'ol' : 'ul';
            if (depth > lists.length + 1)
                depth = lists.length + 1;
            if (lists.length >= depth) {
                closeLists(depth);
                if (lists.length === depth && lists[depth - 1].tag !== tag) {
                    closeLists(depth - 1);
                }
            }
            let text = item[3];
            let task = text.match(/^\[([ xX])\]\s+(.*)$/);
            if (task)
                text = `<input type="checkbox" disabled${task[1] !== ' ' ? ' checked' : ''}> ${inline(task[2])}`;
            else
                text = inline(text);
            if (lists.length === depth)
                out.push(`</li><li>${text}`);
            else {
                lists.push({ tag });
                out.push(`<${tag}><li>${text}`);
            }
            continue;
        }
        if (lists.length && /^\s+\S/.test(line)) {
            out.push(` ${inline(line.trim())}`);
            continue;
        }
        closeLists();
        para.push(line.trim());
    }
    flush();
    closeLists();
    return out.join('\n');
}

function page(body, dark) {
    const c = dark ? {
        ground: '#13161d', text: '#e4e6eb', muted: '#9aa2b2', line: '#2a3040', soft: '#212634', link: '#a9bad6', head: '#c2cfe4',
    } : {
        ground: '#ffffff', text: '#18181b', muted: '#71717a', line: '#e4e4e7', soft: '#f4f4f5', link: '#45577a', head: '#2a3650',
    };
    // No network loads, so previewing a file can't be tracked.
    return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src file: data:; style-src 'unsafe-inline'; font-src file:"><style>
html { background: ${c.ground}; color-scheme: ${dark ? 'dark' : 'light'}; }
body { margin: 0 auto; max-width: 720px; padding: 28px 36px 48px; font: 15px/1.6 "Geist", sans-serif; color: ${c.text}; }
h1, h2, h3, h4, h5, h6 { color: ${c.head}; line-height: 1.25; margin: 1.4em 0 0.5em; font-weight: 600; }
h1 { font-size: 1.9em; margin-top: 0.4em; } h2 { font-size: 1.45em; } h3 { font-size: 1.2em; } h4, h5, h6 { font-size: 1em; }
h1, h2 { padding-bottom: 0.3em; border-bottom: 1px solid ${c.line}; }
p, ul, ol, blockquote, pre, table { margin: 0 0 1em; }
a { color: ${c.link}; text-decoration: none; } a:hover { text-decoration: underline; }
code { font: 0.88em "Geist Mono", monospace; background: ${c.soft}; border-radius: 5px; padding: 0.1em 0.35em; }
pre { background: ${c.soft}; border-radius: 10px; padding: 12px 14px; overflow-x: auto; }
pre code { background: none; padding: 0; font-size: 0.85em; line-height: 1.5; }
blockquote { margin-left: 0; padding: 0 0 0 14px; border-left: 3px solid ${c.link}; color: ${c.muted}; }
hr { border: none; border-top: 1px solid ${c.line}; margin: 1.6em 0; }
img { max-width: 100%; border-radius: 8px; }
table { border-collapse: collapse; } th, td { border: 1px solid ${c.line}; padding: 6px 10px; text-align: left; }
th { background: ${c.soft}; font-weight: 600; }
li { margin: 0.2em 0; } input[type=checkbox] { margin: 0 0.4em 0 0; accent-color: ${c.link}; }
del { color: ${c.muted}; }
</style></head><body>${body}</body></html>`;
}

export const Klass = WebKit === undefined ? undefined : class NamiMarkdownRenderer extends Adw.Bin {
    static {
        GObject.registerClass({Implements: [Renderer]}, this);
    }

    constructor(file, _fileInfo, constructProperties = {}) {
        super(constructProperties);
        const view = new WebKit.WebView({hexpand: true, vexpand: true});
        this.set_child(view);
        view.connect('context-menu', () => true);
        view.connect('decide-policy', (_view, decision, type) => {
            if (type !== WebKit.PolicyDecisionType.NAVIGATION_ACTION)
                return false;
            const action = decision.get_navigation_action();
            if (action.get_navigation_type() !== WebKit.NavigationType.LINK_CLICKED)
                return false;
            const uri = action.get_request().get_uri();
            decision.ignore();
            Gio.AppInfo.launch_default_for_uri_async(uri, null, null, null);
            return true;
        });
        view.get_settings().enable_javascript = false;
        const dark = Adw.StyleManager.get_default().dark;
        view.set_background_color(new Gdk.RGBA({red: dark ? 0.075 : 1, green: dark ? 0.086 : 1, blue: dark ? 0.114 : 1, alpha: 1}));
        view.connect('load-failed', (_view, _event, _uri, error) => this.markFailed(error));
        file.load_contents_async(this.cancellable, (f, res) => {
            try {
                const [, bytes] = f.load_contents_finish(res);
                const text = new TextDecoder().decode(bytes.length > MOST ? bytes.slice(0, MOST) : bytes);
                const folder = f.get_parent();
                view.load_html(page(toHtml(text), dark), folder ? `${folder.get_uri()}/` : null);
                this.markReady();
            } catch (e) {
                this.markFailed(e);
            }
        });
    }

    get topBarStyle() {
        return Adw.ToolbarStyle.RAISED_BORDER;
    }
};

export const contentTypes = WebKit === undefined ? [] : ['text/markdown', 'text/x-markdown'];
