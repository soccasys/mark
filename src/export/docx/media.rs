//! Media preparation for `.docx` export: Mermaid diagrams, local SVGs, raster images,
//! and high-DPI rendered LaTeX math bitmaps.

use std::fs;
use std::path::Path;

use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder};

use crate::diagram::{rasterize_svg_to_bitmap, render_mermaid_to_svg};
use crate::export::docx::style::EMU_PER_CSS_PX;
use crate::math::engine::{MathEngine, MathRenderOptions};

/// Prepared image asset ready to be embedded into `word/media/` and referenced by a `<w:drawing>`.
#[derive(Debug, Clone)]
pub struct PreparedImage {
    /// Raster bytes (`png`, `jpeg`, or `gif`) used as primary blip or fallback for SVG.
    pub raster_bytes: Vec<u8>,
    /// File extension without leading dot (`"png"`, `"jpeg"`, `"gif"`).
    pub raster_ext: &'static str,
    /// Optional vector SVG payload for Office 2019+/365 & LibreOffice (`asvg:svgBlip`).
    pub svg_bytes: Option<Vec<u8>>,
    /// Display width in EMU (`1/914400` in).
    pub width_emu: i64,
    /// Display height in EMU (`1/914400` in).
    pub height_emu: i64,
    /// Alt text / description for accessibility.
    pub alt: String,
}

/// Converts premultiplied RGBA8 pixels (from `tiny-skia` / `resvg` / `typst-render`)
/// into a standard straight-alpha PNG byte buffer.
pub fn premul_rgba_to_png(width: u32, height: u32, rgba_premul: &[u8]) -> Result<Vec<u8>, String> {
    let mut straight = Vec::with_capacity(rgba_premul.len());
    for px in rgba_premul.as_chunks::<4>().0 {
        let a = px[3];
        if a == 0 {
            straight.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            straight.extend_from_slice(px);
        } else {
            let af = a as f32 / 255.0;
            let r = (px[0] as f32 / af).round().clamp(0.0, 255.0) as u8;
            let g = (px[1] as f32 / af).round().clamp(0.0, 255.0) as u8;
            let b = (px[2] as f32 / af).round().clamp(0.0, 255.0) as u8;
            straight.extend_from_slice(&[r, g, b, a]);
        }
    }
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    encoder
        .write_image(&straight, width, height, ColorType::Rgba8.into())
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out)
}

/// Scales `(w_emu, h_emu)` proportionally so it never exceeds `(max_w_emu, max_h_emu)`.
fn clamp_emu(w_emu: f64, h_emu: f64, max_w_emu: i64, max_h_emu: i64) -> (i64, i64) {
    let w = w_emu.max(9_525.0);
    let h = h_emu.max(9_525.0);
    let scale = (max_w_emu as f64 / w).min(max_h_emu as f64 / h).min(1.0);
    ((w * scale).round() as i64, (h * scale).round() as i64)
}

/// Renders a Mermaid block to both vector SVG (`asvg:svgBlip`) and a crisp 3x HiDPI PNG fallback.
pub fn prepare_mermaid_media(
    source: &str,
    max_w_emu: i64,
    max_h_emu: i64,
) -> Result<PreparedImage, String> {
    let svg = render_mermaid_to_svg(source, false)?;
    let bmp = rasterize_svg_to_bitmap(&svg, 3.0)?;
    let png = premul_rgba_to_png(bmp.width_px, bmp.height_px, &bmp.rgba_premultiplied)?;

    // Scale CSS px slightly (~0.82) so 14px diagram labels sit harmoniously beside ~10.5pt prose.
    let nat_w_emu = bmp.logical_width as f64 * EMU_PER_CSS_PX * 0.82;
    let nat_h_emu = bmp.logical_height as f64 * EMU_PER_CSS_PX * 0.82;
    let (width_emu, height_emu) = clamp_emu(nat_w_emu, nat_h_emu, max_w_emu, max_h_emu);

    Ok(PreparedImage {
        raster_bytes: png,
        raster_ext: "png",
        svg_bytes: Some(svg.into_bytes()),
        width_emu,
        height_emu,
        alt: "Mermaid diagram".to_string(),
    })
}

/// Loads a local image (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, or `.svg`) from disk
/// and prepares it for OOXML embedding.
pub fn prepare_local_image_media(
    path: &Path,
    alt: &str,
    max_w_emu: i64,
    max_h_emu: i64,
) -> Result<PreparedImage, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "svg" {
        let svg_str = String::from_utf8(bytes.clone())
            .map_err(|_| "SVG file is not valid UTF-8".to_string())?;
        let bmp = rasterize_svg_to_bitmap(&svg_str, 3.0)?;
        let png = premul_rgba_to_png(bmp.width_px, bmp.height_px, &bmp.rgba_premultiplied)?;
        let nat_w_emu = bmp.logical_width as f64 * EMU_PER_CSS_PX;
        let nat_h_emu = bmp.logical_height as f64 * EMU_PER_CSS_PX;
        let (width_emu, height_emu) = clamp_emu(nat_w_emu, nat_h_emu, max_w_emu, max_h_emu);
        return Ok(PreparedImage {
            raster_bytes: png,
            raster_ext: "png",
            svg_bytes: Some(bytes),
            width_emu,
            height_emu,
            alt: alt.to_string(),
        });
    }

    let decoded = image::load_from_memory(&bytes)
        .map_err(|e| format!("failed to decode image {}: {e}", path.display()))?;
    let (w_px, h_px) = (decoded.width().max(1), decoded.height().max(1));

    let (raster_bytes, raster_ext) = match ext.as_str() {
        "jpg" | "jpeg" => (bytes, "jpeg"),
        "gif" => (bytes, "gif"),
        "png" => (bytes, "png"),
        _ => {
            // Convert WebP or unknown extensions to universally supported PNG.
            let rgba = decoded.to_rgba8();
            let mut png = Vec::new();
            let encoder = PngEncoder::new(&mut png);
            encoder
                .write_image(rgba.as_raw(), w_px, h_px, ColorType::Rgba8.into())
                .map_err(|e| format!("PNG encode failed: {e}"))?;
            (png, "png")
        }
    };

    let nat_w_emu = w_px as f64 * EMU_PER_CSS_PX;
    let nat_h_emu = h_px as f64 * EMU_PER_CSS_PX;
    let (width_emu, height_emu) = clamp_emu(nat_w_emu, nat_h_emu, max_w_emu, max_h_emu);

    Ok(PreparedImage {
        raster_bytes,
        raster_ext,
        svg_bytes: None,
        width_emu,
        height_emu,
        alt: alt.to_string(),
    })
}

/// Renders a LaTeX math expression to a crisp 3x HiDPI PNG via Mark's pure-Rust `MathEngine`.
pub fn prepare_math_image_media(
    latex: &str,
    display_mode: bool,
    font_size_pt: f32,
    max_w_emu: i64,
    max_h_emu: i64,
) -> Result<PreparedImage, String> {
    let base_px = font_size_pt * (4.0 / 3.0);
    let opts = MathRenderOptions {
        display_mode,
        font_size_px: if display_mode { base_px * 1.15 } else { base_px },
        color_rgb: (31, 41, 55),
        scale_factor: 3.0,
    };
    let rendered = MathEngine::global()
        .render_latex(latex, opts)
        .map_err(|e| e.to_string())?;
    let png = premul_rgba_to_png(
        rendered.width_px,
        rendered.height_px,
        &rendered.rgba_premultiplied,
    )?;

    // `rendered.logical_width/height` are in CSS pixels (96 DPI = 4/3 * pt).
    let nat_w_emu = rendered.logical_width as f64 * EMU_PER_CSS_PX;
    let nat_h_emu = rendered.logical_height as f64 * EMU_PER_CSS_PX;
    let (width_emu, height_emu) = clamp_emu(nat_w_emu, nat_h_emu, max_w_emu, max_h_emu);

    Ok(PreparedImage {
        raster_bytes: png,
        raster_ext: "png",
        svg_bytes: None,
        width_emu,
        height_emu,
        alt: latex.trim().to_string(),
    })
}
