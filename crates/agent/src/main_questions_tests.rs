use super::key_of;

#[test]
fn questions_that_differ_only_in_symbols_are_different_questions() {
    assert_ne!(
        key_of("What C++ version should we target?"),
        key_of("What C# version should we target?")
    );
}

#[test]
fn a_repeat_differing_in_case_spacing_or_final_punctuation_is_the_same_question() {
    assert_eq!(
        key_of("Which editor does the user prefer?"),
        key_of("which  editor does the user prefer")
    );
}
