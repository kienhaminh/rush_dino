# ADR 0025: Persist Main chat's model picker on the server

Status: accepted

## Decision

The server saves `chat_model_choice` in `config.toml` through GET/PATCH `/api/config`. It contains a configured `profile_id` and an optional model override. Web and desktop load this shared preference at startup and save deliberate picker changes; choosing a manual model also saves Manual mode. A null override follows that profile's current default model. Profile removal clears its saved choice. Failed saves are shown to the user and restore the last confirmed selection.

This supersedes only ADR 0020's process-local picker. Execution still receives explicit profile/model overrides per run; the preference is not an implicit execution default and does not mutate provider seed models. Unattended work continues to use ADR 0021's run-derived selection. Saving a picker choice without sending a turn does not change unattended routing.

The web picker loads the server model catalog and saves selections immediately; sends wait for confirmation. Web polls server configuration to receive selections made by other clients. Desktop loads it at boot and during profile refresh. Clients fall back to an available profile when a saved profile cannot be found.

## Rationale

Browser storage and process-local state lose or isolate the user's selection across clients and restarts. Shared server configuration already owns persistent operator settings. Keeping picker persistence separate from execution preserves per-run routing and attribution.

## Amendment (ADR 0032)

The preference is now the execution default for runs that name no model ([ADR 0032](0032-runs-default-to-the-main-chat-model.md)); per-run overrides still win.
