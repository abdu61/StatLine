# Spec — metrics

The sampler runs on its own thread and publishes an immutable `Snapshot`. Everything
here is user-mode and requires no elevation.

## Cadence

| Data | Interval | Notes |
|---|---|---|
| CPU, memory, network, disk I/O | every tick (default 1000 ms) | cheap counters |
| GPU utilization / VRAM | 3 s | PDH wildcards with a 60 s DXGI capacity cache |
| Process table | First tick at least 2 s after the previous query while the flyout or dashboard is open | Reuse the query buffer and name cache |
| Temperatures (ACPI 5 s, drive 5 min, battery 30 s) | **only while a detail surface is visible** | PDH wildcard and device IOCTLs are not free |
| Static info (CPU model, core counts, volume list) | once, refreshed on `WM_DISPLAYCHANGE` | |

Interval is user-selectable: 500 / 1000 / 2000 / 5000 ms.

## Definitions (must match Task Manager closely; document deviations)

**CPU total %**
`100 * (1 - idle_delta / total_delta)` from `GetSystemTimes`, where
`total_delta = (idle + kernel + user)` deltas. First tick has no predecessor: report
`None`, never a bogus 0.

**CPU identity and topology**

Normalize the registry processor name. On x64, retry missing or generic names
with CPUID brand leaves 0x80000002 through 0x80000004 if supported. Group
[Windows CPU sets](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-system_cpu_set_information)
by processor group and core index. Count each physical core once, including SMT
systems. Report the higher and lower efficiency classes separately only when
there are exactly two consistent classes. Skip the split on ambiguous data.

**CPU per-core %**
`NtQuerySystemInformation(SystemProcessorPerformanceInformation)` →
`SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION[]`; same idle/total math per core.

**CPU MHz**
While a detail window is open, collect `\Processor Information(*)\% Processor Performance`
with [PDH_FMT_NOCAP100](https://learn.microsoft.com/en-us/windows/win32/api/pdh/nf-pdh-pdhgetformattedcounterarrayw)
so values above 100% survive. Estimate speed as nominal registry MHz times
performance divided by 100. Use `_Total` for the overall speed and numeric
instances for the per-core grid. Show positive whole percentages above base
as boost. This is an interval estimate, not a hardware maximum. Busy time
still uses the time deltas above.

Skip the first rate after opening or a long gap. Use power management clocks
from `CallNtPowerInformation` for missing readings, in safe mode and for
per-core speeds on multi-node machines where local indices may repeat.
Stop the performance query when the last detail surface closes.

**Memory**
`GlobalMemoryStatusEx` for total/available; `GetPerformanceInfo` for commit total/limit
and system cache. "Used" = total − available (matches Task Manager's In use).

**Disk**
One cached PDH query opened at startup with `PdhAddEnglishCounterW`. Wildcard counters:
`\PhysicalDisk(*)\Disk Read Bytes/sec`, `Disk Write Bytes/sec`, `% Disk Time`.
`PdhGetFormattedCounterArrayW` keeps the instance name; `_Total` is the aggregate and the
remaining instances (`0 C:`) become per-disk rows. Busy % is clamped to 100. Volume
capacity is cached for 30 s; drive temperature IOCTLs for 5 min while a detail surface is
visible.

Use [PdhGetRawCounterArrayW](https://learn.microsoft.com/en-us/windows/win32/api/pdh/nf-pdh-pdhgetrawcounterarrayw)
on the same read/write counters for the physical disk byte totals. Keep the
raw `_Total` pair separate from rounded rates and drop invalid samples.

**Memory**
`GlobalMemoryStatusEx` for physical totals; `GetPerformanceInfo` for commit limit/usage,
system cache and object counts. Aggregate page-file usage comes from
`NtQuerySystemInformation(SystemPageFileInformation, 0x12)`: one entry per page file,
`TotalSize`/`TotalInUse` in pages × `dwPageSize`. No page file → both stay zero and the
Swap row hides.

**Network**
`GetIfTable2` every 60 s (3 s when empty), on a Network visibility change and
on changes to Wi-Fi settings. Sum `InOctets`/`OutOctets` deltas by LUID for interfaces that are
`IF_OPER_STATUS_OPERATIONAL` and not loopback/tunnel. Exclude NDIS filter miniports
(`InterfaceAndOperStatusFlags._bitfield & 0x02`): they mirror the physical adapter's
counters and would duplicate rows and inflate the total. Per-adapter rows for the
flyout, including `TransmitLinkSpeed` and the 802.11 flag. SSID and signal quality come
from `wlanapi` (`WlanQueryInterface` / `wlan_intf_opcode_current_connection`), cached
with the interface list and only queried with permission while Network is visible (~12 ms per
refresh). Carry the opt-in flag on the regular sample so the UI can reserve
the SSID line before a query finishes. Strip rates use three significant digits; the segment reserves a fixed width
for the widest value (`99.9 MiB/s`).

**App speeds**

While Network is visible, try an in-memory Winsock-AFD trace using
[StartTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew).
Use existing permissions only. Filter keyword 4 and event IDs 1003–1007,
1009, 1011–1013 and 1015. Read the version 0 layout from the Windows
provider manifest. Map the submission's opaque process token to its PID
and count only successful completion lengths. Ignore nested TCP send
completion 3073 to avoid counting the same transfer twice. Check process
creation times and discard incomplete intervals on event loss. Group
by image, sort by total rate and show separate download and upload rates.

This measures socket bytes including local transfers. Adapter counters
measure a different layer. There is no packet capture or trace file.
Pause, minimize and close release the consumer when no Network view remains.

**Connected apps fallback**

If the trace is unavailable, join the IPv4 and IPv6
[TCP owner tables](https://learn.microsoft.com/en-us/windows/win32/api/iphlpapi/nf-iphlpapi-getextendedtcptable)
to the process sample by PID. Count established connections, excluding
loopback and local peers. Group by executable before ranking. Query existing
[TCP Data counters](https://learn.microsoft.com/en-us/windows/win32/api/iphlpapi/nf-iphlpapi-getpertcpconnectionestats)
for up to 512 connections without enabling collection. Match a connection
between samples using a per-run opaque key. Missing, reset or newly created
counters suppress both rates for the group. Count-only hosts get a two-column
table. TCP payload deltas exclude short-lived connections between polls,
UDP and QUIC. Adapter counters include all protocols.

**Persistent totals**

Only the desktop sampler opens `%LOCALAPPDATA%\StatLine\transfers-v1.json`.
Accumulate positive byte deltas per direction since first observation.
An estimated boot time within three seconds of the saved value allows
same-boot catch-up. On a reboot or clock correction keep the totals and
discard baselines. A raw counter decrease rebases that direction. Device
changes and intervals without valid baselines can leave gaps. The aggregate
disk counter represents all attached physical drives. These are observed
totals and cannot reconstruct drive lifetime or usage before tracking.

Checkpoint changed data once per minute and on normal exit by renaming a
sibling temporary file. Keep unreadable files intact and flag unsaved data
on screen. CLI benchmarks, probes and snapshots never update the file.

**GPU identification**

Keep a 60-second [DXGI inventory](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_adapter_desc1)
even when counters and optional vendor sensors fail. Exclude software adapters
and include integrated adapters with zero dedicated capacity. Join engine and
memory counters by the adapter LUID. Display the card name independently of
the availability of a sample. A measured zero is distinct from an absent engine.

**GPU utilization**
Sum PDH `\GPU Engine(*)\Utilization Percentage` for each adapter, physical node
and engine. Report the busiest engine, capped at 100%. The same calculation
within each executable group gives its GPU share. The next collection retries a
failed PDH query. Vendor utilization can supply a missing overall reading.
In the background, skip vendor calls when every detected adapter already
has an engine reading. Preserve fallback on systems with incomplete readings
and refresh sensors when a view needs them.
For VRAM, pair adapter-level dedicated usage with the DXGI adapter's installed
dedicated memory by LUID and sum the matched pairs. Missing or inconsistent
capacities show as unavailable. Vendor sensor rows describe a single adapter.

**GPU temperature / fan / power / clocks**
NVML (`nvml.dll`) and AMD ADL (`atiadlxx.dll`) are loaded lazily from the installed
driver. No redistribution, no elevation. Missing DLL or unsupported device → `None`.
Check System32 and NVIDIA's standard NVSMI directory for
[NVML](https://docs.nvidia.com/deploy/nvml-api/620/nvml-api-reference.html).
Enumerate accessible NVIDIA devices. Prefer the busiest responding one and
keep temperature, fan, power and clocks associated with its name. The fan RPM
and versioned temperature calls use the structures from the
[NVIDIA header](https://raw.githubusercontent.com/NVIDIA/go-nvml/main/pkg/nvml/nvml.h).
Only supplement an individual Windows adapter if the vendor and available
name uniquely identify it. Never match by enumeration order.

AMD uses ADL PMLog
(`ADL2_New_QueryPMLogData_Get`, edge/hotspot/GFX temperature, fan percentage,
ASIC/APU/board power, GFX/memory clock, GFX activity), falling back to Overdrive5
when that deprecated export is absent. Verified on an AMD APU; values are merged into
the GPU card and the Adapter/Clocks detail rows, and shown by `--probe`.

**Battery**
Skip rate and device queries on the [Windows no-battery flag](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-system_power_status)
(128), unknown flags (255) or a percentage outside 0–100. Drop cached details
when the battery goes away. A valid zero charge is still a battery reading.
`GetSystemPowerStatus` (percent, AC, seconds left) plus
`CallNtPowerInformation(SystemBatteryState)` (rate) every tick. Health
(`BatteryInformation`) and temperature (`BatteryTemperature`) come from
`IOCTL_BATTERY_QUERY_INFORMATION` on the first battery device interface, cached for
30 s and gated by surface visibility. Firmware that refuses the temperature IOCTL
(`ERROR_INVALID_FUNCTION`) hides the value.

**Thermal (ACPI)**
PDH `\Thermal Zone Information(*)\Temperature`, refreshed every 5 s while a detail
surface is visible. The counter is in **whole degrees Kelvin** (the underlying ACPI
`_TMP` tenths are converted by the PDH bridge), so °C = value − 273.15; values outside
−20..125 °C are discarded rather than displayed. The hottest valid zone wins.
Labelled **System**, never "CPU".

**Disk temperature**
`IOCTL_STORAGE_QUERY_PROPERTY` with `StorageDeviceTemperatureProperty`. The volume is
mapped to a physical disk with `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS`. Both IOCTLs cost
~11 ms per volume, so the result is cached for **5 minutes** and only queried while a
detail surface is visible. If a handle is denied or the device does not report a
temperature, the field is `None`.

**Processes**
`NtQuerySystemInformation(SystemProcessInformation)` supplies CPU time, creation
time, thread count, image name and private working set. Calculate CPU deltas only
when PID and creation time agree and elapsed time is positive and at most 15 s.
Missing baselines show a dash. One saturated logical processor out of eight
represents 12.5%. A process average may exceed a more recent whole-machine tick
after a spike. Short-lived processes may exit between reads.

Group by case-insensitive image name. Sum private resident bytes so shared pages
are not charged repeatedly. Retain the union of the top 12 for each resource.
For display, resolve the oldest instance's local file description or product
name. Limit new reads to 24 per query and stop starting them after 8 ms. Cache
up to 128 labels by PID and creation time. Protected Windows hosts can use a
known label. Missing descriptions fall back to the image stem. Task Manager
may split services or combine multiple executable names into one app.

**Failure rules**

- A provider that fails logs **once** at warn level, sets its field to `None`, and is
  retried on the next tick. No user-visible error unless a module is enabled and has
  been unavailable for 30 s, in which case the row shows a muted "unavailable" state.
- Counter wraparound and clock gaps (sleep/resume) are handled by treating a negative
  delta as "no sample" for that tick.
- The sampler never allocates per tick beyond the snapshot itself; process/GPU instance
  buffers are reused.

## Out of scope (v1)

CPU package temperature and fan RPM: no user-mode API exists on Windows. GPU vendor
temperatures cover most of the "is it hot" question without shipping a driver.
