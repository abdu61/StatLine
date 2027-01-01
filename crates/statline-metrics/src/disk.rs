//! Disk sampling: PDH rates plus cached volume capacity and temperatures.

use statline_core::model::{DiskActivitySample, DiskSample, PhysicalDiskSample, VolumeSample};
use statline_win::metrics::disk::{DiskCounters, disk_health, volume_temperatures, volumes};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Volume capacity changes slowly; querying it every tick is wasted work.
const VOLUME_REFRESH: Duration = Duration::from_secs(30);
/// Drive sensors cost a volume IOCTL and a disk IOCTL (~11 ms here), and heat
/// moves slowly, so the reading is kept for five minutes.
const TEMPERATURE_REFRESH: Duration = Duration::from_secs(300);

pub struct DiskState {
    counters: Option<DiskCounters>,
    cumulative_bytes: Option<(u64, u64)>,
    volumes: Vec<VolumeSample>,
    volumes_at: Option<Instant>,
    temperatures: HashMap<String, Option<f32>>,
    temperatures_at: Option<Instant>,
    /// Static drive identity; `None` until the first read.
    physical: Option<Vec<PhysicalDiskSample>>,
}

impl Default for DiskState {
    fn default() -> Self {
        Self::new()
    }
}

impl DiskState {
    pub fn new() -> Self {
        Self {
            counters: None,
            cumulative_bytes: None,
            volumes: Vec::new(),
            volumes_at: None,
            temperatures: HashMap::new(),
            temperatures_at: None,
            physical: None,
        }
    }

    /// Exact bytes read and written from the latest counter collection.
    /// These are Windows counters, which can restart or decrease. The
    /// persistent accumulator is responsible for handling a new baseline.
    pub fn cumulative_bytes(&self) -> Option<(u64, u64)> {
        self.cumulative_bytes
    }

    /// Open details promptly without re-querying hardware on every tab switch.
    pub fn set_details_visible(&mut self, visible: bool) {
        if visible
            && self
                .temperatures_at
                .is_none_or(|at| at.elapsed() >= TEMPERATURE_REFRESH)
        {
            self.volumes_at = None;
        }
    }

    /// Read rates and refresh capacity no more often than `VOLUME_REFRESH`.
    ///
    /// `with_temperatures` is the detail-surface flag: the strip alone never
    /// needs the device IOCTLs. Returns `None` when PDH is unavailable; the
    /// caller hides the module rather than showing zeros.
    pub fn sample(&mut self, now: Instant, with_temperatures: bool) -> Option<DiskSample> {
        self.cumulative_bytes = None;
        if self.counters.is_none() {
            self.counters = DiskCounters::open();
        }
        let Some(rates) = self.counters.as_ref()?.sample() else {
            // Reopen a stale PDH query on the next tick after a failed collect.
            self.counters = None;
            return None;
        };
        self.cumulative_bytes = rates.cumulative_bytes;

        let stale = self
            .volumes_at
            .map(|at| now.duration_since(at) >= VOLUME_REFRESH)
            .unwrap_or(true);
        if stale {
            if with_temperatures {
                let temperatures_stale = self
                    .temperatures_at
                    .map(|at| now.duration_since(at) >= TEMPERATURE_REFRESH)
                    .unwrap_or(true);
                if temperatures_stale {
                    self.temperatures = volume_temperatures().into_iter().collect();
                    self.temperatures_at = Some(now);
                }
            }

            self.volumes = volumes()
                .into_iter()
                .map(|volume| VolumeSample {
                    temperature_c: self.temperatures.get(&volume.mount).copied().flatten(),
                    mount: volume.mount,
                    label: volume.label,
                    free_bytes: volume.free_bytes,
                    total_bytes: volume.total_bytes,
                })
                .collect();
            self.volumes_at = Some(now);
        }

        // Drive identity is static hardware: read it once, and only when a
        // surface that shows it is open.
        if with_temperatures && self.physical.is_none() {
            self.physical = Some(
                disk_health()
                    .into_iter()
                    .map(|(number, health)| PhysicalDiskSample {
                        number,
                        model: health.model,
                        bus: health.bus,
                        size_bytes: health.size_bytes,
                    })
                    .collect(),
            );
        }

        Some(DiskSample {
            read_bytes_per_sec: rates.read_bytes_per_sec,
            write_bytes_per_sec: rates.write_bytes_per_sec,
            busy_percent: rates.busy_percent,
            volumes: self.volumes.clone(),
            physical: self.physical.clone().unwrap_or_default(),
            disks: rates
                .disks
                .into_iter()
                .map(|disk| DiskActivitySample {
                    name: disk.name,
                    read_bytes_per_sec: disk.read_bytes_per_sec,
                    write_bytes_per_sec: disk.write_bytes_per_sec,
                    busy_percent: disk.busy_percent,
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_reports_rates_and_volumes() {
        let mut state = DiskState::new();
        // PDH rate counters need two collections to produce a value.
        std::thread::sleep(Duration::from_millis(80));
        // A VM can expose no physical-disk counters at all; the sampler returns
        // None there and the UI hides the module. Nothing to assert in that case.
        let Some(sample) = state.sample(Instant::now(), true) else {
            return;
        };
        assert!(sample.read_bytes_per_sec >= 0.0);
        assert!(sample.write_bytes_per_sec >= 0.0);
        assert!((0.0..=100.0).contains(&sample.busy_percent));
        assert!(!sample.volumes.is_empty());
        assert!(sample.volumes.iter().all(|v| v.total_bytes > 0));
        for volume in &sample.volumes {
            if let Some(temperature) = volume.temperature_c {
                assert!(
                    (-20.0..=125.0).contains(&temperature),
                    "implausible drive temperature: {temperature} °C"
                );
            }
        }
    }
}
