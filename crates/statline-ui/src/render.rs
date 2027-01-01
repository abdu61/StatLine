//! Drawing the taskbar strip.

use crate::strip::Segment;
use statline_render::{Align, Color, Palette, Surface, TextEngine, TextStyle, space};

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

fn draw_meter(
    surface: &mut Surface,
    (left, top, width, height): (f32, f32, f32, f32),
    fraction: f32,
    track: Color,
    tone: Color,
) {
    let radius = height / 2.0;
    surface.fill_round_rect(left, top, width, height, radius, track);
    let filled = width * fraction.clamp(0.0, 1.0);
    if filled > 0.5 {
        surface.fill_round_rect(left, top, filled, height, radius, tone);
    }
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
    let meter_top = (height - meter_height - 1.5 * scale).round();
    let inset = (3.0 * scale).round();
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
            // Download and upload share one slot and one hit target.
            let style = stacked_style(scale);
            let padding = if segment.width_sample == crate::strip::RATE_SAMPLE_COMPACT {
                space::XXS
            } else {
                space::XS
            } * scale;
            let left = x + padding;
            let content = segment_width - padding * 2.0;
            // Use the same top inset as the headings. Center each reading in
            // the fixed slot, even when one is "0 B/s" and the other is in MiB/s.
            let line_height = 12.5 * scale;
            let ink = if highlight {
                palette.accent
            } else {
                palette.text_primary
            };
            let top = (label_top - 0.75 * scale).max(0.0);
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
                (left, top + line_height, content, line_height),
                style,
                ink,
            );
        } else {
            // Centre the two text baselines as a unit. A shorter taskbar
            // drops the decorative meter before squeezing either text line.
            let value_top = label_top + 10.0 * scale;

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
        }

        // One baseline, thickness and inset across the strip. Omit the
        // complete meter row together when the taskbar is too short.
        if !short {
            let left = x + inset;
            let content = segment_width - 2.0 * inset;
            if let Some([download, upload]) = segment.network_activity {
                // Integer widths keep the two ends symmetric at fractional DPI.
                let bar = ((content - inset) / 2.0).floor();
                for (start, fraction) in [(left, download), (left + content - bar, upload)] {
                    draw_meter(
                        surface,
                        (start, meter_top, bar, meter_height),
                        fraction,
                        palette.meter_track,
                        palette.accent,
                    );
                }
            } else if let Some(percent) = segment.percent {
                let meter_tone = if segment.critical > 0.0 && percent >= segment.critical {
                    palette.critical
                } else if segment.warn > 0.0 && percent >= segment.warn {
                    palette.warning
                } else {
                    palette.accent
                };
                draw_meter(
                    surface,
                    (left, meter_top, content, meter_height),
                    percent / 100.0,
                    palette.meter_track,
                    meter_tone,
                );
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
            0.0,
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
    fn network_and_cpu_meters_share_a_baseline_and_hide_together_on_short_bars() {
        let mut renderer = statline_render::Renderer::new().expect("Direct2D");
        let sample = statline_core::Snapshot {
            network: Some(statline_core::NetworkSample {
                rx_bytes_per_sec: 100.0,
                tx_bytes_per_sec: 0.0,
                ..Default::default()
            }),
            cpu: Some(statline_core::CpuSample {
                total_percent: 50.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        for (scale, compact) in [(1.0, false), (1.25, false), (1.5, true), (2.0, false)] {
            let mut slots = crate::strip::segments(&sample);
            let size = fit(&mut renderer.text, &mut slots, scale, 600, compact);
            for dip in [26.0, 40.0] {
                let height = (dip * scale).round();
                let mut surface = renderer
                    .surface(size.width as u32, height as u32)
                    .expect("surface");
                let mut draw = |segments: &[Segment]| {
                    render(
                        &mut surface,
                        &mut renderer.text,
                        &Palette::dark(Color::rgb(76, 194, 255)),
                        &Frame {
                            segments,
                            widths: &size.widths,
                            scale,
                            height,
                            hovered: None,
                        },
                    );
                    surface.pixels_rgba()
                };
                let pixels = draw(&slots);
                if dip == 26.0 {
                    let mut text_only = slots.clone();
                    for slot in &mut text_only {
                        slot.percent = None;
                        slot.network_activity = None;
                    }
                    assert!(pixels == draw(&text_only), "unexpected meter at {scale}x");
                    continue;
                }
                let alpha = |x: f32| -> Vec<u8> {
                    pixels
                        .chunks_exact(size.width as usize * 4)
                        .rev()
                        .take((4.0 * scale).floor() as usize)
                        .map(|line| line[x as usize * 4 + 3])
                        .collect()
                };
                let download = alpha(size.widths[0] * 0.25);
                let upload = alpha(size.widths[0] * 0.75);
                assert_eq!(
                    download,
                    alpha(size.widths[0] + gap(scale) + size.widths[1] * 0.25)
                );
                assert_eq!(
                    upload,
                    alpha(size.widths[0] + gap(scale) + size.widths[1] * 0.75)
                );
                assert!(download.contains(&255));
                assert!(upload.iter().any(|&a| (20..100).contains(&a)));
                assert!(alpha(size.widths[0] * 0.5).iter().all(|&v| v == 1));
            }
        }
    }

    #[test]
    fn short_network_readings_are_centered_in_the_full_slot() {
        let mut renderer = statline_render::Renderer::new().expect("Direct2D");
        let palette = Palette::dark(statline_render::Color::rgb(0, 88, 180));
        for (scale, compact) in [(1.0, false), (1.25, false), (1.5, true), (2.0, false)] {
            let mut slots = crate::strip::segments(&statline_core::Snapshot {
                network: Some(Default::default()),
                ..Default::default()
            });
            slots.retain(|s| s.extra.is_some());
            let size = fit(&mut renderer.text, &mut slots, scale, 600, compact);
            let height = (if compact { 26.0 } else { 40.0 } * scale).round();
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
            let has_ink = |x: usize| {
                pixels
                    .chunks_exact(width * 4)
                    .take((height * 0.81) as usize)
                    .any(|line| line[x * 4 + 3] > 24)
            };
            let left = (0..width).position(has_ink).expect("left ink");
            let right = (0..width).rev().position(has_ink).expect("right ink");
            assert!(
                left.abs_diff(right) <= 3,
                "insets {left} and {right} at {scale}x"
            );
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
