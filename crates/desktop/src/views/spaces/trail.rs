//! Where a folder or a file sits in My Space: the folders above it, each leading there, then
//! the open one as the page's title. The folder page and a file's page share it, so going into
//! a file only adds one step at the end.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{Icon, IconName, h_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{MY_SPACE, ROOT};
use crate::models::spaces::{file_name, parent_path};
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{RushTheme, TYPE_MICRO, TypeScale as _, action_icon, ghost_button};

/// Side padding of a trail link, so its hover fill has room. The page's header gives it back
/// to keep the trail's first letter on the page title's line.
pub(crate) const TRAIL_PAD_X: f32 = 6.0;
/// Folders shown between My Space and the title before the middle ones fold into a menu.
const SHOWN_FOLDERS: usize = 3;
/// A folder name past this width is cut, so the title keeps the room.
const FOLDER_MAX_WIDTH: f32 = 136.0;

/// The folders from the top down to `path`, itself included: (its path, its name).
pub(super) fn folders_to(path: &str) -> Vec<(String, String)> {
    let mut route = Vec::new();
    let mut at = path;
    while !at.is_empty() {
        route.push((at.to_owned(), file_name(at).to_owned()));
        at = parent_path(at);
    }
    route.reverse();
    route
}

/// The last step of a trail, what is open: told from the steps before it by its weight and
/// colour alone. One size for the whole row keeps every word on the same line, which two sizes
/// centred beside each other miss by a pixel.
pub(crate) fn open_step(name: String, rush: &RushTheme) -> gpui::Div {
    div()
        .type_size(TYPE_MICRO)
        .font_weight(gpui::FontWeight::MEDIUM)
        .min_w_0()
        .truncate()
        .text_color(rush.text)
        .child(name)
}

/// The trail to `title`, which sits in `folder`: My Space and the folders on the way lead
/// there through `go`. `compact` keeps only the closest folder, for a narrow page.
pub(crate) fn trail(
    folder: &str,
    title: AnyElement,
    compact: bool,
    rush: &RushTheme,
    go: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    let go = Rc::new(go);
    let step = |id: (&'static str, usize), path: &str, name: String| {
        let (go, path) = (go.clone(), path.to_owned());
        ghost_button(id)
            .px(px(TRAIL_PAD_X))
            .max_w(px(FOLDER_MAX_WIDTH))
            .min_w_0()
            .child(div().min_w_0().truncate().child(name))
            .on_click(move |_, window, cx| go(&path, window, cx))
            .into_any_element()
    };
    let mut route = vec![(ROOT.to_owned(), MY_SPACE.to_owned())];
    route.extend(folders_to(folder));
    let last = route.len() - 1;
    // My Space and the closest folder always show; the ones between them fold first.
    let folded = if compact {
        0..last
    } else if route.len() > SHOWN_FOLDERS + 1 {
        1..last
    } else {
        0..0
    };
    let mut steps = Vec::new();
    for (ix, (path, name)) in route.iter().enumerate() {
        if folded.contains(&ix) {
            if ix == folded.start {
                let (go, hidden) = (go.clone(), route[folded.clone()].to_vec());
                steps.push(
                    action_icon("trail-more", KitIcon::Ellipsis, "Parent folders")
                        .dropdown_menu(move |menu, _, _| {
                            hidden.iter().fold(menu, |menu, (path, name)| {
                                let (go, path) = (go.clone(), path.clone());
                                menu.item(
                                    MenuItem::new(name.clone())
                                        .on_click(move |_, window, cx| go(&path, window, cx)),
                                )
                            })
                        })
                        .into_any_element(),
                );
            }
            continue;
        }
        steps.push(step(("trail-step", ix), path, name.clone()));
    }
    steps.push(title);
    let mut row = h_flex().min_w_0().items_center().gap_0p5();
    for (ix, step) in steps.into_iter().enumerate() {
        if ix > 0 {
            row = row.child(
                Icon::new(IconName::ChevronRight)
                    .size(crate::theme::ICON_SM)
                    .flex_shrink_0()
                    .text_color(rush.text_subtle),
            );
        }
        row = row.child(step);
    }
    crate::theme::toolbar_navigation(row, rush)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: the top folder is missing, the order is reversed, or a step leads to its
    // own name instead of its whole path.
    #[test]
    fn each_step_leads_to_its_whole_path_from_the_top_down() {
        assert_eq!(
            folders_to("Work/2027/Plans"),
            [
                ("Work".to_owned(), "Work".to_owned()),
                ("Work/2027".to_owned(), "2027".to_owned()),
                ("Work/2027/Plans".to_owned(), "Plans".to_owned()),
            ]
        );
        assert!(folders_to("").is_empty());
    }
}
