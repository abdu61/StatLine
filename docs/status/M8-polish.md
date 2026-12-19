# M8 — polish & robustness

**Status:** in progress · UI and process review, 2026-12-19

## Goal

Make it feel like a finished Windows component, and fail gracefully everywhere.

## Checklist

- [ ] Hover/press/focus states audited across every control
- [ ] Tooltips with full values; keyboard path for every action
- [x] Empty states: no GPU counters, no battery, no network adapters
- [x] Light/dark snapshots, alpha corners, long process descriptions and dense CPU layouts
- [x] Live taskbar, segment switching, card navigation and Mica on/off at 125% DPI
- [ ] "Unsupported taskbar layout" state with a one-click switch to safe mode
- [ ] Multi-monitor behaviour reviewed (taskbar on secondary, mixed DPI)
- [ ] High-contrast sanity: text remains readable when system colours change
- [x] Settings save and startup failure messages
- [ ] Error surfaces: log failure, tracer arrow
- [ ] Strings extracted for future localization (`statline-core::strings`)
- [ ] Docs sweep: every spec matches the implementation

## Exit criteria

No dead ends in the UI; every failure mode has a visible, calm explanation; the
compatibility matrix in `ops/testing.md` is fully checked off.
