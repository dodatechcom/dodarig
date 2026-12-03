use std::sync::Arc;
use clap::Parser;
use dodarig::api;
use dodarig::config;
use dodarig::fleet;
use dodarig::gpu;
use dodarig::hugepages;
use dodarig::miner;
use dodarig::proxy;
use dodarig::telemetry;
use dodarig::topology;
use tokio::sync::watch;
use tracing;

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"))
        )
        .with_target(false)
        .init();

    let cli = config::Cli::parse();

    if cli.setup {
        run_setup_wizard()?;
        return Ok(());
    }

    if cli.check_update {
        run_update_check().await?;
        return Ok(());
    }

    if cli.self_update {
        dodarig::service::self_update().await?;
        return Ok(());
    }

    if cli.install_service {
        let cfg_arg = cli.config.as_ref().map(|p| p.to_string_lossy().to_string());
        dodarig::service::install_service(cfg_arg.as_deref())?;
        return Ok(());
    }

    if cli.auto_elevate && hugepages::relaunch_elevated_if_needed() {
        return Ok(());
    }

    let cfg = Arc::new(config::Config::load(&cli)?);

    if cli.list_profiles {
        if cfg.profiles.is_empty() {
            println!("No coin profiles found. Run 'dodarig --setup' to create config.toml.");
        } else {
            println!("Configured profiles (default: {}):", cfg.default_profile.as_deref().unwrap_or("none"));
            let mut names: Vec<&String> = cfg.profiles.keys().collect();
            names.sort();
            for name in names {
                let p = &cfg.profiles[name];
                println!("  - {name}: url={} user={} algo={}", p.url, p.user, p.algorithm);
            }
        }
        return Ok(());
    }

    if let Some(ref prof) = cfg.active_profile {
        tracing::info!("config loaded (active profile: {prof})");
    } else {
        tracing::info!("config loaded");
    }

    // Auto-tune: MSR mods (prefetcher disable)
    if cfg.randomx.wrmsr != 0 {
        match topology::msr::apply_msr_mods() {
            Ok(()) => tracing::info!("MSR prefetcher mods applied"),
            Err(e) => tracing::warn!("MSR mods skipped: {e}"),
        }
    }

    // Auto-tune: huge pages detection
    if cfg.randomx.huge_pages {
        if hugepages::huge_pages_available() {
            tracing::info!("huge pages detected");
        } else {
            tracing::warn!("huge pages not available — run 'sudo sysctl vm.nr_hugepages=256'");
        }
        hugepages::try_lock_memory()?;
        let page_size = hugepages::huge_page_size();
        tracing::info!("huge page size: {} MB", page_size / 1024 / 1024);
    }

    let thread_count = cfg.effective_threads();
    tracing::info!("using {thread_count} threads");

    // Apply CPU affinity if configured
    if !cfg.cpu.affinity.is_empty() {
        tracing::info!("CPU affinity set: {:?}", cfg.cpu.affinity);
    }

    let stats = telemetry::Stats::new(thread_count);

    // Create proxy state (shared between proxy server and API)
    let proxy_state = if cfg.proxy.enabled {
        Some(Arc::new(proxy::ProxyState::new()))
    } else {
        None
    };

    // Initialize GPU backends
    let gpu_mgr = gpu::GpuManager::new(cfg.gpu.enabled);
    {
        let mgr = gpu_mgr.lock().unwrap();
        if mgr.has_gpus() {
            tracing::info!("GPU mining enabled: {} device(s)", mgr.device_count());
            for d in mgr.devices() {
                tracing::info!("  [{}] id={} {} ({} MB)", d.backend, d.id, d.name, d.memory / 1024 / 1024);
            }
        }
    }

    // Create shutdown signal for fleet management
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let shutdown_tx = Arc::new(shutdown_tx);

    // Initialize fleet management
    let fleet_state = if cfg.fleet.enabled {
        let controller = fleet::FleetController::new(cfg.fleet.clone());
        let fleet_state = Arc::new(fleet::FleetState {
            controller: tokio::sync::Mutex::new(controller),
            config: cfg.fleet.clone(),
            alert_manager: None,
        });
        {
            let fleet = fleet_state.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(
                        fleet.config.poll_interval_secs.max(5),
                    )).await;
                    let mut ctrl = fleet.controller.lock().await;
                    ctrl.tick().await;
                }
            });
        }
        tracing::info!("fleet management enabled ({} rig(s))", cfg.fleet.rigs.len());
        Some(fleet_state)
    } else {
        None
    };

    // Start alerting & thermal/battery controls
    {
        let alert_stats = stats.clone();
        let cfg = cfg.clone();
        tokio::spawn(async move {
            let mut alert = fleet::AlertManager::new(alert_stats);
            if let Some(ref webhook) = cfg.fleet.alert_webhook {
                alert.config.webhook_url = Some(webhook.clone());
            }
            alert.config.pause_on_battery = cfg.cpu.pause_on_battery;
            alert.config.pause_temp_threshold = cfg.cpu.max_cpu_temp;
            alert.run().await;
        });
        tracing::info!("alerting enabled");
    }

    let (profile_tx, mut profile_rx) = watch::channel::<Option<String>>(None);
    let profile_tx = Arc::new(profile_tx);

    if cfg.api.enabled {
        let api_cfg = cfg.clone();
        let api_stats = stats.clone();
        let api_proxy = proxy_state.clone();
        let api_gpu = Some(gpu_mgr.clone());
        let api_shutdown = Some(shutdown_tx.clone());
        let api_profile = Some(profile_tx.clone());
        let api_fleet = fleet_state.clone();
        tokio::spawn(async move {
            if let Err(e) = api::serve(api_cfg, api_stats, api_proxy, api_gpu, api_shutdown, api_profile, api_fleet).await {
                tracing::error!("API server failed: {e}");
            }
        });
        tracing::info!("HTTP API enabled on {}:{}", cfg.api.address, cfg.api.port);

        if cli.gui {
            let host = if cfg.api.address == "0.0.0.0" {
                "127.0.0.1"
            } else {
                cfg.api.address.as_str()
            };
            let url = format!("http://{host}:{}", cfg.api.port);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                open_browser(&url);
            });
        }
    }

    // Start proxy mode if enabled
    if cfg.proxy.enabled {
        let proxy_cfg = cfg.proxy.clone();
        let proxy_state = proxy_state.expect("proxy_state must be Some in proxy mode");
        let primary_pool = config::PoolConfig {
            url: proxy_cfg.upstream_url.clone(),
            user: proxy_cfg.upstream_user.clone(),
            pass: proxy_cfg.upstream_pass.clone(),
            tls: false,
            keepalive: true,
            stratum_version: "v1".to_string(),
            algorithm: "randomx".to_string(),
        };
        let backup_pool = proxy_cfg.backup_upstream_url.as_ref().map(|url| {
            config::PoolConfig {
                url: url.clone(),
                user: proxy_cfg.backup_upstream_user.clone().unwrap_or_default(),
                pass: proxy_cfg.backup_upstream_pass.clone(),
                tls: false,
                keepalive: true,
                stratum_version: "v1".to_string(),
                algorithm: "randomx".to_string(),
            }
        });
        let (job_tx, _) = tokio::sync::broadcast::channel(64);
        let upstream = proxy::upstream::UpstreamPool::new(
            primary_pool,
            backup_pool,
            job_tx,
            proxy_state.stats.clone(),
        );
        tokio::spawn(async move {
            if let Err(e) = proxy::run(proxy_cfg, upstream, proxy_state).await {
                tracing::error!("proxy failed: {e}");
            }
        });
        tracing::info!("stratum proxy enabled on {}:{}", cfg.proxy.listen_address, cfg.proxy.listen_port);
        // Keep the main task alive and listen for shutdown
        let shutdown_fut = shutdown_rx.changed();
        tokio::pin!(shutdown_fut);
        tokio::select! {
            _ = &mut shutdown_fut => {
                tracing::info!("shutdown signal received, exiting proxy mode");
            }
        }
        return Ok(());
    }

    // Run the miner inside a supervisor loop so GUI profile switching can restart mining cleanly
    let mut active_cfg = cfg;
    loop {
        let run_cfg = active_cfg.clone();
        let run_stats = stats.clone();
        let run_gpu = gpu_mgr.clone();
        let mut miner_handle = tokio::spawn(async move {
            if let Err(e) = miner::run(run_cfg, run_stats, run_gpu).await {
                tracing::error!("miner exited: {e}");
            }
        });

        tokio::select! {
            _ = shutdown_rx.changed() => {
                tracing::info!("shutdown signal received, stopping miner");
                miner_handle.abort();
                break;
            }
            Ok(()) = profile_rx.changed() => {
                let next_profile = profile_rx.borrow().clone();
                if let Some(prof_name) = next_profile {
                    tracing::info!("reloading miner with profile '{prof_name}'");
                    miner_handle.abort();
                    let _ = miner_handle.await;
                    let mut next_cli = config::Cli::parse();
                    next_cli.profile = Some(prof_name);
                    next_cli.bench = false;
                    match config::Config::load(&next_cli) {
                        Ok(new_cfg) => {
                            active_cfg = Arc::new(new_cfg);
                            continue;
                        }
                        Err(e) => {
                            tracing::error!("failed to load profile: {e}");
                            break;
                        }
                    }
                }
            }
            result = &mut miner_handle => {
                if let Err(e) = result {
                    tracing::error!("miner task join error: {e}");
                }
                break;
            }
        }
    }

    Ok(())
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let res = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(target_os = "linux")]
    let res = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let res = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    let res: Result<std::process::Child, std::io::Error> = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported OS",
    ));

    match res {
        Ok(_) => tracing::info!("opened GUI in browser: {url}"),
        Err(e) => tracing::warn!("could not auto-open browser ({e}); open {url} manually"),
    }
}

fn prompt_line(label: &str, default: &str) -> Result<String, anyhow::Error> {
    use std::io::{self, Write};
    if default.is_empty() {
        print!("{label}: ");
    } else {
        print!("{label} [{default}]: ");
    }
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        Ok(default.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

fn run_setup_wizard() -> Result<(), anyhow::Error> {
    println!("=== DodaRig Easy Setup Wizard ===");
    println!("This will save your coin, pool, and wallet into config.toml.\n");

    let presets = config::pool_presets();
    println!("Choose a pool preset (or enter 5 for custom):");
    for (idx, p) in presets.iter().enumerate() {
        println!("  {}) {}  [{}]", idx + 1, p.label, p.url);
    }
    println!("  {}) Custom Pool URL", presets.len() + 1);

    let choice_str = prompt_line("Selection", "1")?;
    let choice: usize = choice_str.parse().unwrap_or(1);

    let (default_profile, default_url) = if choice >= 1 && choice <= presets.len() {
        let p = &presets[choice - 1];
        (p.coin, p.url)
    } else {
        ("monero", "stratum+ssl://pool.supportxmr.com:443")
    };

    let profile = loop {
        let p = prompt_line("Profile name", default_profile)?;
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            break p;
        }
        println!("Invalid profile name — use only letters, numbers, '-' or '_'.");
    };
    let url = prompt_line("Pool URL", default_url)?;
    let user = prompt_line("Your Wallet Address", "YOUR_WALLET_ADDRESS")?;
    let pass = prompt_line("Worker Name", "rig1")?;
    let threads_str = prompt_line("CPU Threads (0 = auto-detect)", "0")?;
    let threads: usize = threads_str.parse().unwrap_or(0);
    let gui_ans = prompt_line("Enable Web GUI by default? (yes/no)", "yes")?;
    let api_enabled = gui_ans.eq_ignore_ascii_case("yes") || gui_ans.eq_ignore_ascii_case("y");
    let use_tls = url.starts_with("stratum+ssl://") || url.starts_with("tls://");

    let new_block = format!(
        "[profiles.{profile}]\nurl = {url:?}\nuser = {user:?}\npass = {pass:?}\ntls = {use_tls}\nkeepalive = true\nalgorithm = \"randomx\"\n"
    );

    let config_path = std::path::Path::new("config.toml");
    if config_path.exists() {
        let mut existing = std::fs::read_to_string(config_path)?;
        let already_exists = toml::from_str::<config::Config>(&existing)
            .map(|c| c.profiles.contains_key(&profile))
            .unwrap_or(false);
        if already_exists {
            println!("\nProfile '{profile}' already exists in config.toml. Please edit config.toml directly or choose another profile name.");
            return Ok(());
        }
        if !existing.ends_with('\n') {
            existing.push('\n');
        }
        existing.push('\n');
        existing.push_str(&new_block);
        std::fs::write(config_path, existing)?;
        println!("\nAdded profile '{profile}' to config.toml!");
    } else {
        let content = format!(
            "# DodaRig configuration — generated by 'dodarig --setup'\ndefault_profile = \"{profile}\"\n\n{new_block}\n[cpu]\nthreads = {threads}\naffinity = []\nmax_threads_hint = 100\nyield = true\n\n[randomx]\nmode = \"fast\"\nhuge_pages = true\nwrmsr = 0\ncache_qos = false\nnuma = true\n\n[api]\nenabled = {api_enabled}\naddress = \"127.0.0.1\"\nport = 8080\naccess_token = \"\"\n\n[dashboard]\ntheme_dir = \"\"\n"
        );
        std::fs::write(config_path, content)?;
        println!("\nSaved config.toml!");
    }

    println!("You can now start mining anytime with:");
    println!("  dodarig --profile {profile} --gui");
    Ok(())
}

async fn run_update_check() -> Result<(), anyhow::Error> {
    let current = env!("CARGO_PKG_VERSION");
    println!("DodaRig current version: v{current}");
    println!("Checking https://download.dodatech.com/dodarig/latest.json ...");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()?;
    match client
        .get("https://download.dodatech.com/dodarig/latest.json")
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let v: serde_json::Value = resp.json().await?;
            let latest = v.get("version").and_then(|s| s.as_str()).unwrap_or(current);
            let url = v
                .get("url")
                .and_then(|s| s.as_str())
                .unwrap_or("https://dodatech.com/software/dodarig");
            if latest != current {
                println!("New version available: v{latest}");
                println!("Download from: {url}");
            } else {
                println!("You are running the latest version (v{current}).");
            }
        }
        Ok(resp) => {
            println!("Update server returned HTTP {} — visit https://dodatech.com/software/dodarig", resp.status());
        }
        Err(e) => {
            println!("Could not reach update server ({e}) — visit https://dodatech.com/software/dodarig");
        }
    }
    Ok(())
}
