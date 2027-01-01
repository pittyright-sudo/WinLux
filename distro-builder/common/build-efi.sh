#!/usr/bin/env bash
set -euo pipefail
# Builds a universal standalone GRUB UEFI loader (winlux-grubx64.efi) capable of
# booting Linux loop images AND live ISOs from NTFS, exFAT, FAT32, ext4, or btrfs.

OUT_DIR="${1:-.}"
mkdir -p "$OUT_DIR"

TMP_CFG="$(mktemp)"
TMP_SBAT="$(mktemp)"
trap 'rm -f "$TMP_CFG" "$TMP_SBAT"' EXIT

cat > "$TMP_CFG" <<'EOF'
if [ -e "${cmdpath}/grub.cfg" ]; then
    configfile "${cmdpath}/grub.cfg"
elif [ -e "${prefix}/grub.cfg" ]; then
    configfile "${prefix}/grub.cfg"
else
    search --no-floppy --file --set=winlux_esp /EFI/WinLux/grub.cfg
    if [ -n "$winlux_esp" ]; then
        configfile "($winlux_esp)/EFI/WinLux/grub.cfg"
    fi
fi
EOF

GRUB_MK="$(command -v grub-mkstandalone || command -v grub2-mkstandalone || true)"
MOD_DIR="/usr/lib/grub/x86_64-efi"

# Ubuntu 26.04 GRUB 2.14's upstream loader/efi/linux.c calls raw UEFI BS->LoadImage(), which
# only checks UEFI db (not Shim 15.8's MokList) and fails with "error: cannot load image." on
# MokManager-enrolled keys. Fedora's grub2-efi-x64-modules includes the linuxefi/shim_lock
# handover loader so MokList-signed kernels boot cleanly on every UEFI PC under Shim 15.8+.
if [[ ! -f "$MOD_DIR/linuxefi.mod" ]] && command -v docker >/dev/null 2>&1 && [[ "${WINLUX_IN_DOCKER_EFI:-0}" != "1" ]]; then
  echo "Host GRUB lacks linuxefi.mod; building MokList-compatible winlux-grubx64.efi in fedora:41 container..."
  ABS_OUT="$(cd "$OUT_DIR" && pwd)"
  ABS_SCRIPT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
  docker run --rm \
    -e WINLUX_IN_DOCKER_EFI=1 \
    -v "$ABS_OUT:/out" \
    -v "$ABS_SCRIPT:/build-efi.sh:ro" \
    fedora:41 \
    bash -euo pipefail -c '
      dnf install -y --setopt=install_weak_deps=False grub2-tools-minimal grub2-tools-extra grub2-efi-x64-modules >/dev/null
      bash /build-efi.sh /out
    '
  exit 0
fi

if [[ -z "$GRUB_MK" ]]; then
  echo "ERROR: Neither grub-mkstandalone nor grub2-mkstandalone found." >&2
  exit 127
fi

WANTED_MODS="part_gpt part_msdos fat exfat ntfs ntfscomp ext2 btrfs iso9660 loopback search search_fs_uuid search_fs_file search_label probe linux linuxefi normal configfile efi_gop font gfxterm all_video gzio xzio lzopio chain echo test"
MODULES=""
for m in $WANTED_MODS; do
  if [[ ! -d "$MOD_DIR" || -f "$MOD_DIR/${m}.mod" ]]; then
    MODULES="${MODULES:+$MODULES }$m"
  fi
done

# Embed a valid SBAT section so modern Microsoft-signed shim (15.8+) accepts winlux-grubx64.efi
# under UEFI Secure Boot (completely harmless when Secure Boot is OFF).
SBAT_ARGS=()
if "$GRUB_MK" --help 2>&1 | grep -q -- '--sbat'; then
  if [[ -f /usr/share/grub/sbat.csv ]]; then
    cp -f /usr/share/grub/sbat.csv "$TMP_SBAT"
  elif [[ -f /usr/share/grub2/sbat.csv ]]; then
    cp -f /usr/share/grub2/sbat.csv "$TMP_SBAT"
  else
    cat > "$TMP_SBAT" <<'SBAT_EOF'
sbat,1,SBAT Version,sbat,1,https://github.com/rhboot/shim/blob/main/SBAT.md
grub,4,Free Software Foundation,grub,2.12,https://www.gnu.org/software/grub/
SBAT_EOF
  fi
  SBAT_ARGS+=(--sbat="$TMP_SBAT")
fi

"$GRUB_MK" \
  --format=x86_64-efi \
  --output="$OUT_DIR/winlux-grubx64.efi" \
  --modules="$MODULES" \
  "${SBAT_ARGS[@]}" \
  "boot/grub/grub.cfg=$TMP_CFG" \
  "boot/grub2/grub.cfg=$TMP_CFG"

echo "Built standalone GRUB EFI loader: $OUT_DIR/winlux-grubx64.efi"
