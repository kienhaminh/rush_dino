//! How much each retouch tool changes the faces in a clip.
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

fn off(amount: &f64) -> bool {
    *amount == 0.0
}

/// The strength of every tool, in percent. 0 leaves the picture as it was filmed, and a tool
/// at 0 is not written to the project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Retouch {
    #[serde(skip_serializing_if = "off")]
    pub smooth: f64,
    #[serde(skip_serializing_if = "off")]
    pub even: f64,
    #[serde(skip_serializing_if = "off")]
    pub blemishes: f64,
    #[serde(skip_serializing_if = "off")]
    pub brighten: f64,
    #[serde(skip_serializing_if = "off")]
    pub dark_circles: f64,
    #[serde(skip_serializing_if = "off")]
    pub smile_lines: f64,
    #[serde(skip_serializing_if = "off")]
    pub bright_eyes: f64,
    #[serde(skip_serializing_if = "off")]
    pub white_teeth: f64,
    #[serde(skip_serializing_if = "off")]
    pub slim: f64,
    #[serde(skip_serializing_if = "off")]
    pub jaw: f64,
    #[serde(skip_serializing_if = "off")]
    pub chin: f64,
    #[serde(skip_serializing_if = "off")]
    pub eye_size: f64,
    #[serde(skip_serializing_if = "off")]
    pub slim_nose: f64,
    #[serde(skip_serializing_if = "off")]
    pub mouth_size: f64,
    #[serde(skip_serializing_if = "off")]
    pub smile: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RetouchTool {
    Smooth,
    Even,
    Blemishes,
    Brighten,
    DarkCircles,
    SmileLines,
    BrightEyes,
    WhiteTeeth,
    Slim,
    Jaw,
    Chin,
    EyeSize,
    SlimNose,
    MouthSize,
    Smile,
}

impl RetouchTool {
    /// What changes the skin.
    pub const SKIN: [Self; 6] = [
        Self::Smooth,
        Self::Even,
        Self::Blemishes,
        Self::Brighten,
        Self::DarkCircles,
        Self::SmileLines,
    ];
    /// What changes the eyes, nose and mouth.
    pub const FEATURES: [Self; 6] = [
        Self::BrightEyes,
        Self::EyeSize,
        Self::SlimNose,
        Self::WhiteTeeth,
        Self::MouthSize,
        Self::Smile,
    ];
    /// What changes the outline of the face.
    pub const FACE: [Self; 3] = [Self::Slim, Self::Jaw, Self::Chin];

    pub fn all() -> impl Iterator<Item = Self> {
        Self::SKIN
            .into_iter()
            .chain(Self::FEATURES)
            .chain(Self::FACE)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth skin",
            Self::Even => "Even tone",
            Self::Blemishes => "Blemishes",
            Self::Brighten => "Brighten",
            Self::DarkCircles => "Dark circles",
            Self::SmileLines => "Smile lines",
            Self::BrightEyes => "Bright eyes",
            Self::WhiteTeeth => "White teeth",
            Self::Slim => "Slim face",
            Self::Jaw => "Narrow jaw",
            Self::Chin => "Chin length",
            Self::EyeSize => "Bigger eyes",
            Self::SlimNose => "Slim nose",
            Self::MouthSize => "Mouth size",
            Self::Smile => "Smile",
        }
    }

    /// Tools that work both ways, such as a longer or a shorter chin, go below 0.
    pub fn range(self) -> RangeInclusive<f64> {
        match self {
            Self::Slim | Self::Chin | Self::MouthSize | Self::Smile => -50.0..=50.0,
            _ => 0.0..=100.0,
        }
    }
}

impl Retouch {
    /// A light touch-up that suits most talking heads.
    pub const NATURAL: Self = Self {
        smooth: 40.0,
        even: 30.0,
        blemishes: 40.0,
        brighten: 10.0,
        dark_circles: 35.0,
        smile_lines: 20.0,
        bright_eyes: 15.0,
        white_teeth: 20.0,
        slim: 0.0,
        jaw: 0.0,
        chin: 0.0,
        eye_size: 0.0,
        slim_nose: 0.0,
        mouth_size: 0.0,
        smile: 0.0,
    };

    fn slot(&mut self, tool: RetouchTool) -> &mut f64 {
        match tool {
            RetouchTool::Smooth => &mut self.smooth,
            RetouchTool::Even => &mut self.even,
            RetouchTool::Blemishes => &mut self.blemishes,
            RetouchTool::Brighten => &mut self.brighten,
            RetouchTool::DarkCircles => &mut self.dark_circles,
            RetouchTool::SmileLines => &mut self.smile_lines,
            RetouchTool::BrightEyes => &mut self.bright_eyes,
            RetouchTool::WhiteTeeth => &mut self.white_teeth,
            RetouchTool::Slim => &mut self.slim,
            RetouchTool::Jaw => &mut self.jaw,
            RetouchTool::Chin => &mut self.chin,
            RetouchTool::EyeSize => &mut self.eye_size,
            RetouchTool::SlimNose => &mut self.slim_nose,
            RetouchTool::MouthSize => &mut self.mouth_size,
            RetouchTool::Smile => &mut self.smile,
        }
    }

    pub fn get(mut self, tool: RetouchTool) -> f64 {
        *self.slot(tool)
    }

    #[must_use]
    pub fn with(mut self, tool: RetouchTool, amount: f64) -> Self {
        *self.slot(tool) = amount;
        self
    }

    /// With other amounts for the tools named the way the project file names them. The others
    /// keep theirs.
    pub fn changed(
        self,
        amounts: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self, String> {
        let mut all = serde_json::to_value(self).map_err(|e| e.to_string())?;
        all.as_object_mut()
            .ok_or("invalid retouch")?
            .extend(amounts);
        let next: Self = serde_json::from_value(all).map_err(|e| e.to_string())?;
        match RetouchTool::all().find(|tool| !tool.range().contains(&next.get(*tool))) {
            Some(tool) => Err(format!(
                "{} takes {} to {}",
                tool.name(),
                tool.range().start(),
                tool.range().end()
            )),
            None => Ok(next),
        }
    }

    /// Nothing is changed: the clip plays as it was filmed.
    pub fn is_off(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn is_valid(self) -> bool {
        RetouchTool::all().all(|tool| tool.range().contains(&self.get(tool)))
    }
}
