#!/bin/sh
# The internet: the provider's router, and a visitor behind it.
. /cable.sh
ip addr add 198.51.100.2/30 dev cable
ip addr add 203.0.113.5/32 dev cable
ip addr add 2001:db8:ffff::2/64 dev cable nodad
ip addr add 2001:db8:5::7/128 dev cable nodad
ip route add 10.9.0.0/24 via 198.51.100.1
ip route add 10.9.70.0/24 via 198.51.100.1
ip route add 198.51.100.129/32 via 198.51.100.1
ip route add 2001:db8:70::/64 via 2001:db8:ffff::1
ip route add 2001:db8:9::/64 via 2001:db8:ffff::1
# The published service, through the port forward and with IPv6
again 1 talk TCP4:198.51.100.1:443,bind=203.0.113.5
again 1 talk "TCP6:[2001:db8:9::20]:8443,bind=[2001:db8:5::7]"
again 1 socat -u "TCP6:[2001:db8:9::20]:8444,bind=[2001:db8:5::7]" /dev/null
# Hosts that no address of the router has in its network
again 1 talk TCP4:198.51.100.129:8445,bind=203.0.113.5
again 1 talk TCP4:10.9.70.5:8445,bind=203.0.113.5
again 1 talk "TCP6:[2001:db8:70::5]:8445,bind=[2001:db8:5::7]"
# A handshake that is never completed: the SYN from port 4000 names an address nobody has, so the answer goes nowhere
syn() {
  printf '\017\240\001\273\000\000\000\001\000\000\000\000\120\002\372\360\075\036\000\000' |
    socat -u - IP4-SENDTO:198.51.100.1:6,bind=203.0.113.66,ip-transparent
}
again 1 syn
# A port forward to a host that is gone
again 1 socat -u /dev/null TCP4:198.51.100.1:2222,bind=203.0.113.5,connect-timeout=20
# Ports the server refuses
again 1 socat -u /dev/null TCP4:198.51.100.129:8446,bind=203.0.113.5
again 1 socat -u /dev/null "TCP6:[2001:db8:9::20]:8446,bind=[2001:db8:5::7]"
# Where the server connects to
exec socat TCP4-LISTEN:9000,fork,reuseaddr PIPE
