use std::sync::atomic::Ordering;
use std::time::Duration;
use axum::extract::ws::{WebSocket, WebSocketUpgrade, Message};
use axum::extract::State;
use axum::response::IntoResponse;
use serde_json::json;

use super::ApiState;

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<ApiState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(mut socket: WebSocket, state: ApiState) {
    let stats = state.stats;
    let config = state.config;

    let mut interval = tokio::time::interval(Duration::from_secs(1));

    loop {
        tokio::select! {
            _ = interval.tick() => {
                if !send_stats(&mut socket, &stats, &config).await {
                    break;
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

async fn send_stats(socket: &mut WebSocket, stats: &crate::telemetry::Stats, config: &crate::config::Config) -> bool {
    let uptime = stats.start_time.elapsed().as_secs();

    let threads: Vec<serde_json::Value> = (0..stats.thread_count())
        .map(|id| json!({
            "id": id,
            "hashrate": stats.thread_hashrate(id),
        }))
        .collect();

    let pool_info = config.pool.as_ref().map(|p| json!({
        "url": p.url,
        "user": p.user,
    }));

    let msg = json!({
        "hashrate": stats.hashrate(),
        "shares": {
            "accepted": stats.accepted_count(),
            "rejected": stats.rejected_count(),
            "devfee": stats.shares_devfee.load(Ordering::Relaxed),
        },
        "uptime_seconds": uptime,
        "pool": pool_info,
        "threads": threads,
        "version": env!("CARGO_PKG_VERSION"),
        "mode": config.randomx.mode,
        "algorithm": "RandomX",
        "paused": stats.is_paused(),
    });

    let text = msg.to_string();
    if socket.send(Message::Text(text.into())).await.is_err() {
        return false;
    }
    true
}
