//! Shared dashboard and flyout controls. All layout coordinates are DIPs.
use crate::flyout::{CoreReadout, DetailRow, Focus, Model, Row};
use statline_core::units::{format_frequency, format_percent};
use statline_render::{Align, Color, Palette, Surface, TextEngine, TextStyle, radius};

pub type Rect = (f32, f32, f32, f32);

pub struct Panel<'a> {
    pub surface: &'a mut Surface,
    pub text: &'a mut TextEngine,
    pub palette: &'a Palette,
    pub scale: f32,
}

impl Panel<'_> {
    pub fn fill(&mut self, (x, y, w, h): Rect, r: f32, color: Color) {
        let s = self.scale;
        self.surface
            .fill_round_rect(x * s, y * s, w * s, h * s, r * s, color);
    }

    pub fn outline(&mut self, (x, y, w, h): Rect, r: f32, weight: f32, color: Color) {
        let s = self.scale;
        self.surface
            .outline((x * s, y * s, w * s, h * s), r * s, weight * s, color);
    }

    pub fn rule(&mut self, x: f32, y: f32, w: f32) {
        let s = self.scale;
        self.surface.fill_rect(
            x * s,
            (y * s).round(),
            w * s,
            1.0,
            self.palette.surface_border,
        );
    }

    pub fn card(&mut self, rect: Rect) {
        self.fill(rect, radius::CARD, self.palette.card);
        self.outline(rect, radius::CARD, 1.0, self.palette.surface_border);
    }

    pub fn label(
        &mut self,
        title: &str,
        (x, y, width): (f32, f32, f32),
        size: f32,
        bold: bool,
        align: Align,
        color: Color,
    ) {
        let s = self.scale;
        let _ = self.text.draw(
            self.surface,
            title,
            (x * s, y * s, width * s, size * 1.5 * s),
            TextStyle::new(size * s, bold, align),
            color,
        );
    }

    pub fn line(&mut self, points: &[(f32, f32)], weight: f32, color: Color) {
        let s = self.scale;
        let _ = self.surface.polyline(
            points.iter().map(|(x, y)| (x * s, y * s)),
            weight * s,
            color,
            None,
        );
    }

    pub fn chart(&mut self, row: &Row, (x, y, w, h): Rect) {
        if row.series.is_empty() || w < 4.0 {
            return;
        }
        let s = self.scale;
        let color = row.chart_color(self.palette);
        let n = row.series.len().max(2);
        let samples = (0..n).map(|i| {
            let value = row.series[i.min(row.series.len() - 1)].clamp(0.0, 100.0);
            (
                (x + w * i as f32 / (n - 1) as f32) * s,
                (y + h - h * value / 100.0) * s,
            )
        });
        let _ = self.surface.polyline(
            samples,
            1.8 * s,
            color,
            Some(((y + h) * s, color.scaled_alpha(0.17))),
        );
    }

    pub fn details(
        &mut self,
        rows: &[DetailRow],
        (x, y, w): (f32, f32, f32),
        step: f32,
        limit: usize,
    ) {
        let p = self.palette;
        let small = w < 400.0;
        let size = if small { 11.5 } else { 13.0 };
        for (i, row) in rows.iter().take(limit).enumerate() {
            let top = y + i as f32 * step;
            if i + 1 == limit && rows.len() > limit {
                let more = format!("+ {} more", rows.len() + 1 - limit);
                self.label(&more, (x, top, w), size, false, Align::Left, p.text_muted);
                break;
            }
            let left = if small { w * 0.33 } else { w * 0.36 };
            self.label(
                &row.label,
                (x, top, left - 6.0),
                size,
                false,
                Align::Left,
                p.text_muted,
            );
            self.label(
                &row.value,
                (x + left, top, w - left),
                size,
                true,
                Align::Right,
                p.text_primary,
            );
        }
    }

    /// A compact meter per logical processor when the full text grid won't fit.
    pub fn cores(&mut self, cores: &[CoreReadout], (x, y, w, h): Rect, columns: usize) {
        if cores.is_empty() {
            return;
        }
        let p = self.palette;
        let count = cores.len();
        let columns = columns.max(1);
        let rows = count.div_ceil(columns);
        if h / (rows as f32) < 24.0 {
            let cols = count.div_ceil(2).max(1);
            let step = w / cols as f32;
            for (i, core) in cores.iter().enumerate() {
                let cx = x + step * (i % cols) as f32;
                let cy = y + (h * 0.5) * (i / cols) as f32;
                let height = h * 0.5 - 4.0;
                let busy = height * core.percent.clamp(0.0, 100.0) / 100.0;
                let width = step * 0.8;
                self.fill((cx, cy, width, height), 2.0, p.meter_track);
                self.fill((cx, cy + height - busy, width, busy), 2.0, p.accent);
            }
            return;
        }
        let gap = 14.0;
        let cw = (w + gap) / columns as f32 - gap;
        for (i, core) in cores.iter().enumerate() {
            let cx = x + (i % columns) as f32 * (cw + gap);
            let cy = y + (i / columns) as f32 * h / rows as f32;
            let load = core.percent.clamp(0.0, 100.0);
            let tone = p.value_color(load, 85.0, 95.0);
            let label = match core.mhz {
                Some(mhz) if cw >= 122.0 => format!("{}  ·  {}", i + 1, format_frequency(mhz)),
                _ => format!("CPU {}", i + 1),
            };
            self.label(
                &label,
                (cx, cy, cw - 34.0),
                11.0,
                false,
                Align::Left,
                p.text_muted,
            );
            self.label(
                &format_percent(load),
                (cx + cw - 34.0, cy, 34.0),
                11.0,
                true,
                Align::Right,
                tone,
            );
            self.fill((cx, cy + 17.0, cw, 3.0), 1.5, p.meter_track);
            self.fill(
                (cx, cy + 17.0, cw * load / 100.0, 3.0),
                1.5,
                if load >= 85.0 { tone } else { p.accent },
            );
        }
    }

    /// Both surfaces use the same ordered rows. The narrow view omits
    /// threads and shows only the selected utilization counter.
    pub fn processes(
        &mut self,
        model: &Model,
        (x, y, w): (f32, f32, f32),
        limit: usize,
        compact: bool,
    ) {
        let p = self.palette;
        let memory = model.focus == Some(Focus::Memory);
        let gpu = model.focus == Some(Focus::Gpu);
        let pad = if compact { 12.0 } else { 16.0 };
        let size = if compact { 12.0 } else { 13.0 };
        let line = if compact { 23.0 } else { 26.0 };
        let header = if compact { 31.0 } else { 36.0 };
        let pending = compact && model.table_pending();
        let rows = if pending {
            limit
        } else {
            model.table_len().min(limit).max(1)
        };
        let h = header + rows as f32 * line + 6.0;
        self.card((x, y, w, h));
        let x = x + pad;
        let width = w - 2.0 * pad;
        let top = y + if compact { 7.0 } else { 9.0 };
        self.rule(x, y + header - 3.0, width);
        if model.table_len() == 0 {
            self.label(
                model.process_status,
                (
                    x,
                    y + header + (rows as f32 - 1.0) * line * 0.5 + 2.0,
                    width,
                ),
                size,
                false,
                Align::Center,
                p.text_muted,
            );
        }
        if model.focus == Some(Focus::Network) {
            let sockets = model.network_source != statline_core::model::NetworkSource::Connections;
            let rates = sockets
                || model
                    .network_apps
                    .iter()
                    .take(limit)
                    .any(|app| app.rates.is_some());
            let cell = if compact { 79.0 } else { 120.0 };
            let right = if rates { 2.0 * cell } else { 110.0 };
            let start = x + width - right;
            let name_width = start - x - 6.0;
            let heading = match (sockets, rates, compact) {
                (true, _, true) => "Apps · incl. local traffic",
                (true, _, false) => "App speeds · includes local traffic",
                (false, false, false) if !model.network_apps.is_empty() => {
                    "Connected apps · speeds unavailable"
                }
                _ => &model.process_heading,
            };
            self.label(
                heading,
                (x, top, name_width),
                size,
                true,
                Align::Left,
                p.text_primary,
            );
            if rates {
                for (i, label) in ["↓ Download", "↑ Upload"].iter().enumerate() {
                    self.label(
                        label,
                        (start + cell * i as f32, top, cell),
                        size - 0.5,
                        true,
                        Align::Right,
                        p.accent,
                    );
                }
            } else {
                self.label(
                    "Connections",
                    (start, top, right),
                    size - 0.5,
                    true,
                    Align::Right,
                    p.accent,
                );
            }
            for (index, app) in model.network_apps.iter().take(limit).enumerate() {
                let top = y + header + index as f32 * line + 2.0;
                self.label(
                    &app.name,
                    (x, top, name_width),
                    size,
                    false,
                    Align::Left,
                    p.text_primary,
                );
                if rates {
                    let values = app
                        .rates
                        .as_ref()
                        .map(|(rx, tx)| [rx.as_str(), tx.as_str()])
                        .unwrap_or(["—", "—"]);
                    for (i, value) in values.iter().enumerate() {
                        self.label(
                            value,
                            (start + cell * i as f32, top, cell),
                            size,
                            false,
                            Align::Right,
                            if app.rates.is_some() {
                                p.text_primary
                            } else {
                                p.text_muted
                            },
                        );
                    }
                } else {
                    self.label(
                        &app.connections,
                        (start, top, right),
                        size,
                        true,
                        Align::Right,
                        p.text_primary,
                    );
                }
            }
            return;
        }
        let mem_width = if compact { 80.0 } else { 104.0 };
        let util_width = if compact { 54.0 } else { 80.0 };
        let mem_x = x + width - mem_width;
        let gpu_x = mem_x - util_width;
        let cpu_x = if compact { gpu_x } else { gpu_x - util_width };
        let threads_x = if compact { cpu_x } else { cpu_x - 86.0 };
        let name_width = threads_x - x - 6.0;
        let (selected, span) = if memory {
            (mem_x, mem_width)
        } else if gpu {
            (gpu_x, util_width)
        } else {
            (cpu_x, util_width)
        };
        if !model.processes.is_empty() {
            self.fill(
                (selected + 3.0, y + 4.0, span + 5.0, h - 8.0),
                7.0,
                p.accent_for(0.085),
            );
        }
        self.label(
            &model.process_heading,
            (x, top, name_width),
            size,
            true,
            Align::Left,
            p.text_primary,
        );
        let mut column = |name: &str, left: f32, width: f32, active: bool| {
            self.label(
                name,
                (left, top, width),
                size - 0.5,
                true,
                Align::Right,
                if active { p.accent } else { p.text_muted },
            );
        };
        if !compact {
            column("Threads", threads_x, 86.0, false);
        }
        if !compact || !gpu {
            column(
                if !gpu && !memory { "CPU ↓" } else { "CPU" },
                cpu_x,
                util_width,
                !gpu && !memory,
            );
        }
        if !compact || gpu {
            column(if gpu { "GPU ↓" } else { "GPU" }, gpu_x, util_width, gpu);
        }
        column(
            if memory { "Memory ↓" } else { "Memory" },
            mem_x,
            mem_width,
            memory,
        );
        for (i, row) in model.processes.iter().take(limit).enumerate() {
            let top = y + header + i as f32 * line + 2.0;
            self.label(
                &row.name,
                (x, top, name_width),
                size,
                false,
                Align::Left,
                p.text_primary,
            );
            if !compact {
                self.label(
                    &row.threads,
                    (threads_x, top, 86.0),
                    size,
                    false,
                    Align::Right,
                    p.text_muted,
                );
            }
            if !compact || !gpu {
                self.label(
                    &row.cpu,
                    (cpu_x, top, util_width),
                    size,
                    !memory && !gpu,
                    Align::Right,
                    p.text_primary,
                );
            }
            if !compact || gpu {
                self.label(
                    &row.gpu,
                    (gpu_x, top, util_width),
                    size,
                    gpu,
                    Align::Right,
                    p.text_primary,
                );
            }
            self.label(
                &row.memory,
                (mem_x, top, mem_width),
                size,
                memory,
                Align::Right,
                p.text_primary,
            );
        }
    }
}
