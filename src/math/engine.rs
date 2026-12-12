use std::fmt;
use std::sync::{Arc, OnceLock};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::{LazyHash, Scalar};
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_render::RenderOptions;

/// Typst prelude providing the helper functions emitted by `mitex::convert_math`.
pub const MITEX_TYPST_PRELUDE: &str = r#"
#let zws = sym.zws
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
        let scale = opts.scale_factor.clamp(1.0, 4.0);
        // Typst uses typographic points (1pt = 4/3 CSS px). Using 0.75 keeps visual
        // x-height well matched with GPUI's px-sized Open Sans body text.
        let font_size_pt = (opts.font_size_px * 0.80).clamp(6.0, 96.0);
        let (r, g, b) = opts.color_rgb;
        let margin = if opts.display_mode { "4pt" } else { "1.5pt" };

        // In Typst, `$ expr $` (with spaces) triggers block/display math, while
        // `$expr$` (no leading/trailing spaces) triggers inline math.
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
        let document = compiled.output.map_err(|errors| {
            let msg = errors
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            MathError::TypstCompile(msg)
        })?;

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
