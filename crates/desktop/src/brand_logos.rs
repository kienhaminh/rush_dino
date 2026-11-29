use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    AnyElement, App, Image, ImageFormat, ImageSource, IntoElement as _, RenderImage, Styled as _,
    SvgRenderer, img, px,
};

use crate::theme::ActiveRushTheme as _;

const OPENAI_SVG: &str = include_str!("../../../web/public/providers/openai.svg");
const CLAUDE_SVG: &str = include_str!("../../../web/public/providers/claude-color.svg");
const ANTIGRAVITY_SVG: &str = include_str!("../../../web/public/providers/antigravity.svg");
const OPENCODE_SVG: &str = include_str!("../../../web/public/providers/opencode.svg");
const OPENROUTER_SVG: &str = include_str!("../../../web/public/providers/openrouter.svg");
const VERCEL_SVG: &str = include_str!("../../../web/public/providers/vercel.svg");
const TYPESAFE_PNG: &[u8] = include_bytes!("../../../web/public/providers/typesafe.png");

/// Official provider and coding-agent CLI brand marks imported from `web/public/providers/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrandLogoKind {
    OpenAI,
    Anthropic,
    Antigravity,
    OpenCode,
    OpenRouter,
    Vercel,
    TypeSafe,
}

impl BrandLogoKind {
    pub const ALL: [Self; 7] = [
        Self::OpenAI,
        Self::Anthropic,
        Self::Antigravity,
        Self::OpenCode,
        Self::OpenRouter,
        Self::Vercel,
        Self::TypeSafe,
    ];

    /// Maps provider kinds, coding CLI ids, and credential field names onto a brand mark.
    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" | "codex" | "chatgpt" | "openai_api_key" => Some(Self::OpenAI),
            "anthropic" | "claude" | "claude-code" | "anthropic_api_key" => Some(Self::Anthropic),
            "antigravity" | "agy" => Some(Self::Antigravity),
            "opencode" => Some(Self::OpenCode),
            "openrouter" | "openrouter_api_key" => Some(Self::OpenRouter),
            "vercel" => Some(Self::Vercel),
            "typesafe" | "typesafe_api_key" => Some(Self::TypeSafe),
            _ => None,
        }
    }

    pub fn is_neutral(self) -> bool {
        matches!(
            self,
            Self::OpenAI | Self::Antigravity | Self::OpenCode | Self::OpenRouter | Self::Vercel
        )
    }

    fn svg_source(self) -> Option<&'static str> {
        match self {
            Self::OpenAI => Some(OPENAI_SVG),
            Self::Anthropic => Some(CLAUDE_SVG),
            Self::Antigravity => Some(ANTIGRAVITY_SVG),
            Self::OpenCode => Some(OPENCODE_SVG),
            Self::OpenRouter => Some(OPENROUTER_SVG),
            Self::Vercel => Some(VERCEL_SVG),
            Self::TypeSafe => None,
        }
    }
}

type BrandLogoCache = Mutex<HashMap<(BrandLogoKind, bool), Arc<RenderImage>>>;
static BRAND_CACHE: OnceLock<BrandLogoCache> = OnceLock::new();

/// Rasterizes a brand mark with Retina-sharp `2x` scaling and caches the resulting `RenderImage`.
pub fn rasterize_brand_logo(
    kind: BrandLogoKind,
    is_dark: bool,
    renderer: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    let cache = BRAND_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&(kind, is_dark))
    {
        return Some(cached.clone());
    }

    let rendered = match kind.svg_source() {
        Some(raw_svg) => {
            let fg = if is_dark { "#F5F5F5" } else { "#171717" };
            let mut svg = raw_svg
                .replace("width=\"1em\"", "width=\"24\"")
                .replace("height=\"1em\"", "height=\"24\"");
            if kind.is_neutral() {
                svg = svg.replace("currentColor", fg);
            }
            renderer.render_single_frame(svg.as_bytes(), 2.0).ok()?
        }
        None => {
            let image = Image::from_bytes(ImageFormat::Png, TYPESAFE_PNG.to_vec());
            image.to_image_data(renderer.clone()).ok()?
        }
    };

    if let Ok(mut guard) = cache.lock() {
        guard.insert((kind, is_dark), rendered.clone());
    }
    Some(rendered)
}

/// Renders an embedded provider or CLI brand mark (`size_px` logical pixels) matching `ProviderLogo.tsx`.
pub fn render_provider_logo(kind: &str, size_px: f32, cx: &App) -> Option<AnyElement> {
    let logo_kind = BrandLogoKind::from_str_id(kind)?;
    let is_dark = cx.rush_theme().is_dark;
    let renderer = cx.svg_renderer();
    let image = rasterize_brand_logo(logo_kind, is_dark, &renderer)?;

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
        assert_eq!(BrandLogoKind::from_str_id("openai"), Some(BrandLogoKind::OpenAI));
        assert_eq!(BrandLogoKind::from_str_id("codex"), Some(BrandLogoKind::OpenAI));
        assert_eq!(
            BrandLogoKind::from_str_id("openai_api_key"),
            Some(BrandLogoKind::OpenAI)
        );
        assert_eq!(BrandLogoKind::from_str_id("claude"), Some(BrandLogoKind::Anthropic));
        assert_eq!(BrandLogoKind::from_str_id("agy"), Some(BrandLogoKind::Antigravity));
        assert_eq!(BrandLogoKind::from_str_id("opencode"), Some(BrandLogoKind::OpenCode));
        assert_eq!(BrandLogoKind::from_str_id("openrouter_api_key"), Some(BrandLogoKind::OpenRouter));
        assert_eq!(BrandLogoKind::from_str_id("vercel"), Some(BrandLogoKind::Vercel));
        assert_eq!(BrandLogoKind::from_str_id("typesafe_api_key"), Some(BrandLogoKind::TypeSafe));
        assert_eq!(BrandLogoKind::from_str_id("gemini_api_key"), None);
    }

    #[test]
    fn all_brand_logos_rasterize_in_light_and_dark_modes() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for kind in BrandLogoKind::ALL {
            for is_dark in [false, true] {
                let image = rasterize_brand_logo(kind, is_dark, &renderer)
                    .unwrap_or_else(|| panic!("failed to rasterize {kind:?} (dark={is_dark})"));
                let size = image.size(0);
                assert!(
                    i32::from(size.width) > 0 && i32::from(size.height) > 0,
                    "zero-sized brand logo {kind:?}"
                );
            }
        }
    }
}
