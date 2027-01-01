use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

use gpui::{App, Font, FontFeatures, FontStyle, FontWeight, Global, font};

/// Primary UI and prose typeface: the Mac's own, SF Pro, under the name GPUI has for it. It is
/// never embedded, because Apple lets nobody ship it.
#[cfg(target_os = "macos")]
pub const UI_FONT_FAMILY: &str = ".SystemUIFont";

/// Primary UI and prose typeface where there is no SF Pro.
#[cfg(not(target_os = "macos"))]
pub const UI_FONT_FAMILY: &str = "Inter";

/// Typeface for standalone page titles. SF Pro turns to its display cut by itself at 20pt.
#[cfg(target_os = "macos")]
pub const DISPLAY_FONT_FAMILY: &str = UI_FONT_FAMILY;

/// Optical display typeface for standalone page titles.
#[cfg(not(target_os = "macos"))]
pub const DISPLAY_FONT_FAMILY: &str = "Inter Display";

/// Monospace typeface for IDs, timestamps, tokens, paths, and code.
pub const MONO_FONT_FAMILY: &str = "JetBrains Mono";

/// Default body weight (`Normal` = 400) across all platforms.
pub const UI_BODY_WEIGHT: FontWeight = FontWeight::NORMAL;

#[cfg(not(target_os = "macos"))]
const INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
#[cfg(not(target_os = "macos"))]
const INTER_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Inter-Medium.ttf");
#[cfg(not(target_os = "macos"))]
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");
#[cfg(not(target_os = "macos"))]
const INTER_ITALIC: &[u8] = include_bytes!("../../assets/fonts/Inter-Italic.ttf");
#[cfg(not(target_os = "macos"))]
const INTER_DISPLAY_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/InterDisplay-Medium.ttf");
#[cfg(not(target_os = "macos"))]
const INTER_DISPLAY_SEMIBOLD: &[u8] =
    include_bytes!("../../assets/fonts/InterDisplay-SemiBold.ttf");
const JETBRAINS_MONO_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.otf");
const JETBRAINS_MONO_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Medium.otf");

/// The shapes picked for Inter. SF Pro has other shapes under the same tags, so it stays as Apple
/// draws it.
#[cfg(not(target_os = "macos"))]
const UI_FEATURE_TAGS: &[&str] = &["cv01", "ss03", "calt"];
#[cfg(target_os = "macos")]
const UI_FEATURE_TAGS: &[&str] = &["calt"];

fn features(more: &[&str]) -> Arc<Vec<(String, u32)>> {
    Arc::new(
        UI_FEATURE_TAGS
            .iter()
            .chain(more)
            .map(|tag| (tag.to_string(), 1))
            .collect(),
    )
}

static UI_FEATURES: LazyLock<Arc<Vec<(String, u32)>>> = LazyLock::new(|| features(&[]));

static UI_TABULAR_FEATURES: LazyLock<Arc<Vec<(String, u32)>>> =
    LazyLock::new(|| features(&["tnum"]));

struct RegisteredFonts;

impl Global for RegisteredFonts {}

/// OpenType features of the UI typeface.
pub fn ui_font_features() -> FontFeatures {
    FontFeatures(UI_FEATURES.clone())
}

/// UI OpenType features plus tabular numerals (`tnum`) for aligned numeric readouts and tables.
pub fn ui_tabular_features() -> FontFeatures {
    FontFeatures(UI_TABULAR_FEATURES.clone())
}

/// The font binaries RushDino brings: its monospace family, and its UI and display families where
/// the system has none to lend.
pub fn embedded_font_bytes() -> Vec<Cow<'static, [u8]>> {
    [
        #[cfg(not(target_os = "macos"))]
        INTER_REGULAR,
        #[cfg(not(target_os = "macos"))]
        INTER_MEDIUM,
        #[cfg(not(target_os = "macos"))]
        INTER_SEMIBOLD,
        #[cfg(not(target_os = "macos"))]
        INTER_ITALIC,
        #[cfg(not(target_os = "macos"))]
        INTER_DISPLAY_MEDIUM,
        #[cfg(not(target_os = "macos"))]
        INTER_DISPLAY_SEMIBOLD,
        JETBRAINS_MONO_REGULAR,
        JETBRAINS_MONO_MEDIUM,
    ]
    .into_iter()
    .map(Cow::Borrowed)
    .collect()
}

/// Registers the embedded families in GPUI's text system once per `App`.
pub fn register_fonts(cx: &mut App) -> anyhow::Result<()> {
    if cx.has_global::<RegisteredFonts>() {
        return Ok(());
    }
    cx.text_system().add_fonts(embedded_font_bytes())?;
    cx.set_global(RegisteredFonts);
    Ok(())
}

/// macOS reports `.SFNS-Medium` (`kCTFontWeightMedium = 0.23`), which `zed-font-kit` maps to CSS
/// weight 530; querying 500 falls back to Regular under CSS Fonts 4 matching.
#[cfg(target_os = "macos")]
const UI_MEDIUM_WEIGHT: FontWeight = FontWeight(530.0);
#[cfg(not(target_os = "macos"))]
const UI_MEDIUM_WEIGHT: FontWeight = FontWeight::MEDIUM;

/// The UI `Font`, in one of the three weights RushDino uses: 400, 500 or 600.
pub fn ui_font(weight: FontWeight) -> Font {
    let mut f = font(UI_FONT_FAMILY);
    f.features = ui_font_features();
    f.weight = if weight.0 >= 550.0 {
        FontWeight::SEMIBOLD
    } else if weight.0 >= 450.0 {
        UI_MEDIUM_WEIGHT
    } else {
        FontWeight::NORMAL
    };
    f
}

/// The UI `Font` in italics.
pub fn ui_italic_font() -> Font {
    let mut f = font(UI_FONT_FAMILY);
    f.features = ui_font_features();
    f.weight = FontWeight::NORMAL;
    f.style = FontStyle::Italic;
    f
}

/// The display `Font`, in weight 500 or 600.
pub fn display_font(weight: FontWeight) -> Font {
    let mut f = font(DISPLAY_FONT_FAMILY);
    f.features = ui_font_features();
    f.weight = if weight.0 >= 550.0 {
        FontWeight::SEMIBOLD
    } else {
        UI_MEDIUM_WEIGHT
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
