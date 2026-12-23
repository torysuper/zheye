use std::{
    io::Cursor,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use unicode_segmentation::UnicodeSegmentation;

pub const TEXT: &str = "public.utf8-plain-text";
pub const HTML: &str = "public.html";
pub const RTF: &str = "public.rtf";
pub const FILE_URL: &str = "public.file-url";
pub const PNG: &str = "public.png";
pub const TIFF: &str = "public.tiff";
pub const JPEG: &str = "public.jpeg";
pub const MAX_CLIP_BYTES: usize = 64 * 1024 * 1024;
pub const DAILY_MS: i64 = 86_400_000;
pub const PAGE_SIZE: usize = 32;

#[derive(Clone, Debug)]
pub struct Representation {
    pub format: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub items: Vec<Vec<Representation>>,
    pub source: Option<String>,
    pub source_inferred: bool,
}

impl Snapshot {
    pub fn local(format: &str, data: Vec<u8>) -> Self {
        Self {
            items: vec![vec![Representation {
                format: format.into(),
                data,
            }]],
            source: Some("折页".into()),
            source_inferred: false,
        }
    }
    pub fn representations(&self) -> impl Iterator<Item = &Representation> {
        self.items.iter().flatten()
    }

    pub fn digest(&self) -> String {
        let mut hash = blake3::Hasher::new();
        for item in &self.items {
            hash.update(&(item.len() as u64).to_le_bytes());
            let mut sorted: Vec<_> = item.iter().collect();
            sorted.sort_by(|a, b| a.format.cmp(&b.format));
            for part in sorted {
                hash.update(&(part.format.len() as u64).to_le_bytes());
                hash.update(part.format.as_bytes());
                hash.update(&(part.data.len() as u64).to_le_bytes());
                hash.update(&part.data);
            }
        }
        hash.finalize().to_hex().to_string()
    }

    pub fn bytes(&self) -> usize {
        self.representations().map(|part| part.data.len()).sum()
    }

    pub fn plain_text(&self) -> String {
        self.items
            .iter()
            .filter_map(|item| {
                let part = item.iter().find(|part| part.format == TEXT)?;
                String::from_utf8(part.data.clone()).ok()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn image_format(&self) -> Option<&Representation> {
        [PNG, TIFF, JPEG]
            .into_iter()
            .find_map(|format| self.representations().find(|part| part.format == format))
    }

    pub fn paths(&self) -> impl Iterator<Item = Option<PathBuf>> + '_ {
        self.representations()
            .filter(|part| part.format == FILE_URL)
            .map(|part| {
                let url = std::str::from_utf8(&part.data)
                    .ok()?
                    .trim_matches(|c: char| c == '\0' || c.is_whitespace());
                let resolved = crate::desktop::resolve_file_url(url);
                let normalized = resolved
                    .strip_prefix("file://localhost/")
                    .map(|rest| format!("file:///{rest}"))
                    .unwrap_or(resolved);
                url::Url::parse(&normalized).ok()?.to_file_path().ok()
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Image,
    Files,
}

impl Kind {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Files => "files",
        }
    }

    pub fn from_sql(value: &str) -> Self {
        match value {
            "image" => Self::Image,
            "files" => Self::Files,
            _ => Self::Text,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "文本",
            Self::Image => "图片",
            Self::Files => "文件",
        }
    }
}

pub struct Prepared {
    pub kind: Kind,
    pub title: String,
    pub text_preview: String,
    pub searchable: String,
    pub characters: usize,
    pub file_count: usize,
    pub dimensions: Option<(u32, u32)>,
    pub thumbnail: Option<Vec<u8>>,
}

impl Prepared {
    pub fn from_snapshot(snapshot: &Snapshot) -> Self {
        let paths: Vec<_> = snapshot.paths().collect();
        let text = snapshot.plain_text();
        let mut prepared = Self {
            kind: Kind::Text,
            title: shortened(
                text.lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("富文本"),
                40,
            ),
            text_preview: shortened(&text, 210),
            searchable: text.graphemes(true).take(32_768).collect(),
            characters: text.graphemes(true).count(),
            file_count: paths.len(),
            dimensions: None,
            thumbnail: None,
        };
        if !paths.is_empty() {
            prepared.kind = Kind::Files;
            prepared.title = format!("{} 个文件", paths.len());
            let names = paths
                .iter()
                .map(|path| {
                    path.as_ref()
                        .and_then(|path| path.file_name())
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "未解析的文件引用".into())
                })
                .collect::<Vec<_>>()
                .join("\n");
            prepared.text_preview = shortened(&names, 210);
            prepared.searchable = names;
        } else if let Some(part) = snapshot.image_format() {
            prepared.kind = Kind::Image;
            prepared.title = "图片".into();
            if let Ok(image) = decode_image(&part.data) {
                prepared.dimensions = Some((image.width(), image.height()));
                let mut output = Cursor::new(Vec::new());
                if image
                    .thumbnail(320, 192)
                    .write_to(&mut output, ImageFormat::Png)
                    .is_ok()
                {
                    prepared.thumbnail = Some(output.into_inner());
                }
            }
        }
        prepared
    }
}

pub fn decode_image(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(40_000);
    limits.max_alloc = Some(160 * 1024 * 1024);
    reader.limits(limits);
    reader.decode()
}

fn shortened(text: &str, max: usize) -> String {
    let mut iter = text.graphemes(true);
    let mut result = iter.by_ref().take(max).collect::<String>();
    if iter.next().is_some() {
        result.push('…');
    }
    result
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: i64,
    pub copied_at: i64,
    pub kind: Kind,
    pub title: String,
    pub preview: String,
    pub source: Option<String>,
    pub source_inferred: bool,
    pub metric: String,
    pub favorite: bool,
    pub has_thumbnail: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub label: String,
    pub builtin: bool,
}

pub const CATEGORIES: [(&str, &str); 5] = [
    ("all", "全部"),
    ("text", "文本"),
    ("image", "图片"),
    ("files", "文件"),
    ("star", "收藏"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportFormat {
    #[default]
    Png,
    Jpeg,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

// These values also identify the operations in the native screenshot and pin menus.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiAction {
    // Keep historical usage codes stable. Zero was the retired offline OCR action.
    Translate = 1,
    Extract,
    Summarize,
    VisionOcr,
    VisionExtract,
    VisionTranslate,
    VisionSummarize,
}

impl AiAction {
    pub const EDITABLE: [Self; 5] = [
        Self::VisionOcr,
        Self::VisionExtract,
        Self::Extract,
        Self::Translate,
        Self::Summarize,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Translate | Self::VisionTranslate => "翻译",
            Self::Extract | Self::VisionExtract => "提取信息",
            Self::Summarize | Self::VisionSummarize => "总结",
            Self::VisionOcr => "识别文字",
        }
    }

    pub fn default_prompt(self) -> &'static str {
        match self {
            Self::Translate | Self::VisionTranslate => {
                "将提供的内容翻译为简体中文。原文是中文时翻译为英文。只输出译文。"
            }
            Self::Extract => {
                "提取下文的关键事实、日期、数值、联系人和待办。只列出原文明确提到的信息。"
            }
            Self::Summarize | Self::VisionSummarize => {
                "用简洁的中文总结提供的内容，保留重要数字、结论和行动项。"
            }
            Self::VisionOcr => {
                "按阅读顺序逐字转写图片中的文字，保留段落、换行和表格结构。看不清的文字用［无法辨认］标记。只输出转写结果。"
            }
            Self::VisionExtract => {
                "结合图片中的文字和布局提取关键事实、日期、金额、联系人和待办。表格保留行列对应关系。只输出图片中明确可见的信息，不猜测缺失内容。"
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConfig {
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub vision_model: String,
    pub prompts: Box<[String; 5]>,
    // Text input, then direct image input.
    pub generation: Box<[crate::generation::Generation; 2]>,
}
impl AiConfig {
    pub fn text_model(&self) -> &str {
        if self.model.is_empty() {
            &self.vision_model
        } else {
            &self.model
        }
    }

    pub fn actions(&self, image: bool) -> impl Iterator<Item = AiAction> {
        use AiAction::*;
        let actions: &[AiAction] = if image {
            &[VisionOcr, VisionTranslate, VisionExtract, VisionSummarize]
        } else {
            &[Translate, Extract, Summarize]
        };
        actions.iter().copied()
    }

    pub fn prompt_mut(&mut self, action: AiAction) -> &mut String {
        let task = match action {
            AiAction::VisionTranslate => AiAction::Translate,
            AiAction::VisionSummarize => AiAction::Summarize,
            other => other,
        };
        &mut self.prompts[task as usize - 1]
    }

    pub fn normalize(&mut self) {
        self.endpoint = self.endpoint.trim().trim_end_matches('/').into();
        self.model = self.model.trim().into();
        self.vision_model = self.vision_model.trim().into();
        for image in [false, true] {
            let profile = self.profile(image);
            self.generation[image as usize].normalize(profile);
        }
        for action in AiAction::EDITABLE {
            let prompt = self.prompt_mut(action);
            if prompt.trim().is_empty() {
                *prompt = action.default_prompt().into();
            }
        }
    }
}
impl Default for AiConfig {
    fn default() -> Self {
        let mut config = Self {
            provider: "OpenAI".into(),
            endpoint: "https://api.openai.com/v1".into(),
            model: String::new(),
            vision_model: String::new(),
            prompts: Box::default(),
            generation: Box::default(),
        };
        config.normalize();
        config
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn sql(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_sql(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn code(self) -> u32 {
        match self {
            Self::System => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Light => "浅色",
            Self::Dark => "深色",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorTheme {
    #[default]
    Graphite,
    Minimal,
    Paper,
}

impl ColorTheme {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Graphite => "graphite",
            Self::Minimal => "minimal",
            Self::Paper => "paper",
        }
    }

    pub fn from_sql(value: &str) -> Self {
        match value {
            "minimal" => Self::Minimal,
            "paper" => Self::Paper,
            _ => Self::Graphite,
        }
    }

    pub fn code(self) -> u32 {
        match self {
            Self::Graphite => 0,
            Self::Minimal => 1,
            Self::Paper => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Graphite => "原生石墨",
            Self::Minimal => "极简黑白",
            Self::Paper => "温润纸感",
        }
    }
}

pub const DEFAULT_FILENAME_TEMPLATE: &str = "折页_$yyyy-MM-dd_HH-mm-ss$";

pub fn render_filename(template: &str, ext: &str, now_ms: i64) -> String {
    let raw = if template.trim().is_empty() {
        DEFAULT_FILENAME_TEMPLATE
    } else {
        template.trim()
    };
    let stamp = crate::desktop::filename_parts(now_ms);
    let mut name = raw
        .replace("$yyyy-MM-dd_HH-mm-ss$", &format!("{}-{}-{}_{}-{}-{}", stamp[0], stamp[1], stamp[2], stamp[3], stamp[4], stamp[5]))
        .replace("$yyyy$", &stamp[0])
        .replace("$MM$", &stamp[1])
        .replace("$dd$", &stamp[2])
        .replace("$HH$", &stamp[3])
        .replace("$mm$", &stamp[4])
        .replace("$ss$", &stamp[5]);
    name.retain(|c| !matches!(c, '/' | '\\' | ':' | '\0'));
    let name = name.trim();
    if name.is_empty() {
        return format!("折页截图.{ext}");
    }
    if name.ends_with(&format!(".{ext}")) {
        name.to_owned()
    } else {
        format!("{name}.{ext}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub ai: AiConfig,
    pub appearance: Appearance,
    pub color_theme: ColorTheme,
    pub capture_history: bool,
    pub max_entries: u32,
    pub retention_days: u32,
    pub shortcuts: [String; 3],
    pub export_directory: Option<PathBuf>,
    pub export_format: ExportFormat,
    pub filename_template: String,
    pub screenshot_history: bool,
    pub show_dock_icon: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ai: AiConfig::default(),
            appearance: Appearance::System,
            color_theme: ColorTheme::Graphite,
            capture_history: true,
            max_entries: 100,
            retention_days: 30,
            shortcuts: ["Alt+Shift+V".into(), "Alt+Shift+S".into(), String::new()],
            export_directory: None,
            export_format: ExportFormat::Png,
            filename_template: DEFAULT_FILENAME_TEMPLATE.into(),
            screenshot_history: false,
            show_dock_icon: false,
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
