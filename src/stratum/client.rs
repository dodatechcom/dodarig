use std::collections::HashSet;
use std::sync::Arc;
use rustls::RootCertStore;
use rustls_pki_types::ServerName;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::broadcast;
use tokio_rustls::TlsConnector;
use tracing;

use super::protocol::*;
use crate::algo::AlgoRuntime;
use crate::config::PoolConfig;
use crate::fee::DevFeeScheduler;
use crate::telemetry::Stats;
use crate::worker::{Job, Share};

pub struct StratumClient {
    pool: PoolConfig,
    extranonce: String,
    extranonce_size: usize,
    difficulty: u64,
    job_tx: broadcast::Sender<Job>,
    share_rx: tokio::sync::mpsc::UnboundedReceiver<Share>,
    dev_fee: DevFeeScheduler,
    stats: Arc<Stats>,
    algo: Arc<AlgoRuntime>,
    pending_submits: HashSet<u64>,
    next_submit_id: u64,
    last_seed_hash: Option<[u8; 32]>,
}

impl StratumClient {
    pub fn new(
        pool: PoolConfig,
        job_tx: broadcast::Sender<Job>,
        share_rx: tokio::sync::mpsc::UnboundedReceiver<Share>,
        stats: Arc<Stats>,
        algo: Arc<AlgoRuntime>,
    ) -> Self {
        Self {
            pool,
            extranonce: String::new(),
            extranonce_size: 0,
            difficulty: 1,
            job_tx,
            share_rx,
            dev_fee: DevFeeScheduler::new(),
            stats,
            algo,
            pending_submits: HashSet::new(),
            next_submit_id: 10,
            last_seed_hash: None,
        }
    }

    pub async fn run(&mut self) -> Result<(), super::super::error::Error> {
        loop {
            tracing::info!(
                "dev fee: round {} / {} ({:.1}%)",
                self.dev_fee.job_counter() % self.dev_fee.fee_ratio(),
                self.dev_fee.fee_ratio(),
                (1.0 / self.dev_fee.fee_ratio() as f64) * 100.0
            );

            match self.connect_and_mine().await {
                Ok(_) => {
                    tracing::info!("stratum connection ended gracefully, reconnecting...");
                }
                Err(e) => {
                    tracing::error!("stratum error: {e}");
                    tracing::info!("reconnecting in 5 seconds...");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    }

    async fn connect_and_mine(&mut self) -> Result<(), super::super::error::Error> {
        let (addr, use_tls) = parse_pool_endpoint(&self.pool.url, self.pool.tls);

        tracing::info!("connecting to pool: {addr} (tls={use_tls})");
        let stream = TcpStream::connect(&addr).await
            .map_err(|e| super::super::error::Error::Stratum(
                format!("failed to connect: {e}")
            ))?;

        if use_tls {
            let host = addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(&addr);
            let server_name = ServerName::try_from(host.to_string())
                .map_err(|e| super::super::error::Error::Stratum(
                    format!("invalid TLS server name '{host}': {e}")
                ))?;
            let mut root_store = RootCertStore::empty();
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let tls_cfg = rustls::ClientConfig::builder()
                .with_root_certificates(root_store)
                .with_no_client_auth();
            let connector = TlsConnector::from(Arc::new(tls_cfg));
            let tls_stream = connector.connect(server_name, stream).await
                .map_err(|e| super::super::error::Error::Stratum(
                    format!("TLS handshake failed: {e}")
                ))?;
            tracing::info!("connected to pool (TLS)");
            self.mine_on_stream(tls_stream).await
        } else {
            tracing::info!("connected to pool");
            self.mine_on_stream(stream).await
        }
    }

    async fn mine_on_stream<S>(&mut self, stream: S) -> Result<(), super::super::error::Error>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let (reader, mut writer) = tokio::io::split(stream);
        let mut reader = BufReader::new(reader);
        let mut line = String::new();

        let subscribe_user = &self.pool.user;

        let req = build_subscribe_request();
        let data = serde_json::to_string(&req)
            .map_err(|e| super::super::error::Error::Stratum(format!("serialize: {e}")))?;
        writer.write_all(format!("{data}\n").as_bytes()).await
            .map_err(|e| super::super::error::Error::Stratum(format!("write: {e}")))?;
        tracing::debug!("sent: {data}");

        line.clear();
        reader.read_line(&mut line).await
            .map_err(|e| super::super::error::Error::Stratum(format!("read: {e}")))?;
        let resp: JsonRpcResponse = serde_json::from_str(&line)
            .map_err(|e| super::super::error::Error::Stratum(format!("parse: {e}")))?;
        tracing::debug!("subscribe response: {line}");

        if let Some(ref result) = resp.result {
            if let Some(arr) = result.as_array() {
                if arr.len() >= 2 {
                    if let Some(extranonce) = arr[1].as_str() {
                        self.extranonce = extranonce.to_string();
                    }
                    if let Some(size) = arr[2].as_u64() {
                        self.extranonce_size = size as usize;
                    }
                    tracing::info!(
                        "extranonce: {} (size: {})",
                        self.extranonce, self.extranonce_size
                    );
                }
            }
        }

        let pass = self.pool.pass.as_deref().unwrap_or("x");
        let req = build_authorize_request(subscribe_user, pass);
        let data = serde_json::to_string(&req)
            .map_err(|e| super::super::error::Error::Stratum(format!("serialize: {e}")))?;
        writer.write_all(format!("{data}\n").as_bytes()).await
            .map_err(|e| super::super::error::Error::Stratum(format!("write: {e}")))?;
        tracing::debug!("sent: {data}");

        line.clear();
        reader.read_line(&mut line).await
            .map_err(|e| super::super::error::Error::Stratum(format!("read: {e}")))?;
        tracing::debug!("authorize response: {line}");
        if let Ok(auth_resp) = serde_json::from_str::<JsonRpcResponse>(&line) {
            if let Some(err) = auth_resp.error {
                return Err(super::super::error::Error::Stratum(
                    format!("pool rejected authorization: {} (code {})", err.message, err.code)
                ));
            }
            if auth_resp.result == Some(serde_json::Value::Bool(false)) {
                return Err(super::super::error::Error::Stratum(
                    "pool rejected authorization (check wallet address/worker)".into()
                ));
            }
        }
        line.clear();

        if self.dev_fee.is_dev_job() {
            tracing::info!("authorized on dev pool (dev fee round {})", self.dev_fee.job_counter());
        } else {
            tracing::info!("authorized");
        }

        loop {
            tokio::select! {
                line_result = reader.read_line(&mut line) => {
                    match line_result {
                        Ok(0) => {
                            tracing::warn!("pool connection closed");
                            break;
                        }
                        Ok(_) => {
                            self.handle_pool_message(&line).await?;
                            line.clear();
                        }
                        Err(e) => {
                            return Err(super::super::error::Error::Stratum(
                                format!("read error: {e}")
                            ));
                        }
                    }
                }
                share = self.share_rx.recv() => {
                    match share {
                        Some(share) => {
                            let user = self.pool.user.clone();
                            self.submit_share(&share, &user, &mut writer).await?;
                        }
                        None => {
                            tracing::warn!("share channel closed");
                            break;
                        }
                    }
                }
            }
        }

        Ok(())
    }

    async fn handle_pool_message(&mut self, line: &str) -> Result<(), super::super::error::Error> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }

        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(method) = val.get("method").and_then(|m| m.as_str()) {
                match method {
                    "mining.notify" => {
                        if let Some(params) = val.get("params") {
                            self.handle_notify(params).await?;
                        }
                    }
                    "mining.set_difficulty" => {
                        if let Some(params) = val.get("params") {
                            if let Some(arr) = params.as_array() {
                                if let Some(diff) = arr.first().and_then(|v| v.as_f64()) {
                                    self.difficulty = diff as u64;
                                    tracing::info!("difficulty set to {}", self.difficulty);
                                }
                            }
                        }
                    }
                    "mining.set_extranonce" => {
                        if let Some(params) = val.get("params") {
                            if let Some(arr) = params.as_array() {
                                if let Some(en) = arr.first().and_then(|v| v.as_str()) {
                                    self.extranonce = en.to_string();
                                    tracing::info!("extranonce updated: {en}");
                                }
                            }
                        }
                    }
                    "mining.set_algorithm" => {
                        if let Some(params) = val.get("params") {
                            if let Some(arr) = params.as_array() {
                                if let Some(algo_str) = arr.first().and_then(|v| v.as_str()) {
                                    self.switch_algorithm(algo_str)?;
                                }
                            }
                        }
                    }
                    other => {
                        tracing::debug!("unhandled method: {other}");
                    }
                }
            } else if let Some(id) = val.get("id").and_then(|v| v.as_u64()) {
                if self.pending_submits.remove(&id) {
                    let has_err = val.get("error").is_some_and(|e| !e.is_null());
                    let res_ok = match val.get("result") {
                        Some(serde_json::Value::Bool(b)) => *b,
                        Some(serde_json::Value::Object(_)) => true,
                        _ => false,
                    };
                    if !has_err && res_ok {
                        self.stats.shares_accepted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        tracing::info!("share accepted (id={id})");
                    } else {
                        self.stats.shares_rejected.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        tracing::warn!("share rejected (id={id}): {line}");
                    }
                }
            }
        }

        Ok(())
    }

    /// Switch the algorithm backend at runtime.
    fn switch_algorithm(&self, algo_str: &str) -> Result<(), super::super::error::Error> {
        use crate::algo::{AlgorithmKind, AlgoRegistry};
        let kind = AlgorithmKind::from_str(algo_str)
            .ok_or_else(|| super::super::error::Error::Protocol(
                format!("unknown algorithm: {algo_str}")
            ))?;
        let backend = AlgoRegistry::global().create(kind)
            .ok_or_else(|| super::super::error::Error::Protocol(
                format!("algorithm not registered: {algo_str}")
            ))?;
        self.algo.swap(kind, backend);
        tracing::info!("switched algorithm to {algo_str}");
        Ok(())
    }

    async fn handle_notify(&mut self, params: &serde_json::Value) -> Result<(), super::super::error::Error> {
        let is_dev_job = self.dev_fee.on_new_job();
        let notify = MiningNotify::from_params(params)?;
        let blob = self.build_blob(&notify)?;

        // Update seed_hash only when it actually changes to avoid rebuilding the 2GB RandomX dataset on every job.
        let seed_hash = hex_to_bytes(&notify.prev_hash)?;
        if self.algo.kind() == crate::algo::AlgorithmKind::RandomX
            && self.last_seed_hash != Some(seed_hash)
        {
            if let Err(e) = self.algo.update_seed(seed_hash) {
                tracing::warn!("seed update failed: {e}");
            } else {
                self.last_seed_hash = Some(seed_hash);
            }
        }

        if is_dev_job {
            tracing::info!(
                "dev fee round {} — mining for dev wallet",
                self.dev_fee.job_counter()
            );
        }

        let job = Job {
            id: notify.job_id.clone(),
            blob: blob.clone(),
            target: difficulty_to_target(self.difficulty),
            seed_hash,
            clean_jobs: notify.clean_jobs,
            is_devfee: is_dev_job,
            height: 0,
        };

        tracing::info!(
            "new job: {} clean: {} blob_len: {} {}",
            job.id, job.clean_jobs, job.blob.len(),
            if is_dev_job { "[DEV FEE]" } else { "" }
        );

        let _ = self.job_tx.send(job);
        Ok(())
    }

    fn build_blob(&self, notify: &MiningNotify) -> Result<Vec<u8>, super::super::error::Error> {
        let coinbase_1 = hex::decode(&notify.coinbase_1)
            .map_err(|e| super::super::error::Error::Protocol(
                format!("coinbase_1 hex: {e}")
            ))?;
        let coinbase_2 = hex::decode(&notify.coinbase_2)
            .map_err(|e| super::super::error::Error::Protocol(
                format!("coinbase_2 hex: {e}")
            ))?;
        let extranonce = hex::decode(&self.extranonce)
            .map_err(|e| super::super::error::Error::Protocol(
                format!("extranonce hex: {e}")
            ))?;

        let mut coinbase = Vec::new();
        coinbase.extend_from_slice(&coinbase_1);
        coinbase.extend_from_slice(&extranonce);
        coinbase.extend_from_slice(&coinbase_2);

        let merkle_root = self.compute_merkle_root(&coinbase, &notify.merkle_branch)?;

        let version = hex::decode(&notify.version)
            .map_err(|e| super::super::error::Error::Protocol(
                format!("version hex: {e}")
            ))?;
        let prev_hash = hex::decode(&notify.prev_hash)
            .map_err(|e| super::super::error::Error::Protocol(
                format!("prev_hash hex: {e}")
            ))?;
        let ntime = hex::decode(&notify.ntime)
            .map_err(|e| super::super::error::Error::Protocol(
                format!("ntime hex: {e}")
            ))?;
        let nbits = hex::decode(&notify.nbits)
            .map_err(|e| super::super::error::Error::Protocol(
                format!("nbits hex: {e}")
            ))?;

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
        &self,
        coinbase: &[u8],
        merkle_branch: &[String],
    ) -> Result<[u8; 32], super::super::error::Error> {
        use sha2::{Sha256, Digest};

        let mut hash = Sha256::digest(Sha256::digest(coinbase));

        for branch_hex in merkle_branch {
            let branch = hex::decode(branch_hex)
                .map_err(|e| super::super::error::Error::Protocol(
                    format!("merkle branch hex: {e}")
                ))?;
            let mut combined = Vec::with_capacity(64);
            combined.extend_from_slice(&hash);
            combined.extend_from_slice(&branch);
            hash = Sha256::digest(Sha256::digest(&combined));
        }

        let mut result = [0u8; 32];
        result.copy_from_slice(&hash);
        Ok(result)
    }

    async fn submit_share(
        &mut self,
        share: &Share,
        user: &str,
        writer: &mut (impl tokio::io::AsyncWriteExt + Unpin),
    ) -> Result<(), super::super::error::Error> {
        let nonce_hex = hex::encode(share.nonce);
        let id = self.next_submit_id;
        self.next_submit_id = self.next_submit_id.wrapping_add(1).max(10);
        let mut req = build_submit_request(
            user,
            &share.job_id,
            "00000000",
            "00000000",
            &nonce_hex,
        );
        req.id = serde_json::Value::from(id);
        let data = serde_json::to_string(&req)
            .map_err(|e| super::super::error::Error::Stratum(format!("serialize: {e}")))?;
        writer.write_all(format!("{data}\n").as_bytes()).await
            .map_err(|e| super::super::error::Error::Stratum(format!("write: {e}")))?;
        self.pending_submits.insert(id);

        if share.is_devfee {
            self.stats.shares_devfee.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tracing::info!("submitted dev fee share: job={}", share.job_id);
        } else {
            tracing::info!("submitted share: job={}", share.job_id);
        }
        Ok(())
    }
}

fn parse_pool_endpoint(url: &str, tls_flag: bool) -> (String, bool) {
    if let Some(rest) = url.strip_prefix("stratum+ssl://").or_else(|| url.strip_prefix("tls://")) {
        (rest.to_string(), true)
    } else if let Some(rest) = url.strip_prefix("stratum+tcp://").or_else(|| url.strip_prefix("tcp://")) {
        (rest.to_string(), tls_flag)
    } else {
        (url.to_string(), tls_flag)
    }
}

fn hex_to_bytes(hex_str: &str) -> Result<[u8; 32], super::super::error::Error> {
    let bytes = hex::decode(hex_str)
        .map_err(|e| super::super::error::Error::Protocol(format!("hex decode: {e}")))?;
    if bytes.len() != 32 {
        return Err(super::super::error::Error::Protocol(
            format!("expected 32 bytes, got {}", bytes.len())
        ));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&bytes);
    Ok(arr)
}

#[cfg(test)]
mod tests {
    use super::parse_pool_endpoint;

    #[test]
    fn test_parse_pool_endpoint_schemes() {
        assert_eq!(
            parse_pool_endpoint("stratum+ssl://pool.supportxmr.com:443", false),
            ("pool.supportxmr.com:443".to_string(), true)
        );
        assert_eq!(
            parse_pool_endpoint("tls://xmr.pool.org:3443", false),
            ("xmr.pool.org:3443".to_string(), true)
        );
        assert_eq!(
            parse_pool_endpoint("stratum+tcp://pool.supportxmr.com:3333", false),
            ("pool.supportxmr.com:3333".to_string(), false)
        );
        assert_eq!(
            parse_pool_endpoint("pool.supportxmr.com:443", true),
            ("pool.supportxmr.com:443".to_string(), true)
        );
    }
}
