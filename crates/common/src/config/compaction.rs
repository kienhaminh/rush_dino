use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AutoCompactionConfig {
    pub enabled: bool,
    pub idle_minutes: u32,
    pub context_threshold_percent: u8,
}

impl Default for AutoCompactionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_minutes: 45,
            context_threshold_percent: 0,
        }
    }
}

impl AutoCompactionConfig {
    pub fn validate(&self) -> crate::Result<()> {
        if !(1..=10_080).contains(&self.idle_minutes) {
            return Err(crate::AppError::Validation(
                "Auto compaction inactivity must be between 1 and 10080 minutes.".to_owned(),
            ));
        }
        if self.context_threshold_percent > 99 {
            return Err(crate::AppError::Validation(
                "Auto compaction context threshold must be between 0 and 99 percent (0 means no minimum).".to_owned(),
            ));
        }
        Ok(())
    }
}

impl super::CompactionConfig {
    pub fn validate(&self) -> crate::Result<()> {
        if !self.threshold.is_finite() || self.threshold <= 0.0 || self.threshold >= 1.0 {
            return Err(crate::AppError::Validation(
                "Running compaction threshold must be greater than 0 and below 100 percent."
                    .to_owned(),
            ));
        }
        if !self.keep_recent.is_finite()
            || self.keep_recent <= 0.0
            || self.keep_recent > 0.95
            || self.keep_recent >= self.threshold
        {
            return Err(crate::AppError::Validation(
                "Retained context must be greater than 0, at most 95 percent and below the running compaction threshold.".to_owned(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "compaction_tests.rs"]
mod tests;
