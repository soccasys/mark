# Architecture (How)

## 1. High-Level Layered Architecture

Mark is structured into four strictly layered modules so that all core logic—text editing, undo/redo, Markdown parsing, syntax projection, and LaTeX typesetting—is completely independent of GPUI and directly unit-testable without a display server or GPU.

```text
┌──────────────────────────────────────────────────────────────────────┐
│                         UI Layer (src/ui/)                           │
│  MarkWorkspace (GPUI View + EntityInputHandler + Keybindings + Chrome)│
│  MarkdownEditorElement (Custom GPUI Element: Layout, Paint, HitTest) │
│  Theme (Light/Dark MarkText Palettes)  ·  Fonts (Bundled Open Sans)  │
└───────────────────┬─────────────────────┬────────────────────────────┘
                    │                     │
      ┌─────────────▼─────────────┐  ┌────▼──────────────────────────┐
      │   Markdown Layer          │  │   Math Layer (src/math/)      │
      │   (src/markdown/)         │  │                               │
      │  • parser.rs              │  │  • engine.rs                  │
      │    pulldown-cmark ->      │  │    LaTeX -> mitex -> Typst -> │
      │    zero-gap VisualBlocks  │  │    typst-render -> RGBA       │
      │  • projection.rs          │  │  • cache.rs                   │
      │    contextual syntax      │  │    Bounded LRU MathCache      │
      │    hiding & byte mapping  │  └───────────────────────────────┘
      │  • links.rs               │
      │    local .md & #section   │
      │  • table.rs               │
      │    in-grid WYSIWYG tables │
      │  • frontmatter.rs         │
      │    YAML print metadata    │
      │  • highlight.rs           │
      │    syntect code colors    │
      └─────────────┬─────────────┘
                    │
      ┌─────────────▼────────────────────────────────────────────────┐
      │                Editor Core (src/editor/)                     │
      │  • buffer.rs    DocumentBuffer (ropey::Rope, UTF-8/UTF-16)   │
      │  • selection.rs Selection (anchor, head)                     │
      │  • history.rs   Transaction Undo/Redo + Coalescing + Dirty   │
      │  • commands.rs  EditorCore (typing, formatting, smart Enter, │
      │                 find/replace, file I/O)                      │
      └──────────────────────────────────────────────────────────────┘
```

---

## 2. Editor Core (`src/editor/`)

### 2.1 Rope-Backed Plain-Text Buffer (`buffer.rs`)
- Wraps `ropey::Rope` with line endings normalized to `\n` on load and insertion.
- Uses **UTF-8 byte offsets** as the canonical coordinate space across the entire engine (matching Rust `&str` slices and `pulldown-cmark` byte ranges).
- Provides `clamp_to_char_boundary`, Unicode grapheme boundaries (`unicode-segmentation`), word boundaries, and UTF-16 conversion helpers required by GPUI's `EntityInputHandler`.
- Exposes a monotonically incrementing `version: u64` so higher layers know immediately when re-parsing is required.

### 2.2 Transaction-Based Undo/Redo (`history.rs`)
Every buffer mutation passes through `EditorCore::apply_edits_at(...)`, which records a `Transaction`:

- `edits: Vec<TextEdit>` — each `TextEdit` captures `{ range, old_text, new_text }`.
- `selection_before` and `selection_after` — exact caret/selection restored on undo/redo.
- `kind: EditKind` & `timestamp: Instant` — drives time-window coalescing (`450ms` default):
  - Contiguous single-character `InsertChar` edits merge into one transaction.
  - Contiguous single-character `DeleteBackward` edits (holding Backspace) merge into one transaction.
  - `InsertWhitespace`, `Formatting`, `Paste`, cursor movement, and `mark_saved()` break coalescing.
- `revision_before` / `revision_after` vs `saved_revision` — enables exact dirty-state tracking (`is_dirty() == (current_revision != saved_revision)`), even when undoing back to a previously saved state.

Undo replays `edits` in reverse (`range.start..(range.start + new_text.len())` replaced with `old_text`); Redo replays `edits` forward.

---

## 3. Markdown Parsing & Live-Preview Projection (`src/markdown/`)

### 3.1 Zero-Gap Block Partitioning (`parser.rs`)
`parse_markdown(buffer)` runs `pulldown-cmark` (`ENABLE_TABLES | ENABLE_FOOTNOTES | ENABLE_STRIKETHROUGH | ENABLE_TASKLISTS | ENABLE_MATH`) with `into_offset_iter()` to collect:
1. All `InlineSpan`s (`Bold`, `Italic`, `Strikethrough`, `Code`, `Link`, `Image`, `InlineMath`, `FootnoteRef`) with both `range` (full syntax including delimiters) and `content_range` (inner text).
2. Multi-line rich blocks (`CodeBlock`, `DisplayMath`, `Table`).
3. Document headings (`OutlineItem`) for the Outline sidebar.

A single pass over logical lines `0..buffer.line_count()` then partitions **every line in the buffer** into a contiguous `Vec<VisualBlock>` with zero gaps or overlaps. This guarantees that blank lines, half-typed fences, and incomplete math blocks remain cleanly navigable and editable at all times.

### 3.2 Contextual Reveal, Prose Reflow & Coordinate Projection (`projection.rs`)
For single lines (`project_line`) and multi-line reflowed prose blocks (`project_prose_block`, covering `Paragraph`, `ListItem`, `ListContinuation`, and `BlockQuote`), the projector builds `ProjectedLine` segments given the active `Selection`:

- **Soft-break reflow, list continuations & hard breaks:** Single `\n` breaks (and continuation indentation or `> ` prefixes) inside a prose block collapse into a single space while keeping exact raw bytes untouched in the buffer. `parse_markdown` maintains an enclosing list-item stack so indented continuation paragraphs following display math, code blocks, tables, or blank lines remain aligned with their enclosing bullet (`VisualBlockKind::ListContinuation`). CommonMark hard breaks (`\\\n` or `  \n`) split the block into separate visual segments, hiding the trailing `\` when unfocused and revealing it in `syntax_marker` style when touched by the cursor.
- **Syntax hiding:** If `active_selection` does **not** touch an inline span's byte range (`sel.start > span.end || sel.end < span.start`), the span's delimiter bytes (`**`, `*`, `~~`, `` ` ``, `[`, `](url)`) are marked invisible and omitted from `display_text`.
- **Contextual reveal:** If the cursor or selection touches or enters the span, its delimiters remain visible with `InlineStyle::syntax_marker = true` (styled in muted monospace).
- **Bidirectional offset maps:** `ProjectedLine` builds two exact byte lookup tables:
  - `display_to_buf: Vec<usize>` (`0..=display_text.len()`) — maps mouse clicks / `LaidOutLine` indices back to valid UTF-8 buffer byte offsets.
  - `buf_to_display: Vec<usize>` (`0..=buffer_range.len()`) — maps buffer caret, selection, and find-match offsets into visual coordinates.
- **Inter-word justification (`editor_element.rs`):** Non-final wrapped visual rows in paragraphs, list items, and blockquotes distribute horizontal slack evenly across inter-word prose spaces (keeping inline `code` spaces fixed, leaving final rows and pre-hard-break rows left-aligned, and falling back to left-aligned when gap stretch exceeds the river cap). `LaidOutLine` exposes unified justified coordinate methods shared by painting, caret/selection rendering, inline math placement, link hitboxes, mouse hit-testing, and visual-line `Up`/`Down`/`Home`/`End` navigation.

### 3.3 Inline Math Slot Reservation
To render inline LaTeX equations (`$e^{i\pi}+1=0$`) seamlessly inside GPUI's native word-wrapped `WrappedLine` without breaking wrapping or selection:
1. When the cursor is outside `$...$`, the UI renders (or looks up in cache) the equation's logical width `W`.
2. It reserves `N = ceil((W + 4px) / nbsp_width)` **non-breaking spaces** (`\u{00A0}`) in `display_text`. Because NBSP is non-breaking, GPUI never splits an inline equation across wrapped lines.
3. During `paint`, GPUI queries `WrappedLine::position_for_index` at the slot start/end and paints the crisp Typst `RenderImage` centered in that slot.
4. Clicking anywhere on the painted equation maps via `display_to_buffer` directly into `$...$`, immediately revealing the LaTeX source for editing.

### 3.4 Link Resolution & Heading Anchors (`links.rs`)
`resolve_link(raw_url, active_file, fallback_dir)` classifies Ctrl/Cmd-clicked (and Ctrl/Cmd-hovered) Markdown links into same-document anchors (`#section`), local Markdown files (`.md`, `.markdown`, `.mdown`, `.mkd`, `.mkdn`, `.mdx`, relative/absolute/`file://`, with optional `#section` fragments), missing local files, existing non-Markdown local files, and external URLs. Heading anchors are generated in `parse_markdown` using GitHub/GFM slug rules (stripping inline Markdown and trailing ATX hashes, deduplicating as `slug`, `slug-1`, `slug-2`) alongside explicit `{#custom-id}` heading attributes.

### 3.5 WYSIWYG Table Engine (`table.rs`)
`parse_table_grid` scans pipe-delimited rows (respecting `\|` escapes and backtick inline code spans) into exact `raw_range` and trimmed `content_range` byte spans per cell, enabling lossless per-cell editing directly inside the rendered grid with content-weighted column widths (`compute_column_widths`), live inline formatting (`project_table_cell`, including `<br>` line breaks, inline math, and Ctrl+Click links), boundary guardrails (`sanitize_table_cell_input`, clamped Backspace/Delete), keyboard cell navigation (`tab_next_cell`, `tab_prev_cell`, `enter_next_row`), and atomic undoable structural mutations (`+Row`, `−Row`, `+Col`, `−Col`, column alignment, `Format`, `Delete`, plus a `Source` toggle) driven from a compact floating toolbar above the focused table.

### 3.6 Code Syntax Highlighting (`highlight.rs`)
`SyntaxHighlighter::global()` lazily initializes `syntect`'s default syntax & theme sets (`InspiredGitHub` for Light mode, `base16-ocean.dark` for Dark mode) and produces byte-offset RGBA spans for each line inside a fenced code block.

---

## 4. Pure-Rust LaTeX Math Pipeline (`src/math/`)

```text
LaTeX string
   │  mitex::convert_math()
   ▼
Typst math source
   │  Wrapped with #set page(width: auto, height: auto, fill: none)
   │  + #set text(size, fill) + MITEX_TYPST_PRELUDE
   ▼
typst::compile::<PagedDocument>()  (using bundled typst-assets fonts)
   │
   ▼
typst_render::render(page, pixel_per_pt = (4/3) * scale_factor)
   │  tiny-skia Pixmap (premultiplied RGBA)
   ▼
RenderedMath  ──►  MathCache (bounded LRU)
   │  gpui::swap_rgba_pa_to_bgra()
   ▼
Arc<gpui::RenderImage>  ──►  UI GPU Texture Cache
```

### Key Details
- **One-time asset initialization:** `MathEngine::global()` loads all fonts from `typst-assets` (including New Computer Modern Math) and `typst::Library::default()` once and shares them via `Arc<LazyHash<...>>`. Each render creates only a tiny `EphemeralMathWorld` holding the single equation `Source`.
- **MiTeX Pre/Post-Processing, Typst 0.15 Prelude & Diagnostics:** Before calling `mitex::convert_math`, `preprocess_latex_math` normalizes common engineering, physics, CS, ML, and AMS/mathtools macros and environments (`\atan2`, `\atan`/`\asin`/`\acos`, `\sech`/`\csch`/`\arsinh`/`\sinc`, `\sgn`/`\sign`/`\tr`/`\diag`/`\rank`/`\Var`/`\Cov`/`\lcm`, `\mathscr`, `\mathds`, `\pmb`, `dcases`, `rcases*`, starred and `*smallmatrix` mathtools matrices, `gather*`, `gathered*`, `aligned*`, `split*`, `alignat`/`alignedat*`/`xxalignat`, `flalign`, `eqnarray`, `multline`/`multlined`, `equation`/`displaymath`, optional vertical-alignment `[t]`/`[b]`/`[c]` and `\\*`/`\\[<dim>]` row-spacing options, plus `\intertext`/`\shortintertext`, `\displaybreak`/`\allowdisplaybreaks`, `\noalign`, `\hfill`, and `\cr`) into canonical AMS LaTeX (also shared with `src/export/docx/omml.rs` and `src/export/pdf.rs`). After conversion, `normalize_typst_for_0_15` upgrades Typst 0.12 symbol aliases emitted by `mitex 0.2.4` (`sect` → `inter`, `planck.reduce` → `planck`, `plus.circle` → `plus.o`, `angle.l`/`angle.r` → `chevron.l`/`chevron.r`, `bracket.l.double` → `bracket.stroked.l`, etc.) and guards Typst keywords (`set`/`brace`/`brack`/`atop`). `MITEX_TYPST_PRELUDE` defines the full MiTeX runtime helpers (including `arg0`-aware `mitexarray`/`alignedat`, `operatornamewithlimits`, `argmin`/`argmax`, `overset`/`underset`/`stackrel`/`substack`, `boxed`, `bcancel`/`xcancel`, `big`–`Bigg`, `bra`/`ket`/`braket`, `rcases`, and all 18 extensible `x*arrow` helpers) after `#set page`/`#set text` so Typst's built-in `text` element is never shadowed in set rules. Compilation errors return structured `MathDiagnostic`s with best-effort LaTeX span localization (`localize_latex_error`), rendered in red-tinted source cards for broken display math (and wavy red underlines + status bar diagnostics for broken inline `$...$`).
- **Headless Document Linter (`src/lint.rs`):** `mark --check` / `mark --lint [--strict] [--json] <files...>` runs the same pure-Rust `mitex` + `typst`, `merman` + `usvg`, YAML front-matter (including `docx_template:` existence/archive checks), and local link/anchor/image resolvers headlessly, emitting compiler-style `file:line:col` snippets (with caret underlines) or structured JSON for LLM/CI workflows.
- **HiDPI & Color:** Rasterizes directly at `(4/3) * window.scale_factor()` using the active theme's foreground RGB color so equations look razor-sharp in both Light and Dark themes.
- **Caching:** `MathCache` caches results (both `Ok(Arc<RenderedMath>)` and `Err(MathDiagnostic)`) by `(latex, display_mode, font_size_tenths, color_rgb, scale_hundredths)` using a 4,096-entry true-LRU cache (matching `ui_math_images`'s 4,096 GPU texture cap) so math-heavy documents with hundreds of equations never thrash on scroll. `SyntaxHighlighter` similarly uses a content-addressed cache keyed by `(hash(lang, lines), dark_mode)`, and `ParsedDocument::inlines_in` uses `O(log N + k)` binary search (`partition_point`).

---

## 5. GPUI UI Layer (`src/ui/`)

### 5.1 Custom Editor Element (`editor_element.rs`)
Rather than constructing hundreds of nested GPUI text-input views (which complicates cross-paragraph selection and keyboard navigation), the document canvas is a **single custom `gpui::Element` (`MarkdownEditorElement`)**:

- **`request_layout`:** Claims the full flexible viewport area.
- **`prepaint` (Viewport-Virtualized):**
  - Re-parses the document only if `buffer.version()` changed (updating `cached_word_count` directly over Rope chunks at the same time).
  - Maintains a per-tab `BlockHeightCache` (`heights: Vec<f32>`) initialized with fast O(1) heuristic estimates and refined to exact measured heights as blocks scroll near the viewport.
  - Skips shaping, `syntect` highlighting, and LaTeX/Mermaid rendering completely for off-screen blocks (`±240px` prefetch margin around the viewport), keeping scroll frames O(visible_blocks) instead of O(total_blocks).
  - Emits viewport-culled `PaintItem`s into three ordered z-layers (`background_items` → `text_items` → `overlay_items`, including the vertical scrollbar pill) so selections, code cards, table grids, text glyphs, math/diagram images, and the caret compose cleanly.
  - Records a `LayoutSnapshot` holding laid-out visible lines, caret bounds, scrollbar geometry, and interactive `HitRegion`s (`Checkbox`, `FocusRange` for collapsed math/tables/diagrams/images/HR/TOC, `Link`, `TableAction`, and `GitGutter` hover strips).
- **`paint`:**
  - Registers `ElementInputHandler::new(bounds, workspace)` with GPUI for native text/IME input.
  - Clips drawing to the editor viewport via `window.with_content_mask(...)`.
  - Stores the fresh `LayoutSnapshot` back onto `MarkWorkspace` and clamps `scroll_y`.

### 5.2 Workspace View & Multi-Document Tabs (`workspace.rs`, `src/editor/tabs.rs`)
`MarkWorkspace` owns a `TabManager` (holding one `DocumentTab` per open document, each with its own `EditorCore`, `ParsedDocument`, scroll offset, IME marked range, local image cache, `DiskFingerprint`, and `ExternalChange` state), plus shared `MathCache`, `MermaidCache`, GPU image caches, theme, zoom, find bar, and outline sidebar:
- **Scoped 3-row chrome & cross-platform windowing:**
  - **Row 1 (Titlebar):** Embedded Mark app icon (`18px` `RenderImage` via `src/ui/icon.rs`) + brand title on the left, Theme toggle + window controls on the right (Linux Wayland & X11 client-side shadow/resize frame with explicit display-server detection and non-zero exit on window-open failures, Windows DWM frame with `WindowControlArea` Snap Layouts, macOS transparent titlebar with `78px` left padding for native traffic lights).
- **Cross-platform app identity & icons (`src/ui/icon.rs`, `build.rs`, `assets/`):** Uses canonical reverse-DNS `APP_ID = "com.soccasys.mark"` across all platforms:
  - **Linux:** Passes `WindowOptions::icon` (`128×128` embedded RGBA PNG for X11 `_NET_WM_ICON`) and `WindowOptions::app_id` (matching `assets/linux/com.soccasys.mark.desktop` + `hicolor` PNGs installed via `install-linux.sh` for Wayland/X11 docks).
  - **macOS:** Sets runtime Dock icon via `NSApplication::setApplicationIconImage:` (`mark-macos-256.png`) for bare CLI launches, and packages `Mark.app` (`assets/macos/Info.plist` + `assets/icons/mark.icns`) in release archives.
  - **Windows:** Embeds multi-size `assets/icons/mark.ico` as Win32 resource ID `1` via `build.rs` (`embed-resource`), which GPUI loads automatically via `LoadImageW`, alongside `cx.set_app_identity(...)`.
  - **Row 2 (Tab Bar):** Open tabs followed immediately by `+` (New Tab) and `Open`, supporting drag-and-drop reordering when 2+ tabs are open (GPUI `on_drag` floating `TabDragPreview` ghost pill, full-height tab wrappers + trailing drop zone computing target slots via `TabManager::effective_drop_slot` / `move_tab_to_slot`, `2px` accent insertion indicator, and clean cancellation on `Escape` or release outside the tab strip).
  - **Row 3 (Document Toolbar):** Strictly active-document controls (`Save` gated on `is_dirty`, `Export ▾` menu for PDF/DOCX/TOC/Front-Matter, formatting pills, `Undo`/`Redo`/`Find`).
  - **Editor Viewport:** Anchors the `☰` Outline toggle button at top-left (`10px, 10px`), paints left-margin Git revision gutter bars and deletion ticks outside `content_left` for tracked Git files (computed off-thread by `src/git.rs` via a single `git show HEAD:./<filename>` baseline fetch on open/save/reload/window-activation plus debounced pure-Rust Myers line diffing against the live buffer, with hunk-to-hunk navigation via `F7`/`Shift+F7` and a status-bar pill, plus a passive 10-line previous-content preview card on gutter hover), and paints an interactive vertical scrollbar along the right edge whenever content overflows, overlaid with coalesced red error / amber warning `ScrollbarMarker` ticks computed from debounced background `lint_markdown_str` runs (`DocumentTab::diagnostics`), paired with direct marker click-to-jump, a clickable status-bar problem counter pill, and `F8` / `Shift+F8` navigation.
- Monitors open file tabs for external disk changes via `cx.observe_window_activation(...)` (instant on Alt-Tab back) plus a 1.5s background timer calling `TabManager::poll_disk_changes()`. Clean tabs auto-reload via `EditorCore::reload_external()` (undoable + marked saved); dirty conflicts and deletions show an inline banner and a `!` indicator on the tab.
- Implements `gpui::EntityInputHandler` for native typing, dead keys, and IME composition.
- Binds all keyboard actions via `gpui::actions!` and `KeyBinding` using `cmd-*` on macOS and `ctrl-*` on Linux/Windows (`default_key_bindings()`).
- Uses `rfd::AsyncFileDialog` (with `.set_directory(...)` starting in the active file's parent directory or launch CWD via `dialog_starting_dir`) for the native Open dialog, and GPUI's `cx.prompt_for_new_path` for native Save As / PDF export dialogs.
- Embeds static **Open Sans** and **JetBrains Mono** TTFs in `assets/fonts/` via `include_bytes!` (`fonts.rs`), registered at startup with `cx.text_system().add_fonts(...)`.

---

## 6. Typst PDF Export Pipeline (`src/export/pdf.rs`)

Because Mark already bundles `typst`, `typst-layout`, `typst-assets`, `mitex`, and Open Sans / JetBrains Mono TTFs, adding `typst-pdf` enables full native vector PDF export with zero external dependencies:

```text
Markdown + LaTeX
   │  pulldown-cmark (two-pass: footnotes + full AST walk)
   │  + mitex::convert_math() for $...$ and $$...$$
   ▼
Standalone Typst Document (MarkText-styled A4 template + MITEX_TYPST_PRELUDE)
   │  typst::compile::<PagedDocument>()
   │  (PdfExportWorld: bundled Open Sans + JetBrains Mono + typst-assets + local images)
   ▼
typst_pdf::pdf()  ──►  Tagged, searchable, vector PDF 1.7 bytes
```

- **UI responsiveness:** Triggering `ExportPdf` (`Ctrl+Shift+E` or the toolbar `PDF` button) opens a native Save dialog and executes Typst compilation + PDF encoding on GPUI's `background_executor()`.
- **Resilience:** If a full-document compile fails due to half-finished or invalid LaTeX math, the exporter automatically retries with per-equation validation, degrading only broken equations into styled inline red error boxes rather than aborting the PDF.
- **YAML Front-Matter (`src/markdown/frontmatter.rs`):** Optional leading `--- ... ---` metadata blocks collapse to a compact single-line `▸ Metadata` capsule by default (opening a document places the initial caret on the first character of the body after front-matter) and expand into a syntax-colored editable YAML card on focus (with a clickable `▾ Metadata / Collapse` header bar). On PDF export, front-matter drives document metadata, smart running headers/footers (suppressed on page 1), optional title block or dedicated cover page (`title_page: true`), section numbering (`number_sections: true`), paper/margin/font-size/justification overrides, and TOC settings. Known keys with invalid values surface as `front-matter` warnings in `mark --check`, while unknown custom keys are preserved silently.
- **Table of Contents:** Standalone `[TOC]` / `[[_TOC_]]` lines (or `include_toc: true` / `--toc`) emit Typst's native `#std.outline(title: ..., depth: N, indent: 1.2em)` with clickable internal PDF links and exact page numbers. When a document starts with a single leading `H1` title, that title is emitted with `outlined: false` so it isn't redundantly listed inside its own TOC.
- **Headless CLI:** `mark --export-pdf [--toc] [--toc-depth N] [--toc-pagebreak] <input.md> [output.pdf]` invokes the same pure-Rust pipeline without opening a GUI window.

---

## 7. Pure-Rust Mermaid Diagram Pipeline (`src/diagram/mermaid.rs`)

````text
```mermaid source```
   │  merman::Renderer (Shoal / Dagre / Cytoscape + NativeFontContext + SvgPipeline::resvg_safe())
   │  (MarkText Light / Dark palette, bundled Open Sans labels)
   ▼
Vector SVG string  ──────────────────────────► Typst PDF & Word DOCX export (dual SVG + PNG in DOCX)
   │  resvg::usvg::Tree (pre-loaded with bundled Open Sans & JetBrains Mono)
   │  + resvg::render() at window.scale_factor()
   ▼
RenderedDiagram  ──►  MermaidCache (bounded LRU)  ──►  GPUI RenderImage
````

- Unfocused Mermaid blocks render centered inside a subtle bordered card; clicking anywhere focuses the source lines and opens a live side-by-side preview card (matching Display Math).
- Invalid/in-progress Mermaid syntax reports structured span-based line numbers in the inline error card and degrades cleanly to a raw code block during PDF/DOCX export.

---

## 8. Pure-Rust Word DOCX Export Pipeline (`src/export/docx/`)

Mark exports standards-compliant Office Open XML (`.docx`) packages directly in pure Rust (`zip` + `roxmltree` + modular OOXML emitters) with zero external tools:

- **`style.rs` (Semantic Style Contract):** Separates document emission from visual styling via `DocxStyleMap` (semantic Word style & numbering IDs: `Normal`, `Title`, `Subtitle`, `Heading1`–`Heading6`, `Quote`, `CodeBlock`, `InlineCode`, `MarkTable`, `TableCell`, `Hyperlink`, `FootnoteText`, etc.) and `DocxTemplate` (`styles.xml`, `numbering.xml`, `theme1.xml`, `PageLayout`, optional `settings.xml`, preserved `<w:sectPr>` properties, verbatim headers/footers, and extra package parts). `DocxTemplate::default_mark(...)` provides Mark's default MarkText-inspired stylesheet.
- **`template.rs` (Level 2 Corporate `.docx`/`.dotx` Template Loader & Starter Export):** Loads external `.docx` and `.dotx` reference templates (`DocxTemplate::from_file` / `from_bytes`) using `roxmltree`, preserving styles, theme, `fontTable.xml` (and embedded fonts), `<w:sectPr>` page size/orientation/margins/columns/grid, `settings.xml`, and verbatim headers/footers (`default`, `first`, `even`) with all transitive `.rels` and embedded logos/media while discarding template body content. Resolves built-in styles by canonical OOXML `<w:name>` first (supporting localized Word templates such as `styleId="a"` / `"1"` / `"Titre1"`), injects fallback definitions based on the template's actual Normal style ID only for missing styles, appends Mark's bullet/ordered list definitions into `word/numbering.xml` with non-colliding IDs in strict XSD order, and merges `<w:updateFields>` + `<m:mathPr>` into `word/settings.xml`. Enforces template precedence over front-matter on headers/footers (when the template defines any), page geometry, and typography while still populating `docProps/core.xml` for Word `DOCPROPERTY` fields and suppressing duplicate literal section prefixes when template headings already carry `<w:numPr>`. `build_starter_docx_template_bytes()` generates a customizable starter `.docx` showcasing all semantic Mark styles.
- **`omml.rs` (LaTeX → Office Math):** Recursive-descent converter translating LaTeX math (`\frac`, `\sqrt`, scripts, `\int`/`\sum`/`\prod`, `\lim`, `\binom`, matrices, `cases`, `aligned`, accents, Greek/math symbols, `\text`/`\mathbf`/`\mathbb`/`\mathcal`/`\mathfrak`) directly into native editable Word `<m:oMath>` / `<m:oMathPara>` elements. Unsupported macros fall back automatically to high-DPI rendered PNGs (`MathEngine`), and callers can also opt into image mode (`DocxMathMode::Image` / `--math-images`).
- **`media.rs` & `ooxml.rs`:** Dual-embeds Mermaid diagrams and local `.svg` images with both a 3× HiDPI PNG fallback and a vector `asvg:svgBlip` SVG (using a non-colliding `mark_image*` media prefix when a custom template is active); embeds local raster images (`.png`, `.jpg`, `.gif`, converting `.webp` → `.png`); emits real Word footnotes (`word/footnotes.xml`), running headers/footers with native `PAGE`/`NUMPAGES` fields (or verbatim template headers/footers), GFM tables, syntax-highlighted code blocks, and Word TOC fields (`word/settings.xml` `updateFields`).
- **Headless CLI, Front-Matter & UI:** `mark --export-docx [--template FILE | --reference-doc FILE] [--toc] [--toc-depth N] [--toc-pagebreak] [--math-images] <input.md> [output.docx]`, `mark --export-docx-template [output.docx]`, YAML front-matter `docx_template:` (automatically applied by both CLI and GUI `Export ▾` → `DOCX` / `DOCX (Math Images)` / `Ctrl+Alt+Shift+E`, overridden by CLI `--template`, and failing loudly if missing or invalid).
