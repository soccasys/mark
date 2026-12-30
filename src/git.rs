use std::ops::Range;
use std::path::Path;
use std::process::Command;

use crate::editor::buffer::normalize_line_endings;

/// Safety cap on Myers edit distance so pathological multi-megabyte replacements
/// degrade cleanly into a single `Modified` hunk without consuming excessive memory.
const MAX_MYERS_D: usize = 2048;

/// Classification of an uncommitted Git diff hunk against `HEAD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitChangeKind {
    Added,
    Modified,
    Deleted,
}

/// One contiguous diff hunk comparing committed `HEAD` against the live buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitDiffHunk {
    pub kind: GitChangeKind,
    /// 0-based inclusive-exclusive line range in the live document buffer.
    /// For `Deleted`, this range is empty (`anchor..anchor`), where `anchor` is
    /// the 0-based line index immediately following the deletion (and may equal
    /// the document's line count when lines were removed at EOF).
    pub new_lines: Range<usize>,
    /// Previous committed lines from `HEAD` (empty for `Added`).
    pub old_lines: Vec<String>,
}

impl GitDiffHunk {
    /// Returns the 0-based line index to jump to when navigating to this hunk.
    pub fn anchor_line(&self) -> usize {
        self.new_lines.start
    }

    /// Returns `true` if `line_0based` falls inside this hunk's live line span.
    pub fn contains_line(&self, line_0based: usize) -> bool {
        if self.new_lines.is_empty() {
            self.new_lines.start == line_0based
        } else {
            line_0based >= self.new_lines.start && line_0based < self.new_lines.end
        }
    }
}

/// Fetches the committed `HEAD` text of `file_path` via `git show HEAD:./<filename>`,
/// normalized to `\n` line endings.
///
/// Returns `None` if `git` is unavailable, `file_path` is outside a Git repository,
/// the repository has no commits yet, the file is untracked/new, or the blob is not UTF-8.
pub fn load_git_head_text(file_path: &Path) -> Option<String> {
    let file_name = file_path.file_name()?.to_str()?;
    let parent = match file_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if !parent.is_dir() {
        return None;
    }

    let spec = format!("HEAD:./{file_name}");
    let mut cmd = Command::new("git");
    cmd.current_dir(parent)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["show", &spec]);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8(output.stdout).ok()?;
    Some(normalize_line_endings(&raw))
}

fn split_diff_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.lines().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffOp {
    Equal,
    Delete(usize),
    Insert(usize),
}

/// Computes line-level diff hunks comparing committed `head_text` against `current_text`.
///
/// Both inputs are expected to use normalized `\n` line endings (CRLF is tolerated by
/// `str::lines()`). Returns an empty vector when the contents match.
pub fn diff_lines(head_text: &str, current_text: &str) -> Vec<GitDiffHunk> {
    if head_text == current_text {
        return Vec::new();
    }

    let old = split_diff_lines(head_text);
    let new = split_diff_lines(current_text);

    // Trim identical prefix & suffix so typical edits run in O(N) + tiny active window.
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }

    let mut suffix = 0;
    while suffix < (old.len() - prefix)
        && suffix < (new.len() - prefix)
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let a = &old[prefix..old.len() - suffix];
    let b = &new[prefix..new.len() - suffix];

    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    if a.is_empty() {
        return vec![GitDiffHunk {
            kind: GitChangeKind::Added,
            new_lines: prefix..(prefix + b.len()),
            old_lines: Vec::new(),
        }];
    }
    if b.is_empty() {
        return vec![GitDiffHunk {
            kind: GitChangeKind::Deleted,
            new_lines: prefix..prefix,
            old_lines: a.iter().map(|s| (*s).to_string()).collect(),
        }];
    }

    let Some(ops) = myers_diff_ops(a, b, prefix) else {
        // Fallback if edit distance exceeds MAX_MYERS_D: mark trimmed span as Modified.
        return vec![GitDiffHunk {
            kind: GitChangeKind::Modified,
            new_lines: prefix..(prefix + b.len()),
            old_lines: a.iter().map(|s| (*s).to_string()).collect(),
        }];
    };

    coalesce_ops_into_hunks(&ops, &old, prefix)
}

fn myers_diff_ops(a: &[&str], b: &[&str], prefix: usize) -> Option<Vec<DiffOp>> {
    let n = a.len();
    let m = b.len();
    let max_d = (n + m).min(MAX_MYERS_D);
    let offset = max_d as isize;
    let mut v = vec![0usize; 2 * max_d + 1];
    let mut trace: Vec<Vec<u32>> = Vec::new();

    let mut found_d = None;
    'outer: for d in 0..=max_d {
        let d_isize = d as isize;
        let mut k = -d_isize;
        while k <= d_isize {
            let mut x = if d == 0 {
                0
            } else if k == -d_isize
                || (k != d_isize
                    && v[(k - 1 + offset) as usize] < v[(k + 1 + offset) as usize])
            {
                v[(k + 1 + offset) as usize]
            } else {
                v[(k - 1 + offset) as usize] + 1
            };

            let mut y = (x as isize - k) as usize;
            while x < n && y < m && a[x] == b[y] {
                x += 1;
                y += 1;
            }
            v[(k + offset) as usize] = x;

            if x >= n && y >= m {
                found_d = Some(d);
                break 'outer;
            }
            k += 2;
        }

        // Compact snapshot of active diagonals for step `d` (d + 1 entries).
        let mut snap = Vec::with_capacity(d + 1);
        let mut sk = -d_isize;
        while sk <= d_isize {
            snap.push(v[(sk + offset) as usize] as u32);
            sk += 2;
        }
        trace.push(snap);
    }

    let final_d = found_d?;

    let mut ops = Vec::with_capacity(n + m);
    let mut x = n;
    let mut y = m;

    for d in (1..=final_d).rev() {
        let prev_v = &trace[d - 1];
        let d_isize = d as isize;
        let prev_d = (d - 1) as isize;
        let k = x as isize - y as isize;

        let prev_k = if k == -d_isize
            || (k != d_isize
                && prev_v[((k - 1 + prev_d) / 2) as usize]
                    < prev_v[((k + 1 + prev_d) / 2) as usize])
        {
            k + 1
        } else {
            k - 1
        };

        let prev_x = prev_v[((prev_k + prev_d) / 2) as usize] as usize;
        let prev_y = (prev_x as isize - prev_k) as usize;

        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            ops.push(DiffOp::Equal);
        }

        if x > prev_x {
            x -= 1;
            ops.push(DiffOp::Delete(prefix + x));
        } else if y > prev_y {
            y -= 1;
            ops.push(DiffOp::Insert(prefix + y));
        }
    }

    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        ops.push(DiffOp::Equal);
    }

    ops.reverse();
    Some(ops)
}

fn coalesce_ops_into_hunks(ops: &[DiffOp], old_all: &[&str], prefix: usize) -> Vec<GitDiffHunk> {
    let mut hunks = Vec::new();
    let mut cur_new = prefix;
    let mut i = 0;

    while i < ops.len() {
        match ops[i] {
            DiffOp::Equal => {
                cur_new += 1;
                i += 1;
            }
            DiffOp::Delete(_) | DiffOp::Insert(_) => {
                let new_start = cur_new;
                let mut old_lines = Vec::new();
                let mut insert_count = 0usize;

                while i < ops.len() {
                    match ops[i] {
                        DiffOp::Delete(old_idx) => {
                            old_lines.push(old_all[old_idx].to_string());
                            i += 1;
                        }
                        DiffOp::Insert(_) => {
                            insert_count += 1;
                            cur_new += 1;
                            i += 1;
                        }
                        DiffOp::Equal => break,
                    }
                }

                let kind = match (old_lines.is_empty(), insert_count == 0) {
                    (true, false) => GitChangeKind::Added,
                    (false, true) => GitChangeKind::Deleted,
                    (false, false) => GitChangeKind::Modified,
                    (true, true) => continue,
                };

                hunks.push(GitDiffHunk {
                    kind,
                    new_lines: new_start..(new_start + insert_count),
                    old_lines,
                });
            }
        }
    }

    hunks
}

/// Finds the next (or previous) uncommitted diff hunk relative to `cur_line_0based`,
/// wrapping cleanly around document boundaries.
///
/// Returns `(hunk_index, &GitDiffHunk)` when at least one hunk exists.
pub fn next_hunk_from(
    hunks: &[GitDiffHunk],
    cur_line_0based: usize,
    forward: bool,
) -> Option<(usize, &GitDiffHunk)> {
    if hunks.is_empty() {
        return None;
    }
    if forward {
        hunks
            .iter()
            .enumerate()
            .find(|(_, h)| h.new_lines.start > cur_line_0based)
            .or_else(|| hunks.first().map(|h| (0, h)))
    } else {
        hunks
            .iter()
            .enumerate()
            .rev()
            .find(|(_, h)| !h.contains_line(cur_line_0based) && h.new_lines.start < cur_line_0based)
            .or_else(|| hunks.last().map(|h| (hunks.len() - 1, h)))
    }
}

/// Formats previous committed lines for a compact, bounded hover preview.
///
/// Returns `(header_label, body_lines, truncated_count)`.
pub fn format_previous_preview(
    kind: GitChangeKind,
    old_lines: &[String],
    max_lines: usize,
) -> (String, Vec<String>, usize) {
    let total = old_lines.len();
    let prefix = match kind {
        GitChangeKind::Deleted => "Removed (HEAD)",
        GitChangeKind::Modified => "Previous (HEAD)",
        GitChangeKind::Added => "Added",
    };
    let header = if total == 1 {
        format!("{prefix} · 1 line")
    } else {
        format!("{prefix} · {total} lines")
    };

    let all_blank = !old_lines.is_empty() && old_lines.iter().all(|l| l.trim().is_empty());
    if all_blank {
        let placeholder = if total == 1 {
            "(blank line)".to_string()
        } else {
            format!("({total} blank lines)")
        };
        return (header, vec![placeholder], 0);
    }

    let shown = old_lines
        .iter()
        .take(max_lines)
        .cloned()
        .collect::<Vec<_>>();
    let truncated = total.saturating_sub(max_lines);
    (header, shown, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_documents_produce_no_hunks() {
        let text = "# Title\n\nHello world.\n";
        assert!(diff_lines(text, text).is_empty());
    }

    #[test]
    fn crlf_vs_lf_identical_content_produces_no_hunks() {
        let head = "# Title\n\nHello world.\n";
        let current = "# Title\r\n\r\nHello world.\r\n";
        assert!(diff_lines(head, current).is_empty());
    }

    #[test]
    fn pure_addition_in_middle() {
        let head = "line 1\nline 2\n";
        let cur = "line 1\nadded A\nadded B\nline 2\n";
        assert_eq!(
            diff_lines(head, cur),
            vec![GitDiffHunk {
                kind: GitChangeKind::Added,
                new_lines: 1..3,
                old_lines: vec![],
            }]
        );
    }

    #[test]
    fn pure_deletion_in_middle() {
        let head = "line 1\nold A\nold B\nline 2\n";
        let cur = "line 1\nline 2\n";
        assert_eq!(
            diff_lines(head, cur),
            vec![GitDiffHunk {
                kind: GitChangeKind::Deleted,
                new_lines: 1..1,
                old_lines: vec!["old A".into(), "old B".into()],
            }]
        );
    }

    #[test]
    fn pure_deletion_at_eof() {
        let head = "line 1\nline 2\n";
        let cur = "line 1\n";
        assert_eq!(
            diff_lines(head, cur),
            vec![GitDiffHunk {
                kind: GitChangeKind::Deleted,
                new_lines: 1..1,
                old_lines: vec!["line 2".into()],
            }]
        );
    }

    #[test]
    fn modification_captures_old_lines_and_new_span() {
        let head = "# Heading\n\nOld paragraph.\n\nFooter.\n";
        let cur = "# Heading\n\nNew paragraph line 1.\nNew paragraph line 2.\n\nFooter.\n";
        assert_eq!(
            diff_lines(head, cur),
            vec![GitDiffHunk {
                kind: GitChangeKind::Modified,
                new_lines: 2..4,
                old_lines: vec!["Old paragraph.".into()],
            }]
        );
    }

    #[test]
    fn multiple_separate_hunks_in_order() {
        let head = "a\nb\nc\nd\ne\nf\n";
        let cur = "a\nB\nc\nd\ne\nf\ng\n";
        let hunks = diff_lines(head, cur);
        assert_eq!(
            hunks,
            vec![
                GitDiffHunk {
                    kind: GitChangeKind::Modified,
                    new_lines: 1..2,
                    old_lines: vec!["b".into()],
                },
                GitDiffHunk {
                    kind: GitChangeKind::Added,
                    new_lines: 6..7,
                    old_lines: vec![],
                },
            ]
        );
    }

    #[test]
    fn next_and_prev_hunk_navigation_wraps_and_skips_current_hunk() {
        let hunks = vec![
            GitDiffHunk {
                kind: GitChangeKind::Added,
                new_lines: 2..5,
                old_lines: vec![],
            },
            GitDiffHunk {
                kind: GitChangeKind::Modified,
                new_lines: 10..14,
                old_lines: vec!["old".into()],
            },
            GitDiffHunk {
                kind: GitChangeKind::Deleted,
                new_lines: 20..20,
                old_lines: vec!["gone".into()],
            },
        ];

        // Forward from top
        assert_eq!(next_hunk_from(&hunks, 0, true).map(|(i, _)| i), Some(0));
        // Forward from inside hunk 0 -> hunk 1
        assert_eq!(next_hunk_from(&hunks, 3, true).map(|(i, _)| i), Some(1));
        // Forward from start of hunk 2 -> wraps to hunk 0
        assert_eq!(next_hunk_from(&hunks, 20, true).map(|(i, _)| i), Some(0));

        // Backward from inside hunk 1 -> jumps straight to hunk 0 (not stuck in hunk 1)
        assert_eq!(next_hunk_from(&hunks, 12, false).map(|(i, _)| i), Some(0));
        // Backward from start of hunk 0 -> wraps to hunk 2
        assert_eq!(next_hunk_from(&hunks, 2, false).map(|(i, _)| i), Some(2));
        // Backward from line 25 -> hunk 2
        assert_eq!(next_hunk_from(&hunks, 25, false).map(|(i, _)| i), Some(2));
    }

    #[test]
    fn preview_formatter_caps_lines_and_handles_blank_lines() {
        let lines: Vec<String> = (1..=15).map(|i| format!("line {i}")).collect();
        let (header, shown, trunc) = format_previous_preview(GitChangeKind::Modified, &lines, 10);
        assert_eq!(header, "Previous (HEAD) · 15 lines");
        assert_eq!(shown.len(), 10);
        assert_eq!(trunc, 5);

        let (header, shown, trunc) =
            format_previous_preview(GitChangeKind::Deleted, &["".to_string()], 10);
        assert_eq!(header, "Removed (HEAD) · 1 line");
        assert_eq!(shown, vec!["(blank line)"]);
        assert_eq!(trunc, 0);
    }
}
