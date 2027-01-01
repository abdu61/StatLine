//! Per-executable process summaries. Rank the complete table independently
//! for each resource before resolving display names for the visible candidates.

use statline_core::model::{NetworkApp, NetworkSource, ProcessEntry, ProcessSample};
use statline_win::metrics::connections::{ConnectionState, TcpActivity};
use statline_win::metrics::gpu::{Engine, EngineSamples};
use statline_win::metrics::process::{self, RawProcess};
use statline_win::metrics::process_names::ProcessNames;
use statline_win::metrics::socket_rates::{SocketBytes, SocketTrace};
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
    connections: u32,
    rates: Option<(f64, f64)>,
}

impl Group {
    fn include_socket(&mut self, bytes: SocketBytes, seconds: f64, created: u64) {
        // A PID can be reused between the ETW callback and this process query.
        if created > bytes.first_event_100ns || seconds <= 0.0 {
            return;
        }
        let (rx, tx) = self.rates.get_or_insert((0.0, 0.0));
        *rx += bytes.received as f64 / seconds;
        *tx += bytes.sent as f64 / seconds;
    }

    fn include_tcp(&mut self, tcp: TcpActivity) {
        let rates = tcp.rx_bytes_per_sec.zip(tcp.tx_bytes_per_sec);
        self.rates = if self.connections == 0 {
            rates
        } else {
            self.rates.zip(rates).map(|((a, b), (c, d))| (a + c, b + d))
        };
        self.connections = self.connections.saturating_add(tcp.connections);
    }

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
            self.connections = 0;
            self.rates = None;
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
    tcp: ConnectionState,
    sockets: Option<SocketTrace>,
    last_socket: Option<Instant>,
    pub(crate) network_source: NetworkSource,
    network_visible: bool,
    network_only: bool,
    pub(crate) apps: Option<Vec<NetworkApp>>,
}

impl ProcessState {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn request(&mut self, resources: bool, network: bool) {
        if self.network_visible != network {
            self.sockets = if network { SocketTrace::open() } else { None };
            self.last_socket = None;
            self.network_source = NetworkSource::default();
        }
        let network_only = network && !resources;
        if !resources && !network {
            self.network_visible = false;
            self.network_only = false;
            self.reset();
        } else if self.network_visible != network || self.network_only != network_only {
            self.last_tick = None;
            self.apps = None;
            self.network_only = network_only;
            self.network_visible = network;
            if !network {
                self.tcp.reset();
            }
        }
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
        self.apps = None;
        self.tcp.reset();
        self.last_socket = None;
        self.network_source = NetworkSource::default();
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
        self.names.begin_sample();
        if self.network_visible && self.apps.is_some() {
            self.apps = Some(network_ranking(self.groups.values(), &mut self.names));
        }
        let mut top = if !self.network_only {
            ranked(self.groups.values_mut().collect())
        } else {
            Vec::new()
        };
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
        let mut traffic = None;
        self.network_source = NetworkSource::Connections;
        if let Some(trace) = &mut self.sockets {
            if let Some(bytes) = trace.drain() {
                let interval = self
                    .last_socket
                    .replace(now)
                    .and_then(|prev| now.checked_duration_since(prev))
                    .filter(|dt| !dt.is_zero() && *dt <= MAX_INTERVAL);
                if let Some(dt) = interval {
                    self.network_source = NetworkSource::Sockets;
                    traffic = Some((bytes, dt.as_secs_f64()));
                } else {
                    self.network_source = NetworkSource::Measuring;
                }
            } else {
                // Do not represent an interrupted measurement as zero traffic.
                self.sockets = None;
                self.last_socket = None;
            }
        }
        let tcp = if self.network_visible && self.sockets.is_none() {
            self.tcp.sample(Instant::now())
        } else {
            None
        };
        self.apps = (tcp.is_some() || self.sockets.is_some()).then(Vec::new);
        let mut key = String::new();
        for entry in &self.raw {
            let connection = tcp.and_then(|map| map.get(&entry.pid));
            let socket = traffic
                .as_ref()
                .and_then(|(map, dt)| map.get(&entry.pid).map(|bytes| (*bytes, *dt)));
            if self.network_only && connection.is_none() && socket.is_none() {
                continue;
            }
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
            if let Some(data) = connection {
                group.include_tcp(*data);
            }
            if let Some((bytes, seconds)) = socket {
                group.include_socket(bytes, seconds, entry.creation_time_100ns);
            }
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        self.groups.retain(|_, group| group.row.instances != 0);
        elapsed
    }
}

/// Keep connected applications even when they have no CPU or GPU load.
/// A connection count measures concurrency, not bandwidth.
fn network_ranking<'a>(
    groups: impl Iterator<Item = &'a Group>,
    names: &mut ProcessNames,
) -> Vec<NetworkApp> {
    let mut active: Vec<_> = groups
        .filter(|g| g.connections > 0 || g.rates.is_some())
        .collect();
    let rate = |g: &Group| g.rates.map_or(0.0, |(rx, tx)| rx + tx);
    active.sort_unstable_by(|a, b| {
        rate(b)
            .total_cmp(&rate(a))
            .then_with(|| b.connections.cmp(&a.connections))
            .then_with(|| a.row.name.cmp(&b.row.name))
    });
    active
        .into_iter()
        .take(TOP_COUNT)
        .map(|g| NetworkApp {
            name: names.display_name(g.row.pid, g.created, &g.row.name),
            connections: g.connections,
            rates: g.rates,
        })
        .collect()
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
    fn app_speeds_group_both_directions_and_skip_reused_process_ids() {
        let mut app = Group::default();
        let bytes = SocketBytes {
            received: 200,
            sent: 400,
            first_event_100ns: 100,
        };
        app.include_socket(bytes, 2.0, 110);
        assert!(app.rates.is_none());
        app.include_socket(bytes, 2.0, 90);
        app.include_socket(bytes, 2.0, 95);
        let rows = network_ranking([&app].into_iter(), &mut ProcessNames::default());
        assert_eq!(rows[0].rates, Some((200.0, 400.0)));
    }

    #[test]
    fn connected_apps_are_grouped_and_partial_rates_are_unknown() {
        let mut browser = Group::default();
        browser.row.name = "browser.exe".into();
        let tcp = TcpActivity {
            connections: 4,
            rx_bytes_per_sec: Some(8.0),
            tx_bytes_per_sec: Some(3.0),
        };
        browser.include_tcp(tcp);
        browser.include_tcp(tcp);
        assert_eq!(browser.rates, Some((16.0, 6.0)));
        browser.include_tcp(TcpActivity {
            connections: 2,
            ..Default::default()
        });
        let mut service = Group::default();
        service.include_tcp(tcp);
        let rows = network_ranking(
            [&browser, &service, &Group::default()].into_iter(),
            &mut ProcessNames::default(),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].rates, Some((8.0, 3.0)));
        assert_eq!((rows[1].connections, rows[1].rates), (10, None));
    }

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
