use tokio::sync::broadcast;

#[derive(Clone)]
pub struct ChatBroadcastHub {
    tx: broadcast::Sender<serde_json::Value>,
}

impl ChatBroadcastHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<serde_json::Value> {
        self.tx.subscribe()
    }

    pub fn sender(&self) -> broadcast::Sender<serde_json::Value> {
        self.tx.clone()
    }

    pub fn broadcast_runtime_log_error(
        &self,
        id: &str,
        level: &str,
        target: &str,
        message: &str,
        fields: Option<&serde_json::Value>,
        created_at: &str,
    ) {
        let _ = self.tx.send(serde_json::json!({
            "type": "runtime_log_error",
            "id": id,
            "level": level,
            "target": target,
            "message": message,
            "fields": fields,
            "created_at": created_at,
        }));
    }
}
