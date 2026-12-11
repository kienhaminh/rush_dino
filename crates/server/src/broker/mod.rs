//! Local server implementation of the agent runtime's shell, user-input, and image brokers.

mod images;
mod shell;
mod user_input;

use std::{path::PathBuf, sync::Arc};

use rushdino_agent::AgentRuntime;
use rushdino_common::Result;

use crate::{
    config_store::ConfigStore, input_request_gate::InputRequestGate, local_cli::LocalCliProbe,
};

pub struct LocalSystemBroker {
    pub(super) input_request_gate: Arc<InputRequestGate>,
    pub(super) runtime: Arc<AgentRuntime>,
    pub(super) local_clis: LocalCliProbe,
    pub(super) config_store: Option<Arc<ConfigStore>>,
    pub(super) antigravity_active: tokio::sync::Mutex<()>,
    pub(super) codex_images: Option<Arc<crate::codex_images::CodexImageService>>,
    /// The proxy bots' commands connect through, so the egress log sees where they go.
    pub(super) egress: Option<Arc<crate::egress::EgressProxy>>,
}

impl LocalSystemBroker {
    pub fn new(input_request_gate: Arc<InputRequestGate>, runtime: Arc<AgentRuntime>) -> Self {
        Self {
            input_request_gate,
            runtime,
            local_clis: LocalCliProbe::from_config(&Default::default()),
            config_store: None,
            codex_images: None,
            egress: None,
            antigravity_active: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn with_local_clis(mut self, probe: LocalCliProbe) -> Self {
        self.local_clis = probe;
        self
    }

    pub(crate) fn with_egress(mut self, egress: Arc<crate::egress::EgressProxy>) -> Self {
        self.egress = Some(egress);
        self
    }

    pub(crate) fn with_config_store(mut self, config_store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(config_store);
        self
    }

    pub(super) fn live_local_clis(&self) -> Result<LocalCliProbe> {
        match &self.config_store {
            Some(store) => {
                let config = store.load_config()?;
                Ok(LocalCliProbe::from_config(&config.local_clis))
            }
            None => Ok(self.local_clis.clone()),
        }
    }

    pub(crate) fn with_codex_images(
        mut self,
        config_path: PathBuf,
        credentials_path: PathBuf,
        #[cfg(feature = "test-support")] scratch_in: crate::codex_images::ScratchInOverride,
    ) -> Self {
        self.codex_images = Some(Arc::new(crate::codex_images::CodexImageService::new(
            config_path,
            credentials_path,
            #[cfg(feature = "test-support")]
            scratch_in,
        )));
        self
    }
}

#[cfg(test)]
mod tests;
