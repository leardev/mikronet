#!/bin/sh
# router.sh <visitor's address> <server's address>: ether1 is for the API, ether2 the internet side, ether3 the LAN.
# The network cards are cables over UDP to the other two containers (cable.sh). Nothing is saved.
set -e
[ -w /dev/kvm ] && accel=kvm || accel=tcg
cable() {
  echo "-netdev dgram,id=$1,local.type=inet,local.host=0.0.0.0,local.port=$3,remote.type=inet,remote.host=$2,remote.port=7000 -device virtio-net-pci,netdev=$1"
}
# shellcheck disable=SC2046 # words on purpose
exec qemu-system-x86_64 -accel "$accel" -m 256 -display none -monitor none -serial stdio -snapshot \
  -drive file=/chr.img,format=raw,if=virtio \
  -netdev user,id=api,hostfwd=tcp::8728-:8728,hostfwd=tcp::8729-:8729 -device virtio-net-pci,netdev=api \
  $(cable wan "$1" 7001) $(cable lan "$2" 7002)
