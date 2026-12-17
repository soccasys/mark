use std::process::Command;

fn mark_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mark"))
}

#[test]
fn top_level_help_long_and_short_succeed() {
    for flag in ["--help", "-h"] {
        let output = mark_cmd().arg(flag).output().expect("run mark");
        assert!(
            output.status.success(),
            "expected exit 0 for `{flag}`, got {:?}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("USAGE:"), "missing USAGE in `{flag}` output");
        assert!(stdout.contains("--check"), "missing --check in `{flag}` output");
        assert!(
            stdout.contains("--export-pdf"),
            "missing --export-pdf in `{flag}` output"
        );
        assert!(
            stdout.contains("--export-docx"),
            "missing --export-docx in `{flag}` output"
        );
        assert!(
            stdout.contains("EXAMPLES:"),
            "missing EXAMPLES in `{flag}` output"
        );
        assert!(
            output.stderr.is_empty(),
            "expected empty stderr for `{flag}`"
        );
    }
}

#[test]
fn top_level_version_long_and_short_succeed() {
    for flag in ["--version", "-V"] {
        let output = mark_cmd().arg(flag).output().expect("run mark");
        assert!(output.status.success(), "expected exit 0 for `{flag}`");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            stdout.trim(),
            format!("mark {}", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn mode_specific_help_succeeds() {
    let cases: &[(&[&str], &str)] = &[
        (&["--check", "--help"], "mark --check [OPTIONS]"),
        (&["--lint", "-h"], "mark --lint"),
        (&["--export-pdf", "--help"], "mark --export-pdf [OPTIONS]"),
        (&["--export-pdf", "-h"], "--toc-pagebreak"),
        (&["--export-docx", "--help"], "mark --export-docx [OPTIONS]"),
        (&["--export-docx", "-h"], "--math-images"),
    ];

    for (args, expected) in cases {
        let output = mark_cmd().args(*args).output().expect("run mark");
        assert!(
            output.status.success(),
            "expected exit 0 for `{args:?}`, got {:?}",
            output.status
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains(expected),
            "expected `{expected}` in stdout for `{args:?}`, got:\n{stdout}"
        );
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn unknown_options_exit_with_code_2() {
    let cases: &[&[&str]] = &[
        &["--definitely-not-a-flag"],
        &["--check", "--unknown-flag", "file.md"],
        &["--export-pdf", "--unknown-flag", "file.md"],
        &["--export-docx", "--unknown-flag", "file.md"],
    ];

    for args in cases {
        let output = mark_cmd().args(*args).output().expect("run mark");
        assert_eq!(
            output.status.code(),
            Some(2),
            "expected exit 2 for `{args:?}`, got {:?}",
            output.status
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("Unknown option:"),
            "expected 'Unknown option:' in stderr for `{args:?}`, got:\n{stderr}"
        );
        assert!(
            stderr.contains("--help"),
            "expected '--help' hint in stderr for `{args:?}`, got:\n{stderr}"
        );
    }
}
