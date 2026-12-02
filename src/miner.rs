use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing;

use crate::algo::randomx::RandomX;
use crate::algo::{AlgorithmKind, AlgoRuntime};
use crate::config::Config;
use crate::gpu::GpuManager;
use crate::stratum::v2::StratumV2Client;
use crate::telemetry::Stats;
use crate::worker::{Share, WorkerPool};

pub async fn run(config: Arc<Config>, stats: Arc<Stats>, gpu_mgr: Arc<Mutex<GpuManager>>) -> Result<(), anyhow::Error> {
    let thread_count = config.effective_threads();
    tracing::info!("starting miner with {thread_count} threads");

    let algo_name = config
        .pool
        .as_ref()
        .map(|p| p.algorithm.as_str())
        .unwrap_or(config.algorithm.as_str());
    let algo_kind = AlgorithmKind::from_str(algo_name)
        .ok_or_else(|| anyhow::anyhow!("unknown algorithm '{algo_name}'"))?;

    let seed = [0u8; 32];
    let huge_pages = config.randomx.huge_pages;
    let is_light = config.randomx.mode == "light";

    let algo: Arc<AlgoRuntime> = match algo_kind {
        AlgorithmKind::RandomX => {
            if is_light {
                AlgoRuntime::new(AlgorithmKind::RandomX, Box::new(RandomX::new_light(&seed)?))
            } else {
                AlgoRuntime::new(AlgorithmKind::RandomX, Box::new(RandomX::new(&seed, huge_pages)?))
            }
        }
        other => {
            let backend = crate::algo::AlgoRegistry::global()
                .create(other)
                .ok_or_else(|| anyhow::anyhow!("algorithm '{algo_name}' is not registered"))?;
            AlgoRuntime::new(other, backend)
        }
    };
    tracing::info!("initialized algorithm: {}", algo.name());

    let pool = WorkerPool::spawn(thread_count, algo.clone(), stats.clone());
    tracing::info!("worker pool spawned");

    // Start GPU mining tasks if GPUs are available
    {
        let mgr = gpu_mgr.lock().unwrap();
        if mgr.has_gpus() {
            let gpu_stats = stats.clone();
            let gpu_algo = algo.clone();
            let gpu_mgr_clone = gpu_mgr.clone();
            tokio::spawn(async move {
                run_gpu_mining(gpu_mgr_clone, gpu_stats, gpu_algo).await;
            });
            tracing::info!("GPU mining tasks spawned");
        }
    }

    if config.pool.is_none() {
        run_benchmark(config, &pool, stats).await;
        return Ok(());
    }

    let pool_cfg = config.pool.clone().unwrap();
    let stratum_version = pool_cfg.stratum_version.clone();

    let report_handle = {
        let stats_clone = stats.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                stats_clone.print_report();
            }
        })
    };

    match stratum_version.as_str() {
        "v2" => run_v2(pool_cfg, &pool, stats.clone(), algo).await?,
        "v1" => run_v1(pool_cfg, &pool, stats.clone(), algo).await?,
        _ => {
            // auto: try V2, fall back to V1 if initial connection fails
            let (share_tx, share_rx) = mpsc::unbounded_channel::<Share>();
            pool.set_share_tx(share_tx);

            let mut client = StratumV2Client::new(
                pool_cfg.clone(),
                pool.job_tx.clone(),
                share_rx,
                stats.clone(),
                algo.clone(),
            );

            let mut v2_handle = tokio::spawn(async move { client.run().await });
            let probe = tokio::time::sleep(Duration::from_secs(15));
            tokio::pin!(probe);

            let v2_ok = tokio::select! {
                result = &mut v2_handle => {
                    match result {
                        Ok(Ok(())) => true,
                        Ok(Err(e)) => {
                            tracing::warn!("V2 exited with error: {e:?}");
                            false
                        }
                        Err(e) => {
                            tracing::warn!("V2 task failed: {e:?}");
                            false
                        }
                    }
                }
                _ = &mut probe => {
                    // V2 still running after 15s — connected successfully.
                    true
                }
            };

            if v2_ok {
                // Keep waiting for V2 task (it'll run until connection drops)
                let _ = v2_handle.await;
            } else {
                tracing::warn!("V2 failed, falling back to V1");
                run_v1(pool_cfg, &pool, stats.clone(), algo).await?;
            }
        }
    }

    report_handle.abort();
    Ok(())
}

async fn run_v1(
    pool_cfg: crate::config::PoolConfig,
    pool: &WorkerPool,
    stats: Arc<Stats>,
    algo: Arc<AlgoRuntime>,
) -> Result<(), anyhow::Error> {
    let (share_tx, share_rx) = mpsc::unbounded_channel::<Share>();
    pool.set_share_tx(share_tx);
    let mut client = crate::stratum::client::StratumClient::new(
        pool_cfg,
        pool.job_tx.clone(),
        share_rx,
        stats,
        algo,
    );
    client.run().await.map_err(|e| anyhow::anyhow!("{e:?}"))
}

async fn run_v2(
    pool_cfg: crate::config::PoolConfig,
    pool: &WorkerPool,
    stats: Arc<Stats>,
    algo: Arc<AlgoRuntime>,
) -> Result<(), anyhow::Error> {
    let (share_tx, share_rx) = mpsc::unbounded_channel::<Share>();
    pool.set_share_tx(share_tx);
    let mut client = StratumV2Client::new(pool_cfg, pool.job_tx.clone(), share_rx, stats, algo);
    client.run().await.map_err(|e| anyhow::anyhow!("{e:?}"))
}

async fn run_benchmark(_config: Arc<Config>, pool: &WorkerPool, stats: Arc<Stats>) {
    tracing::info!("starting benchmark (no pool)");

    let bench_job = crate::worker::Job {
        id: "bench-0".to_string(),
        blob: vec![0u8; 76],
        target: [0u8; 32],
        seed_hash: [0u8; 32],
        clean_jobs: true,
        is_devfee: false,
        height: 0,
    };
    let _ = pool.job_tx.send(bench_job);

    let start = std::time::Instant::now();
    let mut last_print = std::time::Instant::now();
    let mut last_hashes: u64 = 0;

    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        let elapsed = start.elapsed().as_secs_f64();
        if elapsed >= 30.0 {
            tracing::info!("benchmark complete");
            break;
        }

        let now = std::time::Instant::now();
        if now.duration_since(last_print).as_secs_f64() >= 10.0 {
            let hashes = stats.hashes_computed.load(Ordering::Relaxed);
            let rate = (hashes - last_hashes) as f64 / 10.0;
            tracing::info!("benchmark: {:.0} H/s", rate);
            last_hashes = hashes;
            last_print = now;
        }
    }

    let total_hashes = stats.hashes_computed.load(Ordering::Relaxed);
    let elapsed = start.elapsed().as_secs_f64();
    tracing::info!(
        "benchmark result: {total_hashes} hashes in {elapsed:.1}s = {:.0} H/s",
        total_hashes as f64 / elapsed
    );
}

/// GPU mining loop. Spawns one task per device, each iterating nonces.
async fn run_gpu_mining(gpu_mgr: Arc<Mutex<GpuManager>>, stats: Arc<Stats>, algo: Arc<AlgoRuntime>) {
    let device_count = {
        let mgr = gpu_mgr.lock().unwrap();
        mgr.device_count()
    };

    if device_count == 0 {
        return;
    }

    let mut handles = Vec::new();
    for device_id in 0..device_count {
        let mgr = gpu_mgr.clone();
        let stats = stats.clone();
        let _algo = algo.clone();
        handles.push(tokio::spawn(async move {
            let mut nonce: u32 = 0;
            loop {
                // Build a dummy block header for hashing.
                // In production, this comes from the current stratum job.
                let mut header = [0u8; 76];
                header[39..43].copy_from_slice(&nonce.to_le_bytes());

                let result = {
                    let mgr = mgr.lock().unwrap();
                    mgr.calculate_hash(device_id, &header)
                };

                match result {
                    Ok(hash) => {
                        stats.hashes_computed.fetch_add(1, Ordering::Relaxed);
                        let _ = hash;
                    }
                    Err(e) => {
                        tracing::warn!("GPU device {device_id} hash error: {e}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }

                nonce = nonce.wrapping_add(1);
                if nonce == 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        }));
    }

    for h in handles {
        let _ = h.await;
    }
}
