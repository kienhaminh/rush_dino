//! The rendered preview's AAC track, owned by the playback worker.
use std::path::Path;

use objc2::msg_send;
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSError, NSURL};

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {}

pub(super) struct Prepared(Retained<AnyObject>);

impl Prepared {
    pub(super) fn new(path: &Path, seconds: f64) -> Option<Self> {
        // SAFETY: The retained object is always an AVAudioPlayer. All its messages
        // use AVAudioPlayer.h's signatures on the same worker, which has no run loop.
        autoreleasepool(|_| unsafe {
            let url = NSURL::from_file_path(path)?;
            let class = AnyClass::get(c"AVAudioPlayer")?;
            let allocated: Allocated<AnyObject> = msg_send![class, alloc];
            let player: Result<Retained<AnyObject>, Retained<NSError>> =
                msg_send![allocated, initWithContentsOfURL: &*url, error: _];
            let mut audio = Self(player.ok()?);
            if !audio.prepare_at(seconds) {
                return None;
            }

            // prepareToPlay fills buffers, but the first play can still block
            // starting the device. Cancel a muted, future start before it sounds.
            let _: () = msg_send![&audio.0, setVolume: 0.0_f32];
            let now: f64 = msg_send![&audio.0, deviceCurrentTime];
            let scheduled: bool = msg_send![&audio.0, playAtTime: now + 10.0];
            if !scheduled {
                return None;
            }
            audio.pause();
            let _: () = msg_send![&audio.0, setVolume: 1.0_f32];
            Some(audio)
        })
    }

    fn seek(&self, seconds: f64) -> bool {
        // The device can finish opening after the last frame. AVAudioPlayer
        // wraps a seek at or beyond the end back to the start of the clip.
        let duration: f64 = unsafe { msg_send![&self.0, duration] };
        if !(0.0..duration).contains(&seconds) {
            return false;
        }
        // Re-seeking flushes the prepared audio. Allow rounding to one sample.
        let current: f64 = unsafe { msg_send![&self.0, currentTime] };
        if (current - seconds).abs() > 1.0 / 48_000.0 {
            let _: () = unsafe { msg_send![&self.0, setCurrentTime: seconds] };
        }
        true
    }

    pub(super) fn prepare_at(&mut self, seconds: f64) -> bool {
        self.pause();
        autoreleasepool(|_| self.seek(seconds) && unsafe { msg_send![&self.0, prepareToPlay] })
    }

    pub(super) fn play(&self, seconds: f64, delay: std::time::Duration) -> bool {
        autoreleasepool(|_| {
            if !self.seek(seconds) {
                return false;
            }
            // A preloaded successor uses the same cut deadline as its video.
            unsafe {
                if delay.is_zero() {
                    msg_send![&self.0, play]
                } else {
                    let now: f64 = msg_send![&self.0, deviceCurrentTime];
                    msg_send![&self.0, playAtTime: now + delay.as_secs_f64()]
                }
            }
        })
    }

    pub(super) fn pause(&self) {
        autoreleasepool(|_| unsafe { msg_send![&self.0, pause] })
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        autoreleasepool(|_| unsafe { msg_send![&self.0, stop] })
    }
}
