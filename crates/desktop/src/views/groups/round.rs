//! Live activity summary for a group chat: which bots have a turn queued or running.

use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupRound {
    #[serde(default)]
    pub working: Vec<GroupTurn>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupTurn {
    pub bot_id: String,
    pub state: String,
}

impl GroupRound {
    /// At least one bot has a turn queued or running.
    pub fn live(&self) -> bool {
        !self.working.is_empty()
    }

    /// Each bot currently working, listed once.
    pub fn speaking(&self) -> Vec<&GroupTurn> {
        let mut seen = std::collections::HashSet::new();
        self.working
            .iter()
            .filter(|turn| seen.insert(&turn.bot_id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaking_deduplicates_working_bots() {
        let round: GroupRound = serde_json::from_value(serde_json::json!({
            "working": [
                {"botId": "lyrics", "state": "processing"},
                {"botId": "drums", "state": "pending"},
                {"botId": "drums", "state": "processing"}
            ]
        }))
        .unwrap();
        assert!(round.live());
        let speaking: Vec<_> = round.speaking().iter().map(|t| t.bot_id.as_str()).collect();
        assert_eq!(speaking, ["lyrics", "drums"]);
    }
}
