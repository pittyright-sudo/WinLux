use crate::model::{BundleManifest, InstalledDistro, IsoBootPreset, IsoProbeInfo};
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct VolumeInfo {
    pub letter: String,
    pub label: String,
    pub fs_type: String,
    pub total_gib: f64,
    pub free_gib: f64,
    pub uuid: Option<String>,
    pub is_system: bool,
    pub is_removable: bool,
    pub is_usb_bus: bool,
    pub health_warning: Option<String>,
}

impl VolumeInfo {
    pub fn display_name(&self) -> String {
        let lbl = if self.label.is_empty() {
            "Local Disk"
        } else {
            &self.label
        };
        let usb = if self.is_removable || self.is_usb_bus {
            " [USB]"
        } else {
            ""
        };
        format!(
            "{}:\\ {}{} ({}, {:.1} / {:.1} GiB free)",
            self.letter, lbl, usb, self.fs_type, self.free_gib, self.total_gib
        )
    }

    pub fn used_fraction(&self) -> f32 {
        if self.total_gib <= 0.0 {
            0.0
        } else {
            ((self.total_gib - self.free_gib) / self.total_gib).clamp(0.0, 1.0) as f32
        }
    }
}

#[derive(Debug, Clone)]
pub struct PhysicalDiskInfo {
    pub number: u32,
    pub friendly_name: String,
    pub size_gib: f64,
    pub bus_type: String,
    pub is_system: bool,
    pub is_readonly: bool,
}

impl PhysicalDiskInfo {
    pub fn is_locked(&self) -> bool {
        self.is_system || self.is_readonly
    }

    pub fn display_name(&self) -> String {
        let tag = if self.is_system {
            " [WINDOWS OS - PROTECTED]"
        } else if self.is_readonly {
            " [READ-ONLY - LOCKED]"
        } else {
            ""
        };
        format!(
            "Disk {}: {} — {:.1} GiB ({}){}",
            self.number, self.friendly_name, self.size_gib, self.bus_type, tag
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct BundleArtifacts {
    #[allow(dead_code)]
    pub dir: Option<PathBuf>,
    pub rootfs_zst: Option<PathBuf>,
    pub grub_efi: Option<PathBuf>,
    pub manifest: Option<PathBuf>,
    pub manifest_info: Option<BundleManifest>,
    pub icon_ico: Option<PathBuf>,
    pub shim_efi: Option<PathBuf>,
    pub mm_efi: Option<PathBuf>,
    pub mok_cer: Option<PathBuf>,
    pub vmlinuz: Option<PathBuf>,
    pub initramfs: Option<PathBuf>,
}

impl BundleArtifacts {
    pub fn is_ready(&self) -> bool {
        self.rootfs_zst.is_some() && self.grub_efi.is_some() && self.manifest_info.is_some()
    }

    pub fn has_secure_boot(&self) -> bool {
        self.shim_efi.is_some()
            && self.mm_efi.is_some()
            && self.mok_cer.is_some()
            && self.vmlinuz.is_some()
            && self.initramfs.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct SystemSnapshot {
    pub is_windows: bool,
    pub uefi_mode: bool,
    pub secure_boot_enabled: bool,
    pub fast_startup_enabled: Option<bool>,
    /// Windows keeps local time in the hardware clock. False if it uses UTC or if that is unknown.
    pub hardware_clock_local: bool,
    pub volumes: Vec<VolumeInfo>,
    pub disks: Vec<PhysicalDiskInfo>,
    pub installed: Vec<InstalledDistro>,
}

/// Host timezone as an IANA name (e.g. `Asia/Amman`), or `None` if it cannot be determined.
pub fn detect_timezone() -> Option<String> {
    let tz = iana_time_zone::get_timezone().ok()?;
    let tz = tz.trim();
    (!tz.is_empty()).then(|| modern_timezone_name(tz).to_string())
}

/// Windows still reports some pre-rename IANA names. Debian and Ubuntu ship those only in the
/// optional `tzdata-legacy` package, so an unmapped name would silently leave Linux on UTC.
fn modern_timezone_name(tz: &str) -> &str {
    match tz {
        "Africa/Asmera" => "Africa/Asmara",
        "America/Buenos_Aires" => "America/Argentina/Buenos_Aires",
        "America/Catamarca" => "America/Argentina/Catamarca",
        "America/Coral_Harbour" => "America/Atikokan",
        "America/Cordoba" => "America/Argentina/Cordoba",
        "America/Godthab" => "America/Nuuk",
        "America/Indianapolis" => "America/Indiana/Indianapolis",
        "America/Jujuy" => "America/Argentina/Jujuy",
        "America/Louisville" => "America/Kentucky/Louisville",
        "America/Mendoza" => "America/Argentina/Mendoza",
        "Asia/Calcutta" => "Asia/Kolkata",
        "Asia/Katmandu" => "Asia/Kathmandu",
        "Asia/Rangoon" => "Asia/Yangon",
        "Asia/Saigon" => "Asia/Ho_Chi_Minh",
        "Atlantic/Faeroe" => "Atlantic/Faroe",
        "Europe/Kiev" => "Europe/Kyiv",
        "Pacific/Enderbury" => "Pacific/Kanton",
        "Pacific/Ponape" => "Pacific/Pohnpei",
        "Pacific/Truk" => "Pacific/Chuuk",
        other => other,
    }
}

pub fn find_bundled_grub_efi() -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.to_path_buf());
            dirs.push(d.join("boot"));
            dirs.push(d.join("grub"));
        }
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local_app).join("WinLux"));
    }
    dirs.push(PathBuf::from("."));
    dirs.push(PathBuf::from("boot"));
    dirs.push(PathBuf::from("grub"));

    for d in dirs {
        for name in ["winlux-grubx64-v2.efi", "winlux-grubx64.efi", "grubx64.efi"] {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn infer_distro_and_preset_from_name(name: &str) -> (Option<String>, IsoBootPreset) {
    let lower = name.to_ascii_lowercase();
    if lower.contains("cachyos") {
        (Some("cachyos".to_string()), IsoBootPreset::ArchIso)
    } else if lower.contains("ubuntu") {
        (Some("ubuntu".to_string()), IsoBootPreset::UbuntuCasper)
    } else if lower.contains("mint") || lower.contains("linuxmint") {
        (Some("mint".to_string()), IsoBootPreset::UbuntuCasper)
    } else if lower.contains("fedora") {
        (Some("fedora".to_string()), IsoBootPreset::FedoraDracut)
    } else if lower.contains("debian") {
        (Some("debian".to_string()), IsoBootPreset::DebianLive)
    } else if lower.contains("arch") {
        (Some("arch".to_string()), IsoBootPreset::ArchIso)
    } else {
        (None, IsoBootPreset::Auto)
    }
}

pub fn probe_iso_file(path: &Path, custom_grub_efi: Option<&Path>) -> IsoProbeInfo {
    let mut info = IsoProbeInfo {
        iso_path: path.to_path_buf(),
        ..Default::default()
    };

    if let Some(custom) = custom_grub_efi {
        if custom.is_file() {
            info.external_grub_efi = Some(custom.to_path_buf());
        }
    }
    if info.external_grub_efi.is_none() {
        info.external_grub_efi = find_bundled_grub_efi();
    }

    if !path.is_file() {
        return info;
    }

    if let Ok(meta) = std::fs::metadata(path) {
        info.file_size_bytes = meta.len();
    }

    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let (detected_id, detected_preset) = infer_distro_and_preset_from_name(&file_name);
    info.detected_distro_id = detected_id;
    info.detected_preset = detected_preset;

    #[cfg(windows)]
    {
        if let Some(inspected) = inspect_iso_windows(path) {
            if !inspected.volume_label.is_empty() {
                let (lbl_id, lbl_preset) =
                    infer_distro_and_preset_from_name(&inspected.volume_label);
                if info.detected_distro_id.is_none() {
                    info.detected_distro_id = lbl_id;
                }
                if info.detected_preset == IsoBootPreset::Auto && lbl_preset != IsoBootPreset::Auto
                {
                    info.detected_preset = lbl_preset;
                }
                info.volume_label = inspected.volume_label;
            }
            info.has_loopback_cfg = inspected.has_loopback_cfg;
            if inspected.has_loopback_cfg {
                info.detected_preset = IsoBootPreset::LoopbackCfg;
            }
            if inspected.kernel_path.is_some() {
                info.kernel_path = inspected.kernel_path;
            }
            if inspected.initrd_path.is_some() {
                info.initrd_path = inspected.initrd_path;
            }
            if inspected.efi_loader_in_iso.is_some() {
                info.efi_loader_in_iso = inspected.efi_loader_in_iso;
            }
            if info.detected_preset == IsoBootPreset::Auto {
                if let Some(k) = &info.kernel_path {
                    if k.starts_with("/casper/") {
                        info.detected_preset = IsoBootPreset::UbuntuCasper;
                    } else if k.starts_with("/arch/") {
                        info.detected_preset = IsoBootPreset::ArchIso;
                    } else if k.starts_with("/images/pxeboot/") {
                        info.detected_preset = IsoBootPreset::FedoraDracut;
                    } else if k.starts_with("/live/") {
                        info.detected_preset = IsoBootPreset::DebianLive;
                    }
                }
            }
        }
    }

    info
}

#[cfg(windows)]
struct IsoWinInspection {
    volume_label: String,
    has_loopback_cfg: bool,
    kernel_path: Option<String>,
    initrd_path: Option<String>,
    efi_loader_in_iso: Option<String>,
}

#[cfg(windows)]
fn inspect_iso_windows(path: &Path) -> Option<IsoWinInspection> {
    let escaped = path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $p = '{escaped}'\n\
         $img = $null\n\
         try {{\n\
           $img = Mount-DiskImage -ImagePath $p -PassThru -StorageType ISO\n\
           $vol = $img | Get-Volume\n\
           $drv = $vol.DriveLetter\n\
           if (-not $drv) {{ return }}\n\
           $root = \"$drv`:\"\n\
           $loop = Test-Path \"$root\\boot\\grub\\loopback.cfg\"\n\
           $kernel = $null; $initrd = $null; $efi = $null\n\
           foreach ($c in @(\n\
             @('/casper/vmlinuz','/casper/initrd'),\n\
             @('/casper/vmlinuz','/casper/initrd.lz'),\n\
             @('/arch/boot/x86_64/vmlinuz-linux','/arch/boot/x86_64/initramfs-linux.img'),\n\
             @('/arch/boot/x86_64/vmlinuz-linux-cachyos','/arch/boot/x86_64/initramfs-linux-cachyos.img'),\n\
             @('/images/pxeboot/vmlinuz','/images/pxeboot/initrd.img'),\n\
             @('/live/vmlinuz','/live/initrd.img')\n\
           )) {{\n\
             $kp = $root + ($c[0] -replace '/','\\')\n\
             $ip = $root + ($c[1] -replace '/','\\')\n\
             if ((Test-Path $kp) -and (Test-Path $ip)) {{ $kernel = $c[0]; $initrd = $c[1]; break }}\n\
           }}\n\
           if (Test-Path \"$root\\EFI\\BOOT\\grubx64.efi\") {{ $efi = '\\EFI\\BOOT\\grubx64.efi' }}\n\
           elseif (Test-Path \"$root\\EFI\\BOOT\\BOOTX64.EFI\") {{ $efi = '\\EFI\\BOOT\\BOOTX64.EFI' }}\n\
           [PSCustomObject]@{{\n\
             label = [string]$vol.FileSystemLabel\n\
             loopback = [bool]$loop\n\
             kernel = $kernel\n\
             initrd = $initrd\n\
             efi = $efi\n\
           }} | ConvertTo-Json -Compress\n\
         }} finally {{\n\
           if ($img) {{ Dismount-DiskImage -ImagePath $p -ErrorAction SilentlyContinue | Out-Null }}\n\
         }}"
    );
    let out = run_ps(&script);
    let val = serde_json::from_str::<serde_json::Value>(&out).ok()?;
    Some(IsoWinInspection {
        volume_label: val["label"].as_str().unwrap_or("").trim().to_string(),
        has_loopback_cfg: val["loopback"].as_bool().unwrap_or(false),
        kernel_path: val["kernel"].as_str().map(|s| s.to_string()),
        initrd_path: val["initrd"].as_str().map(|s| s.to_string()),
        efi_loader_in_iso: val["efi"].as_str().map(|s| s.to_string()),
    })
}

pub fn probe_bundle_dir(dir: &Path) -> BundleArtifacts {
    let mut a = BundleArtifacts {
        dir: Some(dir.to_path_buf()),
        ..Default::default()
    };
    if !dir.is_dir() {
        return a;
    }

    for name in ["rootfs.img.zst", "pengvin-os-rootfs.img.zst"] {
        let p = dir.join(name);
        if p.is_file() {
            a.rootfs_zst = Some(p);
            break;
        }
    }
    for name in ["winlux-grubx64.efi", "grubx64.efi", "pengvin-grubx64.efi"] {
        let p = dir.join(name);
        if p.is_file() {
            a.grub_efi = Some(p);
            break;
        }
    }
    for name in ["winlux-manifest.json", "manifest.json"] {
        let p = dir.join(name);
        if p.is_file() {
            if let Ok(txt) = std::fs::read_to_string(&p) {
                a.manifest_info = serde_json::from_str::<BundleManifest>(&txt).ok();
            }
            a.manifest = Some(p);
            break;
        }
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("ico") {
                a.icon_ico = Some(p);
                break;
            }
        }
    }
    for (dst, names) in [
        (&mut a.shim_efi, &["shimx64.efi"][..]),
        (&mut a.mm_efi, &["mmx64.efi"][..]),
        (&mut a.mok_cer, &["winlux-mok.cer", "mok.cer"][..]),
        (&mut a.vmlinuz, &["vmlinuz", "winlux-vmlinuz"][..]),
        (
            &mut a.initramfs,
            &["initramfs.img", "winlux-initramfs.img"][..],
        ),
    ] {
        for name in names {
            let p = dir.join(name);
            if p.is_file() {
                *dst = Some(p);
                break;
            }
        }
    }
    a
}

pub fn registry_file_path() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA")
        .ok()
        .map(|d| PathBuf::from(d).join("WinLux").join("installed-dirs.json"))
}

pub fn register_install_dir(dir: &Path) {
    let Some(reg_path) = registry_file_path() else {
        return;
    };
    let dir_str = dir.to_string_lossy().to_string();
    if dir_str.trim().is_empty() {
        return;
    }
    let mut dirs: Vec<String> = std::fs::read_to_string(&reg_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if !dirs.iter().any(|d| d.eq_ignore_ascii_case(&dir_str)) {
        dirs.push(dir_str);
        if let Some(parent) = reg_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&dirs) {
            let _ = std::fs::write(&reg_path, json);
        }
    }
}

pub fn unregister_install_dir(dir: &str) {
    let Some(reg_path) = registry_file_path() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&reg_path) else {
        return;
    };
    let Ok(mut dirs) = serde_json::from_str::<Vec<String>>(&text) else {
        return;
    };
    let before = dirs.len();
    dirs.retain(|d| !d.eq_ignore_ascii_case(dir.trim()));
    if dirs.len() != before {
        if let Ok(json) = serde_json::to_string_pretty(&dirs) {
            let _ = std::fs::write(&reg_path, json);
        }
    }
}

#[cfg(windows)]
fn discover_install_dirs_from_desktop_shortcuts() -> Vec<PathBuf> {
    let script = "$d = [Environment]::GetFolderPath('Desktop'); \
                  $ws = New-Object -ComObject WScript.Shell; \
                  $dirs = @(); \
                  Get-ChildItem -Path $d -Filter 'Launch *.lnk' -ErrorAction SilentlyContinue | ForEach-Object { \
                    try { \
                      $t = $ws.CreateShortcut($_.FullName).TargetPath; \
                      if ($t) { $p = Split-Path -Parent $t; if ($p) { $dirs += $p } } \
                    } catch {} \
                  }; \
                  $dirs | Sort-Object -Unique";
    run_ps(script)
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

pub fn scan_installed_distros(volumes: &[VolumeInfo]) -> Vec<InstalledDistro> {
    let mut found = Vec::new();
    let mut seen_dirs = std::collections::HashSet::<String>::new();

    let mut try_load_dir = |dir: &Path, sync_to_registry: bool| {
        let meta = dir.join("winlux-meta.json");
        if !meta.is_file() {
            return;
        }
        let Ok(txt) = std::fs::read_to_string(&meta) else {
            return;
        };
        let Ok(mut info) = serde_json::from_str::<InstalledDistro>(&txt) else {
            return;
        };
        if info.install_dir.trim().is_empty() {
            info.install_dir = dir.to_string_lossy().to_string();
        }
        let key = info.install_dir.trim_end_matches(['\\', '/']).to_ascii_lowercase();
        if !key.is_empty() && seen_dirs.insert(key) {
            if sync_to_registry {
                register_install_dir(dir);
            }
            found.push(info);
        }
    };

    #[cfg(windows)]
    {
        // 1. Check persisted registry of custom install folders
        if let Some(reg_path) = registry_file_path() {
            if let Ok(txt) = std::fs::read_to_string(&reg_path) {
                if let Ok(dirs) = serde_json::from_str::<Vec<String>>(&txt) {
                    for d in dirs {
                        try_load_dir(Path::new(&d), false);
                    }
                }
            }
        }

        // 2. Check standard <Drive>:\WinLux\* and <Drive>:\WinLux\winlux-meta.json
        for vol in volumes {
            let root = PathBuf::from(format!("{}:\\WinLux", vol.letter));
            try_load_dir(&root, false);
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    try_load_dir(&entry.path(), false);
                }
            }
        }

        // 3. Retroactively discover custom-folder installs from Desktop 'Launch *.lnk' shortcuts
        for dir in discover_install_dirs_from_desktop_shortcuts() {
            try_load_dir(&dir, true);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = volumes;
        if let Ok(root) = std::env::var("WINLUX_PREVIEW_ROOT") {
            let root_p = PathBuf::from(root);
            try_load_dir(&root_p, false);
            if let Ok(entries) = std::fs::read_dir(&root_p) {
                for entry in entries.flatten() {
                    try_load_dir(&entry.path(), false);
                }
            }
        }
    }
    found.sort_by(|a, b| a.distro_name.cmp(&b.distro_name));
    found
}

pub fn disable_fast_startup() -> Result<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("powercfg.exe")
            .args(["/h", "off"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        if !out.status.success() {
            bail!(
                "powercfg /h off failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        return Ok("Disabled Windows Fast Startup & hibernation (powercfg /h off).".to_string());
    }
    #[cfg(not(windows))]
    {
        Ok("Preview mode: on Windows this runs 'powercfg /h off'.".to_string())
    }
}

pub fn probe_system() -> SystemSnapshot {
    #[cfg(windows)]
    {
        return probe_windows_system();
    }
    #[cfg(not(windows))]
    {
        let volumes = vec![
            VolumeInfo {
                letter: "C".to_string(),
                label: "Windows OS".to_string(),
                fs_type: "NTFS".to_string(),
                total_gib: 476.0,
                free_gib: 248.5,
                uuid: Some("F0125001124FCAF4".to_string()),
                is_system: true,
                is_removable: false,
                is_usb_bus: false,
                health_warning: None,
            },
            VolumeInfo {
                letter: "D".to_string(),
                label: "Games & Data".to_string(),
                fs_type: "NTFS".to_string(),
                total_gib: 931.5,
                free_gib: 512.0,
                uuid: Some("A1B2C3D4E5F60708".to_string()),
                is_system: false,
                is_removable: false,
                is_usb_bus: false,
                health_warning: None,
            },
            VolumeInfo {
                letter: "E".to_string(),
                label: "USB Drive".to_string(),
                fs_type: "exFAT".to_string(),
                total_gib: 119.2,
                free_gib: 96.4,
                uuid: Some("11223344".to_string()),
                is_system: false,
                is_removable: true,
                is_usb_bus: true,
                health_warning: None,
            },
        ];
        let disks = vec![
            PhysicalDiskInfo {
                number: 0,
                friendly_name: "NVMe SSD (Preview)".to_string(),
                size_gib: 476.9,
                bus_type: "NVMe".to_string(),
                is_system: true,
                is_readonly: false,
            },
            PhysicalDiskInfo {
                number: 1,
                friendly_name: "Secondary SSD (Preview)".to_string(),
                size_gib: 931.5,
                bus_type: "NVMe".to_string(),
                is_system: false,
                is_readonly: false,
            },
        ];
        let installed = scan_installed_distros(&volumes);
        SystemSnapshot {
            is_windows: false,
            uefi_mode: true,
            secure_boot_enabled: false,
            fast_startup_enabled: Some(false),
            hardware_clock_local: false,
            volumes,
            disks,
            installed,
        }
    }
}

#[cfg(windows)]
fn run_ps(script: &str) -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

#[cfg(windows)]
pub fn query_volume_uuid(letter: &str, fs_type: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if fs_type.eq_ignore_ascii_case("NTFS") {
        let target = format!("{letter}:");
        let out = std::process::Command::new("fsutil.exe")
            .args(["fsinfo", "ntfsinfo", &target])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.to_ascii_lowercase().contains("ntfs volume serial number") {
                    if let Some((_, rhs)) = line.split_once(':') {
                        let cleaned = rhs
                            .trim()
                            .trim_start_matches("0x")
                            .trim_start_matches("0X")
                            .to_ascii_uppercase();
                        if !cleaned.is_empty() && cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
                            return Some(cleaned);
                        }
                    }
                }
            }
        }
    }

    let script = format!(
        "(Get-CimInstance Win32_LogicalDisk -Filter \"DeviceID='{letter}:'\").VolumeSerialNumber"
    );
    let serial = run_ps(&script).trim().to_ascii_uppercase();
    if !serial.is_empty() && serial.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(serial)
    } else {
        None
    }
}

#[cfg(windows)]
fn probe_windows_system() -> SystemSnapshot {
    let sys_drive = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "C:".to_string())
        .trim_end_matches(':')
        .to_uppercase();

    let usb_letters_raw = run_ps(
        "try { @(Get-Partition | Where-Object { $_.DriveLetter } | ForEach-Object { $d = Get-Disk -Number $_.DiskNumber -ErrorAction SilentlyContinue; if ($d -and $d.BusType -eq 'USB') { [string]$_.DriveLetter } }) -join ',' } catch { '' }",
    );
    let usb_letters: std::collections::HashSet<String> = usb_letters_raw
        .split(',')
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .collect();

    let vols_json = run_ps(
        "Get-Volume | Where-Object { $_.DriveLetter -and ($_.DriveType -eq 'Fixed' -or $_.DriveType -eq 'Removable') -and $_.FileSystem } | \
         Select-Object DriveLetter,FileSystemLabel,FileSystem,DriveType,Size,SizeRemaining,HealthStatus,OperationalStatus | ConvertTo-Json -Compress",
    );
    let mut volumes = Vec::new();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&vols_json) {
        let arr = match val {
            serde_json::Value::Array(a) => a,
            other => vec![other],
        };
        for item in arr {
            let letter = item["DriveLetter"].as_str().unwrap_or("").to_uppercase();
            if letter.is_empty() {
                continue;
            }
            let fs_type = item["FileSystem"].as_str().unwrap_or("NTFS").to_string();
            let is_removable = item["DriveType"]
                .as_str()
                .is_some_and(|t| t.eq_ignore_ascii_case("Removable"));
            let total = item["Size"].as_f64().unwrap_or(0.0) / (1024.0 * 1024.0 * 1024.0);
            let free = item["SizeRemaining"].as_f64().unwrap_or(0.0) / (1024.0 * 1024.0 * 1024.0);
            let health_status = item["HealthStatus"].as_str().unwrap_or("Healthy");
            let op_status = item["OperationalStatus"].as_str().unwrap_or("OK");
            let dirty_out = {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                std::process::Command::new("fsutil.exe")
                    .args(["dirty", "query", &format!("{letter}:")])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase())
                    .unwrap_or_default()
            };
            let is_dirty = dirty_out.contains("is dirty");
            let health_warning = if is_dirty
                || !health_status.eq_ignore_ascii_case("Healthy")
                || op_status.to_ascii_lowercase().contains("scan")
                || op_status.to_ascii_lowercase().contains("repair")
            {
                Some(if is_dirty {
                    format!("Dirty ({op_status})")
                } else {
                    format!("{health_status} ({op_status})")
                })
            } else {
                None
            };
            let is_usb_bus = is_removable || usb_letters.contains(&letter);
            let uuid = query_volume_uuid(&letter, &fs_type);
            volumes.push(VolumeInfo {
                is_system: letter == sys_drive,
                is_removable,
                is_usb_bus,
                health_warning,
                label: item["FileSystemLabel"].as_str().unwrap_or("").to_string(),
                fs_type,
                total_gib: total,
                free_gib: free,
                uuid,
                letter,
            });
        }
    }
    volumes.sort_by(|a, b| a.letter.cmp(&b.letter));

    let disks_json = run_ps(
        "$sysDrv = ($env:SystemDrive).TrimEnd(':'); \
         Get-Disk | ForEach-Object { \
           $dn = $_.Number; \
           $parts = Get-Partition -DiskNumber $dn -ErrorAction SilentlyContinue; \
           $prot = [bool]$_.IsSystem -or [bool]$_.IsBoot; \
           foreach ($p in $parts) { \
             if ($p.IsSystem -or $p.IsBoot -or $p.Type -eq 'System' -or $p.Type -eq 'Recovery') { $prot = $true } \
             if ($p.DriveLetter) { \
               $dl = ([string]$p.DriveLetter).TrimEnd(':'); \
               if ($dl -ieq $sysDrv) { $prot = $true } \
               if (Test-Path ($dl + ':\\Windows\\System32\\ntoskrnl.exe')) { $prot = $true } \
             } \
           } \
           [PSCustomObject]@{ \
             Number = $dn; FriendlyName = $_.FriendlyName; Size = $_.Size; \
             BusType = [string]$_.BusType; IsSystem = $prot; IsReadOnly = [bool]$_.IsReadOnly \
           } \
         } | ConvertTo-Json -Compress",
    );
    let mut disks = Vec::new();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&disks_json) {
        let arr = match val {
            serde_json::Value::Array(a) => a,
            other => vec![other],
        };
        for item in arr {
            disks.push(PhysicalDiskInfo {
                number: item["Number"].as_u64().unwrap_or(0) as u32,
                friendly_name: item["FriendlyName"].as_str().unwrap_or("Disk").to_string(),
                size_gib: item["Size"].as_f64().unwrap_or(0.0) / (1024.0 * 1024.0 * 1024.0),
                bus_type: item["BusType"].as_str().unwrap_or("").to_string(),
                is_system: item["IsSystem"].as_bool().unwrap_or(false)
                    || item["IsBoot"].as_bool().unwrap_or(false),
                is_readonly: item["IsReadOnly"].as_bool().unwrap_or(false),
            });
        }
    }

    let sb_out = run_ps(
        "try { if (Confirm-SecureBootUEFI) { 'ON' } else { 'OFF' } } catch { 'LEGACY' }",
    );
    let (uefi_mode, secure_boot_enabled) = match sb_out.as_str() {
        "ON" => (true, true),
        "OFF" => (true, false),
        _ => (
            run_ps("if (Test-Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State') { '1' } else { '0' }") == "1",
            false,
        ),
    };

    let fast = run_ps(
        "try { (Get-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power' -Name HiberbootEnabled -ErrorAction Stop).HiberbootEnabled } catch { '' }",
    );
    let fast_startup_enabled = match fast.as_str() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    };
    let hardware_clock_local = run_ps(
        "try { if ((Get-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\TimeZoneInformation' -ErrorAction Stop).RealTimeIsUniversal) { 'utc' } else { 'local' } } catch { '' }",
    ) == "local";
    let installed = scan_installed_distros(&volumes);

    SystemSnapshot {
        is_windows: true,
        uefi_mode,
        secure_boot_enabled,
        fast_startup_enabled,
        hardware_clock_local,
        volumes,
        disks,
        installed,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveCheckOutcome {
    Clean { drive: String, detail: String },
    ErrorsFound { drive: String, detail: String },
    RepairScheduledOnReboot { drive: String, detail: String },
    Failed { drive: String, detail: String },
}

impl DriveCheckOutcome {
    pub fn drive(&self) -> &str {
        match self {
            Self::Clean { drive, .. }
            | Self::ErrorsFound { drive, .. }
            | Self::RepairScheduledOnReboot { drive, .. }
            | Self::Failed { drive, .. } => drive,
        }
    }
}

pub fn classify_repair_volume_output(
    drive: &str,
    raw: &str,
    is_dirty: bool,
) -> DriveCheckOutcome {
    let d = drive.trim().trim_end_matches(':').to_uppercase();
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let explicit_clean = lower.contains("noerrorsfound")
        || lower.contains("found no problems")
        || lower.contains("no further action is required");
    let explicit_errors = lower.contains("spotfixneeded")
        || lower.contains("offlinescanandfix")
        || lower.contains("fullrepair")
        || (!lower.contains("noerrorsfound") && lower.contains("errorsfound"))
        || lower.contains("errors found")
        || lower.contains("found problems");
    if is_dirty || explicit_errors {
        let detail = if is_dirty {
            format!("Drive {d}:\\ is flagged dirty ({trimmed}). Repair required before installing.")
        } else {
            format!("Drive {d}:\\ reported filesystem errors ({trimmed}). Repair required before installing.")
        };
        DriveCheckOutcome::ErrorsFound { drive: d, detail }
    } else if explicit_clean {
        DriveCheckOutcome::Clean {
            drive: d.clone(),
            detail: format!("Drive {d}:\\ verified clean (0 filesystem errors)."),
        }
    } else {
        let detail = if trimmed.is_empty() {
            format!("Could not verify drive {d}:\\ health. Try running as Administrator.")
        } else {
            format!("Drive {d}:\\ scan returned unexpected status: {trimmed}")
        };
        DriveCheckOutcome::Failed { drive: d, detail }
    }
}

pub fn scan_drive_health(drive_letter: &str) -> DriveCheckOutcome {
    let d = drive_letter
        .trim()
        .trim_end_matches(':')
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_default();
    if d.is_empty() || !d.chars().all(|c| c.is_ascii_alphabetic()) {
        return DriveCheckOutcome::Failed {
            drive: d,
            detail: "Invalid drive letter.".to_string(),
        };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let dirty_out = std::process::Command::new("fsutil.exe")
            .args(["dirty", "query", &format!("{d}:")])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase())
            .unwrap_or_default();
        let is_dirty = dirty_out.contains("is dirty");

        let ps_out = run_ps(&format!(
            "try {{ (Repair-Volume -DriveLetter '{d}' -Scan -ErrorAction Stop) | Out-String }} catch {{ 'ERR:' + $_.Exception.Message }}"
        ));
        if !ps_out.starts_with("ERR:") && !ps_out.is_empty() {
            return classify_repair_volume_output(&d, &ps_out, is_dirty);
        }

        // Fallback to read-only chkdsk (covers exFAT/FAT32 or older PowerShell storage providers)
        let chk = std::process::Command::new("chkdsk.exe")
            .args([&format!("{d}:")])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match chk {
            Ok(out) => {
                let text = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                classify_repair_volume_output(&d, &text, is_dirty)
            }
            Err(e) => DriveCheckOutcome::Failed {
                drive: d,
                detail: format!("Failed running drive check: {e}"),
            },
        }
    }
    #[cfg(not(windows))]
    {
        DriveCheckOutcome::Clean {
            drive: d.clone(),
            detail: format!("Preview mode: drive {d}:\\ marked clean."),
        }
    }
}

pub fn repair_drive_health(drive_letter: &str, is_system: bool) -> DriveCheckOutcome {
    let d = drive_letter
        .trim()
        .trim_end_matches(':')
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_default();
    if d.is_empty() || !d.chars().all(|c| c.is_ascii_alphabetic()) {
        return DriveCheckOutcome::Failed {
            drive: d,
            detail: "Invalid drive letter.".to_string(),
        };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        if is_system {
            let out = std::process::Command::new("cmd.exe")
                .args(["/C", &format!("echo Y| chkdsk {d}: /f")])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            match out {
                Ok(o) => {
                    let text = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    let lower = text.to_ascii_lowercase();
                    if lower.contains("next time") || lower.contains("scheduled") {
                        DriveCheckOutcome::RepairScheduledOnReboot {
                            drive: d.clone(),
                            detail: format!(
                                "Scheduled chkdsk {d}: /f on next reboot. Restart Windows now so NTFS repairs cleanly, then reopen WinLux."
                            ),
                        }
                    } else {
                        DriveCheckOutcome::Failed {
                            drive: d,
                            detail: format!("Could not schedule repair: {}", text.trim()),
                        }
                    }
                }
                Err(e) => DriveCheckOutcome::Failed {
                    drive: d,
                    detail: format!("Failed running chkdsk: {e}"),
                },
            }
        } else {
            let out = std::process::Command::new("chkdsk.exe")
                .args([&format!("{d}:"), "/f", "/x"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            match out {
                Ok(o) if o.status.success() => scan_drive_health(&d),
                Ok(o) => {
                    let text = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    let lower = text.to_ascii_lowercase();
                    if lower.contains("cannot lock") || lower.contains("in use") {
                        DriveCheckOutcome::ErrorsFound {
                            drive: d.clone(),
                            detail: format!(
                                "Drive {d}:\\ is currently in use by another program. Close open folders/apps on {d}:\\ and click Repair Drive again."
                            ),
                        }
                    } else {
                        // Re-scan to see if repairs succeeded despite non-zero exit
                        let recheck = scan_drive_health(&d);
                        if matches!(recheck, DriveCheckOutcome::Clean { .. }) {
                            recheck
                        } else {
                            DriveCheckOutcome::ErrorsFound {
                                drive: d,
                                detail: format!(
                                    "Repair did not clear all errors: {}",
                                    text.lines().last().unwrap_or("chkdsk failed").trim()
                                ),
                            }
                        }
                    }
                }
                Err(e) => DriveCheckOutcome::Failed {
                    drive: d,
                    detail: format!("Failed running chkdsk: {e}"),
                },
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = is_system;
        DriveCheckOutcome::Clean {
            drive: d.clone(),
            detail: format!("Preview mode: drive {d}:\\ repaired."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_repair_volume_output_handles_clean_and_dirty_states() {
        assert!(matches!(
            classify_repair_volume_output("F", "NoErrorsFound\r\n", false),
            DriveCheckOutcome::Clean { .. }
        ));
        assert!(matches!(
            classify_repair_volume_output("F", "NoErrorsFound", true),
            DriveCheckOutcome::ErrorsFound { .. }
        ));
        assert!(matches!(
            classify_repair_volume_output("C", "OfflineScanAndFix", false),
            DriveCheckOutcome::ErrorsFound { .. }
        ));
        assert!(matches!(
            classify_repair_volume_output("D", "SpotFixNeeded", false),
            DriveCheckOutcome::ErrorsFound { .. }
        ));
        assert!(matches!(
            classify_repair_volume_output(
                "E",
                "Windows has scanned the file system and found no problems.",
                false
            ),
            DriveCheckOutcome::Clean { .. }
        ));
    }

    #[test]
    fn legacy_timezone_names_are_modernized() {
        assert_eq!(modern_timezone_name("Asia/Calcutta"), "Asia/Kolkata");
        assert_eq!(modern_timezone_name("Europe/Kiev"), "Europe/Kyiv");
        assert_eq!(modern_timezone_name("Asia/Amman"), "Asia/Amman");
    }

    #[cfg(windows)]
    #[test]
    fn detects_windows_timezone_as_iana_name() {
        let tz = detect_timezone().expect("Windows timezone should be detectable");
        println!("detected timezone: {tz}");
        assert!(tz == "UTC" || tz.contains('/'), "not an IANA name: {tz}");
    }
}
