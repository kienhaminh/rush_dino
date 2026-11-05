use super::*;

#[test]
fn global_auto_compaction_migrates_legacy_settings_without_overriding_explicit_global_values() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("config.toml");
    let legacy="[telegram.auto_compaction]\nenabled=false\nidle_minutes=90\ncontext_threshold_percent=80\n";
    std::fs::write(&path, legacy).unwrap();
    let old = crate::AppConfig::load_from_path(&path).unwrap();
    assert_eq!(
        old.auto_compaction,
        AutoCompactionConfig {
            enabled: false,
            idle_minutes: 90,
            context_threshold_percent: 80
        }
    );
    old.save_to_path(&path).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("telegram.auto_compaction"));
    assert_eq!(
        crate::AppConfig::load_from_path(&path)
            .unwrap()
            .auto_compaction,
        old.auto_compaction
    );
    for (global, expected) in [
        (
            "[auto_compaction]\nenabled=true\nidle_minutes=45\ncontext_threshold_percent=0\n",
            AutoCompactionConfig::default(),
        ),
        (
            "[auto_compaction]\nidle_minutes=15\n",
            AutoCompactionConfig {
                idle_minutes: 15,
                ..Default::default()
            },
        ),
    ] {
        std::fs::write(&path, format!("{legacy}\n{global}")).unwrap();
        assert_eq!(
            crate::AppConfig::load_from_path(&path)
                .unwrap()
                .auto_compaction,
            expected
        );
    }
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
