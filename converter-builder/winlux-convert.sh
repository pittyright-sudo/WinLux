#!/bin/sh
# WinLux Universal ISO-to-Persistent-Loop Converter (/init inside converter initramfs)
# Runs once on first boot, converts the user's official Linux .iso into a 100% persistent
# ext4/btrfs loop image on the Windows drive, injects winlux-loop into the distro's initramfs,
# creates the user account, rewrites ESP grub.cfg to Stage-2, and reboots into the installed OS.

export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

mount -t proc proc /proc
mount -t sysfs sysfs /sys
# Keep kernel console loglevel quiet so benign block/driver notices never flood the UI
# (full kernel messages remain readable via dmesg).
echo "2 4 1 3" > /proc/sys/kernel/printk 2>/dev/null || dmesg -n 2 2>/dev/null || true

mount -t devtmpfs devtmpfs /dev 2>/dev/null || mount -t tmpfs dev /dev
# Standard POSIX /dev symlinks (required by mkinitcpio, dracut, bash process substitution)
[ -e /dev/fd ]     || ln -sf /proc/self/fd /dev/fd
[ -e /dev/stdin ]  || ln -sf /proc/self/fd/0 /dev/stdin
[ -e /dev/stdout ] || ln -sf /proc/self/fd/1 /dev/stdout
[ -e /dev/stderr ] || ln -sf /proc/self/fd/2 /dev/stderr

mkdir -p /dev/pts /dev/shm /run /tmp /mnt/host /mnt/iso /mnt/sfs /mnt/src /mnt/target /mnt/esp
mount -t devpts devpts /dev/pts 2>/dev/null || true
mount -t tmpfs tmpfs /dev/shm 2>/dev/null || true
mount -t tmpfs tmpfs /run 2>/dev/null || true
mount -t tmpfs tmpfs /tmp 2>/dev/null || true
[ -d /sys/firmware/efi/efivars ] && mount -t efivarfs efivarfs /sys/firmware/efi/efivars 2>/dev/null || true

LOG_FILE=""
TEST_POWEROFF="0"
LOOP_DEV=""
HOST_UUID=""
CONVERT_REL=""
BACKUP_REL=""
for arg in $(cat /proc/cmdline); do
  case "$arg" in
    winlux_host_uuid=*)     HOST_UUID="${arg#winlux_host_uuid=}" ;;
    winlux_convert=*)       CONVERT_REL="$(printf '%s' "${arg#winlux_convert=}" | sed 's/%20/ /g')" ;;
    winlux_backup=*)        BACKUP_REL="$(printf '%s' "${arg#winlux_backup=}" | sed 's/%20/ /g')" ;;
    winlux_test_poweroff=1) TEST_POWEROFF="1" ;;
  esac
done

C_CYAN=""
C_YELLOW=""
C_GREEN=""
C_RED=""
C_RESET=""
if [ -t 1 ] && [ "$TEST_POWEROFF" != "1" ]; then
  C_CYAN="$(printf '\033[1;36m')"
  C_YELLOW="$(printf '\033[1;33m')"
  C_GREEN="$(printf '\033[1;32m')"
  C_RED="$(printf '\033[1;31m')"
  C_RESET="$(printf '\033[0m')"
fi

log() {
  printf '%s\n' "$*"
  if [ -n "$LOG_FILE" ]; then
    printf '%s\n' "$*" >> "$LOG_FILE" 2>/dev/null || true
  fi
}

log_color() {
  _c="$1"
  shift
  printf '%s%s%s\n' "$_c" "$*" "$C_RESET"
  if [ -n "$LOG_FILE" ]; then
    printf '%s\n' "$*" >> "$LOG_FILE" 2>/dev/null || true
  fi
}

_cleanup_mounts() {
  umount -l /mnt/target/run 2>/dev/null || true
  umount -l /mnt/target/sys 2>/dev/null || true
  umount -l /mnt/target/proc 2>/dev/null || true
  umount -l /mnt/target/dev/pts 2>/dev/null || true
  umount -l /mnt/target/dev/shm 2>/dev/null || true
  umount -l /mnt/target/dev 2>/dev/null || true
  sync
  umount /mnt/target 2>/dev/null || umount -l /mnt/target 2>/dev/null || true
  if [ -n "$LOOP_DEV" ]; then
    losetup -d "$LOOP_DEV" 2>/dev/null || true
    LOOP_DEV=""
  fi
  umount /mnt/src 2>/dev/null || umount -l /mnt/src 2>/dev/null || true
  umount /mnt/sfs 2>/dev/null || umount -l /mnt/sfs 2>/dev/null || true
  umount /mnt/iso 2>/dev/null || umount -l /mnt/iso 2>/dev/null || true
  umount /mnt/esp 2>/dev/null || umount -l /mnt/esp 2>/dev/null || true
}

fail_and_halt() {
  _err_msg="$*"
  _cleanup_mounts
  log ""
  log_color "$C_RED" "============================================================================"
  log_color "$C_RED" "  WINLUX CONVERTER ERROR: ${_err_msg}"
  log_color "$C_RED" "============================================================================"
  log ""
  log_color "$C_YELLOW" "+--------------------------------------------------------------------------+"
  log_color "$C_YELLOW" "|  COMMON ERRORS & QUICK FIXES                                             |"
  log_color "$C_YELLOW" "|  * Dirty / Hibernated NTFS : Boot Windows, run \"powercfg /h off\", run    |"
  log_color "$C_YELLOW" "|                              \"chkdsk <drive>: /f\", then full Shutdown.   |"
  log_color "$C_YELLOW" "|  * Drive not found         : Decrypt BitLocker or disable Intel VMD/RAID |"
  log_color "$C_YELLOW" "|                              (switch SATA/NVMe to AHCI in BIOS/UEFI).    |"
  log_color "$C_YELLOW" "|  * I/O read / ISO error    : Re-download the .iso & verify SHA-256; try  |"
  log_color "$C_YELLOW" "|                              a different USB port or internal drive.     |"
  log_color "$C_YELLOW" "|  * Out of disk space       : Increase Storage Size in WinLux Step 2.     |"
  log_color "$C_YELLOW" "+--------------------------------------------------------------------------+"
  if [ -n "$LOG_FILE" ] && [ -f "$LOG_FILE" ]; then
    printf '\n--- Last 20 lines of %s ---\n' "$LOG_FILE"
    tail -n 20 "$LOG_FILE" 2>/dev/null || true
    printf '%s\n' "------------------------------------------------------------"
    log "Full log saved to: $LOG_FILE"
  fi
  sync
  if [ "$TEST_POWEROFF" = "1" ]; then
    log "WINLUX_TEST_RESULT=FAIL"
    umount /mnt/host 2>/dev/null || umount -l /mnt/host 2>/dev/null || true
    sync
    poweroff -f
  fi
  printf '%s\n' "Press Enter to reboot back to Windows, or type 'sh' for a debug shell."
  read -r ans || true
  if [ "$ans" = "sh" ]; then
    exec /bin/sh
  fi
  umount /mnt/host 2>/dev/null || umount -l /mnt/host 2>/dev/null || true
  sync
  reboot -f
}

_mount_host() {
  _dev="$1"
  _mnt="$2"
  # Never force-mount dirty NTFS or delete hiberfil.sys — protect Windows data & hibernation state.
  mount -t ntfs3 -o rw,noatime,iocharset=utf8 "$_dev" "$_mnt" 2>/dev/null && return 0
  mount -t ntfs3 -o rw,noatime "$_dev" "$_mnt" 2>/dev/null && return 0
  if command -v ntfs-3g >/dev/null 2>&1; then
    modprobe fuse 2>/dev/null || true
    ntfs-3g -o rw,big_writes "$_dev" "$_mnt" 2>/dev/null && return 0
  fi
  mount -t exfat -o rw,noatime "$_dev" "$_mnt" 2>/dev/null && return 0
  mount -t vfat -o rw,noatime "$_dev" "$_mnt" 2>/dev/null && return 0
  mount -o rw,noatime "$_dev" "$_mnt" 2>/dev/null && return 0
  return 1
}

_run_unsquashfs() {
  _sfs="$1"
  _dst="$2"
  _opt="${3:-0}"
  _tmp_err="/tmp/winlux-unsquashfs.err"
  : > "$_tmp_err"
  if unsquashfs -f -d "$_dst" "$_sfs" 2> "$_tmp_err"; then
    [ -s "$_tmp_err" ] && cat "$_tmp_err" >> "$LOG_FILE" 2>/dev/null || true
    return 0
  fi
  cat "$_tmp_err" >&2
  cat "$_tmp_err" >> "$LOG_FILE" 2>/dev/null || true
  log "  Retrying unsquashfs single-threaded (-processors 1)..."
  : > "$_tmp_err"
  if unsquashfs -f -processors 1 -d "$_dst" "$_sfs" 2> "$_tmp_err"; then
    [ -s "$_tmp_err" ] && cat "$_tmp_err" >> "$LOG_FILE" 2>/dev/null || true
    return 0
  fi
  cat "$_tmp_err" >&2
  cat "$_tmp_err" >> "$LOG_FILE" 2>/dev/null || true
  if [ "$_opt" = "1" ]; then
    return 0
  fi
  _avail_kb="$(df -k "$_dst" 2>/dev/null | awk 'NR==2{print $4}' || echo "")"
  if grep -qiE 'No space left on device' "$_tmp_err" 2>/dev/null || { [ -n "$_avail_kb" ] && [ "$_avail_kb" -lt 262144 ]; }; then
    fail_and_halt "Not enough space inside the target disk image while extracting ${_sfs}. Increase Storage Size in Step 2."
  elif grep -qiE 'I/O error|Read failed|uncompress' "$_tmp_err" 2>/dev/null; then
    fail_and_halt "I/O read error while reading ${_sfs}. Run 'chkdsk <drive>: /f' in Windows, check USB/SATA cable, and verify the .iso SHA-256 checksum."
  else
    fail_and_halt "unsquashfs failed for ${_sfs}. See error output above and convert.log."
  fi
}

log_color "$C_CYAN" "============================================================================"
log_color "$C_CYAN" "  WinLux Local ISO-to-Persistent Converter"
log_color "$C_CYAN" "  Converting your official Linux .iso into a persistent OS"
log_color "$C_CYAN" "============================================================================"
log ""
log "+--------------------------------------------------------------------------+"
log_color "$C_YELLOW" "|  ONE-TIME SETUP (2-5 minutes)  -  Do not power off your PC               |"
log "|  This conversion runs ONCE. Every future boot goes straight into Linux.  |"
log "|                                                                          |"
log "|  What is happening right now:                                            |"
log "|    1. Mount Windows drive & format your Linux disk image (ext4/btrfs)    |"
log "|    2. Extract the official Linux .iso into the persistent disk image     |"
log "|    3. Configure your user account, drivers, and WinLux loop boot hooks   |"
log "|    4. Update UEFI boot files & reboot directly into your new Linux OS    |"
log "|                                                                          |"
log "|  Note: Your Windows files are untouched. Full log saves to convert.log.  |"
log "+--------------------------------------------------------------------------+"
log ""

log_color "$C_GREEN" "[1/7] Loading storage and filesystem kernel modules..."
# Load non-USB storage, filesystems, HID, and USB host controllers first so USB devices
# enumerate in /sys/bus/usb/devices before usb_storage loads.
for mod in \
  virtio_pci virtio_blk virtio_scsi vmw_pvscsi hv_storvsc \
  nvme nvme_core ahci libahci sd_mod sr_mod vmd dm_mod \
  xhci_hcd xhci_pci ehci_hcd ehci_pci ohci_hcd \
  sdhci sdhci_pci mmc_block \
  usbhid hid_generic hid_multitouch i8042 atkbd \
  loop iso9660 udf squashfs erofs overlay ext4 btrfs xfs ntfs3 fuse exfat vfat nls_utf8 nls_cp437 nls_iso8859_1 \
  efivarfs simpledrm; do
  modprobe "$mod" 2>/dev/null || true
done

# Give USB host controllers a moment to enumerate attached enclosures
sleep 1
if [ -w /sys/module/usbcore/parameters/autosuspend ]; then
  echo -1 > /sys/module/usbcore/parameters/autosuspend 2>/dev/null || true
fi

# Collect VID:PID for all attached USB Mass Storage devices (bInterfaceClass=08) and pass
# quirks=<vid>:<pid>:u to usb_storage so enclosures with buggy UAS firmware (e.g. Realtek
# RTL9210 0bda:9210, JMicron JMS583, ASMedia) bind cleanly in BOT mode instead of being
# skipped by usb_storage or resetting under heavy writes.
USB_STAGE1_QUIRKS=""
for _iface in /sys/bus/usb/devices/*:*/bInterfaceClass; do
  [ -f "$_iface" ] || continue
  [ "$(tr -d '[:space:]' < "$_iface" 2>/dev/null || true)" = "08" ] || continue
  _ifdir="$(dirname "$_iface")"
  _usbdev="${_ifdir%:*}"
  if [ -f "${_usbdev}/idVendor" ] && [ -f "${_usbdev}/idProduct" ]; then
    _v="$(tr -d '[:space:]' < "${_usbdev}/idVendor" 2>/dev/null || true)"
    _p="$(tr -d '[:space:]' < "${_usbdev}/idProduct" 2>/dev/null || true)"
    if [ -n "$_v" ] && [ -n "$_p" ]; then
      case ",${USB_STAGE1_QUIRKS}," in
        *",${_v}:${_p}:u,"*) ;;
        *) USB_STAGE1_QUIRKS="${USB_STAGE1_QUIRKS:+${USB_STAGE1_QUIRKS},}${_v}:${_p}:u" ;;
      esac
    fi
  fi
done
if [ -n "$USB_STAGE1_QUIRKS" ]; then
  log "  Binding USB storage in stable BOT mode (quirks=${USB_STAGE1_QUIRKS})..."
  modprobe usb_storage "quirks=${USB_STAGE1_QUIRKS}" 2>/dev/null || modprobe usb_storage 2>/dev/null || true
else
  modprobe usb_storage 2>/dev/null || true
fi

# Give NVMe / USB block devices a moment to settle
sleep 2

PROBE_REL="${BACKUP_REL:-$CONVERT_REL}"
[ -n "$PROBE_REL" ] || fail_and_halt "Missing winlux_convert= or winlux_backup= kernel parameter."

log_color "$C_GREEN" "[2/7] Locating Windows host partition (UUID=${HOST_UUID:-any})..."
TARGET_NORM="$(printf '%s' "$HOST_UUID" | tr '[:upper:]' '[:lower:]' | tr -d '-')"
HOST_DEV=""
i=0
while [ "$i" -lt 30 ]; do
  if [ -n "$HOST_UUID" ]; then
    HOST_DEV="$(blkid -U "$HOST_UUID" 2>/dev/null || true)"
    [ -z "$HOST_DEV" ] && HOST_DEV="$(blkid -t PARTUUID="$HOST_UUID" -o device 2>/dev/null | head -n1 || true)"
    if [ -z "$HOST_DEV" ]; then
      for cand in $(blkid -o device 2>/dev/null); do
        u_raw="$(blkid -s UUID -o value "$cand" 2>/dev/null || true)"
        u_norm="$(printf '%s' "$u_raw" | tr '[:upper:]' '[:lower:]' | tr -d '-')"
        if [ -n "$u_norm" ] && [ "$u_norm" = "$TARGET_NORM" ]; then
          HOST_DEV="$cand"
          break
        fi
      done
    fi
  fi
  [ -n "$HOST_DEV" ] && break
  sleep 0.5
  i=$((i + 1))
done

if [ -z "$HOST_DEV" ]; then
  # Safety fallback: if a USB enclosure requires UAS (no BOT alternate interface), load uas and rescan once.
  if [ -n "$USB_STAGE1_QUIRKS" ]; then
    modprobe uas 2>/dev/null || true
    sleep 2
  fi
  log "  UUID not matched directly; scanning all partitions for ${PROBE_REL}..."
  for cand in $(blkid -o device 2>/dev/null); do
    if _mount_host "$cand" /mnt/host; then
      if [ -f "/mnt/host${PROBE_REL}" ]; then
        HOST_DEV="$cand"
        break
      fi
      umount /mnt/host 2>/dev/null || true
    fi
  done
fi

[ -n "$HOST_DEV" ] || fail_and_halt "Could not cleanly mount any Windows partition containing ${PROBE_REL}. WinLux never force-mounts dirty NTFS or deletes hiberfil.sys. Disable Fast Startup (powercfg /h off), fully shut down Windows, decrypt BitLocker if enabled, and run 'chkdsk <drive>: /f'."

if ! grep -q " /mnt/host " /proc/mounts 2>/dev/null; then
  _mount_host "$HOST_DEV" /mnt/host || fail_and_halt "Refusing to force-mount ${HOST_DEV} read-write (dirty or hibernated NTFS). Boot Windows, disable Fast Startup (powercfg /h off), and run 'chkdsk <drive>: /f'."
fi

# === RESCUE BACKUP-ONLY MODE (read-only /home archive -> Windows drive) ===
if [ -n "$BACKUP_REL" ]; then
  BACKUP_JSON="/mnt/host${BACKUP_REL}"
  [ -f "$BACKUP_JSON" ] || fail_and_halt "backup.json not found at ${BACKUP_JSON}."
  BACKUP_DIR="$(dirname "$BACKUP_JSON")"
  LOG_FILE="${BACKUP_DIR}/backup.log"
  : > "$LOG_FILE" 2>/dev/null || true
  log_color "$C_CYAN" "=== WinLux Rescue Home Backup (Read-Only Mode) ==="
  B_LOOP_REL="$(jq -r '.loop_rel_path // empty' "$BACKUP_JSON")"
  B_OUT_REL="$(jq -r '.output_rel_path // empty' "$BACKUP_JSON")"
  B_EFI_DIR="$(jq -r '.efi_dir // empty' "$BACKUP_JSON")"
  B_EXCL_CACHE="$(jq -r 'if has("exclude_caches") then .exclude_caches else true end' "$BACKUP_JSON")"
  [ -n "$B_LOOP_REL" ] || fail_and_halt "backup.json missing loop_rel_path."
  [ -n "$B_OUT_REL" ]  || fail_and_halt "backup.json missing output_rel_path."
  B_LOOP_FILE="/mnt/host${B_LOOP_REL}"
  B_OUT_FILE="/mnt/host${B_OUT_REL}"
  [ -f "$B_LOOP_FILE" ] || fail_and_halt "Linux disk image not found at ${B_LOOP_FILE}."

  log "  Source IMG : ${B_LOOP_FILE} (strictly read-only)"
  log "  Output File: ${B_OUT_FILE}"
  LOOP_DEV="$(losetup -f -r --show "$B_LOOP_FILE")"
  [ -n "$LOOP_DEV" ] || fail_and_halt "losetup -r failed for ${B_LOOP_FILE}."
  if ! mount -o ro,noload "$LOOP_DEV" /mnt/target 2>> "$LOG_FILE" \
    && ! mount -o ro,norecovery "$LOOP_DEV" /mnt/target 2>> "$LOG_FILE" \
    && ! mount -o ro "$LOOP_DEV" /mnt/target 2>> "$LOG_FILE"; then
    fail_and_halt "Could not mount ${B_LOOP_FILE} read-only for backup."
  fi
  [ -d /mnt/target/home ] || fail_and_halt "No /home directory found inside ${B_LOOP_FILE}."

  mkdir -p "$(dirname "$B_OUT_FILE")"
  EXCL_ARGS=""
  if [ "$B_EXCL_CACHE" = "true" ]; then
    EXCL_ARGS="--exclude=.cache --exclude=*/.cache --exclude=*/.local/share/Trash --exclude=*.tmp"
  fi
  log_color "$C_GREEN" "  Archiving /home (zstd compressed)..."
  # shellcheck disable=SC2086
  tar -C /mnt/target/home $EXCL_ARGS -cf - . 2>> "$LOG_FILE" \
    | zstd -T0 -3 -f -o "${B_OUT_FILE}.part" 2>> "$LOG_FILE" \
    || fail_and_halt "Failed to archive /home into ${B_OUT_FILE}."
  mv -f "${B_OUT_FILE}.part" "$B_OUT_FILE"
  B_BYTES="$(stat -c%s "$B_OUT_FILE" 2>/dev/null || wc -c < "$B_OUT_FILE" || echo 0)"
  log_color "$C_GREEN" "  Backup saved: ${B_OUT_FILE} (${B_BYTES} bytes)"

  cat > "${BACKUP_DIR}/backup-done.json" <<BDONE_EOF
{
  "status": "ok",
  "output_rel_path": "${B_OUT_REL}",
  "bytes": ${B_BYTES}
}
BDONE_EOF

  # Restore pre-backup Stage-2 grub.cfg on ESP so normal Linux boot resumes
  if [ -n "$B_EFI_DIR" ]; then
    for part in $(blkid -t TYPE=vfat -o device 2>/dev/null); do
      if mount -t vfat -o rw "$part" /mnt/esp 2>/dev/null; then
        if [ -f "/mnt/esp/EFI/${B_EFI_DIR}/grub.cfg.pre-backup" ]; then
          mv -f "/mnt/esp/EFI/${B_EFI_DIR}/grub.cfg.pre-backup" "/mnt/esp/EFI/${B_EFI_DIR}/grub.cfg"
          log "  Restored /EFI/${B_EFI_DIR}/grub.cfg on ${part}"
        fi
        if [ -f "/mnt/esp/EFI/BOOT/grub.cfg.pre-backup" ]; then
          mv -f "/mnt/esp/EFI/BOOT/grub.cfg.pre-backup" "/mnt/esp/EFI/BOOT/grub.cfg"
          log "  Restored /EFI/BOOT/grub.cfg on ${part}"
        fi
        sync
        umount /mnt/esp 2>/dev/null || true
      fi
    done
  fi

  _cleanup_mounts
  sync
  umount /mnt/host 2>/dev/null || true
  log_color "$C_GREEN" "=== Home Backup Complete! Rebooting... ==="
  sleep 2
  if [ "$TEST_POWEROFF" = "1" ]; then
    poweroff -f
  else
    reboot -f
  fi
fi

CONVERT_JSON="/mnt/host${CONVERT_REL}"
[ -f "$CONVERT_JSON" ] || fail_and_halt "convert.json not found at ${CONVERT_JSON}."

INSTALL_DIR="$(dirname "$CONVERT_JSON")"
LOG_FILE="${INSTALL_DIR}/convert.log"
: > "$LOG_FILE" 2>/dev/null || true
log "Mounted host ${HOST_DEV} at /mnt/host"
log "Reading config: ${CONVERT_JSON}"

# If the Windows host partition is on a USB bus (e.g. external USB-NVMe/SATA SSD enclosure),
# capture its USB bridge VID:PID so Stage-2 Linux automatically disables UAS and USB autosuspend
# for that bridge (prevents I/O error resets on Realtek RTL9210, JMicron JMS583, etc.).
# Internal NVMe/SATA drives are completely untouched.
USB_VID_PID=""
USB_QUIRK_OPT=""
_host_base="$(basename "$HOST_DEV")"
_host_sys="$(readlink -f "/sys/class/block/${_host_base}" 2>/dev/null || true)"
case "$_host_sys" in
  */usb*)
    _dir="$_host_sys"
    while [ "$_dir" != "/" ] && [ -n "$_dir" ]; do
      if [ -f "${_dir}/idVendor" ] && [ -f "${_dir}/idProduct" ]; then
        _vid="$(tr -d '[:space:]' < "${_dir}/idVendor" 2>/dev/null || true)"
        _pid="$(tr -d '[:space:]' < "${_dir}/idProduct" 2>/dev/null || true)"
        if [ -n "$_vid" ] && [ -n "$_pid" ]; then
          USB_VID_PID="${_vid}:${_pid}"
          USB_QUIRK_OPT=" usb-storage.quirks=${USB_VID_PID}:u usbcore.autosuspend=-1"
          log "  Detected USB host bridge (${USB_VID_PID}); disabling UAS & USB autosuspend for Linux stability."
          break
        fi
      fi
      _dir="$(dirname "$_dir")"
    done
    ;;
esac

DISTRO_ID="$(jq -r '.distro_id // "linux"' "$CONVERT_JSON")"
DISTRO_NAME="$(jq -r '.distro_name // "Linux"' "$CONVERT_JSON")"
ISO_REL="$(jq -r '.iso_rel_path // empty' "$CONVERT_JSON")"
LOOP_REL="$(jq -r '.loop_rel_path // empty' "$CONVERT_JSON")"
ROOT_FS="$(jq -r '.root_fs // "ext4"' "$CONVERT_JSON")"
EFI_DIR="$(jq -r '.efi_dir // ("WinLux-" + (.distro_id // "linux"))' "$CONVERT_JSON")"
DELETE_ISO="$(jq -r '.delete_iso_after // false' "$CONVERT_JSON")"
HOST_UUID_CFG="$(jq -r '.host_uuid // empty' "$CONVERT_JSON")"
[ -n "$HOST_UUID_CFG" ] && HOST_UUID="$HOST_UUID_CFG"

USERNAME="$(jq -r '.linux.username // "linuxuser"' "$CONVERT_JSON")"
PASSWORD="$(jq -r '.linux.password // "winlux"' "$CONVERT_JSON")"
HOSTNAME="$(jq -r '.linux.hostname // "winlux-linux"' "$CONVERT_JSON")"
TIMEZONE="$(jq -r '.linux.timezone // "UTC"' "$CONVERT_JSON")"
KEYMAP="$(jq -r '.linux.keymap // "us"' "$CONVERT_JSON")"
HARDWARE_CLOCK="$(jq -r '.hardware_clock // "utc"' "$CONVERT_JSON")"
AUTOLOGIN="$(jq -r '.linux.autologin // true' "$CONVERT_JSON")"
SECURE_BOOT="$(jq -r '.secure_boot // false' "$CONVERT_JSON")"
CACHY_FIRST_BOOT="$(jq -r 'if has("cachyos_first_boot_setup") then .cachyos_first_boot_setup else true end' "$CONVERT_JSON")"
CACHY_GAMING="$(jq -r '.cachyos_install_gaming // false' "$CONVERT_JSON")"
RESTORE_REL="$(jq -r '.restore_backup_rel_path // empty' "$CONVERT_JSON")"
RESTORE_MODE="$(jq -r '.restore_mode // "subfolder"' "$CONVERT_JSON")"

[ -n "$ISO_REL" ] || fail_and_halt "convert.json missing iso_rel_path."
[ -n "$LOOP_REL" ] || fail_and_halt "convert.json missing loop_rel_path."

ISO_FILE="/mnt/host${ISO_REL}"
LOOP_FILE="/mnt/host${LOOP_REL}"
[ -f "$ISO_FILE" ] || fail_and_halt "Official ISO not found at ${ISO_FILE}."
[ -f "$LOOP_FILE" ] || fail_and_halt "Pre-allocated loop image not found at ${LOOP_FILE}."

log "  Distro    : ${DISTRO_NAME} (${DISTRO_ID})"
log "  ISO       : ${ISO_FILE}"
log "  Target IMG: ${LOOP_FILE} (${ROOT_FS})"

log_color "$C_GREEN" "[3/7] Mounting official ISO and formatting target ${ROOT_FS} image..."
mount -o loop,ro "$ISO_FILE" /mnt/iso || fail_and_halt "Failed to loop-mount ${ISO_FILE}."

LOOP_DEV="$(losetup -f --show "$LOOP_FILE")"
[ -n "$LOOP_DEV" ] || fail_and_halt "losetup failed for ${LOOP_FILE}."

# Always disable discard and lazy inode/journal zeroing so ntfs3 never sees unsupported WRITE_ZEROES requests.
LABEL="WINLUX_$(printf '%s' "$DISTRO_ID" | tr '[:lower:]' '[:upper:]' | tr -cd 'A-Z0-9_' | cut -c1-9)"
if [ "$ROOT_FS" = "btrfs" ]; then
  mkfs.btrfs -f -K -L "$LABEL" "$LOOP_DEV" >> "$LOG_FILE" 2>&1 || fail_and_halt "mkfs.btrfs failed."
  mount -o compress=zstd:1,noatime,nodiscard "$LOOP_DEV" /mnt/target || fail_and_halt "mount btrfs target failed."
else
  ROOT_FS="ext4"
  mkfs.ext4 -F -O ^orphan_file -E nodiscard,lazy_itable_init=0,lazy_journal_init=0 -L "$LABEL" "$LOOP_DEV" >> "$LOG_FILE" 2>&1 \
    || fail_and_halt "mkfs.ext4 failed."
  mount -o noatime,nodiscard,noinit_itable "$LOOP_DEV" /mnt/target || fail_and_halt "mount ext4 target failed."
fi

ROOT_UUID="$(blkid -s UUID -o value "$LOOP_DEV" 2>/dev/null || dumpe2fs -h "$LOOP_DEV" 2>/dev/null | awk '/Filesystem UUID:/ {print $3}')"
[ -n "$ROOT_UUID" ] || fail_and_halt "Could not read filesystem UUID of ${LOOP_DEV}."
log "  Formatted ${LOOP_DEV} as ${ROOT_FS} (UUID=${ROOT_UUID})"

log_color "$C_GREEN" "[4/7] Extracting official Linux root filesystem (this takes 1-2 minutes)..."
UNPACKED="0"

# Detect ostree/bootc installer-only ISOs (e.g. Bazzite / Silverblue / Kinoite) before unpacking
if [ -d /mnt/iso/ostree ] || [ -d /mnt/iso/container ] \
   || { [ -f /mnt/iso/.treeinfo ] && grep -qiE 'ostree|silverblue|kinoite|bazzite' /mnt/iso/.treeinfo 2>/dev/null; }; then
  fail_and_halt "This ISO is an immutable ostree/bootc installer image (like Bazzite/Silverblue) rather than a live desktop squashfs. Use a standard desktop ISO (CachyOS, Ubuntu, Fedora Workstation, Nobara, Linux Mint, EndeavourOS, Debian Live)."
fi

# Case 1: Fedora / Nobara LiveOS/squashfs.img (supports both SquashFS and Fedora 42+ EROFS)
if [ -f /mnt/iso/LiveOS/squashfs.img ]; then
  log "  Detected Fedora/Nobara LiveOS/squashfs.img layout"
  modprobe erofs 2>/dev/null || true
  modprobe squashfs 2>/dev/null || true
  SFS_MOUNTED="0"
  if mount -o loop,ro /mnt/iso/LiveOS/squashfs.img /mnt/sfs 2>> "$LOG_FILE"; then
    SFS_MOUNTED="1"
  elif command -v erofsfuse >/dev/null 2>&1; then
    log "  Kernel erofs mount unavailable; mounting EROFS LiveOS/squashfs.img via erofsfuse..."
    modprobe fuse 2>/dev/null || true
    if erofsfuse /mnt/iso/LiveOS/squashfs.img /mnt/sfs >> "$LOG_FILE" 2>&1; then
      SFS_MOUNTED="1"
    fi
  fi

  if [ "$SFS_MOUNTED" = "1" ]; then
    if [ -f /mnt/sfs/LiveOS/rootfs.img ]; then
      mount -o loop,ro /mnt/sfs/LiveOS/rootfs.img /mnt/src || fail_and_halt "Mount LiveOS/rootfs.img failed."
      rsync -aHAX --info=progress2 /mnt/src/ /mnt/target/ || fail_and_halt "rsync from LiveOS/rootfs.img failed (check if allocated disk size is large enough)."
      umount /mnt/src 2>/dev/null || true
    else
      rsync -aHAX --info=progress2 /mnt/sfs/ /mnt/target/ || fail_and_halt "rsync from LiveOS/squashfs.img failed (check if allocated disk size is large enough)."
    fi
    umount /mnt/sfs 2>/dev/null || fusermount -u /mnt/sfs 2>/dev/null || true
    UNPACKED="1"
  elif command -v fsck.erofs >/dev/null 2>&1; then
    log "  Mounting LiveOS/squashfs.img failed; extracting EROFS via fsck.erofs..."
    EROFS_TMP="/mnt/target/.winlux_erofs_tmp"
    rm -rf "$EROFS_TMP"
    mkdir -p "$EROFS_TMP"
    fsck.erofs --extract="$EROFS_TMP" /mnt/iso/LiveOS/squashfs.img >> "$LOG_FILE" 2>&1 \
      || fail_and_halt "fsck.erofs extraction of LiveOS/squashfs.img failed (check if allocated disk size is large enough)."
    if [ -f "${EROFS_TMP}/LiveOS/rootfs.img" ]; then
      mount -o loop,ro "${EROFS_TMP}/LiveOS/rootfs.img" /mnt/src || fail_and_halt "Mount extracted LiveOS/rootfs.img failed."
      rsync -aHAX --info=progress2 /mnt/src/ /mnt/target/ || fail_and_halt "rsync from extracted LiveOS/rootfs.img failed."
      umount /mnt/src 2>/dev/null || true
      rm -rf "$EROFS_TMP"
    else
      rm -rf "$EROFS_TMP"
      fsck.erofs --extract=/mnt/target /mnt/iso/LiveOS/squashfs.img >> "$LOG_FILE" 2>&1 \
        || fail_and_halt "fsck.erofs extraction into /mnt/target failed."
    fi
    UNPACKED="1"
  else
    fail_and_halt "Mount LiveOS/squashfs.img failed (unknown filesystem or unsupported EROFS)."
  fi
fi

# Case 2: Ubuntu 24.04+ layered casper squashfs (minimal -> minimal.standard -> minimal.standard.en)
if [ "$UNPACKED" = "0" ] && [ -f /mnt/iso/casper/minimal.squashfs ]; then
  log "  Detected Ubuntu 24.04+ layered casper squashfs layout"
  _run_unsquashfs /mnt/iso/casper/minimal.squashfs /mnt/target
  if [ -f /mnt/iso/casper/minimal.standard.squashfs ]; then
    _run_unsquashfs /mnt/iso/casper/minimal.standard.squashfs /mnt/target
  fi
  if [ -f /mnt/iso/casper/minimal.standard.en.squashfs ]; then
    _run_unsquashfs /mnt/iso/casper/minimal.standard.en.squashfs /mnt/target 1
  fi
  MOD_DIRS="$(find /mnt/target/lib/modules /mnt/target/usr/lib/modules -mindepth 1 -maxdepth 1 -type d 2>/dev/null || true)"
  if [ -z "$MOD_DIRS" ] && [ -f /mnt/iso/casper/minimal.standard.live.squashfs ]; then
    log "  Extracting kernel/modules layer from minimal.standard.live.squashfs..."
    _run_unsquashfs /mnt/iso/casper/minimal.standard.live.squashfs /mnt/target 1
  fi
  UNPACKED="1"
fi

# Case 3: Classic Casper (Ubuntu 22.04 / Linux Mint / Pop!_OS)
if [ "$UNPACKED" = "0" ] && [ -f /mnt/iso/casper/filesystem.squashfs ]; then
  log "  Detected Casper filesystem.squashfs layout"
  _run_unsquashfs /mnt/iso/casper/filesystem.squashfs /mnt/target
  UNPACKED="1"
fi

# Case 4: Arch / CachyOS / EndeavourOS / Garuda / Manjaro
if [ "$UNPACKED" = "0" ]; then
  AIROOTFS="$(find /mnt/iso -maxdepth 3 -type f -name 'airootfs.sfs' 2>/dev/null | head -n1 || true)"
  if [ -n "$AIROOTFS" ]; then
    log "  Detected Arch/CachyOS layout: ${AIROOTFS}"
    _run_unsquashfs "$AIROOTFS" /mnt/target
    UNPACKED="1"
  else
    ROOTSFS="$(find /mnt/iso -maxdepth 3 -type f -name 'rootfs.sfs' 2>/dev/null | head -n1 || true)"
    if [ -n "$ROOTSFS" ]; then
      log "  Detected Manjaro/Calamares multi-sfs layout: ${ROOTSFS}"
      _run_unsquashfs "$ROOTSFS" /mnt/target
      DESKTOPSFS="$(dirname "$ROOTSFS")/desktopfs.sfs"
      [ -f "$DESKTOPSFS" ] && _run_unsquashfs "$DESKTOPSFS" /mnt/target 1
      UNPACKED="1"
    fi
  fi
fi

# Case 5: Debian Live
if [ "$UNPACKED" = "0" ] && [ -f /mnt/iso/live/filesystem.squashfs ]; then
  log "  Detected Debian Live layout"
  _run_unsquashfs /mnt/iso/live/filesystem.squashfs /mnt/target
  UNPACKED="1"
fi

# Case 6: Generic largest .squashfs / .sfs fallback
if [ "$UNPACKED" = "0" ]; then
  BIG_SFS="$(find /mnt/iso -maxdepth 4 -type f \( -name '*.squashfs' -o -name '*.sfs' \) -exec ls -S {} + 2>/dev/null | head -n1 || true)"
  [ -n "$BIG_SFS" ] || fail_and_halt "Could not locate a squashfs root filesystem inside ${ISO_FILE}."
  log "  Detected generic squashfs: ${BIG_SFS}"
  _run_unsquashfs "$BIG_SFS" /mnt/target
  UNPACKED="1"
fi

log_color "$C_GREEN" "[5/7] Configuring kernel, initramfs (winlux-loop), and Linux account..."
mkdir -p /mnt/target/boot /mnt/target/mnt/host /mnt/target/etc \
         /mnt/target/dev /mnt/target/proc /mnt/target/sys /mnt/target/run \
         /mnt/target/tmp /mnt/target/var/tmp
chmod 1777 /mnt/target/tmp /mnt/target/var/tmp 2>/dev/null || true

# Detect kernel version from /usr/lib/modules or /lib/modules
KVER=""
for mdir in /mnt/target/usr/lib/modules /mnt/target/lib/modules; do
  if [ -d "$mdir" ]; then
    KVER="$(ls "$mdir" 2>/dev/null | sort -V | tail -n1 || true)"
    [ -n "$KVER" ] && break
  fi
done
log "  Detected kernel version in target: ${KVER:-unknown}"

# Ensure a kernel binary exists inside /mnt/target/boot/
EXISTING_VMLINUZ="$(find /mnt/target/boot -maxdepth 1 \( -type f -o -type l \) -name 'vmlinuz*' 2>/dev/null | sort -V | tail -n1 || true)"
if [ -z "$EXISTING_VMLINUZ" ]; then
  if [ -n "$KVER" ] && [ -f "/mnt/target/usr/lib/modules/${KVER}/vmlinuz" ]; then
    cp -f "/mnt/target/usr/lib/modules/${KVER}/vmlinuz" "/mnt/target/boot/vmlinuz-${KVER}"
    log "  Copied kernel from /usr/lib/modules/${KVER}/vmlinuz -> /boot/vmlinuz-${KVER}"
  elif [ -n "$KVER" ] && [ -f "/mnt/target/lib/modules/${KVER}/vmlinuz" ]; then
    cp -f "/mnt/target/lib/modules/${KVER}/vmlinuz" "/mnt/target/boot/vmlinuz-${KVER}"
    log "  Copied kernel from /lib/modules/${KVER}/vmlinuz -> /boot/vmlinuz-${KVER}"
  else
    ISO_VMLINUZ="$(find /mnt/iso -maxdepth 4 -type f -name 'vmlinuz*' 2>/dev/null | head -n1 || true)"
    if [ -n "$ISO_VMLINUZ" ]; then
      KNAME="$(basename "$ISO_VMLINUZ")"
      case "$KNAME" in
        vmlinuz) [ -n "$KVER" ] && KNAME="vmlinuz-${KVER}" ;;
      esac
      cp -f "$ISO_VMLINUZ" "/mnt/target/boot/${KNAME}"
      log "  Copied kernel from ISO: ${ISO_VMLINUZ} -> /boot/${KNAME}"
    fi
  fi
fi

# Strip live-CD installer autostart & live-only configs (without breaking SDDM themes)
for pat in calamares ubiquity anaconda liveinst ubuntu-desktop-installer ubuntu-desktop-bootstrap cachyos-live; do
  rm -f /mnt/target/etc/xdg/autostart/*${pat}*.desktop 2>/dev/null || true
  rm -f /mnt/target/home/*/Desktop/*${pat}*.desktop 2>/dev/null || true
done
# Mask Fedora/Nobara live-CD runtime services so they never reset user/GDM/SDDM back to liveuser
mkdir -p /mnt/target/etc/systemd/system
for lsvc in livesys.service livesys-late.service anaconda.service anaconda-direct.service anaconda-nm-config.service; do
  if [ -e "/mnt/target/usr/lib/systemd/system/${lsvc}" ] || [ -e "/mnt/target/etc/systemd/system/${lsvc}" ] || [ -e "/mnt/target/etc/init.d/${lsvc%.service}" ]; then
    ln -sf /dev/null "/mnt/target/etc/systemd/system/${lsvc}"
  fi
done
rm -f /mnt/target/etc/init.d/livesys /mnt/target/etc/init.d/livesys-late 2>/dev/null || true
# Disable live-ISO time-wait-sync so offline boots (including systemd.offline-updates) never stall or fail
rm -f /mnt/target/etc/systemd/system/sysinit.target.wants/systemd-time-wait-sync.service 2>/dev/null || true
rm -f /mnt/target/etc/mkinitcpio.conf.d/*archiso*.conf 2>/dev/null || true
for f in /mnt/target/etc/mkinitcpio.conf.d/*.conf; do
  [ -f "$f" ] || continue
  if grep -q 'archiso' "$f" 2>/dev/null; then
    rm -f "$f"
  fi
done
# Remove any live-ISO mkinitcpio presets (e.g. CachyOS's unowned linux.preset) that point to
# the stripped archiso.conf, otherwise 'mkinitcpio -P' fails during future kernel/system updates.
for f in /mnt/target/etc/mkinitcpio.d/*.preset; do
  [ -f "$f" ] || continue
  if grep -q 'archiso\.conf' "$f" 2>/dev/null; then
    rm -f "$f"
  fi
done
rm -f /mnt/target/etc/systemd/system/getty@tty1.service.d/autologin.conf 2>/dev/null || true
for f in /mnt/target/etc/sddm.conf.d/*.conf; do
  [ -f "$f" ] || continue
  if grep -qiE 'liveuser|Autologin' "$f" 2>/dev/null; then
    rm -f "$f"
  fi
done
rm -f /mnt/target/etc/sddm.conf.d/autologin.conf 2>/dev/null || true
# Remove live-session rules that give wheel/sudo members root without a password. The converted
# user joins those groups, and these files would override the password rule in 10-winlux.
for f in /mnt/target/etc/sudoers.d/*; do
  [ -f "$f" ] || continue
  if grep -qE '^[[:space:]]*(%wheel|%sudo|liveuser)[[:space:]].*NOPASSWD:[[:space:]]*ALL' "$f" 2>/dev/null; then
    rm -f "$f"
  fi
done
rm -f /mnt/target/etc/polkit-1/rules.d/49-nopasswd_global.rules 2>/dev/null || true
# Live-session SSH config that allows root login (the SSH service is disabled further down).
rm -f /mnt/target/etc/ssh/sshd_config.d/10-archiso.conf 2>/dev/null || true

# Disable SELinux on Fedora/Nobara loop images (unlabeled ext4)
USE_SELINUX_ZERO="0"
if [ -d /mnt/target/etc/selinux ] || [ "$DISTRO_ID" = "fedora" ] || [ "$DISTRO_ID" = "nobara" ]; then
  USE_SELINUX_ZERO="1"
  rm -f /mnt/target/etc/selinux/config
  mkdir -p /mnt/target/etc/selinux
  printf 'SELINUX=disabled\nSELINUXTYPE=targeted\n' > /mnt/target/etc/selinux/config
fi

# Write clean /etc/fstab for loop root (nodiscard prevents WRITE_ZEROES on NTFS loop;
# nodelalloc on ext4 prevents 0-byte files if an update/reboot is ever interrupted)
if [ "$ROOT_FS" = "btrfs" ]; then
  FSTAB_OPTS="rw,noatime,nodiscard,compress=zstd:1"
else
  FSTAB_OPTS="rw,noatime,nodiscard,nodelalloc"
fi
cat > /mnt/target/etc/fstab <<EOF
# Generated by WinLux Local ISO-to-Persistent Converter
UUID=${ROOT_UUID}  /  ${ROOT_FS}  ${FSTAB_OPTS}  0  1
EOF

# Write hostname, timezone, keymap
printf '%s\n' "$HOSTNAME" > /mnt/target/etc/hostname
if [ -e "/mnt/target/usr/share/zoneinfo/${TIMEZONE}" ]; then
  ln -sf "/usr/share/zoneinfo/${TIMEZONE}" /mnt/target/etc/localtime
  # Windows keeps local time in the hardware clock, but Linux assumes UTC, so each system shows the
  # wrong time after the other one ran. Same content as "timedatectl set-local-rtc 1". The launcher
  # asks for it only if TIMEZONE is the Windows timezone: a wrong one would make the clock worse.
  if [ "$HARDWARE_CLOCK" = "local" ]; then
    printf '0.0 0 0\n0\nLOCAL\n' > /mnt/target/etc/adjtime
  fi
fi
printf 'KEYMAP=%s\n' "$KEYMAP" > /mnt/target/etc/vconsole.conf

# Mount dedicated chroot virtual filesystems (arch-chroot model so mountpoint -q /dev & /dev/fd always work)
mount -t proc proc /mnt/target/proc
mount -t sysfs sysfs /mnt/target/sys
mount -t devtmpfs devtmpfs /mnt/target/dev 2>/dev/null || mount --bind /dev /mnt/target/dev
mkdir -p /mnt/target/dev/pts /mnt/target/dev/shm
mount -t devpts devpts /mnt/target/dev/pts -o mode=0620,gid=5 2>/dev/null \
  || mount -t devpts devpts /mnt/target/dev/pts 2>/dev/null || true
mount -t tmpfs tmpfs /mnt/target/dev/shm -o mode=1777 2>/dev/null || true
mount -t tmpfs tmpfs /mnt/target/run -o mode=0755 2>/dev/null || true
[ -e /mnt/target/dev/fd ]     || ln -sf /proc/self/fd /mnt/target/dev/fd
[ -e /mnt/target/dev/stdin ]  || ln -sf /proc/self/fd/0 /mnt/target/dev/stdin
[ -e /mnt/target/dev/stdout ] || ln -sf /proc/self/fd/1 /mnt/target/dev/stdout
[ -e /mnt/target/dev/stderr ] || ln -sf /proc/self/fd/2 /mnt/target/dev/stderr

# Sanity-check /dev inside chroot before invoking initramfs builders
if [ ! -e /mnt/target/dev/fd ] || [ ! -c /mnt/target/dev/null ]; then
  fail_and_halt "Chroot /dev setup failed (/dev/fd or /dev/null missing)."
fi

# Remove any pre-existing live-ISO initramfs images so we guarantee Boot 2 only uses a
# freshly generated initramfs containing winlux-loop.
rm -f /mnt/target/boot/initramfs-*.img /mnt/target/boot/initrd.img* 2>/dev/null || true

# Persist USB bridge quirks into the target OS (and its initramfs) if installed on a USB SSD
if [ -n "$USB_VID_PID" ]; then
  mkdir -p /mnt/target/etc/modprobe.d
  cat > /mnt/target/etc/modprobe.d/99-winlux-usb-quirks.conf <<EOF
# Generated by WinLux for USB host bridge ${USB_VID_PID} (prevents UAS resets under heavy writes)
options usb-storage quirks=${USB_VID_PID}:u
options usbcore autosuspend=-1
EOF
fi

# Install winlux-loop hook matching the target distro's initramfs generator and rebuild initramfs
if [ -x /mnt/target/usr/bin/mkinitcpio ] || [ -x /mnt/target/sbin/mkinitcpio ]; then
  log "  Injecting winlux-loop hook for mkinitcpio (Arch/CachyOS)..."
  mkdir -p /mnt/target/etc/initcpio/install /mnt/target/etc/initcpio/hooks /mnt/target/etc/mkinitcpio.conf.d
  cp -f /opt/winlux/hooks/arch/winlux-loop.install /mnt/target/etc/initcpio/install/winlux-loop
  cp -f /opt/winlux/hooks/arch/winlux-loop.hook    /mnt/target/etc/initcpio/hooks/winlux-loop
  chmod 644 /mnt/target/etc/initcpio/install/winlux-loop /mnt/target/etc/initcpio/hooks/winlux-loop

  # Build HOOKS dynamically from hooks present in target (intentionally NO autodetect so
  # Alpine's running converter kernel never strips target hardware/storage modules!).
  HOOK_LIST="base udev"
  for opt_hook in microcode modconf keyboard keymap block; do
    if [ -f "/mnt/target/usr/lib/initcpio/install/${opt_hook}" ] || [ -f "/mnt/target/etc/initcpio/install/${opt_hook}" ]; then
      HOOK_LIST="${HOOK_LIST} ${opt_hook}"
    fi
  done
  HOOK_LIST="${HOOK_LIST} winlux-loop filesystems"
  if [ -f "/mnt/target/usr/lib/initcpio/install/fsck" ] || [ -f "/mnt/target/etc/initcpio/install/fsck" ]; then
    HOOK_LIST="${HOOK_LIST} fsck"
  fi
  printf 'HOOKS=(%s)\n' "$HOOK_LIST" > /mnt/target/etc/mkinitcpio.conf.d/99-winlux.conf
  log "  mkinitcpio HOOKS=(${HOOK_LIST})"

  # Ensure any preset-referenced /boot/vmlinuz-* path exists before running mkinitcpio -P
  for pfile in /mnt/target/etc/mkinitcpio.d/*.preset; do
    [ -f "$pfile" ] || continue
    P_KVER="$(awk -F= '/^ALL_kver=/{gsub(/["'\'']/, "", $2); print $2; exit}' "$pfile" 2>/dev/null || true)"
    if [ -n "$P_KVER" ] && [ ! -e "/mnt/target${P_KVER}" ]; then
      SRC_K="$(find /mnt/target/boot -maxdepth 1 -type f -name 'vmlinuz*' 2>/dev/null | head -n1 || true)"
      if [ -n "$SRC_K" ]; then
        cp -f "$SRC_K" "/mnt/target${P_KVER}" 2>/dev/null || true
      fi
    fi
  done

  chroot /mnt/target /bin/sh -c '
    if ls /etc/mkinitcpio.d/*.preset >/dev/null 2>&1; then
      mkinitcpio -P || true
    fi
  ' >> "$LOG_FILE" 2>&1 || true

  BUILT_INITRD="$(find /mnt/target/boot -maxdepth 1 -type f -size +1024k -name 'initramfs-*.img' ! -name '*-fallback.img' 2>/dev/null | head -n1 || true)"
  if [ -z "$BUILT_INITRD" ] && [ -n "$KVER" ]; then
    log "  Generating explicit mkinitcpio image for ${KVER}..."
    chroot /mnt/target mkinitcpio -k "$KVER" -g "/boot/initramfs-${KVER}.img" >> "$LOG_FILE" 2>&1 \
      || fail_and_halt "mkinitcpio failed for kernel ${KVER}."
  fi
elif [ -x /mnt/target/usr/sbin/update-initramfs ] || [ -x /mnt/target/sbin/update-initramfs ]; then
  log "  Injecting winlux-loop hook for initramfs-tools (Ubuntu/Debian/Mint)..."
  mkdir -p /mnt/target/etc/initramfs-tools/hooks \
           /mnt/target/etc/initramfs-tools/scripts/local-top \
           /mnt/target/etc/initramfs-tools/scripts/local-bottom \
           /mnt/target/etc/initramfs-tools/conf.d
  cp -f /opt/winlux/hooks/debian/winlux-loop-initramfs.hook /mnt/target/etc/initramfs-tools/hooks/winlux-loop
  cp -f /opt/winlux/hooks/debian/winlux-loop-localtop.sh    /mnt/target/etc/initramfs-tools/scripts/local-top/winlux-loop
  cp -f /opt/winlux/hooks/debian/winlux-host-move.sh        /mnt/target/etc/initramfs-tools/scripts/local-bottom/winlux-host-move
  chmod 755 /mnt/target/etc/initramfs-tools/hooks/winlux-loop \
            /mnt/target/etc/initramfs-tools/scripts/local-top/winlux-loop \
            /mnt/target/etc/initramfs-tools/scripts/local-bottom/winlux-host-move
  # Force MODULES=most so initramfs-tools never strips hardware drivers based on Alpine's running kernel
  printf 'MODULES=most\n' > /mnt/target/etc/initramfs-tools/conf.d/99-winlux.conf
  for m in ntfs3 fuse exfat vfat loop; do
    grep -qx "$m" /mnt/target/etc/initramfs-tools/modules 2>/dev/null || echo "$m" >> /mnt/target/etc/initramfs-tools/modules
  done
  chroot /mnt/target /bin/sh -c 'update-initramfs -c -k all || update-initramfs -u -k all' >> "$LOG_FILE" 2>&1 \
    || fail_and_halt "update-initramfs failed."
elif [ -x /mnt/target/usr/bin/dracut ] || [ -x /mnt/target/sbin/dracut ]; then
  log "  Injecting winlux-loop module for dracut (Fedora/Nobara)..."
  mkdir -p /mnt/target/usr/lib/dracut/modules.d/95winlux-loop /mnt/target/etc/dracut.conf.d
  cp -f /opt/winlux/hooks/fedora/module-setup.sh      /mnt/target/usr/lib/dracut/modules.d/95winlux-loop/module-setup.sh
  cp -f /opt/winlux/hooks/fedora/winlux-loop-mount.sh /mnt/target/usr/lib/dracut/modules.d/95winlux-loop/winlux-loop-mount.sh
  cp -f /opt/winlux/hooks/fedora/winlux-host-move.sh  /mnt/target/usr/lib/dracut/modules.d/95winlux-loop/winlux-host-move.sh
  chmod 755 /mnt/target/usr/lib/dracut/modules.d/95winlux-loop/*.sh
  cat > /mnt/target/etc/dracut.conf.d/99-winlux.conf <<'DRACUT_EOF'
add_dracutmodules+=" winlux-loop "
add_drivers+=" ntfs3 fuse exfat vfat nls_utf8 loop ext4 btrfs nvme ahci vmd usb_storage uas sdhci_pci mmc_block virtio_blk virtio_pci virtio_scsi "
compress="zstd"
early_microcode="no"
omit_dracutmodules+=" plymouth drm bluetooth iscsi nfs fcoe cifs resume "
DRACUT_EOF
  [ -n "$KVER" ] || fail_and_halt "dracut requires a kernel version in /lib/modules."
  # Always use --no-hostonly so dracut never strips hardware drivers based on Alpine's running kernel!
  chroot /mnt/target dracut --force --no-hostonly --add winlux-loop "/boot/initramfs-${KVER}.img" "$KVER" >> "$LOG_FILE" 2>&1 \
    || fail_and_halt "dracut failed for kernel ${KVER}."
else
  fail_and_halt "Target OS has none of mkinitcpio, update-initramfs, or dracut."
fi

# Create real Linux user account, password, sudoers, and graphical autologin
log "  Provisioning Linux user '${USERNAME}'..."
chroot /mnt/target /bin/sh -s "$USERNAME" "$PASSWORD" "$AUTOLOGIN" <<'CHROOT_EOF' >> "$LOG_FILE" 2>&1
USER_NAME="$1"
USER_PASS="$2"
AUTO_LOGIN="$3"
[ -n "$USER_PASS" ] || USER_PASS="winlux"

# Remove leftover live-CD dummy user if it isn't the chosen username
if [ "$USER_NAME" != "liveuser" ] && id liveuser >/dev/null 2>&1; then
  userdel -r liveuser 2>/dev/null || true
fi

# NOTE: do not name this GROUPS. bash (/bin/sh on Arch and Fedora) reserves that name and
# silently ignores assignments, so useradd would receive -G 0 and the user would miss wheel.
USER_GROUPS=""
for g in wheel sudo video audio input network lp plugdev storage render; do
  if grep -q "^${g}:" /etc/group 2>/dev/null; then
    USER_GROUPS="${USER_GROUPS:+${USER_GROUPS},}${g}"
  fi
done

if ! id "$USER_NAME" >/dev/null 2>&1; then
  SHELL_BIN="/bin/bash"
  [ -x "$SHELL_BIN" ] || SHELL_BIN="/bin/sh"
  if [ -n "$USER_GROUPS" ]; then
    useradd -m -s "$SHELL_BIN" -G "$USER_GROUPS" "$USER_NAME"
  else
    useradd -m -s "$SHELL_BIN" "$USER_NAME"
  fi
fi

printf '%s:%s\n' "$USER_NAME" "$USER_PASS" | chpasswd

mkdir -p /etc/sudoers.d
printf '%%wheel ALL=(ALL:ALL) ALL\n%%sudo ALL=(ALL:ALL) ALL\n' > /etc/sudoers.d/10-winlux
chmod 440 /etc/sudoers.d/10-winlux

# The CachyOS live ISO ships root with an empty password, so anyone could log in as root on a
# text console. Lock it, but only if the user can use sudo, or nobody could become root.
if grep -q '^root::' /etc/shadow && id -nG "$USER_NAME" | tr ' ' '\n' | grep -qxE 'wheel|sudo'; then
  passwd -l root
fi

if command -v systemctl >/dev/null 2>&1; then
  for svc in NetworkManager.service bluetooth.service sddm.service gdm.service gdm3.service lightdm.service; do
    systemctl enable "$svc" 2>/dev/null || true
  done
  # The CachyOS live ISO starts SSH with password login on. Users can turn it back on themselves.
  for svc in sshd.service sshd.socket ssh.service ssh.socket; do
    systemctl disable "$svc" 2>/dev/null || true
  done
  # Prevent periodic fstrim from sending unsupported DISCARD/WRITE_ZEROES to NTFS loop files
  systemctl mask fstrim.timer 2>/dev/null || true
fi

if [ "$AUTO_LOGIN" = "true" ]; then
  # SDDM autologin
  if [ -d /etc/sddm.conf.d ] || [ -x /usr/bin/sddm ]; then
    mkdir -p /etc/sddm.conf.d
    SESS=""
    for p in plasma plasmawayland gnome gnome-wayland gnome-xorg cinnamon xfce; do
      if [ -f "/usr/share/wayland-sessions/${p}.desktop" ] || [ -f "/usr/share/xsessions/${p}.desktop" ]; then
        SESS="$p"; break
      fi
    done
    [ -n "$SESS" ] || SESS="plasma"
    printf '[Autologin]\nUser=%s\nSession=%s\n' "$USER_NAME" "$SESS" > /etc/sddm.conf.d/20-winlux-autologin.conf
  fi
  # GDM / GDM3 autologin
  for gdmdir in /etc/gdm /etc/gdm3; do
    if [ -d "$gdmdir" ]; then
      CONF="${gdmdir}/custom.conf"
      [ -f "$CONF" ] || printf '[daemon]\n' > "$CONF"
      grep -vE '^\s*#?\s*(AutomaticLoginEnable|AutomaticLogin)\s*=' "$CONF" > "${CONF}.tmp" || true
      awk -v u="$USER_NAME" '
        { print }
        /^\[daemon\]/ && !done { print "AutomaticLoginEnable=True"; print "AutomaticLogin=" u; done=1 }
      ' "${CONF}.tmp" > "$CONF"
      rm -f "${CONF}.tmp"
    fi
  done
  # LightDM autologin (Linux Mint / Xfce)
  if [ -d /etc/lightdm ]; then
    mkdir -p /etc/lightdm/lightdm.conf.d
    printf '[Seat:*]\nautologin-user=%s\nautologin-user-timeout=0\n' "$USER_NAME" \
      > /etc/lightdm/lightdm.conf.d/20-winlux-autologin.conf
  fi
fi
CHROOT_EOF

chroot /mnt/target id "$USERNAME" >/dev/null 2>&1 \
  || fail_and_halt "Failed to create Linux user '${USERNAME}' inside converted OS."

# Stage optional post-install script if configured in convert.json
PI_REL="$(jq -r '.post_install.relative_path // empty' "$CONVERT_JSON")"
if [ -n "$PI_REL" ] && [ -f "${INSTALL_DIR}/${PI_REL}" ]; then
  PI_NAME="$(jq -r '.post_install.filename // "post-install.sh"' "$CONVERT_JSON")"
  PI_INTERP="$(jq -r '.post_install.interpreter // "bash"' "$CONVERT_JSON")"
  PI_RUNAS="$(jq -r '.post_install.run_as // "user"' "$CONVERT_JSON")"
  PI_AUTO="$(jq -r '.post_install.auto_run // true' "$CONVERT_JSON")"
  mkdir -p /mnt/target/usr/local/share/winlux/post-install /mnt/target/usr/local/bin
  tr -d '\r' < "${INSTALL_DIR}/${PI_REL}" > "/mnt/target/usr/local/share/winlux/post-install/${PI_NAME}"
  chmod 755 "/mnt/target/usr/local/share/winlux/post-install/${PI_NAME}"
  cat > /mnt/target/usr/local/bin/winlux-run-postinstall <<PI_EOF
#!/usr/bin/env sh
exec ${PI_INTERP} "/usr/local/share/winlux/post-install/${PI_NAME}" "\$@"
PI_EOF
  chmod 755 /mnt/target/usr/local/bin/winlux-run-postinstall
  if [ "$PI_AUTO" = "true" ] && [ "$PI_RUNAS" = "root" ]; then
    mkdir -p /mnt/target/etc/systemd/system
    cat > /mnt/target/etc/systemd/system/winlux-postinstall.service <<SVC_EOF
[Unit]
Description=WinLux Post-Install Script (${PI_NAME})
After=network-online.target
Wants=network-online.target
ConditionPathExists=!/var/lib/winlux/postinstall-done
[Service]
Type=oneshot
ExecStart=/bin/sh -c '/usr/local/bin/winlux-run-postinstall && mkdir -p /var/lib/winlux && touch /var/lib/winlux/postinstall-done'
[Install]
WantedBy=multi-user.target
SVC_EOF
    chroot /mnt/target systemctl enable winlux-postinstall.service 2>/dev/null || true
  fi
fi

# Optional Home Backup Restore (user data only; never touches /etc, /usr, or /boot)
if [ -n "$RESTORE_REL" ] && [ -f "/mnt/host${RESTORE_REL}" ]; then
  RESTORE_FILE="/mnt/host${RESTORE_REL}"
  if [ "$RESTORE_MODE" = "direct" ]; then
    RESTORE_DST="/mnt/target/home/${USERNAME}"
  else
    RESTORE_DST="/mnt/target/home/${USERNAME}/WinLux-Restored"
  fi
  log "  Restoring user home backup ${RESTORE_REL} -> ${RESTORE_DST} (mode=${RESTORE_MODE})..."
  mkdir -p "$RESTORE_DST"
  FIRST_ENTRY="$(zstd -dc "$RESTORE_FILE" 2>/dev/null | tar -tf - 2>/dev/null | awk 'NF && $0 != "." && $0 != "./" {print; exit}')"
  STRIP_N="0"
  case "$FIRST_ENTRY" in
    ./*/*) STRIP_N="2" ;;
    ./*)   STRIP_N="2" ;;
    */*)   STRIP_N="1" ;;
  esac
  if [ "$STRIP_N" -gt 0 ]; then
    zstd -dc "$RESTORE_FILE" 2>> "$LOG_FILE" | tar -C "$RESTORE_DST" --strip-components="$STRIP_N" -xf - 2>> "$LOG_FILE" \
      || log "  WARNING: partial error while extracting home backup (check convert.log)."
  else
    zstd -dc "$RESTORE_FILE" 2>> "$LOG_FILE" | tar -C "$RESTORE_DST" -xf - 2>> "$LOG_FILE" \
      || log "  WARNING: partial error while extracting home backup (check convert.log)."
  fi
  chroot /mnt/target chown -R "${USERNAME}:${USERNAME}" "/home/${USERNAME}" 2>> "$LOG_FILE" || true
  log "  Home backup restore completed."
fi

# CachyOS: the live ISO lacks apps, updater, app store, GPU driver setup, and optional gaming tools
# that the online installer adds, and the converter has no network. Offer to add them after the
# first login. Everything is only downloaded while the system runs, then installed during a restart
# via systemd.offline-updates(7): replacing GPU drivers under a running system can make the next
# login hang (e.g. NVIDIA). Honors Step 2 UI toggles (cachyos_first_boot_setup & cachyos_install_gaming).
if grep -q '^ID=cachyos$' /mnt/target/etc/os-release 2>/dev/null && [ -x /mnt/target/usr/bin/pacman ] && [ "$CACHY_FIRST_BOOT" = "true" ]; then
  log "  Staging CachyOS offline-update setup (essentials=${CACHY_FIRST_BOOT}, gaming=${CACHY_GAMING})..."
  mkdir -p /mnt/target/usr/local/bin /mnt/target/usr/local/sbin /mnt/target/etc/polkit-1/rules.d \
    /mnt/target/etc/xdg/autostart /mnt/target/usr/local/share/applications \
    /mnt/target/etc/systemd/system/system-update.target.wants \
    /mnt/target/var/lib/winlux/cachyos-setup

  printf 'INSTALL_GAMING=%s\n' "$CACHY_GAMING" > /mnt/target/var/lib/winlux/cachyos-setup/config

  cat > /mnt/target/usr/local/sbin/winlux-cachyos-setup <<'CACHY_EOF'
#!/bin/bash
# Adds what the CachyOS installer would have: updates, essentials, chwd drivers, and optional gaming stack.
#   download  fetch everything into a separate pacman DB without changing the running system
#   restart   restart into systemd's offline update mode, which runs "install"
#   install   install the downloaded packages offline, then restart
# Log: /var/log/winlux-cachyos-setup.log
set -euo pipefail

STATE=/var/lib/winlux/cachyos-setup
DB=$STATE/db                    # separate pacman database, so a download never causes a partial upgrade
STATUS=$STATE/status            # ready, done or failed
FLAG=/system-update             # see systemd.offline-updates(7)
INSTALL_GAMING=false
if [ -f "$STATE/config" ]; then
  # shellcheck disable=SC1091
  source "$STATE/config"
fi
CORE_PACKAGES="cachyos-packageinstaller chwd"
if [ -f /etc/winlux-sb/mok.key ]; then
  CORE_PACKAGES="$CORE_PACKAGES sbsigntools"
fi
EXTRA_PACKAGES="octopi cachy-update plasma-systemmonitor"
if [ "${INSTALL_GAMING:-false}" = "true" ]; then
  EXTRA_PACKAGES="$EXTRA_PACKAGES cachyos-gaming-meta cachyos-gaming-applications"
fi
mkdir -p "$DB"
exec > >(tee -a /var/log/winlux-cachyos-setup.log) 2>&1
echo "=== $1 $(date) (gaming=${INSTALL_GAMING:-false}) ==="

installed() { LC_ALL=C ls /var/lib/pacman/local | sha256sum; }

# Packages chwd will want for this PC. As a normal user, chwd only prints the profiles it would use.
driver_packages() {
  local name file
  runuser -u nobody -- env LC_ALL=C chwd --autoconfigure 2>&1 | grep -oP "Using profile '\K[^']+" | sort -u |
  while read -r name; do
    file="$(grep -lF "[$name]" /var/lib/chwd/db/*/*/profiles.toml | head -n1)"
    lua - "$name" "$file" <<'LUA'
_TEST = true
local chwd = dofile("/var/lib/chwd/scripts/chwd")
local packages, hooks = chwd.get_profile(chwd.parse_profiles(arg[2]), arg[1])
print(packages or "")
if hooks.conditional_packages ~= "" then
  print((io.popen(hooks.conditional_packages):read("a")))
end
LUA
  done | xargs
}

# Keep only optional packages/groups present in the synced repos so one renamed package never breaks setup.
resolve_extras() {
  local pkg out=""
  for pkg in $EXTRA_PACKAGES; do
    if pacman --dbpath "$DB" -Si "$pkg" >/dev/null 2>&1 || pacman --dbpath "$DB" -Sg "$pkg" >/dev/null 2>&1; then
      out="$out $pkg"
    else
      echo "[WARN] Optional package not found in synced repos, skipping: $pkg"
    fi
  done
  printf '%s\n' "$out" | xargs
}

# Report "bytes downloaded, bytes in total" for the progress window.
track_progress() {
  local start now
  start="$(du -sb /var/cache/pacman/pkg | cut -f1)"
  while sleep 1; do
    now="$(du -sb /var/cache/pacman/pkg 2>/dev/null | cut -f1)" || true
    echo "$((${now:-$start} - start)) $1" > "$STATE/progress.new"
    mv -f "$STATE/progress.new" "$STATE/progress"
  done
}

# A normal restart goes to Windows, so ask the firmware for this Linux again.
boot_linux_next() {
  local current
  current="$(efibootmgr | awk '/^BootCurrent:/ {print $2}')" || true
  if [ -n "$current" ]; then efibootmgr -q -n "$current" || true; fi
}

case "$1" in
  download)
    rm -f "$STATUS" "$STATE/progress" "$STATE/extra-packages"
    if [ -e /var/lib/pacman/db.lck ]; then echo "Another package manager is running."; exit 1; fi
    timeout 300 cachyos-rate-mirrors || echo "Mirror ranking failed, using the current mirrors."
    ln -sfn /var/lib/pacman/local "$DB/local"
    # New signing keys are needed to check the other packages. Install them with the real database,
    # because pacman replaces the "local" link when it installs anything through $DB.
    pacman --dbpath "$DB" -Syw --noconfirm --needed archlinux-keyring cachyos-keyring
    pacman --dbpath "$DB" -Sp --needed --print-format /var/cache/pacman/pkg/%f archlinux-keyring cachyos-keyring |
      xargs -r pacman -U --noconfirm --needed
    drivers="$(driver_packages || true)"
    echo "Driver packages: ${drivers:-none}"
    resolved_extras="$(resolve_extras)"
    printf '%s\n' "$resolved_extras" > "$STATE/extra-packages"
    echo "Optional packages: ${resolved_extras:-none}"
    # shellcheck disable=SC2086
    total="$(pacman --dbpath "$DB" -Sup --noconfirm --needed --print-format %s $CORE_PACKAGES $resolved_extras $drivers | awk '{ t += $1 } END { printf "%d", t }')"
    track_progress "$total" &
    tracker=$!
    trap 'kill $tracker 2>/dev/null || true' EXIT
    # shellcheck disable=SC2086
    pacman --dbpath "$DB" -Suw --noconfirm --needed $CORE_PACKAGES $resolved_extras $drivers
    installed > "$STATE/winlux-base"
    echo ready > "$STATUS"
    ;;
  restart)
    [ "$(cat "$STATUS")" = ready ]
    ln -sfn "$STATE" "$FLAG"
    boot_linux_next
    systemctl --no-block reboot
    ;;
  install)
    rm -f "$FLAG"               # first, so that a failure can't loop
    boot_linux_next
    echo failed > "$STATUS"     # until proven otherwise
    trap 'if [ -x /usr/local/sbin/winlux-sync-boot ]; then /usr/local/sbin/winlux-sync-boot || true; fi; sync' EXIT
    chvt 1 || true
    # Keep the message at the top of the screen while the package output scrolls below it.
    printf '\033[2J\033[H\n  Finishing CachyOS setup. This takes a few minutes.\n  Do not turn off the PC. It will restart by itself.\n\n\033[6r\033[6H' > /dev/tty1
    if [ "$(installed)" != "$(cat "$STATE/winlux-base")" ]; then
      echo "Packages changed since the download, so it must be repeated."; exit 1
    fi
    if [ -e /var/lib/pacman/db.lck ] && ! pgrep -x pacman >/dev/null 2>&1; then
      rm -f /var/lib/pacman/db.lck
    fi
    # The normal repositories, but read from the databases that were already downloaded.
    awk -v server="Server = file://$DB/sync" '
      /^\[/ { options = ($0 == "[options]"); print; if (!options) print server; next }
      options || /^SigLevel/' /etc/pacman.conf > "$STATE/pacman.conf"
    # shellcheck disable=SC2086
    pacman --config "$STATE/pacman.conf" -Syu --noconfirm --needed $CORE_PACKAGES
    sync
    extras="$(cat "$STATE/extra-packages" 2>/dev/null || true)"
    if [ -n "$extras" ]; then
      # shellcheck disable=SC2086
      if ! pacman --config "$STATE/pacman.conf" -S --noconfirm --needed $extras; then
        echo "[WARN] Batch install of optional apps failed; retrying individually..."
        for pkg in $extras; do
          pacman --config "$STATE/pacman.conf" -S --noconfirm --needed "$pkg" \
            || echo "[WARN] Skipped optional package: $pkg"
        done
      fi
      sync
    fi
    if chwd --autoconfigure --pmconfig "$STATE/pacman.conf"; then
      echo done > "$STATUS"
      rm -rf "$DB" /etc/polkit-1/rules.d/49-winlux-cachyos-setup.rules \
        /usr/local/share/applications/winlux-cachyos-setup.desktop
    fi
    # Safety net: if a kernel upgrade left /boot without an initramfs, regenerate before syncing.
    if ! ls /boot/initramfs-*.img >/dev/null 2>&1 && command -v mkinitcpio >/dev/null 2>&1; then
      mkinitcpio -P || true
    fi
    # Driver-only changes rebuild the initramfs without triggering the WinLux pacman hook.
    if [ -x /usr/local/sbin/winlux-sync-boot ]; then /usr/local/sbin/winlux-sync-boot || true; fi
    sync
    ;;
esac
echo "=== $1 finished"
CACHY_EOF

  # Runs at login and from the app menu, as the user.
  cat > /mnt/target/usr/local/bin/winlux-cachyos-setup-prompt <<'CACHY_EOF'
#!/bin/sh
STATE=/var/lib/winlux/cachyos-setup
STATUS=$STATE/status
BASE=$STATE/winlux-base
SEEN="${XDG_STATE_HOME:-$HOME/.local/state}/winlux-cachyos-setup-seen"
INSTALL_GAMING=false
[ -f "$STATE/config" ] && . "$STATE/config"

EXTRA_DESC="an app store, updater, and system monitor"
[ "$INSTALL_GAMING" = "true" ] && EXTRA_DESC="gaming support, an app store, updater, and system monitor"

notify() { notify-send -a "CachyOS setup" -i system-software-update "$@"; }
# ask BUTTON TITLE TEXT: stays on screen until answered
ask() { [ "$(notify -u critical -A "yes=$1" -A "later=Later" "$2" "$3")" = yes ]; }

ask_restart() {
  ask "Restart and finish" "CachyOS setup is ready to install" \
    "Save your work first. The PC restarts, installs for a few minutes, then restarts again." || exit 0
  systemctl --no-ask-password --no-block start winlux-cachyos-restart.service
  exit 0
}

case "$(cat "$STATUS" 2>/dev/null)" in
  done)
    [ -e "$SEEN" ] && exit 0
    mkdir -p "${SEEN%/*}" && touch "$SEEN"
    notify -u critical "CachyOS setup is complete" "Updates, drivers, and essential apps are ready to use."
    exit 0 ;;
  ready)
    if [ -f "$BASE" ] && [ "$(LC_ALL=C ls /var/lib/pacman/local 2>/dev/null | sha256sum)" = "$(cat "$BASE" 2>/dev/null)" ]; then
      ask_restart
    fi
    ask "Set up now" "Finish setting up CachyOS" \
      "Packages changed since the last download. Download updates, graphics drivers, and ${EXTRA_DESC} again?" || exit 0 ;;
  failed)
    ask "Try again" "CachyOS setup did not finish" \
      "You can try again now or later. Details are in /var/log/winlux-cachyos-setup.log" || exit 0 ;;
  *)
    ask "Set up now" "Finish setting up CachyOS" \
      "Adds updates, graphics drivers, and ${EXTRA_DESC}. Downloads about 2-3 GB, then asks before restarting." || exit 0 ;;
esac

until /usr/local/bin/winlux-cachyos-setup-download; do
  ask "Try again" "The download did not finish" "Check your internet connection, then try again." || exit 0
done
ask_restart
CACHY_EOF

  cat > /mnt/target/usr/local/bin/winlux-cachyos-setup-download <<'CACHY_EOF'
#!/usr/bin/python3
"""Runs the download and shows its progress. Closing the window does not stop the download."""
import subprocess, sys, time

START = ["systemctl", "--no-ask-password", "start", "winlux-cachyos-download.service"]
PROGRESS = "/var/lib/winlux/cachyos-setup/progress"
try:
    import gi
    gi.require_version("Gtk", "3.0")
    from gi.repository import GLib, Gtk
    if not Gtk.init_check()[0]:
        raise RuntimeError("no display")
except Exception:  # the download matters more than the window
    subprocess.run(["notify-send", "-a", "CachyOS setup", "Downloading CachyOS setup",
                    "You can keep using the PC. You will be asked before it restarts."])
    sys.exit(subprocess.call(START))

job = subprocess.Popen(START)
samples = []  # (time, bytes) of the last 10 seconds, for the speed

GLib.set_prgname("winlux-cachyos-setup")
window = Gtk.Window(title="CachyOS setup", icon_name="system-software-update", resizable=False, border_width=20)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
title = Gtk.Label(xalign=0)
title.set_markup("<big><b>Downloading updates and drivers</b></big>")
bar = Gtk.ProgressBar(show_text=True, text="")
bar.set_size_request(440, -1)
detail = Gtk.Label(label="Finding the fastest servers...", xalign=0)
hint = Gtk.Label(label="You can keep using the PC, or close this window. The download continues,\n"
                       "and you will be asked before the PC restarts.", xalign=0)
for widget in (title, bar, detail, hint):
    box.pack_start(widget, False, False, 0)
window.add(box)
window.connect("delete-event", lambda *_: window.hide() or True)


def time_left(seconds):
    return "less than a minute left" if seconds < 60 else f"about {round(seconds / 60)} min left"


def update():
    if job.poll() is not None:
        Gtk.main_quit()
        return False
    try:
        with open(PROGRESS) as f:
            done, total = map(int, f.read().split())
    except (OSError, ValueError):
        bar.pulse()
        return True
    if done >= total:
        bar.set_fraction(1)
        bar.set_text("100%")
        detail.set_text("Checking the downloaded packages...")
        return True
    now = time.monotonic()
    samples.append((now, done))
    while now - samples[0][0] > 10:
        samples.pop(0)
    elapsed = now - samples[0][0]
    speed = (done - samples[0][1]) / elapsed if elapsed > 3 else 0
    text = f"{done / 1e9:.2f} of {total / 1e9:.2f} GB"
    if speed > 0:
        text += f"  -  {speed / 1e6:.1f} MB/s  -  {time_left((total - done) / speed)}"
    elif elapsed > 3:
        text += "  -  waiting for the server"
    bar.set_fraction(done / total)
    bar.set_text(f"{100 * done // total}%")
    detail.set_text(text)
    return True


GLib.timeout_add(500, update)
window.show_all()
Gtk.main()
sys.exit(job.returncode)
CACHY_EOF
  chmod 755 /mnt/target/usr/local/sbin/winlux-cachyos-setup /mnt/target/usr/local/bin/winlux-cachyos-setup-*

  cat > /mnt/target/etc/systemd/system/winlux-cachyos-download.service <<'CACHY_EOF'
[Unit]
Description=Download CachyOS updates and drivers (WinLux)
After=pacman-init.service

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/winlux-cachyos-setup download
CACHY_EOF
  cat > /mnt/target/etc/systemd/system/winlux-cachyos-restart.service <<'CACHY_EOF'
[Unit]
Description=Restart to install CachyOS updates and drivers (WinLux)

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/winlux-cachyos-setup restart
CACHY_EOF
  cat > /mnt/target/etc/systemd/system/winlux-cachyos-install.service <<'CACHY_EOF'
[Unit]
Description=Install CachyOS updates and drivers (WinLux)
# Other tools use this mode too. Only run when the flag points to our download.
ConditionPathExists=/system-update/winlux-base
DefaultDependencies=no
Requires=sysinit.target
Wants=pacman-init.service
After=sysinit.target system-update-pre.target pacman-init.service
Before=shutdown.target system-update.target
SuccessAction=reboot
FailureAction=reboot

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/winlux-cachyos-setup install
# Show progress on screen. The boot console is not always the monitor.
StandardOutput=tty
TTYPath=/dev/tty1
TTYReset=yes
TimeoutStartSec=1h
TimeoutStopSec=5min
CACHY_EOF
  ln -sf ../winlux-cachyos-install.service /mnt/target/etc/systemd/system/system-update.target.wants/

  # Let the person at the PC start these two services without a password, and nothing else.
  cat > /mnt/target/etc/polkit-1/rules.d/49-winlux-cachyos-setup.rules <<'CACHY_EOF'
polkit.addRule(function(action, subject) {
  var unit = action.lookup("unit");
  if (action.id == "org.freedesktop.systemd1.manage-units" && action.lookup("verb") == "start" &&
      (unit == "winlux-cachyos-download.service" || unit == "winlux-cachyos-restart.service") &&
      subject.local && subject.active) {
    return polkit.Result.YES;
  }
});
CACHY_EOF

  CACHY_COMMENT="Add updates, graphics drivers, an app store, updater, and system monitor"
  if [ "$CACHY_GAMING" = "true" ]; then
    CACHY_COMMENT="Add updates, graphics drivers, gaming support, an app store, updater, and system monitor"
  fi
  cat > /mnt/target/usr/local/share/applications/winlux-cachyos-setup.desktop <<CACHY_EOF
[Desktop Entry]
Type=Application
Name=Finish CachyOS setup
Comment=${CACHY_COMMENT}
Exec=/usr/local/bin/winlux-cachyos-setup-prompt
Icon=system-software-update
Categories=System;
CACHY_EOF
  sed '/^Categories=/d' /mnt/target/usr/local/share/applications/winlux-cachyos-setup.desktop \
    > /mnt/target/etc/xdg/autostart/winlux-cachyos-setup.desktop
fi

# Scrub plaintext password from convert.json on the Windows drive immediately
jq 'if .linux then del(.linux.password) else . end' "$CONVERT_JSON" > "${CONVERT_JSON}.tmp" 2>/dev/null \
  && mv -f "${CONVERT_JSON}.tmp" "$CONVERT_JSON" || true

# Clean temporary build artifacts from target /tmp & /var/tmp
rm -rf /mnt/target/tmp/mkinitcpio.* /mnt/target/var/tmp/dracut.* 2>/dev/null || true

# Install automatic kernel-update sync helper so future pacman/apt/dnf kernel updates keep
# ${INSTALL_DIR}/boot/vmlinuz & initramfs.img in sync with /boot inside Linux. It also picks the
# kernel for this first boot, so both always follow the same rule.
INSTALL_REL="${INSTALL_DIR#/mnt/host}"
mkdir -p /mnt/target/usr/local/sbin
cat > /mnt/target/usr/local/sbin/winlux-sync-boot <<SYNC_EOF
#!/bin/sh
# Copies the newest installed kernel and its own initramfs to the WinLux folder GRUB boots from.
#   --find ROOT   only print the two files it would pick below ROOT
HOST_BOOT="/mnt/host${INSTALL_REL}/boot"
EFI_DIR_NAME="${EFI_DIR}"
SYNC_EOF
cat >> /mnt/target/usr/local/sbin/winlux-sync-boot <<'SYNC_EOF'

# Versions come from the modules folders, because file names do not sort by version:
# vmlinuz-linux-cachyos-lts (6.18) sorts after vmlinuz-linux-cachyos (7.3). A kernel without its own
# initramfs is skipped, as in the middle of an update.
find_boot_files() {
  root="$1"
  for version in $(ls "$root/usr/lib/modules" "$root/lib/modules" 2>/dev/null | grep '^[0-9]' | sort -rVu); do
    # Arch names the files after the package (pkgbase), other distros after the version
    package="$(cat "$root/usr/lib/modules/$version/pkgbase" 2>/dev/null || true)"
    for name in $package "$version"; do
      [ -s "$root/boot/vmlinuz-$name" ] || continue
      for initrd in "initramfs-$name.img" "initrd.img-$name" "initrd-$name"; do
        [ -s "$root/boot/$initrd" ] || continue
        printf '%s\n' "$root/boot/vmlinuz-$name" "$root/boot/$initrd"
        return 0
      done
    done
  done
  # Unusual file names: take the last of each by name
  kernel="$(find "$root/boot" -maxdepth 1 \( -type f -o -type l \) -name 'vmlinuz*' ! -name '*rescue*' 2>/dev/null | sort -V | tail -n1)"
  initrd="$(find "$root/boot" -maxdepth 1 \( -type f -o -type l \) \( -name 'initramfs*' -o -name 'initrd*' \) ! -name '*fallback*' ! -name '*rescue*' 2>/dev/null | sort -V | tail -n1)"
  [ -n "$kernel" ] && [ -n "$initrd" ] || return 1
  printf '%s\n' "$kernel" "$initrd"
}

if [ "${1:-}" = "--find" ]; then
  find_boot_files "${2%/}"
  exit
fi

[ -d "$HOST_BOOT" ] || exit 0
files="$(find_boot_files "")" || exit 0
kernel="$(printf '%s\n' "$files" | sed -n 1p)"
initrd="$(printf '%s\n' "$files" | sed -n 2p)"
# Rename only after both copies worked, so a full disk can't leave a half-written or mismatched pair
if cp -fL "$kernel" "$HOST_BOOT/vmlinuz.new" && cp -fL "$initrd" "$HOST_BOOT/initramfs.img.new"; then
  if [ -f /etc/winlux-sb/mok.key ] && [ -f /etc/winlux-sb/mok.crt ] && command -v sbsign >/dev/null 2>&1; then
    if sbsign --key /etc/winlux-sb/mok.key --cert /etc/winlux-sb/mok.crt --output "$HOST_BOOT/vmlinuz.signed" "$HOST_BOOT/vmlinuz.new" >/dev/null 2>&1; then
      mv -f "$HOST_BOOT/vmlinuz.signed" "$HOST_BOOT/vmlinuz.new"
    else
      rm -f "$HOST_BOOT/vmlinuz.signed"
    fi
  fi
  sync
  mv -f "$HOST_BOOT/vmlinuz.new" "$HOST_BOOT/vmlinuz"
  mv -f "$HOST_BOOT/initramfs.img.new" "$HOST_BOOT/initramfs.img"
  # Under UEFI Secure Boot (GRUB 2.14 Lockdown), GRUB boots vmlinuz & initramfs.img from the
  # FAT32 ESP rather than NTFS. Keep /EFI/${EFI_DIR_NAME}/vmlinuz & initramfs.img in sync too.
  if [ -n "${EFI_DIR_NAME:-}" ]; then
    _sync_esp_dir() {
      _dir="$1"
      [ -f "$_dir/vmlinuz" ] || [ -f /etc/winlux-sb/mok.key ] || return 1
      if cp -f "$HOST_BOOT/vmlinuz" "$_dir/vmlinuz.new" && cp -f "$HOST_BOOT/initramfs.img" "$_dir/initramfs.img.new"; then
        sync
        mv -f "$_dir/vmlinuz.new" "$_dir/vmlinuz"
        mv -f "$_dir/initramfs.img.new" "$_dir/initramfs.img"
        sync
        return 0
      else
        rm -f "$_dir/vmlinuz.new" "$_dir/initramfs.img.new"
        echo "winlux-sync-boot: ESP copy failed (ESP may be full), kept previous ESP boot files" >&2
        return 1
      fi
    }
    _synced_esp="0"
    for _mp in /boot/efi /efi /boot; do
      if [ -f "${_mp}/EFI/${EFI_DIR_NAME}/grub.cfg" ]; then
        _sync_esp_dir "${_mp}/EFI/${EFI_DIR_NAME}" && _synced_esp="1"
        break
      fi
    done
    if [ "$_synced_esp" = "0" ] && command -v blkid >/dev/null 2>&1; then
      _tmp_esp="/run/winlux-sync-esp"
      mkdir -p "$_tmp_esp"
      for _part in $(blkid -t TYPE=vfat -o device 2>/dev/null); do
        if mount -t vfat -o rw "$_part" "$_tmp_esp" 2>/dev/null; then
          if [ -f "${_tmp_esp}/EFI/${EFI_DIR_NAME}/grub.cfg" ]; then
            _sync_esp_dir "${_tmp_esp}/EFI/${EFI_DIR_NAME}" && _synced_esp="1"
            umount "$_tmp_esp" 2>/dev/null || true
            break
          fi
          umount "$_tmp_esp" 2>/dev/null || true
        fi
      done
      rmdir "$_tmp_esp" 2>/dev/null || true
    fi
  fi
else
  rm -f "$HOST_BOOT/vmlinuz.new" "$HOST_BOOT/initramfs.img.new"
  echo "winlux-sync-boot: copy failed, kept the previous boot files" >&2
fi
sync
exit 0
SYNC_EOF
chmod 755 /mnt/target/usr/local/sbin/winlux-sync-boot

# Detect final kernel and matching initramfs inside /mnt/target/boot
FINAL_FILES="$(sh /mnt/target/usr/local/sbin/winlux-sync-boot --find /mnt/target || true)"
FINAL_KERNEL="$(printf '%s\n' "$FINAL_FILES" | sed -n 1p)"
FINAL_INITRD="$(printf '%s\n' "$FINAL_FILES" | sed -n 2p)"

[ -n "$FINAL_KERNEL" ] || fail_and_halt "No kernel (/boot/vmlinuz*) found in converted OS."
[ -n "$FINAL_INITRD" ] || fail_and_halt "No initramfs (/boot/initramfs* or /boot/initrd*) found in converted OS."

KERNEL_BOOT="/boot/$(basename "$FINAL_KERNEL")"
INITRD_BOOT="/boot/$(basename "$FINAL_INITRD")"
log "  Final boot files: kernel=${KERNEL_BOOT}, initrd=${INITRD_BOOT}"

# Stage kernel & initramfs as small contiguous files in ${INSTALL_DIR}/boot/ so Stage-2 GRUB
# never has to loopback-mount a huge sparse NTFS .img file (avoids GRUB ntfs/ext2/btrfs bugs).
mkdir -p "${INSTALL_DIR}/boot"
cp -fL "$FINAL_KERNEL" "${INSTALL_DIR}/boot/vmlinuz" || fail_and_halt "Failed copying kernel to ${INSTALL_DIR}/boot/vmlinuz"
cp -fL "$FINAL_INITRD" "${INSTALL_DIR}/boot/initramfs.img" || fail_and_halt "Failed copying initramfs to ${INSTALL_DIR}/boot/initramfs.img"
BOOT_KERNEL_REL="${INSTALL_REL}/boot/vmlinuz"
BOOT_INITRD_REL="${INSTALL_REL}/boot/initramfs.img"
log "  Staged Stage-2 boot files on host: ${BOOT_KERNEL_REL} & ${BOOT_INITRD_REL}"

# UEFI Secure Boot: if enabled, sign unsigned / non-Canonical target kernels with a unique
# per-machine RSA-2048 MOK key stored in /etc/winlux-sb/ (root-only 0600) so shimx64.efi +
# GRUB shim_lock trust Stage-2 boot and winlux-sync-boot re-signs every future kernel update.
OS_MOK_CER=""
if [ "$SECURE_BOOT" = "true" ]; then
  if command -v sbverify >/dev/null 2>&1 && sbverify --list "${INSTALL_DIR}/boot/vmlinuz" 2>/dev/null | grep -qi "Canonical"; then
    log "  Secure Boot: target kernel is already Canonical-signed (trusted by shimx64.efi)."
  elif command -v openssl >/dev/null 2>&1 && command -v sbsign >/dev/null 2>&1; then
    log "  Secure Boot: generating per-PC RSA-2048 MOK key and signing target kernel..."
    mkdir -p /mnt/target/etc/winlux-sb
    chmod 700 /mnt/target/etc/winlux-sb
    openssl req -newkey rsa:2048 -nodes \
      -keyout /mnt/target/etc/winlux-sb/mok.key \
      -new -x509 -sha256 -days 3650 \
      -subj "/CN=WinLux Local OS MOK (${DISTRO_ID})/" \
      -addext "basicConstraints=critical,CA:FALSE" \
      -addext "keyUsage=digitalSignature" \
      -addext "extendedKeyUsage=codeSigning" \
      -out /mnt/target/etc/winlux-sb/mok.crt >> "$LOG_FILE" 2>&1 \
      || fail_and_halt "Secure Boot: failed generating per-PC MOK key."
    chmod 600 /mnt/target/etc/winlux-sb/mok.key
    openssl x509 -in /mnt/target/etc/winlux-sb/mok.crt -outform DER -out /mnt/target/etc/winlux-sb/mok.cer >> "$LOG_FILE" 2>&1
    sbsign --key /mnt/target/etc/winlux-sb/mok.key --cert /mnt/target/etc/winlux-sb/mok.crt \
      --output "${INSTALL_DIR}/boot/vmlinuz.signed" "${INSTALL_DIR}/boot/vmlinuz" >> "$LOG_FILE" 2>&1 \
      || fail_and_halt "Secure Boot: sbsign failed on target kernel."
    mv -f "${INSTALL_DIR}/boot/vmlinuz.signed" "${INSTALL_DIR}/boot/vmlinuz"
    cp -f /mnt/target/etc/winlux-sb/mok.cer /tmp/winlux-os-mok.cer
    cp -f /mnt/target/etc/winlux-sb/mok.cer "${INSTALL_DIR}/boot/winlux-os-mok.cer"
    OS_MOK_CER="/tmp/winlux-os-mok.cer"
    log "  Secure Boot: signed ${BOOT_KERNEL_REL} and staged winlux-os-mok.cer."
    # On real PCs (not headless QEMU CI), queue the per-PC MOK via mokutil so Shim
    # automatically opens MokManager ("Enroll MOK") on the very next boot.
    if [ "$TEST_POWEROFF" != "1" ] && command -v mokutil >/dev/null 2>&1 && [ -d /sys/firmware/efi/efivars ]; then
      if printf 'winlux\nwinlux\n' | mokutil --import /tmp/winlux-os-mok.cer >> "$LOG_FILE" 2>&1; then
        log_color "$C_YELLOW" "  Secure Boot: queued per-PC kernel key for next-boot MokManager enrollment."
        log_color "$C_YELLOW" "  On reboot -> Enroll MOK -> Continue -> Yes -> password: winlux -> Reboot."
      else
        log "  Secure Boot: mokutil --import skipped (enroll /EFI/${EFI_DIR}/winlux-os-mok.cer from disk if prompted)."
      fi
    fi
  else
    log "  Secure Boot: WARNING — openssl/sbsign unavailable in converter; kernel left unsigned."
  fi
fi

# Wire sync helper into Arch pacman hooks, Debian/Ubuntu kernel+initramfs hooks, and Fedora kernel-install
if [ -d /mnt/target/etc/pacman.d ] || [ -x /mnt/target/usr/bin/pacman ]; then
  mkdir -p /mnt/target/etc/pacman.d/hooks
  cat > /mnt/target/etc/pacman.d/hooks/99-winlux-sync-boot.hook <<'PAC_EOF'
[Trigger]
Type = Path
Operation = Install
Operation = Upgrade
Target = usr/lib/modules/*/vmlinuz
Target = boot/initramfs*.img

[Action]
Description = Syncing updated kernel and initramfs to WinLux host boot folder...
When = PostTransaction
Exec = /usr/local/sbin/winlux-sync-boot
PAC_EOF
fi
if [ -d /mnt/target/etc/kernel ]; then
  mkdir -p /mnt/target/etc/kernel/postinst.d /mnt/target/etc/kernel/install.d
  ln -sf /usr/local/sbin/winlux-sync-boot /mnt/target/etc/kernel/postinst.d/99-winlux-sync-boot
  ln -sf /usr/local/sbin/winlux-sync-boot /mnt/target/etc/kernel/install.d/99-winlux-sync-boot.install
fi
if [ -d /mnt/target/etc/initramfs-tools ]; then
  mkdir -p /mnt/target/etc/initramfs/post-update.d
  ln -sf /usr/local/sbin/winlux-sync-boot /mnt/target/etc/initramfs/post-update.d/99-winlux-sync-boot
fi

# Install online auto-resize helper + systemd oneshot service so WinLux "Grow Disk" expands
# ext4/btrfs root filesystems automatically on the next Linux boot with zero user commands.
cat > /mnt/target/usr/local/sbin/winlux-auto-resize <<RESIZE_EOF
#!/usr/bin/env bash
set -euo pipefail
ROOT_DEV="\$(findmnt -n -o SOURCE / 2>/dev/null || true)"
ROOT_FS="\$(findmnt -n -o FSTYPE / 2>/dev/null || true)"
case "\$ROOT_DEV" in
  /dev/loop*) ;;
  *) exit 0 ;;
esac
PENDING="/mnt/host${INSTALL_REL}/winlux-resize-pending"
if [ "\$ROOT_FS" = "ext4" ] && command -v resize2fs >/dev/null 2>&1 && command -v dumpe2fs >/dev/null 2>&1 && command -v blockdev >/dev/null 2>&1; then
  DEV_BYTES="\$(blockdev --getsize64 "\$ROOT_DEV" 2>/dev/null || echo 0)"
  BLK_COUNT="\$(dumpe2fs -h "\$ROOT_DEV" 2>/dev/null | awk -F: '/^Block count:/ {gsub(/[^0-9]/,"",\$2); print \$2; exit}')"
  BLK_SIZE="\$(dumpe2fs -h "\$ROOT_DEV" 2>/dev/null | awk -F: '/^Block size:/ {gsub(/[^0-9]/,"",\$2); print \$2; exit}')"
  if [ -n "\$BLK_COUNT" ] && [ -n "\$BLK_SIZE" ] && [ "\$DEV_BYTES" -gt 0 ]; then
    FS_BYTES="\$(( BLK_COUNT * BLK_SIZE ))"
    if [ "\$DEV_BYTES" -gt "\$(( FS_BYTES + 16777216 ))" ]; then
      echo "winlux-auto-resize: growing ext4 \$ROOT_DEV (\$FS_BYTES -> \$DEV_BYTES bytes)..."
      resize2fs "\$ROOT_DEV" || true
    fi
  fi
elif [ "\$ROOT_FS" = "btrfs" ] && command -v btrfs >/dev/null 2>&1; then
  if [ -f "\$PENDING" ]; then
    echo "winlux-auto-resize: growing btrfs / to max..."
    btrfs filesystem resize max / || true
  fi
fi
rm -f "\$PENDING" 2>/dev/null || true
RESIZE_EOF
chmod 755 /mnt/target/usr/local/sbin/winlux-auto-resize

# Install in-Linux one-command Home Backup helper (saves to /mnt/host/WinLux-Backups/)
cat > /mnt/target/usr/local/sbin/winlux-backup-home <<BHOME_EOF
#!/usr/bin/env bash
set -euo pipefail
if [[ \$EUID -ne 0 ]]; then
  echo "Run with sudo: sudo winlux-backup-home" >&2
  exit 1
fi
OUT_DIR="/mnt/host/WinLux-Backups"
mkdir -p "\$OUT_DIR"
STAMP="\$(date +%Y%m%d-%H%M%S)"
OUT_FILE="\${OUT_DIR}/${DISTRO_ID}-home-\${STAMP}.tar.zst"
echo "Backing up /home to \${OUT_FILE} (excluding caches & Trash)..."
tar -C /home --exclude=.cache --exclude='*/.cache' --exclude='*/.local/share/Trash' --exclude='*.tmp' -cf - . \\
  | zstd -T0 -3 -f -o "\${OUT_FILE}.part"
mv -f "\${OUT_FILE}.part" "\$OUT_FILE"
ls -lh "\$OUT_FILE"
echo "Done! Your backup is stored safely on Windows at WinLux-Backups/."
BHOME_EOF
chmod 755 /mnt/target/usr/local/sbin/winlux-backup-home

if [ -d /mnt/target/etc/systemd/system ]; then
  cat > /mnt/target/etc/systemd/system/winlux-auto-resize.service <<'SVC_EOF'
[Unit]
Description=WinLux Online Root Filesystem Auto-Resize
DefaultDependencies=no
After=local-fs.target
Before=sysinit.target

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/winlux-auto-resize
RemainAfterExit=no

[Install]
WantedBy=multi-user.target
SVC_EOF
  mkdir -p /mnt/target/etc/systemd/system/multi-user.target.wants
  ln -sf /etc/systemd/system/winlux-auto-resize.service /mnt/target/etc/systemd/system/multi-user.target.wants/winlux-auto-resize.service
fi

# Unmount target chroot & loop image cleanly before updating ESP
_cleanup_mounts

log_color "$C_GREEN" "[6/7] Updating UEFI GRUB configuration (Stage 1 -> Stage 2 persistent boot)..."
SELINUX_OPT=""
[ "$USE_SELINUX_ZERO" = "1" ] && SELINUX_OPT=" selinux=0"
EXTRA_CMDLINE=""
[ "$TEST_POWEROFF" = "1" ] && EXTRA_CMDLINE=" console=ttyS0"
[ -n "$USB_QUIRK_OPT" ] && EXTRA_CMDLINE="${EXTRA_CMDLINE}${USB_QUIRK_OPT}"
ROOTFLAGS_OPT="rootflags=noatime,nodiscard,nodelalloc"
[ "$ROOT_FS" = "btrfs" ] && ROOTFLAGS_OPT="rootflags=noatime,nodiscard,compress=zstd:1"
LOOP_ARG="$(printf '%s' "$LOOP_REL" | sed 's/ /%20/g')"

if [ "$SECURE_BOOT" = "true" ]; then
  # Under UEFI Secure Boot, GRUB 2.14 Lockdown forbids reading NTFS directly, so Stage-2
  # boots the signed kernel & initramfs from the FAT32 ESP (/EFI/${EFI_DIR}/).
  STAGE2_CFG="$(cat <<GRUB_EOF
insmod part_gpt
insmod part_msdos
insmod fat
insmod all_video
set gfxpayload=keep
set timeout=3
set default=0

menuentry "WinLux - ${DISTRO_NAME} (Persistent - Secure Boot)" {
  search --no-floppy --file --set=esp "/EFI/${EFI_DIR}/vmlinuz"
  linux "(\$esp)/EFI/${EFI_DIR}/vmlinuz" root=UUID=${ROOT_UUID} ${ROOTFLAGS_OPT} winlux_host_uuid=${HOST_UUID} winlux_loop=${LOOP_ARG} winlux_root_fs=${ROOT_FS}${SELINUX_OPT}${EXTRA_CMDLINE} rw quiet
  initrd "(\$esp)/EFI/${EFI_DIR}/initramfs.img"
}

menuentry "Enroll Secure Boot Key (MokManager)" {
  search --no-floppy --file --set=esp "/EFI/${EFI_DIR}/mmx64.efi"
  chainloader "(\$esp)/EFI/${EFI_DIR}/mmx64.efi"
}

menuentry "Return to Windows Boot Manager" {
  search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi
  chainloader (\$win_esp)/EFI/Microsoft/Boot/bootmgfw.efi
}
GRUB_EOF
)"
else
  STAGE2_CFG="$(cat <<GRUB_EOF
insmod part_gpt
insmod part_msdos
insmod fat
insmod exfat
insmod ntfs
insmod ext2
insmod btrfs
insmod loopback
insmod all_video
set gfxpayload=keep
set timeout=3
set default=0

menuentry "WinLux - ${DISTRO_NAME} (Persistent)" {
  search --no-floppy --fs-uuid --set=host ${HOST_UUID}
  if [ -z "\$host" ]; then search --no-floppy --file --set=host "${BOOT_KERNEL_REL}"; fi
  linux "(\$host)${BOOT_KERNEL_REL}" root=UUID=${ROOT_UUID} ${ROOTFLAGS_OPT} winlux_host_uuid=${HOST_UUID} winlux_loop=${LOOP_ARG} winlux_root_fs=${ROOT_FS}${SELINUX_OPT}${EXTRA_CMDLINE} rw quiet
  initrd "(\$host)${BOOT_INITRD_REL}"
}

menuentry "WinLux - ${DISTRO_NAME} (Loopback Fallback)" {
  search --no-floppy --fs-uuid --set=host ${HOST_UUID}
  if [ -z "\$host" ]; then search --no-floppy --file --set=host "${LOOP_REL}"; fi
  loopback loop0 "(\$host)${LOOP_REL}"
  set root=(loop0)
  linux ${KERNEL_BOOT} root=UUID=${ROOT_UUID} ${ROOTFLAGS_OPT} winlux_host_uuid=${HOST_UUID} winlux_loop=${LOOP_ARG} winlux_root_fs=${ROOT_FS}${SELINUX_OPT}${EXTRA_CMDLINE} rw quiet
  initrd ${INITRD_BOOT}
}

menuentry "Return to Windows Boot Manager" {
  search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi
  chainloader (\$win_esp)/EFI/Microsoft/Boot/bootmgfw.efi
}
GRUB_EOF
)"
fi

# Search first for the exact ESP containing /EFI/${EFI_DIR}/grub.cfg (avoids accidentally hitting a USB drive)
ESP_FOUND="0"
for pass in exact fallback; do
  [ "$ESP_FOUND" = "1" ] && break
  for part in $(blkid -t TYPE=vfat -o device 2>/dev/null); do
    if mount -t vfat -o rw "$part" /mnt/esp 2>/dev/null; then
      if [ "$pass" = "exact" ] && [ -f "/mnt/esp/EFI/${EFI_DIR}/grub.cfg" ]; then
        if [ "$SECURE_BOOT" = "true" ]; then
          # Reclaim ~38 MiB from Stage-1 converter files on ESP before staging Stage-2 boot files
          rm -f "/mnt/esp/EFI/${EFI_DIR}/vmlinuz-converter" \
                "/mnt/esp/EFI/${EFI_DIR}/initramfs-converter.img" \
                "/mnt/esp/EFI/BOOT/vmlinuz-converter" \
                "/mnt/esp/EFI/BOOT/initramfs-converter.img" 2>/dev/null || true
          cp -f "${INSTALL_DIR}/boot/vmlinuz" "/mnt/esp/EFI/${EFI_DIR}/vmlinuz" \
            || { umount /mnt/esp 2>/dev/null || true; fail_and_halt "Not enough free space on EFI System Partition (${part}) to stage Secure Boot kernel."; }
          cp -f "${INSTALL_DIR}/boot/initramfs.img" "/mnt/esp/EFI/${EFI_DIR}/initramfs.img" \
            || { rm -f "/mnt/esp/EFI/${EFI_DIR}/vmlinuz"; umount /mnt/esp 2>/dev/null || true; fail_and_halt "Not enough free space on EFI System Partition (${part}) to stage Secure Boot initramfs."; }
          log "  Secure Boot: staged /EFI/${EFI_DIR}/vmlinuz & initramfs.img on FAT32 ESP (${part})"
        fi
        printf '%s\n' "$STAGE2_CFG" > "/mnt/esp/EFI/${EFI_DIR}/grub.cfg"
        log "  Updated /EFI/${EFI_DIR}/grub.cfg on ${part}"
        if [ -n "$OS_MOK_CER" ] && [ -f "$OS_MOK_CER" ]; then
          cp -f "$OS_MOK_CER" "/mnt/esp/EFI/${EFI_DIR}/winlux-os-mok.cer" 2>/dev/null || true
          log "  Staged /EFI/${EFI_DIR}/winlux-os-mok.cer on ${part}"
        fi
        if [ -f "/mnt/esp/EFI/BOOT/grub.cfg" ]; then
          printf '%s\n' "$STAGE2_CFG" > "/mnt/esp/EFI/BOOT/grub.cfg"
          log "  Updated /EFI/BOOT/grub.cfg on ${part}"
        fi
        ESP_FOUND="1"
        sync
        umount /mnt/esp 2>/dev/null || true
        break
      elif [ "$pass" = "fallback" ] && [ -f "/mnt/esp/EFI/BOOT/grub.cfg" ]; then
        printf '%s\n' "$STAGE2_CFG" > "/mnt/esp/EFI/BOOT/grub.cfg"
        log "  Updated /EFI/BOOT/grub.cfg on ${part}"
        ESP_FOUND="1"
        sync
        umount /mnt/esp 2>/dev/null || true
        break
      fi
      umount /mnt/esp 2>/dev/null || true
    fi
  done
done
[ "$ESP_FOUND" = "1" ] || fail_and_halt "Could not locate ESP containing /EFI/${EFI_DIR}/grub.cfg."

# Save backup copy of grub.cfg and completion marker in Windows install dir
printf '%s\n' "$STAGE2_CFG" > "${INSTALL_DIR}/grub.cfg"
cat > "${INSTALL_DIR}/convert-done.json" <<DONE_EOF
{
  "status": "ok",
  "distro_id": "${DISTRO_ID}",
  "root_fs": "${ROOT_FS}",
  "root_uuid": "${ROOT_UUID}",
  "kernel": "${KERNEL_BOOT}",
  "initramfs": "${INITRD_BOOT}"
}
DONE_EOF

if [ "$DELETE_ISO" = "true" ] && [ -f "$ISO_FILE" ]; then
  log "  Deleting temporary ISO copy to reclaim space..."
  rm -f "$ISO_FILE" || true
fi

# Point UEFI BootNext back to this same WinLux entry so reboot enters the new persistent Linux immediately
if command -v efibootmgr >/dev/null 2>&1; then
  CUR_BOOT="$(efibootmgr 2>/dev/null | awk '/^BootCurrent:/ {print $2}')"
  if [ -n "$CUR_BOOT" ]; then
    efibootmgr -n "$CUR_BOOT" >/dev/null 2>&1 && log "  Set UEFI BootNext=${CUR_BOOT} for immediate boot into ${DISTRO_NAME}" || true
  fi
fi

log_color "$C_GREEN" "[7/7] Conversion complete! All files, apps, and settings will now persist."
log "WINLUX_TEST_RESULT=CONVERSION_OK"
sync
umount /mnt/host 2>/dev/null || umount -l /mnt/host 2>/dev/null || true
sync

if [ "$TEST_POWEROFF" = "1" ]; then
  poweroff -f
fi
sleep 2
reboot -f
