# Changelog

All notable changes to StatLine are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.3] - 2027-01-01

### Taskbar

- Network shows just the download and upload speeds, centered together
  over the full height of the widget. The two unlabeled bars are gone.
  CPU, memory, GPU and disk keep their meters.
- Click Network for the three busiest apps or open the dashboard to see
  the download and upload graphs.

## [0.4.2] - 2027-01-01

### Taskbar

- Network now has two activity bars aligned with the other taskbar meters.
  The left bar shows download and the right shows upload. Both use the
  highest rate seen in either direction over the last 60 samples.
- The Network widget keeps its size and click target. On short taskbars,
  all meters hide together to keep the text readable.

## [0.4.1] - 2027-01-01

### Taskbar and dashboard

- Center the two Network readings in their taskbar slot and align them with
  the adjacent metrics, including in Compact mode.
- Keep three app rows in the Network flyout as traffic changes. Open
  **Dashboard ↗** for a longer list that fits the window. When Wi-Fi
  details are enabled, the network name fills its space as it arrives.
- Keep an open flyout steady when a temporary tray icon shifts the widget slightly.
- Keep Battery and System on the dashboard overview and their own pages.
  Other pages and focused flyouts now give that space back to the selected metric.

## [0.4.0] - 2027-01-01

### Network and disk

- Compare the download and upload graphs and see which apps are moving
  data. Per-app speeds include local transfers. Where Windows limits
  access, StatLine shows available connection speeds or counts.
- Disk now shows total bytes read and written. Network shows total bytes
  downloaded and uploaded alongside the current session. Both show when
  tracking started. Totals survive app restarts and Windows reboots.
- StatLine saves totals and counter baselines in
  `%LOCALAPPDATA%\StatLine\transfers-v1.json`. It stores no app or connection
  history. Earlier usage and gaps across counter resets cannot be recovered.

### Taskbar and dashboard

- Select **Dashboard ↗** in any flyout to open its matching page. Enter
  and Space also work. The shortcut fits in the existing header.
- The pointer returns to the normal arrow when leaving a resize border.

### Efficiency

- Reuse taskbar text layouts, disk counter buffers and system readings.
- Skip GPU sensor calls in the background when Windows already supplies
  utilization for every detected adapter. Keep the fallback for missing readings.
- Query connected apps only while Network is visible. Skip process scans on
  pages without an app list and avoid repeated drive probes on quick tab switches.

## [0.3.0] - 2026-12-26

### Taskbar and Settings

- The taskbar stays visible behind the readings. Smaller labels and values
  leave more room for the meters and your apps. Hover highlights the text.
- PCs without a battery skip battery queries beyond Windows power status.
  The Battery page and card disappear and System takes the available space.
  Keyboard shortcuts follow the visible pages.
- Choose **CPU only**, **Show all**, or individual metrics at the top of
  Settings. The Dashboard keeps all available pages. Turning everything off leaves
  Settings available from the tray.
- The widget checks for open space around Start, pinned apps, Widgets and the
  tray. It can use the other side of centered Start, switch to compact readings,
  temporarily show fewer metrics, or yield to the tray until space returns.
- Click anywhere in a metric, including the space between its letters and
  around the meter. Gaps go to the nearest metric. A drag across two metrics
  cancels the click. Missing readings keep their place with a dash.

### Hardware

- CPU details now include the model, physical cores and threads when available.
  Windows can also report separate performance and efficiency core counts.
  On x64 a missing or generic registry name falls back to the CPU brand string.
- GPU details now list Windows graphics adapters and their individual loads,
  including integrated graphics. The sensor source is labeled separately on
  multi-GPU systems. Driver support determines which readings are available.
- NVIDIA detection checks both supported driver locations and enumerates
  devices. Fixed the fan RPM request and added support for newer temperature
  readings. GPU providers can recover after a driver reset.

## [0.2.1] - 2026-12-19

### Fixed

- Choosing Dashboard from the taskbar or tray now opens the window, restores
  it if minimized and brings it forward. Launching StatLine again opens the
  running Dashboard. Windows tray mouse and keyboard callbacks are recognized.
- CPU details now show current speed, base clock and the percentage above base
  during boost. The per-core grid and overview use Windows performance feedback
  when available. CPU usage still shows how much time the processor was busy.

## [0.2.0] - 2026-12-19

### Changed

- Rounded taskbar flyout, clickable dashboard cards, larger text, grouped settings
  and an optional Mica backdrop on supported Windows 11 systems.
- Friendly local app names and independent CPU, private memory and GPU rankings
  with the CPU averaging interval shown above the process list.

### Fixed

- High memory users could disappear after an early CPU/GPU cut. Shared pages,
  parallel GPU engines and reused process IDs could inflate readings.
- Changing Wi-Fi details and strip order now updates the matching setting.
  Settings report write failures, and the strip follows the selected refresh interval.

## [0.1.0] - 2026-11-08

First public release.

### Changed

- The strip no longer does unnecessary work every tick: it re-renders and re-presents
  only when the readout, the hover state or the size changed, the text widths measured
  for layout are reused by the painter instead of being measured twice, and the taskbar
  geometry (which reads `TaskbarAl` from the registry) and the fullscreen check are
  cached for 500 ms instead of running at 1 Hz.
- Measured idle CPU with the strip visible is **0.39 %** of one core, not the 0.2 % the
  budget asked for. The gap is Direct2D drawing, not bookkeeping; see
  [`docs/adr/0006-strip-repaint-cost.md`](docs/adr/0006-strip-repaint-cost.md) for the
  measurements and the rejected alternatives. Tray-only measures 0.000 %.
- The per-row settings handler moved into a free function with a test that walks every
  row the Settings page draws and fails if an index has no handler or changes nothing.
  The row list and the `match index` are written separately, so inserting a row without
  shifting the arms silently makes a click change the wrong setting.

### Fixed

- A `settings.json` saved with a UTF-8 byte-order mark (which is what Notepad writes by
  default) was treated as corrupt: it was quarantined and every setting silently reset to
  the default. The loader now strips the BOM before parsing.
- The strip used one threshold pair (85/95 %) for every module while the flyout used
  85/95 for CPU and memory and 90/98 for GPU and disk, so the same reading could be
  yellow in the strip and normal in the panel. Both now share the per-module table.
- Per-monitor DPI: the strip re-reads the taskbar DPI every tick and rebuilds its
  surface at the new scale, and the companion handles `WM_DPICHANGED` by adopting the
  suggested rectangle and re-rendering. Moving between monitors no longer leaves
  blurry or clipped text.
- Startup no longer launches a console test binary. The `Run` value was written by an
  autostart unit test (`target\debug\deps\statline_win-*.exe`) because it used
  `current_exe()`; the tests now only read/refuse, a release-only `statline.exe` guard
  protects the key, and a stale value is repaired on launch. `--startup-status` reports
  the exact command and whether it matches.
- Network ignores NDIS filter miniports (`Native WiFi Filter Driver`, NPCAP, QoS
  Packet Scheduler, WFP…). They duplicated the physical adapter's counters, flooding
  the page with rows and multiplying the aggregate rate.
- Strip rates use three significant digits and reserved widths. Changing digits or
  units (KB/s vs MB/s) no longer resizes the network segment or shifts the strip.
- Strip placement now respects Windows 11 taskbar alignment. Right anchors to the tray;
  Left uses the far-left free area on a centred taskbar, or the space after the app
  buttons when the taskbar is left-aligned, instead of overlapping Start/apps.

### Added

- The tray icon's tooltip mirrors the strip: `StatLine — CPU 23% · MEM 57% · GPU 8% ·
  DISK 4% · NET ↓1.18 MiB/s ↑82.0 KiB/s`. The strip hides itself while a fullscreen app
  owns the screen, which is exactly when a glanceable number is wanted, so the values
  stay reachable from the notification area. Updated only when the text changes, and the
  text is built from the same segments the strip draws.
- Strip order setting. A row in Settings cycles the left-to-right order of the enabled
  modules; the strip is rebuilt on the next tick. Order is stored as slot names, so a
  hand-edited or partial list is normalized (missing slots appended, duplicates dropped)
  rather than losing a module.
- Strip density setting: Comfortable (default, 14 px inset from the taskbar) or Compact
  (6 px, a taller strip for a short taskbar or a denser readout). The window height and
  surface rebuild on the next tick, so it applies live.
- Temperature scale setting (Celsius or Fahrenheit). Samples stay in Celsius and only
  the printed values convert, so the cards, detail rows and settings warning all follow
  one switch. Applies live.
- Disk page names the physical drive: bus type and model (`NVMe SAMSUNG
  MZVLQ512HALU-00000`) plus the capacity of the volumes on it. Read once from
  `IOCTL_STORAGE_QUERY_PROPERTY` on a zero-access handle, so no elevation. Raw
  capacity and `IOCTL_STORAGE_PREDICT_FAILURE` both need administrator access to
  `\\.\PhysicalDriveN`, so capacity is summed from volumes and no fabricated
  health badge is shown.
- Per-process GPU usage. The GPU page lists the apps actually using the GPU, with
  their share of engine time, from the same `\GPU Engine(*)\Utilization Percentage`
  counter Task Manager reads. Works on integrated GPUs and needs no vendor SDK; the
  process table's top-N cut now ranks by the larger of CPU and GPU share so a GPU-heavy
  app is not dropped on an idle CPU.
- System page lists installed memory modules from SMBIOS: slot, capacity, generation
  (DDR4/DDR5/LPDDR5…) and configured speed in MT/s, plus the channel locator so two
  SODIMMs that share a device locator stay distinguishable. Read once on the first
  system sample, and skipped entirely in `--safe-mode`.
- `--safe-mode` limits sampling to documented CPU/memory/system counters, and
  `--reset-settings` deletes `settings.json` + `window.json`. Both are diagnostics for a
  machine where a provider misbehaves.
- Process rows show their live thread count and, for grouped executables, how many
  processes the row covers (`chrome.exe (14)`), so a summed percentage is not mistaken
  for one runaway process.
- Companion keyboard navigation: `Ctrl+Tab`/`Ctrl+Shift+Tab` cycle pages,
  `Ctrl+1`–`Ctrl+9` jump to a nav item, `Ctrl+S` opens settings. Clicking the tray icon
  now toggles the dashboard instead of a folder.
- A real application icon: multi-size ICO embedded in `statline.exe`, used by the
  tray and framed windows, with refreshed MSIX tiles. `scripts/make-icon.ps1` is the
  reproducible generator; the build embeds it when the Windows SDK `rc.exe` exists.
- First-run access notification and an Access/Writes/Startup block in About, plus
  `docs/ACCESS.md`, `PRIVACY.md` and a publishing checklist.
- Visual refresh: a LIVE chip in the nav, a short accent rule under page titles,
  outlined cards and an accent marker on the active nav item.
- Disk page shows per-physical-disk read/write and busy percentage from named PDH
  instances (`Disk 0 C:`), alongside the aggregate and per-volume rows.
- Network page shows the connected Wi-Fi SSID and signal quality (WLAN API). The query
  costs ~12 ms, so it only runs while a detail surface is open and refreshes with the
  15 s interface list.
- The GPU card includes the adapter name; the companion remembers its position and size
  in `window.json` and only restores a rectangle that still intersects a monitor. Closing
  it with X now lets the Dashboard menu open it again.
- System page shows the Windows edition/build and computer name (registry, read once),
  alongside process count, thermal state and battery summary.
- Memory page gains an Available row; the network card shows its link speed; the bench
  gate now uses the wall-clock sample time instead of the scheduler-quantized CPU time.
- Per-process rows are grouped by executable, so Chrome, svchost and friends appear once
  with summed CPU and memory.
- Memory page shows commit, **swap/page-file** usage (`SystemPageFileInformation`) and
  cache; network rows show link speed (e.g. "Wi-Fi · 866 Mbps"); the battery page shows
  time left, rate and design/full capacity.
- Processor name and base clock from the registry, shown on the CPU card.
- GPU vendor telemetry loaded lazily from the installed driver: NVML for NVIDIA and ADL
  PMLog/Overdrive5 for AMD. Temperature, fan, power and clocks appear on the GPU page
  and in `--probe`. Verified on this AMD APU (Radeon graphics, 56 °C, 4 W, 400 MHz /
  1.2 GHz).
- CPU core grid with per-core percentage and clock from `CallNtPowerInformation`, in the
  flyout (two columns) and companion (four columns).
- Per-module strip visibility in Settings (CPU, memory, GPU, disk, network); the flyout
  and companion stay complete.
- About page in the companion: version, privacy posture, settings/log folders, licence
  and the sensor scope.
- CPU 1/5/15-minute smoothed averages (real elapsed time, not fixed ticks), shown on the
  CPU page and in `--probe`.
- Battery cycle count on the battery card when the firmware reports it.
- Accent presets (System, Blue, Green, Purple, Orange, Teal, Pink) applied to the strip,
  flyout, companion and settings; System reads the Windows DWM accent.
- Charts and meters use the accent normally and switch to warning yellow or critical
  red as a value approaches its limit (CPU/MEM 85/95, GPU/DISK 90/98).
- Mica warning in Settings: DWM blur can cost GPU power and battery. The flyout panel
  becomes lightly translucent when Mica is on.
- Binary/decimal units setting, applied live to the strip, flyout and companion.
- Companion left navigation: Dashboard, CPU, Memory, GPU, Disk, Network, Battery,
  System and Settings, with a dedicated detail page per module.
- Optional Mica window effect on the framed companion and settings windows
  (`appearance.mica`).
- Module-focused flyout: clicking a segment shows only that module's detail (per-core
  CPU bars, memory commit/cache, per-volume and per-adapter rows) plus System and
  Battery. CPU and Memory include their matching process tables.
- Network segment moved to the front of the strip so its variable rate text no longer
  shifts the other segments.

### Fixed

- The flyout now opens at its final anchored position and grows upward when the process
  table arrives, instead of appearing under the strip or being clipped.

### Added

- Taskbar strip, parented into `Shell_TrayWnd`: CPU, memory, GPU, disk and two-line
  network readouts with per-segment hover and a right-click menu. Falls back to a
  topmost popup if the shell refuses the parent link.
- Flyout on strip click with 60-second area charts, per-module cards, the top five
  processes, Esc/click-away dismissal, and segment focus (MEM sorts by working set).
- Companion window: framed, resizable, with a card grid and an eight-row process table.
- Per-app breakdown from `NtQuerySystemInformation`, sampled at 2 s only while a
  detail surface is visible.
- Driver-free sensors: ACPI system temperature (PDH), drive temperature
  (`IOCTL_STORAGE_QUERY_PROPERTY`), battery health and temperature
  (`IOCTL_BATTERY_QUERY_INFORMATION`). Every source hides when unavailable.
- Settings window: theme, sampler interval, strip placement and start with Windows;
  applied live and persisted atomically to `%APPDATA%\StatLine\settings.json`.
- Tray menu with pause/resume, show/hide strip, dashboard, settings and exit.
- Single instance, autostart commands, rotating log, panic hook, `--probe`, `--bench`,
  `--profile`, `--render-snapshots`, `--tray-only`.
- Packaging: portable zip script, MSIX manifest with `runFullTrust` and a startup task,
  CI for fmt/clippy/test/deny/build, README with screenshots, third-party notices.

### Performance

- 0.46 ms CPU per sample with detail providers off (tight loop); about 2.3 ms/sample
  while a detail surface is open, dominated by the process table.
- 30 MB working set / 14.5 MB private with the strip live; flat handles over a soak.
