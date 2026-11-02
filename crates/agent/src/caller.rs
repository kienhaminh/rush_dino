//! Who runs a `rushdino` CLI command from an agent's `bash`: the server issues the shell a caller
//! token bound to this Caller (ADR 0061), and runs the command as that agent (ADR 0045). It
//! attributes work and narrows it (to the agent's Project, no Workflow control when delegated, no
//! operator decisions).
use rushdino_common::{error::RefusalKind, AppError, Result};
use serde::{Deserialize, Serialize};

use crate::{
    project_scope::{self, ProjectScope},
    tools::bash::{RootChat, ToolExecutionContext},
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default)]
    pub depth: u8,
    /// The trace and span of the turn that ran the command, so work it starts nests there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<String>,
    /// The agent's own workspace, where its shell starts and may write; none means the runtime
    /// home. A background process it starts is fenced the same way (ADR 0060).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The shell writes only in the workspace, without the Project's linked folders (ADR 0056).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace_only: bool,
    /// Which turn the command ran in; only `Turn::Main` can make the caller Main.
    #[serde(default, skip_serializing_if = "Turn::is_agent")]
    pub turn: Turn,
    /// Policy inherited by work started from this run.
    #[serde(default, skip_serializing_if = "PermissionPolicy::is_standard")]
    pub permission_policy: PermissionPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_task: Option<String>,
}

/// Per-run policy inherited by work started within a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPolicy {
    #[default]
    Standard,
    AutoReview,
    FullAccess,
}

impl PermissionPolicy {
    /// Reject non-standard policies at entry points that cannot propagate them.
    pub fn ensure_supported(self) -> Result<()> {
        match self {
            Self::Standard => Ok(()),
            Self::AutoReview | Self::FullAccess => Err(AppError::Validation(
                "permission policy is not supported".into(),
            )),
        }
    }

    fn is_standard(&self) -> bool {
        *self == Self::Standard
    }
}

/// The kind of turn a Caller runs in, set by the code that starts the turn, never by a request
/// (ADR 0064, 0013).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    /// Any agent's turn: a teammate, a delegate, a Workflow session, `agent.run`, an inbox turn,
    /// a scheduled (cron) turn, the Project request of a background session, a Trial.
    #[default]
    Agent,
    /// Main's turn in one of the operator's chats: the desktop chat, a general session, a linked
    /// Telegram chat, or the Project Main session serving one of them or a Studio session.
    Main,
    /// A general background session running a UI action (ADR 0013): it reads untrusted content
    /// with a fixed read-only tool scope, so its calls only read.
    Background,
}

impl Turn {
    fn is_agent(&self) -> bool {
        *self == Self::Agent
    }
}

impl Caller {
    /// The caller of the tool running now, if it runs inside an agent's turn.
    pub fn current() -> Option<Self> {
        let context = crate::tools::bash::current_tool_execution_context()?;
        if context.actor_id.is_empty() {
            return None;
        }
        let project =
            project_scope::current().and_then(|scope| scope.project_id().map(str::to_owned));
        let (root_session, root_conversation) = context
            .root_chat
            .map(|root| (root.session_id, Some(root.conversation_id)))
            .unwrap_or_default();
        let turn = crate::tracing::scope::current();
        let workspace = context
            .workspace_override
            .as_ref()
            .map(|path| path.display().to_string());
        Some(Self {
            actor: context.actor_id,
            session: context.session_id,
            conversation: context.conversation_id,
            run: context.run_id,
            root_run: context.root_run_id,
            root_session,
            root_conversation,
            project,
            depth: context.delegation_depth,
            trace: turn.as_ref().map(|turn| turn.trace_id.clone()),
            span: turn.map(|turn| turn.span_id.clone()),
            workspace,
            workspace_only: crate::tools::bash::writes_workspace_only(),
            turn: context.turn,
            permission_policy: context.permission_policy,
            permission_task: context.permission_task,
        })
    }

    /// The trace and span the caller's command ran under, when it names both.
    pub fn trace_parent(&self) -> Option<(&str, &str)> {
        Some((self.trace.as_deref()?, self.span.as_deref()?))
    }

    pub fn scope(&self) -> ProjectScope {
        project_scope::of_conversation(self.project.clone())
    }

    /// An agent working for another agent's run.
    pub fn delegated(&self) -> bool {
        self.depth > 0
    }

    /// Main itself: actor `main` at delegation depth 0 in a turn started as Main's in one of the
    /// operator's chats (`Turn::Main`). Only Main reaches the routes marked `Main` and starts turns
    /// (ADR 0064); a teammate, a delegate, a Workflow session or `agent.run`, an inbox turn, a
    /// scheduled turn, a background session, and a Background process another agent started never
    /// are Main. Main working in a Project is still Main, bound to that Project.
    pub fn is_main(&self) -> bool {
        self.actor == MAIN && self.depth == 0 && self.turn == Turn::Main
    }

    /// A general background session's call (ADR 0013): it may only read.
    pub fn reads_only(&self) -> bool {
        self.turn == Turn::Background
    }

    /// Main handing work on from its own shell relays it: the run the relayed work inherits.
    pub fn main_relay(&self) -> Option<Option<String>> {
        (self.actor == MAIN).then(|| self.root_run.clone().or_else(|| self.run.clone()))
    }

    pub fn context(&self) -> ToolExecutionContext {
        ToolExecutionContext {
            actor_id: self.actor.clone(),
            session_id: self.session.clone(),
            conversation_id: self.conversation.clone(),
            run_id: self.run.clone(),
            delegation_depth: self.depth,
            workspace_override: None,
            root_run_id: self.root_run.clone(),
            root_chat: self
                .root_conversation
                .clone()
                .map(|conversation_id| RootChat {
                    session_id: self.root_session.clone(),
                    conversation_id,
                }),
            parent_context: None,
            ws_event_tx: None,
            turn: self.turn,
            permission_policy: self.permission_policy,
            permission_task: self.permission_task.clone(),
        }
    }
}

/// Who a change is recorded as made by: the calling agent, or the operator.
pub fn author(caller: Option<&Caller>) -> String {
    caller.map_or_else(
        || OPERATOR.to_owned(),
        |caller| format!("agent:{}", caller.actor),
    )
}

/// The author name of an operator action.
pub const OPERATOR: &str = "operator";

/// Main's actor id.
pub const MAIN: &str = "main";

/// Whether `caller` sees a record of `project` (`None` for a general one): an agent working in a
/// Project sees only that Project's records and general ones; everyone else sees all.
pub fn sees(caller: Option<&Caller>, project: Option<&str>) -> bool {
    match (project, caller.and_then(|caller| caller.project.as_deref())) {
        (Some(project), Some(own)) => project == own,
        _ => true,
    }
}

/// The Project a request works in: an agent working in a Project is bound to it and cannot name
/// another; anyone else works in the Project it names.
pub fn bind_project(caller: Option<&Caller>, requested: Option<&str>) -> Result<Option<String>> {
    let own = caller.and_then(|caller| caller.project.as_deref());
    match (own, requested) {
        (Some(own), Some(requested)) if own != requested => Err(AppError::Validation(format!(
            "this agent works in Project {own}; it cannot act on Project {requested}"
        ))),
        (Some(own), _) => Ok(Some(own.to_owned())),
        (None, requested) => Ok(requested.map(str::to_owned)),
    }
}

/// Refuses `what` (creating a Project) to an agent bound to a Project, since it acts outside it.
pub fn outside_project(caller: Option<&Caller>, what: &str) -> Result<()> {
    match caller.and_then(|caller| caller.project.as_deref()) {
        Some(own) => Err(AppError::Validation(format!(
            "this agent works in Project {own}; {what} is outside it"
        ))),
        None => Ok(()),
    }
}

/// A record of `project` that `caller` does not see answers as not found.
pub fn ensure_sees(caller: Option<&Caller>, project: Option<&str>, what: &str) -> Result<()> {
    if sees(caller, project) {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("{what} not found")))
    }
}

/// The sessions a caller reads, with their transcripts and runs (ADR 0064): the operator and Main
/// outside a Project every session; Main in a Project that Project's and general ones; any other
/// agent only its own Project's, so none outside a Project, and never the operator's general
/// sessions. History recall is ADR 0047's and 0049's, not this.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionReach {
    /// Every session.
    pub all: bool,
    /// This Project's sessions.
    pub project: Option<String>,
    /// General sessions (of no Project).
    pub general: bool,
}

impl SessionReach {
    pub fn of(caller: Option<&Caller>) -> Self {
        let Some(caller) = caller else {
            return Self {
                all: true,
                ..Self::default()
            };
        };
        let main = caller.is_main();
        Self {
            all: main && caller.project.is_none(),
            project: caller.project.clone(),
            general: main,
        }
    }

    /// Whether a session of `project` (`None`: a general one) is in reach.
    pub fn admits(&self, project: Option<&str>) -> bool {
        self.all
            || match project {
                Some(project) => self.project.as_deref() == Some(project),
                None => self.general,
            }
    }
}

/// Whether `caller` reads a session of `project`, as `SessionReach` decides.
pub fn sees_session(caller: Option<&Caller>, project: Option<&str>) -> bool {
    SessionReach::of(caller).admits(project)
}

/// A session `caller` does not read (`sees_session`) answers as not found.
pub fn ensure_sees_session(
    caller: Option<&Caller>,
    project: Option<&str>,
    what: &str,
) -> Result<()> {
    if sees_session(caller, project) {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("{what} not found")))
    }
}

/// Refuses creating or controlling `what` (Tasks, Workflows) to a delegated agent (ADR 0006).
pub fn may_control(caller: Option<&Caller>, what: &str) -> Result<()> {
    if caller.is_some_and(Caller::delegated) {
        return Err(AppError::Validation(format!(
            "delegated agents cannot create or control {what}"
        )));
    }
    Ok(())
}

/// Whether `caller` may start a turn that works in `project` (`None`: one of the operator's
/// general conversations): the operator anywhere; Main, bound to its Project when it works in
/// one; no other agent, whose words would arrive as a new turn in someone else's chat (ADR 0064).
pub fn may_start_turn(caller: Option<&Caller>, project: Option<&str>) -> Result<()> {
    let Some(caller) = caller else {
        return Ok(());
    };
    if !caller.is_main() {
        return Err(AppError::Refused {
            kind: RefusalKind::Forbidden,
            code: TURN_FORBIDDEN,
            message: "only Main starts a turn: agents cannot start one in the operator's \
                      conversations or hand work to a Project; message Main with \
                      `rushdino agent message main --message <text>`"
                .into(),
        });
    }
    match (caller.project.as_deref(), project) {
        (Some(own), requested) if requested != Some(own) => Err(AppError::Refused {
            kind: RefusalKind::Forbidden,
            code: TURN_FORBIDDEN,
            message: format!(
                "Main works in Project {own} here; it cannot start a turn outside that Project"
            ),
        }),
        _ => Ok(()),
    }
}

/// The refusal code of a turn `may_start_turn` refuses.
pub const TURN_FORBIDDEN: &str = "turn_forbidden";

/// The refusal code of a write a background session (`Caller::reads_only`) attempts.
pub const READ_ONLY: &str = "read_only";

const AGENT_TURN_MARK: &str = "[Started by agent ";
const AGENT_TURN_END: &str = ", not the user]\n\n";

/// The input of a turn `caller` starts: an agent's words are marked as its own, so neither the
/// transcript nor the model takes them for the user's; the operator's stay as typed.
pub fn turn_input(caller: Option<&Caller>, message: &str) -> String {
    match caller {
        Some(caller) => format!("{AGENT_TURN_MARK}{}{AGENT_TURN_END}{message}", caller.actor),
        None => message.to_owned(),
    }
}

/// The agent that started a turn with `input` (see `turn_input`) and its words.
pub fn agent_turn(input: &str) -> Option<(&str, &str)> {
    input
        .strip_prefix(AGENT_TURN_MARK)?
        .split_once(AGENT_TURN_END)
}

/// Refuses an operator decision (approving Specs and Workflows) to any agent (ADR 0045).
pub fn operator_only(caller: Option<&Caller>, what: &str) -> Result<()> {
    if caller.is_some() {
        return Err(AppError::Validation(format!(
            "{what} is the operator's decision in the app; ask the user"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_caller_round_trips_from_the_turn_to_a_tool_context() {
        let context = ToolExecutionContext {
            actor_id: "bronto".into(),
            session_id: Some("s1".into()),
            conversation_id: Some("inbox-bronto@desktop".into()),
            run_id: Some("r1".into()),
            delegation_depth: 1,
            workspace_override: None,
            root_run_id: Some("root".into()),
            root_chat: Some(RootChat {
                session_id: Some("s0".into()),
                conversation_id: "desktop".into(),
            }),
            parent_context: None,
            ws_event_tx: None,
            turn: Turn::Agent,
            permission_policy: PermissionPolicy::FullAccess,
            permission_task: Some("operator task".into()),
        };
        let caller = crate::tools::bash::with_tool_execution_context(
            context,
            project_scope::within(Some(ProjectScope::Project("p1".into())), async {
                Caller::current()
            }),
        )
        .await
        .unwrap();
        assert_eq!(caller.project.as_deref(), Some("p1"));
        let back = caller.context();
        assert_eq!(back.permission_policy, PermissionPolicy::FullAccess);
        assert_eq!(back.permission_task.as_deref(), Some("operator task"));
        let serialized = serde_json::to_string(&caller).unwrap();
        let restored: Caller = serde_json::from_str(&serialized).unwrap();
        assert_eq!(restored.permission_policy, PermissionPolicy::FullAccess);
        assert_eq!(restored.permission_task.as_deref(), Some("operator task"));
        let legacy: Caller = serde_json::from_str(r#"{"actor":"bronto"}"#).unwrap();
        assert_eq!(legacy.permission_policy, PermissionPolicy::Standard);
        assert_eq!(legacy.permission_task, None);
        assert!(serde_json::from_str::<Caller>(
            r#"{"actor":"bronto","permissionPolicy":"unknown"}"#
        )
        .is_err());
        assert_eq!(back.actor_id, "bronto");
        assert_eq!(back.root_chat.unwrap().conversation_id, "desktop");
    }

    fn agent(project: Option<&str>, depth: u8) -> Caller {
        Caller {
            actor: "bronto".into(),
            project: project.map(str::to_owned),
            depth,
            ..Default::default()
        }
    }

    #[test]
    fn an_agent_in_a_project_sees_and_acts_only_there() {
        let inside = agent(Some("p1"), 0);
        let outside = agent(None, 0);
        assert!(sees(Some(&inside), Some("p1")));
        assert!(sees(Some(&inside), None));
        assert!(!sees(Some(&inside), Some("p2")));
        assert!(sees(Some(&outside), Some("p2")));
        assert!(sees(None, Some("p2")));

        assert_eq!(
            bind_project(Some(&inside), None).unwrap().as_deref(),
            Some("p1")
        );
        assert_eq!(
            bind_project(Some(&inside), Some("p1")).unwrap().as_deref(),
            Some("p1")
        );
        assert!(bind_project(Some(&inside), Some("p2")).is_err());
        assert_eq!(
            bind_project(Some(&outside), Some("p2")).unwrap().as_deref(),
            Some("p2")
        );
        assert_eq!(bind_project(None, None).unwrap(), None);
    }

    #[test]
    fn delegated_agents_cannot_control_work_and_no_agent_decides() {
        assert!(may_control(None, "Tasks").is_ok());
        assert!(may_control(Some(&agent(None, 0)), "Tasks").is_ok());
        assert!(may_control(Some(&agent(None, 1)), "Tasks").is_err());
        assert!(operator_only(None, "approving a Spec").is_ok());
        assert!(operator_only(Some(&agent(None, 0)), "approving a Spec").is_err());
        assert_eq!(author(None), OPERATOR);
        assert_eq!(author(Some(&agent(None, 0))), "agent:bronto");
    }

    /// Actor `main` in a turn of `turn`.
    fn main_as(turn: Turn, depth: u8, conversation: &str, project: Option<&str>) -> Caller {
        Caller {
            actor: MAIN.into(),
            depth,
            conversation: Some(conversation.into()),
            project: project.map(str::to_owned),
            turn,
            ..Default::default()
        }
    }

    fn main(depth: u8, conversation: &str, project: Option<&str>) -> Caller {
        main_as(Turn::Main, depth, conversation, project)
    }

    /// Actor `main` at depth 0 in every turn that is not Main's in an operator chat.
    fn main_but_not_main() -> [(&'static str, Caller); 5] {
        [
            ("delegate of Main", main(1, "desktop", None)),
            ("Workflow session", main_as(Turn::Agent, 1, "ws-a1", None)),
            (
                "Main inbox turn",
                main_as(Turn::Agent, 0, "inbox-main@desktop", None),
            ),
            ("scheduled turn", main_as(Turn::Agent, 0, "cron-1", None)),
            (
                "background session",
                main_as(Turn::Background, 0, "bg", None),
            ),
        ]
    }

    #[test]
    fn only_main_s_own_turn_in_an_operator_chat_is_main() {
        assert!(!agent(None, 0).is_main(), "a teammate");
        for (who, caller) in main_but_not_main() {
            assert!(!caller.is_main(), "{who}");
        }
        assert!(
            !main_as(Turn::Background, 0, "bg", Some("p1")).is_main(),
            "a background session bound to a Project"
        );
        let mut forged = agent(None, 0);
        forged.turn = Turn::Main;
        assert!(!forged.is_main(), "a teammate marked Main");
        assert!(!Caller::default().is_main());
        assert!(main(0, "desktop", None).is_main());
        assert!(
            main(0, "p1-chat", Some("p1")).is_main(),
            "Main in a Project"
        );
        assert!(main_as(Turn::Background, 0, "bg", None).reads_only());
        assert!(!main(0, "desktop", None).reads_only());
        assert!(!agent(None, 0).reads_only());
    }

    #[test]
    fn a_role_survives_the_trip_through_a_tool_context() {
        for turn in [Turn::Agent, Turn::Main, Turn::Background] {
            let caller = main_as(turn, 0, "c", None);
            assert_eq!(caller.context().turn, turn);
        }
        let json = serde_json::to_value(main_as(Turn::Agent, 0, "c", None)).unwrap();
        assert!(
            json.get("turn").is_none(),
            "the default turn is not written"
        );
        let json = serde_json::to_value(main_as(Turn::Background, 0, "c", None)).unwrap();
        assert_eq!(json["turn"], "background");
    }

    #[test]
    fn only_the_operator_and_main_read_general_sessions_and_agents_only_their_project_s() {
        // Negative first: no agent but Main reads a general session or another Project's.
        let mut not_main: Vec<(&str, Caller)> = main_but_not_main().into();
        not_main.push(("teammate", agent(None, 0)));
        not_main.push(("delegate", agent(None, 1)));
        for (who, caller) in &not_main {
            assert!(!sees_session(Some(caller), None), "{who}: general");
            assert!(!sees_session(Some(caller), Some("p1")), "{who}: a Project");
            assert!(matches!(
                ensure_sees_session(Some(caller), None, "session"),
                Err(AppError::NotFound(_))
            ));
        }
        for (who, caller) in [
            ("Project agent", agent(Some("p1"), 0)),
            ("Project delegate", agent(Some("p1"), 1)),
            (
                "Project request of a background session",
                main_as(Turn::Agent, 0, "project-main-p1", Some("p1")),
            ),
        ] {
            assert!(sees_session(Some(&caller), Some("p1")), "{who}");
            assert!(!sees_session(Some(&caller), Some("p2")), "{who}");
            assert!(!sees_session(Some(&caller), None), "{who}: general");
        }
        let in_p1 = main(0, "project-main-p1", Some("p1"));
        assert!(sees_session(Some(&in_p1), Some("p1")));
        assert!(sees_session(Some(&in_p1), None), "Main in a Project");
        assert!(!sees_session(Some(&in_p1), Some("p2")));
        for project in [None, Some("p1"), Some("p2")] {
            assert!(sees_session(Some(&main(0, "desktop", None)), project));
            assert!(sees_session(None, project), "the operator");
        }
    }

    #[test]
    fn a_project_bound_caller_creates_no_project_and_sees_only_its_own() {
        let inside = agent(Some("p1"), 0);
        assert!(outside_project(Some(&inside), "creating a Project").is_err());
        assert!(outside_project(Some(&agent(None, 0)), "creating a Project").is_ok());
        assert!(outside_project(None, "creating a Project").is_ok());
        assert!(matches!(
            ensure_sees(Some(&inside), Some("p2"), "run"),
            Err(AppError::NotFound(_))
        ));
        assert!(ensure_sees(Some(&inside), Some("p1"), "run").is_ok());
        assert!(ensure_sees(Some(&inside), None, "run").is_ok());
        assert!(ensure_sees(None, Some("p2"), "run").is_ok());
    }

    #[test]
    fn only_main_starts_turns_and_a_project_bound_main_only_in_its_project() {
        let refused = |caller: &Caller, project: Option<&str>| {
            matches!(
                may_start_turn(Some(caller), project),
                Err(AppError::Refused {
                    kind: RefusalKind::Forbidden,
                    code: TURN_FORBIDDEN,
                    ..
                })
            )
        };
        // Negative first: every agent that is not Main, wherever it aims.
        let mut not_main: Vec<(&str, Caller)> = main_but_not_main().into();
        not_main.push(("teammate", agent(None, 0)));
        not_main.push(("Project agent", agent(Some("p1"), 0)));
        for (who, caller) in not_main {
            for project in [None, Some("p1"), Some("p2")] {
                assert!(refused(&caller, project), "{who} in {project:?}");
            }
        }
        let in_p1 = main(0, "p1-chat", Some("p1"));
        assert!(refused(&in_p1, None), "Project Main in a general chat");
        assert!(
            refused(&in_p1, Some("p2")),
            "Project Main in another Project"
        );

        assert!(may_start_turn(Some(&in_p1), Some("p1")).is_ok());
        let main = main(0, "desktop", None);
        for project in [None, Some("p1")] {
            assert!(may_start_turn(Some(&main), project).is_ok());
            assert!(may_start_turn(None, project).is_ok(), "the operator");
        }
    }

    #[test]
    fn an_agent_started_turn_is_marked_as_the_agent_s_and_the_operator_s_is_not() {
        let main = Caller {
            actor: MAIN.into(),
            ..Default::default()
        };
        let input = turn_input(Some(&main), "Summarize the notes");
        assert_ne!(input, "Summarize the notes");
        assert_eq!(agent_turn(&input), Some((MAIN, "Summarize the notes")));
        assert_eq!(
            turn_input(None, "Summarize the notes"),
            "Summarize the notes"
        );
        assert_eq!(agent_turn("Summarize the notes"), None);
        assert_eq!(agent_turn("[Started by agent main"), None);
    }

    #[test]
    fn only_main_relays_and_its_root_run_wins() {
        let mut main = Caller {
            actor: "main".into(),
            run: Some("r".into()),
            ..Default::default()
        };
        assert_eq!(main.main_relay(), Some(Some("r".into())));
        main.root_run = Some("root".into());
        assert_eq!(main.main_relay(), Some(Some("root".into())));
        assert_eq!(agent(None, 0).main_relay(), None);
    }
}
