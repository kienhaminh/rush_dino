//! The Skills tab: installed skills, yours then built-in, with an inspector for details.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled, Window,
    div, prelude::FluentBuilder as _,
};
use gpui_component::{h_flex, scroll::ScrollableElement as _, v_flex};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::brain::{BrainData, BrainLoad, SkillRecord, group_skills, plural};
use crate::theme::{ActiveRushTheme as _, RADIUS_MD, RushTheme, TYPE_MICRO};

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

    let (yours, built_in) = group_skills(skills, &view.query);
    let selected_skill = match &view.selected {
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
    let inspector = match view.inspected() {
        Some(Selected::Skill(name)) => skills
            .iter()
            .find(|s| &s.name == name)
            .map(|skill| render_inspector(skill, main_name, floating, rush, cx)),
        _ => None,
    };
    parts::with_inspector(main, inspector, view.inspector_share, floating)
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
            if let Some(plugin) = skill.plugin_id.as_deref() {
                format!("Plugin ({plugin})")
            } else if skill.is_built_in {
                "Built-in".to_owned()
            } else {
                "Yours".to_owned()
            },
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
