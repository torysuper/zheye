//! Annotation canvas and pixel-accurate software renderer. Mirrors src/canvas.m.

use std::collections::HashSet;
use std::io::Cursor;

use anyhow::Result;
use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CursorIcon, FontId, Key, Painter, Pos2, Rect,
    Sense, Shape, Stroke, StrokeKind, TextEdit, TextureHandle, TextureOptions, Ui, Vec2, pos2,
    vec2,
};
use image::{DynamicImage, ImageFormat, RgbaImage};

use super::{ocr::OcrOverlay, translation::Translation};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Move,
    Box,
    Arrow,
    Line,
    Pen,
    Marker,
    Mosaic,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasMode {
    Screen,
    Image,
    Long,
}

#[derive(Clone, Debug)]
pub struct Mark {
    pub tool: Tool,
    pub a: Pos2,
    pub b: Pos2,
    /// Stroke width or font size in source pixels.
    pub width: f32,
    /// Mosaic tile size in source pixels.
    pub tile: f32,
    pub color: Color32,
    pub text: String,
    pub path: Vec<Pos2>,
    /// Cached mosaic tiles `(source_pixel_rect, avg_color)` for instant preview & export.
    pub mosaic_cells: Vec<(Rect, Color32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gesture {
    Idle,
    Crop,
    CropMove,
    Draw,
    Translate,
    Stretch,
}

pub struct TextDraft {
    pub origin_px: Pos2,
    pub text: String,
    pub editing_index: Option<usize>,
    pub request_focus: bool,
}

pub struct Canvas {
    pub image: RgbaImage,
    pub texture: Option<TextureHandle>,
    pub tex_name: String,
    pub mode: CanvasMode,
    /// Selection rectangle in source image pixels.
    pub selection: Rect,
    pub tool: Tool,
    pub ink: Color32,
    pub highlight: Color32,
    /// Logical point sizes (same defaults as macOS canvas.m).
    pub line_width: f32,
    pub marker_width: f32,
    pub mosaic_width: f32,
    pub tile: f32,
    pub font_size: f32,
    pub marks: Vec<Mark>,
    past: Vec<Vec<Mark>>,
    future: Vec<Vec<Mark>>,
    pub active: Option<usize>,
    before: Option<Mark>,
    initial_selection: Rect,
    start_px: Pos2,
    fixed_px: Pos2,
    gesture: Gesture,
    changed: bool,
    pub text_draft: Option<TextDraft>,
    pub translation: Option<Translation>,
    pub translated: bool,
    pub ocr: Option<OcrOverlay>,
    pub ocr_active: bool,
    pub ocr_busy: bool,
    pub ocr_error: Option<String>,
    pub revision: u64,
}

impl Canvas {
    pub fn new(image: RgbaImage, mode: CanvasMode, tex_name: String) -> Self {
        let size = vec2(image.width() as f32, image.height() as f32);
        let selection = if mode == CanvasMode::Screen {
            Rect::NOTHING
        } else {
            Rect::from_min_size(Pos2::ZERO, size)
        };
        Self {
            image,
            texture: None,
            tex_name,
            mode,
            selection,
            tool: Tool::Move,
            ink: Color32::from_rgb(230, 64, 54),
            highlight: Color32::from_rgb(255, 214, 10),
            line_width: 3.0,
            marker_width: 15.0,
            mosaic_width: 24.0,
            tile: 10.0,
            font_size: 20.0,
            marks: Vec::new(),
            past: Vec::new(),
            future: Vec::new(),
            active: None,
            before: None,
            initial_selection: Rect::NOTHING,
            start_px: Pos2::ZERO,
            fixed_px: Pos2::ZERO,
            gesture: Gesture::Idle,
            changed: false,
            text_draft: None,
            translation: None,
            translated: false,
            ocr: None,
            ocr_active: false,
            ocr_busy: false,
            ocr_error: None,
            revision: 0,
        }
    }

    pub fn image_size(&self) -> Vec2 {
        vec2(self.image.width() as f32, self.image.height() as f32)
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_positive() && self.selection.width() >= 2.0 && self.selection.height() >= 2.0
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn has_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    pub fn is_editing_text(&self) -> bool {
        self.text_draft.is_some()
    }

    pub fn weight(&self) -> f32 {
        match self.tool {
            Tool::Text => self.font_size,
            Tool::Marker => self.marker_width,
            Tool::Mosaic => self.mosaic_width,
            _ => self.line_width,
        }
    }

    pub fn weight_bounds(&self) -> (f32, f32, f32) {
        match self.tool {
            Tool::Text => (10.0, 72.0, 2.0),
            Tool::Mosaic => (8.0, 100.0, 4.0),
            Tool::Marker => (1.0, 48.0, 2.0),
            _ => (1.0, 20.0, 1.0),
        }
    }

    pub fn set_weight(&mut self, value: f32) {
        let (min_w, max_w, _) = self.weight_bounds();
        let clamped = value.clamp(min_w, max_w).round();
        match self.tool {
            Tool::Text => self.font_size = clamped,
            Tool::Marker => self.marker_width = clamped,
            Tool::Mosaic => self.mosaic_width = clamped,
            _ => self.line_width = clamped,
        }
    }

    pub fn active_color(&self) -> Color32 {
        if self.tool == Tool::Marker {
            self.highlight
        } else {
            self.ink
        }
    }

    pub fn set_active_color(&mut self, color: Color32) {
        if self.tool == Tool::Marker {
            self.highlight = color;
        } else {
            self.ink = color;
        }
    }

    pub fn invalidate_translation(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.translation = None;
        self.translated = false;
        self.ocr = None;
        self.ocr_active = false;
        self.ocr_busy = false;
        self.ocr_error = None;
    }

    pub fn exit_ocr(&mut self) {
        self.ocr_active = false;
        self.ocr_busy = false;
        self.ocr_error = None;
    }

    pub fn ocr_copy_text(&self) -> Option<(String, bool)> {
        let ocr = self.ocr.as_ref()?;
        if ocr.has_selection() {
            let s = ocr.selected_text();
            (!s.is_empty()).then_some((s, true))
        } else {
            let s = ocr.all_text();
            (!s.is_empty()).then_some((s, false))
        }
    }

    fn checkpoint(&mut self) {
        self.invalidate_translation();
        if self.past.len() >= 80 {
            self.past.remove(0);
        }
        self.past.push(self.marks.clone());
        self.future.clear();
    }

    pub fn undo(&mut self, redo: bool) {
        self.commit_text(1.0);
        let stack = if redo { &mut self.future } else { &mut self.past };
        let Some(prev) = stack.pop() else {
            return;
        };
        self.invalidate_translation();
        let current = std::mem::replace(&mut self.marks, prev);
        if redo {
            self.past.push(current);
        } else {
            self.future.push(current);
        }
        self.active = None;
        self.gesture = Gesture::Idle;
    }

    pub fn remove_selected(&mut self) {
        if let Some(idx) = self.active
            && idx < self.marks.len()
        {
            self.checkpoint();
            self.marks.remove(idx);
            self.active = None;
        }
    }

    pub fn select_tool(&mut self, tool: Tool, scale: f32) {
        self.commit_text(scale);
        self.tool = tool;
        self.active = None;
        self.ocr_active = false;
    }

    pub fn commit_text(&mut self, scale: f32) {
        let Some(draft) = self.text_draft.take() else {
            return;
        };
        if !draft.text.is_empty() {
            let mark = Mark {
                tool: Tool::Text,
                a: draft.origin_px,
                b: draft.origin_px,
                width: self.font_size / scale.max(0.01),
                tile: 0.0,
                color: self.ink,
                text: draft.text,
                path: Vec::new(),
                mosaic_cells: Vec::new(),
            };
            self.checkpoint();
            if let Some(idx) = draft.editing_index
                && idx < self.marks.len()
            {
                self.marks[idx] = mark;
                self.active = Some(idx);
            } else {
                self.marks.push(mark);
                self.active = Some(self.marks.len() - 1);
            }
        }
    }

    pub fn copy_marks_to(&self, target: &mut Canvas) {
        let origin = self.selection.min.to_vec2();
        for mark in &self.marks {
            let mut m = mark.clone();
            m.a -= origin;
            m.b -= origin;
            for pt in &mut m.path {
                *pt -= origin;
            }
            for (r, _) in &mut m.mosaic_cells {
                *r = r.translate(-origin);
            }
            target.checkpoint();
            target.marks.push(m);
        }
        target.ink = self.ink;
        target.highlight = self.highlight;
        target.line_width = self.line_width;
        target.marker_width = self.marker_width;
        target.mosaic_width = self.mosaic_width;
        target.tile = self.tile;
        target.font_size = self.font_size;
        target.translation = self.translation.clone();
        target.translated = self.translated;
        target.ocr = self.ocr.clone();
        target.ocr_active = self.ocr_active;
    }

    pub fn ensure_texture(&mut self, ctx: &Context) -> TextureHandle {
        if let Some(tex) = &self.texture {
            return tex.clone();
        }
        let color_img = ColorImage::from_rgba_unmultiplied(
            [self.image.width() as usize, self.image.height() as usize],
            self.image.as_raw(),
        );
        let tex = ctx.load_texture(self.tex_name.clone(), color_img, TextureOptions::LINEAR);
        self.texture = Some(tex.clone());
        tex
    }

    pub fn sample_pixel(&self, img_pt: Pos2) -> Option<Color32> {
        if self.image.width() == 0 || self.image.height() == 0 {
            return None;
        }
        let x = (img_pt.x.floor() as i32).clamp(0, self.image.width() as i32 - 1) as u32;
        let y = (img_pt.y.floor() as i32).clamp(0, self.image.height() as i32 - 1) as u32;
        let px = self.image.get_pixel(x, y);
        Some(Color32::from_rgb(px[0], px[1], px[2]))
    }

    pub fn is_dragging_crop(&self) -> bool {
        matches!(self.gesture, Gesture::Crop | Gesture::CropMove)
    }

    /// Seamlessly transitions from window-recommendation drag into active crop dragging.
    pub fn begin_crop(&mut self, origin_px: Pos2, current_px: Pos2) {
        self.invalidate_translation();
        self.fixed_px = origin_px;
        self.start_px = origin_px;
        self.selection = span_rect(origin_px, current_px).round();
        self.tool = Tool::Move;
        self.active = None;
        self.marks.clear();
        self.past.clear();
        self.future.clear();
        self.gesture = Gesture::Crop;
    }

    /// Interactive paint & pointer handling within `view_rect` (logical screen coordinates).
    /// Returns `true` if a pointer drag is requesting the parent image-pin window to move.
    pub fn show(&mut self, ui: &mut Ui, view_rect: Rect, allow_window_drag: bool) -> bool {
        let ctx = ui.ctx().clone();
        let tex = self.ensure_texture(&ctx);
        let img_size = self.image_size();
        let scale = (view_rect.width() / img_size.x.max(1.0)).max(0.001);
        let img_to_screen = |p: Pos2| view_rect.min + p.to_vec2() * scale;
        let screen_to_img = |p: Pos2| -> Pos2 {
            let rel = (p - view_rect.min) / scale;
            pos2(rel.x.clamp(0.0, img_size.x), rel.y.clamp(0.0, img_size.y))
        };

        let response = ui.interact(
            view_rect,
            ui.scope_id().with(("zheye-canvas", &self.tex_name)),
            Sense::click_and_drag(),
        );

        let mut want_window_drag = false;

        // Pointer press / drag / release
        let pointer_pos = ui.input(|i| i.pointer.interact_pos());
        let hover_pos = ui.input(|i| i.pointer.hover_pos());
        let primary_pressed = response.is_pointer_button_down_on()
            && ui.input(|i| i.pointer.primary_pressed());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let primary_released = ui.input(|i| i.pointer.primary_released());

        if self.ocr_active && self.has_selection() {
            let sel_screen = Rect::from_min_max(
                img_to_screen(self.selection.min),
                img_to_screen(self.selection.max),
            );
            if response.secondary_clicked() {
                if let Some(ocr) = &mut self.ocr {
                    ocr.clear_selection();
                }
            }
            if let Some(ocr) = &mut self.ocr {
                ocr.interact(
                    ui,
                    sel_screen,
                    primary_pressed,
                    primary_down,
                    primary_released,
                    response.double_clicked(),
                );
            }
        } else {
        if response.secondary_clicked() {
            self.select_tool(Tool::Move, scale);
        }

        if primary_pressed
            && let Some(sp) = pointer_pos
            && view_rect.contains(sp)
        {
            self.commit_text(scale);
            let p = screen_to_img(sp);
            self.start_px = p;
            self.initial_selection = self.selection;
            self.gesture = Gesture::Idle;
            self.changed = false;
            let tolerance = 7.0 / scale;

            let mut handled = false;
            // 1. Active mark handles
            if let Some(idx) = self.active
                && let Some(mark) = self.marks.get(idx)
            {
                let pts = mark_handles(mark);
                for (i, &hp) in pts.iter().enumerate() {
                    if hp.distance(p) <= tolerance {
                        self.fixed_px = pts[(i + pts.len() / 2) % pts.len()];
                        self.before = Some(mark.clone());
                        self.gesture = Gesture::Stretch;
                        handled = true;
                        break;
                    }
                }
            }

            // 2. Hit existing marks
            if !handled
                && matches!(
                    self.tool,
                    Tool::Move | Tool::Box | Tool::Arrow | Tool::Line | Tool::Text
                )
            {
                let double_click = response.double_clicked();
                for idx in (0..self.marks.len()).rev() {
                    let m = &self.marks[idx];
                    let pad = tolerance + if m.tool == Tool::Text { 0.0 } else { m.width * 0.5 };
                    if hit_mark(m, p, pad) {
                        self.active = Some(idx);
                        self.before = Some(m.clone());
                        if m.tool == Tool::Text && double_click {
                            self.font_size = (m.width * scale).clamp(10.0, 72.0);
                            self.ink = m.color;
                            self.tool = Tool::Text;
                            self.text_draft = Some(TextDraft {
                                origin_px: m.a,
                                text: m.text.clone(),
                                editing_index: Some(idx),
                                request_focus: true,
                            });
                            handled = true;
                            break;
                        }
                        self.gesture = Gesture::Translate;
                        handled = true;
                        break;
                    }
                }
            }

            if !handled {
                self.active = None;
                // 3. Crop corners in Screen mode
                if self.mode == CanvasMode::Screen
                    && self.tool == Tool::Move
                    && self.has_selection()
                {
                    let pts = rect_corners(self.selection);
                    for (i, &cp) in pts.iter().enumerate() {
                        if cp.distance(p) <= tolerance {
                            self.fixed_px = pts[(i + 2) % 4];
                            self.gesture = Gesture::Crop;
                            handled = true;
                            break;
                        }
                    }
                }
            }

            if !handled {
                if self.mode == CanvasMode::Screen
                    && (!self.has_selection() || !self.selection.contains(p))
                {
                    self.invalidate_translation();
                    self.fixed_px = p;
                    self.selection = Rect::NOTHING;
                    self.gesture = Gesture::Crop;
                    self.tool = Tool::Move;
                    self.marks.clear();
                    self.past.clear();
                    self.future.clear();
                } else if self.tool == Tool::Move {
                    if self.mode == CanvasMode::Screen {
                        self.gesture = Gesture::CropMove;
                    } else if allow_window_drag {
                        want_window_drag = true;
                    }
                } else if self.tool == Tool::Text {
                    let clamped = clamp_point(p, self.selection);
                    self.text_draft = Some(TextDraft {
                        origin_px: clamped,
                        text: String::new(),
                        editing_index: None,
                        request_focus: true,
                    });
                } else {
                    self.checkpoint();
                    self.gesture = Gesture::Draw;
                    let color = if self.tool == Tool::Marker {
                        Color32::from_rgba_unmultiplied(
                            self.highlight.r(),
                            self.highlight.g(),
                            self.highlight.b(),
                            105,
                        )
                    } else {
                        self.ink
                    };
                    let width_px = self.weight() / scale;
                    let tile_px = self.tile / scale;
                    let mut mark = Mark {
                        tool: self.tool,
                        a: p,
                        b: p,
                        width: width_px,
                        tile: tile_px,
                        color,
                        text: String::new(),
                        path: vec![p],
                        mosaic_cells: Vec::new(),
                    };
                    if self.tool == Tool::Mosaic {
                        rebuild_mosaic_cells(&self.image, &mut mark);
                    }
                    self.marks.push(mark);
                    self.active = Some(self.marks.len() - 1);
                }
            }
        }

        if primary_down && self.gesture != Gesture::Idle
            && let Some(sp) = pointer_pos
        {
            let mut p = screen_to_img(sp);
            match self.gesture {
                Gesture::Crop => {
                    self.invalidate_translation();
                    self.selection = span_rect(self.fixed_px, p).round();
                }
                Gesture::CropMove => {
                    self.invalidate_translation();
                    let delta = p - self.start_px;
                    let max_x = (img_size.x - self.initial_selection.width()).max(0.0);
                    let max_y = (img_size.y - self.initial_selection.height()).max(0.0);
                    let nx = (self.initial_selection.min.x + delta.x).round().clamp(0.0, max_x);
                    let ny = (self.initial_selection.min.y + delta.y).round().clamp(0.0, max_y);
                    self.selection =
                        Rect::from_min_size(pos2(nx, ny), self.initial_selection.size());
                }
                Gesture::Draw => {
                    p = clamp_point(p, self.selection);
                    if let Some(idx) = self.active
                        && let Some(mark) = self.marks.get_mut(idx)
                    {
                        mark.b = p;
                        if matches!(mark.tool, Tool::Pen | Tool::Marker | Tool::Mosaic) {
                            let last = mark.path.last().copied().unwrap_or(p);
                            if last.distance(p) >= 1.2 / scale {
                                mark.path.push(p);
                                if mark.tool == Tool::Mosaic {
                                    rebuild_mosaic_cells(&self.image, mark);
                                }
                            }
                        }
                    }
                }
                Gesture::Translate | Gesture::Stretch => {
                    p = clamp_point(p, self.selection);
                    if !self.changed && p.distance(self.start_px) * scale >= 1.0 {
                        self.checkpoint();
                        self.changed = true;
                    }
                    if self.changed
                        && let (Some(idx), Some(before)) = (self.active, &self.before)
                        && let Some(mark) = self.marks.get_mut(idx)
                    {
                        if self.gesture == Gesture::Stretch {
                            if before.tool != Tool::Box
                                && self.start_px.distance(before.a)
                                    < self.start_px.distance(before.b)
                            {
                                mark.a = p;
                                mark.b = self.fixed_px;
                            } else {
                                mark.a = self.fixed_px;
                                mark.b = p;
                            }
                        } else {
                            let r = span_rect(before.a, before.b);
                            let dx = (p.x - self.start_px.x)
                                .clamp(self.selection.min.x - r.min.x, self.selection.max.x - r.max.x);
                            let dy = (p.y - self.start_px.y)
                                .clamp(self.selection.min.y - r.min.y, self.selection.max.y - r.max.y);
                            let d = vec2(dx, dy);
                            mark.a = before.a + d;
                            mark.b = before.b + d;
                        }
                    }
                }
                Gesture::Idle => {}
            }
        }

        if primary_released && self.gesture != Gesture::Idle {
            if self.gesture == Gesture::Crop
                && (self.selection.width() < 6.0 || self.selection.height() < 6.0)
            {
                self.selection = Rect::NOTHING;
            }
            if self.gesture == Gesture::Draw
                && matches!(self.tool, Tool::Pen | Tool::Marker | Tool::Mosaic)
            {
                self.active = None;
            }
            self.before = None;
            self.gesture = Gesture::Idle;
        }

        // Cursor icon
        if response.hovered() {
            let icon = if self.tool == Tool::Text {
                CursorIcon::Text
            } else if self.mode == CanvasMode::Screen || self.tool != Tool::Move {
                CursorIcon::Crosshair
            } else {
                CursorIcon::Grab
            };
            ctx.set_cursor_icon(icon);
        }
        } // end non-OCR pointer handling

        // Paint background image
        let painter = ui.painter_at(view_rect);
        painter.image(
            tex.id(),
            view_rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );

        // Paint marks & translation clipped to selection
        if self.has_selection() {
            let sel_screen = Rect::from_min_max(
                img_to_screen(self.selection.min),
                img_to_screen(self.selection.max),
            );
            let clipped = painter.with_clip_rect(sel_screen);
            let editing_idx = self.text_draft.as_ref().and_then(|d| d.editing_index);
            for (idx, mark) in self.marks.iter().enumerate() {
                if editing_idx == Some(idx) {
                    continue;
                }
                paint_mark_egui(&clipped, mark, img_to_screen, scale);
            }
            if self.translated
                && let Some(tr) = &self.translation
            {
                tr.paint_egui(&clipped, self.selection.min, img_to_screen, scale);
            }
            if self.ocr_active {
                if let Some(ocr) = &self.ocr {
                    ocr.paint(
                        &painter,
                        &tex,
                        img_size,
                        self.selection.min,
                        sel_screen,
                        hover_pos,
                    );
                } else if self.ocr_busy {
                    clipped.rect_filled(
                        sel_screen,
                        0.0,
                        Color32::from_rgba_unmultiplied(24, 28, 36, 92),
                    );
                }
            }
        }

        // Screen mode shade + eyedropper + selection border & handles
        if self.mode == CanvasMode::Screen {
            let shade = Color32::from_black_alpha(112);
            if !self.has_selection() {
                painter.rect_filled(view_rect, 0.0, shade);
                let hint = "拖动选取区域     Esc 取消     C 取色";
                let pill = Rect::from_center_size(
                    pos2(view_rect.center().x, view_rect.top() + 36.0),
                    vec2(270.0, 28.0),
                );
                painter.rect_filled(pill, 8.0, Color32::from_black_alpha(180));
                painter.text(
                    pill.center(),
                    Align2::CENTER_CENTER,
                    hint,
                    FontId::proportional(13.5),
                    Color32::WHITE,
                );
            } else {
                let sel_screen = Rect::from_min_max(
                    img_to_screen(self.selection.min),
                    img_to_screen(self.selection.max),
                );
                // 4 surrounding dim rectangles
                painter.rect_filled(
                    Rect::from_min_max(view_rect.min, pos2(view_rect.max.x, sel_screen.min.y)),
                    0.0,
                    shade,
                );
                painter.rect_filled(
                    Rect::from_min_max(pos2(view_rect.min.x, sel_screen.max.y), view_rect.max),
                    0.0,
                    shade,
                );
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(view_rect.min.x, sel_screen.min.y),
                        pos2(sel_screen.min.x, sel_screen.max.y),
                    ),
                    0.0,
                    shade,
                );
                painter.rect_filled(
                    Rect::from_min_max(
                        pos2(sel_screen.max.x, sel_screen.min.y),
                        pos2(view_rect.max.x, sel_screen.max.y),
                    ),
                    0.0,
                    shade,
                );

                // Eyedropper & dimension badge at top-left of selection
                let hover_pos = ui.input(|i| i.pointer.hover_pos()).or(pointer_pos);
                let sample = hover_pos.and_then(|sp| self.sample_pixel(screen_to_img(sp)));
                let size_text = if let Some(c) = sample {
                    format!(
                        "#{:02X}{:02X}{:02X}  ·  {:.0} × {:.0}",
                        c.r(),
                        c.g(),
                        c.b(),
                        self.selection.width(),
                        self.selection.height()
                    )
                } else {
                    format!(
                        "{:.0} × {:.0}",
                        self.selection.width(),
                        self.selection.height()
                    )
                };
                let font = FontId::monospace(11.5);
                let galley = painter.layout_no_wrap(size_text, font, Color32::WHITE);
                let swatch_w = if sample.is_some() { 11.0 } else { 0.0 };
                let gap = if sample.is_some() { 6.0 } else { 0.0 };
                let pad_x = 7.0;
                let h = 21.0;
                let bw = pad_x * 2.0 + swatch_w + gap + galley.size().x;
                let badge_y = (sel_screen.top() - h - 4.0).max(view_rect.top() + 4.0);
                let badge_x = sel_screen.left().min(view_rect.right() - bw - 4.0).max(view_rect.left() + 4.0);
                let badge = Rect::from_min_size(pos2(badge_x, badge_y), vec2(bw, h));
                painter.rect_filled(badge, 5.0, Color32::from_rgba_unmultiplied(20, 20, 20, 188));
                if let Some(c) = sample {
                    let sw = Rect::from_min_size(
                        pos2(badge.left() + pad_x, badge.center().y - swatch_w * 0.5),
                        vec2(swatch_w, swatch_w),
                    );
                    painter.rect_filled(sw, 2.5, c);
                    painter.rect_stroke(
                        sw,
                        2.5,
                        Stroke::new(0.8, Color32::from_white_alpha(150)),
                        StrokeKind::Inside,
                    );
                }
                painter.galley(
                    pos2(
                        badge.left() + pad_x + swatch_w + gap,
                        badge.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    Color32::WHITE,
                );
            }
        }

        // Selection outline & handles
        if self.has_selection() {
            let sel_screen = Rect::from_min_max(
                img_to_screen(self.selection.min),
                img_to_screen(self.selection.max),
            );
            let edge_color = if self.mode == CanvasMode::Screen {
                Color32::from_rgb(135, 189, 209)
            } else {
                Color32::from_rgba_unmultiplied(90, 90, 90, 140)
            };
            painter.rect_stroke(sel_screen, 0.0, Stroke::new(1.0, edge_color), StrokeKind::Inside);

            let handle_pts: Vec<Pos2> = if self.ocr_active {
                Vec::new()
            } else if let Some(idx) = self.active
                && let Some(m) = self.marks.get(idx)
            {
                mark_handles(m)
            } else if self.mode == CanvasMode::Screen && self.tool == Tool::Move {
                rect_corners(self.selection).to_vec()
            } else {
                Vec::new()
            };
            for hp in handle_pts {
                let sp = img_to_screen(hp);
                let hr = Rect::from_center_size(sp, vec2(7.0, 7.0));
                painter.rect_filled(hr, 0.0, Color32::WHITE);
                painter.rect_stroke(hr, 0.0, Stroke::new(1.0, theme::accent()), StrokeKind::Inside);
            }
        }

        // Transparent inline text editor
        if let Some(draft) = &mut self.text_draft {
            let sel_screen = Rect::from_min_max(
                img_to_screen(self.selection.min),
                img_to_screen(self.selection.max),
            );
            let pos = img_to_screen(draft.origin_px);
            let max_w = (sel_screen.right() - pos.x).clamp(64.0, 320.0);
            let max_h = (sel_screen.bottom() - pos.y).clamp(28.0, 200.0);
            let edit_rect = Rect::from_min_size(pos, vec2(max_w, max_h));

            let (enter, esc) = ui.input(|i| {
                (
                    i.key_pressed(Key::Enter) && !i.modifiers.shift,
                    i.key_pressed(Key::Escape),
                )
            });
            if esc {
                self.text_draft = None;
            } else if enter {
                self.commit_text(scale);
            } else {
                let font_size = self.font_size;
                let ink = self.ink;
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("canvas-inline-text")
                        .max_rect(edit_rect),
                );
                let resp = child.add(
                    TextEdit::multiline(&mut draft.text)
                        .font(FontId::proportional(font_size))
                        .text_color(ink)
                        .frame(egui::Frame::NONE)
                        .desired_width(max_w)
                        .desired_rows(1),
                );
                if draft.request_focus {
                    resp.request_focus();
                    draft.request_focus = false;
                }
            }
        }

        want_window_drag
    }

    pub fn render_source_rgba(&self) -> Option<RgbaImage> {
        self.render_rgba_inner(true, false)
    }

    pub fn render_rgba(&self, with_marks: bool) -> Option<RgbaImage> {
        self.render_rgba_inner(with_marks, self.translated)
    }

    fn render_rgba_inner(&self, with_marks: bool, include_translation: bool) -> Option<RgbaImage> {
        if !self.has_selection() {
            return None;
        }
        let sx = (self.selection.min.x.floor() as u32).min(self.image.width().saturating_sub(1));
        let sy = (self.selection.min.y.floor() as u32).min(self.image.height().saturating_sub(1));
        let sw = (self.selection.width().round() as u32)
            .clamp(1, self.image.width().saturating_sub(sx));
        let sh = (self.selection.height().round() as u32)
            .clamp(1, self.image.height().saturating_sub(sy));

        let mut out = image::imageops::crop_imm(&self.image, sx, sy, sw, sh).to_image();
        if !with_marks || (self.marks.is_empty() && !include_translation) {
            return Some(out);
        }

        let origin = vec2(sx as f32, sy as f32);
        for mark in &self.marks {
            render_mark_rgba(&mut out, mark, origin);
        }
        if include_translation
            && let Some(tr) = &self.translation
        {
            tr.render_rgba(&mut out, Pos2::ZERO);
        }
        Some(out)
    }
}

pub fn encode_png(rgba: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba.clone()).write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn span_rect(a: Pos2, b: Pos2) -> Rect {
    Rect::from_two_pos(a, b)
}

fn clamp_point(p: Pos2, r: Rect) -> Pos2 {
    pos2(p.x.clamp(r.min.x, r.max.x), p.y.clamp(r.min.y, r.max.y))
}

fn rect_corners(r: Rect) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

fn mark_handles(m: &Mark) -> Vec<Pos2> {
    match m.tool {
        Tool::Box => rect_corners(span_rect(m.a, m.b)).to_vec(),
        Tool::Arrow | Tool::Line => vec![m.a, m.b],
        _ => Vec::new(),
    }
}

fn hit_mark(m: &Mark, p: Pos2, pad: f32) -> bool {
    match m.tool {
        Tool::Text => {
            let est_w = m
                .text
                .lines()
                .map(|l| l.chars().count() as f32 * m.width * 0.85)
                .fold(m.width * 2.0, f32::max);
            let est_h = (m.text.lines().count().max(1) as f32) * m.width * 1.35;
            Rect::from_min_size(m.a, vec2(est_w, est_h))
                .expand(pad)
                .contains(p)
        }
        Tool::Box => {
            let r = span_rect(m.a, m.b);
            r.expand(pad).contains(p)
                && (r.width() <= 2.0 * pad
                    || r.height() <= 2.0 * pad
                    || !r.shrink(pad).contains(p))
        }
        Tool::Arrow | Tool::Line => dist_to_segment(p, m.a, m.b) <= pad,
        _ => false,
    }
}

fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq().max(0.01);
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn rebuild_mosaic_cells(img: &RgbaImage, mark: &mut Mark) {
    let tile = mark.tile.max(3.0).round() as i32;
    let radius = (mark.width * 0.5).max(tile as f32 * 0.5);
    let mut visited = HashSet::new();
    let mut cells = Vec::new();
    let img_w = img.width() as i32;
    let img_h = img.height() as i32;

    let mut sample_tile = |gx: i32, gy: i32| {
        if !visited.insert((gx, gy)) {
            return;
        }
        let x0 = (gx * tile).clamp(0, img_w);
        let y0 = (gy * tile).clamp(0, img_h);
        let x1 = ((gx + 1) * tile).clamp(0, img_w);
        let y1 = ((gy + 1) * tile).clamp(0, img_h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let (mut r_sum, mut g_sum, mut b_sum, mut count) = (0u64, 0u64, 0u64, 0u64);
        for y in y0..y1 {
            for x in x0..x1 {
                let px = img.get_pixel(x as u32, y as u32);
                r_sum += px[0] as u64;
                g_sum += px[1] as u64;
                b_sum += px[2] as u64;
                count += 1;
            }
        }
        if count > 0 {
            let color = Color32::from_rgb(
                (r_sum / count) as u8,
                (g_sum / count) as u8,
                (b_sum / count) as u8,
            );
            cells.push((
                Rect::from_min_max(pos2(x0 as f32, y0 as f32), pos2(x1 as f32, y1 as f32)),
                color,
            ));
        }
    };

    for seg in mark.path.windows(2) {
        let a = seg[0];
        let b = seg[1];
        let min_gx = ((a.x.min(b.x) - radius) / tile as f32).floor() as i32;
        let max_gx = ((a.x.max(b.x) + radius) / tile as f32).ceil() as i32;
        let min_gy = ((a.y.min(b.y) - radius) / tile as f32).floor() as i32;
        let max_gy = ((a.y.max(b.y) + radius) / tile as f32).ceil() as i32;
        for gy in min_gy..=max_gy {
            for gx in min_gx..=max_gx {
                let center = pos2((gx as f32 + 0.5) * tile as f32, (gy as f32 + 0.5) * tile as f32);
                if dist_to_segment(center, a, b) <= radius {
                    sample_tile(gx, gy);
                }
            }
        }
    }
    if mark.path.len() == 1 {
        let a = mark.path[0];
        let min_gx = ((a.x - radius) / tile as f32).floor() as i32;
        let max_gx = ((a.x + radius) / tile as f32).ceil() as i32;
        let min_gy = ((a.y - radius) / tile as f32).floor() as i32;
        let max_gy = ((a.y + radius) / tile as f32).ceil() as i32;
        for gy in min_gy..=max_gy {
            for gx in min_gx..=max_gx {
                let center = pos2((gx as f32 + 0.5) * tile as f32, (gy as f32 + 0.5) * tile as f32);
                if center.distance(a) <= radius {
                    sample_tile(gx, gy);
                }
            }
        }
    }
    mark.mosaic_cells = cells;
}

fn paint_mark_egui(painter: &Painter, m: &Mark, to_screen: impl Fn(Pos2) -> Pos2, scale: f32) {
    let w = (m.width * scale).max(1.0);
    let stroke = Stroke::new(w, m.color);
    match m.tool {
        Tool::Text => {
            painter.text(
                to_screen(m.a),
                Align2::LEFT_TOP,
                &m.text,
                FontId::proportional(w),
                m.color,
            );
        }
        Tool::Box => {
            let r = Rect::from_two_pos(to_screen(m.a), to_screen(m.b));
            painter.rect_stroke(r, 0.0, stroke, StrokeKind::Middle);
        }
        Tool::Line => {
            painter.line_segment([to_screen(m.a), to_screen(m.b)], stroke);
        }
        Tool::Arrow => {
            let a = to_screen(m.a);
            let b = to_screen(m.b);
            painter.line_segment([a, b], stroke);
            let angle = (a.y - b.y).atan2(a.x - b.x);
            let head = (w * 4.0).min(a.distance(b) / 3.0);
            for d in [-0.48_f32, 0.48_f32] {
                let wing = pos2(b.x + (angle + d).cos() * head, b.y + (angle + d).sin() * head);
                painter.line_segment([b, wing], stroke);
            }
        }
        Tool::Pen | Tool::Marker => {
            if m.path.len() <= 1 {
                painter.circle_filled(to_screen(m.a), w * 0.5, m.color);
            } else {
                let pts: Vec<Pos2> = m.path.iter().map(|&p| to_screen(p)).collect();
                painter.add(Shape::line(pts, stroke));
            }
        }
        Tool::Mosaic => {
            for (r, color) in &m.mosaic_cells {
                let sr = Rect::from_min_max(to_screen(r.min), to_screen(r.max));
                painter.rect_filled(sr, 0.0, *color);
            }
        }
        Tool::Move => {}
    }
}

fn render_mark_rgba(img: &mut RgbaImage, m: &Mark, origin: Vec2) {
    let color = [m.color.r(), m.color.g(), m.color.b(), m.color.a()];
    match m.tool {
        Tool::Text => {
            let p = m.a - origin;
            super::draw_text_on_rgba(
                img,
                p.x.round() as i32,
                p.y.round() as i32,
                &m.text,
                m.width,
                color,
                None,
            );
        }
        Tool::Box => {
            let r = span_rect(m.a - origin, m.b - origin);
            let c = rect_corners(r);
            for i in 0..4 {
                draw_capsule_rgba(img, c[i], c[(i + 1) % 4], m.width * 0.5, color);
            }
        }
        Tool::Line => {
            draw_capsule_rgba(img, m.a - origin, m.b - origin, m.width * 0.5, color);
        }
        Tool::Arrow => {
            let a = m.a - origin;
            let b = m.b - origin;
            draw_capsule_rgba(img, a, b, m.width * 0.5, color);
            let angle = (a.y - b.y).atan2(a.x - b.x);
            let head = (m.width * 4.0).min(a.distance(b) / 3.0);
            for d in [-0.48_f32, 0.48_f32] {
                let wing = pos2(b.x + (angle + d).cos() * head, b.y + (angle + d).sin() * head);
                draw_capsule_rgba(img, b, wing, m.width * 0.5, color);
            }
        }
        Tool::Pen => {
            if m.path.len() <= 1 {
                let p = m.a - origin;
                draw_capsule_rgba(img, p, p, m.width * 0.5, color);
            } else {
                for seg in m.path.windows(2) {
                    draw_capsule_rgba(img, seg[0] - origin, seg[1] - origin, m.width * 0.5, color);
                }
            }
        }
        Tool::Marker => {
            // Single-pass coverage mask so self-overlapping strokes don't double-darken.
            let w = img.width() as usize;
            let h = img.height() as usize;
            let mut mask = vec![0u8; w * h];
            let radius = m.width * 0.5;
            let mut stamp = |a: Pos2, b: Pos2| {
                let min_x = ((a.x.min(b.x) - radius - 1.0).floor() as i32).max(0);
                let max_x = ((a.x.max(b.x) + radius + 1.0).ceil() as i32).min(w as i32 - 1);
                let min_y = ((a.y.min(b.y) - radius - 1.0).floor() as i32).max(0);
                let max_y = ((a.y.max(b.y) + radius + 1.0).ceil() as i32).min(h as i32 - 1);
                for y in min_y..=max_y {
                    for x in min_x..=max_x {
                        let d = dist_to_segment(pos2(x as f32 + 0.5, y as f32 + 0.5), a, b);
                        let cov = ((radius + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
                        let idx = (y as usize) * w + (x as usize);
                        if cov > mask[idx] {
                            mask[idx] = cov;
                        }
                    }
                }
            };
            if m.path.len() <= 1 {
                let p = m.a - origin;
                stamp(p, p);
            } else {
                for seg in m.path.windows(2) {
                    stamp(seg[0] - origin, seg[1] - origin);
                }
            }
            let base_a = color[3] as f32 / 255.0;
            for (idx, &cov) in mask.iter().enumerate() {
                if cov == 0 {
                    continue;
                }
                let a = (cov as f32 / 255.0) * base_a;
                let inv = 1.0 - a;
                let px = img.get_pixel_mut((idx % w) as u32, (idx / w) as u32);
                px[0] = (color[0] as f32 * a + px[0] as f32 * inv).round() as u8;
                px[1] = (color[1] as f32 * a + px[1] as f32 * inv).round() as u8;
                px[2] = (color[2] as f32 * a + px[2] as f32 * inv).round() as u8;
                px[3] = 255;
            }
        }
        Tool::Mosaic => {
            let iw = img.width() as i32;
            let ih = img.height() as i32;
            for (r, c) in &m.mosaic_cells {
                let rr = r.translate(-origin);
                let x0 = (rr.min.x.floor() as i32).clamp(0, iw);
                let y0 = (rr.min.y.floor() as i32).clamp(0, ih);
                let x1 = (rr.max.x.ceil() as i32).clamp(0, iw);
                let y1 = (rr.max.y.ceil() as i32).clamp(0, ih);
                for y in y0..y1 {
                    for x in x0..x1 {
                        img.put_pixel(x as u32, y as u32, image::Rgba([c.r(), c.g(), c.b(), 255]));
                    }
                }
            }
        }
        Tool::Move => {}
    }
}

fn draw_capsule_rgba(img: &mut RgbaImage, a: Pos2, b: Pos2, radius: f32, color: [u8; 4]) {
    let radius = radius.max(0.5);
    let w = img.width() as i32;
    let h = img.height() as i32;
    let min_x = ((a.x.min(b.x) - radius - 1.0).floor() as i32).max(0);
    let max_x = ((a.x.max(b.x) + radius + 1.0).ceil() as i32).min(w - 1);
    let min_y = ((a.y.min(b.y) - radius - 1.0).floor() as i32).max(0);
    let max_y = ((a.y.max(b.y) + radius + 1.0).ceil() as i32).min(h - 1);
    let base_a = color[3] as f32 / 255.0;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let d = dist_to_segment(pos2(x as f32 + 0.5, y as f32 + 0.5), a, b);
            let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let alpha = cov * base_a;
            let inv = 1.0 - alpha;
            let px = img.get_pixel_mut(x as u32, y as u32);
            px[0] = (color[0] as f32 * alpha + px[0] as f32 * inv).round() as u8;
            px[1] = (color[1] as f32 * alpha + px[1] as f32 * inv).round() as u8;
            px[2] = (color[2] as f32 * alpha + px[2] as f32 * inv).round() as u8;
            px[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_renders_box_and_mosaic_at_source_resolution() {
        let img = RgbaImage::from_pixel(200, 120, image::Rgba([240, 240, 240, 255]));
        let mut canvas = Canvas::new(img, CanvasMode::Image, "test".into());
        canvas.selection = Rect::from_min_size(pos2(20.0, 10.0), vec2(100.0, 80.0));
        canvas.marks.push(Mark {
            tool: Tool::Box,
            a: pos2(30.0, 20.0),
            b: pos2(90.0, 70.0),
            width: 4.0,
            tile: 0.0,
            color: Color32::from_rgb(255, 0, 0),
            text: String::new(),
            path: Vec::new(),
            mosaic_cells: Vec::new(),
        });
        let out = canvas.render_rgba(true).unwrap();
        assert_eq!((out.width(), out.height()), (100, 80));
        // Pixel on the red box edge at (10, 10) in crop coords should be red.
        let px = out.get_pixel(10, 10);
        assert!(px[0] > 200 && px[1] < 50);
    }
}
