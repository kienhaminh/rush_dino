//! Animated vector portraits for the desktop. The stored shape IDs and
//! their order are part of the bot seed / server protocol.
mod face;
mod markings;
mod species_art;
pub use markings::Marking;
mod model;
mod paint;
mod render;
mod thought;
mod work;
pub use render::render;
pub use work::pencil_progress;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Species {
    Rex,
    Stegosaurus,
    Ankylosaurus,
    Brachiosaurus,
    Triceratops,
    Carnotaurus,
    Raptor,
    Parasaurolophus,
    Spinosaurus,
    Dilophosaurus,
    Pachycephalosaurus,
    Styracosaurus,
    Oviraptor,
    Amargasaurus,
    Therizinosaurus,
    Corythosaurus,
}

impl Species {
    pub const ALL: [Self; 16] = [
        Self::Rex,
        Self::Stegosaurus,
        Self::Ankylosaurus,
        Self::Brachiosaurus,
        Self::Triceratops,
        Self::Carnotaurus,
        Self::Raptor,
        Self::Parasaurolophus,
        Self::Spinosaurus,
        Self::Dilophosaurus,
        Self::Pachycephalosaurus,
        Self::Styracosaurus,
        Self::Oviraptor,
        Self::Amargasaurus,
        Self::Therizinosaurus,
        Self::Corythosaurus,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rex => "circle",
            Self::Stegosaurus => "pebble",
            Self::Ankylosaurus => "squircle",
            Self::Brachiosaurus => "capsule",
            Self::Triceratops => "triangle",
            Self::Carnotaurus => "hexagon",
            Self::Raptor => "cloud",
            Self::Parasaurolophus => "droplet",
            Self::Spinosaurus => "spinosaurus",
            Self::Dilophosaurus => "dilophosaurus",
            Self::Pachycephalosaurus => "pachycephalosaurus",
            Self::Styracosaurus => "styracosaurus",
            Self::Oviraptor => "oviraptor",
            Self::Amargasaurus => "amargasaurus",
            Self::Therizinosaurus => "therizinosaurus",
            Self::Corythosaurus => "corythosaurus",
        }
    }

    pub fn from_str_name(raw: &str) -> Option<Self> {
        let name = raw.trim();
        Self::ALL
            .into_iter()
            .find(|&value| value.as_str().eq_ignore_ascii_case(name))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rex => "T. rex",
            Self::Stegosaurus => "Stegosaurus",
            Self::Ankylosaurus => "Ankylosaurus",
            Self::Brachiosaurus => "Brachiosaurus",
            Self::Triceratops => "Triceratops",
            Self::Carnotaurus => "Carnotaurus",
            Self::Raptor => "Velociraptor",
            Self::Parasaurolophus => "Parasaurolophus",
            Self::Spinosaurus => "Spinosaurus",
            Self::Dilophosaurus => "Dilophosaurus",
            Self::Pachycephalosaurus => "Pachycephalosaurus",
            Self::Styracosaurus => "Styracosaurus",
            Self::Oviraptor => "Oviraptor",
            Self::Amargasaurus => "Amargasaurus",
            Self::Therizinosaurus => "Therizinosaurus",
            Self::Corythosaurus => "Corythosaurus",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Expression {
    Neutral,
    Attentive,
    Surprised,
    Excited,
    Happy,
    Laughing,
    Angry,
    Sad,
    Scared,
    Suspicious,
    Confused,
    Curious,
    Proud,
    Shy,
    Unimpressed,
    Sleepy,
    /// Tall, narrow eyes: heads-down work. A presence face only; never stored on a bot.
    Focused,
}

impl Expression {
    pub const ALL: [Self; 17] = [
        Self::Neutral,
        Self::Attentive,
        Self::Surprised,
        Self::Excited,
        Self::Happy,
        Self::Laughing,
        Self::Angry,
        Self::Sad,
        Self::Scared,
        Self::Suspicious,
        Self::Confused,
        Self::Curious,
        Self::Proud,
        Self::Shy,
        Self::Unimpressed,
        Self::Sleepy,
        Self::Focused,
    ];

    pub const CALM: [Self; 6] = [
        Self::Neutral,
        Self::Attentive,
        Self::Happy,
        Self::Curious,
        Self::Proud,
        Self::Shy,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Attentive => "attentive",
            Self::Surprised => "surprised",
            Self::Excited => "excited",
            Self::Happy => "happy",
            Self::Laughing => "laughing",
            Self::Angry => "angry",
            Self::Sad => "sad",
            Self::Scared => "scared",
            Self::Suspicious => "suspicious",
            Self::Confused => "confused",
            Self::Curious => "curious",
            Self::Proud => "proud",
            Self::Shy => "shy",
            Self::Unimpressed => "unimpressed",
            Self::Sleepy => "sleepy",
            Self::Focused => "focused",
        }
    }

    pub fn from_str_name(raw: &str) -> Option<Self> {
        let name = raw.trim();
        Self::ALL
            .into_iter()
            .find(|&value| value != Self::Focused && value.as_str().eq_ignore_ascii_case(name))
    }
}

/// A normalized set of expression weights, including interruptions mid-blend.
/// The face is drawn once, so its eyes and mouth stay opaque as they change shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExpressionMix([u16; Expression::ALL.len()]);

impl ExpressionMix {
    pub fn new(weights: [f32; Expression::ALL.len()]) -> Self {
        let total = weights.iter().sum::<f32>();
        if total <= 0. {
            return Expression::Neutral.into();
        }
        Self(weights.map(|v| (v / total * 65535.).round() as u16))
    }

    fn components(&self) -> impl Iterator<Item = (Expression, f32)> {
        Expression::ALL
            .into_iter()
            .zip(self.0)
            .filter_map(|(e, w)| (w != 0).then_some((e, f32::from(w) / 65535.)))
    }
}

impl From<Expression> for ExpressionMix {
    fn from(expression: Expression) -> Self {
        let mut weights = [0; Expression::ALL.len()];
        weights[expression as usize] = u16::MAX;
        Self(weights)
    }
}

/// Timed details used in transitions. Quantization keeps the whole frame
/// hashable, including the page or pen when the face holds a pose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Props {
    thought: [u16; 2],
    book: [u16; 2],
    pencil: [u16; 2],
}

impl Props {
    fn timing(weight: f32, phase: f32) -> [u16; 2] {
        [weight, phase].map(|t| (t.clamp(0., 1.) * 4096.).round() as u16)
    }

    pub fn thought(&mut self, weight: f32, phase: f32) {
        self.thought = Self::timing(weight, phase);
    }

    pub fn book(&mut self, weight: f32, phase: f32) {
        self.book = Self::timing(weight, phase);
    }

    pub fn pencil(&mut self, weight: f32, phase: f32) {
        self.pencil = Self::timing(weight, phase);
    }
}

/// A cacheable snapshot of the rig. Keep angular steps much smaller than a
/// display pixel at the largest live size, including during slow ease-outs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Pose {
    angles: [i16; 3],
    eyes: [i16; 2],
    marking: Marking,
    blink: u16,
    wink: u16,
    offset: [i16; 2],
    breath: i16,
    props: Props,
}

impl Pose {
    /// Head pitch, yaw and roll in degrees, eye travel in model units,
    /// eyelid closure in percent. The head and eyes have independent timing.
    pub fn new(angles: [f32; 3], eyes: [f32; 2], closure: f32) -> Self {
        Self {
            angles: angles.map(|a| (((a + 180.).rem_euclid(360.) - 180.) * 128.).round() as i16),
            eyes: eyes.map(|v| (v * 1024.).round() as i16),
            blink: (closure.clamp(0., 100.) * 10.24).round() as u16,
            ..Self::default()
        }
    }

    /// Residual translation in device pixels after placing the whole-pixel
    /// part in layout. Breathing also lifts the cheeks.
    pub fn with_motion(mut self, offset: [f32; 2], breath: f32) -> Self {
        self.offset = offset.map(|v| (v * 1024.).round() as i16);
        self.breath = (breath * 1024.).round() as i16;
        self
    }

    pub fn with_marking(mut self, marking: Marking) -> Self {
        self.marking = marking;
        self
    }

    /// Close the near eye independently of the blink track.
    pub fn with_wink(mut self, amount: f32) -> Self {
        self.wink = (amount.clamp(0., 1.) * 1024.).round() as u16;
        self
    }

    pub fn with_props(mut self, props: Props) -> Self {
        self.props = props;
        self
    }

    /// Entrance progress and repeating phase of the thought bubble.
    pub fn with_thought(mut self, weight: f32, phase: f32) -> Self {
        self.props.thought(weight, phase);
        self
    }
}
