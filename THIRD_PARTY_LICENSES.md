# Third-Party Licenses

`mark` is original code under the [MIT License](LICENSE), but the distributed
binary embeds third-party fonts, license texts and data that carry their own
notices. This file indexes them; the verbatim texts live in [`LICENSES/`](LICENSES/).

## 1. Fonts bundled in this repository

Compiled into the binary with `include_bytes!` (`src/ui/fonts.rs`) and used for
the editor UI, math typesetting and PDF export. Unmodified upstream binaries.

| Font | Version | License | Upstream |
| :-- | :-- | :-- | :-- |
| JetBrains Mono (Regular, Italic, Bold) | 2.305 | SIL Open Font License 1.1 | [JetBrains/JetBrainsMono](https://github.com/JetBrains/JetBrainsMono) |
| Open Sans (Regular, Italic, SemiBold, SemiBoldItalic, Bold, BoldItalic) | 3.003 | SIL Open Font License 1.1 | [googlefonts/opensans](https://github.com/googlefonts/opensans) |

Full license text with the reproduced copyright notices:
[`assets/fonts/OFL.txt`](assets/fonts/OFL.txt).

"JetBrains Mono" is a trademark of JetBrains s.r.o.; "Open Sans" is a trademark
of Ascender Brands. Neither name is used here to endorse this project.

## 2. Fonts and data embedded via `typst-assets` (v0.15.1)

Markdown → PDF export and math rendering link the `typst-assets` crate with its
`fonts` feature enabled, so the following upstream assets are embedded in the
`mark` binary as well:

| Asset | License |
| :-- | :-- |
| Libertinus Serif (`LibertinusSerif-*.otf`) | SIL Open Font License 1.1 |
| New Computer Modern / New Computer Modern Math (`NewCM*.otf`) | GUST Font License 1.0 (LaTeX Project Public License 1.3c+) |
| DejaVu Sans Mono (`DejaVuSansMono*.ttf`) | Bitstream Vera license (DejaVu changes public domain; Arev glyphs © Tavmjong Bah) |
| Base-14 PDF fonts (`Foxit*.pfb`) | PDFium / Foxit BSD-style license |
| ICC colour profiles (`files/icc/*-v4.icc`) | CC0 1.0 Universal |
| HTML entity/tag data (`files/html/data.rs`) | W3C Document License |

Reproduced verbatim: [`LICENSES/typst-assets-NOTICE.txt`](LICENSES/typst-assets-NOTICE.txt).
The crate's own Apache-2.0 license: [`LICENSES/Apache-2.0-typst-assets.txt`](LICENSES/Apache-2.0-typst-assets.txt).

## 3. Rust dependencies

Every crate below is linked into the binary and distributed under its own
license, which ships with the crate sources on [crates.io](https://crates.io).
Notable asset bundling: `syntect` (with `default-fancy`) embeds Sublime Text
syntax definitions and themes from the Sublime Text packages and community
repositories, and `gpui` bundles platform rendering bindings.

`gpui`, `gpui_platform`, `ropey`, `pulldown-cmark`, `mitex`,
`merman`, `resvg`, `serde_json`, `typst`, `typst-layout`, `typst-pdf`,
`typst-render`, `typst-assets`, `syntect`, `image`, `zip`, `roxmltree`,
`smallvec`, `unicode-segmentation`, `open`, `rfd` — and for tests: `tempfile`, `mitex-spec-gen`.

To print a version-pinned inventory of every transitive crate with its SPDX
license — useful to ship alongside release binaries:

```bash
cargo install cargo-license
cargo license > THIRD-PARTY-CRATES.txt
```

## 4. Not used

Unlike comparable Markdown editors, `mark` bundles no Electron, Chromium,
WebView, MathJax or KaTeX assets, and requires no external TeX installation.
