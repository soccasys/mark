use std::fmt;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::{LazyHash, Scalar};
use typst::{Library, LibraryExt, World, WorldExt};
use typst_layout::PagedDocument;
use typst_render::RenderOptions;

/// Typst prelude providing the helper functions emitted by `mitex::convert_math`.
pub const MITEX_TYPST_PRELUDE: &str = r#"
#let zws = sym.zws
#let diff = sym.partial
#let negthinspace = h(-1em / 6)
#let negmedspace = h(-2em / 9)
#let negthickspace = h(-5em / 18)
#let pmod(m) = $#math.quad (#math.op("mod") #m)$
#let bmod = math.op("mod")
#let pod(m) = $#math.quad (#m)$
#let mitexsqrt(..args) = if args.pos().len() == 1 { math.sqrt(args.pos().at(0)) } else { math.root(args.pos().at(0), args.pos().at(1)) }
#let mitexdisplay(body) = math.display(body)
#let mitexinline(body) = math.inline(body)
#let mitexscript(body) = math.script(body)
#let mitexsscript(body) = math.sscript(body)
#let mitexscriptscript(body) = math.sscript(body)
#let mitexbold(body) = math.bold(body)
#let mitexmathbf(body) = math.bold(math.upright(body))
#let mitexupright(body) = math.upright(body)
#let mitexitalic(body) = math.italic(body)
#let mitexsans(body) = math.sans(body)
#let mitexmono(body) = math.mono(body)
#let mitexfrak(body) = math.frak(body)
#let mitexbb(body) = math.bb(body)
#let mitexcal(body) = math.cal(body)
#let mitexover(body, over) = math.accent(body, over)
#let mitexunder(body, under) = math.underline(body)
#let mitexoverbrace(body, ..args) = math.overbrace(body, ..args)
#let mitexunderbrace(body, ..args) = math.underbrace(body, ..args)
#let mitexoverbracket(body, ..args) = math.overbracket(body, ..args)
#let mitexunderbracket(body, ..args) = math.underbracket(body, ..args)
#let mitexstack(top, bottom) = math.attach(bottom, t: top)
#let mitexcolor(c, body) = body
#let mitexleft(delim) = delim
#let mitexright(delim) = delim
#let mitexmiddle(delim) = delim
#let mitexlim = math.limits(math.op("lim"))
#let mitexlabel(..args) = none
#let mitexref(name) = [#name]
#let mitexcite(name) = [#name]
#let mitexcaption(body) = [#body]
#let mitexarray(..args) = math.mat(delim: none, ..args)
#let operatorname(name) = math.op(name)
#let text(body) = [#body]
#let textmath(body) = [#body]
#let textrm(body) = [#body]
#let textbf(body) = strong([#body])
#let textit(body) = emph([#body])
#let textsf(body) = math.sans([#body])
#let texttt(body) = math.mono([#body])
#let mbox(body) = [#body]
#let hbox(body) = [#body]
#let binom(n, k) = math.binom(n, k)
#let tfrac(a, b) = math.inline(math.frac(a, b))
#let dfrac(a, b) = math.display(math.frac(a, b))
#let cfrac(a, b) = math.display(math.frac(a, b))
#let pmatrix(..args) = math.mat(delim: "(", ..args)
#let bmatrix(..args) = math.mat(delim: "[", ..args)
#let Bmatrix(..args) = math.mat(delim: "{", ..args)
#let vmatrix(..args) = math.mat(delim: "|", ..args)
#let Vmatrix(..args) = math.mat(delim: "||", ..args)
#let matrix(..args) = math.mat(delim: none, ..args)
#let smallmatrix(..args) = math.mat(delim: none, ..args)
#let cases(..args) = math.cases(..args)
#let aligned(..args) = args.pos().join(linebreak())
#let align(..args) = args.pos().join(linebreak())
#let gathered(..args) = args.pos().join(linebreak())
#let gather(..args) = args.pos().join(linebreak())
#let split(..args) = args.pos().join(linebreak())
"#;

#[derive(Debug, Clone, Copy)]
pub struct MathRenderOptions {
    /// Font size in logical pixels (roughly 1px = 0.75pt; converted cleanly for Typst).
    pub font_size_px: f32,
    /// Foreground color as `(r, g, b)`.
    pub color_rgb: (u8, u8, u8),
    /// Window scale factor for crisp HiDPI rasterization (e.g. `1.0`, `2.0`).
    pub scale_factor: f32,
    /// `true` for display math (`$$...$$`), `false` for inline math (`$...$`).
    pub display_mode: bool,
}

impl Default for MathRenderOptions {
    fn default() -> Self {
        Self {
            font_size_px: 16.0,
            color_rgb: (30, 30, 35),
            scale_factor: 2.0,
            display_mode: true,
        }
    }
}

/// Rasterized LaTeX equation ready for display or conversion into a GPUI `RenderImage`.
#[derive(Debug, Clone)]
pub struct RenderedMath {
    pub width_px: u32,
    pub height_px: u32,
    pub logical_width: f32,
    pub logical_height: f32,
    /// Premultiplied RGBA8 pixels (`width_px * height_px * 4` bytes) from `tiny-skia`.
    pub rgba_premultiplied: Vec<u8>,
}

/// Structured error diagnostic returned when converting or compiling a LaTeX math expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MathDiagnostic {
    /// Human-readable error description (e.g. `"unknown variable: frca"`).
    pub message: String,
    /// Optional byte range inside the raw LaTeX string where the error was localized.
    pub latex_span: Option<Range<usize>>,
    /// Optional offending snippet from the generated Typst expression.
    pub typst_snippet: Option<String>,
}

impl fmt::Display for MathDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for MathDiagnostic {}

#[derive(Debug, Clone)]
pub enum MathError {
    EmptyInput,
    MitexConversion(String),
    TypstCompile(String),
    NoPagesProduced,
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => write!(f, "Empty math expression"),
            Self::MitexConversion(msg) => write!(f, "LaTeX parse error: {msg}"),
            Self::TypstCompile(msg) => write!(f, "Math layout error: {msg}"),
            Self::NoPagesProduced => write!(f, "Typst produced no output pages"),
        }
    }
}

impl std::error::Error for MathError {}

/// Converts LaTeX math source into Typst math source using `mitex`.
pub fn latex_to_typst(latex: &str) -> Result<String, MathError> {
    let trimmed = latex.trim();
    if trimmed.is_empty() {
        return Err(MathError::EmptyInput);
    }
    mitex::convert_math(trimmed, None).map_err(MathError::MitexConversion)
}

/// Reusable pure-Rust LaTeX -> Typst -> RGBA raster engine.
///
/// Fonts (`typst-assets`, including New Computer Modern Math) and the Typst standard
/// library are initialized once and shared across all equation renders.
pub struct MathEngine {
    library: Arc<LazyHash<Library>>,
    book: Arc<LazyHash<FontBook>>,
    fonts: Arc<Vec<Font>>,
}

static GLOBAL_ENGINE: OnceLock<MathEngine> = OnceLock::new();

impl MathEngine {
    pub fn global() -> &'static Self {
        GLOBAL_ENGINE.get_or_init(Self::new)
    }

    pub fn new() -> Self {
        let mut fonts = Vec::new();
        for data in typst_assets::fonts() {
            let bytes = Bytes::new(data);
            for font in Font::iter(bytes) {
                fonts.push(font);
            }
        }
        let book = FontBook::from_fonts(&fonts);
        let library = Library::default();
        Self {
            library: Arc::new(LazyHash::new(library)),
            book: Arc::new(LazyHash::new(book)),
            fonts: Arc::new(fonts),
        }
    }

    /// Validates a LaTeX math expression through `mitex` + `typst::compile` without rasterizing
    /// pixels, returning a structured `MathDiagnostic` with best-effort LaTeX span localization.
    pub fn validate_latex(&self, latex: &str, display_mode: bool) -> Result<(), MathDiagnostic> {
        self.compile_latex_document(
            latex,
            MathRenderOptions {
                display_mode,
                ..Default::default()
            },
        )
        .map(|_| ())
    }

    /// Renders a LaTeX math string into a crisp premultiplied-RGBA bitmap, returning a
    /// structured `MathDiagnostic` with best-effort LaTeX error localization on failure.
    pub fn render_latex_diagnosed(
        &self,
        latex: &str,
        opts: MathRenderOptions,
    ) -> Result<RenderedMath, MathDiagnostic> {
        let document = self.compile_latex_document(latex, opts)?;
        let scale = opts.scale_factor.clamp(1.0, 4.0);
        let page = document.pages().first().ok_or_else(|| MathDiagnostic {
            message: "Typst produced no output pages".to_string(),
            latex_span: None,
            typst_snippet: None,
        })?;
        let pixel_per_pt = (4.0_f64 / 3.0_f64) * (scale as f64);
        let render_opts = RenderOptions {
            pixel_per_pt: Scalar::new(pixel_per_pt),
            render_bleed: false,
        };
        let pixmap = typst_render::render(page, &render_opts);
        let width_px = pixmap.width();
        let height_px = pixmap.height();
        let logical_width = width_px as f32 / scale;
        let logical_height = height_px as f32 / scale;

        Ok(RenderedMath {
            width_px,
            height_px,
            logical_width,
            logical_height,
            rgba_premultiplied: pixmap.take(),
        })
    }

    fn compile_latex_document(
        &self,
        latex: &str,
        opts: MathRenderOptions,
    ) -> Result<PagedDocument, MathDiagnostic> {
        let trimmed = latex.trim();
        if trimmed.is_empty() {
            return Err(MathDiagnostic {
                message: "Empty math expression".to_string(),
                latex_span: None,
                typst_snippet: None,
            });
        }
        let typst_math = mitex::convert_math(trimmed, None).map_err(|msg| {
            let latex_span = localize_latex_error(latex, &msg, None);
            MathDiagnostic {
                message: format!("LaTeX parse error: {msg}"),
                latex_span,
                typst_snippet: None,
            }
        })?;
        self.compile_typst_document(&typst_math, Some(latex), opts)
    }

    fn compile_typst_document(
        &self,
        typst_math: &str,
        raw_latex: Option<&str>,
        opts: MathRenderOptions,
    ) -> Result<PagedDocument, MathDiagnostic> {
        let font_size_pt = (opts.font_size_px * 0.80).clamp(6.0, 96.0);
        let (r, g, b) = opts.color_rgb;
        let margin = if opts.display_mode { "4pt" } else { "1.5pt" };

        let equation = if opts.display_mode {
            format!("$ {} $", typst_math.trim())
        } else {
            format!("${}$", typst_math.trim())
        };

        let document_src = format!(
            "#set page(width: auto, height: auto, margin: {margin}, fill: none)\n\
             #set text(size: {font_size_pt:.2}pt, fill: rgb(\"#{r:02x}{g:02x}{b:02x}\"))\n\
             {MITEX_TYPST_PRELUDE}\n\
             {equation}\n"
        );

        let source = Source::detached(document_src);
        let world = EphemeralMathWorld {
            library: Arc::clone(&self.library),
            book: Arc::clone(&self.book),
            fonts: Arc::clone(&self.fonts),
            source,
        };

        let compiled = typst::compile::<PagedDocument>(&world);
        compiled.output.map_err(|errors| {
            let mut messages = Vec::new();
            let mut first_snippet: Option<String> = None;
            let mut first_msg = String::new();
            for e in errors {
                let m = e.message.to_string();
                if first_msg.is_empty() {
                    first_msg = m.clone();
                }
                if first_snippet.is_none()
                    && let Some(range) = world.range(e.span)
                    && let Some(slice) = world.source.text().get(range)
                {
                    let trimmed_slice = slice.trim();
                    if !trimmed_slice.is_empty() {
                        first_snippet = Some(trimmed_slice.to_string());
                    }
                }
                messages.push(m);
            }
            let combined = messages.join("; ");
            let latex_span = raw_latex
                .and_then(|src| localize_latex_error(src, &first_msg, first_snippet.as_deref()));
            MathDiagnostic {
                message: combined,
                latex_span,
                typst_snippet: first_snippet,
            }
        })
    }

    /// Renders a LaTeX math string into a crisp premultiplied-RGBA bitmap.
    pub fn render_latex(
        &self,
        latex: &str,
        opts: MathRenderOptions,
    ) -> Result<RenderedMath, MathError> {
        let typst_math = latex_to_typst(latex)?;
        self.render_typst_math(&typst_math, opts)
    }

    /// Renders already-converted Typst math source into a premultiplied-RGBA bitmap.
    pub fn render_typst_math(
        &self,
        typst_math: &str,
        opts: MathRenderOptions,
    ) -> Result<RenderedMath, MathError> {
        let document = self
            .compile_typst_document(typst_math, None, opts)
            .map_err(|d| MathError::TypstCompile(d.message))?;
        let scale = opts.scale_factor.clamp(1.0, 4.0);
        let page = document.pages().first().ok_or(MathError::NoPagesProduced)?;
        // 1pt = 4/3 logical px, times HiDPI scale factor.
        let pixel_per_pt = (4.0_f64 / 3.0_f64) * (scale as f64);
        let render_opts = RenderOptions {
            pixel_per_pt: Scalar::new(pixel_per_pt),
            render_bleed: false,
        };
        let pixmap = typst_render::render(page, &render_opts);
        let width_px = pixmap.width();
        let height_px = pixmap.height();
        let logical_width = width_px as f32 / scale;
        let logical_height = height_px as f32 / scale;

        Ok(RenderedMath {
            width_px,
            height_px,
            logical_width,
            logical_height,
            rgba_premultiplied: pixmap.take(),
        })
    }
}

/// Best-effort localization of a LaTeX / Typst math error back to a byte range in `latex`.
/// Returns `None` rather than guessing if no high-confidence match exists.
pub fn localize_latex_error(
    latex: &str,
    error_msg: &str,
    typst_snippet: Option<&str>,
) -> Option<Range<usize>> {
    // 1. Check unbalanced `{` / `}` in LaTeX (skipping escaped `\{` and `\}`).
    if let Some(span) = find_unbalanced_braces(latex) {
        return Some(span);
    }

    // 2. Check unbalanced `\left` / `\right`.
    if let Some(span) = find_unbalanced_left_right(latex) {
        return Some(span);
    }

    // 3. Typst `unknown variable: <ident>` -> search `\ident` macro first, then word `ident`.
    if let Some(rest) = error_msg.strip_prefix("unknown variable: ") {
        let ident = rest
            .trim()
            .trim_matches(|c| c == '`' || c == '"' || c == '\'');
        if !ident.is_empty() {
            let macro_pat = format!("\\{ident}");
            if let Some(span) = find_latex_command(latex, &macro_pat) {
                return Some(span);
            }
            if let Some(span) = find_word_token(latex, ident) {
                return Some(span);
            }
        }
    }

    // 3b. MiTeX `unknown command: \foo` or `unknown environment: foo`.
    if let Some(idx) = error_msg.find("unknown command: ") {
        let cmd = error_msg[idx + "unknown command: ".len()..]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '`' || c == '"' || c == '\'' || c == ',' || c == ';');
        if !cmd.is_empty()
            && let Some(span) = find_latex_command(latex, cmd)
        {
            return Some(span);
        }
    }
    if let Some(idx) = error_msg.find("unknown environment: ") {
        let env = error_msg[idx + "unknown environment: ".len()..]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '`' || c == '"' || c == '\'' || c == ',' || c == ';');
        if !env.is_empty()
            && let Some(pos) = latex.find(env)
        {
            return Some(pos..(pos + env.len()));
        }
    }

    // 4. Typst invalid escape sequence (e.g. `\_` inside `\text{...}`) -> locate `\_` or quoted escape.
    if error_msg.contains("escape") {
        if let Some(snippet) = typst_snippet
            && let Some(pos) = latex.find(snippet)
        {
            return Some(pos..(pos + snippet.len()));
        }
        if let Some(pos) = latex.find("\\_") {
            return Some(pos..(pos + 2));
        }
    }

    // 5. Try matching the Typst error snippet directly if it appears verbatim in `latex`.
    if let Some(snippet) = typst_snippet {
        let cleaned = snippet.trim_matches('"').trim();
        if cleaned.len() >= 2 {
            // Try as LaTeX macro `\snippet` first (if identifier-like).
            if cleaned.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                let macro_pat = format!("\\{cleaned}");
                if let Some(span) = find_latex_command(latex, &macro_pat) {
                    return Some(span);
                }
            }
            if let Some(pos) = latex.find(cleaned) {
                return Some(pos..(pos + cleaned.len()));
            }
        } else if cleaned.len() == 1 {
            // Single-char snippet (e.g. `^` or `_`): only highlight if unique in `latex`.
            let matches: Vec<usize> = latex.match_indices(cleaned).map(|(i, _)| i).collect();
            if matches.len() == 1 {
                return Some(matches[0]..(matches[0] + 1));
            }
        }
    }

    None
}

fn find_unbalanced_braces(latex: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        match bytes[i] {
            b'{' => stack.push(i),
            b'}' if stack.pop().is_none() => return Some(i..(i + 1)),
            _ => {}
        }
        i += 1;
    }
    stack.last().map(|&open| open..(open + 1))
}

fn find_unbalanced_left_right(latex: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut stack: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            match &latex[start..i] {
                "\\left" => stack.push(start..i),
                "\\right" if stack.pop().is_none() => return Some(start..i),
                _ => {}
            }
        } else {
            i += 1;
        }
    }
    stack.last().cloned()
}

fn find_latex_command(latex: &str, cmd: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut search = 0;
    while let Some(rel) = latex[search..].find(cmd) {
        let pos = search + rel;
        let end = pos + cmd.len();
        let next_is_alpha = bytes.get(end).is_some_and(u8::is_ascii_alphabetic);
        if !next_is_alpha {
            return Some(pos..end);
        }
        search = end;
    }
    None
}

fn find_word_token(latex: &str, ident: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut search = 0;
    while let Some(rel) = latex[search..].find(ident) {
        let pos = search + rel;
        let end = pos + ident.len();
        let prev_is_word = pos > 0 && bytes[pos - 1].is_ascii_alphanumeric();
        let next_is_word = bytes.get(end).is_some_and(u8::is_ascii_alphanumeric);
        if !prev_is_word && !next_is_word {
            return Some(pos..end);
        }
        search = end;
    }
    None
}

impl Default for MathEngine {
    fn default() -> Self {
        Self::new()
    }
}

struct EphemeralMathWorld {
    library: Arc<LazyHash<Library>>,
    book: Arc<LazyHash<FontBook>>,
    fonts: Arc<Vec<Font>>,
    source: Source,
}

impl World for EphemeralMathWorld {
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
        Err(FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}
