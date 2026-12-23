# A Debian VM with real (emulated) hardware, for proving the collectors that a
# container cannot: SMART, RAID, ZFS, systemd. Boots with plain QEMU, no KVM needed.
FROM debian:13 AS rootfs
RUN sed -i 's/^Components: main/Components: main contrib/' /etc/apt/sources.list.d/debian.sources \
 && apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    linux-image-arm64 linux-headers-arm64 e2fsprogs systemd-sysv dbus udev kmod iproute2 iputils-ping \
    openssh-server smartmontools nvme-cli mdadm pciutils usbutils procps curl ca-certificates \
    nginx php-fpm caddy docker.io docker-cli podman \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends zfs-dkms zfsutils-linux \
 && apt-get clean
COPY setup.sh /setup.sh
RUN sh /setup.sh

FROM alpine:3 AS image
RUN apk add --no-cache e2fsprogs
COPY --from=rootfs / /rootfs
RUN mkdir /vm && cp /rootfs/boot/vmlinuz-* /vm/vmlinuz && cp /rootfs/boot/initrd.img-* /vm/initrd \
 && rm -rf /rootfs/boot/* /rootfs/usr/src/* \
 && truncate -s 6G /vm/root.img && mkfs.ext4 -q -L root -d /rootfs /vm/root.img

FROM alpine:3
RUN apk add --no-cache qemu-system-aarch64 qemu-img openssh-client
COPY --from=image /vm /vm
COPY run.sh /run.sh
ENTRYPOINT ["sh", "/run.sh"]
