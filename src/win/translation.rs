//! Canvas inline translation parser and renderer. Mirrors src/translation.m.

use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Vec2, pos2, vec2};
use image::RgbaImage;

use crate::{json, theme};

#[derive(Clone, Debug)]
pub struct TranslationBlock {
    /// Source-pixel rect relative to crop origin.
    pub rect: Rect,
    pub pad: f32,
    pub font_px: f32,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Translation {
    pub blocks: Vec<TranslationBlock>,
    pub text: String,
}

impl Translation {
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    #[allow(dead_code)]
    pub fn parse(reply: &str, size_px: Vec2, scale: f32) -> Self {
        let mut blocks = Vec::new();
        let unit = 1.0 / scale.max(0.01);
        let parsed = reply
            .find('{')
            .zip(reply.rfind('}'))
            .filter(|(s, e)| s < e)
            .and_then(|(s, e)| json::parse(&reply[s..=e]).ok());

        let raw_blocks = parsed
            .as_ref()
            .and_then(|v| v.get("blocks"))
            .and_then(json::Value::as_array);

        let mut lines = Vec::new();
        if let Some(arr) = raw_blocks {
            let mut fits = arr.len() <= 80;
            for item in arr {
                let Some(line) = item.get("text").and_then(json::Value::as_str) else {
                    continue;
                };
                if line.is_empty() {
                    continue;
                }
                lines.push(line.to_owned());
                if fits {
                    if let Some(r) = parse_box(item.get("box"), size_px) {
                        fits = try_add_block(&mut blocks, line, r, unit, false);
                    } else {
                        fits = false;
                    }
                }
            }
            if !fits {
                blocks.clear();
            }
        }

        let text = if !lines.is_empty() {
            lines.join("\n")
        } else if raw_blocks.is_some() {
            "没有可翻译的文字".into()
        } else {
            reply.to_owned()
        };

        // Plain-text response or overlapping boxes still get an inline fallback box.
        if blocks.is_empty() && !text.is_empty() && text.len() <= 12_000 {
            let inset = Rect::from_min_size(Pos2::ZERO, size_px).shrink(3.0 * unit);
            let _ = try_add_block(&mut blocks, &text, inset, unit, true);
        }

        Self { blocks, text }
    }

    pub fn paint_egui(&self, painter: &Painter, crop_origin_px: Pos2, img_to_screen: impl Fn(Pos2) -> Pos2, scale: f32) {
        let bg = theme::elevated();
        let ink = theme::ink();
        for block in &self.blocks {
            let min = img_to_screen(crop_origin_px + block.rect.min.to_vec2());
            let max = img_to_screen(crop_origin_px + block.rect.max.to_vec2());
            let r = Rect::from_min_max(min, max);
            let pad = (block.pad * scale).max(1.0);
            painter.rect_filled(r, pad, bg);
            let inner = r.shrink(pad);
            if inner.width() <= 2.0 || inner.height() <= 2.0 {
                continue;
            }
            let font = FontId::proportional((block.font_px * scale).max(8.0));
            let galley = painter.layout(block.text.clone(), font, ink, inner.width());
            let clipped = painter.with_clip_rect(inner);
            clipped.galley(inner.min, galley, ink);
        }
    }

    pub fn render_rgba(&self, target: &mut RgbaImage, origin_px: Pos2) {
        let bg = theme::elevated();
        let ink = theme::ink();
        let bg_rgba = [bg.r(), bg.g(), bg.b(), 250];
        let ink_rgba = [ink.r(), ink.g(), ink.b(), 255];
        for block in &self.blocks {
            let r = block.rect.translate(origin_px.to_vec2());
            fill_rounded_rect_rgba(target, r, block.pad, bg_rgba);
            let inner = r.shrink(block.pad);
            if inner.width() > 2.0 && inner.height() > 2.0 {
                super::draw_text_on_rgba(
                    target,
                    inner.min.x.round() as i32,
                    inner.min.y.round() as i32,
                    &block.text,
                    block.font_px,
                    ink_rgba,
                    Some(inner.width().round() as i32),
                );
            }
        }
    }
}

fn parse_box(val: Option<&json::Value>, size_px: Vec2) -> Option<Rect> {
    let arr = val?.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    let mut nums = [0.0f64; 4];
    for (i, item) in arr.iter().enumerate() {
        let n = item.as_f64()?;
        if !(0.0..=1000.0).contains(&n) {
            return None;
        }
        nums[i] = n;
    }
    let [x, y, w, h] = nums;
    if x + w > 1000.0 || y + h > 1000.0 {
        return None;
    }
    Some(Rect::from_min_size(
        pos2((x as f32) * size_px.x / 1000.0, (y as f32) * size_px.y / 1000.0),
        vec2((w as f32) * size_px.x / 1000.0, (h as f32) * size_px.y / 1000.0),
    ))
}

fn estimate_wrapped_height(text: &str, font_px: f32, max_width: f32) -> f32 {
    if max_width <= 1.0 {
        return f32::INFINITY;
    }
    let line_h = font_px * 1.32;
    let mut lines = 0usize;
    for raw_line in text.split('\n') {
        let mut w = 0.0f32;
        let mut line_count = 1usize;
        for ch in raw_line.chars() {
            let cw = if ch.is_ascii() {
                font_px * 0.56
            } else {
                font_px * 1.02
            };
            if w > 0.0 && w + cw > max_width {
                line_count += 1;
                w = cw;
            } else {
                w += cw;
            }
        }
        lines += line_count;
    }
    lines.max(1) as f32 * line_h
}

fn try_add_block(
    blocks: &mut Vec<TranslationBlock>,
    text: &str,
    mut rect: Rect,
    unit: f32,
    compact: bool,
) -> bool {
    if blocks.iter().any(|b| b.rect.intersects(rect)) {
        return false;
    }
    if rect.width() < 15.0 * unit || rect.height() < 11.0 * unit {
        return false;
    }
    let pad = (4.0 * unit).min(rect.height() * 0.08);
    let available = rect.shrink(pad).size();
    let mut lo = 9.0 * unit;
    let mut hi = (18.0 * unit).min(available.y);
    let mut best: Option<(f32, f32)> = None;
    for i in 0..6 {
        let size = if i == 0 { lo } else { (lo + hi) * 0.5 };
        let h = estimate_wrapped_height(text, size, available.x);
        if h > available.y {
            if best.is_none() {
                return false;
            }
            hi = size;
        } else {
            lo = size;
            best = Some((size, h));
        }
    }
    let Some((font_px, fitted_h)) = best else {
        return false;
    };
    if compact {
        rect.max.y = rect.min.y + rect.height().min(fitted_h + 2.0 * pad);
    }
    blocks.push(TranslationBlock {
        rect,
        pad,
        font_px,
        text: text.to_owned(),
    });
    true
}

fn fill_rounded_rect_rgba(img: &mut RgbaImage, rect: Rect, radius: f32, color: [u8; 4]) {
    let min_x = (rect.min.x.floor() as i32).max(0);
    let min_y = (rect.min.y.floor() as i32).max(0);
    let max_x = (rect.max.x.ceil() as i32).min(img.width() as i32);
    let max_y = (rect.max.y.ceil() as i32).min(img.height() as i32);
    let r = radius.max(0.0).min(rect.width() * 0.5).min(rect.height() * 0.5);
    let a = color[3] as f32 / 255.0;
    let inv = 1.0 - a;
    for y in min_y..max_y {
        for x in min_x..max_x {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let cx = fx.clamp(rect.min.x + r, rect.max.x - r);
            let cy = fy.clamp(rect.min.y + r, rect.max.y - r);
            if (fx - cx).hypot(fy - cy) <= r + 0.5 {
                let px = img.get_pixel_mut(x as u32, y as u32);
                px[0] = (color[0] as f32 * a + px[0] as f32 * inv).round() as u8;
                px[1] = (color[1] as f32 * a + px[1] as f32 * inv).round() as u8;
                px[2] = (color[2] as f32 * a + px[2] as f32 * inv).round() as u8;
                px[3] = 255;
            }
        }
    }
}

#[allow(dead_code)]
fn _unused_import_check(_: Align2, _: Color32, _: egui::Context) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_translation_blocks_and_plain_fallback() {
        let reply = r#"{"blocks":[{"box":[100,100,400,200],"text":"你好世界"}]}"#;
        let t = Translation::parse(reply, vec2(800.0, 600.0), 1.0);
        assert_eq!(t.blocks.len(), 1);
        assert_eq!(t.text, "你好世界");

        let plain = Translation::parse("直接返回的译文", vec2(400.0, 200.0), 1.0);
        assert_eq!(plain.blocks.len(), 1);
        assert_eq!(plain.text, "直接返回的译文");
    }
}
