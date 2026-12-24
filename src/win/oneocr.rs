//! Optional dynamic loader for Windows 11 Snipping Tool's OneOCR runtime
//! (`oneocr.dll` + `oneocr.onemodel` + `onnxruntime.dll`).
//!
//! No Microsoft binaries are bundled or distributed. When the user enables the
//! experimental toggle and places their own local copies into `<exe_dir>\ocr\`,
//! this module loads them dynamically via `LoadLibraryExW` and converts the
//! recognized quads into `OcrOverlay`.

use std::{
    ffi::{CStr, CString, c_char, c_void},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
    sync::Mutex,
};

use anyhow::{Result, bail};
use eframe::egui::{Pos2, Rect, pos2, vec2};
use image::RgbaImage;
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, FreeLibrary, HMODULE},
    Storage::FileSystem::GetShortPathNameW,
    System::{
        LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW},
        Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
            RegGetValueW, RegOpenKeyExW,
        },
    },
};

use super::ocr::{OcrLine, OcrOverlay, OcrWord};

const REQUIRED_FILES: [&str; 3] = ["oneocr.dll", "oneocr.onemodel", "onnxruntime.dll"];
const MODEL_KEY: &[u8] = b"kj)TGtrK>f]b[Piow.gU+nC@s\"\"\"\"\"\"4\0";

#[derive(Clone, Debug)]
pub enum OneOcrStatus {
    Ready(PathBuf),
    Missing {
        dir: PathBuf,
        missing: Vec<&'static str>,
    },
}

/// Primary directory where users drop `oneocr.dll`, `oneocr.onemodel`, and `onnxruntime.dll`.
pub fn ocr_dir() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ocr")
}

/// Fallback directory in local app data when `<exe_dir>\ocr\` is not writable.
fn data_ocr_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("io", "Zheye", "折页")
        .map(|d| d.data_local_dir().join("ocr"))
}

fn has_all_files(dir: &Path) -> bool {
    REQUIRED_FILES.iter().all(|f| dir.join(f).is_file())
}

/// Checks `<exe_dir>\ocr\`, `<exe_dir>\`, and `<data_local_dir>\ocr\`.
pub fn status() -> OneOcrStatus {
    let primary = ocr_dir();
    if has_all_files(&primary) {
        return OneOcrStatus::Ready(primary);
    }
    if let Some(parent) = primary.parent()
        && has_all_files(parent)
    {
        return OneOcrStatus::Ready(parent.to_path_buf());
    }
    if let Some(data_dir) = data_ocr_dir()
        && has_all_files(&data_dir)
    {
        return OneOcrStatus::Ready(data_dir);
    }
    let missing = REQUIRED_FILES
        .iter()
        .copied()
        .filter(|f| !primary.join(f).is_file())
        .collect();
    OneOcrStatus::Missing {
        dir: primary,
        missing,
    }
}

fn find_snipping_tool_via_registry() -> Option<PathBuf> {
    let subkey = super::wide(
        "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages",
    );
    let mut root: HKEY = null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut root) };
    if rc != ERROR_SUCCESS || root.is_null() {
        return None;
    }
    let mut best: Option<(String, PathBuf)> = None;
    let mut idx = 0u32;
    let mut name_buf = [0u16; 512];
    loop {
        let mut name_len = name_buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                root,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            break;
        }
        idx += 1;
        let pkg_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        if !pkg_name.starts_with("Microsoft.ScreenSketch_") {
            continue;
        }
        let mut val_buf = [0u16; 1024];
        let mut val_bytes = (val_buf.len() * 2) as u32;
        let pkg_w = super::wide(&pkg_name);
        let field_w = super::wide("PackageRootFolder");
        let vrc = unsafe {
            RegGetValueW(
                root,
                pkg_w.as_ptr(),
                field_w.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                val_buf.as_mut_ptr().cast(),
                &mut val_bytes,
            )
        };
        if vrc == ERROR_SUCCESS && val_bytes >= 2 {
            let chars = (val_bytes as usize / 2).saturating_sub(1);
            let root_path = PathBuf::from(std::ffi::OsString::from_wide(&val_buf[..chars]));
            let candidate = root_path.join("SnippingTool");
            if has_all_files(&candidate)
                && best.as_ref().is_none_or(|(prev, _)| pkg_name > *prev)
            {
                best = Some((pkg_name, candidate));
            }
        }
    }
    unsafe { RegCloseKey(root) };
    best.map(|(_, path)| path)
}

fn find_snipping_tool_via_powershell() -> Option<PathBuf> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-AppxPackage Microsoft.ScreenSketch | Sort-Object Version -Descending | Select-Object -First 1).InstallLocation",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let loc = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if loc.is_empty() {
        return None;
    }
    let candidate = PathBuf::from(loc).join("SnippingTool");
    has_all_files(&candidate).then_some(candidate)
}

fn copy_files_to(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for file in REQUIRED_FILES {
        let from = src.join(file);
        let to = dst.join(file);
        // Skip overwriting an identical already-loaded DLL.
        if let (Ok(m1), Ok(m2)) = (std::fs::metadata(&from), std::fs::metadata(&to))
            && m1.len() == m2.len()
        {
            continue;
        }
        std::fs::copy(&from, &to)?;
    }
    Ok(())
}

/// Automatically locates the 3 OneOCR files from the user's locally installed
/// Windows 11 Snipping Tool package and copies them into `<exe_dir>\ocr\`
/// (falling back to `<data_local_dir>\ocr\` if `<exe_dir>` is read-only).
pub fn copy_from_system() -> Result<PathBuf> {
    let Some(src) = find_snipping_tool_via_registry().or_else(find_snipping_tool_via_powershell)
    else {
        bail!("未在本机找到 Win11 截图工具的 OneOCR 引擎文件（仅新版 Windows 11 截图工具内置），也可手动放入目录。");
    };
    let primary = ocr_dir();
    match copy_files_to(&src, &primary) {
        Ok(()) => Ok(primary),
        Err(first_err) => {
            if let Some(fallback) = data_ocr_dir()
                && copy_files_to(&src, &fallback).is_ok()
            {
                return Ok(fallback);
            }
            bail!("复制引擎文件失败：{first_err}");
        }
    }
}

/// Generates a one-line PowerShell command as a manual fallback reference.
#[cfg(test)]
pub fn extract_command() -> String {
    let dst = ocr_dir();
    let dst_escaped = dst.to_string_lossy().replace('\'', "''");
    format!(
        "$d='{dst_escaped}'; New-Item -ItemType Directory -Force -Path $d | Out-Null; \
         $s=Join-Path (Get-AppxPackage Microsoft.ScreenSketch).InstallLocation 'SnippingTool'; \
         Copy-Item (Join-Path $s 'oneocr.dll'),(Join-Path $s 'oneocr.onemodel'),(Join-Path $s 'onnxruntime.dll') -Destination $d -Force"
    )
}

#[repr(C)]
struct OneOcrImg {
    t: i32,
    col: i32,
    row: i32,
    _unk: i32,
    step: i64,
    data_ptr: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct OneOcrBox {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    x3: f32,
    y3: f32,
    x4: f32,
    y4: f32,
}

impl OneOcrBox {
    fn to_rect(self) -> Rect {
        let min_x = self.x1.min(self.x2).min(self.x3).min(self.x4);
        let min_y = self.y1.min(self.y2).min(self.y3).min(self.y4);
        let max_x = self.x1.max(self.x2).max(self.x3).max(self.x4);
        let max_y = self.y1.max(self.y2).max(self.y3).max(self.y4);
        Rect::from_min_max(pos2(min_x, min_y), pos2(max_x, max_y))
    }
}

type FnCreateInitOptions = unsafe extern "C" fn(*mut i64) -> i64;
type FnSetDelayLoad = unsafe extern "C" fn(i64, u8) -> i64;
type FnCreatePipeline = unsafe extern "C" fn(*const c_char, *const c_char, i64, *mut i64) -> i64;
type FnCreateProcessOptions = unsafe extern "C" fn(*mut i64) -> i64;
type FnSetMaxLines = unsafe extern "C" fn(i64, i64) -> i64;
type FnRunPipeline = unsafe extern "C" fn(i64, *const OneOcrImg, i64, *mut i64) -> i64;
type FnGetLineCount = unsafe extern "C" fn(i64, *mut i64) -> i64;
type FnGetLine = unsafe extern "C" fn(i64, i64, *mut i64) -> i64;
type FnGetLineContent = unsafe extern "C" fn(i64, *mut *const c_char) -> i64;
type FnGetLineBox = unsafe extern "C" fn(i64, *mut *const OneOcrBox) -> i64;
type FnGetLineWordCount = unsafe extern "C" fn(i64, *mut i64) -> i64;
type FnGetWord = unsafe extern "C" fn(i64, i64, *mut i64) -> i64;
type FnGetWordContent = unsafe extern "C" fn(i64, *mut *const c_char) -> i64;
type FnGetWordBox = unsafe extern "C" fn(i64, *mut *const OneOcrBox) -> i64;
type FnRelease = unsafe extern "C" fn(i64);

struct OneOcrApi {
    create_init_options: FnCreateInitOptions,
    set_delay_load: Option<FnSetDelayLoad>,
    create_pipeline: FnCreatePipeline,
    create_process_options: FnCreateProcessOptions,
    set_max_lines: Option<FnSetMaxLines>,
    run_pipeline: FnRunPipeline,
    get_line_count: FnGetLineCount,
    get_line: FnGetLine,
    get_line_content: FnGetLineContent,
    get_line_box: FnGetLineBox,
    get_line_word_count: FnGetLineWordCount,
    get_word: FnGetWord,
    get_word_content: FnGetWordContent,
    get_word_box: FnGetWordBox,
    release_result: FnRelease,
    release_pipeline: Option<FnRelease>,
    release_init_options: Option<FnRelease>,
    release_process_options: Option<FnRelease>,
}

struct OneOcrSession {
    dir: PathBuf,
    _ort_dll: HMODULE,
    oneocr_dll: HMODULE,
    api: OneOcrApi,
    init_opt: i64,
    pipeline: i64,
    proc_opt: i64,
}

// Handles inside OneOcrSession are guarded by a global Mutex.
unsafe impl Send for OneOcrSession {}

impl Drop for OneOcrSession {
    fn drop(&mut self) {
        unsafe {
            if self.proc_opt != 0
                && let Some(f) = self.api.release_process_options
            {
                f(self.proc_opt);
            }
            if self.pipeline != 0
                && let Some(f) = self.api.release_pipeline
            {
                f(self.pipeline);
            }
            if self.init_opt != 0
                && let Some(f) = self.api.release_init_options
            {
                f(self.init_opt);
            }
            if !self.oneocr_dll.is_null() {
                FreeLibrary(self.oneocr_dll);
            }
            if !self._ort_dll.is_null() {
                FreeLibrary(self._ort_dll);
            }
        }
    }
}

struct ResultGuard {
    handle: i64,
    release: FnRelease,
}

impl Drop for ResultGuard {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                (self.release)(self.handle);
            }
        }
    }
}

unsafe fn load_sym<T: Copy>(dll: HMODULE, name: &[u8]) -> Result<T> {
    let p = unsafe { GetProcAddress(dll, name.as_ptr()) };
    let Some(f) = p else {
        let s = CStr::from_bytes_with_nul(name)
            .map(|c| c.to_string_lossy().into_owned())
            .unwrap_or_default();
        bail!("oneocr.dll 缺少导出函数 {s}");
    };
    Ok(unsafe { std::mem::transmute_copy::<*const c_void, T>(&(f as *const c_void)) })
}

unsafe fn load_opt_sym<T: Copy>(dll: HMODULE, name: &[u8]) -> Option<T> {
    let p = unsafe { GetProcAddress(dll, name.as_ptr()) }?;
    Some(unsafe { std::mem::transmute_copy::<*const c_void, T>(&(p as *const c_void)) })
}

fn narrow_model_path(path: &Path) -> Result<CString> {
    let raw = path.to_string_lossy();
    if raw.is_ascii() {
        return CString::new(raw.as_ref()).map_err(|_| anyhow::anyhow!("模型路径包含无效字符"));
    }
    // Use 8.3 short path when directory contains non-ASCII characters (e.g. Chinese folder names).
    let wide = super::wide(&raw);
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), null_mut(), 0) };
    if len > 0 {
        let mut buf = vec![0u16; len as usize];
        let written = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), len) };
        if written > 0 && (written as usize) < buf.len() {
            let short = std::ffi::OsString::from_wide(&buf[..written as usize]);
            if let Ok(cs) = CString::new(short.to_string_lossy().as_ref()) {
                return Ok(cs);
            }
        }
    }
    CString::new(raw.as_ref()).map_err(|_| anyhow::anyhow!("模型路径包含无效字符"))
}

impl OneOcrSession {
    fn open(dir: &Path) -> Result<Self> {
        let ort_path = dir.join("onnxruntime.dll");
        let dll_path = dir.join("oneocr.dll");
        let model_path = dir.join("oneocr.onemodel");

        let w_ort = super::wide(&ort_path.to_string_lossy());
        let ort_dll =
            unsafe { LoadLibraryExW(w_ort.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if ort_dll.is_null() {
            bail!(
                "无法加载 onnxruntime.dll（{}）",
                std::io::Error::last_os_error()
            );
        }

        let w_dll = super::wide(&dll_path.to_string_lossy());
        let oneocr_dll =
            unsafe { LoadLibraryExW(w_dll.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if oneocr_dll.is_null() {
            unsafe { FreeLibrary(ort_dll) };
            bail!("无法加载 oneocr.dll（{}）", std::io::Error::last_os_error());
        }

        let api = match (|| -> Result<OneOcrApi> {
            unsafe {
                Ok(OneOcrApi {
                    create_init_options: load_sym(oneocr_dll, b"CreateOcrInitOptions\0")?,
                    set_delay_load: load_opt_sym(
                        oneocr_dll,
                        b"OcrInitOptionsSetUseModelDelayLoad\0",
                    ),
                    create_pipeline: load_sym(oneocr_dll, b"CreateOcrPipeline\0")?,
                    create_process_options: load_sym(oneocr_dll, b"CreateOcrProcessOptions\0")?,
                    set_max_lines: load_opt_sym(
                        oneocr_dll,
                        b"OcrProcessOptionsSetMaxRecognitionLineCount\0",
                    ),
                    run_pipeline: load_sym(oneocr_dll, b"RunOcrPipeline\0")?,
                    get_line_count: load_sym(oneocr_dll, b"GetOcrLineCount\0")?,
                    get_line: load_sym(oneocr_dll, b"GetOcrLine\0")?,
                    get_line_content: load_sym(oneocr_dll, b"GetOcrLineContent\0")?,
                    get_line_box: load_sym(oneocr_dll, b"GetOcrLineBoundingBox\0")?,
                    get_line_word_count: load_sym(oneocr_dll, b"GetOcrLineWordCount\0")?,
                    get_word: load_sym(oneocr_dll, b"GetOcrWord\0")?,
                    get_word_content: load_sym(oneocr_dll, b"GetOcrWordContent\0")?,
                    get_word_box: load_sym(oneocr_dll, b"GetOcrWordBoundingBox\0")?,
                    release_result: load_sym(oneocr_dll, b"ReleaseOcrResult\0")?,
                    release_pipeline: load_opt_sym(oneocr_dll, b"ReleaseOcrPipeline\0"),
                    release_init_options: load_opt_sym(oneocr_dll, b"ReleaseOcrInitOptions\0"),
                    release_process_options: load_opt_sym(
                        oneocr_dll,
                        b"ReleaseOcrProcessOptions\0",
                    ),
                })
            }
        })() {
            Ok(a) => a,
            Err(e) => {
                unsafe {
                    FreeLibrary(oneocr_dll);
                    FreeLibrary(ort_dll);
                }
                return Err(e);
            }
        };

        let mut session = Self {
            dir: dir.to_path_buf(),
            _ort_dll: ort_dll,
            oneocr_dll,
            api,
            init_opt: 0,
            pipeline: 0,
            proc_opt: 0,
        };

        let model_cstr = narrow_model_path(&model_path)?;
        unsafe {
            let rc = (session.api.create_init_options)(&mut session.init_opt);
            if rc != 0 || session.init_opt == 0 {
                bail!("OneOCR 初始化选项失败（{rc}）");
            }
            if let Some(set_delay) = session.api.set_delay_load {
                let _ = set_delay(session.init_opt, 0);
            }
            let rc = (session.api.create_pipeline)(
                model_cstr.as_ptr(),
                MODEL_KEY.as_ptr().cast(),
                session.init_opt,
                &mut session.pipeline,
            );
            if rc != 0 || session.pipeline == 0 {
                bail!("OneOCR 模型加载失败（{rc}），请确认 3 个文件来自同一版本的 Win11 截图工具");
            }
            let rc = (session.api.create_process_options)(&mut session.proc_opt);
            if rc != 0 || session.proc_opt == 0 {
                bail!("OneOCR 处理选项失败（{rc}）");
            }
            if let Some(set_max) = session.api.set_max_lines {
                let _ = set_max(session.proc_opt, 1000);
            }
        }
        Ok(session)
    }

    fn recognize(&self, img: &RgbaImage) -> Result<OcrOverlay> {
        let orig_w = img.width();
        let orig_h = img.height();
        if orig_w == 0 || orig_h == 0 {
            bail!("图片尺寸无效");
        }
        // OneOCR requires images to be at least 50x50; pad bottom/right with white when tiny.
        let pad_w = orig_w.max(64) as usize;
        let pad_h = orig_h.max(64) as usize;
        let mut bgra = vec![255u8; pad_w * pad_h * 4];
        let src = img.as_raw();
        let ow = orig_w as usize;
        let oh = orig_h as usize;
        for y in 0..oh {
            let src_row = &src[y * ow * 4..(y + 1) * ow * 4];
            let dst_row = &mut bgra[y * pad_w * 4..y * pad_w * 4 + ow * 4];
            for (spx, dpx) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
                let a = spx[3] as u32;
                if a == 255 {
                    dpx[0] = spx[2];
                    dpx[1] = spx[1];
                    dpx[2] = spx[0];
                    dpx[3] = 255;
                } else {
                    let inv = 255 - a;
                    dpx[0] = ((spx[2] as u32 * a + 255 * inv) / 255) as u8;
                    dpx[1] = ((spx[1] as u32 * a + 255 * inv) / 255) as u8;
                    dpx[2] = ((spx[0] as u32 * a + 255 * inv) / 255) as u8;
                    dpx[3] = 255;
                }
            }
        }

        let input = OneOcrImg {
            t: 3,
            col: pad_w as i32,
            row: pad_h as i32,
            _unk: 0,
            step: (pad_w * 4) as i64,
            data_ptr: bgra.as_ptr() as usize as i64,
        };

        let mut res_handle: i64 = 0;
        let rc = unsafe {
            (self.api.run_pipeline)(self.pipeline, &input, self.proc_opt, &mut res_handle)
        };
        if rc != 0 || res_handle == 0 {
            bail!("OneOCR 识别失败（{rc}）");
        }
        let _guard = ResultGuard {
            handle: res_handle,
            release: self.api.release_result,
        };

        let crop_size = vec2(orig_w as f32, orig_h as f32);
        let bounds = Rect::from_min_size(Pos2::ZERO, crop_size);
        let mut line_count: i64 = 0;
        unsafe {
            let _ = (self.api.get_line_count)(res_handle, &mut line_count);
        }
        let mut lines = Vec::new();
        for li in 0..line_count.max(0) {
            let mut line_h: i64 = 0;
            if unsafe { (self.api.get_line)(res_handle, li, &mut line_h) } != 0 || line_h == 0 {
                continue;
            }
            let mut word_count: i64 = 0;
            unsafe {
                let _ = (self.api.get_line_word_count)(line_h, &mut word_count);
            }
            let mut words = Vec::new();
            let mut line_rect = Rect::NOTHING;
            for wi in 0..word_count.max(0) {
                let mut word_h: i64 = 0;
                if unsafe { (self.api.get_word)(line_h, wi, &mut word_h) } != 0 || word_h == 0 {
                    continue;
                }
                let mut text_ptr: *const c_char = std::ptr::null();
                let mut box_ptr: *const OneOcrBox = std::ptr::null();
                if unsafe { (self.api.get_word_content)(word_h, &mut text_ptr) } != 0
                    || text_ptr.is_null()
                {
                    continue;
                }
                if unsafe { (self.api.get_word_box)(word_h, &mut box_ptr) } != 0
                    || box_ptr.is_null()
                {
                    continue;
                }
                let text = unsafe { CStr::from_ptr(text_ptr) }
                    .to_string_lossy()
                    .trim()
                    .to_owned();
                if text.is_empty() {
                    continue;
                }
                let rect = unsafe { *box_ptr }.to_rect().intersect(bounds);
                if !rect.is_positive() {
                    continue;
                }
                line_rect = if line_rect.is_positive() {
                    line_rect.union(rect)
                } else {
                    rect
                };
                words.push(OcrWord { text, rect });
            }

            if words.is_empty() {
                let mut text_ptr: *const c_char = std::ptr::null();
                let mut box_ptr: *const OneOcrBox = std::ptr::null();
                if unsafe { (self.api.get_line_content)(line_h, &mut text_ptr) } == 0
                    && !text_ptr.is_null()
                    && unsafe { (self.api.get_line_box)(line_h, &mut box_ptr) } == 0
                    && !box_ptr.is_null()
                {
                    let text = unsafe { CStr::from_ptr(text_ptr) }
                        .to_string_lossy()
                        .trim()
                        .to_owned();
                    let rect = unsafe { *box_ptr }.to_rect().intersect(bounds);
                    if !text.is_empty() && rect.is_positive() {
                        line_rect = rect;
                        words.push(OcrWord { text, rect });
                    }
                }
            }

            if !words.is_empty() {
                lines.push(OcrLine {
                    rect: line_rect,
                    words,
                });
            }
        }

        let mut overlay = OcrOverlay::from_lines(crop_size, lines);
        overlay.engine_label = "OneOCR";
        Ok(overlay)
    }
}

static SESSION: Mutex<Option<OneOcrSession>> = Mutex::new(None);

/// Runs OneOCR if all 3 runtime files exist; otherwise returns an error so the caller can fall back.
pub fn recognize_rgba(img: &RgbaImage) -> Result<OcrOverlay> {
    let dir = match status() {
        OneOcrStatus::Ready(d) => d,
        OneOcrStatus::Missing { missing, .. } => {
            bail!("未找到 {}", missing.join("、"));
        }
    };
    let mut guard = SESSION
        .lock()
        .map_err(|_| anyhow::anyhow!("OneOCR 引擎锁异常"))?;
    let need_open = guard.as_ref().is_none_or(|s| s.dir != dir);
    if need_open {
        *guard = None;
        *guard = Some(OneOcrSession::open(&dir)?);
    }
    guard
        .as_ref()
        .expect("OneOCR session initialized")
        .recognize(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_command_targets_ocr_subdir_and_lists_all_three_files() {
        let cmd = extract_command();
        assert!(cmd.contains("Microsoft.ScreenSketch"));
        assert!(cmd.contains("oneocr.dll"));
        assert!(cmd.contains("oneocr.onemodel"));
        assert!(cmd.contains("onnxruntime.dll"));
    }

    #[test]
    fn quad_bounding_box_converts_to_axis_aligned_rect() {
        let q = OneOcrBox {
            x1: 12.0,
            y1: 20.0,
            x2: 100.0,
            y2: 18.0,
            x3: 102.0,
            y3: 42.0,
            x4: 10.0,
            y4: 44.0,
        };
        let r = q.to_rect();
        assert_eq!(r.min, pos2(10.0, 18.0));
        assert_eq!(r.max, pos2(102.0, 44.0));
    }
}
