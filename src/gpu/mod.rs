pub mod cuda;
pub mod opencl;

use std::sync::Arc;
use std::sync::Mutex;

use crate::error::Error;

/// Health/status reading for a single GPU device.
#[derive(Debug, Clone, Default)]
pub struct GpuHealthStats {
    pub temperature: f32,
    pub power: f32,
    pub fan_speed: f32,
    pub core_clock: u32,
    pub memory_clock: u32,
}

/// Minimal GPU info for identification.
#[derive(Debug, Clone)]
pub struct GpuDevice {
    pub id: usize,
    pub backend: &'static str,
    pub name: String,
    pub memory: u64,
}

/// Backend trait that a GPU implementation (CUDA, OpenCL, etc.) must satisfy.
pub trait GpuBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn devices(&self) -> Vec<GpuDevice>;
    fn calculate_hash(&self, device_id: usize, data: &[u8]) -> Result<[u8; 32], Error>;
    fn health_stats(&self, device_id: usize) -> Result<GpuHealthStats, Error>;
}

/// Manages all GPU backends and provides a unified interface.
pub struct GpuManager {
    backends: Vec<Box<dyn GpuBackend>>,
    devices: Vec<GpuDevice>,
}

impl GpuManager {
    pub fn new(enabled: bool) -> Arc<Mutex<Self>> {
        let mut mgr = Self { backends: Vec::new(), devices: Vec::new() };
        if enabled {
            // Try to load available backends
            if let Some(cuda) = cuda::CudaBackend::try_create() {
                mgr.register(cuda);
            }
            if let Some(opencl) = opencl::OpenclBackend::try_create() {
                mgr.register(opencl);
            }
        }
        Arc::new(Mutex::new(mgr))
    }

    pub fn register(&mut self, backend: impl GpuBackend + 'static) {
        let devices = backend.devices();
        for d in &devices {
            tracing::info!("GPU detected: [{}] {} ({} MB)", d.backend, d.name, d.memory / 1024 / 1024);
        }
        self.devices.extend(devices);
        self.backends.push(Box::new(backend));
    }

    pub fn devices(&self) -> &[GpuDevice] {
        &self.devices
    }

    pub fn device_count(&self) -> usize {
        self.devices.len()
    }

    /// Hash a blob on a specific GPU device.
    pub fn calculate_hash(&self, device_id: usize, data: &[u8]) -> Result<[u8; 32], Error> {
        let device = self.devices.get(device_id)
            .ok_or_else(|| Error::Protocol(format!("GPU device {device_id} not found")))?;
        for backend in &self.backends {
            if backend.name() == device.backend {
                return backend.calculate_hash(device.id, data);
            }
        }
        Err(Error::Protocol(format!("no backend for device {device_id}")))
    }

    /// Health stats for a specific device.
    pub fn health_stats(&self, device_id: usize) -> Result<GpuHealthStats, Error> {
        let device = self.devices.get(device_id)
            .ok_or_else(|| Error::Protocol(format!("GPU device {device_id} not found")))?;
        for backend in &self.backends {
            if backend.name() == device.backend {
                return backend.health_stats(device.id);
            }
        }
        Err(Error::Protocol(format!("no backend for device {device_id}")))
    }

    pub fn has_gpus(&self) -> bool {
        !self.devices.is_empty()
    }
}
