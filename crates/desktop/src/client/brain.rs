//! Brain routes (docs/features/memory.md): records, collisions, pins, changelog, and skills.

use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::brain::{
    BrainChange, ChangesResponse, CollisionsResponse, DerivedRecord, NearCollision,
    PinnedInstruction, PinsResponse, RecordsResponse, SkillRecord, SkillsResponse, path_segment,
};

/// Changelog entries the page loads; the server caps the limit at 500.
const CHANGES_LIMIT: u32 = 500;

impl ApiClient {
    pub async fn brain_records(&self) -> Result<Vec<DerivedRecord>, ApiError> {
        Ok(self
            .get::<RecordsResponse>("/api/dreams/records")
            .await?
            .records)
    }

    pub async fn brain_collisions(&self) -> Result<Vec<NearCollision>, ApiError> {
        Ok(self
            .get::<CollisionsResponse>("/api/dreams/collisions")
            .await?
            .collisions)
    }

    pub async fn resolve_brain_collision(
        &self,
        change_id: &str,
        resolution: &str,
    ) -> Result<(), ApiError> {
        let path = format!("/api/dreams/collisions/{}/resolve", path_segment(change_id));
        self.post_json::<Value>(&path, Some(&json!({ "resolution": resolution })))
            .await
            .map(|_| ())
    }

    pub async fn brain_pins(&self) -> Result<Vec<PinnedInstruction>, ApiError> {
        Ok(self
            .get::<PinsResponse>("/api/pinned-instructions")
            .await?
            .pins)
    }

    pub async fn brain_changes(&self) -> Result<Vec<BrainChange>, ApiError> {
        let path = format!("/api/brain/changes?limit={CHANGES_LIMIT}");
        Ok(self.get::<ChangesResponse>(&path).await?.changes)
    }

    pub async fn brain_skills(&self) -> Result<Vec<SkillRecord>, ApiError> {
        Ok(self.get::<SkillsResponse>("/api/skills").await?.items)
    }

    /// Undoes a change the Dreamer applied; `reason` is `wrong`, `unclear` or `not_now`.
    pub async fn undo_brain_change(&self, change_id: &str, reason: &str) -> Result<(), ApiError> {
        let path = format!("/api/dreams/journal/{}/undo", path_segment(change_id));
        self.post_json::<Value>(&path, Some(&json!({ "reason": reason })))
            .await
            .map(|_| ())
    }
}
