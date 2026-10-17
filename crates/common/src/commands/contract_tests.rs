//! The shipped `project` contracts. Failure modes:
//! 1. the scope has no folder command, so an agent asked to link a folder
//!    finds nothing in `catalog.list`;
//! 2. a folder change shares the read capability, so whoever may read a
//!    project may also widen its folders;
//! 3. a folder change is documented as an observation or without the
//!    authority it needs;
//! 4. the generated CLI line does not take the inputs the contract requires.
use super::*;

const PROJECT_COMMANDS: [(&str, &str); 5] = [
    ("project.list", "project.read"),
    ("project.get", "project.read"),
    ("project.folder.list", "project.read"),
    ("project.folder.link", "project.folder.link"),
    ("project.folder.unlink", "project.folder.unlink"),
];

#[test]
fn project_scope_documents_folder_commands_for_tasks() {
    let catalog = Catalog::compiled();
    for (id, capability) in PROJECT_COMMANDS {
        let contract = catalog
            .command(id)
            .unwrap_or_else(|| panic!("{id} missing"));
        assert_eq!(contract.scope, "project", "{id}");
        assert_eq!(contract.declared, Declared::Delivered, "{id}");
        assert_eq!(contract.audience, Audience::Task, "{id}");
        assert_eq!(contract.required_capabilities, [capability], "{id}");
        let observes = contract.effects == [Effect::Observation];
        assert_eq!(observes, capability == "project.read", "{id}");
        assert_eq!(
            contract.input_schema["additionalProperties"],
            Value::Bool(false)
        );
    }
}

#[test]
fn folder_changes_name_their_authority_and_inputs() {
    let catalog = Catalog::compiled();
    let link = catalog.command("project.folder.link").unwrap();
    assert_eq!(
        link.input_schema["required"],
        serde_json::json!(["projectId", "path"])
    );
    let cli = &link.examples[0].cli;
    assert!(cli.starts_with("rushdino project folder link "), "{cli}");
    assert!(
        cli.contains(" --project-id proj_") && cli.contains(" --path /"),
        "{cli}"
    );

    let unlink = catalog.command("project.folder.unlink").unwrap();
    assert!(unlink.authority.contains("user's explicit OK"));
    assert!(unlink
        .preconditions
        .iter()
        .any(|p| p.contains("user approved")));
    assert!(unlink.purpose.contains("stay on disk"));
    let flags: Vec<String> = unlink.typed_flags().into_iter().map(|f| f.0).collect();
    assert_eq!(flags, ["folderId", "path", "projectId"]);
}
