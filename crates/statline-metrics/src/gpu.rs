//! GPU sampling with lazy provider opening and a slower cadence than the strip.
//!
//! The PDH wildcard counters cost ~0.6 ms per collection because there is one
//! instance per engine per process. Sampling them once a second would spend a
//! quarter of the whole sampling budget on GPU alone, so the value is cached
//! and refreshed every three seconds. Vendor telemetry (NVML/ADL) rides the
//! same cadence and is entirely optional.

use statline_core::model::GpuSample;
use statline_win::metrics::gpu::{EngineSamples, GpuCounters};
use statline_win::metrics::gpu_vendor::VendorSensors;
use std::time::{Duration, Instant};

/// How often the GPU counters are actually read.
const REFRESH: Duration = Duration::from_secs(3);
/// Retry opening a provider at most this often when it is unavailable.
const RETRY: Duration = Duration::from_secs(60);

/// When PDH sees only one of two GPUs, the other GPU's vendor load may
/// still be the busiest. Never override a real engine reading, even 0%.
fn combined_load(
    overall: Option<f32>,
    vendor: Option<f32>,
    owner: Option<&mut statline_core::model::GpuAdapter>,
) -> Option<f32> {
    if let (Some(adapter), Some(load)) = (owner, vendor) {
        if adapter.utilization_percent.is_none() {
            adapter.utilization_percent = Some(load);
            return Some(overall.unwrap_or_default().max(load));
        }
    }
    overall.or(vendor)
}

/// The strip needs only utilization. Keep vendor fallback when DXGI or a
/// single adapter's engine reading is missing, including on hybrid systems.
fn needs_vendor(details: bool, adapters: &[statline_core::model::GpuAdapter]) -> bool {
    details || adapters.is_empty() || adapters.iter().any(|gpu| gpu.utilization_percent.is_none())
}

pub struct GpuState {
    counters: Option<GpuCounters>,
    tried_at: Option<Instant>,
    unavailable: bool,
    vendor: Option<VendorSensors>,
    vendor_tried_at: Option<Instant>,
    vendor_unavailable: bool,
    cached: Option<GpuSample>,
    cached_at: Option<Instant>,
    cached_with_sensors: bool,
    per_process: EngineSamples,
}

impl Default for GpuState {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuState {
    pub fn new() -> Self {
        Self {
            counters: None,
            tried_at: None,
            unavailable: false,
            vendor: None,
            vendor_tried_at: None,
            vendor_unavailable: false,
            cached: None,
            cached_at: None,
            cached_with_sensors: false,
            per_process: EngineSamples::default(),
        }
    }

    /// Per-PID GPU utilization from the last collection, refreshed with it.
    pub fn per_process(&self) -> &EngineSamples {
        &self.per_process
    }

    pub fn sample(&mut self, now: Instant) -> Option<GpuSample> {
        self.sample_for(now, true)
    }

    pub(crate) fn sample_for(&mut self, now: Instant, details: bool) -> Option<GpuSample> {
        let fresh = self
            .cached_at
            .map(|at| now.duration_since(at) < REFRESH)
            .unwrap_or(false);
        if fresh && (!details || self.cached_with_sensors) {
            return self.cached.clone();
        }

        self.per_process.inventory(now);
        let opening = self.counters.is_none();
        if self.counters.is_none() {
            let retry = self
                .tried_at
                .map(|at| now.duration_since(at) >= RETRY)
                .unwrap_or(true);
            if !self.unavailable || retry {
                self.tried_at = Some(now);
                self.counters = GpuCounters::open();
                self.unavailable = self.counters.is_none();
            }
        }

        let counters = self
            .counters
            .as_ref()
            .and_then(|query| query.sample_into(&mut self.per_process));
        if counters.is_none() {
            self.per_process.active.clear();
            // Give a new rate query a full interval to warm up. Recreating a
            // cold query every time can leave it without a baseline forever.
            if !opening {
                self.counters = None;
            }
        }
        let mut adapters = self.per_process.adapters(counters.is_some());
        let sensors = needs_vendor(details, &adapters);
        self.cached_with_sensors = sensors;
        if sensors && self.vendor.is_none() {
            let retry = self
                .vendor_tried_at
                .map(|at| now.duration_since(at) >= RETRY)
                .unwrap_or(true);
            if !self.vendor_unavailable || retry {
                self.vendor_tried_at = Some(now);
                self.vendor = VendorSensors::open();
                self.vendor_unavailable = self.vendor.is_none();
            }
        }
        let vendor = self
            .vendor
            .as_mut()
            .filter(|_| sensors)
            .and_then(|vendor| vendor.read());
        if sensors && vendor.is_none() && self.vendor.is_some() {
            // Stale device handles after resume or a display driver restart.
            self.vendor = None;
            self.vendor_tried_at = Some(now);
            self.vendor_unavailable = true;
        }
        if counters.is_none() && vendor.is_none() && adapters.is_empty() {
            self.cached = None;
            self.cached_at = Some(now);
            return None;
        }

        let mut vendor = vendor.unwrap_or_default();
        let mut owner = self
            .vendor
            .as_ref()
            .filter(|_| sensors)
            .and_then(|sensors| {
                let index = self
                    .per_process
                    .sensor_adapter(sensors.vendor_id(), vendor.name.as_deref())?;
                adapters.get_mut(index)
            });
        if let Some(adapter) = owner.as_mut() {
            vendor.name.get_or_insert_with(|| adapter.name.clone());
        }
        let utilization = combined_load(
            counters.map(|sample| sample.utilization_percent),
            vendor.utilization_percent,
            owner,
        );
        let counters = counters.unwrap_or_default();

        let sample = GpuSample {
            utilization_percent: utilization,
            vram_used_bytes: counters.vram_used_bytes,
            vram_total_bytes: counters.vram_total_bytes,
            name: vendor
                .name
                .or_else(|| match (&self.vendor, adapters.as_slice()) {
                    (None, [one]) => Some(one.name.clone()),
                    _ => None,
                }),
            adapters,
            temperature_c: vendor.temperature_c,
            fan_percent: vendor.fan_percent,
            fan_rpm: vendor.fan_rpm,
            power_w: vendor.power_w,
            core_mhz: vendor.core_mhz,
            memory_mhz: vendor.memory_mhz,
        };
        self.cached = Some(sample.clone());
        self.cached_at = Some(now);
        Some(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_sensors_only_for_complete_strip_load() {
        let mut gpus = [
            statline_core::model::GpuAdapter::default(),
            statline_core::model::GpuAdapter::default(),
        ];
        assert!(needs_vendor(false, &[]));
        gpus[0].utilization_percent = Some(0.0);
        assert!(needs_vendor(false, &gpus));
        gpus[1].utilization_percent = Some(20.0);
        assert!(!needs_vendor(false, &gpus));
        assert!(needs_vendor(true, &gpus));
    }

    #[test]
    fn vendor_fills_missing_gpu_while_another_gpu_has_counters() {
        let mut adapter = statline_core::model::GpuAdapter::default();
        assert_eq!(
            combined_load(Some(18.0), Some(72.0), Some(&mut adapter)),
            Some(72.0)
        );
        assert_eq!(adapter.utilization_percent, Some(72.0));
        adapter.utilization_percent = Some(0.0);
        assert_eq!(
            combined_load(Some(18.0), Some(72.0), Some(&mut adapter)),
            Some(18.0)
        );
        assert_eq!(adapter.utilization_percent, Some(0.0));
        assert_eq!(combined_load(Some(18.0), Some(72.0), None), Some(18.0));
        assert_eq!(combined_load(None, Some(72.0), None), Some(72.0));
    }

    #[test]
    fn sample_never_panics_without_a_gpu() {
        let mut state = GpuState::new();
        if let Some(sample) = state.sample(Instant::now()) {
            assert!(
                sample
                    .utilization_percent
                    .is_none_or(|value| (0.0..=100.0).contains(&value))
            );
        }
    }

    #[test]
    fn cached_values_are_reused_within_the_refresh_window() {
        let mut state = GpuState::new();
        let now = Instant::now();
        let first = state.sample(now);
        let second = state.sample(now + Duration::from_millis(200));
        assert_eq!(first, second, "a cached sample must not re-read counters");
    }
}
