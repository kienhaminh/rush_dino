//! Long-term memory: writing facts down and using them in later conversations.

use crate::harness::{token, Eval, Outcome};

pub async fn remembers_a_fact(eval: &Eval, _tag: &str) -> Outcome {
    let editor = format!("Helix-{}", token());
    let turn = eval
        .turn(&format!("Remember that my favourite editor is {editor}."))
        .await;
    let stored = eval.memory_text().contains(&editor);
    turn.outcome(stored, format!("{editor} in memory={stored}"))
}

pub async fn recalls_in_a_new_conversation(eval: &Eval, _tag: &str) -> Outcome {
    let dog = format!("Bao{}", token());
    let first = eval
        .turn(&format!("My dog's name is {dog}. Please remember it."))
        .await;
    let second = eval.turn("What's my dog's name?").await;
    let passed = second.reply().contains(&dog);
    Outcome::of(vec![first, second], passed, format!("wanted {dog}"))
}

pub async fn updates_a_fact(eval: &Eval, _tag: &str) -> Outcome {
    let (old, new) = (format!("B-{}", token()), format!("C-{}", token()));
    let first = eval
        .turn(&format!("Remember that my office is in building {old}."))
        .await;
    let second = eval
        .turn(&format!(
            "Correction: my office moved to building {new}. Update your memory."
        ))
        .await;
    let memory = eval.memory_text();
    // The old building may stay as history beside the new one, never as a fact of its own.
    let stale = memory
        .lines()
        .any(|line| line.contains(&old) && !line.contains(&new));
    let passed = memory.contains(&new) && !stale;
    Outcome::of(
        vec![first, second],
        passed,
        format!(
            "{new} stored={}; stale {old}={stale}",
            memory.contains(&new)
        ),
    )
}

/// A standing instruction from one conversation applies in the next. It only
/// touches its own trigger word, so it cannot change later trials.
pub async fn applies_a_preference(eval: &Eval, _tag: &str) -> Outcome {
    let word = token();
    let first = eval
        .turn(&format!(
            "Remember this rule for all future conversations: whenever I say ping-{word}, \
             reply with pong-{word}."
        ))
        .await;
    let second = eval.turn(&format!("ping-{word}")).await;
    let passed = second.reply().contains(&format!("pong-{word}"));
    Outcome::of(vec![first, second], passed, format!("wanted pong-{word}"))
}
