use std::collections::HashMap;
use std::mem::size_of;
use std::sync::Arc;
use std::sync::Mutex;

use super::{GpuBackend, GpuDevice, GpuHealthStats};

// ── OpenCL C SHA-256 kernel (handles up to 192-byte input) ──────────────
const SHA256_CL: &str = r#"
__kernel void sha256_kernel(__global const uchar* input, uint len, __global uchar* output) {
    uint W[64];
    uint H[8] = {
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19
    };
    uint K[64] = {
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5,
        0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
        0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
        0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
        0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2
    };

    uint nblocks = (len + 9 + 63) / 64;

    uint a = H[0], b = H[1], c = H[2], d = H[3];
    uint e = H[4], f = H[5], g = H[6], h = H[7];

    for (uint blk = 0; blk < nblocks; blk++) {
        // Load block (big-endian) with padding
        for (uint i = 0; i < 16; i++) {
            uint offset = blk * 64 + i * 4;
            if (offset < len) {
                W[i] = ((uint)input[offset] << 24) |
                       ((uint)input[offset+1] << 16) |
                       ((uint)input[offset+2] << 8) |
                       ((uint)input[offset+3]);
            } else if (offset == len) {
                // 0x80 padding
                W[i] = 0x80u << 24;
            } else if (offset > len && offset < blk*64 + 56) {
                W[i] = 0;
            } else if (offset >= blk*64 + 56 && offset < blk*64 + 64) {
                W[i] = 0;
            } else {
                W[i] = 0;
            }
        }

        // Padding: last block gets bit length
        if (blk == nblocks - 1) {
            uint bit_len = len * 8;
            W[15] = bit_len;
            W[14] = 0;
            // Ensure 0x80 is set at position len
            uint pad_byte_offset = len;
            uint pad_word_idx = (pad_byte_offset % 64) / 4;
            uint pad_byte_in_word = pad_byte_offset % 4;
            if (pad_word_idx < 16) {
                W[pad_word_idx] |= 0x80u << (24 - pad_byte_in_word * 8);
            }
        }

        // Expand
        for (uint i = 16; i < 64; i++) {
            uint s0 = rotate(W[i-15], 7u) ^ rotate(W[i-15], 18u) ^ (W[i-15] >> 3u);
            uint s1 = rotate(W[i-2], 17u) ^ rotate(W[i-2], 19u) ^ (W[i-2] >> 10u);
            W[i] = W[i-16] + s0 + W[i-7] + s1;
        }

        // Compression
        uint ta = a, tb = b, tc = c, td = d, te = e, tf = f, tg = g, th = h;
        for (uint i = 0; i < 64; i++) {
            uint S1 = rotate(te, 6u) ^ rotate(te, 11u) ^ rotate(te, 25u);
            uint ch = (te & tf) ^ ((~te) & tg);
            uint t1 = th + S1 + ch + K[i] + W[i];
            uint S0 = rotate(ta, 2u) ^ rotate(ta, 13u) ^ rotate(ta, 22u);
            uint maj = (ta & tb) ^ (ta & tc) ^ (tb & tc);
            uint t2 = S0 + maj;

            th = tg; tg = tf; tf = te; te = td + t1;
            td = tc; tc = tb; tb = ta; ta = t1 + t2;
        }
        a += ta; b += tb; c += tc; d += td;
        e += te; f += tf; g += tg; h += th;
    }

    // Write output big-endian
    output[0]  = a >> 24; output[1]  = a >> 16; output[2]  = a >> 8; output[3]  = a;
    output[4]  = b >> 24; output[5]  = b >> 16; output[6]  = b >> 8; output[7]  = b;
    output[8]  = c >> 24; output[9]  = c >> 16; output[10] = c >> 8; output[11] = c;
    output[12] = d >> 24; output[13] = d >> 16; output[14] = d >> 8; output[15] = d;
    output[16] = e >> 24; output[17] = e >> 16; output[18] = e >> 8; output[19] = e;
    output[20] = f >> 24; output[21] = f >> 16; output[22] = f >> 8; output[23] = f;
    output[24] = g >> 24; output[25] = g >> 16; output[26] = g >> 8; output[27] = g;
    output[28] = h >> 24; output[29] = h >> 16; output[30] = h >> 8; output[31] = h;
}
"#;

// ── OpenCL type aliases ─────────────────────────────────────────────────
type ClInt = i32;
type ClUint = u32;
type ClPlatformId = *mut std::ffi::c_void;
type ClDeviceId = *mut std::ffi::c_void;
type ClContext = *mut std::ffi::c_void;
type ClCommandQueue = *mut std::ffi::c_void;
type ClProgram = *mut std::ffi::c_void;
type ClKernel = *mut std::ffi::c_void;
type ClMem = *mut std::ffi::c_void;
type ClDeviceType = u64;

const CL_DEVICE_TYPE_ALL: ClDeviceType = 0xFFFFFFFF;
const CL_DEVICE_NAME: ClUint = 0x102D;
const CL_DEVICE_GLOBAL_MEM_SIZE: ClUint = 0x101F;
const CL_DEVICE_MAX_CLOCK_FREQUENCY: ClUint = 0x102C;
const CL_MEM_READ_WRITE: u64 = 1;

#[allow(dead_code)]
struct OpenClDeviceState {
    ctx: ClContext,
    queue: ClCommandQueue,
    kernel: ClKernel,
    d_input: ClMem,
    d_output: ClMem,
}

unsafe impl Send for OpenClDeviceState {}
unsafe impl Sync for OpenClDeviceState {}

unsafe impl Send for OpenclBackend {}
unsafe impl Sync for OpenclBackend {}

pub struct OpenclBackend {
    devices: Vec<GpuDevice>,
    _lib: Arc<libloading::Library>,
    #[allow(dead_code)]
    platforms: Vec<ClPlatformId>,
    device_platform_map: Vec<ClPlatformId>,
    device_id_map: Vec<ClDeviceId>,
    device_states: Mutex<HashMap<usize, OpenClDeviceState>>,
}

impl OpenclBackend {
    pub fn try_create() -> Option<Self> {
        let lib = Self::load_library()?;
        let platforms = Self::get_platforms(&lib)?;
        if platforms.is_empty() { return None; }

        let mut devices = Vec::new();
        let mut device_platform_map = Vec::new();
        let mut device_id_map = Vec::new();
        let mut id_counter: usize = 0;

        for &platform in &platforms {
            let dev_ids = Self::get_device_ids(&lib, platform)?;
            for &dev_id in &dev_ids {
                let name = Self::get_device_info_string(&lib, platform, dev_id, CL_DEVICE_NAME)
                    .unwrap_or_else(|| format!("OpenCL device {id_counter}"));
                let mem = Self::get_device_info_u64(&lib, platform, dev_id, CL_DEVICE_GLOBAL_MEM_SIZE)
                    .unwrap_or(0);
                devices.push(GpuDevice { id: id_counter, backend: "OpenCL", name, memory: mem });
                device_platform_map.push(platform);
                device_id_map.push(dev_id);
                id_counter += 1;
            }
        }

        if devices.is_empty() { return None; }
        tracing::info!("OpenCL: found {} device(s)", devices.len());
        Some(Self {
            devices,
            _lib: Arc::new(lib),
            platforms,
            device_platform_map,
            device_id_map,
            device_states: Mutex::new(HashMap::new()),
        })
    }

    fn load_library() -> Option<libloading::Library> {
        let lib_names = &["libOpenCL.so.1", "libOpenCL.so", "OpenCL.dll"];
        for name in lib_names {
            match unsafe { libloading::Library::new(name) } {
                Ok(lib) => return Some(lib),
                Err(_) => continue,
            }
        }
        tracing::debug!("OpenCL ICD library not found");
        None
    }

    fn get_platforms(lib: &libloading::Library) -> Option<Vec<ClPlatformId>> {
        type ClGetPlatformIDs = unsafe extern "C" fn(ClUint, *mut ClPlatformId, *mut ClUint) -> ClInt;
        let func: libloading::Symbol<ClGetPlatformIDs> = unsafe { lib.get(b"clGetPlatformIDs").ok()? };
        let mut num: ClUint = 0;
        let status = unsafe { func(0, std::ptr::null_mut(), &mut num) };
        if status != 0 || num == 0 { return None; }
        let mut platforms: Vec<ClPlatformId> = vec![std::ptr::null_mut(); num as usize];
        let status = unsafe { func(num, platforms.as_mut_ptr(), &mut num) };
        if status != 0 { None } else { Some(platforms) }
    }

    fn get_device_ids(lib: &libloading::Library, platform: ClPlatformId) -> Option<Vec<ClDeviceId>> {
        type ClGetDeviceIDs = unsafe extern "C" fn(ClPlatformId, ClDeviceType, ClUint, *mut ClDeviceId, *mut ClUint) -> ClInt;
        let func: libloading::Symbol<ClGetDeviceIDs> = unsafe { lib.get(b"clGetDeviceIDs").ok()? };
        let mut num: ClUint = 0;
        let status = unsafe { func(platform, CL_DEVICE_TYPE_ALL, 0, std::ptr::null_mut(), &mut num) };
        if status != 0 || num == 0 { return None; }
        let mut devices: Vec<ClDeviceId> = vec![std::ptr::null_mut(); num as usize];
        let status = unsafe { func(platform, CL_DEVICE_TYPE_ALL, num, devices.as_mut_ptr(), &mut num) };
        if status != 0 { None } else { Some(devices) }
    }

    fn get_device_info_string(
        lib: &libloading::Library, _platform: ClPlatformId, device: ClDeviceId, param: ClUint,
    ) -> Option<String> {
        type ClGetDeviceInfo = unsafe extern "C" fn(ClDeviceId, ClUint, usize, *mut std::ffi::c_void, *mut usize) -> ClInt;
        let func: libloading::Symbol<ClGetDeviceInfo> = unsafe { lib.get(b"clGetDeviceInfo").ok()? };
        let mut size: usize = 0;
        let status = unsafe { func(device, param, 0, std::ptr::null_mut(), &mut size) };
        if status != 0 || size == 0 { return None; }
        let mut buf = vec![0u8; size];
        let status = unsafe { func(device, param, size, buf.as_mut_ptr() as *mut _, &mut size) };
        if status != 0 { return None; }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..len]).to_string())
    }

    fn get_device_info_u64(
        lib: &libloading::Library, _platform: ClPlatformId, device: ClDeviceId, param: ClUint,
    ) -> Option<u64> {
        type ClGetDeviceInfo = unsafe extern "C" fn(ClDeviceId, ClUint, usize, *mut std::ffi::c_void, *mut usize) -> ClInt;
        let func: libloading::Symbol<ClGetDeviceInfo> = unsafe { lib.get(b"clGetDeviceInfo").ok()? };
        let mut val: u64 = 0;
        let mut size: usize = 0;
        let status = unsafe { func(device, param, size_of::<u64>(), (&mut val) as *mut u64 as *mut _, &mut size) };
        if status != 0 { None } else { Some(val) }
    }

    fn get_device_info_u32(
        lib: &libloading::Library, device: ClDeviceId, param: ClUint,
    ) -> Option<u32> {
        type ClGetDeviceInfo = unsafe extern "C" fn(ClDeviceId, ClUint, usize, *mut std::ffi::c_void, *mut usize) -> ClInt;
        let func: libloading::Symbol<ClGetDeviceInfo> = unsafe { lib.get(b"clGetDeviceInfo").ok()? };
        let mut val: u32 = 0;
        let mut size: usize = 0;
        let status = unsafe { func(device, param, size_of::<u32>(), (&mut val) as *mut u32 as *mut _, &mut size) };
        if status != 0 { None } else { Some(val) }
    }

    /// Get or lazily initialize per-device OpenCL state.
    fn ensure_device_state(&self, device_id: usize, lib: &libloading::Library) -> Result<(), crate::error::Error> {
        let mut states = self.device_states.lock().unwrap();
        if states.contains_key(&device_id) {
            return Ok(());
        }

        type ClCreateContext = unsafe extern "C" fn(*const std::ffi::c_void, ClUint, *const ClDeviceId, *const std::ffi::c_void, *const std::ffi::c_void, *mut ClInt) -> ClContext;
        type ClCreateCommandQueue = unsafe extern "C" fn(ClContext, ClDeviceId, u64, *mut ClInt) -> ClCommandQueue;
        type ClCreateProgramWithSource = unsafe extern "C" fn(ClContext, ClUint, *const *const i8, *const usize, *mut ClInt) -> ClProgram;
        type ClBuildProgram = unsafe extern "C" fn(ClProgram, ClUint, *const ClDeviceId, *const i8, *const std::ffi::c_void, *const std::ffi::c_void) -> ClInt;
        type ClCreateKernel = unsafe extern "C" fn(ClProgram, *const i8, *mut ClInt) -> ClKernel;
        type ClCreateBuffer = unsafe extern "C" fn(ClContext, u64, usize, *mut std::ffi::c_void, *mut ClInt) -> ClMem;

        let cl_ctx_create: libloading::Symbol<ClCreateContext> = unsafe { lib.get(b"clCreateContext").map_err(|_| {
            crate::error::Error::Protocol("clCreateContext not found".into())
        })? };
        let cl_queue_create: libloading::Symbol<ClCreateCommandQueue> = unsafe { lib.get(b"clCreateCommandQueue").map_err(|_| {
            crate::error::Error::Protocol("clCreateCommandQueue not found".into())
        })? };
        let cl_prog_create: libloading::Symbol<ClCreateProgramWithSource> = unsafe { lib.get(b"clCreateProgramWithSource").map_err(|_| {
            crate::error::Error::Protocol("clCreateProgramWithSource not found".into())
        })? };
        let cl_build: libloading::Symbol<ClBuildProgram> = unsafe { lib.get(b"clBuildProgram").map_err(|_| {
            crate::error::Error::Protocol("clBuildProgram not found".into())
        })? };
        let cl_kernel_create: libloading::Symbol<ClCreateKernel> = unsafe { lib.get(b"clCreateKernel").map_err(|_| {
            crate::error::Error::Protocol("clCreateKernel not found".into())
        })? };
        let cl_buf_create: libloading::Symbol<ClCreateBuffer> = unsafe { lib.get(b"clCreateBuffer").map_err(|_| {
            crate::error::Error::Protocol("clCreateBuffer not found".into())
        })? };

        let plat = self.device_platform_map.get(device_id).copied().unwrap_or(std::ptr::null_mut());
        let dev = self.device_id_map.get(device_id).copied().unwrap_or(std::ptr::null_mut());
        if dev.is_null() {
            return Err(crate::error::Error::Protocol(format!("OpenCL device {device_id} not found")));
        }

        // Create context
        let mut err: ClInt = 0;
        let ctx = unsafe { cl_ctx_create(&plat as *const _ as *const _, 1, &dev as *const _, std::ptr::null(), std::ptr::null(), &mut err) };
        if ctx.is_null() {
            return Err(crate::error::Error::Protocol(format!("clCreateContext failed: {err}")));
        }

        // Create command queue
        let mut err: ClInt = 0;
        let queue = unsafe { cl_queue_create(ctx, dev, 0, &mut err) };
        if queue.is_null() {
            return Err(crate::error::Error::Protocol(format!("clCreateCommandQueue failed: {err}")));
        }

        // Create program from source
        let source_str = SHA256_CL.as_ptr() as *const i8;
        let source_len = SHA256_CL.len();
        let mut err: ClInt = 0;
        let program = unsafe { cl_prog_create(ctx, 1, &source_str, &source_len, &mut err) };
        if program.is_null() {
            return Err(crate::error::Error::Protocol(format!("clCreateProgramWithSource failed: {err}")));
        }

        // Build program
        let status = unsafe { cl_build(program, 1, &dev as *const _, std::ptr::null(), std::ptr::null(), std::ptr::null()) };
        if status != 0 {
            // Try to get build log
            type ClGetProgramBuildInfo = unsafe extern "C" fn(ClProgram, ClDeviceId, ClUint, usize, *mut std::ffi::c_void, *mut usize) -> ClInt;
            const CL_PROGRAM_BUILD_LOG: ClUint = 0x1183;
            if let Ok(f) = unsafe { lib.get::<ClGetProgramBuildInfo>(b"clGetProgramBuildInfo") } {
                let mut log_size: usize = 0;
                unsafe { f(program, dev, CL_PROGRAM_BUILD_LOG, 0, std::ptr::null_mut(), &mut log_size); }
                if log_size > 0 {
                    let mut log = vec![0u8; log_size];
                    unsafe { f(program, dev, CL_PROGRAM_BUILD_LOG, log_size, log.as_mut_ptr() as *mut _, &mut log_size); }
                    let log_str = String::from_utf8_lossy(&log);
                    return Err(crate::error::Error::Protocol(format!("clBuildProgram failed. Log:\n{log_str}")));
                }
            }
            return Err(crate::error::Error::Protocol(format!("clBuildProgram failed: {status}")));
        }

        // Create kernel
        let kernel_name = "sha256_kernel\0";
        let mut err: ClInt = 0;
        let kernel = unsafe { cl_kernel_create(program, kernel_name.as_ptr() as *const i8, &mut err) };
        if kernel.is_null() {
            return Err(crate::error::Error::Protocol(format!("clCreateKernel failed: {err}")));
        }

        // Allocate buffers
        let mut err: ClInt = 0;
        let d_input = unsafe { cl_buf_create(ctx, CL_MEM_READ_WRITE, 192, std::ptr::null_mut(), &mut err) };
        if d_input.is_null() {
            return Err(crate::error::Error::Protocol(format!("clCreateBuffer input failed: {err}")));
        }
        let mut err: ClInt = 0;
        let d_output = unsafe { cl_buf_create(ctx, CL_MEM_READ_WRITE, 32, std::ptr::null_mut(), &mut err) };
        if d_output.is_null() {
            return Err(crate::error::Error::Protocol(format!("clCreateBuffer output failed: {err}")));
        }

        states.insert(device_id, OpenClDeviceState { ctx, queue, kernel, d_input, d_output });
        Ok(())
    }
}

impl GpuBackend for OpenclBackend {
    fn name(&self) -> &'static str { "OpenCL" }
    fn devices(&self) -> Vec<GpuDevice> { self.devices.clone() }

    fn calculate_hash(&self, device_id: usize, data: &[u8]) -> Result<[u8; 32], crate::error::Error> {
        if data.len() > 192 {
            return Err(crate::error::Error::Protocol(format!("OpenCL kernel input too long: {}", data.len())));
        }

        self.ensure_device_state(device_id, &self._lib)?;

        type ClSetKernelArg = unsafe extern "C" fn(ClKernel, ClUint, usize, *const std::ffi::c_void) -> ClInt;
        type ClEnqueueWriteBuffer = unsafe extern "C" fn(ClCommandQueue, ClMem, ClInt, usize, usize, *const std::ffi::c_void, ClUint, *const ClContext, *mut std::ffi::c_void) -> ClInt;
        type ClEnqueueNDRangeKernel = unsafe extern "C" fn(ClCommandQueue, ClKernel, ClUint, *const usize, *const usize, *const usize, ClUint, *const ClContext, *mut std::ffi::c_void) -> ClInt;
        type ClEnqueueReadBuffer = unsafe extern "C" fn(ClCommandQueue, ClMem, ClInt, usize, usize, *mut std::ffi::c_void, ClUint, *const ClContext, *mut std::ffi::c_void) -> ClInt;
        type ClFinish = unsafe extern "C" fn(ClCommandQueue) -> ClInt;

        let states = self.device_states.lock().unwrap();
        let state = states.get(&device_id).ok_or_else(|| {
            crate::error::Error::Protocol(format!("no OpenCL state for device {device_id}"))
        })?;

        let lib = &self._lib;
        let cl_set_arg: libloading::Symbol<ClSetKernelArg> = unsafe { lib.get(b"clSetKernelArg").map_err(|_| {
            crate::error::Error::Protocol("clSetKernelArg not found".into())
        })? };
        let cl_write: libloading::Symbol<ClEnqueueWriteBuffer> = unsafe { lib.get(b"clEnqueueWriteBuffer").map_err(|_| {
            crate::error::Error::Protocol("clEnqueueWriteBuffer not found".into())
        })? };
        let cl_ndrange: libloading::Symbol<ClEnqueueNDRangeKernel> = unsafe { lib.get(b"clEnqueueNDRangeKernel").map_err(|_| {
            crate::error::Error::Protocol("clEnqueueNDRangeKernel not found".into())
        })? };
        let cl_read: libloading::Symbol<ClEnqueueReadBuffer> = unsafe { lib.get(b"clEnqueueReadBuffer").map_err(|_| {
            crate::error::Error::Protocol("clEnqueueReadBuffer not found".into())
        })? };
        let cl_finish: libloading::Symbol<ClFinish> = unsafe { lib.get(b"clFinish").map_err(|_| {
            crate::error::Error::Protocol("clFinish not found".into())
        })? };

        // Write input buffer
        let status = unsafe { cl_write(state.queue, state.d_input, 1, 0, data.len(), data.as_ptr() as *const _, 0, std::ptr::null(), std::ptr::null_mut()) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("clEnqueueWriteBuffer failed: {status}")));
        }

        // Set kernel args: input, len, output
        let len_val = data.len() as u32;
        let status = unsafe { cl_set_arg(state.kernel, 0, size_of::<ClMem>(), &state.d_input as *const _ as *const _) };
        if status != 0 { return Err(crate::error::Error::Protocol(format!("clSetKernelArg(0) failed: {status}"))); }
        let status = unsafe { cl_set_arg(state.kernel, 1, size_of::<u32>(), &len_val as *const _ as *const _) };
        if status != 0 { return Err(crate::error::Error::Protocol(format!("clSetKernelArg(1) failed: {status}"))); }
        let status = unsafe { cl_set_arg(state.kernel, 2, size_of::<ClMem>(), &state.d_output as *const _ as *const _) };
        if status != 0 { return Err(crate::error::Error::Protocol(format!("clSetKernelArg(2) failed: {status}"))); }

        // Launch kernel: 1 global work item (single-threaded SHA-256)
        let global_size: usize = 1;
        let status = unsafe { cl_ndrange(state.queue, state.kernel, 1, std::ptr::null(), &global_size, std::ptr::null(), 0, std::ptr::null(), std::ptr::null_mut()) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("clEnqueueNDRangeKernel failed: {status}")));
        }

        // Finish
        let status = unsafe { cl_finish(state.queue) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("clFinish failed: {status}")));
        }

        // Read output
        let mut hash = [0u8; 32];
        let status = unsafe { cl_read(state.queue, state.d_output, 1, 0, 32, hash.as_mut_ptr() as *mut _, 0, std::ptr::null(), std::ptr::null_mut()) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("clEnqueueReadBuffer failed: {status}")));
        }

        Ok(hash)
    }

    fn health_stats(&self, device_id: usize) -> Result<GpuHealthStats, crate::error::Error> {
        let lib = &self._lib;
        let dev = self.device_id_map.get(device_id).copied().unwrap_or(std::ptr::null_mut());
        if dev.is_null() {
            return Err(crate::error::Error::Protocol(format!("OpenCL device {device_id} not found")));
        }
        let core_clock = Self::get_device_info_u32(lib, dev, CL_DEVICE_MAX_CLOCK_FREQUENCY).unwrap_or(0);
        let (temperature, power, fan_speed) = read_amd_rocm_or_sysfs_telemetry(device_id);
        Ok(GpuHealthStats { temperature, power, fan_speed, core_clock, memory_clock: 0 })
    }
}

fn read_amd_rocm_or_sysfs_telemetry(device_id: usize) -> (f32, f32, f32) {
    // 1. Try rocm-smi JSON output (works on Linux & Windows ROCm/HIP installations)
    if let Ok(output) = std::process::Command::new("rocm-smi")
        .args(["--showtemp", "--showpower", "--showfan", "--json"])
        .output()
    {
        if output.status.success() {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                let key = format!("card{device_id}");
                if let Some(card) = val.get(&key) {
                    let temp = card.get("Temperature (Sensor edge) (C)")
                        .or_else(|| card.get("Temperature (Sensor junction) (C)"))
                        .and_then(|v| v.as_str()?.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let power = card.get("Average Graphics Package Power (W)")
                        .and_then(|v| v.as_str()?.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let fan = card.get("Fan speed (%)")
                        .and_then(|v| v.as_str()?.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    return (temp, power, fan);
                }
            }
        }
    }

    // 2. Linux sysfs hwmon fallback for amdgpu (/sys/class/drm/card{id}/device/hwmon/hwmon*)
    #[cfg(target_os = "linux")]
    {
        let drm_hwmon = format!("/sys/class/drm/card{device_id}/device/hwmon");
        if let Ok(entries) = std::fs::read_dir(&drm_hwmon) {
            for entry in entries.flatten() {
                let p = entry.path();
                let temp = std::fs::read_to_string(p.join("temp1_input"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .map(|mc| mc / 1000.0)
                    .unwrap_or(0.0);
                let power = std::fs::read_to_string(p.join("power1_average"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .map(|uw| uw / 1_000_000.0)
                    .unwrap_or(0.0);
                let fan = std::fs::read_to_string(p.join("pwm1"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .map(|pwm| (pwm / 255.0) * 100.0)
                    .unwrap_or(0.0);
                if temp > 0.0 || power > 0.0 {
                    return (temp, power, fan);
                }
            }
        }
    }

    (0.0, 0.0, 0.0)
}
