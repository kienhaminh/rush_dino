//! A file linked in a reply, read only while its card is on screen.
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Window, div, px, relative,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::{
    models::{
        canvas::{FrameKind, LayerKind, markup, parse_frame},
        spaces::{
            FileBody, FileKind, MessageLink, canonical_space_id, file_name, file_stem, message_link,
        },
    },
    theme::{
        DOCUMENT_SERIF, ICON_LG, KeyboardStop as _, RADIUS_LG, RushTheme, TYPE_BODY, TYPE_EYEBROW,
        TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, TagTone, TypeScale as _, skeleton_text, tag,
    },
    views::{composer::path_icon, file_page::spawn_api, links},
};

fn artifact(href: &str) -> Option<(String, String)> {
    let MessageLink::SpaceFile { space_id, path } = message_link(href) else {
        return None;
    };
    if !FileKind::from_name(&path).opens_as_page() {
        return None;
    }
    Some((canonical_space_id(&space_id).to_owned(), path))
}

pub(super) fn artifact_link(href: &str) -> bool {
    artifact(href).is_some()
}

pub(super) fn card(id: SharedString, label: &str, href: &str) -> Option<AnyElement> {
    let (space, path) = artifact(href)?;
    let title = match label.trim() {
        "" => file_stem(&path),
        name if name == path || name == file_name(&path) || name == href => file_stem(&path),
        name => name,
    };
    Some(
        Artifact {
            id,
            title: title.to_owned(),
            href: href.to_owned(),
            space,
            path,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct Artifact {
    id: SharedString,
    title: String,
    href: String,
    space: String,
    path: String,
}

impl RenderOnce for Artifact {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if crate::views::file_page::is_artifact_window(window, cx) {
            let rush = *RushTheme::global(cx);
            return h_flex()
                .id(self.id)
                .w_full()
                .min_w_0()
                .p_3()
                .gap_2()
                .rounded(RADIUS_LG)
                .bg(rush.inset())
                .keyboard_stop()
                .cursor_pointer()
                .hover(move |s| s.bg(rush.tonal_hover))
                .focus_visible(move |s| s.bg(rush.tonal_hover))
                .child(
                    Icon::new(path_icon(&self.path))
                        .size(ICON_LG)
                        .text_color(rush.icon),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(short_name(file_name(&self.path))),
                )
                .on_click(move |_, _, cx| links::open_message_link(&self.href, cx))
                .into_any_element();
        }
        if let Some(media) =
            crate::views::file_page::InlineMedia::new(self.id.clone(), &self.title, &self.href)
        {
            return media.into_any_element();
        }
        let state = links::link_state(cx);
        let generation = state.as_ref().map(|s| s.read(cx).connection_generation);
        let key = SharedString::from(format!(
            "{}-{generation:?}-{}-{}",
            self.id, self.href, self.title
        ));
        window
            .use_keyed_state(key, cx, |window, cx| {
                cx.new(|cx| {
                    let mut row = Row {
                        item: self,
                        preview: None,
                        request: 0,
                        _activation: cx.observe_window_activation(
                            window,
                            |row: &mut Row, window, cx| {
                                if window.is_window_active() {
                                    row.refresh(cx);
                                }
                            },
                        ),
                    };
                    cx.on_release(|row: &mut Row, cx| row.clear_image(cx))
                        .detach();
                    row.refresh(cx);
                    row
                })
            })
            .read(cx)
            .clone()
            .into_any_element()
    }
}

struct Row {
    item: Artifact,
    preview: Option<Preview>,
    request: u64,
    _activation: gpui::Subscription,
}

impl Row {
    fn clear_image(&mut self, cx: &mut App) {
        if let Some(image) = self.preview.as_mut().and_then(|p| p.image.take()) {
            cx.drop_image(image, None);
        }
    }

    // Returning from the editor should refresh the mounted preview, even if the
    // message hasn't changed. Ignore a slower read from the previous activation.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        let Some(state) = links::link_state(cx) else {
            self.clear_image(cx);
            self.preview = Some(Preview::default());
            return;
        };
        let Some(api) = state.read(cx).api.clone() else {
            self.clear_image(cx);
            self.preview = Some(Preview::default());
            return;
        };
        let space = self.item.space.clone();
        let path = self.item.path.clone();
        let svg = cx.svg_renderer();
        spawn_api(
            &state,
            cx,
            async move {
                let kind = FileKind::from_name(&path);
                if matches!(kind, FileKind::Office | FileKind::Pdf)
                    && !workbook(&path)
                    && let Some((image, modified_at)) = api.artifact_cover(&space, &path).await
                {
                    let file = FileBody {
                        modified_at: Some(modified_at),
                        ..Default::default()
                    };
                    return Preview {
                        image: Some(image),
                        ..excerpt(&path, file)
                    };
                }
                if kind == FileKind::Image {
                    return Preview {
                        image: api.artifact_image(&space, &path, svg).await.ok(),
                        ..Preview::default()
                    };
                }
                if kind.holds_frames() {
                    let Ok(canvas) = api.space_canvas(&space, &path).await else {
                        return Preview::default();
                    };
                    let frames = canvas.pages.iter().flat_map(|p| &p.frames);
                    // Reuse the leading frame, without running HTML from a chat link.
                    if let Some(first) = frames.clone().next() {
                        match first.kind {
                            FrameKind::Svg => {
                                if let Ok(image) =
                                    api.artifact_image(&space, &first.path, svg).await
                                {
                                    return Preview {
                                        image: Some(image),
                                        ..Preview::default()
                                    };
                                }
                            }
                            FrameKind::Html => {
                                if let Ok(file) = api.artifact_text(&space, &first.path).await {
                                    let preview = excerpt(&first.path, file);
                                    if preview.heading.is_some() || !preview.body.is_empty() {
                                        return preview;
                                    }
                                }
                            }
                        }
                    }
                    let count = frames.clone().count();
                    let unit = if kind == FileKind::Slides {
                        "slide"
                    } else {
                        "frame"
                    };
                    return Preview {
                        section: Some(format!(
                            "{count} {unit}{}",
                            if count == 1 { "" } else { "s" }
                        )),
                        body: frames
                            .take(3)
                            .map(|f| file_stem(&f.path))
                            .collect::<Vec<_>>()
                            .join("\n"),
                        ..Preview::default()
                    };
                }
                api.artifact_text(&space, &path)
                    .await
                    .ok()
                    .map(|file| excerpt(&path, file))
                    .unwrap_or_default()
            },
            move |row, preview, cx| {
                if row.request == request {
                    row.clear_image(cx);
                    row.preview = Some(preview);
                }
            },
        );
    }
}

#[derive(Default)]
struct Preview {
    grid: Vec<Vec<String>>,
    image: Option<std::sync::Arc<gpui::RenderImage>>,
    heading: Option<String>,
    section: Option<String>,
    date: Option<String>,
    monospaced: bool,
    body: String,
    modified: Option<String>,
}

fn workbook(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("xlsx") || ext.eq_ignore_ascii_case("xls"))
}

// Read only the first sheet. The XLSX extractor prefixes each row with its
// spreadsheet coordinate. Legacy Excel files use plain rows from Quick Look.
fn workbook_rows(text: &str, indexed: bool) -> Vec<Vec<String>> {
    let mut lines = text.lines().peekable();
    if lines
        .peek()
        .is_some_and(|line| line.starts_with("--- Sheet "))
    {
        lines.next();
    }
    if indexed && lines.peek().is_some_and(|line| line.starts_with('\t')) {
        lines.next();
    }
    lines
        .take_while(|line| !line.is_empty() && !line.starts_with("--- Sheet "))
        .map_while(|line| {
            let mut cells = line.split('\t');
            if indexed {
                cells.next()?.parse::<u32>().ok()?;
            }
            Some(cells.take(8).map(str::to_owned).collect())
        })
        .take(6)
        .collect()
}

fn grid_preview(grid: &[Vec<String>], rush: &RushTheme) -> AnyElement {
    let (header, rows) = grid.split_first().expect("nonempty preview");
    let mut columns = crate::theme::table_columns(header, rows);
    // Spread short columns across the paper. Keep each measured minimum so
    // the shared table can shrink or scroll in a narrow conversation.
    let measured = columns
        .iter()
        .map(|column| f32::from(column.max))
        .sum::<f32>();
    let spare = (432. - measured).max(0.) / columns.len().max(1) as f32;
    for column in &mut columns {
        column.max += px(spare);
    }
    let cells = |row: &Vec<String>| {
        row.iter()
            .map(|value| div().truncate().child(value.clone()).into_any_element())
            .collect()
    };
    v_flex()
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .px_4()
        .pt_4()
        .child(
            crate::theme::data_table(
                "sheet-preview",
                &columns,
                cells(header),
                rows.iter().map(cells).collect(),
                rush,
            )
            .on(rush.canvas),
        )
        .into_any_element()
}

fn excerpt(path: &str, file: FileBody) -> Preview {
    let modified = file
        .modified_at
        .as_deref()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.with_timezone(&chrono::Local));
    let mut preview = Preview {
        date: modified.map(|at| at.format("%b %-d, %Y").to_string()),
        modified: modified.map(|at| at.format("%H:%M").to_string()),
        ..Preview::default()
    };
    let Some(text) = file.content else {
        return preview;
    };
    match FileKind::from_name(path) {
        FileKind::Song => {
            if let Ok(song) = crate::models::song::Song::parse(&text) {
                preview.heading = (!song.title.trim().is_empty()).then_some(song.title);
                preview.section = Some(format!("{} BPM   {}", song.tempo, song.meter));
                preview.body = song
                    .sections
                    .into_iter()
                    .take(3)
                    .map(|s| s.name)
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            return preview;
        }
        FileKind::Video => {
            if let Ok(project) = rushdino_video::Project::parse(&text) {
                preview.heading = (!project.title.trim().is_empty()).then_some(project.title);
                let count = project.clips.len();
                preview.section =
                    Some(format!("{count} clip{}", if count == 1 { "" } else { "s" }));
                preview.body = project
                    .captions
                    .into_iter()
                    .take(3)
                    .map(|c| c.text)
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            return preview;
        }
        _ => {}
    }
    // Bound parsing even when the linked file is a multi-megabyte spreadsheet.
    let text = &text[..text.floor_char_boundary(8192)];
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if workbook(path) {
        preview.grid = workbook_rows(text, ext == "xlsx");
        return preview;
    }
    if FileKind::from_name(path) == FileKind::Table {
        let sheet = crate::models::sheet::Sheet::read(text);
        preview.grid = sheet
            .rows()
            .take(6)
            .map(|row| row[..row.len().min(8)].to_vec())
            .collect();
        return preview;
    }
    let text = text.trim();
    let mut lines = Vec::new();
    match ext.as_str() {
        "md" | "markdown" | "mdx" | "docx" | "doc" | "odt" | "rtf" => {
            use markdown::mdast::Node;
            let (title, body) = crate::models::markdown::titled(text);
            preview.heading = title;
            if let Ok(Node::Root(root)) = markdown::to_mdast(body, &markdown::ParseOptions::gfm()) {
                for node in root.children.into_iter().take(8) {
                    let words = node.to_string();
                    if words.trim().is_empty() {
                        continue;
                    }
                    if let Node::Heading(h) = &node {
                        if !lines.is_empty() || preview.section.is_some() {
                            break;
                        }
                        if preview.heading.is_none() && h.depth == 1 {
                            preview.heading = Some(words);
                        } else {
                            preview.section = Some(words);
                        }
                    } else if let Node::Table(table) = &node {
                        for row in table.children.iter().take(4) {
                            if let Some(cells) = row.children() {
                                lines.push(
                                    cells
                                        .iter()
                                        .map(ToString::to_string)
                                        .collect::<Vec<_>>()
                                        .join("    "),
                                );
                            }
                        }
                        break;
                    } else {
                        preview.monospaced = matches!(node, Node::Code(_));
                        lines.push(words);
                        break;
                    }
                }
            }
        }
        "html" | "htm" | "svg" => {
            let kind = if ext == "svg" {
                FrameKind::Svg
            } else {
                FrameKind::Html
            };
            let frame = parse_frame(text, kind);
            let mut stack: Vec<_> = frame.layers.iter().rev().collect();
            while let Some(layer) = stack.pop() {
                stack.extend(layer.children.iter().rev());
                if layer.kind == LayerKind::Text
                    && let Some(line) = markup::text(text, kind, layer.node)
                {
                    if layer.tag == "h1" && preview.heading.is_none() {
                        preview.heading = Some(line);
                    } else {
                        lines.push(line);
                        if lines.len() == 6 {
                            break;
                        }
                    }
                }
            }
        }
        _ => {
            preview.monospaced = ext != "txt"
                && !matches!(FileKind::from_name(path), FileKind::Office | FileKind::Pdf);
            lines.push(text.to_owned());
        }
    }
    preview.body = lines.join("\n").chars().take(640).collect();
    preview
}

fn short_name(name: &str) -> String {
    let n = name.chars().count();
    if n <= 32 {
        return name.to_owned();
    }
    format!(
        "{}…{}",
        name.chars().take(18).collect::<String>(),
        name.chars().skip(n - 12).collect::<String>()
    )
}

impl Render for Row {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *RushTheme::global(cx);
        let href = self.item.href.clone();
        let preview = self.preview.as_ref();
        let heading = preview
            .and_then(|p| p.heading.as_ref())
            .unwrap_or(&self.item.title);
        let ext = self
            .item
            .path
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let height = match ext.as_str() {
            "ppt" | "pptx" => 342., // A 16:9 slide at the full width of the card.
            "csv" | "tsv" | "xls" | "xlsx" => 288.,
            _ => 326.,
        };
        let paper = v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .px(relative(0.12))
            .pt(px(30.))
            .gap_2()
            .text_color(rush.text)
            .child(
                div()
                    .font_family(DOCUMENT_SERIF)
                    .type_size(TYPE_TITLE)
                    .line_clamp(2)
                    .flex_none()
                    .child(heading.clone()),
            )
            .when_some(preview.and_then(|p| p.date.clone()), |page, date| {
                page.child(
                    h_flex().child(tag(date, TagTone::Neutral, &rush).type_size(TYPE_EYEBROW)),
                )
            })
            .when_some(preview.and_then(|p| p.section.clone()), |page, section| {
                page.child(
                    div()
                        .mt_3()
                        .font_family(DOCUMENT_SERIF)
                        .type_size(crate::theme::DOCUMENT_BODY)
                        .line_clamp(2)
                        .flex_none()
                        .child(section),
                )
            })
            .child(match preview {
                Some(p) => div()
                    .when(p.section.is_none(), |d| d.mt_3())
                    .when(p.monospaced, |d| {
                        d.font_family(crate::platform::fonts::MONO_FONT_FAMILY)
                    })
                    .prose_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .line_clamp(if p.section.is_some() { 3 } else { 5 })
                    .child(
                        if p.body.is_empty() && p.heading.is_none() && p.section.is_none() {
                            "Open the file to view its contents.".to_owned()
                        } else {
                            p.body.clone()
                        },
                    )
                    .into_any_element(),
                None => v_flex()
                    .mt_4()
                    .gap_2()
                    .child(skeleton_text("first", relative(0.95), TYPE_BODY, &rush, cx))
                    .child(skeleton_text("next", relative(0.72), TYPE_BODY, &rush, cx))
                    .into_any_element(),
            });
        let paper = match preview.and_then(|p| p.image.clone()) {
            Some(image) => gpui::img(image)
                .w_full()
                .flex_1()
                .min_h_0()
                .object_fit(gpui::ObjectFit::Contain)
                .into_any_element(),
            None => match preview.filter(|p| !p.grid.is_empty()) {
                Some(p) => grid_preview(&p.grid, &rush),
                None => paper.into_any_element(),
            },
        };
        let footer = h_flex()
            .w_full()
            .h(px(70.))
            .flex_none()
            .px_4()
            .gap_3()
            .border_t_1()
            .border_color(rush.hair)
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .type_size(TYPE_BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .text_color(rush.text)
                            .child(heading.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .min_w_0()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .when_some(preview.and_then(|p| p.modified.clone()), |row, at| {
                                row.child(div().flex_none().child(format!("Updated {at}")))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(short_name(file_name(&self.item.path))),
                            ),
                    ),
            )
            .child(
                Icon::new(KitIcon::Maximize)
                    .size(ICON_LG)
                    .text_color(rush.icon),
            );
        v_flex()
            .id(self.item.id.clone())
            .w_full()
            .max_w(px(482.))
            .h(px(height))
            .flex_none()
            .rounded(RADIUS_LG)
            .overflow_hidden()
            .bg(rush.canvas)
            .border_1()
            .border_color(rush.hair)
            .keyboard_stop()
            .focus_visible(move |s| s.border_color(rush.accent))
            .cursor_pointer()
            .hover(move |s| s.border_color(rush.border_strong).bg(rush.tonal))
            .on_click(move |_, _, cx| links::open_message_link(&href, cx))
            .child(paper)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_grids_keep_quoted_values_and_hide_extractor_metadata() {
        let csv = excerpt(
            "cost.csv",
            FileBody {
                content: Some("Item,Cost\n\"Café, sáng\",12000".into()),
                ..Default::default()
            },
        );
        assert_eq!(csv.grid[1], ["Café, sáng", "12000"]);
        let book = "--- Sheet \"Chi phí\" (1 of 2) ---\n\tA\tB\n1\tItem\tCost\n3\tTaxi\t24000\n[Formulas]\nB3 = A1\n\n--- Sheet \"B\" (2 of 2) ---";
        assert_eq!(
            workbook_rows(book, true),
            [["Item", "Cost"], ["Taxi", "24000"]]
        );
        assert_eq!(workbook_rows("A\tB\n1\t2", false), [["A", "B"], ["1", "2"]]);
    }

    #[test]
    fn artifact_link_accepts_supported_space_files_and_rejects_external_or_traversal() {
        for name in [
            "Review%20notes.MD",
            "page.htm",
            "table.csv",
            "photo.png",
            "map.svg",
            "deck.slides",
            "board.canvas",
            "theme.song",
            "cut.rdvideo",
            "movie.mp4",
            "voice.aif",
            "report.pdf",
            "Makefile",
            "index.tsx",
            "demo.rs",
        ] {
            assert!(artifact_link(&format!("rushdino://space/s/{name}")));
        }
        for link in [
            "https://example.com/x.md",
            "file:///tmp/a.md",
            "rushdino://space/s/..%2Fx.md",
            "rushdino://space/s/archive.zip",
        ] {
            assert!(!artifact_link(link));
        }
    }

    #[test]
    fn artifact_projects_show_their_content_instead_of_serialized_data() {
        let song = crate::models::song::Song::empty("Đà Nẵng");
        let film = rushdino_video::Project::new("Sơn Trà");
        for (path, text, title) in [
            ("a.song", song.to_text(), "Đà Nẵng"),
            (
                "b.rdvideo",
                serde_json::to_string(&film).unwrap(),
                "Sơn Trà",
            ),
        ] {
            let preview = excerpt(
                path,
                FileBody {
                    content: Some(text),
                    ..Default::default()
                },
            );
            assert_eq!(preview.heading.as_deref(), Some(title));
            assert!(preview.section.is_some());
            assert!(!preview.body.contains("rushdino."));
        }
    }

    #[test]
    fn preview_uses_the_document_heading_once_and_keeps_unicode() {
        let preview = excerpt(
            "a.md",
            FileBody {
                content: Some("# **Kế hoạch**\n\nBản [nháp](https://example.com)".into()),
                modified_at: Some("2026-11-01T08:05:30.000000000Z".into()),
                ..Default::default()
            },
        );
        assert_eq!(preview.heading.as_deref(), Some("Kế hoạch"));
        assert_eq!(preview.body, "Bản nháp");
        assert!(preview.modified.is_some());
        assert!(short_name(&format!("{}.md", "Đ".repeat(40))).ends_with(".md"));
    }

    #[test]
    fn document_preview_keeps_the_opening_section_and_hides_metadata_syntax() {
        let preview = excerpt(
            "a.md",
            FileBody {
                content: Some(
                    "---\ntitle: Lịch trình\n---\n## Ngày một\n\nĐà Nẵng\n\n## Ngày hai\n\nHội An"
                        .into(),
                ),
                ..Default::default()
            },
        );
        assert_eq!(preview.heading.as_deref(), Some("Lịch trình"));
        assert_eq!(preview.section.as_deref(), Some("Ngày một"));
        assert_eq!(preview.body, "Đà Nẵng");
    }

    #[test]
    fn page_preview_omits_scripts_and_styles() {
        let preview = excerpt("a.html", FileBody {
            content: Some("<body><h1>Plan</h1><style>p{}</style><p>First</p><script>never()</script></body>".into()),
            ..Default::default()
        });
        assert_eq!(preview.heading.as_deref(), Some("Plan"));
        assert_eq!(preview.body, "First");
    }
}
