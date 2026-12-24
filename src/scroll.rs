//! A scroll session owns a contiguous BGRA strip. The cursor describes the
//! visible endpoint independently of the furthest row already captured.
const PIXELS: usize = 24_000_000;
const ROWS: usize = 40_000;
const SAMPLES: usize = 48;
type Row = [u8; SAMPLES];

fn fingerprint(pixels: &[u8], width: usize) -> Vec<Row> {
    pixels
        .chunks_exact(width * 4)
        .map(|row| {
            std::array::from_fn(|x| {
                let i = (1 + x * (width - 3) / SAMPLES) * 4;
                ((row[i] as u16 + 2 * row[i + 1] as u16 + row[i + 2] as u16) / 4) as u8
            })
        })
        .collect()
}

fn shift(a: &[Row], b: &[Row], fixed: Option<(usize, usize)>) -> Option<(isize, usize, usize)> {
    if a == b {
        return Some((0, 0, 0));
    }
    let n = a.len();
    let edge = |count: usize| if count < 8 { 0 } else { count.min(n / 4) };
    let (top, bottom) = fixed.unwrap_or_else(|| {
        (
            edge(a.iter().zip(b).take_while(|(a, b)| a == b).count()),
            edge(a.iter().zip(b).rev().take_while(|(a, b)| a == b).count()),
        )
    });
    let a = &a[top..n - bottom];
    let b = &b[top..n - bottom];
    let h = a.len();
    if a == b {
        return Some((0, 0, 0));
    }
    let range = (h * 3 / 4) as isize;
    let mut scores = Vec::with_capacity(2 * range as usize + 1);
    for d in -range..=range {
        let start = (-d).max(0) as usize;
        let end = h - d.max(0) as usize;
        let mut sum = 0u32;
        let mut count = 0u32;
        for y in (start..end).step_by(((end - start) / 80).max(1)) {
            if a[y] == b[y] {
                continue;
            }
            let prev = &a[(y as isize + d) as usize];
            for (x, &v) in prev.iter().enumerate().step_by(3) {
                sum += u32::from(v.abs_diff(b[y][x]));
            }
            count += 1;
        }
        if count >= 4 {
            scores.push((sum as f32 / (count * 16) as f32, d));
        }
    }
    scores.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut ranked = Vec::new();
    for &(_, d) in scores.iter().take(16) {
        let mut bands = [0u64; 3];
        let mut count = 0;
        for y in (-d).max(0) as usize..h - d.max(0) as usize {
            if a[y] == b[y] {
                continue;
            }
            let prev = &a[(y as isize + d) as usize];
            for (x, &v) in prev.iter().enumerate() {
                bands[x / 16] += u64::from(v.abs_diff(b[y][x]));
            }
            count += 1;
        }
        bands.sort();
        if count >= 4 {
            // Retain some weight on the busiest band for narrow text columns.
            ranked.push((
                (bands[0] + bands[1] + bands[2] / 3) as f32 / (count * 37) as f32,
                d,
            ));
        }
    }
    ranked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let &(error, d) = ranked.first()?;
    if error > 6.0
        || d != 0
            && ranked
                .iter()
                .any(|(e, j)| (j - d).abs() > 2 && *e < error + 0.18)
    {
        return None;
    }
    Some((d, top, bottom))
}

#[derive(Default)]
pub struct Document {
    width: usize,
    height: usize,
    fixed: Option<(usize, usize)>,
    origin: usize,
    cursor: usize,
    strip: Vec<u8>,
    previous: Vec<Row>,
    output: Vec<u8>,
}

impl Document {
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.strip.is_empty()
    }

    pub fn push(&mut self, pixels: Vec<u8>, w: usize, h: usize) -> i32 {
        if w < 32 || h < 64 || w * h > PIXELS || h > ROWS {
            return -2;
        }
        let next = fingerprint(&pixels, w);
        if self.strip.is_empty() {
            self.width = w;
            self.height = h;
            self.strip = pixels;
            self.previous = next;
            return 1;
        }
        if self.width != w || self.height != h {
            return -3;
        }
        let stride = w * 4;
        let mut base = self.cursor;
        let mut found = shift(&self.previous, &next, self.fixed);
        if found.is_none() && self.fixed.is_some() {
            // A fast reversal can exceed the overlap with the latest frame.
            let extent = self.strip.len() / stride - h;
            for i in 0..=5 {
                let pos = extent * i / 5;
                let reference = fingerprint(&self.strip[pos * stride..(pos + h) * stride], w);
                if let Some(result) = shift(&reference, &next, self.fixed) {
                    base = pos;
                    found = Some(result);
                    break;
                }
            }
        }
        let Some((advance, top, bottom)) = found else {
            return -1;
        };
        if advance == 0 && base == self.cursor {
            return 0;
        }
        let pos = base as isize + advance;
        let head = (-pos).max(0) as usize;
        let tail = (pos + h as isize - self.strip.len() as isize / stride as isize).max(0) as usize;
        let total = self.strip.len() / stride + head + tail;
        if total > ROWS || total * w > PIXELS {
            return -2;
        }
        let (top, bottom) = *self.fixed.get_or_insert((top, bottom));
        if head > 0 {
            self.strip.splice(
                top * stride..top * stride,
                pixels[top * stride..(top + head) * stride].iter().copied(),
            );
            self.origin += head;
        }
        if tail > 0 {
            let at = self.strip.len() - bottom * stride;
            self.strip.splice(
                at..at,
                pixels[(h - bottom - tail) * stride..(h - bottom) * stride]
                    .iter()
                    .copied(),
            );
        }
        self.cursor = pos.max(0) as usize;
        self.previous = next;
        1
    }
    pub fn render(&mut self, limit: usize) -> (usize, usize, usize) {
        let (top, bottom) = self.fixed.unwrap_or_default();
        let height = self.height + self.cursor.abs_diff(self.origin);
        let start = self.cursor.min(self.origin);
        let scale = if limit == 0 {
            1.0
        } else {
            (limit as f64 / self.width as f64)
                .min(1100.0 / height as f64)
                .min(1.0)
        };
        let w = ((self.width as f64 * scale) as usize).max(1);
        let h = ((height as f64 * scale) as usize).max(1);
        self.output.clear();
        self.output.reserve(w * h * 4);
        for y in 0..h {
            let i = y * height / h;
            let row = if i < top {
                i
            } else if i >= height - bottom {
                self.strip.len() / (self.width * 4) - (height - i)
            } else {
                start + i
            };
            let data = &self.strip[row * self.width * 4..(row + 1) * self.width * 4];
            if w == self.width {
                self.output.extend_from_slice(data);
            } else {
                for x in 0..w {
                    let k = x * self.width / w * 4;
                    self.output.extend_from_slice(&data[k..k + 4]);
                }
            }
        }
        (w, h, height)
    }

    #[allow(dead_code)]
    pub fn rendered_bgra(&self) -> &[u8] {
        &self.output
    }
}

// The AppKit receiver confines this opaque handle to a single serial queue.
// It copies the returned bytes before the next mutation or release.
#[unsafe(no_mangle)]
extern "C" fn zscroll_new() -> *mut Document {
    Box::into_raw(Box::default())
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zscroll_free(doc: *mut Document) {
    unsafe { drop(Box::from_raw(doc)) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zscroll_push(
    doc: *mut Document,
    ptr: *const u8,
    w: usize,
    h: usize,
    stride: usize,
) -> i32 {
    if ptr.is_null() || h == 0 || w > PIXELS / h || h > ROWS || stride < w * 4 || stride > 1 << 24 {
        return -2;
    }
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        pixels.extend_from_slice(unsafe { std::slice::from_raw_parts(ptr.add(y * stride), w * 4) });
    }
    unsafe { (*doc).push(pixels, w, h) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn zscroll_render(
    doc: *mut Document,
    limit: usize,
    w: *mut usize,
    h: *mut usize,
    total: *mut usize,
) -> *const u8 {
    let doc = unsafe { &mut *doc };
    if doc.strip.is_empty() {
        return std::ptr::null();
    }
    unsafe { (*w, *h, *total) = doc.render(limit) };
    doc.output.as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows(first: usize, n: usize) -> Vec<u8> {
        (first..first + n)
            .flat_map(|y| {
                (0..96).flat_map(move |x| {
                    let v = ((x * 137 + y * 181 + x * y * 23 + y * y * 11) % 251) as u8;
                    [v, v, v, 255]
                })
            })
            .collect()
    }
    #[test]
    fn reversal_reuses_pixels_and_retains_fixed_bands() {
        let frame = |start| [rows(800, 12), rows(start, 156), rows(900, 12)].concat();
        let mut d = Document::default();
        for pos in [0, 48, 96, 48, 96, 120, 60, 0] {
            assert_eq!(d.push(frame(pos), 96, 180), 1);
            assert_eq!(d.render(0), (96, 180 + pos, 180 + pos));
            assert_eq!(
                d.output,
                [rows(800, 12), rows(0, 156 + pos), rows(900, 12)].concat()
            );
        }
        assert_eq!(d.strip.len(), 300 * 96 * 4);
        assert_eq!(d.push(frame(0), 96, 180), 0);
        assert_eq!(d.push(frame(3), 96, 179), -3);
    }
    #[test]
    fn upward_scroll_and_failed_alignment_keep_good_content() {
        let mut d = Document::default();
        assert_eq!(d.push(rows(70, 160), 96, 160), 1);
        assert_eq!(d.push(rows(20, 160), 96, 160), 1);
        assert_eq!(d.push(vec![193; 96 * 160 * 4], 96, 160), -1);
        assert_eq!(d.render(0), (96, 210, 210));
        assert_eq!(d.output, rows(20, 210));
    }
}
