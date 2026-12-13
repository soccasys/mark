use mark::math::{MathCache, MathEngine, MathRenderOptions, latex_to_typst};
use mark::ui::editor_element::rendered_math_to_gpui;

#[test]
fn mitex_converts_common_latex_expressions() {
    let samples = [
        r"e^{i\pi} + 1 = 0",
        r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        r"\int_{-\infty}^{\infty} e^{-x^2} \, dx = \sqrt{\pi}",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        r"\sum_{k=1}^{n} k = \frac{n(n+1)}{2}",
    ];
    for expr in samples {
        let typst = latex_to_typst(expr).unwrap_or_else(|e| panic!("failed on {expr}: {e}"));
        assert!(!typst.trim().is_empty());
    }
}

#[test]
fn typst_renders_display_and_inline_math_with_visible_ink() {
    let engine = MathEngine::global();
    let equations = [
        (r"e^{i\pi} + 1 = 0", false),
        (r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}", false),
        (r"\int_{-\infty}^{\infty} e^{-x^2} \, dx = \sqrt{\pi}", true),
        (
            r"\mathbf{A} = \begin{pmatrix} \cos\theta & -\sin\theta \\ \sin\theta & \cos\theta \end{pmatrix}",
            true,
        ),
        (
            r"f(x) = \begin{cases} x^2 & \text{if } x \ge 0 \\ -x & \text{if } x < 0 \end{cases}",
            true,
        ),
        (r"\sum_{k=1}^{n} k = \frac{n(n+1)}{2}, \; n \in \mathbb{N}", true),
        (r"\sqrt[3]{x^2 + 1} + \binom{n}{k}", true),
        (r"\mathcal{L}\{f(t)\} = \int_0^\infty f(t) e^{-st}\,dt, \quad \mathfrak{g}", true),
        (r"\begin{bmatrix} 1 & 0 \\ 0 & 1 \end{bmatrix}", true),
    ];

    for (latex, display_mode) in equations {
        let opts = MathRenderOptions {
            font_size_px: 18.0,
            color_rgb: (30, 35, 45),
            scale_factor: 2.0,
            display_mode,
        };
        let rendered = engine
            .render_latex(latex, opts)
            .unwrap_or_else(|e| panic!("failed to render `{latex}`: {e}"));

        assert!(rendered.width_px > 4, "too narrow for `{latex}`");
        assert!(rendered.height_px > 4, "too short for `{latex}`");
        assert_eq!(
            rendered.rgba_premultiplied.len(),
            (rendered.width_px * rendered.height_px * 4) as usize
        );

        // Verify non-transparent ink pixels were actually drawn.
        let inked_pixels = rendered
            .rgba_premultiplied
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 20)
            .count();
        assert!(
            inked_pixels > 10,
            "expected visible math ink for `{latex}`, got {inked_pixels}"
        );

        // Verify conversion to GPUI RenderImage succeeds.
        let gpui_img = rendered_math_to_gpui(&rendered).expect("gpui RenderImage conversion");
        assert!(gpui_img.logical_width > 2.0);
        assert!(gpui_img.logical_height > 2.0);
    }
}

#[test]
fn hidpi_scale_factor_scales_pixel_dimensions() {
    let engine = MathEngine::global();
    let opts_1x = MathRenderOptions {
        font_size_px: 18.0,
        color_rgb: (0, 0, 0),
        scale_factor: 1.0,
        display_mode: true,
    };
    let opts_2x = MathRenderOptions {
        scale_factor: 2.0,
        ..opts_1x
    };
    let r1 = engine.render_latex(r"\frac{a}{b}", opts_1x).unwrap();
    let r2 = engine.render_latex(r"\frac{a}{b}", opts_2x).unwrap();

    assert!(r2.width_px >= r1.width_px * 2 - 2 && r2.width_px <= r1.width_px * 2 + 2);
    assert!(r2.height_px >= r1.height_px * 2 - 2 && r2.height_px <= r1.height_px * 2 + 2);
    assert!((r1.logical_width - r2.logical_width).abs() < 1.5);
}

#[test]
fn empty_math_returns_clean_error_without_panicking() {
    let engine = MathEngine::global();
    let err = engine.render_latex("   ", MathRenderOptions::default());
    assert!(err.is_err());
}

#[test]
fn math_cache_tracks_hits_misses_and_evicts_at_capacity() {
    let engine = MathEngine::global();
    let mut cache = MathCache::new(2);
    let opts = MathRenderOptions::default();

    assert!(cache.get_or_render(engine, "x^2", opts).is_ok());
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    // Same key -> cache hit.
    assert!(cache.get_or_render(engine, " x^2 ", opts).is_ok());
    assert_eq!(cache.hits(), 1);

    // Insert 2 more distinct keys -> evicts oldest, capacity stays bounded at 2.
    assert!(cache.get_or_render(engine, "y^2", opts).is_ok());
    assert!(cache.get_or_render(engine, "z^2", opts).is_ok());
    assert_eq!(cache.len(), 2);
}
