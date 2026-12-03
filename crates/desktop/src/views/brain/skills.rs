//! The Skills tab: installed skills, yours then built-in, read-only, with an inspector.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, scroll::ScrollableElement as _, v_flex};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::brain::{BrainLoad, SkillRecord, group_skills, plural};
use crate::theme::{ActiveRushTheme as _, RADIUS_MD, RushTheme, TYPE_BODY, TYPE_MICRO};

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
    let (yours, built_in) = group_skills(skills, &view.query);
    let selected = match &view.selected {
        Some(Selected::Skill(name)) => Some(name.clone()),
        _ => None,
    };

    let list = if yours.is_empty() && built_in.is_empty() {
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
        let groups = [("Yours", yours), ("Built-in", built_in)]
            .into_iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(label, items)| {
                v_flex()
                    .w_full()
                    .gap_px()
                    .child(div().px_2().pb_1().child(parts::heading(
                        label,
                        Some(items.len()),
                        rush,
                    )))
                    .children(items.into_iter().map(|skill| {
                        let is_selected = selected.as_deref() == Some(skill.name.as_str());
                        skill_row(skill, &main_name, is_selected, rush, cx)
                    }))
            });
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
                    .children(groups),
            )
            .into_any_element()
    };

    let main = with_header(list);
    let inspector = selected
        .and_then(|name| skills.iter().find(|s| s.name == name))
        .map(|skill| render_inspector(skill, &main_name, floating, rush, cx));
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
