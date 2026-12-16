use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Anchor, AnyElement, App, ClipboardItem, FontWeight, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    h_flex,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::AgentSummary;
use crate::theme::TypeScale as _;
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_EYEBROW, TYPE_MICRO,
    TYPE_SECONDARY, TagTone, action_icon, transition_f32, truncating_tag,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::message_row::operator_avatar_sized;
use crate::views::chat::roster::split_bot_name_and_role;

use super::render_mono_source;

const NODE_AVATAR_SIZE: f32 = 22.0;

/// Latest bot roster synced from [`crate::state::AppState`] so rich tree cards inside
/// [`crate::views::chat::bubbles`] can match bot names to live avatars.
pub struct RosterAgentsGlobal(pub Arc<Vec<AgentSummary>>);

impl Global for RosterAgentsGlobal {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNodeInfo {
    pub emoji: Option<String>,
    pub title: String,
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndentedTreeNode {
    pub info: TreeNodeInfo,
    pub children: Vec<IndentedTreeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgColumn {
    pub heading: Option<String>,
    pub lead: Option<TreeNodeInfo>,
    pub members: Vec<TreeNodeInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedTree {
    OrgChart {
        roots: Vec<TreeNodeInfo>,
        columns: Vec<OrgColumn>,
    },
    Indented(Vec<IndentedTreeNode>),
}

fn is_box_drawing_char(ch: char) -> bool {
    matches!(
        ch,
        '├' | '└' | '┌' | '┐' | '┬' | '┴' | '┼' | '┤' | '│' | '─' | '╭' | '╰'
    )
}

fn is_branch_char(ch: char) -> bool {
    matches!(ch, '├' | '└' | '┌' | '┐' | '┬' | '┼')
}

fn is_connector_only_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || trimmed
            .chars()
            .all(|ch| ch.is_whitespace() || is_box_drawing_char(ch))
}

fn char_display_width(ch: char) -> usize {
    if ch == '\t' {
        return 4;
    }
    let cp = ch as u32;
    if matches!(cp, 0x200D | 0xFE0E | 0xFE0F) {
        return 0;
    }
    if (0x1F300..=0x1FAFF).contains(&cp)
        || (0x2600..=0x27BF).contains(&cp)
        || (0x1100..=0x115F).contains(&cp)
        || (0x2E80..=0xA4CF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
    {
        return 2;
    }
    1
}

fn display_width(s: &str) -> usize {
    s.chars().map(char_display_width).sum()
}

fn looks_like_emoji_cluster(cluster: &str) -> bool {
    cluster.chars().any(|ch| {
        let cp = ch as u32;
        (0x1F300..=0x1FAFF).contains(&cp) || (0x2600..=0x27BF).contains(&cp)
    })
}

fn split_leading_emoji(raw: &str) -> (Option<String>, &str) {
    let trimmed = raw.trim();
    let Some((first, rest)) = trimmed.split_once(char::is_whitespace) else {
        return (None, trimmed);
    };
    if looks_like_emoji_cluster(first) && !rest.trim().is_empty() {
        (Some(first.to_owned()), rest.trim())
    } else {
        (None, trimmed)
    }
}

fn split_title_and_subtitle(raw: &str) -> (String, Option<String>) {
    for sep in [" — ", " – ", " - "] {
        if let Some((left, right)) = raw.split_once(sep) {
            let l = left.trim();
            let r = right.trim();
            if !l.is_empty() && !r.is_empty() {
                return (l.to_owned(), Some(r.to_owned()));
            }
        }
    }
    (raw.trim().to_owned(), None)
}

fn parse_node_label(raw: &str) -> TreeNodeInfo {
    let (emoji, without_emoji) = split_leading_emoji(raw);
    let (title, subtitle) = split_title_and_subtitle(without_emoji);
    TreeNodeInfo {
        emoji,
        title,
        subtitle,
    }
}

fn strip_leading_tree_chrome(s: &str) -> String {
    s.trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '│' | '├' | '└' | '─'))
        .trim_end_matches(|ch: char| ch.is_whitespace() || ch == '│')
        .trim()
        .to_owned()
}

fn is_horizontal_split_bar(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let has_left = trimmed.contains('┌');
    let has_right = trimmed.contains('┐');
    let has_dash = trimmed.chars().filter(|&c| c == '─').count() >= 4;
    let valid_chars = trimmed
        .chars()
        .all(|ch| ch.is_whitespace() || matches!(ch, '┌' | '┐' | '┬' | '┼' | '─'));
    has_left && has_right && has_dash && valid_chars
}

#[derive(Debug, Clone)]
struct SpanSegment {
    start_col: usize,
    end_col: usize,
    text: String,
    starts_with_branch: bool,
}

fn split_line_into_segments(line: &str) -> Vec<SpanSegment> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut i = 0;
    let mut col = 0;

    while i < chars.len() {
        while i < chars.len() && chars[i].1.is_whitespace() {
            col += char_display_width(chars[i].1);
            i += 1;
        }
        if i >= chars.len() {
            break;
        }

        let seg_start_byte = chars[i].0;
        let seg_start_col = col;
        let starts_with_branch = matches!(chars[i].1, '├' | '└');
        let mut last_non_ws_end_byte = chars[i].0 + chars[i].1.len_utf8();
        let mut last_non_ws_end_col = col + char_display_width(chars[i].1);

        while i < chars.len() {
            let ch = chars[i].1;
            if ch.is_whitespace() {
                let ws_start = i;
                let mut ws_cols = 0;
                while i < chars.len() && chars[i].1.is_whitespace() {
                    ws_cols += char_display_width(chars[i].1);
                    i += 1;
                }
                let next_is_connector = i < chars.len() && matches!(chars[i].1, '├' | '└' | '│');
                if i >= chars.len() || ws_cols >= 2 || (ws_start > 0 && next_is_connector) {
                    col += ws_cols;
                    break;
                }
                col += ws_cols;
            } else {
                let w = char_display_width(ch);
                col += w;
                last_non_ws_end_byte = chars[i].0 + ch.len_utf8();
                last_non_ws_end_col = col;
                i += 1;
            }
        }

        let text = line[seg_start_byte..last_non_ws_end_byte].trim().to_owned();
        if !text.is_empty() {
            out.push(SpanSegment {
                start_col: seg_start_col,
                end_col: last_non_ws_end_col,
                text,
                starts_with_branch,
            });
        }
    }

    out
}

fn split_segment_on_single_space_boundary(
    seg: &SpanSegment,
    boundary: usize,
) -> Option<(SpanSegment, SpanSegment)> {
    let mut best: Option<(usize, usize, isize)> = None;
    let mut col = seg.start_col;
    let mut prev_ws = false;

    for (byte_idx, ch) in seg.text.char_indices() {
        let w = char_display_width(ch);
        if ch.is_whitespace() {
            if !prev_ws {
                let split_col = col;
                let dist = (split_col as isize - boundary as isize).abs();
                if dist <= 3 && best.is_none_or(|(_, _, best_dist)| dist < best_dist) {
                    best = Some((byte_idx, split_col, dist));
                }
            }
            prev_ws = true;
        } else {
            prev_ws = false;
        }
        col += w;
    }

    let (split_byte, split_col, _) = best?;
    let left_text = seg.text[..split_byte].trim_end();
    let right_slice = &seg.text[split_byte..];
    let right_trim_offset = right_slice.len() - right_slice.trim_start().len();
    let right_text = right_slice.trim();
    if left_text.is_empty() || right_text.is_empty() {
        return None;
    }
    let right_col = split_col + display_width(&right_slice[..right_trim_offset]);
    Some((
        SpanSegment {
            start_col: seg.start_col,
            end_col: split_col,
            text: left_text.to_owned(),
            starts_with_branch: seg.starts_with_branch,
        },
        SpanSegment {
            start_col: right_col,
            end_col: seg.end_col,
            text: right_text.to_owned(),
            starts_with_branch: right_text.starts_with(['├', '└']),
        },
    ))
}

fn parse_org_chart(lines: &[&str]) -> Option<ParsedTree> {
    let split_ix = lines
        .iter()
        .position(|line| is_horizontal_split_bar(line))?;

    // Collect roots above the split bar.
    let mut root_blocks: Vec<Vec<String>> = Vec::new();
    let mut current_block: Vec<String> = Vec::new();
    for line in &lines[..split_ix] {
        if is_connector_only_line(line) {
            if !current_block.is_empty() {
                root_blocks.push(std::mem::take(&mut current_block));
            }
        } else {
            let cleaned = strip_leading_tree_chrome(line);
            if !cleaned.is_empty() {
                current_block.push(cleaned);
            }
        }
    }
    if !current_block.is_empty() {
        root_blocks.push(current_block);
    }
    let roots: Vec<TreeNodeInfo> = root_blocks
        .into_iter()
        .map(|block| {
            let mut info = parse_node_label(&block[0]);
            if block.len() > 1 && info.subtitle.is_none() {
                info.subtitle = Some(block[1..].join(" "));
            }
            info
        })
        .collect();

    // Find the first row below the split bar with >= 2 headings (e.g., PRODUCT ENGINEERING QUALITY).
    let mut heading_rel_ix = None;
    let mut heading_segs = Vec::new();
    for (rel_ix, line) in lines[split_ix + 1..].iter().enumerate() {
        if is_connector_only_line(line) {
            continue;
        }
        let segs = split_line_into_segments(line);
        if (2..=4).contains(&segs.len()) {
            heading_rel_ix = Some(rel_ix);
            heading_segs = segs;
            break;
        }
        break;
    }
    let heading_rel_ix = heading_rel_ix?;
    let num_cols = heading_segs.len();
    let col_boundaries: Vec<usize> = heading_segs
        .windows(2)
        .map(|pair| (pair[0].end_col + pair[1].start_col) / 2)
        .collect();
    let col_for_x = |x: usize| -> usize { col_boundaries.iter().take_while(|&&b| x >= b).count() };

    #[derive(Default)]
    struct ColumnBuilder {
        heading: Option<String>,
        lead: Option<TreeNodeInfo>,
        members: Vec<TreeNodeInfo>,
        expects_subtitle: bool,
    }

    let mut cols: Vec<ColumnBuilder> = heading_segs
        .into_iter()
        .map(|seg| ColumnBuilder {
            heading: Some(strip_leading_tree_chrome(&seg.text)),
            ..Default::default()
        })
        .collect();

    let body_start = split_ix + 1 + heading_rel_ix + 1;
    for line in &lines[body_start..] {
        if is_connector_only_line(line) {
            for col in &mut cols {
                col.expects_subtitle = false;
            }
            continue;
        }

        let raw_segs = split_line_into_segments(line);
        let mut content_segs = Vec::with_capacity(raw_segs.len());
        let mut pending_branch: Option<(usize, bool)> = None;
        for mut seg in raw_segs {
            if strip_leading_tree_chrome(&seg.text).is_empty() {
                if seg.starts_with_branch {
                    pending_branch = Some((col_for_x(seg.start_col), true));
                }
                continue;
            }
            if let Some((branch_col, true)) = pending_branch.take()
                && branch_col == col_for_x(seg.start_col)
            {
                seg.starts_with_branch = true;
            }
            content_segs.push(seg);
        }

        let mut expanded = Vec::with_capacity(content_segs.len() + 1);
        for seg in content_segs {
            let approx_col = col_for_x(seg.start_col);
            let is_plain_text = !seg.starts_with_branch
                && parse_node_label(&strip_leading_tree_chrome(&seg.text))
                    .emoji
                    .is_none();
            if is_plain_text
                && approx_col + 1 < num_cols
                && cols[approx_col + 1].expects_subtitle
                && seg.end_col > col_boundaries[approx_col] + 2
                && let Some((left, right)) =
                    split_segment_on_single_space_boundary(&seg, col_boundaries[approx_col])
                && right.start_col >= col_boundaries[approx_col]
            {
                expanded.push(left);
                expanded.push(right);
                continue;
            }
            expanded.push(seg);
        }

        let mut assigned: Vec<Vec<SpanSegment>> = vec![Vec::new(); num_cols];
        for seg in expanded {
            let target_col = col_for_x(seg.start_col).min(num_cols - 1);
            assigned[target_col].push(seg);
        }

        for (col_ix, col_segs) in assigned.into_iter().enumerate() {
            if col_segs.is_empty() {
                cols[col_ix].expects_subtitle = false;
                continue;
            }
            for seg in col_segs {
                let cleaned = strip_leading_tree_chrome(&seg.text);
                if cleaned.is_empty() {
                    cols[col_ix].expects_subtitle = false;
                    continue;
                }

                let col = &mut cols[col_ix];
                if seg.starts_with_branch {
                    let info = parse_node_label(&cleaned);
                    col.expects_subtitle = info.subtitle.is_none();
                    col.members.push(info);
                } else {
                    let parsed = parse_node_label(&cleaned);
                    let starts_new_person = parsed.emoji.is_some() || parsed.subtitle.is_some();
                    if starts_new_person {
                        if col.lead.is_none() && col.members.is_empty() {
                            col.expects_subtitle = parsed.subtitle.is_none();
                            col.lead = Some(parsed);
                        } else {
                            col.expects_subtitle = parsed.subtitle.is_none();
                            col.members.push(parsed);
                        }
                    } else if col.expects_subtitle {
                        if let Some(last) = col.members.last_mut() {
                            last.subtitle = Some(cleaned);
                        } else if let Some(lead) = col.lead.as_mut() {
                            lead.subtitle = Some(cleaned);
                        } else {
                            col.members.push(parsed);
                        }
                        col.expects_subtitle = false;
                    } else if col.lead.is_none() && col.members.is_empty() {
                        col.expects_subtitle = true;
                        col.lead = Some(parsed);
                    } else {
                        col.members.push(parsed);
                        col.expects_subtitle = false;
                    }
                }
            }
        }
    }

    let columns: Vec<OrgColumn> = cols
        .into_iter()
        .map(|c| OrgColumn {
            heading: c.heading,
            lead: c.lead,
            members: c.members,
        })
        .collect();
    let total_nodes = roots.len()
        + columns
            .iter()
            .map(|c| usize::from(c.lead.is_some()) + c.members.len())
            .sum::<usize>();
    if columns.is_empty() || total_nodes < 3 {
        return None;
    }
    Some(ParsedTree::OrgChart { roots, columns })
}

fn indented_line_parts(line: &str) -> Option<(usize, String)> {
    let mut prefix_cols = 0usize;
    let mut content_start = line.len();
    for (byte_idx, ch) in line.char_indices() {
        if ch.is_whitespace() || matches!(ch, '│' | '├' | '└' | '─') {
            prefix_cols += char_display_width(ch);
        } else {
            content_start = byte_idx;
            break;
        }
    }
    let label = line[content_start..].trim();
    if label.is_empty() {
        return None;
    }
    // Depth comes from where the branch chrome stops or the visual column before `├`/`└`.
    let branch_col = line
        .char_indices()
        .find(|(_, ch)| matches!(ch, '├' | '└'))
        .map(|(byte_idx, _)| display_width(&line[..byte_idx]) + 1)
        .unwrap_or(prefix_cols);
    Some((branch_col, label.to_owned()))
}

fn parse_indented_tree(lines: &[&str]) -> Option<ParsedTree> {
    let branch_lines = lines
        .iter()
        .filter(|line| line.chars().any(is_branch_char))
        .count();
    if branch_lines == 0 {
        return None;
    }

    let mut stack: Vec<(usize, IndentedTreeNode)> = Vec::new();
    let mut roots: Vec<IndentedTreeNode> = Vec::new();
    let mut total_nodes = 0usize;

    for line in lines {
        if is_connector_only_line(line) {
            continue;
        }
        let Some((depth, label)) = indented_line_parts(line) else {
            continue;
        };
        let node = IndentedTreeNode {
            info: parse_node_label(&label),
            children: Vec::new(),
        };
        total_nodes += 1;
        while let Some((top_depth, _)) = stack.last() {
            if *top_depth >= depth {
                let (_, finished) = stack.pop().expect("checked non-empty");
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(finished);
                } else {
                    roots.push(finished);
                }
            } else {
                break;
            }
        }
        stack.push((depth, node));
    }

    while let Some((_, finished)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(finished);
        } else {
            roots.push(finished);
        }
    }

    if total_nodes < 2 || roots.is_empty() {
        return None;
    }
    Some(ParsedTree::Indented(roots))
}

/// Detects whether a plain/text fenced block is an ASCII / Unicode box-drawing tree or org chart.
pub fn try_parse_ascii_tree(raw: &str) -> Option<ParsedTree> {
    let lines: Vec<&str> = raw.lines().collect();
    let connector_lines = lines
        .iter()
        .filter(|line| line.chars().any(is_box_drawing_char))
        .count();
    if connector_lines < 2 {
        return None;
    }
    parse_org_chart(&lines).or_else(|| parse_indented_tree(&lines))
}

pub fn render_tree_card(
    element_id: SharedString,
    copy_prefix: SharedString,
    parsed: ParsedTree,
    raw: String,
    rush: RushTheme,
) -> AnyElement {
    TreeCardBubble {
        element_id,
        copy_prefix,
        parsed,
        raw,
        rush,
    }
    .into_any_element()
}

#[derive(Clone, Copy, Default)]
struct TreeCardState {
    hovered: bool,
    menu_open: bool,
    show_raw: bool,
}

#[derive(IntoElement)]
struct TreeCardBubble {
    element_id: SharedString,
    copy_prefix: SharedString,
    parsed: ParsedTree,
    raw: String,
    rush: RushTheme,
}

impl RenderOnce for TreeCardBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state_handle = window.use_keyed_state(
            (gpui::ElementId::from(self.element_id.clone()), "tree-card"),
            cx,
            |_, _| TreeCardState::default(),
        );
        let state = *state_handle.read(cx);
        let visible = state.hovered || state.menu_open;
        let progress = transition_f32(
            (self.element_id.clone(), "tree-menu-opacity"),
            if visible { 1.0 } else { 0.0 },
            window,
            cx,
        );

        let raw_copy = self.raw.clone();
        let toggle_handle = state_handle.clone();
        let open_handle = state_handle.clone();
        let hover_handle = state_handle;
        let show_raw = state.show_raw;

        type TreeMenuBuilder =
            Rc<dyn Fn(PopupMenu, &mut Window, &mut gpui::Context<PopupMenu>) -> PopupMenu>;
        let menu_builder: TreeMenuBuilder = Rc::new(move |menu, _, _| {
            let raw_copy = raw_copy.clone();
            let toggle_handle = toggle_handle.clone();
            menu.min_w(px(164.0))
                .item(PopupMenuItem::new("Copy text").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(raw_copy.clone()));
                }))
                .separator()
                .item(
                    PopupMenuItem::new(if show_raw {
                        "Show visual"
                    } else {
                        "View raw text"
                    })
                    .on_click(move |_, _, cx| {
                        toggle_handle.update(cx, |s, cx| {
                            s.show_raw = !s.show_raw;
                            cx.notify();
                        });
                    }),
                )
        });

        let trigger = action_icon(
            SharedString::from(format!("{}-tree-menu", self.copy_prefix)),
            KitIcon::Ellipsis,
            "Actions",
        )
        .bg(self.rush.raised.opacity(0.92))
        .border_1()
        .border_color(self.rush.hair)
        .shadow(self.rush.shadow_control())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
            menu_builder(menu, window, cx)
        })
        .on_open_change(move |open, _, cx| {
            let is_open = *open;
            open_handle.update(cx, |s, cx| {
                if s.menu_open != is_open {
                    s.menu_open = is_open;
                    cx.notify();
                }
            });
        });

        let body = if state.show_raw {
            render_mono_source(
                SharedString::from(format!("{}-tree-raw", self.element_id)),
                &self.raw,
                self.rush,
            )
        } else {
            let content = match &self.parsed {
                ParsedTree::OrgChart { roots, columns } => {
                    render_org_chart(&self.element_id, roots, columns, self.rush, cx)
                }
                ParsedTree::Indented(roots) => render_indented_tree(roots, self.rush, cx),
            };
            div()
                .w_full()
                .min_w_0()
                .p_4()
                .child(content)
                .into_any_element()
        };

        div()
            .id(SharedString::from(format!("{}-tree-card", self.element_id)))
            .relative()
            .w_full()
            .min_w_0()
            .rounded(RADIUS_LG)
            .bg(self.rush.surface)
            .border_1()
            .border_color(self.rush.border)
            .overflow_hidden()
            .on_hover(move |entered, _, cx| {
                let hovered = *entered;
                hover_handle.update(cx, |s, cx| {
                    if s.hovered != hovered {
                        s.hovered = hovered;
                        cx.notify();
                    }
                });
            })
            .child(body)
            .child(
                div()
                    .absolute()
                    .top_2()
                    .right_2()
                    .opacity(progress)
                    .when(progress <= 0.01 && !visible, |d| d.invisible())
                    .child(trigger),
            )
    }
}

fn match_roster_agent<'a>(agents: &'a [AgentSummary], title: &str) -> Option<&'a AgentSummary> {
    let needle = title.trim();
    if needle.is_empty() {
        return None;
    }
    agents.iter().find(|agent| {
        let (short_name, _) =
            split_bot_name_and_role(&agent.name, agent.team_role.as_deref(), agent.is_main());
        short_name.eq_ignore_ascii_case(needle)
            || agent.name.trim().eq_ignore_ascii_case(needle)
            || (!agent.slug.is_empty() && agent.slug.eq_ignore_ascii_case(needle))
    })
}

fn resolve_node_avatar(
    info: &TreeNodeInfo,
    show_default_dot: bool,
    rush: RushTheme,
    cx: &App,
) -> Option<AnyElement> {
    if let Some(agents) = cx.try_global::<RosterAgentsGlobal>()
        && let Some(agent) = match_roster_agent(&agents.0, &info.title)
    {
        return Some(render_bot_avatar(
            Some(agent),
            &agent.id,
            NODE_AVATAR_SIZE,
            cx,
        ));
    }
    if (info.emoji.as_deref() == Some("👑") || info.title.eq_ignore_ascii_case("you"))
        && crate::operator_avatar::current_operator_avatar(cx).is_some()
    {
        return Some(operator_avatar_sized(NODE_AVATAR_SIZE, rush, cx));
    }
    if let Some(emoji) = info.emoji.as_ref() {
        return Some(
            div()
                .size(px(NODE_AVATAR_SIZE))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(RADIUS_SM)
                .bg(rush.fill)
                .type_size(TYPE_MICRO)
                .child(emoji.clone())
                .into_any_element(),
        );
    }
    show_default_dot.then(|| {
        div()
            .size(px(6.0))
            .flex_shrink_0()
            .rounded(RADIUS_PILL)
            .bg(rush.border_strong)
            .into_any_element()
    })
}

fn render_org_node_card(
    info: &TreeNodeInfo,
    elevated: bool,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let avatar = resolve_node_avatar(info, false, rush, cx);
    h_flex()
        .items_center()
        .gap_2()
        .rounded(RADIUS_MD)
        .bg(if elevated { rush.item } else { rush.canvas })
        .border_1()
        .border_color(if elevated { rush.hair2 } else { rush.hair })
        .px_2p5()
        .py_1p5()
        .when_some(avatar, |row, av| row.child(av))
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rush.text)
                        .truncate()
                        .child(info.title.clone()),
                )
                .when_some(info.subtitle.clone(), |col, sub| {
                    col.child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .truncate()
                            .child(sub),
                    )
                }),
        )
        .into_any_element()
}

fn render_org_chart(
    element_id: &SharedString,
    roots: &[TreeNodeInfo],
    columns: &[OrgColumn],
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let mut root_stack = v_flex().w_full().items_center();
    for (ix, root) in roots.iter().enumerate() {
        if ix > 0 {
            root_stack = root_stack.child(div().w(px(1.0)).h(px(12.0)).bg(rush.border_strong));
        }
        root_stack = root_stack.child(render_org_node_card(root, true, rush, cx));
    }
    if !roots.is_empty() && !columns.is_empty() {
        root_stack = root_stack.child(div().w(px(1.0)).h(px(12.0)).bg(rush.border_strong));
    }

    let col_elements: Vec<AnyElement> = columns
        .iter()
        .enumerate()
        .map(|(col_ix, col)| {
            let show_left_bar = col_ix > 0;
            let show_right_bar = col_ix + 1 < columns.len();
            let top_branch = h_flex()
                .w_full()
                .h(px(12.0))
                .items_start()
                .child(
                    div()
                        .flex_1()
                        .h(px(1.0))
                        .when(show_left_bar, |d| d.bg(rush.border_strong)),
                )
                .child(div().w(px(1.0)).h_full().bg(rush.border_strong))
                .child(
                    div()
                        .flex_1()
                        .h(px(1.0))
                        .when(show_right_bar, |d| d.bg(rush.border_strong)),
                );

            v_flex()
                .flex_1()
                .min_w(px(164.0))
                .items_stretch()
                .gap_1p5()
                .child(top_branch)
                .when_some(col.heading.clone(), |stack, heading| {
                    stack.child(
                        div().w_full().flex().justify_center().child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .rounded(RADIUS_SM)
                                .bg(rush.fill)
                                .type_size(TYPE_EYEBROW)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text_muted)
                                .child(heading),
                        ),
                    )
                })
                .when_some(col.lead.as_ref(), |stack, lead| {
                    stack.child(render_org_node_card(lead, true, rush, cx))
                })
                .when(!col.members.is_empty(), |stack| {
                    stack.child(
                        v_flex()
                            .ml_3()
                            .pl_2p5()
                            .border_l_1()
                            .border_color(rush.border_strong)
                            .gap_1p5()
                            .children(col.members.iter().map(|member| {
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap_1p5()
                                    .child(div().w(px(8.0)).h(px(1.0)).bg(rush.border_strong))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(render_org_node_card(member, false, rush, cx)),
                                    )
                            })),
                    )
                })
                .into_any_element()
        })
        .collect();

    v_flex()
        .w_full()
        .min_w_0()
        .child(root_stack)
        .child(
            div()
                .id(SharedString::from(format!("{element_id}-org-scroll")))
                .w_full()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(
                    h_flex()
                        .min_w_full()
                        .items_start()
                        .gap_3()
                        .children(col_elements),
                ),
        )
        .into_any_element()
}

fn render_indented_node(
    node: &IndentedTreeNode,
    is_root: bool,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let avatar = resolve_node_avatar(&node.info, !is_root, rush, cx);
    let row = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .py(px(3.0))
        .when_some(avatar, |r, av| r.child(av))
        .child(
            div()
                .min_w_0()
                .truncate()
                .type_size(TYPE_SECONDARY)
                .font_weight(if is_root {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(rush.text)
                .child(node.info.title.clone()),
        )
        .when_some(node.info.subtitle.clone(), |r, sub| {
            r.child(truncating_tag(sub, TagTone::Neutral, &rush))
        });

    v_flex()
        .w_full()
        .min_w_0()
        .child(row)
        .when(!node.children.is_empty(), |col| {
            col.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .ml_2p5()
                    .pl_3()
                    .border_l_1()
                    .border_color(rush.border)
                    .gap_0p5()
                    .children(
                        node.children
                            .iter()
                            .map(|child| render_indented_node(child, false, rush, cx)),
                    ),
            )
        })
        .into_any_element()
}

fn render_indented_tree(roots: &[IndentedTreeNode], rush: RushTheme, cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .children(
            roots
                .iter()
                .map(|root| render_indented_node(root, true, rush, cx)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_column_org_chart_like_user_screenshot() {
        let raw = "\
               👑 ANH
            Founder & CEO
                 │
             🦕 ZULIUS
      Chief Operating Officer
                 │
     ┌───────────┼───────────┐
     │           │           │
  PRODUCT   ENGINEERING    QUALITY
     │           │           │
 🧠 Minh    🧱 Architect     │
Product Mgr Engineering Lead │
     │           │           ├─ 🔍 Reviewer
     ├─ 🎨 Mica  ├─ 🛠️ Builder  │  Code & Security
     │  Designer │  Backend  └─ 🧪 Vale
     ├─ 📣 Pip   └─ 💻 Kit      Product QA
     │  Marketing   Frontend
     └─ 📝 Linh
        Technical Writer";

        let parsed = try_parse_ascii_tree(raw).expect("should parse multi-column org chart");
        let ParsedTree::OrgChart { roots, columns } = parsed else {
            panic!("expected OrgChart variant");
        };

        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].title, "ANH");
        assert_eq!(roots[0].subtitle.as_deref(), Some("Founder & CEO"));
        assert_eq!(roots[1].title, "ZULIUS");
        assert_eq!(
            roots[1].subtitle.as_deref(),
            Some("Chief Operating Officer")
        );

        assert_eq!(columns.len(), 3);
        assert_eq!(columns[0].heading.as_deref(), Some("PRODUCT"));
        assert_eq!(
            columns[0].lead.as_ref().map(|l| l.title.as_str()),
            Some("Minh")
        );
        assert_eq!(
            columns[0].lead.as_ref().and_then(|l| l.subtitle.as_deref()),
            Some("Product Mgr")
        );
        assert_eq!(columns[0].members.len(), 3);
        assert_eq!(columns[0].members[0].title, "Mica");
        assert_eq!(columns[0].members[0].subtitle.as_deref(), Some("Designer"));
        assert_eq!(columns[0].members[1].title, "Pip");
        assert_eq!(columns[0].members[1].subtitle.as_deref(), Some("Marketing"));
        assert_eq!(columns[0].members[2].title, "Linh");
        assert_eq!(
            columns[0].members[2].subtitle.as_deref(),
            Some("Technical Writer")
        );

        assert_eq!(columns[1].heading.as_deref(), Some("ENGINEERING"));
        assert_eq!(
            columns[1].lead.as_ref().map(|l| l.title.as_str()),
            Some("Architect")
        );
        assert_eq!(
            columns[1].lead.as_ref().and_then(|l| l.subtitle.as_deref()),
            Some("Engineering Lead")
        );
        assert_eq!(columns[1].members.len(), 2);
        assert_eq!(columns[1].members[0].title, "Builder");
        assert_eq!(columns[1].members[0].subtitle.as_deref(), Some("Backend"));
        assert_eq!(columns[1].members[1].title, "Kit");
        assert_eq!(columns[1].members[1].subtitle.as_deref(), Some("Frontend"));

        assert_eq!(columns[2].heading.as_deref(), Some("QUALITY"));
        assert!(columns[2].lead.is_none());
        assert_eq!(columns[2].members.len(), 2);
        assert_eq!(columns[2].members[0].title, "Reviewer");
        assert_eq!(
            columns[2].members[0].subtitle.as_deref(),
            Some("Code & Security")
        );
        assert_eq!(columns[2].members[1].title, "Vale");
        assert_eq!(
            columns[2].members[1].subtitle.as_deref(),
            Some("Product QA")
        );
    }

    #[test]
    fn parses_indented_box_drawing_org_tree() {
        let raw = "\
👑 Anh — Founder & CEO
└── 🦕 Zulius — Điều hành & Delivery
    ├── Product
    │   └── Minh — Product Manager
    │       ├── Mica — Product Designer
    │       ├── Pip — Product Marketing
    │       └── Linh — Technical Writer
    ├── Engineering
    │   └── Architect — Engineering Lead
    │       ├── Builder — Backend & Platform
    │       └── Kit — Frontend Engineer
    └── Quality (độc lập)
        ├── Reviewer — Code & Security Review
        └── Vale — Product QA";

        let parsed = try_parse_ascii_tree(raw).expect("should parse indented tree");
        let ParsedTree::Indented(roots) = parsed else {
            panic!("expected Indented variant");
        };
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].info.title, "Anh");
        assert_eq!(roots[0].info.subtitle.as_deref(), Some("Founder & CEO"));
        assert_eq!(roots[0].children.len(), 1);
        assert_eq!(roots[0].children[0].info.title, "Zulius");
        assert_eq!(roots[0].children[0].children.len(), 3);
        assert_eq!(roots[0].children[0].children[0].info.title, "Product");
        assert_eq!(
            roots[0].children[0].children[0].children[0].children.len(),
            3
        );
    }

    #[test]
    fn parses_file_directory_tree() {
        let raw = "\
crates/desktop/src/
├── main.rs
└── views/
    ├── chat.rs
    └── board.rs";

        let parsed = try_parse_ascii_tree(raw).expect("should parse directory tree");
        let ParsedTree::Indented(roots) = parsed else {
            panic!("expected Indented variant");
        };
        assert_eq!(roots[0].info.title, "crates/desktop/src/");
        assert_eq!(roots[0].children.len(), 2);
        assert_eq!(roots[0].children[1].children.len(), 2);
    }

    #[test]
    fn ignores_plain_code_and_non_tree_text() {
        assert_eq!(
            try_parse_ascii_tree("fn main() {\n    println!(\"hello\");\n}"),
            None
        );
        assert_eq!(try_parse_ascii_tree("just one line\nwith no box"), None);
    }
}
