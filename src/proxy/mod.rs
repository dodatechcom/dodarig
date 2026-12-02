pub mod session;
pub mod upstream;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, RwLock};
use tracing;

use crate::config::ProxyConfig;
use session::{ProxyShare, ProxyStats, Session};

#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: u64,
    pub address: String,
    pub extranonce_prefix: String,
    pub difficulty: u64,
    pub authorized: bool,
    pub user: String,
}

/// Shared proxy state accessible from the HTTP API.
pub struct ProxyState {
    pub stats: Arc<ProxyStats>,
    pub sessions: Arc<RwLock<Vec<SessionInfo>>>,
}

impl ProxyState {
    pub fn new() -> Self {
        Self {
            stats: Arc::new(ProxyStats::new()),
            sessions: Arc::new(RwLock::new(Vec::new())),
        }
    }
}

/// Run the proxy server: TCP listener + upstream pool connection.
pub async fn run(
    config: ProxyConfig,
    upstream_pool: upstream::UpstreamPool,
    proxy_state: Arc<ProxyState>,
) -> Result<(), crate::error::Error> {
    let listener = TcpListener::bind(format!("{}:{}", config.listen_address, config.listen_port))
        .await
        .map_err(|e| crate::error::Error::Config(format!("proxy bind: {e}")))?;
    tracing::info!(
        "proxy listening on {}:{}",
        config.listen_address,
        config.listen_port
    );

    let job_tx = upstream_pool.job_tx();
    let stats = proxy_state.stats.clone();

    // Spawn upstream connection
    {
        let mut up = upstream_pool;
        tokio::spawn(async move {
            up.run().await;
        });
    }

    // Share channel from downstream → upstream
    let (share_tx, mut share_rx) = mpsc::unbounded_channel::<ProxyShare>();

    // Share forwarding task
    let stats_clone2 = stats.clone();
    tokio::spawn(async move {
        while let Some(share) = share_rx.recv().await {
            stats_clone2.shares_submitted.fetch_add(1, Ordering::SeqCst);
            tracing::debug!(
                "proxy share: session={} job={} nonce={}",
                share.session_id, share.job_id, share.nonce
            );
        }
    });

    let mut next_session_id = 0u64;

    loop {
        let (stream, addr) = match listener.accept().await {
            Ok(conn) => conn,
            Err(e) => {
                tracing::warn!("proxy accept error: {e}");
                continue;
            }
        };

        let extranonce = format!(
            "{:08x}{:04x}",
            next_session_id,
            next_session_id
        );
        let difficulty = config.difficulty;
        let mut session = Session::new(next_session_id, stream, extranonce, difficulty);
        let mut job_rx = job_tx.subscribe();
        let share_tx_clone = share_tx.clone();
        let stats_clone = stats.clone();
        let sessions_clone = proxy_state.sessions.clone();

        stats.active_connections.fetch_add(1, Ordering::SeqCst);
        tracing::info!("proxy session {} connected: {}", next_session_id, addr);

        {
            let mut sessions = sessions_clone.write().await;
            sessions.push(SessionInfo {
                id: next_session_id,
                address: addr.to_string(),
                extranonce_prefix: session.extranonce_prefix.clone(),
                difficulty: session.difficulty,
                authorized: false,
                user: String::new(),
            });
        }

        tokio::spawn(async move {
            session.run(&mut job_rx, &share_tx_clone, &stats_clone).await;
            stats_clone.active_connections.fetch_sub(1, Ordering::SeqCst);
            {
                let mut sessions = sessions_clone.write().await;
                sessions.retain(|s| s.id != session.id);
            }
            tracing::info!("proxy session {} disconnected", session.id);
        });

        next_session_id += 1;
    }
}
