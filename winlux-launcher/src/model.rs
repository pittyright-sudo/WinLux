use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum InstallMode {
    #[default]
    #[serde(rename = "loop-ntfs")]
    LoopNtfs,
    #[serde(rename = "dedicated-drive")]
    DedicatedDrive,
}

impl InstallMode {
    pub fn label(self) -> &'static str {
        match self {
            InstallMode::LoopNtfs => "Loop Image on Windows Drive (No Repartitioning)",
            InstallMode::DedicatedDrive => "Dedicated Whole Drive (Non-Windows SSD/USB)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum InstallSourceKind {
    #[serde(rename = "iso-persistent")]
    IsoPersistent,
    #[serde(rename = "iso")]
    Iso,
    #[default]
    #[serde(rename = "bundle")]
    Bundle,
}

impl InstallSourceKind {
    pub fn short_badge(self) -> &'static str {
        match self {
            InstallSourceKind::IsoPersistent => "Persistent ISO",
            InstallSourceKind::Iso => "Live ISO",
            InstallSourceKind::Bundle => "Persistent Loop",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum IsoBootPreset {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "loopback-cfg")]
    LoopbackCfg,
    #[serde(rename = "ubuntu-casper")]
    UbuntuCasper,
    #[serde(rename = "arch-iso")]
    ArchIso,
    #[serde(rename = "fedora-dracut")]
    FedoraDracut,
    #[serde(rename = "debian-live")]
    DebianLive,
}

impl IsoBootPreset {
    pub fn all() -> &'static [IsoBootPreset] {
        &[
            IsoBootPreset::Auto,
            IsoBootPreset::LoopbackCfg,
            IsoBootPreset::UbuntuCasper,
            IsoBootPreset::ArchIso,
            IsoBootPreset::FedoraDracut,
            IsoBootPreset::DebianLive,
        ]
    }

    pub fn id(self) -> &'static str {
        match self {
            IsoBootPreset::Auto => "auto",
            IsoBootPreset::LoopbackCfg => "loopback-cfg",
            IsoBootPreset::UbuntuCasper => "ubuntu-casper",
            IsoBootPreset::ArchIso => "arch-iso",
            IsoBootPreset::FedoraDracut => "fedora-dracut",
            IsoBootPreset::DebianLive => "debian-live",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            IsoBootPreset::Auto => "Auto-detect",
            IsoBootPreset::LoopbackCfg => "loopback.cfg (Standard)",
            IsoBootPreset::UbuntuCasper => "Ubuntu / Mint (Casper)",
            IsoBootPreset::ArchIso => "Arch / CachyOS (archiso)",
            IsoBootPreset::FedoraDracut => "Fedora (Dracut Live)",
            IsoBootPreset::DebianLive => "Debian Live",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct IsoProbeInfo {
    pub iso_path: PathBuf,
    pub file_size_bytes: u64,
    pub volume_label: String,
    pub detected_preset: IsoBootPreset,
    pub detected_distro_id: Option<String>,
    pub kernel_path: Option<String>,
    pub initrd_path: Option<String>,
    pub has_loopback_cfg: bool,
    pub efi_loader_in_iso: Option<String>,
    pub external_grub_efi: Option<PathBuf>,
}

impl IsoProbeInfo {
    pub fn is_ready(&self) -> bool {
        self.iso_path.is_file() && self.file_size_bytes > 0
    }

    pub fn size_gib(&self) -> f64 {
        self.file_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PostInstallRunAs {
    #[default]
    #[serde(rename = "user")]
    User,
    #[serde(rename = "root")]
    Root,
}

impl PostInstallRunAs {
    pub fn label(self) -> &'static str {
        match self {
            PostInstallRunAs::User => "Normal User (Recommended)",
            PostInstallRunAs::Root => "Root (Unattended Service)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostInstallSection {
    pub filename: String,
    pub relative_path: String,
    pub interpreter: String,
    pub run_as: PostInstallRunAs,
    pub auto_run: bool,
}

pub fn detect_script_interpreter(path: &str) -> Option<&'static str> {
    let lower = path.trim().to_ascii_lowercase();
    if lower.ends_with(".sh") || lower.ends_with(".bash") {
        Some("bash")
    } else if lower.ends_with(".py") {
        Some("python3")
    } else if lower.ends_with(".pl") {
        Some("perl")
    } else if lower.ends_with(".zsh") {
        Some("zsh")
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WinLuxInstallConfig {
    pub version: u32,
    pub distro_id: String,
    pub distro_name: String,
    #[serde(default)]
    pub source_kind: InstallSourceKind,
    pub install: InstallSection,
    pub linux: LinuxSection,
    pub desktop_shortcut: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_install: Option<PostInstallSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallSection {
    pub mode: InstallMode,
    pub size_gib: u64,
    pub root_fs: String,
    pub host_partition_uuid: Option<String>,
    pub host_fstype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_drive_letter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_disk_number: Option<u32>,
    pub host_mountpoint: String,
    pub loop_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iso_boot_preset: Option<String>,
    #[serde(default)]
    pub iso_allocate_storage: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageBounds {
    pub min_gib: u64,
    pub rec_gib: u64,
    pub safe_max_gib: u64,
    pub slider_max_gib: u64,
    pub iso_gib: u64,
    pub insufficient_space: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn compute_storage_bounds(
    source_kind: InstallSourceKind,
    iso_copy: bool,
    iso_allocate_storage: bool,
    iso_size_bytes: u64,
    bundle_min_gib: u64,
    distro_min_gib: u64,
    distro_rec_gib: u64,
    drive_free_gib: f64,
) -> StorageBounds {
    let iso_gib = if iso_copy {
        ((iso_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u64).max(2)
    } else {
        1
    };
    let (min_gib, rec_gib) = match source_kind {
        InstallSourceKind::IsoPersistent => {
            let min = distro_min_gib.max(16);
            let rec = distro_rec_gib.max(min).max(32);
            (min, rec)
        }
        InstallSourceKind::Bundle => {
            let min = distro_min_gib.max(8).max(bundle_min_gib);
            let rec = distro_rec_gib.max(min);
            (min, rec)
        }
        InstallSourceKind::Iso => {
            if iso_allocate_storage {
                let min = (iso_gib + 4).max(6);
                let rec = distro_rec_gib.max(min + 8);
                (min, rec)
            } else {
                (iso_gib, iso_gib)
            }
        }
    };
    // Always leave 4 GiB free headroom on the Windows target drive
    let safe_max_gib = ((drive_free_gib - 4.0).floor().max(0.0) as u64).min(256);
    let insufficient_space = safe_max_gib < min_gib;
    let slider_max_gib = safe_max_gib.max(min_gib);
    StorageBounds {
        min_gib,
        rec_gib,
        safe_max_gib,
        slider_max_gib,
        iso_gib,
        insufficient_space,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinuxSection {
    pub username: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    pub hostname: String,
    pub timezone: String,
    pub keymap: String,
    pub autologin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleManifest {
    pub version: u32,
    pub distro_id: String,
    pub distro_name: String,
    pub root_fs: String,
    pub root_uuid: String,
    pub uncompressed_bytes: u64,
    #[serde(default)]
    pub secure_boot: bool,
    #[serde(default)]
    pub kernel: String,
    #[serde(default)]
    pub initramfs: String,
    #[serde(default)]
    pub efi_entry: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledDistro {
    #[serde(default)]
    pub distro_id: String,
    #[serde(default)]
    pub distro_name: String,
    #[serde(default)]
    pub source_kind: InstallSourceKind,
    #[serde(default)]
    pub iso_path: Option<String>,
    #[serde(default)]
    pub mode: InstallMode,
    #[serde(default)]
    pub dedicated_disk_number: Option<u32>,
    #[serde(default)]
    pub drive_letter: String,
    #[serde(default)]
    pub install_dir: String,
    #[serde(default)]
    pub loop_image_path: Option<String>,
    #[serde(default)]
    pub size_gib: u64,
    #[serde(default)]
    pub root_fs: String,
    #[serde(default)]
    pub efi_dir: String,
    #[serde(default)]
    pub boot_guid: Option<String>,
    #[serde(default)]
    pub icon_path: String,
    #[serde(default)]
    pub launcher_cmd: String,
    #[serde(default)]
    pub desktop_shortcut: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_install_script: Option<String>,
    #[serde(default)]
    pub secure_boot: bool,
    #[serde(default)]
    pub installed_at: String,
}

#[derive(Debug, Clone)]
pub struct WinLuxState {
    pub distro_id: String,
    pub distro_name: String,
    pub source_kind: InstallSourceKind,
    pub iso_boot_preset: IsoBootPreset,
    pub iso_copy_to_install_dir: bool,
    pub delete_iso_after_convert: bool,
    pub iso_allocate_storage: bool,
    pub iso_source_path: String,
    pub selected_disk_number: Option<u32>,
    pub dedicated_wipe_ack: bool,
    pub dedicated_confirm_text: String,
    pub post_install_script_path: String,
    pub post_install_run_as: PostInstallRunAs,
    pub post_install_auto_run: bool,
    pub cachyos_first_boot_setup: bool,
    pub cachyos_install_gaming: bool,
    pub restore_backup_path: String,
    pub restore_backup_direct: bool,
    pub mode: InstallMode,
    pub target_drive: String,
    pub install_folder: String,
    pub size_gib: u64,
    pub root_fs: String,
    pub username: String,
    pub password: String,
    pub hostname: String,
    pub timezone: String,
    /// Timezone of the local time that Windows keeps in the hardware clock. `None` if Windows
    /// uses UTC there or if it could not be detected.
    pub hardware_clock_timezone: Option<String>,
    pub keymap: String,
    pub autologin: bool,
    pub add_desktop_icon: bool,
    pub secure_boot: bool,
    pub host_uuid: Option<String>,
    pub host_fstype: String,
}

impl WinLuxState {
    pub fn for_distro(id: &str, name: &str, default_hostname: &str, rec_gib: u64) -> Self {
        let safe_id = sanitize_id(id);
        Self {
            distro_id: safe_id.clone(),
            distro_name: name.to_string(),
            source_kind: InstallSourceKind::IsoPersistent,
            iso_boot_preset: IsoBootPreset::Auto,
            iso_copy_to_install_dir: true,
            delete_iso_after_convert: true,
            iso_allocate_storage: true,
            iso_source_path: String::new(),
            selected_disk_number: None,
            dedicated_wipe_ack: false,
            dedicated_confirm_text: String::new(),
            post_install_script_path: String::new(),
            post_install_run_as: PostInstallRunAs::User,
            post_install_auto_run: true,
            cachyos_first_boot_setup: true,
            cachyos_install_gaming: false,
            restore_backup_path: String::new(),
            restore_backup_direct: false,
            mode: InstallMode::LoopNtfs,
            target_drive: "C".to_string(),
            install_folder: format!("C:\\WinLux\\{safe_id}"),
            size_gib: rec_gib,
            root_fs: "ext4".to_string(),
            username: "linuxuser".to_string(),
            password: "winlux".to_string(),
            hostname: default_hostname.to_string(),
            timezone: "UTC".to_string(),
            hardware_clock_timezone: None,
            keymap: "us".to_string(),
            autologin: true,
            add_desktop_icon: true,
            secure_boot: false,
            host_uuid: None,
            host_fstype: "ntfs3".to_string(),
        }
    }

    pub fn expected_erase_phrase(&self) -> String {
        format!("ERASE DISK {}", self.selected_disk_number.unwrap_or(0))
    }

    pub fn dedicated_confirmation_ok(&self) -> bool {
        self.mode != InstallMode::DedicatedDrive
            || (self.selected_disk_number.is_some()
                && self.dedicated_wipe_ack
                && self
                    .dedicated_confirm_text
                    .trim()
                    .eq_ignore_ascii_case(&self.expected_erase_phrase()))
    }

    pub fn loop_image_windows_path(&self) -> String {
        format!(
            "{}\\{}.img",
            self.install_folder.trim_end_matches('\\'),
            self.distro_id
        )
    }

    pub fn loop_image_linux_rel_path(&self) -> String {
        win_path_to_linux_rel(&self.loop_image_windows_path())
            .unwrap_or_else(|| format!("/WinLux/{}/{}.img", self.distro_id, self.distro_id))
    }

    pub fn iso_windows_path(&self) -> String {
        if self.iso_copy_to_install_dir {
            format!(
                "{}\\{}.iso",
                self.install_folder.trim_end_matches('\\'),
                self.distro_id
            )
        } else {
            self.iso_source_path.trim().to_string()
        }
    }

    pub fn iso_linux_rel_path(&self) -> String {
        win_path_to_linux_rel(&self.iso_windows_path())
            .unwrap_or_else(|| format!("/WinLux/{}/{}.iso", self.distro_id, self.distro_id))
    }

    pub fn efi_dir_name(&self) -> String {
        format!("WinLux-{}", self.distro_id)
    }

    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        if self.distro_id.trim().is_empty() {
            errs.push("Distro ID cannot be empty.".to_string());
        }
        if self.distro_name.trim().is_empty() {
            errs.push("Distro name cannot be empty.".to_string());
        }
        if self.mode == InstallMode::LoopNtfs && self.install_folder.trim().is_empty() {
            errs.push("Choose an install destination folder in Step 2.".to_string());
        }
        if self.mode == InstallMode::DedicatedDrive && self.selected_disk_number.is_none() {
            errs.push("Select a non-Windows physical disk in Step 2.".to_string());
        }
        let script = self.post_install_script_path.trim();
        if !script.is_empty() && detect_script_interpreter(script).is_none() {
            errs.push(
                "Post-install script must be a supported type (.sh, .bash, .py, .pl, .zsh)."
                    .to_string(),
            );
        }

        match self.source_kind {
            InstallSourceKind::IsoPersistent => {
                let p = self.iso_source_path.trim();
                if p.is_empty() {
                    errs.push("Select an official Linux .iso image file in Step 1.".to_string());
                } else if !p.to_ascii_lowercase().ends_with(".iso") {
                    errs.push("Selected image path must end with .iso.".to_string());
                }
                if self.mode == InstallMode::DedicatedDrive {
                    errs.push("Persistent Install from .iso currently runs in Loop Image mode (no repartitioning). Switch Install Mode to Loop Image, or use Live ISO / Local Bundle for Dedicated Drive.".to_string());
                }
                if self.size_gib < 12 {
                    errs.push("Allocated persistent disk size must be at least 12 GiB.".to_string());
                }
                let u = self.username.trim();
                if u.is_empty()
                    || !u
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
                    || !u
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
                {
                    errs.push("Linux username must start with a lowercase letter/underscore and contain only lowercase letters, digits, '_' or '-'.".to_string());
                }
                let h = self.hostname.trim();
                if h.is_empty() || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    errs.push("Hostname may contain only letters, digits, and hyphens.".to_string());
                }
                if self.password.is_empty() || self.password.contains(['\n', '\r']) {
                    errs.push("Linux password cannot be empty or contain newlines.".to_string());
                }
                if self.root_fs != "ext4" && self.root_fs != "btrfs" {
                    errs.push("Root filesystem must be ext4 or btrfs.".to_string());
                }
            }
            InstallSourceKind::Iso => {
                let p = self.iso_source_path.trim();
                if p.is_empty() {
                    errs.push("Select a Linux .iso image file in Step 1.".to_string());
                } else if !p.to_ascii_lowercase().ends_with(".iso") {
                    errs.push("Selected image path must end with .iso.".to_string());
                }
                if self.iso_allocate_storage && self.size_gib < 2 {
                    errs.push("Allocated ISO storage size must be at least 2 GiB.".to_string());
                }
            }
            InstallSourceKind::Bundle => {
                if self.size_gib < 8 {
                    errs.push("Allocated disk size must be at least 8 GiB.".to_string());
                }
                let u = self.username.trim();
                if u.is_empty()
                    || !u
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
                    || !u
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
                {
                    errs.push("Linux username must start with a lowercase letter/underscore and contain only lowercase letters, digits, '_' or '-'.".to_string());
                }
                let h = self.hostname.trim();
                if h.is_empty() || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    errs.push("Hostname may contain only letters, digits, and hyphens.".to_string());
                }
                if self.password.is_empty() || self.password.contains(['\n', '\r']) {
                    errs.push("Linux password cannot be empty or contain newlines.".to_string());
                }
                if self.root_fs != "ext4" && self.root_fs != "btrfs" {
                    errs.push("Root filesystem must be ext4 or btrfs.".to_string());
                }
            }
        }
        errs
    }

    pub fn to_install_config(&self) -> WinLuxInstallConfig {
        let (size_gib, root_fs, loop_image_path, iso_boot_preset) = match self.source_kind {
            InstallSourceKind::IsoPersistent => (
                self.size_gib,
                self.root_fs.clone(),
                Some(self.loop_image_linux_rel_path()),
                None,
            ),
            InstallSourceKind::Iso => (
                self.size_gib,
                "iso9660".to_string(),
                Some(self.iso_linux_rel_path()),
                Some(self.iso_boot_preset.id().to_string()),
            ),
            InstallSourceKind::Bundle => (
                self.size_gib,
                self.root_fs.clone(),
                match self.mode {
                    InstallMode::LoopNtfs => Some(self.loop_image_linux_rel_path()),
                    InstallMode::DedicatedDrive => None,
                },
                None,
            ),
        };

        let post_install = {
            let p = self.post_install_script_path.trim();
            if p.is_empty() {
                None
            } else {
                detect_script_interpreter(p).map(|interp| {
                    let filename = PathBuf::from(p)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "post-install.sh".to_string());
                    PostInstallSection {
                        relative_path: format!("post-install/{filename}"),
                        filename,
                        interpreter: interp.to_string(),
                        run_as: self.post_install_run_as,
                        auto_run: self.post_install_auto_run,
                    }
                })
            }
        };

        WinLuxInstallConfig {
            version: 2,
            distro_id: self.distro_id.clone(),
            distro_name: self.distro_name.clone(),
            source_kind: self.source_kind,
            install: InstallSection {
                mode: self.mode,
                size_gib,
                root_fs,
                host_partition_uuid: self.host_uuid.clone(),
                host_fstype: Some(self.host_fstype.clone()),
                host_drive_letter: Some(self.target_drive.clone()),
                target_disk_number: match self.mode {
                    InstallMode::DedicatedDrive => self.selected_disk_number,
                    InstallMode::LoopNtfs => None,
                },
                host_mountpoint: "/mnt/host".to_string(),
                loop_image_path,
                iso_boot_preset,
                iso_allocate_storage: self.source_kind == InstallSourceKind::Iso
                    && self.iso_allocate_storage,
            },
            linux: LinuxSection {
                username: self.username.trim().to_string(),
                password: self.password.clone(),
                hostname: self.hostname.trim().to_string(),
                timezone: self.timezone.trim().to_string(),
                keymap: self.keymap.trim().to_string(),
                autologin: self.autologin,
            },
            desktop_shortcut: self.add_desktop_icon,
            post_install,
        }
    }

    pub fn install_dir_linux_rel_path(&self) -> String {
        win_path_to_linux_rel(self.install_folder.trim_end_matches('\\'))
            .unwrap_or_else(|| format!("/WinLux/{}", self.distro_id))
    }

    /// "local" only if Linux gets the timezone that Windows keeps in the hardware clock. With any
    /// other timezone, Linux would work out a wrong time from it and could write that back.
    fn hardware_clock_mode(&self) -> &'static str {
        if self.hardware_clock_timezone.as_deref() == Some(self.timezone.trim()) {
            "local"
        } else {
            "utc"
        }
    }

    pub fn to_convert_config(&self) -> ConvertConfig {
        let post_install = {
            let p = self.post_install_script_path.trim();
            if p.is_empty() {
                None
            } else {
                detect_script_interpreter(p).map(|interp| {
                    let filename = PathBuf::from(p)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "post-install.sh".to_string());
                    PostInstallSection {
                        relative_path: format!("post-install/{filename}"),
                        filename,
                        interpreter: interp.to_string(),
                        run_as: self.post_install_run_as,
                        auto_run: self.post_install_auto_run,
                    }
                })
            }
        };
        let restore_backup_rel_path = if self.restore_backup_path.trim().is_empty() {
            None
        } else {
            Some(format!(
                "{}/restore-backup.tar.zst",
                self.install_dir_linux_rel_path().trim_end_matches('/')
            ))
        };
        let restore_mode = if self.restore_backup_direct {
            "direct".to_string()
        } else {
            "subfolder".to_string()
        };
        ConvertConfig {
            version: 1,
            distro_id: self.distro_id.clone(),
            distro_name: self.distro_name.clone(),
            iso_rel_path: self.iso_linux_rel_path(),
            loop_rel_path: self.loop_image_linux_rel_path(),
            root_fs: self.root_fs.clone(),
            host_uuid: self.host_uuid.clone().unwrap_or_default(),
            efi_dir: self.efi_dir_name(),
            delete_iso_after: self.iso_copy_to_install_dir && self.delete_iso_after_convert,
            hardware_clock: self.hardware_clock_mode().to_string(),
            secure_boot: self.secure_boot,
            cachyos_first_boot_setup: self.cachyos_first_boot_setup && self.distro_id == "cachyos",
            cachyos_install_gaming: self.cachyos_first_boot_setup
                && self.cachyos_install_gaming
                && self.distro_id == "cachyos",
            restore_backup_rel_path,
            restore_mode,
            linux: LinuxSection {
                username: self.username.trim().to_string(),
                password: self.password.clone(),
                hostname: self.hostname.trim().to_string(),
                timezone: self.timezone.trim().to_string(),
                keymap: self.keymap.trim().to_string(),
                autologin: self.autologin,
            },
            post_install,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConvertConfig {
    pub version: u32,
    pub distro_id: String,
    pub distro_name: String,
    pub iso_rel_path: String,
    pub loop_rel_path: String,
    pub root_fs: String,
    pub host_uuid: String,
    pub efi_dir: String,
    pub delete_iso_after: bool,
    pub hardware_clock: String,
    #[serde(default)]
    pub secure_boot: bool,
    #[serde(default)]
    pub cachyos_first_boot_setup: bool,
    #[serde(default)]
    pub cachyos_install_gaming: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_backup_rel_path: Option<String>,
    #[serde(default)]
    pub restore_mode: String,
    pub linux: LinuxSection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_install: Option<PostInstallSection>,
}

pub fn encode_cmdline_path(path: &str) -> String {
    path.replace(' ', "%20")
}

pub fn generate_converter_grub_cfg(state: &WinLuxState) -> String {
    let host_uuid = state.host_uuid.as_deref().unwrap_or("HOST_UUID_HERE");
    let install_rel = state.install_dir_linux_rel_path();
    let conv_json_rel = format!("{install_rel}/convert.json");
    let conv_json_arg = encode_cmdline_path(&conv_json_rel);
    if state.secure_boot {
        // Under UEFI Secure Boot, GRUB 2.14 Lockdown forbids reading NTFS directly, so Stage-1
        // boots the signed converter kernel + initramfs from the FAT32 ESP (/EFI/<efi_dir>/).
        let efi_dir = state.efi_dir_name();
        return format!(
            "insmod part_gpt\n\
             insmod part_msdos\n\
             insmod fat\n\
             insmod all_video\n\
             set gfxpayload=keep\n\
             set timeout=3\n\
             set default=0\n\n\
             menuentry \"WinLux - Convert & Install {name} (One-Time Setup - Secure Boot)\" {{\n\
               search --no-floppy --file --set=esp /EFI/{efi_dir}/vmlinuz-converter\n\
               linux \"($esp)/EFI/{efi_dir}/vmlinuz-converter\" winlux_host_uuid={host_uuid} winlux_convert={conv_json_arg} rw\n\
               initrd \"($esp)/EFI/{efi_dir}/initramfs-converter.img\"\n\
             }}\n\n\
             menuentry \"Enroll Secure Boot Key (MokManager)\" {{\n\
               search --no-floppy --file --set=esp /EFI/{efi_dir}/mmx64.efi\n\
               chainloader \"($esp)/EFI/{efi_dir}/mmx64.efi\"\n\
             }}\n\n\
             menuentry \"Return to Windows Boot Manager\" {{\n\
               search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi\n\
               chainloader ($win_esp)/EFI/Microsoft/Boot/bootmgfw.efi\n\
             }}\n",
            name = state.distro_name,
            efi_dir = efi_dir,
            host_uuid = host_uuid,
            conv_json_arg = conv_json_arg,
        );
    }
    let conv_dir_rel = format!("{install_rel}/converter");
    format!(
        "insmod part_gpt\n\
         insmod part_msdos\n\
         insmod fat\n\
         insmod exfat\n\
         insmod ntfs\n\
         insmod ext2\n\
         insmod btrfs\n\
         insmod loopback\n\
         insmod all_video\n\
         set gfxpayload=keep\n\
         set timeout=3\n\
         set default=0\n\n\
         menuentry \"WinLux - Convert & Install {name} (One-Time Setup)\" {{\n\
           search --no-floppy --fs-uuid --set=host {host_uuid}\n\
           if [ -z \"$host\" ]; then search --no-floppy --file --set=host \"{conv_json_rel}\"; fi\n\
           linux \"($host){conv_dir_rel}/vmlinuz-converter\" winlux_host_uuid={host_uuid} winlux_convert={conv_json_arg} rw\n\
           initrd \"($host){conv_dir_rel}/initramfs-converter.img\"\n\
         }}\n\n\
         menuentry \"Return to Windows Boot Manager\" {{\n\
           search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi\n\
           chainloader ($win_esp)/EFI/Microsoft/Boot/bootmgfw.efi\n\
         }}\n",
        name = state.distro_name,
        host_uuid = host_uuid,
        conv_json_rel = conv_json_rel,
        conv_json_arg = conv_json_arg,
        conv_dir_rel = conv_dir_rel,
    )
}

pub fn win_path_to_linux_rel(path: &str) -> Option<String> {
    let trimmed = path.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        let rest = &trimmed[3..];
        Some(format!("/{}", rest.replace('\\', "/").trim_start_matches('/')))
    } else if trimmed.starts_with('/') {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn sanitize_id(raw: &str) -> String {
    let s: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = s.trim_matches('-');
    if trimmed.is_empty() {
        "custom-linux".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn generate_grub_cfg(state: &WinLuxState, manifest: &BundleManifest) -> String {
    let kernel = if manifest.kernel.is_empty() {
        "/boot/vmlinuz-linux"
    } else {
        &manifest.kernel
    };
    let initrd = if manifest.initramfs.is_empty() {
        "/boot/initramfs-linux.img"
    } else {
        &manifest.initramfs
    };
    let host_uuid = state.host_uuid.as_deref().unwrap_or("HOST_UUID_HERE");
    let loop_rel = state.loop_image_linux_rel_path();
    let loop_arg = encode_cmdline_path(&loop_rel);
    let root_param = if manifest.root_uuid.trim().is_empty() {
        String::new()
    } else {
        format!("root=UUID={} ", manifest.root_uuid.trim())
    };
    let selinux_param = match state.distro_id.trim().to_ascii_lowercase().as_str() {
        "fedora" | "nobara" => " selinux=0",
        _ => "",
    };
    let preamble = "insmod part_gpt\n\
                    insmod part_msdos\n\
                    insmod fat\n\
                    insmod exfat\n\
                    insmod ntfs\n\
                    insmod ext2\n\
                    insmod btrfs\n\
                    insmod loopback\n\
                    insmod all_video\n\
                    set gfxpayload=keep\n\
                    set timeout=3\n\
                    set default=0\n";
    let windows_entry = "\nmenuentry \"Return to Windows Boot Manager\" {\n\
                         \x20 search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi\n\
                         \x20 chainloader ($win_esp)/EFI/Microsoft/Boot/bootmgfw.efi\n\
                         }\n";

    if state.mode == InstallMode::DedicatedDrive {
        return format!(
            "{preamble}\
             menuentry \"WinLux - {name}\" {{\n\
               search --no-floppy --fs-uuid --set=root {root_uuid}\n\
               linux {kernel} root=UUID={root_uuid}{selinux_param} rw quiet\n\
               initrd {initrd}\n\
             }}\n{windows_entry}",
            name = state.distro_name,
            root_uuid = manifest.root_uuid,
            kernel = kernel,
            initrd = initrd,
            selinux_param = selinux_param,
        );
    }

    if state.secure_boot {
        let efi_dir = state.efi_dir_name();
        return format!(
            "{preamble}\
             menuentry \"WinLux - {name} (Secure Boot)\" {{\n\
               search --no-floppy --file --set=efidev /EFI/{efi_dir}/grub.cfg\n\
               linux ($efidev)/EFI/{efi_dir}/vmlinuz {root_param}winlux_host_uuid={host_uuid} winlux_loop={loop_arg} winlux_root_fs={fs}{selinux_param} rw quiet\n\
               initrd ($efidev)/EFI/{efi_dir}/initramfs.img\n\
             }}\n{windows_entry}",
            name = state.distro_name,
            efi_dir = efi_dir,
            root_param = root_param,
            host_uuid = host_uuid,
            loop_arg = loop_arg,
            fs = state.root_fs,
            selinux_param = selinux_param,
        );
    }

    format!(
        "{preamble}\
         menuentry \"WinLux - {name}\" {{\n\
           search --no-floppy --fs-uuid --set=host {host_uuid}\n\
           if [ -z \"$host\" ]; then search --no-floppy --file --set=host \"{loop_rel}\"; fi\n\
           loopback loop0 \"($host){loop_rel}\"\n\
           set root=(loop0)\n\
           linux {kernel} {root_param}winlux_host_uuid={host_uuid} winlux_loop={loop_arg} winlux_root_fs={fs}{selinux_param} rw quiet\n\
           initrd {initrd}\n\
         }}\n{windows_entry}",
        name = state.distro_name,
        host_uuid = host_uuid,
        loop_rel = loop_rel,
        loop_arg = loop_arg,
        root_param = root_param,
        fs = state.root_fs,
        kernel = kernel,
        initrd = initrd,
        selinux_param = selinux_param,
    )
}

pub fn generate_iso_grub_cfg(state: &WinLuxState, iso: &IsoProbeInfo) -> String {
    let host_uuid = state.host_uuid.as_deref().unwrap_or("HOST_UUID_HERE");
    let iso_rel = state.iso_linux_rel_path();
    let effective = match state.iso_boot_preset {
        IsoBootPreset::Auto => {
            if iso.has_loopback_cfg {
                IsoBootPreset::LoopbackCfg
            } else if iso.detected_preset != IsoBootPreset::Auto {
                iso.detected_preset
            } else {
                IsoBootPreset::LoopbackCfg
            }
        }
        other => other,
    };

    let header = format!(
        "insmod part_gpt\n\
         insmod part_msdos\n\
         insmod fat\n\
         insmod exfat\n\
         insmod ntfs\n\
         insmod iso9660\n\
         insmod loopback\n\
         insmod all_video\n\
         set gfxpayload=keep\n\
         set timeout=5\n\
         set default=0\n\
         set iso_path=\"{iso_rel}\"\n\
         export iso_path\n"
    );
    let search_host = format!(
        "  search --no-floppy --fs-uuid --set=host {host_uuid}\n\
           if [ -z \"$host\" ]; then search --no-floppy --file --set=host \"$iso_path\"; fi\n"
    );
    let windows_entry = "\nmenuentry \"Return to Windows Boot Manager\" {\n\
                         \x20 search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi\n\
                         \x20 chainloader ($win_esp)/EFI/Microsoft/Boot/bootmgfw.efi\n\
                         }\n";

    match effective {
        IsoBootPreset::LoopbackCfg | IsoBootPreset::Auto => format!(
            "{header}\
             menuentry \"WinLux - {name} (ISO)\" {{\n\
             {search_host}\
               loopback loop \"($host)$iso_path\"\n\
               set root=(loop)\n\
               configfile /boot/grub/loopback.cfg\n\
             }}\n{windows_entry}",
            name = state.distro_name,
        ),
        IsoBootPreset::UbuntuCasper => {
            let kernel = iso.kernel_path.as_deref().unwrap_or("/casper/vmlinuz");
            let initrd = iso.initrd_path.as_deref().unwrap_or("/casper/initrd");
            format!(
                "{header}\
                 menuentry \"WinLux - {name} (ISO Live)\" {{\n\
                 {search_host}\
                   loopback loop \"($host)$iso_path\"\n\
                   linux (loop){kernel} boot=casper iso-scan/filename=$iso_path quiet splash ---\n\
                   initrd (loop){initrd}\n\
                 }}\n{windows_entry}",
                name = state.distro_name,
            )
        }
        IsoBootPreset::ArchIso => {
            let kernel = iso
                .kernel_path
                .as_deref()
                .unwrap_or("/arch/boot/x86_64/vmlinuz-linux");
            let initrd = iso
                .initrd_path
                .as_deref()
                .unwrap_or("/arch/boot/x86_64/initramfs-linux.img");
            format!(
                "{header}\
                 menuentry \"WinLux - {name} (ISO Live)\" {{\n\
                 {search_host}\
                   loopback loop \"($host)$iso_path\"\n\
                   linux (loop){kernel} img_dev=/dev/disk/by-uuid/{host_uuid} img_loop=$iso_path archisobasedir=arch cow_spacesize=4G quiet\n\
                   initrd (loop){initrd}\n\
                 }}\n{windows_entry}",
                name = state.distro_name,
            )
        }
        IsoBootPreset::FedoraDracut => {
            let kernel = iso
                .kernel_path
                .as_deref()
                .unwrap_or("/images/pxeboot/vmlinuz");
            let initrd = iso
                .initrd_path
                .as_deref()
                .unwrap_or("/images/pxeboot/initrd.img");
            let vol_label = if iso.volume_label.trim().is_empty() {
                "Fedora-WS-Live"
            } else {
                iso.volume_label.trim()
            };
            format!(
                "{header}\
                 menuentry \"WinLux - {name} (ISO Live)\" {{\n\
                 {search_host}\
                   loopback loop \"($host)$iso_path\"\n\
                   linux (loop){kernel} iso-scan/filename=$iso_path root=live:CDLABEL={vol_label} rd.live.image quiet\n\
                   initrd (loop){initrd}\n\
                 }}\n{windows_entry}",
                name = state.distro_name,
            )
        }
        IsoBootPreset::DebianLive => {
            let kernel = iso.kernel_path.as_deref().unwrap_or("/live/vmlinuz");
            let initrd = iso.initrd_path.as_deref().unwrap_or("/live/initrd.img");
            format!(
                "{header}\
                 menuentry \"WinLux - {name} (ISO Live)\" {{\n\
                 {search_host}\
                   loopback loop \"($host)$iso_path\"\n\
                   linux (loop){kernel} boot=live findiso=$iso_path components quiet splash\n\
                   initrd (loop){initrd}\n\
                 }}\n{windows_entry}",
                name = state.distro_name,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_id_normalizes_names() {
        assert_eq!(sanitize_id("Ubuntu 24.04!"), "ubuntu-24-04");
        assert_eq!(sanitize_id("   "), "custom-linux");
        assert_eq!(sanitize_id("cachyos"), "cachyos");
    }

    #[test]
    fn loop_paths_convert_cleanly() {
        let mut s = WinLuxState::for_distro("ubuntu", "Ubuntu 24.04", "winlux-ubuntu", 32);
        s.install_folder = "D:\\WinLux\\ubuntu".to_string();
        assert_eq!(s.loop_image_windows_path(), "D:\\WinLux\\ubuntu\\ubuntu.img");
        assert_eq!(s.loop_image_linux_rel_path(), "/WinLux/ubuntu/ubuntu.img");
        assert_eq!(s.efi_dir_name(), "WinLux-ubuntu");
    }

    #[test]
    fn iso_paths_convert_cleanly() {
        let mut s = WinLuxState::for_distro("ubuntu", "Ubuntu 24.04", "winlux-ubuntu", 32);
        s.install_folder = "D:\\WinLux\\ubuntu".to_string();
        s.iso_source_path = "C:\\Users\\alice\\Downloads\\ubuntu-24.04.iso".to_string();
        s.iso_copy_to_install_dir = true;
        assert_eq!(s.iso_windows_path(), "D:\\WinLux\\ubuntu\\ubuntu.iso");
        assert_eq!(s.iso_linux_rel_path(), "/WinLux/ubuntu/ubuntu.iso");

        s.iso_copy_to_install_dir = false;
        assert_eq!(
            s.iso_windows_path(),
            "C:\\Users\\alice\\Downloads\\ubuntu-24.04.iso"
        );
        assert_eq!(
            s.iso_linux_rel_path(),
            "/Users/alice/Downloads/ubuntu-24.04.iso"
        );
    }

    #[test]
    fn validate_catches_bad_username_and_small_disk_for_bundle() {
        let mut s = WinLuxState::for_distro("arch", "Arch Linux", "winlux-arch", 24);
        s.source_kind = InstallSourceKind::Bundle;
        assert!(s.validate().is_empty());
        s.username = "BadUser".to_string();
        s.size_gib = 4;
        let errs = s.validate();
        assert_eq!(errs.len(), 2);
    }

    #[test]
    fn validate_iso_mode_skips_bundle_only_fields() {
        let mut s = WinLuxState::for_distro("ubuntu", "Ubuntu 24.04 LTS", "winlux-ubuntu", 32);
        s.source_kind = InstallSourceKind::Iso;
        s.username = "BadUser".to_string();
        s.size_gib = 2;
        assert!(!s.validate().is_empty()); // missing iso_source_path

        s.iso_source_path = "C:\\Downloads\\ubuntu.iso".to_string();
        assert!(s.validate().is_empty());

        s.iso_source_path = "C:\\Downloads\\ubuntu.img.zst".to_string();
        assert_eq!(s.validate().len(), 1);
    }

    #[test]
    fn grub_cfg_generates_loop_and_secure_boot_entries() {
        let mut s = WinLuxState::for_distro("cachyos", "CachyOS", "winlux-cachyos", 32);
        s.source_kind = InstallSourceKind::Bundle;
        s.host_uuid = Some("AABBCCDD11223344".to_string());
        let m = BundleManifest {
            version: 1,
            distro_id: "cachyos".to_string(),
            distro_name: "CachyOS".to_string(),
            root_fs: "ext4".to_string(),
            root_uuid: "12345678-1234-1234-1234-1234567890ab".to_string(),
            uncompressed_bytes: 1_000_000,
            secure_boot: false,
            kernel: "/boot/vmlinuz-linux-cachyos".to_string(),
            initramfs: "/boot/initramfs-linux-cachyos.img".to_string(),
            efi_entry: String::new(),
        };
        let unsigned = generate_grub_cfg(&s, &m);
        assert!(unsigned.contains("loopback loop0 \"($host)/WinLux/cachyos/cachyos.img\""));
        assert!(unsigned.contains("winlux_host_uuid=AABBCCDD11223344"));
        assert!(unsigned.contains("root=UUID=12345678-1234-1234-1234-1234567890ab"));
        assert!(unsigned.contains("search --no-floppy --file --set=host \"/WinLux/cachyos/cachyos.img\""));
        assert!(unsigned.contains("Return to Windows Boot Manager"));

        s.secure_boot = true;
        let signed = generate_grub_cfg(&s, &m);
        assert!(signed.contains("/EFI/WinLux-cachyos/vmlinuz"));
        assert!(signed.contains("/EFI/WinLux-cachyos/initramfs.img"));
        assert!(signed.contains("Return to Windows Boot Manager"));
        assert!(!unsigned.contains("selinux=0"));

        for sid in ["fedora", "nobara"] {
            let mut bs = WinLuxState::for_distro(sid, sid, "winlux-test", 32);
            bs.host_uuid = Some("AABBCCDD11223344".to_string());
            let cfg = generate_grub_cfg(&bs, &m);
            assert!(cfg.contains("selinux=0"), "expected selinux=0 for {sid}");
        }
    }

    #[test]
    fn bundle_password_validation_and_serialization() {
        let mut s = WinLuxState::for_distro("cachyos", "CachyOS", "winlux-cachyos", 32);
        s.source_kind = InstallSourceKind::Bundle;
        assert_eq!(s.password, "winlux");
        assert!(s.autologin);
        assert!(s.validate().is_empty());

        s.password = "my-secret-123".to_string();
        let cfg = s.to_install_config();
        assert_eq!(cfg.linux.password, "my-secret-123");
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains("\"password\":\"my-secret-123\""));

        s.password.clear();
        assert!(s.validate().iter().any(|e| e.contains("password")));
    }

    #[test]
    fn hardware_clock_is_local_only_with_the_windows_timezone() {
        let mut s = WinLuxState::for_distro("cachyos", "CachyOS", "winlux-cachyos", 32);
        s.timezone = "Asia/Amman".to_string();
        // Windows uses UTC, or the timezone could not be detected
        assert_eq!(s.to_convert_config().hardware_clock, "utc");

        s.hardware_clock_timezone = Some("Asia/Amman".to_string());
        assert_eq!(s.to_convert_config().hardware_clock, "local");

        // The user picked another timezone
        s.timezone = "America/New_York".to_string();
        assert_eq!(s.to_convert_config().hardware_clock, "utc");
    }

    #[test]
    fn iso_persistent_convert_config_and_stage1_grub_cfg() {
        let mut s = WinLuxState::for_distro("cachyos", "CachyOS", "winlux-cachyos", 32);
        s.source_kind = InstallSourceKind::IsoPersistent;
        s.iso_source_path = "D:\\Downloads\\cachyos.iso".to_string();
        s.install_folder = "D:\\WinLux\\cachyos".to_string();
        s.host_uuid = Some("AABBCCDD11223344".to_string());
        s.password = "secret123".to_string();
        assert!(s.validate().is_empty());

        let cfg = s.to_convert_config();
        assert_eq!(cfg.iso_rel_path, "/WinLux/cachyos/cachyos.iso");
        assert_eq!(cfg.loop_rel_path, "/WinLux/cachyos/cachyos.img");
        assert_eq!(cfg.efi_dir, "WinLux-cachyos");
        assert!(cfg.delete_iso_after);
        assert!(cfg.cachyos_first_boot_setup);
        assert!(!cfg.cachyos_install_gaming);
        assert_eq!(cfg.linux.password, "secret123");

        s.cachyos_install_gaming = true;
        let cfg_gaming = s.to_convert_config();
        assert!(cfg_gaming.cachyos_first_boot_setup);
        assert!(cfg_gaming.cachyos_install_gaming);

        let non_cachy = WinLuxState::for_distro("ubuntu", "Ubuntu", "winlux-ubuntu", 32);
        let cfg_non_cachy = non_cachy.to_convert_config();
        assert!(!cfg_non_cachy.cachyos_first_boot_setup);
        assert!(!cfg_non_cachy.cachyos_install_gaming);

        let grub = generate_converter_grub_cfg(&s);
        assert!(grub.contains("\"($host)/WinLux/cachyos/converter/vmlinuz-converter\""));
        assert!(grub.contains("\"($host)/WinLux/cachyos/converter/initramfs-converter.img\""));
        assert!(grub.contains("winlux_convert=/WinLux/cachyos/convert.json"));
        assert!(grub.contains("Return to Windows Boot Manager"));

        // Verify spaces in Windows folder paths are safely quoted for GRUB and %20-encoded for kernel cmdline
        s.install_folder = "D:\\tst2\\New folder".to_string();
        let grub_sp = generate_converter_grub_cfg(&s);
        assert!(grub_sp.contains("\"($host)/tst2/New folder/converter/vmlinuz-converter\""));
        assert!(grub_sp.contains("\"($host)/tst2/New folder/converter/initramfs-converter.img\""));
        assert!(grub_sp.contains("winlux_convert=/tst2/New%20folder/convert.json"));
    }

    #[test]
    fn generate_iso_grub_cfg_presets() {
        let mut s = WinLuxState::for_distro("ubuntu", "Ubuntu 24.04", "winlux-ubuntu", 32);
        s.host_uuid = Some("F0125001124FCAF4".to_string());
        s.iso_source_path = "C:\\ISOs\\ubuntu.iso".to_string();

        let mut iso = IsoProbeInfo {
            iso_path: PathBuf::from("C:\\ISOs\\ubuntu.iso"),
            file_size_bytes: 4_000_000_000,
            volume_label: "Fedora-WS-Live-41".to_string(),
            has_loopback_cfg: true,
            ..Default::default()
        };

        // Auto with loopback.cfg present
        let cfg_auto = generate_iso_grub_cfg(&s, &iso);
        assert!(cfg_auto.contains("set iso_path=\"/WinLux/ubuntu/ubuntu.iso\""));
        assert!(cfg_auto.contains("configfile /boot/grub/loopback.cfg"));
        assert!(cfg_auto.contains("F0125001124FCAF4"));

        // UbuntuCasper
        iso.has_loopback_cfg = false;
        s.iso_boot_preset = IsoBootPreset::UbuntuCasper;
        let cfg_ub = generate_iso_grub_cfg(&s, &iso);
        assert!(cfg_ub.contains("boot=casper iso-scan/filename=$iso_path"));
        assert!(cfg_ub.contains("/casper/vmlinuz"));

        // ArchIso
        s.iso_boot_preset = IsoBootPreset::ArchIso;
        let cfg_arch = generate_iso_grub_cfg(&s, &iso);
        assert!(cfg_arch.contains("img_dev=/dev/disk/by-uuid/F0125001124FCAF4"));
        assert!(cfg_arch.contains("img_loop=$iso_path"));

        // FedoraDracut
        s.iso_boot_preset = IsoBootPreset::FedoraDracut;
        let cfg_fed = generate_iso_grub_cfg(&s, &iso);
        assert!(cfg_fed.contains("root=live:CDLABEL=Fedora-WS-Live-41 rd.live.image"));

        // DebianLive
        s.iso_boot_preset = IsoBootPreset::DebianLive;
        let cfg_deb = generate_iso_grub_cfg(&s, &iso);
        assert!(cfg_deb.contains("boot=live findiso=$iso_path"));
    }

    #[test]
    fn install_config_serializes_clean_json() {
        let mut s = WinLuxState::for_distro("fedora", "Fedora Workstation", "winlux-fedora", 32);
        s.source_kind = InstallSourceKind::Bundle;
        let json = serde_json::to_string_pretty(&s.to_install_config()).unwrap();
        assert!(json.contains("\"distro_id\": \"fedora\""));
        assert!(json.contains("\"desktop_shortcut\": true"));
        assert!(json.contains("\"source_kind\": \"bundle\""));
    }

    #[test]
    fn legacy_installed_distro_deserializes_with_defaults() {
        let legacy = r#"{
            "distro_id": "cachyos",
            "distro_name": "CachyOS",
            "mode": "loop-ntfs",
            "drive_letter": "C",
            "install_dir": "C:\\WinLux\\cachyos",
            "loop_image_path": "C:\\WinLux\\cachyos\\cachyos.img",
            "size_gib": 32,
            "root_fs": "ext4",
            "efi_dir": "\\EFI\\WinLux-cachyos",
            "boot_guid": "{1111-2222}",
            "icon_path": "C:\\WinLux\\cachyos\\cachyos.ico",
            "launcher_cmd": "C:\\WinLux\\cachyos\\Launch CachyOS.cmd",
            "desktop_shortcut": null,
            "secure_boot": false,
            "installed_at": "unix:1700000000"
        }"#;
        let info: InstalledDistro = serde_json::from_str(legacy).unwrap();
        assert_eq!(info.source_kind, InstallSourceKind::Bundle);
        assert_eq!(info.iso_path, None);
        assert_eq!(info.dedicated_disk_number, None);
        assert_eq!(info.post_install_script, None);
    }

    #[test]
    fn post_install_script_detection_and_validation() {
        assert_eq!(detect_script_interpreter("setup.sh"), Some("bash"));
        assert_eq!(detect_script_interpreter("C:\\dir\\SETUP.BASH"), Some("bash"));
        assert_eq!(detect_script_interpreter("apps.py"), Some("python3"));
        assert_eq!(detect_script_interpreter("tweaks.pl"), Some("perl"));
        assert_eq!(detect_script_interpreter("init.zsh"), Some("zsh"));
        assert_eq!(detect_script_interpreter("installer.exe"), None);
        assert_eq!(detect_script_interpreter("script.bat"), None);

        let mut s = WinLuxState::for_distro("ubuntu", "Ubuntu 24.04", "winlux-ubuntu", 32);
        s.iso_source_path = "C:\\Downloads\\ubuntu.iso".to_string();
        s.post_install_script_path = "C:\\Scripts\\bad.bat".to_string();
        assert!(s
            .validate()
            .iter()
            .any(|e| e.contains(".sh, .bash, .py, .pl, .zsh")));

        s.post_install_script_path = "C:\\Scripts\\setup.sh".to_string();
        assert!(s.validate().is_empty());
    }

    #[test]
    fn install_config_serializes_post_install_section() {
        let mut s = WinLuxState::for_distro("arch", "Arch Linux", "winlux-arch", 24);
        s.source_kind = InstallSourceKind::Bundle;
        s.post_install_script_path = "C:\\Scripts\\my-setup.py".to_string();
        s.post_install_run_as = PostInstallRunAs::Root;
        s.post_install_auto_run = true;
        let cfg = s.to_install_config();
        let pi = cfg.post_install.as_ref().expect("post_install should be Some");
        assert_eq!(pi.filename, "my-setup.py");
        assert_eq!(pi.relative_path, "post-install/my-setup.py");
        assert_eq!(pi.interpreter, "python3");
        assert_eq!(pi.run_as, PostInstallRunAs::Root);
        assert!(pi.auto_run);
        let json = serde_json::to_string_pretty(&cfg).unwrap();
        assert!(json.contains("\"post_install\""));
        assert!(json.contains("\"run_as\": \"root\""));
    }

    #[test]
    fn dedicated_drive_requires_disk_and_confirmation() {
        let mut s = WinLuxState::for_distro("ubuntu", "Ubuntu 24.04", "winlux-ubuntu", 32);
        s.source_kind = InstallSourceKind::Iso;
        s.iso_source_path = "C:\\Downloads\\ubuntu.iso".to_string();
        s.mode = InstallMode::DedicatedDrive;
        assert!(s.validate().iter().any(|e| e.contains("physical disk")));
        assert!(!s.dedicated_confirmation_ok());

        s.selected_disk_number = Some(2);
        assert!(s.validate().is_empty());
        assert_eq!(s.expected_erase_phrase(), "ERASE DISK 2");
        assert!(!s.dedicated_confirmation_ok());

        s.dedicated_wipe_ack = true;
        s.dedicated_confirm_text = "wrong".to_string();
        assert!(!s.dedicated_confirmation_ok());

        s.dedicated_confirm_text = "erase disk 2".to_string();
        assert!(s.dedicated_confirmation_ok());
    }

    #[test]
    fn dedicated_drive_install_config_records_disk_number() {
        let mut s = WinLuxState::for_distro("arch", "Arch Linux", "winlux-arch", 24);
        s.source_kind = InstallSourceKind::Bundle;
        s.mode = InstallMode::DedicatedDrive;
        s.selected_disk_number = Some(1);
        let cfg = s.to_install_config();
        assert_eq!(cfg.install.target_disk_number, Some(1));
        assert_eq!(cfg.install.loop_image_path, None);
    }

    #[test]
    fn storage_bounds_iso_with_and_without_allocation() {
        let gib = 1024 * 1024 * 1024_u64;
        // 3.2 GiB ISO copied + storage container on a drive with 100 GiB free
        let b_alloc = compute_storage_bounds(
            InstallSourceKind::Iso,
            true,
            true,
            (3.2 * gib as f64) as u64,
            0,
            16,
            32,
            100.0,
        );
        assert_eq!(b_alloc.iso_gib, 4);
        assert_eq!(b_alloc.min_gib, 8);
        assert_eq!(b_alloc.rec_gib, 32);
        assert_eq!(b_alloc.safe_max_gib, 96);
        assert_eq!(b_alloc.slider_max_gib, 96);
        assert!(!b_alloc.insufficient_space);

        // ISO only (no storage container)
        let b_only = compute_storage_bounds(
            InstallSourceKind::Iso,
            true,
            false,
            (3.2 * gib as f64) as u64,
            0,
            16,
            32,
            100.0,
        );
        assert_eq!(b_only.min_gib, 4);
        assert_eq!(b_only.rec_gib, 4);
        assert!(!b_only.insufficient_space);
    }

    #[test]
    fn storage_bounds_bundle_respects_manifest_and_headroom() {
        // Bundle manifest requires 20 GiB, distro min is 16, free is 50 GiB -> max safe 46 GiB
        let b = compute_storage_bounds(
            InstallSourceKind::Bundle,
            false,
            false,
            0,
            20,
            16,
            32,
            50.0,
        );
        assert_eq!(b.min_gib, 20);
        assert_eq!(b.rec_gib, 32);
        assert_eq!(b.safe_max_gib, 46);
        assert!(!b.insufficient_space);

        // Tight free space (10 GiB free -> 6 GiB safe after 4 GiB headroom) triggers insufficient_space
        let tight = compute_storage_bounds(
            InstallSourceKind::Bundle,
            false,
            false,
            0,
            12,
            16,
            32,
            10.0,
        );
        assert_eq!(tight.min_gib, 16);
        assert_eq!(tight.safe_max_gib, 6);
        assert_eq!(tight.slider_max_gib, 16);
        assert!(tight.insufficient_space);
    }

    #[test]
    fn installed_distro_deserializes_with_minimal_legacy_json() {
        let json = r#"{"distro_id":"cachyos","distro_name":"CachyOS"}"#;
        let info: InstalledDistro = serde_json::from_str(json).expect("should deserialize");
        assert_eq!(info.distro_id, "cachyos");
        assert_eq!(info.distro_name, "CachyOS");
        assert_eq!(info.mode, InstallMode::LoopNtfs);
        assert_eq!(info.source_kind, InstallSourceKind::Bundle);
        assert_eq!(info.size_gib, 0);
    }

    #[test]
    fn converter_grub_cfg_switches_between_ntfs_and_fat32_esp_for_secure_boot() {
        let mut s = WinLuxState::for_distro("cachyos", "CachyOS", "cachyos-winlux", 32);
        s.host_uuid = Some("9A8A7F688A7F3FB5".to_string());
        s.install_folder = "C:\\WinLux\\Cachy OS".to_string();

        s.secure_boot = false;
        let off_cfg = generate_converter_grub_cfg(&s);
        assert!(off_cfg.contains("insmod ntfs"));
        assert!(off_cfg.contains("($host)/WinLux/Cachy OS/converter/vmlinuz-converter"));
        assert!(!s.to_convert_config().secure_boot);

        s.secure_boot = true;
        let on_cfg = generate_converter_grub_cfg(&s);
        assert!(!on_cfg.contains("insmod ntfs"));
        assert!(on_cfg.contains("search --no-floppy --file --set=esp /EFI/WinLux-cachyos/vmlinuz-converter"));
        assert!(on_cfg.contains("($esp)/EFI/WinLux-cachyos/vmlinuz-converter"));
        assert!(s.to_convert_config().secure_boot);
    }
}
