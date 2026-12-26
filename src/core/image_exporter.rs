use gif::{Encoder, Frame, Repeat};
use image::{ImageFormat, RgbaImage};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

pub fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        rgba.push(px[2]);
        rgba.push(px[1]);
        rgba.push(px[0]);
        rgba.push(px[3]);
    }
    rgba
}

pub fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    bgra
}

const MAX_EXPORT_BYTES: usize = 512 * 1024 * 1024;

fn validate_bgra_len(bgra: &[u8], width: u32, height: u32) -> Result<usize, String> {
    if width == 0 || height == 0 {
        return Err("图像尺寸无效".into());
    }
    let needed = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "图像尺寸超出上限".to_string())?;
    if needed > MAX_EXPORT_BYTES {
        return Err("图像尺寸超出导出内存上限".into());
    }
    if bgra.len() < needed {
        return Err("图像数据不完整".into());
    }
    Ok(needed)
}

pub fn save_bgra_image(bgra: &[u8], width: u32, height: u32, path: &Path) -> Result<(), String> {
    let needed = validate_bgra_len(bgra, width, height)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let rgba = bgra_to_rgba(&bgra[..needed]);
    if ext == "gif" {
        let gw = u16::try_from(width).map_err(|_| "GIF 宽度超过 65535 像素上限".to_string())?;
        let gh = u16::try_from(height).map_err(|_| "GIF 高度超过 65535 像素上限".to_string())?;
        return save_single_frame_gif(&rgba, gw, gh, path);
    }

    let img = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "构造图像缓冲失败".to_string())?;
    let format = match ext.as_str() {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "bmp" => ImageFormat::Bmp,
        "webp" => ImageFormat::WebP,
        _ => ImageFormat::Png,
    };
    if format == ImageFormat::Jpeg {
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        rgb.save_with_format(path, ImageFormat::Jpeg)
            .map_err(|e| format!("保存 JPEG 失败: {e}"))
    } else {
        img.save_with_format(path, format)
            .map_err(|e| format!("保存图像失败: {e}"))
    }
}

pub fn encode_bgra_png_bytes(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let needed = validate_bgra_len(bgra, width, height)?;
    let rgba = bgra_to_rgba(&bgra[..needed]);
    let img = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "构造图像缓冲失败".to_string())?;
    let mut buf = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    img.write_to(&mut cursor, ImageFormat::Png)
        .map_err(|e| format!("编码 PNG 失败: {e}"))?;
    Ok(buf)
}

pub fn encode_bgra_jpeg_bytes(bgra: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, String> {
    let needed = validate_bgra_len(bgra, width, height)?;
    let rgba = bgra_to_rgba(&bgra[..needed]);
    let img = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "构造图像缓冲失败".to_string())?;
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100));
    enc.encode_image(&rgb)
        .map_err(|e| format!("编码 JPEG 失败: {e}"))?;
    Ok(buf)
}

pub fn save_single_frame_gif(rgba: &[u8], width: u16, height: u16, path: &Path) -> Result<(), String> {
    let needed = validate_bgra_len(rgba, width as u32, height as u32)?;
    let mut buf = rgba[..needed].to_vec();
    let file = File::create(path).map_err(|e| format!("创建 GIF 文件失败: {e}"))?;
    let writer = BufWriter::new(file);
    let mut encoder = Encoder::new(writer, width, height, &[])
        .map_err(|e| format!("初始化 GIF 编码器失败: {e}"))?;
    let frame = Frame::from_rgba_speed(width, height, &mut buf, 10);
    encoder
        .write_frame(&frame)
        .map_err(|e| format!("写入 GIF 帧失败: {e}"))
}

pub fn save_multi_frame_gif(
    frames_bgra: &[Vec<u8>],
    width: u16,
    height: u16,
    delay_centiseconds: u16,
    path: &Path,
) -> Result<(), String> {
    if frames_bgra.is_empty() || width == 0 || height == 0 {
        return Err("没有可导出的 GIF 帧".into());
    }
    let needed = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "GIF 帧尺寸超出上限".to_string())?;
    if needed > MAX_EXPORT_BYTES {
        return Err("GIF 帧尺寸超出导出内存上限".into());
    }
    for f_bgra in frames_bgra {
        if f_bgra.len() < needed {
            return Err("GIF 帧数据不完整或尺寸不一致".into());
        }
    }
    let file = File::create(path).map_err(|e| format!("创建 GIF 文件失败: {e}"))?;
    let writer = BufWriter::new(file);
    let mut encoder = Encoder::new(writer, width, height, &[])
        .map_err(|e| format!("初始化 GIF 编码器失败: {e}"))?;
    encoder
        .set_repeat(Repeat::Infinite)
        .map_err(|e| format!("设置 GIF 循环失败: {e}"))?;

    for f_bgra in frames_bgra {
        let mut rgba = bgra_to_rgba(&f_bgra[..needed]);
        let mut frame = Frame::from_rgba_speed(width, height, &mut rgba, 10);
        frame.delay = delay_centiseconds;
        encoder
            .write_frame(&frame)
            .map_err(|e| format!("写入 GIF 帧失败: {e}"))?;
    }
    Ok(())
}

pub fn load_image_to_bgra(path: &Path) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::open(path).map_err(|e| format!("打开图像失败: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let bgra = rgba_to_bgra(rgba.as_raw());
    Ok((bgra, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_save_png_and_gif() {
        let w = 8u32;
        let h = 8u32;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            bgra[i * 4] = 255; // B
            bgra[i * 4 + 1] = (i * 3) as u8;
            bgra[i * 4 + 2] = 40; // R
            bgra[i * 4 + 3] = 255;
        }
        let tmp = std::env::temp_dir();
        let png_p = tmp.join("scrshot_unit_test.png");
        let gif_p = tmp.join("scrshot_unit_test.gif");
        save_bgra_image(&bgra, w, h, &png_p).unwrap();
        save_multi_frame_gif(&[bgra.clone(), bgra], w as u16, h as u16, 10, &gif_p).unwrap();
        let (loaded, lw, lh) = load_image_to_bgra(&png_p).unwrap();
        assert_eq!((lw, lh), (w, h));
        assert_eq!(loaded.len(), (w * h * 4) as usize);
        let gif_bytes = std::fs::read(&gif_p).unwrap();
        assert!(gif_bytes.starts_with(b"GIF89a"));
        let _ = std::fs::remove_file(png_p);
        let _ = std::fs::remove_file(gif_p);
    }

    #[test]
    fn test_export_bounds_guards() {
        let p = std::env::temp_dir().join("scrshot_export_guard_test.png");
        assert!(save_bgra_image(&[], 0, 10, &p).is_err());
        assert!(save_bgra_image(&[0u8; 4], 10, 10, &p).is_err());
        assert!(encode_bgra_png_bytes(&[0u8; 8], 10, 10).is_err());
        assert!(encode_bgra_jpeg_bytes(&[0u8; 8], 10, 10, 250).is_err());
        assert!(save_multi_frame_gif(&[vec![0u8; 4]], 4, 4, 10, &p).is_err());
        let g = std::env::temp_dir().join("scrshot_export_guard_test.gif");
        assert!(save_bgra_image(&[], 70_000, 1, &g).is_err());
    }
}
