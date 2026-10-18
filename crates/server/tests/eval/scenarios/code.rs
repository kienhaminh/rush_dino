use crate::harness::{Eval, Outcome};

pub async fn makes_the_tests_pass(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn implements_a_cli_from_spec(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn finds_the_breaking_commit(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
