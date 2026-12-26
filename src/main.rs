//! InodeLens — Fast, whole-filesystem storage analyzer and manager in Rust.

use inodelens::cli;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::parse_and_dispatch(args) {
        cli::CliDispatch::ExitCode(code) => std::process::exit(code),
        cli::CliDispatch::CaptureScreenshots(out_dir) => {
            #[cfg(feature = "gui")]
            {
                if let Err(err) = gui_runner::launch_screenshot_capture(out_dir) {
                    eprintln!("Failed to capture InodeLens screenshots: {err}");
                    std::process::exit(1);
                }
            }
            #[cfg(not(feature = "gui"))]
            {
                let _ = out_dir;
                eprintln!("InodeLens was built without the 'gui' feature.");
                std::process::exit(1);
            }
        }
        cli::CliDispatch::LaunchGui(initial_target) => {
            #[cfg(feature = "gui")]
            {
                if let Err(err) = gui_runner::launch_gui(initial_target) {
                    eprintln!("Failed to launch InodeLens GUI: {err}");
                    std::process::exit(1);
                }
            }
            #[cfg(not(feature = "gui"))]
            {
                let _ = initial_target;
                eprintln!("InodeLens was built without the 'gui' feature; run 'inodelens --help' for CLI subcommands.");
                std::process::exit(1);
            }
        }
    }
}

#[cfg(feature = "gui")]
mod gui_runner {
    use eframe::egui;
    use inodelens::{scanner, ui};
    use std::path::PathBuf;
    use std::sync::Arc;

    pub fn launch_screenshot_capture(out_dir: PathBuf) -> eframe::Result<()> {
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
            Box::new(move |cc| {
                Ok(Box::new(ui::screenshots::ScreenshotDirectorApp::new(
                    cc, out_dir,
                )))
            }),
        )
    }

    pub fn launch_gui(initial_target: Option<scanner::ScanTarget>) -> eframe::Result<()> {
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

    /// Procedurally renders a crisp 128×128 RGBA sunburst-disc application icon.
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

                let norm_x = (dx.abs() / (size as f32 * 0.47)).powf(4.2);
                let norm_y = (dy.abs() / (size as f32 * 0.47)).powf(4.2);
                if norm_x + norm_y > 1.0 {
                    continue;
                }

                let mut col: [u8; 4] = [23, 27, 35, 255];
                if dist >= inner_r && dist <= max_r {
                    let angle = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
                    let ring_gap = (dist - mid_r).abs() < 2.2;
                    let spoke_gap = (angle % 90.0) < 2.4;
                    if !ring_gap && !spoke_gap {
                        col = if dist < mid_r {
                            if angle < 145.0 {
                                [228, 155, 58, 255]
                            } else if angle < 265.0 {
                                [67, 158, 146, 255]
                            } else {
                                [212, 101, 86, 255]
                            }
                        } else if angle < 110.0 {
                            [242, 178, 84, 255]
                        } else if angle < 210.0 {
                            [79, 134, 198, 255]
                        } else if angle < 305.0 {
                            [136, 171, 92, 255]
                        } else {
                            [198, 120, 148, 255]
                        };
                    }
                } else if dist < inner_r - 2.0 {
                    col = [36, 42, 54, 255];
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
}
