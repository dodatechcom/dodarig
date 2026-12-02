use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::config::{FleetConfig, FleetRigConfig};
use crate::telemetry::Stats;

#[derive(Debug, Clone, serde::Serialize)]
pub struct FleetRigStatus {
    pub name: String,
    pub url: String,
    pub online: bool,
    pub hashrate: f64,
    pub shares_accepted: u64,
    pub shares_rejected: u64,
    pub uptime_secs: u64,
    pub pool_url: Option<String>,
    pub pool_user: Option<String>,
    pub threads: usize,
    pub gpu_devices: usize,
    pub version: Option<String>,
    pub last_seen: Option<u64>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FleetAlert {
    pub timestamp: u64,
    pub rig_name: String,
    pub message: String,
    pub severity: String,
}

pub struct FleetController {
    config: FleetConfig,
    rigs: HashMap<String, FleetRigConfig>,
    statuses: HashMap<String, FleetRigStatus>,
    alerts: Vec<FleetAlert>,
    last_poll: Instant,
}

impl FleetController {
    pub fn new(config: FleetConfig) -> Self {
        let mut rigs = HashMap::new();
        for rig in &config.rigs {
            rigs.insert(rig.name.clone(), rig.clone());
        }
        Self {
            statuses: HashMap::new(),
            rigs,
            alerts: Vec::new(),
            last_poll: Instant::now(),
            config,
        }
    }

    pub fn statuses(&self) -> Vec<FleetRigStatus> {
        let mut v: Vec<_> = self.statuses.values().cloned().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    pub fn alerts(&self) -> Vec<FleetAlert> {
        let mut v = self.alerts.clone();
        v.reverse();
        v.truncate(100);
        v
    }

    pub fn add_alert(&mut self, alert: FleetAlert) {
        self.alerts.push(alert);
        if self.alerts.len() > 1000 {
            self.alerts.remove(0);
        }
    }

    pub fn add_rig_inner(&mut self, rig: FleetRigConfig) {
        self.rigs.insert(rig.name.clone(), rig.clone());
    }

    pub fn remove_rig_inner(&mut self, name: &str) {
        self.rigs.remove(name);
        self.statuses.remove(name);
    }

    pub fn has_rig(&self, name: &str) -> bool {
        self.rigs.contains_key(name)
    }

    pub fn get_rig(&self, name: &str) -> Option<&FleetRigConfig> {
        self.rigs.get(name)
    }

    async fn poll_single(rig: &FleetRigConfig) -> Option<FleetRigStatus> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .ok()?;

        let summary_url = format!("{}/api/summary", rig.url.trim_end_matches('/'));
        let summary_resp = client.get(&summary_url).send().await.ok()?;
        if !summary_resp.status().is_success() {
            return None;
        }
        #[derive(serde::Deserialize)]
        struct Summary {
            hashrate: Option<f64>,
            shares_accepted: Option<u64>,
            shares_rejected: Option<u64>,
            uptime_secs: Option<u64>,
            pool_url: Option<String>,
            pool_user: Option<String>,
            version: Option<String>,
            threads: Option<usize>,
        }
        let s: Summary = summary_resp.json().await.ok()?;

        let gpu_count = if !rig.access_token.is_some() {
            0
        } else {
            let gpu_url = format!("{}/api/gpu/devices", rig.url.trim_end_matches('/'));
            let token = rig.access_token.as_deref().unwrap_or("");
            let gpu_resp = client
                .get(&gpu_url)
                .header("Authorization", format!("Bearer {token}"))
                .send()
                .await
                .ok()?;
            if gpu_resp.status().is_success() {
                #[derive(serde::Deserialize)]
                #[allow(dead_code)]
                struct GpuDev { id: usize }
                let devs: Vec<GpuDev> = gpu_resp.json().await.unwrap_or_default();
                devs.len()
            } else {
                0
            }
        };

        Some(FleetRigStatus {
            name: rig.name.clone(),
            url: rig.url.clone(),
            online: true,
            hashrate: s.hashrate.unwrap_or(0.0),
            shares_accepted: s.shares_accepted.unwrap_or(0),
            shares_rejected: s.shares_rejected.unwrap_or(0),
            uptime_secs: s.uptime_secs.unwrap_or(0),
            pool_url: s.pool_url,
            pool_user: s.pool_user,
            threads: s.threads.unwrap_or(0),
            gpu_devices: gpu_count,
            version: s.version,
            last_seen: Some(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()),
        })
    }

    pub async fn tick(&mut self) {
        if self.last_poll.elapsed() < Duration::from_secs(self.config.poll_interval_secs) {
            return;
        }
        self.last_poll = Instant::now();

        let rigs: Vec<FleetRigConfig> = self.rigs.values().cloned().collect();
        for rig in rigs {
            let status = Self::poll_single(&rig).await;
            match status {
                Some(s) => {
                    let prev = self.statuses.get(&rig.name);
                    if prev.is_none() || !prev.unwrap().online {
                        self.add_alert(FleetAlert {
                            timestamp: std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs(),
                            rig_name: rig.name.clone(),
                            message: "rig came online".to_string(),
                            severity: "info".to_string(),
                        });
                    }
                    self.statuses.insert(rig.name.clone(), s);
                }
                None => {
                    let prev_online = self.statuses.get(&rig.name)
                        .map(|s| s.online)
                        .unwrap_or(false);
                    if prev_online {
                        self.add_alert(FleetAlert {
                            timestamp: std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs(),
                            rig_name: rig.name.clone(),
                            message: "rig went offline".to_string(),
                            severity: "critical".to_string(),
                        });
                    }
                    let entry = self.statuses.entry(rig.name.clone()).or_insert(FleetRigStatus {
                        name: rig.name.clone(),
                        url: rig.url.clone(),
                        online: false,
                        hashrate: 0.0,
                        shares_accepted: 0,
                        shares_rejected: 0,
                        uptime_secs: 0,
                        pool_url: None,
                        pool_user: None,
                        threads: 0,
                        gpu_devices: 0,
                        version: None,
                        last_seen: None,
                    });
                    entry.online = false;
                    entry.last_seen = Some(std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs());
                }
            }
        }
    }
}

/// Alerting thresholds.
pub struct AlertConfig {
    pub min_hashrate: u64,
    pub max_temp: f32,
    pub check_interval: Duration,
    pub webhook_url: Option<String>,
    pub pause_on_battery: bool,
    pub pause_temp_threshold: Option<f32>,
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            min_hashrate: 100,
            max_temp: 85.0,
            check_interval: Duration::from_secs(15),
            webhook_url: None,
            pause_on_battery: false,
            pause_temp_threshold: None,
        }
    }
}

/// Monitors this rig's health and sends alerts.
pub struct AlertManager {
    pub config: AlertConfig,
    stats: Arc<Stats>,
    alert_count: usize,
    prev_hashes: u64,
}

impl AlertManager {
    pub fn new(stats: Arc<Stats>) -> Self {
        Self {
            config: AlertConfig::default(),
            stats,
            alert_count: 0,
            prev_hashes: 0,
        }
    }

    async fn send_webhook(&self, message: &str) {
        if let Some(ref url) = self.config.webhook_url {
            let payload = serde_json::json!({
                "text": message,
                "source": "dodarig",
            });
            let client = reqwest::Client::new();
            if let Err(e) = client.post(url).json(&payload).send().await {
                tracing::warn!("webhook send failed: {e}");
            }
        }
    }

    pub async fn run(&mut self) {
        let mut interval = tokio::time::interval(self.config.check_interval);
        // Skip the immediate initial tick to allow miner startup grace period
        interval.tick().await;

        let mut components = sysinfo::Components::new_with_refreshed_list().ok();

        loop {
            interval.tick().await;

            let hashes = self.stats.hashes_computed.load(Ordering::Relaxed);
            let rate = hashes.saturating_sub(self.prev_hashes);
            let hashrate = rate as f64 / self.config.check_interval.as_secs_f64();

            if hashrate < self.config.min_hashrate as f64 {
                let msg = format!(
                    "hashrate too low — {:.0} H/s (threshold: {} H/s)",
                    hashrate, self.config.min_hashrate,
                );
                tracing::warn!("ALERT: {msg}");
                self.send_webhook(&msg).await;
            }

            let mut max_observed_temp: f32 = 0.0;
            if let Some(ref mut comps) = components {
                comps.refresh(true);
                for comp in comps.iter() {
                    if let Some(temp) = comp.temperature() {
                        if temp > max_observed_temp {
                            max_observed_temp = temp;
                        }
                        if temp > self.config.max_temp {
                            let msg = format!(
                                "high temperature on {}: {:.1}°C (threshold: {:.1}°C)",
                                comp.label(), temp, self.config.max_temp,
                            );
                            tracing::warn!("ALERT: {msg}");
                            self.send_webhook(&msg).await;
                        }
                    }
                }
            }

            // Auto-pause on battery or high CPU temperature
            let on_battery = self.config.pause_on_battery && is_on_battery();
            let was_paused = self.stats.is_paused();
            let overheated = match self.config.pause_temp_threshold {
                Some(limit) if was_paused => max_observed_temp > (limit - 5.0),
                Some(limit) => max_observed_temp > limit,
                None => false,
            };
            let should_pause = on_battery || overheated;
            if should_pause != was_paused {
                self.stats.set_paused(should_pause);
                if should_pause {
                    tracing::warn!("mining paused (on_battery={on_battery}, temp={max_observed_temp:.1}°C)");
                } else {
                    tracing::info!("mining resumed (AC power & temp={max_observed_temp:.1}°C)");
                }
            }

            if self.stats.accepted_count() == 0 && self.stats.rejected_count() == 0 && self.alert_count < 1 {
                let msg = "no shares submitted since miner started".to_string();
                tracing::warn!("ALERT: {msg}");
                self.send_webhook(&msg).await;
                self.alert_count += 1;
            }

            self.prev_hashes = hashes;
        }
    }
}

// Public API for fleet operations (used by API routes)
pub async fn send_rig_restart(url: &str, token: Option<&str>) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.post(format!("{}/api/restart", url.trim_end_matches('/')));
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    req.send().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn send_rig_stop(url: &str, token: Option<&str>) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.post(format!("{}/api/stop", url.trim_end_matches('/')));
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    req.send().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn send_rig_config(url: &str, token: Option<&str>, config: serde_json::Value) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.put(format!("{}/api/config", url.trim_end_matches('/')))
        .json(&config);
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    req.send().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn send_webhook_test(url: &str) -> Result<(), String> {
    let payload = serde_json::json!({
        "text": "DodaRig fleet alert test — OK",
        "source": "dodarig",
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    client.post(url).json(&payload).send().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Fleet state shared across API handlers
pub struct FleetState {
    pub controller: tokio::sync::Mutex<FleetController>,
    pub config: FleetConfig,
    pub alert_manager: Option<Arc<AlertManager>>,
}

/// Detect whether the machine is currently running on battery power.
pub fn is_on_battery() -> bool {
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct SystemPowerStatus {
            ac_line_status: u8,
            battery_flag: u8,
            battery_life_percent: u8,
            system_status_flag: u8,
            battery_life_time: u32,
            battery_full_life_time: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
        }
        let mut status = SystemPowerStatus {
            ac_line_status: 255,
            battery_flag: 0,
            battery_life_percent: 255,
            system_status_flag: 0,
            battery_life_time: 0,
            battery_full_life_time: 0,
        };
        if unsafe { GetSystemPowerStatus(&mut status) } != 0 {
            return status.ac_line_status == 0;
        }
        false
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
            for entry in entries.flatten() {
                let status_path = entry.path().join("status");
                if let Ok(s) = std::fs::read_to_string(status_path) {
                    if s.trim().eq_ignore_ascii_case("Discharging") {
                        return true;
                    }
                }
            }
        }
        false
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        false
    }
}
