//! Native Windows offline OCR (`Windows.Media.Ocr` via `src/win/ocr.cpp`)
//! and Snipping-Tool style interactive text-selection overlay.

use std::ffi::{CStr, c_char};

use anyhow::{Result, bail};
use eframe::egui::{
    self, Color32, CursorIcon, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, TextureHandle,
    Vec2, epaint::RectShape, pos2, vec2,
};
use image::{RgbaImage, imageops::FilterType};

use crate::json::{self, Value};

unsafe extern "C" {
    fn zheye_win_ocr_max_dimension() -> u32;
    fn zheye_win_ocr_has_cjk() -> i32;
    fn zheye_win_ocr_rgba(
        rgba: *const u8,
        width: u32,
        height: u32,
        out_json: *mut *mut c_char,
        out_error: *mut *mut c_char,
    ) -> i32;
    fn zheye_win_ocr_free(ptr: *mut c_char);
}

#[derive(Clone, Debug)]
pub struct OcrWord {
    pub text: String,
    /// Bounding box in crop-local source pixels (`0..crop_w`, `0..crop_h`).
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub struct OcrLine {
    pub rect: Rect,
    pub words: Vec<OcrWord>,
}

#[derive(Clone, Copy, Debug)]
enum DragMode {
    None,
    /// Reading-order drag anchored at flat word index.
    Linear { anchor: usize },
    /// Marquee rectangle drag in crop-local source pixels.
    Marquee { start: Pos2, current: Pos2 },
}

#[derive(Clone, Debug)]
pub struct OcrOverlay {
    pub crop_size: Vec2,
    pub lines: Vec<OcrLine>,
    /// Merged nearby word clusters on each line for crisp Snipping-Tool style lit cutouts.
    pub cutouts: Vec<Rect>,
    /// Flattened `(line_idx, word_idx)` in reading order.
    pub flat: Vec<(usize, usize)>,
    /// Per-flat-word selection flags.
    pub selected: Vec<bool>,
    /// Engine display label ("OneOCR" or "系统 OCR").
    pub engine_label: &'static str,
    /// Short note if experimental OneOCR fell back to system OCR.
    pub fallback_note: Option<String>,
    drag: DragMode,
}

impl OcrOverlay {
    pub fn from_lines(crop_size: Vec2, mut lines: Vec<OcrLine>) -> Self {
        lines.retain(|l| !l.words.is_empty());
        // Sort lines top-to-bottom, then left-to-right for roughly same baseline.
        lines.sort_by(|a, b| {
            let cy_diff = a.rect.center().y - b.rect.center().y;
            let avg_h = (a.rect.height() + b.rect.height()) * 0.5;
            if cy_diff.abs() < avg_h * 0.45 {
                a.rect.min.x.total_cmp(&b.rect.min.x)
            } else {
                a.rect.min.y.total_cmp(&b.rect.min.y)
            }
        });
        for line in &mut lines {
            line.words
                .sort_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x));
        }

        let mut cutouts = Vec::new();
        let mut flat = Vec::new();
        for (li, line) in lines.iter().enumerate() {
            let line_h = line.rect.height().max(8.0);
            let max_gap = line_h * 1.15;
            let mut cur: Option<Rect> = None;
            for (wi, word) in line.words.iter().enumerate() {
                flat.push((li, wi));
                match cur {
                    Some(prev) if word.rect.min.x - prev.max.x <= max_gap => {
                        cur = Some(prev.union(word.rect));
                    }
                    Some(prev) => {
                        cutouts.push(prev);
                        cur = Some(word.rect);
                    }
                    None => cur = Some(word.rect),
                }
            }
            if let Some(last) = cur {
                cutouts.push(last);
            }
        }
        let selected = vec![false; flat.len()];
        Self {
            crop_size,
            lines,
            cutouts,
            flat,
            selected,
            engine_label: "系统 OCR",
            fallback_note: None,
            drag: DragMode::None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.flat.is_empty()
    }

    pub fn cutout_count(&self) -> usize {
        self.cutouts.len()
    }

    pub fn has_selection(&self) -> bool {
        self.selected.iter().any(|&s| s)
    }

    pub fn clear_selection(&mut self) {
        self.selected.fill(false);
    }

    pub fn select_all(&mut self) {
        self.selected.fill(true);
    }

    pub fn selected_char_count(&self) -> usize {
        self.selected_text().chars().filter(|c| !c.is_whitespace()).count()
    }

    pub fn all_text(&self) -> String {
        let mut out_lines = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            let refs: Vec<&OcrWord> = line.words.iter().collect();
            let joined = join_line_words(&refs);
            if !joined.is_empty() {
                out_lines.push(joined);
            }
        }
        out_lines.join("\n")
    }

    pub fn selected_text(&self) -> String {
        if !self.has_selection() {
            return String::new();
        }
        let mut by_line: Vec<Vec<&OcrWord>> = vec![Vec::new(); self.lines.len()];
        for (&(li, wi), &is_sel) in self.flat.iter().zip(&self.selected) {
            if is_sel {
                by_line[li].push(&self.lines[li].words[wi]);
            }
        }
        let mut out_lines = Vec::new();
        for words in by_line {
            if !words.is_empty() {
                let joined = join_line_words(&words);
                if !joined.is_empty() {
                    out_lines.push(joined);
                }
            }
        }
        out_lines.join("\n")
    }

    fn word_at(&self, crop_px: Pos2, pad: f32) -> Option<usize> {
        for (fi, &(li, wi)) in self.flat.iter().enumerate() {
            if self.lines[li].words[wi].rect.expand(pad).contains(crop_px) {
                return Some(fi);
            }
        }
        None
    }

    fn nearest_word(&self, crop_px: Pos2) -> Option<usize> {
        // Prefer words on the same line first, then closest Euclidean center.
        let mut best: Option<(usize, f32)> = None;
        for (fi, &(li, wi)) in self.flat.iter().enumerate() {
            let r = self.lines[li].words[wi].rect;
            let dx = if crop_px.x < r.min.x {
                r.min.x - crop_px.x
            } else if crop_px.x > r.max.x {
                crop_px.x - r.max.x
            } else {
                0.0
            };
            let dy = if crop_px.y < r.min.y {
                r.min.y - crop_px.y
            } else if crop_px.y > r.max.y {
                crop_px.y - r.max.y
            } else {
                0.0
            };
            // Weight vertical distance higher so horizontal scanning stays on the current line.
            let dist = dx * dx + (dy * 3.0) * (dy * 3.0);
            if best.is_none_or(|(_, d)| dist < d) {
                best = Some((fi, dist));
            }
        }
        best.map(|(fi, _)| fi)
    }

    fn cutout_containing(&self, crop_px: Pos2, pad: f32) -> Option<Rect> {
        self.cutouts
            .iter()
            .copied()
            .find(|r| r.expand(pad).contains(crop_px))
    }

    fn select_range(&mut self, a: usize, b: usize) {
        self.selected.fill(false);
        let lo = a.min(b);
        let hi = a.max(b).min(self.selected.len().saturating_sub(1));
        for flag in &mut self.selected[lo..=hi] {
            *flag = true;
        }
    }

    fn select_in_rect(&mut self, rect: Rect) {
        for (fi, &(li, wi)) in self.flat.iter().enumerate() {
            let wr = self.lines[li].words[wi].rect;
            self.selected[fi] = wr.intersects(rect);
        }
    }

    /// Handles pointer interaction in `crop_screen_rect` (logical screen coordinates).
    /// Returns `true` if the overlay consumed pointer input.
    pub fn interact(
        &mut self,
        ui: &egui::Ui,
        crop_screen_rect: Rect,
        primary_pressed: bool,
        primary_down: bool,
        primary_released: bool,
        double_clicked: bool,
    ) -> bool {
        let sx = (crop_screen_rect.width() / self.crop_size.x.max(1.0)).max(0.001);
        let sy = (crop_screen_rect.height() / self.crop_size.y.max(1.0)).max(0.001);
        let to_crop = |sp: Pos2| -> Pos2 {
            pos2(
                ((sp.x - crop_screen_rect.min.x) / sx).clamp(0.0, self.crop_size.x),
                ((sp.y - crop_screen_rect.min.y) / sy).clamp(0.0, self.crop_size.y),
            )
        };
        let pad_px = 4.0 / sx.min(sy);

        let hover_pos = ui.input(|i| i.pointer.hover_pos());
        let interact_pos = ui.input(|i| i.pointer.interact_pos());

        if let Some(hp) = hover_pos
            && crop_screen_rect.contains(hp)
        {
            let cp = to_crop(hp);
            if matches!(self.drag, DragMode::Linear { .. })
                || self.cutout_containing(cp, pad_px).is_some()
            {
                ui.ctx().set_cursor_icon(CursorIcon::Text);
            } else {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
        }

        if primary_pressed
            && let Some(sp) = interact_pos
            && crop_screen_rect.contains(sp)
        {
            let cp = to_crop(sp);
            if double_clicked && let Some(cut) = self.cutout_containing(cp, pad_px) {
                self.select_in_rect(cut.expand(1.0));
                self.drag = DragMode::None;
                return true;
            }
            if let Some(fi) = self.word_at(cp, pad_px) {
                self.select_range(fi, fi);
                self.drag = DragMode::Linear { anchor: fi };
            } else {
                self.clear_selection();
                self.drag = DragMode::Marquee {
                    start: cp,
                    current: cp,
                };
            }
            return true;
        }

        if primary_down && !matches!(self.drag, DragMode::None) {
            if let Some(sp) = interact_pos {
                let cp = to_crop(sp);
                match self.drag {
                    DragMode::Linear { anchor } => {
                        if let Some(focus) = self.word_at(cp, pad_px).or_else(|| self.nearest_word(cp))
                        {
                            self.select_range(anchor, focus);
                        }
                    }
                    DragMode::Marquee { start, .. } => {
                        self.drag = DragMode::Marquee { start, current: cp };
                        let box_r = Rect::from_two_pos(start, cp);
                        if box_r.width() >= 3.0 || box_r.height() >= 3.0 {
                            self.select_in_rect(box_r);
                        } else {
                            self.clear_selection();
                        }
                    }
                    DragMode::None => {}
                }
            }
            return true;
        }

        if primary_released && !matches!(self.drag, DragMode::None) {
            self.drag = DragMode::None;
            return true;
        }

        false
    }

    /// Paints the Snipping-Tool style dimmed backdrop, lit rounded text cutouts,
    /// hover indicator, blue selection highlights, and active marquee box.
    pub fn paint(
        &self,
        painter: &Painter,
        tex: &TextureHandle,
        full_img_size: Vec2,
        crop_origin_px: Pos2,
        crop_screen_rect: Rect,
        hover_screen_pos: Option<Pos2>,
    ) {
        let sx = (crop_screen_rect.width() / self.crop_size.x.max(1.0)).max(0.001);
        let sy = (crop_screen_rect.height() / self.crop_size.y.max(1.0)).max(0.001);
        let crop_to_screen = |r: Rect| -> Rect {
            Rect::from_min_max(
                pos2(
                    crop_screen_rect.min.x + r.min.x * sx,
                    crop_screen_rect.min.y + r.min.y * sy,
                ),
                pos2(
                    crop_screen_rect.min.x + r.max.x * sx,
                    crop_screen_rect.min.y + r.max.y * sy,
                ),
            )
        };
        let screen_to_uv = |sr: Rect| -> Rect {
            let x0 = (crop_origin_px.x + (sr.min.x - crop_screen_rect.min.x) / sx)
                / full_img_size.x.max(1.0);
            let y0 = (crop_origin_px.y + (sr.min.y - crop_screen_rect.min.y) / sy)
                / full_img_size.y.max(1.0);
            let x1 = (crop_origin_px.x + (sr.max.x - crop_screen_rect.min.x) / sx)
                / full_img_size.x.max(1.0);
            let y1 = (crop_origin_px.y + (sr.max.y - crop_screen_rect.min.y) / sy)
                / full_img_size.y.max(1.0);
            Rect::from_min_max(
                pos2(x0.clamp(0.0, 1.0), y0.clamp(0.0, 1.0)),
                pos2(x1.clamp(0.0, 1.0), y1.clamp(0.0, 1.0)),
            )
        };

        let clipped = painter.with_clip_rect(crop_screen_rect);

        // 1. Dim non-text background (same visual contrast as Windows Snipping Tool).
        clipped.rect_filled(
            crop_screen_rect,
            0.0,
            Color32::from_rgba_unmultiplied(24, 28, 36, 134),
        );

        // 2. Pop out recognized text clusters by re-blitting the original crisp texture with rounded corners.
        for &cut in &self.cutouts {
            let sr = crop_to_screen(cut).expand(3.0).intersect(crop_screen_rect);
            if !sr.is_positive() {
                continue;
            }
            let uv = screen_to_uv(sr);
            clipped.add(Shape::Rect(
                RectShape::filled(sr, 5.0, Color32::WHITE).with_texture(tex.id(), uv),
            ));
            clipped.rect_stroke(
                sr,
                5.0,
                Stroke::new(0.8, Color32::from_rgba_unmultiplied(255, 255, 255, 115)),
                StrokeKind::Inside,
            );
        }

        // 3. Subtle hover tint on hovered cutout/word when idle.
        if matches!(self.drag, DragMode::None)
            && let Some(hp) = hover_screen_pos
            && crop_screen_rect.contains(hp)
        {
            let cp = pos2(
                (hp.x - crop_screen_rect.min.x) / sx,
                (hp.y - crop_screen_rect.min.y) / sy,
            );
            let pad = 4.0 / sx.min(sy);
            if let Some(fi) = self.word_at(cp, pad)
                && !self.selected[fi]
            {
                let (li, wi) = self.flat[fi];
                let sr = crop_to_screen(self.lines[li].words[wi].rect)
                    .expand(1.5)
                    .intersect(crop_screen_rect);
                clipped.rect_filled(sr, 3.0, Color32::from_rgba_unmultiplied(0, 122, 255, 42));
            }
        }

        // 4. Blue text selection highlights (merged per contiguous selected run on each line).
        let sel_fill = Color32::from_rgba_unmultiplied(0, 122, 255, 96);
        let sel_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 122, 255, 190));
        let mut by_line: Vec<Vec<Rect>> = vec![Vec::new(); self.lines.len()];
        for (&(li, wi), &is_sel) in self.flat.iter().zip(&self.selected) {
            if is_sel {
                by_line[li].push(self.lines[li].words[wi].rect);
            }
        }
        for (li, rects) in by_line.into_iter().enumerate() {
            if rects.is_empty() {
                continue;
            }
            let max_gap = self.lines[li].rect.height().max(8.0) * 1.15;
            let mut cur = rects[0];
            for r in rects.into_iter().skip(1) {
                if r.min.x - cur.max.x <= max_gap {
                    cur = cur.union(r);
                } else {
                    let sr = crop_to_screen(cur).expand(2.0).intersect(crop_screen_rect);
                    clipped.rect_filled(sr, 4.0, sel_fill);
                    clipped.rect_stroke(sr, 4.0, sel_stroke, StrokeKind::Inside);
                    cur = r;
                }
            }
            let sr = crop_to_screen(cur).expand(2.0).intersect(crop_screen_rect);
            clipped.rect_filled(sr, 4.0, sel_fill);
            clipped.rect_stroke(sr, 4.0, sel_stroke, StrokeKind::Inside);
        }

        // 5. Marquee selection box when dragging on background.
        if let DragMode::Marquee { start, current } = self.drag {
            let mr = crop_to_screen(Rect::from_two_pos(start, current));
            if mr.width() >= 2.0 || mr.height() >= 2.0 {
                clipped.rect_filled(mr, 3.0, Color32::from_rgba_unmultiplied(0, 122, 255, 34));
                clipped.rect_stroke(
                    mr,
                    3.0,
                    Stroke::new(1.2, Color32::from_rgba_unmultiplied(56, 152, 255, 220)),
                    StrokeKind::Inside,
                );
            }
        }
    }
}

fn is_cjk_or_fullwidth(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

fn is_closing_punct(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '%' | '，' | '。' | '；' | '：'
            | '！' | '？' | '）' | '】' | '》' | '、'
    )
}

fn is_opening_punct(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '（' | '【' | '《')
}

/// Joins words on a single OCR line while removing spurious spaces that Windows OCR
/// inserts between adjacent Chinese/Japanese/Korean characters.
pub fn join_line_words(words: &[&OcrWord]) -> String {
    let mut out = String::new();
    let mut prev: Option<&OcrWord> = None;
    for &w in words {
        let piece = w.text.trim();
        if piece.is_empty() {
            continue;
        }
        if let Some(p) = prev {
            let prev_last = p.text.trim().chars().last();
            let cur_first = piece.chars().next();
            let gap = w.rect.min.x - p.rect.max.x;
            let h = p.rect.height().max(w.rect.height()).max(8.0);
            let big_column_gap = gap > h * 0.9;
            let need_space = if big_column_gap {
                true
            } else if let (Some(a), Some(b)) = (prev_last, cur_first) {
                if is_opening_punct(a) || is_closing_punct(b) {
                    false
                } else if is_cjk_or_fullwidth(a) && is_cjk_or_fullwidth(b) {
                    false
                } else if (is_cjk_or_fullwidth(a) || is_cjk_or_fullwidth(b)) && gap < h * 0.35 {
                    false
                } else {
                    true
                }
            } else {
                true
            };
            if need_space {
                out.push(' ');
            }
        }
        out.push_str(piece);
        prev = Some(w);
    }
    out
}

fn parse_ocr_json(raw: &str, crop_size: Vec2, inv_scale: f32) -> Result<OcrOverlay> {
    let parsed = json::parse(raw).map_err(|e| anyhow::anyhow!("解析 OCR 结果失败：{e}"))?;
    let mut lines = Vec::new();
    if let Some(arr) = parsed.get("lines").and_then(Value::as_array) {
        for line_val in arr {
            let mut words = Vec::new();
            let mut line_rect = Rect::NOTHING;
            if let Some(w_arr) = line_val.get("words").and_then(Value::as_array) {
                for wv in w_arr {
                    let Some(text) = wv.get("text").and_then(Value::as_str) else {
                        continue;
                    };
                    let x = wv.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32 * inv_scale;
                    let y = wv.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32 * inv_scale;
                    let w = wv.get("w").and_then(Value::as_f64).unwrap_or(0.0) as f32 * inv_scale;
                    let h = wv.get("h").and_then(Value::as_f64).unwrap_or(0.0) as f32 * inv_scale;
                    if w <= 0.5 || h <= 0.5 || text.trim().is_empty() {
                        continue;
                    }
                    let rect = Rect::from_min_size(pos2(x, y), vec2(w, h))
                        .intersect(Rect::from_min_size(Pos2::ZERO, crop_size));
                    if !rect.is_positive() {
                        continue;
                    }
                    line_rect = if line_rect.is_positive() {
                        line_rect.union(rect)
                    } else {
                        rect
                    };
                    words.push(OcrWord {
                        text: text.to_owned(),
                        rect,
                    });
                }
            }
            if !words.is_empty() {
                lines.push(OcrLine {
                    rect: line_rect,
                    words,
                });
            }
        }
    }
    Ok(OcrOverlay::from_lines(crop_size, lines))
}

/// Runs native Windows WinRT offline OCR (`Windows.Media.Ocr`) on an RGBA image.
#[cfg(test)]
pub fn recognize_rgba(img: &RgbaImage) -> Result<OcrOverlay> {
    recognize_rgba_winrt(img)
}

/// Runs experimental OneOCR when enabled and available, seamlessly falling back to
/// Windows built-in WinRT OCR if the 3 OneOCR files are missing or fail to initialize.
pub fn recognize_rgba_with_mode(img: &RgbaImage, prefer_oneocr: bool) -> Result<OcrOverlay> {
    if prefer_oneocr {
        match super::oneocr::recognize_rgba(img) {
            Ok(overlay) => return Ok(overlay),
            Err(err) => {
                let mut fallback = recognize_rgba_winrt(img)?;
                fallback.fallback_note = Some(format!("OneOCR 未生效（{err}），已回退系统 OCR"));
                return Ok(fallback);
            }
        }
    }
    recognize_rgba_winrt(img)
}

fn recognize_rgba_winrt(img: &RgbaImage) -> Result<OcrOverlay> {
    let orig_w = img.width();
    let orig_h = img.height();
    if orig_w == 0 || orig_h == 0 {
        bail!("图片尺寸无效");
    }
    let crop_size = vec2(orig_w as f32, orig_h as f32);
    let max_dim = unsafe { zheye_win_ocr_max_dimension() }.clamp(512, 8192);
    let (work_img, inv_scale) = if orig_w > max_dim || orig_h > max_dim {
        let scale = (max_dim as f32 / orig_w.max(orig_h) as f32).min(1.0);
        let nw = ((orig_w as f32 * scale).round() as u32).max(1);
        let nh = ((orig_h as f32 * scale).round() as u32).max(1);
        let resized = image::imageops::resize(img, nw, nh, FilterType::Triangle);
        (std::borrow::Cow::Owned(resized), orig_w as f32 / nw as f32)
    } else {
        (std::borrow::Cow::Borrowed(img), 1.0)
    };

    let mut out_json: *mut c_char = std::ptr::null_mut();
    let mut out_err: *mut c_char = std::ptr::null_mut();
    let rc = unsafe {
        zheye_win_ocr_rgba(
            work_img.as_raw().as_ptr(),
            work_img.width(),
            work_img.height(),
            &mut out_json,
            &mut out_err,
        )
    };
    let json_str = if !out_json.is_null() {
        let s = unsafe { CStr::from_ptr(out_json) }
            .to_string_lossy()
            .into_owned();
        unsafe { zheye_win_ocr_free(out_json) };
        Some(s)
    } else {
        None
    };
    let err_str = if !out_err.is_null() {
        let s = unsafe { CStr::from_ptr(out_err) }
            .to_string_lossy()
            .into_owned();
        unsafe { zheye_win_ocr_free(out_err) };
        Some(s)
    } else {
        None
    };

    if rc != 0 {
        bail!("{}", err_str.unwrap_or_else(|| format!("本地文字识别失败（{rc}）")));
    }
    let raw = json_str.unwrap_or_else(|| "{\"lines\":[]}".into());
    parse_ocr_json(&raw, crop_size, inv_scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_cjk_without_spurious_spaces_and_keeps_column_gaps() {
        let words = vec![
            OcrWord {
                text: "用".into(),
                rect: Rect::from_min_size(pos2(10.0, 10.0), vec2(14.0, 16.0)),
            },
            OcrWord {
                text: "量".into(),
                rect: Rect::from_min_size(pos2(24.0, 10.0), vec2(14.0, 16.0)),
            },
            OcrWord {
                text: "记".into(),
                rect: Rect::from_min_size(pos2(38.0, 10.0), vec2(14.0, 16.0)),
            },
            OcrWord {
                text: "录".into(),
                rect: Rect::from_min_size(pos2(52.0, 10.0), vec2(14.0, 16.0)),
            },
            OcrWord {
                text: "4,863".into(),
                rect: Rect::from_min_size(pos2(120.0, 10.0), vec2(44.0, 16.0)),
            },
        ];
        let refs: Vec<&OcrWord> = words.iter().collect();
        assert_eq!(join_line_words(&refs), "用量记录 4,863");
    }

    #[test]
    fn marquee_and_linear_selection_extract_partial_text() {
        let raw = r#"{"lines":[
            {"text":"输入 345 输出 4,518","words":[
                {"text":"输","x":10,"y":10,"w":14,"h":16},
                {"text":"入","x":24,"y":10,"w":14,"h":16},
                {"text":"345","x":44,"y":10,"w":30,"h":16},
                {"text":"输","x":200,"y":10,"w":14,"h":16},
                {"text":"出","x":214,"y":10,"w":14,"h":16},
                {"text":"4,518","x":234,"y":10,"w":44,"h":16}
            ]}
        ]}"#;
        let mut ov = parse_ocr_json(raw, vec2(400.0, 100.0), 1.0).unwrap();
        assert_eq!(ov.cutout_count(), 2);
        assert_eq!(ov.all_text(), "输入 345 输出 4,518");
        ov.select_in_rect(Rect::from_min_max(pos2(195.0, 5.0), pos2(285.0, 35.0)));
        assert_eq!(ov.selected_text(), "输出 4,518");
        ov.select_range(0, 2);
        assert_eq!(ov.selected_text(), "输入 345");
    }

    #[test]
    fn windows_winrt_ocr_recognizes_rendered_text_fast() {
        let mut img = RgbaImage::from_pixel(640, 160, image::Rgba([255, 255, 255, 255]));
        super::super::draw_text_on_rgba(
            &mut img,
            28,
            36,
            "折页截图 Hello 2026",
            36.0,
            [20, 20, 20, 255],
            None,
        );
        let t = std::time::Instant::now();
        let res = recognize_rgba(&img).expect("Windows OCR should succeed");
        let elapsed_ms = t.elapsed().as_millis();
        let cjk = unsafe { zheye_win_ocr_has_cjk() } != 0;
        let text = res.all_text();
        eprintln!("WinRT OCR took {elapsed_ms}ms (cjk={cjk}): {text:?}");
        // 中文识别包会把 "Hello" 里的小写 l 认成大写 I，比较时统一大小写并把 I/l 视为同一字符。
        let canonical = |value: &str| value.to_lowercase().replace('i', "l");
        let canonical_text = canonical(&text);
        assert!(
            canonical_text.contains(&canonical("hello")) && text.contains("2026"),
            "unexpected OCR text: {text:?}"
        );
        // English-only CI runners (windows-latest) have no Chinese OCR language pack,
        // so only enforce CJK recognition when a Chinese recognizer is installed.
        if cjk {
            assert!(text.contains("折页截图"), "unexpected OCR text: {text:?}");
        }
    }
}
