use std::ops::Range;

/// One raw `key: value` entry preserved from YAML front-matter for display in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatterEntry {
    pub key: String,
    pub value: String,
    /// 0-based line index in the document buffer.
    pub line_idx: usize,
}

/// Validation warning emitted for a known Mark front-matter key whose value could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatterWarning {
    /// 0-based line index in the document buffer.
    pub line_idx: usize,
    pub key: String,
    pub message: String,
}

/// Parsed YAML front-matter metadata and optional PDF/print layout settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrontMatter {
    /// 0-based half-open line range covering the opening `---`, body lines, and closing `---`.
    pub line_range: Range<usize>,
    /// Byte offset immediately after the closing `---` line (and its trailing newline, if any).
    pub body_start_byte: usize,
    /// All non-empty `key: value` entries in document order (including unknown user keys).
    pub entries: Vec<FrontMatterEntry>,

    // Document metadata
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    pub version: Option<String>,

    // Running header & footer
    /// `Some("")` means explicitly disabled; `Some(text)` overrides the default header.
    pub header: Option<String>,
    pub header_right: Option<String>,
    pub footer: Option<String>,
    pub page_numbers: Option<bool>,
    pub page_number_format: Option<String>,

    // Title presentation
    pub title_block: Option<bool>,
    pub title_page: Option<bool>,

    // Page & typography
    pub paper: Option<String>,
    pub margin: Option<String>,
    pub font_size_pt: Option<f32>,
    pub justify: Option<bool>,
    pub number_sections: Option<bool>,

    // Table of Contents
    pub toc: Option<bool>,
    pub toc_depth: Option<u8>,
    pub toc_page_break: Option<bool>,

    // Word DOCX template
    /// Optional path to a `.docx` or `.dotx` reference template (resolved relative to the document).
    pub docx_template: Option<String>,
    /// 0-based line index of `docx_template:` in the document buffer (for diagnostics).
    pub docx_template_line: Option<usize>,

    /// Validation warnings for known keys with malformed values.
    pub warnings: Vec<FrontMatterWarning>,
}

/// Parses an optional leading YAML front-matter block (`---` on line 0 through closing `---`/`...`).
///
/// Guards against misinterpreting two Markdown thematic breaks enclosing prose: every non-blank,
/// non-comment, non-indented line inside the block must be a valid `key: value` entry.
pub fn parse_front_matter(source: &str) -> Option<FrontMatter> {
    let lines: Vec<(usize, usize, &str)> = collect_line_spans(source);
    let first = lines.first()?;
    if first.2.trim_end_matches([' ', '\t']) != "---" {
        return None;
    }

    // Find the closing `---` or `...` delimiter line.
    let mut close_idx = None;
    for (idx, &(_, _, text)) in lines.iter().enumerate().skip(1) {
        let trimmed = text.trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            close_idx = Some(idx);
            break;
        }
    }
    let close_idx = close_idx?;

    // Validate that the interior looks like YAML key/value metadata (not regular prose between two `---` rules).
    let mut raw_entries: Vec<FrontMatterEntry> = Vec::new();
    let mut has_any_key = false;
    for (line_idx, &(_, _, text)) in lines.iter().enumerate().take(close_idx).skip(1) {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Indented continuation or YAML list item belonging to a prior key (e.g. `tags:\n  - rust`).
        if (text.starts_with(' ') || text.starts_with('\t')) && has_any_key {
            continue;
        }
        let (key, val) = parse_yaml_kv_line(text)?;
        has_any_key = true;
        raw_entries.push(FrontMatterEntry {
            key: key.to_string(),
            value: val,
            line_idx,
        });
    }

    // If there are no keys at all, only accept a compact empty/commented front-matter block (<= 20 lines)
    // so two distant thematic breaks with blank lines between them are never misinterpreted.
    if !has_any_key && close_idx > 20 {
        return None;
    }

    let (_, close_end, _) = lines[close_idx];
    let body_start_byte = if source.as_bytes().get(close_end) == Some(&b'\n') {
        close_end + 1
    } else {
        close_end
    };

    let mut fm = FrontMatter {
        line_range: 0..(close_idx + 1),
        body_start_byte,
        entries: Vec::with_capacity(raw_entries.len()),
        ..Default::default()
    };

    for entry in raw_entries {
        let norm_key = entry.key.to_ascii_lowercase().replace('-', "_");
        let val = entry.value.trim();

        match norm_key.as_str() {
            "title" => {
                if !val.is_empty() {
                    fm.title = Some(val.to_string());
                }
            }
            "subtitle" => {
                if !val.is_empty() {
                    fm.subtitle = Some(val.to_string());
                }
            }
            "author" => {
                if !val.is_empty() {
                    fm.author = Some(val.to_string());
                }
            }
            "date" => {
                if !val.is_empty() {
                    fm.date = Some(val.to_string());
                }
            }
            "version" => {
                if !val.is_empty() {
                    fm.version = Some(val.to_string());
                }
            }
            "header" => {
                if val.is_empty()
                    || val.eq_ignore_ascii_case("false")
                    || val.eq_ignore_ascii_case("none")
                {
                    fm.header = Some(String::new());
                } else {
                    fm.header = Some(val.to_string());
                }
            }
            "header_right" => {
                if val.is_empty()
                    || val.eq_ignore_ascii_case("false")
                    || val.eq_ignore_ascii_case("none")
                {
                    fm.header_right = Some(String::new());
                } else {
                    fm.header_right = Some(val.to_string());
                }
            }
            "footer" => {
                if val.is_empty()
                    || val.eq_ignore_ascii_case("false")
                    || val.eq_ignore_ascii_case("none")
                {
                    fm.footer = Some(String::new());
                } else {
                    fm.footer = Some(val.to_string());
                }
            }
            "page_numbers" => match parse_bool(val) {
                Some(b) => fm.page_numbers = Some(b),
                None if !val.is_empty() => fm.warnings.push(FrontMatterWarning {
                    line_idx: entry.line_idx,
                    key: entry.key.clone(),
                    message: format!("expected boolean (true/false) for `{}`", entry.key),
                }),
                None => {}
            },
            "page_number_format" => {
                if !val.is_empty() {
                    fm.page_number_format = Some(val.to_string());
                }
            }
            "title_block" => match parse_bool(val) {
                Some(b) => fm.title_block = Some(b),
                None if !val.is_empty() => fm.warnings.push(FrontMatterWarning {
                    line_idx: entry.line_idx,
                    key: entry.key.clone(),
                    message: format!("expected boolean (true/false) for `{}`", entry.key),
                }),
                None => {}
            },
            "title_page" => match parse_bool(val) {
                Some(b) => fm.title_page = Some(b),
                None if !val.is_empty() => fm.warnings.push(FrontMatterWarning {
                    line_idx: entry.line_idx,
                    key: entry.key.clone(),
                    message: format!("expected boolean (true/false) for `{}`", entry.key),
                }),
                None => {}
            },
            "paper" => {
                if !val.is_empty() {
                    match normalize_paper(val) {
                        Some(p) => fm.paper = Some(p.to_string()),
                        None => fm.warnings.push(FrontMatterWarning {
                            line_idx: entry.line_idx,
                            key: entry.key.clone(),
                            message: format!(
                                "unsupported paper size `{val}` (expected a4, us-letter, a5, a3, or us-legal)"
                            ),
                        }),
                    }
                }
            }
            "margin" => {
                if !val.is_empty() {
                    if is_valid_typst_length(val) {
                        fm.margin = Some(val.to_string());
                    } else {
                        fm.warnings.push(FrontMatterWarning {
                            line_idx: entry.line_idx,
                            key: entry.key.clone(),
                            message: format!(
                                "invalid margin `{val}` (expected length like 2.2cm, 25mm, or 1in)"
                            ),
                        });
                    }
                }
            }
            "font_size" => {
                if !val.is_empty() {
                    match parse_font_size_pt(val) {
                        Some(pt) => fm.font_size_pt = Some(pt),
                        None => fm.warnings.push(FrontMatterWarning {
                            line_idx: entry.line_idx,
                            key: entry.key.clone(),
                            message: format!(
                                "invalid font_size `{val}` (expected 7..24, e.g. 10.5pt)"
                            ),
                        }),
                    }
                }
            }
            "justify" => match parse_bool(val) {
                Some(b) => fm.justify = Some(b),
                None if !val.is_empty() => fm.warnings.push(FrontMatterWarning {
                    line_idx: entry.line_idx,
                    key: entry.key.clone(),
                    message: format!("expected boolean (true/false) for `{}`", entry.key),
                }),
                None => {}
            },
            "number_sections" => match parse_bool(val) {
                Some(b) => fm.number_sections = Some(b),
                None if !val.is_empty() => fm.warnings.push(FrontMatterWarning {
                    line_idx: entry.line_idx,
                    key: entry.key.clone(),
                    message: format!("expected boolean (true/false) for `{}`", entry.key),
                }),
                None => {}
            },
            "toc" => match parse_bool(val) {
                Some(b) => fm.toc = Some(b),
                None if !val.is_empty() => fm.warnings.push(FrontMatterWarning {
                    line_idx: entry.line_idx,
                    key: entry.key.clone(),
                    message: format!("expected boolean (true/false) for `{}`", entry.key),
                }),
                None => {}
            },
            "toc_depth" => {
                if !val.is_empty() {
                    match val.parse::<u8>() {
                        Ok(d) if (1..=6).contains(&d) => fm.toc_depth = Some(d),
                        _ => fm.warnings.push(FrontMatterWarning {
                            line_idx: entry.line_idx,
                            key: entry.key.clone(),
                            message: format!("invalid toc_depth `{val}` (expected integer 1..6)"),
                        }),
                    }
                }
            }
            "toc_page_break" => match parse_bool(val) {
                Some(b) => fm.toc_page_break = Some(b),
                None if !val.is_empty() => fm.warnings.push(FrontMatterWarning {
                    line_idx: entry.line_idx,
                    key: entry.key.clone(),
                    message: format!("expected boolean (true/false) for `{}`", entry.key),
                }),
                None => {}
            },
            "docx_template" => {
                if !val.is_empty() {
                    fm.docx_template = Some(val.to_string());
                    fm.docx_template_line = Some(entry.line_idx);
                }
            }
            _ => {
                // Unknown user keys (e.g. `tags`, `draft`, `layout`) are preserved cleanly with zero warnings.
            }
        }

        if !entry.value.trim().is_empty() {
            fm.entries.push(entry);
        }
    }

    Some(fm)
}

fn collect_line_spans(source: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in source.char_indices() {
        if ch == '\n' {
            let end = if idx > start && source.as_bytes()[idx - 1] == b'\r' {
                idx - 1
            } else {
                idx
            };
            out.push((start, idx, &source[start..end]));
            start = idx + 1;
        }
    }
    if start <= source.len() {
        let end = if source.len() > start && source.as_bytes()[source.len() - 1] == b'\r' {
            source.len() - 1
        } else {
            source.len()
        };
        out.push((start, source.len(), &source[start..end]));
    }
    out
}

fn parse_yaml_kv_line(line: &str) -> Option<(&str, String)> {
    let colon = line.find(':')?;
    let key = line[..colon].trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let after = &line[colon + 1..];
    // YAML requires either end-of-line or whitespace right after `:` for a mapping entry.
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    let val = parse_yaml_scalar(after.trim());
    Some((key, val))
}

fn parse_yaml_scalar(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    // Double-quoted string: handle `\"` and `\\` escapes.
    if let Some(rest) = raw.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        match next {
                            'n' => out.push('\n'),
                            't' => out.push('\t'),
                            '"' => out.push('"'),
                            '\\' => out.push('\\'),
                            other => {
                                out.push('\\');
                                out.push(other);
                            }
                        }
                    }
                }
                '"' => break,
                other => out.push(other),
            }
        }
        return out;
    }
    // Single-quoted string: handle `''` escape.
    if let Some(rest) = raw.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    break;
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }

    // Unquoted scalar: strip trailing inline comment (` # ...`) if preceded by whitespace.
    let bytes = raw.as_bytes();
    for i in 1..bytes.len() {
        if bytes[i] == b'#' && matches!(bytes[i - 1], b' ' | b'\t') {
            return raw[..i].trim_end().to_string();
        }
    }
    raw.to_string()
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn normalize_paper(s: &str) -> Option<&'static str> {
    match s.to_ascii_lowercase().as_str() {
        "a4" => Some("a4"),
        "us-letter" | "letter" => Some("us-letter"),
        "a5" => Some("a5"),
        "a3" => Some("a3"),
        "us-legal" | "legal" => Some("us-legal"),
        _ => None,
    }
}

fn is_valid_typst_length(s: &str) -> bool {
    for unit in ["cm", "mm", "in", "pt", "em"] {
        if let Some(num_str) = s.strip_suffix(unit)
            && let Ok(val) = num_str.trim().parse::<f32>()
            && val.is_finite()
            && (0.0..=100.0).contains(&val)
        {
            return true;
        }
    }
    false
}

fn parse_font_size_pt(s: &str) -> Option<f32> {
    let num_str = s.strip_suffix("pt").unwrap_or(s).trim();
    let val: f32 = num_str.parse().ok()?;
    if val.is_finite() && (7.0..=24.0).contains(&val) {
        Some(val)
    } else {
        None
    }
}

/// Default front-matter template inserted by the `Insert Front-Matter` action.
pub fn default_front_matter_template(suggested_title: Option<&str>) -> String {
    let title = suggested_title.unwrap_or("Document Title");
    format!(
        "---\n\
         title: {title}\n\
         subtitle: \n\
         author: \n\
         date: \n\
         version: \n\
         # header: Custom Header\n\
         # header_right: Draft\n\
         # footer: Confidential\n\
         # page_numbers: true\n\
         # paper: a4\n\
         # margin: 2.2cm\n\
         # font_size: 10.5pt\n\
         # number_sections: false\n\
         # toc: false\n\
         # title_page: false\n\
         # docx_template: templates/corporate.docx\n\
         ---\n\n"
    )
}
