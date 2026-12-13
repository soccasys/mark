use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

static NEXT_VERSION: AtomicU64 = AtomicU64::new(1);

fn next_version() -> u64 {
    NEXT_VERSION.fetch_add(1, Ordering::Relaxed)
}

/// UTF-8 rope-backed plain-text buffer serving as the single source of truth
/// for the Markdown document.
///
/// Line endings are normalized to `\n` on load/insert so offsets, Markdown
/// parsing, and undo/redo stay completely consistent across platforms.
#[derive(Debug, Clone)]
pub struct DocumentBuffer {
    rope: Rope,
    version: u64,
}

impl Default for DocumentBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentBuffer {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            version: next_version(),
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        let normalized = normalize_line_endings(text);
        Self {
            rope: Rope::from_str(&normalized),
            version: next_version(),
        }
    }

    /// Monotonically increasing revision counter incremented on every mutation.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn slice(&self, byte_range: Range<usize>) -> String {
        let start = self.clamp_to_char_boundary(byte_range.start);
        let end = self.clamp_to_char_boundary(byte_range.end).max(start);
        self.rope.byte_slice(start..end).to_string()
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    /// Converts a 0-based line index to its starting UTF-8 byte offset.
    pub fn line_to_byte(&self, line_idx: usize) -> usize {
        let clamped = line_idx.min(self.rope.len_lines());
        self.rope.line_to_byte(clamped)
    }

    /// Converts a UTF-8 byte offset to its 0-based line index.
    pub fn byte_to_line(&self, byte_idx: usize) -> usize {
        let clamped = byte_idx.min(self.rope.len_bytes());
        self.rope.byte_to_line(clamped)
    }

    /// Byte range of the line excluding any trailing `\n`.
    pub fn line_content_range(&self, line_idx: usize) -> Range<usize> {
        let line_idx = line_idx.min(self.line_count().saturating_sub(1));
        let start = self.rope.line_to_byte(line_idx);
        let slice = self.rope.line(line_idx);
        let mut len = slice.len_bytes();
        if len > 0 && slice.byte(len - 1) == b'\n' {
            len -= 1;
        }
        start..(start + len)
    }

    /// Byte range of the line including any trailing `\n`.
    pub fn line_full_range(&self, line_idx: usize) -> Range<usize> {
        let line_idx = line_idx.min(self.line_count().saturating_sub(1));
        let start = self.rope.line_to_byte(line_idx);
        let len = self.rope.line(line_idx).len_bytes();
        start..(start + len)
    }

    pub fn line_text(&self, line_idx: usize) -> String {
        self.slice(self.line_content_range(line_idx))
    }

    pub fn line_start(&self, byte_idx: usize) -> usize {
        let line = self.byte_to_line(byte_idx);
        self.line_to_byte(line)
    }

    pub fn line_end(&self, byte_idx: usize) -> usize {
        let line = self.byte_to_line(byte_idx);
        self.line_content_range(line).end
    }

    /// Replaces `byte_range` with `text` (normalizing `\r\n`/`\r` to `\n`).
    /// Returns the old text that was replaced.
    pub fn replace_range(&mut self, byte_range: Range<usize>, text: &str) -> String {
        let start = self.clamp_to_char_boundary(byte_range.start);
        let end = self.clamp_to_char_boundary(byte_range.end).max(start);
        let old = self.rope.byte_slice(start..end).to_string();
        let start_char = self.rope.byte_to_char(start);
        let end_char = self.rope.byte_to_char(end);
        if start_char < end_char {
            self.rope.remove(start_char..end_char);
        }
        if !text.is_empty() {
            let normalized = normalize_line_endings(text);
            self.rope.insert(start_char, &normalized);
        }
        self.version = next_version();
        old
    }

    /// Clamps any byte offset to a valid UTF-8 char boundary <= `len_bytes()`.
    pub fn clamp_to_char_boundary(&self, byte_idx: usize) -> usize {
        let mut idx = byte_idx.min(self.rope.len_bytes());
        while idx > 0 && !self.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    pub fn is_char_boundary(&self, byte_idx: usize) -> bool {
        if byte_idx == 0 || byte_idx == self.rope.len_bytes() {
            return true;
        }
        if byte_idx > self.rope.len_bytes() {
            return false;
        }
        let b = self.rope.byte(byte_idx);
        // UTF-8 continuation bytes have top two bits `10`.
        (b & 0b1100_0000) != 0b1000_0000
    }

    /// Previous Unicode grapheme cluster boundary strictly before `offset`, or 0.
    pub fn prev_grapheme_boundary(&self, offset: usize) -> usize {
        let offset = self.clamp_to_char_boundary(offset);
        if offset == 0 {
            return 0;
        }
        // Only examine a small window around the line for speed.
        let line_idx = self.byte_to_line(offset);
        let line_start = self.line_to_byte(line_idx);
        if offset == line_start {
            // Step back across the preceding `\n`.
            return offset - 1;
        }
        let line_prefix = self.slice(line_start..offset);
        let local = line_prefix
            .grapheme_indices(true)
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
        line_start + local
    }

    /// Next Unicode grapheme cluster boundary strictly after `offset`, or `len_bytes()`.
    pub fn next_grapheme_boundary(&self, offset: usize) -> usize {
        let offset = self.clamp_to_char_boundary(offset);
        if offset >= self.len_bytes() {
            return self.len_bytes();
        }
        if self.rope.byte(offset) == b'\n' {
            return offset + 1;
        }
        let line_idx = self.byte_to_line(offset);
        let line_end = self.line_content_range(line_idx).end;
        if offset >= line_end {
            return (offset + 1).min(self.len_bytes());
        }
        let rest = self.slice(offset..line_end);
        let step = rest.graphemes(true).next().map(|g| g.len()).unwrap_or(1);
        offset + step
    }

    /// Previous word boundary for Ctrl+Left / Ctrl+Backspace.
    pub fn prev_word_boundary(&self, offset: usize) -> usize {
        let offset = self.clamp_to_char_boundary(offset);
        if offset == 0 {
            return 0;
        }
        let line_idx = self.byte_to_line(offset);
        let line_start = self.line_to_byte(line_idx);
        if offset == line_start {
            return offset - 1;
        }
        let prefix = self.slice(line_start..offset);
        let chars: Vec<(usize, char)> = prefix.char_indices().collect();
        let mut i = chars.len();
        // Skip trailing whitespace first.
        while i > 0 && chars[i - 1].1.is_whitespace() {
            i -= 1;
        }
        if i == 0 {
            return line_start;
        }
        let is_word = is_word_char(chars[i - 1].1);
        while i > 0 && !chars[i - 1].1.is_whitespace() && is_word_char(chars[i - 1].1) == is_word {
            i -= 1;
        }
        line_start + chars[i].0
    }

    /// Next word boundary for Ctrl+Right / Ctrl+Delete.
    pub fn next_word_boundary(&self, offset: usize) -> usize {
        let offset = self.clamp_to_char_boundary(offset);
        if offset >= self.len_bytes() {
            return self.len_bytes();
        }
        if self.rope.byte(offset) == b'\n' {
            return offset + 1;
        }
        let line_idx = self.byte_to_line(offset);
        let line_end = self.line_content_range(line_idx).end;
        if offset >= line_end {
            return (offset + 1).min(self.len_bytes());
        }
        let rest = self.slice(offset..line_end);
        let chars: Vec<(usize, char)> = rest.char_indices().collect();
        let mut i = 0;
        let is_word = is_word_char(chars[0].1);
        if !chars[0].1.is_whitespace() {
            while i < chars.len()
                && !chars[i].1.is_whitespace()
                && is_word_char(chars[i].1) == is_word
            {
                i += 1;
            }
        }
        while i < chars.len() && chars[i].1.is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            line_end
        } else {
            offset + chars[i].0
        }
    }

    /// Word range around `offset` (for double-click selection).
    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        let offset = self.clamp_to_char_boundary(offset);
        let line_idx = self.byte_to_line(offset);
        let content_range = self.line_content_range(line_idx);
        let line = self.slice(content_range.clone());
        let local = offset.saturating_sub(content_range.start).min(line.len());
        if line.is_empty() {
            return offset..offset;
        }
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let pos = chars
            .iter()
            .position(|(idx, _)| *idx >= local)
            .unwrap_or(chars.len().saturating_sub(1));
        let target_char = chars[pos].1;
        let kind = char_class(target_char);

        let mut start = pos;
        while start > 0 && char_class(chars[start - 1].1) == kind {
            start -= 1;
        }
        let mut end = pos + 1;
        while end < chars.len() && char_class(chars[end].1) == kind {
            end += 1;
        }
        let start_byte = content_range.start + chars[start].0;
        let end_byte = if end < chars.len() {
            content_range.start + chars[end].0
        } else {
            content_range.end
        };
        start_byte..end_byte
    }

    /// Counts whitespace-separated words directly over Rope chunks without allocating a String.
    pub fn word_count(&self) -> usize {
        let mut count = 0usize;
        let mut in_word = false;
        for chunk in self.rope.chunks() {
            for ch in chunk.chars() {
                if ch.is_whitespace() {
                    in_word = false;
                } else if !in_word {
                    in_word = true;
                    count += 1;
                }
            }
        }
        count
    }

    pub fn byte_to_utf16(&self, byte_idx: usize) -> usize {
        let clamped = self.clamp_to_char_boundary(byte_idx);
        let char_idx = self.rope.byte_to_char(clamped);
        self.rope.char_to_utf16_cu(char_idx)
    }

    pub fn utf16_to_byte(&self, utf16_idx: usize) -> usize {
        let clamped = utf16_idx.min(self.rope.len_utf16_cu());
        let char_idx = self.rope.utf16_cu_to_char(clamped);
        self.rope.char_to_byte(char_idx)
    }

    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// Returns `(1-based line, 1-based column in chars)` for status bar display.
    pub fn line_col_1based(&self, byte_idx: usize) -> (usize, usize) {
        let clamped = self.clamp_to_char_boundary(byte_idx);
        let line = self.byte_to_line(clamped);
        let line_start_char = self.rope.line_to_char(line);
        let char_idx = self.rope.byte_to_char(clamped);
        (line + 1, (char_idx - line_start_char) + 1)
    }
}

pub fn normalize_line_endings(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if is_word_char(c) {
        CharClass::Word
    } else if c.is_whitespace() {
        CharClass::Whitespace
    } else {
        CharClass::Punct
    }
}
