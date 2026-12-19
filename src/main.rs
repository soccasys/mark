use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use gpui::WindowDecorations;
#[cfg(target_os = "macos")]
use gpui::point;
#[cfg(all(
    any(target_os = "linux", target_os = "freebsd"),
    not(target_env = "ohos")
))]
use gpui::{GraphicalEnvironment, WindowingModes};
use gpui::{
    App, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    prelude::*, px, size,
};
#[cfg(not(all(
    any(target_os = "linux", target_os = "freebsd"),
    not(target_env = "ohos")
)))]
use gpui_platform::application;
use mark::export::{
    DocxExportOptions, DocxMathMode, PdfExportOptions, export_docx_starter_template_file,
    export_markdown_to_docx_file, export_markdown_to_pdf_file,
};
use mark::lint::lint_markdown_files;
use mark::ui::workspace::Quit;
use mark::ui::{
    APP_ID, APP_NAME, MarkWorkspace, apply_macos_dock_icon, bind_keys, load_bundled_fonts,
    window_icon_rgba,
};

const WELCOME_MARKDOWN: &str = include_str!("../samples/welcome.md");

fn print_version() {
    println!("mark {}", env!("CARGO_PKG_VERSION"));
}

fn print_help() {
    println!(
        "\
Mark {} — {}

USAGE:
    mark [FILE]...
    mark --check [OPTIONS] <FILE>...
    mark --export-pdf [OPTIONS] <INPUT.md> [OUTPUT.pdf]
    mark --export-docx [OPTIONS] <INPUT.md> [OUTPUT.docx]
    mark --export-docx-template [OUTPUT.docx]

MODES:
    [FILE]...                   Launch the GUI editor (opens welcome showcase if omitted)
    --check, --lint             Validate LaTeX math, Mermaid diagrams, front-matter,
                                local links, anchors, and images
    --export-pdf                Export a Markdown file to a vector PDF via Typst
    --export-docx               Export a Markdown file to Microsoft Word (.docx)
    --export-docx-template      Write a starter .docx reference template for customization

GENERAL OPTIONS:
    -h, --help                  Print this help message (or mode-specific help when
                                combined with a mode flag)
    -V, --version               Print version information

CHECK OPTIONS (mark --check / --lint):
    --strict                    Treat warnings as errors (non-zero exit code)
    --json                      Output diagnostics as JSON

EXPORT OPTIONS (mark --export-pdf / --export-docx):
    --toc                       Include a Table of Contents
    --toc-depth <1-6>           Maximum heading depth in the Table of Contents (default: 3)
    --toc-pagebreak             Insert a page break after the Table of Contents (implies --toc)
    --template <FILE>           (--export-docx) Style output using a .docx/.dotx template
                                (alias: --reference-doc; overrides front-matter docx_template)
    --math-omml                 (--export-docx) Emit native Office Math equations (default)
    --math-images               (--export-docx) Render math as high-DPI PNG images

EXAMPLES:
    mark
    mark notes.md paper.md
    mark --check docs/guide.md
    mark --check --strict --json notes.md docs/guide.md
    mark --export-pdf paper.md
    mark --export-pdf --toc --toc-depth 2 --toc-pagebreak paper.md out/paper.pdf
    mark --export-docx --toc paper.md
    mark --export-docx --template corp.dotx paper.md out/paper.docx
    mark --export-docx --math-images paper.md out/paper.docx
    mark --export-docx-template corp-template.docx",
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_DESCRIPTION"),
    );
}

fn print_check_help() {
    println!(
        "\
Usage: mark --check [OPTIONS] <FILE>...
       mark --lint  [OPTIONS] <FILE>...

Validate LaTeX math, Mermaid diagrams, YAML front-matter, local links, anchors, and images.

Options:
    --strict        Treat warnings as errors (exit status 1)
    --json          Emit diagnostics as JSON
    -h, --help      Print this help message

Exit status:
    0               No errors (and no warnings with --strict)
    1               One or more validation failures found
    2               Invalid arguments or I/O error"
    );
}

fn print_export_pdf_help() {
    println!(
        "\
Usage: mark --export-pdf [OPTIONS] <INPUT.md> [OUTPUT.pdf]

Export a Markdown + LaTeX + Mermaid document to a vector PDF.
If OUTPUT.pdf is omitted, writes next to INPUT.md with a .pdf extension.

Options:
    --toc               Include a clickable Table of Contents
    --toc-depth <1-6>   Maximum heading depth in the Table of Contents (default: 3)
    --toc-pagebreak     Insert a page break after the Table of Contents (implies --toc)
    -h, --help          Print this help message"
    );
}

fn print_export_docx_help() {
    println!(
        "\
Usage: mark --export-docx [OPTIONS] <INPUT.md> [OUTPUT.docx]

Export a Markdown + LaTeX + Mermaid document to Microsoft Word (.docx).
If OUTPUT.docx is omitted, writes next to INPUT.md with a .docx extension.

Options:
    --template <FILE>       Style output with a .docx or .dotx corporate template
                            (overrides front-matter `docx_template:`)
    --reference-doc <FILE>  Alias for --template
    --toc                   Include a Table of Contents
    --toc-depth <1-6>       Maximum heading depth in the Table of Contents (default: 3)
    --toc-pagebreak         Insert a page break after the Table of Contents (implies --toc)
    --math-omml             Emit native editable Office Math (OMML) equations (default)
    --math-images           Render math as high-DPI PNG images instead of OMML
    -h, --help              Print this help message"
    );
}

fn print_export_docx_template_help() {
    println!(
        "\
Usage: mark --export-docx-template [OUTPUT.docx]

Write a starter Word (.docx) reference template containing samples of every semantic
style used by Mark. Open it in Microsoft Word or LibreOffice to customize fonts,
heading styles, margins, headers, and footers, then pass it to `--export-docx --template`.

If OUTPUT.docx is omitted, writes `mark-template.docx` in the current directory.

Options:
    -h, --help          Print this help message"
    );
}

fn parse_toc_depth(value: &str) -> Option<u8> {
    value.parse::<u8>().ok().map(|v| v.clamp(1, 6))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Headless CLI syntax & link check mode: `mark --check|--lint [--strict] [--json] <file.md>...`
    if matches!(
        args.get(1).map(|s| s.as_str()),
        Some("--check" | "--lint")
    ) {
        let mut strict = false;
        let mut json_output = false;
        let mut files: Vec<PathBuf> = Vec::new();
        let mut parse_opts = true;

        for arg in args.iter().skip(2) {
            if !parse_opts {
                files.push(PathBuf::from(arg));
                continue;
            }
            match arg.as_str() {
                "-h" | "--help" => {
                    print_check_help();
                    return;
                }
                "--" => parse_opts = false,
                "--strict" => strict = true,
                "--json" => json_output = true,
                other if other.starts_with('-') && other.len() > 1 => {
                    eprintln!("Unknown option: {other}");
                    eprintln!("Usage: mark --check [--strict] [--json] <file1.md> [file2.md ...]");
                    eprintln!("Run 'mark --check --help' for more information.");
                    std::process::exit(2);
                }
                path => files.push(PathBuf::from(path)),
            }
        }

        if files.is_empty() {
            eprintln!("Usage: mark --check [--strict] [--json] <file1.md> [file2.md ...]");
            eprintln!("Run 'mark --check --help' for more information.");
            std::process::exit(2);
        }

        match lint_markdown_files(&files) {
            Ok(report) => {
                if json_output {
                    print!("{}", report.format_json());
                } else {
                    print!("{}", report.format_human());
                }
                if report.has_failures(strict) {
                    std::process::exit(1);
                }
                return;
            }
            Err(e) => {
                eprintln!("Check failed: {e}");
                std::process::exit(2);
            }
        }
    }

    // Headless CLI mode: `mark --export-pdf [--toc] [--toc-depth N] [--toc-pagebreak] <input.md> [output.pdf]`
    if args.get(1).map(|s| s.as_str()) == Some("--export-pdf") {
        let mut include_toc = false;
        let mut toc_depth: u8 = 3;
        let mut toc_page_break = false;
        let mut positional = Vec::new();
        let mut parse_opts = true;

        let mut i = 2;
        while i < args.len() {
            if !parse_opts {
                positional.push(args[i].clone());
                i += 1;
                continue;
            }
            match args[i].as_str() {
                "-h" | "--help" => {
                    print_export_pdf_help();
                    return;
                }
                "--" => parse_opts = false,
                "--toc" => include_toc = true,
                "--toc-pagebreak" => {
                    include_toc = true;
                    toc_page_break = true;
                }
                "--toc-depth" => {
                    i += 1;
                    if let Some(val) = args.get(i).and_then(|s| parse_toc_depth(s)) {
                        toc_depth = val;
                    } else {
                        eprintln!("Expected integer 1..=6 after --toc-depth");
                        std::process::exit(2);
                    }
                }
                other if other.starts_with("--toc-depth=") => {
                    let raw = &other["--toc-depth=".len()..];
                    if let Some(val) = parse_toc_depth(raw) {
                        toc_depth = val;
                    } else {
                        eprintln!("Expected integer 1..=6 for --toc-depth");
                        std::process::exit(2);
                    }
                }
                other if other.starts_with('-') && other.len() > 1 => {
                    eprintln!("Unknown option: {other}");
                    eprintln!(
                        "Usage: mark --export-pdf [--toc] [--toc-depth N] [--toc-pagebreak] <input.md> [output.pdf]"
                    );
                    eprintln!("Run 'mark --export-pdf --help' for more information.");
                    std::process::exit(2);
                }
                other => positional.push(other.to_string()),
            }
            i += 1;
        }

        let Some(input_arg) = positional.first() else {
            eprintln!(
                "Usage: mark --export-pdf [--toc] [--toc-depth N] [--toc-pagebreak] <input.md> [output.pdf]"
            );
            eprintln!("Run 'mark --export-pdf --help' for more information.");
            std::process::exit(2);
        };
        let input_path = PathBuf::from(input_arg);
        let output_path = positional
            .get(1)
            .map(PathBuf::from)
            .unwrap_or_else(|| input_path.with_extension("pdf"));

        let markdown = match std::fs::read_to_string(&input_path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Failed to read {}: {e}", input_path.display());
                std::process::exit(1);
            }
        };

        let opts = PdfExportOptions {
            title: input_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string()),
            base_dir: input_path.parent().map(|p| p.to_path_buf()),
            include_toc,
            toc_depth,
            toc_page_break,
            ..Default::default()
        };

        match export_markdown_to_pdf_file(&markdown, &output_path, &opts) {
            Ok(bytes) => {
                println!(
                    "Exported {} ({:.1} KB)",
                    output_path.display(),
                    bytes as f64 / 1024.0
                );
                return;
            }
            Err(e) => {
                eprintln!("PDF export failed: {e}");
                std::process::exit(1);
            }
        }
    }

    // Headless CLI mode: `mark --export-docx-template [output.docx]`
    if args.get(1).map(|s| s.as_str()) == Some("--export-docx-template") {
        let mut positional = Vec::new();
        let mut parse_opts = true;
        for arg in args.iter().skip(2) {
            if !parse_opts {
                positional.push(arg.clone());
                continue;
            }
            match arg.as_str() {
                "-h" | "--help" => {
                    print_export_docx_template_help();
                    return;
                }
                "--" => parse_opts = false,
                other if other.starts_with('-') && other.len() > 1 => {
                    eprintln!("Unknown option: {other}");
                    eprintln!("Usage: mark --export-docx-template [output.docx]");
                    eprintln!("Run 'mark --export-docx-template --help' for more information.");
                    std::process::exit(2);
                }
                other => positional.push(other.to_string()),
            }
        }
        let output_path = positional
            .first()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("mark-template.docx"));
        match export_docx_starter_template_file(&output_path) {
            Ok(bytes) => {
                println!(
                    "Exported starter DOCX template {} ({:.1} KB)",
                    output_path.display(),
                    bytes as f64 / 1024.0
                );
                return;
            }
            Err(e) => {
                eprintln!("Starter DOCX template export failed: {e}");
                std::process::exit(1);
            }
        }
    }

    // Headless CLI mode: `mark --export-docx [--template <file>] [--toc] [--toc-depth N] [--toc-pagebreak] [--math-images] <input.md> [output.docx]`
    if args.get(1).map(|s| s.as_str()) == Some("--export-docx") {
        let mut include_toc = false;
        let mut toc_depth: u8 = 3;
        let mut toc_page_break = false;
        let mut math_mode = DocxMathMode::Omml;
        let mut template_path: Option<PathBuf> = None;
        let mut positional = Vec::new();
        let mut parse_opts = true;

        let mut i = 2;
        while i < args.len() {
            if !parse_opts {
                positional.push(args[i].clone());
                i += 1;
                continue;
            }
            match args[i].as_str() {
                "-h" | "--help" => {
                    print_export_docx_help();
                    return;
                }
                "--" => parse_opts = false,
                "--template" | "--reference-doc" => {
                    let flag = args[i].as_str();
                    i += 1;
                    if let Some(val) = args.get(i) {
                        template_path = Some(PathBuf::from(val));
                    } else {
                        eprintln!("Expected a .docx or .dotx file path after {flag}");
                        std::process::exit(2);
                    }
                }
                other if other.starts_with("--template=") => {
                    let raw = &other["--template=".len()..];
                    if raw.is_empty() {
                        eprintln!("Expected a .docx or .dotx file path for --template");
                        std::process::exit(2);
                    }
                    template_path = Some(PathBuf::from(raw));
                }
                other if other.starts_with("--reference-doc=") => {
                    let raw = &other["--reference-doc=".len()..];
                    if raw.is_empty() {
                        eprintln!("Expected a .docx or .dotx file path for --reference-doc");
                        std::process::exit(2);
                    }
                    template_path = Some(PathBuf::from(raw));
                }
                "--toc" => include_toc = true,
                "--toc-pagebreak" => {
                    include_toc = true;
                    toc_page_break = true;
                }
                "--toc-depth" => {
                    i += 1;
                    if let Some(val) = args.get(i).and_then(|s| parse_toc_depth(s)) {
                        toc_depth = val;
                    } else {
                        eprintln!("Expected integer 1..=6 after --toc-depth");
                        std::process::exit(2);
                    }
                }
                other if other.starts_with("--toc-depth=") => {
                    let raw = &other["--toc-depth=".len()..];
                    if let Some(val) = parse_toc_depth(raw) {
                        toc_depth = val;
                    } else {
                        eprintln!("Expected integer 1..=6 for --toc-depth");
                        std::process::exit(2);
                    }
                }
                "--math-images" => math_mode = DocxMathMode::Image,
                "--math-omml" => math_mode = DocxMathMode::Omml,
                other if other.starts_with('-') && other.len() > 1 => {
                    eprintln!("Unknown option: {other}");
                    eprintln!(
                        "Usage: mark --export-docx [--template FILE] [--toc] [--toc-depth N] [--toc-pagebreak] [--math-images] <input.md> [output.docx]"
                    );
                    eprintln!("Run 'mark --export-docx --help' for more information.");
                    std::process::exit(2);
                }
                other => positional.push(other.to_string()),
            }
            i += 1;
        }

        let Some(input_arg) = positional.first() else {
            eprintln!(
                "Usage: mark --export-docx [--template FILE] [--toc] [--toc-depth N] [--toc-pagebreak] [--math-images] <input.md> [output.docx]"
            );
            eprintln!("Run 'mark --export-docx --help' for more information.");
            std::process::exit(2);
        };
        let input_path = PathBuf::from(input_arg);
        let output_path = positional
            .get(1)
            .map(PathBuf::from)
            .unwrap_or_else(|| input_path.with_extension("docx"));

        let markdown = match std::fs::read_to_string(&input_path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Failed to read {}: {e}", input_path.display());
                std::process::exit(1);
            }
        };

        let opts = DocxExportOptions {
            title: input_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string()),
            base_dir: input_path.parent().map(|p| p.to_path_buf()),
            include_toc,
            toc_depth,
            toc_page_break,
            math_mode,
            template_path,
            ..Default::default()
        };

        match export_markdown_to_docx_file(&markdown, &output_path, &opts) {
            Ok(bytes) => {
                println!(
                    "Exported {} ({:.1} KB)",
                    output_path.display(),
                    bytes as f64 / 1024.0
                );
                return;
            }
            Err(e) => {
                eprintln!("DOCX export failed: {e}");
                std::process::exit(1);
            }
        }
    }

    let mut cli_paths: Vec<PathBuf> = Vec::new();
    let mut parse_opts = true;
    for arg in args.iter().skip(1) {
        if !parse_opts {
            cli_paths.push(PathBuf::from(arg));
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return;
            }
            "-V" | "--version" => {
                print_version();
                return;
            }
            "--" => parse_opts = false,
            other if other.starts_with('-') && other.len() > 1 => {
                eprintln!("Unknown option: {other}");
                eprintln!("Run 'mark --help' for usage.");
                std::process::exit(2);
            }
            path => cli_paths.push(PathBuf::from(path)),
        }
    }
    let initial_docs: Vec<(String, Option<PathBuf>)> = if cli_paths.is_empty() {
        vec![(WELCOME_MARKDOWN.to_string(), None)]
    } else {
        cli_paths
            .into_iter()
            .map(|path| {
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                (content, Some(path))
            })
            .collect()
    };

    #[cfg(all(
        any(target_os = "linux", target_os = "freebsd"),
        not(target_env = "ohos")
    ))]
    let app = {
        let env = GraphicalEnvironment::detect();
        let has_wayland = env.wayland_display.as_ref().is_some_and(|v| !v.is_empty());
        let has_x11 = env.x11_display.as_ref().is_some_and(|v| !v.is_empty());
        if !has_wayland && !has_x11 {
            eprintln!(
                "mark: no graphical display server found (neither WAYLAND_DISPLAY nor DISPLAY is set)."
            );
            std::process::exit(1);
        }
        gpui_platform::linux(WindowingModes::WAYLAND | WindowingModes::X11)
    };
    #[cfg(not(all(
        any(target_os = "linux", target_os = "freebsd"),
        not(target_env = "ohos")
    )))]
    let app = application();

    let open_failed = Arc::new(AtomicBool::new(false));
    let open_failed_cb = Arc::clone(&open_failed);

    app.run(move |cx: &mut App| {
        cx.set_app_identity(APP_ID, APP_NAME);
        apply_macos_dock_icon();
        load_bundled_fonts(cx);
        bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1160.0), px(780.0)), cx);
        let docs = initial_docs.clone();

        #[cfg(target_os = "macos")]
        let (window_decorations, window_background, traffic_light_position) = (
            None,
            WindowBackgroundAppearance::Opaque,
            Some(point(px(12.0), px(10.0))),
        );
        #[cfg(target_os = "windows")]
        let (window_decorations, window_background, traffic_light_position) =
            (None, WindowBackgroundAppearance::Opaque, None);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let (window_decorations, window_background, traffic_light_position) = (
            Some(WindowDecorations::Client),
            WindowBackgroundAppearance::Transparent,
            None,
        );

        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Mark".into()),
                    appears_transparent: true,
                    traffic_light_position,
                }),
                app_id: Some(APP_ID.to_string()),
                icon: window_icon_rgba(),
                window_decorations,
                window_background,
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| MarkWorkspace::from_documents(docs.clone(), window, cx)),
        );

        cx.spawn(async move |cx| match opening.await {
            Ok(window) => {
                cx.update(|cx| {
                    if let Err(err) = window.update(cx, |view, window, cx| {
                        window.focus(&view.focus_handle, cx);
                        cx.activate(true);
                    }) {
                        eprintln!("mark: failed to focus window: {err:#}");
                    }
                });
            }
            Err(err) => {
                eprintln!("mark: failed to open window: {err:#}");
                open_failed_cb.store(true, Ordering::Relaxed);
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });

    if open_failed.load(Ordering::Relaxed) {
        std::process::exit(1);
    }
}
