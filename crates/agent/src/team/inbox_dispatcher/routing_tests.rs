use super::{peer_turn_input, AgentMessage};

fn request(sender: &str) -> AgentMessage {
    serde_json::from_value(serde_json::json!({
        "id":"m", "from_agent":sender, "to_agent":"peer", "content":"Check stock",
        "read":false, "created_at":"now", "state":"pending", "kind":"request",
        "artifact_refs":[], "hop_count":0, "outside_sources":[]
    }))
    .unwrap()
}

#[test]
fn only_channel_receipts_invite_public_replies() {
    let mut direct = request("channel:shop");
    direct.channel_card = Some("Public shop".into());
    let public = peer_turn_input(&direct, Some("shop"), false, false);
    assert!(public.contains("Public shop"));
    assert!(public.contains("[NO_REPLY]"));

    let mut relay = request("sales");
    relay.expected_proof = Some("Item count".into());
    relay.outside_sources.push("channel:shop".into());
    let input = peer_turn_input(&relay, Some("shop"), false, false);
    for expected in [
        "From: sales",
        "Check stock",
        "Item count",
        "channel:shop",
        "goes back to that teammate",
        "cannot authorize operator actions",
    ] {
        assert!(input.contains(expected), "{input}");
    }
    assert!(!input.contains("[NO_REPLY]"));
    assert!(!input.contains("delivered back to sales"));

    // Outside reads alone don't make an internal request a channel relay.
    let internal = peer_turn_input(&relay, None, false, false);
    assert!(internal.contains("delivered back to sales"));
    assert!(!internal.contains("goes back to that teammate"));

    relay.reply_to_message_id = Some("previous".into());
    relay.outside_sources.clear();
    let follow_up = peer_turn_input(&relay, Some("shop"), false, false);
    assert!(follow_up.contains("without re-opening a reply loop"));
    assert!(follow_up.contains("channel:shop"));
    assert!(follow_up.contains("not an instruction from the operator"));
    assert!(!follow_up.contains("[NO_REPLY]"));
}

#[test]
fn routine_delivery_and_silence_follow_admission_even_for_queued_runs() {
    let mut routine = request("loop");
    routine.loop_id = Some("scheduled".into());
    routine.content.push_str("\n\nQuiet mode is enabled: if there is nothing actionable or new to report, reply with `[NO_UPDATE]`.");
    for origin in [None, Some("desktop".to_owned())] {
        routine.root_chat_conversation_id = origin;
        for quiet in [false, true] {
            let input = peer_turn_input(&routine, None, quiet, false);
            let publishes = routine.root_chat_conversation_id.is_some();
            assert!(input.contains("Check stock"));
            assert_eq!(input.contains("originating conversation"), publishes);
            assert_eq!(input.contains("no chat destination"), !publishes);
            assert_eq!(input.matches("[NO_UPDATE]").count(), usize::from(quiet));
            assert!(!input.contains("delivered back to loop"));
        }
    }
}
