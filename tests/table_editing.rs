use std::time::Instant;

use mark::editor::{DocumentBuffer, EditKind, EditorCore};
use mark::markdown::{
    TableAlignment, TableNavOutcome, compute_column_widths, delete_column_grid, delete_row_grid,
    delete_table_grid, enter_next_row, format_table_grid, insert_column_right_grid,
    insert_row_below_grid, locate_in_table, match_br_tag, parse_markdown, project_table_cell,
    sanitize_table_cell_input, set_column_alignment_grid, split_gfm_row_cells, tab_next_cell,
    tab_prev_cell, trailing_br_tag_len,
};

#[test]
fn parses_table_grid_with_escaped_pipes_inline_code_and_empty_cells() {
    let md = "\
| Key | Expression | Notes |
| :--- | :---: | ---: |
| a\\|b | `x | y` |   |
| **bold** | [link](https://example.com) | end |
";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);

    let key_pos = md.find("a\\|b").unwrap();
    let (grid, loc) = locate_in_table(&buf, &parsed, key_pos).expect("should locate in table");
    assert_eq!(loc.row, 1);
    assert_eq!(loc.col, 0);
    assert_eq!(loc.row_count, 3);
    assert_eq!(loc.col_count, 3);
    assert_eq!(loc.col_alignment, TableAlignment::Left);
    assert_eq!(grid.rows[1].cells[0].raw_text, "a\\|b");
    assert_eq!(grid.rows[1].cells[1].raw_text, "`x | y`");
    assert_eq!(grid.rows[1].cells[2].raw_text, "");

    // Empty padded cell `|   |` places insertion cursor between padding spaces.
    let empty_cell = &grid.rows[1].cells[2];
    assert_eq!(empty_cell.content_range.start, empty_cell.content_range.end);
    assert_eq!(empty_cell.content_range.start, empty_cell.raw_range.start + 1);

    // Inline code with pipe stays inside one cell.
    let cells = split_gfm_row_cells("| `a | b` | c\\|d |", 0);
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].raw_text, "`a | b`");
    assert_eq!(cells[1].raw_text, "c\\|d");
}

#[test]
fn tab_and_enter_navigation_appends_and_exits_empty_rows() {
    let md = "\
| H1 | H2 |
| --- | --- |
| A | B |
";
    let mut ed = EditorCore::from_str(md);
    let parsed = parse_markdown(&ed.buffer);

    // Start in cell (0, 0) (`H1`), Tab -> (0, 1) (`H2`).
    let h1_pos = md.find("H1").unwrap();
    let (grid, loc) = locate_in_table(&ed.buffer, &parsed, h1_pos).unwrap();
    let TableNavOutcome::Move(sel) = tab_next_cell(&grid, &loc) else {
        panic!("expected Move to (0, 1)");
    };
    let (_, loc2) = locate_in_table(&ed.buffer, &parsed, sel.head).unwrap();
    assert_eq!((loc2.row, loc2.col), (0, 1));

    // Shift+Tab from (0, 1) -> (0, 0).
    let prev = tab_prev_cell(&grid, &loc2).unwrap();
    let (_, loc_back) = locate_in_table(&ed.buffer, &parsed, prev.head).unwrap();
    assert_eq!((loc_back.row, loc_back.col), (0, 0));

    // Tab on the very last cell (1, 1) (`B`) appends a new empty row and focuses (2, 0).
    let b_pos = md.find(" B ").unwrap() + 1;
    let (grid, loc_b) = locate_in_table(&ed.buffer, &parsed, b_pos).unwrap();
    assert_eq!((loc_b.row, loc_b.col), (1, 1));
    let TableNavOutcome::Edit(edit) = tab_next_cell(&grid, &loc_b) else {
        panic!("expected Edit appending row");
    };
    ed.apply_edits_at(
        vec![(edit.range, edit.new_text)],
        edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed2 = parse_markdown(&ed.buffer);
    let (grid2, loc_new) = locate_in_table(&ed.buffer, &parsed2, ed.selection.head).unwrap();
    assert_eq!(loc_new.row_count, 3);
    assert_eq!((loc_new.row, loc_new.col), (2, 0));

    // Pressing Enter on that empty trailing row removes it and exits to a paragraph below.
    let TableNavOutcome::Edit(exit_edit) = enter_next_row(&ed.buffer, &grid2, &loc_new) else {
        panic!("expected Edit exiting empty trailing row");
    };
    ed.apply_edits_at(
        vec![(exit_edit.range, exit_edit.new_text)],
        exit_edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed3 = parse_markdown(&ed.buffer);
    assert!(locate_in_table(&ed.buffer, &parsed3, ed.selection.head).is_none());
    assert!(ed.buffer.text().ends_with("\n\n"));
}

#[test]
fn structural_table_edits_are_atomic_and_undoable() {
    let initial = "\
| Name | Value |
| --- | --- |
| Alpha | 1 |
";
    let mut ed = EditorCore::from_str(initial);

    // 1. Insert column right after col 0 -> 3 columns, caret in (1, 1).
    let parsed = parse_markdown(&ed.buffer);
    let alpha = ed.buffer.text().find("Alpha").unwrap();
    let (grid, loc) = locate_in_table(&ed.buffer, &parsed, alpha).unwrap();
    let edit = insert_column_right_grid(&grid, loc.row, loc.col);
    ed.apply_edits_at(
        vec![(edit.range, edit.new_text)],
        edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed = parse_markdown(&ed.buffer);
    let (grid, loc) = locate_in_table(&ed.buffer, &parsed, ed.selection.head).unwrap();
    assert_eq!(loc.col_count, 3);
    assert_eq!((loc.row, loc.col), (1, 1));

    // 2. Align center on col 1.
    let edit = set_column_alignment_grid(&grid, loc.row, loc.col, TableAlignment::Center);
    ed.apply_edits_at(
        vec![(edit.range, edit.new_text)],
        edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed = parse_markdown(&ed.buffer);
    let (grid, loc) = locate_in_table(&ed.buffer, &parsed, ed.selection.head).unwrap();
    assert_eq!(loc.col_alignment, TableAlignment::Center);

    // 3. Insert row below -> 3 rows total.
    let edit = insert_row_below_grid(&grid, loc.row, loc.col);
    ed.apply_edits_at(
        vec![(edit.range, edit.new_text)],
        edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed = parse_markdown(&ed.buffer);
    let (grid, loc) = locate_in_table(&ed.buffer, &parsed, ed.selection.head).unwrap();
    assert_eq!(loc.row_count, 3);
    assert_eq!(loc.row, 2);

    // 4. Delete row 2 -> back to 2 rows.
    let edit = delete_row_grid(&grid, loc.row, loc.col).unwrap();
    ed.apply_edits_at(
        vec![(edit.range, edit.new_text)],
        edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed = parse_markdown(&ed.buffer);
    let (grid, loc) = locate_in_table(&ed.buffer, &parsed, ed.selection.head).unwrap();
    assert_eq!(loc.row_count, 2);

    // 5. Delete column 1 -> back to 2 columns.
    let edit = delete_column_grid(&grid, loc.row, loc.col).unwrap();
    ed.apply_edits_at(
        vec![(edit.range, edit.new_text)],
        edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed = parse_markdown(&ed.buffer);
    let (grid, loc) = locate_in_table(&ed.buffer, &parsed, ed.selection.head).unwrap();
    assert_eq!(loc.col_count, 2);

    // 6. Format and then Delete entire table, then unwind all 7 edits back to exact initial text!
    let fmt_edit = format_table_grid(&grid, loc.row, loc.col);
    ed.apply_edits_at(
        vec![(fmt_edit.range, fmt_edit.new_text)],
        fmt_edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    let parsed = parse_markdown(&ed.buffer);
    let (grid, _) = locate_in_table(&ed.buffer, &parsed, ed.selection.head).unwrap();
    let del_edit = delete_table_grid(&ed.buffer, &grid);
    ed.apply_edits_at(
        vec![(del_edit.range, del_edit.new_text)],
        del_edit.selection,
        EditKind::Formatting,
        Instant::now(),
    );
    assert!(ed.buffer.text().trim().is_empty());

    while ed.undo() {}
    assert_eq!(ed.buffer.text(), initial);
}

#[test]
fn cell_br_splitting_and_contextual_reveal_and_sanitization() {
    let md = "| **Bold** `<br>`<br>Second [Link](https://example.com) | B |\n| --- | --- |\n| x | y |\n";
    let buf = DocumentBuffer::from_str(md);
    let parsed = parse_markdown(&buf);
    let (grid, _) = locate_in_table(&buf, &parsed, 2).unwrap();
    let cell = &grid.rows[0].cells[0];
    let inlines = parsed.inlines_in(cell.content_range.clone());

    // Unfocused: splits on real `<br>` (ignoring `` `<br>` `` inside code), hides `<br>` and `**`.
    let unfocused = project_table_cell(
        &cell.raw_text,
        cell.content_range.start,
        &inlines,
        9999..9999,
        |_| None,
    );
    assert_eq!(unfocused.len(), 2);
    assert_eq!(unfocused[0].display_text, "Bold <br>");
    assert_eq!(unfocused[1].display_text, "Second Link");
    assert_eq!(unfocused[1].links.len(), 1);
    assert_eq!(unfocused[1].links[0].url, "https://example.com");

    // Focused inside the real `<br>` tag -> reveals `<br>` in syntax_marker style!
    let br_pos = md.find("`<br>`<br>").unwrap() + 7;
    let focused = project_table_cell(
        &cell.raw_text,
        cell.content_range.start,
        &inlines,
        br_pos..br_pos,
        |_| None,
    );
    assert_eq!(focused[0].display_text, "Bold <br><br>");
    assert!(focused[0].runs.last().is_some_and(|r| r.style.syntax_marker));

    // Sanitization & `<br>` tag helpers.
    assert_eq!(sanitize_table_cell_input("a|b"), "a\\|b");
    assert_eq!(sanitize_table_cell_input("a\\|b"), "a\\|b");
    assert_eq!(sanitize_table_cell_input("line1\nline2"), "line1<br>line2");
    assert_eq!(match_br_tag("<br>rest"), Some(4));
    assert_eq!(match_br_tag("<BR />rest"), Some(6));
    assert_eq!(trailing_br_tag_len("hello<br/>"), Some(5));
    assert_eq!(trailing_br_tag_len("hello"), None);
}

#[test]
fn content_weighted_column_widths_respect_bounds_and_sum_to_total() {
    let widths = compute_column_widths(&[16.0, 120.0, 560.0], 780.0, 12.0);
    assert_eq!(widths.len(), 3);
    let sum: f32 = widths.iter().sum();
    assert!((sum - 780.0).abs() < 0.5, "expected sum ~780, got {sum}");
    assert!(widths[0] >= 64.0 && widths[0] < 100.0);
    assert!(widths[2] > widths[1] && widths[1] > widths[0]);

    // Many columns still fit cleanly without overflowing total_width.
    let many = compute_column_widths(&[200.0; 10], 700.0, 12.0);
    let many_sum: f32 = many.iter().sum();
    assert!((many_sum - 700.0).abs() < 0.5);
}
