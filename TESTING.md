# Testing Strategy & Test Plan

## 1. Testing Strategy

Because Mark cleanly separates its headless Rust core (`editor`, `markdown`, `math`) from the GPUI rendering shell (`ui`), nearly all high-risk correctness logic—UTF-8 rope editing, undo/redo invariants, Markdown parsing, bidirectional offset projection, and real LaTeX → Typst → RGBA rasterization—is verified automatically via fast, deterministic `cargo test` integration suites with **zero display server or GPU dependency**.

### Testing Pyramid

```text
          ┌───────────────────────────────────────┐
          │   Manual / Interactive GPUI QA        │  Visual polish, HiDPI,
          │   (Real Window, Mouse, IME, Scroll)   │  scrolling, file dialogs
          ├───────────────────────────────────────┤
          │   Integration Suites (tests/*.rs)     │  Real mitex+typst,
          │   • editor_history.rs                 │  pulldown-cmark, syntect,
          │   • markdown_projection.rs            │  250-step undo/redo fuzz
          │   • math_rendering.rs                 │
          ├───────────────────────────────────────┤
          │   Core Invariant & Property Checks    │  UTF-8 char boundaries,
          │   (Embedded in integration suites)    │  zero-gap lines, monotonic
          │                                       │  display <-> buffer maps
          └───────────────────────────────────────┘
```

---

## 2. Automated Test Suites

Run all automated tests with:

```bash
cargo test
```

### 2.1 Editor & Undo/Redo Suite (`tests/editor_history.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `buffer_normalizes_crlf_and_handles_unicode` | `\r\n` / `\r` normalization to `\n`, line indexing, and exact UTF-8 ↔ UTF-16 round-tripping across accented Latin and astral emoji (`👋`, `🌍`). |
| `undo_redo_coalesces_typing_and_breaks_on_whitespace_or_timeout` | Rapid typing coalesces into word-level undo chunks; whitespace breaks coalescing; step-by-step Undo and Redo restore exact buffer text and cursor positions. |
| `dirty_state_tracks_saved_revision_across_undo_redo` | Saving clears dirty; subsequent edits set dirty; undoing back to saved revision clears dirty; undoing past it sets dirty; redoing back clears dirty; file reload matches disk byte-for-byte. |
| `formatting_commands_and_undo_work_cleanly` | Bold wrap/unwrap toggle, Heading H1 → H2 → toggle-off paragraph, clickable task checkbox `[ ]` ↔ `[x]` toggle, and undoability of each action. |
| `smart_enter_continues_and_exits_lists_and_quotes` | Ordered list auto-increment (`1.` → `2.`), exiting list on empty item, task list continuation (`- [x]` → `- [ ]`), and blockquote continuation (`> `). |
| `find_and_replace_all_is_single_undoable_transaction` | Case-insensitive multi-match search, atomic `replace_all`, single-step Undo restoring original casing, and Redo. |
| `loading_new_document_always_advances_buffer_version` | Verifies replacing a buffer with `load_str` always yields a strictly new buffer version so parsed blocks and Outline refresh immediately. |
| `randomized_undo_redo_invariant_stress_test` | Deterministic 250-operation fuzz test mixing typing, Unicode/emoji, backspaces, deletes, random cursor jumps, selections, bold toggles, and heading changes across random timestamps. Verifies UTF-8 char-boundary safety after every step, full unwind to exact initial text, and full redo to exact final text & selection. |

### 2.2 Markdown Parsing & Projection Suite (`tests/markdown_projection.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `parses_welcome_document_with_zero_line_gaps` | Parses `samples/welcome.md` and asserts **zero gaps and zero overlaps** across `0..buffer.line_count()`, plus detection of headings, outline items, blockquotes, task/ordered lists, Rust code blocks, display math, inline math, links, tables, thematic breaks, and footnotes. |
| `parses_gfm_table_alignments_and_rows` | Verifies Left/Center/Right column alignments, header row flag, and exact cell extraction on GFM tables. |
| `parses_toc_marker_as_dedicated_visual_block` | Verifies standalone `[TOC]` and `[[_TOC_]]` lines parse into `VisualBlockKind::TableOfContents`. |
| `projection_hides_syntax_when_unfocused_and_reveals_when_focused` | Verifies delimiters (`**`, `*`, `` ` ``, `[...](url)`) hide when cursor is outside the span, and reveal ONLY for the span touched by the cursor while sibling spans remain hidden. |
| `projection_inline_math_slots_and_utf8_byte_mapping_invariants` | Verifies collapsed inline math reserves NBSP slots, focused inline math reveals `$...$`, and every `display_text` char boundary maps monotonically to a valid UTF-8 buffer char boundary across accented characters and emoji. |
| `syntax_highlighter_highlights_rust_code` | Verifies `syntect` produces non-empty highlight spans for Rust code in both Light and Dark themes. |
| `multiline_paragraphs_lists_and_blockquotes_reflow_soft_breaks_and_preserve_invariants` | Verifies multi-line paragraphs, indented list items, and blockquotes merge into reflowed blocks, fold soft `\n` breaks into single spaces, preserve cross-line bold/link spans, and uphold zero-gap & monotonic UTF-8 invariants. |
| `hard_breaks_split_segments_and_contextually_reveal_backslash` | Verifies CommonMark `\\\n` and `  \n` hard breaks split visual segments, hide markers when unfocused, reveal `\` on focus, and do not treat escaped `\\` as a hard break. |
| `list_item_continuation_after_display_math_stays_aligned_with_bullet` | Verifies indented paragraphs after `$$...$$` display math stay aligned with their enclosing top-level or nested list item (`VisualBlockKind::ListContinuation`), padded list markers (`*   `, `1.  `) hide extra spaces cleanly, and unindented text exits back to a regular paragraph. |
| `attached_multiline_display_math_survives_blank_lines_and_list_markers` | Verifies attached multi-line display math blocks (`$$\begin{aligned} ... \end{aligned}$$`) stay intact even when containing blank lines or lines starting with `- `. |

### 2.3 LaTeX / MiTeX + Typst Math Suite (`tests/math_rendering.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `mitex_converts_common_latex_expressions` | Verifies `mitex::convert_math` succeeds on Euler's identity, quadratic formula, Gaussian integral, matrices, and summations. |
| `typst_renders_display_and_inline_math_with_visible_ink` | End-to-end `mitex` → `typst::compile` → `typst_render::render` → `rendered_math_to_gpui` across 9 representative inline and display equations (`e^{i\pi}+1=0`, `\frac`, `\sqrt`, `\sqrt[3]`, `\int`, `\mathbf`, `pmatrix`, `bmatrix`, `cases` + `\text{if }`, `\sum` + `\mathbb{N}`, `\binom`, `\mathcal`, `\mathfrak`). Asserts non-trivial pixel dimensions, valid RGBA byte length, visible non-transparent ink pixels, and BGRA `RenderImage` conversion. |
| `hidpi_scale_factor_scales_pixel_dimensions` | Verifies `2.0` scale factor produces ~2× pixel dimensions while keeping logical display dimensions constant. |
| `empty_math_returns_clean_error_without_panicking` | Verifies blank/whitespace LaTeX returns a clean `Err` rather than panicking. |
| `math_cache_tracks_hits_misses_and_evicts_at_capacity` | Verifies cache hit/miss counters, whitespace normalization in cache keys, and bounded eviction at capacity. |
| `all_mitex_default_spec_math_entries_compile_on_typst_0_15` | Iterates over every math symbol, command, and environment in `mitex_spec_gen::DEFAULT_SPEC` (~960 entries) and verifies 100% compile cleanly on Typst 0.15 with zero errors. |
| `extended_engineering_and_ams_latex_macros_compile_cleanly` | Verifies extended engineering, trig/hyperbolic, linear algebra, probability, ML, and AMS/mathtools macros and environments (`\atan2`, `\atan`/`\asin`/`\acos`, `\sgn`, `\tr`, `\diag`, `\argmin`, `\operatorname*`, `\begin{array}{cc}`, `subarray`, `dcases`, `rcases`, `pmatrix*`, `*smallmatrix`, `Vmatrix`, `gather*`, `gathered*`, `aligned*`, `split*`, `alignedat*`, `multlined`, `xxalignat`, `displaymath`, optional `[t]`/`\\[4pt]`/`\\*` stripping while preserving real math brackets, `\intertext`/`\shortintertext`, `\displaybreak`, `\noalign`, `\hfill`, `\cr`, `\hbar`, `\cap`, `\oplus`, `\langle`/`\rangle`, `\llbracket`/`\rrbracket`, `\xrightarrow`, `\boxed`, etc.) compile cleanly. |
| `inline_math_fractions_and_tall_expressions_are_not_vertically_clipped` | Renders inline fractions (including the quadratic formula and nested fractions), sums, and comma expressions at 2× HiDPI and asserts zero ink touches the top or bottom pixel edges (verifying full unclipped ink bounds). |

### 2.4 Typst PDF Export Suite (`tests/pdf_export.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `exports_welcome_showcase_document_to_valid_pdf` | Converts `samples/welcome.md` end-to-end via `pulldown-cmark` → `mitex` → `typst` → `typst-pdf` and asserts valid `%PDF-` header, `%%EOF` trailer, and embedded font/math payload size. |
| `exports_edge_cases_special_chars_broken_math_and_local_image_to_pdf` | Exercises Typst-reserved prose characters (`# $ * _ @ < > [ ] \ ~ /`), nested task/ordered lists, fenced code containing triple backticks, GFM tables with inline math, footnotes, a real local PNG image, and intentionally invalid LaTeX (verifying graceful fallback without aborting export). |
| `exports_pdf_with_explicit_toc_marker_and_auto_toc_option` | Verifies both explicit `[TOC]` marker placement (with un-outlined single leading H1 title) and export-time `include_toc: true` + `toc_page_break: true` compile cleanly into valid PDFs. |
| `pdf_export_justifies_prose_spaces_h3_cleanly_and_preserves_list_numbering_across_math` | Verifies justified PDF body prose (with ragged-right headings & table cells), balanced H3–H6 heading spacing, x-height-matched inline code (`1.21em` canceling Typst's `0.8em` raw shrink), indented display math inside list items preserving ordered list numbering, and properly separated nested lists. |

### 2.5 Multi-Document Tab Suite (`tests/tab_management.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `multiple_tabs_maintain_independent_buffers_outlines_scroll_and_undo_history` | Independent buffers, parsed outlines, scroll offsets, and undo stacks across simultaneous tabs. |
| `open_file_reuses_pristine_untitled_and_avoids_duplicates` | Opening into an untouched untitled tab replaces it cleanly; opening a second file opens a new tab; re-opening an already-open file focuses its existing tab. |
| `closing_dirty_tab_requests_confirmation_and_closing_last_tab_spawns_fresh_untitled` | Closing an unsaved tab switches to it and triggers `NeedsConfirmation`; Cancel keeps it; Discard removes it; closing the last remaining tab creates a fresh untitled tab. |
| `tab_cycling_wraps_around_cleanly` | `next_tab()` / `prev_tab()` wrap cleanly across open tabs. |
| `drag_and_drop_opens_markdown_files_inserts_images_and_skips_unsupported` | Verifies dropped `.md`/`.markdown` files open in tabs, dropped `.png` images insert relative Markdown image links, and unsupported binary files are skipped cleanly. |
| `move_tab_reorders_tabs_and_preserves_active_tab_and_state` | Verifies `TabManager::move_tab` reorders active and inactive tabs in either direction while keeping `active_index`, scroll offset, and dirty state attached to the active tab, and ignores no-op/out-of-bounds indices. |
| `move_tab_to_slot_handles_all_insertion_gaps_and_noops` | Verifies `effective_drop_slot` and `move_tab_to_slot` across all insertion gaps (`0..=len`), adjacent self-edge no-ops, trailing end-of-strip drops, single-tab disabling, and `pending_close_tab_id` preservation. |

### 2.6 Mermaid Diagram Suite (`tests/mermaid_rendering.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `parses_mermaid_fenced_blocks_as_dedicated_visual_blocks` | Verifies ```` ```mermaid ```` fences parse into `VisualBlockKind::Mermaid` with exact diagram body. |
| `renders_multiple_mermaid_diagram_types_to_svg_and_gpui_bitmaps` | End-to-end rendering of Flowchart, Sequence, State, Class, and Pie diagrams in both Light and Dark themes to SVG, HiDPI premultiplied RGBA bitmaps with visible ink, and BGRA GPUI `RenderImage`s. |
| `mermaid_cache_tracks_hits_misses_and_bounds_capacity` | Verifies hit/miss tracking, whitespace normalization, and bounded eviction. |
| `empty_mermaid_returns_clean_error` | Verifies blank diagram input returns an error cleanly. |
| `mermaid_diagrams_export_cleanly_to_typst_pdf` | Verifies Mermaid blocks embed as vector SVG inside Typst-generated PDFs. |
| `samples_diagrams_showcase_renders_and_exports_to_pdf` | Verifies all showcase diagrams in `samples/diagrams.md` (flowcharts with subgraphs, simple/composite/fork-join/TCP state machines, sequence, class, ER, pie, mindmap) validate, render cleanly in Light & Dark themes, and export to PDF. |
| `invalid_mermaid_reports_structured_diagnostic_with_line_number` | Verifies `merman` parse errors report structured `DiagramDiagnostic` messages with exact 1-based line numbers. |

### 2.7 External File-Change Suite (`tests/external_changes.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `clean_tab_auto_reloads_on_external_disk_change_and_supports_undo` | Clean tab auto-reloads updated disk bytes, refreshes its Outline, stays clean, and recovers pre-reload content on `undo()`. |
| `dirty_tab_shows_conflict_banner_and_supports_keep_mine_and_reload` | Dirty tab preserves local edits on external change, flags `ModifiedOnDisk`, supports **Keep Mine** (suppressing re-alerts until a subsequent disk change), and supports undoable **Reload from Disk**. |
| `deleted_file_marks_dirty_and_shows_deleted_banner_without_losing_buffer` | External file deletion keeps buffer intact, marks tab dirty, flags `DeletedOnDisk`, and clears banner when re-saved. |
| `self_save_and_identical_rewrite_produce_no_false_positives` | Mark's own saves and identical byte rewrites produce zero spurious external-change events. |

### 2.8 Link Navigation & Heading Anchor Suite (`tests/link_navigation.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `gfm_slug_and_duplicate_heading_matching` | Verifies GFM heading slugs across numbered headings, inline Markdown (`**bold**`, `` `code` ``, `[links]`), Unicode/percent-decoding, duplicate suffixes (`-1`, `-2`), trailing ATX hashes, collapsed-hyphen fallback (`#a-b` → `## A & B`), and explicit `{#custom-id}` attributes. |
| `resolves_local_markdown_anchors_file_uris_and_external_urls` | Verifies classification of `#anchors`, relative/parent/`file://` Markdown links with `%20` and fragments, missing local files (not passed to OS opener), non-Markdown local files, web/mailto URLs, and untitled fallback resolution. |
| `cross_file_link_opens_or_switches_tab_without_losing_edits_and_finds_target_heading` | Verifies `other.md#section` opens or switches to an existing dirty tab without duplicating or discarding unsaved edits and resolves the target heading offset. |
| `focused_link_projection_exposes_full_span_as_clickable` | Verifies unfocused links expose only their label as clickable while focused links expose the full revealed `[label](url)` span. |
| `helpers_percent_decode_slug_and_hover_preview` | Verifies UTF-8 percent-decoding, slug generation, and hover preview labels. |

### 2.9 WYSIWYG Table Editing Suite (`tests/table_editing.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `parses_table_grid_with_escaped_pipes_inline_code_and_empty_cells` | Verifies exact pipe scanning across `\|` escapes, `` `a | b` `` inline code, and safe insertion offsets inside empty padded cells (`|   |`). |
| `tab_and_enter_navigation_appends_and_exits_empty_rows` | Verifies `Tab` / `Shift+Tab` cell traversal, automatic row append at the last cell, and `Enter` removing an empty trailing row to exit below the table. |
| `structural_table_edits_are_atomic_and_undoable` | Exercises `+Col`, `AlignCenter`, `+Row`, `−Row`, `−Col`, `Format`, and `DeleteTable` and verifies full undo unwind restores the exact initial Markdown byte-for-byte. |
| `cell_br_splitting_and_contextual_reveal_and_sanitization` | Verifies `<br>` / `<br/>` / `<br />` splitting (ignoring `` `<br>` `` in inline code), contextual `<br>` reveal, inline link projection inside cells, and `|` / `\n` input sanitization. |
| `content_weighted_column_widths_respect_bounds_and_sum_to_total` | Verifies proportional column sizing with min/max clamps and exact total width sum across 3-column and 10-column tables. |

### 2.10 Diagnostics & Headless CLI Linter Suite (`tests/lint_and_diagnostics.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `localizes_common_latex_errors_accurately` | Verifies `localize_latex_error` & `MathEngine::validate_latex` localize unclosed/extra braces, unmatched `\left`/`\right`, and unknown MiTeX/Typst macros (`\frca`), and verifies `\partial`, `\!`, and `\pmod{...}` compile cleanly in Typst 0.15. |
| `linter_classifies_math_and_mermaid_as_errors_and_links_as_warnings` | Verifies `lint_markdown_files` classifies inline/display math and Mermaid failures as `Error`s and broken local links, same-file/cross-file `#section` anchors, and missing local images as `Warning`s, plus human caret output and JSON output. |
| `strict_mode_distinguishes_warnings_from_errors_and_welcome_sample_has_zero_errors` | Verifies `has_failures(strict)` behavior and confirms `samples/welcome.md` passes with zero math/Mermaid errors. |
| `lint_validates_frontmatter_docx_template_path` | Verifies `mark --check` passes for a valid relative `docx_template:` path and reports a line-accurate `Error[front-matter]` diagnostic when the template is missing or unreadable. |

### 2.11 YAML Front-Matter & Print Layout Suite (`tests/frontmatter.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `parses_valid_yaml_front_matter_and_rejects_prose_between_thematic_breaks` | Verifies parsing of all curated metadata/layout keys (quoted strings, inline comments, hyphen/underscore aliases, paper normalization, unknown custom keys), zero-gap block partitioning, and rejection of regular prose between two `---` thematic breaks. |
| `linter_warns_on_invalid_known_keys_and_ignores_unknown_keys` | Verifies `mark --check` warns on malformed values for known keys (`paper`, `margin`, `font_size`, `toc_depth`, `justify`) with exact line numbers while ignoring unknown user keys (`tags`). |
| `pdf_export_applies_front_matter_headers_footers_title_page_and_section_numbering` | Verifies cover page (`title_page: true`), auto title block (only when no leading `# H1`), running header/footer rules, `header: false` opt-out, section numbering, TOC, and clean Typst PDF compilation. |
| `insert_front_matter_command_prepends_template_and_is_undoable` | Verifies `Insert Front-Matter` pre-fills `title:` from leading `# H1`, keeps `Enter` inside front-matter as single `\n`, and unwinds cleanly on `undo()`. |
| `opening_document_with_front_matter_places_cursor_at_first_body_character` | Verifies loading a document with YAML front-matter places the initial caret on the first body character after the closing `---` (and trailing blank lines), keeping the capsule collapsed by default. |

### 2.12 Pure-Rust Word DOCX Export Suite (`tests/docx_export.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `exports_welcome_showcase_to_valid_docx_with_omml_and_mermaid` | Exports `samples/welcome.md` in default OMML mode, validates all required OOXML ZIP parts, native `<m:oMath>` / `<m:oMathPara>` equations, dual-embedded Mermaid PNG + `asvg:svgBlip` SVG, tables, hyperlinks, task boxes, code blocks, and real Word footnotes. |
| `exports_welcome_showcase_in_math_image_mode` | Exports `samples/welcome.md` with `DocxMathMode::Image`, verifying zero OMML nodes and high-DPI PNG math + Mermaid media embedding. |
| `exports_local_raster_svg_mermaid_broken_math_and_frontmatter` | Exercises local `.png` + local `.svg` (PNG fallback + `asvg:svgBlip`), Mermaid state diagram, cover page (`title_page: true`), section numbering, Word TOC field + `updateFields`, US Letter page layout, `#anchor` bookmarks, and graceful broken-LaTeX degradation. |
| `omml_converter_covers_common_latex_constructs_and_rejects_unknown_macros` | Verifies LaTeX → OMML conversion across fractions, roots, scripts, integrals, sums, binomials, matrices, `cases`, limits, accents, `\mathbb`, and clean `Err` fallback on unknown macros. |
| `custom_docx_template_style_map_is_honored` | Verifies passing a custom `DocxTemplate` / `DocxStyleMap` rebinds headings, body, quotes, code blocks, inline code, and tables to custom Word style IDs. |
| `exports_samples_diagrams_showcase_to_docx` | Exports `samples/diagrams.md` and verifies all 9+ Mermaid diagrams embed cleanly as PNG + vector SVG pairs. |
| `starter_docx_template_roundtrips_cleanly` | Generates Mark's starter `.docx` reference template, reloads it via `DocxTemplate::from_file`, exports `samples/welcome.md` through it, and verifies every XML and `.rels` part parses cleanly. |
| `external_dotx_template_honors_localized_styles_media_and_precedence_1a_2a` | Exercises a `.dotx` template with localized/short style IDs (`a`, `1`, `2`, `aa`, `a5`), automatic heading numbering (`<w:numPr>`), default + first-page headers with embedded logo PNG, `fontTable.xml`, existing list numbering, and `settings.xml`: verifies canonical `<w:name>` matching, fallback style injection based on `a`, non-colliding `mark_image*` and `numbering.xml` IDs, template precedence over front-matter geometry/headers/footers, `docProps/core.xml` population, and XML well-formedness. |
| `frontmatter_docx_template_resolves_relative_and_errors_when_missing` | Verifies relative `docx_template:` resolution from YAML front-matter and confirms missing or corrupt templates fail loudly with `DocxExportError::Template`. |

### 2.13 Headless CLI & Help Suite (`tests/cli_help.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `top_level_help_long_and_short_succeed` | Executes the compiled `mark` binary with `--help` and `-h`, asserting exit code `0`, empty stderr, and presence of `USAGE:`, mode flags, and `EXAMPLES:`. |
| `top_level_version_long_and_short_succeed` | Executes `mark --version` and `mark -V`, asserting exit code `0` and exact `mark <version>` output. |
| `mode_specific_help_succeeds` | Verifies `--help` and `-h` for `--check`, `--lint`, `--export-pdf`, `--export-docx`, and `--export-docx-template` exit `0` with mode-specific options. |
| `unknown_options_exit_with_code_2` | Verifies unknown flags at top level and inside `--check`, `--export-pdf`, and `--export-docx` exit with status `2` and print an `Unknown option:` message with a `--help` hint. |
| `cli_export_docx_template_and_missing_template_error` | Exercises `mark --export-docx-template`, `mark --export-docx --template`, and verifies `--reference-doc=<missing>` exits non-zero with a clear `DOCX template error`. |

### 2.14 Git Revision Gutter & Navigation Suite (`tests/git_gutter.rs`)

| Test Case | What It Verifies |
| :--- | :--- |
| `untracked_and_non_repo_files_return_no_git_head` | Verifies files outside Git repositories, files in repos with no commits, and newly created untracked files return `None` from `load_git_head_text` so no revision bars are drawn. |
| `tracked_nested_and_spaced_files_load_head_and_refresh_after_commit` | Exercises a real temporary Git repository with nested paths, filenames containing spaces, and committed CRLF line endings; verifies LF normalization, live unsaved `Modified`/`Added` hunks, and clean reset after committing. |
| `block_gutter_classification_maps_added_modified_and_deletions_cleanly` | Verifies `classify_block_git_gutter` marks edited blocks as `Modified` with hover preview hunks, upgrades multi-line blocks with interior deletions to `Modified` with preview, marks added blocks as `Added` without dangling bars on leading blank lines. |
| `deletion_between_blocks_and_at_eof_attach_once` | Verifies pure deletions between unchanged blocks and at EOF (with or without trailing newline) emit exactly one boundary deletion marker. |
| `tab_git_hunk_navigation_steps_and_wraps` | Verifies `DocumentTab::next_git_hunk_from` steps forward/backward across hunks and wraps cleanly around document boundaries. |

### 2.15 Unit Tests & On-Demand Performance Benchmark

- **Library unit tests (`src/git.rs`, `src/ui/workspace.rs`, `src/ui/editor_element.rs`, `src/ui/icon.rs`):**
  - `src/git.rs` — verifies pure-Rust Myers line diffing across identical/CRLF documents, additions, deletions (mid-file and EOF), modifications, multi-hunk ordering, hunk navigation wrap-around, and bounded hover-preview formatting.
  - `embedded_app_icons_decode_cleanly` & `platform_icon_containers_and_metadata_are_valid` — validates embedded `mark-128.png` RGBA/BGRA decoding & clean corner alpha, multi-size `mark.ico` and Apple `mark.icns` container headers, `com.soccasys.mark.desktop`, and `Info.plist`.
  - `all_default_key_bindings_parse_cleanly` — validates every GPUI `KeyBinding` string in `default_key_bindings()`.
  - `dialog_starting_dir_prefers_active_file_parent_and_resolves_relative_paths` — verifies Open / Save As / PDF export starting-directory resolution for absolute paths, bare relative CLI filenames, nested relative paths, and untitled tabs.
  - `scrollbar_hidden_when_content_fits_viewport` & `scrollbar_geometry_and_drag_mapping_are_accurate` — verifies scrollbar visibility, thumb clamping, and drag-to-scroll mapping.
  - `scrollbar_markers_map_lines_coalesce_nearby_and_prioritize_errors` — verifies scrollbar diagnostic tick vertical mapping across multi-block documents, 4px coalescing, and `Error`-over-`Warning` priority.
  - `apply_row_heights_expands_only_rows_with_tall_inline_math` — verifies tall inline math expands only its own visual row while preserving standard line height on sibling rows and cumulative `y_offset` alignment.
- **Large-document profiler (`tests/perf_profile.rs`, `#[ignore]`):**
  - Run on demand against any Markdown file:
    ```bash
    MARK_BENCH_FILE=path/to/large.md cargo test --test perf_profile -- --ignored --nocapture
    ```

---

## 3. Core Invariants

Every change to Mark must preserve these five invariants:

1. **UTF-8 Boundary Safety:** `Selection::anchor`, `Selection::head`, and every `ProjectedLine::display_to_buffer` output must always lie on a valid UTF-8 character boundary within `0..=buffer.len_bytes()`.
2. **Zero-Gap Line Partitioning:** `ParsedDocument::blocks` must partition `0..buffer.line_count()` contiguously with no gaps and no overlaps for *any* arbitrary text input.
3. **Lossless Undo/Redo Reversibility:** For any sequence of commands `C_1..C_n`, undoing all transactions must reproduce the exact initial buffer byte-for-byte, and redoing all transactions must reproduce the exact final buffer and selection.
4. **Non-Panicking Partial Syntax:** Mid-typed, incomplete, or invalid Markdown/LaTeX (unclosed `**`, unclosed ```` ``` ````, unclosed `$$`, `\frac{1}{`) must never panic the parser, projector, or math renderer.
5. **Monotonic Projection Maps:** `display_to_buffer` and `buffer_to_display` must be monotonically non-decreasing across every line.

---

## 4. Manual Interactive QA Checklist

Run `cargo run` (opens `samples/welcome.md`) and verify:

- [ ] **Typography & Fonts:** Body renders in crisp Open Sans, headings scale cleanly with H1/H2 bottom rules, code renders in JetBrains Mono, and the column stays centered at ~780px as the window resizes.
- [ ] **Live Preview Reveal:** Clicking into `**bold**`, `*italic*`, `` `code` ``, or `[link](url)` reveals muted syntax delimiters; moving away hides them cleanly.
- [ ] **Inline & Display Math:** Euler's identity and the quadratic formula render inline inside prose; clicking a display equation opens the source editor + live-updating Typst preview; editing `\sqrt{\pi}` updates the preview live; pressing `Ctrl+Z` reverts it.
- [ ] **Interactive Task Checkboxes:** Clicking `- [ ]` toggles to checked blue box with `✓`; pressing `Ctrl+Z` unchecks it.
- [ ] **GFM Tables (In-Grid WYSIWYG):** Click directly into any cell to edit live with proportional columns, inline bold/code/links/math, and `<br>` line breaks (`Shift+Enter`); navigate cells via `Tab`/`Shift+Tab`/`Enter`/arrows; use the floating table bar (`+Row`, `−Row`, `+Col`, `−Col`, `Left`/`Center`/`Right`, `Format`, `Source`/`WYSIWYG` toggle, `Delete`) and verify every edit undoes cleanly with `Ctrl+Z`.
- [ ] **Outline Sidebar & Scrollbar:** Clicking the top-left `☰` button in the editor viewport (or `Ctrl+\`) toggles the scrollable Outline sidebar; dragging the vertical scrollbar scrolls smoothly only while the left mouse button is held and stops immediately on release; introducing a broken equation or Mermaid block surfaces red overview markers on the scrollbar track and a clickable error counter in the status bar (`F8` / `Shift+F8` or clicking a marker jumps directly to the error).
- [ ] **Find Bar:** `Ctrl+F` opens find bar, typing highlights all matches, `Enter` cycles matches, `Esc` closes and returns focus to the editor.
- [ ] **Themes & Zoom:** `Ctrl+Shift+D` switches cleanly between Light and Dark themes (including code highlighting, math ink, and Mermaid diagrams); `Ctrl+=` / `Ctrl+-` / `Ctrl+Shift+0` scales fonts and math cleanly.
- [ ] **File I/O & Dirty State:** Editing shows the accent dot before the tab title and enables the `Save` button; `Ctrl+Z` back to original clears the unsaved dot and disables `Save`; `Ctrl+S` saves cleanly via native dialog.
- [ ] **Mermaid Diagrams, PDF & DOCX Export:** Clicking a ```` ```mermaid ```` diagram opens the live source + preview card; `Export ▾` exports crisp vector PDFs (with optional clickable Table of Contents via `[TOC]` or `PDF + TOC`) and Word `.docx` documents (with Office Math OMML or high-DPI math images, dual-embedded Mermaid SVGs, tables, and footnotes).
- [ ] **Multi-Tab, Drag-and-Drop & External Changes:** Dropping `.md` files opens tabs; dragging tabs reorders them via a floating preview and accent insertion bar (canceling on `Esc` or drop outside the tab bar); closing a dirty tab prompts inline `Save / Discard / Cancel`; external disk edits auto-reload clean tabs (undoable via `Ctrl+Z`) and prompt on dirty conflicts.
- [ ] **Reflowed Justified Prose & Visual Navigation:** Multi-line paragraphs, bullet/ordered/task items (including indented continuation text after `$$...$$` display math), and blockquotes reflow soft breaks into justified prose with left-aligned final/sparse lines; `Enter` starts a new paragraph (`\n\n`) in prose; `Shift+Enter` inserts `\\\n` hard breaks; `Up`/`Down`/`Home`/`End` follow visual wrapped rows accurately.
- [ ] **Smart Links & Native Open Directory:** `Ctrl+Click` on `#section` jumps to that heading; `Ctrl+Click` on a local `.md` link (or `other.md#section`) opens or switches to its tab without losing unsaved edits; broken local links/anchors show a colored status bar error; `Ctrl+O` opens in the active file's directory (or launch CWD for untitled tabs).
- [ ] **Git Revision Gutter & Hover Preview:** Open a committed `.md` file inside a Git repo; editing a paragraph shows a blue bar in the left margin, adding a paragraph shows a green bar, deleting lines shows a small red tick, and creating an untracked file shows no bars; `F7` / `Shift+F7` and the status-bar change pill step cleanly from change to change; hovering a modified bar or red deletion tick opens a passive `HEAD` previous-content preview card that dismisses immediately when moving off the gutter or typing; running `git commit` externally and Alt-Tabbing back clears the bars.
- [ ] **Dead Keys / IME:** Typing accented characters (e.g., `é`, `à`, `ü`) works via system IME without corrupting offsets.

---

## 5. Planned Test Expansion

- **Headless GPUI UI Tests:** Enable GPUI's `test-support` feature (`gpui::TestAppContext`) to automate end-to-end keystroke dispatch, mouse click hit-testing on `MarkdownEditorElement`, and find-bar focus transitions in CI.
- **Performance Benchmarks (`criterion`):** Track parsing latency, projection throughput, and cold/warm math rendering latency on 1,000-line and 10,000-line documents.
- **Snapshot Tests:** Add golden visual checksums for key rendered LaTeX equations to guard against Typst/MiTeX regression on upgrades.
