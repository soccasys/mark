# Mark

**Mark** is a fast, minimalist, GPU-accelerated WYSIWYG Markdown and LaTeX editor built in Rust with [GPUI](https://gpui.rs), `pulldown-cmark`, and pure-Rust LaTeX typesetting powered by **MiTeX + Typst**.

Designed to feel clean and typographically polished like MarkText—without Electron, Chromium, or external TeX installations.

![Mark WYSIWYG Markdown and LaTeX editor](assets/screenshot.png)

## Highlights

- **Source-Truth Live Preview (WYSIWYG):** Your `.md` file is always the exact plain-text source of truth. Formatting syntax (`**`, `*`, `## `, `` ` ``, `[label](url)`, `$...$`) hides smoothly when you are reading and reveals automatically when your cursor enters the span. Multi-line paragraphs, list items (including continuations after display math or blank lines), and blockquotes reflow soft line breaks into inter-word justified prose while preserving exact raw newlines in the file.
- **Full CommonMark + GFM Support:** Headings (H1–H6), bold/italic/strikethrough, inline code, syntax-highlighted fenced code blocks (`syntect`), blockquotes, nested bullet/ordered lists, interactive clickable task checkboxes (`- [ ]` / `- [x]`), in-grid WYSIWYG GFM tables (content-weighted columns, inline formatting & math per cell, `<br>` breaks, `Tab`/`Enter` navigation, floating row/column/alignment/format/source toolbar), horizontal rules, footnotes, and local image previews.
- **Pure-Rust LaTeX Math (`mitex` + `typst`):**
  - Inline math (`$e^{i\pi} + 1 = 0$`) renders crisply inside prose with New Computer Modern Math.
  - Display math (`$$...$$`) renders centered at native HiDPI resolution, opening a live side-by-side LaTeX source editor + preview card when focused.
  - Zero external binaries (`pdflatex`, MathJax, KaTeX, or WebView are not required).
- **Full Transaction-Based Undo/Redo:** Time-window coalesced typing/backspacing, exact cursor and selection restoration, and revision-accurate dirty-state tracking across every edit (including checkbox toggles, formatting shortcuts, find/replace, and math edits).
- **Pure-Rust Mermaid Diagrams (`merman` + `resvg`):** Fenced ```` ```mermaid ```` blocks (flowcharts, sequence, state, class, ER, Gantt, pie, mindmap, gitGraph, and more) render natively at HiDPI resolution in both Light and Dark themes, open a live source + preview card when focused, and embed as crisp vector SVGs when exporting to PDF or DOCX.
- **Smart Link Navigation (`Ctrl+Click` / `Cmd+Click`):** Open local Markdown links directly inside Mark tabs (or switch to an already-open tab without losing edits), jump to `#section` headings within the active or target document (`file.md#section`) via GFM slugs and `{#custom-id}` attributes, preview targets on Ctrl-hover, and fall back cleanly to the OS handler for web URLs and non-Markdown files.
- **Native Vector PDF (`typst-pdf`) & Word DOCX Export + Corporate Templates + YAML Front-Matter:** Export any Markdown + LaTeX + Mermaid document directly to a crisp, searchable PDF or a standards-compliant Microsoft Word `.docx` file with zero external tools—supporting native editable Office Math (OMML) equations (with automatic or opt-in high-DPI image mode), dual-embedded vector SVG + PNG Mermaid diagrams and local `.svg`/raster images, tables, syntax-highlighted code blocks, footnotes, corporate `.docx`/`.dotx` reference templates (`--template` / `--reference-doc`, `--export-docx-template`, or `docx_template:` in front-matter), and YAML front-matter (`--- ... ---`) for headers/footers, page numbers, cover/title blocks, section numbering, paper size, margins, font size, and Table of Contents (`Export ▾` toolbar menu, `Ctrl+Shift+E` / `Ctrl+Alt+E` / `Ctrl+Alt+Shift+E`, or headless CLI `mark --export-pdf` / `mark --export-docx [--template FILE] [--math-images]`).
- **Drag-and-Drop Files & Images:** Drop one or more `.md` / `.txt` files anywhere onto the Mark window to open them in tabs (or drop local `.png`/`.jpg`/`.gif`/`.webp` images to insert `![alt](path)` at the cursor).
- **External Disk-Change Monitoring:** Automatically reloads clean tabs when modified externally (preserving scroll and recording an undoable transaction as a safety net), shows an inline **Reload from Disk / Keep Mine** conflict banner when a dirty tab changes on disk, and keeps deleted files safely in memory with a **Save / Dismiss** banner.
- **Git Revision Gutter & Change Navigation:** For tracked files inside a Git repository, displays clean left-margin revision bars (green for added, blue for modified, subtle red tick for deletions) live against `HEAD`—with nothing shown for untracked/new files—paired with `F7` / `Shift+F7` (and a quiet status-bar pill) to jump hunk-to-hunk, plus a passive previous-content preview card when hovering a modified bar or deletion tick.
- **MarkText-Inspired Typography, Tabs & Smooth Scrolling:** Bundled **Open Sans** and **JetBrains Mono**, centered reading measure (`780px`), Light ("Paper") and Dark ("Graphite") themes, multi-document tabs with drag-and-drop reordering and safe unsaved-close prompts, viewport-virtualized scrolling with an interactive vertical scrollbar featuring VS Code-style red error / amber warning overview markers (click-to-jump, clickable status-bar counter, `F8`/`Shift+F8`), zoom controls, and a scrollable Outline sidebar toggled right from the top-left of the editor viewport.

## Quick Start

### Prerequisites

- Rust toolchain (`rustc >= 1.95`, `cargo`) when building from source
- **Linux (Wayland & X11):**
  - **Runtime packages (Ubuntu / Debian):**
    ```bash
    sudo apt install \
      libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 \
      libfontconfig1 libvulkan1 mesa-vulkan-drivers libegl1 \
      xdg-desktop-portal xdg-desktop-portal-gtk
    ```
    - `libxcb1`, `libxkbcommon0`, `libxkbcommon-x11-0` are linked directly for X11 and keyboard handling; `libwayland-client0` (Wayland) and `libfontconfig1` (font discovery, via `RUST_FONTCONFIG_DLOPEN=1` in `.cargo/config.toml`) are loaded dynamically at runtime.
    - `libvulkan1` + a Vulkan driver (`mesa-vulkan-drivers` for Intel/AMD/software `llvmpipe`, or the proprietary NVIDIA Vulkan driver) are used by GPUI's `wgpu` renderer, with `libegl1` (OpenGL ES) as fallback.
    - `xdg-desktop-portal` + a desktop backend (`xdg-desktop-portal-gtk`, `-gnome`, or `-kde`) are required for native Open/Save file dialogs.
    - Headless CLI modes (`--check`, `--export-pdf`, `--export-docx`, `--export-docx-template`) do not require a running Wayland/X11 display server or GPU.
  - **Build-time packages (Ubuntu / Debian, when compiling from source):**
    ```bash
    sudo apt install pkg-config libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
    ```
- **macOS:** Xcode Command Line Tools (`xcode-select --install`, for Metal)
- **Windows:** Visual Studio C++ Build Tools / Windows 10+ SDK (`x86_64-pc-windows-msvc`, for Direct3D 11)

### Build & Install

```bash
# Build an optimized release binary (target/release/mark)
cargo build --release

# Or install `mark` directly onto your PATH (~/.cargo/bin/mark)
cargo install --path .

# Optional (Linux): install desktop entry & hicolor icons for Wayland/X11 docks and app launchers
./assets/linux/install-linux.sh
```

On macOS release archives, drag `Mark.app` into `/Applications` (a `mark` CLI symlink to `Mark.app/Contents/MacOS/mark` is also included). On Windows, the Mark application icon is embedded directly into `mark.exe`.

If you prefer to run from a source checkout without installing, replace `mark` in any example below with `cargo run --` (for example, `cargo run -- --help` or `cargo run -- samples/welcome.md`).

### Run Tests

```bash
cargo test
```

## Command-Line Usage

### Help & Version

```bash
# Show all modes, options, and examples
mark --help        # or: mark -h

# Show installed version
mark --version     # or: mark -V

# Show options for a specific CLI mode
mark --check --help
mark --export-pdf --help
mark --export-docx --help
mark --export-docx-template --help
```

### Launching the Editor

```bash
# Launch with the built-in Markdown + LaTeX showcase (samples/welcome.md)
mark

# Open a single file (or start a new file at that path if it doesn't exist yet)
mark notes.md

# Open multiple files side-by-side in tabs
mark notes.md paper.md docs/guide.md

# Open a file whose name starts with a dash
mark -- -draft.md
```

### Checking & Linting Documents (`--check` / `--lint`)

Validate LaTeX math, Mermaid diagrams, YAML front-matter keys/values, local file links, heading anchors, and image paths without opening a window—useful in terminals, pre-commit hooks, CI pipelines, and AI/LLM workflows:

```bash
# Check one or more files with human-readable compiler-style diagnostics
mark --check notes.md
mark --check docs/guide.md samples/welcome.md

# Treat warnings as errors (non-zero exit code on any warning or error)
mark --check --strict notes.md

# Emit machine-readable JSON diagnostics (note: --lint is an alias for --check)
mark --lint --json --strict notes.md docs/guide.md
```

Exit codes: `0` when clean (no errors, or no warnings with `--strict`), `1` when diagnostics fail, and `2` on invalid arguments or I/O errors.

### Exporting to PDF (`--export-pdf`)

Render Markdown + LaTeX + Mermaid directly to a searchable vector PDF using pure-Rust Typst:

```bash
# Export to paper.pdf next to paper.md
mark --export-pdf paper.md

# Export to a specific output path
mark --export-pdf samples/welcome.md out/welcome.pdf

# Add a clickable Table of Contents (default depth: 3)
mark --export-pdf --toc samples/welcome.md out/welcome_toc.pdf

# Customize TOC heading depth (1–6) and place a page break after the TOC
mark --export-pdf --toc --toc-depth 2 --toc-pagebreak paper.md out/paper.pdf
```

Explicit CLI flags override matching `toc`, `toc_depth`, and `toc_page_break` settings in the document's YAML front-matter.

### Exporting to Word (`.docx`) (`--export-docx`)

Export to a standards-compliant Microsoft Word `.docx` document with native editable Office Math (OMML) equations and dual-embedded SVG + PNG diagrams:

```bash
# Export to paper.docx next to paper.md (native Office Math by default)
mark --export-docx paper.md

# Export to a custom path with a Table of Contents
mark --export-docx --toc --toc-depth 3 samples/welcome.md out/welcome.docx

# Style the exported Word document using an existing corporate .docx or .dotx template
mark --export-docx --template templates/corporate.dotx paper.md out/paper.docx
mark --export-docx --reference-doc templates/corporate.docx paper.md out/paper.docx

# Generate a starter .docx reference template to customize in Word or LibreOffice
mark --export-docx-template corp-template.docx

# Render equations as high-DPI PNG images instead of Office Math (for maximum viewer compatibility)
mark --export-docx --math-images samples/welcome.md out/welcome_img_math.docx

# Explicitly request native Office Math with a TOC page break
mark --export-docx --math-omml --toc-pagebreak paper.md out/paper.docx
```

When using a `.docx`/`.dotx` template (via `--template` / `--reference-doc` or `docx_template:` in YAML front-matter), the template controls fonts, styles, theme, page size/margins, and headers/footers (including logos and fields), while front-matter populates Word document properties (`Title`, `Subject`, `Author`, `Description`) and controls structure (`title_page`, `toc`, `number_sections`). Missing or invalid template paths fail the export with an error and are flagged by `mark --check`.

## Keyboard Shortcuts

Use `Ctrl` on Linux/Windows and `Cmd` on macOS:

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+Z` / `Ctrl+Shift+Z` (or `Ctrl+Y`) | Undo / Redo |
| `Ctrl+N` / `Ctrl+T` / `Ctrl+W` | New Tab / Close Tab (prompts if unsaved) |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / Previous Tab |
| `Alt+1` … `Alt+9` | Switch directly to Tab 1–9 |
| `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` | Open File(s) / Save / Save As |
| `Ctrl+Shift+E` / `Ctrl+Alt+E` | Export to PDF / Export to PDF with Table of Contents |
| `Ctrl+Alt+Shift+E` | Export to Word (`.docx`, Office Math) |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+Shift+X` | Toggle **Bold** / *Italic* / ~~Strikethrough~~ |
| `` Ctrl+` `` / `Ctrl+K` | Toggle Inline Code / Insert Link |
| `Ctrl+M` / `Ctrl+Shift+M` | Toggle Inline Math (`$...$`) / Insert Display Math (`$$...$$`) |
| `Ctrl+Shift+K` / `Ctrl+Shift+G` / `Ctrl+Shift+T` | Insert Code Block / Mermaid Diagram / GFM Table |
| `Ctrl+1` … `Ctrl+6` / `Ctrl+0` | Heading Levels 1–6 / Paragraph |
| `Ctrl+Shift+Q` | Toggle Blockquote |
| `Ctrl+Shift+U` / `Ctrl+Shift+L` / `Ctrl+Shift+C` | Bullet / Ordered / Task List |
| `Enter` / `Shift+Enter` | New paragraph (`\n\n`) or continue list/quote / CommonMark hard line break (`\\\n`) |
| `Tab` / `Shift+Tab` | Indent / Outdent |
| `Ctrl+F` / `F3` / `Shift+F3` / `Esc` | Find / Next / Previous / Close Find |
| `F7` / `Shift+F7` | Jump to Next / Previous Uncommitted Git Change |
| `F8` / `Shift+F8` | Jump to Next / Previous Error or Warning |
| `Ctrl+\` | Toggle Outline Sidebar |
| `Ctrl+Shift+D` | Toggle Light / Dark Theme |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+Shift+0` | Zoom In / Zoom Out / Reset Zoom |
| `Ctrl+Click` | Open local Markdown in tab, jump to `#section`, or open external link |

## YAML Front-Matter (PDF & DOCX Print Layout)

Mark supports optional YAML front-matter (`---` … `---` at line 1 of a document) to configure print-worthy PDF and DOCX output. In the editor, front-matter collapses to an unobtrusive single-line **Metadata** capsule by default (with the cursor placed at the first character of the document body on open) and expands into syntax-colored editable YAML on click—with a **Collapse** header bar or clicking back into the body to fold it again. You can insert a starter template anytime from **`Export ▾` → `Insert Front-Matter`**.

```yaml
---
title: Flight Dynamics Architecture
subtitle: Real-Time Aerodynamics & Control Reference
author: Socca Systems
version: v2.0
date: 2026-12-15
footer: Socca Systems — Technical Reference
paper: a4
margin: 2.2cm
font_size: 10.5pt
number_sections: true
toc: true
title_page: true
---
```

All keys are optional and accept either `snake_case` or `kebab-case` (unknown keys such as `tags:` or `draft:` are preserved in the metadata card and ignored on export; invalid values for known keys are flagged as warnings by `mark --check`):

| Key | Example / Values | Behavior |
| :--- | :--- | :--- |
| `title`, `subtitle`, `author`, `date`, `version` | strings | Sets PDF metadata (`title`, `author`), populates the title block / cover page, and supplies default running header text. |
| `header` | `"My Header"` / `false` | Left running header (suppressed on page 1). Defaults to `title` when set; set `false` or `none` to disable. |
| `header_right` | `"Draft"` / `false` | Right running header (suppressed on page 1). Defaults to `version` or `date` when a header is active. |
| `footer` | `"Confidential"` | Left running footer text (adds a subtle hairline rule and right-aligns page numbers). |
| `page_numbers` | `true` / `false` | Show or hide page numbering (default `true`; hidden on page 1 when `title_page: true`). |
| `page_number_format` | `"1 / 1"`, `"Page 1 of 1"` | Typst numbering pattern for page counters (default `"1 / 1"`). |
| `title_block` | `true` / `false` | Render a styled top-of-page title header from front-matter. Defaults to `true` when `title` is set and the body has no leading `# H1` (avoiding duplicate titles). |
| `title_page` | `true` / `false` | Render a dedicated cover page (with accent bar, subtitle, metadata, and page break) before the TOC/body. |
| `paper` | `a4`, `us-letter`, `a5`, `a3`, `us-legal` | Page size (default `a4`; `letter` / `legal` aliases accepted). |
| `margin` | `2.2cm`, `25mm`, `1in`, `60pt` | Page margin on all sides (default `2.2cm`). |
| `font_size` | `10.5pt` (`7`–`24`) | Base body font size (default `10.5pt`). |
| `justify` | `true` / `false` | Justify body paragraphs in exported PDF and DOCX documents (default `true`; headings and table cells stay left-aligned). |
| `number_sections` | `true` / `false` | Hierarchical `1`, `1.1`, `1.1.1` section numbering (leaves a single leading document `# H1` title unnumbered). |
| `toc`, `toc_depth`, `toc_page_break` | `true`/`false`, `1`–`6` | Enable clickable Table of Contents, heading depth (default `3`), and optional page break after TOC. Explicit CLI flags override front-matter. |
| `docx_template` | `templates/corp.dotx` | Path (relative to the `.md` file or absolute) to a `.docx`/`.dotx` reference template used for DOCX exports from both CLI and GUI (`--template` on CLI overrides it; validated by `mark --check`). |

## Documentation

- [`SPECIFICATION.md`](SPECIFICATION.md) — Product goals, rationale, functional & non-functional requirements, and scope.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — Internal design, data structures, Markdown projection, MiTeX + Typst math pipeline, and GPUI rendering architecture.
- [`TESTING.md`](TESTING.md) — Test strategy, automated suites, verified invariants, and manual QA plan.
- [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md) — Bundled fonts, assets embedded via `typst-assets`, and third-party license texts.

## Project Layout

```text
mark/
├── assets/
│   ├── fonts/             # Bundled Open Sans & JetBrains Mono TTFs + OFL-1.1 text
│   ├── icons/             # Cross-platform app icons (PNGs, multi-size .ico + .rc, Apple .icns)
│   ├── linux/             # Freedesktop com.soccasys.mark.desktop & user-local install-linux.sh
│   ├── macos/             # Mark.app Info.plist template
│   └── screenshot.png     # Editor screenshot used in README.md
├── build.rs               # Embeds Windows icon resource (ID 1) on Windows targets
├── samples/               # Built-in Markdown + LaTeX (welcome.md) & Mermaid (diagrams.md) showcases
├── src/
│   ├── main.rs            # Application bootstrap, app identity/icon, font registration, window setup, CLI
│   ├── lib.rs             # Library root
│   ├── git.rs             # Lightweight `git show HEAD` loader, pure-Rust Myers line diff, and gutter preview helpers
│   ├── lint.rs            # Headless Markdown syntax, front-matter/template & link/anchor/image validator (--check / --lint)
│   ├── diagram/           # Pure-Rust Mermaid (merman) -> SVG -> HiDPI RGBA renderer & LRU cache
│   ├── editor/            # Rope buffer, selection, transaction undo/redo, tabs, editing commands
│   ├── export/            # Pure-Rust PDF (Typst) & Word DOCX (OOXML, Office Math, .docx/.dotx corporate templates) exporters
│   ├── markdown/          # pulldown-cmark parser, link/anchor resolver, contextual-reveal projection, syntect highlighting
│   ├── math/              # MiTeX + Typst pure-Rust math rasterizer and LRU cache
│   └── ui/                # GPUI custom editor Element, workspace View, app icon loader, MarkText themes, fonts
└── tests/                 # Integration tests & on-demand large-document perf benchmark
```

## License

Copyright (c) 2026 Socca Systems. Licensed under the [MIT License](LICENSE).

The bundled fonts in `assets/fonts/` (Open Sans and JetBrains Mono) are unmodified
upstream binaries distributed under the SIL Open Font License 1.1; their license
text is included at [`assets/fonts/OFL.txt`](assets/fonts/OFL.txt). Fonts and data
embedded through `typst-assets`, and the licenses of all Rust dependencies, are
covered in [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).
