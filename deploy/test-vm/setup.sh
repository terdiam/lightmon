# Runs while the image is built.
set -e
echo test-vm > /etc/hostname
echo 'LABEL=root / ext4 defaults 0 1' > /etc/fstab
cat > /etc/systemd/network/10-all.network <<'NET'
[Match]
Name=en* eth*
[Network]
DHCP=yes
NET
systemctl enable systemd-networkd ssh
systemctl disable caddy docker podman.socket nginx 2>/dev/null || true
# A key made on first start replaces any password; see run.sh.
mkdir -p /root/.ssh && chmod 700 /root/.ssh
cat > /etc/systemd/system/authorized-key.service <<'UNIT'
[Unit]
Before=ssh.service
[Service]
Type=oneshot
ExecStart=/bin/sh -c 'sed "s/.*sshkey=\\([^ ]*\\).*/\\1/" /proc/cmdline | base64 -d > /root/.ssh/authorized_keys'
[Install]
WantedBy=multi-user.target
UNIT
systemctl enable authorized-key
# One unit that always fails, for the service checks.
cat > /etc/systemd/system/broken.service <<'UNIT'
[Service]
ExecStart=/bin/false
[Install]
WantedBy=multi-user.target
UNIT
systemctl enable broken
