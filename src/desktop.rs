use std::sync::mpsc::Receiver;

#[cfg(any(target_os = "macos", windows))]
use std::sync::{Arc, Mutex};

#[cfg(any(target_os = "macos", windows))]
use global_hotkey::{GlobalHotKeyManager, hotkey::HotKey};

use eframe::egui::{Context, Rect};

#[derive(Clone, Copy)]
pub struct Screen {
    pub id: u32,
    pub work: Rect,
}

#[cfg(target_os = "macos")]
pub fn cursor_screen() -> Option<Screen> {
    use eframe::egui::{pos2, vec2};
    #[repr(C)]
    #[derive(Default)]
    struct NativeScreen {
        id: u32,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        work_x: f64,
        work_y: f64,
        work_width: f64,
        work_height: f64,
    }
    unsafe extern "C" {
        fn zheye_cursor_screen(screen: *mut NativeScreen) -> bool;
    }
    let mut screen = NativeScreen::default();
    // Called from the UI thread; the native function fills the matching C struct.
    unsafe { zheye_cursor_screen(&mut screen) }.then(|| Screen {
        id: screen.id,
        work: Rect::from_min_size(
            pos2(screen.work_x as f32, screen.work_y as f32),
            vec2(screen.work_width as f32, screen.work_height as f32),
        ),
    })
}

#[cfg(not(target_os = "macos"))]
pub fn cursor_screen() -> Option<Screen> {
    None
}

pub fn history_time(ms: i64) -> String {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn zheye_history_time(seconds: i64, output: *mut std::ffi::c_char, count: usize);
        }
        let mut output = [0u8; 16];
        // The native helper writes a bounded NUL-terminated time string.
        unsafe { zheye_history_time(ms / 1000, output.as_mut_ptr().cast(), output.len()) };
        std::ffi::CStr::from_bytes_until_nul(&output)
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
    #[cfg(windows)]
    {
        crate::win::history_time(ms)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let minutes = ms.div_euclid(60_000).rem_euclid(1440);
        format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
    }
}

pub fn resolve_file_url(raw: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        if raw.contains("/.file/id=")
            && let Ok(c) = std::ffi::CString::new(raw)
        {
            unsafe extern "C" {
                fn zheye_resolve_file_url(
                    input: *const std::ffi::c_char,
                    output: *mut std::ffi::c_char,
                    capacity: usize,
                ) -> bool;
            }
            let mut out = vec![0u8; 4096];
            if unsafe { zheye_resolve_file_url(c.as_ptr(), out.as_mut_ptr().cast(), out.len()) }
                && let Ok(s) = std::ffi::CStr::from_bytes_until_nul(&out)
                && let Ok(text) = s.to_str()
            {
                return text.to_owned();
            }
        }
    }
    raw.to_owned()
}

pub fn filename_parts(ms: i64) -> [String; 6] {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn zheye_filename_parts(seconds: i64, output: *mut std::ffi::c_char, count: usize);
        }
        let mut output = [0u8; 32];
        unsafe { zheye_filename_parts(ms / 1000, output.as_mut_ptr().cast(), output.len()) };
        if let Ok(s) = std::ffi::CStr::from_bytes_until_nul(&output)
            && let Ok(text) = s.to_str()
        {
            let parts: Vec<&str> = text.split('-').collect();
            if parts.len() == 6 {
                return std::array::from_fn(|i| parts[i].to_owned());
            }
        }
    }
    let _ = ms;
    [
        "2026".into(),
        "01".into(),
        "01".into(),
        "00".into(),
        "00".into(),
        "00".into(),
    ]
}

#[derive(Clone, Copy)]
pub enum Action {
    Toggle,
    Capture,
    TogglePins,
    Settings,
    Quit,
}

pub struct Desktop {
    pub actions: Receiver<Action>,
    pub has_tray: bool,
    pub issues: Vec<String>,
    #[cfg(any(target_os = "macos", windows))]
    _tray: Option<tray_icon::TrayIcon>,
    #[cfg(any(target_os = "macos", windows))]
    hotkeys: Option<GlobalHotKeyManager>,
    #[cfg(any(target_os = "macos", windows))]
    bindings: Arc<Mutex<[Option<HotKey>; 3]>>,
}

#[cfg(any(target_os = "macos", windows))]
impl Desktop {
    pub fn new(ctx: &Context) -> Self {
        use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
        use tray_icon::{
            Icon, TrayIconBuilder,
            menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
        };
        let (tx, actions) = std::sync::mpsc::channel();
        let mut issues = Vec::new();

        let tray = (|| -> anyhow::Result<_> {
            let menu = Menu::new();
            let open = MenuItem::new("剪贴板历史", true, None);
            #[cfg(not(windows))]
            let capture = MenuItem::new("屏幕截图", true, None);
            let settings = MenuItem::new("偏好设置…", true, None);
            let separator = PredefinedMenuItem::separator();
            let quit = MenuItem::new("退出折页", true, None);
            #[cfg(windows)]
            menu.append_items(&[&open, &settings, &separator, &quit])?;
            #[cfg(not(windows))]
            menu.append_items(&[&open, &capture, &settings, &separator, &quit])?;
            let bindings = [
                (open.id().clone(), Action::Toggle),
                #[cfg(not(windows))]
                (capture.id().clone(), Action::Capture),
                (settings.id().clone(), Action::Settings),
                (quit.id().clone(), Action::Quit),
            ];
            let tx = tx.clone();
            let ctx = ctx.clone();
            #[cfg(windows)]
            let (sender, context) = (tx.clone(), ctx.clone());
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                if let Some((_, action)) = bindings.iter().find(|(id, _)| id == &event.id) {
                    let _ = tx.send(*action);
                    ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
                }
            })));
            #[cfg(windows)]
            {
                use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
                TrayIconEvent::set_event_handler(Some(move |event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        let _ = sender.send(Action::Toggle);
                        context.request_repaint();
                    }
                }));
            }
            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("折页");
            let icon = Icon::from_rgba(tray_pixels(), 44, 44)?;
            #[cfg(windows)]
            let tray = tray.with_icon(icon).with_menu_on_left_click(false);
            #[cfg(not(windows))]
            let tray = tray.with_icon_templated(icon);
            let tray = tray.build()?;
            Ok(tray)
        })()
        .map_err(|_| {
            issues.push(
                if cfg!(windows) {
                    "系统托盘不可用"
                } else {
                    "菜单栏入口不可用"
                }
                .into(),
            )
        })
        .ok();

        let manager = GlobalHotKeyManager::new()
            .map_err(|_| issues.push("系统快捷键不可用".into()))
            .ok();
        let bindings = Arc::new(Mutex::new([None::<HotKey>; 3]));
        if manager.is_some() {
            let registered = Arc::clone(&bindings);
            let ctx = ctx.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                if event.state != HotKeyState::Pressed {
                    return;
                }
                let action = registered.lock().ok().and_then(|registered| {
                    registered
                        .iter()
                        .position(|key| key.is_some_and(|key| key.id() == event.id))
                });
                if let Some(index) = action {
                    let _ = tx.send([Action::Toggle, Action::Capture, Action::TogglePins][index]);
                    ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
                }
            }));
        }

        Self {
            actions,
            has_tray: tray.is_some(),
            issues,
            _tray: tray,
            hotkeys: manager,
            bindings,
        }
    }

    pub fn shortcut(&self, index: usize, option: &str) -> anyhow::Result<()> {
        use anyhow::{Context as _, bail};
        #[cfg(windows)]
        if index != 0 {
            return Ok(());
        }
        let Some(manager) = &self.hotkeys else {
            bail!("无法注册系统快捷键")
        };
        let mut bindings = self
            .bindings
            .lock()
            .map_err(|_| anyhow::anyhow!("无法更新快捷键"))?;
        let slot = bindings.get_mut(index).context("快捷键项目不存在")?;
        if option.trim().is_empty() {
            if let Some(previous) = slot.take() {
                let _ = manager.unregister(previous);
            }
            return Ok(());
        }
        let key = option.parse::<HotKey>().context("此组合键不受支持")?;
        if *slot == Some(key) {
            return Ok(());
        }
        manager
            .register(key)
            .context("此快捷键已被占用或无法注册")?;
        if let Some(previous) = *slot
            && let Err(error) = manager.unregister(previous)
        {
            let _ = manager.unregister(key);
            return Err(error).context("无法替换原快捷键");
        }
        *slot = Some(key);
        Ok(())
    }

    pub fn set_paused(&self, paused: bool) {
        let Some(manager) = &self.hotkeys else {
            return;
        };
        let Ok(bindings) = self.bindings.lock() else {
            return;
        };
        for key in bindings.iter().flatten() {
            let _ = if paused {
                manager.unregister(*key)
            } else {
                manager.register(*key)
            };
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
fn tray_pixels() -> Vec<u8> {
    // 22 pt template. Four round viewfinder corners with a four-point glint.
    let mut pixels = vec![0; 44 * 44 * 4];
    for y in 0..44 {
        for x in 0..44 {
            let mut coverage = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let u = ((x as f64 + (sx as f64 + 0.5) / 4.) / 2. - 11.).abs();
                    let v = ((y as f64 + (sy as f64 + 0.5) / 4.) / 2. - 11.).abs();
                    let (a, b) = (u.max(v), u.min(v));
                    let corner = if b > 5. {
                        ((a - 5.).hypot(b - 5.) - 3.).abs()
                    } else {
                        (a - 8.).hypot((3. - b).max(0.))
                    };
                    let sparkle = (4.9 - u).hypot(4.9 - v) >= 4.75 && a < 4.9;
                    coverage += usize::from(corner <= 0.91 || sparkle);
                }
            }
            #[cfg(windows)]
            pixels[(y * 44 + x) * 4..(y * 44 + x) * 4 + 3].copy_from_slice(&[58, 151, 240]);
            pixels[(y * 44 + x) * 4 + 3] = (coverage * 255 / 16) as u8;
        }
    }
    pixels
}

#[cfg(not(any(target_os = "macos", windows)))]
impl Desktop {
    pub fn shortcut(&self, _: usize, _: &str) -> anyhow::Result<()> {
        anyhow::bail!("此平台的系统快捷键适配尚未接入")
    }

    pub fn set_paused(&self, _: bool) {}

    pub fn new(_: &Context) -> Self {
        let (_, actions) = std::sync::mpsc::channel();
        Self {
            actions,
            has_tray: false,
            issues: vec!["此平台会显示历史界面，系统集成待适配".into()],
        }
    }
}
