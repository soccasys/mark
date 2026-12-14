use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use pulldown_cmark::{Event, Options, Parser};

use super::parser::OutlineItem;

/// Result of classifying and resolving a Markdown link target for Ctrl/Cmd+Click navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedLink {
    /// Same-document heading anchor (`#section`).
    SameDocumentAnchor { fragment: String },
    /// Existing local Markdown document on disk, with an optional `#section` fragment.
    MarkdownFile {
        path: PathBuf,
        fragment: Option<String>,
    },
    /// A local path (Markdown or non-Markdown) that does not exist as a file on disk.
    MissingLocalFile {
        display_target: String,
        resolved_path: PathBuf,
    },
    /// An existing non-Markdown local file/directory to open via the OS default handler.
    LocalExternalFile { path: PathBuf },
    /// An external URL or URI scheme (`https://`, `mailto:`, etc.) for the OS default handler.
    ExternalUrl { url: String },
}

/// Returns `true` if `path` has a Markdown file extension (`.md`, `.markdown`, `.mdown`, `.mkd`, `.mkdn`, `.mdx`).
pub fn is_markdown_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx")
    )
}

/// Decodes `%XX` percent-encoded UTF-8 sequences, preserving any malformed `%` sequences verbatim.
pub fn percent_decode(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Strips optional trailing ATX closing hashes (e.g. `## Title ##`) and an optional explicit
/// `{#custom-id}` heading attribute from a heading line's content.
pub fn extract_heading_title_and_custom_id(raw_title: &str) -> (String, Option<String>) {
    let trimmed = raw_title.trim();

    // Strip optional trailing ATX closing hashes preceded by whitespace (CommonMark §4.2).
    let without_closing_hashes = strip_trailing_atx_hashes(trimmed);

    // Check for trailing `{#custom-id}` (e.g. `My Heading {#my-id}`).
    if let Some(without_brace) = without_closing_hashes.strip_suffix('}')
        && let Some(open_idx) = without_brace.rfind("{#")
    {
        let id_candidate = &without_brace[open_idx + 2..];
        let before = &without_brace[..open_idx];
        let valid_boundary = before.is_empty() || before.ends_with(char::is_whitespace);
        let valid_id = !id_candidate.is_empty()
            && !id_candidate.chars().any(|c| c.is_whitespace() || c == '{' || c == '}');
        if valid_boundary && valid_id {
            let clean_title = strip_trailing_atx_hashes(before.trim_end()).to_string();
            return (clean_title, Some(id_candidate.to_string()));
        }
    }

    (without_closing_hashes.to_string(), None)
}

fn strip_trailing_atx_hashes(s: &str) -> &str {
    let trimmed = s.trim_end();
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.len() < trimmed.len()
        && (without_hashes.is_empty() || without_hashes.ends_with([' ', '\t']))
    {
        without_hashes.trim_end()
    } else {
        trimmed
    }
}

/// Extracts plain visible text from a heading string by stripping inline Markdown formatting
/// (`**bold**`, `*italic*`, `` `code` ``, `[label](url)`, etc.).
///
/// Wraps `markdown_title` as an ATX heading so `pulldown_cmark` parses its contents strictly as
/// inline elements and does not misinterpret leading `1. `, `- `, or `> ` as block markers.
pub fn heading_plain_text(markdown_title: &str) -> String {
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH;
    let heading_doc = format!("# {markdown_title}");
    let mut out = String::with_capacity(markdown_title.len());
    for event in Parser::new_ext(&heading_doc, options) {
        match event {
            Event::Text(t) | Event::Code(t) | Event::InlineMath(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => {}
        }
    }
    out
}

/// Computes a GitHub/GFM-compatible heading anchor slug from plain heading text:
/// lowercases, strips punctuation/symbols while preserving Unicode alphanumerics, `-`, `_`,
/// and maps spaces to `-`.
pub fn gfm_slug(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    for ch in text.trim().to_lowercase().chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            slug.push(ch);
        } else if ch == ' ' {
            slug.push('-');
        }
    }
    slug
}

/// Collapses runs of consecutive `-` into a single `-` and trims leading/trailing `-`.
/// Used as a secondary fallback when matching hand-typed anchors like `#a-b` against `## A & B`.
pub fn collapse_hyphens(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_hyphen = false;
    for ch in s.chars() {
        if ch == '-' {
            if !prev_hyphen && !out.is_empty() {
                out.push('-');
            }
            prev_hyphen = true;
        } else {
            out.push(ch);
            prev_hyphen = false;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Helper that tracks seen slugs in document order to produce GitHub-style unique slugs
/// (`foo`, `foo-1`, `foo-2`, ...).
#[derive(Default)]
pub struct SlugDeduplicator {
    counts: HashMap<String, usize>,
}

impl SlugDeduplicator {
    pub fn next_slug(&mut self, base_slug: &str) -> String {
        if let Some(count) = self.counts.get_mut(base_slug) {
            *count += 1;
            let mut n = *count;
            let mut candidate = format!("{base_slug}-{n}");
            while self.counts.contains_key(&candidate) {
                n += 1;
                candidate = format!("{base_slug}-{n}");
            }
            self.counts.insert(candidate.clone(), 0);
            candidate
        } else {
            self.counts.insert(base_slug.to_string(), 0);
            base_slug.to_string()
        }
    }
}

/// Finds the matching heading in `outline` for a `#fragment` link anchor.
///
/// Priority order:
/// 1. Exact explicit `{#custom-id}` match
/// 2. Case-insensitive explicit `{#custom-id}` match
/// 3. Exact GFM slug match (case-insensitive)
/// 4. GFM-slugified decoded fragment match (e.g. `#My%20Heading` -> `my-heading`)
/// 5. Collapsed-hyphen fallback (e.g. `#a-b` matching `## A & B` whose GFM slug is `a--b`)
pub fn find_heading_for_fragment<'a>(
    outline: &'a [OutlineItem],
    raw_fragment: &str,
) -> Option<&'a OutlineItem> {
    let trimmed = raw_fragment.trim().strip_prefix('#').unwrap_or(raw_fragment.trim());
    let decoded = percent_decode(trimmed);
    let target = decoded.trim();
    if target.is_empty() {
        return None;
    }

    // 1. Exact custom ID match.
    if let Some(item) = outline
        .iter()
        .find(|item| item.custom_id.as_deref() == Some(target))
    {
        return Some(item);
    }

    // 2. Case-insensitive custom ID match.
    let target_lower = target.to_lowercase();
    if let Some(item) = outline.iter().find(|item| {
        item.custom_id
            .as_deref()
            .is_some_and(|id| id.to_lowercase() == target_lower)
    }) {
        return Some(item);
    }

    // 3. Exact GFM slug match (case-insensitive).
    if let Some(item) = outline.iter().find(|item| item.slug == target_lower) {
        return Some(item);
    }

    // 4. Slugified fragment match (handles `#Getting%20Started` or `#Getting Started`).
    let target_slug = gfm_slug(target);
    if !target_slug.is_empty()
        && let Some(item) = outline.iter().find(|item| item.slug == target_slug)
    {
        return Some(item);
    }

    // 5. Collapsed-hyphen fallback (handles `#a-b` matching `a--b` from `## A & B`).
    let collapsed_target = collapse_hyphens(if !target_slug.is_empty() {
        &target_slug
    } else {
        &target_lower
    });
    if !collapsed_target.is_empty()
        && let Some(item) = outline
            .iter()
            .find(|item| collapse_hyphens(&item.slug) == collapsed_target)
    {
        return Some(item);
    }

    None
}

/// Classifies and resolves a raw Markdown link URL against the active document's path
/// (or `fallback_dir` when the active document is unsaved/untitled).
pub fn resolve_link(
    raw_url: &str,
    active_file: Option<&Path>,
    fallback_dir: Option<&Path>,
) -> ResolvedLink {
    let trimmed = raw_url
        .trim()
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(raw_url.trim())
        .trim();

    if trimmed.is_empty() {
        return ResolvedLink::ExternalUrl {
            url: String::new(),
        };
    }

    // 1. Same-document anchor: `#section`
    if let Some(frag) = trimmed.strip_prefix('#') {
        return ResolvedLink::SameDocumentAnchor {
            fragment: percent_decode(frag),
        };
    }

    // 2. URI scheme check (ignoring single-letter Windows drive prefixes like `C:\...` or `C:/...`).
    if let Some(scheme) = extract_uri_scheme(trimmed) {
        if scheme.eq_ignore_ascii_case("file") {
            return resolve_file_uri(trimmed);
        }
        return ResolvedLink::ExternalUrl {
            url: trimmed.to_string(),
        };
    }

    // 3. Local path (relative or absolute), possibly with `#fragment` and/or `?query`.
    let (before_frag, frag_opt) = split_fragment(trimmed);
    let path_str = strip_query_if_needed(before_frag);

    let base_dir = active_file
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .or(fallback_dir);

    let decoded_str = percent_decode(path_str);
    let decoded_path = resolve_against_base(&decoded_str, base_dir);
    let raw_path = resolve_against_base(path_str, base_dir);

    let candidate_path = if decoded_path.exists() {
        decoded_path
    } else if raw_path.exists() {
        raw_path
    } else {
        decoded_path
    };

    classify_local_path(
        candidate_path,
        decoded_str,
        frag_opt.map(percent_decode),
    )
}

fn resolve_file_uri(uri: &str) -> ResolvedLink {
    let (before_frag, frag_opt) = split_fragment(uri);
    let before_query = before_frag.split('?').next().unwrap_or(before_frag);

    // Strip `file:` case-insensitively.
    let after_scheme = &before_query[5..];
    let raw_path_part = if let Some(rest) = after_scheme.strip_prefix("//") {
        // `file://localhost/path` or `file:///path`
        if let Some(after_host) = rest
            .strip_prefix("localhost/")
            .or_else(|| rest.strip_prefix("LOCALHOST/"))
        {
            format!("/{after_host}")
        } else if rest.starts_with('/') {
            rest.to_string()
        } else {
            // `file://host/path` or `file://C:/path`
            rest.to_string()
        }
    } else {
        after_scheme.to_string()
    };

    // On Windows, `file:///C:/foo.md` produces `/C:/foo.md`; strip leading `/` before drive letter.
    let normalized_uri_path = strip_windows_leading_slash(&raw_path_part);
    let decoded = percent_decode(normalized_uri_path);
    let decoded_path = normalize_lexical_path(Path::new(&decoded));
    let raw_path = normalize_lexical_path(Path::new(normalized_uri_path));

    let candidate = if decoded_path.exists() {
        decoded_path
    } else if raw_path.exists() {
        raw_path
    } else {
        decoded_path
    };

    classify_local_path(candidate, decoded, frag_opt.map(percent_decode))
}

fn strip_windows_leading_slash(p: &str) -> &str {
    let bytes = p.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        &p[1..]
    } else {
        p
    }
}

fn classify_local_path(
    resolved_path: PathBuf,
    display_target: String,
    fragment: Option<String>,
) -> ResolvedLink {
    if is_markdown_path(&resolved_path) {
        if resolved_path.is_file() {
            ResolvedLink::MarkdownFile {
                path: resolved_path,
                fragment,
            }
        } else {
            ResolvedLink::MissingLocalFile {
                display_target,
                resolved_path,
            }
        }
    } else if resolved_path.exists() {
        ResolvedLink::LocalExternalFile {
            path: resolved_path,
        }
    } else {
        ResolvedLink::MissingLocalFile {
            display_target,
            resolved_path,
        }
    }
}

fn split_fragment(s: &str) -> (&str, Option<&str>) {
    match s.find('#') {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    }
}

fn strip_query_if_needed(s: &str) -> &str {
    match s.find('?') {
        Some(idx) => &s[..idx],
        None => s,
    }
}

/// Extracts an RFC 3986 URI scheme if present, ignoring single-character Windows drive letters
/// such as `C:\foo.md` or `C:/foo.md`.
fn extract_uri_scheme(s: &str) -> Option<&str> {
    let colon = s.find(':')?;
    if colon <= 1 {
        return None;
    }
    let scheme = &s[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        Some(scheme)
    } else {
        None
    }
}

fn resolve_against_base(path_str: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(path_str);
    let combined = if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(base) = base_dir {
        base.join(p)
    } else {
        p.to_path_buf()
    };
    normalize_lexical_path(&combined)
}

/// Lexically cleans `.` and `..` components without requiring the target path to exist on disk.
fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut stack: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match stack.last() {
                Some(Component::Normal(_)) => {
                    stack.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => stack.push(comp),
            },
            other => stack.push(other),
        }
    }
    let mut out = PathBuf::new();
    for comp in stack {
        out.push(comp.as_os_str());
    }
    out
}

/// Builds a concise, human-friendly status bar preview for Ctrl/Cmd-hovering over a link.
pub fn hover_preview_label(resolved: &ResolvedLink, modifier_label: &str) -> String {
    match resolved {
        ResolvedLink::SameDocumentAnchor { fragment } => {
            format!("{modifier_label}+Click to jump to #{fragment}")
        }
        ResolvedLink::MarkdownFile { path, fragment } => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("document");
            match fragment {
                Some(frag) if !frag.is_empty() => {
                    format!("{modifier_label}+Click to open {name}#{frag}")
                }
                _ => format!("{modifier_label}+Click to open {name}"),
            }
        }
        ResolvedLink::MissingLocalFile { display_target, .. } => {
            format!("File not found: {display_target}")
        }
        ResolvedLink::LocalExternalFile { path } => {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file");
            format!("{modifier_label}+Click to open {name} externally")
        }
        ResolvedLink::ExternalUrl { url } => {
            format!("{modifier_label}+Click to open {url}")
        }
    }
}
