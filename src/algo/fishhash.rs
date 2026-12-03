use std::sync::Mutex;

use crate::error::Error;
use super::AlgorithmBackend;

const FISHHASH_CACHE_WORDS: usize = 4096; // 16 KiB light cache
const FISHHASH_ROUNDS: usize = 32;

/// FishHash proof-of-work backend (IronFish / Karlsen GPU-friendly PoW).
///
/// Uses BLAKE3-based light-DAG mixing with 64-byte state rounds.
pub struct FishHash {
    seed: [u8; 32],
    cache: Mutex<Vec<u64>>,
}

impl FishHash {
    pub fn new() -> Self {
        let seed = [0u8; 32];
        let cache = build_fish_cache(&seed);
        Self {
            seed,
            cache: Mutex::new(cache),
        }
    }
}

impl Default for FishHash {
    fn default() -> Self {
        Self::new()
    }
}

impl AlgorithmBackend for FishHash {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        let cache = self
            .cache
            .lock()
            .map_err(|_| Error::Protocol("FishHash cache lock poisoned".into()))?;
        Ok(fishhash_compute(data, &cache))
    }

    fn update_seed(&mut self, seed_hash: [u8; 32]) -> Result<(), Error> {
        if self.seed != seed_hash {
            self.seed = seed_hash;
            let new_cache = build_fish_cache(&seed_hash);
            let mut guard = self
                .cache
                .lock()
                .map_err(|_| Error::Protocol("FishHash cache lock poisoned".into()))?;
            *guard = new_cache;
        }
        Ok(())
    }

    fn name(&self) -> &'static str {
        "FishHash"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        let cache = self
            .cache
            .lock()
            .map_err(|_| Error::Protocol("FishHash cache lock poisoned".into()))?
            .clone();
        Ok(Box::new(Self {
            seed: self.seed,
            cache: Mutex::new(cache),
        }))
    }
}

fn build_fish_cache(seed: &[u8; 32]) -> Vec<u64> {
    let mut cache = Vec::with_capacity(FISHHASH_CACHE_WORDS);
    let mut hasher = blake3::Hasher::new();
    hasher.update(seed);
    let mut xof = hasher.finalize_xof();
    let mut buf = [0u8; 8];
    for _ in 0..FISHHASH_CACHE_WORDS {
        xof.fill(&mut buf);
        cache.push(u64::from_le_bytes(buf));
    }
    cache
}

fn fishhash_compute(data: &[u8], cache: &[u64]) -> [u8; 32] {
    let mut state = [0u64; 8];
    let mut hasher = blake3::Hasher::new();
    hasher.update(data);
    let mut xof = hasher.finalize_xof();
    let mut init_bytes = [0u8; 64];
    xof.fill(&mut init_bytes);
    for (i, chunk) in init_bytes.chunks_exact(8).enumerate() {
        state[i] = u64::from_le_bytes(chunk.try_into().unwrap());
    }

    let mask = cache.len() - 1;
    for round in 0..FISHHASH_ROUNDS {
        let idx = (state[round & 7] as usize) & mask;
        for i in 0..8 {
            let v = cache[(idx + i) & mask];
            state[i] = state[i].wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(17) ^ v;
        }
    }

    let mut final_in = [0u8; 64];
    for (i, &w) in state.iter().enumerate() {
        final_in[i * 8..(i + 1) * 8].copy_from_slice(&w.to_le_bytes());
    }
    *blake3::hash(&final_in).as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fishhash_deterministic_and_fork() {
        let mut fh = FishHash::new();
        assert_eq!(fh.name(), "FishHash");

        let input = [0x88u8; 80];
        let h1 = fh.calculate_hash(&input).unwrap();
        let h2 = fh.calculate_hash(&input).unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);

        let forked = fh.fork().unwrap();
        assert_eq!(forked.calculate_hash(&input).unwrap(), h1);

        fh.update_seed([0xAAu8; 32]).unwrap();
        assert_ne!(fh.calculate_hash(&input).unwrap(), h1);
    }
}
