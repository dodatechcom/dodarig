use randomx_rs::{RandomXCache, RandomXDataset, RandomXFlag, RandomXVM};

use crate::error::Error;
use super::AlgorithmBackend;

pub struct RandomX {
    cache: Option<RandomXCache>,
    dataset: Option<RandomXDataset>,
    vm: RandomXVM,
    flags: RandomXFlag,
}

unsafe impl Send for RandomX {}
unsafe impl Sync for RandomX {}

impl RandomX {
    pub fn new(seed_hash: &[u8; 32], huge_pages: bool) -> Result<Self, Error> {
        let mut flags = RandomXFlag::get_recommended_flags() | RandomXFlag::FLAG_FULL_MEM;

        if huge_pages {
            flags |= RandomXFlag::FLAG_LARGE_PAGES;
        }

        let cache = match RandomXCache::new(flags, seed_hash) {
            Ok(c) => c,
            Err(e) if huge_pages => {
                tracing::warn!("Failed to allocate huge pages for RandomX cache ({e}), falling back to standard pages");
                flags &= !RandomXFlag::FLAG_LARGE_PAGES;
                RandomXCache::new(flags, seed_hash).map_err(Error::RandomX)?
            }
            Err(e) => return Err(Error::RandomX(e)),
        };

        let dataset = match RandomXDataset::new(flags, cache, 0) {
            Ok(d) => d,
            Err(e) if flags.contains(RandomXFlag::FLAG_LARGE_PAGES) => {
                tracing::warn!("Failed to allocate huge pages for RandomX dataset ({e}), falling back to standard pages");
                flags &= !RandomXFlag::FLAG_LARGE_PAGES;
                let cache = RandomXCache::new(flags, seed_hash).map_err(Error::RandomX)?;
                RandomXDataset::new(flags, cache, 0).map_err(Error::RandomX)?
            }
            Err(e) => return Err(Error::RandomX(e)),
        };

        let vm = RandomXVM::new(flags, None, Some(dataset.clone()))
            .map_err(Error::RandomX)?;

        Ok(Self { cache: None, dataset: Some(dataset), vm, flags })
    }

    pub fn new_light(seed_hash: &[u8; 32]) -> Result<Self, Error> {
        let flags = RandomXFlag::get_recommended_flags();

        let cache = RandomXCache::new(flags, seed_hash)
            .map_err(Error::RandomX)?;
        let vm = RandomXVM::new(flags, Some(cache.clone()), None)
            .map_err(Error::RandomX)?;

        Ok(Self { cache: Some(cache), dataset: None, vm, flags })
    }
}

impl AlgorithmBackend for RandomX {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        let hash = self.vm
            .calculate_hash(data)
            .map_err(Error::RandomX)?;
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&hash);
        Ok(arr)
    }

    fn update_seed(&mut self, seed_hash: [u8; 32]) -> Result<(), Error> {
        if self.flags.contains(RandomXFlag::FLAG_FULL_MEM) {
            let huge_pages = self.flags.contains(RandomXFlag::FLAG_LARGE_PAGES);
            *self = Self::new(&seed_hash, huge_pages)?;
        } else {
            *self = Self::new_light(&seed_hash)?;
        }
        Ok(())
    }

    fn name(&self) -> &'static str {
        "RandomX"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        let vm = RandomXVM::new(self.flags, self.cache.clone(), self.dataset.clone())
            .map_err(Error::RandomX)?;
        Ok(Box::new(Self {
            cache: self.cache.clone(),
            dataset: self.dataset.clone(),
            vm,
            flags: self.flags,
        }))
    }
}

/// Stub backend used in unit tests (avoids heavy RandomX dataset init).
pub struct StubRandomX;

impl AlgorithmBackend for StubRandomX {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        use sha2::Digest;
        let hash = sha2::Sha256::digest(data);
        let mut out = [0u8; 32];
        out.copy_from_slice(&hash);
        Ok(out)
    }

    fn update_seed(&mut self, _seed_hash: [u8; 32]) -> Result<(), Error> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "StubRandomX"
    }

    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error> {
        Ok(Box::new(StubRandomX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stub_calculate_hash() {
        let stub = StubRandomX;
        let hash = stub.calculate_hash(b"hello").unwrap();
        assert_eq!(hash.len(), 32);
        // SHA-256 of "hello" is known
        assert_ne!(hash, [0u8; 32]);
    }

    #[test]
    fn test_stub_update_seed() {
        let mut stub = StubRandomX;
        assert!(stub.update_seed([0u8; 32]).is_ok());
    }
}
