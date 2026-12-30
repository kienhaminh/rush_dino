use anyhow::{Result, ensure};
use bytes::Bytes;
use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};
use tokio::sync::mpsc;

unsafe extern "C" {
    fn rd_live_start(
        window: u32,
        pid: i32,
        ctx: *mut c_void,
        callback: extern "C" fn(*mut c_void, *const u8, usize, bool),
    ) -> *mut c_void;
    fn rd_live_stop(handle: *mut c_void);
}

pub(super) type Frame = (SystemTime, Bytes);

struct Producer {
    frames: mpsc::Sender<Frame>,
    failed: AtomicBool,
    need_key: AtomicBool,
}

extern "C" fn receive(ctx: *mut c_void, bytes: *const u8, len: usize, key: bool) {
    // SAFETY: Capture owns a boxed producer until rd_live_stop drains the serial callback queue.
    let state = unsafe { &*ctx.cast::<Producer>() };
    if bytes.is_null() || len == 0 || len > 8 * 1024 * 1024 {
        state.failed.store(true, Ordering::Release);
        return;
    }
    if !key && state.need_key.load(Ordering::Relaxed) {
        return;
    }
    // Timestamp at the native callback, before an AX action can delay delivery.
    let captured_at = SystemTime::now();
    // SAFETY: VideoToolbox's Annex B buffer is live for this callback. Copy before returning.
    let data = Bytes::copy_from_slice(unsafe { std::slice::from_raw_parts(bytes, len) });
    state.need_key.store(
        state.frames.try_send((captured_at, data)).is_err(),
        Ordering::Relaxed,
    );
}

pub(super) struct Capture {
    handle: NonNull<c_void>,
    producer: Box<Producer>,
    pub frames: mpsc::Receiver<Frame>,
}

impl Capture {
    pub fn start(window: u32, pid: i32) -> Result<Self> {
        // At 10 fps an AX click and the following tree read can occupy
        // 400–600 ms. Keep that burst intact to avoid waiting for a new IDR.
        let (frames, rx) = mpsc::channel(8);
        let mut producer = Box::new(Producer {
            frames,
            failed: AtomicBool::new(false),
            need_key: AtomicBool::new(true),
        });
        // SAFETY: the callback context is heap-stable, and on a null return no callback was registered.
        let raw = unsafe {
            rd_live_start(
                window,
                pid,
                std::ptr::from_mut(&mut *producer).cast(),
                receive,
            )
        };
        Ok(Self {
            handle: NonNull::new(raw)
                .ok_or_else(|| anyhow::anyhow!("Window capture unavailable"))?,
            producer,
            frames: rx,
        })
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.producer.failed.load(Ordering::Acquire),
            "Window capture stopped"
        );
        Ok(())
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: this worker is the sole owner. Stop drains callbacks before dropping producer.
        unsafe { rd_live_stop(self.handle.as_ptr()) }
    }
}
