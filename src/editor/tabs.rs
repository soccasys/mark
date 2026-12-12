use std::collections::HashMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::RenderImage;

use crate::markdown::{ParsedDocument, parse_markdown};

use super::commands::EditorCore;

const NEW_TAB_TEMPLATE: &str = "# Untitled\n\n";

/// Result of requesting to close a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTabOutcome {
    /// Tab was clean and closed immediately.
    Closed,
    /// Tab has unsaved changes; UI should ask the user to Save / Discard / Cancel.
    NeedsConfirmation { tab_id: u64 },
}

/// Self-contained state for one open Markdown document tab.
pub struct DocumentTab {
    pub id: u64,
    pub editor: EditorCore,
    pub parsed: ParsedDocument,
    parsed_version: u64,
    pub scroll_y: f32,
    pub marked_range: Option<Range<usize>>,
    pub local_image_cache: HashMap<PathBuf, Option<Arc<RenderImage>>>,
}

impl DocumentTab {
    pub fn new(id: u64, initial_text: &str, file_path: Option<PathBuf>) -> Self {
        let mut editor = EditorCore::new();
        editor.load_str(initial_text, file_path);
        let parsed = parse_markdown(&editor.buffer);
        let parsed_version = editor.buffer.version();
        Self {
            id,
            editor,
            parsed,
            parsed_version,
            scroll_y: 0.0,
            marked_range: None,
            local_image_cache: HashMap::new(),
        }
    }

    pub fn ensure_parsed(&mut self) {
        let ver = self.editor.buffer.version();
        if self.parsed_version != ver {
            self.parsed = parse_markdown(&self.editor.buffer);
            self.parsed_version = ver;
        }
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

        let content = std::fs::read_to_string(&path)?;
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
            let tab = self.active_mut();
            tab.editor.load_str(&content, path);
            tab.scroll_y = 0.0;
            tab.marked_range = None;
            tab.local_image_cache.clear();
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
