# M6 — dashboard & settings

**Status:** in progress · overview window with live cards and the process table

## Goal

The place to configure and to explore, in one window.

## Checklist

- [x] Window shell: DWM rounded corners, native resize, dark frame
- [x] Dashboard opens or raises a single overview from the strip, tray and a
      second launch. Minimized windows restore and open flyouts close.
- [x] Left navigation: Dashboard / CPU / Memory / GPU / Disk / Network / Battery /
      System / Settings, with a page per module
- [x] Clickable cards, CPU/memory/GPU/disk charts and a full-width final unpaired card
- [x] Single ranked table with threads, CPU, GPU and private working set, up to 12 rows
- [x] Optional native Mica, opaque fallback and live theme changes
- [x] Grouped settings, stable row positions, tested row actions and save failure feedback
- [x] Module pages: CPU cores/processes, memory cache/top apps, disk volumes, network
      adapters, GPU/battery/system detail
- [x] Settings window: theme, interval, units, Mica, strip placement, autostart; changes
      live-apply and persist atomically
- [ ] Window shell: custom title area, remembered bounds (bounds done)
- [ ] Overview: 5-minute chart with hover readout, sortable process table
- [ ] Modules: reorder (drag), per-module meter/threshold/colour (strip visibility done)
- [ ] Appearance: density, labels, opacity
- [ ] Behaviour: secondary monitors, fullscreen, safe mode
- [x] About: version, privacy posture, folders, licence, sensor scope
- [x] Keyboard navigation: Ctrl+Tab cycling, Ctrl+1..9, Ctrl+S, Esc
- [ ] Live preview of strip changes while editing

## Exit criteria

Every setting in `spec/settings.md` is reachable, applies live and persists; the UI
never blocks on disk I/O; keyboard-only operation covers the whole window.
