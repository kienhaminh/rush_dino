//! macOS menu bar and standard shortcuts (Apple HIG: app, File, Edit, View, Go and Window menus;
//! every shortcut is reachable from a menu item).

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};
use gpui_component::input;

pub use crate::macos_app::APP_NAME;

actions!(
    rushdino,
    [
        About,
        CheckForUpdates,
        Quit,
        OpenSettings,
        NewConversation,
        CloseWindow,
        Minimize,
        Zoom,
        ToggleSidebar,
        ToggleBrowser,
        GoHome,
        GoBrain,
        GoChannels,
        GoSpaces,
        GoPlugins,
        GoBoard,
        Hide,
        HideOthers,
        ShowAll,
        EndShow
    ]
);

/// The key context of the window that shows a deck.
pub const SHOW: &str = "DeckShow";

/// Window-independent shortcuts. Window actions are handled by the root shell.
pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-n", NewConversation, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-\\", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-b", ToggleBrowser, None),
        KeyBinding::new("cmd-1", GoHome, None),
        KeyBinding::new("cmd-2", GoBrain, None),
        KeyBinding::new("cmd-3", GoChannels, None),
        KeyBinding::new("cmd-4", GoSpaces, None),
        KeyBinding::new("cmd-5", GoPlugins, None),
        KeyBinding::new("cmd-6", GoBoard, None),
    ]
}

pub fn app_menus(plugins: &crate::models::plugins::PluginsData) -> Vec<Menu> {
    vec![
        Menu::new(APP_NAME).items([
            MenuItem::action(format!("About {APP_NAME}"), About),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(format!("Hide {APP_NAME}"), Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {APP_NAME}"), Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Conversation", NewConversation),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items(
            [
                Some(MenuItem::action("Toggle Sidebar", ToggleSidebar)),
                plugins
                    .view_enabled("browser")
                    .then(|| MenuItem::action("Toggle Browser", ToggleBrowser)),
            ]
            .into_iter()
            .flatten(),
        ),
        Menu::new("Go").items(
            [
                Some(MenuItem::action("Home", GoHome)),
                Some(MenuItem::action("Brain", GoBrain)),
                plugins
                    .view_enabled("telegram")
                    .then(|| MenuItem::action("Channels", GoChannels)),
                plugins
                    .view_enabled("space")
                    .then(|| MenuItem::action("My Space", GoSpaces)),
                Some(MenuItem::action("Plugins", GoPlugins)),
                plugins
                    .view_enabled("board")
                    .then(|| MenuItem::action("Board", GoBoard)),
            ]
            .into_iter()
            .flatten(),
        ),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
    ]
}

/// Installs the menu bar, the shortcuts and the app-level handlers. The app quits when its
/// last window closes; with its icon in the menu bar, closing the window only hides it
/// ([`crate::menu_bar`]).
pub fn init(cx: &mut App) {
    cx.bind_keys(key_bindings());
    // Ends a show of slides, whatever the slide does with its keys. No menu is in sight then.
    cx.bind_keys([KeyBinding::new("escape", EndShow, Some(SHOW))]);
    cx.on_action(|_: &About, _| crate::macos_app::show_about_panel());
    cx.on_action(|_: &Quit, cx| {
        // Only without a window in front: the main window answers for itself.
        if !crate::views::file_page::check_artifact_edits(cx) && !crate::menu_bar::quit(cx) {
            cx.quit();
        }
    });
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    cx.set_menus(app_menus(&Default::default()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Action, Keystroke};

    fn bound_action(keys: &'static str) -> Option<&'static str> {
        let typed = [Keystroke::parse(keys).unwrap()];
        key_bindings()
            .iter()
            .find(|b| b.match_keystrokes(&typed) == Some(false))
            .map(|b| b.action().name())
    }

    fn menu_actions(items: &[MenuItem], out: &mut Vec<&'static str>) {
        for item in items {
            match item {
                MenuItem::Action { action, .. } => out.push(action.name()),
                MenuItem::Submenu(menu) => menu_actions(&menu.items, out),
                _ => {}
            }
        }
    }

    #[test]
    fn standard_mac_shortcuts_map_to_their_actions() {
        assert_eq!(bound_action("cmd-q"), Some(Quit.name()));
        assert_eq!(bound_action("cmd-h"), Some(Hide.name()));
        assert_eq!(bound_action("alt-cmd-h"), Some(HideOthers.name()));
        assert_eq!(bound_action("cmd-,"), Some(OpenSettings.name()));
        assert_eq!(bound_action("cmd-n"), Some(NewConversation.name()));
        assert_eq!(bound_action("cmd-w"), Some(CloseWindow.name()));
        assert_eq!(bound_action("cmd-m"), Some(Minimize.name()));
        assert_eq!(bound_action("cmd-\\"), Some(ToggleSidebar.name()));
        assert_eq!(bound_action("cmd-shift-b"), Some(ToggleBrowser.name()));
        assert_eq!(bound_action("cmd-1"), Some(GoHome.name()));
        assert_eq!(bound_action("cmd-2"), Some(GoBrain.name()));
        assert_eq!(bound_action("cmd-3"), Some(GoChannels.name()));
        assert_eq!(bound_action("cmd-4"), Some(GoSpaces.name()));
        assert_eq!(bound_action("cmd-5"), Some(GoPlugins.name()));
        assert_eq!(bound_action("cmd-6"), Some(GoBoard.name()));
    }

    #[test]
    fn disabled_views_leave_their_menu_without_removing_plugins() {
        use crate::models::plugins::{PluginRecord, PluginsData, PluginsLoad};
        let mut plugins = PluginsData::default();
        plugins.items = PluginsLoad::Ready(vec![PluginRecord {
            built_in: true,
            source: "catalog".into(),
            installed: true,
            enabled: false,
            views: vec![
                "board".into(),
                "space".into(),
                "telegram".into(),
                "browser".into(),
            ],
            ..Default::default()
        }]);
        let mut actions = Vec::new();
        for menu in app_menus(&plugins) {
            menu_actions(&menu.items, &mut actions);
        }
        assert!(actions.contains(&GoPlugins.name()));
        assert!(actions.contains(&GoHome.name()));
        for hidden in [
            GoBoard.name(),
            GoSpaces.name(),
            GoChannels.name(),
            ToggleBrowser.name(),
        ] {
            assert!(!actions.contains(&hidden));
        }
    }

    #[test]
    fn every_shortcut_is_reachable_from_a_menu() {
        use crate::models::plugins::{PluginRecord, PluginsData, PluginsLoad};
        let mut plugins = PluginsData::default();
        plugins.items = PluginsLoad::Ready(vec![PluginRecord {
            built_in: true,
            source: "catalog".into(),
            installed: true,
            enabled: true,
            views: ["board", "space", "telegram", "browser"]
                .map(String::from)
                .into(),
            ..Default::default()
        }]);
        let menus = app_menus(&plugins);
        let names: Vec<_> = menus.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(names, [APP_NAME, "File", "Edit", "View", "Go", "Window"]);
        assert!(matches!(
            &menus[0].items[0],
            MenuItem::Action { name, .. } if name.as_ref() == "About RushDino"
        ));
        // Right under About: it runs both checks and opens the update popover.
        assert!(matches!(
            &menus[0].items[1],
            MenuItem::Action { name, action, .. }
                if name.as_ref() == "Check for Updates…"
                    && action.name() == CheckForUpdates.name()
        ));
        let mut actions = Vec::new();
        for menu in &menus {
            menu_actions(&menu.items, &mut actions);
        }
        for binding in key_bindings() {
            let name = binding.action().name();
            assert!(
                actions.contains(&name),
                "{name} has a shortcut but no menu item"
            );
        }
    }
}
