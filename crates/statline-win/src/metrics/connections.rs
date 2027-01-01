//! Established TCP connections, queried locally only while Network is open.
//! Byte counters are optional. Windows requires per-connection opt-in for
//! EStats Data. This reader never enables collection or opens a socket.

use std::collections::{HashMap, hash_map::RandomState};
use std::hash::BuildHasher;
use std::mem::{offset_of, size_of_val};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NOT_SUPPORTED, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetPerTcp6ConnectionEStats, GetPerTcpConnectionEStats,
    MIB_TCP_STATE_ESTAB, MIB_TCP6ROW, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
    MIB_TCPROW_LH, MIB_TCPROW_LH_0, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    TCP_ESTATS_DATA_ROD_v0, TCP_ESTATS_DATA_RW_v0, TCP_TABLE_OWNER_PID_CONNECTIONS,
    TcpConnectionEstatsData,
};
use windows::Win32::Networking::WinSock::{
    ADDRESS_FAMILY, AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0,
};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TcpActivity {
    pub connections: u32,
    pub rx_bytes_per_sec: Option<f64>,
    pub tx_bytes_per_sec: Option<f64>,
}

/// Only byte counts and per-run opaque connection keys survive a sample.
/// Raw table contents are cleared immediately, including on read errors.
#[derive(Default)]
pub struct ConnectionState {
    buffer: Vec<u32>,
    keys: RandomState,
    previous: HashMap<u64, Bytes>,
    current: HashMap<u64, Bytes>,
    last: Option<Instant>,
    by_pid: HashMap<u32, TcpActivity>,
}

#[derive(Clone, Copy)]
struct Bytes {
    rx: u64,
    tx: u64,
}

impl ConnectionState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Counts and TCP payload rates by owning PID. An empty map means the
    /// query worked and no remote, established connections were found.
    pub fn sample(&mut self, now: Instant) -> Option<&HashMap<u32, TcpActivity>> {
        let seconds = self
            .last
            .and_then(|at| now.checked_duration_since(at))
            .filter(|d| !d.is_zero() && *d <= Duration::from_secs(15))
            .map(|d| d.as_secs_f64());
        self.by_pid.clear();
        self.current.clear();

        // Limit the extra per-connection syscalls on machines with many
        // connections. Counts always cover the full tables.
        let mut remaining = 512;
        let mut any = false;
        for family in [AF_INET, AF_INET6] {
            let result = self.read_family(family, seconds, &mut remaining);
            self.buffer.fill(0);
            let Some(supported) = result else {
                self.reset();
                return None;
            };
            any |= supported;
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        self.current.clear();
        self.last = Some(now);
        any.then_some(&self.by_pid)
    }

    fn read_family(
        &mut self,
        family: ADDRESS_FAMILY,
        seconds: Option<f64>,
        remaining: &mut usize,
    ) -> Option<bool> {
        if !read_table(&mut self.buffer, family)? {
            return Some(false);
        }
        let mut visit = |pid, key, row| {
            let bytes = if *remaining > 0 {
                *remaining -= 1;
                read_bytes(row)
            } else {
                None
            };
            if let Some(bytes) = bytes {
                self.current.insert(key, bytes);
            }
            let previous = self.previous.get(&key).copied();
            self.by_pid
                .entry(pid)
                .or_default()
                .add(previous, bytes, seconds);
        };
        if family == AF_INET {
            // SAFETY: AF_INET and OWNER_PID_CONNECTIONS return the IPv4
            // OWNER_PID layout. All fields are DWORDs, aligned as the buffer.
            let table = unsafe {
                rows::<MIB_TCPROW_OWNER_PID>(
                    &self.buffer,
                    offset_of!(MIB_TCPTABLE_OWNER_PID, table),
                )
            }?;
            for r in table {
                if !remote4(r) {
                    continue;
                }
                let pid = r.dwOwningPid;
                let key = self.keys.hash_one((
                    4u8,
                    pid,
                    r.dwLocalAddr,
                    r.dwLocalPort,
                    r.dwRemoteAddr,
                    r.dwRemotePort,
                ));
                visit(
                    pid,
                    key,
                    Endpoint::V4(MIB_TCPROW_LH {
                        Anonymous: MIB_TCPROW_LH_0 { dwState: r.dwState },
                        dwLocalAddr: r.dwLocalAddr,
                        dwLocalPort: r.dwLocalPort,
                        dwRemoteAddr: r.dwRemoteAddr,
                        dwRemotePort: r.dwRemotePort,
                    }),
                );
            }
        } else {
            // SAFETY: AF_INET6 and OWNER_PID_CONNECTIONS return the IPv6
            // OWNER_PID layout. Only BYTE arrays and DWORD fields are present.
            let table = unsafe {
                rows::<MIB_TCP6ROW_OWNER_PID>(
                    &self.buffer,
                    offset_of!(MIB_TCP6TABLE_OWNER_PID, table),
                )
            }?;
            for r in table {
                if !remote6(r) {
                    continue;
                }
                let pid = r.dwOwningPid;
                let key = self.keys.hash_one((
                    6u8,
                    pid,
                    r.ucLocalAddr,
                    r.dwLocalScopeId,
                    r.dwLocalPort,
                    r.ucRemoteAddr,
                    r.dwRemoteScopeId,
                    r.dwRemotePort,
                ));
                visit(
                    pid,
                    key,
                    Endpoint::V6(MIB_TCP6ROW {
                        State: MIB_TCP_STATE_ESTAB,
                        LocalAddr: IN6_ADDR {
                            u: IN6_ADDR_0 {
                                Byte: r.ucLocalAddr,
                            },
                        },
                        RemoteAddr: IN6_ADDR {
                            u: IN6_ADDR_0 {
                                Byte: r.ucRemoteAddr,
                            },
                        },
                        dwLocalScopeId: r.dwLocalScopeId,
                        dwRemoteScopeId: r.dwRemoteScopeId,
                        dwLocalPort: r.dwLocalPort,
                        dwRemotePort: r.dwRemotePort,
                    }),
                );
            }
        }
        Some(true)
    }
}

impl TcpActivity {
    fn add(&mut self, previous: Option<Bytes>, current: Option<Bytes>, seconds: Option<f64>) {
        // Unknown for one connection makes the per-PID sum unknown too.
        if self.connections == 0 {
            self.rx_bytes_per_sec = Some(0.0);
            self.tx_bytes_per_sec = Some(0.0);
        }
        self.connections += 1;
        let delta = previous.zip(current).and_then(|(old, new)| {
            Some((
                new.rx.checked_sub(old.rx)?,
                new.tx.checked_sub(old.tx)?,
                seconds?,
            ))
        });
        if let Some((rx, tx, seconds)) = delta {
            self.rx_bytes_per_sec = self.rx_bytes_per_sec.map(|v| v + rx as f64 / seconds);
            self.tx_bytes_per_sec = self.tx_bytes_per_sec.map(|v| v + tx as f64 / seconds);
        } else {
            self.rx_bytes_per_sec = None;
            self.tx_bytes_per_sec = None;
        }
    }
}

fn remote4(r: &MIB_TCPROW_OWNER_PID) -> bool {
    let peer = Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes());
    r.dwState == MIB_TCP_STATE_ESTAB.0 as u32
        && r.dwOwningPid != 0
        && r.dwRemoteAddr != r.dwLocalAddr
        && !peer.is_loopback()
        && !peer.is_unspecified()
}

fn remote6(r: &MIB_TCP6ROW_OWNER_PID) -> bool {
    let peer = Ipv6Addr::from(r.ucRemoteAddr);
    r.dwState == MIB_TCP_STATE_ESTAB.0 as u32
        && r.dwOwningPid != 0
        && r.ucRemoteAddr != r.ucLocalAddr
        && !peer.is_loopback()
        && !peer.is_unspecified()
        && !peer.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
}

/// Grow only on demand, with slack for a changing table between calls.
fn read_table(buffer: &mut Vec<u32>, family: ADDRESS_FAMILY) -> Option<bool> {
    for _ in 0..4 {
        let mut size = u32::try_from(size_of_val(buffer.as_slice())).ok()?;
        let data = (!buffer.is_empty()).then(|| buffer.as_mut_ptr().cast());
        // SAFETY: data is null on the size probe or points into the writable
        // DWORD-aligned buffer of exactly size bytes. No pointer escapes.
        let status = unsafe {
            GetExtendedTcpTable(
                data,
                &mut size,
                false,
                u32::from(family.0),
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if status == NO_ERROR.0 {
            return Some(true);
        }
        if status == ERROR_NOT_SUPPORTED.0 {
            return Some(false);
        }
        if status != ERROR_INSUFFICIENT_BUFFER.0 || size > 16 * 1024 * 1024 {
            return None;
        }
        buffer.resize((size as usize).div_ceil(4) + 128, 0);
    }
    None
}

/// Caller must select the matching DWORD-aligned OWNER_PID row type.
unsafe fn rows<T>(buffer: &[u32], offset: usize) -> Option<&[T]> {
    let count = *buffer.first()? as usize;
    let end = count.checked_mul(size_of::<T>())?.checked_add(offset)?;
    if end > size_of_val(buffer) {
        return None;
    }
    // SAFETY: owner row types consist of integer fields and are DWORD-aligned.
    // Their SDK-defined offset and complete range are within the live buffer.
    Some(unsafe { std::slice::from_raw_parts(buffer.as_ptr().byte_add(offset).cast::<T>(), count) })
}

enum Endpoint {
    V4(MIB_TCPROW_LH),
    V6(MIB_TCP6ROW),
}

/// The Windows getter can succeed with undefined data when collection is
/// disabled. Check the RW flag before interpreting either byte counter.
fn read_bytes(row: Endpoint) -> Option<Bytes> {
    #[repr(align(8))]
    struct Data([u8; size_of::<TCP_ESTATS_DATA_ROD_v0>()]);
    let mut data = Data([0; size_of::<TCP_ESTATS_DATA_ROD_v0>()]);
    let mut enabled = [0u8; size_of::<TCP_ESTATS_DATA_RW_v0>()];
    // SAFETY: each endpoint is the matching IP Helper row. Both output
    // buffers match the respective Data v0 layouts in size and alignment.
    let status = unsafe {
        match row {
            Endpoint::V4(row) => GetPerTcpConnectionEStats(
                &row,
                TcpConnectionEstatsData,
                Some(&mut enabled),
                0,
                None,
                0,
                Some(&mut data.0),
                0,
            ),
            Endpoint::V6(row) => GetPerTcp6ConnectionEStats(
                &row,
                TcpConnectionEstatsData,
                Some(&mut enabled),
                0,
                None,
                0,
                Some(&mut data.0),
                0,
            ),
        }
    };
    if status != NO_ERROR.0 || enabled[0] != 1 {
        return None;
    }
    // SAFETY: a successful enabled Data query filled this aligned, complete
    // TCP_ESTATS_DATA_ROD_v0 buffer. Every field is an unsigned integer.
    let counters = unsafe { data.0.as_ptr().cast::<TCP_ESTATS_DATA_ROD_v0>().read() };
    Some(Bytes {
        rx: counters.DataBytesIn,
        tx: counters.DataBytesOut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn established_remote_only_including_ipv4_mapped_ipv6() {
        let mut v4 = MIB_TCPROW_OWNER_PID {
            dwOwningPid: 123,
            dwState: MIB_TCP_STATE_ESTAB.0 as u32,
            dwRemoteAddr: u32::from_ne_bytes([192, 0, 2, 8]),
            ..Default::default()
        };
        assert!(remote4(&v4));
        v4.dwState = 2;
        assert!(!remote4(&v4));
        v4.dwState = MIB_TCP_STATE_ESTAB.0 as u32;
        v4.dwRemoteAddr = u32::from_ne_bytes([127, 0, 10, 5]);
        assert!(!remote4(&v4));

        let mut v6 = MIB_TCP6ROW_OWNER_PID {
            dwOwningPid: 123,
            dwState: MIB_TCP_STATE_ESTAB.0 as u32,
            ucRemoteAddr: Ipv6Addr::LOCALHOST.octets(),
            ..Default::default()
        };
        assert!(!remote6(&v6));
        v6.ucRemoteAddr = Ipv4Addr::LOCALHOST.to_ipv6_mapped().octets();
        assert!(!remote6(&v6));
        v6.ucRemoteAddr = "2001:db8::1".parse::<Ipv6Addr>().unwrap().octets();
        assert!(remote6(&v6));
        v6.dwOwningPid = 0;
        assert!(!remote6(&v6));
    }

    #[test]
    fn rates_require_complete_matching_baselines_and_keep_real_zeroes() {
        let a = Some(Bytes { rx: 100, tx: 400 });
        let b = Some(Bytes { rx: 300, tx: 410 });
        let mut valid = TcpActivity::default();
        valid.add(a, b, Some(2.0));
        valid.add(a, b, Some(2.0));
        assert_eq!(valid.connections, 2);
        assert_eq!(valid.rx_bytes_per_sec, Some(200.0));
        assert_eq!(valid.tx_bytes_per_sec, Some(10.0));
        let mut idle = TcpActivity::default();
        idle.add(a, a, Some(1.0));
        assert_eq!(idle.rx_bytes_per_sec, Some(0.0));
        for (old, new, duration) in [
            (None, b, Some(1.0)),
            (a, None, Some(1.0)),
            (b, a, Some(1.0)),
            (a, b, None),
        ] {
            let mut missing = valid;
            missing.add(old, new, duration);
            missing.add(a, b, Some(1.0));
            assert_eq!(missing.connections, 4);
            assert_eq!(missing.rx_bytes_per_sec, None);
            assert_eq!(missing.tx_bytes_per_sec, None);
        }
    }

    #[test]
    fn short_table_does_not_expose_truncated_rows() {
        let data = [u32::MAX; 10];
        // SAFETY: this test buffer uses the DWORD-aligned owner row layout
        // with a deliberately corrupt count. Its payload is all integers.
        assert!(
            unsafe {
                rows::<MIB_TCPROW_OWNER_PID>(&data, offset_of!(MIB_TCPTABLE_OWNER_PID, table))
            }
            .is_none()
        );
    }

    #[test]
    fn local_query_forgets_raw_addresses_and_reset_releases_state() {
        let mut state = ConnectionState::default();
        if let Some(activity) = state.sample(Instant::now()) {
            for (&pid, a) in activity {
                assert!(pid > 0 && a.connections > 0);
                assert!(a.rx_bytes_per_sec.is_none() && a.tx_bytes_per_sec.is_none());
            }
        }
        assert!(state.buffer.iter().all(|&w| w == 0));
        state.reset();
        assert!(state.buffer.is_empty() && state.by_pid.is_empty());
        assert!(state.previous.is_empty() && state.last.is_none());
    }

    #[test]
    #[ignore = "manual release timing for the Network view"]
    fn measure_local_tcp_activity() {
        let mut state = ConnectionState::default();
        let first = state
            .sample(Instant::now())
            .expect("local IP Helper TCP tables");
        println!(
            "{} PIDs, {} established remote TCP connections ({} with EStats)",
            first.len(),
            first.values().map(|a| a.connections).sum::<u32>(),
            state.previous.len()
        );
        let start = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(state.sample(Instant::now()));
        }
        println!(
            "warm per-query wall cost {:?}, {} bytes of scratch",
            start.elapsed() / 100,
            state.buffer.capacity() * 4
        );
    }
}
