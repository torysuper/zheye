//! Windows desktop integration. All window operations run on the eframe UI thread.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{FILETIME, HWND, POINT, SYSTEMTIME},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        System::{
            Registry::*,
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

pub fn history_time(ms: i64) -> String {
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
            return format!("{:02}:{:02}", local.wHour, local.wMinute);
        }
    }
    String::new()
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
const VALUE: *const u16 = w!("Zheye");

fn login_command() -> Option<Vec<u16>> {
    let exe = std::env::current_exe().ok()?;
    let command: Vec<_> = format!("\"{}\" --background\0", exe.to_str()?)
        .encode_utf16()
        .collect();
    (command.len() <= 260).then_some(command)
}

pub fn login_status() -> u32 {
    let Some(command) = login_command() else {
        return 3;
    };
    let mut buf = [0u16; 260];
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
        0 if buf.get(..size as usize / 2) == Some(command.as_slice()) => 1,
        2 => 0, // Missing Run key or value.
        _ => 3, // Don't overwrite a different installation's entry.
    }
}

pub fn set_login(enabled: bool) -> bool {
    let Some(command) = login_command() else {
        return false;
    };
    if login_status() == 3 {
        return false;
    }
    unsafe {
        if enabled {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                VALUE,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            ) == 0
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, VALUE) == 0
        }
    }
}

#[derive(Default)]
pub struct Panel {
    handle: HWND,
    target: Option<(HWND, u32)>,
}

fn process(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    pid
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
            let pid = process(window);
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
        // Keep monitor origins in physical pixels, including negative coordinates.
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
        // Avoid stealing focus or sending input after another app took over.
        unsafe {
            if self.handle.is_null()
                || GetForegroundWindow() != self.handle
                || process(target) != pid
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
