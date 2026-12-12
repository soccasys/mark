use std::collections::HashMap;
use std::sync::Arc;

use super::engine::{MathEngine, MathRenderOptions, RenderedMath};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MathCacheKey {
    pub latex: String,
    pub display_mode: bool,
    /// Font size quantized to tenths of a pixel.
    pub font_size_tenths: u32,
    pub color_rgb: (u8, u8, u8),
    /// Scale factor quantized to hundredths.
    pub scale_hundredths: u32,
}

impl MathCacheKey {
    pub fn new(latex: &str, opts: MathRenderOptions) -> Self {
        Self {
            latex: latex.trim().to_string(),
            display_mode: opts.display_mode,
            font_size_tenths: (opts.font_size_px * 10.0).round().max(1.0) as u32,
            color_rgb: opts.color_rgb,
            scale_hundredths: (opts.scale_factor * 100.0).round().max(100.0) as u32,
        }
    }
}

pub type CachedMathResult = Result<Arc<RenderedMath>, String>;

struct CacheEntry {
    value: CachedMathResult,
    last_used: u64,
}

/// Bounded true-LRU cache for rasterized LaTeX equations.
///
/// Capacity defaults to 4,096 entries so math-heavy technical specifications
/// (hundreds of distinct inline & display equations) never thrash on scroll.
pub struct MathCache {
    capacity: usize,
    entries: HashMap<MathCacheKey, CacheEntry>,
    clock: u64,
    hits: u64,
    misses: u64,
}

impl Default for MathCache {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl MathCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            clock: 0,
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
        engine: &MathEngine,
        latex: &str,
        opts: MathRenderOptions,
    ) -> CachedMathResult {
        let key = MathCacheKey::new(latex, opts);
        self.clock = self.clock.wrapping_add(1);
        let now = self.clock;

        if let Some(existing) = self.entries.get_mut(&key) {
            existing.last_used = now;
            self.hits += 1;
            return existing.value.clone();
        }

        self.misses += 1;
        let rendered = engine
            .render_latex(latex, opts)
            .map(Arc::new)
            .map_err(|e| e.to_string());

        if self.entries.len() >= self.capacity
            && let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&lru_key);
        }

        self.entries.insert(
            key,
            CacheEntry {
                value: rendered.clone(),
                last_used: now,
            },
        );
        rendered
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.clock = 0;
    }
}
