//! The companion window and the shared software canvas for our framed windows.

use statline_config::WindowBounds;
use statline_core::model::Snapshot;
use statline_core::units::{TemperatureUnit, UnitSystem};
use statline_render::{Palette, Renderer, Surface, TextEngine};
use statline_ui::dashboard::{self, Page};
use statline_ui::flyout::{self, Model};
use statline_win::window::{FrameEvent, FrameHandler, FrameOptions, FramePaint};
use statline_win::{HWND, paths, window};
use std::cell::RefCell;

const CLASS: &str = "StatLineCompanionWindow";

/// A window's renderer is only needed for its lifetime. A cached DIB handles
/// expose events without rerendering, and WM_PAINT coalesces size changes.
pub(super) struct FrameCanvas {
    pub hwnd: HWND,
    renderer: Renderer,
    surface: Option<Surface>,
    palette: Palette,
    mica: bool,
    pub scale: f32,
    dirty: bool,
}

fn fit_scale(dpi_scale: f32, width: u32, height: u32, design: (f32, f32)) -> f32 {
    dpi_scale
        .min(width as f32 / design.0)
        .min(height as f32 / design.1)
}

impl FrameCanvas {
    pub fn new(hwnd: HWND, renderer: Renderer, palette: Palette, mica: bool) -> Self {
        let mut canvas = Self {
            hwnd,
            renderer,
            surface: None,
            palette,
            mica,
            scale: 1.0,
            dirty: true,
        };
        canvas.apply_style(palette, mica);
        canvas
    }

    pub fn apply_style(&mut self, mut palette: Palette, mica: bool) {
        let active = window::apply_frame_style(self.hwnd, palette.is_dark, mica);
        // Keep the cards and text opaque. The base tint alone lets DWM's
        // wallpaper colour come through, and only on supported systems.
        palette.surface = palette.surface.with_alpha(if active { 100 } else { 255 });
        self.mica = mica;
        self.palette = palette;
        self.invalidate();
    }

    pub fn invalidate(&mut self) {
        self.dirty = true;
        window::invalidate(self.hwnd);
    }

    pub fn paint(
        &mut self,
        paint: FramePaint,
        design: (f32, f32),
        draw: impl FnOnce(&mut Surface, &mut TextEngine, &Palette, f32),
    ) {
        let FramePaint {
            dc,
            width,
            height,
            scale,
        } = paint;
        let scale = fit_scale(scale, width, height, design);
        if self
            .surface
            .as_ref()
            .is_none_or(|s| s.width() != width || s.height() != height)
        {
            match self.renderer.surface(width, height) {
                Ok(surface) => {
                    self.surface = Some(surface);
                    self.dirty = true;
                }
                Err(error) => log::error!("could not resize window surface: {error}"),
            }
        }
        if let Some(surface) = &mut self.surface {
            if self.dirty || self.scale != scale {
                self.scale = scale;
                draw(surface, &mut self.renderer.text, &self.palette, scale);
                self.dirty = false;
            }
            surface.blit_to(dc, width as i32, height as i32);
        }
    }
}

/// Survives close/reopen and follows the strip's unit and colour settings.
pub struct Dashboard {
    units: UnitSystem,
    temperature: TemperatureUnit,
    page: Page,
    mica: bool,
    scale: f32,
    palette: Palette,
}

/// Only the UI thread owns the live client. Its window procedure never
/// dereferences a pointer into the strip host while the host is painting.
struct Companion {
    canvas: FrameCanvas,
    page: Page,
    model: Model,
    sample: Option<std::time::SystemTime>,
}

thread_local! {
    static COMPANION: RefCell<Option<Companion>> = const { RefCell::new(None) };
}

fn with_companion<T>(action: impl FnOnce(&mut Companion) -> T) -> Option<T> {
    COMPANION.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(action))
}

impl Dashboard {
    pub fn new(palette: Palette, scale: f32) -> Self {
        Self {
            units: UnitSystem::Binary,
            temperature: TemperatureUnit::Celsius,
            page: Page::Dashboard,
            mica: false,
            scale,
            palette,
        }
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn is_visible(&self) -> bool {
        with_companion(|view| !window::minimized(view.canvas.hwnd)).unwrap_or(false)
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
    }

    pub fn set_units(&mut self, units: UnitSystem) {
        self.units = units;
    }

    pub fn set_temperature(&mut self, temperature: TemperatureUnit) {
        self.temperature = temperature;
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = page;
    }

    pub fn set_mica(&mut self, mica: bool) {
        self.mica = mica;
        with_companion(|window| window.canvas.apply_style(self.palette, mica));
    }

    pub fn show(
        &mut self,
        page: Page,
        renderer: &mut Renderer,
        snapshot: &Snapshot,
        history: &flyout::History,
    ) {
        self.page = dashboard::Navigation {
            has_battery: snapshot.battery.is_some(),
        }
        .resolve(page);
        if let Some(hwnd) = with_companion(|window| window.canvas.hwnd) {
            self.refresh(renderer, snapshot, history);
            // Win32 can synchronously send a paint event during restoration.
            // Release the companion borrow first.
            window::show_frame(hwnd);
        } else if let Err(error) = self.open(renderer, snapshot, history) {
            log::error!("could not open companion: {error}");
        }
    }

    fn open(
        &self,
        renderer: &Renderer,
        snapshot: &Snapshot,
        history: &flyout::History,
    ) -> windows::core::Result<()> {
        let renderer = renderer.fork()?;
        let bounds = WindowBounds::load(&paths::window_state_file()).map(|bounds| {
            (
                bounds.x,
                bounds.y,
                bounds.width as i32,
                bounds.height as i32,
            )
        });
        let hwnd = window::create_frame_window::<Companion>(
            CLASS,
            "StatLine",
            FrameOptions {
                width: dashboard::width(self.scale).round() as i32,
                height: (dashboard::DESIGN_HEIGHT * self.scale).round() as i32,
                dpi: (self.scale * 96.0).round() as u32,
                bounds,
            },
        )?;
        let window = Companion {
            canvas: FrameCanvas::new(hwnd, renderer, self.palette, self.mica),
            page: self.page,
            model: self.model(snapshot, history),
            sample: snapshot.taken_at,
        };
        COMPANION.set(Some(window));
        window::show_frame(hwnd);
        log::info!("companion opened");
        Ok(())
    }

    fn model(&self, snapshot: &Snapshot, history: &flyout::History) -> Model {
        flyout::model_with_units(
            snapshot,
            history,
            self.page.focus(),
            self.units,
            self.temperature,
        )
    }

    pub fn refresh(
        &mut self,
        _renderer: &mut Renderer,
        snapshot: &Snapshot,
        history: &flyout::History,
    ) {
        with_companion(|window| {
            self.page = dashboard::Navigation {
                has_battery: snapshot.battery.is_some(),
            }
            .resolve(self.page);
            // Strip hover also runs the host tick. Reuse an unchanged page.
            if !window.canvas.dirty
                && window.page == self.page
                && window.sample == snapshot.taken_at
            {
                return;
            }
            window.sample = snapshot.taken_at;
            window.page = self.page;
            window.model = self.model(snapshot, history);
            window.canvas.invalidate();
        });
    }

    pub fn close(&mut self) {
        if let Some(hwnd) = with_companion(|window| window.canvas.hwnd) {
            statline_win::destroy_window(hwnd);
        }
    }
}

fn save_bounds(hwnd: HWND) {
    let Some(rect) = window::normal_bounds(hwnd) else {
        return;
    };
    let bounds = WindowBounds {
        x: rect.left,
        y: rect.top,
        width: (rect.right - rect.left).max(1) as u32,
        height: (rect.bottom - rect.top).max(1) as u32,
    };
    if let Err(error) = bounds.save(&paths::window_state_file()) {
        log::warn!("could not save window bounds: {error}");
    }
}

impl FrameHandler for Companion {
    const MIN_SIZE: (i32, i32) = (700, 530);

    fn on_event(hwnd: HWND, event: FrameEvent) {
        match event {
            FrameEvent::Paint(paint) => {
                with_companion(|window| {
                    let design = (dashboard::width(1.0), dashboard::DESIGN_HEIGHT);
                    window
                        .canvas
                        .paint(paint, design, |surface, text, palette, scale| {
                            dashboard::render(
                                surface,
                                text,
                                palette,
                                &window.model,
                                scale,
                                window.page,
                            );
                        });
                });
            }
            FrameEvent::Click { x, y } => {
                let item = with_companion(|window| {
                    let scale = window.canvas.scale;
                    if window.page == Page::Dashboard {
                        let width = window.canvas.surface.as_ref()?.width() as f32;
                        dashboard::item_at(x, y, scale, width, &window.model)
                    } else {
                        window.model.navigation().hit_test(x, y, scale)
                    }
                });
                // Release the window borrow before a page switch can redraw it.
                if let Some(Some(index)) = item {
                    crate::strip_host::select_dashboard_item(index);
                }
            }
            FrameEvent::Key { key, ctrl } => {
                if let Some((index, nav)) =
                    with_companion(|window| (window.page.index(), window.model.navigation()))
                {
                    crate::strip_host::handle_companion_key(key, ctrl, index, nav);
                }
            }
            FrameEvent::AppearanceChanged => {
                with_companion(|window| {
                    let canvas = &mut window.canvas;
                    canvas.apply_style(canvas.palette, canvas.mica);
                });
            }
            FrameEvent::Moved => save_bounds(hwnd),
            FrameEvent::Closed => {
                COMPANION.set(None);
                save_bounds(hwnd);
                log::info!("companion closed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_fits_both_dimensions_and_never_exceeds_monitor_dpi() {
        let design = (880.0, 640.0);
        assert_eq!(fit_scale(1.0, 1700, 800, design), 1.0);
        assert_eq!(fit_scale(2.0, 2200, 960, design), 1.5);
        assert_eq!(fit_scale(1.5, 1100, 1400, design), 1.25);
        assert_eq!(fit_scale(1.0, 720, 480, design), 0.75);
    }
}
