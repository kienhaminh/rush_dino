//! Bots explain the app from `crates/catalog/guide/screens.yaml` (the `app_guide` tool), so
//! every screen the sidebar or Settings can open needs an entry there.
use super::{NavSection, SettingsSectionKind};

const GUIDE: &str = include_str!("../../catalog/guide/screens.yaml");

/// The guide entry for a sidebar page; Settings is covered page by page below.
fn nav_entry(section: NavSection) -> Option<&'static str> {
    match section {
        NavSection::Chat => Some("home"),
        NavSection::Brain => Some("brain"),
        NavSection::Groups => Some("groups"),
        NavSection::Board => Some("board"),
        NavSection::Channels => Some("channels"),
        NavSection::Spaces => Some("my_space"),
        NavSection::Settings => None,
    }
}

fn settings_entry(section: SettingsSectionKind) -> &'static str {
    match section {
        SettingsSectionKind::Providers => "providers",
        SettingsSectionKind::Connectors => "connectors",
        SettingsSectionKind::McpServers => "mcp_servers",
        SettingsSectionKind::Usage => "usage",
        SettingsSectionKind::Server => "server",
        SettingsSectionKind::App => "app",
        SettingsSectionKind::Sandbox => "sandbox",
        SettingsSectionKind::Evals => "evals",
        SettingsSectionKind::Background => "background",
    }
}

#[test]
fn every_screen_has_a_guide_entry() {
    let ids: Vec<&str> = GUIDE
        .lines()
        .filter_map(|line| line.strip_prefix("- id: "))
        .map(str::trim)
        .collect();
    let nav = [
        NavSection::Chat,
        NavSection::Brain,
        NavSection::Groups,
        NavSection::Board,
        NavSection::Channels,
        NavSection::Spaces,
        NavSection::Settings,
    ];
    let settings = [
        SettingsSectionKind::Providers,
        SettingsSectionKind::Connectors,
        SettingsSectionKind::McpServers,
        SettingsSectionKind::Usage,
        SettingsSectionKind::Server,
        SettingsSectionKind::App,
        SettingsSectionKind::Sandbox,
        SettingsSectionKind::Evals,
        SettingsSectionKind::Background,
    ];
    let wanted: Vec<&str> = nav
        .into_iter()
        .filter_map(nav_entry)
        .chain(settings.into_iter().map(settings_entry))
        .collect();
    for id in &wanted {
        assert!(ids.contains(id), "screens.yaml has no `{id}` entry");
    }
    assert_eq!(
        ids.len(),
        wanted.len(),
        "screens.yaml lists a screen the app does not have: {ids:?}"
    );
}
