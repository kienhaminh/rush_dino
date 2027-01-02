//! The Skills tab: installed skills, yours then built-in, with an inspector for details.

use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled, Window, div};
use gpui_component::{Icon, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::Load;
use crate::models::brain::{BrainData, SkillRecord, group_skills, sentence_case};
use crate::platform::fonts::MONO_FONT_FAMILY;
use crate::theme::{ActiveRushTheme as _, ICON_LG, RADIUS_MD, RushTheme, TYPE_MICRO, TagTone, tag};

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
    let top_row = view.top_row(rush, window, cx);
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
        Load::Ready(skills) => skills,
        Load::Failed(detail) => {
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
        _ => return with_header(parts::loading(padding, rush, cx)),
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
            let items = items
                .into_iter()
                .map(|skill| {
                    let is_selected = selected_skill.as_deref() == Some(skill.name.as_str());
                    skill_item(skill, is_selected, rush, cx)
                })
                .collect();
            let shown = parts::Shown {
                key: label.to_owned(),
                open: false,
                all: true,
                folded: false,
            };
            sections.push(parts::section_grid(label, shown, items, rush, cx));
        }
        parts::page("brain-skills-scroll", sections, padding)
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

fn skill_item(
    skill: &SkillRecord,
    selected: bool,
    rush: RushTheme,
    cx: &mut Context<BrainView>,
) -> AnyElement {
    let icon = if skill.plugin_id.is_some() {
        KitIcon::Plug
    } else if skill.is_built_in {
        KitIcon::Boxes
    } else {
        KitIcon::Sparkles
    };
    let mut item = parts::Item::new(
        parts::icon_tile(icon, rush),
        sentence_case(&skill.name),
        skill.description.clone(),
    );
    if skill.enabled {
        item.control = Some(
            Icon::new(KitIcon::Check)
                .size(ICON_LG)
                .text_color(rush.text_subtle)
                .into_any_element(),
        );
    } else {
        item.tags
            .push(tag("Off", TagTone::Neutral, &rush).into_any_element());
    }
    parts::list_item(
        format!("brain-skill-{}", skill.name),
        Selected::Skill(skill.name.clone()),
        selected,
        item,
        rush,
        cx,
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
    body.push(parts::facts("Details", rows, rush));
    if !skill.path.is_empty() {
        body.push(parts::section(
            "Where It Lives",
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
        cx.weak_entity(),
        rush,
        shadow,
    )
}
