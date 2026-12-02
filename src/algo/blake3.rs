use crate::error::Error;
use super::AlgorithmBackend;

/// BLAKE3 proof-of-work backend (Alephium / Blake3 PoW).
pub struct Blake3Backend;

impl Blake3Backend {
    pub fn new() -> Self {
        Self
    }
}

impl AlgorithmBackend for Blake3Backend {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        let hash = blake3::hash(data);
        Ok(*hash.as_bytes())
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "Blake3"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self))
    }
}
