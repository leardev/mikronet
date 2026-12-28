# A MikroTik Cloud Hosted Router (RouterOS in a virtual machine) and the two hosts next to it, for
# `build.sh chr`. Only for tests and only built locally: MikroTik's image is downloaded from MikroTik and not ours to
# publish. Without a licence it runs at 1 Mbit/s, which is plenty here.
FROM alpine:3.25
RUN apk add --no-cache iproute2 iputils-ping qemu-system-x86_64 socat
# A new version needs its checksum: https://download.mikrotik.com/routeros/<version>/chr-<version>.img.zip.sha256
ARG VERSION=7.25.3
ADD --checksum=sha256:ef2a64816834a4b178a7e21e2976377b3dd5c79dff4cba9d2e3deb3b0518b1d5 \
    https://download.mikrotik.com/routeros/$VERSION/chr-$VERSION.img.zip /tmp/chr.zip
RUN unzip -p /tmp/chr.zip "chr-$VERSION.img" > /chr.img && rm /tmp/chr.zip
COPY router.sh visitor.sh server.sh cable.sh /
