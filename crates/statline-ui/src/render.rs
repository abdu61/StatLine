//! Drawing the taskbar strip.

use crate::strip::Segment;
use statline_render::{Align, Palette, Surface, TextEngine, TextStyle, space};

/// Geometry of one rendered strip.
#[derive(Debug, Clone, Default)]
pub struct StripMetrics {
    pub width: f32,
    pub height: f32,
    /// Left edge and width of each touch target, including half the gap to
    /// its neighbours, in physical pixels.
    pub segments: Vec<(f32, f32)>,
    /// Measured width of each segment's widest string, in physical pixels.
    /// Carried out of [`measure`] so [`render`] does not measure twice.
    pub widths: Vec<f32>,
}

fn label_style(scale: f32) -> TextStyle {
    TextStyle::new(8.5 * scale, true, Align::Center)
}

fn value_style(scale: f32) -> TextStyle {
    TextStyle::new(11.0 * scale, true, Align::Center)
}

fn stacked_style(scale: f32) -> TextStyle {
    TextStyle::new(9.5 * scale, true, Align::Center)
}

fn segment_widths(
    text: &mut TextEngine,
    segments: &[Segment],
    scale: f32,
    compact: bool,
) -> Vec<f32> {
    let padding = if compact { space::XXS } else { space::XS } * scale;
    let min_width = if compact { 30.0 } else { 36.0 } * scale;

    segments
        .iter()
        .map(|segment| {
            // Only static strings enter the width cache. Measuring a network
            // reading in the larger percentage font used to move every segment.
            let style = if segment.extra.is_some() {
                stacked_style(scale)
            } else {
                value_style(scale)
            };
            let widest = text
                .measure(segment.width_sample, style)
                .max(text.measure(segment.label, label_style(scale)));
            (widest + padding * 2.0).max(min_width).ceil()
        })
        .collect()
}

/// Compute the strip size without drawing.
pub fn measure(text: &mut TextEngine, segments: &[Segment], scale: f32) -> StripMetrics {
    let widths = segment_widths(text, segments, scale, false);
    StripMetrics {
        width: total_width(&widths, scale),
        height: 0.0,
        segments: Vec::new(),
        widths,
    }
}

/// Fit a fresh frame to the free space between Explorer controls. Only this
/// frame is shortened. A later frame can recover every configured slot.
pub fn fit(
    text: &mut TextEngine,
    segments: &mut Vec<Segment>,
    scale: f32,
    available: i32,
    compact: bool,
) -> StripMetrics {
    if segments.is_empty() || available <= 0 {
        segments.clear();
        return StripMetrics::default();
    }
    let available = available as f32;
    if !compact {
        let full = measure(text, segments, scale);
        if full.width <= available {
            return full;
        }
    }

    for segment in segments.iter_mut() {
        segment.compact_rate();
    }
    let mut widths = segment_widths(text, segments, scale, true);
    let mut width = total_width(&widths, scale);
    // Reject slots which wouldn't fit on their own first. For example,
    // keep a lone disk when an adjacent network slot is too wide.
    while width > available {
        let remove = widths.iter().position(|&w| w > available).or_else(|| {
            segments
                .iter()
                .enumerate()
                .min_by_key(|(_, segment)| match segment.label {
                    "DISK" => 0,
                    "" => 1,
                    "GPU" => 2,
                    "MEM" => 3,
                    _ => 4,
                })
                .map(|(index, _)| index)
        });
        let Some(index) = remove else {
            break;
        };
        widths.remove(index);
        segments.remove(index);
        width = total_width(&widths, scale);
    }
    StripMetrics {
        width,
        widths,
        ..Default::default()
    }
}

fn gap(scale: f32) -> f32 {
    (space::XXS * scale).round()
}

/// Total strip width for per-segment widths, including the gaps between them.
fn total_width(widths: &[f32], scale: f32) -> f32 {
    widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 * gap(scale)
}

/// Everything one strip frame needs to draw.
///
/// Grouped because the list is long and positional: a mistyped `scale` and
/// `height` would compile and draw garbage.
pub struct Frame<'a> {
    pub segments: &'a [Segment],
    /// Per-segment widths from [`measure`], so nothing is measured twice.
    pub widths: &'a [f32],
    pub hovered: Option<usize>,
    pub scale: f32,
    pub height: f32,
}

/// Measure and draw the strip. Returns the size used and each segment's rect.
///
/// Takes the widths already produced by [`measure`]: measuring a string with
/// DirectWrite is not free, and doing it twice per tick was the single largest
/// cost in the strip's 1 Hz repaint.
pub fn render(
    surface: &mut Surface,
    text: &mut TextEngine,
    palette: &Palette,
    frame: &Frame<'_>,
) -> StripMetrics {
    let Frame {
        segments,
        widths,
        hovered,
        scale,
        height,
    } = *frame;
    let gap = gap(scale);
    let width = total_width(widths, scale);

    // Windows sends clicks straight through alpha-zero pixels of a layered
    // window. Even the corners and the inter-slot gaps need nonzero alpha.
    let background = palette.strip_background;
    surface.begin(background.with_alpha(background.a.max(1)));

    let short = height < 30.0 * scale;
    let meter_height = (2.5 * scale).round().max(1.0);
    let label = label_style(scale);
    let value = value_style(scale);
    let label_top = ((height - if short { 26.0 } else { 31.0 } * scale) / 2.0).max(0.0);
    let mut rects = Vec::with_capacity(segments.len());
    let mut x = 0.0;
    let mut target_left = 0.0;

    for (index, (segment, segment_width)) in segments.iter().zip(widths.iter().copied()).enumerate()
    {
        // Keep Explorer's backdrop visible even under the cursor.
        let highlight = hovered == Some(index);

        if let Some(extra) = segment.extra.as_ref() {
            // Stacked segment: two values, no label, no meter.
            let style = stacked_style(scale);
            let padding = if segment.width_sample == crate::strip::RATE_SAMPLE_COMPACT {
                space::XXS
            } else {
                space::XS
            } * scale;
            let left = x + padding;
            let content = segment_width - padding * 2.0;
            // Center the pair over the full height, including the space
            // neighboring percentage widgets reserve for their meters.
            let line_height = 13.0 * scale;
            let stride = (height * 0.5).min(15.0 * scale);
            // Segoe UI leaves more blank space above these glyphs than below.
            let top = (height - line_height - stride) * 0.5 - 0.75 * scale;
            let ink = if highlight {
                palette.accent
            } else {
                palette.text_primary
            };
            let _ = text.draw_strip(
                surface,
                &segment.value,
                (left, top, content, line_height),
                style,
                ink,
            );
            let _ = text.draw_strip(
                surface,
                extra,
                (left, top + stride, content, line_height),
                style,
                ink,
            );
        } else {
            // Centre the two text baselines as a unit. A shorter taskbar
            // drops the decorative meter before squeezing either text line.
            let value_top = label_top + 10.0 * scale;
            let meter_top = (height - meter_height - 1.5 * scale).round();

            let _ = text.draw_strip(
                surface,
                segment.label,
                (x, label_top, segment_width, 13.0 * scale),
                label,
                if highlight {
                    palette.accent
                } else {
                    palette.text_muted
                },
            );
            let tone = segment
                .percent
                .map(|percent| palette.value_color(percent, segment.warn, segment.critical))
                .unwrap_or(palette.text_primary);
            let _ = text.draw_strip(
                surface,
                &segment.value,
                (x, value_top, segment_width, 17.0 * scale),
                value,
                tone,
            );

            if let Some(percent) = segment.percent.filter(|_| !short) {
                let inset = (3.0 * scale).round();
                let left = x + inset;
                let content = segment_width - 2.0 * inset;
                let meter_tone = if segment.critical > 0.0 && percent >= segment.critical {
                    palette.critical
                } else if segment.warn > 0.0 && percent >= segment.warn {
                    palette.warning
                } else {
                    palette.accent
                };
                let filled = (content * (percent.clamp(0.0, 100.0) / 100.0)).max(0.0);
                surface.fill_round_rect(
                    left,
                    meter_top,
                    content,
                    meter_height,
                    meter_height / 2.0,
                    palette.meter_track,
                );
                if filled > 0.5 {
                    surface.fill_round_rect(
                        left,
                        meter_top,
                        filled,
                        meter_height,
                        meter_height / 2.0,
                        meter_tone,
                    );
                }
            }
        }

        // Split odd gaps deterministically. The next target begins exactly
        // where this one ends, with no overlaps or dead pixels at any DPI.
        let target_right = if index + 1 == segments.len() {
            width.ceil()
        } else {
            (x + segment_width + gap * 0.5).round()
        };
        rects.push((target_left, target_right - target_left));
        target_left = target_right;
        x += segment_width + gap;
    }

    surface.end();
    StripMetrics {
        width,
        height,
        segments: rects,
        widths: widths.to_vec(),
    }
}

/// Index of the segment containing `x`, if any.
pub fn hit_test(rects: &[(f32, f32)], x: f32) -> Option<usize> {
    rects
        .iter()
        .position(|(left, width)| x >= *left && x < *left + *width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_picks_the_containing_segment() {
        let rects = vec![(0.0, 44.0), (44.0, 44.0), (88.0, 60.0)];
        assert_eq!(hit_test(&rects, 0.0), Some(0));
        assert_eq!(hit_test(&rects, 43.9), Some(0));
        assert_eq!(hit_test(&rects, 44.0), Some(1));
        assert_eq!(hit_test(&rects, 100.0), Some(2));
        assert_eq!(hit_test(&rects, 148.0), None);
        assert_eq!(hit_test(&rects, -1.0), None);
    }

    #[test]
    fn empty_rects_hit_nothing() {
        assert_eq!(hit_test(&[], 5.0), None);
    }

    fn all_slots() -> Vec<Segment> {
        crate::strip::live_segments(
            &statline_core::Snapshot::default(),
            statline_core::units::UnitSystem::Binary,
            Default::default(),
            Some(&["GPU", "Memory", "CPU", "Disk", "Network"]),
        )
    }

    #[test]
    fn fit_is_bounded_keeps_custom_order_and_prioritizes_cpu() {
        let mut text = TextEngine::new().expect("DirectWrite");
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let full = measure(&mut text, &all_slots(), scale);
            let compact = fit(&mut text, &mut all_slots(), scale, i32::MAX, true);
            assert!(compact.width < full.width);
            for available in [-1, 0, 20, 33, 52, 70, 88, 107, 145, 220, 240, 300, 640] {
                let mut slots = all_slots();
                let metrics = fit(&mut text, &mut slots, scale, available, false);
                assert!(metrics.width <= available.max(0) as f32);
                assert_eq!(metrics.widths.len(), slots.len());
                let labels = slots.iter().map(|s| s.label).collect::<Vec<_>>();
                assert!(matches!(
                    labels.as_slice(),
                    [] | ["CPU"]
                        | ["MEM", "CPU"]
                        | ["GPU", "MEM", "CPU"]
                        | ["GPU", "MEM", "CPU", ""]
                        | ["GPU", "MEM", "CPU", "DISK", ""]
                ));
                if available as f32 >= full.width {
                    assert_eq!(metrics.widths, full.widths);
                } else if available as f32 >= compact.width {
                    assert_eq!(metrics.widths, compact.widths);
                }
            }
        }
    }

    #[test]
    fn keep_an_enabled_slot_if_even_the_compact_network_is_too_wide() {
        let mut text = TextEngine::new().expect("DirectWrite");
        let mut slots = all_slots().split_off(3);
        fit(&mut text, &mut slots, 1.0, 34, false);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].label, "DISK");
    }

    #[test]
    fn every_pixel_accepts_clicks_and_every_column_has_one_target() {
        let mut renderer = statline_render::Renderer::new().expect("Direct2D");
        for dark in [false, true] {
            let palette = Palette::for_theme(dark, statline_render::Color::rgb(0, 88, 180));
            for (scale, compact) in [(1.0, true), (1.25, false), (1.5, true), (2.0, false)] {
                let mut slots = all_slots();
                let size = fit(&mut renderer.text, &mut slots, scale, 600, compact);
                let height = (if compact { 26.0 } else { 40.0 } * scale).round();
                let mut surface = renderer
                    .surface(size.width as u32, height as u32)
                    .expect("surface");
                let drawn = render(
                    &mut surface,
                    &mut renderer.text,
                    &palette,
                    &Frame {
                        segments: &slots,
                        widths: &size.widths,
                        scale,
                        height,
                        hovered: Some(1),
                    },
                );
                assert!(
                    surface
                        .pixels_rgba()
                        .chunks_exact(4)
                        .all(|pixel| pixel[3] > 0)
                );
                // Neither the normal nor hovered area gets a visible plate.
                // The single alpha step is required for WindowFromPoint.
                let pixels = surface.pixels_rgba();
                let y = surface.height() as usize / 2;
                for &(left, _) in &drawn.segments {
                    let offset = (y * surface.width() as usize + left as usize + 1) * 4;
                    assert_eq!(pixels[offset + 3], 1);
                }
                assert_eq!(drawn.width, size.width);
                assert_eq!(drawn.segments.len(), slots.len());
                for x in 0..surface.width() {
                    let x = x as f32;
                    assert!(hit_test(&drawn.segments, x).is_some());
                    assert_eq!(
                        drawn
                            .segments
                            .iter()
                            .filter(|&&(l, w)| x >= l && x < l + w)
                            .count(),
                        1
                    );
                }
                assert!(hit_test(&drawn.segments, drawn.width).is_none());
            }
        }
    }

    #[test]
    fn network_text_is_centered_across_the_full_slot_without_a_meter() {
        let mut renderer = statline_render::Renderer::new().expect("Direct2D");
        let palette = Palette::dark(statline_render::Color::rgb(0, 88, 180));
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            for (dip, compact) in [(26.0, true), (30.0, false), (34.0, true), (40.0, false)] {
                let mut slots = crate::strip::segments(&statline_core::Snapshot {
                    network: Some(statline_core::NetworkSample {
                        rx_bytes_per_sec: 99.9 * 1_048_576.0,
                        tx_bytes_per_sec: 0.0,
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                slots.retain(|s| s.extra.is_some());
                let size = fit(&mut renderer.text, &mut slots, scale, 600, compact);
                let height = (dip * scale).round();
                let width = size.width as usize;
                let mut surface = renderer
                    .surface(width as u32, height as u32)
                    .expect("surface");
                render(
                    &mut surface,
                    &mut renderer.text,
                    &palette,
                    &Frame {
                        segments: &slots,
                        widths: &size.widths,
                        scale,
                        height,
                        hovered: None,
                    },
                );
                let pixels = surface.pixels_rgba();
                let lines = pixels.chunks_exact(width * 4);
                let ink = |row: &[u8]| row.chunks_exact(4).any(|px| px[3] > 24);
                let top = lines.clone().position(ink).expect("top ink");
                let bottom = lines.rev().position(ink).expect("bottom ink");
                assert!(
                    top.abs_diff(bottom) <= 2,
                    "vertical insets {top} and {bottom}, {dip} DIP at {scale}x"
                );
                if dip >= 30.0 {
                    // Probe the former tracks outside the short upload text.
                    let y = (height - 3.0 * scale).round() as usize;
                    for x in [width / 5, width * 4 / 5] {
                        assert_eq!(
                            pixels[(y * width + x) * 4 + 3],
                            1,
                            "unexpected Network meter at {dip} DIP, {scale}x"
                        );
                    }
                }
                let (down, up) = pixels.split_at(height as usize / 2 * width * 4);
                for half in [down, up] {
                    let has_ink = |x: usize| {
                        half.chunks_exact(width * 4)
                            .any(|line| line[x * 4 + 3] > 24)
                    };
                    let left = (0..width).position(has_ink).expect("left ink");
                    let right = (0..width).rev().position(has_ink).expect("right ink");
                    assert!(
                        left.abs_diff(right) <= 3,
                        "horizontal insets {left} and {right}, {dip} DIP at {scale}x"
                    );
                }
            }
        }
    }

    #[test]
    fn percentages_and_rates_keep_the_same_physical_slots() {
        use statline_core::{CpuSample, NetworkSample, Snapshot};
        let mut text = TextEngine::new().expect("DirectWrite");
        let segments = |load, rate| {
            crate::strip::segments(&Snapshot {
                cpu: Some(CpuSample {
                    total_percent: load,
                    ..Default::default()
                }),
                network: Some(NetworkSample {
                    rx_bytes_per_sec: rate,
                    ..Default::default()
                }),
                ..Snapshot::default()
            })
        };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let first = measure(&mut text, &segments(1.0, 0.0), scale);
            let busy = segments(100.0, 99.9 * 1024.0 * 1024.0);
            let second = measure(&mut text, &busy, scale);
            assert_eq!(first.widths, second.widths);
            assert!(
                text.measure(&busy[0].value, stacked_style(scale))
                    <= second.widths[0] - 8.0 * scale + 0.01
            );
        }
    }
}
