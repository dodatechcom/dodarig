use std::collections::HashMap;
use std::path::{Path, PathBuf};
use clap::Parser;
use serde::{Deserialize, Serialize};

#[derive(Parser, Debug)]
#[command(name = "dodarig", about = "High-performance Monero miner")]
pub struct Cli {
    #[arg(short = 'c', long)]
    pub config: Option<PathBuf>,

    #[arg(short = 'o', long)]
    pub url: Option<String>,

    #[arg(short = 'u', long)]
    pub user: Option<String>,

    #[arg(short = 'p', long)]
    pub pass: Option<String>,

    #[arg(short = 't', long)]
    pub threads: Option<usize>,

    #[arg(long)]
    pub huge_pages: Option<bool>,

    #[arg(long)]
    pub tls: Option<bool>,

    #[arg(long)]
    pub keepalive: Option<bool>,

    #[arg(long)]
    pub randomx_mode: Option<String>,

    #[arg(short = 'a', long)]
    pub algorithm: Option<String>,

    #[arg(long)]
    pub bench: bool,

    #[arg(long)]
    pub gui: bool,

    #[arg(long)]
    pub profile: Option<String>,

    #[arg(long)]
    pub list_profiles: bool,

    #[arg(long)]
    pub setup: bool,

    #[arg(long)]
    pub check_update: bool,

    #[arg(long)]
    pub pause_on_battery: Option<bool>,

    #[arg(long)]
    pub max_cpu_temp: Option<f32>,

    #[arg(long)]
    pub auto_tune: bool,

    #[arg(long)]
    pub auto_elevate: bool,

    #[arg(long)]
    pub idle_only: bool,

    #[arg(long)]
    pub idle_cpu_threshold: Option<f32>,

    #[arg(long)]
    pub gaming_processes: Option<String>,

    #[arg(long)]
    pub schedule: Option<String>,

    #[arg(long)]
    pub install_service: bool,

    #[arg(long)]
    pub self_update: bool,

    #[arg(long)]
    pub api_enabled: Option<bool>,
    #[arg(long)]
    pub api_address: Option<String>,
    #[arg(long)]
    pub api_port: Option<u16>,
    #[arg(long)]
    pub api_access_token: Option<String>,

    #[arg(long)]
    pub stratum_version: Option<String>,

    #[arg(long)]
    pub affinity: Option<String>,

    #[arg(long)]
    pub wrmsr: Option<u32>,

    #[arg(long)]
    pub proxy_enabled: Option<bool>,
    #[arg(long)]
    pub proxy_listen: Option<String>,
    #[arg(long)]
    pub proxy_upstream: Option<String>,
    #[arg(long)]
    pub proxy_upstream_user: Option<String>,
    #[arg(long)]
    pub proxy_upstream_pass: Option<String>,
    #[arg(long)]
    pub proxy_difficulty: Option<u64>,
    #[arg(long)]
    pub proxy_backup_upstream: Option<String>,

    #[arg(long)]
    pub gpu: Option<bool>,
    #[arg(long)]
    pub gpu_threads: Option<usize>,
    #[arg(long)]
    pub gpu_algorithm: Option<String>,
    #[arg(long)]
    pub cuda: Option<bool>,
    #[arg(long)]
    pub opencl: Option<bool>,

    #[arg(long)]
    pub fleet_enabled: Option<bool>,
    #[arg(long)]
    pub fleet_poll_interval: Option<u64>,
    #[arg(long)]
    pub fleet_alert_webhook: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PoolConfig {
    pub url: String,
    pub user: String,
    pub pass: Option<String>,
    #[serde(default)]
    pub tls: bool,
    #[serde(default = "default_true")]
    pub keepalive: bool,
    #[serde(default = "default_stratum_version")]
    pub stratum_version: String,
    #[serde(default = "default_algorithm")]
    pub algorithm: String,
}

fn default_algorithm() -> String { "randomx".to_string() }

#[derive(Debug, Clone, Deserialize)]
pub struct CpuConfig {
    #[serde(default)]
    pub threads: usize,
    #[serde(default)]
    pub affinity: Vec<usize>,
    #[serde(default = "default_hundred")]
    pub max_threads_hint: usize,
    #[serde(default = "default_true")]
    pub r#yield: bool,
    #[serde(default)]
    pub pause_on_battery: bool,
    #[serde(default)]
    pub max_cpu_temp: Option<f32>,
    #[serde(default)]
    pub auto_tune: bool,
    #[serde(default)]
    pub idle_only: bool,
    #[serde(default = "default_idle_threshold")]
    pub idle_cpu_threshold: f32,
    #[serde(default)]
    pub gaming_processes: Vec<String>,
    #[serde(default)]
    pub schedule: Option<String>,
}

fn default_idle_threshold() -> f32 { 35.0 }

#[derive(Debug, Clone, Serialize)]
pub struct PoolPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub coin: &'static str,
    pub url: &'static str,
    pub algorithm: &'static str,
}

pub fn pool_presets() -> &'static [PoolPreset] {
    &[
        PoolPreset {
            id: "supportxmr",
            label: "SupportXMR (Monero TLS)",
            coin: "monero",
            url: "stratum+ssl://pool.supportxmr.com:443",
            algorithm: "randomx",
        },
        PoolPreset {
            id: "moneroocean",
            label: "MoneroOcean (Monero)",
            coin: "monero",
            url: "stratum+tcp://gulf.moneroocean.stream:10128",
            algorithm: "randomx",
        },
        PoolPreset {
            id: "hashvault",
            label: "HashVault (Monero TLS)",
            coin: "monero",
            url: "stratum+ssl://pool.hashvault.pro:443",
            algorithm: "randomx",
        },
        PoolPreset {
            id: "zephyr-herominers",
            label: "HeroMiners (Zephyr)",
            coin: "zephyr",
            url: "stratum+tcp://de.zephyr.herominers.com:1123",
            algorithm: "randomx",
        },
    ]
}

#[derive(Debug, Clone, Deserialize)]
pub struct RandomXConfig {
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_true")]
    pub huge_pages: bool,
    #[serde(default)]
    pub wrmsr: u32,
    #[serde(default)]
    pub cache_qos: bool,
    #[serde(default = "default_true")]
    pub numa: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiConfig {
    #[serde(default = "default_false")]
    pub enabled: bool,
    #[serde(default = "default_api_address")]
    pub address: String,
    #[serde(default = "default_api_port")]
    pub port: u16,
    #[serde(default)]
    pub access_token: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DashboardConfig {
    #[serde(default)]
    pub theme_dir: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GpuConfig {
    #[serde(default = "default_false")]
    pub enabled: bool,
    #[serde(default)]
    pub devices: Vec<usize>,
    #[serde(default = "default_gpu_threads")]
    pub threads_per_device: usize,
    #[serde(default)]
    pub algorithm: Option<String>,
    #[serde(default = "default_false")]
    pub cuda: bool,
    #[serde(default = "default_false")]
    pub opencl: bool,
}

fn default_gpu_threads() -> usize { 2 }

#[derive(Debug, Clone, Deserialize)]
pub struct ProxyConfig {
    #[serde(default = "default_false")]
    pub enabled: bool,
    #[serde(default = "default_proxy_address")]
    pub listen_address: String,
    #[serde(default = "default_proxy_port")]
    pub listen_port: u16,
    #[serde(default = "default_proxy_upstream")]
    pub upstream_url: String,
    #[serde(default = "default_proxy_upstream_user")]
    pub upstream_user: String,
    pub upstream_pass: Option<String>,
    #[serde(default = "default_proxy_difficulty")]
    pub difficulty: u64,
    pub backup_upstream_url: Option<String>,
    pub backup_upstream_user: Option<String>,
    pub backup_upstream_pass: Option<String>,
}

fn default_proxy_address() -> String { "0.0.0.0".to_string() }
fn default_proxy_port() -> u16 { 3333 }
fn default_proxy_upstream() -> String { "pool.supportxmr.com:3333".to_string() }
fn default_proxy_upstream_user() -> String { String::new() }
fn default_proxy_difficulty() -> u64 { 100_000 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetRigConfig {
    pub name: String,
    pub url: String,
    pub access_token: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FleetConfig {
    #[serde(default = "default_false")]
    pub enabled: bool,
    #[serde(default)]
    pub rigs: Vec<FleetRigConfig>,
    #[serde(default = "default_fleet_poll")]
    pub poll_interval_secs: u64,
    pub alert_webhook: Option<String>,
}

fn default_fleet_poll() -> u64 { 30 }

impl Default for FleetConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            rigs: Vec::new(),
            poll_interval_secs: 30,
            alert_webhook: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub pool: Option<PoolConfig>,
    #[serde(default)]
    pub backup_pools: Vec<PoolConfig>,
    #[serde(default)]
    pub default_profile: Option<String>,
    #[serde(default)]
    pub profiles: HashMap<String, PoolConfig>,
    #[serde(skip)]
    pub active_profile: Option<String>,
    #[serde(skip)]
    pub config_path: PathBuf,
    #[serde(default = "default_algorithm")]
    pub algorithm: String,
    #[serde(default)]
    pub cpu: CpuConfig,
    #[serde(default)]
    pub randomx: RandomXConfig,
    #[serde(default)]
    pub api: ApiConfig,
    #[serde(default)]
    pub dashboard: DashboardConfig,
    #[serde(default)]
    pub proxy: ProxyConfig,
    #[serde(default)]
    pub gpu: GpuConfig,
    #[serde(default)]
    pub fleet: FleetConfig,
}

fn default_true() -> bool { true }
fn default_false() -> bool { false }
fn default_hundred() -> usize { 100 }
fn default_mode() -> String { "fast".to_string() }
fn default_stratum_version() -> String { "auto".to_string() }
fn default_api_address() -> String { "127.0.0.1".to_string() }
fn default_api_port() -> u16 { 8080 }

impl Config {
    pub fn load(cli: &Cli) -> Result<Self, super::error::Error> {
        let resolved_path = cli.config.clone().or_else(|| {
            let default = PathBuf::from("config.toml");
            if Path::new(&default).exists() { Some(default) } else { None }
        });

        let mut config = if let Some(ref path) = resolved_path {
            let contents = std::fs::read_to_string(path)
                .map_err(|e| super::error::Error::Config(format!("failed to read config: {e}")))?;
            let mut parsed: Config = toml::from_str(&contents)
                .map_err(|e| super::error::Error::Config(format!("failed to parse config: {e}")))?;
            parsed.config_path = path.clone();
            parsed
        } else {
            Config {
                pool: None,
                backup_pools: Vec::new(),
                default_profile: None,
                profiles: HashMap::new(),
                active_profile: None,
                config_path: PathBuf::from("config.toml"),
            algorithm: default_algorithm(),
                cpu: CpuConfig::default(),
                randomx: RandomXConfig::default(),
                api: ApiConfig::default(),
                dashboard: DashboardConfig::default(),
                proxy: ProxyConfig::default(),
                gpu: GpuConfig::default(),
                fleet: FleetConfig::default(),
            }
        };

        // Resolve named coin/wallet profile if requested or set as default_profile
        if let Some(ref profile_name) = cli.profile {
            let profile = config.profiles.get(profile_name).cloned().ok_or_else(|| {
                let mut available: Vec<&str> = config.profiles.keys().map(|s| s.as_str()).collect();
                available.sort();
                let list = if available.is_empty() {
                    "none configured — run 'dodarig --setup' or edit config.toml".to_string()
                } else {
                    available.join(", ")
                };
                super::error::Error::Config(format!(
                    "profile '{profile_name}' not found (available: {list})"
                ))
            })?;
            config.pool = Some(profile);
            config.active_profile = Some(profile_name.clone());
        } else if config.pool.is_none() {
            if let Some(ref def_name) = config.default_profile {
                if let Some(profile) = config.profiles.get(def_name).cloned() {
                    config.pool = Some(profile);
                    config.active_profile = Some(def_name.clone());
                }
            }
        }

        if let Some(ref url) = cli.url {
            config.pool.get_or_insert(PoolConfig::default()).url = url.clone();
        }
        if let Some(ref user) = cli.user {
            config.pool.get_or_insert(PoolConfig::default()).user = user.clone();
        }
        if let Some(ref pass) = cli.pass {
            config.pool.get_or_insert(PoolConfig::default()).pass = Some(pass.clone());
        }
        if let Some(tls) = cli.tls {
            config.pool.get_or_insert(PoolConfig::default()).tls = tls;
        }
        if let Some(keepalive) = cli.keepalive {
            config.pool.get_or_insert(PoolConfig::default()).keepalive = keepalive;
        }
        if let Some(threads) = cli.threads {
            config.cpu.threads = threads;
        }
        if let Some(pob) = cli.pause_on_battery {
            config.cpu.pause_on_battery = pob;
        }
        if let Some(max_t) = cli.max_cpu_temp {
            config.cpu.max_cpu_temp = Some(max_t);
        }
        if let Some(hp) = cli.huge_pages {
            config.randomx.huge_pages = hp;
        }
        if let Some(ref mode) = cli.randomx_mode {
            config.randomx.mode = mode.clone();
        }
        if let Some(ref algo) = cli.algorithm {
            config.algorithm = algo.clone();
            if let Some(ref mut pool) = config.pool {
                pool.algorithm = algo.clone();
            }
        }
        if let Some(enabled) = cli.api_enabled {
            config.api.enabled = enabled;
        }
        if cli.gui {
            config.api.enabled = true;
        }
        if let Some(ref address) = cli.api_address {
            config.api.address = address.clone();
        }
        if let Some(port) = cli.api_port {
            config.api.port = port;
        }
        if let Some(ref token) = cli.api_access_token {
            config.api.access_token = token.clone();
        }
        if let Some(ref ver) = cli.stratum_version {
            config.pool.get_or_insert(PoolConfig::default()).stratum_version = ver.clone();
        }
        if let Some(ref aff) = cli.affinity {
            config.cpu.affinity = aff.split(',')
                .filter_map(|s| s.trim().parse::<usize>().ok())
                .collect();
        }
        if let Some(wrmsr) = cli.wrmsr {
            config.randomx.wrmsr = wrmsr;
        }
        if let Some(enabled) = cli.proxy_enabled {
            config.proxy.enabled = enabled;
        }
        if let Some(ref listen) = cli.proxy_listen {
            config.proxy.listen_address = listen.clone();
        }
        if let Some(ref upstream) = cli.proxy_upstream {
            config.proxy.upstream_url = upstream.clone();
        }
        if let Some(ref user) = cli.proxy_upstream_user {
            config.proxy.upstream_user = user.clone();
        }
        if let Some(ref pass) = cli.proxy_upstream_pass {
            config.proxy.upstream_pass = Some(pass.clone());
        }
        if let Some(diff) = cli.proxy_difficulty {
            config.proxy.difficulty = diff;
        }
        if let Some(ref backup) = cli.proxy_backup_upstream {
            config.proxy.backup_upstream_url = Some(backup.clone());
        }
        if let Some(enabled) = cli.gpu {
            config.gpu.enabled = enabled;
        }
        if let Some(threads) = cli.gpu_threads {
            config.gpu.threads_per_device = threads;
        }
        if let Some(ref gpu_algo) = cli.gpu_algorithm {
            config.gpu.algorithm = Some(gpu_algo.clone());
        }
        if cli.auto_tune {
            config.cpu.auto_tune = true;
        }
        if cli.idle_only {
            config.cpu.idle_only = true;
        }
        if let Some(thresh) = cli.idle_cpu_threshold {
            config.cpu.idle_cpu_threshold = thresh;
        }
        if let Some(ref procs) = cli.gaming_processes {
            config.cpu.gaming_processes = procs
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        if let Some(ref sched) = cli.schedule {
            config.cpu.schedule = Some(sched.clone());
        }
        if let Some(cuda) = cli.cuda {
            config.gpu.cuda = cuda;
        }
        if let Some(opencl) = cli.opencl {
            config.gpu.opencl = opencl;
        }
        if let Some(enabled) = cli.fleet_enabled {
            config.fleet.enabled = enabled;
        }
        if let Some(interval) = cli.fleet_poll_interval {
            config.fleet.poll_interval_secs = interval;
        }
        if let Some(ref webhook) = cli.fleet_alert_webhook {
            config.fleet.alert_webhook = Some(webhook.clone());
        }
        if cli.bench {
            config.pool = None;
        }

        Ok(config)
    }

    pub fn effective_threads(&self) -> usize {
        if self.cpu.threads > 0 {
            return self.cpu.threads;
        }
        let topo = crate::topology::CpuTopology::detect();
        let suggested = topo.suggested_threads(self.cpu.max_threads_hint);
        tracing::info!(
            "auto-detected {} physical cores, {} logical CPUs, L3 {} — suggested {} threads",
            topo.physical_cores, topo.logical_cpus,
            topo.l3_cache_total.map(|b| format!("{b}B")).unwrap_or("unknown".into()),
            suggested,
        );
        suggested
    }

    pub fn effective_batch_size(&self) -> u64 {
        let topo = crate::topology::CpuTopology::detect();
        topo.suggested_batch_size(self.effective_threads())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pool_config_defaults() {
        let cfg = PoolConfig::default();
        assert!(cfg.url.is_empty());
        assert_eq!(cfg.pass, Some("x".to_string()));
        assert!(!cfg.tls);
        assert!(cfg.keepalive);
        assert_eq!(cfg.stratum_version, "auto");
        assert_eq!(cfg.algorithm, "randomx");
    }

    #[test]
    fn test_cpu_config_defaults() {
        let cfg = CpuConfig::default();
        assert_eq!(cfg.threads, 0);
        assert!(cfg.affinity.is_empty());
        assert_eq!(cfg.max_threads_hint, 100);
        assert!(cfg.r#yield);
    }

    #[test]
    fn test_api_config_defaults() {
        let cfg = ApiConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.address, "127.0.0.1");
        assert_eq!(cfg.port, 8080);
        assert!(cfg.access_token.is_empty());
    }

    #[test]
    fn test_randomx_config_defaults() {
        let cfg = RandomXConfig::default();
        assert_eq!(cfg.mode, "fast");
        assert!(cfg.huge_pages);
        assert_eq!(cfg.wrmsr, 0);
        assert!(!cfg.cache_qos);
        assert!(cfg.numa);
    }

    #[test]
    fn test_proxy_config_defaults() {
        let cfg = ProxyConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.listen_address, "0.0.0.0");
        assert_eq!(cfg.listen_port, 3333);
        assert_eq!(cfg.difficulty, 100_000);
        assert!(cfg.backup_upstream_url.is_none());
    }

    #[test]
    fn test_gpu_config_defaults() {
        let cfg = GpuConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.devices.is_empty());
        assert_eq!(cfg.threads_per_device, 2);
        assert!(!cfg.cuda);
        assert!(!cfg.opencl);
    }

    #[test]
    fn test_fleet_config_defaults() {
        let cfg = FleetConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.rigs.is_empty());
        assert_eq!(cfg.poll_interval_secs, 30);
        assert!(cfg.alert_webhook.is_none());
    }

    #[test]
    fn test_fleet_rig_config_serde() {
        let toml_str = r#"
name = "rig-1"
url = "http://192.168.1.100:8080"
access_token = "secret"
"#;
        let rig: FleetRigConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(rig.name, "rig-1");
        assert_eq!(rig.url, "http://192.168.1.100:8080");
        assert_eq!(rig.access_token, Some("secret".to_string()));
    }

    #[test]
    fn test_fleet_rig_config_no_token() {
        let toml_str = r#"
name = "rig-2"
url = "http://10.0.0.50:8080"
"#;
        let rig: FleetRigConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(rig.name, "rig-2");
        assert!(rig.access_token.is_none());
    }

    #[test]
    fn test_toml_parse_full_config() {
        let toml_str = r#"
[cpu]
threads = 4
affinity = [0, 2, 4, 6]

[randomx]
mode = "light"
huge_pages = false

[api]
enabled = true
port = 9999

[proxy]
enabled = true
upstream_url = "pool.example.com:3333"
upstream_user = "wallet"
difficulty = 50000

[gpu]
enabled = true
threads_per_device = 3
cuda = true

[fleet]
enabled = true
poll_interval_secs = 60

[[fleet.rigs]]
name = "rig-a"
url = "http://10.0.0.1:8080"
"#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.cpu.threads, 4);
        assert_eq!(config.cpu.affinity, vec![0, 2, 4, 6]);
        assert_eq!(config.randomx.mode, "light");
        assert!(!config.randomx.huge_pages);
        assert!(config.api.enabled);
        assert_eq!(config.api.port, 9999);
        assert!(config.proxy.enabled);
        assert_eq!(config.proxy.upstream_url, "pool.example.com:3333");
        assert_eq!(config.proxy.difficulty, 50000);
        assert!(config.gpu.enabled);
        assert_eq!(config.gpu.threads_per_device, 3);
        assert!(config.gpu.cuda);
        assert!(config.fleet.enabled);
        assert_eq!(config.fleet.poll_interval_secs, 60);
        assert_eq!(config.fleet.rigs.len(), 1);
        assert_eq!(config.fleet.rigs[0].name, "rig-a");
    }

    #[test]
    fn test_cli_overrides_pool() {
        let cli = Cli::parse_from(["dodarig", "-o", "pool.com:1111", "-u", "user1", "-p", "pass1"]);
        assert_eq!(cli.url, Some("pool.com:1111".to_string()));
        assert_eq!(cli.user, Some("user1".to_string()));
        assert_eq!(cli.pass, Some("pass1".to_string()));
    }

    #[test]
    fn test_cli_overrides_api() {
        let cli = Cli::parse_from([
            "dodarig", "--api-enabled", "true", "--api-port", "5555", "--api-access-token", "mytoken",
        ]);
        assert_eq!(cli.api_enabled, Some(true));
        assert_eq!(cli.api_port, Some(5555));
        assert_eq!(cli.api_access_token, Some("mytoken".to_string()));
    }

    #[test]
    fn test_cli_overrides_gpu() {
        let cli = Cli::parse_from(["dodarig", "--gpu", "true", "--gpu-threads", "4", "--cuda", "true"]);
        assert_eq!(cli.gpu, Some(true));
        assert_eq!(cli.gpu_threads, Some(4));
        assert_eq!(cli.cuda, Some(true));
    }

    #[test]
    fn test_effective_threads_zero_uses_topology() {
        let cfg = Config {
            cpu: CpuConfig { threads: 0, ..Default::default() },
            ..create_minimal()
        };
        // When threads=0, effective_threads() falls back to topology detection.
        let threads = cfg.effective_threads();
        assert!(threads > 0, "should detect at least 1 thread");
    }

    #[test]
    fn test_effective_threads_explicit() {
        let cfg = Config {
            cpu: CpuConfig { threads: 8, ..Default::default() },
            ..create_minimal()
        };
        assert_eq!(cfg.effective_threads(), 8);
    }

    fn create_minimal() -> Config {
        Config {
            pool: None,
            backup_pools: Vec::new(),
            default_profile: None,
            profiles: HashMap::new(),
            active_profile: None,
            config_path: PathBuf::from("config.toml"),
            algorithm: default_algorithm(),
            cpu: CpuConfig::default(),
            randomx: RandomXConfig::default(),
            api: ApiConfig::default(),
            dashboard: DashboardConfig::default(),
            proxy: ProxyConfig::default(),
            gpu: GpuConfig::default(),
            fleet: FleetConfig::default(),
        }
    }

    #[test]
    fn test_toml_profiles_and_default_selection() {
        let toml_str = r#"
            default_profile = "monero"

            [profiles.monero]
            url = "stratum+ssl://pool.supportxmr.com:443"
            user = "46Be...XMR"
            pass = "rig1"
            tls = true

            [profiles.zephyr]
            url = "stratum+tcp://zeph.pool.example:3333"
            user = "ZEPH...ADDR"
            pass = "rig1"
        "#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(cfg.default_profile.as_deref(), Some("monero"));
        assert_eq!(cfg.profiles.len(), 2);
        assert_eq!(cfg.profiles["monero"].url, "stratum+ssl://pool.supportxmr.com:443");
        assert!(cfg.profiles["monero"].tls);
        assert_eq!(cfg.profiles["zephyr"].user, "ZEPH...ADDR");
    }
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            user: String::new(),
            pass: Some("x".to_string()),
            tls: false,
            keepalive: true,
            stratum_version: default_stratum_version(),
            algorithm: default_algorithm(),
        }
    }
}

impl Default for CpuConfig {
    fn default() -> Self {
        Self {
            threads: 0,
            affinity: Vec::new(),
            max_threads_hint: 100,
            r#yield: true,
            pause_on_battery: false,
            max_cpu_temp: None,
            auto_tune: false,
            idle_only: false,
            idle_cpu_threshold: 35.0,
            gaming_processes: Vec::new(),
            schedule: None,
        }
    }
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            address: "127.0.0.1".to_string(),
            port: 8080,
            access_token: String::new(),
        }
    }
}

impl Default for DashboardConfig {
    fn default() -> Self {
        Self {
            theme_dir: None,
        }
    }
}

impl Default for RandomXConfig {
    fn default() -> Self {
        Self {
            mode: "fast".to_string(),
            huge_pages: true,
            wrmsr: 0,
            cache_qos: false,
            numa: true,
        }
    }
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen_address: "0.0.0.0".to_string(),
            listen_port: 3333,
            upstream_url: "pool.supportxmr.com:3333".to_string(),
            upstream_user: String::new(),
            upstream_pass: None,
            difficulty: 100_000,
            backup_upstream_url: None,
            backup_upstream_user: None,
            backup_upstream_pass: None,
        }
    }
}

impl Default for GpuConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            devices: Vec::new(),
            threads_per_device: 2,
            algorithm: None,
            cuda: false,
            opencl: false,
        }
    }
}
