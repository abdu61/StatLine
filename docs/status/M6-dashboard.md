# M6 — dashboard & settings

**Status:** in progress · overview window with live cards and the process table

## 2027-01-01

In 0.4.1 Battery and System readings stay on the overview and their
dedicated pages. Focused pages can use the recovered space for details
and processes. The Network table fills a stable number of rows based
on window height, up to 12. Verified CPU, Network, Battery, System and
the battery-free overview in rendered snapshots.

Network has separate download and upload graphs with a shared peak and up
to 60 samples. The app speed table gets the space below the detail rows.
Reviewed dark 100% and light 125% snapshots. Disk shows the tracking date
and aggregate transfer totals above the drive list.
The flyout opens the corresponding page, including from a minimized
companion. An automated test verified the resize cursor on the bottom
border and the standard arrow on client re-entry. Minimizing the only
Network surface stopped its real-time session in the live test.

## 2026-12-26 · PCs without a battery

Dashboard, details and sidebar omit Battery when readings are unavailable.
Clicks and Ctrl+number follow the visible order. Ctrl+Tab cycles available
pages in either direction and Ctrl+S opens Settings. An open Battery page
returns to Dashboard if the battery disappears. Reviewed synthetic desktop
overview and CPU captures, and tested sidebar hit targets at four DPIs.

## 2026-12-26 · Taskbar controls

Settings starts with **Show on the taskbar** and offers **CPU only**,
**Show all**, and five individually labeled switches. The side is a preference
when space is tight. The ordering preview includes only enabled metrics.
Presets preserve the saved order and the Dashboard keeps all pages.

Checked the click map with scaled previews and on the live window. Verified
CPU alone, hiding the final reading, restoring all five, switching size and
placement, and returning to the original profile with matching file hashes.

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
