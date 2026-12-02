use tracing;

/// MSR register addresses for prefetcher control on Intel/AMD.
const MSR_IA32_MISC_ENABLE: u32 = 0x1A0;
const MSR_AMD_DCFG: u32 = 0xC001_1022;

/// Bits in IA32_MISC_ENABLE for Intel prefetchers.
const DISABLE_L2_HW_PREFETCH: u64 = 1 << 9;
const DISABLE_L2_ADJACENT_PREFETCH: u64 = 1 << 19;
const DISABLE_DCU_HW_PREFETCH: u64 = 1 << 37;
const DISABLE_DCU_IP_PREFETCH: u64 = 1 << 39;

/// Bits in MSR_C001_1022 for AMD prefetchers.
#[allow(dead_code)]
const AMD_NB_MEM_CONTROLLER_CFG: u64 = 1 << 0;
const AMD_L2_CACHE_PREFETCH: u64 = 1 << 4;
const AMD_L2_CACHE_PREFETCH_2: u64 = 1 << 5;

/// Apply prefetcher-disable MSR tweaks (RandomX boost equivalent).
///
/// Disables hardware prefetchers to reduce memory bus contention during RandomX.
/// This is the programmatic equivalent of `randomx_boost.sh`.
pub fn apply_msr_mods() -> Result<(), String> {
    let vendor = cpu_vendor();
    match vendor.as_str() {
        "GenuineIntel" => apply_intel_msr(),
        "AuthenticAMD" => apply_amd_msr(),
        _ => {
            tracing::info!("MSR mods not available for CPU vendor: {vendor}");
            Ok(())
        }
    }
}

fn cpu_vendor() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        if let Ok(vendor) = std::fs::read_to_string("/proc/cpuinfo")
            .map(|s| {
                s.lines()
                    .find(|l| l.starts_with("vendor_id"))
                    .and_then(|l| l.split(':').nth(1))
                    .map(|v| v.trim().to_string())
                    .unwrap_or_default()
            })
        {
            return vendor;
        }
    }
    String::new()
}

fn apply_intel_msr() -> Result<(), String> {
    let cpus = num_cpus();
    for cpu in 0..cpus {
        let current = read_msr(cpu, MSR_IA32_MISC_ENABLE)?;
        let disabled = current
            | DISABLE_L2_HW_PREFETCH
            | DISABLE_L2_ADJACENT_PREFETCH
            | DISABLE_DCU_HW_PREFETCH
            | DISABLE_DCU_IP_PREFETCH;
        if disabled != current {
            write_msr(cpu, MSR_IA32_MISC_ENABLE, disabled)?;
            tracing::debug!("CPU {cpu}: prefetchers disabled");
        }
    }
    tracing::info!("Intel MSR mods applied ({cpus} CPUs)");
    Ok(())
}

fn apply_amd_msr() -> Result<(), String> {
    let cpus = num_cpus();
    for cpu in 0..cpus {
        let current = read_msr(cpu, MSR_AMD_DCFG)?;
        let disabled = current | AMD_L2_CACHE_PREFETCH | AMD_L2_CACHE_PREFETCH_2;
        if disabled != current {
            write_msr(cpu, MSR_AMD_DCFG, disabled)?;
            tracing::debug!("CPU {cpu}: prefetchers disabled");
        }
    }
    tracing::info!("AMD MSR mods applied ({cpus} CPUs)");
    Ok(())
}

fn num_cpus() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

#[cfg(target_os = "linux")]
fn read_msr(cpu: usize, reg: u32) -> Result<u64, String> {
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};
    let path = format!("/dev/cpu/{cpu}/msr");
    let mut file = File::open(&path)
        .map_err(|e| format!("cannot open {path}: {e} (need root?)"))?;
    file.seek(SeekFrom::Start(reg as u64))
        .map_err(|e| format!("seek msr: {e}"))?;
    let mut buf = [0u8; 8];
    file.read_exact(&mut buf)
        .map_err(|e| format!("read msr: {e}"))?;
    Ok(u64::from_le_bytes(buf))
}

#[cfg(target_os = "linux")]
fn write_msr(cpu: usize, reg: u32, value: u64) -> Result<(), String> {
    use std::fs::OpenOptions;
    use std::io::{Seek, SeekFrom, Write};
    let path = format!("/dev/cpu/{cpu}/msr");
    let mut file = OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|e| format!("cannot open {path} for writing: {e} (need root?)"))?;
    file.seek(SeekFrom::Start(reg as u64))
        .map_err(|e| format!("seek msr: {e}"))?;
    file.write_all(&value.to_le_bytes())
        .map_err(|e| format!("write msr: {e}"))?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn read_msr(_cpu: usize, _reg: u32) -> Result<u64, String> {
    Err("MSR not supported on this platform".into())
}

#[cfg(not(target_os = "linux"))]
fn write_msr(_cpu: usize, _reg: u32, _value: u64) -> Result<(), String> {
    Err("MSR not supported on this platform".into())
}
