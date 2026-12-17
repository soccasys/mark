//! External `.docx` / `.dotx` corporate template loader and starter-template generator.
//!
//! Loads Level 2 "corporate stationery" templates: styles, theme, numbering, fonts,
//! page setup (`<w:sectPr>`), settings, and verbatim headers/footers (including any
//! embedded images/logos and their `.rels` parts). Template body content is ignored.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use zip::ZipArchive;

use crate::export::docx::omml::escape_xml;
use crate::export::docx::style::{
    DocxStyleMap, DocxTemplate, ExtraDocumentRel, ExtraPackagePart, HeaderFooterKind, PageLayout,
    TemplateHeaderFooter, build_default_numbering_xml, build_default_theme_xml,
    build_mark_numbering_fragments,
};
use crate::export::docx::{DocxExportOptions, export_markdown_to_docx};

const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

const REL_THEME: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
const REL_FONT_TABLE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable";
const REL_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const REL_NUMBERING: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
const REL_SETTINGS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings";

const CT_FONT_TABLE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml";

#[derive(Debug, Clone)]
struct ParsedRel {
    id: String,
    rel_type: String,
    target: String,
    external: bool,
}

#[derive(Debug, Clone)]
struct StyleInfo {
    style_type: String,
    style_id: String,
    name_lower: String,
    is_default: bool,
    has_num_pr: bool,
    has_first_row_style: bool,
    sz_half_pt: Option<u32>,
}

#[derive(Default)]
struct ContentTypeMap {
    defaults: HashMap<String, String>,
    overrides: HashMap<String, String>,
}

impl DocxTemplate {
    /// Loads a `.docx` or `.dotx` template file from disk.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let bytes = fs::read(path)
            .map_err(|e| format!("failed to read DOCX template '{}': {e}", path.display()))?;
        Self::from_bytes(&bytes)
            .map_err(|e| format!("invalid DOCX template '{}': {e}", path.display()))
    }

    /// Loads a `.docx` or `.dotx` template from raw ZIP bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| format!("not a valid ZIP/.docx/.dotx archive: {e}"))?;

        let entries = read_all_zip_entries(&mut archive)?;

        let doc_xml = get_utf8_entry(&entries, "word/document.xml")
            .ok_or_else(|| "missing required part `word/document.xml`".to_string())?;
        let raw_styles_xml = get_utf8_entry(&entries, "word/styles.xml")
            .ok_or_else(|| "missing required part `word/styles.xml`".to_string())?;

        let content_types = get_utf8_entry(&entries, "[Content_Types].xml")
            .as_deref()
            .map(parse_content_types)
            .unwrap_or_default();

        let doc_rels = get_utf8_entry(&entries, "word/_rels/document.xml.rels")
            .as_deref()
            .map(parse_rels)
            .transpose()?
            .unwrap_or_default();
        let doc_rels_by_id: HashMap<&str, &ParsedRel> =
            doc_rels.iter().map(|r| (r.id.as_str(), r)).collect();

        // 1. Extract `<w:sectPr>` page geometry, orientation, extra properties, and header/footer refs.
        let sect = extract_sect_pr(&doc_xml)?;

        // 2. Copy referenced headers/footers and all transitive dependencies (logos, images, `.rels`).
        let mut headers_footers: Vec<TemplateHeaderFooter> = Vec::new();
        let mut extra_parts: Vec<ExtraPackagePart> = Vec::new();
        let mut seen_extra_paths: HashSet<String> = HashSet::new();
        let mut extra_defaults: HashMap<String, String> = HashMap::new();
        let mut seen_hf_targets: HashSet<(bool, u8, String)> = HashSet::new();

        for (is_header, kind, rid) in &sect.hf_refs {
            let Some(rel) = doc_rels_by_id.get(rid.as_str()) else {
                continue;
            };
            if rel.external {
                continue;
            }
            let zip_path = resolve_zip_path("word", &rel.target);
            let Some(hf_xml) = get_utf8_entry(&entries, &zip_path) else {
                continue;
            };
            // Normalize target relative to `word/` so `document.xml.rels` points cleanly to it.
            let target = zip_path
                .strip_prefix("word/")
                .unwrap_or(&rel.target)
                .to_string();
            let kind_tag = match kind {
                HeaderFooterKind::Default => 0,
                HeaderFooterKind::First => 1,
                HeaderFooterKind::Even => 2,
            };
            if !seen_hf_targets.insert((*is_header, kind_tag, target.clone())) {
                continue;
            }
            headers_footers.push(TemplateHeaderFooter {
                is_header: *is_header,
                kind: *kind,
                target,
                xml: hf_xml,
            });
            copy_part_dependencies(
                &zip_path,
                &entries,
                &content_types,
                &mut extra_parts,
                &mut seen_extra_paths,
                &mut extra_defaults,
            )?;
        }

        // 3. Copy theme (and any theme `.rels` dependencies).
        let theme_zip_path = doc_rels
            .iter()
            .find(|r| r.rel_type == REL_THEME && !r.external)
            .map(|r| resolve_zip_path("word", &r.target))
            .unwrap_or_else(|| "word/theme/theme1.xml".to_string());
        let theme_xml = if let Some(xml) = get_utf8_entry(&entries, &theme_zip_path) {
            copy_part_dependencies(
                &theme_zip_path,
                &entries,
                &content_types,
                &mut extra_parts,
                &mut seen_extra_paths,
                &mut extra_defaults,
            )?;
            xml
        } else {
            build_default_theme_xml()
        };

        // 4. Copy fontTable.xml (and any embedded fonts referenced by fontTable.xml.rels).
        let mut extra_doc_rels: Vec<ExtraDocumentRel> = Vec::new();
        if let Some(ft_rel) = doc_rels
            .iter()
            .find(|r| r.rel_type == REL_FONT_TABLE && !r.external)
        {
            let ft_zip = resolve_zip_path("word", &ft_rel.target);
            if let Some(ft_bytes) = entries.get(&ft_zip) {
                if seen_extra_paths.insert(ft_zip.clone()) {
                    let ct = content_types
                        .overrides
                        .get(&ft_zip)
                        .cloned()
                        .unwrap_or_else(|| CT_FONT_TABLE.to_string());
                    extra_parts.push(ExtraPackagePart {
                        zip_path: ft_zip.clone(),
                        bytes: ft_bytes.clone(),
                        content_type_override: Some(ct),
                    });
                }
                let target = ft_zip
                    .strip_prefix("word/")
                    .unwrap_or(&ft_rel.target)
                    .to_string();
                extra_doc_rels.push(ExtraDocumentRel {
                    rel_type: REL_FONT_TABLE.to_string(),
                    target,
                    external: false,
                });
                copy_part_dependencies(
                    &ft_zip,
                    &entries,
                    &content_types,
                    &mut extra_parts,
                    &mut seen_extra_paths,
                    &mut extra_defaults,
                )?;
            }
        }

        // 5. Resolve `styles.xml` (may be at custom rel target, usually `word/styles.xml`).
        let styles_zip_path = doc_rels
            .iter()
            .find(|r| r.rel_type == REL_STYLES && !r.external)
            .map(|r| resolve_zip_path("word", &r.target))
            .unwrap_or_else(|| "word/styles.xml".to_string());
        let styles_source = get_utf8_entry(&entries, &styles_zip_path).unwrap_or(raw_styles_xml);

        let StylesResolution {
            styles_xml,
            mut style_map,
            custom_table_style,
            headings_have_numbering,
            detected_font_size_pt,
        } = resolve_and_augment_styles(&styles_source)?;

        // 6. Merge bullet & ordered list definitions into `word/numbering.xml` with non-colliding IDs.
        let num_zip_path = doc_rels
            .iter()
            .find(|r| r.rel_type == REL_NUMBERING && !r.external)
            .map(|r| resolve_zip_path("word", &r.target))
            .unwrap_or_else(|| "word/numbering.xml".to_string());
        let (numbering_xml, bullet_num_id, ordered_num_id) =
            if let Some(raw_num) = get_utf8_entry(&entries, &num_zip_path) {
                augment_numbering_xml(&raw_num)?
            } else {
                (build_default_numbering_xml(), 1, 2)
            };
        style_map.bullet_num_id = bullet_num_id;
        style_map.ordered_num_id = ordered_num_id;

        // 7. Load `word/settings.xml` if present.
        let settings_zip_path = doc_rels
            .iter()
            .find(|r| r.rel_type == REL_SETTINGS && !r.external)
            .map(|r| resolve_zip_path("word", &r.target))
            .unwrap_or_else(|| "word/settings.xml".to_string());
        let settings_xml = get_utf8_entry(&entries, &settings_zip_path);

        let mut extra_content_type_defaults: Vec<(String, String)> =
            extra_defaults.into_iter().collect();
        extra_content_type_defaults.sort_by(|a, b| a.0.cmp(&b.0));

        Ok(Self {
            style_map,
            page_layout: sect.page_layout,
            styles_xml,
            numbering_xml,
            theme_xml,
            settings_xml,
            extra_sect_pr_xml: sect.extra_sect_pr_xml,
            extra_sect_pr_tail_xml: sect.extra_sect_pr_tail_xml,
            template_different_first_page: sect.title_pg,
            page_orient: sect.page_orient,
            headers_footers,
            extra_parts,
            extra_doc_rels,
            extra_content_type_defaults,
            is_custom_template: true,
            custom_table_style,
            headings_have_numbering,
            detected_font_size_pt,
        })
    }
}

/// Generates a clean starter `.docx` reference template containing samples of every
/// semantic Word style used by Mark, ready to restyle in Microsoft Word or LibreOffice.
pub fn build_starter_docx_template_bytes() -> Result<Vec<u8>, String> {
    let sample_md = r#"---
title: Mark Reference Template
subtitle: Customize styles, page margins, headers, and footers in Word or LibreOffice
author: Your Organization
version: v1.0
date: 2026-01-01
header: Mark Reference Template
footer: Your Organization — Confidential
page_numbers: true
title_block: true
toc: true
---

# Heading 1 — Document Section

This is a **Normal** body paragraph with *italic*, ~~strikethrough~~, `InlineCode`, a [Hyperlink](https://example.com), inline math $E = mc^2$, and a footnote reference[^1].

## Heading 2 — Subsection

> This is a **Quote** paragraph. Modify the `Quote` style to change callout borders, shading, or indentation.

### Heading 3 — Lists

- Bullet list item one
  - Nested bullet item
- Bullet list item two

1. Ordered list item one
   1. Nested ordered item
2. Ordered list item two

#### Heading 4 — Code Block

```rust
// Modify the `CodeBlock` style to adjust monospace font, shading, or borders.
fn main() {
    println!("Hello from Mark!");
}
```

##### Heading 5 — Tables

| Column A | Column B | Column C |
| :--- | :---: | ---: |
| Styled with `MarkTable` | Centered `TableCell` | Right-aligned |
| Edit table borders & fills | In Word's Table Design tab | `42.0` |

###### Heading 6 — Display Math

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$

[^1]: Styled with `FootnoteText` and `FootnoteReference`.
"#;

    let opts = DocxExportOptions {
        title: Some("Mark Reference Template".to_string()),
        ..Default::default()
    };
    export_markdown_to_docx(sample_md, &opts).map_err(|e| e.to_string())
}

/// Merges `<w:updateFields w:val="true"/>` and `<m:mathPr>` into a template's
/// `word/settings.xml`, stripping `<w:endnotePr>` (and `<w:footnotePr>` when the
/// exported document has no footnotes) so Word never warns about missing parts.
pub(crate) fn merge_settings_xml(
    template_settings: &str,
    update_fields: bool,
    has_footnotes: bool,
) -> String {
    let Ok(doc) = roxmltree::Document::parse(template_settings) else {
        return template_settings.to_string();
    };
    let root = doc.root_element();

    let mut remove_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut has_update_fields = false;
    let mut has_math_pr = false;

    for child in root.children().filter(|n| n.is_element()) {
        let name = child.tag_name().name();
        if name == "endnotePr" || (!has_footnotes && name == "footnotePr") {
            remove_ranges.push(child.range());
        } else if name == "updateFields" {
            has_update_fields = true;
        } else if name == "mathPr" {
            has_math_pr = true;
        }
    }

    let mut out = template_settings.to_string();

    // Remove stripped elements in reverse byte order so earlier ranges stay valid.
    remove_ranges.sort_by(|a, b| b.start.cmp(&a.start));
    for r in remove_ranges {
        if r.start <= r.end && r.end <= out.len() {
            out.replace_range(r, "");
        }
    }

    let mut additions = String::new();
    if update_fields && !has_update_fields {
        additions.push_str("  <w:updateFields w:val=\"true\"/>\n");
    }
    if !has_math_pr {
        // Ensure `xmlns:m` is declared on `<w:settings ...>` before inserting `<m:mathPr>`.
        let has_m_ns = root.namespaces().any(|ns| ns.name() == Some("m"));
        if !has_m_ns
            && let Some(open_end) = out.find("<w:settings").and_then(|s| out[s..].find('>').map(|o| s + o))
        {
            out.insert_str(open_end, &format!(" xmlns:m=\"{NS_M}\""));
        }
        additions.push_str(DEFAULT_MATH_PR_XML);
    }

    if !additions.is_empty()
        && let Some(close_idx) = out.rfind("</w:settings>")
    {
        out.insert_str(close_idx, &additions);
    }

    out
}

const DEFAULT_MATH_PR_XML: &str = r#"  <m:mathPr>
    <m:mathFont m:val="Cambria Math"/>
    <m:brkBin m:val="before"/>
    <m:brkBinSub m:val="--"/>
    <m:smallFrac m:val="0"/>
    <m:dispDef/>
    <m:lMargin m:val="0"/>
    <m:rMargin m:val="0"/>
    <m:defJc m:val="centerGroup"/>
    <m:wrapIndent m:val="1440"/>
    <m:intLim m:val="subSup"/>
    <m:naryLim m:val="undOvr"/>
  </m:mathPr>
"#;

fn read_all_zip_entries(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
) -> Result<HashMap<String, Vec<u8>>, String> {
    let mut map = HashMap::with_capacity(archive.len());
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("failed to read ZIP entry #{i}: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|e| format!("invalid ZIP entry path: {e}"))?
            .replace('\\', "/");
        let mut buf = Vec::with_capacity(entry.size().min(16 * 1024 * 1024) as usize);
        entry
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed to decompress `{name}`: {e}"))?;
        map.insert(name, buf);
    }
    Ok(map)
}

fn get_utf8_entry(entries: &HashMap<String, Vec<u8>>, path: &str) -> Option<String> {
    let bytes = entries.get(path)?;
    // Strip UTF-8 BOM if present.
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8(stripped.to_vec()).ok()
}

fn parse_content_types(xml: &str) -> ContentTypeMap {
    let mut map = ContentTypeMap::default();
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return map;
    };
    for child in doc.root_element().children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "Default" => {
                if let (Some(ext), Some(ct)) =
                    (child.attribute("Extension"), child.attribute("ContentType"))
                {
                    map.defaults
                        .insert(ext.to_ascii_lowercase(), ct.to_string());
                }
            }
            "Override" => {
                if let (Some(part), Some(ct)) =
                    (child.attribute("PartName"), child.attribute("ContentType"))
                {
                    let norm = part.trim_start_matches('/').to_string();
                    map.overrides.insert(norm, ct.to_string());
                }
            }
            _ => {}
        }
    }
    map
}

fn parse_rels(xml: &str) -> Result<Vec<ParsedRel>, String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| format!("malformed `.rels` XML: {e}"))?;
    let mut out = Vec::new();
    for child in doc.root_element().children().filter(|n| n.is_element()) {
        if child.tag_name().name() != "Relationship" {
            continue;
        }
        let Some(id) = child.attribute("Id") else {
            continue;
        };
        let Some(rel_type) = child.attribute("Type") else {
            continue;
        };
        let Some(target) = child.attribute("Target") else {
            continue;
        };
        let external = child
            .attribute("TargetMode")
            .is_some_and(|m| m.eq_ignore_ascii_case("External"));
        out.push(ParsedRel {
            id: id.to_string(),
            rel_type: rel_type.to_string(),
            target: target.to_string(),
            external,
        });
    }
    Ok(out)
}

fn resolve_zip_path(base_dir: &str, target: &str) -> String {
    let cleaned = target.replace('\\', "/");
    if let Some(abs) = cleaned.strip_prefix('/') {
        return normalize_segments(abs);
    }
    if base_dir.is_empty() {
        normalize_segments(&cleaned)
    } else {
        normalize_segments(&format!("{base_dir}/{cleaned}"))
    }
}

fn normalize_segments(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn parent_dir(zip_path: &str) -> &str {
    match zip_path.rfind('/') {
        Some(idx) => &zip_path[..idx],
        None => "",
    }
}

fn rels_path_for_part(zip_path: &str) -> String {
    match zip_path.rfind('/') {
        Some(idx) => {
            let dir = &zip_path[..idx];
            let file = &zip_path[idx + 1..];
            format!("{dir}/_rels/{file}.rels")
        }
        None => format!("_rels/{zip_path}.rels"),
    }
}

fn infer_default_content_type(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        "odttf" => "application/vnd.openxmlformats-officedocument.obfuscatedFont",
        "ttf" => "application/x-font-ttf",
        "otf" => "application/vnd.ms-opentype",
        "rels" => "application/vnd.openxmlformats-package.relationships+xml",
        "xml" => "application/xml",
        _ => "application/octet-stream",
    }
}

fn copy_part_dependencies(
    owner_zip_path: &str,
    entries: &HashMap<String, Vec<u8>>,
    content_types: &ContentTypeMap,
    extra_parts: &mut Vec<ExtraPackagePart>,
    seen_paths: &mut HashSet<String>,
    extra_defaults: &mut HashMap<String, String>,
) -> Result<(), String> {
    let rels_zip = rels_path_for_part(owner_zip_path);
    let Some(rels_bytes) = entries.get(&rels_zip) else {
        return Ok(());
    };
    if seen_paths.insert(rels_zip.clone()) {
        extra_parts.push(ExtraPackagePart {
            zip_path: rels_zip.clone(),
            bytes: rels_bytes.clone(),
            content_type_override: None,
        });
    }
    let Some(rels_xml) = get_utf8_entry(entries, &rels_zip) else {
        return Ok(());
    };
    let rels = parse_rels(&rels_xml)?;
    let owner_dir = parent_dir(owner_zip_path);

    for rel in rels {
        if rel.external {
            continue;
        }
        let target_zip = resolve_zip_path(owner_dir, &rel.target);
        if target_zip == "word/document.xml" {
            continue;
        }
        let Some(target_bytes) = entries.get(&target_zip) else {
            continue;
        };
        if !seen_paths.insert(target_zip.clone()) {
            continue;
        }

        let ct_override = content_types.overrides.get(&target_zip).cloned();
        if ct_override.is_none()
            && let Some(ext) = target_zip
                .rsplit('.')
                .next()
                .map(|e| e.to_ascii_lowercase())
            && ext != "xml"
            && ext != "rels"
        {
            let ct = content_types
                .defaults
                .get(&ext)
                .cloned()
                .unwrap_or_else(|| infer_default_content_type(&ext).to_string());
            extra_defaults.entry(ext).or_insert(ct);
        }

        extra_parts.push(ExtraPackagePart {
            zip_path: target_zip.clone(),
            bytes: target_bytes.clone(),
            content_type_override: ct_override,
        });

        // Recurse for transitive dependencies (e.g. a chart or VML drawing inside a header).
        copy_part_dependencies(
            &target_zip,
            entries,
            content_types,
            extra_parts,
            seen_paths,
            extra_defaults,
        )?;
    }

    Ok(())
}

struct ExtractedSectPr {
    page_layout: PageLayout,
    page_orient: Option<String>,
    title_pg: bool,
    extra_sect_pr_xml: String,
    extra_sect_pr_tail_xml: String,
    hf_refs: Vec<(bool, HeaderFooterKind, String)>,
}

fn extract_sect_pr(doc_xml: &str) -> Result<ExtractedSectPr, String> {
    let doc = roxmltree::Document::parse(doc_xml)
        .map_err(|e| format!("malformed `word/document.xml`: {e}"))?;

    let body = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "body");

    // Prefer the direct body-level `<w:sectPr>` (the final section properties); fall back
    // to the last `<w:sectPr>` anywhere in the document if needed.
    let sect_pr = body
        .and_then(|b| {
            b.children()
                .find(|c| c.is_element() && c.tag_name().name() == "sectPr")
        })
        .or_else(|| {
            doc.descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "sectPr")
                .last()
        });

    let mut page_layout = PageLayout::default();
    let mut page_orient: Option<String> = None;
    let mut title_pg = false;
    let mut extra_sect_pr_xml = String::new();
    let mut extra_sect_pr_tail_xml = String::new();
    let mut hf_refs: Vec<(bool, HeaderFooterKind, String)> = Vec::new();

    if let Some(sp) = sect_pr {
        for child in sp.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "pgSz" => {
                    if let Some(w) = attr_w(child, "w").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.width_twips = w;
                    }
                    if let Some(h) = attr_w(child, "h").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.height_twips = h;
                    }
                    if let Some(o) = attr_w(child, "orient") {
                        page_orient = Some(o.to_string());
                    }
                }
                "pgMar" => {
                    if let Some(v) = attr_w(child, "top").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.margin_top_twips = v;
                    }
                    if let Some(v) = attr_w(child, "bottom").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.margin_bottom_twips = v;
                    }
                    if let Some(v) = attr_w(child, "left").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.margin_left_twips = v;
                    }
                    if let Some(v) = attr_w(child, "right").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.margin_right_twips = v;
                    }
                    if let Some(v) = attr_w(child, "header").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.header_twips = v;
                    }
                    if let Some(v) = attr_w(child, "footer").and_then(|s| s.parse::<u32>().ok()) {
                        page_layout.footer_twips = v;
                    }
                }
                "titlePg" => {
                    let val = attr_w(child, "val").unwrap_or("1");
                    title_pg = !matches!(val.to_ascii_lowercase().as_str(), "0" | "false" | "off");
                }
                "headerReference" => {
                    if let Some(rid) = attr_r(child, "id") {
                        let kind = parse_hf_kind(attr_w(child, "type"));
                        hf_refs.push((true, kind, rid.to_string()));
                    }
                }
                "footerReference" => {
                    if let Some(rid) = attr_r(child, "id") {
                        let kind = parse_hf_kind(attr_w(child, "type"));
                        hf_refs.push((false, kind, rid.to_string()));
                    }
                }
                "paperSrc" | "pgBorders" | "lnNumType" | "pgNumType" | "cols" | "formProt"
                | "vAlign" | "noEndnote" => {
                    extra_sect_pr_xml.push_str(&doc_xml[child.range()]);
                }
                "textDirection" | "bidi" | "rtlGutter" | "docGrid" => {
                    extra_sect_pr_tail_xml.push_str(&doc_xml[child.range()]);
                }
                _ => {
                    // Skip `footnotePr`, `endnotePr`, and non-standard extension elements.
                }
            }
        }
    }

    Ok(ExtractedSectPr {
        page_layout,
        page_orient,
        title_pg,
        extra_sect_pr_xml,
        extra_sect_pr_tail_xml,
        hf_refs,
    })
}

fn parse_hf_kind(raw: Option<&str>) -> HeaderFooterKind {
    match raw.unwrap_or("default").to_ascii_lowercase().as_str() {
        "first" => HeaderFooterKind::First,
        "even" => HeaderFooterKind::Even,
        _ => HeaderFooterKind::Default,
    }
}

fn attr_w<'a>(node: roxmltree::Node<'a, 'a>, local: &str) -> Option<&'a str> {
    node.attribute((NS_W, local))
        .or_else(|| node.attribute(local))
}

fn attr_r<'a>(node: roxmltree::Node<'a, 'a>, local: &str) -> Option<&'a str> {
    node.attribute((NS_R, local))
        .or_else(|| node.attribute(local))
}

struct StylesResolution {
    styles_xml: String,
    style_map: DocxStyleMap,
    custom_table_style: bool,
    headings_have_numbering: bool,
    detected_font_size_pt: Option<f32>,
}

fn resolve_and_augment_styles(raw_styles_xml: &str) -> Result<StylesResolution, String> {
    let doc = roxmltree::Document::parse(raw_styles_xml)
        .map_err(|e| format!("malformed `word/styles.xml`: {e}"))?;
    let root = doc.root_element();

    let mut styles: Vec<StyleInfo> = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut doc_default_sz: Option<u32> = None;

    for child in root.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "docDefaults" => {
                doc_default_sz = child
                    .descendants()
                    .find(|n| n.is_element() && n.tag_name().name() == "sz")
                    .and_then(|n| attr_w(n, "val"))
                    .and_then(|s| s.parse::<u32>().ok());
            }
            "style" => {
                let style_type = attr_w(child, "type").unwrap_or("paragraph").to_string();
                let Some(style_id) = attr_w(child, "styleId").map(|s| s.to_string()) else {
                    continue;
                };
                used_ids.insert(style_id.clone());
                let name_lower = child
                    .children()
                    .find(|n| n.is_element() && n.tag_name().name() == "name")
                    .and_then(|n| attr_w(n, "val"))
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let is_default = attr_w(child, "default")
                    .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
                let has_num_pr = child
                    .children()
                    .find(|n| n.is_element() && n.tag_name().name() == "pPr")
                    .is_some_and(|ppr| {
                        ppr.children()
                            .any(|c| c.is_element() && c.tag_name().name() == "numPr")
                    });
                let has_first_row_style = child.children().any(|c| {
                    c.is_element()
                        && c.tag_name().name() == "tblStylePr"
                        && attr_w(c, "type").is_some_and(|t| t == "firstRow")
                });
                let sz_half_pt = child
                    .children()
                    .find(|n| n.is_element() && n.tag_name().name() == "rPr")
                    .and_then(|rpr| {
                        rpr.children()
                            .find(|c| c.is_element() && c.tag_name().name() == "sz")
                    })
                    .and_then(|sz| attr_w(sz, "val"))
                    .and_then(|s| s.parse::<u32>().ok());

                styles.push(StyleInfo {
                    style_type,
                    style_id,
                    name_lower,
                    is_default,
                    has_num_pr,
                    has_first_row_style,
                    sz_half_pt,
                });
            }
            _ => {}
        }
    }

    let find_style = |stype: &str, names: &[&str], ids: &[&str]| -> Option<&StyleInfo> {
        for &target_name in names {
            if let Some(s) = styles
                .iter()
                .find(|s| s.style_type == stype && s.name_lower == target_name)
            {
                return Some(s);
            }
        }
        for &target_id in ids {
            if let Some(s) = styles.iter().find(|s| {
                s.style_type == stype && s.style_id.eq_ignore_ascii_case(target_id)
            }) {
                return Some(s);
            }
        }
        None
    };

    let mut injected = String::new();
    let mut style_map = DocxStyleMap::default();

    // 1. Normal paragraph style.
    let normal_info = find_style("paragraph", &["normal"], &["Normal"])
        .or_else(|| {
            styles
                .iter()
                .find(|s| s.style_type == "paragraph" && s.is_default)
        });
    let normal_id = if let Some(s) = normal_info {
        s.style_id.clone()
    } else {
        let id = alloc_unique_id(&mut used_ids, "Normal");
        injected.push_str(&format!(
            "  <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"{id}\"><w:name w:val=\"Normal\"/></w:style>\n"
        ));
        id
    };
    let normal_sz = normal_info.and_then(|s| s.sz_half_pt).or(doc_default_sz);
    let base_pt = normal_sz
        .map(|hp| (hp as f32 / 2.0).clamp(8.0, 18.0))
        .unwrap_or(10.5);
    let sz_half = |pt: f32| (pt * 2.0).round() as u32;
    let code_sz = sz_half((base_pt * 0.88).max(8.0));
    let small_sz = sz_half((base_pt * 0.86).max(8.0));
    let meta_sz = sz_half((base_pt * 0.92).max(8.5));
    let normal_esc = escape_xml(&normal_id);
    style_map.normal = normal_id.clone();

    // 2. Headings 1..=6 (resolve by canonical `heading N`, inject missing levels with `outlineLvl`).
    let mut headings_have_numbering = false;
    let heading_scales = [1.85_f32, 1.42, 1.18, 1.06, 1.0, 0.94];
    for lvl in 1..=6usize {
        let cname = format!("heading {lvl}");
        let cid = format!("Heading{lvl}");
        if let Some(s) = find_style("paragraph", &[cname.as_str()], &[cid.as_str()]) {
            if s.has_num_pr {
                headings_have_numbering = true;
            }
            style_map.headings[lvl - 1] = s.style_id.clone();
        } else {
            let id = alloc_unique_id(&mut used_ids, &cid);
            let h_sz = sz_half(base_pt * heading_scales[lvl - 1]);
            let outline = lvl - 1;
            let italic = if lvl == 6 { "<w:i/>" } else { "" };
            injected.push_str(&format!(
                r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="heading {lvl}"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:next w:val="{normal_esc}"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="200" w:after="80"/>
      <w:outlineLvl w:val="{outline}"/>
    </w:pPr>
    <w:rPr>
      <w:b/>{italic}
      <w:sz w:val="{h_sz}"/>
      <w:szCs w:val="{h_sz}"/>
    </w:rPr>
  </w:style>
"#
            ));
            style_map.headings[lvl - 1] = id;
        }
    }

    // 3. Title, Subtitle, Metadata line.
    if let Some(s) = find_style("paragraph", &["title"], &["Title"]) {
        style_map.title = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "Title");
        let title_sz = sz_half(base_pt * 2.15);
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="Title"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:next w:val="{normal_esc}"/>
    <w:qFormat/>
    <w:pPr><w:keepNext/><w:spacing w:before="0" w:after="100"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="{title_sz}"/><w:szCs w:val="{title_sz}"/></w:rPr>
  </w:style>
"#
        ));
        style_map.title = id;
    }

    if let Some(s) = find_style("paragraph", &["subtitle"], &["Subtitle"]) {
        style_map.subtitle = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "Subtitle");
        let sub_sz = sz_half(base_pt * 1.2);
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="Subtitle"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:next w:val="{normal_esc}"/>
    <w:qFormat/>
    <w:pPr><w:keepNext/><w:spacing w:before="0" w:after="160"/></w:pPr>
    <w:rPr><w:color w:val="4B5563"/><w:sz w:val="{sub_sz}"/><w:szCs w:val="{sub_sz}"/></w:rPr>
  </w:style>
"#
        ));
        style_map.subtitle = id;
    }

    if let Some(s) = find_style(
        "paragraph",
        &["document metadata", "markmeta"],
        &["MarkMeta"],
    ) {
        style_map.meta_line = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "MarkMeta");
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="Document Metadata"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:pPr>
      <w:spacing w:before="0" w:after="200"/>
      <w:pBdr><w:bottom w:val="single" w:sz="6" w:space="8" w:color="E5E7EB"/></w:pBdr>
    </w:pPr>
    <w:rPr><w:color w:val="6B7280"/><w:sz w:val="{meta_sz}"/><w:szCs w:val="{meta_sz}"/></w:rPr>
  </w:style>
"#
        ));
        style_map.meta_line = id;
    }

    // 4. Quote.
    if let Some(s) = find_style(
        "paragraph",
        &["quote", "intense quote", "block text"],
        &["Quote", "BlockText"],
    ) {
        style_map.quote = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "Quote");
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="Quote"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:qFormat/>
    <w:pPr>
      <w:pBdr><w:left w:val="single" w:sz="18" w:space="10" w:color="93C5FD"/></w:pBdr>
      <w:shd w:val="clear" w:color="auto" w:fill="F8FAFC"/>
      <w:spacing w:before="80" w:after="100"/>
      <w:ind w:left="360" w:right="180"/>
    </w:pPr>
    <w:rPr><w:color w:val="4B5563"/></w:rPr>
  </w:style>
"#
        ));
        style_map.quote = id;
    }

    // 5. Code block & inline code.
    if let Some(s) = find_style(
        "paragraph",
        &[
            "code block",
            "codeblock",
            "source code",
            "sourcecode",
            "html preformatted",
            "preformatted text",
        ],
        &["CodeBlock", "SourceCode", "HTMLPreformatted"],
    ) {
        style_map.code_block = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "CodeBlock");
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="Code Block"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:pPr>
      <w:pBdr>
        <w:top w:val="single" w:sz="4" w:space="4" w:color="E5E7EB"/>
        <w:left w:val="single" w:sz="4" w:space="8" w:color="E5E7EB"/>
        <w:bottom w:val="single" w:sz="4" w:space="4" w:color="E5E7EB"/>
        <w:right w:val="single" w:sz="4" w:space="8" w:color="E5E7EB"/>
      </w:pBdr>
      <w:shd w:val="clear" w:color="auto" w:fill="F8FAFC"/>
      <w:spacing w:before="100" w:after="140" w:line="252" w:lineRule="auto"/>
      <w:ind w:left="120" w:right="120"/>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:rFonts w:ascii="JetBrains Mono" w:hAnsi="JetBrains Mono" w:cs="JetBrains Mono"/>
      <w:color w:val="1F2937"/>
      <w:sz w:val="{code_sz}"/>
      <w:szCs w:val="{code_sz}"/>
    </w:rPr>
  </w:style>
"#
        ));
        style_map.code_block = id;
    }

    if let Some(s) = find_style(
        "character",
        &[
            "inline code",
            "inlinecode",
            "verbatim char",
            "verbatimchar",
            "source text",
        ],
        &["InlineCode", "VerbatimChar", "SourceText"],
    ) {
        style_map.inline_code = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "InlineCode");
        injected.push_str(&format!(
            r#"  <w:style w:type="character" w:styleId="{id}">
    <w:name w:val="Inline Code"/>
    <w:rPr>
      <w:rFonts w:ascii="JetBrains Mono" w:hAnsi="JetBrains Mono" w:cs="JetBrains Mono"/>
      <w:color w:val="1E293B"/>
      <w:sz w:val="{code_sz}"/>
      <w:szCs w:val="{code_sz}"/>
      <w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/>
    </w:rPr>
  </w:style>
"#
        ));
        style_map.inline_code = id;
    }

    // 6. Hyperlink.
    if let Some(s) = find_style("character", &["hyperlink"], &["Hyperlink"]) {
        style_map.hyperlink = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "Hyperlink");
        injected.push_str(&format!(
            r#"  <w:style w:type="character" w:styleId="{id}">
    <w:name w:val="Hyperlink"/>
    <w:rPr><w:color w:val="2563EB"/><w:u w:val="single"/></w:rPr>
  </w:style>
"#
        ));
        style_map.hyperlink = id;
    }

    // 7. Table & TableCell.
    let custom_table_style;
    if let Some(s) = find_style("table", &["mark table", "marktable"], &["MarkTable"]) {
        style_map.table = s.style_id.clone();
        custom_table_style = true;
    } else if let Some(s) = find_style("table", &["table grid", "tablegrid"], &["TableGrid"]) {
        style_map.table = s.style_id.clone();
        custom_table_style = s.has_first_row_style;
    } else {
        let id = alloc_unique_id(&mut used_ids, "MarkTable");
        injected.push_str(&format!(
            r#"  <w:style w:type="table" w:styleId="{id}">
    <w:name w:val="Mark Table"/>
    <w:tblPr>
      <w:tblBorders>
        <w:top w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/>
        <w:left w:val="none"/>
        <w:bottom w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/>
        <w:right w:val="none"/>
        <w:insideH w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>
        <w:insideV w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>
      </w:tblBorders>
      <w:tblCellMar>
        <w:top w:w="90" w:type="dxa"/>
        <w:left w:w="130" w:type="dxa"/>
        <w:bottom w:w="90" w:type="dxa"/>
        <w:right w:w="130" w:type="dxa"/>
      </w:tblCellMar>
    </w:tblPr>
  </w:style>
"#
        ));
        style_map.table = id;
        custom_table_style = false;
    }

    if let Some(s) = find_style(
        "paragraph",
        &["table cell", "tablecell", "table text", "tabletext"],
        &["TableCell", "TableText"],
    ) {
        style_map.table_cell = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "TableCell");
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="Table Cell"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:pPr><w:spacing w:before="40" w:after="40" w:line="252" w:lineRule="auto"/><w:jc w:val="left"/></w:pPr>
  </w:style>
"#
        ));
        style_map.table_cell = id;
    }

    // 8. Footnotes, TOC heading, Header, Footer.
    if let Some(s) = find_style("paragraph", &["footnote text"], &["FootnoteText"]) {
        style_map.footnote_text = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "FootnoteText");
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="footnote text"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:pPr><w:spacing w:before="0" w:after="60" w:line="240" w:lineRule="auto"/><w:jc w:val="left"/></w:pPr>
    <w:rPr><w:sz w:val="{small_sz}"/><w:szCs w:val="{small_sz}"/></w:rPr>
  </w:style>
"#
        ));
        style_map.footnote_text = id;
    }

    if let Some(s) = find_style("character", &["footnote reference"], &["FootnoteReference"]) {
        style_map.footnote_reference = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "FootnoteReference");
        injected.push_str(&format!(
            r#"  <w:style w:type="character" w:styleId="{id}">
    <w:name w:val="footnote reference"/>
    <w:rPr><w:vertAlign w:val="superscript"/></w:rPr>
  </w:style>
"#
        ));
        style_map.footnote_reference = id;
    }

    if let Some(s) = find_style("paragraph", &["toc heading"], &["TOCHeading"]) {
        style_map.toc_heading = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "TOCHeading");
        let h2_sz = sz_half(base_pt * 1.42);
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="TOC Heading"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:next w:val="{normal_esc}"/>
    <w:pPr><w:keepNext/><w:spacing w:before="120" w:after="120"/></w:pPr>
    <w:rPr><w:b/><w:sz w:val="{h2_sz}"/><w:szCs w:val="{h2_sz}"/></w:rPr>
  </w:style>
"#
        ));
        style_map.toc_heading = id;
    }

    if let Some(s) = find_style("paragraph", &["header"], &["Header"]) {
        style_map.header = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "Header");
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="header"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr>
    <w:rPr><w:sz w:val="{small_sz}"/><w:szCs w:val="{small_sz}"/></w:rPr>
  </w:style>
"#
        ));
        style_map.header = id;
    }

    if let Some(s) = find_style("paragraph", &["footer"], &["Footer"]) {
        style_map.footer = s.style_id.clone();
    } else {
        let id = alloc_unique_id(&mut used_ids, "Footer");
        injected.push_str(&format!(
            r#"  <w:style w:type="paragraph" w:styleId="{id}">
    <w:name w:val="footer"/>
    <w:basedOn w:val="{normal_esc}"/>
    <w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr>
    <w:rPr><w:sz w:val="{small_sz}"/><w:szCs w:val="{small_sz}"/></w:rPr>
  </w:style>
"#
        ));
        style_map.footer = id;
    }

    let mut styles_xml = raw_styles_xml.to_string();
    if !injected.is_empty() {
        let close_idx = styles_xml
            .rfind("</w:styles>")
            .ok_or_else(|| "missing closing `</w:styles>` tag in `word/styles.xml`".to_string())?;
        styles_xml.insert_str(close_idx, &injected);
    }

    Ok(StylesResolution {
        styles_xml,
        style_map,
        custom_table_style,
        headings_have_numbering,
        detected_font_size_pt: normal_sz.map(|hp| (hp as f32 / 2.0).clamp(8.0, 18.0)),
    })
}

fn alloc_unique_id(used: &mut HashSet<String>, preferred: &str) -> String {
    if used.insert(preferred.to_string()) {
        return preferred.to_string();
    }
    let mark_pref = format!("Mark{preferred}");
    if used.insert(mark_pref.clone()) {
        return mark_pref;
    }
    let mut n = 1u32;
    loop {
        let candidate = format!("Mark{preferred}{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// Appends Mark's bullet and ordered list numbering definitions into an existing
/// `word/numbering.xml` using fresh non-colliding `abstractNumId` and `numId` values,
/// keeping all `<w:abstractNum>` elements strictly before `<w:num>` elements as required
/// by the WordprocessingML XSD schema.
fn augment_numbering_xml(raw_num_xml: &str) -> Result<(String, u32, u32), String> {
    let doc = roxmltree::Document::parse(raw_num_xml)
        .map_err(|e| format!("malformed `word/numbering.xml`: {e}"))?;
    let root = doc.root_element();

    let mut max_abs_id: Option<u32> = None;
    let mut max_num_id: Option<u32> = None;
    let mut first_num_offset: Option<usize> = None;

    for child in root.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "abstractNum" => {
                if let Some(v) = attr_w(child, "abstractNumId").and_then(|s| s.parse::<u32>().ok()) {
                    max_abs_id = Some(max_abs_id.map_or(v, |m| m.max(v)));
                }
            }
            "num" => {
                if first_num_offset.is_none() {
                    first_num_offset = Some(child.range().start);
                }
                if let Some(v) = attr_w(child, "numId").and_then(|s| s.parse::<u32>().ok()) {
                    max_num_id = Some(max_num_id.map_or(v, |m| m.max(v)));
                }
            }
            _ => {}
        }
    }

    let bullet_abs = max_abs_id.map_or(0, |m| m.saturating_add(1));
    let ordered_abs = bullet_abs.saturating_add(1);
    let bullet_num = max_num_id.map_or(1, |m| m.saturating_add(1));
    let ordered_num = bullet_num.saturating_add(1);

    let (abs_xml, num_xml) =
        build_mark_numbering_fragments(bullet_abs, ordered_abs, bullet_num, ordered_num);

    let close_idx = raw_num_xml
        .rfind("</w:numbering>")
        .ok_or_else(|| "missing closing `</w:numbering>` tag in `word/numbering.xml`".to_string())?;

    let mut out = raw_num_xml.to_string();
    // Insert `<w:num>` at the end first (higher offset), then `<w:abstractNum>` before the
    // first `<w:num>` (lower offset) so indices remain valid without adjustment.
    out.insert_str(close_idx, &num_xml);
    let abs_insert_idx = first_num_offset.unwrap_or(close_idx);
    out.insert_str(abs_insert_idx, &abs_xml);

    Ok((out, bullet_num, ordered_num))
}
