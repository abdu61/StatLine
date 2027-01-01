# Spec — companion window

One framed window, 880 × 640 DIP client area, resizable. The renderer fills the client area.

The nav carries a pulse mark, line icons and keyboard hints. The page title shares a
line with uptime and process count. The active nav item gets a tinted highlight.

```
┌────────────┬───────────────────────────────────────────────┐
│  StatLine  │  Dashboard                                    │
│            │  ┌─────────────────┐ ┌─────────────────┐      │
│  Dashboard │  │ CPU 23%  ▁▂▃▂▅  │ │ MEM 62%  ▅▅▆▇█  │      │
│  CPU       │  └─────────────────┘ └─────────────────┘      │
│  Memory    │  ┌─────────────────┐ ┌─────────────────┐      │
│  GPU       │  │ GPU  8%         │ │ Disk 4%         │      │
│  Disk      │  └─────────────────┘ └─────────────────┘      │
│  Network   │  ... Battery, System cards                     │
│  Battery   │  Top processes    Threads   CPU   GPU   Memory  │
│  System    │                                                │
│  Settings  │                                                │
└────────────┴───────────────────────────────────────────────┘
```

## Navigation

The left column is a fixed 170 DIP nav. Items: Dashboard, CPU, Memory, GPU, Disk,
Network, Battery, System, Settings. Clicking an item switches the page; Settings opens
the separate settings window. The selected item gets a rounded background and the
accent colour.

- **Dashboard** — clickable module cards in two columns, then one ranked process
  table. An unpaired card spans the grid. The table fits up to 12 rows.
- **CPU** — CPU card with a 60 s chart, per-core bars, frequency and the CPU process table.
- **Memory** — memory card (used/total, commit), cached row, top processes by working
  set.
- **GPU** — utilization, VRAM, and vendor temperature/fan/power when available.
- **Disk** — live rates, tracking date, aggregate bytes read and written, drive
  identity, per-volume used/total and temperature rows.
- **Network** — download and upload graphs with a shared scale, tracking date,
  persistent totals, per-adapter rates and session totals. Show app download
  and upload speeds including local traffic. Fall back to connection data.
  Reserve app rows by window height, up to 12, independent of the active app count.
- **Battery / System** — show readings on the overview and their own pages only.
  Hide Battery in the sidebar and cards when no valid reading
  exists. Reflow the grid and use the same visible order for clicks and shortcuts.
  If the current Battery page disappears, return to the overview. The System page
  adds the Windows edition/build, computer name and process count.
- **About** — version, privacy statement, settings/log folders, licence, and what the
  sensor stack does and does not provide.

Module pages are built from the same `flyout::Model` focused on the page's module, so
the flyout and companion never disagree.

## Visual rules

- DWM rounded corners and system border; immersive dark mode follows the theme.
- Optional **Mica window effect** (`appearance.mica`): `DWMWA_SYSTEMBACKDROP_TYPE = 2`
  on the framed companion and settings windows. The layered flyout cannot host a DWM
  backdrop and uses a light tint when transparency is enabled. Framed windows
  revert to opaque clients when Windows disables transparency or DWM setup fails.
- Cards use an 11 DIP radius, 10 DIP gutters and 22 DIP page padding.
- Fit both client dimensions and expand cards to fill available width. Dense
  CPU layouts use compact meters. Long descriptions end with an ellipsis.

## Interaction & keyboard

- Choosing Dashboard on either context menu, activating the tray icon or
  starting another copy opens the overview. Restore a minimized window,
  preserve maximization, close any flyout and reuse the existing frame.
- Click a nav item to switch pages; Esc closes the window.
- Settings open from the nav or the tray menu; changes apply live.
- Closing the window hides it; the app keeps running in the tray.

## Performance

- The companion samples only what it displays; process and sensor providers stop when
  the window closes.
- Charts are in-memory ring buffers; no disk history in v1.
- Open cost measured at ~39 MB WS / ~18 MB private with the process table active, flat
  across open/close cycles.
