//! Plugin catalog and installation state rendered on the Plugins page.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub source: String,
    pub built_in: bool,
    pub default_enabled: bool,
    pub tools: Vec<String>,
    pub views: Vec<String>,
    pub installed: bool,
    pub enabled: bool,
    pub skills: Vec<String>,
    pub connector_count: usize,
    pub installed_at: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PluginsListResponse {
    pub items: Vec<PluginRecord>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum PluginsLoad {
    #[default]
    Idle,
    Loading,
    Ready(Vec<PluginRecord>),
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct PluginsData {
    pub items: PluginsLoad,
    pub busy: Option<String>,
    pub error: Option<String>,
    generation: u64,
}

impl PluginsData {
    pub fn begin_load(&mut self) -> u64 {
        self.generation += 1;
        if matches!(self.items, PluginsLoad::Idle | PluginsLoad::Failed(_)) {
            self.items = PluginsLoad::Loading;
        }
        self.generation
    }

    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

impl PluginRecord {
    pub fn builtin(&self) -> bool {
        self.built_in && self.source == "catalog"
    }
}

impl PluginsData {
    /// Only compiled catalog records can own UI.
    pub fn view_enabled(&self, view: &str) -> bool {
        let PluginsLoad::Ready(items) = &self.items else {
            // Never expose a cached folder while the server's plugin list is pending.
            return view != "space";
        };
        items
            .iter()
            .any(|p| p.builtin() && p.installed && p.enabled && p.views.iter().any(|v| v == view))
    }

    pub fn section_enabled(&self, section: crate::state::NavSection) -> bool {
        use crate::state::NavSection;
        match section {
            NavSection::Board => self.view_enabled("board"),
            NavSection::Spaces => self.view_enabled("space"),
            NavSection::Channels => self.view_enabled("telegram"),
            _ => true,
        }
    }

    pub fn editor_kind(&self, kind: super::spaces::FileKind) -> super::spaces::FileKind {
        use super::spaces::FileKind;
        match kind {
            FileKind::Doc | FileKind::Table if !self.file_enabled(kind) => FileKind::Text,
            _ => kind,
        }
    }

    pub fn file_enabled(&self, kind: super::spaces::FileKind) -> bool {
        use super::spaces::FileKind;
        match kind {
            FileKind::Folder => self.view_enabled("space"),
            FileKind::Canvas => self.view_enabled("canvas"),
            FileKind::Slides => self.view_enabled("slides"),
            FileKind::Video => self.view_enabled("video"),
            FileKind::Song => self.view_enabled("song"),
            FileKind::Doc | FileKind::Office => self.view_enabled("document"),
            FileKind::Table => self.view_enabled("spreadsheet"),
            FileKind::Pdf => self.view_enabled("pdf"),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{models::spaces::FileKind, state::NavSection};

    fn space() -> PluginRecord {
        PluginRecord {
            built_in: true,
            source: "catalog".into(),
            views: vec!["space".into()],
            installed: true,
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn only_catalog_records_gate_native_views() {
        let mut data = PluginsData::default();
        assert!(data.view_enabled("board"));
        let mut record: PluginRecord = serde_json::from_str(r#"{"id":"board","views":["board","video"],"tools":["tasks"],"installed":true,"enabled":false,"defaultEnabled":true,"source":"catalog","builtIn":true}"#).unwrap();
        assert!(record.default_enabled);
        data.items = PluginsLoad::Ready(vec![space(), record.clone()]);
        assert!(!data.section_enabled(NavSection::Board));
        assert!(data.section_enabled(NavSection::Chat));
        assert!(!data.file_enabled(FileKind::Video));
        assert!(!data.file_enabled(FileKind::Slides));
        record.built_in = false;
        data.items = PluginsLoad::Ready(vec![space(), record]);
        assert!(!data.view_enabled("board"));
    }

    #[test]
    fn disabled_documents_falls_back_to_plain_text() {
        let data = PluginsData {
            items: PluginsLoad::Ready(vec![
                space(),
                PluginRecord {
                    built_in: true,
                    source: "catalog".into(),
                    views: vec![
                        "document".into(),
                        "spreadsheet".into(),
                        "slides".into(),
                        "pdf".into(),
                    ],
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        for kind in [FileKind::Doc, FileKind::Table, FileKind::Text] {
            assert_eq!(data.editor_kind(kind), FileKind::Text);
            assert!(data.file_enabled(data.editor_kind(kind)));
        }
        for kind in [FileKind::Slides, FileKind::Pdf, FileKind::Office] {
            assert!(!data.file_enabled(data.editor_kind(kind)));
        }
    }

    #[test]
    fn direct_files_do_not_require_the_folder_browser() {
        let data = PluginsData {
            items: PluginsLoad::Ready(vec![PluginRecord {
                built_in: true,
                source: "catalog".into(),
                views: [
                    "canvas",
                    "song",
                    "video",
                    "document",
                    "spreadsheet",
                    "slides",
                    "pdf",
                ]
                .map(String::from)
                .into(),
                ..space()
            }]),
            ..Default::default()
        };
        for path in [
            "x.canvas",
            "x.song",
            "x.rdvideo",
            "x.md",
            "x.csv",
            "x.slides",
            "x.pdf",
            #[cfg(target_os = "macos")]
            "x.docx",
            "x.txt",
        ] {
            let kind = FileKind::from_name(path);
            assert!(kind.opens_as_page() && data.file_enabled(kind), "{path}");
            assert_eq!(data.editor_kind(kind), kind);
        }
        assert!(!data.file_enabled(FileKind::Folder));
        assert!(!data.section_enabled(NavSection::Spaces));
    }
}
