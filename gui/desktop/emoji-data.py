#!/usr/bin/env python3
"""Makes namios-emoji's emoji.txt (namios/packages/namios-emoji) from Unicode's emoji-test.txt and CLDR's English annotations.

usage: gen-emoji.py <emoji-test.txt> <annotations.json> <out>
"""
import json
import sys

test, notes, out = sys.argv[1:4]
ann = json.load(open(notes))["annotations"]["annotations"]
groups = {
    "Smileys & Emotion": "s",
    "People & Body": "p",
    "Animals & Nature": "n",
    "Food & Drink": "f",
    "Activities": "a",
    "Travel & Places": "t",
    "Objects": "o",
    "Symbols": "y",
    "Flags": "g",
}
TONES = set(range(0x1F3FB, 0x1F400))
# Noto Color Emoji on namiOS draws up to Emoji 16.0.
MAX = 16.0
lines = []
seen = set()
group = None
for line in open(test, encoding="utf-8"):
    if line.startswith("# group:"):
        group = groups.get(line.split(":", 1)[1].strip())
        continue
    if not line.strip() or line.startswith("#") or group is None:
        continue
    codes, rest = line.split(";", 1)
    if "fully-qualified" not in rest:
        continue
    cps = [int(c, 16) for c in codes.split()]
    if any(c in TONES for c in cps):
        continue
    comment = rest.split("#", 1)[1].strip()
    emoji, version, name = comment.split(" ", 2)
    if float(version.lstrip("E")) > MAX:
        continue
    text = "".join(chr(c) for c in cps)
    note = ann.get(text) or ann.get(text.replace("️", "")) or {}
    words = [w for w in note.get("default", []) if w.lower() not in name.lower().split()]
    if name.startswith("flag: "):
        words.append("flag")
    lines.append(f"{group}\t{text}\t{name}\t{' '.join(words)}")
    seen.add(text.replace("️", ""))

# Symbols that aren't emoji: arrows, maths, money, marks.
RANGES = [(0x2190, 0x21FF), (0x2200, 0x22FF), (0x20A0, 0x20C0), (0x2100, 0x214F), (0x2010, 0x205E), (0x00A1, 0x00BF), (0x00D7, 0x00D7), (0x00F7, 0x00F7), (0x2300, 0x23FF), (0x25A0, 0x25FF), (0x2600, 0x26FF), (0x2700, 0x27BF), (0x0391, 0x03C9), (0x0024, 0x0024)]
extra = []
for key, note in ann.items():
    if len(key) != 1 or key in seen:
        continue
    c = ord(key)
    if not any(a <= c <= b for a, b in RANGES):
        continue
    name = (note.get("tts") or [""])[0]
    if not name:
        continue
    words = [w for w in note.get("default", []) if w.lower() not in name.lower().split()]
    extra.append((c, f"y\t{key}\t{name}\t{' '.join(words)}\tplain"))
extra.sort()
lines += [l for _, l in extra]
with open(out, "w", encoding="utf-8") as f:
    f.write("# Emoji and symbols for the picker (Super+Ctrl+Space): group, it, its name, words for it;\n")
    f.write("# from Unicode's emoji-test.txt (Emoji 16.0, as Noto Color Emoji draws) and CLDR's English\n")
    f.write("# annotations (Unicode, Inc.; https://www.unicode.org/terms_of_use.html). Groups: s smileys,\n")
    f.write("# p people, n nature, f food, a activities, t travel, o objects, y symbols, g flags. Made by\n")
    f.write("# namios/gui/desktop/emoji-data.py; `plain` after the words: a symbol that isn't an emoji.\n")
    for l in lines:
        f.write(l + "\n")
print(len(lines), "lines,", len(extra), "symbols")
