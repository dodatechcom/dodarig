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

    let thread_count = if config.cpu.auto_tune {
        auto_tune_threads(&algo, thread_count)
    } else {
        thread_count
    };

    let pool = WorkerPool::spawn(thread_count, algo.clone(), stats.clone());
    tracing::info!("worker pool spawned ({thread_count} threads)");

    // Spawn idle-only / gaming-process / scheduled mining controller
    if config.cpu.idle_only
        || !config.cpu.gaming_processes.is_empty()
        || config.cpu.schedule.is_some()
    {
        let ctrl_cfg = config.clone();
        let ctrl_stats = stats.clone();
        tokio::spawn(async move {
            run_automation_controller(ctrl_cfg, ctrl_stats).await;
        });
    }

    // Start GPU mining tasks if GPUs are available (supports dual CPU + GPU algorithm)
    {
        let mgr = gpu_mgr.lock().unwrap();
        if mgr.has_gpus() {
            let gpu_stats = stats.clone();
            let gpu_algo = if let Some(ref gpu_algo_name) = config.gpu.algorithm {
                if let Some(kind) = AlgorithmKind::from_str(gpu_algo_name) {
                    if let Some(backend) = crate::algo::AlgoRegistry::global().create(kind) {
                        tracing::info!("dual-mining mode: GPU using {}", backend.name());
                        AlgoRuntime::new(kind, backend)
                    } else {
                        algo.clone()
                    }
                } else {
                    tracing::warn!("unknown gpu.algorithm '{gpu_algo_name}', sharing CPU algorithm");
                    algo.clone()
                }
            } else {
                algo.clone()
            };
            let gpu_mgr_clone = gpu_mgr.clone();
            let gpu_job_tx = pool.job_tx.clone();
            let gpu_share_tx = pool.share_tx_handle();
            tokio::spawn(async move {
                run_gpu_mining(gpu_mgr_clone, gpu_stats, gpu_algo, gpu_job_tx, gpu_share_tx).await;
            });
            tracing::info!("GPU mining tasks spawned");
        }
    }

    if config.pool.is_none() {
        run_benchmark(config, &pool, stats).await;
        return Ok(());
    }

    let mut pool_list = vec![config.pool.clone().unwrap()];
    pool_list.extend(config.backup_pools.clone());

    let report_handle = {
        let stats_clone = stats.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                stats_clone.print_report();
            }
        })
    };

    let mut pool_idx = 0usize;
    loop {
        let pool_cfg = pool_list[pool_idx].clone();
        let stratum_version = pool_cfg.stratum_version.clone();

        let res = match stratum_version.as_str() {
            "v2" => run_v2(pool_cfg.clone(), &pool, stats.clone(), algo.clone()).await,
            "v1" => run_v1(pool_cfg.clone(), &pool, stats.clone(), algo.clone()).await,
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
                    let _ = v2_handle.await;
                    Ok(())
                } else {
                    tracing::warn!("V2 failed, falling back to V1");
                    run_v1(pool_cfg.clone(), &pool, stats.clone(), algo.clone()).await
                }
            }
        };

        if pool_list.len() <= 1 {
            res?;
            break;
        }

        if let Err(e) = res {
            tracing::warn!("pool {} disconnected ({e}); failing over...", pool_cfg.url);
        }
        pool_idx = (pool_idx + 1) % pool_list.len();
        tracing::info!("pool failover: switching to {} (priority #{})", pool_list[pool_idx].url, pool_idx + 1);
        tokio::time::sleep(Duration::from_secs(3)).await;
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

/// GPU mining loop. Spawns one task per device, each iterating nonces on live Stratum jobs.
async fn run_gpu_mining(
    gpu_mgr: Arc<Mutex<GpuManager>>,
    stats: Arc<Stats>,
    _algo: Arc<AlgoRuntime>,
    job_tx: tokio::sync::broadcast::Sender<crate::worker::Job>,
    share_tx: Arc<Mutex<Option<tokio::sync::mpsc::UnboundedSender<crate::worker::Share>>>>,
) {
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
        let mut job_rx = job_tx.subscribe();
        let share_tx = share_tx.clone();
        handles.push(tokio::spawn(async move {
            let mut current_job: Option<crate::worker::Job> = None;
            loop {
                let job = match current_job.take() {
                    Some(j) => j,
                    None => match job_rx.recv().await {
                        Ok(j) => j,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            tracing::warn!("GPU device {device_id} lagged behind {n} jobs");
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    },
                };

                if job.blob.len() < 43 {
                    continue;
                }

                let mut blob = job.blob.clone();
                let mut nonce = device_id as u32;
                let stride = device_count.max(1) as u32;
                let mut batch: u32 = 0;

                loop {
                    blob[39..43].copy_from_slice(&nonce.to_le_bytes());
                    let result = {
                        let mgr = mgr.lock().unwrap();
                        mgr.calculate_hash(device_id, &blob)
                    };

                    match result {
                        Ok(hash) => {
                            stats.hashes_computed.fetch_add(1, Ordering::Relaxed);
                            if hash <= job.target {
                                tracing::info!(
                                    "GPU device {device_id} found share! nonce={nonce} hash={}",
                                    hex::encode(hash)
                                );
                                let share = crate::worker::Share {
                                    job_id: job.id.clone(),
                                    nonce: nonce.to_le_bytes(),
                                    result: hash,
                                    blob: blob.clone(),
                                    is_devfee: job.is_devfee,
                                };
                                if let Some(ref tx) = *share_tx.lock().unwrap() {
                                    let _ = tx.send(share);
                                }
                            }
                        }
                        Err(e) => {
                            tracing::warn!("GPU device {device_id} hash error: {e}");
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                    }

                    nonce = nonce.wrapping_add(stride);
                    batch += 1;
                    if batch >= 64 {
                        batch = 0;
                        tokio::task::yield_now().await;
                        match job_rx.try_recv() {
                            Ok(new_job) => {
                                current_job = Some(new_job);
                                break;
                            }
                            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {}
                            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
                            Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return,
                        }
                    }
                }
            }
        }));
    }

    for h in handles {
        let _ = h.await;
    }
}

/// Quick per-algorithm thread-count tuner: benchmarks candidate thread counts
/// for 300ms each and returns the count with the highest aggregate hashrate.
fn auto_tune_threads(algo: &Arc<AlgoRuntime>, fallback: usize) -> usize {
    let topo = crate::topology::CpuTopology::detect();
    let mut candidates = vec![
        (topo.physical_cores / 2).max(1),
        topo.physical_cores.max(1),
        topo.logical_cpus.max(1),
    ];
    candidates.sort_unstable();
    candidates.dedup();

    let mut best_threads = fallback;
    let mut best_hps = 0.0f64;

    tracing::info!("auto-tune: benchmarking {} over {:?}", algo.name(), candidates);
    for &t in &candidates {
        let start = std::time::Instant::now();
        let total_hashes = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let mut joins = Vec::with_capacity(t);
        for worker_id in 0..t {
            if let Ok((_, backend)) = algo.fork() {
                let counter = total_hashes.clone();
                joins.push(std::thread::spawn(move || {
                    let mut blob = [0u8; 76];
                    let mut nonce = worker_id as u32;
                    while start.elapsed() < Duration::from_millis(300) {
                        blob[39..43].copy_from_slice(&nonce.to_le_bytes());
                        let _ = backend.calculate_hash(&blob);
                        counter.fetch_add(1, Ordering::Relaxed);
                        nonce = nonce.wrapping_add(t as u32);
                    }
                }));
            }
        }
        for j in joins {
            let _ = j.join();
        }
        let elapsed = start.elapsed().as_secs_f64().max(0.001);
        let hps = total_hashes.load(Ordering::Relaxed) as f64 / elapsed;
        tracing::info!("auto-tune: {t} threads -> {hps:.1} H/s");
        if hps > best_hps {
            best_hps = hps;
            best_threads = t;
        }
    }
    tracing::info!("auto-tune selected {best_threads} threads ({best_hps:.1} H/s)");
    best_threads
}

/// Periodically checks schedule windows, CPU idle threshold, and gaming processes,
/// pausing/resuming mining automatically via `stats.set_paused(...)`.
async fn run_automation_controller(config: Arc<Config>, stats: Arc<Stats>) {
    use sysinfo::System;
    let Ok(mut sys) = System::new() else {
        return;
    };
    let mut auto_paused = false;

    loop {
        let mut should_pause = false;

        if let Some(ref window) = config.cpu.schedule {
            if !crate::service::is_within_schedule(window) {
                should_pause = true;
            }
        }

        if config.cpu.idle_only || !config.cpu.gaming_processes.is_empty() {
            sys.refresh_cpu_usage();
            if config.cpu.idle_only {
                let usage = sys.global_cpu_usage();
                if usage > config.cpu.idle_cpu_threshold {
                    should_pause = true;
                }
            }
            if !config.cpu.gaming_processes.is_empty() {
                sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                for proc_info in sys.processes().values() {
                    let pname = proc_info.name().to_string_lossy().to_lowercase();
                    if config
                        .cpu
                        .gaming_processes
                        .iter()
                        .any(|g| pname.contains(&g.to_lowercase()))
                    {
                        should_pause = true;
                        break;
                    }
                }
            }
        }

        if should_pause && !auto_paused {
            tracing::info!("automation controller: pausing miner (schedule/idle/gaming condition)");
            stats.set_paused(true);
            auto_paused = true;
        } else if !should_pause && auto_paused {
            tracing::info!("automation controller: resuming miner");
            stats.set_paused(false);
            auto_paused = false;
        }

        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
