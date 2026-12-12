pub mod buffer;
pub mod commands;
pub mod history;
pub mod selection;
pub mod tabs;

pub use buffer::DocumentBuffer;
pub use commands::EditorCore;
pub use history::{EditKind, History, TextEdit, Transaction};
pub use selection::Selection;
pub use tabs::{
    CloseTabOutcome, DiskFingerprint, DiskPollEvent, DocumentTab, ExternalChange, TabManager,
};
