//! Windows desktop integration, screen capture, window detection, native dialogs,
//! icon extraction, and overlay workspace.

pub mod ai;
pub mod canvas;
pub mod ocr;
pub mod oneocr;
pub mod translation;
pub mod workspace;

use std::{
    ffi::OsStr,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::Mutex,
};

use anyhow::{Context, Result, bail};
use eframe::egui::{ColorImage, Rect, pos2, vec2};
use image::RgbaImage;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, LPARAM, MAX_PATH, POINT, RECT, SYSTEMTIME},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::*,
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            Registry::*,
            SystemInformation::GetLocalTime,
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
        UI::{
            Controls::Dialogs::*,
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            Shell::{
                BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW,
                SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHFILEINFOW, SHGetFileInfoW,
                SHGetPathFromIDListW, ShellExecuteW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, w},
};

fn to_local_systemtime(ms: i64) -> Option<SYSTEMTIME> {
    let ticks = (ms as u64)
        .wrapping_mul(10_000)
        .wrapping_add(116444736000000000);
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) != 0
        {
            return Some(local);
        }
    }
    None
}

pub fn history_time(ms: i64) -> String {
    let Some(local) = to_local_systemtime(ms) else {
        return String::new();
    };
    let mut now = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut now);
    }
    if local.wYear == now.wYear && local.wMonth == now.wMonth && local.wDay == now.wDay {
        format!("{:02}:{:02}", local.wHour, local.wMinute)
    } else {
        format!(
            "{:02}/{:02} {:02}:{:02}",
            local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    }
}

pub fn filename_parts(ms: i64) -> [String; 6] {
    if let Some(t) = to_local_systemtime(ms) {
        return [
            format!("{:04}", t.wYear),
            format!("{:02}", t.wMonth),
            format!("{:02}", t.wDay),
            format!("{:02}", t.wHour),
            format!("{:02}", t.wMinute),
            format!("{:02}", t.wSecond),
        ];
    }
    [
        "2026".into(),
        "01".into(),
        "01".into(),
        "00".into(),
        "00".into(),
        "00".into(),
    ]
}

pub fn system_is_dark() -> bool {
    let mut light = 1u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut light).cast(),
            &mut 4,
        ) == 0
            && light == 0
    }
}

const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const STARTUP_APPROVED_RUN: *const u16 =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const VALUE: *const u16 = w!("Zheye");

fn login_command_str() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.to_str()?;
    let cmd = format!("\"{path}\" --background");
    (cmd.encode_utf16().count() < 1024).then_some(cmd)
}

pub fn login_status() -> u32 {
    let Some(expected) = login_command_str() else {
        return 3;
    };
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            VALUE,
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    match status {
        0 => {
            let existing = from_wide_nul(&buf[..(size as usize / 2).min(buf.len())]);
            if existing.trim().eq_ignore_ascii_case(&expected) {
                1
            } else {
                // Another/older Zheye path is currently registered; allow toggling ON to update it.
                0
            }
        }
        // ERROR_FILE_NOT_FOUND (2) or ERROR_MORE_DATA (234): allow enabling/overwriting.
        2 | 234 => 0,
        _ => 3,
    }
}

pub fn set_login(enabled: bool) -> bool {
    let Some(expected) = login_command_str() else {
        return false;
    };
    unsafe {
        if enabled {
            let cmd_w = wide(&expected);
            let ok = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                VALUE,
                REG_SZ,
                cmd_w.as_ptr().cast(),
                (cmd_w.len() * 2) as u32,
            ) == 0;
            if ok {
                // Clear any previous Task Manager "Disabled" override so Windows launches it.
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, STARTUP_APPROVED_RUN, VALUE);
            }
            ok
        } else {
            let rc = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, VALUE);
            rc == 0 || rc == 2
        }
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

pub fn from_wide_nul(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[derive(Clone, Copy, Debug)]
pub struct MonitorDesc {
    pub id: u32,
    pub phys_x: i32,
    pub phys_y: i32,
    pub phys_w: i32,
    pub phys_h: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_w: i32,
    pub work_h: i32,
    pub dpi: u32,
}

impl MonitorDesc {
    pub fn scale(self) -> f32 {
        (self.dpi as f32 / 96.0).max(1.0)
    }

    pub fn logical_work_rect(self) -> Rect {
        let s = self.scale();
        Rect::from_min_size(
            pos2(self.work_x as f32 / s, self.work_y as f32 / s),
            vec2(self.work_w as f32 / s, self.work_h as f32 / s),
        )
    }

    pub fn logical_rect(self) -> Rect {
        let s = self.scale();
        Rect::from_min_size(
            pos2(self.phys_x as f32 / s, self.phys_y as f32 / s),
            vec2(self.phys_w as f32 / s, self.phys_h as f32 / s),
        )
    }
}

fn monitor_desc_from_handle(monitor: HMONITOR) -> Option<MonitorDesc> {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let id = ((monitor as usize) & 0xFFFF_FFFF) as u32;
        let id = if id == 0 { 1 } else { id };
        Some(MonitorDesc {
            id,
            phys_x: info.rcMonitor.left,
            phys_y: info.rcMonitor.top,
            phys_w: info.rcMonitor.right - info.rcMonitor.left,
            phys_h: info.rcMonitor.bottom - info.rcMonitor.top,
            work_x: info.rcWork.left,
            work_y: info.rcWork.top,
            work_w: info.rcWork.right - info.rcWork.left,
            work_h: info.rcWork.bottom - info.rcWork.top,
            dpi: dpi_y.max(96),
        })
    }
}

pub fn all_monitors() -> Vec<MonitorDesc> {
    unsafe extern "system" fn callback(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = unsafe { &mut *(data as *mut Vec<MonitorDesc>) };
        if let Some(desc) = monitor_desc_from_handle(monitor) {
            list.push(desc);
        }
        1
    }
    let mut list = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(callback),
            (&raw mut list) as LPARAM,
        );
    }
    list
}

pub fn monitor_at_cursor() -> Option<MonitorDesc> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt) == 0 {
            return all_monitors().into_iter().next();
        }
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        monitor_desc_from_handle(monitor)
    }
}

pub fn monitor_by_id(id: u32) -> Option<MonitorDesc> {
    all_monitors()
        .into_iter()
        .find(|m| m.id == id)
        .or_else(monitor_at_cursor)
}

pub fn cursor_screen() -> Option<crate::desktop::Screen> {
    let m = monitor_at_cursor()?;
    Some(crate::desktop::Screen {
        id: m.id,
        work: m.logical_work_rect(),
    })
}

pub struct CapturedDisplay {
    pub monitor: MonitorDesc,
    pub image: RgbaImage,
}

pub fn capture_region_bgra(x: i32, y: i32, w: i32, h: i32) -> Result<Vec<u8>> {
    if w <= 0 || h <= 0 {
        bail!("截图区域尺寸无效");
    }
    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            bail!("无法获取屏幕设备上下文");
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            bail!("无法创建兼容绘图上下文");
        }
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if bmp.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            bail!("无法创建屏幕位图");
        }
        let old = SelectObject(mem_dc, bmp);
        let ok = BitBlt(mem_dc, 0, 0, w, h, screen_dc, x, y, SRCCOPY | CAPTUREBLT);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = if ok != 0 {
            GetDIBits(
                mem_dc,
                bmp,
                0,
                h as u32,
                bgra.as_mut_ptr().cast(),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
        if ok == 0 || lines == 0 {
            bail!("屏幕像素读取失败");
        }
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok(bgra)
    }
}

pub fn capture_monitor(id: u32) -> Result<CapturedDisplay> {
    let monitor = monitor_by_id(id).context("无法确定目标显示器")?;
    let mut bytes = capture_region_bgra(
        monitor.phys_x,
        monitor.phys_y,
        monitor.phys_w,
        monitor.phys_h,
    )?;
    // BGRA -> RGBA
    for px in bytes.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let image = RgbaImage::from_raw(monitor.phys_w as u32, monitor.phys_h as u32, bytes)
        .context("无法构建截图图像")?;
    Ok(CapturedDisplay { monitor, image })
}

#[derive(Clone, Copy, Debug)]
pub struct WindowCandidate {
    /// Monitor-relative physical pixel rectangle.
    pub rect: Rect,
    pub pid: u32,
}

pub fn visible_windows_on_monitor(monitor: MonitorDesc) -> (Vec<WindowCandidate>, u32) {
    struct State {
        monitor: MonitorDesc,
        own_pid: u32,
        shell: HWND,
        desktop: HWND,
        results: Vec<WindowCandidate>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam as *mut State) };
        unsafe {
            if hwnd == state.shell
                || hwnd == state.desktop
                || IsWindowVisible(hwnd) == 0
                || IsIconic(hwnd) != 0
            {
                return 1;
            }
            let pid = process_id(hwnd);
            if pid == 0 || pid == state.own_pid {
                return 1;
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_style & WS_EX_TOOLWINDOW) != 0 && (ex_style & WS_EX_APPWINDOW) == 0 {
                return 1;
            }
            if (ex_style & WS_EX_LAYERED) != 0 && (ex_style & WS_EX_TRANSPARENT) != 0 {
                return 1;
            }
            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            ) == 0
                && cloaked != 0
            {
                return 1;
            }
            let mut rect = RECT::default();
            let got = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut rect).cast(),
                size_of::<RECT>() as u32,
            ) == 0
                || GetWindowRect(hwnd, &mut rect) != 0;
            if !got {
                return 1;
            }
            let m = state.monitor;
            let left = rect.left.max(m.phys_x);
            let top = rect.top.max(m.phys_y);
            let right = rect.right.min(m.phys_x + m.phys_w);
            let bottom = rect.bottom.min(m.phys_y + m.phys_h);
            if right - left >= 28 && bottom - top >= 22 {
                state.results.push(WindowCandidate {
                    rect: Rect::from_min_max(
                        pos2((left - m.phys_x) as f32, (top - m.phys_y) as f32),
                        pos2((right - m.phys_x) as f32, (bottom - m.phys_y) as f32),
                    ),
                    pid,
                });
            }
        }
        1
    }

    let front_pid = unsafe { process_id(GetForegroundWindow()) };
    let mut state = State {
        monitor,
        own_pid: std::process::id(),
        shell: unsafe { GetShellWindow() },
        desktop: unsafe { GetDesktopWindow() },
        results: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_cb), (&raw mut state) as LPARAM);
    }
    (state.results, front_pid)
}

pub fn process_id(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe {
        if !hwnd.is_null() {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
    }
    pid
}

static SOURCE_PATHS: Mutex<Option<std::collections::HashMap<String, PathBuf>>> = Mutex::new(None);

fn remember_source_path(name: &str, path: PathBuf) {
    if let Ok(mut guard) = SOURCE_PATHS.lock() {
        let map = guard.get_or_insert_with(Default::default);
        if map.len() >= 128 {
            map.clear();
        }
        map.insert(name.to_owned(), path);
    }
}

pub fn process_info_for_hwnd(hwnd: HWND) -> Option<(String, PathBuf)> {
    let pid = process_id(hwnd);
    if pid == 0 {
        return None;
    }
    let path = exe_path_for_pid(pid)?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())?
        .to_owned();
    remember_source_path(&name, path.clone());
    Some((name, path))
}

fn exe_path_for_pid(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        let os = std::ffi::OsString::from_wide(&buf[..len as usize]);
        Some(PathBuf::from(os))
    }
}

fn find_running_exe_by_name(name: &str) -> Option<PathBuf> {
    struct Search<'a> {
        target: &'a str,
        found: Option<PathBuf>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let s = unsafe { &mut *(lparam as *mut Search<'_>) };
        let pid = process_id(hwnd);
        if let Some(path) = exe_path_for_pid(pid)
            && path
                .file_stem()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(s.target))
        {
            s.found = Some(path);
            return 0;
        }
        1
    }
    let mut search = Search {
        target: name,
        found: None,
    };
    unsafe {
        EnumWindows(Some(cb), (&raw mut search) as LPARAM);
    }
    search.found
}

pub fn source_icon(name: &str) -> Option<ColorImage> {
    if name == "折页" {
        return std::env::current_exe().ok().and_then(|p| file_icon(&p));
    }
    let cached = SOURCE_PATHS
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|m| m.get(name).cloned()));
    let path = cached.or_else(|| {
        let p = PathBuf::from(name);
        if p.exists() {
            Some(p)
        } else {
            find_running_exe_by_name(name)
        }
    })?;
    remember_source_path(name, path.clone());
    file_icon(&path)
}

pub fn file_icon(path: &Path) -> Option<ColorImage> {
    unsafe {
        let wpath = wide_os(path.as_os_str());
        let mut info = SHFILEINFOW::default();
        let flags = SHGFI_ICON
            | SHGFI_LARGEICON
            | if path.exists() {
                0
            } else {
                SHGFI_USEFILEATTRIBUTES
            };
        let res = SHGetFileInfoW(
            wpath.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            flags,
        );
        if res == 0 || info.hIcon.is_null() {
            return None;
        }
        let img = hicon_to_color_image(info.hIcon, 48);
        DestroyIcon(info.hIcon);
        img
    }
}

unsafe fn hicon_to_color_image(hicon: HICON, size: usize) -> Option<ColorImage> {
    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dib.is_null() || bits.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return None;
        }
        let old = SelectObject(mem_dc, dib);
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, size * size * 4);
        slice.fill(0);
        DrawIconEx(
            mem_dc,
            0,
            0,
            hicon,
            size as i32,
            size as i32,
            0,
            null_mut(),
            DI_NORMAL,
        );
        let mut rgba = slice.to_vec();
        SelectObject(mem_dc, old);
        DeleteObject(dib);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);

        let any_alpha = rgba.chunks_exact(4).any(|p| p[3] != 0);
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2); // BGRA -> RGBA
            if !any_alpha && (px[0] != 0 || px[1] != 0 || px[2] != 0) {
                px[3] = 255;
            }
        }
        Some(ColorImage::from_rgba_unmultiplied([size, size], &rgba))
    }
}

pub fn open_file_default(path: &Path) -> bool {
    let wpath = wide_os(path.as_os_str());
    let verb = wide("open");
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            wpath.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    (res as isize) > 32
}

pub fn open_directory(path: &Path) {
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}

pub fn choose_save_file(
    dir: Option<&Path>,
    default_name: Option<&str>,
    filter_pairs: &[(&str, &str)],
    default_ext: &str,
) -> Option<PathBuf> {
    let mut filter = Vec::<u16>::new();
    for (desc, pat) in filter_pairs {
        filter.extend(desc.encode_utf16());
        filter.push(0);
        filter.extend(pat.encode_utf16());
        filter.push(0);
    }
    filter.push(0);

    let mut file_buf = vec![0u16; 4096];
    if let Some(name) = default_name {
        let encoded: Vec<u16> = name.encode_utf16().collect();
        let len = encoded.len().min(file_buf.len() - 1);
        file_buf[..len].copy_from_slice(&encoded[..len]);
    }
    let dir_wide = dir.map(|d| wide_os(d.as_os_str()));
    let ext_wide = wide(default_ext);

    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: null_mut(),
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: file_buf.as_mut_ptr(),
        nMaxFile: file_buf.len() as u32,
        lpstrInitialDir: dir_wide.as_ref().map_or(null(), |v| v.as_ptr()),
        lpstrDefExt: ext_wide.as_ptr(),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    (ok != 0).then(|| PathBuf::from(from_wide_nul(&file_buf)))
}

pub fn choose_open_file(
    dir: Option<&Path>,
    filter_pairs: &[(&str, &str)],
) -> Option<PathBuf> {
    let mut filter = Vec::<u16>::new();
    for (desc, pat) in filter_pairs {
        filter.extend(desc.encode_utf16());
        filter.push(0);
        filter.extend(pat.encode_utf16());
        filter.push(0);
    }
    filter.push(0);

    let mut file_buf = vec![0u16; 4096];
    let dir_wide = dir.map(|d| wide_os(d.as_os_str()));
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: null_mut(),
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: file_buf.as_mut_ptr(),
        nMaxFile: file_buf.len() as u32,
        lpstrInitialDir: dir_wide.as_ref().map_or(null(), |v| v.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    (ok != 0).then(|| PathBuf::from(from_wide_nul(&file_buf)))
}

pub fn choose_folder(_dir: Option<&Path>) -> Option<PathBuf> {
    unsafe {
        let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let title = wide("选择默认导出文件夹");
        let mut bi = BROWSEINFOW {
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            ..Default::default()
        };
        let pidl = SHBrowseForFolderW(&mut bi);
        let result = if !pidl.is_null() {
            let mut path_buf = vec![0u16; MAX_PATH as usize + 1];
            let ok = SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr());
            CoTaskMemFree(pidl.cast());
            (ok != 0).then(|| PathBuf::from(from_wide_nul(&path_buf)))
        } else {
            None
        };
        if hr >= 0 {
            CoUninitialize();
        }
        result
    }
}

/// Render crisp antialiased UTF-16 text (including CJK) onto an `RgbaImage` at `(x, y)` in pixels.
pub fn draw_text_on_rgba(
    target: &mut RgbaImage,
    x: i32,
    y: i32,
    text: &str,
    font_px: f32,
    color: [u8; 4],
    max_width: Option<i32>,
) {
    if text.is_empty() || font_px < 4.0 {
        return;
    }
    let w_text: Vec<u16> = text.encode_utf16().collect();
    if w_text.is_empty() {
        return;
    }
    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let face = wide("Microsoft YaHei UI");
        let mut lf = LOGFONTW {
            lfHeight: -(font_px.round() as i32),
            lfWeight: FW_MEDIUM as i32,
            lfQuality: ANTIALIASED_QUALITY as u8,
            ..Default::default()
        };
        let copy_len = face.len().min(lf.lfFaceName.len());
        lf.lfFaceName[..copy_len].copy_from_slice(&face[..copy_len]);
        let font = CreateFontIndirectW(&lf);
        let old_font = SelectObject(mem_dc, font);

        let mut calc_rect = RECT {
            left: 0,
            top: 0,
            right: max_width.unwrap_or(target.width() as i32).max(16),
            bottom: 0,
        };
        let flags = DT_LEFT
            | DT_TOP
            | DT_NOPREFIX
            | if max_width.is_some() {
                DT_WORDBREAK
            } else {
                0
            };
        DrawTextW(
            mem_dc,
            w_text.as_ptr(),
            w_text.len() as i32,
            &mut calc_rect,
            flags | DT_CALCRECT,
        );
        let bw = (calc_rect.right - calc_rect.left + 4).clamp(1, 4096);
        let bh = (calc_rect.bottom - calc_rect.top + 4).clamp(1, 4096);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bw,
                biHeight: -bh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !dib.is_null() && !bits.is_null() {
            let old_bmp = SelectObject(mem_dc, dib);
            let buf = std::slice::from_raw_parts_mut(bits as *mut u8, (bw * bh * 4) as usize);
            buf.fill(0);
            SetBkMode(mem_dc, TRANSPARENT as i32);
            SetTextColor(mem_dc, 0x00FF_FFFF); // white on black -> luminance = alpha
            let mut draw_rect = RECT {
                left: 0,
                top: 0,
                right: bw,
                bottom: bh,
            };
            DrawTextW(
                mem_dc,
                w_text.as_ptr(),
                w_text.len() as i32,
                &mut draw_rect,
                flags,
            );
            let tw = target.width() as i32;
            let th = target.height() as i32;
            let ca = color[3] as f32 / 255.0;
            for py in 0..bh {
                let dy = y + py;
                if dy < 0 || dy >= th {
                    continue;
                }
                for px in 0..bw {
                    let dx = x + px;
                    if dx < 0 || dx >= tw {
                        continue;
                    }
                    let off = ((py * bw + px) * 4) as usize;
                    let cov = buf[off].max(buf[off + 1]).max(buf[off + 2]);
                    if cov == 0 {
                        continue;
                    }
                    let a = (cov as f32 / 255.0) * ca;
                    let dst = target.get_pixel_mut(dx as u32, dy as u32);
                    let inv = 1.0 - a;
                    dst[0] = (color[0] as f32 * a + dst[0] as f32 * inv).round() as u8;
                    dst[1] = (color[1] as f32 * a + dst[1] as f32 * inv).round() as u8;
                    dst[2] = (color[2] as f32 * a + dst[2] as f32 * inv).round() as u8;
                    dst[3] = 255;
                }
            }
            SelectObject(mem_dc, old_bmp);
            DeleteObject(dib);
        }
        SelectObject(mem_dc, old_font);
        DeleteObject(font);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
    }
}

#[allow(dead_code)]
pub fn set_window_phys_rect(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, topmost: bool) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        SetWindowPos(
            hwnd,
            if topmost { HWND_TOPMOST } else { null_mut() },
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | if topmost { 0 } else { SWP_NOZORDER },
        );
    }
}

pub fn exclude_window_from_capture_by_title(title: &str) -> bool {
    let w_title = wide(title);
    unsafe {
        let hwnd = FindWindowW(null(), w_title.as_ptr());
        !hwnd.is_null() && SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0
    }
}

#[derive(Default)]
pub struct Panel {
    handle: HWND,
    target: Option<(HWND, u32)>,
}

impl Panel {
    pub fn attach(&mut self, frame: &eframe::Frame) {
        if let Ok(handle) = frame.window_handle()
            && let RawWindowHandle::Win32(win) = handle.as_raw()
        {
            self.handle = win.hwnd.get() as HWND;
        }
    }

    pub fn show(&mut self, settings: bool) {
        if settings || self.handle.is_null() {
            self.target = None;
            return;
        }
        unsafe {
            let window = GetForegroundWindow();
            let pid = process_id(window);
            self.target = (pid != 0
                && pid != std::process::id()
                && window != GetShellWindow()
                && window != GetDesktopWindow())
            .then_some((window, pid));
            ShowWindow(self.handle, SW_SHOW);
            SetForegroundWindow(self.handle);
        }
    }

    pub fn dock(&self, zoom: f32) {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt) == 0 {
                return;
            }
            let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return;
            }
            let (mut dpi_x, mut dpi) = (96, 96);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi);
            let work = info.rcWork;
            let height = (crate::app::PANEL_HEIGHT * dpi as f32 / 96. * zoom).round() as i32;
            SetWindowPos(
                self.handle,
                null_mut(),
                work.left,
                work.bottom - height,
                work.right - work.left,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }

    pub fn paste(&mut self) -> bool {
        let Some((target, pid)) = self.target.take() else {
            return false;
        };
        unsafe {
            if self.handle.is_null()
                || GetForegroundWindow() != self.handle
                || process_id(target) != pid
                || IsWindowVisible(target) == 0
                || SetForegroundWindow(target) == 0
                || GetForegroundWindow() != target
            {
                return false;
            }
            if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
                .iter()
                .any(|key| GetAsyncKeyState(*key as i32) < 0)
            {
                return false;
            }
            let key = |vk, flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            };
            let keys = [
                key(VK_CONTROL, 0),
                key(VK_V, 0),
                key(VK_V, KEYEVENTF_KEYUP),
                key(VK_CONTROL, KEYEVENTF_KEYUP),
            ];
            GetForegroundWindow() == target
                && SendInput(4, keys.as_ptr(), size_of::<INPUT>() as i32) == 4
        }
    }
}
