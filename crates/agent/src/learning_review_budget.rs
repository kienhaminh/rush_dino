use std::collections::HashSet;

use rushdino_common::{AppError, Result};
use serde::Serialize;

use crate::learning_review_sources::LearningReviewCorpus;
use rushdino_common::digest::sha256_hex;

impl LearningReviewCorpus {
    pub(crate) fn limit_prompt_bytes(&mut self, budget: usize) -> Result<()> {
        if self.episodes.is_empty() {
            return Ok(());
        }
        let original_count = self.episodes.len();
        for episode in &mut self.episodes {
            while episode.sources.len() > 1 && encoded(episode)?.len() > budget / 2 {
                episode.sources.pop();
                episode.sources_truncated = true;
            }
        }
        while !self.episodes.is_empty() && encoded(&self.episodes)?.len() > budget {
            self.episodes.pop();
        }
        if self.episodes.is_empty() {
            return Err(AppError::Validation(
                "model context is too small for a learning episode".into(),
            ));
        }
        let retained: HashSet<_> = self
            .episodes
            .iter()
            .flat_map(|episode| {
                episode
                    .sources
                    .iter()
                    .map(|source| source.source_id.as_str())
            })
            .collect();
        self.sources.retain(|id, _| retained.contains(id.as_str()));
        self.analyzed_episodes = self.episodes.len();
        self.skipped_episodes += original_count - self.episodes.len();
        self.corpus_hash = sha256_hex(&encoded(&(&self.corpus_hash, budget, &self.episodes))?);
        Ok(())
    }
}

fn encoded(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|error| AppError::Agent(error.to_string()))
}
