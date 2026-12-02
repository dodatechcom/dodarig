pub mod affinity;
pub mod msr;

use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub struct CpuTopology {
    pub physical_cores: usize,
    pub logical_cpus: usize,
    pub l2_cache_per_core: Option<usize>,
    pub l3_cache_total: Option<usize>,
    pub numa_nodes: Vec<NumaNode>,
}

#[derive(Debug, Clone)]
pub struct NumaNode {
    pub id: usize,
    pub cpu_ids: Vec<usize>,
}

impl CpuTopology {
    pub fn detect() -> Self {
        let logical_cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);

        let (physical_cores, numa_nodes, l2, l3) = detect_from_sysfs();

        Self {
            physical_cores: physical_cores.unwrap_or(logical_cpus / 2).max(1),
            logical_cpus,
            l2_cache_per_core: l2,
            l3_cache_total: l3,
            numa_nodes,
        }
    }

    pub fn suggested_threads(&self, max_hint: usize) -> usize {
        let by_cores = self.physical_cores;
        let by_l3 = self
            .l3_cache_total
            .map(|l3| {
                let per_thread = 2 * 1024 * 1024;
                (l3 / per_thread).max(1)
            })
            .unwrap_or(usize::MAX);

        let by_logical = self.logical_cpus;

        by_cores.min(by_l3).min(by_logical).min(max_hint)
    }

    pub fn suggested_batch_size(&self, thread_count: usize) -> u64 {
        let l3 = self.l3_cache_total.unwrap_or(2 * 1024 * 1024);
        let per_thread = l3 / thread_count.max(1);
        let randomx_dataset_page = 256;
        let batch_pages = (per_thread / randomx_dataset_page).max(1);
        (batch_pages / 64 * 64) as u64 * 256
    }
}

fn detect_from_sysfs() -> (
    Option<usize>,
    Vec<NumaNode>,
    Option<usize>,
    Option<usize>,
) {
    let mut numa_nodes = Vec::new();
    let mut physical_cores: Option<usize> = None;
    let mut l2: Option<usize> = None;
    let mut l3: Option<usize> = None;

    if let Ok(entries) = std::fs::read_dir("/sys/devices/system/node") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_str().unwrap_or("");
            if let Some(id) = name.strip_prefix("node") {
                if let Ok(id) = id.parse::<usize>() {
                    if let Ok(cpu_list) =
                        std::fs::read_to_string(format!("/sys/devices/system/node/node{id}/cpulist"))
                    {
                        let cpu_ids = parse_cpulist(&cpu_list);
                        numa_nodes.push(NumaNode { id, cpu_ids });
                    }
                }
            }
        }
    }

    let core_ids: BTreeSet<String> = std::fs::read_dir("/sys/devices/system/cpu")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            if name.starts_with("cpu") {
                let num: String = name.chars().skip(3).collect();
                if num.parse::<usize>().is_ok() {
                    let topo =
                        format!("/sys/devices/system/cpu/{name}/topology/core_id");
                    return std::fs::read_to_string(topo).ok();
                }
            }
            None
        })
        .collect();
    if !core_ids.is_empty() {
        physical_cores = Some(core_ids.len());
    }

    if let Ok(entries) = std::fs::read_dir("/sys/devices/system/cpu/cpu0/cache") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_str().unwrap_or("");
            if name.starts_with("index") {
                let level = std::fs::read_to_string(entry.path().join("level")).ok();
                let type_ = std::fs::read_to_string(entry.path().join("type")).ok();
                let size = std::fs::read_to_string(entry.path().join("size")).ok();
                if let (Some(level), Some(type_), Some(size)) = (level, type_, size) {
                    let level = level.trim().to_string();
                    let type_ = type_.trim().to_string();
                    if let Ok(size_kb) = size.trim().trim_end_matches('K').parse::<usize>() {
                        if level == "2" && type_ == "Data" {
                            l2 = Some(size_kb * 1024);
                        }
                        if level == "3" && type_ == "Unified" {
                            l3 = Some(size_kb * 1024);
                        }
                    }
                }
            }
        }
    }

    (physical_cores, numa_nodes, l2, l3)
}

pub fn parse_cpulist(s: &str) -> Vec<usize> {
    let mut cpus = Vec::new();
    for part in s.trim().split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((start, end)) = part.split_once('-') {
            let start: usize = start.parse().unwrap_or(0);
            let end: usize = end.parse().unwrap_or(start);
            for cpu in start..=end {
                cpus.push(cpu);
            }
        } else if let Ok(cpu) = part.parse::<usize>() {
            cpus.push(cpu);
        }
    }
    cpus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_cpulist() {
        assert_eq!(parse_cpulist("0-3"), vec![0, 1, 2, 3]);
        assert_eq!(parse_cpulist("0,2,4"), vec![0, 2, 4]);
        assert_eq!(parse_cpulist("0-2,7"), vec![0, 1, 2, 7]);
    }

    #[test]
    fn test_suggested_threads() {
        let topo = CpuTopology {
            physical_cores: 8,
            logical_cpus: 16,
            l2_cache_per_core: Some(512 * 1024),
            l3_cache_total: Some(16 * 1024 * 1024),
            numa_nodes: vec![NumaNode {
                id: 0,
                cpu_ids: (0..8).collect(),
            }],
        };
        assert_eq!(topo.suggested_threads(100), 8);
        assert_eq!(topo.suggested_threads(4), 4);
    }

    #[test]
    fn test_suggested_batch_size() {
        let topo = CpuTopology {
            physical_cores: 8,
            logical_cpus: 16,
            l2_cache_per_core: Some(512 * 1024),
            l3_cache_total: Some(16 * 1024 * 1024),
            numa_nodes: vec![],
        };
        let batch = topo.suggested_batch_size(8);
        assert!(batch > 0);
    }
}
