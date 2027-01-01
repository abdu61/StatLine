//! The flyout panel: a compact summary that opens above the strip.

use crate::panel::Panel;
use statline_core::model::{ProcessEntry, Snapshot};
use statline_core::units::{
    TemperatureUnit, UnitSystem, format_bytes, format_cpu_speed, format_duration, format_frequency,
    format_percent, format_percent_precise, format_rate, format_rate_short, format_temperature_in,
};
use statline_render::{Align, Color, Palette, Surface, TextEngine, radius};

/// Sparklines, oldest first. Network rates are in bytes/s, others in percent.
#[derive(Debug, Default, Clone)]
pub struct History {
    pub cpu: Vec<f32>,
    pub memory: Vec<f32>,
    pub gpu: Vec<f32>,
    pub disk: Vec<f32>,
    pub download: Vec<f32>,
    pub upload: Vec<f32>,
}

impl History {
    /// Both taskbar activity bars and the Network graphs use this scale.
    pub fn network_peak(&self) -> f32 {
        self.download
            .iter()
            .chain(&self.upload)
            .copied()
            .filter(|rate| rate.is_finite())
            .fold(1.0, f32::max)
    }
}

/// The module a strip segment belongs to, used to focus the matching card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Battery,
    System,
}

impl Focus {
    /// Label used by the corresponding card, which is how the renderer finds it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Gpu => "GPU",
            Self::Disk => "Disk",
            Self::Network => "Network",
            Self::Battery => "Battery",
            Self::System => "System",
        }
    }
}

/// One card in the panel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub label: &'static str,
    pub value: String,
    pub detail: String,
    /// Sparkline samples, 0..=100; empty hides the chart.
    pub series: Vec<f32>,
    /// Current percentage used for the warning/critical colour.
    pub current: f32,
    /// Warning threshold (0 disables it).
    pub warn: f32,
    /// Critical threshold (0 disables it).
    pub critical: f32,
}

impl Row {
    /// Colour for the value, honouring the thresholds.
    pub fn value_color(&self, palette: &Palette) -> Color {
        palette.value_color(self.current, self.warn, self.critical)
    }

    /// Colour for the chart line: the accent normally, warning/critical as the
    /// value approaches the limit.
    pub fn chart_color(&self, palette: &Palette) -> Color {
        if self.critical > 0.0 && self.current >= self.critical {
            palette.critical
        } else if self.warn > 0.0 && self.current >= self.warn {
            palette.warning
        } else {
            palette.accent
        }
    }
}

/// One line of the process table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcessRow {
    pub name: String,
    pub threads: String,
    pub gpu: String,
    pub cpu: String,
    pub memory: String,
}

#[derive(Debug, Clone, Default)]
pub struct NetworkRow {
    pub name: String,
    pub connections: String,
    pub rates: Option<(String, String)>,
}

/// One line of per-module detail, e.g. a volume or an adapter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailRow {
    pub label: String,
    pub value: String,
}

/// One logical core in the CPU detail grid.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoreReadout {
    pub percent: f32,
    /// Current clock in MHz, when the platform reports it.
    pub mhz: Option<u32>,
}

/// Everything the panel shows.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub header: String,
    pub has_battery: bool,
    pub rows: Vec<Row>,
    /// Focused-module lines under the first card (volumes, adapters).
    pub detail_rows: Vec<DetailRow>,
    /// Per-core readouts; drawn as a labelled grid under the CPU card.
    pub cores: Vec<CoreReadout>,
    /// Busiest processes in the selected metric, already sorted.
    pub processes: Vec<ProcessRow>,
    pub network_apps: Vec<NetworkRow>,
    pub network_source: statline_core::model::NetworkSource,
    /// Download and upload share one vertical scale for direct comparison.
    pub traffic: Option<[Row; 2]>,
    pub process_heading: String,
    pub process_status: &'static str,
    /// Module the panel was opened from, highlighted and used to sort processes.
    pub focus: Option<Focus>,
}

/// Process rows the flyout shows (the companion shows more).
pub const PROCESS_ROWS: usize = 5;
const NETWORK_ROWS: usize = 3;
pub(crate) const WAITING: &str = "Waiting for process data…";

fn transfer_rows(rows: &mut Vec<DetailRow>, snapshot: &Snapshot, units: UnitSystem, network: bool) {
    let totals = snapshot.transfers;
    let (bytes, first, second) = if network {
        (totals.network, "Downloaded", "Uploaded")
    } else {
        (totals.disk, "Total read", "Total written")
    };
    if let Some((a, b)) = bytes {
        let [year, month, day] = totals.since;
        rows.push(DetailRow {
            label: "Tracking since".into(),
            value: if totals.saved {
                format!("{year:04}-{month:02}-{day:02}")
            } else {
                format!("{year:04}-{month:02}-{day:02} · Not saved")
            },
        });
        for (label, value) in [(first, a), (second, b)] {
            rows.push(DetailRow {
                label: label.into(),
                value: format_bytes(value, units),
            });
        }
    }
}

fn series(values: &[f32], latest: f32) -> Vec<f32> {
    let mut series = values.to_vec();
    if series.is_empty() {
        series.push(latest);
    }
    series
}

/// Build the panel contents from a snapshot plus the recorded history.
pub fn model(snapshot: &Snapshot, history: &History) -> Model {
    model_focused(snapshot, history, None, UnitSystem::Binary)
}

/// Build the panel with one module focused and explicit byte units.
///
/// Each page ranks the same candidate set by its own metric.
pub fn model_focused(
    snapshot: &Snapshot,
    history: &History,
    focus: Option<Focus>,
    units: UnitSystem,
) -> Model {
    model_with_units(snapshot, history, focus, units, TemperatureUnit::Celsius)
}

/// Build the panel with explicit byte and temperature units.
pub fn model_with_units(
    snapshot: &Snapshot,
    history: &History,
    focus: Option<Focus>,
    units: UnitSystem,
    temperature: TemperatureUnit,
) -> Model {
    let temp = |celsius: f32| format_temperature_in(celsius, temperature);
    let overview = focus.is_none();
    let mut traffic = None;
    let mut rows = Vec::new();
    let mut detail_rows = Vec::new();
    let mut cores = Vec::new();

    let header = match snapshot.system.as_ref() {
        Some(system) => format!(
            "Up {} · {} processes",
            format_duration(system.uptime_secs),
            system.processes
        ),
        None => String::from("StatLine"),
    };

    if let Some(cpu) = snapshot.cpu.as_ref() {
        if overview || focus == Some(Focus::Cpu) {
            let logical = cpu
                .topology
                .logical
                .max(cpu.per_core_percent.len())
                .max(cpu.per_core_mhz.len());
            let count = match cpu.topology.physical {
                Some(n) => format!("{n} cores · {logical} threads"),
                None if logical > 0 => format!("{logical} logical processors"),
                None => String::from("Reading processor information"),
            };
            let detail = match (focus, cpu.name.as_ref()) {
                (Some(Focus::Cpu), Some(name)) => name.clone(),
                _ => cpu.mhz.map_or_else(
                    || count.clone(),
                    |mhz| format!("{count} · {}", format_cpu_speed(mhz)),
                ),
            };
            rows.push(Row {
                label: "CPU",
                value: format_percent(cpu.total_percent),
                detail,
                series: series(&history.cpu, cpu.total_percent),
                current: cpu.total_percent,
                warn: 85.0,
                critical: 95.0,
            });
            if focus == Some(Focus::Cpu) {
                cores = cpu
                    .per_core_percent
                    .iter()
                    .enumerate()
                    .map(|(index, percent)| CoreReadout {
                        percent: *percent,
                        mhz: cpu.per_core_mhz.get(index).copied().filter(|mhz| *mhz > 0),
                    })
                    .collect();
                if cpu.topology.logical > 0 {
                    let layout = match cpu.topology.hybrid {
                        Some((fast, efficient))
                            if cpu
                                .name
                                .as_deref()
                                .is_some_and(|name| name.contains("Intel")) =>
                        {
                            format!("{fast}P + {efficient}E · {logical} threads")
                        }
                        _ => count,
                    };
                    detail_rows.push(DetailRow {
                        label: "Processors".into(),
                        value: layout,
                    });
                }
                if let Some(speed) = cpu.mhz.filter(|&mhz| mhz > 0) {
                    let mut value = format_cpu_speed(speed);
                    if let Some(base) = cpu.base_mhz.filter(|&base| base > 0) {
                        let boost = ((f64::from(speed) / f64::from(base) - 1.0) * 100.0).round();
                        // A nominal 2 GHz can be recorded as 1996 MHz in
                        // the registry. Avoid claiming a +0% boost.
                        if boost >= 1.0 {
                            value.push_str(&format!("  \u{00b7}  +{boost:.0}% boost"));
                        }
                    }
                    detail_rows.push(DetailRow {
                        label: String::from("Speed"),
                        value,
                    });
                }
                if let Some(base) = cpu.base_mhz.filter(|&base| base > 0) {
                    detail_rows.push(DetailRow {
                        label: String::from("Base clock"),
                        value: format_cpu_speed(base),
                    });
                }
                detail_rows.push(DetailRow {
                    label: String::from("Averages"),
                    value: format!(
                        "1m {}  \u{00b7}  5m {}  \u{00b7}  15m {}",
                        format_percent(cpu.average_1m_percent),
                        format_percent(cpu.average_5m_percent),
                        format_percent(cpu.average_15m_percent)
                    ),
                });
            }
        }
    }

    if let Some(memory) = snapshot.memory.as_ref() {
        if overview || focus == Some(Focus::Memory) {
            let detail = format!(
                "{} of {} \u{00b7} commit {}",
                format_bytes(memory.used_bytes, units),
                format_bytes(memory.total_bytes, units),
                format_bytes(memory.commit_bytes, units)
            );
            rows.push(Row {
                label: "Memory",
                value: format_percent(memory.percent()),
                detail,
                series: series(&history.memory, memory.percent()),
                current: memory.percent(),
                warn: 85.0,
                critical: 95.0,
            });

            if focus == Some(Focus::Memory) {
                detail_rows.push(DetailRow {
                    label: String::from("Available"),
                    value: format_bytes(
                        memory.total_bytes.saturating_sub(memory.used_bytes),
                        units,
                    ),
                });
                if memory.commit_limit_bytes > 0 {
                    let percent = (memory.commit_bytes as f64 / memory.commit_limit_bytes as f64
                        * 100.0)
                        .clamp(0.0, 100.0);
                    detail_rows.push(DetailRow {
                        label: String::from("Commit"),
                        value: format!(
                            "{} / {} ({percent:.0}%)",
                            format_bytes(memory.commit_bytes, units),
                            format_bytes(memory.commit_limit_bytes, units)
                        ),
                    });
                }
                if memory.swap_total_bytes > 0 {
                    let percent = (memory.swap_used_bytes as f64 / memory.swap_total_bytes as f64
                        * 100.0)
                        .clamp(0.0, 100.0);
                    detail_rows.push(DetailRow {
                        label: String::from("Swap"),
                        value: format!(
                            "{} / {} ({percent:.0}%)",
                            format_bytes(memory.swap_used_bytes, units),
                            format_bytes(memory.swap_total_bytes, units)
                        ),
                    });
                }
                if memory.cached_bytes > 0 {
                    detail_rows.push(DetailRow {
                        label: String::from("Cached"),
                        value: format_bytes(memory.cached_bytes, units),
                    });
                }
            }
        }
    }

    if let Some(gpu) = snapshot.gpu.as_ref() {
        if overview || focus == Some(Focus::Gpu) {
            let multi = gpu.adapters.len() > 1;
            let mut detail = if gpu.vram_total_bytes > 0 {
                format!(
                    "VRAM {} of {}",
                    format_bytes(gpu.vram_used_bytes, units),
                    format_bytes(gpu.vram_total_bytes, units)
                )
            } else {
                String::from("VRAM unavailable")
            };
            let mut sensors = Vec::new();
            if let Some(c) = gpu.temperature_c {
                sensors.push(temp(c));
            }
            if let Some(w) = gpu.power_w {
                sensors.push(format!("{w:.0} W"));
            }
            if multi {
                detail = format!("{} GPUs · {detail}", gpu.adapters.len());
            } else if !sensors.is_empty() {
                detail.push_str(" · ");
                detail.push_str(&sensors.join(" · "));
            }
            rows.push(Row {
                label: "GPU",
                value: gpu
                    .utilization_percent
                    .map(format_percent)
                    .unwrap_or_else(|| "—".into()),
                detail,
                series: gpu
                    .utilization_percent
                    .map(|u| series(&history.gpu, u))
                    .unwrap_or_default(),
                current: gpu.utilization_percent.unwrap_or_default(),
                warn: 90.0,
                critical: 98.0,
            });
            if focus == Some(Focus::Gpu) {
                if multi {
                    for a in &gpu.adapters {
                        detail_rows.push(DetailRow {
                            label: a
                                .utilization_percent
                                .map(format_percent)
                                .unwrap_or_else(|| "—".into()),
                            value: a.name.clone(),
                        });
                    }
                }
                if let Some(name) = gpu.name.as_ref() {
                    detail_rows.push(DetailRow {
                        label: if multi {
                            "Sensors".into()
                        } else {
                            "Adapter".into()
                        },
                        value: name.clone(),
                    });
                }
                if let Some(fan) = gpu.fan_percent {
                    sensors.push(format!("{fan:.0}% fan"));
                } else if let Some(rpm) = gpu.fan_rpm {
                    sensors.push(format!("{rpm} RPM"));
                }
                if multi && !sensors.is_empty() {
                    detail_rows.push(DetailRow {
                        label: "Readings".into(),
                        value: sensors.join(" · "),
                    });
                } else if let Some(fan) = gpu.fan_percent {
                    detail_rows.push(DetailRow {
                        label: "Fan".into(),
                        value: format!("{fan:.0}%"),
                    });
                } else if let Some(rpm) = gpu.fan_rpm {
                    detail_rows.push(DetailRow {
                        label: "Fan".into(),
                        value: format!("{rpm} RPM"),
                    });
                }
                let mut clocks = Vec::new();
                if let Some(core) = gpu.core_mhz {
                    clocks.push(format!("{} core", format_frequency(core)));
                }
                if let Some(memory) = gpu.memory_mhz {
                    clocks.push(format!("{} memory", format_frequency(memory)));
                }
                if !clocks.is_empty() {
                    detail_rows.push(DetailRow {
                        label: String::from("Clocks"),
                        value: clocks.join(" \u{00b7} "),
                    });
                }
            }
        }
    }

    if let Some(disk) = snapshot.disk.as_ref() {
        if overview || focus == Some(Focus::Disk) {
            let detail = match disk.volumes.first() {
                Some(volume) => {
                    let temperature = volume
                        .temperature_c
                        .map(|celsius| format!(" \u{00b7} {}", temp(celsius)))
                        .unwrap_or_default();
                    format!(
                        "{} free of {}{temperature}",
                        format_bytes(volume.free_bytes, units),
                        format_bytes(volume.total_bytes, units)
                    )
                }
                None => String::from("no volumes"),
            };
            rows.push(Row {
                label: "Disk",
                value: format_percent(disk.busy_percent),
                detail,
                series: series(&history.disk, disk.busy_percent),
                current: disk.busy_percent,
                warn: 90.0,
                critical: 98.0,
            });

            if focus == Some(Focus::Disk) {
                detail_rows.push(DetailRow {
                    label: String::from("Read / write"),
                    value: format!(
                        "{}  \u{00b7}  {}",
                        format_rate(disk.read_bytes_per_sec, units),
                        format_rate(disk.write_bytes_per_sec, units)
                    ),
                });
                transfer_rows(&mut detail_rows, snapshot, units, false);
                for activity in &disk.disks {
                    detail_rows.push(DetailRow {
                        label: format!("Disk {}", activity.name),
                        value: format!(
                            "\u{2193} {}  \u{2191} {}  \u{00b7}  {}",
                            format_rate(activity.read_bytes_per_sec, units),
                            format_rate(activity.write_bytes_per_sec, units),
                            format_percent(activity.busy_percent)
                        ),
                    });
                }
                for drive in &disk.physical {
                    let mut value = format!("{} {}", drive.bus, drive.model);
                    if drive.size_bytes > 0 {
                        value.push_str(&format!(
                            "  \u{00b7}  {}",
                            format_bytes(drive.size_bytes, units)
                        ));
                    }
                    detail_rows.push(DetailRow {
                        label: format!("Drive {}", drive.number),
                        value: value.trim().to_string(),
                    });
                }
                for volume in &disk.volumes {
                    let label = if volume.label.is_empty() {
                        volume.mount.clone()
                    } else {
                        format!("{} {}", volume.mount, volume.label)
                    };
                    let temperature = volume
                        .temperature_c
                        .map(|celsius| format!(" \u{00b7} {}", temp(celsius)))
                        .unwrap_or_default();
                    detail_rows.push(DetailRow {
                        label,
                        value: format!(
                            "{} used of {}{temperature}",
                            format_bytes(volume.used_bytes(), units),
                            format_bytes(volume.total_bytes, units)
                        ),
                    });
                }
            }
        }
    }

    if let Some(network) = snapshot.network.as_ref() {
        if overview || focus == Some(Focus::Network) {
            rows.push(Row {
                label: "Network",
                value: format!(
                    "\u{2193} {}  \u{2191} {}",
                    format_rate_short(network.rx_bytes_per_sec, units),
                    format_rate_short(network.tx_bytes_per_sec, units)
                ),
                detail: match network.adapters.first() {
                    Some(_) if !overview => String::from("Download  /  Upload"),
                    Some(adapter) => {
                        let link = format_link_speed(adapter.link_speed_bps);
                        if link.is_empty() {
                            adapter.name.clone()
                        } else {
                            format!("{} \u{00b7} {link}", adapter.name)
                        }
                    }
                    None => String::from("No active network adapters"),
                },
                ..Row::default()
            });

            if focus == Some(Focus::Network) {
                if !network.adapters.is_empty() {
                    let peak = history.network_peak();
                    let trend = |label, rate, values: &[f32]| Row {
                        label,
                        value: format_rate_short(rate, units),
                        series: values.iter().map(|value| value / peak * 100.0).collect(),
                        ..Default::default()
                    };
                    traffic = Some([
                        trend("↓ Download", network.rx_bytes_per_sec, &history.download),
                        trend("↑ Upload", network.tx_bytes_per_sec, &history.upload),
                    ]);
                }
                transfer_rows(&mut detail_rows, snapshot, units, true);
                for adapter in &network.adapters {
                    let link = format_link_speed(adapter.link_speed_bps);
                    let label = if link.is_empty() {
                        adapter.name.clone()
                    } else {
                        format!("{} \u{00b7} {link}", adapter.name)
                    };
                    detail_rows.push(DetailRow {
                        label,
                        value: format!(
                            "\u{2193} {}  \u{2191} {}",
                            format_rate_short(adapter.rx_bytes_per_sec, units),
                            format_rate_short(adapter.tx_bytes_per_sec, units)
                        ),
                    });
                }
                // On first open the strip sample predates the opt-in WLAN query.
                // Keep the app table in place while the result arrives.
                if network.wifi_details_enabled && network.adapters.iter().any(|a| a.wireless) {
                    detail_rows.push(DetailRow {
                        label: String::from("SSID"),
                        value: network.wifi.as_ref().map_or_else(
                            || String::from("—"),
                            |wifi| {
                                format!("{} \u{00b7} {}% signal", wifi.ssid, wifi.signal_percent)
                            },
                        ),
                    });
                }
                detail_rows.push(DetailRow {
                    label: String::from("Session"),
                    value: format!(
                        "\u{2193} {}  \u{2191} {}",
                        format_bytes(network.session_rx_bytes, units),
                        format_bytes(network.session_tx_bytes, units)
                    ),
                });
            }
        }
    }

    if let Some(battery) = snapshot
        .battery
        .as_ref()
        .filter(|_| overview || focus == Some(Focus::Battery))
    {
        let mut detail = match battery.seconds_left {
            Some(seconds) => format!(
                "{} remaining{}",
                format_duration(seconds as u64),
                if battery.on_ac { " (charging)" } else { "" }
            ),
            None => String::from(if battery.on_ac { "on AC" } else { "on battery" }),
        };
        if let Some(health) = battery.health_percent() {
            detail.push_str(&format!(" \u{00b7} {} health", format_percent(health)));
        }
        if let Some(celsius) = battery.temperature_c {
            detail.push_str(&format!(" \u{00b7} {}", temp(celsius)));
        }
        if let Some(cycles) = battery.cycle_count {
            detail.push_str(&format!(" \u{00b7} {cycles} cycles"));
        }
        rows.push(Row {
            label: "Battery",
            value: format_percent(battery.percent),
            detail,
            series: Vec::new(),
            ..Row::default()
        });
    }

    if (overview || focus == Some(Focus::System))
        && (snapshot.thermal.is_some() || snapshot.system.is_some())
    {
        let detail = match snapshot.system.as_ref() {
            Some(system) if snapshot.thermal.is_none() => format!(
                "Uptime · {} threads · {} handles",
                system.threads, system.handles
            ),
            Some(system) => format!(
                "Up {} \u{00b7} {} threads \u{00b7} {} handles",
                format_duration(system.uptime_secs),
                system.threads,
                system.handles
            ),
            None => String::from("ACPI thermal zone"),
        };
        rows.push(Row {
            label: "System",
            value: snapshot
                .thermal
                .as_ref()
                .map(|t| temp(t.system_c))
                .or_else(|| {
                    snapshot
                        .system
                        .as_ref()
                        .map(|s| format_duration(s.uptime_secs))
                })
                .unwrap_or_default(),
            detail,
            series: Vec::new(),
            ..Row::default()
        });
    }

    if focus == Some(Focus::Battery) {
        if let Some(battery) = snapshot.battery.as_ref() {
            if let Some(seconds) = battery.seconds_left {
                detail_rows.push(DetailRow {
                    label: String::from("Time left"),
                    value: format_duration(seconds as u64),
                });
            }
            if let Some(rate) = battery.rate_mw {
                let value = if rate.unsigned_abs() >= 1000 {
                    format!("{:.1} W", rate as f32 / 1000.0)
                } else {
                    format!("{rate} mW")
                };
                detail_rows.push(DetailRow {
                    label: String::from("Rate"),
                    value,
                });
            }
            if let (Some(design), Some(full)) = (battery.designed_mwh, battery.full_mwh) {
                detail_rows.push(DetailRow {
                    label: String::from("Capacity"),
                    value: format!("{full} / {design} mWh"),
                });
            }
        }
    }

    if focus == Some(Focus::System) {
        if let Some(system) = snapshot.system.as_ref() {
            if let Some(os) = system.os.as_ref() {
                detail_rows.push(DetailRow {
                    label: String::from("OS"),
                    value: os.clone(),
                });
            }
            if let Some(computer) = system.computer.as_ref() {
                detail_rows.push(DetailRow {
                    label: String::from("Computer"),
                    value: computer.clone(),
                });
            }
            detail_rows.push(DetailRow {
                label: String::from("Processes"),
                value: system.processes.to_string(),
            });
            for module in &system.memory_modules {
                let kind = if module.kind.is_empty() {
                    String::from("RAM")
                } else {
                    module.kind.clone()
                };
                // Firmware often repeats the device locator per module, so the
                // bank/channel is what actually distinguishes two SODIMMs.
                let mut value = format!("{} {}", format_bytes(module.size_bytes, units), kind);
                // Cloud VMs and some firmware omit the speed field entirely;
                // printing "0 MT/s" would look like a fault rather than a gap.
                if module.speed_mts > 0 {
                    value.push_str(&format!("  \u{00b7}  {} MT/s", module.speed_mts));
                }
                if !module.bank.is_empty() {
                    value.push_str("  \u{00b7}  ");
                    value.push_str(&module.bank);
                }
                detail_rows.push(DetailRow {
                    label: module.slot.clone(),
                    value,
                });
            }
        }
    }

    let network_apps = if focus == Some(Focus::Network) {
        snapshot
            .network_apps
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|app| NetworkRow {
                name: app.name.clone(),
                connections: app.connections.to_string(),
                rates: app.rates.map(|(down, up)| {
                    (format_rate_short(down, units), format_rate_short(up, units))
                }),
            })
            .collect()
    } else {
        Vec::new()
    };
    use statline_core::model::NetworkSource;
    // The first frame normally comes from a strip-only sample. Keep the
    // speed columns in place until Windows reports a connection fallback.
    let network_source = if focus == Some(Focus::Network)
        && snapshot.network_apps.is_none()
        && snapshot.processes.is_none()
        && snapshot.network_source == NetworkSource::Connections
    {
        NetworkSource::Measuring
    } else {
        snapshot.network_source
    };
    let process_status = match (&snapshot.processes, focus) {
        (_, Some(Focus::Network)) if network_source == NetworkSource::Measuring => {
            "Measuring app speeds…"
        }
        (_, Some(Focus::Network)) if network_source == NetworkSource::Sockets => {
            "No recent app traffic"
        }
        (_, Some(Focus::Network)) if snapshot.network_apps.is_some() => "No connected apps",
        (Some(_), Some(Focus::Network)) => "App activity unavailable",
        (_, Some(Focus::Gpu)) if snapshot.gpu.is_none() => unavailable(focus),
        (None, _) => WAITING,
        (Some(_), Some(Focus::Gpu)) => "No GPU activity reported",
        _ => "No process data available",
    };
    let process_heading = match (focus, snapshot.processes.as_ref()) {
        (Some(Focus::Network), _) if network_source != NetworkSource::Connections => {
            String::from("App speeds")
        }
        (Some(Focus::Network), _) => String::from("Connected apps"),
        (None | Some(Focus::Cpu), Some(sample)) if !sample.top.is_empty() => {
            match sample.cpu_interval {
                Some(interval) => format!("Top processes · {:.0} s avg", interval.as_secs_f32()),
                None => String::from("Measuring CPU…"),
            }
        }
        _ => String::from("Top processes"),
    };
    let processes = match focus {
        Some(Focus::Disk) | Some(Focus::Network) | Some(Focus::Battery) | Some(Focus::System) => {
            Vec::new()
        }
        _ => snapshot
            .processes
            .as_ref()
            .map(|sample| {
                let mut entries: Vec<&ProcessEntry> = sample.top.iter().collect();
                match focus {
                    Some(Focus::Memory) => entries.sort_by(|a, b| {
                        b.working_set_bytes.cmp(&a.working_set_bytes).then_with(|| {
                            b.cpu_percent
                                .unwrap_or(0.0)
                                .total_cmp(&a.cpu_percent.unwrap_or(0.0))
                        })
                    }),
                    Some(Focus::Gpu) => {
                        entries.retain(|entry| entry.gpu_percent.unwrap_or(0.0) > 0.0);
                        entries.sort_by(|a, b| {
                            b.gpu_percent
                                .unwrap_or(0.0)
                                .total_cmp(&a.gpu_percent.unwrap_or(0.0))
                        });
                    }
                    _ => entries.sort_by(|a, b| {
                        b.cpu_percent
                            .unwrap_or(-1.0)
                            .total_cmp(&a.cpu_percent.unwrap_or(-1.0))
                            .then_with(|| b.working_set_bytes.cmp(&a.working_set_bytes))
                    }),
                }
                entries
                    .into_iter()
                    .take(12)
                    .map(|entry| ProcessRow {
                        // Grouped rows say how many processes they cover, so a
                        // summed 12 % is not mistaken for one runaway process.
                        name: if entry.instances > 1 {
                            format!("{} ({})", entry.name, entry.instances)
                        } else {
                            entry.name.clone()
                        },
                        threads: entry.threads.to_string(),
                        cpu: entry
                            .cpu_percent
                            .map(format_percent_precise)
                            .unwrap_or_else(|| String::from("—")),
                        gpu: entry
                            .gpu_percent
                            .map(format_percent_precise)
                            .unwrap_or_else(|| String::from("—")),
                        memory: format_bytes(entry.working_set_bytes, units),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    };

    Model {
        header,
        has_battery: snapshot.battery.is_some(),
        rows,
        detail_rows,
        cores,
        processes,
        network_apps,
        network_source,
        traffic,
        process_status,
        process_heading,
        focus,
    }
}

fn format_link_speed(bits_per_second: u64) -> String {
    if bits_per_second == 0 {
        return String::new();
    }
    let gbps = bits_per_second as f64 / 1_000_000_000.0;
    if gbps >= 1.0 {
        format!("{gbps:.1} Gbps")
    } else {
        format!("{:.0} Mbps", bits_per_second as f64 / 1_000_000.0)
    }
}

/// The flyout stays within one screen, even on machines with hundreds of CPUs.
const WIDTH: f32 = 360.0;
const PAD: f32 = 12.0;
const TOP: f32 = 46.0;
const DASHBOARD_BUTTON: crate::panel::Rect = (WIDTH - PAD - 94.0, 8.0, 94.0, 30.0);
const SUMMARY_ROW: f32 = 42.0;
const DETAIL: f32 = 22.0;
const MAX_HEIGHT: f32 = 520.0;

impl Model {
    /// Sizing and painting must agree even between the first sample and
    /// bursts of traffic. The dashboard can show more rows as it grows.
    pub(crate) fn table_rows(&self, limit: usize, compact: bool) -> usize {
        if self.focus == Some(Focus::Network) {
            return if compact {
                limit.min(NETWORK_ROWS)
            } else {
                limit
            };
        }
        if compact && self.processes.is_empty() && self.process_status == WAITING {
            return limit;
        }
        self.processes.len().min(limit).max(1)
    }

    pub(crate) fn table_len(&self) -> usize {
        if self.focus == Some(Focus::Network) {
            self.network_apps.len()
        } else {
            self.processes.len()
        }
    }

    pub(crate) fn has_process_table(&self) -> bool {
        matches!(
            self.focus,
            None | Some(Focus::Cpu | Focus::Memory | Focus::Gpu | Focus::Network)
        )
    }

    pub(crate) fn primary(&self) -> Option<&Row> {
        let focus = self.focus?;
        self.rows.iter().find(|row| row.label == focus.label())
    }

    fn core_height(&self) -> f32 {
        match self.cores.len() {
            0 => 0.0,
            n if n <= 8 => n.div_ceil(2) as f32 * 27.0,
            _ => 56.0,
        }
    }

    fn detail_limit(&self) -> usize {
        self.detail_rows
            .len()
            .min(if self.focus == Some(Focus::Network) {
                8
            } else if self.has_process_table() {
                5
            } else {
                14
            })
    }

    fn content_height(&self) -> f32 {
        if self.focus.is_none() {
            return self.rows.len().max(1) as f32 * SUMMARY_ROW + 10.0;
        }
        74.0 + self.core_height() + self.detail_limit() as f32 * DETAIL
    }

    fn process_limit(&self) -> usize {
        let room = MAX_HEIGHT - TOP - self.content_height() - PAD - 10.0 - 37.0;
        ((room / 23.0).floor() as usize).clamp(1, PROCESS_ROWS)
    }
}

pub fn width(scale: f32) -> f32 {
    WIDTH * scale
}

/// Test physical client coordinates against the painted header shortcut.
/// Placement can shrink a flyout below the monitor's normal DPI scale.
pub fn dashboard_hit(x: f32, y: f32, scale: f32) -> bool {
    let (left, top, width, height) = DASHBOARD_BUTTON;
    (left * scale..(left + width) * scale).contains(&x)
        && (top * scale..(top + height) * scale).contains(&y)
}

pub fn height(model: &Model, scale: f32) -> f32 {
    let table = if model.has_process_table() {
        let n = model.table_rows(model.process_limit(), true);
        10.0 + 37.0 + 23.0 * n as f32
    } else {
        0.0
    };
    (TOP + model.content_height() + table + PAD) * scale
}

pub(crate) fn unavailable(focus: Option<Focus>) -> &'static str {
    match focus {
        Some(Focus::Battery) => "No battery detected",
        Some(Focus::Gpu) => "GPU counters unavailable",
        Some(Focus::Network) => "No active network adapters",
        Some(Focus::Disk) => "Disk counters unavailable",
        _ => "Waiting for system readings…",
    }
}

fn summary(ui: &mut Panel<'_>, model: &Model) {
    let p = ui.palette;
    let w = WIDTH - 2.0 * PAD;
    ui.card((PAD, TOP, w, model.content_height()));
    if model.rows.is_empty() {
        ui.label(
            unavailable(None),
            (24.0, TOP + 17.0, w - 24.0),
            12.0,
            false,
            Align::Left,
            p.text_muted,
        );
    }
    for (i, row) in model.rows.iter().enumerate() {
        let y = TOP + 5.0 + i as f32 * SUMMARY_ROW;
        if i > 0 {
            ui.rule(24.0, y, w - 24.0);
        }
        ui.label(
            row.label,
            (24.0, y + 3.0, 80.0),
            13.0,
            true,
            Align::Left,
            p.text_primary,
        );
        ui.chart(row, (112.0, y + 4.0, 122.0, 14.0));
        ui.label(
            &row.value,
            (106.0, y + 1.0, w - 106.0),
            15.0,
            true,
            Align::Right,
            row.value_color(p),
        );
        ui.label(
            &row.detail,
            (24.0, y + 21.0, w - 24.0),
            11.0,
            false,
            Align::Left,
            p.text_muted,
        );
    }
}

fn focused(ui: &mut Panel<'_>, model: &Model) {
    let p = ui.palette;
    let w = WIDTH - 2.0 * PAD;
    let inner = w - 24.0;
    ui.card((PAD, TOP, w, model.content_height()));
    if let Some(row) = model.primary() {
        let size = if row.label == "Network" { 19.0 } else { 25.0 };
        let value_width = if row.series.is_empty() { inner } else { 105.0 };
        ui.label(
            &row.value,
            (24.0, TOP + 6.0, value_width),
            size,
            true,
            Align::Left,
            row.value_color(p),
        );
        ui.chart(row, (136.0, TOP + 12.0, inner - 112.0, 26.0));
        ui.label(
            &row.detail,
            (24.0, TOP + 44.0, inner),
            11.5,
            false,
            Align::Left,
            p.text_muted,
        );
    } else {
        ui.label(
            unavailable(model.focus),
            (24.0, TOP + 26.0, inner),
            13.0,
            false,
            Align::Left,
            p.text_muted,
        );
    }
    let y = TOP + 68.0;
    ui.cores(&model.cores, (24.0, y, inner, model.core_height()), 2);
    ui.details(
        &model.detail_rows,
        (24.0, y + model.core_height(), inner),
        DETAIL,
        model.detail_limit(),
    );
}

/// The layered HWND needs transparent corners. Mica mode uses a translucent
/// tint here, with opaque cards so busy backgrounds cannot obscure readings.
pub fn render(
    surface: &mut Surface,
    text: &mut TextEngine,
    palette: &Palette,
    model: &Model,
    scale: f32,
    mica: bool,
) -> (f32, f32) {
    let p = palette;
    let h = height(model, 1.0);
    surface.begin(Color::transparent());
    let mut ui = Panel {
        surface,
        text,
        palette,
        scale,
    };
    let panel = (0.5, 0.5, WIDTH - 1.0, h - 1.0);
    ui.fill(
        panel,
        radius::PANEL,
        if mica {
            p.surface.with_alpha(224)
        } else {
            p.surface
        },
    );
    ui.outline(panel, radius::PANEL, 1.0, p.text_primary.scaled_alpha(0.2));
    let heading = model.focus.map(Focus::label).unwrap_or("StatLine");
    let (left, top, width, height) = DASHBOARD_BUTTON;
    ui.label(
        heading,
        (17.0, 10.0, 78.0),
        17.0,
        true,
        Align::Left,
        p.text_primary,
    );
    ui.label(
        &model.header,
        (98.0, 15.0, left - 108.0),
        11.0,
        false,
        Align::Right,
        p.text_muted,
    );
    ui.fill(DASHBOARD_BUTTON, 8.0, p.accent_for(0.10));
    ui.label(
        "Dashboard",
        (left + 9.0, top + 6.0, width - 33.0),
        11.5,
        true,
        Align::Left,
        p.accent,
    );
    // Draw the launch arrow explicitly so it scales with the text on every DPI.
    let x = left + width - 15.0;
    let y = top + height / 2.0;
    ui.line(&[(x - 4.5, y + 4.5), (x + 4.0, y - 4.0)], 1.5, p.accent);
    ui.line(
        &[(x - 3.0, y - 4.0), (x + 4.0, y - 4.0), (x + 4.0, y + 3.0)],
        1.5,
        p.accent,
    );
    if model.focus.is_none() {
        summary(&mut ui, model);
    } else {
        focused(&mut ui, model);
    }
    if model.has_process_table() {
        ui.processes(
            model,
            (PAD, TOP + model.content_height() + 10.0, WIDTH - PAD * 2.0),
            model.process_limit(),
            true,
        );
    }
    surface.end();
    (WIDTH * scale, h * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use statline_core::model::{
        BatterySample, CpuSample, MemorySample, ProcessEntry, ProcessSample,
    };

    fn snapshot() -> Snapshot {
        Snapshot {
            cpu: Some(CpuSample {
                total_percent: 23.0,
                per_core_percent: vec![10.0, 20.0],
                per_core_mhz: vec![3000, 2000],
                mhz: Some(2400),
                ..CpuSample::default()
            }),
            memory: Some(MemorySample {
                used_bytes: 8,
                total_bytes: 16,
                commit_bytes: 9,
                commit_limit_bytes: 20,
                cached_bytes: 3,
                ..MemorySample::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn dashboard_shortcut_keeps_the_header_height_and_uses_the_painted_scale() {
        let (x, y, w, h) = DASHBOARD_BUTTON;
        for scale in [0.65, 1.0, 1.25, 1.5, 2.0] {
            assert!(dashboard_hit(x * scale, y * scale, scale));
            assert!(dashboard_hit(
                (x + w - 1.0) * scale,
                (y + h - 1.0) * scale,
                scale
            ));
            assert!(!dashboard_hit((x + w) * scale, y * scale, scale));
            assert!(!dashboard_hit(x * scale, (y + h) * scale, scale));
            assert!(!dashboard_hit((x - 1.0) * scale, y * scale, scale));
            assert!(!dashboard_hit(x * scale, (y - 1.0) * scale, scale));
            assert!(!dashboard_hit(x * scale, TOP * scale, scale));
        }
    }

    #[test]
    fn builds_rows_for_present_modules_only() {
        let model = model(&snapshot(), &History::default());
        let labels: Vec<&str> = model.rows.iter().map(|row| row.label).collect();
        assert_eq!(labels, vec!["CPU", "Memory"]);
        assert_eq!(model.rows[0].value, "23%");
        assert_eq!(model.rows[1].value, "50%");
    }

    #[test]
    fn history_feeds_the_series() {
        let history = History {
            cpu: vec![10.0, 20.0, 30.0],
            ..Default::default()
        };
        let model = model(&snapshot(), &history);
        assert_eq!(model.rows[0].series, vec![10.0, 20.0, 30.0]);
    }

    #[test]
    fn layered_corners_remain_clear_in_both_material_modes() {
        let model = model(&snapshot(), &History::default());
        let mut renderer = statline_render::Renderer::new().expect("Direct2D");
        let mut canvas = renderer
            .surface(width(1.0) as u32, height(&model, 1.0) as u32)
            .expect("flyout canvas");
        let p = Palette::dark(Color::rgb(100, 190, 255));
        for mica in [false, true] {
            render(&mut canvas, &mut renderer.text, &p, &model, 1.0, mica);
            let pixels = canvas.pixels_rgba();
            let w = canvas.width() as usize;
            let h = canvas.height() as usize;
            for i in [0, w - 1, w * (h - 1), w * h - 1] {
                assert_eq!(pixels[i * 4 + 3], 0);
            }
            assert_eq!(
                pixels[(6 * w + w / 2) * 4 + 3],
                if mica { 224 } else { 255 }
            );
        }
    }

    #[test]
    fn missing_history_falls_back_to_the_current_value() {
        let model = model(&snapshot(), &History::default());
        assert_eq!(model.rows[0].series, vec![23.0]);
    }

    #[test]
    fn height_grows_with_rows() {
        let model = model(&snapshot(), &History::default());
        assert!(height(&model, 1.0) > 2.0 * 46.0);
        assert!(height(&Model::default(), 1.0) > 0.0);
    }

    #[test]
    fn process_rows_are_formatted_from_the_snapshot() {
        let mut snapshot = snapshot();
        snapshot.processes = Some(ProcessSample {
            cpu_interval: None,
            total: 240,
            top: vec![ProcessEntry {
                pid: 42,
                name: String::from("code.exe"),
                threads: 4,
                instances: 1,
                cpu_percent: Some(4.2),
                gpu_percent: None,
                working_set_bytes: 640 * 1024 * 1024,
            }],
        });

        let model = model(&snapshot, &History::default());
        assert_eq!(model.processes.len(), 1);
        assert_eq!(model.processes[0].name, "code.exe");
        assert_eq!(model.processes[0].cpu, "4.2%");
        assert_eq!(model.processes[0].memory, "640 MiB");
    }

    #[test]
    fn process_without_a_baseline_shows_a_dash() {
        let mut snapshot = snapshot();
        snapshot.processes = Some(ProcessSample {
            cpu_interval: None,
            total: 1,
            top: vec![ProcessEntry {
                pid: 7,
                name: String::from("new.exe"),
                threads: 4,
                instances: 1,
                cpu_percent: None,
                gpu_percent: None,
                working_set_bytes: 1024,
            }],
        });

        let model = model(&snapshot, &History::default());
        assert_eq!(model.processes[0].cpu, "\u{2014}");
    }

    #[test]
    fn memory_focus_sorts_processes_by_working_set() {
        let mut snapshot = snapshot();
        snapshot.processes = Some(ProcessSample {
            cpu_interval: None,
            total: 2,
            top: vec![
                ProcessEntry {
                    pid: 1,
                    name: String::from("cpu.exe"),
                    threads: 4,
                    instances: 1,
                    cpu_percent: Some(50.0),
                    gpu_percent: None,
                    working_set_bytes: 10,
                },
                ProcessEntry {
                    pid: 2,
                    name: String::from("memory.exe"),
                    threads: 4,
                    instances: 1,
                    cpu_percent: Some(1.0),
                    gpu_percent: None,
                    working_set_bytes: 1_000,
                },
            ],
        });

        let busiest = model_focused(&snapshot, &History::default(), None, UnitSystem::Binary);
        assert_eq!(busiest.processes[0].name, "cpu.exe");
        assert_eq!(busiest.focus, None);

        let largest = model_focused(
            &snapshot,
            &History::default(),
            Some(Focus::Memory),
            UnitSystem::Binary,
        );
        assert_eq!(largest.processes[0].name, "memory.exe");
        assert_eq!(largest.focus, Some(Focus::Memory));
    }

    #[test]
    fn thermal_zone_adds_a_system_row() {
        let mut snapshot = snapshot();
        snapshot.thermal = Some(statline_core::model::ThermalSample { system_c: 54.0 });
        snapshot.system = Some(statline_core::model::SystemSample {
            uptime_secs: 3_600,
            processes: 240,
            threads: 3_000,
            handles: 90_000,
            ..Default::default()
        });

        let model = model(&snapshot, &History::default());
        let system = model
            .rows
            .iter()
            .find(|row| row.label == "System")
            .expect("system row");
        assert_eq!(system.value, "54 °C");
        assert!(system.detail.contains("1h"), "detail: {}", system.detail);
    }

    #[test]
    fn battery_health_and_temperature_are_shown() {
        let mut snapshot = snapshot();
        snapshot.battery = Some(BatterySample {
            percent: 98.0,
            on_ac: true,
            designed_mwh: Some(50_000),
            full_mwh: Some(46_000),
            temperature_c: Some(31.0),
            ..Default::default()
        });

        let model = model(&snapshot, &History::default());
        let battery = model
            .rows
            .iter()
            .find(|row| row.label == "Battery")
            .expect("battery row");
        assert_eq!(battery.value, "98%");
        assert!(
            battery.detail.contains("92% health"),
            "detail: {}",
            battery.detail
        );
        assert!(
            battery.detail.contains("31 °C"),
            "detail: {}",
            battery.detail
        );
    }

    #[test]
    fn desktop_status_uses_system_without_an_empty_battery_card() {
        let mut snapshot = snapshot();
        snapshot.thermal = Some(statline_core::model::ThermalSample { system_c: 60.0 });
        for focus in [None, Some(Focus::Cpu), Some(Focus::System)] {
            let model = model_focused(&snapshot, &History::default(), focus, UnitSystem::Binary);
            assert!(!model.has_battery);
            assert!(model.rows.iter().all(|row| row.label != "Battery"));
            assert_eq!(
                model.rows.iter().any(|row| row.label == "System"),
                focus != Some(Focus::Cpu)
            );
        }
        snapshot.battery = Some(BatterySample::default());
        assert!(model(&snapshot, &History::default()).has_battery);
    }

    #[test]
    fn focused_cpu_keeps_the_battery_navigation_without_repeating_status() {
        let mut snapshot = snapshot();
        snapshot.battery = Some(BatterySample {
            percent: 80.0,
            on_ac: true,
            ..Default::default()
        });
        snapshot.thermal = Some(statline_core::model::ThermalSample { system_c: 60.0 });
        snapshot.processes = Some(ProcessSample {
            cpu_interval: None,
            total: 1,
            top: vec![ProcessEntry {
                pid: 9,
                name: String::from("busy.exe"),
                threads: 4,
                instances: 1,
                cpu_percent: Some(12.0),
                gpu_percent: None,
                working_set_bytes: 1_000,
            }],
        });

        let model = model_focused(
            &snapshot,
            &History::default(),
            Some(Focus::Cpu),
            UnitSystem::Binary,
        );
        let labels: Vec<&str> = model.rows.iter().map(|row| row.label).collect();
        assert!(model.has_battery);
        assert_eq!(labels, vec!["CPU"]);
        assert_eq!(model.cores.len(), 2, "per-core values feed the grid");
        assert_eq!(model.cores[0].percent, 10.0);
        assert_eq!(model.cores[0].mhz, Some(3000));
        assert_eq!(model.cores[1].mhz, Some(2000));
        assert_eq!(model.processes.len(), 1);
        assert_eq!(model.detail_rows.len(), 2);
        assert_eq!(model.detail_rows[0].value, "2.40 GHz");
        assert_eq!(model.detail_rows[1].label, "Averages");
    }

    #[test]
    fn hybrid_identity_survives_warmup_and_multi_gpu_does_not_swap_sensor_owner() {
        use statline_core::model::{CpuTopology, GpuAdapter, GpuSample};
        let mut s = snapshot();
        let cpu = s.cpu.as_mut().unwrap();
        cpu.name = Some("Intel Core Ultra 7 155H".into());
        cpu.per_core_percent.clear();
        cpu.topology = CpuTopology {
            physical: Some(16),
            logical: 22,
            hybrid: Some((6, 10)),
        };
        let panel = model_focused(
            &s,
            &History::default(),
            Some(Focus::Cpu),
            UnitSystem::Binary,
        );
        assert_eq!(panel.rows[0].detail, "Intel Core Ultra 7 155H");
        assert_eq!(panel.detail_rows[0].value, "6P + 10E · 22 threads");
        s.gpu = Some(GpuSample {
            adapters: vec![
                GpuAdapter {
                    name: "Intel Arc".into(),
                    utilization_percent: Some(72.0),
                    ..Default::default()
                },
                GpuAdapter {
                    name: "NVIDIA GeForce RTX".into(),
                    ..Default::default()
                },
            ],
            name: Some("NVIDIA GeForce RTX".into()),
            temperature_c: Some(51.0),
            ..Default::default()
        });
        let panel = model_focused(
            &s,
            &History::default(),
            Some(Focus::Gpu),
            UnitSystem::Binary,
        );
        assert_eq!(panel.detail_rows[0].label, "72%");
        assert_eq!(panel.detail_rows[1].label, "—");
        assert_eq!(panel.detail_rows[2].value, "NVIDIA GeForce RTX");
        assert!(panel.detail_rows[3].value.contains("51"));
        assert!(!panel.rows[0].detail.contains("51"));
    }

    #[test]
    fn cpu_speed_separates_boost_from_usage_and_nominal_clock() {
        let show = |mhz, base_mhz| {
            let mut s = snapshot();
            let cpu = s.cpu.as_mut().expect("test CPU");
            cpu.mhz = mhz;
            cpu.base_mhz = base_mhz;
            model_focused(
                &s,
                &History::default(),
                Some(Focus::Cpu),
                UnitSystem::Binary,
            )
        };
        let boosted = show(Some(3200), Some(2000));
        assert_eq!(boosted.rows[0].value, "23%");
        assert_eq!(
            boosted.detail_rows[0].value,
            "3.20 GHz  \u{00b7}  +60% boost"
        );
        assert_eq!(boosted.detail_rows[1].value, "2.00 GHz");
        assert_eq!(
            show(Some(2000), Some(1996)).detail_rows[0].value,
            "2.00 GHz"
        );
        assert_eq!(show(Some(800), Some(2000)).detail_rows[0].value, "800 MHz");
        assert_eq!(show(None, Some(2000)).detail_rows[0].label, "Base clock");
        assert_eq!(show(Some(3200), None).detail_rows[0].value, "3.20 GHz");
    }

    #[test]
    fn focused_network_separates_totals_and_tcp_activity() {
        use statline_core::model::{AdapterSample, NetworkApp, NetworkSample};
        let mut s = snapshot();
        s.network = Some(NetworkSample {
            adapters: vec![AdapterSample::default()],
            session_rx_bytes: 4096,
            ..Default::default()
        });
        s.transfers.network = Some((10 << 30, 3 << 30));
        s.transfers.since = [2027, 1, 1];
        s.transfers.saved = true;
        let history = History {
            download: vec![100.0, 500.0],
            upload: vec![100.0, 250.0],
            ..Default::default()
        };
        let build =
            |s: &Snapshot| model_focused(s, &history, Some(Focus::Network), UnitSystem::Binary);
        assert_eq!(build(&s).process_status, "Measuring app speeds…");
        assert_eq!(build(&s).process_heading, "App speeds");
        s.network_apps = Some(Vec::new());
        assert_eq!(build(&s).process_status, "No connected apps");
        s.network_apps = Some(vec![NetworkApp {
            name: "Browser".into(),
            connections: 4,
            rates: None,
        }]);
        let view = build(&s);
        assert!(view.has_process_table());
        assert_eq!(view.table_len(), 1);
        assert_eq!(view.network_apps[0].connections, "4");
        assert!(view.network_apps[0].rates.is_none());
        assert_eq!(view.detail_rows[0].value, "2027-01-01");
        assert_eq!(view.detail_rows[1].value, "10 GiB");
        assert_eq!(view.detail_rows[2].value, "3.0 GiB");
        assert!(view.detail_rows.last().unwrap().value.contains("4.0 KiB"));
        let traffic = view.traffic.unwrap();
        assert_eq!(traffic[0].series, [20.0, 100.0]);
        assert_eq!(traffic[1].series, [20.0, 50.0]);
        s.transfers.saved = false;
        assert!(build(&s).detail_rows[0].value.contains("Not saved"));
    }

    #[test]
    fn network_speed_rows_show_real_bytes_per_second_and_keep_room_while_loading() {
        use statline_core::model::{NetworkApp, NetworkSource};
        let mut data = snapshot();
        data.network_apps = Some(vec![]);
        data.network_source = NetworkSource::Measuring;
        let build = |s: &Snapshot| {
            model_focused(
                s,
                &History::default(),
                Some(Focus::Network),
                UnitSystem::Binary,
            )
        };
        let pending = build(&data);
        assert_eq!(pending.process_status, "Measuring app speeds…");
        data.network_source = NetworkSource::Sockets;
        assert_eq!(build(&data).process_status, "No recent app traffic");
        data.network_apps = Some(vec![NetworkApp {
            name: "Browser".into(),
            connections: 0,
            rates: Some((2048.0, 0.0)),
        }]);
        let view = build(&data);
        assert_eq!(height(&view, 1.25), height(&pending, 1.25));
        assert_eq!(view.process_heading, "App speeds");
        let rates = view.network_apps[0].rates.as_ref().unwrap();
        assert_eq!(
            *rates,
            (
                format_rate_short(2048.0, UnitSystem::Binary),
                format_rate_short(0.0, UnitSystem::Binary)
            )
        );
    }

    #[test]
    fn opt_in_wireless_details_fill_the_reserved_row_without_moving_apps() {
        use statline_core::model::{AdapterSample, NetworkSample, WifiSample};
        let mut network = NetworkSample {
            adapters: vec![AdapterSample::default()],
            ..Default::default()
        };
        let build = |network: &NetworkSample| {
            let s = Snapshot {
                network: Some(network.clone()),
                ..Default::default()
            };
            model_focused(
                &s,
                &History::default(),
                Some(Focus::Network),
                UnitSystem::Binary,
            )
        };
        network.wifi_details_enabled = true;
        let wired = build(&network);
        network.adapters[0].wireless = true;
        let pending = build(&network);
        assert_eq!(pending.detail_rows[1].value, "—");
        network.wifi = Some(WifiSample {
            ssid: "Home".into(),
            signal_percent: 70,
        });
        let ready = build(&network);
        assert_eq!(ready.detail_rows[1].value, "Home · 70% signal");
        assert_eq!(height(&pending, 1.25), height(&ready, 1.25));
        network.wifi_details_enabled = false;
        assert_eq!(build(&network).detail_rows, wired.detail_rows);
        assert!(height(&wired, 1.25) < height(&ready, 1.25));
    }

    #[test]
    fn network_table_does_not_resize_as_apps_come_and_go() {
        use statline_core::model::NetworkSource;
        let mut view = Model {
            focus: Some(Focus::Network),
            detail_rows: vec![DetailRow::default(); 8],
            ..Default::default()
        };
        let expected = height(&view, 1.0);
        assert!(expected <= MAX_HEIGHT);
        for source in [
            NetworkSource::Measuring,
            NetworkSource::Sockets,
            NetworkSource::Connections,
        ] {
            view.network_source = source;
            for n in [0, 1, 3, 12, 4, 2, 0] {
                view.network_apps.resize_with(n, NetworkRow::default);
                assert_eq!(view.table_rows(view.process_limit(), true), 3);
                assert_eq!(view.table_rows(8, false), 8);
                assert_eq!(height(&view, 1.0), expected);
            }
        }
    }

    #[test]
    fn battery_and_system_stay_on_the_overview_and_their_own_pages() {
        let mut s = snapshot();
        s.battery = Some(BatterySample::default());
        s.system = Some(Default::default());
        for focus in [
            None,
            Some(Focus::Cpu),
            Some(Focus::Memory),
            Some(Focus::Gpu),
            Some(Focus::Disk),
            Some(Focus::Network),
            Some(Focus::Battery),
            Some(Focus::System),
        ] {
            let view = model_focused(&s, &History::default(), focus, UnitSystem::Binary);
            assert!(view.has_battery);
            for page in [Focus::Battery, Focus::System] {
                assert_eq!(
                    view.rows.iter().filter(|r| r.label == page.label()).count(),
                    usize::from(focus.is_none() || focus == Some(page))
                );
            }
        }
    }

    #[test]
    fn disk_totals_use_selected_units_and_keep_live_readings() {
        let mut s = snapshot();
        s.disk = Some(Default::default());
        s.transfers.disk = Some((2_000_000, 1_000_000));
        let m = model_focused(
            &s,
            &History::default(),
            Some(Focus::Disk),
            UnitSystem::Decimal,
        );
        assert_eq!(m.detail_rows[0].label, "Read / write");
        assert_eq!(m.detail_rows[2].value, "2.0 MB");
        assert_eq!(m.detail_rows[3].value, "1.0 MB");
    }

    #[test]
    fn focused_disk_lists_volumes_without_a_process_table() {
        let mut snapshot = snapshot();
        snapshot.disk = Some(statline_core::model::DiskSample {
            read_bytes_per_sec: 1.0,
            write_bytes_per_sec: 2.0,
            busy_percent: 3.0,
            volumes: vec![
                statline_core::model::VolumeSample {
                    mount: String::from("C:"),
                    label: String::from("System"),
                    free_bytes: 40,
                    total_bytes: 100,
                    temperature_c: Some(41.0),
                },
                statline_core::model::VolumeSample {
                    mount: String::from("D:"),
                    label: String::new(),
                    free_bytes: 10,
                    total_bytes: 100,
                    temperature_c: None,
                },
            ],
            disks: Vec::new(),
            physical: Vec::new(),
        });
        snapshot.processes = Some(ProcessSample {
            cpu_interval: None,
            total: 1,
            top: vec![ProcessEntry {
                pid: 9,
                name: String::from("busy.exe"),
                threads: 4,
                instances: 1,
                cpu_percent: Some(12.0),
                gpu_percent: None,
                working_set_bytes: 1_000,
            }],
        });

        let model = model_focused(
            &snapshot,
            &History::default(),
            Some(Focus::Disk),
            UnitSystem::Binary,
        );
        assert_eq!(model.detail_rows.len(), 3);
        assert_eq!(model.detail_rows[0].label, "Read / write");
        assert_eq!(model.detail_rows[1].label, "C: System");
        assert!(model.detail_rows[1].value.contains("41 °C"));
        assert!(
            model.processes.is_empty(),
            "disk detail has no per-app data"
        );
        assert_eq!(model.rows[0].label, "Disk");
    }

    #[test]
    fn temperature_setting_changes_every_reading() {
        let mut snapshot = snapshot();
        snapshot.thermal = Some(statline_core::model::ThermalSample { system_c: 54.0 });
        snapshot.battery = Some(statline_core::model::BatterySample {
            percent: 92.0,
            on_ac: true,
            temperature_c: Some(31.0),
            ..Default::default()
        });

        let celsius = model_focused(&snapshot, &History::default(), None, UnitSystem::Binary);
        let fahrenheit = model_with_units(
            &snapshot,
            &History::default(),
            None,
            UnitSystem::Binary,
            TemperatureUnit::Fahrenheit,
        );

        let card = |model: &Model, label: &str| {
            model
                .rows
                .iter()
                .find(|row| row.label == label)
                .unwrap_or_else(|| panic!("{label} row"))
                .clone()
        };

        // 54 °C is 129 °F and 31 °C is 88 °F.
        assert_eq!(card(&celsius, "System").value, "54 °C");
        assert_eq!(card(&fahrenheit, "System").value, "129 °F");
        assert!(card(&celsius, "Battery").detail.contains("31 °C"));
        assert!(card(&fahrenheit, "Battery").detail.contains("88 °F"));
        assert!(
            !card(&fahrenheit, "Battery").detail.contains("°C"),
            "no Celsius may leak into the Fahrenheit view"
        );
    }

    #[test]
    fn row_colours_follow_the_thresholds() {
        let palette = Palette::dark(Color::rgb(0x00, 0x78, 0xD4));
        let mut row = Row {
            current: 50.0,
            warn: 85.0,
            critical: 95.0,
            ..Row::default()
        };
        assert_eq!(row.value_color(&palette), palette.text_primary);
        row.current = 90.0;
        assert_eq!(row.value_color(&palette), palette.warning);
        row.current = 99.0;
        assert_eq!(row.value_color(&palette), palette.critical);
    }

    #[test]
    fn flyout_is_bounded_and_stable_while_loading() {
        let mut panel = model(&snapshot(), &History::default());
        let pending = height(&panel, 1.0);
        panel.processes = vec![ProcessRow::default(); 12];
        assert_eq!(height(&panel, 1.0), pending);
        panel.rows.resize(7, Row::default());
        assert!(height(&panel, 1.0) <= MAX_HEIGHT);
        panel.focus = Some(Focus::Cpu);
        panel.cores = vec![CoreReadout::default(); 128];
        panel.detail_rows = vec![DetailRow::default(); 100];
        assert!(height(&panel, 1.25) <= MAX_HEIGHT * 1.25);
    }

    #[test]
    fn cpu_and_gpu_use_independent_rankings_and_preserve_group_counts() {
        let mut snap = snapshot();
        let process = |name: &str, cpu: f32, gpu: f32| ProcessEntry {
            name: name.to_string(),
            pid: 1,
            threads: 16,
            instances: 3,
            cpu_percent: Some(cpu),
            gpu_percent: Some(gpu),
            working_set_bytes: 10,
        };
        snap.processes = Some(ProcessSample {
            cpu_interval: None,
            total: 6,
            top: vec![process("Editor", 1.0, 0.4), process("Browser", 3.0, 0.0)],
        });
        let build =
            |focus| model_focused(&snap, &History::default(), Some(focus), UnitSystem::Binary);
        assert_eq!(build(Focus::Cpu).processes[0].name, "Browser (3)");
        let gpu = build(Focus::Gpu);
        assert_eq!(gpu.processes.len(), 1);
        assert_eq!(gpu.processes[0].gpu, "0.4%");
        assert_eq!(gpu.processes[0].cpu, "1.0%");
        assert_eq!(gpu.processes[0].name, "Editor (3)");
    }

    #[test]
    fn system_without_thermal_sensor_still_has_a_card() {
        let mut snap = snapshot();
        snap.system = Some(statline_core::model::SystemSample::default());
        let panel = model_focused(
            &snap,
            &History::default(),
            Some(Focus::System),
            UnitSystem::Binary,
        );
        assert_eq!(panel.primary().map(|r| r.label), Some("System"));
    }
}
