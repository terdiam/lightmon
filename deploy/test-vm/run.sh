# Boots the VM. SSH: `docker exec test-vm ssh -i /key -p 2222 root@localhost`
set -e
[ -f /key ] || ssh-keygen -q -t ed25519 -N '' -f /key
for d in nvme0 sata0 sata1 sata2 sata3; do [ -f /vm/$d.img ] || truncate -s 512M /vm/$d.img; done
exec qemu-system-aarch64 -M virt,gic-version=3 -cpu cortex-a72 -accel tcg,thread=multi -smp 4 -m 2048 -nographic \
  -kernel /vm/vmlinuz -initrd /vm/initrd \
  -append "root=LABEL=root rw console=ttyAMA0 sshkey=$(base64 -w0 < /key.pub)" \
  -drive file=/vm/root.img,format=raw,if=virtio \
  -netdev user,id=n,hostfwd=tcp::2222-:22 -device virtio-net-pci,netdev=n \
  -drive file=/vm/nvme0.img,format=raw,if=none,id=nv -device nvme,serial=NVME0001,drive=nv \
  -device ahci,id=ahci \
  $(for i in 0 1 2 3; do echo "-drive file=/vm/sata$i.img,format=raw,if=none,id=s$i -device ide-hd,drive=s$i,bus=ahci.$i,serial=SATA000$i"; done) \
  -device qemu-xhci -device usb-kbd
