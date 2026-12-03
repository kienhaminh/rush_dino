//! The Skills tab: pending Skill/SOP proposals (when any) plus installed skills, yours then
//! built-in, with an inspector for details and Apply / Dismiss actions on proposals.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, Sizable as _, h_flex, scroll::ScrollableElement as _, v_flex};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::brain::{
    BrainData, BrainLoad, SkillProposal, SkillRecord, UndoState, format_day, group_skills,
    pending_skill_proposals, plural, proposal_status_label,
};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_MD, RushTheme, TYPE_BODY, TYPE_MICRO, primary_button,
    secondary_button,
};

use super::parts::{self, LIST_PAD_X};
use super::{BrainView, Selected};

pub(super) fn render(
    view: &mut BrainView,
    floating: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let state = view.app_state.read(cx);
    let data = state.brain.clone();
    let main_name = state
        .agents
        .iter()
        .find(|a| a.id == "main")
        .map(|a| a.name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Dino".to_owned());
    let skills = match &data.skills {
        BrainLoad::Ready(skills) => skills,
        BrainLoad::Failed(detail) => {
            let app_state = view.app_state.clone();
            return with_header(parts::load_error(
                "brain-skills-retry",
                "Couldn't load skills",
                detail.clone(),
                move |_, _, cx| app_state.update(cx, |s, cx| s.load_brain(cx)),
                rush,
            ));
        }
        _ => return with_header(parts::loading("Loading skills…", rush)),
    };

    let pending: Vec<&SkillProposal> = data
        .skill_proposals
        .ready()
        .map(|items| pending_skill_proposals(items, &view.query))
        .unwrap_or_default();
    let (yours, built_in) = group_skills(skills, &view.query);

    let selected_skill = match &view.selected {
        Some(Selected::Skill(name)) => Some(name.clone()),
        _ => None,
    };
    let selected_proposal = match &view.selected {
        Some(Selected::SkillProposal(id)) => Some(id.clone()),
        _ => None,
    };

    let list = if pending.is_empty() && yours.is_empty() && built_in.is_empty() {
        if skills.is_empty() {
            parts::notice(
                "No skills installed",
                format!("Skills {main_name} installs show here."),
                None,
                rush,
            )
        } else {
            parts::notice("Nothing matches", "Try another search.", None, rush)
        }
    } else {
        let mut sections: Vec<AnyElement> = Vec::new();
        if !pending.is_empty() {
            let count = pending.len();
            sections.push(
                v_flex()
                    .w_full()
                    .gap_px()
                    .child(div().px_2().pb_1().child(parts::heading(
                        "Proposals",
                        Some(count),
                        rush,
                    )))
                    .children(pending.iter().map(|proposal| {
                        let is_selected =
                            selected_proposal.as_deref() == Some(proposal.id.as_str());
                        proposal_row(proposal, is_selected, rush, cx)
                    }))
                    .into_any_element(),
            );
        }
        for (label, items) in [("Yours", yours), ("Built-in", built_in)] {
            if items.is_empty() {
                continue;
            }
            sections.push(
                v_flex()
                    .w_full()
                    .gap_px()
                    .child(div().px_2().pb_1().child(parts::heading(
                        label,
                        Some(items.len()),
                        rush,
                    )))
                    .children(items.into_iter().map(|skill| {
                        let is_selected = selected_skill.as_deref() == Some(skill.name.as_str());
                        skill_row(skill, &main_name, is_selected, rush, cx)
                    }))
                    .into_any_element(),
            );
        }
        div()
            .id("brain-skills-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .px(px(LIST_PAD_X - 8.0))
                    .pt_4()
                    .pb_5()
                    .children(sections),
            )
            .into_any_element()
    };

    let main = with_header(list);
    let inspector = if let Some(id) = selected_proposal {
        data.skill_proposals
            .ready()
            .and_then(|list| list.iter().find(|p| p.id == id))
            .map(|proposal| render_proposal_inspector(view, &data, proposal, floating, rush, cx))
    } else {
        selected_skill
            .and_then(|name| skills.iter().find(|s| s.name == name))
            .map(|skill| render_inspector(skill, &main_name, floating, rush, cx))
    };
    if floating {
        div()
            .relative()
            .size_full()
            .child(main)
            .children(inspector)
            .into_any_element()
    } else {
        h_flex()
            .size_full()
            .child(main)
            .children(inspector)
            .into_any_element()
    }
}

fn with_header(body: AnyElement) -> AnyElement {
    div().flex_1().min_w_0().size_full().child(body).into_any_element()
}

fn proposal_row(
    proposal: &SkillProposal,
    selected: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let id = proposal.id.clone();
    let row = v_flex()
        .id(SharedString::from(format!("brain-proposal-{}", proposal.id)))
        .w_full()
        .gap(px(2.0))
        .px(px(7.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection));
    parts::activatable(row, rush, cx, move |this, window, cx| {
        let next = Selected::SkillProposal(id.clone());
        let toggled = (this.selected.as_ref() != Some(&next)).then_some(next);
        this.select(toggled, window, cx);
    })
    .child(
        div()
            .truncate()
            .text_size(TYPE_BODY)
            .line_height(px(20.0))
            .text_color(rush.text)
            .child(proposal.skill.clone()),
    )
    .child(
        div()
            .truncate()
            .text_size(TYPE_MICRO)
            .line_height(px(16.0))
            .text_color(rush.accent_text)
            .child(format!(
                "{} · {}",
                proposal_status_label(&proposal.status),
                proposal.rationale.trim()
            )),
    )
    .into_any_element()
}

fn skill_row(
    skill: &SkillRecord,
    main_name: &str,
    selected: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let name = skill.name.clone();
    let mut meta = Vec::new();
    if !skill.description.is_empty() {
        meta.push(skill.description.clone());
    }
    meta.push(used_by(skill, main_name));
    let row = v_flex()
        .id(SharedString::from(format!("brain-skill-{}", skill.name)))
        .w_full()
        .gap(px(2.0))
        .px(px(7.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .active(|s| s.bg(rush.selection));
    parts::activatable(row, rush, cx, move |this, window, cx| {
        let next = Selected::Skill(name.clone());
        let toggled = (this.selected.as_ref() != Some(&next)).then_some(next);
        this.select(toggled, window, cx);
    })
    .child(
        div()
            .truncate()
            .text_size(TYPE_BODY)
            .line_height(px(20.0))
            .text_color(rush.text)
            .child(skill.name.clone()),
    )
    .child(
        div()
            .truncate()
            .text_size(TYPE_MICRO)
            .line_height(px(16.0))
            .text_color(rush.text_subtle)
            .child(meta.join(" · ")),
    )
    .into_any_element()
}

fn used_by(skill: &SkillRecord, main_name: &str) -> String {
    match skill.used_by.as_slice() {
        [] => format!("{main_name} only"),
        [one] => format!("{main_name} and {}", one.name),
        many => format!("{main_name} and {}", plural(many.len(), "bot", "bots")),
    }
}

fn render_proposal_inspector(
    view: &BrainView,
    data: &BrainData,
    proposal: &SkillProposal,
    floating: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let now = chrono::Local::now();
    let action_state = data.proposal_action.get(&proposal.id);
    let busy = matches!(action_state, Some(UndoState::Pending));
    let can_act = matches!(proposal.status.as_str(), "proposed" | "acknowledged");

    let rows = vec![
        parts::kv_row(
            "Status",
            proposal_status_label(&proposal.status).to_owned(),
            rush,
        ),
        parts::kv_row(
            "Evidence",
            plural(proposal.evidence.len(), "observation", "observations"),
            rush,
        ),
        parts::kv_row("Created", format_day(&proposal.created_at, &now), rush),
    ];

    let mut body = vec![parts::quote(proposal.skill.clone(), rush)];
    if !proposal.rationale.trim().is_empty() {
        body.push(parts::body_text(proposal.rationale.trim().to_owned(), rush));
    }
    body.push(parts::section("Proposal", rows, rush));
    if !proposal.diff.trim().is_empty() {
        body.push(parts::section(
            "Proposed diff",
            vec![
                div()
                    .w_full()
                    .p_3()
                    .rounded(RADIUS_MD)
                    .bg(rush.sunken)
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(TYPE_MICRO)
                    .line_height(px(18.0))
                    .text_color(rush.text)
                    .child(proposal.diff.trim().to_owned())
                    .into_any_element(),
            ],
            rush,
        ));
    }
    if let Some(UndoState::Failed(err)) = action_state {
        body.push(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.danger)
                .child(err.clone())
                .into_any_element(),
        );
    }
    if can_act {
        let app_for_apply = view.app_state.clone();
        let apply_id = proposal.id.clone();
        let app_for_dismiss = view.app_state.clone();
        let dismiss_id = proposal.id.clone();
        body.push(
            h_flex()
                .w_full()
                .gap_2()
                .pt_1()
                .child(
                    primary_button("brain-proposal-apply")
                        .small()
                        .label(if busy { "Applying…" } else { "Apply update" })
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            let id = apply_id.clone();
                            app_for_apply.update(cx, |s, cx| s.apply_brain_skill_proposal(id, cx));
                        }),
                )
                .child(
                    secondary_button("brain-proposal-dismiss")
                        .small()
                        .label("Dismiss")
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            let id = dismiss_id.clone();
                            app_for_dismiss
                                .update(cx, |s, cx| s.dismiss_brain_skill_proposal(id, cx));
                        }),
                )
                .into_any_element(),
        );
    }

    let shadow = cx.rush_theme().shadow_float();
    parts::inspector(
        "brain-skill-proposal-inspector",
        "Skill proposal".to_owned(),
        body,
        floating,
        cx.listener(|this, _, window, cx| this.select(None, window, cx)),
        rush,
        shadow,
    )
}

fn render_inspector(
    skill: &SkillRecord,
    main_name: &str,
    floating: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let bots = if skill.used_by.is_empty() {
        format!("{main_name} only")
    } else {
        std::iter::once(main_name)
            .chain(skill.used_by.iter().map(|u| u.name.as_str()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut rows = vec![
        parts::kv_row("Used by", bots, rush),
        parts::kv_row(
            "Kind",
            if skill.is_built_in {
                "Built-in"
            } else {
                "Yours"
            }
            .to_owned(),
            rush,
        ),
        parts::kv_row(
            "Status",
            if skill.enabled { "On" } else { "Off" }.to_owned(),
            rush,
        ),
    ];
    if !skill.tools.is_empty() {
        rows.push(parts::kv_row(
            "Tools",
            parts::mono(skill.tools.join(", ")),
            rush,
        ));
    }
    let mut body = vec![parts::quote(skill.name.clone(), rush)];
    if !skill.description.is_empty() {
        body.push(parts::body_text(skill.description.clone(), rush));
    }
    body.push(parts::section("Who can use it", rows, rush));
    if !skill.path.is_empty() {
        body.push(parts::section(
            "Where it lives",
            vec![
                div()
                    .text_color(rush.text_muted)
                    .child(parts::mono(skill.path.clone()))
                    .into_any_element(),
            ],
            rush,
        ));
    }
    if !skill.instructions.trim().is_empty() {
        body.push(parts::section(
            "Instructions",
            vec![
                div()
                    .w_full()
                    .p_3()
                    .rounded(RADIUS_MD)
                    .bg(rush.sunken)
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(TYPE_MICRO)
                    .line_height(px(18.0))
                    .text_color(rush.text)
                    .child(skill.instructions.trim().to_owned())
                    .into_any_element(),
            ],
            rush,
        ));
    }
    let shadow = cx.rush_theme().shadow_float();
    parts::inspector(
        "brain-skill-inspector",
        "Skill".to_owned(),
        body,
        floating,
        cx.listener(|this, _, window, cx| this.select(None, window, cx)),
        rush,
        shadow,
    )
}
