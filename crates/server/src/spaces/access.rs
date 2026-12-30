//! Check new Space operations before they can create jobs. Approved work can
//! still return its receipt after a plugin is switched off.
use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

use super::kinds;

/// Plain text stays editable even when a specialized editor is switched off.
pub(crate) fn file_plugin(path: &str) -> Option<&'static str> {
    if let Some(bundle) = kinds::canvas_root(path) {
        return Some(if bundle.to_ascii_lowercase().ends_with(".slides") {
            "documents"
        } else {
            "design-studio"
        });
    }
    if kinds::is_document_name(path) {
        return Some("documents");
    }
    match kinds::kind_of(path) {
        kinds::FileKind::Video => Some("video"),
        kinds::FileKind::Song => Some("music"),
        _ => None,
    }
}

/// A standalone delimited table can also be edited as ordinary text.
/// A table inside a deck or board stays under that bundle's ownership.
pub(crate) fn is_table(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("csv") || ext.eq_ignore_ascii_case("tsv"))
        && kinds::canvas_root(path).is_none()
}

/// Only a plain table (or a table-to-table operation) can fall back. A
/// conversion to XLSX still needs the Documents plugin.
pub(crate) async fn selected_owner(
    pool: &SqlitePool,
    path: &str,
    destination: Option<&str>,
) -> Result<&'static str> {
    if is_table(path) && destination.is_none_or(is_table) {
        let enabled = crate::workspace_services::enabled_plugin_ids(pool).await?;
        if enabled.iter().any(|id| id == "documents") {
            return Ok("documents");
        }
    }
    Ok(owner(path, destination))
}

/// Choose the tool by the source, or by the target when converting plain
/// input such as Markdown to a document. Both specialized formats must be enabled.
pub(crate) fn owner(path: &str, destination: Option<&str>) -> &'static str {
    file_plugin(path)
        .or_else(|| destination.and_then(file_plugin))
        .unwrap_or("space")
}

pub(crate) fn check(
    plugin: &str,
    destination: Option<&str>,
    enabled: impl Fn(&str) -> bool,
) -> Result<()> {
    for id in [Some(plugin), destination].into_iter().flatten() {
        if !enabled(id) {
            return Err(AppError::forbidden(
                "plugin_disabled",
                format!("Enable the {id} plugin to use this feature."),
            ));
        }
    }
    Ok(())
}

pub(crate) async fn require(
    pool: &SqlitePool,
    plugin: &str,
    destination: Option<&str>,
) -> Result<()> {
    let ids = crate::workspace_services::enabled_plugin_ids(pool).await?;
    check(plugin, destination, |id| ids.iter().any(|item| item == id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_access_matrix() {
        let products = ["space", "documents", "design-studio", "music", "video"];
        for mask in 0..32 {
            let enabled = |id: &str| {
                products
                    .iter()
                    .enumerate()
                    .any(|(bit, name)| *name == id && mask & (1 << bit) != 0)
            };
            for (path, plugin) in [
                ("Deck.SLIDES/page.svg", "documents"),
                ("Board.canvas/page.svg", "design-studio"),
                ("report.PDF", "documents"),
                ("budget.xlsx", "documents"),
                ("song.song", "music"),
                ("demo.rdvideo", "video"),
                ("draft.md", "space"),
                ("list.csv", "space"),
                ("plain.txt", "space"),
                ("chart.svg", "space"),
            ] {
                assert_eq!(owner(path, None), plugin);
                assert_eq!(
                    check(owner(path, None), None, enabled).is_ok(),
                    enabled(plugin)
                );
            }
            assert_eq!(owner("draft.md", Some("draft.pdf")), "documents");
            assert_eq!(
                check(
                    owner("Board.canvas", Some("Board.pdf")),
                    file_plugin("Board.pdf"),
                    enabled
                )
                .is_ok(),
                enabled("documents") && enabled("design-studio")
            );
        }
    }
}
