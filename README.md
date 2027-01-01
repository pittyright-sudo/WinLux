# WinLux

**Universal Linux-on-Windows Installer & Launcher ("Wubi 2.0" for UEFI)**

**Secure Boot (Beta) released, MOK manager**

**For errors related to disk please run 'chkdsk DRIVE: /f' and fix disk issues before booting**

**UPDATE: Currently Cachy OS is tested and confirmed to work without issues. Cachy OS Apps, GPU drivers are installed automatically after first boot. Use 'CachyOS Hello app' to install more tweaks and gaming drivers.**

WinLux lets you install and boot full, **100% persistent** Linux distributions directly from your Windows PC using **any official Linux `.iso`** downloaded straight from its upstream website — with **zero repartitioning**, **zero hosted third-party distro images**, and a dedicated **Windows Desktop icon** for each distro.

Double-click a distro's Desktop icon to perform a one-shot UEFI reboot directly into Linux (`bcdedit /set {fwbootmgr} bootsequence {GUID}`). Windows always stays your default OS, so a normal reboot returns straight to Windows.

---

## Screenshots

| Dashboard & Installed Ones | Distro Catalog (`CachyOS Recommended`) |
| :---: | :---: |
| ![WinLux Dashboard and Installed Ones](assets/screenshots/dashboard.png) | ![WinLux Distro Catalog](assets/screenshots/install.png) |
| **Persistent ISO & Local Converter** | **Storage Size Slider & Linux Account** |
| ![WinLux Persistent ISO and Converter](assets/screenshots/converter.png) | ![WinLux Storage and Account Configuration](assets/screenshots/configure.png) |
| **Review & Pre-flight Checklist** | **Two-Step Confirmed Uninstall** |
| ![WinLux Review and Pre-flight Checklist](assets/screenshots/review.png) | ![WinLux Two-Step Confirmed Uninstall](assets/screenshots/uninstall.png) |
| **Alpine Converter (One-Time First-Boot Setup)** | **Converter Error & Quick Fixes Screen** |
| ![WinLux Alpine Converter Boot Screen](assets/screenshots/converter-boot.png) | ![WinLux Alpine Converter Error Screen](assets/screenshots/converter-error.png) |
| **UEFI Secure Boot (Beta) — GRUB + MokManager Entry** | **Secure Boot ON Verified Inside CachyOS (`mokutil`)** |
| ![WinLux Secure Boot GRUB Menu](assets/screenshots/secure-boot-grub.png) | ![WinLux Secure Boot Verified](assets/screenshots/secure-boot-verified.png) |

<details>
<summary><strong>More Screenshots: Settings, System Health & Built-in FAQ</strong></summary>
<br />

![WinLux Settings, System Health and FAQ](assets/screenshots/settings.png)

</details>

---

## Features

- **Local Official `.iso` → Persistent Loop Converter (v0.15.0):** Bring any official Linux `.iso` directly from its upstream website (CachyOS, Ubuntu, Linux Mint, Fedora, Nobara, Debian, Arch, EndeavourOS, etc.). **Tested on real bare-metal hardware with CachyOS** (all components including GPU detected and working out of the box) and verified across all 3 Linux initramfs families (`mkinitcpio`, `initramfs-tools`, `dracut`) in automated 2-boot QEMU OVMF UEFI CI. WinLux uses one tiny (~74 MiB) distro-neutral, open-source Alpine Linux converter image (`converter-builder/`) locally on your PC to unpack the official `.iso` into a writable `ext4`/`btrfs` loop disk (`<Drive>:\WinLux\<id>\<id>.img`). You keep **100% of the distro's real desktop, drivers, Wi-Fi, Bluetooth, audio, and apps**, and all files, installed software, and system updates save permanently across reboots — with **zero** third-party distro hosting or trademark gray areas.
- **Automated Account Setup, Desktop Auto-Login & SELinux Handling:** Set your Linux **Username**, **Password** (automatically scrubbed from `convert.json` immediately after first boot), **Hostname**, **Timezone**, **Keymap**, and **Auto-login** (SDDM, GDM/GDM3, LightDM) right inside WinLux. Automatically disables SELinux on unlabeled Fedora/Nobara loop images so they boot cleanly.
- **Quick Live Test (`.iso`) Mode:** Want to test hardware compatibility before installing? Boot any official `.iso` directly in RAM as a temporary live session with zero conversion.
- **Intuitive Live Converter Downloader & CDN-Direct Updater:** Real-time streaming progress bar with byte counter (`Downloaded / Total`), transfer speed (`MB/s`), smoothed **ETA**, 3-stage pipeline indicator, one-click **Cancel**, and a fast CDN-direct self-updater with no GitHub REST API rate limits.
- **UEFI Secure Boot Support (Beta):** Keep Windows 11 Secure Boot **ON**! Uses **Microsoft dual-signed Shim 16.1** (2011 + 2023 UEFI CA) + SBAT-compliant signed GRUB 2.14 + FAT32 ESP kernel staging + per-PC RSA-2048 MOK kernel signing (`sbsign` + automatic re-signing on future kernel updates in `winlux-sync-boot`). Includes a dedicated **Secure Boot** sidebar tab with one-click upgrade **and** one-click revert to standard boot for existing installations — **no reinstall required**.
- **What's New Startup Overview & Install Mode Guide:** On launch, a concise **What's New** popup highlights recent user-facing updates before the **Choosing an Install Mode** guide, plus an always-visible **`Check for updates`** button beside the version tag at the bottom-left.
- **Universal NTFS+ISO9660 GRUB Auto-Loader:** Ships & caches a standalone `winlux-grubx64.efi` with `ntfs`, `iso9660`, `ext2`, `btrfs`, `loopback`, and `${cmdpath}/grub.cfg` built in. Stage-1 converter files live on NTFS (not on the Windows ESP), so even small 100 MiB EFI partitions never run out of space.
- **Storage Size Slider with Safety Bounds:** Choose your exact storage size with clear **Min needed**, **Recommended**, and **Max safe** badges (always keeping 4 GiB free headroom on Windows) and quick-select presets (`Min`, `Rec`, `64 GiB`, `128 GiB`).
- **Hardened Windows OS Wipe Protection:** Both UI lockouts and backend pre-wipe verification inspect every partition on a target physical disk and permanently refuse to wipe any disk containing Windows (`\Windows\System32\ntoskrnl.exe`), the active OS drive, an EFI system partition, a boot partition, or a recovery partition.
- **Non-Windows Drive Installs:** Store loop images on any secondary internal drive (`D:\`) or USB volume without erasing data, or perform a **Dedicated Whole-Drive** GPT install (Live ISO or Local `.img.zst` bundle) onto a spare non-Windows disk with explicit `ERASE DISK N` confirmation.
- **AMOLED True-Black UI:** Pure `#000000` OLED-friendly theme, custom vector-painted icons and progress bars, responsive 2-column distro cards, fixed System Health sidebar, and fluid 3-step wizard layout.
- **Post-Install Script Support:** Attach any `.sh`, `.bash`, `.py`, `.pl`, or `.zsh` script during Step 2 to automate software/driver installs or tweaks (CRLF → LF normalized automatically).
- **Multi-Distro Desktop Icons & Clean Two-Step Uninstall:** Every installed distro gets its own `.ico` Windows Desktop shortcut (`Launch CachyOS`, `Launch Ubuntu`, `Launch Fedora`, etc.) and cleanly removes its BCD entry, `\EFI\WinLux-<id>\`, Desktop shortcut, and install directory with two-step confirmation.

---

## Quick Start — Step-by-Step Guide (For Everyone)

> **New to Linux or dual-booting?** Follow the steps below — in **Loop Image** mode (the default), WinLux **never** repartitions or erases your Windows drive, and Windows always stays your default OS.

### Before You Start (Checklist)

1. **Download WinLux:** Grab **`WinLux.exe`** (or **`WinLux-latest-win64.zip`**) from the [latest GitHub Release](https://github.com/pittyright-sudo/WinLux/releases/latest).
   - *Optional integrity check (PowerShell):* compare `Get-FileHash -Algorithm SHA256 .\WinLux.exe` against `SHA256SUMS.txt` from the same release.
2. **Download an official Linux `.iso`:** Download an official `.iso` directly from your chosen distro's website (CachyOS, Ubuntu, Linux Mint, Fedora, Nobara, Arch Linux, Debian, etc.) — WinLux also provides a direct link to each distro's official download page inside Step 1.
3. **Disable Windows Fast Startup:**
   - Open WinLux → **Settings & Tools** → **Disable Fast Startup (`powercfg /h off`)**, **or** disable it in **Control Panel → Power Options → Choose what the power buttons do**.
   - *Why?* Fast Startup leaves your Windows NTFS drive in a hibernated state that Linux refuses to mount read-write cleanly.
4. **UEFI Secure Boot (Optional — Beta):** You can now keep **Secure Boot ON** for Persistent ISO installs by enabling **UEFI Secure Boot (Beta)** in Step 2 (or upgrading an existing install in the **Secure Boot** sidebar tab). For Quick Live Test (`.iso`) or standard unsigned boot, turn Secure Boot OFF in UEFI/BIOS.
5. **Check BitLocker:** Make sure the drive hosting the Linux image is **decrypted / BitLocker disabled**.

### Step 1 — Open WinLux & Choose a Distro + Official `.iso`

1. Double-click **`WinLux.exe`** and accept the **Administrator (UAC)** prompt *(elevation is required to register the UEFI boot entry and mount the EFI System Partition)*.
2. Click **Install Distro** (or **+ Install Distro**).
3. Use the search bar or family pills (**All**, **Arch**, **Debian**, **Fedora**, **Custom**) and pick your distro.
4. Under **Installation Source**:
   - **Persistent Install from `.iso` (Recommended — Default):** Click **Browse .iso** to select your downloaded official `.iso`, then click **`Download Converter`** (required once — downloads & SHA-256-verifies the ~74 MiB open-source Alpine converter image with live progress, speed & ETA, reused for every distro).
   - **Quick Live Test (`.iso`):** Select this only if you want a temporary RAM live session without converting.
   - **Local Bundle (`.img.zst`):** Advanced option if you built your own `.img.zst` locally with `distro-builder/`.
5. Once the source badges turn green (**`Source ready to configure`**), click **Next: Storage & Options >**.

### Step 2 — Configure Storage, Account & Options

1. **Install Mode & Folder:** Keep **Loop Image on Windows Drive (No Repartitioning)** selected, pick your drive (`C:\`, `D:\`, or USB) and **Browse Folder** for the install directory.
2. **Storage Size & Filesystem:** Drag the **Storage Size** slider (shows **Min needed**, **Recommended**, and **Max safe** with 4 GiB Windows headroom) and pick **`ext4`** (easiest to resize) or **`btrfs`** (snapshots/zstd).
   - Leave **Copy `.iso` into the install folder** and **Delete temporary `.iso` copy automatically after conversion succeeds** checked to keep things clean and reclaim disk space afterward.
3. **Linux Account & Desktop Integration:** Set your **Username** (lowercase), **Password** (with Show/Hide toggle — auto-scrubbed from `convert.json` after first boot), **Hostname**, **Timezone** (pre-filled from Windows), and **Keymap**, and keep **Auto-login** + **Desktop icon** checked.
4. *(Optional)* Attach a **Post-Install Script** (`.sh`, `.bash`, `.py`, `.pl`, `.zsh`) — WinLux normalizes CRLF to LF automatically.
5. Click **Next: Review & Install >**.

### Step 3 — Review & Install

1. Verify the **Installation Summary** and **Pre-flight Checklist**.
2. Click **Install \<Distro Name\>** and wait for the progress bar and log console to reach `100%`.

### Step 4 — First-Boot Conversion (~60–90s) & Daily Booting

- **First Boot (Automatic Local Conversion):** Double-click **`Launch <Distro Name>`** on your Windows Desktop. Your PC boots once into the tiny WinLux Converter, which mounts your Windows drive, formats `<distro>.img`, unpacks your official `.iso`, injects `winlux-loop` into the distro's initramfs, creates your Linux account, rewrites GRUB to Stage 2, sets UEFI `BootNext`, and **reboots straight into your real, 100% persistent Linux desktop**! *(Full conversion log is saved to `<InstallDir>\convert.log`.)*
- **Every Boot After That:** Double-click **`Launch <Distro Name>`** to boot straight into Linux with all your files, apps, drivers, and updates preserved.
- **Return to Windows:** Simply **reboot normally** inside Linux — Windows always remains your default OS.

### Step 5 — Uninstalling Cleanly

1. Open WinLux and scroll to **`Installed Ones`** at the bottom of the Homepage **or** open the **`Uninstall`** tab.
2. Click **`Uninstall`** next to the distro and confirm **twice** (`1/2` → `2/2`).
3. WinLux removes the UEFI boot entry, `\EFI\WinLux-<id>\`, Desktop shortcut, and install directory cleanly without touching Windows.

---

## UEFI Secure Boot (Beta) — How It Works & Fallbacks

WinLux supports booting persistent Linux installs with **UEFI Secure Boot ON** (no BIOS changes required for Windows 11 / Valorant / anti-cheat users), while keeping the existing **Secure Boot OFF** path 100% intact.

### Under the Hood (Trust Chain)

1. **Microsoft Dual-Signed Shim 16.1 (`shimx64.efi`):** Trusted out of the box by both legacy (2011) and modern (2023) Microsoft UEFI CAs in your PC's Secure Boot `db`. Shim 16.1 also hooks UEFI `LoadImage`/`StartImage` so GRUB 2.14 can verify `MokList`-signed kernels natively.
2. **SBAT-Compliant Signed GRUB (`winlux-grubx64.efi`):** Signed with WinLux's RSA-2048 MOK key (`winlux-mok.cer`) and embedded with `.sbat` metadata. Under GRUB 2.14 Secure Boot Lockdown, NTFS is disallowed inside GRUB, so WinLux stages the signed kernel & initramfs (~63 MiB Stage 1, reclaimed before Stage 2) on your FAT32 EFI System Partition.
3. **Per-PC Kernel Signing (`/etc/winlux-sb/`):**
   - **Ubuntu / Linux Mint:** Kernels are already Canonical-signed — trusted automatically with **no second key enrollment**.
   - **CachyOS / Arch / Fedora:** During Boot 1, WinLux generates a unique per-PC RSA-2048 MOK key (`mok.key` root-only `0600`), signs `vmlinuz`, stages `winlux-os-mok.cer` on the ESP, queues `mokutil --import`, and automatically re-signs future kernel updates inside `winlux-sync-boot`.

### One-Time MokManager Steps (No Folder Browsing)

WinLux pre-queues its MOK certificate into Shim's UEFI NVRAM namespace (`MokNew` / `MokAuth`) directly from Windows using the standard Win32 `SetFirmwareEnvironmentVariableExW` API — **no Security Violation popups and no disk/folder browsing** on UEFI PCs!

| Boot | What You See | What To Do |
| :---: | :--- | :--- |
| **Boot 1** *(once per PC)* | Blue **MokManager** screen (`Press any key to perform MOK management`) | Press any key within 10s → **Enroll MOK** → **Continue** → **Yes** → password **`winlux`** → **Reboot**. *(Done once per PC. Fallback if OEM BIOS blocks NVRAM writes: **Enroll key from disk** → `\EFI\WinLux-<id>\winlux-mok.cer`.)* |
| **Boot 2** *(CachyOS / Arch / Fedora only)* | Blue **MokManager** (`Enroll MOK`) | Select **Enroll MOK** → **Continue** → **Yes** → password **`winlux`** → **Reboot**. *(Missed the 10-second timer? GRUB automatically offers **`Enroll Secure Boot Key (MokManager)`**!)* |

![MokManager Enroll MOK](assets/screenshots/secure-boot-mokmanager.png)

### Upgrading an Existing Install (No Reinstall Needed)

1. Open WinLux → **Secure Boot (Beta)** sidebar tab → click **Download / Update Converter** if prompted.
2. Click **Enable Secure Boot (Beta)** on your existing distro card.
3. For **CachyOS / Arch / Fedora**, boot Linux once and run the one-line helper script WinLux prints (`sudo bash /mnt/host/.../enable-secure-boot-kernel.sh`) to sign your existing kernel. *(Ubuntu / Mint skips this step.)*
4. Enable **Secure Boot** in your UEFI/BIOS and enroll `winlux-mok.cer` (and `winlux-os-mok.cer` if applicable) once in MokManager.

### Safety & Failure Fallbacks (Windows Always Protected)

- **Windows always stays your default OS:** WinLux uses one-shot `bootsequence` and `/addlast` display order. If anything fails on any distro, simply **restart or power-cycle your PC** to boot straight back into Windows.
- **Always-available GRUB exits:** Both **`Enroll Secure Boot Key (MokManager)`** and **`Return to Windows Boot Manager`** (Microsoft-signed, works with Secure Boot ON or OFF) are built directly into the GRUB menu.
- **One-click reversible:** In the **Secure Boot (Beta)** tab, click **`Revert to Standard (SB OFF)`** anytime to restore `\EFI\WinLux-<id>\grubx64.efi` and reclaim ESP space without touching your Linux data.

---

## Troubleshooting — Possible Errors & Fixes

| Symptom / Error | Likely Cause | Fix |
| :--- | :--- | :--- |
| **NTFS mount refused / dirty drive** | Windows Fast Startup, hibernation, or dirty volume (`chkdsk` flag). WinLux deliberately refuses `rw,force` and `remove_hiberfile`. | Run `powercfg /h off` and `chkdsk <drive>: /f` in Admin CMD, then perform a **full Shutdown** (not Restart/Hibernate). |
| **Drive not found in converter** | BitLocker encryption or **Intel VMD / RAID** storage controller mode hiding NVMe drives from Alpine. | Decrypt/suspend BitLocker, or switch SATA/NVMe from **VMD/RAID → AHCI** in BIOS/UEFI. |
| **`I/O read error` / `uncompress failed`** | Corrupt `.iso` download, failing USB stick/cable, or dirty NTFS backing file. | Re-download the `.iso`, verify its SHA-256 checksum, and prefer an internal SSD over a USB hub/stick. |
| **`No space left on device`** | Target `.img` too small for extracted rootfs (esp. Fedora/Nobara/CachyOS gaming stacks). | Increase **Storage Size** in WinLux Step 2 (recommended: **32–40+ GiB**). |
| **Black screen / hang after GPU update** | Live driver replacement while old NVIDIA kernel module is loaded, or missing firmware. | Now solved for CachyOS via the `systemd.offline-updates` restart flow; on other distros avoid killing the display manager during driver upgrades. |
| **Clock wrong switching Windows ↔ Linux** | Windows RTC mode (`RealTimeIsUniversal`) mismatch. | Now auto-detected when Linux uses the detected Windows timezone. |
| **Secure Boot blocks `grubx64.efi`** | Secure Boot is ON for a standard (SB OFF) install, or WinLux MOK not enrolled yet. | Enable **UEFI Secure Boot (Beta)** in Step 2 or the **Secure Boot** sidebar tab (and enroll `winlux-mok.cer` once in MokManager), **or** turn Secure Boot OFF in UEFI/BIOS. |
| **`mkinitcpio -P` fails on Arch / CachyOS** | Dangling live-ISO `*.preset` pointing to stripped `archiso.conf`. | Fixed automatically for all new Arch/CachyOS installs. On older installs, remove the stale preset referencing `archiso.conf` and run `sudo mkinitcpio -P`. |
| **Converter download returns 404 or fails** | Transient GitHub release replacement or network hiccup. | WinLux automatically retries transient 404/5xx/timeouts; click **Update Converter** again or check firewall access to `github.com` and `release-assets.githubusercontent.com`. |
| **Desktop icon missing or broken** | OneDrive moved Desktop or shortcut deleted | Open WinLux → **Installed Distros** → click **Desktop Icon** to recreate it. |
| **Want to verify download integrity** | Best practice before running elevated binary | Run `Get-FileHash -Algorithm SHA256 .\WinLux.exe` in PowerShell and compare to `SHA256SUMS.txt`. |

---

## Repository Layout

```text
WinLux/
├── assets/                    # Multi-size Windows .ico + .png icons & screenshots
├── catalog/distros.json       # Built-in distro catalog & upstream ISO download links
├── converter-builder/         # Distro-neutral Alpine ISO-to-Persistent converter & QEMU UEFI E2E test
├── distro-builder/            # Optional local .img.zst builder templates & winlux-loop hooks
└── winlux-launcher/           # Native Rust (eframe/egui) Windows GUI installer & dashboard
```

On Windows after installation (Persistent `.iso` mode):
```text
D:\WinLux\<distro-id>\
├── <distro-id>.img            # Persistent ext4/btrfs Linux root filesystem
├── <distro-id>.ico            # Distro icon used by the Desktop shortcut
├── converter\                 # Temporary Stage-1 converter kernel & initramfs (off ESP)
├── convert.json               # Conversion config (password auto-scrubbed after first boot)
├── convert-done.json          # Marker written once conversion completes
├── convert.log                # Full log from first-boot conversion
├── winlux-meta.json           # Metadata read by WinLux Dashboard
├── boot-guid.txt              # Registered UEFI firmware boot entry GUID
├── grub.cfg                   # Backup copy of Stage-2 persistent GRUB config
└── Launch <Distro Name>.cmd   # One-shot reboot launcher script
```

On the FAT32 EFI System Partition (~7 MiB total):
```text
\EFI\WinLux-<distro-id>\
├── grubx64.efi                # Standalone NTFS/ext4/btrfs/loopback GRUB UEFI loader
└── grub.cfg                   # Stage-1 converter entry -> auto-updated to Stage-2 persistent entry
```

---

## Supported Distros (Catalog)

| Distro | Family | Default Desktop | Local ISO Conversion Layout | Min / Rec Size |
| :--- | :--- | :--- | :--- | :--- |
| **CachyOS** *(Recommended)* | Arch | KDE Plasma | `arch/x86_64/airootfs.sfs` (`mkinitcpio`) | 16 / 32 GiB |
| **Ubuntu 24.04 LTS** | Debian | GNOME | `casper/minimal*.squashfs` (`initramfs-tools`) | 16 / 32 GiB |
| **Fedora Workstation** | Fedora | GNOME | `LiveOS/squashfs.img` → `rootfs.img` (`dracut`) | 16 / 32 GiB |
| **Nobara Linux** | Fedora | KDE Plasma | `LiveOS/squashfs.img` → `rootfs.img` (`dracut`) | 16 / 32 GiB |
| **Arch Linux** | Arch | Minimal / Custom | `arch/x86_64/airootfs.sfs` (`mkinitcpio`) | 16 / 24 GiB |
| **Debian 12/13** | Debian | GNOME / Xfce | `live/filesystem.squashfs` (`initramfs-tools`) | 16 / 32 GiB |
| **Linux Mint** | Debian | Cinnamon | `casper/filesystem.squashfs` (`initramfs-tools`) | 16 / 32 GiB |
| **Custom Linux `.iso`** | Custom | User-Defined | Auto-detects squashfs (`mkinitcpio` / `initramfs-tools` / `dracut`) | 16 / 32 GiB |

---

## Building From Source

```bash
cd winlux-launcher
cargo test
cargo build --release
```

Converter image & automated 2-boot QEMU OVMF UEFI end-to-end test (Linux root):
```bash
sudo ./converter-builder/build-converter.sh ./out-converter
sudo ./converter-builder/test-converter-qemu.sh ./out-converter
```

---

## Safety Notes

- Disable **Windows Fast Startup** (`Settings & Tools → Disable Fast Startup`, or `powercfg /h off`) before mounting NTFS read-write from Linux.
- Turn **Secure Boot OFF** in your UEFI/BIOS before booting stock `.iso` images or unsigned GRUB loaders.
- Keep BitLocker disabled/decrypted on the drive hosting loop/ISO images.
- WinLux never alters your Windows boot manager default — it always appends entries with `/addlast` and uses one-shot `bootsequence` for launches.

## Credits & Inspiration

- **Wubi** & **[wubiuefi](https://github.com/hakuna-m/wubiuefi)** — original inspiration for zero-partitioning, loop-image Linux-on-Windows installs.
- **[GNU GRUB 2](https://www.gnu.org/software/grub/)** — UEFI NTFS and `loopback` ISO / loop-image booting.
- **[Alpine Linux](https://alpinelinux.org/)** — minimal open-source base for the distro-neutral `winlux-converter` boot environment.
- **Linux Kernel (`ntfs3`) & Live-Boot Ecosystems** — native in-kernel `ntfs3` support and upstream live-boot standards (`loopback.cfg`, Casper, `archiso`, Dracut Live, Debian Live).
- **Open-Source Rust Crates** — [egui / eframe](https://github.com/emilk/egui), [rfd](https://github.com/PolyMeilex/rfd), [serde](https://serde.rs/), and [zstd](https://github.com/facebook/zstd).

## Legal, Licensing & Trademarks

- **No Affiliation / Trademark Notice:** WinLux is an independent open-source project and is **not** affiliated with, sponsored by, or endorsed by Microsoft, Canonical (Ubuntu), Red Hat / Fedora Project, Arch Linux, CachyOS, Nobara Project, Debian, Linux Mint, Alpine Linux, or any other operating system or distribution. All product names, trademarks, and logos belong to their respective owners and are used solely for identification and compatibility purposes.
- **No Hosted Third-Party Distros:** WinLux does **not** host or redistribute prebuilt desktop Linux distributions. You always download your own official `.iso` directly from the distribution's upstream website, and WinLux converts it locally on your own computer using a tiny (~74 MiB) open-source Alpine Linux converter image (`converter-builder/`).
- **Upstream Open-Source Licenses:** All software packages inside any user-converted image or locally built bundle remain governed by their respective upstream open-source licenses (GPLv2/v3, LGPL, MIT, Apache-2.0, BSD, etc.).
- **No Warranty:** WinLux and its scripts are provided **"AS IS"** without warranty of any kind, express or implied, under the MIT License.

## License

MIT — see [LICENSE](LICENSE).

---

## Distro Support & Testing Progress

| Rank | Distro | Family | Readiness | Testing Status | What Is Actually Verified |
| :---: | :--- | :--- | :--- | :--- | :--- |
| **1** | **CachyOS** *(Recommended)* | `arch` | `██████████` 100% | **High (Bare-Metal + QEMU CI)** | Verified on real hardware (incl. **NVIDIA RTX 5050 Blackwell**, **AMD RX 9070**, and **RTX 5070 Ti** offline-update flow), `sudo`, RTC clock, `winlux-sync-boot`, and dangling `archiso.conf` preset cleanup. |
| **2** | **Ubuntu 24.04 LTS** | `debian` | `████████░░` 80% | **Medium-High (QEMU CI)** | Layered `minimal.squashfs` + `minimal.standard.live.squashfs` kernel/module merge, `initramfs-tools`, `sudo`, RTC clock, and persistent reboot verified in QEMU CI. Needs more bare-metal GPU/Wi-Fi reports. |
| **3** | **Fedora Workstation** | `fedora` | `████████░░` 80% | **Medium-High (QEMU CI)** | Fedora 42+ **EROFS** `LiveOS/squashfs.img`, nested `rootfs.img`, `dracut --no-hostonly`, `SELINUX=disabled`, `livesys` masked, `sudo`, and RTC clock verified in QEMU CI. Needs more bare-metal hardware reports. |
| **4** | **Linux Mint** | `debian` | `██████░░░░` 60% | **Medium (Family-Tested)** | Classic `casper/filesystem.squashfs` + `initramfs-tools` shares Ubuntu's path; no Mint-specific ISO test in CI yet. |
| **5** | **Debian 12 Bookworm** | `debian` | `██████░░░░` 60% | **Medium (Family-Tested)** | Standard `live/filesystem.squashfs` + `initramfs-tools`; no Debian Live ISO test in CI yet. |
| **6** | **Nobara Linux** | `fedora` | `██████░░░░` 60% | **Medium (Family-Tested)** | Shares Fedora's `LiveOS/squashfs.img` + `dracut` + SELinux/livesys handling; custom gaming kernel/NVIDIA quirks need real-hardware testing. |
| **7** | **Arch Linux** | `arch` | `█████░░░░░` 50% | **Medium-Low (CLI Base)** | Uses the verified `airootfs.sfs` + `mkinitcpio` pipeline, but the official Arch ISO is a minimal CLI environment (no desktop/DM out of the box). |
| **8** | **Custom Linux Image** | `custom` | `████░░░░░░` 40% | **Best-Effort** | Works for standard SquashFS/EROFS live ISOs matching Arch/Debian/Fedora layouts; fails gracefully for ostree/bootc/immutable ISOs. |

*Note: **Bazzite** is intentionally excluded — immutable `ostree`/`bootc` installer ISOs are incompatible with loop-ext4 extraction.*
