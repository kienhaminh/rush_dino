use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

use gpui::{App, Font, FontFeatures, FontStyle, FontWeight, Global, font};

/// Primary UI and prose typeface (`docs/design.md` §4).
pub const UI_FONT_FAMILY: &str = "Inter";

/// Optical display typeface for standalone page titles.
pub const DISPLAY_FONT_FAMILY: &str = "Inter Display";

/// Monospace typeface for IDs, timestamps, tokens, paths, and code (`docs/design.md` §4).
pub const MONO_FONT_FAMILY: &str = "JetBrains Mono";

/// Default body weight (`Normal` = 400) for Inter across all platforms.
pub const UI_BODY_WEIGHT: FontWeight = FontWeight::NORMAL;

const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
const INTER_ITALIC: &[u8] = include_bytes!("../assets/fonts/Inter-Italic.ttf");
const INTER_DISPLAY_MEDIUM: &[u8] = include_bytes!("../assets/fonts/InterDisplay-Medium.ttf");
const INTER_DISPLAY_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/InterDisplay-SemiBold.ttf");
const JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.otf");
const JETBRAINS_MONO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Medium.otf");

static UI_FEATURES: LazyLock<Arc<Vec<(String, u32)>>> = LazyLock::new(|| {
    Arc::new(vec![
        ("cv01".into(), 1),
        ("ss03".into(), 1),
        ("calt".into(), 1),
    ])
});

static UI_TABULAR_FEATURES: LazyLock<Arc<Vec<(String, u32)>>> = LazyLock::new(|| {
    Arc::new(vec![
        ("cv01".into(), 1),
        ("ss03".into(), 1),
        ("calt".into(), 1),
        ("tnum".into(), 1),
    ])
});

struct RegisteredFonts;

impl Global for RegisteredFonts {}

/// Shared Linear-style OpenType features for Inter (`cv01`, `ss03`, `calt`).
pub fn ui_font_features() -> FontFeatures {
    FontFeatures(UI_FEATURES.clone())
}

/// UI OpenType features plus tabular numerals (`tnum`) for aligned numeric readouts and tables.
pub fn ui_tabular_features() -> FontFeatures {
    FontFeatures(UI_TABULAR_FEATURES.clone())
}

/// Returns the embedded font binaries for RushDino's UI, Display, and monospace families.
pub fn embedded_font_bytes() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(INTER_REGULAR),
        Cow::Borrowed(INTER_MEDIUM),
        Cow::Borrowed(INTER_SEMIBOLD),
        Cow::Borrowed(INTER_ITALIC),
        Cow::Borrowed(INTER_DISPLAY_MEDIUM),
        Cow::Borrowed(INTER_DISPLAY_SEMIBOLD),
        Cow::Borrowed(JETBRAINS_MONO_REGULAR),
        Cow::Borrowed(JETBRAINS_MONO_MEDIUM),
    ]
}

/// Registers Inter, Inter Display, and JetBrains Mono in GPUI's text system once per `App`.
pub fn register_fonts(cx: &mut App) -> anyhow::Result<()> {
    if cx.has_global::<RegisteredFonts>() {
        return Ok(());
    }
    cx.text_system().add_fonts(embedded_font_bytes())?;
    cx.set_global(RegisteredFonts);
    Ok(())
}

/// Constructs an Inter `Font`, clamping weights to RushDino's embedded 400/500/600 faces.
pub fn ui_font(weight: FontWeight) -> Font {
    let mut f = font(UI_FONT_FAMILY);
    f.features = ui_font_features();
    f.weight = if weight.0 >= 550.0 {
        FontWeight::SEMIBOLD
    } else if weight.0 >= 450.0 {
        FontWeight::MEDIUM
    } else {
        FontWeight::NORMAL
    };
    f
}

/// Constructs an Inter Italic `Font` with RushDino's UI OpenType features.
pub fn ui_italic_font() -> Font {
    let mut f = font(UI_FONT_FAMILY);
    f.features = ui_font_features();
    f.weight = FontWeight::NORMAL;
    f.style = FontStyle::Italic;
    f
}

/// Constructs an Inter Display `Font`, clamping weights to embedded 500/600 display faces.
pub fn display_font(weight: FontWeight) -> Font {
    let mut f = font(DISPLAY_FONT_FAMILY);
    f.features = ui_font_features();
    f.weight = if weight.0 >= 550.0 {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::MEDIUM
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
