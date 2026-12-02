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

#[cfg(target_os = "windows")]
pub fn try_lock_memory() -> Result<(), super::error::Error> {
    if win_enable_lock_memory() {
        tracing::info!("Windows SeLockMemoryPrivilege enabled — huge pages ready");
    } else {
        tracing::info!("Windows SeLockMemoryPrivilege not granted (run as Admin or enable 'Lock pages in memory' in secpol.msc)");
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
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
    #[cfg(target_os = "windows")]
    {
        let min = unsafe { GetLargePageMinimum() };
        if min > 0 { min } else { 2 * 1024 * 1024 }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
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
    #[cfg(target_os = "windows")]
    {
        (unsafe { GetLargePageMinimum() > 0 }) && win_enable_lock_memory()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct Luid {
    low_part: u32,
    high_part: i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct LuidAndAttributes {
    luid: Luid,
    attributes: u32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct TokenPrivileges {
    privilege_count: u32,
    privileges: [LuidAndAttributes; 1],
}

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLargePageMinimum() -> usize;
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn GetLastError() -> u32;
    fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(
        process_handle: *mut std::ffi::c_void,
        desired_access: u32,
        token_handle: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn LookupPrivilegeValueA(
        system_name: *const u8,
        name: *const u8,
        luid: *mut Luid,
    ) -> i32;
    fn AdjustTokenPrivileges(
        token_handle: *mut std::ffi::c_void,
        disable_all_privileges: i32,
        new_state: *const TokenPrivileges,
        buffer_length: u32,
        previous_state: *mut std::ffi::c_void,
        return_length: *mut u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
fn win_enable_lock_memory() -> bool {
    const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
    const TOKEN_QUERY: u32 = 0x0008;
    const SE_PRIVILEGE_ENABLED: u32 = 0x00000002;
    const ERROR_SUCCESS: u32 = 0;

    unsafe {
        let mut token: *mut std::ffi::c_void = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut luid = Luid { low_part: 0, high_part: 0 };
        let priv_name = b"SeLockMemoryPrivilege\0";
        if LookupPrivilegeValueA(std::ptr::null(), priv_name.as_ptr(), &mut luid) == 0 {
            CloseHandle(token);
            return false;
        }
        let tp = TokenPrivileges {
            privilege_count: 1,
            privileges: [LuidAndAttributes {
                luid,
                attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let ok = AdjustTokenPrivileges(token, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
        let err = GetLastError();
        CloseHandle(token);
        ok != 0 && err == ERROR_SUCCESS
    }
}
