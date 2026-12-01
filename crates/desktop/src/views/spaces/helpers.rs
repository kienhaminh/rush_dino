use serde_json::Value;

use crate::models::{BundledSpaceSpec, SpaceBotSummary, SpaceView};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryPreset {
    pub name: &'static str,
    pub description: &'static str,
    pub default_args: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntryState<'a> {
    pub spec: &'a BundledSpaceSpec,
    pub installed: bool,
}

pub fn display_space_name(id: &str) -> String {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Returns whether a catalog entry is already present in `installed_spaces`.
pub fn is_catalog_item_installed(spec: &BundledSpaceSpec, installed_spaces: &[SpaceView]) -> bool {
    installed_spaces.iter().any(|s| s.id == spec.id)
}

/// Filters or annotates the Space catalog against installed Spaces (plus optional search query).
pub fn filter_space_catalog<'a>(
    catalog: &'a [BundledSpaceSpec],
    installed_spaces: &[SpaceView],
    query: &str,
) -> Vec<CatalogEntryState<'a>> {
    let q = query.trim().to_ascii_lowercase();
    catalog
        .iter()
        .filter(|spec| {
            if q.is_empty() {
                return true;
            }
            spec.id.to_ascii_lowercase().contains(&q)
                || spec.description.to_ascii_lowercase().contains(&q)
                || spec.source.to_ascii_lowercase().contains(&q)
        })
        .map(|spec| CatalogEntryState {
            spec,
            installed: is_catalog_item_installed(spec, installed_spaces),
        })
        .collect()
}

/// Returns only catalog entries that are not yet installed.
pub fn available_space_catalog<'a>(
    catalog: &'a [BundledSpaceSpec],
    installed_spaces: &[SpaceView],
) -> Vec<&'a BundledSpaceSpec> {
    catalog
        .iter()
        .filter(|spec| !is_catalog_item_installed(spec, installed_spaces))
        .collect()
}

/// Resolves the Space Lead bot summary from `space.bots` or fallback `space.lead_bot`.
pub fn resolve_space_lead(space: &SpaceView) -> Option<SpaceBotSummary> {
    space.bots.iter().find(|bot| bot.lead).cloned().or_else(|| {
        space
            .lead_bot
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| SpaceBotSummary {
                id: id.to_owned(),
                name: id.to_owned(),
                lead: true,
            })
    })
}

/// Summarizes the Space Lead and starter bot count for compact list rows.
pub fn format_space_bots_summary(space: &SpaceView) -> Option<String> {
    if space.bots.is_empty() && space.lead_bot.as_deref().unwrap_or("").trim().is_empty() {
        return None;
    }
    if let Some(lead) = resolve_space_lead(space) {
        let peer_count = space.bots.iter().filter(|b| b.id != lead.id).count();
        if peer_count == 0 {
            Some(format!("Lead: {}", lead.name))
        } else if peer_count == 1 {
            Some(format!("Lead: {} · +1 bot", lead.name))
        } else {
            Some(format!("Lead: {} · +{} bots", lead.name, peer_count))
        }
    } else if space.bots.len() == 1 {
        Some("1 starter bot".to_owned())
    } else {
        Some(format!("{} starter bots", space.bots.len()))
    }
}

/// `1 screen`, `2 screens`: a count with a correctly pluralised noun (never `screen(s)`).
fn count_noun(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

/// One-line meta for the query panel heading: version (when known), screen and bot counts.
pub fn format_space_meta(space: &SpaceView) -> String {
    let mut parts = Vec::with_capacity(3);
    if let Some(version) = space
        .version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        parts.push(format!("v{version}"));
    }
    parts.push(count_noun(space.screens.len(), "screen", "screens"));
    parts.push(count_noun(space.bots.len(), "bot", "bots"));
    parts.join(" · ")
}

/// Validates a custom folder path or git URL before calling `install_space`.
pub fn validate_install_source(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a local folder path or git URL.".to_owned());
    }
    Ok(trimmed.to_owned())
}

/// Validates a query tool name and parses its JSON params object.
pub fn parse_query_input(tool_name: &str, params_json: &str) -> Result<(String, Value), String> {
    let tool = tool_name.trim();
    if tool.is_empty() {
        return Err("Select or enter a query name.".to_owned());
    }
    let raw_params = params_json.trim();
    let args = if raw_params.is_empty() {
        Value::Object(Default::default())
    } else {
        let parsed: Value = serde_json::from_str(raw_params)
            .map_err(|err| format!("Invalid JSON params: {err}"))?;
        if !parsed.is_object() {
            return Err("Query params must be a JSON object (e.g. {\"limit\": 10}).".to_owned());
        }
        parsed
    };
    Ok((tool.to_owned(), args))
}

/// Formats a query response `Value` as pretty JSON for the `sunken` output surface.
pub fn format_query_result(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// Known read-only query presets for bundled Spaces (`spaces/*/space.toml`), while still
/// allowing arbitrary custom query names for third-party Spaces.
pub fn preset_queries_for_space(space_id: &str) -> &'static [QueryPreset] {
    match space_id {
        "build" => &[
            QueryPreset {
                name: "build_list_repos",
                description: "List Build projects",
                default_args: "{\n  \"limit\": 20\n}",
            },
            QueryPreset {
                name: "build_list_sessions",
                description: "List Build sessions",
                default_args: "{\n  \"limit\": 20\n}",
            },
            QueryPreset {
                name: "build_get_session",
                description: "Get one Build session by id",
                default_args: "{\n  \"id\": \"\"\n}",
            },
            QueryPreset {
                name: "build_list_runs",
                description: "List Build execution runs",
                default_args: "{\n  \"limit\": 20\n}",
            },
        ],
        "research" => &[
            QueryPreset {
                name: "research_list_projects",
                description: "List Research projects",
                default_args: "{\n  \"limit\": 20\n}",
            },
            QueryPreset {
                name: "research_list_experiments",
                description: "List Research experiments",
                default_args: "{\n  \"limit\": 20\n}",
            },
            QueryPreset {
                name: "research_list_runs",
                description: "List experiment runs",
                default_args: "{\n  \"limit\": 20\n}",
            },
            QueryPreset {
                name: "research_list_papers",
                description: "List recorded papers",
                default_args: "{\n  \"limit\": 20\n}",
            },
        ],
        "office" => &[
            QueryPreset {
                name: "office_list_pages",
                description: "List Office pages",
                default_args: "{\n  \"limit\": 20\n}",
            },
            QueryPreset {
                name: "office_get_page",
                description: "Get one Office page by id",
                default_args: "{\n  \"id\": \"\"\n}",
            },
        ],
        "design" => &[QueryPreset {
            name: "design_list_files",
            description: "List Design files",
            default_args: "{\n  \"limit\": 20\n}",
        }],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_space(id: &str, enabled: bool) -> SpaceView {
        SpaceView {
            id: id.to_owned(),
            version: Some("0.4.0".to_owned()),
            description: format!("{id} workspace"),
            installed: true,
            enabled,
            screens: Vec::new(),
            lead_bot: Some(format!("{id}-lead")),
            bots: vec![
                SpaceBotSummary {
                    id: format!("{id}-lead"),
                    name: format!("{} Lead", display_space_name(id)),
                    lead: true,
                },
                SpaceBotSummary {
                    id: format!("{id}-worker"),
                    name: "Worker".to_owned(),
                    lead: false,
                },
            ],
            error: None,
        }
    }

    fn sample_catalog() -> Vec<BundledSpaceSpec> {
        vec![
            BundledSpaceSpec {
                id: "build".to_owned(),
                version: "0.4.0".to_owned(),
                description: "Engineering projects and sessions".to_owned(),
                source: "builtin:build".to_owned(),
            },
            BundledSpaceSpec {
                id: "research".to_owned(),
                version: "0.2.0".to_owned(),
                description: "Experiments and papers".to_owned(),
                source: "builtin:research".to_owned(),
            },
        ]
    }

    #[test]
    fn catalog_filtering_tracks_installed_and_search_query() {
        let catalog = sample_catalog();
        let installed = vec![sample_space("build", true)];

        let all = filter_space_catalog(&catalog, &installed, "");
        assert_eq!(all.len(), 2);
        assert!(all[0].installed);
        assert!(!all[1].installed);

        let filtered = filter_space_catalog(&catalog, &installed, "paper");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].spec.id, "research");

        let available = available_space_catalog(&catalog, &installed);
        assert_eq!(available.len(), 1);
        assert_eq!(available[0].id, "research");
    }

    #[test]
    fn space_bots_summary_highlights_lead_and_peers() {
        let space = sample_space("build", true);
        assert_eq!(
            format_space_bots_summary(&space).as_deref(),
            Some("Lead: Build Lead · +1 bot")
        );
    }

    #[test]
    fn space_meta_pluralises_counts_and_skips_missing_version() {
        let mut space = sample_space("build", true);
        assert_eq!(format_space_meta(&space), "v0.4.0 · 0 screens · 2 bots");

        space.version = None;
        space.bots.truncate(1);
        space.screens.push(crate::models::SpaceScreenSpec {
            id: "build".to_owned(),
            label: "Build".to_owned(),
            route: "/spaces/build".to_owned(),
            icon: "code".to_owned(),
        });
        assert_eq!(format_space_meta(&space), "1 screen · 1 bot");
    }

    #[test]
    fn parse_query_input_validates_tool_and_json_object() {
        assert!(parse_query_input("", "{}").is_err());
        assert!(parse_query_input("build_list_repos", "[1, 2]").is_err());
        assert!(parse_query_input("build_list_repos", "{bad").is_err());

        let (tool, args) = parse_query_input(" build_list_repos ", "").unwrap();
        assert_eq!(tool, "build_list_repos");
        assert_eq!(args, json!({}));

        let (tool, args) = parse_query_input("build_list_repos", "{\"limit\": 5}").unwrap();
        assert_eq!(tool, "build_list_repos");
        assert_eq!(args, json!({ "limit": 5 }));
    }

    #[test]
    fn format_query_result_pretty_prints_json() {
        let out = format_query_result(&json!({ "ok": true, "count": 2 }));
        assert!(out.contains('\n'));
        assert!(out.contains("\"ok\": true"));
    }

    #[test]
    fn validate_install_source_trims_and_rejects_blank() {
        assert!(validate_install_source("   ").is_err());
        assert_eq!(
            validate_install_source("  https://github.com/org/space.git ").unwrap(),
            "https://github.com/org/space.git"
        );
    }
}
