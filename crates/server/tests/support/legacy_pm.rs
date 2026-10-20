//! A Project PM assignment as releases before Project Main sessions left it, seeded in SQL:
//! new Projects never get a PM, so this is the only way to drive a PM run.
use super::tool_llm::ToolHarness;

/// Seeds a legacy PM `rex` for `project`, a specialist `stego` and a queued request whose inbox
/// message is already processed; returns (PM session, specialist session, run, message). Set
/// the message `pending` to have the PM take it.
pub async fn seed_legacy_request(
    h: &ToolHarness,
    project: &str,
    outcome: &str,
) -> (String, String, String, String) {
    let pool = h.state.pool();
    let session = format!("legacy-pm-{outcome}");
    let specialist = format!("legacy-specialist-{outcome}");
    let run = format!("legacy-run-{outcome}");
    let message = format!("legacy-message-{outcome}");
    for id in [&session, &specialist] {
        sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,project_id,created_at,updated_at) VALUES (?,?,'agent','local','agent',?,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(id).bind(id).bind(&project).execute(pool.as_ref()).await.expect("legacy session");
    }
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant','Historical result',strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(format!("history-{outcome}")).bind(&session).execute(pool.as_ref()).await.expect("history");
    sqlx::query(
        "INSERT INTO project_pm (project_id,agent_id,session_id,state) VALUES (?,'rex',?,'ready')",
    )
    .bind(&project)
    .bind(&session)
    .execute(pool.as_ref())
    .await
    .expect("legacy PM");
    sqlx::query("INSERT INTO project_team_members (project_id,agent_id,session_id,role,manager_agent_id) VALUES (?,'rex',?,'pm',NULL),(?,'stego',?,'specialist','rex')")
        .bind(&project).bind(&session).bind(&project).bind(&specialist).execute(pool.as_ref()).await.expect("legacy memberships");
    sqlx::query("INSERT INTO runtime_runs (id,kind,state,source,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES (?,'assistant','queued','project_pm',?,?,'Legacy task','Review Project','ollama','recorded',strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(&run).bind(&session).bind(&session).execute(pool.as_ref()).await.expect("queued legacy run");
    sqlx::query("INSERT INTO runtime_run_projects (run_id,project_id,agent_id,session_id,origin_conversation_id) VALUES (?,?,'rex',?,'desktop')")
        .bind(&run).bind(&project).bind(&session).execute(pool.as_ref()).await.expect("Project binding");
    sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,state,queue_key,created_at) VALUES (?,'main','rex','Review Project','processed',?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(&message).bind(&session).execute(pool.as_ref()).await.expect("legacy inbox receipt");
    sqlx::query("INSERT INTO project_requests (message_id,run_id) VALUES (?,?)")
        .bind(&message)
        .bind(&run)
        .execute(pool.as_ref())
        .await
        .expect("legacy request");
    (session, specialist, run, message)
}
