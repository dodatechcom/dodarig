use crate::error::Error;
use super::AlgorithmBackend;

unsafe extern "C" {
    fn verus_v1_hash(result: *mut u8, data: *const u8, len: usize);
    fn verus_v2_hash(result: *mut u8, data: *const u8, len: usize);
    fn verus_v2_1_hash(result: *mut u8, data: *const u8, len: usize);
    fn verus_v2_2_hash(result: *mut u8, data: *const u8, len: usize);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerusHashVersion {
    V1,
    V2,
    V2_1,
    V2_2,
}

/// VerusHash proof-of-work backend (VerusCoin `VRSC`, default v2.2).
pub struct VerusHash {
    version: VerusHashVersion,
}

impl VerusHash {
    pub fn new(version: VerusHashVersion) -> Self {
        Self { version }
    }
}

impl Default for VerusHash {
    fn default() -> Self {
        Self::new(VerusHashVersion::V2_2)
    }
}

impl AlgorithmBackend for VerusHash {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        let mut hash = [0u8; 32];
        unsafe {
            match self.version {
                VerusHashVersion::V1 => verus_v1_hash(hash.as_mut_ptr(), data.as_ptr(), data.len()),
                VerusHashVersion::V2 => verus_v2_hash(hash.as_mut_ptr(), data.as_ptr(), data.len()),
                VerusHashVersion::V2_1 => verus_v2_1_hash(hash.as_mut_ptr(), data.as_ptr(), data.len()),
                VerusHashVersion::V2_2 => verus_v2_2_hash(hash.as_mut_ptr(), data.as_ptr(), data.len()),
            }
        }
        Ok(hash)
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        match self.version {
            VerusHashVersion::V1 => "VerusHash1",
            VerusHashVersion::V2 => "VerusHash2",
            VerusHashVersion::V2_1 => "VerusHash2.1",
            VerusHashVersion::V2_2 => "VerusHash2.2",
        }
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(Self { version: self.version }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verushash_v2_2_deterministic_and_fork() {
        let vh = VerusHash::default();
        assert_eq!(vh.name(), "VerusHash2.2");

        let input = [0x55u8; 140];
        let h1 = vh.calculate_hash(&input).unwrap();
        let h2 = vh.calculate_hash(&input).unwrap();
        assert_eq!(h1, h2);
        assert_ne!(h1, [0u8; 32]);

        let forked = vh.fork().unwrap();
        assert_eq!(forked.name(), "VerusHash2.2");
        assert_eq!(forked.calculate_hash(&input).unwrap(), h1);
    }

    #[test]
    fn verushash_versions_differ() {
        let input = b"DodaRig VerusHash 2.2 test vector";
        let h1 = VerusHash::new(VerusHashVersion::V1).calculate_hash(input).unwrap();
        let h2 = VerusHash::new(VerusHashVersion::V2).calculate_hash(input).unwrap();
        let h2_1 = VerusHash::new(VerusHashVersion::V2_1).calculate_hash(input).unwrap();
        let h2_2 = VerusHash::new(VerusHashVersion::V2_2).calculate_hash(input).unwrap();

        assert_ne!(h1, h2);
        assert_ne!(h2, h2_1);
        assert_ne!(h2_1, h2_2);
    }
}
