use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::list::*;
use crate::models::{AgentSummary, AvailableModel, ProviderProfileSummary};

fn profiles() -> Vec<ProviderProfileSummary> {
    [
        ("codex", "ChatGPT", "openai", "gpt-6.3-astra"),
        ("claude", "Claude Max", "anthropic", "claude-opus-5-5"),
        ("router", "OpenRouter", "openrouter", "deepseek/deepseek-v4"),
    ]
    .map(|(id, name, kind, model)| ProviderProfileSummary {
        id: id.to_owned(),
        name: name.to_owned(),
        provider_kind: kind.to_owned(),
        auth_method: None,
        base_url: None,
        default_model: model.to_owned(),
    })
    .to_vec()
}

fn models(list: Value) -> Vec<AvailableModel> {
    serde_json::from_value(list).unwrap()
}

/// Three providers: two short catalogs, and one long enough to fold.
fn catalog() -> Catalog {
    let mut router = vec![
        json!({"id": "deepseek/deepseek-v4", "name": "DeepSeek: V4", "released_at": 50}),
        json!({"id": "anthropic/claude-opus-5.5", "name": "Anthropic: Claude Opus 5.5"}),
        json!({"id": "qwen/qwen3-coder-480b:free", "name": "Qwen: Qwen3 Coder 480B (free)",
               "is_free": true, "openrouter": {"created_at": 70}}),
    ];
    router.extend((0..20).map(|n| json!({"id": format!("lab/other-{n}"), "released_at": n})));
    let models = HashMap::from([
        (
            "codex".to_owned(),
            models(json!([
                {"id": "gpt-6.3-astra", "name": "GPT-6.3 Astra"},
                {"id": "gpt-6.2-astra", "name": "GPT-6.2 Astra"},
                {"id": "gpt-6.2-sol", "name": "GPT-6.2 Sol"},
            ])),
        ),
        (
            "claude".to_owned(),
            models(json!([
                {"id": "claude-opus-4-6-20260301"},
                {"id": "claude-opus-5-5"},
                {"id": "claude-haiku-5-5"},
            ])),
        ),
        ("router".to_owned(), models(Value::Array(router))),
    ]);
    Catalog::read(&profiles(), &models, &HashSet::new())
}

fn choice(provider: &str, model: &str) -> Choice {
    (provider.to_owned(), model.to_owned())
}

fn used(provider: &str, model: &str) -> InUse {
    InUse {
        choice: choice(provider, model),
        bots: vec!["Dino".to_owned()],
    }
}

/// Each line as a person would read it.
fn read(catalog: &Catalog, rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|row| match *row {
            Row::InUse => "# In use".to_owned(),
            Row::Provider(ix) => format!("# {}", catalog.providers[ix].name),
            Row::Model { model, .. } => catalog.choice(model).1,
            Row::ShowAll(ix) => format!("all {}", catalog.providers[ix].count()),
            Row::Loading(_) => "loading".to_owned(),
            Row::Failed(_) => "failed".to_owned(),
            Row::Empty(_) => "empty".to_owned(),
        })
        .collect()
}

fn found(query: &str, in_use: &[InUse], spent: &[&str]) -> Vec<String> {
    let catalog = catalog();
    let spent: Vec<String> = spent.iter().map(|p| (*p).to_owned()).collect();
    read(&catalog, &catalog.search(query, in_use, &spent))
}

// Failure cases: a long catalog that buries the providers after it, or whose few are the first
// by letter; a chosen model that is folded away; what bots use left for the user to look for.
#[test]
fn catalog_rows_lists_in_use_first_and_folds_long_providers() {
    let catalog = catalog();
    let chosen = choice("router", "lab/other-3");
    let in_use = [
        used("router", "lab/other-3"),
        used("claude", "claude-opus-5-5"),
        used("codex", "a-model-that-is-gone"),
    ];
    let rows = catalog.rows(&in_use, Some(&chosen), &HashSet::new());
    assert_eq!(
        read(&catalog, &rows),
        [
            "# In use",
            "lab/other-3",
            "claude-opus-5-5",
            "# ChatGPT",
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "# Claude Max",
            "claude-opus-4-6-20260301",
            "claude-opus-5-5",
            "claude-haiku-5-5",
            "# OpenRouter",
            "lab/other-3",
            "deepseek/deepseek-v4",
            "qwen/qwen3-coder-480b:free",
            "lab/other-19",
            "lab/other-18",
            "all 23",
        ]
    );
    let whole = catalog.rows(&in_use, None, &HashSet::from(["router".to_owned()]));
    assert_eq!(whole.len(), 3 + 4 + 4 + 1 + 23);
    assert!(!whole.contains(&Row::ShowAll(2)));
}

// Failure cases: a list that fits says the same model twice; a provider that has not answered
// looks like one with no models.
#[test]
fn catalog_rows_omits_in_use_for_short_lists_and_shows_provider_states() {
    let known = HashMap::from([
        ("codex".to_owned(), models(json!([{"id": "gpt-6.3-astra"}]))),
        ("claude".to_owned(), Vec::new()),
    ]);
    let failed = HashSet::from(["router".to_owned()]);
    let in_use = [used("codex", "gpt-6.3-astra")];
    let catalog = Catalog::read(&profiles(), &known, &failed);
    let rows = catalog.rows(&in_use, None, &HashSet::new());
    assert_eq!(
        read(&catalog, &rows),
        [
            "# ChatGPT",
            "gpt-6.3-astra",
            "# Claude Max",
            "empty",
            "# OpenRouter",
            "failed"
        ]
    );
    let catalog = Catalog::read(&profiles(), &known, &HashSet::new());
    let rows = catalog.rows(&in_use, None, &HashSet::new());
    assert_eq!(rows.last(), Some(&Row::Loading(2)));
}

// Failure cases: a search that stays within one provider, or needs the name spelled as its
// maker spells it; an old version before the new one.
#[test]
fn catalog_search_matches_normalized_words_across_providers() {
    let both = ["claude-opus-5-5", "anthropic/claude-opus-5.5"];
    for query in [
        "opus 5",
        "Opus5.5",
        "opus 5.5",
        "claude-opus-5-5",
        "opus55",
        "5.5 opus",
    ] {
        assert_eq!(found(query, &[], &[])[..2], both, "{query}");
    }
    assert_eq!(
        found("opus", &[], &[]),
        [both[0], both[1], "claude-opus-4-6-20260301"]
    );
    assert_eq!(found("astra", &[], &[]), ["gpt-6.3-astra", "gpt-6.2-astra"]);
    // By provider, by maker and by price.
    assert_eq!(found("chatgpt sol", &[], &[]), ["gpt-6.2-sol"]);
    assert_eq!(found("deepseek", &[], &[]), ["deepseek/deepseek-v4"]);
    assert_eq!(found("free qwen", &[], &[]), ["qwen/qwen3-coder-480b:free"]);
    assert!(found("opus 6", &[], &[]).is_empty());
    assert!(found("…", &[], &[]).is_empty());
}

// Failure cases: a provider with no quota left stands before one that can answer; the model
// that bots use stands after its equals.
#[test]
fn catalog_search_prioritizes_in_use_models_and_available_providers() {
    assert_eq!(
        found(
            "opus 5",
            &[used("router", "anthropic/claude-opus-5.5")],
            &[]
        )[0],
        "anthropic/claude-opus-5.5"
    );
    assert_eq!(
        found("opus 5", &[], &["claude"]),
        ["anthropic/claude-opus-5.5", "claude-opus-5-5"]
    );
}

fn agent(id: &str, model: Option<&str>, resolved: Option<&str>) -> AgentSummary {
    serde_json::from_value(json!({
        "id": id, "name": id, "model": model, "resolvedModel": resolved,
        "profileId": model.map(|_| "claude"),
    }))
    .unwrap()
}

// Failure cases: a model listed once for each bot; the bot's own model after others'; a bot that
// saved no model left out.
#[test]
fn models_in_use_deduplicates_by_model_and_formats_bot_summary() {
    let agents = [
        agent("main", None, Some("gpt-6.3-astra")),
        agent("ada", Some("claude-opus-5-5"), None),
        agent("bo", Some("claude-opus-5-5"), None),
        agent("cy", Some("claude-haiku-5-5"), None),
        agent("new", None, None),
    ];
    let in_use = models_in_use(&agents, "cy", Some("codex"), |agent| agent.id.clone());
    let read: Vec<(&str, String)> = in_use
        .iter()
        .map(|used| (used.choice.1.as_str(), bots_line(&used.bots)))
        .collect();
    assert_eq!(
        read,
        [
            ("claude-haiku-5-5", "cy".to_owned()),
            ("claude-opus-5-5", "ada, bo".to_owned()),
            ("gpt-6.3-astra", "main".to_owned()),
        ]
    );
    let many = ["Dino", "Ada", "Bo", "Cy"].map(str::to_owned);
    assert_eq!(bots_line(&many), "Dino and 3 more");
}

/// The picker in a window, on the test's clock.
#[cfg(feature = "visual-snapshot")]
mod keys {
    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

    use super::super::*;
    use super::*;

    fn opened(cx: &mut TestAppContext) -> (Entity<ModelPicker>, &mut VisualTestContext) {
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            cx.new(|_| {
                let mut state = AppState::new_idle();
                state.provider_profiles = profiles();
                let list = |n: usize| {
                    let ids = (0..n).map(|n| json!({"id": format!("model-{n}")}));
                    models(Value::Array(ids.collect()))
                };
                state.provider_models = HashMap::from([
                    ("codex".to_owned(), list(3)),
                    ("claude".to_owned(), list(2)),
                    ("router".to_owned(), list(40)),
                ]);
                let mut dino = agent("main", Some("model-1"), None);
                dino.is_main = true;
                state.agents = vec![dino];
                state
            })
        });
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let picker = cx.new(|cx| {
                let mut picker = ModelPicker::new(state, window, cx);
                picker.set_open(true, window, cx);
                picker
            });
            made = Some(picker.clone());
            gpui_component::Root::new(picker, window, cx)
        });
        cx.run_until_parked();
        (made.unwrap(), cx)
    }

    fn highlight(picker: &Entity<ModelPicker>, cx: &mut VisualTestContext) -> Stop {
        cx.run_until_parked();
        cx.read(|cx| picker.read(cx).highlight.clone()).unwrap()
    }

    // Failure cases: the keys do nothing, or stop at a heading; a search leaves the highlight on
    // a line that is gone; Return on a folded catalog closes the picker.
    #[gpui::test]
    fn model_picker_keyboard_navigates_filters_and_expands_folded_catalog(cx: &mut TestAppContext) {
        let (picker, cx) = opened(cx);
        let claude = |n: usize| choice("claude", &format!("model-{n}"));
        assert_eq!(highlight(&picker, cx), Stop::Model(Place::InUse, claude(1)));
        cx.simulate_keystrokes("down");
        assert_eq!(
            highlight(&picker, cx),
            Stop::Model(Place::Provider, choice("codex", "model-0"))
        );
        cx.simulate_keystrokes("up up up");
        assert_eq!(highlight(&picker, cx), Stop::Model(Place::InUse, claude(1)));

        cx.simulate_input("claude");
        assert_eq!(highlight(&picker, cx), Stop::Model(Place::Found, claude(1)));
        cx.simulate_input(" nothing");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| picker.read(cx).highlight.clone()), None);
        cx.simulate_keystrokes("down");
        assert_eq!(highlight(&picker, cx), Stop::ManageProviders);

        for _ in 0.."claude nothing".len() {
            cx.simulate_keystrokes("backspace");
        }
        for _ in 0..40 {
            if highlight(&picker, cx) == Stop::ShowAll("router".to_owned()) {
                break;
            }
            cx.simulate_keystrokes("down");
        }
        cx.simulate_keystrokes("enter");
        assert_eq!(
            highlight(&picker, cx),
            Stop::Model(Place::Provider, choice("router", "model-0"))
        );
        cx.read(|cx| {
            let picker = picker.read(cx);
            assert!(picker.is_open());
            assert!(picker.rows.len() > 40);
            let row = picker.rows.iter().position(|row| *row == Row::Provider(2));
            let top = picker.scroll.0.borrow().base_handle.offset().y;
            assert_eq!(row.map(|row| -OPTION_HEIGHT * row as f32), Some(top));
        });
    }
}
