pub mod autolykos2;
pub mod blake3;
pub mod cryptonight;
pub mod fishhash;
pub mod ghostrider;
pub mod kawpow;
pub mod randomx;
pub mod verushash;
pub mod yespower;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::sync::Arc;
use std::sync::OnceLock;

use crate::error::Error;

/// Identifies a mining algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlgorithmKind {
    RandomX,
    RandomWOW,
    RandomARQ,
    RandomSFX,
    Blake3,
    KawPow,
    Autolykos2,
    FishHash,
    CryptoNight,
    GhostRider,
    VerusHash,
    Yespower,
    Yescrypt,
}

impl AlgorithmKind {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "randomx" | "rx" | "rx/0" => Some(Self::RandomX),
            "randomwow" | "rx/wow" | "wow" => Some(Self::RandomWOW),
            "randomarq" | "rx/arq" | "arq" => Some(Self::RandomARQ),
            "randomsfx" | "rx/sfx" | "sfx" => Some(Self::RandomSFX),
            "blake3" | "b3" => Some(Self::Blake3),
            "kawpow" | "kp" => Some(Self::KawPow),
            "autolykos2" | "autolykos" | "ergo" | "erg" => Some(Self::Autolykos2),
            "fishhash" | "fh" | "ironfish" | "karlsen" => Some(Self::FishHash),
            "cryptonight" | "cn" => Some(Self::CryptoNight),
            "ghostrider" | "gr" => Some(Self::GhostRider),
            "verushash" | "verus" | "vrsc" | "vh" => Some(Self::VerusHash),
            "yespower" | "yp" => Some(Self::Yespower),
            "yescrypt" | "yc" => Some(Self::Yescrypt),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RandomX => "RandomX",
            Self::RandomWOW => "RandomWOW",
            Self::RandomARQ => "RandomARQ",
            Self::RandomSFX => "RandomSFX",
            Self::Blake3 => "Blake3",
            Self::KawPow => "KawPow",
            Self::Autolykos2 => "Autolykos2",
            Self::FishHash => "FishHash",
            Self::CryptoNight => "CryptoNight",
            Self::GhostRider => "GhostRider",
            Self::VerusHash => "VerusHash",
            Self::Yespower => "Yespower",
            Self::Yescrypt => "Yescrypt",
        }
    }
}

/// The core hashing interface every algorithm backend must implement.
pub trait AlgorithmBackend: Send + Sync {
    fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error>;
    fn update_seed(&mut self, seed_hash: [u8; 32]) -> Result<(), Error>;
    fn name(&self) -> &'static str;
    /// Create an independent per-thread backend instance sharing read-only state (e.g. RandomX dataset).
    fn fork(&self) -> Result<Box<dyn AlgorithmBackend>, Error>;
}

/// Thread-safe wrapper around a boxed algorithm backend.
pub struct AlgoRuntime {
    inner: Mutex<Box<dyn AlgorithmBackend>>,
    kind: Mutex<AlgorithmKind>,
    generation: AtomicU64,
}

impl AlgoRuntime {
    pub fn new(kind: AlgorithmKind, backend: Box<dyn AlgorithmBackend>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(backend),
            kind: Mutex::new(kind),
            generation: AtomicU64::new(0),
        })
    }

    pub fn calculate_hash(&self, data: &[u8]) -> Result<[u8; 32], Error> {
        self.inner.lock().unwrap().calculate_hash(data)
    }

    pub fn update_seed(&self, seed_hash: [u8; 32]) -> Result<(), Error> {
        self.inner.lock().unwrap().update_seed(seed_hash)?;
        self.generation.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub fn name(&self) -> &'static str {
        self.inner.lock().unwrap().name()
    }

    pub fn kind(&self) -> AlgorithmKind {
        *self.kind.lock().unwrap()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Fork an independent per-thread backend along with its generation counter.
    pub fn fork(&self) -> Result<(u64, Box<dyn AlgorithmBackend>), Error> {
        let guard = self.inner.lock().unwrap();
        let generation = self.generation.load(Ordering::Acquire);
        let backend = guard.fork()?;
        Ok((generation, backend))
    }

    /// Hot-swap the algorithm backend at runtime.
    pub fn swap(&self, kind: AlgorithmKind, backend: Box<dyn AlgorithmBackend>) {
        *self.inner.lock().unwrap() = backend;
        *self.kind.lock().unwrap() = kind;
        self.generation.fetch_add(1, Ordering::Release);
    }
}

/// Global registry mapping algorithm names to their factory functions.
pub struct AlgoRegistry {
    factories: Mutex<HashMap<AlgorithmKind, Box<dyn Fn() -> Box<dyn AlgorithmBackend> + Send>>>,
}

impl AlgoRegistry {
    pub fn global() -> &'static AlgoRegistry {
        static REGISTRY: OnceLock<AlgoRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            let reg = AlgoRegistry { factories: Mutex::new(HashMap::new()) };
            reg.register(AlgorithmKind::RandomX, || {
                Box::new(randomx::RandomX::new(&[0u8; 32], false)
                    .unwrap_or_else(|_| randomx::RandomX::new_light(&[0u8; 32]).unwrap()))
            });
            reg.register(AlgorithmKind::RandomWOW, || {
                Box::new(
                    randomx::RandomX::new_with_variant(&[0u8; 32], false, randomx::RandomXVariant::Wow)
                        .unwrap_or_else(|_| {
                            randomx::RandomX::new_light_with_variant(&[0u8; 32], randomx::RandomXVariant::Wow).unwrap()
                        }),
                )
            });
            reg.register(AlgorithmKind::RandomARQ, || {
                Box::new(
                    randomx::RandomX::new_with_variant(&[0u8; 32], false, randomx::RandomXVariant::Arq)
                        .unwrap_or_else(|_| {
                            randomx::RandomX::new_light_with_variant(&[0u8; 32], randomx::RandomXVariant::Arq).unwrap()
                        }),
                )
            });
            reg.register(AlgorithmKind::RandomSFX, || {
                Box::new(
                    randomx::RandomX::new_with_variant(&[0u8; 32], false, randomx::RandomXVariant::Sfx)
                        .unwrap_or_else(|_| {
                            randomx::RandomX::new_light_with_variant(&[0u8; 32], randomx::RandomXVariant::Sfx).unwrap()
                        }),
                )
            });
            reg.register(AlgorithmKind::Blake3, || Box::new(blake3::Blake3Backend::new()));
            reg.register(AlgorithmKind::KawPow, || Box::new(kawpow::KawPow::new()));
            reg.register(AlgorithmKind::Autolykos2, || Box::new(autolykos2::Autolykos2::default()));
            reg.register(AlgorithmKind::FishHash, || Box::new(fishhash::FishHash::new()));
            reg.register(AlgorithmKind::CryptoNight, || {
                Box::new(cryptonight::CryptoNight::new(cryptonight::CryptoNightVariant::V8))
            });
            reg.register(AlgorithmKind::GhostRider, || Box::new(ghostrider::GhostRider::new()));
            reg.register(AlgorithmKind::VerusHash, || Box::new(verushash::VerusHash::default()));
            reg.register(AlgorithmKind::Yespower, || Box::new(yespower::Yespower::default()));
            reg.register(AlgorithmKind::Yescrypt, || {
                Box::new(yespower::Yespower::new(yespower::YespowerVariant::Yescrypt))
            });
            reg
        })
    }

    pub fn register(&self, kind: AlgorithmKind, factory: impl Fn() -> Box<dyn AlgorithmBackend> + Send + 'static) {
        self.factories.lock().unwrap().insert(kind, Box::new(factory));
    }

    pub fn create(&self, kind: AlgorithmKind) -> Option<Box<dyn AlgorithmBackend>> {
        self.factories.lock().unwrap().get(&kind).map(|f| f())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_algorithm_kind_from_str() {
        assert_eq!(AlgorithmKind::from_str("randomx"), Some(AlgorithmKind::RandomX));
        assert_eq!(AlgorithmKind::from_str("rx"), Some(AlgorithmKind::RandomX));
        assert_eq!(AlgorithmKind::from_str("kawpow"), Some(AlgorithmKind::KawPow));
        assert_eq!(AlgorithmKind::from_str("cryptonight"), Some(AlgorithmKind::CryptoNight));
        assert_eq!(AlgorithmKind::from_str("ghostrider"), Some(AlgorithmKind::GhostRider));
        assert_eq!(AlgorithmKind::from_str("unknown"), None);
    }

    #[test]
    fn test_algorithm_kind_as_str() {
        assert_eq!(AlgorithmKind::RandomX.as_str(), "RandomX");
        assert_eq!(AlgorithmKind::KawPow.as_str(), "KawPow");
        assert_eq!(AlgorithmKind::CryptoNight.as_str(), "CryptoNight");
        assert_eq!(AlgorithmKind::GhostRider.as_str(), "GhostRider");
    }

    #[test]
    fn test_algorithm_registry_create() {
        let reg = AlgoRegistry::global();
        // RandomX creation is slow, test Blake3 and stubs instead
        let b3 = reg.create(AlgorithmKind::Blake3).unwrap();
        assert_eq!(b3.name(), "Blake3");
        let h = b3.calculate_hash(b"dodarig").unwrap();
        assert_ne!(h, [0u8; 32]);

        let kp = reg.create(AlgorithmKind::KawPow);
        assert!(kp.is_some());
        assert_eq!(kp.unwrap().name(), "KawPow");

        let cn = reg.create(AlgorithmKind::CryptoNight);
        assert!(cn.is_some());
        assert_eq!(cn.unwrap().name(), "CryptoNightV8");
    }

    #[test]
    fn test_algo_runtime_swap() {
        let runtime = AlgoRuntime::new(
            AlgorithmKind::RandomX,
            Box::new(crate::algo::randomx::StubRandomX),
        );
        assert_eq!(runtime.name(), "StubRandomX");
        assert_eq!(runtime.kind(), AlgorithmKind::RandomX);

        runtime.swap(
            AlgorithmKind::KawPow,
            Box::new(crate::algo::kawpow::KawPow::new()),
        );
        assert_eq!(runtime.name(), "KawPow");
        assert_eq!(runtime.kind(), AlgorithmKind::KawPow);
    }
}
