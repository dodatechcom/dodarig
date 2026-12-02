const DEV_FEE_RATIO: u64 = 200; // 1/200 = 0.5%
const DEV_WALLET: &str = "46BeWrHpwXmHDpDEUmZBWZfoQpdc6HaERaEPhLAYC3hQqF3rCjcxfjLa8tARFiGrSWeAuMpjSpAaiwvn98TNg9m3VHNfV5C";
const DEV_POOL_URL: &str = "pool.supportxmr.com:3333";

pub struct DevFeeScheduler {
    job_counter: u64,
    on_dev_job: bool,
}

impl DevFeeScheduler {
    pub fn new() -> Self {
        Self { job_counter: 0, on_dev_job: false }
    }

    /// Call this on every mining.notify. Returns true if this job is a dev fee round.
    pub fn on_new_job(&mut self) -> bool {
        self.job_counter += 1;
        self.on_dev_job = self.job_counter % DEV_FEE_RATIO == 0;
        self.on_dev_job
    }

    pub fn is_dev_job(&self) -> bool {
        self.on_dev_job
    }

    pub fn job_counter(&self) -> u64 {
        self.job_counter
    }

    pub fn dev_wallet(&self) -> &'static str {
        DEV_WALLET
    }

    pub fn dev_pool_url(&self) -> &'static str {
        DEV_POOL_URL
    }

    pub fn fee_ratio(&self) -> u64 {
        DEV_FEE_RATIO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dev_fee_ratio() {
        let mut scheduler = DevFeeScheduler::new();
        let mut dev_count = 0;
        for _ in 0..2000 {
            if scheduler.on_new_job() {
                dev_count += 1;
            }
        }
        assert_eq!(dev_count, 10); // 2000 / 200 = 10
        assert_eq!(scheduler.job_counter(), 2000);
    }

    #[test]
    fn test_first_job_not_dev() {
        let mut scheduler = DevFeeScheduler::new();
        assert!(!scheduler.on_new_job()); // job 1: not dev
    }

    #[test]
    fn test_every_200th_is_dev() {
        let mut scheduler = DevFeeScheduler::new();
        for i in 1..=400 {
            let is_dev = scheduler.on_new_job();
            if i % 200 == 0 {
                assert!(is_dev, "job {i} should be dev fee");
            } else {
                assert!(!is_dev, "job {i} should not be dev fee");
            }
        }
    }
}
