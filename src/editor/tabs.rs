use std::collections::HashMap;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use gpui::RenderImage;

use crate::git::{GitDiffHunk, next_hunk_from};
use crate::lint::{LintDiagnostic, LintSeverity};
use crate::markdown::{ParsedDocument, parse_markdown};

use super::buffer::normalize_line_endings;
use super::commands::EditorCore;

const NEW_TAB_TEMPLATE: &str = "# Untitled\n\n";

/// Lightweight filesystem metadata snapshot used to detect external disk edits
/// with a single `stat()` call before reading file bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskFingerprint {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl DiskFingerprint {
    pub fn from_path(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        Some(Self::from_metadata(&meta))
    }

    pub fn from_metadata(meta: &fs::Metadata) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        }
    }
}

/// Active external file-change state requiring user attention on a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalChange {
    /// File was modified on disk while the tab has unsaved local edits.
    ModifiedOnDisk,
    /// File was deleted or moved away from disk.
    DeletedOnDisk,
}

/// Summary event emitted when polling open tabs against disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskPollEvent {
    AutoReloaded { tab_id: u64, label: String },
    Conflict { tab_id: u64, label: String },
    Deleted { tab_id: u64, label: String },
}

/// Summary of processing files dragged and dropped onto the Mark window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DropOpenSummary {
    pub opened_files: Vec<String>,
    pub inserted_images: Vec<String>,
    pub skipped: Vec<String>,
}

/// Returns `true` if `path` looks like a Markdown or plain-text document we should open in a tab.
pub fn is_supported_document_path(path: &Path) -> bool {
    if path.is_dir() {
        return false;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx" | "txt") => true,
        None => fs::read_to_string(path).is_ok(),
        Some(_) => false,
    }
}

/// Returns `true` if `path` is a local image file that can be inserted into the active document.
pub fn is_supported_image_path(path: &Path) -> bool {
    if path.is_dir() {
        return false;
    }
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp")
    )
}

/// Result of requesting to close a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTabOutcome {
    /// Tab was clean and closed immediately.
    Closed,
    /// Tab has unsaved changes; UI should ask the user to Save / Discard / Cancel.
    NeedsConfirmation { tab_id: u64 },
}

/// Cached per-block vertical heights enabling O(visible_blocks) viewport virtualization
/// during scrolling on large documents.
#[derive(Debug, Clone, Default)]
pub struct BlockHeightCache {
    pub buffer_version: u64,
    pub content_width_px: u32,
    pub font_size_tenths: u32,
    pub dark_mode: bool,
    pub heights: Vec<f32>,
}

/// Self-contained state for one open Markdown document tab.
pub struct DocumentTab {
    pub id: u64,
    pub editor: EditorCore,
    pub parsed: ParsedDocument,
    parsed_version: u64,
    pub cached_word_count: usize,
    pub scroll_y: f32,
    pub marked_range: Option<Range<usize>>,
    pub local_image_cache: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    pub block_height_cache: BlockHeightCache,
    pub disk_fingerprint: Option<DiskFingerprint>,
    pub external_change: Option<ExternalChange>,
    /// Background-computed document diagnostics (LaTeX, Mermaid, front-matter, links/images).
    pub diagnostics: Vec<LintDiagnostic>,
    /// Buffer version for which `diagnostics` was most recently computed.
    pub diagnostics_version: Option<u64>,
    /// Committed `HEAD` text (normalized to `\n`) if this file is tracked in Git.
    pub git_head_text: Option<Arc<String>>,
    /// Uncommitted Git diff hunks comparing `git_head_text` against the live buffer.
    pub git_hunks: Vec<GitDiffHunk>,
    /// Buffer version for which `git_hunks` was most recently computed.
    pub git_diff_version: Option<u64>,
}

impl DocumentTab {
    pub fn new(id: u64, initial_text: &str, file_path: Option<PathBuf>) -> Self {
        let disk_fingerprint = file_path.as_deref().and_then(DiskFingerprint::from_path);
        let mut editor = EditorCore::new();
        editor.load_str(initial_text, file_path);
        let parsed = parse_markdown(&editor.buffer);
        let parsed_version = editor.buffer.version();
        let cached_word_count = editor.buffer.word_count();
        Self {
            id,
            editor,
            parsed,
            parsed_version,
            cached_word_count,
            scroll_y: 0.0,
            marked_range: None,
            local_image_cache: HashMap::new(),
            block_height_cache: BlockHeightCache::default(),
            disk_fingerprint,
            external_change: None,
            diagnostics: Vec::new(),
            diagnostics_version: None,
            git_head_text: None,
            git_hunks: Vec::new(),
            git_diff_version: None,
        }
    }

    /// Returns `(hunk_index, &GitDiffHunk)` for the next (or previous) uncommitted Git change
    /// relative to `line_0based`, wrapping around document boundaries.
    pub fn next_git_hunk_from(
        &self,
        line_0based: usize,
        forward: bool,
    ) -> Option<(usize, &GitDiffHunk)> {
        next_hunk_from(&self.git_hunks, line_0based, forward)
    }

    /// Returns `(error_count, warning_count)` from the tab's cached diagnostics.
    pub fn diagnostic_counts(&self) -> (usize, usize) {
        let mut errors = 0;
        let mut warnings = 0;
        for d in &self.diagnostics {
            match d.severity {
                LintSeverity::Error => errors += 1,
                LintSeverity::Warning => warnings += 1,
            }
        }
        (errors, warnings)
    }

    /// Returns the next (or previous) diagnostic relative to `(line_1based, col_1based)`,
    /// wrapping around document boundaries.
    pub fn next_diagnostic_from(
        &self,
        line_1based: usize,
        col_1based: usize,
        forward: bool,
    ) -> Option<&LintDiagnostic> {
        if self.diagnostics.is_empty() {
            return None;
        }
        let mut sorted: Vec<&LintDiagnostic> = self.diagnostics.iter().collect();
        sorted.sort_by_key(|d| (d.line, d.col));
        let cur = (line_1based, col_1based);
        if forward {
            sorted
                .iter()
                .copied()
                .find(|d| (d.line, d.col) > cur)
                .or_else(|| sorted.first().copied())
        } else {
            sorted
                .iter()
                .rev()
                .copied()
                .find(|d| (d.line, d.col) < cur)
                .or_else(|| sorted.last().copied())
        }
    }

    pub fn ensure_parsed(&mut self) {
        let ver = self.editor.buffer.version();
        if self.parsed_version != ver {
            self.parsed = parse_markdown(&self.editor.buffer);
            self.parsed_version = ver;
            self.cached_word_count = self.editor.buffer.word_count();
        }
    }

    /// Returns the estimated/measured document Y offset (in px, relative to `TOP_PADDING`)
    /// for the block containing `byte_offset`, enabling instant Outline/Find jumps to off-screen lines.
    pub fn y_offset_for_byte(&self, byte_offset: usize) -> Option<f32> {
        if self.block_height_cache.heights.len() != self.parsed.blocks.len() {
            return None;
        }
        let mut y = 0.0_f32;
        for (block, &h) in self
            .parsed
            .blocks
            .iter()
            .zip(self.block_height_cache.heights.iter())
        {
            if byte_offset <= block.byte_range.end {
                return Some(y);
            }
            y += h;
        }
        Some(y)
    }

    /// Refreshes the cached disk fingerprint after Mark itself writes to disk,
    /// clearing any external-change banner so self-saves never trigger alerts.
    pub fn refresh_disk_fingerprint(&mut self) {
        self.disk_fingerprint = self
            .editor
            .file_path
            .as_deref()
            .and_then(DiskFingerprint::from_path);
        self.external_change = None;
    }

    /// True if this tab is a newly created, unedited untitled tab that can be
    /// cleanly replaced when the user opens a file from disk.
    pub fn is_pristine_untitled(&self) -> bool {
        if self.editor.file_path.is_some() || self.editor.is_dirty() {
            return false;
        }
        let text = self.editor.buffer.text();
        text.trim().is_empty() || text == NEW_TAB_TEMPLATE
    }

    pub fn tab_label(&self) -> String {
        self.editor
            .file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled.md")
            .to_string()
    }
}

/// Pure-Rust manager for multiple simultaneously open document tabs.
pub struct TabManager {
    tabs: Vec<DocumentTab>,
    active_index: usize,
    next_id: u64,
    /// When set, the UI displays a Save / Discard / Cancel banner for this tab.
    pub pending_close_tab_id: Option<u64>,
}

impl TabManager {
    pub fn new(initial_text: &str, file_path: Option<PathBuf>) -> Self {
        let first = DocumentTab::new(1, initial_text, file_path);
        Self {
            tabs: vec![first],
            active_index: 0,
            next_id: 2,
            pending_close_tab_id: None,
        }
    }

    pub fn from_documents(docs: Vec<(String, Option<PathBuf>)>) -> Self {
        if docs.is_empty() {
            return Self::new(NEW_TAB_TEMPLATE, None);
        }
        let mut next_id = 1;
        let tabs: Vec<DocumentTab> = docs
            .into_iter()
            .map(|(text, path)| {
                let id = next_id;
                next_id += 1;
                DocumentTab::new(id, &text, path)
            })
            .collect();
        Self {
            tabs,
            active_index: 0,
            next_id,
            pending_close_tab_id: None,
        }
    }

    pub fn tabs(&self) -> &[DocumentTab] {
        &self.tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active(&self) -> &DocumentTab {
        &self.tabs[self.active_index]
    }

    pub fn active_mut(&mut self) -> &mut DocumentTab {
        &mut self.tabs[self.active_index]
    }

    pub fn find_by_id(&self, tab_id: u64) -> Option<(usize, &DocumentTab)> {
        self.tabs.iter().enumerate().find(|(_, t)| t.id == tab_id)
    }

    pub fn find_by_id_mut(&mut self, tab_id: u64) -> Option<(usize, &mut DocumentTab)> {
        self.tabs
            .iter_mut()
            .enumerate()
            .find(|(_, t)| t.id == tab_id)
    }

    pub fn find_by_path(&self, path: &Path) -> Option<usize> {
        let canonical = path.canonicalize().ok();
        self.tabs.iter().position(|t| {
            let Some(existing) = t.editor.file_path.as_ref() else {
                return false;
            };
            if existing == path {
                return true;
            }
            if let (Some(c1), Ok(c2)) = (&canonical, existing.canonicalize()) {
                return c1 == &c2;
            }
            false
        })
    }

    /// Opens a fresh untitled tab and makes it active.
    pub fn new_tab(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(DocumentTab::new(id, NEW_TAB_TEMPLATE, None));
        self.active_index = self.tabs.len() - 1;
        self.pending_close_tab_id = None;
        id
    }

    /// Opens a file into a tab:
    /// - If already open, focuses the existing tab.
    /// - If the active tab is a pristine untitled tab, loads into it cleanly.
    /// - Otherwise opens a new tab and focuses it.
    pub fn open_file(&mut self, path: impl AsRef<Path>) -> io::Result<usize> {
        let path = path.as_ref().to_path_buf();
        if let Some(existing_idx) = self.find_by_path(&path) {
            self.active_index = existing_idx;
            self.pending_close_tab_id = None;
            return Ok(existing_idx);
        }

        let content = fs::read_to_string(&path)?;
        self.open_loaded_document(content, Some(path))
    }

    /// Opens already-loaded text + optional path using the same smart tab placement rules.
    pub fn open_loaded_document(
        &mut self,
        content: String,
        path: Option<PathBuf>,
    ) -> io::Result<usize> {
        if let Some(ref p) = path
            && let Some(existing_idx) = self.find_by_path(p)
        {
            self.active_index = existing_idx;
            self.pending_close_tab_id = None;
            return Ok(existing_idx);
        }

        if self.active().is_pristine_untitled() {
            let fp = path.as_deref().and_then(DiskFingerprint::from_path);
            let tab = self.active_mut();
            tab.editor.load_str(&content, path);
            tab.scroll_y = 0.0;
            tab.marked_range = None;
            tab.local_image_cache.clear();
            tab.disk_fingerprint = fp;
            tab.external_change = None;
            tab.git_head_text = None;
            tab.git_hunks.clear();
            tab.git_diff_version = None;
            tab.ensure_parsed();
            self.pending_close_tab_id = None;
            return Ok(self.active_index);
        }

        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(DocumentTab::new(id, &content, path));
        self.active_index = self.tabs.len() - 1;
        self.pending_close_tab_id = None;
        Ok(self.active_index)
    }

    /// Handles external file paths dragged and dropped onto the window:
    /// - Markdown / text files open in tabs (reusing pristine untitled tabs and avoiding duplicates).
    /// - Image files insert `![alt](path)` into the active document as an undoable edit.
    /// - Unsupported files / directories are skipped and reported cleanly.
    pub fn open_dropped_paths(&mut self, paths: &[PathBuf]) -> DropOpenSummary {
        let mut summary = DropOpenSummary::default();
        for path in paths {
            let label = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("item")
                .to_string();

            if is_supported_document_path(path) {
                match self.open_file(path) {
                    Ok(_) => summary.opened_files.push(label),
                    Err(_) => summary.skipped.push(label),
                }
            } else if is_supported_image_path(path) {
                let alt = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("image");
                let target_url = self
                    .active()
                    .editor
                    .file_path
                    .as_ref()
                    .and_then(|doc_path| doc_path.parent())
                    .and_then(|doc_dir| path.strip_prefix(doc_dir).ok())
                    .unwrap_or(path.as_path())
                    .to_string_lossy()
                    .replace('\\', "/");
                let snippet = format!("![{alt}]({target_url})\n");
                let active = self.active_mut();
                active.editor.insert_text(&snippet);
                active.ensure_parsed();
                summary.inserted_images.push(label);
            } else {
                summary.skipped.push(label);
            }
        }
        summary
    }

    pub fn select_index(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active_index = index;
            self.pending_close_tab_id = None;
            true
        } else {
            false
        }
    }

    pub fn select_by_id(&mut self, tab_id: u64) -> bool {
        if let Some((idx, _)) = self.find_by_id(tab_id) {
            self.select_index(idx)
        } else {
            false
        }
    }

    pub fn next_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active_index = (self.active_index + 1) % self.tabs.len();
            self.pending_close_tab_id = None;
        }
    }

    pub fn prev_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active_index = if self.active_index == 0 {
                self.tabs.len() - 1
            } else {
                self.active_index - 1
            };
            self.pending_close_tab_id = None;
        }
    }

    /// Reorders the tab at `from_index` to final position `to_index` (`0..self.tabs.len()`),
    /// keeping `active_index` pointing to the same active tab.
    /// Returns `true` if the tab order changed.
    pub fn move_tab(&mut self, from_index: usize, to_index: usize) -> bool {
        if from_index >= self.tabs.len() || to_index >= self.tabs.len() || from_index == to_index {
            return false;
        }
        let tab = self.tabs.remove(from_index);
        self.tabs.insert(to_index, tab);
        if self.active_index == from_index {
            self.active_index = to_index;
        } else if from_index < self.active_index && self.active_index <= to_index {
            self.active_index -= 1;
        } else if to_index <= self.active_index && self.active_index < from_index {
            self.active_index += 1;
        }
        true
    }

    /// Returns the normalized insertion slot (`0..=self.tabs.len()`) if dropping
    /// `tab_id` before `insert_slot` would actually change tab order, or `None`
    /// if the drop is a no-op (single tab, unknown tab, or adjacent edge of itself).
    pub fn effective_drop_slot(&self, tab_id: u64, insert_slot: usize) -> Option<usize> {
        if self.tabs.len() <= 1 {
            return None;
        }
        let (from_index, _) = self.find_by_id(tab_id)?;
        let slot = insert_slot.min(self.tabs.len());
        if slot == from_index || slot == from_index + 1 {
            None
        } else {
            Some(slot)
        }
    }

    /// Moves `tab_id` into visual insertion slot `insert_slot` (`0..=self.tabs.len()`).
    /// Returns `true` if the tab order changed.
    pub fn move_tab_to_slot(&mut self, tab_id: u64, insert_slot: usize) -> bool {
        let Some(slot) = self.effective_drop_slot(tab_id, insert_slot) else {
            return false;
        };
        let Some((from_index, _)) = self.find_by_id(tab_id) else {
            return false;
        };
        let to_index = if slot > from_index { slot - 1 } else { slot };
        self.move_tab(from_index, to_index)
    }

    /// Checks every open file-backed tab against disk:
    /// - Clean tab with changed bytes -> auto-reloads cleanly (undoable via Ctrl+Z)
    /// - Dirty tab with changed bytes -> sets `ExternalChange::ModifiedOnDisk`
    /// - Deleted file -> marks dirty and sets `ExternalChange::DeletedOnDisk`
    /// - Unchanged bytes (or identical metadata) -> no-op, zero false positives
    pub fn poll_disk_changes(&mut self) -> Vec<DiskPollEvent> {
        let mut events = Vec::new();
        for tab in &mut self.tabs {
            let Some(path) = tab.editor.file_path.clone() else {
                continue;
            };
            match fs::metadata(&path) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    if tab.external_change != Some(ExternalChange::DeletedOnDisk) {
                        tab.disk_fingerprint = None;
                        tab.external_change = Some(ExternalChange::DeletedOnDisk);
                        tab.editor.history.force_dirty();
                        events.push(DiskPollEvent::Deleted {
                            tab_id: tab.id,
                            label: tab.tab_label(),
                        });
                    }
                }
                Err(_) => {}
                Ok(meta) => {
                    let fp = DiskFingerprint::from_metadata(&meta);
                    if tab.disk_fingerprint == Some(fp) {
                        continue;
                    }
                    let Ok(disk_text) = fs::read_to_string(&path) else {
                        continue;
                    };
                    let normalized = normalize_line_endings(&disk_text);
                    tab.disk_fingerprint = Some(fp);

                    if normalized == tab.editor.buffer.text() {
                        // Content matches buffer (e.g. `touch` or file recreated with same content).
                        if tab.external_change.is_some() {
                            tab.external_change = None;
                        }
                        continue;
                    }

                    if !tab.editor.is_dirty() {
                        if tab.editor.reload_external(&normalized) {
                            tab.marked_range = None;
                            tab.ensure_parsed();
                            tab.external_change = None;
                            events.push(DiskPollEvent::AutoReloaded {
                                tab_id: tab.id,
                                label: tab.tab_label(),
                            });
                        }
                    } else if tab.external_change != Some(ExternalChange::ModifiedOnDisk) {
                        tab.external_change = Some(ExternalChange::ModifiedOnDisk);
                        events.push(DiskPollEvent::Conflict {
                            tab_id: tab.id,
                            label: tab.tab_label(),
                        });
                    }
                }
            }
        }
        events
    }

    /// Explicitly reloads `tab_id` from disk (e.g. user clicked "Reload from Disk"),
    /// recording the reload as a single undoable transaction and clearing any conflict banner.
    pub fn reload_tab_from_disk(&mut self, tab_id: u64) -> io::Result<bool> {
        let Some((_, tab)) = self.find_by_id_mut(tab_id) else {
            return Ok(false);
        };
        let Some(path) = tab.editor.file_path.clone() else {
            return Ok(false);
        };
        let disk_text = fs::read_to_string(&path)?;
        let changed = tab.editor.reload_external(&disk_text);
        if !changed {
            tab.editor.history.mark_saved();
        }
        tab.marked_range = None;
        tab.refresh_disk_fingerprint();
        tab.ensure_parsed();
        Ok(true)
    }

    /// Dismisses an external-change banner on `tab_id`, updating the fingerprint so the
    /// same on-disk revision does not re-trigger the banner (subsequent disk changes will).
    pub fn dismiss_external_change(&mut self, tab_id: u64) {
        if let Some((_, tab)) = self.find_by_id_mut(tab_id) {
            tab.disk_fingerprint = tab
                .editor
                .file_path
                .as_deref()
                .and_then(DiskFingerprint::from_path);
            tab.external_change = None;
        }
    }

    /// Requests closing the given tab. If it has unsaved changes, sets
    /// `pending_close_tab_id` and focuses that tab so the user can review and
    /// choose Save / Discard / Cancel.
    pub fn request_close_tab(&mut self, tab_id: u64) -> CloseTabOutcome {
        let Some((idx, tab)) = self.find_by_id(tab_id) else {
            return CloseTabOutcome::Closed;
        };
        if tab.editor.is_dirty() {
            self.active_index = idx;
            self.pending_close_tab_id = Some(tab_id);
            return CloseTabOutcome::NeedsConfirmation { tab_id };
        }
        self.force_close_tab(tab_id);
        CloseTabOutcome::Closed
    }

    /// Requests closing the currently active tab.
    pub fn request_close_active(&mut self) -> CloseTabOutcome {
        let id = self.active().id;
        self.request_close_tab(id)
    }

    /// Unconditionally closes `tab_id` (used after Save or Discard confirmation).
    /// If the last tab is closed, opens a fresh pristine untitled tab so the
    /// workspace always has an active document.
    pub fn force_close_tab(&mut self, tab_id: u64) {
        let Some((idx, _)) = self.find_by_id(tab_id) else {
            return;
        };
        if self.pending_close_tab_id == Some(tab_id) {
            self.pending_close_tab_id = None;
        }

        if self.tabs.len() == 1 {
            let new_id = self.next_id;
            self.next_id += 1;
            self.tabs[0] = DocumentTab::new(new_id, NEW_TAB_TEMPLATE, None);
            self.active_index = 0;
            return;
        }

        self.tabs.remove(idx);
        if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len() - 1;
        } else if idx < self.active_index {
            self.active_index -= 1;
        }
    }

    pub fn cancel_pending_close(&mut self) {
        self.pending_close_tab_id = None;
    }
}
