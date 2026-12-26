//! Home screen & Storage Launchpad:
//! - One-click **Whole File System (All Mounted Volumes)** unified scan card,
//! - Individual mounted disk cards with capacity meters, used/free stats, & quick Duplicate scan,
//! - Custom folder picker and high-impact macOS quick shortcuts (`~`, `Downloads`, `Applications`, `Library/Caches`).

use super::theme::{font_regular, with_alpha, Theme};
use crate::model::format_bytes;
use crate::platform::{self, DiscoveredVolume};
use crate::scanner::ScanTarget;
use eframe::egui::{self, Align2, CornerRadius, Pos2, Rect, RichText, Stroke, StrokeKind, Ui, Vec2};
use std::path::PathBuf;

pub enum HomeAction {
    None,
    StartScan(ScanTarget),
    StartDuplicates(Vec<PathBuf>),
    OpenFormalProofs,
    RefreshVolumes,
}

pub fn show_home_launchpad(
    ui: &mut Ui,
    volumes: &[DiscoveredVolume],
    theme: &Theme,
) -> HomeAction {
    let mut action = HomeAction::None;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let avail_w = ui.available_width();
            let content_w = avail_w.min(980.0);
            let side_pad = ((avail_w - content_w) * 0.5).max(16.0);

            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.add_space(side_pad);
                ui.vertical(|ui| {
                    ui.set_max_width(content_w);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("InodeLens")
                                    .size(26.0)
                                    .strong()
                                    .color(theme.text_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Whole-filesystem storage analyzer & manager — identify hogs, move or symlink folders across drives, and clean up safely.",
                                )
                                .size(13.5)
                                .color(theme.text_secondary),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("↻ Refresh Disks").clicked() {
                                action = HomeAction::RefreshVolumes;
                            }
                            if ui.button("📂 Scan Custom Folder…").clicked() {
                                if let Some(picked) = rfd::FileDialog::new().pick_folder() {
                                    action = HomeAction::StartScan(ScanTarget::Folder(picked));
                                }
                            }
                        });
                    });

                    ui.add_space(18.0);

                    // Hero card: Unified Whole File System Scan
                    let total_cap: u64 = volumes.iter().map(|v| v.total_bytes).sum();
                    let total_avail: u64 = volumes.iter().map(|v| v.available_bytes).sum();
                    let total_used = total_cap.saturating_sub(total_avail);
                    let used_frac = if total_cap > 0 {
                        (total_used as f64 / total_cap as f64).clamp(0.0, 1.0) as f32
                    } else {
                        0.0
                    };

                    egui::Frame::new()
                        .fill(theme.bg_panel)
                        .stroke(Stroke::new(1.5_f32, theme.accent))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(18))
                        .show(ui, |ui| {
                            ui.set_min_width(content_w - 38.0);
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new("🌐 Whole File System (All Mounted Volumes)")
                                                .size(17.5)
                                                .strong()
                                                .color(theme.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(format!("{} volumes attached", volumes.len()))
                                                .size(12.0)
                                                .color(theme.accent),
                                        );
                                    });
                                    ui.add_space(3.0);
                                    ui.label(
                                        RichText::new(
                                            "Scans Macintosh HD and every external/mounted volume into one unified Sunburst & Treemap without double-counting firmlinks or mount points.",
                                        )
                                        .size(12.5)
                                        .color(theme.text_secondary),
                                    );
                                    ui.add_space(10.0);
                                    draw_capacity_meter(ui, (content_w - 260.0).max(240.0), 10.0, used_frac, theme);
                                    ui.add_space(5.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} used  ·  {} free  ·  {} combined capacity",
                                                format_bytes(total_used),
                                                format_bytes(total_avail),
                                                format_bytes(total_cap)
                                            ))
                                            .size(12.0)
                                            .color(theme.text_muted),
                                        );
                                        if ui
                                            .small_button(
                                                RichText::new(format!(
                                                    "◈ {} Lean 4 Verified Theorems ↗",
                                                    crate::proofs::THEOREMS.len()
                                                ))
                                                .color(theme.success),
                                            )
                                            .on_hover_text(
                                                "Inspect embedded Lean 4 formal safety & byte-conservation proofs",
                                            )
                                            .clicked()
                                        {
                                            action = HomeAction::OpenFormalProofs;
                                        }
                                    });
                                });

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let btn = egui::Button::new(
                                        RichText::new("▶ Scan Whole File System")
                                            .size(14.0)
                                            .strong()
                                            .color(egui::Color32::from_rgb(20, 22, 26)),
                                    )
                                    .fill(theme.accent)
                                    .min_size(Vec2::new(205.0, 40.0))
                                    .corner_radius(CornerRadius::same(8));

                                    if ui.add(btn).clicked() && !volumes.is_empty() {
                                        action = HomeAction::StartScan(ScanTarget::WholeSystem(volumes.to_vec()));
                                    }
                                });
                            });
                        });

                    ui.add_space(20.0);

                    ui.label(
                        RichText::new("Mounted Storage Volumes")
                            .size(15.0)
                            .strong()
                            .color(theme.text_primary),
                    );
                    ui.add_space(8.0);

                    let cols = if content_w >= 680.0 { 2 } else { 1 };
                    let gap = 12.0;
                    let card_w = (content_w - gap * (cols as f32 - 1.0)) / cols as f32;

                    for pair in volumes.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for vol in pair {
                                if let Some(act) = render_volume_card(ui, vol, card_w, theme) {
                                    action = act;
                                }
                            }
                        });
                        ui.add_space(8.0);
                    }

                    ui.add_space(14.0);

                    ui.label(
                        RichText::new("Quick Target Folders")
                            .size(14.0)
                            .strong()
                            .color(theme.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if let Some(home) = platform::home_dir() {
                            let shortcuts: [(&str, PathBuf); 5] = [
                                ("🏠 Home Folder (~)", home.clone()),
                                ("⬇ Downloads", home.join("Downloads")),
                                ("📦 Library / Caches", home.join("Library/Caches")),
                                ("🛠 Developer", home.join("Library/Developer")),
                                ("🚀 /Applications", PathBuf::from("/Applications")),
                            ];
                            for (label, path) in shortcuts {
                                if path.exists() && ui.button(label).clicked() {
                                    action = HomeAction::StartScan(ScanTarget::Folder(path));
                                }
                            }
                        }
                    });
                    ui.add_space(28.0);
                });
            });
        });

    action
}

fn render_volume_card(
    ui: &mut Ui,
    vol: &DiscoveredVolume,
    card_w: f32,
    theme: &Theme,
) -> Option<HomeAction> {
    let mut out = None;
    egui::Frame::new()
        .fill(theme.bg_card)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width((card_w - 30.0).max(200.0));
                ui.horizontal(|ui| {
                    let icon = if vol.is_boot {
                        "🖥"
                    } else if vol.is_removable {
                        "◈"
                    } else {
                        "◎"
                    };
                    ui.label(
                        RichText::new(format!("{icon} {}", vol.name))
                            .size(15.5)
                            .strong()
                            .color(theme.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(vol.fs_type.to_ascii_uppercase())
                                .size(11.0)
                                .color(theme.text_muted),
                        );
                    });
                });

                ui.label(
                    RichText::new(vol.mount_point.to_string_lossy())
                        .size(11.5)
                        .color(theme.text_muted),
                );
                ui.add_space(8.0);

                let frac = vol.used_fraction();
                draw_capacity_meter(ui, (card_w - 32.0).max(160.0), 8.0, frac, theme);
                ui.add_space(5.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} used", format_bytes(vol.used_bytes())))
                            .size(12.0)
                            .color(theme.text_secondary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} free of {}",
                                format_bytes(vol.available_bytes),
                                format_bytes(vol.total_bytes)
                            ))
                            .size(12.0)
                            .color(theme.text_muted),
                        );
                    });
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Scan Volume").strong())
                                .min_size(Vec2::new(112.0, 28.0)),
                        )
                        .clicked()
                    {
                        out = Some(HomeAction::StartScan(ScanTarget::Volume(vol.clone())));
                    }
                    if ui
                        .add(
                            egui::Button::new("Find Duplicates")
                                .min_size(Vec2::new(112.0, 28.0)),
                        )
                        .clicked()
                    {
                        out = Some(HomeAction::StartDuplicates(vec![vol.mount_point.clone()]));
                    }
                });
            });
        });
    out
}

pub fn draw_capacity_meter(ui: &mut Ui, width: f32, height: f32, fraction: f32, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let painter = ui.painter();
    let r = CornerRadius::same((height * 0.5) as u8);
    painter.rect_filled(rect, r, with_alpha(theme.free_space, 220));

    let fill_w = (rect.width() * fraction.clamp(0.0, 1.0)).max(if fraction > 0.0 { 4.0 } else { 0.0 });
    if fill_w > 0.0 {
        let bar_col = if fraction >= 0.90 {
            theme.danger
        } else if fraction >= 0.78 {
            theme.warning
        } else {
            theme.accent
        };
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        painter.rect_filled(fill_rect, r, bar_col);
    }
    painter.rect_stroke(rect, r, Stroke::new(1.0_f32, theme.border), StrokeKind::Inside);
    let _ = (Align2::LEFT_CENTER, Pos2::ZERO, font_regular(12.0));
}
