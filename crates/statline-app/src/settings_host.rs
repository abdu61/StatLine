//! Settings run even in tray-only mode, with a dedicated framed canvas.

use crate::dashboard_host::FrameCanvas;
use crate::strip_host;
use statline_config::{INTERVALS_MS, Settings};
use statline_render::Renderer;
use statline_ui::settings;
use statline_win::window::{FrameEvent, FrameHandler, FrameOptions};
use statline_win::{HWND, autostart, paths, taskbar, theme, window};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

const CLASS: &str = "StatLineSettingsWindow";

#[derive(Clone, Copy, PartialEq, Eq)]
struct SystemAppearance {
    dark: bool,
    transparency: bool,
    accent: Option<(u8, u8, u8)>,
}

thread_local! {
    static SETTINGS_WINDOW: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
    static LAST_APPEARANCE: Cell<Option<SystemAppearance>> = const { Cell::new(None) };
}

struct SettingsWindow {
    canvas: FrameCanvas,
    settings: Settings,
    path: PathBuf,
    model: settings::Model,
}

fn with_window<T>(action: impl FnOnce(&mut SettingsWindow) -> T) -> Option<T> {
    SETTINGS_WINDOW.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(action))
}

/// System setting broadcasts cover many unrelated changes. Reapply only when
/// the app theme, transparency preference or accent actually changed.
pub fn refresh_appearance() {
    let current = SystemAppearance {
        dark: theme::is_dark_mode(),
        transparency: theme::transparency_enabled(),
        accent: theme::accent_rgb(),
    };
    if LAST_APPEARANCE.replace(Some(current)) == Some(current) {
        return;
    }
    if with_window(SettingsWindow::apply).is_none() {
        if let Ok(settings) = Settings::load_or_default(&paths::settings_file()) {
            let dark = settings.appearance.theme.resolve_dark(current.dark);
            strip_host::apply_settings(&settings, dark);
        }
    }
}

/// Open the settings window, or close it when it is already open.
pub fn toggle() {
    if let Some(hwnd) = with_window(|window| window.canvas.hwnd) {
        statline_win::destroy_window(hwnd);
    } else if let Err(error) = open() {
        log::error!("could not open settings: {error}");
    }
}

fn open() -> windows::core::Result<()> {
    let path = paths::settings_file();
    let mut settings = match Settings::load_or_default(&path) {
        Ok(settings) => settings,
        Err(error) => {
            log::warn!("could not read settings: {error}");
            Settings::default()
        }
    };
    settings.normalize();
    // The Run key is the truth for startup, not a possibly stale file.
    settings.general.run_at_startup = autostart::is_enabled();

    let scale = taskbar::primary()
        .map(|geometry| geometry.dpi as f32 / 96.0)
        .unwrap_or(1.0);
    let model = build_model(&settings);
    let dark = settings
        .appearance
        .theme
        .resolve_dark(theme::is_dark_mode());
    let palette = strip_host::palette(dark, settings.appearance.accent);

    let renderer = Renderer::new()?;
    let hwnd = window::create_frame_window::<SettingsWindow>(
        CLASS,
        "StatLine Settings",
        FrameOptions {
            width: settings::width(scale).round() as i32,
            height: settings::height(&model, scale).round() as i32,
            dpi: (scale * 96.0).round() as u32,
            bounds: None,
        },
    )?;
    SETTINGS_WINDOW.set(Some(SettingsWindow {
        canvas: FrameCanvas::new(hwnd, renderer, palette, settings.appearance.mica),
        settings,
        path,
        model,
    }));
    window::show_frame(hwnd);
    log::info!("settings window opened");
    Ok(())
}

/// Apply the change for one settings row.
///
/// Rows are addressed by their position in [`build_model`], so the two must be
/// kept in the same order. A test walks every row and fails if its index has no
/// handler or changes nothing. Index 8 ("Start with Windows") is handled by the
/// caller because it can fail; it still reports success here so the test sees it
/// as present.
fn cycle_setting(settings: &mut Settings, index: usize) -> bool {
    match index {
        0 => settings.appearance.theme = settings.appearance.theme.next(),
        1 => {
            settings.general.update_interval_ms = next_interval(settings.general.update_interval_ms)
        }
        2 => settings.general.units = settings.general.units.next(),
        3 => settings.appearance.temperature = settings.appearance.temperature.next(),
        4 => settings.appearance.density = settings.appearance.density.next(),
        5 => settings.appearance.accent = settings.appearance.accent.next(),
        6 => settings.appearance.mica = !settings.appearance.mica,
        7 => settings.general.strip_placement = settings.general.strip_placement.next(),
        8 => settings.general.run_at_startup = !settings.general.run_at_startup,
        9 => settings.general.wifi_details = !settings.general.wifi_details,
        10 => settings.modules.order.rotate(),
        11 => settings.modules.cpu = !settings.modules.cpu,
        12 => settings.modules.memory = !settings.modules.memory,
        13 => settings.modules.gpu = !settings.modules.gpu,
        14 => settings.modules.disk = !settings.modules.disk,
        15 => settings.modules.network = !settings.modules.network,
        _ => return false,
    }
    true
}

fn on_off(value: bool) -> String {
    String::from(if value { "On" } else { "Off" })
}

fn build_model(settings: &Settings) -> settings::Model {
    settings::Model {
        rows: vec![
            settings::Row {
                label: "Theme",
                value: String::from(settings.appearance.theme.label()),
            },
            settings::Row {
                label: "Update interval",
                value: format!("{} ms", settings.general.update_interval_ms),
            },
            settings::Row {
                label: "Units",
                value: String::from(settings.general.units.label()),
            },
            settings::Row {
                label: "Temperature",
                value: String::from(settings.appearance.temperature.label()),
            },
            settings::Row {
                label: "Strip density",
                value: String::from(settings.appearance.density.label()),
            },
            settings::Row {
                label: "Accent",
                value: String::from(settings.appearance.accent.label()),
            },
            settings::Row {
                label: "Mica window effect",
                value: String::from(if settings.appearance.mica {
                    "On"
                } else {
                    "Off"
                }),
            },
            settings::Row {
                label: "Strip placement",
                value: String::from(settings.general.strip_placement.label()),
            },
            settings::Row {
                label: "Start with Windows",
                value: String::from(if settings.general.run_at_startup {
                    "On"
                } else {
                    "Off"
                }),
            },
            settings::Row {
                label: "Wi-Fi name & signal",
                value: on_off(settings.general.wifi_details),
            },
            settings::Row {
                label: "Strip order",
                value: settings.modules.order.normalized().describe(),
            },
            settings::Row {
                label: "Strip CPU",
                value: on_off(settings.modules.cpu),
            },
            settings::Row {
                label: "Strip memory",
                value: on_off(settings.modules.memory),
            },
            settings::Row {
                label: "Strip GPU",
                value: on_off(settings.modules.gpu),
            },
            settings::Row {
                label: "Strip disk",
                value: on_off(settings.modules.disk),
            },
            settings::Row {
                label: "Strip network",
                value: on_off(settings.modules.network),
            },
        ],
        warning: if settings.general.wifi_details {
            // The only setting that triggers an operating-system prompt, so it
            // has to fit one line and say the consequence before it happens.
            Some(String::from(
                "Windows may ask for location access to show the Wi-Fi name.",
            ))
        } else if settings.appearance.mica {
            Some(String::from(
                "Mica can increase GPU use and shorten battery life.",
            ))
        } else {
            None
        },
        footer: String::from("Click a row to change \u{00b7} Esc closes"),
    }
}

impl SettingsWindow {
    fn click(&mut self, y: f32) {
        let Some(index) = settings::row_at(&self.model, y, self.canvas.scale) else {
            return;
        };
        let mut next = self.settings.clone();
        if !cycle_setting(&mut next, index) {
            return;
        }
        // A failed write must not silently apply a setting that disappears
        // next launch. The startup registry remains authoritative if changed.
        if next.general.run_at_startup != self.settings.general.run_at_startup {
            if let Err(error) = autostart::set_enabled(next.general.run_at_startup) {
                log::warn!("could not change the startup entry: {error}");
                self.model.warning = Some("Windows could not update the startup setting.".into());
                self.canvas.invalidate();
                return;
            }
            self.settings.general.run_at_startup = next.general.run_at_startup;
        }
        if let Err(error) = next.save(&self.path) {
            log::warn!("could not save settings: {error}");
            self.model = build_model(&self.settings);
            self.model.warning = Some("Could not save settings. Check folder permissions.".into());
            self.canvas.invalidate();
            return;
        }
        self.settings = next;
        self.model = build_model(&self.settings);
        self.apply();
    }

    fn apply(&mut self) {
        let dark = self
            .settings
            .appearance
            .theme
            .resolve_dark(theme::is_dark_mode());

        let palette = strip_host::palette(dark, self.settings.appearance.accent);
        self.canvas
            .apply_style(palette, self.settings.appearance.mica);
        strip_host::apply_settings(&self.settings, dark);
    }
}

impl FrameHandler for SettingsWindow {
    const MIN_SIZE: (i32, i32) = (440, 530);

    fn on_event(_hwnd: HWND, event: FrameEvent) {
        match event {
            FrameEvent::Click { y, .. } => {
                with_window(|window| window.click(y));
            }
            FrameEvent::Paint(paint) => {
                with_window(|window| {
                    let design = (settings::width(1.0), settings::height(&window.model, 1.0));
                    window
                        .canvas
                        .paint(paint, design, |surface, text, palette, scale| {
                            settings::render(surface, text, palette, &window.model, scale);
                        });
                });
            }
            FrameEvent::AppearanceChanged => {
                with_window(SettingsWindow::apply);
            }
            FrameEvent::Closed => {
                SETTINGS_WINDOW.set(None);
                log::info!("settings window closed");
            }
            FrameEvent::Moved | FrameEvent::Key { .. } => {}
        }
    }
}

fn next_interval(current: u32) -> u32 {
    let index = INTERVALS_MS
        .iter()
        .position(|value| *value == current)
        .unwrap_or(0);
    INTERVALS_MS[(index + 1) % INTERVALS_MS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_cycle_through_every_option() {
        let mut interval = INTERVALS_MS[0];
        for expected in [
            INTERVALS_MS[1],
            INTERVALS_MS[2],
            INTERVALS_MS[3],
            INTERVALS_MS[0],
        ] {
            interval = next_interval(interval);
            assert_eq!(interval, expected);
        }
    }

    #[test]
    fn unknown_interval_restarts_the_cycle() {
        assert_eq!(next_interval(137), INTERVALS_MS[1]);
    }

    /// Every row the settings page draws must have a handler at its own index.
    ///
    /// The list and the `match index` are written separately, so inserting a row
    /// without shifting the arms makes a click change the wrong setting — silent,
    /// and easy to miss in a screenshot.
    #[test]
    fn every_settings_row_has_a_handler() {
        let model = build_model(&Settings::default());
        assert!(
            !model.rows.is_empty(),
            "the settings page must draw its rows"
        );

        for index in 0..model.rows.len() {
            let mut settings = Settings::default();
            assert!(
                cycle_setting(&mut settings, index),
                "row {index} ({}) has no handler",
                model.rows[index].label
            );
            assert_ne!(
                build_model(&settings).rows[index].value,
                model.rows[index].value,
                "row {index} ({}) did not update its own value",
                model.rows[index].label
            );
        }

        // One past the end must be rejected rather than clamping to the last row.
        let mut settings = Settings::default();
        assert!(!cycle_setting(&mut settings, model.rows.len()));
    }
}
