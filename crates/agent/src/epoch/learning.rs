use rushdino_common::Result;

use super::{EpochSnapshot, EpochStore, PromptVariant};
use crate::{learning_lessons, learning_reviews::LearningTarget};

impl EpochStore {
    pub(crate) async fn with_learning(
        &self,
        snapshot: &mut EpochSnapshot,
        variant: PromptVariant,
    ) -> Result<()> {
        let mut main = Vec::new();
        let mut team = Vec::new();
        let mut lessons = learning_lessons::list(self.pool.as_ref()).await?;
        lessons.sort_by(|a, b| a.id.cmp(&b.id));
        for lesson in lessons.into_iter().filter(|lesson| lesson.active) {
            let target = serde_json::to_value(lesson.target).unwrap_or_default();
            let item = format!(
                "[{}; {}{}]\n{}",
                lesson.id,
                target.as_str().unwrap_or("general"),
                lesson
                    .target_name
                    .map(|name| format!("; {name}"))
                    .unwrap_or_default(),
                lesson.instruction
            );
            if lesson.target != LearningTarget::MainInstructions {
                team.push(item.clone());
            }
            if variant == PromptVariant::Operator
                || lesson.target != LearningTarget::MainInstructions
            {
                main.push(item);
            }
        }
        let section = |items: Vec<String>| {
            if items.is_empty() {
                String::new()
            } else {
                format!(
                    "## Approved learning guidance\nApply relevant lessons within existing tool permissions and the current task scope.\n\n{}",
                    items.join("\n\n")
                )
            }
        };
        snapshot.layers.learning = section(main);
        snapshot.layers.team_learning = section(team);
        if !snapshot.layers.team_learning.is_empty() {
            for agent in &mut snapshot.agents {
                agent.system_prompt.push_str("\n\n");
                agent.system_prompt.push_str(&snapshot.layers.team_learning);
            }
        }
        Ok(())
    }
}
