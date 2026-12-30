use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, Element, ElementId,
    ElementInputHandler, Entity, Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla,
    LayoutId, PaintQuad, Pixels, Point, RenderImage, ShapedLine, SharedString, StrikethroughStyle,
    Style, TextAlign, TextRun, UnderlineStyle, Window, WrappedLine, fill, point, px, quad,
    relative, rgba, size, swap_rgba_pa_to_bgra,
};
use image::{Frame, RgbaImage};
use smallvec::SmallVec;

use crate::diagram::{
    DiagramDiagnostic, MermaidCache, MermaidCacheKey, MermaidRenderOptions, RenderedDiagram,
};
use crate::git::{GitChangeKind, GitDiffHunk};
use crate::lint::{LintDiagnostic, LintSeverity};
use crate::markdown::{
    InlineStyle, ProjectedLine, ProseSourceLine, SyntaxHighlighter, TableAlignment, TableRow,
    VisualBlock, VisualBlockKind, blockquote_prefix_len, compute_column_widths, locate_in_table,
    parse_table_grid, project_line, project_prose_block, project_table_cell,
};
use crate::math::{
    MathCache, MathCacheKey, MathDiagnostic, MathEngine, MathRenderOptions, RenderedMath,
};

use super::fonts::{MONO_FONT, PROSE_FONT};
use super::theme::Theme;
use super::workspace::MarkWorkspace;

const MAX_COLUMN_WIDTH: f32 = 780.0;
const HORIZONTAL_PADDING: f32 = 40.0;
const TOP_PADDING: f32 = 36.0;
const BOTTOM_PADDING: f32 = 96.0;

/// Cached GPUI `RenderImage` alongside logical dimensions for a rendered LaTeX equation.
#[derive(Clone)]
pub struct GpuiMathImage {
    pub image: Arc<RenderImage>,
    pub logical_width: f32,
    pub logical_height: f32,
}

/// Converts a premultiplied RGBA `RenderedMath` into a straight-BGRA GPUI `RenderImage`.
pub fn rendered_math_to_gpui(math: &RenderedMath) -> Option<GpuiMathImage> {
    if math.width_px == 0 || math.height_px == 0 {
        return None;
    }
    let mut bytes = math.rgba_premultiplied.clone();
    for px_bytes in bytes.as_chunks_mut::<4>().0 {
        swap_rgba_pa_to_bgra(px_bytes);
    }
    let buf = RgbaImage::from_raw(math.width_px, math.height_px, bytes)?;
    let frame = Frame::new(buf);
    let image = Arc::new(RenderImage::new(SmallVec::from_const([frame])));
    Some(GpuiMathImage {
        image,
        logical_width: math.logical_width,
        logical_height: math.logical_height,
    })
}

/// Converts a premultiplied RGBA `RenderedDiagram` into a straight-BGRA GPUI `RenderImage`.
pub fn rendered_diagram_to_gpui(diagram: &RenderedDiagram) -> Option<GpuiMathImage> {
    if diagram.width_px == 0 || diagram.height_px == 0 {
        return None;
    }
    let mut bytes = diagram.rgba_premultiplied.clone();
    for px_bytes in bytes.as_chunks_mut::<4>().0 {
        swap_rgba_pa_to_bgra(px_bytes);
    }
    let buf = RgbaImage::from_raw(diagram.width_px, diagram.height_px, bytes)?;
    let frame = Frame::new(buf);
    let image = Arc::new(RenderImage::new(SmallVec::from_const([frame])));
    Some(GpuiMathImage {
        image,
        logical_width: diagram.logical_width,
        logical_height: diagram.logical_height,
    })
}

/// One positioned word chunk on a justified visual row.
#[derive(Clone)]
pub struct JustifiedWord {
    /// Byte range inside `LaidOutLine::projection.display_text`.
    pub display_range: Range<usize>,
    /// X offset relative to `LaidOutLine::bounds.left()`.
    pub x: f32,
    /// Shaped width in logical pixels.
    pub width: f32,
    pub shaped: Arc<ShapedLine>,
}

/// Per-visual-row geometry inside a `LaidOutLine`.
#[derive(Clone)]
pub struct VisualRow {
    /// Full display byte range covered by this visual row (including any trailing wrap space).
    pub display_range: Range<usize>,
    /// End byte in `display_text` excluding trailing wrap whitespace.
    pub trimmed_end: usize,
    /// Present when this row is inter-word justified; `None` for standard left-aligned rows.
    pub justified_words: Option<Vec<JustifiedWord>>,
    /// Local Y offset (in px) from `LaidOutLine.bounds.top()`.
    pub y_offset: f32,
    /// Visual height (in px) of this row (`>= line_height`, expanded for tall inline math).
    pub height: f32,
}

/// One laid-out editable line (or reflowed prose segment) stored in `LayoutSnapshot`
/// for painting, hit-testing, and visual-line cursor navigation.
pub struct LaidOutLine {
    pub bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    pub wrapped: Arc<WrappedLine>,
    pub projection: ProjectedLine,
    pub inline_math_images: Vec<(Range<usize>, GpuiMathImage)>,
    pub text_align: TextAlign,
    pub rows: Vec<VisualRow>,
    /// `true` when wrap boundaries were adjusted (e.g. to keep an inline math slot indivisible).
    pub custom_wraps: bool,
}

impl LaidOutLine {
    pub fn plain(
        mut bounds: Bounds<Pixels>,
        line_height: Pixels,
        wrapped: Arc<WrappedLine>,
        projection: ProjectedLine,
        inline_math_images: Vec<(Range<usize>, GpuiMathImage)>,
        text_align: TextAlign,
    ) -> Self {
        let lh_f: f32 = line_height.into();
        let (mut rows, custom_wraps) =
            extract_plain_visual_rows(&wrapped, &projection.display_text, &projection.inline_maths);
        let total_h = apply_row_heights(&mut rows, lh_f, &inline_math_images);
        bounds.size.height = px(total_h);
        Self {
            bounds,
            line_height,
            wrapped,
            projection,
            inline_math_images,
            text_align,
            rows,
            custom_wraps,
        }
    }

    pub fn has_custom_row_layout(&self) -> bool {
        let lh_f: f32 = self.line_height.into();
        self.custom_wraps
            || self.rows.iter().any(|r| {
                r.justified_words.is_some() || (r.height - lh_f).abs() > 0.25
            })
    }

    pub fn total_height(&self) -> f32 {
        self.rows
            .last()
            .map(|r| r.y_offset + r.height)
            .unwrap_or_else(|| f32::from(self.line_height))
    }

    pub fn visual_row_for_index(&self, disp_idx: usize) -> usize {
        if self.rows.is_empty() {
            return 0;
        }
        let idx = disp_idx.min(self.projection.display_text.len());
        for (r_idx, row) in self.rows.iter().enumerate() {
            if r_idx + 1 == self.rows.len() || idx < row.display_range.end {
                return r_idx;
            }
        }
        self.rows.len() - 1
    }

    fn row_align_offset_x(&self, row: &VisualRow) -> f32 {
        if row.justified_words.is_some() || matches!(self.text_align, TextAlign::Left) {
            return 0.0;
        }
        let avail_w: f32 = self.bounds.size.width.into();
        let row_w: f32 = (self.wrapped.unwrapped_layout.x_for_index(row.trimmed_end)
            - self
                .wrapped
                .unwrapped_layout
                .x_for_index(row.display_range.start))
        .into();
        match self.text_align {
            TextAlign::Center => ((avail_w - row_w) * 0.5).max(0.0),
            TextAlign::Right => (avail_w - row_w).max(0.0),
            TextAlign::Left => 0.0,
        }
    }

    /// Computes local horizontal X offset for `disp_idx` specifically on `row_idx`
    /// (allowing `disp_idx == row.display_range.end` without jumping to the next row).
    pub fn x_for_index_in_row(&self, row_idx: usize, disp_idx: usize) -> f32 {
        let Some(row) = self.rows.get(row_idx) else {
            return 0.0;
        };
        let idx = disp_idx.clamp(row.display_range.start, row.display_range.end);
        if let Some(words) = &row.justified_words {
            for w in words {
                if idx < w.display_range.start {
                    return w.x;
                }
                if idx <= w.display_range.end {
                    let local = idx - w.display_range.start;
                    let wx: f32 = w.shaped.x_for_index(local).into();
                    return w.x + wx;
                }
            }
            return words.last().map_or(0.0, |last| last.x + last.width);
        }
        let row_start_x = self
            .wrapped
            .unwrapped_layout
            .x_for_index(row.display_range.start);
        let align_offset = self.row_align_offset_x(row);
        align_offset
            + f32::from((self.wrapped.unwrapped_layout.x_for_index(idx) - row_start_x).max(px(0.0)))
    }

    /// Returns the local (origin-relative) pixel position of `disp_idx` within this laid-out line,
    /// accounting for inter-word justification, Left/Center/Right alignment, and dynamic row heights.
    pub fn position_for_index(&self, disp_idx: usize) -> Option<Point<Pixels>> {
        if self.projection.display_text.is_empty() {
            let avail_w: f32 = self.bounds.size.width.into();
            let empty_x = match self.text_align {
                TextAlign::Center => avail_w * 0.5,
                TextAlign::Right => (avail_w - 2.0).max(0.0),
                TextAlign::Left => 0.0,
            };
            return Some(point(px(empty_x), px(0.0)));
        }
        let idx = disp_idx.min(self.projection.display_text.len());
        let row_idx = self.visual_row_for_index(idx);
        let row = self.rows.get(row_idx)?;
        let y = px(row.y_offset);
        let x = px(self.x_for_index_in_row(row_idx, idx));
        Some(point(x, y))
    }

    /// Returns the closest display byte index on `row_idx` for local horizontal coordinate `x`.
    pub fn closest_index_for_row_and_x(&self, row_idx: usize, x: Pixels) -> usize {
        if self.projection.display_text.is_empty() || self.rows.is_empty() {
            return 0;
        }
        let row_idx = row_idx.min(self.rows.len() - 1);
        let row = &self.rows[row_idx];
        let xf: f32 = x.into();

        if let Some(words) = &row.justified_words {
            if words.is_empty() {
                return row.display_range.start;
            }
            if xf <= words[0].x {
                return words[0].display_range.start;
            }
            for (i, w) in words.iter().enumerate() {
                if xf <= w.x + w.width {
                    let local = w.shaped.closest_index_for_x(px((xf - w.x).max(0.0)));
                    return (w.display_range.start + local).min(w.display_range.end);
                }
                if let Some(next) = words.get(i + 1)
                    && xf < next.x
                {
                    let mid = (w.x + w.width + next.x) * 0.5;
                    return if xf < mid {
                        w.display_range.end
                    } else {
                        next.display_range.start
                    };
                }
            }
            return row.trimmed_end;
        }

        let row_start_x = self.wrapped.unwrapped_layout.x_for_index(row.display_range.start);
        let row_end_x = self.wrapped.unwrapped_layout.x_for_index(row.trimmed_end);
        let align_offset = self.row_align_offset_x(row);
        let adjusted_x = px((xf - align_offset).max(0.0));
        let target_x = row_start_x + adjusted_x;
        if target_x >= row_end_x {
            return row.trimmed_end;
        }
        self.wrapped
            .unwrapped_layout
            .closest_index_for_x(target_x)
            .clamp(row.display_range.start, row.trimmed_end)
    }

    pub fn closest_index_for_position(&self, local: Point<Pixels>) -> usize {
        let yf = f32::from(local.y).max(0.0);
        let row_idx = self
            .rows
            .iter()
            .position(|r| yf < r.y_offset + r.height)
            .unwrap_or_else(|| self.rows.len().saturating_sub(1));
        self.closest_index_for_row_and_x(row_idx, local.x)
    }
}

/// Action triggered from the compact floating toolbar above a focused GFM table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAction {
    InsertRowBelow,
    DeleteRow,
    InsertColumnRight,
    DeleteColumn,
    AlignLeft,
    AlignCenter,
    AlignRight,
    FormatTable,
    ToggleSource,
    DeleteTable,
}

/// Hover target for an uncommitted Git gutter marker (bar or deletion tick) that carries
/// previous committed `HEAD` content.
#[derive(Debug, Clone, PartialEq)]
pub struct HoveredGitGutter {
    pub kind: GitChangeKind,
    pub hunk_indices: SmallVec<[usize; 2]>,
    pub bounds: Bounds<Pixels>,
}

impl HoveredGitGutter {
    pub fn same_target(&self, other: &Self) -> bool {
        self.kind == other.kind && self.hunk_indices == other.hunk_indices
    }
}

/// Classification of Git revision indicators to paint for one `VisualBlock`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockGitGutter {
    /// Vertical bar along this block (`Added` or `Modified`), if any.
    pub bar_kind: Option<GitChangeKind>,
    /// Indices into `git_hunks` contributing previous `HEAD` content for this block's bar.
    pub bar_preview_hunks: SmallVec<[usize; 2]>,
    /// Indices into `git_hunks` for pure `Deleted` hunks anchored at the top of this block.
    pub top_delete_hunks: SmallVec<[usize; 2]>,
    /// Indices into `git_hunks` for pure `Deleted` hunks anchored at the bottom of the last block.
    pub bottom_delete_hunks: SmallVec<[usize; 2]>,
}

/// Maps sorted uncommitted `hunks` onto the Git gutter indicators for `blocks[block_idx]`.
pub fn classify_block_git_gutter(
    blocks: &[VisualBlock],
    block_idx: usize,
    hunks: &[GitDiffHunk],
) -> BlockGitGutter {
    let mut out = BlockGitGutter::default();
    if hunks.is_empty() || block_idx >= blocks.len() {
        return out;
    }

    let block = &blocks[block_idx];
    let is_blank = matches!(block.kind, VisualBlockKind::BlankLine);
    let is_last = block_idx + 1 == blocks.len();

    let start_h = hunks.partition_point(|h| h.new_lines.end < block.line_range.start);
    for (offset, hunk) in hunks[start_h..].iter().enumerate() {
        let h_idx = start_h + offset;
        if hunk.new_lines.start >= block.line_range.end
            && !(is_last && hunk.kind == GitChangeKind::Deleted)
        {
            break;
        }

        match hunk.kind {
            GitChangeKind::Deleted => {
                let anchor = hunk.new_lines.start;
                if anchor == block.line_range.start {
                    out.top_delete_hunks.push(h_idx);
                } else if anchor > block.line_range.start && anchor < block.line_range.end {
                    // Deletion inside a multi-line block (reflowed paragraph, code block, table).
                    out.bar_kind = Some(GitChangeKind::Modified);
                    if !hunk.old_lines.is_empty() {
                        out.bar_preview_hunks.push(h_idx);
                    }
                } else if is_last && anchor >= block.line_range.end {
                    out.bottom_delete_hunks.push(h_idx);
                }
            }
            GitChangeKind::Added | GitChangeKind::Modified => {
                if !(hunk.new_lines.start < block.line_range.end
                    && hunk.new_lines.end > block.line_range.start)
                {
                    continue;
                }
                if is_blank {
                    // Avoid extending bars into leading/trailing blank lines around an edited block;
                    // only mark a blank line if the hunk touches blank lines exclusively.
                    let start_b = blocks.partition_point(|b| b.line_range.end <= hunk.new_lines.start);
                    let hunk_has_non_blank = blocks[start_b..]
                        .iter()
                        .take_while(|b| b.line_range.start < hunk.new_lines.end)
                        .any(|b| !matches!(b.kind, VisualBlockKind::BlankLine));
                    if hunk_has_non_blank {
                        continue;
                    }
                }
                out.bar_kind = Some(match (out.bar_kind, hunk.kind) {
                    (Some(GitChangeKind::Modified), _) | (_, GitChangeKind::Modified) => {
                        GitChangeKind::Modified
                    }
                    _ => GitChangeKind::Added,
                });
                if !hunk.old_lines.is_empty() {
                    out.bar_preview_hunks.push(h_idx);
                }
            }
        }
    }

    out
}

/// Interactive hitbox for checkboxes, collapsed display math, tables, table toolbar buttons, links,
/// or Git revision gutter markers.
#[derive(Clone)]
pub enum HitRegion {
    Checkbox {
        bounds: Bounds<Pixels>,
        bracket_byte: usize,
    },
    FocusRange {
        bounds: Bounds<Pixels>,
        target_byte: usize,
    },
    Link {
        bounds: Bounds<Pixels>,
        url: String,
    },
    TableAction {
        bounds: Bounds<Pixels>,
        action: TableAction,
    },
    GitGutter {
        bounds: Bounds<Pixels>,
        kind: GitChangeKind,
        hunk_indices: SmallVec<[usize; 2]>,
    },
}

/// Painting primitives collected during `prepaint` and drawn in `paint`.
enum PaintItem {
    Quad(PaintQuad),
    Line {
        origin: Point<Pixels>,
        line_height: Pixels,
        align: TextAlign,
        bounds: Option<Bounds<Pixels>>,
        wrapped: Arc<WrappedLine>,
    },
    ShapedSegment {
        origin: Point<Pixels>,
        line_height: Pixels,
        shaped: Arc<ShapedLine>,
    },
    Image {
        bounds: Bounds<Pixels>,
        image: Arc<RenderImage>,
        corner_radius: f32,
    },
}

/// Computed geometry of the vertical scrollbar when content overflows the viewport.
#[derive(Debug, Clone, Copy)]
pub struct ScrollbarMetrics {
    pub track_bounds: Bounds<Pixels>,
    pub thumb_bounds: Bounds<Pixels>,
    pub track_top: f32,
    pub track_height: f32,
    pub thumb_height: f32,
    pub max_scroll: f32,
}

impl ScrollbarMetrics {
    pub fn compute(
        viewport_bounds: Bounds<Pixels>,
        total_content_height: f32,
        scroll_y: f32,
        expanded: bool,
    ) -> Option<Self> {
        let vh: f32 = viewport_bounds.size.height.into();
        let max_scroll = (total_content_height - vh).max(0.0);
        if max_scroll <= 1.0 || vh < 40.0 {
            return None;
        }
        let margin_y = 6.0;
        let track_hit_w = 14.0;
        let thumb_w = if expanded { 8.0 } else { 6.0 };
        let right_pad = 3.0;

        let vp_right: f32 = viewport_bounds.right().into();
        let track_top = f32::from(viewport_bounds.top()) + margin_y;
        let track_height = (vh - margin_y * 2.0).max(20.0);
        let thumb_height = ((vh / total_content_height) * track_height).clamp(32.0, track_height);
        let scrollable_track = (track_height - thumb_height).max(1.0);
        let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_top = track_top + ratio * scrollable_track;

        let track_bounds = Bounds::new(
            point(px(vp_right - track_hit_w), px(track_top)),
            size(px(track_hit_w), px(track_height)),
        );
        let thumb_bounds = Bounds::new(
            point(px(vp_right - right_pad - thumb_w), px(thumb_top)),
            size(px(thumb_w), px(thumb_height)),
        );

        Some(Self {
            track_bounds,
            thumb_bounds,
            track_top,
            track_height,
            thumb_height,
            max_scroll,
        })
    }

    /// Converts a desired thumb top Y coordinate (in window pixels) to a clamped `scroll_y`.
    pub fn scroll_y_for_thumb_top(&self, desired_thumb_top: f32) -> f32 {
        let scrollable_track = (self.track_height - self.thumb_height).max(1.0);
        let ratio = ((desired_thumb_top - self.track_top) / scrollable_track).clamp(0.0, 1.0);
        ratio * self.max_scroll
    }
}

/// One diagnostic overview-ruler tick drawn along the vertical scrollbar track.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollbarMarker {
    pub bounds: Bounds<Pixels>,
    pub severity: LintSeverity,
    /// 1-based line number of the primary diagnostic represented by this tick.
    pub line: usize,
    /// 1-based column number.
    pub col: usize,
    /// Human-readable diagnostic summary.
    pub message: String,
}

/// Maps document diagnostics to coalesced horizontal ticks on the scrollbar track,
/// prioritizing `LintSeverity::Error` over `LintSeverity::Warning` when ticks overlap.
pub fn compute_scrollbar_markers(
    sb: &ScrollbarMetrics,
    diagnostics: &[LintDiagnostic],
    blocks: &[VisualBlock],
    block_heights: &[f32],
    total_content_height: f32,
) -> Vec<ScrollbarMarker> {
    if diagnostics.is_empty() || total_content_height <= 1.0 || blocks.is_empty() {
        return Vec::new();
    }

    // Precompute block top Y offsets relative to the top of the document.
    let mut block_tops: Vec<f32> = Vec::with_capacity(blocks.len());
    let mut y_acc = TOP_PADDING;
    for (idx, _) in blocks.iter().enumerate() {
        block_tops.push(y_acc);
        let h = block_heights.get(idx).copied().unwrap_or(26.0);
        y_acc += h;
    }

    let marker_h = 3.0_f32;
    let marker_w = 10.0_f32;
    let marker_x = f32::from(sb.track_bounds.right()) - 2.0 - marker_w;
    let usable_track = (sb.track_height - marker_h).max(1.0);

    let mut raw: Vec<(f32, &LintDiagnostic)> = Vec::with_capacity(diagnostics.len());
    for diag in diagnostics {
        let target_line = diag.line.saturating_sub(1);
        let block_idx = blocks
            .partition_point(|b| b.line_range.end <= target_line)
            .min(blocks.len() - 1);
        let block = &blocks[block_idx];
        let block_top = block_tops[block_idx];
        let block_h = block_heights.get(block_idx).copied().unwrap_or(26.0);
        let span_lines = block.line_range.len().max(1);
        let line_in_block = target_line
            .saturating_sub(block.line_range.start)
            .min(span_lines - 1);
        let doc_y = block_top + ((line_in_block as f32 + 0.5) / span_lines as f32) * block_h;
        let ratio = (doc_y / total_content_height).clamp(0.0, 1.0);
        let marker_y = sb.track_top + ratio * usable_track;
        raw.push((marker_y, diag));
    }

    raw.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.line.cmp(&b.1.line))
    });

    // Coalesce markers within 4px vertically, keeping Error priority over Warning.
    let mut merged: Vec<(f32, &LintDiagnostic)> = Vec::with_capacity(raw.len());
    for (my, diag) in raw {
        if let Some(last) = merged.last_mut()
            && (my - last.0).abs() < 4.0
        {
            if diag.severity == LintSeverity::Error && last.1.severity != LintSeverity::Error {
                last.1 = diag;
            }
            continue;
        }
        merged.push((my, diag));
    }

    merged
        .into_iter()
        .map(|(my, diag)| ScrollbarMarker {
            bounds: Bounds::new(point(px(marker_x), px(my)), size(px(marker_w), px(marker_h))),
            severity: diag.severity,
            line: diag.line,
            col: diag.col,
            message: diag.message.clone(),
        })
        .collect()
}

/// Snapshot of the last rendered layout, enabling exact mouse hit-testing,
/// caret coordinates, IME bounding boxes, scrollbar hit-testing, and scroll clamping.
#[derive(Default)]
pub struct LayoutSnapshot {
    pub viewport_bounds: Bounds<Pixels>,
    pub total_content_height: f32,
    pub lines: Vec<LaidOutLine>,
    pub hit_regions: Vec<HitRegion>,
    /// Caret bounding rect in window coordinates (for auto-scrolling & IME).
    pub caret_bounds: Option<Bounds<Pixels>>,
    /// Present whenever `total_content_height` exceeds the viewport height.
    pub scrollbar: Option<ScrollbarMetrics>,
    /// Diagnostic error/warning ticks rendered along the vertical scrollbar track.
    pub scrollbar_markers: Vec<ScrollbarMarker>,
}

impl LayoutSnapshot {
    pub fn max_scroll(&self) -> f32 {
        let vh: f32 = self.viewport_bounds.size.height.into();
        (self.total_content_height - vh).max(0.0)
    }

    /// Returns the closest diagnostic scrollbar marker within ±5px vertically of `pos`
    /// (provided `pos` is horizontally on the scrollbar track).
    pub fn scrollbar_marker_at(&self, pos: Point<Pixels>) -> Option<&ScrollbarMarker> {
        let sb = self.scrollbar?;
        if !sb.track_bounds.contains(&pos) {
            return None;
        }
        let py: f32 = pos.y.into();
        let mut best: Option<(f32, &ScrollbarMarker)> = None;
        for marker in &self.scrollbar_markers {
            let cy = f32::from(marker.bounds.top()) + f32::from(marker.bounds.size.height) * 0.5;
            let dist = (py - cy).abs();
            if dist <= 5.5 {
                let replace = match best {
                    None => true,
                    Some((best_d, best_m)) => {
                        // Prefer Errors over Warnings if both are within hit tolerance.
                        (marker.severity == LintSeverity::Error
                            && best_m.severity != LintSeverity::Error)
                            || (marker.severity == best_m.severity && dist < best_d)
                    }
                };
                if replace {
                    best = Some((dist, marker));
                }
            }
        }
        best.map(|(_, m)| m)
    }

    pub fn checkbox_at(&self, pos: Point<Pixels>) -> Option<usize> {
        for region in &self.hit_regions {
            if let HitRegion::Checkbox {
                bounds,
                bracket_byte,
            } = region
                && bounds.contains(&pos)
            {
                return Some(*bracket_byte);
            }
        }
        None
    }

    pub fn link_at(&self, pos: Point<Pixels>) -> Option<&str> {
        for region in &self.hit_regions {
            if let HitRegion::Link { bounds, url } = region
                && bounds.contains(&pos)
            {
                return Some(url.as_str());
            }
        }
        None
    }

    pub fn table_action_at(&self, pos: Point<Pixels>) -> Option<TableAction> {
        for region in &self.hit_regions {
            if let HitRegion::TableAction { bounds, action } = region
                && bounds.contains(&pos)
            {
                return Some(*action);
            }
        }
        None
    }

    pub fn git_gutter_at(&self, pos: Point<Pixels>) -> Option<HoveredGitGutter> {
        for region in &self.hit_regions {
            if let HitRegion::GitGutter {
                bounds,
                kind,
                hunk_indices,
            } = region
                && bounds.contains(&pos)
            {
                return Some(HoveredGitGutter {
                    kind: *kind,
                    hunk_indices: hunk_indices.clone(),
                    bounds: *bounds,
                });
            }
        }
        None
    }

    pub fn focus_region_at(&self, pos: Point<Pixels>) -> Option<usize> {
        for region in &self.hit_regions {
            if let HitRegion::FocusRange {
                bounds,
                target_byte,
            } = region
                && bounds.contains(&pos)
            {
                return Some(*target_byte);
            }
        }
        None
    }

    /// Maps a window point to the closest buffer byte offset (2D-aware for multi-column tables).
    pub fn buffer_offset_for_point(&self, pos: Point<Pixels>) -> Option<usize> {
        // 1. Exact 2D hit inside an editable laid-out line (including WYSIWYG table cells).
        for line in &self.lines {
            if line.bounds.contains(&pos) {
                let local = point(
                    (pos.x - line.bounds.left()).max(px(0.0)),
                    (pos.y - line.bounds.top())
                        .max(px(0.0))
                        .min((line.bounds.size.height - px(1.0)).max(px(0.0))),
                );
                let disp_idx = line.closest_index_for_position(local);
                return Some(line.projection.display_to_buffer(disp_idx));
            }
        }

        // 2. Fallback to focus regions (collapsed math/mermaid/image/HR/TOC, or table cell padding).
        if let Some(target) = self.focus_region_at(pos) {
            return Some(target);
        }
        if self.lines.is_empty() {
            return Some(0);
        }

        // 3. Closest line in 2D (preferring lines overlapping `pos.y` with smallest horizontal gap).
        let px_f: f32 = pos.x.into();
        let py_f: f32 = pos.y.into();
        let mut best_line: Option<&LaidOutLine> = None;
        let mut best_key = (f32::INFINITY, f32::INFINITY);

        for line in &self.lines {
            let top: f32 = line.bounds.top().into();
            let bottom: f32 = line.bounds.bottom().into();
            let left: f32 = line.bounds.left().into();
            let right: f32 = line.bounds.right().into();
            let dy = if py_f < top {
                top - py_f
            } else if py_f > bottom {
                py_f - bottom
            } else {
                0.0
            };
            let dx = if px_f < left {
                left - px_f
            } else if px_f > right {
                px_f - right
            } else {
                0.0
            };
            let key = (dy, dx);
            if key.0 < best_key.0 || (key.0 == best_key.0 && key.1 < best_key.1) {
                best_key = key;
                best_line = Some(line);
            }
        }

        let line = best_line?;
        let local = point(
            (pos.x - line.bounds.left()).max(px(0.0)),
            (pos.y - line.bounds.top())
                .max(px(0.0))
                .min((line.bounds.size.height - px(1.0)).max(px(0.0))),
        );
        let disp_idx = line.closest_index_for_position(local);
        Some(line.projection.display_to_buffer(disp_idx))
    }

    /// Returns the window-space bounding box of a buffer byte offset (for IME / scrolling).
    pub fn bounds_for_buffer_offset(&self, byte_offset: usize) -> Option<Bounds<Pixels>> {
        for line in &self.lines {
            if byte_offset >= line.projection.buffer_range.start
                && byte_offset <= line.projection.buffer_range.end
            {
                let disp = line.projection.buffer_to_display(byte_offset);
                let pos = line
                    .position_for_index(disp)
                    .unwrap_or_else(|| point(px(0.0), px(0.0)));
                let row_h = line
                    .rows
                    .get(line.visual_row_for_index(disp))
                    .map(|r| px(r.height))
                    .unwrap_or(line.line_height);
                return Some(Bounds::new(
                    line.bounds.origin + pos,
                    size(px(2.0), row_h),
                ));
            }
        }
        None
    }

    /// Computes the start (`to_end == false`) or end (`to_end == true`) buffer byte offset
    /// of the visual wrapped row containing `byte_offset`.
    pub fn visual_line_boundary(&self, byte_offset: usize, to_end: bool) -> Option<usize> {
        let line = self.lines.iter().find(|l| {
            byte_offset >= l.projection.buffer_range.start
                && byte_offset <= l.projection.buffer_range.end
        })?;
        let disp = line.projection.buffer_to_display(byte_offset);
        let row_idx = line.visual_row_for_index(disp);
        let row = line.rows.get(row_idx)?;
        let target_disp = if to_end {
            row.trimmed_end
        } else {
            row.display_range.start
        };
        Some(line.projection.display_to_buffer(target_disp))
    }

    /// Moves `byte_offset` up (`delta_rows < 0`) or down (`delta_rows > 0`) by one visual
    /// wrapped row while preserving horizontal `preferred_x`. Returns `None` when crossing a
    /// collapsed non-text block or viewport edge so the caller can fall back to logical movement.
    pub fn move_vertical_visual(
        &self,
        byte_offset: usize,
        delta_rows: isize,
        preferred_x: Option<Pixels>,
    ) -> Option<(usize, Pixels)> {
        let (line_idx, line) = self.lines.iter().enumerate().find(|(_, l)| {
            byte_offset >= l.projection.buffer_range.start
                && byte_offset <= l.projection.buffer_range.end
        })?;
        let disp = line.projection.buffer_to_display(byte_offset);
        let cur_row = line.visual_row_for_index(disp);
        let cur_pos = line.position_for_index(disp)?;
        let abs_x = preferred_x.unwrap_or(line.bounds.left() + cur_pos.x);

        if delta_rows < 0 {
            if cur_row > 0 {
                let target_disp = line.closest_index_for_row_and_x(
                    cur_row - 1,
                    (abs_x - line.bounds.left()).max(px(0.0)),
                );
                return Some((line.projection.display_to_buffer(target_disp), abs_x));
            }
            if line_idx > 0 {
                let prev = &self.lines[line_idx - 1];
                // If there is a collapsed block (math/table/image/HR) between `prev` and `line`,
                // fall back to logical navigation so the user can enter that block cleanly.
                if line.projection.buffer_range.start > prev.projection.buffer_range.end + 2 {
                    return None;
                }
                let prev_last_row = prev.rows.len().saturating_sub(1);
                let target_disp = prev.closest_index_for_row_and_x(
                    prev_last_row,
                    (abs_x - prev.bounds.left()).max(px(0.0)),
                );
                return Some((prev.projection.display_to_buffer(target_disp), abs_x));
            }
            None
        } else {
            if cur_row + 1 < line.rows.len() {
                let target_disp = line.closest_index_for_row_and_x(
                    cur_row + 1,
                    (abs_x - line.bounds.left()).max(px(0.0)),
                );
                return Some((line.projection.display_to_buffer(target_disp), abs_x));
            }
            if line_idx + 1 < self.lines.len() {
                let next = &self.lines[line_idx + 1];
                if next.projection.buffer_range.start > line.projection.buffer_range.end + 2 {
                    return None;
                }
                let target_disp = next.closest_index_for_row_and_x(
                    0,
                    (abs_x - next.bounds.left()).max(px(0.0)),
                );
                return Some((next.projection.display_to_buffer(target_disp), abs_x));
            }
            None
        }
    }
}

pub struct MarkdownEditorElement {
    pub workspace: Entity<MarkWorkspace>,
}

pub struct EditorPrepaintState {
    background_items: Vec<PaintItem>,
    text_items: Vec<PaintItem>,
    overlay_items: Vec<PaintItem>,
    snapshot: LayoutSnapshot,
}

impl Element for MarkdownEditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaintState;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("markdown-editor-canvas".into()))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let scale_factor = window.scale_factor();
        let mut background_items = Vec::new();
        let mut text_items = Vec::new();
        let mut overlay_items = Vec::new();

        // Read state and update math/image caches inside a workspace update pass.
        let mut snapshot = LayoutSnapshot {
            viewport_bounds: bounds,
            ..Default::default()
        };

        let viewport_w: f32 = bounds.size.width.into();
        let viewport_h: f32 = bounds.size.height.into();
        let content_width = (viewport_w - HORIZONTAL_PADDING * 2.0)
            .clamp(240.0, MAX_COLUMN_WIDTH);
        let content_left: f32 =
            f32::from(bounds.left()) + ((viewport_w - content_width) * 0.5).max(HORIZONTAL_PADDING);
        let viewport_top: f32 = bounds.top().into();
        let viewport_bottom: f32 = viewport_top + viewport_h;

        self.workspace.update(cx, |ws, _cx| {
            let theme = Theme::for_mode(ws.theme_mode);
            let base_size = ws.base_font_size;
            let is_focused = ws.focus_handle.is_focused(window);
            let tab = ws.tabs.active_mut();
            tab.ensure_parsed();
            let body_line_height = base_size * 1.65;
            let code_size = (base_size * 0.87).max(11.0);
            let code_line_height = code_size * 1.55;
            let selection = tab.editor.selection;
            let sel_range = selection.range();
            let caret_byte = selection.head;
            let mut scroll_y = tab.scroll_y;
            let pending_jump_byte = ws.pending_jump_byte.take();
            let find_matches = tab.editor.find_matches.clone();
            let active_match = tab.editor.active_match;
            let marked_range = tab.marked_range.clone();
            let base_dir = tab
                .editor
                .file_path
                .as_ref()
                .and_then(|p| p.parent())
                .map(|p| p.to_path_buf());

            // Measure single NBSP and ASCII space widths in body prose font once per frame.
            let nbsp_width = measure_nbsp_width(window, base_size, theme.text);
            let space_width = measure_space_width(window, base_size, theme.text);
            let mut heading_nbsp: [Option<f32>; 7] = [None; 7];

            let mut cursor_y = TOP_PADDING;

            let parsed_ref = &tab.parsed;
            let buffer = &tab.editor.buffer;
            let git_hunks = &tab.git_hunks;
            let hovered_git_gutter = ws.hovered_git_gutter.as_ref();
            let local_image_cache = &mut tab.local_image_cache;
            let height_cache = &mut tab.block_height_cache;

            // Initialize or refresh the per-block height cache whenever document, width, zoom, or theme changes.
            let buf_ver = buffer.version();
            let cw_px = content_width.round() as u32;
            let fs_tenths = (base_size * 10.0).round() as u32;
            let dark = theme.mode.is_dark();
            if height_cache.buffer_version != buf_ver
                || height_cache.content_width_px != cw_px
                || height_cache.font_size_tenths != fs_tenths
                || height_cache.dark_mode != dark
                || height_cache.heights.len() != parsed_ref.blocks.len()
            {
                height_cache.buffer_version = buf_ver;
                height_cache.content_width_px = cw_px;
                height_cache.font_size_tenths = fs_tenths;
                height_cache.dark_mode = dark;
                height_cache.heights = parsed_ref
                    .blocks
                    .iter()
                    .map(|b| {
                        estimate_block_height(
                            b,
                            buffer,
                            content_width,
                            base_size,
                            body_line_height,
                            code_line_height,
                            &theme,
                        )
                    })
                    .collect();
            }

            // Apply any deferred cross-tab / post-layout heading jump immediately before
            // virtualization so the target heading lands in view on the very first frame.
            if let Some(target_byte) = pending_jump_byte {
                let mut doc_y = 0.0_f32;
                let mut found_y = None;
                for (block, &h) in parsed_ref.blocks.iter().zip(height_cache.heights.iter()) {
                    if target_byte <= block.byte_range.end {
                        found_y = Some(doc_y);
                        break;
                    }
                    doc_y += h;
                }
                let target_y = found_y.unwrap_or(doc_y);
                let est_total_h =
                    TOP_PADDING + height_cache.heights.iter().sum::<f32>() + BOTTOM_PADDING;
                let est_max_scroll = (est_total_h - viewport_h).max(0.0);
                scroll_y = (target_y - 24.0).clamp(0.0, est_max_scroll);
                tab.scroll_y = scroll_y;
            }

            // Virtualization prefetch margin above and below the viewport.
            let cull_margin = 240.0_f32;

            for (block_idx, block) in parsed_ref.blocks.iter().enumerate() {
                let block_focused = sel_range.start <= block.byte_range.end
                    && sel_range.end >= block.byte_range.start;
                let est_h = height_cache.heights[block_idx];
                let est_screen_top = viewport_top + cursor_y - scroll_y;
                let est_screen_bottom = est_screen_top + est_h;

                // Viewport virtualization fast path: skip shaping, highlighting, and math/mermaid
                // rendering for off-screen blocks that don't hold the active cursor/selection.
                if !block_focused
                    && (est_screen_bottom < viewport_top - cull_margin
                        || est_screen_top > viewport_bottom + cull_margin)
                {
                    cursor_y += est_h;
                    continue;
                }

                let block_start_y = cursor_y;

                match &block.kind {
                    VisualBlockKind::FrontMatter { entries } => {
                        cursor_y += 4.0;
                        if block_focused {
                            // Expanded: clickable collapse header + syntax-colored editable YAML source card.
                            let card_start_y = cursor_y;
                            let pad_x = 14.0;
                            let header_h = 26.0;
                            let inner_w = (content_width - pad_x * 2.0).max(120.0);
                            let header_sy = viewport_top + cursor_y - scroll_y;
                            cursor_y += header_h + 7.0;

                            let mut src_lines = Vec::new();
                            for li in block.line_range.clone() {
                                let line_range = buffer.line_content_range(li);
                                let line_text = buffer.slice(line_range.clone());
                                let is_delim = li == block.line_range.start
                                    || li + 1 == block.line_range.end;
                                let proj = project_line(
                                    &line_text,
                                    line_range.start,
                                    0,
                                    false,
                                    false,
                                    &[],
                                    sel_range.clone(),
                                    |_| None,
                                );
                                let runs = build_yaml_line_runs(
                                    &proj.display_text,
                                    is_delim,
                                    &theme,
                                );
                                let shaped_text = if proj.display_text.is_empty() {
                                    " ".to_string()
                                } else {
                                    proj.display_text.clone()
                                };
                                let wrapped = shape_single_line(
                                    window,
                                    &shaped_text,
                                    code_size,
                                    &runs,
                                    inner_w,
                                );
                                let h: f32 = wrapped.size(px(code_line_height)).height.into();
                                let sy = viewport_top + cursor_y - scroll_y;
                                let lb = Bounds::new(
                                    point(px(content_left + pad_x), px(sy)),
                                    size(px(inner_w), px(h)),
                                );
                                src_lines.push((lb, wrapped, proj));
                                cursor_y += h;
                            }
                            cursor_y += 10.0;
                            let card_h = cursor_y - card_start_y;
                            let card_sy = viewport_top + card_start_y - scroll_y;
                            if card_sy + card_h >= viewport_top - 60.0
                                && card_sy <= viewport_bottom + 60.0
                            {
                                background_items.push(PaintItem::Quad(quad(
                                    Bounds::new(
                                        point(px(content_left), px(card_sy)),
                                        size(px(content_width), px(card_h)),
                                    ),
                                    Corners::all(px(8.0)),
                                    theme.surface,
                                    Edges::all(px(1.0)),
                                    theme.accent.opacity(0.45),
                                    BorderStyle::Solid,
                                )));
                                background_items.push(PaintItem::Quad(fill(
                                    Bounds::new(
                                        point(px(content_left + 1.0), px(header_sy + header_h)),
                                        size(px(content_width - 2.0), px(1.0)),
                                    ),
                                    theme.border,
                                )));

                                let left_lbl = "▾  Metadata";
                                let left_run = vec![make_text_run(
                                    left_lbl.len(),
                                    PROSE_FONT,
                                    FontWeight::SEMIBOLD,
                                    FontStyle::Normal,
                                    theme.muted,
                                    None,
                                    None,
                                    None,
                                )];
                                let left_line = shape_single_line(
                                    window,
                                    left_lbl,
                                    11.5,
                                    &left_run,
                                    160.0,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: point(px(content_left + pad_x), px(header_sy + 4.0)),
                                    line_height: px(18.0),
                                    align: TextAlign::Left,
                                    bounds: None,
                                    wrapped: left_line,
                                });

                                let right_lbl = "Collapse";
                                let right_run = vec![make_text_run(
                                    right_lbl.len(),
                                    PROSE_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    theme.syntax_marker,
                                    None,
                                    None,
                                    None,
                                )];
                                let right_line = shape_single_line(
                                    window,
                                    right_lbl,
                                    11.0,
                                    &right_run,
                                    100.0,
                                );
                                let rw: f32 = right_line.width().into();
                                text_items.push(PaintItem::Line {
                                    origin: point(
                                        px(content_left + content_width - pad_x - rw),
                                        px(header_sy + 4.0),
                                    ),
                                    line_height: px(18.0),
                                    align: TextAlign::Left,
                                    bounds: None,
                                    wrapped: right_line,
                                });
                            }

                            // Clicking the expanded header collapses the capsule by moving the caret
                            // to the first character after the front-matter block.
                            let mut after_fm_byte = (block.byte_range.end + 1).min(buffer.len_bytes());
                            while after_fm_byte < buffer.len_bytes()
                                && buffer.slice(after_fm_byte..(after_fm_byte + 1)) == "\n"
                            {
                                after_fm_byte += 1;
                            }
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: Bounds::new(
                                    point(px(content_left), px(header_sy)),
                                    size(px(content_width), px(header_h)),
                                ),
                                target_byte: after_fm_byte,
                            });

                            for (lb, wrapped, proj) in src_lines {
                                let laid_out = LaidOutLine::plain(
                                    lb,
                                    px(code_line_height),
                                    wrapped.clone(),
                                    proj,
                                    Vec::new(),
                                    TextAlign::Left,
                                );
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: lb.origin,
                                    line_height: px(code_line_height),
                                    align: TextAlign::Left,
                                    bounds: Some(lb),
                                    wrapped,
                                });
                                snapshot.lines.push(laid_out);
                            }
                        } else {
                            // Default collapsed 1-line metadata capsule (unobtrusive, click to expand).
                            let capsule_h = 30.0;
                            let pad_x = 12.0;
                            let sy = viewport_top + cursor_y - scroll_y;
                            let capsule_bounds = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(capsule_h)),
                            );

                            if sy + capsule_h >= viewport_top - 60.0
                                && sy <= viewport_bottom + 60.0
                            {
                                background_items.push(PaintItem::Quad(quad(
                                    capsule_bounds,
                                    Corners::all(px(6.0)),
                                    theme.surface,
                                    Edges::all(px(1.0)),
                                    theme.border,
                                    BorderStyle::Solid,
                                )));

                                let badge = "▸  Metadata";
                                let badge_run = vec![make_text_run(
                                    badge.len(),
                                    PROSE_FONT,
                                    FontWeight::SEMIBOLD,
                                    FontStyle::Normal,
                                    theme.muted,
                                    None,
                                    None,
                                    None,
                                )];
                                let badge_shaped = window.text_system().shape_line(
                                    SharedString::from(badge),
                                    px(11.5),
                                    &badge_run,
                                    None,
                                );
                                let badge_w: f32 = badge_shaped.width.into();
                                text_items.push(PaintItem::ShapedSegment {
                                    origin: point(px(content_left + pad_x), px(sy + 6.0)),
                                    line_height: px(18.0),
                                    shaped: Arc::new(badge_shaped),
                                });

                                let count_label = match entries.len() {
                                    0 => "Empty".to_string(),
                                    1 => "1 field".to_string(),
                                    n => format!("{n} fields"),
                                };
                                let count_run = vec![make_text_run(
                                    count_label.len(),
                                    PROSE_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    theme.syntax_marker,
                                    None,
                                    None,
                                    None,
                                )];
                                let count_shaped = window.text_system().shape_line(
                                    SharedString::from(count_label),
                                    px(11.0),
                                    &count_run,
                                    None,
                                );
                                let count_w: f32 = count_shaped.width.into();
                                text_items.push(PaintItem::ShapedSegment {
                                    origin: point(
                                        px(content_left + content_width - pad_x - count_w),
                                        px(sy + 6.0),
                                    ),
                                    line_height: px(18.0),
                                    shaped: Arc::new(count_shaped),
                                });

                                let summary = front_matter_capsule_summary(entries);
                                if !summary.is_empty() {
                                    let sum_x = content_left + pad_x + badge_w + 10.0;
                                    let sum_max_w = (content_left + content_width - pad_x - count_w - 12.0 - sum_x).max(0.0);
                                    if sum_max_w > 40.0 {
                                        let prefix = format!("·  {summary}");
                                        let truncated = truncate_for_single_line(&prefix, (sum_max_w / 6.2) as usize);
                                        let sum_run = vec![make_text_run(
                                            truncated.len(),
                                            PROSE_FONT,
                                            FontWeight::NORMAL,
                                            FontStyle::Normal,
                                            theme.muted,
                                            None,
                                            None,
                                            None,
                                        )];
                                        let sum_shaped = window.text_system().shape_line(
                                            SharedString::from(truncated),
                                            px(11.5),
                                            &sum_run,
                                            None,
                                        );
                                        text_items.push(PaintItem::ShapedSegment {
                                            origin: point(px(sum_x), px(sy + 6.0)),
                                            line_height: px(18.0),
                                            shaped: Arc::new(sum_shaped),
                                        });
                                    }
                                }
                            }

                            let target_byte = if block.line_range.len() >= 2 {
                                buffer.line_content_range(block.line_range.start + 1).start
                            } else {
                                block.byte_range.start
                            };
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: capsule_bounds,
                                target_byte,
                            });
                            cursor_y += capsule_h;
                        }
                        cursor_y += 10.0;
                    }

                    VisualBlockKind::BlankLine => {
                        let line_idx = block.line_range.start;
                        let line_range = buffer.line_content_range(line_idx);
                        let screen_y = viewport_top + cursor_y - scroll_y;
                        let h = body_line_height * 0.85;

                        let proj = project_line(
                            "",
                            line_range.start,
                            0,
                            false,
                            false,
                            &[],
                            sel_range.clone(),
                            |_| None,
                        );
                        let wrapped = shape_single_line(
                            window,
                            " ",
                            base_size,
                            &[make_text_run(1, PROSE_FONT, FontWeight::NORMAL, FontStyle::Normal, theme.text, None, None, None)],
                            content_width,
                        );
                        let line_bounds = Bounds::new(
                            point(px(content_left), px(screen_y)),
                            size(px(content_width), px(h)),
                        );

                        let laid_out = LaidOutLine::plain(
                            line_bounds,
                            px(h),
                            wrapped,
                            proj,
                            Vec::new(),
                            TextAlign::Left,
                        );
                        if screen_y + h >= viewport_top - 40.0 && screen_y <= viewport_bottom + 40.0 {
                            paint_line_selection_and_caret(
                                &laid_out,
                                selection,
                                is_focused,
                                &find_matches,
                                active_match,
                                marked_range.as_ref(),
                                &theme,
                                &mut background_items,
                                &mut overlay_items,
                                &mut snapshot.caret_bounds,
                            );
                        }
                        snapshot.lines.push(laid_out);
                        cursor_y += h;
                    }

                    VisualBlockKind::TableOfContents => {
                        let line_idx = block.line_range.start;
                        let line_range = buffer.line_content_range(line_idx);
                        let line_text = buffer.slice(line_range.clone());
                        cursor_y += 10.0;

                        if block_focused {
                            let proj = project_line(
                                &line_text,
                                line_range.start,
                                0,
                                false,
                                false,
                                &[],
                                sel_range.clone(),
                                |_| None,
                            );
                            let runs = vec![make_text_run(
                                proj.display_text.len().max(1),
                                MONO_FONT,
                                FontWeight::SEMIBOLD,
                                FontStyle::Normal,
                                theme.accent,
                                None,
                                None,
                                None,
                            )];
                            let shaped_text = if proj.display_text.is_empty() {
                                " ".to_string()
                            } else {
                                proj.display_text.clone()
                            };
                            let wrapped = shape_single_line(
                                window,
                                &shaped_text,
                                code_size,
                                &runs,
                                content_width,
                            );
                            let h: f32 = wrapped.size(px(body_line_height)).height.into();
                            let sy = viewport_top + cursor_y - scroll_y;
                            let lb = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(h)),
                            );
                            let laid_out = LaidOutLine::plain(
                                lb,
                                px(body_line_height),
                                wrapped.clone(),
                                proj,
                                Vec::new(),
                                TextAlign::Left,
                            );
                            if sy + h >= viewport_top - 40.0 && sy <= viewport_bottom + 40.0 {
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: lb.origin,
                                    line_height: px(body_line_height),
                                    align: TextAlign::Left,
                                    bounds: Some(lb),
                                    wrapped,
                                });
                            }
                            snapshot.lines.push(laid_out);
                            cursor_y += h + 10.0;
                        } else {
                            // Unfocused: clean MarkText-style live Table of Contents card.
                            let h1_count = parsed_ref
                                .outline
                                .iter()
                                .filter(|item| item.level == 1)
                                .count();
                            let skip_first_h1 = h1_count == 1
                                && parsed_ref
                                    .outline
                                    .first()
                                    .is_some_and(|item| item.level == 1);
                            let toc_entries: Vec<_> = parsed_ref
                                .outline
                                .iter()
                                .enumerate()
                                .filter(|(idx, item)| {
                                    item.level <= 3 && !(*idx == 0 && skip_first_h1)
                                })
                                .map(|(_, item)| item)
                                .collect();
                            let min_level = toc_entries
                                .iter()
                                .map(|item| item.level)
                                .min()
                                .unwrap_or(1);

                            let pad_x = 16.0;
                            let pad_y = 12.0;
                            let title_h = 22.0;
                            let row_h = (base_size * 1.45).max(20.0);
                            let rows_count = toc_entries.len().max(1);
                            let card_h = pad_y * 2.0 + title_h + 4.0 + (rows_count as f32) * row_h;
                            let sy = viewport_top + cursor_y - scroll_y;
                            let card_bounds = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(card_h)),
                            );

                            if sy + card_h >= viewport_top - 60.0 && sy <= viewport_bottom + 60.0 {
                                background_items.push(PaintItem::Quad(quad(
                                    card_bounds,
                                    Corners::all(px(8.0)),
                                    theme.surface,
                                    Edges::all(px(1.0)),
                                    theme.border,
                                    BorderStyle::Solid,
                                )));

                                let header_label = "TABLE OF CONTENTS";
                                let header_run = vec![make_text_run(
                                    header_label.len(),
                                    PROSE_FONT,
                                    FontWeight::SEMIBOLD,
                                    FontStyle::Normal,
                                    theme.muted,
                                    None,
                                    None,
                                    None,
                                )];
                                let header_line = shape_single_line(
                                    window,
                                    header_label,
                                    11.0,
                                    &header_run,
                                    content_width - pad_x * 2.0,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: point(px(content_left + pad_x), px(sy + pad_y)),
                                    line_height: px(title_h),
                                    align: TextAlign::Left,
                                    bounds: None,
                                    wrapped: header_line,
                                });

                                let mut entry_y = sy + pad_y + title_h + 4.0;
                                if toc_entries.is_empty() {
                                    let empty_label = "No headings yet";
                                    let run = vec![make_text_run(
                                        empty_label.len(),
                                        PROSE_FONT,
                                        FontWeight::NORMAL,
                                        FontStyle::Italic,
                                        theme.syntax_marker,
                                        None,
                                        None,
                                        None,
                                    )];
                                    let line = shape_single_line(
                                        window,
                                        empty_label,
                                        base_size * 0.9,
                                        &run,
                                        content_width - pad_x * 2.0,
                                    );
                                    text_items.push(PaintItem::Line {
                                        origin: point(px(content_left + pad_x), px(entry_y)),
                                        line_height: px(row_h),
                                        align: TextAlign::Left,
                                        bounds: None,
                                        wrapped: line,
                                    });
                                } else {
                                    for item in toc_entries {
                                        let indent =
                                            (item.level.saturating_sub(min_level) as f32) * 16.0;
                                        let label = if item.title.is_empty() {
                                            "(Untitled)"
                                        } else {
                                            item.title.as_str()
                                        };
                                        let weight = if item.level == min_level {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        };
                                        let run = vec![make_text_run(
                                            label.len(),
                                            PROSE_FONT,
                                            weight,
                                            FontStyle::Normal,
                                            theme.text,
                                            None,
                                            None,
                                            None,
                                        )];
                                        let line = shape_single_line(
                                            window,
                                            label,
                                            base_size * 0.92,
                                            &run,
                                            (content_width - pad_x * 2.0 - indent).max(80.0),
                                        );
                                        text_items.push(PaintItem::Line {
                                            origin: point(
                                                px(content_left + pad_x + indent),
                                                px(entry_y),
                                            ),
                                            line_height: px(row_h),
                                            align: TextAlign::Left,
                                            bounds: None,
                                            wrapped: line,
                                        });
                                        entry_y += row_h;
                                    }
                                }
                            }

                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: card_bounds,
                                target_byte: line_range.start,
                            });
                            cursor_y += card_h + 10.0;
                        }
                    }

                    VisualBlockKind::ThematicBreak => {
                        let line_idx = block.line_range.start;
                        let line_range = buffer.line_content_range(line_idx);
                        let line_text = buffer.slice(line_range.clone());
                        cursor_y += 10.0;
                        let screen_y = viewport_top + cursor_y - scroll_y;
                        let h = body_line_height;

                        if block_focused {
                            let proj = project_line(
                                &line_text,
                                line_range.start,
                                0,
                                false,
                                false,
                                &[],
                                sel_range.clone(),
                                |_| None,
                            );
                            let runs = vec![make_text_run(
                                proj.display_text.len().max(1),
                                MONO_FONT,
                                FontWeight::NORMAL,
                                FontStyle::Normal,
                                theme.syntax_marker,
                                None,
                                None,
                                None,
                            )];
                            let shaped_text = if proj.display_text.is_empty() {
                                " ".to_string()
                            } else {
                                proj.display_text.clone()
                            };
                            let wrapped =
                                shape_single_line(window, &shaped_text, code_size, &runs, content_width);
                            let line_bounds = Bounds::new(
                                point(px(content_left), px(screen_y)),
                                size(px(content_width), px(h)),
                            );
                            let laid_out = LaidOutLine::plain(
                                line_bounds,
                                px(h),
                                wrapped.clone(),
                                proj,
                                Vec::new(),
                                TextAlign::Left,
                            );
                            if screen_y + h >= viewport_top - 40.0 && screen_y <= viewport_bottom + 40.0 {
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: line_bounds.origin,
                                    line_height: px(h),
                                    align: TextAlign::Left,
                                    bounds: Some(line_bounds),
                                    wrapped,
                                });
                            }
                            snapshot.lines.push(laid_out);
                        } else {
                            let hr_bounds = Bounds::new(
                                point(px(content_left), px(screen_y)),
                                size(px(content_width), px(h)),
                            );
                            if screen_y + h >= viewport_top - 40.0 && screen_y <= viewport_bottom + 40.0 {
                                background_items.push(PaintItem::Quad(fill(
                                    Bounds::new(
                                        point(px(content_left), px(screen_y + h * 0.5 - 1.0)),
                                        size(px(content_width), px(2.0)),
                                    ),
                                    theme.border,
                                )));
                            }
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: hr_bounds,
                                target_byte: line_range.start,
                            });
                        }
                        cursor_y += h + 10.0;
                    }

                    VisualBlockKind::Heading { level, prefix_len } => {
                        let line_idx = block.line_range.start;
                        let line_range = buffer.line_content_range(line_idx);
                        let line_text = buffer.slice(line_range.clone());
                        let font_size = theme.heading_font_size(base_size, *level);
                        let lh = font_size * 1.32;
                        let top_gap = match level {
                            1 => 20.0,
                            2 => 16.0,
                            3 => 12.0,
                            _ => 8.0,
                        };
                        let bottom_gap = if *level <= 2 { 10.0 } else { 6.0 };
                        cursor_y += top_gap;

                        let inlines = parsed_ref.inlines_in(line_range.clone());
                        let mut math_slots_rendered: HashMap<String, GpuiMathImage> = HashMap::new();
                        let lvl_idx = (*level as usize).min(6);
                        let h_nbsp = *heading_nbsp[lvl_idx]
                            .get_or_insert_with(|| measure_nbsp_width(window, font_size, theme.heading));

                        let proj = project_line(
                            &line_text,
                            line_range.start,
                            *prefix_len,
                            true,
                            false,
                            &inlines,
                            sel_range.clone(),
                            |latex| {
                                let opts = MathRenderOptions {
                                    font_size_px: font_size,
                                    color_rgb: theme.text_rgb,
                                    scale_factor,
                                    display_mode: false,
                                };
                                let img = get_or_render_gpui_math(
                                    &mut ws.math_cache,
                                    &mut ws.ui_math_images,
                                    latex,
                                    opts,
                                )?;
                                let slots = ((img.logical_width + 4.0) / h_nbsp).ceil().max(1.0) as usize;
                                math_slots_rendered.insert(latex.to_string(), img);
                                Some(slots)
                            },
                        );

                        let weight = if *level <= 2 {
                            FontWeight::BOLD
                        } else {
                            FontWeight::SEMIBOLD
                        };
                        let base_color = if *level == 6 {
                            theme.muted
                        } else {
                            theme.heading
                        };
                        let (shaped_text, runs) = build_runs_for_projection(
                            &proj,
                            PROSE_FONT,
                            weight,
                            base_color,
                            &theme,
                        );
                        let wrapped =
                            shape_single_line(window, &shaped_text, font_size, &runs, content_width);
                        let screen_y = viewport_top + cursor_y - scroll_y;
                        let inline_math_images = collect_inline_math_images(&proj, &math_slots_rendered);
                        let line_bounds = Bounds::new(
                            point(px(content_left), px(screen_y)),
                            size(px(content_width), px(lh)),
                        );
                        let laid_out = LaidOutLine::plain(
                            line_bounds,
                            px(lh),
                            wrapped,
                            proj,
                            inline_math_images,
                            TextAlign::Left,
                        );
                        let total_h = laid_out.total_height();

                        if screen_y + total_h >= viewport_top - 60.0
                            && screen_y <= viewport_bottom + 60.0
                        {
                            paint_line_selection_and_caret(
                                &laid_out,
                                selection,
                                is_focused,
                                &find_matches,
                                active_match,
                                marked_range.as_ref(),
                                &theme,
                                &mut background_items,
                                &mut overlay_items,
                                &mut snapshot.caret_bounds,
                            );
                            paint_laid_out_line_text(
                                window,
                                &laid_out,
                                font_size,
                                &runs,
                                base_color,
                                &theme,
                                &mut background_items,
                                &mut text_items,
                            );
                            paint_inline_math_slots(&laid_out, &mut overlay_items);
                            if *level <= 2 {
                                background_items.push(PaintItem::Quad(fill(
                                    Bounds::new(
                                        point(px(content_left), px(screen_y + total_h + 4.0)),
                                        size(px(content_width), px(1.0)),
                                    ),
                                    theme.divider,
                                )));
                            }
                        }

                        register_link_hitboxes(&laid_out, &mut snapshot.hit_regions);
                        snapshot.lines.push(laid_out);
                        cursor_y += total_h + bottom_gap;
                    }

                    VisualBlockKind::Paragraph
                    | VisualBlockKind::BlockQuote { .. }
                    | VisualBlockKind::ListItem { .. }
                    | VisualBlockKind::ListContinuation { .. }
                    | VisualBlockKind::FootnoteDef { .. } => {
                        let inlines = parsed_ref.inlines_in(block.byte_range.clone());

                        let (indent_px, first_prefix_len, always_hide_first, text_color, justify) =
                            match &block.kind {
                                VisualBlockKind::BlockQuote { depth, prefix_len } => (
                                    (*depth as f32) * 18.0,
                                    *prefix_len,
                                    true,
                                    theme.blockquote_text,
                                    true,
                                ),
                                VisualBlockKind::ListItem {
                                    depth, prefix_len, ..
                                }
                                | VisualBlockKind::ListContinuation { depth, prefix_len } => (
                                    26.0 + (*depth as f32) * 22.0,
                                    *prefix_len,
                                    true,
                                    theme.text,
                                    true,
                                ),
                                VisualBlockKind::FootnoteDef { prefix_len, .. } => {
                                    (24.0, *prefix_len, false, theme.muted, false)
                                }
                                _ => (0.0, 0, false, theme.text, true),
                            };

                        let avail_width = (content_width - indent_px).max(120.0);
                        let mut math_slots_rendered: HashMap<String, GpuiMathImage> = HashMap::new();

                        // Collect every physical line covered by this reflowable prose block.
                        let raw_lines: Vec<(usize, String)> = block
                            .line_range
                            .clone()
                            .map(|li| {
                                let lr = buffer.line_content_range(li);
                                (lr.start, buffer.slice(lr))
                            })
                            .collect();
                        let is_blockquote = matches!(block.kind, VisualBlockKind::BlockQuote { .. });
                        let prose_lines: Vec<ProseSourceLine<'_>> = raw_lines
                            .iter()
                            .enumerate()
                            .map(|(idx, (start_byte, text))| {
                                let (prefix_len, always_hide_prefix) = if idx == 0 {
                                    (first_prefix_len, always_hide_first)
                                } else if is_blockquote {
                                    (blockquote_prefix_len(text), true)
                                } else {
                                    (0, false)
                                };
                                ProseSourceLine {
                                    text: text.as_str(),
                                    start_byte: *start_byte,
                                    prefix_len,
                                    always_hide_prefix,
                                }
                            })
                            .collect();

                        let segments = project_prose_block(
                            &prose_lines,
                            &inlines,
                            sel_range.clone(),
                            |latex| {
                                let opts = MathRenderOptions {
                                    font_size_px: base_size,
                                    color_rgb: theme.text_rgb,
                                    scale_factor,
                                    display_mode: false,
                                };
                                let img = get_or_render_gpui_math(
                                    &mut ws.math_cache,
                                    &mut ws.ui_math_images,
                                    latex,
                                    opts,
                                )?;
                                let slots =
                                    ((img.logical_width + 4.0) / nbsp_width).ceil().max(1.0) as usize;
                                math_slots_rendered.insert(latex.to_string(), img);
                                Some(slots)
                            },
                        );

                        let block_top_screen_y = viewport_top + cursor_y - scroll_y;
                        let mut block_total_h = 0.0_f32;
                        let mut first_row_h: Option<f32> = None;

                        for proj in segments {
                            let (shaped_text, runs) = build_runs_for_projection(
                                &proj,
                                PROSE_FONT,
                                FontWeight::NORMAL,
                                text_color,
                                &theme,
                            );
                            let wrapped = shape_single_line(
                                window,
                                &shaped_text,
                                base_size,
                                &runs,
                                avail_width,
                            );
                            let inline_math_images =
                                collect_inline_math_images(&proj, &math_slots_rendered);
                            let (mut rows, custom_wraps) = build_visual_rows(
                                window,
                                &wrapped,
                                &proj,
                                base_size,
                                &runs,
                                avail_width,
                                space_width,
                                justify,
                            );
                            let seg_h =
                                apply_row_heights(&mut rows, body_line_height, &inline_math_images);
                            if first_row_h.is_none() {
                                first_row_h = rows.first().map(|r| r.height);
                            }
                            let seg_screen_y = viewport_top + cursor_y - scroll_y;
                            let line_bounds = Bounds::new(
                                point(px(content_left + indent_px), px(seg_screen_y)),
                                size(px(avail_width), px(seg_h)),
                            );
                            let laid_out = LaidOutLine {
                                bounds: line_bounds,
                                line_height: px(body_line_height),
                                wrapped,
                                projection: proj,
                                inline_math_images,
                                text_align: TextAlign::Left,
                                rows,
                                custom_wraps,
                            };

                            if seg_screen_y + seg_h >= viewport_top - 60.0
                                && seg_screen_y <= viewport_bottom + 60.0
                            {
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                paint_laid_out_line_text(
                                    window,
                                    &laid_out,
                                    base_size,
                                    &runs,
                                    text_color,
                                    &theme,
                                    &mut background_items,
                                    &mut text_items,
                                );
                                paint_inline_math_slots(&laid_out, &mut overlay_items);
                            }

                            register_link_hitboxes(&laid_out, &mut snapshot.hit_regions);
                            snapshot.lines.push(laid_out);
                            cursor_y += seg_h;
                            block_total_h += seg_h;
                        }

                        // Draw block-level decorations once across the full reflowed block.
                        if block_top_screen_y + block_total_h >= viewport_top - 60.0
                            && block_top_screen_y <= viewport_bottom + 60.0
                        {
                            let screen_y = block_top_screen_y;
                            let marker_row_h = first_row_h.unwrap_or(body_line_height);
                            let total_h = block_total_h.max(body_line_height);
                            match &block.kind {
                                VisualBlockKind::BlockQuote { depth, .. } => {
                                    for d in 0..*depth {
                                        let bar_x = content_left + (d as f32) * 18.0 + 4.0;
                                        background_items.push(PaintItem::Quad(
                                            fill(
                                                Bounds::new(
                                                    point(px(bar_x), px(screen_y + 2.0)),
                                                    size(px(3.0), px(total_h - 4.0)),
                                                ),
                                                theme.blockquote_bar,
                                            )
                                            .corner_radii(px(1.5)),
                                        ));
                                    }
                                }
                                VisualBlockKind::ListItem {
                                    ordered,
                                    number,
                                    depth,
                                    task,
                                    checkbox_byte,
                                    ..
                                } => {
                                    let marker_x = content_left + (*depth as f32) * 22.0 + 4.0;
                                    if let Some(checked) = task {
                                        let box_size = 15.0;
                                        let box_y = screen_y + (marker_row_h - box_size) * 0.5;
                                        let cb_bounds = Bounds::new(
                                            point(px(marker_x), px(box_y)),
                                            size(px(box_size), px(box_size)),
                                        );
                                        if *checked {
                                            background_items.push(PaintItem::Quad(
                                                quad(
                                                    cb_bounds,
                                                    Corners::all(px(3.5)),
                                                    theme.accent,
                                                    Edges::all(px(1.0)),
                                                    theme.accent,
                                                    BorderStyle::Solid,
                                                ),
                                            ));
                                            let check_run = vec![make_text_run(
                                                "✓".len(),
                                                PROSE_FONT,
                                                FontWeight::BOLD,
                                                FontStyle::Normal,
                                                theme.checkbox_check,
                                                None,
                                                None,
                                                None,
                                            )];
                                            let check_line = shape_single_line(
                                                window,
                                                "✓",
                                                11.0,
                                                &check_run,
                                                box_size,
                                            );
                                            overlay_items.push(PaintItem::Line {
                                                origin: point(px(marker_x + 2.5), px(box_y - 0.5)),
                                                line_height: px(box_size),
                                                align: TextAlign::Left,
                                                bounds: None,
                                                wrapped: check_line,
                                            });
                                        } else {
                                            background_items.push(PaintItem::Quad(
                                                quad(
                                                    cb_bounds,
                                                    Corners::all(px(3.5)),
                                                    theme.bg,
                                                    Edges::all(px(1.5)),
                                                    theme.muted,
                                                    BorderStyle::Solid,
                                                ),
                                            ));
                                        }
                                        if let Some(cb_byte) = checkbox_byte {
                                            snapshot.hit_regions.push(HitRegion::Checkbox {
                                                bounds: cb_bounds,
                                                bracket_byte: *cb_byte,
                                            });
                                        }
                                    } else if *ordered {
                                        let label = format!("{}.", number.unwrap_or(1));
                                        let run = vec![make_text_run(
                                            label.len(),
                                            PROSE_FONT,
                                            FontWeight::SEMIBOLD,
                                            FontStyle::Normal,
                                            theme.muted,
                                            None,
                                            None,
                                            None,
                                        )];
                                        let num_line = shape_single_line(
                                            window,
                                            &label,
                                            base_size * 0.92,
                                            &run,
                                            24.0,
                                        );
                                        text_items.push(PaintItem::Line {
                                            origin: point(
                                                px(marker_x - 2.0),
                                                px(screen_y + (marker_row_h - body_line_height) * 0.5),
                                            ),
                                            line_height: px(body_line_height),
                                            align: TextAlign::Left,
                                            bounds: None,
                                            wrapped: num_line,
                                        });
                                    } else {
                                        // Crisp circular bullet dot.
                                        let dot = 5.5;
                                        let dot_y = screen_y + (marker_row_h - dot) * 0.5;
                                        let dot_bounds = Bounds::new(
                                            point(px(marker_x + 6.0), px(dot_y)),
                                            size(px(dot), px(dot)),
                                        );
                                        if *depth == 0 {
                                            background_items.push(PaintItem::Quad(
                                                fill(dot_bounds, theme.muted)
                                                    .corner_radii(px(dot * 0.5)),
                                            ));
                                        } else {
                                            background_items.push(PaintItem::Quad(quad(
                                                dot_bounds,
                                                Corners::all(px(dot * 0.5)),
                                                theme.bg,
                                                Edges::all(px(1.25)),
                                                theme.muted,
                                                BorderStyle::Solid,
                                            )));
                                        }
                                    }
                                }
                                VisualBlockKind::FootnoteDef { label, .. } => {
                                    let badge = format!("[{label}]");
                                    let run = vec![make_text_run(
                                        badge.len(),
                                        MONO_FONT,
                                        FontWeight::SEMIBOLD,
                                        FontStyle::Normal,
                                        theme.accent,
                                        None,
                                        None,
                                        None,
                                    )];
                                    let badge_line = shape_single_line(
                                        window,
                                        &badge,
                                        base_size * 0.78,
                                        &run,
                                        24.0,
                                    );
                                    text_items.push(PaintItem::Line {
                                        origin: point(px(content_left), px(screen_y + 1.0)),
                                        line_height: px(body_line_height),
                                        align: TextAlign::Left,
                                        bounds: None,
                                        wrapped: badge_line,
                                    });
                                }
                                _ => {}
                            }
                        }

                        cursor_y += 3.0;
                    }

                    VisualBlockKind::CodeBlock {
                        lang,
                        content_lines,
                    } => {
                        cursor_y += 8.0;
                        let card_pad_x = 16.0;
                        let card_pad_y = 12.0;
                        let card_start_y = cursor_y;
                        let inner_width = (content_width - card_pad_x * 2.0).max(120.0);

                        // Highlight body lines with syntect.
                        let body_strings: Vec<String> = content_lines
                            .clone()
                            .map(|li| buffer.line_text(li))
                            .collect();
                        let highlights = SyntaxHighlighter::global().highlight_lines(
                            lang.as_deref(),
                            &body_strings,
                            theme.mode.is_dark(),
                        );

                        // Decide which lines to display: show fence lines when focused,
                        // hide fence lines (keeping clean code card) when unfocused.
                        let visible_lines: Range<usize> = if block_focused {
                            block.line_range.clone()
                        } else if !content_lines.is_empty() {
                            content_lines.clone()
                        } else {
                            block.line_range.clone()
                        };

                        cursor_y += card_pad_y;

                        // Reserve badge top space if language tag is present.
                        let lang_label = lang.clone().unwrap_or_default();

                        let mut card_laid_out = Vec::new();
                        for li in visible_lines {
                            let line_range = buffer.line_content_range(li);
                            let line_text = buffer.slice(line_range.clone());
                            let is_fence = li < content_lines.start || li >= content_lines.end;

                            let proj = project_line(
                                &line_text,
                                line_range.start,
                                0,
                                false,
                                false,
                                &[],
                                sel_range.clone(),
                                |_| None,
                            );
                            let runs = if is_fence {
                                vec![make_text_run(
                                    proj.display_text.len().max(1),
                                    MONO_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    theme.syntax_marker,
                                    None,
                                    None,
                                    None,
                                )]
                            } else {
                                let rel = li - content_lines.start;
                                if let Some(spans) = highlights.get(rel)
                                    && !spans.is_empty()
                                {
                                    build_highlight_runs(&proj.display_text, spans, theme.code_text)
                                } else {
                                    vec![make_text_run(
                                        proj.display_text.len().max(1),
                                        MONO_FONT,
                                        FontWeight::NORMAL,
                                        FontStyle::Normal,
                                        theme.code_text,
                                        None,
                                        None,
                                        None,
                                    )]
                                }
                            };
                            let shaped_text = if proj.display_text.is_empty() {
                                " ".to_string()
                            } else {
                                proj.display_text.clone()
                            };
                            let wrapped = shape_single_line(
                                window,
                                &shaped_text,
                                code_size,
                                &runs,
                                inner_width,
                            );
                            let h: f32 = wrapped.size(px(code_line_height)).height.into();
                            let screen_y = viewport_top + cursor_y - scroll_y;
                            let line_bounds = Bounds::new(
                                point(px(content_left + card_pad_x), px(screen_y)),
                                size(px(inner_width), px(h)),
                            );
                            card_laid_out.push((line_bounds, wrapped, proj));
                            cursor_y += h;
                        }

                        cursor_y += card_pad_y;
                        let card_h = cursor_y - card_start_y;
                        let card_screen_y = viewport_top + card_start_y - scroll_y;

                        if card_screen_y + card_h >= viewport_top - 60.0
                            && card_screen_y <= viewport_bottom + 60.0
                        {
                            background_items.push(PaintItem::Quad(quad(
                                Bounds::new(
                                    point(px(content_left), px(card_screen_y)),
                                    size(px(content_width), px(card_h)),
                                ),
                                Corners::all(px(8.0)),
                                theme.surface,
                                Edges::all(px(1.0)),
                                theme.border,
                                BorderStyle::Solid,
                            )));

                            if !lang_label.is_empty() {
                                let badge_run = vec![make_text_run(
                                    lang_label.len(),
                                    MONO_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    theme.muted,
                                    None,
                                    None,
                                    None,
                                )];
                                let badge = shape_single_line(
                                    window,
                                    &lang_label,
                                    11.0,
                                    &badge_run,
                                    120.0,
                                );
                                let bw: f32 = badge.width().into();
                                text_items.push(PaintItem::Line {
                                    origin: point(
                                        px(content_left + content_width - bw - 12.0),
                                        px(card_screen_y + 6.0),
                                    ),
                                    line_height: px(16.0),
                                    align: TextAlign::Left,
                                    bounds: None,
                                    wrapped: badge,
                                });
                            }
                        }

                        for (line_bounds, wrapped, proj) in card_laid_out {
                            let sy: f32 = line_bounds.top().into();
                            let sh: f32 = line_bounds.size.height.into();
                            let laid_out = LaidOutLine::plain(
                                line_bounds,
                                px(code_line_height),
                                wrapped.clone(),
                                proj,
                                Vec::new(),
                                TextAlign::Left,
                            );
                            if sy + sh >= viewport_top - 60.0 && sy <= viewport_bottom + 60.0 {
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: line_bounds.origin,
                                    line_height: px(code_line_height),
                                    align: TextAlign::Left,
                                    bounds: Some(line_bounds),
                                    wrapped,
                                });
                            }
                            snapshot.lines.push(laid_out);
                        }

                        cursor_y += 10.0;
                    }

                    VisualBlockKind::Mermaid {
                        source,
                        content_lines,
                    } => {
                        cursor_y += 10.0;
                        let diagram_opts = MermaidRenderOptions {
                            dark_mode: theme.mode.is_dark(),
                            scale_factor,
                        };
                        let rendered_res = get_or_render_gpui_mermaid_result(
                            &mut ws.mermaid_cache,
                            &mut ws.ui_mermaid_images,
                            source,
                            diagram_opts,
                        );

                        let max_diagram_w = (content_width - 28.0).max(120.0);
                        let max_diagram_h = if block_focused { 460.0_f32 } else { 780.0_f32 };
                        let err_msg_wrapped = rendered_res.as_ref().err().map(|diag| {
                            let msg = format!("Mermaid error: {}", diag.message);
                            let run = vec![make_text_run(
                                msg.len(),
                                PROSE_FONT,
                                FontWeight::SEMIBOLD,
                                FontStyle::Normal,
                                theme.math_error,
                                None,
                                None,
                                None,
                            )];
                            shape_single_line(window, &msg, 12.0, &run, max_diagram_w)
                        });
                        let preview_h = match &rendered_res {
                            Ok(img) => {
                                let scale = (max_diagram_w / img.logical_width.max(1.0))
                                    .min(max_diagram_h / img.logical_height.max(1.0))
                                    .min(1.0);
                                (img.logical_height * scale).max(40.0) + 28.0
                            }
                            Err(_) => {
                                let eh: f32 = err_msg_wrapped
                                    .as_ref()
                                    .map(|w| f32::from(w.size(px(17.0)).height))
                                    .unwrap_or(18.0);
                                eh + 20.0
                            }
                        };

                        if block_focused {
                            // Focused: editable Mermaid source on top + live rendered diagram preview below!
                            let card_start_y = cursor_y;
                            let pad_x = 14.0;
                            let inner_w = (content_width - pad_x * 2.0).max(120.0);
                            let err_line_1based = rendered_res.as_ref().err().and_then(|d| d.line);
                            cursor_y += 10.0;

                            let mut src_lines = Vec::new();
                            for li in block.line_range.clone() {
                                let line_range = buffer.line_content_range(li);
                                let line_text = buffer.slice(line_range.clone());
                                let is_fence = li < content_lines.start || li >= content_lines.end;
                                let is_err_line = !is_fence
                                    && err_line_1based
                                        .is_some_and(|el| li == content_lines.start + el - 1);
                                let proj = project_line(
                                    &line_text,
                                    line_range.start,
                                    0,
                                    false,
                                    false,
                                    &[],
                                    sel_range.clone(),
                                    |_| None,
                                );
                                let color = if is_fence {
                                    theme.syntax_marker
                                } else if is_err_line {
                                    theme.math_error
                                } else {
                                    theme.code_text
                                };
                                let bg = if is_err_line {
                                    Some(theme.math_error.opacity(0.14))
                                } else {
                                    None
                                };
                                let runs = vec![make_text_run(
                                    proj.display_text.len().max(1),
                                    MONO_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    color,
                                    bg,
                                    None,
                                    None,
                                )];
                                let shaped_text = if proj.display_text.is_empty() {
                                    " ".to_string()
                                } else {
                                    proj.display_text.clone()
                                };
                                let wrapped = shape_single_line(
                                    window,
                                    &shaped_text,
                                    code_size,
                                    &runs,
                                    inner_w,
                                );
                                let h: f32 = wrapped.size(px(code_line_height)).height.into();
                                let sy = viewport_top + cursor_y - scroll_y;
                                let lb = Bounds::new(
                                    point(px(content_left + pad_x), px(sy)),
                                    size(px(inner_w), px(h)),
                                );
                                src_lines.push((lb, wrapped, proj));
                                cursor_y += h;
                            }

                            let divider_y = cursor_y + 8.0;
                            cursor_y = divider_y + 6.0;
                            let preview_top_y = cursor_y;
                            cursor_y += preview_h + 6.0;

                            let card_h = cursor_y - card_start_y;
                            let card_sy = viewport_top + card_start_y - scroll_y;

                            if card_sy + card_h >= viewport_top - 60.0
                                && card_sy <= viewport_bottom + 60.0
                            {
                                background_items.push(PaintItem::Quad(quad(
                                    Bounds::new(
                                        point(px(content_left), px(card_sy)),
                                        size(px(content_width), px(card_h)),
                                    ),
                                    Corners::all(px(8.0)),
                                    theme.surface,
                                    Edges::all(px(1.0)),
                                    theme.accent.opacity(0.45),
                                    BorderStyle::Solid,
                                )));
                                background_items.push(PaintItem::Quad(fill(
                                    Bounds::new(
                                        point(
                                            px(content_left + 1.0),
                                            px(viewport_top + divider_y - scroll_y),
                                        ),
                                        size(px(content_width - 2.0), px(1.0)),
                                    ),
                                    theme.border,
                                )));
                                paint_diagram_preview(
                                    window,
                                    &rendered_res,
                                    content_left + 14.0,
                                    viewport_top + preview_top_y - scroll_y,
                                    max_diagram_w,
                                    preview_h,
                                    &theme,
                                    &mut overlay_items,
                                    &mut text_items,
                                );
                            }

                            for (lb, wrapped, proj) in src_lines {
                                let laid_out = LaidOutLine::plain(
                                    lb,
                                    px(code_line_height),
                                    wrapped.clone(),
                                    proj,
                                    Vec::new(),
                                    TextAlign::Left,
                                );
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: lb.origin,
                                    line_height: px(code_line_height),
                                    align: TextAlign::Left,
                                    bounds: Some(lb),
                                    wrapped,
                                });
                                snapshot.lines.push(laid_out);
                            }
                        } else if let Err(diag) = &rendered_res {
                            // Unfocused Mermaid error: styled card showing error + raw source (with offending line highlighted).
                            let sy = viewport_top + cursor_y - scroll_y;
                            let card_h = paint_mermaid_error_card(
                                window,
                                source,
                                diag,
                                content_left,
                                sy,
                                content_width,
                                code_size,
                                code_line_height,
                                viewport_top,
                                viewport_bottom,
                                &theme,
                                &mut background_items,
                                &mut text_items,
                            );
                            let card_bounds = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(card_h)),
                            );
                            let target_byte = if !content_lines.is_empty() {
                                buffer.line_content_range(content_lines.start).start
                            } else {
                                block.byte_range.start
                            };
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: card_bounds,
                                target_byte,
                            });
                            cursor_y += card_h;
                        } else {
                            // Unfocused: crisp centered Mermaid diagram inside a subtle bordered card.
                            let sy = viewport_top + cursor_y - scroll_y;
                            let card_bounds = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(preview_h)),
                            );
                            if sy + preview_h >= viewport_top - 60.0 && sy <= viewport_bottom + 60.0
                            {
                                background_items.push(PaintItem::Quad(quad(
                                    card_bounds,
                                    Corners::all(px(8.0)),
                                    theme.bg,
                                    Edges::all(px(1.0)),
                                    theme.border,
                                    BorderStyle::Solid,
                                )));
                                paint_diagram_preview(
                                    window,
                                    &rendered_res,
                                    content_left + 14.0,
                                    sy,
                                    max_diagram_w,
                                    preview_h,
                                    &theme,
                                    &mut overlay_items,
                                    &mut text_items,
                                );
                            }
                            let target_byte = if !content_lines.is_empty() {
                                buffer.line_content_range(content_lines.start).start
                            } else {
                                block.byte_range.start
                            };
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: card_bounds,
                                target_byte,
                            });
                            cursor_y += preview_h;
                        }
                        cursor_y += 10.0;
                    }

                    VisualBlockKind::DisplayMath { latex } => {
                        cursor_y += 10.0;
                        let math_opts = MathRenderOptions {
                            font_size_px: base_size * 1.15,
                            color_rgb: theme.text_rgb,
                            scale_factor,
                            display_mode: true,
                        };
                        let rendered_res = get_or_render_gpui_math_result(
                            &mut ws.math_cache,
                            &mut ws.ui_math_images,
                            latex,
                            math_opts,
                        );

                        let err_msg_wrapped = rendered_res.as_ref().err().map(|diag| {
                            let msg = format!("Math error: {}", diag.message);
                            let run = vec![make_text_run(
                                msg.len(),
                                PROSE_FONT,
                                FontWeight::SEMIBOLD,
                                FontStyle::Normal,
                                theme.math_error,
                                None,
                                None,
                                None,
                            )];
                            shape_single_line(window, &msg, 12.0, &run, (content_width - 28.0).max(120.0))
                        });
                        let preview_h = match &rendered_res {
                            Ok(img) => img.logical_height.max(24.0) + 20.0,
                            Err(_) => {
                                let eh: f32 = err_msg_wrapped
                                    .as_ref()
                                    .map(|w| f32::from(w.size(px(17.0)).height))
                                    .unwrap_or(18.0);
                                eh + 18.0
                            }
                        };

                        if block_focused {
                            // MarkText-style split card: editable LaTeX source on top + live Typst preview below!
                            let card_start_y = cursor_y;
                            let pad_x = 14.0;
                            let inner_w = (content_width - pad_x * 2.0).max(120.0);
                            let err_token: Option<&str> = rendered_res
                                .as_ref()
                                .err()
                                .and_then(|d| d.latex_span.as_ref())
                                .and_then(|r| latex.get(r.clone()));
                            cursor_y += 10.0;

                            let mut src_lines = Vec::new();
                            for li in block.line_range.clone() {
                                let line_range = buffer.line_content_range(li);
                                let line_text = buffer.slice(line_range.clone());
                                let is_delim = line_text.trim() == "$$";
                                let proj = project_line(
                                    &line_text,
                                    line_range.start,
                                    0,
                                    false,
                                    false,
                                    &[],
                                    sel_range.clone(),
                                    |_| None,
                                );
                                let color = if is_delim {
                                    theme.syntax_marker
                                } else {
                                    theme.code_text
                                };
                                let line_highlight = if !is_delim {
                                    err_token.and_then(|tok| {
                                        proj.display_text
                                            .find(tok)
                                            .map(|pos| pos..(pos + tok.len()))
                                    })
                                } else {
                                    None
                                };
                                let runs = build_mono_highlight_runs(
                                    &proj.display_text,
                                    color,
                                    line_highlight,
                                    &theme,
                                );
                                let shaped_text = if proj.display_text.is_empty() {
                                    " ".to_string()
                                } else {
                                    proj.display_text.clone()
                                };
                                let wrapped = shape_single_line(
                                    window,
                                    &shaped_text,
                                    code_size,
                                    &runs,
                                    inner_w,
                                );
                                let h: f32 = wrapped.size(px(code_line_height)).height.into();
                                let sy = viewport_top + cursor_y - scroll_y;
                                let lb = Bounds::new(
                                    point(px(content_left + pad_x), px(sy)),
                                    size(px(inner_w), px(h)),
                                );
                                src_lines.push((lb, wrapped, proj));
                                cursor_y += h;
                            }

                            let divider_y = cursor_y + 8.0;
                            cursor_y = divider_y + 6.0;
                            let preview_top_y = cursor_y;
                            cursor_y += preview_h + 6.0;

                            let card_h = cursor_y - card_start_y;
                            let card_sy = viewport_top + card_start_y - scroll_y;

                            if card_sy + card_h >= viewport_top - 60.0
                                && card_sy <= viewport_bottom + 60.0
                            {
                                background_items.push(PaintItem::Quad(quad(
                                    Bounds::new(
                                        point(px(content_left), px(card_sy)),
                                        size(px(content_width), px(card_h)),
                                    ),
                                    Corners::all(px(8.0)),
                                    theme.surface,
                                    Edges::all(px(1.0)),
                                    theme.accent.opacity(0.45),
                                    BorderStyle::Solid,
                                )));
                                background_items.push(PaintItem::Quad(fill(
                                    Bounds::new(
                                        point(
                                            px(content_left + 1.0),
                                            px(viewport_top + divider_y - scroll_y),
                                        ),
                                        size(px(content_width - 2.0), px(1.0)),
                                    ),
                                    theme.border,
                                )));
                                paint_math_preview(
                                    window,
                                    &rendered_res,
                                    content_left,
                                    viewport_top + preview_top_y - scroll_y,
                                    content_width,
                                    preview_h,
                                    &theme,
                                    &mut overlay_items,
                                    &mut text_items,
                                );
                            }

                            for (lb, wrapped, proj) in src_lines {
                                let laid_out = LaidOutLine::plain(
                                    lb,
                                    px(code_line_height),
                                    wrapped.clone(),
                                    proj,
                                    Vec::new(),
                                    TextAlign::Left,
                                );
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: lb.origin,
                                    line_height: px(code_line_height),
                                    align: TextAlign::Left,
                                    bounds: Some(lb),
                                    wrapped,
                                });
                                snapshot.lines.push(laid_out);
                            }
                        } else if let Err(diag) = &rendered_res {
                            // Unfocused Display Math error: clean red-tinted card with error header
                            // and raw LaTeX formula (highlighting the offending span when localized).
                            let sy = viewport_top + cursor_y - scroll_y;
                            let card_h = paint_math_error_card(
                                window,
                                latex,
                                diag,
                                content_left,
                                sy,
                                content_width,
                                code_size,
                                code_line_height,
                                viewport_top,
                                viewport_bottom,
                                &theme,
                                &mut background_items,
                                &mut text_items,
                            );
                            let card_bounds = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(card_h)),
                            );
                            let target_byte = if block.line_range.len() >= 2 {
                                buffer.line_content_range(block.line_range.start + 1).start
                            } else {
                                block.byte_range.start
                            };
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: card_bounds,
                                target_byte,
                            });
                            cursor_y += card_h;
                        } else {
                            // Unfocused: centered publication-grade Typst equation!
                            let sy = viewport_top + cursor_y - scroll_y;
                            let math_bounds = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(preview_h)),
                            );
                            if sy + preview_h >= viewport_top - 60.0 && sy <= viewport_bottom + 60.0
                            {
                                paint_math_preview(
                                    window,
                                    &rendered_res,
                                    content_left,
                                    sy,
                                    content_width,
                                    preview_h,
                                    &theme,
                                    &mut overlay_items,
                                    &mut text_items,
                                );
                            }
                            let target_byte = if block.line_range.len() >= 2 {
                                buffer.line_content_range(block.line_range.start + 1).start
                            } else {
                                block.byte_range.start
                            };
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: math_bounds,
                                target_byte,
                            });
                            cursor_y += preview_h;
                        }
                        cursor_y += 10.0;
                    }

                    VisualBlockKind::Table { alignments, rows } => {
                        cursor_y += 10.0;
                        let active_table_loc = if block_focused {
                            locate_in_table(buffer, parsed_ref, caret_byte).map(|(_, loc)| loc)
                        } else {
                            None
                        };
                        let show_source = block_focused && ws.table_source_mode;

                        // Compact floating table toolbar directly above the focused table.
                        if block_focused {
                            let bar_h = 28.0;
                            let bar_sy = viewport_top + cursor_y - scroll_y;
                            if bar_sy + bar_h >= viewport_top - 40.0
                                && bar_sy <= viewport_bottom + 40.0
                            {
                                paint_table_toolbar(
                                    window,
                                    content_left,
                                    bar_sy,
                                    content_width,
                                    bar_h,
                                    active_table_loc.as_ref(),
                                    show_source,
                                    ws.hovered_table_action,
                                    &theme,
                                    &mut background_items,
                                    &mut text_items,
                                    &mut snapshot.hit_regions,
                                );
                            }
                            cursor_y += bar_h + 6.0;
                        }

                        if show_source {
                            // Source mode: monospace editable pipe rows + live rendered preview below.
                            let card_start_y = cursor_y;
                            let pad_x = 14.0;
                            let inner_w = (content_width - pad_x * 2.0).max(120.0);
                            cursor_y += 10.0;

                            let mut src_lines = Vec::new();
                            for li in block.line_range.clone() {
                                let line_range = buffer.line_content_range(li);
                                let line_text = buffer.slice(line_range.clone());
                                let proj = project_line(
                                    &line_text,
                                    line_range.start,
                                    0,
                                    false,
                                    false,
                                    &[],
                                    sel_range.clone(),
                                    |_| None,
                                );
                                let runs = vec![make_text_run(
                                    proj.display_text.len().max(1),
                                    MONO_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    theme.code_text,
                                    None,
                                    None,
                                    None,
                                )];
                                let shaped_text = if proj.display_text.is_empty() {
                                    " ".to_string()
                                } else {
                                    proj.display_text.clone()
                                };
                                let wrapped = shape_single_line(
                                    window,
                                    &shaped_text,
                                    code_size,
                                    &runs,
                                    inner_w,
                                );
                                let h: f32 = wrapped.size(px(code_line_height)).height.into();
                                let sy = viewport_top + cursor_y - scroll_y;
                                let lb = Bounds::new(
                                    point(px(content_left + pad_x), px(sy)),
                                    size(px(inner_w), px(h)),
                                );
                                src_lines.push((lb, wrapped, proj));
                                cursor_y += h;
                            }
                            cursor_y += 10.0;
                            let src_card_h = cursor_y - card_start_y;
                            let card_sy = viewport_top + card_start_y - scroll_y;
                            if card_sy + src_card_h >= viewport_top - 60.0
                                && card_sy <= viewport_bottom + 60.0
                            {
                                background_items.push(PaintItem::Quad(quad(
                                    Bounds::new(
                                        point(px(content_left), px(card_sy)),
                                        size(px(content_width), px(src_card_h)),
                                    ),
                                    Corners::all(px(6.0)),
                                    theme.surface,
                                    Edges::all(px(1.0)),
                                    theme.accent.opacity(0.45),
                                    BorderStyle::Solid,
                                )));
                            }

                            for (lb, wrapped, proj) in src_lines {
                                let laid_out = LaidOutLine::plain(
                                    lb,
                                    px(code_line_height),
                                    wrapped.clone(),
                                    proj,
                                    Vec::new(),
                                    TextAlign::Left,
                                );
                                paint_line_selection_and_caret(
                                    &laid_out,
                                    selection,
                                    is_focused,
                                    &find_matches,
                                    active_match,
                                    marked_range.as_ref(),
                                    &theme,
                                    &mut background_items,
                                    &mut overlay_items,
                                    &mut snapshot.caret_bounds,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: lb.origin,
                                    line_height: px(code_line_height),
                                    align: TextAlign::Left,
                                    bounds: Some(lb),
                                    wrapped,
                                });
                                snapshot.lines.push(laid_out);
                            }

                            cursor_y += 8.0;
                            let table_h = paint_gfm_table(
                                window,
                                rows,
                                alignments,
                                content_left,
                                viewport_top + cursor_y - scroll_y,
                                content_width,
                                base_size * 0.94,
                                viewport_top,
                                viewport_bottom,
                                &theme,
                                &mut background_items,
                                &mut text_items,
                            );
                            cursor_y += table_h;
                        } else {
                            // In-grid WYSIWYG table mode (default both when reading and editing!):
                            // - Content-weighted proportional column widths
                            // - Full inline formatting (**bold**, `code`, links, $math$, <br>) per cell
                            // - Direct click-into-cell editing with active cell highlight ring
                            let grid = parse_table_grid(buffer, block.line_range.clone(), alignments);
                            let col_count = grid.col_count;
                            let table_font_size = base_size * 0.94;
                            let cell_lh = table_font_size * 1.48;
                            let cell_pad_x = 12.0;
                            let cell_pad_y = 8.0;
                            let table_nbsp =
                                measure_nbsp_width(window, table_font_size, theme.text);
                            let active_cell = active_table_loc
                                .as_ref()
                                .map(|loc| (loc.row, loc.col));

                            // Pass 1: Project every cell and measure natural unconstrained column widths.
                            struct ProjectedCellSegment {
                                proj: ProjectedLine,
                                shaped_text: String,
                                runs: Vec<TextRun>,
                                math_imgs: Vec<(Range<usize>, GpuiMathImage)>,
                            }
                            struct ProjectedCell {
                                focus_byte: usize,
                                segments: Vec<ProjectedCellSegment>,
                            }

                            let mut projected_rows: Vec<(bool, Vec<ProjectedCell>)> =
                                Vec::with_capacity(grid.rows.len());
                            let mut natural_col_widths = vec![0.0_f32; col_count];

                            for grid_row in &grid.rows {
                                let weight = if grid_row.is_header {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                };
                                let color = if grid_row.is_header {
                                    theme.heading
                                } else {
                                    theme.text
                                };
                                let mut row_cells = Vec::with_capacity(col_count);

                                for (ci, col_natural_w) in
                                    natural_col_widths.iter_mut().enumerate()
                                {
                                    let (cell_text, cell_start, focus_byte, cell_inlines) =
                                        if let Some(cell) = grid_row.cells.get(ci) {
                                            let inl = parsed_ref
                                                .inlines_in(cell.content_range.clone());
                                            (
                                                cell.raw_text.as_str(),
                                                cell.content_range.start,
                                                cell.content_range.end,
                                                inl,
                                            )
                                        } else {
                                            (
                                                "",
                                                grid_row.line_byte_range.end,
                                                grid_row.line_byte_range.end,
                                                Vec::new(),
                                            )
                                        };

                                    let mut math_slots_rendered: HashMap<String, GpuiMathImage> =
                                        HashMap::new();
                                    let segs = project_table_cell(
                                        cell_text,
                                        cell_start,
                                        &cell_inlines,
                                        sel_range.clone(),
                                        |latex| {
                                            let opts = MathRenderOptions {
                                                font_size_px: table_font_size,
                                                color_rgb: theme.text_rgb,
                                                scale_factor,
                                                display_mode: false,
                                            };
                                            let img = get_or_render_gpui_math(
                                                &mut ws.math_cache,
                                                &mut ws.ui_math_images,
                                                latex,
                                                opts,
                                            )?;
                                            let slots = ((img.logical_width + 4.0) / table_nbsp)
                                                .ceil()
                                                .max(1.0)
                                                as usize;
                                            math_slots_rendered.insert(latex.to_string(), img);
                                            Some(slots)
                                        },
                                    );

                                    let mut built_segs = Vec::with_capacity(segs.len());
                                    for proj in segs {
                                        let (shaped_text, runs) = build_runs_for_projection(
                                            &proj,
                                            PROSE_FONT,
                                            weight,
                                            color,
                                            &theme,
                                        );
                                        let natural_w: f32 = if proj.display_text.is_empty() {
                                            0.0
                                        } else {
                                            window
                                                .text_system()
                                                .shape_line(
                                                    SharedString::from(shaped_text.clone()),
                                                    px(table_font_size),
                                                    &runs,
                                                    None,
                                                )
                                                .width
                                                .into()
                                        };
                                        *col_natural_w = col_natural_w.max(natural_w);
                                        let math_imgs = collect_inline_math_images(
                                            &proj,
                                            &math_slots_rendered,
                                        );
                                        built_segs.push(ProjectedCellSegment {
                                            proj,
                                            shaped_text,
                                            runs,
                                            math_imgs,
                                        });
                                    }

                                    row_cells.push(ProjectedCell {
                                        focus_byte,
                                        segments: built_segs,
                                    });
                                }
                                projected_rows.push((grid_row.is_header, row_cells));
                            }

                            let col_widths = compute_column_widths(
                                &natural_col_widths,
                                content_width,
                                cell_pad_x,
                            );

                            // Pass 2: Shape each cell at its column width, paint grid + live cells.
                            for (ri, (is_header, row_cells)) in
                                projected_rows.into_iter().enumerate()
                            {
                                let mut shaped_row = Vec::with_capacity(col_count);
                                let mut row_h = cell_lh + cell_pad_y * 2.0;

                                for (ci, cell) in row_cells.into_iter().enumerate() {
                                    let inner_w = (col_widths[ci] - cell_pad_x * 2.0).max(24.0);
                                    let mut seg_shapes = Vec::with_capacity(cell.segments.len());
                                    let mut total_cell_h = 0.0_f32;
                                    for seg in cell.segments {
                                        let wrapped = shape_single_line(
                                            window,
                                            &seg.shaped_text,
                                            table_font_size,
                                            &seg.runs,
                                            inner_w,
                                        );
                                        let (mut rows, custom_wraps) = extract_plain_visual_rows(
                                            &wrapped,
                                            &seg.proj.display_text,
                                            &seg.proj.inline_maths,
                                        );
                                        let sh = apply_row_heights(&mut rows, cell_lh, &seg.math_imgs);
                                        total_cell_h += sh;
                                        seg_shapes.push((
                                            seg.proj,
                                            wrapped,
                                            seg.runs,
                                            rows,
                                            custom_wraps,
                                            sh,
                                            seg.math_imgs,
                                        ));
                                    }
                                    row_h = row_h.max(total_cell_h + cell_pad_y * 2.0);
                                    shaped_row.push((cell.focus_byte, seg_shapes));
                                }

                                let row_sy = viewport_top + cursor_y - scroll_y;
                                let row_visible = row_sy + row_h >= viewport_top - 60.0
                                    && row_sy <= viewport_bottom + 60.0;

                                if row_visible {
                                    let row_bg = if is_header {
                                        theme.table_header_bg
                                    } else {
                                        theme.bg
                                    };
                                    background_items.push(PaintItem::Quad(quad(
                                        Bounds::new(
                                            point(px(content_left), px(row_sy)),
                                            size(px(content_width), px(row_h)),
                                        ),
                                        Corners::all(px(0.0)),
                                        row_bg,
                                        Edges::all(px(1.0)),
                                        theme.border,
                                        BorderStyle::Solid,
                                    )));
                                }

                                let mut cell_x = content_left;
                                for (ci, (focus_byte, seg_shapes)) in
                                    shaped_row.into_iter().enumerate()
                                {
                                    let col_w = col_widths[ci];
                                    let cell_bounds = Bounds::new(
                                        point(px(cell_x), px(row_sy)),
                                        size(px(col_w), px(row_h)),
                                    );

                                    if row_visible {
                                        if ci > 0 {
                                            background_items.push(PaintItem::Quad(fill(
                                                Bounds::new(
                                                    point(px(cell_x), px(row_sy)),
                                                    size(px(1.0), px(row_h)),
                                                ),
                                                theme.border,
                                            )));
                                        }
                                        if block_focused && active_cell == Some((ri, ci)) {
                                            background_items.push(PaintItem::Quad(quad(
                                                cell_bounds,
                                                Corners::all(px(2.0)),
                                                theme.accent.opacity(0.06),
                                                Edges::all(px(1.5)),
                                                theme.accent.opacity(0.85),
                                                BorderStyle::Solid,
                                            )));
                                        }
                                    }

                                    let align = match grid
                                        .alignments
                                        .get(ci)
                                        .copied()
                                        .unwrap_or(TableAlignment::None)
                                    {
                                        TableAlignment::Center => TextAlign::Center,
                                        TableAlignment::Right => TextAlign::Right,
                                        _ => TextAlign::Left,
                                    };
                                    let text_w = (col_w - cell_pad_x * 2.0).max(24.0);
                                    let mut seg_y = row_sy + cell_pad_y;

                                    for (proj, wrapped, seg_runs, rows, custom_wraps, seg_h, math_imgs) in seg_shapes {
                                        let seg_bounds = Bounds::new(
                                            point(px(cell_x + cell_pad_x), px(seg_y)),
                                            size(px(text_w), px(seg_h)),
                                        );
                                        let laid_out = LaidOutLine {
                                            bounds: seg_bounds,
                                            line_height: px(cell_lh),
                                            wrapped,
                                            projection: proj,
                                            inline_math_images: math_imgs,
                                            text_align: align,
                                            rows,
                                            custom_wraps,
                                        };
                                        if row_visible {
                                            paint_line_selection_and_caret(
                                                &laid_out,
                                                selection,
                                                is_focused,
                                                &find_matches,
                                                active_match,
                                                marked_range.as_ref(),
                                                &theme,
                                                &mut background_items,
                                                &mut overlay_items,
                                                &mut snapshot.caret_bounds,
                                            );
                                            paint_laid_out_line_text(
                                                window,
                                                &laid_out,
                                                table_font_size,
                                                &seg_runs,
                                                theme.text,
                                                &theme,
                                                &mut background_items,
                                                &mut text_items,
                                            );
                                            paint_inline_math_slots(
                                                &laid_out,
                                                &mut overlay_items,
                                            );
                                        }
                                        register_link_hitboxes(
                                            &laid_out,
                                            &mut snapshot.hit_regions,
                                        );
                                        snapshot.lines.push(laid_out);
                                        seg_y += seg_h;
                                    }

                                    // Cell padding fallback hitbox so clicking anywhere inside a cell focuses it.
                                    snapshot.hit_regions.push(HitRegion::FocusRange {
                                        bounds: cell_bounds,
                                        target_byte: focus_byte,
                                    });
                                    cell_x += col_w;
                                }

                                cursor_y += row_h;
                            }
                        }
                        cursor_y += 12.0;
                    }

                    VisualBlockKind::ImageBlock { alt, url } => {
                        let line_idx = block.line_range.start;
                        let line_range = buffer.line_content_range(line_idx);
                        let line_text = buffer.slice(line_range.clone());
                        cursor_y += 8.0;

                        if block_focused {
                            let proj = project_line(
                                &line_text,
                                line_range.start,
                                0,
                                false,
                                false,
                                &[],
                                sel_range.clone(),
                                |_| None,
                            );
                            let runs = vec![make_text_run(
                                proj.display_text.len().max(1),
                                MONO_FONT,
                                FontWeight::NORMAL,
                                FontStyle::Normal,
                                theme.syntax_marker,
                                None,
                                None,
                                None,
                            )];
                            let wrapped = shape_single_line(
                                window,
                                &proj.display_text,
                                code_size,
                                &runs,
                                content_width,
                            );
                            let h: f32 = wrapped.size(px(code_line_height)).height.into();
                            let sy = viewport_top + cursor_y - scroll_y;
                            let lb = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(h)),
                            );
                            let laid_out = LaidOutLine::plain(
                                lb,
                                px(code_line_height),
                                wrapped.clone(),
                                proj,
                                Vec::new(),
                                TextAlign::Left,
                            );
                            paint_line_selection_and_caret(
                                &laid_out,
                                selection,
                                is_focused,
                                &find_matches,
                                active_match,
                                marked_range.as_ref(),
                                &theme,
                                &mut background_items,
                                &mut overlay_items,
                                &mut snapshot.caret_bounds,
                            );
                            text_items.push(PaintItem::Line {
                                origin: lb.origin,
                                line_height: px(code_line_height),
                                align: TextAlign::Left,
                                bounds: Some(lb),
                                wrapped,
                            });
                            snapshot.lines.push(laid_out);
                            cursor_y += h + 8.0;
                        }

                        // Attempt local image rendering if path exists.
                        if let Some(img) =
                            load_local_image(local_image_cache, base_dir.as_deref(), url)
                        {
                            let raw_size = img.size(0);
                            let iw = (raw_size.width.0 as f32).max(1.0);
                            let ih = (raw_size.height.0 as f32).max(1.0);
                            let scale = (content_width / iw).min(380.0 / ih).min(1.0);
                            let draw_w = iw * scale;
                            let draw_h = ih * scale;
                            let draw_x = content_left + (content_width - draw_w) * 0.5;
                            let sy = viewport_top + cursor_y - scroll_y;
                            let img_bounds = Bounds::new(
                                point(px(draw_x), px(sy)),
                                size(px(draw_w), px(draw_h)),
                            );
                            if sy + draw_h >= viewport_top - 60.0 && sy <= viewport_bottom + 60.0 {
                                overlay_items.push(PaintItem::Image {
                                    bounds: img_bounds,
                                    image: img,
                                    corner_radius: 6.0,
                                });
                            }
                            if !block_focused {
                                snapshot.hit_regions.push(HitRegion::FocusRange {
                                    bounds: img_bounds,
                                    target_byte: line_range.start,
                                });
                            }
                            cursor_y += draw_h + 6.0;
                        } else if !block_focused {
                            // Clean placeholder badge for missing or remote images.
                            let label = if alt.is_empty() {
                                format!("Image: {url}")
                            } else {
                                format!("Image: {alt} ({url})")
                            };
                            let sy = viewport_top + cursor_y - scroll_y;
                            let pill_h = 34.0;
                            let pill_bounds = Bounds::new(
                                point(px(content_left), px(sy)),
                                size(px(content_width), px(pill_h)),
                            );
                            if sy + pill_h >= viewport_top - 40.0 && sy <= viewport_bottom + 40.0 {
                                background_items.push(PaintItem::Quad(quad(
                                    pill_bounds,
                                    Corners::all(px(6.0)),
                                    theme.surface,
                                    Edges::all(px(1.0)),
                                    theme.border,
                                    BorderStyle::Solid,
                                )));
                                let run = vec![make_text_run(
                                    label.len(),
                                    PROSE_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Italic,
                                    theme.muted,
                                    None,
                                    None,
                                    None,
                                )];
                                let l = shape_single_line(
                                    window,
                                    &label,
                                    base_size * 0.88,
                                    &run,
                                    content_width - 24.0,
                                );
                                text_items.push(PaintItem::Line {
                                    origin: point(px(content_left + 12.0), px(sy + 6.0)),
                                    line_height: px(22.0),
                                    align: TextAlign::Left,
                                    bounds: None,
                                    wrapped: l,
                                });
                            }
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: pill_bounds,
                                target_byte: line_range.start,
                            });
                            cursor_y += pill_h + 6.0;
                        }

                        if !alt.is_empty() && !block_focused {
                            let sy = viewport_top + cursor_y - scroll_y;
                            let run = vec![make_text_run(
                                alt.len(),
                                PROSE_FONT,
                                FontWeight::NORMAL,
                                FontStyle::Italic,
                                theme.muted,
                                None,
                                None,
                                None,
                            )];
                            let cap = shape_single_line(
                                window,
                                alt,
                                base_size * 0.84,
                                &run,
                                content_width,
                            );
                            let cap_w: f32 = cap.width().into();
                            text_items.push(PaintItem::Line {
                                origin: point(
                                    px(content_left + (content_width - cap_w) * 0.5),
                                    px(sy),
                                ),
                                line_height: px(20.0),
                                align: TextAlign::Left,
                                bounds: None,
                                wrapped: cap,
                            });
                            cursor_y += 22.0;
                        }

                        cursor_y += 8.0;
                    }
                }

                // Paint Git revision gutter markers (added/modified vertical bars + red deletion ticks)
                // cleanly in the left margin outside `content_left`.
                if !git_hunks.is_empty() {
                    let gutter = classify_block_git_gutter(&parsed_ref.blocks, block_idx, git_hunks);
                    let bar_center_x = (content_left - 14.0).max(f32::from(bounds.left()) + 6.0);
                    let block_screen_top = viewport_top + block_start_y - scroll_y;
                    let block_screen_bottom = viewport_top + cursor_y - scroll_y;
                    let has_top_delete = !gutter.top_delete_hunks.is_empty();

                    // Push top deletion tick before the vertical bar so its hit strip takes priority
                    // when a block has both a deletion immediately above it and edits inside it.
                    for (tick_y, del_hunks) in [
                        (block_screen_top, gutter.top_delete_hunks),
                        (block_screen_bottom - 2.0, gutter.bottom_delete_hunks),
                    ] {
                        if del_hunks.is_empty() {
                            continue;
                        }
                        let is_hovered = hovered_git_gutter.is_some_and(|hg| {
                            hg.kind == GitChangeKind::Deleted && hg.hunk_indices == del_hunks
                        });
                        let tick_w = if is_hovered { 10.0 } else { 8.0 };
                        let tick_h = if is_hovered { 4.0 } else { 3.0 };
                        let color = if is_hovered {
                            theme.git_deleted
                        } else {
                            theme.git_deleted.opacity(0.85)
                        };
                        let tick_bounds = Bounds {
                            origin: point(px(bar_center_x - 1.5), px(tick_y - tick_h * 0.5)),
                            size: size(px(tick_w), px(tick_h)),
                        };
                        background_items.push(PaintItem::Quad(quad(
                            tick_bounds,
                            Corners::all(px(tick_h * 0.5)),
                            color,
                            Edges::default(),
                            rgba(0x00000000),
                            BorderStyle::default(),
                        )));
                        let hit_bounds = Bounds {
                            origin: point(px(bar_center_x - 8.0), px(tick_y - 8.0)),
                            size: size(px(18.0), px(16.0)),
                        };
                        snapshot.hit_regions.push(HitRegion::GitGutter {
                            bounds: hit_bounds,
                            kind: GitChangeKind::Deleted,
                            hunk_indices: del_hunks,
                        });
                    }

                    if let Some(kind) = gutter.bar_kind {
                        let top = block_screen_top + if has_top_delete { 7.0 } else { 2.0 };
                        let bottom = (block_screen_bottom - 4.0).max(top + 8.0);
                        let h = bottom - top;
                        let has_preview = !gutter.bar_preview_hunks.is_empty();
                        let is_hovered = has_preview
                            && hovered_git_gutter.is_some_and(|hg| {
                                hg.kind == kind && hg.hunk_indices == gutter.bar_preview_hunks
                            });
                        let bar_w = if is_hovered { 4.0 } else { 3.0 };
                        let base_color = match kind {
                            GitChangeKind::Added => theme.git_added,
                            GitChangeKind::Modified => theme.git_modified,
                            GitChangeKind::Deleted => theme.git_deleted,
                        };
                        let color = if is_hovered {
                            base_color
                        } else {
                            base_color.opacity(0.78)
                        };
                        let bar_bounds = Bounds {
                            origin: point(px(bar_center_x - bar_w * 0.5), px(top)),
                            size: size(px(bar_w), px(h)),
                        };
                        background_items.push(PaintItem::Quad(quad(
                            bar_bounds,
                            Corners::all(px(bar_w * 0.5)),
                            color,
                            Edges::default(),
                            rgba(0x00000000),
                            BorderStyle::default(),
                        )));
                        if has_preview {
                            let hit_bounds = Bounds {
                                origin: point(px(bar_center_x - 8.0), px(top - 2.0)),
                                size: size(px(16.0), px(h + 4.0)),
                            };
                            snapshot.hit_regions.push(HitRegion::GitGutter {
                                bounds: hit_bounds,
                                kind,
                                hunk_indices: gutter.bar_preview_hunks,
                            });
                        }
                    }
                }

                // Store exact measured height back into the block height cache.
                let actual_h = (cursor_y - block_start_y).max(1.0);
                height_cache.heights[block_idx] = actual_h;
            }

            snapshot.total_content_height = cursor_y + BOTTOM_PADDING;
            let clamped_scroll = scroll_y.clamp(0.0, snapshot.max_scroll());
            let sb_expanded = ws.scrollbar_hovered || ws.scrollbar_drag.is_some();
            if let Some(sb) = ScrollbarMetrics::compute(
                bounds,
                snapshot.total_content_height,
                clamped_scroll,
                sb_expanded,
            ) {
                if sb_expanded {
                    overlay_items.push(PaintItem::Quad(
                        fill(
                            Bounds::new(
                                point(sb.thumb_bounds.left() - px(1.0), px(sb.track_top)),
                                size(sb.thumb_bounds.size.width + px(2.0), px(sb.track_height)),
                            ),
                            theme.surface.opacity(0.65),
                        )
                        .corner_radii(px(5.0)),
                    ));
                }
                let thumb_alpha = if ws.scrollbar_drag.is_some() {
                    0.65
                } else if ws.scrollbar_hovered {
                    0.48
                } else {
                    0.28
                };
                let radius = f32::from(sb.thumb_bounds.size.width) * 0.5;
                overlay_items.push(PaintItem::Quad(
                    fill(sb.thumb_bounds, theme.muted.opacity(thumb_alpha))
                        .corner_radii(px(radius)),
                ));

                // VS Code-style error/warning overview markers along the scrollbar track.
                let markers = compute_scrollbar_markers(
                    &sb,
                    &tab.diagnostics,
                    &parsed_ref.blocks,
                    &height_cache.heights,
                    snapshot.total_content_height,
                );
                let warn_color: Hsla = if theme.mode.is_dark() {
                    gpui::rgb(0xf59e0b).into()
                } else {
                    gpui::rgb(0xd97706).into()
                };
                // Paint warnings first, then errors on top so errors are always unmistakably visible.
                for marker in markers
                    .iter()
                    .filter(|m| m.severity == LintSeverity::Warning)
                {
                    overlay_items.push(PaintItem::Quad(
                        fill(marker.bounds, warn_color.opacity(0.85)).corner_radii(px(1.5)),
                    ));
                }
                for marker in markers.iter().filter(|m| m.severity == LintSeverity::Error) {
                    overlay_items.push(PaintItem::Quad(
                        fill(marker.bounds, theme.math_error.opacity(0.95)).corner_radii(px(1.5)),
                    ));
                }

                snapshot.scrollbar_markers = markers;
                snapshot.scrollbar = Some(sb);
            }

            // Ensure caret bounds fallback if cursor is on an empty document.
            if snapshot.caret_bounds.is_none() {
                snapshot.caret_bounds = snapshot.bounds_for_buffer_offset(caret_byte);
            }
        });

        EditorPrepaintState {
            background_items,
            text_items,
            overlay_items,
            snapshot,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.workspace.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.workspace.clone()),
            cx,
        );

        let bg_items = std::mem::take(&mut prepaint.background_items);
        let text_items = std::mem::take(&mut prepaint.text_items);
        let overlay_items = std::mem::take(&mut prepaint.overlay_items);

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for item in bg_items {
                draw_paint_item(item, window, cx);
            }
            for item in text_items {
                draw_paint_item(item, window, cx);
            }
            for item in overlay_items {
                draw_paint_item(item, window, cx);
            }
        });

        let snapshot = std::mem::take(&mut prepaint.snapshot);
        self.workspace.update(cx, |ws, _cx| {
            let max_scroll = snapshot.max_scroll();
            let tab = ws.tabs.active_mut();
            tab.scroll_y = tab.scroll_y.clamp(0.0, max_scroll);
            ws.layout_snapshot = snapshot;
        });
    }
}

fn draw_paint_item(item: PaintItem, window: &mut Window, cx: &mut App) {
    match item {
        PaintItem::Quad(q) => window.paint_quad(q),
        PaintItem::Line {
            origin,
            line_height,
            align,
            bounds,
            wrapped,
        } => {
            let _ = wrapped.paint_background(origin, line_height, align, bounds, window, cx);
            let _ = wrapped.paint(origin, line_height, align, bounds, window, cx);
        }
        PaintItem::ShapedSegment {
            origin,
            line_height,
            shaped,
        } => {
            let _ = shaped.paint_background(origin, line_height, TextAlign::Left, None, window, cx);
            let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
        }
        PaintItem::Image {
            bounds,
            image,
            corner_radius,
        } => {
            let _ = window.paint_image(
                bounds,
                bounds,
                Corners::all(px(corner_radius)),
                image,
                0,
                false,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_text_run(
    len: usize,
    family: &str,
    weight: FontWeight,
    style: FontStyle,
    color: Hsla,
    background_color: Option<Hsla>,
    underline: Option<UnderlineStyle>,
    strikethrough: Option<StrikethroughStyle>,
) -> TextRun {
    TextRun {
        len,
        font: Font {
            family: SharedString::from(family.to_string()),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style,
        },
        color,
        background_color,
        underline,
        strikethrough,
    }
}

fn build_runs_for_projection(
    proj: &ProjectedLine,
    default_family: &str,
    default_weight: FontWeight,
    default_color: Hsla,
    theme: &Theme,
) -> (String, Vec<TextRun>) {
    if proj.display_text.is_empty() {
        return (
            " ".to_string(),
            vec![make_text_run(
                1,
                default_family,
                default_weight,
                FontStyle::Normal,
                default_color,
                None,
                None,
                None,
            )],
        );
    }

    let mut runs = Vec::with_capacity(proj.runs.len().max(1));
    for r in &proj.runs {
        if r.range.is_empty() {
            continue;
        }
        let s: InlineStyle = r.style;
        let family = if s.code || s.syntax_marker || s.math_source || s.math_error {
            MONO_FONT
        } else {
            default_family
        };
        let weight = if s.bold {
            FontWeight::BOLD
        } else {
            default_weight
        };
        let style = if s.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        let color = if s.math_error {
            theme.math_error
        } else if s.syntax_marker {
            theme.syntax_marker
        } else if s.link || s.footnote_ref || s.math_source {
            theme.accent
        } else if s.code {
            theme.code_text
        } else {
            default_color
        };
        let bg = if s.math_error {
            Some(theme.math_error.opacity(0.08))
        } else if s.code {
            Some(theme.inline_code_bg)
        } else if s.math_source {
            Some(theme.surface)
        } else {
            None
        };
        let underline = if s.math_error {
            Some(UnderlineStyle {
                color: Some(theme.math_error),
                thickness: px(1.5),
                wavy: true,
            })
        } else if s.link {
            Some(UnderlineStyle {
                color: Some(theme.accent.opacity(0.6)),
                thickness: px(1.0),
                wavy: false,
            })
        } else {
            None
        };
        let strikethrough = if s.strikethrough {
            Some(StrikethroughStyle {
                color: Some(color.opacity(0.7)),
                thickness: px(1.2),
            })
        } else {
            None
        };
        runs.push(make_text_run(
            r.range.len(),
            family,
            weight,
            style,
            color,
            bg,
            underline,
            strikethrough,
        ));
    }

    if runs.is_empty() {
        runs.push(make_text_run(
            proj.display_text.len(),
            default_family,
            default_weight,
            FontStyle::Normal,
            default_color,
            None,
            None,
            None,
        ));
    }

    (proj.display_text.clone(), runs)
}

fn build_highlight_runs(
    line: &str,
    spans: &[crate::markdown::HighlightSpan],
    fallback_color: Hsla,
) -> Vec<TextRun> {
    if line.is_empty() {
        return vec![make_text_run(
            1,
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            fallback_color,
            None,
            None,
            None,
        )];
    }
    let mut runs = Vec::with_capacity(spans.len() + 1);
    let mut pos = 0;
    for sp in spans {
        let start = sp.range.start.min(line.len());
        let end = sp.range.end.min(line.len());
        if start > pos {
            runs.push(make_text_run(
                start - pos,
                MONO_FONT,
                FontWeight::NORMAL,
                FontStyle::Normal,
                fallback_color,
                None,
                None,
                None,
            ));
        }
        if end > start {
            runs.push(make_text_run(
                end - start,
                MONO_FONT,
                FontWeight::NORMAL,
                FontStyle::Normal,
                rgba(sp.rgba).into(),
                None,
                None,
                None,
            ));
            pos = end;
        }
    }
    if pos < line.len() {
        runs.push(make_text_run(
            line.len() - pos,
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            fallback_color,
            None,
            None,
            None,
        ));
    }
    runs
}

fn shape_single_line(
    window: &Window,
    text: &str,
    font_size: f32,
    runs: &[TextRun],
    wrap_width: f32,
) -> Arc<WrappedLine> {
    let cleaned = if text.contains('\n') {
        text.replace('\n', " ")
    } else {
        text.to_string()
    };
    Arc::new(
        window
            .text_system()
            .shape_text(
                SharedString::from(cleaned),
                px(font_size),
                runs,
                Some(px(wrap_width.max(40.0))),
                None,
            )
            .ok()
            .and_then(|mut lines| lines.pop())
            .unwrap_or_default(),
    )
}

fn measure_nbsp_width(window: &Window, font_size: f32, color: Hsla) -> f32 {
    let sample = "\u{00A0}\u{00A0}\u{00A0}\u{00A0}";
    let run = make_text_run(
        sample.len(),
        PROSE_FONT,
        FontWeight::NORMAL,
        FontStyle::Normal,
        color,
        None,
        None,
        None,
    );
    let shaped = window
        .text_system()
        .shape_line(SharedString::from(sample), px(font_size), &[run], None);
    let w: f32 = shaped.width.into();
    (w / 4.0).max(3.5)
}

fn measure_space_width(window: &Window, font_size: f32, color: Hsla) -> f32 {
    let sample = "    ";
    let run = make_text_run(
        sample.len(),
        PROSE_FONT,
        FontWeight::NORMAL,
        FontStyle::Normal,
        color,
        None,
        None,
        None,
    );
    let shaped = window
        .text_system()
        .shape_line(SharedString::from(sample), px(font_size), &[run], None);
    let w: f32 = shaped.width.into();
    (w / 4.0).max(3.5)
}

fn extract_wrapped_row_ranges(
    wrapped: &WrappedLine,
    display_len: usize,
    inline_maths: &[crate::markdown::InlineMathSlot],
) -> (Vec<Range<usize>>, bool) {
    if display_len == 0 {
        return (std::iter::once(0..0).collect(), false);
    }
    let mut rows = Vec::with_capacity(wrapped.wrap_boundaries().len() + 1);
    let mut row_start = 0;
    let mut adjusted = false;
    for wb in wrapped.wrap_boundaries() {
        if let Some(run) = wrapped.runs().get(wb.run_ix)
            && let Some(glyph) = run.glyphs.get(wb.glyph_ix)
        {
            let mut idx = glyph.index.min(display_len);
            // Never tear an inline math NBSP slot across two visual rows: snap any wrap
            // boundary landing inside a math slot backward to the start of that slot.
            if let Some(slot) = inline_maths
                .iter()
                .find(|s| s.display_range.start < idx && idx < s.display_range.end)
            {
                if slot.display_range.start > row_start {
                    idx = slot.display_range.start;
                    adjusted = true;
                } else {
                    // The math slot itself starts at `row_start` and exceeds line width;
                    // keep it intact on this row and wrap right after it if more text follows.
                    if slot.display_range.end < display_len {
                        idx = slot.display_range.end;
                        adjusted = true;
                    } else {
                        continue;
                    }
                }
            }
            if idx > row_start {
                rows.push(row_start..idx);
                row_start = idx;
            }
        }
    }
    rows.push(row_start..display_len);
    (rows, adjusted)
}

fn extract_plain_visual_rows(
    wrapped: &WrappedLine,
    display_text: &str,
    inline_maths: &[crate::markdown::InlineMathSlot],
) -> (Vec<VisualRow>, bool) {
    let (ranges, adjusted) = extract_wrapped_row_ranges(wrapped, display_text.len(), inline_maths);
    let rows = ranges
        .into_iter()
        .map(|range| {
            let trimmed_end = range.start + display_text[range.clone()].trim_end_matches(' ').len();
            VisualRow {
                display_range: range,
                trimmed_end,
                justified_words: None,
                y_offset: 0.0,
                height: 0.0,
            }
        })
        .collect();
    (rows, adjusted)
}

/// Computes cumulative per-row `y_offset` and `height`, expanding any visual row that
/// contains tall inline math so fractions, radicals, and scripts never clip or collide
/// with adjacent lines. Returns the total height of all rows.
fn apply_row_heights(
    rows: &mut [VisualRow],
    base_line_height: f32,
    inline_math_images: &[(Range<usize>, GpuiMathImage)],
) -> f32 {
    let mut y = 0.0_f32;
    let row_count = rows.len();
    for (r_idx, row) in rows.iter_mut().enumerate() {
        let mut h = base_line_height;
        for (disp_range, img) in inline_math_images {
            let on_this_row = disp_range.start >= row.display_range.start
                && (disp_range.start < row.display_range.end || r_idx + 1 == row_count);
            if on_this_row {
                h = h.max(img.logical_height + 4.0);
            }
        }
        row.y_offset = y;
        row.height = h;
        y += h;
    }
    y.max(base_line_height)
}

fn style_at(proj: &ProjectedLine, disp_byte: usize) -> InlineStyle {
    let idx = proj.runs.partition_point(|r| r.range.end <= disp_byte);
    if let Some(run) = proj.runs.get(idx)
        && disp_byte >= run.range.start
        && disp_byte < run.range.end
    {
        return run.style;
    }
    InlineStyle::default()
}

fn slice_text_runs(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut cursor = 0;
    for run in runs {
        let run_end = cursor + run.len;
        let overlap_start = cursor.max(range.start);
        let overlap_end = run_end.min(range.end);
        if overlap_end > overlap_start {
            let mut cloned = run.clone();
            cloned.len = overlap_end - overlap_start;
            out.push(cloned);
        }
        cursor = run_end;
        if cursor >= range.end {
            break;
        }
    }
    out
}

/// Splits a wrapped line into per-visual-row layouts, applying inter-word justification on
/// non-final wrapped rows with a river cap so sparse lines stay gracefully left-aligned.
#[allow(clippy::too_many_arguments)]
fn build_visual_rows(
    window: &Window,
    wrapped: &WrappedLine,
    proj: &ProjectedLine,
    font_size: f32,
    runs: &[TextRun],
    avail_width: f32,
    space_width: f32,
    justify: bool,
) -> (Vec<VisualRow>, bool) {
    let display_text = &proj.display_text;
    let (raw_ranges, adjusted) =
        extract_wrapped_row_ranges(wrapped, display_text.len(), &proj.inline_maths);
    let num_rows = raw_ranges.len();
    if !justify || num_rows <= 1 || display_text.is_empty() {
        let rows = raw_ranges
            .into_iter()
            .map(|range| {
                let trimmed_end =
                    range.start + display_text[range.clone()].trim_end_matches(' ').len();
                VisualRow {
                    display_range: range,
                    trimmed_end,
                    justified_words: None,
                    y_offset: 0.0,
                    height: 0.0,
                }
            })
            .collect();
        return (rows, adjusted);
    }

    let bytes = display_text.as_bytes();
    let max_gap_w = (space_width * 3.2).max(16.0);
    let min_gap_w = space_width * 0.75;
    let mut rows = Vec::with_capacity(num_rows);

    for (row_idx, range) in raw_ranges.into_iter().enumerate() {
        let trimmed_end = range.start + display_text[range.clone()].trim_end_matches(' ').len();
        let is_last_row = row_idx + 1 == num_rows;

        let mut justified_words = None;
        if !is_last_row && trimmed_end > range.start {
            // Partition the row into word chunks split at stretchable inter-word ASCII spaces
            // (preserving spaces inside inline `code` spans and non-breaking math slots).
            let mut chunks: Vec<Range<usize>> = Vec::new();
            let mut word_start: Option<usize> = None;
            let mut i = range.start;
            while i < trimmed_end {
                let is_stretch_space = bytes[i] == b' ' && !style_at(proj, i).code;
                if is_stretch_space {
                    if let Some(ws) = word_start.take() {
                        chunks.push(ws..i);
                    }
                    i += 1;
                } else {
                    if word_start.is_none() {
                        word_start = Some(i);
                    }
                    let ch_len = display_text[i..].chars().next().map_or(1, char::len_utf8);
                    i += ch_len;
                }
            }
            if let Some(ws) = word_start {
                chunks.push(ws..trimmed_end);
            }

            if chunks.len() >= 2 {
                let mut shaped_chunks: Vec<(Range<usize>, Arc<ShapedLine>, f32)> =
                    Vec::with_capacity(chunks.len());
                let mut ink_w = 0.0_f32;
                for chunk in chunks {
                    let chunk_runs = slice_text_runs(runs, chunk.clone());
                    let shaped = Arc::new(window.text_system().shape_line(
                        SharedString::from(display_text[chunk.clone()].to_string()),
                        px(font_size),
                        &chunk_runs,
                        None,
                    ));
                    let w: f32 = shaped.width.into();
                    ink_w += w;
                    shaped_chunks.push((chunk, shaped, w));
                }

                let gaps = (shaped_chunks.len() - 1) as f32;
                let gap_w = (avail_width - ink_w) / gaps;
                if gap_w >= min_gap_w && gap_w <= max_gap_w {
                    let mut x = 0.0_f32;
                    let mut words = Vec::with_capacity(shaped_chunks.len());
                    for (chunk, shaped, w) in shaped_chunks {
                        words.push(JustifiedWord {
                            display_range: chunk,
                            x,
                            width: w,
                            shaped,
                        });
                        x += w + gap_w;
                    }
                    justified_words = Some(words);
                }
            }
        }

        rows.push(VisualRow {
            display_range: range,
            trimmed_end,
            justified_words,
            y_offset: 0.0,
            height: 0.0,
        });
    }

    (rows, adjusted)
}

#[allow(clippy::too_many_arguments)]
fn paint_laid_out_line_text(
    window: &Window,
    line: &LaidOutLine,
    font_size: f32,
    runs: &[TextRun],
    text_color: Hsla,
    theme: &Theme,
    background_items: &mut Vec<PaintItem>,
    text_items: &mut Vec<PaintItem>,
) {
    if !line.has_custom_row_layout() {
        text_items.push(PaintItem::Line {
            origin: line.bounds.origin,
            line_height: line.line_height,
            align: line.text_align,
            bounds: Some(line.bounds),
            wrapped: line.wrapped.clone(),
        });
        return;
    }

    let lh_f: f32 = line.line_height.into();
    let display_text = &line.projection.display_text;
    let underline_y = lh_f * 0.78;
    let strike_y = lh_f * 0.52;

    for row in &line.rows {
        // Vertically center the text line inside expanded rows (e.g. rows with tall inline fractions).
        let row_y = line.bounds.top() + px(row.y_offset + (row.height - lh_f) * 0.5);
        if let Some(words) = &row.justified_words {
            for (w_idx, w) in words.iter().enumerate() {
                text_items.push(PaintItem::ShapedSegment {
                    origin: point(line.bounds.left() + px(w.x), row_y),
                    line_height: line.line_height,
                    shaped: w.shaped.clone(),
                });
                if let Some(next_w) = words.get(w_idx + 1) {
                    let gap_start = w.x + w.width;
                    let gap_w = (next_w.x - gap_start).max(0.0);
                    if gap_w > 0.0 {
                        let gap_style = style_at(&line.projection, w.display_range.end);
                        if gap_style.link {
                            background_items.push(PaintItem::Quad(fill(
                                Bounds::new(
                                    point(
                                        line.bounds.left() + px(gap_start),
                                        row_y + px(underline_y),
                                    ),
                                    size(px(gap_w), px(1.0)),
                                ),
                                theme.accent,
                            )));
                        }
                        if gap_style.strikethrough {
                            background_items.push(PaintItem::Quad(fill(
                                Bounds::new(
                                    point(
                                        line.bounds.left() + px(gap_start),
                                        row_y + px(strike_y),
                                    ),
                                    size(px(gap_w), px(1.0)),
                                ),
                                text_color,
                            )));
                        }
                    }
                }
            }
        } else if row.trimmed_end > row.display_range.start {
            let slice_range = row.display_range.start..row.trimmed_end;
            let row_runs = slice_text_runs(runs, slice_range.clone());
            let shaped = Arc::new(window.text_system().shape_line(
                SharedString::from(display_text[slice_range].to_string()),
                px(font_size),
                &row_runs,
                None,
            ));
            let align_x = line.row_align_offset_x(row);
            text_items.push(PaintItem::ShapedSegment {
                origin: point(line.bounds.left() + px(align_x), row_y),
                line_height: line.line_height,
                shaped,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_line_selection_and_caret(
    line: &LaidOutLine,
    selection: crate::editor::Selection,
    is_focused: bool,
    find_matches: &[Range<usize>],
    active_match: Option<usize>,
    marked_range: Option<&Range<usize>>,
    theme: &Theme,
    bg_items: &mut Vec<PaintItem>,
    overlay_items: &mut Vec<PaintItem>,
    caret_out: &mut Option<Bounds<Pixels>>,
) {
    let proj = &line.projection;
    let line_buf = &proj.buffer_range;

    // 1. Find match highlights
    for (idx, m) in find_matches.iter().enumerate() {
        if m.end <= line_buf.start || m.start >= line_buf.end {
            continue;
        }
        let d_start = proj.buffer_to_display(m.start.max(line_buf.start));
        let d_end = proj.buffer_to_display(m.end.min(line_buf.end));
        let color = if active_match == Some(idx) {
            theme.find_active
        } else {
            theme.find_match
        };
        paint_range_rects(line, d_start..d_end, color, bg_items);
    }

    // 2. IME marked text highlight
    if let Some(marked) = marked_range
        && marked.end > line_buf.start
        && marked.start < line_buf.end
    {
        let d_start = proj.buffer_to_display(marked.start.max(line_buf.start));
        let d_end = proj.buffer_to_display(marked.end.min(line_buf.end));
        paint_range_rects(line, d_start..d_end, theme.accent.opacity(0.18), bg_items);
    }

    // 3. Selection highlight
    let sel = selection.range();
    if !sel.is_empty() && sel.end >= line_buf.start && sel.start <= line_buf.end {
        let clamped_start = sel.start.max(line_buf.start);
        let clamped_end = sel.end.min(line_buf.end);
        let d_start = proj.buffer_to_display(clamped_start);
        let d_end = proj.buffer_to_display(clamped_end);
        if d_end > d_start {
            paint_range_rects(line, d_start..d_end, theme.selection, bg_items);
        } else if sel.end > line_buf.end {
            // Highlight empty selected line with a narrow bar.
            bg_items.push(PaintItem::Quad(fill(
                Bounds::new(line.bounds.origin, size(px(8.0), line.line_height)),
                theme.selection,
            )));
        }
    }

    // 4. Caret
    let head = selection.head;
    if head >= line_buf.start && head <= line_buf.end {
        let disp = proj.buffer_to_display(head);
        let rel_pos = line
            .position_for_index(disp)
            .unwrap_or_else(|| point(px(0.0), px(0.0)));
        let lh_f: f32 = line.line_height.into();
        let row_h = line
            .rows
            .get(line.visual_row_for_index(disp))
            .map_or(lh_f, |r| r.height);
        let caret_y_offset = (row_h - lh_f) * 0.5 + 2.0;
        let caret_rect = Bounds::new(
            point(
                line.bounds.left() + rel_pos.x,
                line.bounds.top() + rel_pos.y + px(caret_y_offset),
            ),
            size(px(2.0), (line.line_height - px(4.0)).max(px(12.0))),
        );
        *caret_out = Some(caret_rect);
        if is_focused && sel.is_empty() {
            overlay_items.push(PaintItem::Quad(
                fill(caret_rect, theme.accent).corner_radii(px(1.0)),
            ));
        }
    }
}

fn paint_range_rects(
    line: &LaidOutLine,
    disp_range: Range<usize>,
    color: Hsla,
    out: &mut Vec<PaintItem>,
) {
    if disp_range.is_empty() || line.rows.is_empty() {
        return;
    }
    let start_row = line.visual_row_for_index(disp_range.start);
    let end_row = line.visual_row_for_index(disp_range.end);
    let start_x = line.x_for_index_in_row(start_row, disp_range.start);
    let end_x = line.x_for_index_in_row(end_row, disp_range.end);

    if start_row == end_row {
        let row = &line.rows[start_row];
        let w = (end_x - start_x).max(4.0);
        out.push(PaintItem::Quad(
            fill(
                Bounds::new(
                    point(
                        line.bounds.left() + px(start_x),
                        line.bounds.top() + px(row.y_offset),
                    ),
                    size(px(w), px(row.height)),
                ),
                color,
            )
            .corner_radii(px(2.0)),
        ));
    } else {
        let total_w: f32 = line.bounds.size.width.into();
        // First wrapped row
        let first = &line.rows[start_row];
        out.push(PaintItem::Quad(fill(
            Bounds::new(
                point(
                    line.bounds.left() + px(start_x),
                    line.bounds.top() + px(first.y_offset),
                ),
                size(px((total_w - start_x).max(4.0)), px(first.height)),
            ),
            color,
        )));
        // Middle full rows
        for row in &line.rows[(start_row + 1)..end_row] {
            out.push(PaintItem::Quad(fill(
                Bounds::new(
                    point(line.bounds.left(), line.bounds.top() + px(row.y_offset)),
                    size(px(total_w), px(row.height)),
                ),
                color,
            )));
        }
        // Last wrapped row
        if end_x > 0.0 {
            let last = &line.rows[end_row];
            out.push(PaintItem::Quad(fill(
                Bounds::new(
                    point(line.bounds.left(), line.bounds.top() + px(last.y_offset)),
                    size(px(end_x), px(last.height)),
                ),
                color,
            )));
        }
    }
}

fn collect_inline_math_images(
    proj: &ProjectedLine,
    rendered: &HashMap<String, GpuiMathImage>,
) -> Vec<(Range<usize>, GpuiMathImage)> {
    proj.inline_maths
        .iter()
        .filter_map(|slot| {
            let img = rendered.get(&slot.latex)?.clone();
            Some((slot.display_range.clone(), img))
        })
        .collect()
}

fn paint_inline_math_slots(line: &LaidOutLine, overlay_items: &mut Vec<PaintItem>) {
    for (disp_range, img) in &line.inline_math_images {
        let row_idx = line.visual_row_for_index(disp_range.start);
        let Some(row) = line.rows.get(row_idx) else {
            continue;
        };
        let start_x = line.x_for_index_in_row(row_idx, disp_range.start);
        let end_x = line.x_for_index_in_row(row_idx, disp_range.end);
        let slot_w = (end_x - start_x).max(img.logical_width);
        let draw_x: f32 = f32::from(line.bounds.left())
            + start_x
            + ((slot_w - img.logical_width) * 0.5).max(0.0);
        let draw_y: f32 = f32::from(line.bounds.top())
            + row.y_offset
            + (row.height - img.logical_height) * 0.5;
        overlay_items.push(PaintItem::Image {
            bounds: Bounds::new(
                point(px(draw_x), px(draw_y)),
                size(px(img.logical_width), px(img.logical_height)),
            ),
            image: img.image.clone(),
            corner_radius: 0.0,
        });
    }
}

fn register_link_hitboxes(line: &LaidOutLine, hit_regions: &mut Vec<HitRegion>) {
    if line.rows.is_empty() {
        return;
    }
    let line_w: f32 = line.bounds.size.width.into();
    for link in &line.projection.links {
        let start_row = line.visual_row_for_index(link.display_range.start);
        let end_row = line.visual_row_for_index(link.display_range.end);
        let x0 = line.x_for_index_in_row(start_row, link.display_range.start);
        let x1 = line.x_for_index_in_row(end_row, link.display_range.end);
        if start_row == end_row {
            let row = &line.rows[start_row];
            let w = (x1 - x0).max(12.0);
            hit_regions.push(HitRegion::Link {
                bounds: Bounds::new(
                    point(line.bounds.left() + px(x0), line.bounds.top() + px(row.y_offset)),
                    size(px(w), px(row.height)),
                ),
                url: link.url.clone(),
            });
        } else {
            // Multi-line wrapped link: emit one hitbox per visual line segment.
            let first = &line.rows[start_row];
            let first_w = (line_w - x0).max(12.0);
            hit_regions.push(HitRegion::Link {
                bounds: Bounds::new(
                    point(
                        line.bounds.left() + px(x0),
                        line.bounds.top() + px(first.y_offset),
                    ),
                    size(px(first_w), px(first.height)),
                ),
                url: link.url.clone(),
            });
            for row in &line.rows[(start_row + 1)..end_row] {
                hit_regions.push(HitRegion::Link {
                    bounds: Bounds::new(
                        point(line.bounds.left(), line.bounds.top() + px(row.y_offset)),
                        size(px(line_w), px(row.height)),
                    ),
                    url: link.url.clone(),
                });
            }
            if x1 > 0.5 {
                let last = &line.rows[end_row];
                hit_regions.push(HitRegion::Link {
                    bounds: Bounds::new(
                        point(line.bounds.left(), line.bounds.top() + px(last.y_offset)),
                        size(px(x1.max(12.0)), px(last.height)),
                    ),
                    url: link.url.clone(),
                });
            }
        }
    }
}

fn get_or_render_gpui_mermaid_result(
    diagram_cache: &mut MermaidCache,
    ui_cache: &mut HashMap<MermaidCacheKey, GpuiMathImage>,
    source: &str,
    opts: MermaidRenderOptions,
) -> Result<GpuiMathImage, DiagramDiagnostic> {
    let key = MermaidCacheKey::new(source, opts);
    if let Some(cached) = ui_cache.get(&key) {
        return Ok(cached.clone());
    }
    let rendered = diagram_cache.get_or_render(source, opts)?;
    let gpui_img = rendered_diagram_to_gpui(&rendered).ok_or_else(|| DiagramDiagnostic {
        message: "Failed to convert Mermaid diagram bitmap".to_string(),
        line: None,
    })?;
    if ui_cache.len() > 256 {
        ui_cache.clear();
    }
    ui_cache.insert(key, gpui_img.clone());
    Ok(gpui_img)
}

#[allow(clippy::too_many_arguments)]
fn paint_diagram_preview(
    window: &Window,
    rendered: &Result<GpuiMathImage, DiagramDiagnostic>,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    theme: &Theme,
    overlay_items: &mut Vec<PaintItem>,
    text_items: &mut Vec<PaintItem>,
) {
    match rendered {
        Ok(img) => {
            let max_h = (height - 20.0).max(20.0);
            let scale = (width / img.logical_width.max(1.0))
                .min(max_h / img.logical_height.max(1.0))
                .min(1.0);
            let draw_w = img.logical_width * scale;
            let draw_h = img.logical_height * scale;
            let x = left + (width - draw_w) * 0.5;
            let y = top + (height - draw_h) * 0.5;
            overlay_items.push(PaintItem::Image {
                bounds: Bounds::new(point(px(x), px(y)), size(px(draw_w), px(draw_h))),
                image: img.image.clone(),
                corner_radius: 4.0,
            });
        }
        Err(diag) => {
            let msg = format!("Mermaid error: {}", diag.message);
            let run = vec![make_text_run(
                msg.len(),
                PROSE_FONT,
                FontWeight::SEMIBOLD,
                FontStyle::Normal,
                theme.math_error,
                None,
                None,
                None,
            )];
            let line = shape_single_line(window, &msg, 12.0, &run, (width - 16.0).max(80.0));
            text_items.push(PaintItem::Line {
                origin: point(px(left + 8.0), px(top + 10.0)),
                line_height: px(17.0),
                align: TextAlign::Left,
                bounds: None,
                wrapped: line,
            });
        }
    }
}

fn front_matter_capsule_summary(entries: &[crate::markdown::FrontMatterEntry]) -> String {
    let find_key = |needle: &str| {
        entries
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case(needle))
            .map(|e| e.value.as_str())
    };
    let mut parts: Vec<&str> = Vec::new();
    if let Some(t) = find_key("title") {
        parts.push(t);
    }
    if let Some(v) = find_key("version") {
        parts.push(v);
    } else if let Some(a) = find_key("author") {
        parts.push(a);
    }
    if parts.is_empty()
        && let Some(first) = entries.first()
    {
        return format!("{}: {}", first.key, first.value);
    }
    parts.join("  ·  ")
}

fn truncate_for_single_line(s: &str, max_chars: usize) -> String {
    let limit = max_chars.max(6);
    if s.chars().count() <= limit {
        return s.to_string();
    }
    let mut out: String = s.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn build_yaml_line_runs(text: &str, is_delim: bool, theme: &Theme) -> Vec<TextRun> {
    if text.is_empty() {
        return vec![make_text_run(
            1,
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            theme.code_text,
            None,
            None,
            None,
        )];
    }
    if is_delim {
        return vec![make_text_run(
            text.len(),
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            theme.syntax_marker,
            None,
            None,
            None,
        )];
    }
    if text.trim_start().starts_with('#') {
        return vec![make_text_run(
            text.len(),
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Italic,
            theme.muted,
            None,
            None,
            None,
        )];
    }
    if let Some(colon) = text.find(':')
        && !text[..colon].trim().is_empty()
        && text[..colon]
            .trim()
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        let key_len = colon + 1;
        let mut runs = vec![make_text_run(
            key_len,
            MONO_FONT,
            FontWeight::SEMIBOLD,
            FontStyle::Normal,
            theme.accent,
            None,
            None,
            None,
        )];
        if key_len < text.len() {
            runs.push(make_text_run(
                text.len() - key_len,
                MONO_FONT,
                FontWeight::NORMAL,
                FontStyle::Normal,
                theme.code_text,
                None,
                None,
                None,
            ));
        }
        return runs;
    }
    vec![make_text_run(
        text.len(),
        MONO_FONT,
        FontWeight::NORMAL,
        FontStyle::Normal,
        theme.code_text,
        None,
        None,
        None,
    )]
}

fn build_mono_highlight_runs(
    text: &str,
    base_color: Hsla,
    highlight: Option<Range<usize>>,
    theme: &Theme,
) -> Vec<TextRun> {
    if text.is_empty() {
        return vec![make_text_run(
            1,
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            base_color,
            None,
            None,
            None,
        )];
    }
    let Some(range) = highlight
        .filter(|r| !r.is_empty() && r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
    else {
        return vec![make_text_run(
            text.len(),
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            base_color,
            None,
            None,
            None,
        )];
    };

    let mut runs = Vec::with_capacity(3);
    if range.start > 0 {
        runs.push(make_text_run(
            range.start,
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            base_color,
            None,
            None,
            None,
        ));
    }
    runs.push(make_text_run(
        range.len(),
        MONO_FONT,
        FontWeight::SEMIBOLD,
        FontStyle::Normal,
        theme.math_error,
        Some(theme.math_error.opacity(0.18)),
        Some(UnderlineStyle {
            color: Some(theme.math_error),
            thickness: px(1.5),
            wavy: true,
        }),
        None,
    ));
    if range.end < text.len() {
        runs.push(make_text_run(
            text.len() - range.end,
            MONO_FONT,
            FontWeight::NORMAL,
            FontStyle::Normal,
            base_color,
            None,
            None,
            None,
        ));
    }
    runs
}

#[allow(clippy::too_many_arguments)]
fn paint_math_error_card(
    window: &Window,
    latex: &str,
    diag: &MathDiagnostic,
    left: f32,
    top: f32,
    width: f32,
    code_size: f32,
    code_line_height: f32,
    viewport_top: f32,
    viewport_bottom: f32,
    theme: &Theme,
    background_items: &mut Vec<PaintItem>,
    text_items: &mut Vec<PaintItem>,
) -> f32 {
    let pad_x = 14.0;
    let pad_y = 10.0;
    let inner_w = (width - pad_x * 2.0).max(120.0);

    let err_msg = format!("Math error: {}", diag.message);
    let err_run = vec![make_text_run(
        err_msg.len(),
        PROSE_FONT,
        FontWeight::SEMIBOLD,
        FontStyle::Normal,
        theme.math_error,
        None,
        None,
        None,
    )];
    let err_line = shape_single_line(window, &err_msg, 12.0, &err_run, inner_w);
    let err_h: f32 = err_line.size(px(17.0)).height.into();

    // Shape raw LaTeX lines, highlighting the localized error span if present.
    let mut shaped_src_lines = Vec::new();
    let mut src_total_h = 0.0_f32;
    let mut byte_cursor = 0usize;
    let raw_lines: Vec<&str> = if latex.is_empty() {
        vec!["(empty equation)"]
    } else {
        latex.split('\n').collect()
    };

    for (idx, line_str) in raw_lines.iter().enumerate() {
        let line_start = byte_cursor;
        let line_end = line_start + line_str.len();
        let local_hl = diag.latex_span.as_ref().and_then(|span| {
            let s = span.start.max(line_start);
            let e = span.end.min(line_end);
            if e > s {
                Some((s - line_start)..(e - line_start))
            } else {
                None
            }
        });
        let display_str = if line_str.is_empty() { " " } else { *line_str };
        let runs = build_mono_highlight_runs(
            display_str,
            if latex.is_empty() {
                theme.muted
            } else {
                theme.code_text
            },
            if line_str.is_empty() { None } else { local_hl },
            theme,
        );
        let wrapped = shape_single_line(window, display_str, code_size, &runs, inner_w);
        let h: f32 = wrapped.size(px(code_line_height)).height.into();
        shaped_src_lines.push((wrapped, h));
        src_total_h += h;
        byte_cursor = line_end + usize::from(idx + 1 < raw_lines.len());
    }

    let divider_gap = 7.0;
    let card_h = pad_y + src_total_h + divider_gap + 1.0 + divider_gap + err_h + pad_y;

    if top + card_h >= viewport_top - 60.0 && top <= viewport_bottom + 60.0 {
        background_items.push(PaintItem::Quad(quad(
            Bounds::new(point(px(left), px(top)), size(px(width), px(card_h))),
            Corners::all(px(8.0)),
            theme.math_error.opacity(0.05),
            Edges::all(px(1.0)),
            theme.math_error.opacity(0.35),
            BorderStyle::Solid,
        )));

        let mut sy = top + pad_y;
        for (wrapped, h) in shaped_src_lines {
            text_items.push(PaintItem::Line {
                origin: point(px(left + pad_x), px(sy)),
                line_height: px(code_line_height),
                align: TextAlign::Left,
                bounds: None,
                wrapped,
            });
            sy += h;
        }

        let div_y = top + pad_y + src_total_h + divider_gap;
        background_items.push(PaintItem::Quad(fill(
            Bounds::new(point(px(left + 1.0), px(div_y)), size(px(width - 2.0), px(1.0))),
            theme.math_error.opacity(0.22),
        )));

        text_items.push(PaintItem::Line {
            origin: point(px(left + pad_x), px(div_y + 1.0 + divider_gap)),
            line_height: px(17.0),
            align: TextAlign::Left,
            bounds: None,
            wrapped: err_line,
        });
    }

    card_h
}

#[allow(clippy::too_many_arguments)]
fn paint_mermaid_error_card(
    window: &Window,
    source: &str,
    diag: &DiagramDiagnostic,
    left: f32,
    top: f32,
    width: f32,
    code_size: f32,
    code_line_height: f32,
    viewport_top: f32,
    viewport_bottom: f32,
    theme: &Theme,
    background_items: &mut Vec<PaintItem>,
    text_items: &mut Vec<PaintItem>,
) -> f32 {
    let pad_x = 14.0;
    let pad_y = 10.0;
    let inner_w = (width - pad_x * 2.0).max(120.0);

    let err_msg = format!("Mermaid error: {}", diag.message);
    let err_run = vec![make_text_run(
        err_msg.len(),
        PROSE_FONT,
        FontWeight::SEMIBOLD,
        FontStyle::Normal,
        theme.math_error,
        None,
        None,
        None,
    )];
    let err_line = shape_single_line(window, &err_msg, 12.0, &err_run, inner_w);
    let err_h: f32 = err_line.size(px(17.0)).height.into();

    let max_lines = 14usize;
    let all_lines: Vec<&str> = if source.trim().is_empty() {
        vec!["(empty Mermaid diagram)"]
    } else {
        source.lines().collect()
    };
    let truncated = all_lines.len() > max_lines;
    let shown_lines = &all_lines[..all_lines.len().min(max_lines)];

    let mut shaped_src_lines = Vec::new();
    let mut src_total_h = 0.0_f32;
    for (idx, line_str) in shown_lines.iter().enumerate() {
        let is_err_line = diag.line == Some(idx + 1);
        let display_str = if line_str.is_empty() { " " } else { *line_str };
        let color = if source.trim().is_empty() {
            theme.muted
        } else if is_err_line {
            theme.math_error
        } else {
            theme.code_text
        };
        let bg = if is_err_line {
            Some(theme.math_error.opacity(0.14))
        } else {
            None
        };
        let run = vec![make_text_run(
            display_str.len(),
            MONO_FONT,
            if is_err_line {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            },
            FontStyle::Normal,
            color,
            bg,
            None,
            None,
        )];
        let wrapped = shape_single_line(window, display_str, code_size, &run, inner_w);
        let h: f32 = wrapped.size(px(code_line_height)).height.into();
        shaped_src_lines.push((wrapped, h));
        src_total_h += h;
    }
    if truncated {
        let more = format!("… ({} more lines)", all_lines.len() - max_lines);
        let run = vec![make_text_run(
            more.len(),
            PROSE_FONT,
            FontWeight::NORMAL,
            FontStyle::Italic,
            theme.muted,
            None,
            None,
            None,
        )];
        let wrapped = shape_single_line(window, &more, 11.5, &run, inner_w);
        let h: f32 = wrapped.size(px(code_line_height)).height.into();
        shaped_src_lines.push((wrapped, h));
        src_total_h += h;
    }

    let divider_gap = 7.0;
    let card_h = pad_y + src_total_h + divider_gap + 1.0 + divider_gap + err_h + pad_y;

    if top + card_h >= viewport_top - 60.0 && top <= viewport_bottom + 60.0 {
        background_items.push(PaintItem::Quad(quad(
            Bounds::new(point(px(left), px(top)), size(px(width), px(card_h))),
            Corners::all(px(8.0)),
            theme.math_error.opacity(0.05),
            Edges::all(px(1.0)),
            theme.math_error.opacity(0.35),
            BorderStyle::Solid,
        )));

        let mut sy = top + pad_y;
        for (wrapped, h) in shaped_src_lines {
            text_items.push(PaintItem::Line {
                origin: point(px(left + pad_x), px(sy)),
                line_height: px(code_line_height),
                align: TextAlign::Left,
                bounds: None,
                wrapped,
            });
            sy += h;
        }

        let div_y = top + pad_y + src_total_h + divider_gap;
        background_items.push(PaintItem::Quad(fill(
            Bounds::new(point(px(left + 1.0), px(div_y)), size(px(width - 2.0), px(1.0))),
            theme.math_error.opacity(0.22),
        )));

        text_items.push(PaintItem::Line {
            origin: point(px(left + pad_x), px(div_y + 1.0 + divider_gap)),
            line_height: px(17.0),
            align: TextAlign::Left,
            bounds: None,
            wrapped: err_line,
        });
    }

    card_h
}

fn get_or_render_gpui_math(
    math_cache: &mut MathCache,
    ui_cache: &mut HashMap<MathCacheKey, GpuiMathImage>,
    latex: &str,
    opts: MathRenderOptions,
) -> Option<GpuiMathImage> {
    get_or_render_gpui_math_result(math_cache, ui_cache, latex, opts).ok()
}

fn get_or_render_gpui_math_result(
    math_cache: &mut MathCache,
    ui_cache: &mut HashMap<MathCacheKey, GpuiMathImage>,
    latex: &str,
    opts: MathRenderOptions,
) -> Result<GpuiMathImage, MathDiagnostic> {
    let key = MathCacheKey::new(latex, opts);
    if let Some(cached) = ui_cache.get(&key) {
        return Ok(cached.clone());
    }
    let rendered = math_cache.get_or_render(MathEngine::global(), latex, opts)?;
    let gpui_img = rendered_math_to_gpui(&rendered).ok_or_else(|| MathDiagnostic {
        message: "Failed to convert math bitmap".to_string(),
        latex_span: None,
        typst_snippet: None,
    })?;
    if ui_cache.len() > 4096 {
        ui_cache.clear();
    }
    ui_cache.insert(key, gpui_img.clone());
    Ok(gpui_img)
}

/// Fast O(1) heuristic height estimator for off-screen virtualized blocks.
/// Replaced automatically with exact measured height as soon as a block scrolls near the viewport.
fn estimate_block_height(
    block: &crate::markdown::VisualBlock,
    buffer: &crate::editor::DocumentBuffer,
    content_width: f32,
    base_size: f32,
    body_line_height: f32,
    code_line_height: f32,
    theme: &Theme,
) -> f32 {
    let avg_char_w = (base_size * 0.50).max(5.0);
    let chars_per_line = (content_width / avg_char_w).max(20.0);

    match &block.kind {
        VisualBlockKind::FrontMatter { .. } => 44.0,
        VisualBlockKind::BlankLine => body_line_height * 0.85,
        VisualBlockKind::ThematicBreak => body_line_height + 20.0,
        VisualBlockKind::TableOfContents => 160.0,
        VisualBlockKind::Heading { level, .. } => {
            let font_size = theme.heading_font_size(base_size, *level);
            let lh = font_size * 1.32;
            let top_gap = match level {
                1 => 20.0,
                2 => 16.0,
                3 => 12.0,
                _ => 8.0,
            };
            let bottom_gap = if *level <= 2 { 10.0 } else { 6.0 };
            let text_bytes = block.byte_range.len() as f32;
            let h_cpl = (content_width / (font_size * 0.54).max(6.0)).max(12.0);
            let rows = (text_bytes / h_cpl).ceil().max(1.0);
            top_gap + rows * lh + bottom_gap
        }
        VisualBlockKind::Paragraph
        | VisualBlockKind::BlockQuote { .. }
        | VisualBlockKind::ListItem { .. }
        | VisualBlockKind::ListContinuation { .. }
        | VisualBlockKind::FootnoteDef { .. } => {
            let text_bytes = block.byte_range.len() as f32;
            let rows = (text_bytes / chars_per_line).ceil().max(1.0);
            rows * body_line_height + 3.0
        }
        VisualBlockKind::CodeBlock { content_lines, .. } => {
            let n = content_lines.len().max(1) as f32;
            18.0 + 24.0 + n * code_line_height
        }
        VisualBlockKind::Mermaid { .. } => 240.0,
        VisualBlockKind::DisplayMath { .. } => 76.0,
        VisualBlockKind::Table { rows, .. } => {
            let n = rows.len().max(2) as f32;
            22.0 + n * (base_size * 1.45 + 16.0)
        }
        VisualBlockKind::ImageBlock { .. } => {
            let _ = buffer;
            220.0
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_math_preview(
    window: &Window,
    rendered: &Result<GpuiMathImage, MathDiagnostic>,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    theme: &Theme,
    overlay_items: &mut Vec<PaintItem>,
    text_items: &mut Vec<PaintItem>,
) {
    match rendered {
        Ok(img) => {
            let scale = (width / img.logical_width.max(1.0)).min(1.0);
            let draw_w = img.logical_width * scale;
            let draw_h = img.logical_height * scale;
            let x = left + (width - draw_w) * 0.5;
            let y = top + (height - draw_h) * 0.5;
            overlay_items.push(PaintItem::Image {
                bounds: Bounds::new(point(px(x), px(y)), size(px(draw_w), px(draw_h))),
                image: img.image.clone(),
                corner_radius: 0.0,
            });
        }
        Err(diag) => {
            let msg = format!("Math error: {}", diag.message);
            let run = vec![make_text_run(
                msg.len(),
                PROSE_FONT,
                FontWeight::SEMIBOLD,
                FontStyle::Normal,
                theme.math_error,
                None,
                None,
                None,
            )];
            let line = shape_single_line(window, &msg, 12.0, &run, (width - 28.0).max(120.0));
            text_items.push(PaintItem::Line {
                origin: point(px(left + 14.0), px(top + 8.0)),
                line_height: px(17.0),
                align: TextAlign::Left,
                bounds: None,
                wrapped: line,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_table_toolbar(
    window: &Window,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    loc: Option<&crate::markdown::TableLocation>,
    in_source_mode: bool,
    hovered: Option<TableAction>,
    theme: &Theme,
    background_items: &mut Vec<PaintItem>,
    text_items: &mut Vec<PaintItem>,
    hit_regions: &mut Vec<HitRegion>,
) {
    let can_del_row = loc.is_some_and(|l| l.row > 0 && l.row_count > 1);
    let can_del_col = loc.is_some_and(|l| l.col_count > 1);
    let active_align = loc.map(|l| l.col_alignment).unwrap_or(TableAlignment::None);

    let bar_bounds = Bounds::new(point(px(left), px(top)), size(px(width), px(height)));
    background_items.push(PaintItem::Quad(quad(
        bar_bounds,
        Corners::all(px(6.0)),
        theme.surface,
        Edges::all(px(1.0)),
        theme.border,
        BorderStyle::Solid,
    )));

    enum BarEntry {
        Btn {
            label: &'static str,
            action: TableAction,
            enabled: bool,
            active: bool,
            danger: bool,
        },
        Sep,
    }

    let entries = [
        BarEntry::Btn {
            label: "+Row",
            action: TableAction::InsertRowBelow,
            enabled: true,
            active: false,
            danger: false,
        },
        BarEntry::Btn {
            label: "−Row",
            action: TableAction::DeleteRow,
            enabled: can_del_row,
            active: false,
            danger: false,
        },
        BarEntry::Btn {
            label: "+Col",
            action: TableAction::InsertColumnRight,
            enabled: true,
            active: false,
            danger: false,
        },
        BarEntry::Btn {
            label: "−Col",
            action: TableAction::DeleteColumn,
            enabled: can_del_col,
            active: false,
            danger: false,
        },
        BarEntry::Sep,
        BarEntry::Btn {
            label: "Left",
            action: TableAction::AlignLeft,
            enabled: true,
            active: matches!(active_align, TableAlignment::Left | TableAlignment::None),
            danger: false,
        },
        BarEntry::Btn {
            label: "Center",
            action: TableAction::AlignCenter,
            enabled: true,
            active: active_align == TableAlignment::Center,
            danger: false,
        },
        BarEntry::Btn {
            label: "Right",
            action: TableAction::AlignRight,
            enabled: true,
            active: active_align == TableAlignment::Right,
            danger: false,
        },
        BarEntry::Sep,
        BarEntry::Btn {
            label: "Format",
            action: TableAction::FormatTable,
            enabled: true,
            active: false,
            danger: false,
        },
        BarEntry::Btn {
            label: if in_source_mode { "WYSIWYG" } else { "Source" },
            action: TableAction::ToggleSource,
            enabled: true,
            active: in_source_mode,
            danger: false,
        },
        BarEntry::Sep,
        BarEntry::Btn {
            label: "Delete",
            action: TableAction::DeleteTable,
            enabled: true,
            active: false,
            danger: true,
        },
    ];

    let font_size = 11.5;
    let btn_h = (height - 6.0).max(18.0);
    let btn_y = top + (height - btn_h) * 0.5;
    let mut x = left + 6.0;

    for entry in entries {
        match entry {
            BarEntry::Sep => {
                background_items.push(PaintItem::Quad(fill(
                    Bounds::new(point(px(x + 2.0), px(top + 6.0)), size(px(1.0), px(height - 12.0))),
                    theme.border,
                )));
                x += 8.0;
            }
            BarEntry::Btn {
                label,
                action,
                enabled,
                active,
                danger,
            } => {
                let is_hovered = enabled && hovered == Some(action);
                let text_color = if !enabled {
                    theme.syntax_marker
                } else if danger {
                    theme.math_error
                } else if active {
                    theme.accent
                } else {
                    theme.text
                };
                let weight = if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                };
                let run = vec![make_text_run(
                    label.len(),
                    PROSE_FONT,
                    weight,
                    FontStyle::Normal,
                    text_color,
                    None,
                    None,
                    None,
                )];
                let shaped = window.text_system().shape_line(
                    SharedString::from(label),
                    px(font_size),
                    &run,
                    None,
                );
                let tw: f32 = shaped.width.into();
                let pad_x = 7.0;
                let btn_w = tw + pad_x * 2.0;
                if x + btn_w > left + width - 4.0 {
                    break;
                }
                let btn_bounds = Bounds::new(point(px(x), px(btn_y)), size(px(btn_w), px(btn_h)));

                if active {
                    background_items.push(PaintItem::Quad(
                        fill(btn_bounds, theme.accent.opacity(0.14)).corner_radii(px(4.0)),
                    ));
                } else if is_hovered {
                    let hover_bg = if danger {
                        theme.math_error.opacity(0.12)
                    } else {
                        theme.surface_hover
                    };
                    background_items.push(PaintItem::Quad(
                        fill(btn_bounds, hover_bg).corner_radii(px(4.0)),
                    ));
                }

                text_items.push(PaintItem::ShapedSegment {
                    origin: point(px(x + pad_x), px(btn_y)),
                    line_height: px(btn_h),
                    shaped: Arc::new(shaped),
                });

                if enabled {
                    hit_regions.push(HitRegion::TableAction {
                        bounds: btn_bounds,
                        action,
                    });
                }
                x += btn_w + 3.0;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_gfm_table(
    window: &Window,
    rows: &[TableRow],
    alignments: &[TableAlignment],
    left: f32,
    top: f32,
    width: f32,
    font_size: f32,
    viewport_top: f32,
    viewport_bottom: f32,
    theme: &Theme,
    background_items: &mut Vec<PaintItem>,
    text_items: &mut Vec<PaintItem>,
) -> f32 {
    let col_count = rows
        .iter()
        .map(|r| r.cells.len())
        .max()
        .unwrap_or(0)
        .max(alignments.len());
    if col_count == 0 {
        return 0.0;
    }
    let col_w = width / (col_count as f32);
    let cell_pad_x = 12.0;
    let cell_pad_y = 8.0;
    let cell_lh = font_size * 1.45;

    let mut y = 0.0;
    for row in rows {
        let mut shaped_cells = Vec::with_capacity(col_count);
        let mut row_h = cell_lh + cell_pad_y * 2.0;

        for ci in 0..col_count {
            let text = row
                .cells
                .get(ci)
                .map(|c| c.text.as_str())
                .unwrap_or("");
            let weight = if row.is_header {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            };
            let color = if row.is_header {
                theme.heading
            } else {
                theme.text
            };
            let display = if text.is_empty() { " " } else { text };
            let run = vec![make_text_run(
                display.len(),
                PROSE_FONT,
                weight,
                FontStyle::Normal,
                color,
                None,
                None,
                None,
            )];
            let wrapped = shape_single_line(
                window,
                display,
                font_size,
                &run,
                (col_w - cell_pad_x * 2.0).max(40.0),
            );
            let h: f32 = wrapped.size(px(cell_lh)).height.into();
            row_h = row_h.max(h + cell_pad_y * 2.0);
            shaped_cells.push(wrapped);
        }

        let row_y = top + y;
        if row_y + row_h >= viewport_top - 40.0 && row_y <= viewport_bottom + 40.0 {
            let row_bg = if row.is_header {
                theme.table_header_bg
            } else {
                theme.bg
            };
            background_items.push(PaintItem::Quad(quad(
                Bounds::new(point(px(left), px(row_y)), size(px(width), px(row_h))),
                Corners::all(px(0.0)),
                row_bg,
                Edges::all(px(1.0)),
                theme.border,
                BorderStyle::Solid,
            )));

            for (ci, wrapped) in shaped_cells.into_iter().enumerate() {
                let cell_left = left + (ci as f32) * col_w;
                if ci > 0 {
                    background_items.push(PaintItem::Quad(fill(
                        Bounds::new(point(px(cell_left), px(row_y)), size(px(1.0), px(row_h))),
                        theme.border,
                    )));
                }
                let align = match alignments.get(ci).copied().unwrap_or(TableAlignment::None) {
                    TableAlignment::Center => TextAlign::Center,
                    TableAlignment::Right => TextAlign::Right,
                    _ => TextAlign::Left,
                };
                let cell_text_bounds = Bounds::new(
                    point(px(cell_left + cell_pad_x), px(row_y + cell_pad_y)),
                    size(px((col_w - cell_pad_x * 2.0).max(20.0)), px(row_h - cell_pad_y * 2.0)),
                );
                text_items.push(PaintItem::Line {
                    origin: cell_text_bounds.origin,
                    line_height: px(cell_lh),
                    align,
                    bounds: Some(cell_text_bounds),
                    wrapped,
                });
            }
        }
        y += row_h;
    }

    y
}

fn load_local_image(
    cache: &mut HashMap<PathBuf, Option<Arc<RenderImage>>>,
    base_dir: Option<&std::path::Path>,
    url: &str,
) -> Option<Arc<RenderImage>> {
    if url.starts_with("http://") || url.starts_with("https://") {
        return None;
    }
    let path = {
        let p = PathBuf::from(url);
        if p.is_absolute() {
            p
        } else if let Some(dir) = base_dir {
            dir.join(p)
        } else {
            p
        }
    };
    if let Some(entry) = cache.get(&path) {
        return entry.clone();
    }
    let loaded = std::fs::read(&path)
        .ok()
        .and_then(|bytes| image::load_from_memory(&bytes).ok())
        .map(|dyn_img| {
            let mut rgba = dyn_img.to_rgba8();
            for px_bytes in rgba.as_chunks_mut::<4>().0 {
                px_bytes.swap(0, 2);
            }
            let frame = Frame::new(rgba);
            Arc::new(RenderImage::new(SmallVec::from_const([frame])))
        });
    cache.insert(path, loaded.clone());
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_hidden_when_content_fits_viewport() {
        let vp = Bounds::new(point(px(0.0), px(100.0)), size(px(900.0), px(600.0)));
        assert!(ScrollbarMetrics::compute(vp, 500.0, 0.0, false).is_none());
        assert!(ScrollbarMetrics::compute(vp, 600.0, 0.0, false).is_none());
    }

    #[test]
    fn scrollbar_geometry_and_drag_mapping_are_accurate() {
        let vp = Bounds::new(point(px(0.0), px(100.0)), size(px(900.0), px(600.0)));
        let sb_top = ScrollbarMetrics::compute(vp, 1800.0, 0.0, false).expect("scrollbar expected");
        assert!((sb_top.max_scroll - 1200.0).abs() < 0.01);
        assert!(sb_top.thumb_height >= 32.0);
        assert!((f32::from(sb_top.thumb_bounds.top()) - sb_top.track_top).abs() < 0.01);

        // At bottom scroll, thumb bottom reaches track bottom.
        let sb_bottom =
            ScrollbarMetrics::compute(vp, 1800.0, 1200.0, true).expect("scrollbar expected");
        assert_eq!(f32::from(sb_bottom.thumb_bounds.size.width), 8.0);
        let thumb_bottom = f32::from(sb_bottom.thumb_bounds.bottom());
        let track_bottom = sb_bottom.track_top + sb_bottom.track_height;
        assert!((thumb_bottom - track_bottom).abs() < 0.5);

        // Dragging midpoint maps to half of max_scroll.
        let mid_top = sb_top.track_top + (sb_top.track_height - sb_top.thumb_height) * 0.5;
        assert!((sb_top.scroll_y_for_thumb_top(mid_top) - 600.0).abs() < 0.5);
    }

    #[test]
    fn apply_row_heights_expands_only_rows_with_tall_inline_math() {
        let mut rows = vec![
            VisualRow {
                display_range: 0..20,
                trimmed_end: 19,
                justified_words: None,
                y_offset: 0.0,
                height: 0.0,
            },
            VisualRow {
                display_range: 20..50,
                trimmed_end: 49,
                justified_words: None,
                y_offset: 0.0,
                height: 0.0,
            },
            VisualRow {
                display_range: 50..70,
                trimmed_end: 70,
                justified_words: None,
                y_offset: 0.0,
                height: 0.0,
            },
        ];

        let rendered_math = crate::math::MathEngine::global()
            .render_latex(
                r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
                crate::math::MathRenderOptions {
                    font_size_px: 16.0,
                    display_mode: false,
                    ..Default::default()
                },
            )
            .expect("render inline quadratic formula");
        let img = rendered_math_to_gpui(&rendered_math).expect("gpui image");
        let tall_h = img.logical_height;
        assert!(tall_h > 26.4, "expected tall fraction > 26.4px, got {tall_h}");

        let base_lh = 26.4_f32;
        let total = apply_row_heights(&mut rows, base_lh, &[(25..40, img)]);

        assert!((rows[0].y_offset - 0.0).abs() < 0.01);
        assert!((rows[0].height - base_lh).abs() < 0.01);
        assert!((rows[1].y_offset - base_lh).abs() < 0.01);
        assert!((rows[1].height - (tall_h + 4.0)).abs() < 0.01);
        assert!((rows[2].y_offset - (base_lh + tall_h + 4.0)).abs() < 0.01);
        assert!((rows[2].height - base_lh).abs() < 0.01);
        assert!((total - (base_lh * 2.0 + tall_h + 4.0)).abs() < 0.01);
    }

    #[test]
    fn scrollbar_markers_map_lines_coalesce_nearby_and_prioritize_errors() {
        use crate::lint::LintCategory;
        use crate::markdown::VisualBlock;

        let vp = Bounds::new(point(px(0.0), px(100.0)), size(px(900.0), px(600.0)));
        let sb = ScrollbarMetrics::compute(vp, 2000.0, 0.0, false).expect("scrollbar expected");

        let blocks = vec![
            VisualBlock {
                line_range: 0..10,
                byte_range: 0..100,
                kind: VisualBlockKind::Paragraph,
            },
            VisualBlock {
                line_range: 10..20,
                byte_range: 100..200,
                kind: VisualBlockKind::Paragraph,
            },
            VisualBlock {
                line_range: 20..30,
                byte_range: 200..300,
                kind: VisualBlockKind::Paragraph,
            },
        ];
        let heights = vec![600.0, 700.0, 650.0];

        let mk = |line: usize, severity: LintSeverity, msg: &str| LintDiagnostic {
            file: PathBuf::from("test.md"),
            line,
            col: 1,
            severity,
            category: LintCategory::InlineMath,
            message: msg.to_string(),
            source: String::new(),
            highlight_span: None,
        };

        // Two diagnostics on the same line (warning + error) should coalesce into a single Error marker,
        // and a distant diagnostic near the bottom should produce a separate marker lower on the track.
        let diags = vec![
            mk(2, LintSeverity::Warning, "broken link"),
            mk(2, LintSeverity::Error, "bad math"),
            mk(28, LintSeverity::Warning, "missing image"),
        ];

        let markers = compute_scrollbar_markers(&sb, &diags, &blocks, &heights, 2000.0);
        assert_eq!(markers.len(), 2, "expected 2 coalesced markers, got {markers:?}");
        assert_eq!(markers[0].severity, LintSeverity::Error);
        assert_eq!(markers[0].line, 2);
        assert_eq!(markers[1].severity, LintSeverity::Warning);
        assert_eq!(markers[1].line, 28);
        assert!(
            f32::from(markers[0].bounds.top()) < f32::from(markers[1].bounds.top()),
            "earlier line should sit higher on the scrollbar track"
        );
        for m in &markers {
            assert!(f32::from(m.bounds.top()) >= sb.track_top);
            assert!(f32::from(m.bounds.bottom()) <= sb.track_top + sb.track_height + 0.5);
        }
    }
}
