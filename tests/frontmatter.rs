use std::path::PathBuf;

use mark::editor::{DocumentBuffer, EditorCore};
use mark::export::{PdfExportOptions, export_markdown_to_pdf, markdown_to_typst};
use mark::lint::{LintCategory, LintSeverity, lint_markdown_str};
use mark::markdown::{VisualBlockKind, parse_front_matter, parse_markdown};

#[test]
fn parses_valid_yaml_front_matter_and_rejects_prose_between_thematic_breaks() {
    let md = "\
---
title: \"Flight Dynamics Spec\" # inline comment
subtitle: 'Core Architecture & Math'
author: Socca Systems
date: 2026-12-15
version: v2.1
header-right: Internal Review
footer: Confidential
page_numbers: true
page_number_format: Page 1 of 1
paper: letter
margin: 2cm
font-size: 10pt
justify: true
number-sections: true
toc: true
toc-depth: 3
toc_page_break: false
custom_tag: simulation
---

# Ignored Duplicate Check

Body paragraph.
";
    let fm = parse_front_matter(md).expect("should parse YAML front-matter");
    assert_eq!(fm.line_range, 0..20);
    assert_eq!(fm.title.as_deref(), Some("Flight Dynamics Spec"));
    assert_eq!(fm.subtitle.as_deref(), Some("Core Architecture & Math"));
    assert_eq!(fm.author.as_deref(), Some("Socca Systems"));
    assert_eq!(fm.date.as_deref(), Some("2026-12-15"));
    assert_eq!(fm.version.as_deref(), Some("v2.1"));
    assert_eq!(fm.header_right.as_deref(), Some("Internal Review"));
    assert_eq!(fm.footer.as_deref(), Some("Confidential"));
    assert_eq!(fm.page_numbers, Some(true));
    assert_eq!(fm.page_number_format.as_deref(), Some("Page 1 of 1"));
    assert_eq!(fm.paper.as_deref(), Some("us-letter"));
    assert_eq!(fm.margin.as_deref(), Some("2cm"));
    assert_eq!(fm.font_size_pt, Some(10.0));
    assert_eq!(fm.justify, Some(true));
    assert_eq!(fm.number_sections, Some(true));
    assert_eq!(fm.toc, Some(true));
    assert_eq!(fm.toc_depth, Some(3));
    assert_eq!(fm.toc_page_break, Some(false));
    assert!(fm.warnings.is_empty(), "expected zero warnings, got {:?}", fm.warnings);
    assert!(fm.entries.iter().any(|e| e.key == "custom_tag" && e.value == "simulation"));

    // Zero-gap partitioning in `parse_markdown`.
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);
    assert!(matches!(
        parsed.blocks[0].kind,
        VisualBlockKind::FrontMatter { .. }
    ));
    let mut expected_line = 0;
    for b in &parsed.blocks {
        assert_eq!(b.line_range.start, expected_line);
        expected_line = b.line_range.end;
    }
    assert_eq!(expected_line, buf.line_count());

    // Prose enclosed between two thematic breaks must NOT be treated as front-matter.
    let not_fm = "---\nThis is a normal paragraph without YAML keys.\n---\n";
    assert!(parse_front_matter(not_fm).is_none());
}

#[test]
fn linter_warns_on_invalid_known_keys_and_ignores_unknown_keys() {
    let md = "\
---
title: Valid Title
paper: banana
margin: huge
font_size: 99pt
toc_depth: 9
justify: maybe
tags: rust, markdown
---

## Section One

Body text.
";
    let diags = lint_markdown_str(md, &PathBuf::from("spec.md"));
    let fm_warns: Vec<_> = diags
        .iter()
        .filter(|d| d.severity == LintSeverity::Warning && d.category == LintCategory::FrontMatter)
        .collect();
    assert_eq!(fm_warns.len(), 5, "expected 5 warnings, got {fm_warns:?}");
    assert_eq!(fm_warns[0].line, 3); // paper
    assert_eq!(fm_warns[1].line, 4); // margin
    assert_eq!(fm_warns[2].line, 5); // font_size
    assert_eq!(fm_warns[3].line, 6); // toc_depth
    assert_eq!(fm_warns[4].line, 7); // justify
    assert!(!fm_warns.iter().any(|w| w.source.contains("tags")));
}

#[test]
fn pdf_export_applies_front_matter_headers_footers_title_page_and_section_numbering() {
    // 1. Dedicated cover page (`title_page: true`) + running header/footer + section numbering + TOC.
    let cover_doc = "\
---
title: Aerodynamics Architecture
subtitle: Pure-Rust Real-Time Flight Dynamics
author: Socca Systems
version: v2.0
date: 2026-12-15
footer: Socca Systems — Technical Reference
paper: us-letter
margin: 2cm
font_size: 10pt
number_sections: true
toc: true
title_page: true
---

## Propulsion Model

Thrust is given by $F = T - D$.

### Motor Dynamics

Details about `bldc_motor`.
";
    let (typst_src, _) = markdown_to_typst(cover_doc, &PdfExportOptions::default());
    assert!(typst_src.contains("paper: \"us-letter\""));
    assert!(typst_src.contains("margin: (x: 2cm, y: 2cm)"));
    assert!(typst_src.contains("size: 10.0pt"));
    assert!(typst_src.contains("header: context if counter(page).get().first() > 1"));
    assert!(typst_src.contains("Aerodynamics Architecture"));
    assert!(typst_src.contains("Socca Systems — Technical Reference"));
    assert!(typst_src.contains("#set heading(numbering:"));
    assert!(typst_src.contains("#pagebreak()"));
    assert!(typst_src.contains("#std.outline("));
    // Front-matter delimiters must never leak into body prose.
    assert!(!typst_src.contains("title_page: true"));

    let pdf = export_markdown_to_pdf(cover_doc, &PdfExportOptions::default())
        .expect("PDF with cover page, running header/footer, TOC, and numbered sections should compile");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 8_000);

    // 2. When body starts with `# H1` and `title:` is set (without `title_block: true`),
    // avoid duplicate title block while keeping the running header.
    let with_h1 = "\
---
title: My Guide
version: v1.0
---

# My Guide

Hello world.
";
    let (h1_typst, _) = markdown_to_typst(with_h1, &PdfExportOptions::default());
    assert!(h1_typst.contains("header: context if counter(page).get().first() > 1"));
    assert!(!h1_typst.contains("size: 2.05em")); // no duplicate auto title block
    let pdf_h1 = export_markdown_to_pdf(with_h1, &PdfExportOptions::default()).unwrap();
    assert!(pdf_h1.starts_with(b"%PDF-"));

    // 3. When body has NO leading `# H1` and `title:` is set, auto-render the styled title block,
    // and respect `header: false` to disable the running header.
    let auto_title = "\
---
title: Release Notes
author: Team
header: false
---

## Changes

- Added front-matter support.
";
    let (auto_typst, _) = markdown_to_typst(auto_title, &PdfExportOptions::default());
    assert!(auto_typst.contains("size: 2.05em")); // auto title block emitted
    assert!(!auto_typst.contains("header: context")); // header explicitly disabled
    let pdf_auto = export_markdown_to_pdf(auto_title, &PdfExportOptions::default()).unwrap();
    assert!(pdf_auto.starts_with(b"%PDF-"));
}

#[test]
fn insert_front_matter_command_prepends_template_and_is_undoable() {
    let original = "# Spacecraft Control\n\nBody paragraph.\n";
    let mut ed = EditorCore::from_str(original);
    ed.insert_front_matter();

    let text = ed.buffer.text();
    assert!(text.starts_with("---\ntitle: Spacecraft Control\n"));
    assert_eq!(ed.selected_text(), "Spacecraft Control");

    // Pressing Enter inside front-matter inserts a single newline (not `\n\n`).
    let line1_end = ed.buffer.line_content_range(1).end;
    ed.move_to(line1_end, false);
    ed.insert_newline_smart();
    assert!(ed.buffer.text().starts_with("---\ntitle: Spacecraft Control\n\nsubtitle:"));

    // Undo unwinds back to exact original text.
    assert!(ed.undo());
    assert!(ed.undo());
    assert_eq!(ed.buffer.text(), original);
}

#[test]
fn opening_document_with_front_matter_places_cursor_at_first_body_character() {
    let md = "\
---
title: Demo
author: Team
---

# Heading After Front-Matter

Body text.
";
    let expected_pos = md.find("# Heading After Front-Matter").unwrap();

    let ed1 = EditorCore::from_str(md);
    assert_eq!(ed1.selection.head, expected_pos);

    let mut ed2 = EditorCore::new();
    ed2.load_str(md, None);
    assert_eq!(ed2.selection.head, expected_pos);

    // Without front-matter, caret starts at byte 0 as usual.
    let plain = EditorCore::from_str("# Plain Doc\n");
    assert_eq!(plain.selection.head, 0);
}
