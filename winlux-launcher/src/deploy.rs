use crate::catalog::DistroEntry;
use crate::model::{
    detect_script_interpreter, generate_converter_grub_cfg, generate_grub_cfg,
    generate_iso_grub_cfg, InstallMode, InstallSourceKind, InstalledDistro, IsoProbeInfo,
    WinLuxState,
};
use crate::sysprobe::BundleArtifacts;
#[cfg(windows)]
use anyhow::bail;
use anyhow::{Context, Result};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

#[derive(Debug, Clone)]
pub enum DeployEvent {
    Progress { frac: f32, label: String },
    Log(String),
    Finished(InstalledDistro),
    Failed(String),
}

pub fn build_launch_cmd_script(distro_name: &str, boot_guid: &str) -> String {
    format!(
        "@echo off\r\n\
         setlocal\r\n\
         set \"WINLUX_SELF=%~f0\"\r\n\
         net session >nul 2>&1\r\n\
         if %errorLevel% neq 0 (\r\n\
           powershell -NoProfile -Command \"Start-Process -FilePath $env:WINLUX_SELF -Verb RunAs\"\r\n\
           exit /b\r\n\
         )\r\n\
         echo Rebooting once into {distro_name}...\r\n\
         bcdedit /set {{fwbootmgr}} bootsequence {boot_guid}\r\n\
         if %errorLevel% neq 0 (\r\n\
           echo Failed to schedule one-shot UEFI boot entry.\r\n\
           pause\r\n\
           exit /b 1\r\n\
         )\r\n\
         shutdown /r /t 0\r\n"
    )
}

pub fn extract_zst_to_file(src: &Path, dst: &Path, tx: &Sender<DeployEvent>) -> Result<u64> {
    let total_in = fs::metadata(src)?.len().max(1);
    let in_file = File::open(src).with_context(|| format!("open {}", src.display()))?;
    let mut decoder = zstd::stream::Decoder::new(in_file)?;
    let mut out_file = File::create(dst).with_context(|| format!("create {}", dst.display()))?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut written: u64 = 0;
    let mut last_pct: u32 = 0;
    loop {
        let n = decoder.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out_file.write_all(&buf[..n])?;
        written += n as u64;
        let est = ((written as f64 / (total_in as f64 * 3.0)).min(0.99) * 100.0) as u32;
        if est >= last_pct + 4 {
            last_pct = est;
            let _ = tx.send(DeployEvent::Progress {
                frac: 0.10 + (est as f32 / 100.0) * 0.60,
                label: format!(
                    "Extracting root filesystem ({:.2} GiB)...",
                    written as f64 / (1024.0 * 1024.0 * 1024.0)
                ),
            });
        }
    }
    out_file.flush()?;
    Ok(written)
}

#[cfg(windows)]
fn extract_zst_to_raw_partition(
    src: &Path,
    disk_num: u32,
    part_offset: u64,
    part_size: u64,
    tx: &Sender<DeployEvent>,
) -> Result<u64> {
    use std::io::Seek;
    const SECTOR: usize = 4096;
    const CHUNK: usize = 4 * 1024 * 1024;

    let total_in = fs::metadata(src)?.len().max(1);
    let in_file = File::open(src).with_context(|| format!("open {}", src.display()))?;
    let mut decoder = zstd::stream::Decoder::new(in_file)?;
    let dev_path = format!(r"\\.\PhysicalDrive{disk_num}");
    let mut dev = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&dev_path)
        .with_context(|| format!("open raw disk {dev_path}"))?;
    dev.seek(io::SeekFrom::Start(part_offset))
        .context("seek to Linux partition offset")?;

    let mut read_buf = vec![0u8; 512 * 1024];
    let mut write_buf = Vec::with_capacity(CHUNK);
    let mut written: u64 = 0;
    let mut last_pct: u32 = 0;
    loop {
        let n = decoder.read(&mut read_buf)?;
        if n == 0 {
            break;
        }
        write_buf.extend_from_slice(&read_buf[..n]);
        while write_buf.len() >= CHUNK {
            if written + CHUNK as u64 > part_size {
                bail!("Root filesystem image exceeds target partition size ({part_size} bytes)");
            }
            dev.write_all(&write_buf[..CHUNK])?;
            written += CHUNK as u64;
            write_buf.drain(..CHUNK);
            let est = ((written as f64 / (total_in as f64 * 3.0)).min(0.99) * 100.0) as u32;
            if est >= last_pct + 4 {
                last_pct = est;
                let _ = tx.send(DeployEvent::Progress {
                    frac: 0.16 + (est as f32 / 100.0) * 0.58,
                    label: format!(
                        "Writing root filesystem to Disk {disk_num} ({:.2} GiB)...",
                        written as f64 / (1024.0 * 1024.0 * 1024.0)
                    ),
                });
            }
        }
    }
    if !write_buf.is_empty() {
        let padded_len = write_buf.len().div_ceil(SECTOR) * SECTOR;
        if written + padded_len as u64 > part_size {
            bail!("Root filesystem image exceeds target partition size ({part_size} bytes)");
        }
        write_buf.resize(padded_len, 0);
        dev.write_all(&write_buf)?;
        written += padded_len as u64;
    }
    dev.flush()?;
    Ok(written)
}

fn copy_file_with_progress(src: &Path, dst: &Path, tx: &Sender<DeployEvent>) -> Result<u64> {
    let total = fs::metadata(src)?.len().max(1);
    let mut in_file = File::open(src).with_context(|| format!("open {}", src.display()))?;
    let mut out_file = File::create(dst).with_context(|| format!("create {}", dst.display()))?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut copied: u64 = 0;
    let mut last_pct: u32 = 0;
    loop {
        let n = in_file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out_file.write_all(&buf[..n])?;
        copied += n as u64;
        let pct = ((copied as f64 / total as f64).min(1.0) * 100.0) as u32;
        if pct >= last_pct + 2 || copied == total {
            last_pct = pct;
            let _ = tx.send(DeployEvent::Progress {
                frac: 0.14 + (pct as f32 / 100.0) * 0.58,
                label: format!(
                    "Copying ISO image ({:.2} / {:.2} GiB — {}%)...",
                    copied as f64 / (1024.0 * 1024.0 * 1024.0),
                    total as f64 / (1024.0 * 1024.0 * 1024.0),
                    pct
                ),
            });
        }
    }
    out_file.flush()?;
    Ok(copied)
}

fn stage_post_install_script(
    src_path: &Path,
    dst_base_dir: &Path,
    tx: &Sender<DeployEvent>,
) -> Result<String> {
    if !src_path.is_file() {
        anyhow::bail!("Post-install script not found: {}", src_path.display());
    }
    let src_str = src_path.to_string_lossy();
    let interp = detect_script_interpreter(&src_str)
        .context("Unsupported post-install script extension (use .sh, .bash, .py, .pl, .zsh)")?;
    let filename = src_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .context("Post-install script has no filename")?;

    let raw = fs::read(src_path).with_context(|| format!("read {}", src_path.display()))?;
    let normalized: Vec<u8> = raw.into_iter().filter(|&b| b != b'\r').collect();

    let stage_dir = dst_base_dir.join("post-install");
    fs::create_dir_all(&stage_dir)
        .with_context(|| format!("create {}", stage_dir.display()))?;
    let dst = stage_dir.join(&filename);
    fs::write(&dst, &normalized).with_context(|| format!("write {}", dst.display()))?;

    let readme = format!(
        "WinLux Post-Install Script\n\
         ==========================\n\
         Script      : {filename}\n\
         Interpreter : {interp}\n\
         Line Endings: Normalized to Unix LF (\\n)\n\
         \n\
         To run manually inside Linux:\n\
           chmod +x {filename}\n\
           {interp} ./{filename}\n"
    );
    fs::write(stage_dir.join("README.txt"), readme)?;

    let _ = tx.send(DeployEvent::Log(format!(
        "Staged post-install script (LF-normalized): {}",
        dst.display()
    )));
    Ok(filename)
}

pub fn deploy_distro(
    state: WinLuxState,
    entry: DistroEntry,
    artifacts: BundleArtifacts,
    tx: Sender<DeployEvent>,
) {
    if let Err(err) = deploy_inner(&state, &entry, &artifacts, &tx) {
        let _ = tx.send(DeployEvent::Log(format!("ERROR: {err:#}")));
        let _ = tx.send(DeployEvent::Failed(format!("{err:#}")));
    }
}

pub fn deploy_iso_persistent(
    state: WinLuxState,
    entry: DistroEntry,
    tx: Sender<DeployEvent>,
) {
    if let Err(err) = deploy_iso_persistent_inner(&state, &entry, &tx) {
        let _ = tx.send(DeployEvent::Log(format!("ERROR: {err:#}")));
        let _ = tx.send(DeployEvent::Failed(format!("{err:#}")));
    }
}

fn deploy_iso_persistent_inner(
    state: &WinLuxState,
    entry: &DistroEntry,
    tx: &Sender<DeployEvent>,
) -> Result<()> {
    let src_iso = PathBuf::from(state.iso_source_path.trim());
    if !src_iso.is_file() {
        anyhow::bail!("Official ISO file not found: {}", src_iso.display());
    }
    if state.mode != InstallMode::LoopNtfs {
        anyhow::bail!(
            "Persistent Install from .iso runs in Loop Image mode (no repartitioning)."
        );
    }

    let _ = tx.send(DeployEvent::Progress {
        frac: 0.04,
        label: "Preparing persistent installation directory...".to_string(),
    });
    let install_dir = PathBuf::from(&state.install_folder);
    let conv_dst_dir = install_dir.join("converter");
    fs::create_dir_all(&conv_dst_dir)
        .with_context(|| format!("create {}", conv_dst_dir.display()))?;
    let _ = tx.send(DeployEvent::Log(format!(
        "Install dir: {}",
        install_dir.display()
    )));

    // 1. Save distro icon for Desktop shortcut
    let ico_dst = install_dir.join(format!("{}.ico", state.distro_id));
    fs::write(&ico_dst, entry.icon_ico_bytes())?;

    // 2. Ensure distro-neutral WinLux ISO Converter (~50 MB) is cached & verified
    #[cfg(windows)]
    let conv_cache_dir = {
        let tx_dl = tx.clone();
        let _ = tx.send(DeployEvent::Log(
            "Checking cached WinLux Universal ISO Converter (distro-neutral Alpine image)..."
                .to_string(),
        ));
        crate::bundle_dl::ensure_converter_cached_sync(move |f, msg| {
            let _ = tx_dl.send(DeployEvent::Progress {
                frac: 0.05 + f * 0.25,
                label: msg,
            });
        })?
    };

    #[cfg(windows)]
    {
        let _ = tx.send(DeployEvent::Progress {
            frac: 0.32,
            label: "Staging converter kernel & initramfs into install folder...".to_string(),
        });
        for fname in ["vmlinuz-converter", "initramfs-converter.img"] {
            let src = conv_cache_dir.join(fname);
            let dst = conv_dst_dir.join(fname);
            fs::copy(&src, &dst)
                .with_context(|| format!("copy {} -> {}", src.display(), dst.display()))?;
        }
        let _ = tx.send(DeployEvent::Log(format!(
            "Staged WinLux Converter in {}",
            conv_dst_dir.display()
        )));
    }

    // 3. Stage optional post-install script (LF-normalized)
    let mut staged_script_name: Option<String> = None;
    let raw_script = state.post_install_script_path.trim();
    if !raw_script.is_empty() {
        staged_script_name = Some(stage_post_install_script(
            Path::new(raw_script),
            &install_dir,
            tx,
        )?);
    }

    // 4. Copy ISO (or use in-place)
    let dst_iso_path = PathBuf::from(state.iso_windows_path());
    if state.iso_copy_to_install_dir && src_iso != dst_iso_path {
        let _ = tx.send(DeployEvent::Progress {
            frac: 0.36,
            label: format!("Copying official ISO into {}...", install_dir.display()),
        });
        let _ = tx.send(DeployEvent::Log(format!(
            "Copying ISO: {} -> {}",
            src_iso.display(),
            dst_iso_path.display()
        )));
        copy_file_with_progress(&src_iso, &dst_iso_path, tx)?;
    } else {
        let _ = tx.send(DeployEvent::Log(format!(
            "Using official ISO in-place: {}",
            src_iso.display()
        )));
    }

    // 5. Pre-allocate sparse target persistent loop image (<id>.img)
    let loop_path = PathBuf::from(state.loop_image_windows_path());
    let _ = tx.send(DeployEvent::Progress {
        frac: 0.72,
        label: format!(
            "Pre-allocating {} GiB persistent {} disk image...",
            state.size_gib, state.root_fs
        ),
    });
    let img_file = File::create(&loop_path)
        .with_context(|| format!("create persistent disk image {}", loop_path.display()))?;
    img_file
        .set_len(state.size_gib * 1024 * 1024 * 1024)
        .with_context(|| format!("set size {} GiB on {}", state.size_gib, loop_path.display()))?;
    drop(img_file);
    let _ = tx.send(DeployEvent::Log(format!(
        "Pre-allocated {} GiB loop image: {}",
        state.size_gib,
        loop_path.display()
    )));

    // 6. Write convert.json (password is scrubbed automatically during first-boot conversion)
    let conv_cfg = state.to_convert_config();
    fs::write(
        install_dir.join("convert.json"),
        serde_json::to_string_pretty(&conv_cfg)?,
    )?;

    // 7. Write Stage-1 GRUB config (loads converter from NTFS, keeping ESP tiny!)
    let efi_dir_name = state.efi_dir_name();
    let grub_cfg = generate_converter_grub_cfg(state);
    fs::write(install_dir.join("grub.cfg"), &grub_cfg)?;

    let launcher_cmd = install_dir.join(format!("Launch {}.cmd", state.distro_name));

    #[cfg(windows)]
    let (boot_guid, desktop_shortcut) = {
        let grub_efi = conv_cache_dir.join("winlux-grubx64.efi");
        let _ = tx.send(DeployEvent::Progress {
            frac: 0.84,
            label: if state.secure_boot {
                "Installing UEFI Secure Boot Shim + signed GRUB & registering boot entry..."
                    .to_string()
            } else {
                "Installing UEFI GRUB bootloader & registering one-shot boot entry...".to_string()
            },
        });
        let guid = if state.secure_boot {
            install_iso_secure_boot_efi_and_bcd(
                state,
                &conv_cache_dir,
                &grub_cfg,
                &efi_dir_name,
                tx,
            )?
        } else {
            install_iso_efi_and_bcd(state, &grub_efi, &grub_cfg, &efi_dir_name, tx)?
        };
        fs::write(install_dir.join("boot-guid.txt"), &guid)?;
        fs::write(
            &launcher_cmd,
            build_launch_cmd_script(&state.distro_name, &guid),
        )?;
        let sc = if state.add_desktop_icon {
            let created =
                create_windows_desktop_shortcut(&state.distro_name, &launcher_cmd, &ico_dst)
                    .context("create Desktop shortcut")?;
            let _ = tx.send(DeployEvent::Log(format!(
                "Created Windows Desktop shortcut: {created}"
            )));
            Some(created)
        } else {
            None
        };
        (Some(guid), sc)
    };

    #[cfg(not(windows))]
    let (boot_guid, desktop_shortcut): (Option<String>, Option<String>) = {
        fs::write(
            &launcher_cmd,
            build_launch_cmd_script(&state.distro_name, "{PREVIEW-GUID-0000}"),
        )?;
        (None, None)
    };

    let meta = InstalledDistro {
        distro_id: state.distro_id.clone(),
        distro_name: state.distro_name.clone(),
        source_kind: InstallSourceKind::IsoPersistent,
        iso_path: Some(dst_iso_path.to_string_lossy().to_string()),
        mode: state.mode,
        dedicated_disk_number: None,
        drive_letter: state.target_drive.clone(),
        install_dir: state.install_folder.clone(),
        loop_image_path: Some(loop_path.to_string_lossy().to_string()),
        size_gib: state.size_gib,
        root_fs: state.root_fs.clone(),
        efi_dir: format!("\\EFI\\{efi_dir_name}"),
        boot_guid,
        icon_path: ico_dst.to_string_lossy().to_string(),
        launcher_cmd: launcher_cmd.to_string_lossy().to_string(),
        desktop_shortcut,
        post_install_script: staged_script_name,
        secure_boot: state.secure_boot,
        installed_at: format_timestamp(),
    };
    fs::write(
        install_dir.join("winlux-meta.json"),
        serde_json::to_string_pretty(&meta)?,
    )?;
    crate::sysprobe::register_install_dir(&install_dir);

    let _ = tx.send(DeployEvent::Progress {
        frac: 1.0,
        label: format!(
            "{} staged! Double-click Launch {} on Desktop — first boot converts your ISO (~60-90s) and reboots into your persistent OS.",
            state.distro_name, state.distro_name
        ),
    });
    let _ = tx.send(DeployEvent::Finished(meta));
    Ok(())
}

pub fn deploy_iso_distro(
    state: WinLuxState,
    entry: DistroEntry,
    iso_info: IsoProbeInfo,
    tx: Sender<DeployEvent>,
) {
    if let Err(err) = deploy_iso_inner(&state, &entry, &iso_info, &tx) {
        let _ = tx.send(DeployEvent::Log(format!("ERROR: {err:#}")));
        let _ = tx.send(DeployEvent::Failed(format!("{err:#}")));
    }
}

fn deploy_iso_inner(
    state: &WinLuxState,
    entry: &DistroEntry,
    iso_info: &IsoProbeInfo,
    tx: &Sender<DeployEvent>,
) -> Result<()> {
    let src_iso = PathBuf::from(state.iso_source_path.trim());
    if !src_iso.is_file() {
        anyhow::bail!("ISO file not found: {}", src_iso.display());
    }

    let _ = tx.send(DeployEvent::Progress {
        frac: 0.05,
        label: "Preparing installation directory...".to_string(),
    });
    let install_dir = PathBuf::from(&state.install_folder);
    fs::create_dir_all(&install_dir)
        .with_context(|| format!("create {}", install_dir.display()))?;
    let _ = tx.send(DeployEvent::Log(format!(
        "Metadata dir: {}",
        install_dir.display()
    )));

    // 1. Save distro icon for Desktop shortcut
    let ico_dst = install_dir.join(format!("{}.ico", state.distro_id));
    fs::write(&ico_dst, entry.icon_ico_bytes())?;
    let _ = tx.send(DeployEvent::Log(format!(
        "Saved distro icon: {}",
        ico_dst.display()
    )));

    // 2. Write install.json
    let cfg_json = serde_json::to_string_pretty(&state.to_install_config())?;
    fs::write(install_dir.join("install.json"), cfg_json)?;

    // 2b. Stage optional post-install script (LF-normalized)
    let mut staged_script_name: Option<String> = None;
    let raw_script = state.post_install_script_path.trim();
    if !raw_script.is_empty() {
        staged_script_name = Some(stage_post_install_script(
            Path::new(raw_script),
            &install_dir,
            tx,
        )?);
    }

    let efi_dir_name = state.efi_dir_name();
    let launcher_cmd = install_dir.join(format!("Launch {}.cmd", state.distro_name));

    let (drive_letter, iso_path_final, size_gib, boot_guid, desktop_shortcut, dedicated_disk_num) =
        if state.mode == InstallMode::DedicatedDrive {
            let disk_num = state
                .selected_disk_number
                .context("No non-Windows physical disk selected.")?;
            #[cfg(windows)]
            {
                verify_disk_is_non_system_windows(disk_num)?;
                let _ = tx.send(DeployEvent::Progress {
                    frac: 0.10,
                    label: format!("Partitioning Disk {disk_num} as GPT (EFI + NTFS Data)..."),
                });
                let (efi_letter, data_letter) =
                    partition_disk_for_iso_windows(disk_num, tx)?;

                let data_dir = PathBuf::from(format!("{data_letter}:\\WinLux\\{}", state.distro_id));
                fs::create_dir_all(&data_dir)?;
                if !raw_script.is_empty() {
                    let _ = stage_post_install_script(Path::new(raw_script), &data_dir, tx)?;
                }
                let dst_iso = data_dir.join(format!("{}.iso", state.distro_id));
                let _ = tx.send(DeployEvent::Log(format!(
                    "Copying ISO to dedicated Disk {disk_num}: {}",
                    dst_iso.display()
                )));
                let iso_bytes = copy_file_with_progress(&src_iso, &dst_iso, tx)?;
                let size_gib =
                    ((iso_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u64).max(1);

                let data_uuid = crate::sysprobe::query_volume_uuid(&data_letter, "NTFS")
                    .context("read NTFS volume UUID on dedicated data partition")?;
                let mut grub_state = state.clone();
                grub_state.host_uuid = Some(data_uuid);
                grub_state.target_drive = data_letter.clone();
                grub_state.iso_copy_to_install_dir = true;
                grub_state.install_folder = data_dir.to_string_lossy().to_string();

                let _ = tx.send(DeployEvent::Progress {
                    frac: 0.78,
                    label: "Generating UEFI GRUB ISO configuration...".to_string(),
                });
                let grub_cfg = generate_iso_grub_cfg(&grub_state, iso_info);
                fs::write(install_dir.join("grub.cfg"), &grub_cfg)?;

                let grub_efi_path = resolve_iso_grub_efi(&src_iso, iso_info, &install_dir, tx)?;
                // Write standalone bootable EFI to the dedicated disk's own ESP
                populate_dedicated_esp_iso(
                    disk_num,
                    &efi_letter,
                    &grub_efi_path,
                    &grub_cfg,
                    &efi_dir_name,
                    tx,
                )?;
                // Also register on Windows ESP + BCD (/addlast) so Desktop shortcut reboots straight into it
                let guid =
                    install_iso_efi_and_bcd(state, &grub_efi_path, &grub_cfg, &efi_dir_name, tx)?;
                fs::write(install_dir.join("boot-guid.txt"), &guid)?;
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, &guid),
                )?;
                let sc = if state.add_desktop_icon {
                    let created =
                        create_windows_desktop_shortcut(&state.distro_name, &launcher_cmd, &ico_dst)
                            .context("create Desktop shortcut")?;
                    let _ = tx.send(DeployEvent::Log(format!(
                        "Created Windows Desktop shortcut: {created}"
                    )));
                    Some(created)
                } else {
                    None
                };
                (
                    data_letter,
                    dst_iso.to_string_lossy().to_string(),
                    size_gib,
                    Some(guid),
                    sc,
                    Some(disk_num),
                )
            }
            #[cfg(not(windows))]
            {
                let iso_bytes = fs::metadata(&src_iso)?.len();
                let size_gib =
                    ((iso_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u64).max(1);
                let grub_cfg = generate_iso_grub_cfg(state, iso_info);
                fs::write(install_dir.join("grub.cfg"), &grub_cfg)?;
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, "{PREVIEW-GUID-0000}"),
                )?;
                let _ = tx.send(DeployEvent::Log(format!(
                    "Preview (non-Windows): would partition Disk {disk_num} as GPT (512 MiB FAT32 EFI + NTFS Data), copy ISO, and register boot entry."
                )));
                (
                    state.target_drive.clone(),
                    src_iso.to_string_lossy().to_string(),
                    size_gib,
                    None,
                    None,
                    Some(disk_num),
                )
            }
        } else {
            let dst_iso_path = PathBuf::from(state.iso_windows_path());
            let iso_bytes = if state.iso_copy_to_install_dir {
                if src_iso != dst_iso_path {
                    let _ = tx.send(DeployEvent::Log(format!(
                        "Copying ISO: {} -> {}",
                        src_iso.display(),
                        dst_iso_path.display()
                    )));
                    copy_file_with_progress(&src_iso, &dst_iso_path, tx)?
                } else {
                    fs::metadata(&src_iso)?.len()
                }
            } else {
                let _ = tx.send(DeployEvent::Log(format!(
                    "Using ISO in-place: {}",
                    src_iso.display()
                )));
                fs::metadata(&src_iso)?.len()
            };
            let iso_gib_on_disk = if state.iso_copy_to_install_dir {
                ((iso_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u64).max(1)
            } else {
                0
            };
            let size_gib = if state.iso_allocate_storage {
                let storage_gib = state.size_gib.saturating_sub(iso_gib_on_disk);
                if storage_gib > 0 {
                    let storage_path =
                        install_dir.join(format!("{}-storage.img", state.distro_id));
                    let _ = tx.send(DeployEvent::Progress {
                        frac: 0.74,
                        label: format!(
                            "Allocating {} GiB persistent storage container...",
                            storage_gib
                        ),
                    });
                    let storage_file = File::create(&storage_path).with_context(|| {
                        format!("create storage image {}", storage_path.display())
                    })?;
                    storage_file
                        .set_len(storage_gib * 1024 * 1024 * 1024)
                        .with_context(|| {
                            format!("allocate {} GiB storage image", storage_gib)
                        })?;
                    drop(storage_file);
                    let storage_readme = format!(
                        "WinLux Persistent Storage Container\n\
                         ===================================\n\
                         File : {id}-storage.img\n\
                         Size : {storage_gib} GiB (sparse-allocated on NTFS)\n\
                         \n\
                         Inside Linux, format and mount this container once:\n\
                           sudo mkfs.ext4 /path/to/{id}-storage.img\n\
                           sudo mkdir -p /mnt/winlux-storage\n\
                           sudo mount -o loop /path/to/{id}-storage.img /mnt/winlux-storage\n",
                        id = state.distro_id,
                        storage_gib = storage_gib
                    );
                    fs::write(install_dir.join("storage-README.txt"), storage_readme)?;
                    let _ = tx.send(DeployEvent::Log(format!(
                        "Allocated {} GiB sparse storage container: {}",
                        storage_gib,
                        storage_path.display()
                    )));
                }
                state.size_gib
            } else {
                ((iso_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u64).max(1)
            };

            let _ = tx.send(DeployEvent::Progress {
                frac: 0.78,
                label: "Generating UEFI GRUB ISO configuration...".to_string(),
            });
            let grub_cfg = generate_iso_grub_cfg(state, iso_info);
            fs::write(install_dir.join("grub.cfg"), &grub_cfg)?;

            #[cfg(windows)]
            let (boot_guid, desktop_shortcut) = {
                let grub_efi_path = resolve_iso_grub_efi(&src_iso, iso_info, &install_dir, tx)?;
                let guid =
                    install_iso_efi_and_bcd(state, &grub_efi_path, &grub_cfg, &efi_dir_name, tx)?;
                fs::write(install_dir.join("boot-guid.txt"), &guid)?;
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, &guid),
                )?;
                let sc = if state.add_desktop_icon {
                    let created =
                        create_windows_desktop_shortcut(&state.distro_name, &launcher_cmd, &ico_dst)
                            .context("create Desktop shortcut")?;
                    let _ = tx.send(DeployEvent::Log(format!(
                        "Created Windows Desktop shortcut: {created}"
                    )));
                    Some(created)
                } else {
                    None
                };
                (Some(guid), sc)
            };

            #[cfg(not(windows))]
            let (boot_guid, desktop_shortcut): (Option<String>, Option<String>) = {
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, "{PREVIEW-GUID-0000}"),
                )?;
                let _ = tx.send(DeployEvent::Log(
                    "Preview (non-Windows): skipped ESP mount, bcdedit, and Desktop .lnk creation."
                        .to_string(),
                ));
                (None, None)
            };

            (
                state.target_drive.clone(),
                dst_iso_path.to_string_lossy().to_string(),
                size_gib,
                boot_guid,
                desktop_shortcut,
                None,
            )
        };

    let meta = InstalledDistro {
        distro_id: state.distro_id.clone(),
        distro_name: state.distro_name.clone(),
        source_kind: InstallSourceKind::Iso,
        iso_path: Some(iso_path_final),
        mode: state.mode,
        dedicated_disk_number: dedicated_disk_num,
        drive_letter,
        install_dir: state.install_folder.clone(),
        loop_image_path: None,
        size_gib,
        root_fs: "iso9660".to_string(),
        efi_dir: format!("\\EFI\\{efi_dir_name}"),
        boot_guid,
        icon_path: ico_dst.to_string_lossy().to_string(),
        launcher_cmd: launcher_cmd.to_string_lossy().to_string(),
        desktop_shortcut,
        post_install_script: staged_script_name,
        secure_boot: false,
        installed_at: format_timestamp(),
    };
    fs::write(
        install_dir.join("winlux-meta.json"),
        serde_json::to_string_pretty(&meta)?,
    )?;
    crate::sysprobe::register_install_dir(&install_dir);

    let _ = tx.send(DeployEvent::Progress {
        frac: 1.0,
        label: format!("{} ISO configured and ready!", state.distro_name),
    });
    let _ = tx.send(DeployEvent::Finished(meta));
    Ok(())
}

fn deploy_inner(
    state: &WinLuxState,
    entry: &DistroEntry,
    artifacts: &BundleArtifacts,
    tx: &Sender<DeployEvent>,
) -> Result<()> {
    let manifest = artifacts
        .manifest_info
        .as_ref()
        .context("Bundle manifest (winlux-manifest.json) missing")?;
    let rootfs_zst = artifacts
        .rootfs_zst
        .as_ref()
        .context("Bundle rootfs.img.zst missing")?;
    let grub_efi = artifacts
        .grub_efi
        .as_ref()
        .context("Bundle winlux-grubx64.efi missing")?;

    let _ = tx.send(DeployEvent::Progress {
        frac: 0.05,
        label: "Preparing installation directory...".to_string(),
    });
    let install_dir = PathBuf::from(&state.install_folder);
    fs::create_dir_all(&install_dir)
        .with_context(|| format!("create {}", install_dir.display()))?;
    let _ = tx.send(DeployEvent::Log(format!(
        "Install dir: {}",
        install_dir.display()
    )));

    // 1. Copy distro icon for Desktop shortcut
    let ico_dst = install_dir.join(format!("{}.ico", state.distro_id));
    if let Some(bundle_ico) = &artifacts.icon_ico {
        fs::copy(bundle_ico, &ico_dst)?;
    } else {
        fs::write(&ico_dst, entry.icon_ico_bytes())?;
    }
    let _ = tx.send(DeployEvent::Log(format!(
        "Saved distro icon: {}",
        ico_dst.display()
    )));

    // 2. Write install.json
    let cfg_json = serde_json::to_string_pretty(&state.to_install_config())?;
    fs::write(install_dir.join("install.json"), cfg_json)?;

    // 2b. Stage optional post-install script (LF-normalized)
    let mut staged_script_name: Option<String> = None;
    let raw_script = state.post_install_script_path.trim();
    if !raw_script.is_empty() {
        staged_script_name = Some(stage_post_install_script(
            Path::new(raw_script),
            &install_dir,
            tx,
        )?);
    }

    let efi_dir_name = state.efi_dir_name();
    let launcher_cmd = install_dir.join(format!("Launch {}.cmd", state.distro_name));
    let grub_cfg = generate_grub_cfg(state, manifest);
    fs::write(install_dir.join("grub.cfg"), &grub_cfg)?;

    let (loop_path_opt, dedicated_disk_num, boot_guid, desktop_shortcut) =
        if state.mode == InstallMode::DedicatedDrive {
            let disk_num = state
                .selected_disk_number
                .context("No non-Windows physical disk selected.")?;
            #[cfg(windows)]
            {
                verify_disk_is_non_system_windows(disk_num)?;
                let _ = tx.send(DeployEvent::Progress {
                    frac: 0.10,
                    label: format!("Partitioning Disk {disk_num} as GPT (EFI + Linux Root)..."),
                });
                let (efi_letter, part2_offset, part2_size) =
                    partition_disk_for_bundle_windows(disk_num, tx)?;
                if part2_size < manifest.uncompressed_bytes {
                    bail!(
                        "Linux partition on Disk {disk_num} ({part2_size} B) is smaller than bundle image ({} B)",
                        manifest.uncompressed_bytes
                    );
                }
                let written = extract_zst_to_raw_partition(
                    rootfs_zst,
                    disk_num,
                    part2_offset,
                    part2_size,
                    tx,
                )?;
                let _ = tx.send(DeployEvent::Log(format!(
                    "Wrote {:.2} GiB root filesystem to Disk {disk_num} partition 2.",
                    written as f64 / (1024.0 * 1024.0 * 1024.0)
                )));

                let _ = tx.send(DeployEvent::Progress {
                    frac: 0.80,
                    label: "Installing UEFI bootloader...".to_string(),
                });
                populate_dedicated_esp_bundle(
                    disk_num,
                    &efi_letter,
                    state,
                    grub_efi,
                    artifacts,
                    &grub_cfg,
                    &efi_dir_name,
                    tx,
                )?;
                let guid =
                    install_efi_and_bcd(state, grub_efi, artifacts, &grub_cfg, &efi_dir_name, tx)?;
                fs::write(install_dir.join("boot-guid.txt"), &guid)?;
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, &guid),
                )?;
                let sc = if state.add_desktop_icon {
                    let created =
                        create_windows_desktop_shortcut(&state.distro_name, &launcher_cmd, &ico_dst)
                            .context("create Desktop shortcut")?;
                    let _ = tx.send(DeployEvent::Log(format!(
                        "Created Windows Desktop shortcut: {created}"
                    )));
                    Some(created)
                } else {
                    None
                };
                (None, Some(disk_num), Some(guid), sc)
            }
            #[cfg(not(windows))]
            {
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, "{PREVIEW-GUID-0000}"),
                )?;
                let _ = tx.send(DeployEvent::Log(format!(
                    "Preview (non-Windows): would partition Disk {disk_num} as GPT (512 MiB FAT32 EFI + Linux root), stream rootfs.img.zst, and register boot entry."
                )));
                (None, Some(disk_num), None, None)
            }
        } else {
            // LoopNtfs mode (any Fixed or Removable drive)
            let img_path = PathBuf::from(state.loop_image_windows_path());
            let extracted = extract_zst_to_file(rootfs_zst, &img_path, tx)?;
            let target_bytes = state.size_gib * 1024 * 1024 * 1024;
            if target_bytes > extracted {
                let f = fs::OpenOptions::new().write(true).open(&img_path)?;
                f.set_len(target_bytes)?;
                let _ = tx.send(DeployEvent::Log(format!(
                    "Expanded {} to {} GiB",
                    img_path.display(),
                    state.size_gib
                )));
            }

            let _ = tx.send(DeployEvent::Progress {
                frac: 0.78,
                label: "Generating UEFI GRUB configuration...".to_string(),
            });

            #[cfg(windows)]
            let (boot_guid, desktop_shortcut) = {
                let guid =
                    install_efi_and_bcd(state, grub_efi, artifacts, &grub_cfg, &efi_dir_name, tx)?;
                fs::write(install_dir.join("boot-guid.txt"), &guid)?;
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, &guid),
                )?;
                let sc = if state.add_desktop_icon {
                    let created =
                        create_windows_desktop_shortcut(&state.distro_name, &launcher_cmd, &ico_dst)
                            .context("create Desktop shortcut")?;
                    let _ = tx.send(DeployEvent::Log(format!(
                        "Created Windows Desktop shortcut: {created}"
                    )));
                    Some(created)
                } else {
                    None
                };
                (Some(guid), sc)
            };

            #[cfg(not(windows))]
            let (boot_guid, desktop_shortcut): (Option<String>, Option<String>) = {
                fs::write(
                    &launcher_cmd,
                    build_launch_cmd_script(&state.distro_name, "{PREVIEW-GUID-0000}"),
                )?;
                let _ = tx.send(DeployEvent::Log(
                    "Preview (non-Windows): skipped ESP mount, bcdedit, and Desktop .lnk creation."
                        .to_string(),
                ));
                (None, None)
            };

            (
                Some(img_path.to_string_lossy().to_string()),
                None,
                boot_guid,
                desktop_shortcut,
            )
        };

    let meta = InstalledDistro {
        distro_id: state.distro_id.clone(),
        distro_name: state.distro_name.clone(),
        source_kind: InstallSourceKind::Bundle,
        iso_path: None,
        mode: state.mode,
        dedicated_disk_number: dedicated_disk_num,
        drive_letter: state.target_drive.clone(),
        install_dir: state.install_folder.clone(),
        loop_image_path: loop_path_opt,
        size_gib: state.size_gib,
        root_fs: state.root_fs.clone(),
        efi_dir: format!("\\EFI\\{efi_dir_name}"),
        boot_guid,
        icon_path: ico_dst.to_string_lossy().to_string(),
        launcher_cmd: launcher_cmd.to_string_lossy().to_string(),
        desktop_shortcut,
        post_install_script: staged_script_name,
        secure_boot: state.secure_boot,
        installed_at: format_timestamp(),
    };
    fs::write(
        install_dir.join("winlux-meta.json"),
        serde_json::to_string_pretty(&meta)?,
    )?;
    crate::sysprobe::register_install_dir(&install_dir);

    let _ = tx.send(DeployEvent::Progress {
        frac: 1.0,
        label: format!("{} installed!", state.distro_name),
    });
    let _ = tx.send(DeployEvent::Finished(meta));
    Ok(())
}

fn format_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{secs}")
}

#[cfg(windows)]
fn verify_disk_is_non_system_windows(disk_num: u32) -> Result<()> {
    let script = format!(
        "$d = Get-Disk -Number {disk_num} -ErrorAction Stop\n\
         $sysDrv = ($env:SystemDrive).TrimEnd(':')\n\
         $parts = Get-Partition -DiskNumber {disk_num} -ErrorAction SilentlyContinue\n\
         $hasOsDrive = $false\n\
         $hasSysPart = $false\n\
         $hasWinKernel = $false\n\
         foreach ($p in $parts) {{\n\
           if ($p.IsSystem -or $p.IsBoot -or $p.Type -eq 'System' -or $p.Type -eq 'Recovery') {{ $hasSysPart = $true }}\n\
           if ($p.DriveLetter) {{\n\
             $dl = ([string]$p.DriveLetter).TrimEnd(':')\n\
             if ($dl -ieq $sysDrv) {{ $hasOsDrive = $true }}\n\
             if (Test-Path ($dl + ':\\Windows\\System32\\ntoskrnl.exe')) {{ $hasWinKernel = $true }}\n\
           }}\n\
         }}\n\
         [PSCustomObject]@{{\n\
           isSystem = [bool]$d.IsSystem\n\
           isBoot = [bool]$d.IsBoot\n\
           isReadOnly = [bool]$d.IsReadOnly\n\
           isOsDrive = $hasOsDrive\n\
           hasSysPart = $hasSysPart\n\
           hasWinKernel = $hasWinKernel\n\
         }} | ConvertTo-Json -Compress"
    );
    let out = run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script],
    )?;
    let val: serde_json::Value = serde_json::from_str(&out).context("parse disk safety check")?;
    if val["isSystem"].as_bool().unwrap_or(true)
        || val["isBoot"].as_bool().unwrap_or(true)
        || val["isOsDrive"].as_bool().unwrap_or(true)
        || val["hasSysPart"].as_bool().unwrap_or(true)
        || val["hasWinKernel"].as_bool().unwrap_or(true)
    {
        bail!(
            "Refusing to wipe Disk {disk_num}: it contains a Windows OS, EFI system, boot, or recovery partition."
        );
    }
    if val["isReadOnly"].as_bool().unwrap_or(false) {
        bail!("Refusing to wipe Disk {disk_num}: disk is marked read-only.");
    }
    Ok(())
}

#[cfg(windows)]
fn partition_disk_for_iso_windows(disk_num: u32, tx: &Sender<DeployEvent>) -> Result<(String, String)> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         Clear-Disk -Number {disk_num} -RemoveData -RemoveOEM -Confirm:$false -ErrorAction SilentlyContinue\n\
         Initialize-Disk -Number {disk_num} -PartitionStyle GPT\n\
         $efi = New-Partition -DiskNumber {disk_num} -Size 512MB -GptType '{{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}}' -AssignDriveLetter\n\
         Format-Volume -Partition $efi -FileSystem FAT32 -NewFileSystemLabel 'WINLUX-EFI' -Confirm:$false | Out-Null\n\
         $data = New-Partition -DiskNumber {disk_num} -UseMaximumSize -AssignDriveLetter\n\
         Format-Volume -Partition $data -FileSystem NTFS -NewFileSystemLabel 'WINLUX-DATA' -Confirm:$false | Out-Null\n\
         Start-Sleep -Milliseconds 500\n\
         $efiL = (Get-Partition -DiskNumber {disk_num} -PartitionNumber 1).DriveLetter\n\
         $dataL = (Get-Partition -DiskNumber {disk_num} -PartitionNumber 2).DriveLetter\n\
         [PSCustomObject]@{{ efi = [string]$efiL; data = [string]$dataL }} | ConvertTo-Json -Compress"
    );
    let out = run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script],
    )
    .context("partition dedicated disk for ISO")?;
    let val: serde_json::Value = serde_json::from_str(&out).context("parse partition result")?;
    let efi = val["efi"].as_str().unwrap_or("").trim().to_uppercase();
    let data = val["data"].as_str().unwrap_or("").trim().to_uppercase();
    if efi.is_empty() || data.is_empty() {
        bail!("Partitioning Disk {disk_num} did not return drive letters (efi='{efi}', data='{data}').");
    }
    let _ = tx.send(DeployEvent::Log(format!(
        "Initialized Disk {disk_num} (GPT): EFI={efi}:\\ (512 MiB FAT32), Data={data}:\\ (NTFS)"
    )));
    Ok((efi, data))
}

#[cfg(windows)]
fn partition_disk_for_bundle_windows(
    disk_num: u32,
    tx: &Sender<DeployEvent>,
) -> Result<(String, u64, u64)> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         Clear-Disk -Number {disk_num} -RemoveData -RemoveOEM -Confirm:$false -ErrorAction SilentlyContinue\n\
         Initialize-Disk -Number {disk_num} -PartitionStyle GPT\n\
         $efi = New-Partition -DiskNumber {disk_num} -Size 512MB -GptType '{{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}}' -AssignDriveLetter\n\
         Format-Volume -Partition $efi -FileSystem FAT32 -NewFileSystemLabel 'WINLUX-EFI' -Confirm:$false | Out-Null\n\
         $root = New-Partition -DiskNumber {disk_num} -UseMaximumSize -GptType '{{0fc63daf-8483-4772-8e79-3d69d8477de4}}'\n\
         Start-Sleep -Milliseconds 500\n\
         $efiL = (Get-Partition -DiskNumber {disk_num} -PartitionNumber 1).DriveLetter\n\
         $p2 = Get-Partition -DiskNumber {disk_num} -PartitionNumber 2\n\
         [PSCustomObject]@{{ efi = [string]$efiL; offset = [uint64]$p2.Offset; size = [uint64]$p2.Size }} | ConvertTo-Json -Compress"
    );
    let out = run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script],
    )
    .context("partition dedicated disk for bundle")?;
    let val: serde_json::Value = serde_json::from_str(&out).context("parse partition result")?;
    let efi = val["efi"].as_str().unwrap_or("").trim().to_uppercase();
    let offset = val["offset"].as_u64().unwrap_or(0);
    let size = val["size"].as_u64().unwrap_or(0);
    if efi.is_empty() || offset == 0 || size == 0 {
        bail!("Partitioning Disk {disk_num} returned invalid layout.");
    }
    let _ = tx.send(DeployEvent::Log(format!(
        "Initialized Disk {disk_num} (GPT): EFI={efi}:\\ (512 MiB FAT32), Linux root offset={offset} size={size} B"
    )));
    Ok((efi, offset, size))
}

#[cfg(windows)]
fn remove_temp_efi_letter(disk_num: u32, efi_letter: &str) {
    let script = format!(
        "Remove-PartitionAccessPath -DiskNumber {disk_num} -PartitionNumber 1 -AccessPath '{efi_letter}:\\' -ErrorAction SilentlyContinue"
    );
    let _ = run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script],
    );
}

#[cfg(windows)]
fn populate_dedicated_esp_iso(
    disk_num: u32,
    efi_letter: &str,
    grub_efi: &Path,
    grub_cfg: &str,
    efi_dir_name: &str,
    tx: &Sender<DeployEvent>,
) -> Result<()> {
    let boot_dir = PathBuf::from(format!("{efi_letter}:\\EFI\\BOOT"));
    let winlux_dir = PathBuf::from(format!("{efi_letter}:\\EFI\\{efi_dir_name}"));
    let res = (|| -> Result<()> {
        fs::create_dir_all(&boot_dir)?;
        fs::create_dir_all(&winlux_dir)?;
        fs::copy(grub_efi, boot_dir.join("BOOTX64.EFI"))?;
        fs::write(boot_dir.join("grub.cfg"), grub_cfg)?;
        fs::copy(grub_efi, winlux_dir.join("grubx64.efi"))?;
        fs::write(winlux_dir.join("grub.cfg"), grub_cfg)?;
        let _ = tx.send(DeployEvent::Log(format!(
            "Populated dedicated ESP on Disk {disk_num} (\\EFI\\BOOT\\BOOTX64.EFI + \\EFI\\{efi_dir_name}\\)"
        )));
        Ok(())
    })();
    remove_temp_efi_letter(disk_num, efi_letter);
    res
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn populate_dedicated_esp_bundle(
    disk_num: u32,
    efi_letter: &str,
    state: &WinLuxState,
    grub_efi: &Path,
    artifacts: &BundleArtifacts,
    grub_cfg: &str,
    efi_dir_name: &str,
    tx: &Sender<DeployEvent>,
) -> Result<()> {
    let boot_dir = PathBuf::from(format!("{efi_letter}:\\EFI\\BOOT"));
    let winlux_dir = PathBuf::from(format!("{efi_letter}:\\EFI\\{efi_dir_name}"));
    let res = (|| -> Result<()> {
        fs::create_dir_all(&boot_dir)?;
        fs::create_dir_all(&winlux_dir)?;
        fs::write(boot_dir.join("grub.cfg"), grub_cfg)?;
        fs::write(winlux_dir.join("grub.cfg"), grub_cfg)?;
        if state.secure_boot && artifacts.has_secure_boot() {
            fs::copy(artifacts.shim_efi.as_ref().unwrap(), boot_dir.join("BOOTX64.EFI"))?;
            fs::copy(artifacts.mm_efi.as_ref().unwrap(), boot_dir.join("mmx64.efi"))?;
            fs::copy(grub_efi, boot_dir.join("grubx64.efi"))?;
            fs::copy(artifacts.shim_efi.as_ref().unwrap(), winlux_dir.join("shimx64.efi"))?;
            fs::copy(artifacts.mm_efi.as_ref().unwrap(), winlux_dir.join("mmx64.efi"))?;
            fs::copy(grub_efi, winlux_dir.join("grubx64.efi"))?;
            fs::copy(artifacts.vmlinuz.as_ref().unwrap(), winlux_dir.join("vmlinuz"))?;
            fs::copy(artifacts.initramfs.as_ref().unwrap(), winlux_dir.join("initramfs.img"))?;
        } else {
            fs::copy(grub_efi, boot_dir.join("BOOTX64.EFI"))?;
            fs::copy(grub_efi, winlux_dir.join("grubx64.efi"))?;
        }
        let _ = tx.send(DeployEvent::Log(format!(
            "Populated dedicated ESP on Disk {disk_num} (\\EFI\\BOOT\\BOOTX64.EFI + \\EFI\\{efi_dir_name}\\)"
        )));
        Ok(())
    })();
    remove_temp_efi_letter(disk_num, efi_letter);
    res
}

#[cfg(windows)]
fn clear_readonly(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

#[cfg(windows)]
fn pick_free_esp_letter() -> Result<String> {
    for c in ['Z', 'Y', 'X', 'W', 'V', 'U', 'T', 'S', 'R', 'Q', 'P', 'O', 'N', 'M'] {
        let root = format!("{c}:\\");
        if !Path::new(&root).exists() {
            return Ok(format!("{c}:"));
        }
    }
    bail!("No free drive letter (M:-Z:) available to mount the EFI System Partition.");
}

#[cfg(windows)]
fn download_universal_grub_efi(tx: &Sender<DeployEvent>) -> Result<PathBuf> {
    let cache_dir = std::env::var("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("WinLux"))
        .unwrap_or_else(|_| std::env::temp_dir().join("WinLux"));
    fs::create_dir_all(&cache_dir)?;
    let dst = cache_dir.join("winlux-grubx64-v2.efi");
    if dst.is_file() && fs::metadata(&dst).map(|m| m.len()).unwrap_or(0) > 100_000 {
        return Ok(dst);
    }

    let _ = tx.send(DeployEvent::Log(
        "Downloading universal NTFS+ISO9660 GRUB EFI (winlux-grubx64.efi)...".to_string(),
    ));
    let dst_esc = dst.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12\n\
         $urls = @(\n\
           'https://github.com/pittyright-sudo/WinLux/releases/download/latest-main/winlux-grubx64.efi',\n\
           'https://github.com/pittyright-sudo/WinLux/releases/download/v0.8.0/winlux-grubx64.efi',\n\
           'https://github.com/pittyright-sudo/WinLux/releases/download/bundle-ubuntu/winlux-grubx64.efi'\n\
         )\n\
         $tmp = '{dst_esc}.tmp'\n\
         $ok = $false\n\
         foreach ($u in $urls) {{\n\
           try {{\n\
             Invoke-WebRequest -Uri $u -OutFile $tmp -Headers @{{ 'User-Agent' = 'WinLux' }} -UseBasicParsing -TimeoutSec 60\n\
             if ((Get-Item $tmp).Length -gt 100000) {{ Move-Item -Force $tmp '{dst_esc}'; $ok = $true; Write-Output $u; break }}\n\
           }} catch {{}}\n\
         }}\n\
         if (Test-Path $tmp) {{ Remove-Item -Force $tmp -ErrorAction SilentlyContinue }}\n\
         if (-not $ok) {{ throw 'Could not download winlux-grubx64.efi from GitHub Releases' }}"
    );
    let src_url = run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script],
    )?;
    clear_readonly(&dst);
    let _ = tx.send(DeployEvent::Log(format!(
        "Cached universal GRUB EFI from {src_url} -> {}",
        dst.display()
    )));
    Ok(dst)
}

#[cfg(windows)]
fn resolve_iso_grub_efi(
    src_iso: &Path,
    iso_info: &IsoProbeInfo,
    install_dir: &Path,
    tx: &Sender<DeployEvent>,
) -> Result<PathBuf> {
    if let Some(ext) = &iso_info.external_grub_efi {
        if ext.is_file() {
            let _ = tx.send(DeployEvent::Log(format!(
                "Using NTFS-capable GRUB EFI: {}",
                ext.display()
            )));
            return Ok(ext.clone());
        }
    }

    match download_universal_grub_efi(tx) {
        Ok(efi) => return Ok(efi),
        Err(e) => {
            let _ = tx.send(DeployEvent::Log(format!(
                "WARN: Could not download universal winlux-grubx64.efi ({e:#}). Falling back to ISO EFI loader (stock ISO loaders often lack NTFS modules and may drop to grub>)."
            )));
        }
    }

    let out_efi = install_dir.join("grubx64.efi");
    clear_readonly(&out_efi);
    let iso_esc = src_iso.to_string_lossy().replace('\'', "''");
    let out_esc = out_efi.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $p = '{iso_esc}'\n\
         $dst = '{out_esc}'\n\
         if (Test-Path $dst) {{ Set-ItemProperty -Path $dst -Name IsReadOnly -Value $false -ErrorAction SilentlyContinue }}\n\
         $img = $null\n\
         try {{\n\
           $img = Mount-DiskImage -ImagePath $p -PassThru -StorageType ISO\n\
           $vol = $img | Get-Volume\n\
           $drv = $vol.DriveLetter\n\
           if (-not $drv) {{ throw 'ISO did not mount with a drive letter' }}\n\
           $root = \"$drv`:\"\n\
           if (Test-Path \"$root\\EFI\\BOOT\\grubx64.efi\") {{ Copy-Item -Force \"$root\\EFI\\BOOT\\grubx64.efi\" $dst; $picked = 'grubx64.efi' }}\n\
           elseif (Test-Path \"$root\\EFI\\BOOT\\BOOTX64.EFI\") {{ Copy-Item -Force \"$root\\EFI\\BOOT\\BOOTX64.EFI\" $dst; $picked = 'BOOTX64.EFI' }}\n\
           else {{ throw 'No EFI loader found inside ISO (\\EFI\\BOOT\\grubx64.efi or BOOTX64.EFI)' }}\n\
           if (Test-Path $dst) {{ Set-ItemProperty -Path $dst -Name IsReadOnly -Value $false -ErrorAction SilentlyContinue }}\n\
           Write-Output $picked\n\
         }} finally {{\n\
           if ($img) {{ Dismount-DiskImage -ImagePath $p -ErrorAction SilentlyContinue | Out-Null }}\n\
         }}"
    );
    let copied = run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script],
    )
    .context("extract EFI loader from ISO (provide a standalone winlux-grubx64.efi in Step 1 if needed)")?;
    clear_readonly(&out_efi);
    let _ = tx.send(DeployEvent::Log(format!(
        "Extracted {copied} from ISO -> {}",
        out_efi.display()
    )));
    Ok(out_efi)
}

#[cfg(windows)]
fn run_cmd(prog: &str, args: &[&str]) -> Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(prog)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .with_context(|| format!("exec {prog}"))?;
    if !out.status.success() {
        bail!(
            "{prog} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(windows)]
fn install_iso_efi_and_bcd(
    state: &WinLuxState,
    grub_efi: &Path,
    grub_cfg: &str,
    efi_dir_name: &str,
    tx: &Sender<DeployEvent>,
) -> Result<String> {
    let esp_letter = pick_free_esp_letter()?;
    run_cmd("mountvol", &[&esp_letter, "/s"]).with_context(|| {
        format!(
            "mount EFI System Partition at {esp_letter} (ensure WinLux is running as Administrator)"
        )
    })?;
    let _ = tx.send(DeployEvent::Log(format!(
        "Mounted EFI System Partition at {esp_letter}"
    )));
    let efi_dst = PathBuf::from(format!("{esp_letter}\\EFI\\{efi_dir_name}"));
    let result = (|| -> Result<String> {
        fs::create_dir_all(&efi_dst).with_context(|| {
            format!(
                "create {} (check antivirus / Controlled Folder Access)",
                efi_dst.display()
            )
        })?;
        let cfg_dst = efi_dst.join("grub.cfg");
        clear_readonly(&cfg_dst);
        fs::write(&cfg_dst, grub_cfg).with_context(|| {
            format!(
                "write {} (check antivirus / Controlled Folder Access)",
                cfg_dst.display()
            )
        })?;
        clear_readonly(grub_efi);
        let efi_bin_dst = efi_dst.join("grubx64.efi");
        clear_readonly(&efi_bin_dst);
        fs::copy(grub_efi, &efi_bin_dst).with_context(|| {
            format!(
                "copy {} -> {} (check antivirus / Controlled Folder Access)",
                grub_efi.display(),
                efi_bin_dst.display()
            )
        })?;
        clear_readonly(&efi_bin_dst);
        let efi_path_rel = format!("\\EFI\\{efi_dir_name}\\grubx64.efi");
        let desc = format!("WinLux - {}", state.distro_name);
        let out = run_cmd("bcdedit", &["/copy", "{bootmgr}", "/d", &desc])
            .context("create UEFI boot entry via bcdedit")?;
        let guid = out
            .split(|c| c == '{' || c == '}')
            .nth(1)
            .map(|g| format!("{{{g}}}"))
            .context("parse GUID from bcdedit")?;
        run_cmd("bcdedit", &["/set", &guid, "path", &efi_path_rel])
            .with_context(|| format!("set UEFI boot entry path {efi_path_rel}"))?;
        let _ = run_cmd(
            "bcdedit",
            &["/set", "{fwbootmgr}", "displayorder", &guid, "/addlast"],
        );
        let _ = tx.send(DeployEvent::Log(format!(
            "Registered UEFI entry {guid} -> {efi_path_rel}"
        )));
        Ok(guid)
    })();
    let _ = run_cmd("mountvol", &[&esp_letter, "/d"]);
    result
}

#[cfg(windows)]
fn esp_free_bytes(esp_letter: &str) -> Option<u64> {
    let dl = esp_letter.trim_end_matches(':');
    let ps = format!(
        "(Get-PSDrive -Name '{dl}' -ErrorAction SilentlyContinue).Free"
    );
    run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps],
    )
    .ok()
    .and_then(|s| s.trim().parse::<u64>().ok())
}

#[cfg(windows)]
fn install_iso_secure_boot_efi_and_bcd(
    state: &WinLuxState,
    conv_cache_dir: &Path,
    grub_cfg: &str,
    efi_dir_name: &str,
    tx: &Sender<DeployEvent>,
) -> Result<String> {
    let required_files = [
        ("shimx64.efi", "shimx64.efi"),
        ("mmx64.efi", "mmx64.efi"),
        ("winlux-grubx64.efi", "grubx64.efi"),
        ("winlux-mok.cer", "winlux-mok.cer"),
        ("vmlinuz-converter", "vmlinuz-converter"),
        ("initramfs-converter.img", "initramfs-converter.img"),
    ];
    let mut total_needed: u64 = 2 * 1024 * 1024; // 2 MiB headroom
    for (src_name, _) in required_files {
        let p = conv_cache_dir.join(src_name);
        if !p.is_file() {
            bail!(
                "Secure Boot asset '{src_name}' missing from converter cache. Click 'Update Converter' in Step 1 or Settings first."
            );
        }
        total_needed = total_needed.saturating_add(fs::metadata(&p)?.len());
    }

    let esp_letter = pick_free_esp_letter()?;
    run_cmd("mountvol", &[&esp_letter, "/s"]).with_context(|| {
        format!(
            "mount EFI System Partition at {esp_letter} (ensure WinLux is running as Administrator)"
        )
    })?;
    let _ = tx.send(DeployEvent::Log(format!(
        "Mounted EFI System Partition at {esp_letter} (Secure Boot mode)"
    )));
    let efi_dst = PathBuf::from(format!("{esp_letter}\\EFI\\{efi_dir_name}"));
    let result = (|| -> Result<String> {
        if let Some(free) = esp_free_bytes(&esp_letter) {
            if free < total_needed {
                bail!(
                    "EFI System Partition has {:.1} MiB free, but Secure Boot staging requires {:.1} MiB. Free space on the ESP or disable Secure Boot to use NTFS boot staging.",
                    free as f64 / (1024.0 * 1024.0),
                    total_needed as f64 / (1024.0 * 1024.0)
                );
            }
        }
        fs::create_dir_all(&efi_dst).with_context(|| {
            format!(
                "create {} (check antivirus / Controlled Folder Access)",
                efi_dst.display()
            )
        })?;
        for (src_name, dst_name) in required_files {
            let src = conv_cache_dir.join(src_name);
            let dst = efi_dst.join(dst_name);
            clear_readonly(&src);
            clear_readonly(&dst);
            fs::copy(&src, &dst).with_context(|| {
                format!("copy {} -> {}", src.display(), dst.display())
            })?;
            clear_readonly(&dst);
        }
        let cfg_dst = efi_dst.join("grub.cfg");
        clear_readonly(&cfg_dst);
        fs::write(&cfg_dst, grub_cfg).with_context(|| {
            format!("write {}", cfg_dst.display())
        })?;

        let efi_path_rel = format!("\\EFI\\{efi_dir_name}\\shimx64.efi");
        let desc = format!("WinLux - {}", state.distro_name);
        let out = run_cmd("bcdedit", &["/copy", "{bootmgr}", "/d", &desc])
            .context("create UEFI boot entry via bcdedit")?;
        let guid = out
            .split(|c| c == '{' || c == '}')
            .nth(1)
            .map(|g| format!("{{{g}}}"))
            .context("parse GUID from bcdedit")?;
        run_cmd("bcdedit", &["/set", &guid, "path", &efi_path_rel])
            .with_context(|| format!("set UEFI boot entry path {efi_path_rel}"))?;
        let _ = run_cmd(
            "bcdedit",
            &["/set", "{fwbootmgr}", "displayorder", &guid, "/addlast"],
        );
        let _ = tx.send(DeployEvent::Log(format!(
            "Registered UEFI Secure Boot entry {guid} -> {efi_path_rel} (with winlux-mok.cer + FAT32 converter)"
        )));
        Ok(guid)
    })();
    let _ = run_cmd("mountvol", &[&esp_letter, "/d"]);
    result
}

#[cfg(windows)]
fn install_efi_and_bcd(
    state: &WinLuxState,
    grub_efi: &Path,
    artifacts: &BundleArtifacts,
    grub_cfg: &str,
    efi_dir_name: &str,
    tx: &Sender<DeployEvent>,
) -> Result<String> {
    let esp_letter = pick_free_esp_letter()?;
    run_cmd("mountvol", &[&esp_letter, "/s"]).with_context(|| {
        format!(
            "mount EFI System Partition at {esp_letter} (ensure WinLux is running as Administrator)"
        )
    })?;
    let _ = tx.send(DeployEvent::Log(format!(
        "Mounted EFI System Partition at {esp_letter}"
    )));
    let efi_dst = PathBuf::from(format!("{esp_letter}\\EFI\\{efi_dir_name}"));
    let result = (|| -> Result<String> {
        fs::create_dir_all(&efi_dst).with_context(|| {
            format!(
                "create {} (check antivirus / Controlled Folder Access)",
                efi_dst.display()
            )
        })?;
        let cfg_dst = efi_dst.join("grub.cfg");
        clear_readonly(&cfg_dst);
        fs::write(&cfg_dst, grub_cfg).with_context(|| {
            format!(
                "write {} (check antivirus / Controlled Folder Access)",
                cfg_dst.display()
            )
        })?;
        clear_readonly(grub_efi);
        let copy_esp = |src: &Path, name: &str| -> Result<()> {
            let dst = efi_dst.join(name);
            clear_readonly(&dst);
            fs::copy(src, &dst).with_context(|| {
                format!(
                    "copy {} -> {} (check antivirus / Controlled Folder Access)",
                    src.display(),
                    dst.display()
                )
            })?;
            clear_readonly(&dst);
            Ok(())
        };
        let efi_path_rel = if state.secure_boot && artifacts.has_secure_boot() {
            copy_esp(artifacts.shim_efi.as_ref().unwrap(), "shimx64.efi")?;
            copy_esp(artifacts.mm_efi.as_ref().unwrap(), "mmx64.efi")?;
            copy_esp(grub_efi, "grubx64.efi")?;
            copy_esp(artifacts.vmlinuz.as_ref().unwrap(), "vmlinuz")?;
            copy_esp(artifacts.initramfs.as_ref().unwrap(), "initramfs.img")?;
            format!("\\EFI\\{efi_dir_name}\\shimx64.efi")
        } else {
            copy_esp(grub_efi, "grubx64.efi")?;
            format!("\\EFI\\{efi_dir_name}\\grubx64.efi")
        };
        let desc = format!("WinLux - {}", state.distro_name);
        let out = run_cmd("bcdedit", &["/copy", "{bootmgr}", "/d", &desc])
            .context("create UEFI boot entry via bcdedit")?;
        let guid = out
            .split(|c| c == '{' || c == '}')
            .nth(1)
            .map(|g| format!("{{{g}}}"))
            .context("parse GUID from bcdedit")?;
        run_cmd("bcdedit", &["/set", &guid, "path", &efi_path_rel])
            .with_context(|| format!("set UEFI boot entry path {efi_path_rel}"))?;
        let _ = run_cmd(
            "bcdedit",
            &["/set", "{fwbootmgr}", "displayorder", &guid, "/addlast"],
        );
        let _ = tx.send(DeployEvent::Log(format!(
            "Registered UEFI entry {guid} -> {efi_path_rel}"
        )));
        Ok(guid)
    })();
    let _ = run_cmd("mountvol", &[&esp_letter, "/d"]);
    result
}

#[cfg(windows)]
fn create_windows_desktop_shortcut(
    distro_name: &str,
    target_cmd: &Path,
    icon_ico: &Path,
) -> Result<String> {
    let ps = format!(
        "$d = [Environment]::GetFolderPath('Desktop'); \
         $p = Join-Path $d 'Launch {name}.lnk'; \
         $ws = New-Object -ComObject WScript.Shell; \
         $sc = $ws.CreateShortcut($p); \
         $sc.TargetPath = '{target}'; \
         $sc.IconLocation = '{icon},0'; \
         $sc.WorkingDirectory = '{wd}'; \
         $sc.Save(); \
         Write-Output $p",
        name = distro_name.replace('\'', "''"),
        target = target_cmd.to_string_lossy().replace('\'', "''"),
        icon = icon_ico.to_string_lossy().replace('\'', "''"),
        wd = target_cmd
            .parent()
            .unwrap_or(Path::new("C:\\"))
            .to_string_lossy()
            .replace('\'', "''"),
    );
    run_cmd(
        "powershell.exe",
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps],
    )
}

pub fn launch_distro(info: &InstalledDistro) -> Result<String> {
    #[cfg(windows)]
    {
        let guid = info
            .boot_guid
            .as_deref()
            .context("No UEFI boot GUID recorded for this distro.")?;
        run_cmd("bcdedit", &["/set", "{fwbootmgr}", "bootsequence", guid])?;
        run_cmd("shutdown", &["/r", "/t", "0"])?;
        return Ok(format!("Rebooting into {}...", info.distro_name));
    }
    #[cfg(not(windows))]
    {
        Ok(format!(
            "Preview mode: on Windows this schedules one-shot reboot into {} ({}).",
            info.distro_name,
            info.boot_guid.as_deref().unwrap_or("no GUID")
        ))
    }
}

pub fn repair_desktop_shortcut(info: &InstalledDistro) -> Result<String> {
    #[cfg(windows)]
    {
        let path = create_windows_desktop_shortcut(
            &info.distro_name,
            Path::new(&info.launcher_cmd),
            Path::new(&info.icon_path),
        )?;
        return Ok(format!("Desktop icon created: {path}"));
    }
    #[cfg(not(windows))]
    {
        Ok(format!(
            "Preview mode: Desktop icon would point to {} with icon {}",
            info.launcher_cmd, info.icon_path
        ))
    }
}

pub fn uninstall_distro(info: &InstalledDistro) -> Result<String> {
    #[cfg(windows)]
    {
        if let Some(guid) = &info.boot_guid {
            let _ = run_cmd("bcdedit", &["/delete", guid, "/f"]);
        }
        let esp_letter = "W:";
        if run_cmd("mountvol", &[esp_letter, "/s"]).is_ok() {
            let efi_path = PathBuf::from(format!("{esp_letter}{}", info.efi_dir));
            let _ = fs::remove_dir_all(&efi_path);
            let _ = run_cmd("mountvol", &[esp_letter, "/d"]);
        }
        if let Some(sc) = &info.desktop_shortcut {
            let _ = fs::remove_file(sc);
        }
        let _ = fs::remove_dir_all(&info.install_dir);
        crate::sysprobe::unregister_install_dir(&info.install_dir);
        return Ok(format!("Uninstalled {}", info.distro_name));
    }
    #[cfg(not(windows))]
    {
        Ok(format!("Preview mode: would uninstall {}", info.distro_name))
    }
}

/// Rewrites an existing Stage-2 NTFS `grub.cfg` to boot the signed kernel & initramfs from the
/// FAT32 ESP (`/EFI/<efi_dir>/vmlinuz` + `initramfs.img`) so GRUB 2.14 Secure Boot Lockdown works,
/// while preserving all existing kernel command-line parameters (`root=UUID=...`, `winlux_loop=...`,
/// USB quirks, etc.).
pub fn rewrite_grub_cfg_for_secure_boot_esp(
    existing_cfg: &str,
    distro_name: &str,
    efi_dir_name: &str,
) -> Option<String> {
    let linux_line = existing_cfg
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("linux ") && l.contains("winlux_loop="))?;

    // Extract everything after the kernel path token (handling quoted "($host)/.../vmlinuz" paths)
    let after_linux = linux_line.strip_prefix("linux ")?.trim_start();
    let args = if let Some(rest) = after_linux.strip_prefix('"') {
        let end_quote = rest.find('"')?;
        rest[end_quote + 1..].trim()
    } else {
        let ws = after_linux.find(char::is_whitespace)?;
        after_linux[ws..].trim()
    };
    if args.is_empty() {
        return None;
    }

    let clean_efi = efi_dir_name
        .trim_start_matches(['\\', '/'])
        .trim_start_matches("EFI\\")
        .trim_start_matches("EFI/");
    Some(format!(
        "insmod part_gpt\n\
         insmod part_msdos\n\
         insmod fat\n\
         insmod all_video\n\
         set gfxpayload=keep\n\
         set timeout=3\n\
         set default=0\n\n\
         menuentry \"WinLux - {distro_name} (Persistent - Secure Boot)\" {{\n\
           search --no-floppy --file --set=esp \"/EFI/{clean_efi}/vmlinuz\"\n\
           linux \"($esp)/EFI/{clean_efi}/vmlinuz\" {args}\n\
           initrd \"($esp)/EFI/{clean_efi}/initramfs.img\"\n\
         }}\n\n\
         menuentry \"Enroll Secure Boot Key (MokManager)\" {{\n\
           search --no-floppy --file --set=esp \"/EFI/{clean_efi}/mmx64.efi\"\n\
           chainloader \"($esp)/EFI/{clean_efi}/mmx64.efi\"\n\
         }}\n\n\
         menuentry \"Return to Windows Boot Manager\" {{\n\
           search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi\n\
           chainloader ($win_esp)/EFI/Microsoft/Boot/bootmgfw.efi\n\
         }}\n"
    ))
}

fn build_existing_install_sb_helper_script(efi_dir_name: &str, install_rel: &str) -> String {
    let clean_efi = efi_dir_name
        .trim_start_matches(['\\', '/'])
        .trim_start_matches("EFI\\")
        .trim_start_matches("EFI/");
    format!(
        "#!/usr/bin/env bash\n\
         set -euo pipefail\n\
         # WinLux Secure Boot Migration Helper (run once inside Linux before enabling Secure Boot in BIOS)\n\
         if [[ $EUID -ne 0 ]]; then\n\
           echo 'Please run with sudo: sudo bash '\"$0\" >&2\n\
           exit 1\n\
         fi\n\
         HOST_BOOT=\"/mnt/host{install_rel}/boot\"\n\
         if ! command -v sbsign >/dev/null 2>&1 || ! command -v mokutil >/dev/null 2>&1; then\n\
           if command -v pacman >/dev/null 2>&1; then\n\
             pacman -Sy --noconfirm --needed sbsigntools mokutil openssl\n\
           elif command -v dnf >/dev/null 2>&1; then\n\
             dnf install -y sbsigntools mokutil openssl\n\
           elif command -v apt-get >/dev/null 2>&1; then\n\
             apt-get update && apt-get install -y sbsigntool mokutil openssl\n\
           fi\n\
         fi\n\
         if command -v sbverify >/dev/null 2>&1 && [[ -f \"$HOST_BOOT/vmlinuz\" ]] && sbverify --list \"$HOST_BOOT/vmlinuz\" 2>/dev/null | grep -qi Canonical; then\n\
           echo 'Kernel is already Canonical-signed (trusted by shimx64.efi). No local MOK needed!'\n\
           exit 0\n\
         fi\n\
         mkdir -p /etc/winlux-sb && chmod 700 /etc/winlux-sb\n\
         if [[ ! -f /etc/winlux-sb/mok.key ]]; then\n\
           openssl req -newkey rsa:2048 -nodes \\\n\
             -keyout /etc/winlux-sb/mok.key -new -x509 -sha256 -days 3650 \\\n\
             -subj '/CN=WinLux Local OS MOK/' \\\n\
             -addext 'basicConstraints=critical,CA:FALSE' \\\n\
             -addext 'keyUsage=digitalSignature' \\\n\
             -addext 'extendedKeyUsage=codeSigning' \\\n\
             -out /etc/winlux-sb/mok.crt\n\
           chmod 600 /etc/winlux-sb/mok.key\n\
           openssl x509 -in /etc/winlux-sb/mok.crt -outform DER -out /etc/winlux-sb/mok.cer\n\
         fi\n\
         if [[ -x /usr/local/sbin/winlux-sync-boot ]]; then\n\
           /usr/local/sbin/winlux-sync-boot\n\
         fi\n\
         if [[ -f \"$HOST_BOOT/vmlinuz\" ]]; then\n\
           sbsign --key /etc/winlux-sb/mok.key --cert /etc/winlux-sb/mok.crt \\\n\
             --output \"$HOST_BOOT/vmlinuz.signed\" \"$HOST_BOOT/vmlinuz\"\n\
           mv -f \"$HOST_BOOT/vmlinuz.signed\" \"$HOST_BOOT/vmlinuz\"\n\
         fi\n\
         TMP_ESP=\"/run/winlux-sb-esp\"\n\
         mkdir -p \"$TMP_ESP\"\n\
         for part in $(blkid -t TYPE=vfat -o device 2>/dev/null); do\n\
           if mount -t vfat -o rw \"$part\" \"$TMP_ESP\" 2>/dev/null; then\n\
             if [[ -f \"$TMP_ESP/EFI/{clean_efi}/grub.cfg\" ]]; then\n\
               cp -f \"$HOST_BOOT/vmlinuz\" \"$TMP_ESP/EFI/{clean_efi}/vmlinuz\"\n\
               cp -f \"$HOST_BOOT/initramfs.img\" \"$TMP_ESP/EFI/{clean_efi}/initramfs.img\"\n\
               cp -f /etc/winlux-sb/mok.cer \"$TMP_ESP/EFI/{clean_efi}/winlux-os-mok.cer\"\n\
               sync\n\
               umount \"$TMP_ESP\" || true\n\
               break\n\
             fi\n\
             umount \"$TMP_ESP\" || true\n\
           fi\n\
         done\n\
         printf 'winlux\\nwinlux\\n' | mokutil --import /etc/winlux-sb/mok.cer || true\n\
         echo ''\n\
         echo 'Done! You can now enable UEFI Secure Boot in BIOS.'\n\
         echo 'On first Secure Boot boot, MokManager will prompt to enroll winlux-mok.cer (from disk) and winlux-os-mok.cer (password: winlux).'\n"
    )
}

/// Upgrades an existing WinLux installation to UEFI Secure Boot (Microsoft-signed Shim + SBAT GRUB
/// + FAT32 ESP kernel staging + BCD switch to `shimx64.efi`) without reinstalling Linux.
pub fn enable_secure_boot_for_existing_install(info: &InstalledDistro) -> Result<String> {
    if !crate::bundle_dl::is_converter_secure_boot_ready() {
        anyhow::bail!(
            "Secure Boot assets are not cached yet. Click 'Update Converter' in Step 1 or Settings first."
        );
    }
    #[cfg(windows)]
    {
        let conv_dir = crate::bundle_dl::converter_cache_dir();
        let efi_dir_clean = info
            .efi_dir
            .trim_start_matches(['\\', '/'])
            .trim_start_matches("EFI\\")
            .trim_start_matches("EFI/");
        if efi_dir_clean.is_empty() {
            bail!("Installation metadata is missing an EFI directory.");
        }
        let guid = info
            .boot_guid
            .as_deref()
            .context("No UEFI boot GUID recorded for this installation.")?;

        let install_dir = PathBuf::from(&info.install_dir);
        let host_vmlinuz = install_dir.join("boot").join("vmlinuz");
        let host_initrd = install_dir.join("boot").join("initramfs.img");
        let mut total_needed: u64 = 5 * 1024 * 1024;
        if host_vmlinuz.is_file() && host_initrd.is_file() {
            total_needed = total_needed
                .saturating_add(fs::metadata(&host_vmlinuz)?.len())
                .saturating_add(fs::metadata(&host_initrd)?.len());
        }

        let esp_letter = pick_free_esp_letter()?;
        run_cmd("mountvol", &[&esp_letter, "/s"]).with_context(|| {
            format!("mount EFI System Partition at {esp_letter} (run WinLux as Administrator)")
        })?;
        let efi_dst = PathBuf::from(format!("{esp_letter}\\EFI\\{efi_dir_clean}"));
        let res = (|| -> Result<bool> {
            if let Some(free) = esp_free_bytes(&esp_letter) {
                if free < total_needed {
                    bail!(
                        "EFI System Partition has {:.1} MiB free, but Secure Boot requires {:.1} MiB.",
                        free as f64 / (1024.0 * 1024.0),
                        total_needed as f64 / (1024.0 * 1024.0)
                    );
                }
            }
            fs::create_dir_all(&efi_dst)?;
            for (src_name, dst_name) in [
                ("shimx64.efi", "shimx64.efi"),
                ("mmx64.efi", "mmx64.efi"),
                ("winlux-grubx64.efi", "grubx64.efi"),
                ("winlux-mok.cer", "winlux-mok.cer"),
            ] {
                let src = conv_dir.join(src_name);
                let dst = efi_dst.join(dst_name);
                clear_readonly(&dst);
                fs::copy(&src, &dst)?;
                clear_readonly(&dst);
            }

            let mut staged_stage2 = false;
            if host_vmlinuz.is_file() && host_initrd.is_file() {
                fs::copy(&host_vmlinuz, efi_dst.join("vmlinuz"))?;
                fs::copy(&host_initrd, efi_dst.join("initramfs.img"))?;
                let existing_cfg = fs::read_to_string(efi_dst.join("grub.cfg"))
                    .or_else(|_| fs::read_to_string(install_dir.join("grub.cfg")))
                    .unwrap_or_default();
                if let Some(new_cfg) = rewrite_grub_cfg_for_secure_boot_esp(
                    &existing_cfg,
                    &info.distro_name,
                    efi_dir_clean,
                ) {
                    fs::write(efi_dst.join("grub.cfg"), &new_cfg)?;
                    let _ = fs::write(install_dir.join("grub.cfg"), &new_cfg);
                    staged_stage2 = true;
                }
            }

            let efi_path_rel = format!("\\EFI\\{efi_dir_clean}\\shimx64.efi");
            run_cmd("bcdedit", &["/set", guid, "path", &efi_path_rel])
                .with_context(|| format!("update UEFI entry {guid} -> {efi_path_rel}"))?;
            Ok(staged_stage2)
        })();
        let _ = run_cmd("mountvol", &[&esp_letter, "/d"]);
        let staged_stage2 = res?;

        // Write one-command kernel signing helper script for non-Canonical distros (CachyOS/Arch/Fedora)
        let install_rel = crate::model::win_path_to_linux_rel(&info.install_dir)
            .unwrap_or_else(|| format!("/WinLux/{}", info.distro_id));
        let helper_path = install_dir.join("enable-secure-boot-kernel.sh");
        let helper_script = build_existing_install_sb_helper_script(efi_dir_clean, &install_rel);
        let _ = fs::write(&helper_path, helper_script.as_bytes());

        // Persist secure_boot = true in winlux-meta.json
        let mut updated = info.clone();
        updated.secure_boot = true;
        let _ = fs::write(
            install_dir.join("winlux-meta.json"),
            serde_json::to_string_pretty(&updated)?,
        );

        let is_canonical = matches!(info.distro_id.as_str(), "ubuntu" | "linuxmint");
        if is_canonical && staged_stage2 {
            Ok(format!(
                "Secure Boot enabled for {}! Shim 16.1 + signed GRUB + FAT32 boot files staged. You can turn Secure Boot ON in BIOS and enroll \\EFI\\{efi_dir_clean}\\winlux-mok.cer once in MokManager.",
                info.distro_name
            ))
        } else {
            Ok(format!(
                "Secure Boot Shim 16.1 + signed GRUB staged for {}! Before turning Secure Boot ON in BIOS, boot {} once and run: sudo bash /mnt/host{install_rel}/enable-secure-boot-kernel.sh",
                info.distro_name, info.distro_name
            ))
        }
    }
    #[cfg(not(windows))]
    {
        Ok(format!(
            "Preview mode: would upgrade {} to UEFI Secure Boot (Shim 16.1 + signed GRUB).",
            info.distro_name
        ))
    }
}

/// Reverts an installation from UEFI Secure Boot (`shimx64.efi` + FAT32 ESP kernel) back to
/// standard Secure Boot OFF boot (`grubx64.efi` + NTFS kernel) without touching Linux data.
pub fn disable_secure_boot_for_existing_install(info: &InstalledDistro) -> Result<String> {
    #[cfg(windows)]
    {
        let efi_dir_clean = info
            .efi_dir
            .trim_start_matches(['\\', '/'])
            .trim_start_matches("EFI\\")
            .trim_start_matches("EFI/");
        if efi_dir_clean.is_empty() {
            bail!("Installation metadata is missing an EFI directory.");
        }
        let guid = info
            .boot_guid
            .as_deref()
            .context("No UEFI boot GUID recorded for this installation.")?;

        let install_dir = PathBuf::from(&info.install_dir);
        let install_rel = crate::model::win_path_to_linux_rel(&info.install_dir)
            .unwrap_or_else(|| format!("/WinLux/{}", info.distro_id));

        let esp_letter = pick_free_esp_letter()?;
        run_cmd("mountvol", &[&esp_letter, "/s"]).with_context(|| {
            format!("mount EFI System Partition at {esp_letter} (run WinLux as Administrator)")
        })?;
        let efi_dst = PathBuf::from(format!("{esp_letter}\\EFI\\{efi_dir_clean}"));
        let res = (|| -> Result<()> {
            // Reclaim FAT32 ESP kernel/initramfs copies if present
            let _ = fs::remove_file(efi_dst.join("vmlinuz"));
            let _ = fs::remove_file(efi_dst.join("initramfs.img"));
            let _ = fs::remove_file(efi_dst.join("vmlinuz-converter"));
            let _ = fs::remove_file(efi_dst.join("initramfs-converter.img"));

            let existing_cfg = fs::read_to_string(efi_dst.join("grub.cfg"))
                .or_else(|_| fs::read_to_string(install_dir.join("grub.cfg")))
                .unwrap_or_default();
            if let Some(ntfs_cfg) = rewrite_grub_cfg_for_standard_ntfs(
                &existing_cfg,
                &info.distro_name,
                &install_rel,
            ) {
                let _ = fs::write(efi_dst.join("grub.cfg"), &ntfs_cfg);
                let _ = fs::write(install_dir.join("grub.cfg"), &ntfs_cfg);
            }

            let efi_path_rel = format!("\\EFI\\{efi_dir_clean}\\grubx64.efi");
            run_cmd("bcdedit", &["/set", guid, "path", &efi_path_rel])
                .with_context(|| format!("restore UEFI entry {guid} -> {efi_path_rel}"))?;
            Ok(())
        })();
        let _ = run_cmd("mountvol", &[&esp_letter, "/d"]);
        res?;

        let mut updated = info.clone();
        updated.secure_boot = false;
        let _ = fs::write(
            install_dir.join("winlux-meta.json"),
            serde_json::to_string_pretty(&updated)?,
        );

        Ok(format!(
            "Reverted {} to standard boot (\\EFI\\{efi_dir_clean}\\grubx64.efi). Your Linux data is untouched; disable Secure Boot in BIOS to boot.",
            info.distro_name
        ))
    }
    #[cfg(not(windows))]
    {
        Ok(format!(
            "Preview mode: would revert {} to standard Secure Boot OFF boot.",
            info.distro_name
        ))
    }
}

/// Rewrites a FAT32 ESP Secure Boot `grub.cfg` back to standard NTFS Stage-2 boot while
/// preserving all kernel command-line parameters (`root=UUID=...`, `winlux_loop=...`, etc.).
pub fn rewrite_grub_cfg_for_standard_ntfs(
    existing_cfg: &str,
    distro_name: &str,
    install_rel: &str,
) -> Option<String> {
    let linux_line = existing_cfg
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("linux ") && l.contains("winlux_loop="))?;

    let after_linux = linux_line.strip_prefix("linux ")?.trim_start();
    let args = if let Some(rest) = after_linux.strip_prefix('"') {
        let end_quote = rest.find('"')?;
        rest[end_quote + 1..].trim()
    } else {
        let ws = after_linux.find(char::is_whitespace)?;
        after_linux[ws..].trim()
    };
    if args.is_empty() {
        return None;
    }

    let host_uuid = args
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix("winlux_host_uuid="))
        .unwrap_or("");
    let boot_k = format!("{}/boot/vmlinuz", install_rel.trim_end_matches('/'));
    let boot_i = format!("{}/boot/initramfs.img", install_rel.trim_end_matches('/'));
    let search_line = if host_uuid.is_empty() {
        format!("  search --no-floppy --file --set=host \"{boot_k}\"")
    } else {
        format!(
            "  search --no-floppy --fs-uuid --set=host {host_uuid}\n  if [ -z \"$host\" ]; then search --no-floppy --file --set=host \"{boot_k}\"; fi"
        )
    };

    Some(format!(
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
         menuentry \"WinLux - {distro_name} (Persistent)\" {{\n\
         {search_line}\n\
           linux \"($host){boot_k}\" {args}\n\
           initrd \"($host){boot_i}\"\n\
         }}\n\n\
         menuentry \"Return to Windows Boot Manager\" {{\n\
           search --no-floppy --file --set=win_esp /EFI/Microsoft/Boot/bootmgfw.efi\n\
           chainloader ($win_esp)/EFI/Microsoft/Boot/bootmgfw.efi\n\
         }}\n"
    ))
}

#[allow(dead_code)]
fn _keep_io_import(_: io::Error) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_grub_cfg_for_secure_boot_esp_preserves_kernel_args() {
        let old = r#"
insmod part_gpt
insmod ntfs
menuentry "WinLux - CachyOS (Persistent)" {
  search --no-floppy --fs-uuid --set=host 9A8A7F688A7F3FB5
  linux "($host)/WinLux/Cachy OS/boot/vmlinuz" root=UUID=1234-5678 rootflags=noatime,nodiscard,nodelalloc winlux_host_uuid=9A8A7F688A7F3FB5 winlux_loop=/WinLux/Cachy%20OS/cachyos.img winlux_root_fs=ext4 usb-storage.quirks=0bda:9210:u rw quiet
  initrd "($host)/WinLux/Cachy OS/boot/initramfs.img"
}
"#;
        let out = rewrite_grub_cfg_for_secure_boot_esp(old, "CachyOS", "\\EFI\\WinLux-cachyos")
            .expect("should rewrite grub.cfg");
        assert!(out.contains("search --no-floppy --file --set=esp \"/EFI/WinLux-cachyos/vmlinuz\""));
        assert!(out.contains("linux \"($esp)/EFI/WinLux-cachyos/vmlinuz\" root=UUID=1234-5678"));
        assert!(out.contains("usb-storage.quirks=0bda:9210:u rw quiet"));
        assert!(out.contains("initrd \"($esp)/EFI/WinLux-cachyos/initramfs.img\""));
        assert!(!out.contains("insmod ntfs"));

        // Verify 100% lossless round-trip back to standard Secure Boot OFF NTFS boot
        let reverted = rewrite_grub_cfg_for_standard_ntfs(&out, "CachyOS", "/WinLux/Cachy OS")
            .expect("should revert grub.cfg back to NTFS");
        assert!(reverted.contains("insmod ntfs"));
        assert!(reverted.contains("search --no-floppy --fs-uuid --set=host 9A8A7F688A7F3FB5"));
        assert!(reverted.contains("linux \"($host)/WinLux/Cachy OS/boot/vmlinuz\" root=UUID=1234-5678"));
        assert!(reverted.contains("usb-storage.quirks=0bda:9210:u rw quiet"));
        assert!(reverted.contains("Return to Windows Boot Manager"));
    }
}
