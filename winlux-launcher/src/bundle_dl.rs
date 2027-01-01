use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;

#[cfg(windows)]
const GITHUB_REPO: &str = "pittyright-sudo/WinLux";
#[cfg(windows)]
const CONVERTER_TAG: &str = "converter-latest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleDlStage {
    Connecting,
    Downloading,
    Verifying,
    Ready,
}

#[derive(Debug, Clone)]
pub struct BundleDlStats {
    pub stage: BundleDlStage,
    pub overall_frac: f32,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: f64,
    pub eta_secs: Option<u64>,
    pub current_file: String,
    pub parts_done: usize,
    pub parts_total: usize,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConverterUpdateState {
    Unknown,
    Checking,
    UpToDate,
    UpdateAvailable,
    NotInstalled,
}

#[derive(Debug, Clone)]
pub enum BundleDlEvent {
    Progress(BundleDlStats),
    Finished {
        dir: PathBuf,
        total_bytes: u64,
        elapsed_secs: f64,
    },
    Cancelled,
    Failed(String),
}

pub fn converter_cache_dir() -> PathBuf {
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("WinLux").join("converter-v4");
        }
    }
    std::env::temp_dir().join("winlux-converter-v4")
}

pub fn is_converter_cached() -> bool {
    let dir = converter_cache_dir();
    for name in [
        "vmlinuz-converter",
        "initramfs-converter.img",
        "winlux-grubx64.efi",
    ] {
        let p = dir.join(name);
        if std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) < 1024 {
            return false;
        }
    }
    true
}

/// Returns true when the cached converter also includes the Microsoft-signed UEFI Secure Boot
/// assets (`shimx64.efi`, `mmx64.efi`, `winlux-mok.cer`).
pub fn is_converter_secure_boot_ready() -> bool {
    if !is_converter_cached() {
        return false;
    }
    let dir = converter_cache_dir();
    for (name, min_len) in [
        ("shimx64.efi", 10_000u64),
        ("mmx64.efi", 10_000u64),
        ("winlux-mok.cer", 256u64),
    ] {
        let p = dir.join(name);
        if std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) < min_len {
            return false;
        }
    }
    true
}

/// Returns true only when all core converter assets (and any Secure Boot assets present in the
/// remote manifest) match between local and remote SHA256SUMS.txt.
pub fn compare_converter_sums(local_sums: &str, remote_sums: &str) -> bool {
    let core_assets = [
        "vmlinuz-converter",
        "initramfs-converter.img",
        "winlux-grubx64.efi",
    ];
    for name in core_assets {
        let local = crate::updater::parse_sha256_for_asset(local_sums, name);
        let remote = crate::updater::parse_sha256_for_asset(remote_sums, name);
        match (local, remote) {
            (Some(l), Some(r)) if l.eq_ignore_ascii_case(&r) => {}
            _ => return false,
        }
    }
    let sb_assets = ["shimx64.efi", "mmx64.efi", "winlux-mok.cer"];
    for name in sb_assets {
        if let Some(r) = crate::updater::parse_sha256_for_asset(remote_sums, name) {
            match crate::updater::parse_sha256_for_asset(local_sums, name) {
                Some(l) if l.eq_ignore_ascii_case(&r) => {}
                _ => return false,
            }
        }
    }
    true
}

pub fn start_converter_update_check(tx: Sender<ConverterUpdateState>) {
    if !is_converter_cached() {
        let _ = tx.send(ConverterUpdateState::NotInstalled);
        return;
    }
    thread::spawn(move || {
        #[cfg(windows)]
        {
            let url = format!(
                "https://github.com/{GITHUB_REPO}/releases/download/{CONVERTER_TAG}/SHA256SUMS.txt"
            );
            let Ok(remote_sums) = fetch_utf8_url(&url) else {
                let _ = tx.send(ConverterUpdateState::Unknown);
                return;
            };
            let local_path = converter_cache_dir().join("SHA256SUMS.txt");
            let Ok(local_sums) = std::fs::read_to_string(&local_path) else {
                let _ = tx.send(ConverterUpdateState::UpdateAvailable);
                return;
            };
            if compare_converter_sums(&local_sums, &remote_sums) {
                let _ = tx.send(ConverterUpdateState::UpToDate);
            } else {
                let _ = tx.send(ConverterUpdateState::UpdateAvailable);
            }
        }
        #[cfg(not(windows))]
        {
            let _ = tx.send(ConverterUpdateState::Unknown);
        }
    });
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps <= 0.0 || !bps.is_finite() {
        return "--".to_string();
    }
    const MB: f64 = 1_000_000.0;
    const KB: f64 = 1_000.0;
    if bps >= MB {
        format!("{:.1} MB/s", bps / MB)
    } else if bps >= KB {
        format!("{:.0} KB/s", bps / KB)
    } else {
        format!("{:.0} B/s", bps)
    }
}

pub fn format_eta(secs: u64) -> String {
    if secs == 0 {
        "< 1s".to_string()
    } else if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m}m {s:02}s")
    } else {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        format!("{h}h {m:02}m")
    }
}

pub fn start_converter_download(
    cancel: Arc<AtomicBool>,
    tx: Sender<BundleDlEvent>,
    force_reinstall: bool,
) {
    let dest_dir = converter_cache_dir();
    thread::spawn(move || {
        #[cfg(windows)]
        {
            match download_converter_windows(&dest_dir, &cancel, &tx, force_reinstall) {
                Ok(true) => {}
                Ok(false) => {
                    let _ = tx.send(BundleDlEvent::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(BundleDlEvent::Failed(format!("{err:#}")));
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (&dest_dir, &cancel, force_reinstall);
            let _ = tx.send(BundleDlEvent::Failed(
                "Converter download is available on Windows live builds.".to_string(),
            ));
        }
    });
}

/// Synchronously ensures the distro-neutral WinLux ISO Converter (~50 MB) is
/// downloaded & SHA-256 verified in `%LOCALAPPDATA%\WinLux\converter`.
#[cfg(windows)]
pub fn ensure_converter_cached_sync(
    on_progress: impl Fn(f32, String) + Send + 'static,
) -> anyhow::Result<PathBuf> {
    let dir = converter_cache_dir();
    if is_converter_cached() {
        return Ok(dir);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let forward = thread::spawn(move || {
        while let Ok(ev) = rx.recv() {
            if let BundleDlEvent::Progress(st) = ev {
                let speed = format_speed(st.speed_bps);
                let eta = st
                    .eta_secs
                    .map(|s| format!(" • ETA {}", format_eta(s)))
                    .unwrap_or_default();
                on_progress(
                    st.overall_frac,
                    format!("{} ({speed}{eta})", st.detail),
                );
            }
        }
    });
    let res = download_converter_windows(&dir, &cancel, &tx, false);
    drop(tx);
    let _ = forward.join();
    match res? {
        true => Ok(dir),
        false => anyhow::bail!("Converter download was cancelled."),
    }
}

#[cfg(windows)]
fn run_ps(script: &str) -> anyhow::Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run PowerShell downloader: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        anyhow::bail!(
            "{}",
            if detail.is_empty() {
                "PowerShell download failed".to_string()
            } else {
                detail
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Strips PowerShell exception boilerplate (`At line:...`, `+ ...`, `CategoryInfo`, etc.)
/// so download banners display a single clean, actionable error message.
pub(crate) fn clean_ps_download_error(raw: &str) -> String {
    let mut kept = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty()
            || t.starts_with("At line:")
            || t.starts_with("+ ")
            || t == "+"
            || t.starts_with("CategoryInfo")
            || t.starts_with("FullyQualifiedErrorId")
        {
            continue;
        }
        kept.push(t);
    }
    if kept.is_empty() {
        raw.trim().to_string()
    } else {
        kept.join(" ")
    }
}

/// Returns true for transient HTTP/network failures that may resolve on retry
/// (e.g., 404 while GitHub Releases is still finishing an asset replacement upload).
pub(crate) fn is_transient_http_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("(404)")
        || lower.contains("(500)")
        || lower.contains("(502)")
        || lower.contains("(503)")
        || lower.contains("(504)")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("connection was closed")
}

#[cfg(windows)]
fn fetch_utf8_url(url: &str) -> anyhow::Result<String> {
    let escaped = url.replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12\n\
         $req = [System.Net.HttpWebRequest]::Create('{escaped}')\n\
         $req.Method = 'GET'\n\
         $req.UserAgent = 'WinLux-ConverterDownloader'\n\
         $req.CachePolicy = [System.Net.Cache.RequestCacheLevel]::Reload\n\
         $req.Timeout = 20000\n\
         $req.ReadWriteTimeout = 20000\n\
         $req.AllowAutoRedirect = $true\n\
         $resp = $null; $sr = $null\n\
         try {{\n\
           $resp = $req.GetResponse()\n\
           $sr = [System.IO.StreamReader]::new($resp.GetResponseStream(), [System.Text.Encoding]::UTF8)\n\
           $sr.ReadToEnd()\n\
         }} finally {{\n\
           if ($sr) {{ $sr.Dispose() }}\n\
           if ($resp) {{ $resp.Close() }}\n\
         }}"
    );
    let backoffs = [3u64, 6, 10];
    let max_attempts = backoffs.len() + 1;
    let mut last_err = String::new();
    for attempt in 0..max_attempts {
        match run_ps(&script) {
            Ok(body) => return Ok(body),
            Err(e) => {
                let raw = format!("{e:#}");
                last_err = clean_ps_download_error(&raw);
                if attempt < backoffs.len() && is_transient_http_error(&raw) {
                    thread::sleep(std::time::Duration::from_secs(backoffs[attempt]));
                    continue;
                }
                anyhow::bail!("{last_err}");
            }
        }
    }
    anyhow::bail!("{last_err}")
}

#[cfg(windows)]
fn fetch_asset_sizes(urls: &[(String, String)]) -> std::collections::HashMap<String, u64> {
    let mut map = std::collections::HashMap::new();
    if urls.is_empty() {
        return map;
    }
    let mut ps_entries = String::new();
    for (name, url) in urls {
        let n = name.replace('\'', "''");
        let u = url.replace('\'', "''");
        ps_entries.push_str(&format!("@{{ name = '{n}'; url = '{u}' }},"));
    }
    let script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n\
         [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12\n\
         $items = @({ps_entries})\n\
         $out = @{{}}\n\
         foreach ($it in $items) {{\n\
           $resp = $null\n\
           try {{\n\
             $req = [System.Net.HttpWebRequest]::Create($it.url)\n\
             $req.Method = 'HEAD'\n\
             $req.UserAgent = 'WinLux-ConverterDownloader'\n\
             $req.Timeout = 15000\n\
             $req.AllowAutoRedirect = $true\n\
             $resp = $req.GetResponse()\n\
             $len = [int64]$resp.ContentLength\n\
             if ($len -gt 0) {{ $out[$it.name] = $len }}\n\
           }} catch {{ }} finally {{\n\
             if ($resp) {{ $resp.Close() }}\n\
           }}\n\
         }}\n\
         ConvertTo-Json -InputObject $out -Compress"
    );
    if let Ok(json_str) = run_ps(&script) {
        if let Ok(serde_json::Value::Object(obj)) = serde_json::from_str(&json_str) {
            for (k, v) in obj {
                if let Some(sz) = v.as_u64() {
                    map.insert(k, sz);
                }
            }
        }
    }
    map
}

#[cfg(windows)]
fn tmp_path_for(final_path: &std::path::Path) -> PathBuf {
    let mut name = final_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".part_dl");
    final_path.with_file_name(name)
}

#[cfg(windows)]
fn clear_readonly(path: &std::path::Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perm = meta.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(path, perm);
        }
    }
}

#[cfg(windows)]
fn remove_file_with_retry(path: &std::path::Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..16u64 {
        if !path.exists() {
            return Ok(());
        }
        clear_readonly(path);
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => last_err = Some(e),
        }
        thread::sleep(std::time::Duration::from_millis(200 + attempt * 100));
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("file is locked")))
}

#[cfg(windows)]
fn promote_file(tmp: &std::path::Path, final_path: &std::path::Path) -> anyhow::Result<()> {
    let in_use_msg = |e: &std::io::Error| {
        anyhow::anyhow!(
            "Could not save {} because it is in use by another program ({e}). Close any other WinLux window and try again.",
            final_path.display()
        )
    };
    if let Err(e) = remove_file_with_retry(final_path) {
        return Err(in_use_msg(&e));
    }
    let mut last_err = None;
    for attempt in 0..16u64 {
        clear_readonly(tmp);
        match std::fs::rename(tmp, final_path) {
            Ok(()) => return Ok(()),
            Err(e) => last_err = Some(e),
        }
        thread::sleep(std::time::Duration::from_millis(200 + attempt * 100));
    }
    if std::fs::copy(tmp, final_path).is_ok() {
        let _ = remove_file_with_retry(tmp);
        return Ok(());
    }
    let e = last_err.unwrap_or_else(|| std::io::Error::other("rename failed"));
    Err(in_use_msg(&e))
}

#[cfg(windows)]
struct DirLock {
    file: Option<std::fs::File>,
    path: PathBuf,
}

#[cfg(windows)]
impl Drop for DirLock {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(windows)]
fn acquire_dir_lock(dir: &std::path::Path) -> anyhow::Result<DirLock> {
    use std::os::windows::fs::OpenOptionsExt;
    let path = dir.join(".winlux-download.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .map_err(|_| {
            anyhow::anyhow!(
                "Another WinLux window is already downloading into {}. Close it and try again.",
                dir.display()
            )
        })?;
    Ok(DirLock {
        file: Some(file),
        path,
    })
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn stream_sha256_verify(
    path: &std::path::Path,
    expected: &str,
    asset_label: &str,
    overall_start: f32,
    overall_end: f32,
    parts_done: usize,
    parts_total: usize,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<BundleDlEvent>,
) -> anyhow::Result<bool> {
    use std::io::{BufRead, BufReader, Read};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::AtomicU64;
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let file_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let escaped = path.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $fs = $null; $sha = $null\n\
         try {{\n\
           $fs = [System.IO.File]::OpenRead('{escaped}')\n\
           $total = [int64]$fs.Length\n\
           $sha = [System.Security.Cryptography.SHA256]::Create()\n\
           $buf = New-Object byte[] 4194304\n\
           $hashed = [int64]0\n\
           $sw = [System.Diagnostics.Stopwatch]::StartNew()\n\
           $lastEmit = [int64]-150\n\
           while (($n = $fs.Read($buf, 0, $buf.Length)) -gt 0) {{\n\
             [void]$sha.TransformBlock($buf, 0, $n, $buf, 0)\n\
             $hashed += $n\n\
             $ms = $sw.ElapsedMilliseconds\n\
             if (($ms - $lastEmit) -ge 120) {{\n\
               $lastEmit = $ms\n\
               [Console]::Out.WriteLine(\"PROGRESS:${{hashed}}:${{total}}\")\n\
               [Console]::Out.Flush()\n\
             }}\n\
           }}\n\
           [void]$sha.TransformFinalBlock($buf, 0, 0)\n\
           $hex = ([System.BitConverter]::ToString($sha.Hash) -replace '-', '').ToLower()\n\
           [Console]::Out.WriteLine(\"PROGRESS:${{hashed}}:${{total}}\")\n\
           [Console]::Out.WriteLine(\"HASH:$hex\")\n\
           [Console]::Out.Flush()\n\
         }} finally {{\n\
           if ($sha) {{ $sha.Dispose() }}\n\
           if ($fs) {{ $fs.Dispose() }}\n\
         }}"
    );

    let mut child = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| anyhow::anyhow!("Failed to run SHA-256 verifier: {e}"))?;

    let hashed_atomic = Arc::new(AtomicU64::new(0));
    let total_atomic = Arc::new(AtomicU64::new(file_size));
    let hash_result = Arc::new(std::sync::Mutex::new(String::new()));

    let h_ref = Arc::clone(&hashed_atomic);
    let t_ref = Arc::clone(&total_atomic);
    let r_ref = Arc::clone(&hash_result);
    let stdout_handle = child.stdout.take().map(|out| {
        thread::spawn(move || {
            let reader = BufReader::new(out);
            for line in reader.lines().map_while(Result::ok) {
                let tr = line.trim();
                if let Some(rest) = tr.strip_prefix("PROGRESS:") {
                    let mut p = rest.split(':');
                    if let Some(v) = p.next().and_then(|s| s.parse::<u64>().ok()) {
                        h_ref.store(v, Ordering::Relaxed);
                    }
                    if let Some(t) = p.next().and_then(|s| s.parse::<u64>().ok()) {
                        if t > 0 {
                            t_ref.store(t, Ordering::Relaxed);
                        }
                    }
                } else if let Some(hex) = tr.strip_prefix("HASH:") {
                    if let Ok(mut g) = r_ref.lock() {
                        *g = hex.trim().to_ascii_lowercase();
                    }
                }
            }
        })
    });

    let stderr_handle = child.stderr.take().map(|mut err| {
        thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        })
    });

    let mut last_bytes = 0u64;
    let mut last_time = Instant::now();
    let mut ema_bps = 0.0_f64;

    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_handle {
                let _ = h.join();
            }
            return Ok(false);
        }

        let done = hashed_atomic.load(Ordering::Relaxed);
        let tot = total_atomic.load(Ordering::Relaxed).max(1);
        let now = Instant::now();
        let dt = now.duration_since(last_time).as_secs_f64();
        if dt >= 0.15 {
            let inst = done.saturating_sub(last_bytes) as f64 / dt;
            ema_bps = if ema_bps <= 0.0 {
                inst
            } else {
                0.30 * inst + 0.70 * ema_bps
            };
            last_bytes = done;
            last_time = now;
        }
        let frac_local = (done as f32 / tot as f32).clamp(0.0, 1.0);
        let overall = overall_start + frac_local * (overall_end - overall_start);
        let eta = if ema_bps > 1024.0 && tot > done {
            Some(((tot - done) as f64 / ema_bps).ceil() as u64)
        } else {
            None
        };
        let _ = tx.send(BundleDlEvent::Progress(BundleDlStats {
            stage: BundleDlStage::Verifying,
            overall_frac: overall,
            downloaded_bytes: done,
            total_bytes: tot,
            speed_bps: ema_bps,
            eta_secs: eta,
            current_file: asset_label.to_string(),
            parts_done,
            parts_total,
            detail: format!("Verifying SHA-256 of {asset_label}..."),
        }));

        if child.try_wait()?.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    let status = child.wait()?;
    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let d = stderr.trim();
        anyhow::bail!(
            "{}",
            if d.is_empty() {
                format!("SHA-256 verification failed for {asset_label}")
            } else {
                d.to_string()
            }
        );
    }

    let actual = hash_result.lock().map(|g| g.clone()).unwrap_or_default();
    if actual.len() != 64 || !actual.chars().all(|c| c.is_ascii_hexdigit()) {
        anyhow::bail!("Could not compute valid SHA-256 hash for {asset_label}.");
    }
    if !actual.eq_ignore_ascii_case(expected) {
        let _ = remove_file_with_retry(path);
        anyhow::bail!(
            "SHA-256 mismatch for {asset_label}! Expected {}, got {}.",
            &expected[..12],
            &actual[..12]
        );
    }
    Ok(true)
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn stream_download_asset(
    url: &str,
    final_path: &std::path::Path,
    asset_name: &str,
    completed_before: u64,
    total_bundle_bytes: u64,
    parts_done: usize,
    parts_total: usize,
    detail: &str,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<BundleDlEvent>,
) -> anyhow::Result<Option<u64>> {
    use std::io::{BufRead, BufReader, Read};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::AtomicU64;
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let tmp_path = tmp_path_for(final_path);
    let backoffs = [3u64, 6, 10];
    let max_attempts = backoffs.len() + 1;

    for attempt in 0..max_attempts {
        if cancel.load(Ordering::Relaxed) {
            let _ = remove_file_with_retry(&tmp_path);
            return Ok(None);
        }
        if tmp_path.is_file() {
            clear_readonly(&tmp_path);
            let _ = remove_file_with_retry(&tmp_path);
        }

        let escaped_url = url.replace('\'', "''");
        let escaped_tmp = tmp_path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$ErrorActionPreference = 'Stop'\n\
             [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12\n\
             $req = [System.Net.HttpWebRequest]::Create('{escaped_url}')\n\
             $req.Method = 'GET'\n\
             $req.UserAgent = 'WinLux-ConverterDownloader'\n\
             $req.CachePolicy = [System.Net.Cache.RequestCacheLevel]::Reload\n\
             $req.Timeout = 30000\n\
             $req.ReadWriteTimeout = 60000\n\
             $req.AllowAutoRedirect = $true\n\
             $resp = $null; $in = $null; $out = $null\n\
             try {{\n\
               $resp = $req.GetResponse()\n\
               $total = [int64]$resp.ContentLength\n\
               $in = $resp.GetResponseStream()\n\
               $out = [System.IO.File]::Create('{escaped_tmp}')\n\
               $buf = New-Object byte[] 1048576\n\
               $written = [int64]0\n\
               $sw = [System.Diagnostics.Stopwatch]::StartNew()\n\
               $lastEmit = [int64]-150\n\
               while (($n = $in.Read($buf, 0, $buf.Length)) -gt 0) {{\n\
                 $out.Write($buf, 0, $n)\n\
                 $written += $n\n\
                 $ms = $sw.ElapsedMilliseconds\n\
                 if (($ms - $lastEmit) -ge 120) {{\n\
                   $lastEmit = $ms\n\
                   [Console]::Out.WriteLine(\"PROGRESS:${{written}}:${{total}}\")\n\
                   [Console]::Out.Flush()\n\
                 }}\n\
               }}\n\
               [Console]::Out.WriteLine(\"PROGRESS:${{written}}:${{total}}\")\n\
               [Console]::Out.Flush()\n\
             }} finally {{\n\
               if ($out) {{ $out.Dispose() }}\n\
               if ($in) {{ $in.Dispose() }}\n\
               if ($resp) {{ $resp.Close() }}\n\
             }}"
        );

        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| anyhow::anyhow!("Failed to launch PowerShell stream downloader: {e}"))?;

        let written_atomic = Arc::new(AtomicU64::new(0));
        let file_total_atomic = Arc::new(AtomicU64::new(0));
        let w_ref = Arc::clone(&written_atomic);
        let t_ref = Arc::clone(&file_total_atomic);
        let stdout_handle = child.stdout.take().map(|out| {
            thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(rest) = line.trim().strip_prefix("PROGRESS:") {
                        let mut p = rest.split(':');
                        if let Some(v) = p.next().and_then(|s| s.parse::<u64>().ok()) {
                            w_ref.store(v, Ordering::Relaxed);
                        }
                        if let Some(t) = p.next().and_then(|s| s.parse::<i64>().ok()) {
                            if t > 0 {
                                t_ref.store(t as u64, Ordering::Relaxed);
                            }
                        }
                    }
                }
            })
        });

        let stderr_handle = child.stderr.take().map(|mut err| {
            thread::spawn(move || {
                let mut s = String::new();
                let _ = err.read_to_string(&mut s);
                s
            })
        });

        let mut last_bytes = 0u64;
        let mut last_time = Instant::now();
        let mut ema_bps = 0.0_f64;

        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                let _ = remove_file_with_retry(&tmp_path);
                return Ok(None);
            }

            let cur_written = written_atomic.load(Ordering::Relaxed);
            let cur_file_total = file_total_atomic.load(Ordering::Relaxed);
            let agg_done = completed_before.saturating_add(cur_written);
            let agg_total = total_bundle_bytes.max(agg_done).max(cur_file_total);

            let now = Instant::now();
            let dt = now.duration_since(last_time).as_secs_f64();
            if dt >= 0.15 {
                let inst = cur_written.saturating_sub(last_bytes) as f64 / dt;
                ema_bps = if ema_bps <= 0.0 {
                    inst
                } else {
                    0.25 * inst + 0.75 * ema_bps
                };
                last_bytes = cur_written;
                last_time = now;
            }

            let dl_ratio = if agg_total > 0 {
                (agg_done as f32 / agg_total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let overall_frac = 0.03 + dl_ratio * 0.87;
            let eta_secs = if ema_bps > 1024.0 && agg_total > agg_done {
                Some(((agg_total - agg_done) as f64 / ema_bps).ceil() as u64)
            } else {
                None
            };

            let _ = tx.send(BundleDlEvent::Progress(BundleDlStats {
                stage: BundleDlStage::Downloading,
                overall_frac,
                downloaded_bytes: agg_done,
                total_bytes: agg_total,
                speed_bps: ema_bps,
                eta_secs,
                current_file: asset_name.to_string(),
                parts_done,
                parts_total,
                detail: detail.to_string(),
            }));

            if child.try_wait()?.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }

        let status = child.wait()?;
        if let Some(h) = stdout_handle {
            let _ = h.join();
        }
        let stderr = stderr_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();

        if status.success() {
            promote_file(&tmp_path, final_path)?;
            let final_size = std::fs::metadata(final_path).map(|m| m.len()).unwrap_or(0);
            return Ok(Some(final_size));
        }

        let _ = remove_file_with_retry(&tmp_path);
        if attempt < backoffs.len() && is_transient_http_error(&stderr) {
            let retry_frac = if total_bundle_bytes > 0 {
                0.03 + (completed_before as f32 / total_bundle_bytes as f32).clamp(0.0, 1.0) * 0.87
            } else {
                0.05
            };
            let _ = tx.send(BundleDlEvent::Progress(BundleDlStats {
                stage: BundleDlStage::Connecting,
                overall_frac: retry_frac,
                downloaded_bytes: completed_before,
                total_bytes: total_bundle_bytes,
                speed_bps: 0.0,
                eta_secs: None,
                current_file: asset_name.to_string(),
                parts_done,
                parts_total,
                detail: format!(
                    "Server is publishing update — retrying {asset_name} (attempt {}/{max_attempts})...",
                    attempt + 2
                ),
            }));
            let total_wait_ms = backoffs[attempt] * 1000;
            let mut waited_ms = 0u64;
            while waited_ms < total_wait_ms {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                thread::sleep(Duration::from_millis(200));
                waited_ms += 200;
            }
            continue;
        }

        let cleaned = clean_ps_download_error(&stderr);
        anyhow::bail!(
            "{}",
            if cleaned.is_empty() {
                format!("Failed downloading {asset_name}.")
            } else {
                cleaned
            }
        );
    }

    anyhow::bail!("Failed downloading {asset_name}.")
}

#[cfg(windows)]
fn download_converter_windows(
    dest_dir: &PathBuf,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<BundleDlEvent>,
    force_reinstall: bool,
) -> anyhow::Result<bool> {
    use std::time::Instant;

    let started = Instant::now();
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| anyhow::anyhow!("Create converter cache dir {}: {e}", dest_dir.display()))?;
    let _dir_lock = acquire_dir_lock(dest_dir)?;

    let _ = tx.send(BundleDlEvent::Progress(BundleDlStats {
        stage: BundleDlStage::Connecting,
        overall_frac: 0.01,
        downloaded_bytes: 0,
        total_bytes: 0,
        speed_bps: 0.0,
        eta_secs: None,
        current_file: CONVERTER_TAG.to_string(),
        parts_done: 0,
        parts_total: 3,
        detail: if force_reinstall {
            "Fetching latest WinLux Converter (force reinstall)...".to_string()
        } else {
            "Connecting to WinLux Universal Converter release...".to_string()
        },
    }));

    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }

    let base_dl = format!("https://github.com/{GITHUB_REPO}/releases/download/{CONVERTER_TAG}");
    let sums_text = fetch_utf8_url(&format!("{base_dl}/SHA256SUMS.txt")).map_err(|err| {
        anyhow::anyhow!(
            "Failed fetching {CONVERTER_TAG}/SHA256SUMS.txt ({err:#}). Check internet/firewall access to release-assets.githubusercontent.com and your system clock."
        )
    })?;
    let _ = std::fs::write(dest_dir.join("SHA256SUMS.txt"), sums_text.as_bytes());

    let mut assets: Vec<&str> = vec![
        "vmlinuz-converter",
        "initramfs-converter.img",
        "winlux-grubx64.efi",
    ];
    for sb_name in ["shimx64.efi", "mmx64.efi", "winlux-mok.cer"] {
        if crate::updater::parse_sha256_for_asset(&sums_text, sb_name).is_some() {
            assets.push(sb_name);
        }
    }
    let url_pairs: Vec<(String, String)> = assets
        .iter()
        .map(|n| ((*n).to_string(), format!("{base_dl}/{n}")))
        .collect();
    let size_map = fetch_asset_sizes(&url_pairs);
    let total_bytes: u64 = assets
        .iter()
        .filter_map(|n| size_map.get(*n).copied())
        .sum();

    let mut completed_bytes: u64 = 0;
    let parts_total = assets.len();

    for (idx, asset_name) in assets.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let url = format!("{base_dl}/{asset_name}");
        let target_path = dest_dir.join(asset_name);
        let exp_hash = crate::updater::parse_sha256_for_asset(&sums_text, asset_name);
        let exp_sz = size_map.get(*asset_name).copied().unwrap_or(0);
        let progress_frac = if total_bytes > 0 {
            0.03 + (completed_bytes as f32 / total_bytes as f32) * 0.87
        } else {
            0.05
        };

        let mut skip = false;
        let leftover_tmp = tmp_path_for(&target_path);
        if force_reinstall {
            if leftover_tmp.is_file() {
                let _ = remove_file_with_retry(&leftover_tmp);
            }
        } else if leftover_tmp.is_file() {
            let tmp_sz = std::fs::metadata(&leftover_tmp).map(|m| m.len()).unwrap_or(0);
            if exp_sz > 0 && tmp_sz == exp_sz {
                if let Some(ref h) = exp_hash {
                    if let Ok(true) = stream_sha256_verify(
                        &leftover_tmp,
                        h,
                        asset_name,
                        progress_frac,
                        progress_frac,
                        idx,
                        parts_total,
                        cancel,
                        tx,
                    ) {
                        promote_file(&leftover_tmp, &target_path)?;
                        completed_bytes = completed_bytes.saturating_add(tmp_sz);
                        skip = true;
                    } else if cancel.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                }
            }
            if !skip {
                let _ = remove_file_with_retry(&leftover_tmp);
            }
        }

        if !force_reinstall && !skip && target_path.is_file() {
            let local_sz = std::fs::metadata(&target_path).map(|m| m.len()).unwrap_or(0);
            if exp_sz == 0 || local_sz == exp_sz {
                if let Some(ref h) = exp_hash {
                    if let Ok(true) = stream_sha256_verify(
                        &target_path,
                        h,
                        asset_name,
                        progress_frac,
                        progress_frac,
                        idx,
                        parts_total,
                        cancel,
                        tx,
                    ) {
                        completed_bytes = completed_bytes.saturating_add(local_sz);
                        skip = true;
                    } else if cancel.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                }
            }
        }

        if !skip {
            if target_path.exists() {
                if let Err(e) = remove_file_with_retry(&target_path) {
                    anyhow::bail!(
                        "{} is in use by another program ({e}). Close any other WinLux window and try again.",
                        target_path.display()
                    );
                }
            }
            let detail = format!("Downloading {asset_name} ({}/{parts_total})...", idx + 1);
            let Some(got) = stream_download_asset(
                &url,
                &target_path,
                asset_name,
                completed_bytes,
                total_bytes.max(completed_bytes),
                idx,
                parts_total,
                &detail,
                cancel,
                tx,
            )?
            else {
                return Ok(false);
            };
            completed_bytes = completed_bytes.saturating_add(got);

            if let Some(ref h) = exp_hash {
                let v_start = 0.90 + (idx as f32 / parts_total as f32) * 0.09;
                let v_end = 0.90 + ((idx + 1) as f32 / parts_total as f32) * 0.09;
                if !stream_sha256_verify(
                    &target_path,
                    h,
                    asset_name,
                    v_start,
                    v_end,
                    idx + 1,
                    parts_total,
                    cancel,
                    tx,
                )? {
                    return Ok(false);
                }
            }
        }
    }

    let final_total = total_bytes.max(completed_bytes);
    let _ = tx.send(BundleDlEvent::Progress(BundleDlStats {
        stage: BundleDlStage::Ready,
        overall_frac: 1.0,
        downloaded_bytes: final_total,
        total_bytes: final_total,
        speed_bps: 0.0,
        eta_secs: Some(0),
        current_file: "WinLux Converter".to_string(),
        parts_done: parts_total,
        parts_total,
        detail: "WinLux Universal ISO Converter verified and cached!".to_string(),
    }));
    let _ = tx.send(BundleDlEvent::Finished {
        dir: dest_dir.clone(),
        total_bytes: final_total,
        elapsed_secs: started.elapsed().as_secs_f64(),
    });
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_helpers_display_clean_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KiB");
        assert_eq!(format_bytes(15 * 1024 * 1024), "15.0 MiB");
        assert_eq!(
            format_bytes(2 * 1024 * 1024 * 1024 + 512 * 1024 * 1024),
            "2.50 GiB"
        );
        assert_eq!(format_speed(0.0), "--");
        assert_eq!(format_speed(850_000.0), "850 KB/s");
        assert_eq!(format_speed(42_600_000.0), "42.6 MB/s");
        assert_eq!(format_eta(0), "< 1s");
        assert_eq!(format_eta(28), "28s");
        assert_eq!(format_eta(134), "2m 14s");
        assert_eq!(format_eta(3905), "1h 05m");
    }

    #[test]
    fn compare_converter_sums_detects_matching_and_changed_hashes() {
        let a = "1111111111111111111111111111111111111111111111111111111111111111  vmlinuz-converter\n\
                 2222222222222222222222222222222222222222222222222222222222222222  initramfs-converter.img\n\
                 3333333333333333333333333333333333333333333333333333333333333333  winlux-grubx64.efi\n";
        let b = "1111111111111111111111111111111111111111111111111111111111111111  vmlinuz-converter\n\
                 4444444444444444444444444444444444444444444444444444444444444444  initramfs-converter.img\n\
                 3333333333333333333333333333333333333333333333333333333333333333  winlux-grubx64.efi\n";
        let c = "1111111111111111111111111111111111111111111111111111111111111111  vmlinuz-converter\n\
                 2222222222222222222222222222222222222222222222222222222222222222  initramfs-converter.img\n\
                 3333333333333333333333333333333333333333333333333333333333333333  winlux-grubx64.efi\n\
                 5555555555555555555555555555555555555555555555555555555555555555  shimx64.efi\n\
                 6666666666666666666666666666666666666666666666666666666666666666  mmx64.efi\n\
                 7777777777777777777777777777777777777777777777777777777777777777  winlux-mok.cer\n";
        assert!(compare_converter_sums(a, a));
        assert!(!compare_converter_sums(a, b));
        assert!(!compare_converter_sums("", a));
        // Old 3-file local manifest must trigger UpdateAvailable when remote adds Secure Boot assets
        assert!(!compare_converter_sums(a, c));
        assert!(compare_converter_sums(c, c));
    }

    #[test]
    fn clean_ps_download_error_strips_boilerplate() {
        let raw = "Exception calling \"GetResponse\" with \"0\" argument(s): \"The remote server returned an error: (404) Not Found.\"\n\
                   At line:12 char:1\n\
                   + $resp = $req.GetResponse()\n\
                   + ~~~~~~~~~~~~~~~~~~~~~~~~~~\n\
                       + CategoryInfo          : NotSpecified: (:) [], ParentContainsErrorRecordException\n\
                       + FullyQualifiedErrorId : WebException";
        assert_eq!(
            clean_ps_download_error(raw),
            "Exception calling \"GetResponse\" with \"0\" argument(s): \"The remote server returned an error: (404) Not Found.\""
        );
        assert!(is_transient_http_error(raw));
        assert!(is_transient_http_error("The remote server returned an error: (503) Server Unavailable."));
        assert!(is_transient_http_error("The operation has timed out."));
        assert!(is_transient_http_error("The underlying connection was closed: An unexpected error occurred."));
        assert!(!is_transient_http_error("Access is denied. (os error 5)"));
    }

    #[cfg(windows)]
    #[test]
    #[ignore]
    fn live_converter_download_and_sha256_verify() {
        let dir = std::env::temp_dir().join("winlux-converter-live-test");
        let _ = std::fs::remove_dir_all(&dir);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let ok = download_converter_windows(&dir, &cancel, &tx, true).expect("converter download failed");
        assert!(ok, "converter download was cancelled");
        let mut progress_count = 0usize;
        let mut finished = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                BundleDlEvent::Progress(_) => progress_count += 1,
                BundleDlEvent::Finished { total_bytes, .. } => {
                    println!("Finished total_bytes={total_bytes}");
                    finished = true;
                }
                BundleDlEvent::Failed(e) => panic!("unexpected failure: {e}"),
                BundleDlEvent::Cancelled => panic!("unexpected cancel"),
            }
        }
        println!("progress_events={progress_count}");
        assert!(finished);
        assert!(progress_count > 0);
        for name in ["vmlinuz-converter", "initramfs-converter.img", "winlux-grubx64.efi"] {
            let len = std::fs::metadata(dir.join(name)).expect("asset missing").len();
            println!("verified {name}: {len} bytes");
            assert!(len > 1_000_000);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
