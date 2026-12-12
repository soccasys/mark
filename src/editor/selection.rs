use std::ops::Range;

/// A cursor or selection in UTF-8 byte offsets within a `DocumentBuffer`.
///
/// `anchor` is where the selection started; `head` is the active caret end.
/// When `anchor == head`, the selection is a collapsed caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub const fn collapsed(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
        }
    }

    pub const fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    /// Ordered byte range `start..end` where `start <= end`.
    pub fn range(&self) -> Range<usize> {
        if self.anchor <= self.head {
            self.anchor..self.head
        } else {
            self.head..self.anchor
        }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }

    pub fn clamp(self, max_len: usize) -> Self {
        Self {
            anchor: self.anchor.min(max_len),
            head: self.head.min(max_len),
        }
    }
}
