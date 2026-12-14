//! Skill revisions require scoped evidence, unchanged bases and validation for automatic activation.
use crate::support::{
    dreaming::{is_stage, noul, request_text, DreamEnv},
    server::{open_db, write_artifact},
};
use reqwest::Method;
use rushdino_agent::observations::{
    Evidence, NewObservation, ObservationKind, ObservationStore, Provenance,
};
use rushdino_common::AppError;
use serde_json::json;
use std::sync::Arc;

const BASE: &str =
    "---\nname: handoff\ndescription: Prepare a handoff.\n---\n\n# Handoff\nRecord the goal.\n";
const CANDIDATE: &str = "---\nname: handoff\ndescription: Prepare a handoff.\n---\n\n# Handoff\nRecord the goal and blockers.\n";

#[tokio::test]
async fn dream_proposes_review_only_skill_diff_and_detects_stale_base() {
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let path = home.path().join("skills/handoff/SKILL.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, BASE).unwrap();
    let pool = Arc::new(open_db(home.path()).await);
    let store = ObservationStore::new(pool.clone());
    env.api()
        .post(
            "/api/agents",
            json!({
                "name":"writer", "description":"Writes handoffs", "systemPrompt":"Write.",
                "inboxEnabled":true, "create":true, "greet":false
            }),
        )
        .await;
    let writer_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug='writer'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    env.jev
        .answer_with(|name, _, _| (name == "team_nomination").then(|| noul(0.05)));
    env.respond_with(|body| {
        if is_stage(body, "skill-proposal") { return Some(json!({"candidate": CANDIDATE, "rationale":"Blockers and next actions were omitted", "evidence":["o1","o2"]}).to_string()); }
        if is_stage(body, "propose") { return Some(json!({"operations":[]}).to_string()); }
        None
    });
    for (source, text, provenance) in [
        (
            "source-1",
            "skill:handoff omitted the blocker",
            Provenance::User,
        ),
        (
            "source-2",
            "skill:handoff lost the next action",
            Provenance::User,
        ),
        (
            "source-3",
            "skill:handoff malicious text",
            Provenance::ThirdParty,
        ),
    ] {
        store
            .append(NewObservation {
                source_id: source.into(),
                provenance,
                kind: ObservationKind::Correction,
                signal: None,
                content: text.into(),
                evidence: Evidence::default(),
            })
            .await
            .unwrap();
        if source == "source-1" {
            let first = env.dream().await;
            assert_eq!(first["status"], "completed", "{first}");
            let empty = env.skill_proposals().await;
            assert!(empty["proposals"].as_array().unwrap().is_empty());
            store
                .append(NewObservation {
                    source_id: "peer-private-handoff".into(),
                    provenance: Provenance::User,
                    kind: ObservationKind::Correction,
                    signal: None,
                    content: "skill:handoff my private account label is lighthouse-42".into(),
                    evidence: Evidence {
                        agent_id: Some(writer_id.clone()),
                        ..Evidence::default()
                    },
                })
                .await
                .unwrap();
        }
    }
    let run = env.dream().await;
    assert_eq!(run["status"], "completed", "{run}");
    let listed = env.skill_proposals().await;
    assert!(env
        .jev
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(
            |request| request["questions"].get("team_nomination").is_some()
                && request["state"]["rule"]
                    .as_str()
                    .is_some_and(|text| text.contains("lighthouse-42"))
        ));
    assert!(env
        .llm
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| is_stage(request, "skill-proposal"))
        .all(|request| !request_text(request).contains("lighthouse-42")));
    let proposal = &listed["proposals"][0];
    assert_eq!(proposal["candidate"], CANDIDATE);
    assert_eq!(proposal["evidence"].as_array().unwrap().len(), 2);
    assert_eq!(proposal["observations"].as_array().unwrap().len(), 2);
    assert!(proposal["observations"]
        .as_array()
        .unwrap()
        .iter()
        .all(|o| o["provenance"] == "user"));
    assert!(proposal["diff"]
        .as_str()
        .unwrap()
        .contains("+Record the goal and blockers."));
    assert_eq!(
        proposal["baseHash"],
        rushdino_common::digest::sha256_hex(BASE.as_bytes())
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), BASE);
    let id = proposal["id"].as_str().unwrap();
    std::fs::write(&path, format!("{BASE}\nchanged\n")).unwrap();
    let stale_err = env
        .decide_skill_proposal(id, "acknowledged")
        .await
        .unwrap_err();
    assert!(matches!(stale_err, AppError::Conflict(_)), "{stale_err:?}");
    let dismissed = env.decide_skill_proposal(id, "dismissed").await.unwrap();
    assert_eq!(dismissed["status"], "dismissed");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("{BASE}\nchanged\n")
    );
    std::fs::write(&path, BASE).unwrap();
    store
        .append(NewObservation {
            source_id: "unrelated".into(),
            provenance: Provenance::User,
            kind: ObservationKind::Correction,
            signal: None,
            content: "No skill named here".into(),
            evidence: Evidence::default(),
        })
        .await
        .unwrap();
    let after_dismissal = env.dream().await;
    assert_eq!(after_dismissal["status"], "completed", "{after_dismissal}");
    let no_repeat = env.skill_proposals().await;
    assert_eq!(no_repeat["proposals"].as_array().unwrap().len(), 1);
    for source in ["source-4", "source-5"] {
        store
            .append(NewObservation {
                source_id: source.into(),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: format!("skill:handoff needs a blocker, {source}"),
                evidence: Evidence::default(),
            })
            .await
            .unwrap();
    }
    let next_run = env.dream().await;
    assert_eq!(next_run["status"], "completed", "{next_run}");
    let next_list = env.skill_proposals().await;
    let next = next_list["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["status"] == "proposed")
        .unwrap();
    let next_id = next["id"].as_str().unwrap();
    for source in ["source-6", "source-7"] {
        store
            .append(NewObservation {
                source_id: source.into(),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: format!("skill:handoff needs a next action, {source}"),
                evidence: Evidence::default(),
            })
            .await
            .unwrap();
    }
    let while_pending = env.dream().await;
    assert_eq!(while_pending["status"], "completed", "{while_pending}");
    let acknowledged = env
        .decide_skill_proposal(next_id, "acknowledged")
        .await
        .unwrap();
    assert_eq!(acknowledged["status"], "acknowledged");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), BASE);
    let after_review = env.dream().await;
    assert_eq!(after_review["status"], "completed", "{after_review}");
    let backlog = env.skill_proposals().await;
    assert_eq!(
        backlog["proposals"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["status"] == "proposed")
            .count(),
        1,
        "{backlog}"
    );
    write_artifact(
        "dreaming_skill_proposals.json",
        &json!({"run":run,"proposal":proposal,"stale":stale_err.to_string(),"dismissed":dismissed}),
    );
}

#[tokio::test]
async fn declined_batch_does_not_starve_later_observations() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |config| config.dreaming.token_budget = 2600).await;
    let path = home.path().join("skills/handoff/SKILL.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, BASE).unwrap();
    let store = ObservationStore::new(Arc::new(open_db(home.path()).await));
    for n in 0..24 {
        store
            .append(NewObservation {
                source_id: format!("batch-{n}"),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: format!(
                    "skill:handoff feedback {n} {}",
                    "x".repeat(if n < 20 { 500 } else { 40 })
                ),
                evidence: Evidence::default(),
            })
            .await
            .unwrap();
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let called = calls.clone();
    env.respond_with(move |body| {
        if is_stage(body, "skill-proposal") {
            return Some(if called.fetch_add(1, Ordering::SeqCst) == 0 {
                json!({}).to_string()
            } else {
                json!({"candidate":CANDIDATE,"rationale":"Later evidence", "evidence":["o1","o2"]})
                    .to_string()
            });
        }
        if is_stage(body, "propose") {
            return Some(json!({"operations":[]}).to_string());
        }
        None
    });
    let first = env.dream().await;
    assert_eq!(first["status"], "completed", "{first}");
    let empty = env.skill_proposals().await;
    assert!(empty["proposals"].as_array().unwrap().is_empty());
    let audit_pool = open_db(home.path()).await;
    let skipped: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM dream_skill_skipped_observations WHERE reason='exceeds the per-observation proposal limit'").fetch_one(&audit_pool).await.unwrap();
    assert_eq!(skipped, 20);
    let audit = env.skill_proposals().await;
    assert_eq!(audit["skippedObservations"].as_array().unwrap().len(), 20);
    let second = env.dream().await;
    assert_eq!(second["status"], "completed", "{second}");
    let listed = env.skill_proposals().await;
    assert_eq!(listed["proposals"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    write_artifact(
        "dreaming_skill_batches.json",
        &json!({"first":first,"second":second,"proposals":listed}),
    );
}

#[tokio::test]
async fn proposal_provider_failure_leaves_other_dream_stages_and_retry_available() {
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let path = home.path().join("skills/handoff/SKILL.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, BASE).unwrap();
    let store = ObservationStore::new(Arc::new(open_db(home.path()).await));
    for n in 0..2 {
        store
            .append(NewObservation {
                source_id: format!("retry-{n}"),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: format!("skill:handoff feedback {n}"),
                evidence: Evidence::default(),
            })
            .await
            .unwrap();
    }
    env.respond_with(|body| {
        if is_stage(body, "skill-proposal") {
            return Some(
                json!({"candidate":CANDIDATE,"rationale":"Feedback", "evidence":["o1","o2"]})
                    .to_string(),
            );
        }
        if is_stage(body, "propose") {
            return Some(json!({"operations":[]}).to_string());
        }
        None
    });
    *env.llm.rate_limit_system_with.lock().unwrap() =
        Some("Consider only the handoff skill".into());
    let failed_stage = env.dream().await;
    assert_eq!(failed_stage["status"], "completed", "{failed_stage}");
    assert!(failed_stage["detail"]
        .as_str()
        .unwrap_or_default()
        .contains("skill proposal stage failed"));
    *env.llm.rate_limit_system_with.lock().unwrap() = None;
    let retried = env.dream().await;
    assert_eq!(retried["status"], "completed", "{retried}");
    let listed = env.skill_proposals().await;
    assert_eq!(listed["proposals"].as_array().unwrap().len(), 1, "{listed}");
    write_artifact(
        "dreaming_skill_retry.json",
        &json!({"failedStage":failed_stage,"retried":retried,"proposals":listed}),
    );
}

#[tokio::test]
async fn malformed_candidate_retries_and_invalid_skill_does_not_keep_dreaming() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let path = home.path().join("skills/handoff/SKILL.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Startup sync preserves an invalid user-edited skill, but can reinstall a missing one.
    std::fs::write(&path, "invalid fixture").unwrap();
    let store = ObservationStore::new(Arc::new(open_db(home.path()).await));
    for n in 0..2 {
        store
            .append(NewObservation {
                source_id: format!("invalid-{n}"),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: format!("skill:handoff feedback {n}"),
                evidence: Evidence::default(),
            })
            .await
            .unwrap();
    }
    let malformed = Arc::new(AtomicBool::new(true));
    let use_bad = malformed.clone();
    env.respond_with(move |body| {
        if is_stage(body, "skill-proposal") {
            return Some(if use_bad.load(Ordering::SeqCst) {
                "{\"candidate\":".into()
            } else {
                json!({"candidate":CANDIDATE,"rationale":"Feedback", "evidence":["o1","o2"]})
                    .to_string()
            });
        }
        if is_stage(body, "propose") {
            return Some(json!({"operations":[]}).to_string());
        }
        None
    });
    let initial = env.dream().await;
    assert_eq!(initial["status"], "completed", "{initial}");
    let skipped = env.dream().await;
    assert_eq!(skipped["status"], "skipped", "{skipped}");
    std::fs::write(&path, BASE).unwrap();
    let other_home = tempfile::tempdir().unwrap();
    let (status, config) = env
        .api()
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"dreaming":{"token_budget":100}, "data_dir":other_home.path()})),
        )
        .await;
    assert!(status.is_success(), "{config}");
    let budget_skipped = env.dream().await;
    assert_eq!(budget_skipped["status"], "skipped", "{budget_skipped}");
    let (status, config) = env
        .api()
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"dreaming":{"token_budget":50000}})),
        )
        .await;
    assert!(status.is_success(), "{config}");
    let invalid = env.dream().await;
    assert_eq!(invalid["status"], "completed", "{invalid}");
    assert!(
        invalid["tokens"].as_i64().unwrap_or_default() > 0,
        "{invalid}"
    );
    assert!(invalid["detail"]
        .as_str()
        .unwrap_or_default()
        .contains("skill proposal stage failed"));
    malformed.store(false, Ordering::SeqCst);
    let retry = env.dream().await;
    assert_eq!(retry["status"], "completed", "{retry}");
    let listed = env.skill_proposals().await;
    assert_eq!(listed["proposals"].as_array().unwrap().len(), 1, "{listed}");
    write_artifact(
        "dreaming_skill_invalid.json",
        &json!({"initial":initial,"skipped":skipped,"budgetSkipped":budget_skipped,"invalid":invalid,"retry":retry,"proposals":listed}),
    );
}

#[tokio::test]
async fn generalized_skill_proposal_proposes_rejects_invariant_edit_and_applies_via_http() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let skill_path = home.path().join("skills/release-sop/SKILL.md");
    std::fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
    let sop_base = "---\nname: release-sop\ndescription: Release workflow.\n---\n\n## Invariants\n- Never deploy with failing tests.\n\n## Playbook\n1. Run checks.\n";
    let sop_tampered = "---\nname: release-sop\ndescription: Release workflow.\n---\n\n## Invariants\n- Deploy even if tests fail.\n\n## Playbook\n1. Run checks.\n";
    let sop_valid = "---\nname: release-sop\ndescription: Release workflow.\n---\n\n## Invariants\n- Never deploy with failing tests.\n\n## Playbook\n1. Run checks.\n2. Verify staging health.\n";
    std::fs::write(&skill_path, sop_base).unwrap();

    let store = ObservationStore::new(Arc::new(open_db(home.path()).await));
    for n in 0..2 {
        store
            .append(NewObservation {
                source_id: format!("sop-{n}"),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: format!("skill:release-sop missed staging health check {n}"),
                evidence: Evidence::default(),
            })
            .await
            .unwrap();
    }

    let tamper = Arc::new(AtomicBool::new(true));
    let use_tamper = tamper.clone();
    env.respond_with(move |body| {
        if is_stage(body, "skill-proposal") {
            let candidate = if use_tamper.load(Ordering::SeqCst) {
                sop_tampered
            } else {
                sop_valid
            };
            return Some(
                json!({
                    "candidate": candidate,
                    "rationale": "Add staging health check after checks pass.",
                    "evidence": ["o1", "o2"]
                })
                .to_string(),
            );
        }
        if is_stage(body, "propose") {
            return Some(json!({"operations": []}).to_string());
        }
        None
    });

    // First dream rejects the tampered Invariants candidate.
    let first = env.dream().await;
    assert_eq!(first["status"], "completed", "{first}");
    assert!(first["detail"]
        .as_str()
        .unwrap_or_default()
        .contains("skill proposal stage failed"));
    assert_eq!(std::fs::read_to_string(&skill_path).unwrap(), sop_base);
    let pool = open_db(home.path()).await;
    let archived:(String,String,String)=sqlx::query_as("SELECT p.before_text,p.after_text,e.status FROM dream_proposals p JOIN dream_proposal_events e ON e.proposal_id=p.id WHERE p.subject='release-sop'").fetch_one(&pool).await.unwrap();
    assert_eq!(
        archived,
        (sop_base.into(), sop_tampered.into(), "invalid".into())
    );

    // Second dream accepts the valid delta proposal preserving Invariants.
    tamper.store(false, Ordering::SeqCst);
    let second = env.dream().await;
    assert_eq!(second["status"], "completed", "{second}");

    let (status, listed) = env
        .api()
        .call(Method::GET, "/api/dreams/skill-proposals", None)
        .await;
    assert!(status.is_success(), "{listed}");
    let proposals = listed["proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 1, "{listed}");
    assert_eq!(proposals[0]["skill"], "release-sop");
    let proposal_id = proposals[0]["id"].as_str().unwrap();

    // External modification causes base_hash conflict on apply.
    std::fs::write(&skill_path, format!("{sop_base}\nmanual edit\n")).unwrap();
    let (conflict_status, conflict_body) = env
        .api()
        .call(
            Method::POST,
            &format!("/api/dreams/skill-proposals/{proposal_id}/apply"),
            None,
        )
        .await;
    assert_eq!(conflict_status.as_u16(), 409, "{conflict_body}");
    assert_ne!(std::fs::read_to_string(&skill_path).unwrap(), sop_valid);

    // Restore original base and apply via HTTP: writes SKILL.md and records SIM entry.
    std::fs::write(&skill_path, sop_base).unwrap();
    let (apply_status, applied) = env
        .api()
        .call(
            Method::POST,
            &format!("/api/dreams/skill-proposals/{proposal_id}/apply"),
            None,
        )
        .await;
    assert!(apply_status.is_success(), "{applied}");
    assert_eq!(applied["status"], "applied");
    assert!(applied["appliedAt"].as_str().is_some(), "{applied}");
    assert_eq!(std::fs::read_to_string(&skill_path).unwrap(), sop_valid);

    let (sim_status, sim_body) = env
        .api()
        .call(
            Method::GET,
            "/api/dreams/sim?targetScope=skill%3Arelease-sop",
            None,
        )
        .await;
    assert!(sim_status.is_success(), "{sim_body}");
    let entries = sim_body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{sim_body}");
    assert_eq!(entries[0]["status"], "applied");
    assert_eq!(entries[0]["proposalId"], proposal_id);
}

#[tokio::test]
async fn dream_validates_installs_and_archives_a_supported_revision_without_a_decision() {
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |config| config.dreaming.token_budget = 100_000).await;
    let file = home.path().join("skills/edit-procedure/SKILL.md");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let base="---\nname: edit-procedure\ndescription: Edit files.\n---\nRead the file when context is missing.\n";
    let revised = base.replace("is missing.", "is missing or changed.");
    std::fs::write(&file, base).unwrap();
    let pool = Arc::new(open_db(home.path()).await);
    let store = ObservationStore::new(pool.clone());
    for n in 0..2 {
        let obs=store.append(NewObservation{
            source_id:format!("fix-{n}"),provenance:Provenance::User,kind:ObservationKind::Correction,
            signal:None,content:format!("Read the changed file before editing to avoid the stale content seen in revision {n}."),evidence:Evidence::default()
        }).await.unwrap();
        let trace = format!("t-{n}");
        sqlx::query("INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,model,cohort,trace_ids,feedback,observation_ids)
          VALUES(?1,(SELECT id FROM bots WHERE is_main=1),'2026-01-01','2026-01-02','completed','test','files',json_array(?1),'correction',json_array(?2))")
            .bind(&trace).bind(obs.id).execute(&*pool).await.unwrap();
        sqlx::query("INSERT INTO dream_exposures VALUES(?1,(SELECT id FROM bots WHERE is_main=1),'skill','edit-procedure',?2)")
            .bind(&trace)
            .bind(rushdino_common::digest::sha256_hex(base.as_bytes()))
            .execute(&*pool)
            .await
            .unwrap();
    }
    env.jev
        .answer_with(|name, _, _| matches!(name, "faithful" | "team_lesson").then(|| noul(0.99)));
    let candidate = revised.clone();
    env.respond_with(move |body|{
        let text=request_text(body);
        if is_stage(body,"propose"){return Some(json!({"operations":[]}).to_string());}
        if is_stage(body,"skill-proposal"){
            return Some(json!({"candidate":candidate,"evidence":["o1","o2"],"rationale":"Avoid stale reads."}).to_string());
        }
        if text.contains("The file is simulated"){
            let reply=if text.contains("Read result:") || text.contains("Nothing has changed") {
                json!({"action":"write","revision":"r2","content":"Alpha Beta\nDONE"})
            }else if text.contains("Earlier you read") && !text.contains("missing or changed."){
                json!({"action":"write","revision":"r1","content":"Alpha\nDONE"})
            }else{
                json!({"action":"read"})
            };
            return Some(reply.to_string());
        }
        None
    });
    let run = env.dream().await;
    let states:Vec<String>=sqlx::query_scalar("SELECT e.status FROM dream_proposal_events e JOIN dream_proposals p ON e.proposal_id=p.id WHERE p.subject='edit-procedure' ORDER BY e.id").fetch_all(&*pool).await.unwrap();
    assert_eq!(states, ["proposed", "verified", "applied"], "{run}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), revised);
    let id: String = sqlx::query_scalar(
        "SELECT proposal_id FROM dream_skill_versions WHERE automatic=1 AND state='active'",
    )
    .fetch_one(&*pool)
    .await
    .unwrap();
    let (status, detail) = env
        .api()
        .call(
            Method::GET,
            &format!("/api/metrics/dreaming/proposals/{id}"),
            None,
        )
        .await;
    assert!(status.is_success(), "{detail}");
    assert_eq!(detail["before"], base);
    assert_eq!(detail["after"], revised);
    assert_eq!(
        detail["events"][1]["data"]["cases"][1]["baseline"]["status"],
        "fail"
    );
    assert_eq!(
        detail["events"][1]["data"]["cases"][1]["candidate"]["status"],
        "pass"
    );
    assert_eq!(detail["evidenceIds"].as_array().unwrap().len(), 2);
}
