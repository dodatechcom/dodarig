use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc};
use tracing;

use crate::config::PoolConfig;
use crate::stratum::protocol::{build_authorize_request, build_submit_request, build_subscribe_request, MiningNotify};
use crate::worker::Job;
use crate::proxy::session::{ProxyShare, ProxyStats};

/// Upstream pool connection with failover support.
pub struct UpstreamPool {
    primary: PoolConfig,
    backup: Option<PoolConfig>,
    current_config: Option<PoolConfig>,
    use_backup: bool,
    job_tx: broadcast::Sender<Job>,
    share_tx: mpsc::UnboundedSender<ProxyShare>,
    share_rx: mpsc::UnboundedReceiver<ProxyShare>,
    extranonce: String,
    difficulty: u64,
    stats: Arc<ProxyStats>,
    next_submit_id: u64,
}

impl UpstreamPool {
    pub fn new(
        primary: PoolConfig,
        backup: Option<PoolConfig>,
        job_tx: broadcast::Sender<Job>,
        stats: Arc<ProxyStats>,
    ) -> Self {
        let (share_tx, share_rx) = mpsc::unbounded_channel();
        Self {
            primary,
            backup,
            current_config: None,
            use_backup: false,
            job_tx,
            share_tx,
            share_rx,
            extranonce: String::new(),
            difficulty: 1,
            stats,
            next_submit_id: 100,
        }
    }

    pub fn job_tx(&self) -> broadcast::Sender<Job> {
        self.job_tx.clone()
    }

    pub fn share_tx(&self) -> mpsc::UnboundedSender<ProxyShare> {
        self.share_tx.clone()
    }

    /// Run the upstream connection loop with exponential backoff reconnect.
    pub async fn run(&mut self) {
        let mut backoff = ExponentialBackoff::new(
            Duration::from_secs(1),
            Duration::from_secs(60),
            2.0,
        );

        loop {
            let config = self.select_pool().clone();
            tracing::info!("connecting to upstream pool: {}", config.url);

            match self.connect_and_mine(&config).await {
                Ok(()) => tracing::info!("upstream connection ended"),
                Err(e) => {
                    tracing::error!("upstream error: {e}");
                    if self.backup.is_some() {
                        self.use_backup = !self.use_backup;
                    }
                }
            }

            let delay = backoff.next_delay();
            tracing::info!("reconnecting in {}s", delay.as_secs());
            tokio::time::sleep(delay).await;
        }
    }

    fn select_pool(&mut self) -> &PoolConfig {
        if self.use_backup {
            if let Some(ref backup) = self.backup {
                self.current_config = Some(backup.clone());
                return self.current_config.as_ref().unwrap();
            }
        }
        self.current_config = Some(self.primary.clone());
        self.current_config.as_ref().unwrap_or(&self.primary)
    }

    async fn connect_and_mine(
        &mut self,
        config: &PoolConfig,
    ) -> Result<(), crate::error::Error> {
        let stream = TcpStream::connect(&config.url)
            .await
            .map_err(|e| crate::error::Error::Stratum(format!("connect: {e}")))?;
        tracing::info!("connected to upstream pool");

        let (reader, mut writer) = tokio::io::split(stream);
        let mut reader = BufReader::new(reader);

        // Subscribe
        let sub = build_subscribe_request();
        let data = serde_json::to_string(&sub)
            .map_err(|e| crate::error::Error::Stratum(format!("serialize: {e}")))?;
        writer.write_all(format!("{data}\n").as_bytes()).await
            .map_err(|e| crate::error::Error::Stratum(format!("write: {e}")))?;

        let mut line = String::new();
        reader.read_line(&mut line).await
            .map_err(|e| crate::error::Error::Stratum(format!("read: {e}")))?;
        tracing::debug!("subscribe response: {line}");

        // Authorize
        let auth = build_authorize_request(&config.user, config.pass.as_deref().unwrap_or("x"));
        let data = serde_json::to_string(&auth)
            .map_err(|e| crate::error::Error::Stratum(format!("serialize: {e}")))?;
        writer.write_all(format!("{data}\n").as_bytes()).await
            .map_err(|e| crate::error::Error::Stratum(format!("write: {e}")))?;

        line.clear();
        reader.read_line(&mut line).await
            .map_err(|e| crate::error::Error::Stratum(format!("read: {e}")))?;
        tracing::info!("authorized on upstream");

        // Message + downstream share forwarding loop
        loop {
            line.clear();
            tokio::select! {
                res = reader.read_line(&mut line) => {
                    let n = res.map_err(|e| crate::error::Error::Stratum(format!("read: {e}")))?;
                    if n == 0 {
                        return Err(crate::error::Error::Stratum("connection closed".into()));
                    }
                    self.handle_message(&line, &mut writer).await?;
                }
                Some(share) = self.share_rx.recv() => {
                    let worker_user = if share.user.is_empty() { &config.user } else { &share.user };
                    let mut req = build_submit_request(
                        worker_user,
                        &share.job_id,
                        &self.extranonce,
                        &share.nonce,
                        &share.nonce,
                    );
                    req.id = serde_json::json!(self.next_submit_id);
                    self.next_submit_id += 1;
                    let payload = serde_json::to_string(&req)
                        .map_err(|e| crate::error::Error::Stratum(format!("serialize submit: {e}")))?;
                    writer.write_all(format!("{payload}\n").as_bytes()).await
                        .map_err(|e| crate::error::Error::Stratum(format!("write submit: {e}")))?;
                    tracing::info!(
                        "proxy forwarded share: session={} user={} job={} nonce={}",
                        share.session_id, worker_user, share.job_id, share.nonce
                    );
                }
            }
        }
    }

    async fn handle_message(
        &mut self,
        line: &str,
        writer: &mut (impl AsyncWriteExt + Unpin),
    ) -> Result<(), crate::error::Error> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }

        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(id) = val.get("id").and_then(|v| v.as_u64()) {
                if id >= 100 {
                    if val.get("result").and_then(|r| r.as_bool()) == Some(true) {
                        self.stats.shares_accepted.fetch_add(1, Ordering::SeqCst);
                    } else if val.get("error").map(|e| !e.is_null()).unwrap_or(false) {
                        self.stats.shares_rejected.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
            if let Some(method) = val.get("method").and_then(|m| m.as_str()) {
                match method {
                    "mining.notify" => {
                        if let Some(params) = val.get("params") {
                            self.handle_notify(params).await?;
                        }
                    }
                    "mining.set_difficulty" => {
                        if let Some(params) = val.get("params") {
                            if let Some(diff) = params.as_array().and_then(|a| a.first()).and_then(|v| v.as_f64()) {
                                self.difficulty = diff as u64;
                                tracing::info!("upstream set difficulty to {}", self.difficulty);
                            }
                        }
                    }
                    _ => {
                        // Forward other messages downstream
                        if let Some(_data) = val.get("params") {
                            let resp = serde_json::to_string(&val).unwrap_or_default();
                            writer.write_all(format!("{resp}\n").as_bytes()).await
                                .map_err(|e| crate::error::Error::Stratum(format!("write: {e}")))?;
                        }
                    }
                }
            }
        }

        Ok(())
    }

    async fn handle_notify(
        &mut self,
        params: &serde_json::Value,
    ) -> Result<(), crate::error::Error> {
        let notify = MiningNotify::from_params(params)?;
        let blob = Self::build_blob(&notify, &self.extranonce)?;

        let job = Job {
            id: notify.job_id.clone(),
            blob: blob.clone(),
            target: crate::stratum::protocol::difficulty_to_target(self.difficulty),
            seed_hash: [0u8; 32],
            clean_jobs: notify.clean_jobs,
            is_devfee: false,
            height: 0,
        };

        tracing::info!(
            "upstream job: {} clean: {}",
            job.id, job.clean_jobs
        );

        let _ = self.job_tx.send(job);
        Ok(())
    }

    fn build_blob(
        notify: &MiningNotify,
        extranonce: &str,
    ) -> Result<Vec<u8>, crate::error::Error> {
        let coinbase_1 = hex::decode(&notify.coinbase_1)
            .map_err(|e| crate::error::Error::Protocol(format!("coinbase1 hex: {e}")))?;
        let coinbase_2 = hex::decode(&notify.coinbase_2)
            .map_err(|e| crate::error::Error::Protocol(format!("coinbase2 hex: {e}")))?;
        let extranonce_bytes = hex::decode(extranonce)
            .map_err(|e| crate::error::Error::Protocol(format!("extranonce hex: {e}")))?;

        let mut coinbase = Vec::new();
        coinbase.extend_from_slice(&coinbase_1);
        coinbase.extend_from_slice(&extranonce_bytes);
        coinbase.extend_from_slice(&coinbase_2);

        let merkle_root = Self::compute_merkle_root(&coinbase, &notify.merkle_branch)?;

        let version = hex::decode(&notify.version)
            .map_err(|e| crate::error::Error::Protocol(format!("version hex: {e}")))?;
        let prev_hash = hex::decode(&notify.prev_hash)
            .map_err(|e| crate::error::Error::Protocol(format!("prev_hash hex: {e}")))?;
        let ntime = hex::decode(&notify.ntime)
            .map_err(|e| crate::error::Error::Protocol(format!("ntime hex: {e}")))?;
        let nbits = hex::decode(&notify.nbits)
            .map_err(|e| crate::error::Error::Protocol(format!("nbits hex: {e}")))?;

        let mut blob = Vec::new();
        blob.extend_from_slice(&version);
        blob.extend_from_slice(&prev_hash);
        blob.extend_from_slice(&merkle_root);
        blob.extend_from_slice(&ntime);
        blob.extend_from_slice(&nbits);
        blob.extend_from_slice(&[0u8; 4]);
        blob.extend_from_slice(&[0u8; 24]);

        Ok(blob)
    }

    fn compute_merkle_root(
        coinbase: &[u8],
        merkle_branch: &[String],
    ) -> Result<[u8; 32], crate::error::Error> {
        use sha2::{Digest, Sha256};

        let mut hash = Sha256::digest(Sha256::digest(coinbase));

        for branch_hex in merkle_branch {
            let branch = hex::decode(branch_hex)
                .map_err(|e| crate::error::Error::Protocol(format!("merkle hex: {e}")))?;
            let mut combined = Vec::with_capacity(64);
            combined.extend_from_slice(&hash);
            combined.extend_from_slice(&branch);
            hash = Sha256::digest(Sha256::digest(&combined));
        }

        let mut result = [0u8; 32];
        result.copy_from_slice(&hash);
        Ok(result)
    }
}

/// Exponential backoff for reconnection.
pub struct ExponentialBackoff {
    current: Duration,
    max: Duration,
    multiplier: f64,
}

impl ExponentialBackoff {
    pub fn new(initial: Duration, max: Duration, multiplier: f64) -> Self {
        Self {
            current: initial,
            max,
            multiplier,
        }
    }

    pub fn next_delay(&mut self) -> Duration {
        let delay = self.current;
        self.current = Duration::from_secs_f64(
            (self.current.as_secs_f64() * self.multiplier).min(self.max.as_secs_f64()),
        );
        delay
    }
}
