mod bundle_dl;
mod catalog;
mod deploy;
mod model;
mod sysprobe;
mod updater;

use bundle_dl::{
    format_bytes, format_eta, format_speed, is_converter_cached, start_converter_download,
    start_converter_update_check, BundleDlEvent, BundleDlStage, BundleDlStats,
    ConverterUpdateState,
};
use catalog::{load_catalog, winlux_logo_png_bytes, DistroEntry};
use deploy::{
    delete_home_backup, deploy_distro, deploy_iso_distro, deploy_iso_persistent, grow_loop_image,
    launch_distro, open_backups_folder, repair_desktop_shortcut, scan_all_home_backups,
    start_rescue_home_backup, uninstall_distro, DeployEvent, HomeBackupEntry,
};
use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, IconData, Margin, Pos2, RichText, Stroke,
    TextureHandle, Vec2,
};
use model::{
    compute_storage_bounds, detect_script_interpreter, InstallMode, InstallSourceKind,
    IsoBootPreset, IsoProbeInfo, PostInstallRunAs, StorageBounds, WinLuxState,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use sysprobe::{
    disable_fast_startup, probe_bundle_dir, probe_iso_file, probe_system, BundleArtifacts,
    SystemSnapshot,
};
use updater::UpdateEvent;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_GIT_SHA: &str = env!("WINLUX_GIT_SHA");

// AMOLED True-Black Palette (pure #000000 base for OLED pixel-off contrast)
const COL_BLACK: Color32 = Color32::from_rgb(0, 0, 0); // #000000
const COL_SURFACE: Color32 = Color32::from_rgb(10, 12, 16); // #0A0C10
const COL_ELEVATED: Color32 = Color32::from_rgb(18, 22, 30); // #12161E
const COL_HOVER: Color32 = Color32::from_rgb(26, 32, 44); // #1A202C
const COL_BORDER: Color32 = Color32::from_rgb(30, 36, 48); // #1E2430
const COL_BORDER_STRONG: Color32 = Color32::from_rgb(45, 54, 72); // #2D3648
const COL_PRIMARY: Color32 = Color32::from_rgb(56, 189, 248); // #38BDF8
const COL_PRIMARY_BG: Color32 = Color32::from_rgb(8, 32, 50); // #082032
const COL_SUCCESS: Color32 = Color32::from_rgb(34, 197, 94); // #22C55E
const COL_SUCCESS_BG: Color32 = Color32::from_rgb(7, 36, 20); // #072414
const COL_WARNING: Color32 = Color32::from_rgb(245, 158, 11); // #F59E0B
const COL_WARNING_BG: Color32 = Color32::from_rgb(41, 26, 5); // #291A05
const COL_DANGER: Color32 = Color32::from_rgb(244, 63, 94); // #F43F5E
const COL_DANGER_BG: Color32 = Color32::from_rgb(45, 10, 20); // #2D0A14
const COL_TEXT: Color32 = Color32::from_rgb(241, 245, 249); // #F1F5F9
const COL_MUTED: Color32 = Color32::from_rgb(139, 149, 165); // #8B95A5
const COL_DIM: Color32 = Color32::from_rgb(92, 101, 117); // #5C6575

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Dashboard,
    Install,
    SecureBoot,
    BackupRestore,
    Uninstall,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UninstallStage {
    FirstConfirm,
    SecondConfirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WizardStep {
    SelectDistro,
    Configure,
    ReviewAndInstall,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

struct ToastMsg {
    kind: ToastKind,
    text: String,
}

struct WinLuxApp {
    tab: NavTab,
    step: WizardStep,
    catalog: Vec<DistroEntry>,
    selected_idx: usize,
    search: String,
    family_filter: String,
    bundle_dir_input: String,
    bundle_dl_rx: Option<Receiver<BundleDlEvent>>,
    bundle_dl_cancel: Option<Arc<AtomicBool>>,
    bundle_downloading: bool,
    bundle_dl_progress: f32,
    bundle_dl_label: String,
    bundle_dl_stats: Option<BundleDlStats>,
    bundle_dl_summary: Option<String>,
    custom_grub_efi_input: String,
    artifacts: BundleArtifacts,
    iso_info: IsoProbeInfo,
    state: WinLuxState,
    snapshot: SystemSnapshot,
    icons: HashMap<String, TextureHandle>,
    logo_tex: Option<TextureHandle>,
    deploy_rx: Option<Receiver<DeployEvent>>,
    installing: bool,
    install_succeeded: bool,
    progress: f32,
    progress_label: String,
    logs: Vec<String>,
    toast: Option<ToastMsg>,
    confirm_launch_idx: Option<usize>,
    grow_disk_idx: Option<usize>,
    grow_disk_add_gib: u64,
    backup_confirm_idx: Option<usize>,
    home_backups: Vec<HomeBackupEntry>,
    delete_backup_confirm: Option<String>,
    uninstall_confirm: Option<(usize, UninstallStage)>,
    update_rx: Option<Receiver<UpdateEvent>>,
    updating: bool,
    checking_update: bool,
    manual_update_check: bool,
    update_available: Option<String>,
    update_status: String,
    converter_update_rx: Option<Receiver<ConverterUpdateState>>,
    converter_update_state: ConverterUpdateState,
    drive_check_rx: Option<Receiver<sysprobe::DriveCheckOutcome>>,
    drive_check_running: Option<String>,
    drive_check_result: Option<sysprobe::DriveCheckOutcome>,
    show_whats_new: bool,
    show_startup_guide: bool,
    show_linux_password: bool,
}

impl WinLuxApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let catalog = load_catalog();
        let snapshot = probe_system();
        let first = catalog.first().cloned().unwrap_or(DistroEntry {
            id: "custom".to_string(),
            name: "Custom Linux Image".to_string(),
            tagline: "Boot any Linux .iso or WinLux .img.zst bundle".to_string(),
            family: "custom".to_string(),
            desktop: "User-Defined".to_string(),
            accent_rgb: [139, 92, 246],
            min_gib: 12,
            recommended_gib: 32,
            icon_file: "custom.ico".to_string(),
            default_hostname: "winlux-linux".to_string(),
            secure_boot_supported: true,
            recommended: false,
            download_url: String::new(),
            notes: String::new(),
        });

        let mut state = WinLuxState::for_distro(
            &first.id,
            &first.name,
            &first.default_hostname,
            first.recommended_gib,
        );
        if let Some(vol) = snapshot
            .volumes
            .iter()
            .find(|v| v.is_system)
            .or_else(|| snapshot.volumes.first())
        {
            state.target_drive = vol.letter.clone();
            state.host_uuid = vol.uuid.clone();
        }
        // Default source is Persistent Install from .iso — user picks their own official .iso (zero auto-populate).
        state.source_kind = InstallSourceKind::IsoPersistent;
        state.secure_boot =
            snapshot.secure_boot_enabled && bundle_dl::is_converter_secure_boot_ready();
        state.install_folder.clear();
        if let Some(tz) = sysprobe::detect_timezone() {
            if snapshot.hardware_clock_local {
                state.hardware_clock_timezone = Some(tz.clone());
            }
            state.timezone = tz;
        }

        let mut icons = HashMap::new();
        for entry in &catalog {
            if let Some(tex) = load_png_texture(
                &cc.egui_ctx,
                &format!("icon_{}", entry.id),
                entry.icon_png_bytes(),
            ) {
                icons.insert(entry.id.clone(), tex);
            }
        }
        let logo_tex = load_png_texture(&cc.egui_ctx, "winlux_logo", winlux_logo_png_bytes());

        let mut iso_info = IsoProbeInfo::default();
        iso_info.external_grub_efi = sysprobe::find_bundled_grub_efi();

        let home_backups = scan_all_home_backups(&snapshot.volumes);
        let mut app = Self {
            tab: NavTab::Dashboard,
            step: WizardStep::SelectDistro,
            catalog,
            selected_idx: 0,
            search: String::new(),
            family_filter: "all".to_string(),
            bundle_dir_input: String::new(),
            bundle_dl_rx: None,
            bundle_dl_cancel: None,
            bundle_downloading: false,
            bundle_dl_progress: 0.0,
            bundle_dl_label: String::new(),
            bundle_dl_stats: None,
            bundle_dl_summary: None,
            custom_grub_efi_input: String::new(),
            artifacts: BundleArtifacts::default(),
            iso_info,
            state,
            snapshot,
            icons,
            logo_tex,
            deploy_rx: None,
            installing: false,
            install_succeeded: false,
            progress: 0.0,
            progress_label: String::new(),
            logs: Vec::new(),
            toast: None,
            confirm_launch_idx: None,
            grow_disk_idx: None,
            grow_disk_add_gib: 16,
            backup_confirm_idx: None,
            home_backups,
            delete_backup_confirm: None,
            uninstall_confirm: None,
            update_rx: None,
            updating: false,
            checking_update: false,
            manual_update_check: false,
            update_available: None,
            update_status: String::new(),
            converter_update_rx: None,
            converter_update_state: ConverterUpdateState::Unknown,
            drive_check_rx: None,
            drive_check_running: None,
            drive_check_result: None,
            show_whats_new: true,
            show_startup_guide: true,
            show_linux_password: false,
        };
        app.start_background_update_check(false);
        app.start_converter_update_check();
        app
    }

    fn set_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toast = Some(ToastMsg {
            kind,
            text: text.into(),
        });
    }

    fn selected_entry(&self) -> &DistroEntry {
        &self.catalog[self.selected_idx.min(self.catalog.len().saturating_sub(1))]
    }

    fn select_distro(&mut self, idx: usize) {
        self.selected_idx = idx;
        let e = self.catalog[idx].clone();
        self.state.distro_id = e.id.clone();
        self.state.distro_name = e.name.clone();
        self.state.hostname = e.default_hostname.clone();
        self.state.size_gib = e.recommended_gib;
    }

    fn sync_target_drive_from_folder(&mut self, folder: &str) {
        let bytes = folder.trim().as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let letter = (bytes[0] as char).to_ascii_uppercase().to_string();
            if let Some(vol) = self.snapshot.volumes.iter().find(|v| v.letter == letter) {
                self.state.target_drive = vol.letter.clone();
                self.state.host_uuid = vol.uuid.clone();
            }
        }
    }

    fn refresh_system(&mut self) {
        let prev_drive = self.state.target_drive.clone();
        self.snapshot = probe_system();
        self.home_backups = scan_all_home_backups(&self.snapshot.volumes);
        if let Some(v) = self
            .snapshot
            .volumes
            .iter()
            .find(|v| v.letter == prev_drive)
            .or_else(|| self.snapshot.volumes.iter().find(|v| v.is_system))
            .or_else(|| self.snapshot.volumes.first())
        {
            self.state.target_drive = v.letter.clone();
            self.state.host_uuid = v.uuid.clone();
        }
        self.confirm_launch_idx = None;
        self.uninstall_confirm = None;
        self.set_toast(
            ToastKind::Info,
            "Refreshed drives, firmware status, and installed distros.",
        );
    }

    fn rescan_iso(&mut self) {
        let custom_efi = if self.custom_grub_efi_input.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(self.custom_grub_efi_input.trim()))
        };
        let path = PathBuf::from(self.state.iso_source_path.trim());
        self.iso_info = probe_iso_file(&path, custom_efi.as_deref());
        if let Some(det_id) = self.iso_info.detected_distro_id.clone() {
            if let Some(idx) = self.catalog.iter().position(|e| e.id == det_id) {
                self.select_distro(idx);
                self.set_toast(
                    ToastKind::Success,
                    format!(
                        "Detected {} ISO ({:.2} GiB) - preset: {}.",
                        self.catalog[idx].name,
                        self.iso_info.size_gib(),
                        self.effective_iso_preset().label()
                    ),
                );
            }
        } else if self.iso_info.iso_path.is_file() {
            self.set_toast(
                ToastKind::Info,
                format!(
                    "Loaded ISO ({:.2} GiB). Choose the matching distro card or boot preset.",
                    self.iso_info.size_gib()
                ),
            );
        }
    }

    fn effective_iso_preset(&self) -> IsoBootPreset {
        match self.state.iso_boot_preset {
            IsoBootPreset::Auto => {
                if self.iso_info.has_loopback_cfg {
                    IsoBootPreset::LoopbackCfg
                } else if self.iso_info.detected_preset != IsoBootPreset::Auto {
                    self.iso_info.detected_preset
                } else {
                    IsoBootPreset::LoopbackCfg
                }
            }
            other => other,
        }
    }

    fn source_is_ready(&self) -> bool {
        match self.state.source_kind {
            InstallSourceKind::IsoPersistent => {
                self.iso_info.is_ready() && is_converter_cached()
            }
            InstallSourceKind::Iso => self.iso_info.is_ready(),
            InstallSourceKind::Bundle => self.artifacts.is_ready(),
        }
    }

    fn current_storage_bounds(&self, entry: &DistroEntry) -> StorageBounds {
        let drive_free_gib = self
            .snapshot
            .volumes
            .iter()
            .find(|v| v.letter == self.state.target_drive)
            .map(|v| v.free_gib)
            .unwrap_or(128.0);
        let bundle_min_gib = self
            .artifacts
            .manifest_info
            .as_ref()
            .map(|m| (m.uncompressed_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u64)
            .unwrap_or(0);
        compute_storage_bounds(
            self.state.source_kind,
            self.state.iso_copy_to_install_dir,
            self.state.iso_allocate_storage,
            self.iso_info.file_size_bytes,
            bundle_min_gib,
            entry.min_gib,
            entry.recommended_gib,
            drive_free_gib,
        )
    }

    fn poll_deploy(&mut self) {
        let mut events = Vec::new();
        if let Some(rx) = &self.deploy_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }
        let mut finished = false;
        for ev in events {
            match ev {
                DeployEvent::Progress { frac, label } => {
                    self.progress = frac;
                    self.progress_label = label;
                }
                DeployEvent::Log(line) => self.logs.push(line),
                DeployEvent::Finished(meta) => {
                    self.set_toast(
                        ToastKind::Success,
                        format!("{} is ready! Desktop shortcut created.", meta.distro_name),
                    );
                    self.snapshot.installed.push(meta);
                    self.installing = false;
                    self.install_succeeded = true;
                    finished = true;
                }
                DeployEvent::Failed(msg) => {
                    self.set_toast(ToastKind::Error, format!("Install failed: {msg}"));
                    self.installing = false;
                    self.install_succeeded = false;
                    finished = true;
                }
            }
        }
        if finished {
            self.deploy_rx = None;
        }
    }

    fn start_install(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.deploy_rx = Some(rx);
        self.installing = true;
        self.install_succeeded = false;
        self.progress = 0.0;
        self.progress_label = "Starting installation...".to_string();
        self.logs.clear();
        let st = self.state.clone();
        let entry = self.selected_entry().clone();
        match st.source_kind {
            InstallSourceKind::IsoPersistent => {
                std::thread::spawn(move || deploy_iso_persistent(st, entry, tx));
            }
            InstallSourceKind::Iso => {
                let info = self.iso_info.clone();
                std::thread::spawn(move || deploy_iso_distro(st, entry, info, tx));
            }
            InstallSourceKind::Bundle => {
                let arts = self.artifacts.clone();
                std::thread::spawn(move || deploy_distro(st, entry, arts, tx));
            }
        }
    }

    fn trigger_converter_download(&mut self, force_reinstall: bool) {
        if self.bundle_downloading {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.bundle_dl_rx = Some(rx);
        self.bundle_dl_cancel = Some(Arc::clone(&cancel));
        self.bundle_downloading = true;
        self.bundle_dl_progress = 0.01;
        self.bundle_dl_summary = None;
        self.bundle_dl_label = if force_reinstall {
            "Fetching & reinstalling latest WinLux Converter...".to_string()
        } else {
            "Connecting to WinLux Universal ISO Converter...".to_string()
        };
        self.bundle_dl_stats = Some(BundleDlStats {
            stage: BundleDlStage::Connecting,
            overall_frac: 0.01,
            downloaded_bytes: 0,
            total_bytes: 0,
            speed_bps: 0.0,
            eta_secs: None,
            current_file: "converter-latest".to_string(),
            parts_done: 0,
            parts_total: 3,
            detail: self.bundle_dl_label.clone(),
        });
        start_converter_download(cancel, tx, force_reinstall);
    }

    fn cancel_bundle_download(&mut self) {
        if let Some(ref flag) = self.bundle_dl_cancel {
            flag.store(true, Ordering::Relaxed);
        }
        self.bundle_dl_label = "Cancelling download...".to_string();
        if let Some(ref mut st) = self.bundle_dl_stats {
            st.detail = "Cancelling download...".to_string();
        }
    }

    fn poll_bundle_download(&mut self) {
        let mut events = Vec::new();
        if let Some(rx) = &self.bundle_dl_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }
        let mut done = false;
        for ev in events {
            match ev {
                BundleDlEvent::Progress(stats) => {
                    self.bundle_dl_progress = stats.overall_frac;
                    self.bundle_dl_label = stats.detail.clone();
                    self.bundle_dl_stats = Some(stats);
                }
                BundleDlEvent::Finished {
                    dir,
                    total_bytes,
                    elapsed_secs,
                } => {
                    self.bundle_dl_progress = 1.0;
                    self.bundle_dl_label = "WinLux Converter cached and verified!".to_string();
                    self.bundle_dl_summary = Some(format!(
                        "Verified {} in {}  •  Cached in {}",
                        format_bytes(total_bytes),
                        format_eta(elapsed_secs.round().max(1.0) as u64),
                        dir.display()
                    ));
                    self.bundle_dl_stats = None;
                    self.set_toast(
                        ToastKind::Success,
                        "WinLux Universal ISO Converter downloaded and verified!",
                    );
                    self.bundle_downloading = false;
                    self.converter_update_state = ConverterUpdateState::UpToDate;
                    done = true;
                }
                BundleDlEvent::Cancelled => {
                    self.bundle_dl_progress = 0.0;
                    self.bundle_dl_label.clear();
                    self.bundle_dl_stats = None;
                    self.bundle_dl_summary = None;
                    self.set_toast(ToastKind::Info, "Converter download cancelled.");
                    self.bundle_downloading = false;
                    self.converter_update_state = ConverterUpdateState::UpToDate;
                    done = true;
                }
                BundleDlEvent::Failed(msg) => {
                    self.bundle_dl_label = "Download failed".to_string();
                    self.bundle_dl_stats = None;
                    self.set_toast(ToastKind::Error, format!("Converter download: {msg}"));
                    self.bundle_downloading = false;
                    self.converter_update_state = ConverterUpdateState::UpToDate;
                    done = true;
                }
            }
        }
        if done {
            self.bundle_dl_rx = None;
            self.bundle_dl_cancel = None;
        }
    }

    fn start_converter_update_check(&mut self) {
        if self.bundle_downloading || self.converter_update_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.converter_update_rx = Some(rx);
        self.converter_update_state = ConverterUpdateState::Checking;
        start_converter_update_check(tx);
    }

    fn poll_converter_update(&mut self) {
        let mut got = None;
        if let Some(rx) = &self.converter_update_rx {
            if let Ok(state) = rx.try_recv() {
                got = Some(state);
            }
        }
        if let Some(state) = got {
            self.converter_update_state = state;
            self.converter_update_rx = None;
        }
    }

    fn drive_scan_is_clean_for(&self, letter: &str) -> bool {
        matches!(
            &self.drive_check_result,
            Some(sysprobe::DriveCheckOutcome::Clean { drive, .. })
                if drive.eq_ignore_ascii_case(letter)
        )
    }

    fn start_drive_scan(&mut self, drive: &str) {
        if self.drive_check_rx.is_some() {
            return;
        }
        let d = drive.trim().trim_end_matches(':').to_uppercase();
        let (tx, rx) = mpsc::channel();
        self.drive_check_rx = Some(rx);
        self.drive_check_running = Some(format!("Scanning {d}:\\ for filesystem errors..."));
        std::thread::spawn(move || {
            let outcome = sysprobe::scan_drive_health(&d);
            let _ = tx.send(outcome);
        });
    }

    fn start_drive_repair(&mut self, drive: &str, is_system: bool) {
        if self.drive_check_rx.is_some() {
            return;
        }
        let d = drive.trim().trim_end_matches(':').to_uppercase();
        let (tx, rx) = mpsc::channel();
        self.drive_check_rx = Some(rx);
        self.drive_check_running = Some(if is_system {
            format!("Scheduling chkdsk {d}: /f on next reboot...")
        } else {
            format!("Repairing {d}:\\ (chkdsk {d}: /f /x)...")
        });
        std::thread::spawn(move || {
            let outcome = sysprobe::repair_drive_health(&d, is_system);
            let _ = tx.send(outcome);
        });
    }

    fn poll_drive_check(&mut self) {
        let mut got = None;
        if let Some(rx) = &self.drive_check_rx {
            if let Ok(outcome) = rx.try_recv() {
                got = Some(outcome);
            }
        }
        if let Some(outcome) = got {
            self.drive_check_rx = None;
            self.drive_check_running = None;
            match &outcome {
                sysprobe::DriveCheckOutcome::Clean { detail, .. } => {
                    self.set_toast(ToastKind::Success, detail.clone());
                }
                sysprobe::DriveCheckOutcome::RepairScheduledOnReboot { detail, .. } => {
                    self.set_toast(ToastKind::Warning, detail.clone());
                }
                sysprobe::DriveCheckOutcome::ErrorsFound { detail, .. }
                | sysprobe::DriveCheckOutcome::Failed { detail, .. } => {
                    self.set_toast(ToastKind::Error, detail.clone());
                }
            }
            self.drive_check_result = Some(outcome);
            self.refresh_system();
        }
    }

    fn start_background_update_check(&mut self, manual: bool) {
        self.start_converter_update_check();
        if self.updating || self.checking_update {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        self.checking_update = true;
        self.manual_update_check = manual;
        updater::start_update_check(tx);
    }

    fn trigger_manual_update(&mut self) {
        if self.updating {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        self.updating = true;
        self.checking_update = false;
        self.manual_update_check = false;
        self.update_status = "Checking latest build...".to_string();
        updater::start_manual_update(tx);
    }

    fn poll_update(&mut self) {
        let mut events = Vec::new();
        if let Some(rx) = &self.update_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }
        let mut done = false;
        for ev in events {
            match ev {
                UpdateEvent::Status(msg) => {
                    self.update_status = msg;
                }
                UpdateEvent::Available { tag } => {
                    self.update_available = Some(tag.clone());
                    self.update_status.clear();
                    if self.manual_update_check {
                        self.set_toast(
                            ToastKind::Info,
                            format!(
                                "New update available ({tag})! Click Update Available ({tag}) at the bottom-left."
                            ),
                        );
                    }
                    self.checking_update = false;
                    self.manual_update_check = false;
                    done = true;
                }
                UpdateEvent::UpToDate(msg) => {
                    self.update_available = None;
                    self.update_status.clear();
                    if self.manual_update_check || self.updating {
                        self.set_toast(ToastKind::Success, msg);
                    }
                    self.updating = false;
                    self.checking_update = false;
                    self.manual_update_check = false;
                    done = true;
                }
                UpdateEvent::Relaunching(msg) => {
                    self.update_status = msg.clone();
                    self.set_toast(ToastKind::Success, msg);
                }
                UpdateEvent::Failed(msg) => {
                    if self.updating || self.manual_update_check {
                        self.update_status = if self.updating {
                            "Update failed".to_string()
                        } else {
                            String::new()
                        };
                        self.set_toast(ToastKind::Error, format!("Update failed: {msg}"));
                    }
                    self.updating = false;
                    self.checking_update = false;
                    self.manual_update_check = false;
                    done = true;
                }
            }
        }
        if done {
            self.update_rx = None;
        }
    }

    fn render_sidebar(&mut self, ui: &mut egui::Ui) {
        // Top Brand Block
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if let Some(logo) = &self.logo_tex {
                ui.add(egui::Image::new(logo).fit_to_exact_size(Vec2::splat(38.0)));
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("WinLux")
                            .size(19.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    pill_badge(ui, &format!("v{APP_VERSION}"), COL_PRIMARY, COL_PRIMARY_BG, false);
                });
                ui.label(
                    RichText::new("Linux on Windows")
                        .size(11.0)
                        .color(COL_MUTED),
                );
            });
        });

        ui.add_space(16.0);
        paint_hairline(ui);
        ui.add_space(12.0);

        // Navigation Items
        let installed_count = self.snapshot.installed.len();
        let backups_count = self.home_backups.len();
        let nav_items: &[(NavTab, &str, Option<usize>, bool)] = &[
            (NavTab::Dashboard, "Installed Distros", Some(installed_count), false),
            (NavTab::Install, "Install Distro", None, false),
            (NavTab::SecureBoot, "Secure Boot", None, true),
            (
                NavTab::BackupRestore,
                "Backup & Restore",
                if backups_count > 0 { Some(backups_count) } else { None },
                false,
            ),
            (NavTab::Uninstall, "Uninstall", Some(installed_count), false),
            (NavTab::Settings, "Settings & Tools", None, false),
        ];

        for &(tab, label, count, is_beta) in nav_items {
            let active = self.tab == tab;
            let fill = if active {
                COL_ELEVATED
            } else {
                Color32::TRANSPARENT
            };
            let stroke = if active {
                Stroke::new(1.0_f32, COL_BORDER_STRONG)
            } else {
                Stroke::NONE
            };
            let resp = egui::Frame::new()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let bar_col = if active { COL_PRIMARY } else { Color32::TRANSPARENT };
                        let (r, _) = ui.allocate_exact_size(Vec2::new(3.0, 18.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, 1.5, bar_col);
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(label)
                                .size(13.0)
                                .strong()
                                .color(if active { Color32::WHITE } else { COL_MUTED }),
                        );
                        if is_beta {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                pill_badge(ui, "BETA", COL_WARNING, COL_WARNING_BG, false);
                            });
                        } else if let Some(n) = count {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let (fg, bg) = if n > 0 {
                                    (COL_PRIMARY, COL_PRIMARY_BG)
                                } else {
                                    (COL_MUTED, COL_SURFACE)
                                };
                                pill_badge(ui, &n.to_string(), fg, bg, false);
                            });
                        }
                    });
                })
                .response;
            if resp.interact(egui::Sense::click()).clicked() {
                self.tab = tab;
                self.confirm_launch_idx = None;
                self.uninstall_confirm = None;
            }
            ui.add_space(4.0);
        }

        // Bottom System Health Card + conditional Update WinLux button (only shown when update is available or updating)
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    RichText::new(format!("v{APP_VERSION} • {APP_GIT_SHA}"))
                        .size(9.5)
                        .color(COL_DIM),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let busy = self.checking_update || self.updating;
                    let btn_text = if self.checking_update {
                        "Checking..."
                    } else {
                        "Check for updates"
                    };
                    let btn_fg = if busy { COL_MUTED } else { COL_TEXT };
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding = Vec2::new(6.0, 3.0);
                        let btn = egui::Button::new(
                            RichText::new(btn_text).size(9.5).color(btn_fg),
                        )
                        .fill(COL_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, COL_BORDER_STRONG))
                        .corner_radius(CornerRadius::same(5));
                        if ui.add_enabled(!busy, btn).clicked() {
                            self.start_background_update_check(true);
                        }
                    });
                });
            });
            if !self.update_status.is_empty() {
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&self.update_status)
                            .size(10.0)
                            .color(if self.updating { COL_PRIMARY } else { COL_MUTED }),
                    )
                    .wrap(),
                );
            }
            if self.update_available.is_some() || self.updating {
                ui.add_space(4.0);
                let fill = if self.updating {
                    COL_ELEVATED
                } else {
                    COL_SUCCESS_BG
                };
                let border = if self.updating {
                    COL_BORDER_STRONG
                } else {
                    COL_SUCCESS
                };
                let icon_col = if self.updating {
                    COL_MUTED
                } else {
                    COL_SUCCESS
                };
                let update_label = if self.updating {
                    "Updating...".to_string()
                } else if let Some(ref tag) = self.update_available {
                    format!("Update Available ({tag})")
                } else {
                    "Update WinLux".to_string()
                };
                let desired = Vec2::new(ui.available_width(), 32.0);
                let (rect, resp) = ui.allocate_exact_size(
                    desired,
                    if self.updating {
                        egui::Sense::hover()
                    } else {
                        egui::Sense::click()
                    },
                );
                let bg = if !self.updating && resp.hovered() {
                    Color32::from_rgb(12, 50, 28)
                } else {
                    fill
                };
                ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(7),
                    Stroke::new(1.1_f32, border),
                    egui::StrokeKind::Inside,
                );
                // Vector upward-arrow update icon (zero missing glyphs)
                let cx = rect.left() + 18.0;
                let cy = rect.center().y;
                ui.painter().circle_stroke(Pos2::new(cx, cy), 7.5, Stroke::new(1.3_f32, icon_col));
                ui.painter().line_segment(
                    [Pos2::new(cx, cy + 4.0), Pos2::new(cx, cy - 3.5)],
                    Stroke::new(1.5_f32, icon_col),
                );
                ui.painter().line_segment(
                    [Pos2::new(cx - 3.2, cy - 0.5), Pos2::new(cx, cy - 3.8)],
                    Stroke::new(1.5_f32, icon_col),
                );
                ui.painter().line_segment(
                    [Pos2::new(cx + 3.2, cy - 0.5), Pos2::new(cx, cy - 3.8)],
                    Stroke::new(1.5_f32, icon_col),
                );
                ui.painter().text(
                    Pos2::new(rect.left() + 33.0, cy),
                    egui::Align2::LEFT_CENTER,
                    update_label,
                    egui::FontId::proportional(11.5),
                    Color32::WHITE,
                );
                if !self.updating && resp.clicked() {
                    self.trigger_manual_update();
                }
            }
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(COL_SURFACE)
                .stroke(Stroke::new(1.0_f32, COL_BORDER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("SYSTEM HEALTH")
                                .size(10.0)
                                .strong()
                                .color(COL_DIM),
                        );
                        ui.add_space(6.0);

                        let mode_str = if self.snapshot.is_windows {
                            "Windows Live"
                        } else {
                            "Linux Preview"
                        };
                        health_row(
                            ui,
                            "Mode",
                            mode_str,
                            if self.snapshot.is_windows {
                                COL_PRIMARY
                            } else {
                                COL_MUTED
                            },
                        );
                        let (sb_txt, sb_col) = if self.snapshot.secure_boot_enabled {
                            ("ON", COL_WARNING)
                        } else {
                            ("OFF", COL_SUCCESS)
                        };
                        health_row(ui, "Secure Boot", sb_txt, sb_col);
                        let (fs_txt, fs_col) = match self.snapshot.fast_startup_enabled {
                            Some(true) => ("ON (Warn)", COL_WARNING),
                            Some(false) => ("OFF", COL_SUCCESS),
                            None => ("Unknown", COL_MUTED),
                        };
                        health_row(ui, "Fast Startup", fs_txt, fs_col);

                        ui.add_space(8.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Re-scan System")
                                        .size(11.5)
                                        .color(COL_TEXT),
                                )
                                .fill(COL_ELEVATED)
                                .stroke(Stroke::new(1.0_f32, COL_BORDER_STRONG))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                            )
                            .clicked()
                        {
                            self.refresh_system();
                        }
                    });
                });
        });
    }

    fn render_two_step_uninstall(
        &mut self,
        ui: &mut egui::Ui,
        idx: usize,
        info: &model::InstalledDistro,
        to_remove: &mut Option<usize>,
    ) {
        match self.uninstall_confirm {
            Some((sel, UninstallStage::FirstConfirm)) if sel == idx => {
                if ui.add(warning_button("Confirm Uninstall (1/2)?")).clicked() {
                    self.uninstall_confirm = Some((idx, UninstallStage::SecondConfirm));
                }
                if ui.add(ghost_button("Cancel")).clicked() {
                    self.uninstall_confirm = None;
                }
            }
            Some((sel, UninstallStage::SecondConfirm)) if sel == idx => {
                if ui
                    .add(danger_button("Final Confirm: Uninstall Now (2/2)"))
                    .clicked()
                {
                    self.uninstall_confirm = None;
                    match uninstall_distro(info) {
                        Ok(msg) => {
                            self.set_toast(ToastKind::Success, msg);
                            if self.snapshot.is_windows {
                                *to_remove = Some(idx);
                            }
                        }
                        Err(e) => {
                            self.set_toast(ToastKind::Error, format!("Uninstall error: {e:#}"));
                        }
                    }
                }
                if ui.add(ghost_button("Cancel")).clicked() {
                    self.uninstall_confirm = None;
                }
            }
            _ => {
                if ui.add(ghost_button("Uninstall")).clicked() {
                    self.uninstall_confirm = Some((idx, UninstallStage::FirstConfirm));
                    self.confirm_launch_idx = None;
                }
            }
        }
    }

    fn render_installed_ones_bottom(
        &mut self,
        ui: &mut egui::Ui,
        installed: &[model::InstalledDistro],
        to_remove: &mut Option<usize>,
    ) {
        surface_card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Installed Ones")
                        .size(15.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                let cnt = installed.len();
                let (fg, bg) = if cnt > 0 {
                    (COL_PRIMARY, COL_PRIMARY_BG)
                } else {
                    (COL_MUTED, COL_ELEVATED)
                };
                pill_badge(ui, &cnt.to_string(), fg, bg, false);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(ghost_button("Open Uninstall Manager  >")).clicked() {
                        self.tab = NavTab::Uninstall;
                        self.confirm_launch_idx = None;
                        self.uninstall_confirm = None;
                    }
                });
            });
            ui.add_space(6.0);
            paint_hairline(ui);
            ui.add_space(8.0);

            if installed.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "No existing installations detected yet. Installed distros will appear here with quick 2-step uninstall controls.",
                        )
                        .size(12.0)
                        .color(COL_MUTED),
                    )
                    .wrap(),
                );
                return;
            }

            for (i, info) in installed.iter().enumerate() {
                egui::Frame::new()
                    .fill(COL_ELEVATED)
                    .stroke(Stroke::new(1.0_f32, COL_BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            if let Some(tex) = self
                                .icons
                                .get(&info.distro_id)
                                .or_else(|| self.icons.get("custom"))
                            {
                                ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(28.0)));
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(&info.distro_name)
                                            .size(13.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                    if info.secure_boot {
                                        pill_badge(
                                            ui,
                                            "Secure Boot",
                                            COL_SUCCESS,
                                            COL_SUCCESS_BG,
                                            false,
                                        );
                                    }
                                });
                                ui.label(
                                    RichText::new(format!(
                                        "{}  |  {} GiB ({})",
                                        info.install_dir, info.size_gib, info.root_fs
                                    ))
                                    .size(11.0)
                                    .color(COL_MUTED),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    self.render_two_step_uninstall(ui, i, info, to_remove);
                                    if !info.secure_boot
                                        && matches!(
                                            info.source_kind,
                                            InstallSourceKind::IsoPersistent
                                                | InstallSourceKind::Bundle
                                        )
                                        && ui.add(ghost_button("Enable Secure Boot")).clicked()
                                    {
                                        match deploy::enable_secure_boot_for_existing_install(info)
                                        {
                                            Ok(msg) => {
                                                self.toast = Some(ToastMsg {
                                                    kind: ToastKind::Success,
                                                    text: msg,
                                                });
                                                self.refresh_system();
                                            }
                                            Err(err) => {
                                                self.toast = Some(ToastMsg {
                                                    kind: ToastKind::Error,
                                                    text: format!(
                                                        "Enable Secure Boot failed: {err:#}"
                                                    ),
                                                });
                                            }
                                        }
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(6.0);
            }
        });
    }

    fn render_uninstall_section(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Uninstall Installations")
                        .size(24.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Removes the UEFI boot entry, \\EFI\\WinLux-<id>\\, Desktop shortcut, and WinLux\\<id>\\ folder. Windows and dedicated physical disks are never wiped.",
                        )
                        .size(12.0)
                        .color(COL_MUTED),
                    )
                    .wrap(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(ghost_button("Re-scan System")).clicked() {
                    self.refresh_system();
                }
            });
        });
        ui.add_space(14.0);

        if self.snapshot.installed.is_empty() {
            surface_card().inner_margin(Margin::same(24)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("No existing WinLux installations found.")
                            .size(16.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Plug in any secondary or USB drive with a WinLux install and click Re-scan System.",
                        )
                        .size(12.0)
                        .color(COL_MUTED),
                    );
                    ui.add_space(12.0);
                });
            });
            return;
        }

        alert_banner(
            ui,
            COL_WARNING,
            COL_WARNING_BG,
            "Double confirmation required.",
            "Every uninstall asks you to confirm twice before removing the boot entry, EFI folder, shortcut, and WinLux install directory.",
        );
        ui.add_space(10.0);

        let installed = self.snapshot.installed.clone();
        let mut to_remove: Option<usize> = None;

        egui::ScrollArea::vertical()
            .id_salt("uninstall_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, info) in installed.iter().enumerate() {
                    surface_card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if let Some(tex) = self
                                .icons
                                .get(&info.distro_id)
                                .or_else(|| self.icons.get("custom"))
                            {
                                ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(44.0)));
                            }
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(&info.distro_name)
                                            .size(16.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    );
                                    let (fg, bg) = match info.source_kind {
                                        InstallSourceKind::IsoPersistent
                                        | InstallSourceKind::Bundle => (COL_SUCCESS, COL_SUCCESS_BG),
                                        InstallSourceKind::Iso => (COL_PRIMARY, COL_PRIMARY_BG),
                                    };
                                    pill_badge(ui, info.source_kind.short_badge(), fg, bg, true);
                                    if info.mode == InstallMode::DedicatedDrive {
                                        let lbl = match info.dedicated_disk_number {
                                            Some(n) => format!("Disk {n} (kept)"),
                                            None => "Dedicated (kept)".to_string(),
                                        };
                                        pill_badge(ui, &lbl, COL_WARNING, COL_WARNING_BG, false);
                                    }
                                    if info.secure_boot {
                                        pill_badge(
                                            ui,
                                            "Secure Boot",
                                            COL_SUCCESS,
                                            COL_SUCCESS_BG,
                                            false,
                                        );
                                    }
                                    if let Some(script_name) = &info.post_install_script {
                                        pill_badge(
                                            ui,
                                            &format!("Script: {script_name}"),
                                            COL_MUTED,
                                            COL_ELEVATED,
                                            false,
                                        );
                                    }
                                });
                                ui.add_space(4.0);
                                egui::Grid::new(format!("uninstall_meta_{i}"))
                                    .num_columns(2)
                                    .spacing([14.0, 3.0])
                                    .show(ui, |ui| {
                                        summary_row(ui, "Install Dir", &info.install_dir);
                                        summary_row(ui, "EFI Dir", &info.efi_dir);
                                        summary_row(
                                            ui,
                                            "Boot GUID",
                                            info.boot_guid.as_deref().unwrap_or("(none)"),
                                        );
                                        if let Some(sc) = &info.desktop_shortcut {
                                            summary_row(ui, "Shortcut", sc);
                                        }
                                    });
                            });
                        });
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            self.render_two_step_uninstall(ui, i, info, &mut to_remove);
                            if !info.secure_boot
                                && matches!(
                                    info.source_kind,
                                    InstallSourceKind::IsoPersistent | InstallSourceKind::Bundle
                                )
                                && ui.add(ghost_button("Enable Secure Boot")).clicked()
                            {
                                match deploy::enable_secure_boot_for_existing_install(info) {
                                    Ok(msg) => {
                                        self.toast = Some(ToastMsg {
                                            kind: ToastKind::Success,
                                            text: msg,
                                        });
                                        self.refresh_system();
                                    }
                                    Err(err) => {
                                        self.toast = Some(ToastMsg {
                                            kind: ToastKind::Error,
                                            text: format!("Enable Secure Boot failed: {err:#}"),
                                        });
                                    }
                                }
                            }
                        });
                    });
                    ui.add_space(10.0);
                }
            });

        if let Some(idx) = to_remove {
            self.snapshot.installed.remove(idx);
        }
    }

    fn render_dashboard(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Installed Distros")
                        .size(24.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.label(
                    RichText::new(
                        "One-shot UEFI reboot into Linux. Windows always stays your default OS.",
                    )
                    .size(12.5)
                    .color(COL_MUTED),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(primary_button("+ Install Distro", Vec2::new(144.0, 36.0)))
                    .clicked()
                {
                    self.tab = NavTab::Install;
                    self.step = WizardStep::SelectDistro;
                    self.install_succeeded = false;
                }
            });
        });
        ui.add_space(14.0);

        let installed = self.snapshot.installed.clone();
        let mut to_remove: Option<usize> = None;

        egui::ScrollArea::vertical()
            .id_salt("dashboard_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if installed.is_empty() {
                    surface_card().inner_margin(Margin::same(22)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.vertical_centered(|ui| {
                            ui.add_space(8.0);
                            if let Some(logo) = &self.logo_tex {
                                ui.add(egui::Image::new(logo).fit_to_exact_size(Vec2::splat(52.0)));
                                ui.add_space(8.0);
                            }
                            ui.label(
                                RichText::new("Ready for your first Linux distro")
                                    .size(20.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(
                                    "Install any official Linux .iso as a 100% persistent system (zero repartitioning), or run a quick live test.",
                                )
                                .size(12.5)
                                .color(COL_MUTED),
                            );
                            ui.add_space(18.0);
                        });

                        ui.columns(3, |cols| {
                            how_it_works_step(
                                &mut cols[0],
                                "01",
                                "Pick Official .iso",
                                "Download any official Linux .iso straight from the distro's website and select it in WinLux.",
                            );
                            how_it_works_step(
                                &mut cols[1],
                                "02",
                                "Local Conversion",
                                "Converts locally on your PC into a persistent ext4/btrfs loop file — Windows stays default.",
                            );
                            how_it_works_step(
                                &mut cols[2],
                                "03",
                                "Desktop Launch",
                                "Double-click the distro icon on your Desktop to reboot straight into Linux.",
                            );
                        });

                        ui.vertical_centered(|ui| {
                            ui.add_space(18.0);
                            if ui
                                .add(primary_button("Install a Linux Distro  >", Vec2::new(220.0, 40.0)))
                                .clicked()
                            {
                                self.tab = NavTab::Install;
                                self.step = WizardStep::SelectDistro;
                                self.install_succeeded = false;
                            }
                            ui.add_space(6.0);
                        });
                    });
                } else {
                    for (i, info) in installed.iter().enumerate() {
                        surface_card().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if let Some(tex) = self
                                    .icons
                                    .get(&info.distro_id)
                                    .or_else(|| self.icons.get("custom"))
                                {
                                    ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(46.0)));
                                }
                                ui.add_space(4.0);
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&info.distro_name)
                                                .size(16.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        let (fg, bg) = match info.source_kind {
                                            InstallSourceKind::IsoPersistent
                                            | InstallSourceKind::Bundle => {
                                                (COL_SUCCESS, COL_SUCCESS_BG)
                                            }
                                            InstallSourceKind::Iso => (COL_PRIMARY, COL_PRIMARY_BG),
                                        };
                                        pill_badge(ui, info.source_kind.short_badge(), fg, bg, true);
                                        if info.mode == InstallMode::DedicatedDrive {
                                            let lbl = match info.dedicated_disk_number {
                                                Some(n) => format!("Disk {n}"),
                                                None => "Dedicated".to_string(),
                                            };
                                            pill_badge(ui, &lbl, COL_WARNING, COL_WARNING_BG, false);
                                        }
                                        if info.secure_boot {
                                        pill_badge(
                                            ui,
                                            "Secure Boot",
                                            COL_SUCCESS,
                                            COL_SUCCESS_BG,
                                            false,
                                        );
                                    }
                                    if let Some(script_name) = &info.post_install_script {
                                            pill_badge(
                                                ui,
                                                &format!("Script: {script_name}"),
                                                COL_MUTED,
                                                COL_ELEVATED,
                                                false,
                                            );
                                        }
                                    });
                                    ui.label(
                                        RichText::new(format!(
                                            "{}  |  {} GiB ({})  |  {}",
                                            info.install_dir, info.size_gib, info.root_fs, info.efi_dir
                                        ))
                                        .size(11.5)
                                        .color(COL_MUTED),
                                    );
                                    if let Some(iso_p) = &info.iso_path {
                                        ui.label(
                                            RichText::new(format!("ISO: {iso_p}"))
                                                .size(11.0)
                                                .color(COL_DIM),
                                        );
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                if self.confirm_launch_idx == Some(i) {
                                    if ui.add(success_button("Confirm Reboot?")).clicked() {
                                        self.confirm_launch_idx = None;
                                        match launch_distro(info) {
                                            Ok(msg) => self.set_toast(ToastKind::Info, msg),
                                            Err(e) => self.set_toast(
                                                ToastKind::Error,
                                                format!("Launch error: {e:#}"),
                                            ),
                                        }
                                    }
                                    if ui.add(ghost_button("Cancel")).clicked() {
                                        self.confirm_launch_idx = None;
                                    }
                                } else {
                                    if ui.add(success_button("Launch")).clicked() {
                                        self.confirm_launch_idx = Some(i);
                                        self.uninstall_confirm = None;
                                    }
                                    if ui.add(ghost_button("Repair Desktop Icon")).clicked() {
                                        match repair_desktop_shortcut(info) {
                                            Ok(msg) => self.set_toast(ToastKind::Success, msg),
                                            Err(e) => self.set_toast(
                                                ToastKind::Error,
                                                format!("Shortcut error: {e:#}"),
                                            ),
                                        }
                                    }
                                    if info.mode == InstallMode::LoopNtfs
                                        && info.loop_image_path.is_some()
                                    {
                                        if ui.add(ghost_button("Grow Disk")).clicked() {
                                            if self.grow_disk_idx == Some(i) {
                                                self.grow_disk_idx = None;
                                            } else {
                                                self.grow_disk_idx = Some(i);
                                                self.grow_disk_add_gib = 16;
                                                self.confirm_launch_idx = None;
                                                self.backup_confirm_idx = None;
                                            }
                                        }
                                        if ui.add(ghost_button("Backup Home")).clicked() {
                                            if self.backup_confirm_idx == Some(i) {
                                                self.backup_confirm_idx = None;
                                            } else {
                                                self.backup_confirm_idx = Some(i);
                                                self.grow_disk_idx = None;
                                                self.confirm_launch_idx = None;
                                            }
                                        }
                                    }
                                }
                            });
                            if self.backup_confirm_idx == Some(i) {
                                ui.add_space(8.0);
                                egui::Frame::new()
                                    .fill(COL_ELEVATED)
                                    .stroke(Stroke::new(1.0_f32, COL_BORDER))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(format!(
                                                "Rescue Home Backup — {} (Read-Only)",
                                                info.distro_name
                                            ))
                                            .size(12.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                        );
                                        ui.add_space(3.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(
                                                    "Reboots once into WinLux Rescue mode, mounts your Linux image strictly read-only, archives /home (excluding caches) to WinLux-Backups\\<distro>-home-*.tar.zst on your Windows drive, and reboots back to Windows. Works even if Linux will not boot.",
                                                )
                                                .size(11.0)
                                                .color(COL_DIM),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(success_button("Reboot & Backup /home"))
                                                .clicked()
                                            {
                                                self.backup_confirm_idx = None;
                                                match start_rescue_home_backup(info) {
                                                    Ok(msg) => self.set_toast(ToastKind::Info, msg),
                                                    Err(e) => self.set_toast(
                                                        ToastKind::Error,
                                                        format!("Backup error: {e:#}"),
                                                    ),
                                                }
                                            }
                                            if ui.add(ghost_button("Cancel")).clicked() {
                                                self.backup_confirm_idx = None;
                                            }
                                        });
                                    });
                            }
                            if self.grow_disk_idx == Some(i) {
                                ui.add_space(8.0);
                                egui::Frame::new()
                                    .fill(COL_ELEVATED)
                                    .stroke(Stroke::new(1.0_f32, COL_BORDER))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(format!(
                                                "Expand {} Disk Image (Grow-Only, Lossless)",
                                                info.distro_name
                                            ))
                                            .size(12.5)
                                            .strong()
                                            .color(Color32::WHITE),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new("Add space:")
                                                    .size(11.5)
                                                    .color(COL_MUTED),
                                            );
                                            for inc in [8u64, 16, 32, 64] {
                                                let selected = self.grow_disk_add_gib == inc;
                                                let label = format!("+{inc} GiB");
                                                let btn = if selected {
                                                    success_button(&label)
                                                } else {
                                                    ghost_button(&label)
                                                };
                                                if ui.add(btn).clicked() {
                                                    self.grow_disk_add_gib = inc;
                                                }
                                            }
                                            ui.add(
                                                egui::DragValue::new(&mut self.grow_disk_add_gib)
                                                    .range(1..=512)
                                                    .suffix(" GiB"),
                                            );
                                        });
                                        ui.add_space(4.0);
                                        let target_gib =
                                            info.size_gib.saturating_add(self.grow_disk_add_gib);
                                        ui.label(
                                            RichText::new(format!(
                                                "Current: {} GiB  ->  New: {} GiB ({}). Expands automatically on next Linux boot.",
                                                info.size_gib, target_gib, info.root_fs
                                            ))
                                            .size(11.0)
                                            .color(COL_DIM),
                                        );
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(success_button(&format!(
                                                    "Confirm Grow (+{} GiB)",
                                                    self.grow_disk_add_gib
                                                )))
                                                .clicked()
                                            {
                                                let add = self.grow_disk_add_gib;
                                                match grow_loop_image(info, add) {
                                                    Ok(msg) => {
                                                        self.grow_disk_idx = None;
                                                        self.set_toast(ToastKind::Success, msg);
                                                        self.refresh_system();
                                                    }
                                                    Err(e) => self.set_toast(
                                                        ToastKind::Error,
                                                        format!("Grow Disk error: {e:#}"),
                                                    ),
                                                }
                                            }
                                            if ui.add(ghost_button("Cancel")).clicked() {
                                                self.grow_disk_idx = None;
                                            }
                                        });
                                    });
                            }
                        });
                        ui.add_space(10.0);
                    }
                }

                // Always show the "Installed Ones" quick-uninstall section at the bottom of the Homepage
                ui.add_space(14.0);
                self.render_installed_ones_bottom(ui, &installed, &mut to_remove);
            });

        if let Some(idx) = to_remove {
            self.snapshot.installed.remove(idx);
        }
    }

    fn render_wizard_header(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("Install a Linux Distro")
                .size(23.0)
                .strong()
                .color(Color32::WHITE),
        );
        ui.add_space(8.0);
        let mut nav_target: Option<WizardStep> = None;
        let mut block_msg: Option<&'static str> = None;
        let source_ok = self.source_is_ready();
        let dest_ok = self.state.mode != InstallMode::LoopNtfs
            || !self.state.install_folder.trim().is_empty();
        let step1_block_msg = match self.state.source_kind {
            InstallSourceKind::IsoPersistent if !is_converter_cached() => {
                "Download the WinLux Converter and select an official .iso in Step 1 first."
            }
            _ => "Select an installation source in Step 1 first.",
        };
        render_stepper(ui, self.step, self.installing, |target| {
            match target {
                WizardStep::SelectDistro => nav_target = Some(target),
                WizardStep::Configure => {
                    if source_ok {
                        nav_target = Some(target);
                    } else {
                        block_msg = Some(step1_block_msg);
                    }
                }
                WizardStep::ReviewAndInstall => {
                    if !source_ok {
                        block_msg = Some(step1_block_msg);
                    } else if !dest_ok {
                        block_msg = Some("Choose a destination folder in Step 2 first.");
                    } else {
                        nav_target = Some(target);
                    }
                }
            }
        });
        if let Some(target) = nav_target {
            self.step = target;
        }
        if let Some(msg) = block_msg {
            self.set_toast(ToastKind::Warning, msg);
        }
        ui.add_space(10.0);
    }

    fn render_wizard_footer(&mut self, ui: &mut egui::Ui) {
        let errs = self.state.validate();
        let source_ok = self.source_is_ready();
        let dest_ok = self.state.mode != InstallMode::LoopNtfs
            || !self.state.install_folder.trim().is_empty();
        let confirm_ok = self.state.dedicated_confirmation_ok();
        let entry = self.selected_entry().clone();
        let bounds = self.current_storage_bounds(&entry);
        let space_ok = self.state.mode != InstallMode::LoopNtfs || !bounds.insufficient_space;
        let drive_health_warn = if self.state.mode == InstallMode::LoopNtfs {
            self.snapshot
                .volumes
                .iter()
                .find(|v| v.letter == self.state.target_drive)
                .and_then(|v| v.health_warning.clone())
        } else {
            None
        };
        let drive_clean_ok = if self.state.mode == InstallMode::LoopNtfs {
            drive_health_warn.is_none() && self.drive_scan_is_clean_for(&self.state.target_drive)
        } else {
            true
        };
        let script_trimmed = self.state.post_install_script_path.trim().to_string();
        let script_exists = script_trimmed.is_empty() || PathBuf::from(&script_trimmed).is_file();

        egui::Frame::new()
            .fill(COL_BLACK)
            .stroke(Stroke::new(1.0_f32, COL_BORDER))
            .inner_margin(Margin::symmetric(20, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    // Left: Back button (when past step 1)
                    match self.step {
                        WizardStep::SelectDistro => {
                            let dot_col = if source_ok { COL_SUCCESS } else { COL_WARNING };
                            paint_dot(ui, dot_col, 4.0);
                            let hint = if source_ok {
                                match self.state.source_kind {
                                    InstallSourceKind::IsoPersistent => {
                                        "Official ISO & WinLux Converter ready to configure"
                                    }
                                    _ => "Source ready to configure",
                                }
                            } else {
                                match self.state.source_kind {
                                    InstallSourceKind::IsoPersistent => {
                                        let iso_ok = self.iso_info.is_ready();
                                        let conv_ok = is_converter_cached();
                                        match (iso_ok, conv_ok) {
                                            (true, false) => "Required: Click Download Converter above before proceeding",
                                            (false, true) => "Required: Select a valid official .iso file to continue",
                                            _ => "Required: Select an official .iso and click Download Converter to continue",
                                        }
                                    }
                                    InstallSourceKind::Iso => {
                                        "Required: Select a valid official .iso file to continue"
                                    }
                                    InstallSourceKind::Bundle => {
                                        "Required: Select a complete local bundle folder to continue"
                                    }
                                }
                            };
                            ui.label(
                                RichText::new(hint)
                                    .size(12.0)
                                    .color(if source_ok { COL_SUCCESS } else { COL_WARNING }),
                            );
                        }
                        WizardStep::Configure => {
                            if ui.add(ghost_button("<  Back")).clicked() {
                                self.step = WizardStep::SelectDistro;
                            }
                            if !dest_ok {
                                ui.add_space(8.0);
                                paint_dot(ui, COL_WARNING, 4.0);
                                ui.label(
                                    RichText::new("Required: Choose a destination folder")
                                        .size(12.0)
                                        .color(COL_WARNING),
                                );
                            }
                        }
                        WizardStep::ReviewAndInstall => {
                            if ui
                                .add_enabled(!self.installing, ghost_button("<  Back"))
                                .clicked()
                            {
                                self.step = WizardStep::Configure;
                            }
                            if ui.add(ghost_button("Export Dry-Run JSON")).clicked() {
                                match serde_json::to_string_pretty(&self.state.to_install_config()) {
                                    Ok(json) => {
                                        let out = PathBuf::from(format!(
                                            "winlux-{}-dryrun.json",
                                            self.state.distro_id
                                        ));
                                        match std::fs::write(&out, json) {
                                            Ok(()) => self.set_toast(
                                                ToastKind::Success,
                                                format!("Exported {}", out.display()),
                                            ),
                                            Err(e) => self.set_toast(
                                                ToastKind::Error,
                                                format!("Export failed: {e}"),
                                            ),
                                        }
                                    }
                                    Err(e) => self.set_toast(
                                        ToastKind::Error,
                                        format!("Serialize failed: {e}"),
                                    ),
                                }
                            }
                        }
                    }

                    // Right: Next / Install action
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match self.step {
                            WizardStep::SelectDistro => {
                                if ui
                                    .add_enabled(
                                        source_ok,
                                        primary_button(
                                            "Next: Storage & Options  >",
                                            Vec2::new(205.0, 36.0),
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.step = WizardStep::Configure;
                                }
                            }
                            WizardStep::Configure => {
                                if ui
                                    .add_enabled(
                                        dest_ok,
                                        primary_button(
                                            "Next: Review & Install  >",
                                            Vec2::new(200.0, 36.0),
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.step = WizardStep::ReviewAndInstall;
                                }
                            }
                            WizardStep::ReviewAndInstall => {
                                if self.install_succeeded && !self.installing {
                                    if ui
                                        .add(primary_button("Go to Installed Distros  >", Vec2::new(200.0, 36.0)))
                                        .clicked()
                                    {
                                        self.tab = NavTab::Dashboard;
                                    }
                                } else {
                                    let can_install = !self.installing
                                        && errs.is_empty()
                                        && source_ok
                                        && confirm_ok
                                        && space_ok
                                        && drive_clean_ok
                                        && script_exists;
                                    let lbl = format!("Install {}", self.state.distro_name);
                                    let btn = egui::Button::new(
                                        RichText::new(lbl).strong().color(if can_install {
                                            Color32::WHITE
                                        } else {
                                            COL_DIM
                                        }),
                                    )
                                    .fill(if can_install {
                                        COL_SUCCESS_BG
                                    } else {
                                        COL_ELEVATED
                                    })
                                    .stroke(Stroke::new(
                                        1.0_f32,
                                        if can_install { COL_SUCCESS } else { COL_BORDER },
                                    ))
                                    .corner_radius(CornerRadius::same(8))
                                    .min_size(Vec2::new(190.0, 36.0));
                                    if ui.add_enabled(can_install, btn).clicked() {
                                        self.start_install();
                                    }
                                }
                            }
                        }
                    });
                });
            });
    }

    fn render_step_select(&mut self, ui: &mut egui::Ui) {
        alert_banner(
            ui,
            COL_PRIMARY,
            COL_PRIMARY_BG,
            "Want a permanent Linux installation from your own official .iso?",
            "Keep 'Persistent Install from .iso' selected! WinLux converts any official Linux .iso locally on your PC into a 100% persistent system (keeping the real desktop, drivers, Wi-Fi, Bluetooth, and apps). Choose 'Quick Live Test (.iso)' only to try an OS temporarily.",
        );
        ui.add_space(10.0);

        // Search + family filter row (wrapped safely)
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .desired_width(220.0)
                    .hint_text("Search distros..."),
            );
            ui.add_space(6.0);
            for (fam, lbl) in [
                ("all", "All"),
                ("arch", "Arch"),
                ("debian", "Debian"),
                ("fedora", "Fedora"),
                ("custom", "Custom"),
            ] {
                let active = self.family_filter == fam;
                let btn = egui::Button::new(
                    RichText::new(lbl)
                        .size(11.5)
                        .strong()
                        .color(if active { Color32::WHITE } else { COL_MUTED }),
                )
                .fill(if active { COL_PRIMARY_BG } else { COL_SURFACE })
                .stroke(Stroke::new(
                    1.0_f32,
                    if active { COL_PRIMARY } else { COL_BORDER },
                ))
                .corner_radius(CornerRadius::same(12));
                if ui.add(btn).clicked() {
                    self.family_filter = fam.to_string();
                }
            }
        });
        ui.add_space(10.0);

        // Responsive 2-column distro cards using ui.columns (zero clipping!)
        let q = self.search.to_ascii_lowercase();
        let fam = self.family_filter.clone();
        let matches: Vec<usize> = self
            .catalog
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let fam_ok = fam == "all" || e.family.eq_ignore_ascii_case(&fam);
                let q_ok = q.is_empty()
                    || e.name.to_ascii_lowercase().contains(&q)
                    || e.family.to_ascii_lowercase().contains(&q)
                    || e.tagline.to_ascii_lowercase().contains(&q);
                fam_ok && q_ok
            })
            .map(|(i, _)| i)
            .collect();

        let mut pick: Option<usize> = None;
        for pair in matches.chunks(2) {
            ui.columns(2, |cols| {
                for (col_i, &idx) in pair.iter().enumerate() {
                    let e = &self.catalog[idx];
                    let selected = idx == self.selected_idx;
                    let accent = Color32::from_rgb(e.accent_rgb[0], e.accent_rgb[1], e.accent_rgb[2]);
                    let fill = if selected {
                        Color32::from_rgb(
                            (accent.r() as u16 / 10 + 10) as u8,
                            (accent.g() as u16 / 10 + 12) as u8,
                            (accent.b() as u16 / 10 + 16) as u8,
                        )
                    } else {
                        COL_SURFACE
                    };
                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(
                            if selected { 1.4_f32 } else { 1.0_f32 },
                            if selected { accent } else { COL_BORDER },
                        ))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(&mut cols[col_i], |ui| {
                            ui.set_width(ui.available_width());
                            ui.set_min_height(78.0);
                            ui.horizontal(|ui| {
                                // Left neon accent strip when selected
                                let (bar_r, _) =
                                    ui.allocate_exact_size(Vec2::new(3.0, 56.0), egui::Sense::hover());
                                ui.painter().rect_filled(
                                    bar_r,
                                    1.5,
                                    if selected { accent } else { Color32::TRANSPARENT },
                                );
                                if let Some(tex) = self.icons.get(&e.id) {
                                    ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(42.0)));
                                }
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&e.name)
                                                .size(14.5)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        if e.recommended {
                                            pill_badge(
                                                ui,
                                                "Recommended",
                                                COL_SUCCESS,
                                                COL_SUCCESS_BG,
                                                true,
                                            );
                                        }
                                        let pill_bg = Color32::from_rgb(
                                            (accent.r() as u16 / 7 + 10) as u8,
                                            (accent.g() as u16 / 7 + 12) as u8,
                                            (accent.b() as u16 / 7 + 16) as u8,
                                        );
                                        pill_badge(ui, &e.desktop, accent, pill_bg, false);
                                    });
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&e.tagline)
                                                .size(11.5)
                                                .color(COL_MUTED),
                                        )
                                        .wrap(),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "Rec: {} GiB  |  Family: {}",
                                            e.recommended_gib, e.family
                                        ))
                                        .size(10.5)
                                        .color(COL_DIM),
                                    );
                                });
                            });
                        })
                        .response;
                    if resp.interact(egui::Sense::click()).clicked() {
                        pick = Some(idx);
                    }
                }
            });
            ui.add_space(8.0);
        }
        if let Some(idx) = pick {
            self.select_distro(idx);
        }

        ui.add_space(8.0);

        // Installation Source Card — segmented tabs on their own full-width row (never clips!)
        surface_card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Installation Source")
                    .size(14.5)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.add_space(6.0);

            ui.columns(3, |cols| {
                let persist_active = self.state.source_kind == InstallSourceKind::IsoPersistent;
                if cols[0]
                    .add(
                        egui::Button::new(
                            RichText::new("Persistent Install from .iso")
                                .size(12.0)
                                .strong()
                                .color(if persist_active {
                                    Color32::WHITE
                                } else {
                                    COL_MUTED
                                }),
                        )
                        .fill(if persist_active {
                            COL_SUCCESS_BG
                        } else {
                            COL_ELEVATED
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if persist_active {
                                COL_SUCCESS
                            } else {
                                COL_BORDER
                            },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(cols[0].available_width(), 34.0)),
                    )
                    .clicked()
                {
                    self.state.source_kind = InstallSourceKind::IsoPersistent;
                    self.state.mode = InstallMode::LoopNtfs;
                }

                let iso_active = self.state.source_kind == InstallSourceKind::Iso;
                if cols[1]
                    .add(
                        egui::Button::new(
                            RichText::new("Quick Live Test (.iso)")
                                .size(12.0)
                                .strong()
                                .color(if iso_active { Color32::WHITE } else { COL_MUTED }),
                        )
                        .fill(if iso_active { COL_PRIMARY_BG } else { COL_ELEVATED })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if iso_active { COL_PRIMARY } else { COL_BORDER },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(cols[1].available_width(), 34.0)),
                    )
                    .clicked()
                {
                    self.state.source_kind = InstallSourceKind::Iso;
                }

                let local_bundle_active = self.state.source_kind == InstallSourceKind::Bundle;
                if cols[2]
                    .add(
                        egui::Button::new(
                            RichText::new("Local Bundle (.img.zst)")
                                .size(12.0)
                                .strong()
                                .color(if local_bundle_active {
                                    Color32::WHITE
                                } else {
                                    COL_MUTED
                                }),
                        )
                        .fill(if local_bundle_active {
                            COL_PRIMARY_BG
                        } else {
                            COL_ELEVATED
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if local_bundle_active {
                                COL_PRIMARY
                            } else {
                                COL_BORDER
                            },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(cols[2].available_width(), 34.0)),
                    )
                    .clicked()
                {
                    self.state.source_kind = InstallSourceKind::Bundle;
                }
            });

            ui.add_space(8.0);

            match self.state.source_kind {
                InstallSourceKind::IsoPersistent => {
                    let dl_url = self.selected_entry().download_url.clone();
                    let distro_name = self.state.distro_name.clone();
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "Pick an official {} .iso downloaded straight from the distro's website. WinLux converts it locally on your PC into a 100% persistent ext4/btrfs install — keeping all official drivers, desktop theme, Wi-Fi, Bluetooth, and apps.",
                                distro_name
                            ))
                            .size(11.5)
                            .color(COL_MUTED),
                        )
                        .wrap(),
                    );
                    if !dl_url.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("Need the official ISO?")
                                    .size(11.0)
                                    .strong()
                                    .color(COL_TEXT),
                            );
                            ui.hyperlink_to(
                                RichText::new(format!("Download {distro_name} ISO from upstream ({dl_url})"))
                                    .size(11.0)
                                    .color(COL_PRIMARY),
                                &dl_url,
                            );
                        });
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let edit_w = (ui.available_width() - 190.0).max(200.0);
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.state.iso_source_path)
                                .desired_width(edit_w)
                                .hint_text(
                                    RichText::new("No official .iso selected — click Browse .iso...")
                                        .color(COL_DIM),
                                ),
                        );
                        if edit.changed() {
                            self.rescan_iso();
                        }
                        if ui.add(ghost_button("Scan")).clicked() {
                            self.rescan_iso();
                        }
                        #[cfg(windows)]
                        if ui.add(ghost_button("Browse .iso")).clicked() {
                            if let Some(file) = rfd::FileDialog::new()
                                .add_filter("Linux ISO Image", &["iso", "ISO"])
                                .pick_file()
                            {
                                self.state.iso_source_path = file.to_string_lossy().to_string();
                                self.rescan_iso();
                            }
                        }
                    });
                    ui.add_space(6.0);
                    let conv_cached = is_converter_cached();
                    ui.horizontal_wrapped(|ui| {
                        let file_ok =
                            self.iso_info.iso_path.is_file() && self.iso_info.file_size_bytes > 0;
                        let size_lbl = if file_ok {
                            format!("Official ISO ({:.2} GiB)", self.iso_info.size_gib())
                        } else {
                            "Official ISO File".to_string()
                        };
                        status_pill(ui, &size_lbl, file_ok);
                        if !self.iso_info.volume_label.is_empty() {
                            status_pill(ui, &format!("Label: {}", self.iso_info.volume_label), true);
                        }
                        status_pill(
                            ui,
                            if conv_cached {
                                "WinLux Converter (~74 MiB): Downloaded & Verified"
                            } else {
                                "WinLux Converter (~74 MiB): Required"
                            },
                            conv_cached,
                        );
                    });

                    ui.add_space(6.0);
                    let conv_update_avail =
                        self.converter_update_state == ConverterUpdateState::UpdateAvailable;
                    let conv_up_to_date =
                        self.converter_update_state == ConverterUpdateState::UpToDate;
                    let (conv_card_fill, conv_card_border) = if !conv_cached {
                        (COL_ELEVATED, COL_WARNING)
                    } else if conv_update_avail {
                        (COL_SUCCESS_BG, COL_SUCCESS)
                    } else {
                        (COL_ELEVATED, COL_BORDER)
                    };
                    egui::Frame::new()
                        .fill(conv_card_fill)
                        .stroke(Stroke::new(1.0_f32, conv_card_border))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (hdr_txt, hdr_col) = if !conv_cached {
                                    ("Required: Download WinLux Converter before proceeding", COL_WARNING)
                                } else if conv_update_avail {
                                    ("Converter update available! Click Update Converter to install the latest verified build", COL_SUCCESS)
                                } else if conv_up_to_date {
                                    ("WinLux Converter is up to date (latest verified build installed)", COL_SUCCESS)
                                } else {
                                    ("WinLux Converter ready (local ISO conversion — zero third-party hosting)", COL_TEXT)
                                };
                                ui.label(RichText::new(hdr_txt).size(11.5).strong().color(hdr_col));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if self.bundle_downloading {
                                        if ui.add(danger_button("Cancel")).clicked() {
                                            self.cancel_bundle_download();
                                        }
                                    } else if conv_cached && conv_update_avail {
                                        if ui
                                            .add(success_button("Update Converter"))
                                            .on_hover_text(
                                                "A newer verified WinLux Converter is available — click to install it now",
                                            )
                                            .clicked()
                                        {
                                            self.trigger_converter_download(true);
                                        }
                                    } else if conv_cached {
                                        if ui
                                            .add(ghost_button("Update Converter"))
                                            .on_hover_text(
                                                "Always fetches and reinstalls the latest WinLux Converter from GitHub",
                                            )
                                            .clicked()
                                        {
                                            self.trigger_converter_download(true);
                                        }
                                    } else if ui
                                        .add(primary_button("Download Converter", Vec2::new(155.0, 30.0)))
                                        .clicked()
                                    {
                                        self.trigger_converter_download(false);
                                    }
                                });
                            });
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Download this tiny ~74 MiB open-source Alpine converter image (SHA-256 verified) once — WinLux reuses it for every distro. On first boot (~60-90s), it unpacks your official .iso into a persistent ext4/btrfs loop disk and reboots straight into your installed OS.",
                                    )
                                    .size(10.5)
                                    .color(COL_MUTED),
                                )
                                .wrap(),
                            );
                            if let Some(stats) = self.bundle_dl_stats.clone() {
                                ui.add_space(6.0);
                                render_bundle_download_card(ui, &stats);
                            } else if let Some(ref sum) = self.bundle_dl_summary {
                                ui.add_space(4.0);
                                ui.label(RichText::new(sum).size(10.5).color(COL_SUCCESS));
                            }
                        });
                }
                InstallSourceKind::Iso => {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Pick any official Linux .iso (Ubuntu, Mint, Fedora, Arch, CachyOS, Debian). WinLux generates a UEFI GRUB loopback boot entry.",
                            )
                            .size(11.5)
                            .color(COL_MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let edit_w = (ui.available_width() - 190.0).max(200.0);
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.state.iso_source_path)
                                .desired_width(edit_w)
                                .hint_text(
                                    RichText::new("No .iso selected — click Browse .iso...")
                                        .color(COL_DIM),
                                ),
                        );
                        if edit.changed() {
                            self.rescan_iso();
                        }
                        if ui.add(ghost_button("Scan")).clicked() {
                            self.rescan_iso();
                        }
                        #[cfg(windows)]
                        if ui.add(ghost_button("Browse .iso")).clicked() {
                            if let Some(file) = rfd::FileDialog::new()
                                .add_filter("Linux ISO Image", &["iso", "ISO"])
                                .pick_file()
                            {
                                self.state.iso_source_path = file.to_string_lossy().to_string();
                                self.rescan_iso();
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let file_ok =
                            self.iso_info.iso_path.is_file() && self.iso_info.file_size_bytes > 0;
                        let size_lbl = if file_ok {
                            format!("ISO ({:.2} GiB)", self.iso_info.size_gib())
                        } else {
                            "ISO File".to_string()
                        };
                        status_pill(ui, &size_lbl, file_ok);
                        status_pill(
                            ui,
                            &format!("Preset: {}", self.effective_iso_preset().label()),
                            file_ok,
                        );
                        if !self.iso_info.volume_label.is_empty() {
                            status_pill(ui, &format!("Label: {}", self.iso_info.volume_label), true);
                        }
                        let grub_ok = self.iso_info.external_grub_efi.is_some()
                            || self.iso_info.efi_loader_in_iso.is_some()
                            || !self.snapshot.is_windows;
                        let grub_lbl = if self.iso_info.external_grub_efi.is_some() {
                            "GRUB EFI (standalone)"
                        } else if self.iso_info.efi_loader_in_iso.is_some() {
                            "GRUB EFI (from ISO)"
                        } else if !self.snapshot.is_windows {
                            "GRUB EFI (preview)"
                        } else {
                            "GRUB EFI (missing)"
                        };
                        status_pill(ui, grub_lbl, grub_ok);
                    });

                    ui.add_space(4.0);
                    egui::CollapsingHeader::new(
                        RichText::new("Optional: Custom NTFS GRUB EFI (winlux-grubx64.efi)")
                            .size(11.5)
                            .color(COL_MUTED),
                    )
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Use a standalone NTFS-capable GRUB binary if a stock ISO's built-in loader lacks ntfs/loopback modules.",
                                )
                                .size(11.0)
                                .color(COL_DIM),
                            )
                            .wrap(),
                        );
                        ui.horizontal(|ui| {
                            let w = (ui.available_width() - 130.0).max(180.0);
                            let e = ui.add(
                                egui::TextEdit::singleline(&mut self.custom_grub_efi_input)
                                    .desired_width(w)
                                    .hint_text(
                                        RichText::new("Optional: browse for winlux-grubx64.efi...")
                                            .color(COL_DIM),
                                    ),
                            );
                            if e.changed() {
                                self.rescan_iso();
                            }
                            #[cfg(windows)]
                            if ui.add(ghost_button("Browse .efi")).clicked() {
                                if let Some(file) = rfd::FileDialog::new()
                                    .add_filter("UEFI GRUB Loader", &["efi", "EFI"])
                                    .pick_file()
                                {
                                    self.custom_grub_efi_input = file.to_string_lossy().to_string();
                                    self.rescan_iso();
                                }
                            }
                        });
                    });
                }
                InstallSourceKind::Bundle => {
                    ui.label(
                        RichText::new(
                            "Select a folder containing rootfs.img.zst, winlux-manifest.json, and winlux-grubx64.efi.",
                        )
                        .size(11.5)
                        .color(COL_MUTED),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let edit_w = (ui.available_width() - 190.0).max(200.0);
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut self.bundle_dir_input)
                                .desired_width(edit_w)
                                .hint_text(
                                    RichText::new(
                                        "No bundle folder selected — click Browse Folder...",
                                    )
                                    .color(COL_DIM),
                                ),
                        );
                        if edit.changed() {
                            self.artifacts =
                                probe_bundle_dir(&PathBuf::from(self.bundle_dir_input.trim()));
                        }
                        if ui.add(ghost_button("Scan")).clicked() {
                            self.artifacts =
                                probe_bundle_dir(&PathBuf::from(self.bundle_dir_input.trim()));
                        }
                        #[cfg(windows)]
                        if ui.add(ghost_button("Browse Folder")).clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.bundle_dir_input = dir.to_string_lossy().to_string();
                                self.artifacts = probe_bundle_dir(&dir);
                            }
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        status_pill(ui, "rootfs.img.zst", self.artifacts.rootfs_zst.is_some());
                        status_pill(
                            ui,
                            "winlux-manifest.json",
                            self.artifacts.manifest_info.is_some(),
                        );
                        status_pill(ui, "winlux-grubx64.efi", self.artifacts.grub_efi.is_some());
                        status_pill(
                            ui,
                            "Secure Boot payload",
                            self.artifacts.has_secure_boot(),
                        );
                    });
                }
            }
        });
    }

    fn render_step_configure(&mut self, ui: &mut egui::Ui) {
        let entry = self.selected_entry().clone();

        if self.snapshot.secure_boot_enabled && !self.state.secure_boot {
            alert_banner(
                ui,
                COL_WARNING,
                COL_WARNING_BG,
                "Secure Boot is currently ON.",
                "Turn Secure Boot OFF in your UEFI/BIOS before booting stock .iso images or unsigned GRUB loaders.",
            );
            ui.add_space(10.0);
        }

        // Storage Card
        surface_card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(format!("Storage - {}", entry.name))
                    .size(14.5)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                let prev_mode = self.state.mode;
                ui.radio_value(
                    &mut self.state.mode,
                    InstallMode::LoopNtfs,
                    "Loop Image on Any Drive (Keep Existing Data)",
                );
                let allow_dedicated = self.state.source_kind != InstallSourceKind::IsoPersistent;
                if !allow_dedicated && self.state.mode == InstallMode::DedicatedDrive {
                    self.state.mode = InstallMode::LoopNtfs;
                }
                ui.add_enabled_ui(allow_dedicated, |ui| {
                    ui.radio_value(
                        &mut self.state.mode,
                        InstallMode::DedicatedDrive,
                        if allow_dedicated {
                            "Dedicated Whole Drive (Erase Non-Windows Disk)"
                        } else {
                            "Dedicated Whole Drive (Live ISO / Local Bundle only)"
                        },
                    );
                });
                if self.state.mode != prev_mode {
                    self.state.dedicated_wipe_ack = false;
                    self.state.dedicated_confirm_text.clear();
                }
            });
            ui.add_space(8.0);

            if self.state.mode == InstallMode::DedicatedDrive {
                let first_unlocked = self
                    .snapshot
                    .disks
                    .iter()
                    .find(|d| !d.is_locked())
                    .map(|d| d.number);
                if self.state.selected_disk_number.is_none() {
                    self.state.selected_disk_number = first_unlocked;
                }
                if let Some(sel) = self.state.selected_disk_number {
                    if self
                        .snapshot
                        .disks
                        .iter()
                        .any(|d| d.number == sel && d.is_locked())
                    {
                        self.state.selected_disk_number = first_unlocked;
                        self.state.dedicated_wipe_ack = false;
                        self.state.dedicated_confirm_text.clear();
                    }
                }

                if first_unlocked.is_none() {
                    alert_banner(
                        ui,
                        COL_WARNING,
                        COL_WARNING_BG,
                        "No unlocked non-Windows disk found.",
                        "Connect a secondary SSD/USB drive and click Re-scan System, or switch to Loop Image mode.",
                    );
                } else {
                    let layout_desc = match self.state.source_kind {
                        InstallSourceKind::IsoPersistent => {
                            "Persistent Install from .iso runs in Loop Image mode (no repartitioning). Switch Install Mode above to Loop Image."
                        }
                        InstallSourceKind::Iso => {
                            "GPT layout: 512 MiB FAT32 EFI (standalone bootable) + NTFS data partition holding the .iso. Metadata & Desktop shortcut stay on your OS drive."
                        }
                        InstallSourceKind::Bundle => {
                            "GPT layout: 512 MiB FAT32 EFI (standalone bootable) + raw Linux root partition. Metadata & Desktop shortcut stay on your OS drive."
                        }
                    };
                    ui.add(
                        egui::Label::new(RichText::new(layout_desc).size(11.5).color(COL_MUTED))
                            .wrap(),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        paint_dot(ui, COL_SUCCESS, 3.5);
                        ui.label(
                            RichText::new(
                                "Windows OS, EFI system, and recovery disks are permanently locked and cannot be wiped.",
                            )
                            .size(11.5)
                            .color(COL_SUCCESS),
                        );
                    });
                    ui.add_space(6.0);
                    for d in &self.snapshot.disks {
                        let enabled = !d.is_locked();
                        let selected = self.state.selected_disk_number == Some(d.number);
                        if ui
                            .add_enabled(enabled, egui::RadioButton::new(selected, d.display_name()))
                            .clicked()
                            && self.state.selected_disk_number != Some(d.number)
                        {
                            self.state.selected_disk_number = Some(d.number);
                            self.state.dedicated_wipe_ack = false;
                            self.state.dedicated_confirm_text.clear();
                        }
                    }

                    if let Some(sel_num) = self.state.selected_disk_number {
                        if let Some(disk) = self.snapshot.disks.iter().find(|d| d.number == sel_num)
                        {
                            ui.add_space(8.0);
                            let phrase = self.state.expected_erase_phrase();
                            let confirmed = self.state.dedicated_confirmation_ok();
                            egui::Frame::new()
                                .fill(if confirmed {
                                    COL_SUCCESS_BG
                                } else {
                                    COL_DANGER_BG
                                })
                                .stroke(Stroke::new(
                                    1.2_f32,
                                    if confirmed { COL_SUCCESS } else { COL_DANGER },
                                ))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        paint_dot(
                                            ui,
                                            if confirmed { COL_SUCCESS } else { COL_DANGER },
                                            4.0,
                                        );
                                        ui.label(
                                            RichText::new("Destructive Wipe Confirmation")
                                                .size(13.0)
                                                .strong()
                                                .color(Color32::WHITE),
                                        );
                                        if confirmed {
                                            pill_badge(
                                                ui,
                                                "Confirmed",
                                                COL_SUCCESS,
                                                COL_SUCCESS_BG,
                                                false,
                                            );
                                        }
                                    });
                                    ui.add_space(4.0);
                                    ui.checkbox(
                                        &mut self.state.dedicated_wipe_ack,
                                        format!(
                                            "I understand Disk {} ({}, {:.1} GiB) will be completely erased and formatted as GPT.",
                                            disk.number, disk.friendly_name, disk.size_gib
                                        ),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(format!("Type {phrase} to confirm:"));
                                        ui.add(
                                            egui::TextEdit::singleline(
                                                &mut self.state.dedicated_confirm_text,
                                            )
                                            .desired_width(170.0)
                                            .hint_text(&phrase),
                                        );
                                    });
                                });
                        }
                    }
                }

                if self.state.source_kind == InstallSourceKind::Iso {
                    ui.add_space(8.0);
                    egui::ComboBox::from_label("ISO Boot Preset")
                        .selected_text(self.state.iso_boot_preset.label())
                        .show_ui(ui, |ui| {
                            for p in IsoBootPreset::all() {
                                ui.selectable_value(
                                    &mut self.state.iso_boot_preset,
                                    *p,
                                    p.label(),
                                );
                            }
                        });
                    ui.label(
                        RichText::new(format!(
                            "Active preset: {}",
                            self.effective_iso_preset().label()
                        ))
                        .size(11.0)
                        .color(COL_DIM),
                    );
                }
            } else {
                let prev_drive = self.state.target_drive.clone();
                egui::ComboBox::from_label("Target Drive (Internal or USB)")
                    .selected_text(format!("{}:\\", self.state.target_drive))
                    .show_ui(ui, |ui| {
                        for v in &self.snapshot.volumes {
                            if ui
                                .selectable_value(
                                    &mut self.state.target_drive,
                                    v.letter.clone(),
                                    v.display_name(),
                                )
                                .clicked()
                            {
                                self.state.host_uuid = v.uuid.clone();
                            }
                        }
                    });
                let _ = prev_drive;
                if let Some(v) = self
                    .snapshot
                    .volumes
                    .iter()
                    .find(|v| v.letter == self.state.target_drive)
                    .cloned()
                {
                    free_space_bar(ui, &v);
                    ui.add_space(6.0);
                    let scan_clean = self.drive_scan_is_clean_for(&v.letter) && v.health_warning.is_none();
                    let scan_busy = self.drive_check_rx.is_some();
                    let cur_result = self
                        .drive_check_result
                        .as_ref()
                        .filter(|r| r.drive().eq_ignore_ascii_case(&v.letter))
                        .cloned();
                    let needs_repair = v.health_warning.is_some()
                        || matches!(cur_result, Some(sysprobe::DriveCheckOutcome::ErrorsFound { .. }));

                    ui.horizontal_wrapped(|ui| {
                        let scan_lbl = if let Some(ref msg) = self.drive_check_running {
                            msg.clone()
                        } else if scan_clean {
                            format!("Re-check Drive {}:\\", v.letter)
                        } else {
                            format!("Check Drive Health ({}:\\) — Required", v.letter)
                        };
                        let scan_btn = egui::Button::new(
                            RichText::new(scan_lbl).size(12.0).strong().color(if scan_clean {
                                COL_TEXT
                            } else {
                                Color32::WHITE
                            }),
                        )
                        .fill(if scan_clean {
                            COL_ELEVATED
                        } else {
                            COL_PRIMARY_BG
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if scan_clean { COL_BORDER } else { COL_PRIMARY },
                        ))
                        .corner_radius(CornerRadius::same(6));
                        if ui.add_enabled(!scan_busy, scan_btn).clicked() {
                            self.start_drive_scan(&v.letter);
                        }

                        if needs_repair {
                            let rep_lbl = if v.is_system {
                                format!("Schedule {}:\\ Repair on Reboot", v.letter)
                            } else {
                                format!("Repair Drive {}:\\ Now", v.letter)
                            };
                            let rep_btn = egui::Button::new(
                                RichText::new(rep_lbl).size(12.0).strong().color(Color32::WHITE),
                            )
                            .fill(COL_DANGER_BG)
                            .stroke(Stroke::new(1.0_f32, COL_DANGER))
                            .corner_radius(CornerRadius::same(6));
                            if ui.add_enabled(!scan_busy, rep_btn).clicked() {
                                self.start_drive_repair(&v.letter, v.is_system);
                            }
                        }

                        if scan_clean {
                            pill_badge(
                                ui,
                                &format!("Drive {}:\\ verified clean", v.letter),
                                COL_SUCCESS,
                                COL_SUCCESS_BG,
                                true,
                            );
                        }
                    });

                    if let Some(warn) = v.health_warning.as_ref() {
                        ui.add_space(6.0);
                        alert_banner(
                            ui,
                            COL_DANGER,
                            COL_DANGER_BG,
                            &format!(
                                "Drive {}:\\ is flagged unhealthy ({warn}) — repair required before installing.",
                                v.letter
                            ),
                            "WinLux never force-mounts dirty NTFS or deletes hiberfil.sys to protect Windows data. Use the Repair button above (or run 'chkdsk <drive>: /f' as Admin), then re-check.",
                        );
                    } else if let Some(ref res) = cur_result {
                        match res {
                            sysprobe::DriveCheckOutcome::ErrorsFound { detail, .. } => {
                                ui.add_space(6.0);
                                alert_banner(
                                    ui,
                                    COL_DANGER,
                                    COL_DANGER_BG,
                                    &format!("Drive {}:\\ has filesystem errors — repair required.", v.letter),
                                    detail,
                                );
                            }
                            sysprobe::DriveCheckOutcome::RepairScheduledOnReboot { detail, .. } => {
                                ui.add_space(6.0);
                                alert_banner(
                                    ui,
                                    COL_WARNING,
                                    COL_WARNING_BG,
                                    &format!("Restart Windows to complete {}:\\ repair", v.letter),
                                    detail,
                                );
                            }
                            sysprobe::DriveCheckOutcome::Failed { detail, .. } => {
                                ui.add_space(6.0);
                                alert_banner(
                                    ui,
                                    COL_WARNING,
                                    COL_WARNING_BG,
                                    &format!("Drive {}:\\ health check did not complete", v.letter),
                                    detail,
                                );
                            }
                            sysprobe::DriveCheckOutcome::Clean { .. } => {}
                        }
                    }

                    if v.is_usb_bus {
                        ui.add_space(6.0);
                        alert_banner(
                            ui,
                            COL_WARNING,
                            COL_WARNING_BG,
                            &format!("External USB drive detected ({}:\\)", v.letter),
                            "Some external USB SSD enclosures reset under heavy Linux writes (UAS firmware bug), causing I/O errors during conversion or updates. For best reliability, install on an internal SSD or use a direct motherboard USB port.",
                        );
                    }
                }
                let bounds = self.current_storage_bounds(&entry);
                let slider_enabled = self.state.source_kind == InstallSourceKind::IsoPersistent
                    || self.state.source_kind == InstallSourceKind::Bundle
                    || self.state.iso_allocate_storage;
                if slider_enabled {
                    self.state.size_gib = self
                        .state
                        .size_gib
                        .clamp(bounds.min_gib, bounds.slider_max_gib);
                } else {
                    self.state.size_gib = bounds.iso_gib;
                }

                ui.add_space(6.0);
                match self.state.source_kind {
                    InstallSourceKind::Iso => {
                        ui.checkbox(
                            &mut self.state.iso_copy_to_install_dir,
                            "Copy .iso into the WinLux folder (recommended)",
                        );
                        ui.checkbox(
                            &mut self.state.iso_allocate_storage,
                            format!(
                                "Reserve extra storage file ({}-storage.img — format & mount in Linux)",
                                self.state.distro_id
                            ),
                        );
                        ui.horizontal(|ui| {
                            ui.label("Destination Folder:");
                            let btn_reserve = if cfg!(windows) { 125.0 } else { 12.0 };
                            let w = (ui.available_width() - btn_reserve).max(180.0);
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut self.state.install_folder)
                                    .desired_width(w.min(400.0))
                                    .hint_text(
                                        RichText::new(
                                            "No folder selected — click Browse Folder...",
                                        )
                                        .color(COL_DIM),
                                    ),
                            );
                            if edit.changed() {
                                let chosen = self.state.install_folder.clone();
                                self.sync_target_drive_from_folder(&chosen);
                            }
                            #[cfg(windows)]
                            if ui.add(ghost_button("Browse Folder")).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    let chosen = dir.to_string_lossy().to_string();
                                    self.state.install_folder = chosen.clone();
                                    self.sync_target_drive_from_folder(&chosen);
                                }
                            }
                        });
                        ui.add_space(4.0);
                        egui::ComboBox::from_label("ISO Boot Preset")
                            .selected_text(self.state.iso_boot_preset.label())
                            .show_ui(ui, |ui| {
                                for p in IsoBootPreset::all() {
                                    ui.selectable_value(
                                        &mut self.state.iso_boot_preset,
                                        *p,
                                        p.label(),
                                    );
                                }
                            });
                        ui.label(
                            RichText::new(format!(
                                "Active preset: {}",
                                self.effective_iso_preset().label()
                            ))
                            .size(11.0)
                            .color(COL_DIM),
                        );
                    }
                    InstallSourceKind::IsoPersistent | InstallSourceKind::Bundle => {
                        if self.state.source_kind == InstallSourceKind::IsoPersistent {
                            ui.checkbox(
                                &mut self.state.iso_copy_to_install_dir,
                                "Copy .iso into the install folder before converting (recommended)",
                            );
                            if self.state.iso_copy_to_install_dir {
                                ui.checkbox(
                                    &mut self.state.delete_iso_after_convert,
                                    "Delete temporary .iso copy automatically after conversion succeeds (reclaims space)",
                                );
                            }
                        }
                        ui.horizontal(|ui| {
                            ui.label("Install Folder:");
                            let btn_reserve = if cfg!(windows) { 125.0 } else { 12.0 };
                            let w = (ui.available_width() - btn_reserve).max(180.0);
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut self.state.install_folder)
                                    .desired_width(w.min(400.0))
                                    .hint_text(
                                        RichText::new(
                                            "No folder selected — click Browse Folder...",
                                        )
                                        .color(COL_DIM),
                                    ),
                            );
                            if edit.changed() {
                                let chosen = self.state.install_folder.clone();
                                self.sync_target_drive_from_folder(&chosen);
                            }
                            #[cfg(windows)]
                            if ui.add(ghost_button("Browse Folder")).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    let chosen = dir.to_string_lossy().to_string();
                                    self.state.install_folder = chosen.clone();
                                    self.sync_target_drive_from_folder(&chosen);
                                }
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Root Filesystem:");
                            ui.radio_value(
                                &mut self.state.root_fs,
                                "ext4".to_string(),
                                "ext4 (best resize)",
                            );
                            ui.radio_value(
                                &mut self.state.root_fs,
                                "btrfs".to_string(),
                                "btrfs (snapshots / zstd)",
                            );
                        });
                    }
                }

                ui.add_space(8.0);
                paint_hairline(ui);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Storage Size")
                            .size(13.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    if self.state.source_kind == InstallSourceKind::Iso
                        && !self.state.iso_allocate_storage
                    {
                        pill_badge(
                            ui,
                            &format!("ISO only: ~{} GiB", bounds.iso_gib),
                            COL_MUTED,
                            COL_ELEVATED,
                            false,
                        );
                    } else if self.state.source_kind == InstallSourceKind::Iso {
                        let extra = self.state.size_gib.saturating_sub(bounds.iso_gib);
                        pill_badge(
                            ui,
                            &format!(
                                "{} GiB total (~{} GiB ISO + {} GiB storage)",
                                self.state.size_gib, bounds.iso_gib, extra
                            ),
                            COL_PRIMARY,
                            COL_PRIMARY_BG,
                            false,
                        );
                    }
                });
                ui.add_space(4.0);
                if slider_enabled {
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [260.0_f32.min(ui.available_width() * 0.65), 22.0],
                            egui::Slider::new(
                                &mut self.state.size_gib,
                                bounds.min_gib..=bounds.slider_max_gib,
                            )
                            .suffix(" GiB"),
                        );
                        if ui.add(ghost_button("Min")).clicked() {
                            self.state.size_gib = bounds.min_gib;
                        }
                        if bounds.rec_gib <= bounds.safe_max_gib
                            && ui.add(ghost_button("Rec")).clicked()
                        {
                            self.state.size_gib = bounds.rec_gib;
                        }
                        for preset in [64_u64, 128_u64] {
                            if preset >= bounds.min_gib
                                && preset <= bounds.safe_max_gib
                                && ui.add(ghost_button(&format!("{preset} GiB"))).clicked()
                            {
                                self.state.size_gib = preset;
                            }
                        }
                    });
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    pill_badge(
                        ui,
                        &format!("Min needed: {} GiB", bounds.min_gib),
                        COL_WARNING,
                        COL_WARNING_BG,
                        false,
                    );
                    pill_badge(
                        ui,
                        &format!("Recommended: {} GiB", bounds.rec_gib),
                        COL_PRIMARY,
                        COL_PRIMARY_BG,
                        false,
                    );
                    pill_badge(
                        ui,
                        &format!("Max safe: {} GiB (4 GiB free headroom)", bounds.safe_max_gib),
                        if bounds.insufficient_space {
                            COL_DANGER
                        } else {
                            COL_SUCCESS
                        },
                        if bounds.insufficient_space {
                            COL_DANGER_BG
                        } else {
                            COL_SUCCESS_BG
                        },
                        false,
                    );
                });
                if bounds.insufficient_space {
                    ui.add_space(6.0);
                    alert_banner(
                        ui,
                        COL_DANGER,
                        COL_DANGER_BG,
                        "Insufficient free space on target drive.",
                        &format!(
                            "Minimum required is {} GiB, but only {} GiB is safely available (keeping 4 GiB headroom for Windows). Pick another drive or free up space.",
                            bounds.min_gib, bounds.safe_max_gib
                        ),
                    );
                }
            }
        });

        ui.add_space(10.0);

        // Options Card
        surface_card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            match self.state.source_kind {
                InstallSourceKind::Iso => {
                    ui.label(
                        RichText::new("Desktop Shortcut & Entry Details")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    egui::Grid::new("iso_opts")
                        .num_columns(2)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Display Name:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.state.distro_name)
                                    .desired_width(260.0),
                            );
                            ui.end_row();
                            ui.label("Distro ID:");
                            ui.label(
                                RichText::new(&self.state.distro_id)
                                    .monospace()
                                    .color(COL_PRIMARY),
                            );
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut self.state.add_desktop_icon,
                        "Add distro icon shortcut to Windows Desktop after setup",
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Live ISOs boot into their own built-in session/installer, so Linux account setup is skipped.",
                            )
                            .size(11.5)
                            .color(COL_DIM),
                        )
                        .wrap(),
                    );
                }
                InstallSourceKind::IsoPersistent | InstallSourceKind::Bundle => {
                    ui.label(
                        RichText::new("Linux Account & Desktop Integration")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    egui::Grid::new("linux_opts")
                        .num_columns(2)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Username:");
                            ui.text_edit_singleline(&mut self.state.username);
                            ui.end_row();
                            ui.label("Password:");
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.state.password)
                                            .password(!self.show_linux_password)
                                            .desired_width(180.0),
                                    );
                                    let toggle_lbl = if self.show_linux_password {
                                        "Hide"
                                    } else {
                                        "Show"
                                    };
                                    if ui.add(ghost_button(toggle_lbl)).clicked() {
                                        self.show_linux_password = !self.show_linux_password;
                                    }
                                });
                                ui.label(
                                    RichText::new(
                                        "Used for Linux login and sudo (auto-cleared from install.json after first boot)",
                                    )
                                    .size(10.5)
                                    .color(COL_DIM),
                                );
                            });
                            ui.end_row();
                            ui.label("Hostname:");
                            ui.text_edit_singleline(&mut self.state.hostname);
                            ui.end_row();
                            ui.label("Timezone:");
                            ui.text_edit_singleline(&mut self.state.timezone);
                            ui.end_row();
                            ui.label("Keymap:");
                            ui.text_edit_singleline(&mut self.state.keymap);
                            ui.end_row();
                        });
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.state.autologin, "Enable automatic login (Desktop & TTY)");
                    ui.checkbox(
                        &mut self.state.add_desktop_icon,
                        "Add distro icon shortcut to Windows Desktop after installation",
                    );
                    if self.state.source_kind == InstallSourceKind::IsoPersistent
                        && self.state.distro_id == "cachyos"
                    {
                        ui.add_space(6.0);
                        paint_hairline(ui);
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("CachyOS First-Boot Setup (Online, Skip-on-Error)")
                                .size(13.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.checkbox(
                            &mut self.state.cachyos_first_boot_setup,
                            "Auto-install CachyOS essentials on first boot (System update, GPU drivers via chwd, Octopi App Store, Package Installer, Cachy Updater, System Monitor)",
                        );
                        ui.indent("cachyos_gaming_indent", |ui| {
                            ui.add_enabled(
                                self.state.cachyos_first_boot_setup,
                                egui::Checkbox::new(
                                    &mut self.state.cachyos_install_gaming,
                                    "Also install CachyOS Gaming Stack (Steam, Proton, Lutris, Heroic, MangoHud, GameMode — ~2-3 GiB)",
                                ),
                            );
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Runs once in the background after Wi-Fi/Ethernet connects, shows desktop notifications, skips any step that errors, and logs to /var/log/winlux-cachyos-setup.log.",
                                )
                                .size(10.5)
                                .color(COL_DIM),
                            )
                            .wrap(),
                        );
                    }
                    if self.state.source_kind == InstallSourceKind::IsoPersistent {
                        let has_conv_sb = bundle_dl::is_converter_secure_boot_ready();
                        if !has_conv_sb {
                            self.state.secure_boot = false;
                        }
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.add_enabled(
                                has_conv_sb,
                                egui::Checkbox::new(
                                    &mut self.state.secure_boot,
                                    if has_conv_sb {
                                        "Enable UEFI Secure Boot (Microsoft-signed Shim 16.1 + MOK)"
                                    } else {
                                        "Enable UEFI Secure Boot (click 'Update Converter' in Step 1 first)"
                                    },
                                ),
                            );
                            pill_badge(ui, "BETA", COL_WARNING, COL_WARNING_BG, false);
                        });
                        if self.state.secure_boot {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Boots via Microsoft-signed Shim with Secure Boot ON (no BIOS change needed). Stages boot files on the FAT32 ESP (~45 MiB free required) and guides you through one-time MokManager key enrollment on first reboot.",
                                    )
                                    .size(10.5)
                                    .color(COL_PRIMARY),
                                )
                                .wrap(),
                            );
                        }
                    } else if self.state.source_kind == InstallSourceKind::Bundle {
                        let has_sb = self.artifacts.has_secure_boot();
                        if !has_sb {
                            self.state.secure_boot = false;
                        }
                        ui.add_enabled(
                            has_sb,
                            egui::Checkbox::new(
                                &mut self.state.secure_boot,
                                if has_sb {
                                    "Use Secure Boot shim + MOK payload"
                                } else {
                                    "Use Secure Boot shim + MOK payload (bundle lacks signed files)"
                                },
                            ),
                        );
                    } else {
                        self.state.secure_boot = false;
                    }
                }
            }
        });

        ui.add_space(10.0);

        // Post-Install Script Card (Optional)
        surface_card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Post-Install Script (Optional)")
                    .size(14.5)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Attach any .sh, .bash, .py, .pl, or .zsh script for installing software, drivers, or tweaks. CRLF line endings are converted to Unix LF automatically.",
                    )
                    .size(11.5)
                    .color(COL_MUTED),
                )
                .wrap(),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 200.0).max(180.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.state.post_install_script_path)
                        .desired_width(w)
                        .hint_text("C:\\Scripts\\my-setup.sh"),
                );
                #[cfg(windows)]
                if ui.add(ghost_button("Browse Script")).clicked() {
                    if let Some(file) = rfd::FileDialog::new()
                        .add_filter("Supported Scripts", &["sh", "bash", "py", "pl", "zsh"])
                        .pick_file()
                    {
                        self.state.post_install_script_path = file.to_string_lossy().to_string();
                    }
                }
                if !self.state.post_install_script_path.is_empty()
                    && ui.add(ghost_button("Clear")).clicked()
                {
                    self.state.post_install_script_path.clear();
                }
            });

            let sp = self.state.post_install_script_path.trim().to_string();
            if !sp.is_empty() {
                let path_buf = PathBuf::from(&sp);
                let exists = path_buf.is_file();
                let interp = detect_script_interpreter(&sp);
                let fname = path_buf
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| sp.clone());
                let size_kib = std::fs::metadata(&path_buf)
                    .map(|m| m.len() as f64 / 1024.0)
                    .unwrap_or(0.0);

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    if exists {
                        pill_badge(
                            ui,
                            &format!("{fname} ({size_kib:.1} KiB)"),
                            COL_SUCCESS,
                            COL_SUCCESS_BG,
                            true,
                        );
                    } else {
                        pill_badge(ui, "File not found", COL_DANGER, COL_DANGER_BG, true);
                    }
                    if let Some(i) = interp {
                        pill_badge(
                            ui,
                            &format!("Interpreter: {i}"),
                            COL_PRIMARY,
                            COL_PRIMARY_BG,
                            false,
                        );
                    } else {
                        pill_badge(
                            ui,
                            "Unsupported extension",
                            COL_DANGER,
                            COL_DANGER_BG,
                            true,
                        );
                    }
                    pill_badge(ui, "Auto LF-normalized", COL_SUCCESS, COL_SUCCESS_BG, true);
                });

                ui.add_space(6.0);
                match self.state.source_kind {
                    InstallSourceKind::IsoPersistent | InstallSourceKind::Bundle => {
                        ui.checkbox(
                            &mut self.state.post_install_auto_run,
                            "Auto-run on first boot (plus Desktop shortcut to re-run anytime)",
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Run as:").size(12.0).color(COL_MUTED));
                            ui.radio_value(
                                &mut self.state.post_install_run_as,
                                PostInstallRunAs::User,
                                "Normal User (terminal on first login)",
                            );
                            ui.radio_value(
                                &mut self.state.post_install_run_as,
                                PostInstallRunAs::Root,
                                "Root (unattended service)",
                            );
                        });
                    }
                    InstallSourceKind::Iso => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "In ISO mode, WinLux stages the LF-normalized script in WinLux\\<id>\\post-install\\ ready to run after booting.",
                                )
                                .size(11.5)
                                .color(COL_DIM),
                            )
                            .wrap(),
                        );
                    }
                }
            }
        });

        if self.state.source_kind == InstallSourceKind::IsoPersistent {
            ui.add_space(12.0);
            surface_card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Restore Home Backup (Optional)")
                        .size(14.5)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Restore a WinLux .tar.zst home backup into this fresh install (works even across different distros; never touches system files).",
                        )
                        .size(11.5)
                        .color(COL_DIM),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 200.0).max(180.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.state.restore_backup_path)
                            .desired_width(w)
                            .hint_text("D:\\WinLux-Backups\\cachyos-home-20270102.tar.zst"),
                    );
                    #[cfg(windows)]
                    if ui.add(ghost_button("Browse...")).clicked() {
                        if let Some(file) = rfd::FileDialog::new()
                            .add_filter("WinLux Home Backup (*.tar.zst)", &["zst"])
                            .pick_file()
                        {
                            self.state.restore_backup_path = file.to_string_lossy().to_string();
                        }
                    }
                    if !self.state.restore_backup_path.is_empty()
                        && ui.add(ghost_button("Clear")).clicked()
                    {
                        self.state.restore_backup_path.clear();
                    }
                });
                if !self.state.restore_backup_path.trim().is_empty() {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Restore into:").size(12.0).color(COL_MUTED));
                        ui.radio_value(
                            &mut self.state.restore_backup_direct,
                            false,
                            "~/WinLux-Restored/ (Recommended when switching distros)",
                        );
                        ui.radio_value(
                            &mut self.state.restore_backup_direct,
                            true,
                            "Directly into ~/ (Same distro reinstall)",
                        );
                    });
                }
            });
        }
    }

    fn render_step_review(&mut self, ui: &mut egui::Ui) {
        let errs = self.state.validate();
        let source_ok = self.source_is_ready();
        let confirm_ok = self.state.dedicated_confirmation_ok();
        let entry = self.selected_entry().clone();
        let bounds = self.current_storage_bounds(&entry);
        let script_trimmed = self.state.post_install_script_path.trim().to_string();
        let script_exists = script_trimmed.is_empty() || PathBuf::from(&script_trimmed).is_file();

        // Summary Card
        surface_card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Installation Summary")
                    .size(14.5)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.add_space(6.0);
            egui::Grid::new("review_summary")
                .num_columns(2)
                .spacing([20.0, 6.0])
                .show(ui, |ui| {
                    summary_row(
                        ui,
                        "Distro",
                        &format!("{} ({})", self.state.distro_name, self.state.distro_id),
                    );
                    match self.state.source_kind {
                        InstallSourceKind::IsoPersistent => {
                            let src = if self.state.iso_source_path.trim().is_empty() {
                                "(not selected)".to_string()
                            } else {
                                format!(
                                    "{} ({:.2} GiB)",
                                    self.state.iso_source_path.trim(),
                                    self.iso_info.size_gib()
                                )
                            };
                            summary_row(ui, "Source", &format!("Persistent Install from Official ISO - {src}"));
                            summary_row(
                                ui,
                                "Persistent Disk",
                                &format!("{} GiB ({})", self.state.size_gib, self.state.root_fs),
                            );
                            summary_row(
                                ui,
                                "Account",
                                &format!("{} @ {}", self.state.username, self.state.hostname),
                            );
                            summary_row(
                                ui,
                                "First Boot",
                                "WinLux Converter unpacks official ISO -> persistent loop disk (~60-90s), then reboots into Linux",
                            );
                            if self.state.distro_id == "cachyos" {
                                let cachy_lbl = if self.state.cachyos_first_boot_setup
                                    && self.state.cachyos_install_gaming
                                {
                                    "Essentials + Gaming Stack (auto on first boot, skip-on-error)"
                                } else if self.state.cachyos_first_boot_setup {
                                    "Essentials: Update, GPU drivers (chwd), Octopi, Updater, System Monitor"
                                } else {
                                    "Disabled (minimal live ISO base)"
                                };
                                summary_row(ui, "CachyOS Setup", cachy_lbl);
                            }
                        }
                        InstallSourceKind::Iso => {
                            let src = if self.state.iso_source_path.trim().is_empty() {
                                "(not selected)".to_string()
                            } else {
                                format!(
                                    "{} ({:.2} GiB)",
                                    self.state.iso_source_path.trim(),
                                    self.iso_info.size_gib()
                                )
                            };
                            summary_row(ui, "Source", &format!("ISO Image - {src}"));
                            summary_row(ui, "Boot Preset", self.effective_iso_preset().label());
                            if self.state.mode == InstallMode::LoopNtfs {
                                summary_row(
                                    ui,
                                    "ISO Storage",
                                    if self.state.iso_copy_to_install_dir {
                                        "Copy into WinLux folder"
                                    } else {
                                        "Boot in-place from current path"
                                    },
                                );
                                let alloc_label = if self.state.iso_allocate_storage {
                                    let extra = self.state.size_gib.saturating_sub(bounds.iso_gib);
                                    format!(
                                        "{} GiB (ISO ~{:.2} GiB + {} GiB storage file)",
                                        self.state.size_gib,
                                        self.iso_info.size_gib(),
                                        extra
                                    )
                                } else {
                                    format!("~{:.2} GiB (ISO only)", self.iso_info.size_gib())
                                };
                                summary_row(ui, "Allocated Storage", &alloc_label);
                            }
                        }
                        InstallSourceKind::Bundle => {
                            summary_row(
                                ui,
                                "Source",
                                &format!("WinLux Bundle - {}", self.bundle_dir_input.trim()),
                            );
                            summary_row(
                                ui,
                                "Size / FS",
                                &format!("{} GiB ({})", self.state.size_gib, self.state.root_fs),
                            );
                            summary_row(
                                ui,
                                "Account",
                                &format!("{} @ {}", self.state.username, self.state.hostname),
                            );
                        }
                    }
                    summary_row(ui, "Install Mode", self.state.mode.label());
                    if self.state.mode == InstallMode::DedicatedDrive {
                        let disk_desc = self
                            .state
                            .selected_disk_number
                            .and_then(|n| self.snapshot.disks.iter().find(|d| d.number == n))
                            .map(|d| d.display_name())
                            .unwrap_or_else(|| "(none selected)".to_string());
                        summary_row(ui, "Target Disk", &disk_desc);
                    }
                    summary_row(ui, "Metadata Dir", &self.state.install_folder);
                    summary_row(ui, "EFI Directory", &format!("\\EFI\\{}", self.state.efi_dir_name()));
                    summary_row(
                        ui,
                        "Desktop Shortcut",
                        if self.state.add_desktop_icon {
                            "Yes (Windows Desktop .lnk)"
                        } else {
                            "No"
                        },
                    );
                    let pi_summary = if script_trimmed.is_empty() {
                        "None".to_string()
                    } else {
                        let fname = PathBuf::from(&script_trimmed)
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| script_trimmed.clone());
                        let interp =
                            detect_script_interpreter(&script_trimmed).unwrap_or("unsupported");
                        match self.state.source_kind {
                            InstallSourceKind::IsoPersistent | InstallSourceKind::Bundle => {
                                let mode = if self.state.post_install_auto_run {
                                    "auto-run"
                                } else {
                                    "manual"
                                };
                                format!(
                                    "{fname} ({interp}, {}, {mode})",
                                    self.state.post_install_run_as.label()
                                )
                            }
                            InstallSourceKind::Iso => {
                                format!("{fname} ({interp}, staged in post-install\\)")
                            }
                        }
                    };
                    summary_row(ui, "Post-Install Script", &pi_summary);
                });
        });

        ui.add_space(10.0);

        // Pre-flight Checklist
        surface_card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Pre-flight Checklist")
                    .size(14.5)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if source_ok {
                    checklist_line(ui, COL_SUCCESS, "Installation source verified and ready.");
                } else {
                    checklist_line(ui, COL_DANGER, "Installation source is missing or incomplete.");
                    if ui.add(ghost_button("< Go to Step 1")).clicked() {
                        self.step = WizardStep::SelectDistro;
                    }
                }
            });
            if errs.is_empty() {
                checklist_line(ui, COL_SUCCESS, "Configuration validated cleanly.");
            } else {
                for e in &errs {
                    checklist_line(ui, COL_DANGER, e);
                }
            }
            if self.state.mode == InstallMode::LoopNtfs {
                if bounds.insufficient_space {
                    checklist_line(
                        ui,
                        COL_DANGER,
                        &format!(
                            "Not enough free space on {}:\\ (needs {} GiB min, {} GiB safely available with 4 GiB headroom).",
                            self.state.target_drive, bounds.min_gib, bounds.safe_max_gib
                        ),
                    );
                } else {
                    checklist_line(
                        ui,
                        COL_SUCCESS,
                        &format!(
                            "Storage fits safely on {}:\\ ({} GiB allocated; {} GiB max safe with 4 GiB headroom).",
                            self.state.target_drive, self.state.size_gib, bounds.safe_max_gib
                        ),
                    );
                }
                let target_vol = self
                    .snapshot
                    .volumes
                    .iter()
                    .find(|v| v.letter == self.state.target_drive)
                    .cloned();
                let target_warn = target_vol.as_ref().and_then(|v| v.health_warning.clone());
                let target_is_sys = target_vol.as_ref().is_some_and(|v| v.is_system);
                let target_is_usb = target_vol.as_ref().is_some_and(|v| v.is_usb_bus);
                let scan_clean =
                    target_warn.is_none() && self.drive_scan_is_clean_for(&self.state.target_drive);
                let scan_busy = self.drive_check_rx.is_some();
                let drive_letter = self.state.target_drive.clone();
                let cur_res = self
                    .drive_check_result
                    .as_ref()
                    .filter(|r| r.drive().eq_ignore_ascii_case(&drive_letter))
                    .cloned();

                if scan_clean {
                    checklist_line(
                        ui,
                        COL_SUCCESS,
                        &format!(
                            "Target drive {}:\\ health scan passed (0 filesystem errors).",
                            drive_letter
                        ),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        let msg = if let Some(ref run_msg) = self.drive_check_running {
                            run_msg.clone()
                        } else if let Some(ref warn) = target_warn {
                            format!(
                                "Target drive {}:\\ is flagged unhealthy ({warn}). Repair required before installing.",
                                drive_letter
                            )
                        } else if let Some(sysprobe::DriveCheckOutcome::ErrorsFound {
                            detail,
                            ..
                        }) = &cur_res
                        {
                            detail.clone()
                        } else if let Some(
                            sysprobe::DriveCheckOutcome::RepairScheduledOnReboot { detail, .. },
                        ) = &cur_res
                        {
                            detail.clone()
                        } else {
                            format!(
                                "Required: run a quick Drive Health Check on {}:\\ before installing.",
                                drive_letter
                            )
                        };
                        checklist_line(ui, COL_DANGER, &msg);
                        if ui
                            .add_enabled(
                                !scan_busy,
                                ghost_button(&format!("Check {}:\\ Now", drive_letter)),
                            )
                            .clicked()
                        {
                            self.start_drive_scan(&drive_letter);
                        }
                        if target_warn.is_some()
                            || matches!(
                                cur_res,
                                Some(sysprobe::DriveCheckOutcome::ErrorsFound { .. })
                            )
                        {
                            let rlbl = if target_is_sys {
                                format!("Schedule {}:\\ Repair", drive_letter)
                            } else {
                                format!("Repair {}:\\ Now", drive_letter)
                            };
                            if ui.add_enabled(!scan_busy, ghost_button(&rlbl)).clicked() {
                                self.start_drive_repair(&drive_letter, target_is_sys);
                            }
                        }
                    });
                }
                if target_is_usb {
                    checklist_line(
                        ui,
                        COL_WARNING,
                        &format!(
                            "Drive {}:\\ is on a USB bus — some external SSD enclosures reset under heavy Linux writes (prefer an internal SSD if I/O errors occur).",
                            drive_letter
                        ),
                    );
                }
            }
            if self.state.mode == InstallMode::DedicatedDrive {
                ui.horizontal(|ui| {
                    if confirm_ok {
                        checklist_line(
                            ui,
                            COL_SUCCESS,
                            &format!(
                                "Destructive wipe confirmed for Disk {}.",
                                self.state.selected_disk_number.unwrap_or(0)
                            ),
                        );
                    } else {
                        checklist_line(
                            ui,
                            COL_DANGER,
                            "Complete the destructive wipe confirmation in Step 2.",
                        );
                        if ui.add(ghost_button("< Go to Step 2")).clicked() {
                            self.step = WizardStep::Configure;
                        }
                    }
                });
            }
            if !script_exists {
                checklist_line(
                    ui,
                    COL_DANGER,
                    "Post-install script file not found. Update or clear it in Step 2.",
                );
            } else if !script_trimmed.is_empty()
                && detect_script_interpreter(&script_trimmed).is_some()
            {
                checklist_line(
                    ui,
                    COL_SUCCESS,
                    "Post-install script ready (will be normalized to Unix LF).",
                );
            }
            if self.snapshot.fast_startup_enabled == Some(true) {
                checklist_line(
                    ui,
                    COL_WARNING,
                    "Windows Fast Startup is ON. Disable it in Settings & Tools before writing NTFS from Linux.",
                );
            }
            if self.snapshot.secure_boot_enabled && !self.state.secure_boot {
                checklist_line(
                    ui,
                    COL_WARNING,
                    "Secure Boot is ON. Enable 'UEFI Secure Boot (Shim + MOK)' in Step 2, or turn Secure Boot OFF in UEFI/BIOS.",
                );
            } else if self.state.secure_boot {
                checklist_line(
                    ui,
                    COL_SUCCESS,
                    "UEFI Secure Boot enabled (Microsoft-signed Shim + SBAT GRUB + MOK key enrollment).",
                );
            }
            checklist_line(
                ui,
                COL_SUCCESS,
                "Windows stays your default OS (registered with displayorder /addlast).",
            );
        });

        if self.state.secure_boot {
            ui.add_space(10.0);
            surface_card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("First-Boot UEFI Secure Boot Enrollment (MokManager — 4 Steps)")
                        .size(13.5)
                        .strong()
                        .color(COL_PRIMARY),
                );
                ui.add_space(4.0);
                let efi_dir = self.state.efi_dir_name();
                for step_line in [
                    "1. On first reboot into WinLux, the blue MokManager screen opens automatically (press any key within 10s).",
                    &format!(
                        "2. Choose 'Enroll MOK'  ->  Continue  ->  Yes  ->  enter password 'winlux'  ->  Reboot. (If your BIOS blocks NVRAM pre-queue, use 'Enroll key from disk' -> \\EFI\\{efi_dir}\\winlux-mok.cer instead.)"
                    ),
                    "3. WinLux Converter runs once (2-5 min) and installs your persistent Linux OS.",
                    "4. CachyOS / Arch / Fedora only: on the second boot, MokManager prompts once more for your PC's unique kernel key -> choose 'Enroll MOK' -> Continue -> Yes -> password 'winlux' -> Reboot. (Ubuntu / Mint skips this step.)",
                ] {
                    ui.add(
                        egui::Label::new(RichText::new(step_line).size(11.5).color(COL_TEXT))
                            .wrap(),
                    );
                }
            });
        }

        if self.installing || !self.logs.is_empty() {
            ui.add_space(10.0);
            ui.add(
                egui::ProgressBar::new(self.progress)
                    .desired_height(18.0)
                    .text(RichText::new(&self.progress_label).size(11.0).color(Color32::WHITE))
                    .fill(COL_PRIMARY),
            );
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(COL_BLACK)
                .stroke(Stroke::new(1.0_f32, COL_BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt("install_logs")
                        .max_height(160.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &self.logs {
                                ui.label(
                                    RichText::new(line)
                                        .monospace()
                                        .size(11.0)
                                        .color(COL_TEXT),
                                );
                            }
                        });
                });
        }
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Settings & Tools")
                    .size(24.0)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(ghost_button("Re-scan System")).clicked() {
                    self.refresh_system();
                }
            });
        });
        ui.add_space(12.0);

        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("System Health & Firmware")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    egui::Grid::new("sys_health_grid")
                        .num_columns(2)
                        .spacing([20.0, 6.0])
                        .show(ui, |ui| {
                            summary_row(
                                ui,
                                "Environment",
                                if self.snapshot.is_windows {
                                    "Windows (Live Mode)"
                                } else {
                                    "Linux (UI Preview Mode)"
                                },
                            );
                            summary_row(
                                ui,
                                "Boot Firmware",
                                if self.snapshot.uefi_mode {
                                    "UEFI"
                                } else {
                                    "Legacy BIOS / Unknown"
                                },
                            );
                            summary_row(
                                ui,
                                "Secure Boot",
                                if self.snapshot.secure_boot_enabled {
                                    "Enabled (supported via Shim + MOK in Step 2)"
                                } else {
                                    "Disabled"
                                },
                            );
                            let fs_str = match self.snapshot.fast_startup_enabled {
                                Some(true) => {
                                    "Enabled (disable before mounting NTFS rw from Linux)"
                                }
                                Some(false) => "Disabled (safe)",
                                None => "Unknown",
                            };
                            summary_row(ui, "Windows Fast Startup", fs_str);
                        });
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        let check_lbl = if self.checking_update {
                            "Checking for Updates..."
                        } else {
                            "Check for Updates"
                        };
                        if ui
                            .add_enabled(
                                !self.checking_update && !self.updating,
                                ghost_button(check_lbl),
                            )
                            .clicked()
                        {
                            self.start_background_update_check(true);
                        }
                        if self.bundle_downloading {
                            if ui.add(danger_button("Cancel Converter Update")).clicked() {
                                self.cancel_bundle_download();
                            }
                        } else {
                            let conv_update_avail =
                                self.converter_update_state == ConverterUpdateState::UpdateAvailable;
                            let conv_lbl = if !is_converter_cached() {
                                "Download Converter"
                            } else if conv_update_avail {
                                "Update Converter (New!)"
                            } else {
                                "Update Converter"
                            };
                            let btn = if conv_update_avail {
                                success_button(conv_lbl)
                            } else {
                                ghost_button(conv_lbl)
                            };
                            if ui
                                .add(btn)
                                .on_hover_text(
                                    "Fetches and reinstalls the latest WinLux Universal ISO Converter (SHA-256 verified)",
                                )
                                .clicked()
                            {
                                self.trigger_converter_download(true);
                            }
                        }
                        if self.snapshot.is_windows && self.snapshot.fast_startup_enabled == Some(true)
                        {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Disable Fast Startup (powercfg /h off)")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(COL_WARNING_BG)
                                    .stroke(Stroke::new(1.0_f32, COL_WARNING))
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                match disable_fast_startup() {
                                    Ok(msg) => {
                                        self.set_toast(ToastKind::Success, msg);
                                        self.snapshot = probe_system();
                                    }
                                    Err(e) => self.set_toast(ToastKind::Error, format!("{e:#}")),
                                }
                            }
                        }
                    });
                    if let Some(stats) = self.bundle_dl_stats.clone() {
                        ui.add_space(8.0);
                        render_bundle_download_card(ui, &stats);
                    } else if let Some(ref sum) = self.bundle_dl_summary {
                        ui.add_space(6.0);
                        ui.label(RichText::new(sum).size(11.0).color(COL_SUCCESS));
                    }
                });

                ui.add_space(10.0);

                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Frequently Asked Questions (FAQ)")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    let faqs = [
                        (
                            "Is WinLux a VM or WSL? Does it run the real Linux kernel?",
                            "No VM and no WSL. When you click a distro's Desktop icon, your PC performs a one-shot UEFI reboot directly into bare-metal Linux. Windows is completely shut down while you're in Linux, so you get the real Linux kernel and direct hardware/GPU access.",
                        ),
                        (
                            "Will WinLux wipe or repartition my Windows drive?",
                            "No — in Loop Image mode (the default), WinLux never repartitions or erases any drive. It simply stores files inside the folder you choose. In Dedicated Whole Drive mode, disks containing Windows OS, EFI system, boot, or recovery partitions are permanently locked and verified before any write.",
                        ),
                        (
                            "How do I boot back into Windows after using Linux?",
                            "Just reboot normally from inside Linux. WinLux registers each distro with /addlast and uses one-shot UEFI bootsequence for launches, so Windows always stays your default OS.",
                        ),
                        (
                            "Why should I disable Windows Fast Startup and Secure Boot?",
                            "Windows Fast Startup uses hybrid hibernation, leaving your NTFS drive in a dirty state that Linux refuses to mount read-write. Secure Boot blocks stock Linux ISOs and unsigned GRUB loaders — turn it OFF in UEFI/BIOS before booting.",
                        ),
                        (
                            "Does WinLux save my files and installed apps across reboots?",
                            "Yes! In Persistent Install from .iso mode (the default), WinLux converts your official Linux .iso locally on your PC into a writable ext4/btrfs loop disk (<distro>.img). All files, apps, drivers, Wi-Fi settings, and system updates save permanently across every reboot. In Quick Live Test (.iso) mode, the ISO boots a temporary live session in RAM so changes reset on reboot.",
                        ),
                        (
                            "What is the difference between Persistent Install from .iso and Quick Live Test (.iso)?",
                            "Both use an official .iso downloaded straight from the distro's website — WinLux never hosts third-party distros. Persistent Install runs a one-time ~60-90s local conversion via our ~74 MiB open-source Alpine converter to unpack the official .iso into a permanent ext4/btrfs loop disk with your username & password. Quick Live Test skips conversion and boots the .iso in RAM for fast hardware checks.",
                        ),
                        (
                            "How is WinLux different from Ventoy or a Live USB?",
                            "Ventoy is great for a portable USB stick, while WinLux lives right on your internal SSD (or secondary drive) with no USB stick, no VM/vtoyboot setup, and no BIOS boot-menu juggling — just a one-click Desktop icon on Windows.",
                        ),
                        (
                            "How do I uninstall a distro cleanly?",
                            "Open the Installed Ones section at the bottom of the Homepage or the Uninstall tab in the sidebar, click Uninstall, and confirm twice. WinLux removes the UEFI entry, \\EFI\\WinLux-<id>\\ folder, Desktop shortcut, and metadata directory without touching Windows.",
                        ),
                    ];
                    for (q, a) in faqs {
                        egui::CollapsingHeader::new(RichText::new(q).size(12.5).color(COL_TEXT))
                            .id_salt(q)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(a).size(12.0).color(COL_MUTED))
                                        .wrap(),
                                );
                                ui.add_space(2.0);
                            });
                    }
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Possible Errors & Fixes")
                            .size(13.5)
                            .strong()
                            .color(COL_WARNING),
                    );
                    ui.add_space(4.0);
                    let error_fixes = [
                        (
                            "NTFS mount refused / dirty drive",
                            "Cause: Windows Fast Startup, hibernation, or a dirty volume (chkdsk flag). WinLux never force-mounts dirty NTFS or deletes hiberfil.sys.\nFix: Run `powercfg /h off` and `chkdsk <drive>: /f` in Admin CMD, then perform a full Shutdown (not Restart/Hibernate).",
                        ),
                        (
                            "Drive not found in converter",
                            "Cause: BitLocker encryption or Intel VMD/RAID hiding NVMe drives from Alpine.\nFix: Decrypt/suspend BitLocker, or switch SATA/NVMe from VMD/RAID to AHCI in BIOS/UEFI.",
                        ),
                        (
                            "I/O read error / uncompress failed",
                            "Cause: Corrupt .iso download, failing USB stick/cable, or dirty NTFS backing file.\nFix: Re-download the .iso, verify its SHA-256 checksum, and prefer an internal SSD over a USB hub/stick.",
                        ),
                        (
                            "No space left on device",
                            "Cause: Target .img too small for the extracted rootfs (especially CachyOS, Fedora, or Nobara gaming stacks).\nFix: Increase Storage Size in Step 2 (recommended: 32-40+ GiB).",
                        ),
                        (
                            "Black screen or hang after GPU driver update",
                            "Cause: Replacing GPU drivers while the old kernel module is still loaded.\nFix: CachyOS now uses an offline-update restart flow (systemd.offline-updates) automatically. On other distros, avoid killing the display manager during driver upgrades.",
                        ),
                        (
                            "Clock wrong when switching Windows <-> Linux",
                            "Cause: Windows RTC mode (RealTimeIsUniversal) mismatch.\nFix: WinLux auto-detects Windows RTC mode when Linux uses the detected Windows timezone.",
                        ),
                        (
                            "Secure Boot blocks grubx64.efi",
                            "Cause: Unsigned WinLux bootloader rejected by UEFI firmware.\nFix: Disable Secure Boot in your PC's UEFI/BIOS settings.",
                        ),
                        (
                            "mkinitcpio -P fails on Arch / CachyOS",
                            "Cause: Dangling live-ISO *.preset pointing to the stripped archiso.conf.\nFix: Automatically removed for all new Arch/CachyOS installs. On older installs, remove the stale preset referencing archiso.conf and run `sudo mkinitcpio -P`.",
                        ),
                        (
                            "Converter download returns 404 or fails",
                            "Cause: Transient GitHub release asset replacement or network hiccup.\nFix: WinLux automatically retries transient 404/5xx/timeouts. Click Update Converter again, or check firewall access to github.com and release-assets.githubusercontent.com.",
                        ),
                    ];
                    for (symptom, fix) in error_fixes {
                        egui::CollapsingHeader::new(
                            RichText::new(symptom).size(12.5).color(COL_TEXT),
                        )
                        .id_salt(format!("err_{symptom}"))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(fix).size(12.0).color(COL_MUTED))
                                    .wrap(),
                            );
                            ui.add_space(2.0);
                        });
                    }
                });

                ui.add_space(10.0);

                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Detected Volumes")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    for v in &self.snapshot.volumes {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(v.display_name()).strong().color(COL_TEXT));
                            if v.is_system {
                                pill_badge(ui, "OS", COL_PRIMARY, COL_PRIMARY_BG, false);
                            }
                            let uuid_str = v.uuid.as_deref().unwrap_or("UUID unavailable");
                            ui.label(
                                RichText::new(format!("UUID: {uuid_str}"))
                                    .monospace()
                                    .size(11.0)
                                    .color(COL_DIM),
                            );
                        });
                        free_space_bar(ui, v);
                        ui.add_space(8.0);
                    }

                    paint_hairline(ui);
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Physical Disks")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);
                    for d in &self.snapshot.disks {
                        ui.horizontal(|ui| {
                            paint_dot(
                                ui,
                                if d.is_locked() { COL_WARNING } else { COL_SUCCESS },
                                3.5,
                            );
                            ui.label(RichText::new(d.display_name()).color(COL_TEXT).size(12.0));
                        });
                    }
                });

                ui.add_space(10.0);

                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Local ISO Conversion & Advanced Bundle Guide")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Persistent Install from .iso (Recommended): Download any official Linux .iso (CachyOS, Ubuntu, Mint, Fedora, Nobara, Debian, Arch) and pick it in Install Distro > Step 1. WinLux caches one ~74 MiB open-source Alpine converter image and unpacks your .iso locally on first boot (~60-90s) into a permanent ext4/btrfs loop disk.",
                            )
                            .size(12.0)
                            .color(COL_TEXT),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Optional Local Bundle (.img.zst): Power users can also build custom images locally on Linux with:")
                                .size(12.0)
                                .color(COL_MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(COL_BLACK)
                        .stroke(Stroke::new(1.0_f32, COL_BORDER))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("sudo ./distro-builder/arch-cachyos/build-distro.sh --distro cachyos --desktop kde --size-gib 24")
                                    .monospace()
                                    .size(11.0)
                                    .color(COL_PRIMARY),
                            );
                        });
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Safety reminder: Disable Windows Fast Startup, turn Secure Boot OFF for stock ISOs/unsigned GRUB, and keep BitLocker decrypted on the drive hosting loop/ISO images.",
                            )
                            .size(11.5)
                            .color(COL_MUTED),
                        )
                        .wrap(),
                    );
                });
            });
    }
}

impl eframe::App for WinLuxApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_deploy();
        self.poll_update();
        self.poll_converter_update();
        self.poll_drive_check();
        self.poll_bundle_download();
        if self.installing
            || self.updating
            || self.checking_update
            || self.converter_update_rx.is_some()
            || self.drive_check_rx.is_some()
            || self.bundle_downloading
        {
            ctx.request_repaint();
        }

        egui::SidePanel::left("winlux_nav")
            .resizable(false)
            .exact_width(220.0)
            .frame(
                egui::Frame::new()
                    .fill(COL_BLACK)
                    .stroke(Stroke::new(1.0_f32, COL_BORDER))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| self.render_sidebar(ui));

        // Fixed bottom action bar when in the Install Wizard
        if self.tab == NavTab::Install {
            egui::TopBottomPanel::bottom("wizard_footer")
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(COL_BLACK))
                .show(ctx, |ui| self.render_wizard_footer(ui));
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(COL_BLACK)
                    .inner_margin(Margin::same(22)),
            )
            .show(ctx, |ui| {
                if let Some((kind, text)) =
                    self.toast.as_ref().map(|t| (t.kind, t.text.clone()))
                {
                    let (fg, bg) = match kind {
                        ToastKind::Info => (COL_PRIMARY, COL_PRIMARY_BG),
                        ToastKind::Success => (COL_SUCCESS, COL_SUCCESS_BG),
                        ToastKind::Warning => (COL_WARNING, COL_WARNING_BG),
                        ToastKind::Error => (COL_DANGER, COL_DANGER_BG),
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, fg))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                paint_dot(ui, fg, 4.0);
                                ui.label(RichText::new(text).color(Color32::WHITE).size(12.0));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.add(ghost_button("Dismiss")).clicked() {
                                            self.toast = None;
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(10.0);
                }

                if self.converter_update_state == ConverterUpdateState::UpToDate
                    && !self.bundle_downloading
                {
                    egui::Frame::new()
                        .fill(COL_SUCCESS_BG)
                        .stroke(Stroke::new(1.0_f32, COL_SUCCESS.gamma_multiply(0.85)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                paint_dot(ui, COL_SUCCESS, 3.6);
                                ui.label(
                                    RichText::new(
                                        "Latest WinLux Converter installed (up to date).",
                                    )
                                    .size(11.5)
                                    .strong()
                                    .color(COL_SUCCESS),
                                );
                            });
                        });
                    ui.add_space(8.0);
                } else if self.converter_update_state == ConverterUpdateState::UpdateAvailable
                    && !self.bundle_downloading
                {
                    egui::Frame::new()
                        .fill(COL_SUCCESS_BG)
                        .stroke(Stroke::new(1.0_f32, COL_SUCCESS))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                paint_dot(ui, COL_SUCCESS, 3.6);
                                ui.label(
                                    RichText::new(
                                        "A new WinLux Converter update is available.",
                                    )
                                    .size(11.5)
                                    .strong()
                                    .color(COL_SUCCESS),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.add(success_button("Update Converter")).clicked() {
                                            self.trigger_converter_download(true);
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(8.0);
                }

                match self.tab {
                    NavTab::Dashboard => self.render_dashboard(ui),
                    NavTab::Install => {
                        self.render_wizard_header(ui);
                        egui::ScrollArea::vertical()
                            .id_salt(match self.step {
                                WizardStep::SelectDistro => "wiz_step_1",
                                WizardStep::Configure => "wiz_step_2",
                                WizardStep::ReviewAndInstall => "wiz_step_3",
                            })
                            .auto_shrink([false, false])
                            .show(ui, |ui| match self.step {
                                WizardStep::SelectDistro => self.render_step_select(ui),
                                WizardStep::Configure => self.render_step_configure(ui),
                                WizardStep::ReviewAndInstall => self.render_step_review(ui),
                            });
                    }
                    NavTab::SecureBoot => self.render_secure_boot_section(ui),
                    NavTab::BackupRestore => self.render_backup_restore_section(ui),
                    NavTab::Uninstall => self.render_uninstall_section(ui),
                    NavTab::Settings => self.render_settings(ui),
                }
            });

        if self.show_whats_new {
            self.render_whats_new_modal(ctx);
        } else if self.show_startup_guide {
            self.render_startup_guide_modal(ctx);
        }
    }
}

impl WinLuxApp {
    fn render_whats_new_modal(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_whats_new = false;
            return;
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("winlux_whats_new_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(195));
            });

        egui::Window::new("winlux_whats_new")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(540.0, 0.0))
            .frame(
                egui::Frame::new()
                    .fill(COL_SURFACE)
                    .stroke(Stroke::new(1.2_f32, COL_PRIMARY))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(500.0);
                    ui.horizontal(|ui| {
                        if let Some(logo) = &self.logo_tex {
                            ui.add(egui::Image::new(logo).fit_to_exact_size(Vec2::splat(28.0)));
                            ui.add_space(4.0);
                        }
                        ui.label(
                            RichText::new("What's New in WinLux")
                                .size(16.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        pill_badge(
                            ui,
                            &format!("v{APP_VERSION}"),
                            COL_PRIMARY,
                            COL_PRIMARY_BG,
                            false,
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Latest user-focused improvements in this build:")
                            .size(12.0)
                            .color(COL_MUTED),
                    );
                    ui.add_space(10.0);
                    paint_hairline(ui);
                    ui.add_space(10.0);

                    let highlights = [
                        (
                            "UEFI Secure Boot Support (Beta)",
                            "Boot Linux with Secure Boot ON using Microsoft dual-signed Shim 16.1 (2011 + 2023 CA) + SBAT GRUB + per-PC kernel signing. Manage it anytime in the new Secure Boot sidebar tab — including one-click upgrade & revert for existing installs (no reinstall needed).",
                        ),
                        (
                            "External USB SSD Reliability Fix",
                            "Automatic USB bridge UAS-to-BOT fallback prevents I/O errors on external NVMe/SATA USB enclosures (such as Realtek RTL9210) without touching Windows.",
                        ),
                        (
                            "Built-in Drive Health Check & Safe NTFS Protection",
                            "Pre-install drive health check with one-click Repair Drive, plus zero force-mounting of dirty/hibernated NTFS volumes.",
                        ),
                        (
                            "Smaller Converter & One-Click MokManager Recovery",
                            "Trimmed converter fits even on standard 100 MiB Windows 11 ESPs, and GRUB now includes a one-click 'Enroll Secure Boot Key (MokManager)' fallback entry.",
                        ),
                    ];
                    for (title, body) in highlights {
                        egui::Frame::new()
                            .fill(COL_ELEVATED)
                            .stroke(Stroke::new(1.0_f32, COL_BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(title)
                                        .size(12.5)
                                        .strong()
                                        .color(COL_PRIMARY),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(body).size(11.5).color(COL_TEXT),
                                    )
                                    .wrap(),
                                );
                            });
                        ui.add_space(6.0);
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add(ghost_button("Open Secure Boot Tab")).clicked() {
                            self.show_whats_new = false;
                            self.show_startup_guide = false;
                            self.tab = NavTab::SecureBoot;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(primary_button("Continue  >", Vec2::new(130.0, 34.0)))
                                .clicked()
                            {
                                self.show_whats_new = false;
                            }
                        });
                    });
                });
            });
    }

    fn render_backup_restore_section(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Backup & Restore")
                        .size(24.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.label(
                    RichText::new(
                        "Back up your Linux /home data to your Windows drive (works even if Linux won't boot) and restore it into any new or reinstalled distro.",
                    )
                    .size(12.5)
                    .color(COL_MUTED),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(ghost_button("Refresh")).clicked() {
                    self.home_backups = scan_all_home_backups(&self.snapshot.volumes);
                    self.set_toast(
                        ToastKind::Info,
                        format!("Found {} home backup(s).", self.home_backups.len()),
                    );
                }
                if ui.add(ghost_button("Open Backups Folder")).clicked() {
                    match open_backups_folder(&self.snapshot.volumes) {
                        Ok(dir) => self.set_toast(ToastKind::Info, format!("Opened {dir}")),
                        Err(e) => self.set_toast(ToastKind::Error, format!("Open folder failed: {e:#}")),
                    }
                }
            });
        });

        ui.add_space(12.0);
        egui::ScrollArea::vertical()
            .id_salt("backup_restore_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Summary Banner
                let total_bytes: u64 = self.home_backups.iter().map(|b| b.size_bytes).sum();
                let banner_title = if self.home_backups.is_empty() {
                    "No WinLux home backups found yet".to_string()
                } else {
                    format!(
                        "{} saved home backup(s)  ({:.1} MiB total)",
                        self.home_backups.len(),
                        total_bytes as f64 / (1024.0 * 1024.0)
                    )
                };
                alert_banner(
                    ui,
                    if self.home_backups.is_empty() { COL_PRIMARY } else { COL_SUCCESS },
                    if self.home_backups.is_empty() { COL_ELEVATED } else { COL_SUCCESS_BG },
                    &banner_title,
                    "Backups live in <drive>:\\WinLux-Backups\\ outside your distro folder, so uninstalling a distro never deletes your personal data.",
                );

                ui.add_space(14.0);

                // Section 1: Back Up an Installed Distro
                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("1. Back Up an Installed Distro (Read-Only Rescue Mode)")
                            .size(15.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Reboots once into WinLux Rescue mode, mounts your .img strictly read-only, archives /home (excluding caches & Trash) to WinLux-Backups\\, and reboots back to Windows. Already inside Linux? Run `sudo winlux-backup-home` with zero reboot.",
                            )
                            .size(11.5)
                            .color(COL_DIM),
                        )
                        .wrap(),
                    );
                    ui.add_space(10.0);

                    let installed = self.snapshot.installed.clone();
                    let loop_installs: Vec<(usize, crate::model::InstalledDistro)> = installed
                        .into_iter()
                        .enumerate()
                        .filter(|(_, d)| d.mode == InstallMode::LoopNtfs && d.loop_image_path.is_some())
                        .collect();

                    if loop_installs.is_empty() {
                        ui.label(
                            RichText::new(
                                "No Loop-mode Linux installations detected yet. You can still restore any existing .tar.zst backup below.",
                            )
                            .size(12.0)
                            .color(COL_MUTED),
                        );
                    } else {
                        for (idx, info) in &loop_installs {
                            egui::Frame::new()
                                .fill(COL_ELEVATED)
                                .stroke(Stroke::new(1.0_f32, COL_BORDER))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if let Some(tex) = self.icons.get(&info.distro_id) {
                                            ui.image((tex.id(), Vec2::splat(30.0)));
                                            ui.add_space(6.0);
                                        }
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(&info.distro_name)
                                                    .size(13.5)
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}  |  {} GiB ({})",
                                                    info.install_dir, info.size_gib, info.root_fs
                                                ))
                                                .size(11.0)
                                                .color(COL_MUTED),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if self.backup_confirm_idx == Some(*idx) {
                                                    if ui.add(ghost_button("Cancel")).clicked() {
                                                        self.backup_confirm_idx = None;
                                                    }
                                                    if ui
                                                        .add(success_button("Confirm Reboot & Backup"))
                                                        .clicked()
                                                    {
                                                        self.backup_confirm_idx = None;
                                                        match start_rescue_home_backup(info) {
                                                            Ok(msg) => {
                                                                self.set_toast(ToastKind::Info, msg)
                                                            }
                                                            Err(e) => self.set_toast(
                                                                ToastKind::Error,
                                                                format!("Backup error: {e:#}"),
                                                            ),
                                                        }
                                                    }
                                                } else if ui
                                                    .add(primary_button(
                                                        "Backup /home Now",
                                                        Vec2::new(140.0, 30.0),
                                                    ))
                                                    .clicked()
                                                {
                                                    self.backup_confirm_idx = Some(*idx);
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    }
                });

                ui.add_space(14.0);

                // Section 2: Saved Backups Library
                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("2. Saved Backups Library & Restore")
                                .size(15.0)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            #[cfg(windows)]
                            if ui.add(ghost_button("Browse Other .tar.zst...")).clicked() {
                                if let Some(file) = rfd::FileDialog::new()
                                    .add_filter("WinLux Home Backup (*.tar.zst)", &["zst"])
                                    .pick_file()
                                {
                                    let p = file.to_string_lossy().to_string();
                                    self.state.restore_backup_path = p.clone();
                                    self.state.source_kind = InstallSourceKind::IsoPersistent;
                                    self.tab = NavTab::Install;
                                    self.step = WizardStep::SelectDistro;
                                    self.set_toast(
                                        ToastKind::Success,
                                        format!(
                                            "Selected backup {p} — pick any distro & .iso to restore your /home!"
                                        ),
                                    );
                                }
                            }
                        });
                    });
                    ui.add_space(6.0);

                    let backups = self.home_backups.clone();
                    if backups.is_empty() {
                        ui.label(
                            RichText::new(
                                "No .tar.zst archives found in any drive's WinLux-Backups\\ folder yet. Create one above or click 'Browse Other .tar.zst...' to restore an external backup.",
                            )
                            .size(12.0)
                            .color(COL_MUTED),
                        );
                    } else {
                        let mut refresh_needed = false;
                        for bk in &backups {
                            let size_str = if bk.size_bytes >= 1024 * 1024 * 1024 {
                                format!("{:.2} GiB", bk.size_bytes as f64 / (1024.0 * 1024.0 * 1024.0))
                            } else if bk.size_bytes >= 1024 * 1024 {
                                format!("{:.1} MiB", bk.size_bytes as f64 / (1024.0 * 1024.0))
                            } else {
                                format!("{:.1} KiB", bk.size_bytes as f64 / 1024.0)
                            };
                            let is_selected =
                                self.state.restore_backup_path.trim() == bk.full_path;
                            egui::Frame::new()
                                .fill(COL_ELEVATED)
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if is_selected { COL_SUCCESS } else { COL_BORDER },
                                ))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(&bk.filename)
                                                        .size(13.0)
                                                        .strong()
                                                        .color(Color32::WHITE),
                                                );
                                                pill_badge(
                                                    ui,
                                                    &size_str,
                                                    COL_PRIMARY,
                                                    COL_SURFACE,
                                                    false,
                                                );
                                                if is_selected {
                                                    pill_badge(
                                                        ui,
                                                        "Selected for Install",
                                                        COL_SUCCESS,
                                                        COL_SUCCESS_BG,
                                                        false,
                                                    );
                                                }
                                            });
                                            ui.label(
                                                RichText::new(&bk.full_path)
                                                    .size(11.0)
                                                    .color(COL_DIM),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if self.delete_backup_confirm.as_deref()
                                                    == Some(bk.full_path.as_str())
                                                {
                                                    if ui.add(ghost_button("Cancel")).clicked() {
                                                        self.delete_backup_confirm = None;
                                                    }
                                                    if ui.add(danger_button("Confirm Delete")).clicked() {
                                                        self.delete_backup_confirm = None;
                                                        match delete_home_backup(&bk.full_path) {
                                                            Ok(()) => {
                                                                if is_selected {
                                                                    self.state.restore_backup_path.clear();
                                                                }
                                                                self.set_toast(
                                                                    ToastKind::Success,
                                                                    format!("Deleted {}", bk.filename),
                                                                );
                                                                refresh_needed = true;
                                                            }
                                                            Err(e) => self.set_toast(
                                                                ToastKind::Error,
                                                                format!("Delete failed: {e:#}"),
                                                            ),
                                                        }
                                                    }
                                                } else {
                                                    if ui.add(ghost_button("Delete")).clicked() {
                                                        self.delete_backup_confirm =
                                                            Some(bk.full_path.clone());
                                                    }
                                                    if ui
                                                        .add(success_button("Use in New Install"))
                                                        .clicked()
                                                    {
                                                        self.state.restore_backup_path =
                                                            bk.full_path.clone();
                                                        self.state.source_kind =
                                                            InstallSourceKind::IsoPersistent;
                                                        self.tab = NavTab::Install;
                                                        self.step = WizardStep::SelectDistro;
                                                        self.set_toast(
                                                            ToastKind::Success,
                                                            format!(
                                                                "Backup '{}' queued for restore! Pick any distro & .iso to install.",
                                                                bk.filename
                                                            ),
                                                        );
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(6.0);
                        }
                        if refresh_needed {
                            self.home_backups = scan_all_home_backups(&self.snapshot.volumes);
                        }
                    }
                });

                ui.add_space(14.0);

                // Section 3: Cross-Distro Safety Notes
                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("3. How Cross-Distro Restore Stays Safe")
                            .size(14.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);
                    for tip in [
                        "• Only /home/<user> data is archived and restored — system files (/etc, /usr, /boot) are never copied, so a corrupted OS can never corrupt a fresh install.",
                        "• Switching distros (e.g. CachyOS -> Fedora)? Keep the default '~/WinLux-Restored/' mode in Step 2 so desktop themes/dotfiles never clash.",
                        "• Reinstalling the same distro? Choose 'Directly into ~/' in Step 2 to bring back your full home folder in place.",
                    ] {
                        ui.add(
                            egui::Label::new(RichText::new(tip).size(11.5).color(COL_MUTED)).wrap(),
                        );
                        ui.add_space(2.0);
                    }
                });
            });
    }

    fn render_secure_boot_section(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("UEFI Secure Boot")
                            .size(24.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    pill_badge(ui, "BETA", COL_WARNING, COL_WARNING_BG, false);
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Keep Windows 11 Secure Boot ON while booting persistent Linux installs via Microsoft dual-signed Shim 16.1 + per-PC MOK signing.",
                        )
                        .size(12.0)
                        .color(COL_MUTED),
                    )
                    .wrap(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(ghost_button("Re-scan System")).clicked() {
                    self.refresh_system();
                }
            });
        });
        ui.add_space(12.0);

        let sb_assets_ready = bundle_dl::is_converter_secure_boot_ready();
        if !sb_assets_ready {
            alert_banner(
                ui,
                COL_WARNING,
                COL_WARNING_BG,
                "Update Converter required for Secure Boot (Shim 16.1).",
                "Click 'Download / Update Converter' below to fetch Microsoft dual-signed shimx64.efi, mmx64.efi, and winlux-mok.cer.",
            );
            ui.add_space(8.0);
            if !self.bundle_downloading
                && ui
                    .add(primary_button(
                        "Download / Update Converter",
                        Vec2::new(220.0, 34.0),
                    ))
                    .clicked()
            {
                self.trigger_converter_download(true);
            }
            ui.add_space(10.0);
        } else if self.snapshot.secure_boot_enabled {
            alert_banner(
                ui,
                COL_SUCCESS,
                COL_SUCCESS_BG,
                "UEFI Secure Boot is ON and Shim 16.1 assets are ready.",
                "New Persistent ISO installs will enable Secure Boot automatically in Step 2, or upgrade any existing install below without reinstalling.",
            );
            ui.add_space(10.0);
        } else {
            alert_banner(
                ui,
                COL_PRIMARY,
                COL_PRIMARY_BG,
                "UEFI Secure Boot is currently OFF (Shim 16.1 assets are ready).",
                "Existing Secure Boot OFF installs continue working identically. You can pre-upgrade any install below before turning Secure Boot ON in BIOS.",
            );
            ui.add_space(10.0);
        }

        egui::ScrollArea::vertical()
            .id_salt("secure_boot_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // How It Works + Failure Fallbacks
                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("How It Works (One-Time Setup)")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(4.0);
                    for line in [
                        "1. First boot opens MokManager (press any key within 10s): WinLux pre-queues its MOK from Windows so you just pick 'Enroll MOK' -> Continue -> Yes -> password 'winlux' -> Reboot — no folder browsing! (Fallback if BIOS locks NVRAM: 'Enroll key from disk' -> \\EFI\\WinLux-<id>\\winlux-mok.cer.)",
                        "2. WinLux Converter runs once, installs your distro, and (for CachyOS / Arch / Fedora) generates a unique per-PC kernel key in /etc/winlux-sb/.",
                        "3. Second boot (CachyOS / Arch / Fedora only): MokManager prompts once for your PC's kernel key -> 'Enroll MOK' -> Continue -> Yes -> password 'winlux' -> Reboot. (Ubuntu / Mint skips this — already Canonical-signed!)",
                        "4. Missed the 10-second prompt? GRUB automatically offers 'Enroll Secure Boot Key (MokManager)' right in the boot menu.",
                    ] {
                        ui.add(
                            egui::Label::new(RichText::new(line).size(11.5).color(COL_TEXT)).wrap(),
                        );
                        ui.add_space(2.0);
                    }
                    ui.add_space(6.0);
                    paint_hairline(ui);
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Safety & Failure Fallbacks (Windows Always Protected)")
                            .size(13.0)
                            .strong()
                            .color(COL_SUCCESS),
                    );
                    for line in [
                        "• Windows stays your default OS at all times — simply restarting/power-cycling always returns straight to Windows.",
                        "• 'Return to Windows Boot Manager' is always available in GRUB (Microsoft-signed, works with Secure Boot ON or OFF).",
                        "• Upgrading an existing install is 100% reversible via 'Revert to Standard (SB OFF)' below without touching your Linux files.",
                    ] {
                        ui.add(
                            egui::Label::new(RichText::new(line).size(11.5).color(COL_MUTED))
                                .wrap(),
                        );
                    }
                });

                ui.add_space(10.0);

                // Manage Existing Installations
                surface_card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Manage Existing Installations (No Reinstall Required)")
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(6.0);
                    let installed = self.snapshot.installed.clone();
                    if installed.is_empty() {
                        ui.label(
                            RichText::new(
                                "No existing WinLux installations detected. Go to Install Distro to create a new install with Secure Boot (Beta).",
                            )
                            .size(12.0)
                            .color(COL_MUTED),
                        );
                    } else {
                        for info in &installed {
                            egui::Frame::new()
                                .fill(COL_ELEVATED)
                                .stroke(Stroke::new(1.0_f32, COL_BORDER))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.vertical(|ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(&info.distro_name)
                                                        .size(13.5)
                                                        .strong()
                                                        .color(Color32::WHITE),
                                                );
                                                if info.secure_boot {
                                                    pill_badge(
                                                        ui,
                                                        "Secure Boot ON",
                                                        COL_SUCCESS,
                                                        COL_SUCCESS_BG,
                                                        false,
                                                    );
                                                } else {
                                                    pill_badge(
                                                        ui,
                                                        "Standard (SB OFF)",
                                                        COL_MUTED,
                                                        COL_SURFACE,
                                                        false,
                                                    );
                                                }
                                            });
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}  |  {}",
                                                    info.install_dir, info.efi_dir
                                                ))
                                                .size(11.0)
                                                .color(COL_MUTED),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if info.secure_boot {
                                                    if ui
                                                        .add(warning_button(
                                                            "Revert to Standard (SB OFF)",
                                                        ))
                                                        .clicked()
                                                    {
                                                        match deploy::disable_secure_boot_for_existing_install(info) {
                                                            Ok(msg) => {
                                                                self.set_toast(ToastKind::Success, msg);
                                                                self.refresh_system();
                                                            }
                                                            Err(err) => {
                                                                self.set_toast(
                                                                    ToastKind::Error,
                                                                    format!("Revert failed: {err:#}"),
                                                                );
                                                            }
                                                        }
                                                    }
                                                } else if matches!(
                                                    info.source_kind,
                                                    InstallSourceKind::IsoPersistent
                                                        | InstallSourceKind::Bundle
                                                ) && ui
                                                    .add_enabled(
                                                        sb_assets_ready,
                                                        success_button("Enable Secure Boot (Beta)"),
                                                    )
                                                    .clicked()
                                                {
                                                    match deploy::enable_secure_boot_for_existing_install(info) {
                                                        Ok(msg) => {
                                                            self.set_toast(ToastKind::Success, msg);
                                                            self.refresh_system();
                                                        }
                                                        Err(err) => {
                                                            self.set_toast(
                                                                ToastKind::Error,
                                                                format!(
                                                                    "Enable Secure Boot failed: {err:#}"
                                                                ),
                                                            );
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    }
                });
            });
    }

    fn render_startup_guide_modal(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_startup_guide = false;
            return;
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("winlux_startup_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(190));
            });

        const CONVERTER_URL: &str = "https://github.com/pittyright-sudo/WinLux/tree/main/converter-builder";

        egui::Window::new("winlux_startup_guide")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(540.0, 0.0))
            .frame(
                egui::Frame::new()
                    .fill(COL_SURFACE)
                    .stroke(Stroke::new(1.2_f32, COL_PRIMARY))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(500.0);

                    // Header row
                    ui.horizontal(|ui| {
                        if let Some(logo) = &self.logo_tex {
                            ui.add(egui::Image::new(logo).fit_to_exact_size(Vec2::splat(28.0)));
                            ui.add_space(4.0);
                        }
                        ui.label(
                            RichText::new("Welcome to WinLux — Choosing an Install Mode")
                                .size(15.5)
                                .strong()
                                .color(Color32::WHITE),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (cr, cresp) = ui.allocate_exact_size(
                                Vec2::splat(26.0),
                                egui::Sense::click(),
                            );
                            let cbg = if cresp.hovered() {
                                COL_HOVER
                            } else {
                                COL_ELEVATED
                            };
                            let cfg = if cresp.hovered() {
                                Color32::WHITE
                            } else {
                                COL_MUTED
                            };
                            ui.painter().rect_filled(cr, CornerRadius::same(6), cbg);
                            ui.painter().rect_stroke(
                                cr,
                                CornerRadius::same(6),
                                Stroke::new(1.0_f32, COL_BORDER_STRONG),
                                egui::StrokeKind::Inside,
                            );
                            let pad = 7.5;
                            ui.painter().line_segment(
                                [Pos2::new(cr.left() + pad, cr.top() + pad), Pos2::new(cr.right() - pad, cr.bottom() - pad)],
                                Stroke::new(1.5_f32, cfg),
                            );
                            ui.painter().line_segment(
                                [Pos2::new(cr.right() - pad, cr.top() + pad), Pos2::new(cr.left() + pad, cr.bottom() - pad)],
                                Stroke::new(1.5_f32, cfg),
                            );
                            if cresp.clicked() {
                                self.show_startup_guide = false;
                            }
                        });
                    });

                    ui.add_space(10.0);
                    paint_hairline(ui);
                    ui.add_space(12.0);

                    // Card 1 — Persistent Install from official .iso (recommended)
                    egui::Frame::new()
                        .fill(COL_SUCCESS_BG)
                        .stroke(Stroke::new(1.0_f32, COL_SUCCESS.gamma_multiply(0.85)))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(13))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                paint_dot(ui, COL_SUCCESS, 4.0);
                                ui.label(
                                    RichText::new("Persistent Install from .iso  -  Best for Daily Use")
                                        .size(13.0)
                                        .strong()
                                        .color(COL_SUCCESS),
                                );
                            });
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Pick any official Linux .iso downloaded straight from the distro's website. WinLux converts it locally on your PC into a 100% persistent ext4/btrfs install — keeping all official drivers, desktop themes, Wi-Fi, Bluetooth, and apps, with all files and settings saved permanently across reboots.",
                                    )
                                    .size(12.0)
                                    .color(COL_TEXT),
                                )
                                .wrap(),
                            );
                        });

                    ui.add_space(10.0);

                    // Card 2 — Quick Live Test (.iso)
                    egui::Frame::new()
                        .fill(COL_PRIMARY_BG)
                        .stroke(Stroke::new(1.0_f32, COL_PRIMARY.gamma_multiply(0.75)))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(13))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                paint_dot(ui, COL_PRIMARY, 4.0);
                                ui.label(
                                    RichText::new("Quick Live Test (.iso)  -  Best for Testing an OS")
                                        .size(13.0)
                                        .strong()
                                        .color(COL_PRIMARY),
                                );
                            });
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Choose Quick Live Test if you just want to test how an official .iso runs on your PC without converting. It boots a temporary live session in RAM, so files and settings reset on reboot.",
                                    )
                                    .size(12.0)
                                    .color(COL_TEXT),
                                )
                                .wrap(),
                            );
                        });

                    ui.add_space(10.0);

                    // Card 3 — Zero third-party distro hosting
                    egui::Frame::new()
                        .fill(COL_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, COL_BORDER_STRONG))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::same(13))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("100% Local Conversion — Zero Hosted Distros")
                                    .size(12.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "WinLux never hosts or redistributes modified Linux distributions. You always bring your own official upstream .iso; WinLux only uses a tiny ~74 MiB open-source Alpine converter image locally on your machine. Inspect the converter source on GitHub:",
                                    )
                                    .size(11.5)
                                    .color(COL_MUTED),
                                )
                                .wrap(),
                            );
                            ui.add_space(5.0);
                            ui.hyperlink_to(
                                RichText::new(CONVERTER_URL).size(11.5).color(COL_PRIMARY),
                                CONVERTER_URL,
                            );
                        });

                    ui.add_space(14.0);

                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "WinLux is an independent open-source project, not affiliated with or endorsed by any Linux distribution or Microsoft. All trademarks belong to their respective owners.",
                            )
                            .size(10.0)
                            .color(COL_DIM),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    // Footer buttons
                    ui.horizontal(|ui| {
                        if ui.add(ghost_button("Open Install Distro")).clicked() {
                            self.tab = NavTab::Install;
                            self.show_startup_guide = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(primary_button("Got it", Vec2::new(100.0, 32.0))).clicked() {
                                self.show_startup_guide = false;
                            }
                        });
                    });
                });
            });
    }
}

// ============================================================================
// AMOLED Micro-Components (100% vector-painted, zero missing Unicode glyphs)
// ============================================================================

fn surface_card() -> egui::Frame {
    egui::Frame::new()
        .fill(COL_SURFACE)
        .stroke(Stroke::new(1.0_f32, COL_BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

fn paint_hairline(ui: &mut egui::Ui) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 0.0, COL_BORDER);
}

fn paint_dot(ui: &mut egui::Ui, color: Color32, radius: f32) {
    let size = Vec2::splat(radius * 2.0 + 2.0);
    let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().circle_filled(r.center(), radius, color);
}

fn pill_badge(ui: &mut egui::Ui, label: &str, fg: Color32, bg: Color32, show_dot: bool) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.gamma_multiply(0.5)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if show_dot {
                    paint_dot(ui, fg, 2.8);
                }
                ui.label(RichText::new(label).size(10.0).strong().color(fg));
            });
        });
}

fn status_pill(ui: &mut egui::Ui, label: &str, ok: bool) {
    let (fg, bg) = if ok {
        (COL_SUCCESS, COL_SUCCESS_BG)
    } else {
        (COL_MUTED, COL_ELEVATED)
    };
    pill_badge(ui, label, fg, bg, true);
}

fn render_bundle_download_card(ui: &mut egui::Ui, stats: &BundleDlStats) {
    let accent = if stats.stage == BundleDlStage::Ready {
        COL_SUCCESS
    } else {
        COL_PRIMARY
    };
    let frac = stats.overall_frac.clamp(0.0, 1.0);
    let pct = frac * 100.0;

    egui::Frame::new()
        .fill(COL_ELEVATED)
        .stroke(Stroke::new(1.0_f32, accent.gamma_multiply(0.8)))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Row 1: 3-stage pipeline + percentage
            ui.horizontal(|ui| {
                let stage_idx = match stats.stage {
                    BundleDlStage::Connecting | BundleDlStage::Downloading => 0,
                    BundleDlStage::Verifying => 1,
                    BundleDlStage::Ready => 2,
                };
                for (i, label) in ["1. Download", "2. Verify SHA-256", "3. Ready"]
                    .iter()
                    .enumerate()
                {
                    let (dot_col, txt_col) = if i < stage_idx {
                        (COL_SUCCESS, COL_TEXT)
                    } else if i == stage_idx {
                        (COL_PRIMARY, Color32::WHITE)
                    } else {
                        (COL_DIM, COL_DIM)
                    };
                    paint_dot(ui, dot_col, 3.0);
                    ui.label(RichText::new(*label).size(10.5).strong().color(txt_col));
                    if i < 2 {
                        ui.label(RichText::new("•").size(10.0).color(COL_DIM));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{pct:.1}%"))
                            .size(12.5)
                            .strong()
                            .color(accent),
                    );
                });
            });

            ui.add_space(7.0);

            // Row 2: Custom vector progress bar (22 px tall)
            let bar_w = ui.available_width();
            let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 22.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(bar_rect, CornerRadius::same(7), COL_BLACK);
            let fill_w = (bar_rect.width() * frac).max(if frac > 0.0 { 8.0 } else { 0.0 });
            if fill_w > 0.0 {
                let fill_rect = egui::Rect::from_min_size(
                    bar_rect.min,
                    Vec2::new(fill_w.min(bar_rect.width()), bar_rect.height()),
                );
                ui.painter()
                    .rect_filled(fill_rect, CornerRadius::same(7), accent.gamma_multiply(0.85));
            }
            ui.painter().rect_stroke(
                bar_rect,
                CornerRadius::same(7),
                Stroke::new(1.0_f32, COL_BORDER_STRONG),
                egui::StrokeKind::Inside,
            );
            let bar_label = if stats.parts_total > 1
                && stats.stage == BundleDlStage::Downloading
            {
                format!(
                    "{}  ({}/{})",
                    stats.current_file,
                    (stats.parts_done + 1).min(stats.parts_total),
                    stats.parts_total
                )
            } else {
                stats.detail.clone()
            };
            ui.painter().text(
                bar_rect.center(),
                egui::Align2::CENTER_CENTER,
                bar_label,
                egui::FontId::proportional(11.0),
                Color32::WHITE,
            );

            ui.add_space(7.0);

            // Row 3: Live telemetry (Downloaded / Speed / ETA)
            let size_text = if stats.total_bytes > 0 {
                format!(
                    "{} / {}",
                    format_bytes(stats.downloaded_bytes),
                    format_bytes(stats.total_bytes)
                )
            } else if stats.downloaded_bytes > 0 {
                format_bytes(stats.downloaded_bytes)
            } else {
                "Measuring...".to_string()
            };
            let size_label = match stats.stage {
                BundleDlStage::Verifying => "Verified:",
                _ => "Downloaded:",
            };
            let eta_text = match stats.eta_secs {
                Some(s) => format!("ETA {}", format_eta(s)),
                None if stats.stage == BundleDlStage::Connecting => "Connecting...".to_string(),
                None => "Calculating...".to_string(),
            };

            ui.columns(3, |cols| {
                cols[0].horizontal(|ui| {
                    ui.label(RichText::new(size_label).size(10.5).color(COL_MUTED));
                    ui.label(RichText::new(size_text).size(10.5).strong().color(COL_TEXT));
                });
                cols[1].with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Speed:").size(10.5).color(COL_MUTED));
                        ui.label(
                            RichText::new(format_speed(stats.speed_bps))
                                .size(10.5)
                                .strong()
                                .color(COL_TEXT),
                        );
                    });
                });
                cols[2].with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(eta_text).size(10.5).strong().color(accent));
                });
            });
        });
}

fn health_row(ui: &mut egui::Ui, label: &str, val: &str, val_col: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.5).color(COL_MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(val).size(11.5).strong().color(val_col));
            paint_dot(ui, val_col, 3.0);
        });
    });
}

fn render_stepper(
    ui: &mut egui::Ui,
    current: WizardStep,
    installing: bool,
    mut on_select: impl FnMut(WizardStep),
) {
    let steps = [
        (WizardStep::SelectDistro, "1", "Distro & Source"),
        (WizardStep::Configure, "2", "Storage & Options"),
        (WizardStep::ReviewAndInstall, "3", "Review & Install"),
    ];
    let current_idx = match current {
        WizardStep::SelectDistro => 0,
        WizardStep::Configure => 1,
        WizardStep::ReviewAndInstall => 2,
    };

    surface_card().inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            for (idx, (st, num, title)) in steps.iter().enumerate() {
                let active = idx == current_idx;
                let done = idx < current_idx;
                let (fg, bg, border) = if active {
                    (Color32::WHITE, COL_PRIMARY_BG, COL_PRIMARY)
                } else if done {
                    (COL_SUCCESS, COL_SUCCESS_BG, COL_SUCCESS)
                } else {
                    (COL_MUTED, COL_ELEVATED, COL_BORDER_STRONG)
                };
                let badge = if done { "OK" } else { num };
                let clicked = ui
                    .horizontal(|ui| {
                        let b = egui::Button::new(
                            RichText::new(badge).size(10.5).strong().color(fg),
                        )
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, border))
                        .corner_radius(CornerRadius::same(13))
                        .min_size(Vec2::splat(26.0));
                        let r1 = ui.add(b);
                        let r2 = ui.add(
                            egui::Label::new(
                                RichText::new(*title).size(12.5).strong().color(if active {
                                    Color32::WHITE
                                } else if done {
                                    COL_TEXT
                                } else {
                                    COL_MUTED
                                }),
                            )
                            .sense(egui::Sense::click()),
                        );
                        r1.clicked() || r2.clicked()
                    })
                    .inner;
                if clicked && !installing {
                    on_select(*st);
                }

                if idx < 2 {
                    let line_col = if done { COL_SUCCESS } else { COL_BORDER_STRONG };
                    let (lr, _) =
                        ui.allocate_exact_size(Vec2::new(28.0, 2.0), egui::Sense::hover());
                    ui.painter().line_segment(
                        [Pos2::new(lr.left(), lr.center().y), Pos2::new(lr.right(), lr.center().y)],
                        Stroke::new(1.5_f32, line_col),
                    );
                }
            }
        });
    });
}

fn how_it_works_step(ui: &mut egui::Ui, num: &str, title: &str, desc: &str) {
    egui::Frame::new()
        .fill(COL_ELEVATED)
        .stroke(Stroke::new(1.0_f32, COL_BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(92.0);
            ui.horizontal(|ui| {
                pill_badge(ui, num, COL_PRIMARY, COL_PRIMARY_BG, false);
                ui.label(RichText::new(title).size(13.0).strong().color(Color32::WHITE));
            });
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(desc).size(11.5).color(COL_MUTED)).wrap());
        });
}

fn alert_banner(ui: &mut egui::Ui, fg: Color32, bg: Color32, title: &str, text: &str) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, fg.gamma_multiply(0.75)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (bar_r, _) = ui.allocate_exact_size(Vec2::new(3.0, 26.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_r, 1.5, fg);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(title).size(12.0).strong().color(fg));
                    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(COL_TEXT)).wrap());
                });
            });
        });
}

fn summary_row(ui: &mut egui::Ui, key: &str, val: &str) {
    ui.label(RichText::new(key).size(12.0).color(COL_MUTED));
    ui.add(egui::Label::new(RichText::new(val).size(12.0).strong().color(COL_TEXT)).wrap());
    ui.end_row();
}

fn checklist_line(ui: &mut egui::Ui, col: Color32, text: &str) {
    ui.horizontal(|ui| {
        paint_dot(ui, col, 3.8);
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(COL_TEXT)).wrap());
    });
}

fn free_space_bar(ui: &mut egui::Ui, v: &sysprobe::VolumeInfo) {
    let used = v.used_fraction();
    let col = if used > 0.90 {
        COL_DANGER
    } else if used > 0.75 {
        COL_WARNING
    } else {
        COL_PRIMARY
    };
    ui.add(
        egui::ProgressBar::new(used)
            .desired_height(15.0)
            .fill(col)
            .text(
                RichText::new(format!(
                    "{:.1} GiB free of {:.1} GiB",
                    v.free_gib, v.total_gib
                ))
                .size(10.5)
                .color(Color32::WHITE),
            ),
    );
}

fn primary_button(label: &str, min_size: Vec2) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.5).strong().color(Color32::WHITE))
        .fill(COL_PRIMARY_BG)
        .stroke(Stroke::new(1.0_f32, COL_PRIMARY))
        .corner_radius(CornerRadius::same(8))
        .min_size(min_size)
}

fn success_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.0).strong().color(Color32::WHITE))
        .fill(COL_SUCCESS_BG)
        .stroke(Stroke::new(1.0_f32, COL_SUCCESS))
        .corner_radius(CornerRadius::same(7))
}

fn warning_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.0).strong().color(Color32::WHITE))
        .fill(COL_WARNING_BG)
        .stroke(Stroke::new(1.0_f32, COL_WARNING))
        .corner_radius(CornerRadius::same(7))
}

fn danger_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.0).strong().color(Color32::WHITE))
        .fill(COL_DANGER_BG)
        .stroke(Stroke::new(1.0_f32, COL_DANGER))
        .corner_radius(CornerRadius::same(7))
}

fn ghost_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.0).color(COL_TEXT))
        .fill(COL_ELEVATED)
        .stroke(Stroke::new(1.0_f32, COL_BORDER_STRONG))
        .corner_radius(CornerRadius::same(7))
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = COL_BLACK;
    visuals.panel_fill = COL_BLACK;
    visuals.extreme_bg_color = COL_BLACK;
    visuals.faint_bg_color = COL_SURFACE;
    visuals.override_text_color = Some(COL_TEXT);
    visuals.widgets.noninteractive.bg_fill = COL_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, COL_BORDER);
    visuals.widgets.inactive.bg_fill = COL_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, COL_BORDER_STRONG);
    visuals.widgets.hovered.bg_fill = COL_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, COL_PRIMARY);
    visuals.widgets.active.bg_fill = COL_PRIMARY_BG;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, COL_PRIMARY);
    visuals.selection.bg_fill = COL_PRIMARY_BG;
    visuals.selection.stroke = Stroke::new(1.0_f32, COL_PRIMARY);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    ctx.set_style(style);
}

fn load_png_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Some((buf, info.width, info.height))
}

fn load_png_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let (rgba, w, h) = load_png_rgba(bytes)?;
    let img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    Some(ctx.load_texture(name, img, egui::TextureOptions::LINEAR))
}

fn load_window_icon() -> Option<IconData> {
    let (rgba, width, height) = load_png_rgba(winlux_logo_png_bytes())?;
    Some(IconData {
        rgba,
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    updater::cleanup_old_binary();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1060.0, 700.0])
        .with_min_inner_size([880.0, 580.0])
        .with_title("WinLux - Linux on Windows Launcher");
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "WinLux",
        options,
        Box::new(|cc| Ok(Box::new(WinLuxApp::new(cc)))),
    )
}
