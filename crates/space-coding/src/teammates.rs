use rushdino_space::SpaceSkillSpec;

pub fn skills() -> Vec<SpaceSkillSpec> {
    vec![SpaceSkillSpec {
        name: "coding-workflow".to_owned(),
        description: "Inspect coding Space repositories, work items, and runs, and coordinate peer bots cleanly.".to_owned(),
        tools: Some(vec![
            "message_agent".to_owned(),
            "read".to_owned(),
            "bash".to_owned(),
        ]),
        instructions: concat!(
            "# Coding Space Workflow\n\n",
            "## 1. Inspect Space state (read-only query tools)\n",
            "- `coding_list_repos` — list tracked repositories.\n",
            "- `coding_list_tasks` — list work items by `repo_id` or `status`.\n",
            "- `coding_get_task` — fetch one work item and its recent `coding_runs`.\n",
            "- `coding_list_runs` — inspect recent execution runs.\n\n",
            "## 2. Collaborate with peer bots via `message_agent`\n",
            "Inspect active bots with `rushdino agent list --json`, or create specialized coding bots (`rushdino agent create`) with explicit `rules`, `owns`, and `expected_proof` as needed.\n",
            "Coordinate implementation, review, and verification cleanly via `message_agent` (`request`, `handoff`, `review_request`, `deliverable`, `blocker`).\n"
        )
        .to_owned(),
    }]
}
