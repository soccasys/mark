use std::ops::Range;
use std::time::{Duration, Instant};

use super::buffer::DocumentBuffer;
use super::selection::Selection;

/// A single atomic text replacement applied in buffer byte coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// Byte range in the buffer *before* this edit was applied.
    pub range: Range<usize>,
    /// Exact text previously occupying `range`.
    pub old_text: String,
    /// Replacement text inserted at `range.start`.
    pub new_text: String,
}

/// Classification of an edit used to drive intelligent undo coalescing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    InsertChar,
    InsertWhitespace,
    DeleteBackward,
    DeleteForward,
    Formatting,
    Paste,
    Other,
}

/// An atomic, undoable/redoable unit of editing work.
#[derive(Debug, Clone)]
pub struct Transaction {
    pub edits: Vec<TextEdit>,
    pub selection_before: Selection,
    pub selection_after: Selection,
    pub kind: EditKind,
    pub timestamp: Instant,
    /// Revision id assigned when the transaction was committed.
    pub revision_before: usize,
    pub revision_after: usize,
}

/// Full transaction-based undo/redo history with time-window coalescing
/// and accurate dirty-state tracking across arbitrary undo/redo sequences.
#[derive(Debug)]
pub struct History {
    undo_stack: Vec<Transaction>,
    redo_stack: Vec<Transaction>,
    coalesce_window: Duration,
    coalescing_broken: bool,
    next_revision: usize,
    current_revision: usize,
    saved_revision: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::new(Duration::from_millis(450))
    }
}

impl History {
    pub fn new(coalesce_window: Duration) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            coalesce_window,
            coalescing_broken: false,
            next_revision: 1,
            current_revision: 0,
            saved_revision: 0,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn is_dirty(&self) -> bool {
        self.current_revision != self.saved_revision
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.current_revision;
        self.coalescing_broken = true;
    }

    /// Forces the history into a dirty state (e.g., when the backing file is deleted on disk).
    pub fn force_dirty(&mut self) {
        self.saved_revision = usize::MAX;
        self.coalescing_broken = true;
    }

    pub fn break_coalescing(&mut self) {
        self.coalescing_broken = true;
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.coalescing_broken = false;
        self.current_revision = 0;
        self.saved_revision = 0;
        self.next_revision = 1;
    }

    /// Records a newly applied transaction onto the undo stack, clearing the
    /// redo stack and coalescing contiguous typing/backspacing when appropriate.
    pub fn record(
        &mut self,
        edits: Vec<TextEdit>,
        selection_before: Selection,
        selection_after: Selection,
        kind: EditKind,
        now: Instant,
    ) {
        if edits.is_empty() {
            return;
        }

        // Any new edit invalidates the redo branch.
        self.redo_stack.clear();

        // Try coalescing with the top of the undo stack.
        if !self.coalescing_broken
            && edits.len() == 1
            && let Some(prev) = self.undo_stack.last_mut()
            && prev.edits.len() == 1
            && now.saturating_duration_since(prev.timestamp) <= self.coalesce_window
            && prev.revision_after != self.saved_revision
        {
            let incoming = &edits[0];
            let prev_edit = &mut prev.edits[0];

            // Coalesce contiguous forward character insertions (typing a word).
            if kind == EditKind::InsertChar
                && prev.kind == EditKind::InsertChar
                && incoming.range.is_empty()
                && prev_edit.old_text.is_empty()
                && incoming.range.start == prev_edit.range.start + prev_edit.new_text.len()
            {
                prev_edit.new_text.push_str(&incoming.new_text);
                prev.selection_after = selection_after;
                prev.timestamp = now;
                return;
            }

            // Coalesce contiguous backward deletions (holding Backspace).
            if kind == EditKind::DeleteBackward
                && prev.kind == EditKind::DeleteBackward
                && incoming.new_text.is_empty()
                && prev_edit.new_text.is_empty()
                && incoming.range.end == prev_edit.range.start
            {
                let mut merged_old = incoming.old_text.clone();
                merged_old.push_str(&prev_edit.old_text);
                prev_edit.range.start = incoming.range.start;
                prev_edit.old_text = merged_old;
                prev.selection_after = selection_after;
                prev.timestamp = now;
                return;
            }
        }

        self.coalescing_broken = false;
        let rev_before = self.current_revision;
        let rev_after = self.next_revision;
        self.next_revision += 1;
        self.current_revision = rev_after;

        self.undo_stack.push(Transaction {
            edits,
            selection_before,
            selection_after,
            kind,
            timestamp: now,
            revision_before: rev_before,
            revision_after: rev_after,
        });
    }

    /// Undoes the most recent transaction, mutating `buffer` in reverse order
    /// and returning the restored pre-edit `Selection`.
    pub fn undo(&mut self, buffer: &mut DocumentBuffer) -> Option<Selection> {
        let tx = self.undo_stack.pop()?;
        for edit in tx.edits.iter().rev() {
            let new_end = edit.range.start + edit.new_text.len();
            buffer.replace_range(edit.range.start..new_end, &edit.old_text);
        }
        self.current_revision = tx.revision_before;
        self.coalescing_broken = true;
        let restored = tx.selection_before.clamp(buffer.len_bytes());
        self.redo_stack.push(tx);
        Some(restored)
    }

    /// Re-applies the most recently undone transaction and returns the restored
    /// post-edit `Selection`.
    pub fn redo(&mut self, buffer: &mut DocumentBuffer) -> Option<Selection> {
        let tx = self.redo_stack.pop()?;
        for edit in &tx.edits {
            buffer.replace_range(edit.range.clone(), &edit.new_text);
        }
        self.current_revision = tx.revision_after;
        self.coalescing_broken = true;
        let restored = tx.selection_after.clamp(buffer.len_bytes());
        self.undo_stack.push(tx);
        Some(restored)
    }
}
