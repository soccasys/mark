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
    CloseTabOutcome, DiskFingerprint, DiskPollEvent, DocumentTab, DropOpenSummary, ExternalChange,
    TabManager, is_supported_document_path, is_supported_image_path,
};
