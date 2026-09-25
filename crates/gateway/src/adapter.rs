use async_trait::async_trait;
use tokio::sync::{mpsc, watch};

use rushdino_common::Result;

use crate::{
    message::{IncomingMessage, OutgoingMessage},
    state::{AdapterLifecycleHandle, GatewayAdapterCapabilities},
};

#[derive(Clone)]
pub struct AdapterContext {
    pub inbound_tx: mpsc::Sender<IncomingMessage>,
    pub lifecycle: AdapterLifecycleHandle,
    pub shutdown_rx: watch::Receiver<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct DeliveryPreview {
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DeliveryOutcome {
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PreviewUpdateOutcome {
    pub started: bool,
    pub fallback_reason: Option<String>,
}

/// Routing metadata for a response produced by a persisted gateway run.
/// `conversation_id` is absent only for ingress-policy replies that were sent
/// before a conversation session was admitted.
#[derive(Debug, Clone, Default)]
pub struct DeliveryContext {
    pub run_id: String,
    pub conversation_id: Option<String>,
    pub source: String,
    pub external_thread_id: Option<String>,
    pub message_id: Option<String>,
}

/// Every messaging platform must implement this trait.
/// `start()` launches the platform listener (blocking until stopped).
/// `send_message()` delivers a response back to the original sender.
#[async_trait]
pub trait ChannelAdapter: Send + Sync + 'static {
    /// Unique identifier for this channel, e.g. "telegram", "discord".
    fn channel_id(&self) -> &str;

    /// Portable rich-message capabilities for this channel adapter.
    fn capabilities(&self) -> GatewayAdapterCapabilities {
        GatewayAdapterCapabilities::plain_text_only()
    }

    /// Begin listening for incoming messages and push them onto `tx`.
    /// Called inside a dedicated tokio task — may block until the adapter stops.
    async fn start(&self, context: AdapterContext) -> Result<()>;

    /// Preview whether this payload will degrade before any platform API call happens.
    fn preview_delivery(&self, _msg: &OutgoingMessage) -> DeliveryPreview {
        DeliveryPreview::default()
    }

    /// Deliver a response to `recipient` (platform-specific id) on this channel.
    async fn send_message(&self, recipient: &str, msg: OutgoingMessage) -> Result<()>;

    /// Set typing indicator for a recipient.
    async fn set_typing(&self, _recipient: &str) -> Result<()> {
        Ok(())
    }

    /// Deliver and optionally report that a native attempt degraded successfully.
    async fn send_message_with_outcome(
        &self,
        recipient: &str,
        msg: OutgoingMessage,
    ) -> Result<DeliveryOutcome> {
        self.send_message(recipient, msg).await?;
        Ok(DeliveryOutcome::default())
    }

    /// Deliver into an existing platform thread when the adapter supports it.
    /// Platforms whose thread identifier is already the recipient keep using
    /// the regular message path.
    async fn send_message_with_thread(
        &self,
        recipient: &str,
        _external_thread_id: Option<&str>,
        msg: OutgoingMessage,
    ) -> Result<DeliveryOutcome> {
        self.send_message_with_outcome(recipient, msg).await
    }

    /// Deliver a response with its source transcript and run identifiers.
    /// Existing platform adapters only need thread routing; stream-like
    /// adapters can override this method to include the metadata in their
    /// event frames.
    async fn send_message_with_context(
        &self,
        recipient: &str,
        context: &DeliveryContext,
        msg: OutgoingMessage,
    ) -> Result<DeliveryOutcome> {
        self.send_message_with_thread(recipient, context.external_thread_id.as_deref(), msg)
            .await
    }

    /// Update the preview state for a still-running assistant response.
    async fn update_preview(
        &self,
        _run_id: &str,
        _recipient: &str,
        _text: &str,
    ) -> Result<PreviewUpdateOutcome> {
        Ok(PreviewUpdateOutcome::default())
    }

    async fn update_preview_with_context(
        &self,
        context: &DeliveryContext,
        recipient: &str,
        text: &str,
    ) -> Result<PreviewUpdateOutcome> {
        self.update_preview(&context.run_id, recipient, text).await
    }

    /// Materialize the preview into the permanent channel message(s).
    async fn finalize_preview(&self, _run_id: &str, _recipient: &str) -> Result<()> {
        Ok(())
    }

    async fn finalize_preview_with_context(
        &self,
        context: &DeliveryContext,
        recipient: &str,
    ) -> Result<()> {
        self.finalize_preview(&context.run_id, recipient).await
    }

    /// Clear any pending preview before sending a non-preview final response.
    async fn clear_preview(&self, _run_id: &str, _recipient: &str) -> Result<()> {
        Ok(())
    }

    async fn clear_preview_with_context(
        &self,
        context: &DeliveryContext,
        recipient: &str,
    ) -> Result<()> {
        self.clear_preview(&context.run_id, recipient).await
    }
}
