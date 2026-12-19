//! The system process table: PID, image name, CPU time and working set.
//!
//! `NtQuerySystemInformation(SystemProcessInformation)` returns a linked list of
//! variable-length entries in one buffer. The buffer is owned by the caller and
//! reused across samples, because this query allocates in the kernel.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::Once;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::UNICODE_STRING;
use windows::Win32::System::Threading::GetCurrentProcessId;

const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const INITIAL_BYTES: usize = 256 * 1024;
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Windows image names are far shorter; this also bounds a corrupt length.
const MAX_NAME_UNITS: usize = 260;

/// One process as reported by the kernel, in 100 ns CPU ticks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawProcess {
    pub pid: u32,
    pub name: String,
    /// Creation FILETIME identifies the process even when Windows recycles a PID.
    pub creation_time_100ns: u64,
    /// User + kernel time consumed since the process started.
    pub cpu_time_100ns: u64,
    /// Resident memory exclusive to this process.
    pub working_set_bytes: u64,
    /// Live thread count from the kernel entry.
    pub threads: u32,
}

/// The documented prefix of `SYSTEM_PROCESS_INFORMATION`.
///
/// The windows-rs binding replaces the CPU-time fields with `Reserved1`, so the
/// layout is spelled out here. `repr(C)` gives the same padding the kernel uses
/// on every supported target, which keeps the field offsets honest.
#[repr(C)]
struct ProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    unique_process_id: usize,
}

static WARNED: Once = Once::new();

/// Fill `out` with the current process table, reusing `buffer` for the query.
///
/// Returns `false` on query failure or an incomplete table. Unnamed processes
/// (Idle) are skipped. Reuse the last successful buffer size and name storage.
pub fn processes(buffer: &mut Vec<u64>, out: &mut Vec<RawProcess>) -> bool {
    let mut bytes = std::mem::size_of_val(buffer.as_slice()).clamp(INITIAL_BYTES, MAX_BYTES);
    for _ in 0..3 {
        if buffer.len() * size_of::<u64>() < bytes {
            buffer.resize(bytes.div_ceil(size_of::<u64>()), 0);
        }

        let mut needed = 0u32;
        // SAFETY: the buffer can hold at least `bytes` bytes starting at an
        // 8-byte-aligned pointer; the kernel writes at most `bytes` and reports
        // its requirement in `needed`.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast::<c_void>(),
                bytes as u32,
                &mut needed,
            )
        };

        if status.0 >= 0 {
            if needed as usize <= bytes && parse(buffer, needed as usize, out) {
                return true;
            }
            WARNED.call_once(|| log::warn!("incomplete process table"));
            break;
        }
        if status.0 as u32 != STATUS_INFO_LENGTH_MISMATCH {
            WARNED.call_once(|| {
                log::warn!("process table query failed with status 0x{:08X}", status.0);
            });
            break;
        }
        // The kernel reports the size it wants; leave headroom for processes
        // that start between the two calls.
        let wanted = needed as usize;
        if wanted == 0 || wanted > MAX_BYTES || wanted <= bytes {
            break;
        }
        bytes = (wanted + 64 * 1024).min(MAX_BYTES);
    }
    WARNED.call_once(|| log::warn!("process table exceeded query limits"));
    out.clear();
    false
}

/// PID of the calling process, for tests and for marking our own row.
pub fn current_pid() -> u32 {
    // SAFETY: no arguments, no pointers.
    unsafe { GetCurrentProcessId() }
}

/// Walk the linked list the kernel wrote into `buffer`.
fn parse(buffer: &[u64], total_bytes: usize, out: &mut Vec<RawProcess>) -> bool {
    if total_bytes > std::mem::size_of_val(buffer) {
        return false;
    }
    let base = buffer.as_ptr().cast::<u8>();
    let mut offset = 0usize;
    let mut count = 0usize;

    loop {
        let remaining = total_bytes - offset;
        if remaining < size_of::<ProcessInformation>() {
            return false;
        }

        // SAFETY: `offset` is inside the buffer and leaves room for the whole
        // prefix. Entries are 8-byte aligned by the kernel, but `read_unaligned`
        // keeps this sound even if a future build changes that.
        let entry = unsafe {
            base.add(offset)
                .cast::<ProcessInformation>()
                .read_unaligned()
        };

        let next = entry.next_entry_offset as usize;
        if next != 0 && !(size_of::<ProcessInformation>()..=remaining).contains(&next) {
            return false;
        }

        if entry.unique_process_id != 0 && entry.image_name.Length != 0 {
            let name = &entry.image_name;
            let len = name.Length as usize;
            let pos = (name.Buffer.0 as usize).wrapping_sub(base as usize);
            if pos > total_bytes || len > total_bytes - pos || pos % 2 != 0 || len % 2 != 0 {
                return false;
            }
            // SAFETY: the range lies within the initialized query result and is
            // aligned for UTF-16. Derive the pointer from the checked buffer.
            let units = unsafe {
                std::slice::from_raw_parts(
                    base.add(pos).cast::<u16>(),
                    (len / 2).min(MAX_NAME_UNITS),
                )
            };
            if count == out.len() {
                out.push(RawProcess::default());
            }
            let row = &mut out[count];
            row.name.clear();
            row.name.extend(
                char::decode_utf16(units.iter().copied())
                    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
            );
            row.pid = entry.unique_process_id as u32;
            row.creation_time_100ns = entry.create_time.max(0) as u64;
            row.cpu_time_100ns = entry.user_time.max(0) as u64 + entry.kernel_time.max(0) as u64;
            row.working_set_bytes = entry.working_set_private_size.max(0) as u64;
            row.threads = entry.number_of_threads;
            count += 1;
        }
        if next == 0 {
            out.truncate(count);
            return count != 0;
        }
        offset += next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_returns_a_plausible_process_table() {
        let mut buffer = Vec::new();
        let mut out = Vec::new();
        assert!(processes(&mut buffer, &mut out));
        assert!(out.len() > 4, "expected a populated process table");

        let me = current_pid();
        assert!(
            out.iter().any(|entry| entry.pid == me
                && entry.creation_time_100ns > 0
                && entry.working_set_bytes > 0),
            "the calling process must be in the table"
        );
        assert!(out.iter().all(|entry| !entry.name.is_empty()));
        assert!(out.iter().any(|entry| entry.working_set_bytes > 0));
        assert!(
            out.iter().any(|entry| entry.threads > 1),
            "some process must report more than one thread"
        );
    }

    #[test]
    fn buffer_is_reused_and_output_is_cleared() {
        let mut buffer = Vec::new();
        let mut out = vec![RawProcess::default()];
        assert!(processes(&mut buffer, &mut out));
        assert!(out.len() > 1);
        assert!(buffer.capacity() >= INITIAL_BYTES / size_of::<u64>());
        let mut second = Vec::new();
        assert!(processes(&mut buffer, &mut second));
        assert!(second.iter().any(|entry| entry.pid == current_pid()));
    }

    #[test]
    fn parse_rejects_truncated_or_malformed_entries() {
        let mut buffer = [0u64; 32];
        let mut rows = Vec::new();
        assert!(!parse(
            &buffer,
            size_of::<ProcessInformation>() - 1,
            &mut rows
        ));
        buffer[0] = 1;
        assert!(!parse(&buffer, 256, &mut rows));
        buffer[0] = 512;
        assert!(!parse(&buffer, 256, &mut rows));
    }
}
