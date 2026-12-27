//! Faces in a picture, through the Vision framework of macOS.
use std::{ffi::c_void, ptr::NonNull};

use objc2::{
    AnyThread,
    rc::{Retained, autoreleasepool},
};
use objc2_core_foundation::{CFRetained, CGSize};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreateWithBytes, kCVPixelFormatType_32BGRA, kCVReturnSuccess,
};
use objc2_foundation::{NSArray, NSDictionary};
use objc2_vision::{
    VNDetectFaceLandmarksRequest, VNFaceLandmarkRegion2D, VNFaceLandmarks2D, VNImageRequestHandler,
    VNRequest, VNRequestFaceLandmarksConstellation,
};

use crate::face::{Face, PARTS, Point};

/// The first version of the detector with 76 points a face, in macOS 12 and later.
const REVISION: usize = 3;

/// The faces in a picture of BGRA pixels. It can run on several threads at once.
pub fn find(pixels: &mut [u8], width: usize, height: usize) -> Result<Vec<Face>, String> {
    let bytes = width.checked_mul(height).and_then(|n| n.checked_mul(4));
    if pixels.is_empty() || bytes != Some(pixels.len()) {
        return Err("The picture has another size.".into());
    }
    autoreleasepool(|_| {
        let picture = wrap(pixels, width, height)?;
        // SAFETY: the options are empty, so there is no value of a wrong type in them.
        let handler = unsafe {
            VNImageRequestHandler::initWithCVPixelBuffer_options(
                VNImageRequestHandler::alloc(),
                &picture,
                &NSDictionary::new(),
            )
        };
        // SAFETY: plain setters, on a request no other thread has.
        let request = unsafe {
            let request = VNDetectFaceLandmarksRequest::new();
            request.setRevision(REVISION);
            request.setConstellation(VNRequestFaceLandmarksConstellation::Constellation76Points);
            request
        };
        let requests: &VNRequest = &request;
        handler
            .performRequests_error(&NSArray::from_slice(&[requests]))
            .map_err(|error| error.localizedDescription().to_string())?;
        // SAFETY: the request is done, and only this thread reads it.
        let found = unsafe { request.results() };
        Ok(found
            .iter()
            .flat_map(|faces| faces.iter())
            // SAFETY: Vision finished the request and we retain its observations while reading them.
            .filter(|face| unsafe { face.confidence() } > 0.5)
            // SAFETY: The observation is immutable after completion. The returned
            // landmarks stay retained until points has copied their coordinates.
            .filter_map(|face| points(&*unsafe { face.landmarks() }?))
            .collect())
    })
}

/// `pixels` as a picture the system can read. It must not outlive them.
fn wrap(
    pixels: &mut [u8],
    width: usize,
    height: usize,
) -> Result<CFRetained<CVPixelBuffer>, String> {
    let mut picture: *mut CVPixelBuffer = std::ptr::null_mut();
    let start = NonNull::from(pixels).cast::<c_void>();
    // SAFETY: `start` holds `height` rows of `width * 4` bytes, which the caller checked.
    let status = unsafe {
        CVPixelBufferCreateWithBytes(
            None,
            width,
            height,
            kCVPixelFormatType_32BGRA,
            start,
            width * 4,
            None,
            std::ptr::null_mut(),
            None,
            NonNull::from(&mut picture),
        )
    };
    match NonNull::new(picture) {
        // SAFETY: a new picture comes with one reference, and it is ours.
        Some(picture) if status == kCVReturnSuccess => Ok(unsafe { CFRetained::from_raw(picture) }),
        _ => Err(format!("Could not read the picture ({status}).")),
    }
}

fn points(marks: &VNFaceLandmarks2D) -> Option<Face> {
    // SAFETY: plain getters on a finished result.
    let regions = unsafe {
        [
            marks.faceContour(),
            marks.leftEye(),
            marks.rightEye(),
            marks.leftEyebrow(),
            marks.rightEyebrow(),
            marks.nose(),
            marks.outerLips(),
            marks.innerLips(),
        ]
    };
    let mut points: Vec<Point> = Vec::with_capacity(PARTS.iter().sum());
    for (region, count) in regions.into_iter().zip(PARTS) {
        let region: Retained<VNFaceLandmarkRegion2D> = region?;
        // SAFETY: the region owns its points and lives until the end of this round.
        let places = unsafe {
            if region.pointCount() != count {
                return None;
            }
            let places = region.pointsInImageOfSize(CGSize::new(1.0, 1.0));
            std::slice::from_raw_parts(places.as_ptr(), count)
        };
        // Vision counts from the bottom.
        points.extend(places.iter().map(|p| [p.x as f32, 1.0 - p.y as f32]));
    }
    Face::new(&points)
}
