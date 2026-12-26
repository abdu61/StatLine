//! Settings run even in tray-only mode, with a dedicated framed canvas.

use crate::dashboard_host::FrameCanvas;
use crate::strip_host;
use statline_config::{INTERVALS_MS, Modules, Order, Settings, Slot};
use statline_render::Renderer;
use statline_ui::settings::{self, Action};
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
    client_width: f32,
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
        client_width: 0.0,
    }));
    window::show_frame(hwnd);
    log::info!("settings window opened");
    Ok(())
}

/// Return only selected slots so hidden metrics never appear in the order preview.
fn selected_order(modules: &Modules) -> Order {
    let mut order = modules.order.normalized();
    order.slots.retain(|slot| match slot {
        Slot::Cpu => modules.cpu,
        Slot::Memory => modules.memory,
        Slot::Gpu => modules.gpu,
        Slot::Disk => modules.disk,
        Slot::Network => modules.network,
    });
    order
}

fn change_setting(settings: &mut Settings, action: Action) {
    let appearance = &mut settings.appearance;
    let general = &mut settings.general;
    let modules = &mut settings.modules;
    match action {
        Action::CpuOnly | Action::ShowAll => {
            let all = action == Action::ShowAll;
            modules.cpu = true;
            modules.memory = all;
            modules.gpu = all;
            modules.disk = all;
            modules.network = all;
        }
        Action::Cpu => modules.cpu = !modules.cpu,
        Action::Memory => modules.memory = !modules.memory,
        Action::Gpu => modules.gpu = !modules.gpu,
        Action::Disk => modules.disk = !modules.disk,
        Action::Network => modules.network = !modules.network,
        Action::Placement => general.strip_placement = general.strip_placement.next(),
        Action::Size => appearance.density = appearance.density.next(),
        Action::Order => {
            let mut enabled = selected_order(modules);
            if enabled.slots.len() < 2 {
                return;
            }
            // Leave hidden slots in place, so every click changes the visible order.
            modules.order = modules.order.normalized();
            enabled.rotate();
            let visible = modules
                .order
                .slots
                .iter_mut()
                .filter(|slot| enabled.slots.contains(slot));
            for (slot, &next) in visible.zip(&enabled.slots) {
                *slot = next;
            }
        }
        Action::Theme => appearance.theme = appearance.theme.next(),
        Action::Accent => appearance.accent = appearance.accent.next(),
        Action::Mica => appearance.mica = !appearance.mica,
        Action::Interval => general.update_interval_ms = next_interval(general.update_interval_ms),
        Action::Units => general.units = general.units.next(),
        Action::Temperature => appearance.temperature = appearance.temperature.next(),
        Action::Wifi => general.wifi_details = !general.wifi_details,
        Action::Startup => general.run_at_startup = !general.run_at_startup,
    }
}

pub(crate) fn build_model(settings: &Settings) -> settings::Model {
    use settings::Value::{Choice, ReadOnly, Switch};

    let modules = &settings.modules;
    let general = &settings.general;
    let appearance = &settings.appearance;
    let order = selected_order(modules);
    let order_value = match order.slots.len() {
        0 => ReadOnly("All hidden".into()),
        1 => ReadOnly(order.describe()),
        _ => Choice(order.describe()),
    };
    settings::Model {
        rows: vec![
            (Action::Cpu, Switch(modules.cpu)),
            (Action::Memory, Switch(modules.memory)),
            (Action::Gpu, Switch(modules.gpu)),
            (Action::Disk, Switch(modules.disk)),
            (Action::Network, Switch(modules.network)),
            (
                Action::Placement,
                Choice(general.strip_placement.label().into()),
            ),
            (Action::Size, Choice(appearance.density.label().into())),
            (Action::Order, order_value),
            (Action::Theme, Choice(appearance.theme.label().into())),
            (Action::Accent, Choice(appearance.accent.label().into())),
            (Action::Mica, Switch(appearance.mica)),
            (
                Action::Interval,
                Choice(format!("{} ms", general.update_interval_ms)),
            ),
            (Action::Units, Choice(general.units.label().into())),
            (
                Action::Temperature,
                Choice(appearance.temperature.label().into()),
            ),
            (Action::Wifi, Switch(general.wifi_details)),
            (Action::Startup, Switch(general.run_at_startup)),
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
    }
}

impl SettingsWindow {
    fn click(&mut self, x: f32, y: f32) {
        let Some(action) =
            settings::hit_test(&self.model, x, y, self.client_width, self.canvas.scale)
        else {
            return;
        };
        let mut next = self.settings.clone();
        change_setting(&mut next, action);
        if next == self.settings {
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
            FrameEvent::Click { x, y } => {
                with_window(|window| window.click(x, y));
            }
            FrameEvent::Paint(paint) => {
                with_window(|window| {
                    window.client_width = paint.width as f32;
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

    #[test]
    fn each_settings_row_changes_its_own_displayed_value() {
        let model = build_model(&Settings::default());
        assert_eq!(model.rows.len(), 16);
        for (index, (action, value)) in model.rows.iter().enumerate() {
            let mut settings = Settings::default();
            change_setting(&mut settings, *action);
            let changed = build_model(&settings);
            assert_eq!(*action, changed.rows[index].0);
            assert_ne!(*value, changed.rows[index].1, "{action:?}");
        }
    }

    #[test]
    fn presets_only_change_module_visibility_and_preserve_order() {
        let mut settings = Settings::default();
        settings.modules.order.rotate();
        settings.appearance.mica = true;
        settings.general.run_at_startup = true;
        let original = settings.clone();
        change_setting(&mut settings, Action::CpuOnly);
        assert_eq!(selected_order(&settings.modules).slots, [Slot::Cpu]);
        assert!(
            build_model(&settings)
                .rows
                .contains(&(Action::Order, settings::Value::ReadOnly("CPU".into())))
        );
        change_setting(&mut settings, Action::Cpu);
        assert!(selected_order(&settings.modules).slots.is_empty());
        assert!(build_model(&settings).rows.contains(&(
            Action::Order,
            settings::Value::ReadOnly("All hidden".into())
        )));
        change_setting(&mut settings, Action::ShowAll);
        assert_eq!(settings, original);
    }

    #[test]
    fn order_rotates_selected_metrics_without_moving_hidden_slots() {
        let mut settings = Settings::default();
        change_setting(&mut settings, Action::CpuOnly);
        change_setting(&mut settings, Action::Gpu);
        let old = settings.clone();
        change_setting(&mut settings, Action::Order);
        assert_eq!(
            settings.modules.order.slots,
            [
                Slot::Network,
                Slot::Gpu,
                Slot::Memory,
                Slot::Cpu,
                Slot::Disk
            ],
        );
        change_setting(&mut settings, Action::Order);
        assert_eq!(settings, old);
    }
}
