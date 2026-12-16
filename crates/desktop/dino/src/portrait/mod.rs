//! The 16 layered SVGs and the Portrait state machine in assets/mascot.
//! One head occupies a 384-unit square, including space for its activity cues.
mod acting;
mod artwork;
mod overlays;
mod raster;
pub mod turn;
mod writing;

use crate::{Expression, Marking, Species};
pub use acting::Motion;
use tiny_skia::{PixmapMut, Transform};

/// The first nine states match the Rive view model. Desktop adds live tool cues.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum State {
    #[default]
    Rest,
    Thinking,
    Reading,
    Writing,
    Waiting,
    Blocked,
    Done,
    Hello,
    Focused,
    Searching,
    Collaborating,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    weights: [f32; 11],
    turn: Option<(f32, f32)>,
    elapsed: f32,
    gesture_time: f32,
    blocked_time: f32,
    writing_time: f32,
    still: bool,
}

impl Frame {
    pub fn still(state: State) -> Self {
        Motion::default().advance(state, 0., true)
    }

    /// Blend a one-shot turn into the live frame, including interruption by work.
    pub fn with_turn(mut self, seconds: f32, amount: f32) -> Self {
        if !self.still && seconds.is_finite() && amount > 0. {
            self.turn = Some((seconds.max(0.), amount.min(1.)));
        }
        self
    }

    pub fn is_still(&self) -> bool {
        self.still
    }

    pub fn weight(&self, state: State) -> f32 {
        self.weights[state as usize]
    }
}

#[derive(Default)]
struct Transforms {
    rest_expression: Option<Expression>,
    pencil: Option<writing::Pencil>,
    head: Transform,
    crest: Transform,
    eyes: [Transform; 2],
    gaze: [Transform; 2],
    brows: [Transform; 2],
    jaw: Transform,
    smile: Transform,
    lids: [f32; 2],
    seal: f32,
    arch: f32,
}

/// Draw into a transparent premultiplied RGBA buffer. In gallery mode the
/// idle clock completes a whole number of cycles in the 16-second reel.
pub fn draw(species: Species, frame: &Frame, gallery: bool, pixels: &mut [u8], side: u32) {
    Appearance::new(species).draw(frame, gallery, pixels, side)
}

/// The original illustration plus any saved customizations for this bot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Appearance {
    pub species: Species,
    pub expression: Expression,
    pub marking: Marking,
    pub skin: Option<u32>,
}

impl Appearance {
    pub fn new(species: Species) -> Self {
        Self {
            species,
            expression: Expression::Happy,
            marking: Marking::Natural,
            skin: None,
        }
    }

    fn draw(self, frame: &Frame, gallery: bool, pixels: &mut [u8], side: u32) {
        let Some((seconds, amount)) = frame.turn else {
            return self.draw_activity(frame, gallery, pixels, side);
        };
        if amount == 1. {
            turn::paint(
                self,
                seconds,
                &mut PixmapMut::from_bytes(pixels, side, side).unwrap(),
            );
            return;
        }
        self.draw_activity(frame, gallery, pixels, side);
        let mut layer = vec![0; pixels.len()];
        turn::paint(
            self,
            seconds,
            &mut PixmapMut::from_bytes(&mut layer, side, side).unwrap(),
        );
        // Premultiplied pixels avoid a dark fringe along the transparent silhouette.
        let w = (255. * amount).round() as u16;
        for (dst, src) in pixels.iter_mut().zip(layer) {
            *dst = ((u16::from(*dst) * (255 - w) + u16::from(src) * w + 127) / 255) as u8;
        }
    }

    fn draw_activity(self, frame: &Frame, gallery: bool, pixels: &mut [u8], side: u32) {
        let species = self.species;
        let mut canvas = PixmapMut::from_bytes(pixels, side, side).expect("square RGBA canvas");
        let base = Transform::from_scale(side as f32 / 384., side as f32 / 384.);
        let pose = acting::styled_pose(species, frame, gallery, self.expression);
        artwork::paint(self, &pose, base, &mut canvas);
        overlays::draw(&mut canvas, base, species, frame, &pose);
    }
}
