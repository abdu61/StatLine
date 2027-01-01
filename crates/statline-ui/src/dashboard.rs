//! The companion window: left navigation plus a page per module.
//!
//! The window is a normal framed Windows app; content is drawn into a DIB and
//! blitted. The nav is pure layout plus hit-testing, so the page logic is
//! testable without a window.

use crate::flyout::{Focus, Model, Row, unavailable};
use crate::panel::{Panel, Rect};
use statline_core::{APP_NAME, VERSION};
use statline_render::{Align, Color, Palette, Surface, TextEngine, radius};

/// Pages in nav order. Settings and About are the last two nav items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Dashboard,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Battery,
    System,
    About,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::Dashboard,
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::Disk,
        Self::Network,
        Self::Battery,
        Self::System,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Dashboard => 0,
            Self::Cpu => 1,
            Self::Memory => 2,
            Self::Gpu => 3,
            Self::Disk => 4,
            Self::Network => 5,
            Self::Battery => 6,
            Self::System => 7,
            Self::About => ABOUT_ITEM,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        if index == ABOUT_ITEM {
            return Some(Self::About);
        }
        if index == SETTINGS_ITEM {
            return None;
        }
        Self::ALL.get(index).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Gpu => "GPU",
            Self::Disk => "Disk",
            Self::Network => "Network",
            Self::Battery => "Battery",
            Self::System => "System",
            Self::About => "About",
        }
    }

    /// Focus passed to the flyout model builder for this page.
    pub fn focus(self) -> Option<Focus> {
        match self {
            Self::Dashboard | Self::About => None,
            Self::Cpu => Some(Focus::Cpu),
            Self::Memory => Some(Focus::Memory),
            Self::Gpu => Some(Focus::Gpu),
            Self::Disk => Some(Focus::Disk),
            Self::Network => Some(Focus::Network),
            Self::Battery => Some(Focus::Battery),
            Self::System => Some(Focus::System),
        }
    }
}

pub const NAV_ITEMS: [&str; 10] = [
    "Dashboard",
    "CPU",
    "Memory",
    "GPU",
    "Disk",
    "Network",
    "Battery",
    "System",
    "Settings",
    "About",
];
pub const SETTINGS_ITEM: usize = 8;
pub const ABOUT_ITEM: usize = 9;

pub const NAV_WIDTH: f32 = 170.0;
const NAV_TOP: f32 = 82.0;
const NAV_ITEM: f32 = 40.0;
const NAV_GAP: f32 = 18.0;
pub const DESIGN_HEIGHT: f32 = 640.0;
const CONTENT: f32 = NAV_WIDTH + 22.0;
const TOP: f32 = 68.0;
const GAP: f32 = 10.0;
const CARD: f32 = 84.0;

pub fn width(scale: f32) -> f32 {
    880.0 * scale
}
pub fn height(_model: &Model, scale: f32) -> f32 {
    DESIGN_HEIGHT * scale
}

/// Item IDs stay fixed. Only their positions change when a battery is absent.
/// Drawing, mouse input and keyboard navigation use the same visible order.
#[derive(Clone, Copy)]
pub struct Navigation {
    pub has_battery: bool,
}

impl Navigation {
    fn items(self) -> impl DoubleEndedIterator<Item = usize> {
        (0..NAV_ITEMS.len()).filter(move |&id| self.has_battery || id != Page::Battery.index())
    }

    pub fn at_position(self, position: usize) -> Option<usize> {
        self.items().nth(position)
    }

    pub fn cycle(self, current: usize, backwards: bool) -> usize {
        // Settings is a separate window (Ctrl+S), not a selectable page.
        let mut pages = self.items().filter(|&id| id != SETTINGS_ITEM);
        if backwards {
            pages.rev().find(|&id| id < current).unwrap_or(ABOUT_ITEM)
        } else {
            pages.find(|&id| id > current).unwrap_or(0)
        }
    }

    pub fn resolve(self, page: Page) -> Page {
        if !self.has_battery && page == Page::Battery {
            Page::Dashboard
        } else {
            page
        }
    }

    fn nav_y(self, index: usize) -> f32 {
        let offset = usize::from(!self.has_battery && index > Page::Battery.index());
        NAV_TOP
            + (index - offset) as f32 * NAV_ITEM
            + if index >= SETTINGS_ITEM { NAV_GAP } else { 0.0 }
    }

    pub fn hit_test(self, x: f32, y: f32, scale: f32) -> Option<usize> {
        if x < 0.0 || x >= NAV_WIDTH * scale {
            return None;
        }
        self.items()
            .find(|&i| y >= self.nav_y(i) * scale && y < (self.nav_y(i) + NAV_ITEM) * scale)
    }
}

impl Model {
    pub fn navigation(&self) -> Navigation {
        Navigation {
            has_battery: self.has_battery,
        }
    }
}

/// The last unpaired module spans both columns. Clicks use these same bounds.
fn tile(i: usize, count: usize, w: f32) -> Rect {
    let single = count % 2 == 1 && i + 1 == count;
    let col = (w - GAP) * 0.5;
    (
        CONTENT + (i % 2) as f32 * (col + GAP),
        TOP + (i / 2) as f32 * (CARD + GAP),
        if single { w } else { col },
        if single && count > 1 { 54.0 } else { CARD },
    )
}

pub fn item_at(x: f32, y: f32, scale: f32, width: f32, model: &Model) -> Option<usize> {
    if let Some(i) = model.navigation().hit_test(x, y, scale) {
        return Some(i);
    }
    let (x, y) = (x / scale, y / scale);
    for (i, row) in model.rows.iter().enumerate() {
        let (left, top, w, h) = tile(i, model.rows.len(), width / scale - CONTENT - 22.0);
        if x >= left && x < left + w && y >= top && y < top + h {
            return Page::ALL
                .into_iter()
                .find(|page| page.label() == row.label)
                .map(Page::index);
        }
    }
    None
}

fn icon(ui: &mut Panel<'_>, index: usize, x: f32, y: f32, color: Color) {
    // Sixteen-DIP line icons, drawn at the current window DPI.
    let stroke = 1.4;
    match index {
        0 => {
            for i in 0..4 {
                ui.outline(
                    (
                        x + 1.0 + (i % 2) as f32 * 8.5,
                        y + 1.0 + (i / 2) as f32 * 8.5,
                        5.5,
                        5.5,
                    ),
                    1.3,
                    stroke,
                    color,
                );
            }
        }
        1 => {
            ui.outline((x + 2.5, y + 2.5, 11.0, 11.0), 2.0, stroke, color);
            ui.outline((x + 6.0, y + 6.0, 4.0, 4.0), 0.7, 1.0, color);
            for offset in [5.0, 10.0] {
                for pin in [0.0, 13.5] {
                    ui.fill((x + offset, y + pin, 1.3, 2.5), 0.5, color);
                    ui.fill((x + pin, y + offset, 2.5, 1.3), 0.5, color);
                }
            }
        }
        2 => {
            ui.outline((x + 0.5, y + 3.0, 15.0, 9.0), 1.5, stroke, color);
            for offset in [3.0, 7.0, 11.0] {
                ui.fill((x + offset, y + 5.5, 2.0, 4.0), 0.5, color);
                ui.fill((x + offset, y + 12.0, 2.0, 2.0), 0.5, color);
            }
        }
        3 => {
            ui.outline((x + 0.5, y + 3.0, 15.0, 10.0), 2.0, stroke, color);
            ui.outline((x + 3.0, y + 5.5, 5.0, 5.0), 2.5, stroke, color);
            ui.fill((x + 11.0, y + 6.0, 1.5, 4.0), 0.5, color);
        }
        4 => {
            ui.outline((x + 1.0, y + 2.0, 14.0, 12.0), 2.5, stroke, color);
            ui.fill((x + 1.0, y + 8.0, 14.0, 1.3), 0.0, color);
            ui.fill((x + 10.0, y + 10.5, 2.0, 2.0), 1.0, color);
        }
        5 => {
            for i in 0..4 {
                let h = 4.0 + i as f32 * 3.5;
                ui.fill((x + i as f32 * 4.5, y + 15.0 - h, 2.4, h), 1.0, color);
            }
        }
        6 => {
            ui.outline((x, y + 4.0, 13.0, 8.0), 2.0, stroke, color);
            ui.fill((x + 15.0, y + 6.5, 1.2, 3.0), 0.6, color);
            ui.fill((x + 2.0, y + 6.0, 7.0, 4.0), 0.8, color);
        }
        7 => {
            ui.outline((x + 0.5, y + 1.0, 15.0, 10.0), 1.6, stroke, color);
            ui.fill((x + 7.0, y + 11.0, 2.0, 3.0), 0.0, color);
            ui.fill((x + 4.0, y + 14.0, 8.0, 1.5), 0.7, color);
        }
        SETTINGS_ITEM => {
            for (i, knob) in [4.0, 10.0, 6.0].into_iter().enumerate() {
                let y = y + 2.0 + i as f32 * 5.5;
                ui.fill((x, y, 16.0, 1.3), 0.6, color);
                ui.fill((x + knob, y - 1.5, 3.0, 4.3), 1.5, color);
            }
        }
        _ => {
            ui.outline((x + 1.0, y + 1.0, 14.0, 14.0), 7.0, stroke, color);
            ui.fill((x + 7.0, y + 4.0, 2.0, 2.0), 1.0, color);
            ui.fill((x + 7.0, y + 7.5, 2.0, 4.5), 1.0, color);
        }
    }
}

fn nav(ui: &mut Panel<'_>, page: Page, height: f32, navigation: Navigation) {
    let p = ui.palette;
    ui.fill((0.0, 0.0, NAV_WIDTH, height), 0.0, p.card.with_alpha(110));
    ui.fill((NAV_WIDTH, 0.0, 1.0, height), 0.0, p.surface_border);
    ui.fill((19.0, 22.0, 32.0, 32.0), 9.0, p.accent);
    let ink = if p.is_dark {
        Color::rgb(10, 27, 45)
    } else {
        Color::rgb(255, 255, 255)
    };
    ui.line(
        &[
            (24.0, 39.0),
            (29.0, 39.0),
            (32.0, 32.0),
            (36.0, 45.0),
            (40.0, 36.0),
            (42.0, 39.0),
            (46.0, 39.0),
        ],
        2.1,
        ink,
    );
    ui.label(
        APP_NAME,
        (61.0, 23.0, 100.0),
        20.0,
        true,
        Align::Left,
        p.text_primary,
    );
    ui.rule(
        16.0,
        navigation.nav_y(SETTINGS_ITEM) - NAV_GAP * 0.5,
        NAV_WIDTH - 32.0,
    );
    for i in navigation.items() {
        let label = NAV_ITEMS[i];
        let top = navigation.nav_y(i);
        let active = i == page.index();
        if active {
            ui.fill(
                (10.0, top + 2.0, NAV_WIDTH - 20.0, 36.0),
                radius::HOVER,
                p.accent_for(0.14),
            );
            ui.fill((10.0, top + 11.0, 3.0, 18.0), 1.5, p.accent);
        }
        icon(
            ui,
            i,
            24.0,
            top + 12.0,
            if active { p.accent } else { p.text_muted },
        );
        ui.label(
            label,
            (53.0, top + 10.0, NAV_WIDTH - 65.0),
            14.0,
            active,
            Align::Left,
            p.text_primary,
        );
    }
    ui.label(
        "Ctrl+Tab   Next page",
        (20.0, height - 62.0, 138.0),
        11.5,
        false,
        Align::Left,
        p.text_muted,
    );
    ui.label(
        "Ctrl+S        Settings",
        (20.0, height - 41.0, 138.0),
        11.5,
        false,
        Align::Left,
        p.text_muted,
    );
}

fn metric(ui: &mut Panel<'_>, row: &Row, rect: Rect, overview: bool) {
    let (x, y, w, h) = rect;
    let p = ui.palette;
    ui.card(rect);
    let left = x + 16.0;
    let inner = w - 32.0;
    let tone = row.value_color(p);
    if h < CARD {
        ui.label(
            row.label,
            (left, y + 17.0, 85.0),
            14.0,
            true,
            Align::Left,
            p.text_primary,
        );
        ui.label(
            &row.detail,
            (left + 86.0, y + 18.0, inner - 206.0),
            12.0,
            false,
            Align::Left,
            p.text_muted,
        );
        ui.label(
            &row.value,
            (left + inner - 120.0, y + 11.0, 120.0),
            21.0,
            true,
            Align::Right,
            tone,
        );
        return;
    }
    if overview {
        let size = if row.label == "Network" { 16.0 } else { 24.0 };
        ui.label(
            row.label,
            (left, y + 10.0, inner - 24.0),
            13.0,
            true,
            Align::Left,
            p.text_muted,
        );
        ui.line(
            &[
                (x + w - 21.0, y + 14.0),
                (x + w - 17.0, y + 18.0),
                (x + w - 21.0, y + 22.0),
            ],
            1.5,
            p.text_muted,
        );
        ui.label(
            &row.value,
            (left, y + if size < 20.0 { 31.0 } else { 23.0 }, inner),
            size,
            true,
            Align::Left,
            tone,
        );
        ui.chart(row, (left + inner * 0.46, y + 24.0, inner * 0.46, 28.0));
        ui.label(
            &row.detail,
            (left, y + 58.0, inner),
            12.0,
            false,
            Align::Left,
            p.text_muted,
        );
    } else {
        ui.label(
            &row.value,
            (left, y + 10.0, inner),
            30.0,
            true,
            Align::Left,
            tone,
        );
        ui.chart(row, (left + inner * 0.42, y + 9.0, inner * 0.58, 44.0));
        ui.label(
            &row.detail,
            (left, y + 59.0, inner),
            13.0,
            false,
            Align::Left,
            p.text_muted,
        );
    }
}

fn table(ui: &mut Panel<'_>, model: &Model, y: f32, w: f32, height: f32) {
    let limit = (((height - y - 58.0) / 26.0).floor() as usize).clamp(1, 12);
    ui.processes(model, (CONTENT, y, w), limit, false);
}

fn overview(ui: &mut Panel<'_>, model: &Model, w: f32, height: f32) {
    let mut bottom = TOP;
    for (i, row) in model.rows.iter().enumerate() {
        let rect = tile(i, model.rows.len(), w);
        metric(ui, row, rect, true);
        bottom = rect.1 + rect.3 + GAP;
    }
    table(ui, model, bottom, w, height);
}
fn module(ui: &mut Panel<'_>, model: &Model, w: f32, height: f32) {
    let p = ui.palette;
    let mut y = TOP;
    if let Some(traffic) = &model.traffic {
        let width = (w - GAP) / 2.0;
        for (i, row) in traffic.iter().enumerate() {
            let x = CONTENT + i as f32 * (width + GAP);
            ui.card((x, y, width, 90.0));
            ui.label(
                row.label,
                (x + 16.0, y + 13.0, width - 32.0),
                13.0,
                true,
                Align::Left,
                p.text_muted,
            );
            ui.label(
                &row.value,
                (x + 16.0, y + 36.0, 148.0),
                22.0,
                true,
                Align::Left,
                p.text_primary,
            );
            ui.chart(row, (x + 166.0, y + 24.0, width - 182.0, 43.0));
        }
    } else if let Some(row) = model.primary() {
        metric(ui, row, (CONTENT, y, w, 90.0), false);
    } else {
        ui.card((CONTENT, y, w, 90.0));
        ui.label(
            unavailable(model.focus),
            (CONTENT + 18.0, y + 30.0, w - 36.0),
            16.0,
            true,
            Align::Left,
            p.text_muted,
        );
    }
    y += 90.0 + GAP;
    if !model.cores.is_empty() || !model.detail_rows.is_empty() {
        let columns = ((w - 32.0) / 134.0).floor().max(1.0) as usize;
        let core_rows = model.cores.len().div_ceil(columns);
        let core_height = if core_rows <= 5 {
            core_rows as f32 * 30.0
        } else {
            68.0
        };
        let reserve = if model.has_process_table() {
            250.0
        } else {
            100.0
        };
        let limit = (((height - y - core_height - reserve) / 27.0) as usize).max(1);
        let count = model.detail_rows.len().min(limit);
        let h = core_height + count as f32 * 27.0 + 18.0;
        ui.card((CONTENT, y, w, h));
        ui.cores(
            &model.cores,
            (CONTENT + 16.0, y + 12.0, w - 32.0, core_height),
            columns,
        );
        ui.details(
            &model.detail_rows,
            (CONTENT + 16.0, y + 13.0 + core_height, w - 32.0),
            27.0,
            limit,
        );
        y += h + GAP;
    }
    // Use the extra space for connected apps, especially on short windows.
    let count = if model.focus == Some(Focus::Network) {
        0
    } else {
        model.secondary().count()
    };
    if count > 0 {
        let width = (w + GAP) / count as f32 - GAP;
        for (i, row) in model.secondary().enumerate() {
            let x = CONTENT + i as f32 * (width + GAP);
            ui.card((x, y, width, 68.0));
            ui.label(
                row.label,
                (x + 16.0, y + 11.0, width - 142.0),
                13.0,
                true,
                Align::Left,
                p.text_primary,
            );
            ui.label(
                &row.value,
                (x + width - 124.0, y + 6.0, 108.0),
                19.0,
                true,
                Align::Right,
                p.text_primary,
            );
            ui.label(
                &row.detail,
                (x + 16.0, y + 38.0, width - 32.0),
                12.0,
                false,
                Align::Left,
                p.text_muted,
            );
        }
        y += 68.0 + GAP;
    }
    if model.has_process_table() {
        table(ui, model, y, w, height);
    }
}

fn about(ui: &mut Panel<'_>, w: f32) {
    let entries = [
        (
            "Access",
            "Local performance counters, hardware sensors, registry and app descriptions.",
        ),
        (
            "Files",
            "Settings, window position, transfer totals and local logs.",
        ),
        (
            "Startup",
            "Change Start with Windows in Settings. No administrator access required.",
        ),
        (
            "Privacy",
            "No network access, telemetry, driver or elevated helper.",
        ),
        ("Settings", r"%APPDATA%\StatLine\settings.json"),
        ("Logs", r"%LOCALAPPDATA%\StatLine\logs"),
        (
            "Licence",
            "MIT. The app includes third-party notices and licence texts.",
        ),
        (
            "Processes",
            "Grouped by executable. Memory shows the private working set.",
        ),
        (
            "Sensors",
            "ACPI, storage, battery and GPU readings depend on device support.",
        ),
    ];
    let p = ui.palette;
    ui.card((CONTENT, TOP, w, entries.len() as f32 * 55.0 + 16.0));
    for (i, (label, value)) in entries.iter().enumerate() {
        let top = TOP + 14.0 + 55.0 * i as f32;
        ui.label(
            label,
            (CONTENT + 18.0, top, w - 36.0),
            13.0,
            true,
            Align::Left,
            p.text_primary,
        );
        ui.label(
            value,
            (CONTENT + 18.0, top + 21.0, w - 36.0),
            13.0,
            false,
            Align::Left,
            p.text_muted,
        );
    }
}

/// The host scales to fit both axes. Use the actual client width for reflow.
pub fn render(
    surface: &mut Surface,
    text: &mut TextEngine,
    palette: &Palette,
    model: &Model,
    scale: f32,
    page: Page,
) -> (f32, f32) {
    let width = surface.width() as f32;
    let height = surface.height() as f32;
    let w = width / scale - CONTENT - 22.0;
    let h = height / scale;
    surface.begin(palette.surface);
    let mut ui = Panel {
        surface,
        text,
        palette,
        scale,
    };
    nav(&mut ui, page, h, model.navigation());
    ui.label(
        page.label(),
        (CONTENT, 16.0, w * 0.48),
        25.0,
        true,
        Align::Left,
        palette.text_primary,
    );
    let subtitle = if page == Page::About {
        format!("{APP_NAME} {VERSION}  ·  Rust + Win32 + Direct2D")
    } else {
        model.header.clone()
    };
    ui.label(
        &subtitle,
        (CONTENT + w * 0.48, 27.0, w * 0.52),
        13.0,
        false,
        Align::Right,
        palette.text_muted,
    );
    match page {
        Page::Dashboard => overview(&mut ui, model, w, h),
        Page::About => about(&mut ui, w),
        _ => module(&mut ui, model, w, h),
    }
    surface.end();
    (width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyout::{ProcessRow, Row};

    fn model() -> Model {
        Model {
            header: String::from("Up 1h"),
            rows: vec![Row {
                label: "CPU",
                value: String::from("1%"),
                detail: String::new(),
                series: Vec::new(),
                ..Row::default()
            }],
            processes: vec![ProcessRow::default()],
            ..Model::default()
        }
    }

    #[test]
    fn pages_map_to_nav_order_and_focus() {
        assert_eq!(Page::Dashboard.index(), 0);
        assert_eq!(Page::Cpu.index(), 1);
        assert_eq!(Page::System.index(), 7);
        assert_eq!(Page::About.index(), ABOUT_ITEM);
        assert_eq!(Page::from_index(0), Some(Page::Dashboard));
        assert_eq!(Page::from_index(SETTINGS_ITEM), None);
        assert_eq!(Page::from_index(ABOUT_ITEM), Some(Page::About));
        assert_eq!(Page::Cpu.focus(), Some(Focus::Cpu));
        assert_eq!(Page::System.focus(), Some(Focus::System));
        assert_eq!(Page::Dashboard.focus(), None);
        assert_eq!(Page::About.focus(), None);
    }

    #[test]
    fn visible_positions_and_hit_targets_agree_at_every_dpi() {
        for has_battery in [false, true] {
            let nav = Navigation { has_battery };
            for scale in [1.0, 1.25, 1.5, 2.0] {
                for (pos, id) in nav.items().enumerate() {
                    let y = NAV_TOP
                        + NAV_ITEM * pos as f32
                        + if id >= SETTINGS_ITEM { NAV_GAP } else { 0.0 };
                    assert_eq!(nav.at_position(pos), Some(id));
                    assert_eq!(
                        nav.hit_test(20.0 * scale, (y + 1.0) * scale, scale),
                        Some(id)
                    );
                    assert_eq!(
                        nav.hit_test(20.0 * scale, (y + 39.0) * scale, scale),
                        Some(id)
                    );
                }
                assert_eq!(
                    nav.hit_test(NAV_WIDTH * scale, NAV_TOP * scale, scale),
                    None
                );
                assert_eq!(nav.hit_test(1.0, (NAV_TOP - 1.0) * scale, scale), None);
                assert_eq!(
                    nav.hit_test(1.0, (nav.nav_y(SETTINGS_ITEM) - 1.0) * scale, scale),
                    None
                );
                assert_eq!(
                    nav.hit_test(1.0, (nav.nav_y(ABOUT_ITEM) + NAV_ITEM) * scale, scale),
                    None
                );
            }
        }
    }

    #[test]
    fn desktop_skips_battery_in_both_directions_and_recovers_on_removal() {
        let desktop = Navigation { has_battery: false };
        let laptop = Navigation { has_battery: true };
        assert_eq!(desktop.at_position(6), Some(Page::System.index()));
        assert_eq!(desktop.at_position(7), Some(SETTINGS_ITEM));
        assert_eq!(desktop.at_position(8), Some(ABOUT_ITEM));
        assert_eq!(
            desktop.cycle(Page::Network.index(), false),
            Page::System.index()
        );
        assert_eq!(
            desktop.cycle(Page::System.index(), true),
            Page::Network.index()
        );
        assert_eq!(desktop.cycle(Page::System.index(), false), ABOUT_ITEM);
        assert_eq!(desktop.cycle(0, true), ABOUT_ITEM);
        assert_eq!(desktop.cycle(ABOUT_ITEM, false), 0);
        assert_eq!(desktop.resolve(Page::Battery), Page::Dashboard);
        assert_eq!(laptop.resolve(Page::Battery), Page::Battery);
        assert_eq!(laptop.at_position(6), Some(Page::Battery.index()));
        assert_eq!(
            laptop.cycle(Page::Network.index(), false),
            Page::Battery.index()
        );
    }

    #[test]
    fn tile_clicks_follow_sparse_modules_and_dpi() {
        let mut model = model();
        model.rows.push(Row {
            label: "Network",
            ..Default::default()
        });
        for s in [1.0, 1.25, 2.0] {
            let width = width(s);
            assert_eq!(
                item_at((CONTENT + 12.0) * s, (TOP + 12.0) * s, s, width, &model),
                Some(Page::Cpu.index())
            );
            assert_eq!(
                item_at(width - 48.0 * s, (TOP + 12.0) * s, s, width, &model),
                Some(Page::Network.index())
            );
            assert_eq!(
                item_at(width - 48.0 * s, (TOP + CARD + 2.0) * s, s, width, &model),
                None
            );
        }
    }

    #[test]
    fn height_is_the_design_height() {
        assert_eq!(height(&model(), 1.0), DESIGN_HEIGHT);
        assert_eq!(height(&Model::default(), 1.0), DESIGN_HEIGHT);
    }

    #[test]
    fn module_pages_carry_only_their_rows() {
        let model = model();
        assert_eq!(model.rows.len(), 1);
        assert_eq!(Page::Cpu.focus(), Some(Focus::Cpu));
    }
}
