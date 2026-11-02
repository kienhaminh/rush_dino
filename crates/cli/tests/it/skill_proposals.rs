//! The operator can inspect and decide review-only proposals through the CLI.
use crate::support;
use serde_json::Value;

#[tokio::test]
async fn skill_proposals_show_evidence_and_decisions_do_not_edit_the_skill() {
    let home = tempfile::tempdir().unwrap();
    let config = support::write_home(home.path(), support::free_port(), "proposal-secret", None);
    let server = support::start_server(home.path(), config).await;
    let pool = server.state.pool();
    let skill = home.path().join("skills/handoff/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    let base = "# Handoff\nExisting instructions.\n";
    std::fs::write(&skill, base).unwrap();
    let hash = rushdino_common::digest::sha256_hex(base.as_bytes());
    sqlx::query("INSERT INTO dream_runs (id,scope,trigger,status,started_at) VALUES ('dream','global','manual','completed','now')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO observations (id,source_id,provenance,kind,content,evidence_json,created_at) VALUES ('obs','source','user','feedback','Mention the next owner.', '{\"messageId\":\"msg-1\"}','now')")
        .execute(pool.as_ref()).await.unwrap();
    for (id, scope) in [("first", "global"), ("second", "project-1")] {
        sqlx::query("INSERT INTO dream_skill_proposals (id,dream_id,scope,skill,base_hash,candidate,diff,rationale,evidence_json,through_sequence,status,created_at) VALUES (?, 'dream', ?, 'handoff', ?, 'candidate', '-old\n+new', 'Improve handoffs', '[\"obs\"]', 1, 'proposed', 'now')")
            .bind(id).bind(scope).bind(&hash).execute(pool.as_ref()).await.unwrap();
    }
    let list = support::cli(home.path(), &["skill-proposal", "list"]).await;
    assert_eq!(list.code, 0, "{}", list.stderr);
    for expected in [
        "first",
        &hash,
        "Improve handoffs",
        "+new",
        "Mention the next owner.",
        "msg-1",
        "does not apply",
    ] {
        assert!(
            list.stdout.contains(expected),
            "missing {expected}: {}",
            list.stdout
        );
    }
    assert!(!list.stdout.contains("second"));
    let project = support::cli(
        home.path(),
        &["skill-proposal", "list", "--scope", "project-1", "--json"],
    )
    .await;
    assert_eq!(project.code, 0, "{}", project.stderr);
    let project: Value = serde_json::from_str(&project.stdout).unwrap();
    assert_eq!(project["proposals"][0]["id"], "second");
    let accepted = support::cli(home.path(), &["skill-proposal", "acknowledge", "first"]).await;
    assert_eq!(accepted.code, 0, "{}", accepted.stderr);
    assert!(accepted.stdout.contains("No skill changes were applied"));
    let dismissed = support::cli(
        home.path(),
        &["skill-proposal", "dismiss", "second", "--json"],
    )
    .await;
    assert_eq!(dismissed.code, 0, "{}", dismissed.stderr);
    let dismissed: Value = serde_json::from_str(&dismissed.stdout).unwrap();
    assert_eq!(dismissed["status"], "dismissed");
    assert_eq!(std::fs::read_to_string(skill).unwrap(), base);
    let repeated = support::cli(home.path(), &["skill-proposal", "acknowledge", "first"]).await;
    assert_ne!(repeated.code, 0, "a second decision must fail");
    let artifact = serde_json::json!({
        "list": list.stdout,
        "project": project,
        "acknowledged": accepted.stdout,
        "dismissed": dismissed,
        "repeatError": repeated.stderr,
    });
    std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("skill_proposals_cli.json"),
        serde_json::to_string_pretty(&artifact).unwrap(),
    )
    .unwrap();
    server.stop().await;
}
