use image::{ImageBuffer, Rgba};
use mark::export::{PdfExportOptions, export_markdown_to_pdf, export_markdown_to_pdf_file};
use tempfile::tempdir;

#[test]
fn exports_welcome_showcase_document_to_valid_pdf() {
    let md = include_str!("../samples/welcome.md");
    let opts = PdfExportOptions {
        title: Some("Welcome to Mark".to_string()),
        ..Default::default()
    };

    let pdf_bytes = export_markdown_to_pdf(md, &opts).expect("PDF export should succeed");
    assert!(
        pdf_bytes.starts_with(b"%PDF-"),
        "expected %PDF- header, got {:?}",
        &pdf_bytes[..pdf_bytes.len().min(16)]
    );
    assert!(
        pdf_bytes.len() > 10_000,
        "expected substantial PDF output with embedded fonts & math, got {} bytes",
        pdf_bytes.len()
    );
    let tail = String::from_utf8_lossy(&pdf_bytes[pdf_bytes.len().saturating_sub(64)..]);
    assert!(tail.contains("%%EOF"), "expected %%EOF trailer in PDF");
}

#[test]
fn exports_edge_cases_special_chars_broken_math_and_local_image_to_pdf() {
    let dir = tempdir().unwrap();

    // Create a small valid PNG image to test local image embedding.
    let img_path = dir.path().join("diagram.png");
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(32, 24, Rgba([37, 99, 235, 255]));
    img.save(&img_path).unwrap();

    let md = r#"# Special Chars: # $ * _ @ < > [ ] \ ~ /

Here is **bold**, *italic*, ~~strike~~, `inline #code` and a [link](https://typst.app) with a footnote[^note].

> Quoted text with special chars like @user and <tag>.

- [x] Checked task
- [ ] Unchecked task
  1. Nested ordered item
  2. Another item

```rust
let msg = "backticks ``` and #hashes inside code";
```

| Col A | Col B | Col C |
| :--- | :---: | ---: |
| 1 | $a^2 + b^2 = c^2$ | right |

Valid display math:

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$

Broken math should degrade gracefully without aborting export:

$$
\undefinedmacrothatdoesnotexist{1}{2}
$$

![Blue test box](diagram.png)

[^note]: Footnote content rendered natively by Typst.
"#;

    let out_pdf = dir.path().join("output.pdf");
    let opts = PdfExportOptions {
        title: Some("Edge Case Export".to_string()),
        base_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    };

    let size = export_markdown_to_pdf_file(md, &out_pdf, &opts)
        .expect("PDF export with broken math and local PNG should succeed");
    assert!(size > 5_000);
    let written = std::fs::read(&out_pdf).unwrap();
    assert!(written.starts_with(b"%PDF-"));
}
