#!/bin/sh
# A server on the LAN.
. /cable.sh
ip addr add 10.9.0.20/24 dev cable
ip addr add 2001:db8:9::20/64 dev cable nodad
# A public address of its own (point-to-point), and two networks behind it as if it were another router
ip addr add 198.51.100.129/32 dev cable
ip route add 198.51.100.128/32 dev cable
ip addr add 10.9.70.5/32 dev cable
ip addr add 2001:db8:70::5/128 dev cable nodad
ip route add 203.0.113.0/24 via 10.9.0.1
ip route add 198.51.100.1/32 via 10.9.0.1
ip route add 2001:db8:5::/64 via 2001:db8:9::1
again 1 talk TCP4:203.0.113.5:9000
# From the network behind it to its own service, by the router's public address. Not answered: it is its own address
again 1 socat -u /dev/null TCP4:198.51.100.1:4001,bind=10.9.70.5,connect-timeout=20
# Two pings at a time to the same host
again 1 ping -s 100 203.0.113.5
again 1 ping -s 200 203.0.113.5
again 1 ping 2001:db8:5::7
# Sends all the time, and its visitors never say anything
socat TCP6-LISTEN:8444,fork,reuseaddr SYSTEM:"while echo hello; do sleep 1; done" &
socat TCP6-LISTEN:8445,fork,reuseaddr,ipv6only=0 PIPE &
exec socat TCP6-LISTEN:8443,fork,reuseaddr,ipv6only=0 PIPE
