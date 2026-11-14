use super::*;

#[test]
fn auto_compaction_bounds_validation() {
    for (minutes, percent, valid) in [
        (1, 1, true),
        (10080, 99, true),
        (0, 60, false),
        (10081, 60, false),
        (45, 0, true),
        (60, 100, false),
    ] {
        assert_eq!(
            AutoCompactionConfig {
                enabled: false,
                idle_minutes: minutes,
                context_threshold_percent: percent
            }
            .validate()
            .is_ok(),
            valid
        );
    }
}

#[test]
fn running_compaction_defaults_and_ratio_validation() {
    use crate::config::CompactionConfig;
    assert_eq!(CompactionConfig::default().threshold, 0.85);
    assert_eq!(CompactionConfig::default().keep_recent, 0.4);
    for (threshold, keep_recent, valid) in [
        (0.85, 0.4, true),
        (0.99, 0.01, true),
        (0.99, 0.95, true),
        (0.99, 0.96, false),
        (0.0, 0.4, false),
        (1.0, 0.4, false),
        (0.85, 0.0, false),
        (0.85, 0.85, false),
        (0.85, 0.9, false),
        (f64::NAN, 0.4, false),
        (0.85, f64::INFINITY, false),
    ] {
        assert_eq!(
            CompactionConfig {
                threshold,
                keep_recent
            }
            .validate()
            .is_ok(),
            valid
        );
    }
}
