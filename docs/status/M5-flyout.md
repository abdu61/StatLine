# M5 — flyout

**Status:** in progress · opens, closes and shows the live process table

## 2027-01-01

In 0.4.1 the Network flyout keeps three app slots while loading, idle,
active or using the connection fallback. A wireless adapter with Wi-Fi
details enabled reserves the SSID line from the first frame. Small tray
changes no longer move the panel while the original target still overlaps.
Focused flyouts omit the Battery and System footer.
In 35 live checks at 125% the 450 × 475 Network panel held its position
while a tray change moved the strip by 40 pixels. Switching to CPU still
followed the new selection.

Verified the Network and Disk flyouts at 125% with real taskbar clicks.
Both show persistent totals and a start date. Network preserves session
traffic and ranks apps by download plus upload. Synthetic snapshots cover
both speeds and the connection fallback. All ten flyout snapshots retain
their dimensions with the new Dashboard shortcut. Verified live mouse
navigation from Network and Enter from Disk at 125%.

## 2026-12-26 · Hardware identification

The focused CPU view includes its model, core counts, threads and boost.
The GPU view can list the utilization and name of each adapter followed by
separate sensor ownership, readings and clocks. Inspected the dual-adapter
fixture at 125% and the live CPU view at 100%.

## Goal

One glance gives the whole picture, without opening a window.

## Checklist

- [x] Layered popup with 16 DIP alpha corners and an outline anchored above the clicked segment
- [x] Switch directly between segments, close on the selected segment
- [x] 360 × up to 520 DIP layout with bounded core meters and ranked process columns
- [x] A segment click shows the selected module and its own details
- [x] CPU detail: per-core bars, frequency, CPU process table
- [x] Memory detail: used/total, commit, cache, top memory apps
- [x] Disk/Network detail: per-volume and per-adapter rows
- [x] Re-anchors on content changes within the selected monitor's work area
- [x] Open/close rules: focus loss, Esc, click-outside, strip click again
- [x] Only samples processes while visible (`set_process_table` gate)
- [ ] Overview click (strip padding) needs a deliberate hit target; the strip is fully
      covered by segments today
- [ ] Footer actions: Dashboard, Settings
- [ ] Wheel scrolling with no permanent scrollbar chrome
- [ ] Reduce-motion respected (no fade)
- [ ] Close on display change

## Exit criteria

Anchoring is correct on both edges and both placements; content updates live; opening
the flyout costs < 8 MB working set and returns to baseline on close.
