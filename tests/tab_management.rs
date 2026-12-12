use mark::editor::{CloseTabOutcome, TabManager};
use tempfile::tempdir;

#[test]
fn multiple_tabs_maintain_independent_buffers_outlines_scroll_and_undo_history() {
    let mut tabs = TabManager::new("# Doc A\n\nAlpha", None);
    tabs.active_mut().scroll_y = 120.0;
    tabs.active_mut().editor.move_doc_end(false);
    tabs.active_mut().editor.insert_text(" edited");

    let tab_b = tabs.new_tab();
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.active().id, tab_b);
    assert_eq!(tabs.active().scroll_y, 0.0);

    tabs.active_mut().editor.load_str("# Doc B\n\n## Sub B\n", None);
    tabs.active_mut().editor.move_doc_end(false);
    tabs.active_mut().editor.insert_text("Beta");
    tabs.active_mut().ensure_parsed();
    assert_eq!(tabs.active().parsed.outline.len(), 2);

    // Switch back to tab A: outline, scroll, buffer, and undo stack are intact.
    assert!(tabs.select_index(0));
    tabs.active_mut().ensure_parsed();
    assert_eq!(tabs.active().editor.buffer.text(), "# Doc A\n\nAlpha edited");
    assert_eq!(tabs.active().scroll_y, 120.0);
    assert_eq!(tabs.active().parsed.outline.len(), 1);
    assert_eq!(tabs.active().parsed.outline[0].title, "Doc A");

    // Undo in tab A does not affect tab B.
    assert!(tabs.active_mut().editor.undo());
    assert_eq!(tabs.active().editor.buffer.text(), "# Doc A\n\nAlpha");

    assert!(tabs.select_index(1));
    assert_eq!(
        tabs.active().editor.buffer.text(),
        "# Doc B\n\n## Sub B\nBeta"
    );
}

#[test]
fn open_file_reuses_pristine_untitled_and_avoids_duplicates() {
    let dir = tempdir().unwrap();
    let f1 = dir.path().join("one.md");
    let f2 = dir.path().join("two.md");
    std::fs::write(&f1, "# One\n").unwrap();
    std::fs::write(&f2, "# Two\n").unwrap();

    // Starts with a pristine untitled tab -> opening f1 replaces it cleanly.
    let mut tabs = TabManager::new("# Untitled\n\n", None);
    assert_eq!(tabs.len(), 1);
    let idx1 = tabs.open_file(&f1).unwrap();
    assert_eq!(idx1, 0);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs.active().tab_label(), "one.md");

    // Opening f2 creates a second tab and focuses it.
    let idx2 = tabs.open_file(&f2).unwrap();
    assert_eq!(idx2, 1);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.active().tab_label(), "two.md");

    // Re-opening f1 focuses existing tab 0 without duplicating it.
    let idx_again = tabs.open_file(&f1).unwrap();
    assert_eq!(idx_again, 0);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.active_index(), 0);
}

#[test]
fn closing_dirty_tab_requests_confirmation_and_closing_last_tab_spawns_fresh_untitled() {
    let mut tabs = TabManager::new("# First\n", None);
    let id1 = tabs.active().id;
    let id2 = tabs.new_tab();
    tabs.active_mut().editor.insert_text("Unsaved work");
    assert!(tabs.active().editor.is_dirty());

    // Switch back to tab 1, then try closing dirty tab 2 -> focuses tab 2 and asks confirmation.
    tabs.select_index(0);
    assert_eq!(
        tabs.request_close_tab(id2),
        CloseTabOutcome::NeedsConfirmation { tab_id: id2 }
    );
    assert_eq!(tabs.active().id, id2);
    assert_eq!(tabs.pending_close_tab_id, Some(id2));

    // Cancel clears confirmation and keeps tab 2 open.
    tabs.cancel_pending_close();
    assert_eq!(tabs.pending_close_tab_id, None);
    assert_eq!(tabs.len(), 2);

    // Discard closes tab 2 cleanly and falls back to tab 1.
    tabs.force_close_tab(id2);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs.active().id, id1);

    // Closing the last clean tab creates a fresh pristine untitled tab.
    assert_eq!(tabs.request_close_active(), CloseTabOutcome::Closed);
    assert_eq!(tabs.len(), 1);
    assert_ne!(tabs.active().id, id1);
    assert!(tabs.active().is_pristine_untitled());
}

#[test]
fn tab_cycling_wraps_around_cleanly() {
    let mut tabs = TabManager::new("# A", None);
    tabs.new_tab();
    tabs.new_tab();
    assert_eq!(tabs.active_index(), 2);

    tabs.next_tab();
    assert_eq!(tabs.active_index(), 0);
    tabs.prev_tab();
    assert_eq!(tabs.active_index(), 2);
    tabs.prev_tab();
    assert_eq!(tabs.active_index(), 1);
}

#[test]
fn drag_and_drop_opens_markdown_files_inserts_images_and_skips_unsupported() {
    let dir = tempdir().unwrap();
    let md1 = dir.path().join("guide.md");
    let md2 = dir.path().join("notes.markdown");
    let img = dir.path().join("photo.png");
    let bin = dir.path().join("archive.zip");
    std::fs::write(&md1, "# Guide\n\n").unwrap();
    std::fs::write(&md2, "# Notes\n").unwrap();
    std::fs::write(&img, [0u8; 8]).unwrap();
    std::fs::write(&bin, [0x50, 0x4b, 0x03, 0x04]).unwrap();

    let mut tabs = TabManager::new("# Untitled\n\n", None);
    let summary = tabs.open_dropped_paths(&[md1.clone(), md2.clone(), bin.clone()]);
    assert_eq!(summary.opened_files, vec!["guide.md", "notes.markdown"]);
    assert_eq!(summary.skipped, vec!["archive.zip"]);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.active().tab_label(), "notes.markdown");

    // Dropping an image into an open file inserts a relative Markdown image link.
    let img_summary = tabs.open_dropped_paths(&[img]);
    assert_eq!(img_summary.inserted_images, vec!["photo.png"]);
    assert!(tabs.active().editor.buffer.text().contains("![photo](photo.png)"));
    assert!(tabs.active().editor.is_dirty());
}
