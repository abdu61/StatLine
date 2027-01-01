# M2 — render foundation

**Status:** in progress · Direct2D strip and snapshot rendering are live

## 2027-01-01

The strip retains 16 DirectWrite layouts, keyed by text, style and box size.
Text measurements look up borrowed keys. A regression test compares cached
and direct rendering from 100% to 200% scaling, including clipping and hover.

## 2026-12-26 · Strip rendering

The live widget and snapshots share static widths, 8 DIP rounded segments,
compact rate labels, and the short-bar layout. Tests check nonzero alpha
on Direct2D surfaces and contiguous hit areas at four display scales.

## Goal

One drawing stack that renders every surface, including headlessly for review.

## Checklist

- [ ] D2D factory, DWrite factory, WIC factory (lazy, single-threaded)
- [ ] Software surface: DIB section + `ID2D1DCRenderTarget` + `BindDC`
- [ ] Design tokens: palette (light/dark/accent), type scale, spacing, radii
- [ ] Theme resolution: `AppsUseLightTheme`, accent colour, `WM_SETTINGCHANGE`
- [ ] Text helpers with cached `IDWriteTextLayout`, tabular figures
- [ ] Primitives: rounded rect, stroke, meter bar, sparkline, donut, icon glyphs
- [ ] Widget kit: button, toggle, slider, tabs, scroll view, tooltip, focus ring
- [ ] `--render-snapshots <dir>`: every surface × light/dark × 100/150/200 %
- [ ] Snapshot PNGs reviewed by eye; layout invariants asserted in tests

## Exit criteria

Snapshot grid looks correct at all three DPIs in both themes, with no clipped text and
consistent spacing; rendering allocates nothing per frame beyond scratch buffers.
