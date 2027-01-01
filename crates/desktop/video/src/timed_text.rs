use crate::types::FPS;

/// An editable cue on the finished timeline, in seconds after cuts and speed changes.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimedText {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

impl TimedText {
    pub fn frames(&self) -> (u64, u64) {
        (
            (self.from * FPS).round() as u64,
            (self.to * FPS).round() as u64,
        )
    }

    /// A source with no explicit end time can only be timed on the device.
    pub fn validate_track(track: &[Self], duration: Option<u64>) -> Result<(), String> {
        if track.len() > 200 {
            return Err("Use at most 200 cues per track".into());
        }
        let mut last = 0;
        for (i, cue) in track.iter().enumerate() {
            let (start, end) = cue.frames();
            if !(0.0 <= cue.from && cue.to.is_finite() && cue.from < cue.to)
                || start < last
                || start >= end
                || duration.is_some_and(|frames| end > frames)
            {
                return Err(format!(
                    "Cue {} must fit the output in order without overlap, lasting at least one frame",
                    i + 1
                ));
            }
            if cue.text.trim().is_empty()
                || cue.text.chars().count() > 80
                || cue.text.contains(['{', '}', '\\'])
                || cue.text.chars().any(char::is_control)
            {
                return Err(format!(
                    "Cue {} needs 1–80 plain characters on one line, without braces or backslashes",
                    i + 1
                ));
            }
            last = end;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_text_validate_track_enforces_frame_bounds_order_and_safe_text() {
        let cue = |from, to, text: &str| TimedText {
            from,
            to,
            text: text.into(),
        };
        assert!(
            TimedText::validate_track(&[cue(0., 0.5, "Chào"), cue(0.5, 1., "bạn")], Some(30))
                .is_ok()
        );
        for invalid in [
            cue(-0.1, 1., "a"),
            cue(0., 0.01, "a"),
            cue(0., 1.1, "a"),
            cue(0., 1., " "),
            cue(0., 1., "{x}"),
        ] {
            assert!(TimedText::validate_track(&[invalid], Some(30)).is_err());
        }
        assert!(TimedText::validate_track(&[cue(0., 0.6, "a"), cue(0.5, 1., "b")], None).is_err());
    }
}
