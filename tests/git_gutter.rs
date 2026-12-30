use std::fs;
use std::path::Path;
use std::process::Command;

use mark::editor::{DocumentBuffer, DocumentTab};
use mark::git::{GitChangeKind, diff_lines, load_git_head_text};
use mark::markdown::parse_markdown;
use mark::ui::editor_element::classify_block_git_gutter;
use tempfile::TempDir;

fn run_git(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Mark Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Mark Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn init_temp_git_repo() -> Option<TempDir> {
    let dir = TempDir::new().ok()?;
    if !run_git(dir.path(), &["init"]) {
        return None;
    }
    Some(dir)
}

#[test]
fn untracked_and_non_repo_files_return_no_git_head() {
    let outside = TempDir::new().expect("tempdir");
    let plain_file = outside.path().join("notes.md");
    fs::write(&plain_file, "# Notes\n").expect("write");
    assert_eq!(load_git_head_text(&plain_file), None);

    let Some(repo) = init_temp_git_repo() else {
        return;
    };
    // Untracked file in a fresh repo with no commits yet
    let new_file = repo.path().join("draft.md");
    fs::write(&new_file, "# Draft\n").expect("write");
    assert_eq!(load_git_head_text(&new_file), None);

    // Commit one file, then verify a second untracked file still returns None
    let committed = repo.path().join("committed.md");
    fs::write(&committed, "# Committed\n").expect("write");
    assert!(run_git(repo.path(), &["add", "committed.md"]));
    assert!(run_git(repo.path(), &["commit", "-m", "initial"]));

    let untracked = repo.path().join("brand_new.md");
    fs::write(&untracked, "# Brand New\n").expect("write");
    assert_eq!(load_git_head_text(&untracked), None);
}

#[test]
fn tracked_nested_and_spaced_files_load_head_and_refresh_after_commit() {
    let Some(repo) = init_temp_git_repo() else {
        return;
    };

    let nested_dir = repo.path().join("docs").join("specs");
    fs::create_dir_all(&nested_dir).expect("mkdir");
    let doc_path = nested_dir.join("my spec.md");
    let v1 = "# Spec\r\n\r\nOriginal paragraph.\r\n\r\nKeep me.\r\n";
    fs::write(&doc_path, v1).expect("write v1");

    assert!(run_git(repo.path(), &["add", "."]));
    assert!(run_git(repo.path(), &["commit", "-m", "v1"]));

    // HEAD text should be normalized to LF regardless of committed CRLF.
    let head_v1 = load_git_head_text(&doc_path).expect("committed file should load HEAD");
    assert_eq!(head_v1, "# Spec\n\nOriginal paragraph.\n\nKeep me.\n");

    // Identical normalized live buffer has zero hunks.
    assert!(diff_lines(&head_v1, &head_v1).is_empty());

    // Live unsaved edit shows Modified + Added hunks.
    let edited = "# Spec\n\nUpdated paragraph.\n\nKeep me.\n\nAdded section.\n";
    let hunks = diff_lines(&head_v1, edited);
    assert_eq!(hunks.len(), 2);
    assert_eq!(hunks[0].kind, GitChangeKind::Modified);
    assert_eq!(hunks[0].old_lines, vec!["Original paragraph."]);
    assert_eq!(hunks[1].kind, GitChangeKind::Added);
    assert!(hunks[1].old_lines.is_empty());

    // Committing the edit updates HEAD so the live buffer becomes clean again.
    fs::write(&doc_path, edited).expect("write v2");
    assert!(run_git(repo.path(), &["add", "."]));
    assert!(run_git(repo.path(), &["commit", "-m", "v2"]));

    let head_v2 = load_git_head_text(&doc_path).expect("v2 HEAD");
    assert!(diff_lines(&head_v2, edited).is_empty());
}

#[test]
fn block_gutter_classification_maps_added_modified_and_deletions_cleanly() {
    let head = "# Title\n\nFirst paragraph.\n\nRemoved paragraph.\n\nLast line 1\nLast line 2\nLast line 3\n";
    let current = "# Title\n\nFirst paragraph edited.\n\nLast line 1\nLast line 3\n\nBrand new paragraph.\n";

    let buf = DocumentBuffer::from_str(current);
    let parsed = parse_markdown(&buf);
    let hunks = diff_lines(head, current);

    // Verify we have:
    // - Modified hunk for "First paragraph edited."
    // - Deleted hunk for "Removed paragraph." (plus blank line)
    // - Interior deletion inside "Last line 1\nLast line 3" ("Last line 2" removed)
    // - Added hunk for "\nBrand new paragraph."
    assert!(
        hunks.iter().any(|h| h.kind == GitChangeKind::Modified),
        "expected Modified hunk: {hunks:?}"
    );
    assert!(
        hunks.iter().any(|h| h.kind == GitChangeKind::Added),
        "expected Added hunk: {hunks:?}"
    );

    // Heading block (line 0) is untouched
    let g_title = classify_block_git_gutter(&parsed.blocks, 0, &hunks);
    assert_eq!(g_title.bar_kind, None);
    assert!(g_title.top_delete_hunks.is_empty());

    // Find the edited first paragraph block
    let edited_idx = parsed
        .blocks
        .iter()
        .position(|b| buf.slice(b.byte_range.clone()).contains("First paragraph edited"))
        .expect("edited paragraph block");
    let g_edited = classify_block_git_gutter(&parsed.blocks, edited_idx, &hunks);
    assert_eq!(g_edited.bar_kind, Some(GitChangeKind::Modified));
    assert!(!g_edited.bar_preview_hunks.is_empty());

    // Reflowed multi-line paragraph with interior line deleted -> Modified with preview
    let last_idx = parsed
        .blocks
        .iter()
        .position(|b| buf.slice(b.byte_range.clone()).contains("Last line 1"))
        .expect("last paragraph block");
    let g_last = classify_block_git_gutter(&parsed.blocks, last_idx, &hunks);
    assert_eq!(g_last.bar_kind, Some(GitChangeKind::Modified));
    assert!(
        !g_last.bar_preview_hunks.is_empty(),
        "interior deletion should provide hover preview of deleted line"
    );

    // Added paragraph -> Added bar with no previous content; its preceding blank line gets no bar
    let added_idx = parsed
        .blocks
        .iter()
        .position(|b| buf.slice(b.byte_range.clone()).contains("Brand new paragraph"))
        .expect("added paragraph block");
    let g_added = classify_block_git_gutter(&parsed.blocks, added_idx, &hunks);
    assert_eq!(g_added.bar_kind, Some(GitChangeKind::Added));
    assert!(g_added.bar_preview_hunks.is_empty());

    let g_blank_before_added = classify_block_git_gutter(&parsed.blocks, added_idx - 1, &hunks);
    assert_eq!(
        g_blank_before_added.bar_kind, None,
        "leading blank line of an added paragraph should not get a dangling bar"
    );
}

#[test]
fn deletion_between_blocks_and_at_eof_attach_once() {
    // Pure deletion between two unchanged blocks
    let head = "# Top\n\nMiddle gone\n\nBottom\n";
    let cur = "# Top\n\nBottom\n";
    let buf = DocumentBuffer::from_str(cur);
    let parsed = parse_markdown(&buf);
    let hunks = diff_lines(head, cur);
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].kind, GitChangeKind::Deleted);

    let total_del_markers: usize = (0..parsed.blocks.len())
        .map(|i| {
            let g = classify_block_git_gutter(&parsed.blocks, i, &hunks);
            g.top_delete_hunks.len() + g.bottom_delete_hunks.len()
        })
        .sum();
    assert_eq!(total_del_markers, 1, "deletion tick should appear exactly once");

    // Pure deletion at EOF with no trailing newline
    let head_eof = "Line A\nLine B";
    let cur_eof = "Line A";
    let buf_eof = DocumentBuffer::from_str(cur_eof);
    let parsed_eof = parse_markdown(&buf_eof);
    let hunks_eof = diff_lines(head_eof, cur_eof);
    assert_eq!(hunks_eof.len(), 1);
    assert_eq!(hunks_eof[0].kind, GitChangeKind::Deleted);

    let last = parsed_eof.blocks.len() - 1;
    let g_eof = classify_block_git_gutter(&parsed_eof.blocks, last, &hunks_eof);
    assert_eq!(g_eof.bottom_delete_hunks.as_slice(), &[0]);
}

#[test]
fn tab_git_hunk_navigation_steps_and_wraps() {
    let head = "a\nb\nc\nd\ne\nf\n";
    let cur = "a\nB\nc\nd\nE\nf\n";
    let mut tab = DocumentTab::new(1, cur, None);
    tab.git_hunks = diff_lines(head, cur);
    assert_eq!(tab.git_hunks.len(), 2);

    assert_eq!(tab.next_git_hunk_from(0, true).map(|(i, _)| i), Some(0));
    assert_eq!(tab.next_git_hunk_from(1, true).map(|(i, _)| i), Some(1));
    assert_eq!(tab.next_git_hunk_from(4, true).map(|(i, _)| i), Some(0));

    assert_eq!(tab.next_git_hunk_from(5, false).map(|(i, _)| i), Some(1));
    assert_eq!(tab.next_git_hunk_from(4, false).map(|(i, _)| i), Some(0));
    assert_eq!(tab.next_git_hunk_from(1, false).map(|(i, _)| i), Some(1));
}
