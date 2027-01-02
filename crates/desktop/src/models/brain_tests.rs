use super::*;

#[test]
fn decodes_skills_payload_leniently() {
    let skills: SkillsResponse = serde_json::from_str(
        r#"{"items":[{"name":"handoff","description":"d","instructions":"i","path":"/p",
        "tools":["read"],"isBuiltIn":true,"enabled":true,"usedBy":[{"id":"a","name":"Ankylo"}],
        "unknownField":true}]}"#,
    )
    .unwrap();
    assert_eq!(skills.items.len(), 1);
    assert!(skills.items[0].is_built_in);
    assert_eq!(skills.items[0].used_by[0].name, "Ankylo");
}

#[test]
fn group_skills_partitions_sorts_and_filters() {
    let skills = vec![
        SkillRecord {
            name: "zeta".to_owned(),
            description: "Custom workflow".to_owned(),
            is_built_in: false,
            ..Default::default()
        },
        SkillRecord {
            name: "alpha".to_owned(),
            description: "Built-in tool".to_owned(),
            is_built_in: true,
            ..Default::default()
        },
        SkillRecord {
            name: "beta".to_owned(),
            description: "Custom helper".to_owned(),
            is_built_in: false,
            ..Default::default()
        },
    ];
    let (yours, built_in) = group_skills(&skills, "");
    assert_eq!(
        yours.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["beta", "zeta"]
    );
    assert_eq!(
        built_in.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["alpha"]
    );

    let (yours, built_in) = group_skills(&skills, "custom helper");
    assert_eq!(
        yours.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["beta"]
    );
    assert!(built_in.is_empty());
}

#[test]
fn escape_step_orders_inspector_query_and_search() {
    assert_eq!(
        escape_step(true, true, "q"),
        Some(EscapeStep::CloseInspector)
    );
    assert_eq!(escape_step(false, true, "q"), Some(EscapeStep::ClearSearch));
    assert_eq!(escape_step(false, true, ""), Some(EscapeStep::HideSearch));
    assert_eq!(escape_step(false, false, ""), None);
}

#[test]
fn sentence_case_formats_keys() {
    assert_eq!(sentence_case("package_manager"), "Package manager");
    assert_eq!(sentence_case("my-skill"), "My skill");
    assert_eq!(sentence_case(""), "");
}

#[test]
fn begin_load_preserves_ready_data_and_bumps_generation() {
    let mut data = BrainData::default();
    assert!(data.needs_load());
    let g1 = data.begin_load();
    assert!(data.skills.is_loading());
    assert!(data.is_current(g1));

    data.skills = Load::Ready(vec![]);
    let g2 = data.begin_load();
    assert!(!data.is_current(g1));
    assert!(data.is_current(g2));
    assert!(data.skills.ready().is_some());
}
