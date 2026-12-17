use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read, Write};

use image::{ImageBuffer, Rgba};
use mark::export::docx::omml::latex_to_omml;
use mark::export::docx::style::{DocxStyleMap, DocxTemplate, PageLayout};
use mark::export::{
    DocxExportError, DocxExportOptions, DocxMathMode, export_docx_starter_template_file,
    export_markdown_to_docx, export_markdown_to_docx_file,
};
use tempfile::tempdir;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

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
        (r"\atan2(y, x) + \sgn(x) + \tr(A)", false, "atan2"),
        (r"\operatorname*{arg\,min}_x f(x) + \argmin_y g(y)", false, "arg min"),
        (r"\begin{array}{cc} a & b \\ c & d \end{array}", true, "<m:m>"),
        (r"\begin{dcases} x & x > 0 \\ 0 & x \le 0 \end{dcases}", true, "begChr m:val=\"{\""),
        (r"\begin{rcases} a &= 1 \\ b &= 2 \end{rcases}", true, "endChr m:val=\"}\""),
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

fn assert_all_xml_parts_well_formed(contents: &std::collections::HashMap<String, Vec<u8>>) {
    for (name, bytes) in contents {
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let text = std::str::from_utf8(bytes)
                .unwrap_or_else(|e| panic!("non-UTF8 XML part `{name}`: {e}"));
            roxmltree::Document::parse(text)
                .unwrap_or_else(|e| panic!("malformed XML in `{name}`: {e}\n{text}"));
        }
    }
}

fn build_synthetic_corporate_dotx() -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default();

    let mut add = |path: &str, data: &[u8]| {
        zip.start_file(path, opts).unwrap();
        zip.write_all(data).unwrap();
    };

    add(
        "[Content_Types].xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>
  <Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>
  <Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>
  <Override PartName="/word/header2.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>
  <Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/>
  <Override PartName="/word/fontTable.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml"/>
  <Override PartName="/word/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
</Types>"#,
    );

    add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
    );

    add(
        "word/_rels/document.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>
  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
  <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
  <Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header2.xml"/>
  <Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>
  <Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable" Target="fontTable.xml"/>
</Relationships>"#,
    );

    add(
        "word/document.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p><w:r><w:t>TEMPLATE PLACEHOLDER BODY THAT MUST BE IGNORED</w:t></w:r></w:p>
    <w:sectPr>
      <w:headerReference w:type="default" r:id="rId5"/>
      <w:headerReference w:type="first" r:id="rId6"/>
      <w:footerReference w:type="default" r:id="rId7"/>
      <w:pgSz w:w="12240" w:h="15840"/>
      <w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="500" w:footer="400" w:gutter="0"/>
      <w:cols w:space="720"/>
      <w:titlePg/>
      <w:docGrid w:linePitch="360"/>
    </w:sectPr>
  </w:body>
</w:document>"#,
    );

    add(
        "word/header1.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:p><w:r><w:t>ACME CORP RUNNING HEADER</w:t></w:r></w:p>
</w:hdr>"#,
    );

    add(
        "word/_rels/header1.xml.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
</Relationships>"#,
    );

    // 2x2 logo PNG inside template header.
    let mut logo_png = Vec::new();
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(2, 2, Rgba([10, 20, 30, 255]));
    img.write_to(&mut Cursor::new(&mut logo_png), image::ImageFormat::Png)
        .unwrap();
    add("word/media/image1.png", &logo_png);

    add(
        "word/header2.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p><w:r><w:t>ACME FIRST PAGE LETTERHEAD</w:t></w:r></w:p>
</w:hdr>"#,
    );

    add(
        "word/footer1.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p><w:pPr><w:pStyle w:val="a5"/></w:pPr><w:r><w:t>ACME CONFIDENTIAL FOOTER</w:t></w:r></w:p>
</w:ftr>"#,
    );

    // Localized / short styleIds (`a`, `1`, `2`, `aa`, `a5`) with canonical `<w:name>`.
    // `heading 1` has built-in `<w:numPr>` automatic chapter numbering.
    add(
        "word/styles.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="Century Gothic" w:hAnsi="Century Gothic"/>
        <w:sz w:val="22"/>
      </w:rPr>
    </w:rPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="a">
    <w:name w:val="Normal"/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="1">
    <w:name w:val="heading 1"/>
    <w:basedOn w:val="a"/>
    <w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:outlineLvl w:val="0"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="32"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="2">
    <w:name w:val="heading 2"/>
    <w:basedOn w:val="a"/>
    <w:pPr><w:outlineLvl w:val="1"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="26"/></w:rPr>
  </w:style>
  <w:style w:type="table" w:styleId="aa">
    <w:name w:val="Table Grid"/>
    <w:tblStylePr w:type="firstRow">
      <w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="1E3A8A"/></w:tcPr>
    </w:tblStylePr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="a5">
    <w:name w:val="footer"/>
    <w:basedOn w:val="a"/>
  </w:style>
</w:styles>"#,
    );

    add(
        "word/numbering.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>
  <w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="-"/></w:lvl></w:abstractNum>
  <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
  <w:num w:numId="4"><w:abstractNumId w:val="3"/></w:num>
</w:numbering>"#,
    );

    add(
        "word/settings.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:evenAndOddHeaders/>
  <w:endnotePr><w:endnote w:id="-1"/><w:endnote w:id="0"/></w:endnotePr>
</w:settings>"#,
    );

    add(
        "word/fontTable.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:font w:name="Century Gothic"/>
</w:fonts>"#,
    );

    add(
        "word/theme/theme1.xml",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="AcmeTheme">
  <a:themeElements/>
</a:theme>"#,
    );

    zip.finish().unwrap().into_inner()
}

#[test]
fn starter_docx_template_roundtrips_cleanly() {
    let dir = tempdir().unwrap();
    let tpl_path = dir.path().join("mark-template.docx");
    let len = export_docx_starter_template_file(&tpl_path).expect("starter template export");
    assert!(len > 5_000);

    let tpl = DocxTemplate::from_file(&tpl_path).expect("load starter template");
    assert!(tpl.is_custom_template);
    assert!(tpl.custom_table_style);
    assert!(!tpl.headers_footers.is_empty());

    let md = include_str!("../samples/welcome.md");
    let opts = DocxExportOptions {
        template_path: Some(tpl_path),
        ..Default::default()
    };
    let bytes = export_markdown_to_docx(md, &opts).expect("export via starter template");
    let (_, contents) = read_zip_entries(&bytes);
    assert_all_xml_parts_well_formed(&contents);
}

#[test]
fn external_dotx_template_honors_localized_styles_media_and_precedence_1a_2a() {
    let dir = tempdir().unwrap();
    let tpl_path = dir.path().join("corp.dotx");
    fs::write(&tpl_path, build_synthetic_corporate_dotx()).unwrap();

    // Front-matter specifies A4, 3cm margin, header, footer, and number_sections: true.
    // Precedence 1A & 2A: template owns headers/footers, US-Letter/720-twip geometry,
    // and suppresses duplicate literal section numbering because template heading 1 has numPr.
    let md = r#"---
title: Flight Control Spec
subtitle: GNC Subsystem
author: Alice Engineer
paper: a4
margin: 3cm
header: Should Not Overwrite Template Header
footer: Should Not Overwrite Template Footer
number_sections: true
---

# Architecture

Body with `inline_code`.

## Subsystem Details

### Deep Heading

> Important note.

- Bullet one
- Bullet two

1. Step one
2. Step two

```rust
let x = 42;
```

| Signal | Unit |
| --- | --- |
| Pitch | rad |

```mermaid
flowchart LR
    A[Sensor] --> B[Filter]
```
"#;

    let opts = DocxExportOptions {
        base_dir: Some(dir.path().to_path_buf()),
        template_path: Some(tpl_path),
        ..Default::default()
    };
    let bytes = export_markdown_to_docx(md, &opts).expect("export with synthetic dotx");
    let (names, contents) = read_zip_entries(&bytes);
    assert_all_xml_parts_well_formed(&contents);

    // 1. Output is a document, not a `.dotx` template content type, and has no duplicate Default exts.
    let ct_xml = entry_text(&contents, "[Content_Types].xml");
    assert!(ct_xml.contains("wordprocessingml.document.main+xml"));
    assert!(!ct_xml.contains("wordprocessingml.template.main+xml"));
    assert_eq!(
        ct_xml.matches("Extension=\"png\"").count(),
        1,
        "must not emit duplicate Default png content type"
    );

    // 2. Template body discarded; localized styleIds matched via canonical <w:name>.
    let doc_xml = entry_text(&contents, "word/document.xml");
    assert!(!doc_xml.contains("TEMPLATE PLACEHOLDER BODY"));
    assert!(doc_xml.contains("w:pStyle w:val=\"1\""));
    assert!(doc_xml.contains("w:pStyle w:val=\"2\""));
    assert!(doc_xml.contains("w:pStyle w:val=\"a\""));
    assert!(doc_xml.contains("w:tblStyle w:val=\"aa\""));
    // Template table style defines firstRow -> do not hardcode Mark's F1F5F9 header shading.
    assert!(!doc_xml.contains("w:fill=\"F1F5F9\""));
    // Template US Letter (12240 x 15840) and 720 twip margins win over front-matter A4/3cm (2A).
    assert!(doc_xml.contains("w:w=\"12240\" w:h=\"15840\""));
    assert!(doc_xml.contains("w:top=\"720\""));
    assert!(doc_xml.contains("<w:titlePg/>"));
    assert!(doc_xml.contains("w:type=\"first\""));
    // Duplicate literal "1 Subsystem Details" suppressed because template Heading 1 has <w:numPr>.
    assert!(!doc_xml.contains(">1 Subsystem Details<"));

    // 3. Missing styles injected based on template Normal (`a`), not hardcoded `Normal`.
    let styles_xml = entry_text(&contents, "word/styles.xml");
    assert!(styles_xml.contains("w:styleId=\"Heading3\""));
    assert!(styles_xml.contains("w:styleId=\"CodeBlock\""));
    assert!(styles_xml.contains("w:styleId=\"InlineCode\""));
    assert!(styles_xml.contains("<w:basedOn w:val=\"a\"/>"));

    // 4. Template headers, footer, header rels, header logo, and fontTable preserved verbatim (1A).
    assert!(entry_text(&contents, "word/header1.xml").contains("ACME CORP RUNNING HEADER"));
    assert!(entry_text(&contents, "word/header2.xml").contains("ACME FIRST PAGE LETTERHEAD"));
    assert!(entry_text(&contents, "word/footer1.xml").contains("ACME CONFIDENTIAL FOOTER"));
    assert!(names.contains("word/_rels/header1.xml.rels"));
    assert!(names.contains("word/media/image1.png"));
    assert!(names.contains("word/fontTable.xml"));
    // Mark's Mermaid media uses non-colliding `mark_image*` prefix.
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("word/media/mark_image") && n.ends_with(".svg")),
        "expected non-colliding mark_image*.svg alongside template media/image1.png"
    );

    // 5. Core metadata populated from front-matter for Word DOCPROPERTY / Quick Parts.
    let core_xml = entry_text(&contents, "docProps/core.xml");
    assert!(core_xml.contains("Flight Control Spec"));
    assert!(core_xml.contains("Alice Engineer"));

    // 6. Numbering XML has new abstractNum before first num, with non-colliding IDs (>3 / >4).
    let num_xml = entry_text(&contents, "word/numbering.xml");
    assert!(num_xml.contains("w:abstractNumId=\"4\""));
    assert!(num_xml.contains("w:abstractNumId=\"5\""));
    assert!(num_xml.contains("w:numId=\"5\""));
    assert!(num_xml.contains("w:numId=\"6\""));
    let last_abs = num_xml.rfind("</w:abstractNum>").unwrap();
    let first_num = num_xml.find("<w:num ").unwrap();
    assert!(
        last_abs < first_num,
        "all <w:abstractNum> must precede <w:num> in numbering.xml"
    );

    // 7. Settings preserved `<w:evenAndOddHeaders/>`, stripped `<w:endnotePr>`, added `updateFields` & `mathPr`.
    let settings_xml = entry_text(&contents, "word/settings.xml");
    assert!(settings_xml.contains("<w:evenAndOddHeaders/>"));
    assert!(!settings_xml.contains("endnotePr"));
    assert!(settings_xml.contains("<w:updateFields w:val=\"true\"/>"));
    assert!(settings_xml.contains("<m:mathPr>"));
}

#[test]
fn frontmatter_docx_template_resolves_relative_and_errors_when_missing() {
    let dir = tempdir().unwrap();
    let tpl_dir = dir.path().join("templates");
    fs::create_dir_all(&tpl_dir).unwrap();
    let tpl_path = tpl_dir.join("corp.dotx");
    fs::write(&tpl_path, build_synthetic_corporate_dotx()).unwrap();

    // Valid relative `docx_template:` in YAML front-matter.
    let md_ok = "---\ntitle: Spec\ndocx_template: templates/corp.dotx\n---\n\n# Hello\n";
    let opts = DocxExportOptions {
        base_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    };
    let bytes = export_markdown_to_docx(md_ok, &opts).expect("front-matter template should load");
    let (_, contents) = read_zip_entries(&bytes);
    assert!(entry_text(&contents, "word/footer1.xml").contains("ACME CONFIDENTIAL FOOTER"));

    // Missing front-matter template must fail loudly (no silent fallback).
    let md_missing = "---\ndocx_template: templates/does-not-exist.dotx\n---\n\n# Hello\n";
    let err = export_markdown_to_docx(md_missing, &opts).unwrap_err();
    assert!(
        matches!(err, DocxExportError::Template(_)),
        "expected Template error for missing front-matter template, got {err:?}"
    );

    // Corrupt template file must fail loudly.
    let corrupt_path = tpl_dir.join("corrupt.docx");
    fs::write(&corrupt_path, b"not a zip archive").unwrap();
    let opts_corrupt = DocxExportOptions {
        template_path: Some(corrupt_path),
        ..Default::default()
    };
    let err_corrupt = export_markdown_to_docx("# Hello\n", &opts_corrupt).unwrap_err();
    assert!(
        matches!(err_corrupt, DocxExportError::Template(_)),
        "expected Template error for corrupt archive, got {err_corrupt:?}"
    );
}
