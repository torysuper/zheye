//! Windows floating overlays & pins manager rendered via egui immediate viewports.
//! Achieves UI and interaction parity with macOS pin.m, canvas.m, scroll.m, assistant.m.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Align2, Area, Button, Color32, ColorImage, Context, CursorIcon, FontId, Frame,
    Id, Key, Layout, Margin, Order, Pos2, Rect, RichText, ScrollArea, Sense, Slider, Stroke,
    StrokeKind, TextEdit, TextureHandle, TextureOptions, Ui, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId, WindowLevel, pos2, vec2,
};
use image::RgbaImage;
use zeroize::Zeroizing;

use super::{
    MonitorDesc, WindowCandidate,
    ai::{self, AiInput, AiJobSpec, AiOutcome, AiPhase, AiSettings, AiSource, CancelToken, PhaseTracker},
    canvas::{Canvas, CanvasMode, Tool, encode_png},
    ocr::{self, OcrOverlay},
};
use crate::{
    icons,
    model::{AiAction, AiConfig, PNG, Snapshot, TEXT, decode_image},
    native_ui::Event,
    scroll::Document as ScrollDocument,
    theme,
};

struct CaptureSession {
    epoch: u64,
    monitor: MonitorDesc,
    canvas: Canvas,
    windows: Vec<WindowCandidate>,
    recommending: bool,
    suggested: Option<Rect>,
    down_pos: Option<Pos2>,
    hidden_bar: bool,
    ai_menu_open: bool,
    initialized: bool,
}

enum PinKind {
    Image {
        canvas: Canvas,
        pulse_started: Option<Instant>,
        hidden_bar: bool,
        ai_menu_open: bool,
    },
    Long {
        canvas: Canvas,
        hidden_bar: bool,
        ai_menu_open: bool,
    },
    Note {
        text: String,
        original: Option<String>,
        generated: bool,
        editing: bool,
        hidden_bar: bool,
        ai_menu_open: bool,
    },
    File {
        path: PathBuf,
        icon: Option<ColorImage>,
        texture: Option<TextureHandle>,
    },
}

struct PinWindow {
    id: u64,
    /// Logical outer position and inner size.
    rect: Rect,
    kind: PinKind,
    capture_owner: bool,
    last_active: Instant,
    bar_focused: bool,
    resize_edge: u8,
    drag_start_rect: Rect,
    drag_start_ptr: Pos2,
    needs_sync_pos: bool,
}

struct ScrollShared {
    doc: ScrollDocument,
    paused: bool,
    status: String,
    thumb: Option<ColorImage>,
    thumb_version: u64,
    ready: bool,
}

struct ScrollSession {
    epoch: u64,
    monitor: MonitorDesc,
    /// Selection rect in logical screen coordinates.
    anchor_logical: Rect,
    /// Preview panel logical rect.
    preview_rect: Rect,
    stop_flag: Arc<AtomicBool>,
    shared: Arc<Mutex<ScrollShared>>,
    thumb_tex: Option<(u64, TextureHandle)>,
    outline_excluded: bool,
}

struct ActiveAiJob {
    id: u64,
    stage: String,
    started: Instant,
    cancel: Arc<CancelToken>,
    phase: Arc<PhaseTracker>,
}

struct AiErrorHud {
    message: String,
    spec: AiJobSpec,
    expires: Instant,
}

#[derive(Clone, Copy)]
enum OcrTarget {
    Capture { revision: u64 },
    Pin { pin_id: u64, revision: u64 },
}

struct OcrOutcome {
    target: OcrTarget,
    result: Result<OcrOverlay, String>,
}

#[derive(Clone, Copy)]
enum ToolbarCmd {
    Tool(Tool),
    Undo,
    Redo,
    Scroll,
    ToggleOcr,
    OcrCopySelected,
    OcrCopyAll,
    OcrToNote,
    OcrSelectAll,
    OcrExit,
    ToggleAi,
    AiAction(AiAction),
    Close,
    Pin,
    Save,
    Copy,
    SaveNote,
    CompareTranslation,
    TranslationToNote,
    ToggleNoteEdit,
}

pub struct Workspace {
    events: Sender<Event>,
    ctx: Context,
    ai_settings: AiSettings,
    record_capture_history: bool,
    experimental_oneocr: bool,
    capture: Option<CaptureSession>,
    scroll: Option<ScrollSession>,
    pins: Vec<PinWindow>,
    pins_hidden: bool,
    ai_tx: Sender<AiOutcome>,
    ai_rx: Receiver<AiOutcome>,
    ocr_tx: Sender<OcrOutcome>,
    ocr_rx: Receiver<OcrOutcome>,
    active_ai: Option<ActiveAiJob>,
    ai_error: Option<AiErrorHud>,
    toast: Option<(Option<Color32>, String, Instant)>,
    next_id: u64,
}

impl Workspace {
    pub fn new(ctx: Context, events: Sender<Event>) -> Self {
        let (ai_tx, ai_rx) = mpsc::channel();
        let (ocr_tx, ocr_rx) = mpsc::channel();
        Self {
            events,
            ctx,
            ai_settings: AiSettings::default(),
            record_capture_history: false,
            experimental_oneocr: false,
            capture: None,
            scroll: None,
            pins: Vec::new(),
            pins_hidden: false,
            ai_tx,
            ai_rx,
            ocr_tx,
            ocr_rx,
            active_ai: None,
            ai_error: None,
            toast: None,
            next_id: 1,
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn has_overlays(&self) -> bool {
        self.capture.is_some()
            || self.scroll.is_some()
            || (!self.pins_hidden && !self.pins.is_empty())
            || self.active_ai.is_some()
            || self.ai_error.is_some()
            || self.toast.is_some()
    }

    fn show_toast(&mut self, color: Option<Color32>, msg: String) {
        self.toast = Some((color, msg, Instant::now() + Duration::from_millis(1600)));
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn start_local_ocr(&self, target: OcrTarget, img: RgbaImage) {
        let tx = self.ocr_tx.clone();
        let ctx = self.ctx.clone();
        let prefer_oneocr = self.experimental_oneocr;
        std::thread::spawn(move || {
            let result =
                ocr::recognize_rgba_with_mode(&img, prefer_oneocr).map_err(|e| e.to_string());
            let _ = tx.send(OcrOutcome { target, result });
            ctx.request_repaint_of(ViewportId::ROOT);
        });
    }

    pub fn set_history(&mut self, record: bool) {
        self.record_capture_history = record;
    }

    pub fn set_experimental_oneocr(&mut self, enabled: bool) {
        if self.experimental_oneocr != enabled {
            self.experimental_oneocr = enabled;
            self.ai_settings.prefer_oneocr = enabled;
            if let Some(cap) = &mut self.capture {
                cap.canvas.ocr = None;
            }
            for pin in &mut self.pins {
                if let PinKind::Image { canvas, .. } | PinKind::Long { canvas, .. } = &mut pin.kind
                {
                    canvas.ocr = None;
                }
            }
        }
    }

    pub fn set_experimental_ocr_before_ai(&mut self, enabled: bool) {
        self.ai_settings.ocr_before_ai = enabled;
    }

    pub fn set_ai_config(&mut self, config: &AiConfig, key: &str) {
        self.ai_settings = AiSettings {
            config: config.clone(),
            key: Zeroizing::new(key.to_owned()),
            ocr_before_ai: self.ai_settings.ocr_before_ai,
            prefer_oneocr: self.experimental_oneocr,
        };
    }

    pub fn list_models(&self, ticket: u64, endpoint: &str, key: &str, messages: bool) -> bool {
        ai::list_models_async(
            ticket,
            endpoint.to_owned(),
            Zeroizing::new(key.to_owned()),
            messages,
            self.events.clone(),
            self.ctx.clone(),
        );
        true
    }

    pub fn start_capture(&mut self, monitor_id: u32) -> bool {
        self.stop_scroll();
        self.capture = None;
        let captured = match super::capture_monitor(monitor_id) {
            Ok(c) => c,
            Err(err) => {
                let _ = self.events.send(Event::Failure(format!("截图失败：{err}")));
                return false;
            }
        };
        let (windows, front_pid) = super::visible_windows_on_monitor(captured.monitor);
        let initial_suggested = windows
            .iter()
            .find(|w| w.pid == front_pid)
            .or_else(|| windows.first())
            .map(|w| w.rect);

        let epoch = self.alloc_id();
        let canvas = Canvas::new(
            captured.image,
            CanvasMode::Screen,
            format!("zheye-capture-{epoch}"),
        );
        self.capture = Some(CaptureSession {
            epoch,
            monitor: captured.monitor,
            canvas,
            windows,
            recommending: true,
            suggested: initial_suggested,
            down_pos: None,
            hidden_bar: false,
            ai_menu_open: false,
            initialized: false,
        });
        self.ctx.request_repaint_of(ViewportId::ROOT);
        true
    }

    pub fn toggle_pins_visible(&mut self) {
        let any_visible = !self.pins_hidden && !self.pins.is_empty();
        self.pins_hidden = any_visible;
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub fn pin_snapshot(&mut self, snapshot: &Snapshot) -> Option<u64> {
        let monitor = super::monitor_at_cursor()?;
        let work = monitor.logical_work_rect();
        if let Some(Some(path)) = snapshot.paths().next() {
            let id = self.alloc_id();
            let rect = self.place_avoiding(work, vec2(76.0, 76.0), false);
            let icon = super::file_icon(&path);
            self.pins_hidden = false;
            self.pins.push(PinWindow {
                id,
                rect,
                kind: PinKind::File {
                    path,
                    icon,
                    texture: None,
                },
                capture_owner: false,
                last_active: Instant::now(),
                bar_focused: false,
                resize_edge: 0,
                drag_start_rect: rect,
                drag_start_ptr: Pos2::ZERO,
                needs_sync_pos: true,
            });
            self.ctx.request_repaint_of(ViewportId::ROOT);
            return Some(id);
        }
        if let Some(image_part) = snapshot.image_format() {
            let rgba = decode_image(&image_part.data).ok()?.into_rgba8();
            let id = self.open_image_pin(rgba, monitor, None, false, false);
            return Some(id);
        }
        let text = snapshot.plain_text();
        if text.is_empty() {
            return None;
        }
        let id = self.open_note(text, false, false);
        Some(id)
    }

    fn open_image_pin(
        &mut self,
        rgba: RgbaImage,
        monitor: MonitorDesc,
        exact_rect: Option<Rect>,
        long_editor: bool,
        pulse: bool,
    ) -> u64 {
        let id = self.alloc_id();
        let work = monitor.logical_work_rect();
        let px_w = rgba.width().max(1) as f32;
        let px_h = rgba.height().max(1) as f32;
        let dpi_scale = 1.0 / monitor.scale();

        let rect = if let Some(exact) = exact_rect {
            exact
        } else if long_editor {
            let w = (work.width() * 0.75).min((px_w * dpi_scale).max(560.0));
            let h = work.height() * 0.72;
            Rect::from_center_size(work.center(), vec2(w, h))
        } else {
            let scale = dpi_scale
                .min(work.width() * 0.29 / px_w)
                .min(work.height() * 0.36 / px_h);
            let size = vec2((px_w * scale).round().max(32.0), (px_h * scale).round().max(32.0));
            self.place_avoiding(work, size, false)
        };

        let mode = if long_editor {
            CanvasMode::Long
        } else {
            CanvasMode::Image
        };
        let canvas = Canvas::new(rgba, mode, format!("zheye-pin-{id}"));
        let kind = if long_editor {
            PinKind::Long {
                canvas,
                hidden_bar: false,
                ai_menu_open: false,
            }
        } else {
            PinKind::Image {
                canvas,
                pulse_started: pulse.then(Instant::now),
                hidden_bar: false,
                ai_menu_open: false,
            }
        };

        self.pins_hidden = false;
        self.pins.push(PinWindow {
            id,
            rect,
            kind,
            capture_owner: false,
            last_active: Instant::now() + Duration::from_secs(2),
            bar_focused: false,
            resize_edge: 0,
            drag_start_rect: rect,
            drag_start_ptr: Pos2::ZERO,
            needs_sync_pos: true,
        });
        self.ctx.request_repaint_of(ViewportId::ROOT);
        id
    }

    fn open_note(&mut self, text: String, generated: bool, during_capture: bool) -> u64 {
        let id = self.alloc_id();
        let work = self
            .capture
            .as_ref()
            .map(|c| c.monitor.logical_work_rect())
            .or_else(|| super::monitor_at_cursor().map(|m| m.logical_work_rect()))
            .unwrap_or_else(|| Rect::from_min_size(pos2(100.0, 100.0), vec2(1280.0, 720.0)));
        let size = if generated {
            vec2(380.0, 260.0)
        } else {
            vec2(326.0, 216.0)
        };
        let rect = self.place_avoiding(work, size, during_capture);
        self.pins_hidden = false;
        self.pins.push(PinWindow {
            id,
            rect,
            kind: PinKind::Note {
                original: (!generated).then(|| text.clone()),
                text,
                generated,
                editing: !generated,
                hidden_bar: false,
                ai_menu_open: false,
            },
            capture_owner: during_capture,
            last_active: Instant::now() + Duration::from_secs(2),
            bar_focused: false,
            resize_edge: 0,
            drag_start_rect: rect,
            drag_start_ptr: Pos2::ZERO,
            needs_sync_pos: true,
        });
        self.ctx.request_repaint_of(ViewportId::ROOT);
        id
    }

    /// Mirrors `placementAvoiding` in src/pin.m (top-right first, avoiding existing pins & capture).
    fn place_avoiding(&self, work: Rect, size: Vec2, avoid_capture: bool) -> Rect {
        let work = work.shrink(14.0);
        let mut xs = vec![work.right() - size.x];
        let mut ys = vec![work.top()];
        let mut occupied = Vec::new();
        if avoid_capture && let Some(cap) = &self.capture {
            let s = cap.monitor.scale();
            if cap.canvas.has_selection() {
                let sel = Rect::from_min_size(
                    pos2(
                        (cap.monitor.phys_x as f32 + cap.canvas.selection.min.x) / s,
                        (cap.monitor.phys_y as f32 + cap.canvas.selection.min.y) / s,
                    ),
                    cap.canvas.selection.size() / s,
                );
                occupied.push(sel);
            }
            xs.push(work.left());
            ys.push(work.bottom() - size.y);
        }
        if !self.pins_hidden {
            for pin in &self.pins {
                occupied.push(pin.rect);
            }
        }
        for r in &occupied {
            xs.push(r.left() - size.x - 10.0);
            ys.push(r.bottom() + 10.0);
        }
        xs.sort_by(|a, b| b.total_cmp(a));
        ys.sort_by(|a, b| a.total_cmp(b));

        let mut best = Rect::from_min_size(pos2(work.right() - size.x, work.top()), size);
        let mut least = f32::MAX;
        for &y in &ys {
            for &x in &xs {
                let cand = Rect::from_min_size(pos2(x, y), size);
                if !work.contains_rect(cand) {
                    continue;
                }
                let mut cost = 0.0f32;
                for r in &occupied {
                    let inter = cand.intersect(r.expand(6.0));
                    if inter.is_positive() {
                        cost += inter.width() * inter.height();
                    }
                }
                if cost == 0.0 {
                    return cand;
                }
                if cost < least {
                    least = cost;
                    best = cand;
                }
            }
        }
        if avoid_capture {
            return best;
        }
        let d = 18.0 * (1 + (self.pins.len() % 6)) as f32;
        let x = (best.min.x - d).max(work.left());
        let y = (best.min.y + d).min((work.bottom() - size.y).max(work.top()));
        Rect::from_min_size(pos2(x, y), size)
    }

    pub fn assistant_from_clipboard(&mut self, snapshot: &Snapshot, action: AiAction) {
        let input = if let Some(img) = snapshot.image_format() {
            AiInput::ImageBytes(img.data.clone())
        } else {
            AiInput::Text(snapshot.plain_text())
        };
        self.start_ai_job(action, AiSource::Clipboard, input, false);
    }

    fn start_ai_job(
        &mut self,
        action: AiAction,
        source: AiSource,
        input: AiInput,
        has_capture_owner: bool,
    ) {
        if let Some(prev) = self.active_ai.take() {
            prev.cancel.cancel();
        }
        self.ai_error = None;
        let id = self.alloc_id();
        let spec = AiJobSpec {
            id,
            action,
            source,
            input,
            has_capture_owner,
        };
        let cancel = CancelToken::new();
        let phase = PhaseTracker::new();
        self.active_ai = Some(ActiveAiJob {
            id,
            stage: ai::stage_label(action).into(),
            started: Instant::now(),
            cancel: Arc::clone(&cancel),
            phase: Arc::clone(&phase),
        });
        ai::spawn_ai_job(
            self.ai_settings.clone(),
            spec,
            cancel,
            phase,
            self.events.clone(),
            self.ai_tx.clone(),
            self.ctx.clone(),
        );
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn start_scroll(&mut self, monitor: MonitorDesc, sel_px: Rect) {
        self.stop_scroll();
        let phys_x = monitor.phys_x + sel_px.min.x.round() as i32;
        let phys_y = monitor.phys_y + sel_px.min.y.round() as i32;
        let phys_w = sel_px.width().round() as i32;
        let phys_h = sel_px.height().round() as i32;
        if phys_w < 32 || phys_h < 64 {
            return;
        }

        let s = monitor.scale();
        let anchor_logical = Rect::from_min_size(
            pos2(phys_x as f32 / s, phys_y as f32 / s),
            vec2(phys_w as f32 / s, phys_h as f32 / s),
        );
        let work = monitor.logical_work_rect();
        let mut px = anchor_logical.right() + 10.0;
        if px + 226.0 > work.right() {
            px = anchor_logical.left() - 236.0;
        }
        if px < work.left() {
            px = work.right() - 232.0;
        }
        let ph = (anchor_logical.height() + 90.0)
            .clamp(260.0, 540.0)
            .min((work.height() - 32.0).max(220.0));
        let py = anchor_logical
            .top()
            .clamp(work.top() + 6.0, (work.bottom() - ph - 6.0).max(work.top() + 6.0));
        let preview_rect = Rect::from_min_size(pos2(px, py), vec2(226.0, ph));

        let stop_flag = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(ScrollShared {
            doc: ScrollDocument::default(),
            paused: false,
            status: "在选区内滚动以延长截图".into(),
            thumb: None,
            thumb_version: 0,
            ready: false,
        }));

        let stop_bg = Arc::clone(&stop_flag);
        let shared_bg = Arc::clone(&shared);
        let ctx_bg = self.ctx.clone();
        std::thread::spawn(move || {
            // Wait briefly for the dismissed screenshot overlay to disappear from the compositor.
            std::thread::sleep(Duration::from_millis(90));
            // Drain any stale Escape bit before entering the loop.
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE as i32,
                );
            }
            while !stop_bg.load(Ordering::Relaxed) {
                let esc = unsafe {
                    (windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                        windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE as i32,
                    ) & 1)
                        != 0
                };
                if esc {
                    stop_bg.store(true, Ordering::Relaxed);
                    ctx_bg.request_repaint_of(ViewportId::ROOT);
                    break;
                }

                let is_paused = shared_bg.lock().map(|g| g.paused).unwrap_or(true);
                if !is_paused
                    && let Ok(bgra) = super::capture_region_bgra(phys_x, phys_y, phys_w, phys_h)
                    && let Ok(mut g) = shared_bg.lock()
                {
                    let rc = g.doc.push(bgra, phys_w as usize, phys_h as usize);
                    if rc < 0 {
                        g.status = match rc {
                            -1 => "请往回滚动一点，重新对齐".into(),
                            -2 => {
                                g.paused = true;
                                "达到上限，请输出或缩小选区".into()
                            }
                            _ => {
                                g.paused = true;
                                "画面尺寸变化，请重新框选".into()
                            }
                        };
                        ctx_bg.request_repaint_of(ViewportId::ROOT);
                    } else if rc > 0 {
                        let (tw, th, total) = g.doc.render(440);
                        let bgra_thumb = g.doc.rendered_bgra();
                        let mut rgba = Vec::with_capacity(bgra_thumb.len());
                        for px in bgra_thumb.chunks_exact(4) {
                            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                        }
                        g.thumb = Some(ColorImage::from_rgba_unmultiplied([tw, th], &rgba));
                        g.thumb_version = g.thumb_version.wrapping_add(1);
                        g.status = format!("{phys_w} × {total}  ·  回滚可缩短");
                        g.ready = true;
                        ctx_bg.request_repaint_of(ViewportId::ROOT);
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });

        let epoch = self.alloc_id();
        self.scroll = Some(ScrollSession {
            epoch,
            monitor,
            anchor_logical,
            preview_rect,
            stop_flag,
            shared,
            thumb_tex: None,
            outline_excluded: false,
        });
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn stop_scroll(&mut self) {
        if let Some(s) = self.scroll.take() {
            s.stop_flag.store(true, Ordering::Relaxed);
        }
    }

    fn process_ai_outcomes(&mut self) {
        while let Ok(outcome) = self.ai_rx.try_recv() {
            match outcome {
                AiOutcome::Done {
                    job_id,
                    text,
                    ..
                } => {
                    if self.active_ai.as_ref().is_some_and(|a| a.id == job_id) {
                        self.active_ai = None;
                    }
                    let during_capture = self.capture.is_some();
                    self.open_note(text, true, during_capture);
                }
                AiOutcome::Failed {
                    job_id,
                    error,
                    needs_config,
                    spec,
                } => {
                    if self.active_ai.as_ref().is_some_and(|a| a.id == job_id) {
                        self.active_ai = None;
                    }
                    if needs_config && !spec.has_capture_owner {
                        let _ = self.events.send(Event::Settings);
                    } else if self.capture.is_some() || spec.has_capture_owner {
                        self.ai_error = Some(AiErrorHud {
                            message: error,
                            spec,
                            expires: Instant::now() + Duration::from_secs(8),
                        });
                    } else {
                        self.ai_error = Some(AiErrorHud {
                            message: error,
                            spec,
                            expires: Instant::now() + Duration::from_secs(8),
                        });
                    }
                }
            }
        }
    }

    fn process_ocr_outcomes(&mut self) {
        while let Ok(msg) = self.ocr_rx.try_recv() {
            match msg.target {
                OcrTarget::Capture { revision } => {
                    if let Some(cap) = &mut self.capture
                        && cap.canvas.revision == revision
                    {
                        cap.canvas.ocr_busy = false;
                        match msg.result {
                            Ok(overlay) => {
                                cap.canvas.ocr = Some(overlay);
                                cap.canvas.ocr_error = None;
                            }
                            Err(err) => {
                                cap.canvas.ocr = None;
                                cap.canvas.ocr_error = Some(err);
                            }
                        }
                    }
                }
                OcrTarget::Pin { pin_id, revision } => {
                    if let Some(pin) = self.pins.iter_mut().find(|p| p.id == pin_id)
                        && let PinKind::Image { canvas, .. } | PinKind::Long { canvas, .. } =
                            &mut pin.kind
                        && canvas.revision == revision
                    {
                        canvas.ocr_busy = false;
                        match msg.result {
                            Ok(overlay) => {
                                canvas.ocr = Some(overlay);
                                canvas.ocr_error = None;
                            }
                            Err(err) => {
                                canvas.ocr = None;
                                canvas.ocr_error = Some(err);
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn render(&mut self, ctx: &Context) {
        self.process_ai_outcomes();
        self.process_ocr_outcomes();

        // Expire transient toasts
        let now = Instant::now();
        if self.ai_error.as_ref().is_some_and(|e| e.expires <= now) {
            self.ai_error = None;
        }
        if self.toast.as_ref().is_some_and(|t| t.2 <= now) {
            self.toast = None;
        }

        self.render_capture(ctx);
        self.render_scroll(ctx);
        self.render_pins(ctx);
        self.render_huds(ctx);
    }

    fn render_capture(&mut self, ctx: &Context) {
        let Some(mut cap) = self.capture.take() else {
            return;
        };
        let mut keep = true;
        let mut pending_pin: Option<(RgbaImage, Rect, Canvas)> = None;
        let mut pending_scroll: Option<(MonitorDesc, Rect)> = None;
        let mut pending_ai: Option<(AiAction, RgbaImage, u64, u32, u32)> = None;
        let mut pending_ocr: Option<(u64, RgbaImage)> = None;
        let mut pending_note: Option<String> = None;
        let mut pending_toast: Option<(Option<Color32>, String)> = None;

        let vp_id = ViewportId::from_hash_of(("zheye-capture", cap.epoch));
        let mon_rect = cap.monitor.logical_rect();
        let builder = ViewportBuilder::default()
            .with_title("折页截图")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_position(mon_rect.min)
            .with_inner_size(mon_rect.size());

        ctx.show_viewport_immediate(vp_id, builder, |ui, _| {
            let vctx = ui.ctx().clone();
            if !cap.initialized {
                cap.initialized = true;
                vctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
                vctx.send_viewport_cmd(ViewportCommand::OuterPosition(mon_rect.min));
                vctx.send_viewport_cmd(ViewportCommand::InnerSize(mon_rect.size()));
                vctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            if vctx.input(|i| i.viewport().close_requested()) {
                keep = false;
                return;
            }

            let view_rect = ui.max_rect();
            let img_size = cap.canvas.image_size();
            let scale = (view_rect.width() / img_size.x.max(1.0)).max(0.001);
            let img_to_screen = |p: Pos2| view_rect.min + p.to_vec2() * scale;
            let screen_to_img = |p: Pos2| -> Pos2 {
                let rel = (p - view_rect.min) / scale;
                pos2(rel.x.clamp(0.0, img_size.x), rel.y.clamp(0.0, img_size.y))
            };

            let editing = cap.canvas.is_editing_text();
            if !editing {
                if vctx.input(|i| i.key_pressed(Key::Escape)) {
                    if cap.canvas.ocr_active {
                        cap.canvas.exit_ocr();
                    } else {
                        keep = false;
                        return;
                    }
                }
                if vctx.input(|i| i.key_pressed(Key::Tab)) {
                    cap.hidden_bar = !cap.hidden_bar;
                }
                // Eyedropper C (disabled while OCR overlay is active so text interaction stays clean)
                if !cap.canvas.ocr_active
                    && vctx.input(|i| !i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(Key::C))
                    && let Some(sp) = vctx.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()))
                    && let Some(c) = cap.canvas.sample_pixel(screen_to_img(sp))
                {
                    let hex = format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
                    let _ = clipboard_win::set_clipboard_string(&hex);
                    pending_toast = Some((Some(c), format!("已复制 {hex}")));
                }
            }

            if cap.recommending {
                // Render frozen image + window recommendation cutout
                let tex = cap.canvas.ensure_texture(&vctx);
                let painter = ui.painter_at(view_rect);
                painter.image(
                    tex.id(),
                    view_rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                vctx.set_cursor_icon(CursorIcon::Crosshair);

                let hover = vctx.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()));
                let primary_pressed = vctx.input(|i| i.pointer.primary_pressed());
                let primary_down = vctx.input(|i| i.pointer.primary_down());
                let primary_released = vctx.input(|i| i.pointer.primary_released());

                if cap.down_pos.is_none()
                    && let Some(sp) = hover
                {
                    let ip = screen_to_img(sp);
                    cap.suggested = cap
                        .windows
                        .iter()
                        .find(|w| w.rect.contains(ip))
                        .map(|w| w.rect);
                }

                if primary_pressed && let Some(sp) = hover {
                    cap.down_pos = Some(sp);
                }
                if let Some(down) = cap.down_pos
                    && let Some(cur) = hover
                {
                    if down.distance(cur) >= 3.0 {
                        cap.recommending = false;
                        cap.down_pos = None;
                        cap.canvas.begin_crop(screen_to_img(down), screen_to_img(cur));
                    } else if primary_released || !primary_down {
                        cap.down_pos = None;
                        if let Some(sug) = cap.suggested {
                            cap.recommending = false;
                            cap.canvas.selection = sug;
                        }
                    }
                }

                let shade = Color32::from_black_alpha(112);
                if let Some(sug) = cap.suggested {
                    let hole = Rect::from_min_max(img_to_screen(sug.min), img_to_screen(sug.max));
                    painter.rect_filled(
                        Rect::from_min_max(view_rect.min, pos2(view_rect.max.x, hole.min.y)),
                        0.0,
                        shade,
                    );
                    painter.rect_filled(
                        Rect::from_min_max(pos2(view_rect.min.x, hole.max.y), view_rect.max),
                        0.0,
                        shade,
                    );
                    painter.rect_filled(
                        Rect::from_min_max(pos2(view_rect.min.x, hole.min.y), pos2(hole.min.x, hole.max.y)),
                        0.0,
                        shade,
                    );
                    painter.rect_filled(
                        Rect::from_min_max(pos2(hole.max.x, hole.min.y), pos2(view_rect.max.x, hole.max.y)),
                        0.0,
                        shade,
                    );
                    painter.rect_stroke(
                        hole,
                        0.0,
                        Stroke::new(2.0, Color32::from_rgb(77, 181, 255)),
                        StrokeKind::Inside,
                    );
                    let mut hy = hole.top() - 32.0;
                    if hy < view_rect.top() + 8.0 {
                        hy = (hole.bottom() + 8.0).min(view_rect.bottom() - 36.0);
                    }
                    let hx = hole.center().x.clamp(view_rect.left() + 130.0, view_rect.right() - 130.0);
                    let pill = Rect::from_center_size(pos2(hx, hy + 12.0), vec2(252.0, 26.0));
                    painter.rect_filled(pill, 8.0, Color32::from_rgba_unmultiplied(30, 30, 30, 205));
                    painter.text(
                        pill.center(),
                        Align2::CENTER_CENTER,
                        "单击选中窗口   ·   拖动自由框选",
                        FontId::proportional(13.5),
                        Color32::WHITE,
                    );
                } else {
                    painter.rect_filled(view_rect, 0.0, shade);
                    let pill = Rect::from_center_size(
                        pos2(view_rect.center().x, view_rect.top() + 48.0),
                        vec2(240.0, 26.0),
                    );
                    painter.rect_filled(pill, 8.0, Color32::from_rgba_unmultiplied(30, 30, 30, 205));
                    painter.text(
                        pill.center(),
                        Align2::CENTER_CENTER,
                        "拖动自由框选   ·   Esc 取消",
                        FontId::proportional(13.5),
                        Color32::WHITE,
                    );
                }
                return;
            }

            // Interactive canvas
            let _ = cap.canvas.show(ui, view_rect, false);

            // Handle keyboard shortcuts for canvas
            let mut cmd = handle_canvas_shortcuts(&vctx, &mut cap.canvas, scale, true);

            // Floating toolbar inside capture overlay
            if cap.canvas.has_selection() && !cap.hidden_bar && !cap.canvas.is_dragging_crop() {
                let sel_screen = Rect::from_min_max(
                    img_to_screen(cap.canvas.selection.min),
                    img_to_screen(cap.canvas.selection.max),
                );
                let has_tr = cap.canvas.translation.is_some();
                let show_options =
                    cap.ai_menu_open || cap.canvas.ocr_active || cap.canvas.tool != Tool::Move;
                let bar_w = if has_tr { 718.0 } else { 588.0 };
                let bar_h = if show_options { 90.0 } else { 44.0 };
                let bx = (sel_screen.right() - bar_w)
                    .clamp(view_rect.left() + 6.0, (view_rect.right() - bar_w - 6.0).max(view_rect.left() + 6.0));
                let mut by = sel_screen.bottom() + 7.0;
                if by + bar_h > view_rect.bottom() - 6.0 {
                    by = (sel_screen.top() - bar_h - 7.0).max(view_rect.top() + 6.0);
                }
                Area::new(Id::unique(("capture-toolbar", cap.epoch)))
                    .order(Order::Foreground)
                    .fixed_pos(pos2(bx, by))
                    .show(&vctx, |ui| {
                        if let Some(c) = show_image_toolbar(
                            ui,
                            &mut cap.canvas,
                            true,
                            cap.ai_menu_open,
                            bar_w,
                        ) {
                            cmd = Some(c);
                        }
                    });
            }

            if let Some(c) = cmd {
                match c {
                    ToolbarCmd::Tool(t) => {
                        cap.ai_menu_open = false;
                        cap.canvas.select_tool(t, scale);
                    }
                    ToolbarCmd::Undo => cap.canvas.undo(false),
                    ToolbarCmd::Redo => cap.canvas.undo(true),
                    ToolbarCmd::ToggleAi => {
                        cap.ai_menu_open = !cap.ai_menu_open;
                        if cap.ai_menu_open {
                            cap.canvas.exit_ocr();
                        }
                    }
                    ToolbarCmd::ToggleOcr => {
                        if cap.canvas.ocr_active {
                            cap.canvas.exit_ocr();
                        } else {
                            cap.ai_menu_open = false;
                            cap.canvas.commit_text(scale);
                            cap.canvas.tool = Tool::Move;
                            cap.canvas.active = None;
                            cap.canvas.ocr_active = true;
                            if cap.canvas.ocr.is_none()
                                && !cap.canvas.ocr_busy
                                && let Some(src_img) = cap.canvas.render_source_rgba()
                            {
                                cap.canvas.ocr_busy = true;
                                cap.canvas.ocr_error = None;
                                pending_ocr = Some((cap.canvas.revision, src_img));
                            }
                        }
                    }
                    ToolbarCmd::OcrExit => cap.canvas.exit_ocr(),
                    ToolbarCmd::OcrSelectAll => {
                        if let Some(ocr) = &mut cap.canvas.ocr {
                            ocr.select_all();
                        }
                    }
                    ToolbarCmd::OcrCopySelected => {
                        if let Some((text, _)) = cap.canvas.ocr_copy_text() {
                            let _ = self.events.send(Event::Copy(
                                Snapshot::local(TEXT, text.as_bytes().to_vec()),
                                false,
                            ));
                            let chars = text.chars().filter(|c| !c.is_whitespace()).count();
                            pending_toast = Some((None, format!("已复制选中文字（{chars} 字）")));
                        }
                    }
                    ToolbarCmd::OcrCopyAll => {
                        if let Some(ocr) = &cap.canvas.ocr {
                            let text = ocr.all_text();
                            if !text.is_empty() {
                                let _ = self.events.send(Event::Copy(
                                    Snapshot::local(TEXT, text.as_bytes().to_vec()),
                                    false,
                                ));
                                let chars = text.chars().filter(|c| !c.is_whitespace()).count();
                                pending_toast = Some((None, format!("已复制全部文字（{chars} 字）")));
                            }
                        }
                    }
                    ToolbarCmd::OcrToNote => {
                        if let Some((text, _)) = cap.canvas.ocr_copy_text() {
                            pending_note = Some(text);
                        }
                    }
                    ToolbarCmd::Close => keep = false,
                    ToolbarCmd::CompareTranslation => {
                        cap.canvas.translated = !cap.canvas.translated;
                    }
                    ToolbarCmd::TranslationToNote => {
                        if let Some(tr) = &cap.canvas.translation {
                            pending_note = Some(tr.text.clone());
                        }
                    }
                    ToolbarCmd::Scroll => {
                        if !cap.canvas.has_marks()
                            && cap.canvas.selection.width() >= 32.0
                            && cap.canvas.selection.height() >= 64.0
                        {
                            pending_scroll = Some((cap.monitor, cap.canvas.selection));
                            keep = false;
                        }
                    }
                    ToolbarCmd::Pin => {
                        cap.canvas.commit_text(scale);
                        if let Some(raw_crop) = cap.canvas.render_rgba(false) {
                            let s = cap.monitor.scale();
                            let exact = Rect::from_min_size(
                                pos2(
                                    (cap.monitor.phys_x as f32 + cap.canvas.selection.min.x) / s,
                                    (cap.monitor.phys_y as f32 + cap.canvas.selection.min.y) / s,
                                ),
                                cap.canvas.selection.size() / s,
                            );
                            if self.record_capture_history
                                && let Some(full) = cap.canvas.render_rgba(true)
                                && let Ok(png) = encode_png(&full)
                            {
                                let _ = self.events.send(Event::Record(Snapshot::local(PNG, png)));
                            }
                            let mut clone_src = Canvas::new(
                                RgbaImage::new(1, 1),
                                CanvasMode::Screen,
                                String::new(),
                            );
                            clone_src.selection = cap.canvas.selection;
                            clone_src.marks = cap.canvas.marks.clone();
                            clone_src.ink = cap.canvas.ink;
                            clone_src.highlight = cap.canvas.highlight;
                            clone_src.line_width = cap.canvas.line_width;
                            clone_src.marker_width = cap.canvas.marker_width;
                            clone_src.mosaic_width = cap.canvas.mosaic_width;
                            clone_src.tile = cap.canvas.tile;
                            clone_src.font_size = cap.canvas.font_size;
                            clone_src.translation = cap.canvas.translation.clone();
                            clone_src.translated = cap.canvas.translated;
                            pending_pin = Some((raw_crop, exact, clone_src));
                            keep = false;
                        }
                    }
                    ToolbarCmd::Copy => {
                        if cap.canvas.ocr_active {
                            if let Some((text, partial)) = cap.canvas.ocr_copy_text() {
                                let _ = self.events.send(Event::Copy(
                                    Snapshot::local(TEXT, text.as_bytes().to_vec()),
                                    false,
                                ));
                                let chars = text.chars().filter(|c| !c.is_whitespace()).count();
                                let label = if partial { "选中文字" } else { "全部文字" };
                                pending_toast = Some((None, format!("已复制{label}（{chars} 字）")));
                            }
                        } else {
                            cap.canvas.commit_text(scale);
                            if let Some(img) = cap.canvas.render_rgba(true)
                                && let Ok(png) = encode_png(&img)
                            {
                                let snap = Snapshot::local(PNG, png);
                                let _ = self.events.send(Event::Copy(snap, true));
                                keep = false;
                            }
                        }
                    }
                    ToolbarCmd::Save => {
                        cap.canvas.commit_text(scale);
                        if let Some(img) = cap.canvas.render_rgba(true)
                            && let Ok(png) = encode_png(&img)
                        {
                            let snap = Snapshot::local(PNG, png);
                            let _ = self.events.send(Event::Export(snap, true));
                            keep = false;
                        }
                    }
                    ToolbarCmd::AiAction(op) => {
                        cap.ai_menu_open = false;
                        cap.canvas.commit_text(scale);
                        if let Some(src_img) = cap.canvas.render_source_rgba() {
                            cap.canvas.revision = cap.canvas.revision.wrapping_add(1);
                            pending_ai = Some((
                                op,
                                src_img,
                                cap.canvas.revision,
                                cap.canvas.selection.width().round() as u32,
                                cap.canvas.selection.height().round() as u32,
                            ));
                        }
                    }
                    ToolbarCmd::SaveNote | ToolbarCmd::ToggleNoteEdit => {}
                }
            }
        });

        if let Some((color, msg)) = pending_toast {
            self.show_toast(color, msg);
        }
        if let Some((rev, img)) = pending_ocr {
            self.start_local_ocr(OcrTarget::Capture { revision: rev }, img);
        }
        if let Some(note_text) = pending_note {
            self.open_note(note_text, true, keep);
        }
        if keep {
            self.capture = Some(cap);
        } else {
            // Demote any note owned by this capture back to normal pin level.
            for p in &mut self.pins {
                p.capture_owner = false;
            }
        }
        if let Some((raw, exact, marks_src)) = pending_pin {
            let mon = self
                .capture
                .as_ref()
                .map(|c| c.monitor)
                .or_else(super::monitor_at_cursor)
                .unwrap();
            let pin_id = self.open_image_pin(raw, mon, Some(exact), false, true);
            if let Some(pin) = self.pins.iter_mut().find(|p| p.id == pin_id)
                && let PinKind::Image { canvas, .. } = &mut pin.kind
            {
                marks_src.copy_marks_to(canvas);
            }
        }
        if let Some((mon, sel)) = pending_scroll {
            self.start_scroll(mon, sel);
        }
        if let Some((op, img, rev, w, h)) = pending_ai {
            self.start_ai_job(
                op,
                AiSource::Capture {
                    revision: rev,
                    crop_w: w,
                    crop_h: h,
                },
                AiInput::ImageRgba(img),
                true,
            );
        }
    }

    fn render_scroll(&mut self, ctx: &Context) {
        let Some(mut scroll) = self.scroll.take() else {
            return;
        };
        if scroll.stop_flag.load(Ordering::Relaxed) {
            return;
        }

        // 1. Click-through outline strictly outside the capture region (5px outward, 2px stroke -> 3px clear gap)
        let outline_rect = scroll.anchor_logical.expand(5.0);
        let outline_id = ViewportId::from_hash_of(("zheye-scroll-outline", scroll.epoch));
        let outline_title = format!("折页滚动框-{}", scroll.epoch);
        ctx.show_viewport_immediate(
            outline_id,
            ViewportBuilder::default()
                .with_title(outline_title.clone())
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_always_on_top()
                .with_mouse_passthrough(true)
                .with_taskbar(false)
                .with_position(outline_rect.min)
                .with_inner_size(outline_rect.size()),
            |ui, _| {
                if !scroll.outline_excluded {
                    scroll.outline_excluded =
                        super::exclude_window_from_capture_by_title(&outline_title);
                }
                ui.painter().rect_stroke(
                    ui.max_rect(),
                    0.0,
                    Stroke::new(2.0, theme::accent()),
                    StrokeKind::Inside,
                );
            },
        );

        // 2. Floating preview & action panel
        let mut stop = false;
        let mut action_clicked: Option<usize> = None;
        let preview_id = ViewportId::from_hash_of(("zheye-scroll-preview", scroll.epoch));
        ctx.show_viewport_immediate(
            preview_id,
            ViewportBuilder::default()
                .with_title("滚动截图")
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_position(scroll.preview_rect.min)
                .with_inner_size(scroll.preview_rect.size()),
            |ui, _| {
                if ui.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
                    stop = true;
                    return;
                }
                let (paused, ready, status, new_thumb) = {
                    let g = scroll.shared.lock().unwrap();
                    let need_tex = scroll
                        .thumb_tex
                        .as_ref()
                        .is_none_or(|(ver, _)| *ver != g.thumb_version);
                    (
                        g.paused,
                        g.ready,
                        g.status.clone(),
                        if need_tex {
                            g.thumb.clone().map(|img| (g.thumb_version, img))
                        } else {
                            None
                        },
                    )
                };
                if let Some((ver, img)) = new_thumb {
                    let tex = ui.ctx().load_texture(
                        format!("scroll-thumb-{}-{ver}", scroll.epoch),
                        img,
                        TextureOptions::LINEAR,
                    );
                    scroll.thumb_tex = Some((ver, tex));
                }

                Frame::new()
                    .fill(theme::elevated())
                    .stroke(Stroke::new(1.0, theme::line()))
                    .corner_radius(10)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let specs = [
                                (0, if paused { "play" } else { "pause" }, if paused { "继续" } else { "暂停" }, ready),
                                (1, "pen", "编辑长图", ready),
                                (2, "pin", "钉图", ready),
                                (3, "save", "另存为", ready),
                                (4, "copy", "复制", ready),
                                (5, "close", "取消 (Esc)", true),
                            ];
                            for (idx, icon, tip, enabled) in specs {
                                ui.add_enabled_ui(enabled, |ui| {
                                    if icons::button(ui, icon, tip, idx == 4).clicked() {
                                        action_clicked = Some(idx);
                                    }
                                });
                            }
                        });
                        ui.add_space(6.0);
                        let img_h = (ui.available_height() - 26.0).max(80.0);
                        let (img_rect, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), img_h), Sense::hover());
                        ui.painter().rect_filled(img_rect, 6.0, theme::paper());
                        if let Some((_, tex)) = &scroll.thumb_tex {
                            let sz = tex.resolution_vec2();
                            let scale = (img_rect.width() / sz.x).min(img_rect.height() / sz.y);
                            let dst = Rect::from_center_size(img_rect.center(), sz * scale);
                            ui.painter().image(
                                tex.id(),
                                dst,
                                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        ui.add_space(4.0);
                        ui.with_layout(Layout::top_down(Align::Center), |ui| {
                            ui.label(RichText::new(status).size(11.5).color(theme::muted()));
                        });
                    });
                ui.ctx().request_repaint_after(Duration::from_millis(80));
            },
        );

        if let Some(idx) = action_clicked {
            match idx {
                0 => {
                    if let Ok(mut g) = scroll.shared.lock() {
                        g.paused = !g.paused;
                        g.status = if g.paused {
                            "已暂停".into()
                        } else {
                            "继续滚动以延长截图".into()
                        };
                    }
                }
                5 => stop = true,
                1 | 2 | 3 | 4 => {
                    let rendered = scroll.shared.lock().ok().and_then(|mut g| {
                        g.paused = true;
                        if g.doc.is_empty() {
                            return None;
                        }
                        let (w, h, _) = g.doc.render(0);
                        let bgra = g.doc.rendered_bgra();
                        let mut rgba = Vec::with_capacity(bgra.len());
                        for px in bgra.chunks_exact(4) {
                            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                        }
                        RgbaImage::from_raw(w as u32, h as u32, rgba)
                    });
                    stop = true;
                    if let Some(img) = rendered {
                        match idx {
                            1 => {
                                self.open_image_pin(img, scroll.monitor, None, true, false);
                            }
                            2 => {
                                let work = scroll.monitor.logical_work_rect();
                                let w = img.width() as f32;
                                let h = img.height() as f32;
                                let scale = (scroll.anchor_logical.width() / w)
                                    .min(work.height() * 0.85 / h);
                                let dw = (w * scale).round().max(40.0);
                                let dh = (h * scale).round().max(40.0);
                                let rx = (scroll.anchor_logical.right() - dw).max(work.left());
                                let ry = scroll.anchor_logical.top().clamp(
                                    work.top(),
                                    (work.bottom() - dh).max(work.top()),
                                );
                                let exact = Rect::from_min_size(pos2(rx, ry), vec2(dw, dh));
                                if self.record_capture_history
                                    && let Ok(png) = encode_png(&img)
                                {
                                    let _ =
                                        self.events.send(Event::Record(Snapshot::local(PNG, png)));
                                }
                                self.open_image_pin(img, scroll.monitor, Some(exact), false, true);
                            }
                            3 | 4 => {
                                if let Ok(png) = encode_png(&img) {
                                    let snap = Snapshot::local(PNG, png);
                                    let _ = self.events.send(if idx == 3 {
                                        Event::Export(snap, true)
                                    } else {
                                        Event::Copy(snap, true)
                                    });
                                }
                            }
                            _ => {}
                        }
                    } else {
                        let _ = self.events.send(Event::Failure("未能生成长图".into()));
                    }
                }
                _ => {}
            }
        }

        if stop {
            scroll.stop_flag.store(true, Ordering::Relaxed);
        } else {
            self.scroll = Some(scroll);
        }
    }

    fn render_pins(&mut self, ctx: &Context) {
        if self.pins_hidden || self.pins.is_empty() {
            return;
        }
        let mut pins = std::mem::take(&mut self.pins);
        let mut closed_ids = Vec::new();
        let mut new_notes: Vec<(String, bool)> = Vec::new();
        let mut new_ai_jobs: Vec<(AiAction, AiSource, AiInput, bool)> = Vec::new();
        let mut new_ocr_jobs: Vec<(u64, u64, RgbaImage)> = Vec::new();
        let mut pin_toast: Option<(Option<Color32>, String)> = None;
        let capture_active = self.capture.is_some();

        for pin in &mut pins {
            let mut keep = true;
            let pin_id = pin.id;
            let vp_id = ViewportId::from_hash_of(("zheye-pin", pin_id));
            let builder = ViewportBuilder::default()
                .with_title("折页钉图")
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_position(pin.rect.min)
                .with_inner_size(pin.rect.size());

            let mut pin_focused = false;
            let mut bar_cmd: Option<ToolbarCmd> = None;

            ctx.show_viewport_immediate(vp_id, builder, |ui, _| {
                let vctx = ui.ctx().clone();
                if pin.needs_sync_pos {
                    pin.needs_sync_pos = false;
                    vctx.send_viewport_cmd(ViewportCommand::OuterPosition(pin.rect.min));
                    vctx.send_viewport_cmd(ViewportCommand::InnerSize(pin.rect.size()));
                }
                if let Some(outer) = vctx.input(|i| i.viewport().outer_rect) {
                    pin.rect = Rect::from_min_size(outer.min, pin.rect.size());
                }
                if vctx.input(|i| i.viewport().close_requested()) {
                    keep = false;
                    return;
                }
                pin_focused = vctx.input(|i| i.viewport().focused.unwrap_or(false));
                if pin_focused {
                    pin.last_active = Instant::now();
                }

                match &mut pin.kind {
                    PinKind::File {
                        path,
                        icon,
                        texture,
                    } => {
                        if vctx.input(|i| i.key_pressed(Key::Escape) || (i.modifiers.ctrl && i.key_pressed(Key::W))) {
                            keep = false;
                            return;
                        }
                        if vctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::C)) {
                            let _ = self.events.send(Event::Original(pin_id));
                        }
                        let rect = ui.max_rect();
                        let resp = ui.interact(
                            rect,
                            ui.scope_id().with("file-pin"),
                            Sense::click_and_drag(),
                        );
                        if resp.drag_started() {
                            vctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                        if resp.double_clicked() && !super::open_file_default(path) {
                            let _ = self.events.send(Event::Failure(
                                "无法打开文件，请检查文件是否已经移动。".into(),
                            ));
                        }
                        if texture.is_none()
                            && let Some(img) = icon.take()
                        {
                            *texture = Some(vctx.load_texture(
                                format!("file-pin-icon-{pin_id}"),
                                img,
                                TextureOptions::LINEAR,
                            ));
                        }
                        if let Some(tex) = texture {
                            ui.painter().image(
                                tex.id(),
                                rect.shrink(6.0),
                                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else {
                            Frame::new()
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(10)
                                .show(ui, |ui| {
                                    ui.centered_and_justified(|ui| {
                                        icons::draw_scaled(ui.painter(), "app", ui.max_rect().center(), theme::ink(), 1.8);
                                    });
                                });
                        }
                        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                            resp.on_hover_text(name);
                        }
                    }

                    PinKind::Note {
                        text,
                        original,
                        generated,
                        editing,
                        hidden_bar,
                        ai_menu_open,
                    } => {
                        if vctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::W))
                            || (!*editing && vctx.input(|i| i.key_pressed(Key::Escape)))
                        {
                            keep = false;
                            return;
                        }
                        if vctx.input(|i| i.key_pressed(Key::Escape)) && *editing {
                            keep = false;
                            return;
                        }
                        if vctx.input(|i| i.key_pressed(Key::Tab) && !*editing) {
                            *hidden_bar = !*hidden_bar;
                        }
                        if vctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::S)) && !text.is_empty() {
                            bar_cmd = Some(ToolbarCmd::SaveNote);
                        }
                        if !*editing && vctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::C)) {
                            bar_cmd = Some(ToolbarCmd::Copy);
                        }

                        let dark = theme::palette().paper.r() < 128;
                        let bg = if dark {
                            Color32::from_rgb(54, 51, 41)
                        } else {
                            Color32::from_rgb(255, 249, 228)
                        };
                        let handle_color = if dark {
                            Color32::from_white_alpha(55)
                        } else {
                            Color32::from_black_alpha(55)
                        };

                        Frame::new()
                            .fill(bg)
                            .stroke(Stroke::new(1.0, theme::line()))
                            .corner_radius(8)
                            .inner_margin(Margin {
                                left: 12,
                                right: 12,
                                top: 6,
                                bottom: 10,
                            })
                            .show(ui, |ui| {
                                ui.set_min_size(ui.available_size());
                                // Top drag strip (matches ZSurface handle in pin.m)
                                let (drag_rect, drag_resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 14.0),
                                    Sense::drag(),
                                );
                                ui.painter().rect_filled(
                                    Rect::from_center_size(drag_rect.center(), vec2(32.0, 2.5)),
                                    1.2,
                                    handle_color,
                                );
                                if drag_resp.drag_started() {
                                    vctx.send_viewport_cmd(ViewportCommand::StartDrag);
                                }
                                ui.add_space(4.0);

                                ScrollArea::vertical()
                                    .id_salt(("note-scroll", pin_id))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if *generated && !*editing {
                                            render_markdown_egui(ui, text);
                                        } else {
                                            ui.add_sized(
                                                ui.available_size(),
                                                TextEdit::multiline(text)
                                                    .font(FontId::proportional(14.5))
                                                    .text_color(theme::ink())
                                                    .frame(Frame::NONE),
                                            );
                                        }
                                    });
                            });
                        let _ = (original, ai_menu_open);
                    }

                    PinKind::Image {
                        canvas,
                        pulse_started,
                        hidden_bar,
                        ..
                    } => {
                        let view_rect = ui.max_rect();
                        let scale = (view_rect.width() / canvas.image_size().x.max(1.0)).max(0.001);
                        if !canvas.is_editing_text() {
                            if vctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::W)) {
                                keep = false;
                                return;
                            }
                            if vctx.input(|i| i.key_pressed(Key::Escape)) {
                                if canvas.ocr_active {
                                    canvas.exit_ocr();
                                } else {
                                    keep = false;
                                    return;
                                }
                            }
                            if vctx.input(|i| i.key_pressed(Key::Tab)) {
                                *hidden_bar = !*hidden_bar;
                            }
                            if let Some(c) = handle_canvas_shortcuts(&vctx, canvas, scale, false) {
                                bar_cmd = Some(c);
                            }
                        }

                        // Edge proportional resize (6px border, disabled while selecting OCR text)
                        let pointer = vctx.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()));
                        let mut edge_mask = 0u8;
                        if !canvas.ocr_active
                            && let Some(p) = pointer
                        {
                            let w = view_rect.width();
                            let h = view_rect.height();
                            let m_x = 6.0_f32.min(w * 0.2);
                            let m_y = 6.0_f32.min(h * 0.2);
                            if p.x < view_rect.left() + m_x {
                                edge_mask |= 1;
                            } else if p.x > view_rect.right() - m_x {
                                edge_mask |= 2;
                            }
                            if p.y < view_rect.top() + m_y {
                                edge_mask |= 4;
                            } else if p.y > view_rect.bottom() - m_y {
                                edge_mask |= 8;
                            }
                        }
                        if edge_mask != 0 && pin.resize_edge == 0 {
                            let cursor = match edge_mask {
                                1 | 2 => CursorIcon::ResizeHorizontal,
                                4 | 8 => CursorIcon::ResizeVertical,
                                5 | 10 => CursorIcon::ResizeNwSe,
                                _ => CursorIcon::ResizeNeSw,
                            };
                            vctx.set_cursor_icon(cursor);
                        }

                        if vctx.input(|i| i.pointer.primary_pressed()) && edge_mask != 0 {
                            pin.resize_edge = edge_mask;
                            pin.drag_start_rect = pin.rect;
                            pin.drag_start_ptr = pointer.unwrap_or(Pos2::ZERO);
                        }
                        if pin.resize_edge != 0 {
                            if vctx.input(|i| i.pointer.primary_down())
                                && let Some(p) = pointer
                            {
                                let dx = p.x - pin.drag_start_ptr.x;
                                let dy = p.y - pin.drag_start_ptr.y;
                                let w = pin.drag_start_rect.width().max(24.0);
                                let h = pin.drag_start_rect.height().max(24.0);
                                let sx = if (pin.resize_edge & 1) != 0 { -dx } else { dx } / w;
                                let sy = if (pin.resize_edge & 4) != 0 { -dy } else { dy } / h;
                                let delta = if (pin.resize_edge & 3) != 0
                                    && ((pin.resize_edge & 12) == 0 || sx.abs() > sy.abs())
                                {
                                    sx
                                } else {
                                    sy
                                };
                                let factor = (1.0 + delta)
                                    .clamp(24.0 / w.max(h), (4096.0 / w).min(4096.0 / h).max(1.0));
                                let nw = (w * factor).round();
                                let nh = (h * factor).round();
                                let nx = pin.drag_start_rect.min.x
                                    + (w - nw)
                                        * if (pin.resize_edge & 1) != 0 {
                                            1.0
                                        } else if (pin.resize_edge & 2) != 0 {
                                            0.0
                                        } else {
                                            0.5
                                        };
                                let ny = pin.drag_start_rect.min.y
                                    + (h - nh)
                                        * if (pin.resize_edge & 4) != 0 {
                                            1.0
                                        } else if (pin.resize_edge & 8) != 0 {
                                            0.0
                                        } else {
                                            0.5
                                        };
                                pin.rect = Rect::from_min_size(pos2(nx, ny), vec2(nw, nh));
                                vctx.send_viewport_cmd(ViewportCommand::OuterPosition(pin.rect.min));
                                vctx.send_viewport_cmd(ViewportCommand::InnerSize(pin.rect.size()));
                            } else {
                                pin.resize_edge = 0;
                            }
                        } else if canvas.show(ui, view_rect, true) {
                            vctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }

                        // Blue border pulse animation (0.56s fadeout, matches pulse() in pin.m)
                        if let Some(started) = *pulse_started {
                            let t = started.elapsed().as_secs_f32() / 0.56;
                            if t >= 1.0 {
                                *pulse_started = None;
                            } else {
                                let width = 3.0 * (1.0 - t).powi(2);
                                ui.painter().rect_stroke(
                                    view_rect,
                                    0.0,
                                    Stroke::new(width, Color32::from_rgb(48, 158, 240)),
                                    StrokeKind::Inside,
                                );
                                vctx.request_repaint();
                            }
                        }
                    }

                    PinKind::Long {
                        canvas,
                        hidden_bar,
                        ..
                    } => {
                        let view_rect = ui.max_rect();
                        let img_size = canvas.image_size();
                        let scale = (view_rect.width() / img_size.x.max(1.0)).min(1.0).max(0.01);
                        if !canvas.is_editing_text() {
                            if vctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::W)) {
                                keep = false;
                                return;
                            }
                            if vctx.input(|i| i.key_pressed(Key::Escape)) {
                                if canvas.ocr_active {
                                    canvas.exit_ocr();
                                } else {
                                    keep = false;
                                    return;
                                }
                            }
                            if vctx.input(|i| i.key_pressed(Key::Tab)) {
                                *hidden_bar = !*hidden_bar;
                            }
                            if let Some(c) = handle_canvas_shortcuts(&vctx, canvas, scale, false) {
                                bar_cmd = Some(c);
                            }
                        }
                        Frame::new().fill(theme::paper()).show(ui, |ui| {
                            ScrollArea::vertical()
                                .id_salt(("long-scroll", pin_id))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let target_size = img_size * scale;
                                    let (canvas_rect, _) =
                                        ui.allocate_exact_size(target_size, Sense::hover());
                                    let _ = canvas.show(ui, canvas_rect, false);
                                });
                        });
                    }
                }
            });

            // Floating toolbar viewport for Image / Long / Note pins (hides when unfocused, like macOS ZPanel)
            let wants_bar = keep
                && match &pin.kind {
                    PinKind::File { .. } => false,
                    PinKind::Image { hidden_bar, .. }
                    | PinKind::Long { hidden_bar, .. }
                    | PinKind::Note { hidden_bar, .. } => {
                        !*hidden_bar
                            && (pin_focused
                                || pin.bar_focused
                                || Instant::now() < pin.last_active + Duration::from_millis(350))
                    }
                };
            if !wants_bar {
                pin.bar_focused = false;
            }
            if wants_bar {
                let (bar_w, bar_h) = match &pin.kind {
                    PinKind::Note { ai_menu_open, generated, .. } => (
                        if *ai_menu_open {
                            260.0
                        } else if *generated {
                            176.0
                        } else {
                            144.0
                        },
                        if *ai_menu_open { 90.0 } else { 44.0 },
                    ),
                    PinKind::Image {
                        canvas,
                        ai_menu_open,
                        ..
                    }
                    | PinKind::Long {
                        canvas,
                        ai_menu_open,
                        ..
                    } => {
                        let has_tr = canvas.translation.is_some();
                        let opts = *ai_menu_open || canvas.ocr_active || canvas.tool != Tool::Move;
                        (
                            if has_tr { 718.0 } else { 588.0 },
                            if opts { 90.0 } else { 44.0 },
                        )
                    }
                    PinKind::File { .. } => (0.0, 0.0),
                };

                let work = super::monitor_at_cursor()
                    .map(|m| m.logical_work_rect())
                    .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)));
                let bx = (pin.rect.right() - bar_w)
                    .clamp(work.left() + 5.0, (work.right() - bar_w - 5.0).max(work.left() + 5.0));
                let mut by = pin.rect.bottom() + 7.0;
                if by + bar_h > work.bottom() - 5.0 {
                    by = (pin.rect.top() - bar_h - 7.0).max(work.top() + 5.0);
                }

                let bar_vp_id = ViewportId::from_hash_of(("zheye-pin-bar", pin_id));
                ctx.show_viewport_immediate(
                    bar_vp_id,
                    ViewportBuilder::default()
                        .with_title("折页工具条")
                        .with_decorations(false)
                        .with_transparent(true)
                        .with_resizable(false)
                        .with_always_on_top()
                        .with_taskbar(false)
                        .with_position(pos2(bx, by))
                        .with_inner_size(vec2(bar_w, bar_h)),
                    |ui, _| {
                        let vctx = ui.ctx().clone();
                        vctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(bx, by)));
                        vctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(bar_w, bar_h)));
                        let bf = vctx.input(|i| i.viewport().focused.unwrap_or(false));
                        pin.bar_focused = bf;
                        if bf {
                            pin.last_active = Instant::now();
                        }
                        match &mut pin.kind {
                            PinKind::Note {
                                generated,
                                editing,
                                ai_menu_open,
                                ..
                            } => {
                                if let Some(c) =
                                    show_note_toolbar(ui, *generated, *editing, *ai_menu_open, bar_w)
                                {
                                    bar_cmd = Some(c);
                                }
                            }
                            PinKind::Image {
                                canvas,
                                ai_menu_open,
                                ..
                            }
                            | PinKind::Long {
                                canvas,
                                ai_menu_open,
                                ..
                            } => {
                                if let Some(c) =
                                    show_image_toolbar(ui, canvas, false, *ai_menu_open, bar_w)
                                {
                                    bar_cmd = Some(c);
                                }
                            }
                            PinKind::File { .. } => {}
                        }
                    },
                );
            }

            // Apply toolbar command
            if let Some(cmd) = bar_cmd {
                let is_long = matches!(pin.kind, PinKind::Long { .. });
                match &mut pin.kind {
                    PinKind::Note {
                        text,
                        original,
                        editing,
                        ai_menu_open,
                        ..
                    } => match cmd {
                        ToolbarCmd::Close => keep = false,
                        ToolbarCmd::ToggleAi => *ai_menu_open = !*ai_menu_open,
                        ToolbarCmd::ToggleNoteEdit => *editing = !*editing,
                        ToolbarCmd::Copy => {
                            if original.as_deref() == Some(text.as_str()) {
                                let _ = self.events.send(Event::Original(pin_id));
                            } else if !text.is_empty() {
                                let _ = self.events.send(Event::Copy(
                                    Snapshot::local(TEXT, text.as_bytes().to_vec()),
                                    false,
                                ));
                            }
                        }
                        ToolbarCmd::SaveNote | ToolbarCmd::Save => {
                            if !text.is_empty() {
                                let _ = self.events.send(Event::Record(Snapshot::local(
                                    TEXT,
                                    text.as_bytes().to_vec(),
                                )));
                            }
                        }
                        ToolbarCmd::AiAction(op) => {
                            *ai_menu_open = false;
                            new_ai_jobs.push((
                                op,
                                AiSource::Note,
                                AiInput::Text(text.clone()),
                                pin.capture_owner || capture_active,
                            ));
                        }
                        _ => {}
                    },
                    PinKind::Image {
                        canvas,
                        hidden_bar,
                        ai_menu_open,
                        ..
                    }
                    | PinKind::Long {
                        canvas,
                        hidden_bar,
                        ai_menu_open,
                        ..
                    } => {
                        let scale = (pin.rect.width() / canvas.image_size().x.max(1.0)).max(0.001);
                        match cmd {
                            ToolbarCmd::Tool(t) => {
                                *ai_menu_open = false;
                                canvas.select_tool(t, scale);
                            }
                            ToolbarCmd::Undo => canvas.undo(false),
                            ToolbarCmd::Redo => canvas.undo(true),
                            ToolbarCmd::ToggleAi => {
                                *ai_menu_open = !*ai_menu_open;
                                if *ai_menu_open {
                                    canvas.exit_ocr();
                                }
                            }
                            ToolbarCmd::ToggleOcr => {
                                if canvas.ocr_active {
                                    canvas.exit_ocr();
                                } else {
                                    *ai_menu_open = false;
                                    canvas.commit_text(scale);
                                    canvas.tool = Tool::Move;
                                    canvas.active = None;
                                    canvas.ocr_active = true;
                                    if canvas.ocr.is_none()
                                        && !canvas.ocr_busy
                                        && let Some(src_img) = canvas.render_source_rgba()
                                    {
                                        canvas.ocr_busy = true;
                                        canvas.ocr_error = None;
                                        new_ocr_jobs.push((pin_id, canvas.revision, src_img));
                                    }
                                }
                            }
                            ToolbarCmd::OcrExit => canvas.exit_ocr(),
                            ToolbarCmd::OcrSelectAll => {
                                if let Some(ocr) = &mut canvas.ocr {
                                    ocr.select_all();
                                }
                            }
                            ToolbarCmd::OcrCopySelected => {
                                if let Some((text, _)) = canvas.ocr_copy_text() {
                                    let _ = self.events.send(Event::Copy(
                                        Snapshot::local(TEXT, text.as_bytes().to_vec()),
                                        false,
                                    ));
                                    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
                                    pin_toast =
                                        Some((None, format!("已复制选中文字（{chars} 字）")));
                                }
                            }
                            ToolbarCmd::OcrCopyAll => {
                                if let Some(ocr) = &canvas.ocr {
                                    let text = ocr.all_text();
                                    if !text.is_empty() {
                                        let _ = self.events.send(Event::Copy(
                                            Snapshot::local(TEXT, text.as_bytes().to_vec()),
                                            false,
                                        ));
                                        let chars =
                                            text.chars().filter(|c| !c.is_whitespace()).count();
                                        pin_toast =
                                            Some((None, format!("已复制全部文字（{chars} 字）")));
                                    }
                                }
                            }
                            ToolbarCmd::OcrToNote => {
                                if let Some((text, _)) = canvas.ocr_copy_text() {
                                    new_notes.push((text, false));
                                }
                            }
                            ToolbarCmd::Close => keep = false,
                            ToolbarCmd::Pin => {
                                *hidden_bar = true;
                            }
                            ToolbarCmd::CompareTranslation => {
                                canvas.translated = !canvas.translated;
                            }
                            ToolbarCmd::TranslationToNote => {
                                if let Some(tr) = &canvas.translation {
                                    new_notes.push((tr.text.clone(), false));
                                }
                            }
                            ToolbarCmd::Copy => {
                                if canvas.ocr_active {
                                    if let Some((text, partial)) = canvas.ocr_copy_text() {
                                        let _ = self.events.send(Event::Copy(
                                            Snapshot::local(TEXT, text.as_bytes().to_vec()),
                                            false,
                                        ));
                                        let chars =
                                            text.chars().filter(|c| !c.is_whitespace()).count();
                                        let label = if partial { "选中文字" } else { "全部文字" };
                                        pin_toast =
                                            Some((None, format!("已复制{label}（{chars} 字）")));
                                    }
                                } else {
                                    canvas.commit_text(scale);
                                    if let Some(img) = canvas.render_rgba(true)
                                        && let Ok(png) = encode_png(&img)
                                    {
                                        let snap = Snapshot::local(PNG, png);
                                        let _ = self.events.send(Event::Copy(snap, is_long));
                                        if is_long {
                                            keep = false;
                                        }
                                    }
                                }
                            }
                            ToolbarCmd::Save => {
                                canvas.commit_text(scale);
                                if let Some(img) = canvas.render_rgba(true)
                                    && let Ok(png) = encode_png(&img)
                                {
                                    let snap = Snapshot::local(PNG, png);
                                    let _ = self.events.send(Event::Export(snap, is_long));
                                    if is_long {
                                        keep = false;
                                    }
                                }
                            }
                            ToolbarCmd::AiAction(op) => {
                                *ai_menu_open = false;
                                canvas.commit_text(scale);
                                if let Some(src_img) = canvas.render_source_rgba() {
                                    canvas.revision = canvas.revision.wrapping_add(1);
                                    new_ai_jobs.push((
                                        op,
                                        AiSource::Pin {
                                            pin_id,
                                            revision: canvas.revision,
                                            crop_w: src_img.width(),
                                            crop_h: src_img.height(),
                                        },
                                        AiInput::ImageRgba(src_img),
                                        false,
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }
                    PinKind::File { .. } => {}
                }
            }

            if !keep {
                closed_ids.push(pin_id);
            }
        }

        pins.retain(|p| !closed_ids.contains(&p.id));
        for id in closed_ids {
            let _ = self.events.send(Event::Closed(id));
        }
        self.pins = pins;
        for (text, cap_owner) in new_notes {
            self.open_note(text, true, cap_owner);
        }
        for (op, source, input, cap_owner) in new_ai_jobs {
            self.start_ai_job(op, source, input, cap_owner);
        }
        for (pin_id, revision, img) in new_ocr_jobs {
            self.start_local_ocr(OcrTarget::Pin { pin_id, revision }, img);
        }
        if let Some((color, msg)) = pin_toast {
            self.show_toast(color, msg);
        }
    }

    fn render_huds(&mut self, ctx: &Context) {
        let work = self
            .capture
            .as_ref()
            .map(|c| c.monitor.logical_work_rect())
            .or_else(|| super::monitor_at_cursor().map(|m| m.logical_work_rect()))
            .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0)));

        // 1. AI Progress HUD
        if let Some(job) = &self.active_ai {
            let mut cancel_clicked = false;
            let size = vec2(292.0, 42.0);
            let pos = pos2(work.center().x - size.x * 0.5, work.top() + 26.0);
            let sub = match job.phase.get() {
                AiPhase::Preparing => "预处理",
                AiPhase::Sending => "连接发送",
                AiPhase::WaitingModel => "等待响应",
            };
            let stage = format!(
                "{} {} {:.1}s",
                job.stage,
                sub,
                job.started.elapsed().as_secs_f32()
            );
            ctx.show_viewport_immediate(
                ViewportId::from_hash_of(("zheye-ai-progress", job.id)),
                ViewportBuilder::default()
                    .with_title("AI 处理中")
                    .with_decorations(false)
                    .with_transparent(true)
                    .with_resizable(false)
                    .with_always_on_top()
                    .with_taskbar(false)
                    .with_position(pos)
                    .with_inner_size(size),
                |ui, _| {
                    Frame::new()
                        .fill(theme::elevated())
                        .stroke(Stroke::new(1.0, theme::line()))
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            ui.horizontal_centered(|ui| {
                                ui.spinner();
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(&stage)
                                        .monospace()
                                        .size(13.0)
                                        .color(theme::ink()),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icons::button(ui, "close", "取消", false).clicked() {
                                        cancel_clicked = true;
                                    }
                                });
                            });
                        });
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                },
            );
            if cancel_clicked
                && let Some(job) = self.active_ai.take()
            {
                job.cancel.cancel();
            }
        }

        // 2. AI Error Retry HUD
        if let Some(err) = &self.ai_error {
            let mut retry_spec: Option<AiJobSpec> = None;
            let mut dismiss = false;
            let size = vec2(440.0, 46.0);
            let pos = pos2(work.center().x - size.x * 0.5, work.top() + 26.0);
            let msg = err.message.clone();
            let spec_clone = err.spec.clone();
            ctx.show_viewport_immediate(
                ViewportId::from_hash_of(("zheye-ai-error", err.spec.id)),
                ViewportBuilder::default()
                    .with_title("AI 提示")
                    .with_decorations(false)
                    .with_transparent(true)
                    .with_resizable(false)
                    .with_always_on_top()
                    .with_taskbar(false)
                    .with_position(pos)
                    .with_inner_size(size),
                |ui, _| {
                    Frame::new()
                        .fill(theme::elevated())
                        .stroke(Stroke::new(1.0, theme::line()))
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            ui.horizontal_centered(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&msg).size(12.5).color(theme::ink()),
                                    )
                                    .truncate(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icons::button(ui, "close", "关闭", false).clicked() {
                                        dismiss = true;
                                    }
                                    if ui
                                        .add_sized(
                                            [56.0, 26.0],
                                            Button::new(
                                                RichText::new("重试")
                                                    .size(12.5)
                                                    .color(theme::accent()),
                                            )
                                            .fill(theme::selected())
                                            .stroke(Stroke::NONE)
                                            .corner_radius(6),
                                        )
                                        .clicked()
                                    {
                                        retry_spec = Some(spec_clone.clone());
                                    }
                                });
                            });
                        });
                    ui.ctx().request_repaint_after(Duration::from_millis(250));
                },
            );
            if dismiss {
                self.ai_error = None;
            } else if let Some(s) = retry_spec {
                self.start_ai_job(s.action, s.source, s.input, s.has_capture_owner);
            }
        }

        // 3. Transient Toast (Eyedropper Color / OCR Copy Feedback)
        if let Some((swatch, text, _)) = &self.toast {
            let swatch = *swatch;
            let text = text.clone();
            let est_w = if swatch.is_some() {
                176.0
            } else {
                (text.chars().count() as f32 * 13.0 + 36.0).clamp(168.0, 320.0)
            };
            let size = vec2(est_w, 36.0);
            let pos = pos2(work.center().x - size.x * 0.5, work.top() + 26.0);
            ctx.show_viewport_immediate(
                ViewportId::from_hash_of("zheye-toast"),
                ViewportBuilder::default()
                    .with_title("提示")
                    .with_decorations(false)
                    .with_transparent(true)
                    .with_resizable(false)
                    .with_always_on_top()
                    .with_mouse_passthrough(true)
                    .with_taskbar(false)
                    .with_position(pos)
                    .with_inner_size(size),
                |ui, _| {
                    let vctx = ui.ctx().clone();
                    vctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
                    vctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                    Frame::new()
                        .fill(theme::elevated())
                        .stroke(Stroke::new(1.0, theme::line()))
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            ui.horizontal_centered(|ui| {
                                if let Some(color) = swatch {
                                    let (sw, _) =
                                        ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                    ui.painter().rect_filled(sw, 4.0, color);
                                    ui.painter().rect_stroke(
                                        sw,
                                        4.0,
                                        Stroke::new(0.8, theme::line()),
                                        StrokeKind::Inside,
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(&text)
                                            .monospace()
                                            .size(12.5)
                                            .color(theme::ink()),
                                    );
                                } else {
                                    ui.centered_and_justified(|ui| {
                                        ui.label(
                                            RichText::new(&text).size(12.5).color(theme::ink()),
                                        );
                                    });
                                }
                            });
                        });
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                },
            );
        }
    }
}

fn handle_canvas_shortcuts(
    ctx: &Context,
    canvas: &mut Canvas,
    scale: f32,
    is_screen: bool,
) -> Option<ToolbarCmd> {
    if canvas.is_editing_text() {
        return None;
    }
    let mut cmd = None;
    ctx.input(|i| {
        if i.modifiers.ctrl {
            if canvas.ocr_active && i.key_pressed(Key::A) {
                cmd = Some(ToolbarCmd::OcrSelectAll);
            } else if i.key_pressed(Key::Z) {
                cmd = Some(if i.modifiers.shift {
                    ToolbarCmd::Redo
                } else {
                    ToolbarCmd::Undo
                });
            } else if i.key_pressed(Key::S) {
                cmd = Some(ToolbarCmd::Save);
            } else if i.key_pressed(Key::C) {
                cmd = Some(ToolbarCmd::Copy);
            } else if i.key_pressed(Key::T) {
                cmd = Some(ToolbarCmd::Pin);
            }
            return;
        }
        if i.key_pressed(Key::Enter) {
            cmd = Some(ToolbarCmd::Copy);
            return;
        }
        if i.modifiers.alt {
            return;
        }
        if i.key_pressed(Key::O) {
            cmd = Some(ToolbarCmd::ToggleOcr);
            return;
        }
        if canvas.ocr_active {
            return;
        }
        if i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace) {
            canvas.remove_selected();
            return;
        }
        if canvas.tool != Tool::Move {
            let dec = i.key_pressed(Key::OpenBracket)
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t == "[" || t == "【"));
            let inc = i.key_pressed(Key::CloseBracket)
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t == "]" || t == "】"));
            if dec || inc {
                let (_, _, base_step) = canvas.weight_bounds();
                let step = if i.modifiers.shift {
                    base_step * 2.0
                } else {
                    base_step
                };
                let next = canvas.weight() + if dec { -step } else { step };
                canvas.set_weight(next);
                return;
            }
        }
        if is_screen && i.key_pressed(Key::G) {
            cmd = Some(ToolbarCmd::Scroll);
            return;
        }
        for (key, tool) in [
            (Key::V, Tool::Move),
            (Key::R, Tool::Box),
            (Key::A, Tool::Arrow),
            (Key::L, Tool::Line),
            (Key::P, Tool::Pen),
            (Key::H, Tool::Marker),
            (Key::M, Tool::Mosaic),
            (Key::T, Tool::Text),
        ] {
            if i.key_pressed(key) {
                cmd = Some(ToolbarCmd::Tool(tool));
                return;
            }
        }
    });
    let _ = scale;
    cmd
}

fn show_image_toolbar(
    ui: &mut Ui,
    canvas: &mut Canvas,
    is_screen: bool,
    ai_menu_open: bool,
    bar_w: f32,
) -> Option<ToolbarCmd> {
    let mut cmd = None;
    let show_options = ai_menu_open || canvas.ocr_active || canvas.tool != Tool::Move;
    Frame::new()
        .fill(theme::elevated())
        .stroke(Stroke::new(1.0, theme::line()))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_min_width(bar_w - 16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if canvas.translation.is_some() {
                    let toggle_label = if canvas.translated {
                        "看原图"
                    } else {
                        "看译文"
                    };
                    if ui
                        .add_sized(
                            [78.0, 28.0],
                            Button::new(RichText::new(toggle_label).size(12.5).color(theme::ink()))
                                .fill(theme::card())
                                .stroke(Stroke::new(1.0, theme::line()))
                                .corner_radius(7),
                        )
                        .on_hover_text("在原图与译文之间切换")
                        .clicked()
                    {
                        cmd = Some(ToolbarCmd::CompareTranslation);
                    }
                    if icons::button(ui, "note", "将译文打开为便签", false).clicked() {
                        cmd = Some(ToolbarCmd::TranslationToNote);
                    }
                    ui.add_space(4.0);
                }

                let tools = [
                    (
                        Tool::Move,
                        "select",
                        if is_screen {
                            "移动或调整选区  V"
                        } else {
                            "拖动图片或标注  V"
                        },
                    ),
                    (Tool::Box, "rectangle", "矩形  R"),
                    (Tool::Arrow, "arrow", "箭头  A"),
                    (Tool::Line, "line", "直线  L"),
                    (Tool::Pen, "pen", "画笔  P"),
                    (Tool::Marker, "marker", "记号笔  H"),
                    (Tool::Mosaic, "mosaic", "涂抹马赛克  M"),
                    (Tool::Text, "text", "文字  T"),
                ];
                for (tool, icon, tip) in tools {
                    let active = !ai_menu_open && !canvas.ocr_active && canvas.tool == tool;
                    if icons::button(ui, icon, tip, active).clicked() {
                        cmd = Some(ToolbarCmd::Tool(tool));
                    }
                }
                toolbar_sep(ui);
                ui.add_enabled_ui(canvas.can_undo(), |ui| {
                    if icons::button(ui, "undo", "撤销  Ctrl+Z", false).clicked() {
                        cmd = Some(ToolbarCmd::Undo);
                    }
                });
                ui.add_enabled_ui(canvas.can_redo(), |ui| {
                    if icons::button(ui, "redo", "重做  Ctrl+Shift+Z", false).clicked() {
                        cmd = Some(ToolbarCmd::Redo);
                    }
                });
                toolbar_sep(ui);
                ui.add_enabled_ui(is_screen && !canvas.has_marks(), |ui| {
                    let tip = if is_screen {
                        "滚动截图  G（标注前使用）"
                    } else {
                        "滚动截图仅用于屏幕选区"
                    };
                    if icons::button(ui, "scroll", tip, false).clicked() {
                        cmd = Some(ToolbarCmd::Scroll);
                    }
                });
                if icons::button(
                    ui,
                    "ocr",
                    "文本提取  O（本机离线高亮选字）",
                    canvas.ocr_active,
                )
                .clicked()
                {
                    cmd = Some(ToolbarCmd::ToggleOcr);
                }
                if icons::button(ui, "assistant", "AI 读图、翻译、提取、总结", ai_menu_open).clicked()
                {
                    cmd = Some(ToolbarCmd::ToggleAi);
                }
                if icons::button(ui, "close", "关闭  Esc", false).clicked() {
                    cmd = Some(ToolbarCmd::Close);
                }
                let (pin_icon, pin_tip, pin_sel) = if is_screen {
                    ("pin", "钉到桌面  Ctrl+T", false)
                } else {
                    ("pin-filled", "隐藏工具条  Tab", true)
                };
                if icons::button(ui, pin_icon, pin_tip, pin_sel).clicked() {
                    cmd = Some(ToolbarCmd::Pin);
                }
                if icons::button(ui, "save", "另存为  Ctrl+S", false).clicked() {
                    cmd = Some(ToolbarCmd::Save);
                }
                if icons::button(ui, "copy", "复制  Ctrl+C / Enter", true).clicked() {
                    cmd = Some(ToolbarCmd::Copy);
                }
            });

            if show_options {
                toolbar_hsep(ui);
                if ai_menu_open {
                    let ops = [
                        (AiAction::VisionOcr, "ocr", "识别", "识别图中文字（AI 读图）"),
                        (AiAction::VisionTranslate, "translate", "翻译", "翻译图中文字（AI 读图）"),
                        (AiAction::VisionExtract, "extract", "提取", "提取图中信息（AI 读图）"),
                        (AiAction::VisionSummarize, "summarize", "总结", "总结图中内容（AI 读图）"),
                    ];
                    ui.horizontal(|ui| {
                        let total_w = 4.0 * 74.0 + 3.0 * 6.0;
                        let pad = ((ui.available_width() - total_w) * 0.5).max(0.0);
                        ui.add_space(pad);
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (op, icon, title, tip) in ops {
                            if ai_sub_button(ui, icon, title, tip).clicked() {
                                cmd = Some(ToolbarCmd::AiAction(op));
                            }
                        }
                    });
                } else if canvas.ocr_active {
                    let (status_text, status_color, has_any, has_sel) = if canvas.ocr_busy {
                        ("正在本机离线识别文字…".to_owned(), theme::muted(), false, false)
                    } else if let Some(err) = &canvas.ocr_error {
                        (err.clone(), theme::danger(), false, false)
                    } else if let Some(ocr) = &canvas.ocr {
                        if ocr.is_empty() {
                            ("未识别到文字".to_owned(), theme::muted(), false, false)
                        } else if ocr.has_selection() {
                            (
                                format!(
                                    "已选 {} 字 · Ctrl+C 复制",
                                    ocr.selected_char_count()
                                ),
                                theme::accent(),
                                true,
                                true,
                            )
                        } else if let Some(note) = &ocr.fallback_note {
                            (note.clone(), theme::muted(), true, false)
                        } else {
                            (
                                format!(
                                    "{} · 已识别 {} 处 · 划选或框选文字",
                                    ocr.engine_label,
                                    ocr.cutout_count()
                                ),
                                theme::muted(),
                                true,
                                false,
                            )
                        }
                    } else {
                        ("正在本机离线识别文字…".to_owned(), theme::muted(), false, false)
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(&status_text).size(12.0).color(status_color),
                            )
                            .truncate(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_sized(
                                    [48.0, 28.0],
                                    Button::new(RichText::new("退出").size(12.0).color(theme::ink()))
                                        .fill(theme::card())
                                        .stroke(Stroke::new(0.8, theme::line()))
                                        .corner_radius(6),
                                )
                                .on_hover_text("退出文本提取  Esc")
                                .clicked()
                            {
                                cmd = Some(ToolbarCmd::OcrExit);
                            }
                            ui.add_enabled_ui(has_any, |ui| {
                                if ui
                                    .add_sized(
                                        [58.0, 28.0],
                                        Button::new(
                                            RichText::new("转便签").size(12.0).color(theme::ink()),
                                        )
                                        .fill(theme::card())
                                        .stroke(Stroke::new(0.8, theme::line()))
                                        .corner_radius(6),
                                    )
                                    .on_hover_text("将选中或全部文字打开为便签")
                                    .clicked()
                                {
                                    cmd = Some(ToolbarCmd::OcrToNote);
                                }
                                if ui
                                    .add_sized(
                                        [68.0, 28.0],
                                        Button::new(
                                            RichText::new("复制全部").size(12.0).color(theme::ink()),
                                        )
                                        .fill(theme::card())
                                        .stroke(Stroke::new(0.8, theme::line()))
                                        .corner_radius(6),
                                    )
                                    .on_hover_text("复制识别到的全部文字")
                                    .clicked()
                                {
                                    cmd = Some(ToolbarCmd::OcrCopyAll);
                                }
                            });
                            if has_sel {
                                if ui
                                    .add_sized(
                                        [68.0, 28.0],
                                        Button::new(
                                            RichText::new("复制选中")
                                                .size(12.0)
                                                .color(theme::accent_ink()),
                                        )
                                        .fill(theme::on_accent_bg())
                                        .stroke(Stroke::NONE)
                                        .corner_radius(6),
                                    )
                                    .on_hover_text("复制选中的文字  Ctrl+C")
                                    .clicked()
                                {
                                    cmd = Some(ToolbarCmd::OcrCopySelected);
                                }
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        let is_text = canvas.tool == Tool::Text;
                        let is_mosaic = canvas.tool == Tool::Mosaic;
                        let (min_w, max_w, _) = canvas.weight_bounds();
                        let mut weight = canvas.weight();
                        ui.label(
                            RichText::new(if is_text { "字号" } else { "粗细" })
                                .size(12.5)
                                .color(theme::ink()),
                        );
                        ui.spacing_mut().slider_width = 104.0;
                        if ui
                            .add(Slider::new(&mut weight, min_w..=max_w).show_value(false))
                            .changed()
                        {
                            canvas.set_weight(weight);
                        }
                        ui.label(
                            RichText::new(format!("{:.0} pt", canvas.weight()))
                                .monospace()
                                .size(12.0)
                                .color(theme::muted()),
                        );
                        ui.add_space(10.0);
                        if is_mosaic {
                            ui.label(RichText::new("像素块").size(12.5).color(theme::ink()));
                            let mut tile = canvas.tile;
                            if ui
                                .add(Slider::new(&mut tile, 5.0..=24.0).show_value(false))
                                .changed()
                            {
                                canvas.tile = tile.round();
                            }
                            ui.label(
                                RichText::new(format!("{:.0} pt", canvas.tile))
                                    .monospace()
                                    .size(12.0)
                                    .color(theme::muted()),
                            );
                        } else {
                            let swatches = [
                                Color32::from_rgb(255, 59, 48),
                                Color32::from_rgb(255, 149, 0),
                                Color32::from_rgb(255, 204, 0),
                                Color32::from_rgb(52, 199, 89),
                                Color32::from_rgb(0, 122, 255),
                                theme::ink(),
                                Color32::WHITE,
                            ];
                            let active_color = canvas.active_color();
                            ui.spacing_mut().item_spacing.x = 7.0;
                            for c in swatches {
                                let (r, resp) =
                                    ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                                ui.painter().circle_filled(r.center(), 7.5, c);
                                let border = if active_color == c {
                                    Stroke::new(2.0, theme::accent())
                                } else {
                                    Stroke::new(0.8, theme::line())
                                };
                                ui.painter().circle_stroke(r.center(), 7.5, border);
                                if resp.clicked() {
                                    canvas.set_active_color(c);
                                }
                            }
                            ui.add_space(4.0);
                            let mut custom = canvas.active_color();
                            if ui.color_edit_button_srgba(&mut custom).changed() {
                                canvas.set_active_color(custom);
                            }
                        }
                    });
                }
            }
        });
    cmd
}

fn show_note_toolbar(
    ui: &mut Ui,
    generated: bool,
    editing: bool,
    ai_menu_open: bool,
    bar_w: f32,
) -> Option<ToolbarCmd> {
    let mut cmd = None;
    Frame::new()
        .fill(theme::elevated())
        .stroke(Stroke::new(1.0, theme::line()))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_min_width(bar_w - 16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icons::button(ui, "assistant", "AI 翻译、提取、总结", ai_menu_open).clicked() {
                    cmd = Some(ToolbarCmd::ToggleAi);
                }
                if generated {
                    let tip = if editing { "预览 Markdown" } else { "编辑文本" };
                    if icons::button(ui, "pen", tip, editing).clicked() {
                        cmd = Some(ToolbarCmd::ToggleNoteEdit);
                    }
                }
                if icons::button(ui, "clock", "存入剪贴板历史  Ctrl+S", false).clicked() {
                    cmd = Some(ToolbarCmd::SaveNote);
                }
                if icons::button(ui, "copy", "复制  Ctrl+C", true).clicked() {
                    cmd = Some(ToolbarCmd::Copy);
                }
                if icons::button(ui, "close", "关闭  Esc", false).clicked() {
                    cmd = Some(ToolbarCmd::Close);
                }
            });
            if ai_menu_open {
                toolbar_hsep(ui);
                let ops = [
                    (AiAction::Translate, "translate", "翻译", "翻译文本"),
                    (AiAction::Extract, "extract", "提取", "提取关键信息"),
                    (AiAction::Summarize, "summarize", "总结", "总结文本"),
                ];
                ui.horizontal(|ui| {
                    let total_w = 3.0 * 74.0 + 2.0 * 6.0;
                    let pad = ((ui.available_width() - total_w) * 0.5).max(0.0);
                    ui.add_space(pad);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (op, icon, title, tip) in ops {
                        if ai_sub_button(ui, icon, title, tip).clicked() {
                            cmd = Some(ToolbarCmd::AiAction(op));
                        }
                    }
                });
            }
        });
    cmd
}

fn ai_sub_button(ui: &mut Ui, icon: &str, title: &str, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(74.0, 28.0), Sense::click());
    let bg = if resp.hovered() {
        theme::hover()
    } else {
        theme::card()
    };
    ui.painter().rect(
        rect,
        6.0,
        bg,
        Stroke::new(0.8, theme::line()),
        StrokeKind::Inside,
    );
    icons::draw_scaled(
        ui.painter(),
        icon,
        pos2(rect.left() + 16.0, rect.center().y),
        theme::ink(),
        0.88,
    );
    ui.painter().text(
        pos2(rect.left() + 30.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.5),
        theme::ink(),
    );
    resp.on_hover_text(tip)
}

fn toolbar_sep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(7.0, 26.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        (rect.top() + 3.0)..=(rect.bottom() - 3.0),
        Stroke::new(1.0, theme::line()),
    );
}

fn toolbar_hsep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter().hline(
        (rect.left() + 2.0)..=(rect.right() - 2.0),
        rect.center().y,
        Stroke::new(1.0, theme::line()),
    );
}

/// Renders Markdown headings, bold, inline code, fenced code blocks, and bullet lists
/// identically to `renderMarkdown` in src/pin.m.
fn render_markdown_egui(ui: &mut Ui, raw: &str) {
    let ink = theme::ink();
    let code_bg = theme::field();
    let mut in_code = false;
    let mut code_buf = String::new();
    ui.spacing_mut().item_spacing.y = 4.0;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if in_code {
                Frame::new()
                    .fill(code_bg)
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(code_buf.trim_end_matches('\n'))
                                .monospace()
                                .size(13.0)
                                .color(ink),
                        );
                    });
                code_buf.clear();
            }
            in_code = !in_code;
            continue;
        }
        if in_code {
            code_buf.push_str(line);
            code_buf.push('\n');
            continue;
        }
        if trimmed.is_empty() {
            ui.add_space(4.0);
            continue;
        }
        let (size, bold_line, content) = if let Some(rest) = trimmed.strip_prefix("### ") {
            (15.5, true, rest.to_owned())
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            (16.5, true, rest.to_owned())
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            (18.0, true, rest.to_owned())
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            (14.5, false, format!("• {rest}"))
        } else {
            (14.5, false, line.to_owned())
        };

        let mut job = egui::text::LayoutJob::default();
        let mut rest = content.as_str();
        while !rest.is_empty() {
            let next_bold = rest.find("**");
            let next_code = rest.find('`');
            match (next_bold, next_code) {
                (Some(b), c) if c.is_none_or(|c| b < c) => {
                    if b > 0 {
                        append_span(&mut job, &rest[..b], size, bold_line, false, ink, code_bg);
                    }
                    let after = &rest[b + 2..];
                    if let Some(end) = after.find("**") {
                        append_span(&mut job, &after[..end], size, true, false, ink, code_bg);
                        rest = &after[end + 2..];
                    } else {
                        append_span(&mut job, "**", size, bold_line, false, ink, code_bg);
                        rest = after;
                    }
                }
                (_, Some(c)) => {
                    if c > 0 {
                        append_span(&mut job, &rest[..c], size, bold_line, false, ink, code_bg);
                    }
                    let after = &rest[c + 1..];
                    if let Some(end) = after.find('`') {
                        append_span(&mut job, &after[..end], 13.0, false, true, ink, code_bg);
                        rest = &after[end + 1..];
                    } else {
                        append_span(&mut job, "`", size, bold_line, false, ink, code_bg);
                        rest = after;
                    }
                }
                _ => {
                    append_span(&mut job, rest, size, bold_line, false, ink, code_bg);
                    break;
                }
            }
        }
        ui.label(job);
    }
    if in_code && !code_buf.is_empty() {
        Frame::new()
            .fill(code_bg)
            .corner_radius(6)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.label(RichText::new(code_buf.trim_end()).monospace().size(13.0).color(ink));
            });
    }
}

fn append_span(
    job: &mut egui::text::LayoutJob,
    text: &str,
    size: f32,
    bold: bool,
    code: bool,
    ink: Color32,
    code_bg: Color32,
) {
    let mut fmt = egui::TextFormat {
        font_id: if code {
            FontId::monospace(size)
        } else {
            FontId::proportional(size)
        },
        color: ink,
        ..Default::default()
    };
    if code {
        fmt.background = code_bg;
    }
    if bold {
        fmt.extra_letter_spacing = 0.2;
        fmt.color = ink;
    }
    job.append(text, 0.0, fmt);
}
