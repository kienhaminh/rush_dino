//! The 16 layered SVGs and the Portrait state machine in assets/mascot.
//! One head occupies a 384-unit square, including space for its activity cues.
mod acting;
mod artwork;
mod overlays;
mod raster;
/// Offline artwork studies used by the export examples.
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
        let species = self.species;
        let mut canvas = PixmapMut::from_bytes(pixels, side, side).expect("square RGBA canvas");
        let base = Transform::from_scale(side as f32 / 384., side as f32 / 384.);
        let pose = acting::styled_pose(species, frame, gallery, self.expression);
        artwork::paint(self, &pose, base, &mut canvas);
        overlays::draw(&mut canvas, base, species, frame, &pose);
    }
}
