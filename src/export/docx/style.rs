//! Semantic Word style mapping, page geometry, and template-ready OOXML style package.
//!
//! All Markdown-to-DOCX emission references semantic style IDs from [`DocxStyleMap`]
//! rather than baking visual styling inline onto headings, paragraphs, quotes, code blocks,
//! or tables. Today [`DocxTemplate::default_mark`] generates a clean MarkText-inspired
//! `styles.xml`, `numbering.xml`, and `theme1.xml`; future corporate template support can
//! load those parts directly from a `.docx`/`.dotx` reference file without changing the
//! document emitter.

/// 1 typographic point = 20 twips (`1/1440` inch).
pub const TWIPS_PER_PT: f32 = 20.0;
/// 1 twip = 635 EMU (`1/914400` inch).
pub const EMU_PER_TWIP: i64 = 635;
/// 1 CSS pixel (96 DPI) = 9525 EMU.
pub const EMU_PER_CSS_PX: f64 = 9525.0;

/// Page dimensions and margins in OOXML twips (`1/20` pt).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLayout {
    pub width_twips: u32,
    pub height_twips: u32,
    pub margin_top_twips: u32,
    pub margin_bottom_twips: u32,
    pub margin_left_twips: u32,
    pub margin_right_twips: u32,
    pub header_twips: u32,
    pub footer_twips: u32,
}

impl Default for PageLayout {
    fn default() -> Self {
        Self::from_paper_and_margin("a4", Some("2.2cm"))
    }
}

impl PageLayout {
    /// Parses Mark's paper size names (`a4`, `us-letter`, `us-legal`, `a5`, `a3`, `b5`)
    /// and margin strings (`2.2cm`, `25mm`, `1in`, `72pt`) into OOXML twips.
    pub fn from_paper_and_margin(paper: &str, margin: Option<&str>) -> Self {
        // Paper sizes in twips (1440 twips = 1 inch, 566.93 twips = 1 cm).
        let (width_twips, height_twips) = match paper.trim().to_ascii_lowercase().as_str() {
            "us-letter" | "letter" => (12_240, 15_840), // 8.5 x 11 in
            "us-legal" | "legal" => (12_240, 20_160),   // 8.5 x 14 in
            "a5" => (8_391, 11_906),                    // 148 x 210 mm
            "a3" => (16_838, 23_811),                   // 297 x 420 mm
            "b5" => (9_979, 14_175),                    // 176 x 250 mm
            _ => (11_906, 16_838),                      // A4: 210 x 297 mm
        };
        let m = margin.and_then(parse_length_to_twips).unwrap_or(1_247); // ~2.2 cm
        Self {
            width_twips,
            height_twips,
            margin_top_twips: m,
            margin_bottom_twips: m,
            margin_left_twips: m,
            margin_right_twips: m,
            header_twips: (m / 2).clamp(360, 720),
            footer_twips: (m / 2).clamp(360, 720),
        }
    }

    /// Usable text width between left and right margins, in twips.
    pub fn content_width_twips(&self) -> u32 {
        self.width_twips
            .saturating_sub(self.margin_left_twips + self.margin_right_twips)
            .max(2_880)
    }

    /// Usable text height between top and bottom margins, in twips.
    pub fn content_height_twips(&self) -> u32 {
        self.height_twips
            .saturating_sub(self.margin_top_twips + self.margin_bottom_twips)
            .max(2_880)
    }

    pub fn content_width_emu(&self) -> i64 {
        self.content_width_twips() as i64 * EMU_PER_TWIP
    }

    pub fn content_height_emu(&self) -> i64 {
        self.content_height_twips() as i64 * EMU_PER_TWIP
    }
}

/// Parses a CSS/Typst length (`2.2cm`, `25mm`, `1in`, `72pt`) into twips.
pub fn parse_length_to_twips(raw: &str) -> Option<u32> {
    let s = raw.trim().to_ascii_lowercase();
    let (num_str, twips_per_unit) = if let Some(n) = s.strip_suffix("cm") {
        (n, 566.9291_f32)
    } else if let Some(n) = s.strip_suffix("mm") {
        (n, 56.69291_f32)
    } else if let Some(n) = s.strip_suffix("in") {
        (n, 1440.0_f32)
    } else {
        let n = s.strip_suffix("pt")?;
        (n, 20.0_f32)
    };
    let val: f32 = num_str.trim().parse().ok()?;
    if !val.is_finite() || val <= 0.0 {
        return None;
    }
    Some((val * twips_per_unit).round().clamp(144.0, 5_760.0) as u32)
}

/// Maps semantic Markdown elements to Word OOXML style and numbering identifiers.
///
/// Custom corporate templates can override any style ID to bind Markdown elements onto
/// an organization's existing Word stylesheet.
#[derive(Debug, Clone)]
pub struct DocxStyleMap {
    pub normal: String,
    pub title: String,
    pub subtitle: String,
    pub meta_line: String,
    pub headings: [String; 6],
    pub quote: String,
    pub code_block: String,
    pub inline_code: String,
    pub hyperlink: String,
    pub table: String,
    pub table_cell: String,
    pub footnote_text: String,
    pub footnote_reference: String,
    pub toc_heading: String,
    pub header: String,
    pub footer: String,
    pub bullet_num_id: u32,
    pub ordered_num_id: u32,
}

impl Default for DocxStyleMap {
    fn default() -> Self {
        Self {
            normal: "Normal".to_string(),
            title: "Title".to_string(),
            subtitle: "Subtitle".to_string(),
            meta_line: "MarkMeta".to_string(),
            headings: [
                "Heading1".to_string(),
                "Heading2".to_string(),
                "Heading3".to_string(),
                "Heading4".to_string(),
                "Heading5".to_string(),
                "Heading6".to_string(),
            ],
            quote: "Quote".to_string(),
            code_block: "CodeBlock".to_string(),
            inline_code: "InlineCode".to_string(),
            hyperlink: "Hyperlink".to_string(),
            table: "MarkTable".to_string(),
            table_cell: "TableCell".to_string(),
            footnote_text: "FootnoteText".to_string(),
            footnote_reference: "FootnoteReference".to_string(),
            toc_heading: "TOCHeading".to_string(),
            header: "Header".to_string(),
            footer: "Footer".to_string(),
            bullet_num_id: 1,
            ordered_num_id: 2,
        }
    }
}

/// Header or footer placement type inside `<w:sectPr>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderFooterKind {
    Default,
    First,
    Even,
}

impl HeaderFooterKind {
    pub fn as_ooxml_type(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::First => "first",
            Self::Even => "even",
        }
    }
}

/// A verbatim header or footer XML part carried over from a `.docx`/`.dotx` template.
#[derive(Debug, Clone)]
pub struct TemplateHeaderFooter {
    /// `true` for a header (`<w:headerReference>`), `false` for a footer (`<w:footerReference>`).
    pub is_header: bool,
    pub kind: HeaderFooterKind,
    /// Target path relative to `word/`, e.g. `"header1.xml"` or `"footer1.xml"`.
    pub target: String,
    pub xml: String,
}

/// Additional verbatim part copied from a template (header/footer `.rels`, embedded logos,
/// `word/fontTable.xml`, embedded fonts, theme `.rels`, etc.).
#[derive(Debug, Clone)]
pub struct ExtraPackagePart {
    /// Full archive path inside the `.docx` ZIP, e.g. `"word/media/image1.png"`.
    pub zip_path: String,
    pub bytes: Vec<u8>,
    /// Optional explicit `<Override PartName="/..." ContentType="..."/>` for `[Content_Types].xml`.
    pub content_type_override: Option<String>,
}

/// Additional relationship to register in `word/_rels/document.xml.rels` (e.g. `fontTable.xml`).
#[derive(Debug, Clone)]
pub struct ExtraDocumentRel {
    pub rel_type: String,
    pub target: String,
    pub external: bool,
}

/// Complete style package embedded into a generated `.docx` archive.
#[derive(Debug, Clone)]
pub struct DocxTemplate {
    pub style_map: DocxStyleMap,
    pub page_layout: PageLayout,
    pub styles_xml: String,
    pub numbering_xml: String,
    pub theme_xml: String,
    /// Optional template `word/settings.xml`. When `None`, Mark generates its default settings.
    pub settings_xml: Option<String>,
    /// Extra `<w:sectPr>` inner XML fragments preserved from the template before `<w:titlePg/>`
    /// (`paperSrc`, `pgBorders`, `lnNumType`, `pgNumType`, `cols`, `formProt`, `vAlign`, `noEndnote`).
    pub extra_sect_pr_xml: String,
    /// Extra `<w:sectPr>` inner XML fragments preserved after `<w:titlePg/>`
    /// (`textDirection`, `bidi`, `rtlGutter`, `docGrid`).
    pub extra_sect_pr_tail_xml: String,
    /// Whether the template's `<w:sectPr>` enabled `<w:titlePg/>` (separate first-page header/footer).
    pub template_different_first_page: bool,
    /// Optional page orientation attribute (`Some("landscape")` for landscape pages).
    pub page_orient: Option<String>,
    /// Verbatim header and footer parts preserved from the template.
    pub headers_footers: Vec<TemplateHeaderFooter>,
    /// Additional verbatim ZIP parts needed by template headers/footers, fonts, or themes.
    pub extra_parts: Vec<ExtraPackagePart>,
    /// Additional document-level relationships (e.g. `fontTable.xml`) copied from the template.
    pub extra_doc_rels: Vec<ExtraDocumentRel>,
    /// Additional `<Default Extension="..." ContentType="..."/>` entries needed by `extra_parts`.
    pub extra_content_type_defaults: Vec<(String, String)>,
    /// `true` when loaded from an external `.docx`/`.dotx` file via [`DocxTemplate::from_file`].
    pub is_custom_template: bool,
    /// `true` when the template supplies its own styled table definition (suppresses Mark's
    /// hardcoded header-row fill shading so the template's table style controls header colors).
    pub custom_table_style: bool,
    /// `true` when any matched heading style in the template already carries `<w:numPr>`
    /// automatic outline numbering (prevents duplicate literal `"1.1 "` prefixes).
    pub headings_have_numbering: bool,
    /// Base body font size in points detected from the template's `styles.xml`.
    pub detected_font_size_pt: Option<f32>,
}

impl DocxTemplate {
    /// Builds Mark's default, restrained, print-ready Word stylesheet (Open Sans body,
    /// JetBrains Mono code, Cambria Math equations, clean slate rules & table grid).
    pub fn default_mark(font_size_pt: f32, justify: bool, page_layout: PageLayout) -> Self {
        let style_map = DocxStyleMap::default();
        let styles_xml = build_default_styles_xml(font_size_pt, justify);
        let numbering_xml = build_default_numbering_xml();
        let theme_xml = build_default_theme_xml();
        Self {
            style_map,
            page_layout,
            styles_xml,
            numbering_xml,
            theme_xml,
            settings_xml: None,
            extra_sect_pr_xml: String::new(),
            extra_sect_pr_tail_xml: String::new(),
            template_different_first_page: false,
            page_orient: None,
            headers_footers: Vec::new(),
            extra_parts: Vec::new(),
            extra_doc_rels: Vec::new(),
            extra_content_type_defaults: Vec::new(),
            is_custom_template: false,
            custom_table_style: false,
            headings_have_numbering: false,
            detected_font_size_pt: None,
        }
    }
}

fn build_default_styles_xml(font_size_pt: f32, justify: bool) -> String {
    let base_pt = font_size_pt.clamp(8.0, 18.0);
    let sz_half_pt = |pt: f32| (pt * 2.0).round() as u32;

    let body_sz = sz_half_pt(base_pt);
    let title_sz = sz_half_pt(base_pt * 2.15);
    let subtitle_sz = sz_half_pt(base_pt * 1.2);
    let h1_sz = sz_half_pt(base_pt * 1.85);
    let h2_sz = sz_half_pt(base_pt * 1.42);
    let h3_sz = sz_half_pt(base_pt * 1.18);
    let h4_sz = sz_half_pt(base_pt * 1.06);
    let h5_sz = sz_half_pt(base_pt * 1.0);
    let h6_sz = sz_half_pt(base_pt * 0.94);
    let code_sz = sz_half_pt((base_pt * 0.88).max(8.0));
    let small_sz = sz_half_pt((base_pt * 0.86).max(8.0));
    let meta_sz = sz_half_pt((base_pt * 0.92).max(8.5));
    let body_jc = if justify { "both" } else { "left" };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="Open Sans" w:hAnsi="Open Sans" w:cs="Open Sans"/>
        <w:color w:val="1F2937"/>
        <w:sz w:val="{body_sz}"/>
        <w:szCs w:val="{body_sz}"/>
        <w:lang w:val="en-US"/>
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr>
        <w:spacing w:after="140" w:line="276" w:lineRule="auto"/>
      </w:pPr>
    </w:pPrDefault>
  </w:docDefaults>

  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:spacing w:before="0" w:after="140" w:line="276" w:lineRule="auto"/>
      <w:jc w:val="{body_jc}"/>
    </w:pPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Title">
    <w:name w:val="Title"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:spacing w:before="0" w:after="100" w:line="252" w:lineRule="auto"/>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:color w:val="111827"/>
      <w:sz w:val="{title_sz}"/>
      <w:szCs w:val="{title_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Subtitle">
    <w:name w:val="Subtitle"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:spacing w:before="0" w:after="160" w:line="264" w:lineRule="auto"/>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:color w:val="4B5563"/>
      <w:sz w:val="{subtitle_sz}"/>
      <w:szCs w:val="{subtitle_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="MarkMeta">
    <w:name w:val="Document Metadata"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr>
      <w:spacing w:before="0" w:after="200"/>
      <w:pBdr>
        <w:bottom w:val="single" w:sz="6" w:space="8" w:color="E5E7EB"/>
      </w:pBdr>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:color w:val="6B7280"/>
      <w:sz w:val="{meta_sz}"/>
      <w:szCs w:val="{meta_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="320" w:after="140" w:line="252" w:lineRule="auto"/>
      <w:pBdr>
        <w:bottom w:val="single" w:sz="6" w:space="4" w:color="E5E7EB"/>
      </w:pBdr>
      <w:jc w:val="left"/>
      <w:outlineLvl w:val="0"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:color w:val="111827"/>
      <w:sz w:val="{h1_sz}"/>
      <w:szCs w:val="{h1_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="280" w:after="120" w:line="252" w:lineRule="auto"/>
      <w:pBdr>
        <w:bottom w:val="single" w:sz="4" w:space="3" w:color="F1F5F9"/>
      </w:pBdr>
      <w:jc w:val="left"/>
      <w:outlineLvl w:val="1"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:color w:val="111827"/>
      <w:sz w:val="{h2_sz}"/>
      <w:szCs w:val="{h2_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Heading3">
    <w:name w:val="heading 3"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="220" w:after="100" w:line="260" w:lineRule="auto"/>
      <w:jc w:val="left"/>
      <w:outlineLvl w:val="2"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:color w:val="1F2937"/>
      <w:sz w:val="{h3_sz}"/>
      <w:szCs w:val="{h3_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Heading4">
    <w:name w:val="heading 4"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="180" w:after="80"/>
      <w:jc w:val="left"/>
      <w:outlineLvl w:val="3"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:color w:val="374151"/>
      <w:sz w:val="{h4_sz}"/>
      <w:szCs w:val="{h4_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Heading5">
    <w:name w:val="heading 5"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="160" w:after="60"/>
      <w:jc w:val="left"/>
      <w:outlineLvl w:val="4"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:color w:val="4B5563"/>
      <w:sz w:val="{h5_sz}"/>
      <w:szCs w:val="{h5_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Heading6">
    <w:name w:val="heading 6"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="140" w:after="60"/>
      <w:jc w:val="left"/>
      <w:outlineLvl w:val="5"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:i/>
      <w:color w:val="6B7280"/>
      <w:sz w:val="{h6_sz}"/>
      <w:szCs w:val="{h6_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="TOCHeading">
    <w:name w:val="TOC Heading"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:pPr>
      <w:keepNext/>
      <w:spacing w:before="120" w:after="120"/>
      <w:pBdr>
        <w:bottom w:val="single" w:sz="4" w:space="4" w:color="E5E7EB"/>
      </w:pBdr>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:b/>
      <w:color w:val="111827"/>
      <w:sz w:val="{h2_sz}"/>
      <w:szCs w:val="{h2_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Quote">
    <w:name w:val="Quote"/>
    <w:basedOn w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:pBdr>
        <w:left w:val="single" w:sz="18" w:space="10" w:color="93C5FD"/>
      </w:pBdr>
      <w:shd w:val="clear" w:color="auto" w:fill="F8FAFC"/>
      <w:spacing w:before="80" w:after="100" w:line="270" w:lineRule="auto"/>
      <w:ind w:left="360" w:right="180"/>
    </w:pPr>
    <w:rPr>
      <w:color w:val="4B5563"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="CodeBlock">
    <w:name w:val="Code Block"/>
    <w:basedOn w:val="Normal"/>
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

  <w:style w:type="character" w:styleId="InlineCode">
    <w:name w:val="Inline Code"/>
    <w:rPr>
      <w:rFonts w:ascii="JetBrains Mono" w:hAnsi="JetBrains Mono" w:cs="JetBrains Mono"/>
      <w:color w:val="1E293B"/>
      <w:sz w:val="{code_sz}"/>
      <w:szCs w:val="{code_sz}"/>
      <w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/>
    </w:rPr>
  </w:style>

  <w:style w:type="character" w:styleId="Hyperlink">
    <w:name w:val="Hyperlink"/>
    <w:rPr>
      <w:color w:val="2563EB"/>
      <w:u w:val="single"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="TableCell">
    <w:name w:val="Table Cell"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr>
      <w:spacing w:before="40" w:after="40" w:line="252" w:lineRule="auto"/>
      <w:jc w:val="left"/>
    </w:pPr>
  </w:style>

  <w:style w:type="table" w:styleId="MarkTable">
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

  <w:style w:type="paragraph" w:styleId="FootnoteText">
    <w:name w:val="footnote text"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr>
      <w:spacing w:before="0" w:after="60" w:line="240" w:lineRule="auto"/>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:color w:val="4B5563"/>
      <w:sz w:val="{small_sz}"/>
      <w:szCs w:val="{small_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="character" w:styleId="FootnoteReference">
    <w:name w:val="footnote reference"/>
    <w:rPr>
      <w:vertAlign w:val="superscript"/>
      <w:color w:val="2563EB"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Header">
    <w:name w:val="header"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr>
      <w:spacing w:before="0" w:after="0"/>
      <w:pBdr>
        <w:bottom w:val="single" w:sz="4" w:space="4" w:color="E5E7EB"/>
      </w:pBdr>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:color w:val="6B7280"/>
      <w:sz w:val="{small_sz}"/>
      <w:szCs w:val="{small_sz}"/>
    </w:rPr>
  </w:style>

  <w:style w:type="paragraph" w:styleId="Footer">
    <w:name w:val="footer"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr>
      <w:spacing w:before="0" w:after="0"/>
      <w:pBdr>
        <w:top w:val="single" w:sz="4" w:space="4" w:color="E5E7EB"/>
      </w:pBdr>
      <w:jc w:val="left"/>
    </w:pPr>
    <w:rPr>
      <w:color w:val="6B7280"/>
      <w:sz w:val="{small_sz}"/>
      <w:szCs w:val="{small_sz}"/>
    </w:rPr>
  </w:style>
</w:styles>
"#
    )
}

pub(crate) fn build_mark_numbering_fragments(
    bullet_abs_id: u32,
    ordered_abs_id: u32,
    bullet_num_id: u32,
    ordered_num_id: u32,
) -> (String, String) {
    let mut abs_xml = format!(
        r#"  <w:abstractNum w:abstractNumId="{bullet_abs_id}">
    <w:multiLevelType w:val="hybridMultilevel"/>
"#
    );
    let bullets = ["•", "◦", "▪", "•", "◦", "▪", "•", "◦", "▪"];
    for (lvl, ch) in bullets.iter().enumerate() {
        let left = 540 + (lvl as u32) * 360;
        abs_xml.push_str(&format!(
            r#"    <w:lvl w:ilvl="{lvl}">
      <w:start w:val="1"/>
      <w:numFmt w:val="bullet"/>
      <w:lvlText w:val="{ch}"/>
      <w:lvlJc w:val="left"/>
      <w:pPr>
        <w:ind w:left="{left}" w:hanging="280"/>
      </w:pPr>
    </w:lvl>
"#
        ));
    }
    abs_xml.push_str(&format!(
        r#"  </w:abstractNum>
  <w:abstractNum w:abstractNumId="{ordered_abs_id}">
    <w:multiLevelType w:val="hybridMultilevel"/>
"#
    ));
    let fmts = [
        ("decimal", "%1."),
        ("lowerLetter", "%2."),
        ("lowerRoman", "%3."),
        ("decimal", "%4."),
        ("lowerLetter", "%5."),
        ("lowerRoman", "%6."),
        ("decimal", "%7."),
        ("lowerLetter", "%8."),
        ("lowerRoman", "%9."),
    ];
    for (lvl, (fmt, text)) in fmts.iter().enumerate() {
        let left = 540 + (lvl as u32) * 360;
        abs_xml.push_str(&format!(
            r#"    <w:lvl w:ilvl="{lvl}">
      <w:start w:val="1"/>
      <w:numFmt w:val="{fmt}"/>
      <w:lvlText w:val="{text}"/>
      <w:lvlJc w:val="left"/>
      <w:pPr>
        <w:ind w:left="{left}" w:hanging="300"/>
      </w:pPr>
    </w:lvl>
"#
        ));
    }
    abs_xml.push_str("  </w:abstractNum>\n");

    let num_xml = format!(
        r#"  <w:num w:numId="{bullet_num_id}">
    <w:abstractNumId w:val="{bullet_abs_id}"/>
  </w:num>
  <w:num w:numId="{ordered_num_id}">
    <w:abstractNumId w:val="{ordered_abs_id}"/>
  </w:num>
"#
    );

    (abs_xml, num_xml)
}

pub(crate) fn build_default_numbering_xml() -> String {
    let (abs_xml, num_xml) = build_mark_numbering_fragments(0, 1, 1, 2);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
{abs_xml}{num_xml}</w:numbering>
"#
    )
}

pub(crate) fn build_default_theme_xml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Mark">
  <a:themeElements>
    <a:clrScheme name="Mark">
      <a:dk1><a:srgbClr val="111827"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="334155"/></a:dk2>
      <a:lt2><a:srgbClr val="F8FAFC"/></a:lt2>
      <a:accent1><a:srgbClr val="2563EB"/></a:accent1>
      <a:accent2><a:srgbClr val="0F766E"/></a:accent2>
      <a:accent3><a:srgbClr val="D97706"/></a:accent3>
      <a:accent4><a:srgbClr val="7C3AED"/></a:accent4>
      <a:accent5><a:srgbClr val="DB2777"/></a:accent5>
      <a:accent6><a:srgbClr val="0284C7"/></a:accent6>
      <a:hlink><a:srgbClr val="2563EB"/></a:hlink>
      <a:folHlink><a:srgbClr val="6D28D9"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="Mark">
      <a:majorFont>
        <a:latin typeface="Open Sans"/>
        <a:ea typeface=""/>
        <a:cs typeface=""/>
      </a:majorFont>
      <a:minorFont>
        <a:latin typeface="Open Sans"/>
        <a:ea typeface=""/>
        <a:cs typeface=""/>
      </a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="Mark">
      <a:fillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:fillStyleLst>
      <a:lnStyleLst>
        <a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="28575"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
      </a:lnStyleLst>
      <a:effectStyleLst>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
      </a:effectStyleLst>
      <a:bgFillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>
"#
    .to_string()
}
