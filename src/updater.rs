//! GitHub Releases update checker, SHA-256 verifier, and atomic Windows self-updater.

use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use ring::digest::{SHA256, digest};

use crate::json::{self, Value};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/torysuper/zheye/releases";
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/torysuper/zheye/releases/latest";
#[allow(dead_code)]
pub const WINDOWS_EXE_ASSET: &str = "zheye-windows-x64.exe";
#[allow(dead_code)]
pub const MACOS_ZIP_ASSET: &str = "zheye-macos.zip";
pub const CHECKSUMS_ASSET: &str = "SHA256SUMS.txt";

#[cfg(windows)]
pub const PLATFORM_ASSET: &str = WINDOWS_EXE_ASSET;
#[cfg(target_os = "macos")]
pub const PLATFORM_ASSET: &str = MACOS_ZIP_ASSET;
#[cfg(not(any(windows, target_os = "macos")))]
pub const PLATFORM_ASSET: &str = "";

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub version: String,
    pub html_url: String,
    pub asset_url: Option<String>,
    pub asset_size: u64,
    pub sums_url: Option<String>,
}

#[derive(Clone, Debug)]
pub enum UpdateCheck {
    UpToDate,
    Available(ReleaseInfo),
}

#[derive(Default)]
pub struct DownloadProgress {
    pub downloaded: AtomicU64,
    pub total: AtomicU64,
}

impl DownloadProgress {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn snapshot(&self) -> (u64, u64) {
        (
            self.downloaded.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }
}

/// Returns `true` if the current running instance supports in-place one-click replacement
/// (always `true` on Windows; `true` on macOS when running from a `.app` bundle).
pub fn supports_in_place_update() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(target_os = "macos")]
    {
        current_macos_app_bundle().is_some()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
fn current_macos_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let macos_dir = exe.parent()?;
    if macos_dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    app_dir
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        .then(|| app_dir.to_path_buf())
}

/// Removes any leftover `.old` backup created during a previous in-place self-update.
pub fn cleanup_old_executable() {
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        let old = old_exe_path(&exe);
        if old.exists() && std::fs::remove_file(&old).is_err() {
            std::thread::spawn(move || {
                for _ in 0..6 {
                    std::thread::sleep(Duration::from_millis(250));
                    if !old.exists() || std::fs::remove_file(&old).is_ok() {
                        break;
                    }
                }
            });
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(app) = current_macos_app_bundle() {
        let old = old_exe_path(&app);
        if old.exists() {
            let _ = std::fs::remove_dir_all(&old);
        }
    }
}

pub fn open_release_page(url: &str) {
    let target = if url.starts_with("https://github.com/") {
        url
    } else {
        RELEASES_PAGE_URL
    };
    #[cfg(windows)]
    {
        use std::ptr::null;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let op = crate::win::wide("open");
        let u = crate::win::wide(target);
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                u.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(target).spawn();
    }
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let (core, pre) = match trimmed.split_once('-') {
        Some((c, p)) => (c, !p.is_empty()),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, !pre))
}

/// Returns `true` strictly when `remote_tag` represents a newer semantic version than `current`.
pub fn is_newer_version(current: &str, remote_tag: &str) -> bool {
    let (Some(cur), Some(rem)) = (parse_semver(current), parse_semver(remote_tag)) else {
        return false;
    };
    rem > cur
}

fn is_trusted_release_url(raw: &str, allow_loopback: bool) -> Result<url::Url> {
    let u = url::Url::parse(raw).context("更新地址格式无效")?;
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if allow_loopback && u.scheme() == "http" && matches!(host.as_str(), "127.0.0.1" | "localhost")
    {
        return Ok(u);
    }
    let trusted_host = matches!(
        host.as_str(),
        "api.github.com"
            | "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
    );
    if u.scheme() != "https" || !trusted_host {
        bail!("更新地址不受信任");
    }
    Ok(u)
}

fn http_get_bytes(
    url_str: &str,
    accept: &str,
    timeout_secs: u32,
    max_bytes: usize,
    allow_loopback: bool,
    on_progress: Option<&dyn Fn(u64, u64)>,
) -> Result<(u16, Vec<u8>)> {
    let url = is_trusted_release_url(url_str, allow_loopback)?;
    #[cfg(windows)]
    {
        let headers = vec![
            ("User-Agent", format!("Zheye/{CURRENT_VERSION}")),
            ("Accept", accept.to_owned()),
        ];
        crate::win::ai::http_get_redirectable(&url, &headers, timeout_secs, max_bytes, on_progress)
    }
    #[cfg(not(windows))]
    {
        let out = Command::new("/usr/bin/curl")
            .args([
                "-fsSL",
                "--max-time",
                &timeout_secs.clamp(10, 600).to_string(),
                "-H",
                &format!("User-Agent: Zheye/{CURRENT_VERSION}"),
                "-H",
                &format!("Accept: {accept}"),
                url.as_str(),
            ])
            .output()
            .context("无法调用 curl 检查或下载更新")?;
        if !out.status.success() {
            bail!("请求 GitHub Release 失败");
        }
        if out.stdout.len() > max_bytes {
            bail!("响应体积过大");
        }
        if let Some(cb) = on_progress {
            let len = out.stdout.len() as u64;
            cb(len, len);
        }
        Ok((200, out.stdout))
    }
}

pub fn check_latest_release() -> Result<UpdateCheck> {
    check_latest_release_from(LATEST_RELEASE_API, CURRENT_VERSION, false)
}

fn check_latest_release_from(
    api_url: &str,
    current_version: &str,
    allow_loopback: bool,
) -> Result<UpdateCheck> {
    let (status, body) = http_get_bytes(
        api_url,
        "application/vnd.github+json",
        15,
        2 * 1024 * 1024,
        allow_loopback,
        None,
    )?;
    // 404 on `/releases/latest` simply means no GitHub Release has been published yet.
    if status == 404 {
        return Ok(UpdateCheck::UpToDate);
    }
    if status == 403 || status == 429 {
        bail!("GitHub 接口访问受限（{status}），请稍后再试");
    }
    if !(200..300).contains(&status) {
        bail!("检查更新失败（HTTP {status}）");
    }
    let text = std::str::from_utf8(&body).context("更新响应编码无效")?;
    let root = json::parse(text).map_err(|e| anyhow::anyhow!("解析版本信息失败：{e}"))?;

    if root.get("draft").and_then(Value::as_bool) == Some(true) {
        return Ok(UpdateCheck::UpToDate);
    }
    let tag = root
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if tag.is_empty() || !is_newer_version(current_version, tag) {
        return Ok(UpdateCheck::UpToDate);
    }

    let html_url = root
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|u| u.starts_with("https://github.com/"))
        .unwrap_or(RELEASES_PAGE_URL)
        .to_owned();

    let mut asset_url = None;
    let mut asset_size = 0u64;
    let mut sums_url = None;

    if let Some(assets) = root.get("assets").and_then(Value::as_array) {
        for asset in assets {
            let Some(name) = asset.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(dl) = asset.get("browser_download_url").and_then(Value::as_str) else {
                continue;
            };
            if is_trusted_release_url(dl, allow_loopback).is_err() {
                continue;
            }
            if !PLATFORM_ASSET.is_empty() && name.eq_ignore_ascii_case(PLATFORM_ASSET) {
                asset_url = Some(dl.to_owned());
                asset_size = asset
                    .get("size")
                    .and_then(Value::as_f64)
                    .map(|n| n.max(0.0) as u64)
                    .unwrap_or(0);
            } else if name.eq_ignore_ascii_case(CHECKSUMS_ASSET) {
                sums_url = Some(dl.to_owned());
            }
        }
    }

    Ok(UpdateCheck::Available(ReleaseInfo {
        version: tag.trim_start_matches(['v', 'V']).to_owned(),
        html_url,
        asset_url,
        asset_size,
        sums_url,
    }))
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
        if hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && base.eq_ignore_ascii_case(asset_name)
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let d = digest(&SHA256, bytes);
    let mut out = String::with_capacity(64);
    for b in d.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn new_exe_path(exe: &Path) -> PathBuf {
    let mut os = exe.as_os_str().to_os_string();
    os.push(".new");
    PathBuf::from(os)
}

fn old_exe_path(exe: &Path) -> PathBuf {
    let mut os = exe.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

pub enum ApplyOutcome {
    ReplacedInPlace(PathBuf),
    ElevatedHelperLaunched,
}

/// Atomically swaps `target_exe` with `verified_bytes` (`target -> .old`, `.new -> target`),
/// rolling back cleanly if the final rename fails.
#[cfg(any(windows, test))]
pub fn replace_executable_at(target_exe: &Path, verified_bytes: &[u8]) -> std::io::Result<()> {
    let staged = new_exe_path(target_exe);
    let backup = old_exe_path(target_exe);
    {
        let mut f = File::create(&staged)?;
        f.write_all(verified_bytes)?;
        f.sync_all()?;
    }
    let _ = std::fs::remove_file(&backup);
    if let Err(e) = std::fs::rename(target_exe, &backup) {
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&staged, target_exe) {
        let _ = std::fs::rename(&backup, target_exe);
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }
    Ok(())
}

pub fn download_verify_and_apply(
    info: &ReleaseInfo,
    progress: &DownloadProgress,
) -> Result<ApplyOutcome> {
    #[cfg(windows)]
    {
        return download_verify_and_apply_windows(info, progress, &std::env::current_exe()?, false);
    }
    #[cfg(target_os = "macos")]
    {
        let bundle = current_macos_app_bundle()
            .context("当前并非从 折页.app 运行，请前往下载页手动下载更新")?;
        return download_verify_and_apply_macos(info, progress, &bundle, false);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (info, progress);
        bail!("当前平台暂不支持自动更新，请前往下载页手动下载")
    }
}

fn fetch_verified_asset(
    info: &ReleaseInfo,
    asset_name: &str,
    progress: &DownloadProgress,
    allow_loopback: bool,
) -> Result<Vec<u8>> {
    let asset_url = info
        .asset_url
        .as_deref()
        .context("该版本未提供当前系统的更新包，请前往下载页手动下载")?;
    let sums_url = info
        .sums_url
        .as_deref()
        .context("该版本缺少 SHA256SUMS.txt 校验文件，已停止自动更新")?;

    let (s_status, s_body) = http_get_bytes(
        sums_url,
        "text/plain",
        20,
        512 * 1024,
        allow_loopback,
        None,
    )?;
    if !(200..300).contains(&s_status) {
        bail!("下载校验文件失败（HTTP {s_status}）");
    }
    let sums_text = std::str::from_utf8(&s_body).context("校验文件格式无效")?;
    let expected_hash = parse_sha256_for_asset(sums_text, asset_name)
        .context("SHA256SUMS.txt 中未找到当前系统安装包校验值")?;

    if info.asset_size > 0 {
        progress.total.store(info.asset_size, Ordering::Relaxed);
    }
    let hint_size = info.asset_size;
    let cb = |done: u64, total: u64| {
        progress.downloaded.store(done, Ordering::Relaxed);
        if total > 0 {
            progress.total.store(total, Ordering::Relaxed);
        } else if hint_size > 0 {
            progress.total.store(hint_size, Ordering::Relaxed);
        }
    };
    let (e_status, bytes) = http_get_bytes(
        asset_url,
        "application/octet-stream",
        300,
        128 * 1024 * 1024,
        allow_loopback,
        Some(&cb),
    )?;
    if !(200..300).contains(&e_status) {
        bail!("下载更新包失败（HTTP {e_status}）");
    }
    let actual_hash = sha256_hex(&bytes);
    if actual_hash != expected_hash {
        bail!("更新包 SHA-256 校验不一致，已取消安装");
    }
    Ok(bytes)
}

#[cfg(windows)]
fn download_verify_and_apply_windows(
    info: &ReleaseInfo,
    progress: &DownloadProgress,
    current_exe: &Path,
    allow_loopback: bool,
) -> Result<ApplyOutcome> {
    let exe_bytes = fetch_verified_asset(info, WINDOWS_EXE_ASSET, progress, allow_loopback)?;
    if exe_bytes.len() < 4096 || &exe_bytes[0..2] != b"MZ" {
        bail!("下载的更新包不是有效的 Windows 可执行文件");
    }
    match replace_executable_at(current_exe, &exe_bytes) {
        Ok(()) => Ok(ApplyOutcome::ReplacedInPlace(current_exe.to_path_buf())),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            launch_elevated_replace(current_exe, &exe_bytes)?;
            Ok(ApplyOutcome::ElevatedHelperLaunched)
        }
        Err(err) => bail!("替换程序文件失败：{err}"),
    }
}

#[cfg(target_os = "macos")]
fn download_verify_and_apply_macos(
    info: &ReleaseInfo,
    progress: &DownloadProgress,
    target_bundle: &Path,
    allow_loopback: bool,
) -> Result<ApplyOutcome> {
    let zip_bytes = fetch_verified_asset(info, MACOS_ZIP_ASSET, progress, allow_loopback)?;
    if zip_bytes.len() < 1024 || &zip_bytes[0..2] != b"PK" {
        bail!("下载的更新包不是有效的 macOS 压缩包");
    }
    let stage_root = tempfile::Builder::new()
        .prefix("zheye-macos-update-")
        .tempdir()
        .context("无法创建临时解压目录")?;
    let zip_path = stage_root.path().join(MACOS_ZIP_ASSET);
    std::fs::write(&zip_path, &zip_bytes).context("无法写入更新压缩包")?;

    let extract_dir = stage_root.path().join("extracted");
    std::fs::create_dir_all(&extract_dir)?;
    let status = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(&zip_path)
        .arg(&extract_dir)
        .status()
        .context("无法调用 ditto 解压更新包")?;
    if !status.success() {
        bail!("解压 macOS 更新包失败");
    }

    let new_app = std::fs::read_dir(&extract_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        })
        .context("更新包中未找到 .app 应用包")?;
    if !new_app.join("Contents/MacOS/zheye").is_file() {
        bail!("更新包中的 折页.app 结构不完整");
    }
    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&new_app)
        .status();

    let backup = old_exe_path(target_bundle);
    let _ = std::fs::remove_dir_all(&backup);
    match std::fs::rename(target_bundle, &backup) {
        Ok(()) => {
            if let Err(err) = std::fs::rename(&new_app, target_bundle) {
                // Cross-filesystem `/tmp` -> `/Applications`: fall back to `ditto` copy, then roll back on failure.
                let copy_ok = Command::new("/usr/bin/ditto")
                    .arg(&new_app)
                    .arg(target_bundle)
                    .status()
                    .is_ok_and(|s| s.success());
                if !copy_ok {
                    let _ = std::fs::remove_dir_all(target_bundle);
                    let _ = std::fs::rename(&backup, target_bundle);
                    bail!("写入新版本 折页.app 失败：{err}");
                }
            }
            let _ = std::fs::remove_dir_all(&backup);
            Ok(ApplyOutcome::ReplacedInPlace(target_bundle.to_path_buf()))
        }
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            // Keep extracted app in a persistent temp path so elevated helper can move & relaunch it.
            let kept = stage_root.keep();
            let staged_app = kept.join("extracted").join(
                new_app
                    .file_name()
                    .unwrap_or_else(|| std::ffi::OsStr::new("折页.app")),
            );
            launch_macos_elevated_replace(&staged_app, target_bundle, &kept)?;
            Ok(ApplyOutcome::ElevatedHelperLaunched)
        }
        Err(err) => bail!("替换 折页.app 失败：{err}"),
    }
}

#[cfg(target_os = "macos")]
fn launch_macos_elevated_replace(
    staged_app: &Path,
    target_bundle: &Path,
    temp_root: &Path,
) -> Result<()> {
    let sh_quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
    let shell_cmd = format!(
        "rm -rf {dst} && ditto {src} {dst} && rm -rf {tmp}",
        dst = sh_quote(target_bundle),
        src = sh_quote(staged_app),
        tmp = sh_quote(temp_root),
    );
    let osa_escaped = shell_cmd.replace('\\', "\\\\").replace('"', "\\\"");
    let status = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(format!(
            "do shell script \"{osa_escaped}\" with administrator privileges"
        ))
        .status()
        .context("无法请求管理员权限更新 折页.app")?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(temp_root);
        bail!("未授予管理员权限，已取消更新");
    }
    spawn_restarted_executable(target_bundle)?;
    Ok(())
}

#[cfg(windows)]
fn launch_elevated_replace(target_exe: &Path, verified_bytes: &[u8]) -> Result<()> {
    use std::ptr::null;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let pid = std::process::id();
    let temp_exe = std::env::temp_dir().join(format!("zheye-update-{pid}.exe"));
    {
        let mut f = File::create(&temp_exe).context("无法写入临时更新文件")?;
        f.write_all(verified_bytes)?;
        f.sync_all()?;
    }
    let src = temp_exe.to_string_lossy().replace('\'', "''");
    let dst = target_exe.to_string_lossy().replace('\'', "''");
    let script = format!(
        "-NoProfile -NonInteractive -WindowStyle Hidden -Command \"\
         for ($i=0; $i -lt 30; $i++) {{ if (-not (Get-Process -Id {pid} -ErrorAction SilentlyContinue)) {{ break }}; Start-Sleep -Milliseconds 200 }}; \
         Move-Item -LiteralPath '{src}' -Destination '{dst}' -Force; \
         Start-Process -FilePath '{dst}'\""
    );
    let verb = crate::win::wide("runas");
    let file = crate::win::wide("powershell.exe");
    let params = crate::win::wide(&script);
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            null(),
            SW_HIDE,
        )
    } as usize;
    if rc <= 32 {
        let _ = std::fs::remove_file(&temp_exe);
        bail!("需要管理员权限才能更新此目录下的折页，请确认授权或移至普通目录");
    }
    Ok(())
}

pub fn spawn_restarted_executable(target: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    if target
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
    {
        Command::new("/usr/bin/open")
            .arg("-n")
            .arg(target)
            .spawn()
            .context("启动新版 折页.app 失败")?;
        return Ok(());
    }
    Command::new(target).spawn().context("启动新版本失败")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prereleases() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("0.2.0-rc.1", "v0.2.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.2.0", "v0.2.0-beta.1"));
    }

    #[test]
    fn parses_sha256sums_standard_and_binary_formats() {
        let hash = "a".repeat(64);
        let sums = format!(
            "# comment\n\
             {hash}  *dist/zheye-windows-x64.exe\n\
             {}  zheye-macos.zip\n",
            "b".repeat(64)
        );
        assert_eq!(
            parse_sha256_for_asset(&sums, WINDOWS_EXE_ASSET).as_deref(),
            Some(hash.as_str())
        );
        assert!(parse_sha256_for_asset(&sums, "nonexistent.exe").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn loopback_end_to_end_check_verify_and_atomic_self_replace() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let mut fake_new_exe = b"MZ".to_vec();
        fake_new_exe.extend_from_slice(&vec![0x90u8; 8192]);
        let expected_sha = sha256_hex(&fake_new_exe);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let sums_body = format!("{expected_sha}  {WINDOWS_EXE_ASSET}\n");
        let api_body = format!(
            r#"{{"tag_name":"v9.9.0","draft":false,"html_url":"https://github.com/torysuper/zheye/releases/tag/v9.9.0","assets":[{{"name":"{WINDOWS_EXE_ASSET}","size":{},"browser_download_url":"http://{addr}/dl/{WINDOWS_EXE_ASSET}"}},{{"name":"{CHECKSUMS_ASSET}","size":{},"browser_download_url":"http://{addr}/dl/{CHECKSUMS_ASSET}"}}]}}"#,
            fake_new_exe.len(),
            sums_body.len()
        );
        let exe_payload = fake_new_exe.clone();

        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (ctype, body): (&str, &[u8]) = if first_line.contains("/latest") {
                    ("application/json", api_body.as_bytes())
                } else if first_line.contains(CHECKSUMS_ASSET) {
                    ("text/plain", sums_body.as_bytes())
                } else {
                    ("application/octet-stream", exe_payload.as_slice())
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
                stream.flush().unwrap();
            }
        });

        let check =
            check_latest_release_from(&format!("http://{addr}/latest"), "0.1.0", true).unwrap();
        let UpdateCheck::Available(info) = check else {
            panic!("expected Available update");
        };
        assert_eq!(info.version, "9.9.0");

        let dir = tempfile::tempdir().unwrap();
        let target_exe = dir.path().join("zheye.exe");
        std::fs::write(&target_exe, b"MZ-old-binary").unwrap();

        let prog = DownloadProgress::new();
        let outcome =
            download_verify_and_apply_windows(&info, &prog, &target_exe, true).unwrap();
        server.join().unwrap();

        assert!(matches!(outcome, ApplyOutcome::ReplacedInPlace(_)));
        assert_eq!(std::fs::read(&target_exe).unwrap(), fake_new_exe);
        assert_eq!(
            std::fs::read(old_exe_path(&target_exe)).unwrap(),
            b"MZ-old-binary"
        );
    }
}
