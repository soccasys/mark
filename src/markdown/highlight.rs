use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub range: Range<usize>,
    /// Packed `0xRRGGBBAA` color.
    pub rgba: u32,
}

type HighlightCache = HashMap<(u64, bool), Arc<Vec<Vec<HighlightSpan>>>>;

pub struct SyntaxHighlighter {
    syntax_set: SyntaxSet,
    light_theme: Theme,
    dark_theme: Theme,
    /// Content-addressed cache keyed by `(content_hash, dark_mode)` so scrolling
    /// and edits elsewhere in a document never re-run `syntect`.
    cache: Mutex<HighlightCache>,
}

static GLOBAL_HIGHLIGHTER: OnceLock<SyntaxHighlighter> = OnceLock::new();

impl SyntaxHighlighter {
    pub fn global() -> &'static Self {
        GLOBAL_HIGHLIGHTER.get_or_init(Self::new)
    }

    pub fn new() -> Self {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let theme_set = ThemeSet::load_defaults();
        let light_theme = theme_set
            .themes
            .get("InspiredGitHub")
            .or_else(|| theme_set.themes.get("base16-ocean.light"))
            .cloned()
            .unwrap_or_default();
        let dark_theme = theme_set
            .themes
            .get("base16-ocean.dark")
            .cloned()
            .unwrap_or_default();
        Self {
            syntax_set,
            light_theme,
            dark_theme,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Highlights each line of a fenced code block into byte-offset color spans,
    /// reusing cached results whenever `(lang, lines, dark_mode)` is unchanged.
    pub fn highlight_lines(
        &self,
        lang: Option<&str>,
        lines: &[String],
        dark_mode: bool,
    ) -> Arc<Vec<Vec<HighlightSpan>>> {
        let mut hasher = DefaultHasher::new();
        lang.hash(&mut hasher);
        lines.len().hash(&mut hasher);
        for line in lines {
            line.hash(&mut hasher);
        }
        let key = (hasher.finish(), dark_mode);

        if let Ok(guard) = self.cache.lock()
            && let Some(hit) = guard.get(&key)
        {
            return Arc::clone(hit);
        }

        let syntax = lang
            .and_then(|token| {
                self.syntax_set
                    .find_syntax_by_token(token)
                    .or_else(|| self.syntax_set.find_syntax_by_extension(token))
            })
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());

        let theme = if dark_mode {
            &self.dark_theme
        } else {
            &self.light_theme
        };

        let mut h = HighlightLines::new(syntax, theme);
        let mut out = Vec::with_capacity(lines.len());

        for line in lines {
            // syntect expects `\n`-terminated lines when using `load_defaults_newlines()`.
            let mut with_nl = String::with_capacity(line.len() + 1);
            with_nl.push_str(line);
            with_nl.push('\n');

            let mut spans = Vec::new();
            let mut offset = 0;
            if let Ok(ranges) = h.highlight_line(&with_nl, &self.syntax_set) {
                for (style, text) in ranges {
                    let text_len = text.len();
                    let clamped_start = offset.min(line.len());
                    let clamped_end = (offset + text_len).min(line.len());
                    if clamped_end > clamped_start {
                        let c = style.foreground;
                        let rgba = ((c.r as u32) << 24)
                            | ((c.g as u32) << 16)
                            | ((c.b as u32) << 8)
                            | (c.a as u32);
                        spans.push(HighlightSpan {
                            range: clamped_start..clamped_end,
                            rgba,
                        });
                    }
                    offset += text_len;
                }
            }
            out.push(spans);
        }

        let result = Arc::new(out);
        if let Ok(mut guard) = self.cache.lock() {
            if guard.len() > 512 {
                guard.clear();
            }
            guard.insert(key, Arc::clone(&result));
        }
        result
    }
}

impl Default for SyntaxHighlighter {
    fn default() -> Self {
        Self::new()
    }
}
