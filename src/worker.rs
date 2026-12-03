use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio::sync::mpsc::UnboundedSender;
use crate::algo::AlgoRuntime;
use crate::telemetry::Stats;

use crate::topology::affinity;

const DEFAULT_NONCE_RANGE_SIZE: u64 = 1_000_000;

#[derive(Debug, Clone)]
pub struct Job {
    pub id: String,
    pub blob: Vec<u8>,
    pub target: [u8; 32],
    pub seed_hash: [u8; 32],
    pub clean_jobs: bool,
    pub is_devfee: bool,
    pub height: u64,
}

#[derive(Debug)]
pub struct Share {
    pub job_id: String,
    pub nonce: [u8; 4],
    pub result: [u8; 32],
    pub blob: Vec<u8>,
    pub is_devfee: bool,
}

pub struct WorkerPool {
    pub workers: Vec<tokio::task::JoinHandle<()>>,
    pub job_tx: broadcast::Sender<Job>,
    share_tx: Arc<Mutex<Option<UnboundedSender<Share>>>>,
}

impl WorkerPool {
    pub fn spawn(
        count: usize,
        algo: Arc<AlgoRuntime>,
        stats: Arc<Stats>,
    ) -> Self {
        let (job_tx, _) = broadcast::channel(64);
        let share_tx: Arc<Mutex<Option<UnboundedSender<Share>>>> = Arc::new(Mutex::new(None));
        let mut workers = Vec::with_capacity(count);

        for id in 0..count {
            let algo = algo.clone();
            let mut job_rx = job_tx.subscribe();
            let st = stats.clone();
            let share_tx_clone = share_tx.clone();

            let handle = tokio::spawn(async move {
                if let Err(e) = affinity::set_affinity(id) {
                    tracing::warn!("worker {id}: set_affinity failed: {e}");
                }
                worker_loop(id, count, algo, &mut job_rx, st, DEFAULT_NONCE_RANGE_SIZE, share_tx_clone).await;
            });
            workers.push(handle);
        }

        Self { workers, job_tx, share_tx }
    }

    pub fn set_share_tx(&self, tx: UnboundedSender<Share>) {
        *self.share_tx.lock().unwrap() = Some(tx);
    }

    pub fn share_tx_handle(&self) -> Arc<Mutex<Option<UnboundedSender<Share>>>> {
        self.share_tx.clone()
    }
}

async fn worker_loop(
    id: usize,
    worker_count: usize,
    algo: Arc<AlgoRuntime>,
    job_rx: &mut broadcast::Receiver<Job>,
    stats: Arc<Stats>,
    _range_size: u64,
    share_tx: Arc<Mutex<Option<UnboundedSender<Share>>>>,
) {
    let mut current_job: Option<Job> = None;
    let (mut local_gen, mut local_backend) = match algo.fork() {
        Ok(pair) => pair,
        Err(e) => {
            tracing::error!("worker {id}: failed to initialize per-thread backend: {e}");
            return;
        }
    };

    loop {
        let job = match current_job.take() {
            Some(j) => j,
            None => match job_rx.recv().await {
                Ok(j) => j,
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("worker {id} lagged behind {n} jobs");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
        };

        let blob_len = job.blob.len();
        if blob_len < 43 {
            tracing::error!("job blob too short: {blob_len} bytes");
            continue;
        }

        // Refresh per-thread VM if seed or algorithm was updated
        if algo.generation() != local_gen {
            match algo.fork() {
                Ok((generation, backend)) => {
                    local_gen = generation;
                    local_backend = backend;
                }
                Err(e) => {
                    tracing::error!("worker {id}: failed to refresh per-thread backend: {e}");
                    continue;
                }
            }
        }

        // Clone blob buffer once per job rather than every hash iteration
        let mut blob = job.blob.clone();
        let step = worker_count.max(1);
        let mut batch_counter: u32 = 0;
        let mut new_job_received = None;

        for nonce in (id as u64..=u32::MAX as u64).step_by(step) {
            while stats.is_paused() || id >= stats.active_threads.load(Ordering::Relaxed) {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if let Ok(new_job) = job_rx.try_recv() {
                    new_job_received = Some(new_job);
                    break;
                }
            }
            if new_job_received.is_some() {
                break;
            }

            blob[39..43].copy_from_slice(&(nonce as u32).to_le_bytes());

            let hash = match local_backend.calculate_hash(&blob) {
                Ok(h) => h,
                Err(e) => {
                    tracing::error!("hash failed: {e}");
                    continue;
                }
            };

            stats.hashes_computed.fetch_add(1, Ordering::Relaxed);
            stats.thread_hashes[id].fetch_add(1, Ordering::Relaxed);

            if hash <= job.target {
                tracing::info!(
                    "worker {id} found share! nonce: {} hash: {}",
                    nonce,
                    hex::encode(hash)
                );
                let share = Share {
                    job_id: job.id.clone(),
                    nonce: (nonce as u32).to_le_bytes(),
                    result: hash,
                    blob: blob.clone(),
                    is_devfee: job.is_devfee,
                };
                if let Some(ref tx) = *share_tx.lock().unwrap() {
                    let _ = tx.send(share);
                }
            }

            batch_counter += 1;
            if batch_counter >= 128 {
                batch_counter = 0;
                // Yield to async executor to avoid starving network I/O
                tokio::task::yield_now().await;

                // Check if a new job arrived from pool
                match job_rx.try_recv() {
                    Ok(new_job) => {
                        new_job_received = Some(new_job);
                        break;
                    }
                    Err(broadcast::error::TryRecvError::Empty) => {}
                    Err(broadcast::error::TryRecvError::Lagged(n)) => {
                        tracing::warn!("worker {id} lagged behind {n} jobs");
                    }
                    Err(broadcast::error::TryRecvError::Closed) => return,
                }
            }
        }

        current_job = new_job_received;
    }
}
