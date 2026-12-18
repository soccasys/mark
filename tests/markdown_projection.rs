use mark::editor::DocumentBuffer;
use mark::markdown::{
    InlineKind, ProseSourceLine, SyntaxHighlighter, TableAlignment, VisualBlockKind,
    blockquote_prefix_len, hard_break_marker_len, parse_markdown, project_line,
    project_prose_block,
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

#[test]
fn multiline_paragraphs_lists_and_blockquotes_reflow_soft_breaks_and_preserve_invariants() {
    let md = "\
First line of a **wrapped
bold** paragraph with café
and [a multi-line
link](https://example.com).

- Bullet item that spans
  an indented second line
  and a third line.
- Second bullet.

> Quoted line one
> quoted line two
>
> Separate quoted paragraph.
";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    // Zero-gap invariant across 0..line_count.
    let mut expected_line = 0;
    for block in &parsed.blocks {
        assert_eq!(block.line_range.start, expected_line);
        expected_line = block.line_range.end;
    }
    assert_eq!(expected_line, buf.line_count());

    // First block is a single 4-line Paragraph!
    assert!(matches!(parsed.blocks[0].kind, VisualBlockKind::Paragraph));
    assert_eq!(parsed.blocks[0].line_range, 0..4);

    // Project the 4-line paragraph: soft breaks fold to single spaces, cross-line bold & link work!
    let p_lines: Vec<(usize, String)> = parsed.blocks[0]
        .line_range
        .clone()
        .map(|li| {
            let r = buf.line_content_range(li);
            (r.start, buf.slice(r))
        })
        .collect();
    let prose_lines: Vec<ProseSourceLine<'_>> = p_lines
        .iter()
        .map(|(start, text)| ProseSourceLine {
            text: text.as_str(),
            start_byte: *start,
            prefix_len: 0,
            always_hide_prefix: false,
        })
        .collect();
    let inlines = parsed.inlines_in(parsed.blocks[0].byte_range.clone());
    let segs = project_prose_block(&prose_lines, &inlines, 9999..9999, |_| None);
    assert_eq!(segs.len(), 1);
    assert_eq!(
        segs[0].display_text,
        "First line of a wrapped bold paragraph with café and a multi-line link."
    );
    assert_eq!(segs[0].links.len(), 1);
    assert_eq!(segs[0].links[0].url, "https://example.com");
    assert_eq!(
        &segs[0].display_text[segs[0].links[0].display_range.clone()],
        "a multi-line link"
    );

    // Verify UTF-8 boundary and monotonicity invariants across the reflowed paragraph.
    let mut prev_buf = 0;
    for (d, _) in segs[0].display_text.char_indices() {
        let mapped = segs[0].display_to_buffer(d);
        assert!(md.is_char_boundary(mapped));
        assert!(mapped >= prev_buf);
        prev_buf = mapped;
    }
    assert_eq!(
        segs[0].display_to_buffer(segs[0].display_text.len()),
        parsed.blocks[0].byte_range.end
    );

    // First bullet item merges lines 5..8 into one ListItem block, folding `\n  ` to `' '`.
    let bullet = parsed
        .blocks
        .iter()
        .find(|b| matches!(b.kind, VisualBlockKind::ListItem { .. }))
        .expect("expected ListItem");
    assert_eq!(bullet.line_range, 5..8);
    let b_prefix = match bullet.kind {
        VisualBlockKind::ListItem { prefix_len, .. } => prefix_len,
        _ => unreachable!(),
    };
    let b_raw: Vec<(usize, String)> = bullet
        .line_range
        .clone()
        .map(|li| {
            let r = buf.line_content_range(li);
            (r.start, buf.slice(r))
        })
        .collect();
    let b_prose: Vec<ProseSourceLine<'_>> = b_raw
        .iter()
        .enumerate()
        .map(|(idx, (start, text))| ProseSourceLine {
            text: text.as_str(),
            start_byte: *start,
            prefix_len: if idx == 0 { b_prefix } else { 0 },
            always_hide_prefix: idx == 0,
        })
        .collect();
    let b_segs = project_prose_block(&b_prose, &[], 9999..9999, |_| None);
    assert_eq!(b_segs.len(), 1);
    assert_eq!(
        b_segs[0].display_text,
        "Bullet item that spans an indented second line and a third line."
    );

    // Blockquote merges lines 10..12, stops before empty `>` on line 12, then line 13 is separate.
    let quotes: Vec<_> = parsed
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, VisualBlockKind::BlockQuote { .. }))
        .collect();
    assert_eq!(quotes.len(), 3);
    assert_eq!(quotes[0].line_range, 10..12);
    assert_eq!(quotes[1].line_range, 12..13);
    assert_eq!(quotes[2].line_range, 13..14);

    let q_raw: Vec<(usize, String)> = quotes[0]
        .line_range
        .clone()
        .map(|li| {
            let r = buf.line_content_range(li);
            (r.start, buf.slice(r))
        })
        .collect();
    let q_prose: Vec<ProseSourceLine<'_>> = q_raw
        .iter()
        .map(|(start, text)| ProseSourceLine {
            text: text.as_str(),
            start_byte: *start,
            prefix_len: blockquote_prefix_len(text),
            always_hide_prefix: true,
        })
        .collect();
    let q_segs = project_prose_block(&q_prose, &[], 9999..9999, |_| None);
    assert_eq!(q_segs.len(), 1);
    assert_eq!(q_segs[0].display_text, "Quoted line one quoted line two");
}

#[test]
fn hard_breaks_split_segments_and_contextually_reveal_backslash() {
    assert_eq!(hard_break_marker_len("Hello\\"), 1);
    assert_eq!(hard_break_marker_len("Escaped\\\\"), 0);
    assert_eq!(hard_break_marker_len("Escaped plus break\\\\\\"), 1);
    assert_eq!(hard_break_marker_len("Two spaces  "), 2);
    assert_eq!(hard_break_marker_len("One space "), 0);

    let md = "Line one\\\nLine two  \nLine three\ncontinues softly";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);
    assert_eq!(parsed.blocks.len(), 1);
    assert_eq!(parsed.blocks[0].line_range, 0..4);

    let raw: Vec<(usize, String)> = (0..4)
        .map(|li| {
            let r = buf.line_content_range(li);
            (r.start, buf.slice(r))
        })
        .collect();
    let prose: Vec<ProseSourceLine<'_>> = raw
        .iter()
        .map(|(start, text)| ProseSourceLine {
            text: text.as_str(),
            start_byte: *start,
            prefix_len: 0,
            always_hide_prefix: false,
        })
        .collect();

    // Unfocused: splits into 3 visual segments, hides `\` and trailing spaces, folds line 3+4!
    let unfocused = project_prose_block(&prose, &[], 9999..9999, |_| None);
    assert_eq!(unfocused.len(), 3);
    assert_eq!(unfocused[0].display_text, "Line one");
    assert_eq!(unfocused[1].display_text, "Line two");
    assert_eq!(unfocused[2].display_text, "Line three continues softly");

    // Focused right on the trailing `\`: reveals `\` with `syntax_marker`.
    let slash_pos = md.find('\\').unwrap();
    let focused = project_prose_block(&prose, &[], slash_pos..slash_pos, |_| None);
    assert_eq!(focused[0].display_text, "Line one\\");
    assert!(focused[0].runs.last().is_some_and(|r| r.style.syntax_marker));
}

#[test]
fn list_item_continuation_after_display_math_stays_aligned_with_bullet() {
    let md = "\
*   **Propeller Model:**
    Thrust is computed as:
    $$F = T - D$$
    where non-folding propellers in high-speed dives
    continue indented inside the bullet, and:
    $$\\tau = Q$$
*   **Nested Example:**
    1.  *Sub-item:*
        $$A = B$$
        continuation under nested item.

Top-level paragraph after list.
";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    // Zero-gap check across all lines.
    let mut expected_line = 0;
    for b in &parsed.blocks {
        assert_eq!(b.line_range.start, expected_line);
        expected_line = b.line_range.end;
    }
    assert_eq!(expected_line, buf.line_count());

    // Line 0..2: top-level bullet (`*   ` absorbs all 4 prefix bytes).
    assert!(matches!(
        parsed.blocks[0].kind,
        VisualBlockKind::ListItem {
            depth: 0,
            prefix_len: 4,
            ..
        }
    ));
    assert_eq!(parsed.blocks[0].line_range, 0..2);

    // Line 2..3: DisplayMath (`    $$F = T - D$$`).
    assert!(matches!(
        parsed.blocks[1].kind,
        VisualBlockKind::DisplayMath { .. }
    ));

    // Line 3..5: Indented continuation paragraph aligned with depth 0 bullet (`prefix_len: 4`).
    assert_eq!(
        parsed.blocks[2].kind,
        VisualBlockKind::ListContinuation {
            depth: 0,
            prefix_len: 4,
        }
    );
    assert_eq!(parsed.blocks[2].line_range, 3..5);

    // Nested ordered list item (`    1.  `) gets depth 1 (not 2) and its continuation after math gets depth 1.
    let nested_item = parsed
        .blocks
        .iter()
        .find(|b| matches!(b.kind, VisualBlockKind::ListItem { ordered: true, .. }))
        .expect("expected nested ordered ListItem");
    assert!(matches!(
        nested_item.kind,
        VisualBlockKind::ListItem {
            ordered: true,
            depth: 1,
            prefix_len: 8,
            ..
        }
    ));

    let nested_cont = parsed
        .blocks
        .iter()
        .find(|b| matches!(b.kind, VisualBlockKind::ListContinuation { depth: 1, .. }))
        .expect("expected depth-1 ListContinuation after nested display math");
    assert_eq!(
        nested_cont.kind,
        VisualBlockKind::ListContinuation {
            depth: 1,
            prefix_len: 8,
        }
    );

    // Final non-blank unindented paragraph exits the list back to regular Paragraph.
    let last_non_blank = parsed
        .blocks
        .iter()
        .rev()
        .find(|b| !matches!(b.kind, VisualBlockKind::BlankLine))
        .expect("expected trailing paragraph");
    assert_eq!(last_non_blank.kind, VisualBlockKind::Paragraph);
}

#[test]
fn attached_multiline_display_math_survives_blank_lines_and_list_markers() {
    let md = "\
Intro line.

$$\\begin{aligned}
x &= a \\\\

- y &= b
\\end{aligned}$$

Outro line.
";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    let math_blocks: Vec<&str> = parsed
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            VisualBlockKind::DisplayMath { latex } => Some(latex.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(math_blocks.len(), 1, "blocks: {:?}", parsed.blocks);
    assert!(math_blocks[0].contains("\\begin{aligned}"));
    assert!(math_blocks[0].contains("- y &= b"));
    assert!(math_blocks[0].contains("\\end{aligned}"));
}
