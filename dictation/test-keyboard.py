"""A keyboard for test-keys.sh: presses real keys, by their Linux key codes, in the compositor of
WAYLAND_DISPLAY (wlr's virtual keyboard). On standard input, a word each: +56 pressed, -56 let go.
(wtype makes a keymap of its own, and a nested niri reads key codes as a US keyboard's.)"""
import array, os, socket, struct, sys, time

KEYMAP = b'xkb_keymap { xkb_keycodes { include "evdev+aliases(qwerty)" }; xkb_types { include "complete" }; xkb_compat { include "complete" }; xkb_symbols { include "pc+us+inet(evdev)" }; };\0'
s = socket.socket(socket.AF_UNIX)
s.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))


def text(t):
    b = t.encode() + b"\0"
    return struct.pack("=I", len(b)) + b + b"\0" * (-len(b) % 4)


def send(to, what, args=b"", fd=None):
    more = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))] if fd is not None else []
    s.sendmsg([struct.pack("=III", to, (8 + len(args)) << 16 | what, 0)[:8] + args], more)


def whole(n):
    b = b""
    while len(b) < n:
        b += s.recv(n - len(b)) or sys.exit("the compositor ended")
    return b


send(1, 1, struct.pack("=I", 2))  # wl_display.get_registry
send(1, 0, struct.pack("=I", 3))  # wl_display.sync
there = {}
while True:
    who, n = struct.unpack("=II", whole(8))
    body = whole((n >> 16) - 8)
    if who == 3:
        break
    if who == 2 and n & 0xFFFF == 0:
        name, size = struct.unpack("=II", body[:8])
        there[body[8 : 7 + size].decode()] = name
for i, interface in enumerate(["wl_seat", "zwp_virtual_keyboard_manager_v1"]):
    send(2, 0, struct.pack("=I", there[interface]) + text(interface) + struct.pack("=II", 1, 4 + i))
send(5, 0, struct.pack("=II", 4, 6))  # create_virtual_keyboard
fd = os.memfd_create("keymap")
os.write(fd, KEYMAP)
send(6, 0, struct.pack("=II", 1, len(KEYMAP)), fd)
start = time.monotonic()
for line in iter(sys.stdin.readline, ""):
    for word in line.split():
        send(6, 1, struct.pack("=III", int((time.monotonic() - start) * 1000), int(word[1:]), word[0] == "+"))
        time.sleep(0.01)
