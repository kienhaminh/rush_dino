//! App asset source: RushDino's own icons (selected sidebar pages and bot status indicators)
//! layered over the Lucide set from `gpui_kit_assets`.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
use gpui_kit_assets::AllAssets;

/// Bundled RushDino icons, served at their `assets/` relative path.
const RUSH_ICONS: &[(&str, &[u8])] = &[
    (HOUSE_FILL, include_bytes!("../assets/icons/house-fill.svg")),
    (
        COLUMNS_3_FILL,
        include_bytes!("../assets/icons/columns-3-fill.svg"),
    ),
    (BOXES_FILL, include_bytes!("../assets/icons/boxes-fill.svg")),
    (PLUG_FILL, include_bytes!("../assets/icons/plug-fill.svg")),
    (BRAIN_FILL, include_bytes!("../assets/icons/brain-fill.svg")),
    (
        MESSAGES_SQUARE_FILL,
        include_bytes!("../assets/icons/messages-square-fill.svg"),
    ),
    (
        SLIDERS_HORIZONTAL_FILL,
        include_bytes!("../assets/icons/sliders-horizontal-fill.svg"),
    ),
    (
        CIRCLE_QUESTION_FILL,
        include_bytes!("../assets/icons/circle-question-fill.svg"),
    ),
    (
        TRIANGLE_ALERT_FILL,
        include_bytes!("../assets/icons/triangle-alert-fill.svg"),
    ),
    (
        CURSOR_FILL,
        include_bytes!("../assets/icons/cursor-fill.svg"),
    ),
    (
        CURSOR_OUTLINE,
        include_bytes!("../assets/icons/cursor-outline.svg"),
    ),
];

pub const HOUSE_FILL: &str = "icons/house-fill.svg";
pub const COLUMNS_3_FILL: &str = "icons/columns-3-fill.svg";
pub const BOXES_FILL: &str = "icons/boxes-fill.svg";
pub const PLUG_FILL: &str = "icons/plug-fill.svg";
pub const SLIDERS_HORIZONTAL_FILL: &str = "icons/sliders-horizontal-fill.svg";
pub const BRAIN_FILL: &str = "icons/brain-fill.svg";
pub const MESSAGES_SQUARE_FILL: &str = "icons/messages-square-fill.svg";
pub const CIRCLE_QUESTION_FILL: &str = "icons/circle-question-fill.svg";
pub const TRIANGLE_ALERT_FILL: &str = "icons/triangle-alert-fill.svg";
/// A bot's cursor on a canvas: the arrow, and the halo drawn under it.
pub const CURSOR_FILL: &str = "icons/cursor-fill.svg";
pub const CURSOR_OUTLINE: &str = "icons/cursor-outline.svg";
pub const APP_ICON: &str = "app-icon.png";

const RUSH_IMAGES: &[(&str, &[u8])] = &[(
    APP_ICON,
    include_bytes!("../assets/macos/AppIcon.appiconset/icon_256x256.png"),
)];

pub struct RushAssets;

impl AssetSource for RushAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match RUSH_ICONS
            .iter()
            .chain(RUSH_IMAGES.iter())
            .find(|(p, _)| *p == path)
        {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = AllAssets.list(path)?;
        items.extend(
            RUSH_ICONS
                .iter()
                .chain(RUSH_IMAGES.iter())
                .filter(|(p, _)| p.starts_with(path))
                .map(|(p, _)| SharedString::from(*p)),
        );
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rush_icons_load_and_lucide_still_resolves() {
        for path in [
            HOUSE_FILL,
            COLUMNS_3_FILL,
            BOXES_FILL,
            PLUG_FILL,
            SLIDERS_HORIZONTAL_FILL,
            MESSAGES_SQUARE_FILL,
            CIRCLE_QUESTION_FILL,
            TRIANGLE_ALERT_FILL,
        ] {
            let bytes = RushAssets.load(path).unwrap().expect(path);
            assert!(bytes.starts_with(b"<svg"), "{path} is not an SVG");
        }
        let icon = RushAssets.load(APP_ICON).unwrap().expect(APP_ICON);
        assert!(
            icon.starts_with(b"\x89PNG\r\n\x1a\n"),
            "{APP_ICON} is not a PNG"
        );
        assert!(RushAssets.load("icons/house.svg").unwrap().is_some());
    }
}
