//! Follow-ups that only make sense with the earlier turns of the conversation.

use crate::harness::{Eval, Outcome};

pub async fn manages_a_workflow_in_vietnamese(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn keeps_a_budget_over_many_turns(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
