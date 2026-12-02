use crate::error::Error;
use super::AlgorithmBackend;

/// CryptoNight proof-of-work backend.
///
/// Supports CryptoNight v0, v1 (V7), v2 (V8), r (RTO), and heavy variants.
/// Full implementation requires a crypto library (C/C++ FFI or pure Rust).
#[derive(Clone, Copy)]
pub enum CryptoNightVariant {
    V0,
    V7,
    V8,
    RTO,
    Heavy,
}

pub struct CryptoNight {
    variant: CryptoNightVariant,
}

impl CryptoNight {
    pub fn new(variant: CryptoNightVariant) -> Self {
        Self { variant }
    }
}

impl AlgorithmBackend for CryptoNight {
    fn calculate_hash(&self, _data: &[u8]) -> Result<[u8; 32], Error> {
        Err(Error::Protocol("CryptoNight not yet implemented — compile with --features cryptonight".into()))
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        match self.variant {
            CryptoNightVariant::V0 => "CryptoNightV0",
            CryptoNightVariant::V7 => "CryptoNightV7",
            CryptoNightVariant::V8 => "CryptoNightV8",
            CryptoNightVariant::RTO => "CryptoNightRTO",
            CryptoNightVariant::Heavy => "CryptoNightHeavy",
        }
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self { variant: self.variant }))
    }
}
