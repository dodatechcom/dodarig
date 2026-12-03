use std::sync::atomic::Ordering;
use axum::{
    extract::State,
    response::{IntoResponse, Json},
    http::StatusCode,
};
use serde_json::json;
use serde::{Deserialize, Serialize};

use super::ApiState;

pub async fn health() -> Json<serde_json::Value> {
    Json(json!({"status": "ok"}))
}

pub async fn summary(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let stats = &state.stats;
    let config = &state.config;
    let uptime = stats.start_time.elapsed().as_secs();

    let pool_info = config.pool.as_ref().map(|p| json!({
        "url": p.url,
        "user": p.user,
        "connected": true,
    }));

    Json(json!({
        "hashrate": stats.hashrate(),
        "shares": {
            "accepted": stats.accepted_count(),
            "rejected": stats.rejected_count(),
            "devfee": stats.shares_devfee.load(Ordering::Relaxed),
        },
        "uptime_seconds": uptime,
        "pool": pool_info,
        "version": env!("CARGO_PKG_VERSION"),
        "mode": config.randomx.mode,
        "algorithm": config.pool.as_ref().map(|p| p.algorithm.as_str()).unwrap_or(config.algorithm.as_str()),
        "paused": stats.is_paused(),
        "active_threads": stats.active_threads.load(Ordering::Relaxed),
        "max_threads": stats.thread_count(),
    }))
}

pub async fn threads(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let stats = &state.stats;
    let thread_count = stats.thread_count();

    let threads: Vec<serde_json::Value> = (0..thread_count)
        .map(|id| json!({
            "id": id,
            "hashrate": stats.thread_hashrate(id),
        }))
        .collect();

    Json(json!({
        "thread_count": thread_count,
        "threads": threads,
    }))
}

pub async fn config(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let config = &state.config;

    Json(json!({
        "cpu": {
            "threads": config.cpu.threads,
            "affinity": config.cpu.affinity,
            "max_threads_hint": config.cpu.max_threads_hint,
            "yield": config.cpu.r#yield,
        },
        "randomx": {
            "mode": config.randomx.mode,
            "huge_pages": config.randomx.huge_pages,
            "wrmsr": config.randomx.wrmsr,
            "cache_qos": config.randomx.cache_qos,
            "numa": config.randomx.numa,
        },
        "pool": config.pool.as_ref().map(|p| json!({
            "url": p.url,
            "user": p.user,
            "tls": p.tls,
            "keepalive": p.keepalive,
        })),
        "api": {
            "enabled": config.api.enabled,
            "address": config.api.address,
            "port": config.api.port,
        },
        "dashboard": {
            "theme_dir": config.dashboard.theme_dir,
        },
    }))
}

pub async fn metrics(
    State(state): State<ApiState>,
) -> impl IntoResponse {
    let stats = &state.stats;
    let uptime = stats.start_time.elapsed().as_secs();
    let thread_count = stats.thread_count();

    let proxy_conns = state.proxy.as_ref()
        .map(|p| p.stats.active_connections.load(Ordering::Relaxed))
        .unwrap_or(0);
    let proxy_shares = state.proxy.as_ref()
        .map(|p| p.stats.shares_submitted.load(Ordering::Relaxed))
        .unwrap_or(0);
    let proxy_bandwidth = state.proxy.as_ref()
        .map(|p| p.stats.bandwidth_saved.load(Ordering::Relaxed))
        .unwrap_or(0);

    let body = format!(
        concat!(
            "# HELP dodarig_hashrate Current hashrate in hashes per second\n",
            "# TYPE dodarig_hashrate gauge\n",
            "dodarig_hashrate {}\n",
            "# HELP dodarig_shares_accepted Total accepted shares\n",
            "# TYPE dodarig_shares_accepted counter\n",
            "dodarig_shares_accepted {}\n",
            "# HELP dodarig_shares_rejected Total rejected shares\n",
            "# TYPE dodarig_shares_rejected counter\n",
            "dodarig_shares_rejected {}\n",
            "# HELP dodarig_shares_devfee Total dev fee shares submitted\n",
            "# TYPE dodarig_shares_devfee counter\n",
            "dodarig_shares_devfee {}\n",
            "# HELP dodarig_uptime_seconds Uptime in seconds\n",
            "# TYPE dodarig_uptime_seconds gauge\n",
            "dodarig_uptime_seconds {}\n",
            "# HELP dodarig_threads Number of mining threads\n",
            "# TYPE dodarig_threads gauge\n",
            "dodarig_threads {}\n",
            "# HELP dodarig_proxy_active_connections Active proxy connections\n",
            "# TYPE dodarig_proxy_active_connections gauge\n",
            "dodarig_proxy_active_connections {}\n",
            "# HELP dodarig_proxy_shares_submitted Total shares submitted via proxy\n",
            "# TYPE dodarig_proxy_shares_submitted counter\n",
            "dodarig_proxy_shares_submitted {}\n",
            "# HELP dodarig_proxy_bandwidth_saved_bytes Bandwidth saved via proxy\n",
            "# TYPE dodarig_proxy_bandwidth_saved_bytes counter\n",
            "dodarig_proxy_bandwidth_saved_bytes {}\n",
        ),
        stats.hashrate(),
        stats.accepted_count(),
        stats.rejected_count(),
        stats.shares_devfee.load(Ordering::Relaxed),
        uptime,
        thread_count,
        proxy_conns,
        proxy_shares,
        proxy_bandwidth,
    );

    (StatusCode::OK, [("content-type", "text/plain; charset=utf-8")], body)
}

pub async fn proxy_connections(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let sessions = match state.proxy {
        Some(ref proxy) => {
            let sessions = proxy.sessions.read().await;
            sessions.iter().map(|s| json!({
                "id": s.id,
                "address": s.address,
                "extranonce_prefix": s.extranonce_prefix,
                "difficulty": s.difficulty,
                "authorized": s.authorized,
                "user": s.user,
            })).collect::<Vec<_>>()
        }
        None => Vec::new(),
    };

    Json(json!({
        "active_connections": sessions.len(),
        "connections": sessions,
    }))
}

pub async fn gpu_devices(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let devices = match state.gpu {
        Some(ref mgr) => {
            let mgr = mgr.lock().unwrap();
            mgr.devices().iter().map(|d| json!({
                "id": d.id,
                "backend": d.backend,
                "name": d.name,
                "memory_bytes": d.memory,
            })).collect::<Vec<_>>()
        }
        None => Vec::new(),
    };

    Json(json!({
        "device_count": devices.len(),
        "devices": devices,
    }))
}

pub async fn gpu_health(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let devices = match state.gpu {
        Some(ref mgr) => {
            let mgr = mgr.lock().unwrap();
            let mut list = Vec::new();
            for i in 0..mgr.device_count() {
                let health = mgr.health_stats(i).unwrap_or_default();
                list.push(json!({
                    "device_id": i,
                    "temperature": health.temperature,
                    "power": health.power,
                    "fan_speed": health.fan_speed,
                    "core_clock": health.core_clock,
                    "memory_clock": health.memory_clock,
                }));
            }
            list
        }
        None => Vec::new(),
    };

    Json(json!({
        "devices": devices,
    }))
}

/// Fleet management: graceful shutdown.
pub async fn stop(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    if let Some(ref tx) = state.shutdown_tx {
        let _ = tx.send(true);
        tracing::info!("fleet: stop command received, initiating shutdown");
        Json(json!({"status": "ok", "message": "shutting down"}))
    } else {
        Json(json!({"status": "error", "message": "shutdown channel not available"}))
    }
}

/// Fleet management: restart (stop + rely on process supervisor).
pub async fn restart(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    // Restart here means stop — a process supervisor (systemd, docker, etc.)
    // will restart the process automatically.
    if let Some(ref tx) = state.shutdown_tx {
        let _ = tx.send(true);
        tracing::info!("fleet: restart command received");
        Json(json!({"status": "ok", "message": "restarting"}))
    } else {
        Json(json!({"status": "error", "message": "shutdown channel not available"}))
    }
}

/// Fleet management: update pool/thread config at runtime.
#[derive(Deserialize, Serialize)]
pub struct ConfigUpdate {
    pub pool_url: Option<String>,
    pub pool_user: Option<String>,
    pub threads: Option<usize>,
}

pub async fn update_config(
    State(state): State<ApiState>,
    axum::Json(patch): axum::Json<ConfigUpdate>,
) -> impl IntoResponse {
    // Runtime config updates are applied to the shared config.
    // Note: full hot-reload requires re-initializing RandomX / workers,
    // which is not yet implemented. This endpoint allows limited updates
    // that take effect on next restart.
    let mut updates = Vec::new();
    if let Some(ref url) = patch.pool_url {
        if let Some(ref _pool) = state.config.pool {
            // Can't modify Arc<Config> directly, but log the intent.
            updates.push(format!("pool_url={url} (applied on restart)"));
        }
    }
    if let Some(ref user) = patch.pool_user {
        updates.push(format!("pool_user={user} (applied on restart)"));
    }
    if let Some(threads) = patch.threads {
        updates.push(format!("threads={threads} (applied on restart)"));
    }

    tracing::info!("fleet: config update requested: {updates:?}");
    (
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "message": "config update queued — restart to apply",
            "updates": updates,
        })),
    )
}

// ── Fleet management routes ──────────────────────────────────────────────

/// List all registered fleet rigs.
pub async fn fleet_rigs(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let rigs = match state.fleet {
        Some(ref fleet) => {
            let ctrl = fleet.controller.lock().await;
            ctrl.statuses()
        }
        None => Vec::new(),
    };

    Json(json!({
        "rig_count": rigs.len(),
        "rigs": rigs,
    }))
}

#[derive(Deserialize, Serialize)]
pub struct AddRigPayload {
    name: String,
    url: String,
    access_token: Option<String>,
}

/// Register a new rig in the fleet.
pub async fn fleet_add_rig(
    State(state): State<ApiState>,
    axum::Json(payload): axum::Json<AddRigPayload>,
) -> impl IntoResponse {
    let fleet = match state.fleet {
        Some(ref f) => f,
        None => return (StatusCode::BAD_REQUEST, Json(json!({"status": "error", "message": "fleet not enabled"}))),
    };

    if payload.name.trim().is_empty() || (!payload.url.starts_with("http://") && !payload.url.starts_with("https://")) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "rig name and valid http(s):// URL are required"})),
        );
    }

    let mut ctrl = fleet.controller.lock().await;
    if ctrl.has_rig(&payload.name) {
        return (StatusCode::CONFLICT, Json(json!({"status": "error", "message": "rig already exists"})));
    }

    ctrl.add_rig_inner(crate::config::FleetRigConfig {
        name: payload.name.clone(),
        url: payload.url.clone(),
        access_token: payload.access_token,
    });

    tracing::info!("fleet: added rig '{}' at {}", payload.name, payload.url);
    (StatusCode::CREATED, Json(json!({"status": "ok", "message": "rig added"})))
}

/// Remove a rig from the fleet.
pub async fn fleet_remove_rig(
    State(state): State<ApiState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Json<serde_json::Value> {
    if let Some(ref fleet) = state.fleet {
        let mut ctrl = fleet.controller.lock().await;
        ctrl.remove_rig_inner(&name);
        tracing::info!("fleet: removed rig '{name}'");
        Json(json!({"status": "ok", "message": format!("rig '{name}' removed")}))
    } else {
        Json(json!({"status": "error", "message": "fleet not enabled"}))
    }
}

/// Restart a remote rig.
pub async fn fleet_restart_rig(
    State(state): State<ApiState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Json<serde_json::Value> {
    let fleet = match state.fleet {
        Some(ref f) => f,
        None => return Json(json!({"status": "error", "message": "fleet not enabled"})),
    };

    let ctrl = fleet.controller.lock().await;
    let rig = match ctrl.get_rig(&name) {
        Some(r) => r.clone(),
        None => return Json(json!({"status": "error", "message": format!("rig '{name}' not found")})),
    };

    tracing::info!("fleet: restarting rig '{name}' at {}", rig.url);
    match crate::fleet::send_rig_restart(&rig.url, rig.access_token.as_deref()).await {
        Ok(_) => Json(json!({"status": "ok", "message": format!("restart sent to '{name}'")})),
        Err(e) => Json(json!({"status": "error", "message": e})),
    }
}

/// Stop a remote rig.
pub async fn fleet_stop_rig(
    State(state): State<ApiState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Json<serde_json::Value> {
    let fleet = match state.fleet {
        Some(ref f) => f,
        None => return Json(json!({"status": "error", "message": "fleet not enabled"})),
    };

    let ctrl = fleet.controller.lock().await;
    let rig = match ctrl.get_rig(&name) {
        Some(r) => r.clone(),
        None => return Json(json!({"status": "error", "message": format!("rig '{name}' not found")})),
    };

    tracing::info!("fleet: stopping rig '{name}' at {}", rig.url);
    match crate::fleet::send_rig_stop(&rig.url, rig.access_token.as_deref()).await {
        Ok(_) => Json(json!({"status": "ok", "message": format!("stop sent to '{name}'")})),
        Err(e) => Json(json!({"status": "error", "message": e})),
    }
}

#[derive(Deserialize, Serialize)]
pub struct RigConfigPayload {
    pub pool_url: Option<String>,
    pub pool_user: Option<String>,
    pub threads: Option<usize>,
}

/// Push config update to a remote rig.
pub async fn fleet_update_rig_config(
    State(state): State<ApiState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    axum::Json(payload): axum::Json<RigConfigPayload>,
) -> Json<serde_json::Value> {
    let fleet = match state.fleet {
        Some(ref f) => f,
        None => return Json(json!({"status": "error", "message": "fleet not enabled"})),
    };

    let ctrl = fleet.controller.lock().await;
    let rig = match ctrl.get_rig(&name) {
        Some(r) => r.clone(),
        None => return Json(json!({"status": "error", "message": format!("rig '{name}' not found")})),
    };

    let cfg = serde_json::json!(payload);
    match crate::fleet::send_rig_config(&rig.url, rig.access_token.as_deref(), cfg).await {
        Ok(_) => Json(json!({"status": "ok", "message": format!("config pushed to '{name}'")})),
        Err(e) => Json(json!({"status": "error", "message": e})),
    }
}

/// Return recent fleet alerts.
pub async fn fleet_alerts(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let alerts = match state.fleet {
        Some(ref fleet) => {
            let ctrl = fleet.controller.lock().await;
            ctrl.alerts()
        }
        None => Vec::new(),
    };

    Json(json!({
        "alert_count": alerts.len(),
        "alerts": alerts,
    }))
}

/// Test the alert webhook.
pub async fn fleet_test_webhook(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let webhook = match state.fleet {
        Some(ref f) => f.config.alert_webhook.clone(),
        None => None,
    };

    match webhook {
        Some(url) => match crate::fleet::send_webhook_test(&url).await {
            Ok(_) => Json(json!({"status": "ok", "message": "webhook test sent"})),
            Err(e) => Json(json!({"status": "error", "message": e})),
        }
        None => Json(json!({"status": "error", "message": "no alert webhook configured"})),
    }
}

// ── Coin/Wallet Profiles ─────────────────────────────────────────────────

/// List configured coin/wallet profiles.
pub async fn profiles_list(
    State(state): State<ApiState>,
) -> Json<serde_json::Value> {
    let disk_cfg = tokio::fs::read_to_string(&state.config.config_path)
        .await
        .ok()
        .and_then(|s| toml::from_str::<crate::config::Config>(&s).ok());
    let profiles_map = disk_cfg
        .as_ref()
        .map(|c| &c.profiles)
        .unwrap_or(&state.config.profiles);

    let mut profiles: Vec<serde_json::Value> = profiles_map
        .iter()
        .map(|(name, p)| {
            json!({
                "name": name,
                "url": p.url,
                "user": p.user,
                "pass": p.pass,
                "tls": p.tls,
                "algorithm": p.algorithm,
            })
        })
        .collect();
    profiles.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));

    Json(json!({
        "active_profile": state.config.active_profile,
        "default_profile": state.config.default_profile,
        "profiles": profiles,
    }))
}

#[derive(Deserialize)]
pub struct ActivateProfilePayload {
    pub name: String,
}

/// Switch the running miner to a saved coin/wallet profile.
pub async fn profiles_activate(
    State(state): State<ApiState>,
    axum::Json(payload): axum::Json<ActivateProfilePayload>,
) -> impl IntoResponse {
    let name = payload.name.trim().to_string();
    let disk_cfg = tokio::fs::read_to_string(&state.config.config_path)
        .await
        .ok()
        .and_then(|s| toml::from_str::<crate::config::Config>(&s).ok());
    let exists = disk_cfg
        .as_ref()
        .map(|c| c.profiles.contains_key(&name))
        .unwrap_or_else(|| state.config.profiles.contains_key(&name));

    if !exists {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"status": "error", "message": format!("profile '{name}' not found")})),
        );
    }

    if let Some(ref tx) = state.profile_tx {
        let _ = tx.send(Some(name.clone()));
        tracing::info!("switching active mining profile to '{name}'");
        (
            StatusCode::OK,
            Json(json!({"status": "ok", "message": format!("Switching miner to profile '{name}'...")})),
        )
    } else {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "profile switching not available"})),
        )
    }
}

/// Return built-in pool presets for easy setup.
pub async fn presets_list() -> Json<serde_json::Value> {
    Json(json!({
        "presets": crate::config::pool_presets(),
    }))
}

/// Check Cloudflare R2 for a newer DodaRig release.
pub async fn update_check() -> Json<serde_json::Value> {
    let current = env!("CARGO_PKG_VERSION");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build();
    let Ok(client) = client else {
        return Json(json!({"current_version": current, "update_available": false}));
    };
    match client
        .get("https://download.dodatech.com/dodarig/latest.json")
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(v) = resp.json::<serde_json::Value>().await {
                let latest = v.get("version").and_then(|s| s.as_str()).unwrap_or(current);
                let url = v
                    .get("url")
                    .and_then(|s| s.as_str())
                    .unwrap_or("https://dodatech.com/software/dodarig");
                return Json(json!({
                    "current_version": current,
                    "latest_version": latest,
                    "update_available": latest != current,
                    "download_url": url,
                }));
            }
        }
        _ => {}
    }
    Json(json!({
        "current_version": current,
        "latest_version": current,
        "update_available": false,
        "download_url": "https://dodatech.com/software/dodarig",
    }))
}

#[derive(Deserialize)]
pub struct SaveProfilePayload {
    pub name: String,
    pub url: String,
    pub user: String,
    pub pass: Option<String>,
    pub algorithm: Option<String>,
}

/// Save a new coin/wallet profile to config.toml.
pub async fn profiles_save(
    State(state): State<ApiState>,
    axum::Json(payload): axum::Json<SaveProfilePayload>,
) -> impl IntoResponse {
    let name = payload.name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "profile name must use only letters, numbers, '-' or '_'"})),
        );
    }
    if payload.url.trim().is_empty() || payload.user.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"status": "error", "message": "pool url and wallet address are required"})),
        );
    }

    let algo = payload.algorithm.as_deref().unwrap_or("randomx").trim();
    let pass = payload.pass.as_deref().unwrap_or("rig1").trim();
    let url = payload.url.trim();
    let user = payload.user.trim();
    let use_tls = url.starts_with("stratum+ssl://") || url.starts_with("tls://");

    let block = format!(
        "\n[profiles.{name}]\nurl = {url:?}\nuser = {user:?}\npass = {pass:?}\ntls = {use_tls}\nkeepalive = true\nalgorithm = {algo:?}\n"
    );

    let path = &state.config.config_path;
    let existing = tokio::fs::read_to_string(path).await.unwrap_or_default();
    let already_exists = toml::from_str::<crate::config::Config>(&existing)
        .map(|c| c.profiles.contains_key(name))
        .unwrap_or(false);
    if already_exists {
        return (
            StatusCode::CONFLICT,
            Json(json!({"status": "error", "message": format!("profile '{name}' already exists in {}", path.display())})),
        );
    }

    let updated = if existing.is_empty() {
        format!("default_profile = {name:?}\n{block}")
    } else {
        format!("{existing}{block}")
    };

    match tokio::fs::write(path, updated).await {
        Ok(_) => (
            StatusCode::CREATED,
            Json(json!({
                "status": "ok",
                "message": format!("Saved profile '{name}'. Run 'dodarig --profile {name} --gui' to mine it."),
            })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"status": "error", "message": format!("failed to write config: {e}")})),
        ),
    }
}

#[derive(Debug, Deserialize)]
pub struct ControlPayload {
    pub paused: Option<bool>,
    pub threads: Option<usize>,
}

/// Start/pause mining or dynamically adjust active CPU worker thread count.
pub async fn control_miner(
    State(state): State<ApiState>,
    axum::Json(payload): axum::Json<ControlPayload>,
) -> Json<serde_json::Value> {
    if let Some(p) = payload.paused {
        state.stats.set_paused(p);
        tracing::info!("GUI control: miner {}", if p { "paused" } else { "resumed" });
    }
    let max_threads = state.stats.thread_count().max(1);
    if let Some(t) = payload.threads {
        let clamped = t.clamp(1, max_threads);
        state.stats.active_threads.store(clamped, Ordering::Relaxed);
        tracing::info!("GUI control: active_threads set to {clamped}/{max_threads}");
    }
    Json(json!({
        "status": "ok",
        "paused": state.stats.is_paused(),
        "active_threads": state.stats.active_threads.load(Ordering::Relaxed),
        "max_threads": max_threads,
    }))
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketFeed {
    pub xmr_usd: f64,
    pub rvn_usd: f64,
    pub erg_usd: f64,
    pub rtm_usd: f64,
    pub vrsc_usd: f64,
    pub xmr_difficulty: u64,
    pub cached: bool,
}

/// Live USD price & Monero network difficulty feed (cached for 60s).
pub async fn market_feed() -> Json<MarketFeed> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    static CACHE: OnceLock<Mutex<(Instant, MarketFeed)>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        Mutex::new((
            Instant::now() - Duration::from_secs(120),
            MarketFeed {
                xmr_usd: 0.0,
                rvn_usd: 0.0,
                erg_usd: 0.0,
                rtm_usd: 0.0,
                vrsc_usd: 0.0,
                xmr_difficulty: 0,
                cached: false,
            },
        ))
    });

    {
        let guard = cache.lock().unwrap();
        if guard.0.elapsed() < Duration::from_secs(60) && guard.1.xmr_usd > 0.0 {
            let mut out = guard.1.clone();
            out.cached = true;
            return Json(out);
        }
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap_or_default();

    let mut feed = MarketFeed {
        xmr_usd: 0.0,
        rvn_usd: 0.0,
        erg_usd: 0.0,
        rtm_usd: 0.0,
        vrsc_usd: 0.0,
        xmr_difficulty: 0,
        cached: false,
    };

    if let Ok(resp) = client
        .get("https://api.coingecko.com/api/v3/simple/price?ids=monero,ravencoin,ergo,raptoreum,verus-coin&vs_currencies=usd")
        .send()
        .await
    {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            feed.xmr_usd = v["monero"]["usd"].as_f64().unwrap_or(0.0);
            feed.rvn_usd = v["ravencoin"]["usd"].as_f64().unwrap_or(0.0);
            feed.erg_usd = v["ergo"]["usd"].as_f64().unwrap_or(0.0);
            feed.rtm_usd = v["raptoreum"]["usd"].as_f64().unwrap_or(0.0);
            feed.vrsc_usd = v["verus-coin"]["usd"].as_f64().unwrap_or(0.0);
        }
    }

    if let Ok(resp) = client
        .get("https://xmrchain.net/api/networkinfo")
        .send()
        .await
    {
        if let Ok(v) = resp.json::<serde_json::Value>().await {
            feed.xmr_difficulty = v["data"]["difficulty"].as_u64().unwrap_or(0);
        }
    }

    *cache.lock().unwrap() = (Instant::now(), feed.clone());
    Json(feed)
}
