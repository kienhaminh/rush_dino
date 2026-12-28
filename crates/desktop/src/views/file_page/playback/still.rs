//! One native image generator per editor preview. It keeps the asset open, decodes the
//! most recent pointer target, and retains only that frame for mouse-up.
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
};

use objc2::rc::autoreleasepool;
use objc2_av_foundation::{AVAsset, AVAssetImageGenerator};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_core_media::{CMTime, kCMTimeZero};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSURL};

use super::{FirstFrame, Shown, shown};

type Target = (u64, Option<Arc<FirstFrame>>);

pub(super) struct Stills(mpsc::Sender<Target>);

impl Stills {
    pub(super) fn new(path: PathBuf, size: (u32, u32)) -> Self {
        let (sender, receiver) = mpsc::channel::<Target>();
        thread::spawn(move || {
            // SAFETY: This is the immutable preview rendered by the editor. The asset and
            // generator live on this worker, never on the UI thread.
            let Some(generator) = autoreleasepool(|_| unsafe {
                let url = NSURL::from_file_path(&path)?;
                let asset = AVAsset::assetWithURL(&url);
                let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
                generator.setRequestedTimeToleranceBefore(kCMTimeZero);
                generator.setRequestedTimeToleranceAfter(kCMTimeZero);
                Some(generator)
            }) else {
                return;
            };
            let mut last = None;
            while let Ok(request) = receiver.recv() {
                let (frame, reply) = receiver.try_iter().last().unwrap_or(request);
                if !matches!(&last, Some((at, _)) if *at == frame) {
                    last = autoreleasepool(|_| decode(&generator, size, frame))
                        .map(|picture| (frame, picture));
                }
                if let (Some(reply), Some((_, picture))) = (reply, &last) {
                    reply.send(picture.clone());
                }
            }
        });
        let stills = Self(sender);
        stills.prepare(0);
        stills
    }

    pub(super) fn prepare(&self, frame: u64) {
        let _ = self.0.send((frame, None));
    }

    pub(super) fn deliver(&self, frame: u64, first: Arc<FirstFrame>) {
        let _ = self.0.send((frame, Some(first)));
    }
}

fn decode(generator: &AVAssetImageGenerator, size: (u32, u32), frame: u64) -> Option<Shown> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    // SAFETY: The output time is valid storage. Synchronous generation runs on this
    // dedicated worker so only one decode is in flight, even during a rapid drag.
    let image = unsafe {
        let time = CMTime::new(frame.try_into().ok()?, super::FPS as i32);
        let mut actual = kCMTimeZero;
        #[allow(deprecated)]
        let image = generator
            .copyCGImageAtTime_actualTime_error(time, &mut actual)
            .ok()?;
        if actual.compare(time) != 0 {
            return None;
        }
        image
    };
    if CGImage::width(Some(&image)) != width || CGImage::height(Some(&image)) != height {
        return None;
    }
    let color = CGColorSpace::new_device_rgb()?;
    let mut bytes = vec![0u8; width * height * 4];
    // SAFETY: The context writes BGRA pixels into this fixed-size allocation, and is
    // dropped before the backing bytes move into RenderImage.
    let context = unsafe {
        CGBitmapContextCreate(
            bytes.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&color),
            CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0,
        )?
    };
    let bounds = NSRect::new(
        NSPoint::new(0., 0.),
        NSSize::new(width as f64, height as f64),
    );
    CGContext::draw_image(Some(&context), bounds, Some(&image));
    drop(context);
    shown(size, bytes)
}
