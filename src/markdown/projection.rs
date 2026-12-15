use std::ops::Range;

use super::parser::{InlineKind, InlineSpan};
use super::table::split_cell_br_segments;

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

/// Describes one physical buffer line inside a multi-line prose block (`Paragraph`,
/// `ListItem`, or `BlockQuote`) passed to `project_prose_block`.
#[derive(Debug, Clone)]
pub struct ProseSourceLine<'a> {
    pub text: &'a str,
    pub start_byte: usize,
    /// Leading prefix bytes (`- `, `1. `, `- [ ] `, `> `) to hide when the cursor is outside.
    pub prefix_len: usize,
    /// True if this prefix should stay hidden even when the line is focused (unless cursor is in prefix).
    pub always_hide_prefix: bool,
}

/// Returns the byte length of a CommonMark hard line break marker at the end of `line`
/// (a single trailing `\` preceded by an even number of backslashes, or 2+ trailing ASCII spaces),
/// or `0` if the line ends in a normal soft break.
pub fn hard_break_marker_len(line: &str) -> usize {
    let bytes = line.as_bytes();
    if bytes.last() == Some(&b'\\') {
        let backslashes = bytes.iter().rev().take_while(|&&b| b == b'\\').count();
        if backslashes % 2 == 1 {
            return 1;
        }
    }
    let trailing_spaces = bytes.iter().rev().take_while(|&&b| b == b' ').count();
    if trailing_spaces >= 2 {
        return trailing_spaces;
    }
    0
}

#[derive(Debug, Clone)]
struct SoftBreakSpan {
    sep_start: usize,
    nl_local: usize,
    sep_end: usize,
}

/// Projects a multi-line prose block (`Paragraph`, `ListItem`, or `BlockQuote`) into one or more
/// reflowed `ProjectedLine` segments:
/// - Soft line breaks (`\n` plus optional continuation indentation or `> ` prefix) collapse into a
///   single space so the paragraph reflows continuously to the editor measure.
/// - CommonMark hard line breaks (`\\\n` or `  \n`) split the block into separate visual segments
///   (hiding the trailing `\` or spaces when unfocused and revealing them when touched by the cursor).
/// - Inline formatting spans that cross soft breaks remain styled and contextually revealable.
pub fn project_prose_block<F>(
    lines: &[ProseSourceLine<'_>],
    inlines: &[&InlineSpan],
    active_selection: Range<usize>,
    mut inline_math_slots: F,
) -> Vec<ProjectedLine>
where
    F: FnMut(&str) -> Option<usize>,
{
    if lines.is_empty() {
        return Vec::new();
    }

    // Partition physical lines into hard-break-delimited segments.
    let mut segments: Vec<(Range<usize>, usize)> = Vec::new();
    let mut seg_start = 0;
    for (i, line) in lines.iter().enumerate() {
        let is_last = i + 1 == lines.len();
        let hb_len = if is_last {
            0
        } else {
            hard_break_marker_len(line.text)
        };
        if is_last || hb_len > 0 {
            segments.push((seg_start..(i + 1), hb_len));
            seg_start = i + 1;
        }
    }

    let mut out = Vec::with_capacity(segments.len());
    for (seg_range, trailing_hb_len) in segments {
        let seg_lines = &lines[seg_range];
        if seg_lines.len() == 1 && trailing_hb_len == 0 {
            let line = &seg_lines[0];
            out.push(project_line(
                line.text,
                line.start_byte,
                line.prefix_len,
                !line.always_hide_prefix && line.prefix_len > 0,
                line.always_hide_prefix,
                inlines,
                active_selection.clone(),
                &mut inline_math_slots,
            ));
            continue;
        }
        out.push(project_prose_segment(
            seg_lines,
            trailing_hb_len,
            inlines,
            active_selection.clone(),
            &mut inline_math_slots,
        ));
    }
    out
}

/// Projects a single GFM table cell's raw text into one or more stacked `ProjectedLine`s split
/// on `<br>` / `<br/>` / `<br />` tags (hiding the `<br>` tag when unfocused and revealing it in
/// `syntax_marker` style when touched by the cursor). All inline formatting (`**bold**`, `*italic*`,
/// `` `code` ``, `[links](url)`, `$inline math$`) is projected normally inside each cell.
pub fn project_table_cell<F>(
    cell_text: &str,
    cell_start_byte: usize,
    inlines: &[&InlineSpan],
    active_selection: Range<usize>,
    mut inline_math_slots: F,
) -> Vec<ProjectedLine>
where
    F: FnMut(&str) -> Option<usize>,
{
    let raw_segments = split_cell_br_segments(cell_text);
    let mut out = Vec::with_capacity(raw_segments.len());

    for (seg_local, br_len) in raw_segments {
        let seg_text = &cell_text[seg_local.clone()];
        let seg_start_byte = cell_start_byte + seg_local.start;
        if br_len == 0 {
            out.push(project_line(
                seg_text,
                seg_start_byte,
                0,
                false,
                false,
                inlines,
                active_selection.clone(),
                &mut inline_math_slots,
            ));
        } else {
            let src = [ProseSourceLine {
                text: seg_text,
                start_byte: seg_start_byte,
                prefix_len: 0,
                always_hide_prefix: false,
            }];
            out.push(project_prose_segment(
                &src,
                br_len,
                inlines,
                active_selection.clone(),
                &mut inline_math_slots,
            ));
        }
    }

    out
}

fn project_prose_segment<F>(
    seg_lines: &[ProseSourceLine<'_>],
    trailing_hb_len: usize,
    inlines: &[&InlineSpan],
    active_selection: Range<usize>,
    inline_math_slots: &mut F,
) -> ProjectedLine
where
    F: FnMut(&str) -> Option<usize>,
{
    let seg_start_byte = seg_lines[0].start_byte;
    let total_len: usize = seg_lines.iter().map(|l| l.text.len()).sum::<usize>()
        + seg_lines.len().saturating_sub(1);
    let mut seg_text = String::with_capacity(total_len);
    let mut line_local_starts = Vec::with_capacity(seg_lines.len());
    for (idx, line) in seg_lines.iter().enumerate() {
        if idx > 0 {
            seg_text.push('\n');
        }
        line_local_starts.push(seg_text.len());
        seg_text.push_str(line.text);
    }

    let len = seg_text.len();
    let seg_end_byte = seg_start_byte + len;
    let mut visible = vec![true; len];
    let mut styles = vec![InlineStyle::default(); len];

    // 1. Handle first line block prefix (`- `, `1. `, `- [ ] `, `> `).
    let first = &seg_lines[0];
    let clamped_prefix = first.prefix_len.min(first.text.len());
    if clamped_prefix > 0 {
        let prefix_buf_range = seg_start_byte..(seg_start_byte + clamped_prefix);
        let cursor_in_prefix = active_selection.start <= prefix_buf_range.end
            && active_selection.end >= prefix_buf_range.start;
        let seg_focused =
            active_selection.start <= seg_end_byte && active_selection.end >= seg_start_byte;
        let hide_prefix = if first.always_hide_prefix {
            !cursor_in_prefix
        } else {
            !seg_focused
        };
        for i in 0..clamped_prefix {
            if hide_prefix {
                visible[i] = false;
            } else {
                styles[i].syntax_marker = true;
            }
        }
    }

    // 2. Collect soft-break separator ranges between consecutive lines in this segment.
    let mut soft_breaks: Vec<SoftBreakSpan> = Vec::with_capacity(seg_lines.len().saturating_sub(1));
    let seg_bytes = seg_text.as_bytes();
    for k in 0..seg_lines.len().saturating_sub(1) {
        let nl_local = line_local_starts[k] + seg_lines[k].text.len();
        let line_k_min = if k == 0 {
            clamped_prefix
        } else {
            line_local_starts[k]
        };

        // Absorb a single trailing space/tab before `\n` so we don't emit double spaces.
        let mut sep_start = nl_local;
        if sep_start > line_k_min
            && matches!(seg_bytes[sep_start - 1], b' ' | b'\t')
        {
            sep_start -= 1;
        }

        let next_start = nl_local + 1;
        let next_line = &seg_lines[k + 1];
        let next_prefix = next_line.prefix_len.min(next_line.text.len());
        let next_prefix_buf_start = seg_start_byte + next_start;
        let next_prefix_buf_end = next_prefix_buf_start + next_prefix;
        let cursor_in_next_prefix = next_prefix > 0
            && active_selection.start <= next_prefix_buf_end
            && active_selection.end >= next_prefix_buf_start;

        let sep_end = if cursor_in_next_prefix {
            // Cursor is actively editing this continuation line's `> ` prefix: reveal it.
            for s in &mut styles[next_start..(next_start + next_prefix)] {
                s.syntax_marker = true;
            }
            next_start
        } else {
            let mut end = next_start + next_prefix;
            let next_line_end = next_start + next_line.text.len();
            while end < next_line_end && matches!(seg_bytes[end], b' ' | b'\t') {
                end += 1;
            }
            end
        };

        soft_breaks.push(SoftBreakSpan {
            sep_start,
            nl_local,
            sep_end,
        });
    }

    // 3. Handle trailing CommonMark hard-break marker (`\` or 2+ trailing spaces).
    let clamped_hb = trailing_hb_len.min(len);
    if clamped_hb > 0 {
        let hb_local_start = len - clamped_hb;
        let hb_buf_start = seg_start_byte + hb_local_start;
        let hb_focused =
            active_selection.start <= seg_end_byte && active_selection.end >= hb_buf_start;
        for i in hb_local_start..len {
            if hb_focused {
                styles[i].syntax_marker = true;
            } else {
                visible[i] = false;
            }
        }
    }

    // 4. Apply inline spans overlapping this segment.
    let mut math_replacements: Vec<(Range<usize>, usize, String)> = Vec::new();
    let mut raw_links: Vec<(Range<usize>, Range<usize>, String)> = Vec::new();

    for span in inlines {
        if span.range.end <= seg_start_byte || span.range.start >= seg_end_byte {
            continue;
        }
        let local_start = span.range.start.saturating_sub(seg_start_byte).min(len);
        let local_end = span.range.end.saturating_sub(seg_start_byte).min(len);
        let content_start = span
            .content_range
            .start
            .saturating_sub(seg_start_byte)
            .min(len);
        let content_end = span
            .content_range
            .end
            .saturating_sub(seg_start_byte)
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

    // 5. Assemble display_text, runs, and bidirectional byte maps.
    let mut display_text = String::with_capacity(len);
    let mut display_to_buf = Vec::with_capacity(len + 1);
    let mut buf_to_display = vec![0usize; len + 1];
    let mut runs: Vec<StyleRun> = Vec::new();
    let mut inline_maths: Vec<InlineMathSlot> = Vec::new();

    let mut math_idx = 0;
    let mut soft_idx = 0;
    let mut b = 0;
    while b < len {
        while math_idx < math_replacements.len() && math_replacements[math_idx].0.end <= b {
            math_idx += 1;
        }
        while soft_idx < soft_breaks.len() && soft_breaks[soft_idx].sep_end <= b {
            soft_idx += 1;
        }

        if let Some((mrange, slots, latex)) = math_replacements.get(math_idx)
            && b == mrange.start
        {
            let disp_start = display_text.len();
            let nbsp = "\u{00A0}";
            let slot_str = nbsp.repeat(*slots);
            let slot_len = slot_str.len();

            for i in 0..slot_len {
                let mapped = if i < slot_len / 2 {
                    seg_start_byte + mrange.start
                } else {
                    seg_start_byte + mrange.end
                };
                display_to_buf.push(mapped);
            }
            display_text.push_str(&slot_str);
            let disp_end = display_text.len();

            push_style_run(&mut runs, disp_start..disp_end, InlineStyle::default());
            inline_maths.push(InlineMathSlot {
                display_range: disp_start..disp_end,
                buffer_range: (seg_start_byte + mrange.start)..(seg_start_byte + mrange.end),
                latex: latex.clone(),
            });

            buf_to_display[mrange.start..mrange.end].fill(disp_start);
            b = mrange.end;
            math_idx += 1;
            continue;
        }

        if let Some(sb) = soft_breaks.get(soft_idx)
            && b >= sb.sep_start
            && b < sb.sep_end
        {
            let disp_space = display_text.len();
            let style = styles[sb.nl_local];
            display_text.push(' ');
            display_to_buf.push(seg_start_byte + sb.nl_local);
            push_style_run(&mut runs, disp_space..(disp_space + 1), style);

            let pre_end = (sb.nl_local + 1).min(sb.sep_end);
            buf_to_display[b..pre_end].fill(disp_space);
            if pre_end < sb.sep_end {
                buf_to_display[pre_end..sb.sep_end].fill(disp_space + 1);
            }
            b = sb.sep_end;
            soft_idx += 1;
            continue;
        }

        let ch = seg_text[b..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        let disp_pos = display_text.len();

        for i in 0..ch_len {
            buf_to_display[b + i] = disp_pos;
        }

        if visible[b] {
            let style = styles[b];
            display_text.push(ch);
            for _ in 0..ch_len {
                display_to_buf.push(seg_start_byte + b);
            }
            push_style_run(&mut runs, disp_pos..(disp_pos + ch_len), style);
        }

        b += ch_len;
    }

    buf_to_display[len] = display_text.len();
    display_to_buf.push(seg_end_byte);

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
        buffer_range: seg_start_byte..seg_end_byte,
        display_text,
        runs,
        inline_maths,
        links,
        display_to_buf,
        buf_to_display,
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
