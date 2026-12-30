# Specification (What & Why)

## 1. Problem Statement & Motivation

Writing technical notes, papers, and documentation in Markdown often forces an awkward compromise:

- **Plain-text editors** preserve exact Markdown and offer rock-solid undo/redo, but reading formatted prose, tables, and complex LaTeX equations requires a split preview pane.
- **Electron-based WYSIWYG editors** (such as MarkText or Typora) look clean and pleasant to write in, but carry heavy memory/startup overhead and often rely on rich-text DOM trees that can corrupt subtle Markdown constructs or break undo/redo consistency.

**Mark** exists to deliver the best of both worlds: a lightweight, native, GPU-accelerated Rust desktop editor using **GPUI** that looks as crisp and calm as MarkText, supports full Markdown + LaTeX math out of the box, and guarantees 100% lossless plain-text fidelity and full undo/redo.

---

## 2. Core Design Principles

1. **Single Plain-Text Source of Truth:** The raw UTF-8 Markdown buffer is never replaced by a lossy rich-text AST. What you save on disk is byte-for-byte what you edited.
2. **Contextual Reveal (Live Preview WYSIWYG):** Syntax punctuation disappears while reading and reappears smoothly when the cursor enters a span or block, keeping editing predictable without hidden DOM state.
3. **Zero External Runtime Dependencies:** Fonts (Open Sans, JetBrains Mono, New Computer Modern Math) and LaTeX math typesetting (`mitex` + `typst`) are compiled directly into the native binary.
4. **Universal Undo/Redo:** Every mutation—typing, deleting, toggling bold, clicking a task checkbox, indenting a list, editing a math block, or running Replace All—flows through one transactional history engine.
5. **Restrained, MarkText-Grade Typography:** Clean spacing, comfortable line measure (~780px), subtle contrast, and distraction-free chrome take priority over bloated toolbars.

---

## 3. Functional Requirements

### 3.1 Document Editing & Navigation
- **FR-1:** UTF-8 text editing with Unicode grapheme-aware cursor movement, Backspace, and Delete.
- **FR-2:** Standard keyboard navigation: character, word (`Ctrl+Left/Right`), visual wrapped line boundaries (`Home/End`), visual wrapped vertical movement (`Up/Down` with preserved column X), document boundaries (`Ctrl+Home/End`), and page scrolling (`PageUp/PageDown`).
- **FR-3:** Mouse interaction: click to place caret, drag to select, Shift+Click to extend selection, double-click to select word, triple-click to select line, and smooth scroll wheel.
- **FR-4:** Native IME / dead-key composition support (for accented characters and non-Latin input) via GPUI's `EntityInputHandler`.
- **FR-5:** Full clipboard support (`Copy`, `Cut`, `Paste`) operating on exact Markdown text.
- **FR-6:** Line-ending normalization (`\r\n` and `\r` normalized cleanly to `\n`).

### 3.2 Full Undo / Redo & Dirty Tracking
- **FR-7:** Unlimited transaction-based undo (`Ctrl+Z`) and redo (`Ctrl+Shift+Z` / `Ctrl+Y`).
- **FR-8:** Intelligent edit coalescing: rapid contiguous character inserts (or repeated Backspaces) within a ~450ms window coalesce into natural word/chunk steps; coalescing breaks on whitespace, newlines, cursor movement, formatting actions, paste, and file save.
- **FR-9:** Exact restoration of pre-edit and post-edit selections/caret positions on every undo and redo.
- **FR-10:** Accurate dirty-state tracking: undoing back to the exact saved revision clears the unsaved indicator (accent dot on the tab and `•` in the window title); undoing past it marks the document dirty again.

### 3.3 Full Markdown (CommonMark + GFM) Support
- **FR-11:** ATX Headings (`H1`–`H6`) with scaled typographic hierarchy and subtle rules under H1/H2, plus `Ctrl+1`–`Ctrl+6` / `Ctrl+0` shortcuts.
- **FR-12:** Inline formatting with contextual syntax hiding/reveal: **bold**, *italic*, ***bold italic***, ~~strikethrough~~, `inline code`, [links](https://example.com) (`Ctrl+Click` / `Cmd+Click` opens local Markdown files in tabs or switches to an already-open tab, jumps to `#section` headings within the current or target document via GFM slugs / `{#custom-id}`, and opens external URLs/files via the OS default handler), and footnote references (`[^1]`).
- **FR-13:** Reflowed, inter-word justified prose layout for paragraphs, list items (bullet, ordered, task), and blockquotes: soft `\n` breaks fold into spaces (preserving exact raw bytes in the buffer), CommonMark hard breaks (`\\\n` via `Shift+Enter`, or `  \n`) split visual lines while hiding `\` when unfocused, `Enter` starts a new paragraph (`\n\n`) in prose or continues/exits lists and blockquotes, and a stretch cap prevents excessive gaps on sparse lines. Blockquotes (`> `, including nested quotes) render with soft vertical accent bars.
- **FR-14:** Bullet lists (`-`, `*`, `+`), ordered lists (`1.`), and interactive GFM task lists (`- [ ]`, `- [x]`) with:
  - Hanging indents and nested depths (`Tab` / `Shift+Tab`).
  - Smart `Enter` (auto-continues markers, increments ordered numbers, exits list when pressing `Enter` on an empty item).
  - Direct mouse click on rendered checkboxes to toggle `[ ]` ↔ `[x]` as an undoable edit.
- **FR-15:** Fenced code blocks (```` ```lang ```` / `~~~`) rendered in styled rounded cards with language badges and `syntect` syntax highlighting (adapting to light/dark theme).
- **FR-16:** GFM tables with Left/Center/Right column alignments and content-weighted column widths: direct in-grid WYSIWYG cell editing with live inline formatting (**bold**, *italic*, `` `code` ``, clickable links, `$inline math$`, `<br>` line breaks), `Tab`/`Shift+Tab`/`Enter` cell & row navigation, cell boundary guardrails (auto-escaping `|` to `\|`, clamping Backspace/Delete inside cells), and a compact floating toolbar above the focused table (`+Row`, `−Row`, `+Col`, `−Col`, `Left`/`Center`/`Right`, `Format`, `Source` toggle, `Delete`).
- **FR-17:** Thematic breaks (`---`, `***`, `___`), footnote definitions (`[^1]: ...`), and standalone local image blocks (`![alt](path)`).

### 3.4 Mathematics / LaTeX Support
- **FR-18:** Inline LaTeX math (`$...$`): rendered inline at baseline inside prose when unfocused; reveals editable `$...$` source when the cursor enters it.
- **FR-19:** Display LaTeX math (`$$...$$`): rendered centered when unfocused; clicking or moving the cursor into it opens a MarkText-style split card showing the editable LaTeX source above a live-updated rendered preview.
- **FR-20:** Support for standard LaTeX math constructs via `mitex` + `typst`: fractions, roots (`\sqrt`, `\sqrt[n]`), integrals, summations, limits, Greek symbols, matrices (`pmatrix`, `bmatrix`, `vmatrix`, etc.), piecewise `cases`, `\text{...}`, `\mathbf`, `\mathbb`, `\mathcal`, `\mathfrak`, `\binom`, and aligned equations.
- **FR-21:** Clear, non-crashing error feedback for invalid LaTeX math and Mermaid diagrams: unfocused broken `$$...$$` and ```` ```mermaid ```` blocks render a red-tinted card with the raw source on top (highlighting the localized offending token or line when available) and the error message below—matching the focused split card—while broken inline `$...$` shows a red wavy underline and reports the error in the status bar when focused, and headless CLI syntax/link validation (`mark --check` / `--lint [--strict] [--json] <files...>`) reports math/Mermaid errors and broken local link/anchor/image warnings for CI and LLM-assisted editing.

### 3.5 Workspace, Search & Visual Polish
- **FR-22:** Native Open / Save / Save As dialogs (starting in the active document's directory, or launch working directory when untitled), CLI file argument support (`mark path/to/file.md`, including `--` end-of-options), and standard CLI discovery (`--help` / `-h`, `--version` / `-V`, and mode-specific `--help`).
- **FR-23:** Toggleable Outline / Table-of-Contents sidebar displaying all document headings and jumping/scrolling directly to any clicked section.
- **FR-24:** Incremental Find bar (`Ctrl+F`) with match highlighting, active match emphasis, and Next/Previous navigation.
- **FR-25:** Light ("MarkText Paper") and Dark ("MarkText Graphite") themes, plus font zoom (`Ctrl+=` / `Ctrl+-` / `Ctrl+Shift+0`).
- **FR-26:** Subtle status bar displaying cursor line/column, word count, character count, zoom percentage, Ctrl-hover link target previews, and tone-colored save/error/action feedback.
- **FR-27:** Native vector PDF export (`Ctrl+Shift+E`, `Ctrl+Alt+E` with TOC, toolbar `Export ▾` menu, or `--export-pdf [--toc] [--toc-depth N] [--toc-pagebreak]` CLI) powered by `pulldown-cmark` + `mitex` + `typst-pdf`, and pure-Rust Word `.docx` export (`Ctrl+Alt+Shift+E`, toolbar `Export ▾` menu, `--export-docx [--template FILE | --reference-doc FILE] [--toc] [--toc-depth N] [--toc-pagebreak] [--math-images]` CLI, plus `--export-docx-template [OUTPUT.docx]` to generate a customizable starter template) supporting native Office Math (OMML) equations with automatic or opt-in high-DPI image fallback, dual-embedded SVG + PNG Mermaid diagrams and local `.svg`/raster images, tables, footnotes, syntax-highlighted code blocks, Level 2 corporate `.docx`/`.dotx` templates (`DocxStyleMap` / `DocxTemplate` preserving template styles, theme, fonts, numbering, page setup, and verbatim headers/footers with embedded logos while failing loudly on missing/invalid templates), and shared YAML front-matter (`--- ... ---`, collapsed to a single-line `Metadata` capsule by default with initial cursor placed after it, expanding to syntax-colored editable YAML on click with a clickable `Collapse` header, plus `Insert Front-Matter` in the `Export ▾` menu and value/template validation in `--check`) supporting `title`, `subtitle`, `author`, `date`, `version`, running `header` / `header_right` / `footer`, `page_numbers` / `page_number_format`, `title_block` / `title_page`, `paper`, `margin`, `font_size`, `justify`, `number_sections`, `toc` / `toc_depth` / `toc_page_break`, and `docx_template`.
- **FR-28:** Multi-document tabs (`TabManager`): edit multiple Markdown files simultaneously, each with independent buffer, cursor/selection, scroll position, parsed Outline, and full undo/redo history; smart open (multi-file picker & CLI, duplicate focus, pristine untitled reuse); drag-and-drop tab reordering with a floating tab preview and accent insertion indicator (canceling on Escape or release outside the tab strip); one-click / middle-click / `Ctrl+W` close with unobtrusive inline **Save / Discard / Cancel** prompt for unsaved tabs.
- **FR-29:** Pure-Rust Mermaid diagram support (` ```mermaid ` blocks, `Ctrl+Shift+G` / `Diagram` button): renders flowcharts, sequence, state, class, ER, pie, Gantt, mindmap, gitGraph, and more in Light and Dark themes with live editing preview and vector SVG embedding in exported PDFs and DOCX documents.
- **FR-30:** External file-change detection: monitors open file-backed tabs on window activation and via a lightweight periodic metadata poll; auto-reloads clean tabs (as a single undoable transaction), surfaces an inline **Reload from Disk / Keep Mine** banner on dirty conflicts, and preserves deleted files in memory with a **Save / Dismiss** banner.
- **FR-31:** OS file drag-and-drop (`gpui::ExternalPaths`): dragging Markdown/text files onto the window highlights the drop target and opens them in tabs (avoiding duplicates & reusing pristine untitled tabs); dragging local images inserts Markdown image links at the cursor.
- **FR-32:** Interactive vertical scrollbar on the editor viewport (auto-hidden when content fits, smooth thumb drag & track click-to-jump without sticky drag, plus VS Code-style red error and amber warning overview markers driven by debounced off-thread document diagnostics with click-to-jump, clickable status-bar diagnostic badge, and `F8` / `Shift+F8` next/previous problem navigation) and vertically scrollable Outline sidebar toggled from the top-left corner of the editor viewport.
- **FR-33:** Lightweight Git revision gutter for tracked files inside a Git repository: displays uncommitted changes against `HEAD` in the left margin outside the reading column (green vertical bar for added blocks, blue vertical bar for modified blocks, small red tick for deletions; nothing shown for untracked/new or non-repository files), updates live as you edit and refreshes automatically after external commits/reloads, supports hunk-to-hunk navigation (`F7` / `Shift+F7` and a status-bar change counter pill with `↑`/`↓` controls), and shows a passive, bounded previous-content (`HEAD`) preview card when hovering a modified bar or deletion tick without interrupting normal text editing.

---

## 4. Non-Functional Requirements

- **Responsiveness:** Viewport-virtualized layout, content-addressed code highlighting, and a 4,096-entry true-LRU math cache keep scrolling smooth (60–120 FPS) even on 1,000+ line math-heavy technical documents.
- **HiDPI Crispness:** Text (via GPUI's GPU glyph atlas), LaTeX math, and Mermaid diagrams (rasterized at `window.scale_factor()`) must remain sharp on 1x, 1.5x, and 2x displays.
- **Portability:** Pure-Rust core with bundled fonts, cross-platform application icons (`com.soccasys.mark` across Linux X11/Wayland `.desktop`, macOS `Mark.app` + runtime Dock icon, and Windows embedded `.ico`), and GPUI's native backends (Linux Wayland & X11, macOS Metal with native traffic lights, Windows Direct3D 11 with Snap Layouts).
- **Testability:** Core editing, undo/redo, Markdown parsing/projection, LaTeX rendering, Mermaid rendering, PDF & DOCX export, external-change detection, and Git diff/gutter classification run headlessly in `cargo test`.

---

## 5. Explicit Non-Goals (Keeping It Simple)

To keep Mark focused and maintainable, the following are deliberately out of scope:
- Full IDE project explorer, full Git client/staging UI, or plugin scripting engine.
- Real-time collaborative editing (CRDTs) or cloud sync.
- Arbitrary HTML/CSS embedding or raw LaTeX document preambles (`\usepackage{...}`).
- Rich-text DOM serialization that rewrites or reformats untouched Markdown.
