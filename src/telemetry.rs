use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug)]
pub struct Stats {
    pub hashes_computed: AtomicU64,
    pub shares_accepted: AtomicU64,
    pub shares_rejected: AtomicU64,
    pub shares_devfee: AtomicU64,
    pub paused: AtomicBool,
    pub active_threads: AtomicUsize,
    pub start_time: Instant,
    pub last_hash_count: AtomicU64,
    pub last_sample_time: parking_lot::Mutex<Instant>,
    pub thread_hashes: Vec<AtomicU64>,
}

impl Stats {
    pub fn new(thread_count: usize) -> Arc<Self> {
        let mut thread_hashes = Vec::with_capacity(thread_count);
        for _ in 0..thread_count {
            thread_hashes.push(AtomicU64::new(0));
        }
        Arc::new(Self {
            hashes_computed: AtomicU64::new(0),
            shares_accepted: AtomicU64::new(0),
            shares_rejected: AtomicU64::new(0),
            shares_devfee: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            active_threads: AtomicUsize::new(thread_count),
            start_time: Instant::now(),
            last_hash_count: AtomicU64::new(0),
            last_sample_time: parking_lot::Mutex::new(Instant::now()),
            thread_hashes,
        })
    }

    pub fn thread_hashrate(&self, id: usize) -> f64 {
        let elapsed = self.start_time.elapsed().as_secs_f64();
        if elapsed > 0.0 && id < self.thread_hashes.len() {
            self.thread_hashes[id].load(Ordering::Relaxed) as f64 / elapsed
        } else {
            0.0
        }
    }

    pub fn thread_count(&self) -> usize {
        self.thread_hashes.len()
    }

    pub fn hashrate(&self) -> f64 {
        let elapsed = self.start_time.elapsed().as_secs_f64();
        if elapsed > 0.0 {
            self.hashes_computed.load(Ordering::Relaxed) as f64 / elapsed
        } else {
            0.0
        }
    }

    pub fn sample_hashrate(&self) -> f64 {
        let now = Instant::now();
        let elapsed = {
            let mut last = self.last_sample_time.lock();
            let elapsed = now.duration_since(*last).as_secs_f64();
            *last = now;
            elapsed
        };
        let hashes = self.hashes_computed.load(Ordering::Relaxed);
        let prev = self.last_hash_count.swap(hashes, Ordering::Relaxed);
        let diff = hashes.saturating_sub(prev);
        if elapsed > 0.0 {
            diff as f64 / elapsed
        } else {
            0.0
        }
    }

    pub fn accepted_count(&self) -> u64 {
        self.shares_accepted.load(Ordering::Relaxed)
    }

    pub fn rejected_count(&self) -> u64 {
        self.shares_rejected.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, val: bool) {
        self.paused.store(val, Ordering::Relaxed);
    }

    pub fn print_report(&self) {
        let hr = self.hashrate();
        let accepted = self.accepted_count();
        let rejected = self.rejected_count();
        let uptime = self.start_time.elapsed().as_secs();
        let hrs = uptime / 3600;
        let mins = (uptime % 3600) / 60;
        tracing::info!(
            "hashrate: {:.0} H/s | accepted: {accepted} | rejected: {rejected} | uptime: {}h {}m",
            hr, hrs, mins
        );
    }
}
