use super::*;
use rushdino_common::config::ModelRoutingCandidate;
use rushdino_providers::{
    types::{OpenAIAuth, ProviderConfig},
    ProviderService,
};

fn provider(base_url: Option<String>) -> Provider {
    ProviderService::from_config(&ProviderConfig::OpenAI {
        model: "gpt-6.1-terra".into(),
        auth: OpenAIAuth::ApiKey {
            api_key: "offline-fixture".into(),
        },
        base_url,
    })
    .unwrap()
}

fn roster() -> ModelRoutingConfig {
    ModelRoutingConfig {
        enabled: true,
        profile_id: "primary".into(),
        candidates: vec![
            ModelRoutingCandidate {
                model: "gpt-6.1-terra".into(),
                effort: "medium".into(),
                description: "Simple, bounded work at lower cost".into(),
            },
            ModelRoutingCandidate {
                model: "gpt-6.1-sol".into(),
                effort: "high".into(),
                description: "Difficult multi-step work".into(),
            },
        ],
    }
}

#[test]
fn routing_is_opt_in_and_pins_connection_and_explicit_effort() {
    let p = provider(None);
    assert!(RoutingPolicy::new(&ModelRoutingConfig::default(), &p, "primary", None).is_none());
    let selected = RoutingPolicy::new(&roster(), &p, "primary", Some(ThinkingLevel::High)).unwrap();
    assert_eq!(selected.candidates.len(), 1);
    assert_eq!(selected.candidates[0].plan.model, "gpt-6.1-sol");
    assert_eq!(selected.candidates[0].plan.effort, ThinkingLevel::High);
    for (p, id) in [
        (provider(None), "other"),
        (
            provider(Some("https://gateway.example/v1".into())),
            "primary",
        ),
    ] {
        let policy = RoutingPolicy::new(&roster(), &p, id, None).unwrap();
        assert!(policy.candidates.is_empty());
        assert!(policy.unavailable.is_some());
    }
    let mut invalid = roster();
    invalid.candidates[1].effort = "invented".into();
    assert_eq!(
        RoutingPolicy::new(&invalid, &provider(None), "primary", None)
            .unwrap()
            .unavailable
            .as_deref(),
        Some("invalid_roster")
    );
}

#[tokio::test]
async fn terra_and_luna_routing_floor_filters_pairs_without_rewriting_fallback() {
    let p = provider(None);
    for model in [
        "gpt-6.1-terra",
        "gpt-5.6-terra",
        "gpt-6-luna",
        "gpt-5.6-luna",
    ] {
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            let mut config = roster();
            config.candidates[0].model = model.into();
            config.candidates[0].effort = effort.into();
            config.candidates[1].effort = "low".into();
            let policy = RoutingPolicy::new(&config, &p, "primary", None).unwrap();
            // Filtering a small-model pair must not discard a valid Sol/low pair.
            assert!(policy.unavailable.is_none(), "{model}/{effort}");
            assert_eq!(policy.candidates.len(), if effort == "low" { 1 } else { 2 });
            let sol = policy.candidates.last().unwrap();
            assert_eq!(sol.plan.model, "gpt-6.1-sol");
            assert_eq!(sol.plan.effort, ThinkingLevel::Low);
            if effort != "low" {
                assert_eq!(policy.candidates[0].plan.model, model);
                assert_eq!(
                    policy.candidates[0].plan.effort.as_str(),
                    effort,
                    "eligible efforts must not be downgraded"
                );
            }
        }
        let mut config = roster();
        config.candidates.truncate(1);
        config.candidates[0].model = model.into();
        config.candidates[0].effort = "low".into();
        for pinned in [None, Some(ThinkingLevel::Low)] {
            let selection = Selection {
                policy: RoutingPolicy::new(&config, &p, "primary", pinned).unwrap(),
                baseline: ModelEffort {
                    model: model.into(),
                    effort: ThinkingLevel::Low,
                },
            };
            let result = selection.decide(None, json!({})).await;
            assert_eq!(result.reason, "no_eligible_pair", "{model}");
            assert_eq!(result.applied, selection.baseline);
        }
    }
}

#[test]
fn only_complete_consistent_distributions_can_change_the_plan() {
    let policy = RoutingPolicy::new(&roster(), &provider(None), "primary", None).unwrap();
    let valid = json!({"model":"jev-fixture", "answers":{
        "plan":{"type":"choice", "choice":"p1", "confidence":0.7,
            "probabilities":{"p0":0.1, "p1":0.8, "abstain":0.1}},
        "sufficient":{"type":"noul", "noul":0.9}
    }});
    assert_eq!(policy.interpret(&valid).unwrap().model, "gpt-6.1-sol");
    let mut cases = vec![];
    let mut v = valid.clone();
    v["answers"]["sufficient"]["noul"] = json!(0.79);
    cases.push(v);
    let mut v = valid.clone();
    v["answers"]["plan"]["probabilities"] = json!({"p0":0.26,"p1":0.74,"abstain":0.0});
    cases.push(v);
    let mut v = valid.clone();
    v["answers"]["plan"]["choice"] = json!("p0");
    cases.push(v);
    let mut v = valid.clone();
    v["answers"]["plan"]["probabilities"] = json!({"p1":0.8,"abstain":0.2});
    cases.push(v);
    let mut v = valid.clone();
    v["answers"]["plan"]["probabilities"]["p0"] = json!(-0.1);
    cases.push(v);
    let mut v = valid.clone();
    v["answers"]["plan"]["probabilities"]["foreign"] = json!(0.0);
    cases.push(v);
    let mut v = valid.clone();
    v["answers"]["plan"]["probabilities"]["p0"] = json!(0.9);
    cases.push(v);
    for v in cases {
        assert!(policy.interpret(&v).is_err(), "{v}");
    }
    let mut boundary = valid;
    boundary["answers"]["plan"]["probabilities"] = json!({"p0":0.2,"p1":0.75,"abstain":0.05});
    boundary["answers"]["sufficient"]["noul"] = json!(0.8);
    assert_eq!(
        policy.interpret(&boundary).unwrap().effort,
        ThinkingLevel::High
    );
}
