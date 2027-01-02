//! App asset source: RushDino's app icon and the exact Lucide icons used by
//! Desktop, layered over the default `gpui-component` widget icons.

use std::borrow::Cow;
use std::collections::HashSet;

use gpui::{AssetSource, Result, SharedString};
use gpui_kit_assets::{Assets, icon_assets};

pub const APP_ICON: &str = "app-icon.png";

const RUSH_IMAGES: &[(&str, &[u8])] = &[(
    APP_ICON,
    include_bytes!("../../../../landing/public/app-icon.png"),
)];

icon_assets!(
    RushIcons,
    [
        AlignCenterHorizontal,
        AlignCenterVertical,
        AlignEndHorizontal,
        AlignEndVertical,
        AlignHorizontalDistributeCenter,
        AlignStartHorizontal,
        AlignStartVertical,
        AlignVerticalDistributeCenter,
        AppWindow,
        ArrowDown,
        ArrowDownAZ,
        ArrowDownZA,
        ArrowLeft,
        ArrowRight,
        ArrowUp,
        AtSign,
        AudioLines,
        BetweenHorizontalStart,
        BetweenVerticalStart,
        BookOpen,
        Bookmark,
        Bot,
        Boxes,
        Brain,
        ChartPie,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        ChevronsUpDown,
        Circle,
        CircleAlert,
        CircleArrowDown,
        CircleCheck,
        CircleX,
        Code,
        CodeXml,
        Columns3,
        Copy,
        Cpu,
        Download,
        Ellipsis,
        ExternalLink,
        Eye,
        EyeOff,
        File,
        FileArchive,
        FileBraces,
        FileCode,
        FileMusic,
        FileSpreadsheet,
        FileText,
        FileVideoCamera,
        Files,
        Film,
        Folder,
        FolderOpen,
        Group,
        Hash,
        Image,
        Images,
        Info,
        Link,
        ListFilter,
        Map,
        Maximize,
        Maximize2,
        MessageSquareText,
        MessagesSquare,
        Minus,
        Monitor,
        Music,
        OctagonAlert,
        PanelLeft,
        PanelRight,
        PanelsTopLeft,
        Paperclip,
        Pause,
        Pencil,
        Play,
        Plug,
        Plus,
        Presentation,
        Redo2,
        RefreshCw,
        RotateCcw,
        RotateCcwClock,
        RotateCw,
        Scan,
        Search,
        Server,
        Settings,
        ShieldCheck,
        SlidersHorizontal,
        Sparkles,
        Square,
        SquarePen,
        SwatchBook,
        Table,
        Trash,
        TriangleAlert,
        Type,
        Undo2,
        Upload,
        User,
        Users,
        Volume2,
        VolumeX,
        X,
    ]
);

pub struct RushAssets;

impl AssetSource for RushAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = RUSH_IMAGES.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = RushIcons.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for item in Assets
            .list(path)?
            .into_iter()
            .chain(RushIcons.list(path)?)
            .chain(
                RUSH_IMAGES
                    .iter()
                    .filter(|(p, _)| p.starts_with(path))
                    .map(|(p, _)| SharedString::from(*p)),
            )
        {
            if seen.insert(item.clone()) {
                items.push(item);
            }
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit_assets::IconName;

    use super::*;

    #[test]
    fn app_icon_and_declared_lucide_icons_load_without_full_catalog() {
        let icon = RushAssets.load(APP_ICON).unwrap().expect(APP_ICON);
        assert!(
            icon.starts_with(b"\x89PNG\r\n\x1a\n"),
            "{APP_ICON} is not a PNG"
        );
        for icon in [
            IconName::Brain,
            IconName::MessagesSquare,
            IconName::Boxes,
            IconName::Plug,
            IconName::ShieldCheck,
        ] {
            let path = icon.path();
            let bytes = RushAssets.load(&path).unwrap().expect(&path);
            assert!(bytes.starts_with(b"<svg"), "{path} is not an SVG");
        }
        // Unregistered Lucide icons stay out of the binary.
        assert!(
            matches!(
                RushAssets.load(&IconName::Umbrella.path()),
                Ok(None) | Err(_)
            ),
            "unexpected full-catalog Lucide icon embedded"
        );
    }
}
