pub mod highlight;
pub mod links;
pub mod parser;
pub mod projection;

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
    hard_break_marker_len, project_line, project_prose_block,
};
