use crate::error::Error;
use super::AlgorithmBackend;

/// GhostRider proof-of-work backend (Raptoreum / multiple algorithms).
///
/// GhostRider uses a randomized sequence of up to 10 different algorithms
/// (including sha256d, groestl, blake2b, etc.) selected by block hash.
/// Full implementation requires a library for each sub-algorithm.
pub struct GhostRider;

impl GhostRider {
    pub fn new() -> Self {
        Self
    }
}

impl AlgorithmBackend for GhostRider {
    fn calculate_hash(&self, _data: &[u8]) -> Result<[u8; 32], Error> {
        Err(Error::Protocol("GhostRider not yet implemented — compile with --features ghostrider".into()))
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "GhostRider"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self))
    }
}
