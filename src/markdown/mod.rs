pub mod frontmatter;
pub mod highlight;
pub mod links;
pub mod parser;
pub mod projection;
pub mod table;

pub use frontmatter::{
    FrontMatter, FrontMatterEntry, FrontMatterWarning, default_front_matter_template,
    parse_front_matter,
};

pub use highlight::{HighlightSpan, SyntaxHighlighter};
pub use links::{
    ResolvedLink, find_heading_for_fragment, gfm_slug, hover_preview_label, is_markdown_path,
    percent_decode, resolve_link,
};
pub use parser::{
    InlineKind, InlineSpan, OutlineItem, ParsedDocument, TableAlignment, TableCell, TableRow,
    VisualBlock, VisualBlockKind, blockquote_prefix_len, parse_markdown,
};
pub use projection::{
    InlineMathSlot, InlineStyle, LinkSlot, ProjectedLine, ProseSourceLine, StyleRun,
    hard_break_marker_len, project_line, project_prose_block, project_table_cell,
};
pub use table::{
    GridCell, GridRow, TableEdit, TableGrid, TableLocation, TableNavOutcome, cell_selection,
    compute_column_widths, delete_column_grid, delete_row_grid, delete_table_grid, enter_next_row,
    find_table_block_at, format_table_data, format_table_grid, insert_column_right_grid,
    insert_row_below_grid, locate_in_table, match_br_tag, parse_table_grid,
    sanitize_table_cell_input, set_column_alignment_grid, split_cell_br_segments,
    split_gfm_row_cells, tab_next_cell, tab_prev_cell, trailing_br_tag_len,
};
