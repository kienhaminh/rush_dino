//! A bot's turn working with rooms: who a room it opens answers, and which rooms it may read.
//! Main answers the operator; another bot answers whoever sent the inbox message it is working
//! on. A room step cannot open another room, and neither can a turn from an outside channel.

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{OpenRoom, Plan, PlanTask, Provenance, Room, RoomView, Rooms};
use crate::{
    agent_message_store::SendMessageOptions, team_ops::OPERATOR_ID, tool_contract::ToolContext,
};

/// A room a bot asks to open. Without discussion it brings its plan (`decision`, `tasks`).
pub struct RoomDraft {
    pub title: Option<String>,
    pub brief: Option<String>,
    pub done_criteria: Option<String>,
    pub members: Option<Vec<String>>,
    /// Defaults to true.
    pub discuss: Option<bool>,
    pub decision: Option<String>,
    pub tasks: Option<Vec<PlanTask>>,
}

impl Rooms {
    /// Opens a room `lead` leads, answering whoever this turn works for.
    pub async fn open_from_turn(
        &self,
        ctx: &ToolContext,
        lead: String,
        draft: RoomDraft,
    ) -> Result<RoomView> {
        let lead = rushdino_common::bot_identity::resolve(self.pool(), &lead).await?;
        let (requester, requester_message_id) = self.requester_for_turn(ctx, &lead).await?;
        let context = SendMessageOptions::default().with_execution_context(ctx);
        let discuss = draft.discuss.unwrap_or(true);
        let plan = (draft.decision.is_some() || draft.tasks.is_some()).then(|| Plan {
            decision: draft.decision.unwrap_or_default(),
            tasks: draft.tasks.unwrap_or_default(),
        });
        if discuss && plan.is_some() {
            return Err(AppError::Validation(
                "with discussion the plan comes later, from `decide`; pass discuss false to \
                 give the plan now"
                    .to_owned(),
            ));
        }
        self.open(OpenRoom {
            lead,
            requester,
            requester_message_id,
            title: draft.title.unwrap_or_default(),
            brief: draft.brief.unwrap_or_default(),
            done_criteria: draft.done_criteria.unwrap_or_default(),
            members: draft.members.unwrap_or_default(),
            discuss,
            plan,
            provenance: Provenance {
                mission_id: context.mission_id,
                root_chat_conversation_id: context.root_chat_conversation_id,
                root_run_id: context.root_run_id,
            },
        })
        .await
    }

    /// One room, for Main or a bot in it.
    pub async fn view_for(&self, room_id: &str, bot: &str) -> Result<RoomView> {
        let bot = rushdino_common::bot_identity::resolve(self.pool(), bot).await?;
        let view = self
            .view(room_id)
            .await?
            .ok_or_else(|| AppError::NotFound("no such team room".to_owned()))?;
        let member = bot == rushdino_common::bot_identity::main_id(self.pool()).await?
            || view.members.iter().any(|m| m.bot_id == bot);
        if !member {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "not_room_member",
                message: format!("{bot} is not in room {}", view.room.id),
            });
        }
        Ok(view)
    }

    /// Main sees the latest `main_limit` rooms; another bot its open rooms.
    pub async fn rooms_for(&self, bot: &str, main_limit: i64) -> Result<Vec<Room>> {
        let bot = rushdino_common::bot_identity::resolve(self.pool(), bot).await?;
        if bot == rushdino_common::bot_identity::main_id(self.pool()).await? {
            self.list_recent(main_limit).await
        } else {
            self.open_rooms_for(&bot).await
        }
    }

    /// Who the room answers, and the message the lead was answering: the operator for Main,
    /// otherwise the sender of the inbox message the bot is working on.
    async fn requester_for_turn(
        &self,
        ctx: &ToolContext,
        actor: &str,
    ) -> Result<(String, Option<String>)> {
        let conversation = ctx.conversation_id.as_deref().unwrap_or_default();
        if actor == rushdino_common::bot_identity::main_id(self.pool()).await? {
            if let Some(room) = self.main_room_turn_in(conversation).await? {
                return Err(room_step(format!(
                    "this turn is a step of room {room}; work in that room instead of opening another"
                )));
            }
            return Ok((OPERATOR_ID.to_owned(), None));
        }
        let Some((message_id, from)) = self.current_inbox_message(actor, conversation).await?
        else {
            return Ok((OPERATOR_ID.to_owned(), None));
        };
        if super::is_room_sender(&from) {
            return Err(room_step(
                "a room step cannot open another room; post to your room instead".to_owned(),
            ));
        }
        if crate::channel_turn::channel_of_sender(&from).is_some() {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "room_from_channel",
                message: "rooms cannot be opened from an outside channel turn yet".to_owned(),
            });
        }
        let operator_like = from == OPERATOR_ID
            || from == "user"
            || from == "loop"
            || from.starts_with("system:")
            || crate::event_triggers::trigger_of_sender(&from).is_some();
        let requester = if operator_like {
            OPERATOR_ID.to_owned()
        } else {
            from
        };
        Ok((requester, Some(message_id)))
    }
}

fn room_step(message: String) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: "room_step",
        message,
    }
}
