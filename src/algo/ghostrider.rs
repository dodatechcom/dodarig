use std::ffi::c_void;
use std::sync::Mutex;
use x16rs_sys as _;

use crate::error::Error;
use super::cryptonight::{cryptonight_hash_params, CryptoNightVariant};
use super::AlgorithmBackend;

const MAX_CN_SCRATCHPAD: usize = 2 * 1024 * 1024; // 2 MiB (CN_Fast)

// FFI bindings to the 15 sphlib 512-bit hash functions compiled into libx16rs.a.
unsafe extern "C" {
    fn sph_blake512_init(cc: *mut c_void);
    fn sph_blake512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_blake512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_bmw512_init(cc: *mut c_void);
    fn sph_bmw512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_bmw512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_groestl512_init(cc: *mut c_void);
    fn sph_groestl512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_groestl512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_jh512_init(cc: *mut c_void);
    fn sph_jh512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_jh512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_keccak512_init(cc: *mut c_void);
    fn sph_keccak512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_keccak512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_skein512_init(cc: *mut c_void);
    fn sph_skein512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_skein512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_luffa512_init(cc: *mut c_void);
    fn sph_luffa512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_luffa512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_cubehash512_init(cc: *mut c_void);
    fn sph_cubehash512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_cubehash512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_shavite512_init(cc: *mut c_void);
    fn sph_shavite512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_shavite512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_simd512_init(cc: *mut c_void);
    fn sph_simd512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_simd512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_echo512_init(cc: *mut c_void);
    fn sph_echo512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_echo512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_hamsi512_init(cc: *mut c_void);
    fn sph_hamsi512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_hamsi512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_fugue512_init(cc: *mut c_void);
    fn sph_fugue512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_fugue512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_shabal512_init(cc: *mut c_void);
    fn sph_shabal512(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_shabal512_close(cc: *mut c_void, dst: *mut u8);

    fn sph_whirlpool_init(cc: *mut c_void);
    fn sph_whirlpool(cc: *mut c_void, data: *const u8, len: usize);
    fn sph_whirlpool_close(cc: *mut c_void, dst: *mut u8);
}

type SphInit = unsafe extern "C" fn(*mut c_void);
type SphUpdate = unsafe extern "C" fn(*mut c_void, *const u8, usize);
type SphClose = unsafe extern "C" fn(*mut c_void, *mut u8);

const CORE_ALGOS: [(SphInit, SphUpdate, SphClose); 15] = [
    (sph_blake512_init, sph_blake512, sph_blake512_close),
    (sph_bmw512_init, sph_bmw512, sph_bmw512_close),
    (sph_groestl512_init, sph_groestl512, sph_groestl512_close),
    (sph_jh512_init, sph_jh512, sph_jh512_close),
    (sph_keccak512_init, sph_keccak512, sph_keccak512_close),
    (sph_skein512_init, sph_skein512, sph_skein512_close),
    (sph_luffa512_init, sph_luffa512, sph_luffa512_close),
    (sph_cubehash512_init, sph_cubehash512, sph_cubehash512_close),
    (sph_shavite512_init, sph_shavite512, sph_shavite512_close),
    (sph_simd512_init, sph_simd512, sph_simd512_close),
    (sph_echo512_init, sph_echo512, sph_echo512_close),
    (sph_hamsi512_init, sph_hamsi512, sph_hamsi512_close),
    (sph_fugue512_init, sph_fugue512, sph_fugue512_close),
    (sph_shabal512_init, sph_shabal512, sph_shabal512_close),
    (sph_whirlpool_init, sph_whirlpool, sph_whirlpool_close),
];

/// GhostRider proof-of-work backend (Raptoreum `RTM` & CPU altcoins).
///
/// Combines 15 X15-style 512-bit hash functions and 6 CryptoNight sub-variants
/// in a 3 × (5 core + 1 CryptoNight) pipeline ordered by `prev_block_hash`.
pub struct GhostRider {
    scratchpad: Mutex<Vec<u8>>,
}

impl GhostRider {
    pub fn new() -> Self {
        Self {
            scratchpad: Mutex::new(vec![0u8; MAX_CN_SCRATCHPAD]),
        }
    }
}

impl Default for GhostRider {
    fn default() -> Self {
        Self::new()
    }
}

impl AlgorithmBackend for GhostRider {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        let mut scratchpad = self
            .scratchpad
            .lock()
            .map_err(|_| Error::Protocol("GhostRider scratchpad lock poisoned".into()))?;
        Ok(ghostrider_hash(data, &mut scratchpad))
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "GhostRider"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self::new()))
    }
}

#[inline]
fn core_hash_512(algo_id: u8, input: &[u8]) -> [u8; 64] {
    let (init, update, close) = CORE_ALGOS[(algo_id as usize) % 15];
    // 8 KiB aligned buffer exceeds the size of every sph_*512_context struct.
    let mut ctx = [0u64; 1024];
    let mut out = [0u8; 64];
    unsafe {
        let ctx_ptr = ctx.as_mut_ptr() as *mut c_void;
        init(ctx_ptr);
        update(ctx_ptr, input.as_ptr(), input.len());
        close(ctx_ptr, out.as_mut_ptr());
    }
    out
}

fn cn_variant_hash(cn_id: u8, input64: &[u8; 64], scratchpad: &mut [u8]) -> [u8; 64] {
    // 6 GhostRider CryptoNight sub-variants:
    // 0: CN_Dark       (512 KiB, 1 << 16 iters)
    // 1: CN_Darklite   (512 KiB, 1 << 15 iters)
    // 2: CN_Fast       (  2 MiB, 1 << 17 iters)
    // 3: CN_Lite       (  1 MiB, 1 << 17 iters)
    // 4: CN_Turtle     (256 KiB, 1 << 15 iters)
    // 5: CN_Turtlelite (256 KiB, 1 << 14 iters)
    let (memory, iterations) = match cn_id % 6 {
        0 => (512 * 1024, 1 << 16),
        1 => (512 * 1024, 1 << 15),
        2 => (2 * 1024 * 1024, 1 << 17),
        3 => (1024 * 1024, 1 << 17),
        4 => (256 * 1024, 1 << 15),
        _ => (256 * 1024, 1 << 14),
    };
    let digest = cryptonight_hash_params(
        input64,
        memory,
        iterations,
        CryptoNightVariant::V7,
        scratchpad,
    );
    let mut out = [0u8; 64];
    out[..32].copy_from_slice(&digest);
    out
}

/// Derive the 15 core algorithm indices and 3 CryptoNight variant indices from
/// `prev_block_hash` (bytes 4..36 of the block header).
fn select_algos(prev_hash: &[u8; 32]) -> ([u8; 15], [u8; 3]) {
    let mut core_order = [0u8; 15];
    for i in 0..15 {
        core_order[i] = i as u8;
    }

    // Fisher-Yates style nibble shuffle over the 15 core algorithms
    for i in (1..15).rev() {
        let byte_idx = (14 - i) / 2;
        let nibble = if (14 - i) % 2 == 0 {
            prev_hash[31 - byte_idx] & 0x0F
        } else {
            (prev_hash[31 - byte_idx] >> 4) & 0x0F
        };
        let j = (nibble as usize) % (i + 1);
        core_order.swap(i, j);
    }

    // Select 3 distinct-or-permuted CryptoNight variants from 0..6
    let mut cn_pool = [0u8, 1, 2, 3, 4, 5];
    for i in (1..6).rev() {
        let byte_idx = 8 + (5 - i) / 2;
        let nibble = if (5 - i) % 2 == 0 {
            prev_hash[31 - byte_idx] & 0x0F
        } else {
            (prev_hash[31 - byte_idx] >> 4) & 0x0F
        };
        let j = (nibble as usize) % (i + 1);
        cn_pool.swap(i, j);
    }

    (core_order, [cn_pool[0], cn_pool[1], cn_pool[2]])
}

fn ghostrider_hash(data: &[u8], scratchpad: &mut [u8]) -> [u8; 32] {
    let mut prev_hash = [0u8; 32];
    if data.len() >= 36 {
        prev_hash.copy_from_slice(&data[4..36]);
    } else if data.len() > 4 {
        let avail = data.len() - 4;
        prev_hash[..avail].copy_from_slice(&data[4..]);
    }

    let (core_order, cn_order) = select_algos(&prev_hash);

    let mut hash = [0u8; 64];
    for group in 0..3 {
        let base = group * 5;
        for offset in 0..5 {
            let algo_id = core_order[base + offset];
            if group == 0 && offset == 0 {
                hash = core_hash_512(algo_id, data);
            } else {
                hash = core_hash_512(algo_id, &hash);
            }
        }
        hash = cn_variant_hash(cn_order[group], &hash, scratchpad);
    }

    let mut out = [0u8; 32];
    out.copy_from_slice(&hash[..32]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghostrider_deterministic_and_fork() {
        let gr = GhostRider::new();
        assert_eq!(gr.name(), "GhostRider");

        let header = [0x33u8; 80];
        let h1 = gr.calculate_hash(&header).unwrap();
        let h2 = gr.calculate_hash(&header).unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);

        let forked = gr.fork().unwrap();
        assert_eq!(forked.name(), "GhostRider");
        assert_eq!(forked.calculate_hash(&header).unwrap(), h1);
    }

    #[test]
    fn ghostrider_nonce_sensitivity() {
        let gr = GhostRider::new();
        let mut h1_in = [0x11u8; 80];
        let mut h2_in = [0x11u8; 80];
        h1_in[76] = 1;
        h2_in[76] = 2;

        let out1 = gr.calculate_hash(&h1_in).unwrap();
        let out2 = gr.calculate_hash(&h2_in).unwrap();
        assert_ne!(out1, out2);
    }
}
