use std::fmt;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::{LazyHash, Scalar};
use typst::{Library, LibraryExt, World, WorldExt};
use typst_layout::PagedDocument;
use typst_render::RenderOptions;

/// Typst prelude providing the helper functions emitted by `mitex::convert_math`
/// (with Typst 0.15 compatibility).
pub const MITEX_TYPST_PRELUDE: &str = r#"
#let zws = sym.zws
#let diff = sym.partial
#let negthinspace = h(-1em / 6)
#let negmedspace = h(-2em / 9)
#let negthickspace = h(-5em / 18)
#let negthinmedspace = h(-5em / 18)
#let enspace = h(0.5em)
#let textwidth = 100%
#let pmod(m) = $#math.quad (#math.op("mod") #m)$
#let bmod = math.op("mod")
#let pod(m) = $#math.quad (#m)$
#let mitexcircledcirc = "\u{229A}"
#let mitexmho = "\u{2127}"
#let smallint = math.inline(sym.integral)
#let thickapprox = sym.approx
#let thicksim = sym.tilde.op
#let varGamma = math.italic(sym.Gamma)
#let varDelta = math.italic(sym.Delta)
#let varTheta = math.italic(sym.Theta)
#let varLambda = math.italic(sym.Lambda)
#let varXi = math.italic(sym.Xi)
#let varPi = math.italic(sym.Pi)
#let varSigma = math.italic(sym.Sigma)
#let varUpsilon = math.italic(sym.Upsilon)
#let varPhi = math.italic(sym.Phi)
#let varPsi = math.italic(sym.Psi)
#let varOmega = math.italic(sym.Omega)
#let TeX = math.upright("TeX")
#let LaTeX = math.upright("LaTeX")
#let KaTeX = math.upright("KaTeX")
#let mitexsqrt(..args) = if args.pos().len() == 1 { math.sqrt(args.pos().at(0)) } else { math.root(args.pos().at(0), args.pos().at(1)) }
#let mitexdisplay(body) = math.display(body)
#let mitexinline(body) = math.inline(body)
#let mitexscript(body) = math.script(body)
#let mitexsscript(body) = math.sscript(body)
#let mitexscriptscript(body) = math.sscript(body)
#let mitexbold(body) = math.bold(body)
#let mitexmathbf(body) = math.bold(math.upright(body))
#let mitexupright(body) = math.upright(body)
#let mitexitalic(body) = math.italic(body)
#let mitexsans(body) = math.sans(body)
#let mitexmono(body) = math.mono(body)
#let mitexfrak(body) = math.frak(body)
#let mitexbb(body) = math.bb(body)
#let mitexcal(body) = math.cal(body)
#let mitexover(body, over) = math.accent(body, over)
#let mitexunder(body, under) = math.underline(body)
#let mitexoverbrace(body, ..args) = math.overbrace(body, ..args)
#let mitexunderbrace(body, ..args) = math.underbrace(body, ..args)
#let mitexoverbracket(body, ..args) = math.overbracket(body, ..args)
#let mitexunderbracket(body, ..args) = math.underbracket(body, ..args)
#let mitexstack(top, bottom) = math.attach(bottom, t: top)
#let mitexcolor(..args) = if args.pos().len() >= 2 { args.pos().at(1) } else { none }
#let colortext(c, body) = body
#let colorbox(c, body) = box(inset: 2pt, radius: 2pt, fill: luma(240), body)
#let mitexleft(delim) = delim
#let mitexright(delim) = delim
#let mitexmiddle(delim) = delim
#let middle(delim) = delim
#let big(d) = math.lr(d, size: 120%)
#let Big(d) = math.lr(d, size: 150%)
#let bigg(d) = math.lr(d, size: 185%)
#let Bigg(d) = math.lr(d, size: 220%)
#let mitexlim = math.limits(math.op("lim"))
#let argmin = math.limits(math.op("arg min"))
#let argmax = math.limits(math.op("arg max"))
#let injlim = math.limits(math.op("inj lim"))
#let projlim = math.limits(math.op("proj lim"))
#let plim = math.limits(math.op("plim"))
#let cosec = math.op("cosec")
#let arcctg = math.op("arcctg")
#let arctg = math.op("arctg")
#let cotg = math.op("cotg")
#let ch = math.op("ch")
#let sh = math.op("sh")
#let th = math.op("th")
#let cth = math.op("cth")
#let mitexlabel(..args) = none
#let mitexref(name) = [#name]
#let mitexcite(name) = [#name]
#let mitexcaption(body) = [#body]
#let operatorname(name) = math.op(name)
#let operatornamewithlimits(name) = math.limits(math.op(name))
#let text(body) = [#body]
#let textmath(body) = [#body]
#let textrm(body) = [#body]
#let textbf(body) = strong([#body])
#let textit(body) = emph([#body])
#let textsf(body) = math.sans([#body])
#let texttt(body) = math.mono([#body])
#let textmd(body) = std.text(weight: "regular", [#body])
#let textnormal(body) = std.text(style: "normal", weight: "regular", [#body])
#let textup(body) = std.text(style: "normal", [#body])
#let mbox(body) = [#body]
#let hbox(body) = [#body]
#let binom(n, k) = math.binom(n, k)
#let dbinom(n, k) = math.display(math.binom(n, k))
#let tbinom(n, k) = math.inline(math.binom(n, k))
#let tfrac(a, b) = math.inline(math.frac(a, b))
#let dfrac(a, b) = math.display(math.frac(a, b))
#let cfrac(a, b) = math.display(math.frac(a, b))
#let mitexatop(a, b) = math.vec(delim: none, a, b)
#let mitexbrace(a, b) = math.vec(delim: "{", a, b)
#let mitexbrack(a, b) = math.vec(delim: "[", a, b)
#let overset(top, base) = math.attach(math.limits(base), t: top)
#let underset(bot, base) = math.attach(math.limits(base), b: bot)
#let stackrel(top, base) = math.attach(math.limits(base), t: top)
#let substack(..args) = math.scripts(args.pos().join(linebreak()))
#let boxed(body) = box(stroke: 0.6pt, inset: 3pt, body)
#let fbox(body) = box(stroke: 0.6pt, inset: 3pt, body)
#let bcancel(body) = math.cancel(inverted: true, body)
#let xcancel(body) = math.cancel(cross: true, body)
#let sout(body) = strike(body)
#let mathring(body) = math.accent(body, "\u{02DA}")
#let underbar(body) = math.underline(body)
#let overgroup(body) = math.overparen(body)
#let undergroup(body) = math.underparen(body)
#let overleftharpoon(body) = math.accent(body, sym.harpoon.lt)
#let overrightharpoon(body) = math.accent(body, sym.harpoon.rt)
#let overleftrightarrow(body) = math.accent(body, sym.arrow.l.r)
#let overlinesegment(body) = math.overline(body)
#let phantom(body) = hide(body)
#let hphantom(body) = hide(body)
#let vphantom(body) = hide(body)
#let mathclap(body) = body
#let hspace(x) = h(0.5em)
#let vspace(x) = none
#let raisebox(dist, body) = body
#let bra(x) = $chevron.l #x |$
#let ket(x) = $| #x chevron.r$
#let braket(x) = $chevron.l #x chevron.r$
#let Bra(x) = math.lr($chevron.l #x |$)
#let Ket(x) = math.lr($| #x chevron.r$)
#let Braket(x) = math.lr($chevron.l #x chevron.r$)
#let mitexset(x) = ${ #x }$
#let mitexSet(x) = math.lr(${ #x }$)
#let mathord(x) = math.class("normal", x)
#let mathop(x) = math.class("large", x)
#let mathbin(x) = math.class("binary", x)
#let mathrel(x) = math.class("relation", x)
#let mathopen(x) = math.class("opening", x)
#let mathclose(x) = math.class("closing", x)
#let mathpunct(x) = math.class("punctuation", x)
#let mathinner(x) = math.class("normal", x)
#let mitexxarrow(arr, ..args) = {
  let pos = args.pos()
  if pos.len() == 0 {
    arr
  } else if pos.len() == 1 {
    math.attach(math.limits(math.stretch(arr, size: 150%)), t: pos.at(0))
  } else {
    math.attach(math.limits(math.stretch(arr, size: 150%)), b: pos.at(0), t: pos.at(1))
  }
}
#let xrightarrow(..args) = mitexxarrow(sym.arrow.r, ..args)
#let xleftarrow(..args) = mitexxarrow(sym.arrow.l, ..args)
#let xleftrightarrow(..args) = mitexxarrow(sym.arrow.l.r, ..args)
#let xRightarrow(..args) = mitexxarrow(sym.arrow.r.double, ..args)
#let xLeftarrow(..args) = mitexxarrow(sym.arrow.l.double, ..args)
#let xLeftrightarrow(..args) = mitexxarrow(sym.arrow.l.r.double, ..args)
#let xhookleftarrow(..args) = mitexxarrow(sym.arrow.l.hook, ..args)
#let xhookrightarrow(..args) = mitexxarrow(sym.arrow.r.hook, ..args)
#let xleftharpoondown(..args) = mitexxarrow(sym.harpoon.lb, ..args)
#let xleftharpoonup(..args) = mitexxarrow(sym.harpoon.lt, ..args)
#let xrightharpoondown(..args) = mitexxarrow(sym.harpoon.rb, ..args)
#let xrightharpoonup(..args) = mitexxarrow(sym.harpoon.rt, ..args)
#let xleftrightharpoons(..args) = mitexxarrow(sym.harpoons.ltrb, ..args)
#let xrightleftharpoons(..args) = mitexxarrow(sym.harpoons.rtlb, ..args)
#let xlongequal(..args) = mitexxarrow(sym.eq, ..args)
#let xmapsto(..args) = mitexxarrow(sym.arrow.r.bar, ..args)
#let xtofrom(..args) = mitexxarrow(sym.arrows.rl, ..args)
#let xtwoheadleftarrow(..args) = mitexxarrow(sym.arrow.l.twohead, ..args)
#let xtwoheadrightarrow(..args) = mitexxarrow(sym.arrow.r.twohead, ..args)
#let toprule(..args) = none
#let midrule(..args) = none
#let bottomrule(..args) = none
#let mitexarray(arg0: none, ..args) = math.mat(delim: none, ..args.pos())
#let pmatrix(arg0: none, ..args) = math.mat(delim: "(", ..args.pos())
#let bmatrix(arg0: none, ..args) = math.mat(delim: "[", ..args.pos())
#let Bmatrix(arg0: none, ..args) = math.mat(delim: "{", ..args.pos())
#let vmatrix(arg0: none, ..args) = math.mat(delim: "|", ..args.pos())
#let Vmatrix(arg0: none, ..args) = math.mat(delim: "\u{2016}", ..args.pos())
#let matrix(arg0: none, ..args) = math.mat(delim: none, ..args.pos())
#let smallmatrix(arg0: none, ..args) = math.scripts(math.mat(delim: none, ..args.pos()))
#let cases(..args) = math.cases(..args.pos())
#let rcases(..args) = math.cases(reverse: true, ..args.pos())
#let aligned(..args) = args.pos().join(linebreak())
#let alignedat(arg0: none, ..args) = args.pos().join(linebreak())
#let align(..args) = args.pos().join(linebreak())
#let gathered(..args) = args.pos().join(linebreak())
#let gather(..args) = args.pos().join(linebreak())
#let split(..args) = args.pos().join(linebreak())
"#;

/// Normalizes common engineering, physics, CS, ML, and AMS/mathtools LaTeX macros and
/// environments into canonical AMS LaTeX supported by both `mitex` and Mark's OMML converter.
pub fn preprocess_latex_math(latex: &str) -> String {
    let bytes = latex.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 32);
    let mut i = 0usize;

    while i < len {
        // Preserve LaTeX comments verbatim.
        if bytes[i] == b'%' {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            out.push_str(&latex[start..i]);
            continue;
        }

        if bytes[i] != b'\\' {
            let ch = latex[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        // Backslash sequence.
        if i + 1 >= len {
            out.push('\\');
            break;
        }

        let next = bytes[i + 1];
        if !next.is_ascii_alphabetic() {
            // Line break `\\` with optional `*` (no-pagebreak) and `[<dim>]` row spacing.
            if next == b'\\' {
                out.push_str("\\\\");
                i += 2;
                if bytes.get(i) == Some(&b'*') {
                    i += 1;
                }
                i = skip_optional_tex_dim_arg(latex, i);
                continue;
            }
            // Escaped symbol (`\{`, `\,`, `\%`, etc.) — copy verbatim.
            let ch = latex[i + 1..].chars().next().unwrap();
            out.push('\\');
            out.push(ch);
            i += 1 + ch.len_utf8();
            continue;
        }

        let cmd_start = i + 1;
        let mut cmd_end = cmd_start;
        while cmd_end < len && bytes[cmd_end].is_ascii_alphabetic() {
            cmd_end += 1;
        }
        let cmd = &latex[cmd_start..cmd_end];

        // Copy raw text-mode arguments verbatim so we never rewrite prose inside `\text{...}`.
        if matches!(
            cmd,
            "text" | "textrm" | "textbf" | "textit" | "textsf" | "texttt" | "textmd"
                | "textnormal" | "textup" | "mbox" | "hbox"
        ) {
            out.push_str(&latex[i..cmd_end]);
            i = cmd_end;
            if let Some(group_end) = scan_braced_group(latex, i) {
                out.push_str(&latex[i..group_end]);
                i = group_end;
            }
            continue;
        }

        // AMS `\intertext{...}` / `\shortintertext{...}` inside aligned/gather environments.
        if matches!(cmd, "intertext" | "shortintertext") {
            i = cmd_end;
            if let Some(group_end) = scan_braced_group(latex, i) {
                let trimmed_prev = out.trim_end();
                if !trimmed_prev.is_empty()
                    && !trimmed_prev.ends_with("\\\\")
                    && !ends_with_begin_env(trimmed_prev)
                {
                    out.push_str(" \\\\ ");
                }
                out.push_str("\\text");
                out.push_str(&latex[i..group_end]);
                i = group_end;
                let rest = latex[i..].trim_start();
                if !rest.is_empty() && !rest.starts_with("\\\\") && !rest.starts_with("\\end{") {
                    out.push_str(" \\\\");
                }
            }
            continue;
        }

        // Layout/page-break hints with no visual glyphs.
        if matches!(cmd, "displaybreak" | "allowdisplaybreaks") {
            i = skip_optional_bracket_arg(latex, cmd_end);
            continue;
        }
        if cmd == "noalign" {
            i = scan_braced_group(latex, cmd_end).unwrap_or(cmd_end);
            continue;
        }

        // Special-case `\atan2` (digit immediately following `\atan`).
        if cmd == "atan"
            && bytes.get(cmd_end) == Some(&b'2')
            && !bytes
                .get(cmd_end + 1)
                .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            out.push_str("\\operatorname{atan2}");
            i = cmd_end + 1;
            continue;
        }

        // Normalize extra AMS/mathtools environments (`\begin{...}` and `\end{...}`).
        if (cmd == "begin" || cmd == "end")
            && let Some((env_name, after_group)) = parse_env_braced_name(latex, cmd_end)
            && let Some((mapped_env, opt_arg)) = map_extra_env(env_name)
        {
            out.push('\\');
            out.push_str(cmd);
            out.push('{');
            out.push_str(mapped_env);
            out.push('}');
            i = after_group;
            if cmd == "begin" {
                i = match opt_arg {
                    EnvOptArg::None => i,
                    EnvOptArg::AnyBracket => skip_optional_bracket_arg(latex, i),
                    EnvOptArg::VerticalAlign => skip_optional_valign_arg(latex, i),
                };
            }
            continue;
        }

        if let Some(replacement) = map_extra_latex_command(cmd) {
            out.push_str(replacement);
            // If replacement ends with an alphabetic command (e.g. `\mathcal`) and the next
            // char in the original input is alphabetic, keep a separating space.
            if replacement.ends_with(|c: char| c.is_ascii_alphabetic())
                && bytes.get(cmd_end).is_some_and(u8::is_ascii_alphabetic)
            {
                out.push(' ');
            }
            i = cmd_end;
            continue;
        }

        out.push_str(&latex[i..cmd_end]);
        i = cmd_end;
    }

    out
}

fn scan_braced_group(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_env_braced_name(s: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    let name_start = i + 1;
    let close = s[name_start..].find('}')?;
    let name_end = name_start + close;
    Some((s[name_start..name_end].trim(), name_end + 1))
}

#[derive(Clone, Copy)]
enum EnvOptArg {
    None,
    /// Strip any optional `[...]` argument (e.g. `[r]` on starred `mathtools` matrices).
    AnyBracket,
    /// Strip only single-letter vertical alignment `[t]` / `[b]` / `[c]` on the same line
    /// (e.g. `\begin{aligned}[t]`, `\begin{gathered}[b]`) so math brackets like `[x] &= 1`
    /// on the following line are never swallowed.
    VerticalAlign,
}

fn ends_with_begin_env(trimmed: &str) -> bool {
    let Some(close) = trimmed.strip_suffix('}') else {
        return false;
    };
    let Some(open) = close.rfind('{') else {
        return false;
    };
    close[..open].trim_end().ends_with("\\begin")
}

fn skip_optional_bracket_arg(s: &str, start: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'[') {
        return start;
    }
    if let Some(close) = s[i + 1..].find(']') {
        i + 1 + close + 1
    } else {
        start
    }
}

fn skip_optional_valign_arg(s: &str, start: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'[') {
        return start;
    }
    let Some(rel_close) = s[i + 1..].find(']') else {
        return start;
    };
    let inner = &s[i + 1..i + 1 + rel_close];
    if !inner.contains('\n') && matches!(inner.trim(), "t" | "b" | "c") {
        i + 1 + rel_close + 1
    } else {
        start
    }
}

fn skip_optional_tex_dim_arg(s: &str, start: usize) -> usize {
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'[') {
        return start;
    }
    let Some(rel_close) = s[i + 1..].find(']') else {
        return start;
    };
    let inner = &s[i + 1..i + 1 + rel_close];
    if !inner.contains('\n') && is_tex_dimension(inner) {
        i + 1 + rel_close + 1
    } else {
        start
    }
}

fn is_tex_dimension(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return false;
    }
    if s.contains('\\') {
        let rest = s.trim_start_matches(|c: char| {
            c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | ' ')
        });
        return matches!(
            rest,
            "\\jot"
                | "\\baselineskip"
                | "\\normalbaselineskip"
                | "\\smallskipamount"
                | "\\medskipamount"
                | "\\bigskipamount"
        );
    }
    let s = s.strip_prefix(['+', '-']).unwrap_or(s).trim_start();
    let num_end = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let num_part = &s[..num_end];
    if num_part.is_empty() || num_part == "." {
        return false;
    }
    let unit = s[num_end..].trim();
    matches!(
        unit,
        "pt" | "em" | "ex" | "mm" | "cm" | "in" | "pc" | "bp" | "dd" | "cc" | "sp" | "mu" | "px"
    )
}

fn map_extra_env(env: &str) -> Option<(&'static str, EnvOptArg)> {
    match env {
        "dcases" | "dcases*" | "cases*" => Some(("cases", EnvOptArg::None)),
        "drcases" | "drcases*" | "rcases*" => Some(("rcases", EnvOptArg::None)),
        "pmatrix*" | "psmallmatrix" | "psmallmatrix*" => {
            Some(("pmatrix", EnvOptArg::AnyBracket))
        }
        "bmatrix*" | "bsmallmatrix" | "bsmallmatrix*" => {
            Some(("bmatrix", EnvOptArg::AnyBracket))
        }
        "Bmatrix*" | "Bsmallmatrix" | "Bsmallmatrix*" => {
            Some(("Bmatrix", EnvOptArg::AnyBracket))
        }
        "vmatrix*" | "vsmallmatrix" | "vsmallmatrix*" => {
            Some(("vmatrix", EnvOptArg::AnyBracket))
        }
        "Vmatrix*" | "Vsmallmatrix" | "Vsmallmatrix*" => {
            Some(("Vmatrix", EnvOptArg::AnyBracket))
        }
        "matrix*" => Some(("matrix", EnvOptArg::AnyBracket)),
        "smallmatrix*" => Some(("smallmatrix", EnvOptArg::AnyBracket)),
        "alignat" | "alignat*" | "alignedat" | "alignedat*" | "xxalignat" => {
            Some(("alignedat", EnvOptArg::VerticalAlign))
        }
        "aligned" | "aligned*" | "flalign" | "flalign*" | "eqnarray" | "eqnarray*" | "split*" => {
            Some(("aligned", EnvOptArg::VerticalAlign))
        }
        "gather*" | "gathered" | "gathered*" | "multline" | "multline*" | "multlined"
        | "equation" | "equation*" | "subequations" | "displaymath" | "math" => {
            Some(("gathered", EnvOptArg::VerticalAlign))
        }
        _ => None,
    }
}

fn map_extra_latex_command(cmd: &str) -> Option<&'static str> {
    match cmd {
        // Trigonometric & hyperbolic functions
        "atan" => Some("\\operatorname{atan}"),
        "asin" => Some("\\operatorname{asin}"),
        "acos" => Some("\\operatorname{acos}"),
        "acot" => Some("\\operatorname{acot}"),
        "asec" => Some("\\operatorname{asec}"),
        "acsc" => Some("\\operatorname{acsc}"),
        "arccot" => Some("\\operatorname{arccot}"),
        "arcsec" => Some("\\operatorname{arcsec}"),
        "arccsc" => Some("\\operatorname{arccsc}"),
        "sech" => Some("\\operatorname{sech}"),
        "csch" => Some("\\operatorname{csch}"),
        "arsinh" => Some("\\operatorname{arsinh}"),
        "arcosh" => Some("\\operatorname{arcosh}"),
        "artanh" => Some("\\operatorname{artanh}"),
        "arcoth" => Some("\\operatorname{arcoth}"),
        "arsech" => Some("\\operatorname{arsech}"),
        "arcsch" => Some("\\operatorname{arcsch}"),
        "arcsinh" => Some("\\operatorname{arcsinh}"),
        "arccosh" => Some("\\operatorname{arccosh}"),
        "arctanh" => Some("\\operatorname{arctanh}"),
        "arccoth" => Some("\\operatorname{arccoth}"),
        "arcsech" => Some("\\operatorname{arcsech}"),
        "arccsch" => Some("\\operatorname{arccsch}"),
        "sinc" => Some("\\operatorname{sinc}"),
        // Engineering, linear algebra, probability, optimization, CS/ML operators
        "sgn" => Some("\\operatorname{sgn}"),
        "sign" => Some("\\operatorname{sign}"),
        "tr" => Some("\\operatorname{tr}"),
        "Tr" => Some("\\operatorname{Tr}"),
        "diag" => Some("\\operatorname{diag}"),
        "rank" => Some("\\operatorname{rank}"),
        "nullity" => Some("\\operatorname{nullity}"),
        "span" => Some("\\operatorname{span}"),
        "im" => Some("\\operatorname{im}"),
        "coker" => Some("\\operatorname{coker}"),
        "codim" => Some("\\operatorname{codim}"),
        "supp" => Some("\\operatorname{supp}"),
        "dom" => Some("\\operatorname{dom}"),
        "ran" => Some("\\operatorname{ran}"),
        "dist" => Some("\\operatorname{dist}"),
        "diam" => Some("\\operatorname{diam}"),
        "vol" => Some("\\operatorname{vol}"),
        "conv" => Some("\\operatorname{conv}"),
        "aff" => Some("\\operatorname{aff}"),
        "Var" => Some("\\operatorname{Var}"),
        "Cov" => Some("\\operatorname{Cov}"),
        "Corr" => Some("\\operatorname{Corr}"),
        "Std" => Some("\\operatorname{Std}"),
        "Bias" => Some("\\operatorname{Bias}"),
        "MSE" => Some("\\operatorname{MSE}"),
        "RMSE" => Some("\\operatorname{RMSE}"),
        "lcm" => Some("\\operatorname{lcm}"),
        "ord" => Some("\\operatorname{ord}"),
        "res" => Some("\\operatorname{res}"),
        "Res" => Some("\\operatorname{Res}"),
        "grad" => Some("\\operatorname{grad}"),
        "curl" => Some("\\operatorname{curl}"),
        "laplacian" => Some("\\Delta"),
        "clip" => Some("\\operatorname{clip}"),
        "clamp" => Some("\\operatorname{clamp}"),
        "softmax" => Some("\\operatorname{softmax}"),
        "sigmoid" => Some("\\operatorname{sigmoid}"),
        "relu" => Some("\\operatorname{ReLU}"),
        "round" => Some("\\operatorname{round}"),
        "varlimsup" => Some("\\limsup"),
        "varliminf" => Some("\\liminf"),
        // Formatting, accents & overlap helpers
        "mathscr" => Some("\\mathcal"),
        "mathds" => Some("\\mathbb"),
        "pmb" => Some("\\boldsymbol"),
        "llap" | "rlap" | "clap" | "mathllap" | "mathrlap" => Some("\\mathclap"),
        "underrightarrow" => Some("\\underset{\\rightarrow}"),
        "underleftarrow" => Some("\\underset{\\leftarrow}"),
        "underleftrightarrow" => Some("\\underset{\\leftrightarrow}"),
        "hfill" | "hfil" => Some("\\quad"),
        "cr" => Some("\\\\"),
        _ => None,
    }
}

/// Rewrites Typst 0.12 symbol names and keyword-colliding function names emitted by
/// `mitex 0.2.4` into valid Typst 0.15 equivalents, leaving quoted string literals untouched.
fn normalize_typst_for_0_15(typst: &str) -> String {
    let bytes = typst.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 16);
    let mut i = 0usize;

    while i < len {
        // Skip string literals verbatim.
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push_str(&typst[start..i]);
            continue;
        }

        if bytes[i].is_ascii_alphabetic() {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                // Stop before a trailing `.` that isn't followed by an identifier segment.
                if bytes[i] == b'.'
                    && !bytes
                        .get(i + 1)
                        .is_some_and(|b| b.is_ascii_alphabetic())
                {
                    break;
                }
                i += 1;
            }
            let ident = &typst[start..i];
            let followed_by_lparen = bytes.get(i) == Some(&b'(');
            let preceded_by_dot_or_hash =
                start > 0 && matches!(bytes[start - 1], b'.' | b'#');

            if !preceded_by_dot_or_hash {
                if followed_by_lparen
                    && let Some(fn_repl) = match ident {
                        "set" => Some("mitexset"),
                        "Set" => Some("mitexSet"),
                        "brace" => Some("mitexbrace"),
                        "brack" => Some("mitexbrack"),
                        "atop" => Some("mitexatop"),
                        _ => None,
                    }
                {
                    out.push_str(fn_repl);
                    continue;
                }
                if let Some(sym_repl) = map_typst_0_12_symbol(ident) {
                    out.push_str(sym_repl);
                    continue;
                }
            }

            out.push_str(ident);
            continue;
        }

        let ch = typst[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn map_typst_0_12_symbol(ident: &str) -> Option<&'static str> {
    match ident {
        "sect" => Some("inter"),
        "sect.big" => Some("inter.big"),
        "sect.double" => Some("inter.double"),
        "sect.sq" => Some("inter.sq"),
        "planck.reduce" => Some("planck"),
        "plus.circle" => Some("plus.o"),
        "plus.circle.big" => Some("plus.o.big"),
        "minus.circle" => Some("minus.o"),
        "times.circle" => Some("times.o"),
        "times.circle.big" => Some("times.o.big"),
        "dot.circle" => Some("dot.o"),
        "dot.circle.big" => Some("dot.o.big"),
        "ast.circle" => Some("ast.o"),
        "dash.circle" => Some("dash.o"),
        "circle.nested" => Some("mitexcircledcirc"),
        "arrow.l.dash" => Some("arrow.l.dashed"),
        "arrow.r.dash" => Some("arrow.r.dashed"),
        "angle.l" => Some("chevron.l"),
        "angle.r" => Some("chevron.r"),
        "bracket.l.double" => Some("bracket.stroked.l"),
        "bracket.r.double" => Some("bracket.stroked.r"),
        "ohm.inv" => Some("mitexmho"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MathRenderOptions {
    /// Font size in logical pixels (roughly 1px = 0.75pt; converted cleanly for Typst).
    pub font_size_px: f32,
    /// Foreground color as `(r, g, b)`.
    pub color_rgb: (u8, u8, u8),
    /// Window scale factor for crisp HiDPI rasterization (e.g. `1.0`, `2.0`).
    pub scale_factor: f32,
    /// `true` for display math (`$$...$$`), `false` for inline math (`$...$`).
    pub display_mode: bool,
}

impl Default for MathRenderOptions {
    fn default() -> Self {
        Self {
            font_size_px: 16.0,
            color_rgb: (30, 30, 35),
            scale_factor: 2.0,
            display_mode: true,
        }
    }
}

/// Rasterized LaTeX equation ready for display or conversion into a GPUI `RenderImage`.
#[derive(Debug, Clone)]
pub struct RenderedMath {
    pub width_px: u32,
    pub height_px: u32,
    pub logical_width: f32,
    pub logical_height: f32,
    /// Premultiplied RGBA8 pixels (`width_px * height_px * 4` bytes) from `tiny-skia`.
    pub rgba_premultiplied: Vec<u8>,
}

/// Structured error diagnostic returned when converting or compiling a LaTeX math expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MathDiagnostic {
    /// Human-readable error description (e.g. `"unknown variable: frca"`).
    pub message: String,
    /// Optional byte range inside the raw LaTeX string where the error was localized.
    pub latex_span: Option<Range<usize>>,
    /// Optional offending snippet from the generated Typst expression.
    pub typst_snippet: Option<String>,
}

impl fmt::Display for MathDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for MathDiagnostic {}

#[derive(Debug, Clone)]
pub enum MathError {
    EmptyInput,
    MitexConversion(String),
    TypstCompile(String),
    NoPagesProduced,
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => write!(f, "Empty math expression"),
            Self::MitexConversion(msg) => write!(f, "LaTeX parse error: {msg}"),
            Self::TypstCompile(msg) => write!(f, "Math layout error: {msg}"),
            Self::NoPagesProduced => write!(f, "Typst produced no output pages"),
        }
    }
}

impl std::error::Error for MathError {}

/// Converts LaTeX math source into Typst 0.15 math source using `mitex` plus
/// Mark's LaTeX macro normalizer and Typst 0.15 symbol upgrade pass.
pub fn latex_to_typst(latex: &str) -> Result<String, MathError> {
    let trimmed = latex.trim();
    if trimmed.is_empty() {
        return Err(MathError::EmptyInput);
    }
    let normalized = preprocess_latex_math(trimmed);
    let raw_typst = mitex::convert_math(&normalized, None).map_err(MathError::MitexConversion)?;
    Ok(normalize_typst_for_0_15(&raw_typst))
}

/// Reusable pure-Rust LaTeX -> Typst -> RGBA raster engine.
///
/// Fonts (`typst-assets`, including New Computer Modern Math) and the Typst standard
/// library are initialized once and shared across all equation renders.
pub struct MathEngine {
    library: Arc<LazyHash<Library>>,
    book: Arc<LazyHash<FontBook>>,
    fonts: Arc<Vec<Font>>,
}

static GLOBAL_ENGINE: OnceLock<MathEngine> = OnceLock::new();

impl MathEngine {
    pub fn global() -> &'static Self {
        GLOBAL_ENGINE.get_or_init(Self::new)
    }

    pub fn new() -> Self {
        let mut fonts = Vec::new();
        for data in typst_assets::fonts() {
            let bytes = Bytes::new(data);
            for font in Font::iter(bytes) {
                fonts.push(font);
            }
        }
        let book = FontBook::from_fonts(&fonts);
        let library = Library::default();
        Self {
            library: Arc::new(LazyHash::new(library)),
            book: Arc::new(LazyHash::new(book)),
            fonts: Arc::new(fonts),
        }
    }

    /// Validates a LaTeX math expression through `mitex` + `typst::compile` without rasterizing
    /// pixels, returning a structured `MathDiagnostic` with best-effort LaTeX span localization.
    pub fn validate_latex(&self, latex: &str, display_mode: bool) -> Result<(), MathDiagnostic> {
        self.compile_latex_document(
            latex,
            MathRenderOptions {
                display_mode,
                ..Default::default()
            },
        )
        .map(|_| ())
    }

    /// Renders a LaTeX math string into a crisp premultiplied-RGBA bitmap, returning a
    /// structured `MathDiagnostic` with best-effort LaTeX error localization on failure.
    pub fn render_latex_diagnosed(
        &self,
        latex: &str,
        opts: MathRenderOptions,
    ) -> Result<RenderedMath, MathDiagnostic> {
        let document = self.compile_latex_document(latex, opts)?;
        let scale = opts.scale_factor.clamp(1.0, 4.0);
        let page = document.pages().first().ok_or_else(|| MathDiagnostic {
            message: "Typst produced no output pages".to_string(),
            latex_span: None,
            typst_snippet: None,
        })?;
        let pixel_per_pt = (4.0_f64 / 3.0_f64) * (scale as f64);
        let render_opts = RenderOptions {
            pixel_per_pt: Scalar::new(pixel_per_pt),
            render_bleed: false,
        };
        let pixmap = typst_render::render(page, &render_opts);
        let width_px = pixmap.width();
        let height_px = pixmap.height();
        let logical_width = width_px as f32 / scale;
        let logical_height = height_px as f32 / scale;

        Ok(RenderedMath {
            width_px,
            height_px,
            logical_width,
            logical_height,
            rgba_premultiplied: pixmap.take(),
        })
    }

    fn compile_latex_document(
        &self,
        latex: &str,
        opts: MathRenderOptions,
    ) -> Result<PagedDocument, MathDiagnostic> {
        let trimmed = latex.trim();
        if trimmed.is_empty() {
            return Err(MathDiagnostic {
                message: "Empty math expression".to_string(),
                latex_span: None,
                typst_snippet: None,
            });
        }
        let normalized = preprocess_latex_math(trimmed);
        let raw_typst = mitex::convert_math(&normalized, None).map_err(|msg| {
            let latex_span = localize_latex_error(latex, &msg, None);
            MathDiagnostic {
                message: format!("LaTeX parse error: {msg}"),
                latex_span,
                typst_snippet: None,
            }
        })?;
        let typst_math = normalize_typst_for_0_15(&raw_typst);
        self.compile_typst_document(&typst_math, Some(latex), opts)
    }

    fn compile_typst_document(
        &self,
        typst_math: &str,
        raw_latex: Option<&str>,
        opts: MathRenderOptions,
    ) -> Result<PagedDocument, MathDiagnostic> {
        let font_size_pt = (opts.font_size_px * 0.80).clamp(6.0, 96.0);
        let (r, g, b) = opts.color_rgb;
        let margin = if opts.display_mode { "4pt" } else { "1.5pt" };

        let (equation, inline_bbox_rule) = if opts.display_mode {
            (format!("$ {} $", typst_math.trim()), "")
        } else {
            // Render inline math inside a block equation frame with `math.inline(...)` so
            // Typst keeps compact inline math style/limits while sizing the page height to
            // the full vertical ink bounds instead of clipping tall fractions to a text line.
            (
                format!("${}$", typst_math.trim()),
                "#show math.equation.where(block: false): it => math.equation(block: true, math.inline(it.body))\n",
            )
        };

        let document_src = format!(
            "#set page(width: auto, height: auto, margin: {margin}, fill: none)\n\
             #set text(size: {font_size_pt:.2}pt, fill: rgb(\"#{r:02x}{g:02x}{b:02x}\"))\n\
             {inline_bbox_rule}\
             {MITEX_TYPST_PRELUDE}\n\
             {equation}\n"
        );

        let source = Source::detached(document_src);
        let world = EphemeralMathWorld {
            library: Arc::clone(&self.library),
            book: Arc::clone(&self.book),
            fonts: Arc::clone(&self.fonts),
            source,
        };

        let compiled = typst::compile::<PagedDocument>(&world);
        compiled.output.map_err(|errors| {
            let mut messages = Vec::new();
            let mut first_snippet: Option<String> = None;
            let mut first_msg = String::new();
            for e in errors {
                let m = e.message.to_string();
                if first_msg.is_empty() {
                    first_msg = m.clone();
                }
                if first_snippet.is_none()
                    && let Some(range) = world.range(e.span)
                    && let Some(slice) = world.source.text().get(range)
                {
                    let trimmed_slice = slice.trim();
                    if !trimmed_slice.is_empty() {
                        first_snippet = Some(trimmed_slice.to_string());
                    }
                }
                messages.push(m);
            }
            let combined = messages.join("; ");
            let latex_span = raw_latex
                .and_then(|src| localize_latex_error(src, &first_msg, first_snippet.as_deref()));
            MathDiagnostic {
                message: combined,
                latex_span,
                typst_snippet: first_snippet,
            }
        })
    }

    /// Renders a LaTeX math string into a crisp premultiplied-RGBA bitmap.
    pub fn render_latex(
        &self,
        latex: &str,
        opts: MathRenderOptions,
    ) -> Result<RenderedMath, MathError> {
        let typst_math = latex_to_typst(latex)?;
        self.render_typst_math(&typst_math, opts)
    }

    /// Renders already-converted Typst math source into a premultiplied-RGBA bitmap.
    pub fn render_typst_math(
        &self,
        typst_math: &str,
        opts: MathRenderOptions,
    ) -> Result<RenderedMath, MathError> {
        let document = self
            .compile_typst_document(typst_math, None, opts)
            .map_err(|d| MathError::TypstCompile(d.message))?;
        let scale = opts.scale_factor.clamp(1.0, 4.0);
        let page = document.pages().first().ok_or(MathError::NoPagesProduced)?;
        // 1pt = 4/3 logical px, times HiDPI scale factor.
        let pixel_per_pt = (4.0_f64 / 3.0_f64) * (scale as f64);
        let render_opts = RenderOptions {
            pixel_per_pt: Scalar::new(pixel_per_pt),
            render_bleed: false,
        };
        let pixmap = typst_render::render(page, &render_opts);
        let width_px = pixmap.width();
        let height_px = pixmap.height();
        let logical_width = width_px as f32 / scale;
        let logical_height = height_px as f32 / scale;

        Ok(RenderedMath {
            width_px,
            height_px,
            logical_width,
            logical_height,
            rgba_premultiplied: pixmap.take(),
        })
    }
}

/// Best-effort localization of a LaTeX / Typst math error back to a byte range in `latex`.
/// Returns `None` rather than guessing if no high-confidence match exists.
pub fn localize_latex_error(
    latex: &str,
    error_msg: &str,
    typst_snippet: Option<&str>,
) -> Option<Range<usize>> {
    // 1. Check unbalanced `{` / `}` in LaTeX (skipping escaped `\{` and `\}`).
    if let Some(span) = find_unbalanced_braces(latex) {
        return Some(span);
    }

    // 2. Check unbalanced `\left` / `\right`.
    if let Some(span) = find_unbalanced_left_right(latex) {
        return Some(span);
    }

    // 3. Typst `unknown variable: <ident>` -> search `\ident` macro first, then word `ident`.
    if let Some(rest) = error_msg.strip_prefix("unknown variable: ") {
        let ident = rest
            .trim()
            .trim_matches(|c| c == '`' || c == '"' || c == '\'');
        if !ident.is_empty() {
            let macro_pat = format!("\\{ident}");
            if let Some(span) = find_latex_command(latex, &macro_pat) {
                return Some(span);
            }
            if let Some(span) = find_word_token(latex, ident) {
                return Some(span);
            }
        }
    }

    // 3b. MiTeX `unknown command: \foo` or `unknown environment: foo`.
    if let Some(idx) = error_msg.find("unknown command: ") {
        let cmd = error_msg[idx + "unknown command: ".len()..]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '`' || c == '"' || c == '\'' || c == ',' || c == ';');
        if !cmd.is_empty()
            && let Some(span) = find_latex_command(latex, cmd)
        {
            return Some(span);
        }
    }
    if let Some(idx) = error_msg.find("unknown environment: ") {
        let env = error_msg[idx + "unknown environment: ".len()..]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '`' || c == '"' || c == '\'' || c == ',' || c == ';');
        if !env.is_empty()
            && let Some(pos) = latex.find(env)
        {
            return Some(pos..(pos + env.len()));
        }
    }

    // 4. Typst invalid escape sequence (e.g. `\_` inside `\text{...}`) -> locate `\_` or quoted escape.
    if error_msg.contains("escape") {
        if let Some(snippet) = typst_snippet
            && let Some(pos) = latex.find(snippet)
        {
            return Some(pos..(pos + snippet.len()));
        }
        if let Some(pos) = latex.find("\\_") {
            return Some(pos..(pos + 2));
        }
    }

    // 5. Try matching the Typst error snippet directly if it appears verbatim in `latex`.
    if let Some(snippet) = typst_snippet {
        let cleaned = snippet.trim_matches('"').trim();
        if cleaned.len() >= 2 {
            // Try as LaTeX macro `\snippet` first (if identifier-like).
            if cleaned.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                let macro_pat = format!("\\{cleaned}");
                if let Some(span) = find_latex_command(latex, &macro_pat) {
                    return Some(span);
                }
            }
            if let Some(pos) = latex.find(cleaned) {
                return Some(pos..(pos + cleaned.len()));
            }
        } else if cleaned.len() == 1 {
            // Single-char snippet (e.g. `^` or `_`): only highlight if unique in `latex`.
            let matches: Vec<usize> = latex.match_indices(cleaned).map(|(i, _)| i).collect();
            if matches.len() == 1 {
                return Some(matches[0]..(matches[0] + 1));
            }
        }
    }

    None
}

fn find_unbalanced_braces(latex: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        match bytes[i] {
            b'{' => stack.push(i),
            b'}' if stack.pop().is_none() => return Some(i..(i + 1)),
            _ => {}
        }
        i += 1;
    }
    stack.last().map(|&open| open..(open + 1))
}

fn find_unbalanced_left_right(latex: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut stack: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            match &latex[start..i] {
                "\\left" => stack.push(start..i),
                "\\right" if stack.pop().is_none() => return Some(start..i),
                _ => {}
            }
        } else {
            i += 1;
        }
    }
    stack.last().cloned()
}

fn find_latex_command(latex: &str, cmd: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut search = 0;
    while let Some(rel) = latex[search..].find(cmd) {
        let pos = search + rel;
        let end = pos + cmd.len();
        let next_is_alpha = bytes.get(end).is_some_and(u8::is_ascii_alphabetic);
        if !next_is_alpha {
            return Some(pos..end);
        }
        search = end;
    }
    None
}

fn find_word_token(latex: &str, ident: &str) -> Option<Range<usize>> {
    let bytes = latex.as_bytes();
    let mut search = 0;
    while let Some(rel) = latex[search..].find(ident) {
        let pos = search + rel;
        let end = pos + ident.len();
        let prev_is_word = pos > 0 && bytes[pos - 1].is_ascii_alphanumeric();
        let next_is_word = bytes.get(end).is_some_and(u8::is_ascii_alphanumeric);
        if !prev_is_word && !next_is_word {
            return Some(pos..end);
        }
        search = end;
    }
    None
}

impl Default for MathEngine {
    fn default() -> Self {
        Self::new()
    }
}

struct EphemeralMathWorld {
    library: Arc<LazyHash<Library>>,
    book: Arc<LazyHash<FontBook>>,
    fonts: Arc<Vec<Font>>,
    source: Source,
}

impl World for EphemeralMathWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        Err(FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}
