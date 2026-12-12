use mark::editor::{DiskPollEvent, ExternalChange, TabManager};
use tempfile::tempdir;

#[test]
fn clean_tab_auto_reloads_on_external_disk_change_and_supports_undo() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Version 1\n\nOriginal body.").unwrap();

    let mut tabs = TabManager::new("# Untitled\n\n", None);
    tabs.open_file(&path).unwrap();
    let tab_id = tabs.active().id;
    assert!(!tabs.active().editor.is_dirty());

    // No external change yet -> poll emits nothing.
    assert!(tabs.poll_disk_changes().is_empty());

    // External tool modifies the file on disk (different length guarantees metadata change).
    std::fs::write(&path, "# Version 2\n\nUpdated externally by another tool!").unwrap();

    let events = tabs.poll_disk_changes();
    assert_eq!(
        events,
        vec![DiskPollEvent::AutoReloaded {
            tab_id,
            label: "notes.md".to_string(),
        }]
    );
    assert_eq!(
        tabs.active().editor.buffer.text(),
        "# Version 2\n\nUpdated externally by another tool!"
    );
    assert!(!tabs.active().editor.is_dirty());
    assert_eq!(tabs.active().external_change, None);
    assert_eq!(tabs.active().parsed.outline[0].title, "Version 2");

    // Safety net: Ctrl+Z recovers the pre-reload content!
    assert!(tabs.active_mut().editor.undo());
    assert_eq!(
        tabs.active().editor.buffer.text(),
        "# Version 1\n\nOriginal body."
    );
}

#[test]
fn dirty_tab_shows_conflict_banner_and_supports_keep_mine_and_reload() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("paper.md");
    std::fs::write(&path, "# Draft\n\nStart.").unwrap();

    let mut tabs = TabManager::new("# Untitled\n\n", None);
    tabs.open_file(&path).unwrap();
    let tab_id = tabs.active().id;

    // User edits locally (making tab dirty).
    tabs.active_mut().editor.move_doc_end(false);
    tabs.active_mut().editor.insert_text(" Local edit.");
    assert!(tabs.active().editor.is_dirty());

    // External change happens on disk.
    std::fs::write(&path, "# Draft\n\nExternal edit from git pull!").unwrap();
    let events = tabs.poll_disk_changes();
    assert_eq!(
        events,
        vec![DiskPollEvent::Conflict {
            tab_id,
            label: "paper.md".to_string(),
        }]
    );
    assert_eq!(
        tabs.active().external_change,
        Some(ExternalChange::ModifiedOnDisk)
    );
    // Local edits must NOT be overwritten!
    assert_eq!(
        tabs.active().editor.buffer.text(),
        "# Draft\n\nStart. Local edit."
    );

    // Clicking "Keep Mine" dismisses the banner and does not re-alert on next poll.
    tabs.dismiss_external_change(tab_id);
    assert_eq!(tabs.active().external_change, None);
    assert!(tabs.poll_disk_changes().is_empty());

    // Another external change DOES re-alert!
    std::fs::write(&path, "# Draft\n\nSecond external update on disk!!").unwrap();
    let events2 = tabs.poll_disk_changes();
    assert_eq!(events2.len(), 1);
    assert_eq!(
        tabs.active().external_change,
        Some(ExternalChange::ModifiedOnDisk)
    );

    // Clicking "Reload from Disk" loads the disk version, clears dirty & banner, and is undoable.
    assert!(tabs.reload_tab_from_disk(tab_id).unwrap());
    assert_eq!(
        tabs.active().editor.buffer.text(),
        "# Draft\n\nSecond external update on disk!!"
    );
    assert!(!tabs.active().editor.is_dirty());
    assert_eq!(tabs.active().external_change, None);

    // Undo recovers the local edits!
    assert!(tabs.active_mut().editor.undo());
    assert_eq!(
        tabs.active().editor.buffer.text(),
        "# Draft\n\nStart. Local edit."
    );
}

#[test]
fn deleted_file_marks_dirty_and_shows_deleted_banner_without_losing_buffer() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("ephemeral.md");
    std::fs::write(&path, "# Keep Me Safe\n").unwrap();

    let mut tabs = TabManager::new("# Untitled\n\n", None);
    tabs.open_file(&path).unwrap();
    let tab_id = tabs.active().id;

    // Delete file externally.
    std::fs::remove_file(&path).unwrap();
    let events = tabs.poll_disk_changes();
    assert_eq!(
        events,
        vec![DiskPollEvent::Deleted {
            tab_id,
            label: "ephemeral.md".to_string(),
        }]
    );
    assert_eq!(
        tabs.active().external_change,
        Some(ExternalChange::DeletedOnDisk)
    );
    assert!(tabs.active().editor.is_dirty());
    assert_eq!(tabs.active().editor.buffer.text(), "# Keep Me Safe\n");

    // Repeated polling does not spam duplicate Deleted events.
    assert!(tabs.poll_disk_changes().is_empty());

    // Saving recreates the file and clears the banner & dirty state.
    tabs.active_mut().editor.save_to_file(None).unwrap();
    tabs.active_mut().refresh_disk_fingerprint();
    assert!(path.exists());
    assert!(!tabs.active().editor.is_dirty());
    assert_eq!(tabs.active().external_change, None);
    assert!(tabs.poll_disk_changes().is_empty());
}

#[test]
fn self_save_and_identical_rewrite_produce_no_false_positives() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("clean.md");
    std::fs::write(&path, "# Hello\n").unwrap();

    let mut tabs = TabManager::new("# Untitled\n\n", None);
    tabs.open_file(&path).unwrap();

    // Mark edits and saves its own file.
    tabs.active_mut().editor.move_doc_end(false);
    tabs.active_mut().editor.insert_text("World\n");
    tabs.active_mut().editor.save_to_file(None).unwrap();
    tabs.active_mut().refresh_disk_fingerprint();
    assert!(tabs.poll_disk_changes().is_empty());

    // External rewrite with identical bytes produces zero events.
    std::fs::write(&path, "# Hello\nWorld\n").unwrap();
    assert!(tabs.poll_disk_changes().is_empty());
}
