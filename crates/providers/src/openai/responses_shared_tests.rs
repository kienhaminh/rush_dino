use super::normalize_responses_tool_call_id;

#[test]
fn composite_tool_ids_are_bounded_ascii_and_distinct_after_long_prefixes() {
    let repeated_call_id = "call_0".repeat(20);
    let first = format!("{repeated_call_id}|fc_{}é", "a".repeat(100));
    let second = format!("{repeated_call_id}|fc_{}ö", "a".repeat(100));

    let first_normalized = normalize_responses_tool_call_id(&first, true);
    let second_normalized = normalize_responses_tool_call_id(&second, true);
    let (first_call, first_item) = first_normalized.split_once('|').unwrap();
    let (second_call, second_item) = second_normalized.split_once('|').unwrap();

    assert_ne!(first_call, second_call);
    assert_ne!(first_item, second_item);
    for id in [first_call, first_item, second_call, second_item] {
        assert!(id.len() <= 64, "{id}");
        assert!(id.is_ascii(), "{id}");
    }
    assert!(first_item.starts_with("fc_"));
    assert!(second_item.starts_with("fc_"));
}
