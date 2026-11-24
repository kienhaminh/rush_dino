use super::*;

#[test]
fn starter_catalog_has_five_anti_generalist_specialists_with_contracts() {
    let dir = std::env::temp_dir().join(format!("rushdino-catalog-{}", uuid::Uuid::new_v4()));
    let manager = AgentManager::new(dir.clone());

    let catalog = list_starter_catalog(&manager);
    let ids: Vec<&str> = catalog.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, ["scout", "pocket-rex", "forge", "scribe", "warden"]);

    for item in &catalog {
        assert!(!item.installed);
        assert!(item.inbox_enabled);
        assert!(!item.owns.trim().is_empty());
        assert!(!item.anti_jobs.trim().is_empty());
        assert!(!item.proof_requirements.trim().is_empty());
        assert!(!item.temperament.trim().is_empty());
        assert!(!item.tools.trim().is_empty());
    }

    let installed = install_starter_template(&manager, "scout").unwrap();
    assert_eq!(installed.name, "scout");
    assert!(installed.inbox_enabled);
    assert_eq!(installed.oversight, Some(OversightLevel::HandOver));

    // Duplicate install is refused with Conflict.
    let err = install_starter_template(&manager, "scout").unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");

    // Unknown id returns NotFound.
    let missing = install_starter_template(&manager, "does-not-exist").unwrap_err();
    assert!(matches!(missing, AppError::NotFound(_)), "{missing:?}");

    let refreshed = list_starter_catalog(&manager);
    assert!(
        refreshed
            .iter()
            .find(|i| i.id == "scout")
            .unwrap()
            .installed
    );
    assert!(
        !refreshed
            .iter()
            .find(|i| i.id == "forge")
            .unwrap()
            .installed
    );

    let _ = std::fs::remove_dir_all(&dir);
}
