# M3 — taskbar strip

**Status:** complete for v1 · strip is a parented child of `Shell_TrayWnd` (tier 1)

## 2027-01-01

In 0.4.3 the taskbar shows download and upload speeds without activity
bars. Each line centers in its fixed slot. The pair centers vertically
over the full strip height. Only the dashboard uses the peak of the
traffic history. The strip skips that scan and the extra meter drawing.
A pixel test checks unequal rates at four heights and four display
scales, including the space previously reserved for the bars. The
vertical margins differed by at most one pixel locally. The Network
dashboard and empty, single-app and busy flyout PNGs matched 0.4.2.
One release run of 500 frames at 125% averaged 625 µs CPU per redraw.

In 0.4.2 download and upload get equal-width bars on the same baseline
as CPU, Memory, GPU and Disk. Their scale comes from the existing graph
history (60 samples). No additional counters, queries or timers.
Verified the meter row and the short-bar text-only layout in pixel
tests at 100%, 125%, 150% and 200%. Reviewed live 125% taskbar captures
with changing traffic as well as idle, asymmetric and Compact snapshots.
Across 32 paired runs at 125% (500 frames per run), median CPU time
per redraw was 688 µs on 0.4.1 and 734 µs on 0.4.2. Individual runs
ranged from 500–938 µs and 469–1063 µs respectively. This benchmark
covers drawing and segment creation, excluding sampling and presentation.

In 0.4.1 both Network readings center in the existing slot and share
the adjacent modules' text area. A Direct2D pixel test checks idle
readings at 100%, 125%, 150% and 200%. Reviewed full and compact
snapshots, including asymmetric rates. No new text measurements.
The median CPU time per redraw in 11 paired release runs of 500 frames
at 125% was 563 µs with centering and 594 µs in the previous benchmark
binary. This measures drawing only. The two timing ranges overlap.

All 20 strip PNGs were identical after enabling text layout reuse. Over
11 paired runs of 500 redraws each at 125% DPI, median CPU per redraw
fell from 750 to 531 µs and wall time from 1.042 to 0.929 ms.

## 2026-12-26 · Transparent strip

Removed the visible plates in both states. Labels use 8.5 DIP and values
11 DIP. Rounded meters get 2.5 DIP. The visible five-metric widget now
uses 213 × 40 pixels at 100%, freeing 19 pixels. Verified all 8,520 points
with WindowFromPoint and inspected light, dark, compact and live captures.
The 500-frame drawing test at 125% averaged 812.5 µs CPU per frame.

## 2026-12-26 · Layout and input

- Tested centered and left-aligned app groups, Widgets, tray expansion,
  fractional DPI, negative origins, unavailable bounds and vertical bars
  with synthetic geometry. Very short, vertical and full bars use the tray.
- On the live 1920 × 1080 desktop with left-aligned Start, UI Automation
  detected 19 buttons and the last app ended at x=583. The ReBar proxy
  ended at 451. Verified Compact on the left and Comfortable on the right.
- Before the fix, 152 of 864 sampled points hit the widget. After the fix
  `WindowFromPoint` returned the strip at all 9,280 pixels of the 232 × 40
  child. Press/release pairs on the upper edge opened all five matching
  flyouts. A cross-metric drag opened none. The Dashboard command also opened.
- Inspected real taskbar captures and synthetic previews at 26–40 DIP.
  Physical centered Start and multi-monitor tests remain outstanding.

## Done

- [x] `Shell_TrayWnd` / `TrayNotifyWnd` discovery, DPI from the taskbar
- [x] Tier 1: `WS_CHILD` of `Shell_TrayWnd` via `SetParent`, with a verified parent
      link and a runtime fallback to the topmost tier
- [x] Layered child presentation through `UpdateLayeredWindowIndirect`
- [x] Geometry: right-anchored to the tray, vertically centred, overlap guard,
      screen→parent-client mapping for every move
- [x] Dirty-free rendering: redraw every tick into a DIB, present via ULW
- [x] Hides for fullscreen / presentation mode / hidden taskbar
- [x] Rounded hover, fixed measured slots, hit testing against the last painted frame
- [x] Segment-relative flyout anchors and timer cadence matching the selected interval
- [x] Right-click → tray context menu
- [x] Click → flyout, verified open/toggle/Esc with synthetic input
- [x] `WM_MOUSEACTIVATE` → `MA_NOACTIVATE`: clicks never steal focus
- [x] Explorer restart: the app message window handles `TaskbarCreated` and recreates
      the strip for both placement tiers
- [x] `--tray-only` escape hatch; strip on by default
- [x] 60 s soak: WS 29.9 → 30.0 MB, private 13.9 → 14.5 MB, handles 310 → 314 (flat)

## Remaining

- [ ] Auto-hide taskbar: follow the edge reveal animation instead of just hiding
- [ ] `WM_DPICHANGED` handling (DPIs today are read every tick, which covers most of it)
- [ ] Multi-monitor placement option

## Notes that cost hours

- **`pblend: null` breaks ULW** with `ERROR_GEN_FAILURE`, which reads like a driver
  problem. It also made tier 1 look impossible: the first parented attempt failed with
  that error and the child was blamed. Always pass `AC_SRC_OVER` + `AC_SRC_ALPHA` +
  alpha 255 before drawing conclusions about the window hierarchy.
- **Never store a pointer to a value you then move.** The window procedure dereferences
  the host pointer on every timer tick; boxing it is what makes that sound.
- **GDI destruction must follow Direct2D teardown** for a DC render target; otherwise
  the heap is corrupted later, far from the cause.
- **A parented strip is a child window.** Position it in taskbar-client coordinates,
  handle `TaskbarCreated` in a top-level window, and use `FindWindowEx` (not
  `FindWindow`, which skips children) when verifying it from a script.
- **Screenshots lie in this session.** GDI capture (`CopyFromScreen`, `BitBlt`) omits
  the taskbar and layered windows entirely, so "invisible in the capture" is not
  evidence. Check `IsWindowVisible`, `GetWindowRect`, `GetParent`, and the ULW return
  value instead.

## Acceptance for the milestone

Strip sits flush left of the tray at 100/125/150/200 %, survives Explorer restart and
DPI changes, hides for fullscreen, never steals focus, and stays inside the idle
budget for 5 minutes.
