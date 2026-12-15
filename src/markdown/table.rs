use std::ops::Range;

use crate::editor::{DocumentBuffer, Selection};

use super::parser::{ParsedDocument, TableAlignment, VisualBlock, VisualBlockKind};

/// One cell parsed directly from a GFM table row with exact buffer byte coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridCell {
    /// Raw byte range strictly between the surrounding `|` delimiters.
    pub raw_range: Range<usize>,
    /// Editable inner content byte range (trimmed of outer padding spaces; for an empty
    /// padded cell like `|  |`, points to the safe insertion offset between padding spaces).
    pub content_range: Range<usize>,
    /// Raw Markdown text inside `content_range`.
    pub raw_text: String,
}

/// One logical data row (header or body, excluding the delimiter line) of a GFM table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridRow {
    pub is_header: bool,
    pub line_idx: usize,
    pub line_byte_range: Range<usize>,
    pub cells: Vec<GridCell>,
}

/// Exact structural representation of a GFM table block in the buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableGrid {
    pub line_range: Range<usize>,
    pub byte_range: Range<usize>,
    pub col_count: usize,
    pub alignments: Vec<TableAlignment>,
    /// Logical rows: index `0` is the header row, indices `1..` are body rows.
    pub rows: Vec<GridRow>,
}

/// Caret location within an active GFM table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableLocation {
    pub line_range: Range<usize>,
    pub byte_range: Range<usize>,
    /// Logical row index: `0` = header, `1..` = body rows.
    pub row: usize,
    /// 0-based column index.
    pub col: usize,
    pub row_count: usize,
    pub col_count: usize,
    /// Exact editable byte range of the active cell (`GridCell::content_range`).
    pub cell_range: Range<usize>,
    pub col_alignment: TableAlignment,
}

/// Atomic buffer edit produced by a structural table command (applied as one undoable transaction).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableEdit {
    pub range: Range<usize>,
    pub new_text: String,
    pub selection: Selection,
}

/// Action triggered when pressing `Tab` or `Enter` inside a WYSIWYG table cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableNavOutcome {
    /// Move the caret/selection to another cell without editing the buffer.
    Move(Selection),
    /// Apply an atomic buffer mutation (e.g. append a new row or exit an empty trailing row).
    Edit(TableEdit),
}

/// Parses exact pipe-delimited cell byte ranges for every data row of a `VisualBlockKind::Table`.
pub fn parse_table_grid(
    buffer: &DocumentBuffer,
    line_range: Range<usize>,
    alignments: &[TableAlignment],
) -> TableGrid {
    let start_line = line_range.start;
    let end_line = line_range.end.min(buffer.line_count());
    let byte_start = buffer.line_content_range(start_line).start;
    let byte_end = if end_line > start_line {
        buffer.line_content_range(end_line - 1).end
    } else {
        byte_start
    };

    let mut rows = Vec::new();
    let mut max_cols = alignments.len();

    for li in start_line..end_line {
        // Line `start_line + 1` is the GFM delimiter row (`| --- | :---: |`).
        if li == start_line + 1 {
            continue;
        }
        let lr = buffer.line_content_range(li);
        let text = buffer.slice(lr.clone());
        let cells = split_gfm_row_cells(&text, lr.start);
        max_cols = max_cols.max(cells.len());
        rows.push(GridRow {
            is_header: li == start_line,
            line_idx: li,
            line_byte_range: lr,
            cells,
        });
    }

    let col_count = max_cols.max(1);
    let mut normalized_aligns = alignments.to_vec();
    normalized_aligns.resize(col_count, TableAlignment::None);

    TableGrid {
        line_range: start_line..end_line,
        byte_range: byte_start..byte_end,
        col_count,
        alignments: normalized_aligns,
        rows,
    }
}

/// Splits a single GFM table row into cells with exact buffer byte ranges, honoring `\|` escapes
/// and backtick inline code spans (`` `a | b` ``).
pub fn split_gfm_row_cells(line: &str, line_start_byte: usize) -> Vec<GridCell> {
    let bytes = line.as_bytes();
    let len = bytes.len();

    // Find all unescaped `|` indices outside inline code spans.
    let mut pipes = Vec::new();
    let mut i = 0;
    let mut in_code_ticks: usize = 0;
    while i < len {
        match bytes[i] {
            b'\\' if in_code_ticks == 0 && i + 1 < len => {
                i += 2;
            }
            b'`' => {
                let tick_start = i;
                while i < len && bytes[i] == b'`' {
                    i += 1;
                }
                let count = i - tick_start;
                if in_code_ticks == 0 {
                    in_code_ticks = count;
                } else if in_code_ticks == count {
                    in_code_ticks = 0;
                }
            }
            b'|' if in_code_ticks == 0 => {
                pipes.push(i);
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    if pipes.is_empty() {
        let cell = build_grid_cell(line, line_start_byte, 0, len);
        return vec![cell];
    }

    let trimmed_start = line.len() - line.trim_start_matches([' ', '\t']).len();
    let trimmed_end = line.trim_end_matches([' ', '\t']).len();

    let has_leading_pipe = pipes.first().copied() == Some(trimmed_start);
    let has_trailing_pipe =
        pipes.len() >= 2 && pipes.last().copied() == Some(trimmed_end.saturating_sub(1));

    let mut boundaries: Vec<(usize, usize)> = Vec::new();
    if !has_leading_pipe {
        boundaries.push((trimmed_start, pipes[0]));
    }
    for pair in pipes.windows(2) {
        boundaries.push((pair[0] + 1, pair[1]));
    }
    if !has_trailing_pipe {
        let after_last = pipes.last().copied().unwrap() + 1;
        if after_last < trimmed_end || !has_leading_pipe {
            boundaries.push((after_last, trimmed_end.max(after_last)));
        }
    }

    boundaries
        .into_iter()
        .map(|(s, e)| build_grid_cell(line, line_start_byte, s, e))
        .collect()
}

fn build_grid_cell(
    line: &str,
    line_start_byte: usize,
    raw_start: usize,
    raw_end: usize,
) -> GridCell {
    let raw_slice = &line[raw_start..raw_end];
    let trim_l = raw_slice.len() - raw_slice.trim_start_matches([' ', '\t']).len();
    let trim_r = raw_slice.trim_end_matches([' ', '\t']).len();

    let (content_local_start, content_local_end) = if trim_l < trim_r {
        (raw_start + trim_l, raw_start + trim_r)
    } else if raw_slice.len() >= 2 {
        // Keep one leading space so typing in `|  |` immediately yields `| text |`.
        (raw_start + 1, raw_start + 1)
    } else {
        (raw_end, raw_end)
    };

    GridCell {
        raw_range: (line_start_byte + raw_start)..(line_start_byte + raw_end),
        content_range: (line_start_byte + content_local_start)
            ..(line_start_byte + content_local_end),
        raw_text: line[content_local_start..content_local_end].to_string(),
    }
}

/// Splits a cell's raw text into segments delimited by HTML `<br>` / `<br/>` / `<br />` tags
/// (ignoring `<br>` inside backtick inline code spans).
///
/// Each returned item is `(segment_range_including_br, br_byte_len)`. The final segment always
/// has `br_byte_len == 0`.
pub fn split_cell_br_segments(cell_text: &str) -> Vec<(Range<usize>, usize)> {
    let bytes = cell_text.as_bytes();
    let len = bytes.len();
    let mut segments = Vec::new();
    let mut seg_start = 0;
    let mut i = 0;
    let mut in_code_ticks = 0usize;

    while i < len {
        match bytes[i] {
            b'`' => {
                let tick_start = i;
                while i < len && bytes[i] == b'`' {
                    i += 1;
                }
                let count = i - tick_start;
                if in_code_ticks == 0 {
                    in_code_ticks = count;
                } else if in_code_ticks == count {
                    in_code_ticks = 0;
                }
            }
            b'<' if in_code_ticks == 0 => {
                if let Some(br_len) = match_br_tag(&cell_text[i..]) {
                    segments.push((seg_start..(i + br_len), br_len));
                    i += br_len;
                    seg_start = i;
                } else {
                    i += 1;
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    segments.push((seg_start..len, 0));
    segments
}

/// Matches a case-insensitive `<br>`, `<br/>`, or `<br />` tag at the start of `s`,
/// returning its byte length if matched.
pub fn match_br_tag(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.len() < 4 || bytes[0] != b'<' {
        return None;
    }
    if !bytes[1].eq_ignore_ascii_case(&b'b') || !bytes[2].eq_ignore_ascii_case(&b'r') {
        return None;
    }
    let mut i = 3;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'/' {
        i += 1;
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
    }
    if i < bytes.len() && bytes[i] == b'>' {
        Some(i + 1)
    } else {
        None
    }
}

/// If `s` ends with `<br>`, `<br/>`, or `<br />`, returns the byte length of that trailing tag.
pub fn trailing_br_tag_len(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.last() != Some(&b'>') {
        return None;
    }
    // `<br>` tags are short; search back up to 12 bytes for `<`.
    let search_start = bytes.len().saturating_sub(12);
    let open = bytes[search_start..].iter().rposition(|&b| b == b'<')?;
    let start = search_start + open;
    let len = match_br_tag(&s[start..])?;
    if start + len == bytes.len() {
        Some(len)
    } else {
        None
    }
}

/// Escapes unescaped `|` characters to `\|` and converts newlines to `<br>` for safe insertion
/// into a WYSIWYG table cell.
pub fn sanitize_table_cell_input(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut prev_backslash = false;
    for ch in normalized.chars() {
        match ch {
            '\n' => {
                out.push_str("<br>");
                prev_backslash = false;
            }
            '|' if !prev_backslash => {
                out.push_str("\\|");
                prev_backslash = false;
            }
            '\\' => {
                out.push('\\');
                prev_backslash = !prev_backslash;
            }
            other => {
                out.push(other);
                prev_backslash = false;
            }
        }
    }
    out
}

/// Finds the `VisualBlockKind::Table` block containing `byte_offset`, if any.
pub fn find_table_block_at(parsed: &ParsedDocument, byte_offset: usize) -> Option<&VisualBlock> {
    parsed.blocks.iter().find(|b| {
        matches!(b.kind, VisualBlockKind::Table { .. })
            && byte_offset >= b.byte_range.start
            && byte_offset <= b.byte_range.end
    })
}

/// Locates `byte_offset` inside its enclosing GFM table, returning the active `(row, col)` and
/// exact editable `cell_range`.
pub fn locate_in_table(
    buffer: &DocumentBuffer,
    parsed: &ParsedDocument,
    byte_offset: usize,
) -> Option<(TableGrid, TableLocation)> {
    let block = find_table_block_at(parsed, byte_offset)?;
    let VisualBlockKind::Table { alignments, .. } = &block.kind else {
        return None;
    };
    let grid = parse_table_grid(buffer, block.line_range.clone(), alignments);
    if grid.rows.is_empty() {
        return None;
    }

    let line_idx = buffer.byte_to_line(byte_offset);
    let row_idx = if let Some(ri) = grid.rows.iter().position(|r| r.line_idx == line_idx) {
        ri
    } else if line_idx == grid.line_range.start + 1 {
        // Cursor landed on the delimiter row (`| --- |`): snap to first body row if present, else header.
        if grid.rows.len() > 1 { 1 } else { 0 }
    } else {
        0
    };

    let row = &grid.rows[row_idx];
    let col_idx = if row.cells.is_empty() {
        0
    } else if let Some(ci) = row
        .cells
        .iter()
        .position(|c| byte_offset >= c.raw_range.start && byte_offset <= c.raw_range.end)
    {
        ci
    } else if byte_offset < row.cells[0].raw_range.start {
        0
    } else {
        row.cells.len() - 1
    };

    let cell_range = row
        .cells
        .get(col_idx)
        .map(|c| c.content_range.clone())
        .unwrap_or_else(|| row.line_byte_range.end..row.line_byte_range.end);

    let col_alignment = grid
        .alignments
        .get(col_idx)
        .copied()
        .unwrap_or(TableAlignment::None);

    let loc = TableLocation {
        line_range: grid.line_range.clone(),
        byte_range: grid.byte_range.clone(),
        row: row_idx,
        col: col_idx,
        row_count: grid.rows.len(),
        col_count: grid.col_count,
        cell_range,
        col_alignment,
    };

    Some((grid, loc))
}

/// Computes content-weighted column widths summing to `total_width`, enforcing a sensible minimum
/// width per column so short ID/type columns stay compact while prose columns have room to breathe.
pub fn compute_column_widths(
    natural_content_widths: &[f32],
    total_width: f32,
    cell_pad_x: f32,
) -> Vec<f32> {
    let n = natural_content_widths.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![total_width.max(40.0)];
    }

    let min_w = 64.0_f32.min(total_width / (n as f32));
    let max_pref = (total_width * 0.65).max(min_w);
    let mut preferred: Vec<f32> = natural_content_widths
        .iter()
        .map(|&w| (w + cell_pad_x * 2.0 + 4.0).clamp(min_w, max_pref))
        .collect();

    let sum: f32 = preferred.iter().sum();
    if (sum - total_width).abs() < 0.5 {
        return preferred;
    }

    if sum < total_width {
        // Distribute leftover space proportionally to each column's preferred width.
        let extra = total_width - sum;
        for w in &mut preferred {
            *w += extra * (*w / sum.max(1.0));
        }
        return preferred;
    }

    // Shrink columns above `min_w` proportionally to their shrinkable slack.
    let mut excess = sum - total_width;
    for _ in 0..4 {
        if excess <= 0.25 {
            break;
        }
        let shrinkable_total: f32 = preferred.iter().map(|&w| (w - min_w).max(0.0)).sum();
        if shrinkable_total <= 0.25 {
            return vec![total_width / (n as f32); n];
        }
        let mut removed = 0.0_f32;
        for w in &mut preferred {
            let slack = (*w - min_w).max(0.0);
            if slack > 0.0 {
                let delta = (excess * (slack / shrinkable_total)).min(slack);
                *w -= delta;
                removed += delta;
            }
        }
        excess -= removed;
    }

    // Normalize minor floating-point drift on the widest column.
    let final_sum: f32 = preferred.iter().sum();
    if let Some((widest_idx, _)) = preferred
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
    {
        preferred[widest_idx] = (preferred[widest_idx] + (total_width - final_sum)).max(min_w);
    }
    preferred
}

// --- Navigation & Structural Table Mutations ---

/// Returns a `Selection` focusing `(row, col)` inside `grid` (placing caret at cell end, or
/// selecting if requested).
pub fn cell_selection(grid: &TableGrid, row: usize, col: usize, at_start: bool) -> Option<Selection> {
    let r = grid.rows.get(row)?;
    let cell = r.cells.get(col)?;
    let offset = if at_start {
        cell.content_range.start
    } else {
        cell.content_range.end
    };
    Some(Selection::collapsed(offset))
}

/// `Tab` inside a table: moves to the next cell, or appends a new empty row when on the last cell.
pub fn tab_next_cell(grid: &TableGrid, loc: &TableLocation) -> TableNavOutcome {
    if loc.col + 1 < loc.col_count {
        if let Some(sel) = cell_selection(grid, loc.row, loc.col + 1, false) {
            return TableNavOutcome::Move(sel);
        }
    } else if loc.row + 1 < loc.row_count
        && let Some(sel) = cell_selection(grid, loc.row + 1, 0, false)
    {
        return TableNavOutcome::Move(sel);
    }

    // Last cell of the table (or ragged row missing a trailing cell): append a clean row.
    TableNavOutcome::Edit(insert_row_below_grid(grid, loc.row, 0))
}

/// `Shift+Tab` inside a table: moves to the previous cell.
pub fn tab_prev_cell(grid: &TableGrid, loc: &TableLocation) -> Option<Selection> {
    if loc.col > 0 {
        cell_selection(grid, loc.row, loc.col - 1, false)
    } else if loc.row > 0 {
        cell_selection(grid, loc.row - 1, loc.col_count - 1, false)
    } else {
        None
    }
}

/// `Enter` inside a table cell:
/// - Moves to the same column in the next row.
/// - On the last row: if the row is completely empty (and there is at least one other row),
///   removes that empty trailing row and exits to a paragraph below the table; otherwise inserts
///   a new empty row below and focuses `(new_row, loc.col)`.
pub fn enter_next_row(
    buffer: &DocumentBuffer,
    grid: &TableGrid,
    loc: &TableLocation,
) -> TableNavOutcome {
    if loc.row + 1 < loc.row_count
        && let Some(sel) = cell_selection(grid, loc.row + 1, loc.col, false)
    {
        return TableNavOutcome::Move(sel);
    }

    // On the last row: check if it is an empty body row -> remove and exit table!
    let is_empty_body_row = loc.row > 0
        && grid
            .rows
            .get(loc.row)
            .is_some_and(|r| r.cells.iter().all(|c| c.raw_text.trim().is_empty()));

    if is_empty_body_row {
        let mut data_rows = extract_rows_text(grid);
        data_rows.remove(loc.row);
        let (formatted, _) = format_table_data(&data_rows, &grid.alignments);
        let after = buffer.slice(grid.byte_range.end..buffer.len_bytes());
        let suffix = if after.starts_with("\n\n") {
            ""
        } else if after.starts_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let new_text = format!("{formatted}{suffix}");
        let caret = grid.byte_range.start + formatted.len() + 2;
        return TableNavOutcome::Edit(TableEdit {
            range: grid.byte_range.clone(),
            new_text,
            selection: Selection::collapsed(caret),
        });
    }

    TableNavOutcome::Edit(insert_row_below_grid(grid, loc.row, loc.col))
}

/// Inserts a new empty row directly below `row_idx` and places the caret in `(row_idx + 1, target_col)`.
pub fn insert_row_below_grid(grid: &TableGrid, row_idx: usize, target_col: usize) -> TableEdit {
    let mut data_rows = extract_rows_text(grid);
    let insert_pos = (row_idx + 1).min(data_rows.len());
    data_rows.insert(insert_pos, vec![String::new(); grid.col_count]);
    let target_col = target_col.min(grid.col_count.saturating_sub(1));
    rebuild_table_edit(grid, &data_rows, &grid.alignments, insert_pos, target_col)
}

/// Deletes `row_idx` (if body row; refuses to delete the header row so the table stays valid,
/// instead clearing header cells if there are no body rows).
pub fn delete_row_grid(grid: &TableGrid, row_idx: usize, target_col: usize) -> Option<TableEdit> {
    if grid.rows.len() <= 1 {
        return None;
    }
    let mut data_rows = extract_rows_text(grid);
    if row_idx == 0 {
        // Keep header row structure intact; clear its text only if user asks to delete row 0.
        return None;
    }
    data_rows.remove(row_idx);
    let next_row = row_idx.min(data_rows.len() - 1);
    let next_col = target_col.min(grid.col_count.saturating_sub(1));
    Some(rebuild_table_edit(
        grid,
        &data_rows,
        &grid.alignments,
        next_row,
        next_col,
    ))
}

/// Inserts a new empty column right after `col_idx` and focuses `(row_idx, col_idx + 1)`.
pub fn insert_column_right_grid(grid: &TableGrid, row_idx: usize, col_idx: usize) -> TableEdit {
    let mut data_rows = extract_rows_text(grid);
    let mut aligns = grid.alignments.clone();
    let insert_col = (col_idx + 1).min(grid.col_count);
    for row in &mut data_rows {
        row.insert(insert_col, String::new());
    }
    aligns.insert(insert_col, TableAlignment::None);
    rebuild_table_edit(grid, &data_rows, &aligns, row_idx, insert_col)
}

/// Deletes column `col_idx` across all rows (requires at least 2 columns).
pub fn delete_column_grid(grid: &TableGrid, row_idx: usize, col_idx: usize) -> Option<TableEdit> {
    if grid.col_count <= 1 {
        return None;
    }
    let mut data_rows = extract_rows_text(grid);
    let mut aligns = grid.alignments.clone();
    let del_col = col_idx.min(grid.col_count - 1);
    for row in &mut data_rows {
        if del_col < row.len() {
            row.remove(del_col);
        }
    }
    if del_col < aligns.len() {
        aligns.remove(del_col);
    }
    let next_col = del_col.min(aligns.len().saturating_sub(1));
    Some(rebuild_table_edit(
        grid,
        &data_rows,
        &aligns,
        row_idx.min(data_rows.len().saturating_sub(1)),
        next_col,
    ))
}

/// Sets the alignment of column `col_idx` (`Left`, `Center`, `Right`, or `None`).
pub fn set_column_alignment_grid(
    grid: &TableGrid,
    row_idx: usize,
    col_idx: usize,
    align: TableAlignment,
) -> TableEdit {
    let data_rows = extract_rows_text(grid);
    let mut aligns = grid.alignments.clone();
    if let Some(slot) = aligns.get_mut(col_idx) {
        *slot = align;
    }
    rebuild_table_edit(grid, &data_rows, &aligns, row_idx, col_idx)
}

/// Neatly formats and aligns all pipes in the table while keeping the caret in `(row_idx, col_idx)`.
pub fn format_table_grid(grid: &TableGrid, row_idx: usize, col_idx: usize) -> TableEdit {
    let data_rows = extract_rows_text(grid);
    rebuild_table_edit(grid, &data_rows, &grid.alignments, row_idx, col_idx)
}

/// Deletes the entire table block (including a trailing newline if present) as one undoable edit.
pub fn delete_table_grid(buffer: &DocumentBuffer, grid: &TableGrid) -> TableEdit {
    let start = grid.byte_range.start;
    let mut end = grid.byte_range.end;
    if end < buffer.len_bytes() && buffer.slice(end..(end + 1)) == "\n" {
        end += 1;
    }
    TableEdit {
        range: start..end,
        new_text: String::new(),
        selection: Selection::collapsed(start),
    }
}

fn extract_rows_text(grid: &TableGrid) -> Vec<Vec<String>> {
    grid.rows
        .iter()
        .map(|row| {
            let mut vals: Vec<String> = row.cells.iter().map(|c| c.raw_text.clone()).collect();
            vals.resize(grid.col_count, String::new());
            vals
        })
        .collect()
}

fn rebuild_table_edit(
    grid: &TableGrid,
    data_rows: &[Vec<String>],
    alignments: &[TableAlignment],
    focus_row: usize,
    focus_col: usize,
) -> TableEdit {
    let (formatted, cell_ranges) = format_table_data(data_rows, alignments);
    let rel_offset = cell_ranges
        .get(focus_row)
        .and_then(|r| r.get(focus_col))
        .map(|range| range.end)
        .unwrap_or(0);
    let abs_caret = grid.byte_range.start + rel_offset;
    TableEdit {
        range: grid.byte_range.clone(),
        new_text: formatted,
        selection: Selection::collapsed(abs_caret),
    }
}

/// Formats logical table rows + alignments into clean aligned GFM pipe Markdown, returning
/// `(formatted_text, per_row_cell_content_ranges)`.
pub fn format_table_data(
    data_rows: &[Vec<String>],
    alignments: &[TableAlignment],
) -> (String, Vec<Vec<Range<usize>>>) {
    let col_count = data_rows
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(alignments.len())
        .max(1);

    let mut col_widths = vec![3usize; col_count];
    for row in data_rows {
        for (ci, cell) in row.iter().enumerate() {
            col_widths[ci] = col_widths[ci].max(cell.trim().chars().count());
        }
    }

    let mut out = String::new();
    let mut cell_ranges: Vec<Vec<Range<usize>>> = Vec::with_capacity(data_rows.len());

    for (ri, row) in data_rows.iter().enumerate() {
        if ri > 0 {
            out.push('\n');
        }
        let mut row_ranges = Vec::with_capacity(col_count);
        out.push('|');
        for (ci, &w) in col_widths.iter().enumerate() {
            let content = row.get(ci).map(|s| s.trim()).unwrap_or("");
            out.push(' ');
            let c_start = out.len();
            out.push_str(content);
            let c_end = out.len();
            row_ranges.push(c_start..c_end);
            let pad = w.saturating_sub(content.chars().count());
            for _ in 0..pad {
                out.push(' ');
            }
            out.push_str(" |");
        }
        cell_ranges.push(row_ranges);

        // Emit delimiter row directly after the header row (`ri == 0`).
        if ri == 0 {
            out.push('\n');
            out.push('|');
            for (ci, &w) in col_widths.iter().enumerate() {
                let align = alignments.get(ci).copied().unwrap_or(TableAlignment::None);
                out.push(' ');
                match align {
                    TableAlignment::None => {
                        for _ in 0..w {
                            out.push('-');
                        }
                    }
                    TableAlignment::Left => {
                        out.push(':');
                        for _ in 0..w.saturating_sub(1).max(2) {
                            out.push('-');
                        }
                    }
                    TableAlignment::Right => {
                        for _ in 0..w.saturating_sub(1).max(2) {
                            out.push('-');
                        }
                        out.push(':');
                    }
                    TableAlignment::Center => {
                        out.push(':');
                        for _ in 0..w.saturating_sub(2).max(1) {
                            out.push('-');
                        }
                        out.push(':');
                    }
                }
                out.push_str(" |");
            }
        }
    }

    (out, cell_ranges)
}
