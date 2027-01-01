# namiOS's desktop: what's changed in the programs it's made of

- `niri/*.patch`: niri: a maximized floating window comes above the other
  floating ones; minimizing (for the yellow button, the dock and
  `niri msg action minimize-window`); new floating windows step down from one
  already there; `focus-follows-mouse off=true`; `animations { minimize-effect "genie" }`; the genie on its own timing (`window-minimize`, 380 ms, not the close's 110 ms); a floating window dragged to a screen's edge
  snaps to half or a quarter of it, or all of it from the top, and gets its size
  back when it's dragged away; `snap-window left|right|top|bottom|top-left|…|fill|restore`
  does the same from the keys (fill again, or restore: back where it was, as big); a floating
  window opens (or floats, from where it tiled) clear of the dock and the bar, moves back above
  the dock if it grows under it by itself or the dock comes, and is asked to fit if it's bigger
  than the room there; `blur-input-region` blurs a layer surface only where
  it takes the pointer, for the dock and panels. As a Mac's windows (08): zoom
  (maximize) keeps a floating window floating, in its place among the others,
  filling the room between the bar and the dock and a little clear of the dock;
  one that asks to open maximized opens so; `focus-window` (the switcher, the
  dock) brings up that app's floating windows and only those, a click only that
  window; an app's next window opens down and to the right of its last; a new
  screen scale keeps each floating window's part of the screen; the window rule
  `title-bar-dark` (Ghostty's), and titles in the bar's own text colour; and
  `floating_stack_index` in the windows' IPC layout (front to back). Mission
  Control (09): in the overview (Super+O), floating windows over each other
  spread out, each whole and none over another, smaller as they need to be, and
  a click picks one. Zoom (10): `zoom-toggle`, `zoom-in` and `zoom-out` make all
  that's on the pointer's screen larger around the pointer, which stays as it is,
  over what's really there. Keys as on a Mac (11): with `mac-keys {}` in the config, Super with
  a key no bind takes goes to the app that has the keyboard as Ctrl with it (Super+C copies), as
  Ctrl+Shift with a letter in the terminals it names, or as the keys a `key` rule says (Super+Left
  as Home); `unbind` takes a key back from a bind before it; `hide-app` and `hide-others` hide
  as a Mac does (the app's windows go, without the minimize effect, and come back whole as any
  of them is focused: the switcher, the dock), with `is_hidden` in the windows' IPC; `niri msg
  binds` lists the keys bound and whether Super is Command; and the config's xkb options alone
  (Swap Alt and Super) go on the computer's own layout, from locale1. Screenshots as on a Mac
  (14): `screenshot` (Super+Shift+4) starts with nothing picked and the screen dimmed in
  namiOS's slate; a drag takes the area as it's let go (white edge), Space with no button down
  picks a window instead (lit in light slate; a click takes that window alone), Space while dragging
  moves the area, Escape goes back, Enter takes what's lit; the arrows still draw and move an
  area; the hint is a slate pill in Geist. A `key` rule can be for one app (15:
  `app="^org\\.gnome\\.Nautilus$"`, Files' Super+BackSpace to the Trash), and one without Super
  is Alt as a Mac's Option: only the keys named so (Alt+Left as Ctrl+Left, a word back), Alt with
  any other the app's as before. Each way windows go remembers them (16): `windows-mode
  --from <way> <way>` (scrolling, tiling or floating; `/etc/namios/windows` asks it before the
  config changes) remembers how each window is in the way they went, and once Tiling is on or
  off as the new way has it, puts each back as it was the last time they went that way: on its
  workspace, floating where it was and as big, zoomed, minimized or snapped as it was, in the same
  columns in the same order at the same widths and heights, or in its place in Tiling; ones it
  doesn't know float in Floating and tile otherwise, and closed ones are forgotten. For the
  session. A key held for its accents (17): with `hold-for-accents {}`, a letter it names, held
  a little short of the repeat delay, is let go for the app (so it doesn't repeat) and what
  `spawn` says runs with `show <letter>`; while they're up, a number, the arrows, Return and
  Escape are said to it (`pick <n>`, `left`, `right`, `enter`, `close`) and kept from the app,
  any other key or a click says `close`; in the apps `except` names (terminals, code editors)
  letters repeat as before. What it runs, and what a bind spawns, has the pointer in
  `NAMI_POINTER` and, while an input method runs (smithay hears text-input only then), where the
  text cursor is in `NAMI_TEXT_CURSOR`, for the accents and the emoji picker to show there.
  Tooltips frosted (18): a `popups` rule with `tooltips-only true` is only for pop-ups that
  never asked for a grab (tooltips, not menus), blurred within their window geometry and
  rounded by `geometry-corner-radius`. The cross-fade's length (19): `animations {
  screen-transition { duration-ms 250; curve "ease-out-cubic" } }` (or a spring) for
  `do-screen-transition`, upstream's 500 ms linear by default; `off` (or `animations { off }`)
  makes the action do nothing, so what changes shows at once. A press held stays with the
  program (20): under a pop-up menu's grab, while a button's held, the pointer stays with the last of that program's surfaces it was over, also over another
  program's window, so the program hears the release there (Wayland's implicit grab), and a
  menu dragged out of and let go elsewhere closes. A window back from the dock (21) plays
  what it went with backwards: the genie up out of the bottom middle on `window-minimize`'s
  timing, or (Hide, `minimize-effect "scale"`) the close grown back on `window-close`'s, not
  `window-open`. A window gone to has the keyboard (23): `focus-window` (the switcher, the
  dock), `focus-window-previous` and the recent windows take it back from a layer surface that
  took it on demand (the desktop with files, clicked), as a click on the window does. Glass
  (24): `background-effect { glass 0.7 }` (0 to 1, with `blur` or
  without) draws what's behind a surface through a lens at its rounded edges, a squircle
  bezel refracting inward with a rim lit from the top left; the panes are the
  rounded rectangles its blur region is made of (each card's strips), or its geometry. The
  trackpad as on a Mac (26): `pointer-curve` and `scroll-curve` in `input { touchpad {} }` (a step
  in mm/s, then pixels per mm of finger travel at each step) become libinput's custom
  acceleration profile for each touchpad, from its own resolution (read from its device as
  libinput opens it), so a mm goes as far on every touchpad; `three-finger-drag` (libinput 1.28:
  the input crate's `libinput_1_28`); and `gestures { touchpad-swipes { workspaces fingers=3;
  overview fingers=4; columns fingers=3 } }` says which swipes are the desktop's (without it,
  the same). Workspaces side by side (27): with `layout { workspaces-sideways }` (Floating's),
  the next workspace is to the right of the last, in the overview too, and going there, by a
  swipe, the keys or a drag, moves them sideways; the workspaces' swipe goes the way they lie
  (left and right, following the fingers whichever way scrolling goes, as a Mac's; up and down
  without it, before the overview's with the same fingers). Side by side, up with the
  workspaces' fingers shows the overview too, and the columns, if they have the same fingers,
  have the other of three and four. `focus-workspace-left` and `-right` go to the one there
  where they're side by side, and one above the other a key bound to them is the app's
  (Ctrl+Left, a word back). The start held until it's ready (28): with `hold-at-start {}`,
  every screen is black from the first frame, the boot screen's mark in its middle where
  plymouth drew it (the `picture`s nearest `picture-size` on that screen's height) and no
  pointer, until `reveal-screen` says the desktop's all there, or `max-ms` has gone; then all
  of it fades in at once, the pointer with it (`animations { screen-reveal }`, 500 ms eased
  out; `off` at once). A key from the screen (36): the action `type-key <code> [--with <code>…]`
  presses a key by its evdev code and lets it go, through the same path as a keyboard's (binds,
  layout, lock screen), for the on-screen keyboard. It's rebuilt only when the patches change.

namiOS's niri is niri 26.12's source (github.com/niri-wm/niri, tag v26.12) with
these patches applied in order (`patch -p1`), built with `niri/project.nami.yaml`'s
tools (`nami run build` in the patched source). nami's niri package
(`examples/packages/niri` in shiolabs/nami) points at the release built so.

niri is GPL-3.0-or-later: these patches are its source changes, and stay
published here.
