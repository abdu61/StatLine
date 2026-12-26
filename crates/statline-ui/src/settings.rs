//! Settings layout and hit testing, shared by the live window and snapshots.

use crate::panel::{Panel, Rect};
use statline_render::{Align, Color, Palette, Surface, TextEngine};

/// Controls carry their action so reordering the rows cannot redirect a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    CpuOnly,
    ShowAll,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Placement,
    Size,
    Order,
    Theme,
    Accent,
    Mica,
    Interval,
    Units,
    Temperature,
    Wifi,
    Startup,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::CpuOnly => "CPU only",
            Self::ShowAll => "Show all",
            Self::Cpu => "CPU usage",
            Self::Memory => "Memory usage",
            Self::Gpu => "GPU usage",
            Self::Disk => "Disk activity",
            Self::Network => "Network speeds",
            Self::Placement => "Preferred side",
            Self::Size => "Widget size",
            Self::Order => "Metric order",
            Self::Theme => "Theme",
            Self::Accent => "Accent",
            Self::Mica => "Mica window effect",
            Self::Interval => "Update interval",
            Self::Units => "Units",
            Self::Temperature => "Temperature",
            Self::Wifi => "Wi-Fi name & signal",
            Self::Startup => "Start with Windows",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Switch(bool),
    Choice(String),
    ReadOnly(String),
}

#[derive(Debug, Clone, Default)]
pub struct Model {
    pub rows: Vec<(Action, Value)>,
    pub warning: Option<String>,
}

const WIDTH: f32 = 520.0;
const MARGIN: f32 = 16.0;
const HEADER: f32 = 70.0;
const ROW_HEIGHT: f32 = 31.0;
const FOOTER: f32 = 48.0;
const GAP: f32 = 36.0;
const GROUPS: [usize; 3] = [0, 5, 8];

/// Design units. Keep the presets on the right when the window is resized.
fn presets(w: f32) -> [(Action, Rect); 2] {
    [
        (Action::CpuOnly, (w - 192.0, 11.0, 84.0, 30.0)),
        (Action::ShowAll, (w - 100.0, 11.0, 84.0, 30.0)),
    ]
}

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

/// Window coordinates and width are physical pixels. Use the fitted paint
/// scale, including the reduction for small work areas.
pub fn hit_test(model: &Model, x: f32, y: f32, width: f32, scale: f32) -> Option<Action> {
    let (x, y, w) = (x / scale, y / scale, width / scale);
    if !(MARGIN..w - MARGIN).contains(&x) {
        return None;
    }
    for (action, (left, top, width, height)) in presets(w) {
        if (left..left + width).contains(&x) && (top..top + height).contains(&y) {
            return Some(action);
        }
    }
    model
        .rows
        .iter()
        .enumerate()
        .find_map(|(i, (action, value))| {
            let top = row_top(i);
            ((top..top + ROW_HEIGHT).contains(&y) && !matches!(value, Value::ReadOnly(_)))
                .then_some(*action)
        })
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
        "Show on the taskbar",
        (22.0, 11.0, w - 228.0),
        18.0,
        true,
        Align::Left,
        p.text_primary,
    );
    let enabled = model
        .rows
        .iter()
        .take(GROUPS[1])
        .filter(|(_, v)| *v == Value::Switch(true))
        .count();
    let hint = if enabled == 0 {
        "All metrics hidden. Use the tray icon to reopen Settings."
    } else {
        "Turn off a metric to hide it here. It stays in the dashboard."
    };
    ui.label(
        hint,
        (23.0, 43.0, w - 46.0),
        12.0,
        false,
        Align::Left,
        p.text_muted,
    );
    for (action, rect) in presets(w) {
        let selected = if action == Action::CpuOnly {
            enabled == 1 && model.rows.contains(&(Action::Cpu, Value::Switch(true)))
        } else {
            enabled == GROUPS[1]
        };
        let (x, y, width, _) = rect;
        ui.fill(rect, 8.0, p.card);
        if selected {
            ui.fill(rect, 8.0, p.accent_for(0.12));
        }
        ui.outline(
            rect,
            8.0,
            1.0,
            if selected { p.accent } else { p.meter_track },
        );
        ui.label(
            action.label(),
            (x, y + 6.0, width),
            12.0,
            true,
            Align::Center,
            if selected { p.accent } else { p.text_primary },
        );
    }
    for (group, &start) in GROUPS.iter().enumerate() {
        if start >= model.rows.len() {
            break;
        }
        let end = GROUPS
            .get(group + 1)
            .copied()
            .unwrap_or(model.rows.len())
            .min(model.rows.len());
        if group > 0 {
            let top = row_top(start) - 28.0;
            ui.label(
                if group == 1 {
                    "Taskbar layout"
                } else {
                    "General"
                },
                (22.0, top, w - 44.0),
                14.0,
                true,
                Align::Left,
                p.text_primary,
            );
            if group == 1 {
                ui.label(
                    "Fewer metrics may fit on a busy taskbar.",
                    (156.0, top + 2.0, w - 178.0),
                    12.0,
                    false,
                    Align::Right,
                    p.text_muted,
                );
            }
        }
        ui.card((
            16.0,
            row_top(start),
            w - 32.0,
            (end - start) as f32 * ROW_HEIGHT,
        ));
    }
    for (i, (action, value)) in model.rows.iter().enumerate() {
        let top = row_top(i);
        if !GROUPS.contains(&i) {
            ui.rule(30.0, top, w - 60.0);
        }
        ui.label(
            action.label(),
            (31.0, top + 6.0, 162.0),
            13.0,
            false,
            Align::Left,
            p.text_primary,
        );
        match value {
            Value::Switch(on) => {
                let on = *on;
                ui.label(
                    if on { "On" } else { "Off" },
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
            }
            Value::Choice(choice) => {
                ui.label(
                    choice,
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
            Value::ReadOnly(label) => ui.label(
                label,
                (194.0, top + 7.0, w - 225.0),
                12.0,
                false,
                Align::Right,
                p.text_muted,
            ),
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
        "Click a row to change it   ·   Changes save automatically   ·   Esc closes",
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

    fn model() -> Model {
        Model {
            rows: vec![
                (Action::Cpu, Value::Switch(true)),
                (Action::Memory, Value::Switch(false)),
                (Action::Gpu, Value::Switch(false)),
                (Action::Disk, Value::Switch(false)),
                (Action::Network, Value::Switch(false)),
                (Action::Placement, Value::Choice("Right".into())),
                (Action::Size, Value::Choice("Compact".into())),
                (Action::Order, Value::ReadOnly("CPU".into())),
                (Action::Theme, Value::Choice("System".into())),
            ],
            warning: None,
        }
    }

    #[test]
    fn rows_match_actions_when_scaled_and_skip_locked_order() {
        let model = model();
        for scale in [0.75, 1.0, 1.25, 2.0] {
            for (i, (action, _)) in model.rows.iter().enumerate() {
                let y = (row_top(i) + 15.0) * scale;
                let expected = (*action != Action::Order).then_some(*action);
                for x in [31.0, WIDTH - 38.0] {
                    assert_eq!(
                        hit_test(&model, x * scale, y, width(scale), scale),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn presets_follow_the_right_edge_without_changing_nearby_rows() {
        let m = model();
        for w in [WIDTH, WIDTH + 120.0] {
            for scale in [0.8, 1.25, 1.5] {
                let hit = |x: f32, y: f32| hit_test(&m, x * scale, y * scale, w * scale, scale);
                assert_eq!(hit(w - 150.0, 26.0), Some(Action::CpuOnly));
                assert_eq!(hit(w - 58.0, 26.0), Some(Action::ShowAll));
                assert_eq!(hit(w - 104.0, 26.0), None);
                assert_eq!(hit(w - 55.0, 45.0), None);
                assert_eq!(hit(w - 55.0, HEADER + 5.0), Some(Action::Cpu));
                assert_eq!(hit(150.0, 26.0), None);
            }
        }
    }

    #[test]
    fn warnings_do_not_move_controls_and_margins_are_inert() {
        let mut m = model();
        let base = height(&m, 1.0);
        m.warning = Some(String::from("Mica can affect battery life"));
        assert_eq!(height(&m, 1.0), base);
        for start in GROUPS {
            assert_eq!(hit_test(&m, 36.0, row_top(start) - 3.0, WIDTH, 1.0), None);
            assert_eq!(hit_test(&m, 12.0, row_top(start) + 4.0, WIDTH, 1.0), None);
            assert_eq!(
                hit_test(&m, WIDTH - 1.0, row_top(start) + 4.0, WIDTH, 1.0),
                None
            );
        }
        assert_eq!(hit_test(&m, 36.0, base - 10.0, WIDTH, 1.0), None);
    }
}
