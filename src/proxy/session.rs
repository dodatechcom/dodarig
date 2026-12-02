use std::sync::atomic::AtomicU64;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::broadcast;
use tracing;

use crate::worker::Job;

/// Represents a connected downstream miner session.
#[allow(dead_code)]
pub struct Session {
    pub id: u64,
    pub extranonce_prefix: String,
    pub difficulty: u64,
    reader: BufReader<tokio::io::ReadHalf<TcpStream>>,
    writer: tokio::io::WriteHalf<TcpStream>,
    authorized: bool,
    user: String,
    last_job_id: Option<String>,
}

impl Session {
    pub fn new(id: u64, stream: TcpStream, extranonce_prefix: String, difficulty: u64) -> Self {
        let (reader, writer) = tokio::io::split(stream);
        Self {
            id,
            extranonce_prefix,
            difficulty,
            reader: BufReader::new(reader),
            writer,
            authorized: false,
            user: String::new(),
            last_job_id: None,
        }
    }

    /// Run the per-session message loop.
    /// Returns when the connection is closed.
    pub async fn run(
        &mut self,
        job_rx: &mut broadcast::Receiver<Job>,
        _share_tx: &tokio::sync::mpsc::UnboundedSender<ProxyShare>,
        _stats: &ProxyStats,
    ) {
        // Send welcome subscribe response, authorize, etc.
        if let Err(e) = self.send_subscribe_response().await {
            tracing::warn!("session {}: subscribe failed: {e}", self.id);
            return;
        }

        let mut line_buf = String::new();
        loop {
            line_buf.clear();
            tokio::select! {
                read_result = self.reader.read_line(&mut line_buf) => {
                    match read_result {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = line_buf.trim().to_string();
                            tracing::debug!("session {}: {line}", self.id);
                        }
                        Err(e) => {
                            tracing::warn!("session {}: read error: {e}", self.id);
                            break;
                        }
                    }
                }
                job = job_rx.recv() => {
                    match job {
                        Ok(job) => {
                            if let Err(e) = self.send_job(&job).await {
                                tracing::warn!("session {}: send job failed: {e}", self.id);
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            tracing::warn!("session {}: lagged {n} jobs", self.id);
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    }

    async fn send_subscribe_response(&mut self) -> Result<(), std::io::Error> {
        let resp = serde_json::json!({
            "id": 1,
            "result": [
                [
                    [self.extranonce_prefix.clone(), self.extranonce_prefix.clone()],
                    self.extranonce_prefix.clone(),
                ],
                self.extranonce_prefix.clone(),
                4,
            ],
            "error": null,
        });
        let data = serde_json::to_string(&resp).unwrap_or_default();
        self.writer.write_all(format!("{data}\n").as_bytes()).await
    }

    async fn send_job(&mut self, job: &Job) -> Result<(), std::io::Error> {
        if job.blob.len() < 44 {
            tracing::warn!("session {}: skipping job '{}' with short blob ({} bytes)", self.id, job.id, job.blob.len());
            return Ok(());
        }
        let notify = serde_json::json!({
            "id": null,
            "method": "mining.notify",
            "params": [
                job.id,
                hex::encode(&job.blob[..4]),
                hex::encode(&job.blob[4..36]),
                hex::encode(&job.blob[36..40]),
                hex::encode(&[job.blob[40..44].to_vec(), [0u8; 4].to_vec()].concat()),
                job.blob.len() >= 44,
            ],
        });
        let data = serde_json::to_string(&notify).unwrap_or_default();
        self.writer.write_all(format!("{data}\n").as_bytes()).await
    }
}

#[derive(Debug, Clone)]
pub struct ProxyShare {
    pub session_id: u64,
    pub job_id: String,
    pub nonce: String,
    pub user: String,
}

#[derive(Debug, Default)]
pub struct ProxyStats {
    pub active_connections: AtomicU64,
    pub shares_submitted: AtomicU64,
    pub shares_accepted: AtomicU64,
    pub shares_rejected: AtomicU64,
    pub bandwidth_saved: AtomicU64,
}

impl ProxyStats {
    pub fn new() -> Self {
        Self::default()
    }
}
