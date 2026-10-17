use super::PLANNER;

#[test]
fn planner_prompt_states_the_required_edge_contract() {
    assert!(PLANNER.contains("nodes,edges,validator"));
    assert!(PLANNER.contains("every dependsOn entry needs one edge from that node"));
    assert!(PLANNER.contains("arguments overlaid by its edge mappings"));
}

#[test]
fn planner_prompt_states_property_schemas_and_command_arguments() {
    assert!(PLANNER.contains(
        r#"every properties entry is itself a schema with a type, such as {"type":"string"}"#
    ));
    assert!(PLANNER.contains(
        r#"coding_agent.run {agent:"claude-code"|"pi",prompt,workspaceId,cwd?,timeoutSecs?}"#
    ));
    assert!(PLANNER.contains("files.write {workspaceId,path,content,createOnly?}"));
    assert!(PLANNER.contains("workspaceId is an id from request.workspaces"));
    assert!(PLANNER.contains("cwd is a relative path inside that workspace"));
    assert!(PLANNER
        .contains("Every node validator and the final validator need both source and criteria"));
    assert!(PLANNER.contains("Teammates such as Ankylo or Triceratops are not commands"));
}
