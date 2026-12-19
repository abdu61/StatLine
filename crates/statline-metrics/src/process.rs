//! Per-executable process summaries. Rank the complete table independently
//! for each resource before resolving display names for the visible candidates.

use statline_core::model::{ProcessEntry, ProcessSample};
use statline_win::metrics::gpu::{Engine, EngineSamples};
use statline_win::metrics::process::{self, RawProcess};
use statline_win::metrics::process_names::ProcessNames;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
/// Ignore a suspend or a prolonged stall. Even the slowest user interval is 5 s.
const MAX_INTERVAL: Duration = Duration::from_secs(15);
/// Retain this many per ranking. The companion can show the entire dozen.
const TOP_COUNT: usize = 12;
const TICKS_PER_SECOND: f64 = 10_000_000.0;

#[derive(Clone, Copy)]
struct Baseline {
    created: u64,
    ticks: u64,
}

#[derive(Default)]
struct Group {
    row: ProcessEntry,
    created: u64,
    engines: Vec<(Engine, f32)>,
    selected: bool,
}

impl Group {
    fn add(&mut self, entry: &RawProcess, cpu: Option<f32>, gpu: &EngineSamples) {
        // The oldest instance is usually the parent and often permits a
        // metadata query even when its sandboxed helpers do not.
        if self.row.instances == 0 || entry.creation_time_100ns < self.created {
            self.created = entry.creation_time_100ns;
            self.row.pid = entry.pid;
            self.row.name.clone_from(&entry.name);
        }
        if self.row.instances == 0 {
            self.row.working_set_bytes = 0;
            self.row.threads = 0;
            self.row.cpu_percent = None;
            self.row.gpu_percent = None;
            self.engines.clear();
            self.selected = false;
        }
        let row = &mut self.row;
        row.working_set_bytes = row
            .working_set_bytes
            .saturating_add(entry.working_set_bytes);
        row.threads = row.threads.saturating_add(entry.threads);
        row.instances += 1;
        if let Some(cpu) = cpu {
            row.cpu_percent = Some((row.cpu_percent.unwrap_or_default() + cpu).min(100.0));
        }

        // GPU sampling is slower than the process table. A process created
        // since the GPU sample cannot own the old PID's engine time.
        if entry.creation_time_100ns > gpu.taken_at_100ns {
            return;
        }
        let first = gpu.active.partition_point(|item| item.0 < entry.pid);
        for &(pid, engine, load) in &gpu.active[first..] {
            if pid != entry.pid {
                break;
            }
            // Sum instances sharing one engine. Parallel engines, including
            // engines on separate adapters, compete for the maximum.
            let total =
                if let Some((_, value)) = self.engines.iter_mut().find(|pair| pair.0 == engine) {
                    *value += load;
                    *value
                } else {
                    self.engines.push((engine, load));
                    load
                };
            row.gpu_percent = Some(row.gpu_percent.unwrap_or_default().max(total).min(100.0));
        }
    }
}

#[derive(Default)]
pub struct ProcessState {
    buffer: Vec<u64>,
    raw: Vec<RawProcess>,
    previous: HashMap<u32, Baseline>,
    current: HashMap<u32, Baseline>,
    groups: HashMap<String, Group>,
    names: ProcessNames,
    last_tick: Option<Instant>,
    last_at: Option<Instant>,
    last: Option<ProcessSample>,
}

impl ProcessState {
    pub fn new() -> Self {
        Self::default()
    }

    /// A later enable starts without a stale CPU baseline. Keep the bounded
    /// display name cache and query buffers for subsequent openings.
    pub fn reset(&mut self) {
        self.previous.clear();
        self.current.clear();
        self.groups.clear();
        self.last_tick = None;
        self.last_at = None;
        self.last = None;
    }

    pub fn sample(
        &mut self,
        now: Instant,
        cores: u32,
        gpu: &EngineSamples,
    ) -> Option<ProcessSample> {
        if self
            .last_tick
            .is_some_and(|last| now.duration_since(last) < SAMPLE_INTERVAL)
        {
            return self.last.clone();
        }
        self.take(now, cores, gpu)
    }

    fn take(&mut self, now: Instant, cores: u32, gpu: &EngineSamples) -> Option<ProcessSample> {
        // Use the tick time for scheduling and the actual query time for CPU.
        // Other providers can take longer on the first tick after opening.
        let queried_at = Instant::now();
        if !process::processes(&mut self.buffer, &mut self.raw) {
            // Retry next tick. A stale table would look live and advancing only
            // the timestamp would inflate the following CPU delta.
            self.reset();
            return None;
        }
        self.last_tick = Some(now);
        let cpu_interval = self.aggregate(queried_at, cores, gpu);
        let mut top = ranked(self.groups.values_mut().collect());
        self.names.begin_sample();
        for row in &mut top {
            if let Some(baseline) = self.previous.get(&row.pid) {
                row.name = self
                    .names
                    .display_name(row.pid, baseline.created, &row.name);
            }
        }
        let sample = ProcessSample {
            cpu_interval,
            total: self.raw.len() as u32,
            top,
        };
        self.last = Some(sample.clone());
        Some(sample)
    }

    fn aggregate(&mut self, now: Instant, cores: u32, gpu: &EngineSamples) -> Option<Duration> {
        let elapsed = self
            .last_at
            .replace(now)
            .and_then(|last| now.checked_duration_since(last))
            .filter(|dt| !dt.is_zero() && *dt <= MAX_INTERVAL && cores > 0);

        // Reuse storage across collections, dropping groups and PID baselines
        // for processes that have exited.
        for group in self.groups.values_mut() {
            group.row.instances = 0;
        }
        self.current.clear();
        let mut key = String::new();
        for entry in &self.raw {
            let cpu = self
                .previous
                .get(&entry.pid)
                .filter(|before| before.created == entry.creation_time_100ns)
                .and_then(|before| entry.cpu_time_100ns.checked_sub(before.ticks))
                .zip(elapsed)
                .map(|(ticks, dt)| cpu_percent(ticks, dt, cores));
            self.current.insert(
                entry.pid,
                Baseline {
                    created: entry.creation_time_100ns,
                    ticks: entry.cpu_time_100ns,
                },
            );
            key.clear();
            key.extend(entry.name.chars().flat_map(char::to_lowercase));
            let group = match self.groups.get_mut(&key) {
                Some(existing) => existing,
                None => self.groups.entry(key.clone()).or_default(),
            };
            group.add(entry, cpu, gpu);
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        self.groups.retain(|_, group| group.row.instances != 0);
        elapsed
    }
}

/// The UI can sort this union by any of the three resources without losing
/// an idle memory-heavy application or swapping CPU and GPU leaders.
fn ranked(mut groups: Vec<&mut Group>) -> Vec<ProcessEntry> {
    let cpu = |row: &ProcessEntry| row.cpu_percent.unwrap_or(-1.0);
    let gpu = |row: &ProcessEntry| row.gpu_percent.unwrap_or(0.0);
    groups.sort_unstable_by(|a, b| {
        gpu(&b.row)
            .total_cmp(&gpu(&a.row))
            .then_with(|| cpu(&b.row).total_cmp(&cpu(&a.row)))
            .then_with(|| a.row.pid.cmp(&b.row.pid))
    });
    for group in groups.iter_mut().take(TOP_COUNT) {
        group.selected = gpu(&group.row) > 0.0;
    }
    groups.sort_unstable_by(|a, b| {
        b.row
            .working_set_bytes
            .cmp(&a.row.working_set_bytes)
            .then_with(|| cpu(&b.row).total_cmp(&cpu(&a.row)))
            .then_with(|| a.row.pid.cmp(&b.row.pid))
    });
    for group in groups.iter_mut().take(TOP_COUNT) {
        group.selected = true;
    }
    groups.sort_unstable_by(|a, b| {
        cpu(&b.row)
            .total_cmp(&cpu(&a.row))
            .then_with(|| b.row.working_set_bytes.cmp(&a.row.working_set_bytes))
            .then_with(|| a.row.pid.cmp(&b.row.pid))
    });
    groups
        .into_iter()
        .enumerate()
        .filter(|(index, group)| *index < TOP_COUNT || group.selected)
        .map(|(_, group)| group.row.clone())
        .collect()
}

/// `delta_ticks` of CPU time over `elapsed`, as a share of total capacity.
fn cpu_percent(delta_ticks: u64, elapsed: Duration, cores: u32) -> f32 {
    if delta_ticks == 0 || cores == 0 || elapsed.is_zero() {
        return 0.0;
    }
    let capacity = elapsed.as_secs_f64() * f64::from(cores);
    if capacity <= 0.0 {
        return 0.0;
    }
    let used = delta_ticks as f64 / TICKS_PER_SECOND;
    ((used / capacity) * 100.0).clamp(0.0, 100.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_share_uses_total_capacity() {
        // One saturated core for one second: 100 % on one core, 25 % on four.
        assert!((cpu_percent(10_000_000, Duration::from_secs(1), 1) - 100.0).abs() < 0.001);
        assert!((cpu_percent(10_000_000, Duration::from_secs(1), 4) - 25.0).abs() < 0.001);
        assert_eq!(cpu_percent(0, Duration::from_secs(1), 4), 0.0);
        assert_eq!(cpu_percent(10_000_000, Duration::ZERO, 4), 0.0);
        assert_eq!(cpu_percent(10_000_000, Duration::from_secs(1), 0), 0.0);
    }

    #[test]
    fn first_sample_has_no_cpu_history() {
        let mut state = ProcessState::new();
        let sample = state
            .take(Instant::now(), 8, &EngineSamples::default())
            .expect("process table");
        assert!(sample.total > 0);
        assert_eq!(sample.cpu_interval, None);
        assert!(!sample.top.is_empty());
        assert!(sample.top.len() <= 3 * TOP_COUNT);
        assert!(
            sample.top.iter().all(|entry| entry.cpu_percent.is_none()),
            "no delta exists before the second sample"
        );
    }

    #[test]
    fn second_sample_reports_bounded_sorted_cpu() {
        let mut state = ProcessState::new();
        let now = Instant::now();
        assert!(state.take(now, 8, &EngineSamples::default()).is_some());
        std::thread::sleep(Duration::from_millis(80));
        let sample = state
            .take(Instant::now(), 8, &EngineSamples::default())
            .expect("process table");

        assert!(!sample.top.is_empty());
        assert!(
            sample.top.iter().any(|entry| entry.cpu_percent.is_some()),
            "at least the long-lived processes must have a delta"
        );
        assert!(
            sample
                .top
                .iter()
                .all(|entry| entry.cpu_percent.is_none_or(|p| (0.0..=100.0).contains(&p)))
        );
        assert!(
            sample.top.windows(2).all(
                |pair| pair[0].cpu_percent.unwrap_or(0.0) >= pair[1].cpu_percent.unwrap_or(0.0)
            ),
            "rows must be sorted by CPU descending"
        );
    }

    fn process(pid: u32, name: &str, ticks: u64) -> RawProcess {
        RawProcess {
            pid,
            name: name.into(),
            threads: 1,
            creation_time_100ns: 1,
            cpu_time_100ns: ticks,
            working_set_bytes: 100,
        }
    }

    #[test]
    fn group_uses_the_oldest_instance_and_sums_load_per_engine() {
        let mut gpu = EngineSamples::default();
        gpu.taken_at_100ns = 1;
        let first = Engine::default();
        let second = Engine { index: 1, ..first };
        gpu.active = vec![(1, first, 30.0), (1, second, 42.0), (2, first, 26.0)];
        let mut group = Group::default();
        let mut parent = process(1, "app.exe", 0);
        parent.creation_time_100ns = 0;
        group.add(&process(2, "app.exe", 0), Some(2.5), &gpu);
        group.add(&parent, Some(4.0), &gpu);
        assert_eq!(group.row.pid, 1);
        assert_eq!(group.row.cpu_percent, Some(6.5));
        assert_eq!(group.row.gpu_percent, Some(56.0));
        assert_eq!(group.row.working_set_bytes, 200);
        assert_eq!(group.row.threads, 2);
        assert_eq!(group.row.instances, 2);
    }

    #[test]
    fn process_identity_wrap_and_sleep_guard_deltas() {
        let mut state = ProcessState::new();
        let now = Instant::now();
        let mut gpu = EngineSamples::default();
        gpu.taken_at_100ns = 1;
        gpu.active.push((2, Engine::default(), 60.0));
        state.raw = vec![
            process(1, "a.exe", 12),
            process(2, "b.exe", 0),
            process(3, "c.exe", 0),
        ];
        state.aggregate(now, 4, &gpu);
        state.raw[0].cpu_time_100ns = 1;
        state.raw[1].creation_time_100ns = 2;
        state.raw[1].cpu_time_100ns = 8_000_000;
        state.raw[2].cpu_time_100ns = 20_000_000;
        state.raw.push(process(4, "C.EXE", 100));
        assert_eq!(
            state.aggregate(now + SAMPLE_INTERVAL, 4, &gpu),
            Some(SAMPLE_INTERVAL)
        );
        assert_eq!(state.groups["a.exe"].row.cpu_percent, None);
        assert_eq!(state.groups["b.exe"].row.cpu_percent, None);
        assert_eq!(state.groups["b.exe"].row.gpu_percent, None);
        assert_eq!(state.groups["c.exe"].row.cpu_percent, Some(25.0));
        assert_eq!(state.groups["c.exe"].row.instances, 2);
        state.raw.truncate(1);
        assert_eq!(
            state.aggregate(now + Duration::from_secs(30), 4, &gpu),
            None
        );
        assert_eq!(state.groups.len(), 1);
        assert_eq!(state.previous.len(), 1);
        assert_eq!(state.groups["a.exe"].row.cpu_percent, None);
    }

    #[test]
    fn independent_leaders_survive_the_cut_in_cpu_order() {
        let mut groups: Vec<_> = (0..4 * TOP_COUNT)
            .map(|id| {
                let mut group = Group::default();
                group.row.pid = id as u32;
                match id / TOP_COUNT {
                    0 => group.row.cpu_percent = Some((id + 1) as f32),
                    1 => group.row.working_set_bytes = 1_000,
                    2 => group.row.gpu_percent = Some(90.0),
                    _ => (),
                }
                group
            })
            .collect();
        let rows = ranked(groups.iter_mut().collect());
        assert_eq!(rows.len(), 3 * TOP_COUNT);
        assert_eq!(rows[0].pid, (TOP_COUNT - 1) as u32);
        assert!(rows.iter().all(|row| (row.pid as usize) < 3 * TOP_COUNT));
    }

    #[test]
    fn reset_drops_the_cached_table() {
        let mut state = ProcessState::new();
        assert!(
            state
                .take(Instant::now(), 4, &EngineSamples::default())
                .is_some()
        );
        state.reset();
        assert!(state.last.is_none());
        assert!(state.previous.is_empty());
    }

    #[test]
    #[ignore = "manual release timing, run with --nocapture"]
    fn time_process_sampling() {
        let mut gpu = EngineSamples::default();
        if let Some(counters) = statline_win::metrics::gpu::GpuCounters::open() {
            std::thread::sleep(Duration::from_millis(200));
            if let Some(sample) = counters.sample_into(&mut gpu) {
                println!(
                    "GPU {sample:?}, {} active engine instances",
                    gpu.active.len()
                );
                let started = Instant::now();
                for _ in 0..100 {
                    std::hint::black_box(counters.sample_into(&mut gpu));
                }
                println!("GPU mean {:?}", started.elapsed() / 100);
            }
        }
        let cores = statline_win::metrics::logical_core_count();
        let mut state = ProcessState::new();
        let started = Instant::now();
        let sample = state.take(started, cores, &gpu).expect("process table");
        println!(
            "First process query with {} processes and {} candidates {:?}",
            sample.total,
            sample.top.len(),
            started.elapsed()
        );
        let mut times = Vec::new();
        for _ in 0..100 {
            let started = Instant::now();
            std::hint::black_box(state.take(started, cores, &gpu).expect("process table"));
            times.push(started.elapsed());
        }
        times.sort_unstable();
        println!(
            "Process table with names mean {:?}, median {:?}, p95 {:?}",
            times.iter().sum::<Duration>() / 100,
            times[49],
            times[94]
        );
    }
}
