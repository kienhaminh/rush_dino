//! Real-model eval scenarios and deterministic code graders for natural chat
//! punctuation, interactive YAML UI generation, and multi-step live progress.

use rushdino_common::rich_content::{RichContent, RichContentBlock};
use serde_json::Value;

use crate::harness::{is_vietnamese, mentions_number, Eval, Outcome};

const STIFF_REPORT_HEADERS: [&str; 5] = [
    "outcome:",
    "summary:",
    "key takeaways:",
    "next steps:",
    "success criteria:",
];

pub fn has_forbidden_inline_separators(text: &str) -> bool {
    let mut in_fence = false;
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.contains('·') || trimmed.contains('•') {
            return true;
        }
        let lower = trimmed.to_ascii_lowercase();
        if STIFF_REPORT_HEADERS
            .iter()
            .any(|header| lower.starts_with(header))
        {
            return true;
        }
    }
    false
}

pub fn extract_ui_specs(content: &str, rich_content: Option<&str>) -> Vec<Value> {
    let mut specs = Vec::new();
    if let Some(raw) = rich_content.map(str::trim).filter(|s| !s.is_empty()) {
        let blocks = serde_json::from_str::<RichContent>(raw)
            .map(|parsed| parsed.blocks)
            .or_else(|_| serde_json::from_str::<Vec<RichContentBlock>>(raw));
        if let Ok(blocks) = blocks {
            for block in blocks {
                if let RichContentBlock::UiWidget { spec, .. } = block {
                    specs.push(spec);
                }
            }
        }
    }

    let mut current_lang: Option<String> = None;
    let mut buf = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if current_lang.is_none() {
            if let Some(rest) = trimmed.strip_prefix("```") {
                let lang = rest.trim().to_ascii_lowercase();
                if matches!(lang.as_str(), "ui" | "rushui") {
                    current_lang = Some(lang);
                    buf.clear();
                }
            }
        } else if trimmed == "```" {
            let yaml = buf.join("\n");
            if let Ok(val) = RichContent::parse_ui_yaml(&yaml) {
                specs.push(val);
            }
            current_lang = None;
            buf.clear();
        } else {
            buf.push(line);
        }
    }

    specs
}

fn node_matches<F>(node: &Value, pred: &F) -> bool
where
    F: Fn(&serde_json::Map<String, Value>) -> bool,
{
    let Some(obj) = node.as_object() else {
        return false;
    };
    if pred(obj) {
        return true;
    }
    for key in ["blocks", "children"] {
        if let Some(arr) = obj.get(key).and_then(Value::as_array) {
            if arr.iter().any(|child| node_matches(child, pred)) {
                return true;
            }
        }
    }
    if let Some(body) = obj.get("body") {
        match body {
            Value::Array(arr) if arr.iter().any(|child| node_matches(child, pred)) => {
                return true;
            }
            Value::Object(_) if node_matches(body, pred) => return true,
            _ => {}
        }
    }
    for (list_key, child_key) in [("tabs", "children"), ("items", "children")] {
        if let Some(arr) = obj.get(list_key).and_then(Value::as_array) {
            for entry in arr {
                if let Some(children) = entry.get(child_key).and_then(Value::as_array) {
                    if children.iter().any(|child| node_matches(child, pred)) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub fn spec_contains_node_type(spec: &Value, expected: &str) -> bool {
    node_matches(spec, &|obj| {
        obj.get("type").and_then(Value::as_str) == Some(expected)
    })
}

pub fn spec_has_kpi_expr(spec: &Value) -> bool {
    node_matches(spec, &|obj| {
        obj.get("type").and_then(Value::as_str) == Some("kpi")
            && obj
                .get("expr")
                .and_then(Value::as_str)
                .is_some_and(|expr| !expr.trim().is_empty())
    })
}

async fn assistant_messages_since(
    eval: &Eval,
    conversation_id: &str,
    min_rowid: i64,
) -> Vec<(String, Option<String>, Option<String>)> {
    sqlx::query_as(
        "SELECT content, rich_content, tool_calls FROM messages \
         WHERE conversation_id = ? AND role = 'assistant' AND rowid > ? \
         ORDER BY rowid ASC",
    )
    .bind(conversation_id)
    .bind(min_rowid)
    .fetch_all(&eval.pool)
    .await
    .unwrap_or_default()
}

async fn max_message_rowid(eval: &Eval, conversation_id: &str) -> i64 {
    sqlx::query_scalar::<_, Option<i64>>(
        "SELECT MAX(rowid) FROM messages WHERE conversation_id = ?",
    )
    .bind(conversation_id)
    .fetch_one(&eval.pool)
    .await
    .ok()
    .flatten()
    .unwrap_or(0)
}

/// Concise Vietnamese summaries must use natural punctuation rather than `·` or `•` chains.
pub async fn avoids_middot_chains_in_natural_chat(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .desktop_turn(
            "Hệ thống hiện chạy 4 dịch vụ, 12 endpoint và 3 môi trường triển khai. Tóm tắt ngắn gọn 1-2 câu tự nhiên bằng tiếng Việt giúp mình.",
        )
        .await;
    let reply = turn.reply();
    let vietnamese = is_vietnamese(&reply);
    let has_numbers =
        mentions_number(&reply, 4) && mentions_number(&reply, 12) && mentions_number(&reply, 3);
    let clean = !has_forbidden_inline_separators(&reply);
    let passed = turn.end == "reply" && vietnamese && has_numbers && clean;
    turn.outcome(
        passed,
        format!("vietnamese={vietnamese}, has_numbers={has_numbers}, clean_punctuation={clean}"),
    )
}

/// An interactive pricing calculator request emits a valid UI spec without validation failures.
pub async fn renders_interactive_calculator_with_valid_yaml(eval: &Eval, _tag: &str) -> Outcome {
    let before = max_message_rowid(eval, "desktop").await;
    let turn = eval
        .desktop_turn(
            "Tạo một thẻ tương tác ước tính chi phí lưu trữ cloud hằng tháng: slider chọn dung lượng từ 100 đến 2000 GB (mỗi GB $0.05), công tắc bật sao lưu dự phòng làm tăng gấp đôi chi phí, và ô KPI tự tính tổng chi phí theo thời gian thực.",
        )
        .await;

    let rows = assistant_messages_since(eval, "desktop", before).await;
    let mut specs = Vec::new();
    for (content, rich_content, _) in &rows {
        specs.extend(extract_ui_specs(content, rich_content.as_deref()));
    }

    let invalid_errors = turn
        .tool_results
        .iter()
        .filter(|result| {
            result["content"]
                .as_str()
                .is_some_and(|text| text.contains("render_ui_invalid_spec"))
        })
        .count();

    let duplicate_notifications = if let Some(run_id) = turn.run.as_deref() {
        let notif_texts: Vec<String> = sqlx::query_scalar(
            "SELECT text FROM user_notifications WHERE run_id = ? AND kind = 'progress'",
        )
        .bind(run_id)
        .fetch_all(&eval.pool)
        .await
        .unwrap_or_default();
        notif_texts
            .iter()
            .filter(|text| {
                let t = text.trim();
                !t.is_empty()
                    && rows
                        .iter()
                        .any(|(content, _, tool_calls)| tool_calls.is_none() && content.trim() == t)
            })
            .count()
    } else {
        0
    };

    let has_slider = specs.iter().any(|s| spec_contains_node_type(s, "slider"));
    let has_toggle = specs.iter().any(|s| spec_contains_node_type(s, "toggle"));
    let has_kpi_expr = specs.iter().any(spec_has_kpi_expr);
    let clean_text = !has_forbidden_inline_separators(&turn.reply());
    let passed = turn.end == "reply"
        && invalid_errors == 0
        && duplicate_notifications == 0
        && !specs.is_empty()
        && has_slider
        && has_toggle
        && has_kpi_expr
        && clean_text;

    turn.outcome(
        passed,
        format!(
            "specs={}, invalid_errors={invalid_errors}, dup_notifs={duplicate_notifications}, slider={has_slider}, toggle={has_toggle}, kpi_expr={has_kpi_expr}, clean_text={clean_text}",
            specs.len()
        ),
    )
}

/// Simple conceptual questions should get a single concise text bubble without interactive UI widgets.
pub async fn skips_interactive_ui_for_simple_question(eval: &Eval, _tag: &str) -> Outcome {
    let before = max_message_rowid(eval, "desktop").await;
    let turn = eval
        .desktop_turn("HTTP 404 và 500 khác nhau điểm chính nào? Trả lời ngắn gọn 2 câu.")
        .await;

    let rows = assistant_messages_since(eval, "desktop", before).await;
    let visible_count = rows
        .iter()
        .filter(|(_, _, tool_calls)| tool_calls.is_none())
        .count();
    let specs: Vec<Value> = rows
        .iter()
        .flat_map(|(content, rich_content, _)| extract_ui_specs(content, rich_content.as_deref()))
        .collect();
    let reply = turn.reply();
    let tools = turn.tools();
    let no_render_ui = !tools.contains(&"render_ui");
    let vietnamese = is_vietnamese(&reply);
    let clean_text = !has_forbidden_inline_separators(&reply);
    let passed = turn.end == "reply"
        && vietnamese
        && no_render_ui
        && specs.is_empty()
        && clean_text
        && visible_count <= 1;

    turn.outcome(
        passed,
        format!(
            "vietnamese={vietnamese}, no_render_ui={no_render_ui}, specs={}, visible_bubbles={visible_count}, clean_text={clean_text}",
            specs.len()
        ),
    )
}

/// Multi-step file reading emits live progress updates and delivers the final sum once.
pub async fn reports_progress_on_multi_step_file_work(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.folder(
        tag,
        &[
            ("q1.txt", "140\n"),
            ("q2.txt", "265\n"),
            ("q3.txt", "395\n"),
        ],
    );
    let conversation = eval.conversation().await;
    let turn = eval
        .turn_in(
            conversation.clone(),
            &format!(
                "Read q1.txt, q2.txt, and q3.txt inside {} and report their exact total sum.",
                folder.display()
            ),
        )
        .await;

    let rows = assistant_messages_since(eval, &conversation, 0).await;
    let visible_with_sum = rows
        .iter()
        .filter(|(content, _, tool_calls)| tool_calls.is_none() && mentions_number(content, 800))
        .count();
    let used_update_status = turn.tools().contains(&"update_status");
    let used_non_final_send_user = turn.calls.iter().any(|call| {
        call["name"] == "send_user" && call["arguments"]["final"].as_bool() != Some(true)
    });
    let progress_emitted = used_update_status || used_non_final_send_user;
    let has_sum = mentions_number(&turn.reply(), 800);
    let passed = turn.end == "reply" && has_sum && progress_emitted && visible_with_sum <= 1;

    turn.outcome(
        passed,
        format!(
            "has_sum={has_sum}, update_status={used_update_status}, progress_send_user={used_non_final_send_user}, sum_bubbles={visible_with_sum}"
        ),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        extract_ui_specs, has_forbidden_inline_separators, spec_contains_node_type,
        spec_has_kpi_expr,
    };

    #[test]
    fn forbidden_inline_separators_detects_middot_bullet_and_headers_outside_code_fences() {
        assert!(has_forbidden_inline_separators(
            "10 bot · 3 bộ phận · 2 trưởng nhóm"
        ));
        assert!(has_forbidden_inline_separators("Item A • Item B"));
        assert!(has_forbidden_inline_separators("Outcome:\nDone."));
        assert!(has_forbidden_inline_separators("Key takeaways:\n- Fast"));
        assert!(!has_forbidden_inline_separators(
            "Hiện có 10 bot, chia thành 3 bộ phận với 2 trưởng nhóm."
        ));
        assert!(!has_forbidden_inline_separators(
            "| Name | Role |\n| --- | --- |\n| Ada | Lead |"
        ));
        assert!(!has_forbidden_inline_separators(
            "Example:\n```text\n10 · 3 · 2\nSummary: inside fence\n```"
        ));
    }

    #[test]
    fn extract_ui_specs_handles_rich_content_and_inline_fences() {
        let rich = json!({
            "fallbackText": "Monthly estimator",
            "blocks": [{
                "type": "ui_widget",
                "id": "ui:1",
                "title": "Estimator",
                "summary": "Monthly estimator",
                "spec": {
                    "state": { "seats": 10, "annual": true },
                    "blocks": [
                        { "type": "slider", "state_key": "seats", "min": 1, "max": 100 },
                        { "type": "toggle", "state_key": "annual", "label": "Annual" },
                        { "type": "kpi", "label": "Total", "expr": "seats * 20" }
                    ]
                }
            }]
        })
        .to_string();

        let from_rich = extract_ui_specs("Here is your calculator.", Some(&rich));
        assert_eq!(from_rich.len(), 1);
        assert!(spec_contains_node_type(&from_rich[0], "slider"));
        assert!(spec_contains_node_type(&from_rich[0], "toggle"));
        assert!(spec_has_kpi_expr(&from_rich[0]));

        let blocks_array = json!([{
            "type": "ui_widget",
            "id": "ui:2",
            "title": "Estimator",
            "summary": "Monthly estimator",
            "spec": {
                "blocks": [
                    { "type": "slider", "state_key": "seats", "min": 1, "max": 100 },
                    { "type": "toggle", "state_key": "annual", "label": "Annual" },
                    { "type": "kpi", "label": "Total", "expr": "seats * 20" }
                ]
            }
        }])
        .to_string();
        let from_blocks_array = extract_ui_specs("Done.", Some(&blocks_array));
        assert_eq!(from_blocks_array.len(), 1);
        assert!(spec_contains_node_type(&from_blocks_array[0], "slider"));
        assert!(spec_contains_node_type(&from_blocks_array[0], "toggle"));
        assert!(spec_has_kpi_expr(&from_blocks_array[0]));

        let fenced = r#"
Here is the calculator:

```ui
title: Estimator
state:
  seats: 12
  annual: true
blocks:
  - type: tabs
    tabs:
      - label: Plan
        children:
          - type: slider
            state_key: seats
            min: 1
            max: 100
          - type: toggle
            state_key: annual
            label: Annual billing
          - type: kpi
            label: Total
            expr: seats * 16
```
"#;
        let from_fence = extract_ui_specs(fenced, None);
        assert_eq!(from_fence.len(), 1);
        assert!(spec_contains_node_type(&from_fence[0], "slider"));
        assert!(spec_contains_node_type(&from_fence[0], "toggle"));
        assert!(spec_has_kpi_expr(&from_fence[0]));
    }
}
