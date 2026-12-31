use crate::model::{AiAction, AiConfig, Appearance, ColorTheme, ExportFormat, Snapshot};
use eframe::egui::{ColorImage, Context};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

pub enum Event {
    Save(Option<PathBuf>),
    Directory(Option<PathBuf>),
    ConfigExport(Option<PathBuf>),
    ConfigImport(Option<PathBuf>),
    Original(u64),
    Closed(u64),
    Copy(Snapshot, bool),
    Export(Snapshot, bool),
    Record(Snapshot),
    Failure(String),
    Usage(crate::usage::Usage),
    Settings,
    Models(u64, Result<Vec<String>, String>),
}

pub struct NativeUi {
    pub events: Receiver<Event>,
    #[cfg(windows)]
    tx: mpsc::Sender<Event>,
    #[cfg(windows)]
    ctx: Context,
    #[cfg(windows)]
    workspace: std::cell::RefCell<crate::win::workspace::Workspace>,
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use crate::model::{PNG, TEXT};
    use eframe::egui::ViewportId;
    use std::{
        ffi::{CString, c_char},
        os::unix::ffi::{OsStrExt, OsStringExt},
        sync::{OnceLock, mpsc::Sender},
    };

    type Callback = extern "C" fn(u32, u64, *const u8, usize);
    static EVENTS: OnceLock<(Sender<Event>, Context)> = OnceLock::new();
    #[repr(C)]
    struct NativeUsage {
        model: *const c_char,
        input: i64,
        output: i64,
        total: i64,
        cache_read: i64,
        cache_write: i64,
        reasoning: i64,
        duration_ms: i64,
        task: i32,
        limited: bool,
    }

    extern "C" fn usage_callback(usage: &NativeUsage) {
        use crate::usage::{Counts, Usage};
        let Some((tx, ctx)) = EVENTS.get() else {
            return;
        };
        let Some(action) = AiAction::from_usage_code(usage.task) else {
            return;
        };
        if usage.model.is_null() {
            return;
        }
        // The native request keeps its model ID alive only for the callback.
        let model = unsafe { std::ffi::CStr::from_ptr(usage.model) }
            .to_string_lossy()
            .into_owned();
        let known = |value: i64| (value >= 0).then_some(value);
        let _ = tx.send(Event::Usage(Usage {
            at: crate::model::now_ms(),
            action,
            model,
            counts: Counts {
                input: known(usage.input),
                output: known(usage.output),
                total: known(usage.total),
            },
            cache_read: known(usage.cache_read),
            cache_write: known(usage.cache_write),
            reasoning: known(usage.reasoning),
            duration_ms: known(usage.duration_ms),
            limited: usage.limited,
        }));
        ctx.request_repaint_of(ViewportId::ROOT);
    }
    #[repr(C)]
    struct NativeGeneration {
        thinking: *const c_char,
        max_tokens: u32,
        timeout_secs: u32,
        temperature: i32,
        top_p: i32,
    }
    // Matches ZAIConfig in ui.h. Native code copies the strings during the call.
    #[repr(C)]
    struct NativeAiConfig {
        endpoint: *const c_char,
        model: *const c_char,
        vision_model: *const c_char,
        prompts: [*const c_char; 5],
        messages: bool,
        generation: [NativeGeneration; 2],
    }
    unsafe extern "C" {
        fn zheye_set_ui_callback(callback: Callback);
        fn zheye_set_usage_callback(callback: extern "C" fn(&NativeUsage));
        fn zheye_choose_path(kind: u32, directory: *const c_char, filename: *const c_char);
        fn zheye_create_pin(kind: u32, data: *const u8, count: usize) -> u64;
        fn zheye_source_icon(key: *const c_char, rgba: *mut u8) -> bool;
        fn zheye_request_capture_access() -> bool;
        fn zheye_capture_display(id: u32);
        fn zheye_capture_history(record: bool);
        fn zheye_set_appearance(mode: u32);
        fn zheye_set_color_theme(scheme: u32);
        fn zheye_system_is_dark() -> bool;
        fn zheye_toggle_pins_visible();
        fn zheye_launch_at_login_status() -> u32;
        fn zheye_set_launch_at_login(enabled: bool) -> bool;
        fn zheye_set_dock_icon(show: bool);
        fn zheye_activate_app();
        fn zheye_install_app_menu();
        fn zheye_set_ocr_before_ai(enabled: bool);
        fn zheye_warmup_ocr();
        fn zheye_remember_previous_app();
        fn zheye_paste_to_previous();
        fn zheye_ai_config(config: *const NativeAiConfig, key: *const c_char);
        fn zheye_models(ticket: u64, endpoint: *const c_char, key: *const c_char, messages: bool);
        fn zheye_import_legacy_key(account: *const c_char, buffer: *mut u8, capacity: usize)
        -> i32;
        fn zheye_ai_action(data: *const u8, len: usize, image: bool, op: i32);
    }
    pub fn source_icon(name: &str) -> Option<ColorImage> {
        let name = CString::new(name).ok()?;
        let mut bytes = vec![0; 48 * 48 * 4];
        unsafe { zheye_source_icon(name.as_ptr(), bytes.as_mut_ptr()) }
            .then(|| ColorImage::from_rgba_premultiplied([48, 48], &bytes))
    }
    // ZMessage in ui.h. Native data lives only through this callback.
    extern "C" fn callback(kind: u32, id: u64, ptr: *const u8, len: usize) {
        let Some((tx, ctx)) = EVENTS.get() else {
            return;
        };
        let bytes = if ptr.is_null() {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
        };
        let event = match kind {
            0 | 1 => {
                let path =
                    (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(bytes)));
                if kind == 0 {
                    Event::Save(path)
                } else {
                    Event::Directory(path)
                }
            }
            2 => Event::Original(id),
            3 => Event::Closed(id),
            4 => Event::Copy(Snapshot::local(TEXT, bytes), false),
            5 => Event::Record(Snapshot::local(TEXT, bytes)),
            6 | 9 => Event::Copy(Snapshot::local(PNG, bytes), kind == 6),
            7 | 10 => Event::Export(Snapshot::local(PNG, bytes), kind == 7),
            8 => Event::Record(Snapshot::local(PNG, bytes)),
            11 => Event::Failure(String::from_utf8_lossy(&bytes).into_owned()),
            12 => Event::Settings,
            13 => Event::Models(
                id,
                Ok(String::from_utf8_lossy(&bytes)
                    .lines()
                    .map(str::to_owned)
                    .collect()),
            ),
            14 => Event::Models(id, Err(String::from_utf8_lossy(&bytes).into_owned())),
            15 => Event::ConfigExport(
                (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(bytes))),
            ),
            16 => Event::ConfigImport(
                (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(bytes))),
            ),
            _ => return,
        };
        let _ = tx.send(event);
        ctx.request_repaint_of(ViewportId::ROOT);
    }
    impl NativeUi {
        pub fn new(ctx: &Context) -> Self {
            let (tx, events) = mpsc::channel();
            let _ = EVENTS.set((tx, ctx.clone()));
            unsafe {
                zheye_set_ui_callback(callback);
                zheye_set_usage_callback(usage_callback);
                zheye_warmup_ocr();
            }
            Self { events }
        }
        pub fn render(&self, _: &Context) {}
        #[allow(dead_code)]
        pub fn has_overlays(&self) -> bool {
            false
        }
        pub fn capture(&self, id: u32) -> bool {
            if !unsafe { zheye_request_capture_access() } {
                return false;
            }
            unsafe { zheye_capture_display(id) };
            true
        }
        pub fn set_history(&self, record: bool) {
            unsafe { zheye_capture_history(record) }
        }
        pub fn set_experimental_oneocr(&self, _: bool) {}
        pub fn set_experimental_ocr_before_ai(&self, enabled: bool) {
            unsafe { zheye_set_ocr_before_ai(enabled) }
        }
        pub fn remember_previous_app(&self) {
            unsafe { zheye_remember_previous_app() }
        }
        pub fn paste_to_previous(&self) {
            unsafe { zheye_paste_to_previous() }
        }
        pub fn set_appearance(&self, appearance: Appearance) {
            unsafe { zheye_set_appearance(appearance.code()) }
        }
        pub fn set_color_theme(&self, theme: ColorTheme) {
            unsafe { zheye_set_color_theme(theme.code()) }
        }
        pub fn system_is_dark(&self) -> bool {
            unsafe { zheye_system_is_dark() }
        }
        pub fn toggle_pins_visible(&self) {
            unsafe { zheye_toggle_pins_visible() }
        }
        pub fn launch_at_login_status(&self) -> u32 {
            unsafe { zheye_launch_at_login_status() }
        }
        pub fn set_launch_at_login(&self, enabled: bool) -> bool {
            unsafe { zheye_set_launch_at_login(enabled) }
        }
        pub fn set_dock_icon(&self, show: bool) {
            unsafe { zheye_set_dock_icon(show) }
        }
        pub fn activate_app(&self) {
            unsafe { zheye_activate_app() }
        }
        pub fn install_app_menu(&self) {
            unsafe { zheye_install_app_menu() }
        }
        pub fn choose_config_path(&self, save: bool) {
            let kind = if save { 3 } else { 4 };
            let name = save.then(|| CString::new("折页配置.json").unwrap());
            unsafe {
                zheye_choose_path(
                    kind,
                    std::ptr::null(),
                    name.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                )
            }
        }
        pub fn choose_path(
            &self,
            directory: Option<&Path>,
            format: Option<ExportFormat>,
            filename: Option<&str>,
        ) {
            let path = directory.and_then(|p| CString::new(p.as_os_str().as_bytes()).ok());
            let name = filename.and_then(|s| CString::new(s).ok());
            let kind = match format {
                Some(ExportFormat::Png) => 0,
                Some(ExportFormat::Jpeg) => 1,
                None => 2,
            };
            unsafe {
                zheye_choose_path(
                    kind,
                    path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                    name.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                )
            }
        }
        pub fn pin(&self, snapshot: &Snapshot) -> Option<u64> {
            let id = if let Some(Some(path)) = snapshot.paths().next() {
                let bytes = path.as_os_str().as_bytes();
                unsafe { zheye_create_pin(2, bytes.as_ptr(), bytes.len()) }
            } else if let Some(image) = snapshot.image_format() {
                unsafe { zheye_create_pin(1, image.data.as_ptr(), image.data.len()) }
            } else {
                let text = snapshot.plain_text();
                unsafe { zheye_create_pin(0, text.as_ptr(), text.len()) }
            };
            (id != 0).then_some(id)
        }
        pub fn assistant(&self, snapshot: &Snapshot, action: AiAction) {
            let op = action as i32;
            if let Some(image) = snapshot.image_format() {
                unsafe { zheye_ai_action(image.data.as_ptr(), image.data.len(), true, op) }
            } else {
                let text = snapshot.plain_text();
                unsafe { zheye_ai_action(text.as_ptr(), text.len(), false, op) }
            }
        }
        pub fn import_legacy_key(
            &self,
            endpoint: &str,
        ) -> Result<zeroize::Zeroizing<String>, &'static str> {
            let account = CString::new(endpoint).map_err(|_| "地址无效")?;
            let mut bytes = zeroize::Zeroizing::new(vec![0; crate::credentials::MAX_SECRET]);
            let length = unsafe {
                zheye_import_legacy_key(account.as_ptr(), bytes.as_mut_ptr(), bytes.len())
            };
            match length {
                0 => Err("钥匙串中没有此地址的旧密钥"),
                n if n > 0 => std::str::from_utf8(&bytes[..n as usize])
                    .map(|s| zeroize::Zeroizing::new(s.to_owned()))
                    .map_err(|_| "旧密钥格式无效"),
                _ => Err("未能导入，可直接粘贴 API 密钥"),
            }
        }

        pub fn list_models(&self, ticket: u64, endpoint: &str, key: &str, messages: bool) -> bool {
            use zeroize::Zeroize;
            let (Ok(base), Ok(secret)) = (CString::new(endpoint), CString::new(key)) else {
                return false;
            };
            unsafe { zheye_models(ticket, base.as_ptr(), secret.as_ptr(), messages) };
            secret.into_bytes_with_nul().zeroize();
            true
        }
        pub fn ai_config(&self, config: &AiConfig, key: &str) -> bool {
            let (Ok(endpoint), Ok(model), Ok(vision_model), Ok(secret), Ok(prompts)) = (
                CString::new(config.endpoint.trim().trim_end_matches('/')),
                CString::new(config.text_model()),
                CString::new(config.vision_model.as_str()),
                CString::new(key),
                config
                    .prompts
                    .iter()
                    .map(|s| CString::new(s.as_str()))
                    .collect::<Result<Vec<_>, _>>(),
            ) else {
                return false;
            };
            let modes = config
                .generation
                .map(|g| CString::new(g.thinking.key()).unwrap());
            let options = NativeAiConfig {
                endpoint: endpoint.as_ptr(),
                model: model.as_ptr(),
                vision_model: vision_model.as_ptr(),
                prompts: std::array::from_fn(|i| prompts[i].as_ptr()),
                messages: config.messages_api(),
                generation: std::array::from_fn(|i| {
                    let g = config.generation[i];
                    NativeGeneration {
                        thinking: modes[i].as_ptr(),
                        max_tokens: g.max_tokens,
                        timeout_secs: g.timeout_secs,
                        temperature: g.temperature.map_or(-1, i32::from),
                        top_p: g.top_p.map_or(-1, i32::from),
                    }
                }),
            };
            unsafe { zheye_ai_config(&options, secret.as_ptr()) };
            use zeroize::Zeroize;
            secret.into_bytes_with_nul().zeroize();
            true
        }
    }
}

#[cfg(windows)]
mod win_ui {
    use super::*;
    use eframe::egui::ViewportId;

    pub fn source_icon(name: &str) -> Option<ColorImage> {
        crate::win::source_icon(name)
    }

    impl NativeUi {
        pub fn new(ctx: &Context) -> Self {
            let (tx, events) = mpsc::channel();
            let workspace = crate::win::workspace::Workspace::new(ctx.clone(), tx.clone());
            Self {
                events,
                tx,
                ctx: ctx.clone(),
                workspace: std::cell::RefCell::new(workspace),
            }
        }
        pub fn render(&self, ctx: &Context) {
            self.workspace.borrow_mut().render(ctx);
        }
        pub fn has_overlays(&self) -> bool {
            self.workspace.borrow().has_overlays()
        }
        pub fn capture(&self, id: u32) -> bool {
            self.workspace.borrow_mut().start_capture(id)
        }
        pub fn set_history(&self, record: bool) {
            self.workspace.borrow_mut().set_history(record);
        }
        pub fn set_experimental_oneocr(&self, enabled: bool) {
            self.workspace
                .borrow_mut()
                .set_experimental_oneocr(enabled);
        }
        pub fn set_experimental_ocr_before_ai(&self, enabled: bool) {
            self.workspace
                .borrow_mut()
                .set_experimental_ocr_before_ai(enabled);
        }
        pub fn set_appearance(&self, _: Appearance) {}
        pub fn set_color_theme(&self, _: ColorTheme) {}
        pub fn system_is_dark(&self) -> bool {
            crate::win::system_is_dark()
        }
        pub fn toggle_pins_visible(&self) {
            self.workspace.borrow_mut().toggle_pins_visible();
        }
        pub fn launch_at_login_status(&self) -> u32 {
            crate::win::login_status()
        }
        pub fn set_launch_at_login(&self, enabled: bool) -> bool {
            crate::win::set_login(enabled)
        }
        pub fn set_dock_icon(&self, _: bool) {}
        pub fn activate_app(&self) {}
        pub fn install_app_menu(&self) {}
        pub fn choose_config_path(&self, save: bool) {
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let path = if save {
                    crate::win::choose_save_file(
                        None,
                        Some("折页配置.json"),
                        &[("JSON 配置文件 (*.json)", "*.json"), ("所有文件 (*.*)", "*.*")],
                        "json",
                    )
                } else {
                    crate::win::choose_open_file(
                        None,
                        &[("JSON 配置文件 (*.json)", "*.json"), ("所有文件 (*.*)", "*.*")],
                    )
                };
                let _ = tx.send(if save {
                    Event::ConfigExport(path)
                } else {
                    Event::ConfigImport(path)
                });
                ctx.request_repaint_of(ViewportId::ROOT);
            });
        }
        pub fn choose_path(
            &self,
            directory: Option<&Path>,
            format: Option<ExportFormat>,
            filename: Option<&str>,
        ) {
            let dir = directory.map(Path::to_path_buf);
            let name = filename.map(str::to_owned);
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let ev = match format {
                    None => Event::Directory(crate::win::choose_folder(dir.as_deref())),
                    Some(fmt) => {
                        let (filters, ext) = match fmt {
                            ExportFormat::Png => (
                                [("PNG 图片 (*.png)", "*.png"), ("所有文件 (*.*)", "*.*")],
                                "png",
                            ),
                            ExportFormat::Jpeg => (
                                [("JPEG 图片 (*.jpg;*.jpeg)", "*.jpg;*.jpeg"), ("所有文件 (*.*)", "*.*")],
                                "jpg",
                            ),
                        };
                        let default_name = name
                            .as_deref()
                            .unwrap_or(if fmt == ExportFormat::Jpeg {
                                "折页截图.jpg"
                            } else {
                                "折页截图.png"
                            });
                        Event::Save(crate::win::choose_save_file(
                            dir.as_deref(),
                            Some(default_name),
                            &filters,
                            ext,
                        ))
                    }
                };
                let _ = tx.send(ev);
                ctx.request_repaint_of(ViewportId::ROOT);
            });
        }
        pub fn pin(&self, snapshot: &Snapshot) -> Option<u64> {
            self.workspace.borrow_mut().pin_snapshot(snapshot)
        }
        pub fn assistant(&self, snapshot: &Snapshot, action: AiAction) {
            self.workspace
                .borrow_mut()
                .assistant_from_clipboard(snapshot, action);
        }
        pub fn list_models(&self, ticket: u64, endpoint: &str, key: &str, messages: bool) -> bool {
            self.workspace
                .borrow()
                .list_models(ticket, endpoint, key, messages)
        }
        pub fn import_legacy_key(
            &self,
            _: &str,
        ) -> Result<zeroize::Zeroizing<String>, &'static str> {
            Err("仅 macOS 旧版支持导入")
        }
        pub fn ai_config(&self, config: &AiConfig, key: &str) -> bool {
            self.workspace.borrow_mut().set_ai_config(config, key);
            true
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::source_icon;
#[cfg(windows)]
pub use win_ui::source_icon;
#[cfg(not(any(target_os = "macos", windows)))]
pub fn source_icon(_: &str) -> Option<ColorImage> {
    None
}
#[cfg(not(any(target_os = "macos", windows)))]
impl NativeUi {
    pub fn new(_: &Context) -> Self {
        Self {
            events: mpsc::channel().1,
        }
    }
    pub fn render(&self, _: &Context) {}
    pub fn has_overlays(&self) -> bool {
        false
    }
    pub fn capture(&self, _: u32) -> bool {
        false
    }
    pub fn set_history(&self, _: bool) {}
    pub fn set_experimental_oneocr(&self, _: bool) {}
    pub fn set_experimental_ocr_before_ai(&self, _: bool) {}
    pub fn set_appearance(&self, _: Appearance) {}
    pub fn set_color_theme(&self, _: ColorTheme) {}
    pub fn system_is_dark(&self) -> bool {
        false
    }
    pub fn toggle_pins_visible(&self) {}
    pub fn launch_at_login_status(&self) -> u32 {
        3
    }
    pub fn set_launch_at_login(&self, _: bool) -> bool {
        false
    }
    pub fn set_dock_icon(&self, _: bool) {}
    pub fn activate_app(&self) {}
    pub fn install_app_menu(&self) {}
    pub fn choose_config_path(&self, _: bool) {}
    pub fn choose_path(&self, _: Option<&Path>, _: Option<ExportFormat>, _: Option<&str>) {}
    pub fn pin(&self, _: &Snapshot) -> Option<u64> {
        None
    }
    pub fn assistant(&self, _: &Snapshot, _: AiAction) {}
    pub fn list_models(&self, _: u64, _: &str, _: &str, _: bool) -> bool {
        false
    }
    pub fn import_legacy_key(&self, _: &str) -> Result<zeroize::Zeroizing<String>, &'static str> {
        Err("仅 macOS 旧版支持导入")
    }
    pub fn ai_config(&self, _: &AiConfig, _: &str) -> bool {
        false
    }
}
