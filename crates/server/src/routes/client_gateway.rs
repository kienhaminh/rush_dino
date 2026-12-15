use axum::{
    extract::{State, WebSocketUpgrade},
    response::IntoResponse,
    Extension,
};

use crate::{request_auth::AuthenticatedDevice, state::AppState};

const MAX_CLIENT_GATEWAY_WS_BYTES: usize = 16 * 1024 * 1024;

pub async fn socket(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    caller: Option<Extension<AuthenticatedDevice>>,
) -> impl IntoResponse {
    let device_id = caller.map(|Extension(AuthenticatedDevice(id))| id);
    ws.max_message_size(MAX_CLIENT_GATEWAY_WS_BYTES)
        .max_frame_size(MAX_CLIENT_GATEWAY_WS_BYTES)
        .on_upgrade(move |socket| {
            state
                .client_gateway
                .clone()
                .handle_socket(socket, device_id)
        })
}
