use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use super::{GpuBackend, GpuDevice, GpuHealthStats};

// ── PTX SHA-256 kernel (handles up to 192-byte input) ────────────────────
const SHA256_PTX: &str = r#"
.version 8.0
.target sm_52
.address_size 64

// SHA-256 K constants (first 32 bits of fractional parts of cube roots of first 64 primes)
.global .align 4 .u32 K[64] = {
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

.visible .entry sha256_kernel(
    .param .u64 inp,
    .param .u32 inp_len,
    .param .u64 out
)
{
    // Shared memory: padded buffer (up to 192 bytes) + W[64]
    .shared .align 1 .b8 buf[192];
    .shared .align 4 .b32 W[64];

    .reg .b32 %a, %b, %c, %d, %e, %f, %g, %h;
    .reg .b32 %t0, %t1, %t2, %s0, %s1, %ch, %maj;
    .reg .b32 %i, %j, %tmp, %word, %byte;
    .reg .b64 %in_ptr, %out_ptr;
    .reg .b32 %len, %blk, %nblk, %offset, %pad_len;
    .reg .pred %p;

    ld.param.u64 %in_ptr, [inp];
    ld.param.u32 %len, [inp_len];
    ld.param.u64 %out_ptr, [out];

    // ── Step 1: Copy input to buffer and apply padding ──
    mov.u32 %i, 0;
copy_loop:
    setp.lt.u32 %p, %i, %len;
    @!%p do_pad_0x80;
    ld.global.u8 %byte, [%in_ptr + %i];
    st.shared.u8 [buf + %i], %byte;
    add.u32 %i, %i, 1;
    bra copy_loop;

do_pad_0x80:
    st.shared.u8 [buf + %i], 128;  // 0x80
    add.u32 %i, %i, 1;

    // pad_len = ((len + 9 + 63) / 64) * 64
    add.u32 %nblk, %len, 9;
    add.u32 %nblk, %nblk, 63;
    shr.u32 %nblk, %nblk, 6;
    shl.u32 %pad_len, %nblk, 6;

    // Zero out bytes from %i to pad_len-9
zero_loop:
    sub.u32 %t0, %pad_len, 8;
    setp.lt.u32 %p, %i, %t0;
    @!%p store_len_bytes;
    st.shared.u8 [buf + %i], 0;
    add.u32 %i, %i, 1;
    bra zero_loop;

store_len_bytes:
    // Store big-endian 64-bit bit length at pad_len-8
    shl.b32 %tmp, %len, 3;  // low 32 bits (len*8)
    sub.u32 %i, %pad_len, 8;
    st.shared.u8 [buf + %i], 0; add.u32 %i, %i, 1;
    st.shared.u8 [buf + %i], 0; add.u32 %i, %i, 1;
    st.shared.u8 [buf + %i], 0; add.u32 %i, %i, 1;
    st.shared.u8 [buf + %i], 0; add.u32 %i, %i, 1;
    shr.u32 %byte, %tmp, 24; st.shared.u8 [buf + %i], %byte; add.u32 %i, %i, 1;
    shr.u32 %byte, %tmp, 16; st.shared.u8 [buf + %i], %byte; add.u32 %i, %i, 1;
    shr.u32 %byte, %tmp, 8;  st.shared.u8 [buf + %i], %byte; add.u32 %i, %i, 1;
    st.shared.u8 [buf + %i], %tmp;

    //     ── Step 2: SHA-256 multi-block ──
    // State registers
    .reg .b32 %sa, %sb, %sc, %sd, %se, %sf, %sg, %sh;

    // Initialize state = IV
    mov.u32 %sa, 0x6a09e667;
    mov.u32 %sb, 0xbb67ae85;
    mov.u32 %sc, 0x3c6ef372;
    mov.u32 %sd, 0xa54ff53a;
    mov.u32 %se, 0x510e527f;
    mov.u32 %sf, 0x9b05688c;
    mov.u32 %sg, 0x1f83d9ab;
    mov.u32 %sh, 0x5be0cd19;

    mov.u32 %blk, 0;

block_loop:
    setp.lt.u32 %p, %blk, %nblk;
    @!%p write_out;

    // Copy state to working variables
    mov.u32 %a, %sa;
    mov.u32 %b, %sb;
    mov.u32 %c, %sc;
    mov.u32 %d, %sd;
    mov.u32 %e, %se;
    mov.u32 %f, %sf;
    mov.u32 %g, %sg;
    mov.u32 %h, %sh;

    // ── Load W[0..15] from padded buffer (big-endian) ──
    mov.u32 %i, 0;
load_W:
    setp.lt.u32 %p, %i, 16;
    @!%p expand;

    mul.lo.u32 %offset, %blk, 64;
    mad.lo.u32 %offset, %i, 4, %offset;

    ld.shared.u8 %tmp, [buf + %offset];
    shl.b32 %word, %tmp, 24;
    add.u32 %offset, %offset, 1;
    ld.shared.u8 %tmp, [buf + %offset];
    shl.b32 %tmp, %tmp, 16;
    or.b32 %word, %word, %tmp;
    add.u32 %offset, %offset, 1;
    ld.shared.u8 %tmp, [buf + %offset];
    shl.b32 %tmp, %tmp, 8;
    or.b32 %word, %word, %tmp;
    add.u32 %offset, %offset, 1;
    ld.shared.u8 %tmp, [buf + %offset];
    or.b32 %word, %word, %tmp;

    st.shared.u32 [W + %i*4], %word;
    add.u32 %i, %i, 1;
    bra load_W;

expand:
    // ── Message schedule expansion W[16..63] ──
    mov.u32 %i, 16;
exp_loop:
    setp.lt.u32 %p, %i, 64;
    @!%p compress;

    // s0 = rot(W[i-15], 7) ^ rot(W[i-15], 18) ^ shr(W[i-15], 3)
    sub.u32 %j, %i, 15;
    ld.shared.u32 %tmp, [W + %j*4];
    shf.r.wrap.b32 %t0, %tmp, %tmp, 7;
    shf.r.wrap.b32 %t1, %tmp, %tmp, 18;
    xor.b32 %s0, %t0, %t1;
    shr.u32 %t0, %tmp, 3;
    xor.b32 %s0, %s0, %t0;

    // s1 = rot(W[i-2], 17) ^ rot(W[i-2], 19) ^ shr(W[i-2], 10)
    sub.u32 %j, %i, 2;
    ld.shared.u32 %tmp, [W + %j*4];
    shf.r.wrap.b32 %t0, %tmp, %tmp, 17;
    shf.r.wrap.b32 %t1, %tmp, %tmp, 19;
    xor.b32 %s1, %t0, %t1;
    shr.u32 %t0, %tmp, 10;
    xor.b32 %s1, %s1, %t0;

    // W[i] = W[i-16] + s0 + W[i-7] + s1
    sub.u32 %j, %i, 16;
    ld.shared.u32 %t0, [W + %j*4];
    sub.u32 %j, %i, 7;
    ld.shared.u32 %t1, [W + %j*4];
    add.u32 %tmp, %t0, %s0;
    add.u32 %tmp, %tmp, %t1;
    add.u32 %tmp, %tmp, %s1;
    st.shared.u32 [W + %i*4], %tmp;

    add.u32 %i, %i, 1;
    bra exp_loop;

compress:
    // ── 64 rounds of compression ──
    mov.u32 %i, 0;
comp_loop:
    setp.lt.u32 %p, %i, 64;
    @!%p comp_done;

    // S1 = rot(e, 6) ^ rot(e, 11) ^ rot(e, 25)
    shf.r.wrap.b32 %t0, %e, %e, 6;
    shf.r.wrap.b32 %t1, %e, %e, 11;
    xor.b32 %s1, %t0, %t1;
    shf.r.wrap.b32 %t0, %e, %e, 25;
    xor.b32 %s1, %s1, %t0;

    // ch = (e & f) ^ ((~e) & g)
    and.b32 %t0, %e, %f;
    not.b32 %t1, %e;
    and.b32 %t1, %t1, %g;
    xor.b32 %ch, %t0, %t1;

    // t1 = h + S1 + ch + K[i] + W[i]
    ld.global.u32 %t0, [K + %i*4];
    ld.shared.u32 %t1, [W + %i*4];
    add.u32 %t2, %h, %s1;
    add.u32 %t2, %t2, %ch;
    add.u32 %t2, %t2, %t0;
    add.u32 %t2, %t2, %t1;

    // S0 = rot(a, 2) ^ rot(a, 13) ^ rot(a, 22)
    shf.r.wrap.b32 %t0, %a, %a, 2;
    shf.r.wrap.b32 %t1, %a, %a, 13;
    xor.b32 %s0, %t0, %t1;
    shf.r.wrap.b32 %t0, %a, %a, 22;
    xor.b32 %s0, %s0, %t0;

    // maj = (a & b) ^ (a & c) ^ (b & c)
    and.b32 %t0, %a, %b;
    and.b32 %t1, %a, %c;
    xor.b32 %maj, %t0, %t1;
    and.b32 %t0, %b, %c;
    xor.b32 %maj, %maj, %t0;

    // t2 = S0 + maj
    add.u32 %t1, %s0, %maj;

    // Rotate state
    mov.u32 %h, %g;
    mov.u32 %g, %f;
    mov.u32 %f, %e;
    add.u32 %e, %d, %t2;
    mov.u32 %d, %c;
    mov.u32 %c, %b;
    mov.u32 %b, %a;
    add.u32 %a, %t2, %t1;

    add.u32 %i, %i, 1;
    bra comp_loop;

comp_done:
    // Add working to state: state[i] += working[i]
    add.u32 %sa, %sa, %a;
    add.u32 %sb, %sb, %b;
    add.u32 %sc, %sc, %c;
    add.u32 %sd, %sd, %d;
    add.u32 %se, %se, %e;
    add.u32 %sf, %sf, %f;
    add.u32 %sg, %sg, %g;
    add.u32 %sh, %sh, %h;

    add.u32 %blk, %blk, 1;
    bra block_loop;

write_out:
    // ── Write output from state registers (big-endian) ──
    // sa
    shr.u32 %tmp, %sa, 24; st.global.u8 [%out_ptr + 0], %tmp;
    shr.u32 %tmp, %sa, 16; st.global.u8 [%out_ptr + 1], %tmp;
    shr.u32 %tmp, %sa, 8;  st.global.u8 [%out_ptr + 2], %tmp;
    st.global.u8 [%out_ptr + 3], %sa;
    // sb
    shr.u32 %tmp, %sb, 24; st.global.u8 [%out_ptr + 4], %tmp;
    shr.u32 %tmp, %sb, 16; st.global.u8 [%out_ptr + 5], %tmp;
    shr.u32 %tmp, %sb, 8;  st.global.u8 [%out_ptr + 6], %tmp;
    st.global.u8 [%out_ptr + 7], %sb;
    // sc
    shr.u32 %tmp, %sc, 24; st.global.u8 [%out_ptr + 8], %tmp;
    shr.u32 %tmp, %sc, 16; st.global.u8 [%out_ptr + 9], %tmp;
    shr.u32 %tmp, %sc, 8;  st.global.u8 [%out_ptr + 10], %tmp;
    st.global.u8 [%out_ptr + 11], %sc;
    // sd
    shr.u32 %tmp, %sd, 24; st.global.u8 [%out_ptr + 12], %tmp;
    shr.u32 %tmp, %sd, 16; st.global.u8 [%out_ptr + 13], %tmp;
    shr.u32 %tmp, %sd, 8;  st.global.u8 [%out_ptr + 14], %tmp;
    st.global.u8 [%out_ptr + 15], %sd;
    // se
    shr.u32 %tmp, %se, 24; st.global.u8 [%out_ptr + 16], %tmp;
    shr.u32 %tmp, %se, 16; st.global.u8 [%out_ptr + 17], %tmp;
    shr.u32 %tmp, %se, 8;  st.global.u8 [%out_ptr + 18], %tmp;
    st.global.u8 [%out_ptr + 19], %se;
    // sf
    shr.u32 %tmp, %sf, 24; st.global.u8 [%out_ptr + 20], %tmp;
    shr.u32 %tmp, %sf, 16; st.global.u8 [%out_ptr + 21], %tmp;
    shr.u32 %tmp, %sf, 8;  st.global.u8 [%out_ptr + 22], %tmp;
    st.global.u8 [%out_ptr + 23], %sf;
    // sg
    shr.u32 %tmp, %sg, 24; st.global.u8 [%out_ptr + 24], %tmp;
    shr.u32 %tmp, %sg, 16; st.global.u8 [%out_ptr + 25], %tmp;
    shr.u32 %tmp, %sg, 8;  st.global.u8 [%out_ptr + 26], %tmp;
    st.global.u8 [%out_ptr + 27], %sg;
    // sh
    shr.u32 %tmp, %sh, 24; st.global.u8 [%out_ptr + 28], %tmp;
    shr.u32 %tmp, %sh, 16; st.global.u8 [%out_ptr + 29], %tmp;
    shr.u32 %tmp, %sh, 8;  st.global.u8 [%out_ptr + 30], %tmp;
    st.global.u8 [%out_ptr + 31], %sh;

    ret;
}"#;

type CuFunction = *mut std::ffi::c_void;
type CuModule = *mut std::ffi::c_void;
type CuContext = *mut std::ffi::c_void;
#[allow(dead_code)]
type CuDevice = i32;
type CuDeviceptr = u64;

#[allow(dead_code)]
struct CudaDeviceState {
    ctx: CuContext,
    module: CuModule,
    function: CuFunction,
    d_input: CuDeviceptr,
    d_output: CuDeviceptr,
    input_capacity: usize,
}

// CUDA driver handles are thread-safe for our usage patterns
unsafe impl Send for CudaDeviceState {}
unsafe impl Sync for CudaDeviceState {}

pub struct CudaBackend {
    devices: Vec<GpuDevice>,
    _lib: Arc<libloading::Library>,
    device_states: Mutex<HashMap<usize, CudaDeviceState>>,
}

impl CudaBackend {
    pub fn try_create() -> Option<Self> {
        let lib = Self::load_library()?;
        let count = Self::get_device_count(&lib)?;
        if count == 0 { return None; }
        let mut devices = Vec::with_capacity(count as usize);
        for i in 0..count {
            let name = Self::get_device_name(&lib, i).unwrap_or_else(|| format!("CUDA device {i}"));
            let total_mem = Self::get_device_memory(&lib, i).unwrap_or(0);
            devices.push(GpuDevice { id: i as usize, backend: "CUDA", name, memory: total_mem });
        }
        tracing::info!("CUDA: found {} device(s)", devices.len());
        Some(Self { devices, _lib: Arc::new(lib), device_states: Mutex::new(HashMap::new()) })
    }

    fn load_library() -> Option<libloading::Library> {
        let lib_names = &["libcuda.so.1", "libcuda.so", "nvcuda.dll"];
        for name in lib_names {
            match unsafe { libloading::Library::new(name) } {
                Ok(lib) => return Some(lib),
                Err(_) => continue,
            }
        }
        tracing::debug!("CUDA driver library not found");
        None
    }

    fn get_device_count(lib: &libloading::Library) -> Option<i32> {
        type CuInit = unsafe extern "C" fn(u32) -> i32;
        type CuDeviceGetCount = unsafe extern "C" fn(*mut i32) -> i32;
        let cu_init: libloading::Symbol<CuInit> = unsafe { lib.get(b"cuInit").ok()? };
        let cu_count: libloading::Symbol<CuDeviceGetCount> = unsafe { lib.get(b"cuDeviceGetCount").ok()? };
        let status = unsafe { cu_init(0) };
        if status != 0 { tracing::debug!("cuInit failed: {status}"); return None; }
        let mut count: i32 = 0;
        let status = unsafe { cu_count(&mut count) };
        if status != 0 { return None; }
        Some(count)
    }

    fn get_device_name(lib: &libloading::Library, idx: i32) -> Option<String> {
        type CuDeviceGetName = unsafe extern "C" fn(*mut u8, i32, i32) -> i32;
        let func: libloading::Symbol<CuDeviceGetName> = unsafe { lib.get(b"cuDeviceGetName").ok()? };
        let mut buf = vec![0u8; 256];
        let status = unsafe { func(buf.as_mut_ptr(), 256, idx) };
        if status != 0 { return None; }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..len]).to_string())
    }

    fn get_device_memory(lib: &libloading::Library, idx: i32) -> Option<u64> {
        type CuDeviceTotalMem = unsafe extern "C" fn(*mut u64, i32) -> i32;
        let func: libloading::Symbol<CuDeviceTotalMem> = unsafe { lib.get(b"cuDeviceTotalMem").ok()? };
        let mut mem: u64 = 0;
        let status = unsafe { func(&mut mem, idx) };
        if status != 0 { None } else { Some(mem) }
    }

    fn get_clock_rates(lib: &libloading::Library, idx: i32) -> (u32, u32) {
        type CuDeviceGetAttribute = unsafe extern "C" fn(*mut i32, i32, i32) -> i32;
        let func = match unsafe { lib.get::<CuDeviceGetAttribute>(b"cuDeviceGetAttribute") } {
            Ok(f) => f,
            Err(_) => return (0, 0),
        };
        let core = Self::get_attr(&func, idx, 13);  // CLOCK_RATE
        let mem = Self::get_attr(&func, idx, 36);   // MEMORY_CLOCK_RATE
        (core, mem)
    }

    fn get_attr(
        func: &libloading::Symbol<unsafe extern "C" fn(*mut i32, i32, i32) -> i32>,
        device: i32, attr: i32,
    ) -> u32 {
        let mut val: i32 = 0;
        let status = unsafe { func(&mut val, attr, device) };
        if status == 0 { val.max(0) as u32 } else { 0 }
    }

    /// Get or lazily initialize per-device CUDA state.
    fn ensure_device_state(&self, device_id: usize, lib: &libloading::Library) -> Result<(), crate::error::Error> {
        let mut states = self.device_states.lock().unwrap();
        if states.contains_key(&device_id) {
            return Ok(());
        }

        type CuDeviceGet = unsafe extern "C" fn(*mut i32, i32) -> i32;
        type CuDevicePrimaryCtxRetain = unsafe extern "C" fn(*mut CuContext, i32) -> i32;
        type CuModuleLoadDataEx = unsafe extern "C" fn(*mut CuModule, *const std::ffi::c_void, u32, *mut u32, *mut *mut std::ffi::c_void) -> i32;
        type CuModuleGetFunction = unsafe extern "C" fn(*mut CuFunction, CuModule, *const i8) -> i32;
        type CuMemAlloc = unsafe extern "C" fn(*mut CuDeviceptr, usize) -> i32;

        let cu_dev_get: libloading::Symbol<CuDeviceGet> = unsafe { lib.get(b"cuDeviceGet").map_err(|_| {
            crate::error::Error::Protocol("cuDeviceGet not found".into())
        })? };

        let cu_retain: libloading::Symbol<CuDevicePrimaryCtxRetain> = unsafe { lib.get(b"cuDevicePrimaryCtxRetain").map_err(|_| {
            crate::error::Error::Protocol("cuDevicePrimaryCtxRetain not found".into())
        })? };

        let cu_mod_load: libloading::Symbol<CuModuleLoadDataEx> = unsafe { lib.get(b"cuModuleLoadDataEx").map_err(|_| {
            crate::error::Error::Protocol("cuModuleLoadDataEx not found".into())
        })? };

        let cu_mod_func: libloading::Symbol<CuModuleGetFunction> = unsafe { lib.get(b"cuModuleGetFunction").map_err(|_| {
            crate::error::Error::Protocol("cuModuleGetFunction not found".into())
        })? };

        let cu_mem_alloc: libloading::Symbol<CuMemAlloc> = unsafe { lib.get(b"cuMemAlloc").map_err(|_| {
            crate::error::Error::Protocol("cuMemAlloc not found".into())
        })? };

        let mut cu_dev: i32 = 0;
        let status = unsafe { cu_dev_get(&mut cu_dev, device_id as i32) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuDeviceGet({device_id}) failed: {status}")));
        }

        let mut ctx: CuContext = std::ptr::null_mut();
        let status = unsafe { cu_retain(&mut ctx, cu_dev) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuDevicePrimaryCtxRetain failed: {status}")));
        }

        let ptx_bytes = SHA256_PTX.as_bytes();
        let mut module: CuModule = std::ptr::null_mut();
        let status = unsafe { cu_mod_load(&mut module, ptx_bytes.as_ptr() as *const _, 0, std::ptr::null_mut(), std::ptr::null_mut()) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuModuleLoadDataEx failed: {status}")));
        }

        let func_name = "sha256_kernel\0";
        let mut function: CuFunction = std::ptr::null_mut() as _;
        let status = unsafe { cu_mod_func(&mut function, module, func_name.as_ptr() as *const i8) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuModuleGetFunction failed: {status}")));
        }

        // Allocate device memory (192 bytes input + 32 bytes output)
        let mut d_input: CuDeviceptr = 0;
        let mut d_output: CuDeviceptr = 0;
        let status = unsafe { cu_mem_alloc(&mut d_input, 192) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuMemAlloc input failed: {status}")));
        }
        let status = unsafe { cu_mem_alloc(&mut d_output, 32) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuMemAlloc output failed: {status}")));
        }

        states.insert(device_id, CudaDeviceState {
            ctx, module, function,
            d_input, d_output, input_capacity: 192,
        });
        Ok(())
    }
}

impl GpuBackend for CudaBackend {
    fn name(&self) -> &'static str { "CUDA" }
    fn devices(&self) -> Vec<GpuDevice> { self.devices.clone() }

    fn calculate_hash(&self, device_id: usize, data: &[u8]) -> Result<[u8; 32], crate::error::Error> {
        if data.len() > 192 {
            return Err(crate::error::Error::Protocol(format!("CUDA kernel input too long: {}", data.len())));
        }

        self.ensure_device_state(device_id, &self._lib)?;

        type CuCtxSetCurrent = unsafe extern "C" fn(CuContext) -> i32;
        type CuMemcpyHtoD = unsafe extern "C" fn(CuDeviceptr, *const std::ffi::c_void, usize) -> i32;
        type CuLaunchKernel = unsafe extern "C" fn(
            CuFunction, u32, u32, u32, u32, u32, u32, u32, CuContext, *mut *mut std::ffi::c_void, *mut *mut std::ffi::c_void
        ) -> i32;
        type CuCtxSynchronize = unsafe extern "C" fn() -> i32;
        type CuMemcpyDtoH = unsafe extern "C" fn(*mut std::ffi::c_void, CuDeviceptr, usize) -> i32;

        let states = self.device_states.lock().unwrap();
        let state = states.get(&device_id).ok_or_else(|| {
            crate::error::Error::Protocol(format!("no CUDA state for device {device_id}"))
        })?;

        let lib = &self._lib;
        let cu_set_ctx: libloading::Symbol<CuCtxSetCurrent> = unsafe {
            lib.get(b"cuCtxSetCurrent").map_err(|_| {
                crate::error::Error::Protocol("cuCtxSetCurrent not found".into())
            })?
        };
        let cu_htod: libloading::Symbol<CuMemcpyHtoD> = unsafe {
            lib.get(b"cuMemcpyHtoD").map_err(|_| {
                crate::error::Error::Protocol("cuMemcpyHtoD not found".into())
            })?
        };
        let cu_launch: libloading::Symbol<CuLaunchKernel> = unsafe {
            lib.get(b"cuLaunchKernel").map_err(|_| {
                crate::error::Error::Protocol("cuLaunchKernel not found".into())
            })?
        };
        let cu_sync: libloading::Symbol<CuCtxSynchronize> = unsafe {
            lib.get(b"cuCtxSynchronize").map_err(|_| {
                crate::error::Error::Protocol("cuCtxSynchronize not found".into())
            })?
        };
        let cu_dtoh: libloading::Symbol<CuMemcpyDtoH> = unsafe {
            lib.get(b"cuMemcpyDtoH").map_err(|_| {
                crate::error::Error::Protocol("cuMemcpyDtoH not found".into())
            })?
        };

        // Set context
        let status = unsafe { cu_set_ctx(state.ctx) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuCtxSetCurrent failed: {status}")));
        }

        // Copy input to device
        let status = unsafe { cu_htod(state.d_input, data.as_ptr() as *const _, data.len()) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuMemcpyHtoD failed: {status}")));
        }

        // Prepare kernel parameters: pointers to input, len, output
        let mut params: Vec<*mut std::ffi::c_void> = Vec::new();
        let inp_ptr = &state.d_input as *const CuDeviceptr as *mut std::ffi::c_void;
        let len_val = data.len() as u32;
        let len_ptr = &len_val as *const u32 as *mut std::ffi::c_void;
        let out_ptr = &state.d_output as *const CuDeviceptr as *mut std::ffi::c_void;
        params.push(inp_ptr);
        params.push(len_ptr);
        params.push(out_ptr);

        // Launch kernel: 1 block, 1 thread (single-threaded SHA-256)
        let status = unsafe { cu_launch(state.function, 1, 1, 1, 1, 1, 1, 0, std::ptr::null_mut(), params.as_mut_ptr(), std::ptr::null_mut()) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuLaunchKernel failed: {status}")));
        }

        // Synchronize
        let status = unsafe { cu_sync() };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuCtxSynchronize failed: {status}")));
        }

        // Copy output back
        let mut hash = [0u8; 32];
        let status = unsafe { cu_dtoh(hash.as_mut_ptr() as *mut _, state.d_output, 32) };
        if status != 0 {
            return Err(crate::error::Error::Protocol(format!("cuMemcpyDtoH failed: {status}")));
        }

        Ok(hash)
    }

    fn health_stats(&self, device_id: usize) -> Result<GpuHealthStats, crate::error::Error> {
        let dev = self.devices.get(device_id)
            .ok_or_else(|| crate::error::Error::Protocol(format!("CUDA device {device_id} not found")))?;
        let (core_clock, mem_clock) = Self::get_clock_rates(&self._lib, dev.id as i32);

        let (mut temperature, mut power, mut fan_speed) = (0.0, 0.0, 0.0);
        if let Ok(nvml) = nvml_wrapper::Nvml::init() {
            if let Ok(nvml_dev) = nvml.device_by_index(dev.id as u32) {
                if let Ok(t) = nvml_dev.temperature(nvml_wrapper::enum_wrappers::device::TemperatureSensor::Gpu) {
                    temperature = t as f32;
                }
                if let Ok(mw) = nvml_dev.power_usage() {
                    power = mw as f32 / 1000.0;
                }
                if let Ok(fan) = nvml_dev.fan_speed(0) {
                    fan_speed = fan as f32;
                }
            }
        }

        Ok(GpuHealthStats {
            temperature,
            power,
            fan_speed,
            core_clock,
            memory_clock: mem_clock,
        })
    }
}
