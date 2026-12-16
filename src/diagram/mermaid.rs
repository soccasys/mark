use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

use merman::svg::export::NativeFontContext;
use merman::svg::{RootBackgroundPostprocessor, SvgPipeline};
use merman::{
    LayoutBackend, MermaidConfig, OperationControl, RenderError, RenderOutput, RenderRequest,
    Renderer,
};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options as UsvgOptions, Tree, fontdb};

use crate::ui::fonts::BUNDLED_FONT_BYTES;

#[derive(Debug, Clone, Copy)]
pub struct MermaidRenderOptions {
    pub dark_mode: bool,
    pub scale_factor: f32,
}

impl Default for MermaidRenderOptions {
    fn default() -> Self {
        Self {
            dark_mode: false,
            scale_factor: 2.0,
        }
    }
}

/// Structured diagnostic returned when parsing or rendering a Mermaid diagram fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramDiagnostic {
    pub message: String,
    /// Optional 1-based line number within the Mermaid source block if reported by the parser.
    pub line: Option<usize>,
}

impl std::fmt::Display for DiagramDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for DiagramDiagnostic {}

/// Extracts a 1-based line number from common Mermaid error strings (e.g. `"line 3: ..."`).
pub fn parse_mermaid_error_line(message: &str) -> Option<usize> {
    let lower = message.to_ascii_lowercase();
    let mut search = 0;
    while let Some(rel) = lower[search..].find("line ") {
        let num_start = search + rel + 5;
        let digits: String = lower[num_start..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse::<usize>()
            && n >= 1
        {
            return Some(n);
        }
        search = num_start;
    }
    None
}

/// Validates Mermaid diagram source through `merman` + `usvg` without rasterizing pixels.
pub fn validate_mermaid(source: &str) -> Result<(), DiagramDiagnostic> {
    let svg = render_mermaid_to_svg_detailed(source, false)?;
    let usvg_opts = UsvgOptions {
        font_family: "Open Sans".to_string(),
        fontdb: Arc::clone(diagram_fontdb()),
        ..UsvgOptions::default()
    };
    Tree::from_str(&svg, &usvg_opts).map_err(|e| {
        let msg = format!("SVG parse error: {e}");
        DiagramDiagnostic {
            line: parse_mermaid_error_line(&msg),
            message: msg,
        }
    })?;
    Ok(())
}

/// Rasterized Mermaid diagram bitmap ready for GPU upload as a GPUI `RenderImage`.
#[derive(Debug, Clone)]
pub struct RenderedDiagram {
    pub width_px: u32,
    pub height_px: u32,
    pub logical_width: f32,
    pub logical_height: f32,
    /// Premultiplied RGBA8 pixels (`width_px * height_px * 4` bytes).
    pub rgba_premultiplied: Vec<u8>,
}

/// Shared `usvg` font database pre-loaded with Mark's bundled Open Sans & JetBrains Mono fonts.
fn diagram_fontdb() -> &'static Arc<fontdb::Database> {
    static DB: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        for bytes in BUNDLED_FONT_BYTES {
            db.load_font_data(bytes.to_vec());
        }
        db.set_sans_serif_family("Open Sans");
        db.set_monospace_family("JetBrains Mono");
        Arc::new(db)
    })
}

struct MermanEngines {
    light: Renderer,
    dark: Renderer,
}

fn site_config_json(dark_mode: bool) -> MermaidConfig {
    let raw = if dark_mode {
        r##"{
            "theme": "base",
            "fontFamily": "\"Open Sans\", sans-serif",
            "flowchart": { "layout": "shoal" },
            "state": { "layout": "shoal" },
            "class": { "layout": "shoal" },
            "er": { "layout": "shoal" },
            "themeVariables": {
                "darkMode": true,
                "fontFamily": "\"Open Sans\", sans-serif",
                "fontSize": "14px",
                "background": "#1E2025",
                "primaryColor": "#282C36",
                "primaryTextColor": "#E5E7EB",
                "primaryBorderColor": "#60A5FA",
                "secondaryColor": "#23262E",
                "secondaryTextColor": "#E5E7EB",
                "secondaryBorderColor": "#4B5563",
                "tertiaryColor": "#2C303A",
                "tertiaryTextColor": "#E5E7EB",
                "tertiaryBorderColor": "#4B5563",
                "lineColor": "#94A3B8",
                "textColor": "#E5E7EB",
                "mainBkg": "#282C36",
                "nodeBorder": "#60A5FA",
                "clusterBkg": "#23262E",
                "clusterBorder": "#4B5563",
                "edgeLabelBackground": "#1E2025",
                "actorBkg": "#282C36",
                "actorBorder": "#60A5FA",
                "actorTextColor": "#E5E7EB",
                "actorLineColor": "#64748B",
                "signalColor": "#94A3B8",
                "signalTextColor": "#E5E7EB",
                "labelBoxBkgColor": "#282C36",
                "labelBoxBorderColor": "#60A5FA",
                "labelTextColor": "#E5E7EB",
                "loopTextColor": "#E5E7EB",
                "noteBkgColor": "#332E20",
                "noteBorderColor": "#D97706",
                "noteTextColor": "#FDE68A",
                "activationBkgColor": "#334155",
                "activationBorderColor": "#60A5FA",
                "pie1": "#3B82F6",
                "pie2": "#10B981",
                "pie3": "#F59E0B",
                "pie4": "#8B5CF6",
                "pie5": "#EC4899",
                "pie6": "#06B6D4",
                "pie7": "#F97316",
                "pie8": "#6366F1",
                "pieStrokeColor": "#1E2025",
                "pieOuterStrokeColor": "#4B5563",
                "pieTitleTextColor": "#E5E7EB",
                "pieSectionTextColor": "#F8FAFC",
                "pieLegendTextColor": "#E5E7EB"
            }
        }"##
    } else {
        r##"{
            "theme": "base",
            "fontFamily": "\"Open Sans\", sans-serif",
            "flowchart": { "layout": "shoal" },
            "state": { "layout": "shoal" },
            "class": { "layout": "shoal" },
            "er": { "layout": "shoal" },
            "themeVariables": {
                "darkMode": false,
                "fontFamily": "\"Open Sans\", sans-serif",
                "fontSize": "14px",
                "background": "#FFFFFF",
                "primaryColor": "#F8FAFC",
                "primaryTextColor": "#1E293B",
                "primaryBorderColor": "#64748B",
                "secondaryColor": "#F1F5F9",
                "secondaryTextColor": "#1E293B",
                "secondaryBorderColor": "#CBD5E1",
                "tertiaryColor": "#FFFFFF",
                "tertiaryTextColor": "#1E293B",
                "tertiaryBorderColor": "#CBD5E1",
                "lineColor": "#475569",
                "textColor": "#1E293B",
                "mainBkg": "#F8FAFC",
                "nodeBorder": "#64748B",
                "clusterBkg": "#F1F5F9",
                "clusterBorder": "#CBD5E1",
                "edgeLabelBackground": "#FFFFFF",
                "actorBkg": "#F8FAFC",
                "actorBorder": "#64748B",
                "actorTextColor": "#1E293B",
                "actorLineColor": "#94A3B8",
                "signalColor": "#475569",
                "signalTextColor": "#1E293B",
                "labelBoxBkgColor": "#F8FAFC",
                "labelBoxBorderColor": "#64748B",
                "labelTextColor": "#1E293B",
                "loopTextColor": "#1E293B",
                "noteBkgColor": "#FEF9C3",
                "noteBorderColor": "#CA8A04",
                "noteTextColor": "#1E293B",
                "activationBkgColor": "#E2E8F0",
                "activationBorderColor": "#64748B",
                "pie1": "#93C5FD",
                "pie2": "#6EE7B7",
                "pie3": "#FDE68A",
                "pie4": "#C4B5FD",
                "pie5": "#F9A8D4",
                "pie6": "#67E8F9",
                "pie7": "#FDBA74",
                "pie8": "#A5B4FC",
                "pieStrokeColor": "#FFFFFF",
                "pieOuterStrokeColor": "#64748B",
                "pieTitleTextColor": "#1E293B",
                "pieSectionTextColor": "#0F172A",
                "pieLegendTextColor": "#1E293B"
            }
        }"##
    };
    MermaidConfig::from_value(serde_json::from_str(raw).expect("valid static Mermaid config JSON"))
}

fn build_renderer(fonts: NativeFontContext, dark_mode: bool) -> Renderer {
    let bg = if dark_mode { "#1E2025" } else { "#FFFFFF" };
    Renderer::builder()
        .with_default_layout(LayoutBackend::Dagre)
        .with_site_config(site_config_json(dark_mode))
        .with_native_font_context(fonts)
        .expect("bundled native font context should attach to merman renderer")
        .with_svg_pipeline(
            SvgPipeline::resvg_safe().with_postprocessor(RootBackgroundPostprocessor::new(bg)),
        )
        .build()
        .expect("merman renderer should initialize")
}

fn merman_engines() -> &'static MermanEngines {
    static ENGINES: OnceLock<MermanEngines> = OnceLock::new();
    ENGINES.get_or_init(|| {
        let font_bytes: Vec<Vec<u8>> = BUNDLED_FONT_BYTES.iter().map(|b| b.to_vec()).collect();
        let control = OperationControl::new();
        let fonts = NativeFontContext::from_font_bytes(font_bytes, Default::default(), &control)
            .expect("bundled fonts should load into merman NativeFontContext");
        let light = build_renderer(fonts.clone(), false);
        let dark = build_renderer(fonts, true);
        MermanEngines { light, dark }
    })
}

fn line_number_for_byte_offset(text: &str, offset: usize) -> usize {
    let clamped = offset.min(text.len());
    text[..clamped].bytes().filter(|&b| b == b'\n').count() + 1
}

fn diagnostic_from_render_error(err: RenderError, source: &str) -> DiagramDiagnostic {
    let message = err.to_string();
    let line = match &err {
        RenderError::Parse(diag) => diag
            .terminal_diagnostic_details()
            .span
            .map(|span| line_number_for_byte_offset(source, span.start))
            .or_else(|| parse_mermaid_error_line(&message)),
        _ => parse_mermaid_error_line(&message),
    };
    DiagramDiagnostic { message, line }
}

fn render_mermaid_to_svg_detailed(source: &str, dark_mode: bool) -> Result<String, DiagramDiagnostic> {
    if source.trim().is_empty() {
        return Err(DiagramDiagnostic {
            message: "Empty Mermaid diagram".to_string(),
            line: None,
        });
    }
    let engines = merman_engines();
    let renderer = if dark_mode {
        &engines.dark
    } else {
        &engines.light
    };
    let req = renderer.default_svg_request();
    let output = renderer
        .render(RenderRequest::svg(source, OperationControl::new(), req))
        .map_err(|err| diagnostic_from_render_error(err, source))?;

    match output {
        RenderOutput::Svg(Some(svg)) => Ok(svg.svg().to_owned()),
        _ => Err(DiagramDiagnostic {
            message: "No Mermaid diagram detected".to_string(),
            line: Some(1),
        }),
    }
}

/// Extracts the logical `(width, height)` in CSS pixels from an SVG `viewBox` attribute.
pub fn svg_logical_size(svg: &str) -> Option<(f32, f32)> {
    let key = "viewBox=\"";
    let start = svg.find(key)? + key.len();
    let end = svg[start..].find('"')?;
    let mut parts = svg[start..start + end]
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty());
    let _x: f32 = parts.next()?.parse().ok()?;
    let _y: f32 = parts.next()?.parse().ok()?;
    let w: f32 = parts.next()?.parse().ok()?;
    let h: f32 = parts.next()?.parse().ok()?;
    if w > 0.0 && h > 0.0 {
        Some((w, h))
    } else {
        None
    }
}

/// Renders Mermaid diagram source directly into an SVG string in pure Rust.
pub fn render_mermaid_to_svg(source: &str, dark_mode: bool) -> Result<String, String> {
    render_mermaid_to_svg_detailed(source, dark_mode).map_err(|diag| diag.message)
}

/// Rasterizes an SVG string into a HiDPI premultiplied RGBA bitmap using Mark's bundled fonts.
pub fn rasterize_svg_to_bitmap(svg: &str, scale_factor: f32) -> Result<RenderedDiagram, String> {
    let scale = scale_factor.clamp(1.0, 3.0);

    let usvg_opts = UsvgOptions {
        font_family: "Open Sans".to_string(),
        fontdb: Arc::clone(diagram_fontdb()),
        ..UsvgOptions::default()
    };

    let tree = Tree::from_str(svg, &usvg_opts).map_err(|e| format!("SVG parse error: {e}"))?;
    let svg_size = tree.size();
    let logical_width = svg_size.width().max(1.0);
    let logical_height = svg_size.height().max(1.0);

    // Clamp extreme raster dimensions to avoid runaway memory/GPU allocations.
    let max_dim_px = 4096.0_f32;
    let raw_w = logical_width * scale;
    let raw_h = logical_height * scale;
    let clamp_factor = (max_dim_px / raw_w.max(raw_h)).min(1.0);
    let eff_scale = scale * clamp_factor;

    let width_px = (logical_width * eff_scale).ceil().max(1.0) as u32;
    let height_px = (logical_height * eff_scale).ceil().max(1.0) as u32;

    let mut pixmap = Pixmap::new(width_px, height_px)
        .ok_or_else(|| "Failed to allocate diagram pixel buffer".to_string())?;
    let transform = Transform::from_scale(eff_scale, eff_scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    Ok(RenderedDiagram {
        width_px,
        height_px,
        logical_width,
        logical_height,
        rgba_premultiplied: pixmap.take(),
    })
}

fn render_mermaid_to_bitmap_detailed(
    source: &str,
    opts: MermaidRenderOptions,
) -> Result<RenderedDiagram, DiagramDiagnostic> {
    let svg = render_mermaid_to_svg_detailed(source, opts.dark_mode)?;
    rasterize_svg_to_bitmap(&svg, opts.scale_factor).map_err(|msg| DiagramDiagnostic {
        line: parse_mermaid_error_line(&msg),
        message: msg,
    })
}

/// Renders Mermaid diagram source to a crisp HiDPI premultiplied RGBA bitmap via `resvg`.
pub fn render_mermaid_to_bitmap(
    source: &str,
    opts: MermaidRenderOptions,
) -> Result<RenderedDiagram, String> {
    render_mermaid_to_bitmap_detailed(source, opts).map_err(|diag| diag.message)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MermaidCacheKey {
    pub source: String,
    pub dark_mode: bool,
    pub scale_hundredths: u32,
}

impl MermaidCacheKey {
    pub fn new(source: &str, opts: MermaidRenderOptions) -> Self {
        Self {
            source: source.trim().to_string(),
            dark_mode: opts.dark_mode,
            scale_hundredths: (opts.scale_factor * 100.0).round().max(100.0) as u32,
        }
    }
}

pub type CachedDiagramResult = Result<Arc<RenderedDiagram>, DiagramDiagnostic>;

/// Bounded LRU-style cache for rasterized Mermaid diagrams.
pub struct MermaidCache {
    capacity: usize,
    entries: HashMap<MermaidCacheKey, CachedDiagramResult>,
    order: VecDeque<MermaidCacheKey>,
    hits: u64,
    misses: u64,
}

impl Default for MermaidCache {
    fn default() -> Self {
        Self::new(64)
    }
}

impl MermaidCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn hits(&self) -> u64 {
        self.hits
    }

    pub fn misses(&self) -> u64 {
        self.misses
    }

    pub fn get_or_render(
        &mut self,
        source: &str,
        opts: MermaidRenderOptions,
    ) -> CachedDiagramResult {
        let key = MermaidCacheKey::new(source, opts);
        if let Some(existing) = self.entries.get(&key) {
            self.hits += 1;
            return existing.clone();
        }
        self.misses += 1;
        let rendered = render_mermaid_to_bitmap_detailed(source, opts).map(Arc::new);

        if self.entries.len() >= self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, rendered.clone());
        rendered
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}
