use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, Element, ElementId,
    ElementInputHandler, Entity, Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla,
    LayoutId, PaintQuad, Pixels, Point, RenderImage, SharedString, StrikethroughStyle, Style,
    TextAlign, TextRun, UnderlineStyle, Window, WrappedLine, fill, point, px, quad, relative, rgba,
    size, swap_rgba_pa_to_bgra,
};
use image::{Frame, RgbaImage};
use smallvec::SmallVec;

use crate::diagram::{MermaidCache, MermaidCacheKey, MermaidRenderOptions, RenderedDiagram};
use crate::markdown::{
    InlineStyle, ProjectedLine, SyntaxHighlighter, TableAlignment, TableRow, VisualBlockKind,
    project_line,
};
use crate::math::{MathCache, MathCacheKey, MathEngine, MathRenderOptions, RenderedMath};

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

/// One laid-out editable line stored in `LayoutSnapshot` for painting & hit-testing.
pub struct LaidOutLine {
    pub bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    pub wrapped: Arc<WrappedLine>,
    pub projection: ProjectedLine,
    pub inline_math_images: Vec<(Range<usize>, GpuiMathImage)>,
    pub text_align: TextAlign,
}

/// Interactive hitbox for checkboxes, collapsed display math, tables, or links.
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
}

impl LayoutSnapshot {
    pub fn max_scroll(&self) -> f32 {
        let vh: f32 = self.viewport_bounds.size.height.into();
        (self.total_content_height - vh).max(0.0)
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

    /// Maps a window point to the closest buffer byte offset.
    pub fn buffer_offset_for_point(&self, pos: Point<Pixels>) -> Option<usize> {
        if let Some(target) = self.focus_region_at(pos) {
            return Some(target);
        }
        if self.lines.is_empty() {
            return Some(0);
        }

        // Find the line whose vertical span contains `pos.y`, or the closest line vertically.
        let mut best_line: Option<&LaidOutLine> = None;
        let mut best_dist = f32::INFINITY;

        for line in &self.lines {
            let top: f32 = line.bounds.top().into();
            let bottom: f32 = line.bounds.bottom().into();
            let py: f32 = pos.y.into();
            if py >= top && py <= bottom {
                best_line = Some(line);
                break;
            }
            let dist = if py < top { top - py } else { py - bottom };
            if dist < best_dist {
                best_dist = dist;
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
        let disp_idx = match line
            .wrapped
            .closest_index_for_position(local, line.line_height)
        {
            Ok(i) | Err(i) => i,
        };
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
                    .wrapped
                    .position_for_index(disp, line.line_height)
                    .unwrap_or_else(|| point(px(0.0), px(0.0)));
                return Some(Bounds::new(
                    line.bounds.origin + pos,
                    size(px(2.0), line.line_height),
                ));
            }
        }
        None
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

            // Measure single NBSP width in body prose font once per frame.
            let nbsp_width = measure_nbsp_width(window, base_size, theme.text);
            let mut heading_nbsp: [Option<f32>; 7] = [None; 7];

            let mut cursor_y = TOP_PADDING;

            let parsed_ref = &tab.parsed;
            let buffer = &tab.editor.buffer;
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

                        if screen_y + h >= viewport_top - 40.0 && screen_y <= viewport_bottom + 40.0 {
                            paint_line_selection_and_caret(
                                &wrapped,
                                &proj,
                                line_bounds,
                                px(h),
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

                        snapshot.lines.push(LaidOutLine {
                            bounds: line_bounds,
                            line_height: px(h),
                            wrapped,
                            projection: proj,
                            inline_math_images: Vec::new(),
                            text_align: TextAlign::Left,
                        });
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
                            if sy + h >= viewport_top - 40.0 && sy <= viewport_bottom + 40.0 {
                                paint_line_selection_and_caret(
                                    &wrapped,
                                    &proj,
                                    lb,
                                    px(body_line_height),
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
                                    wrapped: wrapped.clone(),
                                });
                            }
                            snapshot.lines.push(LaidOutLine {
                                bounds: lb,
                                line_height: px(body_line_height),
                                wrapped,
                                projection: proj,
                                inline_math_images: Vec::new(),
                                text_align: TextAlign::Left,
                            });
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
                            if screen_y + h >= viewport_top - 40.0 && screen_y <= viewport_bottom + 40.0 {
                                paint_line_selection_and_caret(
                                    &wrapped,
                                    &proj,
                                    line_bounds,
                                    px(h),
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
                                    wrapped: wrapped.clone(),
                                });
                            }
                            snapshot.lines.push(LaidOutLine {
                                bounds: line_bounds,
                                line_height: px(h),
                                wrapped,
                                projection: proj,
                                inline_math_images: Vec::new(),
                                text_align: TextAlign::Left,
                            });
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
                        let total_h: f32 = wrapped.size(px(lh)).height.into();
                        let screen_y = viewport_top + cursor_y - scroll_y;
                        let line_bounds = Bounds::new(
                            point(px(content_left), px(screen_y)),
                            size(px(content_width), px(total_h)),
                        );

                        let inline_math_images = collect_inline_math_images(&proj, &math_slots_rendered);

                        if screen_y + total_h >= viewport_top - 60.0
                            && screen_y <= viewport_bottom + 60.0
                        {
                            paint_line_selection_and_caret(
                                &wrapped,
                                &proj,
                                line_bounds,
                                px(lh),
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
                                line_height: px(lh),
                                align: TextAlign::Left,
                                bounds: Some(line_bounds),
                                wrapped: wrapped.clone(),
                            });
                            paint_inline_math_slots(
                                &wrapped,
                                line_bounds,
                                px(lh),
                                &inline_math_images,
                                &mut overlay_items,
                            );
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

                        register_link_hitboxes(&wrapped, &proj, line_bounds, px(lh), &mut snapshot.hit_regions);
                        snapshot.lines.push(LaidOutLine {
                            bounds: line_bounds,
                            line_height: px(lh),
                            wrapped,
                            projection: proj,
                            inline_math_images,
                            text_align: TextAlign::Left,
                        });
                        cursor_y += total_h + bottom_gap;
                    }

                    VisualBlockKind::Paragraph
                    | VisualBlockKind::BlockQuote { .. }
                    | VisualBlockKind::ListItem { .. }
                    | VisualBlockKind::FootnoteDef { .. } => {
                        let line_idx = block.line_range.start;
                        let line_range = buffer.line_content_range(line_idx);
                        let line_text = buffer.slice(line_range.clone());
                        let inlines = parsed_ref.inlines_in(line_range.clone());

                        let (indent_px, prefix_len, hide_unfocused, always_hide, text_color) =
                            match &block.kind {
                                VisualBlockKind::BlockQuote { depth, prefix_len } => (
                                    (*depth as f32) * 18.0,
                                    *prefix_len,
                                    true,
                                    false,
                                    theme.blockquote_text,
                                ),
                                VisualBlockKind::ListItem {
                                    depth, prefix_len, ..
                                } => (
                                    26.0 + (*depth as f32) * 22.0,
                                    *prefix_len,
                                    false,
                                    true,
                                    theme.text,
                                ),
                                VisualBlockKind::FootnoteDef { prefix_len, .. } => {
                                    (24.0, *prefix_len, true, false, theme.muted)
                                }
                                _ => (0.0, 0, false, false, theme.text),
                            };

                        let avail_width = (content_width - indent_px).max(120.0);
                        let mut math_slots_rendered: HashMap<String, GpuiMathImage> = HashMap::new();

                        let proj = project_line(
                            &line_text,
                            line_range.start,
                            prefix_len,
                            hide_unfocused,
                            always_hide,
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
                                let slots = ((img.logical_width + 4.0) / nbsp_width).ceil().max(1.0) as usize;
                                math_slots_rendered.insert(latex.to_string(), img);
                                Some(slots)
                            },
                        );

                        let (shaped_text, runs) = build_runs_for_projection(
                            &proj,
                            PROSE_FONT,
                            FontWeight::NORMAL,
                            text_color,
                            &theme,
                        );
                        let wrapped =
                            shape_single_line(window, &shaped_text, base_size, &runs, avail_width);
                        let total_h: f32 = wrapped.size(px(body_line_height)).height.into();
                        let screen_y = viewport_top + cursor_y - scroll_y;
                        let line_bounds = Bounds::new(
                            point(px(content_left + indent_px), px(screen_y)),
                            size(px(avail_width), px(total_h)),
                        );

                        let inline_math_images = collect_inline_math_images(&proj, &math_slots_rendered);

                        if screen_y + total_h >= viewport_top - 60.0
                            && screen_y <= viewport_bottom + 60.0
                        {
                            // Draw block decorations (blockquote bar, list bullet/number/checkbox, footnote badge).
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
                                        let box_y = screen_y + (body_line_height - box_size) * 0.5;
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
                                            origin: point(px(marker_x - 2.0), px(screen_y)),
                                            line_height: px(body_line_height),
                                            align: TextAlign::Left,
                                            bounds: None,
                                            wrapped: num_line,
                                        });
                                    } else {
                                        // Crisp circular bullet dot.
                                        let dot = 5.5;
                                        let dot_y = screen_y + (body_line_height - dot) * 0.5;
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

                            paint_line_selection_and_caret(
                                &wrapped,
                                &proj,
                                line_bounds,
                                px(body_line_height),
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
                                line_height: px(body_line_height),
                                align: TextAlign::Left,
                                bounds: Some(line_bounds),
                                wrapped: wrapped.clone(),
                            });
                            paint_inline_math_slots(
                                &wrapped,
                                line_bounds,
                                px(body_line_height),
                                &inline_math_images,
                                &mut overlay_items,
                            );
                        }

                        register_link_hitboxes(
                            &wrapped,
                            &proj,
                            line_bounds,
                            px(body_line_height),
                            &mut snapshot.hit_regions,
                        );
                        snapshot.lines.push(LaidOutLine {
                            bounds: line_bounds,
                            line_height: px(body_line_height),
                            wrapped,
                            projection: proj,
                            inline_math_images,
                            text_align: TextAlign::Left,
                        });
                        cursor_y += total_h + 3.0;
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
                            if sy + sh >= viewport_top - 60.0 && sy <= viewport_bottom + 60.0 {
                                paint_line_selection_and_caret(
                                    &wrapped,
                                    &proj,
                                    line_bounds,
                                    px(code_line_height),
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
                                    wrapped: wrapped.clone(),
                                });
                            }
                            snapshot.lines.push(LaidOutLine {
                                bounds: line_bounds,
                                line_height: px(code_line_height),
                                wrapped,
                                projection: proj,
                                inline_math_images: Vec::new(),
                                text_align: TextAlign::Left,
                            });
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
                        let max_diagram_h = 460.0_f32;
                        let preview_h = match &rendered_res {
                            Ok(img) => {
                                let scale = (max_diagram_w / img.logical_width.max(1.0))
                                    .min(max_diagram_h / img.logical_height.max(1.0))
                                    .min(1.0);
                                (img.logical_height * scale).max(40.0) + 28.0
                            }
                            Err(_) => 38.0,
                        };

                        if block_focused {
                            // Focused: editable Mermaid source on top + live rendered diagram preview below!
                            let card_start_y = cursor_y;
                            let pad_x = 14.0;
                            let inner_w = (content_width - pad_x * 2.0).max(120.0);
                            cursor_y += 10.0;

                            let mut src_lines = Vec::new();
                            for li in block.line_range.clone() {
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
                                let color = if is_fence {
                                    theme.syntax_marker
                                } else {
                                    theme.code_text
                                };
                                let runs = vec![make_text_run(
                                    proj.display_text.len().max(1),
                                    MONO_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    color,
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
                                paint_line_selection_and_caret(
                                    &wrapped,
                                    &proj,
                                    lb,
                                    px(code_line_height),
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
                                    wrapped: wrapped.clone(),
                                });
                                snapshot.lines.push(LaidOutLine {
                                    bounds: lb,
                                    line_height: px(code_line_height),
                                    wrapped,
                                    projection: proj,
                                    inline_math_images: Vec::new(),
                                    text_align: TextAlign::Left,
                                });
                            }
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

                        let preview_h = match &rendered_res {
                            Ok(img) => img.logical_height.max(24.0) + 20.0,
                            Err(_) => 34.0,
                        };

                        if block_focused {
                            // MarkText-style split card: editable LaTeX source on top + live Typst preview below!
                            let card_start_y = cursor_y;
                            let pad_x = 14.0;
                            let inner_w = (content_width - pad_x * 2.0).max(120.0);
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
                                let runs = vec![make_text_run(
                                    proj.display_text.len().max(1),
                                    MONO_FONT,
                                    FontWeight::NORMAL,
                                    FontStyle::Normal,
                                    color,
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
                                paint_line_selection_and_caret(
                                    &wrapped,
                                    &proj,
                                    lb,
                                    px(code_line_height),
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
                                    wrapped: wrapped.clone(),
                                });
                                snapshot.lines.push(LaidOutLine {
                                    bounds: lb,
                                    line_height: px(code_line_height),
                                    wrapped,
                                    projection: proj,
                                    inline_math_images: Vec::new(),
                                    text_align: TextAlign::Left,
                                });
                            }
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
                        if block_focused {
                            // Focused: monospace editable rows + live rendered GFM table below!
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
                                paint_line_selection_and_caret(
                                    &wrapped,
                                    &proj,
                                    lb,
                                    px(code_line_height),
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
                                    wrapped: wrapped.clone(),
                                });
                                snapshot.lines.push(LaidOutLine {
                                    bounds: lb,
                                    line_height: px(code_line_height),
                                    wrapped,
                                    projection: proj,
                                    inline_math_images: Vec::new(),
                                    text_align: TextAlign::Left,
                                });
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
                            let sy = viewport_top + cursor_y - scroll_y;
                            let table_h = paint_gfm_table(
                                window,
                                rows,
                                alignments,
                                content_left,
                                sy,
                                content_width,
                                base_size * 0.94,
                                viewport_top,
                                viewport_bottom,
                                &theme,
                                &mut background_items,
                                &mut text_items,
                            );
                            snapshot.hit_regions.push(HitRegion::FocusRange {
                                bounds: Bounds::new(
                                    point(px(content_left), px(sy)),
                                    size(px(content_width), px(table_h)),
                                ),
                                target_byte: block.byte_range.start,
                            });
                            cursor_y += table_h;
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
                            paint_line_selection_and_caret(
                                &wrapped,
                                &proj,
                                lb,
                                px(code_line_height),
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
                                wrapped: wrapped.clone(),
                            });
                            snapshot.lines.push(LaidOutLine {
                                bounds: lb,
                                line_height: px(code_line_height),
                                wrapped,
                                projection: proj,
                                inline_math_images: Vec::new(),
                                text_align: TextAlign::Left,
                            });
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
        let family = if s.code || s.syntax_marker || s.math_source {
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
        let color = if s.syntax_marker {
            theme.syntax_marker
        } else if s.link || s.footnote_ref || s.math_source {
            theme.accent
        } else if s.code {
            theme.code_text
        } else {
            default_color
        };
        let bg = if s.code {
            Some(theme.inline_code_bg)
        } else if s.math_source {
            Some(theme.surface)
        } else {
            None
        };
        let underline = if s.link {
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

#[allow(clippy::too_many_arguments)]
fn paint_line_selection_and_caret(
    wrapped: &WrappedLine,
    proj: &ProjectedLine,
    line_bounds: Bounds<Pixels>,
    line_height: Pixels,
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
        paint_range_rects(wrapped, line_bounds, line_height, d_start..d_end, color, bg_items);
    }

    // 2. IME marked text highlight
    if let Some(marked) = marked_range
        && marked.end > line_buf.start
        && marked.start < line_buf.end
    {
        let d_start = proj.buffer_to_display(marked.start.max(line_buf.start));
        let d_end = proj.buffer_to_display(marked.end.min(line_buf.end));
        paint_range_rects(
            wrapped,
            line_bounds,
            line_height,
            d_start..d_end,
            theme.accent.opacity(0.18),
            bg_items,
        );
    }

    // 3. Selection highlight
    let sel = selection.range();
    if !sel.is_empty() && sel.end >= line_buf.start && sel.start <= line_buf.end {
        let clamped_start = sel.start.max(line_buf.start);
        let clamped_end = sel.end.min(line_buf.end);
        let d_start = proj.buffer_to_display(clamped_start);
        let d_end = proj.buffer_to_display(clamped_end);
        if d_end > d_start {
            paint_range_rects(
                wrapped,
                line_bounds,
                line_height,
                d_start..d_end,
                theme.selection,
                bg_items,
            );
        } else if sel.end > line_buf.end {
            // Highlight empty selected line with a narrow bar.
            bg_items.push(PaintItem::Quad(fill(
                Bounds::new(line_bounds.origin, size(px(8.0), line_height)),
                theme.selection,
            )));
        }
    }

    // 4. Caret
    let head = selection.head;
    if head >= line_buf.start && head <= line_buf.end {
        let disp = proj.buffer_to_display(head);
        let rel_pos = if proj.display_text.is_empty() {
            point(px(0.0), px(0.0))
        } else {
            wrapped
                .position_for_index(disp, line_height)
                .unwrap_or_else(|| point(px(0.0), px(0.0)))
        };
        let caret_rect = Bounds::new(
            point(line_bounds.left() + rel_pos.x, line_bounds.top() + rel_pos.y + px(2.0)),
            size(px(2.0), (line_height - px(4.0)).max(px(12.0))),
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
    wrapped: &WrappedLine,
    line_bounds: Bounds<Pixels>,
    line_height: Pixels,
    disp_range: Range<usize>,
    color: Hsla,
    out: &mut Vec<PaintItem>,
) {
    if disp_range.is_empty() {
        return;
    }
    let Some(start_pos) = wrapped.position_for_index(disp_range.start, line_height) else {
        return;
    };
    let Some(end_pos) = wrapped.position_for_index(disp_range.end, line_height) else {
        return;
    };

    let lh_f: f32 = line_height.into();
    let start_row = (f32::from(start_pos.y) / lh_f).round() as usize;
    let end_row = (f32::from(end_pos.y) / lh_f).round() as usize;

    if start_row == end_row {
        let w = (end_pos.x - start_pos.x).max(px(4.0));
        out.push(PaintItem::Quad(
            fill(
                Bounds::new(
                    point(line_bounds.left() + start_pos.x, line_bounds.top() + start_pos.y),
                    size(w, line_height),
                ),
                color,
            )
            .corner_radii(px(2.0)),
        ));
    } else {
        let total_w = line_bounds.size.width;
        // First wrapped row
        out.push(PaintItem::Quad(fill(
            Bounds::new(
                point(line_bounds.left() + start_pos.x, line_bounds.top() + start_pos.y),
                size((total_w - start_pos.x).max(px(4.0)), line_height),
            ),
            color,
        )));
        // Middle full rows
        for row in (start_row + 1)..end_row {
            out.push(PaintItem::Quad(fill(
                Bounds::new(
                    point(line_bounds.left(), line_bounds.top() + px(row as f32 * lh_f)),
                    size(total_w, line_height),
                ),
                color,
            )));
        }
        // Last wrapped row
        if end_pos.x > px(0.0) {
            out.push(PaintItem::Quad(fill(
                Bounds::new(
                    point(line_bounds.left(), line_bounds.top() + end_pos.y),
                    size(end_pos.x, line_height),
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

fn paint_inline_math_slots(
    wrapped: &WrappedLine,
    line_bounds: Bounds<Pixels>,
    line_height: Pixels,
    slots: &[(Range<usize>, GpuiMathImage)],
    overlay_items: &mut Vec<PaintItem>,
) {
    let lh_f: f32 = line_height.into();
    for (disp_range, img) in slots {
        let Some(p_start) = wrapped.position_for_index(disp_range.start, line_height) else {
            continue;
        };
        let Some(p_end) = wrapped.position_for_index(disp_range.end, line_height) else {
            continue;
        };
        let slot_w: f32 = (p_end.x - p_start.x).into();
        let draw_x: f32 = f32::from(line_bounds.left())
            + f32::from(p_start.x)
            + ((slot_w - img.logical_width) * 0.5).max(0.0);
        let draw_y: f32 = f32::from(line_bounds.top())
            + f32::from(p_start.y)
            + (lh_f - img.logical_height) * 0.5;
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

fn register_link_hitboxes(
    wrapped: &WrappedLine,
    proj: &ProjectedLine,
    line_bounds: Bounds<Pixels>,
    line_height: Pixels,
    hit_regions: &mut Vec<HitRegion>,
) {
    let lh_f: f32 = line_height.into();
    let line_w: f32 = line_bounds.size.width.into();
    for link in &proj.links {
        if let (Some(p0), Some(p1)) = (
            wrapped.position_for_index(link.display_range.start, line_height),
            wrapped.position_for_index(link.display_range.end, line_height),
        ) {
            let y0: f32 = p0.y.into();
            let y1: f32 = p1.y.into();
            if (y1 - y0).abs() < lh_f * 0.5 {
                let w = (p1.x - p0.x).max(px(12.0));
                hit_regions.push(HitRegion::Link {
                    bounds: Bounds::new(
                        point(line_bounds.left() + p0.x, line_bounds.top() + p0.y),
                        size(w, line_height),
                    ),
                    url: link.url.clone(),
                });
            } else {
                // Multi-line wrapped link: emit one hitbox per visual line segment.
                let first_w = (line_w - f32::from(p0.x)).max(12.0);
                hit_regions.push(HitRegion::Link {
                    bounds: Bounds::new(
                        point(line_bounds.left() + p0.x, line_bounds.top() + p0.y),
                        size(px(first_w), line_height),
                    ),
                    url: link.url.clone(),
                });
                let mut mid_y = y0 + lh_f;
                while mid_y + lh_f * 0.5 < y1 {
                    hit_regions.push(HitRegion::Link {
                        bounds: Bounds::new(
                            point(line_bounds.left(), line_bounds.top() + px(mid_y)),
                            size(px(line_w), line_height),
                        ),
                        url: link.url.clone(),
                    });
                    mid_y += lh_f;
                }
                let end_x: f32 = p1.x.into();
                if end_x > 0.5 {
                    hit_regions.push(HitRegion::Link {
                        bounds: Bounds::new(
                            point(line_bounds.left(), line_bounds.top() + p1.y),
                            size(px(end_x.max(12.0)), line_height),
                        ),
                        url: link.url.clone(),
                    });
                }
            }
        }
    }
}

fn get_or_render_gpui_mermaid_result(
    diagram_cache: &mut MermaidCache,
    ui_cache: &mut HashMap<MermaidCacheKey, GpuiMathImage>,
    source: &str,
    opts: MermaidRenderOptions,
) -> Result<GpuiMathImage, String> {
    let key = MermaidCacheKey::new(source, opts);
    if let Some(cached) = ui_cache.get(&key) {
        return Ok(cached.clone());
    }
    let rendered = diagram_cache.get_or_render(source, opts)?;
    let gpui_img = rendered_diagram_to_gpui(&rendered)
        .ok_or_else(|| "Failed to convert Mermaid diagram bitmap".to_string())?;
    if ui_cache.len() > 256 {
        ui_cache.clear();
    }
    ui_cache.insert(key, gpui_img.clone());
    Ok(gpui_img)
}

#[allow(clippy::too_many_arguments)]
fn paint_diagram_preview(
    window: &Window,
    rendered: &Result<GpuiMathImage, String>,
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
        Err(err) => {
            let msg = format!("Mermaid error: {err}");
            let run = vec![make_text_run(
                msg.len(),
                MONO_FONT,
                FontWeight::NORMAL,
                FontStyle::Normal,
                theme.math_error,
                None,
                None,
                None,
            )];
            let line = shape_single_line(window, &msg, 12.5, &run, width - 16.0);
            text_items.push(PaintItem::Line {
                origin: point(px(left + 8.0), px(top + 10.0)),
                line_height: px(18.0),
                align: TextAlign::Left,
                bounds: None,
                wrapped: line,
            });
        }
    }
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
) -> Result<GpuiMathImage, String> {
    let key = MathCacheKey::new(latex, opts);
    if let Some(cached) = ui_cache.get(&key) {
        return Ok(cached.clone());
    }
    let rendered = math_cache.get_or_render(MathEngine::global(), latex, opts)?;
    let gpui_img = rendered_math_to_gpui(&rendered)
        .ok_or_else(|| "Failed to convert math bitmap".to_string())?;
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
    rendered: &Result<GpuiMathImage, String>,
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
        Err(err) => {
            let msg = format!("Math error: {err}");
            let run = vec![make_text_run(
                msg.len(),
                MONO_FONT,
                FontWeight::NORMAL,
                FontStyle::Normal,
                theme.math_error,
                None,
                None,
                None,
            )];
            let line = shape_single_line(window, &msg, 12.5, &run, width - 20.0);
            text_items.push(PaintItem::Line {
                origin: point(px(left + 12.0), px(top + 8.0)),
                line_height: px(18.0),
                align: TextAlign::Left,
                bounds: None,
                wrapped: line,
            });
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
}
