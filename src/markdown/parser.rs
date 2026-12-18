use std::ops::Range;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::editor::DocumentBuffer;

use super::frontmatter::{FrontMatter, FrontMatterEntry, parse_front_matter};
use super::links::{
    SlugDeduplicator, extract_heading_title_and_custom_id, find_heading_for_fragment, gfm_slug,
    heading_plain_text,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlignment {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCell {
    pub text: String,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
    pub is_header: bool,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineKind {
    Bold,
    Italic,
    Strikethrough,
    Code,
    Link { url: String },
    Image { alt: String, url: String },
    InlineMath { latex: String },
    FootnoteRef { label: String },
}

/// An inline formatting or math span with exact UTF-8 byte ranges in the buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub kind: InlineKind,
    /// Full byte range including delimiters (e.g. `**bold**`).
    pub range: Range<usize>,
    /// Inner visible content byte range (e.g. `bold`), if applicable.
    pub content_range: Range<usize>,
}

/// Entry for the optional document outline / table-of-contents sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    /// Unique GitHub/GFM-compatible heading anchor slug (e.g. `"getting-started"`, `"notes-1"`).
    pub slug: String,
    /// Optional explicit `{#custom-id}` heading attribute.
    pub custom_id: Option<String>,
    pub byte_offset: usize,
    pub line_idx: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisualBlockKind {
    FrontMatter {
        entries: Vec<FrontMatterEntry>,
    },
    BlankLine,
    Heading {
        level: u8,
        prefix_len: usize,
    },
    Paragraph,
    BlockQuote {
        depth: usize,
        prefix_len: usize,
    },
    ListItem {
        ordered: bool,
        number: Option<u64>,
        depth: usize,
        prefix_len: usize,
        task: Option<bool>,
        /// Byte offset of `[` inside `[ ]` / `[x]` for click-to-toggle.
        checkbox_byte: Option<usize>,
    },
    /// Indented continuation paragraph belonging to an enclosing `ListItem`
    /// (e.g. text appearing after a `$$...$$` display math block or blank line inside a bullet).
    ListContinuation {
        depth: usize,
        prefix_len: usize,
    },
    CodeBlock {
        lang: Option<String>,
        /// Line indices of the code body (excluding opening/closing fences).
        content_lines: Range<usize>,
    },
    Mermaid {
        source: String,
        content_lines: Range<usize>,
    },
    DisplayMath {
        latex: String,
    },
    Table {
        alignments: Vec<TableAlignment>,
        rows: Vec<TableRow>,
    },
    ThematicBreak,
    TableOfContents,
    FootnoteDef {
        label: String,
        prefix_len: usize,
    },
    ImageBlock {
        alt: String,
        url: String,
    },
}

/// A top-level visual block covering a contiguous range of lines and bytes.
/// Together, `ParsedDocument::blocks` partition `0..buffer.line_count()` with zero gaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualBlock {
    pub kind: VisualBlockKind,
    /// Inclusive-exclusive 0-based line indices covered by this block.
    pub line_range: Range<usize>,
    /// Byte range from start of first line to end of last line's content (excluding final `\n`).
    pub byte_range: Range<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedDocument {
    pub blocks: Vec<VisualBlock>,
    pub inlines: Vec<InlineSpan>,
    pub outline: Vec<OutlineItem>,
    /// Optional parsed YAML front-matter block at the top of the document.
    pub front_matter: Option<FrontMatter>,
    /// Maximum byte length of any span in `inlines`, used to bound binary-search lookback.
    max_inline_len: usize,
}

impl ParsedDocument {
    /// Returns inline spans that overlap `byte_range` in O(log N + k) time using binary search.
    pub fn inlines_in(&self, byte_range: Range<usize>) -> Vec<&InlineSpan> {
        if self.inlines.is_empty() || byte_range.is_empty() {
            return Vec::new();
        }
        let min_start = byte_range.start.saturating_sub(self.max_inline_len);
        let lo = self.inlines.partition_point(|s| s.range.start < min_start);
        let hi = self
            .inlines
            .partition_point(|s| s.range.start < byte_range.end);
        self.inlines[lo..hi]
            .iter()
            .filter(|span| span.range.end > byte_range.start)
            .collect()
    }
    /// Finds the heading matching a `#fragment` anchor (supports `{#custom-id}` and GFM slugs).
    pub fn find_heading_by_fragment(&self, fragment: &str) -> Option<&OutlineItem> {
        find_heading_for_fragment(&self.outline, fragment)
    }
}

/// Parses a `DocumentBuffer` using `pulldown-cmark` (full CommonMark + GFM + Math + Footnotes)
/// and partitions every logical line into `VisualBlock`s with exact byte offsets.
pub fn parse_markdown(buffer: &DocumentBuffer) -> ParsedDocument {
    let source = buffer.text();
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;

    let mut inlines = Vec::new();
    let mut tables: Vec<(Range<usize>, Vec<TableAlignment>, Vec<TableRow>)> = Vec::new();
    let mut cmark_code_blocks: Vec<(Range<usize>, Option<String>)> = Vec::new();
    let mut cmark_display_maths: Vec<(Range<usize>, String)> = Vec::new();

    // Stacks for tracking nested pulldown-cmark tags.
    let mut tag_stack: Vec<(Tag<'_>, usize)> = Vec::new();
    let mut active_table: Option<(usize, Vec<TableAlignment>, Vec<TableRow>, bool)> = None;
    let mut active_row: Vec<TableCell> = Vec::new();
    let mut active_cell_start: Option<usize> = None;
    let mut active_cell_text = String::new();

    for (event, range) in Parser::new_ext(&source, options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                match &tag {
                    Tag::Table(aligns) => {
                        let mapped = aligns
                            .iter()
                            .map(|a| match a {
                                Alignment::None => TableAlignment::None,
                                Alignment::Left => TableAlignment::Left,
                                Alignment::Center => TableAlignment::Center,
                                Alignment::Right => TableAlignment::Right,
                            })
                            .collect();
                        active_table = Some((range.start, mapped, Vec::new(), false));
                    }
                    Tag::TableHead => {
                        if let Some(tbl) = active_table.as_mut() {
                            tbl.3 = true;
                        }
                        active_row.clear();
                    }
                    Tag::TableRow => {
                        if let Some(tbl) = active_table.as_mut() {
                            tbl.3 = false;
                        }
                        active_row.clear();
                    }
                    Tag::TableCell => {
                        active_cell_start = Some(range.start);
                        active_cell_text.clear();
                    }
                    Tag::CodeBlock(CodeBlockKind::Fenced(lang)) => {
                        let lang_str = lang.trim();
                        let lang_opt = if lang_str.is_empty() {
                            None
                        } else {
                            Some(lang_str.split_whitespace().next().unwrap_or("").to_string())
                        };
                        cmark_code_blocks.push((range.clone(), lang_opt));
                    }
                    _ => {}
                }
                tag_stack.push((tag, range.start));
            }
            Event::End(tag_end) => {
                let popped = tag_stack.pop();
                match tag_end {
                    TagEnd::TableCell => {
                        if let Some(start) = active_cell_start.take() {
                            active_row.push(TableCell {
                                text: active_cell_text.trim().to_string(),
                                range: start..range.end,
                            });
                        }
                    }
                    TagEnd::TableHead => {
                        if let Some(tbl) = active_table.as_mut()
                            && !active_row.is_empty()
                        {
                            tbl.2.push(TableRow {
                                is_header: true,
                                cells: std::mem::take(&mut active_row),
                            });
                        }
                    }
                    TagEnd::TableRow => {
                        if let Some(tbl) = active_table.as_mut()
                            && !active_row.is_empty()
                        {
                            tbl.2.push(TableRow {
                                is_header: false,
                                cells: std::mem::take(&mut active_row),
                            });
                        }
                    }
                    TagEnd::Table => {
                        if let Some((start, aligns, rows, _)) = active_table.take() {
                            tables.push((start..range.end, aligns, rows));
                        }
                    }
                    TagEnd::Strong => {
                        if let Some((_, start)) = popped {
                            let full = start..range.end;
                            let content = trim_delim(&source, full.clone(), 2);
                            inlines.push(InlineSpan {
                                kind: InlineKind::Bold,
                                range: full,
                                content_range: content,
                            });
                        }
                    }
                    TagEnd::Emphasis => {
                        if let Some((_, start)) = popped {
                            let full = start..range.end;
                            let content = trim_delim(&source, full.clone(), 1);
                            inlines.push(InlineSpan {
                                kind: InlineKind::Italic,
                                range: full,
                                content_range: content,
                            });
                        }
                    }
                    TagEnd::Strikethrough => {
                        if let Some((_, start)) = popped {
                            let full = start..range.end;
                            let slice = &source[full.clone()];
                            let delim_len = if slice.starts_with("~~") && slice.ends_with("~~") {
                                2
                            } else {
                                1
                            };
                            let content = trim_delim(&source, full.clone(), delim_len);
                            inlines.push(InlineSpan {
                                kind: InlineKind::Strikethrough,
                                range: full,
                                content_range: content,
                            });
                        }
                    }
                    TagEnd::Link => {
                        if let Some((Tag::Link { dest_url, .. }, start)) = popped {
                            let full = start..range.end;
                            let content = find_link_label_range(&source, full.clone());
                            inlines.push(InlineSpan {
                                kind: InlineKind::Link {
                                    url: dest_url.to_string(),
                                },
                                range: full,
                                content_range: content,
                            });
                        }
                    }
                    TagEnd::Image => {
                        if let Some((Tag::Image { dest_url, .. }, start)) = popped {
                            let full = start..range.end;
                            let content = find_image_alt_range(&source, full.clone());
                            let alt = source[content.clone()].to_string();
                            inlines.push(InlineSpan {
                                kind: InlineKind::Image {
                                    alt,
                                    url: dest_url.to_string(),
                                },
                                range: full,
                                content_range: content,
                            });
                        }
                    }
                    _ => {}
                }
            }
            Event::Code(text) => {
                if active_cell_start.is_some() {
                    active_cell_text.push('`');
                    active_cell_text.push_str(&text);
                    active_cell_text.push('`');
                }
                let slice = &source[range.clone()];
                let ticks = slice.bytes().take_while(|&b| b == b'`').count();
                let content = trim_delim(&source, range.clone(), ticks);
                inlines.push(InlineSpan {
                    kind: InlineKind::Code,
                    range,
                    content_range: content,
                });
            }
            Event::InlineMath(latex) => {
                if active_cell_start.is_some() {
                    active_cell_text.push('$');
                    active_cell_text.push_str(&latex);
                    active_cell_text.push('$');
                }
                let content = trim_delim(&source, range.clone(), 1);
                inlines.push(InlineSpan {
                    kind: InlineKind::InlineMath {
                        latex: latex.to_string(),
                    },
                    range,
                    content_range: content,
                });
            }
            Event::DisplayMath(latex) => {
                cmark_display_maths.push((range, latex.to_string()));
            }
            Event::FootnoteReference(label) => {
                if active_cell_start.is_some() {
                    active_cell_text.push_str("[^");
                    active_cell_text.push_str(&label);
                    active_cell_text.push(']');
                }
                inlines.push(InlineSpan {
                    kind: InlineKind::FootnoteRef {
                        label: label.to_string(),
                    },
                    range: range.clone(),
                    content_range: range,
                });
            }
            Event::Text(text) if active_cell_start.is_some() => {
                active_cell_text.push_str(&text);
            }
            _ => {}
        }
    }

    // Sort inlines by start offset (outer spans before inner spans).
    inlines.sort_by(|a, b| {
        a.range
            .start
            .cmp(&b.range.start)
            .then_with(|| b.range.end.cmp(&a.range.end))
    });

    // Build line-indexed multi-line special blocks so our line walker partitions 100% of lines.
    let line_count = buffer.line_count();
    let mut blocks = Vec::new();
    let mut outline = Vec::new();
    let mut slug_dedup = SlugDeduplicator::default();

    // Map table start line -> (end_line_excl, alignments, rows)
    let mut table_by_start_line: std::collections::HashMap<
        usize,
        (usize, Vec<TableAlignment>, Vec<TableRow>),
    > = std::collections::HashMap::new();
    for (byte_range, aligns, rows) in tables {
        let start_line = buffer.byte_to_line(byte_range.start);
        let end_byte_incl = byte_range.end.saturating_sub(1).max(byte_range.start);
        let end_line_excl = (buffer.byte_to_line(end_byte_incl) + 1).min(line_count);
        table_by_start_line.insert(start_line, (end_line_excl, aligns, rows));
    }

    // Map fenced code block start line -> (end_line_excl, lang)
    let mut code_by_start_line: std::collections::HashMap<usize, (usize, Option<String>)> =
        std::collections::HashMap::new();
    for (byte_range, lang) in cmark_code_blocks {
        let start_line = buffer.byte_to_line(byte_range.start);
        let end_byte_incl = byte_range.end.saturating_sub(1).max(byte_range.start);
        let end_line_excl = (buffer.byte_to_line(end_byte_incl) + 1).min(line_count);
        code_by_start_line.insert(start_line, (end_line_excl, lang));
    }

    // Map display math start line -> (end_line_excl, latex)
    let mut math_by_start_line: std::collections::HashMap<usize, (usize, String)> =
        std::collections::HashMap::new();
    for (byte_range, latex) in cmark_display_maths {
        let start_line = buffer.byte_to_line(byte_range.start);
        let end_byte_incl = byte_range.end.saturating_sub(1).max(byte_range.start);
        let end_line_excl = (buffer.byte_to_line(end_byte_incl) + 1).min(line_count);
        math_by_start_line.insert(start_line, (end_line_excl, latex));
    }

    // Track active enclosing list items as `(min_continuation_indent_cols, depth)` so indented
    // paragraphs following display math, code blocks, or blank lines stay aligned with their bullet.
    let mut list_stack: Vec<(usize, usize)> = Vec::new();

    // Parse optional leading YAML front-matter (`--- ... ---`) at line 0.
    let front_matter = parse_front_matter(&source);
    let mut line_idx = 0;
    if let Some(ref fm) = front_matter {
        let fm_end = fm.line_range.end.min(line_count);
        if fm_end > 0 {
            let start_byte = buffer.line_content_range(0).start;
            let end_byte = buffer.line_content_range(fm_end - 1).end;
            blocks.push(VisualBlock {
                kind: VisualBlockKind::FrontMatter {
                    entries: fm.entries.clone(),
                },
                line_range: 0..fm_end,
                byte_range: start_byte..end_byte,
            });
            line_idx = fm_end;
        }
    }

    while line_idx < line_count {
        // 1. Fenced code block
        if let Some((end_line, lang)) = code_by_start_line.get(&line_idx) {
            let (_, first_indent_cols) = leading_indent(&buffer.line_text(line_idx));
            list_stack.retain(|&(min_cont, _)| first_indent_cols >= min_cont);
            let end_line = (*end_line).max(line_idx + 1).min(line_count);
            let start_byte = buffer.line_content_range(line_idx).start;
            let end_byte = buffer.line_content_range(end_line - 1).end;
            let last_line_text = buffer.line_text(end_line - 1);
            let last_trimmed = last_line_text.trim();
            let has_closing_fence = end_line > line_idx + 1
                && (last_trimmed.starts_with("```") || last_trimmed.starts_with("~~~"));
            let content_end = if has_closing_fence {
                end_line - 1
            } else {
                end_line
            };
            let content_start = (line_idx + 1).min(content_end);
            let is_mermaid = lang
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"));
            let kind = if is_mermaid {
                let body: Vec<String> = (content_start..content_end)
                    .map(|li| buffer.line_text(li))
                    .collect();
                VisualBlockKind::Mermaid {
                    source: body.join("\n"),
                    content_lines: content_start..content_end,
                }
            } else {
                VisualBlockKind::CodeBlock {
                    lang: lang.clone(),
                    content_lines: content_start..content_end,
                }
            };
            blocks.push(VisualBlock {
                kind,
                line_range: line_idx..end_line,
                byte_range: start_byte..end_byte,
            });
            line_idx = end_line;
            continue;
        }

        // 2. Display math block (either from pulldown-cmark or explicit `$$` block lines)
        if let Some((end_line, latex)) = math_by_start_line.get(&line_idx) {
            let (_, first_indent_cols) = leading_indent(&buffer.line_text(line_idx));
            list_stack.retain(|&(min_cont, _)| first_indent_cols >= min_cont);
            let end_line = (*end_line).max(line_idx + 1).min(line_count);
            let start_byte = buffer.line_content_range(line_idx).start;
            let end_byte = buffer.line_content_range(end_line - 1).end;
            blocks.push(VisualBlock {
                kind: VisualBlockKind::DisplayMath {
                    latex: latex.trim().to_string(),
                },
                line_range: line_idx..end_line,
                byte_range: start_byte..end_byte,
            });
            line_idx = end_line;
            continue;
        }

        let line_range_bytes = buffer.line_content_range(line_idx);
        let line_text = buffer.slice(line_range_bytes.clone());
        let trimmed = line_text.trim();

        // Fallback scanner for single-line and multi-line `$$` blocks in case pulldown-cmark
        // splits them (e.g. blank lines or leading `- `/`+ `/`> ` inside an `aligned` block)
        // or the user is actively typing a block without a blank line before it.
        if trimmed.starts_with("$$")
            && trimmed.ends_with("$$")
            && trimmed.len() > 4
            && !trimmed[2..trimmed.len() - 2].contains("$$")
        {
            let (_, first_indent_cols) = leading_indent(&line_text);
            list_stack.retain(|&(min_cont, _)| first_indent_cols >= min_cont);
            let inner = trimmed[2..trimmed.len() - 2].trim().to_string();
            blocks.push(VisualBlock {
                kind: VisualBlockKind::DisplayMath { latex: inner },
                line_range: line_idx..line_idx + 1,
                byte_range: line_range_bytes,
            });
            line_idx += 1;
            continue;
        } else if trimmed.starts_with("$$") && !trimmed[2..].contains("$$") {
            let mut end_line = line_idx + 1;
            let mut found_close = false;
            let mut math_lines = Vec::new();
            let first_rest = trimmed[2..].trim();
            if !first_rest.is_empty() {
                math_lines.push(first_rest.to_string());
            }
            while end_line < line_count {
                let candidate = buffer.line_text(end_line);
                let cand_trimmed = candidate.trim();
                if cand_trimmed == "$$" {
                    found_close = true;
                    end_line += 1;
                    break;
                }
                if cand_trimmed.ends_with("$$")
                    && !cand_trimmed[..cand_trimmed.len() - 2].contains("$$")
                {
                    let before_close = cand_trimmed[..cand_trimmed.len() - 2].trim_end();
                    if !before_close.is_empty() {
                        math_lines.push(before_close.to_string());
                    }
                    found_close = true;
                    end_line += 1;
                    break;
                }
                math_lines.push(candidate);
                end_line += 1;
            }
            if found_close {
                let (_, first_indent_cols) = leading_indent(&line_text);
                list_stack.retain(|&(min_cont, _)| first_indent_cols >= min_cont);
                let start_byte = line_range_bytes.start;
                let end_byte = buffer.line_content_range(end_line - 1).end;
                blocks.push(VisualBlock {
                    kind: VisualBlockKind::DisplayMath {
                        latex: math_lines.join("\n").trim().to_string(),
                    },
                    line_range: line_idx..end_line,
                    byte_range: start_byte..end_byte,
                });
                line_idx = end_line;
                continue;
            }
        }

        // 3. GFM Table
        if let Some((end_line, aligns, rows)) = table_by_start_line.get(&line_idx) {
            let (_, first_indent_cols) = leading_indent(&line_text);
            list_stack.retain(|&(min_cont, _)| first_indent_cols >= min_cont);
            let end_line = (*end_line).max(line_idx + 1).min(line_count);
            let start_byte = line_range_bytes.start;
            let end_byte = buffer.line_content_range(end_line - 1).end;
            blocks.push(VisualBlock {
                kind: VisualBlockKind::Table {
                    alignments: aligns.clone(),
                    rows: rows.clone(),
                },
                line_range: line_idx..end_line,
                byte_range: start_byte..end_byte,
            });
            line_idx = end_line;
            continue;
        }

        // 4. Single-line and reflowable multi-line prose block classification
        let mut kind = classify_single_line(&line_text, line_range_bytes.start);
        match &mut kind {
            VisualBlockKind::BlankLine => {
                // Blank lines can separate paragraphs/math inside an active list item.
            }
            VisualBlockKind::ListItem { depth, .. } => {
                let (_, indent_cols) = leading_indent(&line_text);
                while list_stack
                    .last()
                    .is_some_and(|&(min_cont, _)| min_cont > indent_cols)
                {
                    list_stack.pop();
                }
                *depth = list_stack.len();
                list_stack.push((indent_cols + 2, *depth));
            }
            VisualBlockKind::Paragraph => {
                let (indent_bytes, indent_cols) = leading_indent(&line_text);
                list_stack.retain(|&(min_cont, _)| indent_cols >= min_cont);
                if let Some(&(_, cont_depth)) = list_stack.last() {
                    kind = VisualBlockKind::ListContinuation {
                        depth: cont_depth,
                        prefix_len: indent_bytes,
                    };
                }
            }
            VisualBlockKind::Heading { level, prefix_len } => {
                list_stack.clear();
                let (title, custom_id) =
                    extract_heading_title_and_custom_id(&line_text[*prefix_len..]);
                let plain = heading_plain_text(&title);
                let base_slug = gfm_slug(&plain);
                let slug = slug_dedup.next_slug(&base_slug);
                outline.push(OutlineItem {
                    level: *level,
                    title,
                    slug,
                    custom_id,
                    byte_offset: line_range_bytes.start,
                    line_idx,
                });
            }
            _ => {
                let (_, indent_cols) = leading_indent(&line_text);
                list_stack.retain(|&(min_cont, _)| indent_cols >= min_cont);
            }
        }

        let starts_special_block = |li: usize| -> bool {
            if code_by_start_line.contains_key(&li)
                || math_by_start_line.contains_key(&li)
                || table_by_start_line.contains_key(&li)
            {
                return true;
            }
            let r = buffer.line_content_range(li);
            let t = buffer.slice(r);
            let tr = t.trim();
            tr.starts_with("$$")
                && (!tr[2..].contains("$$")
                    || (tr.ends_with("$$")
                        && tr.len() > 4
                        && !tr[2..tr.len() - 2].contains("$$")))
        };

        let mut end_line = line_idx + 1;
        match &kind {
            VisualBlockKind::Paragraph
            | VisualBlockKind::ListItem { .. }
            | VisualBlockKind::ListContinuation { .. } => {
                while end_line < line_count && !starts_special_block(end_line) {
                    let next_range = buffer.line_content_range(end_line);
                    let next_text = buffer.slice(next_range.clone());
                    if matches!(
                        classify_single_line(&next_text, next_range.start),
                        VisualBlockKind::Paragraph
                    ) {
                        end_line += 1;
                    } else {
                        break;
                    }
                }
            }
            VisualBlockKind::BlockQuote { depth, prefix_len } => {
                let first_has_text = !line_text[*prefix_len..].trim().is_empty();
                if first_has_text {
                    while end_line < line_count && !starts_special_block(end_line) {
                        let next_range = buffer.line_content_range(end_line);
                        let next_text = buffer.slice(next_range.clone());
                        match classify_single_line(&next_text, next_range.start) {
                            VisualBlockKind::BlockQuote {
                                depth: next_depth,
                                prefix_len: next_prefix,
                            } if next_depth == *depth
                                && !next_text[next_prefix..].trim().is_empty()
                                && matches!(
                                    classify_single_line(&next_text[next_prefix..], 0),
                                    VisualBlockKind::Paragraph
                                ) =>
                            {
                                end_line += 1;
                            }
                            VisualBlockKind::Paragraph => {
                                // CommonMark lazy continuation line inside a blockquote.
                                end_line += 1;
                            }
                            _ => break,
                        }
                    }
                }
            }
            _ => {}
        }

        let end_byte = buffer.line_content_range(end_line - 1).end;
        blocks.push(VisualBlock {
            kind,
            line_range: line_idx..end_line,
            byte_range: line_range_bytes.start..end_byte,
        });
        line_idx = end_line;
    }

    let max_inline_len = inlines
        .iter()
        .map(|s| s.range.len())
        .max()
        .unwrap_or(0);

    ParsedDocument {
        blocks,
        inlines,
        outline,
        front_matter,
        max_inline_len,
    }
}

/// Returns the byte length of a leading blockquote marker (`> `, `> > `, etc.), or `0` if none.
pub fn blockquote_prefix_len(line: &str) -> usize {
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
        idx
    } else {
        0
    }
}

fn classify_single_line(line: &str, line_start_byte: usize) -> VisualBlockKind {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return VisualBlockKind::BlankLine;
    }

    // Thematic break: `---`, `***`, `___` (3 or more identical chars with optional spaces).
    if is_thematic_break(trimmed) {
        return VisualBlockKind::ThematicBreak;
    }

    // In-document Table of Contents marker: `[TOC]` or `[[_TOC_]]`.
    if trimmed.eq_ignore_ascii_case("[toc]") || trimmed.eq_ignore_ascii_case("[[_toc_]]") {
        return VisualBlockKind::TableOfContents;
    }

    // ATX Heading: `# ` .. `###### `
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &line[hashes..];
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            let prefix_len = if rest.is_empty() { hashes } else { hashes + 1 };
            return VisualBlockKind::Heading {
                level: hashes as u8,
                prefix_len,
            };
        }
    }

    // Blockquote: `> ` (possibly nested `> > `)
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    if leading_spaces <= 3 && line[leading_spaces..].starts_with('>') {
        let mut idx = leading_spaces;
        let mut depth = 0;
        let bytes = line.as_bytes();
        while idx < bytes.len() && bytes[idx] == b'>' {
            depth += 1;
            idx += 1;
            if idx < bytes.len() && bytes[idx] == b' ' {
                idx += 1;
            }
        }
        return VisualBlockKind::BlockQuote {
            depth,
            prefix_len: idx,
        };
    }

    // Footnote definition: `[^label]: ...`
    if let Some(after_open) = line.strip_prefix("[^")
        && let Some(close_pos) = after_open.find("]:")
    {
        let label = after_open[..close_pos].to_string();
        let mut prefix_len = 2 + close_pos + 2;
        if line.as_bytes().get(prefix_len) == Some(&b' ') {
            prefix_len += 1;
        }
        return VisualBlockKind::FootnoteDef { label, prefix_len };
    }

    // List item (unordered, task, or ordered)
    let (indent_bytes, indent_cols) = leading_indent(line);
    let depth = indent_cols / 2;
    let rest = &line[indent_bytes..];

    for bullet in ["- ", "* ", "+ "] {
        if let Some(after_bullet) = rest.strip_prefix(bullet) {
            let extra_ws_raw = after_bullet
                .bytes()
                .take_while(|&b| b == b' ' || b == b'\t')
                .count();
            let extra_ws = if extra_ws_raw < after_bullet.len() {
                extra_ws_raw
            } else {
                0
            };
            let after_ws = &after_bullet[extra_ws..];
            for (box_str, checked) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
                if after_ws.starts_with(box_str) {
                    let checkbox_byte = line_start_byte + indent_bytes + bullet.len() + extra_ws;
                    return VisualBlockKind::ListItem {
                        ordered: false,
                        number: None,
                        depth,
                        prefix_len: indent_bytes + bullet.len() + extra_ws + box_str.len(),
                        task: Some(checked),
                        checkbox_byte: Some(checkbox_byte),
                    };
                }
            }
            return VisualBlockKind::ListItem {
                ordered: false,
                number: None,
                depth,
                prefix_len: indent_bytes + bullet.len() + extra_ws,
                task: None,
                checkbox_byte: None,
            };
        }
    }

    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 9 {
        let after_digits = &rest[digits..];
        if after_digits.starts_with(". ") || after_digits.starts_with(") ") {
            let after_marker = &after_digits[2..];
            let extra_ws_raw = after_marker
                .bytes()
                .take_while(|&b| b == b' ' || b == b'\t')
                .count();
            let extra_ws = if extra_ws_raw < after_marker.len() {
                extra_ws_raw
            } else {
                0
            };
            let number = rest[..digits].parse::<u64>().ok();
            return VisualBlockKind::ListItem {
                ordered: true,
                number,
                depth,
                prefix_len: indent_bytes + digits + 2 + extra_ws,
                task: None,
                checkbox_byte: None,
            };
        }
    }

    // Standalone image line: `![alt](url)`
    if let Some((alt, url)) = parse_standalone_image(trimmed) {
        return VisualBlockKind::ImageBlock { alt, url };
    }

    VisualBlockKind::Paragraph
}

fn leading_indent(line: &str) -> (usize, usize) {
    let bytes = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let cols: usize = line[..bytes]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    (bytes, cols)
}

fn is_thematic_break(trimmed: &str) -> bool {
    let mut marker: Option<char> = None;
    let mut count = 0;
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
                _ => return false,
            }
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_standalone_image(trimmed: &str) -> Option<(String, String)> {
    let rest = trimmed.strip_prefix("![")?;
    let close_bracket = rest.find("](")?;
    let alt = rest[..close_bracket].to_string();
    let after = &rest[close_bracket + 2..];
    let url_part = after.strip_suffix(')')?;
    if url_part.contains(')') {
        return None;
    }
    // Strip optional title `"..."`
    let url = url_part
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c| c == '<' || c == '>')
        .to_string();
    if url.is_empty() {
        return None;
    }
    Some((alt, url))
}

fn trim_delim(source: &str, range: Range<usize>, delim_len: usize) -> Range<usize> {
    let start = (range.start + delim_len).min(range.end);
    let end = range.end.saturating_sub(delim_len).max(start);
    if source.is_char_boundary(start) && source.is_char_boundary(end) {
        start..end
    } else {
        range
    }
}

fn find_link_label_range(source: &str, full: Range<usize>) -> Range<usize> {
    let slice = &source[full.clone()];
    if let Some(after_open) = slice.strip_prefix('[')
        && let Some(close) = after_open.find("](")
    {
        let start = full.start + 1;
        let end = start + close;
        if source.is_char_boundary(start) && source.is_char_boundary(end) {
            return start..end;
        }
    }
    full
}

fn find_image_alt_range(source: &str, full: Range<usize>) -> Range<usize> {
    let slice = &source[full.clone()];
    if let Some(after_open) = slice.strip_prefix("![")
        && let Some(close) = after_open.find("](")
    {
        let start = full.start + 2;
        let end = start + close;
        if source.is_char_boundary(start) && source.is_char_boundary(end) {
            return start..end;
        }
    }
    full
}
