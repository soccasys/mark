//! Low-level OOXML `.docx` ZIP package assembler.
//!
//! Collects relationships, media binaries, footnotes, headers/footers, and body XML,
//! then writes a standards-compliant WordprocessingML ZIP archive in pure Rust.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::export::docx::media::PreparedImage;
use crate::export::docx::omml::escape_xml;
use crate::export::docx::style::{DocxTemplate, HeaderFooterKind, PageLayout};
use crate::export::docx::template::merge_settings_xml;

#[derive(Debug, Clone)]
struct Relationship {
    id: String,
    rel_type: String,
    target: String,
    external: bool,
}

#[derive(Debug, Clone)]
struct MediaPart {
    /// Path inside ZIP, e.g. `word/media/image1.png`.
    zip_path: String,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FootnoteEntry {
    pub id: u32,
    /// Paragraph XML fragments inside `<w:footnote>`.
    pub body_xml: String,
}

#[derive(Debug, Clone, Default)]
pub struct CoreMetadata {
    pub title: Option<String>,
    pub subject: Option<String>,
    pub creator: Option<String>,
    pub description: Option<String>,
}

pub struct DocxPackage {
    pub template: DocxTemplate,
    pub metadata: CoreMetadata,
    pub body_xml: String,
    pub header_xml: Option<String>,
    pub footer_xml: Option<String>,
    pub different_first_page: bool,
    pub has_toc: bool,
    relationships: Vec<Relationship>,
    media: Vec<MediaPart>,
    media_exts: BTreeSet<&'static str>,
    footnotes: Vec<FootnoteEntry>,
    next_rel_id: u32,
    next_media_id: u32,
    next_drawing_id: u32,
    next_bookmark_id: u32,
}

const REL_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const REL_NUMBERING: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
const REL_SETTINGS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings";
const REL_THEME: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
const REL_FOOTNOTES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes";
const REL_HEADER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const REL_FOOTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";
const REL_IMAGE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
const REL_HYPERLINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

impl DocxPackage {
    pub fn new(template: DocxTemplate, metadata: CoreMetadata) -> Self {
        let mut pkg = Self {
            template,
            metadata,
            body_xml: String::with_capacity(16_384),
            header_xml: None,
            footer_xml: None,
            different_first_page: false,
            has_toc: false,
            relationships: Vec::new(),
            media: Vec::new(),
            media_exts: BTreeSet::new(),
            footnotes: Vec::new(),
            next_rel_id: 1,
            next_media_id: 1,
            next_drawing_id: 1,
            next_bookmark_id: 1,
        };
        pkg.add_rel(REL_STYLES, "styles.xml", false);
        pkg.add_rel(REL_NUMBERING, "numbering.xml", false);
        pkg.add_rel(REL_SETTINGS, "settings.xml", false);
        pkg.add_rel(REL_THEME, "theme/theme1.xml", false);
        let extra_doc_rels = pkg.template.extra_doc_rels.clone();
        for rel in extra_doc_rels {
            pkg.add_rel(rel.rel_type, rel.target, rel.external);
        }
        pkg
    }

    fn add_rel(
        &mut self,
        rel_type: impl Into<String>,
        target: impl Into<String>,
        external: bool,
    ) -> String {
        let id = format!("rId{}", self.next_rel_id);
        self.next_rel_id += 1;
        self.relationships.push(Relationship {
            id: id.clone(),
            rel_type: rel_type.into(),
            target: target.into(),
            external,
        });
        id
    }

    pub fn add_hyperlink(&mut self, url: &str) -> String {
        self.add_rel(REL_HYPERLINK, url.to_string(), true)
    }

    pub fn next_bookmark_id(&mut self) -> u32 {
        let id = self.next_bookmark_id;
        self.next_bookmark_id += 1;
        id
    }

    pub fn add_footnote(&mut self, body_xml: String) -> u32 {
        let id = (self.footnotes.len() as u32) + 1;
        self.footnotes.push(FootnoteEntry { id, body_xml });
        id
    }

    /// Registers a prepared image (and optional dual-embedded vector SVG) and returns
    /// an inline `<w:drawing>...</w:drawing>` OOXML element ready to drop inside a `<w:r>`.
    pub fn add_image_drawing(&mut self, img: PreparedImage) -> String {
        let media_prefix = if self.template.is_custom_template {
            "mark_image"
        } else {
            "image"
        };
        let raster_idx = self.next_media_id;
        self.next_media_id += 1;
        let raster_name = format!("{media_prefix}{raster_idx}.{}", img.raster_ext);
        let raster_rel = self.add_rel(REL_IMAGE, format!("media/{raster_name}"), false);
        self.media_exts.insert(img.raster_ext);
        self.media.push(MediaPart {
            zip_path: format!("word/media/{raster_name}"),
            bytes: img.raster_bytes,
        });

        let svg_ext_xml = if let Some(svg_bytes) = img.svg_bytes {
            let svg_idx = self.next_media_id;
            self.next_media_id += 1;
            let svg_name = format!("{media_prefix}{svg_idx}.svg");
            let svg_rel = self.add_rel(REL_IMAGE, format!("media/{svg_name}"), false);
            self.media_exts.insert("svg");
            self.media.push(MediaPart {
                zip_path: format!("word/media/{svg_name}"),
                bytes: svg_bytes,
            });
            format!(
                r#"<a:extLst><a:ext uri="{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}"><asvg:svgBlip r:embed="{svg_rel}"/></a:ext></a:extLst>"#
            )
        } else {
            String::new()
        };

        let draw_id = self.next_drawing_id;
        self.next_drawing_id += 1;
        let cx = img.width_emu.max(9_525);
        let cy = img.height_emu.max(9_525);
        let alt_esc = escape_xml(&img.alt);

        format!(
            r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="{draw_id}" name="Image {draw_id}" descr="{alt_esc}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{draw_id}" name="Image {draw_id}" descr="{alt_esc}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{raster_rel}">{svg_ext_xml}</a:blip><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#
        )
    }

    /// Serializes the complete OOXML `.docx` ZIP archive to bytes.
    pub fn into_zip_bytes(mut self) -> Result<Vec<u8>, String> {
        let use_template_hf = !self.template.headers_footers.is_empty();
        // (is_header, kind, rid, zip_path, xml)
        let mut hf_entries: Vec<(bool, HeaderFooterKind, String, String, String)> = Vec::new();
        let mut hf_rids_by_target: BTreeMap<(bool, String), String> = BTreeMap::new();

        if use_template_hf {
            let template_hfs = self.template.headers_footers.clone();
            for hf in template_hfs {
                let rel_type = if hf.is_header { REL_HEADER } else { REL_FOOTER };
                let rid = if let Some(existing) =
                    hf_rids_by_target.get(&(hf.is_header, hf.target.clone()))
                {
                    existing.clone()
                } else {
                    let id = self.add_rel(rel_type, hf.target.clone(), false);
                    hf_rids_by_target.insert((hf.is_header, hf.target.clone()), id.clone());
                    id
                };
                let zip_path = format!("word/{}", hf.target.trim_start_matches('/'));
                hf_entries.push((hf.is_header, hf.kind, rid, zip_path, hf.xml));
            }
        } else {
            if let Some(hdr_xml) = self.header_xml.clone() {
                let rid = self.add_rel(REL_HEADER, "header1.xml", false);
                hf_entries.push((
                    true,
                    HeaderFooterKind::Default,
                    rid,
                    "word/header1.xml".to_string(),
                    hdr_xml,
                ));
            }
            if let Some(ftr_xml) = self.footer_xml.clone() {
                let rid = self.add_rel(REL_FOOTER, "footer1.xml", false);
                hf_entries.push((
                    false,
                    HeaderFooterKind::Default,
                    rid,
                    "word/footer1.xml".to_string(),
                    ftr_xml,
                ));
            }
        }

        let has_footnotes = !self.footnotes.is_empty();
        if has_footnotes {
            self.add_rel(REL_FOOTNOTES, "footnotes.xml", false);
        }

        let content_types = self.build_content_types_xml(&hf_entries, has_footnotes);
        let root_rels = build_root_rels_xml();
        let core_xml = self.build_core_props_xml();
        let doc_rels = self.build_document_rels_xml();
        let settings_xml = if let Some(ref tpl_settings) = self.template.settings_xml {
            merge_settings_xml(
                tpl_settings,
                self.has_toc || self.template.is_custom_template,
                has_footnotes,
            )
        } else {
            build_settings_xml(self.has_toc)
        };
        let document_xml = self.build_document_xml(&hf_entries);
        let footnotes_xml = has_footnotes.then(|| self.build_footnotes_xml());

        let cursor = Cursor::new(Vec::with_capacity(32_768));
        let mut zip = ZipWriter::new(cursor);
        let deflate = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644);
        let stored = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o644);

        let mut written_paths: HashSet<String> = HashSet::new();
        let mut write_xml = |zip: &mut ZipWriter<Cursor<Vec<u8>>>,
                             path: &str,
                             content: &str|
         -> Result<(), String> {
            if !written_paths.insert(path.to_string()) {
                return Ok(());
            }
            zip.start_file(path, deflate)
                .map_err(|e| format!("zip start {path}: {e}"))?;
            zip.write_all(content.as_bytes())
                .map_err(|e| format!("zip write {path}: {e}"))?;
            Ok(())
        };

        write_xml(&mut zip, "[Content_Types].xml", &content_types)?;
        write_xml(&mut zip, "_rels/.rels", &root_rels)?;
        write_xml(&mut zip, "docProps/core.xml", &core_xml)?;
        write_xml(&mut zip, "word/document.xml", &document_xml)?;
        write_xml(&mut zip, "word/_rels/document.xml.rels", &doc_rels)?;
        write_xml(&mut zip, "word/styles.xml", &self.template.styles_xml)?;
        write_xml(&mut zip, "word/numbering.xml", &self.template.numbering_xml)?;
        write_xml(&mut zip, "word/settings.xml", &settings_xml)?;
        write_xml(&mut zip, "word/theme/theme1.xml", &self.template.theme_xml)?;

        for (_, _, _, zip_path, xml) in &hf_entries {
            write_xml(&mut zip, zip_path, xml)?;
        }
        if let Some(ref fns) = footnotes_xml {
            write_xml(&mut zip, "word/footnotes.xml", fns)?;
        }

        // Write verbatim extra parts from the template (header/footer `.rels`, logos, `fontTable.xml`, etc.).
        for part in &self.template.extra_parts {
            if !written_paths.insert(part.zip_path.clone()) {
                continue;
            }
            let opts = if part.zip_path.ends_with(".xml")
                || part.zip_path.ends_with(".rels")
                || part.zip_path.ends_with(".svg")
            {
                deflate
            } else {
                stored
            };
            zip.start_file(&part.zip_path, opts)
                .map_err(|e| format!("zip start {}: {e}", part.zip_path))?;
            zip.write_all(&part.bytes)
                .map_err(|e| format!("zip write {}: {e}", part.zip_path))?;
        }

        for media in &self.media {
            if !written_paths.insert(media.zip_path.clone()) {
                continue;
            }
            // PNG/JPEG/GIF are already compressed; store them directly for speed, deflate SVG.
            let opts = if media.zip_path.ends_with(".svg") {
                deflate
            } else {
                stored
            };
            zip.start_file(&media.zip_path, opts)
                .map_err(|e| format!("zip start {}: {e}", media.zip_path))?;
            zip.write_all(&media.bytes)
                .map_err(|e| format!("zip write {}: {e}", media.zip_path))?;
        }

        let cursor = zip
            .finish()
            .map_err(|e| format!("zip finalize failed: {e}"))?;
        Ok(cursor.into_inner())
    }

    fn build_content_types_xml(
        &self,
        hf_entries: &[(bool, HeaderFooterKind, String, String, String)],
        has_footnotes: bool,
    ) -> String {
        let mut defaults: BTreeMap<String, String> = BTreeMap::new();
        defaults.insert(
            "rels".to_string(),
            "application/vnd.openxmlformats-package.relationships+xml".to_string(),
        );
        defaults.insert("xml".to_string(), "application/xml".to_string());
        for (ext, ct) in &self.template.extra_content_type_defaults {
            defaults
                .entry(ext.to_ascii_lowercase())
                .or_insert_with(|| ct.clone());
        }
        for ext in &self.media_exts {
            let ct = match *ext {
                "png" => "image/png",
                "jpeg" | "jpg" => "image/jpeg",
                "gif" => "image/gif",
                "svg" => "image/svg+xml",
                _ => "application/octet-stream",
            };
            defaults
                .entry((*ext).to_string())
                .or_insert_with(|| ct.to_string());
        }

        let mut overrides: BTreeMap<String, String> = BTreeMap::new();
        overrides.insert(
            "/word/document.xml".to_string(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
                .to_string(),
        );
        overrides.insert(
            "/word/styles.xml".to_string(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml".to_string(),
        );
        overrides.insert(
            "/word/numbering.xml".to_string(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"
                .to_string(),
        );
        overrides.insert(
            "/word/settings.xml".to_string(),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"
                .to_string(),
        );
        overrides.insert(
            "/word/theme/theme1.xml".to_string(),
            "application/vnd.openxmlformats-officedocument.theme+xml".to_string(),
        );
        overrides.insert(
            "/docProps/core.xml".to_string(),
            "application/vnd.openxmlformats-package.core-properties+xml".to_string(),
        );
        for (is_header, _, _, zip_path, _) in hf_entries {
            let part_name = format!("/{}", zip_path.trim_start_matches('/'));
            let ct = if *is_header {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"
            } else {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"
            };
            overrides.insert(part_name, ct.to_string());
        }
        if has_footnotes {
            overrides.insert(
                "/word/footnotes.xml".to_string(),
                "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"
                    .to_string(),
            );
        }
        for part in &self.template.extra_parts {
            if let Some(ref ct) = part.content_type_override {
                let part_name = format!("/{}", part.zip_path.trim_start_matches('/'));
                overrides.entry(part_name).or_insert_with(|| ct.clone());
            }
        }

        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
"#,
        );
        for (ext, ct) in &defaults {
            xml.push_str(&format!(
                "  <Default Extension=\"{}\" ContentType=\"{}\"/>\n",
                escape_xml(ext),
                escape_xml(ct)
            ));
        }
        for (part, ct) in &overrides {
            xml.push_str(&format!(
                "  <Override PartName=\"{}\" ContentType=\"{}\"/>\n",
                escape_xml(part),
                escape_xml(ct)
            ));
        }
        xml.push_str("</Types>\n");
        xml
    }

    fn build_core_props_xml(&self) -> String {
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
                   xmlns:dc="http://purl.org/dc/elements/1.1/"
                   xmlns:dcterms="http://purl.org/dc/terms/"
                   xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
"#,
        );
        if let Some(ref title) = self.metadata.title {
            xml.push_str(&format!("  <dc:title>{}</dc:title>\n", escape_xml(title)));
        }
        if let Some(ref subject) = self.metadata.subject {
            xml.push_str(&format!(
                "  <dc:subject>{}</dc:subject>\n",
                escape_xml(subject)
            ));
        }
        if let Some(ref creator) = self.metadata.creator {
            xml.push_str(&format!(
                "  <dc:creator>{}</dc:creator>\n",
                escape_xml(creator)
            ));
        }
        if let Some(ref desc) = self.metadata.description {
            xml.push_str(&format!(
                "  <dc:description>{}</dc:description>\n",
                escape_xml(desc)
            ));
        }
        xml.push_str("</cp:coreProperties>\n");
        xml
    }

    fn build_document_rels_xml(&self) -> String {
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
"#,
        );
        for rel in &self.relationships {
            let mode = if rel.external {
                " TargetMode=\"External\""
            } else {
                ""
            };
            xml.push_str(&format!(
                "  <Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>\n",
                rel.id,
                rel.rel_type,
                escape_xml(&rel.target)
            ));
        }
        xml.push_str("</Relationships>\n");
        xml
    }

    fn build_document_xml(
        &self,
        hf_entries: &[(bool, HeaderFooterKind, String, String, String)],
    ) -> String {
        let PageLayout {
            width_twips,
            height_twips,
            margin_top_twips,
            margin_bottom_twips,
            margin_left_twips,
            margin_right_twips,
            header_twips,
            footer_twips,
        } = self.template.page_layout;

        let mut sect_pr = String::from("<w:sectPr>");
        for (is_header, kind, rid, _, _) in hf_entries {
            let tag = if *is_header {
                "w:headerReference"
            } else {
                "w:footerReference"
            };
            sect_pr.push_str(&format!(
                "<{tag} w:type=\"{}\" r:id=\"{rid}\"/>",
                kind.as_ooxml_type()
            ));
        }
        let orient_attr = self
            .template
            .page_orient
            .as_deref()
            .map(|o| format!(" w:orient=\"{}\"", escape_xml(o)))
            .unwrap_or_default();
        sect_pr.push_str(&format!(
            "<w:pgSz w:w=\"{width_twips}\" w:h=\"{height_twips}\"{orient_attr}/><w:pgMar w:top=\"{margin_top_twips}\" w:right=\"{margin_right_twips}\" w:bottom=\"{margin_bottom_twips}\" w:left=\"{margin_left_twips}\" w:header=\"{header_twips}\" w:footer=\"{footer_twips}\" w:gutter=\"0\"/>"
        ));
        if !self.template.extra_sect_pr_xml.is_empty() {
            sect_pr.push_str(&self.template.extra_sect_pr_xml);
        }
        if self.different_first_page || self.template.template_different_first_page {
            sect_pr.push_str("<w:titlePg/>");
        }
        if !self.template.extra_sect_pr_tail_xml.is_empty() {
            sect_pr.push_str(&self.template.extra_sect_pr_tail_xml);
        }
        sect_pr.push_str("</w:sectPr>");

        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"
            xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"
            xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main">
  <w:body>
{body}
    {sect_pr}
  </w:body>
</w:document>
"#,
            body = self.body_xml
        )
    }

    fn build_footnotes_xml(&self) -> String {
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
             xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
             xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
  <w:footnote w:type="separator" w:id="-1">
    <w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:separator/></w:r></w:p>
  </w:footnote>
  <w:footnote w:type="continuationSeparator" w:id="0">
    <w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p>
  </w:footnote>
"#,
        );
        for f in &self.footnotes {
            xml.push_str(&format!(
                "  <w:footnote w:id=\"{}\">{}</w:footnote>\n",
                f.id, f.body_xml
            ));
        }
        xml.push_str("</w:footnotes>\n");
        xml
    }
}

fn build_root_rels_xml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>
"#
    .to_string()
}

fn build_settings_xml(has_toc: bool) -> String {
    let update_fields = if has_toc {
        "  <w:updateFields w:val=\"true\"/>\n"
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
  <w:zoom w:percent="100"/>
{update_fields}  <m:mathPr>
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
</w:settings>
"#
    )
}

/// Builds `word/header1.xml` with optional left and right text separated by a right-aligned tab stop.
pub fn build_header_xml(
    style_id: &str,
    left: &str,
    right: &str,
    content_width_twips: u32,
) -> String {
    let mut runs = String::new();
    if !left.is_empty() {
        runs.push_str(&format!(
            "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
            escape_xml(left)
        ));
    }
    if !right.is_empty() {
        runs.push_str(&format!(
            "<w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
            escape_xml(right)
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p>
    <w:pPr>
      <w:pStyle w:val="{style_id}"/>
      <w:tabs><w:tab w:val="right" w:pos="{content_width_twips}"/></w:tabs>
    </w:pPr>
    {runs}
  </w:p>
</w:hdr>
"#
    )
}

/// Builds `word/footer1.xml` with optional left footer text and native Word `PAGE` / `NUMPAGES` fields.
pub fn build_footer_xml(
    style_id: &str,
    left: &str,
    page_numbers: bool,
    page_number_format: Option<&str>,
    content_width_twips: u32,
) -> String {
    let mut runs = String::new();
    let has_left = !left.is_empty();
    if has_left {
        runs.push_str(&format!(
            "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
            escape_xml(left)
        ));
    }
    if page_numbers {
        let jc_center = !has_left;
        if !jc_center {
            runs.push_str("<w:r><w:tab/></w:r>");
        }
        let fmt = page_number_format.unwrap_or("1 / 1");
        if fmt.contains('/') || fmt.to_ascii_lowercase().contains("of") {
            let sep = if fmt.to_ascii_lowercase().contains("of") {
                " of "
            } else {
                " / "
            };
            if fmt.to_ascii_lowercase().starts_with("page") {
                runs.push_str("<w:r><w:t xml:space=\"preserve\">Page </w:t></w:r>");
            }
            runs.push_str(FIELD_PAGE);
            runs.push_str(&format!(
                "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                escape_xml(sep)
            ));
            runs.push_str(FIELD_NUMPAGES);
        } else {
            runs.push_str(FIELD_PAGE);
        }
        let jc_xml = if jc_center {
            "<w:jc w:val=\"center\"/>"
        } else {
            ""
        };
        return format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p>
    <w:pPr>
      <w:pStyle w:val="{style_id}"/>
      <w:tabs><w:tab w:val="right" w:pos="{content_width_twips}"/></w:tabs>
      {jc_xml}
    </w:pPr>
    {runs}
  </w:p>
</w:ftr>
"#
        );
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:p>
    <w:pPr>
      <w:pStyle w:val="{style_id}"/>
      <w:tabs><w:tab w:val="right" w:pos="{content_width_twips}"/></w:tabs>
    </w:pPr>
    {runs}
  </w:p>
</w:ftr>
"#
    )
}

const FIELD_PAGE: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

const FIELD_NUMPAGES: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> NUMPAGES </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
