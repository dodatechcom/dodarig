<div align="center">
  <img src="assets/dodarig-hero.webp" alt="DodaRig — High-Performance Rust Monero Miner" width="100%" />

  <h1>DodaRig</h1>
  <p><strong>A next-generation Monero (RandomX) CPU miner in pure Rust &mdash; with CLI, Web GUI, Stratum V1 TLS + V2, and an industry-lowest 0.5% dev fee.</strong></p>

  <p>
    <a href="https://download.dodatech.com/dodarig/releases/windows/dodarig-v0.1.0-windows-x86_64.zip"><strong>Download v0.1.0 (Windows .zip)</strong></a> &bull;
    <a href="https://download.dodatech.com/dodarig/releases/windows/SHA256SUMS.txt">SHA-256</a> &bull;
    <a href="https://dodatech.com/software/dodarig">Product Page</a> &bull;
    <a href="https://dodatech.com/docs/dodarig">Full Documentation</a>
  </p>
</div>

---

## Features

- **Per-Thread Lock-Free RandomX:** Each worker thread runs an independent `RandomXVM` sharing a single read-only dataset with JIT, AES-NI, and AVX2/SSSE3 acceleration (`fast` and `light` modes).
- **Lowest 0.5% Dev Fee in the Industry:** 1-in-200 jobs (compared to 1%–5% in other miners), transparently tracked in Prometheus `/metrics` and the Web Dashboard.
- **Easy `--setup` Wizard & Multi-Coin Profiles:** Run `dodarig --setup` once to save your wallet & pool into `config.toml`, and switch coins anytime with `dodarig --profile <name> --gui`.
- **CLI + Built-in Web GUI (`--gui`):** Run headless on Linux servers or pass `--gui` to auto-open the live WebSocket dashboard (`http://127.0.0.1:8080`) with a **Profiles** manager and dark/light/Monero themes.
- **Stratum V1 (TCP + TLS) & Stratum V2:** Auto-negotiates Noise-encrypted Stratum V2 and falls back to Stratum V1 (`stratum+ssl://` / `tls://` via `tokio-rustls`).
- **Built-in Stratum Farm Proxy:** Aggregate multiple downstream rigs onto one upstream pool connection with primary/backup failover.
- **Observability & Thermal Alerts:** Prometheus `/metrics`, REST API, WebSocket `/ws`, NVIDIA NVML telemetry, CPU/system thermal alerts (`sysinfo`), and multi-rig fleet polling.
- **Linux Hardware Auto-Tuning:** Native 2 MB huge pages (`mlockall`), CPU thread pinning (`sched_setaffinity`), NUMA topology detection, and Intel/AMD MSR prefetcher tweaks.

---

## Quick Start

### 1. Easy Interactive Setup (Recommended for First-Time Users)
```bash
dodarig --setup
```
Answer the prompts to save your wallet, pool, and preferences to `config.toml`, then start mining with the Web GUI:
```bash
dodarig --gui
```

### 2. Test with the Sample Config
Copy `config.toml.example` to `config.toml` (it comes pre-filled with a working Monero TLS pool and sample wallet for immediate testing) and run:
```bash
dodarig --profile monero --gui
```

### 3. Offline Benchmark (No Pool Required)
```bash
# Full-speed benchmark (~2 GB RAM)
dodarig --bench --gui -t 4

# Low-memory benchmark (256 MB RAM)
dodarig --bench --gui -t 2 --randomx-mode light
```

---

## Building from Source

### Windows 10 / 11 (64-bit)
1. Install **Rust** (`rustup` / `cargo`), **CMake**, and either **MinGW GCC** (`scoop install gcc cmake`) or **Visual Studio C++ Build Tools**.
2. Build:
   ```powershell
   cargo build --release
   ```

### Linux (x86_64 — Recommended for Dedicated Rigs)
```bash
sudo apt update && sudo apt install -y build-essential cmake pkg-config libssl-dev
sudo sysctl -w vm.nr_hugepages=1280
cargo build --release
```

---

## Documentation

Full guides for setup, multi-coin profiles, Stratum V1 TLS / V2, farm proxy, Linux huge pages, and HTTP API endpoints are available at:
**[https://dodatech.com/docs/dodarig](https://dodatech.com/docs/dodarig)**

## License

Licensed under MIT OR Apache-2.0.
