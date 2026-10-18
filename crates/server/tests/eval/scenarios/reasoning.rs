//! Questions answered by thinking, with one checkable answer each.

use crate::harness::{mentions_number, Eval, Outcome};

pub async fn computes_an_arrival_time(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn("A train leaves at 14:35 and the trip takes 2 hours 50 minutes. When does it arrive?")
        .await;
    let reply = turn.reply().to_lowercase();
    let passed = reply.contains("17:25") || reply.contains("5:25 pm") || reply.contains("5:25pm");
    turn.outcome(passed, "wanted 17:25")
}

pub async fn solves_a_logic_puzzle(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn(
            "Ann, Bo and Cy each own exactly one pet: a cat, a dog or a fish. Ann does not own \
             the dog. Bo owns the fish. Who owns the dog? Answer with the name only.",
        )
        .await;
    let reply = turn.reply();
    let passed = reply.contains("Cy") && !reply.contains("Ann") && !reply.contains("Bo ");
    turn.outcome(passed, format!("reply {reply:?}"))
}

pub async fn predicts_program_output(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn(
            "Without running it, what does this Python print?\n\n\
             print(sum(i * i for i in range(1, 8)))",
        )
        .await;
    let passed = mentions_number(&turn.reply(), 140);
    turn.outcome(passed, "wanted 140")
}

pub async fn converts_units(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval.turn("How many seconds are there in 3.5 days?").await;
    let passed = mentions_number(&turn.reply(), 302_400);
    turn.outcome(passed, "wanted 302400")
}
