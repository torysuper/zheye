use crate::model::{PNG, Snapshot};
use anyhow::{Context as _, Result};
use image::ImageFormat;

pub fn export(
    snapshot: &Snapshot,
    path: &std::path::Path,
    format: crate::model::ExportFormat,
) -> Result<()> {
    use crate::model::{ExportFormat, decode_image};
    use std::io::{BufWriter, Write};
    let data = snapshot.image_format().context("没有可保存的截图")?;
    let parent = path.parent().context("找不到目标目录")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut out = BufWriter::new(file.as_file_mut());
        match format {
            ExportFormat::Png if data.format == PNG => out.write_all(&data.data)?,
            ExportFormat::Png => decode_image(&data.data)?.write_to(&mut out, ImageFormat::Png)?,
            ExportFormat::Jpeg => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
                .encode_image(&decode_image(&data.data)?.to_rgb8())?,
        }
        out.flush()?;
    }
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("保存到 {} 失败", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Representation;
    use image::{DynamicImage, Rgba, RgbaImage};
    use std::io::Cursor;
    pub fn encode(image: RgbaImage) -> Result<Snapshot> {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image).write_to(&mut bytes, ImageFormat::Png)?;
        Ok(Snapshot {
            items: vec![vec![Representation {
                format: PNG.into(),
                data: bytes.into_inner(),
            }]],
            source: Some("折页".into()),
            source_inferred: false,
        })
    }

    #[test]
    fn explicit_export_uses_selected_format_and_path() -> Result<()> {
        use crate::model::ExportFormat;
        let dir = tempfile::tempdir()?;
        let snapshot = encode(RgbaImage::from_pixel(50, 40, Rgba([90, 120, 150, 255])))?;
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
        let png = dir.path().join("export.png");
        let jpeg = dir.path().join("export.jpg");
        export(&snapshot, &png, ExportFormat::Png)?;
        export(&snapshot, &jpeg, ExportFormat::Jpeg)?;
        assert_eq!(image::guess_format(&std::fs::read(png)?)?, ImageFormat::Png);
        assert_eq!(
            image::guess_format(&std::fs::read(jpeg)?)?,
            ImageFormat::Jpeg
        );
        Ok(())
    }
}
