#[cfg(target_os = "linux")]
pub fn try_lock_memory() -> Result<(), super::error::Error> {
    let result = unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) };
    if result != 0 {
        tracing::warn!("mlockall failed (not running as root?) — huge pages may not work");
    } else {
        tracing::info!("mlockall succeeded — memory locked");
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn try_lock_memory() -> Result<(), super::error::Error> {
    tracing::info!("mlockall not supported on this platform");
    Ok(())
}

pub fn huge_page_size() -> usize {
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_to_string("/proc/meminfo") {
            Ok(info) => {
                for line in info.lines() {
                    if line.starts_with("HugePagesize:") {
                        let parts: Vec<&str> = line.split_whitespace().collect();
                        if parts.len() >= 2 {
                            if let Ok(kb) = parts[1].parse::<usize>() {
                                return kb * 1024;
                            }
                        }
                    }
                }
                2 * 1024 * 1024
            }
            Err(_) => 2 * 1024 * 1024,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        2 * 1024 * 1024
    }
}

/// Auto-detect whether huge pages are available and configured.
pub fn huge_pages_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/sys/kernel/mm/hugepages/hugepages-2048kB/nr_hugepages")
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(|n| n > 0)
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}
