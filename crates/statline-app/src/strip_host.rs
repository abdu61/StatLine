//! Hosts the taskbar strip window and keeps it in sync with the sampler.
//!
//! Window callbacks share the host only on the UI thread. RefCell prevents
//! reentrant Win32 messages from aliasing an active mutable borrow.

use crate::dashboard_host::Dashboard;
use crate::flyout_host::Flyout;
use statline_config::{Accent, Density, Settings, StripPlacement, Temperature, Units};
use statline_core::APP_NAME;
use statline_core::model::Snapshot;
use statline_core::units::{TemperatureUnit, UnitSystem};
use statline_metrics::DetailNeeds;
use statline_metrics::thread::SamplerThread;
use statline_render::{Color, Palette, Renderer, Surface};
use statline_ui::dashboard::Page;
use statline_ui::{flyout, render, strip};
use statline_win::menus::MenuState;
use statline_win::window;
use statline_win::{HWND, LPARAM, LRESULT, WPARAM, menus, strip_window, taskbar, theme};
use std::cell::RefCell;
use std::time::Duration;
use windows::Win32::Foundation::RECT;

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn with_host<T>(action: impl FnOnce(&mut Host) -> T) -> Option<T> {
    HOST.with(|slot| slot.try_borrow_mut().ok()?.as_mut().map(action))
}

pub struct StripSession;

const TIMER_ID: usize = 1;
/// How often the taskbar geometry is re-read even when its rect is unchanged.
/// `taskbar::primary()` opens the registry; this is the cheap-enough compromise
/// between noticing a DPI change and doing that 1 Hz.
const GEOMETRY_REFRESH: Duration = Duration::from_millis(500);
/// How often the shell is asked whether a fullscreen app owns the screen.
const FULLSCREEN_REFRESH: Duration = Duration::from_millis(500);
/// `WM_MOUSELEAVE` (winuser.h); not generated in this binding.
const WM_MOUSELEAVE: u32 = 0x02A3;

pub struct Host {
    message: HWND,
    renderer: Renderer,
    sampler: SamplerThread,
    surface: Option<Surface>,
    hwnd: HWND,
    palette: Palette,
    scale: f32,
    height: f32,
    /// Vertical inset from the taskbar, in device-independent pixels. Smaller
    /// means a taller strip; the density setting chooses it.
    inset: f32,
    interval_ms: u32,
    logged_first_frame: bool,
    visible: bool,
    user_hidden: bool,
    paused: bool,
    hovered: Option<usize>,
    pressed: Option<flyout::Focus>,
    buttons: taskbar::ButtonProbe,
    segment_rects: Vec<(f32, f32)>,
    tracking_leave: bool,
    flyout: Flyout,
    last_rect: Option<RECT>,
    dashboard: Dashboard,
    /// `true` when the strip is a child of `Shell_TrayWnd` (ADR tier 1).
    parented: bool,
    /// Last detail-surface request, so transitions are logged once.
    details: DetailNeeds,
    /// Which side of the taskbar the strip is anchored to.
    placement: taskbar::Placement,
    /// Byte units used by the strip readouts.
    units: UnitSystem,
    /// Strip module visibility.
    modules: strip::VisibleModules,
    /// Left-to-right module order, as settings labels ("Network", "CPU", …).
    order: Vec<&'static str>,
    /// Last text pushed to the tray tooltip, so it is only updated on change.
    tray_tooltip: String,
    /// Whether the one-time "mirror is live" line has been logged.
    tray_tooltip_logged: bool,
    /// Segments of the last frame actually drawn, so an unchanged readout does
    /// not re-render or re-present.
    painted_segments: Vec<strip::Segment>,
    /// Hover index used for the last frame drawn.
    painted_hover: Option<usize>,
    /// Last geometry read, plus what it was read from and when, so the registry
    /// read behind `taskbar::primary()` does not run every tick.
    geometry: Option<taskbar::TaskbarGeometry>,
    geometry_rect: Option<RECT>,
    geometry_at: Option<std::time::Instant>,
    /// Cached "something owns the screen" answer and when it was taken.
    fullscreen_hidden: bool,
    fullscreen_at: Option<std::time::Instant>,
}

impl Host {
    /// Start sampling and create the strip window. Must be called on the UI thread.
    pub fn start(message: HWND, palette: Palette) -> windows::core::Result<StripSession> {
        let geometry = taskbar::primary().ok_or_else(windows::core::Error::from_thread)?;
        let scale = geometry.dpi as f32 / 96.0;
        let inset = Density::default().inset();
        // Leave a small margin so the strip does not touch the taskbar edges.
        let height = strip_height(geometry.height() as f32, scale, inset);

        let renderer = Renderer::new()?;
        let sampler = SamplerThread::recording(
            Duration::from_millis(1000),
            statline_win::paths::local_dir().join("transfers-v1.json"),
        );
        let (hwnd, parented) = create_window(height)?;

        let mut host = Self {
            message,
            renderer,
            sampler,
            surface: None,
            hwnd,
            palette,
            scale,
            height,
            inset,
            interval_ms: 1000,
            logged_first_frame: false,
            visible: true,
            user_hidden: false,
            paused: false,
            hovered: None,
            pressed: None,
            buttons: taskbar::ButtonProbe::default(),
            segment_rects: Vec::new(),
            tracking_leave: false,
            flyout: Flyout::new(palette, scale),
            last_rect: None,
            dashboard: Dashboard::new(palette, scale),
            parented,
            details: DetailNeeds::default(),
            placement: taskbar::Placement::Right,
            units: UnitSystem::Binary,
            modules: strip::VisibleModules::default(),
            order: strip::DEFAULT_ORDER.to_vec(),
            tray_tooltip: String::new(),
            tray_tooltip_logged: false,
            painted_segments: Vec::new(),
            painted_hover: None,
            geometry: Some(geometry),
            geometry_rect: Some(strip_window::window_rect(geometry.taskbar)),
            geometry_at: Some(std::time::Instant::now()),
            fullscreen_hidden: false,
            fullscreen_at: None,
        };
        host.tick();
        HOST.set(Some(host));
        Ok(StripSession)
    }

    /// Recompute the readout, reposition and repaint.
    ///
    /// Set `STATLINE_TRACE_TICK=1` to log the cost of each tick, which is the
    /// difference between what `--bench` measures and what Task Manager shows.
    pub fn tick(&mut self) {
        let trace = std::env::var_os("STATLINE_TRACE_TICK").is_some();
        let started = trace.then(std::time::Instant::now);
        self.tick_inner(trace);
        if let Some(started) = started {
            log::info!("tick took {:?}", started.elapsed());
        }
    }

    fn show_dashboard_page(&mut self, page: Page) {
        self.flyout.close();
        let snapshot = self.sampler.snapshot();
        self.dashboard
            .show(page, &mut self.renderer, &snapshot, self.flyout.history());
        self.sync_details();
    }

    fn sync_details(&mut self) {
        use flyout::Focus;
        let mut needs = DetailNeeds::default();
        let mut include = |focus: Option<Focus>| {
            needs.visible = true;
            needs.processes |=
                matches!(focus, None | Some(Focus::Cpu | Focus::Memory | Focus::Gpu));
            needs.network |= focus == Some(Focus::Network);
            needs.clocks |= matches!(focus, None | Some(Focus::Cpu));
            needs.drives |= matches!(focus, None | Some(Focus::Disk));
        };
        if self.flyout.is_open() {
            include(self.flyout.focus());
        }
        if self.dashboard.is_visible() && self.dashboard.page() != Page::About {
            include(self.dashboard.page().focus());
        }
        if self.details != needs {
            self.details = needs;
            self.sampler.set_details(needs);
        }
    }

    fn tick_inner(&mut self, trace: bool) {
        self.sync_details();
        let snapshot: std::sync::Arc<Snapshot> = self.sampler.snapshot();
        if snapshot.taken_at.is_none() {
            self.set_visible(false);
            return;
        }
        self.flyout.record(&snapshot);
        if self.dashboard.is_visible() {
            self.dashboard
                .refresh(&mut self.renderer, &snapshot, self.flyout.history());
        }
        let mut segments = strip::live_segments(
            &snapshot,
            self.units,
            self.modules,
            Some(&self.order),
            if self.modules.network {
                self.flyout.history().network_peak()
            } else {
                0.0
            },
        );
        self.update_tray_tooltip(&segments);
        if segments.is_empty() || self.user_hidden {
            self.set_visible(false);
            return;
        }
        let Some(geometry) = self.refresh_geometry() else {
            self.set_visible(false);
            return;
        };

        // Follow a DPI change (moving to another monitor, or changing the
        // scale). Without this the strip keeps the scale it started with and
        // renders blurry or too small on the new display.
        let scale = (geometry.dpi as f32 / 96.0).max(0.5);
        if (scale - self.scale).abs() > 0.001 {
            log::info!("strip scale {:.2} -> {:.2}", self.scale, scale);
            self.scale = scale;

            self.surface = None;
            self.flyout.set_scale(scale);
            self.dashboard.set_scale(scale);
        }

        self.height = strip_height(geometry.height() as f32, scale, self.inset);
        if self.fullscreen_holder() {
            self.set_visible(false);
            return;
        }
        let compact = self.inset == Density::Compact.inset();
        let mut measured = if compact {
            render::fit(
                &mut self.renderer.text,
                &mut segments,
                scale,
                i32::MAX,
                true,
            )
        } else {
            render::measure(&mut self.renderer.text, &segments, scale)
        };
        let Some(slot) = self.buttons.slot(
            geometry,
            self.placement,
            measured.width.ceil() as i32,
            self.last_rect,
            self.hwnd,
        ) else {
            self.set_visible(false);
            return;
        };
        if measured.width.ceil() as i32 > slot.width() {
            measured = render::fit(
                &mut self.renderer.text,
                &mut segments,
                scale,
                slot.width(),
                true,
            );
        }
        let width = measured.width.ceil();
        if segments.is_empty() || width as i32 > slot.width() {
            self.set_visible(false);
            return;
        }

        let size_changed = self
            .surface
            .as_ref()
            .map(|surface| {
                surface.width() as f32 != width || surface.height() as f32 != self.height
            })
            .unwrap_or(true);

        if size_changed
            || !segments
                .iter()
                .map(|s| s.label)
                .eq(self.painted_segments.iter().map(|s| s.label))
        {
            self.hovered = None;
            self.pressed = None;
        }

        if size_changed {
            match self.renderer.surface(width as u32, self.height as u32) {
                Ok(surface) => self.surface = Some(surface),
                Err(error) => {
                    log::error!("could not allocate strip surface: {error}");
                    self.set_visible(false);
                    return;
                }
            }
        }

        // The perf budget forbids work on the render path unless the data, the
        // hover state or the size changed. Comparing the drawn strings is the
        // cheapest honest test: the strip shows text, so identical text is an
        // identical frame.

        let needs_repaint =
            size_changed || self.hovered != self.painted_hover || segments != self.painted_segments;

        if needs_repaint {
            let palette = self.active_palette();
            if let Some(surface) = self.surface.as_mut() {
                let started = trace.then(std::time::Instant::now);
                let metrics = render::render(
                    surface,
                    &mut self.renderer.text,
                    &palette,
                    &render::Frame {
                        segments: &segments,
                        widths: &measured.widths,
                        hovered: self.hovered,
                        scale: self.scale,
                        height: self.height,
                    },
                );
                if let Some(started) = started {
                    log::info!("  draw took {:?}", started.elapsed());
                }
                self.segment_rects = metrics.segments;
            }
            self.painted_hover = self.hovered;
            self.painted_segments.clone_from(&segments);
        }

        // When forced across the centred app group, pin to the outer edge
        // so app launches don't continually move the on-screen targets.
        let middle = geometry.rect.left + (geometry.rect.right - geometry.rect.left) / 2;
        let edge = if geometry.centered && slot.right <= middle {
            taskbar::Placement::Left
        } else if geometry.centered && slot.left >= middle {
            taskbar::Placement::Right
        } else {
            self.placement
        };
        let screen_left = slot.anchor(width as i32, edge);
        let screen_top =
            geometry.rect.top + ((geometry.height() as f32 - self.height) / 2.0) as i32;

        let rect = RECT {
            left: screen_left,
            top: screen_top,
            right: screen_left + width as i32,
            bottom: screen_top + self.height as i32,
        };
        if self.flyout.is_open() {
            self.flyout.follow_anchor(segment_anchor(
                rect,
                self.flyout.focus(),
                &segments,
                &self.segment_rects,
            ));
            self.flyout.refresh(&mut self.renderer, &snapshot);
        }
        // Moving the window on every tick made it twitch and swallowed clicks:
        // the mouse-down landed on one frame and the button-up on the next.
        let moved = self
            .last_rect
            .map(|previous| {
                previous.left != rect.left
                    || previous.top != rect.top
                    || previous.right != rect.right
                    || previous.bottom != rect.bottom
            })
            .unwrap_or(true);
        if moved {
            self.pressed = None;
            self.last_rect = Some(rect);
            if self.parented {
                // Child windows are positioned in the taskbar's client area.
                strip_window::move_window(
                    self.hwnd,
                    strip_window::parent_client_rect(geometry.taskbar, rect),
                );
            } else {
                strip_window::move_window(self.hwnd, rect);
                strip_window::keep_on_top(self.hwnd);
            }
        }

        self.set_visible(true);
        let mut presented = true;
        if let Some(surface) = self.surface.as_ref() {
            // Only push a new frame when something above actually changed, plus
            // on the first frame and after a move (the surface follows the
            // window). Presenting identical pixels costs a DWM round-trip.
            if needs_repaint || moved || !self.logged_first_frame {
                // A null destination in UPDATELAYEREDWINDOWINFO makes Windows use
                // the window's own position.
                presented = surface.present_layered(self.hwnd, 0, 0);
            }
            if !self.logged_first_frame {
                self.logged_first_frame = true;
                log::info!(
                    "strip {}x{} at ({screen_left},{screen_top}) presented={presented} tier={}",
                    surface.width(),
                    surface.height(),
                    if self.parented { "child" } else { "topmost" }
                );
            }
        }

        // A layered child can still refuse ULW on some shell builds. Revert to
        // the topmost tier rather than leave an invisible strip attached.
        if !presented && self.parented {
            log::warn!("parented strip cannot present; reverting to topmost");
            strip_window::detach(self.hwnd);
            self.parented = false;
            strip_window::move_window(self.hwnd, rect);
            strip_window::keep_on_top(self.hwnd);
            if let Some(surface) = self.surface.as_ref() {
                surface.present_layered(self.hwnd, 0, 0);
            }
        }
    }

    /// Destroy and recreate the strip after Explorer restarts.
    fn recreate(&mut self) {
        log::info!("taskbar restarted; recreating strip");
        strip_window::destroy(self.hwnd);
        match create_window(self.height) {
            Ok((hwnd, parented)) => {
                self.hwnd = hwnd;
                strip_window::set_refresh_timer(hwnd, TIMER_ID, self.interval_ms);
                self.parented = parented;
                self.surface = None;
                self.logged_first_frame = false;
                self.visible = true;
                self.hovered = None;
                self.segment_rects.clear();
                self.painted_segments.clear();
                self.painted_hover = None;
                self.last_rect = None;
                self.geometry = None;
                self.geometry_at = None;
                self.fullscreen_at = None;
                self.buttons = taskbar::ButtonProbe::default();
                self.pressed = None;
                self.tracking_leave = false;
                self.tick();
            }
            Err(error) => log::error!("could not recreate strip: {error}"),
        }
    }

    /// Palette to draw with: dimmed while sampling is paused.
    fn active_palette(&self) -> Palette {
        let mut palette = self.palette;
        if self.paused {
            palette.text_primary = palette.text_primary.with_alpha(120);
            palette.text_muted = palette.text_muted.with_alpha(90);
            palette.accent = palette.accent.with_alpha(110);
            palette.meter_track = palette.meter_track.scaled_alpha(0.6);
        }
        palette
    }

    fn menu_state(&self) -> MenuState {
        MenuState {
            paused: self.paused,
            strip_visible: !self.user_hidden,
        }
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.painted_segments.clear();
        self.sampler.set_paused(paused);
        self.tick();
    }

    fn toggle_strip(&mut self) {
        self.user_hidden = !self.user_hidden;
        self.tick();
    }

    fn target(&self, x: f32) -> Option<flyout::Focus> {
        render::hit_test(&self.segment_rects, x)
            .and_then(|i| self.painted_segments.get(i))
            .and_then(|segment| focus_for_label(segment.label))
    }

    fn set_hover(&mut self, x: f32) {
        let hovered = render::hit_test(&self.segment_rects, x);
        if hovered != self.hovered {
            self.hovered = hovered;
            self.tick();
        }
    }

    fn clear_hover(&mut self) {
        if self.hovered.is_some() {
            self.hovered = None;
            self.tick();
        }
    }

    /// Mirror the readout into the tray tooltip.
    ///
    /// The strip hides itself while a fullscreen app owns the screen, which is
    /// exactly when a glanceable number is most wanted. Hovering the tray icon
    /// gives the same figures without leaving the fullscreen app. Updated only
    /// when the text changes, because each call crosses into the shell.
    fn update_tray_tooltip(&mut self, segments: &[strip::Segment]) {
        let text = tooltip_text(segments);
        if text == self.tray_tooltip {
            return;
        }
        self.tray_tooltip = text.clone();

        match statline_win::tray::set_tooltip(self.message, crate::TRAY_ICON_ID, &text) {
            Ok(()) if !self.tray_tooltip_logged => {
                // One line per session: confirms the mirror is live without
                // logging on every tick.
                self.tray_tooltip_logged = true;
                log::info!("tray tooltip mirrored from the strip");
            }
            Ok(()) => {}
            Err(error) => log::debug!("could not update the tray tooltip: {error}"),
        }
    }

    /// Taskbar geometry, re-read only when it can actually have changed.
    ///
    /// `taskbar::primary()` opens `HKCU\...\Explorer\Advanced` to read
    /// `TaskbarAl` and walks several taskbar children, which is far too much to
    /// do 1 Hz for a value that changes when the taskbar moves. The taskbar rect
    /// is a cheap `GetWindowRect` and is the thing that actually changes, so it
    /// gates the full read: twice a second is plenty to notice a move, a DPI
    /// change or an Explorer restart.
    fn refresh_geometry(&mut self) -> Option<taskbar::TaskbarGeometry> {
        let taskbar = taskbar::taskbar_window()?;
        let rect = strip_window::window_rect(taskbar);
        let due = self
            .geometry_at
            .map(|at: std::time::Instant| at.elapsed() >= GEOMETRY_REFRESH)
            .unwrap_or(true);
        let moved = self
            .geometry_rect
            .map(|previous| {
                previous.left != rect.left
                    || previous.top != rect.top
                    || previous.right != rect.right
                    || previous.bottom != rect.bottom
            })
            .unwrap_or(true);

        if due || moved || self.geometry.is_none_or(|g| g.taskbar != taskbar) {
            self.geometry = taskbar::primary();
            self.geometry_rect = Some(rect);
            self.geometry_at = Some(std::time::Instant::now());
        }
        self.geometry
    }

    /// Whether something (a fullscreen app, video or presentation) owns the
    /// screen. The shell query costs a COM call, so it runs at most twice a
    /// second; a fullscreen app cannot appear and vanish faster than a person
    /// can notice the strip.
    fn fullscreen_holder(&mut self) -> bool {
        let Some(geometry) = self.geometry.as_ref() else {
            return true;
        };
        let due = self
            .fullscreen_at
            .map(|at: std::time::Instant| at.elapsed() >= FULLSCREEN_REFRESH)
            .unwrap_or(true);
        if due {
            self.fullscreen_hidden =
                taskbar::is_hidden(geometry.taskbar) || taskbar::fullscreen_active();
            self.fullscreen_at = Some(std::time::Instant::now());
        }
        self.fullscreen_hidden
    }

    fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        log::info!("strip visibility -> {visible}");
        if !visible {
            self.hovered = None;
            self.pressed = None;
            self.tracking_leave = false;
            self.flyout.close();
        }
        strip_window::set_visible(self.hwnd, visible);
    }
}

impl Drop for StripSession {
    fn drop(&mut self) {
        if let Some(mut host) = HOST.take() {
            host.flyout.close();
            host.dashboard.close();
            strip_window::destroy(host.hwnd);
        }
    }
}

/// Current menu state, for callers outside this module.
pub fn menu_state() -> MenuState {
    with_host(|host| host.menu_state()).unwrap_or_default()
}

/// Toggle pause. Returns the new state when a strip exists.
pub fn toggle_paused() -> Option<bool> {
    with_host(|host| {
        let paused = !host.paused;
        host.set_paused(paused);
        paused
    })
}

/// Open or raise the companion, including when it is minimized.
pub fn show_dashboard() {
    with_host(|host| host.show_dashboard_page(Page::Dashboard));
}

fn page_for_focus(focus: Option<flyout::Focus>) -> Page {
    Page::ALL
        .into_iter()
        .find(|page| page.focus() == focus)
        .unwrap_or_default()
}

/// Open the larger view of the same metric, including when restoring an
/// existing companion. Menu and tray launches still go to the overview.
pub fn show_flyout_dashboard() {
    with_host(|host| {
        if host.flyout.is_open() {
            host.show_dashboard_page(page_for_focus(host.flyout.focus()));
        }
    });
}

/// Switch the companion page (or open Settings) from its left nav.
pub fn select_dashboard_item(index: usize) {
    use statline_ui::dashboard::SETTINGS_ITEM;

    if index == SETTINGS_ITEM {
        crate::settings_host::toggle();
        return;
    }
    let Some(page) = Page::from_index(index) else {
        return;
    };
    with_host(|host| {
        host.dashboard.set_page(page);
        host.sync_details();
        let snapshot = host.sampler.snapshot();
        host.dashboard
            .refresh(&mut host.renderer, &snapshot, host.flyout.history());
        log::info!("companion page: {}", page.label());
    });
}

/// Switch the sampler to documented counters only (`--safe-mode`).
pub fn set_safe_mode(enabled: bool) {
    with_host(|host| host.sampler.set_safe_mode(enabled));
}

/// Keyboard handling for the companion window.
///
/// `Ctrl+Tab`/`Ctrl+Shift+Tab` cycle pages, `Ctrl+1..9` jump to a nav item, and
/// `Ctrl+S` opens settings. `Esc` is handled by the window itself.
pub fn handle_companion_key(
    key: u32,
    ctrl: bool,
    current: usize,
    nav: statline_ui::dashboard::Navigation,
) {
    const VK_TAB: u32 = 0x09;
    const VK_S: u32 = 0x53;
    const VK_1: u32 = 0x31;
    const VK_9: u32 = 0x39;

    if !ctrl {
        return;
    }
    if key == VK_S {
        crate::settings_host::toggle();
        return;
    }
    if key == VK_TAB {
        let shift = window::shift_pressed();
        select_dashboard_item(nav.cycle(current, shift));
        return;
    }
    if (VK_1..=VK_9).contains(&key) {
        if let Some(id) = nav.at_position((key - VK_1) as usize) {
            select_dashboard_item(id);
        }
    }
}

/// Show or hide the strip on user request.
pub fn toggle_strip() -> Option<bool> {
    with_host(|host| {
        host.toggle_strip();
        !host.user_hidden
    })
}

/// Apply settings that affect the live strip.
///
/// Called at startup and whenever the settings window changes something. The
/// palette is shared with the flyout and companion so an open surface recolours
/// on the next tick.
pub fn apply_settings(settings: &Settings, dark: bool) {
    with_host(|host| {
        let palette = palette(dark, settings.appearance.accent);
        host.palette = palette;
        host.flyout.set_palette(palette);
        host.dashboard.set_palette(palette);
        host.placement = match settings.general.strip_placement {
            StripPlacement::Right => taskbar::Placement::Right,
            StripPlacement::Left => taskbar::Placement::Left,
        };
        host.units = match settings.general.units {
            Units::Binary => UnitSystem::Binary,
            Units::Decimal => UnitSystem::Decimal,
        };
        host.modules = strip::VisibleModules {
            cpu: settings.modules.cpu,
            memory: settings.modules.memory,
            gpu: settings.modules.gpu,
            disk: settings.modules.disk,
            network: settings.modules.network,
        };
        host.flyout.set_units(host.units);
        host.flyout.set_mica(settings.appearance.mica);
        host.dashboard.set_units(host.units);
        host.dashboard.set_mica(settings.appearance.mica);

        // Order is stored as slot names; the strip walks them left to right.
        host.order = settings
            .modules
            .order
            .normalized()
            .slots
            .iter()
            .map(|slot| slot.label())
            .collect();

        // A palette, unit, order or visibility change alters the drawn frame even
        // when the numbers are identical, so drop the cached comparison.
        host.painted_segments.clear();

        let temperature = match settings.appearance.temperature {
            Temperature::Celsius => TemperatureUnit::Celsius,
            Temperature::Fahrenheit => TemperatureUnit::Fahrenheit,
        };
        host.flyout.set_temperature(temperature);
        host.dashboard.set_temperature(temperature);

        // A different density changes the strip height, so the surface must be
        // rebuilt and the window resized on the next tick.
        let inset = settings.appearance.density.inset();
        if (inset - host.inset).abs() > f32::EPSILON {
            host.inset = inset;
            if let Some(geometry) = taskbar::primary() {
                host.height = strip_height(geometry.height() as f32, host.scale, inset);
            }
            host.surface = None;
        }

        // Wi-Fi details are opt-in: reading the SSID makes Windows ask for location
        // permission, so the sampler must know before it runs.
        host.sampler.set_wifi_details(settings.general.wifi_details);

        host.interval_ms = settings.general.update_interval_ms;
        strip_window::set_refresh_timer(host.hwnd, TIMER_ID, host.interval_ms);
        host.sampler.set_interval(Duration::from_millis(
            settings.general.update_interval_ms as u64,
        ));
        host.tick();
    });
}

/// Destroy and rebuild the strip after Explorer restarts.
///
/// `TaskbarCreated` is broadcast to top-level windows only, and a parented
/// strip is a child, so the app's message window forwards the event here.
pub fn recreate() {
    with_host(Host::recreate);
}

/// Map a strip segment label to the flyout card it focuses.
fn focus_for_label(label: &str) -> Option<flyout::Focus> {
    match label {
        "CPU" => Some(flyout::Focus::Cpu),
        "MEM" => Some(flyout::Focus::Memory),
        "GPU" => Some(flyout::Focus::Gpu),
        "DISK" => Some(flyout::Focus::Disk),
        // The network segment is unlabelled: the arrows say the direction.
        "" => Some(flyout::Focus::Network),
        _ => None,
    }
}

fn segment_anchor(
    mut rect: RECT,
    focus: Option<flyout::Focus>,
    segments: &[strip::Segment],
    bounds: &[(f32, f32)],
) -> RECT {
    if let Some((left, width)) = segments
        .iter()
        .zip(bounds)
        .find_map(|(s, b)| (focus.is_some() && focus_for_label(s.label) == focus).then_some(*b))
    {
        rect.left += left.round() as i32;
        rect.right = rect.left + width.round() as i32;
    }
    rect
}

/// Strip height for a taskbar of `taskbar_height`, leaving `inset` on each
/// vertical axis, reducing inset on shorter bars to preserve both lines.
fn strip_height(taskbar_height: f32, scale: f32, inset: f32) -> f32 {
    (taskbar_height - inset * scale)
        .clamp(28.0 * scale, 40.0 * scale)
        .min(taskbar_height)
        .round()
}

/// One-line summary for the tray tooltip, e.g.
/// `StatLine — CPU 23% · MEM 57% · GPU 8% · DISK 4% · ↓1.18 MiB/s ↑82.0 KiB/s`.
///
/// Kept to one line because `NOTIFYICONDATAW.szTip` is 127 characters, and the
/// shell shows a tooltip, not a paragraph.
pub fn tooltip_text(segments: &[strip::Segment]) -> String {
    let mut parts = Vec::with_capacity(segments.len() + 1);
    for segment in segments {
        let name = if segment.label.is_empty() {
            "NET"
        } else {
            segment.label
        };
        match segment.extra.as_ref() {
            Some(extra) => parts.push(format!("{name} {} {extra}", segment.value)),
            None => parts.push(format!("{name} {}", segment.value)),
        }
    }
    if parts.is_empty() {
        // Nothing sampled yet, or every module is hidden.
        return String::from(APP_NAME);
    }
    format!("{APP_NAME} \u{2014} {}", parts.join(" \u{00b7} "))
}

fn create_window(height: f32) -> windows::core::Result<(HWND, bool)> {
    let rect = RECT {
        left: 0,
        top: 0,
        right: 1,
        bottom: height as i32,
    };
    let hwnd = strip_window::create_strip_window(
        strip_window::STRIP_CLASS,
        "StatLine",
        Some(strip_proc),
        rect,
    )?;

    // Tier 1: a child of the taskbar inherits the shell's z-order, so the Start
    // menu and other shell surfaces can no longer cover the strip.
    let parented = match taskbar::primary() {
        Some(geometry) if strip_window::adopt(hwnd, geometry.taskbar) => {
            log::info!("strip hosted by Shell_TrayWnd (tier 1)");
            true
        }
        Some(_) => {
            log::warn!("taskbar refused the strip; using topmost placement (tier 2)");
            false
        }
        None => false,
    };
    Ok((hwnd, parented))
}

/// Window procedure for the strip.
pub extern "system" fn strip_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        MA_NOACTIVATE, WM_CREATE, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
        WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER,
    };

    match msg {
        WM_CREATE => {
            strip_window::set_refresh_timer(hwnd, TIMER_ID, 1000);
            LRESULT(0)
        }
        WM_TIMER | taskbar::WM_BUTTONS_READY => {
            with_host(Host::tick);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => {
            // Clicking the strip must not deactivate the user's foreground window.
            LRESULT(MA_NOACTIVATE as isize)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            with_host(|host| {
                if !host.tracking_leave {
                    host.tracking_leave = strip_window::track_leave(hwnd);
                }
                host.set_hover(x);
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_host(|host| {
                host.tracking_leave = false;
                host.pressed = None;
                host.clear_hover();
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            with_host(|host| {
                host.pressed = host.target(x);
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            log::debug!("strip left click");
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            with_host(|host| {
                // Hit-test what is actually on screen, even if a newer
                // snapshot has added or removed a module since the last paint.
                let focus = host.target(x);
                if host.pressed.take() != focus || focus.is_none() {
                    return;
                }
                if host.flyout.is_open() && host.flyout.focus() == focus {
                    host.flyout.close();
                } else {
                    let anchor = segment_anchor(
                        strip_window::window_rect(hwnd),
                        focus,
                        &host.painted_segments,
                        &host.segment_rects,
                    );
                    let snapshot = host.sampler.snapshot();
                    host.flyout
                        .open(&mut host.renderer, &snapshot, anchor, focus);
                }
                host.sync_details();
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            // Do not hold the host borrow through TrackPopupMenu. Explorer
            // owns the parent of the strip, so use our own top-level owner.
            if let Some((owner, state)) = with_host(|host| (host.message, host.menu_state())) {
                if let Err(error) = menus::show_tray_menu(owner, state) {
                    log::warn!("strip context menu failed: {error}");
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            strip_window::clear_refresh_timer(hwnd, TIMER_ID);
            LRESULT(0)
        }
        _ => window::default_proc(hwnd, msg, wparam, lparam),
    }
}

/// Default accent when the system value is unavailable.
const FALLBACK_ACCENT: Color = Color::rgb(0x4C, 0xC2, 0xFF);

/// Resolve the configured accent to a concrete colour.
pub fn accent_color(accent: Accent) -> Color {
    match accent {
        Accent::System => theme::accent_rgb()
            .map(|(r, g, b)| Color::rgb(r, g, b))
            .unwrap_or(FALLBACK_ACCENT),
        Accent::Blue => FALLBACK_ACCENT,
        Accent::Green => Color::rgb(0x4A, 0xDE, 0x80),
        Accent::Purple => Color::rgb(0xA7, 0x8B, 0xFA),
        Accent::Orange => Color::rgb(0xFB, 0x92, 0x3C),
        Accent::Teal => Color::rgb(0x2D, 0xD4, 0xBF),
        Accent::Pink => Color::rgb(0xF4, 0x72, 0xB6),
    }
}

/// Palette for a theme and accent choice.
pub fn palette(dark: bool, accent: Accent) -> Palette {
    Palette::for_theme(dark, accent_color(accent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_flyout_opens_its_matching_dashboard_page() {
        for page in Page::ALL {
            assert_eq!(page_for_focus(page.focus()), page);
        }
    }

    #[test]
    fn height_keeps_both_lines_inside_small_and_scaled_bars() {
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            for height in [26.0, 28.0, 32.0, 40.0, 48.0, 80.0] {
                for density in [Density::Compact, Density::Comfortable] {
                    let h = (height * scale).round();
                    let actual = strip_height(h, scale, density.inset());
                    assert!(actual <= h && actual >= 26.0 * scale - 0.5 && actual <= 40.0 * scale);
                }
            }
        }
    }
    #[test]
    fn tooltip_mirrors_the_strip_segments() {
        let snapshot = Snapshot {
            cpu: Some(statline_core::model::CpuSample {
                total_percent: 23.0,
                ..Default::default()
            }),
            memory: Some(statline_core::model::MemorySample {
                used_bytes: 8,
                total_bytes: 16,
                ..Default::default()
            }),
            network: Some(statline_core::model::NetworkSample {
                rx_bytes_per_sec: 1024.0 * 1024.0,
                tx_bytes_per_sec: 1024.0 * 82.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        let segments = strip::segments_with(
            &snapshot,
            UnitSystem::Binary,
            strip::VisibleModules::default(),
        );
        let text = tooltip_text(&segments);
        assert!(text.starts_with(APP_NAME), "the app name leads: {text}");
        assert!(text.contains("CPU 23%"), "{text}");
        assert!(text.contains("MEM 50%"), "{text}");
        assert!(text.contains("NET"), "network is named in the tooltip");
        assert!(!text.contains(char::from(10)), "one line only");
    }

    #[test]
    fn tooltip_degrades_to_the_app_name() {
        assert_eq!(tooltip_text(&[]), APP_NAME);
    }

    #[test]
    fn accent_presets_are_distinct() {
        let colors = [
            accent_color(Accent::Blue),
            accent_color(Accent::Green),
            accent_color(Accent::Purple),
            accent_color(Accent::Orange),
            accent_color(Accent::Teal),
            accent_color(Accent::Pink),
        ];
        for (index, color) in colors.iter().enumerate() {
            for other in colors.iter().skip(index + 1) {
                assert_ne!(color, other, "accent presets must differ");
            }
        }
    }
}
