//! Ownership at the Objective-C boundary. No GPUI handle leaves the main thread.
use std::{
    ffi::{CString, c_char, c_void},
    path::Path,
    ptr::NonNull,
    sync::{Arc, Mutex, Weak},
};

use gpui::{App, NativeView, Window};

use super::super::{Shown, shown, source};

type Handle = *mut c_void;

unsafe extern "C" {
    fn rd_video_priority(presenting: bool);
    fn rd_view_new() -> Handle;
    fn rd_view_drop(view: Handle);
    fn rd_present(view: Handle, picture: Handle, deadline: f64, restart: bool) -> bool;
    fn CACurrentMediaTime() -> f64;
    fn rd_source_new(path: *const c_char, spec: *const source::Spec, frame: u64) -> Handle;
    fn rd_source_next(reader: Handle) -> Handle;
    fn rd_source_cancel(reader: Handle);
    fn rd_source_drop(reader: Handle);
    fn rd_source_overlay(reader: Handle, path: *const c_char, first: u64, end: u64) -> bool;
    fn rd_reader_new(path: *const c_char, frame: u64) -> Handle;
    fn rd_next(reader: Handle) -> Handle;
    fn rd_reader_cancel(reader: Handle);
    fn rd_reader_drop(reader: Handle);
    fn CVPixelBufferGetDataSize(buffer: Handle) -> usize;
    fn rd_frame_drop(picture: Handle);
    fn rd_light(picture: Handle, out: *mut u8) -> bool;
    fn rd_copy(picture: Handle, width: u32, height: u32, out: *mut u8) -> bool;
}

pub(in crate::views::file_page::playback) fn priority(presenting: bool) {
    // SAFETY: Only called on our dedicated playback threads.
    unsafe { rd_video_priority(presenting) }
}

struct Surface(NonNull<c_void>);

// SAFETY: Only sample submission crosses threads, serialized by the mutex.
// AppKit attachment and final release both run on the main queue.
unsafe impl Send for Surface {}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: Balances the single retained view returned by rd_view_new.
        unsafe { rd_view_drop(self.0.as_ptr()) }
    }
}

#[derive(Clone)]
pub(in crate::views::file_page::playback) struct Display(Arc<Mutex<Surface>>);

impl Display {
    pub(in crate::views::file_page::playback) fn new(
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(Self, NativeView)> {
        objc2::MainThreadMarker::new()?;
        raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
        // SAFETY: Created on the UI thread, unattached, and retained through attachment.
        let surface = Surface(NonNull::new(unsafe { rd_view_new() })?);
        // SAFETY: rd_view_new returned a retained RDVideoView (an NSView) with
        // no superview. GPUI retains it and owns its hierarchy and layout.
        // Display only submits video samples to its renderer.
        let view = unsafe { NativeView::new(surface.0, window, cx) }.ok()?;
        Some((Self(Arc::new(Mutex::new(surface))), view))
    }

    pub(super) fn present(
        &self,
        pixel: &Pixel,
        deadline: f64,
        restart: bool,
        active: impl FnOnce() -> bool,
    ) -> bool {
        // Treat an interrupted submission like any other renderer failure.
        let Ok(view) = self.0.lock() else {
            return false;
        };
        // SAFETY: Both handles stay live during submission. The renderer retains
        // queued buffers until presentation. Discard retired streams after locking.
        !active() || unsafe { rd_present(view.0.as_ptr(), pixel.0.as_ptr(), deadline, restart) }
    }
}

pub(super) struct Reader {
    cancellation: Arc<Cancellation>,
}

pub(super) struct Cancellation(ReaderHandle);

enum ReaderHandle {
    Preview(NonNull<c_void>),
    Source(NonNull<c_void>),
}

// SAFETY: The retained readers are not UI objects. The last Arc releases
// the reader via its matching drop function after all native calls return.
unsafe impl Send for Cancellation {}
// SAFETY: Reader::next needs exclusive access to the sole Reader. Shared
// handles can only cancel, which atomically sets _cancelled in both readers.
unsafe impl Sync for Cancellation {}

impl Reader {
    fn new(handle: ReaderHandle) -> Self {
        Self {
            cancellation: Arc::new(Cancellation(handle)),
        }
    }

    pub(super) fn open(path: &Path, at: u64) -> Option<Self> {
        let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        // SAFETY: The null-terminated path is copied before return.
        NonNull::new(unsafe { rd_reader_new(path.as_ptr(), at) })
            .map(|ptr| Self::new(ReaderHandle::Preview(ptr)))
    }

    pub(super) fn source(timeline: &source::Timeline, at: u64, asset: u64) -> Option<(Self, u64)> {
        let clip = timeline.clips.get(timeline.index(at))?;
        let mut spec = clip.spec;
        spec.cache_key = asset;
        // SAFETY: The reader copies the C string and repr(C) RDSourceSpec
        // before either can be dropped.
        let ptr = unsafe { rd_source_new(clip.file.as_ptr(), &spec, at - clip.first) };
        let ptr = NonNull::new(ptr)?;
        let reader = Self::new(ReaderHandle::Source(ptr));
        for layer in &timeline.layers {
            if layer.end <= at || layer.first >= clip.end {
                continue;
            }
            let first = layer.first.saturating_sub(clip.first);
            let end = layer.end.min(clip.end) - clip.first;
            // SAFETY: The reader is exclusively owned until all layers are
            // attached. The bridge copies the layer's C string into a URL.
            if !unsafe { rd_source_overlay(ptr.as_ptr(), layer.file.as_ptr(), first, end) } {
                return None;
            }
        }
        Some((reader, clip.end))
    }

    pub(super) fn cancellation(&self) -> Weak<Cancellation> {
        Arc::downgrade(&self.cancellation)
    }

    pub(super) fn next(&mut self) -> Option<Pixel> {
        // SAFETY: Called only by the single decoder worker. The returned buffer is retained.
        let pixel = unsafe {
            match self.cancellation.0 {
                ReaderHandle::Source(ptr) => rd_source_next(ptr.as_ptr()),
                ReaderHandle::Preview(ptr) => rd_next(ptr.as_ptr()),
            }
        };
        NonNull::new(pixel).map(Pixel)
    }
}

impl Cancellation {
    pub(super) fn cancel(&self) {
        // SAFETY: The atomic flag is independent of the decoder's state.
        unsafe {
            match self.0 {
                ReaderHandle::Source(ptr) => rd_source_cancel(ptr.as_ptr()),
                ReaderHandle::Preview(ptr) => rd_reader_cancel(ptr.as_ptr()),
            }
        }
    }
}

impl Drop for Cancellation {
    fn drop(&mut self) {
        // SAFETY: Balances rd_source_new or rd_reader_new on final Arc release.
        unsafe {
            match self.0 {
                ReaderHandle::Source(ptr) => rd_source_drop(ptr.as_ptr()),
                ReaderHandle::Preview(ptr) => rd_reader_drop(ptr.as_ptr()),
            }
        }
    }
}

pub(super) struct Pixel(NonNull<c_void>);

// SAFETY: Both native readers return retained CVPixelBuffers. A buffer
// remains leased until its final release, which may run on any thread.
unsafe impl Send for Pixel {}
// SAFETY: Published buffers are immutable. rd_light and rd_copy take a
// read-only base-address lock, and rd_present only queues the buffer.
unsafe impl Sync for Pixel {}

impl Pixel {
    pub(super) fn storage_bytes(&self) -> usize {
        // SAFETY: The Pixel retains its CVPixelBuffer throughout this query.
        unsafe { CVPixelBufferGetDataSize(self.0.as_ptr()) }
    }

    pub(super) fn light(&self) -> Option<Arc<gpui::RenderImage>> {
        let mut bytes = vec![0; 24 * 24 * 4];
        // SAFETY: rd_light fills a fixed 24 by 24 grid of BGRA samples.
        if !unsafe { rd_light(self.0.as_ptr(), bytes.as_mut_ptr()) } {
            return None;
        }
        let small = image::RgbaImage::from_raw(24, 24, bytes)?;
        Some(crate::models::media::picture::light_of_frame(
            &image::DynamicImage::ImageRgba8(small),
        ))
    }

    pub(super) fn snapshot(&self, (width, height): (u32, u32)) -> Option<Shown> {
        let len = width.checked_mul(4)?.checked_mul(height)?;
        let mut bytes = vec![0; len as usize];
        // SAFETY: rd_copy verifies the retained buffer's dimensions and BGRA
        // format. Its width * 4 fits uint32_t and all rows fit this private Vec.
        if !unsafe { rd_copy(self.0.as_ptr(), width, height, bytes.as_mut_ptr()) } {
            return None;
        }
        shown((width, height), bytes)
    }
}

impl Drop for Pixel {
    fn drop(&mut self) {
        // SAFETY: Releases the single owned buffer from rd_next or rd_source_next.
        unsafe { rd_frame_drop(self.0.as_ptr()) }
    }
}

// Translate the fixed playback origin once. Individual wakeup delays must
// never become part of the next presentation timestamp.
pub(in crate::views::file_page::playback) fn host_time(start: std::time::Instant) -> f64 {
    let now = std::time::Instant::now();
    // SAFETY: QuartzCore's monotonic host clock has no thread restrictions.
    let host = unsafe { CACurrentMediaTime() };
    host + start.saturating_duration_since(now).as_secs_f64()
        - now.saturating_duration_since(start).as_secs_f64()
}

/// Keep debug samples in the renderer's host clock domain.
pub(in crate::views::file_page::playback) fn trace(event: &str, number: u64, queue: usize) {
    if !cfg!(debug_assertions) {
        return;
    }
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ENABLED.get_or_init(|| std::env::var_os("RUSHDINO_VIDEO_TRACE").is_some()) {
        // SAFETY: QuartzCore's monotonic host clock has no thread restrictions.
        let now = unsafe { CACurrentMediaTime() };
        use std::io::Write as _;
        if matches!(event, "input" | "pause_input")
            && let Some(mtm) = objc2::MainThreadMarker::new()
            && let Some(e) = objc2_app_kit::NSApplication::sharedApplication(mtm).currentEvent()
        {
            let _ = writeln!(
                std::io::stderr(),
                "video.event {number} {:.6} {now:.6}",
                e.timestamp()
            );
        }
        let line = format!("video.{event} {number} {now:.6} {queue}\n");
        let _ = std::io::stderr().write_all(line.as_bytes());
    }
}
