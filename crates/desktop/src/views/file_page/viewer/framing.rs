//! How a picture sits on its stage: all of it, or closer, moved to the part in question.

/// Steps the zoom tools move by.
const STEP: f32 = 1.25;
/// How close a picture may be looked at, and how small it may get.
const CLOSEST: f32 = 16.0;
const FARTHEST: f32 = 0.05;
/// Clear space around a fitted picture.
pub(super) const EDGE: f32 = 32.0;

type Size = (f32, f32);

/// The stage a picture is framed on, and how large the picture may be fitted.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stage {
    /// The whole stage.
    pub size: Size,
    /// The room its tools take from the bottom.
    pub below: f32,
    pub picture: Size,
    /// The scale past which the picture turns soft: a photo's is 1, a drawing's far more.
    pub sharp: f32,
}

impl Stage {
    fn room(&self) -> Size {
        (
            (self.size.0 - EDGE * 2.0).max(1.0),
            (self.size.1 - EDGE - self.below).max(1.0),
        )
    }

    /// The scale that shows all of the picture, never larger than it is sharp.
    pub(super) fn fit(&self) -> f32 {
        let room = self.room();
        (room.0 / self.picture.0.max(1.0))
            .min(room.1 / self.picture.1.max(1.0))
            .min(self.sharp.max(1.0))
            .clamp(0.001, CLOSEST)
    }

    /// The middle a fitted picture sits on: above the tools.
    fn middle(&self) -> Size {
        (self.size.0 / 2.0, (EDGE + self.size.1 - self.below) / 2.0)
    }
}

/// The scale and place the user chose; without a scale the picture is fitted.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Framing {
    scale: Option<f32>,
    /// How far the picture's middle is from the stage's.
    offset: Size,
}

impl Framing {
    pub(super) fn is_fitted(&self) -> bool {
        self.scale.is_none()
    }

    pub(super) fn scale(&self, stage: &Stage) -> f32 {
        self.scale.unwrap_or_else(|| stage.fit())
    }

    /// Left, top, width and height of the picture on the stage.
    pub(super) fn place(&self, stage: &Stage) -> (f32, f32, f32, f32) {
        let scale = self.scale(stage);
        let (w, h) = (stage.picture.0 * scale, stage.picture.1 * scale);
        let offset = self.held(stage);
        let middle = stage.middle();
        (
            middle.0 + offset.0 - w / 2.0,
            middle.1 + offset.1 - h / 2.0,
            w,
            h,
        )
    }

    /// The offset with the picture kept on the stage: a side that fits stays centred, one that
    /// doesn't stops at its edge.
    fn held(&self, stage: &Stage) -> Size {
        let scale = self.scale(stage);
        let room = stage.room();
        let hold = |offset: f32, picture: f32, room: f32| {
            let spare = ((picture * scale - room) / 2.0).max(0.0);
            offset.clamp(-spare, spare)
        };
        (
            hold(self.offset.0, stage.picture.0, room.0),
            hold(self.offset.1, stage.picture.1, room.1),
        )
    }

    pub(super) fn fit(&mut self) {
        *self = Self::default();
    }

    /// Drags the picture along.
    pub(super) fn pan(&mut self, by: Size, stage: &Stage) {
        let held = self.held(stage);
        self.offset = (held.0 + by.0, held.1 + by.1);
        self.offset = self.held(stage);
    }

    /// Zooms by `factor`, keeping what is `at` this point of the stage under it.
    pub(super) fn zoom(&mut self, factor: f32, at: Size, stage: &Stage) {
        let (before, offset, middle) = (self.scale(stage), self.held(stage), stage.middle());
        let after = (before * factor).clamp(FARTHEST.min(stage.fit()), CLOSEST);
        let keep = |at: f32, middle: f32, offset: f32| {
            let from = at - middle;
            from - (from - offset) * after / before
        };
        self.scale = Some(after);
        self.offset = (
            keep(at.0, middle.0, offset.0),
            keep(at.1, middle.1, offset.1),
        );
        self.offset = self.held(stage);
    }

    /// One step of the zoom tools, around the middle.
    pub(super) fn step(&mut self, closer: bool, stage: &Stage) {
        let factor = if closer { STEP } else { 1.0 / STEP };
        let before = self.scale(stage);
        // Its own size is always one of the stops.
        let next = if (before - 1.0) * (before * factor - 1.0) < -0.000_1 {
            1.0 / before
        } else {
            factor
        };
        self.zoom(next, stage.middle(), stage);
    }

    /// Double click: its own size where it was clicked, or back to all of it.
    pub(super) fn toggle(&mut self, at: Size, stage: &Stage) {
        if self.is_fitted() {
            let own = if stage.fit() < 1.0 { 1.0 } else { 2.0 };
            self.zoom(own / self.scale(stage), at, stage);
        } else {
            self.fit();
        }
    }

    pub(super) fn at_limit(&self, stage: &Stage) -> (bool, bool) {
        let scale = self.scale(stage);
        (scale <= FARTHEST.min(stage.fit()), scale >= CLOSEST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: Stage = Stage {
        size: (1064.0, 800.0),
        below: 68.0,
        picture: (4000.0, 2000.0),
        sharp: 1.0,
    };

    // Failure cases: a small picture is blown up soft, a large one is cut, or it sits under
    // the tools.
    #[test]
    fn framing_fit_respects_toolbar_inset_and_sharpness_limit() {
        assert_eq!(PHOTO.fit(), 0.25);
        let (x, y, w, h) = Framing::default().place(&PHOTO);
        assert_eq!((x, w, h), (32.0, 1000.0, 500.0));
        assert!(y >= EDGE && y + h <= 800.0 - 68.0);
        let icon = Stage {
            picture: (64.0, 64.0),
            ..PHOTO
        };
        assert_eq!(icon.fit(), 1.0);
        let drawing = Stage {
            sharp: 100.0,
            ..icon
        };
        assert!(drawing.fit() > 10.0, "a drawing stays sharp, so it fills");
    }

    // Failure case: the picture slides away from the pointer while zooming.
    #[test]
    fn framing_zoom_preserves_point_under_cursor() {
        let mut framing = Framing::default();
        let at = (400.0, 300.0);
        let under = |framing: &Framing| {
            let (x, y, w, h) = framing.place(&PHOTO);
            ((at.0 - x) / w, (at.1 - y) / h)
        };
        framing.zoom(8.0, at, &PHOTO);
        let before = under(&framing);
        framing.zoom(1.5, at, &PHOTO);
        let after = under(&framing);
        assert!((before.0 - after.0).abs() < 0.001 && (before.1 - after.1).abs() < 0.001);
    }

    #[test]
    fn framing_pan_clamps_image_within_stage_edges() {
        let mut framing = Framing::default();
        framing.pan((500.0, 500.0), &PHOTO);
        assert_eq!(framing.place(&PHOTO), Framing::default().place(&PHOTO));
        framing.zoom(4.0, (532.0, 366.0), &PHOTO);
        framing.pan((90_000.0, 0.0), &PHOTO);
        assert_eq!(framing.place(&PHOTO).0, EDGE);
        framing.pan((-90_000.0, 0.0), &PHOTO);
        let (x, _, w, _) = framing.place(&PHOTO);
        assert_eq!(x + w, 1064.0 - EDGE);
    }

    // Failure case: stepping jumps over 100%, so nobody can land on the picture's own size.
    #[test]
    fn framing_zoom_steps_include_actual_size_and_toggle_switches_fit() {
        let mut framing = Framing::default();
        let mut stops = Vec::new();
        for _ in 0..12 {
            framing.step(true, &PHOTO);
            stops.push(framing.scale(&PHOTO));
        }
        assert!(stops.iter().any(|scale| (scale - 1.0).abs() < 0.001));
        assert!(stops.windows(2).all(|two| two[0] < two[1]));
        framing.toggle((0.0, 0.0), &PHOTO);
        assert!(framing.is_fitted());
        framing.toggle((500.0, 300.0), &PHOTO);
        assert!((framing.scale(&PHOTO) - 1.0).abs() < 0.001);
    }
}
