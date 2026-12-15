use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

use mermaid_rs_renderer::{LayoutConfig, RenderOptions, Theme as MermaidTheme, render_with_options};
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

/// Validates Mermaid diagram source through `mermaid-rs-renderer` + `usvg` without rasterizing pixels.
pub fn validate_mermaid(source: &str) -> Result<(), DiagramDiagnostic> {
    let svg = render_mermaid_to_svg(source, false).map_err(|msg| DiagramDiagnostic {
        line: parse_mermaid_error_line(&msg),
        message: msg,
    })?;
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

fn mermaid_theme(dark_mode: bool) -> MermaidTheme {
    if dark_mode {
        let mut t = MermaidTheme::dark();
        t.font_family = "\"Open Sans\", sans-serif".to_string();
        t.font_size = 14.0;
        t.background = "#1E2025".to_string();
        t.primary_color = "#282C36".to_string();
        t.primary_text_color = "#E5E7EB".to_string();
        t.primary_border_color = "#60A5FA".to_string();
        t.secondary_color = "#23262E".to_string();
        t.tertiary_color = "#2C303A".to_string();
        t.line_color = "#94A3B8".to_string();
        t.text_color = "#E5E7EB".to_string();
        t.edge_label_background = "#252830".to_string();
        t.cluster_background = "#23262E".to_string();
        t.cluster_border = "#4B5563".to_string();
        t.sequence_actor_fill = "#282C36".to_string();
        t.sequence_actor_border = "#60A5FA".to_string();
        t.sequence_actor_line = "#64748B".to_string();
        t.sequence_note_fill = "#332E20".to_string();
        t.sequence_note_border = "#D97706".to_string();
        t
    } else {
        let mut t = MermaidTheme::modern();
        t.font_family = "\"Open Sans\", sans-serif".to_string();
        t.font_size = 14.0;
        t.background = "#FFFFFF".to_string();
        t.primary_color = "#F8FAFC".to_string();
        t.primary_text_color = "#1E293B".to_string();
        t.primary_border_color = "#64748B".to_string();
        t.line_color = "#475569".to_string();
        t.text_color = "#1E293B".to_string();
        t.edge_label_background = "#FFFFFF".to_string();
        t
    }
}

/// Renders Mermaid diagram source directly into an SVG string in pure Rust.
pub fn render_mermaid_to_svg(source: &str, dark_mode: bool) -> Result<String, String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("Empty Mermaid diagram".to_string());
    }
    let opts = RenderOptions {
        theme: mermaid_theme(dark_mode),
        layout: LayoutConfig::default(),
    };
    render_with_options(trimmed, opts).map_err(|e| e.to_string())
}

/// Renders Mermaid diagram source to a crisp HiDPI premultiplied RGBA bitmap via `resvg`.
pub fn render_mermaid_to_bitmap(
    source: &str,
    opts: MermaidRenderOptions,
) -> Result<RenderedDiagram, String> {
    let svg = render_mermaid_to_svg(source, opts.dark_mode)?;
    let scale = opts.scale_factor.clamp(1.0, 3.0);

    let usvg_opts = UsvgOptions {
        font_family: "Open Sans".to_string(),
        fontdb: Arc::clone(diagram_fontdb()),
        ..UsvgOptions::default()
    };

    let tree = Tree::from_str(&svg, &usvg_opts)
        .map_err(|e| format!("SVG parse error: {e}"))?;
    let svg_size = tree.size();
    let logical_width = svg_size.width().max(1.0);
    let logical_height = svg_size.height().max(1.0);

    // Clamp extreme raster dimensions to avoid runaway GPU texture allocations.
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
        let rendered = render_mermaid_to_bitmap(source, opts)
            .map(Arc::new)
            .map_err(|msg| DiagramDiagnostic {
                line: parse_mermaid_error_line(&msg),
                message: msg,
            });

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
