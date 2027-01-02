#!/usr/bin/env bash
set -euo pipefail
# Builds the tiny, 100% distro-neutral WinLux ISO-to-Persistent Converter boot image
# from Alpine Linux (MIT/GPL). Produces:
#   - vmlinuz-converter
#   - initramfs-converter.img
#   - winlux-grubx64.efi
#   - SHA256SUMS.txt

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
COMMON_DIR="$REPO_ROOT/distro-builder/common"
OUT_DIR="${1:-$PWD/out-converter}"

if [[ "$EUID" -ne 0 ]]; then
  echo "ERROR: Must run as root." >&2
  exit 1
fi

mkdir -p "$OUT_DIR"
WORK="$(mktemp -d /tmp/winlux-conv-build.XXXXXX)"
cleanup() {
  set +e
  if mountpoint -q "$WORK/root/proc"; then umount -l "$WORK/root/proc"; fi
  if mountpoint -q "$WORK/root/sys";  then umount -l "$WORK/root/sys"; fi
  if mountpoint -q "$WORK/root/dev";  then umount -l "$WORK/root/dev"; fi
  rm -rf "$WORK"
}
trap cleanup EXIT

ALPINE_VER="3.21"
ALPINE_MINI_URL="https://dl-cdn.alpinelinux.org/alpine/v${ALPINE_VER}/releases/x86_64/alpine-minirootfs-${ALPINE_VER}.3-x86_64.tar.gz"
MINI_TARBALL="$(curl -fsSL "https://dl-cdn.alpinelinux.org/alpine/v${ALPINE_VER}/releases/x86_64/latest-releases.yaml" \
  | awk '/file: alpine-minirootfs-.*-x86_64\.tar\.gz/ {print $2; exit}')"
if [[ -n "$MINI_TARBALL" ]]; then
  ALPINE_MINI_URL="https://dl-cdn.alpinelinux.org/alpine/v${ALPINE_VER}/releases/x86_64/${MINI_TARBALL}"
fi

echo "=== Building WinLux Universal Converter from ${ALPINE_MINI_URL} ==="
mkdir -p "$WORK/root"
curl -fsSL "$ALPINE_MINI_URL" -o "$WORK/minirootfs.tar.gz"
tar -xzf "$WORK/minirootfs.tar.gz" -C "$WORK/root"
cp -f /etc/resolv.conf "$WORK/root/etc/resolv.conf"

mount --bind /dev  "$WORK/root/dev"
mount --bind /proc "$WORK/root/proc"
mount --bind /sys  "$WORK/root/sys"

chroot "$WORK/root" /bin/sh -euo pipefail -c '
  grep -q "/community" /etc/apk/repositories || \
    sed -n "s|/main|/community|p" /etc/apk/repositories >> /etc/apk/repositories
  apk update
  apk add --no-cache \
    linux-lts \
    busybox busybox-extras \
    util-linux blkid lsblk \
    e2fsprogs e2fsprogs-extra \
    btrfs-progs \
    ntfs-3g \
    squashfs-tools \
    fuse \
    lz4-libs xz-libs zstd-libs zlib \
    rsync \
    dosfstools \
    jq \
    efibootmgr \
    kmod \
    openssl \
    tar gzip xz zstd \
    bash
  # Build erofs-utils 1.8.5 with full LZMA + ZSTD + FUSE support (Fedora 42-45 LiveOS/squashfs.img
  # uses EROFS with LZMA + fragments; Alpine stock erofs-utils omits LZMA/ZSTD and linux-lts has CONFIG_EROFS_FS=n)
  apk add --no-cache --virtual .erofs-build \
    build-base autoconf automake libtool pkgconf curl \
    lz4-dev xz-dev zstd-dev zlib-dev util-linux-dev fuse-dev
  mkdir -p /tmp/erofs-src
  curl -fsSL https://git.kernel.org/pub/scm/linux/kernel/git/xiang/erofs-utils.git/snapshot/erofs-utils-1.8.5.tar.gz \
    | tar -xz -C /tmp/erofs-src --strip-components=1
  (
    cd /tmp/erofs-src
    ./autogen.sh
    ./configure --prefix=/usr --enable-lzma --with-libzstd --enable-fuse --disable-selinux
    make -j"$(nproc)"
    make install
  )
  rm -rf /tmp/erofs-src
  apk del .erofs-build
  apk add --no-cache sbsigntool mokutil 2>/dev/null || apk add --no-cache sbsigntool 2>/dev/null || true
  echo "EROFS & Secure Boot tool check:"
  fsck.erofs -V || true
  command -v erofsfuse fsck.erofs openssl sbsign sbverify mokutil || true
'

umount -l "$WORK/root/sys" "$WORK/root/proc" "$WORK/root/dev" || true

# Copy kernel out before pruning rootfs for initramfs
cp -f "$WORK/root/boot/vmlinuz-lts" "$OUT_DIR/vmlinuz-converter"

# Embed WinLux loop hooks inside /opt/winlux/hooks (strictly LF-normalized)
mkdir -p "$WORK/root/opt/winlux/hooks/arch" \
         "$WORK/root/opt/winlux/hooks/debian" \
         "$WORK/root/opt/winlux/hooks/fedora"
cp -f "$COMMON_DIR/winlux-loop.install" "$WORK/root/opt/winlux/hooks/arch/"
cp -f "$COMMON_DIR/winlux-loop.hook"    "$WORK/root/opt/winlux/hooks/arch/"
cp -f "$REPO_ROOT/distro-builder/debian-ubuntu/winlux-loop-initramfs.hook" "$WORK/root/opt/winlux/hooks/debian/"
cp -f "$REPO_ROOT/distro-builder/debian-ubuntu/winlux-loop-localtop.sh"    "$WORK/root/opt/winlux/hooks/debian/"
cp -f "$REPO_ROOT/distro-builder/debian-ubuntu/winlux-host-move.sh"        "$WORK/root/opt/winlux/hooks/debian/"
cp -f "$REPO_ROOT/distro-builder/fedora-nobara/95winlux-loop/module-setup.sh"      "$WORK/root/opt/winlux/hooks/fedora/"
cp -f "$REPO_ROOT/distro-builder/fedora-nobara/95winlux-loop/winlux-loop-mount.sh" "$WORK/root/opt/winlux/hooks/fedora/"
cp -f "$REPO_ROOT/distro-builder/fedora-nobara/95winlux-loop/winlux-host-move.sh"  "$WORK/root/opt/winlux/hooks/fedora/"
find "$WORK/root/opt/winlux/hooks" -type f -exec sed -i 's/\r$//' {} +

# Install /init converter entrypoint (strictly LF-normalized)
install -Dm755 "$SCRIPT_DIR/winlux-convert.sh" "$WORK/root/init"
sed -i 's/\r$//' "$WORK/root/init"

# Prune unneeded directories and heavy non-storage kernel drivers (sound, gpu, net, wireless,
# bluetooth, media, enterprise/network filesystems) so Stage-1 fits easily even on tight 100 MiB
# Windows 11 EFI System Partitions when Secure Boot is ON.
# All storage, NVMe, AHCI, VMD, USB/UAS, SD/MMC, VirtIO, HID/keyboard, loop, ntfs3, fuse,
# exfat, vfat, ext4, btrfs, squashfs, erofs, iso9660, and efivarfs modules are strictly preserved.
rm -rf "$WORK/root/boot" \
       "$WORK/root/usr/share/doc" \
       "$WORK/root/usr/share/man" \
       "$WORK/root/usr/share/info" \
       "$WORK/root/var/cache/apk/"* \
       "$WORK/root/lib/firmware"

KVER="$(ls "$WORK/root/lib/modules" | sort -V | tail -n1)"
MODROOT="$WORK/root/lib/modules/${KVER}/kernel"
for drop in \
  "$MODROOT/sound" \
  "$MODROOT/net" \
  "$MODROOT/drivers/net" \
  "$MODROOT/drivers/media" \
  "$MODROOT/drivers/bluetooth" \
  "$MODROOT/drivers/infiniband" \
  "$MODROOT/drivers/isdn" \
  "$MODROOT/drivers/staging" \
  "$MODROOT/drivers/gpu/drm/amd" \
  "$MODROOT/drivers/gpu/drm/nouveau" \
  "$MODROOT/drivers/gpu/drm/i915" \
  "$MODROOT/drivers/gpu/drm/xe" \
  "$MODROOT/drivers/gpu/drm/radeon" \
  "$MODROOT/drivers/hwmon" \
  "$MODROOT/drivers/iio" \
  "$MODROOT/drivers/leds" \
  "$MODROOT/drivers/nfc" \
  "$MODROOT/drivers/regulator" \
  "$MODROOT/drivers/thermal" \
  "$MODROOT/drivers/watchdog" \
  "$MODROOT/drivers/input/touchscreen" \
  "$MODROOT/drivers/input/joystick" \
  "$MODROOT/drivers/input/tablet" \
  "$MODROOT/drivers/atm" \
  "$MODROOT/drivers/firewire" \
  "$MODROOT/drivers/greybus" \
  "$MODROOT/drivers/memstick" \
  "$MODROOT/drivers/mtd" \
  "$MODROOT/drivers/parport" \
  "$MODROOT/drivers/pcmcia" \
  "$MODROOT/drivers/scsi/bnx2fc" \
  "$MODROOT/drivers/scsi/bnx2i" \
  "$MODROOT/drivers/scsi/cxgbi" \
  "$MODROOT/drivers/scsi/lpfc" \
  "$MODROOT/drivers/scsi/qedf" \
  "$MODROOT/drivers/scsi/qedi" \
  "$MODROOT/drivers/scsi/qla2xxx" \
  "$MODROOT/drivers/scsi/qla4xxx" \
  "$MODROOT/drivers/target" \
  "$MODROOT/fs/bcachefs" \
  "$MODROOT/fs/ceph" \
  "$MODROOT/fs/cifs" \
  "$MODROOT/fs/gfs2" \
  "$MODROOT/fs/jfs" \
  "$MODROOT/fs/nfs" \
  "$MODROOT/fs/nfsd" \
  "$MODROOT/fs/ocfs2" \
  "$MODROOT/fs/reiserfs" \
  "$MODROOT/fs/smb" \
  "$MODROOT/fs/ubifs" \
  "$MODROOT/fs/xfs"; do
  rm -rf "$drop" 2>/dev/null || true
done

# Regenerate modules.dep for the pruned module tree
chroot "$WORK/root" depmod "$KVER" || depmod -b "$WORK/root" "$KVER" || true

# Pack initramfs-converter.img (zstd-compressed cpio newc — Alpine linux-lts has CONFIG_RD_ZSTD=y)
echo "Packing initramfs-converter.img..."
(
  cd "$WORK/root"
  find . -mindepth 1 -print0 | cpio --null -ov --format=newc 2>/dev/null \
    | zstd -T0 -15 -f -o "$OUT_DIR/initramfs-converter.img"
)

# Also build standalone winlux-grubx64.efi
"$COMMON_DIR/build-efi.sh" "$OUT_DIR"

(
  cd "$OUT_DIR"
  sha256sum vmlinuz-converter initramfs-converter.img winlux-grubx64.efi > SHA256SUMS.txt
)
echo "=== Built WinLux Converter Artifacts ==="
ls -lh "$OUT_DIR"
cat "$OUT_DIR/SHA256SUMS.txt"
