//! Pure-Rust Markdown + LaTeX + Mermaid → Microsoft Word (`.docx`) exporter.
//!
//! Generates standards-compliant Office Open XML (OOXML) archives with zero external
//! tools. Equations can be emitted either as native editable Office Math (`<m:oMath>` /
//! `<m:oMathPara>`, with automatic high-DPI PNG fallback for unsupported macros) or as
//! crisp 300-DPI PNG images rendered through Mark's `MiTeX + Typst` engine. Mermaid
//! diagrams and local `.svg` images are dual-embedded with both a 3x HiDPI PNG fallback
//! and a vector SVG (`asvg:svgBlip`) for crisp rendering in modern Word and LibreOffice.

pub mod media;
pub mod omml;
pub mod ooxml;
pub mod style;
pub mod template;

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::export::docx::media::{
    prepare_local_image_media, prepare_math_image_media, prepare_mermaid_media,
};
use crate::export::docx::omml::{escape_xml, latex_to_omml};
use crate::export::docx::ooxml::{
    CoreMetadata, DocxPackage, build_footer_xml, build_header_xml,
};
use crate::export::docx::style::{DocxTemplate, PageLayout};
use crate::markdown::highlight::SyntaxHighlighter;
use crate::markdown::links::gfm_slug;
use crate::markdown::{FrontMatter, parse_front_matter};

/// Controls how LaTeX equations (`$...$` and `$$...$$`) are encoded in `.docx` output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DocxMathMode {
    /// Emit native editable Office Math (OMML `<m:oMath>` / `<m:oMathPara>`), falling
    /// back automatically to a high-DPI rendered image if an expression uses an
    /// unsupported macro.
    #[default]
    Omml,
    /// Render every equation as a high-DPI PNG image via Mark's `MiTeX + Typst` engine.
    Image,
}

#[derive(Debug, Clone)]
pub struct DocxExportOptions {
    /// Document title written into Word metadata (overridden by front-matter `title:`).
    pub title: Option<String>,
    /// Base directory used to resolve relative image paths (`![alt](img.png)`).
    pub base_dir: Option<PathBuf>,
    /// Paper size name (`"a4"`, `"us-letter"`, `"us-legal"`, `"a5"`, `"a3"`, `"b5"`).
    pub paper: String,
    /// Body font size in typographic points (default `10.5`).
    pub font_size_pt: f32,
    /// Automatically insert a Word Table of Contents even if the document has no `[TOC]` marker.
    pub include_toc: bool,
    /// Maximum heading level included in the Table of Contents (default `3`, i.e., H1–H3).
    pub toc_depth: u8,
    /// Insert a page break after the Table of Contents (default `false`).
    pub toc_page_break: bool,
    /// Math rendering mode (native Office Math OMML vs high-DPI rendered images).
    pub math_mode: DocxMathMode,
    /// Optional path to an external `.docx` or `.dotx` reference template.
    /// Takes precedence over `docx_template:` in YAML front-matter.
    pub template_path: Option<PathBuf>,
    /// Optional pre-loaded style/template package. Takes precedence over `template_path`
    /// and front-matter `docx_template:`. When all are `None`, uses [`DocxTemplate::default_mark`].
    pub template: Option<DocxTemplate>,
}

impl Default for DocxExportOptions {
    fn default() -> Self {
        Self {
            title: None,
            base_dir: None,
            paper: "a4".to_string(),
            font_size_pt: 10.5,
            include_toc: false,
            toc_depth: 3,
            toc_page_break: false,
            math_mode: DocxMathMode::Omml,
            template_path: None,
            template: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum DocxExportError {
    Template(String),
    Package(String),
    Io(String),
}

impl fmt::Display for DocxExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Template(msg) => write!(f, "DOCX template error: {msg}"),
            Self::Package(msg) => write!(f, "DOCX packaging error: {msg}"),
            Self::Io(msg) => write!(f, "File I/O error: {msg}"),
        }
    }
}

impl std::error::Error for DocxExportError {}

/// Exports a Markdown + LaTeX + Mermaid document directly into `.docx` bytes in pure Rust.
pub fn export_markdown_to_docx(
    markdown: &str,
    opts: &DocxExportOptions,
) -> Result<Vec<u8>, DocxExportError> {
    let fm = parse_front_matter(markdown);
    let body_md = fm
        .as_ref()
        .map(|f| &markdown[f.body_start_byte.min(markdown.len())..])
        .unwrap_or(markdown);

    let effective_paper = fm
        .as_ref()
        .and_then(|f| f.paper.as_deref())
        .unwrap_or(&opts.paper);
    let effective_margin = fm.as_ref().and_then(|f| f.margin.as_deref());
    let effective_font_pt = fm
        .as_ref()
        .and_then(|f| f.font_size_pt)
        .unwrap_or(opts.font_size_pt)
        .clamp(8.0, 18.0);
    let effective_justify = fm.as_ref().and_then(|f| f.justify).unwrap_or(true);
    let effective_number_sections = fm
        .as_ref()
        .and_then(|f| f.number_sections)
        .unwrap_or(false);
    let effective_toc = opts.include_toc || fm.as_ref().and_then(|f| f.toc).unwrap_or(false);
    let effective_toc_depth = fm
        .as_ref()
        .and_then(|f| f.toc_depth)
        .unwrap_or(opts.toc_depth)
        .clamp(1, 6);
    let effective_toc_break =
        opts.toc_page_break || fm.as_ref().and_then(|f| f.toc_page_break).unwrap_or(false);

    let page_layout = PageLayout::from_paper_and_margin(effective_paper, effective_margin);
    let template = if let Some(tpl) = opts.template.clone() {
        tpl
    } else if let Some(ref tpl_path) = opts.template_path {
        DocxTemplate::from_file(tpl_path).map_err(DocxExportError::Template)?
    } else if let Some(ref fm_tpl) = fm.as_ref().and_then(|f| f.docx_template.as_ref()) {
        let resolved = resolve_docx_template_path(fm_tpl, opts.base_dir.as_deref());
        DocxTemplate::from_file(&resolved).map_err(DocxExportError::Template)?
    } else {
        DocxTemplate::default_mark(effective_font_pt, effective_justify, page_layout)
    };

    // Precedence (1A & 2A): when a custom template is active, it owns typography,
    // page geometry, and headers/footers (if it defines any).
    let effective_font_pt = if template.is_custom_template {
        template.detected_font_size_pt.unwrap_or(effective_font_pt)
    } else {
        effective_font_pt
    };
    let effective_number_sections =
        effective_number_sections && !template.headings_have_numbering;

    let doc_title = fm
        .as_ref()
        .and_then(|f| f.title.clone())
        .or_else(|| opts.title.clone());
    let metadata = CoreMetadata {
        title: doc_title.clone(),
        subject: fm.as_ref().and_then(|f| f.subtitle.clone()),
        creator: fm
            .as_ref()
            .and_then(|f| f.author.clone())
            .or_else(|| Some("Mark".to_string())),
        description: fm.as_ref().and_then(|f| f.version.clone()),
    };

    let template_owns_hf = !template.headers_footers.is_empty();
    let mut pkg = DocxPackage::new(template, metadata);

    // Configure running header & footer from front-matter only when the template
    // does not supply its own headers/footers.
    if template_owns_hf {
        if fm.as_ref().and_then(|f| f.title_page).unwrap_or(false) {
            pkg.different_first_page = true;
        }
    } else {
        configure_headers_and_footers(&mut pkg, fm.as_ref(), doc_title.as_deref());
    }

    let mut md_opts = Options::empty();
    md_opts.insert(Options::ENABLE_TABLES);
    md_opts.insert(Options::ENABLE_FOOTNOTES);
    md_opts.insert(Options::ENABLE_STRIKETHROUGH);
    md_opts.insert(Options::ENABLE_TASKLISTS);
    md_opts.insert(Options::ENABLE_MATH);
    let events: Vec<Event<'_>> = Parser::new_ext(body_md, md_opts).collect();

    // Pre-collect footnote definitions so references anywhere in the body resolve to real Word footnotes.
    let footnote_defs = collect_footnote_definitions(&events);

    let starts_with_h1 = first_non_empty_is_h1(&events);
    let has_explicit_toc = events_have_toc_marker(&events);

    let mut emitter = DocxEmitter {
        pkg,
        base_dir: opts.base_dir.clone(),
        font_size_pt: effective_font_pt,
        math_mode: opts.math_mode,
        number_sections: effective_number_sections,
        toc_depth: effective_toc_depth,
        toc_page_break: effective_toc_break,
        footnote_defs,
        footnote_ids: HashMap::new(),
        slug_counts: HashMap::new(),
        section_counters: [0; 6],
        in_paragraph: false,
        para_buf: String::new(),
        para_style: None,
        para_align: None,
        para_indent_left: None,
        para_num: None,
        para_keep_next: false,
        inline_bold: false,
        inline_italic: false,
        inline_strike: false,
        link_url: None,
        link_buf: String::new(),
        in_heading: None,
        heading_text: String::new(),
        quote_depth: 0,
        list_stack: Vec::new(),
        pending_task_marker: None,
        in_code_block: false,
        code_lang: None,
        code_buf: String::new(),
        in_table: false,
        in_table_head: false,
        table_alignments: Vec::new(),
        table_rows: Vec::new(),
        current_row: Vec::new(),
        current_cell_buf: None,
        in_image: false,
        image_url: String::new(),
        image_alt: String::new(),
        in_footnote_def: false,
        toc_emitted: false,
    };

    // Emit optional title page or title block from front-matter.
    if let Some(ref front) = fm {
        emitter.emit_front_matter_title(front, starts_with_h1);
    }

    // If TOC requested via option/front-matter without an explicit `[TOC]` marker, place it
    // cleanly right after a leading H1 (or at the start if there is none).
    let auto_toc_after_first_h1 = effective_toc && !has_explicit_toc && starts_with_h1;
    if effective_toc && !has_explicit_toc && !starts_with_h1 {
        emitter.emit_toc();
    }

    emitter.process_events(&events, auto_toc_after_first_h1);

    emitter
        .pkg
        .into_zip_bytes()
        .map_err(DocxExportError::Package)
}

/// Exports a Markdown + LaTeX + Mermaid document directly to a `.docx` file on disk.
pub fn export_markdown_to_docx_file(
    markdown: &str,
    output_path: impl AsRef<Path>,
    opts: &DocxExportOptions,
) -> Result<usize, DocxExportError> {
    let bytes = export_markdown_to_docx(markdown, opts)?;
    let len = bytes.len();
    fs::write(output_path.as_ref(), &bytes).map_err(|e| DocxExportError::Io(e.to_string()))?;
    Ok(len)
}

/// Writes Mark's starter `.docx` reference template to disk, showcasing every semantic
/// Word style used by Mark so users can customize it in Word or LibreOffice.
pub fn export_docx_starter_template_file(
    output_path: impl AsRef<Path>,
) -> Result<usize, DocxExportError> {
    let bytes = template::build_starter_docx_template_bytes().map_err(DocxExportError::Package)?;
    let len = bytes.len();
    fs::write(output_path.as_ref(), &bytes).map_err(|e| DocxExportError::Io(e.to_string()))?;
    Ok(len)
}

/// Resolves a `docx_template:` path from YAML front-matter relative to `base_dir`.
pub fn resolve_docx_template_path(raw: &str, base_dir: Option<&Path>) -> PathBuf {
    let cleaned = raw.trim().strip_prefix("file://").unwrap_or(raw.trim());
    let path = PathBuf::from(cleaned);
    if path.is_absolute() {
        path
    } else if let Some(base) = base_dir {
        base.join(path)
    } else {
        path
    }
}

fn configure_headers_and_footers(
    pkg: &mut DocxPackage,
    fm: Option<&FrontMatter>,
    doc_title: Option<&str>,
) {
    let content_w = pkg.template.page_layout.content_width_twips();
    let header_style = pkg.template.style_map.header.clone();
    let footer_style = pkg.template.style_map.footer.clone();

    let title_page = fm.and_then(|f| f.title_page).unwrap_or(false);
    let header_left = match fm.and_then(|f| f.header.as_deref()) {
        Some("") => String::new(),
        Some(h) => h.to_string(),
        None => doc_title.unwrap_or("").to_string(),
    };
    let header_right = fm
        .and_then(|f| f.header_right.as_deref())
        .unwrap_or("")
        .to_string();

    if !header_left.is_empty() || !header_right.is_empty() {
        pkg.header_xml = Some(build_header_xml(
            &header_style,
            &header_left,
            &header_right,
            content_w,
        ));
        pkg.different_first_page = true;
    }

    let footer_left = fm
        .and_then(|f| f.footer.as_deref())
        .unwrap_or("")
        .to_string();
    let page_numbers = fm.and_then(|f| f.page_numbers).unwrap_or(true);
    let page_fmt = fm.and_then(|f| f.page_number_format.as_deref());
    if !footer_left.is_empty() || page_numbers {
        pkg.footer_xml = Some(build_footer_xml(
            &footer_style,
            &footer_left,
            page_numbers,
            page_fmt,
            content_w,
        ));
    }

    if title_page {
        pkg.different_first_page = true;
    }
}

fn first_non_empty_is_h1(events: &[Event<'_>]) -> bool {
    for ev in events {
        match ev {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H1,
                ..
            }) => return true,
            Event::Start(Tag::FootnoteDefinition(_)) => continue,
            Event::Start(_) | Event::Text(_) | Event::Code(_) | Event::Rule => return false,
            _ => {}
        }
    }
    false
}

fn is_toc_paragraph_at(events: &[Event<'_>], idx: usize) -> Option<usize> {
    if !matches!(events.get(idx), Some(Event::Start(Tag::Paragraph))) {
        return None;
    }
    let mut text = String::new();
    let mut j = idx + 1;
    while j < events.len() {
        match &events[j] {
            Event::End(TagEnd::Paragraph) => {
                let t = text.trim();
                if t.eq_ignore_ascii_case("[toc]") || t.eq_ignore_ascii_case("[[_toc_]]") {
                    return Some(j);
                }
                return None;
            }
            Event::Text(s) => text.push_str(s),
            Event::SoftBreak | Event::HardBreak => {}
            _ => return None,
        }
        j += 1;
    }
    None
}

fn events_have_toc_marker(events: &[Event<'_>]) -> bool {
    let mut i = 0;
    while i < events.len() {
        if is_toc_paragraph_at(events, i).is_some() {
            return true;
        }
        i += 1;
    }
    false
}

/// Collects raw inner events for every `[^label]: ...` footnote definition.
fn collect_footnote_definitions<'a>(events: &[Event<'a>]) -> HashMap<String, Vec<Event<'a>>> {
    let mut defs: HashMap<String, Vec<Event<'a>>> = HashMap::new();
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::FootnoteDefinition(label)) = &events[i] {
            let key = label.to_string();
            let mut inner = Vec::new();
            let mut depth = 1usize;
            i += 1;
            while i < events.len() && depth > 0 {
                match &events[i] {
                    Event::Start(Tag::FootnoteDefinition(_)) => depth += 1,
                    Event::End(TagEnd::FootnoteDefinition) => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    ev => inner.push(ev.clone()),
                }
                i += 1;
            }
            defs.insert(key, inner);
        }
        i += 1;
    }
    defs
}

#[derive(Debug, Clone)]
struct ListContext {
    ordered: bool,
    emitted_first_para_in_item: bool,
}

#[derive(Debug, Clone)]
struct TableRow {
    is_header: bool,
    cells: Vec<String>,
}

struct DocxEmitter<'a> {
    pkg: DocxPackage,
    base_dir: Option<PathBuf>,
    font_size_pt: f32,
    math_mode: DocxMathMode,
    number_sections: bool,
    toc_depth: u8,
    toc_page_break: bool,

    footnote_defs: HashMap<String, Vec<Event<'a>>>,
    footnote_ids: HashMap<String, u32>,
    slug_counts: HashMap<String, usize>,
    section_counters: [u32; 6],

    in_paragraph: bool,
    para_buf: String,
    para_style: Option<String>,
    para_align: Option<&'static str>,
    para_indent_left: Option<u32>,
    para_num: Option<(u32, u32)>, // (num_id, ilvl)
    para_keep_next: bool,

    inline_bold: bool,
    inline_italic: bool,
    inline_strike: bool,

    link_url: Option<String>,
    link_buf: String,

    in_heading: Option<usize>, // 1..=6
    heading_text: String,

    quote_depth: usize,
    list_stack: Vec<ListContext>,
    pending_task_marker: Option<bool>,

    in_code_block: bool,
    code_lang: Option<String>,
    code_buf: String,

    in_table: bool,
    in_table_head: bool,
    table_alignments: Vec<Alignment>,
    table_rows: Vec<TableRow>,
    current_row: Vec<String>,
    current_cell_buf: Option<String>,

    in_image: bool,
    image_url: String,
    image_alt: String,

    in_footnote_def: bool,
    toc_emitted: bool,
}

impl<'a> DocxEmitter<'a> {
    fn max_media_emu(&self) -> (i64, i64) {
        let max_w = (self.pkg.template.page_layout.content_width_emu() as f64 * 0.94) as i64;
        let max_h = (self.pkg.template.page_layout.content_height_emu() as f64 * 0.72) as i64;
        (max_w.max(914_400), max_h.max(914_400))
    }

    fn emit_front_matter_title(&mut self, fm: &FrontMatter, starts_with_h1: bool) {
        let title_page = fm.title_page.unwrap_or(false);
        let auto_block = fm
            .title_block
            .unwrap_or_else(|| !title_page && !starts_with_h1 && fm.title.is_some());

        if !title_page && !auto_block {
            return;
        }
        let Some(ref title) = fm.title else {
            return;
        };

        let title_style = self.pkg.template.style_map.title.clone();
        let subtitle_style = self.pkg.template.style_map.subtitle.clone();
        let meta_style = self.pkg.template.style_map.meta_line.clone();

        if title_page {
            // Vertical breathing room for cover page.
            self.pkg
                .body_xml
                .push_str("<w:p><w:pPr><w:spacing w:before=\"2400\" w:after=\"0\"/></w:pPr></w:p>\n");
        }
        self.pkg.body_xml.push_str(&format!(
            "<w:p><w:pPr><w:pStyle w:val=\"{title_style}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>\n",
            escape_xml(title)
        ));

        if let Some(ref sub) = fm.subtitle {
            self.pkg.body_xml.push_str(&format!(
                "<w:p><w:pPr><w:pStyle w:val=\"{subtitle_style}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>\n",
                escape_xml(sub)
            ));
        }

        let mut meta_parts = Vec::new();
        if let Some(ref a) = fm.author {
            meta_parts.push(a.clone());
        }
        if let Some(ref d) = fm.date {
            meta_parts.push(d.clone());
        }
        if let Some(ref v) = fm.version {
            meta_parts.push(v.clone());
        }
        if !meta_parts.is_empty() {
            let line = meta_parts.join("  ·  ");
            self.pkg.body_xml.push_str(&format!(
                "<w:p><w:pPr><w:pStyle w:val=\"{meta_style}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>\n",
                escape_xml(&line)
            ));
        }

        if title_page {
            self.emit_page_break();
        }
    }

    fn emit_page_break(&mut self) {
        self.pkg
            .body_xml
            .push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>\n");
    }

    fn emit_toc(&mut self) {
        self.pkg.has_toc = true;
        self.toc_emitted = true;
        let heading_style = self.pkg.template.style_map.toc_heading.clone();
        let depth = self.toc_depth;
        self.pkg.body_xml.push_str(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{heading_style}"/></w:pPr><w:r><w:t>Table of Contents</w:t></w:r></w:p>
<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-{depth}" \h \z \u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:i/><w:color w:val="6B7280"/></w:rPr><w:t>Right-click and select Update Field to populate page numbers.</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
"#
        ));
        if self.toc_page_break {
            self.emit_page_break();
        }
    }

    fn inline_target(&mut self) -> &mut String {
        if self.link_url.is_some() {
            &mut self.link_buf
        } else if let Some(ref mut cell) = self.current_cell_buf {
            cell
        } else {
            &mut self.para_buf
        }
    }

    fn push_text_run(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.in_heading.is_some() {
            self.heading_text.push_str(text);
        }
        let mut rpr = String::new();
        if self.inline_bold || self.in_table_head {
            rpr.push_str("<w:b/>");
        }
        if self.inline_italic {
            rpr.push_str("<w:i/>");
        }
        if self.inline_strike {
            rpr.push_str("<w:strike/>");
        }
        if self.link_url.is_some() {
            let link_style = self.pkg.template.style_map.hyperlink.clone();
            rpr.insert_str(0, &format!("<w:rStyle w:val=\"{link_style}\"/>"));
        }
        let rpr_xml = if rpr.is_empty() {
            String::new()
        } else {
            format!("<w:rPr>{rpr}</w:rPr>")
        };
        let run = format!(
            "<w:r>{rpr_xml}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
            escape_xml(text)
        );
        self.inline_target().push_str(&run);
    }

    fn push_inline_code_run(&mut self, code: &str) {
        if self.in_heading.is_some() {
            self.heading_text.push_str(code);
        }
        let code_style = self.pkg.template.style_map.inline_code.clone();
        let mut rpr = format!("<w:rStyle w:val=\"{code_style}\"/>");
        if self.inline_bold || self.in_table_head {
            rpr.push_str("<w:b/>");
        }
        if self.inline_italic {
            rpr.push_str("<w:i/>");
        }
        if self.inline_strike {
            rpr.push_str("<w:strike/>");
        }
        let run = format!(
            "<w:r><w:rPr>{rpr}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
            escape_xml(code)
        );
        self.inline_target().push_str(&run);
    }

    fn start_paragraph(&mut self) {
        self.in_paragraph = true;
        self.para_buf.clear();
        self.para_align = None;
        self.para_keep_next = false;
        self.para_num = None;
        self.para_indent_left = None;

        if self.quote_depth > 0 {
            self.para_style = Some(self.pkg.template.style_map.quote.clone());
            if self.quote_depth > 1 {
                self.para_indent_left = Some(360 * self.quote_depth as u32);
            }
        } else if !self.list_stack.is_empty() {
            let depth = (self.list_stack.len().saturating_sub(1)).min(8) as u32;
            let top = self.list_stack.last_mut().unwrap();
            self.para_style = Some(self.pkg.template.style_map.normal.clone());
            if !top.emitted_first_para_in_item {
                top.emitted_first_para_in_item = true;
                if let Some(checked) = self.pending_task_marker.take() {
                    // Task items render a clean checkbox without a redundant bullet.
                    self.para_indent_left = Some(540 + depth * 360);
                    let glyph = if checked { "☑ " } else { "☐ " };
                    self.para_buf.push_str(&format!(
                        "<w:r><w:t xml:space=\"preserve\">{glyph}</w:t></w:r>"
                    ));
                } else {
                    let num_id = if top.ordered {
                        self.pkg.template.style_map.ordered_num_id
                    } else {
                        self.pkg.template.style_map.bullet_num_id
                    };
                    self.para_num = Some((num_id, depth));
                }
            } else {
                // Continuation paragraph inside a list item stays indented under its bullet.
                self.para_indent_left = Some(540 + depth * 360);
            }
        } else {
            self.para_style = Some(self.pkg.template.style_map.normal.clone());
        }
    }

    fn flush_paragraph(&mut self) {
        if !self.in_paragraph {
            return;
        }
        self.in_paragraph = false;
        let content = std::mem::take(&mut self.para_buf);
        let style = self
            .para_style
            .take()
            .unwrap_or_else(|| self.pkg.template.style_map.normal.clone());
        let mut ppr = format!("<w:pStyle w:val=\"{style}\"/>");
        if self.para_keep_next {
            ppr.push_str("<w:keepNext/>");
        }
        if let Some((num_id, ilvl)) = self.para_num.take() {
            ppr.push_str(&format!(
                "<w:numPr><w:ilvl w:val=\"{ilvl}\"/><w:numId w:val=\"{num_id}\"/></w:numPr>"
            ));
            ppr.push_str("<w:spacing w:after=\"70\" w:line=\"276\" w:lineRule=\"auto\"/>");
        }
        if let Some(ind) = self.para_indent_left.take() {
            ppr.push_str(&format!("<w:ind w:left=\"{ind}\"/>"));
        }
        if let Some(jc) = self.para_align.take() {
            ppr.push_str(&format!("<w:jc w:val=\"{jc}\"/>"));
        }
        self.pkg
            .body_xml
            .push_str(&format!("<w:p><w:pPr>{ppr}</w:pPr>{content}</w:p>\n"));
    }

    fn ensure_paragraph_open(&mut self) {
        if !self.in_paragraph && self.current_cell_buf.is_none() && self.in_heading.is_none() {
            self.start_paragraph();
        }
    }

    fn emit_inline_math(&mut self, latex: &str) {
        self.ensure_paragraph_open();
        let trimmed = latex.trim();
        if trimmed.is_empty() {
            return;
        }

        if self.math_mode == DocxMathMode::Omml
            && let Ok(omml_xml) = latex_to_omml(trimmed, false)
        {
            self.inline_target().push_str(&omml_xml);
            return;
        }

        // Either Image mode was requested OR OMML conversion hit an unsupported macro:
        // render a crisp 3x HiDPI PNG via Mark's pure-Rust MathEngine.
        let (max_w, max_h) = self.max_media_emu();
        match prepare_math_image_media(trimmed, false, self.font_size_pt, max_w, max_h) {
            Ok(img) => {
                let drawing = self.pkg.add_image_drawing(img);
                self.inline_target()
                    .push_str(&format!("<w:r>{drawing}</w:r>"));
            }
            Err(_) => {
                // Broken LaTeX degrades gracefully into a red monospace fallback.
                let fallback = format!(
                    "<w:r><w:rPr><w:rFonts w:ascii=\"JetBrains Mono\" w:hAnsi=\"JetBrains Mono\"/><w:color w:val=\"B91C1C\"/></w:rPr><w:t xml:space=\"preserve\">${}$</w:t></w:r>",
                    escape_xml(trimmed)
                );
                self.inline_target().push_str(&fallback);
            }
        }
    }

    fn emit_display_math(&mut self, latex: &str) {
        let trimmed = latex.trim();
        if trimmed.is_empty() {
            return;
        }

        // Inside a table cell, emit inline inside the cell buffer.
        if self.current_cell_buf.is_some() {
            self.emit_inline_math(trimmed);
            return;
        }

        // Flush any open prose paragraph before a display equation block.
        if self.in_paragraph && !self.para_buf.is_empty() {
            self.flush_paragraph();
        } else {
            self.in_paragraph = false;
            self.para_buf.clear();
        }

        if self.math_mode == DocxMathMode::Omml
            && let Ok(omml_xml) = latex_to_omml(trimmed, true)
        {
            self.pkg.body_xml.push_str(&format!(
                "<w:p><w:pPr><w:spacing w:before=\"120\" w:after=\"120\"/><w:jc w:val=\"center\"/></w:pPr>{omml_xml}</w:p>\n"
            ));
            return;
        }

        let (max_w, max_h) = self.max_media_emu();
        match prepare_math_image_media(trimmed, true, self.font_size_pt, max_w, max_h) {
            Ok(img) => {
                let drawing = self.pkg.add_image_drawing(img);
                self.pkg.body_xml.push_str(&format!(
                    "<w:p><w:pPr><w:spacing w:before=\"120\" w:after=\"120\"/><w:jc w:val=\"center\"/></w:pPr><w:r>{drawing}</w:r></w:p>\n"
                ));
            }
            Err(_) => {
                let code_style = self.pkg.template.style_map.code_block.clone();
                self.pkg.body_xml.push_str(&format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"{code_style}\"/></w:pPr><w:r><w:rPr><w:color w:val=\"B91C1C\"/></w:rPr><w:t xml:space=\"preserve\">$${}$$</w:t></w:r></w:p>\n",
                    escape_xml(trimmed)
                ));
            }
        }
    }

    fn emit_code_block(&mut self, lang: Option<&str>, code: &str) {
        if lang.is_some_and(|l| l.eq_ignore_ascii_case("mermaid")) {
            let (max_w, max_h) = self.max_media_emu();
            if let Ok(img) = prepare_mermaid_media(code, max_w, max_h) {
                let drawing = self.pkg.add_image_drawing(img);
                self.pkg.body_xml.push_str(&format!(
                    "<w:p><w:pPr><w:spacing w:before=\"140\" w:after=\"160\"/><w:jc w:val=\"center\"/></w:pPr><w:r>{drawing}</w:r></w:p>\n"
                ));
                return;
            }
        }

        let style_id = self.pkg.template.style_map.code_block.clone();
        let lines: Vec<String> = code.split('\n').map(|s| s.to_string()).collect();
        let highlighted =
            SyntaxHighlighter::global().highlight_lines(lang, &lines, false);

        let mut runs = String::new();
        for (line_idx, line) in lines.iter().enumerate() {
            if line_idx > 0 {
                runs.push_str("<w:r><w:br/></w:r>");
            }
            if let Some(spans) = highlighted.get(line_idx)
                && !spans.is_empty()
            {
                let mut cursor = 0usize;
                for span in spans {
                    let s = span.range.start.min(line.len());
                    let e = span.range.end.min(line.len());
                    if s > cursor {
                        runs.push_str(&format!(
                            "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                            escape_xml(&line[cursor..s])
                        ));
                    }
                    if e > s {
                        let r = ((span.rgba >> 24) & 0xFF) as u8;
                        let g = ((span.rgba >> 16) & 0xFF) as u8;
                        let b = ((span.rgba >> 8) & 0xFF) as u8;
                        let hex = format!("{r:02X}{g:02X}{b:02X}");
                        runs.push_str(&format!(
                            "<w:r><w:rPr><w:color w:val=\"{hex}\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                            escape_xml(&line[s..e])
                        ));
                    }
                    cursor = cursor.max(e);
                }
                if cursor < line.len() {
                    runs.push_str(&format!(
                        "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        escape_xml(&line[cursor..])
                    ));
                }
            } else {
                runs.push_str(&format!(
                    "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                    escape_xml(line)
                ));
            }
        }

        self.pkg.body_xml.push_str(&format!(
            "<w:p><w:pPr><w:pStyle w:val=\"{style_id}\"/></w:pPr>{runs}</w:p>\n"
        ));
    }

    fn emit_image(&mut self, raw_url: &str, alt: &str) {
        let resolved = resolve_local_image_path(raw_url, self.base_dir.as_deref());
        let (max_w, max_h) = self.max_media_emu();
        if let Some(path) = resolved
            && let Ok(img) = prepare_local_image_media(&path, alt, max_w, max_h)
        {
            let drawing = self.pkg.add_image_drawing(img);
            if self.current_cell_buf.is_some() || (self.in_paragraph && !self.para_buf.is_empty()) {
                self.inline_target()
                    .push_str(&format!("<w:r>{drawing}</w:r>"));
            } else {
                self.in_paragraph = false;
                self.para_buf.clear();
                self.pkg.body_xml.push_str(&format!(
                    "<w:p><w:pPr><w:spacing w:before=\"120\" w:after=\"120\"/><w:jc w:val=\"center\"/></w:pPr><w:r>{drawing}</w:r></w:p>\n"
                ));
            }
            return;
        }

        // Graceful fallback for remote or missing images.
        let label = if alt.trim().is_empty() {
            format!("[Image: {raw_url}]")
        } else {
            format!("[Image: {}]", alt.trim())
        };
        let was_italic = self.inline_italic;
        self.inline_italic = true;
        self.ensure_paragraph_open();
        self.push_text_run(&label);
        self.inline_italic = was_italic;
    }

    fn emit_thematic_break(&mut self) {
        self.flush_paragraph();
        self.pkg.body_xml.push_str(
            r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="E5E7EB"/></w:pBdr><w:spacing w:before="120" w:after="160"/></w:pPr></w:p>
"#,
        );
    }

    fn emit_table(&mut self) {
        let rows = std::mem::take(&mut self.table_rows);
        let alignments = std::mem::take(&mut self.table_alignments);
        if rows.is_empty() {
            return;
        }
        let col_count = rows
            .iter()
            .map(|r| r.cells.len())
            .max()
            .unwrap_or(1)
            .max(alignments.len())
            .max(1);
        let total_w = self.pkg.template.page_layout.content_width_twips();
        let col_w = (total_w / col_count as u32).max(600);
        let tbl_style = self.pkg.template.style_map.table.clone();
        let cell_style = self.pkg.template.style_map.table_cell.clone();

        let mut xml = format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="{tbl_style}"/><w:tblW w:w="{total_w}" w:type="dxa"/><w:tblLayout w:type="autofit"/><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr><w:tblGrid>"#
        );
        for _ in 0..col_count {
            xml.push_str(&format!("<w:gridCol w:w=\"{col_w}\"/>"));
        }
        xml.push_str("</w:tblGrid>");

        let shade_header_cells = !self.pkg.template.custom_table_style;
        for row in rows {
            xml.push_str("<w:tr>");
            if row.is_header {
                xml.push_str("<w:trPr><w:tblHeader/><w:cantSplit/></w:trPr>");
            } else {
                xml.push_str("<w:trPr><w:cantSplit/></w:trPr>");
            }
            for col_idx in 0..col_count {
                let cell_runs = row.cells.get(col_idx).map(|s| s.as_str()).unwrap_or("");
                let jc = match alignments.get(col_idx).copied().unwrap_or(Alignment::None) {
                    Alignment::Center => "center",
                    Alignment::Right => "right",
                    Alignment::Left | Alignment::None => "left",
                };
                let shd = if row.is_header && shade_header_cells {
                    "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F1F5F9\"/>"
                } else {
                    ""
                };
                xml.push_str(&format!(
                    "<w:tc><w:tcPr><w:tcW w:w=\"{col_w}\" w:type=\"dxa\"/>{shd}</w:tcPr><w:p><w:pPr><w:pStyle w:val=\"{cell_style}\"/><w:jc w:val=\"{jc}\"/></w:pPr>{cell_runs}</w:p></w:tc>"
                ));
            }
            xml.push_str("</w:tr>");
        }
        xml.push_str("</w:tbl>\n");
        // Small breathing spacer after table.
        xml.push_str("<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"60\"/></w:pPr></w:p>\n");
        self.pkg.body_xml.push_str(&xml);
    }

    fn emit_footnote_reference(&mut self, label: &str) {
        self.ensure_paragraph_open();
        let id = if let Some(&existing) = self.footnote_ids.get(label) {
            existing
        } else {
            let body_xml = self.render_footnote_body(label);
            let new_id = self.pkg.add_footnote(body_xml);
            self.footnote_ids.insert(label.to_string(), new_id);
            new_id
        };
        let ref_style = self.pkg.template.style_map.footnote_reference.clone();
        let xml = format!(
            "<w:r><w:rPr><w:rStyle w:val=\"{ref_style}\"/></w:rPr><w:footnoteReference w:id=\"{id}\"/></w:r>"
        );
        self.inline_target().push_str(&xml);
    }

    fn render_footnote_body(&mut self, label: &str) -> String {
        let fn_style = self.pkg.template.style_map.footnote_text.clone();
        let ref_style = self.pkg.template.style_map.footnote_reference.clone();
        let Some(events) = self.footnote_defs.get(label).cloned() else {
            return format!(
                "<w:p><w:pPr><w:pStyle w:val=\"{fn_style}\"/></w:pPr><w:r><w:rPr><w:rStyle w:val=\"{ref_style}\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> {label}</w:t></w:r></w:p>"
            );
        };

        let mut runs = format!(
            "<w:r><w:rPr><w:rStyle w:val=\"{ref_style}\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>"
        );
        let mut bold = false;
        let mut italic = false;
        let mut strike = false;
        let code_style = self.pkg.template.style_map.inline_code.clone();

        for ev in &events {
            match ev {
                Event::Start(Tag::Strong) => bold = true,
                Event::End(TagEnd::Strong) => bold = false,
                Event::Start(Tag::Emphasis) => italic = true,
                Event::End(TagEnd::Emphasis) => italic = false,
                Event::Start(Tag::Strikethrough) => strike = true,
                Event::End(TagEnd::Strikethrough) => strike = false,
                Event::Text(t) => {
                    let mut rpr = String::new();
                    if bold {
                        rpr.push_str("<w:b/>");
                    }
                    if italic {
                        rpr.push_str("<w:i/>");
                    }
                    if strike {
                        rpr.push_str("<w:strike/>");
                    }
                    let rpr_xml = if rpr.is_empty() {
                        String::new()
                    } else {
                        format!("<w:rPr>{rpr}</w:rPr>")
                    };
                    runs.push_str(&format!(
                        "<w:r>{rpr_xml}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        escape_xml(t)
                    ));
                }
                Event::Code(c) => {
                    runs.push_str(&format!(
                        "<w:r><w:rPr><w:rStyle w:val=\"{code_style}\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                        escape_xml(c)
                    ));
                }
                Event::InlineMath(m) => {
                    if let Ok(omml) = latex_to_omml(m, false) {
                        runs.push_str(&omml);
                    } else {
                        runs.push_str(&format!(
                            "<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                            escape_xml(m)
                        ));
                    }
                }
                Event::SoftBreak => {
                    runs.push_str("<w:r><w:t xml:space=\"preserve\"> </w:t></w:r>");
                }
                Event::HardBreak => runs.push_str("<w:r><w:br/></w:r>"),
                _ => {}
            }
        }
        format!("<w:p><w:pPr><w:pStyle w:val=\"{fn_style}\"/></w:pPr>{runs}</w:p>")
    }

    fn process_events(&mut self, events: &[Event<'a>], mut auto_toc_after_first_h1: bool) {
        let mut i = 0;
        while i < events.len() {
            // Skip footnote definitions in body flow (already emitted into `word/footnotes.xml`).
            if self.in_footnote_def {
                if matches!(events[i], Event::End(TagEnd::FootnoteDefinition)) {
                    self.in_footnote_def = false;
                }
                i += 1;
                continue;
            }
            if matches!(events[i], Event::Start(Tag::FootnoteDefinition(_))) {
                self.in_footnote_def = true;
                i += 1;
                continue;
            }

            if self.in_code_block {
                match &events[i] {
                    Event::Text(t) => self.code_buf.push_str(t),
                    Event::End(TagEnd::CodeBlock) => {
                        self.in_code_block = false;
                        let code = self.code_buf.trim_end_matches('\n').to_string();
                        let lang = self.code_lang.take();
                        self.code_buf.clear();
                        self.emit_code_block(lang.as_deref(), &code);
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }

            if self.in_image {
                match &events[i] {
                    Event::Text(t) | Event::Code(t) => self.image_alt.push_str(t),
                    Event::End(TagEnd::Image) => {
                        self.in_image = false;
                        let url = std::mem::take(&mut self.image_url);
                        let alt = std::mem::take(&mut self.image_alt);
                        self.emit_image(&url, &alt);
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }

            // Explicit `[TOC]` / `[[_TOC_]]` paragraph marker.
            if self.list_stack.is_empty()
                && !self.in_table
                && let Some(end_idx) = is_toc_paragraph_at(events, i)
            {
                self.emit_toc();
                i = end_idx + 1;
                continue;
            }

            match &events[i] {
                Event::Start(Tag::Heading { level, .. }) => {
                    self.flush_paragraph();
                    let lvl = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    self.in_heading = Some(lvl);
                    self.heading_text.clear();
                    self.para_buf.clear();
                    if self.number_sections && lvl >= 2 {
                        let idx = lvl - 1;
                        self.section_counters[idx] += 1;
                        for c in &mut self.section_counters[(idx + 1)..] {
                            *c = 0;
                        }
                        let prefix: String = self.section_counters[1..=idx]
                            .iter()
                            .map(|n| n.to_string())
                            .collect::<Vec<_>>()
                            .join(".");
                        self.para_buf.push_str(&format!(
                            "<w:r><w:t xml:space=\"preserve\">{prefix} </w:t></w:r>"
                        ));
                    }
                }
                Event::End(TagEnd::Heading(_)) => {
                    if let Some(lvl) = self.in_heading.take() {
                        let style_id = self.pkg.template.style_map.headings[lvl - 1].clone();
                        let raw_title = std::mem::take(&mut self.heading_text);
                        let slug = self.unique_slug(&raw_title);
                        let bm_id = self.pkg.next_bookmark_id();
                        let runs = std::mem::take(&mut self.para_buf);
                        self.pkg.body_xml.push_str(&format!(
                            "<w:p><w:pPr><w:pStyle w:val=\"{style_id}\"/></w:pPr><w:bookmarkStart w:id=\"{bm_id}\" w:name=\"{slug}\"/>{runs}<w:bookmarkEnd w:id=\"{bm_id}\"/></w:p>\n"
                        ));
                        if lvl == 1 && auto_toc_after_first_h1 && !self.toc_emitted {
                            auto_toc_after_first_h1 = false;
                            self.emit_toc();
                        }
                    }
                }
                Event::Start(Tag::Paragraph) => {
                    self.start_paragraph();
                }
                Event::End(TagEnd::Paragraph) => {
                    self.flush_paragraph();
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    self.flush_paragraph();
                    self.quote_depth += 1;
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    self.flush_paragraph();
                    self.quote_depth = self.quote_depth.saturating_sub(1);
                }
                Event::Start(Tag::List(start)) => {
                    self.flush_paragraph();
                    self.list_stack.push(ListContext {
                        ordered: start.is_some(),
                        emitted_first_para_in_item: false,
                    });
                }
                Event::End(TagEnd::List(_)) => {
                    self.flush_paragraph();
                    self.list_stack.pop();
                }
                Event::Start(Tag::Item) => {
                    self.flush_paragraph();
                    if let Some(top) = self.list_stack.last_mut() {
                        top.emitted_first_para_in_item = false;
                    }
                    self.pending_task_marker = None;
                }
                Event::End(TagEnd::Item) => {
                    self.flush_paragraph();
                    self.pending_task_marker = None;
                }
                Event::TaskListMarker(checked) => {
                    self.pending_task_marker = Some(*checked);
                }
                Event::Start(Tag::CodeBlock(kind)) => {
                    self.flush_paragraph();
                    self.in_code_block = true;
                    self.code_buf.clear();
                    self.code_lang = match kind {
                        CodeBlockKind::Fenced(info) => {
                            let l = info.split_whitespace().next().unwrap_or("");
                            if l.is_empty() {
                                None
                            } else {
                                Some(l.to_string())
                            }
                        }
                        CodeBlockKind::Indented => None,
                    };
                }
                Event::Start(Tag::Table(aligns)) => {
                    self.flush_paragraph();
                    self.in_table = true;
                    self.table_alignments = aligns.clone();
                    self.table_rows.clear();
                }
                Event::End(TagEnd::Table) => {
                    self.in_table = false;
                    self.emit_table();
                }
                Event::Start(Tag::TableHead) => {
                    self.in_table_head = true;
                    self.current_row.clear();
                }
                Event::End(TagEnd::TableHead) => {
                    self.in_table_head = false;
                    let cells = std::mem::take(&mut self.current_row);
                    if !cells.is_empty() {
                        self.table_rows.push(TableRow {
                            is_header: true,
                            cells,
                        });
                    }
                }
                Event::Start(Tag::TableRow) => {
                    self.current_row.clear();
                }
                Event::End(TagEnd::TableRow) => {
                    let cells = std::mem::take(&mut self.current_row);
                    if !cells.is_empty() {
                        self.table_rows.push(TableRow {
                            is_header: false,
                            cells,
                        });
                    }
                }
                Event::Start(Tag::TableCell) => {
                    self.current_cell_buf = Some(String::new());
                }
                Event::End(TagEnd::TableCell) => {
                    let cell = self.current_cell_buf.take().unwrap_or_default();
                    self.current_row.push(cell);
                }
                Event::Start(Tag::Strong) => self.inline_bold = true,
                Event::End(TagEnd::Strong) => self.inline_bold = false,
                Event::Start(Tag::Emphasis) => self.inline_italic = true,
                Event::End(TagEnd::Emphasis) => self.inline_italic = false,
                Event::Start(Tag::Strikethrough) => self.inline_strike = true,
                Event::End(TagEnd::Strikethrough) => self.inline_strike = false,
                Event::Start(Tag::Link { dest_url, .. }) => {
                    self.ensure_paragraph_open();
                    self.link_url = Some(dest_url.to_string());
                    self.link_buf.clear();
                }
                Event::End(TagEnd::Link) => {
                    if let Some(url) = self.link_url.take() {
                        let inner = std::mem::take(&mut self.link_buf);
                        let hyperlink_xml = if let Some(anchor) = url.strip_prefix('#') {
                            let safe_anchor = sanitize_bookmark_name(anchor);
                            format!(
                                "<w:hyperlink w:anchor=\"{safe_anchor}\">{inner}</w:hyperlink>"
                            )
                        } else {
                            let rid = self.pkg.add_hyperlink(&url);
                            format!("<w:hyperlink r:id=\"{rid}\">{inner}</w:hyperlink>")
                        };
                        self.inline_target().push_str(&hyperlink_xml);
                    }
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    self.in_image = true;
                    self.image_url = dest_url.to_string();
                    self.image_alt.clear();
                }
                Event::Text(t) => {
                    self.ensure_paragraph_open();
                    self.push_text_run(t);
                }
                Event::Code(c) => {
                    self.ensure_paragraph_open();
                    self.push_inline_code_run(c);
                }
                Event::InlineMath(m) => {
                    self.emit_inline_math(m);
                }
                Event::DisplayMath(m) => {
                    self.emit_display_math(m);
                }
                Event::FootnoteReference(label) => {
                    self.emit_footnote_reference(label);
                }
                Event::SoftBreak => {
                    if self.in_paragraph || self.current_cell_buf.is_some() || self.in_heading.is_some()
                    {
                        self.push_text_run(" ");
                    }
                }
                Event::HardBreak => {
                    self.ensure_paragraph_open();
                    self.inline_target().push_str("<w:r><w:br/></w:r>");
                }
                Event::Rule => {
                    self.emit_thematic_break();
                }
                Event::Html(raw) | Event::InlineHtml(raw) => {
                    let lower = raw.trim().to_ascii_lowercase();
                    if lower == "<br>" || lower == "<br/>" || lower == "<br />" {
                        self.ensure_paragraph_open();
                        self.inline_target().push_str("<w:r><w:br/></w:r>");
                    }
                }
                _ => {}
            }
            i += 1;
        }
        self.flush_paragraph();
    }

    fn unique_slug(&mut self, raw_heading: &str) -> String {
        let base = gfm_slug(raw_heading);
        let count = self.slug_counts.entry(base.clone()).or_insert(0);
        let slug = if *count == 0 {
            base
        } else {
            format!("{base}-{count}")
        };
        *count += 1;
        sanitize_bookmark_name(&slug)
    }
}

/// Word bookmark names must be <= 40 chars, start with a letter/underscore, and contain only
/// ASCII letters, digits, underscores, or hyphens.
fn sanitize_bookmark_name(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || !out.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
        out.insert(0, '_');
    }
    out.truncate(40);
    out
}

fn resolve_local_image_path(raw_url: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
    {
        return None;
    }
    let cleaned = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    let path = PathBuf::from(cleaned);
    let candidate = if path.is_absolute() {
        path
    } else if let Some(base) = base_dir {
        base.join(path)
    } else {
        path
    };
    candidate.exists().then_some(candidate)
}
