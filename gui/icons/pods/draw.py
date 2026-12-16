# The AirPods drawn flat, as an iPhone's menus show them: each part's shape in a mask, its seams
# and light cut out, tinted by whoever draws it. Prints the table nami/gui/src/icons.rs has as
# PODS (paste it over the old one):  python3 -I namios/gui/icons/pods/draw.py

def svg(w, h, shapes, cuts="", id="m"):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">'
            f'<mask id="{id}" maskUnits="userSpaceOnUse" x="0" y="0" width="{w}" height="{h}">'
            f'<g fill="#fff" stroke="#fff">{shapes}</g><g fill="#000" stroke="#000">{cuts}</g></mask>'
            f'<rect width="{w}" height="{h}" fill="black" mask="url(#{id})"/></svg>')

# A bud, the left one (what goes in the ear to the right), in its own box.
def bud(w, h, head, stem, tip=None, sensor=None, foot=None):
    shapes, cuts = "", ""
    if tip:
        shapes += tip
    # A gap round the head where the tip meets it: drawn black first, in the shapes' own group
    # (later shapes over it).
    if tip:
        shapes += head.replace('/>', ' fill="#000" stroke="#000" stroke-width="5"/>')
    shapes += stem.replace('/>', ' stroke="none"/>')
    shapes += head.replace('/>', ' stroke="none"/>')
    if sensor: cuts += sensor
    if foot: cuts += foot
    return w, h, shapes, cuts

GLYPHS = {}
# AirPods Pro: round head, an ear tip, a short stem.
GLYPHS["pro-left"] = bud(64, 104,
    head='<circle cx="27" cy="32" r="23"/>',
    tip='<ellipse cx="49" cy="31" rx="11.5" ry="15" transform="rotate(18 49 31)" stroke="none"/>',
    stem='<rect x="15" y="36" width="15" height="64" rx="7.5" transform="rotate(-5 22 68)"/>',
    foot='<path d="M14 91.5 L32 90" stroke-width="2.2" fill="none"/>')
# AirPods (1st, 2nd generation): no tip, a long stem.
GLYPHS["stem-left"] = bud(52, 124,
    head='<path d="M4 28C4 13 15 4 28 4C41 4 49 13 49 26C49 40 39 48 26 48C13 48 4 41 4 28Z"/>',
    stem='<rect x="9" y="30" width="14" height="90" rx="7" transform="rotate(-3 16 75)"/>',
    sensor='<ellipse cx="38" cy="22" rx="5" ry="8" transform="rotate(25 38 22)" stroke="none"/>',
    foot='<path d="M9.5 110 L25 109" stroke-width="2.2" fill="none"/>')
# AirPods (3rd generation), AirPods 4: no tip, a short stem, a larger head.
GLYPHS["short-left"] = bud(60, 104,
    head='<path d="M4 31C4 15 16 4 31 4C46 4 56 15 56 29C56 45 44 55 29 55C14 55 4 46 4 31Z"/>',
    stem='<rect x="11" y="36" width="15" height="64" rx="7.5" transform="rotate(-4 18 68)"/>',
    sensor='<ellipse cx="44" cy="25" rx="5" ry="8.5" transform="rotate(25 44 25)" stroke="none"/>',
    foot='<path d="M11 91.5 L28 90.5" stroke-width="2.2" fill="none"/>')

def case(w, h, r, seam, dot):
    shapes = f'<rect x="2" y="2" width="{w-4}" height="{h-4}" rx="{r}"/>'
    cuts = f'<path d="M0 {seam} H{w}" stroke-width="2.6" fill="none"/>'
    cuts += f'<circle cx="{w/2}" cy="{dot}" r="2.6" stroke="none"/>'
    return w, h, shapes, cuts
GLYPHS["pro-case"] = case(108, 84, 24, 30, 52)
GLYPHS["stem-case"] = case(80, 104, 24, 34, 58)
GLYPHS["short-case"] = case(104, 76, 30, 32, 50)
GLYPHS["short3-case"] = case(112, 78, 30, 32, 51)

# AirPods Max: a band over two cups.
def maxx():
    w, h = 100, 104
    shapes = '<path d="M17 58V44C17 23 31 8 50 8C69 8 83 23 83 44V58" fill="none" stroke-width="7" stroke-linecap="round"/>'
    shapes += '<rect x="4" y="52" width="30" height="48" rx="13" stroke="none"/>'
    shapes += '<rect x="66" y="52" width="30" height="48" rx="13" stroke="none"/>'
    cuts = '<path d="M25 56V96" stroke-width="2.6" fill="none"/><path d="M75 56V96" stroke-width="2.6" fill="none"/>'
    return w, h, shapes, cuts
GLYPHS["max"] = maxx()

def mirrored(g):
    w, h, s, c = g
    return w, h, f'<g transform="matrix(-1 0 0 1 {w} 0)">{s}</g>', f'<g transform="matrix(-1 0 0 1 {w} 0)">{c}</g>'
for k in ["pro", "stem", "short"]:
    GLYPHS[f"{k}-right"] = mirrored(GLYPHS[f"{k}-left"])

print("const PODS: &[(&str, &str)] = &[")
for name, (w, h, s, c) in GLYPHS.items():
    print(f'    ("pods-{name}", r##"{svg(w, h, s, c, "pods-" + name)}"##),')
print("];")
