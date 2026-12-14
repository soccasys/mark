use std::ops::Range;

use super::parser::{InlineKind, InlineSpan};

/// Visual style flags applied to a contiguous slice of projected display text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub link: bool,
    pub math_source: bool,
    pub footnote_ref: bool,
    /// True for revealed Markdown syntax punctuation (`**`, `# `, `> `, `` ` ``, `$`).
    pub syntax_marker: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRun {
    pub range: Range<usize>,
    pub style: InlineStyle,
}

/// An inline math `$...$` span that is currently collapsed into a non-breaking-space
/// slot so the UI can paint a crisp Typst equation image inline over those pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineMathSlot {
    pub display_range: Range<usize>,
    pub buffer_range: Range<usize>,
    pub latex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSlot {
    pub display_range: Range<usize>,
    pub buffer_range: Range<usize>,
    pub url: String,
}

/// Result of projecting one logical Markdown line into WYSIWYG display text with
/// bidirectional byte-offset mapping between buffer coordinates and visual coordinates.
#[derive(Debug, Clone)]
pub struct ProjectedLine {
    pub buffer_range: Range<usize>,
    pub display_text: String,
    pub runs: Vec<StyleRun>,
    pub inline_maths: Vec<InlineMathSlot>,
    pub links: Vec<LinkSlot>,
    /// For every byte index `d` in `0..=display_text.len()`, stores the corresponding
    /// buffer byte offset (monotonically non-decreasing).
    display_to_buf: Vec<usize>,
    /// For every local buffer byte `b` in `0..=buffer_range.len()`, stores the
    /// corresponding display byte offset (monotonically non-decreasing).
    buf_to_display: Vec<usize>,
}

impl ProjectedLine {
    /// Maps a UTF-8 byte offset in `display_text` to a valid UTF-8 byte offset in the buffer.
    pub fn display_to_buffer(&self, display_byte: usize) -> usize {
        let clamped = display_byte.min(self.display_text.len());
        self.display_to_buf[clamped]
    }

    /// Maps an absolute buffer byte offset within this line to a display byte offset.
    pub fn buffer_to_display(&self, buffer_byte: usize) -> usize {
        if buffer_byte <= self.buffer_range.start {
            return 0;
        }
        let local = (buffer_byte - self.buffer_range.start).min(self.buffer_range.len());
        self.buf_to_display[local]
    }
}

/// Projects a single logical line (`line_text`, located at `line_start_byte` in the buffer)
/// into WYSIWYG display text, hiding Markdown delimiters whenever `active_selection` does
/// not overlap them and revealing them with `syntax_marker` styling when focused.
///
/// `prefix_len` is the byte length of any block-level prefix (`## `, `> `, `- `, `- [ ] `)
/// that should be hidden when the cursor is outside the line (or outside the prefix).
///
/// `inline_math_slots` returns the number of non-breaking spaces (`\u{00A0}`) to reserve
/// for a collapsed inline math expression (or `None` to fall back to showing the LaTeX text).
#[allow(clippy::too_many_arguments)]
pub fn project_line<F>(
    line_text: &str,
    line_start_byte: usize,
    prefix_len: usize,
    hide_prefix_when_unfocused: bool,
    always_hide_prefix: bool,
    inlines: &[&InlineSpan],
    active_selection: Range<usize>,
    mut inline_math_slots: F,
) -> ProjectedLine
where
    F: FnMut(&str) -> Option<usize>,
{
    let len = line_text.len();
    let line_end_byte = line_start_byte + len;
    let line_is_focused =
        active_selection.start <= line_end_byte && active_selection.end >= line_start_byte;

    // Track per-byte visibility and style across the local line.
    let mut visible = vec![true; len];
    let mut styles = vec![InlineStyle::default(); len];

    // 1. Handle block-level prefix (`## `, `> `, `- `, `- [ ] `, etc.)
    let clamped_prefix = prefix_len.min(len);
    if clamped_prefix > 0 {
        let prefix_buf_range = line_start_byte..(line_start_byte + clamped_prefix);
        let cursor_in_prefix = active_selection.start <= prefix_buf_range.end
            && active_selection.end >= prefix_buf_range.start;

        let hide_prefix = if always_hide_prefix {
            !cursor_in_prefix
        } else if hide_prefix_when_unfocused {
            !line_is_focused
        } else {
            false
        };

        for i in 0..clamped_prefix {
            if hide_prefix {
                visible[i] = false;
            } else {
                styles[i].syntax_marker = true;
            }
        }
    }

    // Track inline math spans to replace with NBSP slots when unfocused.
    let mut math_replacements: Vec<(Range<usize>, usize, String)> = Vec::new();
    let mut raw_links: Vec<(Range<usize>, Range<usize>, String)> = Vec::new();

    // 2. Apply inline spans
    for span in inlines {
        if span.range.end <= line_start_byte || span.range.start >= line_end_byte {
            continue;
        }
        let local_start = span.range.start.saturating_sub(line_start_byte).min(len);
        let local_end = span.range.end.saturating_sub(line_start_byte).min(len);
        let content_start = span
            .content_range
            .start
            .saturating_sub(line_start_byte)
            .min(len);
        let content_end = span
            .content_range
            .end
            .saturating_sub(line_start_byte)
            .min(len);

        let span_focused =
            active_selection.start <= span.range.end && active_selection.end >= span.range.start;

        match &span.kind {
            InlineKind::Bold => {
                for s in &mut styles[content_start..content_end] {
                    s.bold = true;
                }
                mark_delims(
                    &mut visible,
                    &mut styles,
                    local_start..content_start,
                    content_end..local_end,
                    span_focused,
                );
            }
            InlineKind::Italic => {
                for s in &mut styles[content_start..content_end] {
                    s.italic = true;
                }
                mark_delims(
                    &mut visible,
                    &mut styles,
                    local_start..content_start,
                    content_end..local_end,
                    span_focused,
                );
            }
            InlineKind::Strikethrough => {
                for s in &mut styles[content_start..content_end] {
                    s.strikethrough = true;
                }
                mark_delims(
                    &mut visible,
                    &mut styles,
                    local_start..content_start,
                    content_end..local_end,
                    span_focused,
                );
            }
            InlineKind::Code => {
                for s in &mut styles[content_start..content_end] {
                    s.code = true;
                }
                mark_delims(
                    &mut visible,
                    &mut styles,
                    local_start..content_start,
                    content_end..local_end,
                    span_focused,
                );
            }
            InlineKind::Link { url } => {
                for s in &mut styles[content_start..content_end] {
                    s.link = true;
                }
                mark_delims(
                    &mut visible,
                    &mut styles,
                    local_start..content_start,
                    content_end..local_end,
                    span_focused,
                );
                let hit_local = if span_focused {
                    local_start..local_end
                } else {
                    content_start..content_end
                };
                raw_links.push((hit_local, span.range.clone(), url.clone()));
            }
            InlineKind::Image { .. } => {
                for s in &mut styles[local_start..local_end] {
                    s.syntax_marker = true;
                }
            }
            InlineKind::FootnoteRef { .. } => {
                for s in &mut styles[local_start..local_end] {
                    s.footnote_ref = true;
                }
            }
            InlineKind::InlineMath { latex } => {
                if span_focused {
                    for s in &mut styles[content_start..content_end] {
                        s.math_source = true;
                    }
                    mark_delims(
                        &mut visible,
                        &mut styles,
                        local_start..content_start,
                        content_end..local_end,
                        true,
                    );
                } else if let Some(slot_count) = inline_math_slots(latex) {
                    math_replacements.push((
                        local_start..local_end,
                        slot_count.max(1),
                        latex.clone(),
                    ));
                } else {
                    for s in &mut styles[content_start..content_end] {
                        s.math_source = true;
                    }
                    mark_delims(
                        &mut visible,
                        &mut styles,
                        local_start..content_start,
                        content_end..local_end,
                        false,
                    );
                }
            }
        }
    }

    math_replacements.sort_by_key(|(r, _, _)| r.start);

    // 3. Assemble display_text, runs, and bidirectional byte maps.
    let mut display_text = String::with_capacity(len);
    let mut display_to_buf = Vec::with_capacity(len + 1);
    let mut buf_to_display = vec![0usize; len + 1];
    let mut runs: Vec<StyleRun> = Vec::new();
    let mut inline_maths: Vec<InlineMathSlot> = Vec::new();

    let mut math_idx = 0;
    let mut b = 0;
    while b < len {
        // Check if a collapsed inline-math replacement starts here.
        if let Some((mrange, slots, latex)) = math_replacements.get(math_idx)
            && b == mrange.start
        {
            let disp_start = display_text.len();
            let nbsp = "\u{00A0}";
            let slot_str = nbsp.repeat(*slots);
            let slot_len = slot_str.len();

            for i in 0..slot_len {
                // Map first half of slot to start of `$...$`, second half to end, so clicking enters it.
                let mapped = if i < slot_len / 2 {
                    line_start_byte + mrange.start
                } else {
                    line_start_byte + mrange.end
                };
                display_to_buf.push(mapped);
            }
            display_text.push_str(&slot_str);
            let disp_end = display_text.len();

            push_style_run(&mut runs, disp_start..disp_end, InlineStyle::default());
            inline_maths.push(InlineMathSlot {
                display_range: disp_start..disp_end,
                buffer_range: (line_start_byte + mrange.start)..(line_start_byte + mrange.end),
                latex: latex.clone(),
            });

            buf_to_display[mrange.start..mrange.end].fill(disp_start);
            b = mrange.end;
            math_idx += 1;
            continue;
        }

        // Advance one UTF-8 char at a time so we never split multi-byte characters.
        let ch = line_text[b..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        let disp_pos = display_text.len();

        for i in 0..ch_len {
            buf_to_display[b + i] = disp_pos;
        }

        if visible[b] {
            let style = styles[b];
            display_text.push(ch);
            for _ in 0..ch_len {
                display_to_buf.push(line_start_byte + b);
            }
            push_style_run(&mut runs, disp_pos..(disp_pos + ch_len), style);
        }

        b += ch_len;
    }

    // Sentinel entries at the end of both arrays.
    buf_to_display[len] = display_text.len();
    display_to_buf.push(line_end_byte);

    // Map link ranges into display coordinates.
    let links = raw_links
        .into_iter()
        .filter_map(|(local_content, buf_range, url)| {
            let d_start = buf_to_display[local_content.start.min(len)];
            let d_end = buf_to_display[local_content.end.min(len)];
            if d_end > d_start {
                Some(LinkSlot {
                    display_range: d_start..d_end,
                    buffer_range: buf_range,
                    url,
                })
            } else {
                None
            }
        })
        .collect();

    ProjectedLine {
        buffer_range: line_start_byte..line_end_byte,
        display_text,
        runs,
        inline_maths,
        links,
        display_to_buf,
        buf_to_display,
    }
}

fn mark_delims(
    visible: &mut [bool],
    styles: &mut [InlineStyle],
    open: Range<usize>,
    close: Range<usize>,
    focused: bool,
) {
    for range in [open, close] {
        for i in range {
            if focused {
                styles[i].syntax_marker = true;
            } else {
                visible[i] = false;
            }
        }
    }
}

fn push_style_run(runs: &mut Vec<StyleRun>, range: Range<usize>, style: InlineStyle) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.style == style
        && last.range.end == range.start
    {
        last.range.end = range.end;
        return;
    }
    runs.push(StyleRun { range, style });
}
