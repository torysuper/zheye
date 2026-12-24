use crate::{desktop, model::AiAction, theme};
use eframe::egui::{self, Align, Align2, FontId, Layout, Rect, RichText, Sense, Ui, pos2, vec2};

pub const PAGE_LEN: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub total: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Usage {
    pub at: i64,
    pub action: AiAction,
    pub model: String,
    pub counts: Counts,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub reasoning: Option<i64>,
    pub duration_ms: Option<i64>,
    pub limited: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    pub days: u32,
    pub page: usize,
}

impl Default for Filter {
    fn default() -> Self {
        Self { days: 7, page: 0 }
    }
}

pub struct Page {
    pub filter: Filter,
    pub totals: Counts,
    pub requests: usize,
    pub missing: usize,
    pub entries: Vec<Usage>,
}

impl AiAction {
    pub fn from_usage_code(code: i32) -> Option<Self> {
        Self::EDITABLE
            .into_iter()
            .chain([Self::VisionTranslate, Self::VisionSummarize])
            .find(|task| *task as i32 == code)
    }
}

pub fn format_duration(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "—".into();
    };
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

pub fn format_count(count: Option<i64>) -> String {
    let Some(count) = count else {
        return "—".into();
    };
    let n = count.to_string();
    let mut out = String::with_capacity(n.len() + 3);
    for (i, ch) in n.chars().enumerate() {
        if i > 0 && (n.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn view(ui: &mut Ui, filter: &mut Filter, data: Option<&Page>) -> bool {
    let mut refresh = false;
    let p = theme::palette();
    ui.set_min_width(ui.available_width());
    ui.set_min_height(292.);
    ui.spacing_mut().item_spacing.y = 4.;
    ui.horizontal(|ui| {
        let (strip, _) = ui.allocate_exact_size(vec2(248., 28.), Sense::hover());
        ui.painter().rect_filled(strip, 8, p.segment_track);
        for (idx, (days, label)) in [(1, "今天"), (7, "近 7 天"), (30, "近 30 天"), (0, "全部")]
            .into_iter()
            .enumerate()
        {
            let rect = Rect::from_min_size(strip.min + vec2(2. + 61. * idx as f32, 2.), vec2(61., 24.));
            let resp = ui.interact(rect, ui.scope_id().with(("usage-range", days)), Sense::click());
            let selected = filter.days == days;
            if selected {
                ui.painter().rect_filled(rect.translate(vec2(0., 1.)), 6, p.shadow_soft);
                ui.painter().rect_filled(rect, 6, p.segment_active);
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, 6, p.hover);
            }
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(13.),
                if selected { p.ink } else { p.muted },
            );
            if resp.clicked() {
                *filter = Filter { days, page: 0 };
                refresh = true;
            }
        }
        if let Some(page) = data.filter(|p| p.filter == *filter) {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut status = format!("{} 次请求", page.requests);
                if page.missing > 0 {
                    status.push_str(&format!(" · {} 次未返回总量", page.missing));
                }
                ui.label(RichText::new(status).size(12.).color(p.muted));
            });
        }
    });
    let Some(page) = data.filter(|p| p.filter == *filter) else {
        ui.label(RichText::new("正在读取用量…").color(p.muted));
        return refresh;
    };
    let width = ui.available_width();
    let (summary, _) = ui.allocate_exact_size(vec2(width, 60.), Sense::hover());
    let totals = page.totals;
    for (i, (title, n)) in [
        ("合计 Token", totals.total),
        ("输入", totals.input),
        ("输出", totals.output),
    ]
    .into_iter()
    .enumerate()
    {
        let x = summary.left() + i as f32 * width / 3. + 5.;
        ui.painter().text(
            pos2(x, summary.top() + 5.),
            Align2::LEFT_TOP,
            title,
            FontId::proportional(12.),
            p.muted,
        );
        ui.painter().text(
            pos2(x, summary.top() + 24.),
            Align2::LEFT_TOP,
            format_count(n),
            FontId::monospace(21.),
            if n.is_none() {
                p.muted
            } else if i == 0 {
                p.accent
            } else {
                p.ink
            },
        );
    }
    let cols = [0.013, 0.145, 0.405, 0.56, 0.695, 0.835, 0.986];
    let (header, _) = ui.allocate_exact_size(vec2(width, 24.), Sense::hover());
    ui.painter().rect_filled(header, 5., p.field);
    for (i, title) in ["时间", "模型", "任务", "耗时", "输入", "输出", "合计"]
        .into_iter()
        .enumerate()
    {
        ui.painter().text(
            pos2(header.left() + cols[i] * width, header.center().y),
            if i < 3 {
                Align2::LEFT_CENTER
            } else {
                Align2::RIGHT_CENTER
            },
            title,
            FontId::proportional(12.),
            p.muted,
        );
    }
    for item in &page.entries {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 24.), Sense::hover());
        if response.hovered() {
            ui.painter().rect_filled(rect, 5., p.hover);
        }
        let task = match item.action {
            AiAction::VisionOcr => "图片识别",
            AiAction::VisionExtract => "图片提取",
            AiAction::VisionTranslate => "图片翻译",
            AiAction::VisionSummarize => "图片总结",
            AiAction::Extract => "文本提取",
            _ => item.action.name(),
        };
        let numbers = item.counts;
        let cells = [
            desktop::history_time(item.at),
            item.model.clone(),
            task.to_owned(),
            format_duration(item.duration_ms),
            format_count(numbers.input),
            format_count(numbers.output),
            format_count(numbers.total),
        ];
        for (i, text) in cells.into_iter().enumerate() {
            let x = rect.left() + cols[i] * width;
            let max = if i < 3 {
                (cols[i + 1] - cols[i]) * width - 6.
            } else {
                width * 0.13
            };
            let is_missing = i >= 3 && text == "—";
            let color = if is_missing {
                p.muted
            } else if i == 6 {
                p.accent
            } else {
                p.ink
            };
            let font = if i >= 3 && !is_missing {
                FontId::monospace(11.5)
            } else {
                FontId::proportional(12.)
            };
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(max);
            let galley = ui.painter().layout_job(job);
            let left = if i < 3 { x } else { x - galley.size().x };
            ui.painter().galley(
                pos2(left, rect.center().y - galley.size().y * 0.5),
                galley,
                color,
            );
        }
        response.on_hover_ui(|ui| {
            ui.label(format!("{} · {}", item.model, item.action.name()));
            if item.duration_ms.is_some() {
                ui.label(format!("请求耗时 {}", format_duration(item.duration_ms)));
            }
            ui.label(format!(
                "输入 {}    输出 {}    合计 {}",
                format_count(numbers.input),
                format_count(numbers.output),
                format_count(numbers.total)
            ));
            for (name, count) in [
                ("缓存读取", item.cache_read),
                ("缓存写入", item.cache_write),
                ("思考", item.reasoning),
            ] {
                if count.is_some() {
                    ui.label(format!("其中{name} {} Token", format_count(count)));
                }
            }
            if item.limited {
                ui.label("本次生成达到输出上限");
            }
        });
    }
    if page.requests == 0 {
        let (empty, _) = ui.allocate_exact_size(vec2(width, 132.), Sense::hover());
        ui.painter().text(
            empty.center(),
            Align2::CENTER_CENTER,
            "这段时间还没有 AI 请求",
            FontId::proportional(14.),
            p.muted,
        );
    } else {
        ui.add_space((PAGE_LEN - page.entries.len()) as f32 * 27.);
    }
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("仅统计接口返回的用量，— 表示未提供。")
                .size(12.)
                .color(p.muted),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let pages = page.requests.div_ceil(PAGE_LEN).max(1);
            if ui
                .add_enabled(filter.page + 1 < pages, egui::Button::new("下一页"))
                .clicked()
            {
                filter.page += 1;
            }
            ui.label(
                RichText::new(format!("{} / {}", page.filter.page + 1, pages))
                    .monospace()
                    .size(12.5)
                    .color(p.muted),
            );
            if ui
                .add_enabled(page.filter.page > 0, egui::Button::new("上一页"))
                .clicked()
            {
                filter.page -= 1;
            }
        });
    });
    refresh
}
