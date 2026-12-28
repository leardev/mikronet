# Sourced: plugs this host into the router. Smaller packets, so that they fit into the UDP ones.
set -e
socat TUN,tun-type=tap,tun-name=cable,iff-no-pi UDP-LISTEN:7000 &
until ip link show cable >/dev/null 2>&1; do sleep 0.1; done
ip link set cable mtu 1400 up

# again <seconds> <command>: runs it for ever, also while the router isn't set up yet
again() {
  (pause=$1; shift; while :; do "$@" >/dev/null 2>&1 || true; sleep "$pause"; done) &
}
# talk <socat address>: a connection that stays open and sends something every second
talk() {
  while echo hello; do sleep 1; done | socat - "$1"
}
