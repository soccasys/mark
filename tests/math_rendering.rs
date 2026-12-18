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

#[test]
fn all_mitex_default_spec_math_entries_compile_on_typst_0_15() {
    use mitex::{ArgPattern, ArgShape, CommandSpecItem, ContextFeature};

    let engine = MathEngine::global();
    let mut items: Vec<_> = mitex_spec_gen::DEFAULT_SPEC.items().collect();
    items.sort_by_key(|(k, _)| *k);

    let mut failures = Vec::new();
    for (name, item) in items {
        // Skip document/text-mode commands that are not math expressions.
        if matches!(
            name,
            "documentclass" | "usepackage" | "section" | "subsection" | "subsubsection"
                | "paragraph" | "subparagraph" | "chapter" | "part" | "title" | "author"
                | "date" | "maketitle" | "tableofcontents" | "item" | "caption" | "includegraphics"
                | "footnote" | "href" | "url" | "emph" | "document" | "figure" | "table"
                | "tabular" | "itemize" | "enumerate" | "center" | "quote" | "abstract"
                | "proof" | "theorem" | "lemma" | "corollary" | "definition" | "remark"
                | "example" | "proposition" | "verbatim" | "lstlisting" | "minipage"
                | "bibliography" | "bibliographystyle" | "par" | "newline" | "linebreak"
                | "pagebreak" | "newpage" | "clearpage" | "noindent" | "indent" | "centering"
        ) {
            continue;
        }
        match item {
            CommandSpecItem::Cmd(cmd) => {
                let sample = match &cmd.args {
                    ArgShape::Right { pattern } => match pattern {
                        ArgPattern::None => format!("\\{name}"),
                        ArgPattern::FixedLenTerm { len: 0 } => format!("\\{name}"),
                        ArgPattern::FixedLenTerm { len: 1 } => format!("\\{name}{{x}}"),
                        ArgPattern::FixedLenTerm { len: 2 } => format!("\\{name}{{x}}{{y}}"),
                        ArgPattern::FixedLenTerm { len: 3 } => format!("\\{name}{{x}}{{y}}{{z}}"),
                        ArgPattern::FixedLenTerm { .. } => continue,
                        ArgPattern::RangeLenTerm { min: 0 | 1, .. } => format!("\\{name}{{x}}"),
                        ArgPattern::RangeLenTerm { min: 2, .. } => format!("\\{name}{{x}}{{y}}"),
                        ArgPattern::RangeLenTerm { .. } => continue,
                        ArgPattern::Greedy => format!("\\{name} x"),
                        ArgPattern::Glob { .. } => format!("\\{name}{{x}}"),
                    },
                    ArgShape::Left1 => format!("\\sum\\{name}_i"),
                    ArgShape::InfixGreedy => format!("{{a \\{name} b}}"),
                };
                if let Err(diag) = engine.validate_latex(&sample, true) {
                    let typst = latex_to_typst(&sample).unwrap_or_default();
                    failures.push(format!("\\{name} -> `{typst}` : {}", diag.message));
                }
            }
            CommandSpecItem::Env(env) => {
                if matches!(
                    env.ctx_feature,
                    ContextFeature::IsFigure
                        | ContextFeature::IsTable
                        | ContextFeature::IsItemize
                        | ContextFeature::IsEnumerate
                ) {
                    continue;
                }
                let sample = match &env.args {
                    ArgPattern::None => {
                        format!("\\begin{{{name}}} a & b \\\\ c & d \\end{{{name}}}")
                    }
                    ArgPattern::FixedLenTerm { len: 1 } | ArgPattern::Glob { .. } => {
                        format!("\\begin{{{name}}}{{cc}} a & b \\\\ c & d \\end{{{name}}}")
                    }
                    _ => format!("\\begin{{{name}}} a & b \\\\ c & d \\end{{{name}}}"),
                };
                if let Err(diag) = engine.validate_latex(&sample, true) {
                    let typst = latex_to_typst(&sample).unwrap_or_default();
                    failures.push(format!("env {name} -> `{typst}` : {}", diag.message));
                }
            }
        }
    }

    assert!(
        failures.is_empty(),
        "expected 0 failing MiTeX DEFAULT_SPEC math entries on Typst 0.15, got {}:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn extended_engineering_and_ams_latex_macros_compile_cleanly() {
    let engine = MathEngine::global();
    let samples = [
        r"\atan2(y, x)",
        r"\atan(x) + \asin(x) + \acos(x) + \acot(x) + \asec(x) + \acsc(x)",
        r"\arccot(x) + \arcsec(x) + \arccsc(x) + \sech(x) + \csch(x)",
        r"\arsinh(x) + \arcosh(x) + \artanh(x) + \sinc(x)",
        r"\sgn(x) + \sign(x) + \tr(A) + \Tr(A) + \diag(v) + \rank(A)",
        r"\Var(X) + \Cov(X, Y) + \Corr(X, Y) + \Std(X) + \lcm(a, b)",
        r"\argmin_x f(x) + \argmax_x g(x) + \operatorname*{arg\,min}_x h(x)",
        r"\operatorname{atan2}(\sin\theta, \cos\theta) + \operatorname{arg0}(x)",
        r"\mathscr{L}\{f\} + \mathds{1}_{x > 0} + \pmb{\omega}",
        r"\boxed{x = 1} + \overset{a}{b} + \underset{c}{d} + \stackrel{!}{=}",
        r"\xrightarrow{f} + \xrightarrow[g]{f} + \xleftarrow{h} + \xleftrightarrow{k}",
        r"\big( x \big) + \Big[ y \Big] + \bigg\{ z \bigg\} + \Bigg| w \Bigg|",
        r"\hbar + A \cap B + \bigcap_{i} A_i + a \oplus b \otimes c \odot d \ominus e",
        r"\langle u, v \rangle + \llbracket x \rrbracket + \lfloor x \rfloor + \lceil x \rceil",
        r"\begin{array}{cc} a & b \\ c & d \end{array}",
        r"\sum_{\begin{subarray}{c} i > 0 \\ j > 0 \end{subarray}} a_{ij}",
        r"\begin{dcases} \frac{1}{2} & x > 0 \\ 0 & x \le 0 \end{dcases}",
        r"\begin{rcases} a &= 1 \\ b &= 2 \end{rcases} \implies a + b = 3",
        r"\begin{pmatrix*}[r] -1 & 2 \\ 3 & -4 \end{pmatrix*}",
        r"\begin{Vmatrix} a & b \\ c & d \end{Vmatrix}",
        r"\begin{alignat*}{2} a &= b &\quad c &= d \end{alignat*}",
        r"\begin{gather*} a = b \\ c = d \end{gather*}",
        r"\begin{gather*} \begin{aligned} a &= b \\ c &= d \end{aligned} \end{gather*}",
        r"\begin{aligned*} a &= b \\ c &= d \end{aligned*}",
        r"\begin{gathered*} a = b \\ c = d \end{gathered*}",
        r"\begin{split*} a &= b \\ c &= d \end{split*}",
        r"\begin{alignedat*}[t]{2} a &= b &\quad c &= d \end{alignedat*}",
        r"\begin{xxalignat}{2} a &= b &\quad c &= d \end{xxalignat}",
        r"\begin{multlined} a + b \\ + c + d \end{multlined}",
        r"\begin{psmallmatrix} 1 & 2 \\ 3 & 4 \end{psmallmatrix} + \begin{bsmallmatrix*}[r] -1 & 2 \\ 3 & -4 \end{bsmallmatrix*}",
        r"\begin{Bsmallmatrix} a & b \end{Bsmallmatrix} + \begin{vsmallmatrix} c & d \end{vsmallmatrix} + \begin{Vsmallmatrix} e & f \end{Vsmallmatrix}",
        r"\begin{displaymath} x = 1 \end{displaymath}",
        r"\begin{aligned}[t] a &= b \\[4pt] c &= d \\*[0.5em] e &= f \end{aligned}",
        r"\begin{aligned} a &= b \\ \intertext{and similarly} c &= d \\ \shortintertext{hence} e &= f \end{aligned}",
        r"\begin{aligned} a &= b \hfill \\ \displaybreak[2] \noalign{\vskip 2pt} c &= d \cr e &= f \end{aligned}",
        r"\underrightarrow{AB} + \overleftrightarrow{CD} + \bcancel{x} + \xcancel{y}",
        r"\text{atan2}(y, x) + \mathrm{atan2}(y, x) + \clip(x, -1, 1) + \softmax(z)",
    ];

    for latex in samples {
        engine
            .validate_latex(latex, true)
            .unwrap_or_else(|e| panic!("failed to validate `{latex}`: {e}"));
    }

    // Verify optional `[t]` / `[4pt]` stripping does not swallow real math brackets.
    let stripped = latex_to_typst(r"\begin{aligned}[t] a &= b \\[4pt] c &= d \end{aligned}").unwrap();
    assert!(!stripped.contains("[t]") && !stripped.contains("4pt"), "got: {stripped}");

    let preserved = latex_to_typst("\\begin{aligned}\n[x] &= 1 \\\\\n[a, b] &= c\n\\end{aligned}").unwrap();
    assert!(preserved.contains("\\[") && preserved.contains("\\]"), "expected math brackets preserved, got: {preserved}");
}

#[test]
fn inline_math_fractions_and_tall_expressions_are_not_vertically_clipped() {
    let engine = MathEngine::global();
    let opts = MathRenderOptions {
        font_size_px: 16.0,
        color_rgb: (30, 35, 45),
        scale_factor: 2.0,
        display_mode: false,
    };

    let cases = [
        r"e^{i\pi} + 1 = 0",
        r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        r"a, b \in \mathbb{R}",
        r"\sum_{k=1}^{n} \frac{1}{k^2}",
        r"\frac{a}{b + \frac{c}{d}}",
    ];

    for latex in cases {
        let rendered = engine
            .render_latex(latex, opts)
            .unwrap_or_else(|e| panic!("failed to render inline `{latex}`: {e}"));
        let w = rendered.width_px as usize;
        let h = rendered.height_px as usize;
        assert!(w > 8 && h > 8, "unexpectedly small render for `{latex}`: {w}x{h}");

        let row_has_ink = |row: usize| -> bool {
            let start = row * w * 4;
            let end = start + w * 4;
            rendered.rgba_premultiplied[start..end]
                .as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[3] > 20)
        };

        assert!(
            !row_has_ink(0),
            "top edge clipped for inline `{latex}` ({:.1}x{:.1} logical px)",
            rendered.logical_width,
            rendered.logical_height
        );
        assert!(
            !row_has_ink(h - 1),
            "bottom edge clipped for inline `{latex}` ({:.1}x{:.1} logical px)",
            rendered.logical_width,
            rendered.logical_height
        );
    }
}
