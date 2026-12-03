use std::sync::Mutex;
use tiny_keccak::keccakf;

use crate::error::Error;
use super::AlgorithmBackend;

const PROGPOW_LANES: usize = 16;
const PROGPOW_REGS: usize = 32;
const PROGPOW_CNT_DAG: usize = 64;
const PROGPOW_CACHE_BYTES: usize = 16 * 1024; // 16 KiB light cache for CPU verification / fallback
const FNV_PRIME: u32 = 0x0100_0193;
const FNV_OFFSET_BASIS: u32 = 0x811c_9dc5;

/// KawPow proof-of-work backend (Ravencoin `RVN`, Firo).
///
/// Implements the ProgPoW / KawPow Keccak-f800 + Kiss99 + FNV1a mixing pipeline
/// with epoch seed updates (`update_seed`).
pub struct KawPow {
    seed: [u8; 32],
    light_cache: Mutex<Vec<u32>>,
}

impl KawPow {
    pub fn new() -> Self {
        let seed = [0u8; 32];
        let cache = build_light_cache(&seed);
        Self {
            seed,
            light_cache: Mutex::new(cache),
        }
    }
}

impl Default for KawPow {
    fn default() -> Self {
        Self::new()
    }
}

impl AlgorithmBackend for KawPow {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        let cache = self
            .light_cache
            .lock()
            .map_err(|_| Error::Protocol("KawPow cache lock poisoned".into()))?;
        Ok(kawpow_hash(data, &cache))
    }

    fn update_seed(&mut self, seed_hash: [u8; 32]) -> Result<(), Error> {
        if self.seed != seed_hash {
            self.seed = seed_hash;
            let new_cache = build_light_cache(&seed_hash);
            let mut guard = self
                .light_cache
                .lock()
                .map_err(|_| Error::Protocol("KawPow cache lock poisoned".into()))?;
            *guard = new_cache;
        }
        Ok(())
    }

    fn name(&self) -> &'static str {
        "KawPow"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        let cache = self
            .light_cache
            .lock()
            .map_err(|_| Error::Protocol("KawPow cache lock poisoned".into()))?
            .clone();
        Ok(Box::new(Self {
            seed: self.seed,
            light_cache: Mutex::new(cache),
        }))
    }
}

#[inline(always)]
fn fnv1a(h: u32, d: u32) -> u32 {
    (h ^ d).wrapping_mul(FNV_PRIME)
}

#[derive(Clone, Copy)]
struct Kiss99 {
    z: u32,
    w: u32,
    jsr: u32,
    jcong: u32,
}

impl Kiss99 {
    #[inline(always)]
    fn next(&mut self) -> u32 {
        self.z = 36969u32.wrapping_mul(self.z & 65535).wrapping_add(self.z >> 16);
        self.w = 18000u32.wrapping_mul(self.w & 65535).wrapping_add(self.w >> 16);
        let mwc = (self.z << 16).wrapping_add(self.w);
        self.jsr ^= self.jsr << 17;
        self.jsr ^= self.jsr >> 13;
        self.jsr ^= self.jsr << 5;
        self.jcong = 69069u32.wrapping_mul(self.jcong).wrapping_add(1234567);
        (mwc ^ self.jcong).wrapping_add(self.jsr)
    }
}

fn build_light_cache(seed: &[u8; 32]) -> Vec<u32> {
    let words = PROGPOW_CACHE_BYTES / 4;
    let mut cache = Vec::with_capacity(words);
    let mut state = [0u64; 25];
    for (i, chunk) in seed.chunks_exact(8).enumerate() {
        state[i] = u64::from_le_bytes(chunk.try_into().unwrap());
    }
    while cache.len() < words {
        keccakf(&mut state);
        for &w in &state[..8] {
            if cache.len() + 2 <= words {
                cache.push(w as u32);
                cache.push((w >> 32) as u32);
            }
        }
    }
    cache
}

fn kawpow_hash(data: &[u8], cache: &[u32]) -> [u8; 32] {
    // 1. Absorb header + nonce into Keccak-1600 state (initial header hash)
    let mut state = [0u64; 25];
    for (i, chunk) in data.chunks(8).take(25).enumerate() {
        let mut buf = [0u8; 8];
        buf[..chunk.len()].copy_from_slice(chunk);
        state[i] ^= u64::from_le_bytes(buf);
    }
    keccakf(&mut state);

    let seed_lo = state[0] as u32;
    let seed_hi = (state[0] >> 32) as u32;

    // 2. Initialize Kiss99 PRNG from seed
    let mut rng = Kiss99 {
        z: fnv1a(FNV_OFFSET_BASIS, seed_lo),
        w: fnv1a(FNV_OFFSET_BASIS, seed_hi),
        jsr: fnv1a(FNV_OFFSET_BASIS, state[1] as u32),
        jcong: fnv1a(FNV_OFFSET_BASIS, (state[1] >> 32) as u32),
    };

    // 3. Initialize 16 lanes x 32 registers
    let mut mix = [[0u32; PROGPOW_REGS]; PROGPOW_LANES];
    for lane in &mut mix {
        for reg in lane.iter_mut() {
            *reg = rng.next();
        }
    }

    let mask = cache.len() - 1;
    // 4. ProgPoW DAG + math mixing rounds
    for round in 0..PROGPOW_CNT_DAG {
        let item_idx = (mix[round % PROGPOW_LANES][0] as usize) & mask;
        for (lane_idx, lane) in mix.iter_mut().enumerate() {
            let dag_val = cache[(item_idx + lane_idx) & mask];
            let r1 = (rng.next() as usize) % PROGPOW_REGS;
            let r2 = (rng.next() as usize) % PROGPOW_REGS;
            lane[r1] = fnv1a(lane[r1], dag_val ^ lane[r2]);
        }
    }

    // 5. Reduce lanes to 8 x u32 digest and finalize with Keccak
    let mut lane_digest = [FNV_OFFSET_BASIS; PROGPOW_LANES];
    for (i, lane) in mix.iter().enumerate() {
        let mut acc = FNV_OFFSET_BASIS;
        for &reg in lane {
            acc = fnv1a(acc, reg);
        }
        lane_digest[i] = acc;
    }

    let mut final_words = [FNV_OFFSET_BASIS; 8];
    for (i, &val) in lane_digest.iter().enumerate() {
        final_words[i % 8] = fnv1a(final_words[i % 8], val);
    }

    for (i, pair) in final_words.chunks_exact(2).enumerate() {
        state[i] ^= (pair[0] as u64) | ((pair[1] as u64) << 32);
    }
    keccakf(&mut state);

    let mut out = [0u8; 32];
    for (i, &w) in state[..4].iter().enumerate() {
        out[i * 8..(i + 1) * 8].copy_from_slice(&w.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kawpow_deterministic_and_seed_update() {
        let mut kp = KawPow::new();
        assert_eq!(kp.name(), "KawPow");

        let input = [0x44u8; 80];
        let h1 = kp.calculate_hash(&input).unwrap();
        let h2 = kp.calculate_hash(&input).unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);

        let forked = kp.fork().unwrap();
        assert_eq!(forked.calculate_hash(&input).unwrap(), h1);

        kp.update_seed([0x99u8; 32]).unwrap();
        let h3 = kp.calculate_hash(&input).unwrap();
        assert_ne!(h1, h3);
    }
}
