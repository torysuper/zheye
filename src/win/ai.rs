//! Native Windows WinHTTP AI client, model catalog fetcher, image preprocessor,
//! and token usage extractor. Mirrors src/assistant.m and src/models.m.

use std::{
    collections::{BTreeMap, HashSet},
    io::Cursor,
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::Sender,
    },
    time::Instant,
};

use anyhow::{Context, Result, bail};
use eframe::egui::{Context as EguiContext, ViewportId};
use image::{
    DynamicImage, ImageEncoder, RgbImage,
    codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder},
    imageops::FilterType,
};
use windows_sys::Win32::{
    Foundation::GlobalFree,
    Networking::WinHttp::*,
};
use zeroize::Zeroizing;

use crate::{
    generation::{Generation, Thinking},
    json::{self, Value},
    model::{AiAction, AiConfig, decode_image, now_ms},
    native_ui::Event,
    usage::{Counts, Usage},
};

#[derive(Clone)]
pub struct AiSettings {
    pub config: AiConfig,
    pub key: Zeroizing<String>,
    pub ocr_before_ai: bool,
    pub prefer_oneocr: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            config: AiConfig::default(),
            key: Zeroizing::new(String::new()),
            ocr_before_ai: false,
            prefer_oneocr: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub enum AiSource {
    Clipboard,
    Capture { revision: u64, crop_w: u32, crop_h: u32 },
    Pin { pin_id: u64, revision: u64, crop_w: u32, crop_h: u32 },
    Note,
}

#[derive(Clone)]
pub enum AiInput {
    Text(String),
    ImageRgba(image::RgbaImage),
    ImageBytes(Vec<u8>),
}

#[derive(Clone)]
pub struct AiJobSpec {
    pub id: u64,
    pub action: AiAction,
    pub source: AiSource,
    pub input: AiInput,
    pub has_capture_owner: bool,
}

#[allow(dead_code)]
pub enum AiOutcome {
    Done {
        job_id: u64,
        action: AiAction,
        source: AiSource,
        text: String,
    },
    Failed {
        job_id: u64,
        error: String,
        needs_config: bool,
        spec: AiJobSpec,
    },
}

pub struct CancelToken {
    cancelled: AtomicBool,
    request_handle: Mutex<usize>,
}

impl CancelToken {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            request_handle: Mutex::new(0),
        })
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.request_handle.lock() {
            let h = *guard;
            if h != 0 {
                *guard = 0;
                unsafe {
                    WinHttpCloseHandle(h as *mut _);
                }
            }
        }
    }

    fn attach(&self, handle: *mut std::ffi::c_void) -> bool {
        if let Ok(mut guard) = self.request_handle.lock() {
            if self.is_cancelled() {
                unsafe {
                    WinHttpCloseHandle(handle);
                }
                return false;
            }
            *guard = handle as usize;
            true
        } else {
            false
        }
    }

    fn detach_and_close(&self) {
        if let Ok(mut guard) = self.request_handle.lock() {
            let h = *guard;
            if h != 0 {
                *guard = 0;
                unsafe {
                    WinHttpCloseHandle(h as *mut _);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum AiPhase {
    Preparing = 0,
    Sending = 1,
    WaitingModel = 2,
}

impl AiPhase {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Sending,
            2 => Self::WaitingModel,
            _ => Self::Preparing,
        }
    }
}

pub struct PhaseTracker(AtomicU8);

impl PhaseTracker {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(AtomicU8::new(AiPhase::Preparing as u8)))
    }

    pub fn set(&self, phase: AiPhase) {
        self.0.store(phase as u8, Ordering::Relaxed);
    }

    pub fn get(&self) -> AiPhase {
        AiPhase::from_u8(self.0.load(Ordering::Relaxed))
    }
}

#[derive(Clone, PartialEq, Eq)]
enum ProxyMode {
    Direct,
    Named { proxy: String, bypass: String },
    Pac,
}

fn current_proxy_mode() -> ProxyMode {
    unsafe {
        let mut cfg = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        if WinHttpGetIEProxyConfigForCurrentUser(&mut cfg) == 0 {
            return ProxyMode::Direct;
        }
        let read_and_free = |ptr: *mut u16| -> Option<String> {
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalFree(ptr.cast());
            (!s.trim().is_empty()).then_some(s)
        };
        let proxy = read_and_free(cfg.lpszProxy);
        let bypass = read_and_free(cfg.lpszProxyBypass).unwrap_or_default();
        let pac = read_and_free(cfg.lpszAutoConfigUrl);
        if let Some(proxy) = proxy {
            ProxyMode::Named { proxy, bypass }
        } else if pac.is_some() {
            ProxyMode::Pac
        } else {
            // Avoid WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY when only fAutoDetect (WPAD) is set,
            // because WPAD DNS/DHCP probing stalls every request for 2-10 seconds on LANs without WPAD.
            ProxyMode::Direct
        }
    }
}

struct CachedSession {
    mode: ProxyMode,
    handle: usize,
}

static SESSION_CACHE: Mutex<Option<CachedSession>> = Mutex::new(None);

fn shared_session() -> Result<*mut std::ffi::c_void> {
    let mode = current_proxy_mode();
    let mut guard = SESSION_CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("网络会话锁异常"))?;
    if let Some(cached) = guard.as_ref()
        && cached.mode == mode
        && cached.handle != 0
    {
        return Ok(cached.handle as *mut std::ffi::c_void);
    }
    if let Some(old) = guard.take()
        && old.handle != 0
    {
        unsafe {
            WinHttpCloseHandle(old.handle as *mut _);
        }
    }
    let agent = super::wide("Zheye/0.1");
    let h = unsafe {
        match &mode {
            ProxyMode::Direct => {
                WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0)
            }
            ProxyMode::Named { proxy, bypass } => {
                let w_proxy = super::wide(proxy);
                let w_bypass = (!bypass.is_empty()).then(|| super::wide(bypass));
                WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                    w_proxy.as_ptr(),
                    w_bypass.as_ref().map_or(null(), |b| b.as_ptr()),
                    0,
                )
            }
            ProxyMode::Pac => WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ),
        }
    };
    if h.is_null() {
        bail!("无法初始化 Windows 网络会话");
    }
    unsafe {
        let http2 = WINHTTP_PROTOCOL_FLAG_HTTP2;
        let _ = WinHttpSetOption(
            h,
            WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
            (&raw const http2).cast(),
            4,
        );
        let decomp = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
        let _ = WinHttpSetOption(
            h,
            WINHTTP_OPTION_DECOMPRESSION,
            (&raw const decomp).cast(),
            4,
        );
    }
    *guard = Some(CachedSession {
        mode,
        handle: h as usize,
    });
    Ok(h)
}

fn validate_endpoint(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw.trim().trim_end_matches('/')).context("请检查接口地址")?;
    let host = url.host_str().context("请检查接口地址")?.to_ascii_lowercase();
    let local = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]");
    let scheme_ok = url.scheme() == "https" || (local && url.scheme() == "http");
    if !scheme_ok
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("请检查接口地址");
    }
    Ok(url)
}

struct HttpResponse {
    status: u16,
    body: Vec<u8>,
    send_ms: u128,
    wait_ms: u128,
    read_ms: u128,
}

fn winhttp_request(
    method: &str,
    url: &url::Url,
    headers: &[(&str, String)],
    body: Option<&[u8]>,
    timeout_secs: u32,
    cancel: Option<&CancelToken>,
    phase: Option<&PhaseTracker>,
) -> Result<HttpResponse> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        bail!("已取消");
    }
    let session = shared_session()?;
    let host_str = url.host_str().context("接口地址缺少主机名")?;
    // url crate includes brackets around IPv6 literal hosts; WinHttpConnect expects bare IPv6 or host.
    let clean_host = host_str.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(443);
    let is_https = url.scheme() == "https";
    let mut path_and_query = url.path().to_owned();
    if path_and_query.is_empty() {
        path_and_query.push('/');
    }
    if let Some(q) = url.query() {
        path_and_query.push('?');
        path_and_query.push_str(q);
    }

    let w_host = super::wide(clean_host);
    let w_method = super::wide(method);
    let w_path = super::wide(&path_and_query);

    let connect = unsafe { WinHttpConnect(session, w_host.as_ptr(), port, 0) };
    if connect.is_null() {
        bail!("连接失败，请检查网络和接口地址");
    }

    let flags = if is_https { WINHTTP_FLAG_SECURE } else { 0 };
    let request = unsafe {
        WinHttpOpenRequest(
            connect,
            w_method.as_ptr(),
            w_path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        )
    };
    if request.is_null() {
        unsafe {
            WinHttpCloseHandle(connect);
        }
        bail!("无法创建网络请求");
    }

    if let Some(tok) = cancel
        && !tok.attach(request)
    {
        unsafe {
            WinHttpCloseHandle(connect);
        }
        bail!("已取消");
    }

    let result = (|| -> Result<HttpResponse> {
        unsafe {
            let redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            WinHttpSetOption(
                request,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&raw const redirect_policy).cast(),
                4,
            );
            let timeout_ms = (timeout_secs.clamp(5, 600) as i32) * 1000;
            WinHttpSetTimeouts(request, 10_000, 10_000, timeout_ms, timeout_ms);
            for (k, v) in headers {
                let line = super::wide(&format!("{k}: {v}\r\n"));
                WinHttpAddRequestHeaders(
                    request,
                    line.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                );
            }
            let (body_ptr, body_len) = match body {
                Some(b) if !b.is_empty() => (b.as_ptr() as *mut std::ffi::c_void, b.len() as u32),
                _ => (null_mut(), 0),
            };
            if let Some(p) = phase {
                p.set(AiPhase::Sending);
            }
            let t_send = Instant::now();
            if WinHttpSendRequest(request, null(), 0, body_ptr, body_len, body_len, 0) == 0 {
                let err = std::io::Error::last_os_error();
                bail!("请求发送失败：{err}");
            }
            let send_ms = t_send.elapsed().as_millis();
            if let Some(p) = phase {
                p.set(AiPhase::WaitingModel);
            }
            let t_wait = Instant::now();
            if WinHttpReceiveResponse(request, null_mut()) == 0 {
                let err = std::io::Error::last_os_error();
                bail!("等待响应失败：{err}");
            }
            let wait_ms = t_wait.elapsed().as_millis();
            let t_read = Instant::now();
            let mut status: u32 = 0;
            let mut status_len: u32 = 4;
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut status_len,
                null_mut(),
            );
            let mut out = Vec::new();
            const MAX_BODY: usize = 16 * 1024 * 1024;
            loop {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    bail!("已取消");
                }
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(request, &mut avail) == 0 {
                    bail!("读取响应失败");
                }
                if avail == 0 {
                    break;
                }
                let to_read = (avail as usize).min(65536);
                if out.len() + to_read > MAX_BODY {
                    bail!("响应体积过大");
                }
                let old_len = out.len();
                out.resize(old_len + to_read, 0);
                let mut read: u32 = 0;
                if WinHttpReadData(
                    request,
                    out[old_len..].as_mut_ptr().cast(),
                    to_read as u32,
                    &mut read,
                ) == 0
                {
                    bail!("读取响应数据失败");
                }
                out.truncate(old_len + read as usize);
                if read == 0 {
                    break;
                }
            }
            Ok(HttpResponse {
                status: status as u16,
                body: out,
                send_ms,
                wait_ms,
                read_ms: t_read.elapsed().as_millis(),
            })
        }
    })();

    if let Some(tok) = cancel {
        tok.detach_and_close();
    } else {
        unsafe {
            WinHttpCloseHandle(request);
        }
    }
    unsafe {
        WinHttpCloseHandle(connect);
    }
    result
}

/// HTTPS (or loopback in tests) GET request that safely follows HTTPS->HTTPS redirects
/// (used for GitHub Release API and `objects.githubusercontent.com` asset downloads).
pub fn http_get_redirectable(
    url: &url::Url,
    headers: &[(&str, String)],
    timeout_secs: u32,
    max_bytes: usize,
    on_progress: Option<&dyn Fn(u64, u64)>,
) -> Result<(u16, Vec<u8>)> {
    let session = shared_session()?;
    let host_str = url.host_str().context("地址缺少主机名")?;
    let clean_host = host_str.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(443);
    let is_https = url.scheme() == "https";
    let mut path_and_query = url.path().to_owned();
    if path_and_query.is_empty() {
        path_and_query.push('/');
    }
    if let Some(q) = url.query() {
        path_and_query.push('?');
        path_and_query.push_str(q);
    }

    let w_host = super::wide(clean_host);
    let w_method = super::wide("GET");
    let w_path = super::wide(&path_and_query);

    let connect = unsafe { WinHttpConnect(session, w_host.as_ptr(), port, 0) };
    if connect.is_null() {
        bail!("连接更新服务器失败");
    }
    let flags = if is_https { WINHTTP_FLAG_SECURE } else { 0 };
    let request = unsafe {
        WinHttpOpenRequest(
            connect,
            w_method.as_ptr(),
            w_path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        )
    };
    if request.is_null() {
        unsafe { WinHttpCloseHandle(connect) };
        bail!("无法创建网络请求");
    }

    let result = (|| -> Result<(u16, Vec<u8>)> {
        unsafe {
            let redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
            WinHttpSetOption(
                request,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&raw const redirect_policy).cast(),
                4,
            );
            let timeout_ms = (timeout_secs.clamp(5, 600) as i32) * 1000;
            WinHttpSetTimeouts(request, 10_000, 15_000, timeout_ms, timeout_ms);
            for (k, v) in headers {
                let line = super::wide(&format!("{k}: {v}\r\n"));
                WinHttpAddRequestHeaders(
                    request,
                    line.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                );
            }
            if WinHttpSendRequest(request, null(), 0, null_mut(), 0, 0, 0) == 0 {
                bail!("请求发送失败：{}", std::io::Error::last_os_error());
            }
            if WinHttpReceiveResponse(request, null_mut()) == 0 {
                bail!("等待服务器响应失败：{}", std::io::Error::last_os_error());
            }
            let mut status: u32 = 0;
            let mut status_len: u32 = 4;
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut status_len,
                null_mut(),
            );
            let mut content_len_buf = [0u16; 32];
            let mut cl_bytes = (content_len_buf.len() * 2) as u32;
            let total_hint = if WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_CONTENT_LENGTH,
                null(),
                content_len_buf.as_mut_ptr().cast(),
                &mut cl_bytes,
                null_mut(),
            ) != 0
            {
                super::from_wide_nul(&content_len_buf[..(cl_bytes as usize / 2).min(32)])
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(0)
            } else {
                0
            };

            let mut out = if total_hint > 0 && (total_hint as usize) <= max_bytes {
                Vec::with_capacity(total_hint as usize)
            } else {
                Vec::new()
            };
            loop {
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(request, &mut avail) == 0 {
                    bail!("读取下载数据失败");
                }
                if avail == 0 {
                    break;
                }
                let to_read = (avail as usize).min(65536);
                if out.len() + to_read > max_bytes {
                    bail!("下载文件体积超出安全上限");
                }
                let old_len = out.len();
                out.resize(old_len + to_read, 0);
                let mut read: u32 = 0;
                if WinHttpReadData(
                    request,
                    out[old_len..].as_mut_ptr().cast(),
                    to_read as u32,
                    &mut read,
                ) == 0
                {
                    bail!("读取下载块失败");
                }
                out.truncate(old_len + read as usize);
                if let Some(cb) = on_progress {
                    cb(out.len() as u64, total_hint);
                }
                if read == 0 {
                    break;
                }
            }
            Ok((status as u16, out))
        }
    })();

    unsafe {
        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
    }
    result
}

pub fn list_models_async(
    ticket: u64,
    endpoint: String,
    key: Zeroizing<String>,
    messages: bool,
    events: Sender<Event>,
    ctx: EguiContext,
) {
    std::thread::spawn(move || {
        let res = fetch_models(&endpoint, &key, messages);
        let _ = events.send(Event::Models(ticket, res));
        ctx.request_repaint_of(ViewportId::ROOT);
    });
}

fn append_path(base: &url::Url, suffix: &str) -> Result<url::Url> {
    let mut s = base.as_str().trim_end_matches('/').to_owned();
    s.push('/');
    s.push_str(suffix.trim_start_matches('/'));
    url::Url::parse(&s).context("接口地址无效")
}

fn fetch_models(endpoint: &str, key: &str, messages: bool) -> Result<Vec<String>, String> {
    let mut base = validate_endpoint(endpoint).map_err(|_| "请检查接口地址".to_owned())?;
    let mut path = base.path().trim_end_matches('/').to_owned();
    if let Some(stripped) = path.strip_suffix("/chat/completions") {
        path = stripped.to_owned();
    }
    if let Some(stripped) = path.strip_suffix("/messages") {
        path = stripped.to_owned();
    }
    base.set_path(&path);
    let needs_v1 = messages && !path.ends_with("/v1");
    let mut target = append_path(&base, if needs_v1 { "v1/models" } else { "models" })
        .map_err(|_| "请检查接口地址".to_owned())?;

    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor: Option<String> = None;

    for page_num in 0..20 {
        let mut req_url = target.clone();
        if let Some(ref c) = cursor {
            req_url
                .query_pairs_mut()
                .append_pair(if messages { "after_id" } else { "after" }, c);
        }
        let mut headers = vec![("Accept", "application/json".to_owned())];
        if !key.is_empty() {
            headers.push(("Authorization", format!("Bearer {key}")));
        }
        if messages {
            headers.push(("anthropic-version", "2023-06-01".to_owned()));
        }

        let resp = match winhttp_request("GET", &req_url, &headers, None, 12, None, None) {
            Ok(r) => r,
            Err(_) => return Err("连接失败，请检查网络和接口地址".into()),
        };

        if resp.status == 401 || resp.status == 403 {
            return Err("没有访问权限，请检查 API 密钥".into());
        }
        let host = target.host_str().unwrap_or("").to_ascii_lowercase();
        if (resp.status == 404 || resp.status == 405)
            && page_num == 0
            && target.path() == "/anthropic/v1/models"
            && matches!(host.as_str(), "api.minimax.cn" | "api.minimax.io")
        {
            target.set_path("/v1/models");
            cursor = None;
            continue;
        }
        if !(200..300).contains(&resp.status) {
            return Err(format!("列表不可用（{}），可手动填 ID", resp.status));
        }
        let text = std::str::from_utf8(&resp.body).unwrap_or("");
        let parsed = json::parse(text).ok();
        let models = parsed
            .as_ref()
            .and_then(|v| v.get("data").or_else(|| v.get("models")).or(Some(v)))
            .and_then(Value::as_array);
        let Some(models) = models else {
            return Err("未返回模型列表，可手动填 ID".into());
        };
        for item in models {
            let raw_id = item
                .as_str()
                .or_else(|| {
                    item.get("id")
                        .or_else(|| item.get("name"))
                        .or_else(|| item.get("model"))
                        .and_then(Value::as_str)
                });
            if let Some(name) = raw_id {
                let trimmed = name.trim();
                if !trimmed.is_empty()
                    && trimmed.len() <= 300
                    && !trimmed.chars().any(char::is_control)
                    && seen.insert(trimmed.to_owned())
                {
                    ids.push(trimmed.to_owned());
                }
            }
        }
        let has_more = parsed
            .as_ref()
            .and_then(|v| v.get("has_more"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if has_more {
            let last = parsed
                .as_ref()
                .and_then(|v| v.get("last_id"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if page_num >= 19 || last.as_deref().is_none_or(str::is_empty) || last == cursor {
                return Err("模型列表分页异常，请重试".into());
            }
            cursor = last;
        } else {
            break;
        }
    }

    if ids.is_empty() {
        Err("没有可用模型，可手动填 ID".into())
    } else {
        Ok(ids)
    }
}

fn prepare_image_part(input: &AiInput, messages: bool) -> Result<Value> {
    let rgba = match input {
        AiInput::ImageRgba(img) => img.clone(),
        AiInput::ImageBytes(bytes) => decode_image(bytes)
            .context("无法读取图片")?
            .into_rgba8(),
        AiInput::Text(_) => bail!("缺少图片输入"),
    };
    let (w, h) = (rgba.width() as f64, rgba.height() as f64);
    if w < 1.0 || h < 1.0 {
        bail!("图片尺寸无效");
    }
    // Cap long edge at 2048px and total pixels at 4,000,000 (same as macOS assistant.m).
    let scale = 1.0_f64.min((2048.0 / w.max(h)).min((4_000_000.0 / (w * h)).sqrt()));
    let nw = ((w * scale).round() as u32).max(1);
    let nh = ((h * scale).round() as u32).max(1);

    let resized = if nw != rgba.width() || nh != rgba.height() {
        image::imageops::resize(&rgba, nw, nh, FilterType::Triangle)
    } else {
        rgba
    };

    // Flatten onto white RGB background using a tight slice loop (drops alpha & metadata).
    let raw_rgba = resized.as_raw();
    let mut raw_rgb = Vec::with_capacity((nw as usize) * (nh as usize) * 3);
    for px in raw_rgba.chunks_exact(4) {
        let a = px[3] as u32;
        if a == 255 {
            raw_rgb.push(px[0]);
            raw_rgb.push(px[1]);
            raw_rgb.push(px[2]);
        } else {
            let inv = 255 - a;
            raw_rgb.push(((px[0] as u32 * a + 255 * inv) / 255) as u8);
            raw_rgb.push(((px[1] as u32 * a + 255 * inv) / 255) as u8);
            raw_rgb.push(((px[2] as u32 * a + 255 * inv) / 255) as u8);
        }
    }
    let rgb = RgbImage::from_raw(nw, nh, raw_rgb).context("图片格式转换失败")?;

    // Fast PNG (Sub filter + Fast zlib) avoids 500ms+ Adaptive PNG overhead on large screenshots.
    let mut png_bytes = Cursor::new(Vec::new());
    let png_ok = PngEncoder::new_with_quality(&mut png_bytes, CompressionType::Fast, PngFilter::Sub)
        .write_image(&rgb, nw, nh, image::ExtendedColorType::Rgb8)
        .is_ok();
    let chosen: Option<(&str, Vec<u8>)> = if png_ok && png_bytes.get_ref().len() <= 512 * 1024 {
        Some(("image/png", png_bytes.into_inner()))
    } else {
        let dyn_img = DynamicImage::ImageRgb8(rgb);
        let mut jpg_bytes = Cursor::new(Vec::new());
        let ok = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg_bytes, 88)
            .encode_image(&dyn_img)
            .is_ok();
        if ok && jpg_bytes.get_ref().len() <= 8 * 1024 * 1024 {
            Some(("image/jpeg", jpg_bytes.into_inner()))
        } else {
            None
        }
    };

    let Some((mime, bytes)) = chosen else {
        bail!("图片过大或无法编码，请缩小选区后重试。");
    };
    let b64 = json::base64_encode(&bytes);
    if messages {
        let mut source = BTreeMap::new();
        source.insert("type".into(), Value::String("base64".into()));
        source.insert("media_type".into(), Value::String(mime.into()));
        source.insert("data".into(), Value::String(b64));
        let mut obj = BTreeMap::new();
        obj.insert("type".into(), Value::String("image".into()));
        obj.insert("source".into(), Value::Object(source));
        Ok(Value::Object(obj))
    } else {
        let mut image_url = BTreeMap::new();
        image_url.insert("url".into(), Value::String(format!("data:{mime};base64,{b64}")));
        let mut obj = BTreeMap::new();
        obj.insert("type".into(), Value::String("image_url".into()));
        obj.insert("image_url".into(), Value::Object(image_url));
        Ok(Value::Object(obj))
    }
}

fn apply_generation(body: &mut BTreeMap<String, Value>, g: Generation, messages: bool, host: &str) {
    if g.max_tokens > 0 {
        let field = if !messages && host == "api.openai.com" {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        body.insert(field.into(), Value::Number(g.max_tokens as f64));
    }
    if let Some(temp) = g.temperature {
        body.insert("temperature".into(), Value::Number(temp as f64 / 100.0));
    }
    if let Some(top_p) = g.top_p {
        body.insert("top_p".into(), Value::Number(top_p as f64 / 100.0));
    }
    if g.thinking != Thinking::Default {
        let mode = g.thinking.key();
        if messages {
            let toggle = matches!(g.thinking, Thinking::Off | Thinking::Adaptive);
            let mut thinking = BTreeMap::new();
            thinking.insert(
                "type".into(),
                Value::String(if toggle { mode } else { "adaptive" }.into()),
            );
            body.insert("thinking".into(), Value::Object(thinking));
            if !toggle {
                let mut oc = BTreeMap::new();
                oc.insert("effort".into(), Value::String(mode.into()));
                body.insert("output_config".into(), Value::Object(oc));
            }
        } else {
            body.insert("reasoning_effort".into(), Value::String(mode.into()));
        }
    }
}

fn token_count(obj: Option<&Value>, field: &str) -> Option<i64> {
    let val = obj?.get(field)?.as_f64()?;
    if val >= 0.0 && val <= i32::MAX as f64 && val.fract() == 0.0 {
        Some(val as i64)
    } else {
        None
    }
}

fn extract_usage(
    json_val: Option<&Value>,
    messages: bool,
    model: &str,
    action: AiAction,
    limited: bool,
    duration_ms: i64,
) -> Usage {
    let usage = json_val.and_then(|v| v.get("usage")).filter(|v| v.as_object().is_some());
    let mut input = if messages {
        token_count(usage, "input_tokens").or_else(|| token_count(usage, "prompt_tokens"))
    } else {
        token_count(usage, "prompt_tokens").or_else(|| token_count(usage, "input_tokens"))
    };
    let output = if messages {
        token_count(usage, "output_tokens").or_else(|| token_count(usage, "completion_tokens"))
    } else {
        token_count(usage, "completion_tokens").or_else(|| token_count(usage, "output_tokens"))
    };
    let mut total = token_count(usage, "total_tokens");
    let (cache_read, cache_write, reasoning) = if messages {
        let cr = token_count(usage, "cache_read_input_tokens");
        let cw = token_count(usage, "cache_creation_input_tokens");
        if let Some(inp) = input.as_mut() {
            *inp += cr.unwrap_or(0) + cw.unwrap_or(0);
        }
        (cr, cw, token_count(usage, "thinking_tokens"))
    } else {
        (
            token_count(usage.and_then(|u| u.get("prompt_tokens_details")), "cached_tokens"),
            None,
            token_count(
                usage.and_then(|u| u.get("completion_tokens_details")),
                "reasoning_tokens",
            ),
        )
    };
    if total.is_none()
        && let (Some(i), Some(o)) = (input, output)
    {
        total = Some(i + o);
    }
    Usage {
        at: now_ms(),
        action,
        model: model.to_owned(),
        counts: Counts {
            input,
            output,
            total,
        },
        cache_read,
        cache_write,
        reasoning,
        duration_ms: Some(duration_ms),
        limited,
    }
}

fn extract_reply(json_val: Option<&Value>, messages: bool) -> (Option<String>, bool) {
    let Some(obj) = json_val else {
        return (None, false);
    };
    if messages {
        let limited = obj.get("stop_reason").and_then(Value::as_str) == Some("max_tokens");
        let Some(blocks) = obj.get("content").and_then(Value::as_array) else {
            return (None, limited);
        };
        let parts: Vec<&str> = blocks
            .iter()
            .filter_map(|b| {
                (b.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| b.get("text").and_then(Value::as_str))
                    .flatten()
                    .filter(|s| !s.is_empty())
            })
            .collect();
        let joined = (!parts.is_empty()).then(|| parts.join("\n"));
        (joined, limited)
    } else {
        let item = obj
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first());
        let Some(item) = item else {
            return (None, false);
        };
        let limited = item.get("finish_reason").and_then(Value::as_str) == Some("length");
        let text = item
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        (text, limited)
    }
}

pub fn stage_label(action: AiAction) -> &'static str {
    match action {
        AiAction::Translate => "正在翻译…",
        AiAction::Extract => "正在提取信息…",
        AiAction::Summarize => "正在总结…",
        AiAction::VisionOcr => "AI 正在识别图片…",
        AiAction::VisionExtract => "AI 正在提取图片信息…",
        AiAction::VisionTranslate => "AI 正在翻译图片…",
        AiAction::VisionSummarize => "AI 正在总结图片…",
    }
}

pub fn spawn_ai_job(
    settings: AiSettings,
    spec: AiJobSpec,
    cancel: Arc<CancelToken>,
    phase: Arc<PhaseTracker>,
    events: Sender<Event>,
    outcomes: Sender<AiOutcome>,
    ctx: EguiContext,
) {
    std::thread::spawn(move || {
        let outcome = run_ai_job(&settings, &spec, &cancel, &phase, &events, &ctx);
        if !cancel.is_cancelled() {
            let _ = outcomes.send(outcome);
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    });
}

fn try_local_ocr_text(input: &AiInput, prefer_oneocr: bool) -> Option<String> {
    let overlay = match input {
        AiInput::ImageRgba(img) => super::ocr::recognize_rgba_with_mode(img, prefer_oneocr).ok()?,
        AiInput::ImageBytes(bytes) => {
            let rgba = decode_image(bytes).ok()?.into_rgba8();
            super::ocr::recognize_rgba_with_mode(&rgba, prefer_oneocr).ok()?
        }
        AiInput::Text(_) => return None,
    };
    let text = overlay.all_text();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn run_ai_job(
    settings: &AiSettings,
    spec: &AiJobSpec,
    cancel: &CancelToken,
    phase: &PhaseTracker,
    events: &Sender<Event>,
    ctx: &EguiContext,
) -> AiOutcome {
    let t_start = Instant::now();
    phase.set(AiPhase::Preparing);
    let mut direct = matches!(
        spec.action,
        AiAction::VisionOcr
            | AiAction::VisionExtract
            | AiAction::VisionTranslate
            | AiAction::VisionSummarize
    );
    let ocr_text = if settings.ocr_before_ai
        && matches!(
            spec.action,
            AiAction::VisionTranslate | AiAction::VisionExtract | AiAction::VisionSummarize
        ) {
        try_local_ocr_text(&spec.input, settings.prefer_oneocr)
    } else {
        None
    };
    if ocr_text.is_some() {
        direct = false;
    }

    let config = &settings.config;
    let model_id = config.model_for(direct).trim().to_owned();
    let base_raw = config.endpoint.trim().trim_end_matches('/');

    let fail = |msg: String, needs_config: bool| AiOutcome::Failed {
        job_id: spec.id,
        error: msg,
        needs_config,
        spec: spec.clone(),
    };

    if base_raw.is_empty() || model_id.is_empty() {
        return fail("请在「偏好设置 → AI」中配置接口和对应的模型。".into(), true);
    }
    let Ok(base) = validate_endpoint(base_raw) else {
        return fail("请在「偏好设置 → AI」中配置有效的接口地址。".into(), true);
    };

    let messages = config.messages_api();
    let gen_cfg = config.generation[direct as usize];
    let prompt_idx = match spec.action {
        AiAction::VisionTranslate => AiAction::Translate as usize - 1,
        AiAction::VisionSummarize => AiAction::Summarize as usize - 1,
        AiAction::VisionExtract if !direct => AiAction::Extract as usize - 1,
        other => other as usize - 1,
    };
    let prompt = config.prompts[prompt_idx].clone();

    let content_val = if let Some(text) = ocr_text {
        Value::String(text)
    } else if direct {
        match prepare_image_part(&spec.input, messages) {
            Ok(img_part) => {
                let mut text_part = BTreeMap::new();
                text_part.insert("type".into(), Value::String("text".into()));
                text_part.insert("text".into(), Value::String("请按要求处理这张图片。".into()));
                Value::Array(vec![Value::Object(text_part), img_part])
            }
            Err(e) => return fail(e.to_string(), false),
        }
    } else {
        match &spec.input {
            AiInput::Text(s) if !s.is_empty() => Value::String(s.clone()),
            _ => return fail("没有可处理的文字".into(), false),
        }
    };

    if cancel.is_cancelled() {
        return fail("已取消".into(), false);
    }

    let url = if !messages {
        if base.path().ends_with("/chat/completions") {
            base.clone()
        } else {
            match append_path(&base, "chat/completions") {
                Ok(u) => u,
                Err(_) => return fail("接口地址无效".into(), true),
            }
        }
    } else if base.path().ends_with("/v1/messages") {
        base.clone()
    } else {
        let suffix = if base.path().ends_with("/v1") {
            "messages"
        } else {
            "v1/messages"
        };
        match append_path(&base, suffix) {
            Ok(u) => u,
            Err(_) => return fail("接口地址无效".into(), true),
        }
    };

    let host = base.host_str().unwrap_or("").to_ascii_lowercase();
    let mut body_map = BTreeMap::new();
    apply_generation(&mut body_map, gen_cfg, messages, &host);
    body_map.insert("model".into(), Value::String(model_id.clone()));

    let mut user_msg = BTreeMap::new();
    user_msg.insert("role".into(), Value::String("user".into()));
    user_msg.insert("content".into(), content_val);

    if messages {
        body_map.insert("system".into(), Value::String(prompt));
        body_map.insert("messages".into(), Value::Array(vec![Value::Object(user_msg)]));
    } else {
        let mut sys_msg = BTreeMap::new();
        sys_msg.insert("role".into(), Value::String("system".into()));
        sys_msg.insert("content".into(), Value::String(prompt));
        body_map.insert(
            "messages".into(),
            Value::Array(vec![Value::Object(sys_msg), Value::Object(user_msg)]),
        );
    }

    let payload = Value::Object(body_map).to_json_string();
    let mut headers = vec![("Content-Type", "application/json".to_owned())];
    if !settings.key.is_empty() {
        headers.push(("Authorization", format!("Bearer {}", settings.key.as_str())));
    }
    if messages {
        headers.push(("anthropic-version", "2023-06-01".to_owned()));
    }

    let prep_ms = t_start.elapsed().as_millis();
    let started = Instant::now();
    let resp = match winhttp_request(
        "POST",
        &url,
        &headers,
        Some(payload.as_bytes()),
        gen_cfg.timeout_secs.max(5),
        Some(cancel),
        Some(phase),
    ) {
        Ok(r) => r,
        Err(e) => return fail(e.to_string(), false),
    };
    let duration_ms = started.elapsed().as_millis() as i64;
    if std::env::var_os("ZHEYE_TIMING").is_some() {
        eprintln!(
            "AI {} | prep {}ms | send {}ms | model_wait {}ms | read {}ms | payload {}KB",
            if direct { "image" } else { "text" },
            prep_ms,
            resp.send_ms,
            resp.wait_ms,
            resp.read_ms,
            payload.len() / 1024
        );
    }

    let parsed = std::str::from_utf8(&resp.body)
        .ok()
        .and_then(|s| json::parse(s).ok());
    let (reply, limited) = extract_reply(parsed.as_ref(), messages);

    let has_usage = parsed
        .as_ref()
        .and_then(|v| v.get("usage"))
        .is_some_and(|v| v.as_object().is_some());
    if (200..300).contains(&resp.status) || has_usage {
        let usage = extract_usage(
            parsed.as_ref(),
            messages,
            &model_id,
            spec.action,
            limited,
            duration_ms,
        );
        let _ = events.send(Event::Usage(usage));
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    if cancel.is_cancelled() {
        return fail("已取消".into(), false);
    }

    if direct && matches!(resp.status, 400 | 415 | 422) {
        return fail(
            format!(
                "图片请求失败（{}），请检查多模态模型及其参数。",
                resp.status
            ),
            false,
        );
    }
    if !(200..300).contains(&resp.status) || resp.body.is_empty() {
        return fail(
            format!(
                "AI 请求失败（{}），请检查接口、模型与密钥。",
                resp.status
            ),
            false,
        );
    }
    if limited {
        return fail(
            "达到输出上限，结果不完整。请提高最大输出或降低思考深度。".into(),
            false,
        );
    }
    let Some(text) = reply else {
        return fail("接口没有返回文字结果".into(), false);
    };
    AiOutcome::Done {
        job_id: spec.id,
        action: spec.action,
        source: spec.source,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_prep_is_fast_on_large_screenshot() {
        let img = image::RgbaImage::from_fn(2560, 1440, |x, y| {
            let v = ((x.wrapping_mul(31) ^ y.wrapping_mul(17)) & 0xFF) as u8;
            image::Rgba([v, v.wrapping_add(40), v.wrapping_add(80), 255])
        });
        let t = Instant::now();
        let part = prepare_image_part(&AiInput::ImageRgba(img), false).unwrap();
        let elapsed_ms = t.elapsed().as_millis();
        eprintln!("2560x1440 image prep elapsed: {elapsed_ms}ms");
        assert!(part.get("image_url").is_some());
        assert!(elapsed_ms < 2000, "image prep took {elapsed_ms}ms");
    }

    #[test]
    fn loopback_minimax_records_usage_into_store() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::mpsc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = r#"{"id":"msg_1","type":"message","role":"assistant","content":[{"type":"text","text":"测试译文"}],"stop_reason":"end_turn","usage":{"input_tokens":123,"output_tokens":45,"cache_read_input_tokens":10}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.flush().unwrap();
        });

        let mut cfg = AiConfig::default();
        cfg.provider = "MiniMax".into();
        cfg.endpoint = format!("http://{addr}/anthropic");
        cfg.model = "MiniMax-M4".into();
        cfg.normalize();

        let settings = AiSettings {
            config: cfg,
            key: Zeroizing::new("test-key".into()),
            ocr_before_ai: false,
            prefer_oneocr: false,
        };
        let spec = AiJobSpec {
            id: 1,
            action: AiAction::Translate,
            source: AiSource::Clipboard,
            input: AiInput::Text("hello".into()),
            has_capture_owner: false,
        };
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let phase = PhaseTracker::new();
        let ctx = EguiContext::default();
        let outcome = run_ai_job(&settings, &spec, &cancel, &phase, &tx, &ctx);
        server.join().unwrap();

        match outcome {
            AiOutcome::Done { text, .. } => assert_eq!(text, "测试译文"),
            AiOutcome::Failed { error, .. } => panic!("unexpected failure: {error}"),
        }
        let ev = rx.try_recv().expect("expected Event::Usage");
        let Event::Usage(usage) = ev else {
            panic!("expected Usage event");
        };
        assert_eq!(usage.counts.input, Some(133));
        assert_eq!(usage.counts.output, Some(45));
        assert_eq!(usage.counts.total, Some(178));

            let dir = tempfile::tempdir().unwrap();
            let store = crate::store::Store::open(dir.path()).unwrap();
            store.record_usage(usage).unwrap();
            let page7 = store
                .usage_page(crate::usage::Filter { days: 7, page: 0 })
                .unwrap();
            assert_eq!(page7.requests, 1);
            assert_eq!(page7.totals.total, Some(178));
            let page1 = store
                .usage_page(crate::usage::Filter { days: 1, page: 0 })
                .unwrap();
            assert_eq!(page1.requests, 1);
        }

        #[test]
        fn multi_call_worker_records_every_ai_action() {
            use std::io::{Read, Write};
            use std::net::TcpListener;
            use std::time::Duration;

            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                for i in 0..3 {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut buf = [0u8; 8192];
                    let _ = stream.read(&mut buf);
                    let body = format!(
                        r#"{{"id":"msg_{i}","type":"message","role":"assistant","content":[{{"type":"text","text":"ok-{i}"}}],"stop_reason":"end_turn","usage":{{"input_tokens":100,"output_tokens":50}}}}"#
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                    stream.flush().unwrap();
                }
            });

            let dir = tempfile::tempdir().unwrap();
            let ctx = EguiContext::default();
            let worker = crate::worker::Worker::start(dir.path().to_path_buf(), ctx.clone()).unwrap();
            // Wait for Setup
            assert!(matches!(
                worker.rx.recv_timeout(Duration::from_secs(3)).unwrap(),
                crate::worker::Event::Setup(..)
            ));
            let native = crate::native_ui::NativeUi::new(&ctx);
            let mut cfg = AiConfig::default();
            cfg.provider = "MiniMax".into();
            cfg.endpoint = format!("http://{addr}/anthropic");
            cfg.model = "DeepSeek-Flash".into();
            cfg.vision_model = "DeepSeek-Flash".into();
            cfg.normalize();
            assert!(native.ai_config(&cfg, "k"));

            let snap = crate::model::Snapshot::local(crate::model::TEXT, b"hello".to_vec());
            for action in [AiAction::Translate, AiAction::Extract, AiAction::Summarize] {
                native.assistant(&snap, action);
                let ev = native.events.recv_timeout(Duration::from_secs(5)).unwrap();
                let Event::Usage(u) = ev else {
                    panic!("expected Usage event");
                };
                worker.tx.send(crate::worker::Job::RecordUsage(u)).unwrap();
                assert!(matches!(
                    worker.rx.recv_timeout(Duration::from_secs(3)).unwrap(),
                    crate::worker::Event::UsageChanged
                ));
            }
            server.join().unwrap();

            worker
                .tx
                .send(crate::worker::Job::Usage(crate::usage::Filter {
                    days: 1,
                    page: 0,
                }))
                .unwrap();
            let page = match worker.rx.recv_timeout(Duration::from_secs(3)).unwrap() {
                crate::worker::Event::Usage(p) => p,
                _ => panic!("expected Usage page"),
            };
            assert_eq!(page.requests, 3);
            assert_eq!(page.totals.total, Some(450));
        }

    #[test]
    fn ocr_before_ai_sends_pure_text_to_text_model_and_records_usage() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::mpsc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut expected_total: Option<usize> = None;
            loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if expected_total.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let head = String::from_utf8_lossy(&raw[..pos]);
                    let cl = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected_total = Some(pos + 4 + cl);
                }
                if let Some(tot) = expected_total
                    && raw.len() >= tot
                {
                    break;
                }
            }
            let req = String::from_utf8_lossy(&raw).into_owned();
            let body = r#"{"id":"msg_ocr","type":"message","role":"assistant","content":[{"type":"text","text":"Zheye 2026"}],"stop_reason":"end_turn","usage":{"input_tokens":42,"output_tokens":12}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.flush().unwrap();
            req
        });

        let mut img = image::RgbaImage::from_pixel(520, 140, image::Rgba([255, 255, 255, 255]));
        super::super::draw_text_on_rgba(
            &mut img,
            24,
            34,
            "折页测试 2026",
            36.0,
            [20, 20, 20, 255],
            None,
        );

        let mut cfg = AiConfig::default();
        cfg.provider = "MiniMax".into();
        cfg.endpoint = format!("http://{addr}/anthropic");
        cfg.model = "MiniMax-Fast-Text".into();
        cfg.vision_model = "Slow-Vision-Model".into();
        cfg.normalize();

        let settings = AiSettings {
            config: cfg,
            key: Zeroizing::new("test-key".into()),
            ocr_before_ai: true,
            prefer_oneocr: false,
        };
        let spec = AiJobSpec {
            id: 9,
            action: AiAction::VisionTranslate,
            source: AiSource::Clipboard,
            input: AiInput::ImageRgba(img),
            has_capture_owner: false,
        };
        let (tx, rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let phase = PhaseTracker::new();
        let ctx = EguiContext::default();
        let outcome = run_ai_job(&settings, &spec, &cancel, &phase, &tx, &ctx);
        let captured_req = server.join().unwrap();

        match outcome {
            AiOutcome::Done { text, .. } => assert_eq!(text, "Zheye 2026"),
            AiOutcome::Failed { error, .. } => panic!("unexpected failure: {error}"),
        }
        assert!(captured_req.contains("MiniMax-Fast-Text"));
        assert!(!captured_req.contains("Slow-Vision-Model"));
        assert!(!captured_req.contains("base64"));
        let Event::Usage(u) = rx.try_recv().expect("expected usage") else {
            panic!("expected usage event");
        };
        assert_eq!(u.model, "MiniMax-Fast-Text");
        assert_eq!(u.action, AiAction::VisionTranslate);
    }

    #[test]
    fn parses_openai_and_anthropic_replies_and_usage() {
        let openai = json::parse(
            r#"{
              "choices":[{"finish_reason":"stop","message":{"content":"你好"}}],
              "usage":{
                "prompt_tokens":120,
                "completion_tokens":30,
                "total_tokens":150,
                "prompt_tokens_details":{"cached_tokens":20},
                "completion_tokens_details":{"reasoning_tokens":10}
              }
            }"#,
        )
        .unwrap();
        let (text, limited) = extract_reply(Some(&openai), false);
        assert_eq!(text.as_deref(), Some("你好"));
        assert!(!limited);
        let u = extract_usage(Some(&openai), false, "gpt-5", AiAction::Translate, false, 420);
        assert_eq!(u.counts.input, Some(120));
        assert_eq!(u.counts.output, Some(30));
        assert_eq!(u.counts.total, Some(150));
        assert_eq!(u.cache_read, Some(20));
        assert_eq!(u.reasoning, Some(10));

        let anthropic = json::parse(
            r#"{
              "stop_reason":"max_tokens",
              "content":[{"type":"thinking","thinking":"..."},{"type":"text","text":"段落1"},{"type":"text","text":"段落2"}],
              "usage":{
                "input_tokens":100,
                "cache_read_input_tokens":40,
                "cache_creation_input_tokens":10,
                "output_tokens":50,
                "thinking_tokens":12
              }
            }"#,
        )
        .unwrap();
        let (text, limited) = extract_reply(Some(&anthropic), true);
        assert_eq!(text.as_deref(), Some("段落1\n段落2"));
        assert!(limited);
        let u = extract_usage(
            Some(&anthropic),
            true,
            "MiniMax-M4",
            AiAction::VisionOcr,
            true,
            900,
        );
        assert_eq!(u.counts.input, Some(150));
        assert_eq!(u.counts.output, Some(50));
        assert_eq!(u.counts.total, Some(200));
        assert_eq!(u.cache_read, Some(40));
        assert_eq!(u.cache_write, Some(10));
        assert_eq!(u.reasoning, Some(12));
    }
}
