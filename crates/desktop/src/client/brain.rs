//! Brain routes (docs/features/memory.md): records, pins, changelog, skills, SIM ledger,
//! health digest, skill proposals, learning agenda, and research briefs.

use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::models::brain::{
    AgendaResponse, BrainChange, ChangesResponse, CollisionsResponse, DerivedRecord,
    DreamHealthDigest, LearningAgendaItem, NearCollision, PinnedInstruction, PinsResponse,
    RecordsResponse, ResearchBrief, ResearchBriefsResponse, SimEntry, SimResponse, SkillProposal,
    SkillProposalsResponse, SkillRecord, SkillsResponse, path_segment,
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

    pub async fn brain_skill_proposals(&self) -> Result<Vec<SkillProposal>, ApiError> {
        Ok(self
            .get::<SkillProposalsResponse>("/api/dreams/skill-proposals")
            .await?
            .proposals
            .into_iter()
            .map(|view| view.proposal)
            .collect())
    }

    pub async fn apply_skill_proposal(&self, id: &str) -> Result<(), ApiError> {
        let path = format!("/api/dreams/skill-proposals/{}/apply", path_segment(id));
        self.post_json::<Value>(&path, Some(&json!({})))
            .await
            .map(|_| ())
    }

    pub async fn decide_skill_proposal(&self, id: &str, decision: &str) -> Result<(), ApiError> {
        let path = format!("/api/dreams/skill-proposals/{}/decide", path_segment(id));
        self.post_json::<Value>(&path, Some(&json!({ "decision": decision })))
            .await
            .map(|_| ())
    }

    pub async fn brain_health(&self) -> Result<DreamHealthDigest, ApiError> {
        self.get::<DreamHealthDigest>("/api/dreams/health").await
    }

    pub async fn brain_sim(&self) -> Result<Vec<SimEntry>, ApiError> {
        Ok(self
            .get::<SimResponse>("/api/dreams/sim?limit=100")
            .await?
            .entries)
    }

    pub async fn brain_agenda(&self) -> Result<Vec<LearningAgendaItem>, ApiError> {
        Ok(self
            .get::<AgendaResponse>("/api/dreams/learning-agenda?limit=100")
            .await?
            .items)
    }

    pub async fn enqueue_brain_agenda(
        &self,
        gap_key: &str,
        target_scope: &str,
        query: &str,
        summary: &str,
    ) -> Result<LearningAgendaItem, ApiError> {
        self.post_json::<LearningAgendaItem>(
            "/api/dreams/learning-agenda",
            Some(&json!({
                "gapKey": gap_key,
                "targetScope": target_scope,
                "query": query,
                "summary": summary,
            })),
        )
        .await
    }

    pub async fn dismiss_brain_agenda(&self, id: &str) -> Result<(), ApiError> {
        let path = format!("/api/dreams/learning-agenda/{}/dismiss", path_segment(id));
        self.post_json::<Value>(&path, Some(&json!({})))
            .await
            .map(|_| ())
    }

    pub async fn brain_research_briefs(&self) -> Result<Vec<ResearchBrief>, ApiError> {
        Ok(self
            .get::<ResearchBriefsResponse>("/api/dreams/research-briefs?limit=100")
            .await?
            .briefs)
    }

    /// Undoes a change the Dreamer applied; `reason` is `wrong`, `unclear` or `not_now`.
    pub async fn undo_brain_change(&self, change_id: &str, reason: &str) -> Result<(), ApiError> {
        let path = format!("/api/dreams/journal/{}/undo", path_segment(change_id));
        self.post_json::<Value>(&path, Some(&json!({ "reason": reason })))
            .await
            .map(|_| ())
    }
}
