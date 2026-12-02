use crate::error::Error;
use super::AlgorithmBackend;

/// KawPow proof-of-work backend (Ravencoin / Firo).
///
/// KawPow is an Ethash-derived algorithm with epoch-based DAG.
/// Full implementation requires an ethash/kawpow library (C/C++ FFI or Rust port).
pub struct KawPow;

impl KawPow {
    pub fn new() -> Self {
        Self
    }
}

impl AlgorithmBackend for KawPow {
    fn calculate_hash(&self, _data: &[u8]) -> Result<[u8; 32], Error> {
        Err(Error::Protocol("KawPow not yet implemented — compile with --features kawpow".into()))
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "KawPow"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self))
    }
}
