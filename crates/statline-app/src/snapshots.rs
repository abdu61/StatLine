//! Headless rendering of every surface to PNG.
//!
//! `--render-snapshots <dir>` exists because the strip is a layered window: on
//! some display drivers screen capture cannot see it. Rendering the same drawing
//! code into a bitmap is the only reliable way to review the design here.

use statline_core::model::{
    AdapterSample, BatterySample, CpuSample, DiskSample, GpuSample, MemoryModuleInfo, MemorySample,
    NetworkApp, NetworkSample, PhysicalDiskSample, ProcessEntry, ProcessSample, Snapshot,
    SystemSample, ThermalSample, TransferTotals, VolumeSample,
};
use statline_render::{Color, Palette, Renderer};
use statline_ui::{render, strip};
use std::path::Path;

/// A plausible, fixed snapshot so output is reproducible between runs.
fn synthetic() -> Snapshot {
    Snapshot {
        taken_at: Some(std::time::SystemTime::now()),
        transfers: TransferTotals {
            since: [2026, 12, 1],
            disk: Some((146 << 30, 73 << 30)),
            network: Some((62 << 30, 15 << 30)),
            saved: true,
        },
        network_source: statline_core::model::NetworkSource::Sockets,
        network_apps: Some(vec![
            NetworkApp {
                name: "Microsoft Edge".into(),
                connections: 18,
                rates: Some((1060000.0, 32768.0)),
            },
            NetworkApp {
                name: "OneDrive".into(),
                connections: 5,
                rates: Some((32768.0, 38400.0)),
            },
            NetworkApp {
                name: "Visual Studio Code".into(),
                connections: 3,
                rates: Some((18270.0, 7400.0)),
            },
            NetworkApp {
                name: "Windows Update".into(),
                connections: 1,
                rates: Some((4000.0, 260.0)),
            },
        ]),
        cpu: Some(CpuSample {
            topology: statline_core::model::CpuTopology {
                logical: 8,
                physical: Some(8),
                hybrid: None,
            },
            total_percent: 23.0,
            per_core_percent: vec![12.0, 44.0, 8.0, 31.0, 5.0, 61.0, 17.0, 9.0],
            per_core_mhz: vec![3600, 4200, 3500, 4500, 3800, 4000, 3600, 3900],
            mhz: Some(3960),
            name: Some(String::from("AMD Ryzen 7 7840U w/ Radeon 780M Graphics")),
            base_mhz: Some(3300),
            average_1m_percent: 21.0,
            average_5m_percent: 19.0,
            average_15m_percent: 17.0,
        }),
        memory: Some(MemorySample {
            used_bytes: 9_800_000_000,
            total_bytes: 17_180_000_000,
            commit_bytes: 11_200_000_000,
            commit_limit_bytes: 20_000_000_000,
            cached_bytes: 3_100_000_000,
            swap_used_bytes: 1_200_000_000,
            swap_total_bytes: 4_000_000_000,
        }),
        gpu: Some(GpuSample {
            utilization_percent: Some(8.0),
            adapters: Vec::new(),
            vram_used_bytes: 1_100_000_000,
            vram_total_bytes: 6_000_000_000,
            name: Some(String::from("Radeon 780M")),
            temperature_c: Some(62.0),
            fan_percent: Some(41.0),
            fan_rpm: None,
            power_w: Some(35.0),
            core_mhz: Some(1800),
            memory_mhz: Some(1200),
        }),
        disk: Some(DiskSample {
            read_bytes_per_sec: 12_400_000.0,
            write_bytes_per_sec: 3_100_000.0,
            busy_percent: 4.0,
            volumes: vec![VolumeSample {
                mount: String::from("C:"),
                label: String::from("System"),
                free_bytes: 412_000_000_000,
                total_bytes: 931_000_000_000,
                temperature_c: Some(41.0),
            }],
            disks: vec![statline_core::model::DiskActivitySample {
                name: String::from("0 C:"),
                read_bytes_per_sec: 12_400_000.0,
                write_bytes_per_sec: 3_100_000.0,
                busy_percent: 4.0,
            }],
            physical: vec![PhysicalDiskSample {
                number: 0,
                model: String::from("SAMSUNG MZVLQ512HALU-00000"),
                bus: String::from("NVMe"),
                size_bytes: 512_000_000_000,
            }],
        }),
        network: Some(NetworkSample {
            rx_bytes_per_sec: 1_240_000.0,
            tx_bytes_per_sec: 84_000.0,
            adapters: vec![AdapterSample {
                name: String::from("Wi-Fi"),
                rx_bytes_per_sec: 1_240_000.0,
                tx_bytes_per_sec: 84_000.0,
                link_speed_bps: 866_000_000,
                wireless: true,
            }],
            session_rx_bytes: 8_400_000_000,
            session_tx_bytes: 1_200_000_000,
            wifi_details_enabled: true,
            wifi: Some(statline_core::model::WifiSample {
                ssid: String::from("StatLine-5G"),
                signal_percent: 82,
            }),
        }),
        system: Some(SystemSample {
            uptime_secs: 90_061,
            processes: 248,
            threads: 3_412,
            handles: 112_908,
            os: Some(String::from("Windows 11 Pro 24H2 (build 26100.2033)")),
            computer: Some(String::from("STATLINE-DEMO")),
            memory_modules: vec![MemoryModuleInfo {
                slot: String::from("DIMM 0"),
                bank: String::from("P0 CHANNEL A"),
                size_bytes: 16 * 1024 * 1024 * 1024,
                speed_mts: 5600,
                kind: String::from("DDR5"),
            }],
        }),
        thermal: Some(ThermalSample { system_c: 54.0 }),
        battery: Some(BatterySample {
            percent: 98.0,
            on_ac: true,
            designed_mwh: Some(50_000),
            full_mwh: Some(46_000),
            temperature_c: Some(31.0),
            cycle_count: Some(312),
            ..Default::default()
        }),
        processes: Some(ProcessSample {
            cpu_interval: Some(std::time::Duration::from_secs(2)),
            total: 248,
            top: vec![
                ProcessEntry {
                    pid: 4820,
                    name: String::from("Visual Studio Code"),
                    threads: 12,
                    instances: 7,
                    cpu_percent: Some(4.2),
                    gpu_percent: Some(4.9),
                    working_set_bytes: 640_000_000,
                },
                ProcessEntry {
                    pid: 7312,
                    name: String::from("Microsoft Edge"),
                    threads: 12,
                    instances: 1,
                    cpu_percent: Some(1.8),
                    gpu_percent: Some(2.1),
                    working_set_bytes: 388_000_000,
                },
                ProcessEntry {
                    pid: 1180,
                    name: String::from("Windows Explorer"),
                    threads: 12,
                    instances: 1,
                    cpu_percent: Some(0.9),
                    gpu_percent: None,
                    working_set_bytes: 142_000_000,
                },
                ProcessEntry {
                    pid: 9924,
                    name: String::from("StatLine"),
                    threads: 12,
                    instances: 1,
                    cpu_percent: Some(0.4),
                    gpu_percent: None,
                    working_set_bytes: 30_000_000,
                },
                ProcessEntry {
                    pid: 644,
                    name: String::from("Desktop Window Manager"),
                    threads: 12,
                    instances: 1,
                    cpu_percent: Some(0.3),
                    gpu_percent: None,
                    working_set_bytes: 96_000_000,
                },
                ProcessEntry {
                    pid: 2860,
                    name: String::from("Microsoft Teams"),
                    threads: 12,
                    instances: 1,
                    cpu_percent: Some(0.2),
                    gpu_percent: None,
                    working_set_bytes: 512_000_000,
                },
            ],
        }),
    }
}

/// Render the strip for every theme and scale into `dir`.
pub fn run(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let mut renderer = Renderer::new()?;
    let snapshot = synthetic();
    let segments = strip::live_segments(
        &snapshot,
        Default::default(),
        Default::default(),
        None,
        2_480_000.0,
    );

    let mut written = Vec::new();

    for (theme_name, dark) in [("dark", true), ("light", false)] {
        let palette = Palette::for_theme(dark, Color::rgb(0x4C, 0xC2, 0xFF));
        // The taskbar colour the strip is composited over for review.
        let background = if dark {
            Color::rgb(0x1F, 0x1F, 0x1F)
        } else {
            Color::rgb(0xF3, 0xF3, 0xF3)
        };

        for (scale_name, scale) in [("100", 1.0_f32), ("125", 1.25), ("150", 1.5), ("200", 2.0)] {
            let height = 40.0 * scale;
            let measured = render::measure(&mut renderer.text, &segments, scale);
            let width = measured.width.ceil().max(1.0);

            // Normal state.
            {
                let mut surface = renderer.surface(width as u32, height as u32)?;
                render::render(
                    &mut surface,
                    &mut renderer.text,
                    &palette,
                    &render::Frame {
                        segments: &segments,
                        widths: &measured.widths,
                        hovered: None,
                        scale,
                        height,
                    },
                );
                let path = dir.join(format!("strip-{theme_name}-{scale_name}.png"));
                surface.save_png_over(&path, background)?;
                written.push(path);
            }

            // Hover on the first segment, to review the plate.
            {
                let mut surface = renderer.surface(width as u32, height as u32)?;
                render::render(
                    &mut surface,
                    &mut renderer.text,
                    &palette,
                    &render::Frame {
                        segments: &segments,
                        widths: &measured.widths,
                        hovered: Some(0),
                        scale,
                        height,
                    },
                );
                let path = dir.join(format!("strip-{theme_name}-{scale_name}-hover.png"));
                surface.save_png_over(&path, background)?;
                written.push(path);
            }
        }
    }

    for (name, available) in [
        ("compact", 220),
        ("crowded", 114),
        ("single", 40),
        ("idle", 500),
        ("asymmetric", 500),
        ("compact-meters", 220),
        ("short-meters", 500),
    ] {
        let mut sample = snapshot.clone();
        let compact = !matches!(name, "idle" | "asymmetric" | "short-meters");
        if matches!(name, "idle" | "asymmetric") {
            if let Some(net) = &mut sample.network {
                net.rx_bytes_per_sec = if name == "idle" {
                    0.0
                } else {
                    99.9 * 1_048_576.0
                };
                net.tx_bytes_per_sec = 0.0;
            }
        }
        let mut live = strip::live_segments(
            &sample,
            Default::default(),
            Default::default(),
            None,
            2_480_000.0,
        );
        let metrics = render::fit(&mut renderer.text, &mut live, 1.0, available, compact);
        let height = match name {
            "compact-meters" => 34,
            "short-meters" => 30,
            _ if compact => 26,
            _ => 40,
        };
        let mut surface = renderer.surface(metrics.width.ceil() as u32, height)?;
        render::render(
            &mut surface,
            &mut renderer.text,
            &Palette::dark(Color::rgb(0x4C, 0xC2, 0xFF)),
            &render::Frame {
                segments: &live,
                widths: &metrics.widths,
                hovered: Some(0),
                scale: 1.0,
                height: height as f32,
            },
        );
        let path = dir.join(format!("strip-{name}.png"));
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);
    }
    // Also render tall, so edges and radii are easy to inspect.
    {
        let palette = Palette::dark(Color::rgb(0x4C, 0xC2, 0xFF));
        let scale = 2.0_f32;
        let measured = render::measure(&mut renderer.text, &segments, scale);
        let width = measured.width.ceil().max(1.0);
        let mut surface = renderer.surface(width as u32, 80)?;
        let tall_widths = render::measure(&mut renderer.text, &segments, scale).widths;
        render::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &render::Frame {
                segments: &segments,
                widths: &tall_widths,
                hovered: Some(2),
                scale,
                height: 80.0,
            },
        );
        let path = dir.join("strip-dark-200-tall.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);
    }

    // Flyout at 125 % with a synthetic one-minute history.
    {
        use statline_ui::flyout::{self, History};

        let mut history = History::default();
        for index in 0..48 {
            let t = index as f32 / 48.0;
            history.disk.push(4.0 + 22.0 * (t * 16.0).sin().powi(8));
            history.cpu.push(22.0 + 14.0 * (t * 12.0).sin());
            history.memory.push(57.0 + 6.0 * t);
            history.gpu.push(6.0 + 9.0 * (t * 22.0).cos());
        }

        let model = flyout::model(&snapshot, &history);
        let scale = 1.25_f32;
        let width = flyout::width(scale).ceil() as u32;
        let height = flyout::height(&model, scale).ceil() as u32;
        let palette = Palette::for_theme(true, Color::rgb(0x4C, 0xC2, 0xFF));

        let mut surface = renderer.surface(width, height)?;
        flyout::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            false,
        );
        let path = dir.join("flyout-dark-125.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        // The same panel in Mica mode: slightly translucent over the taskbar.
        let mut surface = renderer.surface(width, height)?;
        flyout::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            true,
        );
        let path = dir.join("flyout-dark-125-mica.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        // Focused on memory, as after clicking the MEM segment.
        let model = flyout::model_focused(
            &snapshot,
            &history,
            Some(flyout::Focus::Memory),
            statline_core::units::UnitSystem::Binary,
        );
        let height = flyout::height(&model, scale).ceil() as u32;
        let mut surface = renderer.surface(width, height)?;
        flyout::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            false,
        );
        let path = dir.join("flyout-dark-125-memory.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        // Focused on CPU, with per-core bars and the CPU process table.
        let model = flyout::model_focused(
            &snapshot,
            &history,
            Some(flyout::Focus::Cpu),
            statline_core::units::UnitSystem::Binary,
        );
        let height = flyout::height(&model, scale).ceil() as u32;
        let mut surface = renderer.surface(width, height)?;
        flyout::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            false,
        );
        let path = dir.join("flyout-dark-125-cpu.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        // Hybrid fixture. The busiest Windows engine and the board that
        // reports sensor data need not be the same device.
        let mut hybrid = snapshot.clone();
        if let Some(gpu) = hybrid.gpu.as_mut() {
            use statline_core::model::GpuAdapter;
            gpu.name = Some("NVIDIA GeForce RTX 4060 Laptop GPU".into());
            gpu.adapters = vec![
                GpuAdapter {
                    name: "Intel Arc Graphics".into(),
                    utilization_percent: Some(8.0),
                    ..Default::default()
                },
                GpuAdapter {
                    name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(),
                    utilization_percent: Some(2.0),
                    dedicated_bytes: 8 << 30,
                    used_bytes: Some(gpu.vram_used_bytes),
                },
            ];
            gpu.vram_total_bytes = 8 << 30;
        }
        let model = flyout::model_focused(
            &hybrid,
            &history,
            Some(flyout::Focus::Gpu),
            statline_core::units::UnitSystem::Binary,
        );
        let height = flyout::height(&model, scale).ceil() as u32;
        let mut surface = renderer.surface(width, height)?;
        flyout::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            false,
        );
        let path = dir.join("flyout-dark-125-gpu.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);
    }
    // Companion window at 100 %: dashboard and a module page.
    {
        use statline_ui::dashboard::{self, Page};
        use statline_ui::flyout::{self, History};

        let mut history = History::default();
        for index in 0..48 {
            history
                .disk
                .push(4.0 + 22.0 * (index as f32 / 3.0).sin().powi(8));
            history.cpu.push(24.0 + 10.0 * (index as f32 / 6.0).sin());
            history.memory.push(58.0 + 4.0 * (index as f32 / 9.0).sin());
            history.gpu.push(7.0 + 5.0 * (index as f32 / 4.0).cos());
            history
                .download
                .push(1238000.0 * (0.45 + 0.55 * (index as f32 / 6.0).cos().powi(6)));
            history
                .upload
                .push(84000.0 + 263000.0 * (index as f32 / 4.0).sin().powi(8));
        }

        let palette = Palette::for_theme(true, Color::rgb(0x4C, 0xC2, 0xFF));
        let scale = 1.0_f32;
        let width = dashboard::width(scale).ceil() as u32;

        let model = flyout::model(&snapshot, &history);
        let height = dashboard::height(&model, scale).ceil() as u32;
        let mut surface = renderer.surface(width, height)?;
        dashboard::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            Page::Dashboard,
        );
        let path = dir.join("dashboard-dark-100.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        let mut desktop = snapshot.clone();
        desktop.battery = None;
        for (page, name) in [
            (Page::Dashboard, "dashboard-desktop-100.png"),
            (Page::Cpu, "dashboard-desktop-cpu-100.png"),
        ] {
            let model = flyout::model_focused(
                &desktop,
                &history,
                page.focus(),
                statline_core::units::UnitSystem::Binary,
            );
            dashboard::render(
                &mut surface,
                &mut renderer.text,
                &palette,
                &model,
                scale,
                page,
            );
            let path = dir.join(name);
            surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
            written.push(path);
        }

        let model = flyout::model_focused(
            &snapshot,
            &history,
            Some(flyout::Focus::Cpu),
            statline_core::units::UnitSystem::Binary,
        );
        let height = dashboard::height(&model, scale).ceil() as u32;
        let mut surface = renderer.surface(width, height)?;
        dashboard::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            Page::Cpu,
        );
        let path = dir.join("dashboard-cpu-100.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        // GPU page, with the vendor adapter and clocks.
        let gpu_model = flyout::model_focused(
            &snapshot,
            &history,
            Some(flyout::Focus::Gpu),
            statline_core::units::UnitSystem::Binary,
        );
        let mut surface = renderer.surface(width, height)?;
        dashboard::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &gpu_model,
            scale,
            Page::Gpu,
        );
        let path = dir.join("dashboard-gpu-100.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        for (page, focus, file) in [
            (
                Page::Memory,
                flyout::Focus::Memory,
                "dashboard-memory-100.png",
            ),
            (Page::Disk, flyout::Focus::Disk, "dashboard-disk-100.png"),
            (
                Page::Network,
                flyout::Focus::Network,
                "dashboard-network-100.png",
            ),
            (
                Page::Battery,
                flyout::Focus::Battery,
                "dashboard-battery-100.png",
            ),
            (
                Page::System,
                flyout::Focus::System,
                "dashboard-system-100.png",
            ),
        ] {
            let model = flyout::model_focused(
                &snapshot,
                &history,
                Some(focus),
                statline_core::units::UnitSystem::Binary,
            );
            let mut surface = renderer.surface(width, height)?;
            dashboard::render(
                &mut surface,
                &mut renderer.text,
                &palette,
                &model,
                scale,
                page,
            );
            let path = dir.join(file);
            surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
            written.push(path);
        }

        // About page.
        let mut surface = renderer.surface(width, height)?;
        dashboard::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &model,
            scale,
            Page::About,
        );
        let path = dir.join("dashboard-about-100.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);
    }
    // Settings window at 100 % and 125 %.
    {
        use statline_ui::settings as settings_ui;

        let mut settings = statline_config::Settings::default();
        let model = crate::settings_host::build_model(&settings);
        let palette = Palette::for_theme(true, Color::rgb(0x4C, 0xC2, 0xFF));

        for (name, scale) in [("100", 1.0_f32), ("125", 1.25)] {
            let width = settings_ui::width(scale).ceil() as u32;
            let height = settings_ui::height(&model, scale).ceil() as u32;
            let mut surface = renderer.surface(width, height)?;
            settings_ui::render(&mut surface, &mut renderer.text, &palette, &model, scale);
            let path = dir.join(format!("settings-dark-{name}.png"));
            surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
            written.push(path);
        }

        // Mica on: the row reads On and the resource warning appears.
        settings.appearance.mica = true;
        let mica = crate::settings_host::build_model(&settings);
        let scale = 1.25_f32;
        let width = settings_ui::width(scale).ceil() as u32;
        let height = settings_ui::height(&mica, scale).ceil() as u32;
        let mut surface = renderer.surface(width, height)?;
        settings_ui::render(&mut surface, &mut renderer.text, &palette, &mica, scale);
        let path = dir.join("settings-dark-125-mica.png");
        surface.save_png_over(&path, Color::rgb(0x1F, 0x1F, 0x1F))?;
        written.push(path);

        // A shorter, wider client exercises the fitted scale and right-aligned presets.
        settings.appearance.mica = false;
        settings.modules = statline_config::Modules {
            memory: false,
            gpu: false,
            disk: false,
            network: false,
            ..Default::default()
        };
        let cpu_only = crate::settings_host::build_model(&settings);
        let scale = 0.9;
        let palette = Palette::light(Color::rgb(0x4C, 0xC2, 0xFF));
        let height = settings_ui::height(&cpu_only, scale).ceil() as u32;
        let mut surface = renderer.surface(520, height)?;
        settings_ui::render(&mut surface, &mut renderer.text, &palette, &cpu_only, scale);
        let path = dir.join("settings-light-cpu-only.png");
        surface.save_png(&path)?;
        written.push(path);
    }
    // Light mode, warm-up and long labels exercise the same clipping and
    // DPI layout paths as the live panels.
    {
        use statline_ui::{
            dashboard::{self, Page},
            flyout::{self, Focus, History},
        };
        let p = Palette::light(Color::rgb(0x4C, 0xC2, 0xFF));
        let scale = 1.25;
        let mut history = History::default();
        for i in 0..60 {
            history
                .cpu
                .push(16.0 + 30.0 * (i as f32 / 6.0).sin().powi(4));
            history.memory.push(56.0 + i as f32 / 60.0);
            history.gpu.push(8.0 + 8.0 * (i as f32 / 5.0).sin());
            history
                .download
                .push(1238000.0 * (0.45 + 0.55 * (i as f32 / 6.0).cos().powi(6)));
            history
                .upload
                .push(84000.0 + 263000.0 * (i as f32 / 4.0).sin().powi(8));
            history
                .disk
                .push(4.0 + 25.0 * (i as f32 / 5.0).sin().powi(8));
        }
        let mut demo = snapshot.clone();
        if let Some(cpu) = demo.cpu.as_mut() {
            cpu.per_core_percent = cpu.per_core_percent.repeat(4);
        }
        if let Some(proc) = demo.processes.as_mut().and_then(|s| s.top.first_mut()) {
            proc.name =
                String::from("Windows Driver Foundation – User-mode Driver Framework Host Process");
        }
        let mut counts = demo.clone();
        counts.network_source = statline_core::model::NetworkSource::Connections;
        for app in counts.network_apps.iter_mut().flatten() {
            app.rates = None;
        }
        for (name, page) in [
            ("dashboard-light-125", Page::Dashboard),
            ("dashboard-cpu-light-125", Page::Cpu),
            ("dashboard-network-counts-light-125", Page::Network),
        ] {
            let model = flyout::model_focused(&counts, &history, page.focus(), Default::default());
            let mut canvas = renderer.surface(
                dashboard::width(scale) as u32,
                dashboard::height(&model, scale) as u32,
            )?;
            dashboard::render(&mut canvas, &mut renderer.text, &p, &model, scale, page);
            let path = dir.join(format!("{name}.png"));
            canvas.save_png(&path)?;
            written.push(path);
        }
        for (name, focus) in [
            ("cpu", Focus::Cpu),
            ("network", Focus::Network),
            ("network-counts", Focus::Network),
            ("network-one", Focus::Network),
            ("network-empty", Focus::Network),
            ("disk", Focus::Disk),
            ("loading", Focus::Memory),
        ] {
            if name == "loading" {
                demo.processes = None;
            }
            let mut model = flyout::model_focused(
                if name == "network-counts" {
                    &counts
                } else {
                    &demo
                },
                &history,
                Some(focus),
                Default::default(),
            );
            if name == "network-one" {
                model.network_apps.truncate(1);
            } else if name == "network-empty" {
                model.network_apps.clear();
            }
            let mut canvas = renderer.surface(
                flyout::width(scale).ceil() as u32,
                flyout::height(&model, scale).ceil() as u32,
            )?;
            flyout::render(&mut canvas, &mut renderer.text, &p, &model, scale, false);
            let path = dir.join(format!("flyout-light-125-{name}.png"));
            canvas.save_png(&path)?;
            written.push(path);
        }
    }
    for path in written {
        println!("{}", path.display());
    }
    Ok(())
}

/// Measure the same CPU-side strip drawing that the window host uses.
/// Excludes sampling, Explorer placement and the layered-window presentation.
#[test]
#[ignore = "manual release timing, run with --nocapture"]
fn time_strip_drawing() {
    let mut renderer = Renderer::new().expect("Direct2D");
    let mut snapshot = synthetic();
    let palette = Palette::dark(Color::rgb(76, 194, 255));
    let scale = 1.25;
    let initial = render::measure(&mut renderer.text, &strip::segments(&snapshot), scale);
    let mut surface = renderer
        .surface(initial.width.ceil() as u32, 42)
        .expect("strip");
    let mut draw = |load: f32| {
        snapshot.cpu.as_mut().expect("CPU").total_percent = load;
        let segments = strip::segments(&snapshot);
        let metrics = render::measure(&mut renderer.text, &segments, scale);
        render::render(
            &mut surface,
            &mut renderer.text,
            &palette,
            &render::Frame {
                segments: &segments,
                widths: &metrics.widths,
                hovered: None,
                scale,
                height: 42.0,
            },
        );
    };
    draw(0.0);
    let start = std::time::Instant::now();
    let before = statline_win::metrics::process_cpu_time().expect("process time");
    for i in 0..500 {
        draw((i % 101) as f32);
    }
    let elapsed = statline_win::metrics::process_cpu_time().expect("process time") - before;
    println!(
        "Strip at 125%: mean CPU {:?}, wall {:?}",
        elapsed / 500,
        start.elapsed() / 500
    );
}
