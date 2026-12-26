//! InodeLens — Fast, zero-telemetry whole-filesystem storage analyzer and manager in Rust.

mod actions;
mod cli;
mod dupes;
mod explain;
mod model;
mod platform;
mod proofs;
mod reclaim;
mod safety;
mod scanner;
mod ui;
mod unused;

use eframe::egui;
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse_and_dispatch(args) {
        cli::CliDispatch::ExitCode(code) => std::process::exit(code),
        cli::CliDispatch::CaptureScreenshots(out_dir) => {
            if let Err(err) = launch_screenshot_capture(out_dir) {
                eprintln!("Failed to capture InodeLens screenshots: {err}");
                std::process::exit(1);
            }
        }
        cli::CliDispatch::LaunchGui(initial_target) => {
            if let Err(err) = launch_gui(initial_target) {
                eprintln!("Failed to launch InodeLens GUI: {err}");
                std::process::exit(1);
            }
        }
    }
}

fn launch_screenshot_capture(out_dir: std::path::PathBuf) -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("InodeLens — Whole-Filesystem Storage Analyzer & Manager")
        .with_inner_size([1280.0, 820.0])
        .with_resizable(false)
        .with_icon(Arc::new(generate_app_icon(128)));

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "InodeLens",
        options,
        Box::new(move |cc| Ok(Box::new(ui::screenshots::ScreenshotDirectorApp::new(cc, out_dir)))),
    )
}

fn launch_gui(initial_target: Option<scanner::ScanTarget>) -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("InodeLens — Whole-Filesystem Storage Analyzer & Manager")
        .with_inner_size([1260.0, 820.0])
        .with_min_inner_size([920.0, 600.0])
        .with_icon(Arc::new(generate_app_icon(128)));

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "InodeLens",
        options,
        Box::new(move |cc| Ok(Box::new(ui::InodeLensApp::new(cc, initial_target)))),
    )
}

/// Procedurally renders a crisp 128×128 RGBA sunburst-disc application icon (zero external binary assets).
fn generate_app_icon(size: u32) -> egui::IconData {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = (size as f32 - 1.0) * 0.5;
    let max_r = size as f32 * 0.45;
    let inner_r = size as f32 * 0.16;
    let mid_r = size as f32 * 0.31;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;

            // Rounded dark slate squircle background
            let nx = (dx.abs() / (size as f32 * 0.47)).powf(4.2);
            let ny = (dy.abs() / (size as f32 * 0.47)).powf(4.2);
            if nx + ny > 1.0 {
                continue;
            }

            let mut col = [23u8, 27, 35, 255];
            if dist >= inner_r && dist <= max_r {
                let ang = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
                let deg = ang.to_degrees();
                // Radial gap lines
                let is_gap = (deg % 90.0) < 2.4 || (dist - mid_r).abs() < 1.3;
                if !is_gap {
                    col = if dist < mid_r {
                        if deg < 150.0 {
                            [228, 155, 58, 255] // Warm Amber
                        } else if deg < 265.0 {
                            [67, 158, 146, 255] // Sea Teal
                        } else {
                            [212, 101, 86, 255] // Terracotta
                        }
                    } else if deg < 110.0 {
                        [242, 178, 84, 255]
                    } else if deg < 210.0 {
                        [79, 134, 198, 255] // Workshop Blue
                    } else if deg < 305.0 {
                        [136, 171, 92, 255] // Sage
                    } else {
                        [198, 120, 148, 255]
                    };
                }
            } else if dist < inner_r - 1.5 {
                col = [34, 40, 52, 255];
            }

            rgba[idx..idx + 4].copy_from_slice(&col);
        }
    }

    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}
