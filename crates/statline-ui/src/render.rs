//! Drawing the taskbar strip.

use crate::strip::Segment;
use statline_render::{Align, Palette, Surface, TextEngine, TextStyle, space};

/// Geometry of one rendered strip.
#[derive(Debug, Clone, Default)]
pub struct StripMetrics {
    pub width: f32,
    pub height: f32,
    /// Left edge and width of each segment, in physical pixels.
    pub segments: Vec<(f32, f32)>,
    /// Measured width of each segment's widest string, in physical pixels.
    /// Carried out of [`measure`] so [`render`] does not measure twice.
    pub widths: Vec<f32>,
}

fn label_style(scale: f32) -> TextStyle {
    TextStyle::new(8.5 * scale, true, Align::Center)
}

fn value_style(scale: f32) -> TextStyle {
    TextStyle::new(12.0 * scale, true, Align::Center)
}

fn stacked_style(scale: f32) -> TextStyle {
    TextStyle::new(9.5 * scale, true, Align::Left)
}

fn segment_widths(text: &mut TextEngine, segments: &[Segment], scale: f32) -> Vec<f32> {
    let padding = space::XS * scale;
    let min_width = 36.0 * scale;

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
            (widest + padding * 2.0).max(min_width)
        })
        .collect()
}

/// Compute the strip size without drawing.
pub fn measure(text: &mut TextEngine, segments: &[Segment], scale: f32) -> StripMetrics {
    let widths = segment_widths(text, segments, scale);
    StripMetrics {
        width: total_width(&widths, scale),
        height: 0.0,
        segments: Vec::new(),
        widths,
    }
}

/// Total strip width for per-segment widths, including the gaps between them.
fn total_width(widths: &[f32], scale: f32) -> f32 {
    let gap = space::XXS * scale;
    let mut total = 0.0;
    for width in widths {
        total += width + gap;
    }
    if total > 0.0 {
        total -= gap;
    }
    total.max(1.0)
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
    let padding = space::XS * scale;
    let gap = space::XXS * scale;
    let width = total_width(widths, scale);

    surface.begin(palette.strip_background);

    let meter_height = (2.0 * scale).max(1.0);
    let mut rects = Vec::with_capacity(segments.len());
    let mut x = 0.0;

    for (index, (segment, segment_width)) in segments.iter().zip(widths.iter().copied()).enumerate()
    {
        if hovered == Some(index) {
            surface.fill_round_rect(
                x,
                0.0,
                segment_width,
                height,
                8.0 * scale,
                palette.accent_for(0.16),
            );
        }

        let left = x + padding;
        let content = segment_width - padding * 2.0;

        if let Some(extra) = segment.extra.as_ref() {
            // Stacked segment: two values, no label, no meter.
            let style = stacked_style(scale);
            let line_height = height * 0.42;
            let _ = text.draw(
                surface,
                &segment.value,
                (left, height * 0.085, content, line_height),
                style,
                palette.text_primary,
            );
            let _ = text.draw(
                surface,
                extra,
                (left, height * 0.49, content, line_height),
                style,
                palette.text_primary,
            );
        } else {
            let label_height = height * 0.36;
            let value_height = height * 0.48;
            let label_top = height * 0.025;
            let value_top = height * 0.33;
            let meter_top = height - meter_height - height * 0.065;

            let _ = text.draw(
                surface,
                segment.label,
                (left, label_top, content, label_height),
                label_style(scale),
                palette.text_muted,
            );
            let tone = segment
                .percent
                .map(|percent| palette.value_color(percent, segment.warn, segment.critical))
                .unwrap_or(palette.text_primary);
            let _ = text.draw(
                surface,
                &segment.value,
                (left, value_top, content, value_height),
                value_style(scale),
                tone,
            );

            if let Some(percent) = segment.percent {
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

        rects.push((x, segment_width));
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
