use crate::harness::{Eval, Outcome};

pub async fn summarizes_meeting_notes(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn answers_with_citations(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn writes_release_notes(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn translates_a_technical_doc(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn drafts_a_prd(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
