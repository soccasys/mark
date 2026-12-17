use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;

use crate::diagram::{render_mermaid_to_svg, svg_logical_size};
use crate::markdown::{FrontMatter, parse_front_matter};
use crate::math::engine::{MITEX_TYPST_PRELUDE, MathEngine, MathRenderOptions, latex_to_typst};
use crate::ui::fonts::BUNDLED_FONT_BYTES;

#[derive(Debug, Clone)]
pub struct PdfExportOptions {
    /// Document title written into PDF metadata.
    pub title: Option<String>,
    /// Base directory used to resolve relative image paths (`![alt](img.png)`).
    pub base_dir: Option<PathBuf>,
    /// Paper size name in Typst (`"a4"`, `"us-letter"`, etc.).
    pub paper: String,
    /// Body font size in typographic points (default `10.5`).
    pub font_size_pt: f32,
    /// Automatically include a Table of Contents even if the document has no `[TOC]` marker.
    pub include_toc: bool,
    /// Maximum heading level included in the Table of Contents (default `3`, i.e., H1–H3).
    pub toc_depth: u8,
    /// Insert a page break after the Table of Contents (default `false`).
    pub toc_page_break: bool,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            title: None,
            base_dir: None,
            paper: "a4".to_string(),
            font_size_pt: 10.5,
            include_toc: false,
            toc_depth: 3,
            toc_page_break: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum PdfExportError {
    TypstCompile(String),
    PdfEncode(String),
    Io(String),
}

impl fmt::Display for PdfExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TypstCompile(msg) => write!(f, "Typst compilation error: {msg}"),
            Self::PdfEncode(msg) => write!(f, "PDF generation error: {msg}"),
            Self::Io(msg) => write!(f, "File I/O error: {msg}"),
        }
    }
}

impl std::error::Error for PdfExportError {}

/// Shared font book and Typst standard library combining Mark's bundled
/// Open Sans + JetBrains Mono fonts with `typst-assets` (New Computer Modern Math, etc.).
struct PdfFontAssets {
    library: Arc<LazyHash<Library>>,
    book: Arc<LazyHash<FontBook>>,
    fonts: Arc<Vec<Font>>,
}

static PDF_ASSETS: OnceLock<PdfFontAssets> = OnceLock::new();

fn pdf_assets() -> &'static PdfFontAssets {
    PDF_ASSETS.get_or_init(|| {
        let mut fonts = Vec::new();
        for data in BUNDLED_FONT_BYTES {
            let bytes = Bytes::new(*data);
            for font in Font::iter(bytes) {
                fonts.push(font);
            }
        }
        for data in typst_assets::fonts() {
            let bytes = Bytes::new(data);
            for font in Font::iter(bytes) {
                fonts.push(font);
            }
        }
        let book = FontBook::from_fonts(&fonts);
        let library = Library::default();
        PdfFontAssets {
            library: Arc::new(LazyHash::new(library)),
            book: Arc::new(LazyHash::new(book)),
            fonts: Arc::new(fonts),
        }
    })
}

/// Converts a Markdown + LaTeX document into standalone Typst source code.
///
/// Also returns any embedded local image bytes keyed by virtual path (`assets/img_N.ext`).
pub fn markdown_to_typst(
    markdown: &str,
    opts: &PdfExportOptions,
) -> (String, HashMap<String, Vec<u8>>) {
    build_typst_document(markdown, opts, false)
}

/// Exports a Markdown + LaTeX string directly into PDF bytes via Typst.
///
/// Uses a fast single-pass compile first; if a user's document contains malformed
/// LaTeX math, retries with per-equation validation so broken equations render as
/// clean inline error pills instead of aborting the entire PDF export.
pub fn export_markdown_to_pdf(
    markdown: &str,
    opts: &PdfExportOptions,
) -> Result<Vec<u8>, PdfExportError> {
    let (typst_src, assets) = build_typst_document(markdown, opts, false);
    match compile_typst_to_pdf(&typst_src, &assets, opts) {
        Ok(pdf_bytes) => Ok(pdf_bytes),
        Err(_first_err) => {
            // Retry with per-equation validation so malformed LaTeX degrades gracefully.
            let (safe_src, safe_assets) = build_typst_document(markdown, opts, true);
            compile_typst_to_pdf(&safe_src, &safe_assets, opts)
        }
    }
}

/// Exports a Markdown + LaTeX string directly to a `.pdf` file on disk.
pub fn export_markdown_to_pdf_file(
    markdown: &str,
    output_path: impl AsRef<Path>,
    opts: &PdfExportOptions,
) -> Result<usize, PdfExportError> {
    let pdf_bytes = export_markdown_to_pdf(markdown, opts)?;
    let len = pdf_bytes.len();
    fs::write(output_path.as_ref(), &pdf_bytes).map_err(|e| PdfExportError::Io(e.to_string()))?;
    Ok(len)
}

fn compile_typst_to_pdf(
    typst_src: &str,
    embedded_files: &HashMap<String, Vec<u8>>,
    opts: &PdfExportOptions,
) -> Result<Vec<u8>, PdfExportError> {
    let shared = pdf_assets();
    let source = Source::detached(typst_src.to_string());
    let world = PdfExportWorld {
        library: Arc::clone(&shared.library),
        book: Arc::clone(&shared.book),
        fonts: Arc::clone(&shared.fonts),
        source,
        files: embedded_files.clone(),
    };

    let compiled = typst::compile::<PagedDocument>(&world);
    let document = compiled.output.map_err(|errors| {
        let msg = errors
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        PdfExportError::TypstCompile(msg)
    })?;

    let mut pdf_opts = PdfOptions {
        creator: Smart::Custom(Some("Mark (Typst)".to_string())),
        ..PdfOptions::default()
    };
    if let Some(title) = &opts.title {
        pdf_opts.ident = Smart::Custom(title.clone());
    }

    typst_pdf::pdf(&document, &pdf_opts).map_err(|errors| {
        let msg = errors
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        PdfExportError::PdfEncode(msg)
    })
}

struct PdfExportWorld {
    library: Arc<LazyHash<Library>>,
    book: Arc<LazyHash<FontBook>>,
    fonts: Arc<Vec<Font>>,
    source: Source,
    files: HashMap<String, Vec<u8>>,
}

impl World for PdfExportWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let key = id.vpath().get_without_slash();
        if let Some(bytes) = self.files.get(key) {
            Ok(Bytes::new(bytes.clone()))
        } else {
            Err(FileError::NotFound(key.into()))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

// --- Markdown -> Typst Document Converter ---

fn build_typst_document(
    markdown: &str,
    opts: &PdfExportOptions,
    validate_math: bool,
) -> (String, HashMap<String, Vec<u8>>) {
    let fm = parse_front_matter(markdown);
    let body_markdown = fm
        .as_ref()
        .map(|f| &markdown[f.body_start_byte..])
        .unwrap_or(markdown);

    let cmark_opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;

    let events: Vec<Event<'_>> = Parser::new_ext(body_markdown, cmark_opts).collect();

    // Effective options: explicit CLI/UI flags > front-matter > defaults.
    let eff_include_toc = opts.include_toc || fm.as_ref().and_then(|f| f.toc).unwrap_or(false);
    let eff_toc_depth = if opts.toc_depth != 3 {
        opts.toc_depth
    } else {
        fm.as_ref()
            .and_then(|f| f.toc_depth)
            .unwrap_or(opts.toc_depth)
    };
    let eff_toc_page_break =
        opts.toc_page_break || fm.as_ref().and_then(|f| f.toc_page_break).unwrap_or(false);
    let eff_justify = fm.as_ref().and_then(|f| f.justify).unwrap_or(true);
    let eff_number_sections = fm
        .as_ref()
        .and_then(|f| f.number_sections)
        .unwrap_or(false);

    // Pass 1: collect footnote definitions and scan TOC / H1 structure.
    let footnotes = extract_footnotes(&events, validate_math);
    let has_explicit_toc = document_has_toc_marker(&events);
    let toc_active = has_explicit_toc || eff_include_toc;
    let body_has_single_h1 = has_single_leading_h1(&events);
    let body_starts_with_h1 = first_block_is_h1(&events);

    let emit_title_page = fm
        .as_ref()
        .is_some_and(|f| f.title_page == Some(true) && f.title.is_some());
    let emit_title_block = !emit_title_page
        && fm.as_ref().is_some_and(|f| {
            f.title.is_some()
                && (f.title_block == Some(true)
                    || (f.title_block != Some(false) && !body_starts_with_h1))
        });

    let skip_single_leading_h1 = (toc_active || eff_number_sections) && body_has_single_h1;
    let auto_toc_after_h1 =
        eff_include_toc && !has_explicit_toc && !emit_title_page && !emit_title_block && skip_single_leading_h1;
    let auto_toc_at_top = eff_include_toc && !has_explicit_toc && !auto_toc_after_h1;

    // Pass 2: render main document body.
    let mut converter = TypstConverter {
        out: String::with_capacity(body_markdown.len() * 2),
        files: HashMap::new(),
        base_dir: opts.base_dir.clone(),
        footnotes,
        validate_math,
        toc_depth: eff_toc_depth.clamp(1, 6),
        toc_page_break: eff_toc_page_break,
        skip_single_leading_h1,
        auto_toc_after_h1,
        seen_first_heading: false,
        in_unoutlined_h1: false,
        list_stack: Vec::new(),
        in_code_block: false,
        code_lang: None,
        code_buf: String::new(),
        in_table: false,
        table_alignments: Vec::new(),
        table_rows: Vec::new(),
        current_row: Vec::new(),
        current_row_is_header: false,
        cell_buf: None,
        in_footnote_def: false,
        in_image: false,
        image_url: String::new(),
        image_alt: String::new(),
        heading_level: None,
        img_counter: 0,
    };

    if let Some(ref fm) = fm {
        if emit_title_page {
            converter.out.push_str(&render_title_page_typst(fm));
        } else if emit_title_block {
            converter.out.push_str(&render_title_block_typst(fm));
        }
    }

    if auto_toc_at_top {
        converter.emit_toc();
    }
    converter.convert_events(&events);

    let effective_title = fm
        .as_ref()
        .and_then(|f| f.title.as_deref())
        .or(opts.title.as_deref());
    let mut doc_meta_parts = Vec::new();
    if let Some(t) = effective_title {
        doc_meta_parts.push(format!("title: \"{}\"", escape_typst_string(t)));
    }
    if let Some(a) = fm.as_ref().and_then(|f| f.author.as_deref()) {
        doc_meta_parts.push(format!("author: \"{}\"", escape_typst_string(a)));
    }
    let title_meta = if doc_meta_parts.is_empty() {
        String::new()
    } else {
        format!("#set document({})\n", doc_meta_parts.join(", "))
    };

    let paper = escape_typst_string(
        fm.as_ref()
            .and_then(|f| f.paper.as_deref())
            .unwrap_or(&opts.paper),
    );
    let margin = fm
        .as_ref()
        .and_then(|f| f.margin.as_deref())
        .unwrap_or("2.2cm");
    let font_size = fm
        .as_ref()
        .and_then(|f| f.font_size_pt)
        .unwrap_or(opts.font_size_pt)
        .clamp(7.0, 24.0);
    let code_block_size = (font_size * 0.87).max(6.5);

    // Running header & footer rules.
    let page_header_clause = fm
        .as_ref()
        .map(build_page_header_clause)
        .unwrap_or_default();
    let page_footer_clause = build_page_footer_clause(fm.as_ref(), emit_title_page);

    let heading_numbering_rule = if eff_number_sections {
        r##"#set heading(numbering: (..nums) => {
  let n = nums.pos()
  if n.len() > 1 and n.first() == 0 {
    numbering("1.1", ..n.slice(1))
  } else {
    numbering("1.1", ..n)
  }
})
"##
    } else {
        ""
    };

    let header = format!(
        r##"{title_meta}#set page(
  paper: "{paper}",
  margin: (x: {margin}, y: {margin}),
{page_header_clause}{page_footer_clause})
#set text(
  font: ("Open Sans", "Libertinus Serif"),
  size: {font_size:.1}pt,
  fill: rgb("#2c313a"),
)
#set par(leading: 0.72em, spacing: 0.95em, justify: {eff_justify})
{heading_numbering_rule}#show heading: set par(justify: false)
#show table.cell: set par(justify: false)
#show link: it => std.text(fill: rgb("#2563eb"), it)
#show raw.where(block: false): it => box(
  fill: rgb("#f0f2f6"),
  inset: (x: 2.5pt, y: 0pt),
  outset: (y: 2pt),
  radius: 2.5pt,
  std.text(font: ("JetBrains Mono", "DejaVu Sans Mono"), size: 1.21em, fill: rgb("#24292f"), it),
)
#show raw.where(block: true): it => block(
  width: 100%,
  fill: rgb("#f4f6f8"),
  stroke: 0.6pt + rgb("#e5e7eb"),
  inset: 10pt,
  radius: 5pt,
  breakable: true,
  std.text(font: ("JetBrains Mono", "DejaVu Sans Mono"), size: {code_block_size:.2}pt, fill: rgb("#24292f"), it),
)
#show heading.where(level: 1): it => block(
  above: 1.7em,
  below: 1.05em,
  sticky: true,
  [
    #std.text(size: 1.9em, weight: "bold", fill: rgb("#1a1e24"), [#if it.numbering != none {{ counter(heading).display(it.numbering) + h(0.45em) }}#it.body])
    #v(-0.55em)
    #line(length: 100%, stroke: 0.75pt + rgb("#e5e7eb"))
  ],
)
#show heading.where(level: 2): it => block(
  above: 1.55em,
  below: 0.95em,
  sticky: true,
  [
    #std.text(size: 1.45em, weight: "bold", fill: rgb("#1a1e24"), [#if it.numbering != none {{ counter(heading).display(it.numbering) + h(0.45em) }}#it.body])
    #v(-0.5em)
    #line(length: 100%, stroke: 0.5pt + rgb("#edf0f4"))
  ],
)
#show heading.where(level: 3): it => block(
  above: 1.5em,
  below: 1.05em,
  sticky: true,
  std.text(size: 1.22em, weight: "semibold", fill: rgb("#1a1e24"), [#if it.numbering != none {{ counter(heading).display(it.numbering) + h(0.4em) }}#it.body]),
)
#show heading.where(level: 4): it => block(
  above: 1.3em,
  below: 0.9em,
  sticky: true,
  std.text(size: 1.08em, weight: "semibold", fill: rgb("#1a1e24"), [#if it.numbering != none {{ counter(heading).display(it.numbering) + h(0.4em) }}#it.body]),
)
#show heading.where(level: 5): it => block(
  above: 1.15em,
  below: 0.8em,
  sticky: true,
  std.text(size: 1.0em, weight: "semibold", fill: rgb("#2c313a"), [#if it.numbering != none {{ counter(heading).display(it.numbering) + h(0.4em) }}#it.body]),
)
#show heading.where(level: 6): it => block(
  above: 1.1em,
  below: 0.8em,
  sticky: true,
  std.text(size: 0.92em, weight: "semibold", fill: rgb("#6b7280"), [#if it.numbering != none {{ counter(heading).display(it.numbering) + h(0.4em) }}#it.body]),
)
#show outline.entry.where(level: 1): it => {{
  v(4pt, weak: true)
  strong(it)
}}
#show outline.entry.where(level: 2): it => {{
  v(2pt, weak: true)
  it
}}
{MITEX_TYPST_PRELUDE}
"##
    );

    let full = format!("{header}\n{}\n", converter.out);
    (full, converter.files)
}

fn build_page_header_clause(fm: &FrontMatter) -> String {
    let left = match fm.header.as_deref() {
        Some("") => String::new(),
        Some(h) => h.to_string(),
        None => fm.title.clone().unwrap_or_default(),
    };
    let right = match fm.header_right.as_deref() {
        Some("") => String::new(),
        Some(r) => r.to_string(),
        None if !left.is_empty() => fm
            .version
            .clone()
            .or_else(|| fm.date.clone())
            .unwrap_or_default(),
        None => String::new(),
    };

    if left.is_empty() && right.is_empty() {
        return String::new();
    }

    let left_esc = escape_typst_markup(&left);
    let right_esc = escape_typst_markup(&right);
    format!(
        "  header: context if counter(page).get().first() > 1 [\n    #set text(size: 8.5pt, fill: rgb(\"#6b7280\"))\n    #grid(columns: (1fr, auto), align: (left, right), [{left_esc}], [{right_esc}])\n    #v(-0.55em)\n    #line(length: 100%, stroke: 0.45pt + rgb(\"#e5e7eb\"))\n  ],\n"
    )
}

fn build_page_footer_clause(fm: Option<&FrontMatter>, suppress_page_one: bool) -> String {
    let show_nums = fm.and_then(|f| f.page_numbers).unwrap_or(true);
    let num_fmt = escape_typst_string(
        fm.and_then(|f| f.page_number_format.as_deref())
            .unwrap_or("1 / 1"),
    );
    let left_footer = fm
        .and_then(|f| f.footer.as_deref())
        .filter(|s| !s.is_empty())
        .map(escape_typst_markup);

    match (left_footer, show_nums) {
        (Some(left), true) => {
            let guard = if suppress_page_one {
                "if counter(page).get().first() > 1 "
            } else {
                ""
            };
            format!(
                "  numbering: none,\n  footer: context {guard}[\n    #set text(size: 8.5pt, fill: rgb(\"#6b7280\"))\n    #line(length: 100%, stroke: 0.45pt + rgb(\"#e5e7eb\"))\n    #v(-0.55em)\n    #grid(columns: (1fr, auto), align: (left, right), [{left}], [#counter(page).display(\"{num_fmt}\", both: true)])\n  ],\n"
            )
        }
        (Some(left), false) => {
            let guard = if suppress_page_one {
                "if counter(page).get().first() > 1 "
            } else {
                ""
            };
            format!(
                "  numbering: none,\n  footer: context {guard}[\n    #set text(size: 8.5pt, fill: rgb(\"#6b7280\"))\n    #line(length: 100%, stroke: 0.45pt + rgb(\"#e5e7eb\"))\n    #v(-0.55em)\n    #align(left, [{left}])\n  ],\n"
            )
        }
        (None, true) if suppress_page_one => format!(
            "  numbering: none,\n  footer: context if counter(page).get().first() > 1 [\n    #set text(size: 9pt, fill: rgb(\"#6b7280\"))\n    #align(center, counter(page).display(\"{num_fmt}\", both: true))\n  ],\n"
        ),
        (None, true) => format!("  numbering: \"{num_fmt}\",\n  number-align: center,\n"),
        (None, false) => "  numbering: none,\n".to_string(),
    }
}

fn format_metadata_line(fm: &FrontMatter) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(a) = &fm.author {
        parts.push(escape_typst_markup(a));
    }
    if let Some(v) = &fm.version {
        parts.push(escape_typst_markup(v));
    }
    if let Some(d) = &fm.date {
        parts.push(escape_typst_markup(d));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("  ·  "))
    }
}

fn render_title_block_typst(fm: &FrontMatter) -> String {
    let title = escape_typst_markup(fm.title.as_deref().unwrap_or_default());
    let mut out = String::new();
    out.push_str("#block(width: 100%, below: 1.2em, [\n");
    out.push_str("  #set par(justify: false)\n");
    out.push_str(&format!(
        "  #std.text(size: 2.05em, weight: \"bold\", fill: rgb(\"#1a1e24\"))[{title}]\n"
    ));
    if let Some(sub) = &fm.subtitle {
        let sub_esc = escape_typst_markup(sub);
        out.push_str("  #v(0.25em)\n");
        out.push_str(&format!(
            "  #std.text(size: 1.12em, fill: rgb(\"#4b5563\"))[{sub_esc}]\n"
        ));
    }
    if let Some(meta) = format_metadata_line(fm) {
        out.push_str("  #v(0.4em)\n");
        out.push_str(&format!(
            "  #std.text(size: 9.2pt, fill: rgb(\"#6b7280\"))[{meta}]\n"
        ));
    }
    out.push_str("  #v(0.35em)\n");
    out.push_str("  #line(length: 100%, stroke: 0.75pt + rgb(\"#e5e7eb\"))\n");
    out.push_str("])\n\n");
    out
}

fn render_title_page_typst(fm: &FrontMatter) -> String {
    let title = escape_typst_markup(fm.title.as_deref().unwrap_or_default());
    let mut out = String::new();
    out.push_str("#v(18%)\n");
    out.push_str("#block(width: 100%, [\n");
    out.push_str("  #set par(justify: false)\n");
    out.push_str("  #line(length: 44pt, stroke: 3pt + rgb(\"#2563eb\"))\n");
    out.push_str("  #v(0.8em)\n");
    out.push_str(&format!(
        "  #std.text(size: 2.35em, weight: \"bold\", fill: rgb(\"#1a1e24\"))[{title}]\n"
    ));
    if let Some(sub) = &fm.subtitle {
        let sub_esc = escape_typst_markup(sub);
        out.push_str("  #v(0.45em)\n");
        out.push_str(&format!(
            "  #std.text(size: 1.2em, fill: rgb(\"#4b5563\"))[{sub_esc}]\n"
        ));
    }
    out.push_str("  #v(1.2em)\n");
    out.push_str("  #line(length: 100%, stroke: 0.75pt + rgb(\"#e5e7eb\"))\n");
    if let Some(meta) = format_metadata_line(fm) {
        out.push_str("  #v(0.6em)\n");
        out.push_str(&format!(
            "  #std.text(size: 10pt, fill: rgb(\"#6b7280\"))[{meta}]\n"
        ));
    }
    out.push_str("])\n");
    out.push_str("#pagebreak()\n\n");
    out
}

fn first_block_is_h1(events: &[Event<'_>]) -> bool {
    for ev in events {
        match ev {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H1,
                ..
            }) => return true,
            Event::Start(
                Tag::Heading { .. }
                | Tag::Paragraph
                | Tag::List(_)
                | Tag::CodeBlock(_)
                | Tag::Table(_)
                | Tag::BlockQuote(_),
            ) => return false,
            _ => {}
        }
    }
    false
}

fn extract_footnotes(events: &[Event<'_>], validate_math: bool) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::FootnoteDefinition(label)) = &events[i] {
            let label = label.to_string();
            i += 1;
            let start = i;
            let mut depth = 1;
            while i < events.len() && depth > 0 {
                match &events[i] {
                    Event::Start(Tag::FootnoteDefinition(_)) => depth += 1,
                    Event::End(TagEnd::FootnoteDefinition) => depth -= 1,
                    _ => {}
                }
                if depth > 0 {
                    i += 1;
                }
            }
            let inner_events = &events[start..i];
            let mut sub = TypstConverter {
                out: String::new(),
                files: HashMap::new(),
                base_dir: None,
                footnotes: HashMap::new(),
                validate_math,
                toc_depth: 3,
                toc_page_break: false,
                skip_single_leading_h1: false,
                auto_toc_after_h1: false,
                seen_first_heading: false,
                in_unoutlined_h1: false,
                list_stack: Vec::new(),
                in_code_block: false,
                code_lang: None,
                code_buf: String::new(),
                in_table: false,
                table_alignments: Vec::new(),
                table_rows: Vec::new(),
                current_row: Vec::new(),
                current_row_is_header: false,
                cell_buf: None,
                in_footnote_def: false,
                in_image: false,
                image_url: String::new(),
                image_alt: String::new(),
                heading_level: None,
                img_counter: 0,
            };
            sub.convert_events(inner_events);
            map.insert(label, sub.out.trim().to_string());
        }
        i += 1;
    }
    map
}

struct ListState {
    ordered: bool,
}

struct TypstConverter {
    out: String,
    files: HashMap<String, Vec<u8>>,
    base_dir: Option<PathBuf>,
    footnotes: HashMap<String, String>,
    validate_math: bool,
    toc_depth: u8,
    toc_page_break: bool,
    skip_single_leading_h1: bool,
    auto_toc_after_h1: bool,
    seen_first_heading: bool,
    in_unoutlined_h1: bool,
    list_stack: Vec<ListState>,
    in_code_block: bool,
    code_lang: Option<String>,
    code_buf: String,
    in_table: bool,
    table_alignments: Vec<Alignment>,
    table_rows: Vec<(bool, Vec<String>)>,
    current_row: Vec<String>,
    current_row_is_header: bool,
    cell_buf: Option<String>,
    in_footnote_def: bool,
    in_image: bool,
    image_url: String,
    image_alt: String,
    heading_level: Option<usize>,
    img_counter: usize,
}

impl TypstConverter {
    fn target(&mut self) -> &mut String {
        if let Some(cell) = self.cell_buf.as_mut() {
            cell
        } else {
            &mut self.out
        }
    }

    fn list_cont_indent(&self) -> String {
        "  ".repeat(self.list_stack.len())
    }

    fn ensure_list_continuation_indent(&mut self) {
        if !self.list_stack.is_empty() && self.cell_buf.is_none() && self.out.ends_with('\n') {
            let indent = self.list_cont_indent();
            self.out.push_str(&indent);
        }
    }

    fn emit_toc(&mut self) {
        let depth = self.toc_depth.clamp(1, 6);
        let after = if self.toc_page_break {
            "#pagebreak(weak: true)\n\n"
        } else {
            "#v(0.6em)\n#line(length: 100%, stroke: 0.5pt + rgb(\"#edf0f4\"))\n#v(0.6em)\n\n"
        };
        self.out.push_str(&format!(
            "\n#block(above: 0.6em, below: 0.6em, width: 100%, [\n  #std.outline(\n    title: std.text(size: 1.05em, weight: \"semibold\", fill: rgb(\"#4b5563\"), \"Table of Contents\"),\n    depth: {depth},\n    indent: 1.2em,\n  )\n])\n{after}"
        ));
    }

    fn convert_events(&mut self, events: &[Event<'_>]) {
        let mut i = 0;
        while i < events.len() {
            let event = &events[i];
            if self.in_footnote_def {
                if matches!(event, Event::End(TagEnd::FootnoteDefinition)) {
                    self.in_footnote_def = false;
                }
                i += 1;
                continue;
            }

            if self.in_image {
                match event {
                    Event::Text(t) | Event::Code(t) => self.image_alt.push_str(t),
                    Event::End(TagEnd::Image) => {
                        self.in_image = false;
                        self.emit_image();
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }

            if self.in_code_block {
                match event {
                    Event::Text(t) => self.code_buf.push_str(t),
                    Event::End(TagEnd::CodeBlock) => {
                        self.in_code_block = false;
                        let code = self.code_buf.trim_end_matches('\n');
                        let is_mermaid = self
                            .code_lang
                            .as_deref()
                            .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"));

                        let in_list = !self.list_stack.is_empty() && self.cell_buf.is_none();
                        let cont_indent = if in_list {
                            self.list_cont_indent()
                        } else {
                            String::new()
                        };
                        let trailing = if in_list { "\n" } else { "\n\n" };
                        if is_mermaid && let Ok(svg) = render_mermaid_to_svg(code, false) {
                            let vpath = format!("assets/mermaid_{}.svg", self.img_counter);
                            self.img_counter += 1;
                            let img_call = if let Some((w_px, h_px)) = svg_logical_size(&svg) {
                                // Match ~10.5pt prose scale (~0.72 pt per CSS px), clamped to
                                // page content width & height so small diagrams aren't blown up
                                // and tall state/ER diagrams never clip off an A4/Letter page.
                                let nat_w = w_px * 0.72;
                                let nat_h = h_px * 0.72;
                                let scale = (430.0 / nat_w).min(520.0 / nat_h).min(1.0);
                                let draw_w = (nat_w * scale).max(24.0);
                                format!("image(\"{vpath}\", width: {draw_w:.1}pt)")
                            } else {
                                format!("image(\"{vpath}\", width: 92%)")
                            };
                            self.files.insert(vpath, svg.into_bytes());
                            self.target().push_str(&format!(
                                "\n{cont_indent}#std.align(center, block(above: 0.9em, below: 0.9em, {img_call})){trailing}"
                            ));
                        } else {
                            let escaped = escape_typst_string(code);
                            let snippet = match &self.code_lang {
                                Some(lang) if !lang.is_empty() => format!(
                                    "\n{cont_indent}#raw(block: true, lang: \"{}\", \"{}\"){trailing}",
                                    escape_typst_string(lang),
                                    escaped
                                ),
                                _ => format!("\n{cont_indent}#raw(block: true, \"{escaped}\"){trailing}"),
                            };
                            self.target().push_str(&snippet);
                        }
                        self.code_buf.clear();
                        self.code_lang = None;
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }

            // Detect standalone `[TOC]` / `[[_TOC_]]` paragraph and replace with Typst `#std.outline`.
            if self.list_stack.is_empty()
                && !self.in_table
                && let Some(end_idx) = is_toc_paragraph_at(events, i)
            {
                self.emit_toc();
                i = end_idx + 1;
                continue;
            }

            match event {
                Event::Start(tag) => self.start_tag(tag),
                Event::End(tag_end) => self.end_tag(tag_end),
                Event::Text(text) => {
                    self.ensure_list_continuation_indent();
                    let escaped = escape_typst_markup(text);
                    self.target().push_str(&escaped);
                }
                Event::Code(code) => {
                    self.ensure_list_continuation_indent();
                    let escaped = escape_typst_string(code);
                    self.target().push_str(&format!("#raw(\"{escaped}\")"));
                }
                Event::InlineMath(latex) => {
                    self.ensure_list_continuation_indent();
                    let snippet = self.render_math_snippet(latex, false);
                    self.target().push_str(&snippet);
                }
                Event::DisplayMath(latex) => {
                    let snippet = self.render_math_snippet(latex, true);
                    self.target().push_str(&snippet);
                }
                Event::SoftBreak => {
                    if self.list_stack.is_empty() || !self.target().ends_with('\n') {
                        self.target().push(' ');
                    }
                }
                Event::HardBreak => {
                    let indent = if !self.list_stack.is_empty() && self.cell_buf.is_none() {
                        self.list_cont_indent()
                    } else {
                        String::new()
                    };
                    self.target().push_str(&format!(" \\\n{indent}"));
                }
                Event::Rule => {
                    self.target()
                        .push_str("\n#v(4pt)\n#line(length: 100%, stroke: 0.75pt + rgb(\"#e5e7eb\"))\n#v(4pt)\n\n");
                }
                Event::TaskListMarker(checked) => {
                    if *checked {
                        self.target()
                            .push_str("#std.text(fill: rgb(\"#2563eb\"))[☑] ");
                    } else {
                        self.target()
                            .push_str("#std.text(fill: rgb(\"#6b7280\"))[☐] ");
                    }
                }
                Event::FootnoteReference(label) => {
                    if let Some(body) = self.footnotes.get(label.as_ref()).cloned() {
                        self.target().push_str(&format!("#footnote[{body}]"));
                    } else {
                        self.target()
                            .push_str(&format!("#super[{}]", escape_typst_markup(label)));
                    }
                }
                Event::Html(html) | Event::InlineHtml(html) => {
                    let escaped = escape_typst_markup(html);
                    self.target().push_str(&escaped);
                }
            }
            i += 1;
        }
    }

    fn start_tag(&mut self, tag: &Tag<'_>) {
        match tag {
            Tag::Paragraph => {}
            Tag::Heading { level, .. } => {
                let n = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                let is_first = !self.seen_first_heading;
                self.seen_first_heading = true;
                self.heading_level = Some(n);
                if is_first && n == 1 && self.skip_single_leading_h1 {
                    self.in_unoutlined_h1 = true;
                    self.target()
                        .push_str("\n#heading(level: 1, outlined: false, numbering: none)[");
                } else {
                    let hashes = "=".repeat(n);
                    self.target().push_str(&format!("\n{hashes} "));
                }
            }
            Tag::BlockQuote(_) => {
                self.target().push_str(
                    "\n#block(width: 100%, inset: (left: 11pt, y: 4pt), stroke: (left: 2.5pt + rgb(\"#d0d7de\")), std.text(fill: rgb(\"#57606a\"))[\n",
                );
            }
            Tag::CodeBlock(kind) => {
                self.in_code_block = true;
                self.code_buf.clear();
                self.code_lang = match kind {
                    CodeBlockKind::Fenced(lang) => {
                        let first = lang.split_whitespace().next().unwrap_or("");
                        if first.is_empty() {
                            None
                        } else {
                            Some(first.to_string())
                        }
                    }
                    CodeBlockKind::Indented => None,
                };
            }
            Tag::List(first_num) => {
                if !self.target().ends_with('\n') {
                    self.target().push('\n');
                }
                if self.list_stack.is_empty() && !self.target().ends_with("\n\n") {
                    self.target().push('\n');
                }
                self.list_stack.push(ListState {
                    ordered: first_num.is_some(),
                });
            }
            Tag::Item => {
                if !self.target().ends_with('\n') {
                    self.target().push('\n');
                }
                let depth = self.list_stack.len().saturating_sub(1);
                let ordered = self
                    .list_stack
                    .last()
                    .map(|l| l.ordered)
                    .unwrap_or(false);
                let indent = "  ".repeat(depth);
                let marker = if ordered { "+ " } else { "- " };
                self.target().push_str(&format!("{indent}{marker}"));
            }
            Tag::Strong => {
                self.ensure_list_continuation_indent();
                self.target().push_str("#strong[");
            }
            Tag::Emphasis => {
                self.ensure_list_continuation_indent();
                self.target().push_str("#emph[");
            }
            Tag::Strikethrough => {
                self.ensure_list_continuation_indent();
                self.target().push_str("#strike[");
            }
            Tag::Link { dest_url, .. } => {
                self.ensure_list_continuation_indent();
                let url = escape_typst_string(dest_url);
                self.target().push_str(&format!("#link(\"{url}\")["));
            }
            Tag::Image { dest_url, .. } => {
                self.in_image = true;
                self.image_url = dest_url.to_string();
                self.image_alt.clear();
            }
            Tag::Table(aligns) => {
                self.in_table = true;
                self.table_alignments = aligns.clone();
                self.table_rows.clear();
            }
            Tag::TableHead => {
                self.current_row.clear();
                self.current_row_is_header = true;
            }
            Tag::TableRow => {
                self.current_row.clear();
                self.current_row_is_header = false;
            }
            Tag::TableCell => {
                self.cell_buf = Some(String::new());
            }
            Tag::FootnoteDefinition(_) => {
                self.in_footnote_def = true;
            }
            _ => {}
        }
    }

    fn end_tag(&mut self, tag_end: &TagEnd) {
        match tag_end {
            TagEnd::Paragraph => {
                if self.list_stack.is_empty() {
                    self.target().push_str("\n\n");
                } else {
                    self.target().push('\n');
                }
            }
            TagEnd::Heading(_) => {
                self.heading_level = None;
                if self.in_unoutlined_h1 {
                    self.in_unoutlined_h1 = false;
                    self.target().push_str("]\n\n");
                    if self.auto_toc_after_h1 {
                        self.auto_toc_after_h1 = false;
                        self.emit_toc();
                    }
                } else {
                    self.target().push_str("\n\n");
                }
            }
            TagEnd::BlockQuote(_) => {
                self.target().push_str("\n])\n\n");
            }
            TagEnd::List(_) => {
                self.list_stack.pop();
                if self.list_stack.is_empty() {
                    self.target().push('\n');
                }
            }
            TagEnd::Item => {
                if !self.target().ends_with('\n') {
                    self.target().push('\n');
                }
            }
            TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                self.target().push(']');
            }
            TagEnd::TableCell => {
                if let Some(cell) = self.cell_buf.take() {
                    self.current_row.push(cell.trim().to_string());
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if !self.current_row.is_empty() {
                    let row = std::mem::take(&mut self.current_row);
                    self.table_rows.push((self.current_row_is_header, row));
                }
            }
            TagEnd::Table => {
                self.in_table = false;
                self.emit_table();
            }
            _ => {}
        }
    }

    fn render_math_snippet(&self, latex: &str, display: bool) -> String {
        let trimmed = latex.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let converted = latex_to_typst(trimmed).map_err(|e| e.to_string());
        let valid = match &converted {
            Ok(typst_math) => {
                if self.validate_math {
                    MathEngine::global()
                        .render_typst_math(
                            typst_math,
                            MathRenderOptions {
                                display_mode: display,
                                scale_factor: 1.0,
                                ..Default::default()
                            },
                        )
                        .is_ok()
                } else {
                    true
                }
            }
            Err(_) => false,
        };

        let in_list = !self.list_stack.is_empty() && self.cell_buf.is_none();
        let cont_indent = if in_list {
            self.list_cont_indent()
        } else {
            String::new()
        };
        let trailing = if in_list { "\n" } else { "\n\n" };

        if valid && let Ok(typst_math) = converted {
            if display {
                format!("\n{cont_indent}$ {} ${trailing}", typst_math.trim())
            } else {
                format!("${}$", typst_math.trim())
            }
        } else {
            let escaped = escape_typst_string(trimmed);
            if display {
                format!(
                    "\n{cont_indent}#block(fill: rgb(\"#fef2f2\"), stroke: 0.5pt + rgb(\"#fca5a5\"), inset: 8pt, radius: 4pt, std.text(fill: rgb(\"#dc2626\"), raw(\"{escaped}\"))){trailing}"
                )
            } else {
                format!("#std.text(fill: rgb(\"#dc2626\"), raw(\"{escaped}\"))")
            }
        }
    }

    fn emit_table(&mut self) {
        let col_count = self
            .table_rows
            .iter()
            .map(|(_, r)| r.len())
            .max()
            .unwrap_or(0)
            .max(self.table_alignments.len());
        if col_count == 0 {
            return;
        }
        let align_tuple: Vec<&'static str> = (0..col_count)
            .map(|i| match self.table_alignments.get(i).copied() {
                Some(Alignment::Left) => "left",
                Some(Alignment::Center) => "center",
                Some(Alignment::Right) => "right",
                _ => "left",
            })
            .collect();

        let mut s = format!(
            "\n#table(\n  columns: {col_count},\n  align: ({}),\n  inset: 7pt,\n  stroke: 0.5pt + rgb(\"#e5e7eb\"),\n  fill: (_, y) => if y == 0 {{ rgb(\"#f3f5f8\") }},\n",
            align_tuple.join(", ")
        );
        for (is_header, row) in &self.table_rows {
            for ci in 0..col_count {
                let cell = row.get(ci).map(|c| c.as_str()).unwrap_or("");
                if *is_header {
                    s.push_str(&format!("  [#strong[{cell}]],\n"));
                } else {
                    s.push_str(&format!("  [{cell}],\n"));
                }
            }
        }
        s.push_str(")\n\n");
        self.out.push_str(&s);
        self.table_rows.clear();
        self.table_alignments.clear();
    }

    fn emit_image(&mut self) {
        let url = self.image_url.trim().to_string();
        let alt = self.image_alt.trim().to_string();

        if !url.starts_with("http://") && !url.starts_with("https://") {
            let resolved = {
                let p = PathBuf::from(&url);
                if p.is_absolute() {
                    p
                } else if let Some(dir) = &self.base_dir {
                    dir.join(p)
                } else {
                    p
                }
            };
            if let Ok(bytes) = fs::read(&resolved) {
                let ext = resolved
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png")
                    .to_lowercase();
                let vpath = format!("assets/img_{}.{ext}", self.img_counter);
                self.img_counter += 1;
                self.files.insert(vpath.clone(), bytes);

                let snippet = if alt.is_empty() {
                    format!("\n#std.align(center, image(\"{vpath}\", width: 85%))\n\n")
                } else {
                    format!(
                        "\n#figure(image(\"{vpath}\", width: 85%), caption: [{}])\n\n",
                        escape_typst_markup(&alt)
                    )
                };
                self.target().push_str(&snippet);
                return;
            }
        }

        // Graceful fallback for remote or missing images.
        let label = if alt.is_empty() { url } else { alt };
        self.target().push_str(&format!(
            "#emph[[Image: {}]]",
            escape_typst_markup(&label)
        ));
    }
}

/// If `events[start]` is a standalone paragraph whose entire text is `[TOC]` or `[[_TOC_]]`,
/// returns the index of the matching `Event::End(TagEnd::Paragraph)`.
fn is_toc_paragraph_at(events: &[Event<'_>], start: usize) -> Option<usize> {
    if !matches!(events.get(start), Some(Event::Start(Tag::Paragraph))) {
        return None;
    }
    let mut text = String::new();
    let mut i = start + 1;
    while i < events.len() {
        match &events[i] {
            Event::Text(t) => text.push_str(t),
            Event::End(TagEnd::Paragraph) => {
                let trimmed = text.trim();
                if trimmed.eq_ignore_ascii_case("[toc]")
                    || trimmed.eq_ignore_ascii_case("[[_toc_]]")
                {
                    return Some(i);
                }
                return None;
            }
            _ => return None,
        }
        i += 1;
    }
    None
}

fn document_has_toc_marker(events: &[Event<'_>]) -> bool {
    (0..events.len()).any(|i| is_toc_paragraph_at(events, i).is_some())
}

fn has_single_leading_h1(events: &[Event<'_>]) -> bool {
    let mut h1_count = 0usize;
    let mut first_heading_level: Option<HeadingLevel> = None;
    for event in events {
        if let Event::Start(Tag::Heading { level, .. }) = event {
            if first_heading_level.is_none() {
                first_heading_level = Some(*level);
            }
            if *level == HeadingLevel::H1 {
                h1_count += 1;
            }
        }
    }
    h1_count == 1 && first_heading_level == Some(HeadingLevel::H1)
}

/// Escapes plain prose text for Typst markup mode so arbitrary Markdown characters
/// never trigger unintended Typst syntax.
fn escape_typst_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\\' | '#' | '$' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '@' | '~' | '/' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Escapes text for use inside a double-quoted Typst string literal `"..."`.
fn escape_typst_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out
}
