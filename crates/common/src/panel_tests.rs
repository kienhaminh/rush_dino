use super::*;

fn panel() -> PanelDocument {
    let binding = PanelBinding {
        title: "Tasks".into(),
        entity_type: PanelEntityType::Task,
        rows: vec![PanelRow {
            id: "task-1".into(),
            label: "Release".into(),
            status: "running".into(),
        }],
        counts: vec![PanelCount {
            label: "Tasks".into(),
            value: 1,
        }],
    };
    let actions = vec![PanelAction {
        id: "tasks:task-1".into(),
        label: "Release".into(),
        entity_type: PanelEntityType::Task,
        entity_id: "task-1".into(),
    }];
    let source = "root = Panel([Text(\"Tasks\"), DataTable(\"tasks\")])".to_owned();
    PanelDocument {
        version: PANEL_VERSION,
        library_id: PANEL_LIBRARY_ID.into(),
        library_version: PANEL_LIBRARY_VERSION.into(),
        panel_id: "panel-1".into(),
        source_hash: source_hash(&source),
        source,
        snapshot_at: "2026-10-16T00:00:00Z".into(),
        fallback_text: "Tasks: Release (running)".into(),
        scope_project_id: None,
        data_bindings: BTreeMap::from([("tasks".into(), binding)]),
        actions,
    }
}

#[test]
fn validates_source_hash_and_actions_against_rows() {
    let mut value = panel();
    value.validate().unwrap();

    value.actions[0].entity_id = "forged".into();
    assert!(value.validate().is_err());

    let mut value = panel();
    value.source_hash = "0".repeat(64);
    assert!(value.validate().is_err());
}
