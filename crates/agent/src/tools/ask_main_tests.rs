use super::{question_spec, QUESTION_CHARS};
use crate::input_validation::validate_input_spec;

#[test]
fn the_longest_question_an_agent_may_ask_can_be_put_to_the_user() {
    let question: String = "Which option does the user want? "
        .repeat(40)
        .chars()
        .take(QUESTION_CHARS)
        .collect();
    let spec = question_spec("scout", &question);

    validate_input_spec(&spec).expect("a valid question card");
    assert!(
        serde_json::to_string(&spec).unwrap().contains(&question),
        "the card shows the whole question"
    );
}
