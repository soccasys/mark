use std::path::Path;
use std::time::Instant;

use mark::editor::DocumentBuffer;
use mark::markdown::{InlineKind, SyntaxHighlighter, VisualBlockKind, parse_markdown, project_line};
use mark::math::{MathCache, MathEngine, MathRenderOptions};

#[test]
#[ignore]
fn profile_large_markdown_doc() {
    let raw = match std::env::var("MARK_BENCH_FILE") {
        Ok(p) => std::fs::read_to_string(Path::new(&p)).expect("read MARK_BENCH_FILE"),
        Err(_) => include_str!("../samples/welcome.md").to_string(),
    };

    let t0 = Instant::now();
    let buf = DocumentBuffer::from_str(&raw);
    let t_buf = t0.elapsed();

    let t1 = Instant::now();
    let parsed = parse_markdown(&buf);
    let t_parse = t1.elapsed();

    let inline_math_count = parsed
        .inlines
        .iter()
        .filter(|i| matches!(i.kind, InlineKind::InlineMath { .. }))
        .count();
    let display_math_count = parsed
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, VisualBlockKind::DisplayMath { .. }))
        .count();
    let code_block_count = parsed
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, VisualBlockKind::CodeBlock { .. }))
        .count();

    println!("=== Document Stats ===");
    println!(
        "bytes={}, lines={}, blocks={}, inlines={}, outline={}",
        buf.len_bytes(),
        buf.line_count(),
        parsed.blocks.len(),
        parsed.inlines.len(),
        parsed.outline.len()
    );
    println!(
        "inline_math={}, display_math={}, code_blocks={}",
        inline_math_count, display_math_count, code_block_count
    );
    println!("buffer load: {:?}", t_buf);
    println!("parse_markdown: {:?}", t_parse);

    // 1. Measure word_count() (currently called every frame!)
    let t_wc = Instant::now();
    let wc = buf.word_count();
    println!("word_count ({wc} words): {:?}", t_wc.elapsed());

    // 2. Measure inlines_in() + project_line() across all lines (currently every frame!)
    let t_proj = Instant::now();
    let mut total_disp = 0usize;
    for block in &parsed.blocks {
        for li in block.line_range.clone() {
            let r = buf.line_content_range(li);
            let txt = buf.slice(r.clone());
            let inlines = parsed.inlines_in(r.clone());
            let p = project_line(&txt, r.start, 0, false, false, &inlines, 0..0, |_| Some(4));
            total_disp += p.display_text.len();
        }
    }
    println!(
        "full-doc inlines_in + project_line ({total_disp} disp bytes): {:?}",
        t_proj.elapsed()
    );

    // 3. Measure syntect highlighting across all code blocks (currently every frame!)
    let t_hl = Instant::now();
    let hl = SyntaxHighlighter::global();
    for block in &parsed.blocks {
        if let VisualBlockKind::CodeBlock {
            lang,
            content_lines,
        } = &block.kind
        {
            let lines: Vec<String> = content_lines.clone().map(|li| buf.line_text(li)).collect();
            let _ = hl.highlight_lines(lang.as_deref(), &lines, false);
        }
    }
    println!("full-doc syntect highlighting: {:?}", t_hl.elapsed());

    // 4. Measure MathCache behavior across ALL equations in the doc (simulating 2 frames!)
    let engine = MathEngine::global();
    let mut cache = MathCache::default();
    let opts_inline = MathRenderOptions {
        font_size_px: 16.0,
        color_rgb: (44, 49, 58),
        scale_factor: 2.0,
        display_mode: false,
    };
    let opts_display = MathRenderOptions {
        font_size_px: 18.4,
        color_rgb: (44, 49, 58),
        scale_factor: 2.0,
        display_mode: true,
    };

    for frame in 1..=2 {
        let t_m = Instant::now();
        let hits_before = cache.hits();
        let misses_before = cache.misses();
        for span in &parsed.inlines {
            if let InlineKind::InlineMath { latex } = &span.kind {
                let _ = cache.get_or_render(engine, latex, opts_inline);
            }
        }
        for block in &parsed.blocks {
            if let VisualBlockKind::DisplayMath { latex } = &block.kind {
                let _ = cache.get_or_render(engine, latex, opts_display);
            }
        }
        println!(
            "math frame {frame}: {:?} (hits={}, misses={}, cache_len={})",
            t_m.elapsed(),
            cache.hits() - hits_before,
            cache.misses() - misses_before,
            cache.len()
        );
    }
}
