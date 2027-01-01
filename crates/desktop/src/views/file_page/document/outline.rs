//! The headings of a long document beside it: where the reader is, and a click to any other.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{Pixels, ScrollHandle, point};

use super::blocks::PageBlock;
use super::*;

const OUTLINE_WIDTH: f32 = 200.0;
/// The outline needs this much page beside it: a document always comes first.
const PAGE_MIN: f32 = 680.0;
/// Shorter documents are read without a map.
const HEADINGS_MIN: usize = 3;
/// How far under the page's top a heading comes to rest.
const REST: Pixels = px(24.0);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Heading {
    id: u64,
    /// 0 for the document's largest heading.
    depth: usize,
    text: String,
}

/// Where each heading was last drawn, from the top of the document.
#[derive(Clone, Default)]
pub(super) struct Places(Rc<RefCell<HashMap<u64, Pixels>>>);

/// The level of the heading a block is, or `None` for any other block.
pub(super) fn heading_level(markdown: &str) -> Option<usize> {
    let line = markdown.trim_start();
    let level = line.chars().take_while(|c| *c == '#').count();
    ((1..=6).contains(&level) && line[level..].starts_with([' ', '\t'])).then_some(level)
}

/// The words of the heading a block is, or `None` for any other block.
pub(super) fn heading(markdown: &str) -> Option<String> {
    heading_level(markdown)?;
    let line = markdown.trim_start().lines().next()?;
    Some(plain(line.trim_start_matches('#'))).filter(|text| !text.is_empty())
}

/// The space a heading keeps from what is above it, so it stands with its own section.
pub(super) fn space_above(markdown: &str) -> Pixels {
    match heading_level(markdown) {
        Some(1 | 2) => px(20.0),
        Some(_) => px(12.0),
        None => px(2.0),
    }
}

fn headings(blocks: &[PageBlock]) -> Vec<Heading> {
    let found: Vec<(u64, usize, String)> = blocks
        .iter()
        .filter_map(|block| {
            let level = heading_level(&block.markdown)?;
            Some((block.id, level, heading(&block.markdown)?))
        })
        .collect();
    let top = found.iter().map(|(_, level, _)| *level).min().unwrap_or(1);
    found
        .into_iter()
        .map(|(id, level, text)| Heading {
            id,
            depth: level - top,
            text,
        })
        .filter(|heading| heading.depth < 3)
        .collect()
}

/// A heading's words without the marks of bold, code and links.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text.trim().trim_end_matches('#').trim_end();
    while let Some(open) = rest.find('[') {
        let link = rest[open..].find("](").and_then(|middle| {
            let end = rest[open + middle..].find(')')?;
            Some((open + 1..open + middle, open + middle + end + 1))
        });
        let Some((words, end)) = link else { break };
        out.push_str(&rest[..open]);
        out.push_str(&rest[words]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out.replace(['*', '`'], "")
}

/// The heading being read: the last one at or above the top of the page.
fn current(headings: &[Heading], places: &HashMap<u64, Pixels>, scrolled: Pixels) -> Option<u64> {
    headings
        .iter()
        .take_while(|heading| {
            places
                .get(&heading.id)
                .is_some_and(|top| *top <= scrolled + REST + px(8.0))
        })
        .last()
        .or(headings.first())
        .map(|heading| heading.id)
}

/// Notes where a heading is drawn; a child of the heading's own block.
pub(super) fn heading_probe(id: u64, places: Places, scroll: ScrollHandle) -> impl IntoElement {
    gpui::canvas(
        move |area, _, _| {
            let top = area.top() - scroll.bounds().top() - scroll.offset().y;
            places.0.borrow_mut().insert(id, top);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

impl FilePage {
    /// The outline, or `None` where the document is short or the page has no room for it.
    pub(super) fn render_outline(
        &self,
        rush: RushTheme,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if width < PAGE_MIN + OUTLINE_WIDTH {
            return None;
        }
        let headings = headings(&self.document.page_blocks);
        if headings.len() < HEADINGS_MIN {
            return None;
        }
        let places = self.document.places.0.borrow();
        let here = current(&headings, &places, -self.document.rich_scroll.offset().y);
        let rows = headings.into_iter().map(|heading| {
            let is_here = here == Some(heading.id);
            div()
                .id(SharedString::from(format!("outline-{}", heading.id)))
                .py(px(3.0))
                .pl(px(10.0 + heading.depth as f32 * 12.0))
                .pr_2()
                .border_l_2()
                .border_color(if is_here { rush.accent } else { rush.hair })
                .cursor_pointer()
                .type_size(TYPE_MICRO)
                .text_color(if is_here { rush.text } else { rush.text_muted })
                .smooth()
                .hover_text(rush.text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let top = this.document.places.0.borrow().get(&heading.id).copied();
                    if let Some(top) = top {
                        this.document
                            .rich_scroll
                            .set_offset(point(px(0.0), (REST - top).min(px(0.0))));
                        cx.notify();
                    }
                }))
                .child(div().line_clamp(2).child(heading.text))
        });
        Some(
            v_flex()
                .id("document-outline")
                .w(px(OUTLINE_WIDTH))
                .flex_shrink_0()
                .h_full()
                .pt(px(40.0))
                .pb_4()
                .pl_5()
                .overflow_y_scroll()
                .children(rows)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(texts: &[&str]) -> Vec<PageBlock> {
        texts
            .iter()
            .enumerate()
            .map(|(id, text)| PageBlock {
                id: id as u64,
                markdown: (*text).to_owned(),
            })
            .collect()
    }

    #[test]
    fn outline_headings_strip_inline_markdown_and_normalize_depth() {
        let found = headings(&blocks(&[
            "## The **plan** ##",
            "Text with # inside",
            "### See [the `brief`](brief.md) first",
            "#hashtag",
        ]));
        let shown: Vec<_> = found.iter().map(|h| (h.depth, h.text.as_str())).collect();
        assert_eq!(shown, [(0, "The plan"), (1, "See the brief first")]);
    }

    #[test]
    fn outline_current_selects_last_heading_above_scroll_offset() {
        let found = headings(&blocks(&["# One", "# Two", "# Three"]));
        let places = HashMap::from([(0, px(20.0)), (1, px(400.0)), (2, px(900.0))]);
        assert_eq!(current(&found, &places, px(0.0)), Some(0));
        assert_eq!(current(&found, &places, px(380.0)), Some(1));
        assert_eq!(current(&found, &places, px(5000.0)), Some(2));
    }
}
