//! OpenCode Zen and Go models and the wire API each one speaks.
//!
//! Snapshot of the `opencode` and `opencode-go` providers on https://models.dev/api.json,
//! keeping only models served over OpenAI Chat Completions, OpenAI Responses or Anthropic
//! Messages. Gemini models are left out because RushDino has no Gemini transport.

use super::{OpenCodeApi, OpenCodeModel};

mod go;
mod zen;

pub(crate) use go::GO_MODELS;
pub(crate) use zen::ZEN_MODELS;

const fn model(
    id: &'static str,
    name: &'static str,
    api: OpenCodeApi,
    context_window: u32,
    reasoning: bool,
) -> OpenCodeModel {
    OpenCodeModel {
        id,
        name,
        api,
        context_window,
        reasoning,
    }
}
