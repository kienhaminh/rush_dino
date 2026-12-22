//! Where a group's newest message stands: who holds which part of it, and who is at work.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, tooltip::Tooltip, v_flex};
use serde::Deserialize;

use crate::models::AgentSummary;
use crate::theme::{RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TypeScale as _};
use crate::views::chat::avatar::render_bot_avatar;

/// Parts shown before the list scrolls.
const VISIBLE: f32 = 5.0;
const ROW: f32 = 30.0;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupRound {
    #[serde(default)]
    state: String,
    /// The group is still choosing who answers.
    #[serde(default)]
    pub listening: bool,
    #[serde(default)]
    pub parts: Vec<GroupPart>,
    #[serde(default)]
    pub working: Vec<GroupTurn>,
}

/// One bot's share of the work.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupPart {
    id: String,
    title: String,
    status: String,
    #[serde(default)]
    owner: Option<String>,
    /// Titles of the parts it waits for.
    #[serde(default)]
    after: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupTurn {
    pub bot_id: String,
    pub state: String,
}

impl GroupTurn {
    /// The bot failed and starts again shortly.
    pub fn retrying(&self) -> bool {
        self.state == "retrying"
    }
}

impl GroupRound {
    /// The bots go on without the user.
    pub fn live(&self) -> bool {
        self.listening || !self.working.is_empty()
    }

    /// The parts, while any of them can still change.
    pub fn open_parts(&self) -> &[GroupPart] {
        if matches!(self.state.as_str(), "done" | "stopped") {
            &[]
        } else {
            &self.parts
        }
    }

    /// The bots at work that hold no part shown in the list, each once.
    pub fn speaking(&self) -> Vec<&GroupTurn> {
        let mut seen = std::collections::HashSet::new();
        self.working
            .iter()
            .filter(|turn| {
                !self
                    .open_parts()
                    .iter()
                    .any(|part| self.under_way(part) && part.owner.as_ref() == Some(&turn.bot_id))
            })
            .filter(|turn| seen.insert(&turn.bot_id))
            .collect()
    }

    fn under_way(&self, part: &GroupPart) -> bool {
        part.status == "in_progress"
            && self
                .working
                .iter()
                .any(|turn| part.owner.as_ref() == Some(&turn.bot_id))
    }

    /// Every turn its owner has left waits to try again.
    fn retrying(&self, part: &GroupPart) -> bool {
        self.under_way(part)
            && self
                .working
                .iter()
                .filter(|turn| part.owner.as_ref() == Some(&turn.bot_id))
                .all(GroupTurn::retrying)
    }

    fn status(&self, part: &GroupPart) -> String {
        match part.status.as_str() {
            "completed" => "Done".into(),
            "needs_you" => "Needs you".into(),
            _ if self.retrying(part) => "Trying again".into(),
            _ if self.under_way(part) => "Working".into(),
            "in_progress" => "Waiting".into(),
            _ if !part.after.is_empty() => format!("After {}", part.after.join(", ")),
            _ if part.owner.is_none() => "Open".into(),
            _ => "Up next".into(),
        }
    }
}

/// Who holds which part, above the chat box until the work is done. In a narrow column the
/// owner is a face, whose name shows on hover.
pub(super) fn render_parts(
    round: &GroupRound,
    agents: &[AgentSummary],
    name: impl Fn(&str) -> String,
    narrow: bool,
    rush: RushTheme,
    cx: &App,
) -> Option<AnyElement> {
    let parts = round.open_parts();
    if parts.is_empty() {
        return None;
    }
    let done = parts.iter().filter(|p| p.status == "completed").count();
    let rows = parts.iter().map(|part| {
        let dot = match part.status.as_str() {
            "completed" => rush.success,
            "needs_you" => rush.attention,
            _ if round.under_way(part) && !round.retrying(part) => rush.accent,
            _ => rush.border_strong,
        };
        let owner = part.owner.as_deref();
        let status = SharedString::from(round.status(part));
        let tip = status.clone();
        h_flex()
            .id(SharedString::from(format!("group-part-{}", part.id)))
            .h(px(ROW))
            .px_3()
            .gap_2()
            .items_center()
            .type_size(TYPE_SECONDARY)
            .child(
                div()
                    .size(px(6.0))
                    .flex_shrink_0()
                    .rounded(RADIUS_PILL)
                    .bg(dot),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rush.text)
                    .child(part.title.clone()),
            )
            .children(owner.map(|id| {
                let name = SharedString::from(name(id));
                let tip = name.clone();
                h_flex()
                    .id(SharedString::from(format!("group-part-owner-{}", part.id)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .flex_shrink_0()
                    .gap_1()
                    .items_center()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(render_bot_avatar(
                        agents.iter().find(|agent| agent.matches_id(id)),
                        id,
                        16.0,
                        cx,
                    ))
                    .when(!narrow, |owner| owner.child(name))
            }))
            .child(
                div()
                    .id(SharedString::from(format!("group-part-status-{}", part.id)))
                    // The parts it waits for can be cut short.
                    .when(!part.after.is_empty(), |line| {
                        line.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .flex_shrink_0()
                    .max_w(px(if narrow { 110.0 } else { 220.0 }))
                    .truncate()
                    .type_size(TYPE_MICRO)
                    .text_color(if part.status == "needs_you" {
                        rush.attention
                    } else {
                        rush.text_subtle
                    })
                    .child(status),
            )
    });
    Some(
        v_flex()
            .w_full()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .border_1()
            .border_color(rush.hair)
            .py_1()
            .child(
                h_flex()
                    .h(px(28.0))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .type_size(TYPE_MICRO)
                    .child(div().text_color(rush.text_muted).child("Who does what"))
                    .child(
                        div()
                            .text_color(rush.text_subtle)
                            .child(format!("{done} of {} done", parts.len())),
                    ),
            )
            .child(
                v_flex()
                    .id("group-parts")
                    .max_h(px(ROW * VISIBLE + ROW / 2.0))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(value: serde_json::Value) -> GroupRound {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_part_says_what_it_waits_for() {
        let round = round(serde_json::json!({
            "id":"r", "state":"open", "listening":false,
            "parts":[
                {"id":"1","title":"Words","status":"completed","owner":"lyrics","after":[]},
                {"id":"2","title":"Drums","status":"in_progress","owner":"drums","after":[]},
                {"id":"3","title":"Bass","status":"in_progress","owner":"bass","after":[]},
                {"id":"4","title":"Mix","status":"todo","owner":"mix","after":["Drums","Bass"]},
                {"id":"5","title":"Cover","status":"needs_you","owner":"art","after":[]},
                {"id":"6","title":"Post","status":"todo","owner":"mix","after":[]},
                {"id":"7","title":"Strings","status":"in_progress","owner":"strings","after":[]}
            ],
            "working":[
                {"botId":"drums","state":"processing","taskId":"2"},
                {"botId":"strings","state":"retrying","taskId":"7"}
            ]
        }));
        let said: Vec<_> = round.parts.iter().map(|part| round.status(part)).collect();
        assert_eq!(
            said,
            [
                "Done",
                "Working",
                "Waiting",
                "After Drums, Bass",
                "Needs you",
                "Up next",
                "Trying again"
            ]
        );
        assert!(round.live());
    }

    #[test]
    fn a_bot_shows_once_and_not_again_when_its_part_shows_it() {
        let round = round(serde_json::json!({
            "state":"open", "listening":false,
            "parts":[{"id":"1","title":"Words","status":"in_progress","owner":"lyrics","after":[]}],
            "working":[
                {"botId":"lyrics","state":"processing"},
                {"botId":"drums","state":"pending"},
                {"botId":"drums","state":"processing"}
            ]
        }));
        let speaking: Vec<_> = round.speaking().iter().map(|t| t.bot_id.as_str()).collect();
        assert_eq!(speaking, ["drums"]);
    }

    #[test]
    fn a_settled_message_shows_no_parts() {
        for (state, shown) in [("open", 1), ("paused", 1), ("stopped", 0), ("done", 0)] {
            let round = round(serde_json::json!({
                "state":state, "parts":[{"id":"1","title":"Words","status":"todo"}]
            }));
            assert_eq!(round.open_parts().len(), shown, "{state}");
            assert!(!round.live());
        }
    }
}
