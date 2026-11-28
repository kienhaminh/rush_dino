use chrono::Utc;
use rushdino_common::{error::RefusalKind, AppError, Result};
use uuid::Uuid;

use crate::{
    agent_progress::humanize_agent_name,
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestPayload, InputRequestSpec, InputRequestStatus, ShellApprovalDetails,
    },
};

use super::{Chat, Guard, APPROVAL_REJECTED};

pub(super) const JEV_REASON: &str = "looks like it could do harm that cannot be undone";

pub(super) struct ApprovalPrompt<'a> {
    pub approval: Option<ShellApprovalDetails>,
    pub summary: String,
    pub reason: &'a str,
    pub explanation: String,
    pub title_suffix: &'a str,
    pub noun: &'a str,
    pub grant_key: &'a str,
}

impl Guard {
    pub(super) async fn prompt_operator_approval(
        &self,
        chat: Option<&Chat>,
        agent: &str,
        prompt: ApprovalPrompt<'_>,
    ) -> Result<()> {
        if let Some(chat) = chat {
            if self.has_session_grant(&chat.conversation_id, prompt.grant_key) {
                return Ok(());
            }
        }
        let Some(chat) = chat else {
            return Err(AppError::Agent(format!(
                "This {} {} and needs the user's OK, but there is no chat to ask in.",
                prompt.noun, prompt.reason
            )));
        };
        let description = format!("{}\n{}", prompt.summary, prompt.explanation);
        let description = if description.chars().count() <= 1024 {
            description
        } else {
            prompt.explanation
        };
        let name = humanize_agent_name(agent);
        let title = format!("{name} {}", prompt.title_suffix);
        let option = |label: &str, value: &str| InputFieldOption {
            label: label.to_owned(),
            value: value.to_owned(),
        };
        let result = self
            .broker
            .request_shell_approval(InputRequest {
                request_id: Uuid::new_v4().to_string(),
                session_id: chat.session_id.clone(),
                conversation_id: chat.conversation_id.clone(),
                run_id: chat.run_id.clone(),
                payload: InputRequestPayload {
                    approval: prompt.approval,
                    spec: InputRequestSpec {
                        version: 1,
                        columns: 1,
                        kind: InputRequestKind::Question,
                        title,
                        description: Some(description),
                        submit_label: None,
                        cancel_label: Some("Deny".to_owned()),
                        fields: vec![InputFieldSpec {
                            name: "decision".to_owned(),
                            label: "Decision".to_owned(),
                            description: None,
                            field_type: InputFieldType::Select,
                            required: true,
                            placeholder: None,
                            default_value: None,
                            min: None,
                            max: None,
                            min_length: None,
                            max_length: None,
                            options: vec![
                                option("Allow", "allow"),
                                option("Allow for this session", "allow_session"),
                                option("Deny", "deny"),
                            ],
                            section: None,
                            visible_when: None,
                        }],
                        sections: Vec::new(),
                    },
                },
                created_at: Utc::now().to_rfc3339(),
            })
            .await?;
        let decision = match (result.status, result.values) {
            (InputRequestStatus::Submitted, Some(values)) => {
                values["decision"].as_str().map(str::to_owned)
            }
            _ => None,
        };
        let message = match decision.as_deref() {
            Some("allow") => return Ok(()),
            Some("allow_session") => {
                self.record_session_grant(&chat.conversation_id, prompt.grant_key);
                return Ok(());
            }
            Some("deny") | None => format!("The user did not allow this {}. It did not run. Tell the user they declined this attempt; do not bypass or retry under the same authorization. A later explicit operator grant for the resolved action requires a new normal approval check.", prompt.noun),
            Some(instead) => format!("The user did not allow this {} and answered: {instead}", prompt.noun),
        };
        // A refusal, not a tool failure: the trace records the user's rejection.
        Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: APPROVAL_REJECTED,
            message,
        })
    }
}
