//! Animated vector portraits for the desktop. The stored shape IDs and
//! their order are part of the bot seed / server protocol.
pub mod portrait;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Marking {
    #[default]
    Natural,
    Spots,
    Stripes,
    Petals,
}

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
