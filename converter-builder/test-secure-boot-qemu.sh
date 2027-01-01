#!/usr/bin/env bash
set -euo pipefail
# End-to-End Automated 2-Boot QEMU OVMF UEFI **SECURE BOOT ON** Test for WinLux.
# Proves the full chain under real enforced UEFI Secure Boot (OVMF_CODE_4M.ms.fd + OVMF_VARS_4M.ms.fd):
#   1. Static checks: .sbat section in winlux-grubx64.efi, Authenticode signatures on grub + vmlinuz-converter.
#   2. Boot 1 (Stage 1): OVMF Secure Boot ON -> Microsoft-signed shimx64.efi -> signed winlux-grubx64.efi
#      -> signed vmlinuz-converter -> converts synthetic Arch/CachyOS ISO with "secure_boot": true
#      -> generates per-PC RSA-2048 MOK, signs Stage-2 vmlinuz, stages winlux-os-mok.cer on ESP.
#   3. Enrolls per-PC winlux-os-mok.cer into OVMF_VARS (simulating user approving MokManager on Boot 2).
#   4. Boot 2 (Stage 2): OVMF Secure Boot ON -> shimx64.efi -> signed winlux-grubx64.efi
#      -> per-PC MOK-signed Stage-2 Arch/CachyOS vmlinuz -> boots into systemd and verifies
#      /sys/firmware/efi/efivars/SecureBoot-* == 1 (UEFI Secure Boot ENABLED!).
#
# Usage: sudo ./test-secure-boot-qemu.sh <converter-out-dir>

CONV_DIR="${1:-$PWD/out-converter}"
WORK="$(mktemp -d /tmp/winlux-sb-test.XXXXXX)"
LOOP_DISK=""
DOCKER_CID=""

cleanup() {
  set +e
  [[ -n "$DOCKER_CID" ]] && docker rm -f "$DOCKER_CID" >/dev/null 2>&1 || true
  for m in "$WORK/mnt_esp" "$WORK/mnt_ntfs" "$WORK/mnt_verify"; do
    mountpoint -q "$m" && umount -l "$m"
  done
  [[ -n "$LOOP_DISK" ]] && losetup -d "$LOOP_DISK" >/dev/null 2>&1 || true
  rm -rf "$WORK"
}
trap cleanup EXIT

echo "=== [SB Test 1/6] Static PE/SBAT/Authenticode verification ==="
for f in vmlinuz-converter initramfs-converter.img winlux-grubx64.efi shimx64.efi mmx64.efi winlux-mok.cer SHA256SUMS.txt; do
  [[ -f "$CONV_DIR/$f" ]] || { echo "ERROR: Missing $CONV_DIR/$f" >&2; exit 1; }
done

( cd "$CONV_DIR" && sha256sum -c SHA256SUMS.txt )

objdump -h "$CONV_DIR/winlux-grubx64.efi" | grep -q '\.sbat' \
  || { echo "ERROR: winlux-grubx64.efi missing .sbat section!" >&2; exit 1; }

openssl x509 -inform DER -in "$CONV_DIR/winlux-mok.cer" -out "$WORK/winlux-mok.pem"
sbverify --cert "$WORK/winlux-mok.pem" "$CONV_DIR/winlux-grubx64.efi"
sbverify --cert "$WORK/winlux-mok.pem" "$CONV_DIR/vmlinuz-converter"
echo "  Static checks passed: SHA256SUMS, .sbat, and Authenticode signatures OK."

echo "=== [SB Test 2/6] Building synthetic Arch/CachyOS live ISO ==="
mkdir -p "$WORK/rootfs" "$WORK/iso_stage/arch/x86_64" "$WORK/mnt_esp" "$WORK/mnt_ntfs" "$WORK/mnt_verify"
DOCKER_CID="winlux-sb-arch-ci-$$"
docker run --name "$DOCKER_CID" archlinux:latest /bin/bash -euo pipefail -c '
  pacman -Syu --noconfirm linux mkinitcpio systemd sudo util-linux kmod e2fsprogs ntfs-3g sbsigntools tzdata
  pacman -Scc --noconfirm || true
'
docker export "$DOCKER_CID" | tar -x -C "$WORK/rootfs"
docker rm -f "$DOCKER_CID" >/dev/null 2>&1 || true
DOCKER_CID=""
rm -f "$WORK/rootfs/.dockerenv"

# Install Boot 2 Secure Boot verification service
mkdir -p "$WORK/rootfs/usr/local/bin" "$WORK/rootfs/etc/systemd/system/multi-user.target.wants"
cat > "$WORK/rootfs/usr/local/bin/winlux-sb-verify.sh" <<'VER_EOF'
#!/bin/sh
echo "=== WINLUX BOOT 2 SECURE BOOT VERIFICATION ==="
SB_VAR="/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c"
if [ -f "$SB_VAR" ]; then
  SB_VAL="$(od -An -t u1 -j 4 -N 1 "$SB_VAR" 2>/dev/null | tr -d ' \n')"
  echo "BOOT2_SECURE_BOOT=${SB_VAL}"
else
  echo "BOOT2_SECURE_BOOT=missing"
fi
if [ -f /etc/winlux-sb/mok.key ] && [ -f /etc/winlux-sb/mok.crt ]; then
  echo "BOOT2_PER_PC_MOK_OK=yes"
fi
if command -v sbsign >/dev/null 2>&1; then
  echo "BOOT2_SBSIGN_INSTALLED=yes"
fi
echo "WINLUX_BOOT2_RESULT=PERSISTENT_BOOT_OK"
sync
sleep 1
poweroff -f
VER_EOF
chmod 755 "$WORK/rootfs/usr/local/bin/winlux-sb-verify.sh"

cat > "$WORK/rootfs/etc/systemd/system/winlux-sb-verify.service" <<'UNIT_EOF'
[Unit]
Description=WinLux Boot 2 Secure Boot Verification
After=local-fs.target

[Service]
Type=oneshot
StandardOutput=journal+console
StandardError=journal+console
ExecStart=/usr/local/bin/winlux-sb-verify.sh

[Install]
WantedBy=multi-user.target
UNIT_EOF
ln -sf /etc/systemd/system/winlux-sb-verify.service \
  "$WORK/rootfs/etc/systemd/system/multi-user.target.wants/winlux-sb-verify.service"
ln -sf /usr/lib/systemd/system/multi-user.target "$WORK/rootfs/etc/systemd/system/default.target"

mksquashfs "$WORK/rootfs" "$WORK/iso_stage/arch/x86_64/airootfs.sfs" -comp zstd -Xcompression-level 3 -noappend
xorriso -as mkisofs -o "$WORK/test.iso" -V "WINLUX_SB_ARCH_ISO" "$WORK/iso_stage"

echo "=== [SB Test 3/6] Creating GPT virtual disk with Shim + signed GRUB ==="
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

mount "${LOOP_DISK}p2" "$WORK/mnt_ntfs"
mkdir -p "$WORK/mnt_ntfs/WinLux/CachyOS/converter"
cp -f "$WORK/test.iso" "$WORK/mnt_ntfs/WinLux/CachyOS/cachyos.iso"
cp -f "$CONV_DIR/vmlinuz-converter" "$WORK/mnt_ntfs/WinLux/CachyOS/converter/vmlinuz-converter"
cp -f "$CONV_DIR/initramfs-converter.img" "$WORK/mnt_ntfs/WinLux/CachyOS/converter/initramfs-converter.img"
truncate -s 3200M "$WORK/mnt_ntfs/WinLux/CachyOS/cachyos.img"

cat > "$WORK/mnt_ntfs/WinLux/CachyOS/convert.json" <<JSON_EOF
{
  "version": 1,
  "distro_id": "cachyos",
  "distro_name": "Test Secure Boot CachyOS",
  "iso_rel_path": "/WinLux/CachyOS/cachyos.iso",
  "loop_rel_path": "/WinLux/CachyOS/cachyos.img",
  "root_fs": "ext4",
  "host_uuid": "${HOST_UUID}",
  "efi_dir": "WinLux-cachyos",
  "delete_iso_after": true,
  "secure_boot": true,
  "linux": {
    "username": "winluxtest",
    "password": "TestPassword123!",
    "hostname": "winlux-sb-test",
    "timezone": "UTC",
    "keymap": "us",
    "autologin": true
  }
}
JSON_EOF
sync
umount "$WORK/mnt_ntfs"

# Stage Microsoft-signed shimx64.efi as BOOTX64.EFI -> loads grubx64.efi in same dir!
# Under GRUB 2.14 Secure Boot Lockdown, NTFS is disallowed in GRUB, so Stage-1 converter
# kernel + initramfs are staged on the FAT32 ESP and cleaned up automatically before Stage 2.
mount "${LOOP_DISK}p1" "$WORK/mnt_esp"
mkdir -p "$WORK/mnt_esp/EFI/BOOT" "$WORK/mnt_esp/EFI/WinLux-cachyos"
cp -f "$CONV_DIR/shimx64.efi" "$WORK/mnt_esp/EFI/BOOT/BOOTX64.EFI"
cp -f "$CONV_DIR/winlux-grubx64.efi" "$WORK/mnt_esp/EFI/BOOT/grubx64.efi"
cp -f "$CONV_DIR/mmx64.efi" "$WORK/mnt_esp/EFI/BOOT/mmx64.efi"
cp -f "$CONV_DIR/winlux-mok.cer" "$WORK/mnt_esp/EFI/BOOT/winlux-mok.cer"

cp -f "$CONV_DIR/shimx64.efi" "$WORK/mnt_esp/EFI/WinLux-cachyos/shimx64.efi"
cp -f "$CONV_DIR/winlux-grubx64.efi" "$WORK/mnt_esp/EFI/WinLux-cachyos/grubx64.efi"
cp -f "$CONV_DIR/mmx64.efi" "$WORK/mnt_esp/EFI/WinLux-cachyos/mmx64.efi"
cp -f "$CONV_DIR/winlux-mok.cer" "$WORK/mnt_esp/EFI/WinLux-cachyos/winlux-mok.cer"
cp -f "$CONV_DIR/vmlinuz-converter" "$WORK/mnt_esp/EFI/WinLux-cachyos/vmlinuz-converter"
cp -f "$CONV_DIR/initramfs-converter.img" "$WORK/mnt_esp/EFI/WinLux-cachyos/initramfs-converter.img"

cat > "$WORK/mnt_esp/EFI/BOOT/grub.cfg" <<GRUB1_EOF
insmod part_gpt
insmod fat
insmod all_video
set timeout=1
set default=0

menuentry "WinLux Converter (Stage 1 - Secure Boot ON)" {
  search --no-floppy --file --set=esp /EFI/WinLux-cachyos/vmlinuz-converter
  linux "(\$esp)/EFI/WinLux-cachyos/vmlinuz-converter" winlux_host_uuid=${HOST_UUID} winlux_convert=/WinLux/CachyOS/convert.json winlux_test_poweroff=1 console=ttyS0 rw
  initrd "(\$esp)/EFI/WinLux-cachyos/initramfs-converter.img"
}
GRUB1_EOF
cp -f "$WORK/mnt_esp/EFI/BOOT/grub.cfg" "$WORK/mnt_esp/EFI/WinLux-cachyos/grub.cfg"
sync
umount "$WORK/mnt_esp"
losetup -d "$LOOP_DISK"
LOOP_DISK=""

# Locate OVMF Secure Boot firmware (Microsoft keys pre-enrolled, SecureBoot enabled)
OVMF_CODE=""
OVMF_VARS_TMPL=""
for pair in \
  "/usr/share/OVMF/OVMF_CODE_4M.ms.fd:/usr/share/OVMF/OVMF_VARS_4M.ms.fd" \
  "/usr/share/OVMF/OVMF_CODE_4M.secboot.fd:/usr/share/OVMF/OVMF_VARS_4M.ms.fd" \
  "/usr/share/OVMF/OVMF_CODE.ms.fd:/usr/share/OVMF/OVMF_VARS.ms.fd"; do
  c="${pair%%:*}"
  v="${pair##*:}"
  if [[ -f "$c" && -f "$v" ]]; then
    OVMF_CODE="$c"
    OVMF_VARS_TMPL="$v"
    break
  fi
done
[[ -n "$OVMF_CODE" && -n "$OVMF_VARS_TMPL" ]] \
  || { echo "ERROR: OVMF Secure Boot firmware (OVMF_CODE_4M.ms.fd / OVMF_VARS_4M.ms.fd) not found!" >&2; ls -la /usr/share/OVMF/ || true; exit 1; }
echo "  Using Secure Boot OVMF: $OVMF_CODE + $OVMF_VARS_TMPL"

# Enroll winlux-mok.cer into OVMF_VARS (simulating user enrolling winlux-mok.cer once via MokManager)
WINLUX_OWNER_GUID="8a7f5d20-4c91-4b3e-9a12-77b5e3109c44"
virt-fw-vars \
  --input "$OVMF_VARS_TMPL" \
  --output "$WORK/OVMF_VARS_SB.fd" \
  --add-db "$WINLUX_OWNER_GUID" "$WORK/winlux-mok.pem" \
  --secure-boot

QEMU_ACCEL="-cpu qemu64"
if [[ -e /dev/kvm ]]; then
  QEMU_ACCEL="-enable-kvm -cpu host"
fi

echo "=== [SB Test 4/6] Boot 1 (QEMU Secure Boot ON): Shim -> signed GRUB -> signed Converter ==="
timeout 480 qemu-system-x86_64 \
  -machine q35,smm=on \
  $QEMU_ACCEL -m 2560 -smp 2 \
  -global driver=cfi.pflash01,property=secure,value=on \
  -drive if=pflash,format=raw,unit=0,readonly=on,file="$OVMF_CODE" \
  -drive if=pflash,format=raw,unit=1,file="$WORK/OVMF_VARS_SB.fd" \
  -drive format=raw,file="$DISK",if=virtio \
  -nographic -no-reboot \
  | tee "$WORK/boot1.log"

grep -q "WINLUX_TEST_RESULT=CONVERSION_OK" "$WORK/boot1.log" \
  || { echo "ERROR: Secure Boot Boot 1 did not report CONVERSION_OK!" >&2; exit 1; }

echo "=== [SB Test 5/6] Verifying per-PC MOK cert + signed Stage-2 kernel ==="
LOOP_DISK="$(losetup -fP --show "$DISK")"
mount -o ro "${LOOP_DISK}p1" "$WORK/mnt_esp"
mount -o ro "${LOOP_DISK}p2" "$WORK/mnt_ntfs"

[[ -f "$WORK/mnt_esp/EFI/WinLux-cachyos/winlux-os-mok.cer" ]] \
  || { echo "ERROR: /EFI/WinLux-cachyos/winlux-os-mok.cer was not staged on ESP!" >&2; exit 1; }
[[ ! -f "$WORK/mnt_esp/EFI/WinLux-cachyos/vmlinuz-converter" && ! -f "$WORK/mnt_esp/EFI/WinLux-cachyos/initramfs-converter.img" ]] \
  || { echo "ERROR: Stage-1 converter files were not cleaned up from ESP!" >&2; exit 1; }
[[ -f "$WORK/mnt_esp/EFI/WinLux-cachyos/vmlinuz" && -f "$WORK/mnt_esp/EFI/WinLux-cachyos/initramfs.img" ]] \
  || { echo "ERROR: Stage-2 vmlinuz/initramfs.img were not staged on FAT32 ESP!" >&2; exit 1; }

openssl x509 -inform DER -in "$WORK/mnt_esp/EFI/WinLux-cachyos/winlux-os-mok.cer" -out "$WORK/os-mok.pem"
sbverify --cert "$WORK/os-mok.pem" "$WORK/mnt_esp/EFI/WinLux-cachyos/vmlinuz"
sbverify --cert "$WORK/os-mok.pem" "$WORK/mnt_ntfs/WinLux/CachyOS/boot/vmlinuz"
echo "  Stage-2 kernel on ESP + NTFS verified against per-PC winlux-os-mok.cer!"

umount "$WORK/mnt_ntfs"
umount "$WORK/mnt_esp"
losetup -d "$LOOP_DISK"
LOOP_DISK=""

# Enroll per-PC winlux-os-mok.cer into OVMF_VARS (simulating user approving MokManager on Boot 2)
virt-fw-vars \
  --input "$WORK/OVMF_VARS_SB.fd" \
  --output "$WORK/OVMF_VARS_SB2.fd" \
  --add-db "$WINLUX_OWNER_GUID" "$WORK/os-mok.pem" \
  --secure-boot

echo "=== [SB Test 6/6] Boot 2 (QEMU Secure Boot ON): Shim -> signed GRUB -> per-PC signed Stage-2 OS ==="
timeout 300 qemu-system-x86_64 \
  -machine q35,smm=on \
  $QEMU_ACCEL -m 2560 -smp 2 \
  -global driver=cfi.pflash01,property=secure,value=on \
  -drive if=pflash,format=raw,unit=0,readonly=on,file="$OVMF_CODE" \
  -drive if=pflash,format=raw,unit=1,file="$WORK/OVMF_VARS_SB2.fd" \
  -drive format=raw,file="$DISK",if=virtio \
  -nographic -no-reboot \
  | tee "$WORK/boot2.log"

grep -q "WINLUX_BOOT2_RESULT=PERSISTENT_BOOT_OK" "$WORK/boot2.log" \
  || { echo "ERROR: Secure Boot Boot 2 did not report PERSISTENT_BOOT_OK!" >&2; exit 1; }
grep -q "BOOT2_SECURE_BOOT=1" "$WORK/boot2.log" \
  || { echo "ERROR: Boot 2 did NOT run with UEFI Secure Boot ENABLED (expected BOOT2_SECURE_BOOT=1)!" >&2; exit 1; }
grep -q "BOOT2_PER_PC_MOK_OK=yes" "$WORK/boot2.log" \
  || { echo "ERROR: /etc/winlux-sb/mok.{key,crt} missing inside Stage-2 OS!" >&2; exit 1; }

echo "============================================================"
echo "  ALL UEFI SECURE BOOT ON (2-BOOT QEMU) TESTS PASSED 100%!"
echo "============================================================"
