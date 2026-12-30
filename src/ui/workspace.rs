use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, BoxShadow, ClipboardItem, Context, CursorStyle, Decorations, DragMoveEvent,
    EntityInputHandler, ExternalPaths, FocusHandle, Focusable, FontWeight, HitboxBehavior, Hsla,
    KeyBinding, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, ResizeEdge, ScrollDelta, ScrollEvent, SharedString, Size, Task, UTF16Selection,
    Window, WindowControlArea, actions, canvas, div, img, point, prelude::*, px, rgb,
    transparent_black, white,
};

use crate::diagram::{MermaidCache, MermaidCacheKey};
use crate::editor::{
    CloseTabOutcome, DiskPollEvent, EditKind, EditorCore, ExternalChange, Selection, TabManager,
};
use crate::export::{
    DocxExportOptions, DocxMathMode, PdfExportOptions, export_markdown_to_docx_file,
    export_markdown_to_pdf_file,
};
use crate::git::{GitChangeKind, diff_lines, format_previous_preview, load_git_head_text};
use crate::lint::{LintSeverity, lint_markdown_str};
use crate::markdown::{
    InlineKind, ResolvedLink, TableAlignment, TableEdit, TableGrid, TableLocation, TableNavOutcome,
    cell_selection, delete_column_grid, delete_row_grid, delete_table_grid, enter_next_row,
    find_table_block_at, format_table_grid, hover_preview_label, insert_column_right_grid,
    insert_row_below_grid, locate_in_table, match_br_tag, resolve_link, sanitize_table_cell_input,
    set_column_alignment_grid, tab_next_cell, tab_prev_cell, trailing_br_tag_len,
};
use crate::math::{MathCache, MathCacheKey, MathEngine, MathRenderOptions};

use super::editor_element::{
    GpuiMathImage, HoveredGitGutter, LayoutSnapshot, MarkdownEditorElement, TableAction,
};
use super::fonts::{MONO_FONT, PROSE_FONT};
use super::icon::titlebar_icon_image;
use super::theme::{Theme, ThemeMode};

actions!(
    mark_editor,
    [
        Undo,
        Redo,
        Backspace,
        Delete,
        DeleteWordBackward,
        DeleteWordForward,
        Enter,
        InsertHardBreak,
        Tab,
        ShiftTab,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        PageUp,
        PageDown,
        SelectAll,
        Copy,
        Cut,
        Paste,
        ToggleBold,
        ToggleItalic,
        ToggleStrike,
        ToggleInlineCode,
        ToggleInlineMath,
        InsertLink,
        InsertCodeBlock,
        InsertMathBlock,
        InsertMermaid,
        InsertTable,
        InsertHr,
        InsertToc,
        InsertFrontMatter,
        Heading1,
        Heading2,
        Heading3,
        Heading4,
        Heading5,
        Heading6,
        Paragraph,
        ToggleBlockquote,
        ToggleBulletList,
        ToggleOrderedList,
        ToggleTaskList,
        NewFile,
        OpenFile,
        SaveFile,
        SaveFileAs,
        ExportPdf,
        ExportPdfWithToc,
        ExportDocx,
        ExportDocxMathImages,
        CloseTab,
        NextTab,
        PrevTab,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9,
        ToggleTheme,
        ToggleOutline,
        ToggleFind,
        FindNext,
        FindPrev,
        NextDiagnostic,
        PrevDiagnostic,
        NextGitChange,
        PrevGitChange,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        Escape,
        Quit,
    ]
);

#[cfg(target_os = "macos")]
macro_rules! primary {
    ($rest:literal) => {
        concat!("cmd-", $rest)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! primary {
    ($rest:literal) => {
        concat!("ctrl-", $rest)
    };
}

/// Builds the full default keymap for Mark (`cmd-*` on macOS, `ctrl-*` on Linux/Windows).
pub fn default_key_bindings() -> Vec<KeyBinding> {
    vec![
        // Undo / Redo
        KeyBinding::new(primary!("z"), Undo, None),
        KeyBinding::new(primary!("shift-z"), Redo, None),
        KeyBinding::new(primary!("y"), Redo, None),
        // Basic editing
        KeyBinding::new("backspace", Backspace, None),
        KeyBinding::new("delete", Delete, None),
        KeyBinding::new("ctrl-backspace", DeleteWordBackward, None),
        KeyBinding::new("alt-backspace", DeleteWordBackward, None),
        KeyBinding::new("ctrl-delete", DeleteWordForward, None),
        KeyBinding::new("alt-delete", DeleteWordForward, None),
        KeyBinding::new("enter", Enter, None),
        KeyBinding::new("shift-enter", InsertHardBreak, None),
        KeyBinding::new("tab", Tab, None),
        KeyBinding::new("shift-tab", ShiftTab, None),
        KeyBinding::new("escape", Escape, None),
        // Cursor & selection movement
        KeyBinding::new("left", Left, None),
        KeyBinding::new("right", Right, None),
        KeyBinding::new("up", Up, None),
        KeyBinding::new("down", Down, None),
        KeyBinding::new("shift-left", SelectLeft, None),
        KeyBinding::new("shift-right", SelectRight, None),
        KeyBinding::new("shift-up", SelectUp, None),
        KeyBinding::new("shift-down", SelectDown, None),
        KeyBinding::new("ctrl-left", WordLeft, None),
        KeyBinding::new("ctrl-right", WordRight, None),
        KeyBinding::new("alt-left", WordLeft, None),
        KeyBinding::new("alt-right", WordRight, None),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, None),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, None),
        KeyBinding::new("alt-shift-left", SelectWordLeft, None),
        KeyBinding::new("alt-shift-right", SelectWordRight, None),
        KeyBinding::new("home", Home, None),
        KeyBinding::new("end", End, None),
        KeyBinding::new("shift-home", SelectHome, None),
        KeyBinding::new("shift-end", SelectEnd, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-left", Home, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-right", End, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-left", SelectHome, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-right", SelectEnd, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-up", DocStart, None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-down", DocEnd, None),
        KeyBinding::new(primary!("home"), DocStart, None),
        KeyBinding::new(primary!("end"), DocEnd, None),
        KeyBinding::new("pageup", PageUp, None),
        KeyBinding::new("pagedown", PageDown, None),
        KeyBinding::new(primary!("a"), SelectAll, None),
        // Clipboard
        KeyBinding::new(primary!("c"), Copy, None),
        KeyBinding::new(primary!("x"), Cut, None),
        KeyBinding::new(primary!("v"), Paste, None),
        // Markdown & Math formatting
        KeyBinding::new(primary!("b"), ToggleBold, None),
        KeyBinding::new(primary!("i"), ToggleItalic, None),
        KeyBinding::new(primary!("shift-x"), ToggleStrike, None),
        KeyBinding::new(primary!("`"), ToggleInlineCode, None),
        KeyBinding::new(primary!("m"), ToggleInlineMath, None),
        KeyBinding::new(primary!("shift-m"), InsertMathBlock, None),
        KeyBinding::new(primary!("k"), InsertLink, None),
        KeyBinding::new(primary!("shift-k"), InsertCodeBlock, None),
        KeyBinding::new(primary!("shift-g"), InsertMermaid, None),
        KeyBinding::new(primary!("shift-t"), InsertTable, None),
        KeyBinding::new(primary!("1"), Heading1, None),
        KeyBinding::new(primary!("2"), Heading2, None),
        KeyBinding::new(primary!("3"), Heading3, None),
        KeyBinding::new(primary!("4"), Heading4, None),
        KeyBinding::new(primary!("5"), Heading5, None),
        KeyBinding::new(primary!("6"), Heading6, None),
        KeyBinding::new(primary!("0"), Paragraph, None),
        KeyBinding::new(primary!("shift-q"), ToggleBlockquote, None),
        KeyBinding::new(primary!("shift-u"), ToggleBulletList, None),
        KeyBinding::new(primary!("shift-l"), ToggleOrderedList, None),
        KeyBinding::new(primary!("shift-c"), ToggleTaskList, None),
        // Tabs & Files
        KeyBinding::new(primary!("n"), NewFile, None),
        KeyBinding::new(primary!("t"), NewFile, None),
        KeyBinding::new(primary!("w"), CloseTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("ctrl-pagedown", NextTab, None),
        KeyBinding::new("ctrl-pageup", PrevTab, None),
        KeyBinding::new("alt-1", SelectTab1, None),
        KeyBinding::new("alt-2", SelectTab2, None),
        KeyBinding::new("alt-3", SelectTab3, None),
        KeyBinding::new("alt-4", SelectTab4, None),
        KeyBinding::new("alt-5", SelectTab5, None),
        KeyBinding::new("alt-6", SelectTab6, None),
        KeyBinding::new("alt-7", SelectTab7, None),
        KeyBinding::new("alt-8", SelectTab8, None),
        KeyBinding::new("alt-9", SelectTab9, None),
        KeyBinding::new(primary!("o"), OpenFile, None),
        KeyBinding::new(primary!("s"), SaveFile, None),
        KeyBinding::new(primary!("shift-s"), SaveFileAs, None),
        KeyBinding::new(primary!("shift-e"), ExportPdf, None),
        KeyBinding::new(primary!("alt-e"), ExportPdfWithToc, None),
        KeyBinding::new(primary!("alt-shift-e"), ExportDocx, None),
        // Workspace UI
        KeyBinding::new(primary!("shift-d"), ToggleTheme, None),
        KeyBinding::new(primary!("\\"), ToggleOutline, None),
        KeyBinding::new(primary!("f"), ToggleFind, None),
        KeyBinding::new("f3", FindNext, None),
        KeyBinding::new("shift-f3", FindPrev, None),
        KeyBinding::new("f7", NextGitChange, None),
        KeyBinding::new("shift-f7", PrevGitChange, None),
        KeyBinding::new("f8", NextDiagnostic, None),
        KeyBinding::new("shift-f8", PrevDiagnostic, None),
        KeyBinding::new(primary!("="), ZoomIn, None),
        KeyBinding::new(primary!("-"), ZoomOut, None),
        KeyBinding::new(primary!("shift-0"), ZoomReset, None),
        KeyBinding::new(primary!("q"), Quit, None),
    ]
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(default_key_bindings());
}

/// Visual emphasis level for status bar feedback messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMessage {
    pub text: String,
    pub tone: StatusTone,
}

impl StatusMessage {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: StatusTone::Info,
        }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: StatusTone::Warning,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: StatusTone::Error,
        }
    }
}

fn primary_link_modifier_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

/// Resolves an absolute starting directory for native Open / Save / Export file dialogs:
/// 1. Parent directory of `active_file` (resolved to an absolute path even for relative CLI paths
///    such as `mark README.md` or `mark docs/guide.md`).
/// 2. Otherwise `fallback_dir` (typically `std::env::current_dir()`).
pub fn dialog_starting_dir(active_file: Option<&Path>, fallback_dir: Option<&Path>) -> PathBuf {
    let fallback = fallback_dir
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));

    if let Some(file_path) = active_file {
        let abs_file = if file_path.is_absolute() {
            file_path.to_path_buf()
        } else {
            fallback.join(file_path)
        };
        let resolved_file = abs_file.canonicalize().unwrap_or(abs_file);
        if let Some(parent) = resolved_file.parent()
            && !parent.as_os_str().is_empty()
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
    }

    fallback.canonicalize().unwrap_or(fallback)
}

/// Drag payload carried by GPUI while reordering a document tab in the tab bar.
#[derive(Clone)]
struct DraggedTab {
    tab_id: u64,
    label: String,
    is_dirty: bool,
    has_ext_change: bool,
    theme: Theme,
}

/// Floating ghost pill rendered under the cursor while dragging a tab.
struct TabDragPreview {
    tab: DraggedTab,
}

impl Render for TabDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.tab.theme;
        div()
            .h(px(28.0))
            .max_w(px(210.0))
            .px_2p5()
            .rounded(px(6.0))
            .bg(theme.bg)
            .opacity(0.92)
            .border_1()
            .border_color(theme.border)
            .shadow(vec![
                BoxShadow::new(
                    px(0.0),
                    px(2.0),
                    Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 0.0,
                        a: 0.22,
                    },
                )
                .blur_radius(px(8.0)),
            ])
            .flex()
            .flex_row()
            .items_center()
            .gap_1p5()
            .font_family(SharedString::from(PROSE_FONT))
            .when(self.tab.is_dirty && !self.tab.has_ext_change, |d| {
                d.child(
                    div()
                        .size(px(6.0))
                        .flex_shrink_0()
                        .rounded(px(3.0))
                        .bg(theme.accent),
                )
            })
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.heading)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(self.tab.label.clone()),
            )
            .when(self.tab.has_ext_change, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.math_error)
                        .child("!"),
                )
            })
    }
}

/// Live drag-reorder tracking state inside `MarkWorkspace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TabDragState {
    dragged_tab_id: u64,
    target_slot: Option<usize>,
}

pub struct MarkWorkspace {
    pub tabs: TabManager,
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub base_font_size: f32,
    pub show_outline: bool,
    pub show_find_bar: bool,
    pub show_pdf_menu: bool,
    pub is_selecting: bool,
    pub scrollbar_hovered: bool,
    /// When dragging the vertical scrollbar thumb, stores the pointer's Y offset
    /// relative to the thumb's top edge so dragging is smooth without jumping.
    pub scrollbar_drag: Option<f32>,
    /// Active tab drag-and-drop reorder state (source tab ID + current insertion slot).
    tab_drag: Option<TabDragState>,
    /// Link currently hovered while Ctrl/Cmd is held, paired with its cached status preview.
    pub hovered_link: Option<(String, StatusMessage)>,
    /// When true, the currently focused GFM table displays raw pipe Markdown source instead
    /// of the in-grid WYSIWYG editor (resets automatically when cursor leaves the table).
    pub table_source_mode: bool,
    /// Table toolbar button currently hovered by the pointer.
    pub hovered_table_action: Option<TableAction>,
    /// Git revision gutter marker currently hovered by the pointer (for passive previous-content preview).
    pub hovered_git_gutter: Option<HoveredGitGutter>,
    last_mouse_position: Option<Point<Pixels>>,
    link_modifier_held: bool,
    /// Deferred target byte offset to scroll into view on the next `prepaint` (e.g. after
    /// opening or switching tabs via a `file.md#section` link).
    pub pending_jump_byte: Option<usize>,
    /// Preserved horizontal X coordinate across consecutive visual `Up` / `Down` moves.
    preferred_visual_x: Option<Pixels>,
    last_click_time: Option<Instant>,
    click_count: u8,
    pub layout_snapshot: LayoutSnapshot,
    pub math_cache: MathCache,
    pub ui_math_images: HashMap<MathCacheKey, GpuiMathImage>,
    pub mermaid_cache: MermaidCache,
    pub ui_mermaid_images: HashMap<MermaidCacheKey, GpuiMathImage>,
    pub status_message: Option<StatusMessage>,
    /// Active debounced background diagnostic lint task (dropped/cancelled on new edits).
    diagnostics_task: Option<Task<()>>,
    /// Active background task fetching committed `HEAD` text via `git show`.
    git_head_task: Option<Task<()>>,
    /// Active debounced background task diffing the live buffer against cached `HEAD` text.
    git_diff_task: Option<Task<()>>,
}

impl MarkWorkspace {
    pub fn new(
        initial_text: &str,
        file_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::from_documents(vec![(initial_text.to_string(), file_path)], window, cx)
    }

    pub fn from_documents(
        docs: Vec<(String, Option<PathBuf>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Check open files immediately whenever the user Alt-Tabs back to Mark.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.poll_external_changes(cx);
                this.schedule_git_refresh(cx);
            }
        })
        .detach();

        // Lightweight periodic poll (every 1.5s) for live side-by-side file changes.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                let still_alive = this
                    .update(cx, |ws, cx| {
                        ws.poll_external_changes(cx);
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        })
        .detach();

        let mut ws = Self {
            tabs: TabManager::from_documents(docs),
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Light,
            base_font_size: 16.0,
            show_outline: true,
            show_find_bar: false,
            show_pdf_menu: false,
            is_selecting: false,
            scrollbar_hovered: false,
            scrollbar_drag: None,
            tab_drag: None,
            hovered_link: None,
            table_source_mode: false,
            hovered_table_action: None,
            hovered_git_gutter: None,
            last_mouse_position: None,
            link_modifier_held: false,
            pending_jump_byte: None,
            preferred_visual_x: None,
            last_click_time: None,
            click_count: 0,
            layout_snapshot: LayoutSnapshot::default(),
            math_cache: MathCache::default(),
            ui_math_images: HashMap::new(),
            mermaid_cache: MermaidCache::default(),
            ui_mermaid_images: HashMap::new(),
            status_message: None,
            diagnostics_task: None,
            git_head_task: None,
            git_diff_task: None,
        };
        ws.schedule_diagnostics(true, cx);
        ws.schedule_git_refresh(cx);
        ws
    }

    /// Runs Mark's full document linter off the UI thread for the active tab (debounced
    /// during typing, immediate on open/tab-switch/reload) to drive scrollbar error hints
    /// and status-bar error navigation.
    fn schedule_diagnostics(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let tab = self.tabs.active();
        let tab_id = tab.id;
        let version = tab.editor.buffer.version();
        if tab.diagnostics_version == Some(version) {
            return;
        }
        let text = tab.editor.buffer.text();
        let file_path = tab.editor.file_path.clone().unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("untitled.md")
        });

        let task = cx.spawn(async move |this, cx| {
            if !immediate {
                cx.background_executor()
                    .timer(Duration::from_millis(280))
                    .await;
            }
            let diags = cx
                .background_executor()
                .spawn(async move { lint_markdown_str(&text, &file_path) })
                .await;

            let _ = this.update(cx, |ws, cx| {
                if let Some((_, tab)) = ws.tabs.find_by_id_mut(tab_id)
                    && tab.editor.buffer.version() == version
                {
                    tab.diagnostics = diags;
                    tab.diagnostics_version = Some(version);
                    cx.notify();
                }
            });
        });
        self.diagnostics_task = Some(task);
    }

    /// Fetches the committed `HEAD` text of the active tab off the UI thread via `git show`
    /// and updates its uncommitted diff hunks. Silently clears Git indicators for untitled,
    /// untracked/new, or non-repository files.
    fn schedule_git_refresh(&mut self, cx: &mut Context<Self>) {
        let tab = self.tabs.active_mut();
        let tab_id = tab.id;
        let Some(file_path) = tab.editor.file_path.clone() else {
            let had_hunks = !tab.git_hunks.is_empty();
            tab.git_head_text = None;
            tab.git_hunks.clear();
            tab.git_diff_version = None;
            if had_hunks {
                self.hovered_git_gutter = None;
                cx.notify();
            }
            return;
        };
        let version = tab.editor.buffer.version();
        let text = tab.editor.buffer.text();

        let task = cx.spawn(async move |this, cx| {
            let path_for_git = file_path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let head = load_git_head_text(&path_for_git)?;
                    let hunks = diff_lines(&head, &text);
                    Some((Arc::new(head), hunks))
                })
                .await;

            let _ = this.update(cx, |ws, cx| {
                let mut needs_rediff = false;
                let active_id = ws.tabs.active().id;
                if let Some((_, tab)) = ws.tabs.find_by_id_mut(tab_id)
                    && tab.editor.file_path.as_deref() == Some(file_path.as_path())
                {
                    match result {
                        Some((head, hunks)) => {
                            let changed = tab.git_head_text.as_deref() != Some(head.as_ref())
                                || tab.git_hunks != hunks;
                            tab.git_head_text = Some(head);
                            if tab.editor.buffer.version() == version {
                                tab.git_hunks = hunks;
                                tab.git_diff_version = Some(version);
                                if changed {
                                    if tab_id == active_id {
                                        ws.hovered_git_gutter = None;
                                    }
                                    cx.notify();
                                }
                            } else {
                                needs_rediff = tab_id == active_id;
                            }
                        }
                        None => {
                            let had_state =
                                tab.git_head_text.is_some() || !tab.git_hunks.is_empty();
                            tab.git_head_text = None;
                            tab.git_hunks.clear();
                            tab.git_diff_version = None;
                            if had_state {
                                if tab_id == active_id {
                                    ws.hovered_git_gutter = None;
                                }
                                cx.notify();
                            }
                        }
                    }
                }
                if needs_rediff {
                    ws.schedule_git_diff(true, cx);
                }
            });
        });
        self.git_head_task = Some(task);
    }

    /// Re-diffs the active tab's live buffer against its cached `HEAD` text off the UI thread
    /// (debounced during typing) without spawning `git`.
    fn schedule_git_diff(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let tab = self.tabs.active();
        let Some(head) = tab.git_head_text.clone() else {
            return;
        };
        let tab_id = tab.id;
        let version = tab.editor.buffer.version();
        if tab.git_diff_version == Some(version) {
            return;
        }
        let text = tab.editor.buffer.text();

        let task = cx.spawn(async move |this, cx| {
            if !immediate {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
            let hunks = cx
                .background_executor()
                .spawn(async move { diff_lines(&head, &text) })
                .await;

            let _ = this.update(cx, |ws, cx| {
                let active_id = ws.tabs.active().id;
                if let Some((_, tab)) = ws.tabs.find_by_id_mut(tab_id)
                    && tab.editor.buffer.version() == version
                {
                    let changed = tab.git_hunks != hunks;
                    tab.git_hunks = hunks;
                    tab.git_diff_version = Some(version);
                    if changed {
                        if tab_id == active_id {
                            ws.hovered_git_gutter = None;
                        }
                        cx.notify();
                    }
                }
            });
        });
        self.git_diff_task = Some(task);
    }

    fn poll_external_changes(&mut self, cx: &mut Context<Self>) {
        let events = self.tabs.poll_disk_changes();
        if events.is_empty() {
            return;
        }
        let active_id = self.tabs.active().id;
        for ev in events {
            match ev {
                DiskPollEvent::AutoReloaded { tab_id, label } => {
                    if tab_id == active_id {
                        self.status_message =
                            Some(StatusMessage::info(format!("Reloaded {label} from disk")));
                    }
                }
                DiskPollEvent::Conflict { tab_id, label } => {
                    if tab_id == active_id {
                        self.status_message =
                            Some(StatusMessage::warning(format!("{label} changed on disk")));
                    }
                }
                DiskPollEvent::Deleted { tab_id, label } => {
                    if tab_id == active_id {
                        self.status_message = Some(StatusMessage::warning(format!(
                            "{label} was removed from disk"
                        )));
                    }
                }
            }
        }
        self.ensure_parsed();
        self.schedule_diagnostics(true, cx);
        self.schedule_git_refresh(cx);
        cx.notify();
    }

    fn reload_tab_from_disk(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tabs.reload_tab_from_disk(tab_id) {
            Ok(true) => {
                let label = self
                    .tabs
                    .find_by_id(tab_id)
                    .map(|(_, t)| t.tab_label())
                    .unwrap_or_else(|| "file".to_string());
                self.ensure_parsed();
                self.schedule_diagnostics(true, cx);
                self.schedule_git_refresh(cx);
                self.status_message =
                    Some(StatusMessage::info(format!("Reloaded {label} from disk")));
                window.notify_text_input_changed(&self.focus_handle);
                cx.notify();
            }
            Ok(false) => {}
            Err(e) => {
                self.status_message = Some(StatusMessage::error(format!("Reload failed: {e}")));
                cx.notify();
            }
        }
    }

    fn editor(&self) -> &EditorCore {
        &self.tabs.active().editor
    }

    fn editor_mut(&mut self) -> &mut EditorCore {
        &mut self.tabs.active_mut().editor
    }

    pub fn ensure_parsed(&mut self) {
        self.tabs.active_mut().ensure_parsed();
    }

    fn ensure_caret_visible(&mut self) {
        let vp = self.layout_snapshot.viewport_bounds;
        let vh: f32 = vp.size.height.into();
        if vh <= 1.0 {
            return;
        }
        let vp_top: f32 = vp.top().into();
        let vp_bottom: f32 = vp.bottom().into();
        let margin = 48.0;
        let head = self.editor().selection.head;
        let max_scroll = self.layout_snapshot.max_scroll();

        if let Some(caret) = self.layout_snapshot.bounds_for_buffer_offset(head) {
            let ct: f32 = caret.top().into();
            let cb: f32 = caret.bottom().into();
            let scroll = &mut self.tabs.active_mut().scroll_y;
            if ct < vp_top + margin {
                let delta = (vp_top + margin) - ct;
                *scroll = (*scroll - delta).max(0.0);
            } else if cb > vp_bottom - margin {
                let delta = cb - (vp_bottom - margin);
                *scroll = (*scroll + delta).min(max_scroll);
            }
        } else if let Some(doc_y) = self.tabs.active().y_offset_for_byte(head) {
            // Caret moved to an off-screen virtualized block (e.g. Find Next / Ctrl+End).
            let scroll = &mut self.tabs.active_mut().scroll_y;
            *scroll = (doc_y - vh * 0.35).clamp(0.0, max_scroll);
        }
    }

    fn sync_table_source_mode(&mut self) {
        if self.table_source_mode {
            let tab = self.tabs.active();
            if find_table_block_at(&tab.parsed, tab.editor.selection.head).is_none() {
                self.table_source_mode = false;
            }
        }
    }

    fn active_wysiwyg_table(&self) -> Option<(TableGrid, TableLocation)> {
        if self.table_source_mode {
            return None;
        }
        let tab = self.tabs.active();
        locate_in_table(&tab.editor.buffer, &tab.parsed, tab.editor.selection.head)
    }

    fn apply_table_edit(&mut self, edit: TableEdit, window: &Window, cx: &mut Context<Self>) {
        self.editor_mut().apply_edits_at(
            vec![(edit.range, edit.new_text)],
            edit.selection,
            EditKind::Formatting,
            Instant::now(),
        );
        self.after_edit(window, cx);
    }

    fn handle_table_action(
        &mut self,
        action: TableAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_parsed();
        let tab = self.tabs.active();
        let Some((grid, loc)) =
            locate_in_table(&tab.editor.buffer, &tab.parsed, tab.editor.selection.head)
        else {
            return;
        };

        match action {
            TableAction::ToggleSource => {
                self.table_source_mode = !self.table_source_mode;
                self.status_message = Some(StatusMessage::info(if self.table_source_mode {
                    "Table source mode"
                } else {
                    "Table WYSIWYG mode"
                }));
                cx.notify();
            }
            TableAction::InsertRowBelow => {
                let edit = insert_row_below_grid(&grid, loc.row, loc.col);
                self.apply_table_edit(edit, window, cx);
            }
            TableAction::DeleteRow => {
                if let Some(edit) = delete_row_grid(&grid, loc.row, loc.col) {
                    self.apply_table_edit(edit, window, cx);
                }
            }
            TableAction::InsertColumnRight => {
                let edit = insert_column_right_grid(&grid, loc.row, loc.col);
                self.apply_table_edit(edit, window, cx);
            }
            TableAction::DeleteColumn => {
                if let Some(edit) = delete_column_grid(&grid, loc.row, loc.col) {
                    self.apply_table_edit(edit, window, cx);
                }
            }
            TableAction::AlignLeft => {
                let edit = set_column_alignment_grid(&grid, loc.row, loc.col, TableAlignment::Left);
                self.apply_table_edit(edit, window, cx);
            }
            TableAction::AlignCenter => {
                let edit =
                    set_column_alignment_grid(&grid, loc.row, loc.col, TableAlignment::Center);
                self.apply_table_edit(edit, window, cx);
            }
            TableAction::AlignRight => {
                let edit =
                    set_column_alignment_grid(&grid, loc.row, loc.col, TableAlignment::Right);
                self.apply_table_edit(edit, window, cx);
            }
            TableAction::FormatTable => {
                let edit = format_table_grid(&grid, loc.row, loc.col);
                self.apply_table_edit(edit, window, cx);
                self.status_message = Some(StatusMessage::info("Formatted table"));
                cx.notify();
            }
            TableAction::DeleteTable => {
                let edit = delete_table_grid(&self.editor().buffer, &grid);
                self.table_source_mode = false;
                self.apply_table_edit(edit, window, cx);
                self.status_message = Some(StatusMessage::info("Deleted table"));
                cx.notify();
            }
        }
    }

    fn after_edit(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.ensure_parsed();
        self.sync_table_source_mode();
        self.status_message = None;
        self.hovered_link = None;
        self.hovered_git_gutter = None;
        self.preferred_visual_x = None;
        self.ensure_caret_visible();
        self.schedule_diagnostics(false, cx);
        self.schedule_git_diff(false, cx);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn after_selection_move(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.sync_table_source_mode();
        self.preferred_visual_x = None;
        self.ensure_caret_visible();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn after_vertical_move(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.sync_table_source_mode();
        self.ensure_caret_visible();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn after_tab_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_parsed();
        self.is_selecting = false;
        self.scrollbar_drag = None;
        self.tab_drag = None;
        cx.stop_active_drag(window);
        self.scrollbar_hovered = false;
        self.hovered_link = None;
        self.table_source_mode = false;
        self.hovered_table_action = None;
        self.hovered_git_gutter = None;
        self.preferred_visual_x = None;
        self.status_message = None;
        self.schedule_diagnostics(true, cx);
        self.schedule_git_refresh(cx);
        window.focus(&self.focus_handle, cx);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    // --- Actions ---

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_mut().undo() {
            self.after_edit(window, cx);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_mut().redo() {
            self.after_edit(window, cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_find_bar {
            let mut q = self.editor().find_query.clone();
            q.pop();
            self.editor_mut().set_find_query(&q);
            cx.notify();
            return;
        }
        if let Some((_, loc)) = self.active_wysiwyg_table() {
            let sel = self.editor().selection;
            if sel.is_empty() {
                if sel.head <= loc.cell_range.start {
                    return;
                }
                let before_cell = self.editor().buffer.slice(loc.cell_range.start..sel.head);
                if let Some(br_len) = trailing_br_tag_len(&before_cell) {
                    let start = sel.head - br_len;
                    self.editor_mut().replace_range_at(
                        start..sel.head,
                        "",
                        EditKind::DeleteBackward,
                        Instant::now(),
                    );
                    self.after_edit(window, cx);
                    return;
                }
            } else {
                let r = sel.range();
                let clamped_start = r.start.clamp(loc.cell_range.start, loc.cell_range.end);
                let clamped_end = r.end.clamp(loc.cell_range.start, loc.cell_range.end);
                if clamped_end > clamped_start {
                    self.editor_mut().replace_range_at(
                        clamped_start..clamped_end,
                        "",
                        EditKind::DeleteBackward,
                        Instant::now(),
                    );
                    self.after_edit(window, cx);
                }
                return;
            }
        }
        self.editor_mut().backspace();
        self.after_edit(window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_find_bar {
            return;
        }
        if let Some((_, loc)) = self.active_wysiwyg_table() {
            let sel = self.editor().selection;
            if sel.is_empty() {
                if sel.head >= loc.cell_range.end {
                    return;
                }
                let after_cell = self.editor().buffer.slice(sel.head..loc.cell_range.end);
                if let Some(br_len) = match_br_tag(&after_cell) {
                    self.editor_mut().replace_range_at(
                        sel.head..(sel.head + br_len),
                        "",
                        EditKind::DeleteForward,
                        Instant::now(),
                    );
                    self.after_edit(window, cx);
                    return;
                }
            } else {
                let r = sel.range();
                let clamped_start = r.start.clamp(loc.cell_range.start, loc.cell_range.end);
                let clamped_end = r.end.clamp(loc.cell_range.start, loc.cell_range.end);
                if clamped_end > clamped_start {
                    self.editor_mut().replace_range_at(
                        clamped_start..clamped_end,
                        "",
                        EditKind::DeleteForward,
                        Instant::now(),
                    );
                    self.after_edit(window, cx);
                }
                return;
            }
        }
        self.editor_mut().delete_forward();
        self.after_edit(window, cx);
    }

    fn delete_word_backward(
        &mut self,
        _: &DeleteWordBackward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_find_bar {
            self.editor_mut().set_find_query("");
            cx.notify();
            return;
        }
        if let Some((_, loc)) = self.active_wysiwyg_table() {
            let sel = self.editor().selection;
            if sel.is_empty() {
                if sel.head <= loc.cell_range.start {
                    return;
                }
                let target = self
                    .editor()
                    .buffer
                    .prev_word_boundary(sel.head)
                    .max(loc.cell_range.start);
                if target < sel.head {
                    self.editor_mut().replace_range_at(
                        target..sel.head,
                        "",
                        EditKind::DeleteBackward,
                        Instant::now(),
                    );
                    self.after_edit(window, cx);
                }
                return;
            }
        }
        self.editor_mut().delete_word_backward();
        self.after_edit(window, cx);
    }

    fn delete_word_forward(
        &mut self,
        _: &DeleteWordForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, loc)) = self.active_wysiwyg_table() {
            let sel = self.editor().selection;
            if sel.is_empty() {
                if sel.head >= loc.cell_range.end {
                    return;
                }
                let target = self
                    .editor()
                    .buffer
                    .next_word_boundary(sel.head)
                    .min(loc.cell_range.end);
                if target > sel.head {
                    self.editor_mut().replace_range_at(
                        sel.head..target,
                        "",
                        EditKind::DeleteForward,
                        Instant::now(),
                    );
                    self.after_edit(window, cx);
                }
                return;
            }
        }
        self.editor_mut().delete_word_forward();
        self.after_edit(window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_find_bar {
            self.editor_mut().find_next();
            self.after_selection_move(window, cx);
            return;
        }
        if let Some((grid, loc)) = self.active_wysiwyg_table() {
            match enter_next_row(&self.editor().buffer, &grid, &loc) {
                TableNavOutcome::Move(sel) => {
                    self.editor_mut().selection = sel;
                    self.after_selection_move(window, cx);
                }
                TableNavOutcome::Edit(edit) => {
                    self.apply_table_edit(edit, window, cx);
                }
            }
            return;
        }
        self.editor_mut().insert_newline_smart();
        self.after_edit(window, cx);
    }

    fn insert_hard_break(
        &mut self,
        _: &InsertHardBreak,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_find_bar {
            self.editor_mut().find_prev();
            self.after_selection_move(window, cx);
            return;
        }
        if let Some((_, loc)) = self.active_wysiwyg_table() {
            let r = self.editor().selection.range();
            let s = r.start.clamp(loc.cell_range.start, loc.cell_range.end);
            let e = r.end.clamp(loc.cell_range.start, loc.cell_range.end);
            self.editor_mut()
                .replace_range_at(s..e, "<br>", EditKind::InsertWhitespace, Instant::now());
            self.after_edit(window, cx);
            return;
        }
        self.editor_mut().insert_hard_break();
        self.after_edit(window, cx);
    }

    fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_find_bar {
            return;
        }
        if let Some((grid, loc)) = self.active_wysiwyg_table() {
            match tab_next_cell(&grid, &loc) {
                TableNavOutcome::Move(sel) => {
                    self.editor_mut().selection = sel;
                    self.after_selection_move(window, cx);
                }
                TableNavOutcome::Edit(edit) => {
                    self.apply_table_edit(edit, window, cx);
                }
            }
            return;
        }
        self.editor_mut().indent();
        self.after_edit(window, cx);
    }

    fn shift_tab(&mut self, _: &ShiftTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_find_bar {
            return;
        }
        if let Some((grid, loc)) = self.active_wysiwyg_table() {
            if let Some(sel) = tab_prev_cell(&grid, &loc) {
                self.editor_mut().selection = sel;
                self.after_selection_move(window, cx);
            }
            return;
        }
        self.editor_mut().outdent();
        self.after_edit(window, cx);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((grid, loc)) = self.active_wysiwyg_table()
            && self.editor().selection.is_empty()
            && self.editor().selection.head <= loc.cell_range.start
        {
            if let Some(prev) = tab_prev_cell(&grid, &loc) {
                self.editor_mut().selection = prev;
            } else {
                let before = grid.byte_range.start.saturating_sub(1);
                let clamped = self.editor().buffer.clamp_to_char_boundary(before);
                self.editor_mut().move_to(clamped, false);
            }
            self.after_selection_move(window, cx);
            return;
        }
        self.editor_mut().move_left(false);
        self.after_selection_move(window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((grid, loc)) = self.active_wysiwyg_table()
            && self.editor().selection.is_empty()
            && self.editor().selection.head >= loc.cell_range.end
        {
            if loc.col + 1 < loc.col_count
                && let Some(next) = cell_selection(&grid, loc.row, loc.col + 1, true)
            {
                self.editor_mut().selection = next;
            } else if loc.row + 1 < loc.row_count
                && let Some(next) = cell_selection(&grid, loc.row + 1, 0, true)
            {
                self.editor_mut().selection = next;
            } else {
                let buf_len = self.editor().buffer.len_bytes();
                let after = (grid.byte_range.end + 1).min(buf_len);
                let clamped = self.editor().buffer.clamp_to_char_boundary(after);
                self.editor_mut().move_to(clamped, false);
            }
            self.after_selection_move(window, cx);
            return;
        }
        self.editor_mut().move_right(false);
        self.after_selection_move(window, cx);
    }

    fn move_vertical(
        &mut self,
        delta_rows: isize,
        extend: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let head = self.editor().selection.head;

        // Inside a WYSIWYG table cell: move across wrapped / `<br>` rows within the cell first,
        // then jump cleanly to the same column in the row above/below (or exit the table).
        if !extend
            && let Some((grid, loc)) = self.active_wysiwyg_table()
        {
            if let Some((target_byte, kept_x)) = self.layout_snapshot.move_vertical_visual(
                head,
                delta_rows,
                self.preferred_visual_x,
            ) && target_byte >= loc.cell_range.start
                && target_byte <= loc.cell_range.end
            {
                self.preferred_visual_x = Some(kept_x);
                self.editor_mut().move_to(target_byte, false);
                self.after_vertical_move(window, cx);
                return;
            }

            if delta_rows < 0 {
                if loc.row > 0
                    && let Some(sel) = cell_selection(&grid, loc.row - 1, loc.col, false)
                {
                    self.editor_mut().selection = sel;
                } else {
                    let before = grid.byte_range.start.saturating_sub(1);
                    let clamped = self.editor().buffer.clamp_to_char_boundary(before);
                    self.editor_mut().move_to(clamped, false);
                }
            } else if loc.row + 1 < loc.row_count
                && let Some(sel) = cell_selection(&grid, loc.row + 1, loc.col, false)
            {
                self.editor_mut().selection = sel;
            } else {
                let buf_len = self.editor().buffer.len_bytes();
                let after = (grid.byte_range.end + 1).min(buf_len);
                let clamped = self.editor().buffer.clamp_to_char_boundary(after);
                self.editor_mut().move_to(clamped, false);
            }
            self.after_vertical_move(window, cx);
            return;
        }

        if let Some((target_byte, kept_x)) =
            self.layout_snapshot
                .move_vertical_visual(head, delta_rows, self.preferred_visual_x)
        {
            self.preferred_visual_x = Some(kept_x);
            self.editor_mut().move_to(target_byte, extend);
        } else if delta_rows < 0 {
            self.editor_mut().move_up_logical(extend);
        } else {
            self.editor_mut().move_down_logical(extend);
        }
        self.after_vertical_move(window, cx);
    }

    fn move_visual_line_boundary(
        &mut self,
        to_end: bool,
        extend: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let head = self.editor().selection.head;
        if let Some(target_byte) = self.layout_snapshot.visual_line_boundary(head, to_end) {
            self.editor_mut().move_to(target_byte, extend);
        } else if to_end {
            self.editor_mut().move_line_end(extend);
        } else {
            self.editor_mut().move_line_start(extend);
        }
        self.after_selection_move(window, cx);
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, false, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, false, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().move_left(true);
        self.after_selection_move(window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().move_right(true);
        self.after_selection_move(window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(-1, true, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(1, true, window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().move_word_left(false);
        self.after_selection_move(window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().move_word_right(false);
        self.after_selection_move(window, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().move_word_left(true);
        self.after_selection_move(window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().move_word_right(true);
        self.after_selection_move(window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_visual_line_boundary(false, false, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_visual_line_boundary(true, false, window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.move_visual_line_boundary(false, true, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.move_visual_line_boundary(true, true, window, cx);
    }

    fn doc_start(&mut self, _: &DocStart, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().move_doc_start(false);
        self.tabs.active_mut().scroll_y = 0.0;
        self.after_selection_move(window, cx);
    }

    fn doc_end(&mut self, _: &DocEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().move_doc_end(false);
        let max_scroll = self.layout_snapshot.max_scroll();
        self.tabs.active_mut().scroll_y = max_scroll;
        self.after_selection_move(window, cx);
    }

    fn page_up(&mut self, _: &PageUp, _window: &mut Window, cx: &mut Context<Self>) {
        let vh: f32 = self.layout_snapshot.viewport_bounds.size.height.into();
        let scroll = &mut self.tabs.active_mut().scroll_y;
        *scroll = (*scroll - (vh * 0.85).max(200.0)).max(0.0);
        cx.notify();
    }

    fn page_down(&mut self, _: &PageDown, _window: &mut Window, cx: &mut Context<Self>) {
        let vh: f32 = self.layout_snapshot.viewport_bounds.size.height.into();
        let max_scroll = self.layout_snapshot.max_scroll();
        let scroll = &mut self.tabs.active_mut().scroll_y;
        *scroll = (*scroll + (vh * 0.85).max(200.0)).min(max_scroll);
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().select_all();
        self.after_selection_move(window, cx);
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.editor().selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cut) = self.editor_mut().cut() {
            cx.write_to_clipboard(ClipboardItem::new_string(cut));
            self.after_edit(window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            if self.show_find_bar {
                let mut q = self.editor().find_query.clone();
                q.push_str(&text.replace('\n', " "));
                self.editor_mut().set_find_query(&q);
                cx.notify();
                return;
            }
            if let Some((_, loc)) = self.active_wysiwyg_table() {
                let sanitized = sanitize_table_cell_input(&text);
                let r = self.editor().selection.range();
                let s = r.start.clamp(loc.cell_range.start, loc.cell_range.end);
                let e = r.end.clamp(loc.cell_range.start, loc.cell_range.end);
                self.editor_mut()
                    .replace_range_at(s..e, &sanitized, EditKind::Paste, Instant::now());
                self.after_edit(window, cx);
                return;
            }
            self.editor_mut().paste(&text);
            self.after_edit(window, cx);
        }
    }

    // --- Formatting Actions ---

    fn toggle_bold(&mut self, _: &ToggleBold, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().toggle_bold();
        self.after_edit(window, cx);
    }

    fn toggle_italic(&mut self, _: &ToggleItalic, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().toggle_italic();
        self.after_edit(window, cx);
    }

    fn toggle_strike(&mut self, _: &ToggleStrike, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().toggle_strikethrough();
        self.after_edit(window, cx);
    }

    fn toggle_inline_code(
        &mut self,
        _: &ToggleInlineCode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().toggle_inline_code();
        self.after_edit(window, cx);
    }

    fn toggle_inline_math(
        &mut self,
        _: &ToggleInlineMath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().toggle_inline_math();
        self.after_edit(window, cx);
    }

    fn insert_link(&mut self, _: &InsertLink, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().insert_link();
        self.after_edit(window, cx);
    }

    fn insert_code_block(
        &mut self,
        _: &InsertCodeBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().insert_code_block();
        self.after_edit(window, cx);
    }

    fn insert_math_block(
        &mut self,
        _: &InsertMathBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().insert_math_block();
        self.after_edit(window, cx);
    }

    fn insert_mermaid(
        &mut self,
        _: &InsertMermaid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().insert_mermaid_diagram();
        self.after_edit(window, cx);
    }

    fn insert_table(&mut self, _: &InsertTable, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().insert_table();
        self.after_edit(window, cx);
    }

    fn insert_hr(&mut self, _: &InsertHr, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().insert_horizontal_rule();
        self.after_edit(window, cx);
    }

    fn insert_toc(&mut self, _: &InsertToc, window: &mut Window, cx: &mut Context<Self>) {
        self.show_pdf_menu = false;
        self.editor_mut().insert_toc();
        self.after_edit(window, cx);
    }

    fn insert_front_matter(
        &mut self,
        _: &InsertFrontMatter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_pdf_menu = false;
        self.editor_mut().insert_front_matter();
        self.tabs.active_mut().scroll_y = 0.0;
        self.after_edit(window, cx);
    }

    fn heading_1(&mut self, _: &Heading1, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().set_heading_level(1);
        self.after_edit(window, cx);
    }

    fn heading_2(&mut self, _: &Heading2, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().set_heading_level(2);
        self.after_edit(window, cx);
    }

    fn heading_3(&mut self, _: &Heading3, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().set_heading_level(3);
        self.after_edit(window, cx);
    }

    fn heading_4(&mut self, _: &Heading4, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().set_heading_level(4);
        self.after_edit(window, cx);
    }

    fn heading_5(&mut self, _: &Heading5, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().set_heading_level(5);
        self.after_edit(window, cx);
    }

    fn heading_6(&mut self, _: &Heading6, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().set_heading_level(6);
        self.after_edit(window, cx);
    }

    fn paragraph(&mut self, _: &Paragraph, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().set_heading_level(0);
        self.after_edit(window, cx);
    }

    fn toggle_blockquote(
        &mut self,
        _: &ToggleBlockquote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().toggle_blockquote();
        self.after_edit(window, cx);
    }

    fn toggle_bullet_list(
        &mut self,
        _: &ToggleBulletList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().toggle_bullet_list();
        self.after_edit(window, cx);
    }

    fn toggle_ordered_list(
        &mut self,
        _: &ToggleOrderedList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().toggle_ordered_list();
        self.after_edit(window, cx);
    }

    fn toggle_task_list(
        &mut self,
        _: &ToggleTaskList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_mut().toggle_task_list();
        self.after_edit(window, cx);
    }

    // --- Tab & File Actions ---

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.new_tab();
        self.after_tab_switch(window, cx);
        self.status_message = Some(StatusMessage::info("New tab"));
    }

    fn close_tab_action(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.tabs.active().id;
        self.request_close_tab_by_id(id, window, cx);
    }

    fn request_close_tab_by_id(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tabs.request_close_tab(tab_id) {
            CloseTabOutcome::Closed => {
                self.after_tab_switch(window, cx);
            }
            CloseTabOutcome::NeedsConfirmation { .. } => {
                self.ensure_parsed();
                window.notify_text_input_changed(&self.focus_handle);
                cx.notify();
            }
        }
    }

    fn confirm_save_and_close(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_path = self
            .tabs
            .find_by_id(tab_id)
            .is_some_and(|(_, t)| t.editor.file_path.is_some());

        if has_path {
            let save_res = self
                .tabs
                .find_by_id_mut(tab_id)
                .map(|(_, t)| t.editor.save_to_file(None));
            match save_res {
                Some(Ok(_)) => {
                    self.tabs.force_close_tab(tab_id);
                    self.after_tab_switch(window, cx);
                    self.status_message = Some(StatusMessage::info("Saved and closed"));
                }
                Some(Err(e)) => {
                    self.status_message = Some(StatusMessage::error(format!("Save failed: {e}")));
                    cx.notify();
                }
                None => {}
            }
        } else {
            // Untitled dirty tab: open Save As dialog, then close once saved.
            let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let rx = cx.prompt_for_new_path(&dir, Some("document.md"));
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(path))) = rx.await {
                    let _ = this.update(cx, |ws, cx| {
                        let save_res = ws
                            .tabs
                            .find_by_id_mut(tab_id)
                            .map(|(_, t)| t.editor.save_to_file(Some(path)));
                        match save_res {
                            Some(Ok(p)) => {
                                ws.tabs.force_close_tab(tab_id);
                                ws.ensure_parsed();
                                ws.status_message = Some(StatusMessage::info(format!(
                                    "Saved {} and closed",
                                    p.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                                )));
                            }
                            Some(Err(e)) => {
                                ws.status_message =
                                    Some(StatusMessage::error(format!("Save failed: {e}")));
                            }
                            None => {}
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }

    fn confirm_discard_and_close(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.force_close_tab(tab_id);
        self.after_tab_switch(window, cx);
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.next_tab();
        self.after_tab_switch(window, cx);
    }

    fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.prev_tab();
        self.after_tab_switch(window, cx);
    }

    fn select_tab_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.select_index(index) {
            self.after_tab_switch(window, cx);
        }
    }

    fn select_tab_1(&mut self, _: &SelectTab1, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(0, w, cx);
    }
    fn select_tab_2(&mut self, _: &SelectTab2, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(1, w, cx);
    }
    fn select_tab_3(&mut self, _: &SelectTab3, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(2, w, cx);
    }
    fn select_tab_4(&mut self, _: &SelectTab4, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(3, w, cx);
    }
    fn select_tab_5(&mut self, _: &SelectTab5, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(4, w, cx);
    }
    fn select_tab_6(&mut self, _: &SelectTab6, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(5, w, cx);
    }
    fn select_tab_7(&mut self, _: &SelectTab7, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(6, w, cx);
    }
    fn select_tab_8(&mut self, _: &SelectTab8, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(7, w, cx);
    }
    fn select_tab_9(&mut self, _: &SelectTab9, w: &mut Window, cx: &mut Context<Self>) {
        self.select_tab_index(8, w, cx);
    }

    fn open_file(&mut self, _: &OpenFile, _window: &mut Window, cx: &mut Context<Self>) {
        let dir = dialog_starting_dir(
            self.editor().file_path.as_deref(),
            std::env::current_dir().ok().as_deref(),
        );
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Open Markdown File(s)")
            .set_directory(&dir)
            .add_filter(
                "Markdown Files",
                &["md", "markdown", "mdown", "mkd", "mkdn", "mdx"],
            )
            .add_filter("All Files", &["*"]);

        cx.spawn(async move |this, cx| {
            if let Some(handles) = dialog.pick_files().await {
                let paths: Vec<PathBuf> = handles
                    .into_iter()
                    .map(|h| h.path().to_path_buf())
                    .collect();
                if paths.is_empty() {
                    return;
                }
                let _ = this.update(cx, |ws, cx| {
                    let mut last_opened = None;
                    for path in paths {
                        match ws.tabs.open_file(&path) {
                            Ok(_) => {
                                last_opened = Some(
                                    path.file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("file")
                                        .to_string(),
                                );
                            }
                            Err(e) => {
                                ws.status_message =
                                    Some(StatusMessage::error(format!("Open failed: {e}")));
                            }
                        }
                    }
                    if let Some(name) = last_opened {
                        ws.ensure_parsed();
                        ws.schedule_diagnostics(true, cx);
                        ws.schedule_git_refresh(cx);
                        ws.status_message = Some(StatusMessage::info(format!("Opened {name}")));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn save_file(&mut self, _: &SaveFile, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor().file_path.is_some() {
            match self.editor_mut().save_to_file(None) {
                Ok(p) => {
                    self.tabs.active_mut().refresh_disk_fingerprint();
                    self.schedule_git_refresh(cx);
                    self.status_message = Some(StatusMessage::info(format!(
                        "Saved {}",
                        p.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                    )));
                }
                Err(e) => {
                    self.status_message = Some(StatusMessage::error(format!("Save failed: {e}")));
                }
            }
            cx.notify();
        } else {
            self.save_file_as(&SaveFileAs, window, cx);
        }
    }

    fn save_file_as(&mut self, _: &SaveFileAs, _window: &mut Window, cx: &mut Context<Self>) {
        let active_id = self.tabs.active().id;
        let dir = dialog_starting_dir(
            self.editor().file_path.as_deref(),
            std::env::current_dir().ok().as_deref(),
        );
        let suggested = self
            .editor()
            .file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("document.md");
        let rx = cx.prompt_for_new_path(&dir, Some(suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    let mut saved_active = false;
                    if let Some((_, tab)) = ws.tabs.find_by_id_mut(active_id) {
                        match tab.editor.save_to_file(Some(path)) {
                            Ok(p) => {
                                tab.refresh_disk_fingerprint();
                                saved_active = ws.tabs.active().id == active_id;
                                ws.status_message = Some(StatusMessage::info(format!(
                                    "Saved {}",
                                    p.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                                )));
                            }
                            Err(e) => {
                                ws.status_message =
                                    Some(StatusMessage::error(format!("Save failed: {e}")));
                            }
                        }
                    }
                    if saved_active {
                        ws.schedule_git_refresh(cx);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn export_pdf(&mut self, _: &ExportPdf, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_pdf_menu = false;
        self.start_pdf_export(false, cx);
    }

    fn export_pdf_with_toc(
        &mut self,
        _: &ExportPdfWithToc,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_pdf_menu = false;
        self.start_pdf_export(true, cx);
    }

    fn export_docx(&mut self, _: &ExportDocx, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_pdf_menu = false;
        self.start_docx_export(DocxMathMode::Omml, cx);
    }

    fn export_docx_math_images(
        &mut self,
        _: &ExportDocxMathImages,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_pdf_menu = false;
        self.start_docx_export(DocxMathMode::Image, cx);
    }

    fn start_docx_export(&mut self, math_mode: DocxMathMode, cx: &mut Context<Self>) {
        let dir = dialog_starting_dir(
            self.editor().file_path.as_deref(),
            std::env::current_dir().ok().as_deref(),
        );
        let stem = self
            .editor()
            .file_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("document");
        let suggested = format!("{stem}.docx");
        let title = Some(stem.to_string());
        let base_dir = self
            .editor()
            .file_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf());
        let markdown = self.editor().buffer.text();

        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.status_message = Some(StatusMessage::info(match math_mode {
                        DocxMathMode::Omml => "Exporting DOCX…",
                        DocxMathMode::Image => "Exporting DOCX (Math Images)…",
                    }));
                    cx.notify();
                });

                let export_path = path.clone();
                let opts = DocxExportOptions {
                    title,
                    base_dir,
                    math_mode,
                    ..Default::default()
                };
                let result = cx
                    .background_executor()
                    .spawn(async move { export_markdown_to_docx_file(&markdown, &export_path, &opts) })
                    .await;

                let _ = this.update(cx, |ws, cx| {
                    match result {
                        Ok(bytes) => {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("document.docx");
                            ws.status_message = Some(StatusMessage::info(format!(
                                "Exported {name} ({:.1} KB)",
                                bytes as f64 / 1024.0
                            )));
                        }
                        Err(err) => {
                            ws.status_message =
                                Some(StatusMessage::error(format!("DOCX export failed: {err}")));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn start_pdf_export(&mut self, include_toc: bool, cx: &mut Context<Self>) {
        let dir = dialog_starting_dir(
            self.editor().file_path.as_deref(),
            std::env::current_dir().ok().as_deref(),
        );
        let stem = self
            .editor()
            .file_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("document");
        let suggested = format!("{stem}.pdf");
        let title = Some(stem.to_string());
        let base_dir = self
            .editor()
            .file_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf());
        let markdown = self.editor().buffer.text();

        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |ws, cx| {
                    ws.status_message = Some(StatusMessage::info(if include_toc {
                        "Exporting PDF with TOC…"
                    } else {
                        "Exporting PDF…"
                    }));
                    cx.notify();
                });

                let export_path = path.clone();
                let opts = PdfExportOptions {
                    title,
                    base_dir,
                    include_toc,
                    ..Default::default()
                };
                let result = cx
                    .background_executor()
                    .spawn(async move { export_markdown_to_pdf_file(&markdown, &export_path, &opts) })
                    .await;

                let _ = this.update(cx, |ws, cx| {
                    match result {
                        Ok(bytes) => {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("document.pdf");
                            ws.status_message = Some(StatusMessage::info(format!(
                                "Exported {name} ({:.1} KB)",
                                bytes as f64 / 1024.0
                            )));
                        }
                        Err(err) => {
                            ws.status_message =
                                Some(StatusMessage::error(format!("PDF export failed: {err}")));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_theme(&mut self, _: &ToggleTheme, _window: &mut Window, cx: &mut Context<Self>) {
        self.theme_mode = self.theme_mode.toggle();
        cx.notify();
    }

    fn toggle_outline(&mut self, _: &ToggleOutline, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_outline = !self.show_outline;
        cx.notify();
    }

    fn toggle_find(&mut self, _: &ToggleFind, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_find_bar = !self.show_find_bar;
        if !self.show_find_bar {
            self.editor_mut().set_find_query("");
        }
        cx.notify();
    }

    fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_mut().find_next().is_some() {
            self.after_selection_move(window, cx);
        }
    }

    fn find_prev(&mut self, _: &FindPrev, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_mut().find_prev().is_some() {
            self.after_selection_move(window, cx);
        }
    }

    fn zoom_in(&mut self, _: &ZoomIn, _window: &mut Window, cx: &mut Context<Self>) {
        self.base_font_size = (self.base_font_size + 1.0).min(28.0);
        cx.notify();
    }

    fn zoom_out(&mut self, _: &ZoomOut, _window: &mut Window, cx: &mut Context<Self>) {
        self.base_font_size = (self.base_font_size - 1.0).max(11.0);
        cx.notify();
    }

    fn zoom_reset(&mut self, _: &ZoomReset, _window: &mut Window, cx: &mut Context<Self>) {
        self.base_font_size = 16.0;
        cx.notify();
    }

    fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if cx.stop_active_drag(window) || self.tab_drag.take().is_some() {
            self.tab_drag = None;
            cx.notify();
        } else if self.show_pdf_menu {
            self.show_pdf_menu = false;
            cx.notify();
        } else if self.tabs.pending_close_tab_id.is_some() {
            self.tabs.cancel_pending_close();
            cx.notify();
        } else if self.show_find_bar {
            self.show_find_bar = false;
            self.editor_mut().set_find_query("");
            cx.notify();
        } else if !self.editor().selection.is_empty() {
            let head = self.editor().selection.head;
            self.editor_mut().move_to(head, false);
            cx.notify();
        } else if self.hovered_git_gutter.take().is_some() {
            cx.notify();
        } else if self.status_message.is_some() {
            self.status_message = None;
            cx.notify();
        }
    }

    // --- Mouse & Scroll Handling ---

    fn on_editor_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.show_find_bar = false;
        self.show_pdf_menu = false;
        self.hovered_git_gutter = None;

        // 0. Vertical scrollbar diagnostic marker jump, thumb drag, or track click-to-jump.
        if let Some(sb) = self.layout_snapshot.scrollbar
            && sb.track_bounds.contains(&event.position)
        {
            cx.stop_propagation();
            let py: f32 = event.position.y.into();
            if sb.thumb_bounds.contains(&event.position) {
                let thumb_top: f32 = sb.thumb_bounds.top().into();
                self.scrollbar_drag = Some(py - thumb_top);
            } else if let Some(marker) = self
                .layout_snapshot
                .scrollbar_marker_at(event.position)
                .cloned()
            {
                // Clicking directly on a red/amber error marker jumps straight to that diagnostic.
                self.scrollbar_drag = None;
                self.is_selecting = false;
                self.jump_to_diagnostic_location(
                    marker.line,
                    marker.col,
                    marker.severity,
                    &marker.message,
                    window,
                    cx,
                );
                return;
            } else {
                // Jump thumb centered on the clicked point and begin dragging.
                let desired_top = py - sb.thumb_height * 0.5;
                self.tabs.active_mut().scroll_y = sb.scroll_y_for_thumb_top(desired_top);
                self.scrollbar_drag = Some(sb.thumb_height * 0.5);
            }
            self.is_selecting = false;
            cx.notify();
            return;
        }

        // 0b. Floating table toolbar buttons (+Row, −Row, +Col, −Col, Align, Format, Source, Delete).
        if let Some(action) = self.layout_snapshot.table_action_at(event.position) {
            self.handle_table_action(action, window, cx);
            return;
        }

        // 1. Ctrl+Click / Cmd+Click opens links (local Markdown tabs, in-doc sections, or OS handler).
        if (event.modifiers.control || event.modifiers.platform)
            && let Some(url) = self.layout_snapshot.link_at(event.position).map(str::to_string)
        {
            self.open_link(&url, window, cx);
            return;
        }

        // 2. Direct click on a rendered task checkbox toggles `[ ]` <-> `[x]`.
        if let Some(bracket_byte) = self.layout_snapshot.checkbox_at(event.position)
            && self.editor_mut().toggle_task_checkbox_at(bracket_byte)
        {
            self.after_edit(window, cx);
            return;
        }

        // 3. Standard click / double-click / triple-click / Shift+click selection.
        let now = Instant::now();
        let is_multi = self
            .last_click_time
            .map(|t| now.saturating_duration_since(t) < Duration::from_millis(380))
            .unwrap_or(false);
        self.click_count = if is_multi {
            (self.click_count % 3) + 1
        } else {
            1
        };
        self.last_click_time = Some(now);

        if let Some(offset) = self.layout_snapshot.buffer_offset_for_point(event.position) {
            self.is_selecting = true;
            self.preferred_visual_x = None;
            if event.modifiers.shift {
                self.editor_mut().move_to(offset, true);
            } else {
                match self.click_count {
                    2 => self.editor_mut().select_word_at(offset),
                    3 => self.editor_mut().select_line_at(offset),
                    _ => self.editor_mut().move_to(offset, false),
                }
            }
            self.sync_table_source_mode();
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn open_link(&mut self, raw_url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.hovered_link = None;
        self.ensure_parsed();
        let active_file = self.tabs.active().editor.file_path.clone();
        let cwd = std::env::current_dir().ok();
        let resolved = resolve_link(raw_url, active_file.as_deref(), cwd.as_deref());

        match resolved {
            ResolvedLink::SameDocumentAnchor { fragment } => {
                if let Some(item) = self
                    .tabs
                    .active()
                    .parsed
                    .find_heading_by_fragment(&fragment)
                    .cloned()
                {
                    self.jump_to_byte(item.byte_offset, window, cx);
                    let label = if item.title.is_empty() {
                        format!("#{fragment}")
                    } else {
                        item.title
                    };
                    self.status_message = Some(StatusMessage::info(format!("Jumped to {label}")));
                    cx.notify();
                } else {
                    self.status_message = Some(StatusMessage::error(format!(
                        "Heading not found: #{fragment}"
                    )));
                    cx.notify();
                }
            }
            ResolvedLink::MarkdownFile { path, fragment } => {
                let prev_tab_id = self.tabs.active().id;
                let was_already_open = self.tabs.find_by_path(&path).is_some();
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("document")
                    .to_string();

                match self.tabs.open_file(&path) {
                    Ok(_) => {
                        self.tabs.active_mut().ensure_parsed();
                        let switched_tab = self.tabs.active().id != prev_tab_id;

                        if let Some(frag) = fragment.filter(|f| !f.is_empty()) {
                            if let Some(item) = self
                                .tabs
                                .active()
                                .parsed
                                .find_heading_by_fragment(&frag)
                                .cloned()
                            {
                                if switched_tab {
                                    self.editor_mut().move_to(item.byte_offset, false);
                                    self.pending_jump_byte = Some(item.byte_offset);
                                    self.after_tab_switch(window, cx);
                                    let action = if was_already_open {
                                        "Switched to"
                                    } else {
                                        "Opened"
                                    };
                                    self.status_message = Some(StatusMessage::info(format!(
                                        "{action} {name}#{frag}"
                                    )));
                                } else {
                                    self.jump_to_byte(item.byte_offset, window, cx);
                                    let label = if item.title.is_empty() {
                                        format!("#{frag}")
                                    } else {
                                        item.title
                                    };
                                    self.status_message =
                                        Some(StatusMessage::info(format!("Jumped to {label}")));
                                }
                                cx.notify();
                            } else {
                                if switched_tab {
                                    self.after_tab_switch(window, cx);
                                }
                                let action = if was_already_open {
                                    "Switched to"
                                } else {
                                    "Opened"
                                };
                                self.status_message = Some(StatusMessage::warning(format!(
                                    "{action} {name} — heading not found: #{frag}"
                                )));
                                cx.notify();
                            }
                        } else {
                            if switched_tab {
                                self.after_tab_switch(window, cx);
                            }
                            let action = if was_already_open {
                                "Switched to"
                            } else {
                                "Opened"
                            };
                            self.status_message =
                                Some(StatusMessage::info(format!("{action} {name}")));
                            cx.notify();
                        }
                    }
                    Err(e) => {
                        self.status_message = Some(StatusMessage::error(format!(
                            "Failed to open {name}: {e}"
                        )));
                        cx.notify();
                    }
                }
            }
            ResolvedLink::MissingLocalFile { display_target, .. } => {
                self.status_message = Some(StatusMessage::error(format!(
                    "File not found: {display_target}"
                )));
                cx.notify();
            }
            ResolvedLink::LocalExternalFile { path } => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string();
                match open::that_detached(&path) {
                    Ok(()) => {
                        self.status_message = Some(StatusMessage::info(format!("Opened {name}")));
                    }
                    Err(e) => {
                        self.status_message = Some(StatusMessage::error(format!(
                            "Failed to open {name}: {e}"
                        )));
                    }
                }
                cx.notify();
            }
            ResolvedLink::ExternalUrl { url } => {
                if url.is_empty() {
                    return;
                }
                match open::that_detached(&url) {
                    Ok(()) => {
                        self.status_message = Some(StatusMessage::info(format!("Opened {url}")));
                    }
                    Err(e) => {
                        self.status_message = Some(StatusMessage::error(format!(
                            "Failed to open {url}: {e}"
                        )));
                    }
                }
                cx.notify();
            }
        }
    }

    fn update_hovered_link(&mut self) -> bool {
        let next_url = if self.link_modifier_held
            && self.scrollbar_drag.is_none()
            && !self.is_selecting
        {
            self.last_mouse_position
                .and_then(|pos| self.layout_snapshot.link_at(pos))
                .map(str::to_string)
        } else {
            None
        };

        if self.hovered_link.as_ref().map(|(u, _)| u.as_str()) == next_url.as_deref() {
            return false;
        }

        self.hovered_link = next_url.map(|url| {
            let active_tab = self.tabs.active();
            let active_file = active_tab.editor.file_path.as_deref();
            let cwd = std::env::current_dir().ok();
            let resolved = resolve_link(&url, active_file, cwd.as_deref());
            let mod_label = primary_link_modifier_label();
            let preview = match &resolved {
                ResolvedLink::SameDocumentAnchor { fragment } => {
                    if active_tab.parsed.find_heading_by_fragment(fragment).is_some() {
                        StatusMessage::info(hover_preview_label(&resolved, mod_label))
                    } else {
                        StatusMessage::warning(format!("Heading not found: #{fragment}"))
                    }
                }
                ResolvedLink::MissingLocalFile { display_target, .. } => {
                    StatusMessage::error(format!("File not found: {display_target}"))
                }
                _ => StatusMessage::info(hover_preview_label(&resolved, mod_label)),
            };
            (url, preview)
        });
        true
    }

    fn on_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.link_modifier_held = event.modifiers.control || event.modifiers.platform;
        if self.update_hovered_link() {
            cx.notify();
        }
    }

    fn on_workspace_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.layout_snapshot.viewport_bounds.contains(&event.position) {
            self.last_mouse_position = None;
            let cleared_link = self.hovered_link.take().is_some();
            let cleared_table = self.hovered_table_action.take().is_some();
            let cleared_git = self.hovered_git_gutter.take().is_some();
            if cleared_link || cleared_table || cleared_git {
                cx.notify();
            }
        }
    }

    fn on_editor_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left_held = event.pressed_button == Some(MouseButton::Left);
        self.last_mouse_position = Some(event.position);
        self.link_modifier_held = event.modifiers.control || event.modifiers.platform;

        if let Some(grab_offset) = self.scrollbar_drag {
            if !left_held {
                self.scrollbar_drag = None;
                cx.notify();
                return;
            }
            if let Some(sb) = self.layout_snapshot.scrollbar {
                let py: f32 = event.position.y.into();
                self.tabs.active_mut().scroll_y = sb.scroll_y_for_thumb_top(py - grab_offset);
                cx.notify();
            }
            return;
        }

        let over_sb = self
            .layout_snapshot
            .scrollbar
            .is_some_and(|sb| sb.track_bounds.contains(&event.position));
        let mut needs_notify = false;
        if over_sb != self.scrollbar_hovered {
            self.scrollbar_hovered = over_sb;
            needs_notify = true;
        }

        if self.is_selecting {
            if !left_held {
                self.is_selecting = false;
            } else if let Some(offset) = self.layout_snapshot.buffer_offset_for_point(event.position)
            {
                self.editor_mut().move_to(offset, true);
                window.notify_text_selection_changed(&self.focus_handle);
                needs_notify = true;
            }
        }

        if self.update_hovered_link() {
            needs_notify = true;
        }

        let next_table_action = if self.scrollbar_drag.is_none() && !self.is_selecting {
            self.layout_snapshot.table_action_at(event.position)
        } else {
            None
        };
        if next_table_action != self.hovered_table_action {
            self.hovered_table_action = next_table_action;
            needs_notify = true;
        }

        let next_git_gutter = if self.scrollbar_drag.is_none() && !self.is_selecting {
            self.layout_snapshot.git_gutter_at(event.position)
        } else {
            None
        };
        let git_gutter_changed = match (&self.hovered_git_gutter, &next_git_gutter) {
            (None, None) => false,
            (Some(a), Some(b)) => !a.same_target(b),
            _ => true,
        };
        if git_gutter_changed {
            self.hovered_git_gutter = next_git_gutter;
            needs_notify = true;
        }

        if needs_notify {
            cx.notify();
        }
    }

    fn on_editor_mouse_up(
        &mut self,
        _: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = false;
        if self.scrollbar_drag.take().is_some() {
            cx.notify();
        }
    }

    fn update_tab_drag_target(
        &mut self,
        dragged_tab_id: u64,
        target_slot: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let next = Some(TabDragState {
            dragged_tab_id,
            target_slot,
        });
        if self.tab_drag != next {
            self.tab_drag = next;
            cx.notify();
        }
    }

    fn on_tab_drop(
        &mut self,
        dragged: &DraggedTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self.tab_drag.take();
        if let Some(state) = pending
            && state.dragged_tab_id == dragged.tab_id
            && let Some(slot) = state.target_slot
        {
            self.tabs.move_tab_to_slot(dragged.tab_id, slot);
        }
        cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta_y: f32 = match event.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y),
            ScrollDelta::Lines(l) => l.y * (self.base_font_size * 2.4),
        };
        let max_scroll = self.layout_snapshot.max_scroll();
        let scroll = &mut self.tabs.active_mut().scroll_y;
        *scroll = (*scroll - delta_y).clamp(0.0, max_scroll);
        self.hovered_git_gutter = None;
        cx.notify();
    }

    fn on_external_paths_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let summary = self.tabs.open_dropped_paths(paths.paths());
        if !summary.opened_files.is_empty() {
            self.after_tab_switch(window, cx);
            self.status_message = Some(StatusMessage::info(if summary.opened_files.len() == 1 {
                format!("Opened {}", summary.opened_files[0])
            } else {
                format!("Opened {} files", summary.opened_files.len())
            }));
        } else if !summary.inserted_images.is_empty() {
            self.after_edit(window, cx);
            self.status_message = Some(StatusMessage::info(format!(
                "Inserted {}",
                summary.inserted_images[0]
            )));
        } else if !summary.skipped.is_empty() {
            self.status_message = Some(StatusMessage::warning(format!(
                "Unsupported file: {}",
                summary.skipped.join(", ")
            )));
            cx.notify();
        }
    }

    fn jump_to_byte(&mut self, byte_offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_mut().move_to(byte_offset, false);
        window.focus(&self.focus_handle, cx);
        let max_scroll = self.layout_snapshot.max_scroll();
        if let Some(target_bounds) = self.layout_snapshot.bounds_for_buffer_offset(byte_offset) {
            let vp_top: f32 = self.layout_snapshot.viewport_bounds.top().into();
            let bt: f32 = target_bounds.top().into();
            let delta = bt - (vp_top + 48.0);
            let scroll = &mut self.tabs.active_mut().scroll_y;
            *scroll = (*scroll + delta).clamp(0.0, max_scroll);
        } else if let Some(doc_y) = self.tabs.active().y_offset_for_byte(byte_offset) {
            let scroll = &mut self.tabs.active_mut().scroll_y;
            *scroll = (doc_y - 24.0).clamp(0.0, max_scroll);
        } else {
            self.pending_jump_byte = Some(byte_offset);
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn jump_to_diagnostic_location(
        &mut self,
        line_1based: usize,
        col_1based: usize,
        severity: LintSeverity,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_0 = line_1based
            .saturating_sub(1)
            .min(self.editor().buffer.line_count().saturating_sub(1));
        let line_start = self.editor().buffer.line_to_byte(line_0);
        let line_str = self.editor().buffer.line_text(line_0);
        let col_bytes: usize = line_str
            .chars()
            .take(col_1based.saturating_sub(1))
            .map(char::len_utf8)
            .sum();
        let target_byte = (line_start + col_bytes).min(self.editor().buffer.len_bytes());
        self.status_message = Some(match severity {
            LintSeverity::Error => StatusMessage::error(format!("Ln {line_1based}: {message}")),
            LintSeverity::Warning => StatusMessage::warning(format!("Ln {line_1based}: {message}")),
        });
        self.jump_to_byte(target_byte, window, cx);
    }

    fn step_diagnostic(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (ln, col) = self
            .editor()
            .buffer
            .line_col_1based(self.editor().selection.head);
        let target = self
            .tabs
            .active()
            .next_diagnostic_from(ln, col, forward)
            .map(|d| (d.line, d.col, d.severity, d.message.clone()));
        if let Some((line, col, severity, message)) = target {
            self.jump_to_diagnostic_location(line, col, severity, &message, window, cx);
        } else {
            self.status_message = Some(StatusMessage::info("No errors or warnings"));
            cx.notify();
        }
    }

    fn next_diagnostic(&mut self, _: &NextDiagnostic, window: &mut Window, cx: &mut Context<Self>) {
        self.step_diagnostic(true, window, cx);
    }

    fn prev_diagnostic(&mut self, _: &PrevDiagnostic, window: &mut Window, cx: &mut Context<Self>) {
        self.step_diagnostic(false, window, cx);
    }

    fn step_git_change(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let total = self.tabs.active().git_hunks.len();
        if total == 0 {
            self.status_message = Some(StatusMessage::info("No uncommitted Git changes"));
            cx.notify();
            return;
        }
        let cur_line = self
            .editor()
            .buffer
            .byte_to_line(self.editor().selection.head);
        let Some((idx, hunk)) = self.tabs.active().next_git_hunk_from(cur_line, forward) else {
            return;
        };
        let target_line = hunk
            .anchor_line()
            .min(self.editor().buffer.line_count().saturating_sub(1));
        let kind_label = match hunk.kind {
            GitChangeKind::Added => "Added".to_string(),
            GitChangeKind::Modified => "Modified".to_string(),
            GitChangeKind::Deleted => {
                let n = hunk.old_lines.len();
                if n == 1 {
                    "Deleted 1 line".to_string()
                } else {
                    format!("Deleted {n} lines")
                }
            }
        };
        let target_byte = self.editor().buffer.line_to_byte(target_line);
        self.hovered_git_gutter = None;
        self.status_message = Some(StatusMessage::info(format!(
            "Change {}/{total} ({kind_label} · Ln {})",
            idx + 1,
            target_line + 1
        )));
        self.jump_to_byte(target_byte, window, cx);
    }

    fn next_git_change(&mut self, _: &NextGitChange, window: &mut Window, cx: &mut Context<Self>) {
        self.step_git_change(true, window, cx);
    }

    fn prev_git_change(&mut self, _: &PrevGitChange, window: &mut Window, cx: &mut Context<Self>) {
        self.step_git_change(false, window, cx);
    }
}

impl Focusable for MarkWorkspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for MarkWorkspace {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let ed = self.editor();
        let start = ed.buffer.utf16_to_byte(range_utf16.start);
        let end = ed.buffer.utf16_to_byte(range_utf16.end);
        actual_range.replace(ed.buffer.byte_to_utf16(start)..ed.buffer.byte_to_utf16(end));
        Some(ed.buffer.slice(start..end))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let ed = self.editor();
        let r = ed.selection.range();
        Some(UTF16Selection {
            range: ed.buffer.byte_to_utf16(r.start)..ed.buffer.byte_to_utf16(r.end),
            reversed: ed.selection.is_reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ed = self.editor_mut();
        let start = ed.buffer.utf16_to_byte(range_utf16.start);
        let end = ed.buffer.utf16_to_byte(range_utf16.end);
        ed.selection = Selection::new(start, end);
        self.after_selection_move(window, cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.editor().buffer.len_utf16())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let tab = self.tabs.active();
        tab.marked_range.as_ref().map(|r| {
            tab.editor.buffer.byte_to_utf16(r.start)..tab.editor.buffer.byte_to_utf16(r.end)
        })
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.active_mut().marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_find_bar {
            if !new_text.contains('\n') {
                let mut q = self.editor().find_query.clone();
                q.push_str(new_text);
                self.editor_mut().set_find_query(&q);
                cx.notify();
            }
            return;
        }

        let in_wysiwyg_table = self.active_wysiwyg_table().map(|(_, loc)| loc);
        let effective_text = if in_wysiwyg_table.is_some() {
            std::borrow::Cow::Owned(sanitize_table_cell_input(new_text))
        } else {
            std::borrow::Cow::Borrowed(new_text)
        };

        let tab = self.tabs.active_mut();
        if let Some(r16) = range_utf16 {
            let mut start = tab.editor.buffer.utf16_to_byte(r16.start);
            let mut end = tab.editor.buffer.utf16_to_byte(r16.end);
            if let Some(ref loc) = in_wysiwyg_table {
                start = start.clamp(loc.cell_range.start, loc.cell_range.end);
                end = end.clamp(loc.cell_range.start, loc.cell_range.end);
            }
            tab.marked_range = None;
            tab.editor.replace_range_at(
                start..end,
                &effective_text,
                EditKind::InsertChar,
                Instant::now(),
            );
        } else if let Some(marked) = tab.marked_range.take() {
            tab.editor.replace_range_at(
                marked,
                &effective_text,
                EditKind::InsertChar,
                Instant::now(),
            );
        } else if let Some(ref loc) = in_wysiwyg_table {
            let r = tab.editor.selection.range();
            let s = r.start.clamp(loc.cell_range.start, loc.cell_range.end);
            let e = r.end.clamp(loc.cell_range.start, loc.cell_range.end);
            tab.editor
                .replace_range_at(s..e, &effective_text, EditKind::InsertChar, Instant::now());
        } else {
            tab.editor.insert_text(&effective_text);
        }
        self.after_edit(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.tabs.active_mut();
        let range = range_utf16
            .as_ref()
            .map(|r| {
                tab.editor.buffer.utf16_to_byte(r.start)..tab.editor.buffer.utf16_to_byte(r.end)
            })
            .or_else(|| tab.marked_range.clone())
            .unwrap_or_else(|| tab.editor.selection.range());

        tab.editor
            .replace_range_at(range.clone(), new_text, EditKind::InsertChar, Instant::now());

        if new_text.is_empty() {
            tab.marked_range = None;
        } else {
            tab.marked_range = Some(range.start..(range.start + new_text.len()));
        }

        if let Some(sel16) = new_selected_range_utf16 {
            let base16 = tab.editor.buffer.byte_to_utf16(range.start);
            let inserted16 = new_text.encode_utf16().count();
            let s = tab
                .editor
                .buffer
                .utf16_to_byte(base16 + sel16.start.min(inserted16));
            let e = tab
                .editor
                .buffer
                .utf16_to_byte(base16 + sel16.end.min(inserted16));
            tab.editor.selection = Selection::new(s, e);
        }

        self.after_edit(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let byte_start = self.editor().buffer.utf16_to_byte(range_utf16.start);
        self.layout_snapshot.bounds_for_buffer_offset(byte_start)
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = self.layout_snapshot.buffer_offset_for_point(point)?;
        Some(self.editor().buffer.byte_to_utf16(byte))
    }
}

impl Render for MarkWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_parsed();
        if !cx.has_active_drag() && self.tab_drag.is_some() {
            self.tab_drag = None;
        }
        let theme = Theme::for_mode(self.theme_mode);
        let active_tab = self.tabs.active();
        let title = active_tab.editor.display_title();
        window.set_window_title(&format!("{title} — Mark"));
        let decorations = window.window_decorations();
        let show_custom_titlebar = cfg!(target_os = "macos")
            || cfg!(target_os = "windows")
            || matches!(decorations, Decorations::Client { .. });
        let controls = window.window_controls();
        let is_maximized = window.is_maximized();
        let can_save = active_tab.editor.is_dirty();
        let can_undo = active_tab.editor.history.can_undo();
        let can_redo = active_tab.editor.history.can_redo();
        let (ln, col) = active_tab
            .editor
            .buffer
            .line_col_1based(active_tab.editor.selection.head);
        let words = active_tab.cached_word_count;
        let chars = active_tab.editor.buffer.len_chars();
        let zoom_pct = ((self.base_font_size / 16.0) * 100.0).round() as u32;
        let outline_items = active_tab.parsed.outline.clone();
        let active_line = active_tab
            .editor
            .buffer
            .byte_to_line(active_tab.editor.selection.head);
        let tab_count = self.tabs.len();
        let active_tab_idx = self.tabs.active_index();
        let tab_items: Vec<(usize, u64, String, bool, bool)> = self
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .map(|(idx, t)| {
                (
                    idx,
                    t.id,
                    t.tab_label(),
                    t.editor.is_dirty(),
                    t.external_change.is_some(),
                )
            })
            .collect();
        let active_external_change = active_tab
            .external_change
            .map(|kind| (active_tab.id, active_tab.tab_label(), kind));
        let pending_close_info = self.tabs.pending_close_tab_id.and_then(|id| {
            self.tabs
                .find_by_id(id)
                .map(|(_, t)| (id, t.tab_label()))
        });
        let find_query = active_tab.editor.find_query.clone();
        let find_match_count = active_tab.editor.find_matches.len();
        let find_active_match = active_tab.editor.active_match;

        let focused_inline_math_err = {
            let sel = active_tab.editor.selection.range();
            let probe_end = (sel.end + 1).min(active_tab.editor.buffer.len_bytes());
            let focused_latex = active_tab
                .parsed
                .inlines_in(sel.start..probe_end)
                .into_iter()
                .find_map(|span| match &span.kind {
                    InlineKind::InlineMath { latex }
                        if sel.start <= span.range.end && sel.end >= span.range.start =>
                    {
                        Some(latex.clone())
                    }
                    _ => None,
                });
            focused_latex.and_then(|latex| {
                let opts = MathRenderOptions {
                    font_size_px: self.base_font_size,
                    color_rgb: theme.text_rgb,
                    scale_factor: window.scale_factor(),
                    display_mode: false,
                };
                self.math_cache
                    .get_or_render(MathEngine::global(), &latex, opts)
                    .err()
                    .map(|diag| format!("Inline math error: {}", diag.message))
            })
        };

        let (status_display, is_link_preview) =
            if let Some((_, preview)) = self.hovered_link.as_ref() {
                (preview.clone(), true)
            } else if let Some(msg) = self.status_message.as_ref() {
                (msg.clone(), false)
            } else if let Some(err) = focused_inline_math_err {
                (StatusMessage::error(err), false)
            } else {
                (
                    StatusMessage::info("Ctrl+T New Tab · Ctrl+W Close · Ctrl+Shift+E PDF"),
                    false,
                )
            };

        let toolbar_btn = |label: &'static str, enabled: bool| {
            div()
                .px_2()
                .py_0p5()
                .rounded(px(5.0))
                .text_size(px(12.5))
                .font_family(SharedString::from(PROSE_FONT))
                .text_color(if enabled {
                    theme.text
                } else {
                    theme.syntax_marker
                })
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(theme.surface_hover))
                })
                .child(label)
        };

        let dragged_tab_id = self.tab_drag.map(|s| s.dragged_tab_id);
        let effective_target_slot = self.tab_drag.and_then(|s| {
            s.target_slot
                .and_then(|slot| self.tabs.effective_drop_slot(s.dragged_tab_id, slot))
        });
        let workspace_weak = cx.entity().downgrade();

        // Sleek 34px Tab Strip
        let tab_bar = div()
            .id("tab-bar")
            .h(px(34.0))
            .w_full()
            .px(px(6.0))
            .bg(theme.chrome_bg)
            .border_b_1()
            .border_color(theme.border)
            .flex()
            .flex_row()
            .items_end()
            .overflow_hidden()
            .on_drag_move(cx.listener(
                |this, event: &DragMoveEvent<DraggedTab>, _window, cx| {
                    let dragged_id = event.drag(cx).tab_id;
                    if !event.bounds.contains(&event.event.position) {
                        this.update_tab_drag_target(dragged_id, None, cx);
                    } else if event.event.position.x < event.bounds.left() + px(8.0) {
                        this.update_tab_drag_target(dragged_id, Some(0), cx);
                    }
                },
            ))
            .on_drop(cx.listener(Self::on_tab_drop))
            .children(
                tab_items
                    .into_iter()
                    .map(|(idx, tab_id, label, is_dirty, has_ext_change)| {
                        let is_active = idx == active_tab_idx;
                        let is_being_dragged = dragged_tab_id == Some(tab_id);
                        let show_left_indicator = effective_target_slot == Some(idx);
                        let show_right_indicator =
                            idx + 1 == tab_count && effective_target_slot == Some(tab_count);
                        let drag_payload = DraggedTab {
                            tab_id,
                            label: label.clone(),
                            is_dirty,
                            has_ext_change,
                            theme,
                        };
                        let ws_for_drag = workspace_weak.clone();

                        div()
                            .relative()
                            .h_full()
                            .pt_1()
                            .px(px(2.0))
                            .max_w(px(214.0))
                            .flex()
                            .items_end()
                            .on_drag_move(cx.listener(
                                move |this, event: &DragMoveEvent<DraggedTab>, _window, cx| {
                                    if event.bounds.contains(&event.event.position) {
                                        let mid_x =
                                            event.bounds.left() + event.bounds.size.width * 0.5;
                                        let slot = if event.event.position.x < mid_x {
                                            idx
                                        } else {
                                            idx + 1
                                        };
                                        this.update_tab_drag_target(
                                            event.drag(cx).tab_id,
                                            Some(slot),
                                            cx,
                                        );
                                    }
                                },
                            ))
                            .when(show_left_indicator, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(-1.0))
                                        .top(px(7.0))
                                        .bottom(px(3.0))
                                        .w(px(2.0))
                                        .rounded(px(1.0))
                                        .bg(theme.accent),
                                )
                            })
                            .when(show_right_indicator, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .right(px(-1.0))
                                        .top(px(7.0))
                                        .bottom(px(3.0))
                                        .w(px(2.0))
                                        .rounded(px(1.0))
                                        .bg(theme.accent),
                                )
                            })
                            .child(
                                div()
                                    .id(("doc-tab", tab_id))
                                    .h(px(29.0))
                                    .max_w(px(210.0))
                                    .pl_2p5()
                                    .pr_1p5()
                                    .rounded_t(px(6.0))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .cursor_pointer()
                                    .border_t_2()
                                    .border_l_1()
                                    .border_r_1()
                                    .when(is_active, |d| {
                                        d.bg(theme.bg)
                                            .border_color(theme.border)
                                            .border_t_2()
                                            .border_color(theme.border)
                                    })
                                    .when(!is_active, |d| {
                                        d.bg(theme.surface.opacity(0.6))
                                            .border_color(transparent_black())
                                            .hover(move |s| s.bg(theme.surface_hover))
                                    })
                                    .when(is_being_dragged, |d| d.opacity(0.4))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            this.select_tab_index(idx, window, cx);
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Middle,
                                        cx.listener(move |this, _, window, cx| {
                                            this.request_close_tab_by_id(tab_id, window, cx);
                                        }),
                                    )
                                    .when(tab_count > 1, |d| {
                                        d.on_drag(drag_payload, move |drag, _offset, _window, cx| {
                                            let _ = ws_for_drag.update(cx, |this, cx| {
                                                this.tab_drag = Some(TabDragState {
                                                    dragged_tab_id: drag.tab_id,
                                                    target_slot: None,
                                                });
                                                cx.notify();
                                            });
                                            cx.new(|_| TabDragPreview { tab: drag.clone() })
                                        })
                                    })
                                    .when(is_dirty && !has_ext_change, |d| {
                                        // Unsaved-changes indicator dot
                                        d.child(
                                            div()
                                                .size(px(6.0))
                                                .flex_shrink_0()
                                                .rounded(px(3.0))
                                                .bg(theme.accent),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(if is_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if is_active {
                                                theme.heading
                                            } else {
                                                theme.muted
                                            })
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(label),
                                    )
                                    .when(has_ext_change, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme.math_error)
                                                .child("!"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("tab-close", tab_id))
                                            .size(px(18.0))
                                            .rounded(px(4.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.0))
                                            .text_color(theme.muted)
                                            .hover(move |s| {
                                                s.bg(theme.surface_hover).text_color(theme.heading)
                                            })
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.request_close_tab_by_id(tab_id, window, cx);
                                            }))
                                            .child("×"),
                                    ),
                            )
                    }),
            )
            .child(
                // Trailing drop zone hosting `+` and `Open` buttons (dropping here moves tab to end)
                div()
                    .flex_1()
                    .h_full()
                    .pt_1()
                    .pl(px(2.0))
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap_1()
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedTab>, _window, cx| {
                            if event.bounds.contains(&event.event.position) {
                                this.update_tab_drag_target(
                                    event.drag(cx).tab_id,
                                    Some(tab_count),
                                    cx,
                                );
                            }
                        },
                    ))
                    .child(
                        // Compact `+` New Tab button
                        div()
                            .id("new-tab-btn")
                            .size(px(26.0))
                            .flex_shrink_0()
                            .mb_0p5()
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(15.0))
                            .text_color(theme.muted)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover).text_color(theme.heading))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.new_file(&NewFile, window, cx);
                            }))
                            .child("+"),
                    )
                    .child(
                        // Sibling `Open` button directly alongside `+` in the Tab Bar
                        div()
                            .id("open-tab-btn")
                            .h(px(26.0))
                            .flex_shrink_0()
                            .mb_0p5()
                            .px_2()
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.0))
                            .text_color(theme.muted)
                            .cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover).text_color(theme.heading))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_file(&OpenFile, window, cx);
                            }))
                            .child("Open"),
                    ),
            );

        // Unobtrusive inline banner when the active file changed or was deleted on disk
        let external_change_banner =
            active_external_change.map(|(tab_id, tab_name, change_kind)| {
                let (message, primary_label, secondary_label) = match change_kind {
                    ExternalChange::ModifiedOnDisk => (
                        format!(
                            "\"{tab_name}\" changed on disk while you have unsaved edits."
                        ),
                        "Reload from Disk",
                        "Keep Mine",
                    ),
                    ExternalChange::DeletedOnDisk => (
                        format!("\"{tab_name}\" was removed from disk."),
                        "Save",
                        "Dismiss",
                    ),
                };

                div()
                    .w_full()
                    .px_4()
                    .py_1p5()
                    .bg(theme.surface)
                    .border_b_1()
                    .border_color(theme.math_error.opacity(0.45))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(theme.heading)
                            .child(message),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("ext-change-primary")
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(theme.accent)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(white())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        match change_kind {
                                            ExternalChange::ModifiedOnDisk => {
                                                this.reload_tab_from_disk(tab_id, window, cx);
                                            }
                                            ExternalChange::DeletedOnDisk => {
                                                this.save_file(&SaveFile, window, cx);
                                            }
                                        }
                                    }))
                                    .child(primary_label),
                            )
                            .child(
                                div()
                                    .id("ext-change-secondary")
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .text_size(px(12.0))
                                    .text_color(theme.muted)
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(theme.surface_hover).text_color(theme.text)
                                    })
                                    .on_click(cx.listener(move |this, _, _window, cx| {
                                        this.tabs.dismiss_external_change(tab_id);
                                        cx.notify();
                                    }))
                                    .child(secondary_label),
                            ),
                    )
            });

        // Unobtrusive inline confirmation banner when closing a tab with unsaved changes
        let close_confirm_banner = pending_close_info.map(|(tab_id, tab_name)| {
            div()
                .w_full()
                .px_4()
                .py_1p5()
                .bg(theme.surface)
                .border_b_1()
                .border_color(theme.accent.opacity(0.45))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(theme.heading)
                        .child(format!(
                            "Save changes to \"{tab_name}\" before closing?"
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id("confirm-save-close")
                                .px_2p5()
                                .py_0p5()
                                .rounded(px(5.0))
                                .bg(theme.accent)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(white())
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_save_and_close(tab_id, window, cx);
                                }))
                                .child("Save"),
                        )
                        .child(
                            div()
                                .id("confirm-discard-close")
                                .px_2p5()
                                .py_0p5()
                                .rounded(px(5.0))
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.bg)
                                .text_size(px(12.0))
                                .text_color(theme.math_error)
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_discard_and_close(tab_id, window, cx);
                                }))
                                .child("Discard"),
                        )
                        .child(
                            div()
                                .id("confirm-cancel-close")
                                .px_2p5()
                                .py_0p5()
                                .rounded(px(5.0))
                                .text_size(px(12.0))
                                .text_color(theme.muted)
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover).text_color(theme.text))
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.tabs.cancel_pending_close();
                                    cx.notify();
                                }))
                                .child("Cancel"),
                        ),
                )
        });

        // Active Document Toolbar (strictly actions on the currently active tab)
        let header = div()
            .h(px(36.0))
            .w_full()
            .px_3()
            .bg(theme.bg)
            .border_b_1()
            .border_color(theme.divider)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                // Left: Active document persistence & export
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(toolbar_btn("Save", can_save).when(can_save, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.save_file(&SaveFile, window, cx);
                            }),
                        )
                    }))
                    .child(
                        toolbar_btn("Export ▾", true)
                            .when(self.show_pdf_menu, |d| d.bg(theme.surface_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _window, cx| {
                                    this.show_pdf_menu = !this.show_pdf_menu;
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .child(
                // Center: Quick format pills
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(toolbar_btn("H1", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.heading_1(&Heading1, w, cx)),
                    ))
                    .child(toolbar_btn("H2", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.heading_2(&Heading2, w, cx)),
                    ))
                    .child(
                        toolbar_btn("B", true)
                            .font_weight(FontWeight::BOLD)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, w, cx| {
                                    this.toggle_bold(&ToggleBold, w, cx);
                                }),
                            ),
                    )
                    .child(toolbar_btn("I", true).italic().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.toggle_italic(&ToggleItalic, w, cx)),
                    ))
                    .child(
                        toolbar_btn("<>", true)
                            .font_family(SharedString::from(MONO_FONT))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, w, cx| {
                                    this.toggle_inline_code(&ToggleInlineCode, w, cx);
                                }),
                            ),
                    )
                    .child(toolbar_btn("∑ Math", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| {
                            this.insert_math_block(&InsertMathBlock, w, cx);
                        }),
                    ))
                    .child(toolbar_btn("Diagram", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| {
                            this.insert_mermaid(&InsertMermaid, w, cx);
                        }),
                    ))
                    .child(toolbar_btn("Table", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.insert_table(&InsertTable, w, cx)),
                    )),
            )
            .child(
                // Right: Active document history & search
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(toolbar_btn("↶ Undo", can_undo).when(can_undo, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.undo(&Undo, w, cx)),
                        )
                    }))
                    .child(toolbar_btn("↷ Redo", can_redo).when(can_redo, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.redo(&Redo, w, cx)),
                        )
                    }))
                    .child(toolbar_btn("Find", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.toggle_find(&ToggleFind, w, cx)),
                    ))
                    .when(!show_custom_titlebar, |d| {
                        d.child(
                            toolbar_btn(
                                if self.theme_mode.is_dark() {
                                    "☀ Light"
                                } else {
                                    "☾ Dark"
                                },
                                true,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, w, cx| this.toggle_theme(&ToggleTheme, w, cx)),
                            ),
                        )
                    }),
            );

        // Compact export dropdown bar (shown when `Export ▾` is clicked)
        let pdf_menu_bar = self.show_pdf_menu.then(|| {
            div()
                .w_full()
                .px_3()
                .py_1()
                .bg(theme.surface)
                .border_b_1()
                .border_color(theme.border)
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted)
                        .child("Export:"),
                )
                .child(
                    toolbar_btn("PDF", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.export_pdf(&ExportPdf, w, cx)),
                    ),
                )
                .child(
                    toolbar_btn("PDF + TOC", true)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.accent)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| {
                                this.export_pdf_with_toc(&ExportPdfWithToc, w, cx);
                            }),
                        ),
                )
                .child(
                    toolbar_btn("DOCX", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.export_docx(&ExportDocx, w, cx)),
                    ),
                )
                .child(
                    toolbar_btn("DOCX (Math Images)", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| {
                            this.export_docx_math_images(&ExportDocxMathImages, w, cx);
                        }),
                    ),
                )
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(14.0))
                        .bg(theme.border),
                )
                .child(
                    toolbar_btn("Insert [TOC]", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| this.insert_toc(&InsertToc, w, cx)),
                    ),
                )
                .child(
                    toolbar_btn("Insert Front-Matter", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, w, cx| {
                            this.insert_front_matter(&InsertFrontMatter, w, cx);
                        }),
                    ),
                )
                .child(
                    toolbar_btn("✕", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _w, cx| {
                            this.show_pdf_menu = false;
                            cx.notify();
                        }),
                    ),
                )
        });

        // Optional Find bar
        let find_bar = self.show_find_bar.then(|| {
            let pos_label = if find_query.is_empty() {
                "Type to search…".to_string()
            } else if find_match_count == 0 {
                "No matches".to_string()
            } else {
                format!(
                    "{} / {}",
                    find_active_match.map(|i| i + 1).unwrap_or(1),
                    find_match_count
                )
            };
            div()
                .w_full()
                .px_4()
                .py_1p5()
                .bg(theme.surface)
                .border_b_1()
                .border_color(theme.border)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme.muted)
                                .child("Find:"),
                        )
                        .child(
                            div()
                                .min_w(px(220.0))
                                .px_2()
                                .py_0p5()
                                .rounded(px(4.0))
                                .bg(theme.bg)
                                .border_1()
                                .border_color(theme.accent)
                                .text_size(px(13.0))
                                .font_family(SharedString::from(MONO_FONT))
                                .text_color(theme.text)
                                .child(if find_query.is_empty() {
                                    " ".to_string()
                                } else {
                                    find_query
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme.muted)
                                .child(pos_label),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(toolbar_btn("Prev", find_match_count > 0).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.find_prev(&FindPrev, w, cx)),
                        ))
                        .child(toolbar_btn("Next", find_match_count > 0).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.find_next(&FindNext, w, cx)),
                        ))
                        .child(toolbar_btn("✕", true).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.escape(&Escape, w, cx)),
                        )),
                )
        });

        // Optional Outline / TOC sidebar (vertically scrollable for long documents)
        let outline_sidebar = self.show_outline.then(|| {
            div()
                .id("outline-sidebar")
                .w(px(230.0))
                .h_full()
                .bg(theme.chrome_bg)
                .border_r_1()
                .border_color(theme.border)
                .p_3()
                .flex()
                .flex_col()
                .gap_1()
                .overflow_y_scroll()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted)
                        .pb_2()
                        .child("OUTLINE"),
                )
                .children(if outline_items.is_empty() {
                    vec![
                        div()
                            .text_size(px(12.0))
                            .text_color(theme.syntax_marker)
                            .italic()
                            .child("No headings yet")
                            .into_any_element(),
                    ]
                } else {
                    outline_items
                        .into_iter()
                        .map(|item| {
                            let indent = ((item.level.saturating_sub(1)) as f32) * 12.0;
                            let is_active = item.line_idx == active_line;
                            let target_byte = item.byte_offset;
                            div()
                                .pl(px(indent + 6.0))
                                .pr_2()
                                .py_1()
                                .rounded(px(5.0))
                                .text_size(px(12.5))
                                .text_color(if is_active {
                                    theme.accent
                                } else {
                                    theme.text
                                })
                                .when(is_active, |d| {
                                    d.bg(theme.surface).font_weight(FontWeight::SEMIBOLD)
                                })
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, w, cx| {
                                        this.jump_to_byte(target_byte, w, cx);
                                    }),
                                )
                                .child(if item.title.is_empty() {
                                    "(Untitled)".to_string()
                                } else {
                                    item.title
                                })
                                .into_any_element()
                        })
                        .collect()
                })
        });

        // Bottom subtle status bar
        let warn_color: Hsla = if theme.mode.is_dark() {
            rgb(0xfbbf24).into()
        } else {
            rgb(0xb45309).into()
        };
        let status_pill = match status_display.tone {
            StatusTone::Error => div()
                .px_2()
                .rounded(px(4.0))
                .bg(theme.math_error.opacity(0.10))
                .border_1()
                .border_color(theme.math_error.opacity(0.28))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.math_error)
                .child(status_display.text),
            StatusTone::Warning => div()
                .px_2()
                .rounded(px(4.0))
                .bg(warn_color.opacity(0.12))
                .border_1()
                .border_color(warn_color.opacity(0.30))
                .font_weight(FontWeight::MEDIUM)
                .text_color(warn_color)
                .child(status_display.text),
            StatusTone::Info if is_link_preview => div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .child(status_display.text),
            StatusTone::Info => div().text_color(theme.muted).child(status_display.text),
        };

        let (diag_errors, diag_warnings) = self.tabs.active().diagnostic_counts();
        let diag_pill = (diag_errors > 0 || diag_warnings > 0).then(|| {
            let label = match (diag_errors, diag_warnings) {
                (e, 0) => format!("● {e} {}", if e == 1 { "error" } else { "errors" }),
                (0, w) => format!("▲ {w} {}", if w == 1 { "warning" } else { "warnings" }),
                (e, w) => format!(
                    "● {e} {} · ▲ {w} {}",
                    if e == 1 { "error" } else { "errors" },
                    if w == 1 { "warning" } else { "warnings" }
                ),
            };
            let color = if diag_errors > 0 {
                theme.math_error
            } else {
                warn_color
            };
            div()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(color.opacity(0.10))
                .border_1()
                .border_color(color.opacity(0.28))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .cursor_pointer()
                .hover(move |s| s.bg(color.opacity(0.18)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, w, cx| this.step_diagnostic(true, w, cx)),
                )
                .child(label)
        });

        let git_change_count = self.tabs.active().git_hunks.len();
        let git_pill = (git_change_count > 0).then(|| {
            let color = theme.git_modified;
            let label = if git_change_count == 1 {
                "± 1 change".to_string()
            } else {
                format!("± {git_change_count} changes")
            };
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.0))
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(color.opacity(0.10))
                .border_1()
                .border_color(color.opacity(0.28))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(
                    div()
                        .px(px(2.0))
                        .cursor_pointer()
                        .hover(move |s| s.opacity(0.8))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.step_git_change(true, w, cx)),
                        )
                        .child(label),
                )
                .child(
                    div()
                        .px(px(3.0))
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(color.opacity(0.18)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.step_git_change(false, w, cx)),
                        )
                        .child("↑"),
                )
                .child(
                    div()
                        .px(px(3.0))
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(color.opacity(0.18)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| this.step_git_change(true, w, cx)),
                        )
                        .child("↓"),
                )
        });

        let status_bar = div()
            .h(px(26.0))
            .w_full()
            .px_3()
            .bg(theme.chrome_bg)
            .border_t_1()
            .border_color(theme.border)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .text_size(px(11.5))
            .text_color(theme.muted)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(format!(
                        "Ln {ln}, Col {col}   ·   {words} words   ·   {chars} chars   ·   {tab_count} {}",
                        if tab_count == 1 { "tab" } else { "tabs" }
                    ))
                    .children(git_pill)
                    .children(diag_pill),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(status_pill)
                    .child(format!("·   {zoom_pct}%   ·   Markdown + LaTeX")),
            );

        // Native-feeling Titlebar:
        // - Linux (Wayland CSD): custom drag bar + right-side Min/Max/Close
        // - Windows: custom drag bar + right-side Min/Max/Close (with Windows 11 Snap Layout areas)
        // - macOS: transparent titlebar padded on the left (~78px) for native traffic lights
        let titlebar = show_custom_titlebar.then(|| {
            let is_macos = cfg!(target_os = "macos");
            let max_glyph = if is_maximized { "❐" } else { "□" };
            let win_btn = |id: &'static str, glyph: &'static str, area: WindowControlArea| {
                div()
                    .id(id)
                    .w(px(36.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.5))
                    .text_color(theme.muted)
                    .cursor_pointer()
                    .window_control_area(area)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(glyph)
            };

            div()
                .id("window-titlebar")
                .h(px(34.0))
                .w_full()
                .pl(if is_macos { px(78.0) } else { px(12.0) })
                .pr(if is_macos { px(12.0) } else { px(6.0) })
                .bg(theme.chrome_bg)
                .border_b_1()
                .border_color(theme.divider)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(MouseButton::Left, |event, window, _cx| {
                    if event.click_count >= 2 {
                        window.zoom_window();
                    } else if !cfg!(target_os = "macos") {
                        window.start_window_move();
                    }
                })
                .on_mouse_down(MouseButton::Right, |event, window, _cx| {
                    window.show_window_menu(event.position);
                })
                .child(
                    // Left: Brand mark
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(if let Some(icon) = titlebar_icon_image() {
                            img(icon).size(px(18.0)).into_any_element()
                        } else {
                            div()
                                .size(px(10.0))
                                .rounded(px(3.0))
                                .bg(theme.accent)
                                .into_any_element()
                        })
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.heading)
                                .child("Mark"),
                        ),
                )
                .child(
                    // Right: Workspace theme toggle (+ Min/Max/Close on non-macOS platforms)
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id("titlebar-theme-btn")
                                .px_2()
                                .py_0p5()
                                .rounded(px(5.0))
                                .text_size(px(12.0))
                                .text_color(theme.muted)
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.surface_hover).text_color(theme.heading))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_theme(&ToggleTheme, window, cx);
                                }))
                                .child(if self.theme_mode.is_dark() {
                                    "☀ Light"
                                } else {
                                    "☾ Dark"
                                }),
                        )
                        .when(!is_macos, |d| {
                            d.child(div().w(px(1.0)).h(px(14.0)).mx_1().bg(theme.border))
                                .when(controls.minimize, |d| {
                                    d.child(
                                        win_btn("win-min", "─", WindowControlArea::Min)
                                            .hover(move |s| {
                                                s.bg(theme.surface_hover).text_color(theme.text)
                                            })
                                            .on_click(|_, window, _| {
                                                window.minimize_window();
                                            }),
                                    )
                                })
                                .when(controls.maximize, |d| {
                                    d.child(
                                        win_btn("win-max", max_glyph, WindowControlArea::Max)
                                            .hover(move |s| {
                                                s.bg(theme.surface_hover).text_color(theme.text)
                                            })
                                            .on_click(|_, window, _| {
                                                window.zoom_window();
                                            }),
                                    )
                                })
                                .child(
                                    win_btn("win-close", "✕", WindowControlArea::Close)
                                        .hover(|s| s.bg(rgb(0xe11d48)).text_color(white()))
                                        .on_click(|_, window, _| {
                                            window.remove_window();
                                        }),
                                )
                        }),
                )
        });

        let git_preview_card = self.hovered_git_gutter.as_ref().and_then(|hg| {
            let tab = self.tabs.active();
            let mut old_lines: Vec<String> = Vec::new();
            for &h_idx in &hg.hunk_indices {
                if let Some(hunk) = tab.git_hunks.get(h_idx) {
                    old_lines.extend(hunk.old_lines.iter().cloned());
                }
            }
            if old_lines.is_empty() {
                return None;
            }
            let (header, shown, truncated) = format_previous_preview(hg.kind, &old_lines, 10);
            let vp = self.layout_snapshot.viewport_bounds;
            let vp_left = f32::from(vp.left());
            let vp_top = f32::from(vp.top());
            let vp_w = f32::from(vp.size.width);
            let vp_h = f32::from(vp.size.height);
            if vp_w <= 0.0 || vp_h <= 0.0 {
                return None;
            }

            let gutter_right = f32::from(hg.bounds.right()) - vp_left;
            let gutter_top = f32::from(hg.bounds.top()) - vp_top;
            let gutter_bottom = f32::from(hg.bounds.bottom()) - vp_top;
            let card_max_w = (vp_w - 32.0).clamp(220.0, 520.0);
            let card_left = (gutter_right + 8.0).clamp(12.0, (vp_w - card_max_w - 16.0).max(12.0));
            let est_h =
                38.0 + shown.len() as f32 * 18.0 + if truncated > 0 { 18.0 } else { 0.0 };
            let place_above = gutter_top >= est_h + 14.0;

            let accent = match hg.kind {
                GitChangeKind::Deleted => theme.git_deleted,
                GitChangeKind::Modified => theme.git_modified,
                GitChangeKind::Added => theme.git_added,
            };

            let mut card = div()
                .absolute()
                .left(px(card_left))
                .max_w(px(card_max_w))
                .rounded(px(6.0))
                .bg(theme.surface)
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .shadow(vec![
                    BoxShadow::new(
                        px(0.0),
                        px(3.0),
                        Hsla {
                            h: 0.0,
                            s: 0.0,
                            l: 0.0,
                            a: if theme.mode.is_dark() { 0.36 } else { 0.16 },
                        },
                    )
                    .blur_radius(px(10.0)),
                ]);

            if place_above {
                card = card.bottom(px((vp_h - gutter_top + 6.0).clamp(8.0, (vp_h - 40.0).max(8.0))));
            } else {
                card = card.top(px((gutter_bottom + 6.0).clamp(8.0, (vp_h - 48.0).max(8.0))));
            }

            let mut body = div()
                .px(px(10.0))
                .py(px(7.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .font_family(SharedString::from(MONO_FONT))
                .text_size(px(11.5))
                .line_height(px(16.5))
                .text_color(theme.text);

            for line in shown {
                let text = if line.is_empty() {
                    "\u{00A0}".to_string()
                } else {
                    line
                };
                body = body.child(div().w_full().child(text));
            }
            if truncated > 0 {
                body = body.child(
                    div()
                        .pt(px(3.0))
                        .font_family(SharedString::from(PROSE_FONT))
                        .text_size(px(11.0))
                        .text_color(theme.muted)
                        .child(if truncated == 1 {
                            "… +1 more line".to_string()
                        } else {
                            format!("… +{truncated} more lines")
                        }),
                );
            }

            Some(
                card.child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .bg(accent.opacity(0.09))
                        .border_b_1()
                        .border_color(theme.divider)
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(accent)
                        .child(div().size(px(6.0)).rounded(px(3.0)).bg(accent))
                        .child(header),
                )
                .child(body),
            )
        });

        let workspace_content = div()
            .id("mark-workspace")
            .key_context("MarkEditor")
            .track_focus(&self.focus_handle(cx))
            .font_family(SharedString::from(PROSE_FONT))
            .bg(theme.bg)
            .text_color(theme.text)
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .cursor(CursorStyle::Arrow)
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_2().border_color(theme.accent)
            })
            .on_drop(cx.listener(Self::on_external_paths_drop))
            .on_drop(cx.listener(|this, _: &DraggedTab, _window, cx| {
                if this.tab_drag.take().is_some() {
                    cx.notify();
                }
            }))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_mouse_move(cx.listener(Self::on_workspace_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
            // Bind all actions
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_backward))
            .on_action(cx.listener(Self::delete_word_forward))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::insert_hard_break))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::shift_tab))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::toggle_bold))
            .on_action(cx.listener(Self::toggle_italic))
            .on_action(cx.listener(Self::toggle_strike))
            .on_action(cx.listener(Self::toggle_inline_code))
            .on_action(cx.listener(Self::toggle_inline_math))
            .on_action(cx.listener(Self::insert_link))
            .on_action(cx.listener(Self::insert_code_block))
            .on_action(cx.listener(Self::insert_math_block))
            .on_action(cx.listener(Self::insert_mermaid))
            .on_action(cx.listener(Self::insert_table))
            .on_action(cx.listener(Self::insert_hr))
            .on_action(cx.listener(Self::insert_toc))
            .on_action(cx.listener(Self::insert_front_matter))
            .on_action(cx.listener(Self::heading_1))
            .on_action(cx.listener(Self::heading_2))
            .on_action(cx.listener(Self::heading_3))
            .on_action(cx.listener(Self::heading_4))
            .on_action(cx.listener(Self::heading_5))
            .on_action(cx.listener(Self::heading_6))
            .on_action(cx.listener(Self::paragraph))
            .on_action(cx.listener(Self::toggle_blockquote))
            .on_action(cx.listener(Self::toggle_bullet_list))
            .on_action(cx.listener(Self::toggle_ordered_list))
            .on_action(cx.listener(Self::toggle_task_list))
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::save_file))
            .on_action(cx.listener(Self::save_file_as))
            .on_action(cx.listener(Self::export_pdf))
            .on_action(cx.listener(Self::export_pdf_with_toc))
            .on_action(cx.listener(Self::export_docx))
            .on_action(cx.listener(Self::export_docx_math_images))
            .on_action(cx.listener(Self::close_tab_action))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::prev_tab))
            .on_action(cx.listener(Self::select_tab_1))
            .on_action(cx.listener(Self::select_tab_2))
            .on_action(cx.listener(Self::select_tab_3))
            .on_action(cx.listener(Self::select_tab_4))
            .on_action(cx.listener(Self::select_tab_5))
            .on_action(cx.listener(Self::select_tab_6))
            .on_action(cx.listener(Self::select_tab_7))
            .on_action(cx.listener(Self::select_tab_8))
            .on_action(cx.listener(Self::select_tab_9))
            .on_action(cx.listener(Self::toggle_theme))
            .on_action(cx.listener(Self::toggle_outline))
            .on_action(cx.listener(Self::toggle_find))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_prev))
            .on_action(cx.listener(Self::next_diagnostic))
            .on_action(cx.listener(Self::prev_diagnostic))
            .on_action(cx.listener(Self::next_git_change))
            .on_action(cx.listener(Self::prev_git_change))
            .on_action(cx.listener(Self::zoom_in))
            .on_action(cx.listener(Self::zoom_out))
            .on_action(cx.listener(Self::zoom_reset))
            .on_action(cx.listener(Self::escape))
            .children(titlebar)
            .child(tab_bar)
            .children(close_confirm_banner)
            .children(external_change_banner)
            .child(header)
            .children(pdf_menu_bar)
            .children(find_bar)
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    .children(outline_sidebar)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h_full()
                            .bg(theme.bg)
                            .cursor(if self.scrollbar_hovered
                                || self.scrollbar_drag.is_some()
                                || self.hovered_git_gutter.is_some()
                            {
                                CursorStyle::Arrow
                            } else if self.hovered_link.is_some()
                                || self.hovered_table_action.is_some()
                            {
                                CursorStyle::PointingHand
                            } else {
                                CursorStyle::IBeam
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(Self::on_editor_mouse_down),
                            )
                            .on_mouse_move(cx.listener(Self::on_editor_mouse_move))
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(Self::on_editor_mouse_up),
                            )
                            .on_scroll(cx.listener(Self::on_scroll_wheel))
                            .child(MarkdownEditorElement {
                                workspace: cx.entity(),
                            })
                            .child(
                                // Outline sidebar toggle anchored at top-left of the editor viewport
                                div()
                                    .id("viewport-outline-btn")
                                    .absolute()
                                    .top(px(10.0))
                                    .left(px(10.0))
                                    .size(px(28.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(13.0))
                                    .text_color(if self.show_outline {
                                        theme.heading
                                    } else {
                                        theme.muted
                                    })
                                    .bg(if self.show_outline {
                                        theme.surface.opacity(0.9)
                                    } else {
                                        theme.bg.opacity(0.85)
                                    })
                                    .border_1()
                                    .border_color(if self.show_outline {
                                        theme.border
                                    } else {
                                        theme.divider
                                    })
                                    .cursor_pointer()
                                    .hover(move |s| {
                                        s.bg(theme.surface_hover)
                                            .border_color(theme.border)
                                            .text_color(theme.heading)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_outline(&ToggleOutline, window, cx);
                                    }))
                                    .child("☰"),
                            )
                            .children(git_preview_card),
                    ),
            )
            .child(status_bar);

        // Client-side window chrome (shadow, rounding, and 8-direction resize edges on Wayland).
        let shadow_size = px(8.0);
        let rounding = px(10.0);
        let border_size = px(1.0);

        match decorations {
            Decorations::Server => div()
                .id("window-backdrop")
                .size_full()
                .child(workspace_content),
            Decorations::Client { tiling } => {
                if tiling.is_tiled() || is_maximized {
                    window.set_client_inset(px(0.0));
                } else {
                    window.set_client_inset(shadow_size);
                }
                let inset = if tiling.is_tiled() || is_maximized {
                    px(0.0)
                } else {
                    shadow_size
                };

                div()
                    .id("window-backdrop")
                    .bg(transparent_black())
                    .size_full()
                    .when(!tiling.top && !is_maximized, |d| d.pt(inset))
                    .when(!tiling.bottom && !is_maximized, |d| d.pb(inset))
                    .when(!tiling.left && !is_maximized, |d| d.pl(inset))
                    .when(!tiling.right && !is_maximized, |d| d.pr(inset))
                    .child(
                        canvas(
                            |_bounds, window, _cx| {
                                window.insert_hitbox(
                                    Bounds::new(
                                        point(px(0.0), px(0.0)),
                                        window.window_bounds().get_bounds().size,
                                    ),
                                    HitboxBehavior::Normal,
                                )
                            },
                            move |_bounds, hitbox, window, _cx| {
                                if is_maximized {
                                    return;
                                }
                                let mouse = window.mouse_position();
                                let win_size = window.window_bounds().get_bounds().size;
                                let Some(edge) = resize_edge(mouse, shadow_size, win_size) else {
                                    return;
                                };
                                window.set_cursor_style(
                                    match edge {
                                        ResizeEdge::Top | ResizeEdge::Bottom => {
                                            CursorStyle::ResizeUpDown
                                        }
                                        ResizeEdge::Left | ResizeEdge::Right => {
                                            CursorStyle::ResizeLeftRight
                                        }
                                        ResizeEdge::TopLeft | ResizeEdge::BottomRight => {
                                            CursorStyle::ResizeUpLeftDownRight
                                        }
                                        ResizeEdge::TopRight | ResizeEdge::BottomLeft => {
                                            CursorStyle::ResizeUpRightDownLeft
                                        }
                                    },
                                    &hitbox,
                                );
                            },
                        )
                        .size_full()
                        .absolute(),
                    )
                    .on_mouse_move(|_e, window, _cx| window.refresh())
                    .on_mouse_down(MouseButton::Left, move |e, window, _cx| {
                        if is_maximized {
                            return;
                        }
                        let win_size = window.window_bounds().get_bounds().size;
                        if let Some(edge) = resize_edge(e.position, shadow_size, win_size) {
                            window.start_window_resize(edge);
                        }
                    })
                    .child(
                        workspace_content
                            .on_mouse_move(|_e, _, cx| cx.stop_propagation())
                            .border_color(theme.border)
                            .when(!(tiling.top || tiling.left || is_maximized), |d| {
                                d.rounded_tl(rounding)
                            })
                            .when(!(tiling.top || tiling.right || is_maximized), |d| {
                                d.rounded_tr(rounding)
                            })
                            .when(!(tiling.bottom || tiling.left || is_maximized), |d| {
                                d.rounded_bl(rounding)
                            })
                            .when(!(tiling.bottom || tiling.right || is_maximized), |d| {
                                d.rounded_br(rounding)
                            })
                            .when(!tiling.top && !is_maximized, |d| d.border_t(border_size))
                            .when(!tiling.bottom && !is_maximized, |d| d.border_b(border_size))
                            .when(!tiling.left && !is_maximized, |d| d.border_l(border_size))
                            .when(!tiling.right && !is_maximized, |d| d.border_r(border_size))
                            .when(!tiling.is_tiled() && !is_maximized, |d| {
                                d.shadow(vec![
                                    BoxShadow::new(
                                        px(0.0),
                                        px(2.0),
                                        Hsla {
                                            h: 0.0,
                                            s: 0.0,
                                            l: 0.0,
                                            a: 0.28,
                                        },
                                    )
                                    .blur_radius(shadow_size),
                                ])
                            }),
                    )
            }
        }
    }
}

fn resize_edge(pos: Point<Pixels>, shadow_size: Pixels, size: Size<Pixels>) -> Option<ResizeEdge> {
    let edge = if pos.y < shadow_size && pos.x < shadow_size {
        ResizeEdge::TopLeft
    } else if pos.y < shadow_size && pos.x > size.width - shadow_size {
        ResizeEdge::TopRight
    } else if pos.y < shadow_size {
        ResizeEdge::Top
    } else if pos.y > size.height - shadow_size && pos.x < shadow_size {
        ResizeEdge::BottomLeft
    } else if pos.y > size.height - shadow_size && pos.x > size.width - shadow_size {
        ResizeEdge::BottomRight
    } else if pos.y > size.height - shadow_size {
        ResizeEdge::Bottom
    } else if pos.x < shadow_size {
        ResizeEdge::Left
    } else if pos.x > size.width - shadow_size {
        ResizeEdge::Right
    } else {
        return None;
    };
    Some(edge)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{default_key_bindings, dialog_starting_dir};

    #[test]
    fn all_default_key_bindings_parse_cleanly() {
        let bindings = default_key_bindings();
        assert!(!bindings.is_empty());
    }

    #[test]
    fn dialog_starting_dir_prefers_active_file_parent_and_resolves_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let docs = root.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let readme = root.join("README.md");
        let guide = docs.join("guide.md");
        std::fs::write(&readme, "# Readme\n").unwrap();
        std::fs::write(&guide, "# Guide\n").unwrap();

        // Absolute active file -> its parent directory.
        assert_eq!(dialog_starting_dir(Some(&guide), Some(&root)), docs);

        // Bare relative CLI filename (`mark README.md`) -> absolute launch dir, not `""`.
        assert_eq!(
            dialog_starting_dir(Some(Path::new("README.md")), Some(&root)),
            root
        );

        // Relative nested CLI path (`mark docs/guide.md`) -> absolute `<launch>/docs`.
        assert_eq!(
            dialog_starting_dir(Some(Path::new("docs/guide.md")), Some(&root)),
            docs
        );

        // No active file (untitled tab) -> launch directory.
        assert_eq!(dialog_starting_dir(None, Some(&root)), root);
    }
}
