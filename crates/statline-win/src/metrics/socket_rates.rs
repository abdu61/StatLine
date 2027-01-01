//! Live per-process socket traffic while the Network view is open.
//! User-mode ETW session with a small in-memory buffer, no files or sockets.
//! Only the Winsock send/receive event IDs below are enabled. Never follow
//! addresses in the event or keep socket handles, endpoints or payloads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, NO_ERROR};
use windows::Win32::System::Diagnostics::Etw::*;
use windows::core::{GUID, PCWSTR, PWSTR};

const AFD: GUID = GUID::from_u128(0xe53c6823_7bb8_44bb_90dc_3f86090d48a6);
const SESSION: &str = "StatLine-App-Speeds";
const SESSION_ID: GUID = GUID::from_u128(0xe94d5f02_41f5_4887_a934_702ceee13dc7);
const WINSOCK: u64 = 0x4;
const TRANSFERS: [u16; 10] = [1003, 1004, 1005, 1006, 1007, 1009, 1011, 1012, 1013, 1015];
const MAX_PROCESSES: usize = 4096;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketBytes {
    pub received: u64,
    pub sent: u64,
    pub first_event_100ns: u64,
}

#[derive(Default)]
struct Tally {
    // Windows completes asynchronous transfers in arbitrary threads. Bind
    // its opaque Process value to the submitting PID, never the worker PID.
    owners: HashMap<u64, u32>,
    totals: HashMap<u32, SocketBytes>,
}

fn word(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

impl Tally {
    /// Microsoft-Windows-Winsock-AFD v0. Offsets come from the local Windows
    /// provider manifest. Skip both Endpoint and Buffer fields entirely.
    fn record(&mut self, id: u16, pid: u32, timestamp: u64, is32: bool, data: &[u8]) -> Option<()> {
        let incoming = match id {
            1004 | 1006 | 1009 | 1012 | 1015 => true,
            1003 | 1005 | 1007 | 1011 | 1013 => false,
            _ => return None,
        };
        let width = if is32 { 4 } else { 8 };
        let process = if is32 {
            u64::from(word(data, 8)?)
        } else {
            u64::from_le_bytes(data.get(8..16)?.try_into().ok()?)
        };
        if process == 0 || data.len() < 20 + 3 * width {
            return None;
        }
        // AFD emits a second nested TCP send completion (3073) for the
        // same bytes as the outer operation (3025 or 3051). Either can be
        // delivered first, and completions can be on different threads.
        if id == 1003 && word(data, 4)? == 3073 {
            return None;
        }
        match word(data, 0)? {
            0 if pid > 4 && pid != u32::MAX => {
                if self.owners.len() >= MAX_PROCESSES {
                    self.owners.clear();
                }
                self.owners.insert(process, pid);
            }
            1 if word(data, 16 + 3 * width)? == 0 => {
                let bytes = u64::from(word(data, 12 + 3 * width)?);
                if bytes == 0 || self.totals.len() >= MAX_PROCESSES {
                    return None;
                }
                let owner = *self.owners.get(&process)?;
                let entry = self.totals.entry(owner).or_insert(SocketBytes {
                    first_event_100ns: timestamp,
                    ..Default::default()
                });
                let counter = if incoming {
                    &mut entry.received
                } else {
                    &mut entry.sent
                };
                *counter = counter.saturating_add(bytes);
            }
            _ => return None,
        }
        Some(())
    }
}

unsafe extern "system" fn on_transfer(raw: *mut EVENT_RECORD) {
    // SAFETY: ETW passes a live EVENT_RECORD for the duration of this callback.
    let Some(event) = (unsafe { raw.as_ref() }) else {
        return;
    };
    let header = &event.EventHeader;
    if header.ProviderId != AFD
        || header.EventDescriptor.Version != 0
        || event.UserData.is_null()
        || event.UserContext.is_null()
    {
        return;
    }
    // SAFETY: the worker holds a strong reference to the mutex throughout
    // ProcessTrace, which invokes the callbacks synchronously on that thread.
    let tally = unsafe { &*event.UserContext.cast::<Mutex<Tally>>() };
    // SAFETY: ETW guarantees UserDataLength readable bytes until we return.
    let data = unsafe {
        std::slice::from_raw_parts(
            event.UserData.cast::<u8>(),
            usize::from(event.UserDataLength),
        )
    };
    if let Ok(mut state) = tally.lock() {
        state.record(
            header.EventDescriptor.Id,
            header.ProcessId,
            header.TimeStamp as u64,
            u32::from(header.Flags) & EVENT_HEADER_FLAG_32_BIT_HEADER != 0,
            data,
        );
    }
}

// StartTrace writes the UTF-16 logger name immediately after the structure.
#[repr(C)]
struct Properties {
    header: EVENT_TRACE_PROPERTIES,
    name: [u16; 128],
}
impl Properties {
    fn new() -> Self {
        let mut header = EVENT_TRACE_PROPERTIES::default();
        header.Wnode.BufferSize = size_of::<Self>() as u32;
        header.Wnode.ClientContext = 1;
        header.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        header.LoggerNameOffset = std::mem::offset_of!(Self, name) as u32;
        header.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        header.BufferSize = 64;
        header.MinimumBuffers = 4;
        header.MaximumBuffers = 16;
        header.FlushTimer = 1;
        Self {
            header,
            name: [0; 128],
        }
    }
}

struct Session {
    handle: CONTROLTRACE_HANDLE,
    _guard: crate::single_instance::InstanceGuard,
}
impl Session {
    fn start(name: &[u16]) -> Option<Self> {
        // Traces can outlive a forcibly terminated controller. A kernel mutex
        // cannot. Never interrupt a concurrent StatLine window or probe.
        if name.last() != Some(&0) || name.len() > 128 {
            return None;
        }
        let guard =
            crate::single_instance::InstanceGuard::acquire(r"Global\StatLine-App-Speeds-Owner")?;
        let mut handle = CONTROLTRACE_HANDLE::default();
        let mut start = || {
            let mut props = Properties::new();
            props.header.Wnode.Guid = SESSION_ID;
            // SAFETY: name is the NUL-terminated SESSION string. Properties
            // includes the name storage and handle is writable.
            unsafe { StartTraceW(&mut handle, PCWSTR(name.as_ptr()), &mut props.header) }
        };
        let mut result = start();
        if result == ERROR_ALREADY_EXISTS {
            let mut props = Properties::new();
            let named = |props: &mut Properties, op| {
                // SAFETY: only our fixed name is used. The properties block
                // owns the trailing name buffer. No path is needed for RAM-only traces.
                unsafe {
                    ControlTraceW(
                        CONTROLTRACE_HANDLE::default(),
                        PCWSTR(name.as_ptr()),
                        &mut props.header,
                        op,
                    )
                }
            };
            if named(&mut props, EVENT_TRACE_CONTROL_QUERY) != NO_ERROR
                || props.header.Wnode.Guid != SESSION_ID
                || props.header.LogFileMode & EVENT_TRACE_REAL_TIME_MODE == 0
                || named(&mut props, EVENT_TRACE_CONTROL_STOP) != NO_ERROR
            {
                return None;
            }
            result = start();
        }
        if result != NO_ERROR {
            return None;
        }
        Some(Self {
            handle,
            _guard: guard,
        })
    }

    fn enable(&self) -> bool {
        // EVENT_FILTER_EVENT_ID has a variable-length final array.
        #[repr(C)]
        struct Ids {
            include: u8,
            reserved: u8,
            count: u16,
            ids: [u16; TRANSFERS.len()],
        }
        let ids = Ids {
            include: 1,
            reserved: 0,
            count: TRANSFERS.len() as u16,
            ids: TRANSFERS,
        };
        let mut desc = EVENT_FILTER_DESCRIPTOR {
            Ptr: std::ptr::from_ref(&ids) as u64,
            Size: size_of::<Ids>() as u32,
            Type: EVENT_FILTER_TYPE_EVENT_ID,
        };
        let params = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableFilterDesc: &mut desc,
            FilterDescCount: 1,
            ..Default::default()
        };
        // SAFETY: we own this session. Both filter objects live through the
        // synchronous call, with one descriptor for the complete event array.
        unsafe {
            EnableTraceEx2(
                self.handle,
                &AFD,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                TRACE_LEVEL_INFORMATION as u8,
                WINSOCK,
                0,
                1000,
                Some(&params),
            ) == NO_ERROR
        }
    }

    fn control(&self, op: EVENT_TRACE_CONTROL) -> Option<Properties> {
        let mut props = Properties::new();
        // SAFETY: only use our successful StartTrace handle. The aligned
        // output block includes enough UTF-16 space for our session name.
        let result = unsafe { ControlTraceW(self.handle, PCWSTR::null(), &mut props.header, op) };
        (result == NO_ERROR).then_some(props)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.control(EVENT_TRACE_CONTROL_STOP);
    }
}

/// Opaque realtime consumer. Some accounts cannot start a trace. Failure to
/// open is normal and leaves the caller free to use the owner-table fallback.
pub struct SocketTrace {
    session: Session,
    consumer: PROCESSTRACE_HANDLE,
    worker: Option<JoinHandle<()>>,
    tally: Arc<Mutex<Tally>>,
    lost: (u32, u32),
}

impl SocketTrace {
    pub fn open() -> Option<Self> {
        let mut name = crate::to_wide(std::ffi::OsStr::new(SESSION));
        let session = Session::start(&name)?;
        let tally = Arc::new(Mutex::new(Tally::default()));
        let mut log = EVENT_TRACE_LOGFILEW {
            LoggerName: PWSTR(name.as_mut_ptr()),
            Context: Arc::as_ptr(&tally).cast_mut().cast(),
            ..Default::default()
        };
        log.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(on_transfer);
        // SAFETY: this callback matches EVENT_RECORD mode, with a context
        // retained by both the consumer and worker.
        let consumer = unsafe { OpenTraceW(&mut log) };
        if consumer.Value == usize::MAX as u64 {
            return None;
        }
        let mut trace = Self {
            session,
            consumer,
            worker: None,
            tally,
            lost: (0, 0),
        };
        if !trace.session.enable() {
            return None;
        }
        let state = Arc::clone(&trace.tally);
        trace.worker = Some(
            std::thread::Builder::new()
                .name("statline-network".into())
                .spawn(move || {
                    // SAFETY: the consumer was opened above. The documented cross-thread
                    // CloseTrace call interrupts ProcessTrace before the worker is joined.
                    unsafe {
                        let _ = ProcessTrace(&[consumer], None, None);
                    }
                    drop((name, state));
                })
                .ok()?,
        );
        Some(trace)
    }

    /// Drain one interval. A stopped consumer or lost buffers invalidate the
    /// measurement instead of showing a lower rate as complete.
    pub fn drain(&mut self) -> Option<HashMap<u32, SocketBytes>> {
        if self.worker.as_ref()?.is_finished() {
            return None;
        }
        let props = self.session.control(EVENT_TRACE_CONTROL_QUERY)?.header;
        let lost = (props.EventsLost, props.RealTimeBuffersLost);
        let mut tally = self.tally.lock().ok()?;
        let sample = std::mem::take(&mut tally.totals);
        if self.lost != lost {
            self.lost = lost;
            tally.owners.clear();
            return None;
        }
        Some(sample)
    }
}

impl Drop for SocketTrace {
    fn drop(&mut self) {
        // SAFETY: this is the only closer. Closing a real-time consumer while
        // ProcessTrace is running makes it return after queued events drain.
        unsafe {
            let _ = CloseTrace(self.consumer);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        // The Session guard then stops our own logger, including on setup errors.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_counts_successful_completed_bytes_once_for_the_owner() {
        for is32 in [true, false] {
            let width = if is32 { 4 } else { 8 };
            let mut transfer = [0u8; 44];
            let mut put =
                |index: usize, n: u32| transfer[index..index + 4].copy_from_slice(&n.to_le_bytes());
            put(8, 1234);
            put(12 + 3 * width, 65536);
            let mut state = Tally::default();
            state.record(1004, 70, 10, is32, &transfer);
            assert!(state.totals.is_empty());
            transfer[0] = 1;
            transfer[12 + 3 * width..16 + 3 * width].copy_from_slice(&150u32.to_le_bytes());
            state.record(1004, 4, 11, is32, &transfer);
            for location in [3073u32, 3051] {
                transfer[4..8].copy_from_slice(&location.to_le_bytes());
                state.record(1003, 4, 12, is32, &transfer);
            }
            state.record(1007, 4, 13, is32, &transfer);
            transfer[16 + 3 * width] = 1;
            state.record(1004, 4, 14, is32, &transfer);
            assert!(state.record(1004, 4, 15, is32, &transfer[..12]).is_none());
            assert_eq!(state.totals.len(), 1);
            assert_eq!(
                state.totals[&70],
                SocketBytes {
                    received: 150,
                    sent: 300,
                    first_event_100ns: 11
                }
            );
        }
    }

    #[test]
    #[ignore = "needs local Windows socket events and Performance Log Users rights"]
    fn local_realtime_session() {
        let mut trace = SocketTrace::open().expect("open user trace");
        assert!(
            SocketTrace::open().is_none(),
            "do not take over a running session"
        );
        assert_eq!(
            trace
                .session
                .control(EVENT_TRACE_CONTROL_QUERY)
                .unwrap()
                .header
                .Wnode
                .Guid,
            SESSION_ID
        );
        let mut active = 0;
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let batch = trace.drain().expect("complete sample");
            active += batch.len();
            let rx: u64 = batch.values().map(|t| t.received).sum();
            let tx: u64 = batch.values().map(|t| t.sent).sum();
            println!("{} apps, {} received {} sent", batch.len(), rx, tx);
        }
        let stop = std::time::Instant::now();
        drop(trace);
        println!("close {:?}", stop.elapsed());
        assert!(active > 0);
        assert!(SocketTrace::open().is_some());
    }
}
