use axum::{
    extract::{State, WebSocketUpgrade},
    response::IntoResponse,
};

use crate::state::AppState;

const MAX_CLIENT_FS_WS_BYTES: usize = 16 * 1024 * 1024;

pub async fn socket(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.max_message_size(MAX_CLIENT_FS_WS_BYTES)
        .max_frame_size(MAX_CLIENT_FS_WS_BYTES)
        .on_upgrade(move |socket| state.client_fs.clone().handle_socket(socket))
}
