//! The pointer and paused frame stay under GPUI control. During native playback
//! the compositor can advance the marker even if no timeline paint is scheduled.
use super::*;

impl FilePage {
    pub(super) fn playhead(&self, total: u64, rush: RushTheme) -> AnyElement {
        let v = &self.video;
        let portion = v
            .dragging
            .unwrap_or_else(|| v.position as f32 / total.max(1) as f32);
        #[cfg(target_os = "macos")]
        let motion = Motion::playing(self, total);
        gpui::canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                #[cfg(target_os = "macos")]
                if let Some(motion) = motion
                    && motion.paint(b, rush, window)
                {
                    return;
                }
                let x = b.left() + b.size.width * portion;
                window.paint_quad(gpui::fill(
                    Bounds::new(point(x - px(1.), b.top()), size(px(2.), b.size.height)),
                    rush.accent,
                ));
                window.paint_quad(gpui::quad(
                    Bounds::new(point(x - px(6.), b.top()), size(px(12.), px(14.))),
                    gpui::Corners {
                        top_left: px(3.),
                        top_right: px(3.),
                        bottom_left: px(6.),
                        bottom_right: px(6.),
                    },
                    rush.accent,
                    px(1.),
                    rush.surface,
                    Default::default(),
                ));
            },
        )
        .absolute()
        .left_0()
        .top(px(16.))
        .bottom_0()
        .w_full()
        .into_any_element()
    }
}

#[cfg(any(target_os = "macos", test))]
use crate::views::file_page::playback::FPS;

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Motion {
    start: f64,
    first: u64,
    last: u64,
    total: u64,
}

#[cfg(any(target_os = "macos", test))]
impl Motion {
    fn new(clock: (u64, f64), offset: u64, frames: u64, total: u64) -> Option<Self> {
        let (local, start) = clock;
        let first = offset.checked_add(local)?;
        let last = offset.saturating_add(frames).min(total).checked_sub(1)?;
        (first < last && start.is_finite() && start > 0.).then_some(Self {
            start,
            first,
            last,
            total,
        })
    }

    // Keep the full zoomed span for timing. Only the compositor's clip is
    // viewport-sized, so an offscreen head can enter without another UI tick.
    fn positions(self, b: Bounds<Pixels>, clip: Bounds<Pixels>) -> (f64, f64) {
        let x = f64::from(b.left() - clip.left());
        let step = f64::from(b.size.width) / self.total as f64;
        (x + step * self.first as f64, x + step * self.last as f64)
    }

    fn duration(self) -> f64 {
        (self.last - self.first) as f64 / FPS
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{ffi::c_void, ptr::NonNull};

    #[repr(C)]
    struct Layout {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        top: f64,
        from: f64,
        to: f64,
        start: f64,
        duration: f64,
        accent: gpui::Rgba,
        surface: gpui::Rgba,
    }

    unsafe extern "C" {
        fn rd_playhead_new(view: *mut c_void) -> *mut c_void;
        fn rd_playhead_show(layer: *mut c_void, layout: *const Layout);
        fn rd_playhead_drop(layer: *mut c_void);
    }

    struct Layer(NonNull<c_void>);

    impl Layer {
        fn new(window: &Window) -> Option<Self> {
            let RawWindowHandle::AppKit(handle) =
                HasWindowHandle::window_handle(window).ok()?.as_raw()
            else {
                return None;
            };
            // SAFETY: The GPUI view is live on the main thread for this call.
            NonNull::new(unsafe { rd_playhead_new(handle.ns_view.as_ptr()) }).map(Self)
        }
    }

    impl Drop for Layer {
        fn drop(&mut self) {
            // SAFETY: The paint state owns exactly one retained layer on the UI thread.
            unsafe { rd_playhead_drop(self.0.as_ptr()) }
        }
    }

    impl Motion {
        pub(super) fn playing(page: &FilePage, total: u64) -> Option<Self> {
            let v = &page.video;
            if v.dragging.is_some() || !v.player.is_playing() {
                return None;
            }
            // Early previews have a local clock. The full player has offset zero.
            let offset = v.player_frame()?.checked_sub(v.player.position())?;
            Self::new(v.player.playhead_clock()?, offset, v.player.frames(), total)
        }

        pub(super) fn paint(self, b: Bounds<Pixels>, rush: RushTheme, window: &mut Window) -> bool {
            let clip = b.intersect(&window.content_mask().bounds);
            if clip.is_empty() {
                return false;
            }
            let (from, to) = self.positions(b, clip);
            let layout = Layout {
                x: clip.left().into(),
                y: clip.top().into(),
                width: clip.size.width.into(),
                height: clip.size.height.into(),
                top: (b.top() - clip.top()).into(),
                from,
                to,
                start: self.start,
                duration: self.duration(),
                accent: rush.accent.into(),
                surface: rush.surface.into(),
            };
            // GPUI retains this state across cached paint and drops it on the
            // first frame without the moving marker (pause, seek, tab switch).
            window.with_global_id("video-playhead".into(), |id, window| {
                window.with_element_state(id, |state: Option<Option<Layer>>, window| {
                    let layer = state.flatten().or_else(|| Layer::new(window));
                    if let Some(layer) = &layer {
                        // SAFETY: Borrowed layout, retained layer, synchronous UI call.
                        unsafe { rd_playhead_show(layer.0.as_ptr(), &layout) }
                    }
                    (layer.is_some(), layer)
                })
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoomed_playhead_uses_the_unclipped_span_and_stops_on_the_last_frame() {
        let motion = Motion::new((30, 10.), 0, 120, 120).unwrap();
        let lane = Bounds::new(point(px(-576.), px(16.)), size(px(2400.), px(90.)));
        let clip = Bounds::new(point(px(24.), px(16.)), size(px(500.), px(90.)));
        assert_eq!(motion.positions(lane, clip), (0., 1780.));
        assert_eq!(motion.duration(), 89. / 30.);
    }

    #[test]
    fn early_piece_uses_project_coordinates_and_its_own_end() {
        let motion = Motion::new((3, 10.), 90, 60, 600).unwrap();
        assert_eq!((motion.start, motion.first, motion.last), (10., 93, 149));
        assert_eq!(motion.duration(), 56. / 30.);
    }

    #[test]
    fn stationary_or_invalid_clocks_fall_back_to_the_frame() {
        assert!(Motion::new((0, 10.), 0, 0, 0).is_none());
        assert!(Motion::new((59, 10.), 0, 60, 60).is_none());
        assert!(Motion::new((0, f64::NAN), 0, 60, 60).is_none());
    }
}
