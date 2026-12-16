#!/bin/sh
# nami-desktop's phone with KDE Connect's own daemon (kdeconnectd, from the catalog), as a phone
# would be: in a network of their own (a user and network namespace, a dummy link with two
# addresses), nothing announced anywhere else. Runs the hub's ignored test, `kde_connect_itself`,
# with kdeconnectd on 10.9.0.1 and this computer on 10.9.0.2.
#
#   nami try -p kdePackages.kdeconnect-kde kdeconnect-cli --version    (fetches it, once)
#   namios/gui/desktop/phones/interop.sh <the nami-desktop test binary>
set -eu
here=$(readlink -f "$0")
case "${1:-}" in
--inside)
    # In the namespace: the network, a home of its own, a session bus.
    test=$2
    ip link set lo up
    ip link add d0 type dummy
    ip addr add 10.9.0.1/24 dev d0
    ip addr add 10.9.0.2/24 dev d0
    ip link set d0 up
    home=$(mktemp -d)
    trap 'rm -rf "$home"' EXIT
    mkdir -p "$home/Downloads" "$home/run"
    chmod 700 "$home/run"
    export HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" XDG_RUNTIME_DIR="$home/run" QT_QPA_PLATFORM=offscreen
    dbus-run-session -- "$here" --session "$test"
    ;;
--session)
    # On the bus: kdeconnectd, then the test once it's listening.
    QT_FORCE_STDERR_LOGGING=1 QT_LOGGING_RULES="kdeconnect*=true" kdeconnectd >"$HOME/kdeconnectd.log" 2>&1 &
    for _ in $(seq 60); do
        ss -Htln | grep -q ':1716 ' && break
        sleep 0.5
    done
    status=0
    NAMI_PHONE_KDECONNECT="10.9.0.1 10.9.0.2" "$2" --ignored --exact phones::link::tests::kde_connect_itself --nocapture || status=$?
    [ "$status" = 0 ] || tail -40 "$HOME/kdeconnectd.log"
    exit "$status"
    ;;
esac
test=$(readlink -f "$1")
kde=${KDECONNECT:-$(ls -d /nix/store/*-kdeconnect-kde-*/bin 2>/dev/null | head -n 1)}
[ -x "$kde/kdeconnectd" ] || { echo "kdeconnectd not found: KDECONNECT=<its bin folder>" >&2; exit 1; }
PATH="$kde:$PATH" exec unshare -rn "$here" --inside "$test"
