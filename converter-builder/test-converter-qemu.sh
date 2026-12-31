#!/usr/bin/env bash
set -euo pipefail
# End-to-End Automated 2-Boot QEMU OVMF UEFI Test for WinLux Local ISO-to-Persistent Converter.
# Supports all 3 major Linux distro families:
#   - ubuntu : Ubuntu 24.04 (casper/filesystem.squashfs + initramfs-tools)
#   - arch   : Arch Linux   (arch/x86_64/airootfs.sfs   + mkinitcpio — same path as CachyOS)
#   - fedora : Fedora 41    (LiveOS/squashfs.img -> LiveOS/rootfs.img + dracut --no-hostonly + SELinux)
#
# Usage: sudo ./test-converter-qemu.sh <converter-out-dir> [ubuntu|arch|fedora]

CONV_DIR="${1:-$PWD/out-converter}"
DISTRO_FAMILY="${2:-ubuntu}"
WORK="$(mktemp -d /tmp/winlux-qemu-test.XXXXXX)"
LOOP_DISK=""
LOOP_FEDORA_ROOT=""
DOCKER_CID=""

cleanup() {
  set +e
  [[ -n "$DOCKER_CID" ]] && docker rm -f "$DOCKER_CID" >/dev/null 2>&1 || true
  for m in "$WORK/mnt_iso" "$WORK/mnt_esp" "$WORK/mnt_ntfs" "$WORK/mnt_verify" "$WORK/mnt_fedora_img" \
           "$WORK/rootfs/proc" "$WORK/rootfs/sys" "$WORK/rootfs/dev"; do
    mountpoint -q "$m" && umount -l "$m"
  done
  [[ -n "$LOOP_FEDORA_ROOT" ]] && losetup -d "$LOOP_FEDORA_ROOT" >/dev/null 2>&1 || true
  [[ -n "$LOOP_DISK" ]] && losetup -d "$LOOP_DISK" >/dev/null 2>&1 || true
  rm -rf "$WORK"
}
trap cleanup EXIT

install_boot2_verify_hook() {
  local root="$1"
  mkdir -p "$root/usr/local/bin" "$root/etc/systemd/system/multi-user.target.wants"

  cat > "$root/usr/local/bin/winlux-boot2-verify.sh" <<'VER_EOF'
#!/bin/sh
echo "=== WINLUX BOOT 2 PERSISTENT OS VERIFICATION ==="
ROOT_SRC="$(findmnt -no SOURCE / 2>/dev/null || true)"
ROOT_FS="$(findmnt -no FSTYPE / 2>/dev/null || true)"
ROOT_OPTS="$(findmnt -no OPTIONS / 2>/dev/null || true)"
echo "BOOT2_ROOT_SRC=${ROOT_SRC} BOOT2_ROOT_FS=${ROOT_FS} BOOT2_ROOT_OPTS=${ROOT_OPTS}"
if id winluxtest >/dev/null 2>&1; then
  echo "BOOT2_USER_OK=winluxtest"
else
  echo "BOOT2_USER_FAIL=missing"
  poweroff -f
fi
if [ -f /etc/sudoers.d/10-winlux ]; then
  echo "BOOT2_SUDOERS_OK=yes"
fi
if [ "$(echo 'TestPassword123!' | timeout 20 runuser -u winluxtest -- sudo -S -k whoami 2>/dev/null)" = "root" ]; then
  echo "BOOT2_SUDO_PASSWORD_OK=yes"
fi
if timeout 20 runuser -u winluxtest -- sudo -k -n true 2>/dev/null; then
  echo "BOOT2_SUDO_WITHOUT_PASSWORD=allowed"
fi
echo "BOOT2_SYSTEM_CLOCK=$(date +%s)"
echo "BOOT2_HARDWARE_CLOCK=$(cat /sys/class/rtc/rtc0/since_epoch)"
if grep -q " /mnt/host " /proc/mounts 2>/dev/null; then
  echo "BOOT2_HOST_MNT_OK=yes"
fi
if [ -f /etc/selinux/config ]; then
  echo "BOOT2_SELINUX=$(grep '^SELINUX=' /etc/selinux/config 2>/dev/null || true)"
fi
mkdir -p /home/winluxtest
echo "PERSISTED_BY_BOOT2_OK" > /home/winluxtest/persisted-ok.txt
chown winluxtest:winluxtest /home/winluxtest/persisted-ok.txt
sync
echo "WINLUX_BOOT2_RESULT=PERSISTENT_BOOT_OK"
mount -o remount,ro / 2>/dev/null || true
sync
sleep 1
poweroff -f
VER_EOF
  chmod 755 "$root/usr/local/bin/winlux-boot2-verify.sh"

  cat > "$root/etc/systemd/system/winlux-boot2-verify.service" <<'UNIT_EOF'
[Unit]
Description=WinLux Boot 2 Persistent Verification
After=local-fs.target

[Service]
Type=oneshot
StandardOutput=journal+console
StandardError=journal+console
ExecStart=/usr/local/bin/winlux-boot2-verify.sh

[Install]
WantedBy=multi-user.target
UNIT_EOF

  ln -sf /etc/systemd/system/winlux-boot2-verify.service \
    "$root/etc/systemd/system/multi-user.target.wants/winlux-boot2-verify.service"
  if [[ -f "$root/usr/lib/systemd/system/multi-user.target" ]]; then
    ln -sf /usr/lib/systemd/system/multi-user.target "$root/etc/systemd/system/default.target"
  elif [[ -f "$root/lib/systemd/system/multi-user.target" ]]; then
    ln -sf /lib/systemd/system/multi-user.target "$root/etc/systemd/system/default.target"
  fi
}

mkdir -p "$WORK/rootfs" "$WORK/iso_stage" "$WORK/mnt_esp" "$WORK/mnt_ntfs" "$WORK/mnt_verify"
DISTRO_ID="testdistro"
DISTRO_NAME="Test Linux"
# A timezone that is never UTC, so a hardware clock read as UTC is always noticed.
TEST_TZ="Asia/Amman"
# Use TEST_HW_CLOCK=none to test convert.json from an older launcher, which has no hardware_clock.
TEST_HW_CLOCK="${TEST_HW_CLOCK:-local}"
HW_CLOCK_JSON=""
[[ "$TEST_HW_CLOCK" = "none" ]] || HW_CLOCK_JSON="\"hardware_clock\": \"${TEST_HW_CLOCK}\","

case "$DISTRO_FAMILY" in
  ubuntu)
    DISTRO_ID="ubuntu"
    DISTRO_NAME="Test Ubuntu 24.04"
    echo "=== [Test 1/5] Building synthetic Ubuntu 24.04 live ISO (casper + initramfs-tools) ==="
    mkdir -p "$WORK/iso_stage/casper"
    debootstrap --variant=minbase --arch=amd64 noble "$WORK/rootfs" http://archive.ubuntu.com/ubuntu/
    cat > "$WORK/rootfs/etc/apt/sources.list" <<'APT_EOF'
deb http://archive.ubuntu.com/ubuntu/ noble main restricted universe
deb http://archive.ubuntu.com/ubuntu/ noble-updates main restricted universe
APT_EOF
    mount --bind /dev  "$WORK/rootfs/dev"
    mount --bind /proc "$WORK/rootfs/proc"
    mount --bind /sys  "$WORK/rootfs/sys"
    chroot "$WORK/rootfs" env DEBIAN_FRONTEND=noninteractive bash -euo pipefail -c '
      apt-get update
      apt-get install -y --no-install-recommends \
        linux-image-generic initramfs-tools systemd-sysv sudo passwd util-linux kmod tzdata
      apt-get clean
      rm -rf /var/lib/apt/lists/*
    '
    umount -l "$WORK/rootfs/sys" "$WORK/rootfs/proc" "$WORK/rootfs/dev" || true
    install_boot2_verify_hook "$WORK/rootfs"
    # Split into Ubuntu 24.04's real layered casper layout (minimal.squashfs with empty modules dir
    # + minimal.standard.live.squashfs containing the kernel & /usr/lib/modules) so CI verifies
    # real Ubuntu 24.04 Desktop ISO kernel-layer extraction!
    mkdir -p "$WORK/ubuntu_live_layer/boot" "$WORK/ubuntu_live_layer/usr/lib/modules"
    cp -a "$WORK/rootfs/boot/"vmlinuz* "$WORK/ubuntu_live_layer/boot/" 2>/dev/null || true
    if [[ -d "$WORK/rootfs/usr/lib/modules" ]] && [[ -n "$(ls -A "$WORK/rootfs/usr/lib/modules" 2>/dev/null)" ]]; then
      mv "$WORK/rootfs/usr/lib/modules/"* "$WORK/ubuntu_live_layer/usr/lib/modules/"
    elif [[ -d "$WORK/rootfs/lib/modules" ]] && [[ -n "$(ls -A "$WORK/rootfs/lib/modules" 2>/dev/null)" ]]; then
      mkdir -p "$WORK/ubuntu_live_layer/lib/modules"
      mv "$WORK/rootfs/lib/modules/"* "$WORK/ubuntu_live_layer/lib/modules/"
    fi
    rm -f "$WORK/rootfs/boot/"vmlinuz* "$WORK/rootfs/boot/"initrd* 2>/dev/null || true
    mksquashfs "$WORK/rootfs" "$WORK/iso_stage/casper/minimal.squashfs" -comp zstd -Xcompression-level 3 -noappend
    mksquashfs "$WORK/ubuntu_live_layer" "$WORK/iso_stage/casper/minimal.standard.live.squashfs" -comp zstd -Xcompression-level 3 -noappend
    xorriso -as mkisofs -o "$WORK/test.iso" -V "WINLUX_UBUNTU_ISO" "$WORK/iso_stage"
    ;;

  arch)
    DISTRO_ID="cachyos"
    DISTRO_NAME="Test Arch / CachyOS"
    echo "=== [Test 1/5] Building synthetic Arch/CachyOS live ISO (airootfs.sfs + mkinitcpio) ==="
    mkdir -p "$WORK/iso_stage/arch/x86_64"
    DOCKER_CID="winlux-arch-ci-$$"
    docker run --name "$DOCKER_CID" archlinux:latest /bin/bash -euo pipefail -c '
      pacman -Syu --noconfirm linux mkinitcpio systemd sudo util-linux kmod e2fsprogs ntfs-3g openssh tzdata
      pacman -Scc --noconfirm || true
      # Simulate real Arch/CachyOS live-ISO quirks that WinLux must cleanly strip/override:
      mkdir -p /etc/mkinitcpio.conf.d /etc/mkinitcpio.d /etc/sddm.conf.d
      printf "HOOKS=(base udev archiso_loop_mnt)\n" > /etc/mkinitcpio.conf.d/archiso.conf
      printf "ALL_config='/etc/mkinitcpio.conf.d/archiso.conf'\nPRESETS=('default')\n" > /etc/mkinitcpio.d/archiso-live.preset
      printf "[Autologin]\nUser=liveuser\nSession=plasma\n" > /etc/sddm.conf.d/autologin.conf
      useradd -m liveuser || true
      mkdir -p /etc/sudoers.d /etc/polkit-1/rules.d
      printf "%%wheel ALL=(ALL) NOPASSWD: ALL\n" > /etc/sudoers.d/g_wheel
      printf "polkit.addRule(function(a, s) { if (s.isInGroup(\"wheel\")) return polkit.Result.YES; });\n" \
        > /etc/polkit-1/rules.d/49-nopasswd_global.rules
      passwd -d root
      mkdir -p /etc/ssh/sshd_config.d
      printf "PasswordAuthentication yes\nPermitRootLogin yes\n" > /etc/ssh/sshd_config.d/10-archiso.conf
      systemctl enable sshd.service
      # Plant a stale live-CD initramfs without winlux-loop to prove WinLux wipes & rebuilds it!
      dd if=/dev/zero of=/boot/initramfs-linux.img bs=1M count=2 status=none
    '
    docker export "$DOCKER_CID" | tar -x -C "$WORK/rootfs"
    docker rm -f "$DOCKER_CID" >/dev/null 2>&1 || true
    DOCKER_CID=""
    # Ensure /etc/resolv.conf and /etc/fstab are clean (docker creates empty /.dockerenv)
    rm -f "$WORK/rootfs/.dockerenv"
    install_boot2_verify_hook "$WORK/rootfs"
    mksquashfs "$WORK/rootfs" "$WORK/iso_stage/arch/x86_64/airootfs.sfs" -comp zstd -Xcompression-level 3 -noappend
    xorriso -as mkisofs -o "$WORK/test.iso" -V "WINLUX_ARCH_ISO" "$WORK/iso_stage"
    ;;

  fedora)
    DISTRO_ID="fedora"
    DISTRO_NAME="Test Fedora 41"
    echo "=== [Test 1/5] Building synthetic Fedora 41 live ISO (LiveOS/squashfs.img -> rootfs.img + dracut) ==="
    mkdir -p "$WORK/iso_stage/LiveOS" "$WORK/fedora_sfs_stage/LiveOS" "$WORK/mnt_fedora_img"
    DOCKER_CID="winlux-fedora-ci-$$"
    docker run --name "$DOCKER_CID" fedora:41 /bin/bash -euo pipefail -c '
      dnf install -y --setopt=install_weak_deps=False \
        kernel-core kernel-modules kernel-modules-extra \
        dracut systemd sudo passwd shadow-utils util-linux kmod e2fsprogs ntfs-3g tzdata
      dnf clean all
      # Simulate Fedora live ISO with SELinux enforcing, livesys.service, and kernel only in /lib/modules/<kver>/vmlinuz
      mkdir -p /etc/selinux /etc/init.d /usr/lib/systemd/system
      printf "SELINUX=enforcing\nSELINUXTYPE=targeted\n" > /etc/selinux/config
      printf "#!/bin/sh\nexit 0\n" > /etc/init.d/livesys
      chmod 755 /etc/init.d/livesys
      printf "[Unit]\nDescription=Mock Fedora livesys\n[Service]\nType=oneshot\nExecStart=/bin/true\n" > /usr/lib/systemd/system/livesys.service
      rm -f /boot/vmlinuz-* /boot/initramfs-* 2>/dev/null || true
    '
    docker export "$DOCKER_CID" | tar -x -C "$WORK/rootfs"
    docker rm -f "$DOCKER_CID" >/dev/null 2>&1 || true
    DOCKER_CID=""
    rm -f "$WORK/rootfs/.dockerenv"
    install_boot2_verify_hook "$WORK/rootfs"

    # Build nested LiveOS/rootfs.img inside LiveOS/squashfs.img (exact Fedora Workstation / Nobara layout)
    truncate -s 2200M "$WORK/fedora_sfs_stage/LiveOS/rootfs.img"
    LOOP_FEDORA_ROOT="$(losetup -f --show "$WORK/fedora_sfs_stage/LiveOS/rootfs.img")"
    mkfs.ext4 -F -q "$LOOP_FEDORA_ROOT"
    mount "$LOOP_FEDORA_ROOT" "$WORK/mnt_fedora_img"
    rsync -aHAX "$WORK/rootfs/" "$WORK/mnt_fedora_img/"
    sync
    umount "$WORK/mnt_fedora_img"
    losetup -d "$LOOP_FEDORA_ROOT"
    LOOP_FEDORA_ROOT=""

    # Pack LiveOS/squashfs.img as EROFS (exact Fedora 42+ Workstation Live ISO format!)
    mkfs.erofs -zlz4hc "$WORK/iso_stage/LiveOS/squashfs.img" "$WORK/fedora_sfs_stage"
    xorriso -as mkisofs -o "$WORK/test.iso" -V "WINLUX_FEDORA_ISO" "$WORK/iso_stage"
    ;;

  *)
    echo "ERROR: Unknown distro family '$DISTRO_FAMILY' (expected: ubuntu, arch, fedora)" >&2
    exit 1
    ;;
esac

echo "=== [Test 2/5] Creating GPT virtual disk (128 MiB FAT32 ESP + 5.5 GiB NTFS Windows drive) ==="
DISK="$WORK/disk.img"
truncate -s 5800M "$DISK"
parted -s "$DISK" \
  mklabel gpt \
  mkpart ESP fat32 1MiB 129MiB \
  set 1 esp on \
  mkpart Windows ntfs 129MiB 100%

LOOP_DISK="$(losetup -fP --show "$DISK")"
mkfs.vfat -F 32 -n "WINLUX_ESP" "${LOOP_DISK}p1"
mkfs.ntfs -F -Q -L "Windows" "${LOOP_DISK}p2"

HOST_UUID="$(blkid -s UUID -o value "${LOOP_DISK}p2")"
echo "  Virtual NTFS UUID=${HOST_UUID} (family=${DISTRO_FAMILY})"

mount "${LOOP_DISK}p2" "$WORK/mnt_ntfs"
mkdir -p "$WORK/mnt_ntfs/WinLux/Test Folder/converter"
cp -f "$WORK/test.iso" "$WORK/mnt_ntfs/WinLux/Test Folder/${DISTRO_ID}.iso"
cp -f "$CONV_DIR/vmlinuz-converter" "$WORK/mnt_ntfs/WinLux/Test Folder/converter/vmlinuz-converter"
cp -f "$CONV_DIR/initramfs-converter.img" "$WORK/mnt_ntfs/WinLux/Test Folder/converter/initramfs-converter.img"
truncate -s 3200M "$WORK/mnt_ntfs/WinLux/Test Folder/${DISTRO_ID}.img"

cat > "$WORK/mnt_ntfs/WinLux/Test Folder/convert.json" <<JSON_EOF
{
  "version": 1,
  "distro_id": "${DISTRO_ID}",
  "distro_name": "${DISTRO_NAME}",
  "iso_rel_path": "/WinLux/Test Folder/${DISTRO_ID}.iso",
  "loop_rel_path": "/WinLux/Test Folder/${DISTRO_ID}.img",
  "root_fs": "ext4",
  "host_uuid": "${HOST_UUID}",
  "efi_dir": "WinLux-${DISTRO_ID}",
  "delete_iso_after": true,
  ${HW_CLOCK_JSON}
  "linux": {
    "username": "winluxtest",
    "password": "TestPassword123!",
    "hostname": "winlux-ci-test",
    "timezone": "${TEST_TZ}",
    "keymap": "us",
    "autologin": true
  }
}
JSON_EOF

sync
umount "$WORK/mnt_ntfs"

mount "${LOOP_DISK}p1" "$WORK/mnt_esp"
mkdir -p "$WORK/mnt_esp/EFI/BOOT" "$WORK/mnt_esp/EFI/WinLux-${DISTRO_ID}"
cp -f "$CONV_DIR/winlux-grubx64.efi" "$WORK/mnt_esp/EFI/BOOT/BOOTX64.EFI"
cp -f "$CONV_DIR/winlux-grubx64.efi" "$WORK/mnt_esp/EFI/WinLux-${DISTRO_ID}/grubx64.efi"

cat > "$WORK/mnt_esp/EFI/BOOT/grub.cfg" <<GRUB1_EOF
insmod part_gpt
insmod fat
insmod ntfs
insmod all_video
set timeout=1
set default=0

menuentry "WinLux Converter (Stage 1)" {
  search --no-floppy --fs-uuid --set=host ${HOST_UUID}
  linux "(\$host)/WinLux/Test Folder/converter/vmlinuz-converter" winlux_host_uuid=${HOST_UUID} winlux_convert=/WinLux/Test%20Folder/convert.json winlux_test_poweroff=1 console=ttyS0 rw
  initrd "(\$host)/WinLux/Test Folder/converter/initramfs-converter.img"
}
GRUB1_EOF
cp -f "$WORK/mnt_esp/EFI/BOOT/grub.cfg" "$WORK/mnt_esp/EFI/WinLux-${DISTRO_ID}/grub.cfg"
sync
umount "$WORK/mnt_esp"
losetup -d "$LOOP_DISK"
LOOP_DISK=""

OVMF_CODE=""
for cand in /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd /usr/share/ovmf/OVMF.fd; do
  [[ -f "$cand" ]] && OVMF_CODE="$cand" && break
done
[[ -n "$OVMF_CODE" ]] || { echo "ERROR: OVMF firmware not found"; exit 1; }
echo "  Using OVMF: $OVMF_CODE"

QEMU_ACCEL="-cpu qemu64"
if [[ -e /dev/kvm ]]; then
  QEMU_ACCEL="-enable-kvm -cpu host"
fi

echo "=== [Test 3/5] Boot 1 (QEMU UEFI): Running winlux-converter (${DISTRO_FAMILY}) ==="
timeout 480 qemu-system-x86_64 \
  $QEMU_ACCEL -m 2560 -smp 2 \
  -drive if=pflash,format=raw,readonly=on,file="$OVMF_CODE" \
  -drive format=raw,file="$DISK",if=virtio \
  -nographic -no-reboot \
  | tee "$WORK/boot1.log"

grep -q "WINLUX_TEST_RESULT=CONVERSION_OK" "$WORK/boot1.log" \
  || { echo "ERROR: Boot 1 did not report CONVERSION_OK"; exit 1; }
if grep -q "WRITE_ZEROES" "$WORK/boot1.log"; then
  echo "ERROR: Boot 1 emitted WRITE_ZEROES kernel errors!"
  exit 1
fi

echo "=== [Test 4/5] Boot 2 (QEMU UEFI): Booting converted persistent ${DISTRO_FAMILY} ext4 loop OS ==="
# Windows leaves local time in the hardware clock. Network traffic is blocked so NTP cannot hide a
# wrong clock. Keep the network card itself: without it the firmware cannot find its boot entry.
BOOT2_START="$(date +%s)"
timeout 300 qemu-system-x86_64 \
  $QEMU_ACCEL -m 2560 -smp 2 -nic user,restrict=on \
  -rtc base="$(TZ="$TEST_TZ" date +%Y-%m-%dT%H:%M:%S)" \
  -drive if=pflash,format=raw,readonly=on,file="$OVMF_CODE" \
  -drive format=raw,file="$DISK",if=virtio \
  -nographic -no-reboot \
  | tee "$WORK/boot2.log"

grep -q "WINLUX_BOOT2_RESULT=PERSISTENT_BOOT_OK" "$WORK/boot2.log" \
  || { echo "ERROR: Boot 2 did not report PERSISTENT_BOOT_OK"; exit 1; }
grep -q "BOOT2_HOST_MNT_OK=yes" "$WORK/boot2.log" \
  || { echo "ERROR: Boot 2 did not move /winlux_host to /mnt/host"; exit 1; }
grep -q "BOOT2_SUDO_PASSWORD_OK=yes" "$WORK/boot2.log" \
  || { echo "ERROR: sudo did not accept the user's password!"; exit 1; }
if grep -q "BOOT2_SUDO_WITHOUT_PASSWORD=allowed" "$WORK/boot2.log"; then
  echo "ERROR: sudo gave root without a password!"
  exit 1
fi
if [[ "$TEST_HW_CLOCK" = "local" ]]; then
  BOOT2_END="$(date +%s)"
  SYS_CLOCK="$(sed -n 's/.*BOOT2_SYSTEM_CLOCK=\([0-9]*\).*/\1/p' "$WORK/boot2.log" | head -n1)"
  HW_CLOCK="$(sed -n 's/.*BOOT2_HARDWARE_CLOCK=\([0-9]*\).*/\1/p' "$WORK/boot2.log" | head -n1)"
  TZ_OFFSET=$(( $(date -u -d "$(TZ="$TEST_TZ" date '+%F %T')" +%s) - $(date +%s) ))
  [[ -n "$SYS_CLOCK" && -n "$HW_CLOCK" ]] \
    || { echo "ERROR: Boot 2 did not report its clocks"; exit 1; }
  (( SYS_CLOCK >= BOOT2_START - 60 && SYS_CLOCK <= BOOT2_END + 60 )) \
    || { echo "ERROR: Linux started $(( SYS_CLOCK - BOOT2_START ))s off: it did not read the hardware clock as local time!"; exit 1; }
  HW_AHEAD=$(( HW_CLOCK - SYS_CLOCK ))
  (( HW_AHEAD >= TZ_OFFSET - 60 && HW_AHEAD <= TZ_OFFSET + 60 )) \
    || { echo "ERROR: Linux did not leave the hardware clock in local time!"; exit 1; }
fi
if grep -q "WRITE_ZEROES" "$WORK/boot2.log"; then
  echo "ERROR: Boot 2 emitted WRITE_ZEROES kernel errors!"
  exit 1
fi

echo "=== [Test 5/5] Verifying host NTFS artifacts & persisted file inside ${DISTRO_ID}.img ==="
LOOP_DISK="$(losetup -fP --show "$DISK")"
mount -o ro "${LOOP_DISK}p2" "$WORK/mnt_ntfs"

[[ -f "$WORK/mnt_ntfs/WinLux/Test Folder/convert-done.json" ]] \
  || { echo "ERROR: convert-done.json missing"; exit 1; }
[[ ! -f "$WORK/mnt_ntfs/WinLux/Test Folder/${DISTRO_ID}.iso" ]] \
  || { echo "ERROR: temporary ISO was not deleted as requested"; exit 1; }
if grep -q "TestPassword123!" "$WORK/mnt_ntfs/WinLux/Test Folder/convert.json"; then
  echo "ERROR: plaintext password was not scrubbed from convert.json!"
  exit 1
fi

mount -o loop,ro,noload "$WORK/mnt_ntfs/WinLux/Test Folder/${DISTRO_ID}.img" "$WORK/mnt_verify" \
  || mount -o loop,ro "$WORK/mnt_ntfs/WinLux/Test Folder/${DISTRO_ID}.img" "$WORK/mnt_verify"
grep -qx "PERSISTED_BY_BOOT2_OK" "$WORK/mnt_verify/home/winluxtest/persisted-ok.txt" \
  || { echo "ERROR: persisted-ok.txt missing or wrong inside ${DISTRO_ID}.img"; exit 1; }
grep -q "nodiscard" "$WORK/mnt_verify/etc/fstab" \
  || { echo "ERROR: /etc/fstab missing nodiscard option"; exit 1; }
grep -q "nodelalloc" "$WORK/mnt_verify/etc/fstab" \
  || { echo "ERROR: /etc/fstab missing nodelalloc option"; exit 1; }
if [[ "$TEST_HW_CLOCK" = "local" ]]; then
  [[ "$(cat "$WORK/mnt_verify/etc/adjtime")" = $'0.0 0 0\n0\nLOCAL' ]] \
    || { echo "ERROR: /etc/adjtime does not set the hardware clock to local time!"; exit 1; }
elif grep -qs LOCAL "$WORK/mnt_verify/etc/adjtime"; then
  echo "ERROR: the hardware clock was set to local time without being asked for!"
  exit 1
fi

grep -qE '^(wheel|sudo):([^:]*:){2}(.*,)?winluxtest(,|$)' "$WORK/mnt_verify/etc/group" \
  || { echo "ERROR: winluxtest is not in wheel or sudo, so sudo would be denied!"; exit 1; }
! grep -qE '^root:([^:]*:){2}(.*,)?winluxtest(,|$)' "$WORK/mnt_verify/etc/group" \
  || { echo "ERROR: winluxtest was wrongly added to the root group!"; exit 1; }
! grep -q '^root::' "$WORK/mnt_verify/etc/shadow" \
  || { echo "ERROR: root has an empty password!"; exit 1; }
[[ -z "$(find "$WORK/mnt_verify/etc/systemd/system" -path '*.wants/ssh*')" ]] \
  || { echo "ERROR: SSH is still enabled!"; exit 1; }

if [[ "$DISTRO_FAMILY" = "arch" ]]; then
  [[ ! -f "$WORK/mnt_verify/etc/mkinitcpio.conf.d/archiso.conf" ]] \
    || { echo "ERROR: archiso.conf was not stripped!"; exit 1; }
  [[ ! -f "$WORK/mnt_verify/etc/mkinitcpio.d/archiso-live.preset" ]] \
    || { echo "ERROR: live-ISO preset pointing to archiso.conf was not removed!"; exit 1; }
  [[ -f "$WORK/mnt_verify/etc/mkinitcpio.d/linux.preset" ]] \
    || { echo "ERROR: legitimate linux.preset was wrongly removed!"; exit 1; }
  ! grep -q '^liveuser:' "$WORK/mnt_verify/etc/passwd" \
    || { echo "ERROR: liveuser was not removed!"; exit 1; }
  [[ ! -e "$WORK/mnt_verify/etc/sudoers.d/g_wheel" && ! -e "$WORK/mnt_verify/etc/polkit-1/rules.d/49-nopasswd_global.rules" ]] \
    || { echo "ERROR: live-session passwordless root rules were not removed!"; exit 1; }
  [[ ! -e "$WORK/mnt_verify/etc/ssh/sshd_config.d/10-archiso.conf" ]] \
    || { echo "ERROR: live-session SSH config was not removed!"; exit 1; }
fi

if [[ "$DISTRO_FAMILY" = "fedora" ]]; then
  grep -q '^SELINUX=disabled$' "$WORK/mnt_verify/etc/selinux/config" \
    || { echo "ERROR: SELINUX=disabled not set on Fedora!"; exit 1; }
  [[ -L "$WORK/mnt_verify/etc/systemd/system/livesys.service" ]] \
    || { echo "ERROR: livesys.service was not masked on Fedora!"; exit 1; }
  [[ ! -f "$WORK/mnt_verify/etc/init.d/livesys" ]] \
    || { echo "ERROR: /etc/init.d/livesys was not removed on Fedora!"; exit 1; }
fi

echo "============================================================"
echo "  ALL END-TO-END QEMU UEFI TESTS PASSED 100% (${DISTRO_FAMILY})!"
echo "============================================================"
