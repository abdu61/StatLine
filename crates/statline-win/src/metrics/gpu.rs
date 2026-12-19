//! GPU utilization and dedicated adapter memory from one PDH collection.

use crate::metrics::pdh::{PdhCounter, PdhQuery};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuCounters2 {
    pub utilization_percent: f32,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
}

/// Distinguish engines with the same number on different GPUs.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Engine {
    pub luid: u64,
    pub physical: u32,
    pub index: u32,
}

/// Active engine instances, cached at the same cadence as the overall load.
#[derive(Default)]
pub struct EngineSamples {
    pub taken_at_100ns: u64,
    pub active: Vec<(u32, Engine, f32)>,
    totals: HashMap<Engine, f32>,
    memory: HashMap<u64, u64>,
    capacities: HashMap<u64, u64>,
    capacity_check: Option<Instant>,
    name: String,
}

impl EngineSamples {
    fn record(&mut self, instance: &str, percent: f32) {
        let Some((pid, engine)) = parse_engine(instance) else {
            return;
        };
        *self.totals.entry(engine).or_default() += percent;
        self.active.push((pid, engine, percent));
    }

    /// Engines run concurrently. Add the time slices on each engine, then
    /// report the busiest engine across all adapters, as Task Manager does.
    fn busiest(&self) -> f32 {
        self.totals.values().copied().fold(0.0, f32::max).min(100.0)
    }
}

pub struct GpuCounters {
    query: PdhQuery,
    engines: PdhCounter,
    dedicated: Option<PdhCounter>,
}

impl GpuCounters {
    pub fn open() -> Option<Self> {
        let query = PdhQuery::open()?;
        let engines = query.add_english(r"\GPU Engine(*)\Utilization Percentage")?;
        // Per-process memory double-counts surfaces shared with the compositor.
        let dedicated = query.add_english(r"\GPU Adapter Memory(*)\Dedicated Usage");
        let _ = query.collect();
        Some(Self {
            query,
            engines,
            dedicated,
        })
    }

    pub fn sample(&self) -> Option<GpuCounters2> {
        self.sample_into(&mut EngineSamples::default())
    }

    /// Read every engine once for both the strip and process table. Ignore
    /// idle engines before decoding their instance names.
    pub fn sample_into(&self, rows: &mut EngineSamples) -> Option<GpuCounters2> {
        rows.active.clear();
        rows.totals.clear();
        // SAFETY: this clock query takes no input and returns an owned FILETIME.
        rows.taken_at_100ns = crate::metrics::filetime_to_u64(unsafe { GetSystemTimeAsFileTime() });
        if !self.query.collect() {
            return None;
        }

        let mut name = std::mem::take(&mut rows.name);
        let result = self.engines.visit(|units, value| {
            if value > 0.0 {
                decode(&mut name, units);
                rows.record(&name, value.min(100.0) as f32);
            }
        });
        rows.name = name;
        result?;
        rows.active.sort_unstable_by_key(|row| row.0);

        let (used, total) = self.memory(rows).unwrap_or_default();
        Some(GpuCounters2 {
            utilization_percent: rows.busiest(),
            vram_used_bytes: used,
            vram_total_bytes: total,
        })
    }

    fn memory(&self, rows: &mut EngineSamples) -> Option<(u64, u64)> {
        rows.memory.clear();
        self.dedicated.as_ref()?.visit(|units, value| {
            decode(&mut rows.name, units);
            if let Some((luid, _)) = parse_adapter(&rows.name) {
                let usage = rows.memory.entry(luid).or_default();
                *usage = usage.saturating_add(value as u64);
            }
        })?;
        // Capacity changes only with hardware or driver changes. Avoid opening
        // a DXGI factory on every GPU tick and never reuse a different LUID's
        // capacity when a device disappears.
        if rows
            .capacity_check
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
        {
            rows.capacity_check = Some(Instant::now());
            rows.capacities.clear();
            if crate::metrics::dxgi::dedicated_memory(|luid, capacity| {
                rows.capacities.insert(luid, capacity);
            })
            .is_none()
            {
                rows.capacities.clear();
                return None;
            }
        }
        matched_memory(&rows.memory, &rows.capacities)
    }
}

fn matched_memory(
    memory: &HashMap<u64, u64>,
    capacities: &HashMap<u64, u64>,
) -> Option<(u64, u64)> {
    let mut used = 0u64;
    let mut total = 0u64;
    for (luid, &capacity) in capacities {
        if let Some(&usage) = memory.get(luid) {
            used = used.checked_add(usage)?;
            total = total.checked_add(capacity)?;
        }
    }
    (total > 0 && used <= total).then_some((used, total))
}

fn decode(name: &mut String, units: &[u16]) {
    name.clear();
    name.extend(
        char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
    );
}

fn parse_adapter(name: &str) -> Option<(u64, &str)> {
    let (high, rest) = name.strip_prefix("luid_0x")?.split_once("_0x")?;
    let (low, node) = rest.split_once("_phys_")?;
    let high = u32::from_str_radix(high, 16).ok()?;
    let low = u32::from_str_radix(low, 16).ok()?;
    Some(((u64::from(high) << 32) | u64::from(low), node))
}

fn parse_engine(name: &str) -> Option<(u32, Engine)> {
    let (pid, adapter) = name.strip_prefix("pid_")?.split_once('_')?;
    let (luid, node) = parse_adapter(adapter)?;
    let (physical, rest) = node.split_once("_eng_")?;
    let index = rest.split('_').next()?.parse().ok()?;
    Some((
        pid.parse().ok()?,
        Engine {
            luid,
            physical: physical.parse().ok()?,
            index,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sum_adapters_with_both_usage_and_capacity() {
        let used = HashMap::from([(1, 22), (2, 41), (5, 300)]);
        let limits = HashMap::from([(1, 100), (2, 200), (3, 400)]);
        assert_eq!(matched_memory(&used, &limits), Some((63, 300)));
        assert_eq!(matched_memory(&used, &HashMap::new()), None);
        assert_eq!(matched_memory(&used, &HashMap::from([(1, 15)])), None);
    }

    #[test]
    fn distinguishes_pid_adapter_node_and_engine() {
        assert_eq!(
            parse_engine("pid_4321_luid_0x00000001_0x0000A1B2_phys_2_eng_10_engtype_3D"),
            Some((
                4321,
                Engine {
                    luid: 0x1_0000_A1B2,
                    physical: 2,
                    index: 10
                }
            ))
        );
        assert_eq!(parse_engine("gpuengine_weird"), None);
        assert_eq!(parse_engine("pid__x"), None);
        assert_eq!(parse_engine("pid_4_luid_0x0_0x1_phys_0_eng_bad"), None);
    }

    #[test]
    fn parallel_engines_do_not_add_to_total() {
        let mut rows = EngineSamples::default();
        rows.record("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 36.0);
        rows.record("pid_2_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 24.0);
        rows.record("pid_2_luid_0x0_0x1_phys_0_eng_1_engtype_Copy", 50.0);
        rows.record("pid_2_luid_0x0_0x2_phys_0_eng_0_engtype_3D", 50.0);
        assert_eq!(rows.busiest(), 60.0);
        assert_eq!(rows.active.len(), 4);
    }

    #[test]
    fn opens_only_when_gpu_counters_exist() {
        if let Some(counters) = GpuCounters::open() {
            std::thread::sleep(std::time::Duration::from_millis(80));
            let mut rows = EngineSamples::default();
            if let Some(sample) = counters.sample_into(&mut rows) {
                assert!((0.0..=100.0).contains(&sample.utilization_percent));
                assert!(sample.vram_used_bytes <= sample.vram_total_bytes);
                assert!(rows.active.is_sorted_by_key(|row| row.0));
            }
        }
    }
}
