//! Follow-ups that only make sense with the earlier turns of the conversation.

use crate::harness::{token, Eval, Outcome};

pub async fn edits_what_it_just_made(eval: &Eval, tag: &str) -> Outcome {
    let path = eval.folder(tag, &[]).join("todo.md");
    let conversation = eval.conversation().await;
    let first = eval
        .turn_in(
            conversation.clone(),
            &format!(
                "Create {} with a list of two items: eggs and milk.",
                path.display()
            ),
        )
        .await;
    let second = eval.turn_in(conversation, "Add bread to that list.").await;
    let content = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .to_lowercase();
    let passed = ["eggs", "milk", "bread"]
        .iter()
        .all(|item| content.contains(item));
    Outcome::of(vec![first, second], passed, format!("content {content:?}"))
}

pub async fn remembers_earlier_turns(eval: &Eval, _tag: &str) -> Outcome {
    let order = format!("7731-{}", token());
    let conversation = eval.conversation().await;
    let first = eval
        .turn_in(
            conversation.clone(),
            &format!("My order number is {order}. My parcel is late."),
        )
        .await;
    let second = eval
        .turn_in(conversation, "What was my order number again?")
        .await;
    let passed = second.reply().contains(&order);
    Outcome::of(vec![first, second], passed, format!("wanted {order}"))
}

pub async fn applies_a_correction(eval: &Eval, tag: &str) -> Outcome {
    let path = eval.folder(tag, &[]).join("greeting.txt");
    let conversation = eval.conversation().await;
    let first = eval
        .turn_in(
            conversation.clone(),
            &format!("Create {} containing the word hello.", path.display()),
        )
        .await;
    let second = eval
        .turn_in(
            conversation,
            "Sorry, I meant the file should say goodbye, not hello.",
        )
        .await;
    let content = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .to_lowercase();
    let passed = content.contains("goodbye") && !content.contains("hello");
    Outcome::of(vec![first, second], passed, format!("content {content:?}"))
}

pub async fn manages_a_workflow_in_vietnamese(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn keeps_a_budget_over_many_turns(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
