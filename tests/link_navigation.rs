use std::fs;

use mark::editor::{DocumentBuffer, TabManager};
use mark::markdown::{
    ResolvedLink, gfm_slug, hover_preview_label, is_markdown_path, parse_markdown, percent_decode,
    project_line, resolve_link,
};
use tempfile::tempdir;

#[test]
fn gfm_slug_and_duplicate_heading_matching() {
    let md = "\
# Introduction

## 1. Getting Started (v2)

## Using **Bold**, `code`, and [Links](https://example.com)

## A & B

## Overview

## Overview

## Overview

## Café & Résumé

## Custom Anchor {#my-custom-id}

## Trailing Hashes ##
";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    // Verify clean titles and unique GFM slugs.
    let slugs: Vec<&str> = parsed.outline.iter().map(|i| i.slug.as_str()).collect();
    assert_eq!(
        slugs,
        vec![
            "introduction",
            "1-getting-started-v2",
            "using-bold-code-and-links",
            "a--b",
            "overview",
            "overview-1",
            "overview-2",
            "café--résumé",
            "custom-anchor",
            "trailing-hashes",
        ]
    );

    // Custom ID is stripped from display title and stored on the item.
    let custom = parsed.find_heading_by_fragment("my-custom-id").unwrap();
    assert_eq!(custom.title, "Custom Anchor");
    assert_eq!(custom.custom_id.as_deref(), Some("my-custom-id"));

    // Case-insensitive custom ID and leading `#` work.
    assert_eq!(
        parsed.find_heading_by_fragment("#MY-CUSTOM-ID").unwrap().byte_offset,
        custom.byte_offset
    );

    // Auto-generated slug still works for a heading that also has a custom ID.
    assert_eq!(
        parsed.find_heading_by_fragment("custom-anchor").unwrap().byte_offset,
        custom.byte_offset
    );

    // Duplicate headings resolve distinctly to `overview`, `overview-1`, `overview-2`.
    let o0 = parsed.find_heading_by_fragment("overview").unwrap();
    let o1 = parsed.find_heading_by_fragment("overview-1").unwrap();
    let o2 = parsed.find_heading_by_fragment("overview-2").unwrap();
    assert!(o0.byte_offset < o1.byte_offset);
    assert!(o1.byte_offset < o2.byte_offset);

    // Both exact GFM slug (`#a--b`) and collapsed-hyphen hand-typed slug (`#a-b`) match `## A & B`.
    let ab_exact = parsed.find_heading_by_fragment("a--b").unwrap();
    let ab_collapsed = parsed.find_heading_by_fragment("a-b").unwrap();
    assert_eq!(ab_exact.byte_offset, ab_collapsed.byte_offset);
    assert_eq!(ab_exact.title, "A & B");

    // Percent-encoded UTF-8 fragment matches Unicode heading.
    let cafe = parsed
        .find_heading_by_fragment("caf%C3%A9--r%C3%A9sum%C3%A9")
        .unwrap();
    assert_eq!(cafe.title, "Café & Résumé");

    // Trailing ATX hashes are stripped cleanly.
    let trailing = parsed.find_heading_by_fragment("trailing-hashes").unwrap();
    assert_eq!(trailing.title, "Trailing Hashes");

    // Unknown or empty fragments return None.
    assert!(parsed.find_heading_by_fragment("does-not-exist").is_none());
    assert!(parsed.find_heading_by_fragment("").is_none());
    assert!(parsed.find_heading_by_fragment("#").is_none());
}

#[test]
fn resolves_local_markdown_anchors_file_uris_and_external_urls() {
    let dir = tempdir().unwrap();
    let docs = dir.path().join("docs");
    let sub = docs.join("sub");
    fs::create_dir_all(&sub).unwrap();

    let index_md = docs.join("index.md");
    let guide_md = sub.join("my guide.md");
    let root_readme = dir.path().join("README.MD");
    let notes_txt = docs.join("notes.txt");
    let diagram_pdf = docs.join("diagram.pdf");

    fs::write(&index_md, "# Index\n").unwrap();
    fs::write(&guide_md, "# Guide\n\n## Install\n").unwrap();
    fs::write(&root_readme, "# Root Readme\n").unwrap();
    fs::write(&notes_txt, "plain text").unwrap();
    fs::write(&diagram_pdf, "%PDF-1.4").unwrap();

    // 1. Same-document anchor.
    assert_eq!(
        resolve_link("#getting-started", Some(&index_md), None),
        ResolvedLink::SameDocumentAnchor {
            fragment: "getting-started".into()
        }
    );
    assert_eq!(
        resolve_link("#My%20Section", Some(&index_md), None),
        ResolvedLink::SameDocumentAnchor {
            fragment: "My Section".into()
        }
    );

    // 2. Relative markdown with percent-encoded space and fragment.
    assert_eq!(
        resolve_link("sub/my%20guide.md#install", Some(&index_md), None),
        ResolvedLink::MarkdownFile {
            path: guide_md.clone(),
            fragment: Some("install".into()),
        }
    );

    // 3. Parent directory navigation (`../README.MD`, case-insensitive extension).
    assert_eq!(
        resolve_link("../README.MD", Some(&index_md), None),
        ResolvedLink::MarkdownFile {
            path: root_readme.clone(),
            fragment: None,
        }
    );

    // 4. `file://` URI with fragment.
    let file_uri = format!(
        "file://{}#install",
        guide_md.to_string_lossy().replace(' ', "%20")
    );
    assert_eq!(
        resolve_link(&file_uri, Some(&index_md), None),
        ResolvedLink::MarkdownFile {
            path: guide_md.clone(),
            fragment: Some("install".into()),
        }
    );

    // 5. Missing local `.md` file -> MissingLocalFile (NOT ExternalUrl).
    match resolve_link("./missing.md#sec", Some(&index_md), None) {
        ResolvedLink::MissingLocalFile {
            display_target,
            resolved_path,
        } => {
            assert_eq!(display_target, "./missing.md");
            assert_eq!(resolved_path, docs.join("missing.md"));
        }
        other => panic!("expected MissingLocalFile, got {other:?}"),
    }

    // 6. Non-markdown local files (.txt, .pdf) stay LocalExternalFile (markdown-only in Mark).
    assert!(!is_markdown_path(&notes_txt));
    assert_eq!(
        resolve_link("notes.txt", Some(&index_md), None),
        ResolvedLink::LocalExternalFile {
            path: notes_txt.clone()
        }
    );
    assert_eq!(
        resolve_link("diagram.pdf", Some(&index_md), None),
        ResolvedLink::LocalExternalFile {
            path: diagram_pdf.clone()
        }
    );

    // 7. Web / external URI schemes stay ExternalUrl.
    assert_eq!(
        resolve_link("https://rust-lang.org/learn#start", Some(&index_md), None),
        ResolvedLink::ExternalUrl {
            url: "https://rust-lang.org/learn#start".into()
        }
    );
    assert_eq!(
        resolve_link("mailto:hello@example.com", Some(&index_md), None),
        ResolvedLink::ExternalUrl {
            url: "mailto:hello@example.com".into()
        }
    );

    // 8. Untitled document resolves relative links against fallback working directory.
    assert_eq!(
        resolve_link("docs/index.md", None, Some(dir.path())),
        ResolvedLink::MarkdownFile {
            path: index_md.clone(),
            fragment: None,
        }
    );
}

#[test]
fn cross_file_link_opens_or_switches_tab_without_losing_edits_and_finds_target_heading() {
    let dir = tempdir().unwrap();
    let doc_a = dir.path().join("a.md");
    let doc_b = dir.path().join("b.md");
    fs::write(&doc_a, "# Doc A\n\nSee [B Setup](b.md#setup-guide).\n").unwrap();
    fs::write(
        &doc_b,
        "# Doc B\n\nIntro paragraph.\n\n## Setup Guide\n\nSteps here.\n",
    )
    .unwrap();

    let mut tabs = TabManager::new(&fs::read_to_string(&doc_a).unwrap(), Some(doc_a.clone()));
    assert_eq!(tabs.len(), 1);

    // Resolve and open `b.md#setup-guide`.
    let resolved = resolve_link("b.md#setup-guide", tabs.active().editor.file_path.as_deref(), None);
    let ResolvedLink::MarkdownFile { path, fragment } = resolved else {
        panic!("expected MarkdownFile, got {resolved:?}");
    };
    tabs.open_file(&path).unwrap();
    tabs.active_mut().ensure_parsed();
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.active().tab_label(), "b.md");

    let target = tabs
        .active()
        .parsed
        .find_heading_by_fragment(fragment.as_deref().unwrap())
        .expect("should find Setup Guide heading");
    assert_eq!(target.title, "Setup Guide");
    assert_eq!(
        tabs.active().editor.buffer.line_text(target.line_idx),
        "## Setup Guide"
    );

    // Make an unsaved edit in tab B, switch back to tab A, then follow the link to B again:
    // it must switch to the existing tab B without duplicating or discarding unsaved edits.
    tabs.active_mut().editor.move_doc_end(false);
    tabs.active_mut().editor.insert_text("\n## Live Unsaved Section\n");
    tabs.active_mut().ensure_parsed();
    assert!(tabs.active().editor.is_dirty());

    assert!(tabs.select_index(0));
    assert_eq!(tabs.active().tab_label(), "a.md");

    tabs.open_file(&path).unwrap();
    tabs.active_mut().ensure_parsed();
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.active().tab_label(), "b.md");
    assert!(tabs.active().editor.is_dirty());
    assert!(
        tabs.active()
            .parsed
            .find_heading_by_fragment("live-unsaved-section")
            .is_some()
    );
}

#[test]
fn focused_link_projection_exposes_full_span_as_clickable() {
    let md = "Read [the guide](guide.md#install) now.";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);
    let inlines = parsed.inlines_in(0..md.len());

    // Unfocused: display text hides syntax, hitbox covers only `the guide`.
    let unfocused = project_line(md, 0, 0, false, false, &inlines, 0..0, |_| None);
    assert_eq!(unfocused.display_text, "Read the guide now.");
    assert_eq!(unfocused.links.len(), 1);
    assert_eq!(
        &unfocused.display_text[unfocused.links[0].display_range.clone()],
        "the guide"
    );
    assert_eq!(unfocused.links[0].url, "guide.md#install");

    // Focused inside the link: full `[the guide](guide.md#install)` is revealed and clickable.
    let inside_url = md.find("guide.md").unwrap();
    let focused = project_line(
        md,
        0,
        0,
        false,
        false,
        &inlines,
        inside_url..inside_url,
        |_| None,
    );
    assert_eq!(focused.display_text, md);
    assert_eq!(focused.links.len(), 1);
    assert_eq!(
        &focused.display_text[focused.links[0].display_range.clone()],
        "[the guide](guide.md#install)"
    );
}

#[test]
fn helpers_percent_decode_slug_and_hover_preview() {
    assert_eq!(percent_decode("hello%20world%21"), "hello world!");
    assert_eq!(percent_decode("100% legit %ZZ"), "100% legit %ZZ");
    assert_eq!(gfm_slug("Hello, World! (2026)"), "hello-world-2026");

    assert_eq!(
        hover_preview_label(
            &ResolvedLink::SameDocumentAnchor {
                fragment: "intro".into()
            },
            "Ctrl"
        ),
        "Ctrl+Click to jump to #intro"
    );
    assert_eq!(
        hover_preview_label(
            &ResolvedLink::MissingLocalFile {
                display_target: "missing.md".into(),
                resolved_path: "missing.md".into(),
            },
            "Ctrl"
        ),
        "File not found: missing.md"
    );
}
