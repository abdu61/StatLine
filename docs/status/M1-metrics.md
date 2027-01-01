# M1 — metrics engine

**Status:** complete · 2026-10-24

## 2027-01-01

The 0.4.1 snapshot includes the existing Wi-Fi details setting. The
display can reserve an SSID row before opening the detail provider.
No new WLAN queries or settings are needed.

Added persistent counters with restart, rollback, overflow and corruption
tests. The sampler shares one system-counter query and reuses disk buffers.
The two detail windows request a union of providers. Network-only sampling
skips unrelated process groups. Windows returned 15 remote TCP connections
across six PIDs with no byte counters enabled on the reference machine.
An in-memory Winsock-AFD trace on the same machine provided app speeds.
Controlled synchronous and overlapped TCP and UDP transfers validated
completed lengths and identified duplicate nested TCP send completions.
Network sampling stops on pause or when no Network surface is visible.

## 2026-12-26 · Hardware identification

Cache CPU brand and topology, preserving core indices through invalid deltas.
A 60-second DXGI inventory provides model names without vendor libraries.
Synthetic fixtures cover reversed Intel/NVIDIA enumeration, zero dedicated
memory, unavailable and idle engines, and repeated names. The live AMD Ryzen
7 4700U probe returned eight cores and eight threads with Radeon Graphics.

## Checklist

- [x] `Snapshot` model in `statline-core` (`Option` = unavailable, never zero)
- [x] Units + formatting (binary/decimal bytes, rates, %, duration, clock) + tests
- [x] Ring buffer for chart series + tests
- [x] CPU total (`GetSystemTimes`), per-core (`NtQuerySystemInformation`), MHz
- [x] Boost-aware CPU speed and per-core estimates from uncapped Windows
      processor performance counters, with power information as a fallback
- [x] Memory (`GlobalMemoryStatusEx` + `GetPerformanceInfo`)
- [x] Disk: one cached PDH query (English counter paths) + volume capacity
- [x] Network: cached interface list + `GetIfEntry2` per tick
- [x] GPU: busiest engine by adapter and node, adapter-level dedicated usage and capacity
- [x] Independent CPU, private working set and GPU leaders with bounded local display-name lookup
- [x] PID and creation time checks, interval validation and failure recovery (2026-12-19)
- [x] Battery: `GetSystemPowerStatus` + `CallNtPowerInformation`
- [x] Sampler thread: condvar-paced, `ArcSwap<Snapshot>`, live interval change
- [x] `--probe`, `--bench`, `--profile`

## Decisions worth remembering

- **Kernel time includes idle time.** `busy = (kernel + user) - idle`, `total = kernel + user`.
  A test pins this with hand-computed values; I got it wrong the first time and the test
  caught it.
- **`GetIfTable2` costs ~1.2 ms**, so interfaces are enumerated every 60 s and read with
  `GetIfEntry2` per tick. Sampling with the full table blew the budget by 4x.
- **GPU wildcard counters cost ~0.65 ms** per collection; cached for 3 s.
- **Volume capacity** cached for 30 s.
- **Bench gates on process CPU time**, not wall clock: one 1 s operation is dominated by
  scheduler jitter on a loaded desktop. Wall mean is still printed for reference.
- PDH counters are added with `PdhAddEnglishCounterW` so a localized Windows does not
  break the paths.
- No provider panics. A failed provider yields `None` and the row is hidden.

## Evidence

```
cargo test           -> 68 tests green
cargo clippy -D warnings -> clean
--probe              -> cpu/mem/disk/gpu/net/battery/procs all populated
--bench 60 @ 1 s     -> wall mean 1.88 ms, p95 3.45 ms
                        cpu mean 0.781 ms  (0.078 % of one core)
                        working set 14.3 MB, private 6.2 MB
--profile 60         -> interfaces 1161 us, GetIfEntry2 x7 333 us,
                        gpu 650 us, disk 49 us, battery 12 us, volumes 80 us
```

## Open issues

- GPU utilization sums all engine instances; on multi-GPU systems this mixes adapters.
  Acceptable for v1; revisit when per-adapter selection exists.
- ACPI thermal zone (labelled "System") not implemented yet. Deliberately deferred to M7
  with the other driver-free sensors.
