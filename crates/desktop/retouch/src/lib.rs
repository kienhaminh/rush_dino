//! Retouches the faces in a clip: finds them, follows them from frame to frame, then evens the
//! skin, brings out the eyes and teeth, and reshapes the face.
//!
//! Frames are planar YUV 4:2:0, the way video is stored, so what is not retouched stays exactly
//! as it was decoded.
#[cfg(target_os = "macos")]
mod detect;
mod face;
mod plane;
#[cfg(any(test, feature = "sample-face"))]
pub mod sample;
mod shape;
mod skin;
#[cfg(test)]
mod tests;
mod track;

#[cfg(target_os = "macos")]
pub use detect::find;

/// Finds the faces in a picture, which takes a Mac.
#[cfg(not(target_os = "macos"))]
pub fn find(_: &mut [u8], _: usize, _: usize) -> Result<Vec<Face>, String> {
    Err(
        "Retouch finds faces with macOS. Render this project on a Mac, or reset its retouch."
            .into(),
    )
}
pub use face::{Face, Point};
pub use rushdino_video::{Retouch, RetouchTool};
pub use track::follow;

/// The part of a frame that holds the picture, in pixels. The rest is the bars around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// One frame of planar YUV 4:2:0. Both sides are even.
pub struct Frame<'a> {
    width: usize,
    area: Area,
    luma: &'a mut [u8],
    blue: &'a mut [u8],
    red: &'a mut [u8],
}

impl<'a> Frame<'a> {
    pub const fn bytes(width: usize, height: usize) -> usize {
        width * height + 2 * (width / 2) * (height / 2)
    }

    /// `None` when the sides are odd, `data` is another size or `area` is not inside the frame.
    pub fn new(data: &'a mut [u8], width: usize, height: usize, area: Area) -> Option<Self> {
        let fits = width.is_multiple_of(2)
            && height.is_multiple_of(2)
            && data.len() == Self::bytes(width, height)
            && area.x + area.width <= width
            && area.y + area.height <= height;
        if !fits {
            return None;
        }
        let (luma, chroma) = data.split_at_mut(width * height);
        let (blue, red) = chroma.split_at_mut(chroma.len() / 2);
        Some(Self {
            width,
            area,
            luma,
            blue,
            red,
        })
    }

    fn height(&self) -> usize {
        self.luma.len() / self.width
    }
}

/// Retouches every face in `frame`.
pub fn retouch(frame: &mut Frame, faces: &[Face], tools: &Retouch) {
    for face in faces {
        let Some(layout) = face::Layout::new(face, frame.width, frame.height()) else {
            continue;
        };
        skin::apply(frame, &layout, tools, face.weight);
        shape::apply(frame, &layout, tools, face.weight);
    }
}
