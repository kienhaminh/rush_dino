use std::borrow::Cow;

use gpui::{App, Font, FontWeight, Global, font};

/// Primary UI and prose typeface (`docs/design.md` §4).
pub const UI_FONT_FAMILY: &str = "Be Vietnam Pro";

/// Monospace typeface for IDs, timestamps, tokens, paths, and code (`docs/design.md` §4).
pub const MONO_FONT_FAMILY: &str = "JetBrains Mono";

/// Optical regular body weight for `Be Vietnam Pro`.
///
/// On macOS, `gpui-pre-apple` rasterizes glyphs with CoreGraphics font smoothing enabled,
/// thickening strokes by ~16–29% so `Regular` (400) renders as heavy as `Medium`. Using
/// `Light` (300) compensates for that dilation and restores true optical `Regular` weight.
#[cfg(target_os = "macos")]
pub const UI_BODY_WEIGHT: FontWeight = FontWeight::LIGHT;
#[cfg(not(target_os = "macos"))]
pub const UI_BODY_WEIGHT: FontWeight = FontWeight::NORMAL;

const BE_VIETNAM_PRO_LIGHT: &[u8] = include_bytes!("../assets/fonts/BeVietnamPro-Light.ttf");
const BE_VIETNAM_PRO_REGULAR: &[u8] = include_bytes!("../assets/fonts/BeVietnamPro-Regular.ttf");
const BE_VIETNAM_PRO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/BeVietnamPro-Medium.ttf");
const BE_VIETNAM_PRO_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/BeVietnamPro-SemiBold.ttf");
const JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.otf");
const JETBRAINS_MONO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Medium.otf");

struct RegisteredFonts;

impl Global for RegisteredFonts {}

/// Returns the embedded font binaries for RushDino's UI and monospace families.
pub fn embedded_font_bytes() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(BE_VIETNAM_PRO_LIGHT),
        Cow::Borrowed(BE_VIETNAM_PRO_REGULAR),
        Cow::Borrowed(BE_VIETNAM_PRO_MEDIUM),
        Cow::Borrowed(BE_VIETNAM_PRO_SEMIBOLD),
        Cow::Borrowed(JETBRAINS_MONO_REGULAR),
        Cow::Borrowed(JETBRAINS_MONO_MEDIUM),
    ]
}

/// Registers Be Vietnam Pro and JetBrains Mono in GPUI's text system once per `App`.
pub fn register_fonts(cx: &mut App) -> anyhow::Result<()> {
    if cx.has_global::<RegisteredFonts>() {
        return Ok(());
    }
    cx.text_system().add_fonts(embedded_font_bytes())?;
    cx.set_global(RegisteredFonts);
    Ok(())
}

/// Constructs a Be Vietnam Pro `Font`, clamping weights to RushDino's embedded 300/400/500/600 faces.
pub fn ui_font(weight: FontWeight) -> Font {
    let mut f = font(UI_FONT_FAMILY);
    f.weight = if weight.0 >= 550.0 {
        FontWeight::SEMIBOLD
    } else if weight.0 >= 450.0 {
        FontWeight::MEDIUM
    } else if weight.0 >= 350.0 {
        FontWeight::NORMAL
    } else {
        FontWeight::LIGHT
    };
    f
}

/// Constructs a JetBrains Mono `Font`, clamping weights to RushDino's embedded 400/500 faces.
pub fn mono_font(weight: FontWeight) -> Font {
    let mut f = font(MONO_FONT_FAMILY);
    f.weight = if weight.0 >= 450.0 {
        FontWeight::MEDIUM
    } else {
        FontWeight::NORMAL
    };
    f
}
