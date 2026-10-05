# ADR 0020: Select chat models per run and configure background work separately

## Decision

The chat picker keeps a local provider/model choice and sends it with each HTTP or
WebSocket chat request. Changing the picker does not write shared configuration or
change a provider's seed model. Auto chooses a tier within the selected provider;
synchronous delegates inherit the run's provider.

Unattended work uses the explicit `background_model` pair (`profile_id`, `model`)
in Providers settings. Inbox processing, cron, Plans, Telegram and knowledge graph
extraction wait until that choice resolves. Changing or clearing it does not
change the chat picker. Deleting its provider clears the choice.

A fresh home has no synthetic Ollama profile. The local server reports healthy
while waiting for a provider connection, with separate chat/background readiness
fields. The desktop shows “Connect a provider to start”.

Existing `default_profile_id` configurations are read as a background choice using
that profile's seed model. Subsequent saves write only `background_model`.

## Rationale

A global default coupled an interactive chat choice to unattended work. Explicit
run metadata makes concurrent provider choices independent and records the actual
model in traces, while a separate background choice keeps unattended routing
stable.
