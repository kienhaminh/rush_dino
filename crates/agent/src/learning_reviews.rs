use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LearningCategory {
    MissingGuidance,
    NonCompliance,
    HarmfulGuidance,
    FailedSkillTrigger,
    RuntimeDefect,
}

impl LearningCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingGuidance => "missing_guidance",
            Self::NonCompliance => "non_compliance",
            Self::HarmfulGuidance => "harmful_guidance",
            Self::FailedSkillTrigger => "failed_skill_trigger",
            Self::RuntimeDefect => "runtime_defect",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LearningTarget {
    MainInstructions,
    Skill,
    Knowledge,
    ToolUsage,
    Runtime,
    #[default]
    General,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LearningScope {
    System,
    Project,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LearningEvidence {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub span_id: Option<String>,
    #[serde(default = "default_source_kind")]
    pub source_kind: String,
    pub run_id: String,
    pub conversation_id: String,
    pub epoch_id: String,
    pub source_id: String,
    pub source_hash: String,
    pub quote: String,
    pub source_text: String,
    pub trace_id: Option<String>,
    pub source_truncated: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LearningFinding {
    #[serde(default)]
    pub target: LearningTarget,
    #[serde(default)]
    pub target_name: Option<String>,
    pub id: String,
    pub category: LearningCategory,
    pub title: String,
    pub explanation: String,
    pub suggestion: String,
    pub occurrences: usize,
    pub eligible: bool,
    pub evidence: Vec<LearningEvidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LearningReview {
    pub id: String,
    pub project_id: Option<String>,
    pub scope: LearningScope,
    pub created_at: String,
    pub model: Option<String>,
    pub analyzed_episodes: usize,
    pub skipped_episodes: usize,
    pub rejected_findings: usize,
    pub findings: Vec<LearningFinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearningReviewList {
    pub items: Vec<LearningReview>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModelReply {
    pub findings: Vec<ModelFinding>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModelFinding {
    #[serde(default)]
    pub target: LearningTarget,
    #[serde(default)]
    pub target_name: Option<String>,
    pub category: LearningCategory,
    pub title: String,
    pub explanation: String,
    pub suggestion: String,
    pub evidence: Vec<ModelEvidence>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModelEvidence {
    pub source_id: String,
    pub quote: String,
}

fn default_source_kind() -> String {
    "run".into()
}
