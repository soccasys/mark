use mark::diagram::{
    MermaidCache, MermaidRenderOptions, render_mermaid_to_bitmap, render_mermaid_to_svg,
    validate_mermaid,
};
use mark::editor::DocumentBuffer;
use mark::export::{PdfExportOptions, export_markdown_to_pdf};
use mark::markdown::{VisualBlockKind, parse_markdown};
use mark::ui::editor_element::rendered_diagram_to_gpui;

#[test]
fn parses_mermaid_fenced_blocks_as_dedicated_visual_blocks() {
    let md = "# Diagrams\n\n```mermaid\nflowchart LR\n  A --> B\n```\n";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    let mermaid = parsed
        .blocks
        .iter()
        .find_map(|b| match &b.kind {
            VisualBlockKind::Mermaid { source, .. } => Some(source.as_str()),
            _ => None,
        })
        .expect("expected Mermaid visual block");

    assert!(mermaid.contains("flowchart LR"));
    assert!(mermaid.contains("A --> B"));
}

#[test]
fn renders_multiple_mermaid_diagram_types_to_svg_and_gpui_bitmaps() {
    let diagrams = [
        (
            "flowchart",
            "flowchart LR\n  A[Start] --> B{Valid?}\n  B -->|Yes| C[Render]\n  B -->|No| D[Fallback]",
        ),
        (
            "sequence",
            "sequenceDiagram\n  User->>Mark: Edit Markdown\n  Mark->>Typst: Render Math\n  Typst-->>Mark: Bitmap",
        ),
        (
            "state",
            "stateDiagram-v2\n  [*] --> Clean\n  Clean --> Dirty: Edit\n  Dirty --> Clean: Save / Undo",
        ),
        (
            "class",
            "classDiagram\n  class TabManager {\n    +new_tab()\n    +open_file()\n  }\n  TabManager --> DocumentTab",
        ),
        (
            "pie",
            "pie title Editor Stack\n  \"Rust\" : 70\n  \"GPUI\" : 20\n  \"Typst\" : 10",
        ),
    ];

    for (name, src) in diagrams {
        for dark_mode in [false, true] {
            let svg = render_mermaid_to_svg(src, dark_mode)
                .unwrap_or_else(|e| panic!("SVG failed for {name} (dark={dark_mode}): {e}"));
            assert!(svg.contains("<svg"), "missing <svg for {name}");

            let rendered = render_mermaid_to_bitmap(
                src,
                MermaidRenderOptions {
                    dark_mode,
                    scale_factor: 2.0,
                },
            )
            .unwrap_or_else(|e| panic!("bitmap failed for {name} (dark={dark_mode}): {e}"));

            assert!(rendered.width_px > 20, "too narrow for {name}");
            assert!(rendered.height_px > 20, "too short for {name}");
            assert_eq!(
                rendered.rgba_premultiplied.len(),
                (rendered.width_px * rendered.height_px * 4) as usize
            );

            let inked = rendered
                .rgba_premultiplied
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 20)
                .count();
            assert!(inked > 50, "expected visible ink for {name}");

            let gpui_img = rendered_diagram_to_gpui(&rendered).expect("gpui image conversion");
            assert!(gpui_img.logical_width > 10.0);
            assert!(gpui_img.logical_height > 10.0);
        }
    }
}

#[test]
fn mermaid_cache_tracks_hits_misses_and_bounds_capacity() {
    let mut cache = MermaidCache::new(2);
    let opts = MermaidRenderOptions::default();

    assert!(cache.get_or_render("flowchart LR; A-->B", opts).is_ok());
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    assert!(cache.get_or_render("  flowchart LR; A-->B  ", opts).is_ok());
    assert_eq!(cache.hits(), 1);

    assert!(cache.get_or_render("flowchart TD; X-->Y", opts).is_ok());
    assert!(cache.get_or_render("flowchart TD; P-->Q", opts).is_ok());
    assert_eq!(cache.len(), 2);
}

#[test]
fn empty_mermaid_returns_clean_error() {
    assert!(render_mermaid_to_svg("   ", false).is_err());
}

#[test]
fn mermaid_diagrams_export_cleanly_to_typst_pdf() {
    let md = r#"# Architecture Diagram

```mermaid
flowchart LR
    Editor[Mark Editor] --> Parser[pulldown-cmark]
    Parser --> PDF[Typst PDF]
```
"#;
    let pdf = export_markdown_to_pdf(md, &PdfExportOptions::default())
        .expect("PDF with Mermaid diagram should export cleanly");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 8_000);
}

#[test]
fn samples_diagrams_showcase_renders_and_exports_to_pdf() {
    let md = include_str!("../samples/diagrams.md");
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    let sources: Vec<&str> = parsed
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            VisualBlockKind::Mermaid { source, .. } => Some(source.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        sources.len() >= 9,
        "expected at least 9 Mermaid showcase diagrams, got {}",
        sources.len()
    );

    for (idx, src) in sources.iter().enumerate() {
        validate_mermaid(src).unwrap_or_else(|e| panic!("diagram #{idx} failed validation: {e}"));
        for dark_mode in [false, true] {
            let rendered = render_mermaid_to_bitmap(
                src,
                MermaidRenderOptions {
                    dark_mode,
                    scale_factor: 2.0,
                },
            )
            .unwrap_or_else(|e| panic!("diagram #{idx} (dark={dark_mode}) failed bitmap: {e}"));
            assert!(rendered.width_px > 40);
            assert!(rendered.height_px > 40);
            assert!(rendered_diagram_to_gpui(&rendered).is_some());
        }
    }

    let pdf = export_markdown_to_pdf(md, &PdfExportOptions::default())
        .expect("samples/diagrams.md should export cleanly to PDF");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 20_000);
}

#[test]
fn invalid_mermaid_reports_structured_diagnostic_with_line_number() {
    let broken = "stateDiagram-v2\n    [*] --> Ready\n    Ready --> --> Broken";
    let diag = validate_mermaid(broken).expect_err("broken state diagram should fail");
    assert!(!diag.message.is_empty());
    assert_eq!(diag.line, Some(3), "expected error on line 3, got {diag:?}");
}
