use std::sync::Mutex;
use rust_yespower::{RustHasher, TIDECOIN_HEADER_LEN};
use yescrypt::Params as YescryptParams;

use crate::error::Error;
use super::AlgorithmBackend;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YespowerVariant {
    Yespower1_0,
    Yescrypt,
}

/// Yespower / Yescrypt CPU-friendly proof-of-work backend (Yenten, Sugarchain, Tidecoin).
pub struct Yespower {
    variant: YespowerVariant,
    hasher: Mutex<RustHasher<1>>,
}

impl Yespower {
    pub fn new(variant: YespowerVariant) -> Self {
        Self {
            variant,
            hasher: Mutex::new(RustHasher::<1>::new().expect("Failed to initialize Yespower RustHasher")),
        }
    }
}

impl Default for Yespower {
    fn default() -> Self {
        Self::new(YespowerVariant::Yespower1_0)
    }
}

impl AlgorithmBackend for Yespower {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        match self.variant {
            YespowerVariant::Yespower1_0 => {
                let mut header = [0u8; TIDECOIN_HEADER_LEN];
                let copy_len = data.len().min(TIDECOIN_HEADER_LEN);
                header[..copy_len].copy_from_slice(&data[..copy_len]);
                let mut hasher = self
                    .hasher
                    .lock()
                    .map_err(|_| Error::Protocol("Yespower hasher lock poisoned".into()))?;
                Ok(hasher.hash(&[header])[0])
            }
            YespowerVariant::Yescrypt => {
                let mut out = [0u8; 32];
                yescrypt::yescrypt(data, data, &YescryptParams::default(), &mut out)
                    .map_err(|e| Error::Protocol(format!("Yescrypt hash error: {e}")))?;
                Ok(out)
            }
        }
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        match self.variant {
            YespowerVariant::Yespower1_0 => "Yespower",
            YespowerVariant::Yescrypt => "Yescrypt",
        }
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self::new(self.variant)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yespower_deterministic_and_fork() {
        let yp = Yespower::default();
        assert_eq!(yp.name(), "Yespower");

        let input = [0x22u8; 80];
        let h1 = yp.calculate_hash(&input).unwrap();
        let h2 = yp.calculate_hash(&input).unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);

        let forked = yp.fork().unwrap();
        assert_eq!(forked.name(), "Yespower");
        assert_eq!(forked.calculate_hash(&input).unwrap(), h1);
    }

    #[test]
    fn yescrypt_deterministic() {
        let yc = Yespower::new(YespowerVariant::Yescrypt);
        assert_eq!(yc.name(), "Yescrypt");
        let h1 = yc.calculate_hash(b"DodaRig Yescrypt").unwrap();
        let h2 = yc.calculate_hash(b"DodaRig Yescrypt").unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);
    }
}
