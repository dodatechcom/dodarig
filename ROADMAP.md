# DodaRig Development Roadmap

This document tracks **all supported and planned algorithms and features** for **DodaRig** (`https://dodatech.com/software/dodarig`). We will follow this checklist step by step.

---

## 1. Mining Algorithms

### Currently Implemented
- [x] **RandomX** (CPU — Monero `XMR`, Zephyr `ZEPH`, Wownero `WOW`)
  - Per-thread lock-free `RandomXVM` with shared dataset/cache
  - Hardware-accelerated JIT, AES-NI, AVX2/SSSE3 Argon2 flags
  - `fast` (~2 GB RAM) and `light` (~256 MB RAM) modes

### Planned CPU Algorithms (High Priority)
- [x] **Blake3** (CPU & SIMD-accelerated BLAKE3 PoW) — *`src/algo/blake3.rs`*
- [x] **GhostRider** (Raptoreum `RTM` & CPU altcoins) — *`src/algo/ghostrider.rs`*
- [x] **CryptoNight** (v0, v7, v8, RTO, Heavy) — *`src/algo/cryptonight.rs`*
- [x] **VerusHash 2.2** (VerusCoin `VRSC`) — *`src/algo/verushash.rs`*
- [ ] **Yespower / Yescrypt** (Yenten, Sugarchain, CPU-only coins)
- [ ] **RandomWOW / RandomARQ / RandomSFX** (RandomX variants with custom parameters)

### Planned GPU Algorithms
- [ ] **KawPow** (Ravencoin `RVN`, Firo) — *slot ready in `src/algo/kawpow.rs`, requires CUDA/OpenCL DAG*
- [ ] **Autolykos2** (Ergo `ERG`)
- [ ] **Blake3 / FishHash** (GPU-friendly coins)
- [ ] **Wire Live Stratum Jobs to GPU Workers** (replace dummy header in `src/miner.rs` `run_gpu_mining`)

---

## 2. Core Miner & Hardware Performance
- [x] Multi-threaded worker pool with interleaved nonce striding
- [x] Real Stratum V1 `Accepted` / `Rejected` share confirmation
- [x] Transparent 0.5% dev fee scheduler (`src/fee.rs`)
- [x] Offline benchmark mode (`--bench`)
- [x] Linux huge pages (`mlockall`), `sched_setaffinity`, NUMA & MSR prefetcher tweaks
- [x] Windows 10/11 `SeLockMemoryPrivilege` huge pages support
- [ ] **Full Windows `MEM_LARGE_PAGES` Allocation Verification & Auto-Restart Helper**
- [ ] **Per-Algorithm Auto-Bench & Optimal Thread Count Tuning**
- [ ] **Dual CPU + GPU Simultaneous Mining** (e.g., RandomX on CPU + KawPow on GPU in one process)

---

## 3. Ease of Use, Profiles & Automation
- [x] Interactive `--setup` wizard with built-in pool presets
- [x] Multi-coin / multi-wallet `config.toml` profiles (`--profile`, `--list-profiles`)
- [x] `--gui` flag to auto-launch and open the Web Dashboard in browser
- [x] Pause-on-battery (`--pause-on-battery`) and thermal limit auto-pause (`--max-cpu-temp`)
- [x] Update checker (`--check-update` / `GET /api/update`)
- [ ] **Idle-Only / Gaming Mode** (auto-pause or throttle threads when CPU usage > threshold or a game process is running)
- [ ] **Scheduled Mining Windows** (e.g., mine only during off-peak electricity hours)
- [ ] **Linux `systemd` Service Installer & Windows Startup / Tray App** (`--install-service`)
- [ ] **Self-Updating Binary (`--self-update`)** with SHA-256 verification from R2

---

## 4. Networking, Stratum & Proxy
- [x] Stratum V1 over plain TCP and TLS (`stratum+ssl://`, `tls://` via `tokio-rustls`)
- [x] Stratum V2 Noise-encrypted client with automatic V2 → V1 fallback
- [x] Built-in Stratum Farm Proxy with primary/backup pool failover
- [ ] **Full Downstream Share Forwarding in Stratum Proxy** (relay downstream `mining.authorize` & `mining.submit` to upstream pool)
- [ ] **Profit-Switching / Pool Failover Priority List** (switch automatically between multiple pools/coins based on profitability or uptime)

---

## 5. Web GUI, Observability & Fleet Management
- [x] Embedded WebSocket Dashboard (`/`, `/ws`) with Dark / Light / Monero themes
- [x] Web GUI **Profiles** tab with Quick Pool Presets and 1-click **Mine Now** coin switching
- [x] Estimated Daily XMR earnings card in Web GUI
- [x] Prometheus `/metrics` endpoint & JSON REST API
- [x] NVIDIA GPU health telemetry via NVML (`temperature`, `power`, `fan_speed`)
- [x] CPU/system thermal alerts (`sysinfo`) & webhook notifications
- [x] Multi-rig Fleet Controller & `/api/fleet/*` endpoints
- [ ] **Live USD Price & Network Difficulty Feed** in Web GUI earnings card
- [ ] **AMD GPU Telemetry (ROCm / ADLX)** alongside NVIDIA NVML
- [ ] **GUI Start / Pause / Thread-Count Slider** directly from the Dashboard

---

## 6. Releases & Distribution
- [x] GitHub source repository (`https://github.com/dodatechcom/dodarig`)
- [x] Portable Windows 64-bit release (`dodarig-v0.1.0-windows-x86_64.zip` + `SHA256SUMS.txt` on Cloudflare R2)
- [ ] **Portable Linux 64-bit Release** (`dodarig-v0.1.0-linux-x86_64.tar.gz` + `SHA256SUMS.txt` on R2)
- [ ] **Publish `latest.json` on Cloudflare R2** (`https://download.dodatech.com/dodarig/latest.json`) for `--check-update`
- [ ] **Automated GitHub Actions Release Pipeline** (optional CI for Windows + Linux builds)
