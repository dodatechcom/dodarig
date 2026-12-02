use tracing;

#[cfg(target_os = "linux")]
pub fn set_affinity(cpu_id: usize) -> Result<(), String> {
    if cpu_id >= 1024 {
        return Err(format!("cpu_id {cpu_id} exceeds maximum CPU_SETSIZE (1024)"));
    }
    unsafe {
        let mut mask: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(cpu_id, &mut mask);
        let ret = libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mask);
        if ret != 0 {
            return Err(format!("sched_setaffinity({cpu_id}): {}", std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn set_affinity(_cpu_id: usize) -> Result<(), String> {
    tracing::debug!("CPU affinity not supported on this platform");
    Ok(())
}

/// Pin the current thread to a NUMA node by setting affinity to its first CPU.
#[cfg(target_os = "linux")]
pub fn set_numa_affinity(node_id: usize) -> Result<(), String> {
    let path = format!("/sys/devices/system/node/node{node_id}/cpulist");
    let cpulist = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {path}: {e}"))?;
    let first = cpulist
        .trim()
        .split(',')
        .next()
        .and_then(|s| s.split('-').next())
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or_else(|| format!("cannot parse cpulist for node {node_id}"))?;
    set_affinity(first)?;
    tracing::debug!("pinned to NUMA node {node_id} (CPU {first})");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn set_numa_affinity(_node_id: usize) -> Result<(), String> {
    Ok(())
}
