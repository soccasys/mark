use std::collections::HashMap;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::diagram::validate_mermaid;
use crate::editor::DocumentBuffer;
use crate::export::docx::resolve_docx_template_path;
use crate::export::docx::style::DocxTemplate;
use crate::markdown::{
    InlineKind, ParsedDocument, ResolvedLink, VisualBlockKind, parse_markdown, percent_decode,
    resolve_link,
};
use crate::math::MathEngine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LintSeverity {
    Error,
    Warning,
}

impl LintSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LintCategory {
    InlineMath,
    DisplayMath,
    Mermaid,
    FrontMatter,
    Link,
    Anchor,
    Image,
}

impl LintCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InlineMath => "inline-math",
            Self::DisplayMath => "display-math",
            Self::Mermaid => "mermaid",
            Self::FrontMatter => "front-matter",
            Self::Link => "link",
            Self::Anchor => "anchor",
            Self::Image => "image",
        }
    }
}

/// One diagnostic reported by Mark's headless document linter (`mark --check` / `--lint`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintDiagnostic {
    pub file: PathBuf,
    /// 1-based line number in the Markdown file.
    pub line: usize,
    /// 1-based column number (in UTF-8 chars) on that line.
    pub col: usize,
    pub severity: LintSeverity,
    pub category: LintCategory,
    pub message: String,
    /// Relevant source snippet (LaTeX equation, Mermaid line, or link/image URL).
    pub source: String,
    /// Optional byte range inside `source` pinpointing the offending token when localized.
    pub highlight_span: Option<Range<usize>>,
}

/// Aggregated result of checking one or more Markdown files.
#[derive(Debug, Clone, Default)]
pub struct LintReport {
    pub files_checked: usize,
    pub diagnostics: Vec<LintDiagnostic>,
}

impl LintReport {
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == LintSeverity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == LintSeverity::Warning)
            .count()
    }

    pub fn has_failures(&self, strict: bool) -> bool {
        if strict {
            !self.diagnostics.is_empty()
        } else {
            self.error_count() > 0
        }
    }

    /// Formats diagnostics in compiler-style `file:line:col: severity[category]: message` output
    /// with source snippets and caret underlines when a span was localized.
    pub fn format_human(&self) -> String {
        let mut out = String::new();
        for d in &self.diagnostics {
            out.push_str(&format!(
                "{}:{}:{}: {}[{}]: {}\n",
                d.file.display(),
                d.line,
                d.col,
                d.severity.as_str(),
                d.category.as_str(),
                d.message,
            ));
            if !d.source.is_empty() {
                // Show single-line snippet (or the specific line containing highlight_span).
                let (snippet_line, local_hl) = extract_snippet_line(&d.source, d.highlight_span.as_ref());
                out.push_str(&format!("  {snippet_line}\n"));
                if let Some(hl) = local_hl {
                    let prefix_chars = snippet_line[..hl.start].chars().count();
                    let span_chars = snippet_line[hl].chars().count().max(1);
                    out.push_str("  ");
                    for _ in 0..prefix_chars {
                        out.push(' ');
                    }
                    for _ in 0..span_chars {
                        out.push('^');
                    }
                    out.push('\n');
                }
            }
        }
        let errors = self.error_count();
        let warnings = self.warning_count();
        let files_word = if self.files_checked == 1 {
            "file"
        } else {
            "files"
        };
        let err_word = if errors == 1 { "error" } else { "errors" };
        let warn_word = if warnings == 1 {
            "warning"
        } else {
            "warnings"
        };
        out.push_str(&format!(
            "Checked {} {files_word}: {errors} {err_word}, {warnings} {warn_word}\n",
            self.files_checked,
        ));
        out
    }

    /// Formats the report as deterministic, dependency-free JSON for LLM and CI tooling.
    pub fn format_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n");
        out.push_str(&format!("  \"files_checked\": {},\n", self.files_checked));
        out.push_str(&format!("  \"error_count\": {},\n", self.error_count()));
        out.push_str(&format!("  \"warning_count\": {},\n", self.warning_count()));
        out.push_str("  \"diagnostics\": [");
        if !self.diagnostics.is_empty() {
            out.push('\n');
        }
        for (idx, d) in self.diagnostics.iter().enumerate() {
            out.push_str("    {\n");
            out.push_str(&format!(
                "      \"file\": {},\n",
                json_escape(&d.file.to_string_lossy())
            ));
            out.push_str(&format!("      \"line\": {},\n", d.line));
            out.push_str(&format!("      \"col\": {},\n", d.col));
            out.push_str(&format!(
                "      \"severity\": {},\n",
                json_escape(d.severity.as_str())
            ));
            out.push_str(&format!(
                "      \"category\": {},\n",
                json_escape(d.category.as_str())
            ));
            out.push_str(&format!("      \"message\": {},\n", json_escape(&d.message)));
            out.push_str(&format!("      \"source\": {}", json_escape(&d.source)));
            if let Some(ref hl) = d.highlight_span {
                out.push_str(&format!(
                    ",\n      \"highlight\": {{ \"start\": {}, \"end\": {} }}\n",
                    hl.start, hl.end
                ));
            } else {
                out.push('\n');
            }
            out.push_str("    }");
            if idx + 1 < self.diagnostics.len() {
                out.push(',');
            }
            out.push('\n');
        }
        if !self.diagnostics.is_empty() {
            out.push_str("  ");
        }
        out.push_str("]\n}\n");
        out
    }
}

/// Checks one or more Markdown files on disk and returns a combined `LintReport`.
pub fn lint_markdown_files(paths: &[PathBuf]) -> io::Result<LintReport> {
    let mut report = LintReport {
        files_checked: 0,
        diagnostics: Vec::new(),
    };
    let mut parsed_cache: HashMap<PathBuf, ParsedDocument> = HashMap::new();

    for path in paths {
        let text = fs::read_to_string(path)?;
        let diags = lint_markdown_str_with_cache(&text, path, &mut parsed_cache);
        report.files_checked += 1;
        report.diagnostics.extend(diags);
    }
    Ok(report)
}

/// Checks a Markdown string as if loaded from `file_path`.
pub fn lint_markdown_str(text: &str, file_path: &Path) -> Vec<LintDiagnostic> {
    let mut parsed_cache = HashMap::new();
    lint_markdown_str_with_cache(text, file_path, &mut parsed_cache)
}

fn lint_markdown_str_with_cache(
    text: &str,
    file_path: &Path,
    parsed_cache: &mut HashMap<PathBuf, ParsedDocument>,
) -> Vec<LintDiagnostic> {
    let buffer = DocumentBuffer::from_str(text);
    let parsed = parse_markdown(&buffer);
    let engine = MathEngine::global();
    let cwd = std::env::current_dir().ok();
    let base_dir = file_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| cwd.clone());

    let mut diagnostics = Vec::new();

    // 0. Report any validation warnings for known Mark front-matter keys,
    // and validate `docx_template:` path/archive integrity if present.
    if let Some(ref fm) = parsed.front_matter {
        for warn in &fm.warnings {
            let line_0 = warn.line_idx.min(buffer.line_count().saturating_sub(1));
            diagnostics.push(LintDiagnostic {
                file: file_path.to_path_buf(),
                line: line_0 + 1,
                col: 1,
                severity: LintSeverity::Warning,
                category: LintCategory::FrontMatter,
                message: warn.message.clone(),
                source: buffer.line_text(line_0),
                highlight_span: None,
            });
        }
        if let Some(ref tpl_raw) = fm.docx_template {
            let resolved = resolve_docx_template_path(tpl_raw, base_dir.as_deref());
            if let Err(err) = DocxTemplate::from_file(&resolved) {
                let line_0 = fm
                    .docx_template_line
                    .unwrap_or(0)
                    .min(buffer.line_count().saturating_sub(1));
                diagnostics.push(LintDiagnostic {
                    file: file_path.to_path_buf(),
                    line: line_0 + 1,
                    col: 1,
                    severity: LintSeverity::Error,
                    category: LintCategory::FrontMatter,
                    message: format!("invalid `docx_template`: {err}"),
                    source: buffer.line_text(line_0),
                    highlight_span: None,
                });
            }
        }
    }

    // 1. Validate Display Math and Mermaid blocks.
    for block in &parsed.blocks {
        match &block.kind {
            VisualBlockKind::DisplayMath { latex } => {
                if let Err(diag) = engine.validate_latex(latex, true) {
                    let block_text = buffer.slice(block.byte_range.clone());
                    let latex_offset_in_block = block_text.find(latex.as_str()).unwrap_or(0);
                    let err_byte = block.byte_range.start
                        + latex_offset_in_block
                        + diag.latex_span.as_ref().map_or(0, |r| r.start);
                    let (line, col) =
                        buffer.line_col_1based(err_byte.min(buffer.len_bytes()));
                    diagnostics.push(LintDiagnostic {
                        file: file_path.to_path_buf(),
                        line,
                        col,
                        severity: LintSeverity::Error,
                        category: LintCategory::DisplayMath,
                        message: diag.message,
                        source: latex.clone(),
                        highlight_span: diag.latex_span,
                    });
                }
            }
            VisualBlockKind::Mermaid {
                source,
                content_lines,
            } => {
                if let Err(diag) = validate_mermaid(source) {
                    let (line, snippet) = if let Some(rel_1based) = diag.line {
                        let abs_0based = (content_lines.start + rel_1based - 1)
                            .min(buffer.line_count().saturating_sub(1));
                        (abs_0based + 1, buffer.line_text(abs_0based))
                    } else {
                        let first = source.lines().next().unwrap_or("").to_string();
                        (block.line_range.start + 1, first)
                    };
                    diagnostics.push(LintDiagnostic {
                        file: file_path.to_path_buf(),
                        line,
                        col: 1,
                        severity: LintSeverity::Error,
                        category: LintCategory::Mermaid,
                        message: diag.message,
                        source: snippet,
                        highlight_span: None,
                    });
                }
            }
            _ => {}
        }
    }

    // 2. Validate Inline Math, Links/Anchors, and Local Images across all inline spans.
    for span in &parsed.inlines {
        match &span.kind {
            InlineKind::InlineMath { latex } => {
                if let Err(diag) = engine.validate_latex(latex, false) {
                    let err_byte = span.content_range.start
                        + diag.latex_span.as_ref().map_or(0, |r| r.start);
                    let (line, col) =
                        buffer.line_col_1based(err_byte.min(buffer.len_bytes()));
                    diagnostics.push(LintDiagnostic {
                        file: file_path.to_path_buf(),
                        line,
                        col,
                        severity: LintSeverity::Error,
                        category: LintCategory::InlineMath,
                        message: diag.message,
                        source: latex.clone(),
                        highlight_span: diag.latex_span,
                    });
                }
            }
            InlineKind::Link { url } => {
                let (line, col) = buffer.line_col_1based(span.range.start);
                match resolve_link(url, Some(file_path), cwd.as_deref()) {
                    ResolvedLink::SameDocumentAnchor { fragment } => {
                        if parsed.find_heading_by_fragment(&fragment).is_none() {
                            diagnostics.push(LintDiagnostic {
                                file: file_path.to_path_buf(),
                                line,
                                col,
                                severity: LintSeverity::Warning,
                                category: LintCategory::Anchor,
                                message: format!("Heading not found: #{fragment}"),
                                source: url.clone(),
                                highlight_span: None,
                            });
                        }
                    }
                    ResolvedLink::MissingLocalFile { display_target, .. } => {
                        diagnostics.push(LintDiagnostic {
                            file: file_path.to_path_buf(),
                            line,
                            col,
                            severity: LintSeverity::Warning,
                            category: LintCategory::Link,
                            message: format!("Linked file not found: {display_target}"),
                            source: url.clone(),
                            highlight_span: None,
                        });
                    }
                    ResolvedLink::MarkdownFile {
                        path,
                        fragment: Some(frag),
                    } if !frag.is_empty() => {
                        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
                        let target_parsed = parsed_cache.entry(canonical).or_insert_with(|| {
                            let content = fs::read_to_string(&path).unwrap_or_default();
                            parse_markdown(&DocumentBuffer::from_str(&content))
                        });
                        if target_parsed.find_heading_by_fragment(&frag).is_none() {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("target");
                            diagnostics.push(LintDiagnostic {
                                file: file_path.to_path_buf(),
                                line,
                                col,
                                severity: LintSeverity::Warning,
                                category: LintCategory::Anchor,
                                message: format!("Heading not found in {name}: #{frag}"),
                                source: url.clone(),
                                highlight_span: None,
                            });
                        }
                    }
                    _ => {}
                }
            }
            InlineKind::Image { url, .. } => {
                let trimmed = url.trim();
                let is_remote = trimmed.starts_with("http://")
                    || trimmed.starts_with("https://")
                    || trimmed.starts_with("data:");
                if !trimmed.is_empty() && !is_remote {
                    let decoded = percent_decode(trimmed);
                    let exists = resolve_image_exists(&decoded, base_dir.as_deref())
                        || resolve_image_exists(trimmed, base_dir.as_deref());
                    if !exists {
                        let (line, col) = buffer.line_col_1based(span.range.start);
                        diagnostics.push(LintDiagnostic {
                            file: file_path.to_path_buf(),
                            line,
                            col,
                            severity: LintSeverity::Warning,
                            category: LintCategory::Image,
                            message: format!("Image file not found: {trimmed}"),
                            source: url.clone(),
                            highlight_span: None,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    diagnostics.sort_by_key(|d| (d.line, d.col));
    diagnostics
}

fn resolve_image_exists(url: &str, base_dir: Option<&Path>) -> bool {
    let p = Path::new(url);
    let candidate = if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(base) = base_dir {
        base.join(p)
    } else {
        p.to_path_buf()
    };
    candidate.is_file()
}

fn extract_snippet_line<'a>(
    source: &'a str,
    highlight: Option<&Range<usize>>,
) -> (&'a str, Option<Range<usize>>) {
    let Some(hl) = highlight else {
        let first = source.lines().next().unwrap_or(source);
        return (first, None);
    };
    let mut offset = 0usize;
    for line in source.split('\n') {
        let end = offset + line.len();
        if hl.start >= offset && hl.start <= end {
            let local_start = hl.start - offset;
            let local_end = hl.end.min(end) - offset;
            if local_end > local_start
                && line.is_char_boundary(local_start)
                && line.is_char_boundary(local_end)
            {
                return (line, Some(local_start..local_end));
            }
            return (line, None);
        }
        offset = end + 1;
    }
    (source.lines().next().unwrap_or(source), None)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
