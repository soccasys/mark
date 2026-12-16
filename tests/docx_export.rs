use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read};

use image::{ImageBuffer, Rgba};
use mark::export::docx::omml::latex_to_omml;
use mark::export::docx::style::{DocxStyleMap, DocxTemplate, PageLayout};
use mark::export::{
    DocxExportOptions, DocxMathMode, export_markdown_to_docx, export_markdown_to_docx_file,
};
use tempfile::tempdir;
use zip::ZipArchive;

fn read_zip_entries(bytes: &[u8]) -> (HashSet<String>, std::collections::HashMap<String, Vec<u8>>) {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP archive");
    let mut names = HashSet::new();
    let mut contents = std::collections::HashMap::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).expect("zip entry");
        let name = file.name().expect("zip entry name").into_owned();
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).expect("read entry");
        names.insert(name.clone());
        contents.insert(name, buf);
    }
    (names, contents)
}

fn entry_text<'a>(
    contents: &'a std::collections::HashMap<String, Vec<u8>>,
    path: &str,
) -> &'a str {
    std::str::from_utf8(
        contents
            .get(path)
            .unwrap_or_else(|| panic!("missing {path} in docx archive")),
    )
    .expect("valid UTF-8 XML")
}

#[test]
fn exports_welcome_showcase_to_valid_docx_with_omml_and_mermaid() {
    let md = include_str!("../samples/welcome.md");
    let bytes = export_markdown_to_docx(md, &DocxExportOptions::default())
        .expect("welcome.md should export cleanly to DOCX");

    assert!(bytes.starts_with(b"PK\x03\x04"), "expected ZIP header");
    let (names, contents) = read_zip_entries(&bytes);

    for required in [
        "[Content_Types].xml",
        "_rels/.rels",
        "docProps/core.xml",
        "word/document.xml",
        "word/_rels/document.xml.rels",
        "word/styles.xml",
        "word/numbering.xml",
        "word/settings.xml",
        "word/theme/theme1.xml",
        "word/footnotes.xml",
        "word/header1.xml",
        "word/footer1.xml",
    ] {
        assert!(names.contains(required), "missing required part {required}");
    }

    let doc_xml = entry_text(&contents, "word/document.xml");
    // Native Office Math equations (inline + display, including fraction, integral, matrix, cases).
    assert!(doc_xml.contains("<m:oMath>"), "expected inline OMML math");
    assert!(
        doc_xml.contains("<m:oMathPara>"),
        "expected display OMML math"
    );
    assert!(doc_xml.contains("<m:f>"), "expected OMML fraction");
    assert!(doc_xml.contains("<m:nary>"), "expected OMML integral");
    assert!(doc_xml.contains("<m:m>"), "expected OMML matrix/cases");

    // Rich Markdown features: headings, table, hyperlink, footnote reference, task boxes, code.
    assert!(doc_xml.contains("w:pStyle w:val=\"Heading1\""));
    assert!(doc_xml.contains("<w:tbl>"));
    assert!(doc_xml.contains("<w:hyperlink "));
    assert!(doc_xml.contains("<w:footnoteReference "));
    assert!(doc_xml.contains("☑ "));
    assert!(doc_xml.contains("☐ "));
    assert!(doc_xml.contains("w:pStyle w:val=\"CodeBlock\""));

    // Mermaid diagram embedded with PNG fallback + vector SVG (`asvg:svgBlip`).
    assert!(
        doc_xml.contains("asvg:svgBlip"),
        "expected dual-embedded SVG blip for Mermaid diagram"
    );
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("word/media/") && n.ends_with(".png")),
        "expected PNG media for Mermaid diagram"
    );
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("word/media/") && n.ends_with(".svg")),
        "expected SVG media for Mermaid diagram"
    );

    let footnotes_xml = entry_text(&contents, "word/footnotes.xml");
    assert!(footnotes_xml.contains("atomic, lossless transaction"));

    let core_xml = entry_text(&contents, "docProps/core.xml");
    assert!(core_xml.contains("Socca Systems"));
}

#[test]
fn exports_welcome_showcase_in_math_image_mode() {
    let md = include_str!("../samples/welcome.md");
    let opts = DocxExportOptions {
        math_mode: DocxMathMode::Image,
        ..Default::default()
    };
    let bytes =
        export_markdown_to_docx(md, &opts).expect("welcome.md should export in math-image mode");
    let (names, contents) = read_zip_entries(&bytes);

    let doc_xml = entry_text(&contents, "word/document.xml");
    assert!(
        !doc_xml.contains("<m:oMath>"),
        "math-image mode should not emit OMML equations"
    );

    // 2 inline math + 3 display math + 1 Mermaid diagram = at least 6 PNGs.
    let png_count = names
        .iter()
        .filter(|n| n.starts_with("word/media/") && n.ends_with(".png"))
        .count();
    assert!(
        png_count >= 6,
        "expected at least 6 embedded PNGs (5 equations + 1 Mermaid), got {png_count}"
    );
}

#[test]
fn exports_local_raster_svg_mermaid_broken_math_and_frontmatter() {
    let dir = tempdir().unwrap();

    // Local PNG image.
    let png_path = dir.path().join("photo.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(64, 32, Rgba([37, 99, 235, 255]));
    img.save(&png_path).unwrap();

    // Local SVG image.
    let svg_path = dir.path().join("badge.svg");
    fs::write(
        &svg_path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40" viewBox="0 0 120 40"><rect width="120" height="40" rx="6" fill="#2563EB"/><text x="60" y="25" text-anchor="middle" fill="#FFFFFF" font-size="14">Mark</text></svg>"##,
    )
    .unwrap();

    let md = r#"---
title: Architecture Spec
subtitle: Pure-Rust DOCX Export
author: Engineering
date: 2026-12-16
version: v1.0
paper: us-letter
margin: 1in
number_sections: true
title_page: true
toc: true
toc_page_break: true
header: Internal Spec
footer: Confidential
---

## Overview

See [Diagrams](#diagrams) and [Example](https://example.com).

Valid OMML: $\sum_{k=1}^{n} \binom{n}{k} = 2^n$.

Broken LaTeX degrades cleanly without aborting:

$$
\thisisnotarealmacro{1}{2}
$$

## Diagrams

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Active: start
    Active --> [*]
```

![Local PNG](photo.png)

![Local SVG](badge.svg)
"#;

    let out_docx = dir.path().join("spec.docx");
    let opts = DocxExportOptions {
        base_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    };
    let written_len = export_markdown_to_docx_file(md, &out_docx, &opts)
        .expect("DOCX export with PNG, SVG, Mermaid, TOC, and broken math should succeed");
    assert!(written_len > 5_000);

    let bytes = fs::read(&out_docx).unwrap();
    let (names, contents) = read_zip_entries(&bytes);

    let doc_xml = entry_text(&contents, "word/document.xml");
    assert!(doc_xml.contains("Architecture Spec"));
    assert!(doc_xml.contains("TOC \\o"));
    assert!(doc_xml.contains("w:anchor=\"diagrams\""));
    assert!(doc_xml.contains("<w:titlePg/>"));
    // Letter page width = 12240 twips.
    assert!(doc_xml.contains("w:w=\"12240\""));

    let settings_xml = entry_text(&contents, "word/settings.xml");
    assert!(settings_xml.contains("<w:updateFields w:val=\"true\"/>"));

    // Expect at least 3 PNGs (Mermaid + local PNG + local SVG fallback) and 2 SVGs (Mermaid + local SVG).
    let png_count = names
        .iter()
        .filter(|n| n.starts_with("word/media/") && n.ends_with(".png"))
        .count();
    let svg_count = names
        .iter()
        .filter(|n| n.starts_with("word/media/") && n.ends_with(".svg"))
        .count();
    assert!(png_count >= 3, "expected >=3 PNGs, got {png_count}");
    assert!(svg_count >= 2, "expected >=2 SVGs, got {svg_count}");
}

#[test]
fn omml_converter_covers_common_latex_constructs_and_rejects_unknown_macros() {
    let cases = [
        (r"e^{i\pi} + 1 = 0", false, "<m:sSup>"),
        (r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}", false, "<m:rad>"),
        (r"\sqrt[3]{x + 1}", false, "<m:deg>"),
        (r"\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}", true, "<m:nary>"),
        (r"\sum_{k=1}^{n} k = \frac{n(n+1)}{2}", true, "<m:nary>"),
        (r"\binom{n}{k}", false, "noBar"),
        (r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", true, "<m:m>"),
        (r"\begin{cases} x^2 & \text{if } x \ge 0 \\ -x & \text{if } x < 0 \end{cases}", true, "begChr m:val=\"{\""),
        (r"\lim_{x \to 0} \frac{\sin x}{x} = 1", true, "<m:limLow>"),
        (r"\hat{x} + \vec{v} + \overline{z}", false, "<m:acc>"),
        (r"\mathbb{R} \subset \mathbb{C}", false, "double-struck"),
    ];

    for (latex, display, expected_fragment) in cases {
        let omml = latex_to_omml(latex, display)
            .unwrap_or_else(|e| panic!("OMML conversion failed for `{latex}`: {e}"));
        assert!(
            omml.contains(expected_fragment),
            "expected `{expected_fragment}` in OMML for `{latex}`, got:\n{omml}"
        );
    }

    assert!(latex_to_omml(r"\unknowncustommacro{x}", false).is_err());
    assert!(latex_to_omml("   ", false).is_err());
}

#[test]
fn custom_docx_template_style_map_is_honored() {
    let mut template = DocxTemplate::default_mark(11.0, false, PageLayout::default());
    template.style_map = DocxStyleMap {
        normal: "CorpBody".to_string(),
        headings: [
            "CorpH1".to_string(),
            "CorpH2".to_string(),
            "CorpH3".to_string(),
            "CorpH4".to_string(),
            "CorpH5".to_string(),
            "CorpH6".to_string(),
        ],
        quote: "CorpQuote".to_string(),
        code_block: "CorpCode".to_string(),
        inline_code: "CorpInlineCode".to_string(),
        table: "CorpTable".to_string(),
        ..DocxStyleMap::default()
    };

    let md = "# Title\n\nBody with `code`.\n\n> Quoted\n\n```rust\nlet x = 1;\n```\n\n| A | B |\n| - | - |\n| 1 | 2 |\n";
    let opts = DocxExportOptions {
        template: Some(template),
        ..Default::default()
    };
    let bytes = export_markdown_to_docx(md, &opts).expect("custom template export");
    let (_, contents) = read_zip_entries(&bytes);
    let doc_xml = entry_text(&contents, "word/document.xml");

    for expected in [
        "w:pStyle w:val=\"CorpH1\"",
        "w:pStyle w:val=\"CorpBody\"",
        "w:rStyle w:val=\"CorpInlineCode\"",
        "w:pStyle w:val=\"CorpQuote\"",
        "w:pStyle w:val=\"CorpCode\"",
        "w:tblStyle w:val=\"CorpTable\"",
    ] {
        assert!(
            doc_xml.contains(expected),
            "expected custom template style `{expected}` in document.xml"
        );
    }
}

#[test]
fn exports_samples_diagrams_showcase_to_docx() {
    let md = include_str!("../samples/diagrams.md");
    let bytes = export_markdown_to_docx(md, &DocxExportOptions::default())
        .expect("samples/diagrams.md should export cleanly to DOCX");
    let (names, _) = read_zip_entries(&bytes);
    let svg_count = names
        .iter()
        .filter(|n| n.starts_with("word/media/") && n.ends_with(".svg"))
        .count();
    assert!(
        svg_count >= 9,
        "expected >= 9 dual-embedded Mermaid SVGs in diagrams.docx, got {svg_count}"
    );
}
