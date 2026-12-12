pub mod highlight;
pub mod parser;
pub mod projection;

pub use highlight::{HighlightSpan, SyntaxHighlighter};
pub use parser::{
    InlineKind, InlineSpan, OutlineItem, ParsedDocument, TableAlignment, TableCell, TableRow,
    VisualBlock, VisualBlockKind, parse_markdown,
};
pub use projection::{
    InlineMathSlot, InlineStyle, LinkSlot, ProjectedLine, StyleRun, project_line,
};
