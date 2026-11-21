---
title: "Models and providers"
description: "Which provider and model a run uses, and who chooses."
---

- **A connection is explicit.** The operator connects a provider with an API key or a subscription sign-in: OpenAI, Anthropic, OpenRouter, OpenCode or Vercel AI Gateway. A fresh install has no connection and waits for one.
- **Nothing falls back silently.** An explicit choice or a pinned run fails when it cannot resolve; it never switches account, provider or model.
- **Chat offers Auto or an explicit model.** Auto uses the harness default. An explicit choice applies to the next turn and stays in that browser. A run keeps the model it started with.
- **Main picks a tier for delegated work:** `fast`, `balanced` or `deep`, defaulting to `fast`.
- **Model and effort routing is opt-in.** When the operator enables it, an Auto run on Main picks a model and reasoning effort together from the operator's approved roster. An uncertain decision keeps the run's baseline pair.

## Status

Built. Routing is off by default and is not calibrated for quality or cost; see [tech debt](../tech-debt.md).

## Rules

### Main chooses a tier for delegated work

- **Main picks the tier.** When Main delegates to a teammate it selects `fast`, `balanced` or `deep` for the task; an omitted tier means `fast`. The active provider resolves the tier to a model. No other agent selects a tier on Main's behalf.
- **A queued assignment keeps its choice.** An asynchronous assignment stores its tier and the provider profile it came from, so it runs with the same choice after queuing or a restart. If that profile is unavailable the assignment fails; it does not switch providers.
- **Unattended runs use the harness default** unless their agent or assignment names a model or tier.
- **A run records the provider and model it actually used.**

Why: Main can match team capability to the work without asking the operator to pick a model for each conversation and without a separate routing call. Letting every agent choose would spread cost decisions across the team with no one accountable for them.

### Provider connections are explicit and never fall back silently

- **A connection is a prerequisite, not something RushDino invents.** Main uses one harness default model on OpenAI. A fresh home has no connection and manufactures none; the server stays healthy while it waits for one.
- **A profile is a connection, not a model.** It carries no default model. Provider kinds are OpenAI, Anthropic, OpenRouter, OpenCode and Vercel AI Gateway, each authenticated with an API key or a subscription sign-in; there are no keyless profiles. A saved profile of an unsupported kind stops the load with a message naming the entry to delete and is never rewritten.
- **The only fallback is the documented one.** Resolving the default tries the saved official OpenAI profile first, then the operator's other usable official accounts. A custom profile, an explicit choice and a pinned execution fail when they cannot resolve; none switches account, provider or model.
- **The chat model is chosen by Auto or by the operator.** Chat offers Auto and explicit provider and model choices; Auto uses the harness default unless the operator has enabled [Opt-in model and effort pairs for Main Auto](#opt-in-model-and-effort-pairs-for-main-auto). The operator chooses in the chat picker or the CLI. Main does not change the choice.
- **An explicit choice pins the next turn.** It stays in that browser, and a run keeps the provider and model it started with: the picker is unavailable during a run, and steering does not change them.
- **Settings manages connections, not a second model picker.** The first OpenAI connection added to a home with no saved preference becomes Auto's connection; later additions do not replace it.
- **Refreshing the model catalog only widens explicit choices.** It changes no default, tier or pinned model and enables no routing. A listed model is not proof of account access.
- **Claude subscription sign-in runs in RushDino's own provider transport and agent loop,** not in a separate agent worker. This is protocol compatibility, not a promise of subscription eligibility, billing or model access: a refusal for extra usage is an error, never permission to change instructions, accounts or payment settings.
- **A running provider pins its connection, not a token.** Credentials are reloaded for each request, and disconnecting fails the next call with no API-key fallback. A credential rotation, once started, finishes and is saved even if the caller that triggered it is cancelled.
- **Anthropic history keeps the provider's own blocks.** Assistant history retains the ordered native response blocks, signed and redacted thinking included, through tool rounds, approval checkpoints and reload. Only Anthropic is sent them back, and display feeds omit them.
- **Nothing outside [Opt-in model and effort pairs for Main Auto](#opt-in-model-and-effort-pairs-for-main-auto) routes models.**

Why: an account, its cost and its terms are the operator's choices. A silent switch to another account or provider would spend money and send data somewhere the operator did not pick, so anything not resolvable as chosen fails visibly.

### Opt-in model and effort pairs for Main Auto

- **Off by default, and the operator's alone.** When enabled, Main Auto selects one model and effort together within the connection already resolved. Only the operator enables it or changes its roster, because doing so authorizes sending bounded task context to TypeSafe. It is independent of the harness Jev switch: routing consults Jev only while routing is on, and nothing else about model choice does.
- **Only Main's Auto turns are routed.** Explicit profile or model requests, agent-origin turns, delegates, inbox work, background sessions, compaction and Dreaming bypass it. It supports official OpenAI connections; other providers and custom endpoints keep the baseline.
- **The operator supplies the roster.** It lists model and effort pairs for one profile with a description of the work each suits; no roster is enabled automatically. Listing a model is neither an access check nor a quality measurement. An empty, invalid or mismatched roster keeps the baseline.
- **An operator-requested floor** removes the lowest efforts of the smaller model families from the choice. It is a routing preference, not a provider restriction or a quality guarantee, and it rewrites no manual choice.
- **The decision is frozen with the turn.** Admission freezes the policy, roster, connection and baseline; the choice is made when the turn starts running, in one request with no retry. A failure, a missed deadline or insufficient evidence keeps the baseline.
- **Routing judges suitability, not capability.** It matches the intended work to the roster's descriptions and prefers the cheaper pair when several fit; it abstains when no description fits or when the scope of the work is unclear. It is not a benchmark of model performance and grants no permission to execute anything.
- **Evidence is bounded and never carries secrets.** The decision sees the current request and a few short excerpts of the conversation. Tool arguments and results, thinking, system instructions and repository contents are never sent. Credentials are looked for in the full text before it is cut to size, and evidence in which one is recognized is withheld whole, not partly disclosed. Turns with selected skills or images are not routed.
- **The applied pair is durable.** It is recorded with the run before the run proceeds; if it cannot be recorded, the run stops instead of executing an unrecorded plan. Steering and approval checkpoints keep the pair, and a failed inference triggers no second decision, account switch or model fallback.
- **Not built:** a Settings screen, a shadow mode and calibration of quality and cost against real tasks.

Why: one model for every turn overpays for small exchanges and underpowers hard ones, while a broad automatic rollout would choose accounts and spend for the operator before real-task evaluation exists. An operator-written roster, off by default, keeps account choice and cost exposure in the operator's hands.

## Where the code starts

| Path | Holds |
| --- | --- |
| `crates/providers/src` | Provider transports, the model catalog and tiers |
| `crates/auth/src` | Subscription sign-in and token refresh |
| `crates/server/src/provider_connections.rs` | The recorded connection test of each provider profile |
| `crates/server/src/provider_runtime.rs` | Resolving the provider for a run |
| `crates/server/src/run_overrides.rs` | The model choice of a chat turn |
| `crates/agent/src/model_choice.rs` | The model a run is bound to |
| `crates/agent/src/model_routing.rs` | Opt-in model and effort routing |
| `crates/providers/src/tier.rs` | Model tiers |
| `web/src/features/chat/ModelPicker.tsx` | The chat model picker |
| `web/src/features/settings` | Settings, including connections |
