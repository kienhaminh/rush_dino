use super::*;

fn room(phase: &str, outcome: &str) -> TeamRoom {
    serde_json::from_value(serde_json::json!({
        "id": "r1",
        "title": "Price page",
        "lead": "main",
        "phase": phase,
        "round": 1,
        "outcome": outcome,
        "updatedAt": "2026-12-07T10:00:00.000Z",
        "members": [
            { "botId": "main", "role": "lead" },
            { "botId": "dev", "role": "member" },
            { "botId": "qa", "role": "member" }
        ],
        "tasks": [
            { "id": "t1", "title": "Build", "status": "done", "assignedAgent": "dev", "key": "t1",
              "dependsOn": [], "reviewer": "qa", "reviewState": "passed" },
            { "id": "t2", "title": "Test", "status": "done", "assignedAgent": "qa", "key": "t2",
              "dependsOn": ["t1"], "reviewer": "dev", "reviewState": "pending" }
        ],
        "posts": [
            { "id": "p1", "seq": 1, "author": "main", "kind": "brief", "body": "Do it" },
            { "id": "p2", "seq": 2, "author": "dev", "kind": "analysis", "body": "Plan" }
        ]
    }))
    .expect("room parses from the server's JSON")
}

#[test]
fn status_names_the_step_and_its_progress() {
    assert_eq!(
        room("analyze", "open").status_label(),
        "Analyzing · 1 of 2 posted"
    );
    assert_eq!(room("debate", "open").status_label(), "Debating · round 1");
    // A task waiting on its review is not finished yet.
    assert_eq!(
        room("work", "open").status_label(),
        "Working · 1 of 2 tasks done"
    );
    assert_eq!(room("closed", "delivered").status_label(), "Done");
    assert_eq!(room("closed", "cancelled").status_label(), "Closed");
    assert_eq!(room("closed", "failed").status_label(), "Stopped");
}

#[test]
fn members_list_the_lead_first_once() {
    assert_eq!(room("work", "open").member_ids(), ["main", "dev", "qa"]);
}
