use image::{ImageBuffer, Rgba};
use mark::export::{
    PdfExportOptions, export_markdown_to_pdf, export_markdown_to_pdf_file, markdown_to_typst,
};
use tempfile::tempdir;

#[test]
fn exports_welcome_showcase_document_to_valid_pdf() {
    let md = include_str!("../samples/welcome.md");
    let opts = PdfExportOptions {
        title: Some("Welcome to Mark".to_string()),
        ..Default::default()
    };

    let pdf_bytes = export_markdown_to_pdf(md, &opts).expect("PDF export should succeed");
    assert!(
        pdf_bytes.starts_with(b"%PDF-"),
        "expected %PDF- header, got {:?}",
        &pdf_bytes[..pdf_bytes.len().min(16)]
    );
    assert!(
        pdf_bytes.len() > 10_000,
        "expected substantial PDF output with embedded fonts & math, got {} bytes",
        pdf_bytes.len()
    );
    let tail = String::from_utf8_lossy(&pdf_bytes[pdf_bytes.len().saturating_sub(64)..]);
    assert!(tail.contains("%%EOF"), "expected %%EOF trailer in PDF");
}

#[test]
fn exports_edge_cases_special_chars_broken_math_and_local_image_to_pdf() {
    let dir = tempdir().unwrap();

    // Create a small valid PNG image to test local image embedding.
    let img_path = dir.path().join("diagram.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(32, 24, Rgba([37, 99, 235, 255]));
    img.save(&img_path).unwrap();

    let md = r#"# Special Chars: # $ * _ @ < > [ ] \ ~ /

Here is **bold**, *italic*, ~~strike~~, `inline #code` and a [link](https://typst.app) with a footnote[^note].

> Quoted text with special chars like @user and <tag>.

- [x] Checked task
- [ ] Unchecked task
  1. Nested ordered item
  2. Another item

```rust
let msg = "backticks ``` and #hashes inside code";
```

| Col A | Col B | Col C |
| :--- | :---: | ---: |
| 1 | $a^2 + b^2 = c^2$ | right |

Valid display math:

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$

Broken math should degrade gracefully without aborting export:

$$
\undefinedmacrothatdoesnotexist{1}{2}
$$

![Blue test box](diagram.png)

[^note]: Footnote content rendered natively by Typst.
"#;

    let out_pdf = dir.path().join("output.pdf");
    let opts = PdfExportOptions {
        title: Some("Edge Case Export".to_string()),
        base_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    };

    let size = export_markdown_to_pdf_file(md, &out_pdf, &opts)
        .expect("PDF export with broken math and local PNG should succeed");
    assert!(size > 5_000);
    let written = std::fs::read(&out_pdf).unwrap();
    assert!(written.starts_with(b"%PDF-"));
}

#[test]
fn exports_pdf_with_explicit_toc_marker_and_auto_toc_option() {
    // 1. Explicit `[TOC]` marker inside Markdown
    let with_marker = r#"# Technical Specification

Executive summary before the table of contents.

[TOC]

## Architecture

Details here.

### Math Engine

More details.

## Testing

All tests pass.
"#;
    let (typst_src, _) = markdown_to_typst(with_marker, &PdfExportOptions::default());
    assert!(typst_src.contains("#std.outline("));
    assert!(
        typst_src.contains("#heading(level: 1, outlined: false, numbering: none)[Technical Specification]")
    );

    let pdf_marker = export_markdown_to_pdf(with_marker, &PdfExportOptions::default())
        .expect("PDF with explicit [TOC] should compile cleanly");
    assert!(pdf_marker.starts_with(b"%PDF-"));
    assert!(pdf_marker.len() > 8_000);

    // 2. Auto-TOC via `include_toc: true` on a document with NO `[TOC]` marker
    let welcome = include_str!("../samples/welcome.md");
    let opts = PdfExportOptions {
        include_toc: true,
        toc_depth: 3,
        toc_page_break: true,
        ..Default::default()
    };
    let (auto_typst, _) = markdown_to_typst(welcome, &opts);
    assert!(auto_typst.contains("#std.outline("));
    assert!(auto_typst.contains("#pagebreak(weak: true)"));

    let pdf_auto = export_markdown_to_pdf(welcome, &opts)
        .expect("PDF with auto-TOC + page break should compile cleanly");
    assert!(pdf_auto.starts_with(b"%PDF-"));
    assert!(pdf_auto.len() > 10_000);
}

#[test]
fn pdf_export_justifies_prose_spaces_h3_cleanly_and_preserves_list_numbering_across_math() {
    let md = r#"### 7.3.1 Vectoring

Intro paragraph under H3.

1.  **First Step:**
    $$a = b + c$$
    continuation text inside item 1.
2.  **Second Step:**
    $$d = e$$
*   **Parent Bullet:**
    1.  *Nested First:* text
    2.  *Nested Second:* text
"#;
    let (typst_src, _) = markdown_to_typst(md, &PdfExportOptions::default());

    // Justified body prose with ragged-right headings & table cells.
    assert!(typst_src.contains("#set par(leading: 0.72em, spacing: 0.95em, justify: true)"));
    assert!(typst_src.contains("#show heading: set par(justify: false)"));
    assert!(typst_src.contains("#show table.cell: set par(justify: false)"));

    // H3 spacing below is comfortably above line leading, and inline code matches body x-height
    // (canceling Typst's default 0.8em raw scale via 1.21em).
    assert!(typst_src.contains("#show heading.where(level: 3): it => block(\n  above: 1.5em,\n  below: 1.05em,"));
    assert!(typst_src.contains("size: 1.21em"));

    // Display math inside a list item is indented so Typst does not break ordered list numbering.
    assert!(typst_src.contains("\n  $ "));
    assert!(!typst_src.contains("\n$ "));
    assert!(typst_src.contains("\n  continuation text inside item 1."));

    // Nested ordered list starts on its own indented line (not glued onto parent bullet).
    assert!(typst_src.contains("#strong[Parent Bullet:]\n  + #emph[Nested First:]"));

    let pdf = export_markdown_to_pdf(md, &PdfExportOptions::default())
        .expect("PDF with nested lists and math inside ordered items should compile cleanly");
    assert!(pdf.starts_with(b"%PDF-"));
}
