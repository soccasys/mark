use gpui::{Hsla, rgb, rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }
}

/// MarkText-inspired color palette and typography tokens.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub mode: ThemeMode,
    pub bg: Hsla,
    pub chrome_bg: Hsla,
    pub surface: Hsla,
    pub surface_hover: Hsla,
    pub inline_code_bg: Hsla,
    pub border: Hsla,
    pub divider: Hsla,
    pub text: Hsla,
    pub text_rgb: (u8, u8, u8),
    pub heading: Hsla,
    pub muted: Hsla,
    pub syntax_marker: Hsla,
    pub accent: Hsla,
    pub blockquote_bar: Hsla,
    pub blockquote_text: Hsla,
    pub selection: Hsla,
    pub find_match: Hsla,
    pub find_active: Hsla,
    pub code_text: Hsla,
    pub table_header_bg: Hsla,
    pub math_error: Hsla,
    pub checkbox_check: Hsla,
    pub git_added: Hsla,
    pub git_modified: Hsla,
    pub git_deleted: Hsla,
}

impl Theme {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }

    /// Crisp, warm-neutral "MarkText Paper" light palette.
    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            bg: rgb(0xffffff).into(),
            chrome_bg: rgb(0xf8f9fb).into(),
            surface: rgb(0xf4f6f8).into(),
            surface_hover: rgb(0xeaeef3).into(),
            inline_code_bg: rgb(0xf0f2f6).into(),
            border: rgb(0xe5e7eb).into(),
            divider: rgb(0xedf0f4).into(),
            text: rgb(0x2c313a).into(),
            text_rgb: (0x2c, 0x31, 0x3a),
            heading: rgb(0x1a1e24).into(),
            muted: rgb(0x6b7280).into(),
            syntax_marker: rgb(0x9ca3af).into(),
            accent: rgb(0x2563eb).into(),
            blockquote_bar: rgb(0xd0d7de).into(),
            blockquote_text: rgb(0x57606a).into(),
            selection: rgba(0x2563eb2e).into(),
            find_match: rgba(0xfacc1555).into(),
            find_active: rgba(0xf9731670).into(),
            code_text: rgb(0x24292f).into(),
            table_header_bg: rgb(0xf3f5f8).into(),
            math_error: rgb(0xdc2626).into(),
            checkbox_check: rgb(0xffffff).into(),
            git_added: rgb(0x2da44e).into(),
            git_modified: rgb(0x3b82f6).into(),
            git_deleted: rgb(0xcf222e).into(),
        }
    }

    /// Low-glare "MarkText Graphite" dark palette.
    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            bg: rgb(0x1e2025).into(),
            chrome_bg: rgb(0x17191d).into(),
            surface: rgb(0x252830).into(),
            surface_hover: rgb(0x2e323c).into(),
            inline_code_bg: rgb(0x2c303a).into(),
            border: rgb(0x323742).into(),
            divider: rgb(0x2b2f38).into(),
            text: rgb(0xdcdee4).into(),
            text_rgb: (0xdc, 0xde, 0xe4),
            heading: rgb(0xf3f4f6).into(),
            muted: rgb(0x9ca3af).into(),
            syntax_marker: rgb(0x6b7280).into(),
            accent: rgb(0x60a5fa).into(),
            blockquote_bar: rgb(0x4b5563).into(),
            blockquote_text: rgb(0xa3aab5).into(),
            selection: rgba(0x60a5fa40).into(),
            find_match: rgba(0xfacc1544).into(),
            find_active: rgba(0xfb923c77).into(),
            code_text: rgb(0xe5e7eb).into(),
            table_header_bg: rgb(0x262a33).into(),
            math_error: rgb(0xf87171).into(),
            checkbox_check: rgb(0x111827).into(),
            git_added: rgb(0x3fb950).into(),
            git_modified: rgb(0x58a6ff).into(),
            git_deleted: rgb(0xf85149).into(),
        }
    }

    pub fn heading_font_size(&self, base: f32, level: u8) -> f32 {
        match level {
            1 => base * 1.95,
            2 => base * 1.52,
            3 => base * 1.26,
            4 => base * 1.10,
            5 => base * 1.00,
            _ => base * 0.92,
        }
    }
}
