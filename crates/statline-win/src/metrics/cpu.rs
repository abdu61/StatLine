//! CPU counters: total times, per-core times and current clock.

use super::filetime_to_u64;
use super::pdh::{PdhCounter, PdhQuery};
use std::mem::size_of;
use windows::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessorPerformanceInformation,
};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Power::{
    CallNtPowerInformation, PROCESSOR_POWER_INFORMATION, ProcessorInformation,
};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;
use windows::core::{PCWSTR, w};

const CPU_KEY: PCWSTR = w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
const CPU_NAME_VALUE: PCWSTR = w!("ProcessorNameString");
const CPU_BASE_VALUE: PCWSTR = w!("~MHz");

/// Processor time counters, in 100 ns ticks.
///
/// `kernel` **includes** `idle` — that is how Windows reports it, and the
/// percentage math in `statline-metrics` depends on knowing that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// Number of logical processors.
pub fn logical_core_count() -> u32 {
    let mut info = SYSTEM_INFO::default();
    // SAFETY: `info` is a valid, fully owned SYSTEM_INFO.
    unsafe { GetSystemInfo(&mut info) };
    info.dwNumberOfProcessors.max(1)
}

/// System-wide processor times.
pub fn system_times() -> Option<CpuTimes> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();

    // SAFETY: all three pointers refer to live, correctly typed locals.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;

    Some(CpuTimes {
        idle: filetime_to_u64(idle),
        kernel: filetime_to_u64(kernel),
        user: filetime_to_u64(user),
    })
}

/// Per-logical-processor times. Returns an empty vector if the query fails.
pub fn per_core_times() -> Vec<CpuTimes> {
    let cores = logical_core_count() as usize;
    let mut buffer = vec![SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); cores];
    let bytes = (cores * size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>()) as u32;
    let mut returned = 0u32;

    // SAFETY: the buffer is exactly `bytes` long and correctly aligned; the
    // kernel writes at most `bytes` and reports the amount in `returned`.
    let status = unsafe {
        NtQuerySystemInformation(
            SystemProcessorPerformanceInformation,
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut returned,
        )
    };
    if status.0 < 0 {
        return Vec::new();
    }

    let written = (returned as usize / size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>())
        .min(cores)
        .max(1);
    buffer.truncate(written);

    buffer
        .into_iter()
        .map(|info| CpuTimes {
            idle: info.IdleTime as u64,
            kernel: info.KernelTime as u64,
            user: info.UserTime as u64,
        })
        .collect()
}

/// Uncapped processor performance relative to nominal speed. Keep this
/// rate query on the sampler thread for the lifetime of the detail surface.
pub struct ProcessorPerformance {
    query: PdhQuery,
    counter: PdhCounter,
    cores: Vec<f64>,
    primed: bool,
}

impl ProcessorPerformance {
    pub fn open() -> Option<Self> {
        let query = PdhQuery::open()?;
        let counter = query.add_english(r"\Processor Information(*)\% Processor Performance")?;
        Some(Self {
            query,
            counter,
            cores: Vec::new(),
            primed: false,
        })
    }

    /// The total includes all processors. Map numeric instances by name
    /// rather than by enumeration order. Zero means no usable core reading.
    pub fn sample(&mut self, count: usize, gap: bool) -> Option<(Option<f64>, &[f64])> {
        let ready = self.primed && !gap;
        self.primed = self.query.collect();
        if !self.primed || !ready {
            return None;
        }
        self.cores.resize(count, 0.0);
        self.cores.fill(0.0);
        let mut total = None;
        let mut multiple_nodes = false;
        self.counter.visit_uncapped(|name, value| {
            if name.iter().copied().eq("_Total".encode_utf16()) {
                total = Some(value);
            } else if let Some((node, index)) = processor_instance(name) {
                if node != 0 {
                    multiple_nodes = true;
                } else if let Some(slot) = self.cores.get_mut(index) {
                    *slot = value;
                }
            }
        })?;
        // Processor Information numbers cores within a node. Without a
        // topology map, keep the power API's core order on NUMA machines.
        let cores = if multiple_nodes {
            &[][..]
        } else {
            self.cores.as_slice()
        };
        Some((total, cores))
    }
}

fn processor_instance(name: &[u16]) -> Option<(usize, usize)> {
    fn number(digits: &[u16]) -> Option<usize> {
        if digits.is_empty() {
            return None;
        }
        digits.iter().try_fold(0usize, |n, &ch| {
            let d = ch.checked_sub(u16::from(b'0'))?;
            if d > 9 {
                return None;
            }
            n.checked_mul(10)?.checked_add(usize::from(d))
        })
    }
    let comma = name.iter().position(|&ch| ch == u16::from(b','))?;
    Some((number(&name[..comma])?, number(&name[comma + 1..])?))
}

/// Power-management clock per logical core. Some drivers report a
/// requested power state here even when hardware boosts above it.
///
/// Returns an empty vector if the power subsystem refuses the query. A zero
/// entry means the core did not report a clock; callers should hide it.
pub fn per_core_mhz() -> Vec<u32> {
    let cores = logical_core_count() as usize;
    let mut buffer = vec![PROCESSOR_POWER_INFORMATION::default(); cores];
    let bytes = (cores * size_of::<PROCESSOR_POWER_INFORMATION>()) as u32;

    // SAFETY: no input buffer; the output buffer is `bytes` long and aligned
    // for `PROCESSOR_POWER_INFORMATION`.
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(buffer.as_mut_ptr().cast()),
            bytes,
        )
    };
    if status.0 < 0 {
        return Vec::new();
    }

    buffer.into_iter().map(|info| info.CurrentMhz).collect()
}

/// Average of the reported per-core clocks, ignoring cores reporting zero.
pub fn average_mhz(values: &[u32]) -> Option<u32> {
    let (total, count) = values
        .iter()
        .filter(|mhz| **mhz > 0)
        .fold((0u64, 0u64), |(total, count), mhz| {
            (total + *mhz as u64, count + 1)
        });
    total.checked_div(count).map(|average| average as u32)
}

/// Average current core clock in MHz, as reported by the power subsystem.
pub fn current_mhz() -> Option<u32> {
    average_mhz(&per_core_mhz())
}

/// Processor marketing name from the registry, e.g. "AMD Ryzen 7 7840U …".
pub fn processor_name() -> Option<String> {
    let registry = registry_name();
    let result = registry.as_deref().and_then(clean_name);
    if result.is_some() {
        return result;
    }
    #[cfg(target_arch = "x86_64")]
    {
        brand_string().as_deref().and_then(clean_name)
    }
    #[cfg(not(target_arch = "x86_64"))]
    None
}

fn clean_name(name: &str) -> Option<String> {
    let name = name
        .trim_matches('\0')
        .replace(['®', '™'], "")
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let normalized = name.to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "" | "intel"
            | "genuineintel"
            | "unknown"
            | "processor"
            | "cpu"
            | "intel processor"
            | "genuine intel cpu"
    ) || normalized.starts_with("intel64 family ")
        || normalized.starts_with("x86 family ")
        || normalized.starts_with("genuine intel cpu 0000")
    {
        return None;
    }
    Some(name)
}

#[cfg(target_arch = "x86_64")]
#[allow(unused_unsafe)] // The intrinsic was unsafe on the workspace MSRV.
fn brand_string() -> Option<String> {
    use std::arch::x86_64::__cpuid;
    // SAFETY: x86-64 always supports CPUID. Check the highest extended
    // leaf before asking the processor for its three brand-string chunks.
    if unsafe { __cpuid(0x8000_0000) }.eax < 0x8000_0004 {
        return None;
    }
    let mut bytes = Vec::with_capacity(48);
    for leaf in 0x8000_0002..=0x8000_0004 {
        // SAFETY: all three leaves are supported as checked above.
        let part = unsafe { __cpuid(leaf) };
        for word in [part.eax, part.ebx, part.ecx, part.edx] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    String::from_utf8(bytes).ok()
}

fn registry_name() -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut size = (buffer.len() * size_of::<u16>()) as u32;

    // SAFETY: static key/value names; the buffer is `size` bytes and the output
    // size is a valid out-parameter.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            CPU_KEY,
            CPU_NAME_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }

    let length = (size as usize / size_of::<u16>()).min(buffer.len());
    let name = String::from_utf16_lossy(&buffer[..length]);
    let name = name.trim_matches('\0').trim();
    (!name.is_empty()).then(|| String::from(name))
}

/// Nominal base clock in MHz from the registry.
pub fn base_mhz() -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;

    // SAFETY: static key/value names; `value` and `size` are valid DWORD
    // out-parameters.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            CPU_KEY,
            CPU_BASE_VALUE,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    (status.is_ok() && (100..=10_000).contains(&value)).then_some(value)
}

/// Read once. CPU sets identify SMT siblings by group and core, not by
/// adjacent processor numbers. Never infer core type from a model suffix.
pub fn topology() -> statline_core::model::CpuTopology {
    use windows::Win32::System::SystemInformation::{
        CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
    };
    let fallback = statline_core::model::CpuTopology {
        logical: logical_core_count() as usize,
        ..Default::default()
    };
    let mut bytes = 0;
    // SAFETY: null buffer and zero size request only the required byte count.
    unsafe {
        let _ = GetSystemCpuSetInformation(None, 0, &mut bytes, None, None);
    }
    if bytes == 0 || bytes > 4 * 1024 * 1024 {
        return fallback;
    }
    let mut data = vec![0u64; (bytes as usize).div_ceil(8)];
    let capacity = bytes;
    // SAFETY: the u64 buffer is aligned for CPU set records and covers capacity bytes.
    if !unsafe {
        GetSystemCpuSetInformation(
            Some(data.as_mut_ptr().cast()),
            capacity,
            &mut bytes,
            None,
            None,
        )
    }
    .as_bool()
        || bytes > capacity
    {
        return fallback;
    }
    let mut sets = Vec::new();
    let mut offset = 0;
    while offset < bytes as usize {
        let remaining = bytes as usize - offset;
        if remaining < size_of::<SYSTEM_CPU_SET_INFORMATION>() {
            return fallback;
        }
        // SAFETY: the size check covers the complete fixed record. Use an
        // unaligned copy because each entry has its own byte stride.
        let record = unsafe {
            data.as_ptr()
                .cast::<u8>()
                .add(offset)
                .cast::<SYSTEM_CPU_SET_INFORMATION>()
                .read_unaligned()
        };
        if !(size_of::<SYSTEM_CPU_SET_INFORMATION>()..=remaining).contains(&(record.Size as usize))
        {
            return fallback;
        }
        offset += record.Size as usize;
        if record.Type == CpuSetInformation {
            // SAFETY: Type selects the CpuSet union arm.
            let set = unsafe { record.Anonymous.CpuSet };
            sets.push((set.Group, set.CoreIndex, set.EfficiencyClass));
        }
    }
    summarize(&sets).unwrap_or(fallback)
}

fn summarize(sets: &[(u16, u8, u8)]) -> Option<statline_core::model::CpuTopology> {
    use std::collections::BTreeMap;
    let mut cores = BTreeMap::new();
    for &(group, core, class) in sets {
        if cores
            .insert((group, core), class)
            .is_some_and(|previous| previous != class)
        {
            return None;
        }
    }
    let mut classes = BTreeMap::<u8, usize>::new();
    for class in cores.values() {
        *classes.entry(*class).or_default() += 1;
    }
    let low = *classes.first_key_value()?.1;
    let high = *classes.last_key_value()?.1;
    Some(statline_core::model::CpuTopology {
        logical: sets.len(),
        physical: Some(cores.len()),
        hybrid: (classes.len() == 2).then_some((high, low)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "manual release timing with hardware counters"]
    fn time_processor_performance() {
        let mut query = ProcessorPerformance::open().expect("processor performance");
        let count = logical_core_count() as usize;
        assert!(query.sample(count, false).is_none());
        std::thread::sleep(std::time::Duration::from_millis(1000));
        println!(
            "Performance relative to nominal: {:?}",
            query.sample(count, false)
        );
        assert!(query.sample(count, true).is_none());
        let start = std::time::Instant::now();
        for _ in 0..200 {
            std::hint::black_box(query.sample(count, false));
        }
        println!("Mean clock query time: {:?}", start.elapsed() / 200);
    }

    #[test]
    fn processor_instance_uses_node_and_index_and_skips_totals() {
        let parse = |s: &str| processor_instance(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(parse("0,10"), Some((0, 10)));
        assert_eq!(parse("2,1"), Some((2, 1)));
        for name in [
            "_Total",
            "0,_Total",
            "0,",
            ",2",
            "0,0,1",
            "-1,0",
            "0,999999999999999999999",
        ] {
            assert_eq!(parse(name), None);
        }
    }

    #[test]
    fn hybrid_counts_siblings_once_and_keeps_groups_separate() {
        let t = summarize(&[(0, 0, 9), (0, 0, 9), (0, 1, 1), (1, 0, 1)]).unwrap();
        assert_eq!(
            (t.logical, t.physical, t.hybrid),
            (4, Some(3), Some((1, 2)))
        );
        assert_eq!(
            summarize(&[(0, 0, 0), (0, 1, 1), (0, 2, 2)])
                .unwrap()
                .hybrid,
            None
        );
        assert_eq!(summarize(&[(0, 0, 2), (0, 0, 3)]), None);
        assert!(topology().logical > 0);
    }

    #[test]
    fn intel_names_keep_sku_and_reject_generic_registry_values() {
        assert_eq!(
            clean_name("13th Gen Intel(R) Core(TM)   i7-13700HX ").as_deref(),
            Some("13th Gen Intel Core i7-13700HX")
        );
        assert_eq!(
            clean_name("Intel® Core™ Ultra 7  155H").as_deref(),
            Some("Intel Core Ultra 7 155H")
        );
        assert!(clean_name("Intel64 Family 6 Model 183").is_none());
        assert!(clean_name("GenuineIntel").is_none());
    }

    #[test]
    fn reports_at_least_one_core() {
        assert!(logical_core_count() >= 1);
    }

    #[test]
    fn system_times_are_monotonic_and_nonzero() {
        let first = system_times().expect("GetSystemTimes");
        std::thread::sleep(std::time::Duration::from_millis(50));
        let second = system_times().expect("GetSystemTimes");
        assert!(second.idle >= first.idle);
        assert!(second.kernel >= first.kernel);
        assert!(second.user >= first.user);
        assert!(second.kernel > 0);
    }

    #[test]
    fn per_core_count_matches_logical_processors() {
        let cores = per_core_times();
        assert!(!cores.is_empty());
        assert!(cores.len() <= logical_core_count() as usize);
    }

    #[test]
    fn mhz_is_plausible_when_reported() {
        if let Some(mhz) = current_mhz() {
            assert!(mhz > 100, "implausible clock: {mhz} MHz");
            assert!(mhz < 10_000, "implausible clock: {mhz} MHz");
        }
    }

    #[test]
    fn processor_identity_queries_are_plausible() {
        if let Some(name) = processor_name() {
            assert!(!name.is_empty());
            assert!(!name.contains('\0'));
        }
        if let Some(mhz) = base_mhz() {
            assert!(
                (100..=10_000).contains(&mhz),
                "implausible base clock: {mhz}"
            );
        }
    }

    #[test]
    fn average_clock_ignores_zero_entries() {
        assert_eq!(average_mhz(&[0, 3000, 1000]), Some(2000));
        assert_eq!(average_mhz(&[0, 0]), None);
        assert_eq!(average_mhz(&[]), None);
    }

    #[test]
    fn per_core_clocks_are_plausible_when_reported() {
        let values = per_core_mhz();
        assert!(values.len() <= logical_core_count() as usize);
        for mhz in values.into_iter().filter(|mhz| *mhz > 0) {
            assert!(mhz > 100 && mhz < 10_000, "implausible clock: {mhz} MHz");
        }
    }

    #[test]
    fn filetime_conversion_combines_halves() {
        let value = FILETIME {
            dwLowDateTime: 0x0000_0001,
            dwHighDateTime: 0x0000_0002,
        };
        assert_eq!(filetime_to_u64(value), 0x0000_0002_0000_0001);
    }
}
