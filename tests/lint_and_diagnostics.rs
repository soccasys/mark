use std::fs;
use std::path::PathBuf;

use mark::lint::{LintCategory, LintSeverity, lint_markdown_files, lint_markdown_str};
use mark::math::{MathEngine, localize_latex_error};
use tempfile::tempdir;

#[test]
fn localizes_common_latex_errors_accurately() {
    let engine = MathEngine::global();

    // 1. Unbalanced brace localization helper (`{` and `}`).
    let unclosed = r"\frac{a}{b";
    let span = localize_latex_error(unclosed, "unclosed delimiter", None)
        .expect("should localize unclosed brace");
    assert_eq!(&unclosed[span], "{");

    // 2. Extra closing brace -> exact `}` offset.
    let extra_close = r"x + y} + z";
    let span = localize_latex_error(extra_close, "unexpected }", None).unwrap();
    assert_eq!(&extra_close[span], "}");

    // 3. Unmatched \left -> highlights `\left`.
    let bad_left = r"\left( x + 1 )";
    let span = localize_latex_error(bad_left, "unclosed delimiter", None).unwrap();
    assert_eq!(&bad_left[span], r"\left");

    // 4. Unknown variable / macro typo -> highlights `\frca`.
    let typo = r"E = \frca{1}{2} m v^2";
    let diag = engine.validate_latex(typo, false).unwrap_err();
    let span = diag.latex_span.expect("should localize unknown macro");
    assert_eq!(&typo[span], r"\frca");

    // 5. Standard LaTeX `\partial`, `\!`, and `\pmod{...}` compile cleanly in Typst 0.15.
    assert!(
        engine
            .validate_latex(
                r"\frac{\partial h}{\partial x} + S\!\left(x\right) \pmod{360^\circ}",
                true
            )
            .is_ok()
    );
}

#[test]
fn linter_classifies_math_and_mermaid_as_errors_and_links_as_warnings() {
    let dir = tempdir().unwrap();
    let target_md = dir.path().join("guide.md");
    let img_png = dir.path().join("ok.png");
    let doc_md = dir.path().join("doc.md");

    fs::write(&target_md, "# Guide\n\n## Install\n").unwrap();
    fs::write(&img_png, [0u8; 8]).unwrap();

    let content = "\
# Main Document

Valid inline $e^{i\\pi} + 1 = 0$ and broken inline $\\frca{1}{2}$.

$$
\\notarealmacro{a}{b}
$$

```mermaid
not_a_valid_diagram_type ???
```

Links: [ok](guide.md#install), [bad anchor](guide.md#missing), [bad file](nope.md), [bad local](#nowhere), [web](https://example.com).

Images: ![ok](ok.png) and ![missing](missing.png).
";
    fs::write(&doc_md, content).unwrap();

    let report = lint_markdown_files(std::slice::from_ref(&doc_md)).unwrap();
    assert_eq!(report.files_checked, 1);
    assert_eq!(report.error_count(), 3);
    assert_eq!(report.warning_count(), 4);
    assert!(report.has_failures(false));
    assert!(report.has_failures(true));

    // Verify exact categories & severities.
    assert!(report.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Error
            && d.category == LintCategory::InlineMath
            && d.line == 3
            && d.highlight_span.is_some()
    }));
    assert!(report.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Error
            && d.category == LintCategory::DisplayMath
            && d.line == 6
    }));
    assert!(report.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Error && d.category == LintCategory::Mermaid
    }));
    assert!(report.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Warning
            && d.category == LintCategory::Anchor
            && d.message.contains("guide.md")
    }));
    assert!(report.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Warning
            && d.category == LintCategory::Link
            && d.message.contains("nope.md")
    }));
    assert!(report.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Warning
            && d.category == LintCategory::Anchor
            && d.message.contains("#nowhere")
    }));
    assert!(report.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Warning
            && d.category == LintCategory::Image
            && d.message.contains("missing.png")
    }));

    // Verify human & JSON formatting.
    let human = report.format_human();
    assert!(human.contains("error[inline-math]"));
    assert!(human.contains("error[display-math]"));
    assert!(human.contains("error[mermaid]"));
    assert!(human.contains("warning[link]"));
    assert!(human.contains("warning[anchor]"));
    assert!(human.contains("warning[image]"));
    assert!(human.contains("^^^^^"));
    assert!(human.contains("Checked 1 file: 3 errors, 4 warnings"));

    let json = report.format_json();
    assert!(json.contains("\"files_checked\": 1"));
    assert!(json.contains("\"error_count\": 3"));
    assert!(json.contains("\"warning_count\": 4"));
    assert!(json.contains("\"category\": \"inline-math\""));
    assert!(json.contains("\"highlight\":"));
}

#[test]
fn strict_mode_distinguishes_warnings_from_errors_and_welcome_sample_has_zero_errors() {
    let dir = tempdir().unwrap();
    let warn_only = dir.path().join("warn.md");
    fs::write(&warn_only, "# Title\n\nSee [broken](#missing-heading).\n").unwrap();

    let report = lint_markdown_files(&[warn_only]).unwrap();
    assert_eq!(report.error_count(), 0);
    assert_eq!(report.warning_count(), 1);
    assert!(!report.has_failures(false));
    assert!(report.has_failures(true));

    // Built-in showcase document should have zero math/mermaid errors.
    let welcome = include_str!("../samples/welcome.md");
    let diags = lint_markdown_str(welcome, &PathBuf::from("samples/welcome.md"));
    let errors: Vec<_> = diags
        .iter()
        .filter(|d| d.severity == LintSeverity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "expected zero math/mermaid errors in samples/welcome.md, got: {errors:?}"
    );
}

#[test]
fn lint_validates_frontmatter_docx_template_path() {
    let dir = tempdir().unwrap();
    let tpl_path = dir.path().join("valid.docx");
    mark::export::export_docx_starter_template_file(&tpl_path).unwrap();

    let md_valid = dir.path().join("ok.md");
    fs::write(&md_valid, "---\ndocx_template: valid.docx\n---\n\n# OK\n").unwrap();
    let report_ok = lint_markdown_files(&[md_valid]).unwrap();
    assert_eq!(report_ok.error_count(), 0);

    let md_missing = dir.path().join("bad.md");
    fs::write(
        &md_missing,
        "---\ndocx_template: missing.dotx\n---\n\n# Bad\n",
    )
    .unwrap();
    let report_bad = lint_markdown_files(&[md_missing]).unwrap();
    assert_eq!(report_bad.error_count(), 1);
    assert!(report_bad.diagnostics.iter().any(|d| {
        d.severity == LintSeverity::Error
            && d.category == LintCategory::FrontMatter
            && d.line == 2
            && d.message.contains("docx_template")
    }));
}
