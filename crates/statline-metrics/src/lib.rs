//! The sampling engine: turns raw Win32 readings into a `Snapshot`.

use statline_core::model::{
    CpuSample, MemoryModuleInfo, MemorySample, ProcessSample, Snapshot, SystemSample, ThermalSample,
};
use statline_win::metrics::net::InterfaceRef;
use statline_win::metrics::{self, CpuTimes};
use std::time::{Duration, Instant, SystemTime};

pub mod battery;
pub mod cpu;
pub mod disk;
pub mod gpu;
pub mod network;
pub mod process;
pub mod thermal;
pub mod thread;
mod transfers;

use battery::BatteryState;
use disk::DiskState;
use gpu::GpuState;
use network::NetworkState;
use process::ProcessState;
use thermal::ThermalState;

/// Interface enumeration costs ~1.2 ms; the list changes rarely.
const INTERFACE_REFRESH: Duration = Duration::from_secs(60);

/// Union of data needed by the open detail windows. Empty when only the
/// taskbar is visible. No provider needs to know how pages are rendered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DetailNeeds {
    pub visible: bool,
    pub processes: bool,
    pub network: bool,
    pub clocks: bool,
    pub drives: bool,
}

impl DetailNeeds {
    pub const ALL: Self = Self {
        visible: true,
        processes: true,
        network: true,
        clocks: true,
        drives: true,
    };
}

/// Holds the previous counter readings needed to compute rates.
///
/// One `Sampler` per process: the delta state is not shareable, which keeps the
/// math honest (two consumers cannot accidentally interleave readings).
pub struct Sampler {
    previous_total: Option<CpuTimes>,
    previous_cores: Vec<CpuTimes>,
    last_tick: Option<Instant>,
    network: NetworkState,
    interfaces: Vec<InterfaceRef>,
    interfaces_at: Option<Instant>,
    wifi: Option<metrics::WifiInfo>,
    disk: DiskState,
    gpu: GpuState,
    process: ProcessState,
    thermal: ThermalState,
    battery: BatteryState,
    /// Static processor identity, read once.
    cpu_name: Option<String>,
    cpu_topology: statline_core::model::CpuTopology,
    cpu_base_mhz: Option<u32>,
    cpu_performance: Option<metrics::cpu::ProcessorPerformance>,
    /// Static platform identity, read once.
    os: Option<String>,
    computer: Option<String>,
    /// Installed memory modules, read on the first system sample and cached:
    /// `None` means "not read yet" (and stays `None` in safe mode).
    memory_modules: Option<Vec<MemoryModuleInfo>>,
    /// Smoothed CPU percentages for the 1/5/15 minute figures.
    average_1m: f32,
    average_5m: f32,
    average_15m: f32,
    averages_initialized: bool,
    /// Set by the UI while a surface that shows processes or sensors is open.
    details: DetailNeeds,
    transfers: transfers::Recorder,
    /// Whether to read the Wi-Fi SSID. Off unless the user opted in, because the
    /// query makes Windows ask for location permission.
    wifi_details: bool,
    /// `--safe-mode`: only the documented CPU/memory/system counters.
    safe_mode: bool,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        let platform = metrics::PlatformInfo::read();
        Self {
            previous_total: None,
            previous_cores: Vec::new(),
            last_tick: None,
            network: NetworkState::new(),
            interfaces: Vec::new(),
            interfaces_at: None,
            wifi: None,
            disk: DiskState::new(),
            gpu: GpuState::new(),
            process: ProcessState::new(),
            thermal: ThermalState::new(),
            battery: BatteryState::new(),
            cpu_name: metrics::processor_name(),
            cpu_topology: metrics::cpu::topology(),
            cpu_base_mhz: metrics::base_mhz(),
            cpu_performance: None,
            os: platform.os,
            computer: platform.computer,
            memory_modules: None,
            average_1m: 0.0,
            average_5m: 0.0,
            average_15m: 0.0,
            averages_initialized: false,
            details: DetailNeeds::default(),
            transfers: transfers::Recorder::new(None),
            wifi_details: false,
            safe_mode: false,
        }
    }

    /// Enable the expensive detail providers: process table, ACPI zones, drive
    /// temperatures and battery health.
    ///
    /// The strip only needs the cheap counters. The process query allocates in
    /// the kernel and the sensor IOCTLs cost milliseconds, so they run only
    /// while the flyout or the companion is open. Disabling drops the process
    /// delta baseline so a later enable does not average over the hidden gap.
    pub fn set_detail_surfaces(&mut self, visible: bool) {
        self.set_details(if visible {
            DetailNeeds::ALL
        } else {
            DetailNeeds::default()
        });
    }

    fn set_details(&mut self, needs: DetailNeeds) {
        if self.details == needs {
            return;
        }
        let old = self.details;
        self.details = needs;
        if needs.clocks != old.clocks {
            self.cpu_performance = if needs.clocks && !self.safe_mode && self.cpu_base_mhz.is_some()
            {
                metrics::cpu::ProcessorPerformance::open()
            } else {
                None
            };
        }
        self.process.request(needs.processes, needs.network);
        if needs.drives != old.drives {
            self.disk.set_details_visible(needs.drives);
        }
        if needs.visible != old.visible {
            self.battery.set_details_visible(needs.visible);
            self.thermal.invalidate();
        }
        if needs.network != old.network {
            self.interfaces_at = None;
            self.wifi = None;
        }
    }

    /// Drop every optional provider.
    ///
    /// Safe mode keeps the CPU, memory and system cards (which need only
    /// documented Win32 counters) and skips processes, sensors, vendor GPU,
    /// WLAN and disk temperatures. Used when a provider misbehaves on a machine
    /// we cannot reproduce it on.
    pub fn set_safe_mode(&mut self, enabled: bool) {
        self.safe_mode = enabled;
        if enabled {
            self.set_details(DetailNeeds::default());
            self.cpu_performance = None;
            self.process.reset();
            self.disk.set_details_visible(false);
            self.battery.set_details_visible(false);
            self.thermal.invalidate();
            self.gpu = GpuState::new();
            self.wifi = None;
            self.interfaces_at = None;
        }
    }

    pub fn safe_mode(&self) -> bool {
        self.safe_mode
    }

    /// Whether the Wi-Fi SSID query is enabled.
    pub fn wifi_details(&self) -> bool {
        self.wifi_details
    }

    /// Enable or disable the Wi-Fi SSID query.
    ///
    /// Windows answers `WlanQueryInterface(current_connection)` with a location
    /// consent prompt, so this stays off until the user asks for it in Settings.
    pub fn set_wifi_details(&mut self, enabled: bool) {
        self.wifi_details = enabled;
        self.interfaces_at = None;
        if !enabled {
            // Drop the cached value so a disabled setting cannot keep showing an
            // SSID the user asked to stop reading.
            self.wifi = None;
        }
    }

    /// Take one reading of everything v1 measures.
    ///
    /// Every provider is optional: a machine without a battery, GPU counters or
    /// PDH simply produces `None` for that field.
    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        let elapsed = self.last_tick.map(|previous| now - previous);
        self.last_tick = Some(now);

        let counters = metrics::performance_counters();
        if self.safe_mode {
            return Snapshot {
                taken_at: Some(SystemTime::now()),
                cpu: self.sample_cpu(elapsed),
                memory: sample_memory(counters),
                system: self.sample_system(counters),
                ..Snapshot::default()
            };
        }

        let disk = self.disk.sample(now, self.details.drives);
        self.transfers.disk(self.disk.cumulative_bytes());
        let network = Some(self.sample_network(now, elapsed));
        let transfers = self.transfers.snapshot(now);
        let gpu = self.gpu.sample_for(now, self.details.processes);
        let processes = self.sample_processes(now);
        Snapshot {
            taken_at: Some(SystemTime::now()),
            cpu: self.sample_cpu(elapsed),
            memory: sample_memory(counters),
            gpu,
            disk,
            network,
            transfers,
            processes,
            network_apps: self.process.apps.clone(),
            network_source: self.process.network_source,
            battery: self.battery.sample(now, self.details.visible),
            thermal: if self.details.visible {
                self.thermal
                    .sample(now)
                    .map(|system_c| ThermalSample { system_c })
            } else {
                None
            },
            system: self.sample_system(counters),
        }
    }

    fn sample_processes(&mut self, now: Instant) -> Option<ProcessSample> {
        if !self.details.processes && !self.details.network {
            return None;
        }
        self.process
            .sample(now, metrics::logical_core_count(), self.gpu.per_process())
    }

    fn sample_cpu(&mut self, elapsed: Option<Duration>) -> Option<CpuSample> {
        let total = metrics::system_times()?;
        let cores = metrics::per_core_times();

        let delta = self
            .previous_total
            .and_then(|previous| cpu::busy_percent(previous, total));
        let total_percent = delta.unwrap_or(0.0);

        let per_core_percent = if self.previous_cores.len() == cores.len() {
            cpu::per_core_percent(&self.previous_cores, &cores)
        } else {
            Vec::new()
        };

        let dt = elapsed
            .map(|elapsed| elapsed.as_secs_f32())
            .unwrap_or(1.0)
            .clamp(0.1, 60.0);
        if !self.averages_initialized {
            // The first snapshot has no CPU delta; seed the averages from the
            // first real reading instead of smoothing up from zero.
            if delta.is_some() {
                self.average_1m = total_percent;
                self.average_5m = total_percent;
                self.average_15m = total_percent;
                self.averages_initialized = true;
            }
        } else if delta.is_some() {
            self.average_1m = cpu::smooth(self.average_1m, total_percent, dt, 60.0);
            self.average_5m = cpu::smooth(self.average_5m, total_percent, dt, 300.0);
            self.average_15m = cpu::smooth(self.average_15m, total_percent, dt, 900.0);
        }

        self.previous_total = Some(total);
        self.previous_cores = cores;

        let gap = elapsed.is_none_or(|d| d > Duration::from_secs(15));
        let performance = self
            .cpu_performance
            .as_mut()
            .and_then(|counter| counter.sample(self.previous_cores.len(), gap));
        let (mhz, per_core_mhz) =
            cpu::clocks(metrics::per_core_mhz(), self.cpu_base_mhz, performance);
        Some(CpuSample {
            topology: self.cpu_topology,
            total_percent,
            per_core_percent,
            per_core_mhz,
            mhz,
            name: self.cpu_name.clone(),
            base_mhz: self.cpu_base_mhz,
            average_1m_percent: self.average_1m,
            average_5m_percent: self.average_5m,
            average_15m_percent: self.average_15m,
        })
    }

    fn sample_network(
        &mut self,
        now: Instant,
        elapsed: Option<Duration>,
    ) -> statline_core::NetworkSample {
        let stale = self
            .interfaces_at
            .map(|at| now.duration_since(at) >= INTERFACE_REFRESH)
            .unwrap_or(true);
        if stale
            || (self.interfaces.is_empty()
                && self
                    .interfaces_at
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(3)))
        {
            self.interfaces = metrics::net::interfaces();
            self.interfaces_at = Some(now);
            // The SSID query is what makes Windows ask for location permission,
            // so it runs only when the user opted in and a detail surface is
            // open — never in the background.
            self.wifi = (self.wifi_details && self.details.network)
                .then(metrics::net::wifi)
                .flatten();
        }

        let counters = self.interfaces.iter().filter_map(|interface| {
            metrics::net::counters(interface).map(|(rx, tx)| {
                self.transfers.adapter(interface.luid, (rx, tx));
                (
                    interface.luid,
                    interface.name.clone(),
                    rx,
                    tx,
                    interface.link_speed_bps,
                    interface.wireless,
                )
            })
        });

        let mut sample = self.network.update(counters, elapsed);
        sample.wifi_details_enabled = self.wifi_details;
        sample.wifi = self
            .wifi
            .as_ref()
            .map(|wifi| statline_core::model::WifiSample {
                ssid: wifi.ssid.clone(),
                signal_percent: wifi.signal_percent,
            });
        sample
    }

    fn sample_system(
        &mut self,
        counters: Option<metrics::PerformanceCounters>,
    ) -> Option<SystemSample> {
        let counters = counters?;
        // SMBIOS is static hardware: read it on the first system sample, not
        // per tick. Safe mode keeps the optional firmware read switched off.
        if self.memory_modules.is_none() && !self.safe_mode {
            self.memory_modules = Some(
                metrics::smbios::modules()
                    .into_iter()
                    .map(|module| MemoryModuleInfo {
                        slot: module.slot,
                        bank: module.bank,
                        size_bytes: module.size_bytes,
                        speed_mts: module.speed_mts,
                        kind: module.kind,
                    })
                    .collect(),
            );
        }
        Some(SystemSample {
            uptime_secs: metrics::uptime_secs(),
            processes: counters.processes,
            threads: counters.threads,
            handles: counters.handles,
            os: self.os.clone(),
            computer: self.computer.clone(),
            memory_modules: self.memory_modules.clone().unwrap_or_default(),
        })
    }
}

fn sample_memory(counters: Option<metrics::PerformanceCounters>) -> Option<MemorySample> {
    let status = metrics::memory_status()?;
    let counters = counters?;
    let (swap_used, swap_total) = metrics::page_file_usage().unwrap_or((0, 0));

    Some(MemorySample {
        used_bytes: status.total_bytes.saturating_sub(status.available_bytes),
        total_bytes: status.total_bytes,
        commit_bytes: counters.commit_bytes,
        commit_limit_bytes: counters.commit_limit_bytes,
        cached_bytes: counters.cached_bytes,
        swap_used_bytes: swap_used,
        swap_total_bytes: swap_total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boost_query_stops_when_hidden_or_in_safe_mode() {
        let mut sampler = Sampler::new();
        assert!(sampler.cpu_performance.is_none());
        sampler.set_detail_surfaces(true);
        sampler.set_detail_surfaces(false);
        assert!(sampler.cpu_performance.is_none());
        sampler.set_detail_surfaces(true);
        sampler.set_safe_mode(true);
        assert!(sampler.cpu_performance.is_none());
        sampler.set_detail_surfaces(true);
        assert!(sampler.cpu_performance.is_none());
    }

    #[test]
    fn network_work_is_scoped_to_the_network_page() {
        let mut sampler = Sampler::new();
        sampler.set_details(DetailNeeds {
            visible: true,
            drives: true,
            ..Default::default()
        });
        let disk = sampler.sample();
        assert!(disk.processes.is_none() && disk.network_apps.is_none());
        assert!(sampler.cpu_performance.is_none());
        sampler.set_details(DetailNeeds {
            visible: true,
            network: true,
            ..Default::default()
        });
        let net = sampler.sample();
        assert!(net.processes.is_none_or(|table| table.top.is_empty()));
        sampler.set_details(DetailNeeds::default());
        let strip = sampler.sample();
        assert!(strip.processes.is_none() && strip.network_apps.is_none());
    }

    #[test]
    fn first_sample_has_no_cpu_percentage() {
        let mut sampler = Sampler::new();
        let snapshot = sampler.sample();
        let cpu = snapshot.cpu.expect("cpu sample");
        assert_eq!(cpu.total_percent, 0.0);
        assert!(cpu.per_core_percent.is_empty());
    }

    #[test]
    fn second_sample_reports_plausible_values() {
        let mut sampler = Sampler::new();
        let _ = sampler.sample();
        std::thread::sleep(std::time::Duration::from_millis(60));
        let snapshot = sampler.sample();

        let cpu = snapshot.cpu.expect("cpu sample");
        assert!((0.0..=100.0).contains(&cpu.total_percent));
        assert!(!cpu.per_core_percent.is_empty());
        assert!(
            cpu.per_core_percent
                .iter()
                .all(|p| (0.0..=100.0).contains(p))
        );

        let memory = snapshot.memory.expect("memory sample");
        assert!(memory.total_bytes > 0);
        assert!(memory.used_bytes <= memory.total_bytes);

        // A freshly imaged VM can report no network adapters for the first
        // seconds after boot; the field is optional for that reason.
        if let Some(network) = snapshot.network {
            assert!(network.rx_bytes_per_sec >= 0.0);
        }

        if let Some(disk) = snapshot.disk {
            assert!(disk.volumes.iter().all(|volume| volume.total_bytes > 0));
        }

        if let Some(gpu) = snapshot.gpu {
            assert!(
                gpu.utilization_percent
                    .is_none_or(|u| (0.0..=100.0).contains(&u))
            );
        }

        if let Some(battery) = snapshot.battery {
            assert!((0.0..=100.0).contains(&battery.percent));
        }

        let system = snapshot.system.expect("system sample");
        assert!(system.uptime_secs > 0);
        assert!(system.processes > 0);
    }
}
