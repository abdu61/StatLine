# Performance log

Append one line per measured run. Machine: see `environment.md`.

| Date | Build | Mode | Interval | cpu mean | WS MB | Private MB | Handles | Notes |
|---|---|---|---|---|---|---|---|---|
| 2026-10-24 | M0 | tray shell | — | — | 10.0 | 1.5 | 137 | no sampling |
| 2026-10-24 | M1a | bench | 1000 ms | 0.42 ms | 6.3 | 1.2 | — | CPU + memory only |
| 2026-10-24 | M1b | bench | 1000 ms | 1.43 ms | 12.4 | 5.4 | — | + disk + network |
| 2026-10-24 | M1c | bench | 1000 ms | 0.78 ms | 14.3 | 6.2 | — | + GPU + battery + thread |
| 2026-10-24 | M3 | `--tray-only` | — | — | 10.6 | 1.8 | 145 | no strip, no sampler |
| 2026-10-24 | M3 | strip live | 1000 ms | ~0.8 ms | 30.2 | 14.2 | 310 | steady state after 60 s |
| 2026-10-24 | M3b | strip live, parented child | 1000 ms | ~0.8 ms | 30.0 | 14.5 | 314 | tier 1: `WS_CHILD` of `Shell_TrayWnd` |
| 2026-10-24 | M6b | process provider, one query | — | 4.75 ms/query | — | — | — | 250 processes; 2 s cadence only while a process surface is open |
| 2026-10-24 | M6c | bench, process table off | 1000 ms | 0.78 ms/sample | 15.1 | 6.3 | — | per-sample CPU sum; total mean 1.04 ms (scheduler-quantized) |
| 2026-10-24 | M7 | sensors, details off | 1000 ms | 0.46 ms/sample tight loop | 15.3 | 6.6 | — | bench total 1.74 ms is a quantized upper bound |
| 2026-10-24 | M7 | sensors, details on | 2000 ms (process) / 5 s (thermal) | ~2.3 ms/sample average | — | — | — | 4.75 ms process / 1.16 ms thermal while a detail surface is open |
| 2026-11-07 | 0.1.0 | `--bench 120` | 1000 ms | median 1.26 ms, mean 2.15 ms | 17.7 | 6.8 | — | SMBIOS, per-process GPU and drive identity added; still within budget |

### 0.1.0 sampling detail (`--bench 120`, 2026-11-07)

```
mean         2.149 ms
median       1.258 ms
p95          4.736 ms
max          17.043 ms
cpu mean     2.214 ms  (0.221% of one core)
working set  17.7 MB
private       6.8 MB
result: within budget
```

The new providers cost nothing on the tick: SMBIOS memory modules, drive identity and
per-process GPU are all static or ride the existing 3 s GPU collection. The GPU
per-PID map reuses the `GPU Engine(*)` array the card sum already reads.

## One-hour soak (0.1.0, final build, 2026-11-08)

125 samples at 30 s, strip hosted as a tier-1 child of `Shell_TrayWnd`, one flyout
opened during the run:

```
elapsed   handles   threads   WS MB    private MB   cpu s
 0.5 min    342       12      33.1       14.4        0.7
11.0 min    341        7      27.5       14.4        2.5
32.0 min    340        7      30.0       15.0        8.1
62.5 min    340        7      30.5       15.8       15.8
```

Handles ranged 338–342 over the whole hour and ended where they started; no upward
trend. Threads 6–12 (the sampler thread spawns for a process-table query and exits).
Working set 25.9–33.1 MB, private 14.4 → 15.8 MB (+1.4 MB over an hour, the Direct2D
text cache). CPU time 15.8 s in 62.5 min is **0.42 % of one core** with the strip live
and one flyout session; the budget line is 0.2 % with the strip visible and no detail
surface.

Measured memory before and after opening the companion three times, on a fresh
process:

```
fresh         handles 307   WS 21.3 MB   private 7.4 MB
open 1        handles 376   WS 39.8 MB   private 18.2 MB
close 1       handles 376   WS 39.9 MB   private 18.2 MB
open 2        handles 379   WS 36.8 MB   private 14.9 MB
close 2       handles 379   WS 36.8 MB   private 14.9 MB
open 3        handles 379   WS 40.4 MB   private 18.4 MB
close 3       handles 379   WS 40.4 MB   private 18.4 MB
idle +60 s    handles 378   WS 40.0 MB   private 18.4 MB
```

The +69 handles are the detail providers opening once (process table buffer, PDH
queries, WMI-free sensor handles) and staying cached; repeated open/close adds 0–3 and
they do not grow. A strip hidden behind a fullscreen app drops to 303 handles and
18 MB, because the DWM surface is not allocated.

## 90-second soak (M3b, parented strip)

```
 15s  WS=29.9  private=13.9  handles=314
 30s  WS=30.0  private=13.9  handles=314
 45s  WS=30.0  private=13.9  handles=314
 60s  WS=30.0  private=13.9  handles=314
 75s  WS=30.0  private=13.9  handles=314
 90s  WS=30.0  private=13.9  handles=310
```

Flat. The parent link costs one `GetParent` at startup and a `ScreenToClient` pair only
when the rect changes; there is no per-tick cost on the sampling path.

## Companion + process table (M6b, five open/close cycles)

```
 start     WS=29.7  private=13.7  handles=310
 open 1    WS=38.5  private=17.7  handles=374
 close 1   WS=35.9  private=15.0  handles=373
 open 5    WS=38.3  private=18.0  handles=374
 close 5   WS=35.7  private=15.3  handles=373
 idle +20s WS=35.7  private=15.3  handles=374
```

Flat from the first cycle onward: the +63 handles are the one-time Direct2D/DirectWrite
companion resources, not a leak. The process table adds ~0.5 MB private, and the query
is gated off on the first tick after the window closes.

## How `--bench` reports CPU

The OS charges CPU time in 15.6 ms scheduler ticks, so a 1 ms sample can show up as a
whole tick on the sample where the charge lands. `--bench` now prints `cpu/sample
min/mean/max` from per-sample deltas; the mean there (0.78 ms) is the real work, while
the coarse `cpu mean` line is an upper bound.

## 60-second soak (M3, strip live)

```
 10s  WS=29.7  private=14.0  handles=309  threads=10
 20s  WS=29.9  private=14.0  handles=309  threads=10
 30s  WS=30.2  private=14.3  handles=310  threads=12
 40s  WS=30.2  private=14.3  handles=310  threads=12
 50s  WS=30.2  private=14.3  handles=310  threads=12
 60s  WS=30.2  private=14.2  handles=310  threads=9
```

Flat. No leak in the sampler, the surface, or the text cache.

## Where the memory goes

| Component | WS | Private |
|---|---|---|
| Tray shell + sampler thread | 10.6 MB | 1.8 MB |
| Direct2D + DirectWrite loaded | +~17 MB | +~11 MB |
| Strip surface (298x50 DIB) + caches | +~2.6 MB | +~1.3 MB |

The D2D/DWrite delta is mostly mapped font data and graphics DLL pages; it is the price
of native text and shape rendering. See the revised budget in `perf-budget.md`.

## Commands

```powershell
cargo run --release -p statline-app -- --bench 60      # sampling gate
cargo run --release -p statline-app -- --profile 200   # per-provider cost
cargo run -p statline-app -- --probe                   # live values
```

## Note on measurement

`--bench` reports wall time (median is the gate), process CPU time, and memory.
Wall-clock numbers on a loaded desktop are dominated by scheduler jitter, so the median
plus `--profile`'s tight loop are the real measures.

## 2026-12-19 · process and GPU measurements

| Build | Mode | Interval | CPU mean | WS | Private | Wall median | Wall p95 |
|---|---|---|---|---|---|---|---|
| Existing portable 0.1.0 | 60 samples | 1 s | 1.562 ms | 18.9 MB | 7.3 MB | 1.281 ms | 23.624 ms |
| Revised release before capacity cache | 60 samples | 1 s | 2.083 ms | 17.7 MB | 7.3 MB | 1.231 ms | 22.659 ms |
| Revised release with capacity cache | 120 samples | 1 s | 1.432 ms | 17.8 MB | 6.6 MB | 1.039 ms | 18.816 ms |

These are sampler-only runs on the same desktop. CPU time is coarse and
wall p95 exceeded the 3 ms guideline in all three. The final run used 0.143%
of one core. In 100 tight-loop iterations, the full sampler averaged 452 µs
with detail off. GPU collection averaged 249 µs with the reused storage.

The release timing test measured 263 processes, 8.73 ms for the first query
including descriptions, then 2.88 ms mean, 2.70 ms median and 4.11 ms p95 for
100 warm queries. The name cache took about 2 µs for 24 hits. A cold batch
of local version queries can span multiple refreshes. The 8 ms budget limits
when a lookup starts and cannot interrupt a Windows call.

Nearby samples of Windows `Working Set - Private` and the live Memory flyout
were 738.8 and 745 MiB for Visual Studio Code, 422.8 and 424 MiB for Firefox.
They were collected independently while the processes were running.

## 2026-12-19 · 0.2.0 portable release

The 300-sample benchmark ran at one-second intervals alongside the installed
monitor. The desktop was in use, including compilation of test targets at the
start of the run. Median wall time was 1.264 ms, mean 5.718 ms, p95 22.654 ms
and maximum 101.105 ms. CPU averaged 1.823 ms per sample (0.182% of one core).
Working set was 17.9 MB and private memory was 7.3 MB. This passed the CLI
median and memory checks. Mean CPU and p95 missed their respective 1.5 ms
and 3 ms targets.

The installed process was measured separately for 180 seconds with the strip
visible at 125% scaling and a one-second interval. It averaged 0.39% of one
core. Six observations at 30-second intervals showed 41.3–41.4 MiB working
set, 18.5–19.1 MiB private bytes, 340–342 handles and 7–8 threads. CPU and
working set exceeded their targets. A longer soak remains outstanding.

## 2026-12-19 · 0.2.1 CPU speed

The Ryzen 7 4700U reported a fixed 2.00 GHz through the power API. Windows
processor performance feedback sampled above 100% of nominal while active.
The installed flyout showed 3.80 GHz, 90% boost and 32% utilization. A
separate live Dashboard sample showed 3.67 GHz, 84% boost and 38% utilization.
The release timing test reported 193.4% of nominal for the total and
181.8–199.7% for the eight cores. The PDH call and instance processing took
249 µs on average over 200 warm calls. The query is disabled on the idle strip.

The 0.2.1 sampler ran 300 one-second samples alongside the live checks.
Median wall time was 1.074 ms, mean 4.223 ms and p95 18.742 ms. Working
set was 17.8 MB and private memory 7.0 MB. Mean CPU was 1.615 ms per tick.
Median and working set passed the CLI checks. CPU and p95 remained over
the 1.5 ms and 3 ms targets. This run excludes the detail-only clock query.

## 2026-12-26 · 0.3.0, Windows 11, Ryzen 7 4700U, Radeon Graphics

Visible installed strip, default five metrics and a 1 s timer, 1920 × 1080
at 100%, left-aligned Start with room by the tray. Cold restart followed
by 5 s warmup, no details open. Rust 1.100.1 release. Measurements include
concurrent local build and benchmark activity. The worker for crowded and
centered layouts was outside this sample.

| Elapsed | Process CPU, one core | Working set | Private bytes |
|---|---|---|---|
| 60 s | 0.625% | 33.30 MiB | 14.92 MiB |
| 120 s | 0.417% | 33.34 MiB | 14.94 MiB |
| 180 s | 0.373% | 31.89 MiB | 14.91 MiB |
| 300 s | 0.370% | 27.00 MiB | 14.96 MiB |

The strip stayed visible. CPU exceeded the 0.2% target. The one-minute
working set exceeded the 30 MB goal. The five-minute sample was below it.

| Sampler only, 1 s | Median | Mean | p95 | CPU/tick | Working set |
|---|---|---|---|---|---|
| 300 ticks with compiler activity, 1.100.1 | 1.296 ms | 16.250 ms | 111.209 ms | 1.615 ms | 16.8 MB |
| 60 ticks after compilation, 1.101.0 | 1.170 ms | 4.399 ms | 21.164 ms | 2.344 ms | 18.2 MB |

Both passed the CLI median and memory checks. CPU/tick and p95 remained
above the engineering targets. The shorter run overlapped packaging.
These times include scheduling delays and do not isolate individual providers.

## 2027-01-01 · 0.4.0

Same PC at 125% DPI. Each sampler benchmark ran 120 ticks, one second
apart. Other desktop activity and builds varied between runs. CPU time
has 15.625 ms resolution. Treat the differences as indicative.

| Sampler | Median wall | p95 wall | Mean CPU/tick | Working set |
|---|---|---|---|---|
| Installed 0.3.0 | 1.332 ms | 185.596 ms | 1.432 ms | 15.9 MB |
| 0.4.0 before skipping redundant GPU sensor calls | 1.133 ms | 21.240 ms | 2.083 ms | 17.8 MB |
| 0.4.0 final | 1.067 ms | 20.964 ms | 1.172 ms | 16.4 MB |

The release profile (150 iterations) measured disk PDH at 241.6 → 37.9 µs
and the complete warm sampler at 261.9 → 224.8 µs. The TCP query on this
machine averaged 296 µs per poll, only on Network. See [M3](../status/M3-strip.md)
for the separate paired redraw test. The final sampler met the CPU goal.
The p95 wall time exceeded 3 ms.

| Live strip over three minutes | CPU, one core | Final WS | Private |
|---|---|---|---|
| 0.3.0 during development | 0.347% | 19.40 MiB | 19.38 MiB |
| 0.4.0 after closing both flyouts | 0.356% | 38.07 MiB | 17.62 MiB |

These runs include different Windows working set trimming and UI history.
The live process exceeded the 0.2% CPU goal. No GPU idle claim was tested.
The 0.4.0 working set after flyout use also exceeded 30 MB.
