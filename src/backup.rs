use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Result, bail};

use crate::generation::{Generation, Thinking};
use crate::model::{Appearance, ColorTheme, Config, ExportFormat};

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn opt_str(v: Option<&str>) -> String {
    match v {
        Some(s) => escape_json(s),
        None => "null".into(),
    }
}

fn opt_u16(v: Option<u16>) -> String {
    match v {
        Some(n) => n.to_string(),
        None => "null".into(),
    }
}

fn gen_json(g: &Generation) -> String {
    format!(
        "{{\"thinking\":{},\"max_tokens\":{},\"timeout_secs\":{},\"temperature\":{},\"top_p\":{}}}",
        escape_json(g.thinking.key()),
        g.max_tokens,
        g.timeout_secs,
        opt_u16(g.temperature),
        opt_u16(g.top_p),
    )
}

/// Export all configuration to human-readable JSON (including optional API key for the current endpoint).
pub fn export_json(config: &Config, api_key: Option<&str>) -> String {
    let dir = config.export_directory.as_deref().map(|p| p.to_string_lossy());
    format!(
        "{{\n\
  \"version\": 1,\n\
  \"appearance\": {},\n\
  \"color_theme\": {},\n\
  \"show_dock_icon\": {},\n\
  \"capture_history\": {},\n\
  \"max_entries\": {},\n\
  \"retention_days\": {},\n\
  \"shortcuts\": [{}, {}, {}],\n\
  \"export_directory\": {},\n\
  \"export_format\": {},\n\
  \"filename_template\": {},\n\
  \"screenshot_history\": {},\n\
  \"experimental_oneocr\": {},\n\
  \"experimental_ocr_before_ai\": {},\n\
  \"api_key\": {},\n\
  \"ai\": {{\n\
    \"provider\": {},\n\
    \"endpoint\": {},\n\
    \"model\": {},\n\
    \"vision_model\": {},\n\
    \"prompts\": [{}, {}, {}, {}, {}],\n\
    \"generation\": [{}, {}]\n\
  }}\n\
}}\n",
        escape_json(config.appearance.sql()),
        escape_json(config.color_theme.sql()),
        config.show_dock_icon,
        config.capture_history,
        config.max_entries,
        config.retention_days,
        escape_json(&config.shortcuts[0]),
        escape_json(&config.shortcuts[1]),
        escape_json(&config.shortcuts[2]),
        opt_str(dir.as_deref()),
        escape_json(config.export_format.extension()),
        escape_json(&config.filename_template),
        config.screenshot_history,
        config.experimental_oneocr,
        config.experimental_ocr_before_ai,
        opt_str(api_key.filter(|s| !s.is_empty())),
        escape_json(&config.ai.provider),
        escape_json(&config.ai.endpoint),
        escape_json(&config.ai.model),
        escape_json(&config.ai.vision_model),
        escape_json(&config.ai.prompts[0]),
        escape_json(&config.ai.prompts[1]),
        escape_json(&config.ai.prompts[2]),
        escape_json(&config.ai.prompts[3]),
        escape_json(&config.ai.prompts[4]),
        gen_json(&config.ai.generation[0]),
        gen_json(&config.ai.generation[1]),
    )
}

#[derive(Debug)]
enum Val {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<Val>),
    Obj(HashMap<String, Val>),
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, expected: u8) -> Result<()> {
        self.ws();
        if self.bytes.get(self.pos) == Some(&expected) {
            self.pos += 1;
            Ok(())
        } else {
            bail!("JSON 格式无效")
        }
    }

    fn parse_val(&mut self) -> Result<Val> {
        match self.peek() {
            Some(b'"') => Ok(Val::Str(self.parse_str()?)),
            Some(b'{') => self.parse_obj(),
            Some(b'[') => self.parse_arr(),
            Some(b't') => self.parse_lit(b"true", Val::Bool(true)),
            Some(b'f') => self.parse_lit(b"false", Val::Bool(false)),
            Some(b'n') => self.parse_lit(b"null", Val::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_num(),
            _ => bail!("JSON 格式无效"),
        }
    }

    fn parse_lit(&mut self, lit: &[u8], val: Val) -> Result<Val> {
        self.ws();
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            bail!("JSON 格式无效")
        }
    }

    fn parse_num(&mut self) -> Result<Val> {
        self.ws();
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])?;
        Ok(Val::Num(s.parse::<i64>().map_err(|_| anyhow::anyhow!("JSON 数值无效"))?))
    }

    fn parse_str(&mut self) -> Result<String> {
        self.eat(b'"')?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                if self.pos >= self.bytes.len() {
                    bail!("JSON 字符串未闭合");
                }
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        if self.pos + 4 > self.bytes.len() {
                            bail!("JSON 转义无效");
                        }
                        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])?;
                        self.pos += 4;
                        let code = u32::from_str_radix(hex, 16)
                            .map_err(|_| anyhow::anyhow!("JSON Unicode 转义无效"))?;
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                    _ => bail!("JSON 转义无效"),
                }
            } else {
                // Handle multi-byte UTF-8 safely
                let rest = &self.bytes[self.pos - 1..];
                let ch = std::str::from_utf8(rest)
                    .ok()
                    .and_then(|s| s.chars().next())
                    .or_else(|| {
                        let end = rest.len().min(4);
                        (1..=end)
                            .find_map(|len| std::str::from_utf8(&rest[..len]).ok())
                            .and_then(|s| s.chars().next())
                    })
                    .ok_or_else(|| anyhow::anyhow!("JSON UTF-8 无效"))?;
                self.pos += ch.len_utf8() - 1;
                out.push(ch);
            }
        }
        bail!("JSON 字符串未闭合")
    }

    fn parse_arr(&mut self) -> Result<Val> {
        self.eat(b'[')?;
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Val::Arr(items));
        }
        loop {
            items.push(self.parse_val()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Val::Arr(items));
                }
                _ => bail!("JSON 数组格式无效"),
            }
        }
    }

    fn parse_obj(&mut self) -> Result<Val> {
        self.eat(b'{')?;
        let mut map = HashMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Val::Obj(map));
        }
        loop {
            let key = self.parse_str()?;
            self.eat(b':')?;
            let val = self.parse_val()?;
            map.insert(key, val);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Val::Obj(map));
                }
                _ => bail!("JSON 对象格式无效"),
            }
        }
    }
}

fn parse_gen(val: &Val, target: &mut Generation) {
    let Val::Obj(map) = val else { return };
    if let Some(Val::Str(s)) = map.get("thinking") {
        target.thinking = Thinking::from_key(s);
    }
    if let Some(Val::Num(n)) = map.get("max_tokens") {
        target.max_tokens = (*n).max(0) as u32;
    }
    if let Some(Val::Num(n)) = map.get("timeout_secs") {
        target.timeout_secs = (*n).clamp(5, 600) as u32;
    }
    if let Some(v) = map.get("temperature") {
        target.temperature = match v {
            Val::Num(n) if *n >= 0 => Some((*n).min(200) as u16),
            Val::Null => None,
            _ => target.temperature,
        };
    }
    if let Some(v) = map.get("top_p") {
        target.top_p = match v {
            Val::Num(n) if *n >= 0 => Some((*n).min(100) as u16),
            Val::Null => None,
            _ => target.top_p,
        };
    }
}

/// Import configuration from JSON, merging safely onto `base`. Returns `(config, optional api_key)`.
pub fn import_json(input: &str, base: &Config) -> Result<(Config, Option<String>)> {
    let mut parser = Parser::new(input);
    let Val::Obj(root) = parser.parse_val()? else {
        bail!("配置文件根节点必须是 JSON 对象")
    };
    let mut config = base.clone();
    let api_key = match root.get("api_key") {
        Some(Val::Str(s)) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        _ => None,
    };
    if let Some(Val::Str(s)) = root.get("appearance") {
        config.appearance = Appearance::from_sql(s);
    }
    if let Some(Val::Str(s)) = root.get("color_theme") {
        config.color_theme = ColorTheme::from_sql(s);
    }
    if let Some(Val::Bool(b)) = root.get("show_dock_icon") {
        config.show_dock_icon = *b;
    }
    if let Some(Val::Bool(b)) = root.get("experimental_oneocr") {
        config.experimental_oneocr = *b;
    }
    if let Some(Val::Bool(b)) = root.get("experimental_ocr_before_ai") {
        config.experimental_ocr_before_ai = *b;
    }
    if let Some(Val::Bool(b)) = root.get("capture_history") {
        config.capture_history = *b;
    }
    if let Some(Val::Num(n)) = root.get("max_entries") {
        config.max_entries = (*n).clamp(1, 500) as u32;
    }
    if let Some(Val::Num(n)) = root.get("retention_days") {
        config.retention_days = (*n).clamp(0, 365) as u32;
    }
    if let Some(Val::Arr(items)) = root.get("shortcuts") {
        for (i, item) in items.iter().take(3).enumerate() {
            if let Val::Str(s) = item {
                config.shortcuts[i] = s.clone();
            }
        }
    }
    if let Some(v) = root.get("export_directory") {
        config.export_directory = match v {
            Val::Str(s) if !s.trim().is_empty() => Some(PathBuf::from(s)),
            Val::Null => None,
            _ => config.export_directory,
        };
    }
    if let Some(Val::Str(s)) = root.get("export_format") {
        config.export_format = match s.as_str() {
            "jpg" | "jpeg" => ExportFormat::Jpeg,
            _ => ExportFormat::Png,
        };
    }
    if let Some(Val::Str(s)) = root.get("filename_template") {
        config.filename_template = s.clone();
    }
    if let Some(Val::Bool(b)) = root.get("screenshot_history") {
        config.screenshot_history = *b;
    }
    if let Some(Val::Obj(ai)) = root.get("ai") {
        if let Some(Val::Str(s)) = ai.get("provider") {
            config.ai.provider = s.clone();
        }
        if let Some(Val::Str(s)) = ai.get("endpoint") {
            config.ai.endpoint = s.clone();
        }
        if let Some(Val::Str(s)) = ai.get("model") {
            config.ai.model = s.clone();
        }
        if let Some(Val::Str(s)) = ai.get("vision_model") {
            config.ai.vision_model = s.clone();
        }
        if let Some(Val::Arr(prompts)) = ai.get("prompts") {
            for (i, item) in prompts.iter().take(5).enumerate() {
                if let Val::Str(s) = item {
                    config.ai.prompts[i] = s.clone();
                }
            }
        }
        if let Some(Val::Arr(gens)) = ai.get("generation") {
            for (i, item) in gens.iter().take(2).enumerate() {
                parse_gen(item, &mut config.ai.generation[i]);
            }
        }
        config.ai.normalize();
    }
    Ok((config, api_key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_settings_and_unicode_prompts() {
        let mut config = Config::default();
        config.appearance = Appearance::Dark;
        config.color_theme = ColorTheme::Paper;
        config.show_dock_icon = true;
        config.capture_history = true;
        config.max_entries = 250;
        config.retention_days = 14;
        config.shortcuts = ["Ctrl+Alt+V".into(), "F1".into(), "Alt+Shift+H".into()];
        config.export_directory = Some(PathBuf::from("/tmp/折页导出"));
        config.export_format = ExportFormat::Jpeg;
        config.filename_template = "截图_$yyyy-MM-dd$".into();
        config.screenshot_history = true;
        config.ai.provider = "MiniMax".into();
        config.ai.endpoint = "https://api.minimax.cn/anthropic".into();
        config.ai.model = "MiniMax-M4".into();
        config.ai.prompts[0] = "第一行\n\"引用\"\\路径".into();

        let json = export_json(&config, Some("sk-test-123"));
        let (parsed, key) = import_json(&json, &Config::default()).unwrap();
        assert_eq!(parsed, config);
        assert_eq!(key.as_deref(), Some("sk-test-123"));
    }
}
