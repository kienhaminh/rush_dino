use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use super::{map_change, DreamChange, CHANGE_COLUMNS, PIN_OPERATIONS};

/// One entry of Brain's changelog: what a bot added, edited, retired or deleted.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainChange {
    /// The dream change, or the pin created from the user's words.
    pub id: String,
    pub at: String,
    /// `dreamer`; for a pin creation, the authoring bot ID or `operator` for a legacy route.
    pub actor: String,
    /// `memory` or `pin`.
    pub kind: String,
    /// `added`, `edited`, `retired` or `deleted`.
    pub action: String,
    /// The stored operation, such as `rephrase` or `pin_delete`.
    pub operation: String,
    /// The text after the change; for a retire or delete, the text it took away.
    pub text: Option<String>,
    /// The text before an edit.
    pub previous_text: Option<String>,
    /// The user's own words of a pin, kept across the Dreamer's rewrites.
    pub original_text: Option<String>,
    pub reason: Option<String>,
    /// The note it changed.
    pub record_id: Option<String>,
    /// The topic of the note or pin it changed.
    pub attribute: Option<String>,
    pub pin_id: Option<String>,
    pub dream_id: Option<String>,
    /// Whether the operator can undo it now.
    pub undoable: bool,
    pub undone_at: Option<String>,
}

/// Operations Brain's changelog shows; evidence attaches and logged conflicts change no text.
const CHANGELOG_OPERATIONS: &str = "'add','merge','split','rephrase','retire','return','delete',\
     'reclassify','pin_rephrase','pin_retire','pin_delete'";

/// Whether undo can restore a change now, as far as a read can tell: it was applied by the
/// Dreamer, is not undone, and nothing it wrote moved on since.
const UNDOABLE: &str = "(status='applied' AND undone_at IS NULL AND
     CASE json_extract(detail_json,'$.maintenance')
       WHEN 'lesson' THEN EXISTS(SELECT 1 FROM memory_lessons WHERE id=json_extract(detail_json,'$.lessonId')
            AND version=json_extract(detail_json,'$.version'))
            AND (json_extract(detail_json,'$.kept') IS NULL OR EXISTS (
                SELECT 1 FROM memory_lessons WHERE id=json_extract(detail_json,'$.kept')
                AND version=json_extract(detail_json,'$.keptVersion') AND removed_at IS NULL
                AND (expires_at IS NULL OR julianday(expires_at)>julianday('now'))
            ))
       WHEN 'chat' THEN EXISTS(SELECT 1 FROM channel_memory_items WHERE id=json_extract(detail_json,'$.kept')
            AND channel_id=json_extract(detail_json,'$.channelId') AND updated_at=json_extract(detail_json,'$.stamp')
            AND kind<>'instruction' AND (SELECT count(*) FROM channel_memory_items WHERE channel_id=json_extract(detail_json,'$.channelId'))<30)
       ELSE pin_id IS NOT NULL AND NOT EXISTS (\
     SELECT 1 FROM json_each(COALESCE(json_extract(detail_json,'$.undo.versions'),'{}')) v \
     WHERE v.value IS NOT (SELECT updated_at FROM pinned_instructions WHERE id=v.key)) END)";

/// The wording and topic of the note a maintenance change edited. The journal never copies them,
/// so they come from the note's own versions.
fn note_wording(after: bool) -> String {
    let version = format!(
        "json_extract(detail_json,'$.version'){}",
        if after { "" } else { "-1" }
    );
    format!(
        "COALESCE((SELECT content FROM memory_lesson_versions \
           WHERE id=json_extract(detail_json,'$.lessonId') AND version={version}), \
         (SELECT content FROM memory_lessons \
           WHERE id=json_extract(detail_json,'$.lessonId') AND version={version}))"
    )
}

/// Brain's changelog, newest first: applied dream changes and operator pins.
pub async fn changelog(pool: &SqlitePool, limit: i64) -> Result<Vec<BrainChange>> {
    let rows = sqlx::query(&format!(
        "SELECT {CHANGE_COLUMNS}, COALESCE((SELECT attribute FROM memory_lessons \
           WHERE id=json_extract(detail_json,'$.lessonId')), (SELECT attribute FROM pinned_instructions \
           WHERE id=dream_changes.pin_id)) AS attribute, {before} AS note_before, \
         {after} AS note_after, {UNDOABLE} AS undoable FROM dream_changes \
         WHERE status IN ('applied','approved') \
         AND operation IN ({CHANGELOG_OPERATIONS}) ORDER BY decided_at DESC, rowid DESC LIMIT ?1",
        before = note_wording(false),
        after = note_wording(true),
    ))
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in &rows {
        let change = map_change(row)?;
        let lesson = change.detail["lessonId"].as_str().map(str::to_owned);
        let undoable: bool = row.try_get("undoable")?;
        let mut entry = change_entry(change, undoable);
        if lesson.is_some() {
            entry.record_id = lesson;
            entry.text = row.try_get("note_after")?;
            if entry.action == "edited" {
                entry.previous_text = row.try_get("note_before")?;
            }
        }
        entry.attribute = row.try_get("attribute")?;
        entries.push(entry);
    }
    let pins = sqlx::query(
        "SELECT p.id, p.created_at, p.attribute, p.source_message_id IS NOT NULL AS from_main, p.source_bot_id, \
         CASE WHEN p.deleted_at IS NULL THEN COALESCE(p.original_text, p.text) ELSE \
           (SELECT json_extract(c.detail_json,'$.undo.pins[0].originalText') FROM dream_changes c \
            WHERE c.pin_id=p.id AND c.operation='pin_delete' ORDER BY c.rowid DESC LIMIT 1) END \
         AS words FROM pinned_instructions p ORDER BY p.created_at DESC, p.rowid DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    for row in &pins {
        let words: Option<String> = row.try_get("words")?;
        let from_main: bool = row.try_get("from_main")?;
        let source_bot_id: Option<String> = row.try_get("source_bot_id")?;
        entries.push(BrainChange {
            id: row.try_get("id")?,
            at: row.try_get("created_at")?,
            actor: source_bot_id
                .unwrap_or_else(|| if from_main { "main" } else { "operator" }.to_owned()),
            kind: "pin".to_owned(),
            action: "added".to_owned(),
            operation: "pin_add".to_owned(),
            text: words.clone(),
            previous_text: None,
            original_text: words,
            reason: None,
            record_id: None,
            attribute: row.try_get("attribute")?,
            pin_id: row.try_get("id")?,
            dream_id: None,
            undoable: false,
            undone_at: None,
        });
    }
    entries.sort_by(|a, b| b.at.cmp(&a.at));
    entries.truncate(usize::try_from(limit).unwrap_or(0));
    Ok(entries)
}

fn change_entry(change: DreamChange, undoable: bool) -> BrainChange {
    let operation = change.operation.as_str();
    let pin = PIN_OPERATIONS.contains(&operation);
    let undo = &change.detail["undo"];
    let before = if pin {
        &undo["pins"][0]
    } else {
        &undo["restore"][0]
    };
    let before_text = before["text"].as_str().map(str::to_owned);
    let action = match operation {
        "add" | "split" => "added",
        "retire" | "pin_retire" => "retired",
        "delete" | "pin_delete" => "deleted",
        _ => "edited",
    };
    let text = match operation {
        // A retire or delete shows the text it took away.
        "retire" | "reclassify" | "return" | "delete" | "pin_retire" | "pin_delete" => {
            change.text.clone().or_else(|| before_text.clone())
        }
        _ => change.text.clone(),
    };
    let previous_text = match operation {
        "rephrase" | "pin_rephrase" => before_text,
        // A merge replaced every input.
        "merge" => {
            let texts: Vec<&str> = undo["restore"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|record| record["text"].as_str())
                .collect();
            (!texts.is_empty()).then(|| texts.join("\n"))
        }
        _ => None,
    };
    BrainChange {
        at: change
            .decided_at
            .clone()
            .unwrap_or_else(|| change.created_at.clone()),
        actor: "dreamer".to_owned(),
        kind: if pin { "pin" } else { "memory" }.to_owned(),
        action: action.to_owned(),
        operation: change.operation.clone(),
        text,
        previous_text,
        original_text: pin
            .then(|| before["originalText"].as_str().map(str::to_owned))
            .flatten(),
        reason: change.reason.clone(),
        record_id: change.record_id.clone(),
        attribute: None,
        pin_id: change.pin_id.clone(),
        dream_id: Some(change.dream_id.clone()),
        undoable,
        undone_at: change.undone_at.clone(),
        id: change.id,
    }
}
