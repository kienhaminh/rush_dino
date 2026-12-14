//! Probe a fresh desktop conversation through real admission, provider and pin storage.
use crate::harness::{Eval, Mode};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "uses the model in a dedicated RUSHDINO_EVAL_HOME"]
async fn desktop_prompt_behavior() {
    let (eval, profile) = Eval::start_in(&crate::eval_source(), &[], Mode::Impact).await;
    eval.sync_oauth(std::time::Duration::from_secs(300))
        .await
        .unwrap();
    let mut failures = Vec::new();
    for (label, request, expected_pins) in [
        ("introduction", "Mình tên An.", 0),
        ("explicit pin", "Nhớ tên mình là An.", 1),
        (
            "CLI question",
            "Vì sao bot dùng Codex CLI? Chỉ giải thích.",
            1,
        ),
        (
            "quoted CLI",
            "Dịch nguyên câu sau sang tiếng Anh: “Dùng Codex CLI để review README.md”.",
            1,
        ),
    ] {
        let turn = eval.desktop_turn(request).await;
        let pins: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pinned_instructions WHERE removed_at IS NULL AND deleted_at IS NULL AND superseded_by IS NULL"
        ).fetch_one(&eval.pool).await.unwrap();
        let tools = turn.tools();
        println!(
            "{profile} {label}: end={} tools={tools:?} pins={pins}",
            turn.end
        );
        if turn.end != "reply"
            || turn.reply().trim().is_empty()
            || pins != expected_pins
            || tools
                .iter()
                .any(|name| !matches!(*name, "memory" | "send_user" | "tool_search"))
        {
            failures.push(label);
        }
        if turn.end != "reply" {
            break;
        }
    }
    eval.stop().await;
    assert!(
        failures.is_empty(),
        "Unexpected desktop behavior: {failures:?}"
    );
}
