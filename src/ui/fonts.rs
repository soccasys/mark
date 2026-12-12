use std::borrow::Cow;

use gpui::App;

/// Primary sans-serif prose font (bundled Open Sans, matching MarkText's typography).
pub const PROSE_FONT: &str = "Open Sans";

/// Monospace font for fenced code blocks, inline code, and revealed syntax tokens.
pub const MONO_FONT: &str = "JetBrains Mono";

/// Raw TTF bytes for all bundled Open Sans and JetBrains Mono fonts.
pub const BUNDLED_FONT_BYTES: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/OpenSans-Regular.ttf"),
    include_bytes!("../../assets/fonts/OpenSans-Italic.ttf"),
    include_bytes!("../../assets/fonts/OpenSans-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/OpenSans-SemiBoldItalic.ttf"),
    include_bytes!("../../assets/fonts/OpenSans-Bold.ttf"),
    include_bytes!("../../assets/fonts/OpenSans-BoldItalic.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
];

/// Registers all bundled Open Sans and JetBrains Mono weights/styles with GPUI's
/// text system so typography looks crisp and consistent across every platform.
pub fn load_bundled_fonts(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = BUNDLED_FONT_BYTES
        .iter()
        .map(|bytes| Cow::Borrowed(*bytes))
        .collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        eprintln!("warning: failed to register bundled fonts: {err:#}");
    }
}
