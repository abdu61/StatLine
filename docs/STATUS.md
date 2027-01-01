# Status

**Milestone:** M3 complete (tier 1) · M4 complete · M5/M6/M8 in progress
**Updated:** 2027-01-01

## Where it stands

The 0.4.2 taskbar puts download and upload meters under the centered
Network readings on the same baseline as the other meters. Both use
the dashboard's recent peak over 60 samples. The Network flyout
reserves three app rows. The dashboard shows as many as fit, up to 12.
Battery and System readings appear on the overview and their own pages.
See [M3](status/M3-strip.md), [M5](status/M5-flyout.md) and
[M6](status/M6-dashboard.md).

The 0.4.2 build passed 261 automated tests, dependency checks, ZIP and
unsigned MSIX packaging. Updating the installed app preserved its settings,
startup and running totals. See [M9](status/M9-release.md).

Every flyout now links to the matching dashboard page without increasing
its dimensions. Client areas restore the arrow after leaving resize edges.
Network shows download and upload trends and app speeds on this PC.
Systems without tracing access fall back to available connection data.
Disk and Network totals include the start date and
persist locally across runs. See [M1](status/M1-metrics.md),
[M5](status/M5-flyout.md) and [M6](status/M6-dashboard.md).

The strip reuses up to 16 DirectWrite layouts. In 0.4.0 all 20 strip snapshots
matched the reference. At 125% scaling the median CPU cost per redraw fell
from 750 µs to 531 µs in paired release measurements.

The 0.3.0 widget leaves the taskbar visible, including on hover. At 100% it
measures 213 × 40 pixels with five metrics. All 8,520 pixels route to the
widget. When Windows reports no battery, the dashboard and keyboard navigation
omit Battery. Missing batteries invalidate the cached health information.

CPU identity now includes a brand fallback and Windows core topology. GPU
identity comes from DXGI even when sensor support is missing. Each detected
adapter has a separate load and the vendor readings have an owner. See
[M1](status/M1-metrics.md) and [M7](status/M7-sensors.md).

Dashboard commands now open or restore the same overview from both context
menus, the tray icon and a second launch. The strip and tray share the
top-level menu owner. Version 4 tray callbacks are decoded by event ID.

The 0.3.0 portable build passed 234 automated tests and the online dependency
checks. An in-place update from 0.2.1 preserved both settings files and the
enabled startup command. The new process attached to the Windows 11 taskbar.
See [M9](status/M9-release.md) for packaging and remaining checks.

The strip is a parented child of `Shell_TrayWnd`, the flyout opens and closes cleanly,
and the per-app breakdown is in: clicking the strip shows the busiest processes by CPU
share, private working set or GPU use. The companion uses the same rankings. The process query
only runs while one of those surfaces is open.

```
strip hosted by Shell_TrayWnd (tier 1)
strip 213x40 at (1468,1036) presented=true tier=child
detail sampling on
```

## Working

- **Strip**: network first, then CPU / MEM / GPU / DISK with meters, transparent background
  and accent text on hover, right-click menu, parented into the taskbar (`WS_CHILD`), `WM_MOUSEACTIVATE`
  suppressed, hides for fullscreen and a hidden taskbar, recreates after an Explorer
  restart via the app message window. Topmost popup remains as an automatic fallback.
  The widget uses fixed slots, continuous hit regions and two densities.
  It measures control bounds where needed, tries both sides of centered Start,
  then shortens rates and reduces the visible set to fit. Tray access remains
  when no reading fits. The next frame restores the user's selection when
  there is room. See [M3](status/M3-strip.md) for the live checks.
- **Flyout**: opens on strip click, toggles closed on a second click, closes on Esc or
  focus loss. A segment click shows only that module — CPU with per-core bars and the
  CPU process table, Memory with commit/cache and top memory apps, Disk with volumes,
  Network with adapters — plus System and Battery. Charts use the accent and turn
  warning yellow / critical red as a value approaches its limit. It is created at its
  final anchored rect and follows the clicked segment within the monitor work area.
  Clicking a different segment switches the panel. The layered panel has transparent
  rounded corners, a subtle border and optional tint with opaque inner cards.
- **Companion**: framed resizable window with a left nav (Dashboard, CPU, Memory, GPU,
  Disk, Network, Battery, System, Settings, About). Module pages show a labelled
  per-core grid (percentage and clock) plus 1/5/15-minute averages and processes;
  memory cache and top memory apps; per-volume and per-adapter rows. `Ctrl+Tab` cycles
  pages, `Ctrl+1..9` jumps, `Ctrl+S` opens settings. Its position and size are
  remembered in `window.json` and restored only when still on a monitor. Optional Mica
  DWM backdrop on the framed windows with opaque fallback. Dashboard cards open
  the matching pages. The shared process table marks the sorted column, shows
  the CPU averaging interval and uses an ellipsis for long display names.
- **Settings**: a framed window from the tray menu, the strip menu, or the companion nav,
  with theme, accent presets, sampler interval, byte units, Mica, strip placement,
  start-with-Windows and per-module strip visibility. The first section has
  CPU only and Show all presets. Reordering rotates the visible metrics and
  keeps hidden slots in place. Mica and settings errors use a fixed-height footer.
  Changes apply live and are saved atomically to `%APPDATA%\StatLine\settings.json`;
  unknown keys are ignored.
- **Packaging**: portable zip script (exe, README, changelog, privacy/access docs,
  licence texts) and an MSIX manifest with `runFullTrust` + a user-toggleable startup
  task. Both build locally; CI verifies fmt/clippy/test/deny/build and produces tag
  artifacts. A multi-size icon is embedded in the exe and the tiles are regenerated by
  `scripts/make-icon.ps1`.
- **Per-app breakdown** groups by executable, then resolves Windows descriptions
  for the leading rows. Independent rankings retain heavy private memory users
  even at zero CPU. CPU time includes all logical processors and requires a valid
  PID and creation-time baseline. Unknown values use a dash. Cached display names
  are local and bounded. See [metrics](spec/metrics.md) for grouping differences.
- **Sensors**: ACPI "System" temperature via PDH (5 s), drive temperatures via
  `IOCTL_STORAGE_QUERY_PROPERTY` (5 min cache, volume → disk mapping), battery health,
  temperature and cycle count via `IOCTL_BATTERY_QUERY_INFORMATION` (30 s). GPU vendor
  telemetry rides the 3 s GPU cadence: NVML for NVIDIA, ADL PMLog/Overdrive5 for AMD
  (temperature, fan, power, clocks). Unsupported readings stay unavailable.
  The GPU inventory and utilization also supply the strip.
- **CPU detail** shows busy time, 1/5/15-minute averages, per-core clocks
  and speed relative to the nominal base. While details are visible, Windows
  processor performance feedback can report speeds above base. Power state
  clocks are the fallback when the rate is unavailable or warming up.
- **Memory detail**: commit/cached plus aggregate page-file (swap) usage from
  `SystemPageFileInformation`, all converted from pages to bytes.
- **Disk detail**: aggregate rates, tracked totals and per-volume used/total, temperature, plus
  per-physical-disk rates and busy percentage from named PDH instances (`Disk 0 C:`),
  and each drive's bus type and model (`NVMe SAMSUNG MZVLQ512HALU-00000`) from
  `StorageDeviceProperty` on a zero-access handle. Raw capacity and
  `IOCTL_STORAGE_PREDICT_FAILURE` need administrator access, so capacity is summed from
  volumes and no health badge is invented.
- **Network detail**: only real interfaces (NDIS filter miniports are excluded), with
  per-adapter rates, tracked and session totals, app speeds, negotiated link speed
  (`MIB_IF_ROW2.TransmitLinkSpeed`, e.g. "Wi-Fi · 866 Mbps") and, on WLAN, the SSID and
  signal quality from `wlanapi` (opt-in and only while Network is open).
- **System detail**: Windows edition/build (corrected to "Windows 11" from the build
  number, since ProductName still says Windows 10 on many builds), computer name, process
  count, and every populated memory slot with capacity, DDR generation and configured
  speed from SMBIOS type 17 (`GetSystemFirmwareTable('RSMB')`), read once at the first
  system sample and skipped in safe mode. The bank locator rides the value because laptop
  firmware repeats the device locator for both SODIMMs.
- **Tray tooltip**: one line mirroring the strip (`CPU 23% · MEM 57% · …`), rebuilt from
  the same segments, so the values stay readable while a fullscreen app hides the strip.
- **GPU detail** reports the busiest engine for the system and for each executable
  group. Dedicated usage and capacity come from matching PDH and DXGI adapters.
- **DPI**: process is per-monitor-v2 aware. The strip re-reads the taskbar DPI each tick
  and rebuilds its surface when the scale changes; the companion handles
  `WM_DPICHANGED` with the suggested rectangle and re-renders at the new scale.
- **Sampling** on 2026-12-26 measured 0.37% of one core for the visible
  widget over five minutes on the reference AMD machine. Working set was
  33.3 MiB after one minute and 27 MiB at five. CPU exceeded the 0.2%
  target. See the [performance log](ops/perf-log.md) and [ADR 0006](adr/0006-strip-repaint-cost.md).
- **Lifecycle**: single instance, autostart commands, 1 MB × 3 log rotation, panic hook,
  `--tray-only`. Startup is a per-user `Run` value that only a release `statline.exe`
  may write; debug builds and test harnesses are refused, stale paths are repaired, and
  `--startup-status` reports the exact command. No elevation.
- **Access**: first-run tray notification, an Access/Writes/Startup block in About,
  `docs/ACCESS.md`, `PRIVACY.md`, and `docs/PUBLISHING.md`. The MSIX declares only
  `runFullTrust` plus a disabled-by-default startup task.

## Next, in order

1. **Settings complete**: theme, interval, units, temperature, density, strip order,
   per-module visibility, Mica and start-with-Windows all apply live. `--safe-mode`
   remains a CLI flag rather than a Settings row.
2. **Sensors out of reach**: CPU package/per-core temperature and fan RPM need a kernel
   driver; GPU vendor telemetry is implemented (NVML/ADL), so an NVIDIA machine is only
   needed to exercise that path.
3. **Packaging** for 0.4.0 passed locally for the ZIP and unsigned MSIX.
   Physical sign-in, long soak and Store signing checks remain outstanding.
4. **Polish**: physical multi-monitor testing, per-pixel blur behind the flyout (needs a
   composition swapchain). `--safe-mode` and `--reset-settings` exist as diagnostics.
   Verified: a native `tooltips_class32` will not pop for a stacked/child layered window
   of `explorer.exe`, even with `TTF_TRACK` + `TTM_TRACKACTIVATE`, so the strip has no
   hover tooltip; the flyout carries the same information on click. The **tray icon's**
   tooltip does mirror the strip, which is what stays reachable while a fullscreen app
   hides the strip itself.

## Measured

On 2026-12-19, live checks at 125% covered strip alignment, switching between
CPU and Memory, card navigation, Escape and Mica on and off. The release sampler
averaged 1.432 ms of CPU per tick over 120 samples, with 17.8 MB working set.
The figures below are historical whole-app measurements.

| Mode | WS | Private | Handles |
|---|---|---|---|
| `--tray-only` | 10.6 MB | 1.8 MB | 145 |
| strip live, parented (tier 1) | 30.0 MB | 14.5 MB | 314 |
| companion + process table | 38.9 MB | 17.9 MB | 374 |

The 2026-12-19 release run measured 2.88 ms per warm process query with 263
processes and 8.73 ms on first use. The provider runs at most every two seconds
while the flyout or companion is open. See [the performance log](ops/perf-log.md).
Handles and private bytes are flat across companion open/close cycles. Sensors are gated
the same way: the idle tight-loop sample is 0.46 ms, and opening a detail surface raises
the average to ~2.3 ms/sample (process table dominates).

## Log

- M0 scaffold · M1 metrics · M2 renderer · M3 strip live, parented into the taskbar ·
  M4 lifecycle · M5 flyout verified, top processes · M6 companion window + process table ·
  M7 drive/battery/ACPI sensors (GPU vendor sensors pending) · M9 portable zip + MSIX.
