//! `ask_main`: a team agent's question to Main (ADR 0035). Main answers from the Memory it may
//! read for the agent's scope (global, plus the agent's Project), returning its sources, and
//! asks the user only when nothing there answers. Every question and answer is logged in
//! [`MainQuestions`], where dreams read it.
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

use rushdino_common::{jev::JevClient, AppError, Result};

use crate::{
    dreaming::records,
    main_questions::{key_of, least_trusted, Asker, MainQuestions, Source},
    memory::query_terms,
    observations::{ObservationStore, Provenance},
    project_scope,
    system_broker::{
        InputFieldSpec, InputFieldType, InputRequest, InputRequestKind, InputRequestPayload,
        InputRequestSpec, InputRequestStatus, SharedSystemBroker,
    },
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

/// Candidates of each kind shown to Jev.
const CANDIDATES: usize = 16;
/// Jev's chance at or above which a source answers the question.
const ANSWER_THRESHOLD: f64 = 0.5;
/// Fits a question card's description.
const QUESTION_CHARS: usize = 1_000;
/// Fits a question card's title.
const TITLE_CHARS: usize = 240;
const UNAVAILABLE: &str = "Main's evaluator is unavailable, so it cannot tell whether Memory \
     answers this question, and it did not ask the user. Go on with your brief, or ask again \
     later.";

/// What Main found for a question.
enum Found {
    /// The sources Jev finds answer it; none when nothing could.
    Sources(Vec<Source>),
    /// Sources may answer it, but no evaluator could judge them.
    Unavailable,
}

pub struct AskMainTool {
    pool: Arc<SqlitePool>,
    questions: MainQuestions,
    observations: ObservationStore,
    jev: Option<Arc<JevClient>>,
    broker: SharedSystemBroker,
    declined_hours: u32,
}

impl AskMainTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        jev: Option<Arc<JevClient>>,
        broker: SharedSystemBroker,
    ) -> Self {
        Self {
            questions: MainQuestions::new((*pool).clone()),
            observations: ObservationStore::new(pool.clone()),
            pool,
            jev,
            broker,
            declined_hours: 168,
        }
    }

    /// Lets a question the user declined reach the user again after `hours`.
    pub fn declined_for(mut self, hours: u32) -> Self {
        self.declined_hours = hours;
        self
    }

    /// The sources under Main's access policy for `project` that Jev finds answer `question`.
    async fn search(&self, project: Option<&str>, question: &str) -> Result<Found> {
        let mut terms = query_terms(question);
        terms.sort();
        terms.dedup();
        let shared = |text: &str| {
            let text = text.to_lowercase();
            terms
                .iter()
                .filter(|term| text.contains(term.as_str()))
                .count()
        };
        let shares_term = |text: &str| shared(text) > 0;
        let mut candidates = Vec::new();
        let mut scopes = vec!["global"];
        scopes.extend(project);
        // Most shared words first, then newest first.
        let mut memory: Vec<_> = records::active_memory(&self.pool, &scopes)
            .await?
            .into_iter()
            .enumerate()
            .map(|(created, record)| (shared(&record.text), created, record))
            .filter(|(shared, _, _)| *shared > 0)
            .collect();
        memory.sort_by_key(|b| std::cmp::Reverse((b.0, b.1)));
        for (_, _, record) in memory.into_iter().take(CANDIDATES) {
            let evidence = self.observations.by_ids(&record.evidence).await?;
            candidates.push(Source {
                kind: "memory".to_owned(),
                id: record.id,
                text: record.text,
                provenance: least_trusted(evidence.iter().map(|item| item.provenance))
                    .unwrap_or(Provenance::Agent),
            });
        }
        let mut scoped = vec![None];
        scoped.extend(project.map(Some));
        for scope in scoped {
            for observation in self
                .observations
                .search_unconsolidated(scope, question, CANDIDATES)
                .await?
            {
                candidates.push(Source {
                    kind: "observation".to_owned(),
                    id: observation.id,
                    text: observation.content,
                    provenance: observation.provenance,
                });
            }
            for asked in self
                .questions
                .answers(scope, CANDIDATES as i64 * 4)
                .await?
                .into_iter()
                .filter_map(|asked| {
                    let text = format!("{} {}", asked.question, asked.answer?);
                    shares_term(&text).then_some((asked.id, text, asked.provenance))
                })
                .take(CANDIDATES)
            {
                candidates.push(Source {
                    kind: "question".to_owned(),
                    id: asked.0,
                    text: asked.1,
                    provenance: asked.2.unwrap_or(Provenance::Agent),
                });
            }
        }
        if candidates.is_empty() {
            return Ok(Found::Sources(Vec::new()));
        }
        let Some(jev) = &self.jev else {
            return Ok(Found::Unavailable);
        };
        let texts: Vec<String> = candidates
            .iter()
            .map(|source| source.text.clone())
            .collect();
        let scores = match jev.rank(question, &texts).await {
            Ok(scores) => scores,
            Err(error) => {
                tracing::warn!(%error, "ask_main could not judge Memory");
                return Ok(Found::Unavailable);
            }
        };
        Ok(Found::Sources(
            candidates
                .into_iter()
                .zip(scores)
                .filter(|(_, score)| *score >= ANSWER_THRESHOLD)
                .map(|(source, _)| source)
                .collect(),
        ))
    }

    /// Whether the user stopped run `run_id` or its root run, rather than the question.
    async fn stopped(&self, run_id: &str, root_run: Option<&str>) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM runtime_runs WHERE id IN (?1, ?2) AND abort_requested=1",
        )
        .bind(run_id)
        .bind(root_run)
        .fetch_one(&*self.pool)
        .await?
            > 0)
    }

    /// Whether `context` runs a Workflow node's session, which never asks the user.
    async fn in_workflow_session(
        &self,
        context: &crate::tools::bash::ToolExecutionContext,
    ) -> Result<bool> {
        let Some(conversation) = &context.conversation_id else {
            return Ok(false);
        };
        Ok(
            sqlx::query_scalar::<_, String>("SELECT source FROM conversations WHERE id=?1")
                .bind(conversation)
                .fetch_optional(&*self.pool)
                .await?
                .is_some_and(|source| source == "workflow_session"),
        )
    }

    /// Asks the user `question` for `asker`; logs it so it never escalates twice.
    async fn escalate(&self, asker: &Asker, question: &str) -> Result<Value> {
        let context = current_tool_execution_context()
            .ok_or_else(|| AppError::Agent("ask_main requires a run context".to_owned()))?;
        if self.in_workflow_session(&context).await? {
            return Ok(no_answer(
                question,
                "Memory has no answer, and a Workflow session does not ask the user.",
            ));
        }
        let (session_id, conversation_id) = match context.root_chat {
            Some(root) => (root.session_id, Some(root.conversation_id)),
            None => (context.session_id, context.conversation_id),
        };
        let root_run = context.root_run_id.clone();
        let (Some(session_id), Some(conversation_id), Some(run_id)) =
            (session_id, conversation_id, context.run_id)
        else {
            return Err(AppError::Agent(
                "ask_main can ask the user only from a chat run".to_owned(),
            ));
        };
        let request_id = Uuid::new_v4().to_string();
        let Some(id) = self
            .questions
            .escalate(asker, question, &request_id)
            .await?
        else {
            return Ok(waiting(question, "escalated"));
        };
        let request = InputRequest {
            request_id: request_id.clone(),
            session_id,
            conversation_id,
            run_id: Some(run_id.clone()),
            payload: InputRequestPayload {
                spec: question_spec(&asker.agent_id, question),
            },
            created_at: Utc::now().to_rfc3339(),
        };
        let mut pending = Pending {
            questions: self.questions.clone(),
            broker: self.broker.clone(),
            id: id.clone(),
            request_id: request_id.clone(),
            waiting: true,
        };
        let result = match self.broker.request_user_input(request).await {
            Ok(result) => result,
            Err(error) => {
                self.questions.withdraw(&id).await?;
                pending.waiting = false;
                return Err(error);
            }
        };
        let answer = result
            .values
            .as_ref()
            .map(|values| match &values["answer"] {
                Value::String(text) => text.trim().to_owned(),
                Value::Null => String::new(),
                other => other.to_string(),
            })
            .filter(|answer| !answer.is_empty());
        let outcome = match (result.status, answer) {
            (InputRequestStatus::Submitted, Some(answer)) => {
                self.questions.resolve(&id, &answer, &request_id).await?;
                Ok(
                    json!({"question": question, "answer": answer, "askedUser": true,
                    "provenance": Provenance::User, "sources": [{"kind": "user",
                    "id": request_id, "text": answer, "provenance": Provenance::User}]}),
                )
            }
            _ if self.stopped(&run_id, root_run.as_deref()).await? => {
                self.questions.withdraw(&id).await?;
                Ok(
                    json!({"question": question, "answer": null, "askedUser": true,
                    "sources": [], "note": "The run was stopped before the user answered."}),
                )
            }
            _ => {
                self.questions.dismiss(&id).await?;
                Ok(
                    json!({"question": question, "answer": null, "askedUser": true,
                    "sources": [], "note": "The user declined to answer."}),
                )
            }
        };
        pending.waiting = false;
        outcome
    }
}

/// An escalated question not yet answered, dismissed or withdrawn. Dropped before then, as when
/// the kill switch drops the asking delegation, it withdraws the question and its card, so the question
/// can be asked again and later questions reach dreams.
struct Pending {
    questions: MainQuestions,
    broker: SharedSystemBroker,
    id: String,
    request_id: String,
    waiting: bool,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.waiting {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (questions, broker) = (self.questions.clone(), self.broker.clone());
        let id = std::mem::take(&mut self.id);
        let request_id = std::mem::take(&mut self.request_id);
        runtime.spawn(async move {
            if let Err(error) = questions.withdraw(&id).await {
                tracing::warn!(%error, "a dropped question to Main not withdrawn");
            }
            if let Err(error) = broker.withdraw_user_input(&request_id).await {
                tracing::warn!(%error, "a dropped question's card not withdrawn");
            }
        });
    }
}

/// No answer, for the reason `note`; nothing is logged.
fn no_answer(question: &str, note: &str) -> Value {
    json!({"question": question, "answer": null, "askedUser": false, "sources": [],
        "note": note})
}

/// No answer while the question's escalation with `status` stands.
fn waiting(question: &str, status: &str) -> Value {
    let note = if status == "unanswered" {
        "The user recently declined to answer this question; Main does not ask it again yet."
    } else {
        "This question waits for the user's answer; Main does not ask twice."
    };
    json!({"question": question, "answer": null, "askedUser": false, "sources": [],
        "note": note})
}

/// `{agent} asks: {question}`, the question cut to fit the card title with an ellipsis.
fn question_title(agent: &str, question: &str) -> String {
    let title = format!("{agent} asks: {question}");
    if title.chars().count() <= TITLE_CHARS {
        return title;
    }
    let mut cut: String = title.chars().take(TITLE_CHARS - 1).collect();
    cut.push('\u{2026}');
    cut
}

fn question_spec(agent: &str, question: &str) -> InputRequestSpec {
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title: question_title(agent, question),
        description: Some(question.to_owned()),
        submit_label: None,
        cancel_label: None,
        fields: vec![InputFieldSpec {
            name: "answer".to_owned(),
            label: "Answer".to_owned(),
            description: Some(format!(
                "Memory has no answer. Your answer goes back to {agent}."
            )),
            field_type: InputFieldType::Textarea,
            required: true,
            placeholder: None,
            default_value: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            options: Vec::new(),
            section: None,
            visible_when: None,
        }],
        sections: Vec::new(),
    }
}

fn answered(question: &str, sources: &[Source]) -> Value {
    let answer = sources
        .iter()
        .map(|source| source.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    json!({"question": question, "answer": answer, "askedUser": false,
        "provenance": least_trusted(sources.iter().map(|source| source.provenance)),
        "sources": sources})
}

#[async_trait]
impl Tool for AskMainTool {
    fn name(&self) -> &str {
        "ask_main"
    }

    fn description(&self) -> &str {
        "Ask Main a question about the user, such as a preference or constraint your brief does \
         not settle. Main answers from Memory with its sources; only when Memory has no answer \
         does it ask the user, once, and this call waits for the reply."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "question": {"type": "string", "description": "One self-contained question."}
            },
            "required": ["question"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let question: String = args
            .get("question")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|question| !question.is_empty())
            .ok_or_else(|| AppError::Validation("question is required".to_owned()))?
            .chars()
            .take(QUESTION_CHARS)
            .collect();
        let context = current_tool_execution_context()
            .ok_or_else(|| AppError::Agent("ask_main requires a run context".to_owned()))?;
        if context.actor_id == "main" && context.delegation_depth == 0 {
            return Err(AppError::Validation(
                "Main answers from Memory itself; use memory_search".to_owned(),
            ));
        }
        let project =
            project_scope::current().and_then(|scope| scope.project_id().map(str::to_owned));
        let asker = Asker {
            project_id: project.clone(),
            agent_id: context.actor_id.clone(),
            conversation_id: context.conversation_id.clone(),
            run_id: context.run_id.clone(),
        };
        let key = key_of(&question);
        let result = if let Some(earlier) = self
            .questions
            .earlier_answer(project.as_deref(), &key)
            .await?
        {
            let sources = vec![Source {
                kind: "question".to_owned(),
                id: earlier.id,
                text: earlier.answer.unwrap_or_default(),
                provenance: earlier.provenance.unwrap_or(Provenance::Agent),
            }];
            self.questions
                .answered(&asker, &question, &sources[0].text, &sources)
                .await?;
            answered(&question, &sources)
        } else if let Some(open) = self
            .questions
            .open_escalation(
                project.as_deref(),
                &key,
                Utc::now() - chrono::Duration::hours(i64::from(self.declined_hours)),
            )
            .await?
        {
            waiting(&question, &open.status)
        } else {
            match self.search(project.as_deref(), &question).await? {
                Found::Unavailable => no_answer(&question, UNAVAILABLE),
                Found::Sources(sources) if sources.is_empty() => {
                    self.escalate(&asker, &question).await?
                }
                Found::Sources(sources) => {
                    let result = answered(&question, &sources);
                    let answer = result["answer"].as_str().unwrap_or_default();
                    self.questions
                        .answered(&asker, &question, answer, &sources)
                        .await?;
                    result
                }
            }
        };
        serde_json::to_string_pretty(&result).map_err(|error| AppError::Agent(error.to_string()))
    }
}

#[cfg(test)]
#[path = "ask_main_tests.rs"]
mod tests;
