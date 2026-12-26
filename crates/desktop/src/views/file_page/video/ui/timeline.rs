use super::*;
use gpui::{Bounds, ImageSource, ObjectFit, Pixels, StyledImage as _, img, point, size};

/// Seek in output frames even while looking at a zoomed, scrolled interval. `left` is where the
/// visible part of the timeline starts in the window, past the app's own sidebar.
fn frame_at(x: Pixels, offset: Pixels, left: Pixels, span: f32, total: u64) -> (f32, u64) {
    let portion = (f32::from(x - left - offset) / span).clamp(0., 1.);
    let frame = ((total as f64 * portion as f64) as u64).min(total.saturating_sub(1));
    (portion, frame)
}

/// A lane of titles, pictures or captions over the clips.
const LAYER_HEIGHT: f32 = 22.;

// The ruler, waveforms and thumbnails move together. Keep the playhead
// and pointer handlers outside their cached paint so every tick stays live.
pub(super) struct Tracks {
    page: WeakEntity<FilePage>,
    span: f32,
}

impl Tracks {
    pub(super) fn new(page: &Entity<FilePage>, cx: &mut Context<FilePage>) -> Entity<Self> {
        cx.new(|cx| {
            cx.observe(page, |_, _, cx| cx.notify()).detach();
            Self {
                page: page.downgrade(),
                span: 0.,
            }
        })
    }
}

impl Render for Tracks {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(page) = self.page.upgrade() else {
            return div().into_any_element();
        };
        let page = page.read(cx);
        let Some(p) = &page.video.project else {
            return div().into_any_element();
        };
        page.video_tracks(
            p,
            *cx.rush_theme(),
            self.span,
            window.viewport_size().height < px(650.),
        )
    }
}

impl FilePage {
    pub(super) fn video_timeline(
        &self,
        p: &Project,
        rush: RushTheme,
        width: f32,
        padding: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let at = self.video.position;
        let selected = self.video.selected();
        let index = selected.unwrap_or_default();
        let total = p.frames();
        let frames = total.max(1);
        let can_split = p.clip_start(index).is_ok_and(|start| start < at);
        let fraction = |frame| relative(frame as f32 / frames as f32);
        let viewport = (width - 2. * f32::from(padding)).max(1.);
        let zoom = self.video.zoom;
        let span = viewport * (1u32 << zoom) as f32;
        let short = window.viewport_size().height < px(650.);
        let tracks = match &self.video.panels {
            Some(panels) if !window.is_a11y_active() && self.cursors.cursors.is_empty() => {
                panels.tracks.update(cx, |tracks, _| tracks.span = span);
                let layers = usize::from(!p.titles.is_empty() || !p.overlays.is_empty())
                    + usize::from(!p.captions.is_empty());
                let gap = window.rem_size() * 0.25;
                let height = px(30. + if short { 56. } else { 80. })
                    + gap
                    + (px(LAYER_HEIGHT) + gap) * layers as f32;
                panels
                    .tracks
                    .clone()
                    .cached(StyleRefinement::default().w(px(span)).h(height))
                    .into_any_element()
            }
            _ => self.video_tracks(p, rush, span, short),
        };
        // Continue following the pointer above and below the lanes. Only a press
        // on this timeline starts a drag, and a lost mouse-up settles the last frame.
        let dragging = self.video.dragging.is_some();
        let follow = cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
            if this.video.dragging.is_some() {
                if event.dragging() {
                    this.drag_playhead(event.position.x, span, total, cx);
                } else {
                    this.seek_video(this.video.position, cx);
                }
            }
        });
        let lanes = v_flex()
            .id("video-lanes")
            .w(px(span))
            .flex_shrink_0()
            .relative()
            .cursor_pointer()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.video.pause_playback();
                    this.drag_playhead(e.position.x, span, total, cx);
                }),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                    this.release_playhead(e.position.x, span, total, cx)
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                    this.release_playhead(e.position.x, span, total, cx)
                }),
            )
            .child(tracks)
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(
                            move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                                if phase.capture() && (dragging || event.dragging()) {
                                    follow(event, window, cx);
                                }
                            },
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(
                        self.video
                            .dragging
                            .map(relative)
                            .unwrap_or_else(|| fraction(at)),
                    )
                    .top(px(16.))
                    .bottom_0()
                    .child(
                        div()
                            .absolute()
                            .left(px(-1.))
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(rush.accent),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(-6.))
                            .top_0()
                            .w(px(12.))
                            .h(px(14.))
                            .rounded_t(px(3.))
                            .rounded_b(px(6.))
                            .bg(rush.accent)
                            .border_1()
                            .border_color(rush.surface),
                    ),
            );
        v_flex()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rush.hair)
            .px(padding)
            .pb_3()
            .gap_1()
            .child(
                h_flex()
                    .h(px(38.))
                    .gap_2()
                    .child(section_heading(div()).child("Timeline"))
                    .child(
                        self.edit_button("split-video", "Split", Edit::Split { at }, cx)
                            .disabled(!can_split)
                            .tooltip("Split at playhead  ⌘B"),
                    )
                    .child(
                        action_icon("video-left", KitIcon::ArrowLeft, "Move clip earlier")
                            .disabled(index == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_video(
                                    Edit::Move {
                                        from: index,
                                        to: index.saturating_sub(1),
                                    },
                                    cx,
                                )
                            })),
                    )
                    .child(
                        action_icon("video-right", KitIcon::ArrowRight, "Move clip later")
                            .disabled(index + 1 >= p.clips.len())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_video(
                                    Edit::Move {
                                        from: index,
                                        to: index + 1,
                                    },
                                    cx,
                                )
                            })),
                    )
                    .child(
                        action_icon("video-remove", KitIcon::Trash, "Remove clip and close gap")
                            .disabled(selected.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_video(Edit::Remove { index }, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        action_icon("video-zoom-out", KitIcon::Minus, "Zoom out")
                            .disabled(zoom == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_zoom(zoom.saturating_sub(1), viewport, cx)
                            })),
                    )
                    .child(
                        ghost_button("video-zoom-fit")
                            .label(if zoom == 0 {
                                "Fit".to_owned()
                            } else {
                                format!("{}×", 1 << zoom)
                            })
                            .tooltip("Fit timeline")
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set_zoom(0, viewport, cx)),
                            ),
                    )
                    .child(
                        action_icon("video-zoom-in", KitIcon::Plus, "Zoom in")
                            .disabled(zoom >= 4 || total == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_zoom((zoom + 1).min(4), viewport, cx)
                            })),
                    )
                    .child(div().mx_1().w(px(1.)).h(px(16.)).bg(rush.hair))
                    .when_some(
                        crate::theme::meta_row(
                            [
                                format!(
                                    "{} {}",
                                    p.clips.len(),
                                    if p.clips.len() == 1 { "clip" } else { "clips" }
                                ),
                                format!(
                                    "{} {}",
                                    p.captions.len(),
                                    if p.captions.len() == 1 {
                                        "caption"
                                    } else {
                                        "captions"
                                    }
                                ),
                            ],
                            &rush,
                        ),
                        |row, meta| row.child(meta),
                    ),
            )
            .child(
                div()
                    .id("video-scroll")
                    .w_full()
                    .track_scroll(&self.video.scroll)
                    .overflow_x_scroll()
                    .child(lanes),
            )
            .into_any_element()
    }

    fn video_tracks(&self, p: &Project, rush: RushTheme, span: f32, short: bool) -> AnyElement {
        let total = p.frames();
        let frames = total.max(1);
        let selected = self.video.selected();
        let fraction = |frame| relative(frame as f32 / frames as f32);
        let mut position = 0;
        let divisions = ((span / 125.) as u64).max(2).min(frames);
        let mut lanes = v_flex().w(px(span)).gap_1().child(
            div()
                .h(px(30.))
                .relative()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .font_family(MONO_FONT_FAMILY)
                .children((0..divisions).map(|step| {
                    let start = step as f32 / divisions as f32;
                    div()
                        .absolute()
                        .left(relative(start))
                        .h_full()
                        .pl_1()
                        .child(time(total.saturating_mul(step) / divisions))
                }))
                .child(
                    gpui::canvas(
                        |_, _, _| (),
                        move |b, _, window, _| {
                            let count = divisions * 5;
                            for tick in 0..=count {
                                let height = if tick % 5 == 0 { 7. } else { 3. };
                                let x = b.left() + b.size.width * (tick as f32 / count as f32);
                                window.paint_quad(gpui::fill(
                                    Bounds::new(
                                        point(x, b.bottom() - px(height)),
                                        size(px(1.), px(height)),
                                    ),
                                    rush.border_strong,
                                ));
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                ),
        );
        // Pictures, titles and captions keep one colour each, so a lane reads without its words.
        let layer =
            |start: u64, end: u64, label: String, color: gpui::Hsla, mark: Option<AnyElement>| {
                div()
                    .absolute()
                    .left(fraction(start))
                    .w(fraction(end - start))
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(RADIUS_SM)
                    .bg(color.opacity(0.20))
                    .text_color(rush.text)
                    .px(px(6.))
                    .child(div().min_w_0().truncate().child(label))
                    .children(mark)
            };
        if !p.titles.is_empty() || !p.overlays.is_empty() {
            lanes = lanes.child(
                div()
                    .relative()
                    .h(px(LAYER_HEIGHT))
                    .children(p.overlays.iter().enumerate().map(|(i, o)| {
                        layer(
                            o.start,
                            o.end,
                            file_name(&o.path).to_owned(),
                            rush.series.magenta,
                            self.mark(changes::picture(i), "Pictures"),
                        )
                    }))
                    .children(p.titles.iter().enumerate().map(|(i, t)| {
                        let mark = self.mark(changes::title(i), "Titles");
                        layer(t.start, t.end, t.text.clone(), rush.series.indigo, mark)
                    })),
            );
        }
        if !p.captions.is_empty() {
            lanes = lanes.child(div().relative().h(px(LAYER_HEIGHT)).children(
                p.captions.iter().enumerate().map(|(i, c)| {
                    let mark = self.mark(changes::caption(i), "Captions");
                    layer(c.start, c.end, c.text.clone(), rush.series.green, mark)
                }),
            ));
        }
        let lane_height = if short { 56. } else { 80. };
        let clip_track = div()
            .relative()
            .h(px(lane_height))
            .bg(rush.sunken)
            .rounded(RADIUS_SM)
            .children(p.clips.iter().enumerate().map(|(i, c)| {
                let start = position;
                position += c.frames;
                let selected = Some(i) == selected;
                let pixels = span * c.frames as f32 / frames as f32;
                let strip = self.video.media.strip(&c.path);
                let first = c.source_us as f64 / c.source_duration_us as f64;
                let portion =
                    (c.frames as f64 / 30. * c.speed * 1_000_000.) / c.source_duration_us as f64;
                let muted = c.volume == 0.;
                let mut cell = v_flex()
                    .absolute()
                    .left(fraction(start))
                    .w(fraction(c.frames))
                    .h_full()
                    .border_2()
                    .overflow_hidden()
                    .rounded(RADIUS_SM)
                    .bg(if selected {
                        rush.accent_surface
                    } else {
                        rush.item
                    })
                    .border_color(if selected { rush.accent } else { rush.item })
                    .child(
                        h_flex()
                            .h(px(20.))
                            .px_2()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(file_name(&c.path).to_owned()),
                            )
                            .when(pixels > 160., |row| {
                                row.child(
                                    h_flex()
                                        .gap_2()
                                        .text_color(rush.text_muted)
                                        .child(format!("{}×", c.speed))
                                        .child(format!("{:.2} s", c.frames as f64 / 30.)),
                                )
                            }),
                    );
                if let Some(strip) = strip {
                    let count = (pixels / 70.).ceil().clamp(1., 64.) as usize;
                    cell = cell.child(h_flex().flex_1().min_h_0().overflow_hidden().children(
                        (0..count).filter_map(|n| {
                            let portion = first + (n as f64 + 0.5) / count as f64 * portion;
                            let index = ((strip.pictures.len() as f64 * portion) as usize)
                                .min(strip.pictures.len().saturating_sub(1));
                            let picture = strip.pictures.get(index)?;
                            Some(
                                div().flex_1().min_w_0().h_full().overflow_hidden().child(
                                    img(ImageSource::Render(picture.clone()))
                                        .object_fit(ObjectFit::Cover)
                                        .size_full(),
                                ),
                            )
                        }),
                    ));
                    if !strip.peaks.is_empty() {
                        let peaks = strip.peaks.clone();
                        cell = cell.child(
                            gpui::canvas(
                                |_, _, _| (),
                                move |b, _, window, _| {
                                    let bars = (f32::from(b.size.width) / 3.) as usize;
                                    // A zoomed clip can have thousands of bars outside the viewport.
                                    let visible = window.content_mask().bounds;
                                    let start =
                                        (f32::from(visible.left() - b.left()) / 3.) as usize;
                                    let end = (f32::from(visible.right() - b.left()) / 3.).ceil()
                                        as usize;
                                    for n in start..end.min(bars) {
                                        let sample =
                                            first + (n as f64 + 0.5) / bars as f64 * portion;
                                        let index = (sample * peaks.len() as f64) as usize;
                                        let peak = peaks[index.min(peaks.len() - 1)];
                                        let height = if muted {
                                            px(1.)
                                        } else {
                                            (b.size.height * peak).max(px(1.))
                                        };
                                        let origin = point(
                                            b.left() + px(3. * n as f32),
                                            b.top() + (b.size.height - height) / 2.,
                                        );
                                        window.paint_quad(gpui::fill(
                                            Bounds::new(origin, size(px(2.), height)),
                                            if muted || !selected {
                                                rush.text_subtle
                                            } else {
                                                rush.accent
                                            },
                                        ));
                                    }
                                },
                            )
                            .h(px(if short { 10. } else { 18. }))
                            .w_full()
                            .flex_shrink_0(),
                        );
                    }
                }
                cell.children(self.mark(changes::clip(i), format!("Clip {}", i + 1)))
            }));
        lanes.child(clip_track).into_any_element()
    }

    fn drag_playhead(&mut self, x: Pixels, span: f32, total: u64, cx: &mut Context<Self>) {
        let v = &mut self.video;
        let (portion, frame) = frame_at(
            x,
            v.scroll.offset().x,
            v.scroll.bounds().left(),
            span,
            total,
        );
        // At high zoom the pointer can move dozens of pixels within one frame.
        // Only the indicator needs to move until the pointer reaches another frame.
        v.dragging = Some(portion);
        v.picked = true;
        if frame != v.position {
            v.position = frame;
            v.leave_window();
            v.retouch.settle();
            if v.proxy.is_none() {
                // At most one composite in flight while dragging a cold timeline.
                if v.frame_request.is_none() {
                    self.request_video_frame(cx);
                }
            } else {
                v.player.scrub(frame);
                v.player.free(cx);
                self.tick_video(cx);
            }
        }
        cx.notify();
    }

    fn release_playhead(&mut self, x: Pixels, span: f32, total: u64, cx: &mut Context<Self>) {
        if self.video.dragging.take().is_some() {
            let scroll = &self.video.scroll;
            let (_, frame) = frame_at(x, scroll.offset().x, scroll.bounds().left(), span, total);
            self.seek_video(frame, cx);
        }
    }

    fn set_zoom(&mut self, zoom: u8, width: f32, cx: &mut Context<Self>) {
        self.video.zoom = zoom;
        let frames = self.video.project.as_ref().map_or(1, |p| p.frames().max(1));
        let span = width * (1u32 << zoom) as f32;
        let center = span * (self.video.position as f32 / frames as f32);
        let start = (center - width / 2.).clamp(0., span - width);
        self.video.scroll.set_offset(point(-px(start), px(0.)));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoomed_seek_uses_scroll_position_and_stays_inside_the_clip() {
        assert_eq!(
            frame_at(px(124.), px(-400.), px(24.), 1000., 300),
            (0.5, 150)
        );
        assert_eq!(frame_at(px(10.), px(0.), px(24.), 1000., 300), (0., 0));
        assert_eq!(frame_at(px(1100.), px(0.), px(24.), 1000., 300), (1., 299));
    }

    #[test]
    fn playhead_moves_between_frames_at_high_zoom() {
        let at = |x| frame_at(px(x), px(-512.), px(24.), 8192., 64);
        let (start, frame) = at(24.);
        let (moved, same_frame) = at(120.);
        assert_eq!(frame, same_frame);
        assert_eq!((moved - start) * 8192., 96.);
        assert_eq!(at(152.).1, frame + 1);
    }
}
