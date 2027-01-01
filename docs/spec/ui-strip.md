# Spec — taskbar strip

The strip is the product. Everything else is optional depth.

## Anatomy

```
┌──────────────┬────────┬────────┬────────┬────────┐
│ ↓ 1.18 MiB/s │  CPU   │  MEM   │  GPU   │  DISK  │   ~40 dip tall
│ ↑ 82.0 KiB/s │  23%   │  62%   │  8%    │  4%    │
│ ▰▰▱▱  ▰▱▱▱   │ ▰▱▱▱▱  │ ▰▰▰▱▱  │ ▰▱▱▱▱  │ ▰▱▱▱▱  │   meter strip, 2.5 DIP
└──────────────┴────────┴────────┴────────┴────────┘
```

- Network goes first by default. Reserve fixed slots based on the widest sample
  for each type so a reading or an unavailable provider cannot shift the others.
  Center each Network reading horizontally within its slot. Line up the two
  readings with the heading and percentage of neighboring modules.
- Put two equal bars on the same baseline as the other meters, download
  on the left and upload on the right. Both use the highest rate in
  either direction over the last 60 samples, as on the Network dashboard.
  Zero traffic shows empty tracks. Hide all meters below 30 DIP.
- Comfortable uses an 8 DIP vertical inset and Compact uses 14 DIP. Both shrink
  the inset for short bars and cap the strip at 40 DIP. Below 26 DIP use the tray.
- Horizontal padding is 4 DIP or 2 DIP in Compact. Minimum widths are 36 and 30 DIP
  respectively. Split the 2 DIP gap between adjacent targets.
- Leave the taskbar visible. Use an alpha floor of 1/255 to keep every pixel
  clickable. Hover changes the label or network text to the accent colour.

## Typography (Segoe UI Variable, DirectWrite)

| Element | Size / weight | Colour |
|---|---|---|
| Label ("CPU") | 8.5 DIP, semibold, centred | muted |
| Value ("23%") | 11 dip, semibold, tabular figures | primary text |
| Unit ("/s") | 9 dip, regular | muted |
| Net row | 9.5 DIP semibold for ↓/↑ values | primary |

Numeric values use tabular figures so digits do not jitter between frames.

## Colour

- Dark and light palettes derived from the Windows theme (`AppsUseLightTheme`).
- Accent from the system accent colour, with a per-module override.
- All meters use the same accent by default. Network activity stays in
  the accent colour even when either direction reaches its recent peak.
- Warning thresholds: ≥ 85 % switches the value to the warning colour; ≥ 95 % to the
  critical colour. Thresholds configurable, colours from the palette.

## Meter styles (`appearance.meter_style`)

| Style | Rendering |
|---|---|
| `bar` (default) | 2.5 DIP high, rounded to pixels, 3 DIP horizontal inset |
| `spark` | 16 sample sparkline, 1 dip stroke + 6 % fill |
| `none` | text only, most compact |

## States

| State | Behaviour |
|---|---|
| Hover | accent text over the taskbar |
| Pressed | 12 % |
| Unavailable module | an em dash keeps enabled targets in position |
| Paused | strip keeps last values at 40 % opacity, tooltip says "Paused" |
| Drain mode (`critical` threshold crossed) | value + meter animate once to the critical colour, then hold |

## Interaction

- Left click on a segment to open its card and detail rows (per-core bars,
  volumes, adapters). CPU, GPU and Memory show the matching process table.
  Network shows three app slots. Click another segment to switch.
- A click includes the surrounding padding and half of each gap. Press and
  release must refer to the same visible metric.
- Right click opens the same menu as the tray icon. Dashboard opens or restores
  the overview. The top-level message window owns both menus, including when
  Explorer hosts the strip as a child window.
- Mouse wheel over the strip → adjust sampling interval? **No.** Accidental scrolling
  while using the taskbar must not change behaviour.

## Sizing rules

Measured, never assumed:

```
segment_width = padding*2 + max(label_width, value_width + unit_width, meter_min)
strip_width   = sum(segment_width) + gaps
```

Use the preferred side in the space left by app buttons, system controls and
the tray. With centered Start try both sides. When the strip would overlap,
shrink padding, abbreviate rates, then temporarily remove disk, network, GPU
and memory as necessary. Preserve order and restore automatically. When no
reading fits, keep the tray menu and Dashboard available.

## Accessibility

- The strip is not focusable; the tray menu is the keyboard path (Windows+B).
- Tooltip text on hover exposes full values for screen readers.
- Minimum contrast for text ≥ 4.5:1 against the taskbar in both themes.
