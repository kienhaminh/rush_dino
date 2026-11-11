use super::question_in_observation;

#[test]
fn question_in_observation_parses_legacy_question_and_answer_text() {
    let content = "researcher asked Main: What is the release date? Answer: Next Tuesday.";
    assert_eq!(
        question_in_observation(content),
        Some("What is the release date?".to_owned())
    );
}

#[test]
fn question_in_observation_rejects_malformed_text() {
    assert_eq!(question_in_observation("Only a user correction."), None);
    assert_eq!(
        question_in_observation("researcher asked Main:  Answer: no question text"),
        None
    );
}
