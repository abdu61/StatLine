//! Minimal PDH wrapper.
//!
//! Two rules matter here:
//! - Counters are added with `PdhAddEnglishCounterW`, so counter paths are
//!   never localized ("% Disk Time" stays correct on a German or Japanese
//!   Windows).
//! - One query is opened at startup and reused; the sampler never re-opens
//!   handles per tick.

use crate::to_wide;
use std::cell::RefCell;

use windows::Win32::System::Performance::{
    PDH_FMT, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER,
    PDH_HQUERY, PDH_RAW_COUNTER_ITEM_W, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhGetRawCounterArrayW,
    PdhOpenQueryA,
};
use windows::core::{PCSTR, PCWSTR};

/// `PDH_MORE_DATA`: the caller's buffer was too small, size has been updated.
const PDH_MORE_DATA: u32 = 0x8000_07D2;

// Both PDH_CSTATUS_VALID_DATA and PDH_CSTATUS_NEW_DATA carry valid values.
fn valid(status: u32) -> bool {
    matches!(status, 0 | 1)
}

/// An open PDH query. Closes itself on drop.
pub struct PdhQuery {
    handle: PDH_HQUERY,
}

impl PdhQuery {
    /// Open a query against the local machine.
    pub fn open() -> Option<Self> {
        let mut handle = PDH_HQUERY::default();
        // SAFETY: no data source (local machine) and a valid out-parameter.
        // The `A` variant is used only because the source name is null.
        let status = unsafe { PdhOpenQueryA(PCSTR::null(), 0, &mut handle) };
        if status == 0 {
            Some(Self { handle })
        } else {
            None
        }
    }

    /// Add a counter using its English path, e.g. `\PhysicalDisk(_Total)\Disk Read Bytes/sec`.
    ///
    /// Wildcards are allowed; read them with [`PdhCounter::values`].
    pub fn add_english(&self, path: &str) -> Option<PdhCounter> {
        let wide = to_wide(path.as_ref());
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: the path is NUL-terminated and outlives the call.
        let status =
            unsafe { PdhAddEnglishCounterW(self.handle, PCWSTR(wide.as_ptr()), 0, &mut counter) };
        if status == 0 {
            Some(PdhCounter {
                handle: counter,
                buffer: RefCell::default(),
            })
        } else {
            None
        }
    }

    /// Refresh every counter in the query. Rate counters need two collections
    /// before they report anything meaningful.
    pub fn collect(&self) -> bool {
        // SAFETY: `handle` was returned by PdhOpenQuery and is still open.
        unsafe { PdhCollectQueryData(self.handle) == 0 }
    }
}

impl Drop for PdhQuery {
    fn drop(&mut self) {
        // SAFETY: `handle` is owned by this struct and closed exactly once.
        unsafe {
            let _ = PdhCloseQuery(self.handle);
        }
    }
}

/// A counter that belongs to a [`PdhQuery`].
pub struct PdhCounter {
    handle: PDH_HCOUNTER,
    buffer: RefCell<Vec<u64>>,
}

impl PdhCounter {
    /// Formatted value as a double, or `None` when PDH has no valid data yet.
    pub fn value(&self) -> Option<f64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: `handle` belongs to a live query; `value` is a valid out-param.
        let status =
            unsafe { PdhGetFormattedCounterValue(self.handle, PDH_FMT_DOUBLE, None, &mut value) };
        if status != 0 || !valid(value.CStatus) {
            return None;
        }
        // SAFETY: PDH_FMT_DOUBLE was requested, so the double member is active.
        Some(unsafe { value.Anonymous.doubleValue })
    }

    /// Every valid instance value for a wildcard counter.
    pub fn values(&self) -> Option<Vec<f64>> {
        let mut values = Vec::new();
        self.visit(|_, value| values.push(value))?;
        Some(values)
    }

    /// Array order may change between collections. Keep the name for joins.
    pub fn named_values(&self) -> Option<Vec<(String, f64)>> {
        let mut values = Vec::new();
        self.visit(|name, value| values.push((String::from_utf16_lossy(name), value)))?;
        Some(values)
    }

    /// Borrow each valid instance from the reusable array. GPU queries can
    /// contain thousands of idle engines, so avoid allocating their names.
    pub(super) fn visit(&self, row: impl FnMut(&[u16], f64)) -> Option<()> {
        self.visit_formatted(PDH_FMT_DOUBLE, row)
    }

    /// Processor performance is relative to nominal frequency. A boosted
    /// processor can legitimately exceed 100% of nominal.
    pub(super) fn visit_uncapped(&self, row: impl FnMut(&[u16], f64)) -> Option<()> {
        // pdh.h defines this modifier, which is absent in windows 0.62.
        const PDH_FMT_NOCAP100: u32 = 0x8000;
        self.visit_formatted(PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100), row)
    }

    /// For physical-disk byte rates, FirstValue is the integer byte count
    /// used to calculate the rate. Keep it exact even past 2^53 bytes.
    pub(super) fn raw_total(&self) -> Option<u64> {
        let mut buffer = self.buffer.try_borrow_mut().ok()?;
        let count = fill_array(&mut buffer, |size, count, target| {
            // SAFETY: live counter, valid outputs and the sized, aligned
            // buffer supplied by fill_array (null for a size query).
            unsafe { PdhGetRawCounterArrayW(self.handle, size, count, target) }
        })?;
        let items = buffer.as_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        for index in 0..count {
            // SAFETY: fill_array checked that all returned PDH items fit.
            let item = unsafe { &*items.add(index) };
            if item.szName.is_null() {
                continue;
            }
            // SAFETY: PDH returned a NUL-terminated name inside this live buffer.
            let name = unsafe { item.szName.as_wide() };
            if is_total(name) {
                return raw_bytes(item.RawValue.CStatus, item.RawValue.FirstValue);
            }
        }
        None
    }

    fn visit_formatted(&self, format: PDH_FMT, mut row: impl FnMut(&[u16], f64)) -> Option<()> {
        let mut buffer = self.buffer.try_borrow_mut().ok()?;
        let count = fill_array(&mut buffer, |size, count, target| {
            // SAFETY: a missing target requests the size. Otherwise the u64
            // buffer is 8-byte aligned and has the advertised byte length.
            unsafe { PdhGetFormattedCounterArrayW(self.handle, format, size, count, target) }
        })?;
        let items = buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        for index in 0..count {
            // SAFETY: PDH initialized these count items in the live buffer.
            let item = unsafe { &*items.add(index) };
            if !valid(item.FmtValue.CStatus) {
                continue;
            }
            // SAFETY: PDH_FMT_DOUBLE selects the double union member.
            let value = unsafe { item.FmtValue.Anonymous.doubleValue };
            if !value.is_finite() {
                continue;
            }
            let name = if item.szName.is_null() {
                &[][..]
            } else {
                // SAFETY: the NUL-terminated instance name belongs to the
                // live PDH array and the closure can only borrow it.
                unsafe { item.szName.as_wide() }
            };
            row(name, value);
        }
        Some(())
    }
}

/// Share the aligned scratch buffer between raw and formatted wildcard
/// reads. An undersized non-null buffer may not return a reliable size,
/// so retry with a null target before growing it.
fn fill_array<T>(
    buffer: &mut Vec<u64>,
    read: impl Fn(&mut u32, &mut u32, Option<*mut T>) -> u32,
) -> Option<usize> {
    const { assert!(align_of::<T>() <= align_of::<u64>() && size_of::<T>() > 0) }
    for _ in 0..3 {
        let mut count = 0u32;
        let bytes = std::mem::size_of_val(buffer.as_slice());
        let mut size = u32::try_from(bytes).ok()?;
        let target = (!buffer.is_empty()).then_some(buffer.as_mut_ptr().cast::<T>());
        let status = read(&mut size, &mut count, target);
        if status == PDH_MORE_DATA {
            if target.is_some() {
                buffer.clear();
            } else {
                buffer.resize(size.div_ceil(8) as usize, 0);
            }
            continue;
        }
        let count = count as usize;
        return (status == 0 && count <= bytes / size_of::<T>()).then_some(count);
    }
    None
}

pub(super) fn is_total(name: &[u16]) -> bool {
    name.len() == 6
        && name.iter().zip(b"_total").all(|(&unit, expected)| {
            u8::try_from(unit).is_ok_and(|c| c.eq_ignore_ascii_case(expected))
        })
}

fn raw_bytes(status: u32, value: i64) -> Option<u64> {
    if valid(status) {
        u64::try_from(value).ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_counters_reject_bad_status_and_preserve_exact_values_and_resets() {
        assert_eq!(raw_bytes(1, (1 << 54) + 7), Some((1 << 54) + 7));
        assert_eq!(raw_bytes(0, 0), Some(0));
        assert_eq!(raw_bytes(0, -1), None);
        assert_eq!(raw_bytes(0xC000_0BBA, 42), None);
        assert!(is_total(&"_Total".encode_utf16().collect::<Vec<_>>()));
        assert!(is_total(&"_total".encode_utf16().collect::<Vec<_>>()));
        assert!(!is_total(&"0 C:".encode_utf16().collect::<Vec<_>>()));
    }

    #[test]
    fn new_and_unchanged_counter_data_are_valid() {
        assert!(valid(0));
        assert!(valid(1));
        assert!(!valid(0xC000_0BBA));
    }

    #[test]
    fn opens_a_query_and_reads_a_counter() {
        let query = PdhQuery::open().expect("PdhOpenQuery");
        let counter = query
            .add_english("\\System\\Processes")
            .expect("add English counter");
        assert!(query.collect());
        let value = counter.value().expect("process count");
        assert!(value > 0.0);
    }

    /// A virtual machine may expose no GPU counters at all. The contract is "add
    /// it or return None", never "panic", so assert that and only check values
    /// when the counter exists.
    #[test]
    fn reads_wildcard_instances() {
        let query = PdhQuery::open().expect("PdhOpenQuery");
        let Some(counter) = query.add_english("\\GPU Engine(*)\\Utilization Percentage") else {
            // No GPU counters on this machine (VM, or a driver without them).
            return;
        };
        assert!(query.collect());
        if let Some(values) = counter.values() {
            assert!(values.iter().all(|v| *v >= 0.0));
        }
    }

    #[test]
    fn named_values_keeps_the_total_instance_name() {
        let query = PdhQuery::open().expect("PdhOpenQuery");
        let Some(counter) = query.add_english("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec") else {
            // No physical-disk counters exposed; nothing to assert.
            return;
        };
        assert!(query.collect());
        if let Some(values) = counter.named_values() {
            assert!(
                values.iter().any(|(name, _)| name == "_Total"),
                "the aggregate instance must keep its name"
            );
        }
    }

    #[test]
    fn unknown_counter_path_is_rejected() {
        let query = PdhQuery::open().expect("PdhOpenQuery");
        assert!(query.add_english("\\Not A Real Object\\Nope").is_none());
    }
}
