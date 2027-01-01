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
if [[ -z "$GRUB_MK" ]]; then
  echo "ERROR: Neither grub-mkstandalone nor grub2-mkstandalone found." >&2
  exit 127
fi

WANTED_MODS="part_gpt part_msdos fat exfat ntfs ntfscomp ext2 btrfs iso9660 loopback search search_fs_uuid search_fs_file search_label probe linux normal configfile efi_gop font gfxterm all_video gzio xzio lzopio chain echo test"
MOD_DIR="/usr/lib/grub/x86_64-efi"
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
  "boot/grub/grub.cfg=$TMP_CFG"

echo "Built standalone GRUB EFI loader: $OUT_DIR/winlux-grubx64.efi"
