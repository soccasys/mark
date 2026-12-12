use mark::editor::DocumentBuffer;
use mark::markdown::{
    InlineKind, SyntaxHighlighter, TableAlignment, VisualBlockKind, parse_markdown, project_line,
};

#[test]
fn parses_welcome_document_with_zero_line_gaps() {
    let sample = include_str!("../samples/welcome.md");
    let buf = DocumentBuffer::from_str(sample);
    let parsed = parse_markdown(&buf);

    assert!(!parsed.blocks.is_empty());
    assert!(!parsed.outline.is_empty());

    // Every single line from 0..line_count must be covered exactly once with zero gaps or overlaps.
    let mut expected_line = 0;
    for block in &parsed.blocks {
        assert_eq!(
            block.line_range.start, expected_line,
            "gap or overlap before block {:?}",
            block.kind
        );
        assert!(block.line_range.end > block.line_range.start);
        expected_line = block.line_range.end;
    }
    assert_eq!(expected_line, buf.line_count());

    // Verify all major Markdown + Math constructs were recognized.
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::Heading { level: 1, .. })));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::BlockQuote { .. })));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::ListItem { task: Some(true), .. })));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::ListItem { task: Some(false), .. })));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::ListItem { ordered: true, .. })));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::CodeBlock { lang: Some(ref l), .. } if l == "rust")));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::DisplayMath { .. })));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::Table { .. })));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::ThematicBreak)));
    assert!(parsed.blocks.iter().any(|b| matches!(b.kind, VisualBlockKind::FootnoteDef { .. })));
    assert!(parsed.inlines.iter().any(|i| matches!(i.kind, InlineKind::InlineMath { .. })));
    assert!(parsed.inlines.iter().any(|i| matches!(i.kind, InlineKind::Link { .. })));
}

#[test]
fn parses_gfm_table_alignments_and_rows() {
    let md = "| Left | Center | Right |\n| :--- | :---: | ---: |\n| A | B | C |\n";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    let table = parsed
        .blocks
        .iter()
        .find_map(|b| match &b.kind {
            VisualBlockKind::Table { alignments, rows } => Some((alignments, rows)),
            _ => None,
        })
        .expect("expected table block");

    assert_eq!(
        table.0.as_slice(),
        &[
            TableAlignment::Left,
            TableAlignment::Center,
            TableAlignment::Right
        ]
    );
    assert_eq!(table.1.len(), 2);
    assert!(table.1[0].is_header);
    assert_eq!(table.1[0].cells[0].text, "Left");
    assert_eq!(table.1[1].cells[2].text, "C");
}

#[test]
fn projection_hides_syntax_when_unfocused_and_reveals_when_focused() {
    let md = "Hello **bold** and *italic* and `code` and [Rust](https://rust-lang.org)";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);
    let inlines = parsed.inlines_in(0..md.len());

    // Cursor outside line (e.g. byte 999) -> all syntax markers hidden!
    let unfocused = project_line(md, 0, 0, false, false, &inlines, 999..999, |_| None);
    assert_eq!(unfocused.display_text, "Hello bold and italic and code and Rust");
    assert_eq!(unfocused.links.len(), 1);
    assert_eq!(unfocused.links[0].url, "https://rust-lang.org");

    // Cursor inside `**bold**` (byte 9) -> ONLY `**bold**` reveals its markers!
    let focused_bold = project_line(md, 0, 0, false, false, &inlines, 9..9, |_| None);
    assert_eq!(
        focused_bold.display_text,
        "Hello **bold** and italic and code and Rust"
    );
    assert!(focused_bold.runs.iter().any(|r| r.style.syntax_marker));
    assert!(focused_bold.runs.iter().any(|r| r.style.bold));
}

#[test]
fn projection_inline_math_slots_and_utf8_byte_mapping_invariants() {
    let md = "Équation: $e^{i\\pi}+1=0$ — très **élégant** 🎉";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);
    let inlines = parsed.inlines_in(0..md.len());

    // Unfocused: inline math becomes 6 NBSP slots; bold hides `**`.
    let proj = project_line(md, 0, 0, false, false, &inlines, 999..999, |_| Some(6));
    assert_eq!(proj.inline_maths.len(), 1);
    assert_eq!(proj.inline_maths[0].latex, "e^{i\\pi}+1=0");
    assert!(proj.display_text.contains(&"\u{00A0}".repeat(6)));
    assert!(!proj.display_text.contains("**"));

    // Every char boundary in display_text must map to a valid UTF-8 char boundary in `md`.
    let mut prev = 0;
    for (d, _) in proj.display_text.char_indices() {
        let mapped = proj.display_to_buffer(d);
        assert!(md.is_char_boundary(mapped), "invalid char boundary {mapped}");
        assert!(mapped >= prev, "non-monotonic display_to_buffer");
        prev = mapped;
    }
    assert_eq!(proj.display_to_buffer(proj.display_text.len()), md.len());

    // Focused inside inline math reveals raw `$e^{i\pi}+1=0$`.
    let math_start = md.find('$').unwrap();
    let proj_focused = project_line(
        md,
        0,
        0,
        false,
        false,
        &inlines,
        (math_start + 2)..(math_start + 2),
        |_| Some(6),
    );
    assert!(proj_focused.inline_maths.is_empty());
    assert!(proj_focused.display_text.contains("$e^{i\\pi}+1=0$"));
}

#[test]
fn parses_toc_marker_as_dedicated_visual_block() {
    let md = "# Title\n\n[TOC]\n\n## Intro\n\n[[_TOC_]]\n";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);
    let toc_count = parsed
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, VisualBlockKind::TableOfContents))
        .count();
    assert_eq!(toc_count, 2);
}

#[test]
fn syntax_highlighter_highlights_rust_code() {
    let hl = SyntaxHighlighter::global();
    let lines = vec![
        "fn main() {".to_string(),
        "    let x = 42;".to_string(),
        "}".to_string(),
    ];
    let light = hl.highlight_lines(Some("rust"), &lines, false);
    let dark = hl.highlight_lines(Some("rust"), &lines, true);
    assert_eq!(light.len(), 3);
    assert_eq!(dark.len(), 3);
    assert!(!light[0].is_empty());
    assert!(!dark[1].is_empty());
}
