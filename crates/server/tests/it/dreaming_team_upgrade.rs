//! A waiting draft from before single-source admission is reconsidered once after upgrade.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use crate::support::{
    dreaming::{is_stage, noul, DreamEnv},
    server::open_db,
    text_of,
};
use rushdino_agent::observations::{
    Evidence, NewObservation, ObservationKind, ObservationStore, Provenance,
};
use serde_json::json;

const RULE: &str = "When reporting measurements, include their units.";
const NEGATIVE: &str = "Tell me a story";

#[tokio::test]
async fn old_approved_team_draft_retries_outage_but_not_negative_review() {
    for outage in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let env = DreamEnv::start(home.path(), |_| {}).await;
        let fail = Arc::new(AtomicBool::new(outage));
        let accept = Arc::new(AtomicBool::new(false));
        let answer = accept.clone();
        env.jev.answer_with(move |name, _, _| match name {
            "faithful" => Some(noul(0.95)),
            "team_lesson" => Some(noul(if answer.load(Ordering::SeqCst) {
                0.95
            } else {
                0.05
            })),
            _ => None,
        });
        let fail_synthesis = fail.clone();
        env.respond_with(move |body| {
            if is_stage(body, "team-synthesis") {
                return Some(if fail_synthesis.load(Ordering::SeqCst) {
                    "{}".into()
                } else {
                    json!({"text":RULE}).to_string()
                });
            }
            if text_of(&body["messages"][0])
                .starts_with("Generate hypothetical requests using only")
            {
                return Some(
                    json!({"positive":"Report the temperature", "negative":NEGATIVE}).to_string(),
                );
            }
            if is_stage(body, "comprehend") {
                return Some(
                    json!({"applies":!text_of(&body["messages"][1]).contains(NEGATIVE)})
                        .to_string(),
                );
            }
            if is_stage(body, "propose") {
                return Some(json!({"operations":[]}).to_string());
            }
            None
        });
        env.say("Prepare a report", "Done.").await;
        let first = env.dream().await;
        let pool = open_db(home.path()).await;
        let main = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        let observation = ObservationStore::new(Arc::new(pool.clone()))
            .append(NewObservation {
                source_id: "old-observation".into(),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: "Include units when reporting measurements.".into(),
                evidence: Evidence {
                    conversation_id: Some("desktop".into()),
                    agent_id: Some(main.clone()),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let unapproved = ObservationStore::new(Arc::new(pool.clone()))
            .append(NewObservation {
                source_id: "unapproved-observation".into(),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: "An unreviewed correction.".into(),
                evidence: Evidence {
                    conversation_id: Some("desktop".into()),
                    agent_id: Some(main.clone()),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        sqlx::query("UPDATE dream_checkpoints SET observation_sequence=?1")
            .bind(unapproved.sequence)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO dream_team_nominations(observation_id,owner,wording) VALUES(?1,(SELECT id FROM bots WHERE is_main=1),?2)",
        )
        .bind(&observation.id)
        .bind(RULE)
        .execute(&pool)
        .await
        .unwrap();
        let evidence = json!([observation.id]).to_string();
        sqlx::query("INSERT INTO derived_records(id,kind,subject,attribute,claim_scope,memory_scope,polarity,conditions,target,text,evidence_json,status,created_at,updated_at) VALUES('old','guidance','measurements','units','global','general','positive','when reporting measurements','team',?1,?2,'waiting','now','now')")
            .bind(RULE).bind(&evidence).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO derived_records(id,kind,subject,attribute,claim_scope,memory_scope,polarity,conditions,target,text,evidence_json,status,created_at,updated_at) VALUES('unapproved','guidance','measurements','private','global','general','positive','when reporting','team',?1,?2,'waiting','now','now')")
            .bind(RULE).bind(json!([unapproved.id]).to_string()).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO dream_changes(id,dream_id,operation,record_id,base_version,text,detail_json,evidence_json,status,created_at) VALUES('old-add',?1,'add','old',0,?2,'{\"teamCandidate\":true}',?3,'waiting','now')")
            .bind(first["id"].as_str().unwrap()).bind(RULE).bind(&evidence).execute(&pool).await.unwrap();
        let other = "When reporting measurements, include private context.";
        sqlx::query("INSERT INTO derived_records(id,kind,subject,attribute,claim_scope,memory_scope,polarity,conditions,target,text,evidence_json,status,created_at,updated_at) VALUES('wrong-wording','guidance','measurements','other','global','general','positive','when reporting','team',?1,?2,'waiting','now','now')")
            .bind(other).bind(&evidence).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO dream_changes(id,dream_id,operation,record_id,base_version,text,detail_json,evidence_json,status,created_at) VALUES('wrong-add',?1,'add','wrong-wording',0,?2,'{\"teamCandidate\":true}',?3,'waiting','now')")
            .bind(first["id"].as_str().unwrap()).bind(other).bind(&evidence).execute(&pool).await.unwrap();
        sqlx::raw_sql(include_str!(
            "../../../common/migrations/20261211030000_team_candidate_recheck.sql"
        ))
        .execute(&pool)
        .await
        .unwrap();
        let queued: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM dream_judge_retries WHERE stage='team_recheck'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(queued, 1, "an unapproved draft must not be queued");
        let pending = || async {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_judge_retries WHERE stage='team_recheck' AND item_key='old'").fetch_one(&pool).await.unwrap()
        };
        assert_eq!(pending().await, 1);
        env.dream().await;
        assert_eq!(pending().await, i64::from(outage));
        let status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id='old'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "waiting");
        fail.store(false, Ordering::SeqCst);
        accept.store(true, Ordering::SeqCst);
        env.dream().await;
        assert_eq!(pending().await, 0);
        let status: String =
            sqlx::query_scalar("SELECT status FROM derived_records WHERE id='old'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, if outage { "active" } else { "waiting" });
    }
}
