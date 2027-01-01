//! The flyout window: opens against the clicked strip, closes on focus loss or Esc.

use statline_core::model::Snapshot;
use statline_core::units::{TemperatureUnit, UnitSystem};
use statline_render::{Palette, Renderer, Surface};
use statline_ui::flyout::{self, History, Model};
use statline_win::{HWND, LPARAM, LRESULT, WPARAM, strip_window, window};
use std::cell::Cell;
use windows::Win32::Foundation::RECT;

// Window messages may arrive synchronously during a move or a present. Keep
// these separate so WM_DESTROY can release the DIB without borrowing the host.
thread_local! {
    static FLYOUT: Cell<Option<HWND>> = const { Cell::new(None) };
    static SURFACE: Cell<Option<Surface>> = const { Cell::new(None) };
    static PAINTED_SCALE: Cell<f32> = const { Cell::new(1.0) };
    static DASHBOARD_PRESSED: Cell<bool> = const { Cell::new(false) };
}

const CLASS: &str = "StatLineFlyoutWindow";
/// How many samples each sparkline keeps (one minute at the default cadence).
const HISTORY_LEN: usize = 60;

pub struct Flyout {
    history: History,
    /// Module the panel was opened from; drives the highlight and sort order.
    focus: Option<flyout::Focus>,
    units: UnitSystem,
    temperature: TemperatureUnit,
    mica: bool,
    /// Strip rectangle the panel is anchored to, kept for height changes.
    anchor: RECT,
    scale: f32,
    palette: Palette,
    last_sample: Option<std::time::SystemTime>,
    dirty: bool,
}

impl Flyout {
    pub fn new(palette: Palette, scale: f32) -> Self {
        Self {
            history: History::default(),
            focus: None,
            units: UnitSystem::Binary,
            temperature: TemperatureUnit::Celsius,
            mica: false,
            anchor: RECT::default(),
            scale,
            palette,
            last_sample: None,
            dirty: true,
        }
    }

    /// Series used by the sparklines, shared with the companion window.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Recolour the panel; the next tick repaints with the new palette.
    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.dirty = true;
    }

    /// Follow a DPI change; the next refresh rebuilds the model at the new scale.
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.dirty = true;
    }

    /// Change the byte units; the next refresh rebuilds the strings.
    pub fn set_units(&mut self, units: UnitSystem) {
        self.units = units;
        self.dirty = true;
    }

    /// Change the temperature scale; the next refresh rebuilds the strings.
    pub fn set_temperature(&mut self, temperature: TemperatureUnit) {
        self.temperature = temperature;
        self.dirty = true;
    }

    /// Match the Mica setting; the next paint makes the panel translucent.
    pub fn set_mica(&mut self, mica: bool) {
        self.mica = mica && statline_win::theme::transparency_enabled();
        self.dirty = true;
    }

    pub fn is_open(&self) -> bool {
        FLYOUT.get().is_some()
    }

    /// Record one sample into the sparkline history (deduplicated by timestamp).
    pub fn record(&mut self, snapshot: &Snapshot) {
        if snapshot.taken_at == self.last_sample {
            return;
        }
        self.last_sample = snapshot.taken_at;
        self.dirty = true;

        if let Some(cpu) = snapshot.cpu.as_ref() {
            push_capped(&mut self.history.cpu, cpu.total_percent);
        }
        if let Some(memory) = snapshot.memory.as_ref() {
            push_capped(&mut self.history.memory, memory.percent());
        }
        if let Some(gpu) = snapshot.gpu.as_ref() {
            if let Some(load) = gpu.utilization_percent {
                push_capped(&mut self.history.gpu, load);
            }
        }
        if let Some(disk) = snapshot.disk.as_ref() {
            push_capped(&mut self.history.disk, disk.busy_percent);
        }
        if let Some(network) = &snapshot.network {
            push_capped(&mut self.history.download, network.rx_bytes_per_sec as f32);
            push_capped(&mut self.history.upload, network.tx_bytes_per_sec as f32);
        }
    }

    pub fn focus(&self) -> Option<flyout::Focus> {
        self.focus
    }

    pub fn follow_anchor(&mut self, anchor: RECT) {
        // A temporary notification icon can shift the strip while the user
        // is aiming for Dashboard. Keep the original anchor while the
        // same-sized target still overlaps it on the same taskbar row.
        let previous = self.anchor;
        if anchor.top == previous.top
            && anchor.bottom == previous.bottom
            && anchor.right - anchor.left == previous.right - previous.left
            && anchor.left < previous.right
            && previous.left < anchor.right
        {
            return;
        }
        self.dirty = true;
        self.anchor = anchor;
    }

    /// Switch content on the existing window when clicking another segment.
    pub fn open(
        &mut self,
        renderer: &mut Renderer,
        snapshot: &Snapshot,
        anchor: RECT,
        focus: Option<flyout::Focus>,
    ) {
        self.focus = focus;
        // An explicit click always uses the current position of the target.
        self.anchor = anchor;
        self.record(snapshot);
        self.paint(renderer, snapshot);
    }

    pub fn refresh(&mut self, renderer: &mut Renderer, snapshot: &Snapshot) {
        if self.is_open() {
            self.record(snapshot);
            if self.dirty {
                self.paint(renderer, snapshot);
            }
        }
    }

    fn paint(&mut self, renderer: &mut Renderer, snapshot: &Snapshot) {
        let model = flyout::model_with_units(
            snapshot,
            &self.history,
            self.focus,
            self.units,
            self.temperature,
        );
        let (rect, scale) = placement(
            self.anchor,
            window::work_area(self.anchor),
            self.scale,
            &model,
        );
        let width = (rect.right - rect.left) as u32;
        let height = (rect.bottom - rect.top) as u32;

        let mut surface = match SURFACE.take() {
            Some(surface) if surface.width() == width && surface.height() == height => surface,
            _ => match renderer.surface(width, height) {
                Ok(surface) => surface,
                Err(error) => {
                    log::error!("could not allocate flyout surface: {error}");
                    return;
                }
            },
        };
        flyout::render(
            &mut surface,
            &mut renderer.text,
            &self.palette,
            &model,
            scale,
            self.mica,
        );

        let hwnd = if let Some(hwnd) = FLYOUT.get() {
            if strip_window::window_rect(hwnd) != rect {
                strip_window::move_window(hwnd, rect);
                strip_window::keep_on_top(hwnd);
            }
            hwnd
        } else {
            match strip_window::create_popup_window(CLASS, "StatLine", Some(flyout_proc), rect) {
                Ok(hwnd) => {
                    FLYOUT.set(Some(hwnd));
                    log::info!("flyout window created (focus {:?})", self.focus);
                    hwnd
                }
                Err(error) => {
                    log::error!("could not create flyout: {error}");
                    return;
                }
            }
        };

        if surface.present_layered(hwnd, 0, 0) {
            if FLYOUT.get() == Some(hwnd) {
                SURFACE.set(Some(surface));
                PAINTED_SCALE.set(scale);
                self.dirty = false;
            }
        } else {
            // Do not leave an invisible topmost window taking input.
            close_popup(hwnd);
        }
    }

    pub fn close(&mut self) {
        if let Some(hwnd) = FLYOUT.get() {
            close_popup(hwnd);
        }
    }
}

fn close_popup(hwnd: HWND) {
    if FLYOUT.get() == Some(hwnd) {
        // DestroyWindow can synchronously send another WM_ACTIVATE.
        FLYOUT.set(None);
        SURFACE.set(None);
        strip_window::destroy(hwnd);
    }
}

/// Work-area coordinates may be negative. Fit tall panels on small or heavily
/// scaled displays without changing the anchor or clipping the process table.
fn placement(anchor: RECT, work: Option<RECT>, mut scale: f32, model: &Model) -> (RECT, f32) {
    let margin = (8.0 * scale).round() as i32;
    if let Some(work) = work {
        let available_width = (work.right - work.left - 2 * margin).max(1);
        let available_height = (work.bottom - work.top - 2 * margin).max(1);
        scale = scale
            .min(available_width as f32 / flyout::width(1.0))
            .min(available_height as f32 / flyout::height(model, 1.0));
    }
    let width = flyout::width(scale).ceil() as i32;
    let height = flyout::height(model, scale).ceil() as i32;
    let mut left = (anchor.left + anchor.right - width) / 2;
    let mut top = anchor.top - margin - height;
    if let Some(work) = work {
        let min_left = work.left + margin;
        let min_top = work.top + margin;
        left = left.clamp(min_left, (work.right - width - margin).max(min_left));
        if anchor.top < work.top && anchor.bottom <= work.top + margin {
            top = anchor.bottom + margin;
        }
        top = top.clamp(min_top, (work.bottom - height - margin).max(min_top));
    }
    (
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        scale,
    )
}

fn push_capped(series: &mut Vec<f32>, value: f32) {
    if series.len() == HISTORY_LEN {
        series.remove(0);
    }
    series.push(value);
}

fn on_dashboard_button(lparam: LPARAM) -> bool {
    let x = lparam.0 as i16 as f32;
    let y = (lparam.0 >> 16) as i16 as f32;
    flyout::dashboard_hit(x, y, PAINTED_SCALE.get())
}

extern "system" fn flyout_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        HTCLIENT, WM_ACTIVATE, WM_CANCELMODE, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_SETCURSOR,
    };
    const WM_MOUSELEAVE: u32 = 0x02A3;
    match msg {
        WM_ACTIVATE if wparam.0 & 0xFFFF == 0 => close_popup(hwnd),
        WM_KEYDOWN if wparam.0 == 0x1B => close_popup(hwnd),
        // Enter or Space activates the only control on the flyout.
        WM_KEYDOWN if matches!(wparam.0, 0x0D | 0x20) => {
            crate::strip_host::show_flyout_dashboard();
        }
        WM_SETCURSOR
            if lparam.0 as u16 == HTCLIENT as u16
                && window::client_cursor_position(hwnd)
                    .is_some_and(|(x, y)| flyout::dashboard_hit(x, y, PAINTED_SCALE.get()))
                && window::set_hand_cursor() =>
        {
            return LRESULT(1);
        }
        WM_LBUTTONDOWN => {
            let hit = on_dashboard_button(lparam);
            DASHBOARD_PRESSED.set(hit);
            if hit {
                strip_window::track_leave(hwnd);
            }
        }
        WM_MOUSELEAVE | WM_CANCELMODE => DASHBOARD_PRESSED.set(false),
        WM_LBUTTONUP if DASHBOARD_PRESSED.take() && on_dashboard_button(lparam) => {
            crate::strip_host::show_flyout_dashboard();
        }
        WM_CLOSE => close_popup(hwnd),
        WM_DESTROY => {
            DASHBOARD_PRESSED.set(false);
            if FLYOUT.get() == Some(hwnd) {
                FLYOUT.set(None);
                SURFACE.set(None);
            }
            log::info!("flyout closed");
        }
        _ => return window::default_proc(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_tray_shifts_do_not_move_an_open_panel_or_accumulate_drift() {
        let mut panel = Flyout::new(Palette::dark(statline_render::Color::rgb(0, 88, 180)), 1.25);
        let target = |x| RECT {
            left: x,
            right: x + 78,
            top: 1025,
            bottom: 1075,
        };
        panel.follow_anchor(target(1356));
        panel.dirty = false;
        for x in [1316, 1356, 1396, 1316] {
            panel.follow_anchor(target(x));
            assert_eq!(panel.anchor, target(1356));
            assert!(!panel.dirty);
        }
        panel.follow_anchor(target(1276));
        assert_eq!(panel.anchor, target(1276));
        assert!(panel.dirty);
        let upper_bar = RECT {
            top: 5,
            bottom: 55,
            ..target(1276)
        };
        panel.follow_anchor(upper_bar);
        assert_eq!(panel.anchor, upper_bar);
    }

    #[test]
    fn aligns_to_left_hand_monitor_and_stays_clear_of_its_taskbar() {
        let work = RECT {
            left: -1600,
            top: 0,
            right: 0,
            bottom: 852,
        };
        let anchor = RECT {
            left: -1594,
            top: 855,
            right: -1420,
            bottom: 897,
        };
        let (rect, scale) = placement(anchor, Some(work), 1.25, &Model::default());
        assert_eq!(scale, 1.25);
        assert_eq!(rect.left, -1590);
        assert_eq!(rect.bottom, 842);
    }

    #[test]
    fn clamps_high_dpi_panel_inside_the_work_area() {
        let work = RECT {
            left: 0,
            top: 30,
            right: 520,
            bottom: 370,
        };
        let anchor = RECT {
            left: 344,
            top: 374,
            right: 516,
            bottom: 416,
        };
        let (rect, scale) = placement(anchor, Some(work), 2.0, &Model::default());
        assert!(scale < 2.0);
        assert!(rect.left >= work.left && rect.right <= work.right);
        assert!(rect.top >= work.top && rect.bottom <= work.bottom);
    }
}
