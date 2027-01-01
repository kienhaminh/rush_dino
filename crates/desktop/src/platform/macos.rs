//! macOS application identity, Dock/Cmd+Tab icon, dynamic window titles, and About panel.

use crate::state::NavSection;

pub const APP_NAME: &str = "RushDino";
pub const APP_BUNDLE_ID: &str = "ai.rushdino.desktop";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_BUILD: &str = "1";
pub const APP_COPYRIGHT: &str = "Copyright © 2026 RushDino. All rights reserved.";

#[cfg(target_os = "macos")]
pub const APP_ICON_ICNS: &[u8] = include_bytes!("../../assets/macos/AppIcon.icns");

/// Computes the native macOS window title for the active section and what is open in My Space.
pub fn window_title(section: NavSection, open_in_space: Option<&str>) -> String {
    match section {
        NavSection::Chat => APP_NAME.to_owned(),
        NavSection::Spaces => match open_in_space.filter(|name| !name.trim().is_empty()) {
            Some(name) => format!("{APP_NAME} — {name}"),
            None => format!("{APP_NAME} — {}", section.label()),
        },
        _ => format!("{APP_NAME} — {}", section.label()),
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{AnyThread as _, MainThreadMarker};
    use objc2_app_kit::{
        NSAboutPanelOptionApplicationIcon, NSAboutPanelOptionApplicationName,
        NSAboutPanelOptionApplicationVersion, NSAboutPanelOptionKey, NSAboutPanelOptionVersion,
        NSApplication, NSImage,
    };
    use objc2_foundation::{
        NSActivityOptions, NSData, NSDictionary, NSProcessInfo, NSString, ns_string,
    };

    use super::{APP_BUILD, APP_COPYRIGHT, APP_ICON_ICNS, APP_NAME, APP_VERSION};

    /// Decodes the bundled `AppIcon.icns` into an `NSImage` containing all macOS icon sizes.
    pub fn decode_app_icon() -> Option<Retained<NSImage>> {
        let data = NSData::with_bytes(APP_ICON_ICNS);
        NSImage::initWithData(NSImage::alloc(), &data)
    }

    /// Sets the running app's Dock, Cmd+Tab, and Force Quit icon (needed when running unbundled).
    pub fn apply_app_icon() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(icon) = decode_app_icon() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: On the main thread, the decoded NSImage is non-null and retained through the call.
        unsafe { app.setApplicationIconImage(Some(&icon)) };
    }

    /// Keeps the app at full speed while other windows cover it. macOS would turn it down to
    /// background priority (App Nap), and that is when bots work: they read, look at and export
    /// the files of My Space through this app while the user does something else, and one look
    /// could take a minute and fail. The computer may still sleep.
    pub fn stay_responsive() {
        let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            ns_string!("Bots work through this app"),
        );
        // It ends with the app.
        std::mem::forget(activity);
    }

    /// Opens the standard macOS About panel populated with RushDino's icon, version, and copyright.
    pub fn show_about_panel() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let name = NSString::from_str(APP_NAME);
        let version = NSString::from_str(APP_VERSION);
        let build = NSString::from_str(APP_BUILD);
        let copyright = NSString::from_str(APP_COPYRIGHT);
        let copyright_key: &NSAboutPanelOptionKey = ns_string!("Copyright");
        let icon = decode_app_icon();

        let mut keys: Vec<&NSAboutPanelOptionKey> = Vec::with_capacity(5);
        let mut values: Vec<&AnyObject> = Vec::with_capacity(5);

        // SAFETY: These immutable NSString keys are exported by AppKit for its entire lifetime.
        unsafe {
            keys.push(NSAboutPanelOptionApplicationName);
            values.push(&name);
            keys.push(NSAboutPanelOptionApplicationVersion);
            values.push(&version);
            keys.push(NSAboutPanelOptionVersion);
            values.push(&build);
        }
        keys.push(copyright_key);
        values.push(&copyright);

        if let Some(ref icon) = icon {
            // SAFETY: AppKit owns this immutable NSString constant for the life of the process.
            unsafe {
                keys.push(NSAboutPanelOptionApplicationIcon);
            }
            values.push(icon);
        }

        let options = NSDictionary::from_slices(&keys, &values);
        // SAFETY: Each text key maps to an NSString and the optional icon to an NSImage.
        // The dictionary retains them and the main-thread marker guards the panel call.
        unsafe { app.orderFrontStandardAboutPanelWithOptions(&options) };
    }
}

#[cfg(target_os = "macos")]
pub use imp::{apply_app_icon, decode_app_icon, show_about_panel, stay_responsive};

#[cfg(not(target_os = "macos"))]
pub fn apply_app_icon() {}

#[cfg(not(target_os = "macos"))]
pub fn show_about_panel() {}

#[cfg(not(target_os = "macos"))]
pub fn stay_responsive() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_title_formats_each_section_and_open_space() {
        assert_eq!(window_title(NavSection::Chat, None), "RushDino");
        assert_eq!(window_title(NavSection::Brain, None), "RushDino — Brain");
        assert_eq!(
            window_title(NavSection::Channels, None),
            "RushDino — Channels"
        );
        assert_eq!(
            window_title(NavSection::Spaces, None),
            "RushDino — My Space"
        );
        assert_eq!(
            window_title(NavSection::Spaces, Some("Album 2027")),
            "RushDino — Album 2027"
        );
        assert_eq!(
            window_title(NavSection::Settings, None),
            "RushDino — Settings"
        );
    }

    #[test]
    fn info_plist_matches_app_branding() {
        let plist = include_str!("../../assets/macos/Info.plist");
        assert!(plist.contains(&format!("<string>{APP_NAME}</string>")));
        assert!(plist.contains(&format!("<string>{APP_BUNDLE_ID}</string>")));
        assert!(plist.contains(&format!("<string>{APP_VERSION}</string>")));
        assert!(plist.contains("<string>AppIcon</string>"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn app_icon_icns_decodes_all_macos_icon_sizes() {
        let image = decode_app_icon().expect("AppIcon.icns should decode as NSImage");
        let reps = image.representations();
        assert!(
            reps.count() >= 10,
            "expected at least 10 icon representations, got {}",
            reps.count()
        );
        let widths: Vec<isize> = reps.iter().map(|rep| rep.pixelsWide()).collect();
        for expected in [16, 32, 64, 128, 256, 512, 1024] {
            assert!(
                widths.contains(&expected),
                "missing {expected}px representation in AppIcon.icns (got {widths:?})"
            );
        }
    }
}
