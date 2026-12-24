use std::{io::Cursor, path::PathBuf};

use crate::model::{
    FILE_URL, HTML, MAX_CLIP_BYTES, PNG, RTF, Representation, Snapshot, TEXT, decode_image,
};
use anyhow::{Context, Result, ensure};
use clipboard_win::{
    Clipboard as Guard,
    formats::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT},
    raw,
};
use image::{DynamicImage, ImageDecoder, ImageFormat, codecs::bmp::BmpDecoder};

const RESTORED: &str = "io.zheye.restored";

fn format(name: &str) -> Result<u32> {
    raw::register_format(name)
        .map(|id| id.get())
        .context("无法注册剪贴板格式")
}

fn check_size(id: u32) -> Result<()> {
    let size = raw::size(id).context("无法读取剪贴板数据长度")?.get();
    ensure!(size <= MAX_CLIP_BYTES, "剪贴板内容超过 64 MiB");
    Ok(())
}

fn bytes(id: u32) -> Result<Vec<u8>> {
    check_size(id)?;
    let mut data = Vec::new();
    raw::get_vec(id, &mut data)?;
    Ok(data)
}

fn allow_history(value: &[u8]) -> bool {
    matches!(value.get(..4), Some([1, 0, 0, 0]))
}

fn excluded() -> Result<bool> {
    for name in [
        RESTORED,
        "ExcludeClipboardContentFromMonitorProcessing",
        "Clipboard Viewer Ignore",
    ] {
        if raw::is_format_avail(format(name)?) {
            return Ok(true);
        }
    }
    let history = format("CanIncludeInClipboardHistory")?;
    Ok(raw::is_format_avail(history) && !allow_history(&bytes(history)?))
}

fn files(paths: Vec<PathBuf>) -> Result<Snapshot> {
    let mut clip = Snapshot::default();
    let mut total = 0;
    for path in paths {
        let url = url::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("文件路径无效"))?;
        total += url.as_str().len();
        ensure!(total <= MAX_CLIP_BYTES, "文件列表过长");
        clip.items.push(vec![Representation {
            format: FILE_URL.into(),
            data: url.to_string().into_bytes(),
        }]);
    }
    Ok(clip)
}

fn png_from_dib(data: &[u8]) -> Result<Vec<u8>> {
    // BITMAPV4/V5 store BI_BITFIELDS masks inside the header. image 0.25.10's
    // headerless reader skips another 12 bytes, so give it an explicit pixel offset.
    let header = u32::from_le_bytes(data.get(..4).context("图片头不完整")?.try_into()?);
    let mut bmp = Vec::new();
    let decoder = if matches!(header, 108 | 124) && data.get(16..20) == Some(&3u32.to_le_bytes()) {
        ensure!(data.len() >= header as usize, "图片头不完整");
        let colors = u32::from_le_bytes(data[32..36].try_into()?);
        let offset = header as u64 + 4 * colors as u64;
        ensure!(offset <= data.len() as u64, "图片偏移量无效");
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(data.len() as u32 + 14).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&(offset as u32 + 14).to_le_bytes());
        bmp.extend_from_slice(data);
        BmpDecoder::new(Cursor::new(bmp.as_slice()))?
    } else {
        BmpDecoder::new_without_file_header(Cursor::new(data))?
    };
    let (w, h) = decoder.dimensions();
    ensure!(
        w <= 12_000 && h <= 40_000 && decoder.total_bytes() <= 160 * 1024 * 1024,
        "图片尺寸过大"
    );
    let mut out = Cursor::new(Vec::new());
    DynamicImage::from_decoder(decoder)?.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn dib_from_image(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    decode_image(data)?
        .to_rgba8()
        .write_to(&mut out, ImageFormat::Bmp)?;
    // CF_DIB starts at the info header, after the 14-byte BMP file header.
    Ok(out.into_inner().split_off(14))
}

enum Payload<'a> {
    Text {
        text: String,
        html: Option<(u32, &'a [u8])>,
        rtf: Option<(u32, &'a [u8])>,
    },
    Files(Vec<String>),
    Image {
        dib: Vec<u8>,
        png: Option<(u32, &'a [u8])>,
    },
}

impl<'a> Payload<'a> {
    fn prepare(clip: &'a Snapshot) -> Result<Self> {
        let paths = clip
            .paths()
            .map(|p| {
                p.and_then(|p| p.into_os_string().into_string().ok())
                    .context("文件路径无效")
            })
            .collect::<Result<Vec<_>>>()?;
        if !paths.is_empty() {
            return Ok(Self::Files(paths));
        }
        if let Some(part) = clip.image_format() {
            let dib = dib_from_image(&part.data)?;
            let png = if part.format == PNG {
                Some((format("PNG")?, part.data.as_slice()))
            } else {
                None
            };
            return Ok(Self::Image { dib, png });
        }
        let text = clip.plain_text();
        ensure!(!text.is_empty() && !text.contains('\0'), "没有可写入的文本");
        let html = clip
            .representations()
            .find(|p| p.format == HTML)
            .and_then(|p| format("HTML Format").ok().map(|id| (id, p.data.as_slice())));
        let rtf = clip
            .representations()
            .find(|p| p.format == RTF)
            .and_then(|p| format("Rich Text Format").ok().map(|id| (id, p.data.as_slice())));
        Ok(Self::Text { text, html, rtf })
    }
}

pub struct Clipboard {
    observed: Option<std::num::NonZeroU32>,
}

impl Clipboard {
    pub fn new() -> Self {
        Self {
            observed: raw::seq_num(),
        }
    }

    pub fn paste_text() -> Option<String> {
        clipboard_win::get_clipboard_string()
            .ok()
            .filter(|s| !s.is_empty())
    }

    pub fn reset_observation(&mut self) {
        self.observed = raw::seq_num();
    }

    pub fn poll(&mut self) -> Result<Option<Snapshot>> {
        let now = raw::seq_num();
        if now == self.observed {
            return Ok(None);
        }
        // The owner can still be populating delayed formats. Retry a busy board on the next tick.
        let Ok(guard) = Guard::new() else {
            return Ok(None);
        };
        let result = Self::read_open(guard);
        if now != raw::seq_num() {
            return Ok(None);
        }
        self.observed = now;
        result
    }

    pub fn read(&self) -> Result<Option<Snapshot>> {
        Self::read_open(Guard::new_attempts(10).context("剪贴板正忙")?)
    }

    fn read_open(guard: Guard) -> Result<Option<Snapshot>> {
        if excluded()? {
            return Ok(None);
        }
        let png = format("PNG")?;
        let mut clip = if raw::is_format_avail(CF_HDROP) {
            check_size(CF_HDROP)?;
            let mut paths = Vec::new();
            raw::get_file_list_path(&mut paths)?;
            drop(guard);
            files(paths)?
        } else if raw::is_format_avail(png) {
            Snapshot::local(PNG, bytes(png)?)
        } else if let Some(id) = raw::which_format_avail(&[CF_DIB, CF_DIBV5]) {
            let data = bytes(id.get())?;
            drop(guard);
            Snapshot::local(PNG, png_from_dib(&data)?)
        } else if raw::is_format_avail(CF_UNICODETEXT) {
            check_size(CF_UNICODETEXT)?;
            let mut data = Vec::new();
            raw::get_string(&mut data)?;
            let mut parts = vec![Representation {
                format: TEXT.into(),
                data,
            }];
            if let Ok(html_fmt) = format("HTML Format")
                && raw::is_format_avail(html_fmt)
                && let Ok(html_bytes) = bytes(html_fmt)
                && !html_bytes.is_empty()
            {
                parts.push(Representation {
                    format: HTML.into(),
                    data: html_bytes,
                });
            }
            if let Ok(rtf_fmt) = format("Rich Text Format")
                && raw::is_format_avail(rtf_fmt)
                && let Ok(rtf_bytes) = bytes(rtf_fmt)
                && !rtf_bytes.is_empty()
            {
                parts.push(Representation {
                    format: RTF.into(),
                    data: rtf_bytes,
                });
            }
            Snapshot {
                items: vec![parts],
                ..Snapshot::default()
            }
        } else {
            return Ok(None);
        };
        let (owner, inferred) = unsafe {
            let own = windows_sys::Win32::System::DataExchange::GetClipboardOwner();
            if !own.is_null() {
                (own, false)
            } else {
                (
                    windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow(),
                    true,
                )
            }
        };
        if let Some((name, _)) = crate::win::process_info_for_hwnd(owner) {
            clip.source = Some(name);
            clip.source_inferred = inferred;
        } else {
            clip.source = None;
        }
        ensure!(clip.bytes() <= MAX_CLIP_BYTES, "剪贴板内容超过 64 MiB");
        Ok((clip.bytes() > 0).then_some(clip))
    }

    pub fn write(&mut self, clip: &Snapshot) -> Result<()> {
        let marker = format(RESTORED)?;
        let payload = Payload::prepare(clip)?;
        // The UI thread owns the history window. Do all conversion before opening the board.
        let owner = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
        let _guard = Guard::new_attempts_for(owner, 10).context("剪贴板正忙")?;
        match payload {
            Payload::Files(paths) => raw::set_file_list(&paths)?,
            Payload::Image { dib, png } => {
                raw::set(CF_DIB, &dib)?;
                if let Some((id, data)) = png {
                    raw::set_without_clear(id, data)?;
                }
            }
            Payload::Text { text, html, rtf } => {
                raw::set_string(&text)?;
                if let Some((id, data)) = html {
                    let _ = raw::set_without_clear(id, data);
                }
                if let Some((id, data)) = rtf {
                    let _ = raw::set_without_clear(id, data);
                }
            }
        }
        raw::set_without_clear(marker, &[1])?;
        self.reset_observation();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::Command, ptr::null};
    use windows_sys::{Win32::System::StationsAndDesktops::*, core::w};

    #[test]
    fn history_flag_requires_an_explicit_true_dword() {
        assert!(allow_history(&1u32.to_le_bytes()));
        assert!(!allow_history(&0u32.to_le_bytes()));
        assert!(!allow_history(&[1]));
    }

    #[test]
    fn prepare_unicode_after_restart() -> Result<()> {
        let text = "折页 🪟\r\n第二行";
        let dir = tempfile::tempdir()?;
        let clip = Snapshot::local(TEXT, text.as_bytes().to_vec());
        let id = crate::store::Store::open(dir.path())?.insert(&clip)?;
        let saved = crate::store::Store::open(dir.path())?.load(id)?;
        assert!(matches!(Payload::prepare(&saved)?, Payload::Text { text: s, .. } if s == text));
        assert!(Payload::prepare(&Snapshot::default()).is_err());
        Ok(())
    }

    #[test]
    fn dib_round_trip_preserves_alpha_and_row_order() -> Result<()> {
        let mut image = image::RgbaImage::from_pixel(3, 2, image::Rgba([64, 128, 255, 150]));
        image.put_pixel(0, 1, image::Rgba([0, 255, 123, 255]));
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png)?;
        let dib = dib_from_image(png.get_ref())?;
        assert_eq!(decode_image(&png_from_dib(&dib)?)?.to_rgba8(), image);
        assert!(png_from_dib(&dib[..12]).is_err());
        Ok(())
    }

    #[test]
    fn file_list_survives_restart_and_invalid_paths_are_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let paths = [dir.path().join("空 格 #1.txt"), dir.path().join("100%.png")];
        let clip = files(paths.to_vec())?;
        let id = crate::store::Store::open(dir.path())?.insert(&clip)?;
        let restored = crate::store::Store::open(dir.path())?.load(id)?;
        assert_eq!(restored.paths().flatten().collect::<Vec<_>>(), paths);
        let Payload::Files(output) = Payload::prepare(&restored)? else {
            panic!("expected CF_HDROP")
        };
        assert_eq!(
            output.into_iter().map(PathBuf::from).collect::<Vec<_>>(),
            paths
        );
        assert!(files(vec![PathBuf::from("relative")]).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires permission to create a private Windows window station"]
    fn windows_clipboard_round_trip() -> Result<()> {
        // Run only this test in a child with its own window station and clipboard.
        const CHILD: &str = "ZHEYE_CLIP_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = Command::new(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "clipboard::windows::tests::windows_clipboard_round_trip",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .status()?;
            ensure!(status.success(), "隔离剪贴板测试失败");
            return Ok(());
        }
        unsafe {
            let name: Vec<u16> = format!("ZheyeTest-{}\0", std::process::id())
                .encode_utf16()
                .collect();
            let station = CreateWindowStationW(name.as_ptr(), 0, 0x10000000, null());
            ensure!(
                !station.is_null() && SetProcessWindowStation(station) != 0,
                "测试窗口站：{}",
                std::io::Error::last_os_error()
            );
            let desktop = CreateDesktopW(w!("test"), null(), null(), 0, 0x10000000, null());
            ensure!(
                !desktop.is_null() && SetThreadDesktop(desktop) != 0,
                "测试桌面：{}",
                std::io::Error::last_os_error()
            );
        }
        let mut observer = Clipboard::new();
        let mut writer = Clipboard::new();
        let text = "折页 🪟\r\n二行";
        clipboard_win::set_clipboard_string(text)?;
        let snapshot = observer.poll()?.unwrap();
        assert_eq!(snapshot.plain_text(), text);
        assert!(observer.poll()?.is_none());
        let dir = tempfile::tempdir()?;
        let id = crate::store::Store::open(dir.path())?.insert(&snapshot)?;
        let saved = crate::store::Store::open(dir.path())?.load(id)?;
        writer.write(&saved)?;
        assert_eq!(clipboard_win::get_clipboard_string()?, text);
        assert!(observer.poll()?.is_none());

        for name in [
            "CanIncludeInClipboardHistory",
            "ExcludeClipboardContentFromMonitorProcessing",
            "Clipboard Viewer Ignore",
        ] {
            {
                let _board = Guard::new()?;
                raw::set_string("private")?;
                raw::set_without_clear(format(name)?, &[0; 4])?;
            }
            assert!(observer.poll()?.is_none());
        }
        let paths = [r"C:\One Folder\文件.txt", r"D:\Second#2"];
        {
            let _board = Guard::new()?;
            raw::set_file_list(&paths)?;
        }
        let clip = observer.poll()?.unwrap();
        assert_eq!(
            clip.paths().flatten().collect::<Vec<_>>(),
            paths.map(PathBuf::from)
        );
        writer.write(&clip)?;
        {
            let _board = Guard::new()?;
            let mut restored = Vec::new();
            raw::get_file_list(&mut restored)?;
            assert_eq!(restored, paths);
        }
        assert!(observer.poll()?.is_none());

        let mut png = Cursor::new(Vec::new());
        let image = image::RgbaImage::from_pixel(3, 2, image::Rgba([64, 128, 255, 150]));
        image.write_to(&mut png, ImageFormat::Png)?;
        let dib = dib_from_image(png.get_ref())?;
        {
            let _board = Guard::new()?;
            raw::set(CF_DIB, &dib)?;
        }
        let clip = observer.poll()?.unwrap();
        assert_eq!(
            decode_image(&clip.image_format().unwrap().data)?.to_rgba8(),
            image
        );
        writer.write(&clip)?;
        {
            let _board = Guard::new()?;
            assert_eq!(decode_image(&bytes(format("PNG")?)?)?.to_rgba8(), image);
            assert_eq!(
                decode_image(&png_from_dib(&bytes(CF_DIB)?)?)?.to_rgba8(),
                image
            );
        }
        assert!(observer.poll()?.is_none());
        clipboard_win::set_clipboard_string("paused")?;
        observer.reset_observation();
        assert!(observer.poll()?.is_none());
        Ok(())
    }
}
