use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::Result;
use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, FontId, Frame, Id, Key, Layout, Margin, Pos2,
    Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextureHandle, TextureOptions,
    Ui, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel, pos2, vec2,
};
use zeroize::Zeroize;

use crate::{
    clipboard::Clipboard,
    desktop::{self, Action, Desktop},
    generation::{Generation, Profile, Thinking},
    icons,
    model::{
        AiAction, AiConfig, Appearance, Category, ColorTheme, Config, DEFAULT_FILENAME_TEMPLATE,
        Entry, ExportFormat, Kind, PAGE_SIZE, Snapshot, render_filename,
    },
    native_ui::{self, NativeUi},
    theme,
    worker::{Event, Job, Worker},
};

const CARD_WIDTH: f32 = 258.0;
const CARD_HEIGHT: f32 = 180.0;
const CARD_GAP: f32 = 12.0;
pub const PANEL_HEIGHT: f32 = 267.0;

struct TabPress {
    category: String,
    origin: Pos2,
    started: f64,
    active: bool,
    moved: bool,
}

struct TabHold {
    pressed_at: Instant,
    shift: bool,
    chord_used: bool,
}

struct ContentEditor {
    id: i64,
    text: String,
    conflict: Option<String>,
    focus: bool,
}

enum UpdateUiState {
    Idle {
        last_checked: Option<Instant>,
        message: Option<(bool, String)>,
    },
    Checking {
        silent: bool,
        rx: std::sync::mpsc::Receiver<Result<crate::updater::UpdateCheck, String>>,
    },
    Available {
        info: crate::updater::ReleaseInfo,
        error: Option<String>,
    },
    Downloading {
        info: crate::updater::ReleaseInfo,
        progress: std::sync::Arc<crate::updater::DownloadProgress>,
        rx: std::sync::mpsc::Receiver<Result<crate::updater::ApplyOutcome, String>>,
    },
}

pub struct App {
    #[cfg(windows)]
    panel: crate::win::Panel,
    #[cfg(windows)]
    root_waking_for_overlay: bool,
    #[cfg(windows)]
    child_viewport_alive: bool,
    clipboard: Clipboard,
    desktop: Desktop,
    worker: Worker,
    native: NativeUi,
    pins: HashMap<u64, Snapshot>,
    pending_export: Option<(Snapshot, ExportFormat, bool)>,
    config: Config,
    config_revision: u64,
    recording_shortcut: Option<usize>,
    latched_modifiers: (egui::Modifiers, Instant),
    categories: Vec<Category>,
    entries: Vec<Entry>,
    thumbnails: HashMap<i64, TextureHandle>,
    requested: HashSet<i64>,
    category: String,
    search: String,
    selection: Option<i64>,
    notice: String,
    busy: bool,
    pending_query: Option<Instant>,
    generation: u64,
    exhausted: bool,
    visible: bool,
    panel_pinned: bool,
    once_focused: bool,
    opened: Instant,
    settings_open: bool,
    settings_epoch: u64,
    settings_tab: usize,
    search_open: bool,
    focus_search: bool,
    ime_composing: bool,
    placed: bool,
    sources: HashMap<String, Option<TextureHandle>>,
    ai: AiConfig,
    catalog: ModelChoices,
    ai_tab: usize,
    image_params: bool,
    usage_filter: crate::usage::Filter,
    usage_query: Option<crate::usage::Filter>,
    usage_page: Option<crate::usage::Page>,
    usage_error: Option<String>,
    prompt_action: AiAction,
    api_key: String,
    credentials: crate::credentials::Credentials,
    stored_key: bool,
    ai_status: String,
    clipboard_notice: Option<String>,
    update_state: UpdateUiState,
    #[cfg(windows)]
    oneocr_notice: Option<(bool, String)>,
    #[cfg(windows)]
    oneocr_copy_rx: Option<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
    adding: Option<String>,
    edit_tab: Option<String>,
    press: Option<TabPress>,
    tab_hold: Option<TabHold>,
    editing_note: Option<(i64, String)>,
    focus_note: bool,
    editing_content: Option<ContentEditor>,
    undo_unassign: Option<(String, i64, Instant)>,
    moving_entry: Option<i64>,
    undo: Option<(String, Instant)>,
    scroll_epoch: u32,
    reveal_selected: bool,
    data_ready: bool,
    login_status: u32,
    cached_system_dark: (bool, Instant),
    applied_theme: Option<(bool, ColorTheme, Appearance)>,
}

impl App {
    pub fn new(ctx: &Context, root: PathBuf) -> Result<Self> {
        let native = NativeUi::new(ctx);
        native.install_app_menu();
        let dark = native.system_is_dark();
        let login_status = native.launch_at_login_status();
        let desktop = Desktop::new(ctx);
        ctx.set_visuals(theme::visuals(dark, ColorTheme::Graphite));

        let notice = desktop.issues.join(" · ");
        let credentials = crate::credentials::Credentials::new(&root);
        let worker = Worker::start(root, ctx.clone())?;
        Ok(Self {
            #[cfg(windows)]
            panel: crate::win::Panel::default(),
            #[cfg(windows)]
            root_waking_for_overlay: false,
            #[cfg(windows)]
            child_viewport_alive: false,
            clipboard: Clipboard::new(),
            desktop,
            worker,
            native,
            pins: HashMap::new(),
            pending_export: None,
            config: Config::default(),
            config_revision: 0,
            recording_shortcut: None,
            latched_modifiers: (egui::Modifiers::NONE, Instant::now()),
            categories: Vec::new(),
            entries: Vec::new(),
            thumbnails: HashMap::new(),
            requested: HashSet::new(),
            category: "all".into(),
            search: String::new(),
            selection: None,
            notice,
            busy: false,
            pending_query: None,
            generation: 0,
            exhausted: false,
            visible: true,
            panel_pinned: false,
            once_focused: false,
            opened: Instant::now(),
            settings_open: false,
            settings_epoch: 0,
            settings_tab: 0,
            search_open: false,
            focus_search: false,
            ime_composing: false,
            placed: false,
            sources: HashMap::new(),
            ai: AiConfig::default(),
            catalog: ModelChoices::default(),
            ai_tab: 0,
            image_params: false,
            usage_filter: Default::default(),
            usage_query: None,
            usage_page: None,
            usage_error: None,
            prompt_action: AiAction::VisionOcr,
            api_key: String::new(),
            credentials,
            stored_key: false,
            ai_status: String::new(),
            clipboard_notice: None,
            update_state: UpdateUiState::Idle {
                last_checked: None,
                message: None,
            },
            #[cfg(windows)]
            oneocr_notice: None,
            #[cfg(windows)]
            oneocr_copy_rx: None,
            adding: None,
            edit_tab: None,
            press: None,
            tab_hold: None,
            editing_note: None,
            focus_note: false,
            editing_content: None,
            undo_unassign: None,
            moving_entry: None,
            undo: None,
            scroll_epoch: 0,
            reveal_selected: false,
            data_ready: false,
            login_status,
            cached_system_dark: (dark, Instant::now()),
            applied_theme: Some((dark, ColorTheme::Graphite, Appearance::System)),
        })
    }

    fn send(&mut self, job: Job) {
        if self.worker.tx.send(job).is_err() {
            self.notice = "本地历史后台已停止".into();
        }
    }

    fn refresh(&mut self, reset: bool) {
        if !self.data_ready {
            return;
        }
        self.generation += 1;
        self.busy = true;
        if reset {
            self.scroll_epoch = self.scroll_epoch.wrapping_add(1);
            self.selection = None;
            self.entries.clear();
        }
        self.send(Job::Page {
            ticket: self.generation,
            category: self.category.clone(),
            query: self.search.clone(),
            before: None,
        });
    }

    fn next_page(&mut self) {
        if self.busy || self.exhausted {
            return;
        }
        let Some(last) = self.entries.last() else {
            return;
        };
        let before = Some((last.copied_at, last.id));
        self.busy = true;
        self.send(Job::Page {
            ticket: self.generation,
            category: self.category.clone(),
            query: self.search.clone(),
            before,
        });
    }

    fn visibility(&mut self, ctx: &Context, visible: bool) {
        if !self.desktop.has_tray && !visible {
            return;
        }
        self.visible = visible;
        if !visible
            && let Some(name) = self.adding.take()
            && !name.trim().is_empty()
        {
            self.send(Job::Add(name.trim().to_owned()));
        }
        if !visible
            && let Some((id, draft)) = self.editing_note.take()
        {
            self.send(Job::Note(id, draft));
        }
        self.focus_note = false;
        self.ime_composing = false;
        self.tab_hold = None;
        self.edit_tab = None;
        self.press = None;
        self.moving_entry = None;
        self.once_focused = false;
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(visible));
        if visible {
            #[cfg(target_os = "macos")]
            self.native.remember_previous_app();
            #[cfg(windows)]
            {
                self.root_waking_for_overlay = false;
                self.panel.show(self.settings_open);
            }
            self.opened = Instant::now();
            if !self.panel_pinned && self.search.is_empty() {
                self.selection = self.entries.first().map(|entry| entry.id);
                self.scroll_epoch = self.scroll_epoch.wrapping_add(1);
                self.reveal_selected = false;
            }
            if !self.settings_open && self.adding.is_none() {
                self.search_open = !self.search.is_empty();
                self.focus_search = true;
            }
            self.dock(ctx);
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            ctx.request_repaint();
        }
    }

    fn dock(&self, ctx: &Context) {
        #[cfg(windows)]
        self.panel.dock(ctx.zoom_factor());
        if let Some(screen) = desktop::cursor_screen() {
            let work = screen.work;
            ctx.send_viewport_cmd_to(
                ViewportId::ROOT,
                ViewportCommand::InnerSize(vec2(work.width(), PANEL_HEIGHT)),
            );
            ctx.send_viewport_cmd_to(
                ViewportId::ROOT,
                ViewportCommand::OuterPosition(pos2(
                    work.left(),
                    work.bottom() - PANEL_HEIGHT,
                )),
            );
        }
        let level = if self.panel_pinned {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::WindowLevel(level));
    }

    fn start_capture(&mut self, ctx: &Context) {
        let Some(screen) = desktop::cursor_screen() else {
            self.notice = "无法确定当前显示器".into();
            self.visibility(ctx, true);
            return;
        };
        if !self.native.capture(screen.id) {
            self.notice = if cfg!(windows) {
                "无法捕获当前显示器画面，请重试。".into()
            } else {
                "请在 macOS「隐私与安全性 → 屏幕与系统音频录制」允许折页截图，然后重新启动。"
                    .into()
            };
            self.visibility(ctx, true);
            return;
        }
    }

    fn record_current(&mut self) {
        match self.clipboard.read() {
            Ok(Some(snapshot)) => self.send(Job::Record(snapshot)),
            Ok(None) => self.notice = "当前剪贴板没有可保存的内容".into(),
            Err(error) => self.notice = error.to_string(),
        }
        self.clipboard.reset_observation();
    }

    fn apply_clipboard(&mut self, ctx: &Context, snapshot: &Snapshot) {
        match self.clipboard.write(snapshot) {
            Ok(()) => {
                self.notice = "已复制 · 在原应用粘贴".into();
                if !self.panel_pinned {
                    self.visibility(ctx, false);
                }
            }
            Err(error) => self.notice = error.to_string(),
        }
    }

    fn sync_theme(&mut self, ctx: &Context) -> bool {
        let sys_dark = if self.config.appearance == Appearance::System {
            if self.cached_system_dark.1.elapsed() >= Duration::from_secs(1) {
                self.cached_system_dark = (self.native.system_is_dark(), Instant::now());
            }
            self.cached_system_dark.0
        } else {
            self.cached_system_dark.0
        };
        let dark = match self.config.appearance {
            Appearance::Light => false,
            Appearance::Dark => true,
            Appearance::System => sys_dark,
        };
        let next = (dark, self.config.color_theme, self.config.appearance);
        if self.applied_theme != Some(next) {
            self.applied_theme = Some(next);
            ctx.set_visuals(theme::visuals(dark, self.config.color_theme));
            self.apply_viewport_theme(ctx);
        }
        dark
    }

    fn apply_viewport_theme(&self, ctx: &Context) {
        let sys_theme = match self.config.appearance {
            Appearance::System => egui::SystemTheme::SystemDefault,
            Appearance::Light => egui::SystemTheme::Light,
            Appearance::Dark => egui::SystemTheme::Dark,
        };
        ctx.send_viewport_cmd(ViewportCommand::SetTheme(sys_theme));
    }

    fn effective_dock_icon(&self) -> bool {
        self.config.show_dock_icon || self.settings_open
    }

    fn configure(&mut self, config: Config) {
        if self.config != config {
            self.native.set_history(config.screenshot_history);
            self.native.set_appearance(config.appearance);
            self.native.set_color_theme(config.color_theme);
            self.config = config.clone();
            self.native.set_dock_icon(self.effective_dock_icon());
            self.config_revision += 1;
            self.send(Job::Configure(config, self.config_revision));
        }
    }

    fn open_pin(&mut self, snapshot: Snapshot) {
        if snapshot.paths().next().is_some() {
            for item in snapshot.items {
                let file = Snapshot {
                    items: vec![item],
                    ..Snapshot::default()
                };
                if file.paths().next().is_some()
                    && let Some(id) = self.native.pin(&file)
                {
                    self.pins.insert(id, file);
                }
            }
        } else if let Some(id) = self.native.pin(&snapshot) {
            if snapshot.image_format().is_none() {
                self.pins.insert(id, snapshot);
            }
        } else {
            self.notice = "此条内容无法打开为钉图或文本便签".into();
        }
    }

    fn choose_export(&mut self, snapshot: Snapshot, history: bool) {
        let format = self.config.export_format;
        self.pending_export = Some((snapshot, format, history));
        let filename = render_filename(
            &self.config.filename_template,
            format.extension(),
            crate::model::now_ms(),
        );
        self.native
            .choose_path(
                self.config.export_directory.as_deref(),
                Some(format),
                Some(&filename),
            );
    }

    fn native_action(&mut self, ctx: &Context, event: native_ui::Event) {
        match event {
            native_ui::Event::Save(path) => {
                if let Some((snapshot, format, history)) = self.pending_export.take()
                    && let Some(path) = path
                {
                    self.worker
                        .export(ctx.clone(), snapshot, path, format, history);
                }
            }
            native_ui::Event::Directory(Some(directory)) => {
                self.configure(Config {
                    export_directory: Some(directory),
                    ..self.config.clone()
                });
            }
            native_ui::Event::Directory(None) => {}
            native_ui::Event::ConfigExport(Some(path)) => {
                let key = self.credentials.get(&self.config.ai.endpoint).ok();
                let json = crate::backup::export_json(
                    &self.config,
                    key.as_deref().map(String::as_str),
                );
                let result = (|| -> std::io::Result<()> {
                    use std::io::Write;
                    let mut opts = std::fs::OpenOptions::new();
                    opts.write(true).create(true).truncate(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        opts.mode(0o600);
                    }
                    let mut file = opts.open(&path)?;
                    file.write_all(json.as_bytes())
                })();
                match result {
                    Ok(()) => self.clipboard_notice = Some("已导出全部配置（含 API 密钥，请妥善保管）".into()),
                    Err(error) => {
                        self.clipboard_notice = Some(format!("导出配置失败：{error}"))
                    }
                }
            }
            native_ui::Event::ConfigExport(None) => {}
            native_ui::Event::ConfigImport(Some(path)) => {
                match std::fs::read_to_string(&path)
                    .map_err(anyhow::Error::from)
                    .and_then(|text| crate::backup::import_json(&text, &self.config))
                {
                    Ok((imported, api_key)) => {
                        self.desktop.issues.clear();
                        for (index, option) in imported.shortcuts.iter().enumerate() {
                            if let Err(error) = self.desktop.shortcut(index, option) {
                                self.desktop.issues.push(format!(
                                    "{}：{error}",
                                    ["剪贴板历史", "屏幕截图", "隐藏/显示所有钉图"][index]
                                ));
                            }
                        }
                        if let Some(secret) = api_key {
                            let _ = self.credentials.put(&imported.ai.endpoint, &secret);
                        }
                        self.ai = imported.ai.clone();
                        self.stored_key = self.credentials.contains(&self.ai.endpoint);
                        if let Ok(secret) = self.credentials.get(&self.ai.endpoint) {
                            self.native.ai_config(&self.ai, &secret);
                        }
                        self.configure(imported);
                        self.clipboard_notice = Some("已导入全部配置".into());
                    }
                    Err(error) => {
                        self.clipboard_notice = Some(format!("导入配置失败：{error}"))
                    }
                }
            }
            native_ui::Event::ConfigImport(None) => {}
            native_ui::Event::Closed(id) => {
                self.pins.remove(&id);
            }
            native_ui::Event::Original(id) => {
                if let Some(snapshot) = self.pins.get(&id)
                    && let Err(error) = self.clipboard.write(snapshot)
                {
                    self.notice = error.to_string();
                    self.visibility(ctx, true);
                }
            }
            native_ui::Event::Copy(snapshot, shot) => {
                self.apply_clipboard(ctx, &snapshot);
                if shot && self.config.screenshot_history {
                    self.send(Job::Record(snapshot));
                }
            }
            native_ui::Event::Export(snapshot, shot) => {
                self.choose_export(snapshot, shot && self.config.screenshot_history)
            }
            native_ui::Event::Record(snapshot) => {
                self.send(Job::Record(snapshot));
            }
            native_ui::Event::Usage(record) => self.send(Job::RecordUsage(record)),
            native_ui::Event::Failure(detail) => {
                self.notice = detail;
                self.visibility(ctx, true);
            }
            native_ui::Event::Models(ticket, result) => self.catalog.complete(ticket, result),
            native_ui::Event::Settings => {
                self.settings_tab = 3;
                self.ai_tab = 0;
                self.open_settings(ctx);
                self.visibility(ctx, true);
            }
        }
    }

    fn process(&mut self, ctx: &Context) {
        if !self.placed {
            self.placed = true;
            #[cfg(windows)]
            if std::env::args_os().any(|arg| arg == "--background") {
                self.visibility(ctx, false);
            }
            self.dock(ctx);
        }
        while let Ok(event) = self.native.events.try_recv() {
            self.native_action(ctx, event);
        }
        while let Ok(action) = self.desktop.actions.try_recv() {
            match action {
                Action::Toggle => self.visibility(ctx, !self.visible),
                Action::Capture => self.start_capture(ctx),
                Action::TogglePins => self.native.toggle_pins_visible(),
                Action::Settings => {
                    self.open_settings(ctx);
                    self.visibility(ctx, true);
                }
                Action::Quit => {
                    self.visible = false;
                    self.desktop.has_tray = false;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        while let Ok(event) = self.worker.rx.try_recv() {
            match event {
                Event::Setup(config, categories) => {
                    for (index, option) in config.shortcuts.iter().enumerate() {
                        if let Err(error) = self.desktop.shortcut(index, option) {
                            self.desktop.issues.push(format!(
                                "{}：{error}",
                                ["剪贴板历史", "屏幕截图", "隐藏/显示所有钉图"][index]
                            ));
                        }
                    }
                    #[cfg(windows)]
                    if !self.desktop.issues.is_empty() {
                        self.notice = self.desktop.issues.join(" · ");
                    }
                    self.native.set_appearance(config.appearance);
                    self.native.set_color_theme(config.color_theme);
                    self.native.set_dock_icon(config.show_dock_icon || self.settings_open);
                    self.ai = config.ai.clone();
                    self.stored_key = self.credentials.contains(&self.ai.endpoint);
                    match self.credentials.get(&self.ai.endpoint) {
                        Ok(secret) => {
                            self.native.ai_config(&self.ai, &secret);
                        }
                        Err(_) => {
                            self.ai_status = "无法读取本地密钥，请重新填写并保存".into();
                        }
                    }
                    self.native.set_history(config.screenshot_history);
                    self.native
                        .set_experimental_oneocr(config.experimental_oneocr);
                    self.native
                        .set_experimental_ocr_before_ai(config.experimental_ocr_before_ai);
                    self.config = config;
                    self.categories = categories;
                    self.data_ready = true;
                    self.refresh(false);
                }
                Event::Configured(config, revision) if revision == self.config_revision => {
                    self.native.set_appearance(config.appearance);
                    self.native.set_color_theme(config.color_theme);
                    self.native.set_dock_icon(config.show_dock_icon || self.settings_open);
                    self.native.set_history(config.screenshot_history);
                    self.native
                        .set_experimental_oneocr(config.experimental_oneocr);
                    self.native
                        .set_experimental_ocr_before_ai(config.experimental_ocr_before_ai);
                    self.config = config;
                    self.refresh(false);
                }
                Event::Configured(..) => {}
                Event::Categories(categories) => {
                    self.categories = categories;
                    if !self.categories.iter().any(|item| item.id == self.category) {
                        self.category = "all".into();
                    }
                    self.refresh(false);
                }
                Event::Page {
                    ticket,
                    appended,
                    entries,
                } if ticket == self.generation => {
                    self.exhausted = entries.len() < PAGE_SIZE;
                    if appended {
                        self.entries.extend(entries);
                    } else {
                        self.entries = entries;
                    }
                    if !self
                        .entries
                        .iter()
                        .any(|entry| Some(entry.id) == self.selection)
                    {
                        self.selection = self.entries.first().map(|entry| entry.id);
                    }
                    self.busy = false;
                }
                Event::Page { .. } => {}
                Event::Changed => self.refresh(false),
                Event::LoadedForEdit(id, text) => {
                    self.editing_content = Some(ContentEditor {
                        id,
                        text,
                        conflict: None,
                        focus: true,
                    });
                }
                Event::TextUpdated {
                    merged_unprotected,
                    merged_protected,
                    ..
                } => {
                    self.editing_content = None;
                    self.notice = if merged_protected {
                        "已更新内容并合并覆盖重复记录".into()
                    } else if merged_unprotected {
                        "已更新内容并清理重复历史".into()
                    } else {
                        "已更新内容".into()
                    };
                    self.focus_search = true;
                    self.refresh(false);
                }
                Event::TextConflict {
                    id,
                    favorite,
                    has_note,
                    in_group,
                } => {
                    if let Some(editor) = &mut self.editing_content
                        && editor.id == id
                    {
                        let mut reasons = Vec::new();
                        if favorite {
                            reasons.push("已收藏");
                        }
                        if in_group {
                            reasons.push("在分组中");
                        }
                        if has_note {
                            reasons.push("有备注");
                        }
                        editor.conflict = Some(format!(
                            "已存在相同内容的记录（{}）",
                            reasons.join("、")
                        ));
                    }
                }
                #[cfg(windows)]
                Event::Paste(snapshot, opened) => {
                    if self.visible && self.opened == opened {
                        match self.clipboard.write(&snapshot) {
                            Ok(()) if self.panel.paste() => {
                                self.notice.clear();
                                if !self.panel_pinned {
                                    self.visibility(ctx, false);
                                }
                            }
                            Ok(()) => self.notice = "已复制，无法自动粘贴，请在原窗口按 Ctrl+V".into(),
                            Err(error) => self.notice = error.to_string(),
                        }
                    }
                    self.refresh(false);
                }
                Event::Restore(snapshot) => {
                    self.apply_clipboard(ctx, &snapshot);
                    self.refresh(false);
                }
                Event::Pin(snapshot) => self.open_pin(snapshot),
                Event::Assistant(snapshot, op) => self.native.assistant(&snapshot, op),
                Event::UsageChanged => {
                    self.usage_query = None;
                    self.usage_error = None;
                    if self.settings_open {
                        let prefs_id =
                            ViewportId::from_hash_of(("preferences", self.settings_epoch));
                        ctx.request_repaint_of(prefs_id);
                    }
                    ctx.request_repaint();
                }
                Event::Usage(page) => {
                    self.usage_error = None;
                    if self.usage_query == Some(page.filter) {
                        self.usage_page = Some(page);
                    }
                    if self.settings_open {
                        let prefs_id =
                            ViewportId::from_hash_of(("preferences", self.settings_epoch));
                        ctx.request_repaint_of(prefs_id);
                    }
                }
                Event::UsageError(error) => {
                    self.usage_error = Some(error);
                    if self.settings_open {
                        let prefs_id =
                            ViewportId::from_hash_of(("preferences", self.settings_epoch));
                        ctx.request_repaint_of(prefs_id);
                    }
                }
                Event::Source(source, image) => {
                    let texture = image.map(|image| {
                        ctx.load_texture("source-icon", image, TextureOptions::LINEAR)
                    });
                    self.sources.insert(source, texture);
                }
                Event::Exported(path, history) => {
                    self.notice = format!("已保存到 {}", path.display());
                    if let Some(snapshot) = history {
                        self.send(Job::Record(snapshot));
                    }
                }
                Event::CaptureError(error) => {
                    self.notice = error;
                    self.visibility(ctx, true);
                }
                Event::ClipboardStatus(status) => self.clipboard_notice = status,
                Event::Thumb(id, image) => {
                    if let Some(image) = image {
                        if self.thumbnails.len() >= 96
                            && let Some(old) = self.thumbnails.keys().copied().min()
                        {
                            self.thumbnails.remove(&old);
                            self.requested.remove(&old);
                        }
                        self.thumbnails.insert(
                            id,
                            ctx.load_texture(
                                format!("thumbnail-{id}"),
                                image,
                                TextureOptions::LINEAR,
                            ),
                        );
                    }
                }
                Event::Error(error) => {
                    self.notice = error;
                    self.busy = false;
                }
            }
        }

        let now = Instant::now();
        if self.pending_query.is_some_and(|deadline| deadline <= now) {
            self.pending_query = None;
            self.refresh(true);
        }
        if let Some(deadline) = self.pending_query {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
        if self
            .undo
            .as_ref()
            .is_some_and(|(_, deadline)| *deadline <= now)
        {
            self.undo = None;
        }
        if let Some((_, deadline)) = &self.undo {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }

        let focused = ctx.input(|input| input.viewport().focused.unwrap_or(false));
        if focused && self.visible {
            self.once_focused = true;
        }
        if self.visible
            && self.once_focused
            && !focused
            && !self.panel_pinned
            && !self.settings_open
            && self.opened.elapsed() > Duration::from_millis(180)
        {
            self.visibility(ctx, false);
        }
        if ctx.input(|input| input.viewport().close_requested()) && self.desktop.has_tray {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.visibility(ctx, false);
        }
        self.poll_updater(ctx);
        #[cfg(windows)]
        {
            if let Some(rx) = &self.oneocr_copy_rx
                && let Ok(res) = rx.try_recv()
            {
                self.oneocr_copy_rx = None;
                match res {
                    Ok(dir) => {
                        self.oneocr_notice = Some((
                            true,
                            format!("已从本机 Win11 截图工具提取引擎到 {}，OneOCR 已开启。", dir.display()),
                        ));
                        if !self.config.experimental_oneocr {
                            self.configure(Config {
                                experimental_oneocr: true,
                                ..self.config.clone()
                            });
                        }
                    }
                    Err(err) => {
                        self.oneocr_notice = Some((false, err));
                    }
                }
                if self.settings_open {
                    let prefs_id = ViewportId::from_hash_of(("preferences", self.settings_epoch));
                    ctx.request_repaint_of(prefs_id);
                }
            }
            let has_overlays = self.native.has_overlays();
            if !has_overlays {
                self.child_viewport_alive = false;
            } else if !self.visible
                && !self.root_waking_for_overlay
                && !self.child_viewport_alive
            {
                self.root_waking_for_overlay = true;
                ctx.send_viewport_cmd_to(
                    ViewportId::ROOT,
                    ViewportCommand::OuterPosition(pos2(-32000.0, -32000.0)),
                );
                ctx.send_viewport_cmd_to(
                    ViewportId::ROOT,
                    ViewportCommand::InnerSize(vec2(1.0, 1.0)),
                );
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(true));
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
    }

    fn viewer(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let search_requested = ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F));
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Comma)) {
            self.open_settings(&ctx);
        }
        Frame::new()
            .fill(theme::paper())
            .stroke(Stroke::new(1.0, theme::line()))
            .corner_radius(0)
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if search_requested {
                            self.search_open = true;
                            self.focus_search = true;
                        }
                        let active_search =
                            self.search_open || !self.search.is_empty() || self.ime_composing;
                        let box_w = if active_search { 196.0 } else { 30.0 };
                        let (box_rect, box_resp) =
                            ui.allocate_exact_size(vec2(box_w, 30.0), Sense::click());
                        if box_resp.clicked() && !active_search {
                            self.search_open = true;
                            self.focus_search = true;
                        }
                        if active_search {
                            let border = if self.search_open || !self.search.is_empty() || self.ime_composing {
                                theme::accent()
                            } else {
                                theme::line()
                            };
                            ui.painter().rect_filled(box_rect, 8.0, theme::card());
                            ui.painter().rect_stroke(
                                box_rect,
                                8.0,
                                Stroke::new(1.0, border),
                                StrokeKind::Inside,
                            );
                        } else if box_resp.hovered() {
                            ui.painter().rect_filled(box_rect, 7.0, theme::hover());
                        }
                        let icon_center = pos2(box_rect.left() + 15.0, box_rect.center().y);
                        icons::draw_scaled(
                            ui.painter(),
                            "search",
                            icon_center,
                            if active_search {
                                theme::accent()
                            } else {
                                theme::muted()
                            },
                            0.95,
                        );
                        if !active_search {
                            box_resp.on_hover_text(if cfg!(windows) {
                                "直接打字或 Ctrl+F 搜索"
                            } else {
                                "直接打字或 ⌘F 搜索"
                            });
                        }
                        let clear_w = if active_search && !self.search.is_empty() {
                            22.0
                        } else {
                            0.0
                        };
                        let edit_rect = if active_search {
                            Rect::from_min_max(
                                pos2(box_rect.left() + 28.0, box_rect.top()),
                                pos2(box_rect.right() - 8.0 - clear_w, box_rect.bottom()),
                            )
                        } else {
                            // Keep TextEdit mounted and focused for zero-loss Chinese IME input,
                            // visually quiet (no blinking cursor or placeholder) until typing starts.
                            Rect::from_min_size(pos2(box_rect.left(), box_rect.top()), vec2(1.0, 1.0))
                        };
                        let mut inner = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(edit_rect)
                                .layout(Layout::left_to_right(Align::Center)),
                        );
                        if !active_search {
                            inner.visuals_mut().text_cursor.stroke = Stroke::NONE;
                            inner.visuals_mut().override_text_color = Some(Color32::TRANSPARENT);
                        }
                        let mut edit = TextEdit::singleline(&mut self.search)
                            .id(Id::unique("history-search"))
                            .font(FontId::proportional(13.5))
                            .desired_width(edit_rect.width().max(1.0))
                            .frame(Frame::NONE);
                        if active_search {
                            edit = edit.hint_text(
                                RichText::new("搜索剪贴板").size(13.5).color(theme::muted()),
                            );
                        }
                        let output = edit.show(&mut inner);
                        let field = output.response;
                        if self.focus_search
                            && !self.settings_open
                            && self.adding.is_none()
                            && self.editing_note.is_none()
                        {
                            field.request_focus();
                            let end = egui::text::CCursor::new(self.search.chars().count());
                            let mut state = output.state;
                            state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::one(end)));
                            state.store(&ctx, field.id);
                            self.focus_search = false;
                        }
                        if active_search && !self.search.is_empty() {
                            let clear_rect = Rect::from_center_size(
                                pos2(box_rect.right() - 14.0, box_rect.center().y),
                                vec2(18.0, 18.0),
                            );
                            let clear = ui.interact(
                                clear_rect,
                                ui.scope_id().with("search-clear"),
                                Sense::click(),
                            );
                            if clear.hovered() {
                                ui.painter().circle_filled(clear_rect.center(), 8.0, theme::hover());
                            }
                            ui.painter().text(
                                clear_rect.center(),
                                Align2::CENTER_CENTER,
                                "×",
                                FontId::proportional(13.0),
                                theme::muted(),
                            );
                            if clear.on_hover_text("清除搜索").clicked() {
                                self.search.clear();
                                self.search_open = false;
                                self.focus_search = true;
                                self.refresh(true);
                            }
                        }
                        if field.changed() {
                            if !self.search.is_empty() {
                                self.search_open = true;
                            }
                            self.pending_query =
                                Some(Instant::now() + Duration::from_millis(120));
                            ctx.request_repaint_after(Duration::from_millis(120));
                        }
                        ui.allocate_ui_with_layout(
                            vec2((ui.available_width() - 122.0).max(112.0), 34.0),
                            Layout::top_down(Align::Min),
                            |ui| self.tabs(ui),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let menu = ui.menu_button("···", |ui| {
                                if ui.button("偏好设置…").clicked() {
                                    self.open_settings(&ctx);
                                    ui.close();
                                }
                            });
                            menu.response.on_hover_text("更多操作");
                            if icons::button(ui, "pin", "固定历史面板", self.panel_pinned).clicked()
                            {
                                self.panel_pinned = !self.panel_pinned;
                                let level = if self.panel_pinned {
                                    WindowLevel::AlwaysOnTop
                                } else {
                                    WindowLevel::Normal
                                };
                                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
                            }
                            if icons::button(
                                ui,
                                "capture",
                                &format!("截图 · {}", self.shortcut_label(1)),
                                false,
                            )
                            .clicked()
                            {
                                self.start_capture(&ctx);
                            }
                        });
                    },
                );
                ui.add_space(7.0);
                self.history(ui);
                ui.add_space(3.0);
                self.footer(ui);
            });
        if self.settings_open {
            self.preferences(&ctx);
        }
    }

    fn open_settings(&mut self, ctx: &Context) {
        self.usage_query = None;
        self.login_status = self.native.launch_at_login_status();
        if let UpdateUiState::Idle { last_checked, .. } = &self.update_state
            && last_checked.is_none_or(|t| t.elapsed() > Duration::from_secs(1800))
        {
            self.start_update_check(ctx, true);
        }
        if !self.settings_open {
            self.settings_epoch = self.settings_epoch.wrapping_add(1);
            self.settings_open = true;
            self.native.set_dock_icon(true);
        }
        let id = ViewportId::from_hash_of(("preferences", self.settings_epoch));
        ctx.send_viewport_cmd_to(id, ViewportCommand::Visible(true));
        ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
        self.native.activate_app();
        ctx.request_repaint();
    }

    fn toggle_recording(&mut self) {
        self.configure(Config {
            capture_history: !self.config.capture_history,
            ..self.config.clone()
        });
    }

    fn preferences(&mut self, ctx: &Context) {
        let prefs_id = ViewportId::from_hash_of(("preferences", self.settings_epoch));
        let mut close = false;
        ctx.show_viewport_immediate(
            prefs_id,
            ViewportBuilder::default()
                .with_title("折页偏好设置")
                .with_title_shown(false)
                .with_titlebar_shown(false)
                .with_fullsize_content_view(true)
                .with_inner_size([740.0, 530.0])
                .with_min_inner_size([620.0, 430.0]),
            |ui, _| {
                self.sync_theme(ui.ctx());
                close = ui.input(|input| {
                    input.viewport().close_requested()
                        || (self.recording_shortcut.is_none() && input.key_pressed(Key::Escape))
                });
                let frame = ui.max_rect();
                let header = Rect::from_min_size(frame.min, vec2(frame.width(), 41.0));
                ui.painter().rect_filled(frame, 0.0, theme::paper());
                ui.painter().text(
                    pos2(header.center().x, header.top() + 23.0),
                    Align2::CENTER_CENTER,
                    "折页偏好设置",
                    FontId::proportional(19.0),
                    theme::ink(),
                );
                let handle = Rect::from_min_max(header.min + vec2(96.0, 0.0), header.max);
                if ui
                    .interact(
                        handle,
                        ui.scope_id().with("settings-window-drag"),
                        Sense::drag(),
                    )
                    .drag_started()
                {
                    ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                }
                ui.add_space(49.0);
                let nav_width = 406.0;
                let left = ((ui.available_width() - nav_width) / 2.0).max(0.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 26.0;
                    ui.add_space(left);
                    for (index, title, icon) in [
                        (0, "剪贴板", "stack"),
                        (2, "截图", "capture"),
                        (1, "快捷键", "keyboard"),
                        (3, "AI", "assistant"),
                    ] {
                        if preference_tab(ui, title, icon, self.settings_tab == index).clicked() {
                            self.settings_tab = index;
                            self.usage_query = None;
                            if self.recording_shortcut.take().is_some() {
                                self.desktop.set_paused(false);
                            }
                        }
                    }
                });
                ui.add_space(5.0);
                let y = ui.cursor().min.y;
                ui.painter()
                    .hline(frame.x_range(), y, Stroke::new(1.0, theme::line()));
                ScrollArea::vertical()
                    .id_salt(("preference-content", self.settings_tab, self.ai_tab))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let inset = ((frame.width() - 628.0) * 0.5).clamp(30.0, 80.0);
                        let top = if self.settings_tab == 3 {
                            14
                        } else if self.settings_tab == 1 {
                            25
                        } else {
                            41
                        };
                        Frame::new()
                            .inner_margin(Margin::symmetric(inset.round() as i8, top))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                match self.settings_tab {
                                    0 => self.clipboard_preferences(ui),
                                    1 => self.shortcut_preferences(ui),
                                    3 => self.ai_preferences(ui),
                                    _ => self.screenshot_preferences(ui),
                                }
                                if let Some(status) = &self.clipboard_notice
                                    && self.settings_tab == 0
                                {
                                    ui.add_space(9.0);
                                    ui.label(RichText::new(status).size(12.0).color(theme::muted()));
                                }
                                if self.settings_tab == 1 {
                                    for issue in &self.desktop.issues {
                                        ui.label(
                                            RichText::new(issue)
                                                .size(12.0)
                                                .color(theme::danger()),
                                        );
                                    }
                                }
                            });
                    });
            },
        );
        if close {
            self.settings_open = false;
            self.native.set_dock_icon(self.config.show_dock_icon);
            self.usage_query = None;
            if self.recording_shortcut.take().is_some() {
                self.desktop.set_paused(false);
            }
            if !self.api_key.is_empty() {
                self.catalog.invalidate();
            }
            self.api_key.zeroize();
        }
    }

    fn clipboard_preferences(&mut self, ui: &mut Ui) {
        let mut config = self.config.clone();
        preference_box(ui, |ui| {
            setting_row(
                ui,
                "后台记录",
                "记录开启后复制的文本、图片和文件。",
                |ui| {
                    toggle(ui, &mut config.capture_history, "后台记录");
                },
            );
            ui.separator();
            setting_row(
                ui,
                "历史上限",
                "普通历史超过上限后优先清理旧记录。",
                |ui| {
                    number_setting(
                        ui,
                        &mut config.max_entries,
                        "条",
                        1..=500,
                        &[50, 100, 200, 300, 500],
                    );
                },
            );
            ui.separator();
            setting_row(
                ui,
                "保留时间",
                "设为 0 时仅按条数保留。",
                |ui| {
                    number_setting(
                        ui,
                        &mut config.retention_days,
                        "天",
                        0..=365,
                        &[0, 1, 7, 30, 90, 180, 365],
                    );
                },
            );
            ui.separator();
            setting_row(
                ui,
                "外观",
                "同步应用到偏好设置、历史面板与工具条。",
                |ui| {
                    appearance_segments(ui, &mut config.appearance);
                },
            );
            ui.separator();
            setting_row(
                ui,
                "配色方案",
                "可随时在三种苹果风色板间切换。",
                |ui| {
                    color_theme_segments(ui, &mut config.color_theme);
                },
            );
            ui.separator();
            let login_status = self.login_status;
            let mut login_enabled = login_status == 1;
            #[cfg(windows)]
            let login_hint = match login_status {
                3 => "无法设置登录项，请检查安装路径或其他折页版本。",
                _ => "登录 Windows 后在系统托盘中启动折页。",
            };
            #[cfg(not(windows))]
            let login_hint = match login_status {
                1 => "已启用，登录 macOS 时自动打开折页。",
                2 => "请在系统设置「登录项」中允许折页。",
                3 => "需从打包后的 折页.app 运行才支持开机启动。",
                _ => "登录 macOS 时自动在后台启动折页。",
            };
            setting_row(ui, "登录时启动", login_hint, |ui| {
                let before = login_enabled;
                ui.add_enabled_ui(login_status != 3, |ui| {
                    toggle(ui, &mut login_enabled, "登录时启动");
                });
                if login_enabled != before {
                    if self.native.set_launch_at_login(login_enabled) {
                        #[cfg(windows)]
                        {
                            self.clipboard_notice = Some(if login_enabled {
                                "已开启登录时启动（已指向当前程序路径）".into()
                            } else {
                                "已关闭登录时启动".into()
                            });
                        }
                    } else if cfg!(windows) {
                        self.clipboard_notice = Some("无法更新 Windows 登录项".into());
                    }
                    self.login_status = self.native.launch_at_login_status();
                }
            });
            #[cfg(target_os = "macos")]
            ui.separator();
            #[cfg(target_os = "macos")]
            setting_row(
                ui,
                "在 Dock 中显示图标",
                "关闭后仅在顶部菜单栏常驻。",
                |ui| {
                    toggle(ui, &mut config.show_dock_icon, "在 Dock 中显示图标");
                },
            );
            ui.separator();
            setting_row(
                ui,
                "配置备份",
                "导出/导入全部配置（含快捷键、提示词与 API 密钥）。",
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add_sized(
                            [84.0, 30.0],
                            Button::new(RichText::new("导入…").size(14.0))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(7),
                        )
                        .clicked()
                    {
                        self.native.choose_config_path(false);
                    }
                    if ui
                        .add_sized(
                            [84.0, 30.0],
                            Button::new(RichText::new("导出…").size(14.0))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(7),
                        )
                        .clicked()
                    {
                        self.native.choose_config_path(true);
                    }
                    #[cfg(any(target_os = "macos", windows))]
                    if ui
                        .add_sized(
                            [84.0, 30.0],
                            Button::new(RichText::new("打开目录").size(13.0))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(7),
                        )
                        .clicked()
                    {
                        if let Some(dirs) = directories::ProjectDirs::from("io", "Zheye", "折页") {
                            #[cfg(target_os = "macos")]
                            let _ = std::process::Command::new("open")
                                .arg(dirs.data_local_dir())
                                .spawn();
                            #[cfg(windows)]
                            crate::win::open_directory(dirs.data_local_dir());
                        }
                    }
                },
            );
            ui.separator();
            self.update_preferences_row(ui);
        });
        self.configure(config);
    }

    fn start_update_check(&mut self, ctx: &Context, silent: bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        let rctx = ctx.clone();
        let prefs_id = ViewportId::from_hash_of(("preferences", self.settings_epoch));
        self.update_state = UpdateUiState::Checking { silent, rx };
        std::thread::spawn(move || {
            let res = crate::updater::check_latest_release().map_err(|e| e.to_string());
            let _ = tx.send(res);
            rctx.request_repaint_of(ViewportId::ROOT);
            rctx.request_repaint_of(prefs_id);
        });
    }

    fn start_update_download(&mut self, ctx: &Context, info: crate::updater::ReleaseInfo) {
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = crate::updater::DownloadProgress::new();
        let progress_bg = std::sync::Arc::clone(&progress);
        let info_bg = info.clone();
        let rctx = ctx.clone();
        let prefs_id = ViewportId::from_hash_of(("preferences", self.settings_epoch));
        self.update_state = UpdateUiState::Downloading { info, progress, rx };
        std::thread::spawn(move || {
            let res = crate::updater::download_verify_and_apply(&info_bg, &progress_bg)
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
            rctx.request_repaint_of(ViewportId::ROOT);
            rctx.request_repaint_of(prefs_id);
        });
    }

    fn poll_updater(&mut self, ctx: &Context) {
        let mut next_state: Option<UpdateUiState> = None;
        let mut quit_for_update = false;
        match &self.update_state {
            UpdateUiState::Checking { silent, rx } => {
                if let Ok(res) = rx.try_recv() {
                    let silent = *silent;
                    next_state = Some(match res {
                        Ok(crate::updater::UpdateCheck::UpToDate) => UpdateUiState::Idle {
                            last_checked: Some(Instant::now()),
                            message: (!silent).then(|| {
                                (
                                    true,
                                    format!(
                                        "当前已是最新版本（v{}）",
                                        crate::updater::CURRENT_VERSION
                                    ),
                                )
                            }),
                        },
                        Ok(crate::updater::UpdateCheck::Available(info)) => {
                            UpdateUiState::Available { info, error: None }
                        }
                        Err(err) => UpdateUiState::Idle {
                            last_checked: Some(Instant::now()),
                            message: (!silent).then_some((false, err)),
                        },
                    });
                }
            }
            UpdateUiState::Downloading { info, rx, .. } => {
                if let Ok(res) = rx.try_recv() {
                    match res {
                        Ok(crate::updater::ApplyOutcome::ReplacedInPlace(exe)) => {
                            match crate::updater::spawn_restarted_executable(&exe) {
                                Ok(()) => quit_for_update = true,
                                Err(err) => {
                                    next_state = Some(UpdateUiState::Available {
                                        info: info.clone(),
                                        error: Some(format!("已更新文件但重启失败：{err}")),
                                    });
                                }
                            }
                        }
                        Ok(crate::updater::ApplyOutcome::ElevatedHelperLaunched) => {
                            quit_for_update = true;
                        }
                        Err(err) => {
                            next_state = Some(UpdateUiState::Available {
                                info: info.clone(),
                                error: Some(err),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
        if let Some(st) = next_state {
            self.update_state = st;
            if self.settings_open {
                let prefs_id = ViewportId::from_hash_of(("preferences", self.settings_epoch));
                ctx.request_repaint_of(prefs_id);
            }
        }
        if quit_for_update {
            self.visible = false;
            self.desktop.has_tray = false;
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
        }
    }

    fn update_preferences_row(&mut self, ui: &mut Ui) {
        let cur = crate::updater::CURRENT_VERSION;
        let mut do_check = false;
        let mut do_download: Option<crate::updater::ReleaseInfo> = None;
        let mut open_url: Option<String> = None;

        let detail = match &self.update_state {
            UpdateUiState::Idle {
                message: Some((_, msg)),
                ..
            } => msg.clone(),
            UpdateUiState::Idle { message: None, .. } => {
                format!("当前版本 v{cur} · 从 GitHub Release 检查与更新。")
            }
            UpdateUiState::Checking { .. } => {
                format!("当前版本 v{cur} · 正在检查新版本…")
            }
            UpdateUiState::Available { info, error } => match error {
                Some(err) => format!("发现新版本 v{} · {err}", info.version),
                None => format!("发现新版本 v{}（当前 v{cur}）", info.version),
            },
            UpdateUiState::Downloading { info, progress, .. } => {
                let (done, total) = progress.snapshot();
                ui.ctx().request_repaint_after(Duration::from_millis(120));
                if total > 0 {
                    format!(
                        "正在下载并校验 v{}… {:.1} / {:.1} MB",
                        info.version,
                        done as f64 / 1_048_576.0,
                        total as f64 / 1_048_576.0
                    )
                } else {
                    format!(
                        "正在下载并校验 v{}… {:.1} MB",
                        info.version,
                        done as f64 / 1_048_576.0
                    )
                }
            }
        };

        setting_row(ui, "版本与更新", &detail, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            match &self.update_state {
                UpdateUiState::Available { info, .. } => {
                    let can_auto = crate::updater::supports_in_place_update()
                        && info.asset_url.is_some()
                        && info.sums_url.is_some();

                    if can_auto {
                        if ui
                            .add_sized(
                                [96.0, 30.0],
                                Button::new(
                                    RichText::new(format!("更新 v{}", info.version))
                                        .size(13.0)
                                        .color(theme::accent_ink()),
                                )
                                .fill(theme::on_accent_bg())
                                .stroke(Stroke::NONE)
                                .corner_radius(7),
                            )
                            .on_hover_text("自动下载、校验 SHA-256 并原地替换重启")
                            .clicked()
                        {
                            do_download = Some(info.clone());
                        }
                        if ui
                            .add_sized(
                                [80.0, 30.0],
                                Button::new(RichText::new("发行说明").size(13.0))
                                    .fill(theme::card())
                                    .stroke(Stroke::new(1.0, theme::line()))
                                    .corner_radius(7),
                            )
                            .clicked()
                        {
                            open_url = Some(info.html_url.clone());
                        }
                    } else if ui
                        .add_sized(
                            [96.0, 30.0],
                            Button::new(
                                RichText::new("前往下载")
                                    .size(13.0)
                                    .color(theme::accent_ink()),
                            )
                            .fill(theme::on_accent_bg())
                            .stroke(Stroke::NONE)
                            .corner_radius(7),
                        )
                        .clicked()
                    {
                        open_url = Some(info.html_url.clone());
                    }
                }
                UpdateUiState::Downloading { info, .. } => {
                    ui.add_enabled(
                        false,
                        Button::new(RichText::new("更新中…").size(13.0))
                            .min_size(vec2(88.0, 30.0))
                            .fill(theme::card())
                            .stroke(Stroke::new(1.0, theme::line()))
                            .corner_radius(7),
                    );
                    if ui
                        .add_sized(
                            [80.0, 30.0],
                            Button::new(RichText::new("下载页").size(13.0))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(7),
                        )
                        .clicked()
                    {
                        open_url = Some(info.html_url.clone());
                    }
                }
                state => {
                    let checking = matches!(state, UpdateUiState::Checking { .. });
                    let label = if checking { "检查中…" } else { "检查更新" };
                    if ui
                        .add_enabled(
                            !checking,
                            Button::new(RichText::new(label).size(13.0))
                                .min_size(vec2(88.0, 30.0))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(7),
                        )
                        .clicked()
                    {
                        do_check = true;
                    }
                    if ui
                        .add_sized(
                            [80.0, 30.0],
                            Button::new(RichText::new("发行页").size(13.0))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(7),
                        )
                        .clicked()
                    {
                        open_url = Some(crate::updater::RELEASES_PAGE_URL.to_owned());
                    }
                }
            }
        });

        let uctx = ui.ctx().clone();
        if do_check {
            self.start_update_check(&uctx, false);
        }
        if let Some(info) = do_download {
            self.start_update_download(&uctx, info);
        }
        if let Some(url) = open_url {
            crate::updater::open_release_page(&url);
        }
    }

    fn screenshot_preferences(&mut self, ui: &mut Ui) {
        let mut config = self.config.clone();
        preference_box(ui, |ui| {
            setting_row(
                ui,
                "默认导出位置",
                "仅在确认另存为时导出文件。",
                |ui| {
                    let directory = config
                        .export_directory
                        .as_deref()
                        .map(|path| path.display().to_string());
                    let label = directory.as_deref().unwrap_or("未指定");
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let field_width = (ui.available_width() - 88.0).clamp(80.0, 185.0);
                    Frame::new()
                        .fill(theme::field())
                        .stroke(Stroke::new(1.0, theme::line()))
                        .corner_radius(8)
                        .inner_margin(Margin::symmetric(10, 0))
                        .show(ui, |ui| {
                            let clear_width = if directory.is_some() { 22.0 } else { 0.0 };
                            let text_width = field_width - 20.0 - clear_width;
                            ui.allocate_ui_with_layout(
                                vec2(text_width, 29.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_min_width(text_width);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(label).size(16.0).color(theme::muted()),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(label);
                                },
                            );
                            if directory.is_some()
                                && ui
                                    .add_sized([17.0, 22.0], Button::new("×").frame(false))
                                    .on_hover_text("清除默认目录")
                                    .clicked()
                            {
                                config.export_directory = None;
                            }
                        });
                    if ui
                        .add_sized(
                            [80.0, 30.0],
                            Button::new(RichText::new("选择…").size(16.0))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(8),
                        )
                        .clicked()
                    {
                        self.native
                            .choose_path(config.export_directory.as_deref(), None, None);
                    }
                },
            );
            ui.add_space(1.0);
            ui.separator();
            setting_row(ui, "默认导出格式", "", |ui| {
                let label = if config.export_format == ExportFormat::Png {
                    "PNG"
                } else {
                    "JPEG"
                };
                ui.spacing_mut().button_padding.y = 4.0;
                ui.visuals_mut().widgets.inactive.weak_bg_fill = theme::card();
                ui.visuals_mut().widgets.inactive.bg_fill = theme::card();
                let drop_down = egui::ComboBox::from_id_salt("export-format")
                    .selected_text(RichText::new(label).size(17.0))
                    .width(180.0)
                    .icon(|ui, rect, _, _| {
                        icons::draw(ui.painter(), "chevrons", rect.center(), theme::ink())
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut config.export_format, ExportFormat::Png, "PNG");
                        ui.selectable_value(&mut config.export_format, ExportFormat::Jpeg, "JPEG");
                    });
                ui.painter().rect_stroke(
                    drop_down.response.rect,
                    7.0,
                    Stroke::new(1.0, theme::line()),
                    StrokeKind::Inside,
                );
            });
            ui.separator();
            setting_row(
                ui,
                "截图加入历史",
                "保存在折页自己的数据目录。",
                |ui| {
                    toggle(ui, &mut config.screenshot_history, "截图加入历史");
                },
            );
            ui.separator();
            let preview = render_filename(
                &config.filename_template,
                config.export_format.extension(),
                crate::model::now_ms(),
            );
            setting_row(
                ui,
                "文件名模板",
                &format!("预览：{preview}"),
                |ui| {
                    ui.add_sized(
                        [216.0, 29.0],
                        TextEdit::singleline(&mut config.filename_template)
                            .hint_text(DEFAULT_FILENAME_TEMPLATE)
                            .font(FontId::proportional(13.0)),
                    );
                },
            );
        });
        #[cfg(windows)]
        {
            ui.add_space(12.0);
            let status = crate::win::oneocr::status();
            let (ready, status_desc, dir_path) = match &status {
                crate::win::oneocr::OneOcrStatus::Ready(dir) => (
                    true,
                    format!("已就绪（{}）", dir.display()),
                    dir.clone(),
                ),
                crate::win::oneocr::OneOcrStatus::Missing { dir, missing } => (
                    false,
                    format!(
                        "未检测到 {}；未就绪时自动回退系统 OCR",
                        missing.join("、")
                    ),
                    dir.clone(),
                ),
            };
            let copying = self.oneocr_copy_rx.is_some();
            preference_box(ui, |ui| {
                setting_row(
                    ui,
                    "实验性 · 本机 OneOCR",
                    &status_desc,
                    |ui| {
                        toggle(ui, &mut config.experimental_oneocr, "实验性 OneOCR");
                    },
                );
                ui.separator();
                setting_row(
                    ui,
                    "引擎文件",
                    "从本机 Win11 截图工具一键提取，或手动放入目录。",
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let btn_text = if copying {
                            "正在提取…"
                        } else if ready {
                            "重新提取"
                        } else {
                            "一键提取"
                        };
                        let (fill, fg, stroke) = if !ready && !copying {
                            (theme::on_accent_bg(), theme::accent_ink(), Stroke::NONE)
                        } else {
                            (theme::card(), theme::ink(), Stroke::new(1.0, theme::line()))
                        };
                        if ui
                            .add_enabled(
                                !copying,
                                Button::new(RichText::new(btn_text).size(13.0).color(fg))
                                    .min_size(vec2(88.0, 30.0))
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(7),
                            )
                            .on_hover_text("自动从本机已安装的 Win11 截图工具复制 3 个 OneOCR 文件到折页目录")
                            .clicked()
                        {
                            let (tx, rx) = std::sync::mpsc::channel();
                            let rctx = ui.ctx().clone();
                            let prefs_id =
                                ViewportId::from_hash_of(("preferences", self.settings_epoch));
                            self.oneocr_copy_rx = Some(rx);
                            self.oneocr_notice = None;
                            std::thread::spawn(move || {
                                let res = crate::win::oneocr::copy_from_system()
                                    .map_err(|e| e.to_string());
                                let _ = tx.send(res);
                                rctx.request_repaint_of(ViewportId::ROOT);
                                rctx.request_repaint_of(prefs_id);
                            });
                        }
                        if ui
                            .add_sized(
                                [82.0, 30.0],
                                Button::new(RichText::new("打开目录").size(13.0))
                                    .fill(theme::card())
                                    .stroke(Stroke::new(1.0, theme::line()))
                                    .corner_radius(7),
                            )
                            .on_hover_text(dir_path.to_string_lossy().as_ref())
                            .clicked()
                        {
                            let _ = std::fs::create_dir_all(&dir_path);
                            crate::win::open_directory(&dir_path);
                        }
                    },
                );
            });
            if let Some((ok, msg)) = &self.oneocr_notice {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(msg)
                        .size(12.0)
                        .color(if *ok { theme::success() } else { theme::danger() }),
                );
            }
        }
        self.configure(config);
    }

    fn shortcut_preferences(&mut self, ui: &mut Ui) {
        preference_box(ui, |ui| {
            self.shortcut_row(ui, 0, "呼出剪贴板历史", "Alt+Shift+V");
            ui.separator();
            self.shortcut_row(ui, 1, "开始截图", "Alt+Shift+S");
            ui.separator();
            self.shortcut_row(ui, 2, "隐藏/显示所有钉图", "");
        });
        ui.add_space(12.0);
        preference_box(ui, |ui| {
            compact_setting_row(
                ui,
                "截图工具",
                "移动 矩形 箭头 直线 画笔 记号笔 打码 文字",
                |ui| {
                    ui.label(RichText::new("V R A L P H M T").monospace());
                },
            );
            ui.separator();
            compact_setting_row(
                ui,
                "截图操作",
                "复制、另存为、钉图、滚动、调粗细",
                |ui| {
                    ui.label(
                        RichText::new(if cfg!(windows) {
                            "↵   Ctrl+S   Ctrl+T   G   [ ]"
                        } else {
                            "↵   ⌘S   ⌘T   G   [ ]"
                        })
                        .monospace(),
                    );
                },
            );
            ui.separator();
            compact_setting_row(
                ui,
                "剪贴板选卡",
                if cfg!(windows) {
                    "双击粘贴，Tab 切分组（长按+数字直达），Ctrl+E 备注"
                } else {
                    "回车复制，Tab 切分组（长按+数字直达），⌘E 备注"
                },
                |ui| {
                    ui.label(
                        RichText::new(if cfg!(windows) {
                            "Tab   Ctrl+1–9   Ctrl+E   Ctrl+T"
                        } else {
                            "Tab   ⌘1–9   ⌘E   ⌘T"
                        })
                        .monospace(),
                    );
                },
            );
        });
    }

    fn shortcut_label(&self, index: usize) -> String {
        #[cfg(windows)]
        return self.config.shortcuts[index].replace("Super+", "Win+");
        #[cfg(not(windows))]
        self.config.shortcuts[index]
            .replace("Ctrl+", "⌃")
            .replace("Alt+", "⌥")
            .replace("Shift+", "⇧")
            .replace("Super+", "⌘")
    }

    fn shortcut_row(&mut self, ui: &mut Ui, index: usize, title: &str, default: &str) {
        let recording = self.recording_shortcut == Some(index);
        let mut replacement = None;
        let label = self.shortcut_label(index);
        compact_setting_row(
            ui,
            title,
            if recording {
                "按下新组合键，Esc 取消。"
            } else {
                "点击按键录入组合键。"
            },
            |ui| {
                let display = if recording {
                    "按下快捷键…"
                } else if label.is_empty() {
                    "未设置"
                } else {
                    &label
                };
                if ui
                    .add_sized(
                        [132.0, 28.0],
                        Button::new(RichText::new(display).monospace().color(
                            if !recording && label.is_empty() {
                                theme::muted()
                            } else {
                                theme::ink()
                            },
                        ))
                        .fill(if recording { theme::selected() } else { theme::card() })
                        .stroke(Stroke::new(1.0, if recording { theme::accent() } else { theme::line() }))
                        .corner_radius(6),
                    )
                    .clicked()
                {
                    if recording {
                        self.recording_shortcut = None;
                        self.latched_modifiers.0 = egui::Modifiers::NONE;
                        self.desktop.set_paused(false);
                    } else {
                        self.desktop.set_paused(true);
                        self.latched_modifiers = (egui::Modifiers::NONE, Instant::now());
                        self.recording_shortcut = Some(index);
                    }
                }
                if !self.config.shortcuts[index].is_empty()
                    && ui
                        .add_sized(
                            [26.0, 28.0],
                            Button::new(RichText::new("×").size(14.0).color(theme::muted()))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(6),
                        )
                        .on_hover_text("清除快捷键")
                        .clicked()
                {
                    replacement = Some(String::new());
                }
                let has_issue = self
                    .desktop
                    .issues
                    .iter()
                    .any(|issue| issue.starts_with(title));
                let active = !self.config.shortcuts[index].is_empty();
                ui.add_space(2.0);
                ui.label(
                    RichText::new(if has_issue {
                        "●"
                    } else if active {
                        "✓"
                    } else {
                        "–"
                    })
                    .size(13.0)
                    .color(if has_issue {
                        theme::danger()
                    } else if active {
                        theme::success()
                    } else {
                        theme::muted()
                    }),
                )
                .on_hover_text(if has_issue {
                    "快捷键注册失败"
                } else if active {
                    "已生效"
                } else {
                    "未启用"
                });
                if self.config.shortcuts[index] != default
                    && ui
                        .add(
                            Button::new(RichText::new("恢复默认").size(12.5))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(6),
                        )
                        .clicked()
                {
                    replacement = Some(default.to_owned());
                }
            },
        );
        if recording {
            let (live_mods, event) = ui.input(|input| {
                let ev = input.events.iter().find_map(|event| match event {
                    egui::Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } => Some((physical_key.unwrap_or(*key), *modifiers)),
                    _ => None,
                });
                (input.modifiers, ev)
            });
            let now = Instant::now();
            if live_mods.any() {
                self.latched_modifiers.0 = self.latched_modifiers.0 | live_mods;
                self.latched_modifiers.1 = now;
            } else if now.duration_since(self.latched_modifiers.1) > Duration::from_millis(800) {
                self.latched_modifiers.0 = egui::Modifiers::NONE;
            }
            if let Some((key, modifiers)) = event {
                if key == Key::Escape {
                    self.recording_shortcut = None;
                    self.latched_modifiers.0 = egui::Modifiers::NONE;
                    self.desktop.set_paused(false);
                } else {
                    let combined = modifiers | self.latched_modifiers.0;
                    if let Some(hotkey) = recorded_shortcut(key, combined) {
                        replacement = Some(hotkey);
                        self.latched_modifiers.0 = egui::Modifiers::NONE;
                    }
                }
            }
        }
        if let Some(next) = replacement {
            self.desktop
                .issues
                .retain(|issue| !issue.starts_with(title));
            self.desktop.set_paused(false);
            match self.desktop.shortcut(index, &next) {
                Ok(()) => {
                    let mut config = self.config.clone();
                    config.shortcuts[index] = next;
                    self.configure(config);
                    self.recording_shortcut = None;
                }
                Err(error) => {
                    self.desktop.issues.push(format!("{title}：{error}"));
                    self.recording_shortcut = None;
                }
            }
        }
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let (point, down, pressed, released, time) = ctx.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.primary_down(),
                input.pointer.primary_pressed(),
                input.pointer.primary_released(),
                input.time,
            )
        });
        if let Some(press) = &mut self.press {
            if down
                && !press.active
                && point.is_some_and(|point| point.distance(press.origin) > 7.0)
            {
                self.press = None;
            } else if down && time - press.started >= 0.27 {
                press.active = true;
                if let Some(category) = self
                    .categories
                    .iter()
                    .find(|item| item.id == press.category && !item.builtin)
                {
                    self.edit_tab = Some(category.id.clone());
                }
            }
        }

        let show_tab_numbers = self
            .tab_hold
            .as_ref()
            .is_some_and(|h| h.pressed_at.elapsed() >= Duration::from_millis(120));
        if let Some(hold) = &self.tab_hold
            && !show_tab_numbers
        {
            ctx.request_repaint_after(
                Duration::from_millis(125).saturating_sub(hold.pressed_at.elapsed()),
            );
        }
        let mut bounds = Vec::new();
        let mut clicked = None;
        let mut deleted = None;
        let mut add_name = None;
        let mut editor_finished = false;
        let start = ui.min_rect().min;
        ScrollArea::horizontal()
            .id_salt("category-tabs")
            .max_height(34.0)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        for (tab_idx, category) in self.categories.iter().enumerate() {
                            let is_selected = self.category == category.id;
                            let label = RichText::new(&category.label)
                                .size(14.0)
                                .color(if is_selected { theme::accent() } else { theme::ink() });
                            let appearance = Button::new(label)
                                .fill(if is_selected { theme::selected() } else { theme::paper() })
                                .stroke(Stroke::NONE)
                                .min_size(vec2(38.0, 29.0))
                                .sense(Sense::click_and_drag());
                            let tab = ui.add(appearance).on_hover_text("长按拖动排序 · Tab 切换");
                            bounds.push((category.id.clone(), tab.rect, category.builtin));
                            if tab.clicked() {
                                clicked = Some(category.id.clone());
                            }
                            if show_tab_numbers
                                && tab_idx < 9
                                && self.edit_tab.as_ref() != Some(&category.id)
                            {
                                let badge = Rect::from_center_size(
                                    pos2(tab.rect.right() - 5.5, tab.rect.top() + 5.5),
                                    vec2(14.5, 14.5),
                                );
                                ui.painter().rect_filled(badge, 4.5, theme::accent());
                                ui.painter().text(
                                    badge.center(),
                                    Align2::CENTER_CENTER,
                                    format!("{}", tab_idx + 1),
                                    FontId::monospace(9.5),
                                    Color32::WHITE,
                                );
                            }
                            if self.edit_tab.as_ref() == Some(&category.id) && !category.builtin {
                                let corner = Rect::from_min_size(
                                    tab.rect.right_top() - vec2(13.0, 2.0),
                                    vec2(17.0, 17.0),
                                );
                                let close = ui.interact(
                                    corner,
                                    ui.scope_id().with(("delete-category", &category.id)),
                                    Sense::click(),
                                );
                                ui.painter().rect(
                                    corner,
                                    6.0,
                                    if close.hovered() {
                                        theme::selected()
                                    } else {
                                        Color32::WHITE
                                    },
                                    Stroke::new(1.0, theme::line()),
                                    StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    corner.center(),
                                    Align2::CENTER_CENTER,
                                    "×",
                                    FontId::proportional(12.0),
                                    theme::accent(),
                                );
                                if close.on_hover_text("删除分组").clicked() {
                                    deleted = Some(category.id.clone());
                                }
                                bounds.last_mut().unwrap().1 = tab.rect.union(corner);
                            }
                        }
                        if let Some(name) = &mut self.adding {
                            let (escape, enter) = ctx.input(|input| {
                                (
                                    input.key_pressed(Key::Escape),
                                    input.key_pressed(Key::Enter),
                                )
                            });
                            let field = ui.add_sized(
                                [135.0, 28.0],
                                TextEdit::singleline(name)
                                    .id(Id::unique("zheye-new-group"))
                                    .char_limit(24)
                                    .hint_text("分组名称"),
                            );
                            if escape {
                                editor_finished = true;
                            } else if enter || field.lost_focus() {
                                add_name = Some(name.trim().to_owned());
                                editor_finished = true;
                            }
                        } else if icons::button(ui, "add", "新建分组", false).clicked() {
                            self.adding = Some(String::new());
                            ctx.memory_mut(|memory| {
                                memory.request_focus(Id::unique("zheye-new-group"))
                            });
                        }
                    },
                );
            });

        if pressed && let Some(point) = point {
            if !bounds
                .iter()
                .any(|(id, rect, _)| self.edit_tab.as_ref() == Some(id) && rect.contains(point))
            {
                self.edit_tab = None;
            }
            if let Some((id, _, _)) = bounds.iter().find(|(_, rect, _)| rect.contains(point)) {
                self.press = Some(TabPress {
                    category: id.clone(),
                    origin: point,
                    started: time,
                    active: false,
                    moved: false,
                });
                ctx.request_repaint_after(Duration::from_millis(275));
            }
        }
        if let (Some(press), Some(point)) = (&mut self.press, point)
            && press.active
            && down
            && point.distance(press.origin) > 6.0
            && point.y >= start.y - 13.0
            && point.y <= start.y + 48.0
            && let Some((to, _, _)) = bounds.iter().find(|(_, rect, _)| rect.contains(point))
            && to != &press.category
        {
            let from = self
                .categories
                .iter()
                .position(|item| item.id == press.category);
            let destination = self.categories.iter().position(|item| item.id == *to);
            if let (Some(from), Some(destination)) = (from, destination) {
                let moved = self.categories.remove(from);
                self.categories.insert(destination, moved);
                press.moved = true;
                ctx.request_repaint();
            }
        }

        if released {
            let press = self.press.take();
            if press.as_ref().is_some_and(|press| press.moved) {
                self.send(Job::Reorder(
                    self.categories.iter().map(|tab| tab.id.clone()).collect(),
                ));
            } else if let Some(id) = deleted {
                self.undo = Some((id.clone(), Instant::now() + Duration::from_secs(8)));
                self.edit_tab = None;
                self.send(Job::Delete(id));
            } else if !press.as_ref().is_some_and(|press| press.active)
                && let Some(id) = clicked
            {
                self.select_category(id);
            }
            if let (Some(entry), Some(point)) = (self.moving_entry.take(), point)
                && let Some((group, _, _)) = bounds
                    .iter()
                    .find(|(_, rect, builtin)| !builtin && rect.contains(point))
            {
                self.send(Job::Assign(group.clone(), entry));
                self.notice = "已加入分组".into();
            }
        }
        if editor_finished {
            self.adding = None;
        }
        if let Some(name) = add_name.filter(|name| !name.is_empty()) {
            self.send(Job::Add(name));
        }
    }

    fn select_category(&mut self, id: String) {
        if id == self.category {
            return;
        }
        if let Some((note_id, draft)) = self.editing_note.take() {
            self.send(Job::Note(note_id, draft));
        }
        self.focus_note = false;
        self.category = id;
        self.selection = None;
        self.scroll_epoch = self.scroll_epoch.wrapping_add(1);
        self.refresh(true);
    }

    fn history(&mut self, ui: &mut Ui) {
        if self.entries.is_empty() {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), CARD_HEIGHT),
                Layout::top_down(Align::Center),
                |ui| {
                    ui.add_space(42.0);
                    let title = if self.busy || !self.data_ready {
                        "正在打开剪贴板历史…"
                    } else if !self.search.trim().is_empty() {
                        "没有匹配的记录"
                    } else if self.category != "all" {
                        "这个分类还没有内容"
                    } else {
                        "剪贴板历史为空"
                    };
                    ui.label(RichText::new(title).size(16.0).strong().color(theme::ink()));
                    if self.data_ready
                        && !self.busy
                        && self.category == "all"
                        && self.search.is_empty()
                    {
                        ui.add_space(6.0);
                        if self.config.capture_history {
                            ui.label(
                                RichText::new("在其他应用复制内容，或保存当前剪贴板。")
                                    .size(12.0)
                                    .color(theme::muted()),
                            );
                            ui.add_space(6.0);
                            if ui.button("保存当前剪贴板").clicked() {
                                self.record_current();
                            }
                        } else if ui.button("开启后台记录").clicked() {
                            self.toggle_recording();
                        }
                    }
                },
            );
            return;
        }
        let pitch = CARD_WIDTH + CARD_GAP;
        let count = self.entries.len();
        let mut copy = None;
        let mut favorite = None;
        let mut pin = None;
        let mut assistant = None;
        let mut start_edit_note: Option<(i64, String)> = None;
        let mut save_note: Option<(i64, String)> = None;
        let mut cancel_edit_note = false;
        let mut edit_content_id: Option<i64> = None;
        let mut unassign_id: Option<i64> = None;
        let mut show_next = false;
        let ime_composing = self.ime_composing;
        let current_group_label = self
            .categories
            .iter()
            .find(|c| c.id == self.category && !c.builtin)
            .map(|c| c.label.clone());
        ScrollArea::horizontal()
            .id_salt(("history-cards", self.scroll_epoch))
            .max_height(CARD_HEIGHT + 10.0)
            .show_viewport(ui, |ui, viewport| {
                if self.reveal_selected
                    && let Some(index) = self
                        .entries
                        .iter()
                        .position(|entry| Some(entry.id) == self.selection)
                {
                    let start = ui.min_rect().min + vec2(index as f32 * pitch, 0.0);
                    ui.scroll_to_rect(
                        Rect::from_min_size(start, vec2(CARD_WIDTH, CARD_HEIGHT)),
                        None,
                    );
                }
                self.reveal_selected = false;
                let first = (viewport.min.x / pitch).floor() as usize;
                let last = ((viewport.max.x / pitch).ceil() as usize + 1).min(count);
                let first = first.min(last);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = CARD_GAP;
                    ui.set_min_width(count as f32 * pitch - CARD_GAP);
                    if first > 0 {
                        ui.add_space(first as f32 * pitch - CARD_GAP);
                    }
                    for index in first..last {
                        let entry = self.entries[index].clone();
                        if (entry.has_thumbnail || entry.kind == Kind::Files)
                            && self.requested.insert(entry.id)
                        {
                            self.send(Job::Thumbnail(entry.id));
                        }
                        if let Some(source) = &entry.source
                            && !self.sources.contains_key(source)
                        {
                            if self.sources.len() >= 128 {
                                self.sources.clear();
                            }
                            self.sources.insert(source.clone(), None);
                            self.send(Job::Source(source.clone()));
                        }
                        let source = entry
                            .source
                            .as_ref()
                            .and_then(|s| self.sources.get(s))
                            .and_then(Option::as_ref);
                        let editing_draft = self
                            .editing_note
                            .as_mut()
                            .and_then(|(id, draft)| (*id == entry.id).then_some(draft));
                        let is_editing_this = editing_draft.is_some();
                        let response = card(
                            ui,
                            &entry,
                            self.selection == Some(entry.id),
                            self.thumbnails.get(&entry.id),
                            source,
                            index,
                            &self.config.ai,
                            editing_draft,
                            &mut self.focus_note,
                            ime_composing,
                            current_group_label.as_deref(),
                        );
                        if let Some(action) = response.action {
                            assistant = Some((entry.id, action));
                        }
                        if response.edit_content {
                            self.selection = Some(entry.id);
                            edit_content_id = Some(entry.id);
                        }
                        if response.unassign {
                            unassign_id = Some(entry.id);
                        }
                        if response.start_note_edit {
                            self.selection = Some(entry.id);
                            start_edit_note = Some((entry.id, entry.note.clone()));
                        }
                        if response.clear_note {
                            save_note = Some((entry.id, String::new()));
                        }
                        if response.commit_note
                            && let Some((id, draft)) = &self.editing_note
                            && *id == entry.id
                        {
                            save_note = Some((*id, draft.clone()));
                            cancel_edit_note = true;
                        } else if response.cancel_note && is_editing_this {
                            cancel_edit_note = true;
                        }
                        if !is_editing_this {
                            if response.body.clicked() {
                                self.selection = Some(entry.id);
                            }
                            if response.body.double_clicked() {
                                copy = Some(entry.id);
                                #[cfg(target_os = "macos")]
                                self.native.paste_to_previous();
                            }
                            if response.body.drag_started() {
                                self.moving_entry = Some(entry.id);
                            }
                        }
                        if response.favorite.clicked() {
                            favorite = Some((entry.id, !entry.favorite));
                        }
                        if response.pin.clicked() {
                            pin = Some(entry.id);
                        }
                    }
                });
                show_next = last >= count.saturating_sub(4);
            });
        if cancel_edit_note {
            self.editing_note = None;
            self.focus_note = false;
            self.focus_search = true;
        }
        if let Some((id, note)) = save_note {
            if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                entry.note = note.trim().to_owned();
            }
            self.send(Job::Note(id, note));
        }
        if let Some((id, current)) = start_edit_note {
            if let Some((prev_id, prev_draft)) = self.editing_note.take()
                && prev_id != id
            {
                self.send(Job::Note(prev_id, prev_draft));
            }
            self.editing_note = Some((id, current));
            self.focus_note = true;
        }
        if show_next {
            self.next_page();
        }
        if let Some((id, enabled)) = favorite {
            self.send(Job::Favorite(id, enabled));
        }
        if let Some(id) = copy {
            #[cfg(windows)]
            self.send(Job::Paste(id, self.opened));
            #[cfg(not(windows))]
            self.send(Job::Restore(id));
        }
        if let Some((id, op)) = assistant {
            self.send(Job::Assistant(id, op));
        }
        if let Some(id) = pin {
            self.send(Job::Pin(id));
        }
        if let Some(id) = edit_content_id {
            self.send(Job::LoadForEdit(id));
        }
        if let Some(id) = unassign_id
            && let Some(label) = current_group_label
        {
            let group = self.category.clone();
            self.undo_unassign = Some((group.clone(), id, Instant::now() + Duration::from_secs(10)));
            self.send(Job::Unassign(group, id));
            self.notice = format!(
                "已从「{label}」移出，按 {} 撤销",
                if cfg!(windows) { "Ctrl+Z" } else { "⌘Z" }
            );
        }
    }

    fn content_editor_modal(&mut self, ctx: &Context) {
        let Some(editor) = self.editing_content.as_mut() else {
            return;
        };
        let mut close = false;
        let mut save: Option<(i64, String, bool)> = None;
        let (cmd_enter, esc) = ctx.input(|input| {
            (
                input.modifiers.command && input.key_pressed(Key::Enter),
                input.key_pressed(Key::Escape),
            )
        });
        if esc {
            close = true;
        } else if cmd_enter && !editor.text.is_empty() {
            save = Some((editor.id, editor.text.clone(), false));
        }
        let rect = ctx.content_rect();
        let modal_w = (rect.width() - 48.0).clamp(320.0, 560.0);
        let modal_h = (rect.height() - 32.0).clamp(180.0, 236.0);
        egui::Area::new(Id::unique("content-editor-overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.allocate_exact_size(rect.size(), Sense::click());
                ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(96));
            });
        egui::Area::new(Id::unique("content-editor-modal"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(theme::card())
                    .stroke(Stroke::new(1.0, theme::line()))
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);
                        ui.set_min_height(modal_h);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("编辑内容").size(14.5).strong().color(theme::ink()));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(if cfg!(windows) {
                                        "Ctrl+Enter 保存 · Esc 取消"
                                    } else {
                                        "⌘Enter 保存 · Esc 取消"
                                    })
                                    .size(11.0)
                                    .color(theme::muted()),
                                );
                            });
                        });
                        ui.add_space(8.0);
                        let edit_h = if editor.conflict.is_some() {
                            modal_h - 118.0
                        } else {
                            modal_h - 82.0
                        }
                        .max(76.0);
                        ScrollArea::vertical()
                            .id_salt("content-editor-scroll")
                            .max_height(edit_h)
                            .show(ui, |ui| {
                                let resp = ui.add_sized(
                                    vec2(ui.available_width(), edit_h),
                                    TextEdit::multiline(&mut editor.text)
                                        .id(Id::unique("content-editor-field"))
                                        .font(FontId::proportional(13.5))
                                        .desired_width(f32::INFINITY),
                                );
                                if resp.changed() {
                                    editor.conflict = None;
                                }
                                if editor.focus {
                                    resp.request_focus();
                                    editor.focus = false;
                                }
                            });
                        if let Some(msg) = editor.conflict.clone() {
                            ui.add_space(8.0);
                            Frame::new()
                                .fill(theme::selected())
                                .corner_radius(6)
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(msg).size(12.0).color(theme::ink()),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if ui.button("继续编辑").clicked() {
                                                editor.conflict = None;
                                                editor.focus = true;
                                            }
                                            if ui
                                                .add(
                                                    Button::new(
                                                        RichText::new("合并覆盖对方")
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(theme::accent())
                                                    .stroke(Stroke::NONE)
                                                    .corner_radius(6),
                                                )
                                                .clicked()
                                            {
                                                save = Some((editor.id, editor.text.clone(), true));
                                            }
                                        });
                                    });
                                });
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let can_save = !editor.text.is_empty();
                                if ui
                                    .add_enabled(
                                        can_save,
                                        Button::new(
                                            RichText::new("保存").color(Color32::WHITE),
                                        )
                                        .fill(theme::accent())
                                        .stroke(Stroke::NONE)
                                        .min_size(vec2(64.0, 26.0))
                                        .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    save = Some((editor.id, editor.text.clone(), false));
                                }
                                if ui
                                    .add(
                                        Button::new("取消")
                                            .min_size(vec2(64.0, 26.0))
                                            .corner_radius(6),
                                    )
                                    .clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                    });
            });
        if close {
            self.editing_content = None;
            self.focus_search = true;
        } else if let Some((id, text, replace)) = save {
            self.send(Job::UpdateText(id, text, replace));
        }
    }

    fn footer(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let status = self.clipboard_notice.as_deref().unwrap_or(&self.notice);
            if !status.is_empty() {
                ui.add(egui::Label::new(RichText::new(status).size(11.0).color(theme::muted())).truncate());
            }
            if let Some((id, _)) = self.undo.clone()
                && ui.button("撤销删除").clicked()
            {
                self.undo = None;
                self.send(Job::Undo(id));
            }
            if !self.entries.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(if cfg!(windows) {
                            "Tab 切分组    ← → 选择    Ctrl+E 备注    ↵ 复制    双击 粘贴"
                        } else {
                            "Tab 切分组    ← → 选择    ⌘E 备注    ↵ 复制    双击 粘贴"
                        })
                            .size(11.0)
                            .color(theme::muted()),
                    );
                });
            }
        });
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        self.panel.attach(_frame);
        self.process(ctx);
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sync_theme(&ctx);
        #[cfg(windows)]
        if !self.visible {
            if self.settings_open {
                self.preferences(&ctx);
            }
            self.native.render(&ctx);
            self.child_viewport_alive = self.native.has_overlays();
            if self.root_waking_for_overlay {
                self.root_waking_for_overlay = false;
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(false));
            }
            return;
        }
        let editing_group = self.adding.is_some();
        let editing_note = self.editing_note.is_some();
        let editing_content = self.editing_content.is_some();
        // Track Chinese/Japanese/Korean IME composition state early so Tab/Enter/Esc never interrupt composition.
        ctx.input(|input| {
            for event in &input.events {
                if let egui::Event::Ime(ime) = event {
                    match ime {
                        egui::ImeEvent::Preedit { text, .. } => {
                            self.ime_composing = !text.is_empty();
                        }
                        egui::ImeEvent::Commit(_) => {
                            self.ime_composing = false;
                        }
                        _ => {}
                    }
                }
            }
        });
        // Intercept Tab / Shift+Tab cycling and Tab + 1..9 direct group jump BEFORE viewer()
        // so egui never moves widget focus on Tab and never types chord digits into the search field.
        if !self.settings_open
            && !editing_group
            && !editing_note
            && !editing_content
            && !self.ime_composing
        {
            let mut cycle_dir: Option<bool> = None;
            let mut jump_group: Option<usize> = None;
            ctx.input_mut(|input| {
                let digit_keys = [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                    Key::Num8,
                    Key::Num9,
                ];
                let mut tab_pressed_in_batch = false;
                let mut retained = Vec::with_capacity(input.events.len());
                for ev in input.events.drain(..) {
                    match &ev {
                        egui::Event::Key {
                            key: Key::Tab,
                            pressed: true,
                            repeat,
                            modifiers,
                            ..
                        } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => {
                            tab_pressed_in_batch = true;
                            if !*repeat && self.tab_hold.is_none() {
                                self.tab_hold = Some(TabHold {
                                    pressed_at: Instant::now(),
                                    shift: modifiers.shift,
                                    chord_used: false,
                                });
                            }
                            continue;
                        }
                        egui::Event::Key {
                            key: Key::Tab,
                            pressed: false,
                            ..
                        } => {
                            if let Some(hold) = self.tab_hold.take()
                                && !hold.chord_used
                                && jump_group.is_none()
                            {
                                cycle_dir = Some(hold.shift);
                            }
                            continue;
                        }
                        egui::Event::Key {
                            key,
                            pressed: true,
                            ..
                        } if self.tab_hold.is_some() => {
                            if let Some(idx) = digit_keys.iter().position(|k| k == key) {
                                if let Some(hold) = &mut self.tab_hold {
                                    hold.chord_used = true;
                                }
                                jump_group = Some(idx);
                                continue;
                            }
                        }
                        egui::Event::Key {
                            key,
                            pressed: false,
                            ..
                        } if self.tab_hold.is_some() && digit_keys.contains(key) => {
                            continue;
                        }
                        egui::Event::Text(text)
                            if self.tab_hold.is_some()
                                && text.chars().all(|c| c.is_ascii_digit() || c == '\t') =>
                        {
                            continue;
                        }
                        _ => {}
                    }
                    retained.push(ev);
                }
                input.events = retained;
                if self.tab_hold.is_some() && !tab_pressed_in_batch && !input.key_down(Key::Tab) {
                    if let Some(hold) = self.tab_hold.take()
                        && !hold.chord_used
                        && jump_group.is_none()
                    {
                        cycle_dir = Some(hold.shift);
                    }
                }
            });
            if let Some(idx) = jump_group {
                if let Some(cat) = self.categories.get(idx) {
                    let target = cat.id.clone();
                    self.select_category(target);
                }
            } else if let Some(reverse) = cycle_dir
                && !self.categories.is_empty()
            {
                let len = self.categories.len();
                let cur = self
                    .categories
                    .iter()
                    .position(|c| c.id == self.category)
                    .unwrap_or(0);
                let next = if reverse {
                    (cur + len - 1) % len
                } else {
                    (cur + 1) % len
                };
                let target = self.categories[next].id.clone();
                self.select_category(target);
            }
        } else if self.tab_hold.is_some() {
            self.tab_hold = None;
        }
        self.viewer(ui);
        self.content_editor_modal(&ctx);
        self.native.render(&ctx);
        #[cfg(windows)]
        {
            self.child_viewport_alive = self.native.has_overlays();
        }
        if editing_group || self.editing_note.is_some() || self.editing_content.is_some() {
            if let Some((id, _)) = &self.editing_note
                && !self.entries.iter().any(|e| e.id == *id)
            {
                self.editing_note = None;
                self.focus_note = false;
            }
            return;
        }
        let escape = ctx.input(|input| input.key_pressed(Key::Escape));
        if escape {
            if self.ime_composing {
                self.ime_composing = false;
            } else if self.adding.is_some() {
                self.adding = None;
            } else if self.settings_open {
                self.settings_open = false;
                self.usage_query = None;
            } else if !self.search.is_empty() || self.search_open {
                self.search.clear();
                self.search_open = false;
                self.focus_search = true;
                self.refresh(true);
            } else if self.edit_tab.is_some() {
                self.edit_tab = None;
            } else {
                self.visibility(&ctx, false);
            }
        }
        if !self.settings_open && !self.ime_composing {
            if ctx.input(|input| input.modifiers.command && input.key_pressed(Key::Z))
                && let Some((group, id, deadline)) = self.undo_unassign.clone()
                && deadline > Instant::now()
            {
                self.undo_unassign = None;
                self.send(Job::Assign(group, id));
                self.notice = "已撤销移出分组".into();
                return;
            }
            if ctx.input(|input| {
                input.modifiers.command && input.modifiers.shift && input.key_pressed(Key::E)
            }) && let Some(entry) = self
                .entries
                .iter()
                .find(|entry| Some(entry.id) == self.selection && entry.kind == Kind::Text)
            {
                self.send(Job::LoadForEdit(entry.id));
                return;
            }
            if ctx.input(|input| {
                (input.modifiers.command && input.key_pressed(Key::E))
                    || input.key_pressed(Key::F2)
            }) && let Some(entry) = self
                .entries
                .iter()
                .find(|entry| Some(entry.id) == self.selection)
            {
                self.editing_note = Some((entry.id, entry.note.clone()));
                self.focus_note = true;
                self.reveal_selected = true;
                ctx.request_repaint();
                return;
            }
            if ctx.input(|input| input.modifiers.command && input.key_pressed(Key::T))
                && let Some(entry) = self
                    .entries
                    .iter()
                    .find(|entry| Some(entry.id) == self.selection)
            {
                self.send(Job::Pin(entry.id));
            }
            if let Some(index) = ctx.input(|input| {
                [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                    Key::Num8,
                    Key::Num9,
                ]
                .into_iter()
                .position(|key| input.modifiers.command && input.key_pressed(key))
            }) && let Some(entry) = self.entries.get(index)
            {
                self.send(Job::Restore(entry.id));
            }
            if !self.search_open || self.search.is_empty() {
                let (left, right, enter) = ctx.input(|input| {
                    (
                        input.key_pressed(Key::ArrowLeft),
                        input.key_pressed(Key::ArrowRight),
                        input.key_pressed(Key::Enter),
                    )
                });
                if (left || right) && !self.entries.is_empty() {
                    let index = self
                        .entries
                        .iter()
                        .position(|entry| Some(entry.id) == self.selection)
                        .unwrap_or(0);
                    let next = if left {
                        index.saturating_sub(1)
                    } else {
                        (index + 1).min(self.entries.len() - 1)
                    };
                    self.selection = Some(self.entries[next].id);
                    self.reveal_selected = true;
                    ctx.request_repaint();
                }
                if enter && let Some(id) = self.selection {
                    self.send(Job::Restore(id));
                    #[cfg(target_os = "macos")]
                    self.native.paste_to_previous();
                }
            } else if ctx.input(|input| input.key_pressed(Key::Enter))
                && let Some(id) = self.selection
            {
                self.send(Job::Restore(id));
                #[cfg(target_os = "macos")]
                self.native.paste_to_previous();
            }
        }
        if self.moving_entry.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
}

fn recorded_shortcut(key: Key, modifiers: egui::Modifiers) -> Option<String> {
    let name = key.name();
    let function = name
        .strip_prefix('F')
        .is_some_and(|number| number.parse::<u8>().is_ok());
    if !function && !(modifiers.ctrl || modifiers.alt || modifiers.mac_cmd) {
        return None;
    }
    let mut parts = Vec::new();
    for (pressed, name) in [
        (modifiers.ctrl, "Ctrl"),
        (modifiers.alt, "Alt"),
        (modifiers.shift, "Shift"),
        (modifiers.mac_cmd, "Super"),
    ] {
        if pressed {
            parts.push(name);
        }
    }
    parts.push(name);
    Some(parts.join("+"))
}

fn preference_tab(ui: &mut Ui, title: &str, icon: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(82.0, 69.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, title));
    let paint = ui.painter();
    if selected || response.hovered() {
        paint.rect_filled(rect, 11.0, if selected { theme::selected() } else { theme::hover() });
    }
    let color = if selected { theme::accent() } else { theme::muted() };
    icons::draw_scaled(
        paint,
        icon,
        pos2(rect.center().x, rect.top() + 22.0),
        color,
        1.75,
    );
    paint.text(
        pos2(rect.center().x, rect.top() + 52.0),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(16.0),
        color,
    );
    response
}

fn preference_box(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(theme::card())
        .corner_radius(11)
        .stroke(Stroke::new(1.0, theme::line()))
        .inner_margin(Margin::symmetric(20, 8))
        .show(ui, body);
}

fn setting_row(ui: &mut Ui, title: &str, subtitle: &str, control: impl FnOnce(&mut Ui)) {
    let height = if subtitle.is_empty() { 62.0 } else { 71.0 };
    form_row(ui, title, subtitle, height, 19.0, 15.0, control);
}

fn compact_setting_row(ui: &mut Ui, title: &str, subtitle: &str, control: impl FnOnce(&mut Ui)) {
    form_row(ui, title, subtitle, 54.0, 16.0, 13.0, control);
}

fn form_row(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    height: f32,
    title_size: f32,
    detail_size: f32,
    control: impl FnOnce(&mut Ui),
) {
    let width = ui.available_width();
    let left_column = (width * 0.527).round();
    ui.allocate_ui_with_layout(
        vec2(width, height),
        Layout::left_to_right(Align::Min),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                vec2(left_column, height),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_min_size(vec2(left_column, height));
                    let top = if subtitle.is_empty() {
                        (height - title_size) / 2.0 - 3.0
                    } else {
                        8.0
                    };
                    ui.add_space(top);
                    ui.label(RichText::new(title).size(title_size).strong());
                    if !subtitle.is_empty() {
                        ui.add_space(3.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(subtitle).size(detail_size).color(theme::muted()),
                            )
                            .truncate(),
                        );
                    }
                },
            );
            ui.allocate_ui_with_layout(
                vec2(width - left_column, height - 4.0),
                Layout::left_to_right(Align::Center),
                control,
            );
        },
    );
}

fn toggle(ui: &mut Ui, on: &mut bool, label: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(52.0, 29.0), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
    let paint = ui.painter();
    paint.rect(
        rect,
        15.0,
        if *on { theme::accent() } else { theme::switch_off() },
        Stroke::new(
            1.0,
            if *on {
                theme::accent()
            } else {
                theme::switch_off().gamma_multiply(0.93)
            },
        ),
        StrokeKind::Inside,
    );
    let center = pos2(
        if *on {
            rect.right() - 14.5
        } else {
            rect.left() + 14.5
        },
        rect.center().y,
    );
    paint.circle_filled(center + vec2(0.0, 0.8), 12.1, Color32::from_black_alpha(27));
    paint.circle_filled(center, 11.8, theme::card());
}

struct CardResponse {
    body: egui::Response,
    favorite: egui::Response,
    pin: egui::Response,
    action: Option<AiAction>,
    start_note_edit: bool,
    clear_note: bool,
    commit_note: bool,
    cancel_note: bool,
    edit_content: bool,
    unassign: bool,
}

fn tag_pill_colors(tag: &str, dark: bool) -> (Color32, Color32) {
    let mut hash: u32 = 2166136261;
    for b in tag.as_bytes() {
        hash ^= u32::from(*b);
        hash = hash.wrapping_mul(16777619);
    }
    match hash % 5 {
        0 => {
            if dark {
                (
                    Color32::from_rgba_unmultiplied(56, 139, 253, 46),
                    Color32::from_rgb(121, 184, 255),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(0, 113, 227, 28),
                    Color32::from_rgb(0, 98, 204),
                )
            }
        }
        1 => {
            if dark {
                (
                    Color32::from_rgba_unmultiplied(46, 160, 67, 46),
                    Color32::from_rgb(110, 218, 132),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(26, 148, 66, 28),
                    Color32::from_rgb(20, 122, 54),
                )
            }
        }
        2 => {
            if dark {
                (
                    Color32::from_rgba_unmultiplied(210, 153, 34, 48),
                    Color32::from_rgb(242, 194, 92),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(217, 119, 6, 28),
                    Color32::from_rgb(176, 88, 0),
                )
            }
        }
        3 => {
            if dark {
                (
                    Color32::from_rgba_unmultiplied(163, 113, 247, 46),
                    Color32::from_rgb(204, 171, 255),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(124, 58, 237, 26),
                    Color32::from_rgb(104, 42, 209),
                )
            }
        }
        _ => {
            if dark {
                (
                    Color32::from_rgba_unmultiplied(248, 81, 73, 44),
                    Color32::from_rgb(255, 153, 148),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(225, 29, 72, 25),
                    Color32::from_rgb(185, 24, 62),
                )
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn card(
    ui: &mut Ui,
    entry: &Entry,
    selected: bool,
    thumbnail: Option<&TextureHandle>,
    source_icon: Option<&TextureHandle>,
    index: usize,
    ai: &AiConfig,
    editing_draft: Option<&mut String>,
    focus_note: &mut bool,
    ime_composing: bool,
    custom_group_label: Option<&str>,
) -> CardResponse {
    let mut action = None;
    let mut start_note_edit = false;
    let mut clear_note = false;
    let mut commit_note = false;
    let mut cancel_note = false;
    let mut edit_content = false;
    let mut unassign = false;
    let (rect, response) =
        ui.allocate_exact_size(vec2(CARD_WIDTH, CARD_HEIGHT), Sense::click_and_drag());
    let paint = ui.painter_at(rect);
    let border = if selected { theme::accent() } else { theme::line() };
    paint.rect(
        rect,
        10.0,
        theme::card(),
        Stroke::new(if selected { 2.0 } else { 1.0 }, border),
        StrokeKind::Inside,
    );
    let type_rect = Rect::from_min_size(rect.min + vec2(12.0, 10.0), vec2(40.0, 21.0));
    let tint = match entry.kind {
        Kind::Text => theme::field(),
        Kind::Image => theme::selected(),
        Kind::Files => theme::field(),
    };
    paint.rect_filled(type_rect, 5.0, tint);
    paint.text(
        type_rect.center(),
        Align2::CENTER_CENTER,
        entry.kind.label(),
        FontId::proportional(11.0),
        theme::ink(),
    );
    let right = rect.right();
    if let Some(source) = &entry.source {
        let source_pos = pos2(type_rect.right() + 18.0, rect.top() + 20.5);
        let source_rect = Rect::from_center_size(source_pos, vec2(20.0, 20.0));
        if let Some(icon) = source_icon {
            paint.image(
                icon.id(),
                source_rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            icons::draw(&paint, "app", source_pos, theme::muted());
        }
        ui.interact(
            source_rect,
            ui.scope_id().with(("source", entry.id)),
            Sense::hover(),
        )
        .on_hover_text(format!(
            "{}{}",
            if entry.source_inferred {
                "推测来自 "
            } else {
                "来自 "
            },
            source
        ));
    }
    let note_btn_x = if entry.kind != Kind::Files {
        right - 101.0
    } else {
        right - 72.5
    };
    let note_btn_rect = Rect::from_center_size(pos2(note_btn_x, rect.top() + 20.0), vec2(25.0, 27.0));
    let note_btn = ui.interact(
        note_btn_rect,
        ui.scope_id().with(("edit-note", entry.id)),
        Sense::click(),
    );
    let has_note = !entry.note.trim().is_empty();
    let card_hovered = ui.rect_contains_pointer(rect);
    if card_hovered || selected || has_note || editing_draft.is_some() {
        if note_btn.hovered() || editing_draft.is_some() {
            paint.rect_filled(note_btn_rect, 6.0, theme::hover());
        }
        icons::draw_scaled(
            &paint,
            "pen",
            note_btn_rect.center(),
            if has_note || editing_draft.is_some() {
                theme::accent()
            } else {
                theme::muted()
            },
            0.88,
        );
    }
    if note_btn
        .on_hover_text(if cfg!(windows) {
            if has_note { "编辑备注 · Ctrl+E" } else { "添加备注 · Ctrl+E" }
        } else if has_note {
            "编辑备注 · ⌘E"
        } else {
            "添加备注 · ⌘E"
        })
        .clicked()
    {
        start_note_edit = true;
    }
    if entry.kind != Kind::Files {
        let at = pos2(right - 74.0, rect.top() + 20.0);
        let r = Rect::from_center_size(at, vec2(26.0, 27.0));
        let click = ui.interact(r, ui.scope_id().with(("ai", entry.id)), Sense::click());
        if click.hovered() {
            paint.rect_filled(r, 6, theme::hover());
        }
        icons::draw(&paint, "assistant", at, theme::muted());
        egui::Popup::menu(&click).show(|ui| {
            for op in ai.actions(entry.kind == Kind::Image) {
                if ui.button(op.name()).clicked() {
                    action = Some(op);
                    ui.close();
                }
            }
        });
        click.on_hover_text("AI 操作");
    }
    let favorite_rect =
        Rect::from_center_size(pos2(right - 18.5, rect.top() + 20.0), vec2(29.0, 27.0));
    let favorite = ui.interact(
        favorite_rect,
        ui.scope_id().with(("favorite", entry.id)),
        Sense::click(),
    );
    if favorite.hovered() {
        paint.rect_filled(favorite_rect, 7.0, theme::paper());
    }
    icons::draw(
        &paint,
        if entry.favorite {
            "star-filled"
        } else {
            "star"
        },
        favorite_rect.center(),
        if entry.favorite { theme::accent() } else { theme::muted() },
    );

    if let Some(draft) = editing_draft {
        if !ime_composing {
            ui.input_mut(|input| {
                let mut save_hit = false;
                let mut cancel_hit = false;
                let mut kept = Vec::with_capacity(input.events.len());
                for ev in input.events.drain(..) {
                    match &ev {
                        egui::Event::Key {
                            key: Key::Enter,
                            pressed: true,
                            modifiers,
                            ..
                        } if !modifiers.shift => {
                            save_hit = true;
                            continue;
                        }
                        egui::Event::Key {
                            key: Key::Escape,
                            pressed: true,
                            ..
                        } => {
                            cancel_hit = true;
                            continue;
                        }
                        egui::Event::Text(t) if save_hit && (t == "\n" || t == "\r") => {
                            continue;
                        }
                        _ => {}
                    }
                    kept.push(ev);
                }
                input.events = kept;
                if save_hit {
                    commit_note = true;
                }
                if cancel_hit {
                    cancel_note = true;
                }
            });
        }
        let editor_box = Rect::from_min_max(rect.min + vec2(10.0, 38.0), rect.max - vec2(10.0, 33.0));
        paint.rect(
            editor_box,
            7.0,
            theme::field(),
            Stroke::new(1.2, theme::accent()),
            StrokeKind::Inside,
        );
        let text_area = Rect::from_min_max(
            editor_box.min + vec2(7.0, 5.0),
            pos2(editor_box.right() - 7.0, editor_box.bottom() - 20.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(text_area)
                .layout(Layout::top_down(Align::Min)),
        );
        let edit_id = Id::unique(("card-note-editor", entry.id));
        let out = ScrollArea::vertical()
            .id_salt(("card-note-scroll", entry.id))
            .max_height(text_area.height())
            .show(&mut child, |ui| {
                TextEdit::multiline(draft)
                    .id(edit_id)
                    .font(FontId::proportional(12.5))
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .frame(Frame::NONE)
                    .hint_text(
                        RichText::new("输入备注，#标签 自动变胶囊…")
                            .size(12.0)
                            .color(theme::muted()),
                    )
                    .show(ui)
            })
            .inner;
        if *focus_note {
            out.response.request_focus();
            let end = egui::text::CCursor::new(draft.chars().count());
            let mut state = out.state;
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), out.response.id);
            *focus_note = false;
        } else if !cancel_note && out.response.lost_focus() {
            commit_note = true;
        }
        let hint_y = editor_box.bottom() - 10.0;
        paint.text(
            pos2(editor_box.left() + 8.0, hint_y),
            Align2::LEFT_CENTER,
            "↵ 保存 · ⇧↵ 换行 · Esc 取消",
            FontId::proportional(10.0),
            theme::muted(),
        );
        let save_rect = Rect::from_min_max(
            pos2(editor_box.right() - 38.0, editor_box.bottom() - 19.0),
            pos2(editor_box.right() - 6.0, editor_box.bottom() - 3.0),
        );
        let save_btn = ui.interact(
            save_rect,
            ui.scope_id().with(("save-note-btn", entry.id)),
            Sense::click(),
        );
        if save_btn.hovered() {
            paint.rect_filled(save_rect, 4.0, theme::selected());
        }
        paint.text(
            save_rect.center(),
            Align2::CENTER_CENTER,
            "保存",
            FontId::proportional(10.5),
            theme::accent(),
        );
        if save_btn.clicked() {
            commit_note = true;
        }
    } else {
        let dark = theme::palette().paper.r() < 128;
        let content_top = if has_note {
            let note_rect = Rect::from_min_max(
                pos2(rect.left() + 12.0, rect.top() + 38.0),
                pos2(right - 12.0, rect.top() + 59.0),
            );
            let note_hit = ui.interact(
                note_rect,
                ui.scope_id().with(("note-strip", entry.id)),
                Sense::click(),
            );
            let (tags, summary) = crate::model::parse_note_display(&entry.note);
            if note_hit.hovered() {
                paint.rect_filled(note_rect.expand(1.5), 5.0, theme::hover());
            } else if tags.is_empty() {
                paint.rect_filled(note_rect, 5.0, theme::field());
            }
            let note_paint = paint.with_clip_rect(note_rect);
            let mut cursor_x = note_rect.left();
            if tags.is_empty() {
                let bar = Rect::from_min_size(
                    pos2(note_rect.left() + 4.0, note_rect.top() + 4.5),
                    vec2(2.5, note_rect.height() - 9.0),
                );
                note_paint.rect_filled(bar, 1.5, theme::accent());
                cursor_x += 11.5;
            } else {
                for tag in &tags {
                    if cursor_x >= note_rect.right() - 18.0 {
                        break;
                    }
                    let (bg, fg) = tag_pill_colors(tag, dark);
                    let galley = note_paint.layout_no_wrap(
                        tag.clone(),
                        FontId::proportional(11.0),
                        fg,
                    );
                    let pill_w = (galley.size().x + 11.0).min(note_rect.right() - cursor_x);
                    let pill_rect = Rect::from_min_size(
                        pos2(cursor_x, note_rect.center().y - 9.0),
                        vec2(pill_w, 18.0),
                    );
                    note_paint.rect_filled(pill_rect, 4.5, bg);
                    note_paint
                        .with_clip_rect(pill_rect.shrink2(vec2(3.0, 0.0)))
                        .galley(
                            pos2(
                                pill_rect.left() + 5.5,
                                pill_rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            fg,
                        );
                    cursor_x = pill_rect.right() + 4.5;
                }
            }
            if !summary.is_empty() && cursor_x < note_rect.right() - 12.0 {
                let avail = (note_rect.right() - 4.0 - cursor_x).max(8.0);
                let mut shown = String::new();
                let font = FontId::proportional(11.5);
                let mut truncated = false;
                for ch in summary.chars() {
                    let mut next = shown.clone();
                    next.push(ch);
                    let g = note_paint.layout_no_wrap(next, font.clone(), theme::ink());
                    if g.size().x > avail - 8.0 {
                        truncated = true;
                        break;
                    }
                    shown.push(ch);
                }
                if truncated {
                    shown.push('…');
                }
                let galley = note_paint.layout_no_wrap(
                    shown,
                    font,
                    if tags.is_empty() {
                        theme::ink()
                    } else {
                        theme::muted()
                    },
                );
                note_paint.galley(
                    pos2(cursor_x, note_rect.center().y - galley.size().y * 0.5),
                    galley,
                    theme::ink(),
                );
            }
            if note_hit.clicked() {
                start_note_edit = true;
            }
            note_hit.on_hover_ui(|ui| {
                ui.set_max_width(280.0);
                if !tags.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for tag in &tags {
                            let (bg, fg) = tag_pill_colors(tag, dark);
                            Frame::new()
                                .fill(bg)
                                .corner_radius(4)
                                .inner_margin(Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(format!("#{tag}")).size(11.5).color(fg));
                                });
                        }
                    });
                }
                let body_lines: String = entry
                    .note
                    .lines()
                    .map(str::trim_end)
                    .collect::<Vec<_>>()
                    .join("\n");
                if !summary.is_empty() || tags.is_empty() {
                    if !tags.is_empty() {
                        ui.add_space(3.0);
                    }
                    ui.label(
                        RichText::new(if tags.is_empty() { &body_lines } else { &summary })
                            .size(12.5)
                            .color(theme::ink()),
                    );
                    if !tags.is_empty() && entry.note.contains('\n') {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(&body_lines)
                                .size(11.5)
                                .color(theme::muted()),
                        );
                    }
                }
                ui.add_space(3.0);
                ui.label(
                    RichText::new(if cfg!(windows) {
                        "点击或按 Ctrl+E 编辑备注"
                    } else {
                        "点击或按 ⌘E 编辑备注"
                    })
                    .size(10.5)
                    .color(theme::muted()),
                );
            });
            63.0
        } else {
            41.0
        };

        let content = Rect::from_min_max(
            pos2(rect.left() + 12.0, rect.top() + content_top),
            rect.max - vec2(12.0, 37.0),
        );
        if let Some(texture) = thumbnail {
            paint.rect_filled(content, 5.0, theme::paper());
            let image_size = texture.resolution_vec2();
            let scale = (content.width() / image_size.x).min(content.height() / image_size.y);
            let image_rect = Rect::from_center_size(content.center(), image_size * scale);
            paint.image(
                texture.id(),
                image_rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            let clipped = paint.with_clip_rect(content);
            let text = if entry.preview.is_empty() {
                &entry.title
            } else {
                &entry.preview
            };
            let galley = clipped.layout(
                text.to_owned(),
                FontId::proportional(15.0),
                theme::ink(),
                content.width(),
            );
            clipped.galley(content.min, galley, theme::ink());
        }
    }
    let footer = rect.bottom() - 17.0;
    paint.hline(
        (rect.left() + 11.0)..=(right - 11.0),
        footer - 14.0,
        Stroke::new(1.0, theme::line()),
    );
    paint.text(
        pos2(rect.left() + 12.0, footer),
        Align2::LEFT_CENTER,
        desktop::history_time(entry.copied_at),
        FontId::proportional(10.5),
        theme::muted(),
    );
    paint.text(
        pos2(right - 12.0, footer),
        Align2::RIGHT_CENTER,
        &entry.metric,
        FontId::proportional(10.5),
        theme::muted(),
    );
    if index < 9 {
        paint.text(
            pos2(rect.center().x, footer),
            Align2::CENTER_CENTER,
            if cfg!(windows) { format!("Ctrl+{}", index + 1) } else { format!("⌘{}", index + 1) },
            FontId::proportional(10.5),
            if selected { theme::accent() } else { theme::muted() },
        );
    }
    let pin = {
        let at = pos2(right - 45.0, rect.top() + 20.0);
        let bounds = Rect::from_center_size(at, vec2(25.0, 27.0));
        let hit = ui.interact(
            bounds,
            ui.scope_id().with(("pin-clip", entry.id)),
            Sense::click(),
        );
        if hit.hovered() {
            paint.rect_filled(bounds, 7.0, theme::paper());
        }
        icons::draw(&paint, "pin", at, theme::muted());
        hit.on_hover_text(match entry.kind {
            Kind::Image => if cfg!(windows) { "钉图 · Ctrl+T" } else { "钉图 · ⌘T" },
            Kind::Files => if cfg!(windows) { "钉文件 · Ctrl+T" } else { "钉文件 · ⌘T" },
            Kind::Text => if cfg!(windows) { "钉为便签 · Ctrl+T" } else { "钉为便签 · ⌘T" },
        })
    };
    response.context_menu(|ui| {
        let edit_label = if cfg!(windows) {
            if has_note { "编辑备注\tCtrl+E" } else { "添加备注\tCtrl+E" }
        } else if has_note {
            "编辑备注\t⌘E"
        } else {
            "添加备注\t⌘E"
        };
        if ui.button(edit_label).clicked() {
            start_note_edit = true;
            ui.close();
        }
        if has_note && ui.button("清除备注").clicked() {
            clear_note = true;
            ui.close();
        }
        if entry.kind == Kind::Text {
            let content_label = if cfg!(windows) {
                "编辑内容\tCtrl+Shift+E"
            } else {
                "编辑内容\t⇧⌘E"
            };
            if ui.button(content_label).clicked() {
                edit_content = true;
                ui.close();
            }
        }
        if let Some(group_label) = custom_group_label {
            ui.separator();
            if ui.button(format!("从「{group_label}」移出")).clicked() {
                unassign = true;
                ui.close();
            }
        }
    });
    CardResponse {
        body: response,
        favorite: favorite.on_hover_text(if entry.favorite {
            "取消收藏"
        } else {
            "收藏"
        }),
        pin,
        action,
        start_note_edit,
        clear_note,
        commit_note,
        cancel_note,
        edit_content,
        unassign,
    }
}
fn number_setting(
    ui: &mut Ui,
    value: &mut u32,
    unit: &str,
    range: std::ops::RangeInclusive<u32>,
    presets: &[u32],
) {
    let id = ui.scope_id().with(("number-draft", unit));
    let tokens = unit == "Token";
    let extra = if tokens { 46. } else { 0. };
    let mut draft = ui
        .data(|data| data.get_temp::<String>(id))
        .unwrap_or_else(|| value.to_string());
    let mut next = None;
    ui.spacing_mut().item_spacing.x = 0.0;
    let (area, _) = ui.allocate_exact_size(vec2(180. + extra, 32.), Sense::hover());
    ui.painter()
        .rect(area, 8., theme::card(), Stroke::new(1., theme::line()), StrokeKind::Inside);
    for x in [32., 115. + extra, 147. + extra] {
        ui.painter().vline(
            area.left() + x,
            (area.top() + 5.)..=(area.bottom() - 5.),
            Stroke::new(1., theme::line()),
        );
    }
    let cell = |x, w| Rect::from_min_size(area.min + vec2(x, 1.), vec2(w, 30.));
    let button = |ui: &mut Ui, x: f32, label: &str| {
        ui.put(
            cell(x, 32.),
            Button::new(RichText::new(label).size(18.).color(theme::accent())).frame(false),
        )
    };
    if button(ui, 0., "−").on_hover_text("减少").clicked() {
        next = Some(value.saturating_sub(1));
    }
    let input = ui.put(
        cell(34., if tokens { 74. } else { 44. }),
        TextEdit::singleline(&mut draft)
            .id(id.with("input"))
            .char_limit(if tokens { 6 } else { 3 })
            .align(Align2::RIGHT_CENTER)
            .font(FontId::monospace(15.))
            .frame(Frame::NONE),
    );
    if input.has_focus() && !ui.input(|i| i.key_pressed(Key::Escape)) {
        draft.retain(|c| c.is_ascii_digit());
        ui.painter()
            .rect_stroke(area, 8., Stroke::new(1.5, theme::accent()), StrokeKind::Inside);
        ui.data_mut(|data| data.insert_temp(id, draft));
    } else {
        if input.lost_focus() && !ui.input(|i| i.key_pressed(Key::Escape)) {
            next = draft.parse().ok();
        }
        ui.data_mut(|data| data.remove::<String>(id));
    }
    ui.painter().text(
        if tokens {
            cell(110., 49.)
        } else {
            cell(80., 32.)
        }
        .left_center()
            + vec2(2., 0.),
        Align2::LEFT_CENTER,
        unit,
        FontId::proportional(13.5),
        theme::muted(),
    );
    if button(ui, 115. + extra, "+")
        .on_hover_text("增加")
        .clicked()
    {
        next = Some(*value + 1);
    }
    let options = ui.interact(cell(147. + extra, 32.), id.with("presets"), Sense::click());
    icons::draw(ui.painter(), "chevrons", options.rect.center(), theme::accent());
    egui::Popup::menu(&options).show(|ui| {
        ui.set_min_width(108.);
        for &n in presets {
            let label = if n == 0 {
                if tokens {
                    "模型默认"
                } else {
                    "仅按条数"
                }
                .to_owned()
            } else {
                format!("{n} {unit}")
            };
            if ui.selectable_label(*value == n, label).clicked() {
                next = Some(n);
                ui.close();
            }
        }
    });
    options.on_hover_text("选择常用值");
    if let Some(n) = next {
        *value = n.clamp(*range.start(), *range.end())
    }
}

fn color_theme_segments(ui: &mut Ui, selected: &mut ColorTheme) {
    let p = theme::palette();
    let (strip, _) = ui.allocate_exact_size(vec2(246., 30.), Sense::hover());
    ui.painter().rect_filled(strip, 9, p.segment_track);
    for (index, scheme) in [ColorTheme::Graphite, ColorTheme::Minimal, ColorTheme::Paper]
        .into_iter()
        .enumerate()
    {
        let rect = Rect::from_min_size(strip.min + vec2(2. + 81. * index as f32, 2.), vec2(81., 26.));
        let response = ui.interact(
            rect,
            ui.scope_id().with(("color-theme-segment", index)),
            Sense::click(),
        );
        if response.clicked() {
            *selected = scheme;
        }
        let active = *selected == scheme;
        if active {
            ui.painter()
                .rect_filled(rect.translate(vec2(0., 1.)), 7, p.shadow_soft);
            ui.painter().rect_filled(rect, 7, p.segment_active);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 7, p.hover);
        }
        let dot = match scheme {
            ColorTheme::Graphite => Color32::from_rgb(0, 122, 255),
            ColorTheme::Minimal => Color32::from_rgb(29, 29, 31),
            ColorTheme::Paper => Color32::from_rgb(43, 91, 132),
        };
        ui.painter()
            .circle_filled(pos2(rect.left() + 12., rect.center().y), 4.0, dot);
        ui.painter().text(
            pos2(rect.center().x + 5., rect.center().y),
            Align2::CENTER_CENTER,
            scheme.label(),
            FontId::proportional(12.5),
            if active { p.ink } else { p.muted },
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, active, scheme.label())
        });
    }
}

fn appearance_segments(ui: &mut Ui, selected: &mut Appearance) {
    let p = theme::palette();
    let (strip, _) = ui.allocate_exact_size(vec2(216., 30.), Sense::hover());
    ui.painter().rect_filled(strip, 9, p.segment_track);
    for (index, mode) in [Appearance::System, Appearance::Light, Appearance::Dark]
        .into_iter()
        .enumerate()
    {
        let rect = Rect::from_min_size(strip.min + vec2(2. + 71. * index as f32, 2.), vec2(71., 26.));
        let response = ui.interact(
            rect,
            ui.scope_id().with(("appearance-segment", index)),
            Sense::click(),
        );
        if response.clicked() {
            *selected = mode;
        }
        let active = *selected == mode;
        if active {
            ui.painter()
                .rect_filled(rect.translate(vec2(0., 1.)), 7, p.shadow_soft);
            ui.painter().rect_filled(rect, 7, p.segment_active);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 7, p.hover);
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            mode.label(),
            FontId::proportional(13.),
            if active { p.ink } else { p.muted },
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, true, active, mode.label())
        });
    }
}

fn ai_segments(ui: &mut Ui, selected: &mut usize) {
    let p = theme::palette();
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
    let strip = Rect::from_center_size(bar.center(), vec2(420., 30.));
    ui.painter().rect_filled(strip, 9, p.segment_track);
    for (index, name) in ["模型与接口", "模型参数", "高级配置", "用量记录"]
        .iter()
        .enumerate()
    {
        let rect = Rect::from_min_size(
            strip.min + vec2(2. + 104. * index as f32, 2.),
            vec2(104., 26.),
        );
        let response = ui.interact(
            rect,
            ui.scope_id().with(("ai-segment", index)),
            Sense::click(),
        );
        if response.clicked() {
            *selected = index;
        }
        let active = *selected == index;
        if active {
            ui.painter().rect_filled(
                rect.translate(vec2(0., 1.)),
                7,
                p.shadow_soft,
            );
            ui.painter().rect_filled(rect, 7, p.segment_active);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 7, p.hover);
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            name,
            FontId::proportional(14.),
            if active { p.ink } else { p.muted },
        );
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, *name));
    }
}

fn ai_picker(ui: &mut Ui, id: &str, selected: &str, body: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().button_padding.y = 5.;
    ui.visuals_mut().widgets.inactive.weak_bg_fill = theme::card();
    ui.visuals_mut().widgets.inactive.bg_fill = theme::card();
    let chooser = egui::ComboBox::from_id_salt(id)
        .selected_text(RichText::new(selected).size(14.))
        .icon(|ui, rect, _, _| icons::draw(ui.painter(), "chevrons", rect.center(), theme::ink()))
        .width(206.0)
        .show_ui(ui, body);
    ui.painter().rect_stroke(
        chooser.response.rect,
        7.,
        Stroke::new(1., theme::line()),
        StrokeKind::Inside,
    );
}

fn ai_row(ui: &mut Ui, title: &str, detail: &str, control: impl FnOnce(&mut Ui)) {
    form_row(ui, title, detail, 46., 15., 12., control);
}

#[derive(Default)]
struct ModelChoices {
    ticket: u64,
    ids: Vec<String>,
    pending: bool,
    error: Option<String>,
    filter: String,
    highlight: Option<usize>,
    refresh: bool,
}
impl ModelChoices {
    fn invalidate(&mut self) {
        *self = Self {
            ticket: self.ticket + 1,
            ..Default::default()
        };
    }
    fn complete(&mut self, ticket: u64, result: Result<Vec<String>, String>) {
        if ticket != self.ticket {
            return;
        }
        self.pending = false;
        match result {
            Ok(mut ids) => {
                ids.sort_unstable();
                ids.dedup();
                self.ids = ids;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }
}
fn model_input(
    ui: &mut Ui,
    value: &mut String,
    hint: &'static str,
    minimax: bool,
    catalog: &mut ModelChoices,
) -> bool {
    let width = ui.available_width();
    let (field, _) = ui.allocate_exact_size(vec2(width, 28.), Sense::hover());
    let arrow = Rect::from_min_max(pos2(field.right() - 31., field.top()), field.max);
    let button = ui.interact(
        arrow,
        ui.scope_id().with(("model-list", hint)),
        Sense::click(),
    );
    ui.painter().rect_filled(field, 7., theme::card());
    let mut edit = field.shrink2(vec2(8., 0.));
    edit.max.x = arrow.min.x;
    let mut input = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("model-id", hint))
            .max_rect(edit)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let output = TextEdit::singleline(value)
        .hint_text(hint)
        .font(FontId::proportional(14.))
        .desired_width(edit.width())
        .frame(Frame::NONE)
        .show(&mut input);
    #[cfg(any(target_os = "macos", windows))]
    let response = paste_menu(&input, value, output, false);
    #[cfg(not(any(target_os = "macos", windows)))]
    let response = output.response.response;
    let mut changed = response.changed();
    if button.clicked() {
        catalog.filter.clear();
        catalog.highlight = None;
    }
    let open = egui::Popup::from_toggle_button_response(&button)
        .anchor(field)
        .align(egui::emath::RectAlign::BOTTOM_END)
        .gap(5.)
        .frame(
            Frame::new()
                .inner_margin(5)
                .corner_radius(11)
                .fill(theme::elevated())
                .stroke(Stroke::new(1., theme::line()))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 4],
                    blur: 18,
                    spread: 0,
                    color: theme::shadow_strong(),
                }),
        )
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(width - 12.)
        .show(|ui| {
            ui.set_width(width - 12.);
            if model_menu(ui, value, minimax, catalog, button.clicked()) {
                changed = true;
                ui.close();
            }
        })
        .is_some();
    let tint = if open || response.has_focus() {
        theme::accent()
    } else {
        theme::line()
    };
    ui.painter()
        .rect_stroke(field, 7., Stroke::new(1., tint), StrokeKind::Inside);
    if open || button.hovered() {
        ui.painter()
            .rect_filled(arrow.shrink2(vec2(4., 3.)), 5., theme::selected());
    }
    icons::draw(
        ui.painter(),
        "down",
        arrow.center(),
        if open { theme::accent() } else { theme::muted() },
    );
    button.on_hover_text("选择模型");
    changed
}

fn model_menu(
    ui: &mut Ui,
    value: &mut String,
    minimax: bool,
    catalog: &mut ModelChoices,
    focus: bool,
) -> bool {
    let width = ui.available_width();
    ui.spacing_mut().item_spacing = vec2(0., 1.);
    let (top, _) = ui.allocate_exact_size(vec2(width, 32.), Sense::hover());
    let refresh_rect =
        Rect::from_center_size(pos2(top.right() - 15., top.center().y), vec2(26., 26.));
    icons::draw_scaled(
        ui.painter(),
        "search",
        pos2(top.left() + 14., top.center().y),
        theme::muted(),
        0.92,
    );
    let mut search = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(
                top.min + vec2(28., 0.),
                pos2(refresh_rect.min.x - 5., top.bottom()),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let response = search.add(
        TextEdit::singleline(&mut catalog.filter)
            .hint_text("搜索模型")
            .desired_width(search.available_width())
            .font(FontId::proportional(13.))
            .frame(Frame::NONE)
            .return_key(None),
    );
    if focus {
        response.request_focus();
    }
    if response.changed() {
        catalog.highlight = None;
    }
    if catalog.pending {
        ui.put(refresh_rect, egui::Spinner::new().size(13.).color(theme::accent()));
    } else {
        let refresh = ui.interact(refresh_rect, ui.scope_id().with("refresh"), Sense::click());
        if refresh.hovered() {
            ui.painter().rect_filled(refresh_rect, 6., theme::field());
        }
        icons::draw(ui.painter(), "refresh", refresh_rect.center(), theme::muted());
        if refresh.on_hover_text("刷新模型列表").clicked()
            || (catalog.ids.is_empty() && catalog.error.is_none())
        {
            catalog.refresh = true;
        }
    }
    ui.painter().hline(
        top.left() + 5. ..=top.right() - 5.,
        top.bottom(),
        Stroke::new(1., theme::field()),
    );
    ui.add_space(4.);
    if let Some(error) = &catalog.error {
        ui.label(RichText::new(error).size(12.).color(theme::muted()));
    }
    let fallback = minimax && catalog.ids.is_empty();
    let filter = catalog.filter.trim().to_lowercase();
    let defaults = [
        "MiniMax-M4",
        "MiniMax-M4-Highspeed",
        "MiniMax-M3.1-Flash",
        "MiniMax-M3",
        "MiniMax-Internal-Model",
        "DeepSeek-Flash",
    ];
    let mut ids: Vec<&str> = catalog
        .ids
        .iter()
        .map(String::as_str)
        .chain(defaults.into_iter().filter(|_| fallback))
        .filter(|id| filter.is_empty() || id.to_lowercase().contains(&filter))
        .collect();
    if ids.is_empty() {
        let hint = if catalog.pending || catalog.refresh {
            "正在获取模型…"
        } else if !filter.is_empty() {
            "没有匹配的模型"
        } else {
            "也可以直接输入模型 ID"
        };
        let (line, _) = ui.allocate_exact_size(vec2(width, 34.), Sense::hover());
        ui.painter().text(
            line.center(),
            Align2::CENTER_CENTER,
            hint,
            FontId::proportional(13.),
            theme::muted(),
        );
        return false;
    }
    // The selected ID should be visible even when a long catalog arrives after the popup opens.
    let current = ids.iter().position(|s| *s == value).map(|index| {
        ids[..=index].rotate_right(1);
        0
    });
    let (down, up, enter) = ui.input(|i| {
        (
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::Enter),
        )
    });
    let pos = catalog.highlight.or(current);
    if down || up {
        catalog.highlight = Some(if down {
            pos.map_or(0, |p| (p + 1).min(ids.len() - 1))
        } else {
            pos.unwrap_or(ids.len())
                .saturating_sub(1)
                .min(ids.len() - 1)
        });
    }
    if enter && let Some(id) = ids.get(catalog.highlight.unwrap_or(0)) {
        *value = (*id).to_owned();
        return true;
    }
    let mut changed = false;
    let row_height = 27.;
    let height = (row_height + 1.) * ids.len().min(6) as f32;
    let mut scroll = ScrollArea::vertical()
        .min_scrolled_height(height)
        .max_height(height)
        .id_salt("model-results");
    if down || up || focus || response.changed() {
        let offset =
            catalog.highlight.or(current).unwrap_or(0).saturating_sub(2) as f32 * (row_height + 1.);
        scroll = scroll.vertical_scroll_offset(offset);
    }
    scroll.show_rows(ui, row_height, ids.len(), |ui, rows| {
        for i in rows {
            let id = ids[i];
            let (row, hit) =
                ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::click());
            let active = hit.hovered() || catalog.highlight == Some(i);
            let selected = current == Some(i);
            if active || selected {
                ui.painter()
                    .rect_filled(row, 6., if active { theme::accent() } else { theme::selected() });
            }
            let color = if active {
                Color32::WHITE
            } else if selected {
                theme::accent()
            } else {
                theme::ink()
            };
            if selected {
                icons::draw_scaled(
                    ui.painter(),
                    "check",
                    pos2(row.left() + 14., row.center().y),
                    color,
                    0.94,
                );
            }
            let mut job = egui::text::LayoutJob::simple_singleline(
                id.to_owned(),
                FontId::proportional(13.5),
                color,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(row.width() - 40.);
            let galley = ui.painter().layout_job(job);
            let truncated = galley.elided;
            ui.painter().galley(
                pos2(row.left() + 28., row.center().y - galley.size().y / 2.),
                galley,
                color,
            );
            if hit.clicked() {
                *value = id.to_owned();
                changed = true;
            }
            if truncated {
                hit.on_hover_text(id);
            }
        }
    });
    if fallback {
        ui.add_space(3.);
        ui.label(
            RichText::new("  内置候选 · 具体权限以接口为准")
                .size(11.5)
                .color(theme::muted()),
        );
    }
    changed
}

fn thinking_label(mode: Thinking) -> &'static str {
    match mode {
        Thinking::Default => "跟随模型",
        Thinking::Adaptive => "开启 · 自适应",
        Thinking::Off => "关闭",
        Thinking::Low => "低 · low",
        Thinking::Medium => "中 · medium",
        Thinking::High => "高 · high",
        Thinking::XHigh => "超高 · xhigh",
        Thinking::Max => "最高 · max",
    }
}

fn sampling_control(
    ui: &mut Ui,
    value: &mut Option<u16>,
    range: Option<std::ops::RangeInclusive<u16>>,
    fixed: &str,
) {
    ui.spacing_mut().item_spacing.x = 8.;
    let Some(range) = range else {
        ui.label(RichText::new(fixed).size(14.).color(theme::muted()));
        return;
    };
    if let Some(hundredths) = value {
        let mut number = *hundredths as f32 / 100.;
        let bounds = (*range.start() as f32 / 100.)..=(*range.end() as f32 / 100.);
        if ui
            .add(
                egui::Slider::new(&mut number, bounds)
                    .step_by(0.01)
                    .fixed_decimals(2),
            )
            .changed()
        {
            *hundredths = (number * 100.).round() as u16;
        }
        if ui
            .add(
                Button::new(RichText::new("重置").size(12.5))
                    .fill(theme::card())
                    .stroke(Stroke::new(1., theme::line()))
                    .corner_radius(6),
            )
            .clicked()
        {
            *value = None;
        }
    } else {
        ui.label(RichText::new("模型默认").size(14.).color(theme::muted()));
        if ui
            .add(
                Button::new(RichText::new("自定义").size(12.5))
                    .fill(theme::card())
                    .stroke(Stroke::new(1., theme::line()))
                    .corner_radius(6),
            )
            .clicked()
        {
            *value = Some(100);
        }
    }
}

impl App {
    fn ai_preferences(&mut self, ui: &mut Ui) {
        ai_segments(ui, &mut self.ai_tab);
        ui.add_space(10.);
        if self.ai_tab == 3 {
            let mut force_refresh = false;
            preference_box(ui, |ui| {
                force_refresh =
                    crate::usage::view(ui, &mut self.usage_filter, self.usage_page.as_ref());
            });
            if force_refresh || self.usage_query != Some(self.usage_filter) {
                self.usage_query = Some(self.usage_filter);
                self.send(Job::Usage(self.usage_filter));
            }
            if let Some(error) = &self.usage_error {
                ui.add_space(6.);
                ui.label(RichText::new(error).size(12.).color(theme::danger()));
            }
            return;
        }
        self.usage_query = None;
        preference_box(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(260.);
            ui.spacing_mut().item_spacing.y = 1.;
            match self.ai_tab {
                1 => self.ai_parameters(ui),
                2 => self.ai_prompts(ui),
                _ => self.ai_models(ui),
            }
        });
        ui.add_space(7.);
        ui.horizontal(|ui| {
            let dirty = self.ai != self.config.ai || !self.api_key.trim().is_empty();
            let fill = if dirty {
                theme::on_accent_bg()
            } else {
                theme::selected()
            };
            let fg = if dirty {
                theme::accent_ink()
            } else {
                theme::accent()
            };
            let stroke = if dirty {
                Stroke::NONE
            } else {
                Stroke::new(1., theme::line())
            };
            if ui
                .add_sized(
                    [92., 30.],
                    Button::new(RichText::new("保存配置").color(fg))
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(7),
                )
                .clicked()
            {
                self.save_ai();
            }
            let (hint, color) = if !self.ai_status.is_empty() {
                let c = if self.ai_status == "已保存" {
                    theme::success()
                } else {
                    theme::danger()
                };
                (self.ai_status.as_str(), c)
            } else if self.ai_tab == 1 {
                ("文字与图片任务分别使用各自的模型参数。", theme::muted())
            } else if self.ai.vision_model.trim().is_empty() {
                ("如需处理截图或图片，请填写支持图片输入的多模态模型。", theme::muted())
            } else {
                ("图片任务会将当前选区或图片连同标注发送给所选供应商。", theme::muted())
            };
            ui.label(RichText::new(hint).size(12.).color(color));
        });
    }

    fn save_ai(&mut self) {
        let mut ai = self.ai.clone();
        ai.normalize();
        if !valid_endpoint(&ai.endpoint) {
            self.ai_tab = 0;
            self.ai_status = "请填写 HTTPS 或本机服务的接口地址".into();
        } else if !ai.vision_model.is_empty() && ai.profile(true) == Profile::M2 {
            self.ai_tab = 0;
            self.ai_status = "MiniMax M2 系列不支持图片输入，请选择多模态模型".into();
        } else if ai.text_model().is_empty() && !self.api_key.trim().is_empty() {
            self.ai_tab = 0;
            self.ai_status = "请填写文本模型或多模态模型 ID".into();
        } else {
            if self.api_key.contains('\0')
                || ai.prompts.iter().any(|p| p.contains('\0'))
                || ai.model.contains('\0')
                || ai.vision_model.contains('\0')
                || ai.endpoint.contains('\0')
            {
                self.ai_status = "配置包含无效字符".into();
                return;
            }
            if !self.api_key.trim().is_empty() {
                if self
                    .credentials
                    .put(&ai.endpoint, self.api_key.trim())
                    .is_err()
                {
                    self.ai_status = "保存密钥失败，请检查密钥格式和本地目录权限".into();
                    return;
                }
                self.stored_key = true;
                self.api_key.zeroize();
            }
            let Ok(secret) = self.credentials.get(&ai.endpoint) else {
                self.ai_status = "无法读取本地密钥，请重新填写并保存".into();
                return;
            };
            if !self.native.ai_config(&ai, &secret) {
                self.ai_status = "无法应用配置，请检查输入".into();
                return;
            }
            self.api_key.zeroize();
            self.ai_status = "已保存".into();
            self.ai = ai.clone();
            self.configure(Config {
                ai,
                ..self.config.clone()
            });
        }
    }

    fn ai_models(&mut self, ui: &mut Ui) {
        let ai = &mut self.ai;
        let status = &mut self.ai_status;
        let protocol = if ai.messages_api() {
            "Anthropic Messages 接口"
        } else {
            "兼容 Chat Completions 的接口"
        };
        ai_row(ui, "供应商", protocol, |ui| {
            ai_picker(ui, "provider", &ai.provider.clone(), |ui| {
                for (name, url) in [
                    ("OpenAI", "https://api.openai.com/v1"),
                    ("MiniMax", "https://api.minimax.cn/anthropic"),
                    ("DeepSeek", "https://api.deepseek.com"),
                    ("Ollama", "http://localhost:11434/v1"),
                    ("自定义", ""),
                ] {
                    if ui.selectable_label(ai.provider == name, name).clicked()
                        && ai.provider != name
                    {
                        ai.provider = name.into();
                        ai.endpoint = url.into();
                        self.catalog.invalidate();
                        self.stored_key = self.credentials.contains(url);
                        ai.model.clear();
                        ai.vision_model.clear();
                        *ai.generation = Default::default();
                        self.api_key.zeroize();
                        status.clear();
                    }
                }
            });
        });
        ui.separator();
        ai_row(ui, "接口地址", "仅允许 HTTPS 或本机服务", |ui| {
            if ui
                .add_sized(
                    [ui.available_width(), 28.],
                    ai_input(&mut ai.endpoint, "https://…/v1", false),
                )
                .changed()
            {
                self.api_key.zeroize();
                status.clear();
                self.catalog.invalidate();
                self.stored_key = self
                    .credentials
                    .contains(ai.endpoint.trim().trim_end_matches('/'));
                if !ai.messages_api() {
                    ai.provider = "自定义".into();
                }
            }
        });
        ui.separator();
        let minimax = ai.messages_api();
        ai_row(
            ui,
            "文本模型",
            "留空时，文字任务使用多模态模型",
            |ui| {
                if model_input(ui, &mut ai.model, "文本模型 ID", minimax, &mut self.catalog) {
                    status.clear();
                }
            },
        );
        ui.separator();
        ai_row(
            ui,
            "多模态模型",
            "截图与图片任务直接使用此模型",
            |ui| {
                if model_input(
                    ui,
                    &mut ai.vision_model,
                    "支持图片输入的模型 ID",
                    minimax,
                    &mut self.catalog,
                ) {
                    status.clear();
                }
            },
        );
        ui.separator();
        let endpoint = ai.endpoint.trim().trim_end_matches('/');
        let stored = self.stored_key;
        let label = if stored {
            "已在本机加密保存"
        } else {
            "按接口地址在本机加密保存"
        };
        ai_row(ui, "API 密钥", label, |ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            let import = cfg!(target_os = "macos") && !stored && self.api_key.is_empty();
            let width = if cfg!(target_os = "macos") && !stored {
                110.
            } else {
                76.
            };
            let hint = if stored {
                "留空保留原密钥"
            } else {
                "粘贴 API 密钥"
            };
            if ui
                .add_sized(
                    [(ui.available_width() - width - 8.).max(110.), 28.],
                    ai_input(&mut self.api_key, hint, true),
                )
                .changed()
            {
                status.clear();
                self.catalog.invalidate();
            }
            let title = if import {
                "从钥匙串导入"
            } else if !self.api_key.is_empty() {
                "清空输入"
            } else {
                "清除密钥"
            };
            let tip = if import {
                "仅此次读取旧版折页中此地址的密钥。点保存配置后在本机加密存储。"
            } else if !self.api_key.is_empty() {
                "清空尚未保存的输入"
            } else {
                "删除此地址的本地密钥，保留旧版钥匙串记录"
            };
            if ui
                .add_sized(
                    [width, 28.],
                    Button::new(title).fill(theme::card()).stroke(Stroke::new(1., theme::line())),
                )
                .on_hover_text(tip)
                .clicked()
            {
                self.catalog.invalidate();
                if import {
                    if !valid_endpoint(endpoint) {
                        *status = "请先填写有效的接口地址".into();
                    } else {
                        match self.native.import_legacy_key(endpoint) {
                            Ok(key) => {
                                self.api_key.push_str(&key);
                                *status = "已读取旧密钥，点「保存配置」完成导入".into();
                            }
                            Err(message) => *status = message.into(),
                        }
                    }
                } else if !self.api_key.is_empty() {
                    self.api_key.zeroize();
                    status.clear();
                } else if self.credentials.remove(endpoint).is_ok() {
                    if endpoint == self.config.ai.endpoint {
                        self.native.ai_config(&self.config.ai, "");
                    }
                    self.stored_key = false;
                    *status = "已清除本地密钥".into();
                } else {
                    *status = "无法清除本地密钥".into();
                }
            }
        });
        if std::mem::take(&mut self.catalog.refresh) && !self.catalog.pending {
            let list = &mut self.catalog;
            list.ticket += 1;
            list.error = None;
            if !valid_endpoint(endpoint) {
                list.error = Some("请先填写有效的接口地址".into());
                return;
            }
            let key = if self.api_key.trim().is_empty() {
                self.credentials.get(endpoint)
            } else {
                Ok(zeroize::Zeroizing::new(self.api_key.trim().to_owned()))
            };
            if let Ok(key) = key
                && !key.chars().any(char::is_control)
                && self
                    .native
                    .list_models(list.ticket, endpoint, &key, minimax)
            {
                list.pending = true;
            } else {
                list.error = Some("无法读取配置，请检查地址与密钥".into());
            }
            ui.ctx().request_repaint();
        }
    }

    fn ai_parameters(&mut self, ui: &mut Ui) {
        let target = &mut self.image_params;
        ui.horizontal(|ui| {
            ai_picker(
                ui,
                "params-target",
                if *target {
                    "图片任务"
                } else {
                    "文字任务"
                },
                |ui| {
                    ui.selectable_value(target, false, "文字任务");
                    ui.selectable_value(target, true, "图片任务");
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        Button::new("恢复默认")
                            .fill(theme::card())
                            .stroke(Stroke::new(1., theme::line())),
                    )
                    .clicked()
                {
                    self.ai.generation[*target as usize] = Generation::default();
                    self.ai_status.clear();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let model = self.ai.model_for(*target);
                    let label = if model.is_empty() {
                        "尚未选择模型"
                    } else {
                        model
                    };
                    Frame::new()
                        .fill(theme::field())
                        .corner_radius(6)
                        .inner_margin(Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(label).size(12.5).color(theme::muted()),
                                )
                                .truncate(),
                            );
                        });
                });
            });
        });
        let profile = self.ai.profile(*target);
        let g = &mut self.ai.generation[*target as usize];
        let before = *g;
        g.normalize(profile);
        ui.push_id(("generation", *target), |ui| {
            let hint = match profile {
                Profile::M2 => "该系列始终开启思考",
                Profile::M3 => "默认关闭，支持开关",
                Profile::Depth => "始终开启，默认深度为最高",
                Profile::Flash => "默认高，可关闭或调整深度",
                Profile::OtherMessages => "可用档位取决于模型能力",
                Profile::Chat => "仅适用于支持 reasoning_effort 的模型",
            };
            ui.separator();
            form_row(ui, "思考模式", hint, 42., 15., 12., |ui| {
                if profile == Profile::M2 {
                    ui.label("始终开启");
                } else {
                    ai_picker(ui, "thinking", thinking_label(g.thinking), |ui| {
                        for &mode in profile.choices() {
                            ui.selectable_value(&mut g.thinking, mode, thinking_label(mode));
                        }
                    });
                }
            });
            g.normalize(profile);
            ui.separator();
            form_row(
                ui,
                "最大输出",
                "包含思考消耗，0 表示模型默认",
                42.,
                15.,
                12.,
                |ui| {
                    number_setting(
                        ui,
                        &mut g.max_tokens,
                        "Token",
                        0..=999999,
                        &[0, 1024, 2048, 4096, 8192, 16384, 32768],
                    );
                },
            );
            ui.separator();
            form_row(
                ui,
                "请求超时",
                "等待服务响应的时间",
                42.,
                15.,
                12.,
                |ui| {
                    number_setting(
                        ui,
                        &mut g.timeout_secs,
                        "秒",
                        5..=600,
                        &[15, 30, 45, 60, 120, 300, 600],
                    );
                },
            );
            ui.separator();
            form_row(ui, "温度", "Temperature", 42., 15., 12., |ui| {
                sampling_control(
                    ui,
                    &mut g.temperature,
                    profile.temperature_max(g.thinking).map(|max| 0..=max),
                    "1.00 · 模型固定",
                );
            });
            ui.separator();
            form_row(ui, "核采样", "Top P", 42., 15., 12., |ui| {
                let fixed = if profile == Profile::Flash {
                    "1.00 · 模型固定"
                } else {
                    "0.95 · 模型固定"
                };
                sampling_control(
                    ui,
                    &mut g.top_p,
                    profile.top_p_min(g.thinking).map(|min| min..=100),
                    fixed,
                );
            });
        });
        if before != *g {
            self.ai_status.clear();
        }
    }

    fn ai_prompts(&mut self, ui: &mut Ui) {
        ui.add_space(5.);
        ui.horizontal(|ui| {
            ui.label(RichText::new("提示词").size(15.).strong());
            ui.add_space(5.);
            let title = |action: AiAction| match action {
                AiAction::VisionOcr => "图片文字识别",
                AiAction::VisionExtract => "图片信息提取",
                AiAction::Extract => "文本信息提取",
                _ => action.name(),
            };
            ai_picker(ui, "prompt-task", title(self.prompt_action), |ui| {
                for action in AiAction::EDITABLE {
                    ui.selectable_value(&mut self.prompt_action, action, title(action));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let any_custom = AiAction::EDITABLE
                    .into_iter()
                    .any(|a| self.ai.prompt_mut(a).as_str() != a.default_prompt());
                if ui
                    .add_enabled(
                        any_custom,
                        Button::new("全部恢复默认")
                            .fill(theme::card())
                            .stroke(Stroke::new(1., theme::line())),
                    )
                    .on_hover_text("将全部 5 项 AI 任务的提示词恢复为最新默认模板")
                    .clicked()
                {
                    for action in AiAction::EDITABLE {
                        *self.ai.prompt_mut(action) = action.default_prompt().into();
                    }
                    self.ai_status.clear();
                }
                let original = self.prompt_action.default_prompt();
                let prompt = self.ai.prompt_mut(self.prompt_action);
                if ui
                    .add_enabled(
                        prompt != original,
                        Button::new("恢复默认")
                            .fill(theme::card())
                            .stroke(Stroke::new(1., theme::line())),
                    )
                    .on_hover_text("仅将当前选中任务的提示词恢复为默认模板")
                    .clicked()
                {
                    *prompt = original.into();
                    self.ai_status.clear();
                }
            });
        });
        ui.add_space(10.);
        let task = self.prompt_action;
        let prompt = self.ai.prompt_mut(task);
        Frame::new()
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1., theme::line()))
            .corner_radius(7)
            .inner_margin(10)
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("prompt-scroll", task as i32))
                    .max_height(142.)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let output = TextEdit::multiline(prompt)
                            .id_salt(("prompt", task as i32))
                            .font(FontId::proportional(15.))
                            .desired_width(f32::INFINITY)
                            .desired_rows(8)
                            .frame(Frame::NONE)
                            .hint_text("留空使用默认提示词")
                            .show(ui);
                        #[cfg(any(target_os = "macos", windows))]
                        let response = paste_menu(ui, prompt, output, true);
                        #[cfg(not(any(target_os = "macos", windows)))]
                        let response = output.response.response;
                        if response.changed() {
                            self.ai_status.clear();
                        }
                    });
            });
        ui.add_space(9.);
        ui.label(
            RichText::new("当前图片或文字会自动附上。提示词只用于对应的 AI 任务，留空恢复默认。")
                .size(12.5)
                .color(theme::muted()),
        );
        {
            ui.add_space(10.);
            ui.separator();
            let mut ocr_first = self.config.experimental_ocr_before_ai;
            #[cfg(windows)]
            let engine_hint = if self.config.experimental_oneocr
                && matches!(
                    crate::win::oneocr::status(),
                    crate::win::oneocr::OneOcrStatus::Ready(_)
                ) {
                "图片翻译、提取、总结时先用本机 OneOCR 取字再调用文本模型（提速省 Token，无文字时自动回退读图）。"
            } else {
                "图片翻译、提取、总结时先用本机 OCR 取字再调用文本模型（建议在「截图」页开启 OneOCR，无文字时自动回退读图）。"
            };
            #[cfg(target_os = "macos")]
            let engine_hint = "图片提取、总结、识别时先用本机 Vision OCR 取字再调用文本模型（提速省 Token，无文字时自动回退读图）。";
            #[cfg(not(any(windows, target_os = "macos")))]
            let engine_hint = "图片翻译、提取、总结时先用本机 OCR 取字再调用文本模型。";
            form_row(
                ui,
                "实验性 · 图片先本地 OCR 再调 AI",
                engine_hint,
                46.,
                14.5,
                12.,
                |ui| {
                    toggle(ui, &mut ocr_first, "图片先本地 OCR 再调 AI");
                },
            );
            if ocr_first != self.config.experimental_ocr_before_ai {
                self.configure(Config {
                    experimental_ocr_before_ai: ocr_first,
                    ..self.config.clone()
                });
            }
        }
    }
}
fn ai_input(value: &mut String, hint: &'static str, secret: bool) -> impl egui::Widget {
    move |ui: &mut Ui| {
        let output = TextEdit::singleline(value)
            .hint_text(hint)
            .password(secret)
            .font(FontId::proportional(14.))
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(7, 5))
                    .corner_radius(7)
                    .fill(theme::card())
                    .stroke(Stroke::new(1., theme::line())),
            )
            .show(ui);
        #[cfg(any(target_os = "macos", windows))]
        return paste_menu(ui, value, output, false);
        #[cfg(not(any(target_os = "macos", windows)))]
        output.response.response
    }
}

// Immediate preference viewports don't process eframe's RequestPaste command.
#[cfg(any(target_os = "macos", windows))]
fn paste_menu(
    ui: &Ui,
    value: &mut String,
    output: egui::text_edit::TextEditOutput,
    multiline: bool,
) -> egui::Response {
    use egui::{
        TextBuffer,
        text::{CCursor, CCursorRange},
    };
    let mut response = output.response.response;
    let mut paste = false;
    response.context_menu(|ui| {
        if ui
            .add(Button::new("粘贴").shortcut_text(if cfg!(windows) { "Ctrl+V" } else { "⌘V" }))
            .clicked()
        {
            paste = true;
            ui.close();
        }
    });
    if paste {
        response.request_focus();
        if let Some(text) = Clipboard::paste_text() {
            let mut state = output.state;
            let mut cursor = match state.cursor.range(&output.galley) {
                Some(range) => value.delete_selected(&range),
                None => CCursor::new(value.chars().count()),
            };
            let text = text.replace("\r\n", "\n");
            let line = if multiline {
                text
            } else {
                text.replace(['\r', '\n'], " ")
            };
            value.insert_text_at(&mut cursor, &line, usize::MAX);
            state.cursor.set_char_range(Some(CCursorRange::one(cursor)));
            state.store(ui.ctx(), response.id);
            response.mark_changed();
        }
    }
    response
}
fn valid_endpoint(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| {
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && (url.scheme() == "https"
                || url.scheme() == "http"
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_keeps_last_good_list_and_ignores_other_providers() {
        let mut models = ModelChoices::default();
        models.complete(0, Ok(vec!["b".into(), "a".into(), "b".into()]));
        assert_eq!(models.ids, ["a", "b"]);
        models.complete(0, Err("offline".into()));
        assert_eq!(models.ids, ["a", "b"]);
        models.invalidate();
        models.complete(0, Ok(vec!["old".into()]));
        assert!(models.ids.is_empty() && models.error.is_none());
        models.complete(models.ticket, Ok(vec!["new".into()]));
        assert_eq!(models.ids, ["new"]);
    }

    #[test]
    fn picker_fetches_only_when_open_and_selects_filtered_id() {
        use egui::{Event, Modifiers, PointerButton, RawInput};
        let ctx = Context::default();
        let mut value = String::from("old");
        let mut list = ModelChoices::default();
        let mut step = |events: Vec<Event>, list: &mut ModelChoices| {
            let mut frame = ctx.run_ui(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 440.))),
                    ..Default::default()
                },
                |ui| {
                    ui.add_space(310.);
                    model_input(ui, &mut value, "model", false, list);
                },
            );
            frame.textures_delta.clear();
        };
        step(vec![], &mut list);
        assert!(!list.refresh);
        let pos = pos2(302., 324.);
        for pressed in [true, false] {
            step(
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                &mut list,
            );
        }
        assert!(std::mem::take(&mut list.refresh));
        list.complete(0, Ok(vec!["old".into(), "new-A".into(), "new-B".into()]));
        step(vec![], &mut list);
        step(vec![Event::Text("new-b".into())], &mut list);
        assert_eq!(list.filter, "new-b");
        step(
            vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            &mut list,
        );
        assert_eq!(value, "new-B");
        assert!(!list.refresh);
    }

    #[test]
    fn ai_fields_replace_selection_on_paste_and_mask_the_key() {
        use egui::{Event, Modifiers, OutputCommand, RawInput};
        for (hint, text, secret) in [
            ("接口地址", "https://example.org/v1", false),
            ("模型 ID", "模型-test", false),
            ("API 密钥", "dummy-test-value", true),
        ] {
            let ctx = Context::default();
            let mut value = String::from("旧值");
            let mut step = |events| {
                let mut frame = ctx.run_ui(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.add_sized([270., 28.], ai_input(&mut value, hint, secret))
                            .request_focus();
                    },
                );
                frame.textures_delta.clear();
                frame
            };
            let select_all = Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            };
            step(vec![]);
            step(vec![select_all.clone(), Event::Paste(text.into())]);
            let frame = step(vec![select_all, Event::Copy]);
            assert_eq!(value, text);
            let copied = frame
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, OutputCommand::CopyText(_)));
            assert_eq!(copied, !secret);
            assert_eq!(
                frame.shapes.iter().any(
                    |shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == text)
                ),
                !secret
            );
        }
    }

    #[test]
    fn ai_endpoints_allow_tls_and_loopback_only() {
        for url in [
            "https://example.org/v1",
            "http://127.0.0.1:11434/v1",
            "http://localhost:1234/v1",
        ] {
            assert!(valid_endpoint(url));
        }
        for url in [
            "http://example.org",
            "file:///tmp",
            "https://user:secret@example.org",
            "https://example.org?key=test",
        ] {
            assert!(!valid_endpoint(url));
        }
    }
    #[test]
    fn stepper_changes_value_once_and_does_not_commit_partial_input() {
        use egui::{Event, Modifiers, PointerButton, RawInput};
        let ctx = Context::default();
        let mut number = 100;
        let mut step = |events: Vec<Event>| {
            let mut frame = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 90.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    number_setting(ui, &mut number, "条", 1..=500, &[50, 100, 500]);
                },
            );
            frame.textures_delta.clear();
            number
        };
        let click = |x, down| {
            let pos = pos2(x, 15.);
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: down,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        step(vec![]);
        step(click(130., true));
        assert_eq!(step(click(130., false)), 101);
        step(click(15., true));
        assert_eq!(step(click(15., false)), 100);
        step(click(61., true));
        step(click(61., false));
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        assert_eq!(
            step(vec![
                key(Key::A, Modifiers::COMMAND),
                Event::Text("4".into())
            ]),
            100
        );
        assert_eq!(step(vec![Event::Text("2".into())]), 100);
        assert_eq!(step(vec![key(Key::Enter, Modifiers::NONE)]), 42);
    }

    #[test]
    fn card_renders_tag_pills_and_commits_multiline_note_on_enter() {
        use egui::{Event, Modifiers, RawInput};
        let ctx = Context::default();
        let entry = Entry {
            id: 7,
            copied_at: 1_700_000_000_000,
            kind: Kind::Text,
            title: "10.24.108.42".into(),
            preview: "10.24.108.42".into(),
            note: "#预发 #MySQL 跳板机".into(),
            source: None,
            source_inferred: false,
            metric: "12 字符".into(),
            favorite: false,
            has_thumbnail: false,
        };
        let ai = AiConfig::default();

        // 1. Read-only card renders both `#tag` pills and original content cleanly.
        let mut focus = false;
        let mut frame = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 260.))),
                ..Default::default()
            },
            |ui| {
                card(ui, &entry, true, None, None, 0, &ai, None, &mut focus, false, None);
            },
        );
        frame.textures_delta.clear();
        let texts: Vec<String> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t == "预发"));
        assert!(texts.iter().any(|t| t == "MySQL"));
        assert!(texts.iter().any(|t| t == "10.24.108.42"));

        // 2. Inline note editor commits on plain Enter (without inserting trailing newline).
        let mut draft = "#预发 测试号".to_owned();
        let mut focus_edit = true;
        let mut run_editor = |events: Vec<Event>| -> (bool, bool) {
            let mut committed = false;
            let mut cancelled = false;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 260.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let resp = card(
                        ui,
                        &entry,
                        true,
                        None,
                        None,
                        0,
                        &ai,
                        Some(&mut draft),
                        &mut focus_edit,
                        false,
                        None,
                    );
                    committed = resp.commit_note;
                    cancelled = resp.cancel_note;
                },
            );
            out.textures_delta.clear();
            (committed, cancelled)
        };
        assert_eq!(run_editor(vec![]), (false, false));
        let (committed, cancelled) = run_editor(vec![
            Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::Text("\n".into()),
        ]);
        assert!(committed && !cancelled);
        assert_eq!(draft, "#预发 测试号");
    }
}
