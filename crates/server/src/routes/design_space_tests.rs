use std::path::Path;

use super::*;

#[test]
fn prompt_names_selection_without_breaking_the_header() {
    let file = DesignFile {
        id: "f1".into(),
        name: "Landing | x]".into(),
        path: "/d".into(),
        conversation_id: "c".into(),
        mission_id: "design-f1".into(),
        created_at: String::new(),
        updated_at: String::new(),
    };
    let prompt = design_prompt(
        &file,
        Path::new("/d"),
        Some("Landing"),
        Some("Hero ]B\n"),
        "Make it darker",
    );
    let header = prompt.lines().next().unwrap();
    assert_eq!(
        header,
        "[Design file: Landing   x  | Folder: /d | Page: Landing | Frame: Hero  B | Mission: design-f1]"
    );
    assert!(prompt.ends_with("\n\nMake it darker"));
    let none = design_prompt(&file, Path::new("/d"), None, Some("  "), "hi");
    assert!(none.contains("Page: (none) | Frame: (none)"));
}
