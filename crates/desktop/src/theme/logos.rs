use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    AnyElement, App, DevicePixels, Image, ImageFormat, ImageSource, IntoElement as _, RenderImage,
    Styled as _, SvgRenderer, SvgSize, img, px, size,
};

/// Device pixels per logical pixel for rasterized brand marks (Retina).
const LOGO_RASTER_SCALE: u32 = 2;

use crate::theme::ActiveRushTheme as _;

const OPENAI_SVG: &str = include_str!("../../../../landing/public/logos/openai.svg");
const CLAUDE_SVG: &str = include_str!("../../../../landing/public/logos/claude-color.svg");
const ANTIGRAVITY_SVG: &str =
    include_str!("../../../../landing/public/logos/antigravity-color.svg");
const OPENCODE_SVG: &str = include_str!("../../../../landing/public/logos/opencode.svg");
const OPENROUTER_SVG: &str = include_str!("../../assets/providers/openrouter.svg");
const VERCEL_SVG: &str = include_str!("../../assets/providers/vercel.svg");
const GEMINI_SVG: &str = include_str!("../../assets/providers/gemini-color.svg");
const GMAIL_SVG: &str = include_str!("../../assets/providers/gmail-color.svg");
const GOOGLE_DRIVE_SVG: &str = include_str!("../../assets/providers/google-drive-color.svg");
const RAILWAY_SVG: &str = include_str!("../../assets/providers/railway.svg");
const SUPABASE_SVG: &str = include_str!("../../assets/providers/supabase-color.svg");
const TELEGRAM_SVG: &str = include_str!("../../../../landing/public/logos/telegram-color.svg");
const GITHUB_SVG: &str = include_str!("../../assets/providers/github.svg");
const TYPESAFE_PNG: &[u8] = include_bytes!("../../assets/providers/typesafe.png");
const TINYFISH_PNG: &[u8] = include_bytes!("../../assets/providers/tinyfish.png");

enum BrandLogoAsset {
    Svg(&'static str),
    Png(&'static [u8]),
}

/// Official provider, coding-agent CLI and connector brand marks embedded in Desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrandLogoKind {
    OpenAI,
    Anthropic,
    Antigravity,
    OpenCode,
    OpenRouter,
    Vercel,
    Gemini,
    TypeSafe,
    TinyFish,
    Gmail,
    GoogleDrive,
    Railway,
    Supabase,
    GitHub,
    Telegram,
}

impl BrandLogoKind {
    pub const ALL: [Self; 15] = [
        Self::OpenAI,
        Self::Anthropic,
        Self::Antigravity,
        Self::OpenCode,
        Self::OpenRouter,
        Self::Vercel,
        Self::Gemini,
        Self::TypeSafe,
        Self::TinyFish,
        Self::Gmail,
        Self::GoogleDrive,
        Self::Railway,
        Self::Supabase,
        Self::GitHub,
        Self::Telegram,
    ];

    /// Maps provider kinds, coding CLI ids, credential field names, and connector names onto a
    /// brand mark.
    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" | "codex" | "chatgpt" => Some(Self::OpenAI),
            "anthropic" | "claude" | "claude-code" => Some(Self::Anthropic),
            "antigravity" | "agy" => Some(Self::Antigravity),
            "opencode" => Some(Self::OpenCode),
            "openrouter" | "openrouter_api_key" => Some(Self::OpenRouter),
            "vercel" | "vercel_api_key" => Some(Self::Vercel),
            "gemini" | "gemini_api_key" => Some(Self::Gemini),
            "typesafe" | "typesafe_api_key" => Some(Self::TypeSafe),
            "tinyfish" | "tinyfish_api_key" => Some(Self::TinyFish),
            "gmail" => Some(Self::Gmail),
            "drive" | "google_drive" | "google-drive" => Some(Self::GoogleDrive),
            "railway" => Some(Self::Railway),
            "supabase" => Some(Self::Supabase),
            "telegram" => Some(Self::Telegram),
            "github" => Some(Self::GitHub),
            _ => None,
        }
    }

    pub fn is_neutral(self) -> bool {
        matches!(
            self,
            Self::OpenAI
                | Self::OpenCode
                | Self::OpenRouter
                | Self::Vercel
                | Self::Railway
                | Self::GitHub
        )
    }

    fn asset(self) -> BrandLogoAsset {
        match self {
            Self::OpenAI => BrandLogoAsset::Svg(OPENAI_SVG),
            Self::Anthropic => BrandLogoAsset::Svg(CLAUDE_SVG),
            Self::Antigravity => BrandLogoAsset::Svg(ANTIGRAVITY_SVG),
            Self::OpenCode => BrandLogoAsset::Svg(OPENCODE_SVG),
            Self::OpenRouter => BrandLogoAsset::Svg(OPENROUTER_SVG),
            Self::Vercel => BrandLogoAsset::Svg(VERCEL_SVG),
            Self::Gemini => BrandLogoAsset::Svg(GEMINI_SVG),
            Self::TypeSafe => BrandLogoAsset::Png(TYPESAFE_PNG),
            Self::TinyFish => BrandLogoAsset::Png(TINYFISH_PNG),
            Self::Gmail => BrandLogoAsset::Svg(GMAIL_SVG),
            Self::GoogleDrive => BrandLogoAsset::Svg(GOOGLE_DRIVE_SVG),
            Self::Railway => BrandLogoAsset::Svg(RAILWAY_SVG),
            Self::Supabase => BrandLogoAsset::Svg(SUPABASE_SVG),
            Self::Telegram => BrandLogoAsset::Svg(TELEGRAM_SVG),
            Self::GitHub => BrandLogoAsset::Svg(GITHUB_SVG),
        }
    }
}

type BrandLogoCache = Mutex<HashMap<(BrandLogoKind, bool, u32), Arc<RenderImage>>>;
static BRAND_CACHE: OnceLock<BrandLogoCache> = OnceLock::new();

/// Rasterizes a brand mark at exactly its display size (`size_px` logical pixels) in Retina `2x`
/// device pixels, so small marks are drawn crisp instead of resampled, and caches the `RenderImage`.
pub fn rasterize_brand_logo(
    kind: BrandLogoKind,
    is_dark: bool,
    size_px: f32,
    renderer: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    let side = size_px.round().max(1.0) as u32;
    let cache = BRAND_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&(kind, is_dark, side))
    {
        return Some(cached.clone());
    }

    let rendered = match kind.asset() {
        BrandLogoAsset::Svg(raw_svg) => {
            let fg = if is_dark { "#F5F5F5" } else { "#171717" };
            let mut svg = raw_svg
                .replace("width=\"1em\"", &format!("width=\"{side}\""))
                .replace("height=\"1em\"", &format!("height=\"{side}\""));
            if kind.is_neutral() {
                svg = svg.replace("currentColor", fg);
            }
            // Exactly the 2x device pixels the mark covers on Retina: no resampling blur.
            let device = DevicePixels((side * LOGO_RASTER_SCALE) as i32);
            let parsed = renderer.parse_svg(svg.as_bytes()).ok()?;
            renderer
                .render_parsed(&parsed, SvgSize::ExactSize(size(device, device)))
                .ok()?
        }
        BrandLogoAsset::Png(bytes) => {
            let image = Image::from_bytes(ImageFormat::Png, bytes.to_vec());
            image.to_image_data(renderer.clone()).ok()?
        }
    };

    if let Ok(mut guard) = cache.lock() {
        guard.insert((kind, is_dark, side), rendered.clone());
    }
    Some(rendered)
}

/// Renders an embedded provider or CLI brand mark (`size_px` logical pixels).
pub fn render_provider_logo(kind: &str, size_px: f32, cx: &App) -> Option<AnyElement> {
    let logo_kind = BrandLogoKind::from_str_id(kind)?;
    let is_dark = cx.rush_theme().is_dark;
    let renderer = cx.svg_renderer();
    let image = rasterize_brand_logo(logo_kind, is_dark, size_px, &renderer)?;

    Some(
        img(ImageSource::Render(image))
            .size(px(size_px))
            .flex_shrink_0()
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_provider_cli_and_credential_ids() {
        assert_eq!(
            BrandLogoKind::from_str_id("openai"),
            Some(BrandLogoKind::OpenAI)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("codex"),
            Some(BrandLogoKind::OpenAI)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("claude"),
            Some(BrandLogoKind::Anthropic)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("agy"),
            Some(BrandLogoKind::Antigravity)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("opencode"),
            Some(BrandLogoKind::OpenCode)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("openrouter_api_key"),
            Some(BrandLogoKind::OpenRouter)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("vercel"),
            Some(BrandLogoKind::Vercel)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("typesafe_api_key"),
            Some(BrandLogoKind::TypeSafe)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("gemini"),
            Some(BrandLogoKind::Gemini)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("gemini_api_key"),
            Some(BrandLogoKind::Gemini)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("tinyfish"),
            Some(BrandLogoKind::TinyFish)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("tinyfish_api_key"),
            Some(BrandLogoKind::TinyFish)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("gmail"),
            Some(BrandLogoKind::Gmail)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("drive"),
            Some(BrandLogoKind::GoogleDrive)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("railway"),
            Some(BrandLogoKind::Railway)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("supabase"),
            Some(BrandLogoKind::Supabase)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("github"),
            Some(BrandLogoKind::GitHub)
        );
        assert_eq!(
            BrandLogoKind::from_str_id("telegram"),
            Some(BrandLogoKind::Telegram)
        );
        assert_eq!(BrandLogoKind::from_str_id("unknown"), None);
    }

    #[test]
    fn all_brand_logos_rasterize_in_light_and_dark_modes() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for kind in BrandLogoKind::ALL {
            for is_dark in [false, true] {
                let image = rasterize_brand_logo(kind, is_dark, 16.0, &renderer)
                    .unwrap_or_else(|| panic!("failed to rasterize {kind:?} (dark={is_dark})"));
                let size = image.size(0);
                assert!(
                    i32::from(size.width) > 0 && i32::from(size.height) > 0,
                    "zero-sized brand logo {kind:?}"
                );
            }
        }
    }

    #[test]
    fn svg_logos_rasterize_at_display_size_for_crisp_small_marks() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let width_at = |size_px: f32| {
            let image = rasterize_brand_logo(BrandLogoKind::OpenAI, false, size_px, &renderer)
                .expect("rasterize OpenAI logo");
            i32::from(image.size(0).width)
        };
        // Raster pixels scale with the display size (not a fixed 24px source downscaled).
        assert_eq!(width_at(11.0) * 16, width_at(16.0) * 11);
        assert_eq!(
            width_at(11.0),
            22,
            "not rasterized at exact 2x device pixels"
        );
    }
}
