use std::time::{Duration, Instant};

use mark::editor::{DocumentBuffer, EditorCore, Selection};
use tempfile::tempdir;

#[test]
fn buffer_normalizes_crlf_and_handles_unicode() {
    let buf = DocumentBuffer::from_str("Héllo 👋\r\nWorld 🌍\rLine3");
    assert_eq!(buf.text(), "Héllo 👋\nWorld 🌍\nLine3");
    assert_eq!(buf.line_count(), 3);
    assert_eq!(buf.line_text(0), "Héllo 👋");
    assert_eq!(buf.line_text(1), "World 🌍");
    assert_eq!(buf.line_text(2), "Line3");

    // UTF-16 round-trip across multi-byte & astral emoji characters.
    for (byte_idx, _) in buf.text().char_indices() {
        let u16_pos = buf.byte_to_utf16(byte_idx);
        assert_eq!(buf.utf16_to_byte(u16_pos), byte_idx);
    }
    assert_eq!(buf.utf16_to_byte(buf.len_utf16()), buf.len_bytes());
}

#[test]
fn undo_redo_coalesces_typing_and_breaks_on_whitespace_or_timeout() {
    let mut ed = EditorCore::new().with_coalesce_window(Duration::from_millis(400));
    let t0 = Instant::now();

    // Type "hello" rapidly -> should coalesce into 1 transaction.
    for (i, ch) in "hello".chars().enumerate() {
        ed.insert_text_at(&ch.to_string(), t0 + Duration::from_millis(50 * i as u64));
    }
    assert_eq!(ed.buffer.text(), "hello");
    assert_eq!(ed.history.undo_len(), 1);

    // Space breaks coalescing.
    let t1 = t0 + Duration::from_millis(300);
    ed.insert_text_at(" ", t1);
    assert_eq!(ed.history.undo_len(), 2);

    // Type "world" rapidly -> 1 more transaction.
    for (i, ch) in "world".chars().enumerate() {
        ed.insert_text_at(&ch.to_string(), t1 + Duration::from_millis(40 * (i as u64 + 1)));
    }
    assert_eq!(ed.buffer.text(), "hello world");
    assert_eq!(ed.history.undo_len(), 3);

    // Undo step-by-step verifies exact text & cursor restoration.
    assert!(ed.undo());
    assert_eq!(ed.buffer.text(), "hello ");
    assert_eq!(ed.selection, Selection::collapsed(6));

    assert!(ed.undo());
    assert_eq!(ed.buffer.text(), "hello");
    assert_eq!(ed.selection, Selection::collapsed(5));

    assert!(ed.undo());
    assert_eq!(ed.buffer.text(), "");
    assert_eq!(ed.selection, Selection::collapsed(0));
    assert!(!ed.undo());

    // Redo all restores everything cleanly.
    assert!(ed.redo());
    assert_eq!(ed.buffer.text(), "hello");
    assert!(ed.redo());
    assert_eq!(ed.buffer.text(), "hello ");
    assert!(ed.redo());
    assert_eq!(ed.buffer.text(), "hello world");
    assert_eq!(ed.selection, Selection::collapsed(11));
    assert!(!ed.redo());
}

#[test]
fn dirty_state_tracks_saved_revision_across_undo_redo() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.md");

    let mut ed = EditorCore::from_str("# Title\n");
    assert!(!ed.is_dirty());

    ed.move_doc_end(false);
    ed.insert_text("Body");
    assert!(ed.is_dirty());

    ed.save_to_file(Some(path.clone())).unwrap();
    assert!(!ed.is_dirty());

    // Editing after save marks dirty.
    ed.insert_text("!");
    assert!(ed.is_dirty());

    // Undoing back to the saved revision clears dirty!
    assert!(ed.undo());
    assert!(!ed.is_dirty());
    assert_eq!(ed.buffer.text(), "# Title\nBody");

    // Undoing past saved revision marks dirty again.
    assert!(ed.undo());
    assert!(ed.is_dirty());

    // Redoing back to saved revision clears dirty again.
    assert!(ed.redo());
    assert!(!ed.is_dirty());

    // Reload from disk matches.
    let mut ed2 = EditorCore::new();
    ed2.load_from_file(&path).unwrap();
    assert_eq!(ed2.buffer.text(), "# Title\nBody");
    assert!(!ed2.is_dirty());
}

#[test]
fn formatting_commands_and_undo_work_cleanly() {
    let mut ed = EditorCore::from_str("hello world");
    ed.selection = Selection::new(0, 5);

    // Bold toggle on -> off -> undo
    ed.toggle_bold();
    assert_eq!(ed.buffer.text(), "**hello** world");
    assert_eq!(ed.selection, Selection::new(2, 7));

    ed.toggle_bold();
    assert_eq!(ed.buffer.text(), "hello world");
    assert_eq!(ed.selection, Selection::new(0, 5));

    assert!(ed.undo());
    assert_eq!(ed.buffer.text(), "**hello** world");

    // Headings H1 -> H2 -> toggle off H2
    let mut h = EditorCore::from_str("Section");
    h.move_doc_end(false);
    h.set_heading_level(1);
    assert_eq!(h.buffer.text(), "# Section");
    h.set_heading_level(2);
    assert_eq!(h.buffer.text(), "## Section");
    h.set_heading_level(2);
    assert_eq!(h.buffer.text(), "Section");
    assert!(h.undo());
    assert_eq!(h.buffer.text(), "## Section");

    // Task checkbox click toggle & undo
    let mut t = EditorCore::from_str("- [ ] Buy milk");
    assert!(t.toggle_task_checkbox_at(2));
    assert_eq!(t.buffer.text(), "- [x] Buy milk");
    assert!(t.undo());
    assert_eq!(t.buffer.text(), "- [ ] Buy milk");
}

#[test]
fn smart_enter_continues_and_exits_lists_and_quotes() {
    let mut ed = EditorCore::from_str("1. First item");
    ed.move_doc_end(false);
    ed.insert_newline_smart();
    assert_eq!(ed.buffer.text(), "1. First item\n2. ");

    // Pressing Enter again on empty `2. ` exits the ordered list!
    ed.insert_newline_smart();
    assert_eq!(ed.buffer.text(), "1. First item\n");

    // Task list continuation always creates an unchecked box.
    let mut task = EditorCore::from_str("- [x] Done item");
    task.move_doc_end(false);
    task.insert_newline_smart();
    assert_eq!(task.buffer.text(), "- [x] Done item\n- [ ] ");

    // Blockquote continuation.
    let mut bq = EditorCore::from_str("> Quote line");
    bq.move_doc_end(false);
    bq.insert_newline_smart();
    assert_eq!(bq.buffer.text(), "> Quote line\n> ");

    // Reflowed paragraph Enter inserts a blank-line paragraph break (`\n\n`).
    let mut para = EditorCore::from_str("Hello world");
    para.move_doc_end(false);
    para.insert_newline_smart();
    assert_eq!(para.buffer.text(), "Hello world\n\n");
    assert!(para.undo());
    assert_eq!(para.buffer.text(), "Hello world");

    // Enter on a continuation line of a multi-line bullet starts the next bullet item.
    let mut multi_bullet = EditorCore::from_str("- First line\n  continuation");
    multi_bullet.move_doc_end(false);
    multi_bullet.insert_newline_smart();
    assert_eq!(
        multi_bullet.buffer.text(),
        "- First line\n  continuation\n- "
    );

    // Shift+Enter inserts a CommonMark backslash hard break (`\\\n`) in paragraphs,
    // list items (preserving continuation indent), and blockquotes (preserving `> `).
    let mut hb_para = EditorCore::from_str("Line one");
    hb_para.move_doc_end(false);
    hb_para.insert_hard_break();
    assert_eq!(hb_para.buffer.text(), "Line one\\\n");

    let mut hb_bullet = EditorCore::from_str("- Item line");
    hb_bullet.move_doc_end(false);
    hb_bullet.insert_hard_break();
    assert_eq!(hb_bullet.buffer.text(), "- Item line\\\n  ");

    let mut hb_quote = EditorCore::from_str("> Quote line");
    hb_quote.move_doc_end(false);
    hb_quote.insert_hard_break();
    assert_eq!(hb_quote.buffer.text(), "> Quote line\\\n> ");
}

#[test]
fn find_and_replace_all_is_single_undoable_transaction() {
    let mut ed = EditorCore::from_str("Foo bar foo baz FOO");
    ed.set_find_query("foo");
    assert_eq!(ed.find_matches.len(), 3);

    let replaced = ed.replace_all("qux");
    assert_eq!(replaced, 3);
    assert_eq!(ed.buffer.text(), "qux bar qux baz qux");

    assert!(ed.undo());
    assert_eq!(ed.buffer.text(), "Foo bar foo baz FOO");
    assert!(ed.redo());
    assert_eq!(ed.buffer.text(), "qux bar qux baz qux");
}

#[test]
fn loading_new_document_always_advances_buffer_version() {
    let mut ed = EditorCore::from_str("# First Document\n");
    let v0 = ed.buffer.version();
    ed.load_str("# Untitled\n\n", None);
    let v1 = ed.buffer.version();
    assert_ne!(v0, v1, "load_str must produce a distinct buffer version");

    ed.load_str("# Another\n", None);
    let v2 = ed.buffer.version();
    assert_ne!(v1, v2);
}

#[test]
fn randomized_undo_redo_invariant_stress_test() {
    // Deterministic PRNG (xorshift64) so test is 100% reproducible.
    let mut seed: u64 = 0xDEAD_BEEF_CAFE_BABE;
    let mut next_u64 = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    let initial = "# Initial Document\n\nSome **bold** and $x^2$ text.\n";
    let mut ed = EditorCore::from_str(initial).with_coalesce_window(Duration::from_millis(100));
    let mut clock = Instant::now();

    for _ in 0..250 {
        // Advance clock randomly between 10ms and 600ms to exercise both coalesced and non-coalesced paths.
        clock += Duration::from_millis(10 + (next_u64() % 600));
        let op = next_u64() % 10;
        let len = ed.buffer.len_bytes();
        match op {
            0..=3 => {
                let samples = ["a", " ", "é", "∑", "\n", "hello", "**", "$x$"];
                let s = samples[(next_u64() as usize) % samples.len()];
                ed.insert_text_at(s, clock);
            }
            4 => ed.backspace_at(clock),
            5 => ed.delete_forward_at(clock),
            6 => {
                let pos = if len == 0 { 0 } else { (next_u64() as usize) % (len + 1) };
                ed.move_to(pos, false);
            }
            7 => {
                let pos = if len == 0 { 0 } else { (next_u64() as usize) % (len + 1) };
                ed.move_to(pos, true);
            }
            8 => ed.toggle_bold(),
            _ => ed.set_heading_level((next_u64() % 4) as u8),
        }
        // Invariant: selection is always within bounds and on valid UTF-8 char boundaries.
        assert!(ed.buffer.is_char_boundary(ed.selection.anchor));
        assert!(ed.buffer.is_char_boundary(ed.selection.head));
    }

    let final_text = ed.buffer.text();
    let final_sel = ed.selection;

    // Undo everything back to the exact initial document.
    let mut undo_steps = 0;
    while ed.undo() {
        undo_steps += 1;
        assert!(ed.buffer.is_char_boundary(ed.selection.anchor));
        assert!(ed.buffer.is_char_boundary(ed.selection.head));
    }
    assert!(undo_steps > 0);
    assert_eq!(ed.buffer.text(), initial);

    // Redo everything back to the exact final document and selection.
    let mut redo_steps = 0;
    while ed.redo() {
        redo_steps += 1;
    }
    assert_eq!(redo_steps, undo_steps);
    assert_eq!(ed.buffer.text(), final_text);
    assert_eq!(ed.selection, final_sel);
}
