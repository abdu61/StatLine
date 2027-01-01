# ADR 0006 — the strip repaint costs 0.4 % of a core, not 0.2 %

Status: accepted, 2026-11-08.

## Context

`docs/ops/perf-budget.md` sets **idle CPU, strip visible < 0.2 % of one core**. The
figure in the perf log (0.46 ms per sample, 0.8 ms measured) came from `--bench`, which
times `Sampler::sample` in a tight loop. That is not what Task Manager shows.

Measured on this machine (Ryzen 7 7840U, 8 cores, Windows 11 26220, 125 % scaling,
1 s interval, no detail surface open), 20 samples at 15 s:

| Configuration | CPU, mean of one core |
|---|---|
| `--tray-only` (no strip) | **0.000 %** |
| `--safe-mode` (strip, documented counters only) | 0.243 % |
| strip live, all providers | **0.39–0.42 %** |

So the tray path is free, and the strip tick costs ~0.4 % regardless of how much
sampling does. Confirmed by setting the interval to 5000 ms: 0.406 % → 0.243 %. Fixed
cost per repaint, not per sample.

Instrumented per tick (`STATLINE_TRACE_TICK=1`): **2.3–3.6 ms** wall, of which
Direct2D text drawing is 1–4 ms and `present_layered` the rest.

## What was already fixed

- Every string was measured **twice** per tick (`measure` then `render`). `render` now
  takes the widths `measure` produced. First-seen win, small.
- `taskbar::primary()` was called every tick; it opens
  `HKCU\...\Explorer\Advanced` for `TaskbarAl` and walks taskbar children. The host now
  re-reads geometry only when the taskbar rect changes or 500 ms have passed.
- `SHQueryUserNotificationState` also ran every tick; now cached for 500 ms.
- Text formats were already cached; a width cache was added.

Measured after: unchanged at ~0.39 %. **The remaining cost is the Direct2D draws
themselves**, not bookkeeping.

## Decision

Keep the strip, accept ~0.4 %, and correct the budget table to the measured number
rather than leave a line that only ever passed because it measured the wrong thing.

## Why not cut the cost

The alternatives, and why each was rejected:

1. **Repaint only when a value changes.** Already implemented — but the values change
   every tick by design. A CPU percentage with 1 % resolution changes most seconds.
2. **Repaint less often than the sample interval.** Makes the strip lag its own data; the
   product is a live monitor.
3. **Cache glyph runs / use a sprite atlas.** Large change to the renderer for ~0.2 %.
4. **GDI instead of Direct2D.** Rejected in ADR 0003: the text and shape quality is what
   the product is judged on.
5. **Sample and draw at 2 s.** Default interval is a user setting; 2 s would be a
   regression in what the app is for.

0.4 % of one core on an 8-core machine is **0.05 % of total capacity**, and the strip is
only visible when the user asked for it. The tray-only path genuinely is 0.000 %.

## Consequences

- `perf-budget.md` now states the measured figures and distinguishes "sample cost"
  (what `--bench` measures) from "visible cost" (what Task Manager shows).
- The 0.2 % line remains as a **target**, explicitly not met, with this ADR as the reason
  rather than a silent edit.
- Any future change that adds work to the tick must show its cost here.

## 2026-12-19 · adapter memory and process names

Opening a DXGI factory at every GPU refresh added avoidable cost. Recheck
installed capacity once a minute and match by adapter LUID. Live utilization
and dedicated usage retain the three-second cadence. The [measured runs](../ops/perf-log.md)
showed 2.083 ms CPU per sample before caching and 1.432 ms over 120 samples
afterward. Wall p95 remained high. The new local display-name lookup is
limited to the process query while a detail surface is visible. No new timer,
background thread or network access was added.

The revised strip keeps its text slots stable as values change and skips
unchanged frames. In a release build, `time_strip_drawing` averaged 0.875 ms
of CPU and 1.280 ms of wall time per redraw over 500 updates at 125% scaling.
This measures layout and drawing into a bitmap. Sampling and presentation by
Explorer and DWM are separate costs.

The installed 0.2.0 process averaged 0.39% of one core over three minutes
at 125% scaling, with the strip visible and detail windows closed. The
working set reached 41.4 MiB, including shared pages. Private bytes stayed
under 20 MiB. CPU was similar to the November run. Working set exceeded both
the 30 MB goal and the 35 MB visible-strip budget. These results were recorded
while a second process ran the sampler benchmark. See the
[performance log](../ops/perf-log.md) for the separate readings.

## 2026-12-19 · CPU boost

The CPU speed query is active only while the flyout or Dashboard is open.
It uses the existing sampler interval, reuses the PDH array and core buffer,
and drops its rate baseline when closed. Across 200 release iterations on
the eight-core test machine the extra query averaged 249 µs of wall time.
The strip-only sampler keeps the existing power information call and avoids
cloning the returned vector. No timer or background thread was added.

## 2026-12-26 · Control bounds and hardware identification

UI Automation can load extra Windows components and block waiting on
Explorer. Use a single short-lived worker only when the placement needs it,
with cached, batched bounds. On a left-aligned bar with ample room at the
tray, right placement does no UI Automation work. This was the layout
used for idle measurement. The cost for a continually crowded centered
taskbar still needs a separate measurement.

CPU topology is discovered once. DXGI uses the existing minute refresh,
vendor queries use the existing three-second cadence, and idle GPU
instances need decoding only until all known adapter IDs have been seen.
The 300-sample run used 1.615 ms of process CPU per tick, matching the
previous recorded mean. The wall-time tail grew under compilation load.
See the [performance log](../ops/perf-log.md) for measurements. The CPU
and memory goals remain unchanged.

## 2027-01-01 · TCP details and persistent counters

Reuse disk buffers and the existing PDH collection. Aggregate raw bytes
on the sampler and checkpoint changed totals once a minute and at exit.
Never enumerate TCP owners for the strip. The table poll cost 296 µs on
this PC with 15 connections. Byte queries are bounded to 512 connections.
Reuse the process poll and limit it to visible app tables. Leave the strip
refresh interval, type and hit targets unchanged.

The first 120-sample run used 2.083 ms CPU per tick. Skip vendor reads
in the background only when all adapters have real load readings. The next
run measured 1.172 ms. The two runs were under different system loads.
Keep a bounded text layout cache and use pixel comparisons to check rendering.
The [performance log](../ops/perf-log.md) separates sampling from the live app.

Network uses a single temporary ETW worker where permitted, with ten
event IDs, up to 16 buffers of 64 KiB and bounded PID maps. A six-second
live run saw 3–4 active apps per interval. Closing the worker and logger
took 2.59 ms. The sampler releases them outside the control lock. Only
use the owner-table poll as a fallback. No tracing runs on the strip alone.

## 2027-01-01 · Network activity on the strip

Reuse the two rate histories already kept for the dashboard. Both bars
share one peak over at most 60 samples. Draw up to four extra rounded
rectangles in the existing frame. Skip the bars on short taskbars. There
is no extra sampling, animation timer, text measurement or layout cache.
The [strip measurements](../status/M3-strip.md) cover the drawing cost.

In 0.4.3 the taskbar drops the two activity bars. Their relative scale
was hard to interpret next to the utilization meters. Centering the
existing speed labels over the full height removes the history scan
and the extra drawing calls from the strip. Dashboard graphs retain
their common scale.
