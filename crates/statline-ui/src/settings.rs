//! The settings window: a short list of rows you click to change.
//!
//! The window is a normal framed window (opaque, not layered), so its content
//! is rendered into a DIB and blitted, exactly like the companion.

use crate::panel::Panel;
use statline_render::{Align, Color, Palette, Surface, TextEngine};

/// One editable setting.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: &'static str,
    pub value: String,
}

/// Everything the settings window shows.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub rows: Vec<Row>,
    /// Optional caution shown above the footer (e.g. Mica's resource cost).
    pub warning: Option<String>,
    pub footer: String,
}

const WIDTH: f32 = 520.0;
const HEADER: f32 = 65.0;
const ROW_HEIGHT: f32 = 31.0;
const FOOTER: f32 = 50.0;
const GAP: f32 = 10.0;
const GROUPS: [usize; 3] = [0, 8, 11];

fn row_top(index: usize) -> f32 {
    HEADER
        + index as f32 * ROW_HEIGHT
        + GROUPS[1..].iter().filter(|&&first| index >= first).count() as f32 * GAP
}

pub fn width(scale: f32) -> f32 {
    WIDTH * scale
}

/// Reserve a second footer line so a warning never moves the clicked row.
pub fn height(model: &Model, scale: f32) -> f32 {
    let bottom = if model.rows.is_empty() {
        HEADER
    } else {
        row_top(model.rows.len() - 1) + ROW_HEIGHT
    };
    (bottom + FOOTER) * scale
}

pub fn row_at(model: &Model, y: f32, scale: f32) -> Option<usize> {
    (0..model.rows.len())
        .find(|&i| y >= row_top(i) * scale && y < (row_top(i) + ROW_HEIGHT) * scale)
}

pub fn render(
    surface: &mut Surface,
    text: &mut TextEngine,
    palette: &Palette,
    model: &Model,
    scale: f32,
) -> (f32, f32) {
    let p = palette;
    let w = surface.width() as f32 / scale;
    let h = height(model, 1.0);
    surface.begin(p.surface);
    let mut ui = Panel {
        surface,
        text,
        palette,
        scale,
    };
    ui.label(
        "Settings",
        (22.0, 9.0, w - 44.0),
        21.0,
        true,
        Align::Left,
        p.text_primary,
    );
    ui.label(
        "Changes apply immediately and save automatically.",
        (23.0, 38.0, w - 46.0),
        12.0,
        false,
        Align::Left,
        p.text_muted,
    );
    for (group, &start) in GROUPS.iter().enumerate() {
        if start >= model.rows.len() {
            break;
        }
        let end = GROUPS
            .get(group + 1)
            .copied()
            .unwrap_or(model.rows.len())
            .min(model.rows.len());
        ui.card((
            16.0,
            row_top(start),
            w - 32.0,
            (end - start) as f32 * ROW_HEIGHT,
        ));
    }
    for (i, row) in model.rows.iter().enumerate() {
        let top = row_top(i);
        if !GROUPS.contains(&i) {
            ui.rule(30.0, top, w - 60.0);
        }
        ui.label(
            row.label,
            (31.0, top + 6.0, 162.0),
            13.0,
            false,
            Align::Left,
            p.text_primary,
        );
        if matches!(row.value.as_str(), "On" | "Off") {
            let on = row.value == "On";
            ui.label(
                &row.value,
                (w - 130.0, top + 7.0, 56.0),
                12.0,
                false,
                Align::Right,
                p.text_muted,
            );
            ui.fill(
                (w - 63.0, top + 7.5, 32.0, 16.0),
                8.0,
                if on { p.accent } else { p.meter_track },
            );
            let knob = if on && p.is_dark {
                Color::rgb(16, 30, 46)
            } else if on {
                Color::rgb(255, 255, 255)
            } else {
                p.text_muted
            };
            ui.fill(
                (
                    w - 60.0 + if on { 16.0 } else { 0.0 },
                    top + 10.5,
                    10.0,
                    10.0,
                ),
                5.0,
                knob,
            );
        } else {
            ui.label(
                &row.value,
                (194.0, top + 7.0, w - 244.0),
                12.0,
                true,
                Align::Right,
                p.accent,
            );
            ui.line(
                &[
                    (w - 38.0, top + 12.0),
                    (w - 34.0, top + 15.5),
                    (w - 38.0, top + 19.0),
                ],
                1.4,
                p.text_muted,
            );
        }
    }
    if let Some(warning) = model.warning.as_ref() {
        ui.label(
            warning,
            (22.0, h - 44.0, w - 44.0),
            12.0,
            false,
            Align::Left,
            p.warning,
        );
    }
    ui.label(
        &model.footer,
        (22.0, h - 25.0, w - 44.0),
        11.5,
        false,
        Align::Left,
        p.text_muted,
    );
    surface.end();
    (w * scale, h * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(rows: usize) -> Model {
        Model {
            rows: (0..rows)
                .map(|index| Row {
                    label: "Row",
                    value: format!("{index}"),
                })
                .collect(),
            warning: None,
            footer: String::new(),
        }
    }

    #[test]
    fn rows_hit_test_to_the_expected_index() {
        let model = model(3);
        assert_eq!(row_at(&model, HEADER - 1.0, 1.0), None);
        assert_eq!(row_at(&model, HEADER + 1.0, 1.0), Some(0));
        assert_eq!(row_at(&model, HEADER + ROW_HEIGHT + 1.0, 1.0), Some(1));
        assert_eq!(
            row_at(&model, HEADER + 2.0 * ROW_HEIGHT + 1.0, 1.0),
            Some(2)
        );
        assert_eq!(row_at(&model, HEADER + 3.0 * ROW_HEIGHT, 1.0), None);
    }

    #[test]
    fn hit_testing_scales_with_dpi() {
        let model = model(2);
        let scale = 1.25;
        assert_eq!(row_at(&model, (HEADER + 1.0) * scale, scale), Some(0));
        assert_eq!(
            row_at(&model, (HEADER + ROW_HEIGHT + 1.0) * scale, scale),
            Some(1)
        );
    }

    #[test]
    fn height_grows_with_rows() {
        assert!(height(&model(3), 1.0) > height(&model(2), 1.0));
    }

    #[test]
    fn warning_preserves_layout_and_gaps_do_not_toggle_settings() {
        let mut m = model(16);
        let base = height(&m, 1.0);
        m.warning = Some(String::from("Mica can affect battery life"));
        assert_eq!(height(&m, 1.0), base);
        for i in 0..16 {
            assert_eq!(row_at(&m, (row_top(i) + 12.0) * 1.25, 1.25), Some(i));
        }
        assert_eq!(row_at(&m, row_top(8) - 3.0, 1.0), None);
        assert_eq!(row_at(&m, row_top(11) - 3.0, 1.0), None);
    }
}
