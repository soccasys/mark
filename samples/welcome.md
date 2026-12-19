---
title: Mark — Clean Markdown & LaTeX Writing
subtitle: GPU-Accelerated WYSIWYG Editor & Pure-Rust PDF/DOCX Exporter
author: Socca Systems
version: v0.6.0
footer: Created with Mark
paper: a4
margin: 2.2cm
font_size: 10.5pt
# number_sections: true
# toc: true
# title_page: true
---

# Mark — Clean Markdown & LaTeX Writing

Welcome to **Mark**, a minimalist, GPU-accelerated WYSIWYG Markdown editor built in Rust with *GPUI*, `pulldown-cmark`, and pure-Rust LaTeX typesetting via **MiTeX + Typst**.

Move your cursor into the metadata card above, or any formatted span, equation, diagram, or table cell below to edit live—then move away to see it render cleanly.

---

## Rich Typography & Inline Formatting

Mark bundles **Open Sans** for distraction-free prose and `JetBrains Mono` for code. You can mix **bold**, *italic*, ***bold italic***, ~~strikethrough~~, `inline code`, [clickable links](https://gpui.rs), and footnotes[^1] effortlessly.

> "Simplicity is prerequisite for reliability." — Edsger W. Dijkstra
>
> Nested quotes and clean typographic spacing keep long documents pleasant to read and write.

## Lists & Interactive Task Lists

- Bullet lists with clean hanging indents
  - Nested sub-items (`Tab` / `Shift+Tab`)
- Smart `Enter` continues list items and exits cleanly on an empty item

1. First ordered item
2. Second ordered item (auto-numbered when pressing `Enter`)

- [x] Full CommonMark + GFM parsing with exact byte spans
- [x] Transaction-based Undo (`Ctrl+Z`) & Redo (`Ctrl+Shift+Z`) with coalescing
- [x] Pure-Rust LaTeX math rendering (`mitex` + `typst`)
- [ ] Click this checkbox to toggle it (and press `Ctrl+Z` to undo!)

## Mathematics & LaTeX Support

Inline math flows naturally inside prose, such as Euler's identity $e^{i\pi} + 1 = 0$ or the quadratic roots $x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}$.

Click any display equation below to open the live side-by-side LaTeX source editor:

$$
\int_{-\infty}^{\infty} e^{-x^2} \, dx = \sqrt{\pi}
$$

$$
\mathbf{A} = \begin{pmatrix} \cos\theta & -\sin\theta \\ \sin\theta & \cos\theta \end{pmatrix}, \qquad \det(\mathbf{A}) = 1
$$

$$
f(x) = \begin{cases} x^2 & \text{if } x \ge 0 \\ -x & \text{if } x < 0 \end{cases}
$$

## Mermaid Diagrams

Click any diagram below to edit its Mermaid source with a live preview (and export it as crisp vector SVG inside PDF):

```mermaid
flowchart LR
    A[Markdown Rope] --> B[pulldown-cmark]
    B --> C{Block Type}
    C -->|Prose| D[GPUI Shaped Text]
    C -->|LaTeX| E[MiTeX + Typst]
    C -->|Mermaid| F[Pure-Rust SVG]
```

## Syntax-Highlighted Code Blocks

```rust
pub fn fibonacci(n: u64) -> u64 {
    match n {
        0 | 1 => n,
        _ => fibonacci(n - 1) + fibonacci(n - 2),
    }
}
```

## GitHub-Flavored Tables

| Shortcut | Action | Notes |
| :--- | :---: | ---: |
| `Ctrl+B` / `Ctrl+I` | Bold / Italic | Smart toggle |
| `Ctrl+M` / `Ctrl+Shift+M` | Inline / Display Math | MiTeX + Typst |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / Redo | Coalesced history |
| `Ctrl+Shift+D` | Light / Dark Theme | MarkText palette |

[^1]: Every edit—including checkbox toggles, formatting shortcuts, and math edits—is recorded as an atomic, lossless transaction.
