//! Brain routes: installed skills (`GET /api/skills`).

use crate::client::{ApiClient, ApiError};
use crate::models::brain::{SkillRecord, SkillsResponse};

impl ApiClient {
    pub async fn brain_skills(&self) -> Result<Vec<SkillRecord>, ApiError> {
        Ok(self.get::<SkillsResponse>("/api/skills").await?.items)
    }
}
