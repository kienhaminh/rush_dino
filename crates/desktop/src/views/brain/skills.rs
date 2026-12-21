//! The Skills tab: pending Skill/SOP proposals (when any) plus installed skills, yours then
//! built-in, with an inspector for details and Apply / Dismiss actions on proposals.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled, Window,
    div, prelude::FluentBuilder as _,
};
use gpui_component::{Disableable as _, h_flex, scroll::ScrollableElement as _, v_flex};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::brain::{
    BrainData, BrainLoad, SkillProposal, SkillRecord, UndoState, format_day, group_skills,
    pending_skill_proposals, plural, proposal_status_label,
};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_MD, RushTheme, TYPE_MICRO, primary_button, secondary_button,
};

use super::parts;
use super::{BrainContext, BrainView, Selected};
use crate::theme::TypeScale as _;

pub(super) fn render(
    view: &mut BrainView,
    data: &BrainData,
    context: &BrainContext,
    floating: bool,
    rush: RushTheme,
    window: &Window,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let padding = crate::theme::page_content_padding(window);
    let main_name = context.main_name.as_str();
    let top_row = view.top_row(data, rush, window, cx);
    let with_header = move |body: AnyElement| {
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(top_row)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    };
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
                padding,
            ));
        }
        _ => return with_header(parts::loading("Loading skills…", rush, padding)),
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

    let proposal_error = data.skill_proposals.error();
    let list = if proposal_error.is_none()
        && pending.is_empty()
        && yours.is_empty()
        && built_in.is_empty()
    {
        if skills.is_empty() {
            parts::notice(
                "No skills installed",
                format!("Skills {main_name} installs show here."),
                None,
                rush,
                padding,
            )
        } else {
            parts::notice(
                "Nothing matches",
                "Try another search.",
                None,
                rush,
                padding,
            )
        }
    } else {
        let mut sections: Vec<AnyElement> = Vec::new();
        if let Some(error) = proposal_error {
            let app_state = view.app_state.clone();
            sections.push(
                crate::theme::section_error(
                    &format!(
                        "Couldn't load proposals. {}",
                        crate::theme::plain_reason(error)
                    ),
                    crate::theme::retry_button("brain-proposals-retry")
                        .on_click(move |_, _, cx| app_state.update(cx, |s, cx| s.load_brain(cx))),
                    &rush,
                )
                .into_any_element(),
            );
        }
        if !pending.is_empty() {
            let count = pending.len();
            let rows: Vec<_> = pending
                .iter()
                .map(|proposal| {
                    let is_selected = selected_proposal.as_deref() == Some(proposal.id.as_str());
                    proposal_row(proposal, is_selected, rush, cx)
                })
                .collect();
            sections.push(parts::group("Proposals to review", Some(count), rows, rush));
        }
        for (label, items) in [("Yours", yours), ("Built-in", built_in)] {
            if items.is_empty() {
                continue;
            }
            let count = items.len();
            let rows: Vec<_> = items
                .into_iter()
                .map(|skill| {
                    let is_selected = selected_skill.as_deref() == Some(skill.name.as_str());
                    skill_row(skill, main_name, is_selected, rush, cx)
                })
                .collect();
            sections.push(parts::group(label, Some(count), rows, rush));
        }
        div()
            .id("brain-skills-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .px(padding)
                    .py(padding)
                    .children(sections),
            )
            .into_any_element()
    };

    let main = with_header(list);
    let inspector = if let Some(id) = selected_proposal {
        data.skill_proposals
            .ready()
            .and_then(|list| list.iter().find(|p| p.id == id))
            .map(|proposal| render_proposal_inspector(view, data, proposal, floating, rush, cx))
    } else {
        selected_skill
            .and_then(|name| skills.iter().find(|s| s.name == name))
            .map(|skill| render_inspector(skill, main_name, floating, rush, cx))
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

fn proposal_row(
    proposal: &SkillProposal,
    selected: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> impl Styled + IntoElement + use<> {
    parts::list_row(
        format!("brain-proposal-{}", proposal.id),
        Selected::SkillProposal(proposal.id.clone()),
        selected,
        rush,
        cx,
    )
    .child(parts::row_title(proposal.skill.clone(), rush))
    .child(parts::row_meta(
        proposal_status_label(&proposal.status),
        rush.accent_text,
    ))
}

fn skill_row(
    skill: &SkillRecord,
    main_name: &str,
    selected: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> impl Styled + IntoElement + use<> {
    let name = skill.name.clone();
    let desc = (!skill.description.is_empty()).then(|| skill.description.clone());
    parts::list_row(
        format!("brain-skill-{}", skill.name),
        Selected::Skill(name),
        selected,
        rush,
        cx,
    )
    .child(
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_2()
            .child(parts::row_title(skill.name.clone(), rush).min_w_0())
            .child(parts::row_meta(used_by(skill, main_name), rush.text_subtle)),
    )
    .when_some(desc, |row, d| {
        row.child(parts::row_meta(d, rush.text_subtle))
    })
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

    let is_new_playbook = proposal.base_hash.is_empty();
    let mut rows = vec![parts::kv_row(
        "Status",
        proposal_status_label(&proposal.status).to_owned(),
        rush,
    )];
    if !proposal.evidence.is_empty() {
        rows.push(parts::kv_row(
            "Evidence",
            plural(proposal.evidence.len(), "observation", "observations"),
            rush,
        ));
    }
    rows.push(parts::kv_row(
        "Created",
        format_day(&proposal.created_at, &now),
        rush,
    ));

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
                    .prose_size(TYPE_MICRO)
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
                .type_size(TYPE_MICRO)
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
                        .label(if busy {
                            if is_new_playbook {
                                "Installing…"
                            } else {
                                "Applying…"
                            }
                        } else if is_new_playbook {
                            "Install playbook"
                        } else {
                            "Apply update"
                        })
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            let id = apply_id.clone();
                            app_for_apply.update(cx, |s, cx| s.apply_brain_skill_proposal(id, cx));
                        }),
                )
                .child(
                    secondary_button("brain-proposal-dismiss")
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
                    .prose_size(TYPE_MICRO)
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
