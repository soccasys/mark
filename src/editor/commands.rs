use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::buffer::{DocumentBuffer, normalize_line_endings};
use super::history::{EditKind, History, TextEdit};
use super::selection::Selection;

/// Pure-Rust editor controller tying together the rope buffer, selection,
/// full undo/redo history, Markdown editing shortcuts, find/replace, and file I/O.
#[derive(Debug)]
pub struct EditorCore {
    pub buffer: DocumentBuffer,
    pub selection: Selection,
    pub history: History,
    pub file_path: Option<PathBuf>,
    pub find_query: String,
    pub find_matches: Vec<Range<usize>>,
    pub active_match: Option<usize>,
}

impl Default for EditorCore {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorCore {
    pub fn new() -> Self {
        Self {
            buffer: DocumentBuffer::new(),
            selection: Selection::collapsed(0),
            history: History::default(),
            file_path: None,
            find_query: String::new(),
            find_matches: Vec::new(),
            active_match: None,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        let buffer = DocumentBuffer::from_str(text);
        let initial_caret = initial_body_offset(&buffer);
        Self {
            buffer,
            selection: Selection::collapsed(initial_caret),
            history: History::default(),
            file_path: None,
            find_query: String::new(),
            find_matches: Vec::new(),
            active_match: None,
        }
    }

    pub fn with_coalesce_window(mut self, window: Duration) -> Self {
        self.history = History::new(window);
        self
    }

    pub fn load_str(&mut self, text: &str, path: Option<PathBuf>) {
        self.buffer = DocumentBuffer::from_str(text);
        let initial_caret = initial_body_offset(&self.buffer);
        self.selection = Selection::collapsed(initial_caret);
        self.history.clear();
        self.file_path = path;
        self.recompute_find_matches();
    }

    pub fn load_from_file(&mut self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref().to_path_buf();
        let content = fs::read_to_string(&path)?;
        self.load_str(&content, Some(path));
        Ok(())
    }

    pub fn save_to_file(&mut self, path: Option<PathBuf>) -> io::Result<PathBuf> {
        let target = path
            .or_else(|| self.file_path.clone())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No file path set"))?;
        fs::write(&target, self.buffer.text())?;
        self.file_path = Some(target.clone());
        self.history.mark_saved();
        Ok(target)
    }

    /// Reloads externally updated disk content as a single undoable transaction,
    /// clamps the current cursor/selection safely into the new buffer, and marks
    /// the new revision as saved (clean). Returns `true` if content actually changed.
    pub fn reload_external(&mut self, disk_text: &str) -> bool {
        let normalized = normalize_line_endings(disk_text);
        if normalized == self.buffer.text() {
            return false;
        }
        let full_range = 0..self.buffer.len_bytes();
        let new_len = normalized.len();
        let clamped_sel = Selection::new(
            self.selection.anchor.min(new_len),
            self.selection.head.min(new_len),
        );
        self.history.break_coalescing();
        self.apply_edits_at(
            vec![(full_range, normalized)],
            clamped_sel,
            EditKind::Other,
            Instant::now(),
        );
        self.selection = Selection::new(
            self.buffer.clamp_to_char_boundary(self.selection.anchor),
            self.buffer.clamp_to_char_boundary(self.selection.head),
        );
        self.history.mark_saved();
        true
    }

    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    pub fn display_title(&self) -> String {
        let name = self
            .file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled.md");
        if self.is_dirty() {
            format!("{name} •")
        } else {
            name.to_string()
        }
    }

    /// Applies an ordered list of edits (each in coordinates *at the moment it runs*),
    /// records them as a single undoable transaction, and updates selection.
    pub fn apply_edits_at(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        new_selection: Selection,
        kind: EditKind,
        now: Instant,
    ) {
        if edits.is_empty() {
            return;
        }
        let selection_before = self.selection;
        let mut recorded = Vec::with_capacity(edits.len());
        for (range, new_text) in edits {
            let start = self.buffer.clamp_to_char_boundary(range.start);
            let end = self.buffer.clamp_to_char_boundary(range.end).max(start);
            let normalized = normalize_line_endings(&new_text);
            let old_text = self.buffer.replace_range(start..end, &normalized);
            if old_text != normalized {
                recorded.push(TextEdit {
                    range: start..end,
                    old_text,
                    new_text: normalized,
                });
            }
        }
        if recorded.is_empty() {
            self.selection = new_selection.clamp(self.buffer.len_bytes());
            return;
        }
        let clamped_after = new_selection.clamp(self.buffer.len_bytes());
        self.selection = clamped_after;
        self.history
            .record(recorded, selection_before, clamped_after, kind, now);
        self.recompute_find_matches();
    }

    pub fn replace_range_at(
        &mut self,
        range: Range<usize>,
        new_text: &str,
        kind: EditKind,
        now: Instant,
    ) {
        let start = self.buffer.clamp_to_char_boundary(range.start);
        let end = self.buffer.clamp_to_char_boundary(range.end).max(start);
        let normalized = normalize_line_endings(new_text);
        let new_cursor = start + normalized.len();
        self.apply_edits_at(
            vec![(start..end, normalized)],
            Selection::collapsed(new_cursor),
            kind,
            now,
        );
    }

    pub fn insert_text(&mut self, text: &str) {
        self.insert_text_at(text, Instant::now());
    }

    pub fn insert_text_at(&mut self, text: &str, now: Instant) {
        let normalized = normalize_line_endings(text);
        let kind = if normalized.chars().count() == 1 {
            let ch = normalized.chars().next().unwrap();
            if ch.is_whitespace() {
                EditKind::InsertWhitespace
            } else {
                EditKind::InsertChar
            }
        } else if normalized.len() > 1 {
            EditKind::Paste
        } else {
            EditKind::Other
        };
        let range = self.selection.range();
        self.replace_range_at(range, &normalized, kind, now);
    }

    pub fn paste(&mut self, text: &str) {
        let range = self.selection.range();
        self.replace_range_at(range, text, EditKind::Paste, Instant::now());
    }

    pub fn selected_text(&self) -> String {
        if self.selection.is_empty() {
            String::new()
        } else {
            self.buffer.slice(self.selection.range())
        }
    }

    pub fn cut(&mut self) -> Option<String> {
        if self.selection.is_empty() {
            return None;
        }
        let text = self.selected_text();
        let range = self.selection.range();
        self.replace_range_at(range, "", EditKind::Other, Instant::now());
        Some(text)
    }

    pub fn backspace(&mut self) {
        self.backspace_at(Instant::now());
    }

    pub fn backspace_at(&mut self, now: Instant) {
        let range = if !self.selection.is_empty() {
            self.selection.range()
        } else {
            let head = self.selection.head;
            if head == 0 {
                return;
            }
            let prev = self.buffer.prev_grapheme_boundary(head);
            prev..head
        };
        self.replace_range_at(range, "", EditKind::DeleteBackward, now);
    }

    pub fn delete_forward(&mut self) {
        self.delete_forward_at(Instant::now());
    }

    pub fn delete_forward_at(&mut self, now: Instant) {
        let range = if !self.selection.is_empty() {
            self.selection.range()
        } else {
            let head = self.selection.head;
            if head >= self.buffer.len_bytes() {
                return;
            }
            let next = self.buffer.next_grapheme_boundary(head);
            head..next
        };
        self.replace_range_at(range, "", EditKind::DeleteForward, now);
    }

    pub fn delete_word_backward(&mut self) {
        let range = if !self.selection.is_empty() {
            self.selection.range()
        } else {
            let head = self.selection.head;
            if head == 0 {
                return;
            }
            let prev = self.buffer.prev_word_boundary(head);
            prev..head
        };
        self.replace_range_at(range, "", EditKind::Other, Instant::now());
    }

    pub fn delete_word_forward(&mut self) {
        let range = if !self.selection.is_empty() {
            self.selection.range()
        } else {
            let head = self.selection.head;
            if head >= self.buffer.len_bytes() {
                return;
            }
            let next = self.buffer.next_word_boundary(head);
            head..next
        };
        self.replace_range_at(range, "", EditKind::Other, Instant::now());
    }

    /// MarkText-style smart Enter:
    /// - Continues bullet lists (`- `, `* `, `+ `), task lists (`- [ ] `),
    ///   ordered lists (`1. ` -> `2. `), and blockquotes (`> `), including from
    ///   continuation lines of a multi-line list item.
    /// - Pressing Enter on an empty list/quote marker removes the marker to exit.
    /// - Preserves leading indentation inside code blocks and inserts single `\n`
    ///   inside math blocks, tables, headings, and blank lines.
    /// - Inside reflowed prose paragraphs, inserts a paragraph break (`\n\n`).
    pub fn insert_newline_smart(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let cursor = range.start;
        let line_idx = self.buffer.byte_to_line(cursor);
        let line_range = self.buffer.line_content_range(line_idx);
        let line_text = self.buffer.slice(line_range.clone());
        let cursor_col = cursor.saturating_sub(line_range.start);

        if range.is_empty()
            && let Some(continuation) = compute_list_or_quote_continuation(&line_text, cursor_col)
        {
            match continuation {
                LineContinuation::ExitPrefix => {
                    self.replace_range_at(line_range, "", EditKind::Formatting, now);
                    return;
                }
                LineContinuation::Continue(prefix) => {
                    let insert = format!("\n{prefix}");
                    self.replace_range_at(cursor..cursor, &insert, EditKind::InsertWhitespace, now);
                    return;
                }
            }
        }

        // Preserve leading indentation inside fenced code blocks.
        if self.is_inside_fenced_code(line_idx) {
            let indent: String = line_text
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let insert = format!("\n{indent}");
            self.replace_range_at(range, &insert, EditKind::InsertWhitespace, now);
            return;
        }

        // Keep single newlines inside front-matter, display math, tables, headings, blank lines, and markers.
        if self.is_inside_front_matter(line_idx)
            || self.is_inside_display_math(line_idx)
            || is_non_paragraph_line(&line_text)
        {
            self.replace_range_at(range, "\n", EditKind::InsertWhitespace, now);
            return;
        }

        // Pressing Enter from a continuation line of a multi-line list item starts the next item.
        if let Some((next_prefix, _)) = self.owning_list_continuation(line_idx) {
            let insert = format!("\n{next_prefix}");
            self.replace_range_at(range, &insert, EditKind::InsertWhitespace, now);
            return;
        }

        // Inside a reflowed prose paragraph, Enter starts a new Markdown paragraph (`\n\n`).
        self.replace_range_at(range, "\n\n", EditKind::InsertWhitespace, now);
    }

    /// Inserts a CommonMark backslash hard line break (`\\\n`) inside prose paragraphs,
    /// list items (preserving continuation indent), and blockquotes (preserving `> ` prefix).
    /// Falls back to a single `\n` inside code blocks, display math, tables, and blank lines.
    pub fn insert_hard_break(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let line_idx = self.buffer.byte_to_line(range.start);
        let line_text = self.buffer.line_text(line_idx);

        if self.is_inside_fenced_code(line_idx)
            || self.is_inside_display_math(line_idx)
            || is_non_paragraph_line(&line_text)
        {
            self.replace_range_at(range, "\n", EditKind::InsertWhitespace, now);
            return;
        }

        if let Some(bq_prefix) = blockquote_hard_break_prefix(&line_text) {
            let insert = format!("\\\n{bq_prefix}");
            self.replace_range_at(range, &insert, EditKind::InsertWhitespace, now);
            return;
        }

        if let Some(cont_indent) = list_item_continuation_indent(&line_text)
            .or_else(|| self.owning_list_continuation(line_idx).map(|(_, ind)| ind))
        {
            let insert = format!("\\\n{cont_indent}");
            self.replace_range_at(range, &insert, EditKind::InsertWhitespace, now);
            return;
        }

        self.replace_range_at(range, "\\\n", EditKind::InsertWhitespace, now);
    }

    /// Tab indentation (indents list items by 2 spaces or inserts 2 spaces).
    pub fn indent(&mut self) {
        let now = Instant::now();
        let line_idx = self.buffer.byte_to_line(self.selection.head);
        let line_range = self.buffer.line_content_range(line_idx);
        let line_text = self.buffer.slice(line_range.clone());
        if is_list_line(&line_text) {
            let new_sel = Selection::new(self.selection.anchor + 2, self.selection.head + 2);
            self.apply_edits_at(
                vec![(line_range.start..line_range.start, "  ".to_string())],
                new_sel,
                EditKind::Formatting,
                now,
            );
        } else {
            let range = self.selection.range();
            self.replace_range_at(range, "  ", EditKind::InsertWhitespace, now);
        }
    }

    /// Shift+Tab outdentation (removes up to 2 leading spaces or a leading tab).
    pub fn outdent(&mut self) {
        let now = Instant::now();
        let line_idx = self.buffer.byte_to_line(self.selection.head);
        let line_range = self.buffer.line_content_range(line_idx);
        let line_text = self.buffer.slice(line_range.clone());
        let remove_len = if line_text.starts_with("  ") {
            2
        } else if line_text.starts_with(' ') || line_text.starts_with('\t') {
            1
        } else {
            0
        };
        if remove_len > 0 {
            let start = line_range.start;
            let new_anchor = if self.selection.anchor >= start + remove_len {
                self.selection.anchor - remove_len
            } else {
                start
            };
            let new_head = if self.selection.head >= start + remove_len {
                self.selection.head - remove_len
            } else {
                start
            };
            self.apply_edits_at(
                vec![(start..start + remove_len, String::new())],
                Selection::new(new_anchor, new_head),
                EditKind::Formatting,
                now,
            );
        }
    }

    /// Wraps or unwraps the current selection (or inserts empty pair) with `marker`
    /// such as `"**"`, `"*"`, `"~~"`, `` "`" ``, or `"$"`.
    pub fn toggle_inline_wrap(&mut self, marker: &str) {
        let now = Instant::now();
        let mlen = marker.len();
        let range = self.selection.range();

        // Check if already wrapped immediately outside the selection.
        if range.start >= mlen && range.end + mlen <= self.buffer.len_bytes() {
            let before = self.buffer.slice((range.start - mlen)..range.start);
            let after = self.buffer.slice(range.end..(range.end + mlen));
            if before == marker && after == marker {
                let inner = self.buffer.slice(range.clone());
                let outer = (range.start - mlen)..(range.end + mlen);
                let new_sel = Selection::new(range.start - mlen, range.end - mlen);
                self.apply_edits_at(vec![(outer, inner)], new_sel, EditKind::Formatting, now);
                return;
            }
        }

        // Check if the selected text itself starts and ends with the marker.
        if !range.is_empty() && range.len() >= mlen * 2 {
            let selected = self.buffer.slice(range.clone());
            if selected.starts_with(marker) && selected.ends_with(marker) {
                let inner = selected[mlen..selected.len() - mlen].to_string();
                let new_sel = Selection::new(range.start, range.start + inner.len());
                self.apply_edits_at(vec![(range, inner)], new_sel, EditKind::Formatting, now);
                return;
            }
        }

        // Wrap selection or insert empty marker pair with cursor in the middle.
        let selected = self.buffer.slice(range.clone());
        let wrapped = format!("{marker}{selected}{marker}");
        let new_sel = if range.is_empty() {
            Selection::collapsed(range.start + mlen)
        } else {
            Selection::new(range.start + mlen, range.end + mlen)
        };
        self.apply_edits_at(vec![(range, wrapped)], new_sel, EditKind::Formatting, now);
    }

    pub fn toggle_bold(&mut self) {
        self.toggle_inline_wrap("**");
    }

    pub fn toggle_italic(&mut self) {
        self.toggle_inline_wrap("*");
    }

    pub fn toggle_strikethrough(&mut self) {
        self.toggle_inline_wrap("~~");
    }

    pub fn toggle_inline_code(&mut self) {
        self.toggle_inline_wrap("`");
    }

    pub fn toggle_inline_math(&mut self) {
        self.toggle_inline_wrap("$");
    }

    pub fn insert_link(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let selected = self.buffer.slice(range.clone());
        if selected.is_empty() {
            let inserted = "[](https://)";
            let sel = Selection::collapsed(range.start + 1);
            self.apply_edits_at(
                vec![(range, inserted.to_string())],
                sel,
                EditKind::Formatting,
                now,
            );
        } else {
            let inserted = format!("[{selected}](https://)");
            let url_start = range.start + selected.len() + 3;
            let url_end = url_start + "https://".len();
            self.apply_edits_at(
                vec![(range, inserted)],
                Selection::new(url_start, url_end),
                EditKind::Formatting,
                now,
            );
        }
    }

    /// Sets the current line's heading level (`1..=6`), or `0` to convert back to paragraph.
    /// Calling with the same level toggles it back to paragraph.
    pub fn set_heading_level(&mut self, level: u8) {
        let now = Instant::now();
        let line_idx = self.buffer.byte_to_line(self.selection.head);
        let line_range = self.buffer.line_content_range(line_idx);
        let line_text = self.buffer.slice(line_range.clone());

        let existing_hashes = line_text.bytes().take_while(|&b| b == b'#').count();
        let (old_prefix_len, existing_level) = if existing_hashes > 0
            && existing_hashes <= 6
            && line_text.as_bytes().get(existing_hashes) == Some(&b' ')
        {
            (existing_hashes + 1, existing_hashes as u8)
        } else {
            (0, 0)
        };

        let target_level = if level == existing_level {
            0
        } else {
            level.min(6)
        };
        let new_prefix = if target_level == 0 {
            String::new()
        } else {
            format!("{} ", "#".repeat(target_level as usize))
        };

        let replace_end = line_range.start + old_prefix_len;
        let delta = new_prefix.len() as isize - old_prefix_len as isize;
        let new_head = (self.selection.head as isize + delta).max(line_range.start as isize) as usize;
        self.apply_edits_at(
            vec![(line_range.start..replace_end, new_prefix)],
            Selection::collapsed(new_head),
            EditKind::Formatting,
            now,
        );
    }

    pub fn toggle_blockquote(&mut self) {
        self.toggle_line_prefix("> ");
    }

    pub fn toggle_bullet_list(&mut self) {
        self.toggle_line_prefix("- ");
    }

    pub fn toggle_ordered_list(&mut self) {
        self.toggle_line_prefix("1. ");
    }

    pub fn toggle_task_list(&mut self) {
        self.toggle_line_prefix("- [ ] ");
    }

    fn toggle_line_prefix(&mut self, prefix: &str) {
        let now = Instant::now();
        let line_idx = self.buffer.byte_to_line(self.selection.head);
        let line_range = self.buffer.line_content_range(line_idx);
        let line_text = self.buffer.slice(line_range.clone());
        let indent_len = line_text.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
        let after_indent = &line_text[indent_len..];
        let insert_pos = line_range.start + indent_len;

        if after_indent.starts_with(prefix) {
            let new_head = self.selection.head.saturating_sub(prefix.len()).max(insert_pos);
            self.apply_edits_at(
                vec![(insert_pos..insert_pos + prefix.len(), String::new())],
                Selection::collapsed(new_head),
                EditKind::Formatting,
                now,
            );
        } else {
            let new_head = self.selection.head + prefix.len();
            self.apply_edits_at(
                vec![(insert_pos..insert_pos, prefix.to_string())],
                Selection::collapsed(new_head),
                EditKind::Formatting,
                now,
            );
        }
    }

    /// Toggles a Markdown task checkbox (`[ ]` <-> `[x]`) at the byte index of `[`.
    pub fn toggle_task_checkbox_at(&mut self, bracket_byte: usize) -> bool {
        if bracket_byte + 3 > self.buffer.len_bytes() {
            return false;
        }
        let slice = self.buffer.slice(bracket_byte..bracket_byte + 3);
        let replacement = match slice.as_str() {
            "[ ]" => "[x]",
            "[x]" | "[X]" => "[ ]",
            _ => return false,
        };
        let keep_sel = self.selection;
        self.apply_edits_at(
            vec![(bracket_byte..bracket_byte + 3, replacement.to_string())],
            keep_sel,
            EditKind::Formatting,
            Instant::now(),
        );
        true
    }

    pub fn insert_code_block(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let selected = self.buffer.slice(range.clone());
        let prefix = if range.start > 0 && self.buffer.slice(range.start - 1..range.start) != "\n" {
            "\n"
        } else {
            ""
        };
        let text = format!("{prefix}```rust\n{selected}\n```\n");
        let cursor = range.start + prefix.len() + "```rust\n".len() + selected.len();
        self.apply_edits_at(
            vec![(range, text)],
            Selection::collapsed(cursor),
            EditKind::Formatting,
            now,
        );
    }

    pub fn insert_math_block(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let selected = self.buffer.slice(range.clone());
        let prefix = if range.start > 0 && self.buffer.slice(range.start - 1..range.start) != "\n" {
            "\n"
        } else {
            ""
        };
        let body = if selected.is_empty() {
            "\\int_{0}^{\\infty} e^{-x^2} \\, dx = \\frac{\\sqrt{\\pi}}{2}"
        } else {
            selected.as_str()
        };
        let text = format!("{prefix}$$\n{body}\n$$\n");
        let start = range.start + prefix.len() + 3;
        let end = start + body.len();
        self.apply_edits_at(
            vec![(range, text)],
            Selection::new(start, end),
            EditKind::Formatting,
            now,
        );
    }

    pub fn insert_mermaid_diagram(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let selected = self.buffer.slice(range.clone());
        let prefix = if range.start > 0 && self.buffer.slice(range.start - 1..range.start) != "\n" {
            "\n"
        } else {
            ""
        };
        let body = if selected.is_empty() {
            "flowchart LR\n  A[Start] --> B{Decision}\n  B -->|Yes| C[Done]\n  B -->|No| D[Retry]"
        } else {
            selected.as_str()
        };
        let text = format!("{prefix}```mermaid\n{body}\n```\n");
        let start = range.start + prefix.len() + "```mermaid\n".len();
        let end = start + body.len();
        self.apply_edits_at(
            vec![(range, text)],
            Selection::new(start, end),
            EditKind::Formatting,
            now,
        );
    }

    pub fn insert_table(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let prefix = if range.start > 0 && self.buffer.slice(range.start - 1..range.start) != "\n" {
            "\n"
        } else {
            ""
        };
        let table = format!(
            "{prefix}| Column 1 | Column 2 | Column 3 |\n| --- | :---: | ---: |\n| Cell 1 | Cell 2 | Cell 3 |\n"
        );
        let cursor = range.start + prefix.len() + 2;
        self.apply_edits_at(
            vec![(range, table)],
            Selection::collapsed(cursor),
            EditKind::Formatting,
            now,
        );
    }

    pub fn insert_horizontal_rule(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let prefix = if range.start > 0 && self.buffer.slice(range.start - 1..range.start) != "\n" {
            "\n"
        } else {
            ""
        };
        let text = format!("{prefix}---\n");
        let cursor = range.start + text.len();
        self.apply_edits_at(
            vec![(range, text)],
            Selection::collapsed(cursor),
            EditKind::Formatting,
            now,
        );
    }

    pub fn insert_toc(&mut self) {
        let now = Instant::now();
        let range = self.selection.range();
        let prefix = if range.start > 0 && self.buffer.slice(range.start - 1..range.start) != "\n" {
            "\n"
        } else {
            ""
        };
        let text = format!("{prefix}[TOC]\n\n");
        let cursor = range.start + text.len();
        self.apply_edits_at(
            vec![(range, text)],
            Selection::collapsed(cursor),
            EditKind::Formatting,
            now,
        );
    }

    /// Inserts a commented YAML front-matter template at the top of the document (or focuses
    /// existing front-matter if line 0 already begins with a YAML front-matter block).
    pub fn insert_front_matter(&mut self) {
        let now = Instant::now();
        let full_text = self.buffer.text();
        if let Some(fm) = crate::markdown::parse_front_matter(&full_text) {
            let target_line = 1.min(fm.line_range.end.saturating_sub(1));
            let target_byte = self.buffer.line_content_range(target_line).end;
            self.move_to(target_byte, false);
            return;
        }

        // Pre-fill `title:` from the first `# H1` heading or file stem if available.
        let suggested_title = full_text
            .lines()
            .find_map(|l| l.strip_prefix("# ").map(|t| t.trim().to_string()))
            .filter(|t| !t.is_empty())
            .or_else(|| {
                self.file_path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .and_then(|s| s.to_str())
                    .map(str::to_string)
            });

        let template = crate::markdown::default_front_matter_template(suggested_title.as_deref());
        // Select the title value on line 1 (`---\ntitle: <selected>\n...`) for immediate editing.
        let title_start = "---\ntitle: ".len();
        let title_end = template[title_start..]
            .find('\n')
            .map(|rel| title_start + rel)
            .unwrap_or(title_start);
        self.apply_edits_at(
            vec![(0..0, template)],
            Selection::new(title_start, title_end),
            EditKind::Formatting,
            now,
        );
    }

    // --- Undo / Redo ---

    pub fn undo(&mut self) -> bool {
        if let Some(sel) = self.history.undo(&mut self.buffer) {
            self.selection = sel;
            self.recompute_find_matches();
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(sel) = self.history.redo(&mut self.buffer) {
            self.selection = sel;
            self.recompute_find_matches();
            true
        } else {
            false
        }
    }

    // --- Cursor & Selection Movement ---

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let clamped = self.buffer.clamp_to_char_boundary(offset);
        if extend {
            self.selection.head = clamped;
        } else {
            self.selection = Selection::collapsed(clamped);
        }
        self.history.break_coalescing();
    }

    pub fn move_left(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            self.move_to(self.selection.start(), false);
        } else {
            let next = self.buffer.prev_grapheme_boundary(self.selection.head);
            self.move_to(next, extend);
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            self.move_to(self.selection.end(), false);
        } else {
            let next = self.buffer.next_grapheme_boundary(self.selection.head);
            self.move_to(next, extend);
        }
    }

    pub fn move_word_left(&mut self, extend: bool) {
        let next = self.buffer.prev_word_boundary(self.selection.head);
        self.move_to(next, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let next = self.buffer.next_word_boundary(self.selection.head);
        self.move_to(next, extend);
    }

    pub fn move_line_start(&mut self, extend: bool) {
        let start = self.buffer.line_start(self.selection.head);
        self.move_to(start, extend);
    }

    pub fn move_line_end(&mut self, extend: bool) {
        let end = self.buffer.line_end(self.selection.head);
        self.move_to(end, extend);
    }

    pub fn move_doc_start(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn move_doc_end(&mut self, extend: bool) {
        self.move_to(self.buffer.len_bytes(), extend);
    }

    pub fn move_up_logical(&mut self, extend: bool) {
        let cur_line = self.buffer.byte_to_line(self.selection.head);
        if cur_line == 0 {
            self.move_to(0, extend);
            return;
        }
        let cur_start = self.buffer.line_to_byte(cur_line);
        let col_chars = self.buffer.slice(cur_start..self.selection.head).chars().count();
        let prev_range = self.buffer.line_content_range(cur_line - 1);
        let prev_text = self.buffer.slice(prev_range.clone());
        let byte_col = prev_text
            .char_indices()
            .nth(col_chars)
            .map(|(i, _)| i)
            .unwrap_or(prev_text.len());
        self.move_to(prev_range.start + byte_col, extend);
    }

    pub fn move_down_logical(&mut self, extend: bool) {
        let cur_line = self.buffer.byte_to_line(self.selection.head);
        let last_line = self.buffer.line_count().saturating_sub(1);
        if cur_line >= last_line {
            self.move_to(self.buffer.len_bytes(), extend);
            return;
        }
        let cur_start = self.buffer.line_to_byte(cur_line);
        let col_chars = self.buffer.slice(cur_start..self.selection.head).chars().count();
        let next_range = self.buffer.line_content_range(cur_line + 1);
        let next_text = self.buffer.slice(next_range.clone());
        let byte_col = next_text
            .char_indices()
            .nth(col_chars)
            .map(|(i, _)| i)
            .unwrap_or(next_text.len());
        self.move_to(next_range.start + byte_col, extend);
    }

    pub fn select_all(&mut self) {
        self.selection = Selection::new(0, self.buffer.len_bytes());
        self.history.break_coalescing();
    }

    pub fn select_word_at(&mut self, offset: usize) {
        let range = self.buffer.word_range_at(offset);
        self.selection = Selection::new(range.start, range.end);
        self.history.break_coalescing();
    }

    pub fn select_line_at(&mut self, offset: usize) {
        let line = self.buffer.byte_to_line(offset);
        let range = self.buffer.line_full_range(line);
        self.selection = Selection::new(range.start, range.end);
        self.history.break_coalescing();
    }

    // --- Find & Replace ---

    pub fn set_find_query(&mut self, query: &str) {
        self.find_query = query.to_string();
        self.recompute_find_matches();
        if !self.find_matches.is_empty() {
            let head = self.selection.head;
            let idx = self
                .find_matches
                .iter()
                .position(|r| r.start >= head)
                .unwrap_or(0);
            self.active_match = Some(idx);
        } else {
            self.active_match = None;
        }
    }

    fn recompute_find_matches(&mut self) {
        self.find_matches.clear();
        if self.find_query.is_empty() {
            self.active_match = None;
            return;
        }
        let text = self.buffer.text();
        let needle = self.find_query.to_lowercase();
        let haystack = text.to_lowercase();
        if haystack.len() == text.len() {
            let mut start = 0;
            while let Some(pos) = haystack[start..].find(&needle) {
                let abs = start + pos;
                let end = abs + needle.len();
                if text.is_char_boundary(abs) && text.is_char_boundary(end) {
                    self.find_matches.push(abs..end);
                }
                start = abs + needle.len().max(1);
            }
        } else {
            // Fallback to exact case-sensitive match when Unicode case folding changes byte length.
            let mut start = 0;
            while let Some(pos) = text[start..].find(&self.find_query) {
                let abs = start + pos;
                let end = abs + self.find_query.len();
                self.find_matches.push(abs..end);
                start = abs + self.find_query.len().max(1);
            }
        }
        if self.find_matches.is_empty() {
            self.active_match = None;
        } else if let Some(idx) = self.active_match
            && idx >= self.find_matches.len()
        {
            self.active_match = Some(0);
        }
    }

    pub fn find_next(&mut self) -> Option<Range<usize>> {
        if self.find_matches.is_empty() {
            return None;
        }
        let next = match self.active_match {
            Some(i) => (i + 1) % self.find_matches.len(),
            None => 0,
        };
        self.active_match = Some(next);
        let range = self.find_matches[next].clone();
        self.selection = Selection::new(range.start, range.end);
        self.history.break_coalescing();
        Some(range)
    }

    pub fn find_prev(&mut self) -> Option<Range<usize>> {
        if self.find_matches.is_empty() {
            return None;
        }
        let prev = match self.active_match {
            Some(0) | None => self.find_matches.len() - 1,
            Some(i) => i - 1,
        };
        self.active_match = Some(prev);
        let range = self.find_matches[prev].clone();
        self.selection = Selection::new(range.start, range.end);
        self.history.break_coalescing();
        Some(range)
    }

    pub fn replace_all(&mut self, replacement: &str) -> usize {
        if self.find_matches.is_empty() {
            return 0;
        }
        let matches = self.find_matches.clone();
        let count = matches.len();
        // Apply from end to start so earlier byte offsets remain valid.
        let edits: Vec<(Range<usize>, String)> = matches
            .into_iter()
            .rev()
            .map(|r| (r, replacement.to_string()))
            .collect();
        let final_sel = Selection::collapsed(self.selection.start().min(self.buffer.len_bytes()));
        self.apply_edits_at(edits, final_sel, EditKind::Other, Instant::now());
        count
    }

    fn is_inside_fenced_code(&self, target_line: usize) -> bool {
        let mut inside = false;
        let mut fence_char = b'`';
        for i in 0..=target_line {
            let text = self.buffer.line_text(i);
            let trimmed = text.trim_start();
            if !inside {
                if trimmed.starts_with("```") {
                    inside = true;
                    fence_char = b'`';
                } else if trimmed.starts_with("~~~") {
                    inside = true;
                    fence_char = b'~';
                }
            } else if (fence_char == b'`' && trimmed.starts_with("```"))
                || (fence_char == b'~' && trimmed.starts_with("~~~"))
            {
                inside = false;
            }
        }
        inside
    }

    fn is_inside_front_matter(&self, target_line: usize) -> bool {
        if self.buffer.line_count() < 2 {
            return false;
        }
        if self.buffer.line_text(0).trim_end_matches([' ', '\t']) != "---" {
            return false;
        }
        for i in 1..self.buffer.line_count() {
            let line = self.buffer.line_text(i);
            let trimmed = line.trim_end_matches([' ', '\t']);
            if trimmed == "---" || trimmed == "..." {
                return target_line <= i;
            }
        }
        false
    }

    fn is_inside_display_math(&self, target_line: usize) -> bool {
        let mut inside_code = false;
        let mut fence_char = b'`';
        let mut inside_math = false;
        for i in 0..=target_line {
            let text = self.buffer.line_text(i);
            let trimmed = text.trim();
            if !inside_code {
                if trimmed.starts_with("```") {
                    inside_code = true;
                    fence_char = b'`';
                    continue;
                } else if trimmed.starts_with("~~~") {
                    inside_code = true;
                    fence_char = b'~';
                    continue;
                }
            } else {
                if (fence_char == b'`' && trimmed.starts_with("```"))
                    || (fence_char == b'~' && trimmed.starts_with("~~~"))
                {
                    inside_code = false;
                }
                continue;
            }
            if trimmed == "$$" {
                inside_math = !inside_math;
            }
        }
        inside_math
    }

    /// If `line_idx` is a continuation line belonging to a preceding multi-line list item,
    /// returns `(next_item_prefix, hard_break_continuation_indent)`.
    fn owning_list_continuation(&self, line_idx: usize) -> Option<(String, String)> {
        if line_idx == 0 {
            return None;
        }
        let mut i = line_idx;
        while i > 0 {
            i -= 1;
            let text = self.buffer.line_text(i);
            if is_list_line(&text) {
                let next_prefix = match compute_list_or_quote_continuation(&text, text.len()) {
                    Some(LineContinuation::Continue(p)) => p,
                    _ => return None,
                };
                let indent = list_item_continuation_indent(&text).unwrap_or_default();
                return Some((next_prefix, indent));
            }
            if is_non_paragraph_line(&text) || blockquote_hard_break_prefix(&text).is_some() {
                return None;
            }
        }
        None
    }
}

fn initial_body_offset(buffer: &DocumentBuffer) -> usize {
    let text = buffer.text();
    let Some(fm) = crate::markdown::parse_front_matter(&text) else {
        return 0;
    };
    let mut offset = fm.body_start_byte.min(text.len());
    while offset < text.len() && text.as_bytes()[offset] == b'\n' {
        offset += 1;
    }
    buffer.clamp_to_char_boundary(offset)
}

fn is_non_paragraph_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with("$$")
        || trimmed.starts_with('|')
        || trimmed.eq_ignore_ascii_case("[toc]")
        || trimmed.eq_ignore_ascii_case("[[_toc_]]")
    {
        return true;
    }
    // ATX heading
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &line[hashes..];
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return true;
        }
    }
    // Footnote definition
    if let Some(after_open) = line.strip_prefix("[^")
        && after_open.contains("]:")
    {
        return true;
    }
    // Thematic break (`---`, `***`, `___`)
    let mut marker: Option<char> = None;
    let mut count = 0;
    let mut is_hr = true;
    for ch in trimmed.chars() {
        if ch == ' ' || ch == '\t' {
            continue;
        }
        if ch == '-' || ch == '*' || ch == '_' {
            match marker {
                None => {
                    marker = Some(ch);
                    count = 1;
                }
                Some(m) if m == ch => count += 1,
                _ => {
                    is_hr = false;
                    break;
                }
            }
        } else {
            is_hr = false;
            break;
        }
    }
    if is_hr && count >= 3 {
        return true;
    }
    // Standalone image line
    if trimmed.starts_with("![") && trimmed.ends_with(')') && trimmed.contains("](") {
        return true;
    }
    false
}

fn blockquote_hard_break_prefix(line: &str) -> Option<String> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    if leading_spaces <= 3 && line[leading_spaces..].starts_with('>') {
        let mut idx = leading_spaces;
        let bytes = line.as_bytes();
        while idx < bytes.len() && bytes[idx] == b'>' {
            idx += 1;
            if idx < bytes.len() && bytes[idx] == b' ' {
                idx += 1;
            }
        }
        Some(line[..idx].to_string())
    } else {
        None
    }
}

fn list_item_continuation_indent(line: &str) -> Option<String> {
    let indent_len = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];
    for bullet in ["- ", "* ", "+ "] {
        if rest.starts_with(bullet) {
            return Some(format!("{indent}  "));
        }
    }
    if let Some((_, marker_len)) = parse_ordered_prefix(rest) {
        return Some(format!("{indent}{}", " ".repeat(marker_len)));
    }
    None
}

enum LineContinuation {
    ExitPrefix,
    Continue(String),
}

fn is_list_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || parse_ordered_prefix(trimmed).is_some()
}

fn parse_ordered_prefix(s: &str) -> Option<(u64, usize)> {
    let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let rest = &s[digits..];
    if rest.starts_with(". ") || rest.starts_with(") ") {
        let num = s[..digits].parse::<u64>().ok()?;
        Some((num, digits + 2))
    } else {
        None
    }
}

fn compute_list_or_quote_continuation(line: &str, cursor_col: usize) -> Option<LineContinuation> {
    let indent_len = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];

    // Blockquote: `> `
    if let Some(after) = rest.strip_prefix("> ") {
        if cursor_col < indent_len + 2 {
            return None;
        }
        if after.trim().is_empty() {
            return Some(LineContinuation::ExitPrefix);
        }
        return Some(LineContinuation::Continue(format!("{indent}> ")));
    }

    // Task list: `- [ ] ` / `- [x] ` / `* [ ] `
    for bullet in ["- ", "* ", "+ "] {
        if let Some(after_bullet) = rest.strip_prefix(bullet) {
            for checkbox in ["[ ] ", "[x] ", "[X] "] {
                if let Some(after_box) = after_bullet.strip_prefix(checkbox) {
                    let prefix_len = indent_len + bullet.len() + checkbox.len();
                    if cursor_col < prefix_len {
                        return None;
                    }
                    if after_box.trim().is_empty() {
                        return Some(LineContinuation::ExitPrefix);
                    }
                    return Some(LineContinuation::Continue(format!("{indent}{bullet}[ ] ")));
                }
            }
            let prefix_len = indent_len + bullet.len();
            if cursor_col < prefix_len {
                return None;
            }
            if after_bullet.trim().is_empty() {
                return Some(LineContinuation::ExitPrefix);
            }
            return Some(LineContinuation::Continue(format!("{indent}{bullet}")));
        }
    }

    // Ordered list: `1. ` / `1) `
    if let Some((num, marker_len)) = parse_ordered_prefix(rest) {
        let prefix_len = indent_len + marker_len;
        if cursor_col < prefix_len {
            return None;
        }
        let delim = &rest[marker_len - 2..marker_len];
        let after = &rest[marker_len..];
        if after.trim().is_empty() {
            return Some(LineContinuation::ExitPrefix);
        }
        return Some(LineContinuation::Continue(format!(
            "{indent}{}{delim}",
            num + 1
        )));
    }

    None
}
