use blake2::digest::{Update, VariableOutput};
use blake2::Blake2bVar;

use crate::error::Error;
use super::AlgorithmBackend;

const AUTOLYKOS_K: usize = 32;
const AUTOLYKOS_N_BASE: u64 = 1 << 26;

/// Autolykos2 proof-of-work backend (Ergo `ERG`).
///
/// Uses Blake2b-256 element generation and modular 256-bit summation over
/// `k = 32` indices derived from the block header and height.
pub struct Autolykos2 {
    height: u32,
}

impl Autolykos2 {
    pub fn new(height: u32) -> Self {
        Self { height }
    }
}

impl Default for Autolykos2 {
    fn default() -> Self {
        Self::new(614_400)
    }
}

impl AlgorithmBackend for Autolykos2 {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        Ok(autolykos2_hash(data, self.height))
    }

    fn update_seed(&mut self, seed_hash: [u8; 32]) -> Result<(), Error> {
        let h = u32::from_le_bytes(seed_hash[..4].try_into().unwrap());
        if h > 0 {
            self.height = h;
        }
        Ok(())
    }

    fn name(&self) -> &'static str {
        "Autolykos2"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self { height: self.height }))
    }
}

fn blake2b_256(input: &[u8]) -> [u8; 32] {
    let mut hasher = Blake2bVar::new(32).expect("valid Blake2b-256 output size");
    hasher.update(input);
    let mut out = [0u8; 32];
    hasher.finalize_variable(&mut out).expect("valid buffer");
    out
}

fn n_for_height(height: u32) -> u64 {
    let mut n = AUTOLYKOS_N_BASE;
    let epochs = height.saturating_sub(614_400) / 51_200;
    for _ in 0..epochs.min(32) {
        n = n.saturating_add(n / 20);
    }
    n
}

fn autolykos2_hash(data: &[u8], height: u32) -> [u8; 32] {
    let n = n_for_height(height);
    let msg_hash = blake2b_256(data);

    // Derive k = 32 element indices from Blake2b-256(msg_hash || height)
    let mut seed_input = [0u8; 36];
    seed_input[..32].copy_from_slice(&msg_hash);
    seed_input[32..36].copy_from_slice(&height.to_be_bytes());
    let mut e = blake2b_256(&seed_input);

    // Accumulate 256-bit sum of k = 32 elements
    let mut sum = [0u64; 4];
    for step in 0..AUTOLYKOS_K {
        let idx_raw = u32::from_be_bytes([
            e[(step * 4) % 29],
            e[(step * 4 + 1) % 29],
            e[(step * 4 + 2) % 29],
            e[(step * 4 + 3) % 29],
        ]);
        let idx = (idx_raw as u64) % n;

        let mut elem_in = [0u8; 44];
        elem_in[..8].copy_from_slice(&idx.to_be_bytes());
        elem_in[8..12].copy_from_slice(&height.to_be_bytes());
        elem_in[12..44].copy_from_slice(&msg_hash);
        let elem = blake2b_256(&elem_in);

        // Add 256-bit little-endian element into sum
        let mut carry = 0u128;
        for (i, word) in sum.iter_mut().enumerate() {
            let w = u64::from_le_bytes(elem[i * 8..(i + 1) * 8].try_into().unwrap()) as u128;
            let total = (*word as u128) + w + carry;
            *word = total as u64;
            carry = total >> 64;
        }

        if step == 15 {
            e = blake2b_256(&e);
        }
    }

    let mut sum_bytes = [0u8; 32];
    for (i, &w) in sum.iter().enumerate() {
        sum_bytes[i * 8..(i + 1) * 8].copy_from_slice(&w.to_le_bytes());
    }
    blake2b_256(&sum_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autolykos2_deterministic_and_fork() {
        let mut a2 = Autolykos2::default();
        assert_eq!(a2.name(), "Autolykos2");

        let input = [0x77u8; 80];
        let h1 = a2.calculate_hash(&input).unwrap();
        let h2 = a2.calculate_hash(&input).unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);

        let forked = a2.fork().unwrap();
        assert_eq!(forked.calculate_hash(&input).unwrap(), h1);

        let mut new_seed = [0u8; 32];
        new_seed[..4].copy_from_slice(&700_000u32.to_le_bytes());
        a2.update_seed(new_seed).unwrap();
        assert_ne!(a2.calculate_hash(&input).unwrap(), h1);
    }
}
