# Spec — flyout

A 360 × up-to-520 DIP panel that opens above the strip. The existing header
includes a 94 × 30 DIP Dashboard shortcut. Click or press Enter or Space
to open the matching page. Keep the title, header height and outer size.

```
┌──────────────────────────────────────────┐
│ CPU                              23%     │  ← card: header + big value
│ ▁▂▃▅▆▇███▇▆▅▃▂▁ (60 s)                   │
│ 16 cores · 4.2 GHz                       │
│ ▮▮▮▯▮▮▯▮▮▮▮▯▮▮▮▮  per-core bars          │
├──────────────────────────────────────────┤
│ Memory                           62%     │
│ 9.8 / 16.0 GB · commit 11.2 / 19.0 GB    │
├──────────────────────────────────────────┤
│ GPU                              8%      │
│ 1.1 / 8.0 GB · 54 °C · 12 W              │
├──────────────────────────────────────────┤
│ Disk                             4%      │
│ C: 412 / 931 GB · R 12 MB/s W 3 MB/s     │
├──────────────────────────────────────────┤
│ Network                                  │
│ ↓ 1.24 MB/s   ↑ 84 KB/s                  │
├──────────────────────────────────────────┤
│ Top processes                            │
│ Code          4.2%   612 MB              │
│ Edge          1.8%   388 MB              │
│ …                                        │
├──────────────────────────────────────────┤
│ Dashboard                    Settings    │
└──────────────────────────────────────────┘
```

## Behaviour

- Clear to transparent and draw a 16 DIP rounded panel with a 1 DIP border.
  Optional Mica uses a light tint here, with opaque inner cards.
- Opens anchored: `x = clamp(segment_center − width/2, screen.left + 8, screen.right − width − 8)`,
  `y = strip.top − height − 8`; if it would leave the monitor, open below.
- Clicking a different segment switches the existing panel directly to that metric.
  The table highlights the selected ranking for CPU, private working set or GPU.
- While open, ignore small horizontal tray shifts if the same-size segment
  still overlaps its original position. Re-anchor on a new click, a new
  taskbar row, a resize or a larger move.
- Focused flyouts omit the Battery and System footer. Network reserves three
  app rows across loading, empty, active and connection-only states. With Wi-Fi
  details enabled, reserve the SSID line while a wireless adapter is present.
- Close on focus loss, Esc or another click on the selected segment.
- Compact dense CPU grids and summarize overflow detail rows to fit the monitor.
- Updates live from the same snapshot; no separate sampling.

## Cards

Each card is optional and ordered by user preference (same order as the strip).

| Card | Content |
|---|---|
| CPU | 60 s area sparkline, total %, per-core mini bars, frequency |
| Memory | used/total, commit, cached, 60 s line |
| GPU | busiest engine, dedicated VRAM, optional temperature, fan and power, per-app GPU leaders |
| Disk | Live and cumulative read/write, tracking date, capacity and drive temperature |
| Network | Tracked downloads/uploads, adapter rates, session and recent app speeds or available connection data |
| Battery | %, time left, rate, health, temp |
| System | uptime, processes, threads, handles, ACPI "System" temperature |
| Processes | up to 5 grouped rows, selected utilization and private working set |

## Performance

- Rendered only when open; while open it redraws at most once per tick.
- Process table is sampled on the first tick at least 2 s after the previous query
  while the flyout or companion is open. It stops when both are closed.
- No animation on open beyond a 90 ms fade (skipped if "reduce motion" is on).
